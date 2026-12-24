//! The address other devices know: it serves the window's own files, signs devices in, and passes what they ask of a library to the process holding it (`service`), opening the library in the background when none does.
//! One process of the person's has it at a time, whichever holds `sharing.lock` in the settings folder. Bodies pass through as they come, and a device removed in Settings loses what it has open.

use std::collections::HashMap;
use std::error::Error as StdError;
use std::fs::File;
use std::future::Future;
use std::io;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime};

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequest, Path, Request, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{BoxError, Json};
use futures_util::StreamExt;
use hyper::body::{Frame, Incoming, SizeHint};
use hyper::upgrade::OnUpgrade;
use hyper_util::client::legacy::{connect::HttpConnector, Client};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use tower_service::Service as _;

use crate::core::api::{self, ApiError};
use crate::core::library::instance;
use crate::core::plugins::pages::page_id_ok;
use crate::core::remote::client::Link;
use crate::core::remote::pages::BASE;
use crate::core::remote::service::{gzip, takes_gzip, DEVICE, TOKEN};
use crate::core::remote::sharing::{self, Device, Refused, Sharing};
use crate::core::remote::tls::{self, Peer, Wire, QUIET};
use crate::core::said::Said;
use crate::core::system::{logging, net};

/// A process that can give other devices the window.
pub(crate) trait Hub: api::Host {
    /// One of the window's files by its path in the bundle, with its type.
    fn web_file(&self, path: &str) -> Option<(Vec<u8>, String)>;
}

/// The version of the routes here and in `service`, raised only when an installed app of the release before could no longer use them.
pub(crate) const CONTRACT: u32 = 1;
pub(super) const PREFIX: &str = "/r/v1";
/// Where plugins' pages are, and what they share: `curio.js` and the styles of `web/src/shared/curio.css`.
const PAGES: &str = "/curio/page/";
/// Where Curio on the device itself passes requests on from (`client::Door`), which is the address a plugin's page has there.
pub(super) const DOOR: HeaderName = HeaderName::from_static("x-curio-door");
/// The largest body passed on: a call's arguments (`service::MAX_CALL`).
const MAX_BODY: usize = 32 << 20;
/// What a device that isn't signed in may send: a code and its name.
const MAX_PAIR: usize = 4 << 10;
const PAIR_WAIT: Duration = Duration::from_secs(10);
/// How often what devices have open is held against the settings.
const CHECK: Duration = Duration::from_secs(1);
/// How often and how far apart a library that is just being opened is asked again.
const OPENING_TRIES: u32 = 40;
const OPENING_WAIT: Duration = Duration::from_millis(250);
/// The longest a browser keeps a cookie.
const COOKIE_DAYS: u32 = 400;
/// What the window needs in a browser, as `tauri.conf.json` says it for the shell.
const WINDOW_POLICY: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline' blob:; img-src 'self' data: blob:; media-src 'self' data: blob:; connect-src 'self' data: blob:; font-src 'self' data: blob:; frame-src 'self' blob: https://www.youtube-nocookie.com; worker-src 'self' blob:; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

/// This process's part in sharing: it answers other devices while that is on and no other process does.
#[derive(Default)]
pub(crate) struct Sharer {
    serving: Mutex<Option<Serving>>,
    /// Why it doesn't answer although it should.
    problem: Mutex<Option<String>>,
}

struct Serving {
    port: u16,
    network: bool,
    proxies: Vec<String>,
    runtime: Option<tokio::runtime::Runtime>,
    _lock: File,
}

impl Drop for Serving {
    fn drop(&mut self) {
        // the port is free again when this returns
        // tokio panics where a thread of one runtime ends another, as a window's command would, so a plain thread does it
        if let Some(r) = self.runtime.take() {
            let _ = std::thread::spawn(move || r.shutdown_timeout(Duration::from_secs(2))).join();
        }
    }
}

