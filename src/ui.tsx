import {
  Alert,
  AlertDescription,
  Button,
  Card,
  Field as UiField,
  FieldContent,
  FieldDescription,
  FieldError,
  FieldGroup,
  FieldLabel,
  FieldTitle,
  Input,
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupInput,
  Spinner,
  Switch as UiSwitch,
} from '@anantui/react';
import { CircleAlert, Eye, EyeOff } from 'lucide-react';
import {
  useCallback,
  useId,
  useRef,
  useState,
  type ComponentProps,
  type FormEvent,
  type ReactNode,
} from 'react';
import { messageOf } from './api';

const UNITS = ['bytes', 'KB', 'MB', 'GB', 'TB', 'PB'];

export function formatBytes(bytes: number): string {
  let unit = 0;
  while (bytes >= 1024 && unit < UNITS.length - 1) {
    bytes /= 1024;
    unit += 1;
  }
  return `${bytes.toLocaleString(undefined, { maximumFractionDigits: unit > 1 ? 1 : 0 })} ${UNITS[unit]}`;
}

export function count(n: number, one: string): string {
  return `${n.toLocaleString()} ${n === 1 ? one : `${one}s`}`;
}

/** Runs one request at a time and keeps its error for display. */
export function useAction() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const running = useRef(false);
  const run = useCallback(async (work: () => Promise<unknown>): Promise<boolean> => {
    if (running.current) return false;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      await work();
      return true;
    } catch (e) {
      setError(messageOf(e));
      return false;
    } finally {
      running.current = false;
      setBusy(false);
    }
  }, []);
  return { busy, error, run };
}

/** Shows that the button it is in is working. The button's text says the same. */
export function Working({ on }: { on: boolean }) {
  return (
    // Makes room for itself, so the button grows instead of jumping. -mr-2 cancels the button's gap.
    <span
      data-on={on || undefined}
      className="-mr-2 flex w-0 overflow-hidden opacity-0 transition-[width,margin,opacity] duration-(--duration-moderate) ease-out-quint data-on:mr-0 data-on:w-4 data-on:opacity-100"
    >
      {on && <Spinner aria-hidden="true" className="size-4 text-current" />}
    </span>
  );
}

/**
 * Text that fades over to what it says next, with no empty moment in between. New numbers in the
 * same sentence do not count.
 */
export function Changing({ children, className = '' }: { children: string; className?: string }) {
  const key = children.replace(/\d[\d.,:]*/g, '');
  const [now, setNow] = useState({ key, text: children });
  const [old, setOld] = useState<typeof now | null>(null);
  if (now.text !== children) {
    if (now.key !== key) setOld(now);
    setNow({ key, text: children });
  }
  return (
    <span className="relative block">
      <span key={key} className={`block ${className} ${old ? 'animate-appear' : ''}`}>
        {children}
      </span>
      {old && (
        <span
          key={`old ${old.key}`}
          aria-hidden="true"
          className={`absolute inset-x-0 top-0 animate-vanish ${className}`}
          onAnimationEnd={() => setOld(null)}
        >
          {old.text}
        </span>
      )}
    </span>
  );
}

export function ErrorText({ children }: { children: string | null | undefined }) {
  return children ? (
    <Alert key={children} variant="destructive" className="animate-enter select-text">
      <CircleAlert aria-hidden="true" />
      <AlertDescription className="opacity-100">{children}</AlertDescription>
    </Alert>
  ) : null;
}

export function Hint({ className = '', ...props }: ComponentProps<'p'>) {
  return (
    <p className={`text-[0.8125rem]/5 text-pretty text-muted-foreground ${className}`} {...props} />
  );
}

// ---- Layout ----

type PageProps = {
  title: string;
  intro?: ReactNode;
  children: ReactNode;
  /** Stays in view below the part that scrolls. */
  footer?: ReactNode;
};

export function Page({ title, intro, children, footer }: PageProps) {
  return (
    <>
      <div className="min-h-0 flex-1 overflow-y-auto [scrollbar-gutter:stable]">
        <div className="mx-auto grid max-w-3xl animate-enter gap-8 px-8 pt-4 pb-10">
          <header className="grid gap-1.5">
            <h1 className="text-2xl/8 font-semibold tracking-[-0.02em] text-heading">{title}</h1>
            {intro && (
              <p className="max-w-[64ch] text-sm/5.5 text-pretty text-muted-foreground">{intro}</p>
            )}
          </header>
          {children}
        </div>
      </div>
      {footer && (
        <div className="border-t bg-card">
          <div className="mx-auto flex max-w-3xl animate-appear items-center gap-4 px-8 py-3">{footer}</div>
        </div>
      )}
    </>
  );
}

