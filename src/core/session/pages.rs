//! What a plugin's page reaches of the library, whichever window shows it: the API with the plugin's permissions, the addresses it reads an item's file from or sends one to, and the events it follows.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use parking_lot::Mutex;
use serde_json::{json, Value};

use crate::core::api::{self, events, ApiError, ApiResult, Caller, Host, PageWrite, Perm};
use crate::core::db::Db;
use crate::core::library::metadata::PageAnswer;
use crate::core::library::{changes::Parts, instance, Library};
use crate::core::metadata::readers::{Mode, Outcome, Reader};
use crate::core::model::{now_ms, AssetId, Availability};
use crate::core::plugins::manifest::{Plugin, Source};
use crate::core::plugins::pages::{page_mime, percent_decode};
use crate::core::plugins::run::json_to_raw;
use crate::core::session::media::{self, MediaError};
use crate::core::session::routes::Found;
use crate::core::session::Session;
use crate::core::system::{net, phone};

type R<T> = Result<T, String>;

/// How long an address made for one use stays valid.
pub(crate) const UNUSED_TTL: Duration = Duration::from_secs(600);
/// Addresses of items' files kept; past this the oldest go.
const LENT_MOST: usize = 4096;
/// Names an item had while its address was in use.
const NAMES_MOST: usize = 8;

/// The items' files are data to a page and never run as pages of its plugin.
pub(crate) const FILE_POLICY: &str = "sandbox; default-src 'none'; img-src * data: blob:; media-src * data: blob:; style-src * 'unsafe-inline'; font-src * data:";

/// What an `item.fileUrl` address reaches: the item's file wherever it is now, and the files beside it when the plugin reads that format.
#[derive(Clone)]
struct Lent {
    plugin: String,
    item: AssetId,
    lib_gen: u64,
    siblings: bool,
    seq: u64,
    own_names: Vec<String>,
}

/// What a file sent to an address made for one becomes.
struct Expected {
    plugin: String,
    write: PageWrite,
    lib_gen: u64,
    at: Instant,
}

/// The addresses made for plugins' pages, by the token in each.
#[derive(Default)]
pub(crate) struct Addresses {
    lent: Mutex<HashMap<String, Lent>>,
    seq: AtomicU64,
    /// The files plugins keep on this computer that a page may read, with the plugin's id.
    kept: Mutex<HashMap<String, (String, PathBuf)>>,
    expected: Mutex<HashMap<String, Expected>>,
}

impl Addresses {
    pub(crate) fn clear(&self) {
        self.lent.lock().clear();
        self.kept.lock().clear();
        self.expected.lock().clear();
    }
}

fn token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// Drops what is older than `UNUSED_TTL` and then the oldest, until there is room for one more under `most`.
pub(crate) fn prune_oldest<T>(map: &mut HashMap<String, T>, most: usize, at: impl Fn(&T) -> Instant) {
    let now = Instant::now();
    map.retain(|_, v| now.saturating_duration_since(at(v)) < UNUSED_TTL);
    while map.len() >= most {
        let Some(oldest) = map.iter().min_by_key(|(_, v)| at(v)).map(|(k, _)| k.clone()) else { break };
        map.remove(&oldest);
    }
}

/// A plugin that may show pages now: on, approved, and loaded in this library.
pub(crate) fn plugin(s: &Session, id: &str) -> R<Plugin> {
    let found = s.with_lib(|l| Ok(l.plugins().into_iter().find(|p| p.manifest.id == id && p.source == Source::Native)))?;
    match found {
        Some(p) if p.active() => Ok(p),
        Some(p) => Err(format!("The plugin {} is off{}", p.manifest.name, p.problem.map(|w| format!(": {w}")).unwrap_or_default())),
        None => Err(format!("There is no plugin {id} in this library")),
    }
}

/// Whether a plugin's pages may show on the person's other devices: one that starts programs or reads files outside the library works with this computer itself. A phone shows its own libraries' pages the same way, and shares them with no device.
pub(crate) fn elsewhere(p: &Plugin) -> bool {
    const HERE_ONLY: [Perm; 2] = [Perm::Exec, Perm::FilesOutside];
    p.source == Source::Native && p.active() && p.manifest.has_pages() && (phone::is_phone() || !HERE_ONLY.iter().any(|h| p.has(h.name())))
}

