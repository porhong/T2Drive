//! The storage contract T2Drive needs from Telegram.

use async_trait::async_trait;
use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::Result;

/// Size of one transfer chunk. This is Telegram's maximum for both directions.
pub const CHUNK: usize = 512 * 1024;
/// Uploads above this size must use Telegram's "big file" method.
pub const BIG_FILE: u64 = 10 * 1024 * 1024;

/// A conversation that can hold files. Access hashes are only valid for the signed-in account.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ChatRef {
    /// Saved Messages.
    Me,
    Channel {
        id: i64,
        hash: i64,
    },
    Group {
        id: i64,
    },
}

impl ChatRef {
    /// Stable identifier that ignores the access hash.
    pub fn key(&self) -> String {
        match self {
            Self::Me => "me".into(),
            Self::Channel { id, .. } => format!("c{id}"),
            Self::Group { id } => format!("g{id}"),
        }
    }
}

/// Where one stored message lives. `chat: None` is the main T2Drive channel.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MessageRef {
    pub chat: Option<ChatRef>,
    pub id: i32,
}

impl MessageRef {
    pub fn key(&self) -> String {
        match &self.chat {
            None => format!("main:{}", self.id),
            Some(chat) => format!("{}:{}", chat.key(), self.id),
        }
    }
}

#[derive(Clone, Debug)]
pub struct UploadedFile {
    pub file_id: i64,
    pub chunks: i32,
    pub big: bool,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct ChannelInfo {
    pub chat: ChatRef,
    pub title: String,
}

/// What one small request can tell about a channel.
#[derive(Clone, Debug)]
pub struct ChannelState {
    pub title: String,
    /// Id of the newest message.
    pub newest: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChatKind {
    Saved,
    Channel,
    Group,
}

#[derive(Clone, Debug)]
pub struct ChatInfo {
    pub chat: ChatRef,
    pub title: String,
    pub kind: ChatKind,
    pub mine: bool,
    /// One of `own_channels`, which become folders instead of imports.
    pub folder: bool,
}

/// A file found in a conversation.
#[derive(Clone, Debug)]
pub struct MediaItem {
    pub id: i32,
    pub name: String,
    pub size: u64,
    pub mime: String,
    pub caption: String,
    /// Message date in milliseconds.
    pub date: i64,
    /// Voice notes, round videos and GIFs.
    pub clip: bool,
}

#[derive(Clone, Debug, Default)]
pub struct MediaPage {
    pub items: Vec<MediaItem>,
    /// Newest message id examined, with or without a file.
    pub last_id: i32,
    pub done: bool,
}

#[async_trait]
pub trait Remote: Send + Sync + 'static {
    async fn save_chunk(
        &self,
        file_id: i64,
        index: i32,
        total: Option<i32>,
        big: bool,
        data: Bytes,
    ) -> Result<()>;
    /// Posts an uploaded file and returns the message id.
    async fn send_file(
        &self,
        chat: Option<&ChatRef>,
        file: UploadedFile,
        caption: &str,
    ) -> Result<i32>;
    /// Reads chunk `index` of a stored file. Short or empty results mean the end was reached.
    async fn fetch_chunk(&self, message: &MessageRef, index: u32) -> Result<Bytes>;
    async fn delete(&self, chat: Option<&ChatRef>, ids: &[i32]) -> Result<()>;
    /// For each id, whether the message still exists and still holds a file.
    async fn exists(&self, chat: Option<&ChatRef>, ids: &[i32]) -> Result<Vec<bool>>;

    /// For each id, whether T2Drive uploaded the message. Anything else belongs to the user.
    async fn uploaded_by_app(&self, chat: Option<&ChatRef>, ids: &[i32]) -> Result<Vec<bool>>;

    async fn create_channel(&self, title: &str) -> Result<ChatRef>;
    async fn rename_channel(&self, chat: &ChatRef, title: &str) -> Result<()>;
    async fn channel_exists(&self, chat: &ChatRef) -> Result<bool>;
    /// `None` where Telegram did not say. That alone does not mean the channel is gone.
    async fn channel_states(&self, chats: &[ChatRef]) -> Result<Vec<Option<ChannelState>>>;
    /// Private channels this account created, without the main T2Drive channel.
    ///
    /// With `fetch` this reads the whole chat list, which Telegram may slow down for minutes.
    /// Without it, it returns at once with what was read before.
    async fn own_channels(&self, fetch: bool) -> Result<Vec<ChannelInfo>>;

    /// `fetch` works as in `own_channels`.
    async fn list_chats(&self, fetch: bool) -> Result<Vec<ChatInfo>>;
    /// Files posted after `after`, oldest first.
    async fn media_page(&self, chat: &ChatRef, after: i32) -> Result<MediaPage>;

    /// Newest index snapshot if it is newer than `known`.
    async fn latest_index(&self, known: i32) -> Result<Option<(i32, Vec<u8>)>>;
    async fn pin_index(&self, id: i32) -> Result<()>;
}
