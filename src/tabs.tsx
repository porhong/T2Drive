import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Button,
  Progress,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Spinner,
} from '@anantui/react';
import { useEffect, useState } from 'react';
import { api, type Settings, type Status, type Transfer } from './api';
import { ClearData } from './ClearData';
import { count, ErrorText, Field, Form, formatBytes, Row, Section, Switch, useAction } from './ui';

// ---- Activity ----

function TransferItem({ transfer }: { transfer: Transfer }) {
  const { name, direction, done, total } = transfer;
  const verb = direction === 'upload' ? 'Uploading' : 'Downloading';
  return (
    <li className="transfer">
      <span className="transfer-name" title={name}>
        {name}
      </span>
      <span className="transfer-size">
        {total ? `${formatBytes(Math.min(done, total))} of ${formatBytes(total)}` : formatBytes(done)}
      </span>
      <Progress
        aria-label={`${verb} ${name}`}
        max={total || 100}
        value={total ? Math.min(done, total) : null}
        className="col-span-full"
        indicatorClassName="data-[indeterminate]:w-1/3 data-[indeterminate]:animate-pulse"
      />
    </li>
  );
}

export function ActivityTab({ status, transfers }: { status: Status; transfers: Transfer[] }) {
  const { sync, unsaved } = status;
  const { busy, error, run } = useAction();
  const uploads = transfers.filter((t) => t.direction === 'upload');
  const downloads = transfers.filter((t) => t.direction === 'download');
  const state =
    sync.activity ??
    (unsaved
      ? 'Your latest changes will be saved to Telegram in a moment.'
      : sync.lastAt
        ? `Up to date at ${new Date(sync.lastAt).toLocaleTimeString([], { timeStyle: 'short' })}.`
        : 'Not checked yet.');
  return (
    <>
      <Section title="Transfers">
        {transfers.length === 0 && <p className="hint">Files you copy to or from the drive appear here.</p>}
        {uploads.length > 0 && (
          <>
            <h3>{`Uploading ${count(uploads.length, 'file')}`}</h3>
            <ul className="list">
              {uploads.map((t) => (
                <TransferItem key={t.id} transfer={t} />
              ))}
            </ul>
          </>
        )}
        {downloads.length > 0 && (
          <>
            <h3>{`Downloading ${count(downloads.length, 'file')}`}</h3>
            <ul className="list">
              {downloads.map((t) => (
                <TransferItem key={t.id} transfer={t} />
              ))}
            </ul>
          </>
        )}
      </Section>
      <Section title="Sync">
        <Row
          label={state}
          hint="Picks up files added from your phone and changes made on your other computers."
        >
          <Button variant="outline" disabled={busy || !!sync.activity} onClick={() => run(api.syncNow)}>
            {(busy || !!sync.activity) && <Spinner aria-hidden="true" className="size-4 text-current" />}
            Sync now
          </Button>
        </Row>
        <ErrorText>{error ?? sync.error}</ErrorText>
      </Section>
    </>
  );
}

// ---- Encryption ----

function matching(password: string | undefined, repeat: string | undefined): string {
  if (!password || password !== repeat) throw new Error('The two passwords are not the same.');
  return password;
}

export function EncryptionTab({ status }: { status: Status }) {
  const { encryption } = status;
  const [changing, setChanging] = useState(false);
  const { busy, error, run } = useAction();

  if (encryption === 'none') {
    return (
      <Section title="Encrypt your files">
        <p>
          With a password set, the contents of new files are encrypted on this computer before they
          are uploaded. Telegram, or anyone who gets into your account, cannot read them.
        </p>
        <ul className="facts">
          <li>File and folder names are not encrypted.</li>
          <li>Files that are already uploaded stay as they are.</li>
          <li>Encrypted files can only be opened through T2Drive.</li>
          <li>
            <strong>If you forget the password, encrypted files cannot be recovered.</strong>
          </li>
        </ul>
        <Form
          action="Turn on encryption"
          busyLabel="Turning on encryption"
          submit={async (v) => api.enableEncryption(matching(v.password, v.repeat))}
        >
          <Field label="Password" name="password" type="password" autoComplete="new-password" minLength={8} hint="At least 8 characters. A few random words work well." />
          <Field label="Repeat password" name="repeat" type="password" autoComplete="new-password" />
        </Form>
      </Section>
    );
  }

  if (encryption === 'locked') {
    return (
      <Section title="Unlock your encrypted files">
        <p>
          This drive is encrypted, and this computer does not have the key yet. Enter the password you
          chose when you turned encryption on. You only need to do this once here.
        </p>
        <Form action="Unlock" busyLabel="Unlocking" submit={(v) => api.unlock(v.password ?? '')}>
          <Field label="Encryption password" name="password" type="password" autoComplete="off" />
        </Form>
      </Section>
    );
  }

  return (
    <Section title="Encryption">
      <Switch
        label="Encrypt new files"
        hint="Applies to all your computers. Files already on the drive stay as they are."
        checked={encryption === 'on'}
        disabled={busy}
        onChange={(on) => run(() => api.setEncrypting(on))}
      />
      <ErrorText>{error}</ErrorText>
      {changing ? (
        <Form
          action="Change password"
          busyLabel="Changing password"
          done={() => setChanging(false)}
          submit={async (v) => api.changePassword(v.old ?? '', matching(v.password, v.repeat))}
          secondary={
            <Button variant="ghost" onClick={() => setChanging(false)}>
              Cancel
            </Button>
          }
        >
          <Field label="Current password" name="old" type="password" autoComplete="off" autoFocus />
          <Field label="New password" name="password" type="password" autoComplete="new-password" minLength={8} hint="At least 8 characters." />
          <Field label="Repeat new password" name="repeat" type="password" autoComplete="new-password" />
        </Form>
      ) : (
        <Row label="Password" hint="Computers that are already unlocked stay unlocked.">
          <Button variant="outline" onClick={() => setChanging(true)}>
            Change password
          </Button>
        </Row>
      )}
    </Section>
  );
}