/// The window that shows a page, which does what only a window can.
pub(crate) trait PageWindow: Send + Sync {
    /// As `api::Host::window`.
    fn window(&self, op: &str, args: Value, ask: bool) -> Option<ApiResult>;
    /// What is selected in it, when that isn't what the process knows.
    fn selection(&self) -> Option<Vec<i64>> {
        None
    }
    /// As `api::Host::elsewhere`.
    fn elsewhere(&self) -> bool {
        false
    }
    /// Opens a web address where the person is.
    fn open_address(&self, url: &str) -> R<()> {
        crate::core::system::filesystem::open_address(url)
    }
}

/// A plugin page's way into the API: the process's own host, but for the window showing the page and the addresses made for it.
pub(crate) struct PageHost<'a> {
    pub(crate) session: &'a Session,
    pub(crate) host: &'a dyn Host,
    pub(crate) window: &'a dyn PageWindow,
    pub(crate) plugin: &'a Plugin,
    /// Where the plugin's files are served, without a slash at the end.
    pub(crate) base: String,
    /// `host` for a single call (`Host::bound`).
    pub(crate) bound: Option<Box<dyn Host + 'a>>,
}

impl PageHost<'_> {
    pub(crate) fn call(&self, op: &str, args: Value) -> ApiResult {
        api::handle(self, &Caller::plugin(self.plugin), op, args)
    }

    fn at_work(&self) -> &dyn Host {
        self.bound.as_deref().unwrap_or(self.host)
    }
}

impl Host for PageHost<'_> {
    fn library(&self) -> Option<PathBuf> {
        self.at_work().library()
    }
    fn bound<'b>(&'b self, library: &Path) -> Option<Box<dyn Host + 'b>> {
        Some(Box::new(PageHost { session: self.session, host: self.host, window: self.window, plugin: self.plugin, base: self.base.clone(), bound: self.host.bound(library) }))
    }
    fn me(&self) -> instance::Holder {
        self.host.me()
    }
    fn read(&self, f: &mut dyn FnMut(&Db)) -> R<()> {
        self.at_work().read(f)
    }
    fn with_library(&self, f: &mut dyn FnMut(&Library)) -> R<()> {
        self.at_work().with_library(f)
    }
    fn selection(&self) -> Vec<i64> {
        self.window.selection().unwrap_or_else(|| self.host.selection())
    }
    fn recent_folders(&self) -> Vec<i64> {
        self.host.recent_folders()
    }
    fn config(&self) -> api::ApiConfig {
        self.host.config()
    }
    fn change_library(&self, change: api::LibraryChange) -> R<PathBuf> {
        self.host.change_library(change)
    }
    fn data_dir(&self) -> PathBuf {
        self.host.data_dir()
    }
    fn activity(&self) -> Option<&api::Activity> {
        self.host.activity()
    }
    fn start_holder(&self, library: &Path) -> R<()> {
        self.host.start_holder(library)
    }
    fn events(&self) -> Option<Arc<events::Hub>> {
        self.host.events()
    }
    fn theme(&self) -> Option<Value> {
        self.host.theme()
    }
    fn language(&self) -> String {
        self.host.language()
    }
    fn plugin_settings_dir(&self) -> PathBuf {
        self.host.plugin_settings_dir()
    }
    fn window(&self, op: &str, args: Value, ask: bool) -> Option<ApiResult> {
        self.window.window(op, args, ask)
    }
    fn elsewhere(&self) -> bool {
        self.window.elsewhere()
    }
    fn open_address(&self, url: &str) -> R<()> {
        self.window.open_address(url)
    }

    fn page_file(&self, item: AssetId, ext: &str) -> Option<String> {
        let s = self.session;
        let id = &self.plugin.manifest.id;
        let siblings = self.plugin.manifest.formats.iter().any(|f| f.exts.iter().any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(ext)));
        let path = s.read(|db| Ok(db.abs_path(item))).ok().flatten()?;
        let name = path.file_name()?.to_string_lossy().to_string();
        let lib_gen = *s.lib_gen.lock();
        let address = |token: &str| format!("{}/~item/{token}/{}", self.base, net::url_segment(&name));
        let seq = s.pages.seq.fetch_add(1, Ordering::Relaxed);
        let mut map = s.pages.lent.lock();
        // the same item keeps its token, so a page's addresses for it stay the same and what the browser kept of them serves again
        if let Some((token, t)) = map.iter_mut().find(|(_, t)| t.plugin == *id && t.item == item && t.lib_gen == lib_gen && t.siblings == siblings) {
            t.seq = seq;
            if !t.own_names.contains(&name) {
                if t.own_names.len() >= NAMES_MOST {
                    t.own_names.remove(0);
                }
                t.own_names.push(name.clone());
            }
            return Some(address(token));
        }
        let token = token();
        if map.len() >= LENT_MOST {
            let floor = seq.saturating_sub(LENT_MOST as u64 / 2);
            map.retain(|_, t| t.seq >= floor);
        }
        map.insert(token.clone(), Lent { plugin: id.clone(), item, lib_gen, siblings, seq, own_names: vec![name.clone()] });
        Some(address(&token))
    }

    fn page_kept(&self, file: &Path) -> Option<String> {
        let id = &self.plugin.manifest.id;
        let name = net::url_segment(&file.file_name()?.to_string_lossy());
        let mut map = self.session.pages.kept.lock();
        let known = map.iter().find(|(_, (plugin, f))| plugin == id && f == file).map(|(token, _)| token.clone());
        let token = known.unwrap_or_else(|| {
            let token = token();
            map.insert(token.clone(), (id.clone(), file.to_path_buf()));
            token
        });
        Some(format!("{}/~item/{token}/{name}", self.base))
    }

    fn page_write(&self, write: PageWrite) -> Option<String> {
        let token = token();
        let lib_gen = *self.session.lib_gen.lock();
        let mut map = self.session.pages.expected.lock();
        prune_oldest(&mut map, LENT_MOST, |e| e.at);
        map.insert(token.clone(), Expected { plugin: self.plugin.manifest.id.clone(), write, lib_gen, at: Instant::now() });
        Some(format!("{}/~write/{token}", self.base))
    }
}

