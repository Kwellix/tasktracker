// Minimal client-side routing: "/" is the home page, "/p/:id" a project screen, "/p/all" every
// active project together, "/calendar" the calendar. Legacy "/tasks/open" URLs redirect to /p/all.
import { useSyncExternalStore } from 'react';
import { ALL_PROJECTS_PATH, ALL_TASK_ENTRY_STATE, allTaskPath, CALENDAR_PATH, isAllTaskEntry, parsePath, projectPath } from './routes';

export { ALL_PROJECTS_PATH, ALL_TASK_ENTRY_STATE, allTaskPath, CALENDAR_PATH, projectPath };

const listeners = new Set();
let snapshot = null;

/** Old Open tasks URLs are not a screen any more: normalize them before rendering/history handling. */
function normalizeLegacy() {
  const { pathname } = location;
  if (pathname !== '/tasks/open' && !pathname.startsWith('/tasks/open/')) return;
  const rest = pathname.slice('/tasks/open/'.length);
  const target = rest && !rest.includes('/') ? allTaskPath(encodeURIComponent(rest)) : ALL_PROJECTS_PATH;
  history.replaceState(null, '', target);
}

normalizeLegacy();

/** One immutable { pathname, search, query, state } object per distinct location, so it is a stable store snapshot. */
function readSnapshot() {
  const { pathname, search } = location;
  const state = history.state ?? null;
  const key = `${pathname}${search}\n${state ? JSON.stringify(state) : ''}`;
  if (!snapshot || snapshot.key !== key) snapshot = { key, pathname, search, query: new URLSearchParams(search), state };
  return snapshot;
}

const notify = () => listeners.forEach((fn) => fn());
const onPopState = () => {
  normalizeLegacy();
  notify();
};

function subscribe(fn) {
  listeners.add(fn);
  if (listeners.size === 1) window.addEventListener('popstate', onPopState);
  return () => {
    listeners.delete(fn);
    if (!listeners.size) window.removeEventListener('popstate', onPopState);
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

/** Close an entry that was pushed from an all-projects view by going back; otherwise replace it. */
export function closeAllTaskDetail() {
  if (isAllTaskEntry(history.state)) history.back();
  else navigate(ALL_PROJECTS_PATH, { replace: true });
}

/** The current { pathname, search, query, state } snapshot, re-rendering on push/replace/popstate. */
export function useRoute() {
  return useSyncExternalStore(subscribe, readSnapshot);
}

/** @returns {number|null} the project id in the URL, or null on home/all-projects/calendar */
export function useProjectRoute() {
  const { pathname } = useRoute();
  const r = parsePath(pathname);
  return r.name === 'project' ? r.projectId : null;
}

/** @returns {boolean} whether the all-projects project screen is open */
export function useAllProjectsRoute() {
  return parsePath(useRoute().pathname).name === 'all';
}

/** @returns {{taskId:number|null, invalid:boolean}|null} the all-projects detail route, or null when not on /p/all */
export function useAllTaskRoute() {
  const route = useRoute();
  if (parsePath(route.pathname).name !== 'all') return null;
  const raw = route.query.get('task');
  if (raw == null) return { taskId: null, invalid: false };
  const ok = /^[1-9]\d{0,14}$/.test(raw);
  return { taskId: ok ? Number(raw) : null, invalid: !ok };
}

/** @returns {boolean} whether the full-page calendar is open */
export function useCalendarRoute() {
  return parsePath(useRoute().pathname).name === 'calendar';
}