impl Sharer {
    /// Starts, moves or stops answering as the settings say. The process that answers may end at any time, so every process that may take over calls this every few seconds.
    pub(crate) fn keep(&self, host: impl FnOnce() -> Arc<dyn Hub>) {
        let mut s = sharing::load();
        // sharing turned on by a Curio that had no certificate yet
        if s.on && s.identity.is_none() && sharing::change(|_| Ok(())).is_ok() {
            s = sharing::load();
        }
        let mut serving = self.serving.lock();
        if serving.as_ref().is_some_and(|r| !s.on || r.port != s.port() || r.network != s.network || r.proxies != s.proxies) {
            serving.take();
        }
        if !s.on {
            *self.problem.lock() = None;
        }
        if !s.on || serving.is_some() {
            return;
        }
        let Some(lock) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(sharing::lock_path()).ok().filter(|f| f.try_lock().is_ok()) else {
            *self.problem.lock() = None;
            return;
        };
        match start(host(), &s) {
            Ok(runtime) => {
                logging::info(&format!("sharing on port {}{}", s.port(), if s.network { ", with the network" } else { "" }));
                *serving = Some(Serving { port: s.port(), network: s.network, proxies: s.proxies.clone(), runtime: Some(runtime), _lock: lock });
                *self.problem.lock() = None;
            }
            Err(e) => {
                let mut last = self.problem.lock();
                if last.as_ref() != Some(&e) {
                    logging::error(&format!("sharing can't use port {}: {e}", s.port()));
                }
                *last = Some(e);
            }
        }
    }

    /// Ends what devices have open and answers no more.
    #[cfg(feature = "server")]
    pub(crate) fn stop(&self) {
        self.serving.lock().take();
    }

    pub(crate) fn serving(&self) -> bool {
        self.serving.lock().is_some()
    }

    pub(crate) fn problem(&self) -> Option<String> {
        self.problem.lock().clone()
    }
}

/// Where a library is answered.
#[derive(Clone)]
struct Service {
    port: u16,
    token: HeaderValue,
}

struct WebFile {
    plain: Bytes,
    /// Smaller, for the kinds worth it.
    packed: Option<Bytes>,
    mime: HeaderValue,
    etag: HeaderValue,
}

struct Shared {
    host: Arc<dyn Hub>,
    client: Client<HttpConnector, Body>,
    /// The settings, and the file's time and length when they were read.
    settings: Mutex<(Option<(SystemTime, u64)>, Arc<Sharing>)>,
    services: Mutex<HashMap<String, Service>>,
    /// What each device has open of each library, ended together.
    open: Mutex<HashMap<(String, String), CancellationToken>>,
    /// When a device's contact was last noted.
    noted: Mutex<HashMap<String, std::time::Instant>>,
    files: Mutex<HashMap<String, Option<Arc<WebFile>>>>,
}

type Router = State<Arc<Shared>>;

