import { useEffect, useId, useState } from 'react';
import type { Status, Transfer } from './api';
import { centre, Eyes, PITCH } from './Eyes';

const COLS = 46;
const ROWS = 34;
const WIDTH = COLS * PITCH;
const HEIGHT = ROWS * PITCH;
/** The part of the field the letter is fitted into. The eyes are to the right of it. */
const BOX = { x: 112, y: 52, width: 160, height: 168 };
const FONT = '600 100px "Inter Variable"';

type Cell = { x: number; y: number };
type Dots = { letter: string; route: Cell[] };

/** Draws the letter once, then turns how much ink each cell has into the size of its dot. */
function sample(letter: string): Dots | null {
  const canvas = document.createElement('canvas');
  canvas.width = WIDTH;
  canvas.height = HEIGHT;
  const pen = canvas.getContext('2d', { willReadFrequently: true });
  if (!pen) return null;
  pen.font = FONT;
  const size = pen.measureText(letter);
  const left = -size.actualBoundingBoxLeft;
  const inkWidth = size.actualBoundingBoxRight - left;
  const inkHeight = size.actualBoundingBoxAscent;
  const scale = Math.min(BOX.width / inkWidth, BOX.height / inkHeight);
  pen.translate(
    BOX.x + BOX.width - inkWidth * scale,
    BOX.y + (BOX.height + inkHeight * scale) / 2,
  );
  pen.scale(scale, scale);
  pen.fillText(letter, -left, 0);

  const { data } = pen.getImageData(0, 0, WIDTH, HEIGHT);
  let path = '';
  const first: number[] = [];
  for (let row = 0; row < ROWS; row += 1) {
    for (let col = 0; col < COLS; col += 1) {
      let ink = 0;
      for (let y = row * PITCH; y < (row + 1) * PITCH; y += 1) {
        for (let x = col * PITCH; x < (col + 1) * PITCH; x += 1) ink += data[(y * WIDTH + x) * 4 + 3]!;
      }
      ink /= PITCH * PITCH * 255;
      if (ink < 0.12) continue;
      first[row] ??= col;
      const r = Math.round(Math.sqrt(ink) * 34) / 10;
      path += `M${centre(col) - r} ${centre(row)}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0`;
    }
  }

  // Along the bottom, up at an angle, then across to the letter.
  const route: Cell[] = [];
  const low = ROWS - 5;
  const high = ROWS - 11;
  const bend = 8;
  const end = first[high] ?? 24;
  for (let col = 2, row = low; col < end; col += 1) {
    route.push({ x: centre(col), y: centre(row) });
    if (col >= bend && row > high) row -= 1;
  }
  return { letter: path, route };
}

/** Letters drawn before, so the Drive page has its letter from the first moment. */
const drawn = new Map<string, Dots>();

type HalftoneProps = {
  /** Without a letter, only the field of dots is drawn. */
  letter: string | null;
  state?: Status['drive']['state'];
  moving?: Transfer['direction'] | null;
  className?: string;
};

/** The drive letter as a halftone print: gray until Windows has the drive, then in color. */
export function Halftone({ letter, state, moving, className }: HalftoneProps) {
  const id = useId();
  const [dots, setDots] = useState(() => (letter && drawn.get(letter)) || null);

  useEffect(() => {
    if (!letter) return;
    let stopped = false;
    const draw = () => {
      if (stopped) return;
      const next = drawn.get(letter) ?? sample(letter);
      if (next) drawn.set(letter, next);
      setDots(next);
    };
    // Without the font, the next one in line is drawn instead.
    document.fonts.load(FONT, letter).then(draw, draw);
    return () => {
      stopped = true;
    };
  }, [letter]);

  return (
    <svg
      aria-hidden="true"
      viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
      width={WIDTH}
      height={HEIGHT}
      data-state={state}
      className={className}
    >
      <defs>
        <pattern id={`${id}-field`} width={PITCH} height={PITCH} patternUnits="userSpaceOnUse">
          <circle cx={PITCH / 2} cy={PITCH / 2} r="0.8" className="fill-(--dot)" />
        </pattern>
        <linearGradient id={`${id}-live`} gradientUnits="userSpaceOnUse" x1="0" x2="0" y1={BOX.y} y2={BOX.y + BOX.height}>
          <stop offset="0.1" className="[stop-color:var(--dot-top)]" />
          <stop offset="0.9" className="[stop-color:var(--dot-bottom)]" />
        </linearGradient>
      </defs>
      <rect width={WIDTH} height={HEIGHT} fill={`url(#${id}-field)`} />
      {letter && dots && (
        <>
          <path d={dots.letter} className="fill-(--dot-idle)" />
          <path d={dots.letter} fill={`url(#${id}-live)`} className="halftone-live" />
          <Eyes state={state ?? 'unmounted'} moving={moving} />
          {moving && (
            <g className="halftone-route">
              {dots.route.map(({ x, y }, i) => (
                <circle
                  key={x}
                  cx={x}
                  cy={y}
                  r="2.6"
                  style={{
                    animationDelay: `${(moving === 'upload' ? i : dots.route.length - i) * 60 - 1600}ms`,
                  }}
                />
              ))}
            </g>
          )}
        </>
      )}
    </svg>
  );
}