/// What `<token>/<file>` after `~item/` names for the plugin the token was made for: the item's file or one beside it, `~preview/<size>` of it or `~entry/<size>/<name>` in it, or a file the plugin keeps.
pub(crate) fn find_item(s: &Session, id: &str, rest: &str) -> Result<Found, MediaError> {
    let (token, rel) = rest.split_once('/').unwrap_or((rest, ""));
    if let Some((_, path)) = s.pages.kept.lock().get(token).filter(|(plugin, _)| plugin == id).cloned() {
        return if path.is_file() { Ok(Found::File { path, mime: "application/octet-stream".into(), versioned: false }) } else { Err(MediaError::NotFound) };
    }
    let t = s.pages.lent.lock().get(token).cloned().ok_or(MediaError::NotFound)?;
    if t.plugin != id || t.lib_gen != *s.lib_gen.lock() {
        return Err(MediaError::NotFound);
    }
    // these addresses name the item's version, so a changed file gets another one
    let made = |body, mime| Found::Bytes { body, mime, raw_source: None, versioned: true };
    if let Some(size) = rel.strip_prefix("~preview/") {
        let picture = media::scaled(s, t.item, size.parse().unwrap_or(0).clamp(256, 8192))?;
        let mime = media::picture_mime(&picture);
        return Ok(made(picture, mime));
    }
    if let Some(entry) = rel.strip_prefix("~entry/") {
        let (size, name) = entry.split_once('/').unwrap_or(("0", entry));
        let name = percent_decode(name).ok_or(MediaError::NotFound)?;
        return media::archive_entry(s, t.item, &name, size.parse().unwrap_or(0)).map(|(mime, body)| made(body, mime)).ok_or(MediaError::NotFound);
    }
    let exts: Vec<String> = plugin(s, id).map(|p| p.manifest.formats.iter().flat_map(|f| f.exts.iter().map(|e| e.trim_start_matches('.').to_lowercase())).collect()).unwrap_or_default();
    let path = media::resolve_item_file(s, t.item, rel, &t.own_names, t.siblings, |ext| exts.iter().any(|e| e == ext)).ok_or(MediaError::NotFound)?;
    Ok(Found::File { mime: page_mime(&path).into(), path, versioned: false })
}

/// A file a page sends to an address made for it. What came of it goes with this.
pub(crate) struct Arriving {
    pub(crate) file: PathBuf,
    write: PageWrite,
    lib_gen: u64,
}

impl Drop for Arriving {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

impl Arriving {
    /// Takes the address, which is good for one file. `h.plugin` is the plugin it was used for.
    pub(crate) fn at(h: &PageHost, token: &str) -> Result<Arriving, ApiError> {
        let s = h.session;
        let lib_gen = *s.lib_gen.lock();
        let found = s.pages.expected.lock().remove(token).filter(|e| e.plugin == h.plugin.manifest.id && e.lib_gen == lib_gen && e.at.elapsed() < UNUSED_TTL);
        let write = found.ok_or_else(|| ApiError::new("not_found", "That address was used already, or never made"))?.write;
        let failed = |e: std::io::Error| ApiError::new("failed", e.to_string());
        let ext = match &write {
            PageWrite::Data(to) => return Ok(Arriving { file: unfinished(to).map_err(failed)?, write, lib_gen }),
            PageWrite::Beside(_, Some(n)) | PageWrite::Replace(_, Some(n)) | PageWrite::Member(_, Some(n), _) => Path::new(n).extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default(),
            PageWrite::Beside(item, None) | PageWrite::Replace(item, None) | PageWrite::Member(item, None, _) => s.read(|db| Ok(db.asset(*item)?.map(|a| a.ext))).ok().flatten().unwrap_or_default(),
        };
        let tmp = s.tmp_dir.read().clone().ok_or_else(|| ApiError::new("library_closed", "No library is open"))?;
        std::fs::create_dir_all(&tmp).map_err(failed)?;
        Ok(Arriving { file: tmp.join(format!("page-write-{}.{ext}", fastrand::u64(..))), write, lib_gen })
    }

