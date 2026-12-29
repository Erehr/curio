//! File work recorded in `file_ops` before it starts, so a crash midway can be finished or undone at the next open.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::core::db::roots::{below, BELOW};
use crate::core::db::{Db, DbResult};
use crate::core::library::paths::LibraryPaths;
use crate::core::system::filesystem;
use crate::core::system::logging;
use crate::core::metadata::extract::probe_dims;
use crate::core::model::{kind_for_ext, Asset, AssetId, AssetKind, FileOp, Placement, RootKind};
use crate::core::store::abs;
use crate::core::store::disk::{exists, same_file, swap_entry};
use crate::core::store::placing::holds_same;

/// Whether the file at `path` is still the one the op recorded. An op without size and time proves nothing, so it counts as changed.
pub fn unchanged(path: &Path, op: &FileOp) -> bool {
    match (filesystem::stat(path), op.size) {
        (Ok(st), Some(size)) => size == st.size as i64 && op.mtime.is_some() && op.mtime == st.mtime,
        _ => false,
    }
}

/// The new copy beside `dest`: only a plain name of Curio's own, since the database may have come from anyone.
pub fn tmp_path(dest: &Path, op: &FileOp) -> Option<PathBuf> {
    let t = op.tmp.as_deref()?;
    let mut parts = Path::new(t).components();
    let plain = matches!((parts.next(), parts.next()), (Some(std::path::Component::Normal(_)), None));
    (plain && t.ends_with(".replacing")).then(|| dest.with_file_name(t))
}

/// What to do with a pending recycle op.
enum Recycle {
    Now(PathBuf),
    /// Already gone, or an item's again.
    Drop,
    /// Its drive went away.
    Later,
}

/// Whether the drive of a file waiting for the Recycle Bin is away. An empty location says nothing of that file: the folder a drive is mounted at stays, empty, without the drive.
fn is_away(db: &Db, root: i64) -> bool {
    db.root(root).is_some_and(|r| if r.kind == RootKind::Linked { filesystem::says_nothing(Path::new(&r.path)) } else { !filesystem::root_online(Path::new(&r.path)) })
}

/// Looks at one pending recycle op before its file goes to the Recycle Bin; an error marks it failed.
fn prepare_recycle(db: &Db, op: &FileOp) -> Result<Recycle, String> {
    let path = db.file_op_path(op).ok_or("its location is no longer part of the library")?;
    // added back since: the file belongs to that item now; a folder's links are in the library's own store alone, where a file moved in from a location often gets the same path
    let in_store = db.root(op.root_id).is_some_and(|r| r.kind == RootKind::Managed);
    if db.asset_at(op.root_id, &op.rel_path).is_some() || (in_store && db.placement_at(&op.rel_path).is_some()) {
        return Ok(Recycle::Drop);
    }
    match std::fs::symlink_metadata(&path) {
        Err(_) if is_away(db, op.root_id) => return Ok(Recycle::Later),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Recycle::Drop),
        Err(e) => return Err(e.to_string()),
        Ok(_) => {}
    }
    if !unchanged(&path, op) {
        return Err(format!("{} changed after it was deleted, so it was left in place", path.display()));
    }
    Ok(Recycle::Now(path))
}

/// What a recycle op is told besides.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct RecycleDetail {
    /// The folder of a location its files were moved out of to another drive, which goes once it is empty.
    emptied: Option<String>,
    /// For a file that was no item's, the location holding its copy, at the op's `dest`.
    copy_in: Option<i64>,
}

fn detail_of(op: &FileOp) -> RecycleDetail {
    op.detail.as_deref().and_then(|d| serde_json::from_str(d).ok()).unwrap_or_default()
}

