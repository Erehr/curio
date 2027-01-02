//! Cross-library transfer of items and folder hierarchies with optional byte-verified copy. The receiver answers for each item, so a move removes only what arrived whole.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::core::db::{Db, DbResult};
use crate::core::export::transfer_json;
use crate::core::grouping::compound::{PartState, PartValue};
use crate::core::import::parcels::{cover_at, still_has, Content};
use crate::core::import::{apply_incoming, apply_transferred_thumb, copies_in, fill_incoming, folder_locations, import_one_inner, is_thumb_image, load_transferred_thumb, manual_values, origins, Incoming, IncomingThumb, Promised, TransferredThumb};
use crate::core::library::edits;
use crate::core::library::paths::LibraryPaths;
use crate::core::model::{AssetId, FieldType, Folder, PaletteColor, RawValue};
use crate::core::plugins::run::json_to_raw;
use crate::core::query::fields::FieldCatalog;
use crate::core::scan::{known_file, ScanOptions};
use crate::core::store::{OnClash, SuffixStyle};
use crate::core::system::filesystem;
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
    #[serde(default)]
    pub rotation: i64,
    /// The picture chosen for it, as `load_transferred_thumb` takes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb: Option<serde_json::Value>,
}

/// Where the built-in viewers keep bookmarks, reading positions and camera angles. What plugins keep can hold numbers of the library it came from, so it stays behind.
const VIEWERS: [&str; 3] = ["curio.reader", "curio.models", crate::core::metadata::readers::LABELS];

/// An item or file that didn't arrive, by its place in the package.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Kept {
    pub index: usize,
    /// `fields`: values no field there can hold. `exists`: the file is already there with different details. `folder`: the folder it was to go to is gone. `failed`: see `error`.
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
    /// Folders, by their place in the package, that don't have here all that came with them.
    #[serde(default)]
    pub lacking: Vec<usize>,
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
    /// When its files last changed (`Db::change_times`).
    pub changed: Vec<i64>,
}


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

/// Folders to be transferred, and what is in them.
pub(super) struct Trees {
    /// Each after its parent, with its stamp.
    pub(super) stamps: Vec<(i64, String)>,
    pub(super) folders: Vec<TransferFolder>,
    pub(super) items: Vec<AssetId>,
    /// The paths of the folders each item is in.
    item_folders: HashMap<AssetId, Vec<Vec<String>>>,
    paths: HashMap<i64, Vec<String>>,
}

/// Build a transfer package for `folder_ids`, including all subfolders (even empty ones) and their non-deleted items.
pub fn package_folders(db: &Db, paths: &LibraryPaths, folder_ids: &[i64], verify: bool, how: &str) -> Result<TransferPlan, Said> {
    let t = trees(db, paths, folder_ids)?;
    let (sent, items) = build_items(db, paths, &t.items, Some(&t.item_folders), &t.paths)?;
    Ok(TransferPlan { folders: t.stamps, sent, package: TransferPackage { folders: t.folders, items, verify, drop_fields: Vec::new(), how: how.to_string() } })
}

/// The path of every folder in the trees of `roots`, from the top one of them it is in.
pub(super) fn paths_below(db: &Db, roots: &[i64]) -> DbResult<HashMap<i64, Vec<String>>> {
    if roots.is_empty() {
        return Ok(HashMap::new());
    }
    let mut st = db.conn.prepare_cached("SELECT id, parent_id, name FROM folders").map_err(|e| e.to_string())?;
    let all = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, (r.get::<_, Option<i64>>(1)?, r.get::<_, String>(2)?)))).map_err(|e| e.to_string())?.collect::<Result<HashMap<_, _>, _>>().map_err(|e| e.to_string())?;
    let mut out = HashMap::new();
    for &id in all.keys() {
        let (mut names, mut top, mut at) = (vec![], None, Some(id));
        while let Some((parent, name)) = at.and_then(|a| all.get(&a)) {
            names.push(name.clone());
            if at.is_some_and(|a| roots.contains(&a)) {
                top = Some(names.len());
            }
            at = *parent;
        }
        if let Some(n) = top {
            names.truncate(n);
            names.reverse();
            out.insert(id, names);
        }
    }
    Ok(out)
}

