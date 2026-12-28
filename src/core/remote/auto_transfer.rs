//! Auto-Transfer: new assets going from one library to another by themselves. An entry belongs to this device, which reaches both libraries, and is kept beside its other settings; neither library knows of it. What goes is a transfer of `carrier`, as one begun by hand.
//! `auto-transfers.json` has the entries. In `auto-transfers/` are what became of the assets of each (`<id>.<library>.log`, `Line`), how it stands (`<id>.json`, `Status`), and in `sources/` a file for every library of this device that one sends from, which whoever has that library open changes when something changed in it (`changed`). One process runs all entries, the one that holds `lock`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::Method;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::api::ApiError;
use crate::core::config::load_config;
use crate::core::import::auto_import::{delay_ms, interval_ms};
use crate::core::library::instance;
use crate::core::model::{new_uid, now_ms, uid_bytes};
use crate::core::remote::carrier::{self, said, ByItself, End, Left, Library, Run};
use crate::core::remote::client::runtime;
use crate::core::remote::keeper;
use crate::core::remote::network::{self, Place};
use crate::core::remote::pushing::Stop;
use crate::core::remote::transfers::{self, Found, Rule, Wanted};
use crate::core::system::{app_dirs, filesystem, logging, net, rest};

type R<T> = Result<T, String>;

/// How long a change waits for another process's.
const WAIT: Duration = Duration::from_secs(10);
/// New assets go once no more came for this long, so many make one transfer.
const SETTLE: Duration = Duration::from_secs(5);
/// They go without that after so long, or this long while an import or a scan still goes on.
const UNSETTLED: Duration = Duration::from_secs(60);
const IMPORTING: Duration = Duration::from_secs(600);
/// How long after a library couldn't be reached it is tried again, with new assets waiting and without, and after something only the person can change.
const AWAY: Duration = Duration::from_secs(30);
const NOTHING_WAITS: Duration = Duration::from_secs(300);
const TROUBLE: Duration = Duration::from_secs(120);
/// An entry that is on waits so long after it was changed, as every choice in Settings counts at once and the next may follow.
const EDITED: Duration = Duration::from_secs(30);
/// How often it is asked which assets have been there for the entry's delay.
const RESTING: Duration = Duration::from_secs(60);
/// How many names are told of assets that wait for an answer.
const NAMES: usize = 5;

// ---------------------------------------------------------------- entries

/// What of a library goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    #[default]
    All,
    /// With its subfolders.
    Folder,
    Location,
    Smart,
}

