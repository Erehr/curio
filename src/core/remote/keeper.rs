//! Keeps the copies of libraries on other computers up to date (`replica`), with their thumbnails and the files wanted here: a thread for each library, in whichever process of this device holds `keeper.lock`.
//! It asks now and then rather than listening, since the other computer answers at once when nothing changed. What it is at is in `status.json` of the library's folder, where every process can read it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::http::{header, HeaderName, Method, StatusCode};
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::api::ApiError;
use crate::core::db::{CopyFiles, Db, DbResult};
use crate::core::library::{instance, Openings};
use crate::core::media::player::Player;
use crate::core::model::{now_ms, AssetKind, Scope, Sort};
use crate::core::remote::client::{runtime, Link};
use crate::core::remote::kept::{self, Chosen, File, Form};
use crate::core::remote::network::{self, Computer, Keep, Network, Place, Shared};
use crate::core::remote::opened;
use crate::core::remote::outbox;
use crate::core::remote::replica::{failed, no_space, Replica, SPARE_SPACE};
use crate::core::remote::service::{OPENED, SOON};
use crate::core::remote::snapshot::THUMBS_AT_ONCE;
use crate::core::said::Said;
use crate::core::system::{filesystem, logging, net, rest};
use crate::core::thumbs;

type R<T> = Result<T, String>;

/// How often a library is asked for changes while a window here is on it, and while none is. A large database is copied less often, so that keeping up never writes more than `PACE` bytes a second for long.
pub(super) const OPEN: Duration = Duration::from_secs(20);
pub(super) const CLOSED: Duration = Duration::from_secs(30 * 60);
const PACE: u64 = 1 << 20;
/// How long after a computer wasn't found it is looked for again, at first and at most.
const AGAIN: Duration = Duration::from_secs(5);
const AGAIN_MOST: Duration = Duration::from_secs(300);
/// Files are fetched for this long before the library is asked again whether anything changed.
const SLICE: Duration = Duration::from_secs(60);
/// Files fetched at once.
const AT_ONCE: usize = 3;
/// What was written of a file reaches the drive this often. After an interruption of the program or the computer the last part may not have.
const SYNCED: u64 = 32 << 20;
/// How long a file the other computer couldn't give is left alone.
const FAILED: Duration = Duration::from_secs(600);
/// How often a video is asked for that the other computer converts first.
const CONVERTING: Duration = Duration::from_secs(60);
/// The long edge of a kept preview.
const PREVIEW: u32 = 2048;
/// How long changing what is kept waits for the thread that keeps it.
const LET_GO: Duration = Duration::from_secs(60);
/// The names of the locks in a library's folder: `LOCK` of the thread that keeps the copy, `HOLD` of what it has to make way for.
const LOCK: &str = "copy.lock";
const HOLD: &str = "hold.lock";
/// How often what is under way looks whether it is still wanted.
const LOOK: Duration = Duration::from_millis(300);

/// The folder of a library's place that every process here finds: `copy/` and the files about it.
fn folder(place: &Place) -> PathBuf {
    kept::folder().join(place.name())
}

/// `status.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Status {
    /// `database`, `thumbs`, `files`, or empty while there is nothing to do.
    pub(crate) phase: String,
    pub(crate) done: u64,
    pub(crate) total: u64,
    pub(crate) bytes: u64,
    pub(crate) bytes_total: u64,
    /// Files wanted here that aren't.
    pub(crate) waiting: u64,
    pub(crate) error: Option<ApiError>,
    /// The space the copy takes.
    pub(crate) size: u64,
    pub(crate) at: i64,
    /// What `ask` held as the last round that ended began.
    asked: Option<Vec<u8>>,
}

impl Status {
    /// Whether nothing is under way, nor asked for since.
    pub(crate) fn settled(&self, place: &Place) -> bool {
        self.phase.is_empty() && self.asked == asked(place)
    }
}

