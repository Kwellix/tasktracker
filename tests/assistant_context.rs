//! The assistant's board and calendar snapshots against the legacy `server/chat.js` output.
//! Golden text recorded with `TZ=Europe/Kyiv LC_ALL=en_US.UTF-8` by
//! `test/characterization/run-context-scenario.mjs` on the same scenario (fixed clock, so the text
//! is compared exactly, not normalized).
mod common;
use chrono::{DateTime, Utc};
use serde_json::Value;
use tasktracker::assistant;

fn init_tz() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("TZ", "Europe/Kyiv"));
}

fn at(args: &Value) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(args["now"].as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc)
}

#[test]
fn board_calendar_and_prompt_text_match_the_legacy_snapshots() {
    init_tz();
    let dir = tempfile::tempdir().unwrap();
    let mut conn = tasktracker::db::open(&dir.path().join("c.db")).unwrap();
    let steps = common::read_json("test/characterization/scenarios/chat-context.json");
    let golden = common::read_json("test/characterization/golden/chat-context.json");
    let mut want = golden.as_array().unwrap().iter();
    let mut compared = 0;
    for (i, step) in steps.as_array().unwrap().iter().enumerate() {
        let op = step["op"].as_str().unwrap();
        let args = step["args"].as_array().cloned().unwrap_or_default();
        let got = match op {
            "boardContext" => {
                let a = &args[0];
                // projectId may be absent (home page) or any number (unknown ids match nothing)
                let project = a.get("projectId").map(common::id);
                Some(assistant::board_context(&conn, project, at(a)).unwrap())
            }
            "calendarContext" => {
                let a = &args[0];
                let days = a.get("days").map_or(7, |d| d.as_u64().unwrap() as u32);
                Some(assistant::calendar_context(&conn, at(a), days).unwrap())
            }
            "systemPrompt" => Some(assistant::system_prompt(
                args[0]["context"].as_str().unwrap(),
            )),
            "sql" => {
                conn.execute_batch(args[0].as_str().unwrap()).unwrap();
                None
            }
            "rows" => None,
            _ => {
                let r = common::dispatch_actions(&mut conn, op, &args)
                    .unwrap_or_else(|| panic!("step {i}: op {op} not implemented"));
                r.unwrap_or_else(|e| panic!("step {i}: {op} failed: {e}"));
                None
            }
        };
        if let Some(got) = got {
            let w = want.next().expect("golden entry");
            assert_eq!(w["op"], op);
            assert_eq!(
                got,
                w["text"].as_str().unwrap(),
                "step {i} ({}): {op} {}",
                step["name"],
                step["args"]
            );
            compared += 1;
        }
    }
    assert!(want.next().is_none());
    assert!(compared >= 20, "only {compared} snapshots compared");
}