/// A library by its id, as the list of libraries here has it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Side {
    /// The computer it is on, None for this device.
    computer: Option<String>,
    library: String,
    /// Names are as they were last heard, for when nobody can be asked.
    name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Part {
    kind: Kind,
    uid: Option<String>,
    name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Entry {
    id: String,
    on: bool,
    from: Side,
    what: Part,
    to: Side,
    /// The folder there, by its uid.
    into: Option<Part>,
    moving: bool,
    tags: Vec<String>,
    /// Whether the folders assets are in come along.
    folders: bool,
    /// Whether what is there already goes too.
    old: bool,
    /// When it goes and how long an asset must have been there, as `auto_import::Watch` has them.
    interval: String,
    delay: String,
    /// What was there before then is that; 0 until it is on for the first time.
    since: i64,
    /// When it was last changed, and when the person last had it run.
    saved: i64,
    asked: i64,
    /// What a newer Curio wrote.
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Entries {
    entries: Vec<Entry>,
    /// The file has something else in it, so what the entries were isn't known.
    #[serde(skip)]
    damaged: bool,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Side {
    /// Its folder in the list of libraries here.
    fn path(&self) -> Option<PathBuf> {
        if let Some(c) = &self.computer {
            let place = Place::new(c, &self.library);
            return network::load().library(&place).map(|_| place.folder());
        }
        let known: Vec<PathBuf> = load_config().library_ids.into_iter().filter(|(_, id)| id.eq_ignore_ascii_case(&self.library)).map(|(p, _)| p).collect();
        known.iter().find(|p| instance::is_library(p)).or(known.first()).cloned()
    }

    fn there(&self) -> Result<PathBuf, Stop> {
        self.path().ok_or_else(|| Stop::Final(said("not_listed", "errors.autoTransfer.library", json!({"name": self.name}), format!("The library {} is no longer in the list. Add it again or choose another library.", self.name))))
    }

    fn is(&self, o: &Side) -> bool {
        self.computer == o.computer && self.library.eq_ignore_ascii_case(&o.library)
    }
}

impl Entry {
    fn rule(&self) -> Rule {
        Rule { kind: self.what.kind, uid: self.what.uid.clone(), to: self.to.library.clone() }
    }

    /// What of its library it finds, all from `before` alone when that is given, or only that nothing is different from the answer `known`.
    async fn finds(&self, from: &Library, before: Option<i64>, known: Option<String>) -> Result<Found, Stop> {
        let wanted = Wanted { rule: self.rule(), before, clock: now_ms(), known };
        let found: Found = serde_json::from_value(from.ask(Method::POST, "found", Some(json!(wanted))).await?).map_err(|e| Stop::Final(e.to_string().into()))?;
        if found.name.is_some() {
            return Ok(found);
        }
        let name = &self.what.name;
        Err(Stop::Final(match self.what.kind {
            Kind::Location => said("not_there", "errors.autoTransfer.location", json!({"name": name}), format!("The location {name} no longer exists. Edit this Auto-Transfer to choose another.")),
            Kind::Smart => said("not_there", "errors.autoTransfer.smart", json!({"name": name}), format!("The smart folder {name} no longer exists. Edit this Auto-Transfer to choose another.")),
            Kind::All | Kind::Folder => said("not_there", "errors.autoTransfer.folder", json!({"name": name}), format!("The folder {name} no longer exists. Edit this Auto-Transfer to choose another.")),
        }))
    }

    /// When the schedule has it go next, 0 for at once and None for never by itself. `ran` is when it last did.
    fn turn(&self, ran: i64) -> Option<i64> {
        match interval_ms(&self.interval) {
            // also after the clock was set back
            Some(gap) => Some(if ran > now_ms() { 0 } else { ran + gap }),
            None => (self.interval != "manual").then_some(0),
        }
    }

    fn goes_where(&self, o: &Entry) -> bool {
        self.from.is(&o.from) && self.to.is(&o.to) && self.what.kind == o.what.kind && self.what.uid == o.what.uid
    }
}

fn file() -> PathBuf {
    app_dirs::config_dir().join("auto-transfers.json")
}

fn folder() -> PathBuf {
    app_dirs::config_dir().join("auto-transfers")
}

fn read() -> R<Entries> {
    let bytes = bytes_of(&file())?;
    if bytes.is_empty() {
        return Ok(Entries::default());
    }
    Ok(serde_json::from_slice(&bytes).unwrap_or_else(|_| Entries { damaged: true, ..Default::default() }))
}

/// The entries there are for certain. Nothing may be ended, forgotten or begun because they can't be read now.
fn load() -> R<Vec<Entry>> {
    let all = read()?;
    if all.damaged { Err("auto-transfers.json is damaged".into()) } else { Ok(all.entries) }
}

fn bytes_of(path: &Path) -> R<Vec<u8>> {
    filesystem::read_if_there(path).map_err(|e| format!("{} can't be read: {e}", filesystem::name_of(path)))
}

/// Held by whoever changes the entries or what is noted of them.
fn lock() -> R<Option<File>> {
    filesystem::lock_for_change(&folder().join("change.lock"), WAIT).map_err(|_| "Auto-Transfer not changed: another Curio window is still changing it".into())
}

/// Changes the entries with no other process doing so meanwhile, and answers them as they are then.
fn change(f: impl FnOnce(&mut Vec<Entry>)) -> R<Vec<Entry>> {
    let _one = lock()?;
    let failed = |e: std::io::Error| format!("Auto-Transfer not changed: {e}");
    let mut all = read()?;
    if all.damaged {
        // kept for the person to look at, as app.json is
        logging::error("auto-transfers.json couldn't be read; it was kept as auto-transfers.json.damaged");
        std::fs::rename(file(), file().with_extension("json.damaged")).map_err(failed)?;
    }
    f(&mut all.entries);
    let text = serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?;
    filesystem::write_whole(&file(), &text).map_err(failed)?;
    Ok(all.entries)
}

fn change_one(id: &str, f: impl FnOnce(&mut Entry)) -> R<Vec<Entry>> {
    change(|all| {
        // it may be gone meanwhile
        if let Some(e) = all.iter_mut().find(|e| e.id == id) {
            f(e);
        }
    })
}

/// What a transfer that began by itself asks of its entry on its way.
pub(super) struct EntryNow {
    pub(super) on: bool,
    pub(super) saved: i64,
    pub(super) moving: bool,
}

/// An entry as the person has it now, None when it is gone.
pub(super) fn entry_now(id: &str) -> R<Option<EntryNow>> {
    Ok(load()?.into_iter().find(|e| e.id == id).map(|e| EntryNow { on: e.on, saved: e.saved, moving: e.moving }))
}

pub(super) fn turn_off(id: &str) {
    if let Err(e) = change_one(id, |e| e.on = false) {
        logging::warn(&e);
    }
}

// ---------------------------------------------------------------- what became of the assets

/// A line of `<id>.<library>.log`, which is about the way to that library alone: one chosen again later is known what it had. The last about an asset counts.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
enum Line {
    /// It was there before, so it doesn't go.
    Old(String),
    /// All those from before `Entry::since` are noted.
    Since(i64),
    /// It went, or the person said that it stays.
    Done(String),
    Kept { uid: String, name: String, why: Left },
    /// The person had it go all the same, without the values of these fields.
    Goes { uid: String, drop_fields: Vec<String> },
}

#[derive(Default)]
struct Memory {
    of: HashMap<String, Line>,
    since: Option<i64>,
}

impl Memory {
    /// An error when it can't be read now: all would go once more if nothing were known of them.
    fn read(id: &str, to: &str) -> R<Memory> {
        let mut m = Memory::default();
        // a line cut short is as if it had not been written
        let text = bytes_of(&log(id, to))?;
        for line in text.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice(l).ok()) {
            match &line {
                Line::Since(t) => m.since = Some(*t),
                Line::Old(uid) | Line::Done(uid) | Line::Kept { uid, .. } | Line::Goes { uid, .. } => drop(m.of.insert(uid.clone(), line)),
            }
        }
        Ok(m)
    }
}

/// Where what became of the assets on their way to the library `to` is noted.
fn log(id: &str, to: &str) -> PathBuf {
    folder().join(format!("{id}.{}.log", to.to_ascii_lowercase()))
}

/// Forgets what was noted of an entry.
fn forget(id: &str) {
    for f in std::fs::read_dir(folder()).into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().starts_with(&format!("{id}."))) {
        let _ = std::fs::remove_file(f.path());
    }
}

fn text_of<'a>(lines: impl IntoIterator<Item = &'a Line>) -> String {
    lines.into_iter().filter_map(|l| serde_json::to_string(l).ok()).fold(String::from("\n"), |all, l| all + &l + "\n")
}

