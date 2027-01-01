//! What the process holding a library answers other devices, over HTTP on a loopback port of its own. It starts when first asked for (`/service` on the control channel).
//! Every request carries this holder's token, which only processes of the same user can read; who a device is and which libraries it may use is settled before a request comes here.

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::Semaphore;

use crate::core::api::tokens::same;
use crate::core::api::{self, ApiError, Caller, OpKind};
use crate::core::remote::conversions::Conversions;
use crate::core::remote::feed::Feed;
use crate::core::remote::{copies, outbox, pages, snapshot, transfers, uploads};
use crate::core::session::calls::{self, Answer, Front, Runs};
use crate::core::session::media::MediaError;
use crate::core::session::routes::{self, Found, ToConvert};
use crate::core::session::Session;
use crate::core::system::{filesystem, net};

/// A process that can show its library elsewhere.
pub(crate) trait Shares: api::Host {
    fn session(&self) -> &Session;
    fn feed(&self) -> &Feed;
}

/// The API operations another device may use besides the shared commands; each works on the library alone, without this computer's windows, programs or file system.
pub(super) const OPERATIONS: &[&str] = &[
    "item.query", "item.count", "item.values", "item.get", "item.getMany", "item.readFields", "item.exif", "item.pngText", "item.similar",
    "folder.list", "folder.get", "folder.items", "folder.recent",
    "smartFolder.list", "smartFolder.get", "smartFolder.items",
    "tag.list", "tag.get", "tagGroup.list",
    "field.list", "field.get", "field.facets", "field.coverage", "field.usedBy",
    "location.list", "library.stats", "query.validate", "query.facets", "archive.list",
    "item.update", "item.addTags", "item.removeTags", "item.addToFolders", "item.removeFromFolders", "item.moveToFolder",
    "item.rename", "item.trash", "item.restore", "item.purge", "item.rotate", "item.group", "item.setMain", "item.split", "item.detach", "item.allowGrouping",
    "item.refreshThumbnail", "item.refreshPalette", "item.setThumbnail",
    "folder.create", "folder.rename", "folder.move", "folder.update", "folder.setCover", "folder.delete",
    "smartFolder.create", "smartFolder.update", "smartFolder.delete",
    "tag.create", "tag.rename", "tag.setColor", "tag.merge", "tag.delete",
    "tagGroup.create", "tagGroup.update", "tagGroup.move", "tagGroup.delete", "tagGroup.addTags", "tagGroup.removeTags",
    "field.define", "field.rescan",
    "item.add.fromUrls", "item.add.fromBytes", "item.add.bookmark", "item.duplicate", "item.rotateFile",
    "duplicates.find", "duplicates.resolve", "duplicates.ignore", "duplicates.unignore", "archive.compare",
    "job.start", "job.update", "job.finish", "job.get", "job.cancel",
];

/// Those that wait for a download or for files being read or written, kept apart so they never hold up what a window shows.
const SLOW: &[&str] = &["item.add.fromUrls", "item.add.fromBytes", "item.add.bookmark", "item.duplicate", "item.rotateFile", "duplicates.resolve", "archive.compare"];

/// The holder's token, on every request.
pub(super) const TOKEN: &str = "x-curio-token";
/// Set by the router on what another device asks, whatever that sent itself: without it this computer asks its own library (`client::Link::here`).
pub(super) const DEVICE: HeaderName = HeaderName::from_static("x-curio-device");
/// Said every `PING`: a page can't see pings, and would otherwise never learn that the way here is gone.
pub(super) const HERE: &str = r#"{"kind":"here"}"#;

/// The opening of the library a window's ids come from, on what it asks and on what it is answered (`library::Ctx::seen`); a page can't put it in a header of its WebSocket, so there it is `?opened=`.
pub(super) const OPENED: HeaderName = HeaderName::from_static("x-curio-opened");

/// Which picture of a camera file an answer shows.
pub(super) const RAW_SOURCE: HeaderName = HeaderName::from_static("x-curio-raw-source");

