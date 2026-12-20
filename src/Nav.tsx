import {
  Badge,
  Button,
  Kbd,
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  StatusDot,
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from '@anantui/react';
import { FolderOpen, HardDrive, Hash, Import, LockKeyhole, PanelLeft, Settings } from 'lucide-react';
import { useCallback, useEffect, useState } from 'react';
import { api, type Status, type Transfer } from './api';
import { BAR, Brand } from './TitleBar';
import { Changing, count } from './ui';

const PAGES = [
  { id: 'drive', label: 'Drive', Icon: HardDrive },
  { id: 'channels', label: 'Channels', Icon: Hash },
  { id: 'import', label: 'Import', Icon: Import },
  { id: 'encryption', label: 'Encryption', Icon: LockKeyhole },
  { id: 'settings', label: 'Settings', Icon: Settings },
] as const;

export type PageId = (typeof PAGES)[number]['id'];

type NavProps = {
  page: PageId;
  onPage: (page: PageId) => void;
  status: Status;
  /** What syncing is doing, if anything. */
  activity: string | null;
  transfers: Transfer[];
};

/** Whether only the icons are shown. Remembered on this computer. */
function useCollapsed() {
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem('sidebar') === 'collapsed');
  const toggle = useCallback(() => setCollapsed((was) => !was), []);

  useEffect(() => localStorage.setItem('sidebar', collapsed ? 'collapsed' : 'expanded'), [collapsed]);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!event.ctrlKey || event.altKey || event.shiftKey || event.key.toLowerCase() !== 'b') return;
      event.preventDefault();
      if (!event.repeat) toggle();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [toggle]);

  return { collapsed, toggle };
}

type DriveStatusProps = Omit<NavProps, 'onPage'> & { collapsed: boolean; onOpen: () => void };

/** The drive and what it is doing, in view on every page. */
function DriveStatus({ page, status, activity, transfers, collapsed, onOpen }: DriveStatusProps) {
  const { drive, settings, sync } = status;
  const letter = drive.letter ?? settings.letter;
  const uploads = transfers.filter((t) => t.direction === 'upload').length;
  const { tone, text } = {
    mounted: { tone: 'success', text: `Drive ${letter}: is ready` } as const,
    mounting: { tone: 'info', text: `Mounting drive ${letter}:` } as const,
    unmounted: {
      tone: drive.error ? 'destructive' : 'neutral',
      text: `Drive ${letter}: is not mounted`,
    } as const,
  }[drive.state];
  const doing =
    uploads > 0
      ? `Uploading ${count(uploads, 'file')}`
      : transfers.length > 0
        ? `Downloading ${count(transfers.length, 'file')}`
        : (activity ?? (sync.error ? 'Could not sync' : null));
  // Still there while its line closes.
  const [lastDoing, setLastDoing] = useState(doing);
  if (doing && doing !== lastDoing) setLastDoing(doing);
  const dot = <StatusDot tone={tone} pulse={drive.state === 'mounting'} />;

  if (collapsed) {
    return (
      <Tooltip>
        <TooltipTrigger
          render={
            <Button
              variant="ghost"
              size="icon-sm"
              className="my-0.5"
              aria-label={doing ? `${text}. ${doing}` : text}
              onClick={onOpen}
            />
          }
        >
          {dot}
        </TooltipTrigger>
        <TooltipContent side="right">
          <p className="font-medium text-foreground">{text}</p>
          {doing && <p>{doing}</p>}
        </TooltipContent>
      </Tooltip>
    );
  }

  return (
    <div className="flex min-h-9 animate-appear items-center gap-2.5 pl-2 text-[0.8125rem]/4.5">
      <div className="min-w-0 flex-1 whitespace-nowrap">
        <div className="flex items-center gap-2.5">
          {dot}
          <p className="min-w-0 flex-1 font-medium">
            <Changing className="truncate">{text}</Changing>
          </p>
        </div>
        {/* Opens and closes, so the line above slides instead of jumping. */}
        <div
          aria-hidden={!doing}
          className={`grid pl-4.5 text-muted-foreground transition-[grid-template-rows,opacity] duration-(--duration-moderate) ease-out-quint ${doing ? 'grid-rows-[1fr]' : 'grid-rows-[0fr] opacity-0'}`}
        >
          <p className="min-h-0 min-w-0 overflow-hidden" title={doing ?? undefined}>
            {lastDoing && <Changing className="truncate">{lastDoing}</Changing>}
          </p>
        </div>
      </div>
      {page !== 'drive' && drive.state === 'mounted' && (
        <Button
          variant="ghost"
          size="icon-sm"
          aria-label="Open drive"
          title="Open drive"
          onClick={() => void api.openDrive().catch(() => {})}
        >
          <FolderOpen aria-hidden="true" />
        </Button>
      )}
    </div>
  );
}