    /// Puts the whole file where the address said, and answers as the call would.
    pub(crate) fn put(self, h: &PageHost) -> ApiResult {
        if *h.session.lib_gen.lock() != self.lib_gen {
            return Err(ApiError::new("library_closed", "Another library was opened meanwhile"));
        }
        api::finish_page_write(h, &Caller::plugin(h.plugin), &self.write, &self.file)
    }
}

/// How long an unfinished file of a plugin is left alone; one older than this was cut off by the end of the process.
const UNFINISHED_KEEP: Duration = Duration::from_secs(24 * 3600);

/// Where `to` is written until it is whole: beside it, under a name `plugin.data` neither takes nor lists.
pub(crate) fn unfinished(to: &Path) -> std::io::Result<PathBuf> {
    let dir = to.parent().unwrap_or(to);
    std::fs::create_dir_all(dir)?;
    for f in std::fs::read_dir(dir)?.flatten() {
        let name = f.file_name().to_string_lossy().to_string();
        let old = name.starts_with(".curio-") && name.ends_with(".part") && f.metadata().and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok()).is_some_and(|age| age > UNFINISHED_KEEP);
        if old {
            let _ = std::fs::remove_file(f.path());
        }
    }
    Ok(dir.join(format!(".curio-{}.part", uuid::Uuid::new_v4().simple())))
}

/// The largest answer a page may give for one file it read, as JSON.
const MAX_READ: usize = 4 << 20;

/// Files waiting for a plugin's page that reads them, but for those in `skip` and those of the readers in `left`.
pub(crate) fn reads(s: &Session, limit: usize, skip: &[(AssetId, String)], left: &HashSet<String>) -> R<Vec<Value>> {
    let readers: Vec<Reader> = s.with_lib(|l| Ok(l.contributions().readers))?.into_iter().filter(|r| r.page().is_some() && !left.contains(&r.id)).collect();
    let ids: Vec<String> = readers.iter().map(|r| r.id.clone()).collect();
    if ids.is_empty() {
        return Ok(vec![]);
    }
    s.read(|db| {
        let mut out = Vec::new();
        for (id, reader, mode) in db.pending_queue(&ids, limit, skip)? {
            let (Some(a), Some(r)) = (db.asset(id)?, readers.iter().find(|r| r.id == reader)) else { continue };
            let parts: Vec<Value> = if a.parts > 0 { db.members_of(id)?.into_iter().filter(|p| p.status == Availability::Ok).map(|p| json!({"role": p.role, "name": p.name, "uid": p.uid, "size": p.size})).collect() } else { vec![] };
            out.push(json!({"id": id, "uid": a.uid, "reader": reader, "mode": mode as i64, "plugin": r.owner, "page": r.page(), "ext": a.ext, "name": a.name, "size": a.size, "parts": parts}));
        }
        Ok(out)
    })
}

/// What a page read from a file of `reads`, or why it couldn't.
pub(crate) struct ReadAnswer {
    pub(crate) id: AssetId,
    pub(crate) uid: String,
    pub(crate) reader: String,
    pub(crate) mode: i64,
    pub(crate) values: Option<serde_json::Map<String, Value>>,
    pub(crate) error: Option<String>,
    pub(crate) timed_out: bool,
}

pub(crate) fn read_done(s: &Session, a: ReadAnswer) -> R<()> {
    let outcome = match (a.values, a.error) {
        _ if a.timed_out => Outcome::Failed("The page didn't answer within a minute".into()),
        (_, Some(e)) => Outcome::Failed(e.chars().take(1000).collect()),
        (Some(v), None) if serde_json::to_vec(&v).map_or(0, |b| b.len()) > MAX_READ => Outcome::Failed("The page answered more than 4 MB".into()),
        (v, None) => Outcome::Read(v.unwrap_or_default().iter().map(|(k, j)| (k.clone(), json_to_raw(j))).collect()),
    };
    s.with_lib(|l| {
        l.page_answered(PageAnswer { id: a.id, uid: a.uid, reader: a.reader, mode: Mode::from_db(a.mode), outcome });
        Ok(())
    })
}

