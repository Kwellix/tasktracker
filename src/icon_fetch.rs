//! Download a project icon image from an http(s) URL. The server owns downloading (browsers
//! cannot reliably fetch arbitrary origins), so validate the URL, bound time and bytes, and
//! identify the image by its magic bytes instead of trusting the remote Content-Type.
use crate::domain::AppError;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::time::Duration;

/// Downloaded project icons are capped so a link cannot fill the database.
pub const MAX_ICON_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct FetchedIcon {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
    pub version: String,
}

/// Sniff the supported raster formats. SVG is deliberately excluded: it can carry scripts and
/// is not needed for a small project badge.
pub fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

fn network_error(err: &reqwest::Error) -> AppError {
    let message = if err.is_timeout() {
        "The image server took too long to respond"
    } else if err.is_connect() {
        "Could not connect to the image server"
    } else {
        "Could not download the image"
    };
    AppError::bad(message)
}

pub fn version_of(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().take(12).map(|b| format!("{b:02x}")).collect()
}

/// Fetch `url` as a supported raster image up to [`MAX_ICON_BYTES`].
pub async fn fetch_icon(url: &str) -> Result<FetchedIcon, AppError> {
    let parsed = reqwest::Url::parse(url).map_err(|_| AppError::bad("Enter a valid image URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(AppError::bad(
            "Image URL must start with http:// or https://",
        ));
    }
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent("TaskTracker icon fetcher")
        .build()
        .map_err(|_| AppError::new(500, "Could not prepare the image download"))?;
    let res = client
        .get(parsed)
        .header(
            reqwest::header::ACCEPT,
            "image/png,image/jpeg,image/gif,image/webp,image/*;q=0.8",
        )
        .send()
        .await
        .map_err(|e| network_error(&e))?;
    let status = res.status();
    if !status.is_success() {
        return Err(AppError::bad(format!(
            "Couldn’t download the image (HTTP {})",
            status.as_u16()
        )));
    }
    if res
        .content_length()
        .is_some_and(|n| n as usize > MAX_ICON_BYTES)
    {
        return Err(AppError::bad("That image is too large (max 2 MB)"));
    }
    let mut stream = res.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| network_error(&e))?;
        if bytes.len() + chunk.len() > MAX_ICON_BYTES {
            return Err(AppError::bad("That image is too large (max 2 MB)"));
        }
        bytes.extend_from_slice(&chunk);
    }
    let mime = sniff_image(&bytes)
        .ok_or_else(|| AppError::bad("That link isn’t a PNG, JPEG, GIF or WebP image"))?;
    let version = version_of(&bytes);
    Ok(FetchedIcon {
        mime,
        bytes,
        version,
    })
}