/// Queues for the Recycle Bin a file that was no item's, once its verified copy is in the location `to`.
pub(super) fn recycle_copied(db: &Db, root: i64, rel: &str, st: &filesystem::FileStat, to: i64, to_rel: &str) -> DbResult<()> {
    let detail = serde_json::to_string(&RecycleDetail { copy_in: Some(to), ..Default::default() }).map_err(|e| e.to_string())?;
    db.add_file_op(&FileOp { kind: "recycle".into(), root_id: root, rel_path: rel.into(), dest: Some(to_rel.into()), size: Some(st.size as i64), mtime: st.mtime, state: "pending".into(), detail: Some(detail), ..Default::default() }).map(|_| ())
}

/// The files of `rel`, a folder moved to another drive, are only copied so far: with the last of them the folder goes too.
pub fn remove_when_empty(db: &Db, root: i64, rel: &str) -> DbResult<()> {
    let sql = format!("UPDATE file_ops SET detail = json_set(COALESCE(detail, '{{}}'), '$.emptied', ?) WHERE kind = 'recycle' AND state = 'pending' AND root_id = ? AND {BELOW}");
    db.conn.execute(&sql, rusqlite::params![rel, root, below(rel)]).map(|_| ()).map_err(|e| e.to_string())
}

/// Removes the folders a recycled file leaves empty, up to the one that was moved. Returns whether any went.
fn remove_emptied(db: &Db, op: &FileOp) -> DbResult<bool> {
    let Some(top) = detail_of(op).emptied else { return Ok(false) };
    let Some(root) = db.root(op.root_id).filter(|r| r.kind == RootKind::Linked) else { return Ok(false) };
    let mut gone = false;
    let mut at = op.rel_path.as_str();
    while let Some((dir, _)) = at.rsplit_once('/') {
        if dir != top && !dir.starts_with(&format!("{top}/")) || std::fs::remove_dir(filesystem::db_to_abs(&root.path, dir)).is_err() {
            break;
        }
        db.remove_root_dir_tree(op.root_id, dir)?;
        gone = true;
        at = dir;
    }
    Ok(gone)
}

/// Deletes a file the Recycle Bin can't take, when it was moved to another drive and the file there still holds the same. Returns whether it did: what a purge left is the only copy and stays.
fn delete_moved(db: &Db, op: &FileOp, path: &Path) -> Result<bool, String> {
    let copy = match detail_of(op).copy_in {
        Some(to) => db.root(to).zip(op.dest.as_deref()).map(|(r, rel)| filesystem::db_to_abs(&r.path, rel)),
        None => op.asset_uid.as_deref().and_then(|u| db.asset_by_uid(u)).and_then(|id| db.abs_path(id)),
    };
    let Some(own) = copy else { return Ok(false) };
    // two locations can lead to one file
    if same_file(&own, path) || !holds_same(&own, path) {
        return Ok(false);
    }
    std::fs::remove_file(path).map(|_| true).map_err(|e| e.to_string())
}

