import {
  Alert,
  AlertDescription,
  Button,
  Field as UiField,
  FieldContent,
  FieldDescription,
  FieldError,
  FieldGroup,
  FieldLabel,
  FieldTitle,
  Input,
  Spinner,
  Switch as UiSwitch,
} from '@anantui/react';
import { useCallback, useId, useRef, useState, type FormEvent, type ReactNode } from 'react';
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

export function ErrorText({ children }: { children: string | null | undefined }) {
  return children ? (
    <Alert variant="destructive" className="select-text">
      <AlertDescription className="col-span-full opacity-100">{children}</AlertDescription>
    </Alert>
  ) : null;
}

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

export function Field({ label, hint, error, ...input }: FieldProps) {
  const id = useId();
  const hintId = hint ? `${id}-hint` : undefined;
  const errorId = error ? `${id}-error` : undefined;
  const describedBy = [hintId, errorId].filter(Boolean).join(' ') || undefined;
  return (
    <UiField data-invalid={error ? true : undefined} className="gap-1.5">
      <FieldLabel htmlFor={id} className="font-semibold">
        {label}
      </FieldLabel>
      <Input
        id={id}
        required
        spellCheck={false}
        aria-invalid={error ? true : undefined}
        aria-describedby={describedBy}
        {...input}
      />
      {hint && <FieldDescription id={hintId}>{hint}</FieldDescription>}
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
    <form onSubmit={onSubmit}>
      <FieldGroup className="gap-3.5">{children}</FieldGroup>
      <ErrorText>{error}</ErrorText>
      <div className="actions">
        <Button type="submit" disabled={busy}>
          {busy && <Spinner aria-hidden="true" className="size-4 text-current" />}
          {busy ? busyLabel : action}
        </Button>
        {secondary}
      </div>
    </form>
  );
}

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
      className="min-h-9 items-center gap-3 has-[[role=switch]:disabled]:cursor-default"
    >
      <FieldContent>
        <FieldLabel htmlFor={id} className="text-[0.9375rem] font-normal">
          {label}
        </FieldLabel>
        {hint && <FieldDescription id={`${id}-hint`}>{hint}</FieldDescription>}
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

export function Row({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <UiField orientation="horizontal" className="min-h-9 items-center gap-3">
      <FieldContent>
        <FieldTitle className="text-[0.9375rem] font-normal">{label}</FieldTitle>
        {hint && <FieldDescription>{hint}</FieldDescription>}
      </FieldContent>
      <div className="flex shrink-0 flex-wrap items-center gap-2">{children}</div>
    </UiField>
  );
}

export function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="section">
      <h2>{title}</h2>
      {children}
    </section>
  );
}