/// Adds to what is noted, on the drive for certain once this returns.
fn remember(id: &str, to: &str, lines: &[Line]) -> R<()> {
    let _one = lock()?;
    add_lines(id, to, lines)
}

/// The same for who holds the lock.
fn add_lines(id: &str, to: &str, lines: &[Line]) -> R<()> {
    let add = || -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log(id, to))?;
        f.write_all(text_of(lines).as_bytes())?;
        f.sync_data()
    };
    add().map_err(|e| format!("What was transferred can't be noted: {e}"))
}

/// Assets that wait for the person, for one reason.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Held {
    /// `Left::reason`
    reason: String,
    count: usize,
    names: Vec<String>,
    /// The fields the other library lacks.
    fields: Vec<String>,
    error: Option<ApiError>,
    /// All of them, of which a window only gets `asks`.
    uids: Vec<String>,
    /// The library they are held on their way to, and `Entry::saved` then: the entry may be changed while the question is open.
    to: String,
    saved: i64,
    /// Stands for all of this, so that an answer counts for what the person was shown.
    asks: String,
}

impl Held {
    fn asks(&self) -> String {
        blake3::hash(json!([self.reason, self.fields, self.uids, self.to, self.saved]).to_string().as_bytes()).to_hex()[..16].to_string()
    }

    fn is_of(&self, e: &Entry) -> bool {
        self.saved == e.saved && self.to.eq_ignore_ascii_case(&e.to.library)
    }
}

/// `<id>.json`, written by the process that runs the entry for all to read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Status {
    /// When assets last went, and how many.
    at: i64,
    count: usize,
    /// When the schedule last had its turn, and when it has the next while assets wait for it.
    ran: i64,
    next: i64,
    /// New ones that didn't go yet, why, and whether that passes by itself.
    waiting: usize,
    why: Option<ApiError>,
    passes: bool,
    /// How far those are that go now; `total` is 0 when none do.
    done: usize,
    total: usize,
    held: Vec<Held>,
}

impl Status {
    fn file(id: &str) -> PathBuf {
        folder().join(format!("{id}.json"))
    }

    fn read(id: &str) -> R<Status> {
        Ok(serde_json::from_slice(&bytes_of(&Status::file(id))?).unwrap_or_default())
    }

    /// How far a transfer is.
    fn goes(&mut self, run: &Run) {
        (self.done, self.total, self.why) = run.progress();
        self.passes = true;
    }
}

// ---------------------------------------------------------------- running them

