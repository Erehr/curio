//! Cross-library transfer of items and folder hierarchies with optional byte-verified copy. The receiver answers for each item, so a move removes only what arrived whole.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::core::db::{Db, DbResult};
use crate::core::export::transfer_json;
use crate::core::grouping::compound::{PartState, PartValue};
use crate::core::import::{apply_incoming, apply_transferred_thumb, copies_in, fill_incoming, folder_locations, import_one, import_one_with_transferred, is_thumb_image, load_transferred_thumb, manual_values, Incoming};
use crate::core::library::edits;
use crate::core::library::paths::LibraryPaths;
use crate::core::model::{AssetId, FieldType, Folder, PaletteColor, RawValue};
use crate::core::plugins::run::json_to_raw;
use crate::core::query::fields::FieldCatalog;
use crate::core::scan::{known_file, ScanOptions};
use crate::core::store::{OnClash, SuffixStyle};
use crate::core::said::Said;

/// One folder in a cross-library transfer, ordered parent-before-child.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransferFolder {
    /// Folder names from the transferred root down (e.g. `["Comics", "2026"]`).
    pub path: Vec<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub auto_tags: Vec<String>,
    #[serde(default)]
    pub cover_path: Option<PathBuf>,
    #[serde(default)]
    pub cover_palette: Vec<PaletteColor>,
}

/// A grouped companion file travelling with its primary item.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransferMember {
    pub path: PathBuf,
    pub name: String,
    pub role: String,
    pub rule: String,
    #[serde(default)]
    pub suffix: Option<String>,
    #[serde(default)]
    pub cover: bool,
    /// What it gets back when split off.
    #[serde(default)]
    pub state: PartState,
    #[serde(default)]
    pub views: BTreeMap<String, serde_json::Value>,
}

/// Where the built-in viewers keep bookmarks, reading positions and camera angles. What plugins keep can hold numbers of the library it came from, so it stays behind.
const VIEWERS: [&str; 2] = ["curio.reader", "curio.models"];
/// As the viewers' own commands accept.
const VIEW_LIMIT: usize = 64 << 10;

/// An item or file that didn't arrive, by its place in the package.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Kept {
    pub index: usize,
    /// `fields`: values no field there can hold. `exists`: the file is already there with different details. `failed`: see `error`.
    pub reason: String,
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default)]
    pub error: Option<String>,
}

/// What the receiving library answers.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Delivered {
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub folders: usize,
    /// Items that arrived whole, by their place in the package.
    #[serde(default)]
    pub arrived: Vec<usize>,
    #[serde(default)]
    pub kept: Vec<Kept>,
}

/// One primary item travelling to another library.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransferItem {
    pub path: PathBuf,
    pub name: String,
    pub meta: serde_json::Value,
    /// Relative folder paths inside the destination library (empty when unfiled).
    #[serde(default)]
    pub folders: Vec<Vec<String>>,
    #[serde(default)]
    pub members: Vec<TransferMember>,
    #[serde(default)]
    pub views: BTreeMap<String, serde_json::Value>,
}

/// Payload sent between libraries for `item.{copy,move}ToLibrary` and `folder.{copy,move}ToLibrary`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransferPackage {
    #[serde(default)]
    pub folders: Vec<TransferFolder>,
    #[serde(default)]
    pub items: Vec<TransferItem>,
    /// Copy through fsync + BLAKE3 hash verification before acknowledging (used for moves).
    #[serde(default)]
    pub verify: bool,
    /// Fields whose values may be lost on a move where the receiving library can't hold them.
    #[serde(default)]
    pub drop_fields: Vec<String>,
    #[serde(default)]
    pub how: String,
}

pub struct TransferReceived {
    pub ids: Vec<AssetId>,
    pub covers_changed: bool,
    pub delivered: Delivered,
}

/// An item as it was packed (see `Db::stamp`).
#[derive(Clone, Debug)]
pub struct Sent {
    pub id: AssetId,
    pub stamp: String,
}

use crate::core::thumbs;

