//! `GET /api/tasks/open`, `GET /api/tasks/:id/detail` and per-task field visibility.
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

struct Env {
    _dir: tempfile::TempDir,
    app: axum::Router,
    store: tasktracker::db::Store,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let store = tasktracker::db::Store::open(&dir.path().join("o.db"), 4).unwrap();
    let app = tasktracker::http::router(
        tasktracker::http::AppState::new(store.clone()),
        dir.path().join("no-dist"),
    );
    Env {
        _dir: dir,
        app,
        store,
    }
}

async fn call(
    app: &axum::Router,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value, axum::http::HeaderMap) {
    let mut req = Request::builder().method(method).uri(path);
    let b = match body {
        Some(v) => {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let res = app.clone().oneshot(req.body(b).unwrap()).await.unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        headers,
    )
}

async fn sql(e: &Env, stmt: &'static str) {
    e.store
        .run(move |c| c.execute_batch(stmt).unwrap())
        .await
        .unwrap();
}

/// Walk every page; returns all cards in order plus the groups of each page.
async fn walk(app: &axum::Router, limit: usize) -> (Vec<Value>, Vec<Vec<Value>>) {
    let (mut cursor, mut cards, mut pages) = (None::<String>, Vec::new(), Vec::new());
    loop {
        let mut url = format!("/api/tasks/open?limit={limit}");
        if let Some(c) = &cursor {
            url.push_str(&format!("&cursor={c}"));
        }
        let (st, body, _) = call(app, "GET", &url, None).await;
        assert_eq!(st, StatusCode::OK, "{url}: {body}");
        let groups = body["groups"].as_array().unwrap().clone();
        for g in &groups {
            for c in g["cards"].as_array().unwrap() {
                let mut card = c.clone();
                card["projectId"] = g["project"]["id"].clone();
                cards.push(card);
            }
        }
        pages.push(groups);
        match body["nextCursor"].as_str() {
            Some(n) => cursor = Some(n.to_string()),
            None => return (cards, pages),
        }
    }
}

#[tokio::test]
async fn membership_matches_the_home_count_and_excludes_done_archived_and_archived_projects() {
    let e = env();
    // project 2 with a hidden non-done column, a done task, an archived task; project 3 archived with tasks
    call(
        &e.app,
        "POST",
        "/api/projects",
        Some(json!({ "name": "Two" })),
    )
    .await;
    call(
        &e.app,
        "POST",
        "/api/projects",
        Some(json!({ "name": "Three" })),
    )
    .await;
    sql(
        &e,
        "INSERT INTO columns (project_id, name, position, hidden) VALUES (2, 'Parked', 9000, 1);
         INSERT INTO tasks (column_id, title, position) VALUES ((SELECT id FROM columns WHERE name = 'Parked'), 'in hidden column', 1);
         INSERT INTO tasks (column_id, title, position) VALUES ((SELECT id FROM columns WHERE project_id = 2 AND is_done = 1), 'done task', 1);
         INSERT INTO tasks (column_id, title, position, archived) VALUES ((SELECT id FROM columns WHERE project_id = 2 AND name = 'Open'), 'archived task', 2, 1);
         INSERT INTO tasks (column_id, title, position) VALUES ((SELECT id FROM columns WHERE project_id = 3 AND name = 'Open'), 'in archived project', 1);
         UPDATE projects SET archived = 1 WHERE id = 3;",
    )
    .await;
    let (_, home, _) = call(&e.app, "GET", "/api/home", None).await;
    let counted: i64 = home["projects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["archived"] == false)
        .map(|p| p["stats"]["open"].as_i64().unwrap())
        .sum();
    let (cards, _) = walk(&e.app, 200).await;
    assert_eq!(cards.len() as i64, counted);
    let titles: Vec<&str> = cards.iter().map(|c| c["title"].as_str().unwrap()).collect();
    assert!(titles.contains(&"in hidden column"));
    for hidden_one in ["done task", "archived task", "in archived project"] {
        assert!(!titles.contains(&hidden_one), "{hidden_one}");
    }
    let parked = cards
        .iter()
        .find(|c| c["title"] == "in hidden column")
        .unwrap();
    assert_eq!(parked["column"]["hidden"], true);
    assert_eq!(parked["column"]["name"], "Parked");
    // lightweight cards only
    for key in ["description", "note", "subtasks", "tags"] {
        assert!(cards[0].get(key).is_none(), "{key}");
    }
}

#[tokio::test]
async fn pages_continue_groups_without_loss_or_duplicates_past_one_thousand_tasks() {
    let e = env();
    call(
        &e.app,
        "POST",
        "/api/projects",
        Some(json!({ "name": "Big" })),
    )
    .await;
    e.store
        .run(|c| {
            let tx = c.transaction().unwrap();
            let cols: Vec<i64> = tx
                .prepare("SELECT id FROM columns WHERE is_done = 0 ORDER BY project_id, position")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            for (n, col) in cols.iter().cycle().take(1300).enumerate() {
                // many tied positions on purpose: ids must break the ties
                tx.execute(
                    "INSERT INTO tasks (column_id, title, position) VALUES (?, ?, ?)",
                    rusqlite::params![col, format!("bulk {n}"), (n % 3) as f64],
                )
                .unwrap();
            }
            tx.commit().unwrap();
        })
        .await
        .unwrap();
    let expected: Vec<i64> = e
        .store
        .run(|c| {
            c.prepare("SELECT t.id FROM tasks t JOIN columns k ON k.id = t.column_id JOIN projects p ON p.id = k.project_id WHERE p.archived = 0 AND t.archived = 0 AND k.is_done = 0 ORDER BY p.position, p.id, k.position, k.id, t.position, t.id")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap();
    assert!(expected.len() > 1000);
    for limit in [200usize, 77, 1] {
        if limit == 1 && expected.len() > 1500 {
            continue;
        }
        let (cards, pages) = walk(&e.app, limit).await;
        let ids: Vec<i64> = cards.iter().map(|c| c["id"].as_i64().unwrap()).collect();
        assert_eq!(
            ids, expected,
            "limit {limit}: order, no loss, no duplicates"
        );
        // a project spans a page boundary: the next page's first group continues the same project
        if limit == 200 {
            let pids: Vec<Vec<i64>> = pages
                .iter()
                .map(|g| {
                    g.iter()
                        .map(|x| x["project"]["id"].as_i64().unwrap())
                        .collect()
                })
                .collect();
            assert!(
                pids.windows(2).any(|w| w[0].last() == w[1].first()),
                "{pids:?}"
            );
        }
    }
    // default page size is 50
    let (_, body, _) = call(&e.app, "GET", "/api/tasks/open", None).await;
    let n: usize = body["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["cards"].as_array().unwrap().len())
        .sum();
    assert_eq!(n, 50);
    assert!(body["nextCursor"].is_string());
}

#[tokio::test]
async fn bad_cursors_and_limits_are_json_400s_and_empty_results_have_no_groups() {
    let e = env();
    let (_, body, _) = call(&e.app, "GET", "/api/tasks/open?limit=1", None).await;
    let good = body["nextCursor"].as_str().unwrap().to_string();
    let mut tampered = good.clone();
    tampered.pop();
    for url in [
        "/api/tasks/open?cursor=garbage".to_string(),
        "/api/tasks/open?cursor=".to_string(),
        format!("/api/tasks/open?cursor={tampered}"),
        "/api/tasks/open?cursor=djI6MDowOjA6MDowOjA".to_string(),
        "/api/tasks/open?cursor=%27%3B%20DROP%20TABLE%20tasks".to_string(),
        "/api/tasks/open?limit=0".to_string(),
        "/api/tasks/open?limit=201".to_string(),
        "/api/tasks/open?limit=-1".to_string(),
        "/api/tasks/open?limit=abc".to_string(),
        "/api/tasks/open?limit=1.5".to_string(),
        "/api/tasks/open?limit=".to_string(),
    ] {
        let (st, body, h) = call(&e.app, "GET", &url, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{url}");
        assert!(body["error"].is_string(), "{url}");
        assert!(h[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("application/json"));
    }
    sql(&e, "UPDATE tasks SET archived = 1").await;
    let (st, body, _) = call(&e.app, "GET", "/api/tasks/open", None).await;
    assert_eq!(
        (st, body),
        (StatusCode::OK, json!({ "groups": [], "nextCursor": null }))
    );
}

#[tokio::test]
async fn detail_carries_the_tasks_own_project_and_columns_and_404s_when_not_open() {
    let e = env();
    call(
        &e.app,
        "POST",
        "/api/projects",
        Some(json!({ "name": "Other" })),
    )
    .await;
    let (_, created, _) = call(
        &e.app,
        "POST",
        "/api/tasks",
        Some(json!({ "title": "Deep one", "projectId": 2 })),
    )
    .await;
    let id = created["id"].as_i64().unwrap();
    let (st, d, _) = call(&e.app, "GET", &format!("/api/tasks/{id}/detail"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(d["task"]["id"], id);
    assert_eq!(d["project"]["id"], 2);
    let names: Vec<&str> = d["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Open", "In Progress", "Follow-up", "Done"]);
    assert!(d["columns"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["projectId"] == 2));
    // done, archived, deleted and malformed ids are all 404
    call(&e.app, "POST", &format!("/api/tasks/{id}/complete"), None).await;
    for url in [
        format!("/api/tasks/{id}/detail"),
        "/api/tasks/99999/detail".to_string(),
        "/api/tasks/abc/detail".to_string(),
    ] {
        let (st, body, _) = call(&e.app, "GET", &url, None).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{url}");
        assert!(body["error"].as_str().unwrap().contains("not found"));
    }
    call(
        &e.app,
        "PATCH",
        &format!("/api/tasks/{id}"),
        Some(json!({ "archived": false })),
    )
    .await;
    call(
        &e.app,
        "POST",
        &format!("/api/tasks/{id}/move"),
        Some(json!({ "columnId": 5 })),
    )
    .await;
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{id}/detail"), None)
            .await
            .0,
        StatusCode::OK
    );
    call(
        &e.app,
        "PATCH",
        &format!("/api/tasks/{id}"),
        Some(json!({ "archived": true })),
    )
    .await;
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{id}/detail"), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    // `/api/tasks/open` is the list, not task id "open"
    assert_eq!(
        call(&e.app, "GET", "/api/tasks/open", None).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn field_visibility_is_project_wide_idempotent_validated_and_does_not_touch_the_task() {
    let e = env();
    let (_, a, _) = call(
        &e.app,
        "POST",
        "/api/tasks",
        Some(json!({ "title": "A", "description": "keep me", "dueAt": "2031-02-03", "repeat": "daily", "subtasks": ["s"] })),
    )
    .await;
    let (_, b, _) = call(&e.app, "POST", "/api/tasks", Some(json!({ "title": "B" }))).await;
    let (ida, idb) = (a["id"].as_i64().unwrap(), b["id"].as_i64().unwrap());
    assert_eq!(a["hiddenFields"], json!([]));
    let (_, seeded, _) = call(&e.app, "GET", "/api/tasks/1", None).await;
    assert_eq!(
        seeded["hiddenFields"],
        json!([]),
        "migrated/seeded tasks default to visible"
    );
    // a second project starts with no hidden fields
    call(
        &e.app,
        "POST",
        "/api/projects",
        Some(json!({ "name": "Other" })),
    )
    .await;
    let (_, other, _) = call(
        &e.app,
        "POST",
        "/api/tasks",
        Some(json!({ "title": "Other", "projectId": 2 })),
    )
    .await;
    let ido = other["id"].as_i64().unwrap();
    assert_eq!(other["hiddenFields"], json!([]));

    let patch = |field: &str, hidden: Value| json!({ "field": field, "hidden": hidden });
    // hiding through one task updates every task in that project, not the other project
    let (st, t, h) = call(
        &e.app,
        "PATCH",
        &format!("/api/tasks/{ida}/field-visibility"),
        Some(patch("dueAt", json!(true))),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(h.get("x-tasktracker-unchanged").is_none());
    assert_eq!(t["hiddenFields"], json!(["dueAt"]));
    for id in [ida, idb, 1, 2, 3, 4] {
        assert_eq!(
            call(&e.app, "GET", &format!("/api/tasks/{id}"), None)
                .await
                .1["hiddenFields"],
            json!(["dueAt"]),
            "task {id} in the same project"
        );
    }
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{ido}"), None)
            .await
            .1["hiddenFields"],
        json!([]),
        "another project is unaffected"
    );

    // a normal edit lands in between; visibility through another task of the project still applies to all
    call(
        &e.app,
        "PATCH",
        &format!("/api/tasks/{ida}"),
        Some(json!({ "title": "A edited" })),
    )
    .await;
    let (_, t, _) = call(
        &e.app,
        "PATCH",
        &format!("/api/tasks/{idb}/field-visibility"),
        Some(patch("description", json!(true))),
    )
    .await;
    assert_eq!(
        t["hiddenFields"],
        json!(["dueAt", "description"]),
        "canonical order, not insertion order"
    );
    assert_eq!(t["title"], "B");
    let (_, a, _) = call(&e.app, "GET", &format!("/api/tasks/{ida}"), None).await;
    assert_eq!(a["title"], "A edited");
    assert_eq!(a["description"], "keep me");
    assert_eq!(a["dueAt"], "2031-02-03");
    assert_eq!(a["repeat"], "daily");
    assert_eq!(a["subtasks"].as_array().unwrap().len(), 1);
    assert_eq!(a["hiddenFields"], json!(["dueAt", "description"]));

    // idempotent: same project-level request again changes nothing and says so
    let (_, again, _) = call(
        &e.app,
        "PATCH",
        &format!("/api/tasks/{ida}/field-visibility"),
        Some(patch("dueAt", json!(true))),
    )
    .await;
    assert_eq!(again["hiddenFields"], a["hiddenFields"]);

    // restore one; every task in the project loses that flag
    let (_, t, _) = call(
        &e.app,
        "PATCH",
        &format!("/api/tasks/{ida}/field-visibility"),
        Some(patch("description", json!(false))),
    )
    .await;
    assert_eq!(t["hiddenFields"], json!(["dueAt"]));
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{idb}"), None)
            .await
            .1["hiddenFields"],
        json!(["dueAt"])
    );
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{ido}"), None)
            .await
            .1["hiddenFields"],
        json!([])
    );

    // visibility alone never changes updatedAt
    let (_, x, _) = call(&e.app, "GET", &format!("/api/tasks/{ida}"), None).await;
    let (_, y, _) = call(&e.app, "GET", &format!("/api/tasks/{idb}"), None).await;
    let (stamp_a, stamp_b) = (x["updatedAt"].clone(), y["updatedAt"].clone());
    call(
        &e.app,
        "PATCH",
        &format!("/api/tasks/{ida}/field-visibility"),
        Some(patch("note", json!(true))),
    )
    .await;
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{ida}"), None)
            .await
            .1["updatedAt"],
        stamp_a
    );
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{idb}"), None)
            .await
            .1["updatedAt"],
        stamp_b
    );

    // invalid requests change nothing
    for body in [
        patch("title", json!(true)),
        patch("columnId", json!(true)),
        patch("bogus", json!(true)),
        patch("dueAt", json!("yes")),
        patch("dueAt", json!(1)),
        patch("dueAt", Value::Null),
        json!({}),
        json!({ "field": "dueAt" }),
    ] {
        let (st, resp, _) = call(
            &e.app,
            "PATCH",
            &format!("/api/tasks/{ida}/field-visibility"),
            Some(body.clone()),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
        assert!(resp["error"].is_string());
    }
    assert_eq!(
        call(
            &e.app,
            "PATCH",
            "/api/tasks/99999/field-visibility",
            Some(patch("dueAt", json!(true)))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &e.app,
            "PATCH",
            "/api/tasks/abc/field-visibility",
            Some(patch("dueAt", json!(true)))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{ida}"), None)
            .await
            .1["hiddenFields"],
        json!(["dueAt", "note"])
    );

    // the project preference follows archive/restore and column moves, and generated repeats inherit it
    call(
        &e.app,
        "PATCH",
        &format!("/api/tasks/{ida}"),
        Some(json!({ "archived": true })),
    )
    .await;
    call(
        &e.app,
        "PATCH",
        &format!("/api/tasks/{ida}"),
        Some(json!({ "archived": false })),
    )
    .await;
    call(
        &e.app,
        "POST",
        &format!("/api/tasks/{ida}/move"),
        Some(json!({ "columnId": 2 })),
    )
    .await;
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{ida}"), None)
            .await
            .1["hiddenFields"],
        json!(["dueAt", "note"])
    );
    call(&e.app, "POST", &format!("/api/tasks/{ida}/complete"), None).await;
    let (_, list, _) = call(&e.app, "GET", "/api/tasks?q=A%20edited", None).await;
    let next = list
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] != ida)
        .expect("the repeat");
    assert_eq!(
        next["hiddenFields"],
        json!(["dueAt", "note"]),
        "a generated repeat is in the same project"
    );

    // moving between projects derives visibility from the destination project and back again
    call(
        &e.app,
        "PATCH",
        &format!("/api/tasks/{ido}/field-visibility"),
        Some(patch("tags", json!(true))),
    )
    .await;
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{ido}"), None)
            .await
            .1["hiddenFields"],
        json!(["tags"])
    );
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{idb}"), None)
            .await
            .1["hiddenFields"],
        json!(["dueAt", "note"]),
        "other project visibility does not leak into the first project"
    );
    let (_, moved, _) = call(
        &e.app,
        "POST",
        &format!("/api/tasks/{idb}/move"),
        Some(json!({ "projectId": 2 })),
    )
    .await;
    assert_eq!(moved["hiddenFields"], json!(["tags"]));
    let (_, moved_back, _) = call(
        &e.app,
        "POST",
        &format!("/api/tasks/{idb}/move"),
        Some(json!({ "projectId": 1 })),
    )
    .await;
    assert_eq!(moved_back["hiddenFields"], json!(["dueAt", "note"]));

    // deleting a task leaves the project preference intact; deleting the project removes its rows
    call(&e.app, "DELETE", &format!("/api/tasks/{ida}"), None).await;
    let project_rows: i64 = e
        .store
        .run(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM project_hidden_fields WHERE project_id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        project_rows, 2,
        "task deletion keeps project presentation preferences"
    );
    assert_eq!(
        call(&e.app, "GET", &format!("/api/tasks/{idb}"), None)
            .await
            .1["hiddenFields"],
        json!(["dueAt", "note"])
    );
    assert_eq!(
        call(&e.app, "DELETE", "/api/projects/2", None).await.0,
        StatusCode::OK
    );
    let other_rows: i64 = e
        .store
        .run(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM project_hidden_fields WHERE project_id = 2",
                [],
                |r| r.get(0),
            )
            .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        other_rows, 0,
        "project deletion cascades hidden-field preferences"
    );
}

#[tokio::test]
async fn all_board_spans_active_projects_and_task_context_opens_done_tasks() {
    let e = env();
    call(
        &e.app,
        "POST",
        "/api/projects",
        Some(json!({ "name": "Two" })),
    )
    .await;
    call(
        &e.app,
        "POST",
        "/api/projects",
        Some(json!({ "name": "Archived" })),
    )
    .await;
    sql(
        &e,
        "INSERT INTO columns (project_id, name, position, hidden) VALUES (2, 'Parked', 9000, 1);
         INSERT INTO tasks (column_id, title, position) VALUES ((SELECT id FROM columns WHERE name = 'Parked'), 'parked in two', 1);
         INSERT INTO tasks (column_id, title, position) VALUES ((SELECT id FROM columns WHERE project_id = 2 AND is_done = 1), 'done in two', 1);
         INSERT INTO tasks (column_id, title, position, archived) VALUES ((SELECT id FROM columns WHERE project_id = 2 AND name = 'Open'), 'archived in two', 2, 1);
         INSERT INTO tasks (column_id, title, position) VALUES ((SELECT id FROM columns WHERE project_id = 3 AND name = 'Open'), 'in archived project', 1);
         UPDATE projects SET archived = 1 WHERE id = 3;",
    )
    .await;
    let (st, body, _) = call(&e.app, "GET", "/api/all/board", None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(
        body["project"]["id"], "all",
        "the payload identifies the all-projects scope"
    );
    let projects: Vec<i64> = body["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(projects, vec![1, 2], "only active projects, in order");
    let cols = body["columns"].as_array().unwrap();
    assert!(cols
        .iter()
        .any(|c| c["projectId"] == 2 && c["name"] == "Parked"));
    assert!(cols.iter().all(|c| c["projectId"] != 3));
    let tasks = body["tasks"].as_array().unwrap();
    let by_title = |title: &str| tasks.iter().find(|t| t["title"] == title).unwrap();
    assert_eq!(by_title("done in two")["projectId"], 2);
    assert_eq!(by_title("parked in two")["projectId"], 2);
    assert!(tasks.iter().all(|t| t["title"] != "archived in two"));
    assert!(tasks.iter().all(|t| t["title"] != "in archived project"));
    assert!(tasks.iter().all(|t| t["projectId"].is_i64()));

    let done_id = by_title("done in two")["id"].as_i64().unwrap();
    let archived_id: i64 = e
        .store
        .run(|c| {
            c.query_row(
                "SELECT id FROM tasks WHERE title = 'archived in two'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        })
        .await
        .unwrap();
    let (st, ctx, _) = call(
        &e.app,
        "GET",
        &format!("/api/tasks/{done_id}/context"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ctx}");
    assert_eq!(ctx["task"]["title"], "done in two");
    assert_eq!(ctx["project"]["id"], 2);
    assert!(ctx["columns"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["projectId"] == 2));
    let (st, _, _) = call(
        &e.app,
        "GET",
        &format!("/api/tasks/{archived_id}/context"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _, _) = call(&e.app, "GET", "/api/tasks/99999/context", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}
