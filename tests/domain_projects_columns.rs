//! Projects, columns and tags must behave exactly like the legacy data layer (golden outcomes
//! recorded by `run-domain-scenario.mjs` from `server/db.js`).
mod common;
use serde_json::json;
use tasktracker::domain::{projects, AppError};

#[test]
fn projects_columns_and_tags_match_legacy_outcomes() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = tasktracker::db::open(&dir.path().join("p.db")).unwrap();
    common::replay(
        "test/characterization/scenarios/projects-columns.json",
        "test/characterization/golden/projects-columns.json",
        &mut conn,
        common::dispatch_core,
    );
}

#[test]
fn a_failed_write_leaves_no_partial_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = tasktracker::db::open(&dir.path().join("p.db")).unwrap();
    let err = projects::create(
        &mut conn,
        &json!({ "name": "Half", "tags": ["fine", "bad,tag"] }),
    )
    .unwrap_err();
    assert_eq!(err, AppError::bad("Tag names can’t contain commas"));
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM projects WHERE name = 'Half'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let t: i64 = conn
        .query_row("SELECT COUNT(*) FROM tags", [], |r| r.get(0))
        .unwrap();
    assert_eq!((n, t), (0, 0));
    assert_eq!(
        conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM columns", [], |r| r.get(0))
            .unwrap(),
        4
    );
}
