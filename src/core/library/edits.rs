//! Edits shared by the window's own commands and the API's operations, so both behave the same.
//! Each runs inside a writer job and returns what changed.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use crate::core::db::{Db, DbResult};
use crate::core::library::paths::LibraryPaths;
use crate::core::library::{changes::Aspect, changes::Changed, LibEvent, Library, changes::Parts};
use crate::core::system::logging;
use crate::core::model::AssetId;
use crate::core::said::Said;
use crate::core::import::transfer::Sent;
use crate::core::plugins::run::json_to_raw;
use crate::core::store::OnClash;
use crate::core::thumbs::CustomThumb;

/// `what` is `annotation`, `url` or `name` (see `Db::rename_item`).
pub fn set_text(db: &Db, ids: &[AssetId], what: &str, value: &str) -> DbResult<Changed> {
    // a file grouped into an item stands for its item
    let ids = &db.items_of(ids)?;
    match what {
        "annotation" => db.set_annotation(ids, value)?,
        "url" => db.set_source_url(ids, value)?,
        "name" => {
            for id in ids {
                db.rename_item(*id, value)?;
            }
        }
        other => return Err(format!("unknown property {other}")),
    }
    Ok(Changed::items(ids))
}

/// A null or blank value clears the field; on a field readers fill, that takes the file's value again.
pub fn set_field(db: &Db, ids: &[AssetId], key: &str, value: &Value) -> DbResult<Changed> {
    // a file grouped into an item stands for its item
    let ids = &db.items_of(ids)?;
    let cat = db.field_catalog();
    let f = cat.custom(key).ok_or(format!("unknown field {key}"))?;
    let clear = value.is_null() || value.as_str().is_some_and(|s| s.trim().is_empty());
    db.set_field_by_hand(ids, f, (!clear).then(|| json_to_raw(value)).as_ref())?;
    db.touch(ids)?;
    Ok(Changed::items(ids))
}

/// Sets several fields, passing over any that isn't indexed so the rest is kept.
pub fn set_fields(db: &Db, ids: &[AssetId], fields: Option<&serde_json::Map<String, Value>>) -> DbResult<()> {
    let cat = db.field_catalog();
    for (k, v) in fields.into_iter().flatten().filter(|(k, _)| cat.custom(k).is_none_or(|f| f.indexed)) {
        set_field(db, ids, k, v)?;
    }
    Ok(())
}

pub fn set_rating(db: &Db, ids: &[AssetId], rating: i64) -> DbResult<Changed> {
    // a file grouped into an item stands for its item
    let ids = &db.items_of(ids)?;
    db.set_rating(ids, rating)?;
    Ok(Changed::items(ids))
}

pub fn set_favorite(db: &Db, ids: &[AssetId], on: bool) -> DbResult<Changed> {
    let ids = &db.items_of(ids)?;
    db.set_favorite(ids, on)?;
    Ok(Changed::items(ids).with(Parts::SIDEBAR))
}

pub fn set_explicit(db: &Db, ids: &[AssetId], on: bool) -> DbResult<Changed> {
    let ids = &db.items_of(ids)?;
    db.set_explicit(ids, on)?;
    Ok(Changed::items(ids))
}

/// Whole items to the trash, or back from it with every folder entry of theirs that was there.
pub fn trash(db: &Db, ids: &[AssetId], deleted: bool) -> DbResult<Changed> {
    // a file grouped into an item stands for its item
    let ids = &db.items_of(ids)?;
    db.set_deleted(ids, deleted)?;
    if !deleted {
        db.restore_entries(ids, None)?;
        db.restore_folders(ids)?;
        return Ok(Changed::added(ids, "restore"));
    }
    Ok(Changed::removed(ids, false))
}

/// Items and folders a transfer removed from this library, and the items it left because they changed while they were copied.
pub struct Removed {
    pub gone: Vec<AssetId>,
    pub changed: Vec<AssetId>,
}

