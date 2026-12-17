// The cross-project Open tasks screen (/tasks/open) and its task-detail overlay (/tasks/open/:id).
// The list stays mounted while the detail route comes and goes, so scroll position and focus survive.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';
import { AlertCircle, ArrowLeft, CircleDot, Loader2, RefreshCw } from 'lucide-react';
import { api } from '../api';
import { useBoard } from '../store';
import { subscribeChanges } from '../changeBus';
import { createRequestGate, isAbort } from '../requestGate';
import { withHidden } from '../fieldVisibility';
import { isOfflineView, useOfflineState } from '../offline';
import { countCards, isOpenTask, loadExtent, mergePage, mergeServerTask } from '../openTasks';
import { closeOpenTaskDetail, LIST_ENTRY_STATE, navigate, openTaskPath, projectPath, useOpenTasksRoute } from '../router';
import { DueChip } from './Due';
import { PriorityIcon } from './TaskCard';
import { TaskDetailSheet } from './TaskDetail';
import { Button, ColorDot } from './ui';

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

/** The detail of the task named by the URL, loaded on its own (independent of which list pages are loaded). */
function useTaskDetail(taskId, invalid) {
  const [view, setView] = useState(null);
  const gate = useMemo(() => createRequestGate(), []);
  const idRef = useRef(taskId);
  idRef.current = taskId;

  const load = useCallback(
    async ({ silent = false } = {}) => {
      const id = idRef.current;
      if (id == null) return;
      const { token, signal } = gate.begin();
      if (!silent) setView({ kind: 'loading', id });
      try {
        const { task, project, columns } = await api.taskDetail(id, signal);
        if (gate.isCurrent(token)) setView(isOpenTask(task, columns) ? { kind: 'task', task, project, columns } : { kind: 'unavailable', id });
      } catch (err) {
        if (isAbort(err) || !gate.isCurrent(token)) return;
        setView(err.status === 404 ? { kind: 'unavailable', id } : silent ? (v) => v : { kind: 'error', id, message: err.message });
      }
    },
    [gate]
  );

  useEffect(() => {
    if (taskId == null) {
      gate.cancel();
      setView(invalid ? { kind: 'unavailable', id: null } : null);
      return;
    }
    load();
    const off = subscribeChanges(() => load({ silent: true }));
    return () => (off(), gate.cancel());
  }, [taskId, invalid, load, gate]);

  return { view, setView, reload: load };
}

function Card({ card, onOpen, cardRef }) {
  return (
    <a
      ref={cardRef}
      href={openTaskPath(card.id)}
      onClick={(e) => {
        if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
        e.preventDefault();
        onOpen(card.id, e.currentTarget);
      }}
      className="group flex flex-col rounded-2xl border border-line bg-card p-4 text-left shadow-card transition hover:border-line-strong hover:shadow-lift focus-visible:outline-2 focus-visible:outline-accent"
    >
      <span className="line-clamp-2 text-[14px] leading-snug text-fg">{card.title}</span>
      <span className="mt-3 flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[12px] text-muted">
        <span className="inline-flex items-center gap-1.5" data-color={card.column?.color}>
          <ColorDot color={card.column?.color} />
          {card.column?.name}
          {card.column?.hidden && <span className="text-faint">(hidden)</span>}
        </span>
        <PriorityIcon priority={card.priority} />
        <DueChip dueAt={card.dueAt} hasTime={card.dueHasTime} />
      </span>
    </a>
  );
}

