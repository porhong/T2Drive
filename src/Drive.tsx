import {
  Button,
  Card,
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  Progress,
  RevealSwap,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@anantui/react';
import { ArrowDown, ArrowDownUp, ArrowUp, RefreshCw } from 'lucide-react';
import { useState } from 'react';
import { api, type Status, type Transfer } from './api';
import { Halftone } from './Halftone';
import { Pager, usePages } from './Pager';
import type { useSync } from './sync';
import { Changing, count, ErrorText, formatBytes, Hint, Row, Section, useAction, Working } from './ui';

/** The drive itself: its letter fills with color when Windows has it. */
function Hero({ status, transfers }: { status: Status; transfers: Transfer[] }) {
  const { drive, settings, stats, winfsp, freeLetters } = status;
  const { busy, error, run } = useAction();
  const letter = drive.letter ?? settings.letter;
  const mounted = drive.state === 'mounted';
  const mounting = !mounted && winfsp && (drive.state === 'mounting' || busy);
  const uploading = transfers.some((t) => t.direction === 'upload');
  const letters = [...new Set([settings.letter, ...freeLetters])]
    .sort()
    .map((value) => ({ value, label: `${value}:` }));

  const title = mounted
    ? `Drive ${letter}: is ready`
    : mounting
      ? `Mounting drive ${letter}:`
      : `Drive ${letter}: is not mounted`;

  return (
    <header className="@container relative isolate overflow-hidden border-b">
      <Halftone
        letter={letter}
        state={mounting ? 'mounting' : drive.state}
        moving={uploading ? 'upload' : transfers.length > 0 ? 'download' : null}
        className="absolute top-1/2 right-[max(0px,calc(50%-24rem))] -z-10 hidden h-auto w-64 -translate-y-1/2 mask-t-from-80% mask-l-from-60% mask-l-to-100% @md:block @xl:w-92 @3xl:mask-r-from-92%"
      />
      <div className="mx-auto grid min-h-62 max-w-3xl content-center px-8 pt-4 pb-9">
        <div className="grid gap-5 @md:max-w-76">
          <div className="grid gap-1.5">
            <h1
              aria-live="polite"
              className="text-[1.75rem]/8.5 font-semibold tracking-[-0.025em] text-balance text-heading"
            >
              <Changing>{title}</Changing>
            </h1>
            <p className="text-sm/5.5 text-muted-foreground tabular-nums">
              {stats.files > 0
                ? `${formatBytes(stats.bytes)} in ${count(stats.files, 'file')}`
                : 'Copy a file to the drive to upload it.'}
            </p>
          </div>
          {!winfsp ? (
            <>
              <p className="text-sm/5.5 text-pretty">
                Windows needs WinFsp, a free driver, to show T2Drive as a drive. It is included with
                this app, and Windows will ask for permission to install it.
              </p>
              <Button className="justify-self-start" disabled={busy} onClick={() => run(api.installWinfsp)}>
                <Working on={busy} />
                {busy ? 'Installing WinFsp' : 'Install WinFsp'}
              </Button>
            </>
          ) : mounted ? (
            <div key="mounted" className="grid animate-appear gap-2.5">
              <div className="flex flex-wrap gap-2">
                <Button onClick={() => run(api.openDrive)}>Open drive</Button>
                <Button variant="secondary" disabled={busy} onClick={() => run(api.unmount)}>
                  Unmount
                </Button>
              </div>
              {uploading && <Hint className="animate-appear">Wait for uploads before unmounting.</Hint>}
            </div>
          ) : (
            <div key="unmounted" className="flex animate-appear flex-wrap items-center gap-2">
              <Button disabled={mounting} onClick={() => run(() => api.mount(null))}>
                <Working on={mounting} />
                Mount drive
              </Button>
              <span className="pl-1 text-sm text-muted-foreground">as</span>
              <Select
                items={letters}
                value={settings.letter}
                disabled={mounting}
                onValueChange={(next) => {
                  if (next !== null) void run(() => api.updateSettings({ ...settings, letter: next }));
                }}
              >
                <SelectTrigger aria-label="Drive letter" className="h-9 w-auto px-3">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {letters.map((item) => (
                    <SelectItem key={item.value} value={item.value}>
                      {item.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          )}
          <ErrorText>{error ?? (winfsp ? drive.error : null)}</ErrorText>
        </div>
      </div>
    </header>
  );
}

function TransferItem({ transfer }: { transfer: Transfer }) {
  const { name, direction, done, total } = transfer;
  const uploading = direction === 'upload';
  const Arrow = uploading ? ArrowUp : ArrowDown;
  const label = uploading ? 'Uploading' : 'Downloading';
  return (
    <li className="grid animate-appear grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2 px-5 py-3.5 text-sm">
      <Arrow aria-hidden="true" className="size-4 text-info" />
      <span className="truncate font-medium" title={name}>
        {name}
      </span>
      <span className="text-[0.8125rem] text-muted-foreground tabular-nums">
        {total ? `${formatBytes(Math.min(done, total))} of ${formatBytes(total)}` : formatBytes(done)}
      </span>
      <Progress
        aria-label={`${label} ${name}`}
        max={total || 100}
        value={total ? Math.min(done, total) : null}
        className="col-span-2 col-start-2 **:data-[slot=progress-track]:h-1"
        indicatorClassName="bg-info data-[indeterminate]:w-1/3 data-[indeterminate]:animate-pulse"
      />
    </li>
  );
}

/** Always the same size, so nothing beside it moves. The arrows finish their turn when it is done. */
function SyncButton({ working, onClick }: { working: boolean; onClick: () => void }) {
  const [turning, setTurning] = useState(working);
  if (working && !turning) setTurning(true);
  return (
    <Button variant="secondary" disabled={working} onClick={onClick}>
      <RefreshCw
        aria-hidden="true"
        className={turning ? 'animate-spin' : ''}
        onAnimationIteration={() => setTurning(working)}
      />
      Sync now
    </Button>
  );
}

type DrivePageProps = { status: Status; sync: ReturnType<typeof useSync>; transfers: Transfer[] };

export function DrivePage({ status, sync, transfers }: DrivePageProps) {
  const { unsaved } = status;
  const { lastAt } = status.sync;
  const uploads = transfers.filter((t) => t.direction === 'upload');
  const downloads = transfers.filter((t) => t.direction === 'download');
  const { top, rows, turn, pager } = usePages([...uploads, ...downloads]);
  const state =
    sync.activity ??
    (unsaved
      ? 'Your latest changes will be saved to Telegram in a moment.'
      : lastAt
        ? `Up to date at ${new Date(lastAt).toLocaleTimeString([], { timeStyle: 'short' })}`
        : 'Not checked yet');
  const moving = [
    uploads.length > 0 && `uploading ${count(uploads.length, 'file')}`,
    downloads.length > 0 && `downloading ${count(downloads.length, 'file')}`,
  ]
    .filter(Boolean)
    .join(', ');

  return (
    <div className="min-h-0 flex-1 overflow-y-auto [scrollbar-gutter:stable]">
      <Hero status={status} transfers={transfers} />
      <div className="mx-auto grid max-w-3xl gap-6 px-8 pt-7 pb-10">
        <Section title={moving ? moving[0]!.toUpperCase() + moving.slice(1) : 'Transfers'}>
          {/* Eases to its new height as files come and go. */}
          <RevealSwap swapKey={transfers.length === 0 ? 'empty' : 'list'}>
            {transfers.length === 0 ? (
              <Empty className="p-8! md:p-8!">
                <EmptyHeader className="gap-1">
                  <EmptyMedia variant="icon" className="text-muted-foreground">
                    <ArrowDownUp aria-hidden="true" className="size-5" />
                  </EmptyMedia>
                  <EmptyTitle className="text-sm">Nothing is moving</EmptyTitle>
                  <EmptyDescription className="text-[0.8125rem]">
                    Files you copy to or from the drive appear here.
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            ) : (
              <div ref={top}>
                <ul key={turn.key} className={`divide-y dark:divide-white/8 ${turn.motion}`}>
                  {rows.map((t) => (
                    <TransferItem key={t.id} transfer={t} />
                  ))}
                </ul>
              </div>
            )}
          </RevealSwap>
          <Pager label="transfers" {...pager} />
        </Section>
        <Card className="gap-0 py-0">
          <Row
            label={<Changing>{state}</Changing>}
            hint="Syncing picks up files added from your phone and changes made on your other computers."
          >
            <SyncButton working={sync.working} onClick={() => void sync.start()} />
          </Row>
        </Card>
        <ErrorText>{sync.error}</ErrorText>
      </div>
    </div>
  );
}
