//! An item's file moving between the library's store and its locations, or within a location: the item, its metadata and its folders stay, only where its file lives changes.
//!
//! On one drive a move is a rename; across drives it is a verified copy whose source goes to the Recycle Bin once the item points at the copy. Each move is recorded in `file_ops` (`item_move`) before the file is touched, so `recover` finishes or drops it after a crash. It must run outside any transaction: on the scanner thread in the app.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::core::db::roots::{below, compared, BELOW};
use crate::core::db::{assets::ScannedFile, Db, DbResult};
use crate::core::export;
use crate::core::scan;
use crate::core::system::filesystem;
use crate::core::import::{self, managed_root};
use crate::core::library::instance::LIBRARY_SUFFIX;
use crate::core::library::paths::LibraryPaths;
use crate::core::system::{logging, rest};
use crate::core::model::{Asset, AssetId, FileOp, Placement, Root, RootAccess, RootKind};
use crate::core::said::Said;
use crate::core::store::{self, SuffixStyle, TRASH_DIR};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The source stays; a linked source is remembered so its location's scan doesn't add it back.
    Copy,
    /// The source goes: renamed on one drive, else copied, verified and sent to the Recycle Bin.
    Move,
    /// As `Copy`, with the store's file a hard link to the source where the drive allows: for sources meant to be deleted afterwards, as an Eagle library's.
    Link,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Detail {
    to_root: i64,
    /// The library folder an item coming into the store is placed in.
    folder: Option<i64>,
    copy: bool,
    /// The item's name afterwards (an item coming into the store is named by its title).
    name: String,
}

fn base_of(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(_, n)| n).unwrap_or(rel)
}