fn start(host: Arc<dyn Hub>, s: &Sharing) -> Result<tokio::runtime::Runtime, String> {
    let ip = if s.network { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
    let listener = std::net::TcpListener::bind((ip, s.port())).and_then(|l| l.set_nonblocking(true).map(|_| l)).map_err(|e| e.to_string())?;
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("sharing").enable_all().build().map_err(|e| e.to_string())?;
    let shared = Arc::new(Shared {
        host,
        client: Client::builder(TokioExecutor::new()).build_http(),
        settings: Mutex::new((None, Arc::new(s.clone()))),
        services: Default::default(),
        open: Default::default(),
        noted: Default::default(),
        files: Default::default(),
    });
    let app = axum::Router::new()
        .route("/r/v1/hello", get(hello))
        .route("/r/v1/pair", post(pair).layer(DefaultBodyLimit::max(MAX_PAIR)))
        .route("/r/v1/leave", post(leave))
        .route("/r/v1/libraries", get(libraries))
        .route("/r/v1/pages/{library}", get(page_addresses))
        .route("/r/v1/l/{library}/{*rest}", any(library))
        .route("/curio/ui/{*file}", get(page_kit))
        .route("/curio/page/{*path}", any(page))
        .fallback(get(web))
        .layer(middleware::from_fn(admit))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(shared.clone());
    let mut arrivals = {
        let _in = runtime.enter();
        tls::arrivals(tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?, s.identity.as_ref(), s.proxies.iter().filter_map(|p| net::Range::parse(p)).collect())?
    };
    runtime.spawn(async move {
        while let Some((line, peer, place)) = arrivals.recv().await {
            let app = app.clone();
            tokio::spawn(async move {
                answer(line, peer, app).await;
                drop(place);
            });
        }
    });
    runtime.spawn(async move {
        loop {
            tokio::time::sleep(CHECK).await;
            shared.end_removed();
        }
    });
    Ok(runtime)
}

/// Answers what comes over one connection until it ends or becomes a WebSocket, which only a device that is signed in can have.
async fn answer(line: Box<dyn Wire>, peer: Peer, app: axum::Router) {
    let service = hyper::service::service_fn(move |req: axum::http::Request<Incoming>| {
        let mut req = req.map(|body| Body::new(Flowing { body, quiet: None }));
        req.extensions_mut().insert(ConnectInfo(peer));
        app.clone().call(req)
    });
    let _ = hyper::server::conn::http1::Builder::new().timer(TokioTimer::new()).header_read_timeout(QUIET).serve_connection(TokioIo::new(line), service).with_upgrades().await;
}

/// What a request brings: it may take as long as it needs, but not stop for longer than `QUIET`.
struct Flowing {
    body: Incoming,
    quiet: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl hyper::body::Body for Flowing {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        if let Poll::Ready(got) = Pin::new(&mut self.body).poll_frame(cx) {
            self.quiet = None;
            return Poll::Ready(got.map(|f| f.map_err(Into::into)));
        }
        let quiet = self.quiet.get_or_insert_with(|| Box::pin(tokio::time::sleep(QUIET)));
        quiet.as_mut().poll(cx).map(|_| Some(Err(io::Error::from(io::ErrorKind::TimedOut).into())))
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

/// Why a body didn't come whole: its sender stopped, after which the device tries again, or it is too large.
fn cut(e: &axum::Error) -> StatusCode {
    let mut cause: Option<&(dyn StdError + 'static)> = Some(e);
    while let Some(e) = cause {
        if e.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::TimedOut) {
            return StatusCode::REQUEST_TIMEOUT;
        }
        cause = e.source();
    }
    StatusCode::PAYLOAD_TOO_LARGE
}

impl Shared {
    fn sharing(&self) -> Arc<Sharing> {
        let stamp = std::fs::metadata(sharing::path()).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        let mut have = self.settings.lock();
        if have.0 != stamp || stamp.is_none() {
            *have = (stamp, Arc::new(sharing::load()));
        }
        have.1.clone()
    }

    fn end_removed(&self) {
        let s = self.sharing();
        self.open.lock().retain(|(device, library), open| {
            let stays = s.knows(device) && s.shares(library);
            if !stays {
                open.cancel();
            }
            stays
        });
    }

    /// What `device` is told once it may no longer use `library`.
    fn refused(&self, device: &str, library: &str) -> Option<Response> {
        let s = self.sharing();
        if !s.knows(device) {
            return Some(sign_in());
        }
        (!s.shares(library)).then(not_shared)
    }

    /// The end of what `device` has open of `library`.
    fn ending(&self, device: &str, library: &str) -> CancellationToken {
        self.open.lock().entry((device.into(), library.to_lowercase())).or_default().clone()
    }

    fn note(&self, device: &Device) {
        let now = std::time::Instant::now();
        let recent = self.noted.lock().insert(device.id.clone(), now).is_some_and(|t| now.duration_since(t) < Duration::from_secs(60));
        if !recent {
            let device = device.clone();
            tokio::task::spawn_blocking(move || sharing::seen(&device));
        }
    }

    /// Where `library` is answered; `anew` when the place known before didn't.
    async fn service(&self, library: &str, anew: bool) -> Result<Service, ApiError> {
        let key = library.to_lowercase();
        if anew {
            self.services.lock().remove(&key);
        } else if let Some(s) = self.services.lock().get(&key) {
            return Ok(s.clone());
        }
        let (host, id) = (self.host.clone(), key.clone());
        let found = tokio::task::spawn_blocking(move || find_service(&*host as &dyn api::Host, &id)).await.map_err(|e| ApiError::from(e.to_string()))??;
        self.services.lock().insert(key, found.clone());
        Ok(found)
    }

    fn file(&self, path: &str) -> Option<Arc<WebFile>> {
        self.kept(path, || self.host.web_file(path))
    }

    fn kept(&self, path: &str, read: impl FnOnce() -> Option<(Vec<u8>, String)>) -> Option<Arc<WebFile>> {
        if let Some(f) = self.files.lock().get(path) {
            return f.clone();
        }
        let made = read().map(|(bytes, mime)| {
            let packed = ["text/", "javascript", "json", "svg", "wasm"].iter().any(|k| mime.contains(k)).then(|| gzip(&bytes, flate2::Compression::default())).filter(|z| z.len() < bytes.len());
            let etag = HeaderValue::from_str(&format!("\"{}\"", &blake3::hash(&bytes).to_hex()[..20])).unwrap_or(HeaderValue::from_static("\"\""));
            Arc::new(WebFile { packed: packed.map(Bytes::from), mime: HeaderValue::from_str(&mime).unwrap_or(HeaderValue::from_static("application/octet-stream")), etag, plain: bytes.into() })
        });
        // names that don't exist aren't kept: anyone can ask for any number of them
        if made.is_some() {
            self.files.lock().insert(path.into(), made.clone());
        }
        made
    }
}

/// The process holding a shared library, started when there is none, and the port it answers on.
fn find_service(host: &dyn api::Host, id: &str) -> Result<Service, ApiError> {
    service_of(host, &shared_at(host, id)?).map(|(s, _)| s)
}

fn shared_at(host: &dyn api::Host, id: &str) -> Result<PathBuf, ApiError> {
    let known = host.config().libraries.into_iter().find(|l| l.id.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(id)));
    Ok(known.ok_or_else(|| ApiError::new("unknown_library", "This library is no longer in Curio's list"))?.path)
}

/// A library of this computer as another one reaches it, by its id.
pub(super) fn own_library(host: &dyn api::Host, id: &str) -> Result<Arc<Link>, ApiError> {
    own_library_at(host, &shared_at(host, id)?).map(|(link, _)| link)
}

/// The same by its folder, with its id. Waits until it is open there.
pub(crate) fn own_library_at(host: &dyn api::Host, path: &std::path::Path) -> Result<(Arc<Link>, String), ApiError> {
    for _ in 0..OPENING_TRIES {
        let (s, open) = service_of(host, path)?;
        let there = open["path"].as_str().is_some_and(|p| api::same_path(std::path::Path::new(p), path));
        if let Some(id) = open["id"].as_str().filter(|id| there && !id.is_empty()) {
            return Ok((Link::here(s.port, s.token.to_str().unwrap_or_default().to_string()), id.to_string()));
        }
        std::thread::sleep(OPENING_WAIT);
    }
    let name = instance::library_name(path);
    Err(ApiError::said("busy", Said::new("errors.library.stillOpening", json!({"name": name}), format!("{name} is still opening; try again shortly"))))
}

/// Where the process holding a library answers for it, and the library that has open by now.
fn service_of(host: &dyn api::Host, path: &std::path::Path) -> Result<(Service, Value), ApiError> {
    let mut last = ApiError::new("busy", "The library didn't answer");
    for _ in 0..2 {
        let h = api::holder_of(host, path)?;
        match instance::tell(&h, "service", &json!({})) {
            Ok(r) => match (r["port"].as_u64(), HeaderValue::from_str(&h.token)) {
                (Some(port), Ok(token)) => return Ok((Service { port: port as u16, token }, r["open"].clone())),
                _ => return Err(ApiError::new("busy", "The library can't be shared right now")),
            },
            // it was ending as the request came
            Err(e) => {
                last = ApiError::new("busy", e);
                instance::wait_gone(path, h.pid, Duration::from_secs(10));
            }
        }
    }
    Err(last)
}

pub(super) fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({"code": code, "message": message}))).into_response()
}

