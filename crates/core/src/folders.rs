//! Top-level folders backed by private channels, in both directions.
//!
//! A folder made on the drive gets a channel when its first file arrives. A private channel made
//! on the phone becomes a folder. T2Drive never deletes a channel.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use tokio::{sync::Mutex, time::Instant};

use crate::{
    Error, Result,
    index::{FolderChannel, Index, Part},
    names::{IMPORT_ROOT, file_name, join, key, normalize, safe_name, top_folder},
    now_ms,
    remote::{ChatRef, Remote},
    upload::CAPTION_PREFIX,
};

/// Telegram limits how fast channels can be created. After a refusal, use the main channel.
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(600);

pub struct Folders {
    index: Arc<Index>,
    remote: Arc<dyn Remote>,
    enabled: Arc<AtomicBool>,
    /// Held while creating, so two uploads to a new folder share one channel.
    creating: Mutex<Option<Instant>>,
}

impl Folders {
    pub fn new(index: Arc<Index>, remote: Arc<dyn Remote>, enabled: Arc<AtomicBool>) -> Self {
        Self { index, remote, enabled, creating: Mutex::new(None) }
    }

    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    fn find(&self, top: &str) -> Option<FolderChannel> {
        self.index.read(|t| {
            let mut matches = t.meta.folders.values().filter(|f| key(&f.path) == key(top));
            let first = matches.next()?;
            Some(matches.find(|f| !f.detached).filter(|_| first.detached).unwrap_or(first).clone())
        })
    }

    fn save(&self, folder: FolderChannel) -> Result<()> {
        self.index.update(|t| {
            t.meta.folders.insert(folder.chat.key(), folder);
            Ok(())
        })
    }

    /// Channel for a new file at `path`. `None` means the main channel.
    pub async fn channel_for(&self, path: &str) -> Option<ChatRef> {
        let top = top_folder(path).filter(|top| self.enabled() && normalize(path) != *top)?;
        let mut refused = self.creating.lock().await;
        if let Some(mut folder) = self.find(&top) {
            if folder.detached {
                folder.detached = false;
                folder.touched = now_ms();
                self.save(folder.clone()).ok()?;
            }
            return Some(folder.chat);
        }
        if refused.is_some_and(|at| at.elapsed() < RETRY_AFTER) {
            return None;
        }
        let title = file_name(&top).to_owned();
        match self.remote.create_channel(&title).await {
            Ok(chat) => {
                let folder = FolderChannel {
                    path: top,
                    title,
                    chat: chat.clone(),
                    last_id: 0,
                    detached: false,
                    touched: now_ms(),
                };
                self.save(folder).ok()?;
                Some(chat)
            }
            Err(e) => {
                tracing::warn!("No channel for {top} ({e}); using the main channel for now.");
                *refused = Some(Instant::now());
                None
            }
        }
    }

    /// Follows a rename on the drive with a rename of the channel.
    pub async fn renamed(&self, from: &str, to: &str) -> Result<()> {
        let Some(mut folder) = top_folder(from).and_then(|top| self.find(&top)) else {
            return Ok(());
        };
        if key(from) != key(&folder.path) || folder.detached {
            return Ok(());
        }
        folder.touched = now_ms();
        if top_folder(to).is_some_and(|top| top == normalize(to)) {
            folder.path = normalize(to);
            folder.title = file_name(&folder.path).to_owned();
            self.save(folder.clone())?;
            if let Err(e) = self.remote.rename_channel(&folder.chat, &folder.title).await {
                tracing::warn!("The channel for {} was not renamed: {e}", folder.path);
            }
        } else {
            // It is a subfolder now. Its files stay where they are and keep working.
            folder.detached = true;
            self.save(folder)?;
        }
        Ok(())
    }

    /// Call after removing `path`. The channel itself stays in Telegram.
    pub fn detach(&self, path: &str) -> Result<()> {
        let Some(mut folder) = self.find(path).filter(|f| !f.detached) else { return Ok(()) };
        folder.detached = true;
        folder.touched = now_ms();
        self.save(folder)
    }

    /// Puts a removed folder back and imports its channel again.
    pub fn restore(&self, channel: &str) -> Result<()> {
        self.index.update(|t| {
            let folder = t
                .meta
                .folders
                .get(channel)
                .cloned()
                .ok_or_else(|| Error::NotFound("that folder".into()))?;
            if t.get(&folder.path).is_some() {
                return Err(Error::Exists(folder.path));
            }
            t.clear_tombstones(&folder.path);
            t.mkdir_all(&folder.path)?;
            t.meta.folders.insert(
                channel.to_owned(),
                FolderChannel { detached: false, last_id: 0, touched: now_ms(), ..folder },
            );
            Ok(())
        })
    }

