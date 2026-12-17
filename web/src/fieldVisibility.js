// Project-wide hidden detail fields: metadata, helpers and a write queue that keeps each field independent.

/** Hideable fields in the order the detail view renders them. Title and Status are never hideable. */
export const HIDEABLE_FIELDS = [
  { key: 'priority', label: 'Priority' },
  { key: 'dueAt', label: 'Deadline' },
  { key: 'startAt', label: 'Start' },
  { key: 'repeat', label: 'Repeat' },
  { key: 'estimateMinutes', label: 'Estimate' },
  { key: 'timeSpent', label: 'Time spent' },
  { key: 'tags', label: 'Tags' },
  { key: 'description', label: 'Description' },
  { key: 'subtasks', label: 'Subtasks' },
  { key: 'note', label: 'Note' },
];

export const FIELD_LABELS = Object.fromEntries(HIDEABLE_FIELDS.map((f) => [f.key, f.label]));
const ORDER = new Map(HIDEABLE_FIELDS.map((f, i) => [f.key, i]));

/** Hidden field keys in render order, ignoring anything this client does not know. */
export const hiddenKeys = (task) => HIDEABLE_FIELDS.filter((f) => task?.hiddenFields?.includes(f.key)).map((f) => f.key);

/** The list with `field` added or removed, in render order. */
export function withHidden(hiddenFields, field, hidden) {
  const set = new Set(hiddenFields || []);
  if (hidden) set.add(field);
  else set.delete(field);
  return [...set].filter((k) => ORDER.has(k)).sort((a, b) => ORDER.get(a) - ORDER.get(b));
}

/**
 * Serialises visibility writes per (request anchor task, field). Rapid toggles of one field collapse into at most one
 * request in flight plus one follow-up with the latest wish; a failure puts the field back to the last value the
 * server confirmed. Different fields never wait for or overwrite each other. The server applies a field change to
 * the anchor task's whole project.
 *
 * @param {(taskId:number, field:string, hidden:boolean) => Promise<{hiddenFields:string[]}>} send
 */
export function createVisibilityQueue(send) {
  const entries = new Map();

  return {
    isPending: (taskId, field) => entries.has(`${taskId}:${field}`),
    /** Whether any in-flight request is changing this field (project-wide state). */
    isPendingField: (field) => [...entries.keys()].some((key) => key.endsWith(`:${field}`)),
    /**
     * @param {boolean} wasHidden the field's state before this request (the confirmed value for a fresh entry)
     * @param {{apply:(field:string, hidden:boolean)=>void, fail?:(err:Error)=>void}} hooks apply sets the local state
     * @returns {Promise<void>} settles when the field has no write left; rejects when the write failed (state already restored)
     */
    request(taskId, field, hidden, wasHidden, hooks) {
      const key = `${taskId}:${field}`;
      let entry = entries.get(key);
      if (!entry) {
        entry = { confirmed: wasHidden, desired: hidden, hooks, promise: null };
        entries.set(key, entry);
      }
      entry.desired = hidden;
      entry.hooks = hooks;
      hooks.apply(field, hidden);
      if (entry.promise) return entry.promise;

      entry.promise = (async () => {
        try {
          while (entry.desired !== entry.confirmed) {
            const target = entry.desired;
            let res;
            try {
              res = await send(taskId, field, target);
            } catch (err) {
              entry.desired = entry.confirmed;
              entry.hooks.apply(field, entry.confirmed);
              entry.hooks.fail?.(err);
              throw err;
            }
            entry.confirmed = !!res.hiddenFields?.includes(field);
            // the server's answer wins unless the user already asked for something else meanwhile
            if (entry.desired === target) entry.desired = entry.confirmed;
            if (entry.desired === entry.confirmed) entry.hooks.apply(field, entry.confirmed);
          }
        } finally {
          entries.delete(key);
        }
      })();
      return entry.promise;
    },
  };
}
