// Opt-in, read-only offline snapshots: what may be stored, how long and how much, and when a
// stored copy may be used. Pure policy plus a store core over an injectable backend.

export const SNAPSHOT_MAX_AGE_MS = 7 * 24 * 60 * 60 * 1000;
export const SNAPSHOT_MAX_BYTES = 20 * 1024 * 1024;
export const SNAPSHOT_SCHEMA = 1;

/**
 * Only these four read representations are ever stored. Anything else (settings, chat, proposals,
 * voice, calendar, tags, the live stream, other users' data, any write) has no key.
 * @returns {string|null} the snapshot key
 */
export function snapshotKey(method, url) {
  if (String(method).toUpperCase() !== 'GET') return null;
  let u;
  try {
    u = new URL(url, 'http://local.invalid');
  } catch {
    return null;
  }
  const p = u.pathname;
  if (p === '/api/home' && !u.search) return 'home';
  let m = /^\/api\/projects\/(\d+)\/board$/.exec(p);
  if (m && !u.search) return `board:${m[1]}`;
  m = /^\/api\/tasks\/(\d+)\/detail$/.exec(p);
  if (m && !u.search) return `task:${m[1]}`;
  if (p === '/api/tasks/open') {
    // pages are separate snapshots; the query is part of the identity but normalised
    const q = [...u.searchParams].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    return `open-tasks:${new URLSearchParams(q).toString()}`;
  }
  return null;
}

/**
 * A request failed. Is that a loss of connectivity (so a saved copy may stand in), as opposed to an
 * answer from the server? Only a rejected fetch or a confirmed gateway failure counts.
 * `err.status` is the HTTP status when a response arrived; `err.json` says whether our API (JSON) produced it.
 */
export function isConnectivityLoss(err) {
  if (!err) return false;
  if (err.status == null) return err.name === 'TypeError' || err.name === 'NetworkError' || err.offline === true;
  if (err.status === 502 || err.status === 504) return true;
  return err.status === 503 && err.json === false; // a proxy's error page, not our API
}

/** The server answered that this representation is gone or off limits: drop what we saved. */
export const isAuthoritativeDenial = (err) => err?.status === 401 || err?.status === 403 || err?.status === 404;

export function utf8Length(s) {
  let n = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c < 0x80) n += 1;
    else if (c < 0x800) n += 2;
    else if (c >= 0xd800 && c <= 0xdbff) {
      n += 4;
      i++;
    } else n += 3;
  }
  return n;
}

/**
 * Which stored entries must go to make room for `incoming` (key, size)? Expired ones first, then
 * least recently used. Returns `{ok:false}` when the incoming entry alone exceeds the budget.
 * @param {{key: string, size: number, savedAt: number, lastAccess: number}[]} entries
 */
export function planEviction(entries, incoming, now, { maxAgeMs = SNAPSHOT_MAX_AGE_MS, maxBytes = SNAPSHOT_MAX_BYTES } = {}) {
  const evict = [];
  const keep = [];
  for (const e of entries) {
    if (e.key === incoming?.key) continue; // replaced
    if (now - e.savedAt > maxAgeMs || e.savedAt > now + 60_000) evict.push(e.key);
    else keep.push(e);
  }
  const need = incoming?.size ?? 0;
  if (need > maxBytes) return { ok: false, evict };
  let total = keep.reduce((n, e) => n + e.size, 0) + need;
  keep.sort((a, b) => a.lastAccess - b.lastAccess || a.savedAt - b.savedAt);
  for (const e of keep) {
    if (total <= maxBytes) break;
    evict.push(e.key);
    total -= e.size;
  }
  return { ok: true, evict };
}

const isQuota = (e) => e?.name === 'QuotaExceededError' || e?.code === 22 || /quota/i.test(e?.message || '');

/**
 * @param {object} o
 * @param {{list(): Promise<any[]>, get(key: string): Promise<{meta: any, body: string}|null>, put(meta: any, body: string): Promise<void>, touch(meta: any): Promise<void>, delete(keys: string[]): Promise<void>, clear(): Promise<void>}} o.backend
 * @param {() => boolean} o.isEnabled  the user's opt-in; checked on every operation
 */
