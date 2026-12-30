//! What was changed here while a library couldn't be reached, until its computer has it: `outbox.db` in the library's folder, beside the copy and never replaced with it.
//! Reading is joined there (`library::reading`) and needs no question; one edit stands for all that was read of an item. Other edits (`library::offline`) are made there unless the library was changed too, and one that isn't made stays here until the person decides. Each is sent as often as it takes, and counts once.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::api::ApiError;
use crate::core::db::Db;
use crate::core::library::changes::Changed;
use crate::core::library::offline::{self, Outcome};
use crate::core::library::reading::{self, Reading};
use crate::core::model::now_ms;
use crate::core::remote::client::Link;
use crate::core::remote::{keeper, kept};
use crate::core::remote::network::Place;
use crate::core::remote::service::{error, Service};
use crate::core::system::{filesystem, logging};

type R<T> = Result<T, String>;

const READING: &str = "reading";
const EDIT: &str = "edit";
/// Names in `meta`: how far the copy had come as the oldest edit waiting was made (`Ctx::seen`), and that the library didn't know it.
const OPENED: &str = "opened";
const HELD: &str = "held";
/// What was sent stays this long: the next copy may be of a snapshot from just before (`snapshot::PAUSE_MOST`), and shows it only with this.
const SETTLES_MS: i64 = 60_000;
/// Edits sent together.
const AT_ONCE: usize = 200;
/// Held while they are sent, and how long another one waits for that.
const LOCK: &str = "outbox.lock";
const SENDS_MOST: Duration = Duration::from_secs(60);
/// What came of the edits taken here lately: one whose answer was lost comes once more, maybe after somebody here undid it.
static TAKEN: Mutex<VecDeque<(String, Outcome)>> = Mutex::new(VecDeque::new());
const TAKEN_MOST: usize = 10_000;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS edits (
        seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, command TEXT NOT NULL, item TEXT NOT NULL, value TEXT NOT NULL,
        at INTEGER NOT NULL, sent INTEGER NOT NULL DEFAULT 0, name TEXT NOT NULL DEFAULT '', label TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX IF NOT EXISTS idx_edits_item ON edits(item);
    CREATE TABLE IF NOT EXISTS tried (id TEXT PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS refused (
        id TEXT PRIMARY KEY, item TEXT NOT NULL, label TEXT NOT NULL, value TEXT NOT NULL, outcome TEXT NOT NULL, at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Edit {
    id: String,
    command: String,
    /// The item's id.
    item: String,
    value: Value,
    /// When the status or the progress changed last, by the clock of the device; a bookmark or a day added later doesn't make them newer.
    at: i64,
}

/// All that is sent at once.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Sent {
    /// What the device's clock says now.
    clock: i64,
    /// How far the copy had come that the edits were made in; left out once the person said that they go to this library.
    opened: Option<String>,
    edits: Vec<Edit>,
}

/// What came of one of them.
#[derive(Serialize, Deserialize)]
struct Answer {
    id: String,
    #[serde(flatten)]
    outcome: Outcome,
}

/// An edit that wasn't made.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Refused {
    id: String,
    item: String,
    /// The item's name.
    label: String,
    edit: offline::Edit,
    #[serde(flatten)]
    outcome: Outcome,
}

fn path(place: &Place) -> PathBuf {
    kept::folder().join(place.name()).join("outbox.db")
}

/// The outbox, when there is one; `make` it otherwise.
fn open(place: &Place, make: bool) -> R<Option<Connection>> {
    let e = |e: rusqlite::Error| e.to_string();
    let path = path(place);
    if !make && !path.is_file() {
        return Ok(None);
    }
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).map_err(|e| e.to_string())?;
    let c = Connection::open(path).map_err(e)?;
    c.busy_timeout(Duration::from_secs(10)).map_err(e)?;
    c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;").map_err(e)?;
    c.execute_batch(SCHEMA).map_err(e)?;
    Ok(Some(c))
}

/// How many edits the computer with the library doesn't have yet.
pub(crate) fn waiting(place: &Place) -> usize {
    open(place, false).ok().flatten().and_then(|c| c.query_row("SELECT count(*) FROM edits WHERE sent = 0", [], |r| r.get::<_, i64>(0)).ok()).unwrap_or(0) as usize
}

