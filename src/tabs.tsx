import { useEffect, useState } from 'react';
import { api, type ChatChoice, type Settings, type Status, type Transfer } from './api';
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
      <progress aria-label={`${verb} ${name}`} max={total || undefined} value={total ? Math.min(done, total) : undefined} />
    </li>
  );
}

export function ActivityTab({ status, transfers }: { status: Status; transfers: Transfer[] }) {
  const { sync, unsaved, removedFolders } = status;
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
          <button disabled={busy || !!sync.activity} onClick={() => run(api.syncNow)}>
            Sync now
          </button>
        </Row>
        <ErrorText>{error ?? sync.error}</ErrorText>
      </Section>
      {removedFolders.length > 0 && (
        <Section title="Removed folders">
          <p className="hint">
            You deleted these folders from the drive. Their channels are still in Telegram, and new
            files posted there can be shown again.
          </p>
          <ul className="list">
            {removedFolders.map((f) => (
              <li key={f.id}>
                <Row label={f.name}>
                  <button disabled={busy} onClick={() => run(() => api.restoreFolder(f.id))}>
                    Restore
                  </button>
                </Row>
              </li>
            ))}
          </ul>
        </Section>
      )}
    </>
  );
}

// ---- Imports ----

const KIND = { saved: 'Your own notes', channel: 'Channel', group: 'Group' };

