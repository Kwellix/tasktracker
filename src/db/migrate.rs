//! Schema v1–v14. Each step runs in its own `BEGIN IMMEDIATE` transaction that also bumps
//! `user_version`; the version is read *after* the write lock is held, so concurrent
//! initializers serialize and never apply a step twice.
use super::DbError;
use rusqlite::{Connection, Transaction, TransactionBehavior};

pub const LATEST: i64 = 14;

pub type Step = fn(&Transaction) -> rusqlite::Result<()>;

/// Steps in order; index + 1 is the schema version the step produces.
pub const STEPS: [Step; LATEST as usize] =
    [v1, v2, v3, v4, v5, v6, v7, v8, v9, v10, v11, v12, v13, v14];

pub fn migrate(conn: &mut Connection, path: &str) -> Result<(), DbError> {
    run_steps(conn, path, &STEPS)
}

pub fn run_steps(conn: &mut Connection, path: &str, steps: &[Step]) -> Result<(), DbError> {
    let latest = steps.len() as i64;
    loop {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > latest {
            return Err(DbError::FutureSchema {
                path: path.into(),
                found: version,
                supported: latest,
            });
        }
        if version == latest {
            return Ok(());
        }
        steps[version as usize](&tx)?;
        tx.execute_batch(&format!("PRAGMA user_version = {}", version + 1))?;
        tx.commit()?;
    }
}

