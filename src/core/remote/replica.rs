//! A copy of another computer's library on this one: its database, page for page (`snapshot` is the other end), in a folder that is never taken for a library.
//! `copy.json` names the database file in use. A sync writes another one and names that instead once it is whole and checked, so the old copy stays usable until then and after any interruption.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::http::Method;
use base64::prelude::{Engine, BASE64_STANDARD};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::api::ApiError;
use crate::core::db::{schema::SCHEMA_VERSION, CopyFiles, Db};
use crate::core::model::now_ms;
use crate::core::remote::away;
use crate::core::remote::client::Link;
use crate::core::remote::copies::too_old;
use crate::core::remote::network::Place;
use crate::core::remote::snapshot::{group_hashes, page_hashes, whole, About, Hash, GROUP, GROUPS_AT_ONCE, PAGES_AT_ONCE};
use crate::core::said::Said;
use crate::core::session::Session;
use crate::core::system::{app_dirs, filesystem, logging};

const STATE: &str = "copy.json";
/// What the library's process answers from elsewhere than its database, by the names it is asked for.
const EXTRAS: &str = "extras.json";
/// The file a sync writes; one left by an interruption is gone on from.
const PART: &str = "next.part";
const NAMED: &str = "copy-";
/// The files kept beside a library's database (`reads::library_json`).
pub(super) const LIBRARY_FILES: [&str; 3] = ["actions", "filter-sets", "layout"];
/// Beside a database file, locked while it is read.
const READ_LOCK: &str = "read";
/// Left free on the drive.
pub(super) const SPARE_SPACE: u64 = 256 << 20;
/// How often a sync begins again when the snapshot it reads is gone.
const TRIES: u32 = 4;

/// The folder of the copy of one library.
#[derive(Clone, Debug)]
pub(crate) struct Replica {
    pub(crate) place: Place,
    pub(crate) dir: PathBuf,
}

/// `copy.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct State {
    /// The database file in use.
    pub(crate) file: String,
    /// Names its content (`snapshot::whole`).
    pub(crate) hash: String,
    pub(crate) schema: i64,
    pub(crate) bytes: u64,
    /// When the other computer last had just this, by the clock here.
    pub(crate) current: i64,
}

/// A copy opened for reading.
pub(crate) struct Opened {
    pub(crate) db: PathBuf,
    pub(crate) files: Arc<CopyFiles>,
}

impl Opened {
    pub(crate) fn read(&self) -> Result<Db, String> {
        Db::open_copy(&self.db, self.files.clone())
    }
}

/// Where the copies of libraries on other computers are, a folder for each.
fn copies() -> PathBuf {
    app_dirs::data_dir().join("network")
}

fn locked_shared(path: &Path) -> std::io::Result<File> {
    let file = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(path)?;
    file.lock_shared()?;
    Ok(file)
}

pub(super) fn no_space(here: bool, computer: &str) -> ApiError {
    if here {
        return ApiError::said("no_space", Said::new("errors.copy.noSpace", Value::Null, "This device doesn't have enough free space for the copy."));
    }
    ApiError::said("no_space", Said::new("errors.copy.noSpaceThere", json!({"computer": computer}), format!("The drive with the library on {computer} doesn't have enough free space to copy its database.")))
}

/// What a failed write says; a full drive is named as such.
pub(super) fn failed(e: std::io::Error) -> ApiError {
    // ERROR_DISK_FULL and ERROR_HANDLE_DISK_FULL, or ENOSPC
    if e.kind() == std::io::ErrorKind::StorageFull || (cfg!(windows) && matches!(e.raw_os_error(), Some(39 | 112))) {
        return no_space(true, "");
    }
    ApiError::said("failed", Said::new("errors.copy.failed", json!({"problem": e.to_string()}), format!("The copy couldn't be updated: {e}")))
}

fn damaged(what: &str) -> ApiError {
    failed(std::io::Error::other(what.to_string()))
}

impl Replica {
    pub(crate) fn of(place: &Place) -> Replica {
        Replica { place: place.clone(), dir: copies().join(place.name()).join("copy") }
    }

    /// The files of items, by their ids (`CopyFiles::of`).
    pub(crate) fn files(&self) -> PathBuf {
        self.dir.join("files")
    }

    pub(crate) fn thumbs(&self) -> PathBuf {
        self.dir.join("thumbs")
    }

    pub(crate) fn artwork(&self) -> PathBuf {
        self.dir.join("artwork")
    }

