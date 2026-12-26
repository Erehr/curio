//! Plugin pages: their `plugin://` addresses, what they may call and the files they read and write.

use crate::desktop::app_windows::raise;
use crate::desktop::PluginWin;
use crate::desktop::api_host::AppHost;
use crate::desktop::R;
use crate::desktop::AppState;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, Manager};
use crate::core::api;
use crate::core::model::*;
use crate::core::plugins;
use crate::desktop::protocol::APP_ORIGIN;
use crate::core::session::media::MediaError;
use crate::core::session::pages::{self, Ended, Following, PageHost, PageWindow, FILE_POLICY, UNUSED_TTL};
use crate::core::session::routes::Found;
use crate::desktop::protocol::serve_file_for;
use crate::core::library::control::new_token;
use crate::desktop::api_host::window_call;

/// The origin a plugin's pages are served from, its own so that no two plugins share storage or can script each other's frames: `http://plugin.<label>.localhost` on Windows (WebView2 takes `http://plugin.*` to the `plugin` scheme), `plugin://<label>` elsewhere.
fn plugin_origin(id: &str) -> String {
    let label = plugins::pages::page_label(id);
    if cfg!(windows) {
        format!("http://plugin.{label}.localhost")
    } else {
        format!("plugin://{label}")
    }
}

/// Windows showing a Window plugin's page are labelled like this.
const PLUGIN_WINDOW_PREFIX: &str = "plugin";

/// A file plugin pages may fetch through `plugin_file`; past this they get an error rather than a copy in memory.
const FRAME_FILE_LIMIT: u64 = 512 << 20;

const FRAME_FILES_CAP: usize = 512;
const FRAME_SUBS_CAP: usize = 512;

/// The window showing a page: questions and dialogs open over it, the rest is the main window's.
struct Shell<'a> {
    app: &'a tauri::AppHandle,
    label: &'a str,
}

impl PageWindow for Shell<'_> {
    fn window(&self, op: &str, args: serde_json::Value, ask: bool) -> Option<api::ApiResult> {
        let own = self.label != "main" && (op.starts_with("ui.") || op.starts_with("dialog."));
        window_call(self.app, if own { self.label } else { "main" }, op, args, ask)
    }
}

/// Lets `f` act as a page of `p` shown in the window `label`.
fn as_page<T>(app: &tauri::AppHandle, label: &str, p: &plugins::manifest::Plugin, f: impl FnOnce(&PageHost) -> T) -> T {
    let host = AppHost::new(app.clone());
    let st = app.state::<AppState>();
    let page = PageHost { session: &st, host: &host, window: &Shell { app, label }, plugin: p, base: format!("{}/{}", plugin_origin(&p.manifest.id), p.manifest.id), bound: None };
    f(&page)
}

/// A plugin page's call, handed over by the page showing it (web/src/plugins/bridge.js), which knows which frame asked.
/// Answers `{ok}` or `{error}`, so the page gets the error's code; a file comes back as a key for `plugin_file`.
#[tauri::command]
pub(super) async fn plugin_api(window: tauri::Window, app: tauri::AppHandle, plugin: String, op: String, args: Option<serde_json::Value>) -> R<serde_json::Value> {
    let label = window.label().to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let st = app.state::<AppState>();
        let p = match pages::plugin(&st, &plugin) {
            Ok(p) => p,
            Err(e) => return serde_json::json!({"error": api::ApiError::new("not_allowed", e)}),
        };
        let bytes = api::find(&op).is_some_and(|o| o.bytes);
        match as_page(&app, &label, &p, |h| h.call(&op, args.unwrap_or_default())) {
            // only an operation that answers with a file can: another's answer may hold what the plugin stored, `$file` included
            Ok(v) => match api::as_file(&v).filter(|_| bytes) {
                Some((path, mime)) => {
                    let key = new_token();
                    let mut files = st.frame_files.lock();
                    pages::prune_oldest(&mut files, FRAME_FILES_CAP, |(_, _, at)| *at);
                    files.insert(key.clone(), (path, mime.clone(), std::time::Instant::now()));
                    serde_json::json!({"file": {"key": key, "type": mime}})
                }
                None => serde_json::json!({"ok": v}),
            },
            Err(e) => e.json(),
        }
    })
    .await
    .map_err(|e| e.to_string())
}

