import { SidebarProvider } from '@anantui/react';
import { useEffect, useState } from 'react';
import { flushSync } from 'react-dom';
import { api, follow, type Status, type Transfer } from './api';
import { ChannelsPage, ImportPage, useChannels, useChats } from './chats';
import { ClearData } from './ClearData';
import { DrivePage } from './Drive';
import { EncryptionPage } from './Encryption';
import { Nav, type PageId } from './Nav';
import { SettingsPage, useComputer } from './Settings';
import { SignIn } from './SignIn';
import { useSync } from './sync';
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

  return <Pages status={status} transfers={transfers} />;
}

/**
 * Fades from one page to the next. The browser keeps a picture of the old page until the new one
 * is drawn, so there is never an empty moment in between. The sidebar is not part of it.
 */
function turnPage(change: () => void) {
  const swap = () => {
    flushSync(change);
    // A page opens complete. Only what changes on it afterwards has motion of its own.
    for (const motion of document.querySelector('main')?.getAnimations({ subtree: true }) ?? []) {
      if (Number.isFinite(Number(motion.effect?.getComputedTiming().endTime))) motion.finish();
    }
  };
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return swap();
  // Opening a third page before the fade is over cuts it short, which is not a problem.
  document.startViewTransition(swap).ready.catch(() => {});
}

/** The sidebar and the open page. What the pages list is kept here, so it is there when they open. */
function Pages({ status, transfers }: { status: Status; transfers: Transfer[] }) {
  const [page, setPage] = useState<PageId>('drive');
  const channels = useChannels();
  const chats = useChats();
  const computer = useComputer();
  const sync = useSync(status);
  const uploading = transfers.some((t) => t.direction === 'upload');
  const open = (next: PageId) => {
    if (next !== page) turnPage(() => setPage(next));
  };

  return (
    <SidebarProvider className="animate-appear">
      <Nav page={page} onPage={open} status={status} activity={sync.activity} transfers={transfers} />
      <main className="flex min-w-0 flex-1 flex-col">
        <DragStrip />
        {/* Its own background, so what both pages have in common does not dim halfway. */}
        <div className="flex min-h-0 flex-1 flex-col bg-background [view-transition-name:page]">
          {page === 'drive' && <DrivePage status={status} sync={sync} transfers={transfers} />}
          {page === 'channels' && (
            <ChannelsPage status={status} choices={channels} uploading={uploading} />
          )}
          {page === 'import' && <ImportPage status={status} choices={chats} />}
          {page === 'encryption' && <EncryptionPage status={status} />}
          {page === 'settings' && (
            <SettingsPage status={status} computer={computer} uploading={uploading} />
          )}
        </div>
      </main>
    </SidebarProvider>
  );
}
