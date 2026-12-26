//! Changes made in the managed store (`files/`) outside Curio: Explorer renames, moves and deletes, files dropped in by hand, and editors that save by replacing a file.
//!
//! Files are matched to placements by filesystem identity. A file moved or renamed takes its placement, folder membership and (renamed) item name along; a directory moved or renamed takes its library folder along, a new one becomes a folder and a deleted one leaves its folder missing with what it holds; a deleted file leaves its folder, or marks its item missing when it was the item's last; a new file joins the folder of its directory; a placement whose file was replaced makes the item's other placements links to the new file.
//! The links of an item indexed in place are views of its location file: renaming one doesn't rename the item, deleting one only takes the item out of that folder, and a replaced one is settled by the store's next pass over the item.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::core::db::{fold_path, Db, DbResult};
use crate::core::system::{filesystem, phone};
use crate::core::import::managed_root;
use crate::core::library::paths::LibraryPaths;
use crate::core::system::logging;
use crate::core::model::{AssetId, Availability, Placement};
use crate::core::store::disk::Entries;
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
    /// Folders were made, moved, renamed, or are missing or back.
    pub folders: bool,
    /// New files still being written: look at these again in a moment.
    pub unsettled: Vec<PathBuf>,
    pub problems: Vec<String>,
}

impl Reconciled {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.adopted.is_empty() && !self.folders
    }
}

/// Directories on disk with their identities.
type Dirs = HashMap<String, Option<String>>;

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

