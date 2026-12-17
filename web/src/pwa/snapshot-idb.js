// IndexedDB backend for the snapshot store: one database, `meta` (small, listable) and `data`
// (JSON text) object stores so bounds can be enforced without reading every body.
export const DB_NAME = 'tasktracker-offline';
export const DB_VERSION = 1;

function openDb(idb) {
  return new Promise((resolve, reject) => {
    const req = idb.open(DB_NAME, DB_VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains('meta')) db.createObjectStore('meta', { keyPath: 'key' });
      if (!db.objectStoreNames.contains('data')) db.createObjectStore('data', { keyPath: 'key' });
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error || new Error('IndexedDB could not be opened'));
    req.onblocked = () => reject(new Error('IndexedDB is blocked by another tab'));
  });
}

const done = (tx) =>
  new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error);
    tx.onabort = () => reject(tx.error || new Error('IndexedDB transaction aborted'));
  });
const result = (req) =>
  new Promise((resolve, reject) => {
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });

export function idbBackend(idb = globalThis.indexedDB) {
  let dbp = null;
  const db = () => {
    if (!idb) return Promise.reject(new Error('IndexedDB is not available'));
    dbp ||= openDb(idb).catch((e) => ((dbp = null), Promise.reject(e)));
    return dbp;
  };
  return {
    async list() {
      const d = await db();
      return result(d.transaction('meta').objectStore('meta').getAll());
    },
    async get(key) {
      const d = await db();
      const tx = d.transaction(['meta', 'data']);
      const [meta, data] = await Promise.all([result(tx.objectStore('meta').get(key)), result(tx.objectStore('data').get(key))]);
      return meta && data ? { meta, body: data.body } : null;
    },
    async put(meta, body) {
      const d = await db();
      const tx = d.transaction(['meta', 'data'], 'readwrite');
      tx.objectStore('data').put({ key: meta.key, body });
      tx.objectStore('meta').put(meta);
      await done(tx);
    },
    async touch(meta) {
      const d = await db();
      const tx = d.transaction('meta', 'readwrite');
      tx.objectStore('meta').put(meta);
      await done(tx);
    },
    async delete(keys) {
      if (!keys.length) return;
      const d = await db();
      const tx = d.transaction(['meta', 'data'], 'readwrite');
      for (const k of keys) (tx.objectStore('meta').delete(k), tx.objectStore('data').delete(k));
      await done(tx);
    },
    async clear() {
      const d = await db();
      const tx = d.transaction(['meta', 'data'], 'readwrite');
      tx.objectStore('meta').clear();
      tx.objectStore('data').clear();
      await done(tx);
    },
    /** Delete the whole database (used when offline data is switched off). */
    async destroy() {
      if (dbp) (await dbp.catch(() => null))?.close();
      dbp = null;
      if (!idb) return;
      await new Promise((resolve) => {
        const r = idb.deleteDatabase(DB_NAME);
        r.onsuccess = r.onerror = r.onblocked = () => resolve();
      });
    },
  };
}
