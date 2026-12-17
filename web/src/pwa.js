// Installable-app plumbing: service worker & updates, install plan, Web Push for deadline reminders,
// and opening tasks from notifications. Pure policy lives in ./pwa/*.js (install, platform, push, snapshots).
import { useSyncExternalStore } from 'react';
import { installPlan } from './pwa/install';
import { detectPlatform, isStandalone } from './pwa/platform';
import { createReminderLedger, pushView } from './pwa/push';
import { isOfflineView } from './offline';
import { navigate } from './router';
import { useBoard } from './store';

const hasSW = typeof navigator !== 'undefined' && 'serviceWorker' in navigator;
export const secure = typeof window !== 'undefined' && !!window.isSecureContext;
export const platform = detectPlatform({ userAgent: navigator.userAgent, maxTouchPoints: navigator.maxTouchPoints });
export const standalone = isStandalone({ matchMedia: window.matchMedia?.bind(window), navigatorStandalone: navigator.standalone });

// ---------- service worker registration, updates ----------

let registration = null;
// One reminder may arrive both over push and over the live stream; show it once.
const ledger = createReminderLedger();
let swError = null;
let updateReady = false;
let applyingUpdate = false;
let swPromise = null;
const swListeners = new Set();
let swSnapshot = null;
const emitSw = () => {
  swSnapshot = null;
  swListeners.forEach((fn) => fn());
};
const swState = () => (swSnapshot ??= { error: swError, updateReady });

/** Register once, remembering failures instead of leaving an unhandled rejection. */
export function registerSW() {
  if (!hasSW) {
    swError = 'Service workers are not available in this browser.';
    emitSw();
    return Promise.resolve(null);
  }
  if (swPromise) return swPromise;
  swPromise = navigator.serviceWorker
    .register('/sw.js')
    .then((reg) => {
      registration = reg;
      swError = null;
      emitSw();
      if (reg.waiting) {
        updateReady = true;
        emitSw();
      }
      reg.addEventListener('updatefound', () => {
        const worker = reg.installing;
        if (!worker) return;
        worker.addEventListener('statechange', () => {
          // only an update (not the very first install) is worth interrupting someone for
          if (worker.state === 'installed' && navigator.serviceWorker.controller) {
            updateReady = true;
            emitSw();
          }
        });
      });
      return reg;
    })
    .catch((err) => {
      swError = err?.message || 'Service worker registration failed';
      emitSw();
      return null;
    });
  const onController = () => {
    if (!applyingUpdate) return; // the first activation claims clients; that is not an update
    location.reload();
  };
  navigator.serviceWorker.addEventListener('controllerchange', onController);
  return swPromise;
}

/** Resolves to an active registration, or null when unavailable. */
export const swReady = () =>
  registerSW()
    .then((reg) => (reg && hasSW ? navigator.serviceWorker.ready : null))
    .catch(() => null);

/** Let the waiting worker take over; the page reloads once it is in control. */
export function applyUpdate() {
  if (!registration?.waiting) return;
  applyingUpdate = true;
  registration.waiting.postMessage({ type: 'SKIP_WAITING' });
}

export function useUpdateReady() {
  return useSyncExternalStore(
    (fn) => (swListeners.add(fn), () => swListeners.delete(fn)),
    () => swState().updateReady
  );
}

// ---------- install prompt ----------

let installEvent = null;
let installed = false;
let installCache = null;
const installListeners = new Set();
const emitInstall = () => {
  installCache = null;
  installListeners.forEach((fn) => fn());
};

window.addEventListener('beforeinstallprompt', (e) => {
  e.preventDefault();
  installEvent = e;
  emitInstall();
});
window.addEventListener('appinstalled', () => {
  installEvent = null;
  installed = true;
  emitInstall();
});

function installState() {
  return (installCache ??= {
    plan: installPlan({ secure, standalone, installed, nativePrompt: !!installEvent, platform }),
    native: !!installEvent,
  });
}

/** The Install affordance for this browser: native prompt, platform instructions, or nothing. */
export function useInstallState() {
  return useSyncExternalStore(
    (fn) => (installListeners.add(fn), () => installListeners.delete(fn)),
    installState
  );
}

/** Invoke the browser's install prompt (must be called from a user gesture). */
export async function promptInstall() {
  if (!installEvent) return false;
  installEvent.prompt();
  try {
    const { outcome } = await installEvent.userChoice;
    return outcome === 'accepted';
  } finally {
    installEvent = null;
    emitInstall();
  }
}

// ---------- opening a task from a notification ----------

/** Go to `/p/:project?task=:id` and open that task. */
export function openUrl(url) {
  const u = new URL(url, location.origin);
  // never follow a notification payload to another origin
  if (u.origin !== location.origin) return;
  const task = Number(u.searchParams.get('task')) || null;
  const s = useBoard.getState();
  const projectId = Number(/^\/p\/(\d+)/.exec(u.pathname)?.[1]) || null;
  if (task && projectId === s.projectId) s.select(task);
  else if (task) useBoard.setState({ pendingSelect: task });
  navigate(u.pathname);
}

