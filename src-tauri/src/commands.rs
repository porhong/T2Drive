//! The window's side door into the engine. No logic lives here.
//!
//! Every command is async, because async commands run inside the Tokio runtime the engine needs.

use std::sync::Arc;

use serde::Deserialize;
use t2drive_core::{
    Error, Result,
    config::Settings,
    engine::{ChatChoice, Engine, Status},
    folders::ChannelChoice,
    transfers::Transfer,
};
use tauri::{AppHandle, Manager, State, path::BaseDirectory};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use crate::logs;

type App<'a> = State<'a, Arc<Engine>>;

fn other(e: impl std::fmt::Display) -> Error {
    Error::Io(std::io::Error::other(e.to_string()))
}

#[tauri::command]
pub async fn status(engine: App<'_>) -> Result<Status> {
    Ok(engine.status())
}

#[tauri::command]
pub async fn transfers(engine: App<'_>) -> Result<Vec<Transfer>> {
    Ok(engine.transfers())
}

// ---- Signing in ----

#[tauri::command]
pub async fn set_api_key(engine: App<'_>, id: String, hash: String) -> Result<()> {
    engine.set_api_key(&id, &hash).await
}

#[tauri::command]
pub async fn change_api_key(engine: App<'_>) -> Result<()> {
    engine.change_api_key()
}

#[tauri::command]
pub async fn request_code(engine: App<'_>, phone: String) -> Result<()> {
    engine.request_code(&phone).await
}

#[tauri::command]
pub async fn submit_code(engine: App<'_>, code: String) -> Result<()> {
    engine.submit_code(&code).await
}

#[tauri::command]
pub async fn submit_password(engine: App<'_>, password: String) -> Result<()> {
    engine.submit_password(&password).await
}

#[tauri::command]
pub async fn restart_sign_in(engine: App<'_>) -> Result<()> {
    engine.restart_sign_in().await
}

#[tauri::command]
pub async fn retry(engine: App<'_>) -> Result<()> {
    engine.retry();
    Ok(())
}

#[tauri::command]
pub async fn sign_out(engine: App<'_>, force: bool) -> Result<()> {
    engine.sign_out(force).await
}

// ---- The drive ----

#[tauri::command]
pub async fn mount(engine: App<'_>, letter: Option<char>) -> Result<()> {
    engine.mount(letter).await
}

#[tauri::command]
pub async fn unmount(engine: App<'_>) -> Result<()> {
    engine.unmount().await;
    Ok(())
}

#[tauri::command]
pub async fn open_drive(engine: App<'_>) -> Result<()> {
    open_in_explorer(&engine)
}

pub fn open_in_explorer(engine: &Engine) -> Result<()> {
    let letter = engine.letter().ok_or_else(|| Error::Mount("Mount the drive first.".into()))?;
    tauri_plugin_opener::open_path(format!("{letter}:\\"), None::<&str>).map_err(other)
}

/// Runs the bundled WinFsp installer. Windows asks for permission itself.
#[tauri::command]
pub async fn install_winfsp(app: AppHandle, engine: App<'_>) -> Result<()> {
    const DONE: i32 = 0;
    const DONE_RESTART_LATER: i32 = 3010;
    const CANCELLED: i32 = 1602;
    let msi = app.path().resolve("winfsp.msi", BaseDirectory::Resource).map_err(other)?;
    let status = tokio::process::Command::new("msiexec.exe")
        .arg("/i")
        .arg(msi)
        .args(["/passive", "/norestart"])
        .status()
        .await?;
    match status.code() {
        Some(DONE | DONE_RESTART_LATER) => engine.mount(None).await,
        Some(CANCELLED) => Err(Error::Mount("WinFsp was not installed.".into())),
        code => Err(Error::Mount(format!(
            "WinFsp could not be installed (code {}).",
            code.unwrap_or(-1)
        ))),
    }
}

#[tauri::command]
pub async fn sync_now(engine: App<'_>) -> Result<()> {
    engine.sync_now();
    Ok(())
}

// ---- Settings ----

#[tauri::command]
pub async fn update_settings(engine: App<'_>, settings: Settings) -> Result<()> {
    engine.update_settings(settings).await
}

