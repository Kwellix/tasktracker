// The List tab's all-projects scope: open tasks across every active project, grouped by project.
// Lives inside the project screen shell so the TopBar, project switcher and detail overlay stay shared.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';
import { AlertCircle, Loader2, RefreshCw } from 'lucide-react';
import { api } from '../api';
import { useBoard } from '../store';
import { subscribeChanges } from '../changeBus';
import { createRequestGate, isAbort } from '../requestGate';
import { isOfflineView, useOfflineState } from '../offline';
import { countCards, loadExtent, mergePage } from '../openTasks';
import { LIST_ENTRY_STATE, navigate, openTaskPath, projectPath, useOpenTasksRoute } from '../router';
import { DueChip } from './Due';
import { PriorityIcon } from './TaskCard';
import { OpenTaskDetail } from './OpenTaskDetail';
import { Button, ColorDot, cx } from './ui';

const PAGE = 50;

/** Fetch and hold the paged list; `refresh` re-reads the extent already loaded and drops stale responses. */
function useOpenTaskList() {
  const [state, setState] = useState({ groups: [], nextCursor: null, status: 'loading', error: null, loadingMore: false });
  const gate = useMemo(() => createRequestGate(), []);
  const stateRef = useRef(state);
  stateRef.current = state;
  const groupsRef = { get current() { return stateRef.current.groups; } };

  const refresh = useCallback(
    async ({ initial = false } = {}) => {
      const { token, signal } = gate.begin();
      setState((s) => ({ ...s, ...(initial ? { status: 'loading', error: null } : {}), loadingMore: false }));
      try {
        const wanted = Math.max(PAGE, countCards(groupsRef.current));
        let pagesLoaded = 0;
        // Re-read the extent the user already scrolled through (with one page of headroom).
        const { groups, nextCursor } = await loadExtent(
          async (cursor) => {
            try {
              const page = await api.openTasks({ cursor, limit: PAGE, signal });
              pagesLoaded += 1;
              return page;
            } catch (err) {
              // Offline: show the pages that were saved; an unvisited later page is not an error.
              if (pagesLoaded > 0 && isOfflineView()) return { groups: [], nextCursor: null };
              throw err;
            }
          },
          wanted,
          { maxPages: Math.max(12, Math.ceil(wanted / PAGE) + 1) }
        );
        if (gate.isCurrent(token)) setState({ groups, nextCursor, status: 'ready', error: null, loadingMore: false });
      } catch (err) {
        if (isAbort(err) || !gate.isCurrent(token)) return;
        setState((s) =>
          s.status === 'ready' ? { ...s, loadingMore: false } : { ...s, status: 'error', error: err.message, loadingMore: false }
        );
        if (!initial) toast.error(`Could not refresh open tasks: ${err.message}`);
      }
    },
    [gate]
  );

  const loadMore = useCallback(async () => {
    const cursor = stateRef.current.nextCursor;
    if (!cursor) return;
    const { token, signal } = gate.begin();
    setState((s) => ({ ...s, loadingMore: true }));
    try {
      const page = await api.openTasks({ cursor, limit: PAGE, signal });
      if (gate.isCurrent(token)) setState((s) => ({ ...s, groups: mergePage(s.groups, page.groups), nextCursor: page.nextCursor ?? null, loadingMore: false }));
    } catch (err) {
      if (isAbort(err) || !gate.isCurrent(token)) return;
      setState((s) => ({ ...s, loadingMore: false }));
      toast.error(`Could not load more tasks: ${err.message}`);
    }
  }, [gate]);

  useEffect(() => {
    refresh({ initial: true });
    const off = subscribeChanges(() => refresh());
    return () => (off(), gate.cancel());
  }, [refresh, gate]);

  return { ...state, refresh, loadMore };
}