fn parent_of(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

fn abs_in(db: &Db, root: i64, rel: &str) -> DbResult<PathBuf> {
    let r = db.root(root).ok_or_else(|| format!("no location {root}"))?;
    Ok(filesystem::db_to_abs(&r.path, rel))
}

fn rename(src: &Path, dst: &Path) -> io::Result<()> {
    store::disk::rename_no_clobber(src, dst)
}

pub(super) fn crosses_devices(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::CrossesDevices || (cfg!(windows) && e.raw_os_error() == Some(17)) || (cfg!(unix) && e.raw_os_error() == Some(18))
}

/// A free path for a file called `name` in the directory `dir` of a location: nothing on disk there and no item recorded there; numbered with `style` from 2. `own` is the file's current path, which differs only in case from a free one on Windows.
pub fn free_in_dir(db: &Db, root: i64, dir: &str, name: &str, own: Option<&str>, style: SuffixStyle) -> DbResult<String> {
    free_in_dir_with(db, root, dir, name, own, style, &[])
}

/// As `free_in_dir`, for an item whose grouped files (their suffixes and their own paths) take names beside it, which must be free too.
pub fn free_in_dir_with(db: &Db, root: i64, dir: &str, name: &str, own: Option<&str>, style: SuffixStyle, members: &[(String, String)]) -> DbResult<String> {
    let base = store::clean_name(name, false);
    let taken = |c: &str, own: Option<&str>| -> bool {
        let mine = own.is_some_and(|o| crate::core::db::fold_path(o) == crate::core::db::fold_path(c));
        !mine && (abs_in(db, root, c).map(|p| p.symlink_metadata().is_ok()).unwrap_or(true) || db.asset_at(root, c).is_some())
    };
    let mut cand = join(dir, &base);
    let mut n = 1;
    while taken(&cand, own) || members.iter().any(|(s, m)| taken(&join(dir, &format!("{}{s}", crate::core::grouping::companions::stem(base_of(&cand)))), Some(m))) {
        n += 1;
        cand = join(dir, &style.apply(&base, n));
    }
    Ok(cand)
}

/// The files grouped into `item` that follow it by name: id, suffix and path.
fn followers(db: &Db, item: AssetId) -> DbResult<Vec<(AssetId, String, String)>> {
    Ok(db.members_of(item)?.into_iter().filter_map(|p| p.suffix.map(|s| (p.id, s, p.rel_path))).collect())
}

/// After `item` moved to `to_rel` in `to_root`: each file grouped into it goes beside it, named after it (`free` gives a free path for a name in a directory). One that can't go stays where it is and is reported; it stays grouped.
#[allow(clippy::too_many_arguments)]
fn bring_members(db: &mut Db, item: AssetId, to_root: i64, to_rel: &str, mode: Mode, folder: Option<i64>, problems: &mut Vec<String>, free: &dyn Fn(&Db, &str, &str) -> DbResult<String>) -> DbResult<()> {
    let to_store = db.root(to_root).is_some_and(|r| r.kind == RootKind::Managed);
    for p in db.members_of(item)? {
        // there already, where its entries follow its item's
        if to_store && db.in_store(p.id) {
            db.mark_store_dirty(&[p.id])?;
            continue;
        }
        let want = match &p.suffix {
            Some(s) => format!("{}{s}", crate::core::grouping::companions::stem(base_of(to_rel))),
            None => p.name.clone(),
        };
        let rel = free(db, parent_of(to_rel), &want)?;
        if let Err(e) = move_item(db, p.id, to_root, &rel, mode, folder, base_of(&rel)) {
            problems.push(e);
        }
    }
    Ok(())
}

/// Move or copy `asset`'s file to `to_rel` in the root `to_root` and point the item there. `folder` places an item coming into the store; `name` is its name afterwards.
pub fn move_item(db: &mut Db, asset: AssetId, to_root: i64, to_rel: &str, mode: Mode, folder: Option<i64>, name: &str) -> DbResult<()> {
    if !db.conn.is_autocommit() {
        return Err("moving files can't run inside a transaction".into());
    }
    let a = db.asset(asset)?.ok_or("no such item")?;
    let src = PathBuf::from(&a.abs_path);
    let to = db.root(to_root).ok_or_else(|| format!("no location {to_root}"))?;
    let dst = filesystem::db_to_abs(&to.path, to_rel);
    let from = db.root(a.root_id);
    let refused = |r: &Root| format!("{} wasn't {} because {} is offline.", a.name, if mode == Mode::Move { "moved" } else { "copied" }, label_of(r));
    let from_gone = |db: &Db| from.as_ref().filter(|r| db.root_away(r) || filesystem::drive_dead(&src)).map(refused);
    let st = filesystem::stat(&src).map_err(|_| from_gone(db).unwrap_or_else(|| format!("{} is missing", a.name)))?;
    // its folders would be made where the drive belongs, and the file hidden once the drive is back
    if db.root_away(&to) {
        return Err(refused(&to));
    }
    let detail = Detail { to_root, folder, copy: mode != Mode::Move, name: name.to_string() };
    let mut op = FileOp {
        kind: "item_move".into(),
        root_id: a.root_id,
        rel_path: a.rel_path.clone(),
        dest: Some(to_rel.to_string()),
        asset_uid: Some(a.uid.clone()),
        size: Some(st.size as i64),
        mtime: st.mtime,
        state: "pending".into(),
        detail: Some(serde_json::to_string(&detail).unwrap_or_default()),
        ..Default::default()
    };
    op.id = db.add_file_op(&op)?;
    let copied = match mode {
        Mode::Copy => store::disk::copy_verified(&src, &dst).map(|_| true),
        Mode::Link => store::disk::link_or_copy(&src, &dst, true).map(|_| true),
        Mode::Move => match rename(&src, &dst) {
            Ok(()) => Ok(false),
            Err(e) if crosses_devices(&e) => store::disk::copy_verified(&src, &dst).map(|_| true),
            Err(e) => Err(e),
        },
    };
    let copied = match copied {
        Ok(c) => c,
        Err(e) => {
            let away = db.root_away(&to);
            // what the copy left on a drive that went away goes once it is back (see `recover`); a library's own drive takes the library with it
            if !(to.kind == RootKind::Linked && (away || filesystem::drive_failed(&e))) {
                db.remove_file_op(op.id)?;
            }
            return Err(match from_gone(db) {
                _ if away => refused(&to),
                Some(why) => why,
                None if filesystem::drive_failed(&e) && e.kind() != io::ErrorKind::ReadOnlyFilesystem => refused(&to),
                None => format!("{}: {e}", a.name),
            });
        }
    };
    // with both files there after a crash, only this says the target is the finished copy
    if copied {
        db.set_file_op_state(op.id, "copied", None)?;
    }
    finish(db, &op, &detail, copied)
}

/// Has the scan of a location pass over a file as it is now.
fn forget(db: &Db, root: i64, rel: &str, size: i64, mtime: Option<i64>) -> DbResult<()> {
    let sql = "INSERT INTO forgotten_files(root_id, rel_path, size, mtime) VALUES(?, ?, ?, ?) ON CONFLICT(root_id, rel_path) DO UPDATE SET size = excluded.size, mtime = excluded.mtime";
    db.conn.prepare_cached(sql).and_then(|mut st| st.execute(rusqlite::params![root, rel, size, mtime])).map(|_| ()).map_err(|e| e.to_string())
}

/// Point the item at its new file and clear the op, in one transaction. A move that had to copy queues its source for the Recycle Bin; a copy of a linked file remembers the source so its location's scan doesn't add it back.
fn finish(db: &mut Db, op: &FileOp, d: &Detail, copied: bool) -> DbResult<()> {
    let uid = op.asset_uid.clone().unwrap_or_default();
    let asset = db.asset_by_uid(&uid).ok_or("the item is gone")?;
    let to_rel = op.dest.clone().unwrap_or_default();
    let dst = abs_in(db, d.to_root, &to_rel)?;
    let st = filesystem::stat(&dst).map_err(|e| e.to_string())?;
    let from = db.root(op.root_id);
    let to = db.root(d.to_root).ok_or("no such location")?;
    db.tx(|db| {
        if from.as_ref().is_some_and(|r| r.kind == RootKind::Managed) {
            // the item's other placements stay as links in its folders
            db.conn.execute("DELETE FROM placements WHERE asset_id = ? AND rel_key = fold_path(?)", rusqlite::params![asset, op.rel_path]).map_err(|e| e.to_string())?;
            db.mark_store_dirty(&[asset])?;
        }
        if to.kind == RootKind::Managed {
            db.conn
                .execute("UPDATE assets SET root_id = ?, rel_path = ?, name = ? WHERE id = ?", rusqlite::params![d.to_root, to_rel, d.name, asset])
                .map_err(|e| e.to_string())?;
            let folder = d.folder.filter(|f| db.conn.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE id = ?)", [f], |r| r.get::<_, bool>(0)).unwrap_or(false));
            // it joins the folder with its file, so one that couldn't be moved stays as it was; a grouped file is in its item's folders
            if let Some(f) = folder {
                if db.conn.query_row("SELECT part_of IS NULL AND NOT EXISTS(SELECT 1 FROM asset_folders WHERE asset_id = ?1 AND folder_id = ?2) FROM assets WHERE id = ?1", [asset, f], |r| r.get::<_, bool>(0)).map_err(|e| e.to_string())? {
                    db.add_to_folder(&[asset], f)?;
                }
            }
            db.add_placement(asset, folder, &to_rel, true)?;
            // its other folders get links through the store queue
            db.mark_store_dirty(&[asset])?;
        } else {
            db.conn.execute("UPDATE assets SET root_id = ?, rel_path = ?, name = ? WHERE id = ?", rusqlite::params![d.to_root, to_rel, d.name, asset]).map_err(|e| e.to_string())?;
        }
        db.conn.execute("UPDATE assets SET file_key = ?, size = ?, mtime = ?, status = 0 WHERE id = ?", rusqlite::params![st.file_key, st.size as i64, st.mtime, asset]).map_err(|e| e.to_string())?;
        // its name may have changed, and a name given in Curio is gone
        db.refresh_fts(&[asset])?;
        if copied && !d.copy {
            db.add_file_op(&FileOp { kind: "recycle".into(), root_id: op.root_id, rel_path: op.rel_path.clone(), asset_uid: Some(uid.clone()), size: op.size, mtime: op.mtime, state: "pending".into(), ..Default::default() })?;
        }
        if d.copy && from.as_ref().is_some_and(|r| r.kind == RootKind::Linked && !r.explicit_only) {
            forget(db, op.root_id, &op.rel_path, op.size.unwrap_or(0), op.mtime)?;
        }
        db.remove_file_op(op.id)
    })
}

/// Finish or drop item moves cut short. Returns the items that moved.
pub fn recover(db: &mut Db) -> Vec<AssetId> {
    let mut moved = vec![];
    for op in db.file_ops(Some("item_move"), None, 100_000).unwrap_or_default() {
        if op.state == "failed" {
            continue;
        }
        match recover_one(db, &op) {
            Ok(Some(id)) => moved.push(id),
            Ok(None) => {}
            Err(why) => {
                logging::error(&format!("moving {}: {why}", op.rel_path));
                let _ = db.set_file_op_state(op.id, "failed", Some(&why));
            }
        }
    }
    moved
}

/// Forgets a move that didn't happen, once what its copy left is gone.
fn drop_move(db: &Db, op: &FileOp, d: &Detail) -> DbResult<Option<AssetId>> {
    if abs_in(db, d.to_root, op.dest.as_deref().unwrap_or_default()).map_or(true, |dst| store::disk::remove_unfinished(&dst)) {
        db.remove_file_op(op.id)?;
    }
    Ok(None)
}

fn recover_one(db: &mut Db, op: &FileOp) -> DbResult<Option<AssetId>> {
    let d: Detail = op.detail.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
    // a drive that isn't there doesn't tell how far the move got
    if db.root(d.to_root).is_some_and(|r| db.root_away(&r)) {
        return Ok(None);
    }
    let Some(asset) = op.asset_uid.as_deref().and_then(|u| db.asset_by_uid(u)) else { return drop_move(db, op, &d) };
    let to_rel = op.dest.clone().unwrap_or_default();
    let a = db.asset(asset)?.ok_or("no such item")?;
    // done, or moved again since
    if a.root_id != op.root_id || a.rel_path != op.rel_path {
        return drop_move(db, op, &d);
    }
    if !db.root_reachable(op.root_id) {
        return Ok(None);
    }
    let src = abs_in(db, op.root_id, &op.rel_path)?;
    let dst = abs_in(db, d.to_root, &to_rel)?;
    if op.root_id == d.to_root && crate::core::db::fold_path(&op.rel_path) == crate::core::db::fold_path(&to_rel) {
        if store::disk::name_on_disk(&dst).as_deref() == Some(base_of(&to_rel)) {
            finish(db, op, &d, false)?;
            return Ok(Some(asset));
        }
        db.remove_file_op(op.id)?;
        return Ok(None);
    }
    match (src.exists(), dst.exists()) {
        (false, true) => finish(db, op, &d, false)?,
        (true, false) => return drop_move(db, op, &d),
        (true, true) => {
            // a drive just unplugged can still show, from memory, a copy it never got
            if let Err(e) = store::disk::sync(&dst) {
                return if filesystem::drive_failed(&e) { Ok(None) } else { Err(format!("{}: {e}", dst.display())) };
            }
            // one whose drive went before it was recorded as finished holds the same
            let copy = crate::core::store::journal::unchanged(&src, op) && std::fs::metadata(&dst).is_ok_and(|m| Some(m.len() as i64) == op.size) && (op.state == "copied" || crate::core::import::same_file_bytes(&src, &dst));
            if !copy {
                return Err(format!("both {} and {} exist and the copy wasn't recorded as finished, so neither was touched", src.display(), dst.display()));
            }
            finish(db, op, &d, true)?
        }
        (false, false) => return Err(format!("neither {} nor {} is there", src.display(), dst.display())),
    }
    Ok(Some(asset))
}

/// What one batch of moves did.
#[derive(Debug, Default)]
pub struct Outcome {
    pub moved: Vec<AssetId>,
    pub problems: Vec<String>,
    /// How many of `moved` share their data with the source through a hard link.
    pub linked: usize,
}

/// Clears the way for an item's file coming into the store: its links in its folders go, as the store links them there again.
/// Where the original is gone the links stay, the first becoming the item's own file, which is returned; nothing changes when they differ or the original's drive is away.
fn make_way(db: &mut Db, paths: &LibraryPaths, managed: i64, asset: AssetId) -> DbResult<Option<Placement>> {
    let Some(a) = db.asset(asset)?.filter(|a| a.root_id != managed) else { return Ok(None) };
    let src = Path::new(&a.abs_path);
    if filesystem::stat(src).is_ok() {
        return store::placing::drop_links(db, paths, asset).map(|_| None);
    }
    if db.root(a.root_id).is_none_or(|r| db.root_away(&r)) || !src.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return Ok(None);
    }
    let mut here: Vec<Placement> = db.placements_of(asset)?.into_iter().filter(|p| store::disk::exists(&store::abs(paths, &p.rel_path))).collect();
    here.sort_by_key(|p| parent_of(&p.rel_path) == TRASH_DIR);
    let Some(own) = here.first().cloned() else { return Ok(None) };
    let at = store::abs(paths, &own.rel_path);
    if !here.iter().all(|p| store::placing::holds_same(&at, &store::abs(paths, &p.rel_path))) {
        return Ok(None);
    }
    let st = filesystem::stat(&at).map_err(|e| e.to_string())?;
    db.tx(|db| {
        db.conn.execute("UPDATE assets SET root_id = ?, rel_path = ?, file_key = ?, status = 0 WHERE id = ?", rusqlite::params![managed, own.rel_path, st.file_key, asset]).map_err(|e| e.to_string())?;
        // edited since the original went
        if st.size as i64 != a.size || st.mtime != a.mtime {
            db.file_rewritten(asset, None, st.size as i64, st.mtime)?;
        }
        db.mark_store_dirty(&[asset])
    })?;
    Ok(Some(own))
}

