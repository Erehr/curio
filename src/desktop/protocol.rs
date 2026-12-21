//! The `thumb://` protocol, what it serves and the media server that streams video and sound to the web view.

use crate::desktop::AppState;
use std::path::Path;
use tauri::Manager;
use crate::core::session::media::{self, Full, MediaError};
use crate::desktop::config::load_config;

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
/// Open-ended media probes (`bytes=0-`) stay small so the web view parses container headers without waiting on a multi-megabyte buffer copy.
const MEDIA_START_CAP: u64 = 512 << 10;
/// Open-ended media reads after the start stay responsive for seeks and tail `moov` atoms while keeping request rate modest during playback.
const MEDIA_STREAM_CAP: u64 = 1 << 20;

/// The span a `Range` header asks for and whether its end was left open: `Ok(None)` without one, `Err` when it lies outside the file.
fn byte_range(range: Option<&str>, len: u64) -> Result<Option<(u64, u64, bool)>, ()> {
    let Some(r) = range.and_then(|r| r.trim().strip_prefix("bytes=")) else { return Ok(None) };
    let Some((a, b)) = r.split_once('-') else { return Ok(None) };
    let (start, end, open) = if a.is_empty() {
        let n: u64 = b.trim().parse().map_err(|_| ())?;
        (len.saturating_sub(n), len.saturating_sub(1), false)
    } else {
        let start: u64 = a.trim().parse().map_err(|_| ())?;
        let open = b.trim().is_empty();
        let end = if open { len.saturating_sub(1) } else { b.trim().parse::<u64>().map_err(|_| ())?.min(len.saturating_sub(1)) };
        (start, end, open)
    };
    if len == 0 || start > end || start >= len {
        return Err(());
    }
    Ok(Some((start, end, open)))
}

/// Serve a file honouring HTTP Range requests (video seeking; big media files are never read whole).
fn serve_file(path: &Path, mime: &str, range: Option<&str>, immutable: bool) -> tauri::http::Response<Vec<u8>> {
    let mut r = serve_file_for(path, mime, range, APP_ORIGIN);
    if immutable && r.status() == 200 {
        r.headers_mut().insert("Cache-Control", tauri::http::HeaderValue::from_static("private, max-age=31536000, immutable"));
    }
    r
}

