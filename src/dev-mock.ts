// A pretend engine for working on the interface in a browser. Never part of a release build.
// Pick a screen in the address, for example: ?phase=signedOut or ?page=settings&encryption=on
import { emit } from '@tauri-apps/api/event';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import type { ChannelChoice, ChatChoice, Phase, Settings, Status, Transfer } from './api';

export function installMock() {
  const query = new URLSearchParams(location.search);
  const size = 33;
  const modules = Array.from({ length: size * size }, (_, i) => ((i * 7919) % 13 < 6 ? '1' : '0')).join('');
  const phases: Record<string, Phase> = {
    needsApiKey: { name: 'needsApiKey' },
    signedOut: { name: 'signedOut', qr: { size, modules } },
    needsCode: { name: 'needsCode', phone: '+855 12 345 678' },
    needsPassword: { name: 'needsPassword' },
    connecting: { name: 'connecting' },
    offline: { name: 'offline', message: 'Telegram could not be reached: no answer' },
  };
  const status: Status = {
    phase: phases[query.get('phase') ?? ''] ?? { name: 'ready' },
    user: { name: 'Sample Person', username: 'sample' },
    drive: {
      off: { state: 'unmounted' as const, letter: null, error: null },
      mounting: { state: 'mounting' as const, letter: null, error: null },
      failed: { state: 'unmounted' as const, letter: null, error: 'Windows is already using T: for another drive.' },
    }[query.get('drive') ?? ''] ?? { state: 'mounted', letter: query.get('letter') ?? 'T', error: null },
    sync: { activity: null, lastAt: Date.now(), error: null },
    unsaved: false,
    encryption: (query.get('encryption') as Status['encryption']) ?? 'none',
    stats: { files: 1284, folders: 96, bytes: 187_432_000_000 },
    settings: {
      letter: 'T',
      autoMount: true,
      diskCache: false,
      diskCacheGb: 10,
      previewCacheMb: 512,
      folderChannels: true,
      importEveryMinutes: 30,
    },
    winfsp: query.get('winfsp') !== 'no',
    freeLetters: ['E', 'F', 'T', 'X'],
    previewBytes: 48_000_000,
  };
  const transfers: Transfer[] =
    query.get('transfers') === 'none'
      ? []
      : [
          { id: 1, name: 'Family trip to Kampot 2026.mp4', direction: 'upload', done: 734e6, total: 1.9e9 },
          { id: 2, name: 'Scans.zip', direction: 'upload', done: 12e6, total: 96e6 },
          { id: 3, name: 'Thesis final.pdf', direction: 'download', done: 9e6, total: 14e6 },
        ];
  const chats: ChatChoice[] = [
    { id: 'me', title: 'Saved Messages', kind: 'saved', mine: true, selected: true },
    { id: 'c2', title: 'Design references', kind: 'channel', mine: false, selected: false },
    { id: 'g3', title: 'Family', kind: 'group', mine: false, selected: false },
  ];
  const channels: ChannelChoice[] = [
    ['Accounting', '/Work/Clients/Accounting'],
    ['Backups', '/Backups'],
    ['Camera', null],
    ['Design projects', '/Work/Design projects'],
    ['Lessons', null],
    ['Linux server documents and notes', '/Linux server documents and notes'],
    ['Old projects', null],
    ['Presets', '/Presets'],
    ['React documents', null],
    ['Software', '/Software'],
  ].map(([title, path], i) => ({ id: `c${i + 10}`, title: title!, path: path ?? null }));
  // ?many makes every list long enough for pages.
  if (query.has('many')) {
    for (let i = channels.length; i < 33; i += 1) {
      channels.push({ id: `m${i}`, title: `Archive ${i}`, path: i === 32 ? `/Archive ${i}` : null });
    }
    for (let i = chats.length; i < 1012; i += 1) {
      chats.push({ id: `m${i}`, title: `Chat ${i}`, kind: i % 3 ? 'group' : 'channel', mine: false, selected: false });
    }
    const moving = query.get('transfers') === 'none' ? 0 : 23;
    for (let i = transfers.length; i < moving; i += 1) {
      transfers.push({ id: i + 1, name: `Photo ${i}.jpg`, direction: 'upload', done: i * 1e5, total: 4e6 });
    }
  }
  let logBytes = 184_000;
  let maximized = false;
  let found = false;
  const changed = () => void emit('status', structuredClone(status));

  // The engine answers first, then works. ?sync=fail has no connection.
  const sync = async () => {
    const steps = ['Checking folders', ...['Family', 'Design references', 'Saved Messages'].map((c) => `Importing from ${c}`)];
    await new Promise((r) => setTimeout(r, 250));
    if (query.get('sync') === 'fail') {
      status.sync = { ...status.sync, activity: null, error: 'Could not reach Telegram.' };
      return changed();
    }
    for (const activity of steps) {
      status.sync = { ...status.sync, activity };
      changed();
      await new Promise((r) => setTimeout(r, 160));
    }
    status.sync = { activity: null, lastAt: Date.now(), error: null };
    changed();
  };

  mockWindows('main');
  const page = query.get('page');
  if (page) setTimeout(() => document.getElementById(`page-${page}`)?.click(), 300);
  mockIPC(
    (command, args) => {
      switch (command) {
        case 'plugin:window|is_maximized':
          return maximized;
        case 'plugin:window|toggle_maximize':
          maximized = !maximized;
          window.dispatchEvent(new Event('resize'));
          return undefined;
        case 'status':
          return structuredClone(status);
        case 'sync_now':
          void sync();
          return undefined;
        case 'transfers':
          return transfers;
        case 'chats':
          return structuredClone(chats);
        case 'channels': {
          // ?slow keeps looking forever, the way Telegram can seem to.
          if (!(args as { fetch: boolean }).fetch) return structuredClone(found ? channels : channels.slice(0, 6));
          if (query.has('slow')) return new Promise(() => {});
          found = true;
          return structuredClone(channels);
        }
        case 'choose_channels': {
          const { show, hide } = args as { show: string[]; hide: string[] };
          for (const c of channels) {
            if (show.includes(c.id)) c.path = `/${c.title}`;
            if (hide.includes(c.id)) c.path = null;
          }
          return undefined;
        }
        case 'set_imports': {
          const { ids } = args as { ids: string[] };
          for (const c of chats) c.selected = ids.includes(c.id);
          return undefined;
        }
        case 'autostart':
          return false;
        case 'log_size':
          return logBytes;
        case 'clear_log':
          logBytes = 0;
          return undefined;
        case 'erase':
          if (query.has('unsaved') && !(args as { force: boolean }).force) {
            throw { code: 'invalid', message: '2 files are still waiting to be uploaded.' };
          }
          status.phase = { name: 'needsApiKey' };
          return changed();
        case 'mount':
          status.drive = { state: 'mounted', letter: status.settings.letter, error: null };
          return changed();
        case 'unmount':
          status.drive = { state: 'unmounted', letter: null, error: null };
          return changed();
        case 'update_settings':
          status.settings = (args as { settings: Settings }).settings;
          return changed();
        case 'unlock':
          throw { code: 'wrongPassword', message: 'That encryption password is not correct.' };
        case 'enable_encryption':
          status.encryption = 'on';
          return changed();
        default:
          return undefined;
      }
    },
    { shouldMockEvents: true },
  );
}