#[tauri::command]
pub async fn clear_previews(engine: App<'_>) -> Result<()> {
    engine.clear_previews().await;
    Ok(())
}

#[tauri::command]
pub async fn autostart(app: AppHandle) -> Result<bool> {
    app.autolaunch().is_enabled().map_err(other)
}

#[tauri::command]
pub async fn set_autostart(app: AppHandle, on: bool) -> Result<()> {
    let manager = app.autolaunch();
    if on { manager.enable() } else { manager.disable() }.map_err(other)
}

// ---- Encryption ----

#[tauri::command]
pub async fn enable_encryption(engine: App<'_>, password: String) -> Result<()> {
    engine.enable_encryption(password).await
}

#[tauri::command]
pub async fn unlock(engine: App<'_>, password: String) -> Result<()> {
    engine.unlock(password).await
}

#[tauri::command]
pub async fn change_password(engine: App<'_>, old: String, new: String) -> Result<()> {
    engine.change_password(old, new).await
}

#[tauri::command]
pub async fn set_encrypting(engine: App<'_>, on: bool) -> Result<()> {
    engine.set_encrypting(on)
}

// ---- Imports and folders ----

#[tauri::command]
pub async fn chats(engine: App<'_>, fetch: bool) -> Result<Vec<ChatChoice>> {
    engine.chats(fetch).await
}

#[tauri::command]
pub async fn set_imports(engine: App<'_>, ids: Vec<String>) -> Result<()> {
    engine.set_imports(ids).await
}

#[tauri::command]
pub async fn channels(engine: App<'_>, fetch: bool) -> Result<Vec<ChannelChoice>> {
    engine.channels(fetch).await
}

#[tauri::command]
pub async fn choose_channels(engine: App<'_>, show: Vec<String>, hide: Vec<String>) -> Result<()> {
    engine.choose_channels(&show, &hide).await
}

// ---- Links ----

/// The only pages the window can open, so it cannot be used to open anything else.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Page {
    ApiKey,
    Winfsp,
    Rclone,
}

#[tauri::command]
pub async fn open_page(page: Page) -> Result<()> {
    let url = match page {
        Page::ApiKey => "https://my.telegram.org/apps",
        Page::Winfsp => "https://github.com/winfsp/winfsp",
        Page::Rclone => "https://rclone.org",
    };
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(other)
}

#[tauri::command]
pub async fn open_log(app: AppHandle) -> Result<()> {
    let dir = app.path().app_log_dir().map_err(other)?;
    tauri_plugin_opener::open_path(dir, None::<&str>).map_err(other)
}

// ---- Cleaning up ----

#[tauri::command]
pub async fn log_size(app: AppHandle) -> Result<u64> {
    Ok(logs::size(&app.path().app_log_dir().map_err(other)?))
}

#[tauri::command]
pub async fn clear_log(app: AppHandle) -> Result<()> {
    Ok(logs::clear(&app.path().app_log_dir().map_err(other)?)?)
}

/// Returns T2Drive to how it was when first installed. Files in Telegram stay.
#[tauri::command]
pub async fn erase(app: AppHandle, engine: App<'_>, force: bool) -> Result<()> {
    let mut complete = engine.erase(force).await?;

    // Past this point everything is gone from the window, so problems cannot be shown there.
    let autostart = app.autolaunch();
    if autostart.is_enabled().unwrap_or(false)
        && let Err(e) = autostart.disable()
    {
        log::warn!("Starting with Windows could not be turned off: {e}");
        complete = false;
    }
    if let Some(window) = app.get_webview_window("main")
        && let Err(e) = window.clear_all_browsing_data()
    {
        log::warn!("The window's own data could not be cleared: {e}");
    }
    if complete {
        // Kept otherwise, because it says what went wrong.
        clear_log(app).await
    } else {
        let folder = app.path().app_local_data_dir().map_err(other)?;
        app.dialog()
            .message(format!(
                "You are signed out, but some data could not be deleted. Quit T2Drive and delete \
                 this folder to remove the rest:\n\n{}",
                folder.display()
            ))
            .title("T2Drive")
            .kind(MessageDialogKind::Warning)
            .show(|_| {});
        Ok(())
    }
}
