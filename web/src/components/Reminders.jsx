import { useCallback, useEffect, useState } from 'react';
import { Bell, BellOff, BellRing, Download, HardDrive, Send } from 'lucide-react';
import { toast } from 'sonner';
import {
  disablePush,
  enablePush,
  promptInstall,
  pushInfo,
  retryPushRegistration,
  useInstallState,
  viewOfPushInfo,
} from '../pwa';
import { clearSnapshots, OFFLINE_KEY, setSnapshotEnabled, snapshotStats, useOfflineState } from '../offline';
import { Button, cx, IconButton, Popover, PopoverContent, PopoverTrigger, Tip } from './ui';

const LEADS = [
  [15, '15 min'],
  [30, '30 min'],
  [60, '1 hour'],
  [120, '2 hours'],
  [1440, '1 day'],
];

const request = (method, url, body) =>
  fetch(url, { method, headers: body ? { 'content-type': 'application/json' } : {}, body: body ? JSON.stringify(body) : undefined }).then(async (r) => {
    const data = await r.json().catch(() => null);
    if (!r.ok) throw new Error(data?.error || `Request failed (${r.status})`);
    return data;
  });

/** Native install prompt where the browser offers one, platform instructions where it doesn't. */
export function InstallButton() {
  const { plan, native } = useInstallState();
  if (!plan.visible) return null;
  if (plan.kind === 'native' || native) {
    return (
      <Tip label="Install as an app">
        <Button variant="ghost" onClick={() => promptInstall()} aria-label="Install app">
          <Download className="size-4" /> <span className="hidden sm:inline">Install</span>
        </Button>
      </Tip>
    );
  }
  const label = plan.kind === 'insecure' ? 'Install requires HTTPS' : plan.title;
  return (
    <Popover>
      <Tip label={label}>
        <PopoverTrigger asChild>
          <Button variant="ghost" aria-label={label}>
            <Download className="size-4" /> <span className="hidden sm:inline">Install</span>
          </Button>
        </PopoverTrigger>
      </Tip>
      <PopoverContent className="w-[min(88vw,320px)] p-4">
        <h3 className="font-display text-[16px] text-fg">{plan.title}</h3>
        <p className="mt-1 text-[12.5px] leading-snug text-muted">{plan.message}</p>
        {plan.steps?.length > 0 && (
          <ol className="mt-2 list-decimal space-y-1 pl-5 text-[12.5px] leading-snug text-fg">
            {plan.steps.map((s) => (
              <li key={s}>{s}</li>
            ))}
          </ol>
        )}
      </PopoverContent>
    </Popover>
  );
}

function Switch({ checked, onChange, disabled, label }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cx(
        'relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors disabled:opacity-40',
        checked ? 'bg-accent' : 'bg-line-strong'
      )}
    >
      <span className={cx('size-4 rounded-full bg-card shadow transition-transform', checked ? 'translate-x-[18px]' : 'translate-x-0.5')} />
    </button>
  );
}

function Row({ title, hint, children }) {
  return (
    <div className="flex items-center gap-3 py-2">
      <div className="min-w-0 flex-1">
        <div className="text-[13px] text-fg">{title}</div>
        {hint && <div className="text-[11.5px] text-faint">{hint}</div>}
      </div>
      {children}
    </div>
  );
}

/** Bell in the top bar: turn reminders on for this device, choose when they fire, and offline data. */
export function RemindersButton() {
  const [open, setOpen] = useState(false);
  const [info, setInfo] = useState(null);
  useEffect(() => {
    pushInfo().then(setInfo).catch(() => {});
  }, []);
  const view = info ? viewOfPushInfo(info) : null;
  const Icon = view?.state === 'subscribed' ? BellRing : view?.state === 'denied' ? BellOff : Bell;
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <Tip label="Reminders">
        <PopoverTrigger asChild>
          <IconButton aria-label="Reminders" className={cx(view?.state === 'subscribed' && 'text-accent')}>
            <Icon className="size-4" />
          </IconButton>
        </PopoverTrigger>
      </Tip>
      <PopoverContent className="w-[min(92vw,340px)] max-h-[min(85vh,640px)] overflow-y-auto p-4">
        {open && <RemindersPanel onInfo={setInfo} />}
      </PopoverContent>
    </Popover>
  );
}