/// In the query of a `HEAD` for a video: one whose conversion takes long is answered with `202` rather than when that is done.
pub(super) const SOON: &str = "soon=1";
/// In the query of an original that a browser saves, and of the `HEAD` before it, which is answered once another may begin.
const SAVED: &str = "save=1";
/// How long that `HEAD` waits before it says with `202` to ask again.
const TURN: Duration = Duration::from_secs(20);

/// The largest arguments a call may bring; a picture for a thumbnail comes inside them.
const MAX_CALL: usize = 32 << 20;
/// The smallest answer worth packing.
const PACK_FROM: usize = 2048;
/// Work done at once for other devices, apart from what this computer's own window asks: its reads, its edits, which wait for each other and must not keep anyone from reading, the grid's pictures, and what a viewer waits for.
const CALLS: usize = 6;
const EDITS: usize = 6;
const GRID: usize = 6;
const VIEWER: usize = 4;
/// A browser has six connections to a computer, and its window needs some of them.
const SAVING: usize = 3;
const UPLOADS: usize = 4;
const SLOWS: usize = 6;
/// Devices that keep a copy of the library work through it in the background.
const COPIES: usize = 3;

/// How often a quiet connection is tried, so a device gone without a word is noticed.
pub(super) const PING: Duration = Duration::from_secs(25);
/// How long a device may take to receive an event.
pub(super) const SEND: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub(super) struct Service {
    pub(super) host: Arc<dyn Shares>,
    /// Where it answers.
    pub(super) port: u16,
    pub(super) calls: Arc<Semaphore>,
    pub(super) edits: Arc<Semaphore>,
    pub(super) slow: Arc<Semaphore>,
    grid: Arc<Semaphore>,
    pub(super) viewer: Arc<Semaphore>,
    pub(super) uploads: Arc<Semaphore>,
    conversions: Arc<Conversions>,
    /// Originals on their way to be saved by a browser.
    saving: Arc<Semaphore>,
    pub(super) copies: Arc<Semaphore>,
}

/// What answers for the library `host` holds.
pub(super) fn answers(host: Arc<dyn Shares>, port: u16) -> (Router, Service) {
    let slots = |n| Arc::new(Semaphore::new(n));
    let service = Service { host, port, calls: slots(CALLS), edits: slots(EDITS), slow: slots(SLOWS), grid: slots(GRID), viewer: slots(VIEWER), uploads: slots(UPLOADS), copies: slots(COPIES), conversions: Conversions::new(), saving: slots(SAVING) };
    let app = Router::new()
        .route("/l/{library}/start", get(start_facts))
        .route("/l/{library}/call/{name}", post(call))
        .route("/l/{library}/media/{*path}", get(media))
        .route("/l/{library}/events", any(events))
        .route("/l/{library}/plugin/{id}/call", post(pages::call))
        .route("/l/{library}/plugin/{id}/events", any(pages::events))
        .route("/l/{library}/page/{*path}", any(pages::page))
        .route("/l/{library}/uploads", post(uploads::begin))
        .route("/l/{library}/uploads/{id}", get(uploads::state).patch(uploads::piece).delete(uploads::cancel))
        .route("/l/{library}/transfer/list", post(transfers::list))
        .route("/l/{library}/transfer/found", post(transfers::found))
        .route("/l/{library}/transfer/item/{uid}", post(transfers::item))
        .route("/l/{library}/transfer/file/{uid}/{n}", get(transfers::file))
        .route("/l/{library}/transfer/cover/{uid}", get(transfers::cover))
        .route("/l/{library}/transfer/folders", post(transfers::folders))
        .route("/l/{library}/transfer/has", post(transfers::has))
        .route("/l/{library}/transfer/sent", post(transfers::sent))
        .route("/l/{library}/transfer/over/{to}", post(transfers::over))
        .route("/l/{library}/copy", get(snapshot::newest))
        .route("/l/{library}/copy/{id}/hashes", post(snapshot::hashes))
        .route("/l/{library}/copy/{id}/pages", post(snapshot::pages))
        .route("/l/{library}/copy/size", post(copies::measured))
        .route("/l/{library}/copy/edits", post(outbox::receive))
        .route("/l/{library}/copy/thumbs", post(snapshot::thumbs))
        .route("/l/{library}/copy/artwork", get(snapshot::artwork))
        .route("/l/{library}/copy/artwork/{folder}/{name}", get(snapshot::artwork_file))
        .layer(middleware::from_fn_with_state(service.clone(), admit))
        .layer(DefaultBodyLimit::max(MAX_CALL))
        .with_state(service.clone());
    (app, service)
}