/// Files and directories (with their identities) under `dir` (store-relative, `""` = all of it), our own temporaries and hidden entries left out; `.trash` is walked too, for its files. `unread` takes what couldn't be read, which says nothing about the files there.
fn walk(paths: &LibraryPaths, dir: &str, out: &mut HashMap<String, OnDisk>, dirs: &mut Dirs, unread: &mut Vec<String>) {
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
            if let Some(rel) = rel_of(paths, e.path()).filter(|r| !in_trash(r)) {
                dirs.insert(rel, filesystem::dir_key(e.path()));
            }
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

/// Whether Android keeps files of the library from the app, which finds them missing then rather than being refused.
pub(super) fn hidden(paths: &LibraryPaths) -> bool {
    let hidden = phone::access(&paths.managed).is_some_and(|a| a != phone::Access::All);
    if hidden {
        logging::warn("the library's files are left alone until the app may use all files again");
    }
    hidden
}

/// Bring the index in line with what is in `files/`. `only` limits the look to these changed paths (from filesystem notifications); `None` looks at everything (at open, after lost notifications). The first look after a restore is at everything, and has the files follow the index instead.
pub fn reconcile(db: &mut Db, paths: &LibraryPaths, only: Option<&[PathBuf]>, entries: Entries, now: i64) -> DbResult<Reconciled> {
    let mut out = Reconciled::default();
    if hidden(paths) {
        return Ok(out);
    }
    let unknown = store::recovery::unknown_pending(db);
    if !unknown.is_empty() {
        logging::warn(&format!("outside-change handling paused: pending file operations from a newer Curio ({})", unknown.join(", ")));
        return Ok(out);
    }
    // finish interrupted store operations first, so their half-done files aren't taken for outside changes
    out.changed.extend(store::recovery::recover(db, paths));
    let root = managed_root(db, paths)?;
    let mut disk: HashMap<String, OnDisk> = HashMap::new();
    let mut dirs: Dirs = HashMap::new();
    let mut unread: Vec<String> = Vec::new();
    let restored = db.meta_get("restored").as_deref() == Some("1");
    let only = only.filter(|_| !restored);
    let full_scan = only.is_none();
    let mut scope: Vec<String> = vec![];
    let mut known: Vec<Placement> = match only {
        None => {
            walk(paths, "", &mut disk, &mut dirs, &mut unread);
            db.placements()?
        }
        Some(changed) => {
            for p in changed {
                let Some(rel) = rel_of(paths, p) else { continue };
                // as `walk` leaves them out; a path the library knows is looked at whatever its name
                if filesystem::is_temp_name(base_of(&rel)) || rel.split('/').any(|n| n != TRASH_DIR && filesystem::is_ignored_name(n)) && db.placement_at(&rel).is_none() {
                    continue;
                }
                // where names ignore case, as on any drive without entries, the name something had before only its case changed still leads to it
                if (filesystem::IGNORES_CASE || !entries.links()) && store::disk::name_on_disk(p).is_some_and(|n| n != base_of(&rel)) {
                    scope.push(rel);
                    continue;
                }
                match std::fs::symlink_metadata(p) {
                    Ok(m) if m.file_type().is_symlink() => continue,
                    Ok(m) if m.is_dir() => walk(paths, &rel, &mut disk, &mut dirs, &mut unread),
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
            db.placements_matching(&scope.iter().chain(disk.keys()).cloned().collect::<Vec<_>>())?
        }
    };
    if !unread.is_empty() {
        logging::warn(&format!("{} place(s) in the library's folder couldn't be read, so their files stay as they were: {}", unread.len(), if unread[0].is_empty() { "all of it" } else { &unread[0] }));
    }
    known.retain(|p| !filesystem::is_under(&p.rel_path, &unread));
    if restored {
        find_again(db, paths, &known, &mut disk, &mut out)?;
        known = db.placements()?;
        known.retain(|p| !filesystem::is_under(&p.rel_path, &unread));
        // every folder has its directory again
        db.conn.execute("UPDATE folders SET dir_key = NULL, dir_missing = 0", []).map_err(|e| e.to_string())?;
    } else {
        let by_files = known.iter().any(|p| !disk.contains_key(&p.rel_path)) && follow_folder_moves(db, paths, &known, &disk, &mut out)?;
        if follow_dir_moves(db, paths, &dirs, &mut out)? || by_files {
            known = if full_scan { db.placements()? } else { known.iter().filter_map(|p| db.placement(p.id)).collect() };
            known.retain(|p| !filesystem::is_under(&p.rel_path, &unread));
        }
    }
    follow_files(db, paths, root, known, full_scan, &mut disk, entries, now, &mut out)?;
    if restored {
        db.meta_set("restored", "0")?;
    } else {
        settle_dirs(db, paths, &dirs, (!full_scan).then_some(&scope), &unread, now, &mut out)?;
    }
    out.changed.sort();
    out.changed.dedup();
    Ok(out)
}

/// After a restore: an entry whose file was moved, renamed or trashed since the backup is pointed at where the file is now, and the store's next pass takes it back from there. One whose file is gone while its item has another is forgotten, for that pass to make again. A file that took the place of either since makes room for it. `follow_files` then takes up the rest: files that came since, one changed where it was, and items whose files are gone.
fn find_again(db: &mut Db, paths: &LibraryPaths, known: &[Placement], disk: &mut HashMap<String, OnDisk>, out: &mut Reconciled) -> DbResult<()> {
    struct Own {
        size: i64,
        mtime: Option<i64>,
        key: Option<String>,
        hash: Option<String>,
        in_store: bool,
    }
    let items: HashMap<AssetId, Own> = {
        let mut st = db.conn.prepare("SELECT a.id, a.size, a.mtime, a.file_key, a.quick_hash, r.kind = 'managed' FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id IN (SELECT asset_id FROM placements)").map_err(|e| e.to_string())?;
        let q = st.query_map([], |r| Ok((r.get(0)?, Own { size: r.get(1)?, mtime: r.get(2)?, key: r.get(3)?, hash: r.get(4)?, in_store: r.get(5)? }))).map_err(|e| e.to_string())?;
        q.filter_map(|r| r.ok()).collect()
    };
    let known: Vec<(&Placement, &Own)> = known.iter().filter_map(|p| Some((p, items.get(&p.asset_id)?))).collect();
    let mut by_key: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut by_size: HashMap<i64, Vec<&str>> = HashMap::new();
    for (rel, d) in disk.iter() {
        if let Some(k) = &d.key {
            by_key.entry(k).or_default().push(rel);
        }
        by_size.entry(d.size).or_default().push(rel);
    }
    // each read once, as many files can be of one size
    let hashes: RefCell<HashMap<&str, Option<String>>> = RefCell::default();
    let same_content = |own: &Own, rel: &str| {
        let Some((rel, d)) = disk.get_key_value(rel).filter(|(_, d)| own.hash.is_some() && d.size == own.size) else { return false };
        *hashes.borrow_mut().entry(rel).or_insert_with(|| filesystem::quick_hash(&store::abs(paths, rel), d.size as u64).ok()) == own.hash
    };
    // items with an entry that has their file, and the paths spoken for
    let mut at_home: HashSet<AssetId> = HashSet::new();
    let mut taken: HashSet<&str> = HashSet::new();
    let mut lost: Vec<(&Placement, &Own)> = vec![];
    for &(p, own) in &known {
        let has_own = |d: &OnDisk| {
            // a copy has an identity of its own
            if !p.linked || d.key.is_none() || d.key == own.key {
                return true;
            }
            let Some(key) = own.key.as_deref() else { return true };
            if !own.in_store {
                // a location's file may have been replaced since, its links with it
                return db.abs_path(p.asset_id).and_then(|f| filesystem::file_key(&f)).is_none_or(|k| Some(k) == d.key);
            }
            // every identity is new after the library was copied to another drive
            !by_key.contains_key(key) && d.size == own.size && (d.mtime == own.mtime || same_content(own, &p.rel_path))
        };
        if disk.get(&p.rel_path).is_some_and(has_own) {
            at_home.insert(p.asset_id);
            taken.insert(&p.rel_path);
        } else {
            lost.push((p, own));
        }
    }
    let mut found: Vec<(&Placement, &str)> = vec![];
    lost.retain(|&(p, own)| {
        // with other contents it is the same file changed since, unless its place still has one or the file system gave its identity to a new file, which NTFS doesn't
        let changed = |r: &str| !disk.contains_key(&p.rel_path) && (cfg!(windows) || base_of(r) == base_of(&p.rel_path));
        let known_as = own.key.as_deref().and_then(|k| by_key.get(k)).into_iter().flatten().find(|r| !taken.contains(**r) && (changed(r) || same_content(own, r)));
        let looks_like = || by_size.get(&own.size).into_iter().flatten().filter(|_| own.in_store && !at_home.contains(&p.asset_id)).find(|r| !taken.contains(**r) && same_content(own, r));
        let Some(rel) = known_as.or_else(looks_like).copied() else { return true };
        taken.insert(rel);
        at_home.insert(p.asset_id);
        found.push((p, rel));
        false
    });
    let in_place = |p: &Placement| disk.contains_key(&p.rel_path) && !taken.contains(p.rel_path.as_str());
    let changed: HashSet<AssetId> = lost.iter().filter(|(p, own)| own.in_store && in_place(p) && !at_home.contains(&p.asset_id)).map(|(p, _)| p.asset_id).collect();
    lost.retain(|(p, _)| !changed.contains(&p.asset_id) || !in_place(p));
    let style = db.name_suffix();
    // names that go back to an item of the backup, whatever has them now
    let wanted: HashSet<String> = found.iter().map(|(p, _)| *p).chain(lost.iter().map(|(p, _)| *p)).map(|p| fold_path(&p.rel_path)).collect();
    let homes: HashMap<&str, String> = found.iter().map(|(p, rel)| (*rel, fold_path(&p.rel_path))).collect();
    let in_the_way: Vec<String> = disk
        .keys()
        .filter(|rel| {
            let at = fold_path(rel);
            wanted.contains(&at) && homes.get(rel.as_str()) != Some(&at)
        })
        .cloned()
        .collect();
    let mut aside: HashMap<String, String> = HashMap::new();
    for rel in in_the_way {
        let to = store::free_name(db, paths, parent_of(&rel), base_of(&rel), style);
        match store::disk::rename_no_clobber(&store::abs(paths, &rel), &store::abs(paths, &to)) {
            Ok(()) => {
                aside.insert(rel, to);
            }
            Err(e) => logging::warn(&format!("{rel} is where a file of the backup belongs, and can't be renamed: {e}")),
        }
    }
    let found: Vec<(&Placement, String)> = found.into_iter().map(|(p, rel)| (p, aside.get(rel).cloned().unwrap_or_else(|| rel.to_string()))).collect();
    for (from, to) in aside {
        if let Some(d) = disk.remove(&from) {
            disk.insert(to, d);
        }
    }
    let spoken_for: HashSet<String> = found.iter().map(|(_, rel)| fold_path(rel)).collect();
    db.tx(|db| {
        // files may have changed places with each other, and a path is one entry's at a time
        for (p, _) in &found {
            db.move_placement(p.id, p.folder_id, &format!("{TRASH_DIR}/.{}", p.id))?;
        }
        for (p, own) in &lost {
            if !own.in_store || at_home.contains(&p.asset_id) || changed.contains(&p.asset_id) {
                db.remove_placement(p.id)?;
            } else if spoken_for.contains(&fold_path(&p.rel_path)) {
                // missing, and another item's file is still where it was
                db.move_placement(p.id, p.folder_id, &store::free_name(db, paths, parent_of(&p.rel_path), base_of(&p.rel_path), style))?;
            } else {
                continue;
            }
            out.changed.push(p.asset_id);
        }
        for (p, rel) in &found {
            db.move_placement(p.id, p.folder_id, rel)?;
            out.changed.push(p.asset_id);
        }
        // with the folders' directories, some of which may be gone
        db.mark_store_dirty(&out.changed)?;
        db.mark_store_dirty(&[0])
    })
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
        if is_there(paths, &dir) {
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
        let moved: Vec<AssetId> = current.iter().filter(|p| p.rel_path.starts_with(&prefix)).map(|p| p.asset_id).collect();
        db.tx(|db| move_folder(db, fid, &dir, &to))?;
        for p in &mut current {
            if let Some(rest) = p.rel_path.strip_prefix(&prefix) {
                p.rel_path = format!("{to}/{rest}");
            }
        }
        moved_any = true;
        out.changed.extend(moved);
    }
    out.folders |= moved_any;
    Ok(moved_any)
}

/// Whether the store directory `dir` is on disk under this very name.
fn is_there(paths: &LibraryPaths, dir: &str) -> bool {
    let at = store::abs(paths, dir);
    at.exists() && store::disk::name_on_disk(&at).as_deref() == Some(base_of(dir))
}

/// A library folder follows its directory from `dir` to `to`, with its subfolders and entries.
fn move_folder(db: &Db, id: i64, dir: &str, to: &str) -> DbResult<()> {
    let parent = match to.rsplit_once('/') {
        Some((up, _)) => Some(store::folder_for_dir(db, up)?),
        None => None,
    };
    let name: String = db.conn.query_row("SELECT name FROM folders WHERE id = ?", [id], |r| r.get(0)).map_err(|e| e.to_string())?;
    let new_name = if store::is_variant(base_of(to), &store::clean_name(&name, true)) { name } else { base_of(to).to_string() };
    db.move_placement_dir(dir, to)?;
    db.move_folder_dirs(dir, to)?;
    db.conn.execute("UPDATE folders SET name = ?, parent_id = ? WHERE id = ?", rusqlite::params![new_name, parent, id]).map_err(|e| e.to_string())?;
    logging::info(&format!("the folder {dir} was moved to {to} outside Curio; the library folder follows"));
    Ok(())
}

struct FolderDir {
    id: i64,
    dir: String,
    key: Option<String>,
    missing: bool,
}

/// The folders that have a directory, parents first.
fn folder_dirs(db: &Db) -> DbResult<Vec<FolderDir>> {
    let mut st = db.conn.prepare("SELECT id, dir, dir_key, dir_missing FROM folders WHERE dir IS NOT NULL").map_err(|e| e.to_string())?;
    let q = st.query_map([], |r| Ok(FolderDir { id: r.get(0)?, dir: r.get(1)?, key: r.get(2)?, missing: r.get(3)? })).map_err(|e| e.to_string())?;
    let mut all: Vec<FolderDir> = q.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    all.sort_by_key(|f| f.dir.matches('/').count());
    Ok(all)
}

/// A folder whose directory is gone from its place and turns up at another by its own identity, and that place.
fn moved_dir(db: &Db, paths: &LibraryPaths, by_key: &HashMap<&str, &str>) -> DbResult<Option<(FolderDir, String)>> {
    let all = folder_dirs(db)?;
    let names: HashMap<String, i64> = all.iter().map(|f| (fold_path(&f.dir), f.id)).collect();
    Ok(all.into_iter().find_map(|f| {
        let key = f.key.as_deref()?;
        let to = by_key.get(key).filter(|to| **to != f.dir && names.get(&fold_path(to)).is_none_or(|id| *id == f.id))?.to_string();
        // what has its name may be another one by now
        let key_at = |dir: &str| filesystem::dir_key(&store::abs(paths, dir));
        (key_at(&to).as_deref() == Some(key) && (!is_there(paths, &f.dir) || key_at(&f.dir).as_deref() != Some(key))).then_some((f, to))
    }))
}

/// Library folders follow directories moved or renamed that their files say nothing about, as they have none.
fn follow_dir_moves(db: &mut Db, paths: &LibraryPaths, dirs: &Dirs, out: &mut Reconciled) -> DbResult<bool> {
    let by_key: HashMap<&str, &str> = dirs.iter().filter_map(|(rel, key)| Some((key.as_deref()?, rel.as_str()))).collect();
    if by_key.is_empty() || moved_dir(db, paths, &by_key)?.is_none() {
        return Ok(false);
    }
    // looked for again under the write lock, as an import may just have moved it; one renamed to a name another has left follows after that one
    let moved = db.tx(|db| {
        let mut moved = vec![];
        while let Some((f, to)) = moved_dir(db, paths, &by_key)? {
            moved.extend(db.placements_matching(std::slice::from_ref(&f.dir))?.into_iter().map(|p| p.asset_id));
            move_folder(db, f.id, &f.dir, &to)?;
        }
        Ok(moved)
    })?;
    out.changed.extend(moved);
    out.folders = true;
    Ok(true)
}

/// New empty directories become folders, those of folders are remembered by identity, and a folder whose directory was deleted is missing until it is back. `scope` limits the look for deleted ones to these paths and what was below them.
fn settle_dirs(db: &mut Db, paths: &LibraryPaths, dirs: &Dirs, scope: Option<&Vec<String>>, unread: &[String], now: i64, out: &mut Reconciled) -> DbResult<()> {
    let absent = |rel: &str| is_absent(std::fs::symlink_metadata(store::abs(paths, rel)).as_ref().err());
    // with the drive away nothing is there either
    if !paths.managed.is_dir() {
        return Ok(());
    }
    make_folders(db, paths, dirs, now, out)?;
    let here: HashMap<String, Option<&str>> = dirs.iter().map(|(rel, key)| (fold_path(rel), key.as_deref())).collect();
    let deleted: Option<Vec<String>> = scope.map(|s| s.iter().filter(|rel| absent(rel)).map(|rel| fold_path(rel)).collect());
    let mut seen: Vec<(FolderDir, Option<String>)> = vec![];
    let mut gone: Vec<FolderDir> = vec![];
    for f in folder_dirs(db)? {
        let at = fold_path(&f.dir);
        // one just made for files or for a folder in it wasn't looked at itself
        let key = here.get(&at).map(|key| key.map(str::to_string)).or_else(|| if f.key.is_none() { filesystem::dir_key(&store::abs(paths, &f.dir)).map(Some) } else { None });
        if let Some(key) = key {
            if f.missing || f.key != key {
                seen.push((f, key));
            }
        } else if !f.missing && f.key.is_some() && deleted.as_ref().is_none_or(|d| filesystem::is_under(&at, d)) && !filesystem::is_under(&f.dir, unread) && absent(&f.dir) {
            gone.push(f);
        }
    }
    if seen.is_empty() && gone.is_empty() {
        return Ok(());
    }
    out.folders |= !gone.is_empty() || seen.iter().any(|(f, _)| f.missing);
    db.tx(|db| {
        // a folder moved meanwhile has another directory by now
        for (f, key) in &seen {
            db.conn.execute("UPDATE folders SET dir_key = ? WHERE id = ? AND dir = ?", rusqlite::params![key, f.id, f.dir]).map_err(|e| e.to_string())?;
            if f.missing {
                db.folder_back(f.id)?;
            }
        }
        for f in &gone {
            db.conn.execute("UPDATE folders SET dir_missing = 1 WHERE id = ? AND dir = ?", rusqlite::params![f.id, f.dir]).map_err(|e| e.to_string())?;
            logging::info(&format!("the directory {} was deleted outside Curio; its folder is missing", f.dir));
        }
        Ok(())
    })
}

/// Makes folders of the empty directories in `dirs` that no folder has.
fn make_folders(db: &mut Db, paths: &LibraryPaths, dirs: &Dirs, now: i64, out: &mut Reconciled) -> DbResult<()> {
    let known: HashSet<String> = folder_dirs(db)?.into_iter().map(|f| fold_path(&f.dir)).collect();
    let mut unknown: Vec<&String> = dirs.keys().filter(|rel| !known.contains(&fold_path(rel))).collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let going: Vec<String> = {
        let mut st = db.conn.prepare("SELECT fold_path(dir) FROM store_gone_dirs").map_err(|e| e.to_string())?;
        let q = st.query_map([], |r| r.get(0)).map_err(|e| e.to_string())?;
        q.collect::<Result<_, _>>().map_err(|e| e.to_string())?
    };
    unknown.sort();
    unknown.retain(|rel| {
        let at = store::abs(paths, rel);
        // one with files is a folder once they are items, and one with hidden files alone may be left of a deleted folder
        if filesystem::is_under(&fold_path(rel), &going) || !std::fs::read_dir(&at).is_ok_and(|mut inside| inside.next().is_none()) {
            return false;
        }
        let still = filesystem::stat(&at).ok().and_then(|st| st.mtime).is_none_or(|m| now - m >= SETTLE_MS);
        if !still {
            out.unsettled.push(at);
        }
        still
    });
    if unknown.is_empty() {
        return Ok(());
    }
    out.folders = true;
    db.tx(|db| {
        for rel in unknown {
            store::folder_for_dir(db, rel)?;
            logging::info(&format!("the directory {rel} was made outside Curio; it is a library folder now"));
        }
        Ok(())
    })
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

/// Whether an entry is gone with the directory of its folder, which keeps it while it is missing, or is still to be made in one that is back.
fn went_with_folder(db: &Db, paths: &LibraryPaths, p: &Placement) -> DbResult<bool> {
    let Some(folder) = p.folder_id else { return Ok(false) };
    let (dir, missing, queued): (Option<String>, bool, bool) = db
        .conn
        .query_row("SELECT dir, dir_missing, EXISTS(SELECT 1 FROM store_dirty WHERE asset_id = ?) FROM folders WHERE id = ?", [p.asset_id, folder], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|e| e.to_string())?;
    Ok(missing || queued || dir.is_some_and(|d| is_absent(std::fs::symlink_metadata(store::abs(paths, &d)).as_ref().err())))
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

#[derive(Clone)]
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
fn follow_files(db: &mut Db, paths: &LibraryPaths, root: i64, mut known: Vec<Placement>, full_scan: bool, disk: &mut HashMap<String, OnDisk>, entries: Entries, now: i64, out: &mut Reconciled) -> DbResult<()> {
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
        if others_here && !in_trash(&p.rel_path) {
            if went_with_folder(db, paths, &p)? {
                let own: String = db.conn.query_row("SELECT rel_path FROM assets WHERE id = ?", [p.asset_id], |r| r.get(0)).map_err(|e| e.to_string())?;
                if let Some(o) = db.placements_of(p.asset_id)?.into_iter().find(|o| own == p.rel_path && store::abs(paths, &o.rel_path).exists()) {
                    db.lean_on(p.asset_id, &o.rel_path)?;
                    out.changed.push(p.asset_id);
                }
                continue;
            }
            // files go before their directory does
            if filesystem::stat(&store::abs(paths, parent_of(&p.rel_path))).ok().and_then(|st| st.mtime).is_some_and(|m| now - m < SETTLE_MS) {
                out.unsettled.push(at);
                continue;
            }
        }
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
    let renewing = store::journal::renewing_entries(db)?;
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
            match follow_content_with(db, paths, asset, snap, all, disk, &renewing, entries) {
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
            match follow_content_with(db, paths, asset, &snap, &all, disk, &renewing, entries) {
                Ok(true) => out.changed.push(asset),
                Ok(false) => {}
                Err(e) => out.problems.push(e),
            }
        }
    }
    Ok(())
}

/// An item whose linked placements no longer share one file (an editor saved one by replacing it): the one replaced wins, the newest of several, and the others become links to it, their old files going to the Recycle Bin. The entries `renewing` say nothing: they still have the file before Curio replaced it.
#[allow(clippy::too_many_arguments)]
fn follow_content_with(db: &mut Db, paths: &LibraryPaths, asset: AssetId, a: &AssetSnap, all: &[Placement], disk: &HashMap<String, OnDisk>, renewing: &HashSet<i64>, entries: Entries) -> DbResult<bool> {
    let here: Vec<&Placement> = all.iter().filter(|p| disk.contains_key(&p.rel_path) && !renewing.contains(&p.id)).collect();
    if !a.in_store {
        if here.iter().any(|p| disk[&p.rel_path].size != a.size || (p.linked && disk[&p.rel_path].key != a.file_key)) {
            db.mark_store_dirty(&[asset])?;
        }
        return Ok(false);
    }
    // its own file is gone with a missing folder, and another one is back
    let back = here.first().filter(|_| !disk.contains_key(&a.rel_path) && is_absent(std::fs::symlink_metadata(store::abs(paths, &a.rel_path)).as_ref().err()));
    let leaning = back.map(|p| AssetSnap { rel_path: p.rel_path.clone(), ..a.clone() });
    if let Some(to) = &leaning {
        db.lean_on(asset, &to.rel_path)?;
    }
    let a = leaning.as_ref().unwrap_or(a);
    if !entries.links() {
        if let Some(changed) = follow_copies(db, paths, asset, a, &here, disk, entries)? {
            return Ok(changed);
        }
        return follow_primary(db, paths, asset, a, &here, disk);
    }
    let linked: Vec<&Placement> = here.iter().copied().filter(|p| p.linked).collect();
    let keys: HashSet<Option<&str>> = linked.iter().map(|p| disk[&p.rel_path].key.as_deref()).collect();
    if linked.len() > 1 && keys.len() > 1 {
        // an editor may keep the file's date, so the date alone can't tell
        let winner = linked.iter().max_by_key(|p| (a.file_key.is_some() && disk[&p.rel_path].key != a.file_key, disk[&p.rel_path].mtime.unwrap_or(0))).unwrap();
        let src = store::abs(paths, &winner.rel_path);
        let wkey = disk[&winner.rel_path].key.clone();
        for p in linked.iter().filter(|p| disk[&p.rel_path].key != wkey) {
            store::disk::swap_entry(&src, &store::abs(paths, &p.rel_path), entries.links(), true).map_err(|e| format!("{}: {e}", p.rel_path))?;
        }
        logging::info(&format!("{} was replaced outside Curio; its other folders now have the new file", winner.rel_path));
        let w = &disk[&winner.rel_path];
        db.tx(|db| {
            db.file_rewritten(asset, None, w.size, w.mtime)?;
            db.conn.execute("UPDATE assets SET file_key = ?, status = 0 WHERE id = ?", rusqlite::params![w.key, asset]).map_err(|e| e.to_string())
        })?;
        return Ok(true);
    }
    follow_primary(db, paths, asset, a, &here, disk)
}

/// The files of an item on a drive without hard links, where each folder has one of its own, also those a library copied there had as links. The one edited since goes into the other folders, the newest of several. None when only the item's own file can have changed, or nothing did.
fn follow_copies(db: &mut Db, paths: &LibraryPaths, asset: AssetId, a: &AssetSnap, here: &[&Placement], disk: &HashMap<String, OnDisk>, entries: Entries) -> DbResult<Option<bool>> {
    if here.len() < 2 {
        return Ok(None);
    }
    for p in here.iter().filter(|p| p.linked) {
        db.set_placement_linked(p.id, false)?;
    }
    let own = store::abs(paths, &a.rel_path);
    let dated = |p: &Placement| (disk[&p.rel_path].size, disk[&p.rel_path].mtime);
    let Some(primary) = here.iter().copied().find(|p| p.rel_path == a.rel_path) else { return Ok(None) };
    let mut others: Vec<&Placement> = here.iter().copied().filter(|p| p.id != primary.id && dated(p) != dated(primary)).collect();
    if others.is_empty() {
        return Ok(None);
    }
    others.retain(|p| {
        let at = store::abs(paths, &p.rel_path);
        let same = store::placing::holds_same(&own, &at);
        // copied without its date, as over USB to a phone, it would be compared all through each time
        if same {
            if let Ok(date) = std::fs::metadata(&own).and_then(|m| m.modified()) {
                let _ = std::fs::OpenOptions::new().write(true).open(&at).and_then(|f| f.set_modified(date));
            }
        }
        !same
    });
    let known = (a.size, a.mtime);
    // an older one than the library knows was left behind by an earlier edit
    let edited = |p: &Placement| dated(p) != known && (p.id == primary.id || dated(p).1 > a.mtime);
    let Some(winner) = others.iter().copied().chain([primary]).filter(|p| edited(p)).max_by_key(|p| dated(p).1) else { return Ok(None) };
    let src = store::abs(paths, &winner.rel_path);
    for p in others.iter().copied().chain([primary]).filter(|p| p.id != winner.id) {
        let at = store::abs(paths, &p.rel_path);
        let failed = |e: String| format!("{}: {e}", p.rel_path);
        if dated(p) != known {
            if p.id != primary.id && !edited(p) {
                continue;
            }
            // the older of two edits: into the Recycle Bin, or beside it under a name of its own where there is none, which makes it an item
            if entries != Entries::Own && store::disk::swap_entry(&src, &at, false, true).is_ok() {
                continue;
            }
            let aside = store::free_name(db, paths, parent_of(&p.rel_path), base_of(&p.rel_path), Default::default());
            store::disk::copy_dated(&at, &store::abs(paths, &aside)).map_err(|e| failed(e.to_string()))?;
        }
        store::disk::swap_entry(&src, &at, false, false).map_err(failed)?;
    }
    if winner.id == primary.id {
        return Ok(None);
    }
    logging::info(&format!("{} was changed outside Curio; its other folders now have the new file", winner.rel_path));
    let now = filesystem::stat(&own).map_err(|e| format!("{}: {e}", a.rel_path))?;
    db.tx(|db| {
        db.file_rewritten(asset, None, now.size as i64, now.mtime)?;
        db.conn.execute("UPDATE assets SET status = 0 WHERE id = ?", [asset]).map_err(|e| e.to_string())
    })?;
    Ok(Some(true))
}

/// An item whose own file was edited in place or replaced gets its size, date and thumbnail renewed.
fn follow_primary(db: &mut Db, paths: &LibraryPaths, asset: AssetId, a: &AssetSnap, here: &[&Placement], disk: &HashMap<String, OnDisk>) -> DbResult<bool> {
    let Some(primary) = disk.get(&a.rel_path).filter(|_| here.is_empty() || here.iter().any(|p| p.rel_path == a.rel_path)) else { return Ok(false) };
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
