import { Button, Spinner } from '@anantui/react';
import { useState } from 'react';
import { api, type Phase, type Qr } from './api';
import { ErrorText, Field, Form, useAction } from './ui';

function QrCode({ qr }: { qr: Qr | null }) {
  if (!qr) {
    return (
      <div className="qr" role="status">
        <div className="flex flex-col items-center gap-2 p-4">
          <Spinner aria-hidden="true" className="size-5 text-[#56616d]" />
          <span>Getting a code from Telegram</span>
        </div>
      </div>
    );
  }
  let path = '';
  for (let i = 0; i < qr.modules.length; i += 1) {
    if (qr.modules[i] === '1') path += `M${i % qr.size} ${Math.floor(i / qr.size)}h1v1h-1z`;
  }
  return (
    <svg
      className="qr"
      role="img"
      aria-label="Sign-in QR code"
      viewBox={`-3 -3 ${qr.size + 6} ${qr.size + 6}`}
      shapeRendering="crispEdges"
    >
      <path d={path} />
    </svg>
  );
}

function StartOver({ children = 'Start over' }: { children?: string }) {
  const { busy, run } = useAction();
  return (
    <Button variant="ghost" disabled={busy} onClick={() => run(api.restartSignIn)}>
      {children}
    </Button>
  );
}

function ApiKey() {
  const { run } = useAction();
  return (
    <>
      <h1>Connect T2Drive to Telegram</h1>
      <p>
        Telegram gives every app its own key. Yours is free, takes a minute to create, and stays on
        this computer.
      </p>
      <ol className="steps">
        <li>
          <Button
            variant="link"
            className="inline! h-auto! p-0! text-[length:inherit]! font-normal! whitespace-normal! underline"
            onClick={() => run(() => api.openPage('apiKey'))}
          >
            Open my.telegram.org
          </Button>{' '}
          and sign in with your phone number.
        </li>
        <li>Fill in any app title and short name, then create the app.</li>
        <li>Copy the two values it shows into the boxes below.</li>
      </ol>
      <Form
        action="Save key"
        busyLabel="Checking with Telegram"
        submit={(v) => api.setApiKey(v.id ?? '', v.hash ?? '')}
      >
        <Field label="api_id" name="id" inputMode="numeric" autoComplete="off" placeholder="1234567" autoFocus />
        <Field label="api_hash" name="hash" autoComplete="off" placeholder="32 letters and numbers" />
      </Form>
    </>
  );
}

function Choose({ qr }: { qr: Qr | null }) {
  const [byPhone, setByPhone] = useState(false);
  const { run } = useAction();
  if (byPhone) {
    return (
      <>
        <h1>Sign in with your phone number</h1>
        <p>Telegram will send a code to your Telegram app.</p>
        <Form
          action="Send code"
          busyLabel="Sending code"
          submit={(v) => api.requestCode(v.phone ?? '')}
          secondary={
            <Button variant="ghost" onClick={() => setByPhone(false)}>
              Use a QR code
            </Button>
          }
        >
          <Field
            label="Phone number"
            name="phone"
            type="tel"
            inputMode="tel"
            autoComplete="tel"
            placeholder="+855 12 345 678"
            hint="Include the country code."
            autoFocus
          />
        </Form>
      </>
    );
  }
  return (
    <div className="qr-layout">
      <QrCode qr={qr} />
      <div>
        <h1>Scan to sign in</h1>
        <ol className="steps">
          <li>Open Telegram on your phone.</li>
          <li>Go to Settings, Devices, Link Desktop Device.</li>
          <li>Point the camera at this code.</li>
        </ol>
        <div className="actions">
          <Button variant="outline" onClick={() => setByPhone(true)}>
            Use phone number
          </Button>
          <Button variant="ghost" onClick={() => run(api.changeApiKey)}>
            Change API key
          </Button>
        </div>
      </div>
    </div>
  );
}

export function SignIn({ phase }: { phase: Phase }) {
  switch (phase.name) {
    case 'needsApiKey':
      return <ApiKey />;
    case 'signedOut':
      return <Choose qr={phase.qr} />;
    case 'needsCode':
      return (
        <>
          <h1>Enter the code</h1>
          <p>Telegram sent a code for {phase.phone}. Look in the Telegram app first.</p>
          <Form
            action="Sign in"
            busyLabel="Signing in"
            submit={(v) => api.submitCode(v.code ?? '')}
            secondary={<StartOver />}
          >
            <Field label="Code" name="code" inputMode="numeric" autoComplete="one-time-code" autoFocus />
          </Form>
        </>
      );
    case 'needsPassword':
      return (
        <>
          <h1>Enter your Telegram password</h1>
          <p>Your account uses two-step verification. This is the password you chose in Telegram.</p>
          <Form
            action="Sign in"
            busyLabel="Signing in"
            submit={(v) => api.submitPassword(v.password ?? '')}
            secondary={<StartOver />}
          >
            <Field label="Password" name="password" type="password" autoComplete="current-password" autoFocus />
          </Form>
        </>
      );
    case 'connecting':
      return (
        <div role="status">
          <h1 className="flex items-center gap-3">
            <Spinner aria-hidden="true" className="size-6 shrink-0" />
            Connecting to Telegram
          </h1>
          <p>Getting the latest list of your files.</p>
        </div>
      );
    case 'offline':
      return (
        <>
          <h1>T2Drive could not open your drive</h1>
          <ErrorText>{phase.message}</ErrorText>
          <p>It keeps trying and will open your drive as soon as it can.</p>
          <div className="actions">
            <Button onClick={() => void api.retry()}>Try now</Button>
          </div>
        </>
      );
    case 'ready':
      return null;
  }
}
