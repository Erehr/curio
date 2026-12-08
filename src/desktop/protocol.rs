//! The `thumb://` protocol, what it serves and the media server that streams video and sound to the web view.

use crate::desktop::media::copy_file;
use crate::desktop::AppState;
use std::path::{Path, PathBuf};
use parking_lot::Mutex;
use tauri::Manager;
use crate::core::model::*;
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

/// The span a `Range` header asks for: `Ok(None)` without one, `Err` when it lies outside the file.
fn byte_range(range: Option<&str>, len: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(r) = range.and_then(|r| r.trim().strip_prefix("bytes=")) else { return Ok(None) };
    let Some((a, b)) = r.split_once('-') else { return Ok(None) };
    let (start, end) = if a.is_empty() {
        let n: u64 = b.trim().parse().map_err(|_| ())?;
        (len.saturating_sub(n), len.saturating_sub(1))
    } else {
        let start: u64 = a.trim().parse().map_err(|_| ())?;
        let end = if b.trim().is_empty() { len.saturating_sub(1) } else { b.trim().parse::<u64>().map_err(|_| ())?.min(len.saturating_sub(1)) };
        (start, end)
    };
    if len == 0 || start > end || start >= len {
        return Err(());
    }
    Ok(Some((start, end)))
}

/// What one ranged reply carries at most; the player asks again for the rest.
const RANGE_CAP: u64 = 8 << 20;

