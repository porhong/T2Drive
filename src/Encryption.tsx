import { Alert, AlertDescription, AlertTitle, Button, RevealSwap } from '@anantui/react';
import { TriangleAlert } from 'lucide-react';
import { useState } from 'react';
import { api, type Status } from './api';
import { Block, ErrorText, Field, Form, Page, Row, Section, Switch, useAction } from './ui';

function matching(password: string | undefined, repeat: string | undefined): string {
  if (!password || password !== repeat) throw new Error('The two passwords are not the same.');
  return password;
}

export function EncryptionPage({ status }: { status: Status }) {
  const { encryption } = status;
  const [changing, setChanging] = useState(false);
  const { busy, error, run } = useAction();

  if (encryption === 'none') {
    return (
      <Page
        key="none"
        title="Encryption"
        intro="With a password set, the contents of new files are encrypted on this computer before they are uploaded. Telegram, or anyone who gets into your account, cannot read them."
      >
        <Section title="Choose a password">
          <Block>
            <Form
              action="Turn on encryption"
              busyLabel="Turning on encryption"
              submit={async (v) => api.enableEncryption(matching(v.password, v.repeat))}
            >
              <Field label="Password" name="password" type="password" autoComplete="new-password" minLength={8} hint="At least 8 characters. A few random words work well." />
              <Field label="Repeat password" name="repeat" type="password" autoComplete="new-password" />
            </Form>
            <Alert role="note">
              <TriangleAlert aria-hidden="true" />
              <AlertTitle>If you forget the password, encrypted files cannot be recovered</AlertTitle>
              <AlertDescription className="text-muted-foreground opacity-100">
                Keep it somewhere safe, such as a password manager.
              </AlertDescription>
            </Alert>
          </Block>
        </Section>
        <Section title="What stays the same">
          <Block>
            <ul className="grid list-disc gap-1.5 pl-4 text-sm/5.5 marker:text-muted-foreground">
              <li>File and folder names are not encrypted.</li>
              <li>Files that are already uploaded stay as they are.</li>
              <li>Encrypted files can only be opened through T2Drive.</li>
            </ul>
          </Block>
        </Section>
      </Page>
    );
  }

  if (encryption === 'locked') {
    return (
      <Page
        key="locked"
        title="Encryption"
        intro="This drive is encrypted, and this computer does not have the key yet. Enter the password you chose when you turned encryption on. You only need to do this once here."
      >
        <Section title="Unlock your encrypted files">
          <Block>
            <Form action="Unlock" busyLabel="Unlocking" submit={(v) => api.unlock(v.password ?? '')}>
              <Field label="Encryption password" name="password" type="password" autoComplete="off" />
            </Form>
          </Block>
        </Section>
      </Page>
    );
  }

  return (
    <Page
      key="set"
      title="Encryption"
      intro="Encrypted files can only be opened through T2Drive. File and folder names are not encrypted."
    >
      <ErrorText>{error}</ErrorText>
      <Section title="Your files">
        <Switch
          label="Encrypt new files"
          hint="Applies to all your computers. Files already on the drive stay as they are."
          checked={encryption === 'on'}
          disabled={busy}
          onChange={(on) => run(() => api.setEncrypting(on))}
        />
        <RevealSwap swapKey={changing ? 'form' : 'row'}>
          {changing ? (
            <Block>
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
            </Block>
          ) : (
            <Row label="Password" hint="Computers that are already unlocked stay unlocked.">
              <Button variant="secondary" onClick={() => setChanging(true)}>
                Change password
              </Button>
            </Row>
          )}
        </RevealSwap>
      </Section>
    </Page>
  );
}
