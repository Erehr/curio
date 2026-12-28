//! Another computer's libraries in this computer's windows. The window works as it does in a browser and asks a door on this computer, `Door`, which finds the other one, knows it by its certificate and adds the sign-in, so no page ever holds that.

use std::collections::HashMap;
use std::error::Error as StdError;
use std::future::Future;
use std::io::{Read as _, Seek, SeekFrom};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime};

use axum::body::{Body, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, delete, get};
use axum::Json;
use futures_util::stream::FuturesUnordered;
use futures_util::{FutureExt, StreamExt};
use hyper::rt::{Read, ReadBufCursor, Write};
use hyper::upgrade::OnUpgrade;
use hyper_util::client::legacy::connect::{Connected, Connection, HttpConnector};
use hyper_util::client::legacy::{Client, Error as SendError};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{CertificateError, ClientConfig, Error as TlsError};
use tokio_rustls::TlsConnector;
use tokio_util::sync::CancellationToken;
use tower_service::Service;

use crate::core::api::tokens::same;
use crate::core::api::ApiError;
#[cfg(feature = "android")]
use crate::core::plugins::pages::page_id_ok;
use crate::core::remote::away::{self, Away};
use crate::core::remote::copies::too_old;
#[cfg(feature = "android")]
use crate::core::remote::here;
use crate::core::remote::network::{self, id_ok, Computer, Place, Shared};
use crate::core::remote::opened::{Later, Opening};
use crate::core::remote::outbox;
use crate::core::remote::replica::Replica;
#[cfg(feature = "android")]
use crate::core::remote::router::PAGES;
use crate::core::remote::router::{back, text, wants_websocket, CONTRACT, DOOR, NOT_PASSED, PREFIX};
use crate::core::remote::service::TOKEN;
use crate::core::remote::tls::Wire;
use crate::core::remote::{sharing, tls};
use crate::core::said::Said;
use crate::core::store::disk::rename_no_clobber;
use crate::core::system::{logging, net};

const CONNECT: Duration = Duration::from_secs(5);
/// How long one address may take to say who is there.
const HELLO: Duration = Duration::from_secs(8);
/// How long the address that answered last is waited for before the others are asked too.
const FIRST: Duration = Duration::from_millis(1200);
/// How long an address on the same network is waited for once one farther away has answered, and how often it is looked for while that one is used.
const NEARER: Duration = Duration::from_millis(300);
const LOOK_NEARER: Duration = Duration::from_secs(60);
/// How long a computer that wasn't found counts as such, so what a window asks together doesn't search one after another.
const NOT_FOUND: Duration = Duration::from_secs(2);
/// How long a window waits for a computer whose library has a copy here before that answers, less for one this program never reached, and how often it is looked for from then on.
const PATIENCE: Duration = Duration::from_secs(3);
const PATIENCE_AT_FIRST: Duration = Duration::from_secs(1);
const LOOK_AGAIN: Duration = Duration::from_secs(5);
/// How long a window stays with the copy while what was changed in it is sent.
const SENDS: Duration = Duration::from_secs(15);
/// A computer that went to sleep or left the network is noticed after this long without a word.
const QUIET: Duration = Duration::from_secs(10);
const QUIET_AGAIN: Duration = Duration::from_secs(5);
const QUIET_TRIES: u32 = 3;
/// Bodies up to this size are kept to be sent again; larger ones pass through as they come.
const KEPT_BODY: usize = 1 << 20;
const MAX_ANSWER: usize = 4 << 20;
/// How long an answer to this process itself may take to begin, and then to go on: the other computer may have a large database to read first.
const BEGINS: Duration = Duration::from_secs(120);
const GOES_ON: Duration = Duration::from_secs(30);
/// The most of an answer held in memory.
const MOST_HELD: usize = 64 << 20;
/// How long an upload's answer may take that waits for the file to be added there (`uploads::ADDING`).
const ADDING: Duration = Duration::from_secs(30);
/// How long a piece may make no progress before it is sent again.
const STALLED: Duration = Duration::from_secs(45);
const PART: usize = 64 << 10;

/// What answers here and asks there. It lives as long as the process, so a connection one window made serves the next.
pub(crate) fn runtime() -> &'static tokio::runtime::Runtime {
    static ONE: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("network").enable_all().build().expect("a runtime for the network"));
    &ONE
}

// ---------------------------------------------------------------- connecting

/// Curio's own addresses, `http` as people and browsers have them, are asked encrypted and for one certificate; `https` ones lead to a proxy or VPN that has a public one.
#[derive(Clone)]
struct Connector {
    tcp: HttpConnector,
    /// None for this computer itself, which is asked as it is.
    known: Option<Arc<ClientConfig>>,
}

/// A connection, as the client wants one.
struct Line(TokioIo<Box<dyn Wire>>);

impl Connector {
    fn new(known: Option<Arc<ClientConfig>>) -> Connector {
        let mut tcp = HttpConnector::new();
        tcp.enforce_http(false);
        tcp.set_nodelay(true);
        tcp.set_connect_timeout(Some(CONNECT));
        tcp.set_keepalive(Some(QUIET));
        tcp.set_keepalive_interval(Some(QUIET_AGAIN));
        tcp.set_keepalive_retries(Some(QUIET_TRIES));
        // the above is for a line at rest; what was on its way when the computer fell asleep would be sent again for minutes here
        #[cfg(any(target_os = "android", target_os = "linux"))]
        tcp.set_tcp_user_timeout(Some(QUIET + QUIET_TRIES * QUIET_AGAIN));
        Connector { tcp, known }
    }
}

type BoxError = Box<dyn StdError + Send + Sync>;

impl Service<Uri> for Connector {
    type Response = Line;
    type Error = BoxError;
    type Future = Pin<Box<dyn Future<Output = Result<Line, BoxError>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), BoxError>> {
        self.tcp.poll_ready(cx).map_err(Into::into)
    }

    fn call(&mut self, to: Uri) -> Self::Future {
        let own = to.scheme_str() != Some("https");
        let known = if own { self.known.clone() } else { Some(tls::vouched()) };
        let host = if own { "curio".to_string() } else { to.host().unwrap_or("").trim_matches(['[', ']']).to_string() };
        let tcp = self.tcp.call(to);
        Box::pin(async move {
            let Some(known) = known else { return Ok(Line(TokioIo::new(Box::new(tcp.await?.into_inner())))) };
            let name = ServerName::try_from(host)?;
            let line = tokio::time::timeout(CONNECT, TlsConnector::from(known).connect(name, tcp.await?.into_inner())).await??;
            Ok(Line(TokioIo::new(Box::new(line))))
        })
    }
}

impl Connection for Line {
    fn connected(&self) -> Connected {
        Connected::new()
    }
}

impl Read for Line {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: ReadBufCursor<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl Write for Line {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }

    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[std::io::IoSlice<'_>]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.0.is_write_vectored()
    }
}

type Caller = Client<Connector, Body>;

fn caller(fingerprint: Option<String>) -> Caller {
    calling(Some(tls::knowing(fingerprint)))
}

fn calling(known: Option<Arc<ClientConfig>>) -> Caller {
    Client::builder(TokioExecutor::new()).pool_timer(TokioTimer::new()).build(Connector::new(known))
}

// ---------------------------------------------------------------- finding a computer

