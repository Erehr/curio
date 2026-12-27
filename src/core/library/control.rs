//! What a process holding a library does for Curio's other processes: they reach it on a private loopback port, with the token kept in the library folder (`instance`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{json, Value};

use crate::core::api::tokens::same;
use crate::core::api::{self, ApiError};
use crate::core::import::transfer::{Delivered, TransferPackage};
use crate::core::library::changes::{Changed, Parts};
use crate::core::library::{edits, ImportState};
use crate::core::remote::service::{self, Shares};
use crate::core::session::Session;
use crate::core::store::OnClash;
use crate::core::system::logging;

type R<T> = Result<T, String>;

const MAX_BODY: u64 = 64 << 20;
/// A background holder with nothing to do ends after this long.
pub(crate) const IDLE: Duration = Duration::from_secs(60);
/// How long a call waits for the library to finish opening.
const OPENING_WAIT: Duration = Duration::from_secs(30);

/// A process that can hold a library, as the others see it.
pub(crate) trait Holds: Shares {
    /// The port its library is answered on to other devices, once one asked (`service`).
    fn service_port(&self) -> &Mutex<Option<u16>>;
    /// It has claimed a library and is still opening it.
    fn opening(&self) -> bool {
        self.me().background
    }
    /// It is giving its library up and answers nothing more.
    fn ending(&self) -> bool;
    /// Gives its library up if it holds it for others only and nothing runs; the process is then to end.
    fn release(&self) -> bool;
    fn quit(&self);
    /// Brings its window forward, or opens one.
    fn show(&self) {}
    /// Another process changed something this one's windows show.
    fn changed_elsewhere(&self, _event: &Value) {}
}

/// The control channel carries API calls with any permission, so its token must not be guessable.
pub(crate) fn new_token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// Whether the open library can be let go: nothing asked for it for `quiet`, and nothing runs in it.
pub(crate) fn unused(s: &Session, activity: &api::Activity, quiet: Duration) -> bool {
    if !activity.idle_for().is_some_and(|d| d >= quiet) {
        return false;
    }
    let busy = s.lib.lock().as_ref().is_some_and(|l| l.busy().is_some() || l.thumbs_pending() > 0 || l.import_state().is_some() || l.downloading());
    // a job's result stays here for whoever asked for it; a library wanted elsewhere is let go once nothing runs
    let jobs = if quiet.is_zero() { !api::jobs::running().is_empty() } else { !api::jobs::list(None).is_empty() };
    !busy && !jobs
}

/// Files handed over by another window, the API or the command line, linked where they are.
pub(crate) fn add_files(s: &Session, paths: Vec<PathBuf>, how: &'static str) -> R<()> {
    s.with_lib(|lib| edits::add_paths(lib, paths, false, false, false, None, OnClash::Keep, None, None, None, how))
}

fn read_json(req: &mut tiny_http::Request) -> Result<Value, ()> {
    if req.body_length().is_some_and(|n| n as u64 > MAX_BODY) {
        return Err(());
    }
    let mut body = String::new();
    let n = std::io::Read::read_to_string(&mut std::io::Read::take(req.as_reader(), MAX_BODY + 1), &mut body).map_err(|_| ())?;
    if n as u64 > MAX_BODY {
        return Err(());
    }
    Ok(serde_json::from_str(&body).unwrap_or_default())
}

/// Starts answering and gives the port. Loopback only; requests must carry the token this process writes into the library folder.
pub(crate) fn start(host: Arc<dyn Holds>, token: String) -> Option<u16> {
    let server = tiny_http::Server::http("127.0.0.1:0").ok()?;
    let port = server.server_addr().to_ip().map(|a| a.port())?;
    let answering = std::thread::Builder::new().name("control".into()).spawn(move || {
        for mut req in server.incoming_requests() {
            let authorised = req.headers().iter().any(|h| h.field.equiv("X-Curio-Token") && same(h.value.as_str(), &token));
            let refused = if !authorised { Some(403) } else { host.ending().then_some(503) };
            if refused.is_none() && req.url() == "/quit" {
                let _ = req.respond(tiny_http::Response::from_string("{}"));
                host.quit();
                return;
            }
            let host = host.clone();
            // refusals too: answering waits for the rest of a body, which may never come
            std::thread::spawn(move || {
                if let Some(status) = refused {
                    let _ = req.respond(tiny_http::Response::empty(status));
                    return;
                }
                let route = req.url().to_string();
                let Ok(v) = read_json(&mut req) else {
                    let _ = req.respond(tiny_http::Response::empty(413));
                    return;
                };
                // the router gathers this library's events for the API's subscribers
                if route == "/events" {
                    if let Some(hub) = host.events() {
                        api::events::serve_lines(&hub, &v, req);
                    }
                    return;
                }
                let reply = answer(&host, &route, &v);
                let released = route == "/release" && reply["released"] == true;
                let _ = req.respond(tiny_http::Response::from_string(reply.to_string()));
                if released {
                    host.quit();
                }
            });
        }
    });
    answering.ok().map(|_| port)
}

