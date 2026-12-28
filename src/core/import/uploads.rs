//! Files another device sends a piece at a time. What came so far waits in `<library>/uploading`, on the library's own drive, beside a record of what the file is to become. Once whole it is added as one item, whose id was given out as the upload began: however often either side is cut off, that id says whether the item is in.
//! An upload may also be an item of another library with all it has (`parcels`). Its bytes are then the item's files one after another, each kept apart here.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::{Mutex, MutexGuard};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::db::{Db, DbResult};
use crate::core::grouping::companions;
use crate::core::import::parcels::{self, Arrival, Parcel, Receive, Twin};
use crate::core::import::transfer::Kept;
use crate::core::import::{folder_chain, identical_there, import_promised, Incoming, Outcome, Promised};
use crate::core::library::changes::{Changed, Parts};
use crate::core::library::edits;
use crate::core::library::paths::LibraryPaths;
use crate::core::library::Ctx;
use crate::core::model::{new_uid, now_ms, uid_bytes, AssetId};
use crate::core::store::{self, OnClash};
use crate::core::system::{filesystem, logging};

/// An upload nobody went on with is dropped after this long.
const KEPT_FOR: Duration = Duration::from_secs(7 * 86400);
/// How long after its last piece an upload still has the room for the rest kept free.
const ACTIVE: Duration = Duration::from_secs(600);
/// How long an ended upload still says how it ended, for a device that missed the answer.
const REMEMBERED_MS: i64 = 3_600_000;
/// Left free on the drive for the database and thumbnails.
const SPARE: u64 = 100 << 20;
/// Files up to this size come in one piece or a few.
const SMALL: u64 = 16 << 20;

/// What the file is and where it goes.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct What {
    /// The device's own name for this upload, which finds it again.
    key: String,
    name: String,
    size: u64,
    /// When the file was last changed, in milliseconds.
    modified: Option<i64>,
    /// By its uid; row ids don't outlive a restored backup.
    folder: Option<String>,
    /// Folders below that one, made as needed.
    path: Vec<String>,
    on_clash: OnClash,
    skip_identical: bool,
    /// Kept once whole for a call that says what becomes of it (`Uploads::take`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    held: bool,
    /// The sizes of a parcel's files (`Handed`), none for a file alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parts: Vec<u64>,
}

/// An item another library hands over, whose files are the upload's bytes. Kept in a file of its own, as the record is written with every piece.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Handed {
    /// The id the item gets, chosen by the one who sends it: what was sent before is known by it for good.
    pub id: String,
    pub parcel: Parcel,
    /// The original is deleted once it is here.
    pub moving: bool,
    /// Fields whose values may be lost.
    #[serde(default)]
    pub drop_fields: Vec<String>,
    /// The newest row this library had when the transfer began: an item up to it may be this one already.
    #[serde(default)]
    pub known: i64,
    /// The folder here, by its uid, in which it goes or the folders it comes with.
    #[serde(default)]
    pub into: Option<String>,
}

impl Handed {
    /// Whether nothing about it changed since it was begun here.
    fn is(&self, o: &Handed) -> bool {
        self.parcel.stamp == o.parcel.stamp && self.parcel.files == o.parcel.files && self.moving == o.moving && self.drop_fields == o.drop_fields
    }
}

/// An upload as it is kept on disk.
#[derive(Serialize, Deserialize)]
struct Record {
    #[serde(flatten)]
    what: What,
    #[serde(flatten)]
    come: Come,
    /// Where in the store the import was about to put the files, by their numbers.
    #[serde(default, deserialize_with = "one_or_more")]
    going: Vec<String>,
}

/// An upload begun by a Curio that knew no parcels has one path or null.
fn one_or_more<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Going {
        None,
        One(String),
        All(Vec<String>),
    }
    Ok(match Going::deserialize(d)? {
        Going::None => vec![],
        Going::One(path) => vec![path],
        Going::All(paths) => paths,
    })
}

/// What of the file is on disk for certain.
#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
struct Come {
    offset: u64,
    /// CRC-32 of these bytes. The device compares its own: another file can have the same name, size and date.
    #[serde(default)]
    sum: u32,
    /// The one piece of an empty file came, which no offset tells from none.
    #[serde(default)]
    empty: bool,
}

/// A file a device wants to send.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asked {
    key: String,
    name: String,
    size: u64,
    modified: Option<i64>,
    folder: Option<i64>,
    #[serde(default)]
    path: Vec<String>,
    #[serde(default)]
    on_clash: OnClash,
    #[serde(default)]
    skip_identical: bool,
    #[serde(default)]
    held: bool,
    /// The item it is of another library.
    #[serde(default)]
    handed: Option<Handed>,
}

