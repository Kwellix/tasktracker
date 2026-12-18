//! Project icon images: the server downloads a permitted URL, stores bytes in SQLite, serves
//! them with immutable caching, and rejects invalid/oversized/non-image links atomically.
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tasktracker::db::Store;
use tasktracker::http::{router, AppState};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tower::ServiceExt;

const PNG: &[u8] = include_bytes!("../web/public/icons/icon-192.png");
const BADGE: &[u8] = include_bytes!("../web/public/icons/badge-96.png");

async fn image_server() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let path = request
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .split('?')
                    .next()
                    .unwrap_or("/");
                let (status, ctype, body, declared) = match path {
                    "/icon.png" => ("200 OK", "image/png", PNG.to_vec(), None),
                    "/icon2.png" => ("200 OK", "image/png", BADGE.to_vec(), None),
                    "/text" => ("200 OK", "text/plain", b"not an image".to_vec(), None),
                    "/big" => ("200 OK", "image/png", Vec::new(), Some(3_000_000usize)),
                    "/bad-type" => ("200 OK", "image/png", b"{\"not\":\"png\"}".to_vec(), None),
                    _ => ("404 Not Found", "text/plain", b"missing".to_vec(), None),
                };
                let len = declared.unwrap_or(body.len());
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&body).await;
            });
        }
    });
    (format!("http://{addr}"), task)
}

fn app() -> (tempfile::TempDir, axum::Router, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("icons.db"), 4).unwrap();
    let app = router(AppState::new(store.clone()), dir.path().join("no-dist"));
    (dir, app, store)
}

async fn call(
    app: &axum::Router,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut req = Request::builder().method(method).uri(path);
    let body = if let Some(b) = body {
        req = req.header(header::CONTENT_TYPE, "application/json");
        Body::from(b.to_string())
    } else {
        Body::empty()
    };
    let res = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, headers, bytes)
}

