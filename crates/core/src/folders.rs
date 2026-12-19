//! Folders backed by private channels, in both directions.
//!
//! A main folder made on the drive gets a channel when its first file arrives. Other private
//! channels become folders when the user chooses them. A channel folder can be moved anywhere on
//! the drive and stays connected. T2Drive never deletes a channel.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use serde::Serialize;
use tokio::{sync::Mutex, time::Instant};

use crate::{
    Result,
    index::{FolderChannel, Index, Part, Tree},
    names::{
        HIDDEN_ROOT, IMPORT_ROOT, file_name, join, key, normalize, parent, safe_name, top_folder,
        within,
    },
    now_ms,
    remote::{ChannelInfo, ChatRef, Remote},
    upload::CAPTION_PREFIX,
};

/// Telegram limits how fast channels can be created. After a refusal, use the main channel.
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(600);

/// A channel the user can choose to have on the drive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChannelChoice {
    pub id: String,
    pub title: String,
    /// Where its folder is, if it is on the drive.
    pub path: Option<String>,
}

pub struct Folders {
    index: Arc<Index>,
    remote: Arc<dyn Remote>,
    /// Whether new main folders get a channel of their own.
    enabled: Arc<AtomicBool>,
    /// Held while creating, so two uploads to a new folder share one channel.
    creating: Mutex<Option<Instant>>,
}

impl Folders {
    pub fn new(index: Arc<Index>, remote: Arc<dyn Remote>, enabled: Arc<AtomicBool>) -> Self {
        Self { index, remote, enabled, creating: Mutex::new(None) }
    }

