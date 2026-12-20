// Mirrors the types in crates/core/src/engine.rs.
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';

export type Qr = { size: number; modules: string };

export type Phase =
  | { name: 'needsApiKey' }
  | { name: 'signedOut'; qr: Qr | null }
  | { name: 'needsCode'; phone: string }
  | { name: 'needsPassword' }
  | { name: 'connecting' }
  | { name: 'offline'; message: string }
  | { name: 'ready' };

export type Settings = {
  letter: string;
  autoMount: boolean;
  diskCache: boolean;
  diskCacheGb: number;
  previewCacheMb: number;
  folderChannels: boolean;
  importEveryMinutes: number | null;
};

export type Status = {
  phase: Phase;
  user: { name: string; username: string | null } | null;
  drive: { state: 'unmounted' | 'mounting' | 'mounted'; letter: string | null; error: string | null };
  sync: { activity: string | null; lastAt: number | null; error: string | null };
  unsaved: boolean;
  encryption: 'none' | 'locked' | 'on' | 'paused';
  stats: { files: number; folders: number; bytes: number };
  settings: Settings;
  winfsp: boolean;
  freeLetters: string[];
  previewBytes: number;
};

export type Transfer = {
  id: number;
  name: string;
  direction: 'upload' | 'download';
  done: number;
  total: number | null;
};

export type ChatChoice = {
  id: string;
  title: string;
  kind: 'saved' | 'channel' | 'group';
  mine: boolean;
  selected: boolean;
};

/** `path` is null while the channel is not on the drive. */
export type ChannelChoice = { id: string; title: string; path: string | null };

export const api = {
  status: () => invoke<Status>('status'),
  transfers: () => invoke<Transfer[]>('transfers'),
  setApiKey: (id: string, hash: string) => invoke<void>('set_api_key', { id, hash }),
  changeApiKey: () => invoke<void>('change_api_key'),
  requestCode: (phone: string) => invoke<void>('request_code', { phone }),
  submitCode: (code: string) => invoke<void>('submit_code', { code }),
  submitPassword: (password: string) => invoke<void>('submit_password', { password }),
  restartSignIn: () => invoke<void>('restart_sign_in'),
  retry: () => invoke<void>('retry'),
  signOut: (force: boolean) => invoke<void>('sign_out', { force }),
  mount: (letter: string | null) => invoke<void>('mount', { letter }),
  unmount: () => invoke<void>('unmount'),
  openDrive: () => invoke<void>('open_drive'),
  installWinfsp: () => invoke<void>('install_winfsp'),
  syncNow: () => invoke<void>('sync_now'),
  updateSettings: (settings: Settings) => invoke<void>('update_settings', { settings }),
  clearPreviews: () => invoke<void>('clear_previews'),
  enableEncryption: (password: string) => invoke<void>('enable_encryption', { password }),
  unlock: (password: string) => invoke<void>('unlock', { password }),
  changePassword: (old: string, next: string) =>
    invoke<void>('change_password', { old, new: next }),
  setEncrypting: (on: boolean) => invoke<void>('set_encrypting', { on }),
  // Without `fetch`, both lists answer at once with what is already known.
  chats: (fetch: boolean) => invoke<ChatChoice[]>('chats', { fetch }),
  setImports: (ids: string[]) => invoke<void>('set_imports', { ids }),
  channels: (fetch: boolean) => invoke<ChannelChoice[]>('channels', { fetch }),
  chooseChannels: (show: string[], hide: string[]) =>
    invoke<void>('choose_channels', { show, hide }),
  autostart: () => invoke<boolean>('autostart'),
  setAutostart: (on: boolean) => invoke<void>('set_autostart', { on }),
  openPage: (page: 'apiKey' | 'winfsp' | 'rclone') => invoke<void>('open_page', { page }),
  openLog: () => invoke<void>('open_log'),
  logSize: () => invoke<number>('log_size'),
  clearLog: () => invoke<void>('clear_log'),
  erase: (force: boolean) => invoke<void>('erase', { force }),
};

/** The window itself. Closing it only hides it: see `on_window_event` in src-tauri/src/main.rs. */
export const appWindow = {
  isMaximized: () => getCurrentWindow().isMaximized(),
  minimize: () => void getCurrentWindow().minimize(),
  toggleMaximize: () => void getCurrentWindow().toggleMaximize(),
  close: () => void getCurrentWindow().close(),
};

/** Calls `apply` with the current value, then again whenever `event` fires. */
export function follow<T>(event: string, load: () => Promise<T>, apply: (value: T) => void) {
  let stopped = false;
  let fresh = false;
  const unlisten = listen<T>(event, ({ payload }) => {
    fresh = true;
    if (!stopped) apply(payload);
  });
  // Listen first, so nothing that happens while loading is missed.
  void unlisten.then(load).then((value) => {
    if (!stopped && !fresh) apply(value);
  });
  return () => {
    stopped = true;
    void unlisten.then((stop) => stop());
  };
}

export function messageOf(error: unknown): string {
  if (typeof error === 'object' && error && 'message' in error) return String(error.message);
  return String(error);
}