const V1: &str = "
CREATE TABLE columns (
  id         INTEGER PRIMARY KEY,
  name       TEXT    NOT NULL,
  color      TEXT    NOT NULL DEFAULT 'slate',
  position   REAL    NOT NULL,
  hidden     INTEGER NOT NULL DEFAULT 0,
  is_done    INTEGER NOT NULL DEFAULT 0,
  created_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE tasks (
  id               INTEGER PRIMARY KEY,
  column_id        INTEGER NOT NULL REFERENCES columns(id),
  title            TEXT    NOT NULL,
  description      TEXT    NOT NULL DEFAULT '',
  note             TEXT    NOT NULL DEFAULT '',
  priority         TEXT    NOT NULL DEFAULT 'none',
  due_at           TEXT,
  due_has_time     INTEGER NOT NULL DEFAULT 0,
  time_spent       INTEGER NOT NULL DEFAULT 0,
  timer_started_at TEXT,
  position         REAL    NOT NULL,
  archived         INTEGER NOT NULL DEFAULT 0,
  archived_at      TEXT,
  completed_at     TEXT,
  created_at       TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at       TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX tasks_board ON tasks(archived, column_id, position);
CREATE INDEX tasks_due ON tasks(archived, due_at);
CREATE TABLE subtasks (
  id         INTEGER PRIMARY KEY,
  task_id    INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  title      TEXT    NOT NULL,
  done       INTEGER NOT NULL DEFAULT 0,
  position   REAL    NOT NULL,
  created_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX subtasks_task ON subtasks(task_id, position);
";

fn v1(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(V1)?;
    // Seed: four default columns (the last one is the done column) and a welcome board.
    let columns = [
        ("Open", "blue", 0),
        ("In Progress", "amber", 0),
        ("Follow-up", "violet", 0),
        ("Done", "green", 1),
    ];
    let mut ids = Vec::new();
    for (i, (name, color, done)) in columns.iter().enumerate() {
        tx.execute(
            "INSERT INTO columns (name, color, position, is_done) VALUES (?, ?, ?, ?)",
            rusqlite::params![name, color, (i as f64 + 1.0) * 1024.0, done],
        )?;
        ids.push(tx.last_insert_rowid());
    }
    type Welcome = (
        usize,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Option<i64>,
        &'static [&'static str],
    );
    let welcome: [Welcome; 4] = [
        (0, "Welcome to your board 👋", "Click any card to open it. Everything autosaves — there is no Save button.", "Tip: press N anywhere to add a task, / to search.", "medium", Some(0), &["Open this card", "Tick this subtask", "Drag the card to another column"]),
        (0, "Try a theme", "Use the palette icon in the top bar — Paper, Old Money, Nord, Midnight and more.", "", "low", Some(2), &[]),
        (1, "Connect your AI agent", "Run the MCP server so your agent can read and update this board. See the README.", "", "high", Some(7), &["Add the MCP server to your agent", "Ask it: \"what is on my board?\""]),
        (2, "Waiting on someone? Park it here", "Follow-up is for tasks that are blocked or waiting. Rename or remove any column from its ⋯ menu.", "", "none", None, &[]),
    ];
    for (i, (col, title, desc, note, prio, due_in, subs)) in welcome.iter().enumerate() {
        // Local calendar date, like the legacy seed's localDate().
        tx.execute(
            "INSERT INTO tasks (column_id, title, description, note, priority, due_at, position) \
             VALUES (?, ?, ?, ?, ?, CASE WHEN ?6 IS NULL THEN NULL ELSE date('now','localtime', '+' || ?6 || ' day') END, ?7)",
            rusqlite::params![ids[*col], title, desc, note, prio, due_in, (i as f64 + 1.0) * 1024.0],
        )?;
        let task = tx.last_insert_rowid();
        for (j, s) in subs.iter().enumerate() {
            tx.execute(
                "INSERT INTO subtasks (task_id, title, position) VALUES (?, ?, ?)",
                rusqlite::params![task, s, (j as f64 + 1.0) * 1024.0],
            )?;
        }
    }
    Ok(())
}

/// v2: projects — every column belongs to a project; the existing board becomes the first one.
fn v2(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
CREATE TABLE projects (
  id          INTEGER PRIMARY KEY,
  name        TEXT    NOT NULL,
  icon        TEXT    NOT NULL DEFAULT '📋',
  color       TEXT    NOT NULL DEFAULT 'blue',
  description TEXT    NOT NULL DEFAULT '',
  position    REAL    NOT NULL,
  archived    INTEGER NOT NULL DEFAULT 0,
  created_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
ALTER TABLE columns ADD COLUMN project_id INTEGER REFERENCES projects(id);
CREATE INDEX columns_project ON columns(project_id, position);
",
    )?;
    tx.execute(
        "INSERT INTO projects (name, icon, color, position) VALUES (?, ?, ?, ?)",
        rusqlite::params!["My Tasks", "✅", "blue", 1024],
    )?;
    let pid = tx.last_insert_rowid();
    tx.execute("UPDATE columns SET project_id = ?", [pid])?;
    Ok(())
}

/// v3: app settings, Web Push subscriptions, and a log so each reminder fires once.
fn v3(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE push_subscriptions (
  endpoint   TEXT PRIMARY KEY,
  keys       TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE reminders_sent (
  task_id INTEGER NOT NULL,
  kind    TEXT    NOT NULL,
  due_at  TEXT    NOT NULL,
  sent_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  PRIMARY KEY (task_id, kind, due_at)
);
",
    )
}

/// v4: tags shared by tasks and projects (names unique regardless of case), and project priority.
fn v4(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
ALTER TABLE projects ADD COLUMN priority TEXT NOT NULL DEFAULT 'none';
CREATE TABLE tags (
  id         INTEGER PRIMARY KEY,
  name       TEXT    NOT NULL UNIQUE COLLATE NOCASE,
  color      TEXT    NOT NULL DEFAULT 'slate',
  created_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE task_tags (
  task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  tag_id  INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY (task_id, tag_id)
);
CREATE TABLE project_tags (
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  tag_id     INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY (project_id, tag_id)
);
CREATE INDEX task_tags_tag ON task_tags(tag_id);
CREATE INDEX project_tags_tag ON project_tags(tag_id);
",
    )
}

/// v5: optional start date (a whole day).
fn v5(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch("ALTER TABLE tasks ADD COLUMN start_at TEXT;")
}

/// v6: changes agents propose while "ask me first" is on.
fn v6(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
CREATE TABLE proposals (
  id         INTEGER PRIMARY KEY,
  agent      TEXT    NOT NULL DEFAULT 'An agent',
  actions    TEXT    NOT NULL,
  items      TEXT    NOT NULL,
  status     TEXT    NOT NULL DEFAULT 'pending',
  result     TEXT,
  created_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  decided_at TEXT
);
CREATE INDEX proposals_status ON proposals(status, id);
",
    )
}

/// v7: agents' expiring "working on it" claims, and what each request was based on.
fn v7(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
CREATE TABLE claims (
  task_id    INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
  agent      TEXT    NOT NULL,
  session    TEXT    NOT NULL,
  note       TEXT    NOT NULL DEFAULT '',
  claimed_at TEXT    NOT NULL,
  expires_at TEXT    NOT NULL
);
CREATE INDEX claims_session ON claims(session);
ALTER TABLE proposals ADD COLUMN session TEXT;
ALTER TABLE proposals ADD COLUMN basis TEXT;
",
    )
}

