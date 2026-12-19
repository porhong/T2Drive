import { Button, Checkbox, Field, FieldLabel, Input, Spinner } from '@anantui/react';
import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { api, messageOf, type ChannelChoice, type ChatChoice, type Status } from './api';
import { count, ErrorText, Section, useAction } from './ui';

type Item = { id: string; title: string; note: string };

type PickerProps = {
  searchLabel: string;
  items: Item[];
  selected: Set<string>;
  disabled: boolean;
  onChange: (selected: Set<string>) => void;
};

/** A searchable list of checkboxes. The buttons above it act on what the search shows. */
function Picker({ searchLabel, items, selected, disabled, onChange }: PickerProps) {
  const searchId = useId();
  const [search, setSearch] = useState('');
  const wanted = search.trim().toLocaleLowerCase();
  const shown = items.filter((i) => i.title.toLocaleLowerCase().includes(wanted));
  const setAll = (on: boolean, ids: string[]) => {
    const next = new Set(selected);
    for (const id of ids) {
      if (on) next.add(id);
      else next.delete(id);
    }
    onChange(next);
  };
  const ids = shown.map((i) => i.id);

  return (
    <>
      <Field className="max-w-sm gap-1.5">
        <FieldLabel htmlFor={searchId} className="font-semibold">
          {searchLabel}
        </FieldLabel>
        <Input
          id={searchId}
          type="search"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
      </Field>
      <div className="picker-bar">
        <span className="hint" role="status">{`${selected.size} of ${items.length} selected`}</span>
        <Button
          variant="ghost"
          size="sm"
          disabled={disabled || ids.every((id) => selected.has(id))}
          onClick={() => setAll(true, ids)}
        >
          Select all
        </Button>
        <Button
          variant="ghost"
          size="sm"
          disabled={disabled || !ids.some((id) => selected.has(id))}
          onClick={() => setAll(false, ids)}
        >
          Select none
        </Button>
      </div>
      {shown.length === 0 ? (
        <p className="hint">Nothing matches that name.</p>
      ) : (
        <ul className="chats">
          {shown.map(({ id, title, note }) => (
            <li key={id}>
              <label>
                <Checkbox
                  checked={selected.has(id)}
                  disabled={disabled}
                  onCheckedChange={(checked) => setAll(checked, [id])}
                />
                <span className="flex-1 truncate" title={title}>
                  {title}
                </span>
                <span className="hint" title={note}>
                  {note}
                </span>
              </label>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

/**
 * A list to choose from. Shows what T2Drive knows at once, then looks in Telegram for more, which
 * can take minutes. `load` and `isOn` must not change between renders.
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

  useEffect(() => {
    void refresh(false)
      .then(() => refresh(true))
      .catch((e) => setError(messageOf(e)))
      .finally(() => setLooking(false));
  }, [refresh]);

  return { items, selected, setSelected, looking, error, refresh };
}

function Looking({ what }: { what: string }) {
  return (
    <p className="hint flex items-center gap-2" role="status">
      <Spinner aria-hidden="true" className="size-4 shrink-0" />
      {`Looking for more ${what}. Telegram can take a few minutes. You can already use this list.`}
    </p>
  );
}

// ---- Channels ----

function place(path: string | null): string {
  const folders = path?.split('/').slice(1, -1) ?? [];
  return folders.length > 0 ? `In ${folders.join(' \\ ')}` : '';
}

const onDrive = (channel: ChannelChoice) => channel.path !== null;

export function ChannelsTab({ status, uploading }: { status: Status; uploading: boolean }) {
  const choices = useChoices(api.channels, onDrive);
  const { items: channels, selected, setSelected, looking } = choices;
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
    () => channels.map((c) => ({ id: c.id, title: c.title, note: place(c.path) })),
    [channels],
  );

  return (
    <>
      <Section title="Channels on your drive">
        <p>
          Choose which of your private channels appear as folders. Channels you leave out stay in
          Telegram with all their files, and you can add them again at any time.
        </p>
        {looking && <Looking what="channels" />}
        {items.length === 0 ? (
          !looking &&
          !choices.error && (
            <p className="hint">You have no private channels yet. A new main folder gets one by itself.</p>
          )
        ) : (
          <Picker
            searchLabel="Find a channel"
            items={items}
            selected={selected}
            disabled={busy}
            onChange={(next) => {
              setSaved(false);
              setSelected(next);
            }}
          />
        )}
        <ErrorText>{error ?? choices.error}</ErrorText>
        <div className="actions">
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
            {busy && <Spinner aria-hidden="true" className="size-4 text-current" />}
            {busy ? 'Updating drive' : 'Update drive'}
          </Button>
          <span className="hint" role="status">
            {uploading
              ? 'Wait for uploads to finish first.'
              : changes.length > 0
                ? `${changes.join(', ')}.`
                : saved
                  ? 'Drive updated. Files in newly added channels appear as they are found.'
                  : ''}
          </span>
        </div>
      </Section>
      <Section title="Organize your folders">
        <ul className="facts">
          <li>
            {`Use File Explorer. On ${letter}: you can make folders inside folders, as deep as you like, and drag channel folders into them.`}
          </li>
          <li>A channel folder stays connected wherever you move it. New files keep arriving in it.</li>
          <li>Files you copy into a channel folder are posted in that channel, so its members can see them.</li>
          <li>
            Deleting on the drive deletes only what T2Drive uploaded. Files you posted yourself stay in
            the channel.
          </li>
        </ul>
      </Section>
    </>
  );
}

// ---- Imports ----

const KIND = { saved: 'Your own notes', channel: 'Channel', group: 'Group' };

const isImported = (chat: ChatChoice) => chat.selected;

export function ImportTab({ status }: { status: Status }) {
  const choices = useChoices(api.chats, isImported);
  const { items: chats, selected, setSelected, looking } = choices;
  const [saved, setSaved] = useState(false);
  const { busy, error, run } = useAction();

  const items = useMemo(
    () => chats.map((c) => ({ id: c.id, title: c.title, note: KIND[c.kind] })),
    [chats],
  );
  const minutes = status.settings.importEveryMinutes;

  return (
    <Section title="Import from chats">
      <p>
        Files from other chats can appear on your drive in the Telegram folder, sorted by type.
        Nothing is copied or uploaded again, and deleting them from the drive leaves the chat alone.
      </p>
      {looking && <Looking what="chats" />}
      {items.length > 0 && (
        <Picker
          searchLabel="Find a chat"
          items={items}
          selected={selected}
          disabled={busy}
          onChange={(next) => {
            setSaved(false);
            setSelected(next);
          }}
        />
      )}
      <ErrorText>{error ?? choices.error}</ErrorText>
      <div className="actions">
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
          {busy && <Spinner aria-hidden="true" className="size-4 text-current" />}
          {busy ? 'Saving' : 'Import selected chats'}
        </Button>
        <span className="hint" role="status">
          {saved
            ? 'Import started. New files appear in the Telegram folder.'
            : minutes
              ? `Checks for new files every ${count(minutes, 'minute')}.`
              : 'Checks for new files when you choose Sync now.'}
        </span>
      </div>
    </Section>
  );
}