/// Which other sites' pages may use an answer.
const SHARED_WITH: HeaderName = HeaderName::from_static("cross-origin-resource-policy");

/// Only devices of the home network, a VPN or this computer: nothing here is meant for the internet without a proxy in front of it.
async fn admit(ConnectInfo(peer): ConnectInfo<Peer>, req: Request, next: Next) -> Response {
    if net::is_public(peer.address.ip()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.entry(SHARED_WITH).or_insert(HeaderValue::from_static("same-origin"));
    res
}

pub(super) fn text<'a>(h: &'a HeaderMap, name: impl header::AsHeaderName) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

/// What a proxy says of the connection it passes on; anyone else could make it up.
fn forwarded<'a>(h: &'a HeaderMap, peer: &Peer, name: &'static str) -> Option<&'a str> {
    text(h, name).filter(|_| peer.proxy).map(|v| v.split(',').next().unwrap_or("").trim())
}

fn encrypted(h: &HeaderMap, peer: &Peer) -> bool {
    peer.encrypted || forwarded(h, peer, "x-forwarded-proto") == Some("https")
}

/// This address as the browser asking has it.
fn own_origin(h: &HeaderMap, peer: &Peer) -> Option<String> {
    let host = forwarded(h, peer, "x-forwarded-host").or_else(|| text(h, header::HOST))?;
    let plain = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    plain.then(|| format!("{}://{host}", if encrypted(h, peer) { "https" } else { "http" }))
}

/// Whether a page of this address sent it. A browser says where a request comes from whenever it changes something or opens a connection, so another site's page can't act through a device's sign-in.
fn from_own_page(h: &HeaderMap, peer: &Peer) -> bool {
    let Some((scheme, from)) = text(h, header::ORIGIN).and_then(|o| o.split_once("://")) else { return false };
    // anyone on the way can answer for this name without encryption
    if encrypted(h, peer) && scheme != "https" {
        return false;
    }
    [text(h, header::HOST), forwarded(h, peer, "x-forwarded-host")].into_iter().flatten().any(|host| host.eq_ignore_ascii_case(from))
}

