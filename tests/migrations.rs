//! Migration behaviour: fresh/early/populated databases, repeat and concurrent initialization,
//! future schemas and failed steps, compared with the legacy runtime's own output.
use rusqlite::{types::ValueRef, Connection};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tasktracker::db::{self, migrate, DbError};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("test/characterization/fixtures/legacy-v11.db")
}

fn version(c: &Connection) -> i64 {
    c.query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

fn count(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn fk_violations(c: &Connection) -> i64 {
    c.prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |_| Ok(()))
        .unwrap()
        .count() as i64
}

fn tables(c: &Connection) -> Vec<String> {
    let mut s = c.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name").unwrap();
    s.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Every row of a table as JSON, ordered by all columns, so before/after states compare exactly.
fn rows(c: &Connection, table: &str) -> Vec<Value> {
    let mut s = c
        .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
        .unwrap();
    let keep: Vec<usize> = s
        .column_names()
        .iter()
        .enumerate()
        .filter(|(_, name)| **name != "icon_image_version")
        .map(|(i, _)| i)
        .collect();
    s.query_map([], |r| {
        Ok(Value::Array(
            keep.iter()
                .map(|i| match r.get_ref(*i).unwrap() {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(v) => json!(v),
                    ValueRef::Real(v) => json!(v),
                    ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                    ValueRef::Blob(b) => json!(b.len()),
                })
                .collect(),
        ))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn schema(c: &Connection) -> Vec<(String, String, String)> {
    let mut s = c.prepare("SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name").unwrap();
    s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn fresh_database_is_seeded_and_consistent() {
    let dir = tmp();
    let c = db::open(&dir.path().join("fresh.db")).unwrap();
    assert_eq!(version(&c), migrate::LATEST);
    assert_eq!(count(&c, "SELECT COUNT(*) FROM projects"), 1);
    assert_eq!(count(&c, "SELECT COUNT(*) FROM tasks"), 4);
    assert_eq!(count(&c, "SELECT COUNT(*) FROM subtasks"), 5);
    let names: Vec<String> = c
        .prepare("SELECT name FROM columns ORDER BY position")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(names, ["Open", "In Progress", "Follow-up", "Done"]);
    assert_eq!(
        count(
            &c,
            "SELECT COUNT(*) FROM columns WHERE is_done = 1 AND name = 'Done'"
        ),
        1
    );
    assert_eq!(
        count(&c, "SELECT COUNT(*) FROM columns WHERE project_id IS NULL"),
        0
    );
    assert_eq!(
        c.query_row::<String, _, _>("SELECT name FROM projects", [], |r| r.get(0))
            .unwrap(),
        "My Tasks"
    );
    // Welcome task due today is a local calendar date, like the legacy seed.
    let today: String = c
        .query_row("SELECT date('now','localtime')", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        c.query_row::<String, _, _>("SELECT due_at FROM tasks WHERE position = 1024", [], |r| r
            .get(0))
            .unwrap(),
        today
    );
    assert_eq!(count(&c, "SELECT COUNT(*) FROM project_hidden_fields"), 0);
    assert_eq!(fk_violations(&c), 0);
    assert_eq!(
        c.query_row::<String, _, _>("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap(),
        "wal"
    );
    assert_eq!(count(&c, "PRAGMA foreign_keys"), 1);
    assert_eq!(count(&c, "PRAGMA busy_timeout"), 5000);
}

#[test]
fn schema_matches_the_legacy_runtime() {
    let baseline: Value =
        serde_json::from_str(include_str!("../test/characterization/baseline.json")).unwrap();
    let legacy: Vec<(String, String, String)> = baseline["db"]["schema"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["type"].as_str().unwrap().into(),
                r["name"].as_str().unwrap().into(),
                r["sql"].as_str().unwrap_or("").into(),
            )
        })
        .collect();
    assert_eq!(baseline["db"]["user_version"], 11);
    let dir = tmp();
    let c = db::open(&dir.path().join("s.db")).unwrap();
    let ours: Vec<_> = schema(&c)
        .into_iter()
        .filter(|(_, n, _)| {
            !n.starts_with("project_hidden_fields")
                && !n.starts_with("task_hidden_fields")
                && n != "project_icons"
                && !n.contains("autoindex")
        })
        .collect();
    let legacy: Vec<_> = legacy
        .into_iter()
        .filter(|(_, n, _)| !n.contains("autoindex"))
        .collect();
    assert_eq!(ours.len(), legacy.len());
    // Stored DDL text differs only in indentation; compare token streams.
    let squash = |t: &(String, String, String)| {
        (
            t.0.clone(),
            t.1.clone(),
            t.2.replace(", icon_image_version TEXT", "")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        )
    };
    for (a, b) in ours.iter().map(squash).zip(legacy.iter().map(squash)) {
        assert_eq!(
            a, b,
            "v1–v11 DDL must be identical to the legacy migrations (v12 is additive)"
        );
    }
}

#[test]
fn early_pre_project_database_gains_a_default_project() {
    let dir = tmp();
    let path = dir.path().join("early.db");
    {
        let mut c = Connection::open(&path).unwrap();
        db::configure(&c).unwrap();
        migrate::run_steps(&mut c, "early", &migrate::STEPS[..1]).unwrap();
        assert_eq!(version(&c), 1);
        c.execute(
            "INSERT INTO tasks (column_id, title, position) VALUES (1, 'kept from v1', 9999)",
            [],
        )
        .unwrap();
    }
    let c = db::open(&path).unwrap();
    assert_eq!(version(&c), migrate::LATEST);
    assert_eq!(
        count(
            &c,
            "SELECT COUNT(*) FROM tasks WHERE title = 'kept from v1'"
        ),
        1
    );
    assert_eq!(count(&c, "SELECT COUNT(*) FROM tasks"), 5, "no second seed");
    assert_eq!(count(&c, "SELECT COUNT(*) FROM projects"), 1);
    assert_eq!(
        count(
            &c,
            "SELECT COUNT(*) FROM columns WHERE project_id = (SELECT id FROM projects)"
        ),
        4
    );
    assert_eq!(fk_violations(&c), 0);
}

#[test]
fn populated_legacy_v11_database_is_preserved() {
    let dir = tmp();
    let path = dir.path().join("legacy.db");
    std::fs::copy(fixture(), &path).unwrap();
    let before = Connection::open(&path).unwrap();
    assert_eq!(version(&before), 11);
    let names = tables(&before);
    let snapshot: Vec<(String, Vec<Value>)> = names
        .iter()
        .map(|t| (t.clone(), rows(&before, t)))
        .collect();
    assert!(snapshot.iter().any(|(t, r)| t == "tasks" && r.len() == 6));
    drop(before);

    let c = db::open(&path).unwrap();
    assert_eq!(version(&c), migrate::LATEST);
    for (t, expected) in &snapshot {
        assert_eq!(&rows(&c, t), expected, "table {t} changed during migration");
    }
    // Stored settings, VAPID keys, subscriptions and the reminder log survive untouched.
    let vapid: String = c
        .query_row("SELECT value FROM settings WHERE key = 'vapid'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&vapid).unwrap(),
        json!({"publicKey": "SYNTHETIC-PUBLIC-KEY", "privateKey": "SYNTHETIC-PRIVATE-KEY"})
    );
    assert_eq!(count(&c, "SELECT COUNT(*) FROM push_subscriptions"), 1);
    assert_eq!(count(&c, "SELECT COUNT(*) FROM reminders_sent"), 1);
    assert_eq!(count(&c, "SELECT COUNT(*) FROM project_hidden_fields"), 0);
    assert_eq!(fk_violations(&c), 0);
    // v10's trigger is still in force: touching a repeat follow-up unlinks it.
    c.execute(
        "UPDATE tasks SET repeat_of = 1 WHERE title = 'Repeating'",
        [],
    )
    .unwrap();
    c.execute("UPDATE tasks SET note = 'x' WHERE title = 'Repeating'", [])
        .unwrap();
    assert_eq!(
        c.query_row::<Option<i64>, _, _>(
            "SELECT repeat_of FROM tasks WHERE title = 'Repeating'",
            [],
            |r| r.get(0)
        )
        .unwrap(),
        None
    );
}

#[test]
fn v12_task_hidden_fields_fold_into_project_visibility() {
    let dir = tmp();
    let path = dir.path().join("v12-preferences.db");
    {
        let mut c = Connection::open(&path).unwrap();
        db::configure(&c).unwrap();
        migrate::run_steps(&mut c, "v12", &migrate::STEPS[..12]).unwrap();
        assert_eq!(version(&c), 12);
        c.execute_batch(
            "INSERT INTO task_hidden_fields (task_id, field) VALUES
               (1, 'dueAt'), (2, 'dueAt'), (2, 'note'), (3, 'description');",
        )
        .unwrap();
    }
    let c = db::open(&path).unwrap();
    assert_eq!(version(&c), migrate::LATEST);
    let hidden: Vec<(i64, String)> = c
        .prepare("SELECT project_id, field FROM project_hidden_fields ORDER BY project_id, field")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        hidden,
        vec![
            (1, "description".to_string()),
            (1, "dueAt".to_string()),
            (1, "note".to_string())
        ]
    );
    assert_eq!(
        count(
            &c,
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'task_hidden_fields'"
        ),
        0
    );
    // Every task in the project now reports the project's hidden fields in render order.
    for id in 1..=4 {
        let task = tasktracker::domain::tasks::get(&c, id).unwrap();
        assert_eq!(
            task.hidden_fields,
            ["dueAt", "description", "note"],
            "task {id}"
        );
    }
    assert_eq!(fk_violations(&c), 0);
}

#[test]
fn second_initialization_changes_nothing() {
    let dir = tmp();
    let path = dir.path().join("twice.db");
    let first = {
        let c = db::open(&path).unwrap();
        tables(&c)
            .iter()
            .map(|t| (t.clone(), rows(&c, t)))
            .collect::<Vec<_>>()
    };
    let c = db::open(&path).unwrap();
    let second: Vec<_> = tables(&c)
        .iter()
        .map(|t| (t.clone(), rows(&c, t)))
        .collect();
    assert_eq!(first, second);
    assert_eq!(version(&c), migrate::LATEST);
}

#[test]
fn concurrent_initialization_seeds_once() {
    let dir = tmp();
    let path = dir.path().join("race.db");
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let (p, b) = (path.clone(), barrier.clone());
            std::thread::spawn(move || {
                b.wait();
                db::open(&p).map(|_| ()).map_err(|e| e.to_string())
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap().unwrap();
    }
    let c = Connection::open(&path).unwrap();
    assert_eq!(version(&c), migrate::LATEST);
    assert_eq!(count(&c, "SELECT COUNT(*) FROM projects"), 1);
    assert_eq!(count(&c, "SELECT COUNT(*) FROM columns"), 4);
    assert_eq!(count(&c, "SELECT COUNT(*) FROM tasks"), 4);
    assert_eq!(fk_violations(&c), 0);
}

#[test]
fn future_schema_is_rejected_and_left_untouched() {
    let dir = tmp();
    let path = dir.path().join("future.db");
    {
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "CREATE TABLE marker (x); INSERT INTO marker VALUES (1); PRAGMA user_version = 99;",
        )
        .unwrap();
    }
    match db::open(&path) {
        Err(DbError::FutureSchema {
            found: 99,
            supported,
            ..
        }) => assert_eq!(supported, migrate::LATEST),
        other => panic!("expected FutureSchema, got {other:?}"),
    }
    let c = Connection::open(&path).unwrap();
    assert_eq!(version(&c), 99);
    assert_eq!(tables(&c), ["marker"]);
}

fn failing_step(tx: &rusqlite::Transaction) -> rusqlite::Result<()> {
    tx.execute_batch("CREATE TABLE half_done (x); INSERT INTO half_done VALUES (1); ALTER TABLE projects ADD COLUMN broken TEXT;")?;
    tx.execute_batch("THIS IS NOT SQL")
}

#[test]
fn v14_adds_project_icon_image_storage_to_existing_projects() {
    let dir = tmp();
    let path = dir.path().join("v13-icons.db");
    {
        let mut c = Connection::open(&path).unwrap();
        db::configure(&c).unwrap();
        migrate::run_steps(&mut c, "v13", &migrate::STEPS[..13]).unwrap();
        assert_eq!(version(&c), 13);
    }
    let c = db::open(&path).unwrap();
    assert_eq!(version(&c), migrate::LATEST);
    assert!(tables(&c).contains(&"project_icons".to_string()));
    assert_eq!(
        count(
            &c,
            "SELECT COUNT(*) FROM pragma_table_info('projects') WHERE name = 'icon_image_version'"
        ),
        1
    );
    assert_eq!(
        count(
            &c,
            "SELECT COUNT(*) FROM projects WHERE icon_image_version IS NOT NULL"
        ),
        0
    );
    assert_eq!(count(&c, "SELECT COUNT(*) FROM project_icons"), 0);
    assert_eq!(fk_violations(&c), 0);
}

#[test]
fn failed_step_commits_nothing_and_keeps_earlier_steps() {
    let dir = tmp();
    let path = dir.path().join("fail.db");
    let mut c = Connection::open(&path).unwrap();
    db::configure(&c).unwrap();
    let steps: [migrate::Step; 3] = [migrate::STEPS[0], migrate::STEPS[1], failing_step];
    assert!(migrate::run_steps(&mut c, "fail", &steps).is_err());
    assert_eq!(version(&c), 2, "earlier steps stay committed");
    assert!(!tables(&c).contains(&"half_done".to_string()));
    assert_eq!(
        count(
            &c,
            "SELECT COUNT(*) FROM pragma_table_info('projects') WHERE name = 'broken'"
        ),
        0
    );
    // A later run with the real steps resumes from the last good version.
    migrate::migrate(&mut c, "fail").unwrap();
    assert_eq!(version(&c), migrate::LATEST);
}