/// What the process that runs them knows of an entry besides.
#[derive(Default)]
struct Live {
    entry: Entry,
    /// Of the file in `sources/`, as it was before the last look.
    mark: Vec<u8>,
    looked: Option<Instant>,
    /// `rest::times_shown` at the last turn. A library of the phone that isn't open says nothing of new photos.
    shown: u64,
    /// When to look again whatever happens.
    again: Option<Instant>,
    /// `net::networks` when a library couldn't be reached, until one could.
    unreached: Option<u64>,
    /// `Found::stamp` of what `new` and `goes` were found in.
    stamp: Option<String>,
    new: Vec<String>,
    goes: Vec<(String, Vec<String>)>,
    /// Since when there are any.
    since: Option<Instant>,
    /// Some of them wait out the entry's delay.
    rests: bool,
    /// When the person changed it while it was on.
    edited: Option<Instant>,
    /// `Found::stamp` of the last look at them.
    last: Option<String>,
    /// The person said so: nothing more is waited for.
    now: bool,
    /// Those that failed are tried once more.
    retry: bool,
}

struct Engine {
    _lock: File,
    live: HashMap<String, Arc<tokio::sync::Mutex<Live>>>,
    /// Why the entries couldn't be read the last time.
    unread: Option<String>,
}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

/// Whether this process runs the entries.
pub(super) fn runs_here() -> bool {
    ENGINE.lock().is_some()
}

fn sources() -> PathBuf {
    folder().join("sources")
}

/// Something changed in an open library of this device, by which a search may find others than before.
pub(crate) fn changed(library: &str) {
    let mark = sources().join(library.to_ascii_lowercase());
    if mark.exists() {
        let _ = std::fs::write(mark, format!("{:x}", fastrand::u64(..)));
    }
}

/// Keeps a file in `sources/` for each library of this device that is sent from.
fn mark_sources(entries: &[Entry]) {
    let wanted: HashSet<String> = entries.iter().filter(|e| e.on && e.from.computer.is_none()).map(|e| e.from.library.to_ascii_lowercase()).filter(|id| uid_bytes(id).is_some()).collect();
    let there: HashSet<String> = std::fs::read_dir(sources()).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    for gone in there.difference(&wanted) {
        let _ = std::fs::remove_file(sources().join(gone));
    }
    for new in wanted.difference(&there) {
        let _ = std::fs::create_dir_all(sources()).and_then(|_| std::fs::write(sources().join(new), []));
    }
}

/// Goes on with every entry. The process that does it may end at any time, so every process that stays calls this every few seconds.
pub(crate) fn go_on() {
    // most people have none
    if !file().is_file() {
        return;
    }
    let mut engine = ENGINE.lock();
    if engine.is_none() {
        let _ = std::fs::create_dir_all(folder());
        let lock = File::options().create(true).truncate(false).write(true).open(folder().join("lock")).ok().filter(|f| f.try_lock().is_ok());
        *engine = lock.map(|lock| Engine { _lock: lock, live: HashMap::new(), unread: None });
    }
    let Some(engine) = engine.as_mut() else { return };
    if rest::resting() {
        return;
    }
    let entries = match load() {
        Ok(entries) => entries,
        Err(e) => {
            // everything stays as it is until they can be
            if engine.unread.as_ref() != Some(&e) {
                logging::warn(&e);
            }
            engine.unread = Some(e);
            return;
        }
    };
    engine.unread = None;
    mark_sources(&entries);
    for (id, run) in carrier::by_themselves() {
        if !entries.iter().any(|e| e.id == id) {
            if run.is_over() { carrier::seen(&run.id) } else { run.halt() }
        }
    }
    engine.live.retain(|id, _| entries.iter().any(|e| e.id == *id));
    for entry in entries {
        // one that is still being looked at has its turn later
        let Ok(mut live) = engine.live.entry(entry.id.clone()).or_default().clone().try_lock_owned() else { continue };
        let shown = rest::times_shown();
        if live.shown != shown {
            (live.shown, live.looked, live.retry) = (shown, None, true);
        }
        runtime().spawn(async move {
            let Ok(before) = Status::read(&entry.id) else { return };
            let mut status = before.clone();
            step(&entry, &mut live, &mut status).await;
            let gone = load().is_ok_and(|all| all.iter().all(|e| e.id != entry.id));
            if status != before && !gone {
                let _ = serde_json::to_vec(&status).map(|s| filesystem::write_whole(&Status::file(&entry.id), &s));
            }
        });
    }
}

fn soon(wait: Duration) -> Option<Instant> {
    Some(Instant::now() + wait)
}

