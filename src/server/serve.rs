//! The two processes that run all the time: `serve` answers devices and keeps every library open in a `hold` of its own, so folders are watched, backups are made and downloads go on while no device looks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::core::api;
use crate::core::config::{self, load_config};
use crate::core::library::control;
use crate::core::library::instance::{self, Holder};
use crate::core::model::set_installation_id;
use crate::core::remote::router::Sharer;
use crate::core::remote::sharing::{self, clean_address};
use crate::core::remote::tls;
use crate::core::session::page_work::PageWork;
use crate::core::system::{logging, net};
use crate::server::host::{is_served, Server};
use crate::server::{Given, R};

pub(super) const OPTIONS: [&str; 7] = ["network", "address", "proxy", "port", "name", "cache", "link-previews"];

/// How often `serve` looks whether it still answers and whether every library is still open.
const CHECK: Duration = Duration::from_secs(1);
/// How long a start waits for the server it replaces to let go.
const TAKE_OVER: Duration = Duration::from_secs(10);
/// The longest pause before a library that keeps failing to open is tried again.
const LONGEST_PAUSE: Duration = Duration::from_secs(300);
/// A library open this long is taken as working.
const STEADY: Duration = Duration::from_secs(60);
/// How long the libraries have to save what they are doing at the end.
const CLOSING: Duration = Duration::from_secs(25);

/// Takes the options as the whole of the settings they stand for: one left out is as it was before it was ever given.
fn apply(given: &Given) -> R<()> {
    let port = given.option("port").map(|p| p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| format!("{p} isn't a port"))).transpose()?;
    let address = given.option("address").map(|a| clean_address(&a)).transpose()?.unwrap_or_default();
    let proxies: Vec<String> = given.option("proxy").unwrap_or_default().split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
    if let Some(wrong) = proxies.iter().find(|p| net::Range::parse(p).is_none()) {
        return Err(format!("--proxy: {wrong} isn't an address or a range of them, such as 172.16.0.0/12"));
    }
    let cache = given.option("cache").map(|c| std::path::absolute(&c).map_err(|e| format!("{c}: {e}"))).transpose()?;
    config::try_update_config(|cfg| {
        let previews = given.switch("link-previews");
        let changed = cfg.cache_dir != cache || cfg.link_previews != previews;
        (cfg.cache_dir, cfg.link_previews) = (cache, previews);
        Ok(((), changed))
    })?;
    sharing::change(|s| {
        s.on = true;
        s.network = given.switch("network");
        s.name = given.option("name").unwrap_or_default().trim().chars().take(80).collect();
        (s.port, s.address, s.proxies) = (port, address, proxies);
        Ok(())
    })?;
    super::share_all()
}

pub(super) fn serve(given: &Given, data: &Path) -> R<i32> {
    logging::to_stderr("");
    logging::log_panics();
    std::fs::create_dir_all(data).map_err(|e| format!("The data folder {} can't be made: {e}", data.display()))?;
    set_installation_id(config::ensure_installation_id());
    let server = Server::new(true);
    server.end_on_signals();
    let sharer = Sharer::default();
    let started = Instant::now();
    // the one still running reads the settings again, so they are left alone until it has ended
    while is_served() {
        if started.elapsed() > TAKE_OVER {
            return Err(format!("Another curio-server already answers for {}", data.display()));
        }
        if server.told_to_end(Duration::from_millis(500)) {
            return Ok(0);
        }
    }
    apply(given)?;
    loop {
        sharer.keep(|| server.clone());
        if sharer.serving() {
            break;
        }
        if started.elapsed() > TAKE_OVER {
            return Err(sharer.problem().map_or_else(|| format!("Another curio-server already answers for {}", data.display()), |e| format!("Port {} can't be used: {e}", sharing::load().port())));
        }
        if server.told_to_end(Duration::from_millis(500)) {
            return Ok(0);
        }
    }
    let s = sharing::load();
    logging::info(&format!("curio-server {} answers at {}", env!("CURIO_VERSION"), s.addresses().join(", ")));
    logging::info(&format!("fingerprint {}", s.fingerprint().map(|f| tls::spoken(&f)).unwrap_or_default()));
    if !s.network && s.address.is_empty() {
        logging::info("only this computer can connect: start with --network for the home network, or with --address for a proxy or VPN");
    }
    if load_config().libraries.is_empty() {
        logging::info("no library yet: add one with curio-server add-library");
    }
    let mut kept: HashMap<PathBuf, Kept> = HashMap::new();
    while !server.told_to_end(if kept.is_empty() { Duration::ZERO } else { CHECK }) {
        sharer.keep(|| server.clone());
        let libraries = load_config().libraries;
        kept.retain(|path, _| libraries.contains(path));
        for path in libraries {
            kept.entry(path.clone()).or_default().look(&server, path);
        }
        if kept.is_empty() && server.told_to_end(CHECK) {
            break;
        }
    }
    logging::info("stopping");
    sharer.stop();
    end_holders(&server);
    logging::info("stopped");
    Ok(0)
}