/// Cookies don't tell ports apart, so the name says which computer it is for.
fn cookie_name(s: &Sharing) -> String {
    format!("curio_{}", s.hub.chars().filter(char::is_ascii_alphanumeric).take(12).collect::<String>())
}

/// A device by its sign-in.
struct SignedIn {
    device: Device,
    /// It is Curio itself, which sends its sign-in on purpose. A browser adds its cookie to anything, so there the page asking counts too (`from_own_page`).
    app: bool,
}

fn signed_in(s: &Sharing, h: &HeaderMap, peer: &Peer) -> Option<SignedIn> {
    if let Some(token) = text(h, header::AUTHORIZATION).and_then(|v| v.strip_prefix("Bearer ")) {
        return s.device(token).filter(|_| encrypted(h, peer)).map(|d| SignedIn { device: d.clone(), app: true });
    }
    let name = cookie_name(s);
    let pairs = h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).filter_map(|kv| kv.trim().split_once('='));
    pairs.filter(|(k, _)| *k == name).find_map(|(_, v)| s.device(v)).map(|d| SignedIn { device: d.clone(), app: false })
}

fn cookie(s: &Sharing, token: &str, days: u32, secure: bool) -> Option<HeaderValue> {
    HeaderValue::from_str(&format!("{}={token}; Path=/; Max-Age={}; HttpOnly; SameSite=Strict{}", cookie_name(s), days as u64 * 86400, if secure { "; Secure" } else { "" })).ok()
}

fn sign_in() -> Response {
    error(StatusCode::UNAUTHORIZED, "sign_in", "This device isn't signed in")
}

fn not_shared() -> Response {
    error(StatusCode::NOT_FOUND, "not_shared", "This library isn't shared")
}

fn no_invite() -> Response {
    error(StatusCode::FORBIDDEN, "no_invite", "There is no open invitation. Make a new one in Settings > Sharing")
}

fn foreign() -> Response {
    error(StatusCode::FORBIDDEN, "not_allowed", "Open Curio's own page to do this")
}

/// Who answers here. A device that is signed in also learns where else to find this computer.
async fn hello(State(r): Router, ConnectInfo(peer): ConnectInfo<Peer>, headers: HeaderMap) -> Response {
    let s = r.sharing();
    let known = signed_in(&s, &headers, &peer).is_some();
    let mut about = json!({"product": "Curio", "contract": CONTRACT, "version": env!("CURIO_VERSION"), "id": s.hub, "name": s.shown_name(), "signedIn": known});
    if known {
        about["addresses"] = json!(s.addresses_for_apps());
    }
    Json(about).into_response()
}

#[derive(Deserialize)]
struct Pair {
    /// The link's secret or the code.
    code: String,
    #[serde(default)]
    name: String,
    /// Curio itself signs in, not a browser: it is given its sign-in to keep.
    #[serde(default)]
    app: bool,
}