enum Stage {
    Receiving,
    Adding,
    /// `there` as in `parcels::still_has`.
    Added { item: String, outcome: Outcome, there: Vec<i64> },
    /// The library doesn't take the item as it is; nothing of it stays.
    Kept(Kept),
    Failed(String),
    Cancelled,
}

struct Live {
    stage: Stage,
    going: Vec<String>,
    /// An item here that is the one handed over.
    twin: Option<Twin>,
}

impl Live {
    fn at(stage: Stage) -> Mutex<Live> {
        Mutex::new(Live { stage, going: vec![], twin: None })
    }
}

pub struct Upload {
    id: String,
    what: What,
    handed: Option<Handed>,
    /// Whether the library was searched for the item handed over.
    searched: AtomicBool,
    /// Whether its files were found to be what they were to be.
    sound: AtomicBool,
    come: Mutex<Come>,
    /// When it ended, 0 while it goes on.
    ended: AtomicI64,
    /// Held while a piece is written, which may take a while.
    writing: Mutex<()>,
    live: Mutex<Live>,
}

/// Why a request about an upload wasn't followed.
pub enum Refused {
    Unknown,
    /// The next piece begins elsewhere.
    Offset(u64),
    NoSpace,
    Invalid(&'static str),
    Failed(String),
}

impl From<std::io::Error> for Refused {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => Refused::NoSpace,
            _ => Refused::Failed(e.to_string()),
        }
    }
}

/// The uploads of an open library, read from disk when first asked for.
#[derive(Default)]
pub struct Uploads(Mutex<Option<HashMap<String, Arc<Upload>>>>);

fn dir(paths: &LibraryPaths) -> PathBuf {
    paths.root.join("uploading")
}

/// Where the file `n` of an upload waits; one that is no parcel has only the first.
fn part(paths: &LibraryPaths, id: &str, n: usize) -> PathBuf {
    dir(paths).join(if n == 0 { format!("{id}.part") } else { format!("{id}.{n}.part") })
}

/// Where the item handed over is described.
fn description(paths: &LibraryPaths, id: &str) -> PathBuf {
    dir(paths).join(format!("{id}.item"))
}

fn record(paths: &LibraryPaths, id: &str) -> PathBuf {
    dir(paths).join(format!("{id}.json"))
}

fn save(paths: &LibraryPaths, id: &str, r: &Record) -> std::io::Result<()> {
    let to = record(paths, id);
    let tmp = to.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec(r)?)?;
    // a small file is soon sent again, so of its record only where the import puts it has to outlast a power cut
    if r.what.size > SMALL || !r.going.is_empty() {
        f.sync_all()?;
    }
    drop(f);
    std::fs::rename(&tmp, &to)
}

/// The uploads on disk.
fn ids(paths: &LibraryPaths) -> Vec<String> {
    let of = |e: std::fs::DirEntry| e.path().extension().is_some_and(|x| x == "json").then(|| filesystem::stem_of(&e.path())).filter(|id| uid_bytes(id).is_some());
    std::fs::read_dir(dir(paths)).into_iter().flatten().flatten().filter_map(of).collect()
}

/// Their records, without any that can't be read.
fn records(paths: &LibraryPaths) -> Vec<(String, Record)> {
    let read = |id: String| Some((id.clone(), serde_json::from_slice(&std::fs::read(record(paths, &id)).ok()?).ok()?));
    ids(paths).into_iter().filter_map(read).collect()
}

/// Whether an upload got its last piece, or was begun, longer ago than `long`. The files themselves may carry the date they had on the device.
fn quiet(paths: &LibraryPaths, id: &str, long: Duration) -> bool {
    std::fs::metadata(record(paths, id)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > long)
}

/// Drops the uploads that got nothing for a while.
fn drop_old(paths: &LibraryPaths) {
    for id in ids(paths) {
        if quiet(paths, &id, KEPT_FOR) {
            drop_files(paths, &id);
        }
    }
}

