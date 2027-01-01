//! Groups settled: marked not duplicates, or one item kept and the others put away.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use rusqlite::{params, OptionalExtension};
use crate::core::db::{Db, DbResult};
use crate::core::library::{changes::Changed, changes::Parts};
use crate::core::model::AssetId;
use crate::core::duplicates::pair;
use crate::core::system::filesystem;

/// Marks every pair among `ids` as not duplicates; answers how many pairs were new.
pub fn ignore(db: &Db, ids: &[AssetId]) -> DbResult<usize> {
    let mut st = db.conn.prepare_cached("INSERT OR IGNORE INTO dup_ignored(a, b) VALUES (?, ?)").map_err(|e| e.to_string())?;
    let mut n = 0;
    for x in 0..ids.len() {
        for y in x + 1..ids.len() {
            if ids[x] != ids[y] {
                let (a, b) = pair(ids[x], ids[y]);
                n += st.execute(params![a, b]).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(n)
}

/// Takes back pairs marked as not duplicates: those with any of `ids`, only those `between` them, or all; answers how many.
pub fn unignore(db: &Db, ids: Option<&[AssetId]>, between: bool) -> DbResult<usize> {
    match ids {
        None => db.conn.execute("DELETE FROM dup_ignored", []).map_err(|e| e.to_string()),
        Some(ids) if between => {
            let list = serde_json::json!(ids).to_string();
            db.conn.execute("DELETE FROM dup_ignored WHERE a IN (SELECT value FROM json_each(?1)) AND b IN (SELECT value FROM json_each(?1))", [list]).map_err(|e| e.to_string())
        }
        Some(ids) => {
            let mut st = db.conn.prepare_cached("DELETE FROM dup_ignored WHERE a = ?1 OR b = ?1").map_err(|e| e.to_string())?;
            let mut n = 0;
            for id in ids {
                n += st.execute([id]).map_err(|e| e.to_string())?;
            }
            Ok(n)
        }
    }
}

/// One group to settle: the item kept and the copies removed.
#[derive(Clone, Debug)]
pub struct Settle {
    pub keep: AssetId,
    pub remove: Vec<AssetId>,
    /// The items compared byte by byte, with their files as they were then.
    pub compared: Vec<(AssetId, Vec<ItemFile>)>,
}

/// Why an item of a settled group was left as it was.
pub type Skipped = Vec<(AssetId, String)>;

const CHANGED: &str = "It changed since the search";

/// A file of an item as it is on disk: the item's own (no role) or one grouped into it.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemFile {
    id: AssetId,
    role: Option<String>,
    path: PathBuf,
    size: u64,
    mtime: Option<i64>,
    key: Option<String>,
}

/// An item's files now; `None` when one isn't there.
fn files_of(db: &Db, item: AssetId) -> DbResult<Option<Vec<ItemFile>>> {
    let parts = db.members_of(item)?;
    let mut out = Vec::with_capacity(parts.len() + 1);
    for (id, role) in std::iter::once((item, None)).chain(parts.into_iter().map(|p| (p.id, Some(p.role)))) {
        let Some((path, st)) = db.abs_path(id).and_then(|p| filesystem::stat(&p).ok().map(|st| (p, st))) else { return Ok(None) };
        out.push(ItemFile { id, role, path, size: st.size, mtime: st.mtime, key: st.file_key });
    }
    Ok(Some(out))
}

/// Full hashes read once for each file of a group.
#[derive(Default)]
struct Hashes(HashMap<PathBuf, Option<String>>);

impl Hashes {
    /// What tells an item's files apart: role and content, in any order. `None` when one can't be read.
    fn of(&mut self, files: &[ItemFile]) -> Option<Vec<(Option<String>, String)>> {
        let mut out = Vec::with_capacity(files.len());
        for f in files {
            out.push((f.role.clone(), self.0.entry(f.path.clone()).or_insert_with(|| filesystem::content_hash(&f.path).ok()).clone()?));
        }
        out.sort();
        Some(out)
    }
}

/// The rows and files `check` compares, read before it so no connection is held while the files are.
pub struct Group {
    keep: AssetId,
    remove: Vec<AssetId>,
    identical: Vec<AssetId>,
    rows: HashMap<AssetId, crate::core::model::Asset>,
    files: HashMap<AssetId, Vec<ItemFile>>,
}

pub fn gather(db: &Db, keep: AssetId, remove: &[AssetId], identical: &[AssetId]) -> DbResult<Group> {
    let all: Vec<AssetId> = std::iter::once(keep).chain(remove.iter().copied()).collect();
    let rows = db.assets(&all)?.into_iter().map(|a| (a.id, a)).collect();
    let mut files = HashMap::new();
    for id in std::iter::once(&keep).chain(identical) {
        if let Some(f) = files_of(db, *id)? {
            files.insert(*id, f);
        }
    }
    Ok(Group { keep, remove: remove.to_vec(), identical: identical.to_vec(), rows, files })
}

/// Checks a group against the files as they are now, before anything is written: the kept item exists, isn't in the trash and has its file; the removed ones exist; those said to be identical still hold the bytes of the kept item's every file, read in full.
pub fn check(g: &Group) -> (Option<Settle>, Skipped) {
    let keep = g.keep;
    let mut skipped = Vec::new();
    let Some(k) = g.rows.get(&keep) else { return (None, vec![(keep, "It's no longer in the library".into())]) };
    if k.deleted || k.part_of.is_some() {
        return (None, vec![(keep, "It's in the trash".into())]);
    }
    if k.status != crate::core::model::Availability::Ok {
        return (None, vec![(keep, "Its file is missing or offline".into())]);
    }
    let mut hashes = Hashes::default();
    let mut identical = |id: &AssetId| {
        let (Some(a), Some(b)) = (g.files.get(&keep), g.files.get(id)) else { return false };
        let shape = |f: &[ItemFile]| {
            let mut v: Vec<(Option<String>, u64)> = f.iter().map(|f| (f.role.clone(), f.size)).collect();
            v.sort();
            v
        };
        shape(a) == shape(b) && hashes.of(a).is_some_and(|x| hashes.of(b).is_some_and(|y| x == y))
    };
    let mut out = Vec::new();
    let mut compared = Vec::new();
    for id in &g.remove {
        if *id == keep || out.contains(id) {
            continue;
        }
        match g.rows.get(id) {
            None => skipped.push((*id, "It's no longer in the library".into())),
            Some(a) if a.deleted => skipped.push((*id, "It's in the trash already".into())),
            Some(a) if a.part_of.is_some() => skipped.push((*id, "It's a file of another item now".into())),
            Some(_) if g.identical.contains(id) => {
                if identical(id) {
                    compared.extend(g.files.get(id).map(|f| (*id, f.clone())));
                    out.push(*id);
                } else {
                    skipped.push((*id, CHANGED.into()));
                }
            }
            Some(_) => out.push(*id),
        }
    }
    if !compared.is_empty() {
        compared.extend(g.files.get(&keep).map(|f| (keep, f.clone())));
    }
    ((!out.is_empty()).then_some(Settle { keep, remove: out, compared }), skipped)
}

/// Settles groups in the writer: with `combine`, each kept item takes its copies' tags, folders, best rating, favorite and explicit marks, notes, source address and user fields it hasn't any of; with `rename`, a kept managed copy with a collision suffix takes the exact unsuffixed name of a removed copy; then the copies go to the trash. Answers how many were moved to the trash, and the compared copies left because a file of theirs or of the kept item changed since.
pub fn settle(db: &Db, groups: &[Settle], combine: bool, rename: bool) -> DbResult<((usize, Skipped), Changed)> {
    let before = db.list_sizes()?;
    let mut kept = Vec::new();
    let mut gone = Vec::new();
    let mut skipped: Skipped = Vec::new();
    for g in groups {
        // checked again here, where nothing else can change them in between
        let alive: HashSet<AssetId> = db.conn.prepare_cached("SELECT id FROM assets WHERE id = ? AND deleted = 0 AND part_of IS NULL").map_err(|e| e.to_string()).and_then(|mut st| {
            let mut s = HashSet::new();
            for id in std::iter::once(&g.keep).chain(g.remove.iter()) {
                if st.query_row([id], |r| r.get::<_, AssetId>(0)).optional().map_err(|e| e.to_string())?.is_some() {
                    s.insert(*id);
                }
            }
            Ok(s)
        })?;
        if !alive.contains(&g.keep) {
            skipped.push((g.keep, "It's no longer in the library".into()));
            continue;
        }
        let mut changed: HashSet<AssetId> = HashSet::new();
        for (id, then) in &g.compared {
            if files_of(db, *id)?.as_ref() != Some(then) {
                changed.insert(*id);
            }
        }
        if changed.contains(&g.keep) {
            changed.extend(g.compared.iter().map(|c| c.0));
        }
        skipped.extend(g.remove.iter().filter(|i| changed.contains(i)).map(|i| (*i, CHANGED.to_string())));
        let remove: Vec<AssetId> = g.remove.iter().copied().filter(|i| alive.contains(i) && *i != g.keep && !changed.contains(i)).collect();
        if remove.is_empty() {
            continue;
        }
        let target_name = if rename && db.in_store(g.keep) {
            let keep_name = db.asset(g.keep)?.map(|a| a.name);
            let removed_names: Vec<String> = db.assets(&remove)?.into_iter().map(|a| a.name).collect();
            keep_name.and_then(|name| clean_suffix_target(&name, &removed_names))
        } else {
            None
        };
        if combine {
            combine_into(db, g.keep, &remove)?;
        }
        db.set_deleted(&remove, true)?;
        if let Some(target) = target_name {
            let _ = db.rename_item(g.keep, &target);
        }
        kept.push(g.keep);
        gone.extend(remove);
    }
    let n = gone.len();
    Ok(((n, skipped), Changed::items(&kept).and(Changed::removed(&gone, false)).with(crate::core::library::edits::new_lists(db, before)? | Parts::TAGS | Parts::FOLDERS | Parts::SIDEBAR)))
}

/// If `keep_name` ends with a copy suffix (` (2)`, ` #2`, ` - 2`, `_2`) whose stripped name matches a removed copy, returns that removed copy's filename.
fn clean_suffix_target(keep_name: &str, removed_names: &[String]) -> Option<String> {
    let (stem, ext) = match keep_name.rfind('.') {
        Some(i) if i > 0 && i + 1 < keep_name.len() => (&keep_name[..i], Some(&keep_name[i..])),
        _ => (keep_name, None),
    };
    let base = strip_copy_suffix(stem)?;
    let want = match ext {
        Some(e) => format!("{base}{e}"),
        None => base.to_string(),
    };
    removed_names.iter().find(|n| n.eq_ignore_ascii_case(&want)).cloned()
}

fn strip_copy_suffix(stem: &str) -> Option<&str> {
    if let Some(inner) = stem.strip_suffix(')') {
        if let Some((head, digits)) = inner.rsplit_once(" (") {
            if !head.is_empty() && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(head);
            }
        }
    }
    for sep in [" #", " - ", "_"] {
        if let Some((head, digits)) = stem.rsplit_once(sep) {
            if !head.is_empty() && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(head);
            }
        }
    }
    None
}