/// An item's reading as this device knows it.
#[derive(Clone, Debug, Default)]
pub(super) struct Read {
    pub(super) record: Value,
    pub(super) status: String,
    pub(super) progress: Value,
    pub(super) days: Vec<String>,
    /// Whether any of it was changed here.
    pub(super) changed: bool,
}

impl Read {
    fn of(db: &Db, id: i64) -> R<Read> {
        let first = |key| reading::values(db, id, key).map(|v| v.into_iter().next());
        let progress = first(reading::PROGRESS)?.and_then(|p| p.parse::<f64>().ok()).map_or(Value::Null, |p| json!(p as i64));
        Ok(Read { record: reading::record(db, id)?, status: first(reading::STATUS)?.unwrap_or_default(), progress, days: reading::values(db, id, reading::DATES)?, changed: false })
    }

    fn with(&mut self, r: &Reading) {
        if let Some(record) = &r.record {
            self.record = reading::join(&self.record, record);
        }
        if let Some(status) = &r.status {
            self.status.clone_from(status);
        }
        if let Some(progress) = &r.progress {
            self.progress = progress.clone();
        }
        self.days = r.days_with(std::mem::take(&mut self.days));
        self.changed = true;
    }
}

/// Those a copy from `current` doesn't have yet.
fn readings(c: &Connection, item: &str, current: i64) -> rusqlite::Result<Vec<(i64, bool, Reading)>> {
    let mut st = c.prepare("SELECT seq, sent, value FROM edits WHERE item = ? AND command = 'reading' AND (sent = 0 OR sent >= ?) ORDER BY seq")?;
    let rows = st.query_map(params![item, current], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default())))?;
    rows.collect()
}

/// An item's reading as its copy from `current` has it, with what was read here since.
pub(super) fn read(place: &Place, db: &Db, id: i64, current: i64) -> R<Read> {
    let mut read = Read::of(db, id)?;
    if let Some(c) = open(place, false)? {
        for (.., r) in readings(&c, &uid(db, id)?, current).map_err(|e| e.to_string())? {
            read.with(&r);
        }
    }
    Ok(read)
}

fn uid(db: &Db, id: i64) -> R<String> {
    db.uids(&[id])?.pop().map(|(_, uid)| uid).ok_or("not found".into())
}

/// A change to what was read: the reader's record, or fields of the item about reading.
pub(super) enum Change<'a> {
    Record(&'a Value),
    Fields(&'a serde_json::Map<String, Value>),
}

/// Whether these fields are about reading alone.
pub(super) fn of_reading(fields: &serde_json::Map<String, Value>) -> bool {
    !fields.is_empty() && fields.keys().all(|k| [reading::STATUS, reading::PROGRESS, reading::DATES].contains(&k.as_str()))
}

/// Notes a change to what was read of an item, for when its library can be reached again. `current` is when the copy is from.
pub(super) fn note(place: &Place, db: &Db, id: i64, current: i64, change: Change) -> R<()> {
    noted(place, &uid(db, id)?, Read::of(db, id)?, current, change)
}

/// What was read of an item whose library has no copy here, as the window knows it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Apart {
    /// The item's id.
    item: String,
    /// What the library had when it last answered: the time of its record, the status and the days read.
    at: i64,
    status: String,
    days: Vec<String>,
    record: Option<Value>,
    fields: Option<serde_json::Map<String, Value>>,
}

/// `note` for such an item.
pub(super) fn note_apart(place: &Place, read: Apart) -> R<()> {
    let had = Read { record: json!({"at": read.at}), status: read.status, days: read.days, ..Default::default() };
    let change = match (&read.record, &read.fields) {
        (Some(record), _) => Change::Record(record),
        (_, Some(fields)) if of_reading(fields) => Change::Fields(fields),
        _ => return Err("That isn't about reading".into()),
    };
    noted(place, &read.item, had, i64::MAX, change)
}