/** A titled card. Its children are rows with lines between them. */
export function Section({ title, children }: { title: string; children: ReactNode }) {
  const id = useId();
  return (
    <section aria-labelledby={id} className="grid min-w-0 gap-3">
      <h2 id={id} className="text-[0.9375rem]/5 font-semibold tracking-[-0.01em] text-heading">
        {title}
      </h2>
      <Card className="gap-0 divide-y overflow-clip py-0 dark:divide-white/8">{children}</Card>
    </section>
  );
}

/** Anything in a section that is not a Row or Switch. */
export function Block({ children }: { children: ReactNode }) {
  return <div className="grid gap-5 p-5">{children}</div>;
}

// ---- Forms ----

type FieldProps = {
  label: string;
  name: string;
  hint?: string;
  error?: string | null;
  type?: string;
  inputMode?: 'numeric' | 'tel' | 'text';
  autoComplete?: string;
  placeholder?: string;
  minLength?: number;
  autoFocus?: boolean;
};

export function Field({ label, hint, error, type, ...input }: FieldProps) {
  const id = useId();
  const [visible, setVisible] = useState(false);
  const hintId = hint ? `${id}-hint` : undefined;
  const errorId = error ? `${id}-error` : undefined;
  const props = {
    id,
    required: true,
    spellCheck: false,
    'aria-invalid': error ? true : undefined,
    'aria-describedby': [hintId, errorId].filter(Boolean).join(' ') || undefined,
    ...input,
  };
  return (
    <UiField data-invalid={error ? true : undefined} className="gap-1.5">
      <FieldLabel htmlFor={id}>{label}</FieldLabel>
      {type === 'password' ? (
        <InputGroup>
          <InputGroupInput type={visible ? 'text' : 'password'} {...props} />
          <InputGroupAddon align="inline-end">
            <InputGroupButton
              size="icon-sm"
              aria-label={`Show ${label.toLowerCase()}`}
              aria-pressed={visible}
              onClick={() => setVisible(!visible)}
            >
              {visible ? <EyeOff aria-hidden="true" /> : <Eye aria-hidden="true" />}
            </InputGroupButton>
          </InputGroupAddon>
        </InputGroup>
      ) : (
        <Input type={type} {...props} />
      )}
      {hint && (
        <FieldDescription id={hintId} className="text-[0.8125rem]">
          {hint}
        </FieldDescription>
      )}
      {error && <FieldError id={errorId}>{error}</FieldError>}
    </UiField>
  );
}

type FormProps = {
  action: string;
  busyLabel: string;
  submit: (values: Record<string, string>) => Promise<unknown>;
  /** Runs after success, with the form already cleared. */
  done?: () => void;
  children: ReactNode;
  secondary?: ReactNode;
};

export function Form({ action, busyLabel, submit, done, children, secondary }: FormProps) {
  const { busy, error, run } = useAction();
  const onSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = event.currentTarget;
    const values: Record<string, string> = {};
    new FormData(form).forEach((value, key) => {
      values[key] = String(value);
    });
    if (await run(() => submit(values))) {
      form.reset();
      done?.();
    }
  };
  return (
    <form onSubmit={onSubmit} className="grid w-full max-w-sm gap-5">
      <FieldGroup className="gap-4">{children}</FieldGroup>
      <ErrorText>{error}</ErrorText>
      <div className="flex flex-wrap items-center gap-2">
        <Button type="submit" disabled={busy}>
          <Working on={busy} />
          {busy ? busyLabel : action}
        </Button>
        {secondary}
      </div>
    </form>
  );
}

// ---- Rows ----

const ROW = 'min-h-14 items-center! gap-6 px-5 py-3.5';

type SwitchProps = {
  label: string;
  hint?: ReactNode;
  checked: boolean;
  disabled?: boolean;
  onChange: (on: boolean) => void;
};

export function Switch({ label, hint, checked, disabled, onChange }: SwitchProps) {
  const id = useId();
  return (
    <UiField
      orientation="horizontal"
      data-disabled={disabled ? 'true' : undefined}
      className={`${ROW} has-[[role=switch]:disabled]:cursor-default`}
    >
      <FieldContent>
        <FieldLabel htmlFor={id}>{label}</FieldLabel>
        {hint && (
          <FieldDescription id={`${id}-hint`} className="text-[0.8125rem] text-pretty!">
            {hint}
          </FieldDescription>
        )}
      </FieldContent>
      <UiSwitch
        id={id}
        checked={checked}
        disabled={disabled}
        aria-describedby={hint ? `${id}-hint` : undefined}
        onCheckedChange={(next) => onChange(next)}
      />
    </UiField>
  );
}

export function Row({ label, hint, children }: { label: ReactNode; hint?: ReactNode; children: ReactNode }) {
  return (
    <UiField orientation="horizontal" className={ROW}>
      <FieldContent>
        <FieldTitle className="w-full *:flex-1">{label}</FieldTitle>
        {hint && (
          <FieldDescription className="text-[0.8125rem] text-pretty!">{hint}</FieldDescription>
        )}
      </FieldContent>
      <div className="flex shrink-0 items-center gap-2">{children}</div>
    </UiField>
  );
}
