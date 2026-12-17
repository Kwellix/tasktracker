import { useEffect, useRef, useState } from 'react';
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
import { TipProvider } from './components/ui';
import Home from './components/Home';
import { useCalendarRoute, useOpenTasksRoute, useProjectRoute } from './router';
import { applyUpdate, registerSW, showReminderFallback, syncThemeColor, useUpdateReady } from './pwa';
import { useOfflineState } from './offline';
import { isDarkTheme } from './themes';

const isTyping = (el) => el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable);

export default function App() {
  const loaded = useBoard((s) => s.loaded);
  const theme = useBoard((s) => s.theme);
  const project = useBoard((s) => s.project);
  const view = useBoard((s) => s.view);
  const [archiveOpen, setArchiveOpen] = useState(false);
  const searchRef = useRef(null);
  const offline = useOfflineState();
  const updateReady = useUpdateReady();
  const routeProjectId = useProjectRoute();
  const onCalendar = useCalendarRoute();
  const onAllProjects = useOpenTasksRoute() != null;
  const onHome = routeProjectId == null && !onCalendar && !onAllProjects;

  // the URL decides what is on screen; "?task=12" (from a reminder) opens that task
  useEffect(() => {
    const task = Number(new URLSearchParams(location.search).get('task'));
    if (task) {
      useBoard.setState({ pendingSelect: task });
      history.replaceState(null, '', location.pathname);
    }
    useBoard.getState().openProject(routeProjectId);
    setArchiveOpen(false);
  }, [routeProjectId]);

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
      if (onCalendar || onAllProjects || s.selectedId != null || archiveOpen || document.querySelector('[role=dialog]')) return;
      if (onHome) {
        if (e.key === 'n' || e.key === 'N') {
          e.preventDefault();
          useBoard.setState({ newProjectOpen: true });
        }
        return;
      }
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
          <div className="flex h-full flex-col">
            <TopBar ref={searchRef} onOpenArchive={() => setArchiveOpen(true)} />
            <main className="min-h-0 flex-1">
              {onAllProjects ? (
                <BoardList allProjects />
              ) : !loaded ? (
                <BoardSkeleton />
              ) : view === 'list' ? (
                <BoardList />
              ) : view === 'timeline' ? (
                <BoardTimeline />
              ) : view === 'calendar' ? (
                <CalendarView projectId={project.id} />
              ) : (
                <Board />
              )}
            </main>
          </div>
          {!onAllProjects && <TaskSheet />}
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
    <div className="flex gap-3 px-6">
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