fn body_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_applies_serves_and_clears_a_project_icon_image() {
    let (base, server) = image_server().await;
    let (_dir, app, _store) = app();

    let res = call(
        &app,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Images",
            "icon": "🧪",
            "color": "blue",
            "iconImageUrl": format!("{base}/icon.png")
        })),
    )
    .await;
    assert_eq!(
        res.0,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&res.2)
    );
    let project = body_json(&res.2);
    let id = project["id"].as_i64().unwrap();
    assert_eq!(project["icon"], "🧪");
    let icon_url = project["iconImage"].as_str().unwrap().to_string();
    assert!(
        icon_url.starts_with(&format!("/api/projects/{id}/icon?v=")),
        "{icon_url}"
    );

    // The all-projects/home payload carries the same versioned image URL.
    let home = call(&app, Method::GET, "/api/home", None).await;
    let home = body_json(&home.2);
    let listed = home["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap();
    assert_eq!(listed["iconImage"], icon_url);

    let (st, headers, bytes) = call(&app, Method::GET, &icon_url, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/png");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(headers[header::CACHE_CONTROL]
        .to_str()
        .unwrap()
        .contains("immutable"));
    assert_eq!(bytes, PNG);
    assert!(headers.get(header::ETAG).is_some());

    // Clearing the image returns to the emoji and makes the image route 404.
    let res = call(
        &app,
        Method::PATCH,
        &format!("/api/projects/{id}"),
        Some(json!({ "iconImageUrl": null })),
    )
    .await;
    assert_eq!(res.0, StatusCode::OK, "{}", String::from_utf8_lossy(&res.2));
    let cleared = body_json(&res.2);
    assert!(cleared.get("iconImage").is_none(), "{cleared}");
    assert_eq!(cleared["icon"], "🧪");
    let (st, _, bytes) = call(&app, Method::GET, &icon_url, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(
        body_json(&bytes)["error"],
        format!("Project {id} has no icon image")
    );

    // An update can attach an image to an existing project too.
    let res = call(
        &app,
        Method::PATCH,
        &format!("/api/projects/{id}"),
        Some(json!({ "iconImageUrl": format!("{base}/icon.png") })),
    )
    .await;
    assert_eq!(res.0, StatusCode::OK);
    let updated = body_json(&res.2);
    let new_url = updated["iconImage"].as_str().unwrap();
    assert!(new_url.starts_with(&format!("/api/projects/{id}/icon?v=")));
    let (st, _, bytes) = call(&app, Method::GET, new_url, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bytes, PNG);

    // Editing other fields while the icon stays the same keeps the stored image.
    let res = call(
        &app,
        Method::PATCH,
        &format!("/api/projects/{id}"),
        Some(json!({ "name": "Renamed", "icon": "🧪" })),
    )
    .await;
    assert_eq!(res.0, StatusCode::OK);
    let kept = body_json(&res.2);
    assert_eq!(kept["name"], "Renamed");
    assert_eq!(kept["iconImage"], new_url);
    let (st, _, bytes) = call(&app, Method::GET, new_url, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bytes, PNG);

    // Replacing the image overwrites the single per-project row and changes the versioned URL.
    let res = call(
        &app,
        Method::PATCH,
        &format!("/api/projects/{id}"),
        Some(json!({ "iconImageUrl": format!("{base}/icon2.png") })),
    )
    .await;
    assert_eq!(res.0, StatusCode::OK, "{}", String::from_utf8_lossy(&res.2));
    let replaced_img = body_json(&res.2);
    let replacement_url = replaced_img["iconImage"].as_str().unwrap();
    assert_ne!(replacement_url, new_url);
    let (st, _, bytes) = call(&app, Method::GET, replacement_url, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bytes, BADGE);
    let count = _store
        .run(|c| {
            c.query_row("SELECT COUNT(*) FROM project_icons", [], |r| {
                r.get::<_, i64>(0)
            })
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(count, 1);

    // Changing the icon to an emoji clears the old image bytes even without iconImageUrl.
    let res = call(
        &app,
        Method::PATCH,
        &format!("/api/projects/{id}"),
        Some(json!({ "icon": "🦀" })),
    )
    .await;
    assert_eq!(res.0, StatusCode::OK, "{}", String::from_utf8_lossy(&res.2));
    let replaced = body_json(&res.2);
    assert_eq!(replaced["icon"], "🦀");
    assert!(replaced.get("iconImage").is_none(), "{replaced}");
    let (st, _, _) = call(&app, Method::GET, replacement_url, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Re-attaching after the emoji change works and replaces the row in place.
    let res = call(
        &app,
        Method::PATCH,
        &format!("/api/projects/{id}"),
        Some(json!({ "iconImageUrl": format!("{base}/icon.png") })),
    )
    .await;
    assert_eq!(res.0, StatusCode::OK);
    let again = body_json(&res.2);
    let again_url = again["iconImage"].as_str().unwrap();
    let (st, _, bytes) = call(&app, Method::GET, again_url, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bytes, PNG);
    // Only one icon row exists per project; the storage table is keyed by project_id.
    let count = _store
        .run(|c| {
            c.query_row("SELECT COUNT(*) FROM project_icons", [], |r| {
                r.get::<_, i64>(0)
            })
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(count, 1);

    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_or_failed_image_links_are_rejected_without_changing_projects() {
    let (base, server) = image_server().await;
    let (_dir, app, _store) = app();

    let before = body_json(&call(&app, Method::GET, "/api/projects", None).await.2);
    let cases = [
        (
            json!({ "name": "Bad scheme", "iconImageUrl": "data:image/png;base64,AAAA" }),
            "http:// or https://",
        ),
        (
            json!({ "name": "Bad type", "iconImageUrl": 42 }),
            "iconImageUrl must be",
        ),
        (
            json!({ "name": "Not image", "iconImageUrl": format!("{base}/text") }),
            "PNG, JPEG, GIF or WebP",
        ),
        (
            json!({ "name": "Fake type", "iconImageUrl": format!("{base}/bad-type") }),
            "PNG, JPEG, GIF or WebP",
        ),
        (
            json!({ "name": "Too big", "iconImageUrl": format!("{base}/big") }),
            "too large",
        ),
        (
            json!({ "name": "Missing", "iconImageUrl": format!("{base}/missing") }),
            "HTTP 404",
        ),
    ];
    for (body, expected) in cases {
        let res = call(&app, Method::POST, "/api/projects", Some(body)).await;
        assert_eq!(
            res.0,
            StatusCode::BAD_REQUEST,
            "{}",
            String::from_utf8_lossy(&res.2)
        );
        let message = body_json(&res.2)["error"].as_str().unwrap().to_string();
        assert!(
            message.contains(expected),
            "{message:?} should contain {expected:?}"
        );
    }
    let after = body_json(&call(&app, Method::GET, "/api/projects", None).await.2);
    assert_eq!(
        after.as_array().unwrap().len(),
        before.as_array().unwrap().len()
    );

    // A failed image update leaves the project's current icon untouched.
    let created = call(
        &app,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Keep", "iconImageUrl": format!("{base}/icon.png") })),
    )
    .await;
    let created = body_json(&created.2);
    let id = created["id"].as_i64().unwrap();
    let original = created["iconImage"].as_str().unwrap().to_string();
    let res = call(
        &app,
        Method::PATCH,
        &format!("/api/projects/{id}"),
        Some(json!({ "name": "Changed", "iconImageUrl": format!("{base}/text") })),
    )
    .await;
    assert_eq!(res.0, StatusCode::BAD_REQUEST);
    let board = body_json(
        &call(
            &app,
            Method::GET,
            &format!("/api/projects/{id}/board"),
            None,
        )
        .await
        .2,
    );
    assert_eq!(board["project"]["name"], "Keep");
    assert_eq!(board["project"]["iconImage"], original);

    server.abort();
}
