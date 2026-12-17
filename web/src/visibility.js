// The app-wide visibility write queue plus helpers that keep an in-flight optimistic flag when fresher data arrives.
import { api } from './api';
import { createVisibilityQueue, HIDEABLE_FIELDS, withHidden } from './fieldVisibility';

export const visibility = createVisibilityQueue((taskId, field, hidden) => api.setFieldVisibility(taskId, field, hidden));

/** `incoming` task with hidden flags of fields that still have a pending local write taken from `current`. */
export function keepPendingHidden(current, incoming) {
  if (!current || !incoming) return incoming;
  let hidden = incoming.hiddenFields || [];
  let changed = false;
  for (const { key } of HIDEABLE_FIELDS) {
    if (!visibility.isPending(incoming.id, key)) continue;
    const want = !!current.hiddenFields?.includes(key);
    if (want !== hidden.includes(key)) {
      hidden = withHidden(hidden, key, want);
      changed = true;
    }
  }
  return changed ? { ...incoming, hiddenFields: hidden } : incoming;
}

/** Same for a whole list of freshly loaded tasks. */
export function keepPendingHiddenAll(currentTasks, incomingTasks) {
  const byId = new Map(currentTasks.map((t) => [t.id, t]));
  return incomingTasks.map((t) => keepPendingHidden(byId.get(t.id), t));
}