/// Files whose record is gone, before anything is received here.
fn drop_strays(paths: &LibraryPaths) {
    for e in std::fs::read_dir(dir(paths)).into_iter().flatten().flatten() {
        let p = e.path();
        let id = e.file_name().to_string_lossy().split('.').next().unwrap_or_default().to_string();
        if p.extension().is_some_and(|x| x == "part" || x == "item" || x == "tmp") && !record(paths, &id).exists() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Whether the file at `path` is the whole of `what`, whose bytes add up to `sum`.
fn is_it(path: &Path, what: &What, sum: u32) -> bool {
    let read = || -> std::io::Result<bool> {
        let mut f = std::fs::File::open(path)?;
        if f.metadata()?.len() != what.size {
            return Ok(false);
        }
        let (mut h, mut bytes) = (crc32fast::Hasher::new(), vec![0; 1 << 20]);
        loop {
            match f.read(&mut bytes)? {
                0 => return Ok(h.finalize() == sum),
                n => h.update(&bytes[..n]),
            }
        }
    };
    read().unwrap_or(false)
}

/// Puts the files back that an import had moved to `going` in the store without their item having been made. Another file put there since stays.
fn take_back(db: &Db, paths: &LibraryPaths, id: &str, what: &What, handed: Option<&Handed>, sum: u32, going: &[String]) {
    if db.asset_by_uid(id).is_some() {
        return;
    }
    for (n, rel) in going.iter().enumerate() {
        let (part, there) = (part(paths, id, n), store::abs(paths, rel));
        let inside = !rel.is_empty() && Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)));
        if !inside || part.exists() || db.placement_at(rel).is_some() {
            continue;
        }
        let ours = match handed {
            Some(h) => h.parcel.files.get(n).is_some_and(|c| std::fs::metadata(&there).is_ok_and(|m| m.len() == c.size) && filesystem::content_hash(&there).is_ok_and(|h| h == c.hash)),
            None => is_it(&there, what, sum),
        };
        if !ours {
            continue;
        }
        if let Err(e) = std::fs::rename(&there, &part) {
            logging::warn(&format!("an upload cut short stays in the library's files as {}: {e}", there.display()));
        }
    }
}

fn read_handed(paths: &LibraryPaths, id: &str) -> Option<Handed> {
    serde_json::from_slice::<Handed>(&std::fs::read(description(paths, id)).ok()?).ok().filter(|h| h.parcel.is_sound())
}

/// Before the store is looked over as a library opens: a file moved there by an import cut short would be taken for one added by hand, and then come in a second time.
pub(crate) fn recover(db: &Db, paths: &LibraryPaths) {
    for (id, r) in records(paths) {
        if r.going.is_empty() || db.asset_by_uid(&id).is_some() {
            continue;
        }
        let handed = if r.what.parts.is_empty() { None } else { read_handed(paths, &id) };
        take_back(db, paths, &id, &r.what, handed.as_ref(), r.come.sum, &r.going);
        if (0..r.going.len()).any(|n| !part(paths, &id, n).exists()) {
            // the device sends it again
            if let Err(e) = save(paths, &id, &Record { come: Come::default(), going: vec![], ..r }) {
                logging::warn(&format!("an upload cut short can't start anew: {e}"));
            }
        }
    }
}

impl Upload {
    fn new(id: String, what: What, handed: Option<Handed>, stage: Stage) -> Upload {
        let ended = if matches!(stage, Stage::Kept(_)) { now_ms() } else { 0 };
        Upload { id, what, handed, searched: false.into(), sound: false.into(), come: Default::default(), ended: ended.into(), writing: Mutex::new(()), live: Live::at(stage) }
    }

    /// How much of each file is there once `offset` bytes came.
    fn ends(&self, mut offset: u64) -> Vec<(usize, u64)> {
        let whole = [self.what.size];
        let sizes = if self.what.parts.is_empty() { whole.as_slice() } else { &self.what.parts };
        let came = sizes.iter().enumerate().map(|(n, &size)| {
            let here = offset.min(size);
            offset -= here;
            (n, here)
        });
        came.filter(|(_, len)| *len > 0).collect()
    }

    fn is_whole(&self) -> bool {
        let come = self.come.lock();
        come.offset == self.what.size && (self.what.size > 0 || come.empty)
    }

    fn left(&self) -> u64 {
        if self.ended.load(Ordering::Relaxed) > 0 { 0 } else { self.what.size - self.come.lock().offset }
    }

    fn save(&self, paths: &LibraryPaths, come: Come, going: Vec<String>) -> std::io::Result<()> {
        save(paths, &self.id, &Record { what: self.what.clone(), come, going })
    }