/// One library as `serve` keeps it open.
struct Kept {
    next: Instant,
    pause: Duration,
    open_since: Option<Instant>,
    /// It was said that the folder isn't there.
    missing: bool,
}

impl Default for Kept {
    fn default() -> Self {
        Kept { next: Instant::now(), pause: CHECK, open_since: None, missing: false }
    }
}

impl Kept {
    fn look(&mut self, server: &Arc<Server>, path: PathBuf) {
        if instance::holder(&path).is_some() {
            if self.open_since.get_or_insert_with(Instant::now).elapsed() > STEADY {
                self.pause = CHECK;
            }
            return;
        }
        self.open_since = None;
        let there = instance::is_library(&path);
        if !there && !self.missing {
            logging::warn(&format!("{} isn't at {}; it opens once it is there", instance::library_name(&path), path.display()));
        }
        self.missing = !there;
        if !there || Instant::now() < self.next {
            return;
        }
        self.next = Instant::now() + self.pause;
        self.pause = (self.pause * 2).min(LONGEST_PAUSE);
        let server = server.clone();
        // a large library takes its time, and the others don't wait for it
        std::thread::spawn(move || {
            if let Err(e) = api::holder_of(&*server, &path) {
                logging::error(&e.message);
            }
        });
    }
}

/// Has every process holding a library for the server save and end, also one left by a server that crashed; what a device was sending goes on after the next start.
fn end_holders(server: &Server) {
    let held: Vec<(PathBuf, Holder)> = load_config().libraries.into_iter().filter_map(|l| instance::holder(&l).filter(|h| h.background).map(|h| (l, h))).collect();
    for (_, h) in &held {
        let _ = instance::tell_quick(h, "quit", &serde_json::json!({}));
    }
    // one only just starting has no channel yet
    #[cfg(unix)]
    for pid in server.holders.lock().iter().filter(|pid| !held.iter().any(|(_, h)| h.pid == **pid)) {
        unsafe { libc::kill(*pid as i32, libc::SIGTERM) };
    }
    let runs = || !server.holders.lock().is_empty() || held.iter().any(|(l, h)| instance::holder(l).is_some_and(|now| now.pid == h.pid));
    let started = Instant::now();
    while started.elapsed() < CLOSING && runs() {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Holds one library until told to end, or until nobody needs it when no `serve` runs.
pub(super) fn hold(library: &Path) -> R<i32> {
    let name = instance::library_name(library);
    logging::to_stderr(&name);
    logging::log_panics();
    set_installation_id(config::ensure_installation_id());
    crate::core::thumbs::links::set_link_previews(load_config().link_previews);
    let server = Server::new(true);
    server.end_on_signals();
    let token = server.me.lock().token.clone();
    let port = control::start(server.clone(), token).ok_or("No port on this computer can be used")?;
    server.me.lock().port = port;
    let pages = Arc::new(PageWork::start(server.clone()));
    let hears = pages.clone();
    let _ = server.held.hears.set(Box::new(move |ev| hears.hear(ev)));
    if let Err(e) = server.held.open(library, false, |id| super::enlist(library, id, false)) {
        logging::error(&format!("couldn't be opened: {e}"));
        return Ok(1);
    }
    if let Err(e) = api::programs::start(server.clone()) {
        logging::warn(&format!("plugin programs get no API address: {e}"));
    }
    pages.look();
    logging::info("open");
    let mut lost = false;
    while !server.told_to_end(CHECK) {
        if !is_served() && server.close_unused(control::IDLE) {
            break;
        }
        // nothing open on it survives that; `serve` opens the library anew once it is there
        let before = std::mem::replace(&mut lost, server.drive_lost());
        if before && lost {
            logging::warn("its drive went away");
            break;
        }
    }
    server.close();
    logging::info("closed");
    Ok(0)
}
