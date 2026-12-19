import { useState } from 'react';
import { api, type Phase, type Qr } from './api';
import { Field, Form, useAction } from './ui';

function QrCode({ qr }: { qr: Qr | null }) {
  if (!qr) {
    return (
      <div className="qr" role="status">
        Getting a code from Telegram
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
    <button type="button" className="quiet" disabled={busy} onClick={() => run(api.restartSignIn)}>
      {children}
    </button>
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
          <button className="link" onClick={() => run(() => api.openPage('apiKey'))}>
            Open my.telegram.org
          </button>{' '}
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
            <button type="button" className="quiet" onClick={() => setByPhone(false)}>
              Use a QR code
            </button>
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
          <button onClick={() => setByPhone(true)}>Use phone number</button>
          <button className="quiet" onClick={() => run(api.changeApiKey)}>
            Change API key
          </button>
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
          <h1>Connecting to Telegram</h1>
          <p>Getting the latest list of your files.</p>
        </div>
      );
    case 'offline':
      return (
        <>
          <h1>T2Drive could not open your drive</h1>
          <p>{phase.message}</p>
          <p>It keeps trying and will open your drive as soon as it can.</p>
          <div className="actions">
            <button className="primary" onClick={() => void api.retry()}>
              Try now
            </button>
          </div>
        </>
      );
    case 'ready':
      return null;
  }
}