// ---- Settings ----

const CACHE_SIZES = [5, 10, 20, 50, 100];
const PREVIEW_SIZES = [0, 256, 512, 1024, 2048];
const INTERVALS = [15, 30, 60, 360, 1440];

/** The fixed choices, plus the current value if it is not one of them. */
function withCurrent(options: number[], current: number | null): number[] {
  return current === null || options.includes(current) ? options : [...options, current].sort((a, b) => a - b);
}

function interval(minutes: number): string {
  return minutes < 60 ? `Every ${minutes} minutes` : minutes === 60 ? 'Every hour' : `Every ${minutes / 60} hours`;
}

export function SettingsTab({ status, uploading }: { status: Status; uploading: boolean }) {
  const { settings, user, previewBytes } = status;
  const { busy, error, run } = useAction();
  const signOut = useAction();
  const [leaving, setLeaving] = useState(false);
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const [logBytes, setLogBytes] = useState<number | null>(null);
  const save = (change: Partial<Settings>) => void run(() => api.updateSettings({ ...settings, ...change }));

  useEffect(() => {
    void run(async () => {
      setAutostart(await api.autostart());
      setLogBytes(await api.logSize());
    });
  }, [run]);

  const cacheItems = withCurrent(CACHE_SIZES, settings.diskCacheGb).map((gb) => ({
    value: gb,
    label: `${gb} GB`,
  }));
  const previewItems = withCurrent(PREVIEW_SIZES, settings.previewCacheMb).map((mb) => ({
    value: mb,
    label: mb === 0 ? 'Off' : `Up to ${formatBytes(mb * 1024 * 1024)}`,
  }));
  const importItems = [
    ...withCurrent(INTERVALS, settings.importEveryMinutes).map((m) => ({
      value: m,
      label: interval(m),
    })),
    { value: 0, label: 'Only when I sync' },
  ];

  return (
    <>
      <ErrorText>{error}</ErrorText>
      <Section title="Starting up">
        <Switch
          label="Start T2Drive when I sign in to Windows"
          checked={autostart ?? false}
          disabled={busy || autostart === null}
          onChange={(on) =>
            run(async () => {
              await api.setAutostart(on);
              setAutostart(on);
            })
          }
        />
        <Switch
          label="Mount the drive when T2Drive starts"
          checked={settings.autoMount}
          disabled={busy}
          onChange={(autoMount) => save({ autoMount })}
        />
      </Section>
      <Section title="Copying files">
        <Switch
          label="Use this computer's disk while uploading"
          hint={
            settings.diskCache
              ? 'Copies finish quickly and upload in the background. Programs can edit files directly on the drive. Keep T2Drive running until uploads are done.'
              : 'Files go straight to Telegram without using your disk. Turn this on if a program cannot save directly to the drive.'
          }
          checked={settings.diskCache}
          disabled={busy || uploading}
          onChange={(diskCache) => save({ diskCache })}
        />
        {settings.diskCache && (
          <Row label="Disk space to use at most">
            <Select
              items={cacheItems}
              value={settings.diskCacheGb}
              disabled={busy || uploading}
              onValueChange={(gb) => {
                if (gb !== null) save({ diskCacheGb: gb });
              }}
            >
              <SelectTrigger aria-label="Disk space to use at most" className="h-9 w-auto">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {cacheItems.map((item) => (
                  <SelectItem key={item.value} value={item.value}>
                    {item.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Row>
        )}
        {uploading && <p className="hint">You can change this when the current uploads are done.</p>}
        <Row
          label="Keep previews on disk"
          hint={`Makes icons and thumbnails appear faster. Using ${formatBytes(previewBytes)} now.`}
        >
          <Select
            items={previewItems}
            value={settings.previewCacheMb}
            disabled={busy}
            onValueChange={(mb) => {
              if (mb !== null) save({ previewCacheMb: mb });
            }}
          >
            <SelectTrigger aria-label="Keep previews on disk" className="h-9 w-auto">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {previewItems.map((item) => (
                <SelectItem key={item.value} value={item.value}>
                  {item.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Button variant="outline" disabled={busy || previewBytes === 0} onClick={() => run(api.clearPreviews)}>
            Clear
          </Button>
        </Row>
      </Section>
      <Section title="Telegram">
        <Switch
          label="Give each new main folder its own channel"
          hint="Files you post in that channel from your phone appear in the folder."
          checked={settings.folderChannels}
          disabled={busy}
          onChange={(folderChannels) => save({ folderChannels })}
        />
        <Row label="Check imported chats for new files">
          <Select
            items={importItems}
            value={settings.importEveryMinutes ?? 0}
            disabled={busy}
            onValueChange={(m) => {
              if (m !== null) save({ importEveryMinutes: m || null });
            }}
          >
            <SelectTrigger aria-label="Check imported chats for new files" className="h-9 w-auto">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {importItems.map((item) => (
                <SelectItem key={item.value} value={item.value}>
                  {item.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </Row>
      </Section>
      <Section title="Account">
        <Row
          label={user?.name || 'Signed in'}
          hint={user?.username ? `@${user.username}` : undefined}
        >
          <Button variant="outline" onClick={() => setLeaving(true)}>
            Sign out
          </Button>
        </Row>
        <AlertDialog
          open={leaving}
          onOpenChange={(open) => {
            if (!signOut.busy) setLeaving(open);
          }}
        >
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>Sign out?</AlertDialogTitle>
              <AlertDialogDescription>
                Signing out unmounts the drive and removes your sign-in, file list and cache from
                this computer. Your files stay in Telegram. If you use encryption, you will need its
                password the next time you sign in.
              </AlertDialogDescription>
            </AlertDialogHeader>
            <ErrorText>{signOut.error}</ErrorText>
            {signOut.error && (
              <p className="text-sm">
                Your latest changes are not saved to Telegram. Signing out now loses them.
              </p>
            )}
            {uploading && <p className="hint">Wait for uploads to finish first.</p>}
            <AlertDialogFooter>
              <AlertDialogCancel disabled={signOut.busy} autoFocus>
                Stay signed in
              </AlertDialogCancel>
              <Button
                variant="destructive"
                disabled={signOut.busy || uploading}
                onClick={async () => {
                  if (await signOut.run(() => api.signOut(signOut.error !== null))) {
                    setLeaving(false);
                  }
                }}
              >
                {signOut.busy && <Spinner aria-hidden="true" className="size-4 text-current" />}
                {signOut.busy ? 'Signing out' : signOut.error ? 'Sign out and lose changes' : 'Sign out'}
              </Button>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      </Section>
      <Section title="Data on this computer">
        <Row
          label="Log"
          hint={`Lists what T2Drive did and what failed, including file names.${
            logBytes === null ? '' : logBytes === 0 ? ' It is empty.' : ` Using ${formatBytes(logBytes)} now.`
          }`}
        >
          <Button variant="outline" onClick={() => run(api.openLog)}>
            Open folder
          </Button>
          <Button
            variant="outline"
            disabled={busy || !logBytes}
            onClick={() =>
              run(async () => {
                await api.clearLog();
                setLogBytes(await api.logSize());
              })
            }
          >
            Clear log
          </Button>
        </Row>
        <ClearData uploading={uploading} />
      </Section>
      <Section title="About">
        <p className="hint">
          T2Drive is not made by or connected with Telegram. It uses{' '}
          <Button
            variant="link"
            className="inline! h-auto! p-0! text-left text-sm font-normal! whitespace-normal! underline"
            onClick={() => void api.openPage('winfsp')}
          >
            WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos
          </Button>
          , and{' '}
          <Button
            variant="link"
            className="inline! h-auto! p-0! text-left text-sm font-normal! whitespace-normal! underline"
            onClick={() => void api.openPage('rclone')}
          >
            rclone
          </Button>
          .
        </p>
      </Section>
    </>
  );
}