/// The bytes of a file a plugin page's call answered with; each key works once.
#[tauri::command]
pub(super) async fn plugin_file(state: tauri::State<'_, AppState>, key: String) -> R<tauri::ipc::Response> {
    let (path, _, at) = state.frame_files.lock().remove(&key).ok_or("That file was already fetched")?;
    if at.elapsed() >= UNUSED_TTL {
        return Err("That file expired".into());
    }
    let bytes = tauri::async_runtime::spawn_blocking(move || -> R<Vec<u8>> {
        let len = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        if len > FRAME_FILE_LIMIT {
            return Err(format!("The file is {} MB; a plugin page can fetch up to {} MB", len >> 20, FRAME_FILE_LIMIT >> 20));
        }
        std::fs::read(&path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Follows events for a plugin page: what its plugin may receive of this window's library, sent to the window showing the page as `plugin-event`.
#[tauri::command]
pub(super) async fn plugin_subscribe(window: tauri::Window, app: tauri::AppHandle, plugin: String, sub: String, filter: serde_json::Value) -> R<serde_json::Value> {
    let label = window.label().to_string();
    let st = app.state::<AppState>();
    let p = match pages::plugin(&st, &plugin) {
        Ok(p) => p,
        Err(e) => return Ok(api::ApiError::new("not_allowed", e).json()),
    };
    let host = AppHost::new(app.clone());
    let mut following = match Following::start(&host, &p, filter) {
        Ok(f) => f,
        Err(e) => return Ok(e.json()),
    };
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut subs = st.frame_subs.lock();
        if !subs.contains_key(&sub) && subs.len() >= FRAME_SUBS_CAP {
            return Ok(api::ApiError::new("too_many_requests", "Too many active event subscriptions").json());
        }
        if let Some((_, prev)) = subs.insert(sub.clone(), (label.clone(), stop.clone())) {
            prev.store(true, Ordering::Relaxed);
        }
    }
    let stop_check = stop.clone();
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) && app.get_window(&label).is_some() {
            match following.next(&app.state::<AppState>(), &host, Duration::from_millis(500)) {
                Ok(Some(event)) => {
                    let _ = app.emit_to(label.as_str(), "plugin-event", serde_json::json!({"sub": sub, "to": label, "event": event}));
                }
                Ok(None) => {}
                Err(Ended) => break,
            }
        }
        let st = app.state::<AppState>();
        let mut subs = st.frame_subs.lock();
        if subs.get(&sub).is_some_and(|(_, cur)| Arc::ptr_eq(cur, &stop_check)) {
            subs.remove(&sub);
        }
    });
    Ok(serde_json::json!({"ok": {}}))
}

/// Ends one subscription, or every subscription of the asking window when its page starts again.
#[tauri::command]
pub(super) fn plugin_unsubscribe(window: tauri::Window, state: tauri::State<AppState>, sub: Option<String>) {
    let mut subs = state.frame_subs.lock();
    subs.retain(|id, (label, stop)| {
        let ends = label == window.label() && sub.as_ref().is_none_or(|s| s == id);
        if ends {
            stop.store(true, Ordering::Relaxed);
        }
        !ends
    });
}