export default function OpenTasksPage() {
  const route = useOpenTasksRoute();
  const list = useOpenTaskList();
  const offlineState = useOfflineState();
  const { view, setView, reload } = useTaskDetail(route?.taskId ?? null, route?.invalid ?? false);
  const projects = useBoard((s) => s.projects);
  const readOnly = offlineState.offline;
  const lastCard = useRef(null);
  const heading = useRef(null);
  const pendingKeys = useRef(new Map()); // `${taskId}:${field}` -> write sequence
  const pendingVis = useRef(new Map()); // `${taskId}:${field}` -> desired hidden flag
  const writeSeq = useRef(0);

  /** Apply the server's task without discarding unrelated edits that are still in flight. */
  const applyServerTask = useCallback((task) => {
    setView((v) => {
      if (v?.kind !== 'task' || v.task.id !== task.id) return v;
      const prefix = `${task.id}:`;
      const fields = [...pendingKeys.current.keys()].filter((k) => k.startsWith(prefix)).map((k) => k.slice(prefix.length));
      let merged = mergeServerTask(v.task, task, fields);
      let hidden = merged.hiddenFields || [];
      for (const [k, desired] of pendingVis.current) {
        if (k.startsWith(prefix)) hidden = withHidden(hidden, k.slice(prefix.length), desired);
      }
      merged = { ...merged, hiddenFields: hidden };
      return { ...v, task: merged };
    });
  }, [setView]);

  useEffect(() => {
    document.title = 'Open tasks · Task Tracker';
    useBoard.getState().loadHome();
  }, []);

  const open = (id, el) => {
    lastCard.current = el;
    navigate(openTaskPath(id), { state: LIST_ENTRY_STATE });
  };

  /** After any successful write: the list and the open detail may both have changed. */
  const after = useCallback(() => {
    list.refresh();
    reload({ silent: true });
  }, [list, reload]);

  const caps = useMemo(() => {
    const id = route?.taskId;
    if (id == null) return null;
    const run = async (fn) => {
      try {
        return await fn();
      } catch (err) {
        toast.error(err.message);
        throw err;
      }
    };
    const apply = (task) => applyServerTask(task);
    return {
      async updateTask(patch) {
        const keys = Object.keys(patch);
        const seq = ++writeSeq.current;
        for (const k of keys) pendingKeys.current.set(`${id}:${k}`, seq);
        try {
          const task = await run(() => api.updateTask(id, patch));
          for (const k of keys) if (pendingKeys.current.get(`${id}:${k}`) === seq) pendingKeys.current.delete(`${id}:${k}`);
          apply(task);
          list.refresh();
          return task;
        } catch (err) {
          for (const k of keys) if (pendingKeys.current.get(`${id}:${k}`) === seq) pendingKeys.current.delete(`${id}:${k}`);
          throw err;
        }
      },
      moveToColumn: (columnId) => run(() => api.moveTask(id, columnId, 0)).then(after),
      startTimer: () => run(() => api.startTimer(id)).then(apply),
      stopTimer: () => run(() => api.stopTimer(id)).then(apply),
      addSubtask: (title) => run(() => api.addSubtask(id, title)).then(() => reload({ silent: true })),
      updateSubtask: (sid, patch) => run(() => api.updateSubtask(sid, patch)).then(() => reload({ silent: true })),
      reorderSubtask: (sid, index) => run(() => api.updateSubtask(sid, { index })).then(() => reload({ silent: true })),
      deleteSubtask: (sid) => run(() => api.deleteSubtask(sid)).then(() => reload({ silent: true })),
      async archive() {
        await run(() => api.updateTask(id, { archived: true }));
        toast(`Archived “${view?.task?.title ?? 'task'}”`);
        list.refresh();
        closeOpenTaskDetail();
      },
      async remove() {
        await run(() => api.deleteTask(id));
        list.refresh();
        closeOpenTaskDetail();
      },
      async moveToProject(projectId) {
        await run(() => api.moveTaskToProject(id, projectId));
        useBoard.getState().loadHome();
        after();
      },
      async setFieldHidden(field, hidden) {
        const wasHidden = !!view?.task?.hiddenFields?.includes(field);
        const key = `${id}:${field}`;
        pendingVis.current.set(key, hidden);
        setView((v) => (v?.kind === 'task' ? { ...v, task: { ...v.task, hiddenFields: withHidden(v.task.hiddenFields, field, hidden) } } : v));
        try {
          const task = await api.setFieldVisibility(id, field, hidden);
          if (pendingVis.current.get(key) === hidden) pendingVis.current.delete(key);
          apply(task);
        } catch (err) {
          if (pendingVis.current.get(key) === hidden) pendingVis.current.delete(key);
          setView((v) => (v?.kind === 'task' ? { ...v, task: { ...v.task, hiddenFields: withHidden(v.task.hiddenFields, field, wasHidden) } } : v));
          toast.error(`Couldn’t change whether this field is hidden: ${err.message}`);
          throw err;
        }
      },
      refreshProjects: () => useBoard.getState().loadHome(),
      refreshTags: () => useBoard.getState().refreshTags(),
      refreshTask: () => reload({ silent: true }),
    };
  }, [route?.taskId, view?.task?.title, view?.task?.hiddenFields, list, after, reload, setView, applyServerTask]);

  const total = countCards(list.groups);
  const detailView =
    view?.kind === 'unavailable' ? { ...view, onBack: closeOpenTaskDetail, backLabel: 'Back to open tasks' } : view?.kind === 'error' ? { ...view, onRetry: () => reload() } : view;

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto max-w-[1240px] px-4 pb-16 sm:px-10">
        <header className="flex items-center gap-3 py-4 sm:py-5">
          <Button variant="ghost" onClick={() => navigate('/')} aria-label="Back to home">
            <ArrowLeft className="size-4" /> <span className="hidden sm:inline">Home</span>
          </Button>
          <h1 ref={heading} tabIndex={-1} className="font-display flex min-w-0 items-center gap-2 text-[22px] text-fg outline-none">
            <CircleDot className="size-5 shrink-0 text-accent" /> <span className="truncate">Open tasks</span>
          </h1>
          {list.status === 'ready' && <span className="text-[13px] tabular-nums text-muted">{total}{list.nextCursor ? '+' : ''}</span>}
        </header>

        {list.status === 'loading' && (
          <div role="status" className="flex items-center gap-2 py-16 text-[14px] text-muted">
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
            <section key={g.project.id} className="mt-8 first:mt-2" aria-label={g.project.name} data-color={g.project.color}>
              <button
                type="button"
                onClick={() => navigate(projectPath(g.project.id))}
                className="mb-3 flex max-w-full items-center gap-2 rounded-lg text-[15px] font-medium text-fg hover:text-accent"
              >
                <span className="text-[16px] leading-none">{g.project.icon}</span>
                <span className="truncate">{g.project.name}</span>
                <span className="text-[12px] font-normal tabular-nums text-faint">{g.cards.length}</span>
              </button>
              <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
                {g.cards.map((c) => (
                  <Card key={c.id} card={c} onOpen={open} />
                ))}
              </div>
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

      <TaskDetailSheet
        open={route?.taskId != null || !!route?.invalid}
        onClose={closeOpenTaskDetail}
        view={detailView}
        caps={caps}
        projects={projects}
        readOnly={readOnly}
        onCloseAutoFocus={(e) => {
          e.preventDefault();
          (lastCard.current?.isConnected ? lastCard.current : heading.current)?.focus();
        }}
      />
    </div>
  );
}
