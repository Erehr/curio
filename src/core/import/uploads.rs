//! Files another device sends a piece at a time. What came so far waits in `<library>/uploading`, on the library's own drive, beside a record of what the file is to become. Once whole it is added as one item, whose id was given out as the upload began: however often either side is cut off, that id says whether the item is in.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use parking_lot::{Mutex, MutexGuard};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::db::{Db, DbResult};
use crate::core::grouping::companions;
use crate::core::import::{folder_chain, identical_there, import_promised, Incoming, Outcome, Promised};
use crate::core::library::changes::Changed;
use crate::core::library::edits;
use crate::core::library::paths::LibraryPaths;
use crate::core::library::Ctx;
use crate::core::model::{new_uid, now_ms, uid_bytes, AssetId};
use crate::core::store::{self, OnClash};
use crate::core::system::{filesystem, logging};

/// An upload nobody went on with is dropped after this long.
const KEPT: Duration = Duration::from_secs(7 * 86400);
/// How long after its last piece an upload still has the room for the rest kept free.
const ACTIVE: Duration = Duration::from_secs(600);
/// How long an ended upload still says how it ended, for a device that missed the answer.
const REMEMBERED_MS: i64 = 3_600_000;
/// Left free on the drive for the database and thumbnails.
const SPARE: u64 = 100 << 20;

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
}

/// An upload as it is kept on disk.
#[derive(Serialize, Deserialize)]
struct Record {
    #[serde(flatten)]
    what: What,
    #[serde(flatten)]
    come: Come,
    /// Where in the store the import was about to put the file.
    going: Option<String>,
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
}

enum Stage {
    Receiving,
    Adding,
    Added { item: String, outcome: Outcome },
    Failed(String),
    Cancelled,
}

struct Live {
    stage: Stage,
    going: Option<String>,
}

pub struct Upload {
    id: String,
    what: What,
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

fn part(paths: &LibraryPaths, id: &str) -> PathBuf {
    dir(paths).join(format!("{id}.part"))
}

fn record(paths: &LibraryPaths, id: &str) -> PathBuf {
    dir(paths).join(format!("{id}.json"))
}

fn save(paths: &LibraryPaths, id: &str, r: &Record) -> std::io::Result<()> {
    let to = record(paths, id);
    let tmp = to.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec(r)?)?;
    f.sync_all()?;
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
        if quiet(paths, &id, KEPT) {
            drop_files(paths, &id);
        }
    }
}

/// Files whose record is gone, before anything is received here.
fn drop_strays(paths: &LibraryPaths) {
    for e in std::fs::read_dir(dir(paths)).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "part" || x == "tmp") && !p.with_extension("json").exists() {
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

/// Puts a file back that an import had moved to `rel` in the store without its item having been made. Another file put there since stays.
fn take_back(db: &Db, paths: &LibraryPaths, id: &str, what: &What, sum: u32, rel: &str) {
    let part = part(paths, id);
    let inside = Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)));
    if !inside || part.exists() || db.asset_by_uid(id).is_some() || db.placement_at(rel).is_some() {
        return;
    }
    let there = store::abs(paths, rel);
    if is_it(&there, what, sum) {
        if let Err(e) = std::fs::rename(&there, &part) {
            logging::warn(&format!("an upload cut short stays in the library's files as {}: {e}", there.display()));
        }
    }
}

/// Before the store is looked over as a library opens: a file moved there by an import cut short would be taken for one added by hand, and then come in a second time.
pub(crate) fn recover(db: &Db, paths: &LibraryPaths) {
    for (id, r) in records(paths) {
        let Some(rel) = r.going.as_ref().filter(|_| db.asset_by_uid(&id).is_none()) else { continue };
        take_back(db, paths, &id, &r.what, r.come.sum, rel);
        if !part(paths, &id).exists() {
            // the device sends it again
            if let Err(e) = save(paths, &id, &Record { come: Come::default(), going: None, ..r }) {
                logging::warn(&format!("an upload cut short can't start anew: {e}"));
            }
        }
    }
}

impl Upload {
    fn is_whole(&self) -> bool {
        let come = self.come.lock();
        come.offset == self.what.size && (self.what.size > 0 || come.empty)
    }

    fn left(&self) -> u64 {
        if self.ended.load(Ordering::Relaxed) > 0 { 0 } else { self.what.size - self.come.lock().offset }
    }

    fn save(&self, paths: &LibraryPaths, come: Come, going: Option<String>) -> std::io::Result<()> {
        save(paths, &self.id, &Record { what: self.what.clone(), come, going })
    }

    /// Notes what came, on disk first.
    fn got(&self, paths: &LibraryPaths, come: Come) -> std::io::Result<()> {
        self.save(paths, come, None)?;
        *self.come.lock() = come;
        Ok(())
    }

    /// Whether the file is whole and the caller is to have it added; only one caller is told so.
    pub fn take_turn(&self) -> bool {
        let mut live = self.live.lock();
        if matches!(live.stage, Stage::Receiving) && self.is_whole() {
            live.stage = Stage::Adding;
            return true;
        }
        false
    }

