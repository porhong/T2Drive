import { Button, Spinner } from '@anantui/react';
import { api, type Status } from './api';
import { count, ErrorText, formatBytes, useAction } from './ui';

/** The drive itself: it slides into its slot when Windows has it. */
export function Bay({ status, uploading }: { status: Status; uploading: boolean }) {
  const { drive, settings, stats, winfsp, freeLetters } = status;
  const { busy, error, run } = useAction();
  const letter = drive.letter ?? settings.letter;
  const mounted = drive.state === 'mounted';
  const mounting = drive.state === 'mounting' || busy;
  const letters = [...new Set([settings.letter, ...freeLetters])].sort();

  const title = mounted
    ? `Drive ${letter}: is ready`
    : mounting
      ? `Mounting drive ${letter}:`
      : `Drive ${letter}: is not mounted`;

  return (
    <header className="bay" data-state={mounting && !mounted ? 'mounting' : drive.state}>
      <div className="slot" aria-hidden="true">
        <div className="drive">
          <span className="drive-letter">{letter}:</span>
          <span className="drive-vents" />
          <span className="drive-light" data-active={uploading || undefined} />
        </div>
      </div>
      <div className="bay-text">
        <h1 aria-live="polite">{title}</h1>
        <p>
          {stats.files > 0
            ? `${formatBytes(stats.bytes)} in ${count(stats.files, 'file')} and ${count(stats.folders, 'folder')}`
            : 'Nothing stored yet. Copy a file to the drive to upload it.'}
        </p>
        {!winfsp ? (
          <>
            <p className="notice">
              Windows needs WinFsp, a free driver, to show T2Drive as a drive. It is included with
              this app, and Windows will ask for permission to install it.
            </p>
            <div className="actions">
              <Button disabled={busy} onClick={() => run(api.installWinfsp)}>
                {busy && <Spinner aria-hidden="true" className="size-4 text-current" />}
                {busy ? 'Installing WinFsp' : 'Install WinFsp'}
              </Button>
            </div>
          </>
        ) : mounted ? (
          <div className="actions">
            <Button onClick={() => run(api.openDrive)}>Open drive</Button>
            <Button variant="outline" disabled={busy} onClick={() => run(api.unmount)}>
              Unmount
            </Button>
            {uploading && <span className="hint">Wait for uploads before unmounting.</span>}
          </div>
        ) : (
          <div className="actions">
            <Button disabled={mounting} onClick={() => run(() => api.mount(null))}>
              {mounting && <Spinner aria-hidden="true" className="size-4 text-current" />}
              Mount drive
            </Button>
            <label className="inline">
              as
              <select
                aria-label="Drive letter"
                value={settings.letter}
                disabled={mounting}
                onChange={(e) => {
                  const next = e.target.value;
                  void run(() => api.updateSettings({ ...settings, letter: next }));
                }}
              >
                {letters.map((l) => (
                  <option key={l} value={l}>
                    {l}:
                  </option>
                ))}
              </select>
            </label>
          </div>
        )}
        <ErrorText>{error ?? (winfsp ? drive.error : null)}</ErrorText>
      </div>
    </header>
  );
}
