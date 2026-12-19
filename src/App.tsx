import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { api, follow, type Status, type Transfer } from './api';
import { Bay } from './Bay';
import { ChannelsTab, ImportTab } from './chats';
import { ClearData } from './ClearData';
import { SignIn } from './SignIn';
import { ActivityTab, EncryptionTab, SettingsTab } from './tabs';

const TABS = [
  { id: 'activity', label: 'Activity' },
  { id: 'channels', label: 'Channels' },
  { id: 'import', label: 'Import' },
  { id: 'encryption', label: 'Encryption' },
  { id: 'settings', label: 'Settings' },
] as const;

type TabId = (typeof TABS)[number]['id'];

export function App() {
  const [status, setStatus] = useState<Status | null>(null);
  const [transfers, setTransfers] = useState<Transfer[]>([]);
  const [tab, setTab] = useState<TabId>('activity');
  const bar = useRef<HTMLDivElement>(null);

  useEffect(() => follow('status', api.status, setStatus), []);
  useEffect(() => follow('transfers', api.transfers, setTransfers), []);

  if (!status) return null;
  if (status.phase.name !== 'ready') {
    // The way out when signing in does not work. With no API key yet there is nothing to clear.
    const canClear = ['signedOut', 'connecting', 'offline'].includes(status.phase.name);
    return (
      <main className="sign-in">
        <SignIn key={status.phase.name} phase={status.phase} />
        {canClear && <ClearData uploading={false} quiet />}
      </main>
    );
  }

  const uploading = transfers.some((t) => t.direction === 'upload');
  const onKeyDown = (event: KeyboardEvent) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
    if (!step) return;
    const now = TABS.findIndex((t) => t.id === tab);
    const next = (now + step + TABS.length) % TABS.length;
    setTab(TABS[next]!.id);
    bar.current?.querySelectorAll<HTMLElement>('[role=tab]')[next]?.focus();
  };

  return (
    <div className="app">
      <Bay status={status} uploading={uploading} />
      <div className="tabs" role="tablist" aria-label="T2Drive" ref={bar} onKeyDown={onKeyDown}>
        {TABS.map(({ id, label }) => (
          <button
            key={id}
            id={`tab-${id}`}
            role="tab"
            aria-selected={tab === id}
            aria-controls="panel"
            tabIndex={tab === id ? 0 : -1}
            onClick={() => setTab(id)}
          >
            {label}
            {id === 'encryption' && status.encryption === 'locked' && (
              <span className="badge">Locked</span>
            )}
          </button>
        ))}
      </div>
      <main id="panel" role="tabpanel" aria-labelledby={`tab-${tab}`} key={tab} className="panel">
        {tab === 'activity' && <ActivityTab status={status} transfers={transfers} />}
        {tab === 'channels' && <ChannelsTab status={status} uploading={uploading} />}
        {tab === 'import' && <ImportTab status={status} />}
        {tab === 'encryption' && <EncryptionTab status={status} />}
        {tab === 'settings' && <SettingsTab status={status} uploading={uploading} />}
      </main>
    </div>
  );
}
