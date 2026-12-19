//! The drive as a file system, served over WebDAV on the loopback interface.

use std::{
    collections::HashSet,
    io::SeekFrom,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    extract::{Request, State},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use bytes::{Buf, Bytes};
use dav_server::{
    DavHandler,
    davpath::DavPath,
    fakels::FakeLs,
    fs::{
        DavDirEntry, DavFile, DavFileSystem, DavMetaData, FsError, FsFuture, FsResult, FsStream,
        OpenOptions, ReadDirMeta,
    },
};
use http::{StatusCode, header};
use parking_lot::Mutex;
use tokio::{net::TcpListener, sync::Semaphore, task::JoinHandle};

use crate::{
    Error, Result, crypto,
    folders::{self, Folders},
    index::{Index, Node, NodeKind, Part},
    names,
    reader::{FileReader, SharedKey},
    remote::{ChatRef, Remote},
    transfers::{Direction, TransferGuard, Transfers},
    upload::{Upload, UploadTarget},
};

/// Telegram has no quota, so Windows is shown one pebibyte.
const CAPACITY: u64 = 1 << 50;
/// Explorer may still be reading the old version of a file that was just replaced.
const REPLACED_GRACE: Duration = Duration::from_secs(120);
/// Smaller reads are Explorer drawing icons, not downloads worth showing.
const SHOW_DOWNLOADS_FROM: u64 = 8 * 1024 * 1024;

pub struct Drive {
    pub index: Arc<Index>,
    pub remote: Arc<dyn Remote>,
    pub reader: FileReader,
    pub transfers: Transfers,
    pub key: SharedKey,
    pub folders: Arc<Folders>,
    warmed: Mutex<HashSet<String>>,
    warming: Arc<Semaphore>,
}

impl Drive {
    pub fn new(
        index: Arc<Index>,
        remote: Arc<dyn Remote>,
        reader: FileReader,
        transfers: Transfers,
        key: SharedKey,
        folders: Arc<Folders>,
    ) -> Self {
        Self {
            index,
            remote,
            reader,
            transfers,
            key,
            folders,
            warmed: Mutex::default(),
            warming: Arc::new(Semaphore::new(3)),
        }
    }

    /// Deletes messages T2Drive created that no file uses any more.
    pub async fn discard(&self, parts: Vec<Part>) {
        discard_unused(&self.index, self.remote.as_ref(), parts).await;
    }

    fn discard_later(&self, parts: Vec<Part>) {
        if parts.is_empty() {
            return;
        }
        let (index, remote) = (self.index.clone(), self.remote.clone());
        tokio::spawn(async move {
            tokio::time::sleep(REPLACED_GRACE).await;
            discard_unused(&index, remote.as_ref(), parts).await;
        });
    }

    async fn remove(&self, path: &str) -> Result<()> {
        let parts = self.index.update(|t| {
            let parts = t.remove(path)?;
            folders::removed(t, path);
            Ok(parts)
        })?;
        self.discard(parts).await;
        Ok(())
    }

    /// Loads the beginning of the files in a folder that was just opened.
    fn warm(self: &Arc<Self>, nodes: &[Node]) {
        for node in nodes.iter().take(200) {
            let Some(part) = node.parts().first().cloned() else { continue };
            if !has_preview(node.name()) || !self.warmed.lock().insert(part.message().key()) {
                continue;
            }
            let drive = self.clone();
            tokio::spawn(async move {
                let Ok(_permit) = drive.warming.acquire().await else { return };
                drive.reader.warm(&part).await;
            });
        }
    }
}

async fn discard_unused(index: &Index, remote: &dyn Remote, parts: Vec<Part>) {
    let used = index.read(|t| t.used_messages());
    let mut groups: Vec<(Option<ChatRef>, Vec<i32>)> = Vec::new();
    for part in parts.into_iter().filter(|p| p.owned && !used.contains(&p.message().key())) {
        match groups.iter_mut().find(|(chat, _)| *chat == part.chat) {
            Some((_, ids)) => ids.push(part.msg),
            None => groups.push((part.chat, vec![part.msg])),
        }
    }
    for (chat, ids) in groups {
        for batch in ids.chunks(100) {
            if let Err(e) = delete_uploads(remote, chat.as_ref(), batch).await {
                tracing::warn!("Old messages could not be deleted: {e}");
            }
        }
    }
}

/// Deletes the messages T2Drive uploaded. What the user posted in a channel stays there.
async fn delete_uploads(remote: &dyn Remote, chat: Option<&ChatRef>, ids: &[i32]) -> Result<()> {
    let mut ids = ids.to_vec();
    // Only T2Drive posts in the main channel.
    if chat.is_some() {
        let ours = remote.uploaded_by_app(chat, &ids).await?;
        ids = ids.into_iter().zip(ours).filter(|(_, ours)| *ours).map(|(id, _)| id).collect();
    }
    if ids.is_empty() { Ok(()) } else { remote.delete(chat, &ids).await }
}

fn has_preview(name: &str) -> bool {
    matches!(names::category(name, ""), "Photos" | "Videos" | "Audio" | "Apps")
        || name.to_ascii_lowercase().ends_with(".pdf")
}

#[derive(Clone)]
struct DriveFs(Arc<Drive>);

impl DriveFs {
    fn node(&self, path: &str) -> FsResult<Node> {
        self.0.index.read(|t| t.get(path).cloned()).ok_or(FsError::NotFound)
    }
}

fn path_of(path: &DavPath) -> FsResult<String> {
    let text = std::str::from_utf8(path.as_bytes()).map_err(|_| FsError::Forbidden)?;
    let path = names::normalize(text);
    if names::within(&path, names::HIDDEN_ROOT) { Err(FsError::Forbidden) } else { Ok(path) }
}

impl From<Error> for FsError {
    fn from(e: Error) -> Self {
        match e {
            Error::NotFound(_) => Self::NotFound,
            Error::Exists(_) => Self::Exists,
            Error::Locked | Error::Invalid(_) => {
                tracing::warn!("{e}");
                Self::Forbidden
            }
            other => {
                tracing::error!("{other}");
                Self::GeneralFailure
            }
        }
    }
}

impl DavFileSystem for DriveFs {
    fn open<'a>(
        &'a self,
        path: &'a DavPath,
        options: OpenOptions,
    ) -> FsFuture<'a, Box<dyn DavFile>> {
        Box::pin(async move {
            let path = path_of(path)?;
            if options.write {
                let file = self.open_upload(path, &options).await?;
                return Ok(Box::new(file) as Box<dyn DavFile>);
            }
            let node = self.node(&path)?;
            if node.is_dir() {
                return Err(FsError::Forbidden);
            }
            // Refuse now: once the download has started there is no way to say why it failed.
            if node.parts().iter().any(|p| p.salt.is_some()) && self.0.key.read().is_none() {
                return Err(Error::Locked.into());
            }
            Ok(Box::new(Download::new(self.0.clone(), node)) as Box<dyn DavFile>)
        })
    }

    fn read_dir<'a>(
        &'a self,
        path: &'a DavPath,
        _meta: ReadDirMeta,
    ) -> FsFuture<'a, FsStream<Box<dyn DavDirEntry>>> {
        Box::pin(async move {
            let path = path_of(path)?;
            if !self.node(&path)?.is_dir() {
                return Err(FsError::Forbidden);
            }
            let nodes: Vec<Node> =
                self.0.index.read(|t| t.list(&path).into_iter().cloned().collect());
            let nodes: Vec<Node> =
                nodes.into_iter().filter(|n| n.path != names::HIDDEN_ROOT).collect();
            self.0.warm(&nodes);
            let entries = nodes.into_iter().map(|n| Ok(Box::new(Entry(n)) as Box<dyn DavDirEntry>));
            Ok(Box::pin(futures_util::stream::iter(entries)) as FsStream<_>)
        })
    }

    fn metadata<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, Box<dyn DavMetaData>> {
        Box::pin(async move {
            let node = self.node(&path_of(path)?)?;
            Ok(Box::new(Metadata::of(&node)) as Box<dyn DavMetaData>)
        })
    }

    fn symlink_metadata<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, Box<dyn DavMetaData>> {
        self.metadata(path)
    }

    fn create_dir<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, ()> {
        Box::pin(async move {
            let path = path_of(path)?;
            Ok(self.0.index.update(|t| t.mkdir(&path))?)
        })
    }

    fn remove_dir<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, ()> {
        Box::pin(async move {
            let path = path_of(path)?;
            if self.0.index.read(|t| !t.list(&path).is_empty()) {
                return Err(FsError::Exists);
            }
            Ok(self.0.remove(&path).await?)
        })
    }

    fn remove_file<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, ()> {
        Box::pin(async move { Ok(self.0.remove(&path_of(path)?).await?) })
    }

    fn remove_tree<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, ()> {
        self.remove_file(path)
    }

    fn rename<'a>(&'a self, from: &'a DavPath, to: &'a DavPath) -> FsFuture<'a, ()> {
        Box::pin(async move {
            let (from, to) = (path_of(from)?, path_of(to)?);
            let (replaced, renamed) = self.0.index.update(|t| {
                let replaces = names::key(&from) != names::key(&to) && t.get(&to).is_some();
                let replaced = t.rename(&from, &to, true)?;
                if replaces {
                    folders::removed(t, &to);
                }
                Ok((replaced, folders::moved(t, &from, &to)))
            })?;
            self.0.discard_later(replaced);
            if let Some(folder) = renamed {
                self.0.folders.rename_channel(&folder).await;
            }
            Ok(())
        })
    }

    fn rename_replace<'a>(&'a self, from: &'a DavPath, to: &'a DavPath) -> FsFuture<'a, ()> {
        self.rename(from, to)
    }

    fn copy<'a>(&'a self, from: &'a DavPath, to: &'a DavPath) -> FsFuture<'a, ()> {
        Box::pin(async move {
            let (from, to) = (path_of(from)?, path_of(to)?);
            let replaced = self.0.index.update(|t| t.copy(&from, &to, true))?;
            self.0.discard_later(replaced);
            Ok(())
        })
    }

    fn copy_tree<'a>(&'a self, from: &'a DavPath, to: &'a DavPath) -> FsFuture<'a, ()> {
        self.copy(from, to)
    }

    fn set_modified<'a>(&'a self, path: &'a DavPath, tm: SystemTime) -> FsFuture<'a, ()> {
        Box::pin(async move {
            let path = path_of(path)?;
            let at = tm.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
            Ok(self.0.index.update(|t| t.set_modified(&path, at))?)
        })
    }

    fn get_quota(&'_ self) -> FsFuture<'_, (u64, Option<u64>)> {
        Box::pin(async move {
            let used = self.0.index.read(|t| t.stats()).bytes;
            Ok((used, Some(CAPACITY.saturating_sub(used))))
        })
    }
}

