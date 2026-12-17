// Lets a detail field's pending (debounced / unblurred) edit be flushed and awaited before the field is hidden.
import { createContext, useContext, useEffect, useRef } from 'react';

export function createFieldSync() {
  const flushers = new Map(); // field -> Set<() => void>
  const inflight = new Map(); // field -> Set<Promise>

  return {
    /** Register a function that sends this field's unsaved local edit (if any). Returns an unregister function. */
    register(field, fn) {
      if (!flushers.has(field)) flushers.set(field, new Set());
      flushers.get(field).add(fn);
      return () => flushers.get(field)?.delete(fn);
    },
    /** Remember a save of `field` so `flush` can wait for it. The returned promise never rejects (failures surface from `flush`). */
    track(field, promise) {
      if (!inflight.has(field)) inflight.set(field, new Set());
      const set = inflight.get(field);
      const entry = { promise, failed: null };
      set.add(entry);
      const done = (err) => {
        entry.failed = err ?? null;
        set.delete(entry);
      };
      const settled = Promise.resolve(promise).then(() => done(), (err) => done(err || new Error('Save failed')));
      entry.settled = settled;
      return settled;
    },
    /** Send every unsaved edit of `field`, wait for all its saves, and reject if any of them failed. */
    async flush(field) {
      for (const fn of [...(flushers.get(field) || [])]) fn();
      const entries = [...(inflight.get(field) || [])];
      await Promise.all(entries.map((e) => e.settled));
      const failed = entries.find((e) => e.failed);
      if (failed) throw failed.failed;
    },
  };
}

export const FieldSyncContext = createContext(null);

/** Register `fn` (called with no arguments, must send the field's unsaved edit) with the surrounding detail view. */
export function useFlushRegistration(field, fn) {
  const sync = useContext(FieldSyncContext);
  const ref = useRef(fn);
  ref.current = fn;
  useEffect(() => sync?.register(field, () => ref.current()), [sync, field]);
}
