//! The running app without its window: signing in, mounting, syncing and settings.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use grammers_client::client::{LoginToken, PasswordToken};
use parking_lot::{Mutex, RwLock};
use serde::Serialize;
use tokio::{
    sync::{Notify, watch},
    task::JoinHandle,
    time::{Instant, MissedTickBehavior, interval, timeout},
};

use crate::{
    Error, Result,
    cache::DiskCache,
    config::{Account, ApiKey, Settings, Store},
    folders::ChannelChoice,
    index::{ImportChat, Index, Stats},
    mount::{self, Mount, MountOptions},
    now_ms,
    remote::{ChatKind, ChatRef, Remote},
    telegram::{SignIn, Telegram, User},
    transfers::{Direction, Transfer, Transfers},
    workspace::{Encryption, Workspace, WorkspaceOptions},
};

const MB: u64 = 1024 * 1024;
const TICK: Duration = Duration::from_secs(5);
/// Upload the index after this much quiet, or after this long during constant changes.
const PUSH_QUIET: Duration = Duration::from_secs(10);
const PUSH_LATEST: Duration = Duration::from_secs(120);
const PULL_EVERY: Duration = Duration::from_secs(60);
const FOLDERS_EVERY: Duration = Duration::from_secs(120);
const MISSING_EVERY: Duration = Duration::from_secs(6 * 3600);
const FINAL_PUSH: Duration = Duration::from_secs(20);
/// Signing out also has to work without a connection.
const FINAL_SIGN_OUT: Duration = Duration::from_secs(15);

pub struct Options {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub rclone: PathBuf,
}

/// A QR code as rows of `0` and `1`, for the window to draw.
#[derive(Clone, Debug, Serialize)]
pub struct Qr {
    pub size: usize,
    pub modules: String,
}