/// Opens a Window plugin's page in a Curio window of its own, for `items` (their ids) when given; `run` is the rest of what its page hears in `plugin.run`, such as the action or the addresses it was opened for.
/// A plugin window that isn't `multiple` and is open already comes forward and hears `plugin.run` again.
#[tauri::command]
pub(super) async fn plugin_window(app: tauri::AppHandle, state: tauri::State<'_, AppState>, plugin: String, window: String, items: Option<Vec<String>>, run: Option<serde_json::Value>) -> R<()> {
    let p = pages::plugin(&state, &plugin)?;
    let w = p.manifest.windows.iter().find(|w| w.id == window).ok_or_else(|| format!("{} has no window {window}", p.manifest.name))?;
    if !plugins::pages::page_id_ok(&w.id) {
        return Err(format!("{}'s window id {} can't be part of an address", p.manifest.name, w.id));
    }
    let mut run = match run {
        Some(serde_json::Value::Object(o)) => serde_json::Value::Object(o),
        _ => serde_json::json!({}),
    };
    run["window"] = serde_json::json!(w.id);
    if let Some(items) = items.filter(|i| !i.is_empty()) {
        run["items"] = serde_json::json!(items);
    }
    if !w.multiple {
        let open: Vec<String> = state.plugin_windows.lock().iter().filter(|(_, x)| x.plugin == plugin && x.window == window).map(|(l, _)| l.clone()).collect();
        for label in open {
            match app.get_window(&label) {
                Some(existing) => {
                    raise(&existing);
                    if let Some(x) = state.plugin_windows.lock().get_mut(&label) {
                        x.run = run.clone();
                    }
                    let _ = app.emit_to(label.as_str(), "plugin-rerun", serde_json::json!({ "to": label, "run": run }));
                    return Ok(());
                }
                None => {
                    state.plugin_windows.lock().remove(&label);
                }
            }
        }
    }
    let label = format!("{PLUGIN_WINDOW_PREFIX}{}", fastrand::u32(..));
    state.plugin_windows.lock().insert(label.clone(), PluginWin { plugin: plugin.clone(), window: w.id.clone(), page: w.page.clone(), title: w.title.clone(), library_id: state.library_id(), run });
    let url = format!("index.html?plugin={}&page={}", p.manifest.id, w.id);
    crate::desktop::app_windows::open_secondary_window(&app, label, format!("plugin:{}:{}", p.manifest.id, w.id), url, &w.title, w.width.unwrap_or(900).clamp(320, 4000) as f64, w.height.unwrap_or(640).clamp(240, 3000) as f64)
}

/// What a Window plugin's window shows: the plugin, its page and title, and what it was opened for.
#[tauri::command]
pub(super) fn plugin_window_info(window: tauri::Window, state: tauri::State<AppState>) -> Option<serde_json::Value> {
    let w = state.plugin_windows.lock().get(window.label()).cloned()?;
    if w.library_id != state.library_id() {
        return None;
    }
    Some(serde_json::json!({ "plugin": w.plugin, "window": w.window, "page": w.page, "title": w.title, "run": w.run }))
}

/// The theme the main window applied; a change after the first is told as `app.themeChanged`.
#[tauri::command]
pub(super) fn theme_shown(window: tauri::Window, state: tauri::State<AppState>, theme: serde_json::Value) {
    if window.label() != "main" {
        return;
    }
    let before = state.theme.lock().replace(theme.clone());
    if before.is_some_and(|b| b != theme) {
        let mut data = theme;
        data["window"] = serde_json::json!(state.me.lock().window.clone());
        state.hub.publish("app.themeChanged", None, data);
    }
}