/// Copy or move linked items into the library's store, into the directory of `target` (a folder each joins with its file, as a drop onto it does) or else of their first folder. Moving needs a location set to organize files. A copy out of an Eagle library is a hard link where the drive allows, as importing one is.
pub fn into_library(db: &mut Db, paths: &LibraryPaths, ids: &[AssetId], mode: Mode, target: Option<i64>, style: SuffixStyle) -> DbResult<Outcome> {
    let managed = managed_root(db, paths)?;
    let mut out = Outcome::default();
    for &id in ids {
        rest::step(|| false);
        let Some(a) = db.asset(id)? else { continue };
        let Some(root) = db.root(a.root_id) else { continue };
        if root.kind == RootKind::Managed {
            continue;
        }
        if a.deleted {
            out.problems.push(format!("{}: it is in the trash", a.name));
            continue;
        }
        let mode = if mode == Mode::Copy && crate::core::import::eagle::eagle_images_path(&root.path) { Mode::Link } else { mode };
        if mode == Mode::Move && root.access != RootAccess::Organize {
            out.problems.push(format!("{}: {} needs Full access in Settings › Storage to move its files (copy them instead, or change its access)", a.name, if root.label.is_empty() { &root.path } else { &root.label }));
            continue;
        }
        let members: Vec<AssetId> = db.members_of(id)?.into_iter().map(|p| p.id).collect();
        let mut own = None;
        if let Err(e) = std::iter::once(id).chain(members.iter().copied()).try_for_each(|m| make_way(db, paths, managed, m).map(|p| if m == id { own = p })) {
            db.mark_store_dirty(&[id])?;
            db.mark_store_dirty(&members)?;
            out.problems.push(format!("{}: {e}", a.name));
            continue;
        }
        if let Some(own) = own {
            if let Some(f) = target {
                db.add_to_folder(&[id], f)?;
            }
            bring_members(db, id, managed, &own.rel_path, mode, own.folder_id, &mut out.problems, &|db, dir, name| Ok(store::free_name(db, paths, dir, name, style)))?;
            out.moved.push(id);
            continue;
        }
        let folder: Option<i64> = target.or_else(|| db.conn.query_row("SELECT folder_id FROM asset_folders WHERE asset_id = ? ORDER BY folder_id LIMIT 1", [id], |r| r.get(0)).ok());
        let dir = store::folder_dir(db, paths, folder)?;
        let rel = store::free_for(db, paths, &dir, &a.name, style, &store::own_of(db, id, None));
        match move_item(db, id, managed, &rel, mode, folder, base_of(&rel)) {
            Ok(()) => {
                bring_members(db, id, managed, &rel, mode, folder, &mut out.problems, &|db, dir, name| Ok(store::free_name(db, paths, dir, name, style)))?;
                if mode == Mode::Link && filesystem::file_key(Path::new(&a.abs_path)).is_some_and(|k| filesystem::file_key(&store::abs(paths, &rel)) == Some(k)) {
                    out.linked += 1;
                }
                out.moved.push(id);
            }
            Err(e) => {
                db.mark_store_dirty(&[id])?;
                db.mark_store_dirty(&members)?;
                out.problems.push(e);
            }
        }
    }
    Ok(out)
}

/// The location holding `dir` (the innermost when locations nest).
pub fn location_of(db: &Db, dir: &Path) -> DbResult<Option<Root>> {
    let dir = filesystem::canonical(dir);
    Ok(db.roots()?.into_iter().filter(|r| r.kind == RootKind::Linked && dir.starts_with(filesystem::canonical(Path::new(&r.path)))).max_by_key(|r| r.path.len()))
}

/// Move items' files into `dir`, a folder inside one of the library's locations with Full access. Copied items leave the store and keep their library folders, whose links become links to the moved file; linked items need a source location with Full access too.
pub fn to_folder(db: &mut Db, ids: &[AssetId], dir: &Path, style: SuffixStyle) -> DbResult<Outcome> {
    let root = location_of(db, dir)?.ok_or("Choose a folder inside one of the library's locations.")?;
    require_organize(db, root.id)?;
    let canon_root = filesystem::canonical(Path::new(&root.path));
    let dir_rel = filesystem::rel_to_db(filesystem::canonical(dir).strip_prefix(&canon_root).unwrap_or(Path::new("")));
    let mut out = Outcome::default();
    for &id in ids {
        rest::step(|| false);
        let Some(a) = db.asset(id)? else { continue };
        let Some(from) = db.root(a.root_id) else { continue };
        if a.deleted {
            out.problems.push(format!("{}: it is in the trash", a.name));
            continue;
        }
        if from.kind == RootKind::Linked && from.access != RootAccess::Organize {
            out.problems.push(format!("{}: {} needs Full access in Settings › Storage to move its files", a.name, label_of(&from)));
            continue;
        }
        if from.id == root.id && parent_of(&a.rel_path) == dir_rel {
            continue;
        }
        to_dir(db, id, &a.name, root.id, &dir_rel, style, &mut out)?;
    }
    Ok(out)
}