impl DriveFs {
    async fn open_upload(&self, path: String, options: &OpenOptions) -> FsResult<UploadFile> {
        if !options.truncate || options.append {
            return Err(FsError::NotImplemented);
        }
        let existing = self.node(&path).ok();
        if existing.as_ref().is_some_and(Node::is_dir) {
            return Err(FsError::Forbidden);
        }
        if existing.is_some() && options.create_new {
            return Err(FsError::Exists);
        }
        // rclone can send a file before the request that creates its folder has finished.
        let folder = names::parent(&path).to_owned();
        if self.node(&folder).is_err() {
            self.0.index.update(|t| t.mkdir_all(&folder))?;
        }
        let key = if self.0.index.read(|t| t.meta.vault.as_ref().is_some_and(|v| v.active)) {
            // Never fall back to a plain upload when the user asked for encryption.
            Some(self.0.key.read().clone().ok_or(Error::Locked)?)
        } else {
            None
        };
        let target = UploadTarget {
            remote: self.0.remote.clone(),
            chat: self.0.folders.channel_for(&path).await,
            key,
            path: path.clone(),
            caption: None,
        };
        let transfer =
            self.0.transfers.start(Direction::Upload, names::file_name(&path), options.size);
        Ok(UploadFile {
            drive: self.0.clone(),
            path,
            upload: Some(Upload::new(target, options.size)),
            transfer,
        })
    }
}