    /// Picks up new, renamed and deleted channels, then new files posted in them.
    pub async fn refresh(&self) -> Result<()> {
        if !self.enabled() {
            return Ok(());
        }
        self.discover().await?;
        self.import().await
    }

    async fn discover(&self) -> Result<()> {
        let channels = self.remote.own_channels().await?;
        for channel in &channels {
            let id = channel.chat.key();
            let (known, importing) = self.index.read(|t| {
                (
                    t.meta.folders.get(&id).cloned(),
                    t.meta.imports.get(&id).is_some_and(|i| i.enabled),
                )
            });
            match known {
                Some(folder) if !folder.detached && folder.title != channel.title => {
                    self.follow_channel_title(folder, &channel.title)?;
                }
                Some(_) => {}
                None if importing => {}
                None => {
                    let mut name = safe_name(&channel.title, "Channel");
                    if key(&format!("/{name}")) == key(IMPORT_ROOT) {
                        name.push_str(" channel");
                    }
                    self.index.update(|t| {
                        let path = t.free_path(&format!("/{name}"));
                        t.mkdir_all(&path)?;
                        let folder = FolderChannel {
                            path,
                            title: channel.title.clone(),
                            chat: channel.chat.clone(),
                            last_id: 0,
                            detached: false,
                            touched: now_ms(),
                        };
                        t.meta.folders.insert(id, folder);
                        Ok(())
                    })?;
                }
            }
        }

        let known: Vec<FolderChannel> =
            self.index.read(|t| t.meta.folders.values().cloned().collect());
        for folder in known {
            let id = folder.chat.key();
            if channels.iter().any(|c| c.chat.key() == id)
                || self.remote.channel_exists(&folder.chat).await?
            {
                continue;
            }
            tracing::info!("The channel for {} was deleted in Telegram.", folder.path);
            self.index.update(|t| {
                t.meta.folders.remove(&id);
                // Only files that lived in that channel are gone.
                let lost: Vec<String> = t
                    .iter()
                    .filter(|n| {
                        n.parts().iter().any(|p| p.chat.as_ref().is_some_and(|c| c.key() == id))
                    })
                    .map(|n| n.path.clone())
                    .collect();
                for path in lost {
                    t.remove(&path)?;
                }
                if !folder.detached
                    && t.list(&folder.path).is_empty()
                    && t.get(&folder.path).is_some()
                {
                    t.remove(&folder.path)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    fn follow_channel_title(&self, mut folder: FolderChannel, title: &str) -> Result<()> {
        self.index.update(|t| {
            let wanted = format!("/{}", safe_name(title, "Channel"));
            if t.get(&folder.path).is_some() {
                let same = key(&wanted) == key(&folder.path);
                let target = if same { wanted } else { t.free_path(&wanted) };
                t.rename(&folder.path, &target, false)?;
                folder.path = target;
            }
            folder.title = title.to_owned();
            folder.touched = now_ms();
            t.meta.folders.insert(folder.chat.key(), folder);
            Ok(())
        })
    }

    async fn import(&self) -> Result<()> {
        let folders: Vec<FolderChannel> =
            self.index.read(|t| t.meta.folders.values().filter(|f| !f.detached).cloned().collect());
        for folder in folders {
            let id = folder.chat.key();
            let mut after = folder.last_id;
            loop {
                let page = self.remote.media_page(&folder.chat, after).await?;
                if page.last_id > after {
                    after = page.last_id;
                    self.index.update(|t| {
                        // Read the folder again: it may have been renamed or removed meanwhile.
                        let Some(current) = t.meta.folders.get(&id).cloned() else { return Ok(()) };
                        if current.detached {
                            return Ok(());
                        }
                        let used = t.used_messages();
                        t.mkdir_all(&current.path)?;
                        for item in page.items {
                            let part = Part {
                                chat: Some(folder.chat.clone()),
                                msg: item.id,
                                size: item.size,
                                owned: true,
                                salt: None,
                            };
                            // Uploads made by T2Drive arrive through the index, with their path.
                            if item.caption.starts_with(CAPTION_PREFIX)
                                || used.contains(&part.message().key())
                            {
                                continue;
                            }
                            let name = safe_name(&item.name, &format!("file_{}", item.id));
                            let path = t.free_path(&join(&current.path, &name));
                            t.put_file(&path, item.size, vec![part], Some(item.date))?;
                        }
                        if let Some(current) = t.meta.folders.get_mut(&id) {
                            current.last_id = current.last_id.max(after);
                        }
                        Ok(())
                    })?;
                }
                if page.done {
                    break;
                }
            }
        }
        Ok(())
    }
}
