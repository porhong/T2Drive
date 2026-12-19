//! One signed-in drive: the index, its copy in Telegram, and the server that exposes it.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use serde::Serialize;
use tokio::sync::Mutex;

use crate::{
    Error, Result,
    cache::DiskCache,
    config::Store,
    crypto::{MasterKey, Vault},
    drive::{self, Drive, DriveServer},
    folders::Folders,
    import::{self, ImportProgress},
    index::Index,
    reader::{ChunkStore, FileReader, SharedKey},
    remote::Remote,
    transfers::Transfers,
    upload::send_index,
};

pub struct WorkspaceOptions {
    pub remote: Arc<dyn Remote>,
    pub store: Arc<Store>,
    pub index_file: PathBuf,
    pub previews: Arc<DiskCache>,
    pub transfers: Transfers,
    pub folder_channels: Arc<AtomicBool>,
    /// The channel this computer used before was deleted, and its files with it.
    pub main_channel_lost: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Encryption {
    /// No password was ever set.
    None,
    /// A password exists, but this computer does not have the key.
    Locked,
    /// Unlocked. New files are encrypted.
    On,
    /// Unlocked. New files are stored as they are.
    Paused,
}

/// No real revision reaches this value, so it always reads as "not uploaded yet".
const NEVER: u64 = u64::MAX;

pub struct Workspace {
    pub index: Arc<Index>,
    pub folders: Arc<Folders>,
    pub server: DriveServer,
    remote: Arc<dyn Remote>,
    store: Arc<Store>,
    key: SharedKey,
    /// Revision that the newest copy in Telegram describes.
    uploaded: AtomicU64,
    syncing: Mutex<()>,
}

impl Workspace {
    /// Opens the drive. Fails rather than show a drive that may be out of date or empty.
    pub async fn open(options: WorkspaceOptions) -> Result<Self> {
        let WorkspaceOptions { remote, store, previews, transfers, folder_channels, .. } = options;
        let index = Arc::new(Index::open(options.index_file));
        if options.main_channel_lost {
            index.update(|t| t.forget_main_channel())?;
            index.save()?;
        }
        if options.main_channel_lost || !index.intact() {
            store.update_account(|a| a.index_msg = 0)?;
        }
        let account = store.account();
        let key: SharedKey = Arc::default();
        *key.write() = account.master_key.as_deref().and_then(MasterKey::from_base64);

        let folders = Arc::new(Folders::new(index.clone(), remote.clone(), folder_channels));
        let reader =
            FileReader::new(Arc::new(ChunkStore::new(remote.clone(), previews)), key.clone());
        let drive = Arc::new(Drive::new(
            index.clone(),
            remote.clone(),
            reader,
            transfers,
            key.clone(),
            folders.clone(),
        ));
        let server = DriveServer::start(drive).await?;
        let uploaded =
            if account.index_dirty || options.main_channel_lost { NEVER } else { index.revision() };
        let space = Self {
            index,
            folders,
            server,
            remote,
            store,
            key,
            uploaded: AtomicU64::new(uploaded),
            syncing: Mutex::new(()),
        };
        space.pull().await?;
        Ok(space)
    }

    pub fn has_changes(&self) -> bool {
        self.index.revision() != self.uploaded.load(Ordering::Acquire)
    }

    /// Writes the index to this computer.
    pub fn save(&self) -> Result<()> {
        let dirty = self.has_changes();
        if self.store.account().index_dirty != dirty {
            self.store.update_account(|a| a.index_dirty = dirty)?;
        }
        self.index.save()
    }

    /// Merges what other computers saved.
    pub async fn pull(&self) -> Result<()> {
        let _guard = self.syncing.lock().await;
        self.pull_locked().await
    }

    async fn pull_locked(&self) -> Result<()> {
        let known = self.store.account().index_msg;
        if let Some((id, json)) = self.remote.latest_index(known).await? {
            let matches = self.index.merge_json(&json)?;
            self.uploaded.store(matches.unwrap_or(NEVER), Ordering::Release);
            self.index.save()?;
            self.store.update_account(|a| {
                a.index_msg = id;
                a.index_dirty = matches.is_none();
            })?;
        }
        self.drop_stale_key();
        Ok(())
    }

