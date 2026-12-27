//! A library's upkeep: backups when due, maintenance and old temporary files.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;
use serde::{Deserialize, Serialize};
use serde_json::json;
use crate::core::db::{Db, DbResult};
use crate::core::system::{logging, rest};
use crate::core::model::*;
use crate::core::said::Said;
use crate::core::thumbs;
use crate::core::library::paths::LibraryPaths;
use crate::core::library::settings::HashPolicy;
use crate::core::library::LibEvent;
use crate::core::library::Ctx;

/// Last backup results, kept in `meta` for Settings.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BackupStatus {
    pub last_ok_at: Option<i64>,
    pub last_ok_dir: Option<String>,
    pub last_error_at: Option<i64>,
    pub last_error: Option<String>,
}

pub fn backup_status(db: &Db) -> BackupStatus {
    db.meta_get("backup_status").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub(super) fn backup_due(db: &Db, ctx: &Ctx) -> bool {
    let every = ctx.settings.read().backup_every_hours;
    if every == 0 || !ctx.backup_dirty.load(Ordering::Relaxed) {
        return false;
    }
    backup_status(db).last_ok_at.is_none_or(|t| now_ms() - t >= every as i64 * 3_600_000)
}

/// Back up, record the result and apply retention. Errors are also sent to the window.
pub(super) fn run_backup(db: &Db, ctx: &Ctx, kind: &str) -> DbResult<PathBuf> {
    *ctx.busy.lock() = Some("Backing up".into());
    // edits made while the copy runs mark the library changed again
    let was_dirty = ctx.backup_dirty.swap(false, Ordering::Relaxed);
    let dest = ctx.backup_dest();
    let res = crate::core::library::backup::backup(db, &dest, &ctx.library_id, kind);
    let mut st = backup_status(db);
    match &res {
        Ok(dir) => {
            st.last_ok_at = Some(now_ms());
            st.last_ok_dir = Some(dir.to_string_lossy().to_string());
            st.last_error = None;
            st.last_error_at = None;
            if !ctx.backup_dirty.load(Ordering::Relaxed) {
                let _ = db.meta_set("backup_dirty", "0");
            }
            let removed = crate::core::library::backup::prune_backups(&dest, ctx.settings.read().backup_keep, &ctx.library_id);
            logging::info(&format!("{kind} backup saved to {}; {removed} old backup(s) removed", dir.display()));
        }
        Err(e) => {
            if was_dirty {
                ctx.backup_dirty.store(true, Ordering::Relaxed);
            }
            st.last_error_at = Some(now_ms());
            st.last_error = Some(e.clone());
            logging::error(&format!("{kind} backup failed: {e}"));
            ctx.send(LibEvent::Error(Said::new("errors.backup.failed", json!({"error": e}), format!("Backup failed: {e}"))));
        }
    }
    let _ = db.meta_set("backup_status", &serde_json::to_string(&st).unwrap_or_default());
    *ctx.busy.lock() = None;
    res
}

pub(super) fn run_maintenance(db: &mut Db, ctx: &Ctx, compact: bool) -> DbResult<()> {
    if compact {
        *ctx.busy.lock() = Some("Optimizing".into());
    }
    let opt = db.optimize(compact);
    if compact {
        *ctx.busy.lock() = None;
    }
    if let Err(e) = &opt {
        logging::warn(&format!("optimize: {e}"));
    }
    clean_tmp(&ctx.paths.tmp);
    ctx.uploads.tidy(&ctx.paths);
    // held open for longer than the store goes on trying, on a server perhaps for weeks before the library opens again
    if let Err(e) = crate::core::store::journal::renew_waiting(db, &ctx.paths) {
        logging::warn(&e);
    }
    let stored = thumbs::remove_stored_previews(&ctx.paths.previews);
    if stored > 0 {
        logging::info(&format!("removed {stored} viewer previews kept on disk by earlier versions"));
    }
    keep_folder_covers(db, &ctx.paths);
    let versions = old_thumbnails(db, &ctx.paths.thumbs);
    if versions > 0 {
        logging::info(&format!("removed {versions} thumbnails replaced by newer ones"));
    }
    crate::core::library::thumbnailing::find_old(db, ctx);
    if compact {
        match stray_artwork(db, &ctx.paths) {
            Ok(0) => {}
            Ok(n) => logging::info(&format!("removed {n} chosen thumbnails and covers whose items and folders are gone")),
            Err(e) => logging::warn(&format!("looking for stray artwork: {e}")),
        }
    }
    let limit = ctx.settings.read().cache_limit_mb * 1024 * 1024;
    // one an earlier version wrote may be a choice that is nowhere else
    let size = match db.unsettled_thumbs(&ctx.paths.thumbs) {
        Ok(stay) => thumbs::enforce_cache_limit(&[&ctx.paths.thumbs, &ctx.paths.previews], limit, &stay),
        Err(e) => {
            logging::warn(&format!("the thumbnail cache keeps its size: {e}"));
            0
        }
    };
    logging::info(&format!("maintenance done; thumbnail cache {} MB", size / 1024 / 1024));
    match crate::core::store::orphans::managed_orphans(db, &ctx.paths, true) {
        Ok(o) if !o.is_empty() => logging::info(&format!("{} files in the library's own folder belong to no item; see Settings › Storage", o.len())),
        Ok(_) => {}
        Err(e) => logging::warn(&format!("looking for stray files: {e}")),
    }
    refill_quick_hashes(db, &ctx.cancel);
    // hashing policies
    let policy = ctx.settings.read().hash_policy;
    if policy != HashPolicy::OnDemand {
        let limit = if policy == HashPolicy::SmallFiles { (ctx.settings.read().hash_small_limit_mb * 1024 * 1024).min(i64::MAX as u64) as i64 } else { i64::MAX };
        let ids: Vec<AssetId> = {
            let Ok(mut st) = db.conn.prepare("SELECT id FROM assets WHERE content_hash IS NULL AND status = 0 AND part_of IS NULL AND size <= ? LIMIT 5000") else { return opt };
            st.query_map([limit], |r| r.get(0)).map(|r| r.filter_map(|x| x.ok()).collect()).unwrap_or_default()
        };
        for chunk in ids.chunks(64) {
            if ctx.cancel.load(Ordering::Relaxed) || rest::resting() {
                break;
            }
            let mut hashed = Vec::new();
            for &id in chunk {
                if ctx.cancel.load(Ordering::Relaxed) {
                    break;
                }
                if let Some(p) = db.abs_path(id) {
                    if let Ok(h) = crate::core::system::filesystem::content_hash(&p) {
                        hashed.push((id, h));
                    }
                }
            }
            if !hashed.is_empty() {
                let _ = db.tx(|db| {
                    for (id, h) in &hashed {
                        db.set_content_hash(*id, h)?;
                    }
                    Ok(())
                });
            }
        }
    }
    opt
}

/// Earlier versions keep folder covers in the cache alone. Run before anything that empties it.
pub fn keep_folder_covers(db: &Db, paths: &LibraryPaths) {
    let Ok(mut st) = db.conn.prepare("SELECT uid_text(uid), cover_ver FROM folders WHERE cover_ver > 0") else { return };
    let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) else { return };
    for (uid, ver) in rows.flatten() {
        let kept = thumbs::artwork_path(&paths.artwork, &uid, ver);
        if kept.exists() {
            continue;
        }
        if let Ok(bytes) = thumbs::read_thumb(&paths.thumbs, &uid, ver) {
            match thumbs::write_bytes(&bytes, &kept) {
                Ok(()) => thumbs::versions(&paths.artwork, &uid).into_iter().filter(|(v, _)| *v != Some(ver)).for_each(|(_, p)| drop(std::fs::remove_file(p))),
                Err(e) => logging::warn(&format!("keeping a folder's cover: {e}")),
            }
        }
    }
}

