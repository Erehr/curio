//! Files grouped into one item: grouping takes what a file had as an item into its new item, splitting gives it back.

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::core::db::{Db, DbResult};
use crate::core::library::paths::LibraryPaths;
use crate::core::model::{AssetId, Availability, FieldDef, FieldType, RawValue};
use crate::core::plugins::run::json_to_raw;
use crate::core::system::filesystem;

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

/// All or nothing, inside a transaction or not.
fn atomic<T>(db: &Db, f: impl FnOnce(&Db) -> DbResult<T>) -> DbResult<T> {
    db.conn.execute_batch("SAVEPOINT compound").map_err(e)?;
    let res = f(db).and_then(|v| db.conn.execute_batch("RELEASE compound").map(|_| v).map_err(e));
    if res.is_err() {
        let _ = db.conn.execute_batch("ROLLBACK TO compound; RELEASE compound");
    }
    res
}

/// One file grouped into an item.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    pub id: AssetId,
    pub uid: String,
    pub role: String,
    pub rule: String,
    pub name: String,
    pub ext: String,
    pub size: i64,
    pub status: Availability,
    pub suffix: Option<String>,
    pub rel_path: String,
    /// its item's thumbnail is drawn from it
    pub cover: bool,
}

/// What a file had as an item of its own, put back when it is split off.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    tags: Vec<String>,
    folders: Vec<(i64, f64)>,
    trashed: Vec<(i64, f64, i64)>,
    rating: i64,
    annotation: String,
    url: String,
    /// field, idx, text, number, set by hand
    values: Vec<(i64, i64, Option<String>, Option<f64>, bool)>,
    /// The stable ids behind the numbers above: SQLite gives the number of a deleted row to a later one.
    folder_uids: Option<BTreeMap<i64, String>>,
    field_uids: Option<BTreeMap<i64, String>>,
}

impl Saved {
    /// Name the numbers by their stable ids as the library is now.
    fn name_refs(&mut self, db: &Db) -> DbResult<()> {
        let folders: HashSet<i64> = self.folders.iter().map(|f| f.0).chain(self.trashed.iter().map(|t| t.0)).collect();
        let fields: HashSet<i64> = self.values.iter().map(|v| v.0).collect();
        self.folder_uids = Some(uids_in(db, "folders", folders)?);
        self.field_uids = Some(uids_in(db, "fields", fields)?);
        Ok(())
    }
}

/// What a grouped file gets back when split off, by names any library can look up.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PartState {
    pub tags: Vec<String>,
    pub folders: Vec<Vec<String>>,
    pub rating: i64,
    pub annotation: String,
    pub url: String,
    pub favorite: bool,
    pub explicit: bool,
    pub solo: bool,
    pub values: BTreeMap<String, PartValue>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PartValue {
    pub values: Vec<serde_json::Value>,
    pub by_hand: bool,
}

impl PartValue {
    pub fn raw(&self) -> RawValue {
        match self.values.as_slice() {
            [one] => json_to_raw(one),
            list => RawValue::List(list.iter().map(json_to_raw).collect()),
        }
    }
}

fn uids_in(db: &Db, table: &str, ids: HashSet<i64>) -> DbResult<BTreeMap<i64, String>> {
    let mut st = db.conn.prepare_cached(&format!("SELECT uid_text(uid) FROM {table} WHERE id = ?")).map_err(e)?;
    let mut out = BTreeMap::new();
    for id in ids {
        if let Some(uid) = st.query_row([id], |r| r.get(0)).optional().map_err(e)? {
            out.insert(id, uid);
        }
    }
    Ok(out)
}

/// Where each saved number points now; one whose row is gone is left out.
fn refs_now(db: &Db, table: &str, uids: &Option<BTreeMap<i64, String>>, ids: impl Iterator<Item = i64>) -> DbResult<HashMap<i64, i64>> {
    let Some(uids) = uids else {
        return Ok(uids_in(db, table, ids.collect())?.into_keys().map(|id| (id, id)).collect());
    };
    let mut st = db.conn.prepare_cached(&format!("SELECT id FROM {table} WHERE uid = uid_bytes(?)")).map_err(e)?;
    let mut out = HashMap::new();
    for (old, uid) in uids {
        if let Some(id) = st.query_row([uid], |r| r.get(0)).optional().map_err(e)? {
            out.insert(*old, id);
        }
    }
    Ok(out)
}

