/// Commands the window may call. Each one also has to be allowed in `capabilities/main.json`.
const COMMANDS: &[&str] = &[
    "status",
    "transfers",
    "set_api_key",
    "change_api_key",
    "request_code",
    "submit_code",
    "submit_password",
    "restart_sign_in",
    "retry",
    "sign_out",
    "mount",
    "unmount",
    "open_drive",
    "install_winfsp",
    "sync_now",
    "update_settings",
    "clear_previews",
    "enable_encryption",
    "unlock",
    "change_password",
    "set_encrypting",
    "chats",
    "set_imports",
    "channels",
    "choose_channels",
    "autostart",
    "set_autostart",
    "open_page",
    "open_log",
    "erase",
    "log_size",
    "clear_log",
];

fn main() {
    let manifest = tauri_build::AppManifest::new().commands(COMMANDS);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("the Tauri build step failed");
}