/// Moves an item's file, and those grouped into it, into the directory `dir` of the location `root`.
fn to_dir(db: &mut Db, id: AssetId, name: &str, root: i64, dir: &str, style: SuffixStyle, out: &mut Outcome) -> DbResult<()> {
    let suffixes: Vec<(String, String)> = followers(db, id)?.into_iter().map(|(_, s, r)| (s, r)).collect();
    let rel = free_in_dir_with(db, root, dir, name, None, style, &suffixes)?;
    match move_item(db, id, root, &rel, Mode::Move, None, base_of(&rel)) {
        Ok(()) => {
            bring_members(db, id, root, &rel, Mode::Move, None, &mut out.problems, &|db, dir, name| free_in_dir(db, root, dir, name, None, style))?;
            out.moved.push(id);
        }
        Err(e) => out.problems.push(e),
    }
    Ok(())
}

/// Copies items' files into `dir`, a folder inside one of the library's locations with Full access: each copy is a new item with the metadata its original has now, and nothing changes about the original. Returns the new items.
pub fn copy_to_folder(db: &mut Db, paths: &LibraryPaths, ids: &[AssetId], dir: &Path, style: SuffixStyle) -> DbResult<Outcome> {
    let root = location_of(db, dir)?.ok_or("Choose a folder inside one of the library's locations.")?;
    let root = require_present(db, root.id)?;
    let dir_rel = filesystem::rel_to_db(filesystem::canonical(dir).strip_prefix(filesystem::canonical(Path::new(&root.path))).unwrap_or(Path::new("")));
    let mut out = Outcome::default();
    for &id in ids {
        rest::step(|| false);
        let Some(a) = db.asset(id)? else { continue };
        if a.deleted {
            out.problems.push(format!("{}: it is in the trash", a.name));
            continue;
        }
        if db.root_away(&root) {
            out.problems.push(format!("The rest wasn't copied because {} is offline.", label_of(&root)));
            break;
        }
        match copy_item(db, paths, &a, &root, &dir_rel, style) {
            Ok(copy) => out.moved.push(copy),
            Err(e) => out.problems.push(e),
        }
    }
    Ok(out)
}

/// One item's file and those grouped into it, copied into the directory `dir` of the location `root` as a new item.
fn copy_item(db: &mut Db, paths: &LibraryPaths, a: &Asset, root: &Root, dir: &str, style: SuffixStyle) -> DbResult<AssetId> {
    let meta = export::transfer_json(db, Some(paths), std::slice::from_ref(a)).pop().map(|(_, m)| m).unwrap_or_default();
    let thumb = import::load_transferred_thumb(&meta);
    let suffixes: Vec<(String, String)> = followers(db, a.id)?.into_iter().map(|(_, s, r)| (s, r)).collect();
    let rel = free_in_dir_with(db, root.id, dir, &a.name, None, style, &suffixes)?;
    let file = copy_file(root, Path::new(&a.abs_path), &rel, &a.name)?;
    let id = db.tx(|db| {
        let id = db.insert_scanned(root.id, &file)?;
        if let Some(t) = &thumb {
            import::apply_transferred_thumb(db, paths, id, t)?;
        }
        import::apply_incoming(db, id, &meta)?;
        if !root.auto_tags.is_empty() {
            db.add_tags_new(&[id], &root.auto_tags)?;
        }
        Ok(id)
    })?;
    import::copy_members(db, a.id, id, &mut |db, src, name| {
        let rel = free_in_dir(db, root.id, dir, name, None, style)?;
        let file = copy_file(root, src, &rel, name)?;
        db.insert_scanned(root.id, &file)
    })?;
    Ok(id)
}

/// Copies a file to `rel` in a location and reads there what its row holds.
fn copy_file(root: &Root, src: &Path, rel: &str, name: &str) -> DbResult<ScannedFile> {
    if !src.exists() {
        return Err(format!("{name} is missing"));
    }
    let dst = filesystem::db_to_abs(&root.path, rel);
    store::disk::copy_verified(src, &dst).and_then(|_| filesystem::stat(&dst)).map(|st| scan::scanned(Path::new(&root.path), &dst, &st)).map_err(|e| format!("{name}: {e}"))
}

/// Rename a linked item's file in place to match its name, in a location set to organize files.
pub fn follow_name(db: &mut Db, asset: AssetId, style: SuffixStyle) -> DbResult<bool> {
    let Some(a) = db.asset(asset)? else { return Ok(false) };
    let Some(root) = db.root(a.root_id) else { return Ok(false) };
    if root.kind != RootKind::Linked || root.access != RootAccess::Organize || a.deleted {
        return Ok(false);
    }
    let mut moved = false;
    // the names differ only after a rename in Curio; one of the file's own that `clean_name` would change stays
    if base_of(&a.rel_path) != a.name && Path::new(&a.abs_path).exists() {
        let suffixes: Vec<(String, String)> = followers(db, asset)?.into_iter().map(|(_, s, r)| (s, r)).collect();
        let to = free_in_dir_with(db, root.id, parent_of(&a.rel_path), &a.name, Some(&a.rel_path), style, &suffixes)?;
        if to == a.rel_path {
            db.set_file_name(asset, base_of(&a.rel_path))?;
        } else {
            move_item(db, asset, root.id, &to, Mode::Move, None, base_of(&to))?;
        }
        moved = true;
    }
    // the files grouped into it take its stem; one that couldn't before tries again
    let item_rel: String = db.conn.query_row("SELECT rel_path FROM assets WHERE id = ?", [asset], |r| r.get(0)).map_err(|e| e.to_string())?;
    for (m, suffix, rel) in followers(db, asset)? {
        let want = format!("{}{suffix}", crate::core::grouping::companions::stem(base_of(&item_rel)));
        let at = join(parent_of(&item_rel), &want);
        let here = abs_in(db, root.id, &rel)?;
        if crate::core::db::fold_path(&at) == crate::core::db::fold_path(&rel) || !here.exists() || db.asset(m)?.is_none_or(|x| x.root_id != root.id) {
            continue;
        }
        let to = free_in_dir(db, root.id, parent_of(&item_rel), &want, Some(&rel), style)?;
        match move_item(db, m, root.id, &to, Mode::Move, None, base_of(&to)) {
            Ok(()) => moved = true,
            Err(e) => logging::warn(&format!("{rel} couldn't follow its item's name: {e}")),
        }
    }
    Ok(moved)
}

// ------------------------------------------------------------------ location folder operations & cross-moves

fn require_organize(db: &Db, root_id: i64) -> DbResult<Root> {
    let r = db.root(root_id).ok_or_else(|| format!("no location {root_id}"))?;
    if r.kind != RootKind::Linked {
        return Err("Not an external location.".into());
    }
    if r.access != RootAccess::Organize {
        return Err(format!("{} needs Full access in Settings › Storage to organize files and folders.", label_of(&r)));
    }
    Ok(r)
}

fn label_of(r: &Root) -> &str {
    if r.label.is_empty() { &r.path } else { &r.label }
}

/// The place on disk of a location's folder that is renamed, moved or deleted as a whole. Another location inside refuses that: its files would go along whatever its access allows, and its path would lead nowhere. Inside another location, that one's access counts.
fn whole_dir(db: &Db, root: &Root, rel: &str) -> Result<PathBuf, Said> {
    let dir = filesystem::db_to_abs(&root.path, rel);
    let (at, top) = (compared(&dir), compared(Path::new(&root.path)));
    for other in db.roots()?.into_iter().filter(|r| r.id != root.id) {
        let path = compared(Path::new(&other.path));
        if path.starts_with(&at) {
            let name = base_of(rel);
            return Err(if other.listed {
                let location = label_of(&other);
                Said::new("errors.locations.holdsLocation", json!({"name": name, "location": location}), format!("\"{name}\" wasn't changed because it holds the location \"{location}\", whose files would go with it."))
            } else {
                Said::new("errors.locations.holdsFiles", json!({"name": name, "path": other.path}), format!("\"{name}\" wasn't changed because the library has other files in {}, which would go with it.", other.path))
            });
        }
        if other.listed && path.starts_with(&top) && at.starts_with(&path) {
            require_organize(db, other.id)?;
        }
    }
    Ok(dir)
}

