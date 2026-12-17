//! Cross-cutting protocol behavior: SSE announcements, the MCP stdio server, and reminder delivery.
mod push_support;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use tasktracker::domain::{agents, push, settings};
use tasktracker::http::{events, AppState};
use tower::ServiceExt;

fn env() -> (
    tempfile::TempDir,
    tasktracker::db::Store,
    AppState,
    axum::Router,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.db");
    let store = tasktracker::db::Store::open(&path, 4).unwrap();
    let state = AppState::new(store.clone());
    let app = tasktracker::http::router(state.clone(), dir.path().join("no-dist"));
    (dir, store, state, app)
}

async fn post(
    app: &axum::Router,
    path: &str,
    body: Value,
    client: Option<&str>,
) -> (StatusCode, Value) {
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
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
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
    let (status, project) = post(
        &app,
        "/api/projects",
        json!({ "name": "Announced" }),
        Some("tab-a"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let event = next_event(&mut body, "data:").await;
    assert!(
        event.contains("event: change") || event.contains("event:change"),
        "an SSE change event: {event}"
    );
    assert!(
        event.contains("\"origin\":\"tab-a\""),
        "originating tab in {event}"
    );

    // 2. a failed write (invalid payload) announces nothing
    let (status, _) = post(&app, "/api/projects", json!({}), Some("tab-a")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let quiet = tokio::time::timeout(Duration::from_millis(250), body.frame()).await;
    assert!(quiet.is_err(), "no change event for a failed request");

    // 3. a write that changed nothing (idempotent field visibility) announces nothing
    let status = patch(
        &app,
        "/api/tasks/1/field-visibility",
        json!({ "field": "note", "hidden": false }),
    )
    .await;
    assert!(status.is_success());
    let quiet = tokio::time::timeout(Duration::from_millis(250), body.frame()).await;
    assert!(
        quiet.is_err(),
        "no change event when storage did not change"
    );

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
    assert!(res
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("json"));
}

#[tokio::test]
async fn separate_process_writes_are_announced_as_external() {
    let (dir, store, state, app) = env();
    let mut body = subscribe(&app).await;
    let watcher = events::spawn_watcher_every(&state, Duration::from_millis(30))
        .await
        .unwrap();

    // a different connection to the same SQLite file (like the MCP process)
    let other = tasktracker::db::Store::open(&dir.path().join("p.db"), 1).unwrap();
    other
        .run(|c| {
            c.execute(
                "UPDATE projects SET name = 'Written elsewhere' WHERE id = 1",
                [],
            )
        })
        .await
        .unwrap()
        .unwrap();

    let event = next_event(&mut body, "external").await;
    assert!(
        event.contains("event: change") || event.contains("event:change"),
        "{event}"
    );
    // our own HTTP write still works and is not the source of this event
    let (status, _) = post(
        &app,
        "/api/projects",
        json!({ "name": "Local" }),
        Some("tab-b"),
    )
    .await;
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
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let replies: Vec<Value> = stdout
        .lines()
        .map(|l| {
            serde_json::from_str(l).unwrap_or_else(|e| panic!("non-JSON stdout line {l:?}: {e}"))
        })
        .collect();
    assert_eq!(
        replies.len(),
        3,
        "one line per request, no notifications answered: {stdout}"
    );
    assert_eq!(replies[0]["id"], 1);
    let tools = replies[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 26, "all legacy MCP tools are advertised");
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for want in [
        "get_board",
        "create_task",
        "claim_task",
        "plan_time",
        "get_request",
    ] {
        assert!(names.contains(&want), "missing tool {want}");
    }
    assert!(
        replies[2]["result"]["content"][0]["type"] == "text",
        "board call returned text content"
    );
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
    let reminders =
        tasktracker::reminders::Reminders::new(store.clone(), hub.clone(), clock.clone());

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

/// Collect change events for two clients: both see each mutation with the originating tab id.
#[tokio::test]
async fn two_clients_distinct_origins_reconnect_and_lagged_tabs_refresh_everything() {
    let (_dir, _store, state, app) = env();
    let mut a = subscribe(&app).await;
    let mut b = subscribe(&app).await;

    let (status, _) = post(
        &app,
        "/api/projects",
        json!({ "name": "One" }),
        Some("tab-a"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    for body in [&mut a, &mut b] {
        let event = next_event(body, "data:").await;
        assert!(event.contains("\"origin\":\"tab-a\""), "{event}");
    }

    let (status, _) = post(
        &app,
        "/api/projects",
        json!({ "name": "Two" }),
        Some("tab-b"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    for body in [&mut a, &mut b] {
        let event = next_event(body, "data:").await;
        assert!(event.contains("\"origin\":\"tab-b\""), "{event}");
    }

    // a tab that reconnects gets a retry interval and then live events again
    drop(a);
    let mut reconnected = subscribe(&app).await;
    let retry = next_event(&mut reconnected, "retry:").await;
    assert!(retry.contains("retry: 1500"), "{retry}");
    let (status, _) = post(
        &app,
        "/api/projects",
        json!({ "name": "Three" }),
        Some("tab-c"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    for body in [&mut b, &mut reconnected] {
        let event = next_event(body, "data:").await;
        assert!(event.contains("\"origin\":\"tab-c\""), "{event}");
    }

    // a tab that falls further behind than the bounded buffer gets a full-refresh change
    let mut slow = subscribe(&app).await;
    for _ in 0..300 {
        state.hub.change(Some("burst".to_string()));
    }
    let event = next_event(&mut slow, "\"origin\":null").await;
    assert!(
        event.contains("event: change") || event.contains("event:change"),
        "{event}"
    );
}

#[tokio::test]
async fn failed_transactions_stay_quiet_and_external_writes_during_http_writes_are_announced() {
    let (_dir, store, state, app) = env();
    let mut body = subscribe(&app).await;
    next_event(&mut body, "retry:").await;
    store
        .run(|c| {
            c.execute_batch(
                "CREATE TRIGGER boom BEFORE INSERT ON projects WHEN NEW.name = 'boom'
                 BEGIN SELECT RAISE(ABORT, 'injected failure'); END;",
            )
            .unwrap();
        })
        .await
        .unwrap();
    let (status, _) = post(
        &app,
        "/api/projects",
        json!({ "name": "boom" }),
        Some("tab-a"),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let quiet = tokio::time::timeout(Duration::from_millis(250), body.frame()).await;
    assert!(
        quiet.is_err(),
        "a rolled-back write must not announce a change"
    );

    // another connection commits while an HTTP write is issued; the shared-connection watcher
    // still reports the external commit and the HTTP write reports its own origin
    let watcher = events::spawn_watcher_every(&state, Duration::from_millis(30))
        .await
        .unwrap();
    let mut external = subscribe(&app).await;
    let mut own = subscribe(&app).await;
    let other = tasktracker::db::Store::open(&_dir.path().join("p.db"), 1).unwrap();
    other
        .run(|c| {
            c.execute(
                "UPDATE projects SET name = 'Written elsewhere' WHERE id = 1",
                [],
            )
        })
        .await
        .unwrap()
        .unwrap();
    let (status, _) = post(
        &app,
        "/api/projects",
        json!({ "name": "Local" }),
        Some("tab-d"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let ext = next_event(&mut external, "external").await;
    assert!(
        ext.contains("event: change") || ext.contains("event:change"),
        "{ext}"
    );
    let mine = next_event(&mut own, "\"origin\":\"tab-d\"").await;
    assert!(
        mine.contains("event: change") || mine.contains("event:change"),
        "{mine}"
    );
    watcher.abort();
}

#[tokio::test]
async fn reminder_delivery_verifies_vapid_cleans_gone_subscriptions_and_emits_sse() {
    let (_dir, store, state, app) = env();
    let push = push_support::start().await;
    let browser = push_support::Browser::new();
    let ok = browser.subscription(&push.endpoint("ok", 201));
    let gone404 = browser.subscription(&push.endpoint("gone404", 404));
    let gone410 = browser.subscription(&push.endpoint("gone410", 410));
    let transient = browser.subscription(&push.endpoint("temporary", 500));
    let dead = browser.subscription(&push_support::dead_endpoint().await);
    for sub in [&ok, &gone404, &gone410, &transient, &dead] {
        let sub = sub.clone();
        store
            .run(move |c| push::save_subscription(c, &sub))
            .await
            .unwrap()
            .unwrap();
    }
    let mut events = subscribe(&app).await;
    let (status, result) = post(&app, "/api/push/test", json!(null), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["subscriptions"], 5);
    assert_eq!(result["delivered"], 1);

    // the open tab receives the test reminder payload and link
    let event = next_event(&mut events, "Reminders are on").await;
    assert!(
        event.contains("event: reminder") || event.contains("event:reminder"),
        "{event}"
    );
    let data = event
        .lines()
        .find_map(|l| l.strip_prefix("data:"))
        .unwrap()
        .trim();
    let payload: Value = serde_json::from_str(data).unwrap();
    assert_eq!(payload["title"], "Reminders are on ✓");
    assert_eq!(payload["tag"], "test");
    assert_eq!(payload["url"], "/");

    let requests = push.requests();
    let sent = requests
        .iter()
        .find(|r| r.path == "/ok/201")
        .expect("the live subscription was pushed");
    assert_eq!(sent.headers.get("ttl").map(String::as_str), Some("21600"));
    assert_eq!(
        sent.headers.get("urgency").map(String::as_str),
        Some("high")
    );
    assert_eq!(
        sent.headers.get("content-encoding").map(String::as_str),
        Some("aes128gcm")
    );
    let public_key = state.reminders.public_key().await.unwrap();
    push_support::verify_vapid(
        sent.headers
            .get("authorization")
            .expect("VAPID authorization"),
        &public_key,
        &format!("http://{}", push.addr),
        "mailto:tasktracker@localhost",
    );
    let plain = browser.decrypt(&sent.body);
    let pushed: Value = serde_json::from_slice(&plain).unwrap();
    assert_eq!(pushed, payload, "SSE and push carry the same payload");

    // 404/410 revocations are removed; transient failures and dead endpoints are kept
    let left: Vec<String> = store
        .run(|c| {
            push::list_subscriptions(c).map(|subs| {
                subs.iter()
                    .map(|s| s["endpoint"].as_str().unwrap().to_string())
                    .collect()
            })
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(left.len(), 3, "{left:?}");
    assert!(left.iter().any(|e| e.ends_with("/ok/201")));
    assert!(left.iter().any(|e| e.ends_with("/temporary/500")));
    assert!(left.iter().any(|e| e.contains("gone-away")));
    assert!(!left
        .iter()
        .any(|e| e.contains("gone404") || e.contains("gone410")));
}

#[tokio::test]
async fn legacy_stored_vapid_keys_and_padded_subscription_keys_still_work() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let dir = tempfile::tempdir().unwrap();
    let store = tasktracker::db::Store::open(&dir.path().join("legacy.db"), 4).unwrap();
    let keys = tasktracker::webpush::generate_vapid_keys();
    let stored = keys.clone();
    store
        .run(move |c| settings::set(c, "vapid", &stored))
        .await
        .unwrap()
        .unwrap();
    let push = push_support::start().await;
    let browser = push_support::Browser::new();
    let endpoint = push.endpoint("legacy", 201);
    let padded = json!({
        "endpoint": endpoint,
        "keys": {
            "p256dh": STANDARD.encode(browser.public()),
            "auth": STANDARD.encode(browser.auth),
        }
    });
    store
        .run(move |c| push::save_subscription(c, &padded))
        .await
        .unwrap()
        .unwrap();
    let hub = events::Hub::new();
    let reminders = tasktracker::reminders::Reminders::new(
        store.clone(),
        hub,
        Arc::new(tasktracker::reminders::SystemClock),
    );
    let public = reminders.public_key().await.unwrap();
    assert_eq!(public, keys["publicKey"].as_str().unwrap());
    let unchanged = store
        .run(|c| settings::get(c, "vapid"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        unchanged,
        Some(keys),
        "stored legacy keys must not be rotated"
    );
    let payload = json!({"title":"t","body":"b","tag":"x","url":"/"});
    let result = reminders.deliver(&payload).await.unwrap();
    assert_eq!(result["delivered"], 1);
    let sent = push
        .requests()
        .into_iter()
        .find(|r| r.path == "/legacy/201")
        .unwrap();
    let plain = browser.decrypt(&sent.body);
    assert_eq!(serde_json::from_slice::<Value>(&plain).unwrap(), payload);
    push_support::verify_vapid(
        sent.headers.get("authorization").unwrap(),
        public.as_str(),
        &format!("http://{}", push.addr),
        "mailto:tasktracker@localhost",
    );
}

#[tokio::test]
async fn reminder_eligibility_grace_blocks_and_burst_summary() {
    use tasktracker::reminders::{
        block_reminders, due_reminders, FixedClock, Reminders, Settings, GRACE_MS,
    };
    let now = 2_000_000_000_000i64;
    let at = now - 10 * 60_000;
    let iso = |ms: i64| {
        chrono::DateTime::from_timestamp_millis(ms)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    };
    let task = |created: i64, due_has_time: bool| push::ReminderCandidate {
        id: 1,
        title: "Report".into(),
        due_at: iso(at + 60 * 60_000),
        due_has_time,
        created_at: iso(created),
        column_name: "Open".into(),
        project_id: 1,
        project_name: "My Tasks".into(),
        project_icon: Some("✅".into()),
    };
    let s = Settings::from_value(&json!({
        "enabled": true, "dayBefore": false, "morningOf": false, "hourBefore": true,
        "overdue": false, "blocks": true, "leadMinutes": 60, "blockLead": 10, "morningTime": "09:00"
    }));
    // inside the grace window and created before it fires
    assert_eq!(due_reminders(&[task(at - 1000, true)], &s, now).len(), 1);
    // not yet due
    assert!(due_reminders(&[task(at - 1000, true)], &s, at - 1).is_empty());
    // fired before the task existed
    assert!(due_reminders(&[task(at + 1, true)], &s, now).is_empty());
    // just outside the grace window
    let late = task(at, true);
    assert!(due_reminders(std::slice::from_ref(&late), &s, at + GRACE_MS).is_empty());
    assert_eq!(due_reminders(&[late], &s, at + GRACE_MS - 1).len(), 1);
    // disabled settings never fire
    let mut off = s.clone();
    off.enabled = false;
    assert!(due_reminders(&[task(at - 1000, true)], &off, now).is_empty());

    let occ = |start: i64, all_day: bool, kind: &str| json!({"start": start, "end": start + 3_600_000, "allDay": all_day, "kind": kind, "task": {"id": 1}});
    let start = now + 5 * 60_000;
    let blocks = [
        occ(start, false, "busy"),
        occ(start, true, "busy"),
        occ(start, false, "off"),
    ];
    assert_eq!(block_reminders(&blocks, &s, now).len(), 1);
    assert!(block_reminders(&[occ(now + 11 * 60_000, false, "busy")], &s, now).is_empty());
    assert!(block_reminders(&[occ(now - 61_000, false, "busy")], &s, now).is_empty());

    // >3 due tasks collapse into one calm summary instead of a flood
    let dir = tempfile::tempdir().unwrap();
    let store = tasktracker::db::Store::open(&dir.path().join("burst.db"), 4).unwrap();
    let real_now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let clock_now = real_now + 11 * 60_000;
    let due = chrono::DateTime::from_timestamp_millis(clock_now + 55 * 60_000)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    store
        .run(|c| {
            settings::set(
                c,
                "reminders",
                &json!({"enabled": true, "dayBefore": false, "morningOf": false, "hourBefore": true,
                        "leadMinutes": 60, "overdue": false, "morningTime": "09:00", "blocks": false, "blockLead": 10}),
            )
        })
        .await
        .unwrap()
        .unwrap();
    for i in 0..4 {
        store
            .run({
                let due = due.clone();
                move |c| {
                    tasktracker::domain::tasks::create(
                        c,
                        &json!({"projectId": 1, "title": format!("Task {i}"), "dueAt": due, "dueHasTime": true}),
                    )
                }
            })
            .await
            .unwrap()
            .unwrap();
    }
    let reminders = Reminders::new(
        store.clone(),
        events::Hub::new(),
        Arc::new(FixedClock::new(clock_now)),
    );
    let sent = reminders.tick().await.unwrap();
    assert_eq!(sent.len(), 1, "four reminders become one summary: {sent:?}");
    assert_eq!(sent[0]["tag"], "summary");
    assert_eq!(sent[0]["title"], "4 tasks need your attention");
    assert_eq!(sent[0]["url"], "/");
}

#[tokio::test]
async fn mcp_process_writes_notify_the_running_http_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.db");
    let store = tasktracker::db::Store::open(&path, 4).unwrap();
    store
        .run(|c| agents::update_agent_settings(c, &json!({ "approval": "auto" })))
        .await
        .unwrap()
        .unwrap();
    let state = AppState::new(store.clone());
    let app = tasktracker::http::router(state.clone(), dir.path().join("no-dist"));
    let mut body = subscribe(&app).await;
    let watcher = events::spawn_watcher_every(&state, Duration::from_millis(30))
        .await
        .unwrap();
    let bin = env!("CARGO_BIN_EXE_tasktracker");
    let mut child = Command::new(bin)
        .arg("mcp")
        .env("TASKTRACKER_DB", &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::{BufRead, BufReader, Write};
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let requests = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"create_task","arguments":{"title":"From MCP","project":"My Tasks"}}}),
        ];
        for r in requests {
            writeln!(stdin, "{r}").unwrap();
        }
        stdin.flush().unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["id"], 1);
        line.clear();
        stdout.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], 2);
        let text = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.starts_with("Created in"), "{text}");
        // close stdin so the server releases its session claims and exits
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let event = next_event(&mut body, "external").await;
    assert!(
        event.contains("event: change") || event.contains("event:change"),
        "{event}"
    );
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/tasks?q=From%20MCP")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let list: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["title"], "From MCP");
    watcher.abort();
}

#[tokio::test]
async fn unknown_routes_and_bad_methods_are_json_errors() {
    let (_dir, _store, _state, app) = env();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/nope")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert!(res
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("json"));
    let res = app
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/home")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert!(res
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("json"));
}