    /// The parts of a piece that begins at `at`: the number of the file each is of, where in it, and its bytes.
    fn split<'a>(&self, mut at: u64, mut piece: &'a [u8]) -> Vec<(usize, u64, &'a [u8])> {
        let whole = [self.what.size];
        let sizes = if self.what.parts.is_empty() { whole.as_slice() } else { &self.what.parts };
        let mut out = vec![];
        for (n, &size) in sizes.iter().enumerate() {
            if at >= size {
                at -= size;
                continue;
            }
            let (now, rest) = piece.split_at(piece.len().min((size - at) as usize));
            if now.is_empty() {
                break;
            }
            out.push((n, at, now));
            (at, piece) = (0, rest);
        }
        out
    }

    fn files(&self, paths: &LibraryPaths) -> Vec<PathBuf> {
        (0..self.what.parts.len().max(1)).map(|n| part(paths, &self.id, n)).collect()
    }

    fn drop_files(&self, paths: &LibraryPaths) {
        drop_files(paths, &self.id);
    }

    /// Whether the files of an item handed over are what they are to be, read back from the drive since the original may be deleted next. Takes as long as they are large, and is done once.
    pub fn check(&self, paths: &LibraryPaths) -> Result<bool, String> {
        let Some(h) = self.handed.as_ref().filter(|_| !self.sound.load(Ordering::Relaxed)) else { return Ok(true) };
        for (path, c) in self.files(paths).iter().zip(&h.parcel.files) {
            let failed = |e: std::io::Error| format!("what came of {} can't be read: {e}", self.what.name);
            if c.size == 0 {
                std::fs::File::create(path).map_err(failed)?;
            }
            if std::fs::metadata(path).map_err(failed)?.len() != c.size || filesystem::content_hash(path).map_err(failed)? != c.hash {
                return Ok(false);
            }
        }
        self.sound.store(true, Ordering::Relaxed);
        Ok(true)
    }

    /// Whether the library is to be searched now for the item handed over; only one caller is told so, and nothing else is done with the upload until `found`.
    pub fn begin_search(&self) -> bool {
        let mut live = self.live.lock();
        let first = self.handed.is_some() && matches!(live.stage, Stage::Receiving) && self.come.lock().offset == 0 && !self.searched.swap(true, Ordering::Relaxed);
        if first {
            live.stage = Stage::Adding;
        }
        first
    }

    /// Searches it, which may read files.
    pub fn search(&self, db: &Db, paths: &LibraryPaths) -> DbResult<Option<Twin>> {
        self.handed.as_ref().map_or(Ok(None), |h| parcels::twin(db, paths, &self.id, &h.parcel, h.known))
    }

    /// What the search came to. Answers whether the item is to be added without its bytes.
    pub fn found(&self, twin: Option<Twin>) -> bool {
        let mut live = self.live.lock();
        let needed = matches!(twin, None | Some(Twin::Same { lacks_thumb: true, .. }));
        live.twin = twin;
        if needed {
            live.stage = Stage::Receiving;
        }
        !needed
    }

    /// Notes what came, on disk first.
    fn got(&self, paths: &LibraryPaths, come: Come) -> std::io::Result<()> {
        self.save(paths, come, vec![])?;
        *self.come.lock() = come;
        Ok(())
    }

    /// Whether the file is whole and the caller is to have it added; only one caller is told so.
    pub fn take_turn(&self) -> bool {
        let mut live = self.live.lock();
        if matches!(live.stage, Stage::Receiving) && !self.what.held && self.is_whole() {
            live.stage = Stage::Adding;
            return true;
        }
        false
    }

    pub fn state(&self) -> Value {
        let come = *self.come.lock();
        let mut v = json!({"id": self.id, "offset": come.offset, "sum": come.sum, "size": self.what.size});
        if let Some(h) = &self.handed {
            // which state of the item this is about
            v["stamp"] = json!(h.parcel.stamp);
        }
        if self.what.held {
            v["held"] = json!(true);
        }
        v["state"] = json!(match &self.live.lock().stage {
            Stage::Receiving if self.what.held && self.is_whole() => "whole",
            Stage::Receiving => "receiving",
            Stage::Adding => "adding",
            Stage::Added { item, outcome, there } => {
                v["item"] = json!(item);
                v["outcome"] = json!(match outcome {
                    Outcome::New => "new",
                    Outcome::Replaced => "replaced",
                    Outcome::Skipped => "skipped",
                });
                if let Some(h) = &self.handed {
                    v["files"] = json!(h.parcel.files);
                    v["there"] = json!(there);
                }
                "added"
            }
            Stage::Kept(k) => {
                v["kept"] = json!(k);
                "kept"
            }
            Stage::Failed(e) => {
                v["error"] = json!(e);
                "failed"
            }
            Stage::Cancelled => "cancelled",
        });
        v
    }
}