/**
 * The sidebar, which can shrink to its icons. AnantUI's own way of collapsing hides it completely
 * in windows under 1024 px, and T2Drive's usually is.
 */
export function Nav({ page, onPage, status, activity, transfers }: NavProps) {
  const { collapsed, toggle } = useCollapsed();
  const action = collapsed ? 'Expand sidebar' : 'Collapse sidebar';

  return (
    <TooltipProvider>
      <Sidebar
        collapsible="none"
        data-collapsible={collapsed ? 'icon' : ''}
        // 49 px: an icon button, the space around it and the border. Icons stay where they are.
        className="group w-54 shrink-0 overflow-hidden border-r transition-[width] duration-(--duration-moderate) ease-drawer data-[collapsible=icon]:w-12.25"
      >
        <SidebarHeader
          data-tauri-drag-region="deep"
          className={`${BAR} relative flex-row items-center py-0`}
        >
          <div
            aria-hidden={collapsed}
            className="transition-opacity duration-(--duration-fast) group-data-[collapsible=icon]:opacity-0"
          >
            <Brand />
          </div>
          <Tooltip>
            <TooltipTrigger
              render={
                <Button
                  variant="ghost"
                  size="icon-sm"
                  // Follows the edge of the sidebar while that moves.
                  className="absolute right-2"
                  aria-label={action}
                  aria-expanded={!collapsed}
                  aria-keyshortcuts="Control+B"
                  onClick={toggle}
                />
              }
            >
              <PanelLeft aria-hidden="true" />
            </TooltipTrigger>
            <TooltipContent side="right" className="flex items-center gap-2">
              {action} <Kbd>Ctrl+B</Kbd>
            </TooltipContent>
          </Tooltip>
        </SidebarHeader>
        <SidebarContent>
          <SidebarGroup>
            <nav aria-label="T2Drive" className="relative">
              {/* Slides to the open page, in place of AnantUI's highlight on each button. */}
              <span
                aria-hidden="true"
                data-slot="nav-highlight"
                className="absolute inset-x-0 top-0 h-8 rounded-md bg-sidebar-accent transition-[translate] duration-(--duration-spring-snappy) ease-spring-snappy"
                // Each button is 2rem high, with 0.25rem between them.
                style={{ translate: `0 ${PAGES.findIndex(({ id }) => id === page) * 2.25}rem` }}
              />
              <SidebarMenu>
                {PAGES.map(({ id, label, Icon }) => {
                  const locked = id === 'encryption' && status.encryption === 'locked';
                  return (
                    <SidebarMenuItem key={id}>
                      <Tooltip disabled={!collapsed}>
                        <TooltipTrigger
                          render={
                            <SidebarMenuButton
                              id={`page-${id}`}
                              isActive={page === id}
                              className="before:hidden"
                              onClick={() => onPage(id)}
                            />
                          }
                        >
                          <Icon aria-hidden="true" />
                          <span className="flex-1">{label}</span>
                          {locked && (
                            <Badge variant="destructive" className="px-1.5! py-0!">
                              Locked
                            </Badge>
                          )}
                        </TooltipTrigger>
                        <TooltipContent side="right">
                          {locked ? `${label}, locked` : label}
                        </TooltipContent>
                      </Tooltip>
                      {locked && collapsed && (
                        <StatusDot tone="destructive" className="pointer-events-none absolute top-1 left-5.5" />
                      )}
                    </SidebarMenuItem>
                  );
                })}
              </SidebarMenu>
            </nav>
          </SidebarGroup>
        </SidebarContent>
        <SidebarFooter className="border-t px-2 py-3">
          <DriveStatus
            page={page}
            status={status}
            activity={activity}
            transfers={transfers}
            collapsed={collapsed}
            onOpen={() => onPage('drive')}
          />
        </SidebarFooter>
      </Sidebar>
    </TooltipProvider>
  );
}