export function ImportTab({ status }: { status: Status }) {
  const [chats, setChats] = useState<ChatChoice[] | null>(null);
  const [selected, setSelected] = useState(new Set<string>());
  const [search, setSearch] = useState('');
  const [saved, setSaved] = useState(false);
  const { busy, error, run } = useAction();

  useEffect(() => {
    void run(async () => {
      const all = await api.chats();
      setChats(all);
      setSelected(new Set(all.filter((c) => c.selected).map((c) => c.id)));
    });
  }, [run]);

  const toggle = (id: string) => {
    setSaved(false);
    setSelected((old) => {
      const next = new Set(old);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  };
  const wanted = search.trim().toLocaleLowerCase();
  const shown = chats?.filter((c) => c.title.toLocaleLowerCase().includes(wanted)) ?? [];
  const minutes = status.settings.importEveryMinutes;

  return (
    <Section title="Import from chats">
      <p>
        Files already in Telegram can appear on your drive in the Telegram folder, sorted by type.
        Nothing is copied or uploaded again, and deleting them from the drive leaves the chat alone.
      </p>
      <label className="search">
        <span>Find a chat</span>
        <input type="search" value={search} onChange={(e) => setSearch(e.target.value)} />
      </label>
      {chats === null ? (
        <p className="hint" role="status">
          {error ? '' : 'Loading your chats'}
        </p>
      ) : shown.length === 0 ? (
        <p className="hint">No chat matches that name.</p>
      ) : (
        <ul className="chats">
          {shown.map((chat) => (
            <li key={chat.id}>
              <label>
                <input type="checkbox" checked={selected.has(chat.id)} onChange={() => toggle(chat.id)} />
                <span>{chat.title}</span>
                <span className="hint">{KIND[chat.kind]}</span>
              </label>
            </li>
          ))}
        </ul>
      )}
      <ErrorText>{error}</ErrorText>
      <div className="actions">
        <button
          className="primary"
          disabled={busy || chats === null}
          onClick={async () => setSaved(await run(() => api.setImports([...selected])))}
        >
          {busy && chats ? 'Saving' : 'Import selected chats'}
        </button>
        <span className="hint" role="status">
          {saved
            ? 'Import started. New files appear in the Telegram folder.'
            : minutes
              ? `Checks for new files every ${minutes} minutes.`
              : 'Checks for new files when you choose Sync now.'}
        </span>
      </div>
    </Section>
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
            <button type="button" className="quiet" onClick={() => setChanging(false)}>
              Cancel
            </button>
          }
        >
          <Field label="Current password" name="old" type="password" autoComplete="off" autoFocus />
          <Field label="New password" name="password" type="password" autoComplete="new-password" minLength={8} hint="At least 8 characters." />
          <Field label="Repeat new password" name="repeat" type="password" autoComplete="new-password" />
        </Form>
      ) : (
        <Row label="Password" hint="Computers that are already unlocked stay unlocked.">
          <button onClick={() => setChanging(true)}>Change password</button>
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
            <select
              aria-label="Disk space to use at most"
              value={settings.diskCacheGb}
              disabled={busy || uploading}
              onChange={(e) => save({ diskCacheGb: Number(e.target.value) })}
            >
              {withCurrent(CACHE_SIZES, settings.diskCacheGb).map((gb) => (
                <option key={gb} value={gb}>
                  {gb} GB
                </option>
              ))}
            </select>
          </Row>
        )}
        {uploading && <p className="hint">You can change this when the current uploads are done.</p>}
        <Row
          label="Keep previews on disk"
          hint={`Makes icons and thumbnails appear faster. Using ${formatBytes(previewBytes)} now.`}
        >
          <select
            aria-label="Keep previews on disk"
            value={settings.previewCacheMb}
            disabled={busy}
            onChange={(e) => save({ previewCacheMb: Number(e.target.value) })}
          >
            {withCurrent(PREVIEW_SIZES, settings.previewCacheMb).map((mb) => (
              <option key={mb} value={mb}>
                {mb === 0 ? 'Off' : `Up to ${formatBytes(mb * 1024 * 1024)}`}
              </option>
            ))}
          </select>
          <button disabled={busy || previewBytes === 0} onClick={() => run(api.clearPreviews)}>
            Clear
          </button>
        </Row>
      </Section>
      <Section title="Telegram">
        <Switch
          label="Give each main folder its own channel"
          hint="Files you post in that channel from your phone appear in the folder. Private channels you create show up as folders too."
          checked={settings.folderChannels}
          disabled={busy}
          onChange={(folderChannels) => save({ folderChannels })}
        />
        <Row label="Check imported chats for new files">
          <select
            aria-label="Check imported chats for new files"
            value={settings.importEveryMinutes ?? 0}
            disabled={busy}
            onChange={(e) => save({ importEveryMinutes: Number(e.target.value) || null })}
          >
            {withCurrent(INTERVALS, settings.importEveryMinutes).map((m) => (
              <option key={m} value={m}>
                {interval(m)}
              </option>
            ))}
            <option value={0}>Only when I sync</option>
          </select>
        </Row>
      </Section>
      <Section title="Account">
        {leaving ? (
          <>
            <p>
              Signing out unmounts the drive and removes your sign-in, file list and cache from this
              computer. Your files stay in Telegram. If you use encryption, you will need its
              password the next time you sign in.
            </p>
            <ErrorText>{signOut.error}</ErrorText>
            {signOut.error && (
              <p>Your latest changes are not saved to Telegram. Signing out now loses them.</p>
            )}
            <div className="actions">
              <button
                className="danger"
                disabled={signOut.busy || uploading}
                onClick={() => signOut.run(() => api.signOut(signOut.error !== null))}
              >
                {signOut.busy ? 'Signing out' : signOut.error ? 'Sign out and lose changes' : 'Sign out'}
              </button>
              <button className="quiet" disabled={signOut.busy} onClick={() => setLeaving(false)}>
                Stay signed in
              </button>
              {uploading && <span className="hint">Wait for uploads to finish first.</span>}
            </div>
          </>
        ) : (
          <Row
            label={user?.name || 'Signed in'}
            hint={user?.username ? `@${user.username}` : undefined}
          >
            <button onClick={() => setLeaving(true)}>Sign out</button>
          </Row>
        )}
      </Section>
      <Section title="Data on this computer">
        <Row
          label="Log"
          hint={`Lists what T2Drive did and what failed, including file names.${
            logBytes === null ? '' : logBytes === 0 ? ' It is empty.' : ` Using ${formatBytes(logBytes)} now.`
          }`}
        >
          <button onClick={() => run(api.openLog)}>Open folder</button>
          <button
            disabled={busy || !logBytes}
            onClick={() =>
              run(async () => {
                await api.clearLog();
                setLogBytes(await api.logSize());
              })
            }
          >
            Clear log
          </button>
        </Row>
        <ClearData uploading={uploading} />
      </Section>
      <Section title="About">
        <p className="hint">
          T2Drive is not made by or connected with Telegram. It uses{' '}
          <button className="link" onClick={() => void api.openPage('winfsp')}>
            WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos
          </button>
          , and{' '}
          <button className="link" onClick={() => void api.openPage('rclone')}>
            rclone
          </button>
          .
        </p>
      </Section>
    </>
  );
}
