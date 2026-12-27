//! The `thumb://` protocol, what it serves and the media server that streams video and sound to the web view.

use crate::desktop::AppState;
use std::path::Path;
use tauri::Manager;
use crate::core::session::media::MediaError;
use crate::core::session::routes::{self, byte_range, Found};
use crate::core::config::load_config;

/// The only page allowed to read these responses from script.
#[cfg(windows)]
pub(super) const APP_ORIGIN: &str = "http://tauri.localhost";

#[cfg(not(windows))]
pub(super) const APP_ORIGIN: &str = "tauri://localhost";

/// Windows showing a web page ("Open Link in App") are labelled like this and never see library files.
pub(crate) const WEB_WINDOW_PREFIX: &str = "web";

pub(super) fn http_response(status: u16, mime: &str, body: Vec<u8>) -> tauri::http::Response<Vec<u8>> {
    tauri::http::Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("X-Content-Type-Options", "nosniff")
        .header("Access-Control-Allow-Origin", APP_ORIGIN)
        // a refusal is never kept: the same address answers once its thumbnail or preview is made
        .header("Cache-Control", if status == 200 { "max-age=31536000, immutable" } else { "no-store" })
        .body(body)
        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

/// What one ranged reply carries at most; the player asks again for the rest.
const RANGE_CAP: u64 = 8 << 20;
/// The largest file answered without a range.
const WHOLE_CAP: u64 = 1 << 30;
/// Open-ended media probes (`bytes=0-`) stay small so the web view parses container headers without waiting on a multi-megabyte buffer copy.
const MEDIA_START_CAP: u64 = 512 << 10;
/// Open-ended media reads after the start stay responsive for seeks and tail `moov` atoms while keeping request rate modest during playback.
const MEDIA_STREAM_CAP: u64 = 1 << 20;

/// Serve a file honouring HTTP Range requests (video seeking; big media files are never read whole).
fn serve_file(path: &Path, mime: &str, range: Option<&str>, immutable: bool) -> tauri::http::Response<Vec<u8>> {
    let mut r = serve_file_for(path, mime, range, APP_ORIGIN);
    if immutable && r.status() == 200 {
        r.headers_mut().insert("Cache-Control", tauri::http::HeaderValue::from_static("private, max-age=31536000, immutable"));
    }
    r
}

/// A file, or the part of it a `Range` header asks for, readable from script at `origin`.
pub(super) fn serve_file_for(path: &Path, mime: &str, range: Option<&str>, origin: &str) -> tauri::http::Response<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return http_response(404, "text/plain", vec![]) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let refused = || {
        tauri::http::Response::builder()
            .status(416)
            .header("Content-Range", format!("bytes */{len}"))
            .header("Access-Control-Allow-Origin", origin)
            .header("Access-Control-Expose-Headers", "Content-Range")
            .body(Vec::new())
            .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
    };
    let Ok(parsed) = byte_range(range, len) else { return refused() };
    let media = mime.starts_with("video/") || mime.starts_with("audio/");
    let fallback = (media && len > 32 << 20).then_some((0, len - 1, true));
    let sandbox_csp = routes::is_active(mime);
    match parsed.or(fallback) {
        Some((start, end, open)) => {
            let cap = if media && open { if start == 0 { MEDIA_START_CAP } else { MEDIA_STREAM_CAP } } else { RANGE_CAP };
            let end = end.min(start + cap - 1);
            let mut buf = vec![0u8; (end - start + 1) as usize];
            if f.seek(SeekFrom::Start(start)).is_err() || f.read_exact(&mut buf).is_err() {
                return refused();
            }
            let mut b = tauri::http::Response::builder()
                .status(206)
                .header("Content-Type", mime)
                .header("X-Content-Type-Options", "nosniff")
                .header("Accept-Ranges", "bytes")
                .header("Content-Range", format!("bytes {start}-{end}/{len}"))
                .header("Content-Length", buf.len().to_string())
                .header("Access-Control-Allow-Origin", origin)
                .header("Access-Control-Expose-Headers", "Content-Range");
            if sandbox_csp {
                b = b.header("Content-Security-Policy", routes::FILE_POLICY);
            }
            b.body(buf).unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
        }
        None => {
            // it is handed over in one piece, held in memory
            let mut buf = Vec::new();
            if len > WHOLE_CAP || buf.try_reserve_exact(len as usize).is_err() {
                return http_response(413, "text/plain", b"This file is too large to read at once. Ask for parts of it with Range.".to_vec());
            }
            let _ = f.read_to_end(&mut buf);
            let mut b = tauri::http::Response::builder()
                .status(200)
                .header("Content-Type", mime)
                .header("X-Content-Type-Options", "nosniff")
                .header("Accept-Ranges", "bytes")
                .header("Access-Control-Allow-Origin", origin);
            if sandbox_csp {
                b = b.header("Content-Security-Policy", routes::FILE_POLICY);
            }
            b.body(buf).unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
        }
    }
}

/// A media answer that isn't there: 404 for what is gone, 415 with the reason for what can't be read.
fn refused(e: MediaError) -> tauri::http::Response<Vec<u8>> {
    match e {
        MediaError::NotFound => http_response(404, "text/plain", vec![]),
        MediaError::Unreadable(why) => http_response(415, "text/plain", why.into_bytes()),
    }
}

