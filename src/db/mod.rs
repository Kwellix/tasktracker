//! SQLite access: connection setup and the transactional schema migrator.
pub mod migrate;

use rusqlite::Connection;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("cannot create database directory {0}: {1}")]
    CreateDir(String, std::io::Error),
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database {path} has schema version {found}, newer than the {supported} this build supports; upgrade Task Tracker or restore a matching backup")]
    FutureSchema {
        path: String,
        found: i64,
        supported: i64,
    },
}

/// Apply the connection settings every Task Tracker connection uses.
///
/// Switching a fresh file to WAL while another process is initializing it fails with
/// `SQLITE_BUSY` without consulting the busy handler, so that step is retried for as long as the
/// busy timeout would have waited.
pub fn configure(conn: &Connection) -> rusqlite::Result<()> {
    const WAIT: std::time::Duration = std::time::Duration::from_millis(5000);
    // busy_timeout first so every later statement waits on a concurrent writer.
    conn.busy_timeout(WAIT)?;
    let started = std::time::Instant::now();
    loop {
        match conn.pragma_update(None, "journal_mode", "WAL") {
            Err(rusqlite::Error::SqliteFailure(e, _))
                if matches!(
                    e.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) && started.elapsed() < WAIT =>
            {
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            other => break other?,
        }
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(())
}

/// Open (creating directories and the file as needed), configure and migrate the database.
pub fn open(path: &Path) -> Result<Connection, DbError> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .map_err(|e| DbError::CreateDir(dir.display().to_string(), e))?;
    }
    let mut conn = Connection::open(path)?;
    configure(&conn)?;
    migrate::migrate(&mut conn, &path.display().to_string())?;
    Ok(conn)
}

/// Upper bound on simultaneously open request connections (and blocking threads they occupy).
pub const MAX_CONNECTIONS: usize = 4;

/// Bounded, async-friendly access to the database. Work runs on Tokio's blocking pool, never
/// on a request thread, and at most `limit` closures run at once; extra callers wait for a
/// permit instead of piling up blocked threads. Connections are opened lazily, migrated once.
#[derive(Clone)]
pub struct Store {
    inner: std::sync::Arc<StoreInner>,
}

struct StoreInner {
    path: std::path::PathBuf,
    limit: usize,
    idle: std::sync::Mutex<Vec<Connection>>,
    permits: tokio::sync::Semaphore,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("database worker failed: {0}")]
    Worker(String),
}

impl Store {
    /// Open and migrate the database, keeping the first connection for reuse.
    pub fn open(path: &Path, limit: usize) -> Result<Self, DbError> {
        let first = open(path)?;
        Ok(Self {
            inner: std::sync::Arc::new(StoreInner {
                path: path.to_path_buf(),
                limit: limit.max(1),
                idle: std::sync::Mutex::new(vec![first]),
                permits: tokio::sync::Semaphore::new(limit.max(1)),
            }),
        })
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    /// The most closures that may run at once (and so the most connections this pool opens).
    pub fn limit(&self) -> usize {
        self.inner.limit
    }

    /// Run `f` with a connection on the blocking pool.
    pub async fn run<T, F>(&self, f: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> T + Send + 'static,
    {
        let permit = self
            .inner
            .permits
            .acquire()
            .await
            .map_err(|e| StoreError::Worker(e.to_string()))?;
        let inner = self.inner.clone();
        let joined = tokio::task::spawn_blocking(move || {
            let pooled = inner.idle.lock().unwrap_or_else(|p| p.into_inner()).pop();
            let mut conn = match pooled {
                Some(c) => c,
                None => {
                    let c = Connection::open(&inner.path).map_err(DbError::from)?;
                    configure(&c).map_err(DbError::from)?;
                    c
                }
            };
            let out = f(&mut conn);
            inner
                .idle
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(conn);
            Ok::<T, DbError>(out)
        })
        .await;
        drop(permit);
        match joined {
            Ok(r) => r.map_err(StoreError::Db),
            Err(e) => Err(StoreError::Worker(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn bounds_concurrent_access_and_survives_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("s.db"), 2).unwrap();
        let (live, peak) = (
            std::sync::Arc::new(AtomicUsize::new(0)),
            std::sync::Arc::new(AtomicUsize::new(0)),
        );
        let tasks: Vec<_> = (0..12)
            .map(|i| {
                let (store, live, peak) = (store.clone(), live.clone(), peak.clone());
                tokio::spawn(async move {
                    store
                        .run(move |c| {
                            let now = live.fetch_add(1, Ordering::SeqCst) + 1;
                            peak.fetch_max(now, Ordering::SeqCst);
                            std::thread::sleep(std::time::Duration::from_millis(20));
                            let n: i64 = c
                                .query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))
                                .unwrap();
                            live.fetch_sub(1, Ordering::SeqCst);
                            (i, n)
                        })
                        .await
                })
            })
            .collect();
        for t in tasks {
            assert_eq!(t.await.unwrap().unwrap().1, 1);
        }
        assert!(
            peak.load(Ordering::SeqCst) <= 2,
            "more than the permitted closures ran at once"
        );
        let err = store.run(|_| -> () { panic!("boom") }).await;
        assert!(matches!(err, Err(StoreError::Worker(_))));
        // The pool still works, and the permit was returned.
        assert_eq!(
            store
                .run(|c| c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0)).unwrap())
                .await
                .unwrap(),
            1
        );
    }
}
