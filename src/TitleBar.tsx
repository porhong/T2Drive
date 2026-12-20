import { Copy, Minus, Square, X } from 'lucide-react';
import { useEffect, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import icon from '../src-tauri/icons/icon.svg';
import { appWindow } from './api';

/** The height of everything along the top edge of the window. */
export const BAR = 'h-11 shrink-0';

export function Brand() {
  return (
    <div className="flex shrink-0 items-center gap-2.5 pl-2">
      <img src={icon} alt="" draggable={false} className="size-6" />
      <span className="text-[0.9375rem] font-semibold tracking-[-0.015em] text-heading">T2Drive</span>
    </div>
  );
}

/** Room along the top that moves the window. The window buttons are drawn over its right end. */
export function DragStrip({ children }: { children?: ReactNode }) {
  return (
    <div data-tauri-drag-region="deep" className={`${BAR} flex items-center px-2`}>
      {children}
    </div>
  );
}

const CONTROL =
  'grid w-11.5 place-items-center text-muted-foreground transition-colors hover:bg-foreground/8 hover:text-foreground active:bg-foreground/12 focus-visible:-outline-offset-2! [&>svg]:size-4 [&>svg]:stroke-[1.5]';

/**
 * Minimize, maximize and close, in place of the Windows title bar. They are outside the rest of
 * the window, so an open dialog does not cover them: it never covers real ones either.
 */
export function WindowControls() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    const update = () => void appWindow.isMaximized().then((now) => setMaximized(!!now));
    update();
    window.addEventListener('resize', update);
    return () => window.removeEventListener('resize', update);
  }, []);

  const size = maximized ? 'Restore' : 'Maximize';
  return createPortal(
    <div
      data-tauri-drag-region
      className={`${BAR} pointer-events-auto fixed top-0 right-0 z-60 flex w-1/2 justify-end`}
    >
      <button type="button" className={CONTROL} title="Minimize" aria-label="Minimize" onClick={appWindow.minimize}>
        <Minus aria-hidden="true" />
      </button>
      <button type="button" className={CONTROL} title={size} aria-label={size} onClick={appWindow.toggleMaximize}>
        {maximized ? <Copy aria-hidden="true" className="size-3.5! -scale-x-100" /> : <Square aria-hidden="true" className="size-3.5!" />}
      </button>
      <button
        type="button"
        className={`${CONTROL} hover:bg-[#c42b1c]! hover:text-white! active:bg-[#a82518]!`}
        title="Close"
        aria-label="Close"
        onClick={appWindow.close}
      >
        <X aria-hidden="true" className="size-4.5!" />
      </button>
    </div>,
    document.body,
  );
}