    pub fn state(&self) -> Value {
        let come = *self.come.lock();
        let mut v = json!({"id": self.id, "offset": come.offset, "sum": come.sum, "size": self.what.size});
        v["state"] = json!(match &self.live.lock().stage {
            Stage::Receiving => "receiving",
            Stage::Adding => "adding",
            Stage::Added { item, outcome } => {
                v["item"] = json!(item);
                v["outcome"] = json!(match outcome {
                    Outcome::New => "new",
                    Outcome::Replaced => "replaced",
                    Outcome::Skipped => "skipped",
                });
                "added"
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
            let known = records(paths).into_iter().map(|(id, r)| {
                let there = std::fs::metadata(part(paths, &id)).map(|m| m.len());
                // one moved into the store and not taken back has its item
                let kept = r.come.offset <= r.what.size && there.map_or(r.come.offset == 0 || r.going.is_some(), |n| n >= r.come.offset);
                let come = if kept { r.come } else { Come::default() };
                let up = Upload { id: id.clone(), come: Mutex::new(come), what: r.what, ended: 0.into(), writing: Mutex::new(()), live: Mutex::new(Live { stage: Stage::Receiving, going: r.going }) };
                (id, Arc::new(up))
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
        let mut all = self.all(paths);
        let all = all.get_or_insert_default();
        let now = now_ms();
        all.retain(|_, u| !matches!(u.ended.load(Ordering::Relaxed), 1.. if now - u.ended.load(Ordering::Relaxed) > REMEMBERED_MS));
        if let Some(u) = all.values().find(|u| u.ended.load(Ordering::Relaxed) == 0 && u.what.size == asked.size && u.what.key == asked.key) {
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
        let what = What { key: asked.key, name: asked.name, size: asked.size, modified: asked.modified, folder, path, on_clash: asked.on_clash, skip_identical: asked.skip_identical };
        let up = Arc::new(Upload { id: new_uid(), what, come: Default::default(), ended: 0.into(), writing: Mutex::new(()), live: Mutex::new(Live { stage: Stage::Receiving, going: None }) });
        up.save(paths, Come::default(), None)?;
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
            Stage::Adding | Stage::Added { .. } => return Err(Refused::Offset(up.what.size)),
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
            let mut f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(part(paths, id))?;
            let there = f.metadata()?.len();
            if there < at {
                *up.come.lock() = Come::default();
                return Err(Refused::Offset(0));
            }
            f.seek(SeekFrom::Start(at))?;
            f.write_all(piece)?;
            f.sync_data()?;
            let mut sum = crc32fast::Hasher::new_with_initial(come.sum);
            sum.update(piece);
            up.got(paths, Come { offset: at + piece.len() as u64, sum: sum.finalize(), empty: false })?;
        } else if up.what.size == 0 {
            up.got(paths, Come { empty: true, ..come })?;
        }
        drop(writing);
        Ok(up)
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
    for f in [part(paths, id), record(paths, id)] {
        if let Err(e) = std::fs::remove_file(&f).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) {
            logging::warn(&format!("{} stays behind: {e}", f.display()));
        }
    }
}

/// Adds a whole file to the library, on the library's job thread. What stops it is told to the device that sent it.
pub fn add(db: &mut Db, ctx: &Ctx, up: &Upload) -> DbResult<Changed> {
    let before = db.list_sizes()?;
    let paths = &ctx.paths;
    let made = import(db, ctx, up).and_then(|(id, outcome)| Ok((id, outcome, db.uids(&[id])?.into_iter().next().map(|u| u.1).unwrap_or_default())));
    let (id, outcome, item) = match made {
        Ok(m) => m,
        Err(e) => {
            logging::error(&format!("{}, sent from another device, couldn't be added: {e}", up.what.name));
            let mut live = up.live.lock();
            let mut come = up.come.lock();
            if let Some(rel) = live.going.take() {
                take_back(db, paths, &up.id, &up.what, come.sum, &rel);
            }
            // one that is gone can be sent again
            if std::fs::metadata(part(paths, &up.id)).map_or(0, |m| m.len()) < come.offset {
                *come = Come::default();
            }
            live.stage = Stage::Failed(e);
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
    up.live.lock().stage = Stage::Added { item, outcome };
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
    let file = part(paths, &up.id);
    let mut f = std::fs::OpenOptions::new();
    let f = f.create(what.size == 0).truncate(false).write(true).open(&file).map_err(|e| format!("what came of {} can't be read: {e}", what.name))?;
    if let Some(t) = what.modified.filter(|t| *t > 0).and_then(|t| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(t as u64))) {
        let _ = f.set_modified(t);
    }
    if f.metadata().map_err(|e| e.to_string())?.len() != what.size {
        return Err(format!("{} came incomplete", what.name));
    }
    drop(f);
    // the library's top level where the folder was deleted meanwhile
    let folder: Option<i64> = match &what.folder {
        Some(uid) => db.conn.query_row("SELECT id FROM folders WHERE uid = uid_bytes(?)", [uid], |r| r.get(0)).optional().map_err(|e| e.to_string())?,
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
        up.live.lock().going = Some(rel.to_string());
        let come = *up.come.lock();
        up.save(paths, come, Some(rel.to_string())).map_err(|e| e.to_string())
    };
    import_promised(db, paths, src, &what.name, folder, what.on_clash, style, Promised { uid: &up.id, going: &going })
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