async fn step(entry: &Entry, live: &mut Live, status: &mut Status) {
    // new here, or changed by the person
    if live.entry.id.is_empty() || (live.entry.saved, live.entry.asked, live.entry.on) != (entry.saved, entry.asked, entry.on) {
        let known = !live.entry.id.is_empty();
        let edited = (live.entry.on && live.entry.saved != entry.saved).then(Instant::now);
        *live = Live { now: known && live.entry.asked != entry.asked, retry: true, shown: live.shown, edited, ..Default::default() };
    }
    live.entry = entry.clone();
    for (id, run) in carrier::by_themselves() {
        if id != entry.id {
            continue;
        }
        if !run.is_over() {
            if !entry.on || run.began_before(entry.saved) {
                run.halt();
            }
            return status.goes(&run);
        }
        if let Err(e) = take_in(entry, &run, live, status) {
            // it is still there to be taken in
            logging::warn(&e);
            status.why = Some(e.into());
            return;
        }
        carrier::seen(&run.id);
    }
    (status.done, status.total) = (0, 0);
    if !entry.on {
        (status.waiting, status.why) = (0, None);
        return;
    }
    if !live.now && live.edited.is_some_and(|t| t.elapsed() < EDITED) {
        return;
    }
    let mark = std::fs::read(sources().join(entry.from.library.to_ascii_lowercase())).unwrap_or_default();
    // another computer says nothing by itself, and is asked as often as for a copy of its library
    let every = entry.from.computer.as_ref().map(|c| {
        let every = if keeper::is_shown(&Place::new(c, &entry.from.library)) { keeper::OPEN } else { keeper::CLOSED };
        let every = interval_ms(&entry.interval).map_or(every, |gap| every.min(Duration::from_millis(gap as u64)));
        if live.rests { every.min(NOTHING_WAITS) } else { every }
    });
    // out of sight no computer is asked by the clock
    let quiet = rest::out_of_sight();
    let due = match (live.looked, live.again, live.unreached) {
        (None, ..) => true,
        (_, _, Some(on)) if quiet => on != net::networks() || mark != live.mark,
        (_, Some(at), _) if at <= Instant::now() => true,
        (Some(t), ..) => every.map_or(mark != live.mark, |every| !quiet && t.elapsed() >= every),
    };
    if !due {
        return;
    }
    (live.mark, live.looked, live.again, live.unreached) = (mark, Some(Instant::now()), None, None);
    let (why, passes) = match look(entry, live, status).await {
        Ok(()) | Err(Stop::Dropped) => return,
        Err(Stop::Again(e)) => (e, true),
        Err(Stop::Final(e)) => (e, false),
    };
    if status.why.as_ref() != Some(&why) {
        logging::info(&format!("an Auto-Transfer waits: {}", why.message));
    }
    (status.why, status.passes) = (Some(why), passes);
    live.unreached = live.again.is_none().then(net::networks);
    live.again = live.again.or(soon(match passes {
        true if status.waiting > 0 || status.why.as_ref().is_some_and(|e| e.code == "metered") => AWAY,
        true => NOTHING_WAITS,
        false => TROUBLE,
    }));
}

/// Notes what became of the assets of a transfer that is over.
fn take_in(entry: &Entry, run: &Run, live: &mut Live, status: &mut Status) -> R<()> {
    let (mut lines, mut went, mut trouble) = (vec![], 0, None);
    for (uid, name, end) in run.ends() {
        match end {
            Some(End::Gone | End::Arrived(_)) => {
                went += 1;
                lines.push(Line::Done(uid));
            }
            // nothing about the asset is wrong, so it goes another time
            Some(End::Left(Left { error: Some(e), .. })) if !run.got_to_items() || carrier::ends_all(&e.code) || e.code == "no_space" => trouble = Some(e),
            // one deleted meanwhile stays deleted, and one that is no longer to go is asked about again once it is
            Some(End::Left(Left { error: Some(e), .. })) if transfers::is_gone(&e) || transfers::is_unmatched(&e) => {}
            Some(End::Left(why)) => lines.push(Line::Kept { uid, name, why }),
            None => {}
        }
    }
    // the person may have chosen another library since
    remember(&entry.id, run.destination().unwrap_or(&entry.to.library), &lines)?;
    if went > 0 {
        (status.at, status.count) = (now_ms(), went);
        logging::info(&format!("an Auto-Transfer brought {went} assets"));
    }
    (live.stamp, live.again, status.why) = (None, soon(Duration::ZERO), None);
    if trouble.is_some() {
        (status.why, status.passes) = (trouble, false);
        live.again = soon(TROUBLE);
        // the turn, or the person who had it run, still has these to go
        status.ran = 0;
        live.now = entry.interval == "manual";
    }
    Ok(())
}