async fn pair(State(r): Router, ConnectInfo(peer): ConnectInfo<Peer>, headers: HeaderMap, req: Request) -> Response {
    // the only body read of someone who isn't signed in
    let Ok(asked) = tokio::time::timeout(PAIR_WAIT, Json::<Pair>::from_request(req, &())).await else { return StatusCode::REQUEST_TIMEOUT.into_response() };
    let Json(asked) = match asked {
        Ok(asked) => asked,
        Err(e) => return e.into_response(),
    };
    let secure = encrypted(&headers, &peer);
    // a browser always says which page asks, so another site's can't pass for Curio
    let app = asked.app && secure && !headers.contains_key(header::ORIGIN);
    if !app && !from_own_page(&headers, &peer) {
        return foreign();
    }
    if !r.sharing().may_redeem(&asked.code) {
        return no_invite();
    }
    match tokio::task::spawn_blocking(move || sharing::redeem(&asked.code, &asked.name, !secure)).await {
        Ok(Ok((device, token))) => {
            logging::info(&format!("{} signed in to this computer's libraries", device.name));
            if app {
                let s = r.sharing();
                return Json(json!({"signedIn": true, "token": token, "device": device.id, "fingerprint": s.fingerprint(), "addresses": s.addresses_for_apps()})).into_response();
            }
            let mut res = Json(json!({"signedIn": true})).into_response();
            if let Some(c) = cookie(&r.sharing(), &token, COOKIE_DAYS, secure) {
                res.headers_mut().insert(header::SET_COOKIE, c);
            }
            res
        }
        Ok(Err(Refused::Wrong(left))) => (StatusCode::FORBIDDEN, Json(json!({"code": "wrong_code", "message": "That isn't the code shown", "left": left}))).into_response(),
        Ok(Err(Refused::Over)) => no_invite(),
        Ok(Err(Refused::Failed(e))) => error(StatusCode::INTERNAL_SERVER_ERROR, "failed", &e),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The device signs itself out.
async fn leave(State(r): Router, ConnectInfo(peer): ConnectInfo<Peer>, headers: HeaderMap) -> Response {
    let s = r.sharing();
    let who = signed_in(&s, &headers, &peer);
    if !who.as_ref().is_some_and(|w| w.app) && !from_own_page(&headers, &peer) {
        return foreign();
    }
    if let Some(w) = who {
        if let Ok(Err(e)) = tokio::task::spawn_blocking(move || sharing::remove(&w.device.id)).await {
            return error(StatusCode::INTERNAL_SERVER_ERROR, "failed", &e);
        }
    }
    let mut res = Json(json!({})).into_response();
    if let Some(c) = cookie(&s, "", 0, encrypted(&headers, &peer)) {
        res.headers_mut().insert(header::SET_COOKIE, c);
    }
    res
}

async fn libraries(State(r): Router, ConnectInfo(peer): ConnectInfo<Peer>, headers: HeaderMap) -> Response {
    let s = r.sharing();
    let Some(who) = signed_in(&s, &headers, &peer) else { return sign_in() };
    r.note(&who.device);
    let host = r.host.clone();
    let list = tokio::task::spawn_blocking(move || {
        let known = host.config().libraries.into_iter().filter(|l| l.id.as_deref().is_some_and(|id| s.shares(id)));
        known.map(|l| json!({"id": l.id, "name": instance::library_name(&l.path), "icon": l.icon, "color": l.color, "available": instance::is_library(&l.path)})).collect::<Vec<_>>()
    });
    list.await.map_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response(), |l| Json(l).into_response())
}

/// What concerns one connection and not what it carries, or only this computer.
pub(super) const NOT_PASSED: [HeaderName; 11] = [header::CONNECTION, header::UPGRADE, header::TRANSFER_ENCODING, header::TE, header::TRAILER, header::PROXY_AUTHENTICATE, header::PROXY_AUTHORIZATION, header::HOST, header::COOKIE, header::AUTHORIZATION, header::CONTENT_LENGTH];

/// The request as the holder gets it.
fn onward(asked: &Parts, method: &Method, to: &Service, body: Body, websocket: bool) -> Result<axum::http::Request<Body>, axum::http::Error> {
    let path = asked.uri.path_and_query().map_or("", |p| p.as_str());
    let mut req = axum::http::Request::builder().method(method).uri(format!("http://127.0.0.1:{}{}", to.port, path.strip_prefix(PREFIX).unwrap_or(path))).body(body)?;
    let h = req.headers_mut();
    for (name, value) in &asked.headers {
        if !NOT_PASSED.contains(name) {
            h.append(name.clone(), value.clone());
        }
    }
    if websocket {
        h.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
        h.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    }
    h.insert(TOKEN, to.token.clone());
    h.insert(DEVICE, HeaderValue::from_static("1"));
    Ok(req)
}

/// Passes a request of a library on and its answer back.
async fn library(State(r): Router, ConnectInfo(peer): ConnectInfo<Peer>, Path((library, rest)): Path<(String, String)>, req: Request) -> Response {
    let s = r.sharing();
    let Some(who) = signed_in(&s, req.headers(), &peer) else { return sign_in() };
    let websocket = wants_websocket(req.headers());
    if (websocket || !req.method().is_safe()) && !who.app && !from_own_page(req.headers(), &peer) {
        return foreign();
    }
    if !s.shares(&library) {
        return not_shared();
    }
    // the whole database and items with all they have, which only Curio itself has a use for
    if !who.app && (rest == "copy" || rest.starts_with("copy/") || rest.starts_with("transfer/")) {
        return StatusCode::NOT_FOUND.into_response();
    }
    // what goes from one library here to another reaches both
    if rest.strip_prefix("transfer/over/").is_some_and(|to| !s.shares(to)) {
        return not_shared();
    }
    r.note(&who.device);
    pass_on(&r, &who.device, &library, req, websocket, false).await
}

pub(super) fn wants_websocket(h: &HeaderMap) -> bool {
    text(h, header::UPGRADE).is_some_and(|u| u.eq_ignore_ascii_case("websocket"))
}

/// The addresses of these plugins' pages for this device, as `?plugins=` names them.
async fn page_addresses(State(r): Router, ConnectInfo(peer): ConnectInfo<Peer>, Path(library): Path<String>, req: Request) -> Response {
    let s = r.sharing();
    let Some(who) = signed_in(&s, req.headers(), &peer) else { return sign_in() };
    let asked = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "plugins").map(|(_, v)| v.into_owned()).unwrap_or_default();
    let ids = asked.split(',').filter(|id| page_id_ok(id));
    Json(ids.map(|id| (id.to_string(), json!(format!("{PAGES}{library}/{}/{id}", who.device.page_key(&library, id))))).collect::<serde_json::Map<_, _>>()).into_response()
}