#[derive(Clone, Debug)]
struct Metadata {
    dir: bool,
    size: u64,
    modified: i64,
    created: i64,
}

impl Metadata {
    fn of(node: &Node) -> Self {
        Self {
            dir: node.is_dir(),
            size: node.size(),
            modified: node.modified,
            created: node.created,
        }
    }
}

fn time(ms: i64) -> FsResult<SystemTime> {
    Ok(UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64))
}

impl DavMetaData for Metadata {
    fn len(&self) -> u64 {
        self.size
    }

    fn modified(&self) -> FsResult<SystemTime> {
        time(self.modified)
    }

    fn created(&self) -> FsResult<SystemTime> {
        time(self.created)
    }

    fn is_dir(&self) -> bool {
        self.dir
    }

    fn is_symlink(&self) -> bool {
        false
    }
}

struct Entry(Node);

impl DavDirEntry for Entry {
    fn name(&self) -> Vec<u8> {
        self.0.name().as_bytes().to_vec()
    }

    fn metadata(&'_ self) -> FsFuture<'_, Box<dyn DavMetaData>> {
        Box::pin(async move { Ok(Box::new(Metadata::of(&self.0)) as Box<dyn DavMetaData>) })
    }
}

struct Download {
    drive: Arc<Drive>,
    node: Node,
    position: u64,
    /// Bytes read in a row. Read-ahead starts once the access looks like a copy or playback.
    streak: u64,
    transfer: Option<TransferGuard>,
}

impl Download {
    fn new(drive: Arc<Drive>, node: Node) -> Self {
        Self { drive, node, position: 0, streak: 0, transfer: None }
    }
}

impl std::fmt::Debug for Download {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Download({} @ {})", self.node.path, self.position)
    }
}