/// Permanently remove items confirmed transferred to another library (not via the library's Trash, unless `to_trash`), then each of `folders` (parents first, as packed) left with nothing in it.
/// An item, a grouped file or a folder that changed since it was packed stays, as does anything added meanwhile. An item that also belongs to a folder outside `folders` only leaves these. A folder without a stamp stays.
pub fn remove_transferred(db: &mut Db, paths: &LibraryPaths, sent: &[Sent], folders: &[(i64, String)], to_trash: bool) -> DbResult<(Removed, Changed)> {
    let err = |e: rusqlite::Error| e.to_string();
    let mut out = Removed { gone: Vec::new(), changed: Vec::new() };
    for s in sent {
        if db.stamp(s.id, paths).is_ok_and(|now| now == s.stamp) && db.change_times(s.id)? == s.changed {
            out.gone.push(s.id);
        } else {
            out.changed.push(s.id);
        }
    }
    let packed: std::collections::HashSet<i64> = folders.iter().map(|f| f.0).collect();
    let (mut whole, mut left) = (Vec::new(), Vec::new());
    for &id in &out.gone {
        let (inside, outside): (Vec<i64>, Vec<i64>) = db.asset_folders(id)?.into_iter().map(|f| f.id).partition(|f| packed.contains(f));
        if folders.is_empty() || outside.is_empty() {
            whole.push(id);
        } else {
            for f in inside {
                db.conn.execute("DELETE FROM asset_folders WHERE asset_id = ? AND folder_id = ?", [id, f]).map_err(err)?;
            }
            left.push(id);
        }
    }
    let mut ch = if left.is_empty() { Changed::default() } else { Changed::items(&left).with(Parts::FOLDERS) };
    if !whole.is_empty() {
        let uids = db.uids(&whole)?;
        db.set_deleted(&whole, true)?;
        if !to_trash {
            db.purge_items(&whole)?;
        }
        ch = ch.and(Changed::removed(&whole, !to_trash).with(Parts::TAGS | Parts::FOLDERS).naming(uids));
    }
    if !folders.is_empty() {
        let fch = without_lost_covers(db, || {
            for (id, stamp) in folders.iter().rev() {
                let busy: bool = db
                    .conn
                    .query_row("SELECT EXISTS (SELECT 1 FROM folders WHERE parent_id = ?1) OR EXISTS (SELECT 1 FROM asset_folders x JOIN assets a ON a.id = x.asset_id WHERE x.folder_id = ?1 AND a.deleted = 0)", [id], |r| r.get(0))
                    .map_err(err)?;
                if !busy && db.folder_stamp(*id)? == *stamp {
                    db.delete_folder(*id)?;
                }
            }
            Ok(Changed::parts(Parts::FOLDERS))
        })?;
        ch = ch.and(fch);
    }
    Ok((out, ch))
}

/// Delete in a folder view: see `Db::trash_entries`. The folder's subfolders count, as the view may show their contents.
pub fn trash_in_folder(db: &Db, ids: &[AssetId], folder: i64) -> DbResult<Changed> {
    // a file grouped into an item stands for its item
    let ids = &db.items_of(ids)?;
    let whole = db.trash_entries(ids, folder, true)?;
    Ok(entries_left(ids, &whole))
}

/// Items that left a folder: those in no other folder went to the trash.
fn entries_left(ids: &[AssetId], whole: &[AssetId]) -> Changed {
    let kept: Vec<AssetId> = ids.iter().filter(|i| !whole.contains(i)).copied().collect();
    Changed::items(&kept).and(Changed::removed(whole, false))
}

/// Items dragged out of the trash onto a folder: they come back in that folder only, and the folders they were in before stay as they are.
pub fn restore_to_folder(db: &Db, ids: &[AssetId], folder: i64) -> DbResult<Changed> {
    // a file grouped into an item stands for its item
    let ids = &db.items_of(ids)?;
    let back = db.trashed_among(ids)?;
    db.restore_into(ids, folder)?;
    Ok(returned(ids, &back))
}

/// Items back from the trash, and others that only got a folder entry back.
fn returned(ids: &[AssetId], back: &[AssetId]) -> Changed {
    let rest: Vec<AssetId> = ids.iter().filter(|i| !back.contains(i)).copied().collect();
    Changed::items(&rest).and(Changed::added(back, "restore"))
}

/// Undo of `trash_in_folder`.
pub fn restore_in_folder(db: &Db, ids: &[AssetId], folder: i64) -> DbResult<Changed> {
    // a file grouped into an item stands for its item
    let ids = &db.items_of(ids)?;
    let back = db.trashed_among(ids)?;
    db.set_deleted(ids, false)?;
    db.restore_entries(ids, Some(folder))?;
    Ok(returned(ids, &back))
}

pub fn add_tags(db: &Db, ids: &[AssetId], names: &[String]) -> DbResult<Changed> {
    // a file grouped into an item stands for its item
    let ids = &db.items_of(ids)?;
    let before = db.list_sizes()?;
    db.add_tags(ids, names)?;
    Ok(Changed::items(ids).with(new_lists(db, before)?))
}

/// The tag and folder lists, when an edit added to them.
pub fn new_lists(db: &Db, before: (i64, i64)) -> DbResult<Parts> {
    let now = db.list_sizes()?;
    let mut p = Parts::default();
    if now.0 != before.0 {
        p = p | Parts::TAGS;
    }
    if now.1 != before.1 {
        p = p | Parts::FOLDERS;
    }
    Ok(p)
}

pub fn remove_tags(db: &Db, ids: &[AssetId], tag_ids: &[i64]) -> DbResult<Changed> {
    // a file grouped into an item stands for its item
    let ids = &db.items_of(ids)?;
    for t in tag_ids {
        db.remove_tag(ids, *t)?;
    }
    Ok(Changed { skip_smart_auto_tags: true, ..Changed::items(ids) })
}

