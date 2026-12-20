import { SidebarProvider } from '@anantui/react';
import { useEffect, useState } from 'react';
import { api, follow, type Status, type Transfer } from './api';
import { ChannelsPage, ImportPage } from './chats';
import { ClearData } from './ClearData';
import { DrivePage } from './Drive';
import { EncryptionPage } from './Encryption';
import { Nav, type PageId } from './Nav';
import { SettingsPage } from './Settings';
import { SignIn } from './SignIn';
import { DragStrip, WindowControls } from './TitleBar';

export function App() {
  return (
    <>
      <Screen />
      <WindowControls />
    </>
  );
}

function Screen() {
  const [status, setStatus] = useState<Status | null>(null);
  const [transfers, setTransfers] = useState<Transfer[]>([]);
  const [page, setPage] = useState<PageId>('drive');

  useEffect(() => follow('status', api.status, setStatus), []);
  useEffect(() => follow('transfers', api.transfers, setTransfers), []);

  if (!status) return null;
  if (status.phase.name !== 'ready') {
    // The way out when signing in does not work. With no API key yet there is nothing to clear.
    const canClear = ['signedOut', 'connecting', 'offline'].includes(status.phase.name);
    return (
      <SignIn key={status.phase.name} phase={status.phase} letter={status.settings.letter}>
        {canClear && <ClearData uploading={false} quiet />}
      </SignIn>
    );
  }

  const uploading = transfers.some((t) => t.direction === 'upload');

  return (
    <SidebarProvider>
      <Nav page={page} onPage={setPage} status={status} transfers={transfers} />
      <main key={page} className="flex min-w-0 flex-1 flex-col">
        <DragStrip />
        {page === 'drive' && <DrivePage status={status} transfers={transfers} />}
        {page === 'channels' && <ChannelsPage status={status} uploading={uploading} />}
        {page === 'import' && <ImportPage status={status} />}
        {page === 'encryption' && <EncryptionPage status={status} />}
        {page === 'settings' && <SettingsPage status={status} uploading={uploading} />}
      </main>
    </SidebarProvider>
  );
}