fn offline(r: &Root) -> String {
    format!("{} is offline. Connect its drive and try again.", label_of(r))
}

/// A location to make folders in or empty, which must be there: folders made where its drive belongs would be hidden once it is back.
fn require_present(db: &Db, root_id: i64) -> DbResult<Root> {
    let r = require_organize(db, root_id)?;
    if db.root_away(&r) {
        return Err(offline(&r));
    }
    Ok(r)
}

fn clean_dir_name(raw: &str) -> DbResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err("Invalid folder name.".into());
    }
    let clean = store::clean_name(trimmed, true);
    if clean.is_empty() || clean == "." || clean == ".." {
        return Err("Invalid folder name.".into());
    }
    Ok(clean)
}

/// Refuses a place for a folder where assets whose files are gone still have their paths: the files coming there would be taken for theirs.
fn require_unclaimed(db: &Db, from_root: i64, from_rel: &str, to_root: i64, to_rel: &str) -> Result<(), Said> {
    let sql = format!("SELECT count(DISTINCT COALESCE(part_of, id)) FROM assets WHERE root_id = ?1 AND {} AND NOT (root_id = ?3 AND substr(rel_path, 1, length(?4)) = ?4)", BELOW.replace('?', "?2"));
    let n: i64 = db.conn.query_row(&sql, rusqlite::params![to_root, below(to_rel), from_root, format!("{from_rel}/")], |r| r.get(0)).map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(());
    }
    let text = if n == 1 {
        format!("\"{to_rel}\" still has 1 missing asset. Locate its file, or delete it and empty the trash, then try again.")
    } else {
        format!("\"{to_rel}\" still has {n} missing assets. Locate their files, or delete them and empty the trash, then try again.")
    };
    Err(Said::new("errors.locations.pathsTaken", json!({"folder": to_rel, "count": n}), text))
}

/// Update `assets.rel_path`, `forgotten_files.rel_path` and `root_dirs` after a directory moved or was renamed on disk. When the database refuses, the directory goes back, or a scan would give its files to other items.
fn rewrite_dir_rows(db: &mut Db, from_root: i64, from_rel: &str, to_root: i64, to_rel: &str) -> DbResult<Vec<AssetId>> {
    let from_rel = from_rel.trim_matches('/');
    let to_rel = to_rel.trim_matches('/');
    let below = below(from_rel);
    let prefix = format!("{from_rel}/");
    let mut ids = Vec::new();
    db.tx(|db| {
        let rows: Vec<(AssetId, String)> = {
            let mut st = db.conn.prepare(&format!("SELECT id, rel_path FROM assets WHERE root_id = ? AND {BELOW}")).map_err(|e| e.to_string())?;
            let q = st.query_map(rusqlite::params![from_root, below], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
            q.filter_map(|r| r.ok()).collect()
        };
        let mut upd = db.conn.prepare_cached("UPDATE assets SET root_id = ?, rel_path = ? WHERE id = ?").map_err(|e| e.to_string())?;
        for (id, rel) in &rows {
            if let Some(rest) = rel.strip_prefix(&prefix) {
                let next = join(to_rel, rest);
                upd.execute(rusqlite::params![to_root, next, id]).map_err(|e| e.to_string())?;
                ids.push(*id);
            }
        }
        drop(upd);
        let frows: Vec<(String, i64, Option<i64>)> = {
            let mut st = db.conn.prepare(&format!("SELECT rel_path, size, mtime FROM forgotten_files WHERE root_id = ? AND {BELOW}")).map_err(|e| e.to_string())?;
            let q = st.query_map(rusqlite::params![from_root, below], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(|e| e.to_string())?;
            q.filter_map(|r| r.ok()).collect()
        };
        if !frows.is_empty() {
            db.conn.execute(&format!("DELETE FROM forgotten_files WHERE root_id = ? AND {BELOW}"), rusqlite::params![from_root, below]).map_err(|e| e.to_string())?;
            for (rel, size, mtime) in &frows {
                if let Some(rest) = rel.strip_prefix(&prefix) {
                    forget(db, to_root, &join(to_rel, rest), *size, *mtime)?;
                }
            }
        }
        db.move_root_dir_tree(from_root, from_rel, to_root, to_rel)?;
        if !ids.is_empty() {
            db.touch(&ids)?;
        }
        Ok(())
    })
    .inspect_err(|_| {
        let back = abs_in(db, to_root, to_rel).and_then(|at| rename(&at, &abs_in(db, from_root, from_rel)?).map_err(|e| e.to_string()));
        if let Err(e) = back {
            logging::error(&format!("the folder {to_rel} couldn't go back to {from_rel}: {e}"));
        }
    })?;
    Ok(ids)
}

/// Create a new subfolder inside a Full-access location on disk and record it in `root_dirs`.
pub fn create_dir(db: &mut Db, root_id: i64, parent: &str, name: &str) -> DbResult<String> {
    let root = require_present(db, root_id)?;
    let clean = clean_dir_name(name)?;
    let rel = join(parent.trim_matches('/'), &clean);
    let abs = filesystem::db_to_abs(&root.path, &rel);
    if abs.symlink_metadata().is_ok() {
        return Err(format!("A folder named \"{clean}\" already exists."));
    }
    std::fs::create_dir_all(&abs).map_err(|e| format!("Couldn't create \"{clean}\": {e}"))?;
    db.tx(|db| {
        db.add_root_dir(root_id, &rel)?;
        Ok(())
    })?;
    Ok(rel)
}

/// Rename a subfolder inside a Full-access location on disk, updating every descendant asset's path without touching UUIDs or metadata.
pub fn rename_dir(db: &mut Db, root_id: i64, rel: &str, new_name: &str) -> Result<(String, Vec<AssetId>), Said> {
    let root = require_organize(db, root_id)?;
    let rel = rel.trim_matches('/');
    if rel.is_empty() {
        return Err("Cannot rename the location itself.".into());
    }
    let clean = clean_dir_name(new_name)?;
    let new_rel = join(parent_of(rel), &clean);
    if new_rel == rel {
        return Ok((new_rel, vec![]));
    }
    let src = whole_dir(db, &root, rel)?;
    let dst = whole_dir(db, &root, &new_rel)?;
    if !src.is_dir() {
        return Err(format!("Folder \"{rel}\" was not found on disk.").into());
    }
    let case_only = crate::core::db::fold_path(&new_rel) == crate::core::db::fold_path(rel);
    if !case_only && dst.symlink_metadata().is_ok() {
        return Err(format!("A folder named \"{clean}\" already exists.").into());
    }
    require_unclaimed(db, root_id, rel, root_id, &new_rel)?;
    rename(&src, &dst).map_err(|e| format!("Couldn't rename folder: {e}"))?;
    let ids = rewrite_dir_rows(db, root_id, rel, root_id, &new_rel)?;
    Ok((new_rel, ids))
}

/// Delete a subfolder inside a Full-access location by sending it to the OS Recycle Bin and purging its index entries.
pub fn delete_dir(db: &mut Db, root_id: i64, rel: &str) -> Result<Vec<AssetId>, Said> {
    let root = require_organize(db, root_id)?;
    let rel = rel.trim_matches('/');
    if rel.is_empty() {
        return Err("Cannot delete the location root folder.".into());
    }
    let abs = whole_dir(db, &root, rel)?;
    if db.root_away(&root) {
        return Err(format!("\"{rel}\" wasn't deleted because {} is offline.", label_of(&root)).into());
    }
    if abs.exists() {
        filesystem::to_recycle_bin(&abs).map_err(|e| format!("Couldn't move folder to the Recycle Bin: {e}"))?;
    }
    Ok(db.purge_root_dir(root_id, rel)?)
}

/// Prune empty directories under `dir` (and `dir` itself) bottom-up; returns their relative paths under `root_path` that were removed.
fn prune_empty_under(root_path: &Path, dir: &Path) -> Vec<String> {
    let mut dirs: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_dir())
        .map(|e| e.into_path())
        .collect();
    dirs.sort_by(|a, b| b.components().count().cmp(&a.components().count()));
    let mut removed = Vec::new();
    for d in dirs {
        if std::fs::remove_dir(&d).is_ok() {
            let rel = filesystem::rel_to_db(d.strip_prefix(root_path).unwrap_or(&d));
            if !rel.is_empty() {
                removed.push(rel);
            }
        }
    }
    removed
}

/// The files of a folder that aren't an item's: ones the library was told to forget, and ones it doesn't list. Those waiting for the Recycle Bin are left to it, and what can't go along is said in `problems`, as not `done`.
fn other_files(db: &Db, root: &Root, dir: &str, done: &str, problems: &mut Vec<String>) -> DbResult<Vec<String>> {
    let going: std::collections::HashSet<String> = db.file_ops(Some("recycle"), Some("pending"), i64::MAX)?.into_iter().filter(|op| op.root_id == root.id).map(|op| op.rel_path).collect();
    let mut out = Vec::new();
    let mut walk = walkdir::WalkDir::new(filesystem::db_to_abs(&root.path, dir)).follow_links(false).into_iter();
    while let Some(entry) = walk.next() {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                problems.push(format!("Part of \"{dir}\" wasn't {done}: {e}"));
                continue;
            }
        };
        let rel = filesystem::rel_to_db(entry.path().strip_prefix(&root.path).unwrap_or(entry.path()));
        if entry.file_type().is_dir() {
            // it may be open, and copied file by file it could come out broken
            if rel.ends_with(LIBRARY_SUFFIX) {
                problems.push(format!("\"{rel}\" wasn't {done} because it is a library."));
                walk.skip_current_dir();
            }
        } else if !entry.file_type().is_file() {
            problems.push(format!("\"{rel}\" wasn't {done} because it is a link."));
        } else if !going.contains(&rel) && db.asset_at(root.id, &rel).is_none() {
            out.push(rel);
        }
    }
    Ok(out)
}