/** The reminder, push and offline controls; mounted while their surface is open. */
export function RemindersPanel({ onInfo }) {
  const [info, setInfo] = useState(null);
  const [settings, setSettings] = useState(null);
  const [busy, setBusy] = useState(false);
  const offline = useOfflineState();
  const [stats, setStats] = useState(null);

  const refreshPush = useCallback(() => {
    return pushInfo()
      .then((next) => {
        setInfo(next);
        onInfo?.(next);
      })
      .catch(() => setInfo(null));
  }, [onInfo]);

  useEffect(() => {
    refreshPush();
    request('GET', '/api/settings/reminders').then(setSettings).catch((e) => toast.error(e.message));
  }, [refreshPush]);

  useEffect(() => {
    if (offline.enabled) snapshotStats().then(setStats);
  }, [offline.enabled]);

  const view = info ? viewOfPushInfo(info) : null;

  const patch = async (p) => {
    setSettings((s) => ({ ...s, ...p }));
    try {
      setSettings(await request('PATCH', '/api/settings/reminders', p));
    } catch (e) {
      toast.error(e.message);
    }
  };

  const toggleDevice = async () => {
    setBusy(true);
    try {
      let next;
      if (view?.canDisable) next = await disablePush();
      else if (view?.state === 'server-error') next = await retryPushRegistration();
      else next = await enablePush();
      if (next === 'subscribed' || next === 'on') toast.success('Reminders are on for this device');
      else if (next === 'denied') toast.error('Notifications are blocked. Allow them in your browser’s site settings.');
      else if (next === 'install-required') toast('Add Task Tracker to your Home Screen first, then open the installed app to turn reminders on.');
      else if (next === 'insecure') toast.error('Notifications need a secure (HTTPS) address.');
      else if (next === 'error') toast.error('Could not turn on notifications. Try again.');
      await refreshPush();
    } catch (e) {
      toast.error(`Could not change notifications: ${e.message}`);
      await refreshPush();
    } finally {
      setBusy(false);
    }
  };

  const test = async () => {
    try {
      const r = await request('POST', '/api/push/test');
      if (!r.subscriptions) toast('Sent to open windows only', { description: 'Turn on notifications on this device to get them when the app is closed.' });
    } catch (e) {
      toast.error(e.message);
    }
  };

  const setOffline = async (on) => {
    await setSnapshotEnabled(on);
    setStats(on ? await snapshotStats() : null);
    if (!on) toast('Offline data cleared from this device');
  };

  const off = !settings?.enabled;

  return (
    <>
        <div className="flex items-center gap-2">
          <h3 className="font-display flex-1 text-[16px] text-fg">Reminders</h3>
          {settings && <Switch label="Reminders on" checked={settings.enabled} onChange={(v) => patch({ enabled: v })} />}
        </div>

        {/* this device */}
        <div className="mt-3 rounded-xl border border-line bg-bg/40 p-3">
          {!view ? (
            <p className="text-[12.5px] text-muted">Checking this device…</p>
          ) : view.state === 'unsupported' ? (
            <p className="text-[12.5px] text-muted">{view.message}</p>
          ) : view.state === 'install-required' || view.state === 'insecure' || view.state === 'offline' || view.state === 'denied' ? (
            <p className="text-[12.5px] text-muted">{view.message}</p>
          ) : (
            <div className="flex items-center gap-3">
              <div className="min-w-0 flex-1 text-[12.5px] leading-snug text-muted">
                {view.message}
                {view.state === 'error' && info?.error ? ` ${info.error}` : ''}
              </div>
              {view.canDisable ? (
                <Button size="sm" variant="outline" disabled={busy} onClick={toggleDevice}>
                  Turn off
                </Button>
              ) : view.canRetry ? (
                <Button size="sm" variant="primary" disabled={busy} onClick={toggleDevice}>
                  Retry
                </Button>
              ) : view.canEnable ? (
                <Button size="sm" variant="primary" disabled={busy} onClick={toggleDevice}>
                  Turn on
                </Button>
              ) : null}
            </div>
          )}
        </div>

        {settings && (
          <div className={cx('mt-2 divide-y divide-line transition-opacity', off && 'pointer-events-none opacity-40')}>
            <Row title="The day before" hint={`At ${settings.morningTime}`}>
              <Switch label="The day before" checked={settings.dayBefore} onChange={(v) => patch({ dayBefore: v })} />
            </Row>
            <Row title="On the morning it’s due" hint={`At ${settings.morningTime}`}>
              <Switch label="On the morning it's due" checked={settings.morningOf} onChange={(v) => patch({ morningOf: v })} />
            </Row>
            <Row title="Before a due time" hint="For tasks with a time">
              <select
                aria-label="How long before"
                value={settings.leadMinutes}
                disabled={!settings.hourBefore}
                onChange={(e) => patch({ leadMinutes: Number(e.target.value) })}
                className="h-7 rounded-md border border-line bg-card px-1.5 text-[12px] outline-none focus:border-accent disabled:opacity-40"
              >
                {LEADS.map(([v, l]) => (
                  <option key={v} value={v}>
                    {l}
                  </option>
                ))}
              </select>
              <Switch label="Before a due time" checked={settings.hourBefore} onChange={(v) => patch({ hourBefore: v })} />
            </Row>
            <Row title="When it becomes overdue">
              <Switch label="When overdue" checked={settings.overdue} onChange={(v) => patch({ overdue: v })} />
            </Row>
            <Row title="Before calendar blocks" hint="Meetings and booked task time">
              <select
                aria-label="How long before a block"
                value={settings.blockLead}
                disabled={!settings.blocks}
                onChange={(e) => patch({ blockLead: Number(e.target.value) })}
                className="h-7 rounded-md border border-line bg-card px-1.5 text-[12px] outline-none focus:border-accent disabled:opacity-40"
              >
                {[5, 10, 15, 30].map((m) => (
                  <option key={m} value={m}>
                    {m} min
                  </option>
                ))}
              </select>
              <Switch label="Before calendar blocks" checked={settings.blocks} onChange={(v) => patch({ blocks: v })} />
            </Row>
            <Row title="Morning reminders at">
              <input
                type="time"
                aria-label="Morning reminder time"
                value={settings.morningTime}
                onChange={(e) => e.target.value && patch({ morningTime: e.target.value })}
                className="h-7 rounded-md border border-line bg-card px-1.5 text-[12px] outline-none focus:border-accent"
              />
            </Row>
          </div>
        )}

        {/* this device's offline copy */}
        <div className="mt-3 rounded-xl border border-line bg-bg/40 p-3">
          <div className="flex items-center gap-3">
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-1.5 text-[13px] text-fg">
                <HardDrive className="size-3.5 text-muted" /> Offline data
              </div>
              <p className="mt-0.5 text-[11.5px] leading-snug text-faint">
                Save the task lists you open on this device to read them without a connection (read-only). Stored for up to 7 days, up to 20 MB.
              </p>
            </div>
            <Switch label="Offline data" checked={offline.enabled} onChange={setOffline} />
          </div>
          {offline.enabled && (
            <div className="mt-2 flex items-center justify-between gap-2 text-[11.5px] text-faint">
              <span>
                {stats ? (stats.count ? `Saved: ${stats.count} view${stats.count === 1 ? '' : 's'} (${Math.ceil(stats.bytes / 1024)} KB)` : 'Nothing saved yet — open a board or task while online.') : 'Saving…'}
                {offline.unavailable ? ` Unavailable: ${offline.unavailable}` : ''}
              </span>
              <Button size="sm" variant="ghost" onClick={async () => { await clearSnapshots(); setStats(await snapshotStats()); toast('Offline data cleared from this device'); }}>
                Clear
              </Button>
            </div>
          )}
        </div>

        <div className="mt-3 flex items-center justify-between">
          <span className="text-[11px] text-faint">Done tasks never remind you.</span>
          <Button size="sm" variant="ghost" onClick={test} disabled={view ? !view.canTest : false}>
            <Send className="size-3.5" /> Send test
          </Button>
        </div>
    </>
  );
}