/// The events a page follows, from now on or from the last one it had (`after`).
pub(crate) struct Following {
    plugin: String,
    /// Items it follows alone; empty for all.
    ids: HashSet<String>,
    wanted: events::Subscription,
    heard: Receiver<Arc<events::Event>>,
    /// Where it begins, for a page whose connection ends before the first event.
    pub(crate) from: String,
    /// It was away for longer than events are kept.
    missed: bool,
    /// Told before what is heard.
    first: VecDeque<Value>,
}

/// No more events will come.
pub(crate) struct Ended;

impl Following {
    pub(crate) fn start(host: &dyn Host, p: &Plugin, filter: Value) -> Result<Following, ApiError> {
        let mut f: events::Filter = serde_json::from_value(filter).map_err(|e| ApiError::new("bad_request", e.to_string()))?;
        if f.library.is_some() {
            return Err(ApiError::new("not_allowed", "A plugin follows the library of the window it was started from"));
        }
        // the library is this process's, which may not be on the list, so it and the items are told apart here
        let ids = std::mem::take(&mut f.ids).into_iter().collect();
        let wanted = events::subscription(host, &Caller::plugin(p), &f)?;
        let hub = host.events().ok_or_else(|| ApiError::new("failed", "There are no events here"))?;
        let from = hub.position();
        let missed = f.after.as_deref().is_some_and(|a| !hub.reaches(a));
        let heard = hub.subscribe(&events::Since::after(f.after.as_deref().filter(|_| !missed)));
        Ok(Following { plugin: p.manifest.id.clone(), ids, wanted, heard, from, missed, first: VecDeque::new() })
    }

    /// The next event for the page, if one comes within `wait`.
    pub(crate) fn next(&mut self, s: &Session, host: &dyn Host, wait: Duration) -> Result<Option<Value>, Ended> {
        if std::mem::take(&mut self.missed) {
            self.first = self.anything(s.library_id());
        }
        if let Some(e) = self.first.pop_front() {
            return Ok(Some(e));
        }
        match self.heard.recv_timeout(wait) {
            Ok(e) => Ok(self.told(s, host, &e)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(Ended),
        }
    }

    /// In place of events that are gone: every list it follows may have changed, and any item, so no `ids` are given unless it follows certain ones.
    fn anything(&self, library: Option<String>) -> VecDeque<Value> {
        let ids: Vec<&String> = self.ids.iter().collect();
        let items = [("items.changed", json!({"ids": ids, "what": "metadata"})), ("items.added", json!({"ids": [], "how": "window"})), ("items.removed", json!({"ids": ids, "purged": false}))];
        let lists = Parts::EVENTS.iter().map(|(_, name)| (*name, json!({})));
        // one of the three is enough to have it read its items again
        let told = items.into_iter().find(|(name, _)| self.wanted.wants(name)).into_iter().chain(lists.filter(|(name, _)| self.wanted.wants(name)));
        told.map(|(name, data)| json!({"id": self.from, "name": name, "library": library, "at": now_ms(), "data": data})).collect()
    }

    fn told(&self, s: &Session, host: &dyn Host, e: &events::Event) -> Option<Value> {
        let mut v = self.wanted.deliver(host, e)?;
        // the open library and the plugin's state in it are looked at again, so switching libraries tells `library.switched` and what follows, and nothing reaches a plugin that is off there
        let allowed = s.with_lib(|l| {
            let own = (!l.ctx.library_id.is_empty()).then_some(l.ctx.library_id.as_str());
            if e.library.is_some() && e.library.as_deref() != own {
                return Ok(false);
            }
            let Some(p) = l.plugins().into_iter().find(|p| p.manifest.id == self.plugin && p.source == Source::Native && p.active()) else { return Ok(false) };
            let caller = Caller::plugin(&p);
            Ok(events::EVENTS.iter().find(|x| x.0 == e.name).is_none_or(|x| caller.may(x.1)))
        });
        if !allowed.unwrap_or(false) {
            return None;
        }
        if !self.ids.is_empty() && e.name.starts_with("items.") {
            let mine: Vec<Value> = v["data"]["ids"].as_array().into_iter().flatten().filter(|i| i.as_str().is_some_and(|i| self.ids.contains(i))).cloned().collect();
            if mine.is_empty() {
                return None;
            }
            v["data"]["ids"] = json!(mine);
        }
        Some(v)
    }
}
