use std::sync::Arc;

use t2drive_core::engine::{DriveState, Engine, Phase, Status};
use tauri::{
    AppHandle, Manager, Wry,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
};

use crate::{commands, quit, show_window};

struct Tray {
    icon: TrayIcon,
    open_drive: MenuItem<Wry>,
    mount: MenuItem<Wry>,
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let item =
        |id: &str, text: &str, enabled| MenuItem::with_id(app, id, text, enabled, None::<&str>);
    let open_drive = item("open-drive", "Open drive", false)?;
    let mount = item("mount", "Mount drive", false)?;
    let show = item("show", "Show window", true)?;
    let exit = item("quit", "Quit T2Drive", true)?;
    let line = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&open_drive, &mount, &line, &show, &exit])?;

    let mut builder = TrayIconBuilder::with_id("main")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("T2Drive")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open-drive" => open(app),
            "mount" => toggle_mount(app),
            "show" => show_window(app),
            "quit" => quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let icon = builder.build(app)?;
    app.manage(Tray { icon, open_drive, mount });
    Ok(())
}

pub fn update(app: &AppHandle, status: &Status) {
    let tray = app.state::<Tray>();
    let ready = matches!(status.phase, Phase::Ready);
    let letter = status.drive.letter.unwrap_or(status.settings.letter);
    let (action, tooltip) = match status.drive.state {
        DriveState::Mounted => ("Unmount drive", format!("T2Drive: {letter}: is mounted")),
        DriveState::Mounting => ("Mounting drive", format!("T2Drive: mounting {letter}:")),
        DriveState::Unmounted if ready => ("Mount drive", "T2Drive: not mounted".into()),
        DriveState::Unmounted => ("Mount drive", "T2Drive: not connected".into()),
    };
    let _ = tray.mount.set_text(action);
    let _ = tray.mount.set_enabled(ready && status.drive.state != DriveState::Mounting);
    let _ = tray.open_drive.set_enabled(status.drive.state == DriveState::Mounted);
    let _ = tray.icon.set_tooltip(Some(tooltip));
}

fn open(app: &AppHandle) {
    if let Err(e) = commands::open_in_explorer(app.state::<Arc<Engine>>().inner()) {
        log::warn!("The drive could not be opened: {e}");
    }
}

fn toggle_mount(app: &AppHandle) {
    let app = app.clone();
    let engine = app.state::<Arc<Engine>>().inner().clone();
    tauri::async_runtime::spawn(async move {
        if engine.letter().is_some() {
            engine.unmount().await;
        } else if engine.mount(None).await.is_err() {
            // The window shows the reason.
            show_window(&app);
        }
    });
}