/// A thumbnail chosen by the user, for every item in `ids`. The picture is kept apart from the cache, which only holds a copy of it.
pub fn custom_thumbnail(db: &Db, paths: &LibraryPaths, ids: &[AssetId], t: &CustomThumb) -> DbResult<Changed> {
    for id in ids {
        db.choose_picture(paths, *id, &t.bytes)?;
        db.set_thumb_done(*id, true, None, Some(&t.palette), Some(&t.look))?;
        db.settle_thumb(*id, false)?;
        if t.aspect.is_finite() && t.aspect > 0.0 {
            db.conn
                .execute("UPDATE assets SET aspect = ? WHERE id = ? AND kind NOT IN ('image', 'video')", rusqlite::params![t.aspect, *id])
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(Changed::shown(ids, Aspect::Thumbnail))
}

/// Make items' thumbnails from their files again, dropping pictures chosen for them.
pub fn automatic_thumbnail(db: &Db, paths: &LibraryPaths, ids: &[AssetId]) -> DbResult<Changed> {
    db.invalidate_thumbs(ids)?;
    for (id, uid) in db.uids(ids)? {
        db.drop_picture(paths, id, &uid)?;
    }
    Ok(Changed::shown(ids, Aspect::Thumbnail))
}

/// Saves a custom 512px cover image for `id`: the one to keep, and the copy in the thumbnail cache the window shows.
pub fn set_folder_cover(db: &Db, paths: &LibraryPaths, id: i64, bytes: &[u8], palette: Option<&[crate::core::model::PaletteColor]>) -> DbResult<Changed> {
    let (uid, ver) = db.set_folder_cover(id, palette)?;
    db.write_artwork(paths, &uid, ver, bytes)?;
    db.write_thumb(paths, &uid, ver, bytes)?;
    Ok(Changed::looks(Parts::FOLDERS))
}

/// Clears a folder's custom cover; its files go once that is committed.
pub fn clear_folder_cover(db: &Db, id: i64) -> DbResult<Changed> {
    let uid = db.clear_folder_cover(id)?;
    Ok(Changed { covers_gone: vec![uid], ..Changed::looks(Parts::FOLDERS) })
}

/// The covers of folders an edit took away, which `f` made: deleting takes subfolders too, and merging takes same-named ones.
fn without_lost_covers(db: &Db, f: impl FnOnce() -> DbResult<Changed>) -> DbResult<Changed> {
    let before = db.covered_folders()?;
    let mut ch = f()?;
    let left: std::collections::HashSet<i64> = db.covered_folders()?.into_iter().map(|(id, _)| id).collect();
    ch.covers_gone.extend(before.into_iter().filter(|(id, _)| !left.contains(id)).map(|(_, uid)| uid));
    Ok(ch)
}

/// How often an import under way refreshes what's on screen.
const IMPORT_REFRESH: std::time::Duration = std::time::Duration::from_millis(400);

/// Runs on what an import brought in, in the same job: the new items, then those the library already had (see `Brought::known`).
pub type AfterImport = Box<dyn FnOnce(&Db, &[AssetId], &[AssetId]) -> DbResult<()> + Send>;

/// How an import ended, once nothing of it can change any more.
pub struct Imported {
    pub ids: Vec<AssetId>,
    /// files that couldn't be added, then what stopped it if something did; `ids` came in all the same
    pub errors: Vec<String>,
    /// `AfterImport` failed and was undone
    pub unplaced: Option<String>,
    /// The library closed before all of it was in.
    pub cut: bool,
    /// The person stopped it.
    pub cancelled: bool,
}

/// Runs as an import begins.
pub type BeforeImport = Box<dyn FnOnce(&Db) -> DbResult<()> + Send>;

/// How many of the files an import couldn't add are named in its answer; the log has them all.
const ERRORS_TOLD: usize = 100;

/// Told once how an import ended, whichever way it did.
pub type ImportEnded = Box<dyn FnOnce(&Db, Imported) + Send>;

/// Files and folders dropped or sent to the library, imported on the scanner thread with progress; `before` runs first, `after` then runs on the new items, `ended` hears the outcome, and `how` says where they came from (see `Changed::how`). With `take`, files and folders are moved into the library instead of copied.
#[allow(clippy::too_many_arguments)]
pub fn add_paths(lib: &Library, paths: Vec<PathBuf>, copy: bool, take: bool, skip_identical: bool, folder: Option<i64>, clash: OnClash, before: Option<BeforeImport>, after: Option<AfterImport>, ended: Option<ImportEnded>, how: &'static str) -> DbResult<()> {
    // very long folder names arrive as odd paths; where only some are gone, the import adds the rest and names those
    if let Some(first) = paths.first() {
        if !paths.iter().any(|p| p.exists()) {
            return Err(format!("Couldn't add {}: the path is too long or the file is gone", first.display()));
        }
    }
    if take {
        crate::core::import::check_movable(&lib.db, lib.paths(), &paths)?;
    }
    let transfer = crate::core::library::instance::read_transfer(&crate::core::system::app_dirs::data_dir());
    let style = lib.settings().name_suffix;
    let lp = lib.paths().clone();
    let links = lib.entries().links();
    // an Eagle library is brought in as one, with its folders and tags, never as its per-item folders and their thumbnails
    let (eagle, paths): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| crate::core::import::eagle::is_eagle_library(p));
    let closing = lib.shutdown.clone();
    lib.job(move |db, ctx| {
        let mut ended = ended;
        let run = |db: &mut Db| {
            before.map_or(Ok(()), |f| f(db))?;
            let opts = ctx.scan_options();
            let started = chrono::Utc::now().timestamp_millis();
            let sizes = db.list_sizes()?;
            // shown as they arrive, a few times a second: every file would be too many refreshes
            let batch = std::cell::RefCell::new((Vec::new(), std::time::Instant::now()));
            let brought = std::cell::RefCell::new(Vec::new());
            // locations made whose scans haven't said they ended: an import that fails says it for them
            let scanning = std::cell::RefCell::new(std::collections::HashSet::new());
            let step = |s: crate::core::import::ImportStep| {
                match s.location {
                    Some(crate::core::import::Located::Started(id)) => {
                        ctx.clear_root_cancel(id);
                        scanning.borrow_mut().insert(id);
                        ctx.send(LibEvent::Changed(Changed::looks(Parts::LOCATIONS)));
                        ctx.scan_started(id);
                    }
                    Some(crate::core::import::Located::Scanned(id, stats)) => {
                        scanning.borrow_mut().remove(&id);
                        ctx.clear_root_cancel(id);
                        ctx.scan_ended(id, stats);
                    }
                    None => {}
                }
                *ctx.import.lock() = Some(crate::core::library::ImportState { done: s.done, total: s.total, name: s.name.to_string(), started, watch_id: None, phase: s.phase });
                brought.borrow_mut().extend_from_slice(s.new);
                let mut b = batch.borrow_mut();
                b.0.extend_from_slice(s.new);
                if !b.0.is_empty() && b.1.elapsed() >= IMPORT_REFRESH {
                    ctx.send(LibEvent::Changed(Changed { provisional: true, ..Changed::added(&b.0, how) }));
                    ctx.thumbs_wanted.store(true, Ordering::Relaxed);
                    b.0.clear();
                    b.1 = std::time::Instant::now();
                }
            };
            let mut told = vec![];
            let mut eagle_ids = vec![];
            for lib in &eagle {
                let s = if copy {
                    let got = crate::core::import::eagle::import_dot_library_copy(db, &lp, lib, folder, style, links, &step, &ctx.cancel);
                    if got.is_err() {
                        *ctx.import.lock() = None;
                    }
                    let (s, ids) = got?;
                    eagle_ids.extend(ids);
                    s
                } else {
                    let s = crate::core::import::eagle::import_dot_library(db, lib, folder)?;
                    ctx.send(LibEvent::Changed(Changed::looks(Parts::LOCATIONS)));
                    s
                };
                told.push(crate::core::import::eagle::eagle_report(&s, copy));
            }
            let got = if paths.is_empty() { db.rest_added().map(|ids| crate::core::import::Brought { ids, ..Default::default() }) } else { crate::core::import::bring_in_stepped(db, &lp, &paths, copy, take, skip_identical, folder, style, clash, &transfer, &opts, &step, &ctx.cancel, &|id| ctx.is_root_cancelled(id)) };
            *ctx.import.lock() = None;
            for id in scanning.take() {
                ctx.clear_root_cancel(id);
                ctx.scan_ended(id, Default::default());
            }
            let fail = |e: &str| {
                logging::error(e);
                ctx.send(LibEvent::Error(e.to_string().into()));
            };
            // what came in before an error is placed and shown like the rest
            let (crate::core::import::Brought { ids: rest_ids, known, skipped, incomplete, unread, removed, failed }, stopped) = match got {
                Ok(b) => (b, None),
                Err(e) => {
                    let ids = db.items_of(&brought.take())?;
                    if ids.is_empty() && eagle_ids.is_empty() {
                        return Err(e);
                    }
                    fail(&e);
                    (crate::core::import::Brought { ids, ..Default::default() }, Some(e))
                }
            };
            let rest = rest_ids.len() + known.len();
            for (f, e) in &failed {
                logging::error(&format!("couldn't add {}: {e}", f.display()));
            }
            let mut errors: Vec<String> = failed.iter().take(ERRORS_TOLD).map(|(f, e)| format!("{}: {e}", f.display())).collect();
            if failed.len() > ERRORS_TOLD {
                errors.push(format!("{} more couldn't be added", failed.len() - ERRORS_TOLD));
            }
            errors.extend(stopped);
            let mut ids = eagle_ids;
            ids.extend(rest_ids);
            let unplaced = after.and_then(|f| db.tx(|db| f(db, &ids, &known)).err());
            if let Some(e) = &unplaced {
                fail(e);
            }
            if let Some(f) = ended.take() {
                f(db, Imported { ids: ids.iter().chain(&known).copied().collect(), errors, unplaced, cut: closing.load(Ordering::Relaxed), cancelled: ctx.cancel.load(Ordering::Relaxed) });
            }
            let smart_tagged = db.tx(|db| db.apply_smart_auto_tags(&ids))?;
            ctx.thumbs_wanted.store(true, Ordering::Relaxed);
            logging::info(&format!("added {} item(s), folder {folder:?}", ids.len()));
            let target = folder.and_then(|f| db.folders().ok()?.into_iter().find(|x| x.id == f).map(|x| x.name));
            let nothing = rest == 0 && skipped == 0;
            if (!paths.is_empty() || eagle.is_empty()) && !(nothing && (removed || !failed.is_empty())) {
                let s = if rest == 1 { "" } else { "s" };
                let ss = if skipped == 1 { "" } else { "s" };
                ctx.send(LibEvent::Done(match (take, rest, skipped, target) {
                    (_, 0, sk, _) if sk > 0 => Said::new("results.add.skipped", json!({"count": sk}), format!("Skipped {sk} existing file{ss}")),
                    (true, _, sk, Some(name)) if sk > 0 => Said::new("results.add.movedToSkipped", json!({"count": rest, "folder": name, "skipped": sk}), format!("Moved {rest} item{s} to {name} ({sk} skipped)")),
                    (true, _, sk, None) if sk > 0 => Said::new("results.add.movedSkipped", json!({"count": rest, "skipped": sk}), format!("Moved {rest} item{s} ({sk} skipped)")),
                    (false, _, sk, Some(name)) if sk > 0 => Said::new("results.add.addedToSkipped", json!({"count": rest, "folder": name, "skipped": sk}), format!("Added {rest} item{s} to {name} ({sk} skipped)")),
                    (false, _, sk, None) if sk > 0 => Said::new("results.add.addedSkipped", json!({"count": rest, "skipped": sk}), format!("Added {rest} item{s} ({sk} skipped)")),
                    (true, _, _, Some(name)) => Said::new("results.add.movedTo", json!({"count": rest, "folder": name}), format!("Moved {rest} item{s} to {name}")),
                    (true, _, _, None) => Said::new("results.add.moved", json!({"count": rest}), format!("Moved {rest} item{s}")),
                    (false, _, _, Some(name)) => Said::new("results.add.addedTo", json!({"count": rest, "folder": name}), format!("Added {rest} item{s} to {name}")),
                    (false, _, _, None) => Said::new("results.add.added", json!({"count": rest}), format!("Added {rest} item{s}")),
                }));
            }
            let said = match failed.as_slice() {
                [] => None,
                [(f, e)] => {
                    let name = crate::core::system::filesystem::name_of(f);
                    Some(Said::new("results.add.failedOne", json!({"name": name, "error": e}), format!("{name} couldn't be added: {e}")))
                }
                many => Some(Said::new("results.add.failed", json!({"count": many.len()}), format!("{} files couldn't be added", many.len()))),
            };
            if let Some(said) = said {
                ctx.send(if nothing && eagle.is_empty() { LibEvent::Error(said) } else { LibEvent::Warning(said) });
            }
            if let Some((n, name)) = incomplete {
                let text = if n == 1 { format!("1 model uses files that weren't copied, such as {name}. Add its whole folder, or link the folder instead.") } else { format!("{n} models use files that weren't copied, such as {name}. Add their whole folders, or link the folders instead.") };
                ctx.send(LibEvent::Warning(Said::new("results.add.incomplete", json!({"count": n, "name": name}), text)));
            }
            if let Some((n, name)) = unread {
                let text = if n == 1 { format!("The folder {name} couldn't be read, so its files weren't added.") } else { format!("{n} folders couldn't be read, so their files weren't added. The first is {name}.") };
                ctx.send(LibEvent::Warning(Said::new("results.add.unread", json!({"count": n, "name": name}), text)));
            }
            for t in told {
                ctx.send(LibEvent::Done(t));
            }
            // intermediate batches were provisional (window refresh only); announce the final paired items once for the API and system notification
            let c = if ids.is_empty() { Changed::default() } else { Changed::added(&ids, how) };
            let c = if smart_tagged.is_empty() { c } else { c.and(Changed::items(&smart_tagged).with(Parts::TAGS | Parts::SMART)) };
            let c = if known.is_empty() { c } else { c.and(Changed::items(&known).with(Parts::FOLDERS)) };
            let c = if eagle.is_empty() { c } else { c.with(Parts::ALL) };
            Ok(Changed { skip_smart_auto_tags: true, ..c.with(new_lists(db, sizes)?) })
        };
        let res = run(db);
        if let (Err(e), Some(f)) = (&res, ended) {
            f(db, Imported { ids: vec![], errors: vec![e.clone()], unplaced: None, cut: closing.load(Ordering::Relaxed), cancelled: false });
        }
        res
    });
    lib.kick_thumbs();
    Ok(())
}

/// What an add does with a file whose bytes the library already holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnDuplicate {
    #[default]
    Keep,
    Skip,
    Tell,
}