/// Looks what is new, and has it go once no more comes.
async fn look(entry: &Entry, live: &mut Live, status: &mut Status) -> Result<(), Stop> {
    let (from, to) = (entry.from.there()?, entry.to.there()?);
    // even asking what is new costs something
    if Place::of(&from).is_some() && keeper::waits() {
        return Err(Stop::Again(carrier::metered()));
    }
    let source = carrier::open(&from).await?;
    // another program lets go of the file soon
    let memory = |live: &mut Live| {
        Memory::read(&entry.id, &entry.to.library).map_err(|e| {
            live.again = soon(SETTLE);
            Stop::Again(e.into())
        })
    };
    // it couldn't be asked as the entry was saved
    if !entry.old && live.stamp.is_none() && memory(live)?.since != Some(entry.since) {
        let before = entry.finds(&source, Some(entry.since), None).await?;
        if !before.looked {
            (status.why, status.passes) = (Some(said("preparing", "errors.autoTransfer.preparing", Value::Null, "Starts after the location's first scan.".into())), true);
            live.again = soon(SETTLE);
            return Ok(());
        }
        note_old(entry, before.uids).map_err(|e| Stop::Again(e.into()))?;
        status.why = None;
    }
    let found = entry.finds(&source, None, live.stamp.clone()).await?;
    if let Some(uids) = &found.uids {
        sort_out(entry, uids, &memory(live)?, live, status);
        live.stamp = Some(found.stamp.clone());
    }
    rename(entry, &from, &to, found.name, None);
    status.waiting = live.new.len() + live.goes.len();
    (live.rests, status.next) = (false, 0);
    // a look is a little earlier or later than its turn
    let due = entry.turn(status.ran).is_some_and(|t| t <= now_ms() + SETTLE.as_millis() as i64);
    if status.waiting == 0 {
        (live.since, live.last, live.now, live.retry, status.why) = (None, None, false, false, None);
        if due { had_turn(entry, live, status) } else { wait_for_turn(entry, live, status) }
        return Ok(());
    }
    if !live.now && !due {
        status.why = None;
        wait_for_turn(entry, live, status);
        return Ok(());
    }
    let since = *live.since.get_or_insert_with(Instant::now);
    let same = live.last.replace(found.stamp.clone()) == Some(found.stamp);
    if !live.now && !(same && !found.busy) && since.elapsed() < if found.busy { IMPORTING } else { UNSETTLED } {
        live.again = soon(SETTLE);
        return Ok(());
    }
    let delay = delay_ms(&entry.delay);
    let ready: Vec<String> = if live.now || delay == 0 {
        live.new.clone()
    } else {
        let rested: HashSet<String> = entry.finds(&source, Some(now_ms() - delay), None).await?.uids.into_iter().flatten().collect();
        live.new.iter().filter(|uid| rested.contains(*uid)).cloned().collect()
    };
    if ready.is_empty() && live.goes.is_empty() {
        (live.rests, status.why) = (true, None);
        if entry.from.computer.is_none() {
            live.again = soon(RESTING);
        }
        had_turn(entry, live, status);
        return Ok(());
    }
    if carrier::costs(&from, &to) {
        return Err(Stop::Again(carrier::metered()));
    }
    let into = entry.into.as_ref().and_then(|f| f.uid.clone());
    let there = carrier::open(&to).await?.ready(into.as_deref()).await?;
    rename(entry, &from, &to, None, there["into"].as_str());
    // those the person answered for go by themselves, as only they may lose values
    let (items, drop_fields) = if live.goes.is_empty() {
        (ready, vec![])
    } else {
        let fields: HashSet<String> = live.goes.iter().flat_map(|g| g.1.iter().cloned()).collect();
        (live.goes.iter().map(|g| g.0.clone()).collect(), fields.into_iter().collect())
    };
    let count = items.len();
    let by_itself = Some(ByItself { entry: entry.id.clone(), saved: entry.saved, tags: entry.tags.clone(), folders: entry.folders, rule: Some(entry.rule()) });
    match carrier::begin(carrier::Asked { from, to, items: Some(items), folders: vec![], into, moving: entry.moving, drop_fields, by_itself }).await {
        Ok(_) => {
            (status.why, status.total, status.ran) = (None, count, now_ms());
            // what comes after these wasn't meant
            live.now &= !live.goes.is_empty();
            (live.since, live.last, live.retry) = (None, None, false);
        }
        // all of them were deleted just now
        Err(Stop::Final(e)) if e.code == "not_found" => (live.stamp, live.again) = (None, soon(SETTLE)),
        Err(e) => return Err(e),
    }
    Ok(())
}

/// The schedule had its turn, and the next is a whole interval away.
fn had_turn(entry: &Entry, live: &mut Live, status: &mut Status) {
    if interval_ms(&entry.interval).is_some() {
        status.ran = now_ms();
        wait_for_turn(entry, live, status);
    }
}

