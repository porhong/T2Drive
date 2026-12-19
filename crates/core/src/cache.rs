//! Small on-disk cache for the chunks Windows reads to draw icons, thumbnails and properties.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

use bytes::Bytes;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy)]
struct Entry {
    size: u64,
    used: SystemTime,
}

pub struct DiskCache {
    dir: PathBuf,
    limit: AtomicU64,
    entries: Mutex<HashMap<String, Entry>>,
}

impl DiskCache {
    /// A limit of zero turns the cache off.
    pub fn open(dir: PathBuf, limit: u64) -> Self {
        let mut entries = HashMap::new();
        for file in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if name.ends_with(".chunk.tmp") {
                let _ = std::fs::remove_file(file.path());
            } else if name.ends_with(".chunk")
                && let Ok(meta) = file.metadata()
            {
                let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                entries.insert(name, Entry { size: meta.len(), used });
            }
        }
        Self { dir, limit: AtomicU64::new(limit), entries: Mutex::new(entries) }
    }

    pub fn size(&self) -> u64 {
        self.entries.lock().values().map(|e| e.size).sum()
    }

    pub async fn set_limit(&self, limit: u64) {
        self.limit.store(limit, Ordering::Relaxed);
        self.trim(limit).await;
    }

    pub async fn get(&self, key: &str) -> Option<Bytes> {
        let name = file_name(key);
        self.entries.lock().get_mut(&name)?.used = SystemTime::now();
        match tokio::fs::read(self.dir.join(&name)).await {
            Ok(data) => Some(data.into()),
            Err(_) => {
                self.entries.lock().remove(&name);
                None
            }
        }
    }

    /// Failing to cache is never an error for the caller.
    pub async fn put(&self, key: &str, data: &Bytes) {
        let limit = self.limit.load(Ordering::Relaxed);
        if limit == 0 || data.is_empty() {
            return;
        }
        let name = file_name(key);
        let tmp = self.dir.join(format!("{name}.tmp"));
        let write = async {
            tokio::fs::create_dir_all(&self.dir).await?;
            tokio::fs::write(&tmp, data).await?;
            tokio::fs::rename(&tmp, self.dir.join(&name)).await
        };
        if let Err(e) = write.await {
            tracing::debug!("chunk not cached: {e}");
            let _ = tokio::fs::remove_file(&tmp).await;
            return;
        }
        let entry = Entry { size: data.len() as u64, used: SystemTime::now() };
        self.entries.lock().insert(name, entry);
        if self.size() > limit {
            self.trim(limit / 10 * 9).await;
        }
    }

    pub async fn clear(&self) {
        self.trim(0).await;
    }

    /// Removes the least recently used chunks until at most `target` bytes remain.
    async fn trim(&self, target: u64) {
        let doomed: Vec<String> = {
            let mut entries = self.entries.lock();
            let mut total: u64 = entries.values().map(|e| e.size).sum();
            let mut order: Vec<(String, Entry)> =
                entries.iter().map(|(k, v)| (k.clone(), *v)).collect();
            order.sort_by_key(|(_, e)| e.used);
            let mut doomed = Vec::new();
            for (name, entry) in order {
                if total <= target {
                    break;
                }
                total -= entry.size;
                entries.remove(&name);
                doomed.push(name);
            }
            doomed
        };
        for name in doomed {
            let _ = tokio::fs::remove_file(self.dir.join(name)).await;
        }
    }
}

fn file_name(key: &str) -> String {
    let hash = Sha256::digest(key.as_bytes());
    let mut name: String = hash[..16].iter().map(|b| format!("{b:02x}")).collect();
    name.push_str(".chunk");
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn evicts_the_least_recently_used_chunk() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path().into(), 250);
        let chunk = Bytes::from(vec![1u8; 100]);
        let pause = || tokio::time::sleep(std::time::Duration::from_millis(20));
        for key in ["a", "b"] {
            cache.put(key, &chunk).await;
            pause().await;
        }
        assert!(cache.get("a").await.is_some());
        pause().await;
        cache.put("c", &chunk).await;
        assert!(cache.get("b").await.is_none());
        assert!(cache.get("a").await.is_some());

        let reopened = DiskCache::open(dir.path().into(), 250);
        assert_eq!(reopened.size(), 200);
        reopened.clear().await;
        assert_eq!(reopened.size(), 0);
    }
}
