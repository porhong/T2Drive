import { Button, Spinner } from '@anantui/react';
import { useState, type ReactNode } from 'react';
import { api, type Phase, type Qr, type Status } from './api';
import { Halftone } from './Halftone';
import { Brand, DragStrip } from './TitleBar';
import { ErrorText, Field, Form, useAction } from './ui';

type LayoutProps = {
  title: string;
  intro?: ReactNode;
  children?: ReactNode;
  /** Sits on the dots. */
  card?: ReactNode;
  letter: string;
  state?: Status['drive']['state'];
};

/** Words on the left, and the drive that is waiting on the right. */
function Layout({ title, intro, children, card, letter, state = 'unmounted' }: LayoutProps) {
  return (
    <div className="grid flex-1 grid-cols-[minmax(0,1fr)_17rem] items-center gap-8 md:grid-cols-[minmax(0,1fr)_23rem]">
      <div key={title} className="grid animate-enter gap-5">
        <div className="grid gap-2">
          <h1 className="text-[1.75rem]/8.5 font-semibold tracking-[-0.025em] text-balance text-heading">
            {title}
          </h1>
          {intro && <p className="max-w-[48ch] text-sm/5.5 text-pretty text-muted-foreground">{intro}</p>}
        </div>
        {children}
      </div>
      <div className="relative isolate grid place-items-center">
        <Halftone
          letter={card ? null : letter}
          state={state}
          className={`absolute -z-10 h-auto max-w-none mask-radial-from-40% mask-radial-to-72% ${card ? 'w-140' : 'w-92'}`}
        />
        {card}
      </div>
    </div>
  );
}

function QrCode({ qr }: { qr: Qr | null }) {
  // Always dark on white, because phones cannot read it the other way around.
  const frame = 'size-60 animate-appear rounded-xl bg-white p-2 shadow-dialog ring-1 ring-black/5 max-md:size-56';
  if (!qr) {
    return (
      <div className={`${frame} grid place-content-center justify-items-center gap-3 text-sm text-[#575a64]`} role="status">
        <Spinner aria-hidden="true" className="size-5 text-[#4575cd]" />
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
      className={`${frame} fill-[#12161e]`}
      role="img"
      aria-label="Sign-in QR code"
      viewBox={`-3 -3 ${qr.size + 6} ${qr.size + 6}`}
      shapeRendering="crispEdges"
    >
      <path d={path} />
    </svg>
  );
}

/** Things to do in order. */
function Steps({ children }: { children: ReactNode }) {
  return (
    <ol className="grid max-w-[48ch] list-decimal gap-2 pl-5 text-sm/5.5 marker:font-medium marker:text-muted-foreground">
      {children}
    </ol>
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

function ApiKey({ letter }: { letter: string }) {
  const { run } = useAction();
  return (
    <Layout
      letter={letter}
      title="Connect T2Drive to Telegram"
      intro="Telegram gives every app its own key. Yours is free, takes a minute to create, and stays on this computer."
    >
      <Steps>
        <li>
          <Button
            variant="link"
            className="inline! h-auto! p-0! text-[length:inherit]! whitespace-normal! underline"
            onClick={() => run(() => api.openPage('apiKey'))}
          >
            Open my.telegram.org
          </Button>{' '}
          and sign in with your phone number.
        </li>
        <li>Fill in any app title and short name, then create the app.</li>
        <li>Copy the two values it shows into the boxes below.</li>
      </Steps>
      <Form
        action="Save key"
        busyLabel="Checking with Telegram"
        submit={(v) => api.setApiKey(v.id ?? '', v.hash ?? '')}
      >
        <Field label="api_id" name="id" inputMode="numeric" autoComplete="off" placeholder="1234567" autoFocus />
        <Field label="api_hash" name="hash" autoComplete="off" placeholder="32 letters and numbers" />
      </Form>
    </Layout>
  );
}

function Choose({ qr, letter }: { qr: Qr | null; letter: string }) {
  const [byPhone, setByPhone] = useState(false);
  const { run } = useAction();
  if (byPhone) {
    return (
      <Layout
        letter={letter}
        title="Sign in with your phone number"
        intro="Telegram will send a code to your Telegram app."
      >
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
      </Layout>
    );
  }
  return (
    <Layout letter={letter} title="Scan to sign in" card={<QrCode qr={qr} />}>
      <Steps>
        <li>Open Telegram on your phone.</li>
        <li>Go to Settings, Devices, Link Desktop Device.</li>
        <li>Point the camera at this code.</li>
      </Steps>
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="secondary" onClick={() => setByPhone(true)}>
          Use phone number
        </Button>
        <Button variant="ghost" onClick={() => run(api.changeApiKey)}>
          Change API key
        </Button>
      </div>
    </Layout>
  );
}

function Screen({ phase, letter }: { phase: Phase; letter: string }) {
  switch (phase.name) {
    case 'needsApiKey':
      return <ApiKey letter={letter} />;
    case 'signedOut':
      return <Choose qr={phase.qr} letter={letter} />;
    case 'needsCode':
      return (
        <Layout
          letter={letter}
          title="Enter the code"
          intro={`Telegram sent a code for ${phase.phone}. Look in the Telegram app first.`}
        >
          <Form
            action="Sign in"
            busyLabel="Signing in"
            submit={(v) => api.submitCode(v.code ?? '')}
            secondary={<StartOver />}
          >
            <Field label="Code" name="code" inputMode="numeric" autoComplete="one-time-code" autoFocus />
          </Form>
        </Layout>
      );
    case 'needsPassword':
      return (
        <Layout
          letter={letter}
          title="Enter your Telegram password"
          intro="Your account uses two-step verification. This is the password you chose in Telegram."
        >
          <Form
            action="Sign in"
            busyLabel="Signing in"
            submit={(v) => api.submitPassword(v.password ?? '')}
            secondary={<StartOver />}
          >
            <Field label="Password" name="password" type="password" autoComplete="current-password" autoFocus />
          </Form>
        </Layout>
      );
    case 'connecting':
      return (
        <div role="status" className="contents">
          <Layout
            letter={letter}
            state="mounting"
            title="Connecting to Telegram"
            intro="Getting the latest list of your files."
          />
        </div>
      );
    case 'offline':
      return (
        <Layout
          letter={letter}
          title="T2Drive could not open your drive"
          intro="It keeps trying and will open your drive as soon as it can."
        >
          <ErrorText>{phase.message}</ErrorText>
          <Button className="justify-self-start" onClick={() => void api.retry()}>
            Try now
          </Button>
        </Layout>
      );
    case 'ready':
      return null;
  }
}

/** Everything before the drive is there. Children go at the bottom, out of the way. */
export function SignIn({ phase, letter, children }: { phase: Phase; letter: string; children?: ReactNode }) {
  return (
    <main className="flex h-dvh flex-col">
      <DragStrip>
        <Brand />
      </DragStrip>
      <div className="min-h-0 flex-1 overflow-x-hidden overflow-y-auto">
        <div className="mx-auto flex min-h-full max-w-5xl flex-col px-10 pt-4 pb-6">
          <Screen phase={phase} letter={letter} />
          {children}
        </div>
      </div>
    </main>
  );
}