/// Looks again when the schedule has its next turn. What another computer has is asked for by `step`.
fn wait_for_turn(entry: &Entry, live: &mut Live, status: &mut Status) {
    let Some(turn) = entry.turn(status.ran).filter(|t| *t > 0) else { return };
    if status.waiting > 0 {
        status.next = turn;
    }
    if entry.from.computer.is_none() {
        live.again = soon(Duration::from_millis((turn - now_ms()).max(0) as u64));
    }
}

/// Tells of what was found what is new, what the person answered for and what waits for an answer.
fn sort_out(entry: &Entry, uids: &[String], memory: &Memory, live: &mut Live, status: &mut Status) {
    (live.new, live.goes, status.held) = (vec![], vec![], vec![]);
    for uid in uids {
        match memory.of.get(uid) {
            None => live.new.push(uid.clone()),
            Some(Line::Goes { drop_fields, .. }) => live.goes.push((uid.clone(), drop_fields.clone())),
            Some(Line::Kept { why, .. }) if live.retry && why.reason == "failed" => live.new.push(uid.clone()),
            Some(Line::Kept { name, why, .. }) => {
                let at = status.held.iter().position(|h| h.reason == why.reason).unwrap_or_else(|| {
                    status.held.push(Held { reason: why.reason.clone(), error: why.error.clone(), to: entry.to.library.clone(), saved: entry.saved, ..Default::default() });
                    status.held.len() - 1
                });
                let held = &mut status.held[at];
                held.count += 1;
                held.uids.push(uid.clone());
                if held.names.len() < NAMES {
                    held.names.push(name.clone());
                }
                for f in &why.fields {
                    if !held.fields.contains(f) {
                        held.fields.push(f.clone());
                    }
                }
            }
            Some(_) => {}
        }
    }
    status.held.iter_mut().for_each(|h| h.asks = h.asks());
}

/// Notes that what was there before the entry doesn't go.
fn note_old(entry: &Entry, uids: Option<Vec<String>>) -> R<()> {
    let memory = Memory::read(&entry.id, &entry.to.library)?;
    let old = uids.into_iter().flatten().filter(|uid| !memory.of.contains_key(uid)).map(Line::Old);
    remember(&entry.id, &entry.to.library, &old.chain([Line::Since(entry.since)]).collect::<Vec<_>>())
}

/// Keeps the names of an entry's libraries and folders as they are called now.
fn rename(entry: &Entry, from: &Path, to: &Path, what: Option<String>, into: Option<&str>) {
    let mut e = entry.clone();
    let set = |name: &mut String, now: &str| if !now.is_empty() && name != now { *name = now.into(); true } else { false };
    let mut changed = set(&mut e.from.name, &carrier::named(from).0) | set(&mut e.to.name, &carrier::named(to).0) | set(&mut e.what.name, what.as_deref().unwrap_or_default());
    if let Some(f) = &mut e.into {
        changed |= set(&mut f.name, into.unwrap_or_default());
    }
    if changed {
        // names alone, whatever else the person changes meanwhile
        let _ = change_one(&entry.id, |now| {
            (now.from.name, now.to.name) = (if now.from.is(&e.from) { e.from.name } else { now.from.name.clone() }, if now.to.is(&e.to) { e.to.name } else { now.to.name.clone() });
            if now.what.uid == e.what.uid {
                now.what.name = e.what.name;
            }
            if let (Some(now), Some(f)) = (&mut now.into, e.into) {
                if now.uid == f.uid {
                    now.name = f.name;
                }
            }
        });
    }
}