/// Build a transfer package for standalone items (no destination folders).
pub fn package_items(db: &Db, paths: &LibraryPaths, ids: &[AssetId], verify: bool, how: &str) -> Result<TransferPlan, Said> {
    let (sent, items) = build_items(db, paths, ids, None, &HashMap::new())?;
    Ok(TransferPlan { folders: Vec::new(), sent, package: TransferPackage { folders: Vec::new(), items, verify, drop_fields: Vec::new(), how: how.to_string() } })
}

/// A transfer package and what it was made from: `sent` matches the package's items one for one, `folders` lists the packed folders, each after its parent, with their stamps.
pub struct TransferPlan {
    pub folders: Vec<(i64, String)>,
    pub sent: Vec<Sent>,
    pub package: TransferPackage,
}

impl TransferPlan {
    /// Leaves out every item but these, which stay where they are with the folders they are in.
    pub fn only(&mut self, ids: &HashSet<AssetId>) {
        let items = std::mem::take(&mut self.package.items);
        let sent = std::mem::take(&mut self.sent);
        (self.sent, self.package.items) = sent.into_iter().zip(items).filter(|(s, _)| ids.contains(&s.id)).unzip();
    }
}

/// Build a transfer package for `folder_ids`, including all subfolders (even empty ones) and their non-deleted items.
/// Nested selections are collapsed so a subfolder selected alongside its ancestor stays nested beneath it.
pub fn package_folders(db: &Db, paths: &LibraryPaths, folder_ids: &[i64], verify: bool, how: &str) -> Result<TransferPlan, Said> {
    let all = db.folders().map_err(Said::from)?;
    let by_id: HashMap<i64, &Folder> = all.iter().map(|f| (f.id, f)).collect();
    let wanted: HashSet<i64> = folder_ids.iter().copied().collect();
    for &id in folder_ids {
        if !by_id.contains_key(&id) {
            return Err(Said::from(format!("There is no folder {id}")));
        }
    }
    let mut root_folders = Vec::new();
    let mut seen_roots = HashSet::new();
    for &id in folder_ids {
        if !seen_roots.insert(id) {
            continue;
        }
        let mut p = by_id[&id].parent_id;
        let mut nested = false;
        while let Some(pid) = p {
            if wanted.contains(&pid) {
                nested = true;
                break;
            }
            p = by_id.get(&pid).and_then(|f| f.parent_id);
        }
        if !nested {
            root_folders.push(id);
        }
    }

    // walk subtrees in sidebar display order (parent before child)
    let mut children: HashMap<Option<i64>, Vec<&Folder>> = HashMap::new();
    for f in &all {
        children.entry(f.parent_id).or_default().push(f);
    }
    let mut ordered: Vec<(i64, Vec<String>)> = Vec::new();
    fn walk<'a>(id: i64, prefix: &[String], by_id: &HashMap<i64, &'a Folder>, children: &HashMap<Option<i64>, Vec<&'a Folder>>, out: &mut Vec<(i64, Vec<String>)>) {
        let Some(f) = by_id.get(&id) else { return };
        let mut path = prefix.to_vec();
        path.push(f.name.clone());
        out.push((id, path.clone()));
        if let Some(kids) = children.get(&Some(id)) {
            for k in kids {
                walk(k.id, &path, by_id, children, out);
            }
        }
    }
    for &rid in &root_folders {
        walk(rid, &[], &by_id, &children, &mut ordered);
    }

    let subtree_folders: Vec<i64> = ordered.iter().map(|(id, _)| *id).collect();
    let stamps = subtree_folders.iter().map(|id| Ok((*id, db.folder_stamp(*id)?))).collect::<DbResult<Vec<_>>>().map_err(Said::from)?;
    let path_by_folder: HashMap<i64, Vec<String>> = ordered.iter().cloned().collect();
    let covers = db.folder_covers_custom(&subtree_folders).map_err(Said::from)?;

    let mut folders = Vec::with_capacity(ordered.len());
    for (fid, path) in &ordered {
        let f = by_id[fid];
        let (cover_path, cover_palette) = match covers.get(fid) {
            Some((uid, ver, pal)) => {
                let found = [thumbs::artwork_path(&paths.artwork, uid), thumbs::thumb_path(&paths.thumbs, uid, *ver)].into_iter().find(|p| p.is_file());
                (found, pal.clone())
            }
            None => (None, Vec::new()),
        };
        folders.push(TransferFolder {
            path: path.clone(),
            color: f.color.clone(),
            icon: f.icon.clone(),
            auto_tags: f.auto_tags.clone(),
            cover_path,
            cover_palette,
        });
    }

    // collect non-deleted primary items in any subtree folder and map each to all its subtree folder paths
    let mut item_ids = Vec::new();
    let mut seen_items = HashSet::new();
    let mut item_folders: HashMap<AssetId, Vec<Vec<String>>> = HashMap::new();
    for chunk in subtree_folders.chunks(900) {
        let ph = vec!["?"; chunk.len()].join(",");
        let sql = format!("SELECT x.asset_id, x.folder_id FROM asset_folders x JOIN assets a ON a.id = x.asset_id WHERE x.folder_id IN ({ph}) AND a.deleted = 0 AND a.part_of IS NULL ORDER BY x.folder_id, x.position, x.asset_id");
        let mut st = db.conn.prepare(&sql).map_err(|e| Said::from(e.to_string()))?;
        let rows = st
            .query_map(rusqlite::params_from_iter(chunk.iter()), |r| Ok((r.get::<_, AssetId>(0)?, r.get::<_, i64>(1)?)))
            .map_err(|e| Said::from(e.to_string()))?;
        for row in rows {
            let (aid, fid) = row.map_err(|e| Said::from(e.to_string()))?;
            if seen_items.insert(aid) {
                item_ids.push(aid);
            }
            if let Some(p) = path_by_folder.get(&fid) {
                let list = item_folders.entry(aid).or_default();
                if !list.contains(p) {
                    list.push(p.clone());
                }
            }
        }
    }

    let (sent, items) = build_items(db, paths, &item_ids, Some(&item_folders), &path_by_folder)?;
    Ok(TransferPlan { folders: stamps, sent, package: TransferPackage { folders, items, verify, drop_fields: Vec::new(), how: how.to_string() } })
}

