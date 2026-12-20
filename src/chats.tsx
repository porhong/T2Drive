import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
  Button,
  Card,
  Checkbox,
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
  Spinner,
} from '@anantui/react';
import { Search } from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api, messageOf, type ChannelChoice, type ChatChoice, type Status } from './api';
import { Pager, usePages } from './Pager';
import { Changing, count, ErrorText, Hint, Page, useAction, Working } from './ui';

type Item = { id: string; title: string; note: string; on: boolean };

type PickerProps = {
  searchLabel: string;
  /** What the items are called, such as channels. */
  what: string;
  /** What a newly ticked or unticked item will do. */
  adding: string;
  removing: string;
  items: Item[];
  selected: Set<string>;
  disabled: boolean;
  /** Telegram is being asked for more. */
  looking: boolean;
  onChange: (selected: Set<string>) => void;
};

/**
 * A searchable list of checkboxes, in pages. The first checkbox acts on the page in view, and the
 * buttons beside it on everything the search finds.
 */
function Picker({ searchLabel, what, adding, removing, items, selected, disabled, looking, onChange }: PickerProps) {
  const [search, setSearch] = useState('');
  const wanted = search.trim().toLocaleLowerCase();
  // What is already chosen comes first, so it is not lost on a later page.
  const ordered = useMemo(() => [...items].sort((a, b) => Number(b.on) - Number(a.on)), [items]);
  const found = ordered.filter((i) => i.title.toLocaleLowerCase().includes(wanted));
  const { top, rows, paged, turn, first, pager } = usePages(found);
  const ticked = rows.filter((i) => selected.has(i.id)).length;
  const tickedFound = found.filter((i) => selected.has(i.id)).length;
  const setAll = (on: boolean, changed: Item[]) => {
    const next = new Set(selected);
    for (const { id } of changed) {
      if (on) next.add(id);
      else next.delete(id);
    }
    onChange(next);
  };

  return (
    <Card ref={top} className="gap-0 overflow-clip py-0">
      <div className="p-3">
        <InputGroup>
          <InputGroupAddon>
            <Search aria-hidden="true" />
          </InputGroupAddon>
          <InputGroupInput
            type="search"
            aria-label={searchLabel}
            placeholder={searchLabel}
            value={search}
            onChange={(e) => {
              setSearch(e.target.value);
              first();
            }}
          />
          {looking && (
            <InputGroupAddon
              align="inline-end"
              role="status"
              title="Telegram can take a few minutes. You can already use this list."
              className="animate-appear text-[0.8125rem] font-normal"
            >
              <Spinner aria-hidden="true" className="size-4 text-info" />
              Looking for more
            </InputGroupAddon>
          )}
        </InputGroup>
      </div>
      <div className="flex min-h-10 items-center gap-1 border-y bg-muted/50 pr-3 pl-5 text-[0.8125rem] text-muted-foreground dark:border-white/8">
        <label className="flex flex-1 items-center gap-3 self-stretch">
          <Checkbox
            aria-label={`Select all ${paged ? 'on this page' : wanted ? 'that match' : what}`}
            checked={rows.length > 0 && ticked === rows.length}
            indeterminate={ticked > 0 && ticked < rows.length}
            disabled={disabled || rows.length === 0}
            onCheckedChange={(on) => setAll(on, rows)}
          />
          <span role="status">
            {`${items.filter((i) => selected.has(i.id)).length.toLocaleString()} of ${items.length.toLocaleString()} selected`}
          </span>
        </label>
        {paged && (
          <>
            <Button
              variant="ghost"
              size="xs"
              disabled={disabled || tickedFound === found.length}
              onClick={() => setAll(true, found)}
            >
              {`Select all ${found.length.toLocaleString()}${wanted ? ' found' : ''}`}
            </Button>
            <Button
              variant="ghost"
              size="xs"
              disabled={disabled || tickedFound === 0}
              onClick={() => setAll(false, found)}
            >
              Select none
            </Button>
          </>
        )}
      </div>
      {rows.length === 0 ? (
        <Hint className="px-5 py-4">Nothing matches that name.</Hint>
      ) : (
        <ul key={turn.key} className={`divide-y dark:divide-white/8 ${turn.motion}`}>
          {rows.map((item) => {
            const { id, title, note, on } = item;
            const ticking = selected.has(id);
            return (
              <li key={id}>
                <label className="flex min-h-11 items-center gap-3 px-5 py-2 text-sm transition-colors hover:bg-muted/50">
                  <Checkbox
                    checked={ticking}
                    disabled={disabled}
                    onCheckedChange={(checked) => setAll(checked, [item])}
                  />
                  <span className="flex-1 truncate font-medium" title={title}>
                    {title}
                  </span>
                  {ticking === on ? (
                    <span className="max-w-[45%] truncate text-[0.8125rem] text-muted-foreground" title={note}>
                      {note}
                    </span>
                  ) : (
                    <span
                      key={String(ticking)}
                      className="animate-appear text-[0.8125rem] font-medium text-accent-foreground"
                    >
                      {ticking ? adding : removing}
                    </span>
                  )}
                </label>
              </li>
            );
          })}
        </ul>
      )}
      <Pager label={what} {...pager} />
    </Card>
  );
}