/// The folders `folder_ids` with all below them. Nested selections are collapsed so a subfolder selected alongside its ancestor stays nested beneath it.
pub(super) fn trees(db: &Db, paths: &LibraryPaths, folder_ids: &[i64]) -> Result<Trees, Said> {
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
        let (cover_path, cover_palette) = covers.get(fid).map_or((None, Vec::new()), |(_, _, palette)| (cover_at(db, paths, *fid), palette.clone()));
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

    Ok(Trees { stamps, folders, items: item_ids, item_folders, paths: path_by_folder })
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

/// The picture chosen for a file grouped into an item, with what is known of it; one drawn from the file is drawn again.
fn chosen_for(db: &Db, paths: &LibraryPaths, id: AssetId) -> DbResult<Option<serde_json::Value>> {
    let Some((_, meta)) = db.asset(id)?.and_then(|a| transfer_json(db, Some(paths), &[a]).pop()) else { return Ok(None) };
    let keys = ["thumb_path", "thumb_custom", "width", "height", "aspect", "duration", "palette", "look"];
    Ok((meta["thumb_custom"] == true).then(|| keys.into_iter().filter_map(|k| Some((k.to_string(), meta.get(k)?.clone()))).collect()))
}

/// Whether the picture chosen for the item here is another than the one that comes with `meta`.
fn other_picture(db: &Db, paths: &LibraryPaths, id: AssetId, meta: &serde_json::Value) -> DbResult<bool> {
    if meta["thumb_custom"] != true {
        return Ok(false);
    }
    let chosen = db.chosen_picture(paths, id)?.and_then(|p| std::fs::read(p).ok());
    Ok(chosen.is_some_and(|have| meta["thumb_path"].as_str().and_then(|p| std::fs::read(p).ok()).is_none_or(|new| new != have)))
}

pub(super) fn build_items(db: &Db, paths: &LibraryPaths, ids: &[AssetId], folders_map: Option<&HashMap<AssetId, Vec<Vec<String>>>>, paths_by_folder: &HashMap<i64, Vec<String>>) -> Result<(Vec<Sent>, Vec<TransferItem>), Said> {
    if ids.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    // taken first: an edit made while the package is built then shows as a change
    let mut stamps = ids.iter().map(|id| Ok((*id, (db.stamp(*id, paths)?, db.change_times(*id)?)))).collect::<DbResult<HashMap<_, _>>>().map_err(Said::from)?;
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
            let (rotation, thumb) = (db.rotation(p.id), chosen_for(db, paths, p.id).map_err(Said::from)?);
            members.push(TransferMember { path: mp, name: p.name, role: p.role, rule: p.rule, suffix: p.suffix, cover: p.cover, state, views, rotation, thumb });
        }
        let folders = folders_map.and_then(|m| m.get(&a.id).cloned()).unwrap_or_default();
        let views = views_of(db, a.id).map_err(Said::from)?;
        let (stamp, changed) = stamps.remove(&a.id).unwrap_or_default();
        sent.push(Sent { id: a.id, stamp, changed });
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
pub(super) fn homeless(cat: &FieldCatalog, item: &TransferItem) -> Vec<String> {
    let mut out: Vec<String> = item.meta["manual"].as_array().into_iter().flatten().filter_map(|k| k.as_str()).filter(|k| !holds(cat, k, &json_to_raw(&item.meta["fields"][*k]))).map(String::from).collect();
    out.extend(item.members.iter().flat_map(|m| &m.state.values).filter(|(k, v): &(&String, &PartValue)| !holds(cat, k, &v.raw())).map(|(k, _)| k.clone()));
    out.sort();
    out.dedup();
    out
}

/// Whether an item this library already had for the file has details the incoming ones would replace.
pub(super) fn disagrees(db: &Db, paths: &LibraryPaths, id: AssetId, meta: &serde_json::Value, views: &BTreeMap<String, serde_json::Value>) -> DbResult<bool> {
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
    other_picture(db, paths, id, meta)
}

/// Whether a file grouped into the same item here already gets something else back when split off, or has another place, view, turn or picture of its own.
pub(super) fn part_disagrees(db: &Db, paths: &LibraryPaths, id: AssetId, m: &TransferMember) -> DbResult<bool> {
    let turned = db.rotation(id);
    if (turned != 0 && m.rotation != 0 && turned != m.rotation) || other_picture(db, paths, id, m.thumb.as_ref().unwrap_or(&serde_json::Value::Null))? {
        return Ok(true);
    }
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
            if part_disagrees(db, paths, id, m)? {
                return Ok(true);
            }
        } else {
            let fields: serde_json::Map<String, serde_json::Value> = m.state.values.iter().map(|(k, v)| (k.clone(), if let [one] = v.values.as_slice() { one.clone() } else { serde_json::json!(v.values) })).collect();
            let manual: Vec<&String> = m.state.values.keys().collect();
            let (custom, picture) = m.thumb.as_ref().map_or((false, None), |t| (true, t["thumb_path"].as_str()));
            let meta = serde_json::json!({ "rating": m.state.rating, "annotation": m.state.annotation, "source_url": m.state.url, "rotation": m.rotation, "thumb_custom": custom, "thumb_path": picture, "manual": manual, "fields": fields });
            if ((solo || split_here) && m.rule != "user") || disagrees(db, paths, id, &meta, &m.views)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// However large: a move deletes what isn't kept here.
pub(super) fn keep_views(db: &Db, id: AssetId, views: &BTreeMap<String, serde_json::Value>) -> DbResult<()> {
    for (name, v) in views.iter().filter(|(name, v)| VIEWERS.contains(&name.as_str()) && v.is_object()) {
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
    let mut folder_map = FolderMap::new();
    let mut folders_made = 0usize;
    let mut covers_changed = false;
    let mut delivered = Delivered::default();

    for (index, tf) in pkg.folders.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Transfer cancelled".into());
        }
        let cover = tf.cover_path.as_ref().and_then(|p| std::fs::read(p).ok());
        let got = receive_folder(db, paths, &mut folder_map, tf, cover.as_deref())?;
        folders_made += got.made as usize;
        covers_changed |= got.covered;
        if !got.whole || (cover.is_none() && tf.cover_path.is_some()) {
            delivered.lacking.push(index);
        }
    }

    let locations = folder_locations(db)?;
    let cat = db.field_catalog();
    let total = pkg.items.len();
    let mut ids = Vec::with_capacity(total);
    let mut copies = vec![];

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
        let got = item_folders(db, &mut folder_map, item).and_then(|to| {
            folders_made += to.made;
            if as_copy { copy_item(db, paths, item, &to, if pkg.verify { Comes::Verified } else { Comes::Copied }, style) } else { db.in_tx(|db| link_item(db, paths, item, &to, scan)) }
        });
        match got {
            Ok(id) => {
                ids.push(id);
                delivered.arrived.push(index);
                if pkg.verify && as_copy {
                    copies.push((index, id, db.change_times(id)?));
                }
            }
            Err(e) => {
                crate::core::system::logging::warn(&format!("transfer of {}: {e}", item.name));
                delivered.kept.push(Kept { index, reason: "failed".into(), fields: vec![], error: Some(e) });
            }
        }
        progress(index + 1, total, &item.name);
    }
    // a file may be gone or another by now
    for (index, id, times) in copies {
        if !still_copied(db, paths, id, &pkg.items[index], &times)? {
            ids.retain(|i| *i != id);
            delivered.arrived.retain(|i| *i != index);
            delivered.kept.push(Kept { index, reason: "failed".into(), fields: vec![], error: Some("The copy is missing or was changed, so the original was kept".into()) });
        }
    }
    // a move deletes them from the other library next
    if !ids.is_empty() {
        db.settle()?;
    }
    delivered.count = ids.len();
    delivered.folders = folders_made;
    Ok(TransferReceived { ids, covers_changed, delivered })
}