fn views_of(db: &Db, id: AssetId) -> DbResult<BTreeMap<String, serde_json::Value>> {
    let mut out = BTreeMap::new();
    for name in VIEWERS {
        if let Some(v) = db.plugin_item_data(name, &[id])?.remove(&id) {
            out.insert(name.to_string(), v);
        }
    }
    Ok(out)
}

fn build_items(db: &Db, paths: &LibraryPaths, ids: &[AssetId], folders_map: Option<&HashMap<AssetId, Vec<Vec<String>>>>, paths_by_folder: &HashMap<i64, Vec<String>>) -> Result<(Vec<Sent>, Vec<TransferItem>), Said> {
    if ids.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    // taken first: an edit made while the package is built then shows as a change
    let stamps = ids.iter().map(|id| Ok((*id, db.stamp(*id, &paths.artwork)?))).collect::<DbResult<HashMap<_, _>>>().map_err(Said::from)?;
    let list = db.assets(ids).map_err(Said::from)?;
    let metas = transfer_json(db, Some(paths), &list);
    let mut sent = Vec::with_capacity(list.len());
    let mut out = Vec::with_capacity(list.len());
    for (a, (_, meta)) in list.into_iter().zip(metas) {
        let Some(path) = db.abs_path(a.id).filter(|p| p.is_file()) else {
            return Err(Said::new("errors.files.missingNamed", serde_json::json!({ "name": a.name }), format!("{}'s file is missing or offline", a.name)));
        };
        let mut members = Vec::new();
        for p in db.members_of(a.id).map_err(Said::from)? {
            let Some(mp) = db.abs_path(p.id).filter(|path| path.is_file()) else {
                return Err(Said::new("errors.files.missingNamed", serde_json::json!({ "name": p.name }), format!("{}'s file is missing or offline", p.name)));
            };
            let state = db.part_state(p.id, paths_by_folder).map_err(Said::from)?;
            let views = views_of(db, p.id).map_err(Said::from)?;
            members.push(TransferMember { path: mp, name: p.name, role: p.role, rule: p.rule, suffix: p.suffix, cover: p.cover, state, views });
        }
        let folders = folders_map.and_then(|m| m.get(&a.id).cloned()).unwrap_or_default();
        let views = views_of(db, a.id).map_err(Said::from)?;
        sent.push(Sent { id: a.id, stamp: stamps.get(&a.id).cloned().unwrap_or_default() });
        out.push(TransferItem { path, name: a.name, meta, folders, members, views });
    }
    Ok((sent, out))
}

