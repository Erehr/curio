//! Changes made in the managed store (`files/`) outside Curio: Explorer renames, moves and deletes, files dropped in by hand, and editors that save by replacing a file.
//!
//! Files are matched to placements by filesystem identity. A file moved or renamed takes its placement, folder membership and (renamed) item name along; a directory moved or renamed takes its library folder along; a deleted file leaves its folder, or marks its item missing when it was the item's last; a new file joins the folder of its directory; a placement whose file was replaced makes the item's other placements links to the new file.
//! The links of an item indexed in place are views of its location file: renaming one doesn't rename the item, deleting one only takes the item out of that folder, and a replaced one is settled by the store's next pass over the item.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::core::db::{fold_path, Db, DbResult};
use crate::core::system::filesystem;
use crate::core::import::managed_root;
use crate::core::library::paths::LibraryPaths;
use crate::core::system::logging;
use crate::core::model::{AssetId, Availability, Placement};
use crate::core::store::{self, TRASH_DIR};

/// A new file younger than this may still be being written; it is looked at again later.
pub const SETTLE_MS: i64 = 2000;

#[derive(Clone, Debug)]
struct OnDisk {
    key: Option<String>,
    size: i64,
    mtime: Option<i64>,
}

#[derive(Debug, Default)]
pub struct Reconciled {
    /// Items whose files, folders, name or availability changed.
    pub changed: Vec<AssetId>,
    /// Items made for files dropped in by hand.
    pub adopted: Vec<AssetId>,
    /// New files still being written: look at these again in a moment.
    pub unsettled: Vec<PathBuf>,
    pub problems: Vec<String>,
}

impl Reconciled {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.adopted.is_empty()
    }
}

fn parent_of(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

fn base_of(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(_, n)| n).unwrap_or(rel)
}

fn in_trash(rel: &str) -> bool {
    rel == TRASH_DIR || rel.starts_with(&format!("{TRASH_DIR}/"))
}

fn rel_of(paths: &LibraryPaths, p: &Path) -> Option<String> {
    p.strip_prefix(&paths.managed).ok().map(filesystem::rel_to_db).filter(|r| !r.is_empty())
}

