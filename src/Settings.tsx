import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Button,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@anantui/react';
import { useCallback, useEffect, useState } from 'react';
import { api, messageOf, type Settings, type Status } from './api';
import { ClearData } from './ClearData';
import { ErrorText, formatBytes, Hint, Page, Row, Section, Switch, useAction, Working } from './ui';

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

/** What Windows knows rather than T2Drive's settings. Read before the page opens, and again then. */
export function useComputer() {
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const [logBytes, setLogBytes] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const refresh = useCallback(async () => {
    try {
      const [starts, size] = await Promise.all([api.autostart(), api.logSize()]);
      setAutostart(starts);
      setLogBytes(size);
      setError(null);
    } catch (e) {
      setError(messageOf(e));
    }
  }, []);
  useEffect(() => void refresh(), [refresh]);
  return { autostart, setAutostart, logBytes, setLogBytes, error, refresh };
}

type SettingsPageProps = {
  status: Status;
  computer: ReturnType<typeof useComputer>;
  uploading: boolean;
};

export function SettingsPage({ status, computer, uploading }: SettingsPageProps) {
  const { autostart, setAutostart, logBytes, setLogBytes, refresh } = computer;
  const { settings, user, previewBytes } = status;
  const { busy, error, run } = useAction();
  const signOut = useAction();
  const [leaving, setLeaving] = useState(false);
  const save = (change: Partial<Settings>) => void run(() => api.updateSettings({ ...settings, ...change }));

  useEffect(() => void refresh(), [refresh]);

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
    <Page title="Settings">
      <ErrorText>{error ?? computer.error}</ErrorText>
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
            uploading
              ? 'You can change this when the current uploads are done.'
              : settings.diskCache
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
              <SelectTrigger aria-label="Disk space to use at most" className="h-9 w-auto px-3">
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
            <SelectTrigger aria-label="Keep previews on disk" className="h-9 w-auto px-3">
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
          <Button variant="secondary" disabled={busy || previewBytes === 0} onClick={() => run(api.clearPreviews)}>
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
            <SelectTrigger aria-label="Check imported chats for new files" className="h-9 w-auto px-3">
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
          <Button variant="secondary" onClick={() => setLeaving(true)}>
            Sign out
          </Button>
        </Row>
      </Section>
      <Section title="Data on this computer">
        <Row
          label="Log"
          hint={`Lists what T2Drive did and what failed, including file names.${
            logBytes === null ? '' : logBytes === 0 ? ' It is empty.' : ` Using ${formatBytes(logBytes)} now.`
          }`}
        >
          <Button variant="secondary" onClick={() => run(api.openLog)}>
            Open folder
          </Button>
          <Button
            variant="secondary"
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
        <Hint className="max-w-[72ch] px-5 py-4">
          T2Drive is not made by or connected with Telegram. It uses{' '}
          <Button
            variant="link"
            className="inline! h-auto! p-0! text-left text-[length:inherit]! font-normal! whitespace-normal! underline"
            onClick={() => void api.openPage('winfsp')}
          >
            WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos
          </Button>
          , and{' '}
          <Button
            variant="link"
            className="inline! h-auto! p-0! text-left text-[length:inherit]! font-normal! whitespace-normal! underline"
            onClick={() => void api.openPage('rclone')}
          >
            rclone
          </Button>
          .
        </Hint>
      </Section>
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
          {uploading && <Hint>Wait for uploads to finish first.</Hint>}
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
              <Working on={signOut.busy} />
              {signOut.busy ? 'Signing out' : signOut.error ? 'Sign out and lose changes' : 'Sign out'}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Page>
  );
}