/// Quick hashes tell a file moved outside Curio from a new one, so those cleared by an upgrade are made again, some at a time.
fn refill_quick_hashes(db: &mut Db, cancel: &std::sync::atomic::AtomicBool) {
    let rows: Vec<(AssetId, i64, Option<i64>)> = {
        let Ok(mut st) = db.conn.prepare("SELECT id, size, mtime FROM assets WHERE quick_hash IS NULL AND status = 0 AND size > 0 LIMIT 5000") else { return };
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|r| r.filter_map(|x| x.ok()).collect()).unwrap_or_default()
    };
    for chunk in rows.chunks(64) {
        if cancel.load(Ordering::Relaxed) || rest::resting() {
            return;
        }
        let made: Vec<(AssetId, String, i64, Option<i64>)> = chunk.iter().filter_map(|&(id, size, mtime)| Some((id, crate::core::system::filesystem::quick_hash(&db.abs_path(id)?, size as u64).ok()?, size, mtime))).collect();
        let _ = db.tx(|db| made.iter().try_for_each(|(id, q, size, mtime)| db.set_quick_hash_if(*id, q, *size, *mtime)));
    }
}

/// How long a chosen picture outlives its item or folder, or the one that took its place.
const STRAY_ARTWORK_AGE: Duration = Duration::from_secs(90 * 24 * 60 * 60);

fn stray_artwork(db: &Db, paths: &LibraryPaths) -> DbResult<usize> {
    Ok(thumbs::remove_stray_artwork(&paths.artwork, &db.artwork_versions()?, STRAY_ARTWORK_AGE))
}

/// Thumbnails an asset has newer ones of, which writing a new one once left behind when its version had gone up twice.
fn old_thumbnails(db: &Db, dir: &Path) -> usize {
    let mut current: std::collections::HashMap<String, i64> = {
        let Ok(mut st) = db.conn.prepare("SELECT uid_text(uid), thumb_ver FROM assets") else { return 0 };
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map(|rows| rows.filter_map(|x| x.ok()).map(|(uid, ver)| (thumbs::cache_key(&uid).into_owned(), ver)).collect()).unwrap_or_default()
    };
    if let Ok(mut st) = db.conn.prepare("SELECT uid_text(uid), cover_ver FROM folders WHERE cover_ver <> 0") {
        if let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
            for (uid, ver) in rows.flatten() {
                current.insert(thumbs::cache_key(&uid).into_owned(), if ver > 0 { ver } else { i64::MAX });
            }
        }
    }
    thumbs::remove_old_versions(dir, &current)
}

/// Leftovers in the cache's tmp folder; recent ones may belong to work still under way.
fn clean_tmp(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let young = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_none_or(|age| age < Duration::from_secs(600));
        if young {
            continue;
        }
        let p = e.path();
        let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
    }
}