/// Whether a field here can hold this value without changing it: what it would store has to read the same.
fn holds(cat: &FieldCatalog, key: &str, raw: &RawValue) -> bool {
    let Some(f) = cat.custom(key).filter(|f| f.indexed) else { return false };
    let items = match raw {
        RawValue::List(l) => l.as_slice(),
        one => std::slice::from_ref(one),
    };
    if items.is_empty() || (items.len() > 1 && !f.multi() && f.ftype != FieldType::Json) {
        return false;
    }
    let same = |(item, (text, num)): (&RawValue, &(Option<String>, Option<f64>))| match (item, &f.ftype) {
        (RawValue::Num(_), FieldType::Boolean | FieldType::Date | FieldType::DateTime) => false,
        (RawValue::Num(n), _) => *num == Some(*n),
        (RawValue::Bool(_), FieldType::Boolean) => true,
        (RawValue::Bool(b), _) => text.as_deref() == Some(if *b { "true" } else { "false" }),
        (RawValue::Text(t), FieldType::Integer | FieldType::Float) => num.is_some_and(|n| n.to_string() == t.trim()),
        (RawValue::Text(t), FieldType::Boolean) => num.is_some_and(|n| (n != 0.0).to_string() == t.trim()),
        (RawValue::Text(t), _) => text.as_deref().is_some_and(|have| have.trim() == t.trim()),
        (RawValue::List(_), _) => false,
    };
    crate::core::db::fields::typed_values(f, raw).is_ok_and(|stored| stored.len() == items.len() && items.iter().zip(&stored).all(same))
}

/// The fields whose values, set by hand on the item or a file grouped into it, have no place here.
fn homeless(cat: &FieldCatalog, item: &TransferItem) -> Vec<String> {
    let mut out: Vec<String> = item.meta["manual"].as_array().into_iter().flatten().filter_map(|k| k.as_str()).filter(|k| !holds(cat, k, &json_to_raw(&item.meta["fields"][*k]))).map(String::from).collect();
    out.extend(item.members.iter().flat_map(|m| &m.state.values).filter(|(k, v): &(&String, &PartValue)| !holds(cat, k, &v.raw())).map(|(k, _)| k.clone()));
    out.sort();
    out.dedup();
    out
}

/// Whether an item this library already had for the file has details the incoming ones would replace.
fn disagrees(db: &Db, paths: &LibraryPaths, id: AssetId, meta: &serde_json::Value, views: &BTreeMap<String, serde_json::Value>) -> DbResult<bool> {
    let Some(a) = db.asset(id)? else { return Ok(true) };
    let text = |have: &str, key: &str| !have.is_empty() && meta[key].as_str().is_some_and(|t| !t.is_empty() && t != have);
    let number = |have: i64, key: &str| have != 0 && meta[key].as_i64().is_some_and(|n| n != 0 && n != have);
    if text(&a.annotation, "annotation") || text(&a.source_url, "source_url") || number(a.rating, "rating") || number(db.rotation(id), "rotation") {
        return Ok(true);
    }
    let here = manual_values(db, &a);
    let cat = db.field_catalog();
    let same = |k: &str, have: &serde_json::Value, new: &serde_json::Value| have == new || cat.custom(k).is_some_and(|f| matches!((crate::core::db::fields::typed_values(f, &json_to_raw(have)), crate::core::db::fields::typed_values(f, &json_to_raw(new))), (Ok(x), Ok(y)) if x == y));
    if meta["manual"].as_array().into_iter().flatten().filter_map(|k| k.as_str()).any(|k| here.get(k).is_some_and(|have| !same(k, have, &meta["fields"][k]))) {
        return Ok(true);
    }
    let mine = views_of(db, id)?;
    if views.iter().any(|(k, v)| mine.get(k).is_some_and(|have| have != v)) {
        return Ok(true);
    }
    let chosen = std::fs::read(thumbs::artwork_path(&paths.artwork, &a.uid)).ok();
    Ok(meta["thumb_custom"] == true && chosen.is_some_and(|have| meta["thumb_path"].as_str().and_then(|p| std::fs::read(p).ok()).is_none_or(|new| new != have)))
}