/// Whether an item copied from `item` still has its files, which last changed at `times` then, and the pictures chosen for them.
fn still_copied(db: &Db, paths: &LibraryPaths, id: AssetId, item: &TransferItem, times: &[i64]) -> DbResult<bool> {
    let there = db.with_members(&[id])?.into_iter().all(|id| db.abs_path(id).is_some_and(|p| p.is_file()));
    // files that didn't change are known by that, and aren't read
    let untouched = there && db.change_times(id)? == times;
    let content = |p: &std::path::Path, read: bool| Some(Content { size: std::fs::metadata(p).ok()?.len(), hash: if read { filesystem::content_hash(p).ok()? } else { String::new() }, modified: None });
    let files: Option<Vec<Content>> = std::iter::once(&item.path).chain(item.members.iter().map(|m| &m.path)).map(|p| content(p, !untouched)).collect();
    let thumbs = std::iter::once(Some(&item.meta)).chain(item.members.iter().map(|m| m.thumb.as_ref())).enumerate();
    let chosen = thumbs.filter_map(|(n, meta)| Some((n, meta.filter(|m| m["thumb_custom"] == true)?["thumb_path"].as_str()?)));
    let pictures: Option<Vec<(usize, Content)>> = chosen.map(|(n, p)| Some((n, content(p.as_ref(), true)?))).collect();
    let uid = db.uids(&[id])?.into_iter().next().map(|u| u.1).unwrap_or_default();
    files.zip(pictures).map_or(Ok(false), |(files, pictures)| still_has(db, paths, &uid, &files, &pictures, times))
}

