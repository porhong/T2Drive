//! Random-access reads of stored files, with read-ahead for sequential access.

use std::{num::NonZeroUsize, sync::Arc};

use bytes::{Bytes, BytesMut};
use lru::LruCache;
use parking_lot::{Mutex, RwLock};
use tokio::sync::OnceCell;

use crate::{
    Error, Result,
    cache::DiskCache,
    crypto::{self, BLOCK, MasterKey, PartCipher, SEALED_BLOCK},
    index::Part,
    remote::{CHUNK, MessageRef, Remote},
};

const MEMORY_CHUNKS: NonZeroUsize = NonZeroUsize::new(64).unwrap();
const READ_AHEAD: u64 = 6;

pub type SharedKey = Arc<RwLock<Option<MasterKey>>>;

/// Fetches chunks once, even when several readers ask for the same one.
pub struct ChunkStore {
    remote: Arc<dyn Remote>,
    disk: Arc<DiskCache>,
    memory: Mutex<LruCache<String, Arc<OnceCell<Bytes>>>>,
}

impl ChunkStore {
    pub fn new(remote: Arc<dyn Remote>, disk: Arc<DiskCache>) -> Self {
        Self { remote, disk, memory: Mutex::new(LruCache::new(MEMORY_CHUNKS)) }
    }

    async fn get(&self, message: &MessageRef, index: u64, last: u64) -> Result<Bytes> {
        let key = format!("{}@{index}", message.key());
        let cell = self.memory.lock().get_or_insert(key.clone(), Default::default).clone();
        cell.get_or_try_init(|| async {
            // Explorer reads the start (and often the end) of every file it shows.
            let edge = index == 0 || index == last;
            if edge && let Some(hit) = self.disk.get(&key).await {
                return Ok(hit);
            }
            let data = self.remote.fetch_chunk(message, index as u32).await?;
            if edge {
                self.disk.put(&key, &data).await;
            }
            Ok(data)
        })
        .await
        .cloned()
    }
}

/// Everything needed to turn a list of parts back into bytes.
#[derive(Clone)]
pub struct FileReader {
    chunks: Arc<ChunkStore>,
    key: SharedKey,
}

impl FileReader {
    pub fn new(chunks: Arc<ChunkStore>, key: SharedKey) -> Self {
        Self { chunks, key }
    }

    /// Reads up to `count` bytes at `offset`. An empty result means end of file.
    /// `sequential` enables read-ahead.
    pub async fn read(
        &self,
        parts: &[Part],
        offset: u64,
        count: usize,
        sequential: bool,
    ) -> Result<Bytes> {
        let mut start = 0;
        for part in parts {
            if count > 0 && offset < start + part.size {
                let inner = offset - start;
                let count = (count as u64).min(part.size - inner) as usize;
                return self.read_part(part, inner, count, sequential).await;
            }
            start += part.size;
        }
        Ok(Bytes::new())
    }

    async fn read_part(
        &self,
        part: &Part,
        offset: u64,
        count: usize,
        sequential: bool,
    ) -> Result<Bytes> {
        let Some(salt) = &part.salt else {
            return self.stored(part, part.size, offset, count, sequential).await;
        };
        let cipher = {
            let key = self.key.read();
            PartCipher::open(key.as_ref().ok_or(Error::Locked)?, salt)?
        };
        let stored_size = crypto::sealed_size(part.size);
        let (block, sealed) = (BLOCK as u64, SEALED_BLOCK as u64);
        let first = offset / block;
        let last = (offset + count as u64 - 1) / block;
        let from = first * sealed;
        let until = ((last + 1) * sealed).min(stored_size);
        let data =
            self.stored(part, stored_size, from, (until - from) as usize, sequential).await?;
        let mut plain = BytesMut::with_capacity(data.len());
        for (i, sealed) in data.chunks(SEALED_BLOCK).enumerate() {
            plain.extend_from_slice(&cipher.open_block(first + i as u64, sealed)?);
        }
        let skip = (offset - first * block) as usize;
        Ok(plain.freeze().slice(skip..skip + count))
    }

    /// Reads exactly `count` stored bytes.
    async fn stored(
        &self,
        part: &Part,
        stored_size: u64,
        offset: u64,
        count: usize,
        sequential: bool,
    ) -> Result<Bytes> {
        let message = part.message();
        let chunk = CHUNK as u64;
        let last_chunk = stored_size.saturating_sub(1) / chunk;
        let until = offset + count as u64;
        let (first, last) = (offset / chunk, (until - 1) / chunk);

        let ahead = if sequential { last + READ_AHEAD } else { last };
        for index in (first + 1)..=ahead.min(last_chunk) {
            let (chunks, message) = (self.chunks.clone(), message.clone());
            tokio::spawn(async move {
                // A failure here is retried, and reported, by the read that needs the chunk.
                let _ = chunks.get(&message, index, last_chunk).await;
            });
        }

        let mut out = BytesMut::new();
        for index in first..=last {
            let data = self.chunks.get(&message, index, last_chunk).await?;
            let base = index * chunk;
            let from = offset.saturating_sub(base) as usize;
            let to = (until - base).min(chunk) as usize;
            if data.len() < to {
                return Err(Error::Corrupt);
            }
            if first == last {
                return Ok(data.slice(from..to));
            }
            out.extend_from_slice(&data[from..to]);
        }
        Ok(out.freeze())
    }

    /// Loads the first chunk of a file so its icon or thumbnail appears quickly.
    pub async fn warm(&self, part: &Part) {
        let size = if part.salt.is_some() { crypto::sealed_size(part.size) } else { part.size };
        let last = size.saturating_sub(1) / CHUNK as u64;
        let _ = self.chunks.get(&part.message(), 0, last).await;
    }
}