impl Uploads {
    fn all(&self, paths: &LibraryPaths) -> MutexGuard<'_, Option<HashMap<String, Arc<Upload>>>> {
        let mut all = self.0.lock();
        if all.is_none() {
            drop_old(paths);
            drop_strays(paths);
            let known = records(paths).into_iter().filter_map(|(id, r)| {
                let handed = read_handed(paths, &id);
                if !r.what.parts.is_empty() && handed.is_none() {
                    drop_files(paths, &id);
                    return None;
                }
                let up = Upload::new(id.clone(), r.what, handed, Stage::Receiving);
                // one moved into the store and not taken back has its item
                let there = |(n, len): (usize, u64)| std::fs::metadata(part(paths, &id, n)).is_ok_and(|m| m.len() >= len) || !r.going.is_empty();
                if r.come.offset <= up.what.size && up.ends(r.come.offset).into_iter().all(there) {
                    *up.come.lock() = r.come;
                }
                up.live.lock().going = r.going;
                Some((id, Arc::new(up)))
            });
            *all = Some(known.collect());
        }
        all
    }

    pub fn find(&self, paths: &LibraryPaths, id: &str) -> Result<Arc<Upload>, Refused> {
        self.all(paths).as_ref().and_then(|a| a.get(id).cloned()).ok_or(Refused::Unknown)
    }

    /// Every file that came whole and still waits to be added.
    pub fn waiting(&self, paths: &LibraryPaths) -> Vec<Arc<Upload>> {
        self.all(paths).iter().flat_map(|a| a.values()).filter(|u| u.take_turn()).cloned().collect()
    }

    /// Drops the uploads nobody went on with.
    pub fn tidy(&self, paths: &LibraryPaths) {
        let mut all = self.all(paths);
        drop_old(paths);
        if let Some(a) = all.as_mut() {
            a.retain(|id, u| !matches!(u.live.lock().stage, Stage::Receiving | Stage::Failed(_)) || record(paths, id).exists());
        }
    }

    /// Begins an upload, or goes on with the one the device began before under the same key. It ends with a piece, if an empty one: were it to end here, a device that missed the answer would begin another.
    pub fn begin(&self, db: &Db, paths: &LibraryPaths, asked: Asked) -> Result<Arc<Upload>, Refused> {
        if asked.name.trim().is_empty() || asked.key.is_empty() || asked.key.len() > 32 << 10 || asked.path.len() > 64 {
            return Err(Refused::Invalid("An upload needs a name and a key"));
        }
        let id = match &asked.handed {
            Some(h) if uid_bytes(&h.id).is_none() || h.id.bytes().any(|b| b.is_ascii_uppercase()) || !h.parcel.is_sound() || h.parcel.files.iter().try_fold(0u64, |sum, c| sum.checked_add(c.size)) != Some(asked.size) => return Err(Refused::Invalid("The item doesn't fit its files")),
            Some(h) => h.id.clone(),
            None => new_uid(),
        };
        let mut all = self.all(paths);
        let all = all.get_or_insert_default();
        let now = now_ms();
        all.retain(|_, u| !matches!(u.ended.load(Ordering::Relaxed), 1.. if now - u.ended.load(Ordering::Relaxed) > REMEMBERED_MS));
        if let Some(h) = &asked.handed {
            if let Some(u) = all.get(&id) {
                let mut live = u.live.lock();
                let same = u.handed.as_ref().is_some_and(|have| have.is(h));
                // what is being made of it can't be stopped, and is told apart from what comes now once it is there
                if matches!(live.stage, Stage::Adding) || (same && matches!(live.stage, Stage::Receiving | Stage::Added { .. })) {
                    drop(live);
                    return Ok(u.clone());
                }
                if same && matches!(live.stage, Stage::Failed(_)) {
                    live.stage = Stage::Receiving;
                    drop(live);
                    return Ok(u.clone());
                }
                live.stage = Stage::Cancelled;
                drop(live);
                let gone = u.clone();
                let _writing = gone.writing.lock();
                gone.drop_files(paths);
                all.remove(&id);
            }
            let kept = |reason: &str, fields| Some(Kept { index: 0, reason: reason.into(), fields, error: None });
            let lost = if h.moving { parcels::lost_fields(db, &h.parcel, &h.drop_fields) } else { vec![] };
            let placeless = h.into.as_ref().is_some_and(|f| db.folder_by_uid(f).is_ok_and(|f| f.is_none()));
            if let Some(kept) = if placeless { kept("folder", vec![]) } else if lost.is_empty() { None } else { kept("fields", lost) } {
                let what = What { key: asked.key, name: asked.name, size: asked.size, modified: None, folder: None, path: vec![], on_clash: OnClash::Keep, skip_identical: false, held: false, parts: vec![] };
                let up = Arc::new(Upload::new(id.clone(), what, None, Stage::Kept(kept)));
                all.insert(id, up.clone());
                return Ok(up);
            }
        } else if let Some(u) = all.values().find(|u| u.ended.load(Ordering::Relaxed) == 0 && u.what.size == asked.size && u.what.key == asked.key) {
            let mut live = u.live.lock();
            if matches!(live.stage, Stage::Failed(_)) {
                live.stage = Stage::Receiving;
            }
            return Ok(u.clone());
        }
        let folder = match asked.folder {
            Some(id) => Some(db.conn.query_row("SELECT uid_text(uid) FROM folders WHERE id = ?", [id], |r| r.get::<_, String>(0)).map_err(|_| Refused::Invalid("The folder is no longer there"))?),
            None => None,
        };
        std::fs::create_dir_all(dir(paths))?;
        // one left behind keeps no room from the others; if it goes on, its pieces find out whether there still is some
        let coming: u64 = all.values().filter(|u| u.left() > 0 && !quiet(paths, &u.id, ACTIVE)).map(|u| u.left()).sum();
        if filesystem::free_space(&paths.root).is_some_and(|free| free < coming.saturating_add(asked.size).saturating_add(SPARE)) {
            return Err(Refused::NoSpace);
        }
        let path = asked.path.into_iter().filter(|p| !p.trim().is_empty() && p != "." && p != "..").collect();
        let parts = asked.handed.iter().flat_map(|h| &h.parcel.files).map(|c| c.size).collect();
        let what = What { key: asked.key, name: asked.name, size: asked.size, modified: asked.modified, folder, path, on_clash: asked.on_clash, skip_identical: asked.skip_identical, held: asked.held && asked.handed.is_none(), parts };
        if let Some(h) = &asked.handed {
            std::fs::write(description(paths, &id), serde_json::to_vec(h).map_err(std::io::Error::from)?)?;
        }
        let up = Arc::new(Upload::new(id, what, asked.handed, Stage::Receiving));
        up.save(paths, Come::default(), vec![])?;
        all.insert(up.id.clone(), up.clone());
        Ok(up)
    }

    /// Writes the piece that begins at `at`. Its end counts as received once it is on disk.
    pub fn append(&self, paths: &LibraryPaths, id: &str, at: u64, piece: &[u8]) -> Result<Arc<Upload>, Refused> {
        let up = self.find(paths, id)?;
        let writing = up.writing.lock();
        match up.live.lock().stage {
            Stage::Cancelled => return Err(Refused::Unknown),
            // an answer that got lost, or the same upload from another tab
            Stage::Adding | Stage::Added { .. } | Stage::Kept(_) => return Err(Refused::Offset(up.what.size)),
            Stage::Receiving | Stage::Failed(_) => {}
        }
        let come = *up.come.lock();
        if at != come.offset {
            return Err(Refused::Offset(come.offset));
        }
        if piece.len() as u64 > up.what.size - at {
            return Err(Refused::Invalid("The piece goes past the end of the file"));
        }
        if !piece.is_empty() {
            if filesystem::free_space(&paths.root).is_some_and(|free| free < SPARE + piece.len() as u64) {
                return Err(Refused::NoSpace);
            }
            for (n, at, bytes) in up.split(at, piece) {
                let mut f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(part(paths, id, n))?;
                let there = f.metadata()?.len();
                if there < at {
                    *up.come.lock() = Come::default();
                    return Err(Refused::Offset(0));
                }
                f.seek(SeekFrom::Start(at))?;
                f.write_all(bytes)?;
                f.sync_data()?;
            }
            let mut sum = crc32fast::Hasher::new_with_initial(come.sum);
            sum.update(piece);
            up.got(paths, Come { offset: at + piece.len() as u64, sum: sum.finalize(), empty: false })?;
        } else if up.what.size == 0 {
            up.got(paths, Come { empty: true, ..come })?;
        }
        drop(writing);
        Ok(up)
    }

    /// The file of a whole upload that was held for a call, which is the caller's from now on to move or delete.
    pub fn take(&self, paths: &LibraryPaths, id: &str) -> Result<PathBuf, String> {
        let gone = || format!("No upload {id}: it was used, or isn't whole");
        let up = self.find(paths, id).map_err(|_| gone())?;
        let _writing = up.writing.lock();
        let mut live = up.live.lock();
        if !up.what.held || !matches!(live.stage, Stage::Receiving) || !up.is_whole() {
            return Err(gone());
        }
        live.stage = Stage::Cancelled;
        up.ended.store(now_ms(), Ordering::Relaxed);
        if let Err(e) = std::fs::remove_file(record(paths, id)) {
            logging::warn(&format!("the record of an upload stays behind: {e}"));
        }
        Ok(part(paths, id, 0))
    }

    /// Drops an upload and what came of it. One being added, or added, stays.
    pub fn cancel(&self, paths: &LibraryPaths, id: &str) -> Result<Arc<Upload>, Refused> {
        let up = self.find(paths, id)?;
        let writing = up.writing.lock();
        let mut live = up.live.lock();
        let going_on = matches!(live.stage, Stage::Receiving | Stage::Failed(_));
        if going_on {
            live.stage = Stage::Cancelled;
            up.ended.store(now_ms(), Ordering::Relaxed);
        }
        drop(live);
        if going_on {
            drop_files(paths, id);
        }
        drop(writing);
        Ok(up)
    }
}