/// The folders already found or made, by their paths in lower case.
pub(crate) type FolderMap = HashMap<Vec<String>, i64>;

/// What became of a folder that came.
pub(crate) struct FolderCame {
    pub(crate) made: bool,
    /// It got the cover that came with it.
    pub(crate) covered: bool,
    /// All that came with it is here.
    pub(crate) whole: bool,
}

/// A folder with its look and its cover. One that is there already keeps what it has and gets what it lacks.
pub(crate) fn receive_folder(db: &mut Db, paths: &LibraryPaths, map: &mut FolderMap, tf: &TransferFolder, cover: Option<&[u8]>) -> DbResult<FolderCame> {
    let came = db.in_tx(|db| {
        let Some((id, made)) = ensure_folder_path(db, map, &tf.path)? else { return Ok(FolderCame { made: false, covered: false, whole: true }) };
        let (color, icon, tags) = db.folder_look(id)?;
        if color.is_none() && tf.color.is_some() {
            db.set_folder_color(id, tf.color.as_deref())?;
        }
        if icon.is_none() && tf.icon.is_some() {
            db.set_folder_icon(id, tf.icon.as_deref())?;
        }
        if tags.is_empty() && !tf.auto_tags.is_empty() {
            // the assets it has already stay as they are
            db.keep_folder_auto_tags(id, &tf.auto_tags)?;
        }
        let other = |here: &Option<String>, came: &Option<String>| here.is_some() && came.is_some() && here != came;
        let tagged = tags.is_empty() || tf.auto_tags.iter().all(|t| tags.iter().any(|h| h.to_lowercase() == t.to_lowercase()));
        let mut whole = tagged && !other(&color, &tf.color) && !other(&icon, &tf.icon);
        let mut covered = false;
        if let Some(bytes) = cover {
            whole &= match cover_at(db, paths, id) {
                Some(here) => std::fs::read(here).is_ok_and(|have| have == bytes),
                None => {
                    let palette = (!tf.cover_palette.is_empty()).then_some(tf.cover_palette.as_slice());
                    // one that can't be written leaves no trace
                    covered = is_thumb_image(bytes) && db.in_tx(|db| edits::set_folder_cover(db, paths, id, bytes, palette)).is_ok();
                    covered
                }
            };
        }
        Ok(FolderCame { made, covered, whole })
    });
    if came.is_err() {
        map.clear();
    }
    came
}

