//! Plugins' pages on another device, whose frames have no origin of their own there: their files and calls, and the events they follow.
//! The device's window hands a page's calls over, as this computer's does, and does itself what only a window can: such a call is answered with what it asks of the window and comes again with the window's answer, so nothing waits here meanwhile.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;

use crate::core::api::{self, ApiError, ApiResult};
use crate::core::plugins::manifest::Plugin;
use crate::core::plugins::pages::{page_csp, page_file, page_mime};
use crate::core::remote::service::{file, found, Service, Shares, Using, OPERATIONS, PING, SEND};
use crate::core::session::pages::{self, Arriving, Ended, Following, PageHost, PageWindow, FILE_POLICY};
use crate::core::session::routes::is_active;
use crate::core::system::phone;

/// What a page may call there besides `OPERATIONS`: what its plugin keeps, the bytes of items, the sites it may read, and the window that shows it.
const PAGE_OPERATIONS: &[&str] = &[
    "app.info", "app.operations", "library.info", "library.grouping", "field.failures", "job.list", "net.request",
    "item.thumbnail", "item.file", "item.previewUrl", "item.fileUrl", "item.writeUrl",
    "archive.entry", "archive.entryUrl", "archive.create",
    "plugin.state.get", "plugin.state.set", "plugin.itemState.get", "plugin.itemState.getMany", "plugin.itemState.set", "plugin.cache.list", "plugin.cache.get", "plugin.cache.set", "plugin.cache.clear", "plugin.data.list", "plugin.data.get", "plugin.data.set", "plugin.data.fileUrl", "plugin.data.writeUrl", "plugin.data.clear", "plugin.settings.get", "plugin.settings.set", "plugin.log",
    "selection.get", "selection.set", "selection.menu", "view.get", "view.cards", "view.show", "view.setSearch", "view.setSample", "view.setDisplay", "view.setFilters", "view.showWith", "view.showItems",
    "viewer.open", "viewer.close", "viewer.current", "item.open", "app.openUrl",
    "ui.notify", "ui.confirm", "ui.prompt", "ui.pickTags", "ui.pickFolders", "ui.pickField", "ui.pickColor", "ui.menu",
];

/// Those that wait for a site or for files being read or written.
const PAGE_SLOW: &[&str] = &["net.request", "item.file", "archive.entry", "archive.create", "plugin.cache.get", "plugin.cache.set", "plugin.cache.clear", "plugin.data.get", "plugin.data.set", "plugin.data.clear"];

/// Where the device reaches the plugins' pages of this library, without the plugin and a slash at the end; the router says so with every file asked for.
pub(super) const BASE: HeaderName = HeaderName::from_static("x-curio-pages");
/// Marks an answer that is a file rather than what the call says.
const FILE: HeaderName = HeaderName::from_static("x-curio-file");

/// The largest file a page may send to an address made for one.
const MAX_WRITE: usize = 512 << 20;
/// How often a page's connection looks whether it is still there.
const FOLLOW_CHECK: Duration = Duration::from_millis(500);

fn page_plugin(host: &dyn Shares, id: &str) -> Result<Plugin, ApiError> {
    let p = pages::plugin(host.session(), id).map_err(|e| ApiError::new("not_allowed", e))?;
    if pages::elsewhere(&p) {
        return Ok(p);
    }
    Err(ApiError::new("not_allowed", format!("{}'s pages show only on the computer with the library", p.manifest.name)))
}

/// The device's window as far as it answered yet.
#[derive(Default)]
struct Elsewhere {
    answers: Vec<Value>,
    given: AtomicUsize,
    selection: Option<Vec<i64>>,
    /// What it has to do before the call can go on.
    asked: Mutex<Option<Value>>,
}

impl PageWindow for Elsewhere {
    fn window(&self, op: &str, args: Value, _: bool) -> Option<ApiResult> {
        if let Some(a) = self.answers.get(self.given.fetch_add(1, Ordering::Relaxed)) {
            return Some(match serde_json::from_value::<ApiError>(a["error"].clone()) {
                Ok(e) => Err(e),
                Err(_) => Ok(a["ok"].clone()),
            });
        }
        *self.asked.lock() = Some(json!({"op": op, "args": args}));
        Some(Err(ApiError::new("busy", "The window hasn't answered yet")))
    }