/// Whether a file grouped into the same item here already gets something else back when split off, or has another place or view of its own.
fn part_disagrees(db: &Db, id: AssetId, m: &TransferMember) -> DbResult<bool> {
    let here = db.part_state(id, &HashMap::new())?;
    let text = |have: &str, new: &str| !have.is_empty() && !new.is_empty() && have != new;
    if text(&here.annotation, &m.state.annotation) || text(&here.url, &m.state.url) || (here.rating != 0 && m.state.rating != 0 && here.rating != m.state.rating) {
        return Ok(true);
    }
    if m.state.values.iter().any(|(k, v)| here.values.get(k).is_some_and(|have| have.values != v.values)) {
        return Ok(true);
    }
    let mine = views_of(db, id)?;
    Ok(m.views.iter().any(|(k, v)| mine.get(k).is_some_and(|have| have != v)))
}

/// Whether linking the item where it lies would replace work this library has on its files, or take one from another item.
fn taken(db: &Db, paths: &LibraryPaths, item: &TransferItem) -> DbResult<bool> {
    let roots = db.roots()?;
    let row = |id: AssetId| db.conn.query_row("SELECT part_of, deleted, solo, EXISTS (SELECT 1 FROM assets m WHERE m.part_of = a.id) FROM assets a WHERE a.id = ?", [id], |r| Ok((r.get::<_, Option<AssetId>>(0)?, r.get::<_, bool>(1)?, r.get::<_, bool>(2)?, r.get::<_, bool>(3)?))).map_err(|e| e.to_string());
    let mine = known_file(db, &roots, &item.path);
    let split_here = match mine {
        Some(id) => {
            let (part_of, deleted, solo, _) = row(id)?;
            if part_of.is_some() || deleted || disagrees(db, paths, id, &item.meta, &item.views)? {
                return Ok(true);
            }
            solo
        }
        None => false,
    };
    for m in &item.members {
        let Some(id) = known_file(db, &roots, &m.path) else { continue };
        let (part_of, deleted, solo, has_members) = row(id)?;
        let grouped_here = part_of.is_some() && part_of == mine;
        if (part_of.is_some() && !grouped_here) || deleted || has_members {
            return Ok(true);
        }
        if grouped_here {
            if part_disagrees(db, id, m)? {
                return Ok(true);
            }
        } else {
            let fields: serde_json::Map<String, serde_json::Value> = m.state.values.iter().map(|(k, v)| (k.clone(), if let [one] = v.values.as_slice() { one.clone() } else { serde_json::json!(v.values) })).collect();
            let manual: Vec<&String> = m.state.values.keys().collect();
            let meta = serde_json::json!({ "rating": m.state.rating, "annotation": m.state.annotation, "source_url": m.state.url, "manual": manual, "fields": fields });
            if ((solo || split_here) && m.rule != "user") || disagrees(db, paths, id, &meta, &m.views)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn keep_views(db: &Db, id: AssetId, views: &BTreeMap<String, serde_json::Value>) -> DbResult<()> {
    for (name, v) in views.iter().filter(|(name, v)| VIEWERS.contains(&name.as_str()) && v.is_object() && v.to_string().len() <= VIEW_LIMIT) {
        db.set_plugin_item_data(name, id, Some(v))?;
    }
    Ok(())
}

/// Receive a `TransferPackage` into `db` / `paths`. When `pkg.verify` is true, every copied file is fsync'd and BLAKE3-verified before returning `Ok`.
pub fn receive_transfer(
    db: &mut Db,
    paths: &LibraryPaths,
    pkg: &TransferPackage,
    style: SuffixStyle,
    scan: &ScanOptions,
    progress: &dyn Fn(usize, usize, &str),
    cancel: &AtomicBool,
) -> DbResult<TransferReceived> {
    let mut folder_map: HashMap<Vec<String>, i64> = HashMap::new();
    let mut folders_made = 0usize;
    let mut covers_changed = false;

    for tf in &pkg.folders {
        if cancel.load(Ordering::Relaxed) {
            return Err("Transfer cancelled".into());
        }
        let Some((id, created)) = ensure_folder_path(db, &mut folder_map, &tf.path)? else { continue };
        if created {
            folders_made += 1;
            if let Some(col) = &tf.color {
                db.set_folder_color(id, Some(col))?;
            }
            if let Some(ico) = &tf.icon {
                db.set_folder_icon(id, Some(ico))?;
            }
            if !tf.auto_tags.is_empty() {
                db.set_folder_auto_tags(id, &tf.auto_tags)?;
            }
            if let Some(cp) = &tf.cover_path {
                if let Ok(bytes) = std::fs::read(cp) {
                    if is_thumb_image(&bytes) {
                        let pal = (!tf.cover_palette.is_empty()).then_some(tf.cover_palette.as_slice());
                        if edits::set_folder_cover(db, paths, id, &bytes, pal).is_ok() {
                            covers_changed = true;
                        }
                    }
                }
            }
        }
    }

    let locations = folder_locations(db)?;
    let cat = db.field_catalog();
    let total = pkg.items.len();
    let mut ids = Vec::with_capacity(total);
    let mut delivered = Delivered::default();

    for (index, item) in pkg.items.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            // what arrived is answered for; the rest stays where it was
            delivered.kept.extend((index..total).map(|index| Kept { index, reason: "failed".into(), fields: vec![], error: Some("Transfer cancelled".into()) }));
            break;
        }
        let as_copy = copies_in(&item.path, false, &locations);
        let mut homeless = if pkg.verify { homeless(&cat, item) } else { vec![] };
        homeless.retain(|k| !pkg.drop_fields.contains(k));
        if !homeless.is_empty() {
            delivered.kept.push(Kept { index, reason: "fields".into(), fields: homeless, error: None });
            continue;
        }
        if !as_copy && taken(db, paths, item)? {
            delivered.kept.push(Kept { index, reason: "exists".into(), fields: vec![], error: None });
            continue;
        }
        let got = (|| {
            let mut folder_ids = Vec::with_capacity(item.folders.len());
            for path in &item.folders {
                if let Some((fid, created)) = ensure_folder_path(db, &mut folder_map, path)? {
                    folders_made += created as usize;
                    if !folder_ids.contains(&fid) {
                        folder_ids.push(fid);
                    }
                }
            }
            let mut part_folders = Vec::with_capacity(item.members.len());
            for m in &item.members {
                let mut list = Vec::new();
                for path in &m.state.folders {
                    if let Some((fid, created)) = ensure_folder_path(db, &mut folder_map, path)? {
                        folders_made += created as usize;
                        list.push(fid);
                    }
                }
                part_folders.push(list);
            }
            if as_copy { copy_item(db, paths, item, &folder_ids, &part_folders, pkg.verify, style) } else { db.in_tx(|db| link_item(db, paths, item, &folder_ids, &part_folders, scan)) }
        })();
        match got {
            Ok(id) => {
                ids.push(id);
                delivered.arrived.push(index);
            }
            Err(e) => {
                crate::core::system::logging::warn(&format!("transfer of {}: {e}", item.name));
                delivered.kept.push(Kept { index, reason: "failed".into(), fields: vec![], error: Some(e) });
            }
        }
        progress(index + 1, total, &item.name);
    }
    // a move deletes them from the other library next
    if !ids.is_empty() {
        db.settle()?;
    }
    delivered.count = ids.len();
    delivered.folders = folders_made;
    Ok(TransferReceived { ids, covers_changed, delivered })
}

/// The item and the files grouped into it copied into the store. A copy that stops halfway is taken back.
fn copy_item(db: &mut Db, paths: &LibraryPaths, item: &TransferItem, folder_ids: &[i64], part_folders: &[Vec<i64>], verify: bool, style: SuffixStyle) -> DbResult<AssetId> {
    let thumb = load_transferred_thumb(&item.meta);
    if item.meta["thumb_custom"] == true && thumb.is_none() {
        return Err("Couldn't read the thumbnail chosen for it".into());
    }
    let incoming = |path| if verify { Incoming::VerifiedFile(path) } else { Incoming::File(path) };
    let (id, _) = import_one_with_transferred(db, paths, incoming(&item.path), &item.name, folder_ids.first().copied(), OnClash::Keep, style, None, thumb.as_ref())?;
    let mut made = vec![id];
    let rest = (|| {
        db.tx(|db| {
            apply_incoming(db, id, &item.meta)?;
            keep_views(db, id, &item.views)?;
            for &fid in folder_ids.iter().skip(1) {
                db.add_to_folder(&[id], fid)?;
            }
            Ok(())
        })?;
        if item.members.is_empty() {
            return Ok(());
        }
        let actual_name: String = db.conn.query_row("SELECT name FROM assets WHERE id = ?", [id], |r| r.get(0)).map_err(|e| e.to_string())?;
        for (m, folders) in item.members.iter().zip(part_folders) {
            let want = match &m.suffix {
                Some(s) => format!("{}{s}", crate::core::grouping::companions::stem(&actual_name)),
                None => m.name.clone(),
            };
            let (mid, _) = import_one(db, paths, incoming(&m.path), &want, None, OnClash::Keep, style, None)?;
            made.push(mid);
            db.tx(|db| {
                db.group(id, mid, &m.role, &m.rule, m.suffix.as_deref(), m.cover)?;
                db.give_part(mid, &m.state, folders)?;
                keep_views(db, mid, &m.views)
            })?;
        }
        Ok(())
    })();
    if let Err(e) = rest {
        db.in_tx(|db| {
            db.set_deleted(&made, true)?;
            db.purge_items(&made)
        })?;
        return Err(e);
    }
    Ok(id)
}

/// The item and the files grouped into it linked where a location of this library holds them. What the library already had for them stays (see `taken`).
fn link_item(db: &mut Db, paths: &LibraryPaths, item: &TransferItem, folder_ids: &[i64], part_folders: &[Vec<i64>], scan: &ScanOptions) -> DbResult<AssetId> {
    let roots = db.roots()?;
    let known = known_file(db, &roots, &item.path).is_some();
    let thumb = load_transferred_thumb(&item.meta);
    if item.meta["thumb_custom"] == true && thumb.is_none() {
        return Err("Couldn't read the thumbnail chosen for it".into());
    }
    let link = |db: &mut Db, path: &PathBuf, name: &str| -> DbResult<AssetId> {
        crate::core::scan::add_loose_files(db, std::slice::from_ref(path), &[])?;
        known_file(db, &db.roots()?, path).ok_or(format!("Couldn't link {name} into the destination library"))
    };
    let id = link(db, &item.path, &item.name)?;
    if known {
        fill_incoming(db, id, &item.meta)?;
    } else {
        apply_incoming(db, id, &item.meta)?;
    }
    if let Some(t) = thumb.as_ref().filter(|t| t.custom || !known) {
        apply_transferred_thumb(db, paths, id, t)?;
    }
    keep_views(db, id, &item.views)?;
    for &fid in folder_ids {
        db.add_to_folder(&[id], fid)?;
    }
    for (m, folders) in item.members.iter().zip(part_folders) {
        let mid = link(db, &m.path, &m.name)?;
        let part_of: Option<AssetId> = db.conn.query_row("SELECT part_of FROM assets WHERE id = ?", [mid], |r| r.get(0)).map_err(|e| e.to_string())?;
        if part_of != Some(id) {
            db.group(id, mid, &m.role, &m.rule, m.suffix.as_deref(), m.cover)?;
        }
        db.give_part(mid, &m.state, folders)?;
        keep_views(db, mid, &m.views)?;
    }
    // sidecars the rules find beside it come too, as they would with a file added by hand
    crate::core::scan::add_loose_files(db, std::slice::from_ref(&item.path), &scan.companions)?;
    Ok(id)
}

fn ensure_folder_path(db: &Db, map: &mut HashMap<Vec<String>, i64>, path: &[String]) -> DbResult<Option<(i64, bool)>> {
    let mut parent: Option<i64> = None;
    let mut key = Vec::with_capacity(path.len());
    let mut last_created = false;
    for part in path {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        key.push(trimmed.to_lowercase());
        if let Some(&id) = map.get(&key) {
            parent = Some(id);
            last_created = false;
        } else if let Some(id) = db.child_folder(parent, trimmed)? {
            map.insert(key.clone(), id);
            parent = Some(id);
            last_created = false;
        } else {
            let id = db.create_folder(trimmed, parent)?;
            map.insert(key.clone(), id);
            parent = Some(id);
            last_created = true;
        }
    }
    Ok(parent.map(|id| (id, last_created)))
}
