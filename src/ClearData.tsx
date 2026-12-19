import { useState } from 'react';
import { api } from './api';
import { ErrorText, Row, useAction } from './ui';

/** Returns T2Drive to how it was when first installed, after asking. */
export function ClearData({ uploading, quiet }: { uploading: boolean; quiet?: boolean }) {
  const [asking, setAsking] = useState(false);
  const { busy, error, run } = useAction();

  if (!asking) {
    const ask = () => setAsking(true);
    return quiet ? (
      <div className="actions">
        <button className="quiet" onClick={ask}>
          Clear all app data
        </button>
      </div>
    ) : (
      <Row label="All app data" hint="Signs you out and makes T2Drive like new on this computer.">
        <button className="danger" onClick={ask}>
          Clear all app data
        </button>
      </Row>
    );
  }
  return (
    <div className="confirm" role="group" aria-label="Clear all app data">
      <h3>Clear all app data?</h3>
      <p>
        This signs you out and deletes your API key, settings, file list, encryption key, previews
        and log from this computer. Your files stay in Telegram and come back when you sign in again.
      </p>
      <p>If you use encryption, you will need its password to open encrypted files again.</p>
      <ErrorText>{error}</ErrorText>
      {error && <p>Clearing now loses anything that is not in Telegram yet.</p>}
      <div className="actions">
        <button
          className="danger"
          disabled={busy || uploading}
          onClick={() => run(() => api.erase(error !== null))}
        >
          {busy ? 'Clearing' : error ? 'Clear and lose changes' : 'Clear all app data'}
        </button>
        <button className="quiet" disabled={busy} autoFocus onClick={() => setAsking(false)}>
          Keep my data
        </button>
        {uploading && <span className="hint">Wait for uploads to finish first.</span>}
      </div>
    </div>
  );
}