/// Why a computer wasn't found, the more telling reason last.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum Unfound {
    Silent,
    /// Nothing answers, and the system keeps this program off the local network.
    KeptOff,
    /// Something answers that isn't this computer.
    Other,
    /// Something answers that doesn't have this computer's certificate.
    Certificate,
    /// Its Curio is of another time, by its `CONTRACT`.
    Version(u32),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Hello {
    product: String,
    contract: u32,
    pub(crate) id: String,
    pub(crate) name: String,
    signed_in: bool,
    addresses: Vec<String>,
}

fn wrong_certificate(e: &(dyn StdError + 'static)) -> bool {
    let mut at = Some(e);
    while let Some(e) = at {
        let inner = e.downcast_ref::<std::io::Error>().and_then(|io| io.get_ref()).and_then(|e| e.downcast_ref::<TlsError>()).or_else(|| e.downcast_ref::<TlsError>());
        if matches!(inner, Some(TlsError::InvalidCertificate(CertificateError::ApplicationVerificationFailure))) {
            return true;
        }
        at = e.source();
    }
    false
}

/// One answer that isn't passed on, whole.
async fn fetch(client: &Caller, method: Method, url: &str, token: Option<&str>, body: Option<Value>) -> Result<(StatusCode, Value), Unfound> {
    let mut req = Request::builder().method(method).uri(url);
    if let Some(t) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    if body.is_some() {
        req = req.header(header::CONTENT_TYPE, "application/json");
    }
    let req = req.body(body.map_or(Body::empty(), |b| Body::from(b.to_string()))).map_err(|_| Unfound::Silent)?;
    let whole = async {
        let res = client.request(req).await.map_err(|e| if wrong_certificate(&e) { Unfound::Certificate } else { Unfound::Silent })?;
        let status = res.status();
        let bytes = axum::body::to_bytes(Body::new(res.into_body()), MAX_ANSWER).await.map_err(|_| Unfound::Silent)?;
        Ok((status, serde_json::from_slice(&bytes).unwrap_or(Value::Null)))
    };
    tokio::time::timeout(HELLO, whole).await.unwrap_or(Err(Unfound::Silent))
}

async fn hello(client: &Caller, address: &str, id: Option<&str>, token: Option<&str>) -> Result<Hello, Unfound> {
    let (_, answer) = fetch(client, Method::GET, &format!("{address}{PREFIX}/hello"), token, None).await?;
    let there: Hello = serde_json::from_value(answer).map_err(|_| Unfound::Other)?;
    if there.product != "Curio" || !id_ok(&there.id) || id.is_some_and(|id| id != there.id) {
        return Err(Unfound::Other);
    }
    if there.contract != CONTRACT {
        return Err(Unfound::Version(there.contract));
    }
    Ok(there)
}

/// Whether an address belongs to a home network or this computer itself, and so leads there without a way around over a proxy.
fn is_near(address: &str) -> bool {
    url::Url::parse(address).is_ok_and(|u| match u.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Some(url::Host::Domain(name)) => name.ends_with(".local"),
        _ => false,
    })
}

fn near_ones(addresses: &[String]) -> Vec<String> {
    addresses.iter().filter(|a| is_near(a)).cloned().collect()
}

/// Asks the first address, and soon the others too; whichever answers as it should is it.
async fn first_to_answer(client: &Caller, addresses: &[String], id: Option<&str>, token: Option<&str>) -> Result<(String, Hello), Unfound> {
    let mut asked = FuturesUnordered::new();
    let mut left = addresses.iter();
    let mut why = Unfound::Silent;
    let ask = |a: &String| {
        let a = a.clone();
        async move { (hello(client, &a, id, token).await, a) }
    };
    asked.extend(left.next().map(ask));
    let others = tokio::time::sleep(FIRST);
    tokio::pin!(others);
    loop {
        tokio::select! {
            Some((got, address)) = asked.next() => match got {
                Ok(there) => return Ok((address, there)),
                Err(e) => {
                    why = if e > why { e } else { why };
                    asked.extend(left.by_ref().map(ask));
                    if asked.is_empty() {
                        return Err(if why == Unfound::Silent && held_back(addresses) { Unfound::KeptOff } else { why });
                    }
                }
            },
            _ = &mut others, if left.len() > 0 => asked.extend(left.by_ref().map(ask)),
            else => return Err(why),
        }
    }
}

/// Finds a computer by its addresses, the one that answered last first. Where that one is farther away, as it was before coming home, one on the same network goes before it when it answers soon enough.
async fn find(client: &Caller, addresses: &[String], id: Option<&str>, token: Option<&str>) -> Result<(String, Hello), Unfound> {
    let near = near_ones(addresses);
    if near.is_empty() || addresses.first().is_some_and(|a| is_near(a)) {
        return first_to_answer(client, addresses, id, token).await;
    }
    let nearer = first_to_answer(client, &near, id, token).fuse();
    tokio::pin!(nearer);
    tokio::select! {
        Ok(found) = &mut nearer => Ok(found),
        any = first_to_answer(client, addresses, id, token) => {
            let any = any?;
            Ok(tokio::time::timeout(NEARER, nearer).await.ok().and_then(Result::ok).unwrap_or(any))
        }
    }
}

fn said(code: &str, id: &str, args: Value, text: String) -> ApiError {
    ApiError::said(code, Said::new(id, args, text))
}

fn kept_off() -> ApiError {
    said("local_network", "errors.network.localNetwork", Value::Null, "Local network access is turned off. Allow it in Android's settings.".into())
}

/// Whether the silence at any of these addresses may be the system's doing.
fn held_back(addresses: &[String]) -> bool {
    addresses.iter().filter_map(|a| url::Url::parse(a).ok()).any(|u| u.host_str().is_some_and(net::may_be_kept_off))
}

impl Unfound {
    fn about(self, computer: &str) -> ApiError {
        let args = json!({"computer": computer});
        match self {
            Unfound::Silent | Unfound::Other => said("unreachable", "errors.network.unreachable", args, format!("{computer} can't be reached. Make sure it is on, Curio is running there and both devices are on the same network or VPN.")),
            Unfound::KeptOff => kept_off(),
            Unfound::Certificate => said("unreachable", "errors.network.certificate", args, format!("{computer} can't be verified. Another computer may be using its address, or Curio was set up again there. If so, remove it in \"Settings\", under \"Sharing\", and add it again.")),
            Unfound::Version(theirs) if theirs > CONTRACT => said("version", "errors.network.updateHere", args, format!("{computer} runs a newer version of Curio. Update this device to open its libraries.")),
            Unfound::Version(_) => said("version", "errors.network.updateThere", args, format!("{computer} runs an older version of Curio. Update it to open its libraries.")),
        }
    }
}

/// Whether a computer couldn't be asked, so that a copy of its library may answer.
pub(super) fn unreached(e: &ApiError) -> bool {
    matches!(e.code.as_str(), "unreachable" | "local_network")
}

fn signed_out(computer: &str) -> ApiError {
    said("sign_in", "errors.network.signedOut", json!({"computer": computer}), format!("This device is signed out of {computer}. Add its libraries again with a new code."))
}

/// The addresses to keep: those that lead only to the computer asked, `localhost` and its like, are of use on that one alone.
fn worth_keeping(found: &str, given: Vec<String>) -> Vec<String> {
    let local = |a: &str| url::Url::parse(a).ok().is_some_and(|u| matches!(u.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback()) || matches!(u.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback()) || u.host_str() == Some("localhost"));
    let mut all = vec![found.to_string()];
    all.extend(given.into_iter().filter(|a| a != found && (!local(a) || local(found))));
    all
}

