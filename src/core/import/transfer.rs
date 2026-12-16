//! Cross-library transfer of items and folder hierarchies with optional byte-verified copy.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::core::db::{Db, DbResult};
use crate::core::export::transfer_json;
use crate::core::import::{apply_incoming, apply_transferred_thumb, copies_in, folder_locations, import_one, import_one_with_transferred, is_thumb_image, load_transferred_thumb, Incoming};
use crate::core::library::edits;
use crate::core::library::paths::LibraryPaths;
use crate::core::model::{AssetId, Folder, PaletteColor};
use crate::core::scan::ScanOptions;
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
    #[serde(default)]
    pub how: String,
}

pub struct TransferReceived {
    pub ids: Vec<AssetId>,
    pub folders_made: usize,
    pub covers_changed: bool,
}

use crate::core::thumbs;

/// Build a transfer package for standalone items (no destination folders).
pub fn package_items(db: &Db, thumbs_dir: &Path, ids: &[AssetId], verify: bool, how: &str) -> Result<TransferPackage, Said> {
    let items = build_items(db, thumbs_dir, ids, None)?;
    Ok(TransferPackage { folders: Vec::new(), items, verify, how: how.to_string() })
}

/// Deduplicated root folder ids, all subtree folder ids, transferred item ids, and the transfer package.
pub struct FolderPlan {
    pub root_folders: Vec<i64>,
    pub subtree_folders: Vec<i64>,
    pub item_ids: Vec<AssetId>,
    pub package: TransferPackage,
}

/// Build a transfer package for `folder_ids`, including all subfolders (even empty ones) and their non-deleted items.
/// Nested selections are collapsed so a subfolder selected alongside its ancestor stays nested beneath it.
pub fn package_folders(db: &Db, thumbs_dir: &Path, folder_ids: &[i64], verify: bool, how: &str) -> Result<FolderPlan, Said> {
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
    let path_by_folder: HashMap<i64, Vec<String>> = ordered.iter().cloned().collect();
    let covers = db.folder_covers_custom(&subtree_folders).map_err(Said::from)?;

    let mut folders = Vec::with_capacity(ordered.len());
    for (fid, path) in &ordered {
        let f = by_id[fid];
        let (cover_path, cover_palette) = match covers.get(fid) {
            Some((uid, ver, pal)) => {
                let p = thumbs::thumb_path(thumbs_dir, uid, *ver);
                if p.is_file() { (Some(p), pal.clone()) } else { (None, Vec::new()) }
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

    let items = build_items(db, thumbs_dir, &item_ids, Some(&item_folders))?;
    Ok(FolderPlan {
        root_folders,
        subtree_folders,
        item_ids,
        package: TransferPackage { folders, items, verify, how: how.to_string() },
    })
}

fn build_items(db: &Db, thumbs_dir: &Path, ids: &[AssetId], folders_map: Option<&HashMap<AssetId, Vec<Vec<String>>>>) -> Result<Vec<TransferItem>, Said> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let list = db.assets(ids).map_err(Said::from)?;
    let metas = transfer_json(db, Some(thumbs_dir), &list);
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
            members.push(TransferMember { path: mp, name: p.name, role: p.role, rule: p.rule, suffix: p.suffix, cover: p.cover });
        }
        let folders = folders_map.and_then(|m| m.get(&a.id).cloned()).unwrap_or_default();
        out.push(TransferItem { path, name: a.name, meta, folders, members });
    }
    Ok(out)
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
                        if edits::set_folder_cover(db, &paths.thumbs, id, &bytes, pal).is_ok() {
                            covers_changed = true;
                        }
                    }
                }
            }
        }
    }

    let locations = folder_locations(db)?;
    let total = pkg.items.len();
    let mut ids = Vec::with_capacity(total);

    for (idx, item) in pkg.items.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Transfer cancelled".into());
        }
        let mut folder_ids = Vec::with_capacity(item.folders.len());
        for path in &item.folders {
            if let Some((fid, created)) = ensure_folder_path(db, &mut folder_map, path)? {
                if created {
                    folders_made += 1;
                }
                if !folder_ids.contains(&fid) {
                    folder_ids.push(fid);
                }
            }
        }
        let primary_folder = folder_ids.first().copied();
        let as_copy = copies_in(&item.path, false, &locations);
        let thumb = load_transferred_thumb(&item.meta);

        let id = if as_copy {
            let incoming = if pkg.verify { Incoming::VerifiedFile(&item.path) } else { Incoming::File(&item.path) };
            let (id, _) = import_one_with_transferred(db, paths, incoming, &item.name, primary_folder, OnClash::Keep, style, None, thumb.as_ref())?;
            db.tx(|db| {
                apply_incoming(db, id, &item.meta)?;
                for &fid in folder_ids.iter().skip(1) {
                    db.add_to_folder(&[id], fid)?;
                }
                Ok(())
            })?;
            if !item.members.is_empty() {
                let actual_name: String = db.conn.query_row("SELECT name FROM assets WHERE id = ?", [id], |r| r.get(0)).map_err(|e| e.to_string())?;
                for m in &item.members {
                    let want = match &m.suffix {
                        Some(s) => format!("{}{s}", crate::core::grouping::companions::stem(&actual_name)),
                        None => m.name.clone(),
                    };
                    let m_in = if pkg.verify { Incoming::VerifiedFile(&m.path) } else { Incoming::File(&m.path) };
                    let (mid, _) = import_one(db, paths, m_in, &want, None, OnClash::Keep, style, None)?;
                    db.group(id, mid, &m.role, &m.rule, m.suffix.as_deref(), m.cover)?;
                }
            }
            id
        } else {
            let added = crate::core::scan::add_loose_files(db, std::slice::from_ref(&item.path), &scan.companions)?;
            let Some(&id) = added.first() else {
                return Err(format!("Couldn't link {} into the destination library", item.name));
            };
            db.tx(|db| {
                apply_incoming(db, id, &item.meta)?;
                if let Some(t) = &thumb {
                    apply_transferred_thumb(db, &paths.thumbs, id, t)?;
                }
                for &fid in &folder_ids {
                    db.add_to_folder(&[id], fid)?;
                }
                Ok(())
            })?;
            id
        };
        ids.push(id);
        progress(idx + 1, total, &item.name);
    }

    Ok(TransferReceived { ids, folders_made, covers_changed })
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
