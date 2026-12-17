// A tiny pub/sub for "data may have changed": fired for live (SSE) events from other clients, SSE reconnects,
// and local reloads, so screens that own their own fetched data (the all-projects List) can reconcile.
const listeners = new Set();

export function subscribeChanges(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export const emitChange = () => listeners.forEach((fn) => fn());