/// Serves an SVG with the theme foreground color applied to `currentColor` and uncolored fills, keeping the same sandbox CSP as `serve_file`.
fn serve_svg(path: &Path, fg: &str, immutable: bool) -> tauri::http::Response<Vec<u8>> {
    if std::fs::metadata(path).map_or(true, |m| m.len() > 32 << 20) {
        return serve_file(path, "image/svg+xml", None, immutable);
    }
    let Ok(raw) = std::fs::read(path) else { return http_response(404, "text/plain", vec![]) };
    let body = crate::core::thumbs::decode::tint_svg(&raw, fg);
    let mut b = tauri::http::Response::builder()
        .status(200)
        .header("Content-Type", "image/svg+xml")
        .header("X-Content-Type-Options", "nosniff")
        .header("Access-Control-Allow-Origin", APP_ORIGIN)
        .header("Content-Security-Policy", "sandbox; default-src 'none'; style-src 'unsafe-inline'");
    if immutable {
        b = b.header("Cache-Control", "private, max-age=31536000, immutable");
    }
    b.body(body).unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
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
            .body(Vec::new())
            .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
    };
    let Ok(parsed) = byte_range(range, len) else { return refused() };
    let media = mime.starts_with("video/") || mime.starts_with("audio/");
    let fallback = (media && len > 32 << 20).then_some((0, len - 1, true));
    let sandbox_csp = mime.contains("svg") || mime.contains("html") || mime.contains("xml");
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
                .header("Access-Control-Allow-Origin", origin);
            if sandbox_csp {
                b = b.header("Content-Security-Policy", "sandbox; default-src 'none'; style-src 'unsafe-inline'");
            }
            b.body(buf).unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
        }
        None => {
            let mut buf = Vec::with_capacity(len as usize);
            let _ = f.read_to_end(&mut buf);
            let mut b = tauri::http::Response::builder()
                .status(200)
                .header("Content-Type", mime)
                .header("X-Content-Type-Options", "nosniff")
                .header("Accept-Ranges", "bytes")
                .header("Access-Control-Allow-Origin", origin);
            if sandbox_csp {
                b = b.header("Content-Security-Policy", "sandbox; default-src 'none'; style-src 'unsafe-inline'");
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

/// Extensions the web view draws or plays itself, or that the window's readers and font samples read in ranges; the rest are decoded for it.
fn web_view_shows(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "jfif" | "jpe" | "png" | "apng" | "gif" | "webp" | "avif" | "svg" | "bmp" | "ico")
        || matches!(ext, "mp4" | "webm" | "m4v" | "mp3" | "wav" | "ogg" | "oga" | "m4a" | "flac" | "aac" | "opus" | "pdf")
        // books and comics read in ranges by the built-in reader
        || matches!(ext, "epub" | "fb2" | "fbz" | "mobi" | "azw3" | "azw" | "prc" | "cbz" | "cb7" | "zip")
        // the list's font samples load the file itself
        || matches!(ext, "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2")
        // the text viewer unpacks a saved page's parts itself, past the text's limit
        || matches!(ext, "mhtml" | "mht")
}

/// The playable file for `/v/<id>`, or why there is none; a failed conversion is logged.
fn serve_playable(st: &AppState, id: &str, compat: bool, range: Option<&str>) -> tauri::http::Response<Vec<u8>> {
    match media::playable(st, id.parse().unwrap_or(0), compat) {
        Ok((path, mime)) => serve_file(&path, &mime, range, false),
        Err(e) => {
            if let MediaError::Unreadable(why) = &e {
                crate::core::system::logging::warn(&format!("playable copy for item {id} failed: {why}"));
            }
            refused(e)
        }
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

pub(super) fn serve(app: &tauri::AppHandle, path: &str, range: Option<&str>, immutable: bool, raw_mode: crate::core::thumbs::raw::RawPreviewMode, fg: Option<&str>) -> tauri::http::Response<Vec<u8>> {
    let st = app.state::<AppState>();
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let picture = |b: Vec<u8>| http_response(200, media::picture_mime(&b), b);
    let raw_picture = |(b, tag): (Vec<u8>, Option<&'static str>)| {
        let mut r = picture(b);
        if let Some(t) = tag {
            r.headers_mut().insert("X-Curio-Raw-Source", tauri::http::HeaderValue::from_static(t));
            r.headers_mut().insert("Access-Control-Expose-Headers", tauri::http::HeaderValue::from_static("X-Curio-Raw-Source"));
        }
        r
    };
    match parts.as_slice() {
        // /t/<uid>/<ver> — thumbnail
        ["t", uid, ver] => media::thumbnail(&st, uid, ver.parse().unwrap_or(0)).map_or_else(|| http_response(404, "text/plain", vec![]), picture),
        // /p/<id>/<size> — scaled preview (progressive loading of large images)
        ["p", id, size] => media::preview_with_raw(&st, id.parse().unwrap_or(0), size.parse().unwrap_or(2048).clamp(256, 8192), raw_mode).map_or_else(refused, raw_picture),
        // /w/<id> — loudness peaks of a sound, for waveforms
        ["w", id] => media::waveform(&st, id.parse().unwrap_or(0)).map_or_else(refused, |b| http_response(200, "application/octet-stream", b)),
        // /f/<id> — the original, or a full-size decoded copy for formats the web view can't show
        ["f", id] => match media::full_with_raw(&st, id.parse().unwrap_or(0), raw_mode, web_view_shows) {
            Ok(Full::File(path, "image/svg+xml")) if fg.is_some() && range.is_none() => serve_svg(&path, fg.unwrap(), immutable),
            Ok(Full::File(path, mime)) => serve_file(&path, mime, range, immutable),
            Ok(Full::Decoded(b, tag)) => raw_picture((b, tag)),
            Err(e) => refused(e),
        },
        // /v/<id> — web-playable video/audio (the original when compatible, else a cached converted copy); /v/<id>/compat forces a re-encoded copy after a player error
        ["v", id] => serve_playable(&st, id, false, range),
        ["v", id, "compat"] => serve_playable(&st, id, true, range),
        // /x/<id>[/<bytes>|/thumb] — text content (txt, md, json, code), capped at 4 MB; the grid asks for what a thumbnail reads
        ["x", id] | ["x", id, _] => {
            let cap = match parts.get(2).copied() {
                Some("thumb") => crate::core::consts::TEXT_THUMB_BYTES,
                other => other.and_then(|n| n.parse().ok()).unwrap_or(media::TEXT_CAP),
            };
            media::text(&st, id.parse().unwrap_or(0), cap).map_or_else(refused, |b| http_response(200, "text/plain; charset=utf-8", b))
        }
        // /a/<id>/<size>/<name...> — one entry of a ZIP/CBZ/EPUB/7z/CB7 archive, scaled when size > 0
        ["a", id, size, rest @ ..] if !rest.is_empty() => {
            let joined = rest.join("/");
            let Some(name) = crate::core::plugins::pages::percent_decode(&joined) else { return http_response(404, "text/plain", vec![]) };
            match media::archive_entry(&st, id.parse().unwrap_or(0), &name, size.parse().unwrap_or(0)) {
                Some((mime, bytes)) => {
                    let mut r = http_response(200, mime, bytes);
                    r.headers_mut().insert("Cache-Control", tauri::http::HeaderValue::from_static("private, max-age=31536000, immutable"));
                    r
                }
                None => http_response(404, "text/plain", vec![]),
            }
        }
        // /m/<id>/<rel...> — a 3D model and its grouped members or sibling materials, buffers and textures
        ["m", id, rest @ ..] if !rest.is_empty() => match media::model_file(&st, id.parse().unwrap_or(0), &rest.join("/")) {
            Some(file) => serve_file(&file, crate::core::plugins::pages::page_mime(&file), range, immutable),
            None => http_response(404, "text/plain", vec![]),
        },
        _ => http_response(404, "text/plain", vec![]),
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
    let token = crate::desktop::process::new_token();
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

#[cfg(target_os = "linux")]
fn answer_media(app: &tauri::AppHandle, token: &str, req: tiny_http::Request) {
    use std::io::{Read, Seek, SeekFrom};
    let empty = |code: u16| tiny_http::Response::empty(code);
    let url = req.url().split('?').next().unwrap_or("").trim_matches('/').to_string();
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
    let found = media::playable(&st, id, compat);
    let Some((path, mime, mut file, len)) = found.ok().and_then(|(path, mime)| {
        let file = std::fs::File::open(&path).ok()?;
        let len = file.metadata().ok()?.len();
        Some((path, mime, file, len))
    }) else {
        let _ = req.respond(empty(404));
        return;
    };
    let _ = path;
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
