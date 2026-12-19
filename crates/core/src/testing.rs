//! An in-memory Telegram that enforces the same upload rules as the real one.

use std::{
    collections::{BTreeMap, HashMap},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use async_trait::async_trait;
use bytes::{Bytes, BytesMut};
use parking_lot::Mutex;

use crate::{
    Error, Result,
    remote::{
        BIG_FILE, CHUNK, ChannelInfo, ChannelState, ChatInfo, ChatKind, ChatRef, MediaItem,
        MediaPage, MessageRef, Remote, UploadedFile,
    },
    upload::{CAPTION_PREFIX, INDEX_NAME},
};

#[derive(Clone, Debug)]
pub struct Stored {
    pub name: String,
    pub caption: String,
    pub data: Bytes,
}

#[derive(Default)]
struct Chat {
    info: Option<ChannelInfo>,
    messages: BTreeMap<i32, Stored>,
    next: i32,
}

struct Chunk {
    data: Bytes,
    total: Option<i32>,
    big: bool,
}

#[derive(Default)]
struct State {
    uploads: HashMap<i64, BTreeMap<i32, Chunk>>,
    chats: BTreeMap<String, Chat>,
    next_channel: i64,
}

#[derive(Default)]
pub struct FakeTelegram {
    state: Mutex<State>,
    /// Makes every call fail as if the connection was lost.
    pub offline: AtomicBool,
    pub refuse_channels: AtomicBool,
    pub fetches: AtomicUsize,
    /// How often the whole chat list was read.
    pub listings: AtomicUsize,
    /// How often a page of messages was read.
    pub pages: AtomicUsize,
    listed: Mutex<Vec<ChannelInfo>>,
}

const MAIN: &str = "main";
/// Small on purpose, so tests cover reading several pages.
const PAGE: usize = 3;

fn chat_key(chat: Option<&ChatRef>) -> String {
    chat.map_or_else(|| MAIN.to_owned(), ChatRef::key)
}

impl FakeTelegram {
    fn check(&self) -> Result<()> {
        if self.offline.load(Ordering::Relaxed) {
            return Err(Error::Network("offline".into()));
        }
        Ok(())
    }

    /// Posts a file the way a phone would.
    pub fn post(&self, chat: Option<&ChatRef>, name: &str, caption: &str, data: &[u8]) -> i32 {
        let stored = Stored {
            name: name.into(),
            caption: caption.into(),
            data: Bytes::copy_from_slice(data),
        };
        let mut state = self.state.lock();
        let chat = state.chats.entry(chat_key(chat)).or_default();
        chat.next += 1;
        chat.messages.insert(chat.next, stored);
        chat.next
    }

    /// Messages in a chat, without index copies.
    pub fn messages(&self, chat: Option<&ChatRef>) -> Vec<Stored> {
        let state = self.state.lock();
        let messages = state.chats.get(&chat_key(chat)).map(|c| c.messages.values());
        messages.into_iter().flatten().filter(|m| m.name != INDEX_NAME).cloned().collect()
    }

    pub fn index_copies(&self) -> usize {
        let state = self.state.lock();
        let messages = state.chats.get(MAIN).map(|c| c.messages.values());
        messages.into_iter().flatten().filter(|m| m.name == INDEX_NAME).count()
    }

    pub fn delete_channel(&self, chat: &ChatRef) {
        self.state.lock().chats.remove(&chat.key());
    }
}

#[async_trait]
impl Remote for FakeTelegram {
    async fn save_chunk(
        &self,
        file_id: i64,
        index: i32,
        total: Option<i32>,
        big: bool,
        data: Bytes,
    ) -> Result<()> {
        self.check()?;
        assert!(!data.is_empty() && data.len() <= CHUNK, "chunk size {}", data.len());
        let chunk = Chunk { data, total, big };
        self.state.lock().uploads.entry(file_id).or_default().insert(index, chunk);
        Ok(())
    }

    async fn send_file(
        &self,
        chat: Option<&ChatRef>,
        file: UploadedFile,
        caption: &str,
    ) -> Result<i32> {
        self.check()?;
        let chunks = self.state.lock().uploads.remove(&file.file_id).unwrap_or_default();
        assert_eq!(chunks.len(), file.chunks as usize, "missing chunks");
        let mut data = BytesMut::new();
        for (expected, (index, chunk)) in chunks.iter().enumerate() {
            let last = expected + 1 == chunks.len();
            assert_eq!(*index as usize, expected, "chunks must be consecutive");
            assert_eq!(chunk.big, file.big, "one method per file");
            assert!(last || chunk.data.len() == CHUNK, "only the last chunk may be short");
            if file.big {
                let announced = chunk.total.unwrap_or(-1);
                assert!(announced == file.chunks || (!last && announced == -1), "wrong total");
            }
            data.extend_from_slice(&chunk.data);
        }
        assert!(!data.is_empty(), "Telegram refuses empty files");
        assert!(file.big || data.len() as u64 <= BIG_FILE, "too big for the small-file method");
        Ok(self.post(chat, &file.name, caption, &data))
    }

    async fn fetch_chunk(&self, message: &MessageRef, index: u32) -> Result<Bytes> {
        self.check()?;
        self.fetches.fetch_add(1, Ordering::Relaxed);
        let state = self.state.lock();
        let stored = state
            .chats
            .get(&chat_key(message.chat.as_ref()))
            .and_then(|c| c.messages.get(&message.id))
            .ok_or_else(|| Error::NotFound(message.key()))?;
        let from = (index as usize * CHUNK).min(stored.data.len());
        Ok(stored.data.slice(from..(from + CHUNK).min(stored.data.len())))
    }

    async fn delete(&self, chat: Option<&ChatRef>, ids: &[i32]) -> Result<()> {
        self.check()?;
        if let Some(chat) = self.state.lock().chats.get_mut(&chat_key(chat)) {
            chat.messages.retain(|id, _| !ids.contains(id));
        }
        Ok(())
    }

    async fn exists(&self, chat: Option<&ChatRef>, ids: &[i32]) -> Result<Vec<bool>> {
        self.check()?;
        let state = self.state.lock();
        let chat = state.chats.get(&chat_key(chat));
        Ok(ids.iter().map(|id| chat.is_some_and(|c| c.messages.contains_key(id))).collect())
    }

    async fn uploaded_by_app(&self, chat: Option<&ChatRef>, ids: &[i32]) -> Result<Vec<bool>> {
        self.check()?;
        let state = self.state.lock();
        let chat = state.chats.get(&chat_key(chat));
        let ours = |id| chat.and_then(|c| c.messages.get(id)).map(|m| &m.caption);
        Ok(ids.iter().map(|id| ours(id).is_some_and(|c| c.starts_with(CAPTION_PREFIX))).collect())
    }

    async fn create_channel(&self, title: &str) -> Result<ChatRef> {
        self.check()?;
        if self.refuse_channels.load(Ordering::Relaxed) {
            return Err(Error::FloodWait(3600));
        }
        let mut state = self.state.lock();
        state.next_channel += 1;
        let chat = ChatRef::Channel { id: state.next_channel, hash: 1 };
        let info = Some(ChannelInfo { chat: chat.clone(), title: title.into() });
        state.chats.insert(chat.key(), Chat { info, ..Chat::default() });
        Ok(chat)
    }

    async fn rename_channel(&self, chat: &ChatRef, title: &str) -> Result<()> {
        self.check()?;
        let mut state = self.state.lock();
        if let Some(info) = state.chats.get_mut(&chat.key()).and_then(|c| c.info.as_mut()) {
            info.title = title.into();
        }
        Ok(())
    }

    async fn channel_exists(&self, chat: &ChatRef) -> Result<bool> {
        self.check()?;
        Ok(self.state.lock().chats.contains_key(&chat.key()))
    }

    async fn channel_states(&self, chats: &[ChatRef]) -> Result<Vec<Option<ChannelState>>> {
        self.check()?;
        let state = self.state.lock();
        let one = |chat: &ChatRef| {
            let chat = state.chats.get(&chat.key())?;
            let newest = chat.messages.keys().last().copied().unwrap_or(0);
            Some(ChannelState { title: chat.info.as_ref()?.title.clone(), newest })
        };
        Ok(chats.iter().map(one).collect())
    }

    async fn own_channels(&self, fetch: bool) -> Result<Vec<ChannelInfo>> {
        if fetch {
            self.check()?;
            self.listings.fetch_add(1, Ordering::Relaxed);
            *self.listed.lock() =
                self.state.lock().chats.values().filter_map(|c| c.info.clone()).collect();
        }
        Ok(self.listed.lock().clone())
    }

    async fn list_chats(&self, fetch: bool) -> Result<Vec<ChatInfo>> {
        let channels = self.own_channels(fetch).await?;
        Ok(channels
            .into_iter()
            .map(|c| ChatInfo {
                chat: c.chat,
                title: c.title,
                kind: ChatKind::Channel,
                mine: true,
                folder: true,
            })
            .collect())
    }

    async fn media_page(&self, chat: &ChatRef, after: i32) -> Result<MediaPage> {
        self.check()?;
        self.pages.fetch_add(1, Ordering::Relaxed);
        let state = self.state.lock();
        let messages = state.chats.get(&chat.key()).map(|c| &c.messages);
        let mut page = MediaPage { last_id: after, ..MediaPage::default() };
        for (id, stored) in messages.into_iter().flat_map(|m| m.range(after + 1..)).take(PAGE) {
            page.last_id = *id;
            page.items.push(MediaItem {
                id: *id,
                name: stored.name.clone(),
                size: stored.data.len() as u64,
                mime: String::new(),
                caption: stored.caption.clone(),
                date: 1_700_000_000_000,
                clip: false,
            });
        }
        page.done = page.items.len() < PAGE;
        Ok(page)
    }

    async fn latest_index(&self, known: i32) -> Result<Option<(i32, Vec<u8>)>> {
        self.check()?;
        let state = self.state.lock();
        Ok(state.chats.get(MAIN).and_then(|c| {
            let (id, stored) = c.messages.iter().rev().find(|(_, m)| m.name == INDEX_NAME)?;
            (*id > known).then(|| (*id, stored.data.to_vec()))
        }))
    }

    async fn pin_index(&self, _: i32) -> Result<()> {
        self.check()
    }
}