/// Starts answering and gives the port.
pub(crate) fn start(host: Arc<dyn Shares>) -> std::io::Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("remote").enable_all().build()?;
    let (app, keeps) = answers(host, port);
    std::thread::Builder::new().name("remote".into()).spawn(move || {
        runtime.block_on(async move {
            tokio::spawn(snapshot::tidy(keeps));
            let served = match tokio::net::TcpListener::from_std(listener) {
                Ok(l) => axum::serve(l, app).await,
                Err(e) => Err(e),
            };
            if let Err(e) = served {
                crate::core::system::logging::error(&format!("answering other devices ended: {e}"));
            }
        })
    })?;
    Ok(port)
}

/// Keeps a background holder from ending while something is being answered.
pub(super) struct Using(Arc<dyn Shares>);

impl Using {
    pub(super) fn new(host: &Arc<dyn Shares>) -> Using {
        if let Some(a) = host.activity() {
            a.enter();
        }
        Using(host.clone())
    }
}

impl Drop for Using {
    fn drop(&mut self) {
        if let Some(a) = self.0.activity() {
            a.leave();
        }
    }
}

impl Service {
    async fn opened(&self) -> String {
        let host = self.host.clone();
        tokio::task::spawn_blocking(move || host.session().seen()).await.ok().flatten().unwrap_or_default()
    }

    /// Where an operation of the API has its turn.
    pub(super) fn slots(&self, op: &str) -> &Arc<Semaphore> {
        if SLOW.contains(&op) {
            &self.slow
        } else if api::find(op).is_some_and(|o| o.kind == OpKind::Write) {
            &self.edits
        } else {
            &self.calls
        }
    }

    /// Runs `f` where a thread may stand still, once one of `slots` is free. A device that left while waiting costs nothing.
    pub(super) async fn work<T: Send + 'static>(&self, slots: &Arc<Semaphore>, f: impl FnOnce(&dyn Shares) -> T + Send + 'static) -> Option<T> {
        let slot = slots.clone().acquire_owned().await.ok()?;
        let using = Using::new(&self.host);
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            f(&*using.0)
        })
        .await
        .ok()
    }
}

pub(super) fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, axum::Json(json!({"code": code, "message": message}))).into_response()
}

/// Lets a request in that knows the token and means the library open here.
async fn admit(State(s): State<Service>, req: Request, next: Next) -> Response {
    let me = s.host.me();
    if !req.headers().get(TOKEN).and_then(|v| v.to_str().ok()).is_some_and(|t| same(t, &me.token)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let wanted = req.uri().path().split('/').nth(2).unwrap_or("");
    let seen = req.headers().get(OPENED).and_then(|v| v.to_str().ok()).or_else(|| req.uri().query()?.split('&').find_map(|q| q.strip_prefix("opened=")));
    let known = s.host.session().with_lib(|l| Ok(l.ctx.library_id.eq_ignore_ascii_case(wanted).then(|| seen.is_none_or(|s| l.ctx.goes_on(s)))));
    match known {
        Ok(Some(true)) => next.run(req).await,
        Ok(Some(false)) => error(StatusCode::CONFLICT, "reopened", "The library was replaced or Curio was updated, so its ids may mean other items"),
        _ => error(StatusCode::MISDIRECTED_REQUEST, "library_closed", "This library isn't open here any more"),
    }
}

/// What a window needs before its first call, as the shell's `startup` gives it here.
async fn start_facts(State(s): State<Service>) -> Response {
    let path = s.host.library();
    let name = path.as_deref().map(crate::core::library::instance::library_name);
    axum::Json(facts(json!(path), name, s.host.session().library_id(), s.opened().await)).into_response()
}

pub(super) fn facts(current: Value, name: Option<String>, library: Option<String>, opened: String) -> Value {
    crate::core::consts::start_facts(json!({"current": current, "name": name, "libraryId": library, "opened": opened, "version": env!("CURIO_VERSION")}))
}

pub(super) fn gzip(bytes: &[u8], level: flate2::Compression) -> Vec<u8> {
    let mut z = flate2::write::GzEncoder::new(Vec::new(), level);
    z.write_all(bytes).and_then(|_| z.finish()).unwrap_or_else(|_| bytes.to_vec())
}

pub(super) fn takes_gzip(h: &HeaderMap) -> bool {
    // `gzip;q=0` refuses it
    let takes = |one: &str| {
        let mut parts = one.split(';').map(str::trim);
        parts.next().is_some_and(|name| name.eq_ignore_ascii_case("gzip")) && !parts.any(|p| p.strip_prefix("q=").and_then(|q| q.parse::<f32>().ok()) == Some(0.0))
    };
    h.get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok()).is_some_and(|v| v.split(',').any(takes))
}

