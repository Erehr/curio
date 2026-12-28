//! The libraries kept on the phone, held by this process: the one on show, and any that files are put into meanwhile.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::android::api::Front;
use crate::android::libraries::announce_list;
use crate::android::APP;
use crate::core::api::{self, events::Hub as Events, Activity, ApiError, LibraryChange};
use crate::core::config::{self, load_config};
use crate::core::db::{connections, Db};
use crate::core::library::backup::PENDING;
use crate::core::library::instance::{self, Holder};
use crate::core::library::paths::LibraryPaths;
use crate::core::library::changes::Changed;
use crate::core::library::{LibEvent, Library};
use crate::core::model::RootKind;
use crate::core::remote::feed::Feed;
use crate::core::remote::here::{self, Inside};
use crate::core::remote::replica::{no_space, SPARE_SPACE};
use crate::core::remote::service::Shares;
use crate::core::session::holding::Holding;
use crate::core::said::Said;
use crate::core::session::Session;
use crate::core::store::disk::copy_verified;
use crate::core::system::{app_dirs, filesystem, logging, phone, rest};

type R<T> = Result<T, String>;

/// Another name for a build that stands beside the released app, given as it is built.
const OTHER_NAME: Option<&str> = option_env!("CURIO_APP_NAME");
/// The name of the app and of its folder for libraries.
pub(super) const NAME: &str = if let Some(name) = OTHER_NAME { name } else { "Curio" };

/// What other devices know this phone's app by.
pub(super) fn device_name(phone: String) -> String {
    if OTHER_NAME.is_some() { format!("{phone} ({NAME})") } else { phone }
}

/// A library that isn't on show is let go once nothing used it for this long.
const QUIET: Duration = Duration::from_secs(20);
/// How many files of a library that moves are copied at a time.
const COPIERS: usize = 4;
/// How long a call waits for a library that is being opened.
const OPENS: Duration = Duration::from_secs(3);
/// How long a library that closes may take to end what runs in it.
const ENDING: Duration = Duration::from_secs(20);

/// What this process offers the engine, with a library or, for the list of them, without.
pub(super) struct Host(Arc<Holding>);

struct Open {
    id: String,
    path: PathBuf,
    host: Arc<Host>,
    inside: Arc<Inside>,
}

static OPEN: Mutex<Vec<Open>> = Mutex::new(Vec::new());
/// Held while a library opens or closes.
static SWITCHING: Mutex<()> = Mutex::new(());
/// The library on show, which stays open.
static SHOWN: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Where new libraries go unless the person picks a folder. Never the app's own storage, which Android deletes with the app.
pub(super) fn libraries_folder() -> Result<PathBuf, ApiError> {
    let folder = phone::shared_storage().ok_or("The phone's storage isn't there")?.join("Documents").join(NAME);
    let_in(&folder).map(|_| folder)
}

/// The window is on show, or no longer. What the libraries do waits meanwhile.
pub(super) fn seen(shown: bool) {
    rest::shown(shown);
    if shown {
        let open: Vec<Arc<Host>> = OPEN.lock().iter().map(|o| o.host.clone()).collect();
        for host in open {
            let _ = host.session().with_lib(|l| {
                l.wake();
                Ok(())
            });
        }
    }
}

/// Whether Android keeps the app out of the folder of a library on the shared storage.
pub(super) fn closed(path: &Path) -> bool {
    phone::access(path).is_some_and(|a| a != phone::Access::All)
}

/// Fails when Android has to be asked for all files before the folder can be used, which the page does.
pub(super) fn let_in(path: &Path) -> Result<(), ApiError> {
    if !closed(path) {
        return Ok(());
    }
    Err(ApiError::said("storage_access", Said::new("errors.library.closed", serde_json::Value::Null, "Curio has no access to this folder. Allow access to all files.")))
}

/// Has the door and the files on their way find the libraries here.
pub(super) fn begin() {
    here::begin(|id| {
        if let Some(inside) = OPEN.lock().iter().find(|o| o.id == id).map(|o| o.inside.clone()) {
            return Ok(inside);
        }
        let path = path_of(id).ok_or(crate::core::remote::network::GONE)?;
        let_in(&path)?;
        // opening makes one of a folder without a library
        if !instance::is_library(&path) {
            return Err(crate::core::remote::network::GONE.into());
        }
        open(&path)?;
        let inside = OPEN.lock().iter().find(|o| o.id == id).map(|o| o.inside.clone());
        inside.ok_or_else(|| "Another library is there now".into())
    }, web_file);
}