/// Serve a file honouring HTTP Range requests (video seeking; big media files are never read whole).
fn serve_file(path: &Path, mime: &str, range: Option<&str>) -> tauri::http::Response<Vec<u8>> {
    serve_file_for(path, mime, range, APP_ORIGIN)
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
    let fallback = (media && len > 32 << 20).then_some((0, len - 1));
    let sandbox_csp = mime.contains("svg") || mime.contains("html") || mime.contains("xml");
    match parsed.or(fallback) {
        Some((start, end)) => {
            let end = end.min(start + RANGE_CAP - 1);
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

/// The file to play for an item without FFmpeg: the copy it made earlier when there is one, else the original.
fn playable_plain(st: &AppState, id: i64) -> Result<(PathBuf, String), (u16, String)> {
    let Some((abs, ext, _, uid, ver, _)) = asset_info(st, id) else { return Err((404, String::new())) };
    if let Some(copy) = copy_file(st, &uid, ver).filter(|p| p.exists()) {
        return Ok((copy, "video/mp4".to_string()));
    }
    Ok((PathBuf::from(abs), mime_for_ext(&ext).to_string()))
}

static KNOWN: std::sync::OnceLock<Mutex<std::collections::HashMap<(String, i64), bool>>> = std::sync::OnceLock::new();

pub(super) fn clear_playable_cache() {
    if let Some(known) = KNOWN.get() {
        known.lock().clear();
    }
}

/// The file to play for an item: the original when the web view can play it, else a copy FFmpeg converts now and keeps.
/// `compat` forces a re-encoded 8-bit H.264/AAC copy after the web view failed to decode what looked playable.
fn playable_file(st: &AppState, id: i64, compat: bool) -> Result<(PathBuf, String), (u16, String)> {
    if crate::core::media::engine() != crate::core::media::Engine::Ffmpeg {
        return if compat { Err((415, "ffmpeg is not available".to_string())) } else { playable_plain(st, id) };
    }
    let Some((abs, ext, _, uid, ver, _)) = asset_info(st, id) else { return Err((404, String::new())) };
    let key_base = format!("{}_{ver}", crate::core::thumbs::cache_key(&uid));
    if let Some(prev) = st.previews_dir.read().clone() {
        let compat_path = prev.join("video").join(format!("{key_base}_c.mp4"));
        if compat_path.exists() {
            return Ok((compat_path, "video/mp4".to_string()));
        }
    }
    let src = Path::new(&abs);
    if compat {
        let Some(prev) = st.previews_dir.read().clone() else { return Err((404, String::new())) };
        return crate::core::media::ffmpeg::playable_copy(src, &prev.join("video"), &format!("{key_base}_c"), true)
            .map(|p| (p, "video/mp4".to_string()))
            .map_err(|e| (415, e));
    }
    // asked for on every seek, so the answer is remembered
    let native = {
        let known = KNOWN.get_or_init(Default::default);
        let key = (abs.clone(), ver);
        let hit = known.lock().get(&key).copied();
        hit.unwrap_or_else(|| {
            let Ok(p) = crate::core::media::ffmpeg::probe(src) else {
                return crate::core::media::ffmpeg::natively_playable(&ext, &Default::default());
            };
            let n = crate::core::media::ffmpeg::natively_playable(&ext, &p);
            let mut g = known.lock();
            if g.len() >= 4096 {
                g.clear();
            }
            g.insert(key, n);
            n
        })
    };
    if native {
        return Ok((src.to_path_buf(), mime_for_ext(&ext).to_string()));
    }
    let Some(prev) = st.previews_dir.read().clone() else { return Err((404, String::new())) };
    crate::core::media::ffmpeg::playable_copy(src, &prev.join("video"), &key_base, false)
        .map(|p| (p, "video/mp4".to_string()))
        .map_err(|e| (415, e))
}

/// Names an item's version among the previews held in memory; the library's file tells one library's items from another's.
pub(super) fn preview_key(st: &AppState, uid: &str, ver: i64) -> String {
    format!("{}|{uid}_{ver}", st.db_path.read().as_deref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
}

pub(super) fn asset_info(st: &AppState, id: i64) -> Option<(String, String, AssetKind, String, i64, String)> {
    st.read(|db| Ok(db.asset(id)?.map(|a| (a.abs_path, a.ext, a.kind, a.uid, a.thumb_ver, a.source_url)))).ok().flatten()
}

/// Tauri's default WebView2 switches, sound that may start without a click (hovering a song), and
/// optionally no GPU. Every window of a process must use the same ones.
pub(super) fn browser_args() -> String {
    let mut args = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required".to_string();
    if !load_config().gpu {
        args.push_str(" --disable-gpu");
    }
    args
}

/// Formats the web view can't draw are decoded once at up to this size.
const FULL_PREVIEW: u32 = 8192;

pub(super) fn serve(app: &tauri::AppHandle, path: &str, range: Option<&str>) -> tauri::http::Response<Vec<u8>> {
    let st = app.state::<AppState>();
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match parts.as_slice() {
        // /t/<uid>/<ver> — thumbnail
        ["t", uid, ver] => {
            let Some(dir) = st.thumbs_dir.read().clone() else { return http_response(404, "text/plain", vec![]) };
            let ver_num = ver.parse().unwrap_or(0);
            let p = crate::core::thumbs::thumb_path(&dir, uid, ver_num);
            match std::fs::read(&p) {
                Ok(b) => {
                    let mime = if b.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" };
                    http_response(200, mime, b)
                }
                Err(e) => {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        let _ = st.with_lib(|lib| {
                            lib.remake_missing_thumb(uid.to_string(), ver_num);
                            Ok(())
                        });
                    }
                    http_response(404, "text/plain", vec![])
                }
            }
        }
        // /p/<id>/<size> — scaled preview (progressive loading of large images)
        ["p", id, size] => {
            let Some((abs, ext, kind, uid, ver, _)) = asset_info(&st, id.parse().unwrap_or(0)) else { return http_response(404, "text/plain", vec![]) };
            let size: u32 = size.parse().unwrap_or(2048).clamp(256, 8192);
            let handlers = st.handlers.read().clone();
            let tmp = st.tmp_dir.read().clone().unwrap_or_else(std::env::temp_dir);
            match crate::core::thumbs::previews::preview(&preview_key(&st, &uid, ver), Path::new(&abs), &ext, kind, size, &handlers, &tmp) {
                Ok(b) => {
                    let b = b.to_vec();
                    let mime = if b.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" };
                    http_response(200, mime, b)
                }
                Err(e) => {
                    // formats without a direct preview (custom covers, archives without readable images, offline items) fall back to their saved thumbnail
                    if let Some(dir) = st.thumbs_dir.read().clone() {
                        if let Ok(b) = std::fs::read(crate::core::thumbs::thumb_path(&dir, &uid, ver)) {
                            let mime = if b.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" };
                            return http_response(200, mime, b);
                        }
                    }
                    http_response(415, "text/plain", e.into_bytes())
                }
            }
        }
        // /w/<id> — loudness peaks of a sound, for waveforms
        ["w", id] => {
            let Some((abs, _, _, uid, ver, _)) = asset_info(&st, id.parse().unwrap_or(0)) else { return http_response(404, "text/plain", vec![]) };
            let Some(prev) = st.previews_dir.read().clone() else { return http_response(404, "text/plain", vec![]) };
            match crate::core::media::ffmpeg::waveform(Path::new(&abs), &prev.join("wave"), &format!("{}_{ver}", crate::core::thumbs::cache_key(&uid))) {
                Ok(b) => http_response(200, "application/octet-stream", b),
                Err(e) => http_response(415, "text/plain", e.into_bytes()),
            }
        }
        // /f/<id> — the original, or a full-size decoded copy for formats the web view can't show
        ["f", id] => {
            let Some((abs, ext, kind, uid, ver, _)) = asset_info(&st, id.parse().unwrap_or(0)) else { return http_response(404, "text/plain", vec![]) };
            let native = matches!(ext.as_str(), "jpg" | "jpeg" | "jfif" | "jpe" | "png" | "apng" | "gif" | "webp" | "avif" | "svg" | "bmp" | "ico")
                || matches!(ext.as_str(), "mp4" | "webm" | "m4v" | "mp3" | "wav" | "ogg" | "oga" | "m4a" | "flac" | "aac" | "opus" | "pdf")
                // books and comics read in ranges by the built-in reader
                || matches!(ext.as_str(), "epub" | "fb2" | "fbz" | "mobi" | "azw3" | "azw" | "prc" | "cbz" | "cb7" | "zip")
                // the list's font samples load the file itself
                || matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2")
                // the text viewer unpacks a saved page's parts itself, past the text's limit
                || matches!(ext.as_str(), "mhtml" | "mht");
            if native {
                return serve_file(Path::new(&abs), mime_for_ext(&ext), range);
            }
            let handlers = st.handlers.read().clone();
            let tmp = st.tmp_dir.read().clone().unwrap_or_else(std::env::temp_dir);
            match crate::core::thumbs::previews::preview(&preview_key(&st, &uid, ver), Path::new(&abs), &ext, kind, FULL_PREVIEW, &handlers, &tmp) {
                Ok(b) => {
                    let b = b.to_vec();
                    let mime = if b.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" };
                    http_response(200, mime, b)
                }
                Err(e) => http_response(415, "text/plain", e.into_bytes()),
            }
        }
        // /v/<id> — web-playable video/audio (the original when compatible, else a cached converted copy); /v/<id>/compat forces a re-encoded copy after a player error
        ["v", id] => match playable_file(&st, id.parse().unwrap_or(0), false) {
            Ok((path, mime)) => serve_file(&path, &mime, range),
            Err((status, text)) => {
                if status == 415 && !text.is_empty() {
                    crate::core::system::logging::warn(&format!("playable copy for item {id} failed: {text}"));
                }
                http_response(status, "text/plain", text.into_bytes())
            }
        },
        ["v", id, "compat"] => match playable_file(&st, id.parse().unwrap_or(0), true) {
            Ok((path, mime)) => serve_file(&path, &mime, range),
            Err((status, text)) => {
                if status == 415 && !text.is_empty() {
                    crate::core::system::logging::warn(&format!("compat copy for item {id} failed: {text}"));
                }
                http_response(status, "text/plain", text.into_bytes())
            }
        },
        // /x/<id>[/<bytes>|/thumb] — text content (txt, md, json, code), capped at 4 MB; the grid asks
        // for what a thumbnail reads
        ["x", id] | ["x", id, _] => {
            let Some((abs, _, _, _, _, _)) = asset_info(&st, id.parse().unwrap_or(0)) else { return http_response(404, "text/plain", vec![]) };
            let cap: u64 = match parts.get(2).copied() {
                Some("thumb") => crate::core::consts::TEXT_THUMB_BYTES,
                other => other.and_then(|n| n.parse().ok()).unwrap_or(4 << 20).min(4 << 20),
            };
            use std::io::Read;
            let mut buf = Vec::new();
            if let Ok(f) = std::fs::File::open(&abs) {
                let _ = f.take(cap).read_to_end(&mut buf);
            }
            // never cut a UTF-8 character in half
            while !buf.is_empty() && std::str::from_utf8(&buf).is_err() && buf.len() as u64 >= cap.saturating_sub(4) {
                buf.pop();
            }
            http_response(200, "text/plain; charset=utf-8", buf)
        }
        // /a/<id>/<size>/<name...> — one entry of a ZIP/CBZ/EPUB/7z/CB7 archive, scaled when size > 0
        ["a", id, size, rest @ ..] if !rest.is_empty() => {
            let joined = rest.join("/");
            let Some(name) = crate::core::plugins::pages::percent_decode(&joined) else { return http_response(404, "text/plain", vec![]) };
            let mut r = crate::desktop::plugin_pages::serve_archive_entry(app, id.parse().unwrap_or(0), &name, size.parse().unwrap_or(0));
            r.headers_mut().insert("Access-Control-Allow-Origin", tauri::http::HeaderValue::from_static(APP_ORIGIN));
            if r.status() == 200 {
                r.headers_mut().insert("Cache-Control", tauri::http::HeaderValue::from_static("private, max-age=31536000, immutable"));
            }
            r
        }
        // /m/<id>/<rel...> — a 3D model and its grouped members or sibling materials, buffers and textures
        ["m", id, rest @ ..] if !rest.is_empty() => serve_model_file(&st, id.parse().unwrap_or(0), &rest.join("/"), range),
        _ => http_response(404, "text/plain", vec![]),
    }
}

/// Serves a 3D model item (`_`) or a grouped member / companion texture, material or buffer beside it without escaping the item's folder.
fn serve_model_file(st: &AppState, item: AssetId, rel: &str, range: Option<&str>) -> tauri::http::Response<Vec<u8>> {
    let Ok(Some(abs)) = st.read(|db| Ok(db.abs_path(item))) else { return http_response(404, "text/plain", vec![]) };
    let (Some(dir), Ok(own)) = (abs.parent(), abs.canonicalize()) else { return http_response(404, "text/plain", vec![]) };
    let file = if rel == "_" {
        own
    } else if let Some(f) = crate::core::plugins::pages::page_file(dir, rel).filter(|f| *f == own) {
        f
    } else {
        let wanted = crate::core::plugins::pages::percent_decode(rel).unwrap_or_default().to_lowercase();
        let wanted = wanted.rsplit('/').next().unwrap_or_default().to_string();
        let member = st
            .read(|db| {
                let parts = db.members_of(item)?;
                if parts.is_empty() {
                    return Ok(None);
                }
                let ids: Vec<_> = parts.iter().map(|p| p.id).collect();
                let paths = db.abs_paths(&ids);
                Ok(ids.into_iter().filter_map(|pid| paths.get(&pid).cloned()).find(|f| f.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == wanted)))
            })
            .ok()
            .flatten();
        let allowed = |rel_path: &str, f: &Path| {
            let decoded = crate::core::plugins::pages::percent_decode(rel_path).unwrap_or_default();
            let segs: Vec<&str> = decoded.split('/').collect();
            if segs.len() > 4 || segs.iter().any(|s| s.starts_with('.')) {
                return false;
            }
            let ext = f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            matches!(ext.as_str(), "mtl" | "bin" | "tga" | "dds" | "ktx" | "ktx2" | "hdr" | "exr")
                || kind_for_ext(&ext) == AssetKind::Image
                || crate::core::formats::model3d::FAMILY.exts.contains(&ext.as_str())
        };
        let beside = |r: &str| crate::core::plugins::pages::page_file(dir, r).filter(|f| allowed(r, f));
        let flat = rel.rsplit('/').next().unwrap_or(rel);
        let Some(f) = member.filter(|f| f.is_file()).or_else(|| beside(rel)).or_else(|| (flat != rel).then(|| beside(flat)).flatten()) else {
            return http_response(404, "text/plain", vec![]);
        };
        f
    };
    serve_file(&file, crate::core::plugins::pages::page_mime(&file), range)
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
    let found = playable_file(&st, id, compat);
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
        Some((start, end)) => (206, start, end - start + 1),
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