/// A process can be reached before its library has finished opening, which takes a while for a large one or on a slow disk.
fn wait_open(host: &Arc<dyn Holds>) {
    let asked = Instant::now();
    while host.opening() && host.library().is_none() && !host.ending() && asked.elapsed() < OPENING_WAIT {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn answer(host: &Arc<dyn Holds>, route: &str, v: &Value) -> Value {
    if matches!(route, "/api" | "/transfer" | "/add") {
        wait_open(host);
    }
    match route {
        "/api" => return api::answer_forwarded(&**host, v),
        // a question for a person that the process on the API's port has no window to ask
        "/ask" => {
            return match (v["op"] == "pair.ask").then(|| host.window("pair.ask", v["args"].clone(), true)).flatten() {
                Some(Ok(ok)) => json!({ "ok": ok }),
                Some(Err(e)) => json!({ "error": e }),
                None => json!({ "error": ApiError::new("no_window", "This process has no window") }),
            }
        }
        "/transfer" => {
            return match serde_json::from_value::<TransferPackage>(v.clone()) {
                Ok(pkg) => match receive(host.session(), pkg) {
                    Ok(got) => {
                        let mut v = serde_json::to_value(got).unwrap_or_default();
                        v["ok"] = json!(true);
                        v
                    }
                    Err(e) => json!({ "ok": false, "error": e }),
                },
                Err(e) => json!({ "ok": false, "error": format!("invalid transfer payload: {e}") }),
            }
        }
        // where this library is answered to other devices
        "/service" => {
            let mut port = host.service_port().lock();
            if port.is_none() {
                *port = service::start(host.clone()).inspect_err(|e| logging::error(&format!("couldn't answer other devices: {e}"))).ok();
            }
            // the one it has open, which may still be another than the one it holds
            let open = host.session().with_lib(|l| Ok(json!({ "id": l.ctx.library_id, "path": l.paths().root }))).ok();
            return json!({ "port": *port, "open": open });
        }
        "/release" => {
            let released = host.release();
            if !released && v["show"] == true {
                host.show();
            }
            return json!({ "released": released });
        }
        "/focus" => host.show(),
        "/event" => host.changed_elsewhere(v),
        "/add" => {
            let paths = v["paths"].as_array().map(|a| a.iter().filter_map(|p| p.as_str().map(PathBuf::from)).collect()).unwrap_or_default();
            if let Err(e) = add_files(host.session(), paths, if v["how"] == "api" { "api" } else { "window" }) {
                logging::error(&e);
            }
        }
        _ => {}
    }
    json!({})
}

/// Takes in items another library hands over, on the scanner thread, and answers once every file is copied (and verified when requested) and committed.
fn receive(s: &Session, pkg: TransferPackage) -> R<Delivered> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    s.with_lib(|lib| {
        let style = lib.settings().name_suffix;
        let lp = lib.paths().clone();
        lib.job(move |db, ctx| {
            let opts = ctx.scan_options();
            let started = chrono::Utc::now().timestamp_millis();
            let how: &'static str = if pkg.how == "api" { "api" } else { "window" };
            let progress = |done: usize, total: usize, name: &str| {
                *ctx.import.lock() = Some(ImportState { done, total, name: name.to_string(), started, watch_id: None, phase: None });
            };
            let res = crate::core::import::transfer::receive_transfer(db, &lp, &pkg, style, &opts, &progress, &ctx.cancel);
            *ctx.import.lock() = None;
            match res {
                Ok(got) => {
                    let mut ch = if got.ids.is_empty() { Changed::default() } else { Changed::added(&got.ids, how) };
                    if got.delivered.folders > 0 || got.covers_changed {
                        ch = ch.with(Parts::FOLDERS);
                    }
                    if !got.ids.is_empty() {
                        ch = ch.with(Parts::TAGS);
                        ctx.thumbs_wanted.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    let _ = tx.send(Ok(got.delivered));
                    Ok(ch)
                }
                Err(e) => {
                    let _ = tx.send(Err(e.clone()));
                    Err(e)
                }
            }
        });
        Ok(())
    })?;
    rx.recv().map_err(|_| "The receiving library closed before the transfer finished".to_string())?
}