/// `<library>/<key>/<plugin>/<file>`: what a plugin's page on a device loads. The frame it is in has no origin, so no cookie comes with it and the address itself says whose it is.
async fn page(State(r): Router, ConnectInfo(peer): ConnectInfo<Peer>, mut req: Request) -> Response {
    let s = r.sharing();
    let path = req.uri().path().strip_prefix(PAGES).unwrap_or("").to_string();
    let mut parts = path.splitn(3, '/');
    let (Some(library), Some(key), Some(rest)) = (parts.next(), parts.next(), parts.next()) else { return StatusCode::NOT_FOUND.into_response() };
    let device = s.device_of_page(key, library, rest.split('/').next().unwrap_or("")).filter(|_| s.shares(library));
    // only Curio on that device may say where its pages are
    let door = text(req.headers(), DOOR).filter(|_| signed_in(&s, req.headers(), &peer).is_some_and(|w| w.app)).filter(|d| url::Url::parse(d).is_ok_and(|u| u.origin().ascii_serialization() == *d)).map(String::from);
    let (Some(device), Some(origin)) = (device, door.or_else(|| own_origin(req.headers(), &peer))) else { return StatusCode::NOT_FOUND.into_response() };
    let query = req.uri().query().map(|q| format!("?{q}")).unwrap_or_default();
    let (Ok(to), Ok(base)) = (format!("/l/{library}/page/{rest}{query}").parse(), HeaderValue::from_str(&format!("{origin}{PAGES}{library}/{key}"))) else { return StatusCode::BAD_REQUEST.into_response() };
    *req.uri_mut() = to;
    req.headers_mut().insert(BASE, base);
    let file = req.method() == Method::PUT && rest.split_once('/').is_some_and(|(_, f)| f.starts_with("~write/"));
    pass_on(&r, device, library, req, false, file).await
}

/// What every plugin's page may load: the client and Curio's styles, the same for everyone.
async fn page_kit(State(r): Router, Path(file): Path<String>, headers: HeaderMap) -> Response {
    let shared = r.clone();
    let found = tokio::task::spawn_blocking(move || if file == "curio.js" { shared.kept(&file, || Some((api::CLIENT_JS.as_bytes().to_vec(), "text/javascript; charset=utf-8".into()))) } else { shared.file(&format!("plugin/{file}")) });
    let Ok(Some(found)) = found.await else { return StatusCode::NOT_FOUND.into_response() };
    let mut res = send(&found, &headers, "no-cache");
    res.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    res.headers_mut().insert(SHARED_WITH, HeaderValue::from_static("cross-origin"));
    res
}

/// Passes a request on for as long as the device may use the library: one that is still coming in or waiting when that ends is never carried out. `file`: it brings one, which isn't held here.
async fn pass_on(r: &Arc<Shared>, device: &Device, library: &str, req: Request, websocket: bool, file: bool) -> Response {
    let ending = r.ending(&device.id, library);
    tokio::select! {
        biased;
        _ = ending.cancelled() => r.refused(&device.id, library).unwrap_or_else(sign_in),
        res = ask_holder(r, device, library, req, websocket, file, &ending) => res,
    }
}