// ---------------------------------------------------------------- what a window asks

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum Asked {
    List,
    /// Adds an entry, or changes the one with its id.
    Save { entry: Entry },
    Remove { id: String },
    Switch { id: String, on: bool },
    Run { id: String },
    /// What the person decided about the assets of one question (`Held::asks`).
    Answer { id: String, asks: String, goes: bool, #[serde(default)] drop_fields: Vec<String> },
    /// The lists of the sidebar of a library, to choose from.
    Sidebar { library: PathBuf },
}

/// Does what a window asks. All but `Sidebar` answer the entries as they are then, each with how it stands.
pub(crate) async fn asked(what: Asked) -> Result<Value, ApiError> {
    runtime().spawn(async move {
        let entries = match what {
            // of a damaged file as none, until a change sets it aside
            Asked::List => read()?.entries,
            Asked::Save { entry } => save(entry).await?,
            Asked::Remove { id } => {
                let rest = change(|all| all.retain(|e| e.id != id))?;
                forget(&id);
                rest
            }
            Asked::Switch { id, on } => match load()?.into_iter().find(|e| e.id == id) {
                // on for the first time, it begins now
                Some(e) if on && e.since == 0 => save(Entry { on, ..e }).await?,
                _ => change_one(&id, |e| e.on = on)?,
            },
            Asked::Run { id } => change_one(&id, |e| e.asked = now_ms())?,
            Asked::Answer { id, asks, goes, drop_fields } => {
                // it may be gone meanwhile
                let _one = lock()?;
                if let Some(e) = load()?.into_iter().find(|e| e.id == id) {
                    let held = Status::read(&id)?.held.into_iter().find(|h| h.asks == asks && h.is_of(&e));
                    let held = held.ok_or_else(|| said("changed", "errors.autoTransfer.asksOther", Value::Null, "The assets that need a decision have changed. Check the list again.".into()))?;
                    let memory = Memory::read(&id, &e.to.library)?.of;
                    let waits = held.uids.into_iter().filter(|uid| matches!(memory.get(uid), Some(Line::Kept { why, .. }) if why.reason == held.reason));
                    let lines: Vec<Line> = waits.map(|uid| if goes { Line::Goes { uid, drop_fields: drop_fields.clone() } } else { Line::Done(uid) }).collect();
                    add_lines(&id, &e.to.library, &lines)?;
                }
                drop(_one);
                change_one(&id, |e| e.asked = now_ms())?
            }
            Asked::Sidebar { library } => return carrier::open(&library).await.map_err(carrier::failure)?.sidebar().await.map_err(carrier::failure),
        };
        Ok(shown(entries))
    })
    .await
    .map_err(|e| ApiError::from(e.to_string()))?
}

/// Entries with how each stands, for a window.
fn shown(entries: Vec<Entry>) -> Value {
    let runs = carrier::by_themselves();
    entries.into_iter().map(|e| {
        let mut status = Status::read(&e.id).unwrap_or_default();
        // as it is this moment, where this process runs them
        if let Some((_, run)) = runs.iter().find(|(id, r)| *id == e.id && !r.is_over()) {
            status.goes(run);
        }
        status.held.iter_mut().for_each(|h| h.uids.clear());
        let mut v = json!(e);
        for (side, s) in [("from", &e.from), ("to", &e.to)] {
            if let Some(path) = s.path() {
                let (name, computer) = carrier::named(&path);
                (v[side]["name"], v[side]["computerName"], v[side]["path"]) = (json!(name), json!(computer), json!(path));
            }
        }
        v["status"] = json!(status);
        v
    }).collect()
}

/// Keeps an entry as the person has it now. One that is off may lack something still.
async fn save(mut e: Entry) -> Result<Vec<Entry>, ApiError> {
    if !e.from.library.is_empty() && e.from.is(&e.to) {
        return Err(said("bad_request", "errors.autoTransfer.same", Value::Null, "Choose two different libraries.".into()));
    }
    if e.on && (e.from.library.is_empty() || e.to.library.is_empty() || (e.what.kind != Kind::All && e.what.uid.is_none())) {
        return Err(said("bad_request", "errors.autoTransfer.incomplete", Value::Null, "Choose what to transfer and a destination library.".into()));
    }
    let before = read()?.entries.into_iter().find(|b| b.id == e.id);
    if before.is_none() {
        e.id = new_uid();
    }
    // what else the window has of it, such as how it stands
    e.extra.clear();
    e.saved = now_ms();
    e.asked = before.as_ref().map_or(0, |b| b.asked);
    e.tags.retain(|t| !t.trim().is_empty());
    let anew = before.as_ref().is_none_or(|b| b.since == 0 || !b.goes_where(&e) || b.old != e.old);
    e.since = match &before {
        Some(b) if !anew => b.since,
        _ if e.on => e.saved,
        _ => 0,
    };
    let begins = anew && e.on;
    if before.is_some() && begins && e.old {
        // what was there goes now, but nothing a second time to the same library
        let kept: Vec<Line> = Memory::read(&e.id, &e.to.library)?.of.into_values().filter(|l| !matches!(l, Line::Old(_))).collect();
        let _one = lock()?;
        filesystem::write_whole(&log(&e.id, &e.to.library), text_of(&kept).as_bytes()).map_err(|e| format!("Auto-Transfer not changed: {e}"))?;
    }
    if begins && !e.old {
        // everything that comes from now on is new, whatever the clock of its computer says; a library that can't be asked now is asked by `look`
        let there = async {
            let from = e.from.there()?;
            if Place::of(&from).is_some() && keeper::waits() { Err(Stop::Again(carrier::metered())) } else { e.finds(&carrier::open(&from).await?, Some(i64::MAX), None).await }
        };
        if let Some(found) = there.await.ok().filter(|f| f.looked) {
            note_old(&e, found.uids)?;
        }
    }
    Ok(change(|all| match all.iter_mut().find(|x| x.id == e.id) {
        Some(x) => *x = Entry { extra: std::mem::take(&mut x.extra), ..e },
        None => all.push(e),
    })?)
}