    /// What is made of the files here, or was made of them on the other computer because this one can't.
    pub(crate) fn previews(&self) -> PathBuf {
        self.dir.join("previews")
    }

    pub(crate) fn tmp(&self) -> PathBuf {
        self.dir.join("tmp")
    }

    pub(crate) fn state(&self) -> Option<State> {
        let state: State = serde_json::from_slice(&std::fs::read(self.dir.join(STATE)).ok()?).ok()?;
        // it names a file in this folder and nothing else
        let plain = state.file.strip_prefix(NAMED).and_then(|n| n.strip_suffix(".db")).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric()));
        Some(state).filter(|_| plain)
    }

    fn note(&self, state: &State) -> std::io::Result<()> {
        let tmp = self.dir.join(format!("{STATE}.tmp"));
        let mut f = File::create(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(state)?)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(tmp, self.dir.join(STATE))
    }

    fn read_lock(db: &Path) -> PathBuf {
        db.with_extension(READ_LOCK)
    }

    pub(crate) fn open(&self) -> Option<Opened> {
        for _ in 0..5 {
            let state = self.state()?;
            let db = self.dir.join(&state.file);
            let reading = locked_shared(&Self::read_lock(&db)).ok()?;
            // a sync may have moved on before the lock was there
            if self.state()?.file == state.file && db.is_file() {
                return Some(Opened { db, files: Arc::new(CopyFiles { dir: self.files(), _reading: Some(reading), edited: false }) });
            }
        }
        None
    }

    /// Shows the copy in `session` as it is now; false when there is none that can be read.
    pub(crate) fn show_in(&self, session: &Session) -> bool {
        let shown = session.db_path.read().clone();
        if self.state().is_some_and(|s| shown == Some(self.dir.join(s.file))) {
            return true;
        }
        let Some(now) = self.open().filter(|o| o.read().is_ok()) else { return shown.is_some() };
        let set = |to: &RwLock<Option<PathBuf>>, path: PathBuf| *to.write() = Some(path);
        session.show_copy(Some((now.db, now.files)));
        set(&session.thumbs_dir, self.thumbs());
        set(&session.artwork_dir, self.artwork());
        set(&session.tmp_dir, self.tmp());
        set(&session.previews_dir, self.previews());
        true
    }

    /// Database files no longer in use, newest first, that nothing reads; each is locked for as long as its lock is held.
    fn spares(&self, current: &str) -> Vec<(PathBuf, File)> {
        let mut out: Vec<_> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().strip_prefix(NAMED).is_some_and(|n| n.ends_with(".db")) && e.file_name().to_string_lossy() != current)
            .filter_map(|e| {
                let lock = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(Self::read_lock(&e.path())).ok()?;
                lock.try_lock().ok()?;
                Some((e.metadata().and_then(|m| m.modified()).ok(), e.path(), lock))
            })
            .collect();
        out.sort_by_key(|(at, ..)| std::cmp::Reverse(*at));
        out.into_iter().map(|(_, path, lock)| (path, lock)).collect()
    }

    /// The file to bring up to date: what an interrupted sync left, the database before the one in use, or a copy of that. Any content will do, since only what differs is fetched; the nearer it is, the less that is.
    fn base(&self, current: Option<&State>, size: u64) -> Result<PathBuf, ApiError> {
        let part = self.dir.join(PART);
        let room = |more: u64| filesystem::free_space(&self.dir).is_none_or(|free| free >= more + SPARE_SPACE);
        if let Ok(m) = std::fs::metadata(&part) {
            return if room(size.saturating_sub(m.len())) { Ok(part) } else { Err(no_space(true, "")) };
        }
        let current_name = current.map_or("", |s| s.file.as_str());
        for (spare, lock) in self.spares(current_name) {
            if std::fs::rename(&spare, &part).is_ok() {
                drop(lock);
                let _ = std::fs::remove_file(Self::read_lock(&spare));
                return if room(size.saturating_sub(std::fs::metadata(&part).map_or(0, |m| m.len()))) { Ok(part) } else { Err(no_space(true, "")) };
            }
        }
        if !room(size) {
            return Err(no_space(true, ""));
        }
        if let Some(s) = current {
            // a copy cut short is as good a start as any
            std::fs::copy(self.dir.join(&s.file), &part).map_err(failed)?;
        }
        Ok(part)
    }

    /// Brings the copy up to date with the library, answering whether anything had changed. `going` is asked now and then whether to go on, with how much of the pages is there.
    pub(crate) fn sync(&self, link: &Link, going: &dyn Fn(u64, u64) -> bool) -> Result<bool, ApiError> {
        std::fs::create_dir_all(&self.dir).map_err(failed)?;
        for again in 1.. {
            match self.sync_once(link, going) {
                Err(e) if e.code == "gone" && again < TRIES => {}
                done => return done,
            }
        }
        unreachable!("the last try answers")
    }

    fn sync_once(&self, link: &Link, going: &dyn Fn(u64, u64) -> bool) -> Result<bool, ApiError> {
        let route = format!("/l/{}/copy", self.place.library);
        // one whose file is gone is no copy any more
        let current = self.state().filter(|s| self.dir.join(&s.file).is_file());
        let have = current.as_ref().map(|s| format!("?have={}", s.hash)).unwrap_or_default();
        let asked = now_ms();
        let about = link.wait_for(Method::GET, &format!("{route}{have}"), None).map_err(|e| match e.code.as_str() {
            "no_space" => no_space(false, &link.name()),
            "missing" => too_old(&link.name()),
            _ => e,
        })?;
        let about: About = serde_json::from_slice(&about).map_err(|e| damaged(&e.to_string()))?;
        let at = asked - about.age as i64;
        if about.schema > SCHEMA_VERSION && about.floor > SCHEMA_VERSION {
            return Err(ApiError::said("version", Said::new("errors.copy.updateHere", json!({"computer": link.name()}), format!("{} has a newer Curio. Update Curio on this device to keep the copy up to date.", link.name()))));
        }
        if let Some(mut same) = current.clone().filter(|s| s.hash == about.hash) {
            same.current = same.current.max(at);
            self.note(&same).map_err(failed)?;
            return Ok(false);
        }
        let groups = about.groups.as_deref().and_then(|g| BASE64_STANDARD.decode(g).ok()).unwrap_or_default();
        let (groups, rest) = groups.as_chunks::<16>();
        let sound = rest.is_empty() && (512..=65536).contains(&about.page_size) && about.pages > 0 && about.pages <= u32::MAX as usize && groups.len() == about.pages.div_ceil(GROUP) && whole(groups) == about.hash;
        if !sound {
            return Err(damaged("the other computer's description of its database makes no sense"));
        }
        let part = self.base(current.as_ref(), (about.pages * about.page_size) as u64)?;
        self.fetch(link, &route, &about, groups, &part, going)?;
        self.check(&part, &about)?;
        // held while the file gets its name, so nobody reads it before it is the one in use
        let name = format!("{NAMED}{}.db", about.id.chars().filter(char::is_ascii_alphanumeric).collect::<String>());
        std::fs::rename(&part, self.dir.join(&name)).map_err(failed)?;
        self.note(&State { file: name.clone(), hash: about.hash, schema: about.schema, bytes: (about.pages * about.page_size) as u64, current: at }).map_err(failed)?;
        // the one before stays, as the next sync writes only what differs into it
        for (old, lock) in self.spares(&name).into_iter().skip(1) {
            drop(lock);
            let _ = std::fs::remove_file(&old).and_then(|_| std::fs::remove_file(Self::read_lock(&old)));
        }
        Ok(true)
    }

    /// Writes into `part` what of the snapshot isn't there yet.
    fn fetch(&self, link: &Link, route: &str, about: &About, groups: &[Hash], part: &Path, going: &dyn Fn(u64, u64) -> bool) -> Result<(), ApiError> {
        let stopped = || ApiError::new("stopped", "The copy is no longer wanted");
        let mut file = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(part).map_err(failed)?;
        let there = (file.metadata().map_err(failed)?.len() as usize / about.page_size).min(about.pages);
        let mine = page_hashes(&mut file, about.page_size, there).map_err(failed)?;
        let my_groups = group_hashes(&mine);
        // the last group of a shorter file has fewer pages, and so another hash
        let differ: Vec<usize> = (0..groups.len()).filter(|g| my_groups.get(*g) != groups.get(*g)).collect();
        let mut wanted: Vec<usize> = vec![];
        for some in differ.chunks(GROUPS_AT_ONCE) {
            let got = link.wait_for(Method::POST, &format!("{route}/{}/hashes", about.id), Some(json!(some)))?;
            let theirs = some.iter().flat_map(|g| g * GROUP..((g + 1) * GROUP).min(about.pages));
            let (hashes, rest) = got.as_chunks::<16>();
            if !rest.is_empty() || hashes.len() != theirs.clone().count() {
                return Err(damaged("hashes are missing"));
            }
            wanted.extend(theirs.zip(hashes).filter(|(page, h)| mine.get(*page) != Some(*h)).map(|(page, _)| page));
        }
        let total = (wanted.len() * about.page_size) as u64;
        let mut done = 0u64;
        for some in wanted.chunks(PAGES_AT_ONCE) {
            if !going(done, total) {
                return Err(stopped());
            }
            let got = link.wait_for(Method::POST, &format!("{route}/{}/pages", about.id), Some(json!(some)))?;
            let mut pages = Vec::with_capacity(some.len() * about.page_size);
            // no more than was asked for, whatever the packed answer grows to
            flate2::read::GzDecoder::new(got.as_ref()).take((some.len() * about.page_size) as u64 + 1).read_to_end(&mut pages).map_err(failed)?;
            if pages.len() != some.len() * about.page_size {
                return Err(damaged("pages are missing"));
            }
            for (n, page) in some.iter().zip(pages.chunks_exact(about.page_size)) {
                file.seek(SeekFrom::Start((n * about.page_size) as u64)).and_then(|_| file.write_all(page)).map_err(failed)?;
            }
            done += pages.len() as u64;
        }
        file.set_len((about.pages * about.page_size) as u64).map_err(failed)?;
        file.sync_all().map_err(failed)?;
        let now = group_hashes(&page_hashes(&mut file, about.page_size, about.pages).map_err(failed)?);
        if now != groups {
            return Err(damaged("the file isn't what was sent"));
        }
        Ok(())
    }

    /// Whether the new file is a sound database of this library.
    fn check(&self, part: &Path, about: &About) -> Result<(), ApiError> {
        let nobody = locked_shared(&self.dir.join("check.read")).map_err(failed)?;
        let refused = |why: String| {
            // the next try begins from what is in use, not from this
            let _ = std::fs::remove_file(part);
            logging::error(&format!("the copy of a library on another computer wasn't updated: {why}"));
            damaged(&why)
        };
        let db = Db::open_copy(part, Arc::new(CopyFiles { dir: self.files(), _reading: Some(nobody), edited: false })).map_err(refused)?;
        let ok = db.integrity_check(true).map_err(refused)?;
        let id = db.meta_get("library_id").unwrap_or_default();
        drop(db);
        if ok != ["ok"] {
            return Err(refused(format!("the database there is damaged: {}", ok.join("; "))));
        }
        if !id.eq_ignore_ascii_case(&self.place.library) {
            return Err(refused(format!("schema {} is of another library", about.schema)));
        }
        Ok(())
    }

    /// Keeps what a window asks for that isn't in the database: what plugins and formats add, and the library's filter sets, actions and layout.
    pub(crate) fn fetch_extras(&self, link: &Link) -> Result<(), ApiError> {
        let call = |name: &str, args: Value| link.wait_for(Method::POST, &format!("/l/{}/call/{name}", self.place.library), Some(args)).and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| ApiError::from(e.to_string())));
        let mut all = serde_json::Map::new();
        all.insert("contributions".into(), call("contributions", json!({}))?);
        for name in LIBRARY_FILES {
            all.insert(name.into(), call("library_json", json!({"name": name}))?);
        }
        filesystem::write_whole(&self.dir.join(EXTRAS), &serde_json::to_vec(&all).unwrap_or_default()).map_err(failed)
    }

    pub(crate) fn extra(&self, name: &str) -> Option<Value> {
        let all: serde_json::Map<String, Value> = serde_json::from_slice(&std::fs::read(self.dir.join(EXTRAS)).ok()?).ok()?;
        all.get(name).cloned()
    }

    /// Removes the copy with everything in it; what waits to be sent (`outbox`) lies beside it and stays.
    pub(crate) fn remove(&self) -> std::io::Result<()> {
        // without it nobody opens the copy any more
        match std::fs::remove_file(self.dir.join(STATE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        away::let_go(&self.place);
        for tries in 0.. {
            match std::fs::remove_dir_all(&self.dir) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                // a file may still be on its way to a window
                Err(_) if tries < 20 => std::thread::sleep(Duration::from_millis(100)),
                done => return done,
            }
        }
        Ok(())
    }
}
