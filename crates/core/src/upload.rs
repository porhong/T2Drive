//! Streaming uploads. Bytes go to Telegram as they arrive; nothing is written to disk.

use std::sync::Arc;

use bytes::{Bytes, BytesMut};
use tokio::task::JoinSet;

use crate::{
    Error, Result,
    crypto::{self, BLOCK, MasterKey, PartCipher},
    index::Part,
    remote::{BIG_FILE, CHUNK, ChatRef, Remote, UploadedFile},
};

/// Original bytes per Telegram message. Stays below the 2 GB (4000 chunk) limit even when
/// encrypted, and is a whole number of encryption blocks.
pub const PART_SIZE: u64 = 1900 * 1024 * 1024;
/// Starts every caption T2Drive writes, so imports can tell its uploads apart.
pub const CAPTION_PREFIX: &str = "T2Drive";
pub const INDEX_NAME: &str = "t2drive-index.json";
const PARALLEL: usize = 6;

pub struct UploadTarget {
    pub remote: Arc<dyn Remote>,
    pub chat: Option<ChatRef>,
    pub key: Option<MasterKey>,
    /// Path on the drive, used for the message's file name and caption.
    pub path: String,
    /// Replaces the caption that would otherwise name the path.
    pub caption: Option<String>,
}

/// Splits one file into as many messages as it needs.
pub struct Upload {
    target: UploadTarget,
    size_hint: Option<u64>,
    part_size: u64,
    current: Option<PartUpload>,
    finished: Vec<Part>,
    received: u64,
}

impl Upload {
    pub fn new(target: UploadTarget, size_hint: Option<u64>) -> Self {
        Self::with_part_size(target, size_hint, PART_SIZE)
    }

    pub fn with_part_size(target: UploadTarget, size_hint: Option<u64>, part_size: u64) -> Self {
        Self { target, size_hint, part_size, current: None, finished: Vec::new(), received: 0 }
    }

    pub fn received(&self) -> u64 {
        self.received
    }

    pub async fn write(&mut self, mut data: Bytes) -> Result<()> {
        while !data.is_empty() {
            // A full part is posted only once more data follows, so that a file which fits
            // exactly is not named like the first of several parts.
            if self.current.as_ref().is_some_and(|part| part.received == self.part_size) {
                self.finish_part(false).await?;
            }
            let hint = self.size_hint.map(|s| s.saturating_sub(self.received).min(self.part_size));
            let current = self.current.get_or_insert_with(|| {
                PartUpload::new(self.target.remote.clone(), self.target.key.as_ref(), hint)
            });
            let room = self.part_size - current.received;
            let take = data.split_to(room.min(data.len() as u64) as usize);
            self.received += take.len() as u64;
            current.write(take).await?;
        }
        Ok(())
    }

    /// Posts the last message and returns every part in order.
    pub async fn finish(&mut self) -> Result<Vec<Part>> {
        if let Some(expected) = self.size_hint
            && expected != self.received
        {
            return Err(Error::Invalid(format!(
                "The upload stopped early ({} of {expected} bytes).",
                self.received
            )));
        }
        self.finish_part(true).await?;
        Ok(std::mem::take(&mut self.finished))
    }

    async fn finish_part(&mut self, last: bool) -> Result<()> {
        let Some(part) = self.current.take() else { return Ok(()) };
        let number = self.finished.len() + 1;
        let single = number == 1 && last;
        let name = crate::names::file_name(&self.target.path);
        let path = &self.target.path;
        let (name, caption) = if self.target.key.is_some() {
            let id = u64::from_be_bytes(crypto::random());
            (format!("{id:016x}.t2d"), format!("{CAPTION_PREFIX} encrypted file"))
        } else if single {
            (name.to_owned(), format!("{CAPTION_PREFIX}: {path}"))
        } else {
            (format!("{name}.part{number:03}"), format!("{CAPTION_PREFIX}: {path} (part {number})"))
        };
        let caption = self.target.caption.clone().unwrap_or(caption);
        let stored = part.finish(&self.target, name, &caption).await?;
        self.finished.push(stored);
        Ok(())
    }
}

/// Uploads a copy of the index to the main channel and returns its message id.
pub async fn send_index(remote: Arc<dyn Remote>, json: Vec<u8>) -> Result<i32> {
    let target = UploadTarget {
        remote,
        chat: None,
        key: None,
        path: format!("/{INDEX_NAME}"),
        caption: Some(format!("{CAPTION_PREFIX} index. Keep this message.")),
    };
    let mut upload = Upload::new(target, Some(json.len() as u64));
    upload.write(json.into()).await?;
    let parts = upload.finish().await?;
    parts.first().map(|p| p.msg).ok_or(Error::Corrupt)
}