/// One file into the store, compared with what the library holds unless `dup` is Keep: the item made (none when skipped as a duplicate) and the item it duplicates.
#[allow(clippy::too_many_arguments)]
pub fn import_checked(db: &mut Db, lp: &LibraryPaths, src: crate::core::import::Incoming, name: &str, url: Option<&str>, folder: Option<i64>, style: crate::core::store::SuffixStyle, dup: OnDuplicate) -> DbResult<(Option<AssetId>, Option<AssetId>)> {
    import_checked_with_thumb(db, lp, src, name, url, folder, style, dup, None)
}

/// Like `import_checked`, applying `thumb` inside the insert transaction when the item is added.
#[allow(clippy::too_many_arguments)]
pub(crate) fn import_checked_with_thumb(db: &mut Db, lp: &LibraryPaths, src: crate::core::import::Incoming, name: &str, url: Option<&str>, folder: Option<i64>, style: crate::core::store::SuffixStyle, dup: OnDuplicate, thumb: Option<&CustomThumb>) -> DbResult<(Option<AssetId>, Option<AssetId>)> {
    let found = if dup == OnDuplicate::Keep || db.had_added(&src.named(name)) {
        None
    } else {
        let (size, hash) = match &src {
            crate::core::import::Incoming::Bytes(b) => (b.len() as u64, blake3::hash(b).to_hex().to_string()),
            crate::core::import::Incoming::File(p) | crate::core::import::Incoming::VerifiedFile(p) | crate::core::import::Incoming::Linked(p) | crate::core::import::Incoming::Moved(p) => (std::fs::metadata(p).map_err(|e| e.to_string())?.len(), crate::core::system::filesystem::content_hash(p).map_err(|e| e.to_string())?),
        };
        let of = same_content(db, size, &hash)?;
        Some((hash, of))
    };
    if let (Some((_, Some(of))), OnDuplicate::Skip) = (&found, dup) {
        return Ok((None, Some(*of)));
    }
    let (id, _) = crate::core::import::import_one_with_thumb(db, lp, src, name, folder, crate::core::store::OnClash::Keep, style, url, thumb)?;
    if let Some((hash, _)) = &found {
        db.set_content_hash(id, hash)?;
    }
    Ok((Some(id), found.and_then(|f| f.1)))
}