function OpenTaskRow({ card, onOpen }) {
  return (
    <a
      href={openTaskPath(card.id)}
      onClick={(e) => {
        if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
        e.preventDefault();
        onOpen(card.id, e.currentTarget);
      }}
      className="flex w-full items-center gap-3 px-4 py-3 text-left transition-colors hover:bg-hover focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
    >
      <PriorityIcon priority={card.priority} />
      <span className="min-w-0 flex-1 truncate text-[14px] text-fg">{card.title}</span>
      <span className="hidden shrink-0 items-center gap-1.5 text-[12px] text-muted sm:inline-flex" data-color={card.column?.color} title={card.column?.hidden ? `${card.column?.name} (hidden column)` : card.column?.name}>
        <ColorDot color={card.column?.color} />
        <span className="truncate">{card.column?.name}{card.column?.hidden ? ' (hidden)' : ''}</span>
      </span>
      <DueChip dueAt={card.dueAt} hasTime={card.dueHasTime} />
    </a>
  );
}

export function AllProjectsList() {
  const route = useOpenTasksRoute();
  const list = useOpenTaskList();
  const offlineState = useOfflineState();
  const projects = useBoard((s) => s.projects);
  const lastCard = useRef(null);
  const readOnly = offlineState.offline;
  const total = countCards(list.groups);

  const open = useCallback((id, el) => {
    lastCard.current = el;
    navigate(openTaskPath(id), { state: LIST_ENTRY_STATE });
  }, []);

  return (
    <div className="h-full overflow-y-auto px-6 pb-10 pt-1">
      <div className="mx-auto max-w-[900px]">
        {list.status === 'loading' && (
          <div role="status" className="flex items-center gap-2 py-12 text-[14px] text-muted">
            <Loader2 className="size-4 animate-spin" /> Loading open tasks…
          </div>
        )}

        {list.status === 'error' && (
          <div role="alert" className="flex flex-col items-start gap-3 rounded-2xl border border-line bg-card px-5 py-5 text-[14px]">
            <span className="flex items-center gap-2 text-danger">
              <AlertCircle className="size-4" /> Couldn’t load open tasks: {list.error}
            </span>
            <Button onClick={() => list.refresh({ initial: true })}>
              <RefreshCw className="size-4" /> Try again
            </Button>
          </div>
        )}

        {list.status === 'ready' && total === 0 && (
          <div className="rounded-2xl border border-line bg-card/60 px-5 py-8 text-center text-[14px] text-muted">
            No open tasks. Everything is done, or nothing has been planned yet.
          </div>
        )}

        {list.status === 'ready' &&
          list.groups.map((g) => (
            <section key={g.project.id} aria-label={g.project.name} className="mt-6 first:mt-2">
              <button
                type="button"
                onClick={() => navigate(projectPath(g.project.id))}
                className="mb-2 flex max-w-full items-center gap-2 rounded-lg text-[15px] font-medium text-fg hover:text-accent"
              >
                <span className="text-[16px] leading-none">{g.project.icon}</span>
                <span className="truncate">{g.project.name}</span>
                <span className="text-[12px] font-normal tabular-nums text-faint">{g.cards.length}</span>
              </button>
              <ul className="overflow-hidden rounded-2xl border border-line bg-card shadow-card">
                {g.cards.map((card, i) => (
                  <li key={card.id} className={cx(i > 0 && 'border-t border-line')}>
                    <OpenTaskRow card={card} onOpen={open} />
                  </li>
                ))}
              </ul>
            </section>
          ))}

        {list.status === 'ready' && list.nextCursor && (
          <div className="mt-8 flex justify-center">
            <Button onClick={list.loadMore} disabled={list.loadingMore}>
              {list.loadingMore ? <Loader2 className="size-4 animate-spin" /> : null} Load more
            </Button>
          </div>
        )}
      </div>

      <OpenTaskDetail route={route} listRefresh={list.refresh} projects={projects} readOnly={readOnly} lastCardRef={lastCard} />
    </div>
  );
}