fn noted(place: &Place, uid: &str, mut now: Read, current: i64, change: Change) -> R<()> {
    let e = |e: rusqlite::Error| e.to_string();
    let mut c = open(place, true)?.ok_or("The change couldn't be kept")?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate).map_err(e)?;
    let theirs = reading::at(&now.record);
    let before = readings(&tx, uid, current).map_err(e)?;
    before.iter().for_each(|(.., r)| now.with(r));
    let (seq, mut r) = before.into_iter().rev().find(|(_, sent, _)| !sent).map(|(seq, _, r)| (Some(seq), r)).unwrap_or_else(|| (None, Reading { before: now.status.clone(), ..Default::default() }));
    let newer = matches!(&change, Change::Fields(f) if f.contains_key(reading::STATUS) || f.contains_key(reading::PROGRESS));
    match change {
        Change::Record(new) => {
            if reading::at(new) > reading::at(&now.record) {
                (r.placed, r.saw) = (true, theirs);
            }
            r.record = Some(reading::join(&now.record, new));
        }
        Change::Fields(fields) => {
            if let Some(v) = fields.get(reading::STATUS) {
                r.status = Some(v.as_str().unwrap_or_default().into());
            }
            if let Some(v) = fields.get(reading::PROGRESS) {
                r.progress = Some(v.clone());
            }
            if let Some(v) = fields.get(reading::DATES) {
                let days: Vec<String> = match v {
                    Value::Array(list) => list.iter().filter_map(Value::as_str).map(String::from).collect(),
                    one => one.as_str().map(String::from).into_iter().collect(),
                };
                let had: Vec<String> = now.days.iter().map(|d| d.chars().take(10).collect()).collect();
                let (added, gone): (Vec<_>, Vec<_>) = (days.iter().filter(|d| !had.contains(d)).cloned().collect(), had.into_iter().filter(|d| !days.contains(d)).collect());
                r.days.retain(|d| !gone.contains(d));
                r.not_days.retain(|d| !added.contains(d));
                r.days.extend(added);
                r.not_days.extend(gone);
            }
        }
    }
    if newer {
        r.saw = theirs;
    }
    let (id, value) = (uuid::Uuid::new_v4().simple().to_string(), json!(r).to_string());
    // what is being sent now keeps its name there, so this is sent after it
    match seq {
        Some(seq) => tx.execute("UPDATE edits SET id = ?1, value = ?2, at = CASE WHEN ?3 THEN ?4 ELSE at END WHERE seq = ?5", params![id, value, newer, now_ms(), seq]),
        None => tx.execute("INSERT INTO edits(id, command, item, value, at) VALUES(?, ?, ?, ?, ?)", params![id, READING, uid, value, now_ms()]),
    }
    .map_err(e)?;
    tx.commit().map_err(e)
}

fn meta(c: &Connection, key: &str) -> Option<String> {
    c.query_row("SELECT value FROM meta WHERE key = ?", [key], |r| r.get(0)).ok()
}

fn set_meta(c: &Connection, key: &str, value: Option<&str>) -> rusqlite::Result<usize> {
    match value {
        Some(value) => c.execute("INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2", [key, value]),
        None => c.execute("DELETE FROM meta WHERE key = ?", [key]),
    }
}

/// An edit of an item, by its id and the name it has.
pub(super) struct Edited {
    pub(super) item: String,
    pub(super) label: String,
    pub(super) edit: offline::Edit,
}

fn add(tx: &Connection, e: Edited) -> R<()> {
    let sql = |e: rusqlite::Error| e.to_string();
    let name = e.edit.name();
    let before = tx.query_row("SELECT seq, value, id IN (SELECT id FROM tried) FROM edits WHERE item = ? AND name = ? AND command = ? AND sent = 0", [&e.item, &name, EDIT], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?))).optional().map_err(sql)?;
    let mut edit = e.edit;
    if let Some((seq, value, tried)) = before {
        edit = edit.after(serde_json::from_str(&value).map_err(|e| e.to_string())?, tried);
        tx.execute("DELETE FROM edits WHERE seq = ?", [seq]).map_err(sql)?;
    }
    tx.execute("INSERT INTO edits(id, command, item, value, at, name, label) VALUES(?, ?, ?, ?, ?, ?, ?)", params![uuid::Uuid::new_v4().simple().to_string(), EDIT, e.item, json!(edit).to_string(), now_ms(), name, e.label]).map(|_| ()).map_err(sql)
}