/// The item, not in the trash, whose file has these bytes; hashes of items of the same size are worked out and kept on the way, as the duplicate finder would.
pub fn same_content(db: &Db, size: u64, hash: &str) -> DbResult<Option<AssetId>> {
    if size == 0 {
        return Ok(None);
    }
    for a in db.assets(&db.ids_of_size(size as i64)?)? {
        let h = match &a.content_hash {
            Some(h) => h.clone(),
            None => match crate::core::system::filesystem::content_hash(std::path::Path::new(&a.abs_path)) {
                Ok(h) => {
                    db.set_content_hash(a.id, &h)?;
                    h
                }
                Err(_) => continue,
            },
        };
        if h == hash {
            return Ok(Some(a.id));
        }
    }
    Ok(None)
}

#[derive(Default)]
pub struct FolderArgs {
    pub id: Option<i64>,
    pub ids: Vec<AssetId>,
    pub name: Option<String>,
    pub parent: Option<i64>,
    pub value: Option<String>,
    pub before: Option<i64>,
}

pub fn folder_op(db: &Db, op: &str, mut a: FolderArgs) -> DbResult<Changed> {
    a.ids = db.items_of(&a.ids)?;
    let id = || a.id.ok_or("id");
    match op {
        "create" => {
            let fid = db.create_folder(a.name.as_deref().unwrap_or("New folder"), a.parent)?;
            if !a.ids.is_empty() {
                db.add_to_folder(&a.ids, fid)?;
            }
        }
        "rename" => db.rename_folder(id()?, a.name.as_deref().unwrap_or(""))?,
        "delete" => return without_lost_covers(db, || Ok(Changed::removed(&db.delete_folder(id()?)?, false).with(Parts::FOLDERS))),
        "move" => db.move_folder(id()?, a.parent)?,
        // into the same-named folder `parent`
        "merge" => {
            return without_lost_covers(db, || {
                db.merge_folder(id()?, a.parent.ok_or("parent")?)?;
                Ok(Changed::items(&a.ids).with(Parts::FOLDERS))
            })
        }
        "place" => db.place_folder(id()?, a.parent, a.before)?,
        "sort" => {
            // value: asc or desc, by name, or count-asc or count-desc by the items held; with -all for every level
            let v = a.value.as_deref().unwrap_or("asc");
            let by_count = v.starts_with("count-");
            let v = v.trim_start_matches("count-");
            db.sort_folders(a.parent, v.starts_with("desc"), v.ends_with("-all"), by_count)?
        }
        "clone" => {
            db.clone_folder(id()?)?;
        }
        "clear" => db.clear_folders(&a.ids)?,
        // the directory of a missing one
        "make_dir" => db.make_folder_dir(id()?)?,
        "color" => db.set_folder_color(id()?, a.value.as_deref())?,
        "icon" => db.set_folder_icon(id()?, a.value.as_deref())?,
        "add" => db.add_to_folder(&a.ids, id()?)?,
        // `value`: the folder being viewed, which they leave with its subfolders (it may show their contents), or `all` for every folder they are in
        "move_items" => {
            let target = id()?;
            match a.value.as_deref().and_then(|v| v.parse::<i64>().ok()) {
                Some(from) if from == target => {}
                Some(from) => db.remove_from_folder_tree(&a.ids, from)?,
                None => db.clear_folders(&a.ids)?,
            }
            db.add_to_folder(&a.ids, target)?;
        }
        // through the trash, like Delete in that folder
        "remove" => return Ok(entries_left(&a.ids, &db.trash_entries(&a.ids, id()?, false)?)),
        // undo of a fresh `add`
        "unadd" => db.remove_from_folder(&a.ids, id()?)?,
        // taken out of a folder and any subfolders shown in it
        "unadd_tree" => db.remove_from_folder_tree(&a.ids, id()?)?,
        "reorder" => db.reorder_in_folder(id()?, &a.ids, a.before)?,
        other => return Err(format!("unknown folder op {other}")),
    }
    let items = Changed::items(&a.ids);
    Ok(match op {
        "add" | "move_items" | "unadd" | "unadd_tree" | "clear" | "reorder" => items,
        // the folders' order and looks: a search can't ask for them (a place may take a folder to another parent, which a view with subfolders sees)
        "sort" | "icon" | "make_dir" => Changed::looks(Parts::FOLDERS),
        "create" if a.ids.is_empty() => Changed::looks(Parts::FOLDERS),
        _ => items.with(Parts::FOLDERS),
    })
}

