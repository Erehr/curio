//! What the built-in reader keeps of an item, joined from several devices: the place of the most recent reading, the bookmarks of all of them, and what was removed on any. The record is written by `web/src/reader/record.js`.
//! Joining two records gives the same whichever came first and however often it is done, so a device may send what it noted again when it doesn't know whether it arrived.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::core::db::Db;
use crate::core::library::changes::Changed;
use crate::core::library::edits;
use crate::core::model::{now_ms, AssetId};
use crate::core::plugins::run::json_to_raw;

type R<T> = Result<T, String>;

/// Where the record is kept, from when the reader was a plugin.
pub(crate) const STATE: &str = "curio.reader";
/// The parts that say where one is.
const PLACE: [&str; 5] = ["page", "pages", "cfi", "fraction", "chapter"];
/// Removed bookmarks that are remembered, the newest; the reader keeps no more bookmarks than this (`MARKS_MAX` in `web/src/reader/places.js`).
const REMOVED: usize = 500;
/// The offline reading that was joined last, so that one sent twice counts once.
const LAST: &str = "sent";

pub(crate) const STATUS: &str = "read_state";
pub(crate) const PROGRESS: &str = "read_progress";
pub(crate) const DATES: &str = "read_date";

/// The time of the record's place.
pub(crate) fn at(record: &Value) -> i64 {
    record["at"].as_i64().unwrap_or(0)
}

/// What a bookmark is on: a page, or a place in a book's text.
fn on(mark: &Value) -> Option<String> {
    mark["cfi"].as_str().map(String::from).or_else(|| mark["page"].as_i64().map(|p| p.to_string()))
}

/// Of two lists, the newest of each place.
fn newest(a: &Value, b: &Value) -> HashMap<String, Value> {
    let mut out: HashMap<String, Value> = HashMap::new();
    for mark in [a, b].into_iter().filter_map(Value::as_array).flatten() {
        let Some(key) = on(mark) else { continue };
        if out.get(&key).is_none_or(|had| at(had) <= at(mark)) {
            out.insert(key, mark.clone());
        }
    }
    out
}

/// Two records of one item as one; `new` is the one that came later where their times don't say.
pub(crate) fn join(old: &Value, new: &Value) -> Value {
    let (lead, other) = if at(new) >= at(old) { (new, old) } else { (old, new) };
    let mut out: Map<String, Value> = lead.as_object().cloned().unwrap_or_default();
    if let Some(sent) = new.get(LAST).or(other.get(LAST)) {
        out.insert(LAST.into(), sent.clone());
    }
    let mut removed: Vec<Value> = newest(&old["removed"], &new["removed"]).into_values().collect();
    removed.sort_by_key(|r| std::cmp::Reverse(at(r)));
    removed.truncate(REMOVED);
    let gone: HashMap<String, i64> = removed.iter().filter_map(|r| Some((on(r)?, at(r)))).collect();
    let mut marks: Vec<Value> = newest(&old["bookmarks"], &new["bookmarks"]).into_iter().filter(|(key, mark)| gone.get(key).is_none_or(|t| at(mark) > *t)).map(|(_, mark)| mark).collect();
    // the reader brings those in a book's text into its order
    marks.sort_by_key(|m| (m["page"].as_i64(), at(m)));
    for (key, list) in [("bookmarks", marks), ("removed", removed)] {
        if list.is_empty() {
            out.remove(key);
        } else {
            out.insert(key.into(), list.into());
        }
    }
    Value::Object(out)
}

/// Whether a record comes from a reader that notes times; one from before replaces what there is.
fn joins(record: &Value) -> bool {
    record.get("at").is_some()
}

pub(crate) fn record(db: &Db, id: AssetId) -> R<Value> {
    Ok(db.plugin_item_data(STATE, &[id])?.remove(&id).unwrap_or(Value::Null))
}

fn keep(db: &Db, id: AssetId, record: &Value) -> R<()> {
    // only that nothing is there
    let empty = record.as_object().is_none_or(|r| r.iter().all(|(k, v)| k == "at" && v == 0));
    db.set_plugin_item_data(STATE, id, Some(record).filter(|_| !empty))
}

/// Saves what a reader has, without losing what another device brought meanwhile.
pub(crate) fn save(db: &Db, id: AssetId, new: &Value) -> R<Changed> {
    let joined = if joins(new) { join(&record(db, id)?, new) } else { new.clone() };
    keep(db, id, &joined)?;
    Ok(Changed::default())
}