    fn selection(&self) -> Option<Vec<i64>> {
        Some(self.selection.clone().unwrap_or_default())
    }

    fn elsewhere(&self) -> bool {
        !phone::is_phone()
    }

    fn open_address(&self, url: &str) -> Result<(), String> {
        self.window("app.openUrl", json!({"url": url}), false).unwrap_or(Ok(Value::Null)).map(|_| ()).map_err(|e| e.message)
    }
}

#[derive(Deserialize)]
pub(super) struct Asked {
    op: String,
    #[serde(default)]
    args: Value,
    /// Where the page's own files are served, for the addresses it is given.
    base: String,
    /// What the window answered to what this call asked of it before, in that order.
    #[serde(default)]
    answers: Vec<Value>,
    /// The items selected in the window.
    #[serde(default)]
    selection: Option<Vec<i64>>,
}

enum Answer {
    /// What the window has to do first.
    Ask(Value),
    Done(Value),
}

/// A page's call: `{ok}`, `{error}`, `{ask: {op, args}}` for the window, or a file.
pub(super) async fn call(State(s): State<Service>, Path((_, id)): Path<(String, String)>, Json(asked): Json<Asked>) -> Response {
    // the app's own window on a phone's library asks here too, and does for its plugins what a computer's does
    let own = api::find(&asked.op).filter(|_| phone::is_phone()).map(|o| o.name);
    let Some(op) = own.or_else(|| OPERATIONS.iter().chain(PAGE_OPERATIONS).copied().find(|o| *o == asked.op)) else {
        return Json(ApiError::new("not_allowed", format!("{} works only on the computer with the library", asked.op)).json()).into_response();
    };
    if op == "item.open" && asked.args["how"] == "app" {
        return Json(ApiError::new("not_allowed", "Files open in other apps only on the computer with the library").json()).into_response();
    }
    let slots = if PAGE_SLOW.contains(&op) || op.starts_with("download.") { &s.slow } else { s.slots(op) };
    let answer = s.work(slots, move |host| {
        let p = page_plugin(host, &id)?;
        let window = Elsewhere { answers: asked.answers, selection: asked.selection, ..Default::default() };
        let r = PageHost { session: host.session(), host, window: &window, plugin: &p, base: asked.base, bound: None }.call(op, asked.args);
        let ask = window.asked.lock().take();
        ask.map_or(r.map(Answer::Done), |ask| Ok(Answer::Ask(ask)))
    });
    match answer.await {
        Some(Ok(Answer::Ask(ask))) => Json(json!({"ask": ask})).into_response(),
        // only an operation that answers with a file can: another's answer may hold what the plugin stored, `$file` included
        Some(Ok(Answer::Done(v))) => match api::as_file(&v).filter(|_| api::find(op).is_some_and(|o| o.bytes)) {
            Some((path, mime)) => {
                let mut res = file(&path, &mime, false, &HeaderMap::new(), Using::new(&s.host)).await;
                res.headers_mut().insert(FILE, HeaderValue::from_static("1"));
                res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                res
            }
            None => Json(json!({"ok": v})).into_response(),
        },
        Some(Err(e)) => Json(e.json()).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Any page may read these: the frame that asks has no origin to name, and the address is known only to it.
fn open_to_frames(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static("*"));
    h.insert(HeaderName::from_static("cross-origin-resource-policy"), HeaderValue::from_static("cross-origin"));
    res
}

/// `<plugin>/<file>`: one of a plugin's files, `~item/<token>/…` for an item's, `~write/<token>` for a file sent back.
pub(super) async fn page(State(s): State<Service>, req: Request) -> Response {
    let path = req.uri().path().splitn(5, '/').nth(4).unwrap_or("").to_string();
    let (id, rest) = path.split_once('/').map(|(id, rest)| (id.to_string(), rest.to_string())).unwrap_or_default();
    let base = req.headers().get(BASE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    open_to_frames(if req.method() == Method::OPTIONS {
        // the browser asks before a frame without an origin may send a file, or ask for part of one in most ways
        (StatusCode::NO_CONTENT, [(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, PUT"), (header::ACCESS_CONTROL_ALLOW_HEADERS, "content-type, range")]).into_response()
    } else if let Some(token) = rest.strip_prefix("~write/") {
        receive(s, id, token.to_string(), base, req).await
    } else if !matches!(*req.method(), Method::GET | Method::HEAD) {
        StatusCode::METHOD_NOT_ALLOWED.into_response()
    } else if let Some(item) = rest.strip_prefix("~item/") {
        item_file(s, id, item.to_string(), req.headers()).await
    } else {
        own_file(s, id, rest, base, req.headers()).await
    })
}

/// The plugin's own file, under the policy its pages have on this computer. `sandbox` keeps one opened by itself from becoming a page of Curio's own address.
async fn own_file(s: Service, id: String, rest: String, base: String, asked: &HeaderMap) -> Response {
    let using = Using::new(&s.host);
    let named = id.clone();
    let place = s.work(&s.calls, move |host| page_plugin(host, &named).ok().and_then(|p| Some((page_file(&p.dir, &rest)?, p)))).await.flatten();
    let Some((path, p)) = place else { return StatusCode::NOT_FOUND.into_response() };
    let mime = page_mime(&path);
    let mut res = file(&path, mime, false, asked, using).await;
    let origin = base.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
    let network = p.has("network").then_some(p.manifest.network.as_slice());
    let policy = if is_active(mime) && !mime.contains("html") { FILE_POLICY.to_string() } else { format!("{}; sandbox allow-scripts", page_csp(&format!("{base}/{id}/"), &format!("{origin}/curio/ui/"), network, &origin)) };
    if let Ok(v) = HeaderValue::from_str(&policy) {
        res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, v);
    }
    res
}

async fn item_file(s: Service, id: String, item: String, asked: &HeaderMap) -> Response {
    let using = Using::new(&s.host);
    let got = s.work(&s.viewer, move |host| {
        page_plugin(host, &id).ok()?;
        Some(pages::find_item(host.session(), &id, &item))
    });
    let Some(Some(got)) = got.await else { return StatusCode::NOT_FOUND.into_response() };
    let mut res = found(got, asked, using).await;
    res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(FILE_POLICY));
    res
}

async fn receive(s: Service, id: String, token: String, base: String, req: Request) -> Response {
    let refused = |e: ApiError| (StatusCode::from_u16(e.status()).unwrap_or(StatusCode::UNPROCESSABLE_ENTITY), Json(e.json())).into_response();
    if req.method() != Method::PUT {
        return refused(ApiError::new("bad_request", "Send the file with PUT"));
    }
    let base = format!("{base}/{id}");
    let (named, at) = (id.clone(), base.clone());
    let taken = s.work(&s.calls, move |host| {
        let p = page_plugin(host, &named)?;
        let page = PageHost { session: host.session(), host, window: &Elsewhere::default(), plugin: &p, base: at, bound: None };
        Arriving::at(&page, &token)
    });
    let arriving = match taken.await {
        Some(Ok(a)) => a,
        Some(Err(e)) => {
            // a browser that is cut off while it still sends never learns why
            let mut rest = req.into_body().into_data_stream();
            while let Some(Ok(_)) = rest.next().await {}
            return refused(e);
        }
        None => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    if let Err(e) = keep(req.into_body(), &arriving.file).await {
        return refused(e);
    }
    let done = s.work(&s.slow, move |host| {
        let p = page_plugin(host, &id)?;
        let page = PageHost { session: host.session(), host, window: &Elsewhere::default(), plugin: &p, base, bound: None };
        arriving.put(&page)
    });
    match done.await {
        Some(Ok(v)) => Json(json!({"ok": v})).into_response(),
        Some(Err(e)) => refused(e),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Writes what comes to `file`, so that none of it is held in memory. All of it is read even when it can't be kept: a browser that is cut off while it still sends never learns why.
async fn keep(body: Body, file: &std::path::Path) -> Result<(), ApiError> {
    let failed = |e: std::io::Error| ApiError::from(e.to_string());
    let mut out = tokio::fs::File::create(file).await.map_err(failed);
    let (mut parts, mut came) = (body.into_data_stream(), 0);
    while let Some(part) = parts.next().await {
        let part = part.map_err(|_| ApiError::new("bad_request", "The file didn't arrive whole"))?;
        came += part.len();
        if came > MAX_WRITE {
            out = Err(ApiError::new("too_large", format!("A file from a plugin is at most {} MB here", MAX_WRITE >> 20)));
        }
        if let Ok(f) = &mut out {
            if let Err(e) = f.write_all(&part).await {
                out = Err(failed(e));
            }
        }
    }
    out?.flush().await.map_err(failed)
}

/// What the window on the device tells its pages itself, of itself; the same events here are about this computer's windows.
fn of_a_window(event: &str) -> bool {
    ["selection.", "view.", "viewer.", "app.", "library."].iter().any(|n| event.starts_with(n))
}

/// The events a page follows, as `?filter=` says: `{ready: true, from}` or `{error}` first, then each event. A page whose connection ended goes on from the last event it had, or from `from`, as the filter's `after`.
pub(super) async fn events(State(s): State<Service>, Path((_, id)): Path<(String, String)>, req: Request) -> Response {
    let filter = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "filter").and_then(|(_, v)| serde_json::from_str(&v).ok()).unwrap_or(Value::Null);
    let (mut parts, _) = req.into_parts();
    match <WebSocketUpgrade as axum::extract::FromRequestParts<Service>>::from_request_parts(&mut parts, &s).await {
        Ok(ws) => ws.on_upgrade(move |socket| tell(socket, s, id, filter)),
        Err(e) => e.into_response(),
    }
}

async fn tell(mut socket: WebSocket, s: Service, id: String, filter: Value) {
    let using = Using::new(&s.host);
    let started = s.work(&s.calls, move |host| page_plugin(host, &id).and_then(|p| Following::start(host, &p, filter))).await;
    let mut following = match started {
        Some(Ok(f)) => f,
        Some(Err(e)) => {
            let _ = socket.send(Message::Text(e.json().to_string().into())).await;
            return;
        }
        None => return,
    };
    let ready = Message::Text(json!({"ready": true, "from": following.from}).to_string().into());
    if socket.send(ready.clone()).await.is_err() {
        return;
    }
    let gone = Arc::new(AtomicBool::new(false));
    let (tx, mut heard) = tokio::sync::mpsc::channel::<String>(64);
    let (host, stop) = (s.host.clone(), gone.clone());
    // an event comes on a channel that threads wait on
    let listening = std::thread::Builder::new().name("page-events".into()).spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match following.next(host.session(), &*host, FOLLOW_CHECK) {
                Ok(Some(e)) if !of_a_window(e["name"].as_str().unwrap_or("")) => {
                    if tx.blocking_send(e.to_string()).is_err() {
                        break;
                    }
                }
                Ok(_) => {}
                Err(Ended) => break,
            }
        }
    });
    if listening.is_err() {
        return;
    }
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + PING, PING);
    let mut answered = true;
    loop {
        let out = tokio::select! {
            event = heard.recv() => match event {
                Some(text) => Message::Text(text.into()),
                None => break,
            },
            got = socket.recv() => match got {
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {
                    answered = true;
                    continue;
                }
            },
            _ = ping.tick() => {
                if !std::mem::take(&mut answered) || socket.feed(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
                // as `service::tell` does, in words that a page opened before Curio was updated takes for what it knows
                ready.clone()
            }
        };
        if !matches!(tokio::time::timeout(SEND, socket.send(out)).await, Ok(Ok(()))) {
            break;
        }
    }
    gone.store(true, Ordering::Relaxed);
    drop(using);
}