/// What the removed copies had that the kept item takes: no value of its own is replaced.
fn combine_into(db: &Db, keep: AssetId, from: &[AssetId]) -> DbResult<()> {
    let k = db.asset(keep)?.ok_or("The kept item is gone")?;
    let mut tags: Vec<String> = Vec::new();
    let mut folders: Vec<i64> = Vec::new();
    let mut rating = k.rating;
    let mut notes = k.annotation.clone();
    let mut url = k.source_url.clone();
    let (mut favorite, mut explicit) = (k.favorite, k.explicit);
    let mine: HashSet<i64> = db.asset_folders(keep)?.into_iter().map(|f| f.id).collect();
    for id in from {
        let Some(a) = db.asset(*id)? else { continue };
        tags.extend(db.asset_tags(*id)?.into_iter().map(|t| t.name));
        folders.extend(db.asset_folders(*id)?.into_iter().map(|f| f.id).filter(|f| !mine.contains(f)));
        rating = rating.max(a.rating);
        favorite |= a.favorite;
        explicit |= a.explicit;
        let note = a.annotation.trim();
        if !note.is_empty() && !notes.contains(note) {
            notes = if notes.trim().is_empty() { note.to_string() } else { format!("{}\n\n{note}", notes.trim_end()) };
        }
        if url.is_empty() && !a.source_url.is_empty() {
            url = a.source_url.clone();
        }
        db.fill_user_fields(keep, *id)?;
    }
    tags.sort();
    tags.dedup();
    if !tags.is_empty() {
        db.add_tags_raw(&[keep], &tags)?;
    }
    folders.sort_unstable();
    folders.dedup();
    for f in folders {
        db.add_to_folder(&[keep], f)?;
    }
    if favorite != k.favorite {
        db.set_favorite(&[keep], true)?;
    }
    if explicit != k.explicit {
        db.set_explicit(&[keep], true)?;
    }
    if rating != k.rating || notes != k.annotation || url != k.source_url {
        db.set_merged_meta(keep, rating, &notes, &url)?;
    }
    db.refresh_fts(&[keep])
}
