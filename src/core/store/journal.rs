//! File work recorded in `file_ops` before it starts, so a crash midway can be finished or undone at the next open.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::core::db::roots::{below, BELOW};
use crate::core::db::{Db, DbResult};
use crate::core::system::filesystem;
use crate::core::system::logging;
use crate::core::model::{AssetId, FileOp, RootKind};
use crate::core::store::disk::same_file;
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
    db.root(root).is_some_and(|r| match std::fs::read_dir(&r.path) {
        Ok(d) => r.kind == RootKind::Linked && filesystem::looks_empty(d),
        Err(_) => true,
    })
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

/// What a recycle op is told besides: the folder of a location its files were moved out of to another drive, which goes once it is empty.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct RecycleDetail {
    emptied: Option<String>,
}

/// The files of `rel`, a folder moved to another drive, are only copied so far: with the last of them the folder goes too.
pub fn remove_when_empty(db: &Db, root: i64, rel: &str) -> DbResult<()> {
    let detail = serde_json::to_string(&RecycleDetail { emptied: Some(rel.to_string()) }).map_err(|e| e.to_string())?;
    let sql = format!("UPDATE file_ops SET detail = ? WHERE kind = 'recycle' AND state = 'pending' AND root_id = ? AND {BELOW}");
    db.conn.execute(&sql, rusqlite::params![detail, root, below(rel)]).map(|_| ()).map_err(|e| e.to_string())
}

/// Removes the folders a recycled file leaves empty, up to the one that was moved. Returns whether any went.
fn remove_emptied(db: &Db, op: &FileOp) -> DbResult<bool> {
    let Some(top) = op.detail.as_deref().and_then(|d| serde_json::from_str::<RecycleDetail>(d).ok()).and_then(|d| d.emptied) else { return Ok(false) };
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

/// Deletes a file the Recycle Bin can't take, when its item was moved to another drive and the file there still holds the same. Returns whether it did: what a purge left is the only copy and stays.
fn delete_moved(db: &Db, op: &FileOp, path: &Path) -> Result<bool, String> {
    let Some(own) = op.asset_uid.as_deref().and_then(|u| db.asset_by_uid(u)).and_then(|id| db.abs_path(id)) else { return Ok(false) };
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
                    Ok(true) => to_remove.push(op),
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

/// Finish or undo replaces cut short by a crash. Runs at open, before any worker can start a new one. Returns the items whose file changed.
pub fn recover_replaces(db: &mut Db) -> Vec<AssetId> {
    let mut changed = vec![];
    for op in db.file_ops(Some("replace"), None, 10_000).unwrap_or_default() {
        if op.state == "failed" {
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

/// Replace an item's file with `src` on the calling thread, outside any transaction, through the same journal steps `recover_replaces` completes: a copy beside it, `staged`, the old file to the Recycle Bin, the copy renamed into place, the row updated.
pub fn replace_with(db: &mut Db, id: AssetId, src: &Path) -> DbResult<()> {
    let a = db.asset(id)?.ok_or("no such item")?;
    db.require_writable(a.root_id)?;
    let dest = PathBuf::from(&a.abs_path);
    let tmp_name = format!("{}.{}.replacing", filesystem::stem_of(&dest), fastrand::u32(..));
    let tmp = dest.with_file_name(&tmp_name);
    let old = filesystem::stat(&dest).ok();
    let mut op = FileOp {
        kind: "replace".into(),
        root_id: a.root_id,
        rel_path: a.rel_path.clone(),
        tmp: Some(tmp_name),
        asset_uid: Some(a.uid.clone()),
        size: old.as_ref().map(|s| s.size as i64),
        mtime: old.as_ref().and_then(|s| s.mtime),
        state: "copying".into(),
        ..Default::default()
    };
    op.id = db.add_file_op(&op)?;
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

/// Point the item at its new file and clear the op in one transaction.
pub fn finish_replace(db: &mut Db, op: &FileOp, dest: &Path) -> DbResult<Option<AssetId>> {
    let st = filesystem::stat(dest).map_err(|e| e.to_string())?;
    let id = op.asset_uid.as_deref().and_then(|u| db.asset_by_uid(u));
    db.tx(|db| {
        if let Some(id) = id {
            db.file_rewritten(id, None, st.size as i64, st.mtime)?;
        }
        db.remove_file_op(op.id)
    })?;
    Ok(id)
}
