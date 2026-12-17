// Pure route helpers (no window access, so they can be unit-tested under node).

export const CALENDAR_PATH = '/calendar';
export const ALL_PROJECTS_PATH = '/p/all';
export const projectPath = (id) => (id === 'all' ? ALL_PROJECTS_PATH : `/p/${id}`);
export const allTaskPath = (id) => `${ALL_PROJECTS_PATH}?task=${id}`;

/** Stored in history.state when the all-projects detail was pushed from a mounted all-projects view. */
export const ALL_TASK_ENTRY_STATE = { ttAllTask: true };
export const isAllTaskEntry = (state) => !!state && state.ttAllTask === true;

/**
 * What a pathname shows.
 * @returns {{name:'home'}|{name:'calendar'}|{name:'all'}|{name:'project',projectId:number}}
 * `/p/all` is the all-projects project screen; its `?task=:id` opens the shared detail overlay.
 */
export function parsePath(pathname) {
  const path = pathname.length > 1 ? pathname.replace(/\/+$/, '') : pathname;
  if (path === CALENDAR_PATH) return { name: 'calendar' };
  if (path === ALL_PROJECTS_PATH) return { name: 'all' };
  const project = /^\/p\/(\d+)$/.exec(path);
  if (project) return { name: 'project', projectId: Number(project[1]) };
  return { name: 'home' };
}