/// The tags given to what a folder holds and gets; a name may have commas.
pub fn folder_auto_tags(db: &Db, id: i64, tags: &[String]) -> DbResult<Changed> {
    let tags: Vec<String> = tags.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
    let tagged = db.set_folder_auto_tags(id, &tags)?;
    Ok(if tagged.is_empty() { Changed::looks(Parts::FOLDERS) } else { Changed::items(&tagged).with(Parts::FOLDERS | Parts::TAGS) })
}

#[derive(Default)]
pub struct TagArgs {
    pub id: Option<i64>,
    pub name: Option<String>,
    pub group: Option<i64>,
    pub color: Option<String>,
}

pub fn tag_op(db: &mut Db, op: &str, a: TagArgs) -> DbResult<Changed> {
    let id = || a.id.ok_or("id");
    let group = || a.group.ok_or("group");
    match op {
        "rename" => db.rename_tag(id()?, a.name.as_deref().unwrap_or(""))?,
        "delete" => db.delete_tag(id()?)?,
        "rename_group" => db.rename_tag_group(id()?, a.name.as_deref().unwrap_or("Group"))?,
        // name carries the icon
        "group_look" => db.set_tag_group_look(id()?, a.color.as_deref(), a.name.as_deref())?,
        "delete_group" => db.delete_tag_group(id()?)?,
        "star" => db.set_tag_starred(id()?, true)?,
        "unstar" => db.set_tag_starred(id()?, false)?,
        "group" => db.set_tag_group(id()?, a.group)?,
        "add_to_group" => db.add_tag_to_group(id()?, group()?)?,
        "remove_from_group" => db.remove_tag_from_group(id()?, group()?)?,
        "new_tag" => {
            let t = db.get_or_create_tag(a.name.as_deref().unwrap_or("New tag"))?;
            if let Some(g) = a.group {
                db.add_tag_to_group(t, g)?;
            }
        }
        "color" => {
            db.conn.execute("UPDATE tags SET color = ? WHERE id = ?", rusqlite::params![a.color, a.id]).map_err(|e| e.to_string())?;
        }
        other => return Err(format!("unknown tag op {other}")),
    }
    // a search names tags and their groups, never their stars or colours
    Ok(match op {
        "group_look" => Changed::looks(Parts::TAG_GROUPS),
        "rename_group" | "delete_group" => Changed::parts(Parts::TAG_GROUPS),
        "delete" | "group" | "add_to_group" | "remove_from_group" => Changed::parts(Parts::TAGS | Parts::TAG_GROUPS),
        "new_tag" if a.group.is_some() => Changed::parts(Parts::TAGS | Parts::TAG_GROUPS),
        "rename" => Changed::parts(Parts::TAGS),
        _ => Changed::looks(Parts::TAGS),
    })
}