/**
 * A list to choose from. Has what T2Drive knows before its page opens. `look` then asks Telegram
 * for more, which can take minutes. `load` and `isOn` must not change between renders.
 */
function useChoices<T extends { id: string }>(
  load: (fetch: boolean) => Promise<T[]>,
  isOn: (item: T) => boolean,
) {
  const [items, setItems] = useState<T[]>([]);
  const [selected, setSelected] = useState(new Set<string>());
  const [looking, setLooking] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const last = useRef(new Map<string, boolean>());

  const refresh = useCallback(
    async (fetch: boolean) => {
      const all = await load(fetch);
      const before = last.current;
      last.current = new Map(all.map((i) => [i.id, isOn(i)]));
      // Keep what was ticked by hand, except where the drive itself changed.
      const changed = all.filter((i) => (before.get(i.id) ?? false) !== isOn(i));
      setItems(all);
      setSelected((old) => {
        const next = new Set(old);
        for (const i of changed) {
          if (isOn(i)) next.add(i.id);
          else next.delete(i.id);
        }
        return next;
      });
    },
    [load, isOn],
  );

  // A problem here is shown when the page opens and asks again.
  useEffect(() => void refresh(false).catch(() => {}), [refresh]);

  const asking = useRef(false);
  const look = useCallback(() => {
    // Coming back to the page does not ask Telegram again while it is still answering.
    if (asking.current) return;
    asking.current = true;
    setLooking(true);
    void refresh(false)
      .then(() => refresh(true))
      .then(
        () => setError(null),
        (e) => setError(messageOf(e)),
      )
      .finally(() => {
        asking.current = false;
        setLooking(false);
      });
  }, [refresh]);

  return { items, selected, setSelected, looking, error, refresh, look };
}

export const useChannels = () => useChoices(api.channels, onDrive);
export const useChats = () => useChoices(api.chats, isImported);

/** In place of a list that has nothing in it yet. */
function Looking({ what }: { what: string }) {
  return (
    <div className="flex gap-2.5" role="status">
      <Spinner aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-info" />
      <Hint>{`Looking for ${what}. Telegram can take a few minutes.`}</Hint>
    </div>
  );
}

// ---- Channels ----

function place(path: string | null): string {
  const folders = path?.split('/').slice(1, -1) ?? [];
  return folders.length > 0 ? `In ${folders.join(' \\ ')}` : '';
}

const onDrive = (channel: ChannelChoice) => channel.path !== null;

type ChannelsPageProps = {
  status: Status;
  choices: ReturnType<typeof useChannels>;
  uploading: boolean;
};