export function createSnapshotStore({ backend, isEnabled, now = Date.now, limits = {}, onUnavailable = () => {} }) {
  const max = { maxAgeMs: SNAPSHOT_MAX_AGE_MS, maxBytes: SNAPSHOT_MAX_BYTES, ...limits };
  let unavailable = null;
  const fail = (e) => {
    unavailable = e?.message || String(e);
    onUnavailable(unavailable);
  };

  async function evictFor(incoming) {
    const plan = planEviction(await backend.list(), incoming, now(), max);
    if (plan.evict.length) await backend.delete(plan.evict);
    return plan.ok;
  }

  return {
    get unavailable() {
      return unavailable;
    },
    limits: max,

    /** @returns {Promise<{data: any, savedAt: number}|null>} */
    async read(key) {
      if (!isEnabled()) return null;
      try {
        const hit = await backend.get(key);
        if (!hit || hit.meta.v !== SNAPSHOT_SCHEMA) return null;
        if (now() - hit.meta.savedAt > max.maxAgeMs || hit.meta.savedAt > now() + 60_000) {
          await backend.delete([key]);
          return null;
        }
        let data;
        try {
          data = JSON.parse(hit.body);
        } catch {
          await backend.delete([key]);
          return null;
        }
        backend.touch({ ...hit.meta, lastAccess: now() }).catch(() => {});
        return { data, savedAt: hit.meta.savedAt };
      } catch (e) {
        fail(e);
        return null;
      }
    },

    /** Store a successful read. Never throws; storage trouble marks the layer unavailable. */
    async write(key, data) {
      if (!isEnabled()) return false;
      try {
        const body = JSON.stringify(data);
        const size = utf8Length(body) + utf8Length(key) + 64;
        const t = now();
        const meta = { key, v: SNAPSHOT_SCHEMA, size, savedAt: t, lastAccess: t };
        if (!(await evictFor({ key, size }))) return false;
        try {
          await backend.put(meta, body);
        } catch (e) {
          if (!isQuota(e)) throw e;
          // the browser's own quota is tighter than ours: drop the older half once and retry
          const all = (await backend.list()).sort((a, b) => a.lastAccess - b.lastAccess);
          await backend.delete(all.slice(0, Math.ceil(all.length / 2)).map((x) => x.key));
          await backend.put(meta, body);
        }
        unavailable = null;
        return true;
      } catch (e) {
        fail(e);
        return false;
      }
    },

    async purge(key) {
      try {
        await backend.delete([key]);
      } catch (e) {
        fail(e);
      }
    },

    async clear() {
      try {
        await backend.clear();
        unavailable = null;
        return true;
      } catch (e) {
        fail(e);
        return false;
      }
    },

    /** Remove expired entries; returns usage. */
    async stats() {
      try {
        const plan = planEviction(await backend.list(), null, now(), max);
        if (plan.evict.length) await backend.delete(plan.evict);
        const left = await backend.list();
        return { count: left.length, bytes: left.reduce((n, e) => n + e.size, 0), oldest: left.reduce((m, e) => Math.min(m, e.savedAt), Infinity) };
      } catch (e) {
        fail(e);
        return { count: 0, bytes: 0, oldest: Infinity };
      }
    },
  };
}

/** In-memory backend (tests, and the fallback when IndexedDB can't be opened). */
export function memoryBackend() {
  const meta = new Map();
  const bodies = new Map();
  return {
    async list() {
      return [...meta.values()].map((m) => ({ ...m }));
    },
    async get(key) {
      return meta.has(key) ? { meta: { ...meta.get(key) }, body: bodies.get(key) } : null;
    },
    async put(m, body) {
      meta.set(m.key, { ...m });
      bodies.set(m.key, body);
    },
    async touch(m) {
      if (meta.has(m.key)) meta.set(m.key, { ...m });
    },
    async delete(keys) {
      for (const k of keys) (meta.delete(k), bodies.delete(k));
    },
    async clear() {
      meta.clear();
      bodies.clear();
    },
  };
}