impl DavFile for Download {
    fn metadata(&'_ mut self) -> FsFuture<'_, Box<dyn DavMetaData>> {
        Box::pin(async move { Ok(Box::new(Metadata::of(&self.node)) as Box<dyn DavMetaData>) })
    }

    fn read_bytes(&'_ mut self, count: usize) -> FsFuture<'_, Bytes> {
        Box::pin(async move {
            let sequential = self.streak >= 1024 * 1024;
            let data =
                self.drive.reader.read(self.node.parts(), self.position, count, sequential).await?;
            let len = data.len() as u64;
            self.position += len;
            self.streak += len;
            if self.transfer.is_none() && self.streak >= SHOW_DOWNLOADS_FROM {
                let guard = self.drive.transfers.start(
                    Direction::Download,
                    self.node.name(),
                    Some(self.node.size()),
                );
                guard.add(self.position - len);
                self.transfer = Some(guard);
            }
            if let Some(transfer) = &self.transfer {
                transfer.add(len);
            }
            Ok(data)
        })
    }

    fn seek(&'_ mut self, pos: SeekFrom) -> FsFuture<'_, u64> {
        Box::pin(async move {
            let target = match pos {
                SeekFrom::Start(n) => Some(n),
                SeekFrom::End(n) => self.node.size().checked_add_signed(n),
                SeekFrom::Current(n) => self.position.checked_add_signed(n),
            };
            self.position = target.ok_or(FsError::GeneralFailure)?;
            Ok(self.position)
        })
    }

    fn write_buf(&'_ mut self, _: Box<dyn Buf + Send>) -> FsFuture<'_, ()> {
        Box::pin(async { Err(FsError::Forbidden) })
    }

    fn write_bytes(&'_ mut self, _: Bytes) -> FsFuture<'_, ()> {
        Box::pin(async { Err(FsError::Forbidden) })
    }

    fn flush(&'_ mut self) -> FsFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// A file being written. It appears on the drive only after Telegram has all of it.
struct UploadFile {
    drive: Arc<Drive>,
    path: String,
    upload: Option<Upload>,
    transfer: TransferGuard,
}

impl std::fmt::Debug for UploadFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Upload({})", self.path)
    }
}

impl DavFile for UploadFile {
    fn metadata(&'_ mut self) -> FsFuture<'_, Box<dyn DavMetaData>> {
        Box::pin(async move {
            let now = crate::now_ms();
            let size = self.upload.as_ref().map_or(0, Upload::received);
            Ok(Box::new(Metadata { dir: false, size, modified: now, created: now })
                as Box<dyn DavMetaData>)
        })
    }

    fn write_buf(&'_ mut self, mut buf: Box<dyn Buf + Send>) -> FsFuture<'_, ()> {
        let data = buf.copy_to_bytes(buf.remaining());
        self.write_bytes(data)
    }

    fn write_bytes(&'_ mut self, buf: Bytes) -> FsFuture<'_, ()> {
        Box::pin(async move {
            let len = buf.len() as u64;
            self.upload.as_mut().ok_or(FsError::GeneralFailure)?.write(buf).await?;
            self.transfer.add(len);
            Ok(())
        })
    }

    fn read_bytes(&'_ mut self, _: usize) -> FsFuture<'_, Bytes> {
        Box::pin(async { Err(FsError::Forbidden) })
    }

    fn seek(&'_ mut self, _: SeekFrom) -> FsFuture<'_, u64> {
        Box::pin(async { Err(FsError::NotImplemented) })
    }

    fn flush(&'_ mut self) -> FsFuture<'_, ()> {
        Box::pin(async move {
            let Some(mut upload) = self.upload.take() else { return Ok(()) };
            let size = upload.received();
            let parts = upload.finish().await?;
            let replaced =
                self.drive.index.update(|t| t.put_file(&self.path, size, parts.clone(), None));
            match replaced {
                Ok(old) => self.drive.discard_later(old),
                Err(e) => {
                    self.drive.discard(parts).await;
                    return Err(e.into());
                }
            }
            Ok(())
        })
    }
}

/// The loopback server rclone connects to. Dropping it closes the server.
pub struct DriveServer {
    pub port: u16,
    pub token: String,
    task: JoinHandle<()>,
}

impl DriveServer {
    pub async fn start(drive: Arc<Drive>) -> Result<Self> {
        let token: String =
            crypto::random::<32>().iter().map(|byte| format!("{byte:02x}")).collect();
        let dav = DavHandler::builder()
            .filesystem(Box::new(DriveFs(drive)))
            .locksystem(FakeLs::new())
            .read_buf_size(256 * 1024)
            .build_handler();
        let app = Router::new()
            .fallback(move |request: Request| {
                let dav = dav.clone();
                async move { dav.handle(request).await.map(axum::body::Body::new) }
            })
            .layer(middleware::from_fn_with_state(Arc::<str>::from(&*token), authorize));
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let task = tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app).await {
                tracing::error!("The drive server stopped: {e}");
            }
        });
        Ok(Self { port, token, task })
    }
}

impl Drop for DriveServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Any program on this computer can reach the port, so every request needs the token.
async fn authorize(State(token): State<Arc<str>>, request: Request, next: Next) -> Response {
    let sent = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default();
    let same = sent.len() == token.len()
        && sent.bytes().zip(token.bytes()).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0;
    if same { next.run(request).await } else { StatusCode::UNAUTHORIZED.into_response() }
}

/// A file's path and one of the parts it is stored in.
type Stored = (String, Part);

/// Removes files whose messages were deleted in Telegram.
pub async fn reconcile(index: &Index, remote: &dyn Remote) -> Result<usize> {
    let mut groups: Vec<(Option<ChatRef>, Vec<Stored>)> = Vec::new();
    index.read(|t| {
        for node in t.iter() {
            let NodeKind::File { parts, .. } = &node.kind else { continue };
            for part in parts.iter().filter(|p| p.owned) {
                let entry = (node.path.clone(), part.clone());
                match groups.iter_mut().find(|(chat, _)| *chat == part.chat) {
                    Some((_, list)) => list.push(entry),
                    None => groups.push((part.chat.clone(), vec![entry])),
                }
            }
        }
    });
    let mut gone = Vec::new();
    for (chat, entries) in groups {
        for batch in entries.chunks(100) {
            let ids: Vec<i32> = batch.iter().map(|(_, p)| p.msg).collect();
            let alive = remote.exists(chat.as_ref(), &ids).await?;
            gone.extend(
                batch.iter().zip(alive).filter(|(_, alive)| !alive).map(|(entry, _)| entry.clone()),
            );
        }
    }
    let mut removed = 0;
    for (path, part) in gone {
        // The file may have been replaced while Telegram was answering.
        let current = index.read(|t| t.get(&path).is_some_and(|n| n.parts().contains(&part)));
        if current {
            let rest = index.update(|t| t.remove(&path))?;
            discard_unused(index, remote, rest).await;
            removed += 1;
        }
    }
    Ok(removed)
}