/// The record goes last: without its file it says that nothing came yet.
fn drop_files(paths: &LibraryPaths, id: &str) {
    let parts = serde_json::from_slice::<Record>(&std::fs::read(record(paths, id)).unwrap_or_default()).map_or(1, |r| r.what.parts.len().max(1));
    for f in (0..parts).map(|n| part(paths, id, n)).chain([description(paths, id), record(paths, id)]) {
        if let Err(e) = std::fs::remove_file(&f).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) {
            logging::warn(&format!("{} stays behind: {e}", f.display()));
        }
    }
}

/// Adds an item handed over with all it has, or completes the one here that is the same.
fn add_handed(db: &mut Db, ctx: &Ctx, up: &Upload, h: &Handed) -> DbResult<Changed> {
    let before = db.list_sizes()?;
    let paths = &ctx.paths;
    let mut twin = up.live.lock().twin.clone();
    let made = (|| {
        // made, but Curio ended before that could be noted; it was made whole
        if let Some(id) = db.asset_by_uid(&up.id).filter(|_| twin.is_none()) {
            return Ok(Arrival::New(id));
        }
        if up.is_whole() && !up.check(paths)? {
            return Ok(Arrival::Kept(Kept { index: 0, reason: "changed".into(), fields: vec![], error: None }));
        }
        // Curio ended since the library was searched
        if !up.searched.swap(true, Ordering::Relaxed) {
            twin = up.search(db, paths)?;
        }
        let going = |n: usize, rel: &str| {
            let list = {
                let mut live = up.live.lock();
                let all = live.going.len().max(n + 1);
                live.going.resize(all, String::new());
                live.going[n] = rel.to_string();
                live.going.clone()
            };
            let come = *up.come.lock();
            up.save(paths, come, list).map_err(|e| e.to_string())
        };
        let how = Receive { uid: &up.id, twin, into: h.into.as_deref(), moving: h.moving, dropped: &h.drop_fields, style: ctx.settings.read().name_suffix, going: &going };
        parcels::receive(db, paths, &h.parcel, &up.files(paths), how)
    })();
    let uid = |id: AssetId| -> DbResult<String> { Ok(db.uids(&[id])?.into_iter().next().map(|u| u.1).unwrap_or_default()) };
    let (stage, changed) = match made {
        Ok(Arrival::New(id)) => (Stage::Added { item: uid(id)?, outcome: Outcome::New, there: db.change_times(id)? }, Changed::added(&[id], "window")),
        // they were compared before now
        Ok(Arrival::Known(id)) => (Stage::Added { item: uid(id)?, outcome: Outcome::Skipped, there: vec![] }, Changed::items(&[id])),
        Ok(Arrival::Kept(k)) => (Stage::Kept(k), Changed::default()),
        Err(e) => {
            fail(db, paths, up, e);
            return Ok(Changed::default());
        }
    };
    up.drop_files(paths);
    let kept = matches!(stage, Stage::Kept(_));
    up.live.lock().stage = stage;
    up.ended.store(now_ms(), Ordering::Relaxed);
    if kept {
        return Ok(changed);
    }
    ctx.thumbs_wanted.store(true, Ordering::Relaxed);
    Ok(changed.with(Parts::TAGS | Parts::FOLDERS).with(edits::new_lists(db, before)?))
}

