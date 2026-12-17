//! Cross-cutting protocol behavior: SSE announcements, the MCP stdio server, and reminder delivery.
mod push_support;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use std::time::Duration;
use tasktracker::http::{events, AppState};
use tower::ServiceExt;

fn env() -> (tempfile::TempDir, tasktracker::db::Store, AppState, axum::Router) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.db");
    let store = tasktracker::db::Store::open(&path, 4).unwrap();
    let state = AppState::new(store.clone());
    let app = tasktracker::http::router(state.clone(), dir.path().join("no-dist"));
    (dir, store, state, app)
}

async fn post(app: &axum::Router, path: &str, body: Value, client: Option<&str>) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(c) = client {
        req = req.header("x-client-id", c);
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn patch(app: &axum::Router, path: &str, body: Value) -> StatusCode {
    let req = Request::builder()
        .method("PATCH")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    app.clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap()
        .status()
}

async fn subscribe(app: &axum::Router) -> axum::body::Body {
    let req = Request::builder()
        .uri("/api/events")
        .header(header::ACCEPT, "text/event-stream")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    res.into_body()
}

/// Read SSE frames until one's data line contains `needle` (skipping keep-alive comments).
async fn next_event(body: &mut axum::body::Body, needle: &str) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut buf = String::new();
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        let frame = tokio::time::timeout(left, body.frame())
            .await
            .expect("an event arrived in time")
            .expect("stream is still open")
            .expect("valid frame");
        if let Some(data) = frame.data_ref() {
            buf.push_str(&String::from_utf8_lossy(data));
            while let Some(i) = buf.find("\n\n") {
                let block: String = buf.drain(..i + 2).collect();
                if block.contains(needle) {
                    return block;
                }
            }
        }
    }
}

#[tokio::test]
async fn successful_mutations_announce_once_with_origin_and_failures_or_noops_do_not() {
    let (_dir, _store, _state, app) = env();
    let mut body = subscribe(&app).await;

    // 1. a successful write announces with the originating client id
    let (status, project) = post(&app, "/api/projects", json!({ "name": "Announced" }), Some("tab-a")).await;
    assert_eq!(status, StatusCode::CREATED);
    let event = next_event(&mut body, "data:").await;
    assert!(event.contains("event: change") || event.contains("event:change"), "an SSE change event: {event}");
    assert!(event.contains("\"origin\":\"tab-a\""), "originating tab in {event}");

    // 2. a failed write (invalid payload) announces nothing
    let (status, _) = post(&app, "/api/projects", json!({}), Some("tab-a")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let quiet = tokio::time::timeout(Duration::from_millis(250), body.frame()).await;
    assert!(quiet.is_err(), "no change event for a failed request");

    // 3. a write that changed nothing (idempotent field visibility) announces nothing
    let status = patch(&app, "/api/tasks/1/field-visibility", json!({ "field": "note", "hidden": false })).await;
    assert!(status.is_success());
    let quiet = tokio::time::timeout(Duration::from_millis(250), body.frame()).await;
    assert!(quiet.is_err(), "no change event when storage did not change");

    // sanity: the project exists and the stream is still usable
    assert_eq!(project["name"], "Announced");
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/home")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(res.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap().contains("json"));
}

#[tokio::test]
async fn separate_process_writes_are_announced_as_external() {
    let (dir, store, state, app) = env();
    let mut body = subscribe(&app).await;
    let watcher = events::spawn_watcher_every(&state, Duration::from_millis(30)).await.unwrap();

    // a different connection to the same SQLite file (like the MCP process)
    let other = tasktracker::db::Store::open(&dir.path().join("p.db"), 1).unwrap();
    other
        .run(|c| c.execute("UPDATE projects SET name = 'Written elsewhere' WHERE id = 1", []))
        .await
        .unwrap();

    let event = next_event(&mut body, "external").await;
    assert!(event.contains("event: change") || event.contains("event:change"), "{event}");
    // our own HTTP write still works and is not the source of this event
    let (status, _) = post(&app, "/api/projects", json!({ "name": "Local" }), Some("tab-b")).await;
    assert_eq!(status, StatusCode::CREATED);
    let _ = store;
    watcher.abort();
}

#[test]
fn mcp_stdio_initializes_lists_all_tools_and_keeps_stdout_protocol_only() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mcp.db");
    let bin = env!("CARGO_BIN_EXE_tasktracker");
    let mut child = Command::new(bin)
        .arg("mcp")
        .env("TASKTRACKER_DB", &db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        let lines = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_board","arguments":{}}}),
        ];
        for l in lines {
            writeln!(stdin, "{l}").unwrap();
        }
        stdin.flush().unwrap();
        // closing stdin stops the server
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let replies: Vec<Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("non-JSON stdout line {l:?}: {e}")))
        .collect();
    assert_eq!(replies.len(), 3, "one line per request, no notifications answered: {stdout}");
    assert_eq!(replies[0]["id"], 1);
    let tools = replies[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 26, "all legacy MCP tools are advertised");
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for want in ["get_board", "create_task", "claim_task", "plan_time", "get_request"] {
        assert!(names.contains(&want), "missing tool {want}");
    }
    assert!(replies[2]["result"]["content"][0]["type"] == "text", "board call returned text content");
}