navigator.serviceWorker?.addEventListener('message', (e) => {
  if (e.data?.type === 'navigate') openUrl(e.data.url);
  else if (e.data?.type === 'push-shown') ledger.pushed(e.data.payload);
});

// ---------- notifications & push ----------

export const notificationsSupported = 'Notification' in window && hasSW && 'PushManager' in window;

/** Set when the server rejected the last subscription registration, so the UI can offer a retry. */
const PUSH_REG_KEY = 'tt-push-registration';
let pushError = null;

function urlBase64ToUint8Array(base64) {
  const pad = '='.repeat((4 - (base64.length % 4)) % 4);
  const raw = atob((base64 + pad).replace(/-/g, '+').replace(/_/g, '/'));
  return Uint8Array.from(raw, (c) => c.charCodeAt(0));
}

async function currentSubscription(reg) {
  try {
    return reg?.pushManager ? await reg.pushManager.getSubscription() : null;
  } catch {
    return null;
  }
}

/** Everything the push UI needs to describe this device's state. */
export async function pushInfo() {
  const supported = {
    notification: 'Notification' in window,
    serviceWorker: hasSW,
    pushManager: 'PushManager' in window,
  };
  const permission = supported.notification ? Notification.permission : 'default';
  const reg = await swReady();
  const sub = await currentSubscription(reg);
  return {
    secure,
    standalone,
    os: platform.os,
    supported: { ...supported, serviceWorker: hasSW && !!reg },
    permission,
    subscribed: !!sub,
    registration: localStorage.getItem(PUSH_REG_KEY) || 'unknown',
    online: !isOfflineView() && navigator.onLine,
    error: pushError || (hasSW && !reg ? swError || 'Service worker registration failed' : null),
  };
}

export const viewOfPushInfo = (info) => pushView(info);

async function registerSubscription(sub) {
  const res = await fetch('/api/push/subscribe', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(sub.toJSON()),
  });
  if (!res.ok) {
    localStorage.setItem(PUSH_REG_KEY, 'failed');
    const data = await res.json().catch(() => null);
    throw new Error(data?.error || `Server did not accept the subscription (${res.status})`);
  }
  localStorage.setItem(PUSH_REG_KEY, 'ok');
}

/**
 * Ask permission (first, synchronously from the click so Safari sees the gesture), subscribe this
 * browser, and register it with the server. Returns a pushView-style state name.
 */
export async function enablePush() {
  pushError = null;
  if (!('Notification' in window)) return 'unsupported';
  if (!secure) return 'insecure';
  if (platform.os === 'ios' && !standalone) return 'install-required';
  if (!notificationsSupported) return 'unsupported';
  const pending = Notification.requestPermission();
  const permission = await pending;
  if (permission === 'denied') return 'denied';
  if (permission !== 'granted') return 'off';
  try {
    const reg = await swReady();
    if (!reg?.pushManager) return 'unsupported';
    const keyRes = await fetch('/api/push/key');
    if (!keyRes.ok) throw new Error(`Could not read the push key (${keyRes.status})`);
    const { publicKey } = await keyRes.json();
    let sub = await currentSubscription(reg);
    if (!sub) {
      sub = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: urlBase64ToUint8Array(publicKey) });
    }
    await registerSubscription(sub);
    return 'subscribed';
  } catch (err) {
    pushError = err?.message || 'Could not turn on notifications';
    return 'error';
  }
}

/** Retry registering an existing subscription the server did not accept. */
export async function retryPushRegistration() {
  pushError = null;
  try {
    const reg = await swReady();
    const sub = await currentSubscription(reg);
    if (!sub) return 'off';
    await registerSubscription(sub);
    return 'subscribed';
  } catch (err) {
    pushError = err?.message || 'Could not register this device';
    return 'error';
  }
}

export async function disablePush() {
  pushError = null;
  try {
    const reg = await swReady();
    const sub = await currentSubscription(reg);
    if (sub) {
      await fetch('/api/push/unsubscribe', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ endpoint: sub.endpoint }),
      }).catch(() => {});
      await sub.unsubscribe();
    }
    localStorage.removeItem(PUSH_REG_KEY);
  } catch (err) {
    pushError = err?.message || 'Could not turn off notifications';
  }
  return 'off';
}


/**
 * Reminders also arrive over the live-update stream. If this browser has no working push
 * subscription (offline, or push unavailable) but notifications are allowed, show them from here.
 */
export async function showReminderFallback(payload) {
  if (!notificationsSupported || Notification.permission !== 'granted') return;
  const reg = await swReady();
  let pushActive = false;
  try {
    pushActive = !!(await currentSubscription(reg)) && localStorage.getItem(PUSH_REG_KEY) !== 'failed';
  } catch {}
  if (!ledger.shouldShowFromStream(payload, { pushActive })) return;
  reg?.showNotification(payload.title, {
    body: payload.body,
    tag: payload.tag,
    icon: '/icons/icon-192.png',
    data: { url: payload.url || '/' },
  });
}

/** Keep the browser/OS title bar colour in step with the active theme. */
export function syncThemeColor() {
  const bg = getComputedStyle(document.documentElement).getPropertyValue('--bg').trim();
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', bg || '#f5efe3');
}
