//! Calendar blocks, working hours, planning and the timeline against the legacy runtime's results.
//! The golden outcomes were recorded with `TZ=Europe/Kyiv`, so this binary runs in that zone too
//! (it spans both 2031 daylight-saving changes).
mod common;
use serde_json::json;
use tasktracker::domain::calendar;

fn init_tz() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("TZ", "Europe/Kyiv"));
}

#[test]
fn calendar_blocks_planning_and_timeline_match_legacy_outcomes() {
    init_tz();
    let dir = tempfile::tempdir().unwrap();
    let mut conn = tasktracker::db::open(&dir.path().join("c.db")).unwrap();
    common::replay(
        "test/characterization/scenarios/calendar.json",
        "test/characterization/golden/calendar.json",
        &mut conn,
        common::dispatch_tasks_cal,
    );
}

#[test]
fn a_batch_with_one_bad_block_creates_none() {
    init_tz();
    let dir = tempfile::tempdir().unwrap();
    let mut conn = tasktracker::db::open(&dir.path().join("c.db")).unwrap();
    let list = json!([
        { "title": "fine", "startAt": "2031-05-01T10:00", "endAt": "2031-05-01T11:00" },
        { "title": "late", "startAt": "2031-05-01T12:00", "endAt": "2031-05-01T11:00" }
    ]);
    let err = calendar::create_blocks(&mut conn, Some(&list)).unwrap_err();
    assert_eq!(err.message, "A block has to end after it starts");
    assert_eq!(
        conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM blocks", [], |r| r.get(0))
            .unwrap(),
        0
    );
}
