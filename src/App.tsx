import { Badge, Tabs, TabsContent, TabsList, TabsTrigger } from '@anantui/react';
import { useEffect, useState } from 'react';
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

  return (
    <div className="app">
      <Bay status={status} uploading={uploading} />
      <Tabs
        value={tab}
        onValueChange={(next) => setTab(next as TabId)}
        className="min-h-0 flex-1 gap-0"
      >
        <div className="px-8 pb-3">
          <TabsList activateOnFocus aria-label="T2Drive">
            {TABS.map(({ id, label }) => (
              <TabsTrigger key={id} id={`tab-${id}`} value={id}>
                {label}
                {id === 'encryption' && status.encryption === 'locked' && (
                  <Badge variant="destructive" className="px-1.5! py-0!">
                    Locked
                  </Badge>
                )}
              </TabsTrigger>
            ))}
          </TabsList>
        </div>
        <TabsContent
          key={tab}
          id="panel"
          value={tab}
          render={<main />}
          className="panel rounded-none"
        >
          {tab === 'activity' && <ActivityTab status={status} transfers={transfers} />}
          {tab === 'channels' && <ChannelsTab status={status} uploading={uploading} />}
          {tab === 'import' && <ImportTab status={status} />}
          {tab === 'encryption' && <EncryptionTab status={status} />}
          {tab === 'settings' && <SettingsTab status={status} uploading={uploading} />}
        </TabsContent>
      </Tabs>
    </div>
  );
}
