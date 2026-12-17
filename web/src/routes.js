// Pure route helpers (no window access, so they can be unit-tested under node).

export const CALENDAR_PATH = '/calendar';
export const OPEN_TASKS_PATH = '/tasks/open';
export const projectPath = (id) => `/p/${id}`;
export const openTaskPath = (id) => `${OPEN_TASKS_PATH}/${id}`;

/** Stored in history.state when the all-projects detail was pushed from the mounted list. */
export const LIST_ENTRY_STATE = { ttOpenTasksList: true };
export const isListEntry = (state) => !!state && state.ttOpenTasksList === true;

/**
 * What a pathname shows.
 * @returns {{name:'home'}|{name:'calendar'}|{name:'project',projectId:number}|{name:'open-tasks',taskId:number|null,invalid:boolean}}
 * The `open-tasks` paths are the all-projects List scope of the project screen; the optional task id opens its detail overlay.
 */
export function parsePath(pathname) {
  const path = pathname.length > 1 ? pathname.replace(/\/+$/, '') : pathname;
  if (path === CALENDAR_PATH) return { name: 'calendar' };
  const project = /^\/p\/(\d+)/.exec(path);
  if (project) return { name: 'project', projectId: Number(project[1]) };
  if (path === OPEN_TASKS_PATH) return { name: 'open-tasks', taskId: null, invalid: false };
  const task = /^\/tasks\/open\/([^/]+)$/.exec(path);
  if (task) {
    const ok = /^[1-9]\d{0,14}$/.test(task[1]);
    return { name: 'open-tasks', taskId: ok ? Number(task[1]) : null, invalid: !ok };
  }
  return { name: 'home' };
}