/// Notes why a whole upload couldn't be added, with its files back where they can be tried again.
fn fail(db: &Db, paths: &LibraryPaths, up: &Upload, e: String) {
    logging::error(&format!("{}, sent from another device, couldn't be added: {e}", up.what.name));
    let mut live = up.live.lock();
    let mut come = up.come.lock();
    let going = std::mem::take(&mut live.going);
    take_back(db, paths, &up.id, &up.what, up.handed.as_ref(), come.sum, &going);
    // one that is gone can be sent again
    if up.ends(come.offset).into_iter().any(|(n, len)| std::fs::metadata(part(paths, &up.id, n)).map_or(0, |m| m.len()) < len) {
        *come = Come::default();
    }
    live.twin = None;
    live.stage = Stage::Failed(e);
}

/// Adds a whole file to the library, on the library's job thread. What stops it is told to the device that sent it.
pub fn add(db: &mut Db, ctx: &Ctx, up: &Upload) -> DbResult<Changed> {
    if let Some(h) = &up.handed {
        return add_handed(db, ctx, up, h);
    }
    let before = db.list_sizes()?;
    let paths = &ctx.paths;
    let made = import(db, ctx, up).and_then(|(id, outcome)| Ok((id, outcome, db.uids(&[id])?.into_iter().next().map(|u| u.1).unwrap_or_default())));
    let (id, outcome, item) = match made {
        Ok(m) => m,
        Err(e) => {
            fail(db, paths, up, e);
            return Ok(Changed::default());
        }
    };
    drop_files(paths, &up.id);
    let mut changed = match outcome {
        Outcome::New => {
            // a file whose companion came before it, or after
            let pairs = companions::after_store_items(db, paths, &[id], &ctx.scan_options().companions).unwrap_or_else(|e| {
                logging::warn(&format!("grouping {}: {e}", up.what.name));
                vec![]
            });
            let member = pairs.iter().any(|p| p.1 == id);
            let grown: Vec<AssetId> = pairs.iter().map(|p| p.0).filter(|i| *i != id).collect();
            let added = if member { Changed::default() } else { Changed::added(&[id], "window") };
            if grown.is_empty() { added } else { added.and(Changed::items(&grown)) }
        }
        Outcome::Replaced => Changed::files(&[id]),
        Outcome::Skipped => Changed::default(),
    };
    if outcome != Outcome::Skipped {
        ctx.thumbs_wanted.store(true, Ordering::Relaxed);
        changed = changed.with(edits::new_lists(db, before)?);
    }
    up.live.lock().stage = Stage::Added { item, outcome, there: vec![] };
    up.ended.store(now_ms(), Ordering::Relaxed);
    Ok(changed)
}