/// What was read of one item while its library couldn't be reached.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Reading {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) record: Option<Value>,
    /// Whether the record's place is one read there, and not the one the library had.
    pub(crate) placed: bool,
    /// The time of the library's record that the person had before them: this reading is the later one, whatever the clocks say.
    pub(crate) saw: i64,
    /// The status it got, empty for none, and the one it had before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) status: Option<String>,
    pub(crate) before: String,
    /// Percent; null takes it away.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub(crate) progress: Option<Value>,
    /// Days read, added and taken away.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) days: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) not_days: Vec<String>,
}

/// A null that was sent is one that was meant.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

/// An item's values of a field, as text.
pub(crate) fn values(db: &Db, id: AssetId, key: &str) -> R<Vec<String>> {
    let Some(field) = db.field_catalog().custom(key).map(|f| f.id) else { return Ok(vec![]) };
    if let Some(kept) = db.part_values(id, field)? {
        return Ok(kept);
    }
    Ok(db.field_values(id)?.into_iter().filter(|v| v.field_id == field).filter_map(|v| v.text.or_else(|| v.num.map(|n| n.to_string()))).collect())
}

/// Sets a field of an item. A file grouped into another keeps what was read of it for when it is split off, as it says nothing of its item.
fn set(db: &Db, id: AssetId, key: &str, value: &Value) -> R<()> {
    let Some(field) = db.field_catalog().custom(key).filter(|f| f.indexed).cloned() else { return Ok(()) };
    if !db.set_part_value(id, &field, (!value.is_null()).then(|| json_to_raw(value)).as_ref())? {
        edits::set_field(db, &[id], key, value)?;
    }
    Ok(())
}

/// Days as the reader writes them: none, one, or several with the latest first.
pub(crate) fn days_value(mut days: Vec<String>) -> Value {
    days.sort_by(|a, b| b.cmp(a));
    days.dedup();
    match days.len() {
        0 => Value::Null,
        1 => json!(days[0]),
        _ => json!(days),
    }
}

impl Reading {
    /// The days read once this is joined to those there are.
    pub(crate) fn days_with(&self, there: Vec<String>) -> Vec<String> {
        let kept = there.into_iter().map(|d| d.chars().take(10).collect::<String>()).filter(|d| !self.not_days.contains(d));
        kept.chain(self.days.iter().cloned()).collect()
    }
}

/// Joins what was read on another device, whose status or progress changed last `when` by a clock that says `clock` now. The most recent reading has the place and the progress; days read and bookmarks come together.
pub(crate) fn arrive(db: &Db, id: AssetId, edit: &str, mut new: Reading, when: i64, clock: i64) -> R<Changed> {
    let had = record(db, id)?;
    if had[LAST] == edit {
        return Ok(Changed::default());
    }
    let here = |there: i64| now_ms() - (clock - there).max(0);
    let seen = at(&had) <= new.saw;
    let latest = seen || here(when) >= at(&had);
    let mut record = new.record.take().unwrap_or(Value::Null);
    if new.placed {
        record["at"] = json!(here(at(&record)).max(if seen { at(&had) + 1 } else { 0 }));
    }
    let status = values(db, id, STATUS)?.into_iter().next().unwrap_or_default();
    // a status changed on both sides is that of the most recent reading
    let changes = new.status.as_ref().is_some_and(|_| latest || status == new.before);
    let now = if changes { new.status.clone().unwrap_or_default() } else { status.clone() };
    if changes && now != status {
        set(db, id, STATUS, &if now.is_empty() { Value::Null } else { json!(now) })?;
    }
    if let Some(progress) = new.progress.as_ref().filter(|_| if new.status.is_some() { changes && (latest || now != "reading") } else { latest && now == "reading" }) {
        set(db, id, PROGRESS, progress)?;
    }
    if !(new.days.is_empty() && new.not_days.is_empty()) {
        set(db, id, DATES, &days_value(new.days_with(values(db, id, DATES)?)))?;
    }
    let mut joined = join(&had, &record);
    if let Some(r) = joined.as_object_mut() {
        r.insert(LAST.into(), json!(edit));
        r.entry("at").or_insert(json!(0));
        if now != "reading" {
            r.retain(|k, _| !PLACE.contains(&k.as_str()));
        }
    }
    keep(db, id, &joined)?;
    Ok(Changed::items(&[id]))
}