impl Qr {
    fn new(text: &str) -> Option<Self> {
        let code = qrcode::QrCode::new(text).ok()?;
        let modules = code
            .to_colors()
            .into_iter()
            .map(|c| if c == qrcode::Color::Dark { '1' } else { '0' })
            .collect();
        Some(Self { size: code.width(), modules })
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "name", rename_all = "camelCase")]
pub enum Phase {
    NeedsApiKey,
    /// `qr` is empty for the moment it takes Telegram to send one.
    SignedOut {
        qr: Option<Qr>,
    },
    NeedsCode {
        phone: String,
    },
    NeedsPassword,
    Connecting,
    Offline {
        message: String,
    },
    Ready,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DriveState {
    #[default]
    Unmounted,
    Mounting,
    Mounted,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct DriveStatus {
    pub state: DriveState,
    pub letter: Option<char>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    /// What is happening right now, in words.
    pub activity: Option<String>,
    pub last_at: Option<i64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub phase: Phase,
    pub user: Option<User>,
    pub drive: DriveStatus,
    pub sync: SyncStatus,
    pub unsaved: bool,
    pub encryption: Encryption,
    pub stats: Stats,
    pub settings: Settings,
    pub winfsp: bool,
    pub free_letters: Vec<char>,
    pub preview_bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChatChoice {
    pub id: String,
    pub title: String,
    pub kind: ChatKind,
    pub mine: bool,
    pub selected: bool,
}

struct Active {
    space: Workspace,
    user: User,
}

enum Login {
    Idle,
    Code(LoginToken),
    Password(PasswordToken),
}

pub struct Engine {
    options: Options,
    store: Arc<Store>,
    previews: Arc<DiskCache>,
    pub transfers: Transfers,
    folder_channels: Arc<AtomicBool>,
    telegram: RwLock<Option<Arc<Telegram>>>,
    active: RwLock<Option<Arc<Active>>>,
    phase: Mutex<Phase>,
    drive: Mutex<DriveStatus>,
    sync: Mutex<SyncStatus>,
    login: tokio::sync::Mutex<Login>,
    /// The QR login, or the task that connects and reconnects.
    connecting: Mutex<Option<JoinHandle<()>>>,
    background: Mutex<Vec<JoinHandle<()>>>,
    mounted: tokio::sync::Mutex<Option<Mount>>,
    sync_now: Notify,
    retry_now: Notify,
    changed: watch::Sender<()>,
}

impl Engine {
    pub fn new(options: Options) -> Arc<Self> {
        let store = Arc::new(Store::open(&options.data_dir));
        let settings = store.settings();
        let previews = DiskCache::open(
            options.cache_dir.join("previews"),
            u64::from(settings.preview_cache_mb) * MB,
        );
        Arc::new(Self {
            options,
            store,
            previews: Arc::new(previews),
            transfers: Transfers::default(),
            folder_channels: Arc::new(AtomicBool::new(settings.folder_channels)),
            telegram: RwLock::default(),
            active: RwLock::default(),
            phase: Mutex::new(Phase::Connecting),
            drive: Mutex::default(),
            sync: Mutex::default(),
            login: tokio::sync::Mutex::new(Login::Idle),
            connecting: Mutex::default(),
            background: Mutex::default(),
            mounted: tokio::sync::Mutex::default(),
            sync_now: Notify::new(),
            retry_now: Notify::new(),
            changed: watch::channel(()).0,
        })
    }

    /// Continues where the last run stopped. Call from inside a Tokio runtime.
    pub fn start(self: &Arc<Self>) {
        let account = self.store.account();
        let Some(api) = account.api else { return self.set_phase(Phase::NeedsApiKey) };
        let telegram = Arc::new(Telegram::new(api, account.session.as_ref()));
        *self.telegram.write() = Some(telegram.clone());
        if account.session.is_some() {
            self.connect(telegram);
        } else {
            self.show_qr(telegram);
        }
    }

    // ---- What the window shows ----

    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    fn notify(&self) {
        self.changed.send_replace(());
    }

    fn set_phase(&self, phase: Phase) {
        *self.phase.lock() = phase;
        self.notify();
    }

    fn set_activity(&self, activity: String) {
        self.sync.lock().activity = Some(activity);
        self.notify();
    }

    pub fn status(&self) -> Status {
        let active = self.active.read().clone();
        let stats =
            active.as_ref().map_or_else(Stats::default, |a| a.space.index.read(|t| t.stats()));
        Status {
            phase: self.phase.lock().clone(),
            user: active.as_ref().map(|a| a.user.clone()),
            drive: self.drive.lock().clone(),
            sync: self.sync.lock().clone(),
            unsaved: active.as_ref().is_some_and(|a| a.space.has_changes()),
            encryption: active.as_ref().map_or(Encryption::None, |a| a.space.encryption()),
            stats,
            settings: self.store.settings(),
            winfsp: mount::winfsp_installed(),
            free_letters: mount::free_letters(),
            preview_bytes: self.previews.size(),
        }
    }

    pub fn transfers(&self) -> Vec<Transfer> {
        self.transfers.list()
    }

    fn active(&self) -> Result<Arc<Active>> {
        self.active.read().clone().ok_or(Error::NotSignedIn)
    }

    fn client(&self) -> Result<Arc<Telegram>> {
        self.telegram.read().clone().ok_or(Error::MissingApiKey)
    }

    // ---- Signing in ----

    pub async fn set_api_key(self: &Arc<Self>, id: &str, hash: &str) -> Result<()> {
        if self.active.read().is_some() {
            return Err(Error::Invalid("Sign out before changing the API key.".into()));
        }
        let api = ApiKey::parse(id, hash)?;
        let telegram = Arc::new(Telegram::new(api.clone(), None));
        telegram.check_api_key().await?;
        self.store.update_account(|a| a.api = Some(api))?;
        *self.telegram.write() = Some(telegram.clone());
        self.show_qr(telegram);
        Ok(())
    }

    /// Goes back to the API key form.
    pub fn change_api_key(&self) -> Result<()> {
        if self.active.read().is_some() {
            return Err(Error::Invalid("Sign out before changing the API key.".into()));
        }
        self.replace_connecting(None);
        self.set_phase(Phase::NeedsApiKey);
        Ok(())
    }

    /// Returns to the QR code from any other sign-in step.
    pub async fn restart_sign_in(self: &Arc<Self>) -> Result<()> {
        if self.active.read().is_some() {
            return Ok(());
        }
        *self.login.lock().await = Login::Idle;
        self.show_qr(self.client()?);
        Ok(())
    }

    fn show_qr(self: &Arc<Self>, telegram: Arc<Telegram>) {
        self.set_phase(Phase::SignedOut { qr: None });
        let engine = self.clone();
        let task = tokio::spawn(async move {
            loop {
                let show = |text: String| {
                    engine.set_phase(Phase::SignedOut { qr: Qr::new(&text) });
                };
                match telegram.qr_login(show).await {
                    Ok(step) => return engine.signed_in_step(telegram, step).await,
                    Err(e) => {
                        tracing::warn!("QR sign-in: {e}");
                        engine.set_phase(Phase::SignedOut { qr: None });
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                }
            }
        });
        self.replace_connecting(Some(task));
    }

    fn replace_connecting(&self, task: Option<JoinHandle<()>>) {
        if let Some(old) = std::mem::replace(&mut *self.connecting.lock(), task) {
            old.abort();
        }
    }

    pub async fn request_code(&self, phone: &str) -> Result<()> {
        let telegram = self.client()?;
        let phone: String = phone.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect();
        if phone.len() < 6 {
            return Err(Error::Invalid(
                "Enter your phone number with its country code, for example +855.".into(),
            ));
        }
        let token = telegram.request_code(&phone).await?;
        self.replace_connecting(None);
        *self.login.lock().await = Login::Code(token);
        self.set_phase(Phase::NeedsCode { phone });
        Ok(())
    }

    pub async fn submit_code(self: &Arc<Self>, code: &str) -> Result<()> {
        let telegram = self.client()?;
        let step = {
            let login = self.login.lock().await;
            let Login::Code(token) = &*login else { return Err(expired()) };
            telegram.sign_in(token, code).await?
        };
        self.signed_in_step(telegram, step).await;
        Ok(())
    }

    pub async fn submit_password(self: &Arc<Self>, password: &str) -> Result<()> {
        let telegram = self.client()?;
        {
            let mut login = self.login.lock().await;
            let Login::Password(token) = std::mem::replace(&mut *login, Login::Idle) else {
                return Err(expired());
            };
            if let Err((error, token)) = telegram.check_password(token, password).await {
                if let Some(token) = token {
                    *login = Login::Password(token);
                }
                return Err(error);
            }
        }
        self.signed_in_step(telegram, SignIn::Done).await;
        Ok(())
    }

    async fn signed_in_step(self: &Arc<Self>, telegram: Arc<Telegram>, step: SignIn) {
        match step {
            SignIn::PasswordNeeded(token) => {
                *self.login.lock().await = Login::Password(token);
                self.set_phase(Phase::NeedsPassword);
            }
            SignIn::Done => {
                *self.login.lock().await = Login::Idle;
                self.save_session(&telegram);
                self.connect(telegram);
            }
        }
    }

    fn save_session(&self, telegram: &Telegram) {
        let saved = telegram
            .save_session()
            .and_then(|session| self.store.update_account(|a| a.session = Some(session)));
        if let Err(e) = saved {
            tracing::error!("The sign-in could not be saved: {e}");
        }
    }

    /// Opens the drive, and keeps trying while there is no connection.
    fn connect(self: &Arc<Self>, telegram: Arc<Telegram>) {
        self.set_phase(Phase::Connecting);
        let engine = self.clone();
        let task = tokio::spawn(async move {
            let mut wait = 5;
            loop {
                let error = match engine.open(&telegram).await {
                    Ok(()) => return,
                    Err(Error::NotSignedIn) => {
                        tracing::warn!("Telegram ended this session.");
                        return engine.session_ended().await;
                    }
                    Err(e) => e,
                };
                tracing::warn!("Not connected: {error}");
                engine.set_phase(Phase::Offline { message: error.to_string() });
                let pause = match error {
                    Error::FloodWait(seconds) => u64::from(seconds) + 1,
                    _ => wait,
                };
                let _ = timeout(Duration::from_secs(pause), engine.retry_now.notified()).await;
                engine.set_phase(Phase::Connecting);
                wait = (wait * 2).min(60);
            }
        });
        self.replace_connecting(Some(task));
    }

    pub fn retry(&self) {
        self.retry_now.notify_one();
    }

    async fn open(self: &Arc<Self>, telegram: &Arc<Telegram>) -> Result<()> {
        if !telegram.is_authorized().await? {
            return Err(Error::NotSignedIn);
        }
        let user = telegram.load_me().await?;
        let index_file = self.options.data_dir.join("index.json");
        if self.store.account().user_id.is_some_and(|id| id != user.id) {
            // Someone else used T2Drive here before. Their index must not mix with this one.
            Index::open(index_file.clone()).clear()?;
            self.previews.clear().await;
            self.store.update_account(|a| {
                *a = Account { api: a.api.take(), session: a.session.take(), ..Account::default() };
            })?;
        }
        self.store.update_account(|a| a.user_id = Some(user.id))?;

        let saved = self.store.account().main_channel;
        let chat = telegram.open_main_channel(saved.clone()).await?;
        if saved.is_none() {
            // Remembered at once, so that trying again cannot create a second channel. A channel
            // that replaces a lost one is remembered only after the index has been cleaned up.
            self.store.update_account(|a| a.main_channel = Some(chat.clone()))?;
        }
        let space = Workspace::open(WorkspaceOptions {
            remote: telegram.clone(),
            store: self.store.clone(),
            index_file,
            previews: self.previews.clone(),
            transfers: self.transfers.clone(),
            folder_channels: self.folder_channels.clone(),
            main_channel_lost: saved.is_some_and(|s| s.key() != chat.key()),
        })
        .await?;
        self.store.update_account(|a| a.main_channel = Some(chat))?;
        self.save_session(telegram);

        let active = Arc::new(Active { space, user });
        *self.active.write() = Some(active.clone());
        *self.sync.lock() = SyncStatus { last_at: Some(now_ms()), ..SyncStatus::default() };
        self.set_phase(Phase::Ready);
        *self.background.lock() = vec![
            tokio::spawn(self.clone().keep_saved(active.clone())),
            tokio::spawn(self.clone().keep_synced(active)),
        ];
        if self.store.settings().auto_mount {
            // A failure is kept in the drive status, where the window shows it.
            let _ = self.mount(None).await;
        }
        Ok(())
    }

    /// Returns once the sync tasks have really ended, so they cannot write anything afterwards.
    async fn stop_background(&self) {
        let tasks = std::mem::take(&mut *self.background.lock());
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            let _ = task.await;
        }
    }

    /// Stops everything that belongs to the signed-in drive.
    async fn close(&self) {
        self.unmount().await;
        self.stop_background().await;
        *self.active.write() = None;
        *self.sync.lock() = SyncStatus::default();
    }

    /// Telegram ended the session. The index stays here for when the same person returns.
    async fn session_ended(self: &Arc<Self>) {
        if let Ok(active) = self.active() {
            let _ = active.space.save();
        }
        self.close().await;
        let account = self.store.account();
        if let Err(e) = self.store.update_account(|a| a.session = None) {
            tracing::error!("The old sign-in could not be removed: {e}");
        }
        let Some(api) = account.api else { return self.set_phase(Phase::NeedsApiKey) };
        let telegram = Arc::new(Telegram::new(api, None));
        *self.telegram.write() = Some(telegram.clone());
        self.show_qr(telegram);
    }

    /// Signs out and removes everything personal from this computer, but keeps the API key and
    /// settings. `force` gives up on changes that could not be saved to Telegram.
    pub async fn sign_out(self: &Arc<Self>, force: bool) -> Result<()> {
        let active = self.active()?;
        self.leave(&active, force).await?;
        active.space.index.clear()?;
        self.previews.clear().await;
        delete_dir(&self.rclone_cache()).await;
        let api = self.store.account().api.ok_or(Error::MissingApiKey)?;
        self.store.forget_account(&api)?;
        let telegram = Arc::new(Telegram::new(api, None));
        *self.telegram.write() = Some(telegram.clone());
        self.show_qr(telegram);
        Ok(())
    }

    /// Signs out if needed and returns T2Drive to how it was when first installed. Files in
    /// Telegram stay. `force` works as in [`Self::sign_out`].
    ///
    /// Returns false if something could not be deleted, for example because it is open elsewhere.
    pub async fn erase(self: &Arc<Self>, force: bool) -> Result<bool> {
        if self.active.read().is_none() && !force {
            if self.store.account().index_dirty {
                return Err(Error::Invalid(
                    "Your latest changes have not been saved to Telegram yet.".into(),
                ));
            }
            self.check_waiting_uploads()?;
        }
        // Connecting may still finish while it is being stopped, so look at `active` after it.
        let connecting = self.connecting.lock().take();
        if let Some(task) = connecting {
            task.abort();
            let _ = task.await;
        }
        let active = self.active.read().clone();
        if let Some(active) = active {
            self.leave(&active, force).await?;
        } else if self.store.account().session.is_some() {
            self.end_session().await;
        }

        *self.login.lock().await = Login::Idle;
        *self.telegram.write() = None;
        self.previews.clear().await;
        self.store.reset();
        let settings = self.store.settings();
        self.folder_channels.store(settings.folder_channels, Ordering::Relaxed);
        self.previews.set_limit(u64::from(settings.preview_cache_mb) * MB).await;
        let data = delete_dir(&self.options.data_dir).await;
        let cache = delete_dir(&self.options.cache_dir).await;
        self.set_phase(Phase::NeedsApiKey);
        Ok(data && cache)
    }

    /// Takes the drive offline for good. On an error nothing was lost and it keeps running.
    async fn leave(self: &Arc<Self>, active: &Active, force: bool) -> Result<()> {
        let was_mounted = self.letter().is_some();
        self.unmount().await;
        let saved = match timeout(FINAL_PUSH, active.space.push()).await {
            Ok(result) => result.and_then(|()| self.check_waiting_uploads()),
            Err(_) => Err(Error::Network("no answer".into())),
        };
        if let Err(e) = saved
            && !force
        {
            if was_mounted {
                // A failure is kept in the drive status, where the window shows it.
                let _ = self.mount(None).await;
            }
            return Err(e);
        }
        // Sync would mistake the ended session for one that Telegram ended.
        self.stop_background().await;
        self.end_session().await;
        self.close().await;
        Ok(())
    }

    async fn end_session(&self) {
        let Ok(telegram) = self.client() else { return };
        match timeout(FINAL_SIGN_OUT, telegram.sign_out()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("Telegram did not confirm signing out: {e}"),
            Err(_) => tracing::warn!("Telegram did not confirm signing out: no answer"),
        }
    }

    /// In disk cache mode, files can be on this computer only. Deleting the cache loses them.
    fn check_waiting_uploads(&self) -> Result<()> {
        match mount::waiting_uploads(&self.rclone_cache()) {
            0 => Ok(()),
            1 => Err(Error::Invalid("1 file is still waiting to be uploaded.".into())),
            n => Err(Error::Invalid(format!("{n} files are still waiting to be uploaded."))),
        }
    }

    // ---- The drive ----

    fn rclone_cache(&self) -> PathBuf {
        self.options.cache_dir.join("rclone")
    }

    pub async fn mount(self: &Arc<Self>, letter: Option<char>) -> Result<()> {
        let active = self.active()?;
        let mut settings = self.store.settings();
        if let Some(letter) = letter
            && letter != settings.letter
        {
            settings = self.store.set_settings(Settings { letter, ..settings })?;
        }
        let mut mounted = self.mounted.lock().await;
        if let Some(old) = mounted.take() {
            old.stop().await;
        }
        let letter = settings.letter;
        self.set_drive(DriveState::Mounting, Some(letter), None);
        let result = Mount::start(MountOptions {
            rclone: self.options.rclone.clone(),
            letter,
            port: active.space.server.port,
            token: active.space.server.token.clone(),
            cache_dir: self.rclone_cache(),
            disk_cache_gb: settings.disk_cache.then_some(settings.disk_cache_gb),
        })
        .await;
        match result {
            Ok(mount) => {
                let (gone, engine) = (mount.exited(), self.clone());
                *mounted = Some(mount);
                self.set_drive(DriveState::Mounted, Some(letter), None);
                tokio::spawn(async move {
                    gone.await;
                    // A drive we stopped ourselves is no longer in `mounted`.
                    let mut mounted = engine.mounted.lock().await;
                    if mounted.as_ref().is_some_and(Mount::has_exited) {
                        *mounted = None;
                        let reason = "The drive stopped. Mount it again to continue.".to_owned();
                        engine.set_drive(DriveState::Unmounted, None, Some(reason));
                    }
                });
                Ok(())
            }
            Err(e) => {
                self.set_drive(DriveState::Unmounted, None, Some(e.to_string()));
                Err(e)
            }
        }
    }

    pub async fn unmount(&self) {
        let mut mounted = self.mounted.lock().await;
        if let Some(mount) = mounted.take() {
            mount.stop().await;
        }
        self.set_drive(DriveState::Unmounted, None, None);
    }

    fn set_drive(&self, state: DriveState, letter: Option<char>, error: Option<String>) {
        *self.drive.lock() = DriveStatus { state, letter, error };
        self.notify();
    }

    /// Letter of the mounted drive.
    pub fn letter(&self) -> Option<char> {
        let drive = self.drive.lock();
        if drive.state == DriveState::Mounted { drive.letter } else { None }
    }

    // ---- Settings ----

    pub fn settings(&self) -> Settings {
        self.store.settings()
    }

    pub async fn update_settings(self: &Arc<Self>, new: Settings) -> Result<()> {
        let old = self.store.settings();
        let new = self.store.set_settings(new)?;
        self.folder_channels.store(new.folder_channels, Ordering::Relaxed);
        self.previews.set_limit(u64::from(new.preview_cache_mb) * MB).await;
        self.notify();
        let remount = old.letter != new.letter
            || old.disk_cache != new.disk_cache
            || (new.disk_cache && old.disk_cache_gb != new.disk_cache_gb);
        if remount && self.letter().is_some() {
            self.mount(None).await?;
        }
        Ok(())
    }

    pub async fn clear_previews(&self) {
        self.previews.clear().await;
        self.notify();
    }

    // ---- Encryption ----

    pub async fn enable_encryption(&self, password: String) -> Result<()> {
        self.active()?.space.enable_encryption(password).await?;
        self.notify();
        Ok(())
    }

    pub async fn unlock(&self, password: String) -> Result<()> {
        self.active()?.space.unlock(password).await?;
        self.notify();
        Ok(())
    }

    pub async fn change_password(&self, old: String, new: String) -> Result<()> {
        self.active()?.space.change_password(old, new).await
    }

    pub fn set_encrypting(&self, on: bool) -> Result<()> {
        self.active()?.space.set_encrypting(on)
    }

    // ---- Imports and folders ----

    /// `fetch` works as in [`Self::channels`].
    pub async fn chats(&self, fetch: bool) -> Result<Vec<ChatChoice>> {
        let active = self.active()?;
        let chats = self.client()?.list_chats(fetch).await?;
        Ok(active.space.index.read(|t| {
            let choice = |chat: &ChatRef, title: String, kind, mine| {
                let id = chat.key();
                let selected = t.meta.imports.get(&id).is_some_and(|i| i.enabled);
                ChatChoice { id, title, kind, mine, selected }
            };
            let listed: HashSet<String> = chats.iter().map(|c| c.chat.key()).collect();
            let chosen = t.meta.imports.values().filter(|i| i.enabled);
            let unlisted = chosen
                .filter(|i| !listed.contains(&i.chat.key()))
                .map(|i| choice(&i.chat, i.title.clone(), i.kind, false));
            let mut out: Vec<ChatChoice> = chats
                .into_iter()
                .map(|c| (c.folder, choice(&c.chat, c.title, c.kind, c.mine)))
                // The user's own private channels are chosen as folders instead.
                .filter(|(folder, choice)| !folder || choice.selected)
                .map(|(_, choice)| choice)
                .collect();
            out.extend(unlisted);
            out
        }))
    }

    /// Imports from exactly these chats from now on. Files already imported stay.
    pub async fn set_imports(&self, ids: Vec<String>) -> Result<()> {
        let active = self.active()?;
        // Everything that can be chosen was listed before or is already in the index.
        let chats = self.client()?.list_chats(false).await?;
        active.space.index.update(|t| {
            let now = now_ms();
            for import in t.meta.imports.values_mut() {
                let wanted = ids.contains(&import.chat.key());
                if import.enabled != wanted {
                    import.enabled = wanted;
                    import.touched = now;
                }
            }
            for chat in chats.into_iter().filter(|c| ids.contains(&c.chat.key())) {
                t.meta.imports.entry(chat.chat.key()).or_insert(ImportChat {
                    chat: chat.chat,
                    title: chat.title,
                    kind: chat.kind,
                    enabled: true,
                    last_id: 0,
                    touched: now,
                });
            }
            Ok(())
        })?;
        self.sync_now();
        Ok(())
    }

    /// With `fetch`, also looks in Telegram for new ones. That can take minutes.
    pub async fn channels(&self, fetch: bool) -> Result<Vec<ChannelChoice>> {
        self.active()?.space.folders.channels(fetch).await
    }

    /// Puts some channels on the drive and takes others off.
    pub async fn choose_channels(&self, show: &[String], hide: &[String]) -> Result<()> {
        let active = self.active()?;
        if self.transfers.list().iter().any(|t| t.direction == Direction::Upload) {
            return Err(Error::Invalid("Wait until the current uploads are done.".into()));
        }
        // They would be uploaded into a folder that is no longer there.
        self.check_waiting_uploads()?;
        active.space.folders.choose(show, hide).await?;
        self.sync_now();
        Ok(())
    }

    // ---- Keeping everything up to date ----

    pub fn sync_now(&self) {
        self.sync_now.notify_one();
    }

    /// Writes changes to this computer about a second after they happen.
    async fn keep_saved(self: Arc<Self>, active: Arc<Active>) {
        let mut changes = active.space.index.subscribe();
        while changes.changed().await.is_ok() {
            tokio::time::sleep(Duration::from_secs(1)).await;
            changes.mark_unchanged();
            if let Err(e) = active.space.save() {
                tracing::error!("The index could not be saved on this computer: {e}");
            }
            self.notify();
        }
    }

    async fn keep_synced(self: Arc<Self>, active: Arc<Active>) {
        let space = &active.space;
        let mut tick = interval(TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut jobs = Jobs {
            pull: Due::later(),
            folders: Due::now(),
            import: Due::now(),
            missing: Due::later(),
        };
        let mut seen = space.index.revision();
        let mut last_change = Instant::now();
        let mut first_change: Option<Instant> = None;
        let mut pause_until = Instant::now();

        loop {
            let asked = tokio::select! {
                _ = tick.tick() => false,
                () = self.sync_now.notified() => true,
            };
            let revision = space.index.revision();
            if revision != seen {
                seen = revision;
                last_change = Instant::now();
            }
            if space.has_changes() {
                first_change.get_or_insert_with(Instant::now);
            } else {
                first_change = None;
            }
            if !asked && Instant::now() < pause_until {
                continue;
            }
            let push = first_change.is_some_and(|first| {
                last_change.elapsed() >= PUSH_QUIET || first.elapsed() >= PUSH_LATEST
            });
            let result = self.sync_round(space, &mut jobs, asked, push).await;

            let notify = {
                let mut sync = self.sync.lock();
                let was_busy = sync.activity.take().is_some();
                let had_error = sync.error.take().is_some();
                match result {
                    Ok(worked) => {
                        if worked {
                            sync.last_at = Some(now_ms());
                        }
                        worked || was_busy || had_error
                    }
                    Err(Error::NotSignedIn) => {
                        let engine = self.clone();
                        // Closing aborts this task, so it has to happen in another one.
                        tokio::spawn(async move { engine.session_ended().await });
                        return;
                    }
                    Err(e) => {
                        tracing::warn!("Sync: {e}");
                        let wait = if let Error::FloodWait(s) = e { u64::from(s) + 1 } else { 30 };
                        pause_until = Instant::now() + Duration::from_secs(wait);
                        sync.error = Some(e.to_string());
                        true
                    }
                }
            };
            if notify {
                self.notify();
            }
        }
    }

    /// Runs the jobs that are due. Returns whether there were any.
    async fn sync_round(
        &self,
        space: &Workspace,
        jobs: &mut Jobs,
        asked: bool,
        push: bool,
    ) -> Result<bool> {
        let every = self.store.settings().import_every_minutes;
        let every = every.map(|m| Duration::from_secs(u64::from(m) * 60));
        let mut worked = false;
        if asked || jobs.pull.is_due(Some(PULL_EVERY)) {
            space.pull().await?;
            jobs.pull.done();
            worked = true;
        }
        if asked || jobs.folders.is_due(Some(FOLDERS_EVERY)) {
            if asked {
                self.set_activity("Checking folders".into());
            }
            space.refresh_folders().await?;
            jobs.folders.done();
            worked = true;
        }
        if asked || jobs.import.is_due(every) {
            let progress = |p: crate::import::ImportProgress| {
                self.set_activity(format!("Importing from {}", p.chat));
            };
            space.import(progress).await?;
            jobs.import.done();
            worked = true;
        }
        if asked || jobs.missing.is_due(Some(MISSING_EVERY)) {
            let removed = space.remove_missing().await?;
            if removed > 0 {
                tracing::info!("{removed} files were deleted in Telegram.");
            }
            jobs.missing.done();
            worked = true;
        }
        if asked || push {
            space.push().await?;
            worked = true;
        }
        Ok(worked)
    }

    /// Call before the process ends.
    pub async fn shutdown(&self) {
        self.replace_connecting(None);
        let Ok(active) = self.active() else { return };
        self.unmount().await;
        if let Err(e) = active.space.save() {
            tracing::error!("The index could not be saved on this computer: {e}");
        }
        match timeout(FINAL_PUSH, active.space.push()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("Changes will be uploaded next time: {e}"),
            Err(_) => tracing::warn!("Changes will be uploaded next time: no answer"),
        }
        if let Ok(telegram) = self.client() {
            self.save_session(&telegram);
        }
    }
}

/// Returns whether the folder is gone.
async fn delete_dir(dir: &Path) -> bool {
    match tokio::fs::remove_dir_all(dir).await {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => {
            tracing::warn!("{} could not be deleted: {e}", dir.display());
            false
        }
    }
}

fn expired() -> Error {
    Error::Invalid("This sign-in has expired. Start again.".into())
}

struct Jobs {
    pull: Due,
    folders: Due,
    import: Due,
    missing: Due,
}

/// A job that repeats. A failed run stays due.
struct Due {
    last: Option<Instant>,
}

impl Due {
    fn now() -> Self {
        Self { last: None }
    }

    /// First run one full period from now.
    fn later() -> Self {
        Self { last: Some(Instant::now()) }
    }

    /// `None` means never.
    fn is_due(&self, every: Option<Duration>) -> bool {
        every.is_some_and(|every| self.last.is_none_or(|last| last.elapsed() >= every))
    }

    fn done(&mut self) {
        self.last = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{index::Part, remote::ChatRef, testing::FakeTelegram};

    struct Setup {
        dir: tempfile::TempDir,
        engine: Arc<Engine>,
    }

    /// An engine with a key, changed settings and something in every place data is kept.
    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().join("cache");
        for file in ["rclone/vfs/T2DRIVE/a.txt", "previews/x.chunk"] {
            let file = cache_dir.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"private").unwrap();
        }
        let engine = Engine::new(Options {
            data_dir: dir.path().join("data"),
            cache_dir,
            rclone: "".into(),
        });
        let api = ApiKey::parse("1", &"0".repeat(32)).unwrap();
        engine.store.update_account(|a| a.api = Some(api)).unwrap();
        engine.store.set_settings(Settings { letter: 'X', ..Settings::default() }).unwrap();
        Setup { dir, engine }
    }

    impl Setup {
        /// Signs in to a pretend Telegram, with one change that was not uploaded yet.
        async fn sign_in(&self) -> Arc<FakeTelegram> {
            let telegram = Arc::new(FakeTelegram::default());
            let engine = &self.engine;
            let space = Workspace::open(WorkspaceOptions {
                remote: telegram.clone(),
                store: engine.store.clone(),
                index_file: engine.options.data_dir.join("index.json"),
                previews: engine.previews.clone(),
                transfers: engine.transfers.clone(),
                folder_channels: engine.folder_channels.clone(),
                main_channel_lost: false,
            })
            .await
            .unwrap();
            let msg = telegram.post(None, "a.txt", "", b"a");
            let part = Part { chat: None::<ChatRef>, msg, size: 1, owned: true, salt: None };
            space.index.update(|t| t.put_file("/a.txt", 1, vec![part], None)).unwrap();
            let user = User { id: 1, name: "Someone".into(), username: None };
            let active = Arc::new(Active { space, user });
            *engine.active.write() = Some(active.clone());
            *engine.background.lock() = vec![tokio::spawn(engine.clone().keep_saved(active))];
            telegram
        }

        fn assert_erased(&self) {
            let left: Vec<_> = std::fs::read_dir(self.dir.path()).unwrap().flatten().collect();
            assert!(left.is_empty(), "{left:?}");
            let status = self.engine.status();
            assert!(matches!(status.phase, Phase::NeedsApiKey));
            assert!(status.user.is_none());
            assert_eq!(status.settings, Settings::default());
            assert_eq!(status.preview_bytes, 0);
            assert!(self.engine.store.account().api.is_none());
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn erasing_saves_changes_first_and_leaves_telegram_alone() {
        let setup = setup();
        let telegram = setup.sign_in().await;
        assert!(setup.engine.erase(false).await.unwrap());
        setup.assert_erased();
        assert_eq!((telegram.index_copies(), telegram.messages(None).len()), (1, 1));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn erasing_asks_before_losing_changes() {
        let setup = setup();
        let telegram = setup.sign_in().await;
        telegram.offline.store(true, Ordering::Relaxed);
        assert!(setup.engine.erase(false).await.is_err());
        assert!(setup.engine.active().is_ok(), "the drive keeps running");
        assert!(setup.engine.store.account().api.is_some());
        assert_eq!(setup.engine.background.lock().len(), 1);

        assert!(setup.engine.erase(true).await.unwrap());
        setup.assert_erased();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn erasing_works_without_being_signed_in() {
        let setup = setup();
        setup.engine.store.update_account(|a| a.index_dirty = true).unwrap();
        assert!(matches!(setup.engine.erase(false).await, Err(Error::Invalid(_))));
        assert_eq!(setup.engine.status().settings.letter, 'X');
        assert!(setup.engine.erase(true).await.unwrap());
        setup.assert_erased();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn files_waiting_in_the_disk_cache_are_not_lost_silently() {
        let setup = setup();
        let meta = setup.engine.rclone_cache().join("vfsMeta/T2DRIVE/a.txt");
        std::fs::create_dir_all(meta.parent().unwrap()).unwrap();
        std::fs::write(&meta, br#"{"Size": 1, "Dirty": true}"#).unwrap();
        setup.sign_in().await;
        let error = setup.engine.erase(false).await.unwrap_err();
        assert!(error.to_string().starts_with("1 file is still waiting"), "{error}");
        let error = setup.engine.sign_out(false).await.unwrap_err();
        assert!(error.to_string().starts_with("1 file is still waiting"), "{error}");
        assert!(meta.exists());
        assert!(setup.engine.erase(true).await.unwrap());
        setup.assert_erased();
    }
}
