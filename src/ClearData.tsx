import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Button,
} from '@anantui/react';
import { useState } from 'react';
import { api } from './api';
import { ErrorText, Hint, Row, useAction, Working } from './ui';

/** Returns T2Drive to how it was when first installed, after asking. */
export function ClearData({ uploading, quiet }: { uploading: boolean; quiet?: boolean }) {
  const [asking, setAsking] = useState(false);
  const { busy, error, run } = useAction();
  const ask = () => setAsking(true);

  return (
    <>
      {quiet ? (
        <Button variant="ghost" className="-ml-4 self-start" onClick={ask}>
          Clear all app data
        </Button>
      ) : (
        <Row label="All app data" hint="Signs you out and makes T2Drive like new on this computer.">
          <Button variant="destructive" onClick={ask}>
            Clear all app data
          </Button>
        </Row>
      )}
      <AlertDialog
        open={asking}
        onOpenChange={(open) => {
          if (!busy) setAsking(open);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Clear all app data?</AlertDialogTitle>
            <AlertDialogDescription>
              This signs you out and deletes your API key, settings, file list, encryption key,
              previews and log from this computer. Your files stay in Telegram and come back when
              you sign in again.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <p className="text-sm text-muted-foreground">
            If you use encryption, you will need its password to open encrypted files again.
          </p>
          <ErrorText>{error}</ErrorText>
          {error && <p className="text-sm">Clearing now loses anything that is not in Telegram yet.</p>}
          {uploading && <Hint>Wait for uploads to finish first.</Hint>}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={busy} autoFocus>
              Keep my data
            </AlertDialogCancel>
            <Button
              variant="destructive"
              disabled={busy || uploading}
              onClick={async () => {
                if (await run(() => api.erase(error !== null))) {
                  localStorage.clear();
                  setAsking(false);
                }
              }}
            >
              <Working on={busy} />
              {busy ? 'Clearing' : error ? 'Clear and lose changes' : 'Clear all app data'}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