/// v8: optional task estimates and per-project hourly rate.
fn v8(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
ALTER TABLE tasks ADD COLUMN estimate_minutes INTEGER;
ALTER TABLE projects ADD COLUMN hourly_rate REAL;
ALTER TABLE projects ADD COLUMN currency TEXT NOT NULL DEFAULT 'USD';
",
    )
}

/// v9: repeating tasks.
fn v9(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
ALTER TABLE tasks ADD COLUMN repeat TEXT;
ALTER TABLE tasks ADD COLUMN repeat_of INTEGER;
",
    )
}

/// v10: any change to the next task in a series unlinks it from the one before.
fn v10(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
CREATE TRIGGER tasks_repeat_touched AFTER UPDATE ON tasks
WHEN OLD.repeat_of IS NOT NULL AND NEW.repeat_of IS OLD.repeat_of
BEGIN
  UPDATE tasks SET repeat_of = NULL WHERE id = NEW.id;
END;
",
    )
}

/// v11: the calendar — time blocks.
fn v11(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
CREATE TABLE blocks (
  id           INTEGER PRIMARY KEY,
  kind         TEXT    NOT NULL DEFAULT 'busy',
  title        TEXT    NOT NULL DEFAULT '',
  note         TEXT    NOT NULL DEFAULT '',
  task_id      INTEGER REFERENCES tasks(id) ON DELETE CASCADE,
  all_day      INTEGER NOT NULL DEFAULT 0,
  start_at     TEXT    NOT NULL,
  end_at       TEXT    NOT NULL,
  repeat       TEXT,
  repeat_until TEXT,
  skips        TEXT    NOT NULL DEFAULT '[]',
  created_at   TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at   TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX blocks_end ON blocks(end_at);
CREATE INDEX blocks_task ON blocks(task_id);
",
    )
}

/// v12 (additive): per-task hidden detail fields; old tables and keys stay untouched.
fn v12(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
CREATE TABLE task_hidden_fields (
  task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  field   TEXT    NOT NULL,
  PRIMARY KEY (task_id, field)
);
",
    )
}

/// v13: hidden detail fields are a project presentation preference. Fold any v12 per-task
/// choices in a project into the project union and drop the old per-task table.
fn v13(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
CREATE TABLE project_hidden_fields (
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  field      TEXT    NOT NULL,
  PRIMARY KEY (project_id, field)
);
INSERT OR IGNORE INTO project_hidden_fields (project_id, field)
  SELECT DISTINCT c.project_id, h.field
  FROM task_hidden_fields h
  JOIN tasks t ON t.id = h.task_id
  JOIN columns c ON c.id = t.column_id;
DROP TABLE task_hidden_fields;
",
    )
}

/// v14: an optional downloaded image replaces a project's emoji icon. The bytes live in the
/// database so a backup/restore moves the icon with the project; deleting a project cascades.
fn v14(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(
        "
ALTER TABLE projects ADD COLUMN icon_image_version TEXT;
CREATE TABLE project_icons (
  project_id INTEGER PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
  mime       TEXT    NOT NULL,
  data       BLOB    NOT NULL,
  updated_at TEXT    NOT NULL
);
",
    )
}
