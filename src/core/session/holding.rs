//! The hold of a process on one library that others ask for: a process of the server, or the app for Android. A window on the desktop switches libraries and waits for drives in its own way (`desktop::libraries`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use parking_lot::Mutex;

use crate::core::api::{self, events::Hub as Events, Activity};
use crate::core::config::{load_config_pruned, plugin_dirs};
use crate::core::import::{downloads, notices};
use crate::core::library::instance::{self, Acquired, Holder, InstanceLock};
use crate::core::library::{control, LibEvent, Library};
use crate::core::model::now_ms;
use crate::core::remote::feed::Feed;
use crate::core::session::events::ToWindow;
use crate::core::session::Session;
use crate::core::system::app_dirs::data_dir;
use crate::core::system::{logging, phone};

type R<T> = Result<T, String>;

pub(crate) struct Holding {
    pub(crate) session: Session,
    pub(crate) instance: Mutex<Option<InstanceLock>>,
    pub(crate) me: Mutex<Holder>,
    pub(crate) activity: Activity,
    pub(crate) events: Arc<Events>,
    pub(crate) feed: Feed,
    /// Hears the library's events beside the windows, where a process has something to do with them.
    pub(crate) hears: OnceLock<Box<dyn Fn(&LibEvent) + Send + Sync>>,
}

impl Holding {
    pub(crate) fn new() -> Arc<Holding> {
        Arc::new(Holding {
            session: Session::default(),
            instance: Mutex::new(None),
            me: Mutex::new(Holder { pid: std::process::id(), token: control::new_token(), background: true, ..Default::default() }),
            activity: Activity::default(),
            events: Default::default(),
            feed: Feed::default(),
            hears: OnceLock::new(),
        })
    }

    /// Opens the library in `path`. `enlist` puts its id on this device's list, or says why it can't be there. With `defer_startup` its scans wait for `Library::release_startup`.
    pub(crate) fn open(self: &Arc<Holding>, path: &Path, defer_startup: bool, enlist: impl FnOnce(&str) -> R<()>) -> R<()> {
        let me: Holder = {
            let mut me = self.me.lock();
            me.opened = now_ms();
            me.clone()
        };
        let Acquired::Mine(lock) = instance::acquire(path, &me)? else { return Err("another process holds it".into()) };
        let cfg = load_config_pruned();
        let cache = cfg.cache_dir.clone().or_else(|| phone::thumbnails_for(path));
        let library = Library::open(path, cache.as_deref(), &plugin_dirs(&cfg), cfg.library_ids.contains_key(path), defer_startup)?;
        // a restored backup or another library in the same place has an id of its own
        if let Err(e) = enlist(&library.ctx.library_id) {
            library.shutdown();
            return Err(e);
        }
        for problem in library.problems.iter().chain(&library.warnings) {
            logging::warn(problem);
        }
        *self.instance.lock() = Some(lock);
        self.session.set_folders(&library);
        if let Some(limit) = cfg.max_concurrent_downloads {
            downloads::sync_concurrency(limit);
        }
        // downloads left unfinished go on
        library.downloads(&data_dir(), Some(self.events.clone()));
        let (rx, id) = (library.subscribe(), library.ctx.library_id.clone());
        *self.session.lib.lock() = Some(library);
        let (events, names, windows, told, root) = (self.events.clone(), self.clone(), self.clone(), self.clone(), path.to_path_buf());
        let mut to_window = ToWindow::new(move |event| windows.feed.tell(&event));
        std::thread::Builder::new()
            .name("event-forward".into())
            .spawn(move || {
                api::events::relay(rx, events, id, move |ids| names.session.read(|db| db.uids(ids)).unwrap_or_default(), |ev| {
                    to_window.hear(ev, |_| None);
                    if let (Some(ev), Some(hears)) = (ev, told.hears.get()) {
                        hears(ev);
                    }
                    if let (Some(LibEvent::Changed(c)), true) = (ev, notices::heard()) {
                        if let Ok(Some(n)) = told.session.read(|db| Ok(notices::of_added(db, &root, c))) {
                            notices::post(n);
                        }
                    }
                    true
                })
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Saves what is queued and lets the library go.
    pub(crate) fn close(&self) {
        if let Some(lib) = self.session.lib.lock().take() {
            lib.shutdown();
        }
        self.feed.end();
        self.session.clear_folders();
        self.instance.lock().take();
    }

    /// Whether nothing asked for the library since `quiet` and nothing runs in it.
    pub(crate) fn unused(&self, quiet: Duration) -> bool {
        control::unused(&self.session, &self.activity, quiet)
    }

    pub(crate) fn path(&self) -> Option<PathBuf> {
        self.session.db_path.read().as_ref().and_then(|p| p.parent()).map(Path::to_path_buf)
    }
}