impl Drop for Upload {
    /// An abandoned upload must not leave messages nobody can see.
    fn drop(&mut self) {
        if self.finished.is_empty() {
            return;
        }
        let ids: Vec<i32> = self.finished.iter().map(|p| p.msg).collect();
        let (remote, chat) = (self.target.remote.clone(), self.target.chat.clone());
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(e) = remote.delete(chat.as_ref(), &ids).await {
                    tracing::warn!("Could not remove an unfinished upload: {e}");
                }
            });
        }
    }
}

struct PartUpload {
    remote: Arc<dyn Remote>,
    file_id: i64,
    sealer: Option<(PartCipher, String)>,
    /// Waiting for a full encryption block. Unused without encryption.
    plain: BytesMut,
    blocks: u64,
    /// Ready to send.
    stored: BytesMut,
    total: Option<i32>,
    big: Option<bool>,
    sent: i32,
    stored_size: u64,
    received: u64,
    /// Dropping the set cancels the requests still in flight.
    in_flight: JoinSet<Result<()>>,
}

impl PartUpload {
    fn new(remote: Arc<dyn Remote>, key: Option<&MasterKey>, size_hint: Option<u64>) -> Self {
        let stored_hint = size_hint.map(|s| if key.is_some() { crypto::sealed_size(s) } else { s });
        Self {
            remote,
            file_id: i64::from_be_bytes(crypto::random()) & i64::MAX,
            sealer: key.map(PartCipher::create),
            plain: BytesMut::new(),
            blocks: 0,
            stored: BytesMut::new(),
            total: stored_hint.map(|s| s.div_ceil(CHUNK as u64) as i32),
            big: stored_hint.map(|s| s > BIG_FILE),
            sent: 0,
            stored_size: 0,
            received: 0,
            in_flight: JoinSet::new(),
        }
    }

    async fn write(&mut self, data: Bytes) -> Result<()> {
        self.received += data.len() as u64;
        if self.sealer.is_some() {
            self.plain.extend_from_slice(&data);
            while self.plain.len() >= BLOCK {
                let block = self.plain.split_to(BLOCK);
                self.seal(&block);
            }
        } else {
            self.stored_size += data.len() as u64;
            self.stored.extend_from_slice(&data);
        }
        if self.big.is_none() && self.stored_size > BIG_FILE {
            self.big = Some(true);
        }
        // The last chunk is always held back because it may have to announce the total.
        while self.big.is_some() && self.stored.len() > CHUNK {
            self.send_chunk(CHUNK, self.total).await?;
        }
        Ok(())
    }

    fn seal(&mut self, block: &[u8]) {
        if let Some((cipher, _)) = &self.sealer {
            let sealed = cipher.seal_block(self.blocks, block);
            self.blocks += 1;
            self.stored_size += sealed.len() as u64;
            self.stored.extend_from_slice(&sealed);
        }
    }

    async fn send_chunk(&mut self, len: usize, total: Option<i32>) -> Result<()> {
        while self.in_flight.len() >= PARALLEL {
            self.reap().await?;
        }
        let data = self.stored.split_to(len).freeze();
        let (remote, file_id, index) = (self.remote.clone(), self.file_id, self.sent);
        let big = self.big.unwrap_or(false);
        self.sent += 1;
        self.in_flight
            .spawn(async move { remote.save_chunk(file_id, index, total, big, data).await });
        Ok(())
    }

    async fn reap(&mut self) -> Result<()> {
        match self.in_flight.join_next().await {
            Some(Ok(result)) => result,
            Some(Err(e)) => Err(Error::Telegram(format!("The upload was interrupted: {e}"))),
            None => Ok(()),
        }
    }

    async fn finish(mut self, target: &UploadTarget, name: String, caption: &str) -> Result<Part> {
        if !self.plain.is_empty() {
            let block = self.plain.split();
            self.seal(&block);
        }
        let big = *self.big.get_or_insert(false);
        let total = self.sent + self.stored.len().div_ceil(CHUNK) as i32;
        while !self.stored.is_empty() {
            let len = self.stored.len().min(CHUNK);
            self.send_chunk(len, Some(total)).await?;
        }
        while !self.in_flight.is_empty() {
            self.reap().await?;
        }
        let file = UploadedFile { file_id: self.file_id, chunks: self.sent, big, name };
        let msg = self.remote.send_file(target.chat.as_ref(), file, caption).await?;
        Ok(Part {
            chat: target.chat.clone(),
            msg,
            size: self.received,
            owned: true,
            salt: self.sealer.take().map(|(_, salt)| salt),
        })
    }
}
