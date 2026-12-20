import {
  Pagination,
  PaginationContent,
  PaginationEllipsis,
  PaginationItem,
  PaginationLink,
  PaginationNext,
  PaginationPrevious,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@anantui/react';
import { useRef, useState } from 'react';
import { flushSync } from 'react-dom';

const SIZES = [10, 25, 50];
const SIZE_ITEMS = SIZES.map((value) => ({ value, label: String(value) }));

function savedSize(): number {
  const saved = Number(localStorage.getItem('rows'));
  return SIZES.includes(saved) ? saved : SIZES[0]!;
}

/** Splits a list into pages. `top` goes on what should be back in view when the page changes. */
export function usePages<T>(items: T[]) {
  const top = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState(savedSize);
  const [wanted, setWanted] = useState(1);
  const [motion, setMotion] = useState('');
  const last = Math.max(1, Math.ceil(items.length / size));
  // The list can get shorter at any time.
  const page = Math.min(wanted, last);
  const start = (page - 1) * size;

  /** Starts the new page at its first row, if that had been scrolled away. */
  const move = (change: () => void) => {
    flushSync(change);
    const scroller = top.current?.closest('.overflow-y-auto');
    if (!top.current || !scroller) return;
    const hidden = scroller.getBoundingClientRect().top - top.current.getBoundingClientRect().top;
    if (hidden > 0) scroller.scrollTop -= hidden + 16;
  };

  return {
    top,
    rows: items.slice(start, start + size),
    paged: last > 1,
    /** For the list itself: the key replays the motion, which comes from the side turned to. */
    turn: { key: `${page} ${size}`, motion },
    first: () => {
      setMotion('');
      setWanted(1);
    },
    pager: {
      total: items.length,
      start,
      size,
      page,
      last,
      onPage: (next: number) =>
        move(() => {
          setMotion(next > page ? 'animate-turn-next' : next < page ? 'animate-turn-back' : '');
          setWanted(next);
        }),
      onSize: (next: number) => {
        localStorage.setItem('rows', String(next));
        move(() => {
          setMotion('animate-appear');
          setSize(next);
          // Stay where the first row in view is.
          setWanted(Math.floor(start / next) + 1);
        });
      },
    },
  };
}

/** The pages to offer: always the first and last, and never more than seven places. */
function places(page: number, last: number): (number | string)[] {
  const run = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => from + i);
  if (last <= 7) return run(1, last);
  if (page <= 4) return [...run(1, 5), 'after', last];
  if (page >= last - 3) return [1, 'before', ...run(last - 4, last)];
  return [1, 'before', ...run(page - 1, page + 1), 'after', last];
}

type PagerProps = ReturnType<typeof usePages>['pager'] & {
  /** What the list holds, for screen readers. */
  label: string;
};

/**
 * Goes last in a card that clips with overflow-clip, where it stays in view while the list scrolls.
 * Short lists do not get one.
 */
export function Pager({ label, total, start, size, page, last, onPage, onSize }: PagerProps) {
  if (total <= SIZES[0]!) return null;
  const step = (to: number) => ({
    // Not `disabled`, which would drop the keyboard focus on the last page.
    'aria-disabled': to < 1 || to > last,
    onClick: () => {
      if (to >= 1 && to <= last) onPage(to);
    },
    render: <button type="button" />,
    className: 'aria-disabled:pointer-events-none aria-disabled:opacity-40',
  });

  return (
    <div className="@container sticky bottom-0 z-10 -mt-px border-t bg-inherit dark:border-white/8">
      <div className="flex min-h-12 items-center gap-4 px-5 py-2 text-[0.8125rem] text-muted-foreground">
        <span role="status" className="whitespace-nowrap tabular-nums">
          {`${(start + 1).toLocaleString()}–${Math.min(start + size, total).toLocaleString()} of ${total.toLocaleString()}`}
        </span>
        <div className="flex items-center gap-2">
          <span aria-hidden="true" className="hidden whitespace-nowrap @xl:inline">
            Rows per page
          </span>
          <Select
            items={SIZE_ITEMS}
            value={size}
            onValueChange={(next) => {
              if (next !== null) onSize(next);
            }}
          >
            <SelectTrigger
              aria-label="Rows per page"
              title="Rows per page"
              className="h-8 w-auto gap-1.5 rounded-md px-2.5 text-[0.8125rem]"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {SIZE_ITEMS.map((item) => (
                <SelectItem key={item.value} value={item.value}>
                  {item.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <Pagination aria-label={`Pages of ${label}`} className="mr-0 ml-auto w-auto">
          <PaginationContent className="gap-0.5">
            <PaginationItem>
              <PaginationPrevious {...step(page - 1)} />
            </PaginationItem>
            <PaginationItem className="px-1 whitespace-nowrap tabular-nums @lg:hidden">
              {`${page} of ${last}`}
            </PaginationItem>
            {places(page, last).map((place) => (
              <PaginationItem key={place} className="hidden @lg:block">
                {typeof place === 'number' ? (
                  <PaginationLink
                    aria-label={`Page ${place}`}
                    isActive={place === page}
                    onClick={() => onPage(place)}
                    render={<button type="button" />}
                    className="w-auto px-1.5 text-xs font-medium"
                  >
                    {place}
                  </PaginationLink>
                ) : (
                  <PaginationEllipsis />
                )}
              </PaginationItem>
            ))}
            <PaginationItem>
              <PaginationNext {...step(page + 1)} />
            </PaginationItem>
          </PaginationContent>
        </Pagination>
      </div>
    </div>
  );
}