fn page_response(status: u16, mime: &str, body: Vec<u8>, csp: Option<String>) -> tauri::http::Response<Vec<u8>> {
    let mut b = tauri::http::Response::builder()
        .status(status)
        .header("Content-Type", mime)
        // connect-src keeps other plugins' pages from fetching these
        .header("Access-Control-Allow-Origin", "*")
        .header("Cache-Control", "no-cache")
        .header("X-Content-Type-Options", "nosniff");
    if let Some(c) = csp {
        b = b.header("Content-Security-Policy", c);
    }
    b.body(body).unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

/// `<origin>/<id>/~item/<token>/<file>`: an item's file, or one beside it, for the plugin the token was made for.
fn serve_item_file(app: &tauri::AppHandle, id: &str, rest: &str, range: Option<&str>) -> tauri::http::Response<Vec<u8>> {
    match pages::find_item(&app.state::<AppState>(), id, rest) {
        Ok(Found::File { path, mime, .. }) => {
            let mut r = serve_file_for(&path, &mime, range, "*");
            if let Ok(v) = tauri::http::HeaderValue::from_str(FILE_POLICY) {
                r.headers_mut().insert("Content-Security-Policy", v);
            }
            r
        }
        Ok(Found::Bytes { body, mime, .. }) => {
            let mut r = page_response(200, mime, body, Some(FILE_POLICY.into()));
            r.headers_mut().insert("Cache-Control", tauri::http::HeaderValue::from_static("private, max-age=31536000, immutable"));
            r
        }
        Err(MediaError::NotFound) => page_response(404, "text/plain", b"not found".to_vec(), None),
        Err(MediaError::Unreadable(why)) => page_response(415, "text/plain", why.into_bytes(), None),
    }
}

/// `<origin>/<id>/~write/<token>`: a file a page sends with PUT, put where the address made for it said; the answer is the call's.
fn receive_page_write(app: &tauri::AppHandle, id: &str, token: &str, label: &str, method: &str, body: Vec<u8>) -> tauri::http::Response<Vec<u8>> {
    let json = |status: u16, v: serde_json::Value| {
        let mut r = page_response(status, "application/json", v.to_string().into_bytes(), None);
        r.headers_mut().insert("Access-Control-Allow-Methods", tauri::http::HeaderValue::from_static("PUT"));
        r.headers_mut().insert("Access-Control-Allow-Headers", tauri::http::HeaderValue::from_static("content-type"));
        r
    };
    // a page's PUT is cross-origin, as its frame's origin is opaque, so the web view asks first
    if method == "OPTIONS" {
        let mut r = json(204, serde_json::json!({}));
        r.body_mut().clear();
        return r;
    }
    let fail = |e: api::ApiError| json(e.status(), e.json());
    if method != "PUT" {
        return fail(api::ApiError::new("bad_request", "Send the file with PUT"));
    }
    let r = match pages::plugin(&app.state::<AppState>(), id) {
        Ok(p) => as_page(app, label, &p, |h| {
            let arriving = pages::Arriving::at(h, token)?;
            std::fs::write(&arriving.file, &body).map_err(|e| api::ApiError::new("failed", e.to_string()))?;
            arriving.put(h)
        }),
        Err(e) => Err(api::ApiError::new("not_allowed", e)),
    };
    match r {
        Ok(v) => json(200, serde_json::json!({"ok": v})),
        Err(e) => fail(e),
    }
}

/// `<origin>/curio/ui/<file>`: the client, opt-in stylesheet and scrollbars, under every plugin's origin; `<origin>/<id>/<file>`: a plugin's own files, its pages under its policy, only under its own origin (`plugin_origin`).
pub(super) fn serve_plugin(app: &tauri::AppHandle, host: &str, path: &str, range: Option<&str>, label: &str, method: &str, body: Vec<u8>) -> tauri::http::Response<Vec<u8>> {
    let missing = || page_response(404, "text/plain", b"not found".to_vec(), None);
    let path = path.trim_start_matches('/');
    if let Some(file) = path.strip_prefix("curio/ui/") {
        if file == "curio.js" {
            return page_response(200, "text/javascript; charset=utf-8", api::CLIENT_JS.as_bytes().to_vec(), None);
        }
        if !file.split('/').all(plugins::pages::page_id_ok) {
            return missing();
        }
        return match app.asset_resolver().get(format!("plugin/{file}")) {
            Some(a) => page_response(200, plugins::pages::page_mime(Path::new(file)), a.bytes().to_vec(), None),
            None => missing(),
        };
    }
    let (id, rest) = path.split_once('/').unwrap_or((path, ""));
    if host.strip_suffix(".localhost").unwrap_or(host) != plugins::pages::page_label(id) {
        return missing();
    }
    let Ok(p) = pages::plugin(&app.state::<AppState>(), id) else { return missing() };
    if let Some(item) = rest.strip_prefix("~item/") {
        return serve_item_file(app, id, item, range);
    }
    if let Some(token) = rest.strip_prefix("~write/") {
        return receive_page_write(app, id, token, label, method, body);
    }
    let Some(file) = plugins::pages::page_file(&p.dir, rest) else { return missing() };
    let Ok(body) = std::fs::read(&file) else { return missing() };
    let mime = plugins::pages::page_mime(&file);
    let network = p.has("network").then_some(p.manifest.network.as_slice());
    let origin = plugin_origin(id);
    let csp = if mime.contains("svg") || mime.contains("xml") {
        Some(FILE_POLICY.to_string())
    } else {
        Some(plugins::pages::page_csp(&format!("{origin}/{id}/"), &format!("{origin}/curio/ui/"), network, APP_ORIGIN))
    };
    page_response(200, mime, body, csp)
}

/// The largest answer a page extractor may give for one file, as JSON.
const MAX_PAGE_ANSWER: usize = 4 << 20;

/// Files waiting for a plugin page that reads them, while a window is open (web/src/plugins/pageJobs.js).
#[tauri::command]
pub(super) async fn page_reads(state: tauri::State<'_, AppState>, limit: usize, skip: Option<Vec<(i64, String)>>) -> R<Vec<serde_json::Value>> {
    let readers: Vec<crate::core::metadata::readers::Reader> = state.with_lib(|l| Ok(l.contributions().readers))?.into_iter().filter(|r| r.page().is_some()).collect();
    let ids: Vec<String> = readers.iter().map(|r| r.id.clone()).collect();
    let skip = skip.unwrap_or_default();
    state.read(|db| {
        let mut out = Vec::new();
        for (id, reader, mode) in db.pending_queue(&ids, limit, &skip)? {
            let (Some(a), Some(r)) = (db.asset(id)?, readers.iter().find(|r| r.id == reader)) else { continue };
            let parts: Vec<serde_json::Value> = if a.parts > 0 { db.members_of(id)?.into_iter().filter(|p| p.status == Availability::Ok).map(|p| serde_json::json!({ "role": p.role, "name": p.name, "uid": p.uid, "size": p.size })).collect() } else { vec![] };
            out.push(serde_json::json!({ "id": id, "uid": a.uid, "reader": reader, "mode": mode as i64, "plugin": r.owner, "page": r.page(), "ext": a.ext, "name": a.name, "size": a.size, "parts": parts }));
        }
        Ok(out)
    })
}

/// What a plugin page read from a file, or why it couldn't.
#[tauri::command]
pub(super) async fn page_read_done(state: tauri::State<'_, AppState>, id: i64, uid: String, reader: String, mode: i64, values: Option<serde_json::Map<String, serde_json::Value>>, error: Option<String>, timed_out: bool) -> R<()> {
    use crate::core::metadata::readers::{Mode, Outcome};
    let outcome = match (values, error) {
        _ if timed_out => Outcome::Failed("The page didn't answer within a minute".into()),
        (_, Some(e)) => Outcome::Failed(e.chars().take(1000).collect()),
        (Some(v), None) if serde_json::to_vec(&v).map_or(0, |b| b.len()) > MAX_PAGE_ANSWER => Outcome::Failed("The page answered more than 4 MB".into()),
        (v, None) => Outcome::Read(v.unwrap_or_default().iter().map(|(k, j)| (k.clone(), crate::core::plugins::run::json_to_raw(j))).collect()),
    };
    state.with_lib(|l| {
        l.page_answered(crate::core::library::metadata::PageAnswer { id, uid, reader, mode: Mode::from_db(mode), outcome });
        Ok(())
    })
}
