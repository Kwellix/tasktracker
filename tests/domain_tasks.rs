//! Tasks, subtasks, moves, repeats and timers must behave like the legacy data layer.
mod common;
use rusqlite::Connection;
use serde_json::json;
use tasktracker::domain::tasks::{self, ListFilter, MoveTo};
use tasktracker::domain::{projects, AppError};

fn open() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let conn = tasktracker::db::open(&dir.path().join("t.db")).unwrap();
    (dir, conn)
}

#[test]
fn tasks_subtasks_moves_repeats_and_timers_match_legacy_outcomes() {
    let (_dir, mut conn) = open();
    common::replay(
        "test/characterization/scenarios/tasks.json",
        "test/characterization/golden/tasks.json",
        &mut conn,
        common::dispatch_tasks,
    );
}

#[test]
fn tag_filters_ordering_overdue_and_estimates_match_legacy_outcomes() {
    let (_dir, mut conn) = open();
    common::replay(
        "test/characterization/scenarios/tasks-filters.json",
        "test/characterization/golden/tasks-filters.json",
        &mut conn,
        common::dispatch_tasks,
    );
}

#[test]
fn due_within_days_includes_date_only_deadlines_through_the_local_nth_day() {
    let (_dir, conn) = open();
    let day7: String = conn
        .query_row("SELECT date('now','localtime','+7 day')", [], |r| r.get(0))
        .unwrap();
    let day8: String = conn
        .query_row("SELECT date('now','localtime','+8 day')", [], |r| r.get(0))
        .unwrap();
    conn.execute(
        "INSERT INTO tasks (column_id, title, due_at, due_has_time, position) VALUES (1, 'date only day 7', ?, 0, 9001)",
        [&day7],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO tasks (column_id, title, due_at, due_has_time, position) VALUES (1, 'date only day 8', ?, 0, 9002)",
        [&day8],
    )
    .unwrap();
    let filter = ListFilter {
        due_within_days: Some(7.0),
        ..Default::default()
    };
    let titles: Vec<String> = tasks::list(&conn, &filter)
        .unwrap()
        .into_iter()
        .map(|t| t.title)
        .collect();
    for expected in [
        "Welcome to your board 👋",
        "Connect your AI agent",
        "date only day 7",
    ] {
        assert!(
            titles.iter().any(|t| t == expected),
            "{expected} should be due within 7 local days: {titles:?}"
        );
    }
    assert!(
        !titles.iter().any(|t| t == "date only day 8"),
        "day 8 is outside the local 7-day window: {titles:?}"
    );
}

#[test]
fn completing_a_repeating_task_rolls_back_when_the_next_one_cannot_be_created() {
    let (_dir, mut conn) = open();
    conn.execute_batch(
        "UPDATE tasks SET title = 'boom', repeat = 'daily', due_at = '2031-01-01' WHERE id = 1;
         CREATE TRIGGER no_boom BEFORE INSERT ON tasks WHEN NEW.title = 'boom' BEGIN SELECT RAISE(ABORT, 'injected failure'); END;",
    )
    .unwrap();
    let err = tasks::complete(&mut conn, 1).unwrap_err();
    assert_eq!(err.status, 500);
    assert!(err.message.contains("injected failure"), "{}", err.message);
    let (col, repeat, completed, count): (i64, Option<String>, Option<String>, i64) = conn
        .query_row("SELECT column_id, repeat, completed_at, (SELECT COUNT(*) FROM tasks) FROM tasks WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap();
    assert_eq!(
        (col, repeat.as_deref(), completed, count),
        (1, Some("daily"), None, 4),
        "the move, the repeat flag and the new task must all roll back together"
    );
}

#[test]
fn cross_project_move_keeps_its_status_and_tasks_are_not_lost() {
    let (_dir, mut conn) = open();
    let p = projects::create(&mut conn, &json!({ "name": "Other" })).unwrap();
    let moved = tasks::move_task(
        &mut conn,
        3,
        &MoveTo::from_json(&json!({ "projectId": p.id })),
    )
    .unwrap();
    let col: String = conn
        .query_row(
            "SELECT name FROM columns WHERE id = ?",
            [moved.column_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(col, "In Progress");
    let err = tasks::get(&conn, 99).unwrap_err();
    assert_eq!(err, AppError::not_found("Task 99 not found"));
}
