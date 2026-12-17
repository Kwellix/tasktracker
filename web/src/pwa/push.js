// Push reminder states for this device, and the rule that keeps open-app delivery from doubling up.

/**
 * @param {{
 *   secure: boolean,
 *   standalone: boolean,
 *   os: string,                              // platform.os
 *   supported: {notification: boolean, serviceWorker: boolean, pushManager: boolean},
 *   permission: 'default'|'granted'|'denied',
 *   subscribed: boolean,                     // this browser holds a push subscription
 *   registration: 'ok'|'failed'|'unknown',   // whether the server accepted that subscription
 *   online: boolean,
 *   error?: string|null,                     // the last enable attempt failed for a reason that can be retried
 * }} i
 * @returns {{state: 'insecure'|'install-required'|'unsupported'|'denied'|'subscribed'|'server-error'|'error'|'offline'|'off', canEnable: boolean, canDisable: boolean, canTest: boolean, canRetry: boolean, message: string}}
 */
export function pushView(i) {
  const out = (state, message, c = {}) => ({ state, message, canEnable: false, canDisable: false, canTest: false, canRetry: false, ...c });
  if (!i.secure) return out('insecure', 'Notifications need a secure (HTTPS) address. Over plain http:// on your network this browser can’t register for reminders.');
  // Safari on iPhone/iPad only offers push to apps added to the Home Screen
  if (i.os === 'ios' && !i.standalone) return out('install-required', 'On iPhone and iPad, reminders work after you add Task Tracker to your Home Screen. Open the installed app, then turn them on there.');
  if (!i.supported.notification || !i.supported.serviceWorker || !i.supported.pushManager) return out('unsupported', 'This browser can’t show push notifications. Reminders still appear while Task Tracker is open and notifications are allowed.');
  if (i.permission === 'denied') return out('denied', 'Notifications are blocked for this site. Allow them in your browser’s or device’s site settings, then reopen this panel.');
  if (i.subscribed && i.permission === 'granted') {
    if (i.registration === 'failed') return out('server-error', 'This device is subscribed, but the server did not accept the registration, so reminders will not arrive while the app is closed.', { canRetry: true, canDisable: true });
    return out('subscribed', 'This device gets reminders, even when the app is closed.', { canDisable: true, canTest: i.online });
  }
  if (!i.online) return out('offline', 'You are offline. Reconnect to turn reminders on for this device.');
  if (i.error) return out('error', i.error, { canEnable: true, canRetry: true });
  return out('off', 'Get system notifications on this device.', { canEnable: true });
}

/** The key under which one reminder is tracked across SSE and push. */
export const reminderKey = (p) => String(p?.tag || `${p?.title ?? ''}|${p?.url ?? ''}`);

/**
 * Rule (see docs in Reminders.jsx): the service worker always shows the native notification for a
 * push it receives (iOS requires it) and tells open windows via `push-shown`. An SSE reminder is only a
 * fallback: the open app shows it only when this device has no working push subscription, and never
 * when that same reminder was already pushed or already shown from the stream. Both paths use the
 * payload tag, so even a lost race collapses into one OS notification.
 */
export function createReminderLedger({ ttlMs = 10 * 60 * 1000, now = Date.now } = {}) {
  const seen = new Map(); // key -> { at, via }
  const prune = () => {
    const t = now();
    for (const [k, v] of seen) if (t - v.at > ttlMs) seen.delete(k);
  };
  return {
    /** A push for this reminder reached the service worker. */
    pushed(payload) {
      prune();
      seen.set(reminderKey(payload), { at: now(), via: 'push' });
    },
    /** Decide for an SSE reminder; records it when it is going to be shown. */
    shouldShowFromStream(payload, { pushActive }) {
      prune();
      const k = reminderKey(payload);
      if (pushActive || seen.has(k)) return false;
      seen.set(k, { at: now(), via: 'stream' });
      return true;
    },
  };
}
