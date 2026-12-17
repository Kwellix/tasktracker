//! The built web app: static files, caching rules and the navigation fallback.
//! A navigation (an extensionless GET that accepts HTML) gets the shell; a missing file, worker,
//! manifest, icon or `/api` path never does.
use super::json_response;
use axum::{
    body::Body,
    extract::State,
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

#[derive(Clone)]
pub struct Assets {
    pub root: Arc<PathBuf>,
}

impl Assets {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root: Arc::new(root),
        }
    }

    /// True when the directory holds a built app.
    pub fn is_built(&self) -> bool {
        self.root.join("index.html").is_file()
    }
}

fn plain(status: StatusCode, text: &str) -> Response {
    let mut r = (status, text.to_string()).into_response();
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// A safe path under the root for a URL path, or `None` if it tries to leave it.
fn resolve(root: &Path, url_path: &str) -> Option<PathBuf> {
    let decoded = percent_decode(url_path.trim_start_matches('/'))?;
    let mut out = root.to_path_buf();
    for c in Path::new(&decoded).components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok().filter(|s| !s.contains('\0'))
}

fn wants_html(h: &HeaderMap) -> bool {
    match h.get(header::ACCEPT).and_then(|v| v.to_str().ok()) {
        None => true,
        Some(a) => a.contains("text/html") || a.contains("*/*"),
    }
}

async fn send_file(
    path: &Path,
    req_headers: &HeaderMap,
    head: bool,
    immutable: bool,
) -> Option<Response> {
    let meta = tokio::fs::metadata(path)
        .await
        .ok()
        .filter(|m| m.is_file())?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis());
    let etag = format!("W/\"{:x}-{:x}\"", meta.len(), mtime);
    let cache = if immutable {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let mut res = if req_headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim() == etag))
    {
        Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .body(Body::empty())
            .ok()?
    } else {
        let bytes = if head {
            Vec::new()
        } else {
            tokio::fs::read(path).await.ok()?
        };
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        let mut r = Response::new(Body::from(bytes));
        let ct =
            if mime.type_() == "text" || mime.subtype() == "javascript" || mime.subtype() == "json"
            {
                format!("{mime}; charset=utf-8")
            } else {
                mime.to_string()
            };
        r.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_str(&ct).ok()?);
        r.headers_mut()
            .insert(header::CONTENT_LENGTH, HeaderValue::from(meta.len()));
        r
    };
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    res.headers_mut()
        .insert(header::ETAG, HeaderValue::from_str(&etag).ok()?);
    res.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Some(res)
}

/// Everything that is not a REST route.
pub async fn serve(
    State(assets): State<Assets>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") {
        return json_response(StatusCode::NOT_FOUND, &json!({ "error": "Not found" }));
    }
    let head = method == Method::HEAD;
    if method != Method::GET && !head {
        return plain(StatusCode::NOT_FOUND, "Not found");
    }
    if !assets.is_built() {
        return plain(StatusCode::SERVICE_UNAVAILABLE, &format!("The web app is not built: {} has no index.html. Run `npm run build`, or set TASKTRACKER_DIST to a built web/dist directory.", assets.root.display()));
    }
    let Some(file) = resolve(&assets.root, path) else {
        return plain(StatusCode::NOT_FOUND, "Not found");
    };
    let last = path.rsplit('/').next().unwrap_or("");
    let is_file_request =
        last.contains('.') || path.starts_with("/assets/") || path.starts_with("/icons/");
    if !path.ends_with('/') && path != "/" {
        if let Some(r) = send_file(&file, &headers, head, path.starts_with("/assets/")).await {
            return r;
        }
    }
    if is_file_request || !wants_html(&headers) {
        return plain(StatusCode::NOT_FOUND, "Not found");
    }
    match send_file(&assets.root.join("index.html"), &headers, head, false).await {
        Some(r) => r,
        None => plain(StatusCode::NOT_FOUND, "Not found"),
    }
}
