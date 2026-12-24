//! Makes the copy of a library on another computer a library of this one, for when that computer is lost: its database under its usual name, and the files where a library has them.
//! The files are linked rather than copied where the drive allows it, and the copy goes only once the library is whole, so nothing is lost when this is interrupted.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::params;

use crate::core::api::ApiError;
use crate::core::db::{CopyFiles, Db};
use crate::core::library::instance::LIBRARY_SUFFIX;
use crate::core::library::paths::LibraryPaths;
use crate::core::remote::keeper;
use crate::core::remote::kept::Form;
use crate::core::remote::network::{self, Keep, Place};
use crate::core::remote::outbox;
use crate::core::remote::replica::{failed, no_space, Replica, LIBRARY_FILES, SPARE_SPACE};
use crate::core::said::Said;
use crate::core::store::{self, disk::{link_or_copy, Entries}};
use crate::core::system::{filesystem, logging, phone};

/// How long the copy's keeper gets to let go of it.
const LET_GO: Duration = Duration::from_secs(60);
/// The database until everything else is in place: a folder without `library.db` is no library.
const PART: &str = "library.part";

fn e(err: impl std::fmt::Display) -> ApiError {
    ApiError::from(err.to_string())
}

/// A folder in `base` for `name` that isn't there yet.
fn free_folder(base: &Path, name: &str, suffix: &str) -> PathBuf {
    let name = crate::core::import::sanitize_name(name.trim());
    (1..).map(|n| base.join(if n == 1 { format!("{name}{suffix}") } else { format!("{name} {n}{suffix}") })).find(|p| !p.exists()).unwrap_or_default()
}

/// Makes the library in a new folder of `base`, removes the copy and answers the folder.
pub(crate) fn make_library(place: &Place, base: &Path) -> Result<PathBuf, ApiError> {
    let n = network::load();
    let shared = n.library(place).ok_or(network::GONE)?;
    if shared.keep() != Keep::Everything {
        return Err(ApiError::said("not_whole", Said::new("errors.copy.notEverything", serde_json::Value::Null, "Only a copy of \"Everything\" can be converted to a local library.")));
    }
    let _held = keeper::hold(place, LET_GO).ok_or("The copy is still being updated. Try again in a moment.")?;
    let copy = Replica::of(place);
    let opened = copy.open().ok_or("There is no copy of this library here")?;
    std::fs::create_dir_all(base).map_err(failed)?;
    let root = free_folder(base, &shared.name, LIBRARY_SUFFIX);
    let paths = LibraryPaths::new(&root, phone::thumbnails_for(&root).as_deref());
    let mut made = vec![paths.root.clone()];
    let done = build(place, &copy, &opened.db, &paths, shared.copy_locations, &mut made);
    if let Err(e) = done {
        // only what was made here a moment ago
        for folder in made {
            let _ = std::fs::remove_dir_all(folder);
        }
        return Err(e);
    }
    drop(opened);
    network::change(|n| {
        n.library_mut(place).map(|l| l.set_keep(Keep::Off, false));
        Ok(())
    })?;
    if let Err(e) = keeper::remove_held(place) {
        logging::warn(&format!("a copy that became a library is still there: {e}"));
    }
    outbox::remove(place);
    Ok(paths.root)
}

struct Row {
    id: i64,
    rel: String,
    file: PathBuf,
}