/// Notes edits for when the library can be reached again. `opened`: how far the copy has come.
pub(super) fn keep(place: &Place, opened: &str, edits: Vec<Edited>) -> R<()> {
    let e = |e: rusqlite::Error| e.to_string();
    let mut c = open(place, true)?.ok_or("The change couldn't be kept")?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate).map_err(e)?;
    let waiting: i64 = tx.query_row("SELECT count(*) FROM edits WHERE command = ? AND sent = 0", [EDIT], |r| r.get(0)).map_err(e)?;
    if waiting == 0 {
        set_meta(&tx, OPENED, Some(opened)).map_err(e)?;
    }
    for edited in edits {
        add(&tx, edited)?;
    }
    tx.commit().map_err(e)
}

/// The edits a copy from `current` doesn't have yet, by the items they are of.
pub(super) fn missing(place: &Place, current: i64) -> R<Vec<(String, offline::Edit)>> {
    let e = |e: rusqlite::Error| e.to_string();
    let Some(c) = open(place, false)? else { return Ok(vec![]) };
    let mut st = c.prepare("SELECT item, value FROM edits WHERE command = ? AND (sent = 0 OR sent >= ?) ORDER BY seq").map_err(e)?;
    let rows = st.query_map(params![EDIT, current], |r| Ok((r.get(0)?, r.get::<_, String>(1)?))).and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>).map_err(e)?;
    rows.into_iter().map(|(item, value)| Ok((item, serde_json::from_str(&value).map_err(|e| e.to_string())?))).collect()
}

/// Tells one state of those edits from another.
pub(super) fn mark(place: &Place, current: i64) -> R<(i64, i64)> {
    let Some(c) = open(place, false)? else { return Ok((0, 0)) };
    c.query_row("SELECT count(*), COALESCE(max(seq), 0) FROM edits WHERE command = ? AND (sent = 0 OR sent >= ?)", params![EDIT, current], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())
}

/// The edits that weren't made, the oldest first.
pub(crate) fn refused(place: &Place) -> R<Vec<Refused>> {
    let e = |e: rusqlite::Error| e.to_string();
    let Some(c) = open(place, false)? else { return Ok(vec![]) };
    let mut st = c.prepare("SELECT id, item, label, value, outcome FROM refused ORDER BY at, id").map_err(e)?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))).and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>).map_err(e)?;
    let read = |(id, item, label, edit, outcome): (String, String, String, String, String)| Some(Refused { id, item, label, edit: serde_json::from_str(&edit).ok()?, outcome: serde_json::from_str(&outcome).ok()? });
    Ok(rows.into_iter().filter_map(read).collect())
}

/// How many edits weren't made, and whether the others wait since the library isn't known to be the one they were made in.
pub(crate) fn undecided(place: &Place) -> (usize, bool) {
    let Some(c) = open(place, false).ok().flatten() else { return (0, false) };
    (c.query_row("SELECT count(*) FROM refused", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize, meta(&c, HELD).is_some())
}

/// Decides about edits that weren't made: with `mine` they are made after all, in place of what the library has; without it they are forgotten.
pub(crate) fn settle_refused(place: &Place, ids: &[String], mine: bool) -> R<()> {
    let e = |e: rusqlite::Error| e.to_string();
    let all = refused(place)?;
    let Some(mut c) = open(place, false)? else { return Ok(()) };
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate).map_err(e)?;
    for r in all.into_iter().filter(|r| ids.contains(&r.id)) {
        tx.execute("DELETE FROM refused WHERE id = ?", [&r.id]).map_err(e)?;
        if let (true, offline::Edit::Set { key, value, made, field, .. }, Outcome::Changed { theirs }) = (mine, r.edit, r.outcome) {
            // one made here since then is the later word
            let later: i64 = tx.query_row("SELECT count(*) FROM edits WHERE item = ? AND name = ? AND command = ? AND sent = 0", [&r.item, &key, EDIT], |r| r.get(0)).map_err(e)?;
            if later == 0 {
                add(&tx, Edited { item: r.item, label: r.label, edit: offline::Edit::Set { key, value, made, seen: vec![theirs], field } })?;
            }
        }
    }
    tx.commit().map_err(e)
}