pub(crate) fn status(place: &Place) -> Status {
    std::fs::read(folder(place).join("status.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn ask_file(place: &Place) -> PathBuf {
    folder(place).join("ask")
}

/// Has the copy brought up to date now, by whichever process keeps it.
pub(crate) fn poke(place: &Place) {
    let _ = std::fs::create_dir_all(folder(place)).and_then(|_| std::fs::write(ask_file(place), format!("{:x}", fastrand::u64(..))));
}

/// The library as it is listed here, with its computer.
fn listed(place: &Place) -> Option<(Computer, Shared)> {
    let n = network::load();
    let c = n.computer(&place.computer)?;
    Some((c.clone(), n.library(place)?.clone()))
}

/// Held by the thread that keeps the copy.
fn lock(place: &Place, name: &str, wait: Duration) -> Option<std::fs::File> {
    std::fs::create_dir_all(folder(place)).ok()?;
    filesystem::lock_for_change(&folder(place).join(name), wait).ok()?
}

/// While this is held, no process keeps the copy up to date.
pub(super) struct Held {
    _hold: std::fs::File,
    _lock: std::fs::File,
}

pub(super) fn hold(place: &Place, wait: Duration) -> Option<Held> {
    let hold = lock(place, HOLD, wait)?;
    poke(place);
    Some(Held { _lock: lock(place, LOCK, wait)?, _hold: hold })
}

fn held(place: &Place) -> bool {
    std::fs::OpenOptions::new().write(true).open(folder(place).join(HOLD)).is_ok_and(|f| f.try_lock().is_err())
}

/// Sets what is kept of a library. With `Off` the copy is deleted, and what was kept of it.
pub(crate) fn set(place: &Place, keep: Keep, locations: bool) -> R<()> {
    network::change(|n| {
        n.library_mut(place).ok_or(network::GONE)?.set_keep(keep, locations);
        Ok(())
    })?;
    if keep != Keep::Off {
        poke(place);
        return Ok(());
    }
    remove(place)
}

/// Deletes the copy of a library that is no longer to be kept.
pub(crate) fn remove(place: &Place) -> R<()> {
    let _held = hold(place, LET_GO).ok_or("The copy is still being updated. Try again in a moment.")?;
    remove_held(place)
}

/// Removes all there is of a library that leaves the list.
pub(crate) fn forget(place: &Place) -> R<()> {
    if !folder(place).exists() {
        return Ok(());
    }
    let held = hold(place, LET_GO).ok_or("The copy is still being updated. Try again in a moment.")?;
    remove_held(place)?;
    kept::forget_opened(&place.name())?;
    outbox::remove(place);
    drop(held);
    std::fs::remove_dir_all(folder(place)).map_err(|e| e.to_string())
}

fn places(n: &Network) -> impl Iterator<Item = (Place, &Shared)> {
    n.computers.iter().flat_map(|c| c.libraries.iter().map(|l| (Place::new(&c.id, &l.id), l)))
}

/// The libraries something is kept of. What was changed here is sent even when no copy is wanted any more.
fn wanted_here(n: &Network) -> Vec<Place> {
    places(n).filter(|(p, l)| l.keep() != Keep::Off || outbox::waiting(p) > 0).map(|(p, _)| p).collect()
}

/// Whether copies have to wait, as loading may cost something now and the person didn't allow that.
pub(super) fn waits() -> bool {
    net::metered() && !network::load().mobile
}

pub(super) fn remove_held(place: &Place) -> R<()> {
    Replica::of(place).remove().map_err(|e| format!("The copy couldn't be deleted: {e}"))?;
    kept::forget(&place.name())?;
    let _ = std::fs::remove_file(folder(place).join("status.json"));
    Ok(())
}

/// Removes what is left of copies that no longer count, whose files were in use as they were deleted.
fn tidy(n: &Network) {
    for (place, _) in places(n).filter(|(_, l)| l.keep() == Keep::Off) {
        let copy = Replica::of(&place);
        if copy.dir.is_dir() && copy.state().is_none() {
            if let Some(Err(e)) = lock(&place, LOCK, Duration::ZERO).map(|_lock| remove_held(&place)) {
                logging::warn(&e);
            }
        }
    }
}

/// The keeper of this process, idle while another has the lock.
#[derive(Default)]
pub(crate) struct Keeper {
    running: Mutex<Option<Running>>,
    tidied: AtomicBool,
    /// When each copy got further, as it was told last.
    told: Mutex<Option<Vec<i64>>>,
}

struct Running {
    _lock: std::fs::File,
    threads: HashMap<String, (Arc<AtomicBool>, std::thread::JoinHandle<()>)>,
}

impl Keeper {
    /// Starts and ends threads as the list of libraries says. The process that does it may end at any time, so every process that may take over calls this every few seconds.
    pub(crate) fn keep(&self) {
        let mut running = self.running.lock();
        let n = network::load();
        if !self.tidied.swap(true, Ordering::Relaxed) {
            tidy(&n);
            opened::tidy();
        }
        let wanted = wanted_here(&n);
        if running.is_none() {
            // most people have none, and get no file about them
            if wanted.is_empty() || std::fs::create_dir_all(kept::folder()).is_err() {
                return;
            }
            let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(kept::folder().join("keeper.lock")).ok().filter(|f| f.try_lock().is_ok());
            let Some(lock) = lock else { return };
            *running = Some(Running { _lock: lock, threads: HashMap::new() });
        }
        let Some(r) = running.as_mut() else { return };
        r.threads.retain(|name, (stop, thread)| {
            if !wanted.iter().any(|p| p.name() == *name) {
                stop.store(true, Ordering::Relaxed);
            }
            !thread.is_finished()
        });
        for place in wanted {
            let name = place.name();
            if !r.threads.contains_key(&name) && !held(&place) {
                let stop = Arc::new(AtomicBool::new(false));
                let stops = stop.clone();
                if let Ok(thread) = std::thread::Builder::new().name("copy".into()).spawn(move || follow(&place, &stops)) {
                    r.threads.insert(name, (stop, thread));
                }
            }
        }
    }

    /// Whether any copy got further since this was last asked.
    pub(crate) fn got_further(&self) -> bool {
        let now: Vec<i64> = places(&network::load()).map(|(p, _)| status(&p).at).collect();
        let before = self.told.lock().replace(now.clone());
        before.is_some_and(|b| b != now)
    }
}

#[cfg(feature = "android")]
impl Keeper {
    /// Ends the threads until `keep` is called again, for a phone whose app nobody looks at.
    pub(crate) fn rest(&self) {
        for (stop, _) in self.running.lock().iter().flat_map(|r| r.threads.values()) {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

/// Follows one library until it is no longer to be kept.
fn follow(place: &Place, stop: &AtomicBool) {
    let Some(_lock) = lock(place, LOCK, LET_GO) else { return };
    let mut copy = Copying { place: place.clone(), replica: Replica::of(place), link: None, stop, asked: None, waits: false, since: now_ms(), looked: Cell::new(None), slice: Instant::now(), thumbs: None, checked: false, failed: HashMap::new(), status: RefCell::new(status(place)), told: Cell::new(None) };
    let mut unfound = 0;
    while !stop.load(Ordering::Relaxed) {
        let Some((computer, shared)) = listed(place) else { return };
        if held(place) || (shared.keep() == Keep::Off && outbox::waiting(place) == 0) {
            return;
        }
        let now = asked(place);
        if now != copy.asked {
            (copy.asked, copy.since) = (now, now_ms());
        }
        copy.looked.set(None);
        copy.waits = waits();
        copy.slice = Instant::now();
        let wait = match copy.round(&computer, &shared) {
            Ok(true) => Duration::ZERO,
            Ok(false) => {
                unfound = 0;
                copy.rest(None);
                // the snapshot it got may be from just before someone asked for what is there now
                if copy.replica.state().is_some_and(|s| s.current < copy.since) { AGAIN } else { copy.converted_in() }
            }
            Err(e) if e.code == "stopped" => Duration::ZERO,
            Err(e) if e.code == "metered" => {
                copy.rest(Some(e));
                Duration::MAX
            }
            // it was replaced or restored meanwhile: the next round reads it anew
            Err(e) if e.code == "reopened" => AGAIN,
            Err(e) => {
                if copy.status.borrow().error.as_ref() != Some(&e) {
                    logging::warn(&format!("the copy of a library on {}: {}", computer.name, e.message));
                }
                copy.rest(Some(e));
                unfound += 1;
                (AGAIN * 2u32.saturating_pow(unfound - 1)).min(AGAIN_MOST)
            }
        };
        let (since, network) = (Instant::now(), net::networks());
        while !stop.load(Ordering::Relaxed) && asked(place) == copy.asked && waits() == copy.waits {
            let due = if rest::out_of_sight() {
                // nobody looks: what is left goes on, and a computer that is away is looked for on another network
                if unfound > 0 { net::networks() != network } else { since.elapsed() >= wait }
            } else {
                // a window may open on the library, or leave it, meanwhile
                let every = if is_shown(place) { OPEN.max(Duration::from_secs(copy.replica.state().map_or(0, |s| s.bytes) / PACE)) } else { CLOSED };
                since.elapsed() >= wait.min(every)
            };
            if due {
                break;
            }
            std::thread::sleep(Duration::from_secs(1).min(wait));
        }
    }
}

/// Whether a window here is on the library.
pub(super) fn is_shown(place: &Place) -> bool {
    instance::holder(&place.folder()).is_some()
}

fn asked(place: &Place) -> Option<Vec<u8>> {
    std::fs::read(ask_file(place)).ok()
}

/// A file wanted here, as the copy's database describes it.
#[derive(Clone, Debug)]
struct Want {
    id: i64,
    uid: String,
    ext: String,
    kind: AssetKind,
    size: i64,
    mtime: Option<i64>,
    /// The version of its thumbnail and what else is made of it.
    ver: i64,
    /// Whether the other computer can reach it.
    there: bool,
    form: Form,
}

/// The items, with the files grouped into them, whose files are wanted by the mode and by what was chosen, each once.
pub(super) fn ids_wanted(db: &Db, keep: Keep, locations: bool, chosen: &[Chosen]) -> DbResult<Vec<(i64, Form)>> {
    let mut forms: HashMap<i64, Form> = HashMap::new();
    let mut order: Vec<i64> = vec![];
    let mut want = |ids: Vec<i64>, form: Form| {
        for id in ids {
            match forms.entry(id) {
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert(form);
                    order.push(id);
                }
                // a preview is made of the file itself where that is here
                std::collections::hash_map::Entry::Occupied(mut o) if form == Form::Original => {
                    o.insert(form);
                }
                _ => {}
            }
        }
    };
    for c in chosen {
        want(ids_of(db, &c.kind, &c.uid)?.unwrap_or_default(), Form::named(&c.form).unwrap_or(Form::Original));
    }
    if keep == Keep::Everything {
        // a linked item in a folder has an entry in the library's own files too
        let mut st = db.conn.prepare("SELECT a.id FROM assets a JOIN roots r ON r.id = a.root_id WHERE r.kind = 'managed' OR ?1 OR EXISTS (SELECT 1 FROM placements p WHERE p.asset_id = a.id) ORDER BY a.id DESC").map_err(|e| e.to_string())?;
        let ids = st.query_map([locations], |r| r.get(0)).map_err(|e| e.to_string())?.collect::<rusqlite::Result<Vec<i64>>>().map_err(|e| e.to_string())?;
        want(ids, Form::Original);
    }
    Ok(order.into_iter().map(|id| (id, forms[&id])).collect())
}

fn wanted(db: &Db, keep: Keep, locations: bool, chosen: &[Chosen]) -> DbResult<Vec<Want>> {
    let ids = ids_wanted(db, keep, locations, chosen)?;
    // a player here may need the copy the other computer makes for players
    let converts = crate::core::media::engine() != crate::core::media::Engine::Ffmpeg;
    let mut out = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(500) {
        let list = chunk.iter().map(|(id, _)| id.to_string()).collect::<Vec<_>>().join(",");
        let mut st = db.conn.prepare(&format!("SELECT id, uid_text(uid), ext, kind, size, mtime, thumb_ver, status = 0 FROM assets WHERE id IN ({list})")).map_err(|e| e.to_string())?;
        let rows = st.query_map([], |r| Ok(Want { id: r.get(0)?, uid: r.get(1)?, ext: r.get(2)?, kind: AssetKind::parse(&r.get::<_, String>(3)?), size: r.get(4)?, mtime: r.get(5)?, ver: r.get(6)?, there: r.get(7)?, form: Form::Original }));
        let mut rows: HashMap<i64, Want> = rows.map_err(|e| e.to_string())?.filter_map(Result::ok).map(|w| (w.id, w)).collect();
        for (id, form) in chunk {
            let (Some(w), form) = (rows.remove(id), *form) else { continue };
            if form == Form::Original && converts && matches!(w.kind, AssetKind::Video | AssetKind::Audio) {
                out.push(Want { form: Form::Converted, ..w.clone() });
            }
            out.push(Want { form, ..w });
        }
    }
    Ok(out)
}

/// The items of what was chosen, with the files grouped into them; none when it is gone.
fn ids_of(db: &Db, kind: &str, uid: &str) -> DbResult<Option<Vec<i64>>> {
    let by_uid = |table: &str| db.conn.query_row(&format!("SELECT id FROM {table} WHERE uid = uid_bytes(?)"), [uid], |r| r.get::<_, i64>(0)).ok();
    let scope = match kind {
        "folder" => by_uid("folders").map(Scope::Folder),
        "smart" => by_uid("smart_folders").map(Scope::SmartFolder),
        _ => return Ok(by_uid("assets").map(|id| with_parts(db, vec![id]))),
    };
    let Some(scope) = scope else { return Ok(None) };
    let found = db.search(&scope, "", &Sort::default(), true, &db.field_catalog())?;
    Ok(Some(with_parts(db, found.into_iter().map(|(id, _)| id).collect())))
}

fn with_parts(db: &Db, ids: Vec<i64>) -> Vec<i64> {
    let mut out = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(500) {
        let list = chunk.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let parts = db.conn.prepare(&format!("SELECT id FROM assets WHERE part_of IN ({list})")).and_then(|mut st| st.query_map([], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()).unwrap_or_default();
        out.extend(chunk);
        out.extend(parts);
    }
    out
}

/// The size and date in an address's ETag, as `service::file` writes them.
fn version_in(etag: &str) -> Option<(u64, SystemTime)> {
    let mut parts = etag.trim_start_matches("W/").trim_matches('"').split('-');
    let (size, changed) = (u64::from_str_radix(parts.next()?, 16).ok()?, u64::from_str_radix(parts.next()?, 16).ok()?);
    Some((size, UNIX_EPOCH + Duration::from_nanos(changed)))
}

struct Copying<'a> {
    place: Place,
    replica: Replica,
    link: Option<(String, Arc<Link>)>,
    stop: &'a AtomicBool,
    /// What `ask` held as the round began, and when that was new.
    asked: Option<Vec<u8>>,
    since: i64,
    /// What `waits` said then.
    waits: bool,
    looked: Cell<Option<Instant>>,
    /// When the round began.
    slice: Instant,
    /// The thumbnails here, by their names without an ending, with their sizes; read from the folder once.
    thumbs: Option<HashMap<String, u64>>,
    /// The files here were held against the index once.
    checked: bool,
    /// What can't be fetched now, and until when it is left alone.
    failed: HashMap<(Form, String, i64, Option<i64>), Instant>,
    status: RefCell<Status>,
    told: Cell<Option<Instant>>,
}

impl Copying<'_> {
    fn stopped(&self) -> bool {
        if self.stop.load(Ordering::Relaxed) {
            return true;
        }
        if self.looked.get().is_some_and(|t| t.elapsed() < LOOK) {
            return false;
        }
        self.looked.set(Some(Instant::now()));
        asked(&self.place) != self.asked || waits() != self.waits
    }

    /// When a video that had to be converted first may be there.
    fn converted_in(&self) -> Duration {
        self.failed.iter().filter(|((form, ..), _)| *form == Form::Converted).map(|(_, until)| until.saturating_duration_since(Instant::now())).min().unwrap_or(Duration::MAX)
    }

    /// Notes how far it is, now and then.
    fn tell(&self, now: bool, f: impl FnOnce(&mut Status)) {
        let mut s = self.status.borrow_mut();
        f(&mut s);
        if now || self.told.get().is_none_or(|t| t.elapsed() > Duration::from_millis(500)) {
            self.told.set(Some(Instant::now()));
            s.at = now_ms();
            let _ = filesystem::write_whole(&folder(&self.place).join("status.json"), &serde_json::to_vec(&*s).unwrap_or_default());
        }
    }

    fn phase(&self, phase: &str, total: u64, bytes_total: u64) {
        self.tell(true, |s| {
            s.phase = phase.into();
            (s.done, s.total, s.bytes, s.bytes_total) = (0, total, 0, bytes_total);
            // the computer has said by then what there is, so nothing it was waited for holds any more
            if total > 0 {
                s.error = None;
            }
        });
    }

    fn rest(&self, error: Option<ApiError>) {
        let size = self.size();
        self.tell(true, |s| {
            s.phase = String::new();
            s.error = error;
            s.size = size;
            s.asked = self.asked.clone();
        });
    }

    fn size(&self) -> u64 {
        let databases: u64 = std::fs::read_dir(&self.replica.dir).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum();
        databases + self.thumbs.as_ref().map_or(0, |t| t.values().sum()) + kept::kept_items(&self.place.name()).map_or(0, |k| k.1)
    }

    fn link(&mut self, computer: &Computer) -> Arc<Link> {
        match &self.link {
            Some((token, link)) if *token == computer.token => link.clone(),
            _ => {
                let link = Link::new(computer);
                self.link = Some((computer.token.clone(), link.clone()));
                link
            }
        }
    }

    /// Brings everything up to date once; true when files are still to come.
    fn round(&mut self, computer: &Computer, shared: &Shared) -> Result<bool, ApiError> {
        let link = self.link(computer);
        outbox::send(&self.place, &link)?;
        if shared.keep() == Keep::Off {
            return Ok(false);
        }
        if self.waits {
            return Err(ApiError::said("metered", Said::new("errors.copy.metered", Value::Null, "Waiting for Wi-Fi. Mobile data is turned off for offline copies.")));
        }
        let first = self.replica.state().is_none();
        if first {
            self.phase("database", 0, 0);
        }
        let changed = self.replica.sync(&link, &|done, total| {
            // small changes come and go without a word
            if first || total > 32 << 20 {
                self.tell(false, |s| (s.phase, s.bytes, s.bytes_total, s.error) = ("database".into(), done, total, None));
            }
            !self.stopped()
        })?;
        outbox::settle(&self.place)?;
        if changed || self.replica.extra("contributions").is_none() {
            self.replica.fetch_extras(&link)?;
        }
        let Some(copy) = self.replica.open() else { return Err(ApiError::from("The copy can't be read".to_string())) };
        let db = copy.read()?;
        self.fetch_thumbs(&link, &db)?;
        if shared.keep() == Keep::Everything {
            self.fetch_artwork(&link)?;
        }
        let more = self.fetch_files(&link, &db, shared)?;
        kept::trim(network::load().cache_limit())?;
        self.tell(false, |s| s.error = None);
        Ok(more)
    }

    // ---------------------------------------------------------------- thumbnails

    fn fetch_thumbs(&mut self, link: &Link, db: &Db) -> Result<(), ApiError> {
        let mut here = self.thumbs.take().unwrap_or_else(|| {
            let files = walkdir::WalkDir::new(self.replica.thumbs()).min_depth(2).max_depth(2).into_iter().filter_map(Result::ok);
            files.filter_map(|e| Some((e.path().file_stem()?.to_str()?.to_string(), e.metadata().ok()?.len()))).collect()
        });
        let got = self.follow_thumbs(link, db, &mut here);
        self.thumbs = Some(here);
        got
    }

    /// Removes those of `here` that are of no more use and fetches the missing.
    fn follow_thumbs(&self, link: &Link, db: &Db, here: &mut HashMap<String, u64>) -> Result<(), ApiError> {
        let dir = self.replica.thumbs();
        let read = |sql: &str| -> rusqlite::Result<Vec<(String, i64, bool)>> { db.conn.prepare(sql)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect() };
        let mut all = read("SELECT uid_text(uid), thumb_ver, thumb_state = 1 FROM assets").map_err(|e| e.to_string())?;
        all.extend(read("SELECT uid_text(uid), cover_ver, 1 FROM folders WHERE cover_ver > 0").map_err(|e| e.to_string())?);
        let name = |uid: &str, ver: i64| format!("{}_{ver}", thumbs::cache_key(uid));
        let versions: HashMap<String, (i64, bool)> = all.iter().map(|(uid, ver, made)| (thumbs::cache_key(uid).into_owned(), (*ver, *made))).collect();
        // those of items that are gone, and those a newer one takes the place of
        here.retain(|file, _| {
            let Some((uid, mine)) = file.split_once('_').and_then(|(key, rest)| Some((key, rest.parse::<i64>().ok()?))) else { return true };
            versions.get(uid).is_some_and(|(ver, made)| mine >= *ver || !made) || thumbs::thumb_here(&dir, uid, mine).is_some_and(|p| std::fs::remove_file(p).is_err())
        });
        let missing: Vec<(&String, i64)> = all.iter().filter(|(uid, ver, made)| *made && !here.contains_key(&name(uid, *ver))).map(|(uid, ver, _)| (uid, *ver)).collect();
        if missing.is_empty() {
            return Ok(());
        }
        let room = || filesystem::free_space(&self.replica.dir).is_none_or(|free| free >= SPARE_SPACE);
        self.phase("thumbs", missing.len() as u64, 0);
        for some in missing.chunks(THUMBS_AT_ONCE) {
            if self.stopped() {
                return Err(ApiError::new("stopped", "asked anew"));
            }
            if !room() {
                return Err(no_space(true, ""));
            }
            let got = link.wait_for(Method::POST, &format!("/l/{}/copy/thumbs", self.place.library), Some(json!(some)))?;
            let mut rest = got.as_ref();
            for (uid, ver) in some {
                let Some((len, after)) = rest.split_first_chunk::<4>() else { return Err(ApiError::from("Thumbnails are missing from the answer".to_string())) };
                let len = u32::from_le_bytes(*len) as usize;
                if len > after.len() {
                    return Err(ApiError::from("Thumbnails are missing from the answer".to_string()));
                }
                let (picture, next) = after.split_at(len);
                rest = next;
                // it is being made anew there
                if !picture.is_empty() {
                    thumbs::write_bytes(picture, &thumbs::thumb_path_of(&dir, uid, *ver, picture))?;
                    here.insert(name(uid, *ver), len as u64);
                }
            }
            self.tell(false, |s| s.done += some.len() as u64);
        }
        Ok(())
    }

    /// The pictures chosen as thumbnails and covers, which the library made of a copy of everything needs.
    fn fetch_artwork(&self, link: &Link) -> Result<(), ApiError> {
        let dir = self.replica.artwork();
        let list = link.wait_for(Method::GET, &format!("/l/{}/copy/artwork", self.place.library), None)?;
        let list: Vec<(String, u64, Option<i64>)> = serde_json::from_slice(&list).map_err(|e| e.to_string())?;
        let plain = |name: &str| name.split('/').count() == 2 && name.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"._".contains(&b)));
        let wanted: HashSet<&str> = list.iter().map(|(name, ..)| name.as_str()).filter(|n| plain(n)).collect();
        for e in walkdir::WalkDir::new(&dir).min_depth(2).max_depth(2).into_iter().filter_map(Result::ok) {
            let name = e.path().strip_prefix(&dir).map(filesystem::rel_to_db).unwrap_or_default();
            if !wanted.contains(name.as_str()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        for (name, size, mtime) in list.iter().filter(|(name, ..)| plain(name)) {
            let to = dir.join(name);
            if filesystem::stat(&to).is_ok_and(|s| s.size == *size && s.mtime == *mtime) {
                continue;
            }
            let picture = link.wait_for(Method::GET, &format!("/l/{}/copy/artwork/{name}", self.place.library), None)?;
            thumbs::write_bytes(&picture, &to)?;
            if let (Some(t), Ok(f)) = (mtime, std::fs::OpenOptions::new().write(true).open(&to)) {
                let _ = f.set_modified(UNIX_EPOCH + Duration::from_millis(*t as u64));
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------- items' files

    /// Where a file wanted here goes.
    fn path_of(&self, w: &Want) -> PathBuf {
        let key = thumbs::cache_key(&w.uid);
        match w.form {
            // where `session::media` looks for a copy made for the player
            Form::Converted => self.replica.previews().join("video").join(format!("{key}_{}_c.mp4", w.ver)),
            Form::Preview => preview_path(&self.replica.previews(), &w.uid, w.ver),
            _ => CopyFiles::of(&self.replica.files(), &w.uid, &w.ext),
        }
    }

    /// Fetches what is wanted here and lets go of what no longer is; true when more is to come.
    fn fetch_files(&mut self, link: &Link, db: &Db, shared: &Shared) -> Result<bool, ApiError> {
        let library = self.place.name();
        let chosen = kept::chosen(&library)?;
        // what was deleted there is no longer chosen here
        let gone: Vec<(String, String)> = chosen.iter().filter(|c| matches!(ids_of(db, &c.kind, &c.uid), Ok(None))).map(|c| (c.kind.clone(), c.uid.clone())).collect();
        kept::unchoose(&library, &gone)?;
        let all = wanted(db, shared.keep(), shared.copy_locations, &chosen)?;
        let mut here = kept::files(&library)?;
        if !self.checked {
            self.check_files(&mut here)?;
            self.checked = true;
        }
        let (mut keep, mut queue) = (vec![], vec![]);
        let mut wanted_here: HashSet<(Form, String)> = HashSet::with_capacity(all.len());
        for w in all {
            let key = (w.form, w.uid.clone());
            if let Some(f) = here.get(&key) {
                // a converted copy and a preview are of a version, the file itself of a size and date
                let same = if w.form == Form::Original { f.size == w.size && f.mtime == w.mtime } else { f.size == w.ver };
                let path = kept::named_in(&self.path_of(&w));
                if same && !f.path.is_empty() && f.path != path {
                    // the item's name has another ending now
                    let (from, to) = (kept::folder().join(&f.path), kept::folder().join(&path));
                    if std::fs::rename(from, to).is_ok() {
                        kept::note(&library, &File { path, kept: true, ..f.clone() })?;
                    }
                } else if same && !f.kept {
                    keep.push(key.clone());
                }
                if !same && w.there {
                    queue.push(w);
                }
            } else if w.there {
                queue.push(w);
            } else {
                self.failed.insert((w.form, w.uid.clone(), w.size, w.mtime), Instant::now() + FAILED);
            }
            wanted_here.insert(key);
        }
        kept::keep(&library, &keep, true)?;
        // what isn't wanted any more may be opened again; what is of no item goes
        let (mut loose, mut deleted) = (vec![], vec![]);
        for (key, f) in here {
            if db.asset_by_uid(&key.1).is_none() {
                deleted.push(f);
            } else if f.kept && !wanted_here.contains(&key) {
                loose.push(key);
            }
        }
        kept::keep(&library, &loose, false)?;
        kept::drop_files(&library, deleted)?;

        let known: HashSet<(Form, &str)> = queue.iter().map(|w| (w.form, w.uid.as_str())).collect();
        self.failed.retain(|(form, uid, ..), until| known.contains(&(*form, uid.as_str())) && *until > Instant::now());
        let waiting = queue.len() as u64;
        queue.retain(|w| !self.failed.contains_key(&(w.form, w.uid.clone(), w.size, w.mtime)));
        if queue.is_empty() {
            self.tell(false, |s| s.waiting = waiting);
            return Ok(false);
        }
        self.phase("files", queue.len() as u64, queue.iter().filter(|w| w.form == Form::Original).map(|w| w.size as u64).sum());
        self.tell(true, |s| s.waiting = waiting);
        std::fs::create_dir_all(self.replica.tmp()).map_err(failed)?;
        let opened = Openings::noted(db).seen(db).unwrap_or_default();
        let count = queue.len();
        let (mut done, mut unfetched) = (0, vec![]);
        let ended = {
            let me = &*self;
            let opened = opened.as_str();
            runtime().block_on(async {
                let mut fetching = futures_util::stream::iter(queue.into_iter().take_while(|_| !me.stopped() && me.slice.elapsed() < SLICE)).map(|w| async move { (me.fetch_file(link, &w, opened).await, w) }).buffer_unordered(AT_ONCE);
                while let Some((got, w)) = fetching.next().await {
                    match got {
                        Ok(f) => {
                            kept::note(&library, &f)?;
                            me.tell(false, |s| (s.done, s.waiting) = (s.done + 1, s.waiting.saturating_sub(1)));
                            done += 1;
                        }
                        Err(e) if matches!(e.code.as_str(), "stopped" | "unreachable" | "no_space" | "reopened" | "sign_in" | "not_shared") => return Err(e),
                        Err(e) if e.code == "converting" => unfetched.push((w, CONVERTING)),
                        Err(e) => {
                            logging::warn(&format!("a file of a library on {} isn't kept here yet: {}", link.name(), e.message));
                            unfetched.push((w, FAILED));
                        }
                    }
                }
                Ok(())
            })
        };
        let tried = done + unfetched.len();
        for (w, long) in unfetched {
            self.failed.insert((w.form, w.uid, w.size, w.mtime), Instant::now() + long);
        }
        ended.map(|()| tried < count)
    }

    /// Holds the index against the files there are, which someone may have deleted, and removes files it doesn't know: they were cut off before they counted.
    fn check_files(&self, here: &mut HashMap<(Form, String), File>) -> Result<(), ApiError> {
        let mut there: HashSet<String> = HashSet::new();
        for dir in [self.replica.files(), self.replica.previews().join("kept"), self.replica.previews().join("video")] {
            there.extend(walkdir::WalkDir::new(dir).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()).map(|e| kept::named_in(e.path())));
        }
        let lost: Vec<File> = here.values().filter(|f| !f.path.is_empty() && !there.contains(&f.path)).cloned().collect();
        for f in &lost {
            here.remove(&(f.form, f.key.clone()));
        }
        kept::drop_files(&self.place.name(), lost)?;
        let known: HashSet<&str> = here.values().map(|f| f.path.as_str()).collect();
        // what was made here of a file is made again when it is asked for
        for path in there.iter().filter(|p| !known.contains(p.as_str())) {
            let _ = std::fs::remove_file(kept::folder().join(path));
        }
        Ok(())
    }

    /// Fetches one file and puts it in its place once it is whole.
    async fn fetch_file(&self, link: &Link, w: &Want, opened: &str) -> Result<File, ApiError> {
        let base = format!("/l/{}/media", self.place.library);
        let to = self.path_of(w);
        let key = thumbs::cache_key(&w.uid);
        let seen: (HeaderName, String) = (OPENED, opened.to_string());
        let file = |bytes, size, mtime, etag: &str, mime: &str, path: &Path| File { form: w.form, key: w.uid.clone(), path: kept::named_in(path), bytes, size, mtime, etag: etag.into(), mime: mime.into(), source: String::new(), kept: true };
        let route = match w.form {
            Form::Original => format!("{base}/o/{}", w.id),
            Form::Preview => format!("{base}/p/{}/{PREVIEW}?v={}", w.id, w.ver),
            _ => {
                // what plays here is known once a window says, and a copy nobody needs may take an hour to make
                let Some(player) = Player::here() else { return Err(ApiError::new("converting", "No window has said yet what plays here")) };
                let route = format!("{base}/v/{}?{}", w.id, player.query());
                let tag = |r: &axum::response::Response| r.headers().get(header::ETAG).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
                let played = link.begin(Method::HEAD, &format!("{route}&{SOON}"), None, std::slice::from_ref(&seen)).await?;
                if played.status() == StatusCode::ACCEPTED {
                    return Err(ApiError::new("converting", "The other computer is converting it"));
                }
                let played = tag(&played);
                if played == tag(&link.begin(Method::HEAD, &format!("{base}/o/{}", w.id), None, std::slice::from_ref(&seen)).await?) {
                    // the file itself plays
                    return Ok(File { path: String::new(), ..file(0, w.ver, None, &played, "", Path::new("")) });
                }
                route
            }
        };
        let part = self.replica.tmp().join(format!("{key}.{}.part", w.form.name()));
        let got = self.fetch_whole(link, &route, &part, &seen, w.form == Form::Original).await?;
        // the date the library knows it by
        let (size, mtime) = match (w.form, version_in(&got.etag)) {
            (Form::Original, Some((size, changed))) => {
                let f = std::fs::OpenOptions::new().write(true).open(&part).map_err(failed)?;
                f.set_modified(changed).map_err(failed)?;
                (size as i64, changed.duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis() as i64))
            }
            _ => (w.ver, None),
        };
        std::fs::create_dir_all(to.parent().unwrap_or(&to)).map_err(failed)?;
        std::fs::rename(&part, &to).map_err(failed)?;
        let _ = std::fs::remove_file(part.with_extension("tag"));
        Ok(file(got.bytes, size, mtime, &got.etag, &got.mime, &to))
    }

    /// Fetches what is at `route` into `part`, going on where it stopped as long as the file is still the one it began with.
    async fn fetch_whole(&self, link: &Link, route: &str, part: &Path, seen: &(HeaderName, String), counted: bool) -> Result<Got, ApiError> {
        let tag = part.with_extension("tag");
        let mut file = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(part).map_err(failed)?;
        let begun = std::fs::read_to_string(&tag).ok().filter(|t| !t.is_empty());
        let there = file.metadata().map_err(failed)?.len();
        let mut from = if begun.is_some() { there.saturating_sub(SYNCED) } else { 0 };
        let res = loop {
            let mut headers = vec![seen.clone()];
            if let (Some(t), true) = (&begun, from > 0) {
                headers.push((header::RANGE, format!("bytes={from}-")));
                headers.push((header::IF_RANGE, t.clone()));
            }
            match link.begin(Method::GET, route, None, &headers).await {
                // it is shorter than what is here
                Err(e) if from > 0 && !matches!(e.code.as_str(), "unreachable" | "sign_in" | "not_shared" | "reopened") => from = 0,
                other => break other?,
            }
        };
        let text = |name: HeaderName| res.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let (etag, mime) = (text(header::ETAG), text(header::CONTENT_TYPE));
        if res.status() != StatusCode::PARTIAL_CONTENT || begun.as_deref() != Some(etag.as_str()) {
            from = 0;
        }
        let length: Option<u64> = text(header::CONTENT_LENGTH).parse().ok();
        if filesystem::free_space(&self.replica.dir).is_some_and(|free| free < length.unwrap_or(0) + SPARE_SPACE) {
            return Err(no_space(true, ""));
        }
        std::fs::write(&tag, &etag).map_err(failed)?;
        file.set_len(from).map_err(failed)?;
        file.seek(SeekFrom::Start(from)).map_err(failed)?;
        let (mut bytes, mut synced) = (from, from);
        let count = |n: u64| self.tell(false, |s| s.bytes += if counted { n } else { 0 });
        count(from);
        let mut parts = res.into_body().into_data_stream();
        while let Some(some) = link.go_on(&mut parts).await? {
            if self.stopped() {
                return Err(ApiError::new("stopped", "The copy is no longer wanted"));
            }
            file.write_all(&some).map_err(failed)?;
            bytes += some.len() as u64;
            if bytes - synced >= SYNCED {
                file.sync_data().map_err(failed)?;
                synced = bytes;
            }
            count(some.len() as u64);
        }
        // whole, of the length that was said and the one in its version
        let expected = [length.map(|n| from + n), version_in(&etag).map(|(size, _)| size)];
        if expected.into_iter().flatten().any(|n| n != bytes) {
            let _ = std::fs::remove_file(&tag);
            return Err(ApiError::from("The file came incomplete".to_string()));
        }
        file.sync_all().map_err(failed)?;
        Ok(Got { bytes, etag, mime })
    }
}

struct Got {
    bytes: u64,
    etag: String,
    mime: String,
}

/// Where a preview kept instead of an item's file is.
pub(crate) fn preview_path(previews: &Path, uid: &str, ver: i64) -> PathBuf {
    let key = thumbs::cache_key(uid);
    previews.join("kept").join(&key[key.len() - 2..]).join(format!("{key}_{ver}.img"))
}