    /// The channel of the closest folder around `path` that has one.
    fn closest(&self, path: &str) -> Option<ChatRef> {
        self.index.read(|t| {
            let around = |f: &&FolderChannel| !f.detached && within(parent(path), &f.path);
            let folders = t.meta.folders.values().filter(around);
            folders.max_by_key(|f| f.path.matches('/').count()).map(|f| f.chat.clone())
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
        let path = normalize(path);
        if let Some(chat) = self.closest(&path) {
            return Some(chat);
        }
        let top =
            top_folder(&path).filter(|top| self.enabled.load(Ordering::Relaxed) && path != *top)?;
        let mut refused = self.creating.lock().await;
        if let Some(chat) = self.closest(&path) {
            return Some(chat);
        }
        // A folder that was deleted and made again gets its channel back. A hidden one stays hidden.
        let deleted = self.index.read(|t| {
            let same = |f: &&FolderChannel| f.detached && key(&f.path) == key(&top);
            t.meta.folders.values().filter(same).find(|f| t.get(&stash(f)).is_none()).cloned()
        });
        if let Some(mut folder) = deleted {
            folder.detached = false;
            folder.touched = now_ms();
            self.save(folder.clone()).ok()?;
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

    /// Gives a channel the new name of its folder.
    pub async fn rename_channel(&self, folder: &FolderChannel) {
        if let Err(e) = self.remote.rename_channel(&folder.chat, &folder.title).await {
            tracing::warn!("The channel for {} was not renamed: {e}", folder.path);
        }
    }

    // ---- Choosing channels ----

    /// Channels that can be on the drive, by name. New ones are only found with `fetch`, which
    /// can take minutes. Without it, this does not need Telegram at all.
    pub async fn channels(&self, fetch: bool) -> Result<Vec<ChannelChoice>> {
        let own = self.remote.own_channels(fetch).await?;
        let mut out: Vec<ChannelChoice> = self.index.read(|t| {
            let known = &t.meta.folders;
            let new = own.into_iter().filter(|c| !known.contains_key(&c.chat.key()));
            let new = new.map(|c| ChannelChoice { id: c.chat.key(), title: c.title, path: None });
            let known = known.values().map(|f| ChannelChoice {
                id: f.chat.key(),
                title: f.title.clone(),
                path: (!f.detached).then(|| f.path.clone()),
            });
            new.chain(known).collect()
        });
        out.sort_by_cached_key(|c| (c.title.to_lowercase(), c.id.clone()));
        Ok(out)
    }

    /// Puts some channels on the drive and takes others off. Changes nothing in Telegram.
    pub async fn choose(&self, show_ids: &[String], hide_ids: &[String]) -> Result<()> {
        let own = self.remote.own_channels(false).await?;
        self.index.update(|t| {
            // Deepest first, so a folder is not left behind just to hold another hidden one.
            let mut hidden: Vec<FolderChannel> =
                hide_ids.iter().filter_map(|id| t.meta.folders.get(id).cloned()).collect();
            hidden.sort_by_key(|f| std::cmp::Reverse(f.path.matches('/').count()));
            hidden.into_iter().filter(|f| !f.detached).try_for_each(|f| hide(t, f))?;
            for id in show_ids {
                match t.meta.folders.get(id).cloned() {
                    Some(folder) if folder.detached => show(t, folder)?,
                    Some(_) => {}
                    None => {
                        if let Some(channel) = own.iter().find(|c| c.chat.key() == *id) {
                            add(t, channel)?;
                        }
                    }
                }
            }
            Ok(())
        })
    }

    // ---- Following Telegram ----

    /// Picks up renamed and deleted channels, then new files posted in the ones on the drive.
    pub async fn refresh(&self) -> Result<()> {
        let newest = self.follow_channels().await?;
        self.import(&newest).await
    }

    /// Returns the newest message of each channel, as far as Telegram told.
    async fn follow_channels(&self) -> Result<HashMap<String, i32>> {
        let known: Vec<FolderChannel> =
            self.index.read(|t| t.meta.folders.values().cloned().collect());
        let chats: Vec<ChatRef> = known.iter().map(|f| f.chat.clone()).collect();
        let states = self.remote.channel_states(&chats).await?;
        let mut newest = HashMap::new();
        for (folder, state) in known.into_iter().zip(states) {
            let id = folder.chat.key();
            if let Some(state) = state {
                newest.insert(id, state.newest);
                if folder.title != state.title {
                    self.follow_title(&folder.chat, &state.title)?;
                }
                continue;
            }
            if self.remote.channel_exists(&folder.chat).await? {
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
                let stash = stash(&folder);
                if t.subtree(&stash).iter().any(|n| !n.is_dir()) {
                    // These files are stored in other channels, so they must not stay hidden.
                    t.merge_into(&stash, &folder.path, &[])?;
                } else if t.get(&stash).is_some() {
                    t.remove(&stash)?;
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
        Ok(newest)
    }

    fn follow_title(&self, chat: &ChatRef, title: &str) -> Result<()> {
        self.index.update(|t| {
            // Read again: it may have been moved or hidden meanwhile.
            let id = chat.key();
            let Some(folder) = t.meta.folders.get(&id).cloned() else { return Ok(()) };
            let wanted = join(parent(&folder.path), &safe_name(title, "Channel"));
            let wanted_later = wanted.clone();
            if !folder.detached && t.get(&folder.path).is_some() {
                let same = key(&wanted) == key(&folder.path);
                let target = if same { wanted } else { t.free_path(&wanted) };
                t.rename(&folder.path, &target, false)?;
                moved(t, &folder.path, &target);
            }
            if let Some(folder) = t.meta.folders.get_mut(&id) {
                if folder.detached {
                    folder.path = wanted_later;
                }
                folder.title = title.to_owned();
                folder.touched = now_ms();
            }
            Ok(())
        })
    }

    async fn import(&self, newest: &HashMap<String, i32>) -> Result<()> {
        let folders: Vec<FolderChannel> =
            self.index.read(|t| t.meta.folders.values().filter(|f| !f.detached).cloned().collect());
        for folder in folders {
            let id = folder.chat.key();
            let mut after = folder.last_id;
            if newest.get(&id).is_some_and(|newest| *newest <= after) {
                continue;
            }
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

fn stash(folder: &FolderChannel) -> String {
    join(HIDDEN_ROOT, &folder.chat.key())
}

/// Call in the same update that moved `from` to `to`, so the folders in it stay connected.
/// Returns the folder whose channel needs the new name.
pub fn moved(t: &mut Tree, from: &str, to: &str) -> Option<FolderChannel> {
    let (from, to) = (normalize(from), normalize(to));
    let depth = from.split('/').count();
    let mut renamed = None;
    for folder in t.meta.folders.values_mut().filter(|f| within(&f.path, &from)) {
        if key(&folder.path) != key(&from) {
            let rest: Vec<&str> = folder.path.split('/').skip(depth).collect();
            folder.path = join(&to, &rest.join("/"));
        } else if !folder.detached {
            folder.path = to.clone();
            if file_name(&from) != file_name(&to) {
                folder.title = file_name(&to).to_owned();
                renamed = Some(folder.clone());
            }
        }
        folder.touched = now_ms();
    }
    renamed
}

/// Call in the same update that deleted `path`. The channels stay in Telegram.
pub fn removed(t: &mut Tree, path: &str) {
    for folder in t.meta.folders.values_mut().filter(|f| !f.detached && within(&f.path, path)) {
        folder.detached = true;
        folder.touched = now_ms();
    }
}

fn add(t: &mut Tree, channel: &ChannelInfo) -> Result<()> {
    let mut name = safe_name(&channel.title, "Channel");
    if [IMPORT_ROOT, HIDDEN_ROOT].iter().any(|root| key(&join("/", &name)) == key(root)) {
        name.push_str(" channel");
    }
    let path = t.free_path(&join("/", &name));
    t.mkdir_all(&path)?;
    let folder = FolderChannel {
        path,
        title: channel.title.clone(),
        chat: channel.chat.clone(),
        last_id: 0,
        detached: false,
        touched: now_ms(),
    };
    t.meta.folders.insert(channel.chat.key(), folder);
    Ok(())
}

/// Takes a folder off the drive. Its files are kept aside: only the index knows their subfolders
/// and how to decrypt them. Other channels' folders inside it stay on the drive.
fn hide(t: &mut Tree, mut folder: FolderChannel) -> Result<()> {
    let stash = stash(&folder);
    if t.get(&folder.path).is_some() {
        let inside = |f: &&FolderChannel| {
            !f.detached && f.chat != folder.chat && within(&f.path, &folder.path)
        };
        let keep: Vec<String> =
            t.meta.folders.values().filter(inside).map(|f| f.path.clone()).collect();
        t.merge_into(&folder.path, &stash, &keep)?;
    } else {
        t.mkdir_all(&stash)?;
    }
    folder.detached = true;
    folder.touched = now_ms();
    t.meta.folders.insert(folder.chat.key(), folder);
    Ok(())
}

/// Puts a folder back where it was.
fn show(t: &mut Tree, mut folder: FolderChannel) -> Result<()> {
    let taken = t.get(&folder.path).is_some_and(|n| !n.is_dir())
        || t.meta.folders.values().any(|f| !f.detached && key(&f.path) == key(&folder.path));
    if taken {
        folder.path = t.free_path(&folder.path);
    }
    let stash = stash(&folder);
    if t.get(&stash).is_some() {
        t.merge_into(&stash, &folder.path, &[])?;
        if t.list(HIDDEN_ROOT).is_empty() {
            t.remove(HIDDEN_ROOT)?;
        }
    } else {
        // It was deleted on the drive, so read the channel from the beginning.
        t.mkdir_all(&folder.path)?;
        folder.last_id = 0;
    }
    folder.detached = false;
    folder.touched = now_ms();
    t.meta.folders.insert(folder.chat.key(), folder);
    Ok(())
}
