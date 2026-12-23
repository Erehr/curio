//! What a process of the server offers the engine: the one that answers devices holds no library, each of the others holds one.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use parking_lot::Mutex;

use crate::core::api::{self, events::Hub as Events, Activity, LibraryChange};
use crate::core::config::{self, load_config};
use crate::core::db::Db;
use crate::core::library::control::{self, Holds};
use crate::core::library::instance::{self, Holder, InstanceLock};
use crate::core::library::Library;
use crate::core::model::mime_for_ext;
use crate::core::remote::feed::Feed;
use crate::core::remote::router::Hub;
use crate::core::remote::service::Shares;
use crate::core::remote::sharing;
use crate::core::session::Session;
use crate::core::system::app_dirs::data_dir;

type R<T> = Result<T, String>;

/// The window's files by their paths in the bundle.
static WEB: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/web.rs"));

pub(super) struct Server {
    pub(super) session: Session,
    pub(super) instance: Mutex<Option<InstanceLock>>,
    pub(super) me: Mutex<Holder>,
    pub(super) activity: Activity,
    pub(super) events: Arc<Events>,
    pub(super) feed: Feed,
    service: Mutex<Option<u16>>,
    ending: AtomicBool,
    /// The processes this one started for libraries, while they run.
    pub(super) holders: Arc<Mutex<HashSet<u32>>>,
    /// Told when the process is to end.
    stop: (Sender<()>, Receiver<()>),
    /// It stays to read what the processes it starts write to stderr; otherwise they write to `curio.log`.
    stays: bool,
}

/// The program as it was started: once an update has replaced it, Linux names the running one "… (deleted)".
fn program() -> R<&'static Path> {
    static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().ok()).as_deref().ok_or_else(|| "The program's own path can't be read".into())
}

impl Server {
    pub(super) fn new(stays: bool) -> Arc<Server> {
        let _ = program();
        Arc::new(Server {
            session: Session::default(),
            instance: Mutex::new(None),
            me: Mutex::new(Holder { pid: std::process::id(), token: control::new_token(), background: true, ..Default::default() }),
            activity: Activity::default(),
            events: Default::default(),
            feed: Feed::default(),
            service: Mutex::new(None),
            ending: AtomicBool::new(false),
            holders: Default::default(),
            stop: crossbeam_channel::bounded(1),
            stays,
        })
    }

    /// Waits until the process is told to end, at most `limit`; true once it was.
    pub(super) fn told_to_end(&self, limit: Duration) -> bool {
        self.stop.1.recv_timeout(limit).is_ok()
    }

    /// Ends the process when its service manager, its container or Ctrl+C asks for it.
    pub(super) fn end_on_signals(self: &Arc<Server>) {
        let server = self.clone();
        let _ = std::thread::Builder::new().name("signals".into()).spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            runtime.block_on(asked_to_end());
            server.quit();
        });
    }

    /// Saves what is queued and lets the library go.
    pub(super) fn close(&self) {
        self.ending.store(true, Ordering::Relaxed);
        if let Some(lib) = self.session.lib.lock().take() {
            lib.shutdown();
        }
        self.feed.end();
        self.instance.lock().take();
    }

    /// Whether the drive went away that the library was opened on.
    pub(super) fn drive_lost(&self) -> bool {
        let check = self.instance.lock().as_ref().map(instance::InstanceLock::drive_check);
        check.is_some_and(|c| c.lost())
    }

    /// Lets go a library that nothing asked for since `quiet` and that has nothing to do.
    pub(super) fn close_unused(&self, quiet: Duration) -> bool {
        let unused = control::unused(&self.session, &self.activity, quiet);
        if unused {
            self.close();
        }
        unused
    }
}