/// Sends what waits to a library that isn't known to be the one it was made in, or forgets it.
pub(crate) fn settle_held(place: &Place, send: bool) -> R<()> {
    let e = |e: rusqlite::Error| e.to_string();
    let Some(mut c) = open(place, false)? else { return Ok(()) };
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate).map_err(e)?;
    if !send {
        tx.execute("DELETE FROM edits WHERE command = ? AND sent = 0", [EDIT]).map_err(e)?;
    }
    set_meta(&tx, OPENED, None).map_err(e)?;
    set_meta(&tx, HELD, None).map_err(e)?;
    tx.commit().map_err(e)
}

/// Gives the library what was changed here, in the order it was.
pub(super) fn send(place: &Place, link: &Link) -> Result<(), ApiError> {
    let e = |e: rusqlite::Error| ApiError::from(e.to_string());
    if !path(place).is_file() {
        return Ok(());
    }
    // the window that found the computer again and what keeps the copy send too, and what one of them sent twice could undo what is done there since
    let _alone = filesystem::lock_for_change(&path(place).with_file_name(LOCK), SENDS_MOST).map_err(|_| ApiError::from("Changes made offline are still being sent"))?;
    let Some(c) = open(place, false)? else { return Ok(()) };
    loop {
        let held = meta(&c, HELD).is_some();
        let mut st = c.prepare("SELECT id, command, item, value, at FROM edits WHERE sent = 0 AND (command = 'reading' OR NOT ?) ORDER BY seq LIMIT ?").map_err(e)?;
        let rows = st.query_map(params![held, AT_ONCE], |r| Ok(Edit { id: r.get(0)?, command: r.get(1)?, item: r.get(2)?, value: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(), at: r.get(4)? }));
        let edits: Vec<Edit> = rows.and_then(Iterator::collect).map_err(e)?;
        if edits.is_empty() {
            return Ok(());
        }
        let opened = meta(&c, OPENED).filter(|_| edits.iter().any(|x| x.command == EDIT));
        // from now on the library may have them, whether an answer comes or not
        let tx = c.unchecked_transaction().map_err(e)?;
        for edit in &edits {
            tx.execute("INSERT OR IGNORE INTO tried(id) VALUES(?)", [&edit.id]).map_err(e)?;
        }
        tx.commit().map_err(e)?;
        let got = match link.wait_for(Method::POST, &format!("/l/{}/copy/edits", place.library), Some(json!(Sent { clock: now_ms(), opened, edits }))) {
            // what was read is sent without the rest
            Err(e) if e.code == "replaced" => {
                set_meta(&c, HELD, Some("1")).map_err(|e| ApiError::from(e.to_string()))?;
                continue;
            }
            got => got?,
        };
        let done: Vec<Answer> = serde_json::from_slice(&got).map_err(|e| e.to_string())?;
        if done.is_empty() {
            return Err(ApiError::from(format!("{} didn't take the changes made here", link.name())));
        }
        let tx = c.unchecked_transaction().map_err(e)?;
        for Answer { id, outcome } in done {
            // one changed again meanwhile has another id, and is sent as that
            if outcome == Outcome::Made {
                tx.execute("UPDATE edits SET sent = ? WHERE id = ? AND sent = 0", params![now_ms(), id]).map_err(e)?;
            } else {
                tx.execute("INSERT INTO refused(id, item, label, value, outcome, at) SELECT id, item, label, value, ?, ? FROM edits WHERE id = ? AND sent = 0", params![json!(outcome).to_string(), now_ms(), id]).map_err(e)?;
                tx.execute("DELETE FROM edits WHERE id = ? AND sent = 0", [id]).map_err(e)?;
            }
        }
        tx.commit().map_err(e)?;
    }
}

/// The same for each library of a computer that can be reached again, whose copies are brought up to date then.
pub(super) fn send_all(link: &Link) {
    for place in link.places() {
        if waiting(&place) > 0 {
            if let Err(e) = send(&place, link) {
                logging::warn(&format!("changes made offline weren't sent yet: {}", e.message));
            }
        }
        keeper::poke(&place);
    }
}

/// Forgets what the copy has by now.
pub(super) fn settle(place: &Place) -> R<()> {
    let Some(c) = open(place, false)? else { return Ok(()) };
    c.execute("DELETE FROM edits WHERE sent <> 0 AND sent < ?", [now_ms() - SETTLES_MS]).and_then(|_| c.execute("DELETE FROM tried WHERE id NOT IN (SELECT id FROM edits)", [])).map(|_| ()).map_err(|e| e.to_string())
}