/// A call's answer, packed when that is worth it: a search of 100,000 items takes 0.8 MB as it is. It says how far the library has come by then, for the ids in it.
pub(super) fn answered(answer: Answer, pack: bool, session: &Session) -> Response {
    let (kind, body) = match answer {
        Answer::Json(v) => ("application/json", v.into_bytes()),
        Answer::Bytes(b) => ("application/octet-stream", b),
    };
    let mut res = if pack && body.len() >= PACK_FROM {
        ([(header::CONTENT_TYPE, kind), (header::CONTENT_ENCODING, "gzip")], gzip(&body, flate2::Compression::fast())).into_response()
    } else {
        ([(header::CONTENT_TYPE, kind)], body).into_response()
    };
    if let Some(v) = session.seen().and_then(|s| HeaderValue::from_str(&s).ok()) {
        res.headers_mut().insert(OPENED, v);
    }
    res
}

/// A shared command, or an operation of the API named with a dot, as the window's `call` sends them. Its failure is answered as the window gets it: a text, or `{ code, message, said }`.
async fn call(State(s): State<Service>, Path((_, name)): Path<(String, String)>, headers: HeaderMap, body: Bytes) -> Response {
    let pack = takes_gzip(&headers);
    let args: Value = match if body.is_empty() { Ok(json!({})) } else { serde_json::from_slice(&body) } {
        Ok(v) => v,
        Err(e) => return error(StatusCode::BAD_REQUEST, "bad_request", &format!("The body isn't JSON: {e}")),
    };
    let not_here = || error(StatusCode::NOT_FOUND, "not_available", &format!("{name} isn't available on another device"));
    let answer: Option<Result<Response, Value>> = if let Some(op) = OPERATIONS.iter().copied().find(|o| *o == name) {
        // a device was let into this library alone
        if args.get("library").is_some() || args.get("window").is_some() {
            return error(StatusCode::BAD_REQUEST, "bad_request", "Another device works on the library it opened");
        }
        s.work(s.slots(op), move |host| api::handle(host, &Caller::device(), op, args).map(|v| answered(Answer::Json(v.to_string()), pack, host.session())).map_err(|e: ApiError| json!(e))).await
    } else if let Some(c) = calls::find(&name) {
        let slots = if c.runs == Runs::Writing { &s.edits } else { &s.calls };
        s.work(slots, move |host| c.run(&Front { session: host.session(), host }, &args).map(|a| answered(a, pack, host.session())).map_err(Value::from)).await
    } else {
        return not_here();
    };
    match answer {
        Some(Ok(answer)) => answer,
        Some(Err(e)) => (StatusCode::UNPROCESSABLE_ENTITY, axum::Json(e)).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// A file of the library, by the address the window's own protocol has for it.
async fn media(State(s): State<Service>, req: Request) -> Response {
    let using = Using::new(&s.host);
    let uri = req.uri().clone();
    let path = uri.path().splitn(5, '/').nth(4).unwrap_or("").to_string();
    let query = uri.query().unwrap_or("").to_string();
    let asks = |what: &str| query.split('&').any(|q| q == what);
    let soon = asks(SOON);
    if asks(SAVED) && req.method() == Method::HEAD {
        let free = tokio::time::timeout(TURN, s.saving.acquire()).await.is_ok();
        return if free { StatusCode::OK } else { StatusCode::ACCEPTED }.into_response();
    }
    let saving = if asks(SAVED) { s.saving.clone().try_acquire_owned().ok() } else { None };
    let ranged = req.headers().contains_key(header::RANGE);
    // the original, asked for to be saved rather than shown
    let keep = path.starts_with("o/");
    let slots = if matches!(path.split('/').next(), Some("t" | "x")) { &s.grid } else { &s.viewer };
    let Some(got) = s.work(slots, move |host| routes::find_ready(host.session(), &path, &query, ranged)).await else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    let got = match got {
        Ok(Ok(found)) => Ok(found),
        // the copy of a library elsewhere, which comes back for it (`keeper`)
        Ok(Err(ToConvert::Part(conversion, from, still))) => {
            s.conversions.follow(&s.host, conversion.clone());
            // it may wait a moment, which pictures shouldn't
            s.work(&s.slow, move |_| Found::part(conversion.part(from, still))).await.ok_or(MediaError::NotFound)
        }
        Ok(Err(ToConvert::Whole(conversion))) if req.method() == Method::HEAD && soon => match s.conversions.soon(&s.host, conversion).await {
            Some(made) => made.map(Found::converted).map_err(MediaError::Unreadable),
            None => return StatusCode::ACCEPTED.into_response(),
        },
        Ok(Err(ToConvert::Whole(conversion))) => s.conversions.made(&s.host, conversion).await.map(Found::converted).map_err(MediaError::Unreadable),
        Err(e) => Err(e),
    };
    let name = match &got {
        Ok(Found::File { path, .. }) if keep => path.file_name().and_then(|n| HeaderValue::from_str(&saved_as(&n.to_string_lossy())).ok()),
        _ => None,
    };
    let mut res = found(got, req.headers(), (using, saving)).await;
    if let Some(name) = name {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, name);
    }
    res
}

/// `Content-Disposition` for a file to be saved under `name`.
pub(super) fn saved_as(name: &str) -> String {
    format!("attachment; filename*=UTF-8''{}", net::url_segment(name))
}

/// What was found, sent as its kind is.
pub(super) async fn found(got: Result<Found, MediaError>, asked: &HeaderMap, using: impl Send + 'static) -> Response {
    let mut res = match got {
        Ok(Found::File { path, mime, versioned }) => file(&path, &mime, versioned, asked, using).await,
        Ok(Found::Bytes { body, mime, raw_source, versioned }) => {
            let etag = format!("\"{}\"", &blake3::hash(&body).to_hex()[..20]);
            let mut res = if unchanged(asked, &etag) { StatusCode::NOT_MODIFIED.into_response() } else { body.into_response() };
            describe(res.headers_mut(), mime, &etag, versioned);
            if let Some(t) = raw_source {
                res.headers_mut().insert(RAW_SOURCE, HeaderValue::from_static(t));
            }
            res
        }
        Err(MediaError::Unreadable(why)) => (StatusCode::UNSUPPORTED_MEDIA_TYPE, why).into_response(),
        Err(MediaError::NotFound) => StatusCode::NOT_FOUND.into_response(),
    };
    if !res.status().is_success() && res.status() != StatusCode::NOT_MODIFIED {
        res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    res
}

fn unchanged(asked: &HeaderMap, etag: &str) -> bool {
    asked.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).is_some_and(|v| v.split(',').any(|t| t.trim().trim_start_matches("W/") == etag))
}

/// The headers every file has. With a version in its address a browser keeps the file and asks no more, as the window does here (`desktop::protocol`); without one it asks each time whether the file changed.
fn describe(h: &mut HeaderMap, mime: &str, etag: &str, versioned: bool) {
    if let Ok(v) = HeaderValue::from_str(mime) {
        h.insert(header::CONTENT_TYPE, v);
    }
    if let Ok(v) = HeaderValue::from_str(etag) {
        h.insert(header::ETAG, v);
    }
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(if versioned { "private, max-age=31536000, immutable" } else { "private, no-cache" }));
    if routes::is_active(mime) {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(routes::FILE_POLICY));
    }
}