    /// Uploads the index if it changed. Always merges first, so nobody's changes are lost.
    pub async fn push(&self) -> Result<()> {
        let _guard = self.syncing.lock().await;
        self.pull_locked().await?;
        if !self.has_changes() {
            return Ok(());
        }
        let (json, revision) = self.index.to_json()?;
        let old = self.store.account().index_msg;
        let id = send_index(self.remote.clone(), json).await?;
        self.uploaded.store(revision, Ordering::Release);
        self.store.update_account(|a| {
            a.index_msg = id;
            a.index_dirty = false;
        })?;
        if let Err(e) = self.remote.pin_index(id).await {
            tracing::warn!("The index was saved but not pinned: {e}");
        }
        if old > 0
            && let Err(e) = self.remote.delete(None, &[old]).await
        {
            tracing::warn!("The previous index was not deleted: {e}");
        }
        Ok(())
    }

    /// Picks up new channels and files, and renamed or deleted channels.
    pub async fn refresh_folders(&self) -> Result<()> {
        self.folders.refresh().await
    }

    pub async fn import(&self, progress: impl FnMut(ImportProgress)) -> Result<usize> {
        import::run(&self.index, self.remote.as_ref(), progress).await
    }

    /// Takes files off the drive whose messages were deleted in Telegram.
    pub async fn remove_missing(&self) -> Result<usize> {
        drive::reconcile(&self.index, self.remote.as_ref()).await
    }

    // ---- Encryption ----

    fn vault(&self) -> Option<Vault> {
        self.index.read(|t| t.meta.vault.clone())
    }

    pub fn encryption(&self) -> Encryption {
        match self.vault() {
            None => Encryption::None,
            Some(_) if self.key.read().is_none() => Encryption::Locked,
            Some(v) if v.active => Encryption::On,
            Some(_) => Encryption::Paused,
        }
    }

    /// Forgets a key that does not belong to this drive's password.
    fn drop_stale_key(&self) {
        let Some(vault) = self.vault() else { return };
        let mut key = self.key.write();
        if key.as_ref().is_some_and(|k| k.id() != vault.key_id) {
            *key = None;
        }
    }

    fn keep_key(&self, key: MasterKey) -> Result<()> {
        self.store.update_account(|a| a.master_key = Some(key.to_base64()))?;
        *self.key.write() = Some(key);
        Ok(())
    }

    /// Sets the first password. Encryption starts only once the locked key is safe in Telegram:
    /// files encrypted with a key that exists on one computer could be lost with it.
    pub async fn enable_encryption(&self, password: String) -> Result<()> {
        self.pull().await?;
        if self.vault().is_some() {
            return Err(Error::Invalid(
                "This drive already has an encryption password. Enter that one.".into(),
            ));
        }
        let key = MasterKey::generate();
        let mut vault = seal(key.clone(), password).await?;
        vault.set_active(false);
        self.set_vault(vault)?;
        self.keep_key(key)?;
        self.push().await?;
        self.set_encrypting(true)
    }

    pub async fn unlock(&self, password: String) -> Result<()> {
        let key = self.open_vault(password).await?;
        self.keep_key(key)
    }

    /// Files stay as they are: only the lock on the key changes.
    pub async fn change_password(&self, old: String, new: String) -> Result<()> {
        self.pull().await?;
        let key = self.open_vault(old).await?;
        let active = self.vault().is_some_and(|v| v.active);
        let mut vault = seal(key.clone(), new).await?;
        vault.set_active(active);
        self.set_vault(vault)?;
        self.keep_key(key)?;
        self.push().await
    }

    /// Chooses whether new files are encrypted, on every computer.
    pub fn set_encrypting(&self, active: bool) -> Result<()> {
        if self.key.read().is_none() {
            return Err(Error::Locked);
        }
        self.index.update(|t| {
            t.meta.vault.as_mut().ok_or(Error::Locked)?.set_active(active);
            Ok(())
        })
    }

    fn set_vault(&self, vault: Vault) -> Result<()> {
        self.index.update(|t| {
            t.meta.vault = Some(vault);
            Ok(())
        })
    }

    async fn open_vault(&self, password: String) -> Result<MasterKey> {
        let vault = self
            .vault()
            .ok_or_else(|| Error::Invalid("This drive has no encryption password.".into()))?;
        blocking(move || vault.open(&password)).await
    }
}

async fn seal(key: MasterKey, password: String) -> Result<Vault> {
    blocking(move || Vault::seal(&key, &password)).await
}

/// Deriving a key takes a moment by design, so keep it off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|e| Error::Io(std::io::Error::other(e)))?
}
