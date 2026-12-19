//! The real [`Remote`]: a Telegram user session over MTProto.

use std::{
    collections::HashMap,
    num::{NonZeroU32, NonZeroUsize},
    ops::ControlFlow,
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD as BASE64, URL_SAFE_NO_PAD},
};
use bytes::Bytes;
use grammers_client::{
    Client, InvocationError, SignInError,
    client::{LoginToken, PasswordToken},
    media::Media,
    message::{InputMessage, Message},
    peer::Peer,
    tl,
};
use grammers_mtsender::{
    AutoSleep, ConnectionParams, RetryContext, RetryPolicy, SenderPool, SenderPoolHandle,
};
use grammers_session::{
    Session, SessionData,
    storages::MemorySession,
    types::{DcOption, PeerRef},
    updates::UpdatesLike,
};
use lru::LruCache;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::Notify,
    task::JoinHandle,
    time::{sleep, timeout},
};

use crate::{
    Error, Result,
    config::ApiKey,
    remote::{
        CHUNK, ChannelInfo, ChannelState, ChatInfo, ChatKind, ChatRef, MediaItem, MediaPage,
        MessageRef, Remote, UploadedFile,
    },
    upload::{CAPTION_PREFIX, INDEX_NAME},
};

const MAIN_TITLE: &str = "T2Drive";
/// Identifies the main channel on other computers. Changing it would orphan existing drives.
const MAIN_MARK: &str = "#t2drive-v1";
const PAGE: usize = 200;
/// Opening a tab again should not read the whole chat list again.
const LIST_TTL: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);
/// Telegram's file references expire, so cached messages are refreshed well before that.
const MEDIA_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedSession {
    home_dc: i32,
    dcs: Vec<SavedDc>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedDc {
    id: i32,
    ipv4: String,
    ipv6: String,
    key: String,
}

impl std::fmt::Debug for SavedDc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SavedDc({})", self.id)
    }
}