/// Moves a file that isn't an item's to another drive. One the library was told to forget (`forgotten`: its size and time then) stays forgotten there.
fn move_other(db: &mut Db, from: &Root, rel: &str, to: &Root, to_rel: &str, forgotten: Option<(i64, Option<i64>)>) -> DbResult<()> {
    let (src, dst) = (filesystem::db_to_abs(&from.path, rel), filesystem::db_to_abs(&to.path, to_rel));
    let copied = filesystem::stat(&src).and_then(|st| store::disk::copy_verified(&src, &dst).and_then(|_| Ok((st, filesystem::stat(&dst)?))));
    let (st, there) = copied.map_err(|e| format!("\"{rel}\" wasn't moved: {e}"))?;
    db.tx(|db| {
        if crate::core::scan::is_forgotten(forgotten, &st) {
            db.conn.execute("DELETE FROM forgotten_files WHERE root_id = ? AND rel_path = ?", rusqlite::params![from.id, rel]).map_err(|e| e.to_string())?;
            forget(db, to.id, to_rel, there.size as i64, there.mtime)?;
        }
        store::journal::recycle_copied(db, from.id, rel, &st, to.id, to_rel)
    })
}

/// Move a subfolder within a Full-access location or across two Full-access locations.
pub fn move_dir(db: &mut Db, from_root: i64, from_rel: &str, to_root: i64, to_parent: &str, style: SuffixStyle) -> Result<(String, Vec<AssetId>, Vec<String>), Said> {
    let src_root = require_organize(db, from_root)?;
    let dst_root = require_present(db, to_root)?;
    let from_rel = from_rel.trim_matches('/');
    let to_parent = to_parent.trim_matches('/');
    if from_rel.is_empty() {
        return Err("Cannot move a location root itself.".into());
    }
    if from_root == to_root && (to_parent == from_rel || to_parent.starts_with(&format!("{from_rel}/"))) {
        return Err("Cannot move a folder into itself.".into());
    }
    let name = base_of(from_rel);
    let to_rel = join(to_parent, name);
    if from_root == to_root && crate::core::db::fold_path(&to_rel) == crate::core::db::fold_path(from_rel) {
        return Ok((from_rel.to_string(), vec![], vec![]));
    }
    let src = whole_dir(db, &src_root, from_rel)?;
    let dst = whole_dir(db, &dst_root, &to_rel)?;
    if !src.is_dir() {
        return Err(format!("Folder \"{from_rel}\" was not found on disk.").into());
    }
    if dst.symlink_metadata().is_ok() {
        return Err(format!("A folder named \"{name}\" already exists there.").into());
    }
    require_unclaimed(db, from_root, from_rel, to_root, &to_rel)?;
    match rename(&src, &dst) {
        Ok(()) => {
            let ids = rewrite_dir_rows(db, from_root, from_rel, to_root, &to_rel)?;
            Ok((to_rel, ids, vec![]))
        }
        Err(e) if crosses_devices(&e) => {
            // cross-drive: mirror empty/non-empty dirs, move every top-level asset (what is in the trash too) + companions and then the files that aren't items with verification, then prune emptied source dirs
            std::fs::create_dir_all(&dst).map_err(|e| format!("Couldn't create destination folder: {e}"))?;
            let subdirs: Vec<String> = db.root_dirs(from_root)?.into_iter().map(|(p, _)| p).filter(|p| p == from_rel || p.starts_with(&format!("{from_rel}/"))).collect();
            let prefix = format!("{from_rel}/");
            db.tx(|db| {
                db.add_root_dir(to_root, &to_rel)?;
                for d in &subdirs {
                    if let Some(rest) = d.strip_prefix(&prefix) {
                        let sub_rel = join(&to_rel, rest);
                        let _ = std::fs::create_dir_all(filesystem::db_to_abs(&dst_root.path, &sub_rel));
                        db.add_root_dir(to_root, &sub_rel)?;
                    }
                }
                Ok(())
            })?;
            let below = below(from_rel);
            // one grouped into an item elsewhere has nothing here to go along with
            let items: Vec<(AssetId, String)> = {
                let here = format!("root_id = ? AND {BELOW}");
                let mut st = db.conn.prepare(&format!("SELECT id, rel_path FROM assets WHERE {here} AND (part_of IS NULL OR part_of NOT IN (SELECT id FROM assets WHERE {here}))")).map_err(|e| e.to_string())?;
                let q = st.query_map(rusqlite::params![from_root, below, from_root, below], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
                q.filter_map(|r| r.ok()).collect()
            };
            let mut out = Outcome::default();
            let others = other_files(db, &src_root, from_rel, "moved", &mut out.problems)?;
            let mut forgotten = db.forgotten(from_root)?;
            forgotten.extend(db.recycling(from_root)?);
            let rest = items.into_iter().map(|(id, rel)| (Some(id), rel)).chain(others.into_iter().map(|rel| (None, rel)));
            for (id, rel) in rest {
                if db.root_away(&dst_root) {
                    out.problems.push(format!("The rest of \"{name}\" wasn't moved because {} is offline.", label_of(&dst_root)));
                    break;
                }
                let new_rel = join(&to_rel, rel.strip_prefix(&prefix).unwrap_or(&rel));
                let Some(id) = id else {
                    if let Err(e) = move_other(db, &src_root, &rel, &dst_root, &new_rel, forgotten.get(&rel).copied()) {
                        out.problems.push(e);
                    }
                    continue;
                };
                let Some(a) = db.asset(id)? else { continue };
                // nothing is left to move of one in the trash whose file is gone
                if a.deleted && !Path::new(&a.abs_path).exists() {
                    continue;
                }
                let _ = std::fs::create_dir_all(filesystem::db_to_abs(&dst_root.path, parent_of(&new_rel)));
                to_dir(db, id, &a.name, to_root, parent_of(&new_rel), style, &mut out)?;
            }
            let Outcome { moved, problems, .. } = out;
            if problems.is_empty() {
                store::journal::remove_when_empty(db, from_root, from_rel)?;
                let gone = prune_empty_under(Path::new(&src_root.path), &src);
                db.tx(|db| {
                    for g in &gone {
                        db.remove_root_dir_tree(from_root, g)?;
                    }
                    Ok(())
                })?;
            }
            Ok((to_rel, moved, problems))
        }
        Err(e) => Err(format!("Couldn't move folder: {e}").into()),
    }
}

/// Copies a folder of a location, with the folders in it, into another place with Full access: its items as new ones, and the files that are no item's as they are. What is in the trash stays out. Returns the folder's path there, the new items and what couldn't be copied.
pub fn copy_dir(db: &mut Db, paths: &LibraryPaths, from_root: i64, from_rel: &str, to_root: i64, to_parent: &str, style: SuffixStyle) -> Result<(String, Vec<AssetId>, Vec<String>), Said> {
    let src_root = db.root(from_root).ok_or_else(|| format!("no location {from_root}"))?;
    let dst_root = require_present(db, to_root)?;
    let from_rel = from_rel.trim_matches('/');
    let to_parent = to_parent.trim_matches('/');
    if from_rel.is_empty() {
        return Err("Choose a folder inside the location.".into());
    }
    let src = filesystem::db_to_abs(&src_root.path, from_rel);
    let to_rel = join(to_parent, base_of(from_rel));
    let dst = whole_dir(db, &dst_root, &to_rel)?;
    if compared(&dst).starts_with(compared(&src)) {
        return Err("Cannot copy a folder into itself.".into());
    }
    if !src.is_dir() {
        return Err(format!("Folder \"{from_rel}\" was not found on disk.").into());
    }
    if dst.symlink_metadata().is_ok() {
        return Err(format!("A folder named \"{}\" already exists there.", base_of(from_rel)).into());
    }
    require_unclaimed(db, from_root, from_rel, to_root, &to_rel)?;
    let prefix = format!("{from_rel}/");
    let there = |rel: &str| rel.strip_prefix(&prefix).map_or_else(|| to_rel.clone(), |rest| join(&to_rel, rest));
    let mut out = Outcome::default();
    let others = other_files(db, &src_root, from_rel, "copied", &mut out.problems)?;
    let mut dirs: Vec<String> = db.root_dirs(from_root)?.into_iter().map(|(p, _)| p).filter(|p| p.starts_with(&prefix)).map(|p| there(&p)).collect();
    dirs.insert(0, to_rel.clone());
    for d in &dirs {
        std::fs::create_dir_all(filesystem::db_to_abs(&dst_root.path, d)).map_err(|e| format!("Couldn't create \"{d}\": {e}"))?;
    }
    db.tx(|db| dirs.iter().try_for_each(|d| db.add_root_dir(to_root, d).map(|_| ())))?;
    let items: Vec<(AssetId, String)> = {
        let here = format!("root_id = ? AND {BELOW} AND deleted = 0");
        let mut st = db.conn.prepare(&format!("SELECT id, rel_path FROM assets WHERE {here} AND (part_of IS NULL OR part_of NOT IN (SELECT id FROM assets WHERE {here}))")).map_err(|e| e.to_string())?;
        let below = below(from_rel);
        let q = st.query_map(rusqlite::params![from_root, below, from_root, below], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
        q.filter_map(|r| r.ok()).collect()
    };
    for (id, rel) in items {
        let to = there(&rel);
        let r = copy_to_folder(db, paths, &[id], &filesystem::db_to_abs(&dst_root.path, parent_of(&to)), style)?;
        out.moved.extend(r.moved);
        out.problems.extend(r.problems);
        if db.root_away(&dst_root) {
            return Ok((to_rel, out.moved, out.problems));
        }
    }
    let forgotten = db.forgotten(from_root)?;
    for rel in others {
        let (from, to) = (filesystem::db_to_abs(&src_root.path, &rel), there(&rel));
        let dst = filesystem::db_to_abs(&dst_root.path, &to);
        // copied beside the items already, as a file grouped into one
        if dst.symlink_metadata().is_ok() {
            continue;
        }
        let copied = store::disk::copy_verified(&from, &dst).and_then(|_| Ok((filesystem::stat(&from)?, filesystem::stat(&dst)?)));
        match copied {
            Ok((st, now)) if scan::is_forgotten(forgotten.get(&rel).copied(), &st) => forget(db, to_root, &to, now.size as i64, now.mtime)?,
            Ok(_) => {}
            Err(e) => out.problems.push(format!("\"{rel}\" wasn't copied: {e}")),
        }
    }
    Ok((to_rel, out.moved, out.problems))
}

/// What becomes of the files of a location's folder that is taken into the library's folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bring {
    /// They stay the location's, and its items join the folders.
    Link,
    Copy,
    Move,
}

/// Takes a location's folder with everything in it into the library as a folder of the same name, or a whole location (an empty `from_rel`) as one with its name. Returns that folder; an Eagle library's items go to the folders they have, as its directories hold one item each.
pub fn location_dir_to_library(db: &mut Db, paths: &LibraryPaths, from_root: i64, from_rel: &str, target_folder: Option<i64>, bring: Bring, style: SuffixStyle) -> Result<(Option<i64>, Outcome), Said> {
    let root = if bring == Bring::Move { require_present(db, from_root)? } else { db.root(from_root).ok_or_else(|| format!("no location {from_root}"))? };
    let from_rel = from_rel.trim_matches('/');
    let whole = from_rel.is_empty();
    if whole && bring == Bring::Link {
        return Err("Choose a folder inside the location.".into());
    }
    if bring == Bring::Copy && db.root_away(&root) {
        return Err(offline(&root).into());
    }
    if bring == Bring::Move && !whole {
        whole_dir(db, &root, from_rel)?;
    }
    let prefix = if whole { String::new() } else { format!("{from_rel}/") };
    let items: Vec<(AssetId, String)> = {
        let under = if whole { "?2 IS NOT NULL".to_string() } else { BELOW.replace('?', "?2") };
        let mut st = db.conn.prepare(&format!("SELECT id, rel_path FROM assets WHERE root_id = ?1 AND {under} AND part_of IS NULL AND deleted = 0")).map_err(|e| e.to_string())?;
        let q = st.query_map(rusqlite::params![from_root, below(from_rel)], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
        q.filter_map(|r| r.ok()).collect()
    };
    let mut out = Outcome::default();
    if crate::core::import::eagle::eagle_images_path(&root.path) && bring != Bring::Link {
        let ids: Vec<AssetId> = items.into_iter().map(|(id, _)| id).collect();
        let out = into_library(db, paths, &ids, if bring == Bring::Move { Mode::Move } else { Mode::Copy }, target_folder, style)?;
        return Ok((target_folder, out));
    }
    let top_name = match Path::new(&root.path).file_name() {
        _ if !whole => base_of(from_rel).to_string(),
        Some(dir) if root.label.is_empty() => dir.to_string_lossy().to_string(),
        _ => label_of(&root).to_string(),
    };
    let subdirs: Vec<String> = db.root_dirs(from_root)?.into_iter().filter_map(|(p, _)| p.strip_prefix(&prefix).map(String::from)).collect();
    let mut folder_map: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    let top_id = db.tx(|db| {
        let top = match db.child_folder(target_folder, &top_name)? {
            Some(id) => id,
            None => db.create_folder(&top_name, target_folder)?,
        };
        folder_map.insert(String::new(), top);
        for rest in &subdirs {
            let mut at = top;
            let mut built = String::new();
            for part in rest.split('/').filter(|s| !s.is_empty()) {
                built = join(&built, part);
                if let Some(&id) = folder_map.get(&built) {
                    at = id;
                } else {
                    let id = match db.child_folder(Some(at), part)? {
                        Some(id) => id,
                        None => db.create_folder(part, Some(at))?,
                    };
                    folder_map.insert(built.clone(), id);
                    at = id;
                }
            }
        }
        Ok(top)
    })?;
    let mut by_folder: std::collections::BTreeMap<i64, Vec<AssetId>> = std::collections::BTreeMap::new();
    for (id, rel) in items {
        let sub = parent_of(&rel).strip_prefix(&prefix).unwrap_or("");
        let fid = *folder_map.get(sub).unwrap_or(&top_id);
        by_folder.entry(fid).or_default().push(id);
    }
    for (fid, ids) in by_folder {
        if bring == Bring::Link {
            db.tx(|db| db.add_to_folder(&ids, fid))?;
            out.moved.extend(ids);
        } else {
            let r = into_library(db, paths, &ids, if bring == Bring::Move { Mode::Move } else { Mode::Copy }, Some(fid), style)?;
            out.moved.extend(r.moved);
            out.problems.extend(r.problems);
            out.linked += r.linked;
        }
    }
    if bring == Bring::Move && !whole && out.problems.is_empty() {
        let src = filesystem::db_to_abs(&root.path, from_rel);
        store::journal::remove_when_empty(db, from_root, from_rel)?;
        let gone = prune_empty_under(Path::new(&root.path), &src);
        db.tx(|db| {
            for g in &gone {
                db.remove_root_dir_tree(from_root, g)?;
            }
            Ok(())
        })?;
    }
    Ok((Some(top_id), out))
}

/// Removes a location whose files were all taken into the library: one without items left, in the trash either, and, where they moved, without originals still to go to the Recycle Bin. Its folders left empty on disk go too after a move, but not itself. Returns whether the location went.
pub fn remove_taken(db: &mut Db, root_id: i64, moved: bool) -> DbResult<bool> {
    let Some(root) = db.root(root_id) else { return Ok(false) };
    if moved {
        let stop = std::sync::atomic::AtomicBool::new(false);
        while store::journal::run_recycles(db, 500, &stop)?.2 {}
    }
    let left: bool = db.conn.query_row("SELECT EXISTS(SELECT 1 FROM assets WHERE root_id = ?1) OR EXISTS(SELECT 1 FROM file_ops WHERE root_id = ?1)", [root_id], |r| r.get(0)).map_err(|e| e.to_string())?;
    if left {
        return Ok(false);
    }
    let top = compared(Path::new(&root.path));
    // the folder of another location inside may be one of the empty ones
    if moved && !db.roots()?.iter().any(|r| r.id != root_id && compared(Path::new(&r.path)).starts_with(&top)) {
        for dir in std::fs::read_dir(&root.path).into_iter().flatten().flatten().filter(|d| d.file_type().is_ok_and(|t| t.is_dir())) {
            prune_empty_under(Path::new(&root.path), &dir.path());
        }
    }
    db.remove_root(root_id, true)?;
    Ok(true)
}

/// Copy a Library folder (and its subfolders) onto disk inside a Full-access location, or with `move_files` move it, keeping other library-folder links intact and removing source library folders once all their items moved.
pub fn library_folder_to_location(db: &mut Db, paths: &LibraryPaths, folder_id: i64, to_root: i64, to_parent: &str, move_files: bool, style: SuffixStyle) -> DbResult<(String, Outcome, bool)> {
    let dst_root = require_present(db, to_root)?;
    let folders = db.folders()?;
    let root_folder = folders.iter().find(|f| f.id == folder_id).ok_or("no such folder")?.clone();
    // collect subtree in parent-before-child order
    let mut subtree: Vec<(i64, String)> = Vec::new();
    let base_name = clean_dir_name(&root_folder.name).unwrap_or_else(|_| store::clean_name(&root_folder.name, true));
    let to_parent = to_parent.trim_matches('/');
    let mut top_rel = join(to_parent, &base_name);
    let mut n = 1;
    while filesystem::db_to_abs(&dst_root.path, &top_rel).symlink_metadata().is_ok() {
        n += 1;
        top_rel = join(to_parent, &style.apply(&base_name, n));
    }
    let mut queue = std::collections::VecDeque::from([(folder_id, top_rel.clone())]);
    while let Some((fid, rel)) = queue.pop_front() {
        subtree.push((fid, rel.clone()));
        for child in folders.iter().filter(|f| f.parent_id == Some(fid)) {
            let cname = clean_dir_name(&child.name).unwrap_or_else(|_| store::clean_name(&child.name, true));
            queue.push_back((child.id, join(&rel, &cname)));
        }
    }
    for (_, rel) in &subtree {
        let abs = filesystem::db_to_abs(&dst_root.path, rel);
        std::fs::create_dir_all(&abs).map_err(|e| format!("Couldn't create \"{rel}\": {e}"))?;
    }
    db.tx(|db| {
        for (_, rel) in &subtree {
            db.add_root_dir(to_root, rel)?;
        }
        Ok(())
    })?;
    let mut out = Outcome::default();
    let mut moved_set = std::collections::HashSet::new();
    for (fid, rel) in &subtree {
        let ids: Vec<AssetId> = {
            let mut st = db.conn.prepare("SELECT a.id FROM assets a JOIN asset_folders af ON af.asset_id = a.id WHERE af.folder_id = ? AND a.part_of IS NULL AND a.deleted = 0").map_err(|e| e.to_string())?;
            let q = st.query_map([fid], |r| r.get(0)).map_err(|e| e.to_string())?;
            q.filter_map(|r| r.ok()).collect()
        };
        if ids.is_empty() {
            continue;
        }
        let target_abs = filesystem::db_to_abs(&dst_root.path, rel);
        let r = if move_files { to_folder(db, &ids, &target_abs, style)? } else { copy_to_folder(db, paths, &ids, &target_abs, style)? };
        for id in &r.moved {
            moved_set.insert((*fid, *id));
        }
        out.moved.extend(r.moved);
        out.problems.extend(r.problems);
    }
    if !move_files {
        return Ok((top_rel, out, false));
    }
    // remove moved items from the moved library folders (preserving any memberships in other library folders), and delete emptied moved library folders bottom-up
    let mut removed_all = true;
    db.tx(|db| {
        for (fid, id) in &moved_set {
            db.remove_from_folder(&[*id], *fid)?;
        }
        for (fid, _) in subtree.iter().rev() {
            let left: i64 = db.conn.query_row("SELECT count(*) FROM asset_folders WHERE folder_id = ?", [fid], |r| r.get(0)).unwrap_or(1);
            let kids: i64 = db.conn.query_row("SELECT count(*) FROM folders WHERE parent_id = ?", [fid], |r| r.get(0)).unwrap_or(1);
            if left == 0 && kids == 0 {
                db.delete_folder(*fid)?;
            } else {
                removed_all = false;
            }
        }
        Ok(())
    })?;
    out.moved.sort_unstable();
    out.moved.dedup();
    Ok((top_rel, out, removed_all))
}