#[derive(Default)]
pub struct SmartArgs {
    pub id: Option<i64>,
    pub name: Option<String>,
    pub query: Option<String>,
    pub icon: Option<String>,
    pub group_by: Option<String>,
    /// Minimum items per automatic subfolder (`Some(0)` clears; `None` keeps current on update).
    pub group_min: Option<i64>,
    /// `create` inside it, or `place` under it (none: top level).
    pub parent: Option<i64>,
    /// `place` just before this sibling (none: last).
    pub before: Option<i64>,
    pub auto_tags: Option<Vec<String>>,
}

/// `update` keeps what is not given, and gives the tags once, as the folder is after it.
pub fn smart_op(db: &Db, op: &str, a: SmartArgs) -> DbResult<Changed> {
    let mut moved = false;
    let mut tagged = Vec::new();
    match op {
        "create" => {
            let new_id = db.create_smart_folder_in(a.name.as_deref().unwrap_or("Smart folder"), a.query.as_deref().unwrap_or(""), a.parent, a.group_by.as_deref(), a.group_min)?;
            if let Some(tags) = &a.auto_tags {
                db.store_smart_folder_auto_tags(new_id, tags)?;
            }
            if a.parent.is_some() || a.auto_tags.is_some() {
                tagged = db.backfill_smart_related_auto_tags(new_id)?;
            }
        }
        "place" => {
            let id = a.id.ok_or("id")?;
            moved = db.smart_folders()?.into_iter().find(|f| f.id == id).is_some_and(|f| f.parent_id != a.parent);
            db.place_smart_folder(id, a.parent, a.before)?;
            if moved {
                tagged = db.backfill_smart_related_auto_tags(id)?;
            }
        }
        "update" => {
            let id = a.id.ok_or("id")?;
            let cur = db.smart_folders()?.into_iter().find(|f| f.id == id).ok_or("smart folder not found")?;
            let gb = match &a.group_by {
                Some(s) => Some(s.as_str()),
                None => cur.group_by.as_deref(),
            };
            let gm = match a.group_min {
                Some(n) => Some(n),
                None => cur.group_min,
            };
            // the minimum only hides small groups, so it changes nothing the folder finds
            let finds_changed = a.query.as_deref().is_some_and(|q| q != cur.query) || gb.map(str::trim).filter(|s| !s.is_empty()) != cur.group_by.as_deref().filter(|s| !s.is_empty());
            db.update_smart_folder(id, a.name.as_deref().unwrap_or(&cur.name), a.query.as_deref().unwrap_or(&cur.query), gb, gm)?;
            if finds_changed {
                if let Some(tags) = &a.auto_tags {
                    db.store_smart_folder_auto_tags(id, tags)?;
                }
                tagged = db.backfill_smart_related_auto_tags(id)?;
            } else if let Some(tags) = &a.auto_tags {
                tagged = db.set_smart_folder_auto_tags(id, tags)?;
            }
        }
        "delete" => db.delete_smart_folder(a.id.ok_or("id")?)?,
        "icon" => {
            db.conn.execute("UPDATE smart_folders SET icon = ? WHERE id = ?", rusqlite::params![a.icon, a.id]).map_err(|e| e.to_string())?;
        }
        other => return Err(format!("unknown smart folder op {other}")),
    }
    // what a smart folder shows changes with its query, grouping, or subfolders
    let base = if a.query.is_some() || a.group_by.is_some() || a.group_min.is_some() || moved || matches!(op, "create" | "delete") { Changed::parts(Parts::SMART) } else { Changed::looks(Parts::SMART) };
    Ok(if tagged.is_empty() { base } else { Changed { skip_smart_auto_tags: true, ..base.and(Changed::items(&tagged).with(Parts::TAGS)) } })
}

