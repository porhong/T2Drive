import { useEffect, useRef, useState } from 'react';
import { api, type Status } from './api';
import { useAction } from './ui';

/** Follows `value`, but shows each one for at least `ms`. Those that pass faster are left out. */
function useSteady<T>(value: T, ms: number): T {
  const [shown, setShown] = useState(value);
  const since = useRef(-Infinity);
  useEffect(() => {
    if (Object.is(value, shown)) return;
    const show = () => {
      since.current = performance.now();
      setShown(value);
    };
    const wait = since.current + ms - performance.now();
    if (wait <= 0) return show();
    const timer = setTimeout(show, wait);
    return () => clearTimeout(timer);
  }, [value, shown, ms]);
  return shown;
}

/**
 * What syncing is doing, as one calm run from the click to the result. The engine only says that
 * it got the request, and reports its first step a little later. Its steps can take milliseconds.
 */
export function useSync(status: Status) {
  const { sync } = status;
  const { busy, error, run } = useAction();
  /** The status when the person asked, and whether the engine has reported a step since. */
  const [asked, setAsked] = useState<{ status: Status; started: boolean } | null>(null);

  if (asked && sync.activity) {
    if (!asked.started) setAsked({ ...asked, started: true });
  } else if (asked) {
    const synced = sync.lastAt !== asked.status.sync.lastAt;
    // The same error can come back, so its text does not tell.
    const failed = sync.error !== null && status !== asked.status;
    if (asked.started || synced || failed) setAsked(null);
  }

  const working = busy || asked !== null;
  const activity = useSteady(sync.activity ?? (working ? 'Checking for changes' : null), 700);

  return {
    /** Null when there is nothing going on. */
    activity,
    working: working || activity !== null || sync.activity !== null,
    error: error ?? sync.error,
    start: async () => {
      setAsked({ status, started: false });
      if (!(await run(api.syncNow))) setAsked(null);
    },
  };
}