/// A file on disk, sent as it is read, whole or from where the player asked; `held` is dropped with the answer.
pub(super) async fn file(path: &std::path::Path, mime: &str, versioned: bool, asked: &HeaderMap, held: impl Send + 'static) -> Response {
    file_as(path, mime, versioned, None, asked, held).await
}

/// The same under the `etag` it has elsewhere, for a file kept from another computer.
pub(super) async fn file_as(path: &std::path::Path, mime: &str, versioned: bool, etag: Option<&str>, asked: &HeaderMap, held: impl Send + 'static) -> Response {
    let Ok(mut f) = tokio::fs::File::open(path).await else { return StatusCode::NOT_FOUND.into_response() };
    let Ok(meta) = f.metadata().await else { return StatusCode::NOT_FOUND.into_response() };
    let len = meta.len();
    let changed = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    // programs that edit a file may keep its date
    let etag = etag.map_or_else(|| format!("\"{len:x}-{changed:x}-{:x}\"", filesystem::change_time(&f)), String::from);
    let text = |h: &HeaderName| asked.get(h).and_then(|v| v.to_str().ok());
    let mut res = if unchanged(asked, &etag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        // a part of a file that changed since the last one would not fit it
        let range = text(&header::RANGE).filter(|_| text(&header::IF_RANGE).is_none_or(|t| t == etag));
        let (status, start, count) = match routes::byte_range(range, len) {
            Ok(Some((start, end, _))) => (StatusCode::PARTIAL_CONTENT, start, end - start + 1),
            Ok(None) => (StatusCode::OK, 0, len),
            Err(()) => return (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{len}"))]).into_response(),
        };
        if start > 0 && f.seek(std::io::SeekFrom::Start(start)).await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        let parts = tokio_util::io::ReaderStream::with_capacity(f.take(count), 128 << 10).map(move |part| {
            let _held = &held;
            part
        });
        let mut res = (status, Body::from_stream(parts)).into_response();
        res.headers_mut().insert(header::CONTENT_LENGTH, count.into());
        if status == StatusCode::PARTIAL_CONTENT {
            if let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{}/{len}", start + count - 1)) {
                res.headers_mut().insert(header::CONTENT_RANGE, v);
            }
        }
        res
    };
    res.headers_mut().insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    describe(res.headers_mut(), mime, &etag, versioned);
    res
}

/// The library's events as they happen. Nothing is sent twice: a window whose connection ended reads what it shows again.
async fn events(State(s): State<Service>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| tell(socket, s))
}

async fn tell(mut socket: WebSocket, s: Service) {
    let _using = Using::new(&s.host);
    let mut feed = s.host.feed().listen();
    // a library that closed since the request was let in has already told its listeners
    if socket.send(Message::Text(json!({"kind": "ready", "opened": s.opened().await}).to_string().into())).await.is_err() {
        return;
    }
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + PING, PING);
    let mut heard = true;
    loop {
        let out = tokio::select! {
            event = feed.recv() => match event {
                Ok(text) => Message::Text(text.as_ref().into()),
                Err(RecvError::Lagged(_) | RecvError::Closed) => break,
            },
            got = socket.recv() => match got {
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {
                    heard = true;
                    continue;
                }
            },
            _ = ping.tick() => {
                if !std::mem::take(&mut heard) || socket.feed(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
                Message::Text(HERE.into())
            }
        };
        if !matches!(tokio::time::timeout(SEND, socket.send(out)).await, Ok(Ok(()))) {
            break;
        }
    }
}
