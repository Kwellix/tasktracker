// Environment detection for install and push copy. Capabilities (service worker, Notification,
// beforeinstallprompt, display-mode) are always checked directly; the platform is only used to
// choose which manual instructions to show.

/**
 * @param {{userAgent?: string, maxTouchPoints?: number}} nav
 * @returns {{os: 'ios'|'android'|'mac'|'windows'|'linux'|'other', browser: 'safari'|'chrome'|'edge'|'firefox'|'samsung'|'opera'|'other', version: number, mobile: boolean}}
 */
export function detectPlatform({ userAgent = '', maxTouchPoints = 0 } = {}) {
  const ua = userAgent;
  // iPadOS reports itself as a Mac with a touch screen
  const ios = /iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && maxTouchPoints > 1);
  const android = /Android/.test(ua);
  const os = ios ? 'ios' : android ? 'android' : /Macintosh|Mac OS X/.test(ua) ? 'mac' : /Windows/.test(ua) ? 'windows' : /Linux|X11|CrOS/.test(ua) ? 'linux' : 'other';
  let browser = 'other';
  if (/EdgiOS|EdgA|Edg\//.test(ua)) browser = 'edge';
  else if (/OPR\/|OPiOS|Opera/.test(ua)) browser = 'opera';
  else if (/SamsungBrowser/.test(ua)) browser = 'samsung';
  else if (/FxiOS|Firefox\//.test(ua)) browser = 'firefox';
  else if (/CriOS|Chrome\/|Chromium\//.test(ua)) browser = 'chrome';
  else if (/Safari\//.test(ua) && /Version\//.test(ua)) browser = 'safari';
  const version = Number(/(?:Version|Chrome|CriOS|Firefox|FxiOS|Edg|EdgA|EdgiOS)\/(\d+)/.exec(ua)?.[1]) || 0;
  return { os, browser, version, mobile: os === 'ios' || os === 'android' };
}

/**
 * Whether the page runs as an installed app. `navigator.standalone` is Apple's flag; every
 * installed display mode counts, as the browser chrome is not what the user is looking at.
 */
export function isStandalone({ matchMedia, navigatorStandalone } = {}) {
  if (navigatorStandalone === true) return true;
  if (!matchMedia) return false;
  return ['standalone', 'fullscreen', 'minimal-ui', 'window-controls-overlay'].some((m) => matchMedia(`(display-mode: ${m})`)?.matches);
}