export function ChannelsPage({ status, choices, uploading }: ChannelsPageProps) {
  const { items: channels, selected, setSelected, looking, look } = choices;
  useEffect(look, [look]);
  const [saved, setSaved] = useState(false);
  const { busy, error, run } = useAction();
  const letter = status.drive.letter ?? status.settings.letter;

  const show = channels.filter((c) => !onDrive(c) && selected.has(c.id));
  const hide = channels.filter((c) => onDrive(c) && !selected.has(c.id));
  const changes = [
    show.length > 0 && `${show.length} to add`,
    hide.length > 0 && `${hide.length} to hide`,
  ].filter(Boolean);
  const items = useMemo(
    () => channels.map((c) => ({ id: c.id, title: c.title, note: place(c.path), on: onDrive(c) })),
    [channels],
  );

  return (
    <Page
      title="Channels"
      intro="Choose which of your private channels appear as folders. Channels you leave out stay in Telegram with all their files, and you can add them again at any time. Files you copy into a channel folder are posted in that channel, so its members can see them."
      footer={
        <>
          <Button
            disabled={busy || uploading || changes.length === 0}
            onClick={async () => {
              const done = await run(async () => {
                await api.chooseChannels(show.map((c) => c.id), hide.map((c) => c.id));
                await choices.refresh(false);
              });
              setSaved(done);
            }}
          >
            <Working on={busy} />
            {busy ? 'Updating drive' : 'Update drive'}
          </Button>
          <Hint role="status" className="min-w-0 flex-1">
            <Changing>
              {uploading
                ? 'Wait for uploads to finish first.'
                : changes.length > 0
                  ? `${changes.join(', ')}.`
                  : saved
                    ? 'Drive updated. Files in newly added channels appear as they are found.'
                    : 'No changes to make.'}
            </Changing>
          </Hint>
        </>
      }
    >
      <div className="grid gap-4">
        <ErrorText>{error ?? choices.error}</ErrorText>
        {looking && items.length === 0 && <Looking what="channels" />}
        {items.length > 0 ? (
          <Picker
            searchLabel="Find a channel"
            what="channels"
            adding="Will be added"
            removing="Will be hidden"
            items={items}
            selected={selected}
            disabled={busy}
            looking={looking}
            onChange={(next) => {
              setSaved(false);
              setSelected(next);
            }}
          />
        ) : (
          !looking &&
          !choices.error && (
            <Card className="py-0">
              <Empty className="p-8! md:p-8!">
                <EmptyHeader className="gap-1">
                  <EmptyTitle className="text-sm">You have no private channels yet</EmptyTitle>
                  <EmptyDescription className="text-[0.8125rem]">
                    {`Make a folder on ${letter}: and it gets a channel by itself.`}
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            </Card>
          )
        )}
        <Card className="gap-0 px-5 py-0">
          <Accordion>
            <AccordionItem value="folders">
              <AccordionTrigger>How channel folders work</AccordionTrigger>
              <AccordionContent>
                <ul className="grid list-disc gap-1.5 pl-4">
                  <li>
                    Deleting on the drive deletes only what T2Drive uploaded. Files you posted yourself
                    stay in the channel.
                  </li>
                  <li>
                    {`In File Explorer, you can make folders inside folders on ${letter}:, as deep as you like, and drag channel folders into them.`}
                  </li>
                  <li>
                    A channel folder stays connected wherever you move it. New files keep arriving in it.
                  </li>
                </ul>
              </AccordionContent>
            </AccordionItem>
          </Accordion>
        </Card>
      </div>
    </Page>
  );
}

// ---- Imports ----

const KIND = { saved: 'Your own notes', channel: 'Channel', group: 'Group' };

const isImported = (chat: ChatChoice) => chat.selected;

type ImportPageProps = { status: Status; choices: ReturnType<typeof useChats> };

export function ImportPage({ status, choices }: ImportPageProps) {
  const { items: chats, selected, setSelected, looking, look } = choices;
  useEffect(look, [look]);
  const [saved, setSaved] = useState(false);
  const { busy, error, run } = useAction();

  const items = useMemo(
    () => chats.map((c) => ({ id: c.id, title: c.title, note: KIND[c.kind], on: c.selected })),
    [chats],
  );
  const minutes = status.settings.importEveryMinutes;
  const starting = chats.filter((c) => !c.selected && selected.has(c.id)).length;
  const stopping = chats.filter((c) => c.selected && !selected.has(c.id)).length;
  const changes = [starting > 0 && `${starting} to import`, stopping > 0 && `${stopping} to stop importing`]
    .filter(Boolean)
    .join(', ');

  return (
    <Page
      title="Import"
      intro="Files from other chats can appear on your drive in the Telegram folder, sorted by type. Nothing is copied or uploaded again, and deleting them from the drive leaves the chat alone."
      footer={
        <>
          <Button
            disabled={busy || items.length === 0}
            onClick={async () => {
              const done = await run(async () => {
                await api.setImports([...selected]);
                await choices.refresh(false);
              });
              setSaved(done);
            }}
          >
            <Working on={busy} />
            {busy ? 'Saving' : 'Import selected chats'}
          </Button>
          <Hint role="status" className="min-w-0 flex-1">
            <Changing>
              {changes
                ? `${changes}.`
                : saved
                  ? 'Import started. New files appear in the Telegram folder.'
                  : minutes
                    ? `Checks for new files every ${count(minutes, 'minute')}.`
                    : 'Checks for new files when you choose Sync now.'}
            </Changing>
          </Hint>
        </>
      }
    >
      <div className="grid gap-4">
        <ErrorText>{error ?? choices.error}</ErrorText>
        {looking && items.length === 0 && <Looking what="chats" />}
        {items.length > 0 && (
          <Picker
            searchLabel="Find a chat"
            what="chats"
            adding="Will be imported"
            removing="Will stop importing"
            items={items}
            selected={selected}
            disabled={busy}
            looking={looking}
            onChange={(next) => {
              setSaved(false);
              setSelected(next);
            }}
          />
        )}
      </div>
    </Page>
  );
}
