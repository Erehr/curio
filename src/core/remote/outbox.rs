//! What was changed here while a library couldn't be reached, until its computer has it: `outbox.db` in the library's folder, beside the copy and never replaced with it.
//! So far that is reading, which is joined there (`library::reading`) and needs no question. One edit stands for all that was read of an item; it is sent as often as it takes, and counts once.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::{params, Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::api::ApiError;
use crate::core::db::Db;
use crate::core::library::changes::Changed;
use crate::core::library::reading::{self, Reading};
use crate::core::model::now_ms;
use crate::core::remote::client::Link;
use crate::core::remote::kept;
use crate::core::remote::network::Place;
use crate::core::remote::service::Service;
use crate::core::system::logging;

type R<T> = Result<T, String>;

const READING: &str = "reading";
/// What was sent stays this long: the next copy may be of a snapshot from just before (`snapshot::PAUSE_MOST`), and shows it only with this.
const SETTLES_MS: i64 = 60_000;
/// Edits sent together.
const AT_ONCE: usize = 200;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS edits (
        seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, command TEXT NOT NULL, item TEXT NOT NULL, value TEXT NOT NULL,
        at INTEGER NOT NULL, sent INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS idx_edits_item ON edits(item);";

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
    edits: Vec<Edit>,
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

fn readings(c: &Connection, item: &str) -> rusqlite::Result<Vec<(i64, bool, Reading)>> {
    let mut st = c.prepare("SELECT seq, sent, value FROM edits WHERE item = ? AND command = 'reading' ORDER BY seq")?;
    let rows = st.query_map([item], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default())))?;
    rows.collect()
}