#[tokio::test]
async fn due_reminder_is_pushed_once_and_duplicates_are_logged() {
    let dir = tempfile::tempdir().unwrap();
    let store = tasktracker::db::Store::open(&dir.path().join("r.db"), 4).unwrap();
    // "now" is the real clock so the task's created_at is not in the future; due in 59 min 50 s
    // puts the one-hour reminder 10 seconds ago, inside the grace window.
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
        + 20_000; // just after the task's created_at, so its reminder moment is not "before it existed"
    let clock = std::sync::Arc::new(tasktracker::reminders::FixedClock::new(now_ms));
    let due_ms = now_ms + 59 * 60_000 + 50_000;
    let due = chrono::DateTime::from_timestamp_millis(due_ms)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

    // settings: only the "before a due time" reminder, an hour ahead
    store
        .run(|c| {
            tasktracker::domain::settings::set(
                c,
                "reminders",
                &json!({"enabled": true, "dayBefore": false, "morningOf": false, "hourBefore": true,
                        "leadMinutes": 60, "overdue": false, "morningTime": "09:00", "blocks": false, "blockLead": 10}),
            )
        })
        .await
        .unwrap()
        .unwrap();
    let task = store
        .run(move |c| {
            tasktracker::domain::tasks::create(
                c,
                &json!({"projectId": 1, "title": "Send the report", "dueAt": due, "dueHasTime": true}),
            )
        })
        .await
        .unwrap()
        .unwrap();

    let push = push_support::start().await;
    let browser = push_support::Browser::new();
    let subscription = browser.subscription(&push.endpoint("sub1", 201));
    store
        .run(move |c| tasktracker::domain::push::save_subscription(c, &subscription))
        .await
        .unwrap()
        .unwrap();

    let hub = events::Hub::new();
    let reminders = tasktracker::reminders::Reminders::new(store.clone(), hub.clone(), clock.clone());

    let sent = reminders.tick().await.unwrap();
    assert_eq!(sent.len(), 1, "one reminder fired: {sent:?}");
    assert_eq!(sent[0]["tag"], format!("task-{}", task.id));
    let received = push.requests();
    assert_eq!(received.len(), 1);
    let plain = browser.decrypt(&received[0].body);
    let payload: Value = serde_json::from_slice(&plain).unwrap();
    assert_eq!(payload["tag"], format!("task-{}", task.id));
    assert_eq!(payload["url"], format!("/p/1?task={}", task.id));

    // a second tick (or a restart, which re-reads the log) must not send it again
    assert!(reminders.tick().await.unwrap().is_empty());
    let restarted = tasktracker::reminders::Reminders::new(store.clone(), hub, clock);
    assert!(restarted.tick().await.unwrap().is_empty());
    assert_eq!(push.requests().len(), 1, "no duplicate push after restart");
}

#[tokio::test]
async fn unknown_routes_and_bad_methods_are_json_errors() {
    let (_dir, _store, _state, app) = env();
    let res = app
        .clone()
        .oneshot(Request::builder().uri("/api/nope").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert!(res.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap().contains("json"));
    let res = app
        .oneshot(Request::builder().method("DELETE").uri("/api/home").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert!(res.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap().contains("json"));
}