/// Whether an error says that something isn't there, rather than that it couldn't be looked at.
fn is_absent(e: Option<&std::io::Error>) -> bool {
    e.is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Files under `dir` (store-relative, `""` = all of it), our own temporaries and hidden entries left out; `.trash` is walked too. `unread` takes what couldn't be read, which says nothing about the files there.
fn walk(paths: &LibraryPaths, dir: &str, out: &mut HashMap<String, OnDisk>, unread: &mut Vec<String>) {
    let start = store::abs(paths, dir);
    let walker = walkdir::WalkDir::new(&start).follow_links(false).into_iter().filter_entry(|e| {
        let name = e.file_name().to_string_lossy();
        e.depth() == 0 || name == TRASH_DIR || !filesystem::is_ignored_name(&name)
    });
    let mut trail = filesystem::WalkTrail::default();
    for e in walker {
        let e = match e {
            Ok(e) => e,
            Err(e) => {
                if !is_absent(e.io_error()) {
                    let sub = trail.unread(&e);
                    unread.push(if sub.is_empty() { dir.to_string() } else { store::join(dir, &sub) });
                }
                continue;
            }
        };
        if e.file_type().is_dir() {
            trail.enter(&e);
        }
        if !e.file_type().is_file() || filesystem::is_temp_name(&e.file_name().to_string_lossy()) {
            continue;
        }
        let Some(rel) = rel_of(paths, e.path()) else { continue };
        match filesystem::stat(e.path()) {
            Ok(st) => {
                out.insert(rel, OnDisk { key: st.file_key, size: st.size as i64, mtime: st.mtime });
            }
            Err(e) if is_absent(Some(&e)) => {}
            Err(_) => unread.push(rel),
        }
    }
}

/// Bring the index in line with what is in `files/`. `only` limits the look to these changed paths (from filesystem notifications); `None` looks at everything (at open, after lost notifications).
pub fn reconcile(db: &mut Db, paths: &LibraryPaths, only: Option<&[PathBuf]>, links: bool, now: i64) -> DbResult<Reconciled> {
    let mut out = Reconciled::default();
    let unknown = store::recovery::unknown_pending(db);
    if !unknown.is_empty() {
        logging::warn(&format!("outside-change handling paused: pending file operations from a newer Curio ({})", unknown.join(", ")));
        return Ok(out);
    }
    // finish interrupted store operations first, so their half-done files aren't taken for outside changes
    out.changed.extend(store::recovery::recover(db, paths));
    let root = managed_root(db, paths)?;
    let mut disk: HashMap<String, OnDisk> = HashMap::new();
    let mut unread: Vec<String> = Vec::new();
    let full_scan = only.is_none();
    let mut known: Vec<Placement> = match only {
        None => {
            walk(paths, "", &mut disk, &mut unread);
            db.placements()?
        }
        Some(changed) => {
            let mut scope: Vec<String> = vec![];
            for p in changed {
                let Some(rel) = rel_of(paths, p) else { continue };
                // as `walk` leaves them out; a path the library knows is looked at whatever its name
                if filesystem::is_temp_name(base_of(&rel)) || rel.split('/').any(|n| n != TRASH_DIR && filesystem::is_ignored_name(n)) && db.placement_at(&rel).is_none() {
                    continue;
                }
                // where names ignore case, as on any drive without links, the name something had before only its case changed still leads to it
                if (filesystem::IGNORES_CASE || !links) && store::disk::name_on_disk(p).is_some_and(|n| n != base_of(&rel)) {
                    scope.push(rel);
                    continue;
                }
                match std::fs::symlink_metadata(p) {
                    Ok(m) if m.file_type().is_symlink() => continue,
                    Ok(m) if m.is_dir() => walk(paths, &rel, &mut disk, &mut unread),
                    Ok(_) => {
                        if let Ok(st) = filesystem::stat(p) {
                            disk.insert(rel.clone(), OnDisk { key: st.file_key, size: st.size as i64, mtime: st.mtime });
                        }
                    }
                    Err(e) if is_absent(Some(&e)) => {}
                    Err(_) => unread.push(rel.clone()),
                }
                scope.push(rel);
            }
            if scope.is_empty() {
                return Ok(out);
            }
            scope.extend(disk.keys().cloned());
            db.placements_matching(&scope)?
        }
    };
    if !unread.is_empty() {
        logging::warn(&format!("{} place(s) in the library's folder couldn't be read, so their files stay as they were: {}", unread.len(), if unread[0].is_empty() { "all of it" } else { &unread[0] }));
    }
    known.retain(|p| !filesystem::is_under(&p.rel_path, &unread));
    if known.iter().any(|p| !disk.contains_key(&p.rel_path)) {
        if follow_folder_moves(db, paths, &known, &disk, &mut out)? {
            known = if full_scan { db.placements()? } else { known.iter().filter_map(|p| db.placement(p.id)).collect() };
            known.retain(|p| !filesystem::is_under(&p.rel_path, &unread));
        }
    }
    follow_files(db, paths, root, known, full_scan, &mut disk, links, now, &mut out)?;
    out.changed.sort();
    out.changed.dedup();
    Ok(out)
}

/// A library folder whose directory is gone while its files turn up, by identity and with the same layout, under one other directory: the folder moved or was renamed there.
fn follow_folder_moves(db: &mut Db, paths: &LibraryPaths, known: &[Placement], disk: &HashMap<String, OnDisk>, out: &mut Reconciled) -> DbResult<bool> {
    let mut moved_any = false;
    // links of one item share an identity, so one key can have several paths
    let mut by_key: HashMap<&str, Vec<&str>> = HashMap::new();
    for (r, d) in disk {
        if let Some(k) = d.key.as_deref() {
            by_key.entry(k).or_default().push(r.as_str());
        }
    }
    let mut folders: Vec<(i64, String)> = {
        let mut st = db.conn.prepare("SELECT id, dir FROM folders WHERE dir IS NOT NULL").map_err(|e| e.to_string())?;
        let q = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
        q.filter_map(|r| r.ok()).collect()
    };
    // parents first: moving one takes its subfolders along
    folders.sort_by_key(|(_, d): &(i64, String)| d.matches('/').count());
    let mut current: Vec<Placement> = known.to_vec();
    for (fid, _) in folders {
        let Some(dir) = db.conn.query_row("SELECT dir FROM folders WHERE id = ?", [fid], |r| r.get::<_, Option<String>>(0)).ok().flatten() else { continue };
        let abs_dir = store::abs(paths, &dir);
        if abs_dir.exists() && store::disk::name_on_disk(&abs_dir).as_deref() == Some(base_of(&dir)) {
            continue;
        }
        let prefix = format!("{dir}/");
        let mut target: Option<String> = None;
        let mut agree = true;
        for p in current.iter().filter(|p| p.rel_path.starts_with(&prefix) && !disk.contains_key(&p.rel_path)) {
            let Some(key) = fsys_key_of(db, p.asset_id) else { continue };
            let Some(found) = by_key.get(key.as_str()) else { continue };
            let tail = &p.rel_path[prefix.len()..];
            let Some(new_dir) = found.iter().find_map(|f| f.strip_suffix(tail).and_then(|d| d.strip_suffix('/'))) else {
                agree = false;
                break;
            };
            match &target {
                None => target = Some(new_dir.to_string()),
                Some(t) if t == new_dir => {}
                Some(_) => {
                    agree = false;
                    break;
                }
            }
        }
        let Some(to) = target.filter(|t| agree && !in_trash(t) && t != &dir) else { continue };
        let taken: bool = db.conn.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE id <> ?1 AND dir IS NOT NULL AND fold_path(dir) = ?2)", rusqlite::params![fid, fold_path(&to)], |r| r.get(0)).unwrap_or(false);
        if taken {
            continue;
        }
        let parent = match to.rsplit_once('/') {
            Some((up, _)) => Some(store::folder_for_dir(db, up)?),
            None => None,
        };
        let name: String = db.conn.query_row("SELECT name FROM folders WHERE id = ?", [fid], |r| r.get(0)).map_err(|e| e.to_string())?;
        let new_name = if store::is_variant(base_of(&to), &store::clean_name(&name, true)) { name } else { base_of(&to).to_string() };
        let moved: Vec<AssetId> = current.iter().filter(|p| p.rel_path.starts_with(&prefix)).map(|p| p.asset_id).collect();
        db.tx(|db| {
            db.move_placement_dir(&dir, &to)?;
            db.move_folder_dirs(&dir, &to)?;
            db.conn.execute("UPDATE folders SET name = ?, parent_id = ? WHERE id = ?", rusqlite::params![new_name, parent, fid]).map_err(|e| e.to_string())?;
            Ok(())
        })?;
        for p in &mut current {
            if let Some(rest) = p.rel_path.strip_prefix(&prefix) {
                p.rel_path = format!("{to}/{rest}");
            }
        }
        moved_any = true;
        logging::info(&format!("the folder {dir} was moved to {to} outside Curio; the library folder follows"));
        out.changed.extend(moved);
    }
    Ok(moved_any)
}

