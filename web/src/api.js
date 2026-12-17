import { isOfflineView, loadSnapshot, markOnline, saveSnapshot } from './offline';

export const CLIENT_ID = Math.random().toString(36).slice(2);

const OFFLINE_WRITE_ERROR = 'You are offline. Changes are disabled until you reconnect.';

async function request(method, url, body, signal) {
  const m = String(method).toUpperCase();
  const isRead = m === 'GET';
  // Offline is read-only: never queue or silently drop a write.
  if (!isRead && isOfflineView()) throw Object.assign(new Error(OFFLINE_WRITE_ERROR), { status: 0, offline: true });

  let res;
  try {
    res = await fetch(url, {
      method: m,
      signal,
      headers: { 'x-client-id': CLIENT_ID, ...(body !== undefined ? { 'content-type': 'application/json' } : {}) },
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });
  } catch (err) {
    if (signal?.aborted || err?.name === 'AbortError') throw err;
    if (isRead) {
      const hit = await loadSnapshot(m, url, err);
      if (hit) return hit.data;
    }
    throw err;
  }
  const data = res.status === 204 ? null : await res.json().catch(() => null);
  if (!res.ok) {
    const err = Object.assign(new Error(data?.error || `Request failed (${res.status})`), {
      status: res.status,
      json: !!res.headers.get('content-type')?.includes('json'),
    });
    if (isRead) {
      const hit = await loadSnapshot(m, url, err);
      if (hit) return hit.data;
    }
    throw err;
  }
  if (isRead) {
    markOnline();
    saveSnapshot(m, url, data);
  }
  return data;
}

export const api = {
  home: () => request('GET', '/api/home'),
  board: (projectId) => request('GET', `/api/projects/${projectId}/board`),
  /** One page of the cross-project Open tasks list (`cursor` comes from the previous page's `nextCursor`). */
  openTasks: ({ cursor, limit, signal } = {}) => {
    const q = new URLSearchParams();
    if (limit) q.set('limit', String(limit));
    if (cursor) q.set('cursor', cursor);
    return request('GET', `/api/tasks/open${q.size ? `?${q}` : ''}`, undefined, signal);
  },
  /** `{ task, project, columns }` of an open task; rejects with status 404 when it is not open (any more). */
  taskDetail: (id, signal) => request('GET', `/api/tasks/${id}/detail`, undefined, signal),
  setFieldVisibility: (id, field, hidden) => request('PATCH', `/api/tasks/${id}/field-visibility`, { field, hidden }),
  archived: (projectId) => request('GET', `/api/tasks?archived=true&limit=500&project=${projectId}`),

  createProject: (body) => request('POST', '/api/projects', body),
  updateProject: (id, patch) => request('PATCH', `/api/projects/${id}`, patch),
  moveProject: (id, index) => request('POST', `/api/projects/${id}/move`, { index }),
  deleteProject: (id) => request('DELETE', `/api/projects/${id}`),

  createTask: (body) => request('POST', '/api/tasks', body),
  updateTask: (id, patch) => request('PATCH', `/api/tasks/${id}`, patch),
  moveTask: (id, columnId, index) => request('POST', `/api/tasks/${id}/move`, { columnId, index }),
  moveTaskToProject: (id, projectId) => request('POST', `/api/tasks/${id}/move`, { projectId }),
  deleteTask: (id) => request('DELETE', `/api/tasks/${id}`),
  startTimer: (id) => request('POST', `/api/tasks/${id}/timer/start`),
  stopTimer: (id) => request('POST', `/api/tasks/${id}/timer/stop`),

  addSubtask: (taskId, title) => request('POST', `/api/tasks/${taskId}/subtasks`, { title }),
  updateSubtask: (id, patch) => request('PATCH', `/api/subtasks/${id}`, patch),
  deleteSubtask: (id) => request('DELETE', `/api/subtasks/${id}`),

  createColumn: (body) => request('POST', '/api/columns', body),
  updateColumn: (id, patch) => request('PATCH', `/api/columns/${id}`, patch),
  moveColumn: (id, index) => request('POST', `/api/columns/${id}/move`, { index }),
  deleteColumn: (id, moveTo) => request('DELETE', `/api/columns/${id}${moveTo ? `?moveTo=${moveTo}` : ''}`),

  tags: () => request('GET', '/api/tags'),
  timeline: () => request('GET', '/api/timeline'),

  proposals: (status = 'pending') => request('GET', `/api/proposals?status=${status}`),
  approveProposal: (id, selected) => request('POST', `/api/proposals/${id}/apply`, { selected }),
  dismissProposal: (id) => request('POST', `/api/proposals/${id}/dismiss`),
  agentSettings: () => request('GET', '/api/settings/agents'),
  releaseClaim: (taskId) => request('DELETE', `/api/tasks/${taskId}/claim`),
  updateAgentSettings: (patch) => request('PATCH', '/api/settings/agents', patch),
  updateTag: (id, patch) => request('PATCH', `/api/tags/${id}`, patch),
  deleteTag: (id) => request('DELETE', `/api/tags/${id}`),

  calendar: (from, to) => request('GET', `/api/calendar?from=${from}&to=${to}`),
  updateCalendarSettings: (patch) => request('PATCH', '/api/settings/calendar', patch),
  suggestPlan: (body) => request('POST', '/api/calendar/suggest', body),
  createBlock: (body) => request('POST', '/api/blocks', body),
  createBlocks: (blocks) => request('POST', '/api/blocks/batch', { blocks }),
  // `occurrence` picks one event of a repeating block; scope 'all' changes the series
  updateBlock: (id, patch, occurrence, scope) => request('PATCH', `/api/blocks/${id}${occurrence ? `?occurrence=${occurrence}&scope=${scope || 'one'}` : ''}`, patch),
  deleteBlock: (id, occurrence) => request('DELETE', `/api/blocks/${id}${occurrence ? `?occurrence=${occurrence}` : ''}`),
};

/** Subscribe to server-sent change events. Calls `onChange` for changes made elsewhere. */
export function subscribe(onChange, onReminder) {
  const es = new EventSource('/api/events');
  if (onReminder) es.addEventListener('reminder', (e) => onReminder(JSON.parse(e.data)));
  es.addEventListener('change', (e) => {
    const { origin } = JSON.parse(e.data || '{}');
    if (origin !== CLIENT_ID) onChange();
  });
  // after a reconnect we may have missed events
  es.addEventListener('open', () => {
    markOnline();
    onChange();
  });
  return () => es.close();
}