/// Whether a folder is here with all that came with it, its cover where the thumbnail cache can't lose it.
pub(crate) fn has_folder(db: &Db, paths: &LibraryPaths, tf: &TransferFolder, cover: Option<&[u8]>) -> DbResult<bool> {
    let mut at = None;
    for name in tf.path.iter().filter(|n| !n.is_empty() && *n != "." && *n != "..") {
        at = db.child_folder(at, name)?;
        if at.is_none() {
            return Ok(false);
        }
    }
    let Some(id) = at else { return Ok(true) };
    let (color, icon, tags) = db.folder_look(id)?;
    let same = |here: &Option<String>, came: &Option<String>| came.is_none() || here == came;
    let kept = || Ok::<_, String>(db.folder_covers_custom(&[id])?.remove(&id).and_then(|(uid, ..)| db.artwork_of(&paths.artwork, &uid)).and_then(|p| std::fs::read(p).ok()));
    Ok(same(&color, &tf.color) && same(&icon, &tf.icon) && tf.auto_tags.iter().all(|t| tags.iter().any(|h| h.to_lowercase() == t.to_lowercase())) && (cover.is_none() || kept()?.as_deref() == cover))
}

/// Where in this library's folders an item goes.
pub(super) struct Home {
    pub(super) folders: Vec<i64>,
    /// Those each file grouped into it gets back when split off.
    pub(super) parts: Vec<Vec<i64>>,
    pub(super) made: usize,
}

pub(super) fn item_folders(db: &Db, map: &mut FolderMap, item: &TransferItem) -> DbResult<Home> {
    let mut to = Home { folders: vec![], parts: vec![], made: 0 };
    let mut each = |list: &[Vec<String>]| -> DbResult<Vec<i64>> {
        let mut ids = Vec::with_capacity(list.len());
        for path in list {
            if let Some((id, created)) = ensure_folder_path(db, map, path)? {
                to.made += created as usize;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        Ok(ids)
    };
    let folders = each(&item.folders)?;
    let parts = item.members.iter().map(|m| each(&m.state.folders)).collect::<DbResult<_>>()?;
    (to.folders, to.parts) = (folders, parts);
    Ok(to)
}

/// How the files of an item come into the store.
#[derive(Clone, Copy)]
pub(super) enum Comes<'a> {
    Copied,
    /// Compared with the original afterwards.
    Verified,
    /// They are the library's already and only move, under the id given out for the item; `going` hears where the file of that number goes, before it does.
    Taken { uid: &'a str, going: &'a dyn Fn(usize, &str) -> DbResult<()> },
}

impl Comes<'_> {
    /// The file `n` of an item, which is its own at 0 and then those grouped into it.
    #[allow(clippy::too_many_arguments)]
    fn bring(self, db: &mut Db, paths: &LibraryPaths, n: usize, path: &std::path::Path, name: &str, folder: Option<i64>, style: SuffixStyle, thumb: Option<&TransferredThumb>) -> DbResult<AssetId> {
        let note = |rel: &str| match self {
            Comes::Taken { going, .. } => going(n, rel),
            _ => Ok(()),
        };
        let (src, promised) = match self {
            Comes::Copied => (Incoming::File(path), None),
            Comes::Verified => (Incoming::VerifiedFile(path), None),
            Comes::Taken { uid, .. } => (Incoming::Moved(path), Some(Promised { uid: (n == 0).then_some(uid), going: &note })),
        };
        import_one_inner(db, paths, src, name, folder, OnClash::Keep, style, None, thumb.map(IncomingThumb::Transferred), promised).map(|(id, _)| id)
    }
}

