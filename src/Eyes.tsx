import { useLayoutEffect, useRef } from 'react';
import type { Status, Transfer } from './api';

/** The distance between the dots of the halftone. */
export const PITCH = 8;
export const centre = (cell: number) => (cell + 0.5) * PITCH;

/** The middle of each eye, in cells. They take the place of the colon after the drive letter. */
const EYES = [
  { col: 38, row: 12, awake: 'fill-(--eye-top)' },
  { col: 38, row: 22, awake: 'fill-(--eye-bottom)' },
];
const RADIUS = 3;
const OFFSETS = Array.from({ length: 2 * RADIUS + 1 }, (_, i) => i - RADIUS);
/** Where each dot of an eye is, from its middle. */
const DOTS = OFFSETS.flatMap((y) => OFFSETS.map((x) => ({ x, y }))).filter(
  ({ x, y }) => Math.hypot(x, y) < RADIUS + 0.5,
);
/** How far the pupils can move, in cells. */
const REACH = 1.2;
/** Lids never close completely: one row of dots is left. */
const SHUT = 0.16;
const BLINK_MS = 240;

type State = Status['drive']['state'];
type Gaze = { x: number; y: number };

const OPEN: Record<State, number> = { unmounted: SHUT, mounting: 0.55, mounted: 1 };
const AHEAD: Gaze = { x: 0, y: 0 };
/** Towards the dots that run to the letter. */
const ROUTE: Gaze = { x: -1.1, y: 0.6 };

const clamp = (n: number) => Math.min(1, Math.max(0, n));

/** Sizes the dots for one moment: `open` from SHUT to 1, looking `x` and `y` cells off the middle. */
function draw(svg: SVGGElement, open: number, { x, y }: Gaze) {
  // The pupil goes as the lid comes down, so a closed eye is one clean line.
  const seen = clamp((open - SHUT) / 0.25);
  for (const eye of svg.children) {
    const [whites, pupils, glint] = eye.children as unknown as [SVGGElement, SVGGElement, SVGCircleElement];
    DOTS.forEach((dot, i) => {
      const size = 3.5 * clamp((RADIUS + 0.55 - Math.hypot(dot.x, dot.y / open)) / 0.9);
      const pupil = seen * clamp((1.95 - Math.hypot(dot.x - x, dot.y - y)) / 0.8);
      whites.children[i]?.setAttribute('r', (size * clamp(1 - 2 * pupil)).toFixed(2));
      pupils.children[i]?.setAttribute('r', (size * clamp(2 * pupil - 1)).toFixed(2));
    });
    glint.setAttribute('r', (2.2 * clamp((open - 0.5) * 2)).toFixed(2));
    glint.setAttribute('transform', `translate(${((x - 0.6) * PITCH).toFixed(2)} ${((y - 0.6) * PITCH).toFixed(2)})`);
  }
}

type EyesProps = { state: State; moving?: Transfer['direction'] | null };

/**
 * The colon of the drive letter, as the eyes of a small robot. They sleep while the drive is not
 * mounted, look around while it mounts, then follow the pointer, or the files on their way.
 */
export function Eyes({ state, moving }: EyesProps) {
  const group = useRef<SVGGElement>(null);
  const pose = useRef({ open: OPEN[state], gaze: moving ? ROUTE : AHEAD });
  const busy = !!moving;

  useLayoutEffect(() => {
    const svg = group.current;
    if (!svg) return;
    const now = pose.current;
    const rest = busy ? ROUTE : AHEAD;
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) {
      pose.current = { open: OPEN[state], gaze: rest };
      draw(svg, OPEN[state], rest);
      return;
    }

    let aim = rest;
    let frame = 0;
    let before = 0;
    let blinkAt = -Infinity;
    let pointerAt = -Infinity;
    let timer = 0;

    // Runs only while something moves.
    const step = (time: number) => {
      const ease = 1 - Math.exp(-Math.min(50, time - before) / 80);
      before = time;
      if (state === 'mounting') aim = { x: REACH * Math.sin(time / 420), y: 0 };
      now.open += (OPEN[state] - now.open) * ease;
      now.gaze = {
        x: now.gaze.x + (aim.x - now.gaze.x) * ease,
        y: now.gaze.y + (aim.y - now.gaze.y) * ease,
      };
      const blink = clamp((time - blinkAt) / BLINK_MS);
      const lid = 1 - Math.sin(blink * Math.PI);
      draw(svg, Math.max(SHUT, now.open * lid), now.gaze);
      const settled =
        blink === 1 &&
        Math.abs(OPEN[state] - now.open) < 0.005 &&
        Math.hypot(aim.x - now.gaze.x, aim.y - now.gaze.y) < 0.005;
      frame = settled && state !== 'mounting' ? 0 : requestAnimationFrame(step);
    };
    const move = () => {
      if (frame) return;
      before = performance.now();
      frame = requestAnimationFrame(step);
    };

    const follow = (event: PointerEvent) => {
      const box = svg.getBoundingClientRect();
      const x = event.clientX - (box.x + box.width / 2);
      const y = event.clientY - (box.y + box.height / 2);
      const far = Math.hypot(x, y) || 1;
      const reach = REACH * Math.min(1, far / 140);
      aim = { x: (x / far) * reach, y: (y / far) * reach };
      pointerAt = performance.now();
      move();
    };
    const relax = () => {
      aim = rest;
      move();
    };
    /** Every few seconds: a blink, and a look around when the pointer has been still for a while. */
    const live = () => {
      timer = window.setTimeout(live, 2600 + Math.random() * 3200);
      if (document.hidden) return;
      blinkAt = performance.now();
      if (blinkAt - pointerAt > 4000) {
        const side = Math.random() * 2 - 1;
        aim = busy || Math.random() < 0.5 ? rest : { x: side * REACH, y: (Math.random() - 0.5) * 0.8 };
      }
      move();
    };

    draw(svg, now.open, now.gaze);
    move();
    if (state === 'mounted') {
      timer = window.setTimeout(live, 1800);
      window.addEventListener('pointermove', follow, { passive: true });
      document.documentElement.addEventListener('pointerleave', relax);
    }
    return () => {
      cancelAnimationFrame(frame);
      clearTimeout(timer);
      window.removeEventListener('pointermove', follow);
      document.documentElement.removeEventListener('pointerleave', relax);
    };
  }, [state, busy]);

  const dots = DOTS.map(({ x, y }) => <circle key={`${x} ${y}`} cx={x * PITCH} cy={y * PITCH} />);
  return (
    <g ref={group} className="halftone-eyes">
      {EYES.map(({ col, row, awake }) => (
        <g key={row} transform={`translate(${centre(col)} ${centre(row)})`}>
          <g className={state === 'unmounted' ? 'fill-(--dot-idle)' : awake}>{dots}</g>
          <g className="fill-(--pupil)">{dots}</g>
          <circle className="fill-white" />
        </g>
      ))}
    </g>
  );
}