/// Tauri's default WebView2 switches, sound that may start without a click (hovering a song), and
/// optionally no GPU. Every window of a process must use the same ones.
pub(super) fn browser_args() -> String {
    let mut args = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --enable-features=OverlayScrollbar --autoplay-policy=no-user-gesture-required".to_string();
    if !load_config().gpu {
        args.push_str(" --disable-gpu");
    }
    args
}

pub(super) fn serve(app: &tauri::AppHandle, path: &str, query: &str, range: Option<&str>) -> tauri::http::Response<Vec<u8>> {
    match routes::find(&app.state::<AppState>(), path, query, range.is_some()) {
        Ok(Found::File { path, mime, versioned }) => serve_file(&path, &mime, range, versioned),
        Ok(Found::Bytes { body, mime, raw_source, versioned }) => {
            let mut r = http_response(200, mime, body);
            if let Some(t) = raw_source {
                r.headers_mut().insert("X-Curio-Raw-Source", tauri::http::HeaderValue::from_static(t));
                r.headers_mut().insert("Access-Control-Expose-Headers", tauri::http::HeaderValue::from_static("X-Curio-Raw-Source"));
            }
            if routes::is_active(mime) {
                r.headers_mut().insert("Content-Security-Policy", tauri::http::HeaderValue::from_static(routes::FILE_POLICY));
            }
            if !versioned {
                r.headers_mut().insert("Cache-Control", tauri::http::HeaderValue::from_static("no-store"));
            }
            r
        }
        Err(e) => refused(e),
    }
}

/// Where the player fetches media from when it can't use the custom scheme.
pub(super) static MEDIA_BASE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// WebKitGTK's player fails on a custom scheme ("Loading failed, error: FormatError" from
/// MediaPlayerPrivateGStreamer), so on Linux it gets a local address. Loopback only, and each request
/// must carry a token made fresh for this run.
#[cfg(target_os = "linux")]
pub(super) fn start_media_server(app: &tauri::AppHandle) {
    let Ok(server) = tiny_http::Server::http("127.0.0.1:0") else { return };
    let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
    let token = crate::core::library::control::new_token();
    if MEDIA_BASE.set(format!("http://127.0.0.1:{port}/{token}")).is_err() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        for req in server.incoming_requests() {
            let app = app.clone();
            let token = token.clone();
            // the player holds a connection open while it reads ahead and seeks
            std::thread::spawn(move || answer_media(&app, &token, req));
        }
    });
}

#[allow(dead_code)]
fn answer_media(app: &tauri::AppHandle, token: &str, req: tiny_http::Request) {
    use std::io::{Read, Seek, SeekFrom};
    let empty = |code: u16| tiny_http::Response::empty(code);
    let (url, query) = req.url().split_once('?').unwrap_or((req.url(), ""));
    let (url, query) = (url.trim_matches('/').to_string(), query.to_string());
    let parts: Vec<&str> = url.split('/').collect();
    let (id, compat) = match parts[..] {
        [t, "v", id] if t == token => (id.parse::<i64>().ok(), false),
        [t, "v", id, "compat"] if t == token => (id.parse::<i64>().ok(), true),
        _ => (None, false),
    };
    let is_read = matches!(req.method(), tiny_http::Method::Get | tiny_http::Method::Head);
    let Some(id) = id.filter(|_| is_read) else {
        let _ = req.respond(empty(404));
        return;
    };
    let st = app.state::<AppState>();
    let found = routes::find(&st, &format!("/v/{id}{}", if compat { "/compat" } else { "" }), &query, true);
    let Some((mime, mut file, len)) = found.ok().and_then(|found| {
        let Found::File { path, mime, .. } = found else { return None };
        let file = std::fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        Some((mime, file, len))
    }) else {
        let _ = req.respond(empty(404));
        return;
    };
    let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).ok();
    let range = req.headers().iter().find(|h| h.field.equiv("Range")).map(|h| h.value.as_str().to_string());
    let Ok(wanted) = byte_range(range.as_deref(), len) else {
        // says how long the file is, so the player can ask again for a part that exists
        let mut refused = empty(416);
        if let Some(h) = header("Content-Range", &format!("bytes */{len}")) {
            refused.add_header(h);
        }
        let _ = req.respond(refused);
        return;
    };
    let (status, start, count) = match wanted {
        Some((start, end, _)) => (206, start, end - start + 1),
        None => (200, 0, len),
    };
    if file.seek(SeekFrom::Start(start)).is_err() {
        let _ = req.respond(empty(500));
        return;
    }
    let mut headers: Vec<tiny_http::Header> = [header("Content-Type", &mime), header("Accept-Ranges", "bytes"), header("Access-Control-Allow-Origin", "*")].into_iter().flatten().collect();
    if status == 206 {
        headers.extend(header("Content-Range", &format!("bytes {start}-{}/{len}", start + count - 1)));
    }
    let _ = req.respond(tiny_http::Response::new(tiny_http::StatusCode(status), headers, file.take(count), Some(count as usize), None));
}