fn build(place: &Place, copy: &Replica, database: &Path, paths: &LibraryPaths, locations: bool, made: &mut Vec<PathBuf>) -> Result<(), ApiError> {
    paths.ensure().and_then(|_| phone::keep_from_gallery(&paths.root)).map_err(failed)?;
    let part = paths.root.join(PART);
    if filesystem::free_space(&paths.root).is_some_and(|free| free < std::fs::metadata(database).map_or(0, |m| m.len()) + SPARE_SPACE) {
        return Err(no_space(true, ""));
    }
    std::fs::copy(database, &part).map_err(failed)?;
    Db::forget_openings(&part)?;
    let mut db = Db::open(&part)?;
    db.repoint_managed_root(&paths.managed.to_string_lossy())?;
    let managed: i64 = db.conn.query_row("SELECT id FROM roots WHERE kind = 'managed'", [], |r| r.get(0)).map_err(e)?;

    let here = crate::core::remote::kept::files(&place.name())?;
    let mut rows: HashMap<i64, Vec<Row>> = HashMap::new();
    {
        let mut st = db.conn.prepare("SELECT a.id, uid_text(a.uid), a.root_id, a.rel_path, a.ext FROM assets a").map_err(e)?;
        let all = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))).map_err(e)?;
        for (id, uid, root, rel, ext) in all.flatten() {
            let file = CopyFiles::of(&copy.files(), &uid, &ext);
            if here.contains_key(&(Form::Original, uid)) && file.is_file() {
                rows.entry(root).or_default().push(Row { id, rel, file });
            }
        }
    }
    let entries = Entries::of(&paths.root);
    let links = entries.links();
    if !links {
        let bytes: u64 = here.values().map(|f| f.bytes).sum();
        if filesystem::free_space(&paths.root).is_some_and(|free| free < bytes + SPARE_SPACE) {
            return Err(no_space(true, ""));
        }
    }
    let put = |from: &Path, to: &Path, links: bool| -> Result<bool, ApiError> {
        std::fs::create_dir_all(to.parent().unwrap_or(to)).map_err(failed)?;
        link_or_copy(from, to, links).map_err(failed)
    };

    // folders without items have one on the drive too
    let dirs: Vec<String> = db.conn.prepare("SELECT dir FROM folders WHERE dir IS NOT NULL").and_then(|mut st| st.query_map([], |r| r.get(0))?.collect()).map_err(e)?;
    for dir in dirs {
        std::fs::create_dir_all(filesystem::db_to_abs(&paths.managed.to_string_lossy(), &dir)).map_err(failed)?;
    }
    let style = db.name_suffix();
    let mut at: Vec<(i64, PathBuf)> = vec![];
    for root in db.roots()? {
        let mine = rows.remove(&root.id).unwrap_or_default();
        let folder = if root.id == managed {
            paths.managed.clone()
        } else if locations && !mine.is_empty() {
            let label = if root.label.is_empty() { filesystem::name_of(Path::new(&root.path.replace('\\', "/"))) } else { root.label.clone() };
            let folder = free_folder(paths.root.parent().unwrap_or(&paths.root), &format!("{} - {label}", filesystem::name_of(&paths.root).trim_end_matches(LIBRARY_SUFFIX)), "");
            made.push(folder.clone());
            db.relocate_root(root.id, &folder.to_string_lossy())?;
            folder
        } else {
            // its place is on the other computer; one here that happens to have the same path isn't it
            if Path::new(&root.path).exists() {
                db.set_root_flags(root.id, false, false)?;
            }
            // an item from there that is in a folder has an entry in the library's own files, which is its file from now on; one in none, that was chosen to be kept, gets one
            for r in mine {
                let entry = match db.placements_of(r.id)?.into_iter().next() {
                    Some(p) => p.rel_path,
                    None => {
                        let free = store::free_name(&db, paths, "", r.rel.rsplit('/').next().unwrap_or(&r.rel), style);
                        db.add_placement(r.id, None, &free, true)?;
                        free
                    }
                };
                db.conn.execute("UPDATE assets SET root_id = ?, rel_path = ? WHERE id = ?", params![managed, entry, r.id]).map_err(e)?;
                let to = filesystem::db_to_abs(&paths.managed.to_string_lossy(), &entry);
                put(&r.file, &to, links)?;
                at.push((r.id, to));
            }
            continue;
        };
        for r in mine {
            let to = filesystem::db_to_abs(&folder.to_string_lossy(), &r.rel);
            put(&r.file, &to, links)?;
            at.push((r.id, to));
        }
    }
    // the copy goes once this is done
    if let Some(r) = rows.values().flatten().next() {
        return Err(failed(std::io::Error::other(format!("{} has no place in the new library", r.rel))));
    }
    // the other folders an item is in, and the files' identities on this drive
    db.in_tx(|db| {
        for (id, main) in &at {
            for p in db.placements_of(*id)? {
                let to = filesystem::db_to_abs(&paths.managed.to_string_lossy(), &p.rel_path);
                if to != *main && !to.exists() {
                    if entries == Entries::Own {
                        db.remove_placement(p.id)?;
                        continue;
                    }
                    let linked = put(main, &to, links).map_err(|e| e.message)?;
                    if linked != p.linked {
                        db.set_placement_linked(p.id, linked)?;
                    }
                }
            }
            db.conn.execute("UPDATE assets SET file_key = ? WHERE id = ?", params![filesystem::file_key(main), id]).map_err(|e| e.to_string())?;
        }
        outbox::apply(place, db, copy.state().map_or(0, |s| s.current))
    })?;

    for (from, to) in [(copy.thumbs(), &paths.thumbs), (copy.artwork(), &paths.artwork)] {
        for f in walkdir::WalkDir::new(&from).into_iter().filter_map(Result::ok).filter(|f| f.file_type().is_file()) {
            put(f.path(), &to.join(f.path().strip_prefix(&from).unwrap_or(f.path())), links)?;
        }
    }
    for name in LIBRARY_FILES {
        if let Some(v) = copy.extra(name).filter(|v| !v.is_null()) {
            std::fs::write(paths.root.join(format!("{name}.json")), serde_json::to_vec_pretty(&v).map_err(e)?).map_err(failed)?;
        }
    }

    let sound = db.integrity_check(true)?;
    if sound != ["ok"] {
        return Err(failed(std::io::Error::other(sound.join("; "))));
    }
    // closed, everything is in the one file
    db.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").map_err(e)?;
    drop(db);
    std::fs::OpenOptions::new().write(true).open(&part).and_then(|f| f.sync_all()).map_err(failed)?;
    std::fs::rename(&part, &paths.db).map_err(failed)
}