/// Work through up to `limit` pending recycle ops in shell batches, leaving those on a drive that isn't there until it is back. Returns (finished, failed, more left, folders removed).
pub fn run_recycles(db: &Db, limit: i64, stop: &AtomicBool) -> DbResult<(usize, usize, bool, bool)> {
    let away: Vec<i64> = db.recycle_roots()?.into_iter().filter(|r| is_away(db, *r)).collect();
    let ops = db.file_ops_outside(&away, Some("recycle"), Some("pending"), limit)?;
    let (mut done, mut failed, mut emptied) = (0, 0, false);
    if !ops.is_empty() {
        db.settle()?;
    }
    for chunk in ops.chunks(64) {
        if stop.load(Ordering::Relaxed) {
            return Ok((done, failed, true, emptied));
        }
        let mut ready: Vec<(&FileOp, PathBuf)> = Vec::new();
        let mut to_remove: Vec<&FileOp> = Vec::new();
        let mut to_fail: Vec<(&FileOp, String)> = Vec::new();
        for op in chunk {
            match prepare_recycle(db, op) {
                Ok(Recycle::Now(path)) => ready.push((op, path)),
                Ok(Recycle::Drop) => to_remove.push(op),
                Ok(Recycle::Later) => {}
                Err(why) => to_fail.push((op, why)),
            }
        }
        if !ready.is_empty() {
            let paths: Vec<PathBuf> = ready.iter().map(|(_, p)| p.clone()).collect();
            for ((op, path), res) in ready.into_iter().zip(filesystem::to_recycle_bin_many(&paths)) {
                match res {
                    Ok(true) => {
                        // one that comes back from there is new to the library
                        db.unforget(op.root_id, &op.rel_path)?;
                        to_remove.push(op);
                    }
                    Ok(false) | Err(_) if is_away(db, op.root_id) || filesystem::drive_dead(&path) => {}
                    Ok(false) => to_remove.push(op),
                    Err(why) if why == filesystem::NO_RECYCLE_BIN => match delete_moved(db, op, &path) {
                        Ok(true) => to_remove.push(op),
                        Ok(false) => to_fail.push((op, why)),
                        Err(e) => to_fail.push((op, e)),
                    },
                    Err(why) => to_fail.push((op, why)),
                }
            }
        }
        for op in to_remove {
            emptied |= remove_emptied(db, op)?;
            db.remove_file_op(op.id)?;
            done += 1;
        }
        for (op, why) in to_fail {
            logging::warn(&format!("emptying the trash: {}: {why}", op.rel_path));
            db.set_file_op_state(op.id, "failed", Some(&why))?;
            failed += 1;
        }
    }
    // a full batch that all waits for its drive would only come again
    Ok((done, failed, ops.len() as i64 == limit && done + failed > 0, emptied))
}

/// State of a replace op whose item has its new file, while entries of it in other folders still wait for theirs.
const RENEWING: &str = "renewing";

/// What a replace op is told besides: the identity of the file replaced, the entries that are to get the new one, and the item's name when the new file is of another type.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Renewal {
    key: Option<String>,
    entries: Vec<i64>,
    name: Option<String>,
}

fn renewal_of(op: &FileOp) -> Renewal {
    op.detail.as_deref().and_then(|d| serde_json::from_str(d).ok()).unwrap_or_default()
}

/// The replaces whose items' entries aren't all renewed yet. One of an item deleted since is dropped.
fn renewals(db: &Db) -> DbResult<Vec<(FileOp, AssetId)>> {
    let mut out = vec![];
    for op in db.file_ops(Some("replace"), Some(RENEWING), i64::MAX)? {
        match op.asset_uid.as_deref().and_then(|u| db.asset_by_uid(u)) {
            Some(id) => out.push((op, id)),
            None => db.remove_file_op(op.id)?,
        }
    }
    Ok(out)
}

/// Items with entries that still have the file a replace took the place of.
pub(super) fn renewing_items(db: &Db) -> DbResult<HashSet<AssetId>> {
    Ok(renewals(db)?.into_iter().map(|(_, id)| id).collect())
}

/// Those entries.
pub(super) fn renewing_entries(db: &Db) -> DbResult<HashSet<i64>> {
    Ok(renewals(db)?.iter().flat_map(|(op, _)| renewal_of(op).entries).collect())
}

