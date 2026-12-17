// Minimal client-side routing: "/" is the home page, "/p/:id" a project screen, "/calendar" the calendar,
// "/tasks/open" the all-projects List scope and "/tasks/open/:id" its detail overlay.
import { useSyncExternalStore } from 'react';
import { CALENDAR_PATH, isListEntry, LIST_ENTRY_STATE, OPEN_TASKS_PATH, openTaskPath, parsePath, projectPath } from './routes';

export { CALENDAR_PATH, LIST_ENTRY_STATE, OPEN_TASKS_PATH, openTaskPath, projectPath };

const listeners = new Set();
let snapshot = null;

/** One immutable { pathname, search, query, state } object per distinct location, so it is a stable store snapshot. */
function readSnapshot() {
  const { pathname, search } = location;
  const state = history.state ?? null;
  const key = `${pathname}${search}\n${state ? JSON.stringify(state) : ''}`;
  if (!snapshot || snapshot.key !== key) snapshot = { key, pathname, search, query: new URLSearchParams(search), state };
  return snapshot;
}

const notify = () => listeners.forEach((fn) => fn());

function subscribe(fn) {
  listeners.add(fn);
  if (listeners.size === 1) window.addEventListener('popstate', notify);
  return () => {
    listeners.delete(fn);
    if (!listeners.size) window.removeEventListener('popstate', notify);
  };
}

export const getRoute = readSnapshot;

/**
 * Go to `path` (may carry a query). `replace` swaps the current history entry instead of adding one;
 * `state` is stored on the entry. Navigating to the URL already shown is a no-op.
 */
export function navigate(path, { replace = false, state = null } = {}) {
  const target = new URL(path, location.href);
  if (target.pathname === location.pathname && target.search === location.search && !replace) return;
  history[replace ? 'replaceState' : 'pushState'](state, '', `${target.pathname}${target.search}`);
  notify();
}

/** Close an entry that was pushed from the list by going back; any other entry is replaced so Back never leaves the app. */
export function closeOpenTaskDetail() {
  if (isListEntry(history.state)) history.back();
  else navigate(OPEN_TASKS_PATH, { replace: true });
}

/** The current { pathname, search, query, state } snapshot, re-rendering on push/replace/popstate. */
export function useRoute() {
  return useSyncExternalStore(subscribe, readSnapshot);
}

/** @returns {number|null} the project id in the URL, or null on the home page */
export function useProjectRoute() {
  const { pathname } = useRoute();
  const r = parsePath(pathname);
  return r.name === 'project' ? r.projectId : null;
}

/** @returns {boolean} whether the full-page calendar is open */
export function useCalendarRoute() {
  return parsePath(useRoute().pathname).name === 'calendar';
}

/** @returns {{taskId:number|null, invalid:boolean, fromList:boolean}|null} null unless the all-projects List screen or its detail is on screen */
export function useOpenTasksRoute() {
  const { pathname, state } = useRoute();
  const r = parsePath(pathname);
  return r.name === 'open-tasks' ? { taskId: r.taskId, invalid: r.invalid, fromList: isListEntry(state) } : null;
}
