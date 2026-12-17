// What the Install control should offer, derived from browser capabilities.

/**
 * @param {{
 *   secure: boolean,          // window.isSecureContext (localhost counts)
 *   standalone: boolean,
 *   installed?: boolean,      // `appinstalled` fired in this page
 *   nativePrompt: boolean,    // a beforeinstallprompt event is captured
 *   platform: ReturnType<import('./platform.js').detectPlatform>,
 * }} env
 * @returns {{kind: 'standalone'|'installed'|'native'|'ios-manual'|'dock-manual'|'insecure'|'none', visible: boolean, title: string, steps: string[], message: string}}
 */
export function installPlan({ secure, standalone, installed = false, nativePrompt, platform }) {
  const plan = (kind, visible, title, message, steps = []) => ({ kind, visible, title, message, steps });
  if (standalone) return plan('standalone', false, 'Installed', 'You are using the installed app.');
  if (installed) return plan('installed', false, 'Installed', 'Task Tracker was installed. Open it from your launcher or Home Screen.');
  if (!secure) {
    // untrusted LAN HTTP can never be installed; only say so where people expect to install
    return plan('insecure', platform.mobile, 'HTTPS required to install', 'Browsers only install apps (and keep reminders and offline data) from a secure address. Open Task Tracker over HTTPS, for example through a private HTTPS proxy or tunnel, instead of plain http:// on your local network.');
  }
  if (nativePrompt) return plan('native', true, 'Install Task Tracker', 'Add Task Tracker to your device as an app with its own window.');
  if (platform.os === 'ios') {
    const share = platform.browser === 'safari' ? 'Tap the Share button in Safari’s toolbar' : 'Tap the Share button in your browser (or open this page in Safari first if you can’t find it)';
    return plan('ios-manual', true, 'Add to Home Screen', 'iPhone and iPad install from the Share menu.', [share, 'Choose “Add to Home Screen”', 'Tap “Add”, then open Task Tracker from the Home Screen']);
  }
  if (platform.os === 'mac' && platform.browser === 'safari' && platform.version >= 17) {
    return plan('dock-manual', true, 'Add to Dock', 'Safari installs web apps from its File menu.', ['In the menu bar choose File → Add to Dock…', 'Confirm the name, then click Add', 'Open Task Tracker from the Dock']);
  }
  return plan('none', false, '', '');
}