/// A file of the window's. Asked for a name it lacks, the resolver gives index.html.
fn web_file(path: &str) -> Option<Vec<u8>> {
    let files = APP.get()?.asset_resolver();
    let there = files.iter().any(|(name, _)| name.trim_start_matches('/') == path);
    there.then(|| files.get(path.into())).flatten().map(|f| f.bytes)
}

pub(super) fn name_taken(name: &str) -> ApiError {
    ApiError::said("failed", Said::new("errors.library.nameTaken", serde_json::json!({"name": name}), format!("A library named {name} already exists. Choose another name.")))
}

/// The library on the list with this id.
pub(super) fn path_of(id: &str) -> Option<PathBuf> {
    load_config().library_ids.into_iter().find(|(_, known)| known.eq_ignore_ascii_case(id)).map(|(path, _)| path)
}

/// The host of the library in `path`, if it is open.
pub(super) fn at(path: &Path) -> Option<Arc<Host>> {
    OPEN.lock().iter().find(|o| o.path == path).map(|o| o.host.clone())
}

/// The library the page is on, if it is one kept here and open.
pub(super) fn on_show() -> Option<PathBuf> {
    SHOWN.lock().clone().filter(|p| at(p).is_some())
}

/// The host of the library on show, opened again if it was closed for a moment, or one without a library while there is none or its folder is being worked on.
pub(super) fn shown() -> Arc<Host> {
    let path = SHOWN.lock().clone();
    let again = |p: &PathBuf| {
        // the page may be opening it just now; work on its folder takes longer
        if SWITCHING.try_lock_for(OPENS).is_none() || let_in(p).is_err() || !instance::is_library(p) {
            return None;
        }
        open(p).inspect_err(|e| logging::warn(&format!("opening {} again: {}", p.display(), e.message))).ok()?;
        at(p)
    };
    path.and_then(|p| at(&p).or_else(|| again(&p))).unwrap_or_else(|| Arc::new(Host(Holding::new())))
}

/// Opens the library in `path`, a folder made for a new one, and puts it on the list. Answers its id.
pub(super) fn open(path: &Path) -> Result<String, ApiError> {
    let _one = SWITCHING.lock();
    if let Some(id) = OPEN.lock().iter().find(|o| o.path == path).map(|o| o.id.clone()) {
        return Ok(id);
    }
    if let Some(said) = Db::floor_refusal(&path.join("library.db")) {
        return Err(ApiError::said("failed", said));
    }
    let held = Holding::new();
    let mut id = String::new();
    let shown = SHOWN.lock().as_deref() == Some(path);
    held.open(path, shown, |library| {
        id = library.to_ascii_lowercase();
        change_list(|cfg| cfg.change_library(LibraryChange::Add { path: path.to_path_buf(), id: id.clone() })).map(|_| ())
    })?;
    let host = Arc::new(Host(held));
    let inside = Arc::new(Inside::new(host.clone()));
    crate::android::api::follow(&host.0.events);
    OPEN.lock().push(Open { id: id.clone(), path: path.to_path_buf(), host, inside });
    if !shown {
        let path = path.to_path_buf();
        std::thread::spawn(move || close_unused(&path));
    }
    Ok(id)
}

/// The page is on the library in `path` from now on, or on none here. The one before closes once nothing runs in it.
pub(super) fn show(path: Option<&Path>) {
    let before = std::mem::replace(&mut *SHOWN.lock(), path.map(Path::to_path_buf));
    if let Some(before) = before.filter(|b| Some(b.as_path()) != path) {
        std::thread::spawn(move || close_unused(&before));
    }
}

/// Waits until a library that isn't on show is done with, and closes it.
fn close_unused(path: &Path) {
    loop {
        std::thread::sleep(QUIET / 4);
        let _one = SWITCHING.lock();
        let Some(host) = at(path) else { return };
        if SHOWN.lock().as_deref() == Some(path) {
            return;
        }
        if host.0.unused(QUIET) {
            let _ = let_go(path);
            return;
        }
    }
}

