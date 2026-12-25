//! Adds an API call named (`core::api::requests`): their answers, and the files one that was cut short had brought in.

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use rusqlite::params;
use serde_json::{json, Value};

use crate::core::db::{e, Db, DbResult};
use crate::core::model::{now_ms, AssetId};

/// How long the files of an add without an answer are remembered at all.
const LEFT: Duration = Duration::from_secs(24 * 60 * 60);

/// A named add under way on this connection.
pub(super) struct Adding {
    key: String,
    /// What it brought in before it was cut short, by path or name. A file given twice has two.
    had: HashMap<String, VecDeque<AssetId>>,
    /// The number of the next file.
    next: Cell<usize>,
}

impl Db {
    /// What an API add answered less than `keep` ago.
    pub fn request_answer(&self, key: &str, keep: Duration) -> Option<Value> {
        let mut kept: Value = serde_json::from_str(&self.meta_get(&format!("request:{key}"))?).ok()?;
        let age = now_ms().abs_diff(kept["at"].as_i64()?);
        (u128::from(age) < keep.as_millis()).then(|| kept["answer"].take())
    }

    /// Keeps such an answer, which its files stand in for until then, and lets go of all that is too old to matter.
    pub fn keep_request(&self, key: &str, answer: &Value, keep: Duration) -> DbResult<()> {
        let now = now_ms();
        let old = "DELETE FROM meta WHERE key >= 'request:' AND key < 'request;' AND abs(?1 - json_extract(value, '$.at')) >= CASE WHEN json_type(value, '$.answer') IS NULL THEN ?2 ELSE ?3 END";
        self.conn.execute(old, params![now, LEFT.as_millis() as i64, keep.as_millis() as i64]).map_err(e)?;
        self.meta_set(&format!("request:{key}"), &json!({"at": now, "answer": answer}).to_string())?;
        self.conn.execute("DELETE FROM meta WHERE key >= ?1 || ':' AND key < ?1 || ';'", [format!("request:{key}")]).map_err(e)?;
        Ok(())
    }

    /// The files the add `key` had brought in, last less than `keep` ago, with their items' uids and in the order they came.
    pub fn added_so_far(&self, key: &str, keep: Duration) -> DbResult<Vec<(String, String)>> {
        let mut st = self.conn.prepare("SELECT value FROM meta WHERE key >= ?1 || ':' AND key < ?1 || ';' ORDER BY key").map_err(e)?;
        let rows: Vec<Value> = st.query_map([format!("request:{key}")], |r| r.get::<_, String>(0)).map_err(e)?.filter_map(|r| serde_json::from_str(&r.ok()?).ok()).collect();
        let late = rows.iter().filter_map(|r| r["at"].as_i64()).max().is_none_or(|at| u128::from(now_ms().abs_diff(at)) >= keep.as_millis());
        Ok(if late { vec![] } else { rows.iter().filter_map(|r| Some((r["file"].as_str()?.to_string(), r["id"].as_str()?.to_string()))).collect() })
    }

    /// From here to `end_adding` each file brought in is noted as the add's, in the transaction that makes its item, and one noted before isn't brought in again.
    pub fn begin_adding(&self, key: &str, keep: Duration) -> DbResult<()> {
        let mut had: HashMap<String, VecDeque<AssetId>> = HashMap::new();
        let before = self.added_so_far(key, keep)?;
        for (file, uid) in &before {
            if let Some(id) = self.asset_by_uid(uid) {
                had.entry(file.clone()).or_default().push_back(id);
            }
        }
        *self.adding.borrow_mut() = Some(Adding { key: key.to_string(), had, next: Cell::new(before.len()) });
        Ok(())
    }

    pub(crate) fn end_adding(&self) {
        *self.adding.borrow_mut() = None;
    }

    /// Whether the add under way had brought in this file.
    pub(crate) fn had_added(&self, file: &str) -> bool {
        self.adding.borrow().as_ref().is_some_and(|a| a.had.get(file).is_some_and(|ids| !ids.is_empty()))
    }

    /// The item it made of this file then.
    pub(crate) fn take_added(&self, file: &str) -> Option<AssetId> {
        self.adding.borrow_mut().as_mut()?.had.get_mut(file)?.pop_front()
    }

    /// The items it made of files nobody asked about since: one that was moved is no longer where it was.
    pub(crate) fn rest_added(&self) -> DbResult<Vec<AssetId>> {
        let ids: Vec<AssetId> = self.adding.borrow_mut().as_mut().map(|a| std::mem::take(&mut a.had)).unwrap_or_default().into_values().flatten().collect();
        self.items_of(&ids)
    }

    pub(crate) fn note_added(&self, file: &str, id: AssetId) -> DbResult<()> {
        let key = self.adding.borrow().as_ref().map(|a| format!("request:{}:{:08}", a.key, a.next.replace(a.next.get() + 1)));
        let Some(key) = key else { return Ok(()) };
        let uid: String = self.conn.query_row("SELECT uid_text(uid) FROM assets WHERE id = ?", [id], |r| r.get(0)).map_err(e)?;
        self.meta_set(&key, &json!({"at": now_ms(), "file": file, "id": uid}).to_string())
    }
}
