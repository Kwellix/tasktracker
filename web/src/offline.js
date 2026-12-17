// Opt-in, read-only offline snapshots of task data (Home, project boards, all-projects List pages,
// task details) plus the app-wide view of whether we are currently showing saved data.
import { useSyncExternalStore } from 'react';
import { createSnapshotStore, isAuthoritativeDenial, isConnectivityLoss, memoryBackend, snapshotKey } from './pwa/snapshots';
import { idbBackend } from './pwa/snapshot-idb';

export const OFFLINE_KEY = 'tt-offline-enabled';

const listeners = new Set();
let enabled = localStorage.getItem(OFFLINE_KEY) === '1';
let offline = false;
let savedAt = null;
let unavailable = null;
let cache = null;

const emit = () => {
  cache = null;
  listeners.forEach((fn) => fn());
};

let backend;
try {
  backend = globalThis.indexedDB ? idbBackend() : memoryBackend();
} catch {
  backend = memoryBackend();
}
const store = createSnapshotStore({
  backend,
  isEnabled: () => enabled,
  onUnavailable: (message) => {
    unavailable = message;
    emit();
  },
});

export const isSnapshotEnabled = () => enabled;

export async function setSnapshotEnabled(value) {
  enabled = !!value;
  localStorage.setItem(OFFLINE_KEY, enabled ? '1' : '0');
  if (!enabled) {
    await store.clear();
    savedAt = null;
  }
  emit();
}

export async function clearSnapshots() {
  await store.clear();
  savedAt = null;
  emit();
}

export const snapshotStats = () => store.stats();
export const snapshotUnavailable = () => unavailable;

/** Remember a successful read, if it is one of the allow-listed read representations and opt-in is on. */
export async function saveSnapshot(method, url, data) {
  if (!enabled) return;
  if (!snapshotKey(method, url)) return;
  await store.write(snapshotKey(method, url), data);
}

/**
 * A request failed. Returns `{ data, savedAt }` when a saved copy may stand in for it, marking the
 * app offline; drops rejected entries; returns null otherwise. Never hides an authoritative 4xx.
 */
export async function loadSnapshot(method, url, err) {
  const key = snapshotKey(method, url);
  if (isAuthoritativeDenial(err)) {
    // The server answered, so this is not an offline view; drop the saved copy it denied.
    if (enabled && key) await store.purge(key);
    if (offline || savedAt != null) {
      offline = false;
      savedAt = null;
      emit();
    }
    return null;
  }
  if (!isConnectivityLoss(err)) {
    // Any other HTTP answer proves the server is reachable.
    if (offline || savedAt != null) markOnline();
    return null;
  }
  if (!key) {
    if (!offline) {
      offline = true;
      emit();
    }
    return null;
  }
  const hit = enabled ? await store.read(key) : null;
  offline = true;
  savedAt = hit?.savedAt ?? null;
  emit();
  return hit;
}

/** The server answered or the stream reconnected: leave offline mode; callers then refresh. */
export function markOnline() {
  if (offline || savedAt != null) {
    offline = false;
    savedAt = null;
    emit();
  }
}

export const isOfflineView = () => offline;

function snapshot() {
  return (cache ??= { enabled, offline, savedAt, unavailable });
}

function subscribe(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export const useOfflineState = () => useSyncExternalStore(subscribe, snapshot);