/// Makes what was changed here, and what the copy from `current` lacks of it, in the library the copy becomes (`adopt`).
pub(super) fn apply(place: &Place, db: &Db, current: i64) -> R<()> {
    let e = |e: rusqlite::Error| e.to_string();
    let Some(c) = open(place, false)? else { return Ok(()) };
    let mut st = c.prepare("SELECT id, command, item, value, at FROM edits WHERE sent = 0 OR sent >= ? ORDER BY seq").map_err(e)?;
    let rows: Vec<(String, String, String, String, i64)> = st.query_map([current], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).and_then(Iterator::collect).map_err(e)?;
    for (edit, command, item, value, at) in rows {
        let Some(id) = db.asset_by_uid(&item) else { continue };
        if command == READING {
            reading::arrive(db, id, &edit, serde_json::from_str(&value).map_err(|e| e.to_string())?, at, now_ms())?;
        } else if let Err(e) = offline::make(db, id, &serde_json::from_str(&value).map_err(|e| e.to_string())?) {
            logging::warn(&format!("a change made offline isn't in the new library: {e}"));
        }
    }
    Ok(())
}

/// Takes what was changed on another device, and answers what came of each edit that is done with. Edits made in another state of the library, such as before a backup was put back, wait for the person there (`replaced`).
pub(super) async fn receive(State(s): State<Service>, Json(sent): Json<Sent>) -> Response {
    if sent.edits.len() > AT_ONCE {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let clock = sent.clock;
    let got = s.work(&s.copies, move |host| {
        if let Some(opened) = &sent.opened {
            if !host.session().with_lib(|l| Ok(l.ctx.goes_on(opened))).unwrap_or(true) {
                return None;
            }
        }
        let mut done = vec![];
        for edit in sent.edits.into_iter().filter(|e| [READING, EDIT].contains(&e.command.as_str())) {
            let id = edit.id.clone();
            let before = TAKEN.lock().iter().rev().find(|t| t.0 == id).map(|t| t.1.clone());
            if let Some(outcome) = before {
                done.push(Answer { id, outcome });
                continue;
            }
            let outcome = Arc::new(Mutex::new(Outcome::Made));
            let told = outcome.clone();
            let made = host.session().write_answered(move |db| {
                let (what, changed) = take(db, edit, clock);
                *told.lock() = what;
                Ok(changed)
            });
            // the library is closing or busy: it is sent again
            if made.is_err() {
                break;
            }
            let outcome = outcome.lock().clone();
            let mut taken = TAKEN.lock();
            if taken.len() == TAKEN_MOST {
                taken.pop_front();
            }
            taken.push_back((id.clone(), outcome.clone()));
            drop(taken);
            done.push(Answer { id, outcome });
        }
        Some(done)
    });
    match got.await {
        Some(Some(done)) => Json(done).into_response(),
        Some(None) => error(StatusCode::CONFLICT, "replaced", "The library isn't known to be the one these changes were made in"),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Makes one of them. Reading of an item that is gone is over as well, as is reading that can't be joined.
fn take(db: &mut Db, edit: Edit, clock: i64) -> (Outcome, Changed) {
    if edit.command == EDIT {
        let made = serde_json::from_value(edit.value).map_err(|e| e.to_string()).and_then(|e| offline::arrive(db, &edit.item, &e));
        return made.unwrap_or_else(|why| (Outcome::Refused { why }, Changed::default()));
    }
    let Some(item) = db.asset_by_uid(&edit.item) else { return (Outcome::Made, Changed::default()) };
    let new = serde_json::from_value(edit.value).map_err(|e| e.to_string());
    let joined = db.in_tx(|db| new.and_then(|new| reading::arrive(db, item, &edit.id, new, edit.at, clock)));
    let changed = joined.unwrap_or_else(|e| {
        logging::error(&format!("reading from another device wasn't taken over: {e}"));
        Changed::default()
    });
    (Outcome::Made, changed)
}

/// Removes the outbox of a library that is no longer in the list, or whose copy has it all.
pub(crate) fn remove(place: &Place) {
    for name in ["outbox.db", "outbox.db-wal", "outbox.db-shm", LOCK] {
        let _ = std::fs::remove_file(path(place).with_file_name(name));
    }
}