impl SavedSession {
    fn restore(&self) -> MemorySession {
        let mut data = SessionData { home_dc: self.home_dc, ..SessionData::default() };
        for dc in &self.dcs {
            let key = BASE64.decode(&dc.key).ok().and_then(|k| k.try_into().ok());
            if let (Ok(ipv4), Ok(ipv6), Some(key)) = (dc.ipv4.parse(), dc.ipv6.parse(), key) {
                let option = DcOption { id: dc.id, ipv4, ipv6, auth_key: Some(key) };
                data.dc_options.insert(dc.id, option);
            }
        }
        data.into()
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    #[serde(skip)]
    pub id: i64,
    pub name: String,
    pub username: Option<String>,
}

pub enum SignIn {
    Done,
    PasswordNeeded(PasswordToken),
}

/// Waits when Telegram asks to, and says so: otherwise a long wait looks like a hang.
struct Patient(AutoSleep);

impl RetryPolicy for Patient {
    fn should_retry(&self, ctx: &RetryContext) -> ControlFlow<(), Duration> {
        let flow = self.0.should_retry(ctx);
        if let ControlFlow::Continue(pause) = flow {
            tracing::warn!(
                "Waiting {} seconds before asking again: {}",
                pause.as_secs(),
                ctx.error
            );
        }
        flow
    }
}

pub struct Telegram {
    client: Client,
    pool: SenderPoolHandle,
    session: Arc<MemorySession>,
    api: ApiKey,
    me: RwLock<Option<PeerRef>>,
    main: RwLock<Option<ChatRef>>,
    media: Mutex<LruCache<String, (Instant, Arc<Media>)>>,
    /// The chat list as it was last read.
    listed: RwLock<Option<(Instant, Arc<Vec<Peer>>)>>,
    listing: tokio::sync::Mutex<()>,
    scanned: Arc<Notify>,
    tasks: [JoinHandle<()>; 2],
}

impl Drop for Telegram {
    fn drop(&mut self) {
        self.pool.quit();
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl Telegram {
    /// Prepares a connection. Nothing is sent until the first request.
    pub fn new(api: ApiKey, saved: Option<&SavedSession>) -> Self {
        let session = Arc::new(saved.map(SavedSession::restore).unwrap_or_default());
        let params = ConnectionParams {
            device_model: "T2Drive".into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            retry_policy: Box::new(Patient(AutoSleep {
                tries: NonZeroU32::new(6).unwrap(),
                threshold: Duration::from_secs(120),
                io_errors_as_flood_of: Some(Duration::from_secs(2)),
            })),
            ..Default::default()
        };
        let SenderPool { runner, handle, mut updates } =
            SenderPool::with_configuration(session.clone(), api.id, params);
        let pool = handle.thin.clone();
        let client = Client::new(handle);
        let scanned = Arc::new(Notify::new());
        let notify = scanned.clone();
        let run = tokio::spawn(async move {
            runner.run().await;
        });
        let listen = tokio::spawn(async move {
            while let Some(update) = updates.recv().await {
                if let UpdatesLike::Updates(tl::enums::Updates::UpdateShort(short)) = update
                    && matches!(short.update, tl::enums::Update::LoginToken)
                {
                    notify.notify_one();
                }
            }
        });
        Self {
            client,
            pool,
            session,
            api,
            me: RwLock::default(),
            main: RwLock::default(),
            media: Mutex::new(LruCache::new(NonZeroUsize::new(4096).unwrap())),
            listed: RwLock::default(),
            listing: tokio::sync::Mutex::default(),
            scanned,
            tasks: [run, listen],
        }
    }

    pub fn save_session(&self) -> Result<SavedSession> {
        let failed = |e: <MemorySession as Session>::Error| Error::Telegram(e.to_string());
        let mut dcs = Vec::new();
        for id in 1..=5 {
            if let Some(DcOption { auth_key: Some(key), ipv4, ipv6, .. }) =
                self.session.dc_option(id).map_err(failed)?
            {
                dcs.push(SavedDc {
                    id,
                    ipv4: ipv4.to_string(),
                    ipv6: ipv6.to_string(),
                    key: BASE64.encode(key),
                });
            }
        }
        Ok(SavedSession { home_dc: self.session.home_dc_id().map_err(failed)?, dcs })
    }

    async fn invoke<R: tl::RemoteCall>(&self, request: &R) -> Result<R::Return> {
        timed(self.client.invoke(request)).await
    }

    // ---- Signing in ----

    /// Asks Telegram for a login token, which fails for a key that does not exist.
    pub async fn check_api_key(&self) -> Result<()> {
        self.invoke(&self.login_token_request()).await.map(drop)
    }

    /// False means Telegram ended the session. Connection problems are errors instead.
    pub async fn is_authorized(&self) -> Result<bool> {
        timed(self.client.is_authorized()).await
    }

    pub async fn request_code(&self, phone: &str) -> Result<LoginToken> {
        timed(self.client.request_login_code(phone, &self.api.hash)).await
    }

    pub async fn sign_in(&self, token: &LoginToken, code: &str) -> Result<SignIn> {
        match self.client.sign_in(token, code.trim()).await {
            Ok(_) => Ok(SignIn::Done),
            Err(SignInError::PasswordRequired(token)) => Ok(SignIn::PasswordNeeded(token)),
            Err(SignInError::InvalidCode) => {
                Err(Error::Invalid("That code is not correct or has expired.".into()))
            }
            Err(e) => Err(sign_in_error(e)),
        }
    }

    /// A wrong password hands the token back so the user can try again.
    pub async fn check_password(
        &self,
        token: PasswordToken,
        password: &str,
    ) -> Result<(), (Error, Option<PasswordToken>)> {
        match self.client.check_password(token, password).await {
            Ok(_) => Ok(()),
            Err(SignInError::InvalidPassword(token)) => {
                Err((Error::Invalid("That password is not correct.".into()), Some(token)))
            }
            Err(e) => Err((sign_in_error(e), None)),
        }
    }

    /// Shows QR codes until one is scanned. Drop the future to cancel.
    pub async fn qr_login(&self, mut show: impl FnMut(String) + Send) -> Result<SignIn> {
        use tl::enums::auth::LoginToken as Token;
        loop {
            let mut token = match timed_raw(self.client.invoke(&self.login_token_request())).await {
                Err(CallError::Rpc(e)) if e.is("SESSION_PASSWORD_NEEDED") => {
                    return self.password_step().await;
                }
                other => other.map_err(Error::from)?,
            };
            if let Token::MigrateTo(target) = token {
                self.move_home(target.dc_id).await?;
                let import = tl::functions::auth::ImportLoginToken { token: target.token };
                token = match timed_raw(self.client.invoke(&import)).await {
                    Err(CallError::Rpc(e)) if e.is("SESSION_PASSWORD_NEEDED") => {
                        return self.password_step().await;
                    }
                    other => other.map_err(Error::from)?,
                };
            }
            match token {
                Token::Success(_) => return Ok(SignIn::Done),
                Token::MigrateTo(_) => continue,
                Token::Token(t) => {
                    show(format!("tg://login?token={}", URL_SAFE_NO_PAD.encode(&t.token)));
                    let left = i64::from(t.expires) - crate::now_ms() / 1000 - 1;
                    let wait = Duration::from_secs(left.clamp(3, 30) as u64);
                    let _ = timeout(wait, self.scanned.notified()).await;
                }
            }
        }
    }

    fn login_token_request(&self) -> tl::functions::auth::ExportLoginToken {
        tl::functions::auth::ExportLoginToken {
            api_id: self.api.id,
            api_hash: self.api.hash.clone(),
            except_ids: Vec::new(),
        }
    }

    async fn password_step(&self) -> Result<SignIn> {
        let tl::enums::account::Password::Password(password) =
            self.invoke(&tl::functions::account::GetPassword {}).await?;
        Ok(SignIn::PasswordNeeded(PasswordToken::new(password)))
    }

    async fn move_home(&self, dc: i32) -> Result<()> {
        let failed = |e: <MemorySession as Session>::Error| Error::Telegram(e.to_string());
        self.pool.disconnect_from_dc(self.session.home_dc_id().map_err(failed)?);
        self.session.set_home_dc_id(dc).await.map_err(failed)
    }

    pub async fn load_me(&self) -> Result<User> {
        let me = timed(self.client.get_me()).await?;
        let peer = me.to_ref().await.ok().flatten().ok_or(Error::NotSignedIn)?;
        *self.me.write() = Some(peer);
        let name = [me.first_name(), me.last_name()].into_iter().flatten().collect::<Vec<_>>();
        let id = peer.id.bare_id().ok_or(Error::NotSignedIn)?;
        Ok(User { id, name: name.join(" "), username: me.username().map(str::to_owned) })
    }

    pub async fn sign_out(&self) -> Result<()> {
        timed(self.client.sign_out()).await.map(drop)
    }

    // ---- Main channel ----

    /// Finds or creates the channel that holds the index.
    pub async fn open_main_channel(&self, saved: Option<ChatRef>) -> Result<ChatRef> {
        let chat = match saved {
            Some(chat) if self.channel_exists(&chat).await? => chat,
            _ => match self.find_main_channel().await? {
                Some(chat) => chat,
                None => {
                    let about = format!(
                        "Files stored by T2Drive. Do not delete messages here. {MAIN_MARK}"
                    );
                    self.new_channel(MAIN_TITLE, about).await?
                }
            },
        };
        *self.main.write() = Some(chat.clone());
        Ok(chat)
    }

    async fn find_main_channel(&self) -> Result<Option<ChatRef>> {
        for peer in self.dialogs(true).await?.iter() {
            let Peer::Channel(channel) = peer else { continue };
            if !channel.raw.creator || channel.raw.title != MAIN_TITLE {
                continue;
            }
            let Some(hash) = channel.raw.access_hash else { continue };
            let chat = ChatRef::Channel { id: channel.raw.id, hash };
            let request =
                tl::functions::channels::GetFullChannel { channel: self.peer(Some(&chat))?.into() };
            let tl::enums::messages::ChatFull::Full(full) = self.invoke(&request).await?;
            if let tl::enums::ChatFull::ChannelFull(info) = full.full_chat
                && info.about.contains(MAIN_MARK)
            {
                return Ok(Some(chat));
            }
        }
        Ok(None)
    }

    async fn new_channel(&self, title: &str, about: String) -> Result<ChatRef> {
        let updates = self
            .invoke(&tl::functions::channels::CreateChannel {
                broadcast: true,
                megagroup: false,
                for_import: false,
                forum: false,
                title: title.chars().take(128).collect(),
                about,
                geo_point: None,
                address: None,
                ttl_period: None,
            })
            .await?;
        let chats = match updates {
            tl::enums::Updates::Updates(u) => u.chats,
            tl::enums::Updates::Combined(u) => u.chats,
            _ => Vec::new(),
        };
        chats
            .into_iter()
            .find_map(|chat| match chat {
                tl::enums::Chat::Channel(c) => {
                    Some(ChatRef::Channel { id: c.id, hash: c.access_hash? })
                }
                _ => None,
            })
            .ok_or_else(|| Error::Telegram("Telegram did not return the new channel.".into()))
    }

    // ---- Helpers ----

    async fn dialogs(&self, fetch: bool) -> Result<Arc<Vec<Peer>>> {
        let recent = |age: Duration| {
            let listed = self.listed.read();
            listed.as_ref().filter(|(at, _)| at.elapsed() < age).map(|(_, peers)| peers.clone())
        };
        if !fetch {
            return Ok(recent(Duration::MAX).unwrap_or_default());
        }
        // Whoever asks while the list is being read gets that same list.
        let _one_at_a_time = self.listing.lock().await;
        if let Some(peers) = recent(LIST_TTL) {
            return Ok(peers);
        }
        let started = Instant::now();
        let mut out = Vec::new();
        let mut dialogs = self.client.iter_dialogs();
        while let Some(dialog) = timed(dialogs.next()).await? {
            out.push(dialog.peer().clone());
        }
        tracing::info!("Read {} chats in {} seconds", out.len(), started.elapsed().as_secs());
        let out = Arc::new(out);
        *self.listed.write() = Some((Instant::now(), out.clone()));
        Ok(out)
    }

    fn peer(&self, chat: Option<&ChatRef>) -> Result<PeerRef> {
        let main;
        let chat = match chat {
            Some(chat) => chat,
            None => {
                main = self.main.read().clone().ok_or(Error::NotSignedIn)?;
                &main
            }
        };
        Ok(match *chat {
            ChatRef::Me => (*self.me.read()).ok_or(Error::NotSignedIn)?,
            ChatRef::Channel { id, hash } => {
                tl::types::InputPeerChannel { channel_id: id, access_hash: hash }.into()
            }
            ChatRef::Group { id } => tl::types::InputPeerChat { chat_id: id }.into(),
        })
    }

    async fn media(&self, message: &MessageRef, refresh: bool) -> Result<Arc<Media>> {
        let key = message.key();
        if !refresh
            && let Some((at, media)) = self.media.lock().get(&key)
            && at.elapsed() < MEDIA_TTL
        {
            return Ok(media.clone());
        }
        let peer = self.peer(message.chat.as_ref())?;
        let found = timed(self.client.get_messages_by_id(peer, &[message.id])).await?;
        let media = found
            .into_iter()
            .next()
            .flatten()
            .and_then(|m| m.media())
            .ok_or_else(|| Error::NotFound("the message was deleted in Telegram".into()))?;
        let media = Arc::new(media);
        self.media.lock().put(key, (Instant::now(), media.clone()));
        Ok(media)
    }

    async fn download(&self, media: &Media, index: u32) -> Result<Bytes, CallError> {
        let iter = match media {
            Media::Document(d) => self.client.iter_download(d),
            Media::Photo(p) => self.client.iter_download(p),
            _ => return Err(CallError::Other(Error::NotFound("a file in this message".into()))),
        };
        let mut iter = iter.chunk_size(CHUNK as i32).skip_chunks(index as i32);
        Ok(timed_raw(iter.next()).await?.unwrap_or_default().into())
    }
}

#[async_trait]
impl Remote for Telegram {
    async fn save_chunk(
        &self,
        file_id: i64,
        index: i32,
        total: Option<i32>,
        big: bool,
        data: Bytes,
    ) -> Result<()> {
        let bytes = data.to_vec();
        let mut attempt = 0;
        loop {
            let result = if big {
                let request = tl::functions::upload::SaveBigFilePart {
                    file_id,
                    file_part: index,
                    file_total_parts: total.unwrap_or(-1),
                    bytes: bytes.clone(),
                };
                self.invoke(&request).await
            } else {
                let request = tl::functions::upload::SaveFilePart {
                    file_id,
                    file_part: index,
                    bytes: bytes.clone(),
                };
                self.invoke(&request).await
            };
            match result {
                Ok(true) => return Ok(()),
                Ok(false) => return Err(Error::Telegram("Telegram rejected the upload.".into())),
                // A long copy should survive a short loss of connection.
                Err(Error::Network(reason)) if attempt < 5 => {
                    attempt += 1;
                    tracing::warn!("Upload interrupted, retrying: {reason}");
                    sleep(Duration::from_secs(5 * attempt)).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn send_file(
        &self,
        chat: Option<&ChatRef>,
        file: UploadedFile,
        caption: &str,
    ) -> Result<i32> {
        let mime_type = mime_guess::from_path(&file.name).first_or_octet_stream().to_string();
        let name = file.name;
        let input: tl::enums::InputFile = if file.big {
            tl::types::InputFileBig { id: file.file_id, parts: file.chunks, name: name.clone() }
                .into()
        } else {
            tl::types::InputFile {
                id: file.file_id,
                parts: file.chunks,
                name: name.clone(),
                md5_checksum: String::new(),
            }
            .into()
        };
        let media = tl::types::InputMediaUploadedDocument {
            nosound_video: false,
            // Keeps photos and videos exactly as they are.
            force_file: true,
            spoiler: false,
            file: input,
            thumb: None,
            mime_type,
            attributes: vec![tl::types::DocumentAttributeFilename { file_name: name }.into()],
            stickers: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        };
        let caption: String = caption.chars().take(1000).collect();
        let message = InputMessage::new().text(caption).silent(true).media(media);
        let sent = timed(self.client.send_message(self.peer(chat)?, message)).await?;
        if sent.id() == 0 {
            return Err(Error::Telegram("Telegram did not confirm the upload.".into()));
        }
        Ok(sent.id())
    }

    async fn fetch_chunk(&self, message: &MessageRef, index: u32) -> Result<Bytes> {
        let mut refresh = false;
        loop {
            let media = self.media(message, refresh).await?;
            match self.download(&media, index).await {
                Err(CallError::Rpc(e)) if !refresh && e.is("FILE_REFERENCE_*") => refresh = true,
                other => return other.map_err(Error::from),
            }
        }
    }

    async fn delete(&self, chat: Option<&ChatRef>, ids: &[i32]) -> Result<()> {
        if matches!(chat, Some(ChatRef::Me | ChatRef::Group { .. })) {
            return Err(Error::Invalid(
                "T2Drive only deletes messages in its own channels.".into(),
            ));
        }
        let peer = self.peer(chat)?;
        for batch in ids.chunks(100) {
            timed(self.client.delete_messages(peer, batch)).await?;
        }
        Ok(())
    }

    async fn exists(&self, chat: Option<&ChatRef>, ids: &[i32]) -> Result<Vec<bool>> {
        let found = timed(self.client.get_messages_by_id(self.peer(chat)?, ids)).await?;
        Ok(found.into_iter().map(|m| m.is_some_and(|m| m.media().is_some())).collect())
    }

    async fn uploaded_by_app(&self, chat: Option<&ChatRef>, ids: &[i32]) -> Result<Vec<bool>> {
        let found = timed(self.client.get_messages_by_id(self.peer(chat)?, ids)).await?;
        Ok(found
            .into_iter()
            .map(|m| m.is_some_and(|m| m.text().starts_with(CAPTION_PREFIX)))
            .collect())
    }

    async fn create_channel(&self, title: &str) -> Result<ChatRef> {
        let about = "A T2Drive folder. Files you post here appear on your computer.".to_owned();
        self.new_channel(title, about).await
    }

    async fn rename_channel(&self, chat: &ChatRef, title: &str) -> Result<()> {
        let request = tl::functions::channels::EditTitle {
            channel: self.peer(Some(chat))?.into(),
            title: title.chars().take(128).collect(),
        };
        self.invoke(&request).await.map(drop)
    }

    async fn channel_exists(&self, chat: &ChatRef) -> Result<bool> {
        let request =
            tl::functions::channels::GetChannels { id: vec![self.peer(Some(chat))?.into()] };
        let chats = match timed_raw(self.client.invoke(&request)).await {
            Ok(tl::enums::messages::Chats::Chats(c)) => c.chats,
            Ok(tl::enums::messages::Chats::Slice(c)) => c.chats,
            Err(CallError::Rpc(e)) if e.is("CHANNEL_INVALID") || e.is("CHANNEL_PRIVATE") => {
                return Ok(false);
            }
            Err(e) => return Err(e.into()),
        };
        Ok(chats.iter().any(|c| matches!(c, tl::enums::Chat::Channel(c) if !c.left)))
    }

    async fn channel_states(&self, chats: &[ChatRef]) -> Result<Vec<Option<ChannelState>>> {
        let mut found: HashMap<i64, ChannelState> = HashMap::new();
        for batch in chats.chunks(100) {
            let peer = |chat| {
                let peer = self.peer(Some(chat))?.into();
                Ok(tl::types::InputDialogPeer { peer }.into())
            };
            let peers = batch.iter().map(peer).collect::<Result<_>>()?;
            let request = tl::functions::messages::GetPeerDialogs { peers };
            let tl::enums::messages::PeerDialogs::Dialogs(answer) =
                match timed_raw(self.client.invoke(&request)).await {
                    Ok(answer) => answer,
                    // One unusable channel spoils the request. The caller asks one by one.
                    Err(CallError::Rpc(InvocationError::Rpc(e))) if e.code == 400 => continue,
                    Err(e) => return Err(e.into()),
                };
            let mut titles: HashMap<i64, String> = HashMap::new();
            for chat in answer.chats {
                if let tl::enums::Chat::Channel(c) = chat
                    && !c.left
                {
                    titles.insert(c.id, c.title);
                }
            }
            for dialog in answer.dialogs {
                if let tl::enums::Dialog::Dialog(d) = dialog
                    && let tl::enums::Peer::Channel(c) = d.peer
                    && let Some(title) = titles.remove(&c.channel_id)
                {
                    found.insert(c.channel_id, ChannelState { title, newest: d.top_message });
                }
            }
        }
        Ok(chats
            .iter()
            .map(|chat| match chat {
                ChatRef::Channel { id, .. } => found.remove(id),
                _ => None,
            })
            .collect())
    }

    async fn own_channels(&self, fetch: bool) -> Result<Vec<ChannelInfo>> {
        let main = self.main.read().as_ref().map(ChatRef::key);
        Ok(self
            .dialogs(fetch)
            .await?
            .iter()
            .filter_map(|peer| {
                let Peer::Channel(channel) = peer else { return None };
                let raw = channel.raw.clone();
                if !is_own_private(&raw) {
                    return None;
                }
                let chat = ChatRef::Channel { id: raw.id, hash: raw.access_hash? };
                (Some(chat.key()) != main).then_some(ChannelInfo { chat, title: raw.title })
            })
            .collect())
    }

    async fn list_chats(&self, fetch: bool) -> Result<Vec<ChatInfo>> {
        let main = self.main.read().as_ref().map(ChatRef::key);
        let mut out = vec![ChatInfo {
            chat: ChatRef::Me,
            title: "Saved Messages".into(),
            kind: ChatKind::Saved,
            mine: true,
            folder: false,
        }];
        for peer in self.dialogs(fetch).await?.iter().cloned() {
            let info = match peer {
                Peer::Channel(c) => from_channel(c.raw, ChatKind::Channel),
                Peer::Group(g) => match g.raw {
                    tl::enums::Chat::Channel(c) => from_channel(c, ChatKind::Group),
                    tl::enums::Chat::Chat(c) if !c.left && !c.deactivated => Some(ChatInfo {
                        chat: ChatRef::Group { id: c.id },
                        title: c.title,
                        kind: ChatKind::Group,
                        mine: c.creator,
                        folder: false,
                    }),
                    _ => None,
                },
                _ => None,
            };
            out.extend(info.filter(|i| Some(i.chat.key()) != main));
        }
        Ok(out)
    }

    async fn media_page(&self, chat: &ChatRef, after: i32) -> Result<MediaPage> {
        let mut messages = self
            .client
            .iter_messages(self.peer(Some(chat))?)
            .offset_id(after)
            .reverse(true)
            .limit(PAGE);
        let mut page = MediaPage { last_id: after, ..MediaPage::default() };
        let mut seen = 0;
        while let Some(message) = timed(messages.next()).await? {
            seen += 1;
            page.last_id = page.last_id.max(message.id());
            page.items.extend(media_item(&message));
        }
        page.done = seen < PAGE;
        Ok(page)
    }

    async fn latest_index(&self, known: i32) -> Result<Option<(i32, Vec<u8>)>> {
        let peer = self.peer(None)?;
        let mut best: Option<Message> =
            pinned(timed_raw(self.client.get_pinned_message(peer)).await)?.filter(is_index);
        let mut recent = self.client.iter_messages(peer).limit(50);
        while let Some(message) = timed(recent.next()).await? {
            if is_index(&message) && best.as_ref().is_none_or(|b| message.id() > b.id()) {
                best = Some(message);
            }
        }
        if best.is_none() {
            let mut search = self.client.search_messages(peer).query(INDEX_NAME).limit(20);
            while let Some(message) = timed(search.next()).await? {
                if is_index(&message) && best.as_ref().is_none_or(|b| message.id() > b.id()) {
                    best = Some(message);
                }
            }
        }
        let Some(message) = best.filter(|m| m.id() > known) else { return Ok(None) };
        let Some(Media::Document(document)) = message.media() else { return Ok(None) };
        let mut data = Vec::new();
        let mut chunks = self.client.iter_download(&document);
        while let Some(chunk) = timed(chunks.next()).await? {
            data.extend_from_slice(&chunk);
        }
        Ok(Some((message.id(), data)))
    }

    async fn pin_index(&self, id: i32) -> Result<()> {
        timed(self.client.pin_message(self.peer(None)?, id)).await
    }
}

fn from_channel(raw: tl::types::Channel, kind: ChatKind) -> Option<ChatInfo> {
    let chat = ChatRef::Channel { id: raw.id, hash: raw.access_hash? };
    let folder = kind == ChatKind::Channel && is_own_private(&raw);
    (!raw.left).then_some(ChatInfo { chat, title: raw.title, kind, mine: raw.creator, folder })
}

fn is_own_private(raw: &tl::types::Channel) -> bool {
    raw.creator && !raw.left && raw.username.is_none() && raw.usernames.is_none()
}

fn is_index(message: &Message) -> bool {
    matches!(message.media(), Some(Media::Document(d)) if d.name() == Some(INDEX_NAME))
}

fn media_item(message: &Message) -> Option<MediaItem> {
    let id = message.id();
    let date = message.date();
    let stamp: String =
        date.to_string().chars().take(19).map(|c| if c == ':' { '-' } else { c }).collect();
    let (name, size, mime, clip) = match message.media()? {
        Media::Photo(photo) => {
            (format!("photo_{stamp}_{id}.jpg"), photo.size()?, "image/jpeg".to_owned(), false)
        }
        Media::Document(document) => {
            let mime = document.mime_type().unwrap_or_default().to_owned();
            let name = document.name().filter(|n| !n.is_empty()).map_or_else(
                || {
                    let ext = mime_guess::get_mime_extensions_str(&mime)
                        .and_then(|all| all.first())
                        .map_or(String::new(), |ext| format!(".{ext}"));
                    format!("file_{stamp}_{id}{ext}")
                },
                str::to_owned,
            );
            (name, document.size()?, mime, is_clip(&document.raw))
        }
        _ => return None,
    };
    Some(MediaItem {
        id,
        name,
        size: size as u64,
        mime,
        caption: message.text().to_owned(),
        date: date.as_millisecond(),
        clip,
    })
}

/// Voice notes, round videos and GIFs: conversation, not files.
fn is_clip(media: &tl::types::MessageMediaDocument) -> bool {
    use tl::enums::DocumentAttribute as Attribute;
    let Some(tl::enums::Document::Document(document)) = &media.document else { return false };
    document.attributes.iter().any(|a| match a {
        Attribute::Animated => true,
        Attribute::Audio(audio) => audio.voice,
        Attribute::Video(video) => video.round_message,
        _ => false,
    })
}

// ---- Errors ----

/// Keeps Telegram's own error so callers can react to specific ones.
enum CallError {
    Rpc(InvocationError),
    Other(Error),
}

impl From<CallError> for Error {
    fn from(e: CallError) -> Self {
        match e {
            CallError::Rpc(e) => call_error(e),
            CallError::Other(e) => e,
        }
    }
}

async fn timed_raw<T>(
    call: impl Future<Output = Result<T, InvocationError>>,
) -> Result<T, CallError> {
    // Leaves room for the flood waits that the connection handles on its own.
    match timeout(REQUEST_TIMEOUT * 8, call).await {
        Ok(result) => result.map_err(CallError::Rpc),
        Err(_) => Err(CallError::Other(Error::Network("no answer".into()))),
    }
}

async fn timed<T>(call: impl Future<Output = Result<T, InvocationError>>) -> Result<T> {
    timed_raw(call).await.map_err(Error::from)
}

/// Telegram answers with an error when nothing is pinned, as in every new channel.
fn pinned<T>(result: Result<Option<T>, CallError>) -> Result<Option<T>> {
    match result {
        Err(CallError::Rpc(e)) if e.is("MESSAGE_IDS_EMPTY") => Ok(None),
        other => other.map_err(Error::from),
    }
}

fn sign_in_error(e: SignInError) -> Error {
    match e {
        SignInError::SignUpRequired => Error::Invalid(
            "This number has no Telegram account. Create one in the Telegram app first.".into(),
        ),
        SignInError::Other(e) => call_error(e),
        other => Error::Telegram(other.to_string()),
    }
}

fn call_error(e: InvocationError) -> Error {
    let InvocationError::Rpc(rpc) = &e else { return Error::Network(e.to_string()) };
    if rpc.code == 420 {
        return Error::FloodWait(rpc.value.unwrap_or(60));
    }
    match rpc.name.as_str() {
        "API_ID_INVALID" | "API_ID_PUBLISHED_FLOOD" => {
            Error::Invalid("Telegram does not accept this API key. Check both values.".into())
        }
        "PHONE_NUMBER_INVALID" => Error::Invalid(
            "That phone number is not valid. Include the country code, for example +855.".into(),
        ),
        "PHONE_NUMBER_BANNED" => Error::Invalid("Telegram has banned this phone number.".into()),
        "CHANNELS_TOO_MUCH" => {
            Error::Telegram("Your Telegram account has reached its channel limit.".into())
        }
        _ if rpc.code == 401 => Error::NotSignedIn,
        name => Error::Telegram(format!("Telegram refused the request ({name}).")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(code: i32, name: &str) -> Result<Option<()>, CallError> {
        let error = tl::types::RpcError { error_code: code, error_message: name.into() };
        Err(CallError::Rpc(InvocationError::Rpc(error.into())))
    }

    #[test]
    fn a_new_channel_without_a_pinned_message_is_not_an_error() {
        assert!(matches!(pinned(refused(400, "MESSAGE_IDS_EMPTY")), Ok(None)));
        assert!(matches!(pinned(Ok(Some(()))), Ok(Some(()))));
        // Anything else must still stop the drive from opening as if it were empty.
        assert!(matches!(pinned(refused(400, "CHANNEL_INVALID")), Err(Error::Telegram(_))));
        assert!(matches!(pinned(refused(401, "AUTH_KEY_UNREGISTERED")), Err(Error::NotSignedIn)));
    }
}