/// Gives the entries of an item that wait for its new file that file. Those that can't take it now, such as one another program holds open, go on waiting.
pub(super) fn renew_entries(db: &Db, paths: &LibraryPaths, asset: AssetId) -> DbResult<()> {
    let ops: Vec<(FileOp, Renewal)> = renewals(db)?.into_iter().filter(|(_, id)| *id == asset).map(|(op, _)| (op.clone(), renewal_of(&op))).collect();
    let own = if db.in_store(asset) {
        // the item's own path, or another entry that has the new file when that one is gone
        let waiting: HashSet<i64> = ops.iter().flat_map(|(_, r)| r.entries.iter().copied()).collect();
        let mut renewed: Vec<Placement> = db.placements_of(asset)?.into_iter().filter(|p| !waiting.contains(&p.id)).collect();
        if renewed.is_empty() {
            return ops.iter().try_for_each(|(op, _)| db.remove_file_op(op.id));
        }
        let first = db.asset(asset)?.map(|a| a.rel_path);
        renewed.sort_by_key(|p| Some(&p.rel_path) != first.as_ref());
        renewed.iter().map(|p| abs(paths, &p.rel_path)).find(|p| exists(p))
    } else {
        db.abs_path(asset).filter(|p| exists(p))
    };
    let Some(own) = own else { return Ok(()) };
    let mut failed = None;
    for (op, mut renewal) in ops {
        let mut left = vec![];
        for id in std::mem::take(&mut renewal.entries) {
            // gone, or its number given to another item's since
            let Some(p) = db.placement(id).filter(|p| p.asset_id == asset) else { continue };
            if let Err(e) = renew_entry(db, paths, &own, &p, &op, renewal.key.as_deref()) {
                failed.get_or_insert(format!("renewing {}: {e}", p.rel_path));
                left.push(id);
            }
        }
        if left.is_empty() {
            db.remove_file_op(op.id)?;
        } else {
            renewal.entries = left;
            db.set_file_op_detail(op.id, &serde_json::to_string(&renewal).map_err(|e| e.to_string())?)?;
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Makes an entry one of its item's file `own` again. The file `op` replaced can go, one changed since goes to the Recycle Bin.
fn renew_entry(db: &Db, paths: &LibraryPaths, own: &Path, p: &Placement, op: &FileOp, key: Option<&str>) -> Result<(), String> {
    let at = abs(paths, &p.rel_path);
    if same_file(own, &at) || (!p.linked && holds_same(own, &at)) {
        return Ok(());
    }
    let replaced = unchanged(&at, op) && (!p.linked || filesystem::file_key(&at).as_deref() == key);
    let changed = exists(&at) && !replaced && !holds_same(own, &at);
    let linked = swap_entry(own, &at, p.linked, changed)?;
    if changed {
        logging::warn(&format!("{} was changed outside Curio while its item got another file; the changed one is in the Recycle Bin", p.rel_path));
    }
    if linked != p.linked {
        db.set_placement_linked(p.id, linked)?;
    }
    Ok(())
}

/// Another try for every entry that still waits. Returns the first that fails again.
pub fn renew_waiting(db: &Db, paths: &LibraryPaths) -> DbResult<()> {
    renewing_items(db)?.into_iter().map(|id| renew_entries(db, paths, id)).fold(Ok(()), |a, b| a.and(b))
}

/// `renew_entries`, with what fails left to the store's next passes.
fn renew_or_wait(db: &Db, paths: &LibraryPaths, asset: AssetId) -> DbResult<()> {
    if let Err(e) = renew_entries(db, paths, asset) {
        logging::warn(&e);
        db.mark_store_dirty(&[asset])?;
    }
    Ok(())
}

/// Finish or undo replaces cut short by a crash, and renew the entries they left. Runs at open, before any worker can start a new one. Returns the items whose file changed.
pub fn recover_replaces(db: &mut Db, paths: &LibraryPaths) -> Vec<AssetId> {
    let mut changed = vec![];
    for op in db.file_ops(Some("replace"), None, 10_000).unwrap_or_default() {
        if op.state == "failed" || op.state == RENEWING {
            continue;
        }
        match recover_replace(db, &op) {
            Ok(id) => changed.extend(id),
            Err(why) => {
                logging::error(&format!("replacing {}: {why}", op.rel_path));
                let _ = db.set_file_op_state(op.id, "failed", Some(&why));
            }
        }
    }
    let renewed = renewing_items(db).and_then(|ids| ids.into_iter().try_for_each(|id| renew_or_wait(db, paths, id)));
    if let Err(e) = renewed {
        logging::error(&format!("renewing the files of replaced items: {e}"));
    }
    changed
}

fn recover_replace(db: &mut Db, op: &FileOp) -> Result<Option<AssetId>, String> {
    let dest = db.file_op_path(op).ok_or("its location is no longer part of the library")?;
    let tmp = tmp_path(&dest, op).ok_or("no new copy was recorded")?;
    // the old file is only touched once the new copy is complete
    if op.state != "staged" {
        let _ = std::fs::remove_file(&tmp);
        db.remove_file_op(op.id)?;
        logging::info(&format!("replacing {} was interrupted before the new file was ready; the old file stays", dest.display()));
        return Ok(None);
    }
    if tmp.exists() {
        if dest.exists() {
            if !unchanged(&dest, op) {
                return Err(format!("{} changed since the replace began; the new copy was kept as {}", dest.display(), tmp.display()));
            }
            filesystem::to_recycle_bin(&dest)?;
        }
        std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    } else if !dest.exists() {
        return Err("neither the old nor the new file is there".into());
    }
    logging::info(&format!("finished an interrupted replace of {}", dest.display()));
    finish_replace(db, op, &dest)
}

/// Records that the file of `a` is about to be replaced, for `entries` to get the new one afterwards and the item to be called `name`.
fn begin_replace(db: &Db, a: &Asset, state: &str, entries: Vec<i64>, name: Option<String>) -> DbResult<FileOp> {
    let dest = PathBuf::from(&a.abs_path);
    let old = filesystem::stat(&dest).ok();
    let renewal = Renewal { key: old.as_ref().and_then(|s| s.file_key.clone()), entries, name };
    let mut op = FileOp {
        kind: "replace".into(),
        root_id: a.root_id,
        rel_path: a.rel_path.clone(),
        tmp: Some(format!("{}.{}.replacing", filesystem::stem_of(&dest), fastrand::u32(..))),
        asset_uid: Some(a.uid.clone()),
        size: old.as_ref().map(|s| s.size as i64),
        mtime: old.as_ref().and_then(|s| s.mtime),
        state: state.into(),
        detail: Some(serde_json::to_string(&renewal).map_err(|e| e.to_string())?),
        ..Default::default()
    };
    op.id = db.add_file_op(&op)?;
    Ok(op)
}

/// The entries of an item in the store besides its own file, which one in a location has there.
fn other_entries(db: &Db, a: &Asset) -> DbResult<Vec<i64>> {
    let in_store = db.in_store(a.id);
    Ok(db.placements_of(a.id)?.into_iter().filter(|p| !in_store || p.rel_path != a.rel_path).map(|p| p.id).collect())
}

/// Replace an item's file with `src`, in all its folders. The new file stands even where a folder can't get it yet, which the store then goes on trying.
pub fn replace_with(db: &mut Db, paths: &LibraryPaths, id: AssetId, src: &Path) -> DbResult<()> {
    replace_as(db, paths, id, src, None)
}

/// `replace_with` by a file of the type `ext`: the item's name gets that ending, and the store then gives it to the files.
pub fn replace_as(db: &mut Db, paths: &LibraryPaths, id: AssetId, src: &Path, ext: Option<&str>) -> DbResult<()> {
    let a = db.asset(id)?.ok_or("no such item")?;
    let name = match ext.filter(|e| *e != a.ext) {
        Some(ext) => {
            db.may_rename(id)?;
            Some(format!("{}.{ext}", a.name.rsplit_once('.').filter(|(_, e)| e.to_lowercase() == a.ext).map_or(a.name.as_str(), |(stem, _)| stem)))
        }
        None => None,
    };
    let entries = other_entries(db, &a)?;
    replace_named(db, id, src, entries, name)?;
    renew_or_wait(db, paths, id)
}

/// Have `rewrite` change an item's file under its own path, answering its width and height, and give the item's other folders the changed one as `replace_with` does.
pub fn rewrite_with(db: &mut Db, paths: &LibraryPaths, id: AssetId, rewrite: impl FnOnce(&Asset) -> Result<(u32, u32), String>) -> DbResult<()> {
    let a = db.asset(id)?.ok_or("no such item")?;
    // as long as the file isn't changed its entries are the same file, which leaves nothing to renew after a crash
    let op = begin_replace(db, &a, RENEWING, other_entries(db, &a)?, None)?;
    let (w, h) = match rewrite(&a) {
        Ok(dims) => dims,
        Err(e) => {
            db.remove_file_op(op.id)?;
            return Err(e);
        }
    };
    let st = filesystem::stat(Path::new(&a.abs_path)).map_err(|e| e.to_string())?;
    db.file_rewritten(id, Some((w as i64, h as i64)), st.size as i64, st.mtime)?;
    renew_or_wait(db, paths, id)
}

/// Replace an item's own file with `src` on the calling thread, outside any transaction, through the same journal steps `recover_replaces` completes: a copy beside it, `staged`, the old file to the Recycle Bin, the copy renamed into place, the row updated. `entries` then wait for `renew_entries`.
pub(super) fn replace_own(db: &mut Db, id: AssetId, src: &Path, entries: Vec<i64>) -> DbResult<()> {
    replace_named(db, id, src, entries, None)
}

fn replace_named(db: &mut Db, id: AssetId, src: &Path, entries: Vec<i64>, name: Option<String>) -> DbResult<()> {
    let a = db.asset(id)?.ok_or("no such item")?;
    db.require_writable(a.root_id)?;
    let dest = PathBuf::from(&a.abs_path);
    let op = begin_replace(db, &a, "copying", entries, name)?;
    let tmp = tmp_path(&dest, &op).ok_or("no new copy was recorded")?;
    let abandon = |db: &Db, err: String| -> DbResult<()> {
        let _ = std::fs::remove_file(&tmp);
        db.remove_file_op(op.id)?;
        Err(err)
    };
    if let Err(e) = crate::core::store::disk::copy_synced(src, &tmp) {
        return abandon(db, e.to_string());
    }
    // from here on recovery finishes the swap rather than dropping the new copy
    db.set_file_op_state(op.id, "staged", None)?;
    if dest.exists() {
        if !unchanged(&dest, &op) {
            return abandon(db, "the file changed while it was being replaced; nothing was replaced".into());
        }
        if let Err(e) = filesystem::to_recycle_bin(&dest) {
            return abandon(db, e);
        }
    }
    std::fs::rename(&tmp, &dest).map_err(|e| format!("the new file is ready as {} but couldn't take the old one's name: {e}", tmp.display()))?;
    finish_replace(db, &op, &dest)?;
    Ok(())
}

/// Point the item at its new file and clear the op in one transaction, or have it wait until the item's other entries are renewed.
pub fn finish_replace(db: &mut Db, op: &FileOp, dest: &Path) -> DbResult<Option<AssetId>> {
    let st = filesystem::stat(dest).map_err(|e| e.to_string())?;
    let id = op.asset_uid.as_deref().and_then(|u| db.asset_by_uid(u));
    let renewal = renewal_of(op);
    // read here, as not every picture's thumbnail tells its size, nor a video's that was chosen
    let ext = filesystem::ext_of(renewal.name.as_deref().map_or(dest, Path::new));
    let (dims, duration) = match kind_for_ext(&ext) {
        AssetKind::Image => (probe_dims(dest, &ext), None),
        AssetKind::Video => crate::core::media::reader::probe(dest).map_or((None, None), |p| (p.width.zip(p.height), p.duration)),
        _ => (None, None),
    };
    db.tx(|db| {
        if let Some(id) = id {
            db.file_rewritten(id, dims, st.size as i64, st.mtime)?;
            if let Some(d) = duration {
                db.set_duration(id, d)?;
            }
            if let Some(name) = &renewal.name {
                db.set_file_name(id, name)?;
            }
            if !renewal.entries.is_empty() {
                return db.set_file_op_state(op.id, RENEWING, None);
            }
        }
        db.remove_file_op(op.id)
    })?;
    Ok(id)
}
