// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod logs;
mod tray;

use std::{sync::Arc, time::Duration};

use t2drive_core::engine::{Engine, Options};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_log::{RotationStrategy, Target, TargetKind};

/// Passed by Windows when it starts T2Drive at sign-in.
const HIDDEN: &str = "--hidden";

fn main() {
    tauri::Builder::default()
        // Has to be the first plugin, so a second copy stops before doing anything else.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show_window(app)))
        .plugin(
            tauri_plugin_log::Builder::new()
                .clear_targets()
                .target(Target::new(TargetKind::LogDir { file_name: Some(logs::NAME.into()) }))
                .target(Target::new(TargetKind::Stdout))
                .level(log::LevelFilter::Warn)
                .level_for("t2drive", log::LevelFilter::Info)
                .level_for("t2drive_core", log::LevelFilter::Info)
                .level_for("rclone", log::LevelFilter::Info)
                .max_file_size(2 * 1024 * 1024)
                .rotation_strategy(RotationStrategy::KeepOne)
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::Builder::new().args([HIDDEN]).app_name("T2Drive").build())
        .invoke_handler(tauri::generate_handler![
            commands::status,
            commands::transfers,
            commands::set_api_key,
            commands::change_api_key,
            commands::request_code,
            commands::submit_code,
            commands::submit_password,
            commands::restart_sign_in,
            commands::retry,
            commands::sign_out,
            commands::mount,
            commands::unmount,
            commands::open_drive,
            commands::install_winfsp,
            commands::sync_now,
            commands::update_settings,
            commands::clear_previews,
            commands::enable_encryption,
            commands::unlock,
            commands::change_password,
            commands::set_encrypting,
            commands::chats,
            commands::set_imports,
            commands::channels,
            commands::choose_channels,
            commands::autostart,
            commands::set_autostart,
            commands::open_page,
            commands::open_log,
            commands::erase,
            commands::log_size,
            commands::clear_log,
        ])
        .setup(|app| {
            let local = app.path().app_local_data_dir()?;
            let exe_dir = std::env::current_exe()?.parent().map(ToOwned::to_owned);
            let engine = Engine::new(Options {
                data_dir: local.join("data"),
                cache_dir: local.join("cache"),
                rclone: exe_dir.unwrap_or_default().join("rclone.exe"),
            });
            app.manage(engine.clone());
            tray::create(app.handle())?;
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                engine.start();
                forward_changes(handle, engine).await;
            });
            if !std::env::args().any(|arg| arg == HIDDEN) {
                show_window(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // The drive has to stay available, so closing the window only hides it.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("T2Drive could not start")
        .run(|_, event| {
            if let RunEvent::ExitRequested { code: None, api, .. } = event {
                api.prevent_exit();
            }
        });
}

pub fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Keeps the window and the tray up to date without flooding them.
async fn forward_changes(app: AppHandle, engine: Arc<Engine>) {
    let mut status = engine.subscribe();
    let mut transfers = engine.transfers.subscribe();
    status.mark_changed();
    loop {
        tokio::select! {
            Ok(()) = status.changed() => {
                let now = engine.status();
                tray::update(&app, &now);
                let _ = app.emit("status", now);
            }
            Ok(()) = transfers.changed() => {
                let _ = app.emit("transfers", engine.transfers());
            }
            else => return,
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// Asks first when files are still on their way to Telegram.
pub fn quit(app: &AppHandle) {
    let engine = app.state::<Arc<Engine>>().inner().clone();
    if !engine.transfers.uploading() {
        return finish(app.clone(), engine);
    }
    let handle = app.clone();
    app.dialog()
        .message("Files are still uploading. If you quit now, those files will not be saved.")
        .title("Quit T2Drive?")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Quit anyway".into(),
            "Keep uploading".into(),
        ))
        .show(move |confirmed| {
            if confirmed {
                finish(handle, engine);
            }
        });
}

fn finish(app: AppHandle, engine: Arc<Engine>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
    tauri::async_runtime::spawn(async move {
        engine.shutdown().await;
        app.exit(0);
    });
}