/// One computer as this process reaches it.
pub(crate) struct Link {
    me: Weak<Link>,
    client: Caller,
    computer: Mutex<Computer>,
    /// Where it answered last, until it doesn't.
    at: Mutex<Option<String>>,
    /// When it was last looked for nearer by.
    looked: Mutex<Instant>,
    finding: tokio::sync::Mutex<Option<(Instant, ApiError)>>,
    /// Whether it answered since this program began.
    met: AtomicBool,
    /// Set while copies answer for the computer; ended once it is back.
    away: Mutex<Option<CancellationToken>>,
    /// Ends what is open through this link.
    over: CancellationToken,
    /// It leads to a library of this computer (`Link::here`).
    here: bool,
}

impl Link {
    pub(crate) fn new(computer: &Computer) -> Arc<Link> {
        Arc::new_cyclic(|me| Link { me: me.clone(), client: caller(Some(computer.fingerprint.clone())), computer: Mutex::new(computer.clone()), at: Mutex::new(None), looked: Mutex::new(Instant::now()), finding: Default::default(), met: AtomicBool::new(false), away: Default::default(), over: CancellationToken::new(), here: false })
    }

    /// The same way to a library of this computer: what the process holding it answers other devices (`service`), without a router between. It is of no more use once that process has ended.
    pub(crate) fn here(port: u16, token: String) -> Arc<Link> {
        let mut computer = Computer::default();
        (computer.name, computer.token) = (sharing::load().shown_name(), token);
        Arc::new_cyclic(|me| Link { me: me.clone(), client: calling(None), computer: Mutex::new(computer), at: Mutex::new(Some(format!("http://127.0.0.1:{port}"))), looked: Mutex::new(Instant::now()), finding: Default::default(), met: AtomicBool::new(true), away: Default::default(), over: CancellationToken::new(), here: true })
    }

    /// A request of this process's own to where the computer answers, with the sign-in it gave.
    fn request(&self, at: &str, method: Method, path: &str) -> axum::http::request::Builder {
        let token = self.computer.lock().token.clone();
        if self.here {
            return Request::builder().method(method).uri(format!("{at}{path}")).header(TOKEN, token);
        }
        Request::builder().method(method).uri(format!("{at}{PREFIX}{path}")).header(header::AUTHORIZATION, format!("Bearer {token}"))
    }

    /// The address it answers on now. A new or returned one is found by asking all that are known.
    pub(crate) async fn reach(&self) -> Result<String, ApiError> {
        #[cfg(feature = "android")]
        if self.at_home() {
            return Ok(String::new());
        }
        if let Some(at) = self.at.lock().clone() {
            self.look_nearer(&at);
            return Ok(at);
        }
        let mut finding = self.finding.lock().await;
        if let Some(at) = self.at.lock().clone() {
            return Ok(at);
        }
        if let Some((_, e)) = finding.as_ref().filter(|(when, _)| when.elapsed() < NOT_FOUND) {
            return Err(e.clone());
        }
        let c = self.computer.lock().clone();
        let found = find(&self.client, &c.addresses, Some(&c.id), Some(&c.token)).await.map_err(|e| e.about(&c.name)).and_then(|(at, there)| if there.signed_in { Ok((at, there)) } else { Err(signed_out(&c.name)) });
        match found {
            Ok((at, there)) => {
                *finding = None;
                self.met.store(true, Ordering::Relaxed);
                *self.at.lock() = Some(at.clone());
                self.learn(&at, there);
                Ok(at)
            }
            Err(e) => {
                *finding = Some((Instant::now(), e.clone()));
                Err(e)
            }
        }
    }

    /// While an address farther away is used, looks now and then whether one on the same network leads to the computer by now.
    fn look_nearer(&self, at: &str) {
        {
            let mut looked = self.looked.lock();
            if looked.elapsed() < LOOK_NEARER || is_near(at) {
                return;
            }
            *looked = Instant::now();
        }
        let (Some(link), at, c) = (self.me.upgrade(), at.to_string(), self.computer.lock().clone()) else { return };
        let near = near_ones(&c.addresses);
        tokio::spawn(async move {
            let Ok((nearer, there)) = first_to_answer(&link.client, &near, Some(&c.id), Some(&c.token)).await else { return };
            let mut now = link.at.lock();
            if there.signed_in && now.as_ref() == Some(&at) {
                *now = Some(nearer.clone());
                drop(now);
                link.learn(&nearer, there);
            }
        });
    }

    /// Notes what the computer says of itself: it may have moved, or been given a new name.
    fn learn(&self, at: &str, there: Hello) {
        let c = {
            let mut c = self.computer.lock();
            let addresses = worth_keeping(at, there.addresses);
            if c.name == there.name && c.addresses == addresses {
                return;
            }
            (c.name, c.addresses) = (there.name, addresses);
            c.clone()
        };
        tokio::task::spawn_blocking(move || {
            let saved = network::change(|n| {
                if let Some(x) = n.computers.iter_mut().find(|x| x.id == c.id) {
                    (x.name, x.addresses) = (c.name, c.addresses);
                }
                Ok(())
            });
            if let Err(e) = saved {
                logging::warn(&e);
            }
        });
    }

    /// The same for what the library's copy here can do instead: after `PATIENCE` it counts as away.
    pub(crate) async fn reach_soon(&self) -> Result<String, ApiError> {
        let patience = if self.met.load(Ordering::Relaxed) { PATIENCE } else { PATIENCE_AT_FIRST };
        tokio::time::timeout(patience, self.reach()).await.unwrap_or_else(|_| Err(Unfound::Silent.about(&self.name())))
    }

    /// Its libraries that have a copy here, or something waiting to be sent.
    pub(super) fn places(&self) -> Vec<Place> {
        let c = self.computer.lock();
        c.libraries.iter().map(|l| Place::new(&c.id, &l.id)).filter(|p| Replica::of(p).state().is_some() || outbox::waiting(p) > 0).collect()
    }

    /// Whether no window is on its libraries any more.
    pub(super) fn is_over(&self) -> bool {
        self.over.is_cancelled()
    }

    fn away(&self) -> Option<CancellationToken> {
        self.away.lock().clone()
    }

    /// Whether copies answer for it now.
    pub(super) fn is_away(&self) -> bool {
        self.away.lock().is_some()
    }

    /// The computer can't be reached: copies of its libraries answer from now on, until it is found again.
    fn go_away(self: &Arc<Link>) -> CancellationToken {
        let mut away = self.away.lock();
        if let Some(back) = &*away {
            return back.clone();
        }
        let back = CancellationToken::new();
        *away = Some(back.clone());
        let (link, found) = (self.clone(), back.clone());
        tokio::spawn(async move {
            // the first look is the one that took too long
            while !link.over.is_cancelled() {
                if link.reach().await.is_ok() {
                    // first what was changed here, so that a window finds it there
                    let sending = link.clone();
                    let _ = tokio::time::timeout(SENDS, tokio::task::spawn_blocking(move || outbox::send_all(&sending))).await;
                    *link.away.lock() = None;
                    found.cancel();
                    // what was asked of the copies has been answered by then
                    tokio::time::sleep(LOOK_AGAIN).await;
                    if link.away().is_none() {
                        let computer = link.computer.lock().id.clone();
                        let _ = tokio::task::spawn_blocking(move || away::rest(&computer)).await;
                    }
                    return;
                }
                tokio::time::sleep(LOOK_AGAIN).await;
            }
            found.cancel();
        });
        back
    }

    /// Whether it leads to the libraries kept on this device.
    #[cfg(feature = "android")]
    fn at_home(&self) -> bool {
        self.computer.lock().id == here::HERE
    }

