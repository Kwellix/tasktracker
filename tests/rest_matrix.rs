//! The REST route matrix recorded from the legacy Fastify server (`rest-matrix.json` →
//! `baseline.json`): every request must produce the same status, media type and normalized body,
//! and leave the same rows behind. Recorded with `TZ=Europe/Kyiv LC_ALL=en_US.UTF-8`.
mod common;
use axum::body::Body;
use axum::http::{header, Request};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

fn app() -> (tempfile::TempDir, axum::Router, tasktracker::db::Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = tasktracker::db::Store::open(&dir.path().join("rest.db"), 4).unwrap();
    let router = tasktracker::http::router(
        tasktracker::http::AppState::new(store.clone()),
        dir.path().join("no-dist"),
    );
    (dir, router, store)
}

#[tokio::test(flavor = "multi_thread")]
async fn every_route_matches_the_legacy_matrix_and_leaves_the_same_rows() {
    std::env::set_var("TZ", "Europe/Kyiv");
    let matrix = common::read_json("test/characterization/rest-matrix.json");
    let baseline = common::read_json("test/characterization/baseline.json");
    let (_dir, app, store) = app();
    let want = baseline["rest"].as_array().unwrap();
    assert_eq!(matrix.as_array().unwrap().len(), want.len());
    for (m, w) in matrix.as_array().unwrap().iter().zip(want) {
        let method = m["method"].as_str().unwrap();
        let path = m["path"].as_str().unwrap();
        let mut req = Request::builder().method(method).uri(path);
        let body = if let Some(raw) = m.get("raw") {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(raw.as_str().unwrap().to_string())
        } else if let Some(b) = m.get("body") {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(b.to_string())
        } else {
            Body::empty()
        };
        let res = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status().as_u16();
        let ctype = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .to_string();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let label = format!("{method} {path}");
        assert_eq!(w["req"], label.as_str());
        assert_eq!(
            u64::from(status),
            w["status"].as_u64().unwrap(),
            "{label}: status"
        );
        assert_eq!(ctype, w["type"].as_str().unwrap(), "{label}: media type");
        if w.get("statusOnly").is_none() {
            let got: Value = serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()));
            assert_eq!(common::normalize(&got), w["body"], "{label}: body");
        }
    }
    // The database ends up in the same state as the legacy run's.
    let rows = store
        .run(|c| {
            let tables: Vec<String> = c.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            tables.into_iter().filter(|t| t != "settings" && t != "project_hidden_fields" && t != "project_icons").map(|t| (t.clone(), common::rows(c, &format!("SELECT * FROM {t} ORDER BY 1, 2")))).collect::<Vec<_>>()
        })
        .await
        .unwrap();
    for (table, got) in rows {
        assert_eq!(
            common::normalize(&got),
            baseline["db"]["rows"][&table],
            "rows of {table}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_api_paths_and_methods_are_json_never_the_web_shell() {
    let (_dir, app, _store) = app();
    for (method, path) in [
        ("GET", "/api/nope"),
        ("GET", "/api/tasks/open/nope/nope"),
        ("DELETE", "/api/board"),
        ("POST", "/api/health"),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status().as_u16(), 404, "{method} {path}");
        assert!(res.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("application/json"));
        let v: Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(v["error"], "Not found");
    }
}
