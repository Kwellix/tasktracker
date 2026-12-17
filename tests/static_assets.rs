//! The production web app: shell, worker, manifest, fingerprinted assets and deep links.
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

struct Site {
    _dir: tempfile::TempDir,
    app: axum::Router,
}

fn site() -> Site {
    let dir = tempfile::tempdir().unwrap();
    let dist = dir.path().join("dist");
    std::fs::create_dir_all(dist.join("assets")).unwrap();
    std::fs::create_dir_all(dist.join("icons")).unwrap();
    std::fs::write(
        dist.join("index.html"),
        "<!doctype html><title>shell</title>",
    )
    .unwrap();
    std::fs::write(dist.join("sw.js"), "self.skipWaiting()").unwrap();
    std::fs::write(
        dist.join("manifest.webmanifest"),
        "{\"name\":\"Task Tracker\"}",
    )
    .unwrap();
    std::fs::write(dist.join("assets/app-abc123.js"), "console.log(1)").unwrap();
    std::fs::write(dist.join("icons/icon-192.png"), [0x89, b'P', b'N', b'G']).unwrap();
    std::fs::write(dir.path().join("secret.txt"), "secret").unwrap();
    let store = tasktracker::db::Store::open(&dir.path().join("s.db"), 2).unwrap();
    let app = tasktracker::http::router(tasktracker::http::AppState::new(store), dist);
    Site { _dir: dir, app }
}

async fn get(
    app: &axum::Router,
    path: &str,
    accept: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut req = Request::builder().uri(path);
    if let Some(a) = accept {
        req = req.header(header::ACCEPT, a);
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    (
        status,
        headers,
        String::from_utf8_lossy(&res.into_body().collect().await.unwrap().to_bytes()).into(),
    )
}

fn header_of(h: &axum::http::HeaderMap, name: header::HeaderName) -> &str {
    h.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
}

#[tokio::test]
async fn application_routes_get_the_shell_revalidated() {
    let s = site();
    for path in [
        "/",
        "/p/3?task=2",
        "/p/all",
        "/p/all?task=2",
        "/calendar",
        "/tasks/open",
        "/tasks/open/12",
    ] {
        let (status, h, body) = get(&s.app, path, Some("text/html,application/xhtml+xml")).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(
            header_of(&h, header::CONTENT_TYPE).starts_with("text/html"),
            "{path}"
        );
        assert_eq!(header_of(&h, header::CACHE_CONTROL), "no-cache", "{path}");
        assert!(body.contains("<title>shell</title>"), "{path}");
    }
}

#[tokio::test]
async fn worker_manifest_and_assets_have_the_right_types_and_caching() {
    let s = site();
    let (st, h, _) = get(&s.app, "/sw.js", None).await;
    assert_eq!(
        (
            st,
            header_of(&h, header::CONTENT_TYPE),
            header_of(&h, header::CACHE_CONTROL)
        ),
        (StatusCode::OK, "text/javascript; charset=utf-8", "no-cache")
    );
    let (st, h, _) = get(&s.app, "/manifest.webmanifest", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        header_of(&h, header::CONTENT_TYPE).starts_with("application/manifest+json"),
        "{}",
        header_of(&h, header::CONTENT_TYPE)
    );
    assert_eq!(header_of(&h, header::CACHE_CONTROL), "no-cache");
    let (st, h, _) = get(&s.app, "/assets/app-abc123.js", None).await;
    assert_eq!(
        (st, header_of(&h, header::CACHE_CONTROL)),
        (StatusCode::OK, "public, max-age=31536000, immutable")
    );
    let (st, h, _) = get(&s.app, "/icons/icon-192.png", None).await;
    assert_eq!(
        (st, header_of(&h, header::CONTENT_TYPE)),
        (StatusCode::OK, "image/png")
    );
    // validators let the shell be revalidated cheaply
    let etag = header_of(&get(&s.app, "/", None).await.1, header::ETAG).to_string();
    let res = s
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::IF_NONE_MATCH, etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_MODIFIED);
}

#[tokio::test]
async fn missing_files_are_real_404s_never_the_shell() {
    let s = site();
    for path in [
        "/assets/missing-abc.js",
        "/icons/nope.png",
        "/missing.js",
        "/favicon.ico",
        "/sw-old.js",
        "/%2e%2e/secret.txt",
        "/assets/../../secret.txt",
    ] {
        let (status, h, body) = get(&s.app, path, Some("*/*")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert!(
            !header_of(&h, header::CONTENT_TYPE).contains("html"),
            "{path}"
        );
        assert!(
            !body.contains("shell") && !body.contains("secret"),
            "{path}"
        );
    }
    // a non-document request for an extensionless path is not a navigation either
    let (status, _, _) = get(&s.app, "/some/where", Some("application/json")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, h, body) = get(&s.app, "/api/unknown", Some("text/html")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(
        header_of(&h, header::CONTENT_TYPE).starts_with("application/json")
            && !body.contains("shell")
    );
}

#[tokio::test]
async fn an_unbuilt_app_is_reported_not_faked() {
    let dir = tempfile::tempdir().unwrap();
    let store = tasktracker::db::Store::open(&dir.path().join("s.db"), 2).unwrap();
    let app = tasktracker::http::router(
        tasktracker::http::AppState::new(store),
        dir.path().join("missing"),
    );
    let (status, _, body) = get(&app, "/", Some("text/html")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.contains("npm run build") && body.contains("TASKTRACKER_DIST"));
    // the API works regardless
    let (status, _, body) = get(&app, "/api/health", None).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "{\"ok\":true}"));
}
