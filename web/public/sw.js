// Task Tracker service worker: installable app shell, versioned offline precache, push reminders.
// Cache ownership: only `tt-shell-*` caches belong to this app; nothing else on the origin is touched.
const PREFIX = 'tt-shell-';
// The build writes /sw-precache.json next to this file (version + every fingerprinted asset).
const MANIFEST_URL = '/sw-precache.json';
// Replaced with the build's content hash by the Vite plugin; an unreplaced placeholder is dev.
const BUILD_VERSION = '__TT_BUILD_VERSION__';
let currentCache = null;
let currentVersion = null;

const cacheName = (version) => `${PREFIX}${version}`;
const injectedVersion = () => (/^[0-9a-f]{8,}$/.test(BUILD_VERSION) ? BUILD_VERSION : null);

async function readManifest() {
  const res = await fetch(MANIFEST_URL, { cache: 'no-store' });
  if (!res.ok) return null;
  const data = await res.json();
  return data && typeof data.version === 'string' && Array.isArray(data.files) ? data : null;
}

self.addEventListener('install', (event) => {
  event.waitUntil(
    (async () => {
      const manifest = await readManifest().catch(() => null);
      const build = injectedVersion();
      // A production build must precache its complete manifest; failing lets the browser retry
      // the install later instead of marking a partial shell as this version.
      if (build && (!manifest?.files?.length || manifest.version !== build)) {
        throw new Error('precache manifest unavailable or mismatched');
      }
      // Without a manifest (development), cache only the minimal shell so the app still opens.
      const version = manifest?.version || build || 'dev';
      const urls = manifest?.files?.length ? manifest.files : ['/', '/favicon.svg', '/manifest.webmanifest'];
      const name = cacheName(version);
      const cache = await caches.open(name);
      try {
        // cache: 'reload' bypasses the HTTP cache; one failure leaves no half-built version behind.
        await cache.addAll(urls.map((u) => new Request(u, { cache: 'reload' })));
      } catch (err) {
        await caches.delete(name);
        throw err;
      }
      currentVersion = version;
      currentCache = name;
    })()
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      const keep = currentCache || (await activeCache());
      const names = await caches.keys();
      await Promise.all(
        names
          .filter((n) => n.startsWith(PREFIX) && n !== keep)
          .map((n) => caches.delete(n))
      );
      await self.clients.claim();
    })()
  );
});

self.addEventListener('message', (event) => {
  if (event.data?.type === 'SKIP_WAITING') self.skipWaiting();
});

async function activeCache() {
  if (currentCache) return currentCache;
  const names = (await caches.keys()).filter((n) => n.startsWith(PREFIX));
  const build = injectedVersion();
  if (build && names.includes(cacheName(build))) {
    currentCache = cacheName(build);
    return currentCache;
  }
  // An old `tt-shell-v1` cache migration: keep using the shell until this build activates.
  currentCache = names.find((n) => n !== `${PREFIX}v1`) || names[0] || null;
  return currentCache;
}

const isAsset = (pathname) =>
  pathname.startsWith('/assets/') || pathname.startsWith('/icons/') || pathname === '/favicon.svg' || pathname === '/manifest.webmanifest';

function offlineResponse(request) {
  const html = new Response('<!doctype html><meta charset="utf-8"><title>Offline</title><p>Task Tracker is offline and this page has not been saved yet.</p>', {
    status: 503,
    headers: { 'content-type': 'text/html; charset=utf-8' },
  });
  return html;
}

self.addEventListener('fetch', (event) => {
  const { request } = event;
  const url = new URL(request.url);
  if (request.method !== 'GET' || url.origin !== location.origin) return;
  if (url.pathname.startsWith('/api/') || url.pathname === '/sw.js' || url.pathname === MANIFEST_URL) return;

  // fingerprinted assets: cache first, cache only complete successful responses
  if (isAsset(url.pathname)) {
    event.respondWith(
      (async () => {
        const name = await activeCache();
        const hit = name ? await caches.open(name).then((c) => c.match(request)) : null;
        if (hit) return hit;
        const res = await fetch(request);
        if (res.ok && res.status === 200) {
          const name2 = await activeCache();
          if (name2) caches.open(name2).then((c) => c.put(request, res.clone())).catch(() => {});
        }
        return res;
      })()
    );
    return;
  }

  // navigations: always try the network so a new build shows up; fall back to the cached shell.
  if (request.mode === 'navigate') {
    event.respondWith(
      (async () => {
        try {
          return await fetch(request);
        } catch (err) {
          const name = await activeCache();
          const shell = name ? await caches.open(name).then((c) => c.match('/')) : null;
          return shell || offlineResponse(request);
        }
      })()
    );
  }
});

self.addEventListener('push', (event) => {
  let data = {};
  try {
    data = event.data ? event.data.json() : {};
  } catch {
    data = { title: 'Task Tracker', body: event.data?.text() };
  }
  const payload = { title: data.title || 'Task Tracker', body: data.body || '', tag: data.tag, url: data.url || '/' };
  event.waitUntil(
    (async () => {
      await self.registration.showNotification(payload.title, {
        body: payload.body,
        tag: payload.tag,
        renotify: !!payload.tag,
        icon: '/icons/icon-192.png',
        badge: '/icons/badge-96.png',
        data: { url: payload.url },
      });
      // Tell open windows they were shown by push, so the SSE fallback does not show it twice.
      const wins = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
      for (const w of wins) w.postMessage({ type: 'push-shown', payload });
    })()
  );
});

// clicking a reminder focuses an open Task Tracker window (or opens one) on that task
self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  let target;
  try {
    const u = new URL(event.notification.data?.url || '/', location.origin);
    target = u.origin === location.origin ? u.href : new URL('/', location.origin).href;
  } catch {
    target = new URL('/', location.origin).href;
  }
  event.waitUntil(
    self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((wins) => {
      const win = wins.find((w) => new URL(w.url).origin === location.origin);
      if (win) {
        const focus = win.focus();
        win.postMessage({ type: 'navigate', url: target });
        return focus;
      }
      return self.clients.openWindow(target);
    })
  );
});