/// Adds, removes or reorders the sidebar's favorites: `add` and `remove` one `{kind, id}` (kind folder, smart, root or tag), `set` the whole list.
pub(crate) fn favorite_op(db: &Db, op: &str, kind: Option<&str>, id: Option<i64>, list: Option<Vec<Value>>) -> DbResult<Changed> {
    let mut favs = db.favorites();
    let same = |v: &Value| v["kind"].as_str() == kind && v["id"].as_i64() == id;
    match op {
        "add" => {
            if !favs.iter().any(same) {
                favs.push(json!({ "kind": kind, "id": id }));
            }
        }
        "remove" => favs.retain(|v| !same(v)),
        "set" => favs = list.unwrap_or_default(),
        other => return Err(format!("unknown favorite op {other}")),
    }
    db.set_favorites(&favs)?;
    Ok(Changed { parts: Parts::SIDEBAR, ..Default::default() })
}

/// Failed file work done again (`retry` true) or forgotten, the file staying where it is.
pub(crate) fn retry_file_ops(db: &mut Db, ids: &[i64], retry: bool) -> DbResult<()> {
    db.tx(|db| {
        for id in ids {
            if retry {
                db.conn.execute("UPDATE file_ops SET state = 'pending', error = NULL WHERE id = ? AND state = 'failed' AND kind IN ('recycle', 'place', 'unplace', 'move', 'move_dir')", [id]).map_err(|e| e.to_string())?;
            } else {
                db.conn.execute("DELETE FROM file_ops WHERE id = ? AND state = 'failed'", [id]).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })
}

/// Saves or clears viewer state kept per item under a plugin namespace (`curio.reader`, `curio.models`), without changing anything the window lists.
pub(crate) fn set_item_state(db: &Db, namespace: &str, id: AssetId, value: &Value) -> DbResult<Changed> {
    db.set_plugin_item_data(namespace, id, Some(value).filter(|v| !v.is_null()))?;
    Ok(Changed::default())
}