fn import(db: &mut Db, ctx: &Ctx, up: &Upload) -> DbResult<(AssetId, Outcome)> {
    // added, but Curio ended before that could be noted
    if let Some(id) = db.asset_by_uid(&up.id) {
        return Ok((id, Outcome::New));
    }
    let (paths, what) = (&ctx.paths, &up.what);
    let style = ctx.settings.read().name_suffix;
    let file = part(paths, &up.id, 0);
    let mut f = std::fs::OpenOptions::new();
    let f = f.create(what.size == 0).truncate(false).write(true).open(&file).map_err(|e| format!("what came of {} can't be read: {e}", what.name))?;
    parcels::date(&file, what.modified);
    if f.metadata().map_err(|e| e.to_string())?.len() != what.size {
        return Err(format!("{} came incomplete", what.name));
    }
    drop(f);
    // the library's top level where the folder was deleted meanwhile
    let folder: Option<i64> = match &what.folder {
        Some(uid) => db.folder_by_uid(uid)?,
        None => None,
    };
    let folder = folder_chain(db, folder, what.path.iter().map(String::as_str), None)?;
    let held = |db: &Db| store::clash_path(db, folder, &what.name).and_then(|rel| db.member_placement_at(&rel, folder)).map(|p| p.asset_id);
    if let Some(id) = held(db).filter(|_| what.skip_identical && identical_there(db, paths, &file, &what.name, folder)) {
        return Ok((id, Outcome::Skipped));
    }
    // a replaced file's new content is copied, so a replace cut short finds it here and runs again
    let src = if what.on_clash == OnClash::Replace && held(db).is_some() { Incoming::File(&file) } else { Incoming::Moved(&file) };
    let going = |rel: &str| {
        up.live.lock().going = vec![rel.to_string()];
        let come = *up.come.lock();
        up.save(paths, come, vec![rel.to_string()]).map_err(|e| e.to_string())
    };
    import_promised(db, paths, src, &what.name, folder, what.on_clash, style, Promised { uid: Some(&up.id), going: &going })
}

/// A file a device is about to send, before it does.
#[derive(Deserialize)]
pub struct Coming {
    name: String,
    size: u64,
    #[serde(default)]
    path: Vec<String>,
}

/// What would become of `files` in `folder`, by their place in the list: `policy` is the library's for names already taken, `taken` has those that are, with whether the item there has the same size, and `ignored` those Curio leaves out of a folder it takes in.
pub fn plan(db: &Db, paths: &LibraryPaths, policy: &str, files: &[Coming], folder: Option<i64>) -> DbResult<Value> {
    let mut at: HashMap<&[String], Option<Option<i64>>> = HashMap::new();
    let (mut taken, mut ignored) = (vec![], vec![]);
    for (i, f) in files.iter().enumerate() {
        if !f.path.is_empty() && f.path.iter().chain([&f.name]).any(|n| filesystem::is_ignored_name(n)) {
            ignored.push(i);
            continue;
        }
        let folder = match at.get(f.path.as_slice()) {
            Some(known) => *known,
            None => {
                let mut found = Some(folder);
                for name in &f.path {
                    let Some(parent) = found else { break };
                    found = db.child_folder(parent, name)?.map(Some);
                }
                at.insert(&f.path, found);
                found
            }
        };
        // a folder not made yet has nothing in it
        let Some(folder) = folder else { continue };
        let there = store::clash_path(db, folder, &f.name).filter(|rel| db.member_placement_at(rel, folder).is_some());
        if let Some(rel) = there {
            taken.push(json!([i, std::fs::metadata(store::abs(paths, &rel)).is_ok_and(|m| m.len() == f.size)]));
        }
    }
    Ok(json!({"policy": policy, "taken": taken, "ignored": ignored}))
}