/// An item's reading as its copy has it, with what was read here since.
pub(super) fn read(place: &Place, db: &Db, id: i64) -> R<Read> {
    let mut read = Read::of(db, id)?;
    if let Some(c) = open(place, false)? {
        for (.., r) in readings(&c, &uid(db, id)?).map_err(|e| e.to_string())? {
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

/// Notes a change to what was read of an item, for when its library can be reached again.
pub(super) fn note(place: &Place, db: &Db, id: i64, change: Change) -> R<()> {
    let e = |e: rusqlite::Error| e.to_string();
    let uid = uid(db, id)?;
    let mut c = open(place, true)?.ok_or("The change couldn't be kept")?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate).map_err(e)?;
    let mut now = Read::of(db, id)?;
    let before = readings(&tx, &uid).map_err(e)?;
    before.iter().for_each(|(.., r)| now.with(r));
    let (seq, mut r) = before.into_iter().rev().find(|(_, sent, _)| !sent).map(|(seq, _, r)| (Some(seq), r)).unwrap_or_else(|| (None, Reading { before: now.status.clone(), ..Default::default() }));
    let newer = matches!(&change, Change::Fields(f) if f.contains_key(reading::STATUS) || f.contains_key(reading::PROGRESS));
    match change {
        Change::Record(new) => {
            r.placed |= new["at"].as_i64() > now.record["at"].as_i64();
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
    let (id, value) = (uuid::Uuid::new_v4().simple().to_string(), json!(r).to_string());
    // what is being sent now keeps its name there, so this is sent after it
    match seq {
        Some(seq) => tx.execute("UPDATE edits SET id = ?1, value = ?2, at = CASE WHEN ?3 THEN ?4 ELSE at END WHERE seq = ?5", params![id, value, newer, now_ms(), seq]),
        None => tx.execute("INSERT INTO edits(id, command, item, value, at) VALUES(?, ?, ?, ?, ?)", params![id, READING, uid, value, now_ms()]),
    }
    .map_err(e)?;
    tx.commit().map_err(e)
}

/// Gives the library what was changed here, in the order it was.
pub(super) fn send(place: &Place, link: &Link) -> Result<(), ApiError> {
    let e = |e: rusqlite::Error| ApiError::from(e.to_string());
    let Some(c) = open(place, false)? else { return Ok(()) };
    loop {
        let mut st = c.prepare("SELECT id, command, item, value, at FROM edits WHERE sent = 0 ORDER BY seq LIMIT ?").map_err(e)?;
        let rows = st.query_map([AT_ONCE], |r| Ok(Edit { id: r.get(0)?, command: r.get(1)?, item: r.get(2)?, value: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(), at: r.get(4)? }));
        let edits: Vec<Edit> = rows.and_then(Iterator::collect).map_err(e)?;
        if edits.is_empty() {
            return Ok(());
        }
        let got = link.wait_for(Method::POST, &format!("/l/{}/copy/edits", place.library), Some(json!(Sent { clock: now_ms(), edits })))?;
        let done: Vec<String> = serde_json::from_slice(&got).map_err(|e| e.to_string())?;
        if done.is_empty() {
            return Err(ApiError::from(format!("{} didn't take the changes made here", link.name())));
        }
        for id in done {
            c.execute("UPDATE edits SET sent = ? WHERE id = ?", params![now_ms(), id]).map_err(e)?;
        }
    }
}

/// Forgets what the copy has by now.
pub(super) fn settle(place: &Place) -> R<()> {
    let Some(c) = open(place, false)? else { return Ok(()) };
    c.execute("DELETE FROM edits WHERE sent <> 0 AND sent < ?", [now_ms() - SETTLES_MS]).map(|_| ()).map_err(|e| e.to_string())
}

/// Makes what was changed here in the library the copy becomes (`adopt`).
pub(super) fn apply(place: &Place, db: &Db) -> R<()> {
    let e = |e: rusqlite::Error| e.to_string();
    let Some(c) = open(place, false)? else { return Ok(()) };
    let mut st = c.prepare("SELECT id, item, value, at FROM edits WHERE command = 'reading' ORDER BY seq").map_err(e)?;
    let rows: Vec<(String, String, String, i64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).and_then(Iterator::collect).map_err(e)?;
    for (edit, item, value, at) in rows {
        if let Some(id) = db.asset_by_uid(&item) {
            reading::arrive(db, id, &edit, serde_json::from_str(&value).map_err(|e| e.to_string())?, at, now_ms())?;
        }
    }
    Ok(())
}

/// Takes what was changed on another device, and answers which edits that is done with. One of an item that is gone is over as well, as is one that can't be made.
pub(super) async fn receive(State(s): State<Service>, Json(sent): Json<Sent>) -> Response {
    if sent.edits.len() > AT_ONCE {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let clock = sent.clock;
    let got = s.work(&s.copies, move |host| {
        let mut done = vec![];
        for edit in sent.edits.into_iter().filter(|e| e.command == READING) {
            let (id, refused) = (edit.id.clone(), Arc::new(AtomicBool::new(false)));
            let told = refused.clone();
            let made = host.session().write_answered(move |db| {
                let Some(item) = db.asset_by_uid(&edit.item) else { return Ok(Changed::default()) };
                let new = serde_json::from_value(edit.value).map_err(|e| e.to_string());
                new.and_then(|new| reading::arrive(db, item, &edit.id, new, edit.at, clock)).inspect_err(|_| told.store(true, Ordering::Relaxed))
            });
            match made {
                Err(e) if refused.load(Ordering::Relaxed) => logging::error(&format!("reading from another device wasn't taken over: {e}")),
                // the library is closing or busy: it is sent again
                Err(_) => break,
                Ok(()) => {}
            }
            done.push(id);
        }
        done
    });
    got.await.map_or_else(|| StatusCode::INTERNAL_SERVER_ERROR.into_response(), |done| Json(done).into_response())
}

/// Removes the outbox of a library that is no longer in the list, or whose copy has it all.
pub(crate) fn remove(place: &Place) {
    for name in ["outbox.db", "outbox.db-wal", "outbox.db-shm"] {
        let _ = std::fs::remove_file(path(place).with_file_name(name));
    }
}
