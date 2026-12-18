import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Toaster, toast } from 'sonner';
import { subscribe } from './api';
import { useBoard } from './store';
import { Board } from './components/Board';
import { BoardList } from './components/BoardList';
import { TopBar } from './components/TopBar';
import { TaskSheet } from './components/TaskSheet';
import { ArchiveSheet } from './components/ArchiveSheet';
import { ChatSheet } from './components/Chat';
import { BoardTimeline } from './components/TimelineViews';
import { CalendarPage, CalendarView } from './components/Calendar';
import { useCalendar } from './calendar';
import { cx, TipProvider } from './components/ui';
import Home from './components/Home';
import { AllProjectsList } from './components/AllProjectsList';
import { AllProjectsTimeline } from './components/TimelineViews';
import { OpenTaskDetail } from './components/OpenTaskDetail';
import { useAllProjectsRoute, useCalendarRoute, useProjectRoute } from './router';
import { applyUpdate, registerSW, showReminderFallback, syncThemeColor, useUpdateReady } from './pwa';
import { useOfflineState } from './offline';
import { isDarkTheme } from './themes';

const isTyping = (el) => el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable);

export default function App() {
  const loaded = useBoard((s) => s.loaded);
  const switching = useBoard((s) => s.switching);
  const theme = useBoard((s) => s.theme);
  const project = useBoard((s) => s.project);
  const view = useBoard((s) => s.view);
  const [archiveOpen, setArchiveOpen] = useState(false);
  const searchRef = useRef(null);
  const offline = useOfflineState();
  const updateReady = useUpdateReady();
  const routeProjectId = useProjectRoute();
  const onCalendar = useCalendarRoute();
  const onAllProjects = useAllProjectsRoute();
  const storeProjectId = onAllProjects ? 'all' : routeProjectId;
  const onHome = storeProjectId == null && !onCalendar;

  // the URL decides what is on screen; "?task=12" on a project (from a reminder) opens that task.
  // On /p/all the query stays in place because it is the detail overlay's own route.
  // Layout effect: project switches clear the old board before the browser paints the new route.
  useLayoutEffect(() => {
    const task = Number(new URLSearchParams(location.search).get('task'));
    if (!onAllProjects && task) {
      useBoard.setState({ pendingSelect: task });
      history.replaceState(null, '', location.pathname);
    }
    useBoard.getState().openProject(storeProjectId);
    setArchiveOpen(false);
  }, [storeProjectId]);

  useEffect(() => {
    if (onAllProjects) document.title = 'All projects · Task Tracker';
    else if (project) document.title = `${project.name} · Task Tracker`;
  }, [project, onAllProjects]);

  useEffect(() => {
    registerSW();
  }, []);

  useEffect(() => {
    if (!updateReady) return;
    // never reload on our own: the current page stays usable until the user chooses Reload
    toast('A new version is available', {
      id: 'tt-update',
      duration: Infinity,
      action: { label: 'Reload', onClick: () => applyUpdate() },
    });
  }, [updateReady]);

  useEffect(() => {
    const { load } = useBoard.getState();
    let t;
    // debounce bursts of external changes (e.g. an agent doing several edits)
    syncThemeColor();
    return subscribe(
      () => {
        clearTimeout(t);
        t = setTimeout(() => (load(), useCalendar.getState().refresh()), 120);
      },
      (reminder) => showReminderFallback(reminder)
    );
  }, []);

  useEffect(() => {
    const onKey = (e) => {
      if (e.metaKey || e.ctrlKey || e.altKey || isTyping(document.activeElement)) return;
      const s = useBoard.getState();
      if (s.switching || onCalendar || s.selectedId != null || archiveOpen || document.querySelector('[role=dialog]')) return;
      if (onHome) {
        if (e.key === 'n' || e.key === 'N') {
          e.preventDefault();
          useBoard.setState({ newProjectOpen: true });
        }
        return;
      }
      if (onAllProjects && (e.key === 'n' || e.key === 'N')) return;
      if (e.key === 'n' || e.key === 'N') {
        e.preventDefault();
        const col = s.columns.find((c) => !c.hidden && !c.isDone) || s.columns.find((c) => !c.hidden);
        if (s.view !== 'board') s.setView('board');
        if (col) s.setQuickAdd(col.id);
      } else if (e.key === '/') {
        e.preventDefault();
        searchRef.current?.focus();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [archiveOpen, onHome, onCalendar, onAllProjects]);

  const dark = isDarkTheme(theme);

  const main = onCalendar ? (
        <CalendarPage />
      ) : onHome ? (
        <Home />
      ) : (
        <>
          <div className={cx('flex h-full flex-col', switching && 'pointer-events-none')} aria-busy={switching || undefined}>
            <TopBar ref={searchRef} onOpenArchive={() => setArchiveOpen(true)} />
            <main className="min-h-0 flex-1">
              {!loaded ? (
                view === 'list' ? (
                  <ListSkeleton allProjects={onAllProjects} />
                ) : view === 'timeline' ? (
                  <TimelineSkeleton />
                ) : view === 'calendar' ? (
                  <CalendarSkeleton />
                ) : (
                  <BoardSkeleton />
                )
              ) : view === 'list' ? (
                onAllProjects ? <AllProjectsList /> : <BoardList />
              ) : view === 'timeline' ? (
                onAllProjects ? <AllProjectsTimeline /> : <BoardTimeline />
              ) : view === 'calendar' ? (
                <CalendarView projectId={onAllProjects ? null : project.id} allMode={onAllProjects} />
              ) : (
                <Board />
              )}
            </main>
          </div>
          {onAllProjects ? <OpenTaskDetail /> : <TaskSheet />}
          {!onAllProjects && <ArchiveSheet open={archiveOpen} onOpenChange={setArchiveOpen} />}
        </>
      );

  return (
    <TipProvider>
      <div className="flex h-full flex-col">
        {offline.offline && (
          <div role="status" className="flex shrink-0 items-center justify-center gap-2 border-b border-warn/40 bg-warn/10 px-4 py-1.5 text-center text-[12px] text-fg">
            Offline — {offline.savedAt ? `showing data saved ${new Date(offline.savedAt).toLocaleString()}` : 'no saved data for this view'}. Changes are disabled until you reconnect.
          </div>
        )}
        <div className="relative min-h-0 flex-1">{main}</div>
      </div>
      <ChatSheet />
      <Toaster
        position="bottom-center"
        theme={dark ? 'dark' : 'light'}
        toastOptions={{ style: { background: 'var(--card)', color: 'var(--text)', border: '1px solid var(--border)', fontFamily: 'var(--font-body)', pointerEvents: 'auto' } }}
      />
    </TipProvider>
  );
}

function BoardSkeleton() {
  return (
    <div data-skeleton="board" aria-hidden="true" className="flex gap-3 px-6">
      {[5, 3, 2, 4].map((n, i) => (
        <div key={i} className="w-[300px] shrink-0 space-y-2 rounded-[calc(var(--radius)+6px)] bg-surface/70 p-3">
          <div className="h-4 w-24 animate-pulse rounded bg-hover" />
          {Array.from({ length: n }).map((_, j) => (
            <div key={j} className="h-16 animate-pulse rounded-[var(--radius)] bg-card/70" />
          ))}
        </div>
      ))}
    </div>
  );
}

function ListSkeleton({ allProjects = false }) {
  return (
    <div data-skeleton="list" aria-hidden="true" className="h-full overflow-hidden px-4 pb-10 pt-1 sm:px-6">
      <div className="mx-auto max-w-[900px]">
        {Array.from({ length: allProjects ? 2 : 1 }).map((_, g) => (
          <div key={g} className="mt-6 first:mt-2">
            <div className="mb-2 flex items-center gap-2">
              <div className="size-2.5 animate-pulse rounded-full bg-hover" />
              <div className="h-3.5 w-24 animate-pulse rounded bg-hover" />
              <div className="h-4 w-6 animate-pulse rounded-full bg-hover" />
            </div>
            <div className="overflow-hidden rounded-2xl border border-line bg-card shadow-card">
              {Array.from({ length: 4 }).map((_, i) => (
                <div key={i} className={cx('flex items-center gap-2 px-3 py-2.5 sm:gap-3 sm:px-4 sm:py-3', i > 0 && 'border-t border-line')}>
                  <div className="size-4 shrink-0 animate-pulse rounded bg-hover" />
                  <div className="h-4 min-w-0 flex-1 animate-pulse rounded bg-hover" />
                  {allProjects && <div className="h-5 w-16 shrink-0 animate-pulse rounded-md bg-hover" />}
                  <div className="h-5 w-12 shrink-0 animate-pulse rounded-md bg-hover sm:w-16" />
                </div>
              ))}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

function TimelineSkeleton() {
  return (
    <div data-skeleton="timeline" aria-hidden="true" className="flex h-full flex-col">
      <div className="flex items-center gap-3 px-6 pb-3">
        <div className="ml-auto h-7 w-32 animate-pulse rounded-lg bg-hover" />
      </div>
      <div className="min-h-0 flex-1 space-y-3 px-6">
        {[0, 1, 2].map((i) => (
          <div key={i} className="grid grid-cols-[180px_1fr] items-center gap-3">
            <div className="h-4 w-28 animate-pulse rounded bg-hover" />
            <div className="relative h-9 overflow-hidden rounded-xl bg-surface/70">
              <div
                className="absolute top-2 h-5 animate-pulse rounded bg-card/80"
                style={{ left: `${12 + i * 17}%`, width: `${24 + i * 8}%` }}
              />
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

function CalendarSkeleton() {
  return (
    <div data-skeleton="calendar" aria-hidden="true" className="flex h-full flex-col px-6 pb-6">
      <div className="mb-3 flex items-center gap-2">
        <div className="h-8 w-32 animate-pulse rounded-lg bg-hover" />
        <div className="ml-auto h-8 w-40 animate-pulse rounded-lg bg-hover" />
      </div>
      <div className="grid min-h-0 flex-1 grid-cols-7 gap-1.5">
        {Array.from({ length: 35 }).map((_, i) => (
          <div key={i} className="min-h-16 animate-pulse rounded-[var(--radius)] bg-card/70" />
        ))}
      </div>
    </div>
  );
}