/// Whether a kept value could be this field's, which may be another one that took its number, or have changed its type since: a numeric field reads only the number, any other only the text.
fn fits(field: &FieldDef, text: &Option<String>, num: &Option<f64>) -> bool {
    if field.ftype.is_numeric() { num.is_some() } else { text.is_some() }
}

/// Why two files can't be grouped, or `None` when they can.
fn refusal(db: &Db, item: AssetId, member: AssetId, rule: &str) -> DbResult<Option<String>> {
    if item == member {
        return Ok(Some("a file can't be grouped into itself".into()));
    }
    let row = |id: AssetId| -> DbResult<Option<(i64, Option<i64>, bool, bool, i64, bool, bool)>> {
        db.conn
            .query_row(
                "SELECT a.root_id, a.part_of, a.solo, a.deleted = 1 OR EXISTS (SELECT 1 FROM trashed_entries t WHERE t.asset_id = a.id), a.status, EXISTS (SELECT 1 FROM assets m WHERE m.part_of = a.id), EXISTS (SELECT 1 FROM assets m WHERE m.part_of = a.id AND m.part_rule IS NOT 'user') FROM assets a WHERE a.id = ?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )
            .optional()
            .map_err(e)
    };
    let (Some(i), Some(m)) = (row(item)?, row(member)?) else { return Ok(Some("no such item".into())) };
    Ok(if (i.2 || m.2) && rule != "user" {
        Some("it was split off by hand".into())
    } else if m.6 || (m.5 && rule != "user") {
        Some("it has files of its own grouped into it".into())
    } else if m.1.is_some() {
        Some("it already belongs to an item".into())
    } else if i.1.is_some() {
        Some("the item is itself grouped into another".into())
    } else if i.0 != m.0 {
        Some("they are in different locations".into())
    } else if i.3 || m.3 {
        Some("one of them is in the trash".into())
    } else if i.4 != 0 || m.4 != 0 {
        Some("one of them is missing or offline".into())
    } else {
        None
    })
}

impl Db {
    /// Group `member` into `item`, in one transaction: the member's tags, folders, rating, notes, address and the values no reader fills go to the item where it has none, and are kept on the member for a split. Files grouped into the member by hand come along.
    pub fn group(&self, item: AssetId, member: AssetId, role: &str, rule: &str, suffix: Option<&str>, cover: bool) -> DbResult<()> {
        if let Some(why) = refusal(self, item, member, rule)? {
            return Err(format!("Can't group these files: {why}"));
        }
        atomic(self, |db| {
            let read: HashSet<String> = db.known_readers().into_iter().flat_map(|r| r.keys).collect();
            let saved = db.saved_of(member, &read)?;
            // the item takes what it lacks
            db.add_tags(&[item], &saved.tags)?;
            for (f, pos) in &saved.folders {
                db.conn.execute("INSERT OR IGNORE INTO asset_folders(folder_id, asset_id, position) VALUES(?, ?, ?)", params![f, item, pos]).map_err(e)?;
            }
            db.conn
                .execute(
                    "UPDATE assets SET rating = CASE WHEN rating = 0 THEN ?2 ELSE rating END, annotation = CASE WHEN annotation = '' THEN ?3 ELSE annotation END, source_url = CASE WHEN source_url = '' THEN ?4 ELSE source_url END WHERE id = ?1",
                    params![item, saved.rating, saved.annotation, saved.url],
                )
                .map_err(e)?;
            let held = db.fields_with_values(item);
            for (f, idx, text, num, by_hand) in saved.values.iter().filter(|v| !held.contains(&v.0)) {
                db.conn.execute("INSERT OR IGNORE INTO field_values(asset_id, field_id, idx, text_value, num_value) VALUES(?, ?, ?, ?, ?)", params![item, f, idx, text, num]).map_err(e)?;
                if *by_hand {
                    db.conn.execute("INSERT OR IGNORE INTO field_overrides(asset_id, field_id) VALUES(?, ?)", params![item, f]).map_err(e)?;
                }
            }
            for m in db.members_of(member)? {
                db.pass_on(m.id, item)?;
            }
            db.make_member(member, item, role, rule, suffix, &saved, cover)?;
            let thumb = if cover { ", thumb_state = CASE WHEN thumb_state = 0 THEN 0 ELSE 3 END, thumb_ver = thumb_ver + 1" } else { "" };
            db.conn.execute(&format!("UPDATE assets SET meta_state = 0{thumb} WHERE id = ?"), [item]).map_err(e)?;
            db.refresh_fts(&[item])?;
            db.mark_store_dirty(&db.with_members(&[item])?)
        })
    }

    /// A grouped file goes to another item with what it gets back when split off.
    fn pass_on(&self, member: AssetId, item: AssetId) -> DbResult<()> {
        self.conn.execute("UPDATE assets SET part_of = ?2, part_suffix = ?3 WHERE id = ?1", params![member, item, self.suffix_after(item, member)?]).map_err(e)?;
        Ok(())
    }

    /// Turn an item into a file of another, with what it had kept on it.
    #[allow(clippy::too_many_arguments)]
    fn make_member(&self, member: AssetId, item: AssetId, role: &str, rule: &str, suffix: Option<&str>, saved: &Saved, cover: bool) -> DbResult<()> {
        let json = serde_json::to_string(saved).map_err(e)?;
        self.conn
            .execute_batch(&format!(
                "DELETE FROM asset_tags WHERE asset_id = {member};
                 DELETE FROM asset_folders WHERE asset_id = {member};
                 DELETE FROM trashed_entries WHERE asset_id = {member};
                 DELETE FROM trashed_folders WHERE asset_id = {member};
                 DELETE FROM field_overrides WHERE asset_id = {member};
                 DELETE FROM field_values WHERE asset_id = {member};
                 DELETE FROM meta_queue WHERE asset_id = {member};
                 DELETE FROM meta_errors WHERE asset_id = {member};
                 DELETE FROM asset_fts WHERE rowid = {member};"
            ))
            .map_err(e)?;
        self.conn
            .execute(
                "UPDATE assets SET part_of = ?2, part_role = ?3, part_rule = ?4, part_suffix = ?5, part_saved = ?6, part_cover = ?7, meta_state = 1, rating = 0, annotation = '', source_url = '', deleted = (SELECT deleted FROM assets WHERE id = ?2) WHERE id = ?1",
                params![member, item, role, rule, suffix, json, cover],
            )
            .map_err(e)?;
        Ok(())
    }

    /// The end of a file's name that follows its item's name, or none when it isn't named after it. The files of a 3D model refer to each other by name, so theirs never follow.
    pub fn suffix_after(&self, item: AssetId, member: AssetId) -> DbResult<Option<String>> {
        let (name, ext): (String, String) = self.conn.query_row("SELECT name, ext FROM assets WHERE id = ?", [item], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
        if crate::core::formats::model3d::FAMILY.exts.contains(&ext.to_lowercase().as_str()) {
            return Ok(None);
        }
        let stem = crate::core::grouping::companions::stem(&name).to_lowercase();
        let named: String = self.conn.query_row("SELECT name FROM assets WHERE id = ?", [member], |r| r.get(0)).optional().map_err(e)?.ok_or("no such item")?;
        Ok((named.len() > stem.len() && named.is_char_boundary(stem.len()) && named[..stem.len()].to_lowercase() == stem).then(|| named[stem.len()..].to_string()))
    }

    /// Make a file grouped by hand the item of its group: it takes the tags, folders, rating, notes, address (unless one of the two is a link, whose address is its content), values set by hand and place in the lists of the item so far, which becomes one of its files. Every file keeps its own id. Returns the item so far.
    pub fn set_main(&self, member: AssetId) -> DbResult<AssetId> {
        let (item, role, rule, status): (Option<AssetId>, Option<String>, Option<String>, i64) = self.conn.query_row("SELECT part_of, part_role, part_rule, status FROM assets WHERE id = ?", [member], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(e)?;
        let item = item.ok_or("That file isn't grouped into an item")?;
        let (deleted, item_status): (bool, i64) = self.conn.query_row("SELECT deleted, status FROM assets WHERE id = ?", [item], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
        let members = self.members_of(item)?;
        let why = if rule.as_deref() != Some("user") {
            Some("a rule grouped it")
        } else if members.iter().any(|m| m.cover) {
            Some("another file is the item's picture")
        } else if deleted {
            Some("the item is in the trash")
        } else if status != 0 || item_status != 0 {
            Some("one of them is missing or offline")
        } else {
            None
        };
        if let Some(why) = why {
            return Err(format!("Can't make this the main file: {why}"));
        }
        atomic(self, |db| {
            let read: HashSet<String> = db.known_readers().into_iter().flat_map(|r| r.keys).collect();
            let saved = db.saved_of(item, &read)?;
            let own: Option<String> = db.conn.query_row("SELECT json_extract(m.part_saved, '$.url') FROM assets m JOIN assets i ON i.id = ?2 WHERE m.id = ?1 AND 'link' IN (m.kind, i.kind)", params![member, item], |r| r.get(0)).optional().map_err(e)?.flatten();
            db.conn
                .execute(
                    "UPDATE assets SET part_of = NULL, part_role = NULL, part_rule = NULL, part_suffix = NULL, part_saved = NULL, part_cover = 0, meta_state = 0, (rating, annotation, source_url, favorite, explicit, added_at) = (SELECT rating, annotation, source_url, favorite, explicit, added_at FROM assets WHERE id = ?2) WHERE id = ?1",
                    params![member, item],
                )
                .map_err(e)?;
            if let Some(url) = own.filter(|u| !u.is_empty()) {
                db.conn.execute("UPDATE assets SET source_url = ? WHERE id = ?", params![url, member]).map_err(e)?;
            }
            for sql in [
                "INSERT OR IGNORE INTO asset_tags(tag_id, asset_id) SELECT tag_id, ?1 FROM asset_tags WHERE asset_id = ?2",
                "INSERT OR IGNORE INTO asset_folders(folder_id, asset_id, position) SELECT folder_id, ?1, position FROM asset_folders WHERE asset_id = ?2",
                "INSERT OR IGNORE INTO trashed_entries(asset_id, folder_id, position, trashed_at) SELECT ?1, folder_id, position, trashed_at FROM trashed_entries WHERE asset_id = ?2",
                "INSERT OR IGNORE INTO trashed_folders(asset_id, path) SELECT ?1, path FROM trashed_folders WHERE asset_id = ?2",
            ] {
                db.conn.execute(sql, params![member, item]).map_err(e)?;
            }
            for (f, idx, text, num, by_hand) in &saved.values {
                db.conn.execute("INSERT OR IGNORE INTO field_values(asset_id, field_id, idx, text_value, num_value) VALUES(?, ?, ?, ?, ?)", params![member, f, idx, text, num]).map_err(e)?;
                if *by_hand {
                    db.conn.execute("INSERT OR IGNORE INTO field_overrides(asset_id, field_id) VALUES(?, ?)", params![member, f]).map_err(e)?;
                }
            }
            for m in members.iter().filter(|m| m.id != member) {
                db.pass_on(m.id, member)?;
            }
            db.make_member(item, member, role.as_deref().unwrap_or("part"), "user", db.suffix_after(member, item)?.as_deref(), &saved, false)?;
            db.refresh_fts(&[member])?;
            db.mark_store_dirty(&db.with_members(&[member])?)?;
            Ok(item)
        })
    }

    fn saved_of(&self, id: AssetId, read: &HashSet<String>) -> DbResult<Saved> {
        let list = |sql: &str| -> DbResult<Vec<String>> {
            let mut st = self.conn.prepare_cached(sql).map_err(e)?;
            let rows = st.query_map([id], |r| r.get(0)).map_err(e)?;
            rows.collect::<Result<_, _>>().map_err(e)
        };
        let tags = list("SELECT t.name FROM asset_tags x JOIN tags t ON t.id = x.tag_id WHERE x.asset_id = ? ORDER BY t.name")?;
        let folders = {
            let mut st = self.conn.prepare_cached("SELECT folder_id, position FROM asset_folders WHERE asset_id = ? ORDER BY folder_id").map_err(e)?;
            let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
            rows.collect::<Result<_, _>>().map_err(e)?
        };
        let trashed = {
            let mut st = self.conn.prepare_cached("SELECT folder_id, position, trashed_at FROM trashed_entries WHERE asset_id = ? ORDER BY folder_id").map_err(e)?;
            let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(e)?;
            rows.collect::<Result<_, _>>().map_err(e)?
        };
        let (rating, annotation, url) = self
            .conn
            .query_row("SELECT rating, annotation, source_url FROM assets WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(e)?;
        let by_hand = self.overridden_ids(id);
        let values = {
            let mut st = self.conn.prepare_cached("SELECT v.field_id, v.idx, v.text_value, v.num_value, f.key FROM field_values v JOIN fields f ON f.id = v.field_id WHERE v.asset_id = ? ORDER BY v.field_id, v.idx").map_err(e)?;
            let rows = st.query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<f64>>(3)?, r.get::<_, String>(4)?))).map_err(e)?;
            rows.filter_map(|r| r.ok()).filter(|v| !read.contains(&v.4) || by_hand.contains(&v.0)).map(|v| (v.0, v.1, v.2, v.3, by_hand.contains(&v.0))).collect()
        };
        let mut saved = Saved { tags, folders, trashed, rating, annotation, url, values, folder_uids: None, field_uids: None };
        saved.name_refs(self)?;
        Ok(saved)
    }

    /// Called before folders or fields are deleted: what files grouped by earlier versions had is kept by number alone, which the next folder or field made could take over.
    pub fn name_saved_refs(&self) -> DbResult<()> {
        let rows: Vec<(AssetId, String)> = {
            let mut st = self.conn.prepare_cached("SELECT id, part_saved FROM assets WHERE part_of IS NOT NULL AND part_saved IS NOT NULL AND instr(part_saved, '\"field_uids\"') = 0").map_err(e)?;
            let q = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
            q.collect::<Result<_, _>>().map_err(e)?
        };
        for (id, json) in rows {
            let Ok(mut saved) = serde_json::from_str::<Saved>(&json) else { continue };
            saved.name_refs(self)?;
            self.save_part(id, &saved)?;
        }
        Ok(())
    }

    fn save_part(&self, member: AssetId, saved: &Saved) -> DbResult<()> {
        let json = serde_json::to_string(saved).map_err(e)?;
        self.conn.execute("UPDATE assets SET part_saved = ? WHERE id = ?", params![json, member]).map_err(e)?;
        Ok(())
    }

    /// Everything a person gave an item and the files grouped into it, with those files as they are on disk: another answer later means it changed. Where the files lie in the store doesn't count.
    pub fn stamp(&self, item: AssetId, paths: &LibraryPaths) -> DbResult<String> {
        let read: HashSet<String> = self.known_readers().into_iter().flat_map(|r| r.keys).collect();
        let mut hash = blake3::Hasher::new();
        for id in self.with_members(&[item])? {
            let row: (String, String, Option<i64>, bool, bool, bool, i64, i64, bool) = self
                .conn
                .query_row("SELECT uid_text(uid), name, part_of, deleted, favorite, explicit, status, rotation, part_cover FROM assets WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?)))
                .map_err(e)?;
            let part: (Option<String>, Option<String>, Option<String>, Option<String>) = self.conn.query_row("SELECT part_role, part_rule, part_suffix, part_saved FROM assets WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(e)?;
            let kept: Vec<(String, String)> = {
                let mut st = self.conn.prepare_cached("SELECT plugin_id, value FROM plugin_item_data WHERE asset_id = ? ORDER BY plugin_id").map_err(e)?;
                let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
                rows.collect::<Result<_, _>>().map_err(e)?
            };
            let file = self.abs_path(id).and_then(|p| filesystem::stat(&p).ok()).map(|s| (s.size, s.mtime, s.file_key));
            let picture = self.chosen_picture(paths, id)?.and_then(|p| filesystem::stat(&p).ok()).map(|s| (s.size, s.mtime));
            hash.update(serde_json::to_string(&(row, part, self.saved_of(id, &read)?, kept, file, picture)).map_err(e)?.as_bytes());
        }
        Ok(hash.finalize().to_hex().to_string())
    }

    /// When the files of an item and of those grouped into it last changed (`filesystem::change_time`). A program can save another file of the same size and date, which the stamp doesn't show.
    pub fn change_times(&self, item: AssetId) -> DbResult<Vec<i64>> {
        Ok(self.with_members(&[item])?.into_iter().map(|id| self.abs_path(id).map_or(0, |p| filesystem::changed_at(&p))).collect())
    }

    /// Split off the files grouped into items about to be deleted (`items` selects their ids) that aren't deleted with them, so each is a whole item again.
    pub(crate) fn release_from(&self, items: &str, params: &[&dyn rusqlite::ToSql]) -> DbResult<()> {
        let members: Vec<AssetId> = {
            let mut st = self.conn.prepare(&format!("SELECT id FROM assets WHERE part_of IN ({items}) AND id NOT IN ({items})")).map_err(e)?;
            let rows = st.query_map(params, |r| r.get(0)).map_err(e)?;
            rows.filter_map(|r| r.ok()).collect()
        };
        members.into_iter().try_for_each(|m| self.release(m, false, true))
    }

    /// Give a member back what it had as an item, and with `stays` the folders its item is in now, so its files stay where they are. `solo`: split off by hand, so rules never group it again.
    pub(crate) fn release(&self, member: AssetId, solo: bool, stays: bool) -> DbResult<()> {
        let (item, json): (Option<AssetId>, Option<String>) = self.conn.query_row("SELECT part_of, part_saved FROM assets WHERE id = ?", [member], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
        let saved: Saved = json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        let folders = refs_now(self, "folders", &saved.folder_uids, saved.folders.iter().map(|f| f.0).chain(saved.trashed.iter().map(|t| t.0)))?;
        let fields = refs_now(self, "fields", &saved.field_uids, saved.values.iter().map(|v| v.0))?;
        let defs: HashMap<i64, FieldDef> = if fields.is_empty() { HashMap::new() } else { self.fields()?.into_iter().map(|f| (f.id, f)).collect() };
        self.add_tags(&[member], &saved.tags)?;
        for (f, pos) in saved.folders.iter().filter_map(|(f, pos)| Some((folders.get(f)?, pos))) {
            self.conn.execute("INSERT OR IGNORE INTO asset_folders(folder_id, asset_id, position) VALUES(?, ?, ?)", params![f, member, pos]).map_err(e)?;
        }
        if let Some(item) = item.filter(|_| stays) {
            self.conn.execute("INSERT OR IGNORE INTO asset_folders(folder_id, asset_id, position) SELECT folder_id, ?2, position FROM asset_folders WHERE asset_id = ?1", params![item, member]).map_err(e)?;
            self.conn.execute("INSERT OR IGNORE INTO trashed_entries(asset_id, folder_id, position, trashed_at) SELECT ?2, folder_id, position, trashed_at FROM trashed_entries WHERE asset_id = ?1", params![item, member]).map_err(e)?;
        }
        for (f, pos, at) in saved.trashed.iter().filter_map(|(f, pos, at)| Some((folders.get(f)?, pos, at))) {
            self.conn.execute("INSERT OR IGNORE INTO trashed_entries(asset_id, folder_id, position, trashed_at) VALUES(?, ?, ?, ?)", params![member, f, pos, at]).map_err(e)?;
        }
        for (f, idx, text, num, by_hand) in &saved.values {
            let Some(f) = fields.get(f).filter(|f| defs.get(f).is_some_and(|d| fits(d, text, num))) else { continue };
            self.conn.execute("INSERT INTO field_values(asset_id, field_id, idx, text_value, num_value) VALUES(?, ?, ?, ?, ?) ON CONFLICT(asset_id, field_id, idx) DO UPDATE SET text_value = excluded.text_value, num_value = excluded.num_value", params![member, f, idx, text, num]).map_err(e)?;
            if *by_hand {
                self.conn.execute("INSERT OR IGNORE INTO field_overrides(asset_id, field_id) VALUES(?, ?)", params![member, f]).map_err(e)?;
            }
        }
        // the item was drawn from this file
        if let Some(item) = item {
            self.conn.execute("UPDATE assets SET thumb_state = CASE WHEN thumb_state = 0 THEN 0 ELSE 3 END, thumb_ver = thumb_ver + 1 WHERE id = ?1 AND EXISTS (SELECT 1 FROM assets WHERE id = ?2 AND part_cover = 1)", params![item, member]).map_err(e)?;
        }
        self.conn
            .execute(
                "UPDATE assets SET part_of = NULL, part_role = NULL, part_rule = NULL, part_suffix = NULL, part_saved = NULL, part_cover = 0, solo = MAX(solo, ?5), meta_state = 0, rating = ?2, annotation = ?3, source_url = ?4 WHERE id = ?1",
                params![member, saved.rating, saved.annotation, saved.url, solo],
            )
            .map_err(e)?;
        self.refresh_fts(&[member])?;
        self.mark_store_dirty(&[member])
    }

    /// What a file grouped into an item gives back when split off, for a library with numbers of its own. `paths` names the folders that travel with it; the others stay behind.
    pub fn part_state(&self, member: AssetId, paths: &HashMap<i64, Vec<String>>) -> DbResult<PartState> {
        let (json, favorite, explicit, solo): (Option<String>, bool, bool, bool) = self.conn.query_row("SELECT part_saved, favorite, explicit, solo FROM assets WHERE id = ?", [member], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(e)?;
        let saved: Saved = json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        let folders = refs_now(self, "folders", &saved.folder_uids, saved.folders.iter().map(|f| f.0))?;
        let fields = refs_now(self, "fields", &saved.field_uids, saved.values.iter().map(|v| v.0))?;
        let defs: HashMap<i64, FieldDef> = if fields.is_empty() { HashMap::new() } else { self.fields()?.into_iter().map(|f| (f.id, f)).collect() };
        let mut values: BTreeMap<String, PartValue> = BTreeMap::new();
        for (f, _, text, num, by_hand) in &saved.values {
            let Some(def) = fields.get(f).and_then(|f| defs.get(f)) else { continue };
            let v = values.entry(def.key.clone()).or_default();
            v.by_hand |= *by_hand;
            v.values.push(match (text, num) {
                (Some(t), _) => serde_json::json!(t),
                (None, Some(n)) if def.ftype == FieldType::Boolean => serde_json::json!(*n != 0.0),
                (None, n) => serde_json::json!(n),
            });
        }
        Ok(PartState { tags: saved.tags, folders: saved.folders.iter().filter_map(|(f, _)| paths.get(folders.get(f)?).cloned()).collect(), rating: saved.rating, annotation: saved.annotation, url: saved.url, favorite, explicit, solo, values })
    }

    fn saved_for(&self, member: AssetId) -> DbResult<Option<Saved>> {
        let json: Option<Option<String>> = self.conn.query_row("SELECT part_saved FROM assets WHERE id = ? AND part_of IS NOT NULL", [member], |r| r.get(0)).optional().map_err(e)?;
        Ok(json.map(|j| j.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()))
    }

    /// The values a grouped file gets back of a field when split off, as text; none for an item of its own.
    pub(crate) fn part_values(&self, member: AssetId, field: i64) -> DbResult<Option<Vec<String>>> {
        Ok(self.saved_for(member)?.map(|s| s.values.into_iter().filter(|v| v.0 == field).filter_map(|v| v.2.or_else(|| v.3.map(|n| n.to_string()))).collect()))
    }

    /// Sets them, or takes them away; answers whether it is a grouped file.
    pub(crate) fn set_part_value(&self, member: AssetId, f: &FieldDef, value: Option<&RawValue>) -> DbResult<bool> {
        let Some(mut saved) = self.saved_for(member)? else { return Ok(false) };
        let list = value.map(|v| crate::core::db::fields::typed_values(f, v)).transpose()?.unwrap_or_default();
        saved.values.retain(|v| v.0 != f.id);
        saved.values.extend(list.into_iter().enumerate().map(|(i, (text, num))| (f.id, i as i64, text, num, true)));
        saved.name_refs(self)?;
        self.save_part(member, &saved)?;
        Ok(true)
    }

    /// Add what came with a grouped file to what it gets back when split off. What it already has here stays.
    pub fn give_part(&self, member: AssetId, state: &PartState, folders: &[i64]) -> DbResult<()> {
        let json: Option<String> = self.conn.query_row("SELECT part_saved FROM assets WHERE id = ?", [member], |r| r.get(0)).map_err(e)?;
        let mut saved: Saved = json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        for t in &state.tags {
            if !saved.tags.iter().any(|have| have.to_lowercase() == t.to_lowercase()) {
                saved.tags.push(t.clone());
            }
        }
        for f in folders {
            if !saved.folders.iter().any(|have| have.0 == *f) {
                saved.folders.push((*f, 0.0));
            }
        }
        if saved.rating == 0 {
            saved.rating = state.rating;
        }
        if saved.annotation.is_empty() {
            saved.annotation = state.annotation.clone();
        }
        if saved.url.is_empty() {
            saved.url = state.url.clone();
        }
        let cat = self.field_catalog();
        for (key, v) in &state.values {
            let Some(f) = cat.custom(key).filter(|f| f.indexed && !saved.values.iter().any(|have| have.0 == f.id)) else { continue };
            let Ok(list) = crate::core::db::fields::typed_values(f, &v.raw()) else { continue };
            saved.values.extend(list.into_iter().enumerate().map(|(i, (text, num))| (f.id, i as i64, text, num, v.by_hand)));
        }
        saved.name_refs(self)?;
        self.save_part(member, &saved)?;
        self.conn.execute("UPDATE assets SET favorite = MAX(favorite, ?2), explicit = MAX(explicit, ?3), solo = MAX(solo, ?4) WHERE id = ?1", params![member, state.favorite, state.explicit, state.solo]).map_err(e)?;
        Ok(())
    }

    /// Split an item into its files, each an item again. Rules never group them again. Returns the files split off.
    pub fn split(&self, item: AssetId) -> DbResult<Vec<AssetId>> {
        atomic(self, |db| {
            let members: Vec<AssetId> = db.members_of(item)?.into_iter().map(|p| p.id).collect();
            for m in &members {
                db.release(*m, true, true)?;
            }
            db.conn.execute("UPDATE assets SET solo = 1, meta_state = 0 WHERE id = ?", [item]).map_err(e)?;
            db.refresh_fts(&[item])?;
            db.mark_store_dirty(&[item])?;
            Ok(members)
        })
    }

    /// Take one file out of its item, an item again, with `files` of the same item as its own. `undo` takes a grouping back: it is only in the folders it had, and rules may group it again. Returns its former item.
    pub fn detach(&self, member: AssetId, files: &[AssetId], undo: bool) -> DbResult<AssetId> {
        atomic(self, |db| {
            let item: AssetId = db.conn.query_row("SELECT part_of FROM assets WHERE id = ?", [member], |r| r.get::<_, Option<AssetId>>(0)).map_err(e)?.ok_or("That file isn't grouped into an item")?;
            db.release(member, !undo, !undo)?;
            for f in db.members_of(item)?.iter().filter(|p| p.rule == "user" && files.contains(&p.id)) {
                db.pass_on(f.id, member)?;
            }
            db.conn.execute("UPDATE assets SET meta_state = 0 WHERE id = ?", [item]).map_err(e)?;
            db.refresh_fts(&[item, member])?;
            db.mark_store_dirty(&db.with_members(&[item, member])?)?;
            Ok(item)
        })
    }

    /// Split off every file a rule grouped, each an item again; what other rules grouped into the same items stays. Nothing here was split by hand, so rules may group these files again. Returns the items and the files split off.
    pub fn split_rule(&self, rule: &str) -> DbResult<(Vec<AssetId>, Vec<AssetId>)> {
        atomic(self, |db| {
            let rows: Vec<(AssetId, AssetId)> = {
                let mut st = db.conn.prepare("SELECT part_of, id FROM assets WHERE part_rule = ? AND part_of IS NOT NULL ORDER BY part_of, id").map_err(e)?;
                let q = st.query_map([rule], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
                q.collect::<Result<_, _>>().map_err(e)?
            };
            let mut items: Vec<AssetId> = rows.iter().map(|r| r.0).collect();
            items.dedup();
            for (_, m) in &rows {
                db.release(*m, false, true)?;
            }
            for item in &items {
                db.conn.execute("UPDATE assets SET meta_state = 0 WHERE id = ?", [item]).map_err(e)?;
            }
            db.refresh_fts(&items)?;
            db.mark_store_dirty(&items)?;
            Ok((items, rows.into_iter().map(|r| r.1).collect()))
        })
    }

    /// Rules may group a file split off by hand again.
    pub fn allow_grouping(&self, ids: &[AssetId]) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("UPDATE assets SET solo = 0 WHERE id = ?").map_err(e)?;
        for id in ids {
            st.execute([id]).map_err(e)?;
        }
        Ok(())
    }

    /// The files grouped into `item`, in the order they were grouped.
    pub fn members_of(&self, item: AssetId) -> DbResult<Vec<Part>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT id, uid_text(uid), COALESCE(part_role, ''), COALESCE(part_rule, ''), name, ext, size, status, part_suffix, rel_path, part_cover FROM assets WHERE part_of = ? ORDER BY id")
            .map_err(e)?;
        let rows = st
            .query_map([item], |r| {
                Ok(Part { id: r.get(0)?, uid: r.get(1)?, role: r.get(2)?, rule: r.get(3)?, name: r.get(4)?, ext: r.get(5)?, size: r.get(6)?, status: Availability::from_i64(r.get(7)?), suffix: r.get(8)?, rel_path: r.get(9)?, cover: r.get(10)? })
            })
            .map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    /// `ids` and the files grouped into them.
    pub fn with_members(&self, ids: &[AssetId]) -> DbResult<Vec<AssetId>> {
        let mut out: Vec<AssetId> = ids.to_vec();
        let mut seen: HashSet<AssetId> = ids.iter().copied().collect();
        let mut st = self.conn.prepare_cached("SELECT id FROM assets WHERE part_of = ? ORDER BY id").map_err(e)?;
        for id in ids {
            let rows = st.query_map([id], |r| r.get::<_, AssetId>(0)).map_err(e)?;
            for m in rows.filter_map(|r| r.ok()) {
                if seen.insert(m) {
                    out.push(m);
                }
            }
        }
        Ok(out)
    }

    /// The items of `ids`: a grouped file stands for its item. Order kept, each once.
    pub fn items_of(&self, ids: &[AssetId]) -> DbResult<Vec<AssetId>> {
        let mut st = self.conn.prepare_cached("SELECT COALESCE(part_of, id) FROM assets WHERE id = ?").map_err(e)?;
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let item = st.query_row([id], |r| r.get::<_, AssetId>(0)).optional().map_err(e)?.unwrap_or(*id);
            if seen.insert(item) {
                out.push(item);
            }
        }
        Ok(out)
    }
}