    /// Sends a request for an address that begins with what `reach` gave. Its body and that of the answer go as they come.
    async fn send(&self, req: Request) -> Result<Response, SendError> {
        #[cfg(feature = "android")]
        if self.at_home() {
            let path = req.uri().path_and_query().map(|p| p.to_string()).unwrap_or_default();
            return Ok(at_home(&path, req).await);
        }
        Ok(self.client.request(req).await?.map(Body::new))
    }

    fn lost(&self, at: &str) {
        let mut now = self.at.lock();
        if now.as_deref() == Some(at) {
            *now = None;
        }
    }

    pub(crate) fn name(&self) -> String {
        self.computer.lock().name.clone()
    }

    async fn ask(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value, ApiError> {
        let (name, token) = (self.name(), self.computer.lock().token.clone());
        for again in [true, false] {
            let at = self.reach().await?;
            match fetch(&self.client, method.clone(), &format!("{at}{PREFIX}{path}"), Some(&token), body.clone()).await {
                Ok((status, said)) if status.is_success() => return Ok(said),
                Ok((StatusCode::UNAUTHORIZED, _)) => return Err(signed_out(&name)),
                Ok((status, said)) => return Err(ApiError { code: said["code"].as_str().unwrap_or("failed").into(), message: said["message"].as_str().map_or_else(|| format!("{name} answered {status}"), String::from), said: vec![] }),
                Err(e) => {
                    self.lost(&at);
                    if !again {
                        return Err(e.about(&name));
                    }
                }
            }
        }
        unreachable!("the second try answers either way")
    }

    /// The answer to a request of this process's own, once it has begun; one that isn't a success is an error. What didn't leave, or only reads, is asked once more after the computer was looked for again.
    pub(super) async fn begin(&self, method: Method, path: &str, body: Option<Value>, headers: &[(HeaderName, String)]) -> Result<Response, ApiError> {
        let name = self.name();
        for again in [true, false] {
            let at = self.reach().await?;
            let mut req = self.request(&at, method.clone(), path);
            for (k, v) in headers {
                req = req.header(k, v);
            }
            if body.is_some() {
                req = req.header(header::CONTENT_TYPE, "application/json");
            }
            let req = req.body(body.as_ref().map_or(Body::empty(), |b| Body::from(b.to_string()))).map_err(|e| e.to_string())?;
            let sent = tokio::time::timeout(BEGINS, self.send(req)).await;
            let e = match sent {
                Ok(Ok(res)) if res.status().is_success() => return Ok(res),
                Ok(Ok(res)) if res.status() == StatusCode::UNAUTHORIZED => return Err(signed_out(&name)),
                Ok(Ok(res)) => {
                    let status = res.status();
                    let said: Value = axum::body::to_bytes(res.into_body(), MAX_ANSWER).await.ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
                    // an address an older Curio doesn't have is answered without a word
                    let code = said["code"].as_str().unwrap_or(if status == StatusCode::NOT_FOUND { "missing" } else { "failed" });
                    return Err(ApiError { code: code.into(), message: said["message"].as_str().map_or_else(|| format!("{name} answered {status}"), String::from), said: serde_json::from_value(said["said"].clone()).unwrap_or_default() });
                }
                Ok(Err(e)) => unsent(&e, &name),
                Err(_) => Unfound::Silent.about(&name),
            };
            self.lost(&at);
            if !again {
                return Err(e);
            }
        }
        unreachable!("the second try answers either way")
    }

    /// The next part of an answer that has begun; none at its end.
    pub(super) async fn go_on(&self, parts: &mut axum::body::BodyDataStream) -> Result<Option<Bytes>, ApiError> {
        match tokio::time::timeout(GOES_ON, parts.next()).await {
            Ok(None) => Ok(None),
            Ok(Some(Ok(part))) => Ok(Some(part)),
            _ => Err(Unfound::Silent.about(&self.name())),
        }
    }

    /// A whole answer.
    pub(super) async fn whole(&self, method: Method, path: &str, body: Option<Value>) -> Result<Bytes, ApiError> {
        let mut parts = self.begin(method, path, body, &[]).await?.into_body().into_data_stream();
        let mut all = Vec::new();
        while let Some(part) = self.go_on(&mut parts).await? {
            if all.len() + part.len() > MOST_HELD {
                return Err(ApiError::from(format!("{} answered with more than was asked for", self.name())));
            }
            all.extend_from_slice(&part);
        }
        Ok(all.into())
    }

    /// The same, waited for on a thread that may stand still.
    pub(super) fn wait_for(&self, method: Method, path: &str, body: Option<Value>) -> Result<Bytes, ApiError> {
        runtime().block_on(self.whole(method, path, body))
    }

    pub(super) async fn answer(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value, ApiError> {
        let got = self.whole(method, path, body).await.map_err(|e| if e.code == "missing" { too_old(&self.name()) } else { e })?;
        serde_json::from_slice(&got).map_err(|e| e.to_string().into())
    }

    /// One request with headers of its own and a JSON body, answered as `call` does.
    pub(crate) async fn ask_with(&self, method: Method, path: &str, headers: &[(&'static str, String)], body: Value) -> Result<(StatusCode, Value), ApiError> {
        self.sent(method, path, headers, Body::from(body.to_string()), ADDING).await
    }

    /// One request, with a piece of a file as its body, whose `sent` hears how much of it has left. Answers also what was refused; only a lost way there is an error, and the next request looks for a new one.
    pub(crate) async fn call(&self, method: Method, path: &str, headers: &[(&'static str, String)], piece: Option<(Bytes, &(dyn Fn(u64) + Sync))>) -> Result<(StatusCode, Value), ApiError> {
        let Some((bytes, sent)) = piece else { return self.sent(method, path, headers, Body::empty(), ADDING).await };
        let (all, gone) = (bytes.len(), Arc::new(AtomicUsize::new(0)));
        let counted = gone.clone();
        let parts = futures_util::stream::unfold(0, move |at| {
            counted.store(at, Ordering::Relaxed);
            let part = bytes.slice(at..(at + PART).min(all));
            std::future::ready((!part.is_empty()).then(|| (Ok::<_, std::io::Error>(part.clone()), at + part.len())))
        });
        let mut headers = headers.to_vec();
        headers.push(("content-length", all.to_string()));
        let answer = self.sent(method, path, &headers, Body::from_stream(parts), Duration::MAX);
        tokio::pin!(answer);
        let (mut was, mut since) = (0, Instant::now());
        loop {
            tokio::select! {
                done = &mut answer => return done,
                _ = tokio::time::sleep(Duration::from_millis(250)) => {
                    let now = gone.load(Ordering::Relaxed);
                    if now != was {
                        (was, since) = (now, Instant::now());
                        sent(now as u64);
                    } else if since.elapsed() > STALLED {
                        return Err(Unfound::Silent.about(&self.name()));
                    }
                }
            }
        }
    }

    async fn sent(&self, method: Method, path: &str, headers: &[(&'static str, String)], body: Body, wait: Duration) -> Result<(StatusCode, Value), ApiError> {
        let name = self.name();
        let at = self.reach().await?;
        let mut req = self.request(&at, method, path);
        for (k, v) in headers {
            req = req.header(*k, v);
        }
        let req = req.body(body).map_err(|e| e.to_string())?;
        let whole = async {
            let res = self.send(req).await.map_err(|e| unsent(&e, &name))?;
            let status = res.status();
            let bytes = axum::body::to_bytes(res.into_body(), MAX_ANSWER).await.map_err(|_| Unfound::Silent.about(&name))?;
            Ok((status, serde_json::from_slice(&bytes).unwrap_or(Value::Null)))
        };
        let got = if wait == Duration::MAX { whole.await } else { tokio::time::timeout(wait, whole).await.unwrap_or_else(|_| Err(Unfound::Silent.about(&name))) };
        match got {
            Ok((StatusCode::UNAUTHORIZED, _)) => Err(signed_out(&name)),
            Err(e) => {
                self.lost(&at);
                Err(e)
            }
            done => done,
        }
    }

    /// Saves the file at `path` in `folder`, under the name it has there or the next free one.
    pub(crate) async fn save(&self, path: &str, folder: &std::path::Path) -> Result<(), ApiError> {
        let name = self.name();
        let at = self.reach().await?;
        let req = self.request(&at, Method::GET, path).body(Body::empty()).map_err(|e| e.to_string())?;
        let res = self.send(req).await.map_err(|e| {
            self.lost(&at);
            unsent(&e, &name)
        })?;
        if !res.status().is_success() {
            return Err(format!("{name} answered {}", res.status()).into());
        }
        let file = text(res.headers(), header::CONTENT_DISPOSITION).and_then(|v| v.split("filename*=UTF-8''").nth(1)).and_then(net::percent_decode_strict).map(|n| crate::core::import::sanitize_name(&n)).filter(|n| !n.is_empty()).ok_or("The file came without a name")?;
        // beside where it is to be, and in its place only once it is whole
        let part = folder.join(format!(".{}.part", uuid::Uuid::new_v4().simple()));
        let written = write_whole(&part, res.into_body(), &name).await;
        let placed = match written {
            Ok(()) => {
                let (part, to) = (part.clone(), folder.join(file));
                tokio::task::spawn_blocking(move || settle(&part, &to).map_err(|e| ApiError::from(format!("Couldn't save {}: {e}", to.display())))).await.map_err(|e| ApiError::from(e.to_string()))?
            }
            Err(e) => Err(e),
        };
        if placed.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
        }
        placed
    }

    /// The libraries it shares with this one now.
    pub(crate) async fn libraries(&self) -> Result<Vec<Shared>, ApiError> {
        let list = self.ask(Method::GET, "/libraries", None).await?;
        let mut there: Vec<Shared> = serde_json::from_value(list).map_err(|e| e.to_string())?;
        there.retain(|l| id_ok(&l.id));
        there.iter_mut().for_each(Shared::received);
        Ok(there)
    }

    /// The same for one who can't wait long: a computer that fell asleep is otherwise noticed late, and one that moved to another network is looked for once more.
    pub(super) async fn libraries_soon(&self) -> Result<Vec<Shared>, ApiError> {
        loop {
            if let Ok(got) = tokio::time::timeout(PATIENCE, self.libraries()).await {
                return got;
            }
            if self.at.lock().take().is_none() {
                return Err(Unfound::Silent.about(&self.name()));
            }
        }
    }

    /// Signs this computer out there.
    pub(crate) async fn leave(&self) -> Result<(), ApiError> {
        self.ask(Method::POST, "/leave", None).await.map(|_| ())
    }
}

/// Gives a finished file its name, or the next free one numbered from 2.
fn settle(part: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let (stem, ext) = (to.file_stem().unwrap_or_default().to_string_lossy(), to.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default());
    let mut names = std::iter::once(to.to_path_buf()).chain((2..).map(|n| to.with_file_name(format!("{stem} ({n}){ext}"))));
    loop {
        match rename_no_clobber(part, &names.next().unwrap_or_default()) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            done => return done,
        }
    }
}

async fn write_whole(to: &std::path::Path, body: Body, computer: &str) -> Result<(), ApiError> {
    let failed = |e: std::io::Error| ApiError::from(format!("Couldn't save the file: {e}"));
    let mut file = tokio::fs::File::create(to).await.map_err(failed)?;
    let mut parts = body.into_data_stream();
    while let Some(part) = parts.next().await {
        let part = part.map_err(|_| Unfound::Silent.about(computer))?;
        file.write_all(&part).await.map_err(failed)?;
    }
    file.flush().await.map_err(failed)
}

// ---------------------------------------------------------------- signing in

/// Someone's computer before it is known: what a link says of it, or what was found at an address.
#[derive(Clone, Debug, Default)]
pub(crate) struct Met {
    pub(crate) address: String,
    /// The certificate it has to have. None where a public one vouches for the address.
    pub(crate) fingerprint: Option<String>,
    /// The link's invitation.
    pub(crate) secret: Option<String>,
}

fn not_curio(address: &str) -> ApiError {
    if held_back(&[address.to_string()]) {
        return kept_off();
    }
    said("unreachable", "errors.network.notCurio", json!({"address": address}), format!("No shared libraries were found at {address}. Make sure Curio is running there and \"Settings\" > \"Sharing\" is on."))
}

/// What was typed or pasted: a link of Settings › Sharing, or an address with or without its port.
pub(crate) fn met(given: &str) -> Result<Met, ApiError> {
    let given = given.trim();
    let bad = || said("bad_request", "errors.network.badAddress", json!({"address": given}), format!("{given} isn't a link or an address"));
    // an address alone is one of Curio's own
    let bare = !given.contains("://");
    let mut at = url::Url::parse(&if bare { format!("http://{given}") } else { given.to_string() }).map_err(|_| bad())?;
    if !matches!(at.scheme(), "http" | "https") || at.host_str().is_none_or(str::is_empty) {
        return Err(bad());
    }
    if bare && at.port().is_none() {
        at.set_port(Some(sharing::PORT)).map_err(|_| bad())?;
    }
    let (secret, fingerprint) = match at.fragment().unwrap_or("").split_once('.') {
        Some((s, f)) => (Some(s.to_string()), Some(f.to_string())),
        None => (at.fragment().filter(|f| !f.is_empty()).map(String::from), None),
    };
    Ok(Met { address: at.origin().ascii_serialization(), fingerprint: fingerprint.filter(|_| at.scheme() == "http"), secret })
}

/// The certificate at an address, for the person to compare with what that computer shows.
async fn certificate_at(address: &str) -> Option<String> {
    let to: Uri = address.parse().ok()?;
    let tcp = Connector::new(None).tcp.call(to).await.ok()?.into_inner();
    let line = tokio::time::timeout(CONNECT, TlsConnector::from(tls::knowing(None)).connect(ServerName::try_from("curio").ok()?, tcp)).await.ok()?.ok()?;
    let certificate = line.get_ref().1.peer_certificates()?.first()?.to_vec();
    Some(tls::fingerprint(&certificate))
}

/// Who is at an address, with the certificate to expect from then on.
pub(crate) async fn look_up(mut met: Met) -> Result<(Met, Hello), ApiError> {
    if met.fingerprint.is_none() && met.address.starts_with("http:") {
        met.fingerprint = Some(certificate_at(&met.address).await.ok_or_else(|| not_curio(&met.address))?);
    }
    let there = hello(&caller(met.fingerprint.clone()), &met.address, None, None).await.map_err(|e| if matches!(e, Unfound::Version(_)) { e.about(&met.address) } else { not_curio(&met.address) })?;
    if there.id == sharing::load().hub {
        return Err(said("bad_request", "errors.network.thisComputer", Value::Null, "This is the address of this computer. Its libraries are already in the list.".into()));
    }
    Ok((met, there))
}

/// Signs this computer in with an invitation's secret or code. It is known here from then on, with the libraries it shares.
pub(crate) async fn pair(met: Met, code: &str) -> Result<Computer, ApiError> {
    let (met, there) = look_up(met).await?;
    let asked = json!({"code": code, "name": sharing::load().shown_name(), "app": true});
    let (status, answer) = fetch(&caller(met.fingerprint.clone()), Method::POST, &format!("{}{PREFIX}/pair", met.address), None, Some(asked)).await.map_err(|e| e.about(&there.name))?;
    let token = match (answer["token"].as_str(), answer["code"].as_str()) {
        (Some(t), _) if status.is_success() => t.to_string(),
        (_, Some("wrong_code")) => {
            let left = answer["left"].as_u64().unwrap_or(0);
            return Err(said("wrong_code", "errors.network.wrongCode", json!({"count": left}), format!("Wrong code. {left} {} left.", if left == 1 { "try" } else { "tries" })));
        }
        (_, Some("no_invite")) => return Err(said("no_invite", "errors.network.noInvite", Value::Null, "The code is no longer valid. Create a new one on the computer.".into())),
        // a proxy that doesn't say it was asked over https is taken for a plain connection
        (_, Some("not_allowed")) => return Err(said("not_allowed", "errors.network.plain", json!({"address": met.address}), format!("The proxy at {} doesn't report HTTPS. Set its \"X-Forwarded-Proto\" header, or use the computer's own address.", met.address))),
        _ => return Err(answer["message"].as_str().map_or_else(|| format!("{} answered {status}", there.name), String::from).into()),
    };
    let device = answer["device"].as_str().unwrap_or_default().to_string();
    let addresses = serde_json::from_value(answer["addresses"].clone()).unwrap_or_default();
    // through a proxy the certificate wasn't seen, but its own addresses are of use too
    let fingerprint = met.fingerprint.or_else(|| answer["fingerprint"].as_str().map(String::from)).unwrap_or_default();
    let mut new = Computer::new(there.id, there.name, fingerprint, worth_keeping(&met.address, addresses));
    (new.token, new.device) = (token, device);
    new.libraries = Link::new(&new).libraries().await?;
    let saved = tokio::task::spawn_blocking(move || {
        network::change(|n| {
            let before = n.computers.iter().position(|c| c.id == new.id).map(|i| n.computers.remove(i));
            if let Some(before) = &before {
                let there = std::mem::replace(&mut new.libraries, before.libraries.clone());
                new.shares(there);
            }
            n.computers.push(new.clone());
            Ok((before, new))
        })
    });
    let (before, new) = saved.await.map_err(|e| e.to_string())??;
    // the sign-in it had before is of no more use there
    if let Some(old) = before {
        tokio::spawn(async move { Link::new(&old).leave().await });
    }
    Ok(new)
}

// ---------------------------------------------------------------- the door

/// Where the window finds libraries of other computers, on this computer alone. Its addresses are secret: whoever knows one is let in.
pub(crate) struct Door {
    port: u16,
    rooms: Arc<Rooms>,
}

/// Tried in this order, so each window mostly has the same one as the last time and what the web view kept stays of use.
const PORTS: std::ops::Range<u16> = 41736..41746;

struct Rooms {
    secret: String,
    /// The door's own address, where plugins' pages are.
    origin: HeaderValue,
    links: Mutex<HashMap<String, Arc<Link>>>,
    /// The computer whose library is open.
    current: Mutex<Option<String>>,
    /// The copies that answered for a computer that is away, by library.
    copies: Mutex<HashMap<(String, String), Arc<Away>>>,
    /// Held while one of them is made: what a window asks together shows one copy, whose edits wait in a database of its own.
    making: tokio::sync::Mutex<()>,
    /// Files of this computer the window may read to send them, by the drop or paste that brought them.
    files: Mutex<HashMap<String, Arc<Vec<OwnFile>>>>,
    later: Arc<Later>,
}

/// The most of a file read at once; the window asks for less (web/src/library/uploads.js).
const OWN_MOST: u64 = 32 << 20;

/// A file of this computer as it was when the window heard of it. What it sends has to be of that one: parts of two would make a file that never was.
pub(crate) struct OwnFile {
    pub(crate) path: PathBuf,
    pub(crate) size: u64,
    pub(crate) modified: Option<SystemTime>,
}

impl OwnFile {
    fn is_this(&self, open: &std::fs::File) -> std::io::Result<bool> {
        let now = open.metadata()?;
        Ok(now.len() == self.size && now.modified().ok() == self.modified)
    }

    /// The bytes from `from` up to `to`; none once the file is another.
    fn read(&self, from: u64, to: u64) -> std::io::Result<Option<Vec<u8>>> {
        let mut f = std::fs::File::open(&self.path)?;
        if to > self.size || !self.is_this(&f)? {
            return Ok(None);
        }
        let mut bytes = vec![0; to.saturating_sub(from) as usize];
        f.seek(SeekFrom::Start(from))?;
        match f.read_exact(&mut bytes) {
            Err(e) if e.kind() != std::io::ErrorKind::UnexpectedEof => Err(e),
            read => Ok((read.is_ok() && self.is_this(&f)?).then_some(bytes)),
        }
    }
}

type AtDoor = State<Arc<Rooms>>;

impl Door {
    pub(crate) fn open() -> Result<Door, String> {
        let mut secret = network::load().door;
        if secret.len() < 32 {
            secret = network::change(|n| {
                if n.door.len() < 32 {
                    n.door = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
                }
                Ok(n.door.clone())
            })?;
        }
        let listener = PORTS.chain([0]).find_map(|p| std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, p)).ok()).ok_or("No free port on this computer for network libraries")?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let origin = HeaderValue::from_str(&format!("http://127.0.0.1:{port}")).map_err(|e| e.to_string())?;
        let rooms = Arc::new(Rooms { secret, origin, links: Default::default(), current: Default::default(), copies: Default::default(), making: Default::default(), files: Default::default(), later: Default::default() });
        let app = axum::Router::new()
            .route("/curio/page/{*path}", any(page))
            .route("/curio/ui/{*file}", get(kit))
            .route("/{secret}/file/{batch}", delete(let_go))
            .route("/{secret}/file/{batch}/{n}/{from}/{to}", get(own_file))
            .route("/{secret}/{computer}/r/v1/{*rest}", any(room))
            .layer(middleware::from_fn(let_in))
            .with_state(rooms.clone());
        let _in = runtime().enter();
        let listener = tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?;
        runtime().spawn(async move {
            if let Err(e) = axum::serve(listener, app).await {
                logging::error(&format!("the door to network libraries closed: {e}"));
            }
        });
        Ok(Door { port, rooms })
    }

    /// What the window asks of this computer's libraries begins with.
    pub(crate) fn address(&self) -> String {
        format!("http://127.0.0.1:{}/{}", self.port, self.rooms.secret)
    }

    /// The window's page for the library of `place`, which asks here.
    pub(crate) fn page(&self, place: &Place) -> String {
        format!("index.html?{}", url::form_urlencoded::Serializer::new(String::new()).append_pair("network", &place.name()).append_pair("door", &self.address()).finish())
    }

    /// The connection to a computer: the window's own where the library `open` in it is there too, of use for the others of that computer, else a new one.
    pub(crate) fn link_or_new(&self, computer: &Computer, open: Option<&Place>) -> Arc<Link> {
        if open.is_some_and(|p| p.computer == computer.id) { self.link(computer) } else { Link::new(computer) }
    }

    pub(crate) fn link(&self, computer: &Computer) -> Arc<Link> {
        let mut links = self.rooms.links.lock();
        if let Some(l) = links.get(&computer.id).filter(|l| l.computer.lock().token == computer.token) {
            return l.clone();
        }
        let new = Link::new(computer);
        if let Some(old) = links.insert(computer.id.clone(), new.clone()) {
            old.over.cancel();
        }
        new
    }

    /// The window is on a library of this computer from now on; what it had open of another ends.
    pub(crate) fn enter(&self, computer: Option<&str>) {
        *self.rooms.current.lock() = computer.map(String::from);
        self.rooms.files.lock().clear();
        self.rooms.copies.lock().clear();
        self.rooms.links.lock().retain(|id, l| {
            let stays = Some(id.as_str()) == computer;
            if !stays {
                l.over.cancel();
            }
            stays
        });
    }

    /// The address the window can read these files of this computer below, each by its number, until it lets go of them or leaves the library.
    pub(crate) fn files(&self, files: Vec<OwnFile>) -> String {
        let batch = uuid::Uuid::new_v4().simple().to_string();
        let address = format!("{}/file/{batch}", self.address());
        self.rooms.files.lock().insert(batch, Arc::new(files));
        address
    }
}

const PRIVATE_NETWORK: HeaderName = HeaderName::from_static("access-control-allow-private-network");
/// Who may show plugins' pages in a frame: this program's own windows, whose address differs between systems.
const WINDOWS: &str = "frame-ancestors tauri://localhost http://tauri.localhost https://tauri.localhost";

/// The window's page has another origin than the door, so the browser asks whether it may read what it gets.
async fn let_in(req: Request, next: Next) -> Response {
    let mut res = if req.method() == Method::OPTIONS { StatusCode::NO_CONTENT.into_response() } else { next.run(req).await };
    let h = res.headers_mut();
    for (name, value) in [(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"), (header::ACCESS_CONTROL_ALLOW_METHODS, "*"), (header::ACCESS_CONTROL_ALLOW_HEADERS, "*"), (header::ACCESS_CONTROL_EXPOSE_HEADERS, "*"), (header::ACCESS_CONTROL_MAX_AGE, "7200"), (PRIVATE_NETWORK, "true"), (HeaderName::from_static("cross-origin-resource-policy"), "cross-origin")] {
        h.insert(name, HeaderValue::from_static(value));
    }
    res
}

async fn room(State(d): AtDoor, Path((secret, computer, _)): Path<(String, String, String)>, req: Request) -> Response {
    let path = req.uri().path_and_query().map_or("", |p| p.as_str());
    let path = path.splitn(4, '/').nth(3).map(|p| format!("/{p}")).unwrap_or_default();
    #[cfg(feature = "android")]
    if computer == here::HERE && same(&secret, &d.secret) {
        let asked = path.strip_prefix(PREFIX).and_then(|p| p.strip_prefix("/pages/")?.split_once('?')).filter(|(library, _)| id_ok(library));
        return match asked {
            Some((library, query)) => page_addresses(&d, library, query),
            None => at_home(&path, req).await,
        };
    }
    let link = d.links.lock().get(&computer).cloned();
    let (Some(link), true) = (link, same(&secret, &d.secret)) else { return StatusCode::NOT_FOUND.into_response() };
    let of = path.split('?').next().and_then(|p| p.strip_prefix(PREFIX)?.strip_prefix("/l/")?.split_once('/')).filter(|(library, _)| id_ok(library)).map(|(library, what)| Asked { place: Place::new(&computer, &library.to_ascii_lowercase()), what: what.to_string() });
    if let (Some(back), Some(of)) = (link.away(), &of) {
        if let Some(copy) = d.copy(&link, &of.place).await {
            return copy.answer(&of.what, req, back).await;
        }
    }
    through(&d, &link, path, req, of).await
}

/// A library kept on this device answers for itself.
#[cfg(feature = "android")]
async fn at_home(path: &str, mut req: Request) -> Response {
    let inner = path.strip_prefix(PREFIX).unwrap_or("");
    let library = inner.strip_prefix("/l/").and_then(|p| p.split('/').next()).filter(|l| id_ok(l));
    let (Some(library), Ok(uri)) = (library, inner.parse()) else { return StatusCode::NOT_FOUND.into_response() };
    let library = library.to_string();
    *req.uri_mut() = uri;
    here::answer(library, without_route(req)).await
}

/// As `router::page_addresses`, for a library kept on this device.
#[cfg(feature = "android")]
fn page_addresses(d: &Rooms, library: &str, query: &str) -> Response {
    let asked = url::form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == "plugins").map(|(_, v)| v.into_owned()).unwrap_or_default();
    let at = |id: &str| json!(format!("{PAGES}{library}/{}/{id}", here::page_key(&d.secret, library, id)));
    Json(asked.split(',').filter(|id| page_id_ok(id)).map(|id| (id.to_string(), at(id))).collect::<serde_json::Map<_, _>>()).into_response()
}

/// What the door's own route found in the address would be counted with what the library's finds.
#[cfg(feature = "android")]
fn without_route(mut req: Request) -> Request {
    let upgrade = req.extensions_mut().remove::<OnUpgrade>();
    req.extensions_mut().clear();
    if let Some(u) = upgrade {
        req.extensions_mut().insert(u);
    }
    req
}

/// A page of a plugin in a library kept on this device; `path` is `<library>/<key>/<plugin>/<file>`.
#[cfg(feature = "android")]
async fn page_at_home(d: &Rooms, path: &str, req: Request) -> Response {
    let mut parts = path.splitn(3, '/');
    let (Some(library), Some(key), Some(rest)) = (parts.next().filter(|l| id_ok(l)), parts.next(), parts.next()) else { return StatusCode::NOT_FOUND.into_response() };
    let known = same(key, &here::page_key(&d.secret, library, rest.split('/').next().unwrap_or("")));
    let base = HeaderValue::from_str(&format!("{}{PAGES}{library}/{key}", d.origin.to_str().unwrap_or("")));
    let (true, Ok(base)) = (known, base) else { return StatusCode::NOT_FOUND.into_response() };
    here::page(library, rest, base, without_route(req)).await
}

/// What a request asks of one library.
struct Asked {
    place: Place,
    what: String,
}

impl Asked {
    /// Whether it does no harm to ask it twice.
    fn repeats(&self) -> bool {
        self.what.strip_prefix("call/").is_some_and(away::repeats)
    }
}

impl Rooms {
    /// The copy of a library kept on this computer, when there is one.
    async fn copy(&self, link: &Link, place: &Place) -> Option<Arc<Away>> {
        let key = (place.computer.clone(), place.library.clone());
        let made = || self.copies.lock().get(&key).cloned();
        if let Some(copy) = made() {
            return Some(copy);
        }
        let _making = self.making.lock().await;
        if let Some(copy) = made() {
            return Some(copy);
        }
        let (place, computer) = (place.clone(), link.name());
        let name = link.computer.lock().libraries.iter().find(|l| l.id == place.library).map(|l| l.name.clone()).unwrap_or_default();
        let copy = tokio::task::spawn_blocking(move || Away::of(&place, &name, &computer)).await.ok()??;
        self.copies.lock().insert(key, copy.clone());
        Some(copy)
    }

    /// The copy that answers for a computer that wasn't found, from now on.
    async fn instead(&self, link: &Arc<Link>, of: Option<&Asked>, why: &ApiError) -> Option<(Arc<Away>, CancellationToken)> {
        let copy = self.copy(link, &of.filter(|_| unreached(why))?.place).await?;
        if link.away().is_none() {
            let copy = copy.clone();
            let _ = tokio::task::spawn_blocking(move || copy.again()).await;
        }
        Some((copy, link.go_away()))
    }
}

/// A plugin's page. Its address says which device it is for, and with that whose it is.
async fn page(State(d): AtDoor, Path(path): Path<String>, req: Request) -> Response {
    let device = path.split('/').nth(1).and_then(|key| key.split('.').next()).unwrap_or("").to_string();
    #[cfg(feature = "android")]
    if device == here::HERE {
        // as it was sent, since a name may have a sign that means something in an address
        let path = req.uri().path_and_query().map_or("", |p| p.as_str()).strip_prefix(PAGES).unwrap_or("").to_string();
        return framed(&d, page_at_home(&d, &path, req).await);
    }
    let link = d.links.lock().values().find(|l| l.computer.lock().device == device && !device.is_empty()).cloned();
    let Some(link) = link else { return StatusCode::NOT_FOUND.into_response() };
    let path = req.uri().path_and_query().map_or("", |p| p.as_str()).to_string();
    let res = through(&d, &link, path, req, None).await;
    framed(&d, res)
}

/// A page is told that the address it has may show it, which isn't the one the window has.
fn framed(d: &Rooms, mut res: Response) -> Response {
    let own = format!("frame-ancestors {}", d.origin.to_str().unwrap_or(""));
    let policy = text(res.headers(), header::CONTENT_SECURITY_POLICY).filter(|p| p.contains(&own)).and_then(|p| HeaderValue::from_str(&p.replace(&own, WINDOWS)).ok());
    if let Some(p) = policy {
        res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, p);
    }
    res
}

/// What plugins' pages share comes from the computer they do.
async fn kit(State(d): AtDoor, req: Request) -> Response {
    #[cfg(feature = "android")]
    if d.current.lock().as_deref() == Some(here::HERE) {
        return here::kit(req.uri().path().strip_prefix("/curio/ui/").unwrap_or(""));
    }
    let link = d.current.lock().as_ref().and_then(|c| d.links.lock().get(c).cloned());
    let Some(link) = link else { return StatusCode::NOT_FOUND.into_response() };
    let path = req.uri().path_and_query().map_or("", |p| p.as_str()).to_string();
    through(&d, &link, path, req, None).await
}

/// The bytes from `from` up to `to` of a file of this computer; `409` once the file changed.
async fn own_file(State(d): AtDoor, Path((secret, batch, n, from, to)): Path<(String, String, usize, u64, u64)>) -> Response {
    let files = d.files.lock().get(&batch).cloned();
    let (Some(files), true) = (files.filter(|f| n < f.len()), same(&secret, &d.secret)) else { return StatusCode::NOT_FOUND.into_response() };
    if to.saturating_sub(from) > OWN_MOST {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match tokio::task::spawn_blocking(move || files[n].read(from, to)).await {
        Ok(Ok(Some(bytes))) => ([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-store")], bytes).into_response(),
        Ok(Ok(None)) => StatusCode::CONFLICT.into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The window is done with the files of a drop or paste.
async fn let_go(State(d): AtDoor, Path((secret, batch)): Path<(String, String)>) -> StatusCode {
    if same(&secret, &d.secret) {
        d.files.lock().remove(&batch);
    }
    StatusCode::NO_CONTENT
}

fn refuse(e: &ApiError) -> Response {
    (StatusCode::BAD_GATEWAY, Json(e)).into_response()
}

/// Passes a request on to the computer and its answer back. What only reads, or never left, is asked once more after the computer was looked for again; without it the library's copy answers, when there is one (`of`).
async fn through(d: &Rooms, link: &Arc<Link>, path: String, req: Request, of: Option<Asked>) -> Response {
    let websocket = wants_websocket(req.headers());
    let (mut asked, body) = req.into_parts();
    let mut from_window = asked.extensions.remove::<OnUpgrade>().filter(|_| websocket);
    let small = text(&asked.headers, header::CONTENT_LENGTH).map_or(!asked.headers.contains_key(header::TRANSFER_ENCODING), |n| n.parse().is_ok_and(|n: usize| n <= KEPT_BODY));
    let (kept, mut streamed) = if small {
        let Ok(b) = axum::body::to_bytes(body, KEPT_BODY).await else { return StatusCode::BAD_REQUEST.into_response() };
        (b, None)
    } else {
        (Bytes::new(), Some(body))
    };
    let token = link.computer.lock().token.clone();
    let opening = match &of {
        Some(of) => Opening::of(&of.place, &asked.method, &of.what, asked.uri.query()).await,
        None => None,
    };
    let of = of.filter(|of| small && Replica::of(&of.place).state().is_some());
    for again in [small, false] {
        let found = if of.is_some() { link.reach_soon().await } else { link.reach().await };
        let at = match found {
            Ok(at) => at,
            Err(e) => {
                let Some((copy, back)) = d.instead(link, of.as_ref(), &e).await else { return refuse(&e) };
                if let Some(u) = from_window.take() {
                    asked.extensions.insert(u);
                }
                return copy.answer(of.as_ref().map_or("", |o| &o.what), Request::from_parts(asked, Body::from(kept)), back).await;
            }
        };
        let body = streamed.take().unwrap_or_else(|| Body::from(kept.clone()));
        let Ok(mut onward) = Request::builder().method(asked.method.clone()).uri(format!("{at}{path}")).body(body) else { return StatusCode::BAD_REQUEST.into_response() };
        let h = onward.headers_mut();
        for (name, value) in &asked.headers {
            // where the window's page is says nothing there
            if !NOT_PASSED.contains(name) && name != header::ORIGIN && name != header::REFERER {
                h.append(name.clone(), value.clone());
            }
        }
        if !small {
            if let Some(n) = asked.headers.get(header::CONTENT_LENGTH) {
                h.insert(header::CONTENT_LENGTH, n.clone());
            }
        }
        if websocket {
            h.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
            h.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
        }
        let Ok(bearer) = HeaderValue::from_str(&format!("Bearer {token}")) else { return StatusCode::BAD_REQUEST.into_response() };
        h.insert(header::AUTHORIZATION, bearer);
        h.insert(DOOR, d.origin.clone());
        if let Some(o) = &opening {
            o.ask(h);
        }
        match link.client.request(onward).await {
            // said here, since only this end knows the computer by its name
            Ok(res) if res.status() == StatusCode::UNAUTHORIZED => return (StatusCode::UNAUTHORIZED, Json(signed_out(&link.name()))).into_response(),
            Ok(res) => {
                if let (Some(o), StatusCode::NOT_MODIFIED) = (&opening, res.status()) {
                    if let Some(here) = o.same(res.headers(), &asked.headers).await {
                        return here;
                    }
                }
                let res = back(res, from_window.take(), link.over.clone());
                return match opening {
                    Some(o) => o.keep(link, &d.later, res),
                    None => res,
                };
            }
            Err(e) => {
                link.lost(&at);
                if !(again && (e.is_connect() || asked.method.is_safe() || of.as_ref().is_some_and(Asked::repeats))) {
                    return refuse(&unsent(&e, &link.name()));
                }
            }
        }
    }
    StatusCode::BAD_GATEWAY.into_response()
}

fn unsent(e: &SendError, computer: &str) -> ApiError {
    if e.is_connect() {
        return if wrong_certificate(e) { Unfound::Certificate } else { Unfound::Silent }.about(computer);
    }
    said("unreachable", "errors.network.lost", json!({"computer": computer}), format!("Lost the connection to {computer}. The last action may have been applied."))
}