/// The pictures chosen for the files grouped into an item, read before anything of it is made.
fn part_thumbs(item: &TransferItem) -> DbResult<Vec<Option<TransferredThumb>>> {
    item.members.iter().map(|m| m.thumb.as_ref().map(|t| load_transferred_thumb(t).ok_or_else(|| format!("Couldn't read the thumbnail chosen for {}", m.name))).transpose()).collect()
}

/// Gives a grouped file the turn and the picture that came with it, where it has none here.
pub(super) fn look_of_part(db: &Db, paths: &LibraryPaths, id: AssetId, m: &TransferMember, thumb: Option<&TransferredThumb>) -> DbResult<()> {
    if m.rotation != 0 && db.rotation(id) == 0 {
        db.set_rotation(&[id], m.rotation)?;
    }
    let had = db.chosen_picture(paths, id)?.is_some();
    thumb.filter(|_| !had).map_or(Ok(()), |t| apply_transferred_thumb(db, paths, id, t))
}

/// The item and the files grouped into it brought into the store. One that stops halfway is taken back.
pub(super) fn copy_item(db: &mut Db, paths: &LibraryPaths, item: &TransferItem, to: &Home, comes: Comes, style: SuffixStyle) -> DbResult<AssetId> {
    let thumb = load_transferred_thumb(&item.meta);
    if item.meta["thumb_custom"] == true && thumb.is_none() {
        return Err("Couldn't read the thumbnail chosen for it".into());
    }
    let pictures = part_thumbs(item)?;
    let id = comes.bring(db, paths, 0, &item.path, &item.name, to.folders.first().copied(), style, thumb.as_ref())?;
    let mut made = vec![id];
    let rest = (|| {
        db.tx(|db| {
            apply_incoming(db, id, &item.meta)?;
            keep_views(db, id, &item.views)?;
            for &fid in to.folders.iter().skip(1) {
                db.add_to_folder(&[id], fid)?;
            }
            Ok(())
        })?;
        if item.members.is_empty() {
            return Ok(());
        }
        let actual_name: String = db.conn.query_row("SELECT name FROM assets WHERE id = ?", [id], |r| r.get(0)).map_err(|e| e.to_string())?;
        for (n, ((m, folders), picture)) in item.members.iter().zip(&to.parts).zip(&pictures).enumerate() {
            let want = match &m.suffix {
                Some(s) => format!("{}{s}", crate::core::grouping::companions::stem(&actual_name)),
                None => m.name.clone(),
            };
            let mid = comes.bring(db, paths, n + 1, &m.path, &want, None, style, None)?;
            made.push(mid);
            db.tx(|db| {
                look_of_part(db, paths, mid, m, picture.as_ref())?;
                db.group(id, mid, &m.role, &m.rule, m.suffix.as_deref(), m.cover)?;
                db.give_part(mid, &m.state, folders)?;
                // one split off later is as little to go back
                db.add_origins(mid, origins(&item.meta))?;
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
fn link_item(db: &mut Db, paths: &LibraryPaths, item: &TransferItem, to: &Home, scan: &ScanOptions) -> DbResult<AssetId> {
    let roots = db.roots()?;
    let known = known_file(db, &roots, &item.path).is_some();
    let thumb = load_transferred_thumb(&item.meta);
    if item.meta["thumb_custom"] == true && thumb.is_none() {
        return Err("Couldn't read the thumbnail chosen for it".into());
    }
    let pictures = part_thumbs(item)?;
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
    for &fid in &to.folders {
        db.add_to_folder(&[id], fid)?;
    }
    for ((m, folders), picture) in item.members.iter().zip(&to.parts).zip(&pictures) {
        let mid = link(db, &m.path, &m.name)?;
        look_of_part(db, paths, mid, m, picture.as_ref())?;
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

pub(super) fn ensure_folder_path(db: &Db, map: &mut FolderMap, path: &[String]) -> DbResult<Option<(i64, bool)>> {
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
