//! Scenario replay shared by the parity tests: the same `{op, args}` lists the legacy runtime
//! ran (see `test/characterization/run-domain-scenario.mjs`) are run against the Rust domain and
//! the normalized outcomes must equal the recorded legacy outcomes.
#![allow(dead_code)]
use rusqlite::{types::ValueRef, Connection};
use serde_json::{json, Value};
use std::path::Path;
use tasktracker::domain::calendar::{self, SuggestOpts, UpdateOpts};
use tasktracker::domain::tasks::{self, Archived, ListFilter, MoveTo};
use tasktracker::domain::util::js_number;
use tasktracker::domain::{columns, projects, tags, util::as_numeric_id, AppError};

pub type Outcome = Result<Value, AppError>;

pub fn read_json(rel: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    serde_json::from_str(
        &std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
    )
    .unwrap()
}

fn is_digits(b: &[u8]) -> bool {
    b.iter().all(u8::is_ascii_digit)
}

/// `YYYY-MM-DDTHH:MM:SS(.fff)Z` starting at `i`; returns its length.
fn timestamp_len(b: &[u8]) -> Option<usize> {
    let shape = b"dddd-dd-ddTdd:dd:dd";
    if b.len() < shape.len() {
        return None;
    }
    for (c, s) in b.iter().zip(shape) {
        let ok = if *s == b'd' {
            c.is_ascii_digit()
        } else {
            c == s
        };
        if !ok {
            return None;
        }
    }
    let mut n = shape.len();
    if b.get(n) == Some(&b'.') {
        let k = b[n + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if k == 0 {
            return None;
        }
        n += 1 + k;
    }
    (b.get(n) == Some(&b'Z')).then_some(n + 1)
}

/// Replace timestamps with `<ts>` and standalone dates with `<date>` (as the legacy harness does).
pub fn normalize_str(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut stage1 = Vec::new();
    while i < b.len() {
        if let Some(n) = timestamp_len(&b[i..]) {
            stage1.extend_from_slice(b"<ts>");
            i += n;
        } else {
            stage1.push(b[i]);
            i += 1;
        }
    }
    let b = &stage1;
    i = 0;
    let mut res = Vec::new();
    while i < b.len() {
        let is_date = i + 10 <= b.len()
            && is_digits(&b[i..i + 4])
            && b[i + 4] == b'-'
            && is_digits(&b[i + 5..i + 7])
            && b[i + 7] == b'-'
            && is_digits(&b[i + 8..i + 10])
            && (i == 0 || !(b[i - 1].is_ascii_digit() || b[i - 1] == b'-'))
            && (i + 10 == b.len() || !(b[i + 10].is_ascii_digit() || b[i + 10] == b'-'));
        if is_date {
            res.extend_from_slice(b"<date>");
            i += 10;
        } else {
            res.push(b[i]);
            i += 1;
        }
    }
    out.push_str(&String::from_utf8_lossy(&res));
    out
}

pub fn normalize(v: &Value) -> Value {
    match v {
        // Additive field of the new runtime (empty for tasks without preferences); the legacy runtime has none.
        Value::Object(o)
            if o.get("hiddenFields")
                .is_some_and(|h| h.as_array().is_some_and(Vec::is_empty)) =>
        {
            let mut o = o.clone();
            o.shift_remove("hiddenFields");
            normalize(&Value::Object(o))
        }
        // Additive column for projects with a downloaded image icon; null means legacy emoji icon.
        Value::Object(o) if o.get("icon_image_version").is_some_and(Value::is_null) => {
            let mut o = o.clone();
            o.shift_remove("icon_image_version");
            normalize(&Value::Object(o))
        }
        Value::String(s) => Value::String(normalize_str(s)),
        Value::Array(a) => Value::Array(a.iter().map(normalize).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| (normalize_str(k), normalize(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Rows of a SELECT as JSON objects, like `db.prepare(sql).all()`.
pub fn rows(conn: &Connection, sql: &str) -> Value {
    let mut s = conn.prepare(sql).unwrap();
    let names: Vec<String> = s.column_names().iter().map(|n| n.to_string()).collect();
    let out: Vec<Value> = s
        .query_map([], |r| {
            let mut o = serde_json::Map::new();
            for (i, n) in names.iter().enumerate() {
                o.insert(
                    n.clone(),
                    match r.get_ref(i)? {
                        ValueRef::Null => Value::Null,
                        ValueRef::Integer(v) => json!(v),
                        ValueRef::Real(v) => tasktracker::domain::util::num(v),
                        ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                        ValueRef::Blob(b) => json!(b.len()),
                    },
                );
            }
            Ok(Value::Object(o))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    Value::Array(out)
}

/// Run every scenario step through `dispatch` (falling back to `sql`/`rows`) and compare with the golden file.
pub fn replay(
    scenario: &str,
    golden: &str,
    conn: &mut Connection,
    dispatch: impl Fn(&mut Connection, &str, &[Value]) -> Option<Outcome>,
) {
    let steps = read_json(scenario);
    let expected = read_json(golden);
    let (steps, expected) = (steps.as_array().unwrap(), expected.as_array().unwrap());
    assert_eq!(steps.len(), expected.len());
    for (i, (step, want)) in steps.iter().zip(expected).enumerate() {
        let op = step["op"].as_str().unwrap();
        let args = step["args"].as_array().cloned().unwrap_or_default();
        let got: Outcome = match op {
            "sql" => {
                conn.execute_batch(args[0].as_str().unwrap()).unwrap();
                Ok(Value::Null)
            }
            "rows" => Ok(rows(conn, args[0].as_str().unwrap())),
            _ => dispatch(conn, op, &args)
                .unwrap_or_else(|| panic!("scenario step {i}: op {op} not implemented")),
        };
        let got = match got {
            Ok(v) => json!({ "op": op, "value": v }),
            Err(e) => json!({ "op": op, "error": { "status": e.status, "message": e.message } }),
        };
        assert_eq!(
            normalize(&got),
            *want,
            "scenario step {i}: {op} {}",
            step["args"]
        );
    }
}

pub fn id(v: &Value) -> i64 {
    as_numeric_id(v).expect("numeric id")
}

pub fn dispatch_core(conn: &mut Connection, op: &str, a: &[Value]) -> Option<Outcome> {
    let arg = |i: usize| a.get(i).unwrap_or(&Value::Null);
    let out: Outcome = match op {
        "listProjects" => {
            let include = a
                .first()
                .and_then(|o| o.get("includeArchived"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            projects::list(conn, include).map(Value::Array)
        }
        "getProject" => projects::get(conn, id(arg(0))).map(|p| p.to_json()),
        "resolveProject" => projects::resolve(conn, arg(0)).map(|p| p.to_json()),
        "createProject" => projects::create(conn, arg(0)).map(|p| p.to_json()),
        "updateProject" => projects::update(conn, id(arg(0)), arg(1)).map(|p| p.to_json()),
        "moveProject" => {
            projects::move_to(conn, id(arg(0)), arg(1).as_f64().unwrap()).map(|p| p.to_json())
        }
        "deleteProject" => projects::delete(conn, id(arg(0))),
        "listColumns" => columns::list(conn, a.first().map(id))
            .map(|cs| Value::Array(cs.iter().map(|c| c.to_json()).collect())),
        "getColumn" => columns::get(conn, id(arg(0))).map(|c| c.to_json()),
        "resolveColumn" => columns::resolve(conn, arg(0), a.get(1).map(id))
            .map(|c| c.map_or(Value::Null, |c| c.to_json())),
        "createColumn" => columns::create(conn, arg(0)).map(|c| c.to_json()),
        "updateColumn" => columns::update(conn, id(arg(0)), arg(1)).map(|c| c.to_json()),
        "moveColumn" => columns::move_to(conn, id(arg(0)), arg(1).as_f64().unwrap())
            .map(|cs| Value::Array(cs.iter().map(|c| c.to_json()).collect())),
        "deleteColumn" => columns::delete(conn, id(arg(0)), a.get(1).and_then(|o| o.get("moveTo"))),
        "listTags" => tags::list_tags(conn).map(Value::Array),
        "resolveTag" => tags::resolve_tag(conn, arg(0)).map(|t| t.to_json()),
        "updateTag" => tags::update_tag(conn, arg(0), arg(1)),
        "deleteTag" => tags::delete_tag(conn, arg(0)),
        _ => return None,
    };
    Some(out)
}

pub fn task_list(r: tasktracker::domain::Result<Vec<tasks::Task>>) -> Outcome {
    r.map(|ts| Value::Array(ts.iter().map(|t| t.to_json()).collect()))
}

pub fn dispatch_tasks(conn: &mut Connection, op: &str, a: &[Value]) -> Option<Outcome> {
    let arg = |i: usize| a.get(i).unwrap_or(&Value::Null);
    let out: Outcome = match op {
        "getTask" => tasks::get(conn, id(arg(0))).map(|t| t.to_json()),
        "getBoard" => tasks::board(conn, a.first().map(id)),
        "listTasks" => {
            let o = arg(0);
            let f = ListFilter {
                project_id: o.get("projectId").map(id),
                column_id: o.get("columnId").map(id),
                query: o.get("query").and_then(Value::as_str).map(String::from),
                tag: o.get("tag").and_then(Value::as_str).map(String::from),
                archived: match o.get("archived") {
                    Some(Value::String(s)) if s == "all" => Some(Archived::All),
                    Some(Value::Bool(true)) => Some(Archived::Yes),
                    _ => None,
                },
                due_within_days: o.get("dueWithinDays").map(js_number),
                overdue: o.get("overdue").and_then(Value::as_bool).unwrap_or(false),
                limit: o.get("limit").map(js_number),
            };
            task_list(tasks::list(conn, &f))
        }
        "createTask" => tasks::create(conn, arg(0)).map(|t| t.to_json()),
        "updateTask" => tasks::update(conn, id(arg(0)), arg(1)).map(|t| t.to_json()),
        "archiveTask" => tasks::archive(
            conn,
            id(arg(0)),
            a.get(1).and_then(Value::as_bool).unwrap_or(true),
        )
        .map(|t| t.to_json()),
        "moveTask" => {
            tasks::move_task(conn, id(arg(0)), &MoveTo::from_json(arg(1))).map(|t| t.to_json())
        }
        "completeTask" => tasks::complete(conn, id(arg(0))).map(|t| t.to_json()),
        "startTimer" => tasks::start_timer(conn, id(arg(0))).map(|t| t.to_json()),
        "stopTimer" => tasks::stop_timer(conn, id(arg(0))).map(|t| t.to_json()),
        "appendNote" => tasks::append_note(conn, id(arg(0)), a.get(1)).map(|t| t.to_json()),
        "addSubtask" => tasks::add_subtask(conn, id(arg(0)), a.get(1)).map(|s| s.to_json()),
        "updateSubtask" => tasks::update_subtask(conn, id(arg(0)), arg(1)).map(|s| s.to_json()),
        "deleteSubtask" => tasks::delete_subtask(conn, id(arg(0))),
        "deleteTask" => tasks::delete(conn, id(arg(0))),
        "dueSoon" => {
            let o = a.first();
            let days = o.and_then(|o| o.get("days")).map_or(7.0, js_number);
            let limit = o.and_then(|o| o.get("limit")).map_or(12.0, js_number);
            tasks::due_soon(conn, days, limit).map(Value::Array)
        }
        _ => return dispatch_core(conn, op, a),
    };
    Some(out)
}

/// Claims, agent settings, proposals and the approval-card actions.
pub fn dispatch_actions(conn: &mut Connection, op: &str, a: &[Value]) -> Option<Outcome> {
    use tasktracker::domain::{actions, agents, claims};
    let arg = |i: usize| a.get(i).unwrap_or(&Value::Null);
    let source = |i: usize| {
        a.get(i)
            .and_then(|o| o.get("source"))
            .and_then(Value::as_str)
            .unwrap_or("chat")
            .to_string()
    };
    let out: Outcome = match op {
        "getAgentSettings" => agents::agent_settings(conn),
        "updateAgentSettings" => agents::update_agent_settings(conn, arg(0)),
        "claimTask" => {
            let o = arg(1);
            claims::claim_task(
                conn,
                id(arg(0)),
                o.get("agent"),
                o["session"].as_str().unwrap_or(""),
                o.get("note"),
            )
            .map(|c| c.to_json())
        }
        "getClaim" => claims::get_claim(conn, id(arg(0))).map(|c| c.unwrap_or(Value::Null)),
        "refreshClaim" => {
            claims::refresh_claim(conn, id(arg(0)), arg(1).as_str().unwrap()).map(Value::Bool)
        }
        "releaseClaim" => claims::release_claim(
            conn,
            id(arg(0)),
            a.get(1)
                .and_then(|o| o.get("session"))
                .and_then(Value::as_str),
        ),
        "releaseSession" => {
            claims::release_session(conn, arg(0).as_str().unwrap()).map(|n| json!(n))
        }
        "preview" => actions::preview(conn, arg(0), &source(1)).map(Value::Array),
        "review" => actions::review(conn, arg(0), &source(1))
            .map(|(items, list)| json!({ "items": items, "actions": list })),
        "apply" => actions::apply(conn, arg(0), &source(1)),
        "propose" => actions::propose(
            conn,
            arg(0).get("agent"),
            &arg(0)["actions"],
            arg(0).get("session").and_then(Value::as_str),
        )
        .map(|p| p.to_json()),
        "getProposal" => agents::get_proposal(conn, id(arg(0))).map(|p| p.to_json()),
        "listProposals" => {
            let pending = arg(0)
                .get("status")
                .and_then(Value::as_str)
                .is_none_or(|s| s == "pending");
            agents::list_proposals(conn, pending, 50)
                .map(|l| Value::Array(l.iter().map(|p| p.to_json()).collect()))
        }
        "annotateProposal" => {
            agents::get_proposal(conn, id(arg(0))).and_then(|p| actions::annotate(conn, &p))
        }
        "approve" => actions::approve(conn, id(arg(0)), a.get(1)).map(|p| p.to_json()),
        "dismiss" => actions::dismiss(conn, id(arg(0))).map(|p| p.to_json()),
        _ => return dispatch_tasks_cal(conn, op, a),
    };
    Some(out)
}

pub fn blocks(r: tasktracker::domain::Result<Vec<calendar::Block>>) -> Outcome {
    r.map(|b| Value::Array(b.iter().map(|b| b.to_json()).collect()))
}

pub fn dispatch_tasks_cal(conn: &mut Connection, op: &str, a: &[Value]) -> Option<Outcome> {
    let arg = |i: usize| a.get(i).unwrap_or(&Value::Null);
    let opts_of = |i: usize| -> (Option<String>, Option<String>) {
        let o = a.get(i);
        (
            o.and_then(|o| o.get("occurrence"))
                .and_then(Value::as_str)
                .map(String::from),
            o.and_then(|o| o.get("scope"))
                .and_then(Value::as_str)
                .map(String::from),
        )
    };
    let out: Outcome = match op {
        "getCalendarSettings" => calendar::calendar_settings(conn),
        "updateCalendarSettings" => calendar::update_calendar_settings(conn, arg(0)),
        "createBlock" => calendar::create_block(conn, arg(0)).map(|b| b.to_json()),
        "createBlocks" => blocks(calendar::create_blocks(conn, a.first())),
        "getBlock" => calendar::get_block(conn, id(arg(0))).map(|b| b.to_json()),
        "listBlocks" => calendar::list_blocks(
            conn,
            arg(0)["from"].as_i64().unwrap(),
            arg(0)["to"].as_i64().unwrap(),
        )
        .map(Value::Array),
        "bookedMinutes" => calendar::booked_minutes(conn, arg(0).as_i64().unwrap()).map(|m| {
            Value::Object(
                m.into_iter()
                    .map(|(k, v)| (k.to_string(), json!(v)))
                    .collect(),
            )
        }),
        "calendar" => calendar::calendar(conn, arg(0).get("from"), arg(0).get("to")),
        "updateBlock" => {
            let (occurrence, scope) = opts_of(2);
            calendar::update_block(
                conn,
                id(arg(0)),
                arg(1),
                &UpdateOpts {
                    occurrence: occurrence.as_deref(),
                    scope: scope.as_deref(),
                },
            )
            .map(|b| b.to_json())
        }
        "deleteBlock" => calendar::delete_block(conn, id(arg(0)), opts_of(1).0.as_deref()),
        "checkBlock" => calendar::check_block(conn, arg(0)),
        "checkBlockUpdate" => {
            let (occurrence, scope) = opts_of(2);
            calendar::check_block_update(
                conn,
                id(arg(0)),
                arg(1),
                &UpdateOpts {
                    occurrence: occurrence.as_deref(),
                    scope: scope.as_deref(),
                },
            )
        }
        "suggestSchedule" => {
            let o = arg(0);
            calendar::suggest_schedule(
                conn,
                &SuggestOpts {
                    from: o.get("from"),
                    to: o.get("to"),
                    project_id: o.get("projectId").map(id),
                    min_priority: o.get("minPriority").and_then(Value::as_str),
                    task_ids: o
                        .get("taskIds")
                        .and_then(Value::as_array)
                        .map(|l| l.iter().map(|v| js_number(v) as i64).collect()),
                    now: o.get("now").and_then(Value::as_i64),
                },
            )
        }
        "timeline" => calendar::timeline(conn),
        _ => return dispatch_tasks(conn, op, a),
    };
    Some(out)
}