/// The identity recorded for an item's data (the same for all its linked placements).
fn fsys_key_of(db: &Db, asset: AssetId) -> Option<String> {
    db.conn.query_row("SELECT file_key FROM assets WHERE id = ?", [asset], |r| r.get::<_, Option<String>>(0)).ok().flatten()
}

fn folder_of_dir(db: &Db, dir: &str) -> DbResult<Option<i64>> {
    if dir.is_empty() {
        return Ok(None);
    }
    store::folder_for_dir(db, dir).map(Some)
}

/// Point placement `p` at `rel` and move its item's membership from the old folder to the one of `rel`'s directory. A file renamed outside renames its item.
fn move_to(db: &mut Db, p: &Placement, rel: &str, d: &OnDisk) -> DbResult<()> {
    if is_member(db, p.asset_id) {
        return member_moved(db, p, rel, d);
    }
    let folder = folder_of_dir(db, parent_of(rel))?;
    let (name, primary_rel): (String, String) = db.conn.query_row("SELECT name, rel_path FROM assets WHERE id = ?", [p.asset_id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
    let indexed = !db.in_store(p.asset_id);
    let primary = fold_path(&p.rel_path) == fold_path(&primary_rel);
    let renamed = if primary { base_of(rel) != name } else { !store::is_variant(base_of(rel), &store::clean_name(&name, false)) };
    db.tx(|db| {
        let clash = folder.is_some() && folder != p.folder_id && db.placements_of(p.asset_id)?.iter().any(|o| o.folder_id == folder);
        // a second entry of the item in a folder that already has one: the store removes the extra link
        let record = if clash { None } else { folder };
        db.move_placement(p.id, record, rel)?;
        if !clash && p.folder_id != folder {
            if let Some(old) = p.folder_id {
                db.remove_from_folder(&[p.asset_id], old)?;
            }
            if let Some(new) = folder {
                db.add_to_folder(&[p.asset_id], new)?;
            }
        }
        if indexed {
            // the link takes the item's name again
            return db.mark_store_dirty(&[p.asset_id]);
        }
        if renamed && !clash {
            db.set_file_name(p.asset_id, base_of(rel))?;
        }
        db.conn.execute("UPDATE assets SET status = 0, file_key = COALESCE(?, file_key) WHERE id = ?", rusqlite::params![d.key, p.asset_id]).map_err(|e| e.to_string())?;
        Ok(())
    })
}

fn is_member(db: &Db, asset: AssetId) -> bool {
    db.conn.query_row("SELECT part_of IS NOT NULL FROM assets WHERE id = ?", [asset], |r| r.get(0)).unwrap_or(false)
}

/// A grouped file's entry moved or renamed outside: it keeps the entry, and the store's next pass puts it back beside its item under its name. Its item's folders and its own name stay.
fn member_moved(db: &mut Db, p: &Placement, rel: &str, d: &OnDisk) -> DbResult<()> {
    let folder = p.folder_id.filter(|_| parent_of(rel) == parent_of(&p.rel_path));
    db.tx(|db| {
        db.move_placement(p.id, folder, rel)?;
        db.conn.execute("UPDATE assets SET status = 0, file_key = COALESCE(?, file_key) WHERE id = ?", rusqlite::params![d.key, p.asset_id]).map_err(|e| e.to_string())?;
        db.mark_store_dirty(&[p.asset_id])
    })
}

struct AssetSnap {
    rel_path: String,
    size: i64,
    mtime: Option<i64>,
    status: Availability,
    file_key: Option<String>,
    in_store: bool,
}

fn asset_snap_row(r: &rusqlite::Row) -> rusqlite::Result<(AssetId, AssetSnap)> {
    Ok((
        r.get(0)?,
        AssetSnap {
            rel_path: r.get(1)?,
            size: r.get(2)?,
            mtime: r.get(3)?,
            status: Availability::from_i64(r.get(4)?),
            file_key: r.get(5)?,
            in_store: r.get::<_, i64>(6)? != 0,
        },
    ))
}

#[allow(clippy::too_many_arguments)]
fn follow_files(db: &mut Db, paths: &LibraryPaths, root: i64, mut known: Vec<Placement>, full_scan: bool, disk: &mut HashMap<String, OnDisk>, links: bool, now: i64, out: &mut Reconciled) -> DbResult<()> {
    // an interrupted relink left the new link beside its place
    for p in &known {
        if !disk.contains_key(&p.rel_path) {
            let tmp = PathBuf::from(format!("{}.relinking", store::abs(paths, &p.rel_path).display()));
            if tmp.exists() && std::fs::rename(&tmp, store::abs(paths, &p.rel_path)).is_ok() {
                if let Ok(st) = filesystem::stat(&store::abs(paths, &p.rel_path)) {
                    disk.insert(p.rel_path.clone(), OnDisk { key: st.file_key, size: st.size as i64, mtime: st.mtime });
                }
            }
        }
    }
    let exact_known: HashSet<String> = known.iter().map(|p| p.rel_path.clone()).collect();
    let missing: Vec<Placement> = known.iter().filter(|p| !disk.contains_key(&p.rel_path)).cloned().collect();
    let mut fresh: HashMap<String, OnDisk> = disk.iter().filter(|(r, _)| !exact_known.contains(r.as_str())).map(|(r, d)| (r.clone(), d.clone())).collect();
    let mut placements_mutated = false;
    // moved or renamed: the same file under another name
    let mut gone = vec![];
    for p in missing {
        let key = fsys_key_of(db, p.asset_id);
        let by_key = key.as_deref().and_then(|k| fresh.iter().find(|(r, d)| d.key.as_deref() == Some(k) && !in_trash(r)).map(|(r, _)| r.clone()));
        // written in another case on a drive that ignores it: this very entry, whatever its identity
        let found = by_key.or_else(|| {
            let at = Some(store::abs(paths, &p.rel_path)).filter(|at| store::disk::exists(at))?;
            let rel = store::join(parent_of(&p.rel_path), &store::disk::name_on_disk(&at)?);
            fresh.contains_key(&rel).then_some(rel)
        });
        match found {
            Some(rel) => {
                let d = fresh.remove(&rel).unwrap();
                move_to(db, &p, &rel, &d)?;
                placements_mutated = true;
                out.changed.push(p.asset_id);
            }
            None => gone.push(p),
        }
    }
    // deleted: the item leaves that folder (a link in the trash: that trashed entry is gone), or is missing when no file of it is left
    for p in gone {
        // looked at once more: a drive or share that was away for a moment lists nothing either
        let at = store::abs(paths, &p.rel_path);
        let there = std::fs::symlink_metadata(&at);
        if !is_absent(there.as_ref().err()) && store::disk::name_on_disk(&at).is_none_or(|n| n == base_of(&p.rel_path)) {
            continue;
        }
        let others_here = !db.in_store(p.asset_id) || db.placements_of(p.asset_id)?.into_iter().any(|o| o.id != p.id && store::abs(paths, &o.rel_path).exists());
        if others_here && is_member(db, p.asset_id) {
            // a grouped file's entry: forgotten, and made again beside its item's by the next pass
            db.tx(|db| {
                db.remove_placement(p.id)?;
                db.mark_store_dirty(&[p.asset_id])
            })?;
            placements_mutated = true;
        } else if others_here {
            db.tx(|db| {
                db.remove_placement(p.id)?;
                match p.folder_id {
                    Some(f) if in_trash(&p.rel_path) => {
                        db.conn.execute("DELETE FROM trashed_entries WHERE asset_id = ? AND folder_id = ?", [p.asset_id, f]).map_err(|e| e.to_string())?;
                    }
                    Some(f) => db.remove_from_folder(&[p.asset_id], f)?,
                    None => {}
                }
                Ok(())
            })?;
            placements_mutated = true;
        } else {
            db.set_status(&[p.asset_id], Availability::Missing)?;
        }
        out.changed.push(p.asset_id);
    }
    // new: a missing item come back (restored from the Recycle Bin), or a file dropped in by hand
    if !fresh.is_empty() {
        let present_keys: HashSet<String> = db
            .conn
            .prepare("SELECT file_key FROM assets a WHERE status = 0 AND file_key IS NOT NULL AND (root_id = ? OR EXISTS (SELECT 1 FROM placements p WHERE p.asset_id = a.id))")
            .and_then(|mut st| st.query_map([root], |r| r.get::<_, String>(0)).map(|q| q.filter_map(|r| r.ok()).collect()))
            .map_err(|e| e.to_string())?;
        // read after the placements: a purge forgets its rows and records its recycles in one transaction
        let recycling = db.recycling(root)?;
        let mut fresh: Vec<(String, OnDisk)> = fresh.into_iter().collect();
        fresh.sort_by(|a, b| a.0.cmp(&b.0));
        for (rel, d) in fresh {
            if in_trash(&rel) || recycling.contains_key(&rel) {
                continue;
            }
            let abs = store::abs(paths, &rel);
            if d.key.as_deref().is_some_and(|k| present_keys.contains(k)) {
                // another entry of an item already here (a link made by hand): left alone, listed as a stray
                continue;
            }
            if d.mtime.is_some_and(|m| now - m < SETTLE_MS) || !crate::core::import::auto_import::free_to_read(&abs) {
                out.unsettled.push(abs);
                continue;
            }
            let qh = filesystem::quick_hash(&abs, d.size as u64).ok();
            let back = db.find_move_candidate(d.key.as_deref(), qh.as_deref(), d.size).filter(|id| db.asset(*id).ok().flatten().is_some_and(|a| a.root_id == root));
            if let Some(id) = back {
                if let Some(p) = db.placements_of(id)?.into_iter().next() {
                    move_to(db, &p, &rel, &d)?;
                    placements_mutated = true;
                    out.changed.push(id);
                    continue;
                }
            }
            let folder = folder_of_dir(db, parent_of(&rel))?;
            match crate::core::import::probe_managed_file(paths, &abs).and_then(|scanned| db.tx(|db| crate::core::import::insert_scanned_managed_file(db, root, &scanned, None, folder))) {
                Ok(id) => out.adopted.push(id),
                Err(e) => out.problems.push(format!("{rel}: {e}")),
            }
        }
    }
    // replaced or edited: present placements whose file changed
    if placements_mutated {
        known = if full_scan { db.placements()? } else { known.iter().filter_map(|p| db.placement(p.id)).collect() };
    }
    let mut touched_assets: Vec<AssetId> = known.iter().filter(|p| disk.contains_key(&p.rel_path)).map(|p| p.asset_id).collect();
    touched_assets.sort();
    touched_assets.dedup();
    if touched_assets.is_empty() {
        return Ok(());
    }
    if full_scan {
        let mut by_asset: HashMap<AssetId, Vec<Placement>> = HashMap::with_capacity(touched_assets.len());
        for p in known {
            by_asset.entry(p.asset_id).or_default().push(p);
        }
        let snaps: HashMap<AssetId, AssetSnap> = {
            let mut st = db.conn.prepare("SELECT a.id, a.rel_path, a.size, a.mtime, a.status, a.file_key, r.kind = 'managed' FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id IN (SELECT DISTINCT asset_id FROM placements)").map_err(|e| e.to_string())?;
            let q = st.query_map([], asset_snap_row).map_err(|e| e.to_string())?;
            q.filter_map(|r| r.ok()).collect()
        };
        for asset in touched_assets {
            let Some(snap) = snaps.get(&asset) else { continue };
            let all = by_asset.get(&asset).map(Vec::as_slice).unwrap_or(&[]);
            match follow_content_with(db, paths, asset, snap, all, disk, links) {
                Ok(true) => out.changed.push(asset),
                Ok(false) => {}
                Err(e) => out.problems.push(e),
            }
        }
    } else {
        for asset in touched_assets {
            let Some((_, snap)) = db.conn.query_row("SELECT a.id, a.rel_path, a.size, a.mtime, a.status, a.file_key, r.kind = 'managed' FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id = ?", [asset], asset_snap_row).ok() else { continue };
            let all = db.placements_of(asset)?;
            // watcher batches only contain changed paths; stat sibling placements so safe-saves relink siblings and edits to non-primary placements still update the item
            for p in &all {
                if !disk.contains_key(&p.rel_path) {
                    if let Ok(st) = filesystem::stat(&store::abs(paths, &p.rel_path)) {
                        disk.insert(p.rel_path.clone(), OnDisk { key: st.file_key, size: st.size as i64, mtime: st.mtime });
                    }
                }
            }
            match follow_content_with(db, paths, asset, &snap, &all, disk, links) {
                Ok(true) => out.changed.push(asset),
                Ok(false) => {}
                Err(e) => out.problems.push(e),
            }
        }
    }
    Ok(())
}

/// An item whose linked placements no longer share one file (an editor saved one by replacing it): the one replaced wins, the newest of several, and the others become links to it, their old files going to the Recycle Bin. An item edited in place gets its size, date and thumbnail renewed.
fn follow_content_with(db: &mut Db, paths: &LibraryPaths, asset: AssetId, a: &AssetSnap, all: &[Placement], disk: &HashMap<String, OnDisk>, links: bool) -> DbResult<bool> {
    let here: Vec<&Placement> = all.iter().filter(|p| disk.contains_key(&p.rel_path)).collect();
    if !a.in_store {
        if here.iter().any(|p| disk[&p.rel_path].size != a.size || (p.linked && disk[&p.rel_path].key != a.file_key)) {
            db.mark_store_dirty(&[asset])?;
        }
        return Ok(false);
    }
    let linked: Vec<&Placement> = here.iter().copied().filter(|p| p.linked).collect();
    let keys: HashSet<Option<&str>> = linked.iter().map(|p| disk[&p.rel_path].key.as_deref()).collect();
    if linked.len() > 1 && keys.len() > 1 {
        // an editor may keep the file's date, so the date alone can't tell
        let winner = linked.iter().max_by_key(|p| (a.file_key.is_some() && disk[&p.rel_path].key != a.file_key, disk[&p.rel_path].mtime.unwrap_or(0))).unwrap();
        let src = store::abs(paths, &winner.rel_path);
        let wkey = disk[&winner.rel_path].key.clone();
        for p in linked.iter().filter(|p| disk[&p.rel_path].key != wkey) {
            let at = store::abs(paths, &p.rel_path);
            let tmp = PathBuf::from(format!("{}.relinking", at.display()));
            let _ = std::fs::remove_file(&tmp);
            store::disk::link_or_copy(&src, &tmp, links).map_err(|e| format!("{}: {e}", p.rel_path))?;
            if let Err(e) = filesystem::to_recycle_bin(&at) {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("{}: {e}", p.rel_path));
            }
            std::fs::rename(&tmp, &at).map_err(|e| format!("{}: {e}", p.rel_path))?;
        }
        logging::info(&format!("{} was replaced outside Curio; its other folders now have the new file", winner.rel_path));
        let w = &disk[&winner.rel_path];
        db.tx(|db| {
            db.file_rewritten(asset, None, w.size, w.mtime)?;
            db.conn.execute("UPDATE assets SET file_key = ?, status = 0 WHERE id = ?", rusqlite::params![w.key, asset]).map_err(|e| e.to_string())
        })?;
        return Ok(true);
    }
    let Some(primary) = disk.get(&a.rel_path) else { return Ok(false) };
    let moved = primary.key.is_some() && a.file_key.is_some() && primary.key != a.file_key;
    if primary.size == a.size && primary.mtime == a.mtime && a.status == Availability::Ok && !moved {
        return Ok(false);
    }
    // another file of the same size and date: the same bytes when a library was copied elsewhere, others when a tool that keeps dates replaced it
    let replaced = moved && {
        let now = filesystem::quick_hash(&store::abs(paths, &a.rel_path), primary.size as u64).ok();
        let before: Option<String> = db.conn.query_row("SELECT quick_hash FROM assets WHERE id = ?", [asset], |r| r.get(0)).map_err(|e| e.to_string())?;
        db.conn.execute("UPDATE assets SET quick_hash = ?, content_hash = NULL WHERE id = ?", rusqlite::params![now, asset]).map_err(|e| e.to_string())?;
        before.is_some() && now != before
    };
    if primary.size == a.size && primary.mtime == a.mtime && a.status == Availability::Ok && !replaced {
        db.conn.execute("UPDATE assets SET file_key = ? WHERE id = ?", rusqlite::params![primary.key, asset]).map_err(|e| e.to_string())?;
        return Ok(false);
    }
    db.tx(|db| {
        if primary.size != a.size || primary.mtime != a.mtime || replaced {
            db.file_rewritten(asset, None, primary.size, primary.mtime)?;
        }
        db.conn.execute("UPDATE assets SET file_key = COALESCE(?, file_key), status = 0 WHERE id = ?", rusqlite::params![primary.key, asset]).map_err(|e| e.to_string())
    })?;
    Ok(true)
}
