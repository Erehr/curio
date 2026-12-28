//! What a front end holds of the library it shows: the open `Library`, a pool of read connections and the library's folders, with the reads and media answers every window needs.
//! The Tauri shell holds one; nothing here knows how the answers reach a window.

#[macro_use]
pub(crate) mod calls;
pub(crate) mod downloaders;
pub(crate) mod events;
#[cfg(any(feature = "android", feature = "server"))]
pub(crate) mod holding;
pub(crate) mod media;
pub(crate) mod owner;
#[cfg(any(feature = "desktop", feature = "server"))]
pub(crate) mod page_work;
pub(crate) mod pages;
#[cfg(any(feature = "desktop", feature = "android"))]
pub(crate) mod plugin_zip;
pub(crate) mod plugins;
pub(crate) mod reads;
pub(crate) mod routes;

use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::{Mutex, RwLock};

use crate::core::api::MEANWHILE;
use crate::core::db::{CopyFiles, Db};
use crate::core::library::changes::Changed;
use crate::core::library::writer::reply_within;
use crate::core::library::{Library, Openings};

/// What every call here fails with when no library is open.
pub(crate) const NO_LIBRARY: &str = "No library is open";

/// Read connections kept for reuse; more are opened when needed and closed after.
const READ_POOL: usize = 12;

/// A read connection opening this slowly is written to the log.
const SLOW_OPEN_MS: u128 = 200;

/// How long `write_answered` waits for the writer's turn.
const ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Default)]
pub struct Session {
    pub(crate) lib: Mutex<Option<Library>>,
    pub(crate) readers: Mutex<Vec<Db>>,
    pub(crate) db_path: RwLock<Option<PathBuf>>,
    /// Set where this shows a copy of another computer's library (`remote::away`). No library is open then, and nothing is written.
    pub(crate) copy: RwLock<Option<Arc<CopyFiles>>>,
    pub(crate) thumbs_dir: RwLock<Option<PathBuf>>,
    pub(crate) artwork_dir: RwLock<Option<PathBuf>>,
    pub(crate) tmp_dir: RwLock<Option<PathBuf>>,
    pub(crate) previews_dir: RwLock<Option<PathBuf>>,
    pub(crate) handlers: RwLock<Vec<crate::core::thumbs::ExternalHandler>>,
    /// Counts library switches, so work started for one library drops its answer once another is open.
    pub(crate) lib_gen: Mutex<u64>,
    /// The addresses made for plugins' pages.
    pub(crate) pages: pages::Addresses,
    /// Held while one of the library's settings files is read and changed.
    pub(crate) library_files: Mutex<()>,
}

impl Session {
    /// The open library's id, once it has one.
    pub(crate) fn library_id(&self) -> Option<String> {
        self.lib.lock().as_ref().map(|l| l.ctx.library_id.clone()).filter(|i| !i.is_empty())
    }

    pub(crate) fn with_lib<T>(&self, f: impl FnOnce(&Library) -> Result<T, String>) -> Result<T, String> {
        let g = self.lib.lock();
        let lib = g.as_ref().ok_or(NO_LIBRARY)?;
        f(lib)
    }

    /// `with_lib` for what goes on with something read a while ago, when that library had this `opening`: another one opened meanwhile has other items under the same numbers.
    pub(crate) fn with_same_lib<T>(&self, opening: &str, f: impl FnOnce(&Library) -> Result<T, String>) -> Result<T, String> {
        let lib = self.lib.lock();
        lib.as_ref().filter(|lib| lib.ctx.opening() == opening).map_or(Err(MEANWHILE.into()), f)
    }

    /// Run a read on a pooled connection, which keeps a window's reads off the writer.
    pub(crate) fn read<T>(&self, f: impl FnOnce(&Db) -> Result<T, String>) -> Result<T, String> {
        let db = match self.readers.lock().pop() {
            Some(d) => d,
            None => {
                // both at one moment, or a copy could be opened as a library
                let (p, copy) = {
                    let path = self.db_path.read();
                    (path.clone().ok_or(NO_LIBRARY)?, self.copy.read().clone())
                };
                let t = std::time::Instant::now();
                let db = copy.map_or_else(|| Db::open(&p), |c| Db::open_copy(&p, c))?;
                if t.elapsed().as_millis() > SLOW_OPEN_MS {
                    crate::core::system::logging::info(&format!("opening a reading connection took {} ms", t.elapsed().as_millis()));
                }
                db
            }
        };
        let out = f(&db);
        let mut pool = self.readers.lock();
        if pool.len() < READ_POOL && self.db_path.read().as_deref() == Some(db.path.as_path()) {
            pool.push(db);
        }
        out
    }

    /// What a page is to say with the ids it has got by now (`library::Ctx::seen`).
    pub(crate) fn seen(&self) -> Option<String> {
        if self.copy.read().is_some() {
            return self.read(|db| Ok(Openings::noted(db).seen(db))).ok()?;
        }
        let ctx = self.with_lib(|l| Ok(l.ctx.clone())).ok()?;
        self.read(|db| Ok(ctx.seen(db))).ok()?
    }

    /// Queue an edit on the writer; its changes reach every window as events.
    pub(crate) fn write(&self, f: impl FnOnce(&mut Db) -> Result<Changed, String> + Send + 'static) -> Result<(), String> {
        self.with_lib(|lib| {
            lib.write(move |db, _| f(db));
            Ok(())
        })
    }

    /// An edit its caller waits for, so one refused reaches it as an error and what was shown at once is put back. One still waiting its turn after a while is said to be queued; its change shows once it is made.
    pub(crate) fn write_answered(&self, f: impl FnOnce(&mut Db) -> Result<Changed, String> + Send + 'static) -> Result<(), String> {
        let rx = self.with_lib(|lib| Ok(lib.write_reply(move |db, _| f(db).map(|c| ((), c)))))?;
        reply_within(&rx, ANSWER_WAIT)
    }

    /// Points the read pool and the media answers at a library being opened.
    pub(crate) fn set_folders(&self, lib: &Library) {
        *self.db_path.write() = Some(lib.paths().db.clone());
        self.readers.lock().clear();
        *self.thumbs_dir.write() = Some(lib.paths().thumbs.clone());
        *self.artwork_dir.write() = Some(lib.paths().artwork.clone());
        *self.tmp_dir.write() = Some(lib.paths().tmp.clone());
        *self.previews_dir.write() = Some(lib.paths().previews.clone());
        *self.handlers.write() = lib.contributions().thumb_handlers.clone();
    }

    /// Points the read pool at a copy of another computer's library, or away from it.
    pub(crate) fn show_copy(&self, shown: Option<(PathBuf, Arc<CopyFiles>)>) {
        let (db, files) = shown.unzip();
        {
            let mut path = self.db_path.write();
            *self.copy.write() = files;
            *path = db;
        }
        self.readers.lock().clear();
    }

    /// Forgets the closed library's folders and read connections.
    pub(crate) fn clear_folders(&self) {
        *self.db_path.write() = None;
        self.readers.lock().clear();
        *self.thumbs_dir.write() = None;
        *self.artwork_dir.write() = None;
        *self.tmp_dir.write() = None;
        *self.previews_dir.write() = None;
        self.handlers.write().clear();
    }

    /// Previews use the plugins' thumbnail handlers as they are now.
    pub(crate) fn refresh_handlers(&self) {
        if let Ok(h) = self.with_lib(|lib| Ok(lib.contributions().thumb_handlers)) {
            *self.handlers.write() = h;
        }
    }
}