/// Asks the process holding the library, and the next one when it no longer does.
async fn ask_holder(r: &Arc<Shared>, device: &Device, library: &str, req: Request, websocket: bool, file: bool, ending: &CancellationToken) -> Response {
    let (mut asked, body) = req.into_parts();
    let from_device = asked.extensions.remove::<OnUpgrade>().filter(|_| websocket);
    // a file can be sent on once only, so an empty question finds the process that has the library first
    let (body, mut file, method) = if file {
        (Bytes::new(), Some(body), Method::OPTIONS)
    } else {
        match axum::body::to_bytes(body, MAX_BODY).await {
            Ok(b) => (b, None, asked.method.clone()),
            Err(e) => return cut(&e).into_response(),
        }
    };
    for tried in 0..=OPENING_TRIES {
        let anew = tried > 0;
        if tried > 1 {
            tokio::time::sleep(OPENING_WAIT).await;
        }
        let to = match r.service(library, anew).await {
            Ok(to) => to,
            Err(e) => return error(StatusCode::SERVICE_UNAVAILABLE, "library_unavailable", &e.message),
        };
        if let Some(refused) = r.refused(&device.id, library) {
            return refused;
        }
        let Ok(req) = onward(&asked, &method, &to, Body::from(body.clone()), websocket) else { return StatusCode::BAD_REQUEST.into_response() };
        match r.client.request(req).await {
            // another process has the library by now, or it is still opening it
            Ok(res) if tried < OPENING_TRIES && matches!(res.status(), StatusCode::FORBIDDEN | StatusCode::MISDIRECTED_REQUEST) => continue,
            Ok(res) => {
                let Some(file) = file.take() else { return back(res, from_device, ending.clone()) };
                let Ok(req) = onward(&asked, &asked.method, &to, file, false) else { return StatusCode::BAD_REQUEST.into_response() };
                return r.client.request(req).await.map_or_else(|_| lost(), |res| back(res, None, ending.clone()));
            }
            // nothing was sent, or it may be sent twice
            Err(e) if !anew && (e.is_connect() || method.is_safe()) => continue,
            Err(e) if e.is_connect() => break,
            Err(_) => return lost(),
        }
    }
    error(StatusCode::SERVICE_UNAVAILABLE, "library_unavailable", "The library can't be opened right now")
}

fn lost() -> Response {
    error(StatusCode::BAD_GATEWAY, "lost", "The connection ended before the answer came, so it may have been done")
}

/// The answer as it comes, or the open connection a WebSocket became; both until `ending`.
pub(super) fn back(mut res: axum::http::Response<hyper::body::Incoming>, from_device: Option<OnUpgrade>, ending: CancellationToken) -> Response {
    if let (StatusCode::SWITCHING_PROTOCOLS, Some(from_device)) = (res.status(), from_device) {
        let to_holder = hyper::upgrade::on(&mut res);
        tokio::spawn(async move {
            let Ok((a, b)) = tokio::try_join!(from_device, to_holder) else { return };
            let (mut a, mut b) = (TokioIo::new(a), TokioIo::new(b));
            tokio::select! {
                _ = tokio::io::copy_bidirectional(&mut a, &mut b) => {}
                _ = ending.cancelled() => {}
            }
        });
        return res.map(|_| Body::empty());
    }
    for name in [header::CONNECTION, header::TRANSFER_ENCODING] {
        res.headers_mut().remove(name);
    }
    res.map(|b| Body::from_stream(Body::new(b).into_data_stream().take_until(ending.cancelled_owned())))
}

/// The window's files, the same for everyone: `/`, and `/l/<library>/` for the window on one library. What a page may see is decided when it asks for it.
async fn web(State(r): Router, req: Request) -> Response {
    let asked = req.uri().path().trim_start_matches('/');
    let path = match asked.strip_prefix("l/") {
        Some(rest) => match rest.split_once('/') {
            Some((_, path)) => path,
            // the page's own addresses are relative to the library's
            None => return (StatusCode::PERMANENT_REDIRECT, [(header::LOCATION, format!("/l/{rest}/"))]).into_response(),
        },
        None => asked,
    };
    let path = if path.is_empty() { "index.html" } else { path }.to_string();
    let named = path.clone();
    let shared = r.clone();
    let Ok(Some(file)) = tokio::task::spawn_blocking(move || shared.file(&named)).await else { return StatusCode::NOT_FOUND.into_response() };
    // the names under assets/ change with what is in them
    let mut res = send(&file, req.headers(), if path.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" });
    if path.ends_with(".html") {
        res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(WINDOW_POLICY));
    }
    res
}

fn send(file: &WebFile, asked: &HeaderMap, kept: &'static str) -> Response {
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, file.mime.clone());
    h.insert(header::ETAG, file.etag.clone());
    h.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(kept));
    if asked.get(header::IF_NONE_MATCH) == Some(&file.etag) {
        return (StatusCode::NOT_MODIFIED, h).into_response();
    }
    let body = match &file.packed {
        Some(z) if takes_gzip(asked) => {
            h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            z.clone()
        }
        _ => file.plain.clone(),
    };
    (h, body).into_response()
}