/// Closes the library in `path`; the caller holds `SWITCHING`. Answers whether nothing writes to it any more, without which its folder has to stay as it is.
#[must_use]
fn let_go(path: &Path) -> bool {
    let open = {
        let mut all = OPEN.lock();
        all.iter().position(|o| o.path == path).map(|i| all.remove(i))
    };
    if let Some(open) = open {
        open.host.0.close();
    }
    let started = Instant::now();
    loop {
        if connections::ended(&path.join("library.db")) {
            return true;
        }
        if started.elapsed() > ENDING {
            logging::warn(&format!("{} is still at work after it was closed", instance::library_name(path)));
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Closes the library in `path` for work on its folder; the caller holds `SWITCHING`. One in which a job runs that somebody asked for stays open, and goes on with it.
fn bring_to_rest(path: &Path) -> Result<(), ApiError> {
    let at_work = at(path).is_some_and(|h| h.session().with_lib(|l| Ok(l.at_work())).unwrap_or(false));
    if !at_work && let_go(path) {
        return Ok(());
    }
    let name = instance::library_name(path);
    Err(ApiError::said("failed", Said::new("errors.library.unfinished", serde_json::json!({"name": name}), format!("{name} is busy, so nothing was changed. Try again in a moment."))))
}

/// Closes the library in `path`, so that the backup staged for it takes its place as the next request opens it. One that can't be closed goes on without the backup.
pub(super) fn make_way(path: &Path) -> Result<(), ApiError> {
    let _one = SWITCHING.lock();
    bring_to_rest(path).inspect_err(|_| {
        let _ = std::fs::remove_file(path.join(PENDING));
    })
}

/// The one way the list of libraries changes: saved, and the page told when it did.
pub(super) fn change_list<T>(f: impl FnOnce(&mut config::AppConfig) -> R<T>) -> R<T> {
    let (out, changed) = config::change_list(f)?;
    if changed {
        announce_list();
    }
    Ok(out)
}

impl Host {
    pub(super) fn session(&self) -> &Session {
        &self.0.session
    }

    /// What was wrong with the library as it opened, and what to know about it.
    pub(super) fn told(&self) -> (Vec<String>, Vec<String>) {
        self.0.session.with_lib(|l| Ok((l.problems.clone(), l.warnings.clone()))).unwrap_or_default()
    }

    pub(super) fn painted(&self) {
        let _ = self.0.session.with_lib(|l| {
            l.release_startup();
            Ok(())
        });
    }
}

impl api::Host for Host {
    fn library(&self) -> Option<PathBuf> {
        self.0.path()
    }

    /// The library on show has the app's window.
    fn me(&self) -> Holder {
        Holder { background: self.library() != *SHOWN.lock(), ..self.0.me.lock().clone() }
    }

    fn read(&self, f: &mut dyn FnMut(&Db)) -> R<()> {
        self.0.session.read(|db| {
            f(db);
            Ok(())
        })
    }

    fn with_library(&self, f: &mut dyn FnMut(&Library)) -> R<()> {
        self.0.session.with_lib(|lib| {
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
        match change {
            LibraryChange::Open(_) => Err("The page opens a library itself".into()),
            LibraryChange::Rename(ref path, _) => {
                let (from, shown) = (path.clone(), SHOWN.lock().as_ref() == Some(path));
                let thumbnails = thumbnails_of(&from);
                let _one = SWITCHING.lock();
                bring_to_rest(&from).map_err(|e| e.message)?;
                let to = change_list(|cfg| cfg.change_library(change))?;
                take_thumbnails(&thumbnails, &to);
                if shown {
                    *SHOWN.lock() = Some(to.clone());
                }
                Ok(to)
            }
            LibraryChange::Forget(ref path) => {
                let _one = SWITCHING.lock();
                // its files stay, so what it still finishes does no harm
                let _ = let_go(path);
                change_list(|cfg| cfg.change_library(change))
            }
            _ => change_list(|cfg| cfg.change_library(change)),
        }
    }

    fn activity(&self) -> Option<&Activity> {
        Some(&self.0.activity)
    }

    fn events(&self) -> Option<Arc<Events>> {
        Some(self.0.events.clone())
    }

    fn windows(&self) -> bool {
        false
    }

    /// The app's page does what only a window can.
    fn window(&self, op: &str, args: serde_json::Value, ask: bool) -> Option<api::ApiResult> {
        if api::Host::me(self).background { None } else { api::Host::window(&Front::default(), op, args, ask) }
    }

    fn start_holder(&self, library: &Path) -> R<()> {
        Err(format!("Open {} first", instance::library_name(library)))
    }
}

impl Shares for Host {
    fn session(&self) -> &Session {
        &self.0.session
    }

    fn feed(&self) -> &Feed {
        &self.0.feed
    }
}

/// Has the libraries that are open look at their locations on the phone's storage, and waits for them, so that changes which go on meanwhile are one look more. `anew` when the app may do more or less there than before.
pub(super) fn look_again(anew: bool) {
    let open: Vec<Arc<Host>> = OPEN.lock().iter().map(|o| o.host.clone()).collect();
    for host in open {
        let Ok(roots) = host.session().read(|db| db.roots()) else { continue };
        let roots: Vec<i64> = roots.into_iter().filter(|r| r.enabled && phone::access(Path::new(&r.path)).is_some() && !(r.kind == RootKind::Managed && closed(Path::new(&r.path)))).map(|r| r.id).collect();
        if roots.is_empty() {
            continue;
        }
        let looked = host.session().with_lib(|l| {
            if anew {
                l.ctx.send(LibEvent::Changed(Changed::structure()));
            }
            roots.iter().for_each(|r| l.scan_root(*r));
            Ok(l.after_queued())
        });
        if let Ok(looked) = looked {
            let _ = looked.recv();
        }
    }
}

/// The folders that are being deleted, wherever they are, for the next start to go on with.
fn change_leaving(f: impl FnOnce(&mut Vec<PathBuf>)) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock();
    let (file, mut all) = (app_dirs::data_dir().join("deleting.json"), leaving());
    f(&mut all);
    let kept = if all.is_empty() {
        std::fs::remove_file(&file).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
    } else {
        filesystem::write_whole(&file, &serde_json::to_vec(&all).unwrap_or_default())
    };
    if let Err(e) = kept {
        logging::warn(&format!("noting which folders are being deleted: {e}"));
    }
}

fn leaving() -> Vec<PathBuf> {
    std::fs::read(app_dirs::data_dir().join("deleting.json")).ok().and_then(|n| serde_json::from_slice(&n).ok()).unwrap_or_default()
}

/// Takes the folder of a closed library away. It is no longer a library at once, so an end in the middle leaves no half of one.
fn discard(path: &Path) -> std::io::Result<()> {
    let gone = path.with_file_name(format!(".deleted-{:016x}", fastrand::u64(..)));
    change_leaving(|all| all.push(gone.clone()));
    if let Err(e) = std::fs::rename(path, &gone) {
        change_leaving(|all| all.retain(|d| *d != gone));
        return Err(e);
    }
    std::thread::spawn(move || clear_away(&gone));
    Ok(())
}

/// Deletes a folder `discard` renamed. One on a memory card that isn't there, or that Android keeps the app out of, stays noted.
fn clear_away(gone: &Path) {
    if let Err(e) = std::fs::remove_dir_all(gone).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) {
        logging::warn(&format!("{} is left of a library: {e}", gone.display()));
    }
    if !gone.exists() && !closed(gone) && gone.parent().is_some_and(Path::is_dir) {
        change_leaving(|all| all.retain(|d| d != gone));
    }
}

/// Deletes the library in `path` with everything kept in it.
pub(super) fn delete(path: &Path) -> R<()> {
    let _one = SWITCHING.lock();
    let _ = let_go(path);
    discard(path).map_err(|e| format!("{} can't be deleted: {e}", instance::library_name(path)))?;
    change_list(|cfg| cfg.change_library(LibraryChange::Forget(path.to_path_buf())))?;
    drop_thumbnails();
    Ok(())
}

/// Moves the library in `path` into the folder `base`, on whichever storage that is. The library stays where it was until its copy is whole.
pub(super) fn move_to(path: &Path, base: &Path) -> Result<PathBuf, ApiError> {
    if base.starts_with(path) {
        return Err("A library can't be moved into itself".into());
    }
    let to = base.join(path.file_name().unwrap_or_default());
    if to.exists() {
        return Err(name_taken(&instance::library_name(path)));
    }
    let _one = SWITCHING.lock();
    bring_to_rest(path)?;
    let part = base.join(format!(".moving-{:016x}", fastrand::u64(..)));
    let thumbnails = thumbnails_of(path);
    let note = moving();
    let noted = serde_json::to_vec(&(path, &to)).map_err(std::io::Error::from).and_then(|n| filesystem::write_whole(&note, &n));
    let copied = noted.and_then(|_| copy_library(path, &part)).and_then(|_| phone::keep_from_gallery(&part)).and_then(|_| std::fs::rename(&part, &to));
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&note);
        let _ = std::fs::remove_dir_all(&part);
        if e.kind() == std::io::ErrorKind::StorageFull {
            return Err(no_space(true, ""));
        }
        return Err(ApiError::said("failed", Said::new("errors.library.notMoved", serde_json::json!({"error": e.to_string()}), format!("The library wasn't moved: {e}"))));
    }
    change_list(|cfg| {
        cfg.library_moved(path, &to);
        Ok(())
    })?;
    let mut shown = SHOWN.lock();
    if shown.as_deref() == Some(path) {
        *shown = Some(to.clone());
    }
    take_thumbnails(&thumbnails, &to);
    if let Err(e) = discard(path) {
        logging::warn(&format!("a library that was moved is still in its old place too: {e}"));
    }
    let _ = std::fs::remove_file(&note);
    Ok(to)
}

/// Where a library moves from and to while it does, so that an end in the middle leaves one of the two.
fn moving() -> PathBuf {
    app_dirs::data_dir().join("moving.json")
}

/// The folder with the thumbnails of the library in `path` and what else can be made again.
fn thumbnails_of(path: &Path) -> PathBuf {
    let thumbs = LibraryPaths::new(path, phone::thumbnails_for(path).as_deref()).thumbs;
    thumbs.parent().map(Path::to_path_buf).unwrap_or(thumbs)
}

/// Has the closed library in `path` go on with the thumbnails in `from`, both in the app's storage. Without them it makes new ones.
fn take_thumbnails(from: &Path, path: &Path) {
    let to = thumbnails_of(path);
    if *from != to {
        let _ = to.parent().map(std::fs::create_dir_all);
        let _ = std::fs::rename(from, &to);
    }
}

/// Copies the files of a closed library, each checked against its original, but for its thumbnails.
fn copy_library(from: &Path, to: &Path) -> std::io::Result<()> {
    let within = |e: &walkdir::DirEntry| e.depth() != 1 || e.file_name() != "cache" || !e.file_type().is_dir();
    let files: Vec<walkdir::DirEntry> = walkdir::WalkDir::new(from).into_iter().filter_entry(within).collect::<Result<_, _>>()?;
    let bytes: u64 = files.iter().filter_map(|f| f.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum();
    std::fs::create_dir_all(to)?;
    if filesystem::free_space(to).is_some_and(|free| free < bytes + SPARE_SPACE) {
        return Err(std::io::ErrorKind::StorageFull.into());
    }
    let place = |f: &walkdir::DirEntry| to.join(f.path().strip_prefix(from).unwrap_or(f.path()));
    let (folders, files): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| f.file_type().is_dir());
    for f in &folders {
        std::fs::create_dir_all(place(f))?;
    }
    // several at once, as each waits for Android's media service on the shared storage
    let (next, failed) = (AtomicUsize::new(0), Mutex::new(None));
    std::thread::scope(|s| {
        for _ in 0..COPIERS {
            s.spawn(|| {
                while let Some(f) = files.get(next.fetch_add(1, Ordering::Relaxed)).filter(|_| failed.lock().is_none()) {
                    rest::step(|| false);
                    if f.depth() == 1 && instance::is_lock(&f.file_name().to_string_lossy()) {
                        continue;
                    }
                    if let Err(e) = copy_verified(f.path(), &place(f)) {
                        *failed.lock() = Some(e);
                    }
                }
            });
        }
    });
    failed.into_inner().map_or(Ok(()), Err)
}

/// Removes the thumbnails of libraries that are gone from the list.
fn drop_thumbnails() {
    let Some(all) = phone::shared_storage().and_then(|d| phone::thumbnails_for(&d)) else { return };
    let used: Vec<PathBuf> = load_config().libraries.iter().map(|l| thumbnails_of(l)).collect();
    let left: Vec<PathBuf> = std::fs::read_dir(all).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| !used.contains(d)).collect();
    if !left.is_empty() {
        std::thread::spawn(move || left.iter().for_each(|d| drop(std::fs::remove_dir_all(d))));
    }
}

/// Goes on with deletions that were cut short, and removes what is left of a move that was.
pub(super) fn tidy() {
    drop_thumbnails();
    if let Some((from, to)) = std::fs::read(moving()).ok().and_then(|n| serde_json::from_slice::<(PathBuf, PathBuf)>(&n).ok()) {
        let listed = load_config().libraries;
        // the one on the list goes on, and is there
        let (stays, goes) = if listed.contains(&to) { (&to, &from) } else { (&from, &to) };
        if listed.contains(stays) && instance::is_library(stays) && goes.exists() {
            if let Err(e) = discard(goes) {
                logging::warn(&format!("a library that was moved is in both places: {e}"));
            }
        }
        let left: Vec<PathBuf> = to.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".moving-")).map(|e| e.path()).collect();
        if !left.is_empty() {
            std::thread::spawn(move || left.iter().for_each(|d| drop(std::fs::remove_dir_all(d))));
        }
    }
    let _ = std::fs::remove_file(moving());
    let deleting: Vec<PathBuf> = leaving().into_iter().filter(|d| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with(".deleted-"))).collect();
    if !deleting.is_empty() {
        std::thread::spawn(move || deleting.iter().for_each(|d| clear_away(d)));
    }
}