#[cfg(unix)]
async fn asked_to_end() {
    use tokio::signal::unix::{signal, SignalKind};
    let (Ok(mut term), Ok(mut hup)) = (signal(SignalKind::terminate()), signal(SignalKind::hangup())) else { return std::future::pending().await };
    tokio::select! {
        _ = term.recv() => {}
        _ = hup.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}

#[cfg(windows)]
async fn asked_to_end() {
    use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};
    let (Ok(mut pause), Ok(mut close), Ok(mut shutdown)) = (ctrl_break(), ctrl_close(), ctrl_shutdown()) else { return std::future::pending().await };
    tokio::select! {
        _ = pause.recv() => {}
        _ = close.recv() => {}
        _ = shutdown.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}

impl api::Host for Server {
    fn library(&self) -> Option<PathBuf> {
        self.session.db_path.read().as_ref().and_then(|p| p.parent()).map(Path::to_path_buf)
    }

    fn me(&self) -> Holder {
        self.me.lock().clone()
    }

    fn read(&self, f: &mut dyn FnMut(&Db)) -> R<()> {
        self.session.read(|db| {
            f(db);
            Ok(())
        })
    }

    fn with_library(&self, f: &mut dyn FnMut(&Library)) -> R<()> {
        self.session.with_lib(|lib| {
            f(lib);
            Ok(())
        })
    }

    fn selection(&self) -> Vec<i64> {
        vec![]
    }

    fn recent_folders(&self) -> Vec<i64> {
        vec![]
    }

    fn config(&self) -> api::ApiConfig {
        load_config().for_api()
    }

    fn change_library(&self, change: LibraryChange) -> R<PathBuf> {
        match &change {
            LibraryChange::Open(_) => return Err("A server has no windows".into()),
            LibraryChange::Rename(library, _) | LibraryChange::Forget(library) if instance::holder(library).is_some() && !instance::release(library, false) => {
                return Err(format!("{} is in use. Try again once nothing runs in it.", instance::library_name(library)));
            }
            _ => {}
        }
        let out = config::change_list(|cfg| cfg.change_library(change))?.0;
        super::share_all()?;
        Ok(out)
    }

    fn activity(&self) -> Option<&Activity> {
        Some(&self.activity)
    }

    fn events(&self) -> Option<Arc<Events>> {
        Some(self.events.clone())
    }

    fn windows(&self) -> bool {
        false
    }

    fn start_holder(&self, library: &Path) -> R<()> {
        // `serve` opens it by itself; one opened here would write to another log and end when idle
        if !self.stays && is_served() {
            return Ok(());
        }
        let failed = |e: std::io::Error| format!("Couldn't open {}: {e}", instance::library_name(library));
        let mut hold = Command::new(program()?);
        hold.arg("hold").arg("--library").arg(library).arg("--data").arg(data_dir()).stdin(Stdio::null()).stdout(Stdio::null());
        if !self.stays {
            hold.stderr(std::fs::OpenOptions::new().create(true).append(true).open(data_dir().join("curio.log")).map_err(failed)?);
            // Ctrl+C in the terminal is for the command that started it
            #[cfg(unix)]
            std::os::unix::process::CommandExt::process_group(&mut hold, 0);
        }
        let mut child = hold.spawn().map_err(failed)?;
        let holders = self.holders.clone();
        holders.lock().insert(child.id());
        std::thread::spawn(move || {
            let _ = child.wait();
            holders.lock().remove(&child.id());
        });
        Ok(())
    }
}

impl Shares for Server {
    fn session(&self) -> &Session {
        &self.session
    }

    fn feed(&self) -> &Feed {
        &self.feed
    }
}

impl Holds for Server {
    fn service_port(&self) -> &Mutex<Option<u16>> {
        &self.service
    }

    fn ending(&self) -> bool {
        self.ending.load(Ordering::Relaxed)
    }

    fn release(&self) -> bool {
        self.close_unused(Duration::ZERO)
    }

    fn quit(&self) {
        let _ = self.stop.0.try_send(());
    }
}

impl Hub for Server {
    fn web_file(&self, path: &str) -> Option<(Vec<u8>, String)> {
        let (_, bytes) = WEB.iter().find(|(name, _)| *name == path)?;
        let mime = match path.rsplit('.').next().unwrap_or("") {
            "html" => "text/html; charset=utf-8",
            "js" | "mjs" => "text/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "webmanifest" => "application/manifest+json",
            "wasm" => "application/wasm",
            ext => mime_for_ext(ext),
        };
        Some((bytes.to_vec(), mime.into()))
    }
}

/// Whether some process answers devices for this data folder: it holds `sharing.lock` as long as it does.
pub(super) fn is_served() -> bool {
    std::fs::OpenOptions::new().write(true).open(sharing::lock_path()).is_ok_and(|f| f.try_lock().is_err())
}
