//! The scanner thread: locations read, the store kept in step with the index, auto-import.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use crossbeam_channel::{unbounded, Receiver, Sender};
use serde_json::{json, Value};
use crate::core::db::Db;
use crate::core::system::{filesystem, logging, phone, rest};
use crate::core::model::*;
use crate::core::said::Said;
use crate::core::scan::{self};
use crate::core::scan::watcher::{FsWatcher, WatchBatch};
use crate::core::library::ScanNote;
use crate::core::library::changes::Parts;
use crate::core::library::changes::Aspect;
use crate::core::library::upkeep::run_backup;
use crate::core::library::upkeep::backup_due;
use crate::core::library::upkeep::run_maintenance;
use crate::core::library::writer::guard;
use crate::core::library::changes::Changed;
use crate::core::library::LibEvent;
use crate::core::library::ScanJob;
use crate::core::library::Ctx;

const UNSETTLED_TRIES: u32 = 8;

/// Applies a location's auto-tags to newly discovered files, then evaluates reactive smart-folder auto-tags.
fn apply_auto_tags(db: &mut Db, root: Option<&Root>, ch: &mut Changed) {
    if ch.provisional {
        return;
    }
    if let Some(r) = root {
        if !r.auto_tags.is_empty() && !ch.added.is_empty() {
            match db.tx(|db| db.add_tags_new(&ch.added, &r.auto_tags)) {
                Ok(tagged) if !tagged.is_empty() => {
                    ch.parts = ch.parts | Parts::TAGS | Parts::SMART;
                    ch.requery = true;
                }
                Ok(_) => {}
                Err(e) => logging::warn(&format!("location auto-tags: {e}")),
            }
        }
    }
    if ch.skip_smart_auto_tags {
        return;
    }
    let mut targets = Vec::with_capacity(ch.added.len() + ch.ids.len());
    targets.extend_from_slice(&ch.added);
    targets.extend_from_slice(&ch.ids);
    if targets.is_empty() {
        return;
    }
    match db.tx(|db| db.apply_smart_auto_tags(&targets)) {
        Ok(tagged) if !tagged.is_empty() => {
            ch.ids.extend(tagged);
            ch.ids.sort();
            ch.ids.dedup();
            ch.parts = ch.parts | Parts::TAGS | Parts::SMART;
            ch.requery = true;
        }
        Ok(_) => {}
        Err(e) => logging::warn(&format!("smart folder auto-tags: {e}")),
    }
}

/// Follow changes made in the store outside Curio (`only` = the notified paths, `None` = everything), then arrange what they queued.
fn reconcile_store(db: &mut Db, ctx: &Ctx, self_tx: &Sender<ScanJob>, only: Option<&[PathBuf]>, unsettled_tries: &mut HashMap<PathBuf, u32>, shutdown: &Arc<AtomicBool>) {
    *ctx.busy.lock() = Some("Checking the library's files".into());
    match crate::core::store::outside::reconcile(db, &ctx.paths, only, ctx.entries, crate::core::model::now_ms()) {
        Ok(mut r) => {
            match crate::core::grouping::companions::after_store_items(db, &ctx.paths, &r.adopted, &ctx.scan_options().companions) {
                Ok(pairs) => {
                    r.adopted.retain(|id| !pairs.iter().any(|p| p.1 == *id));
                    r.changed.extend(pairs.iter().map(|p| p.0));
                }
                Err(e) => logging::warn(&format!("grouping files added to the library's folder: {e}")),
            }
            if !r.is_empty() {
                let mut ch = Changed::files(&r.changed).and(Changed::added(&r.adopted, "scan"));
                if r.folders {
                    ch = ch.with(Parts::FOLDERS);
                }
                apply_auto_tags(db, None, &mut ch);
                ctx.send(LibEvent::Changed(ch));
            }
            if !r.adopted.is_empty() {
                ctx.thumbs_wanted.store(true, Ordering::Relaxed);
                logging::info(&format!("{} file(s) added to the library's folder by hand became items", r.adopted.len()));
            }
            for p in &r.problems {
                logging::warn(&format!("files changed outside Curio: {p}"));
            }
            if let Some(first) = r.problems.first() {
                ctx.send(LibEvent::Error(Said::new("errors.watch.notFollowed", json!({"error": first}), format!("A change made in the library's folder couldn't be followed: {first}"))));
            }
            let active: HashSet<&PathBuf> = r.unsettled.iter().collect();
            unsettled_tries.retain(|p, _| active.contains(p));
            let retry: Vec<PathBuf> = r
                .unsettled
                .into_iter()
                .filter(|p| {
                    let n = unsettled_tries.entry(p.clone()).or_insert(0);
                    *n += 1;
                    *n <= UNSETTLED_TRIES
                })
                .collect();
            if !retry.is_empty() {
                // still being written: look again once they have been still for a while
                if let Some(root) = db.roots().unwrap_or_default().into_iter().find(|r| r.kind == RootKind::Managed) {
                    let (tx, sd) = (self_tx.clone(), shutdown.clone());
                    let max_n = retry.iter().filter_map(|p| unsettled_tries.get(p).copied()).max().unwrap_or(1);
                    let delay = Duration::from_millis((crate::core::store::outside::SETTLE_MS as u64 + 500).saturating_mul(max_n as u64));
                    std::thread::spawn(move || {
                        std::thread::sleep(delay);
                        if !sd.load(Ordering::Relaxed) {
                            let _ = tx.send(ScanJob::Watch(WatchBatch { root_id: root.id, paths: retry, rescan: false }));
                        }
                    });
                }
            }
        }
        Err(e) => logging::error(&format!("following changes in the library's folder: {e}")),
    }
    *ctx.busy.lock() = None;
    if db.store_dirty_any() {
        let _ = self_tx.send(ScanJob::SyncStore);
    }
}

/// Items per store pass, so scans and imports queued meanwhile get their turn during a large rearrangement.
const STORE_BATCH: i64 = 500;

/// A queued entry whose store pass failed is tried again after this pause, doubled at each further failure; the user is told when it fails for the `STORE_TRIES`th time, about half a minute on.
const STORE_RETRY_PAUSE: Duration = Duration::from_millis(500);

const STORE_TRIES: u32 = 7;

fn store_retry_pause(failures: u32) -> Duration {
    STORE_RETRY_PAUSE * 2u32.pow(failures - 1)
}

/// One store pass. `tries` counts the failed passes of each queued entry (`0` the folder tree) since it last moved; returns the entries that failed in this one.
fn sync_store(db: &mut Db, ctx: &Ctx, self_tx: &Sender<ScanJob>, tries: &mut HashMap<AssetId, u32>) -> Vec<AssetId> {
    if !db.store_dirty_any() {
        return vec![];
    }
    *ctx.busy.lock() = Some("Arranging the library's files".into());
    let style = ctx.settings.read().name_suffix;
    let mut failed: Vec<AssetId> = vec![];
    match crate::core::store::sync::sync(db, &ctx.paths, ctx.entries, style, STORE_BATCH) {
        Ok(r) => {
            if !r.moved.is_empty() {
                ctx.send(LibEvent::Changed(Changed::files(&r.moved)));
            }
            for id in &r.moved {
                tries.remove(id);
            }
            failed = r.problems.iter().map(|(id, _)| *id).collect();
            failed.dedup();
            // a virus scanner or another program holding a file open usually lets go within seconds
            let mut later: HashMap<u32, Vec<AssetId>> = HashMap::new();
            for id in &failed {
                let n = tries.entry(*id).or_insert(0);
                *n += 1;
                if *n < STORE_TRIES {
                    later.entry(*n).or_default().push(*id);
                } else {
                    tries.remove(id);
                }
            }
            let mut given_up = vec![];
            for (id, why) in &r.problems {
                match tries.get(id) {
                    Some(n) => logging::warn(&format!("arranging files: {why}; trying again in {:?}", store_retry_pause(*n))),
                    None => {
                        logging::warn(&format!("arranging files: {why}"));
                        given_up.push(why);
                    }
                }
            }
            for (n, ids) in later {
                let tx = self_tx.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(store_retry_pause(n));
                    let _ = tx.send(ScanJob::RetryStore(ids));
                });
            }
            if let Some(first) = given_up.first() {
                let said = Said::new("errors.store.notMoved", json!({"error": first}), format!("Some files couldn't be moved to match their folders: {first}"));
                ctx.send(LibEvent::Error(said.and_more(given_up.len())));
            }
            if r.more || db.store_dirty_any() {
                let _ = self_tx.send(ScanJob::SyncStore);
            }
        }
        Err(e) => logging::error(&format!("arranging files: {e}")),
    }
    *ctx.busy.lock() = None;
    failed
}

pub(super) fn scanner_loop(mut db: Db, rx: Receiver<ScanJob>, self_tx: Sender<ScanJob>, ctx: Arc<Ctx>, shutdown: Arc<AtomicBool>) {
    let (wtx, wrx) = unbounded::<WatchBatch>();
    let mut watcher = FsWatcher::start(wtx);
    // the store is always watched: files changed there outside Curio must reach the index
    if let Some(r) = db.roots().unwrap_or_default().into_iter().find(|r| r.kind == RootKind::Managed) {
        watcher.watch(r.id, PathBuf::from(&r.path));
    }
    // forward watch batches into our own queue
    {
        let tx = self_tx.clone();
        std::thread::Builder::new()
            .name("watch-forward".into())
            .spawn(move || {
                for b in wrx {
                    if tx.send(ScanJob::Watch(b)).is_err() {
                        break;
                    }
                }
            })
            .ok();
    }
    let mut last_maint = Instant::now();
    let mut last_online_check = Instant::now();
    let mut last_auto_import = Instant::now();
    let mut auto_import_gap = Duration::from_secs(crate::core::consts::AUTO_IMPORT_POLL_SECS);
    let mut ai_schedule = crate::core::import::auto_import::Schedule::load(&db);
    // `meta.backup_dirty` already says "changed"
    let mut dirty_saved = false;
    // not while the library is still being reconciled after opening
    let mut next_backup_check = Instant::now() + Duration::from_secs(120);
    let mut store_tries: HashMap<AssetId, u32> = HashMap::new();
    let mut unsettled_tries: HashMap<PathBuf, u32> = HashMap::new();
    let mut animated_pending = true;
    let mut startup_done = false;
    let mut kept: VecDeque<ScanJob> = VecDeque::new();
    // Fallback so a hidden/headless window never leaves startup reconciliation gated forever.
    let gate_deadline = Instant::now() + Duration::from_secs(4);
    let run_startup = |db: &mut Db, watcher: &mut FsWatcher, unsettled_tries: &mut HashMap<PathBuf, u32>, store_tries: &mut HashMap<AssetId, u32>| {
        if db.meta_get("animated_webp_recheck").as_deref() != Some("1") {
            if db.reset_webp_animated().is_ok() {
                let _ = db.meta_set("animated_webp_recheck", "1");
            }
        }
        // statistics left over from an import that had just begun, made right before anything else reads much
        if let Err(e) = db.refresh_statistics() {
            logging::warn(&format!("refreshing statistics: {e}"));
        }
        crate::core::library::thumbnailing::measure_covers(db, &ctx, &shutdown);
        reconcile_store(db, &ctx, &self_tx, None, unsettled_tries, &shutdown);
        if let Err(e) = db.drop_empty_loose_roots() {
            logging::error(&format!("removing unused locations: {e}"));
        }
        match db.mark_store_inconsistent(ctx.entries).and_then(|n| Ok(n + crate::core::store::sync::mark_members_inconsistent(db, ctx.entries)?)) {
            Ok(n) if n > 0 => logging::info(&format!("{n} item(s) in the library's files don't match their folders; arranging them")),
            Ok(_) => {}
            Err(e) => logging::error(&format!("checking the library's files: {e}")),
        }
        sync_store(db, &ctx, &self_tx, store_tries);
        // reconcile_store already reconciles the managed store; only linked locations need a startup scan (which attaches their watchers)
        for r in db.roots().unwrap_or_default().into_iter().filter(|r| r.enabled && r.kind == RootKind::Linked) {
            if shutdown.load(Ordering::Relaxed) {
                break;
            }
            scan_one(db, &ctx, watcher, &self_tx, r.id, unsettled_tries, &shutdown);
        }
        // files that came whole from other devices just before Curio ended
        for up in ctx.uploads.waiting(&ctx.paths) {
            ctx.asked.fetch_add(1, Ordering::Relaxed);
            let _ = self_tx.send(ScanJob::Run(Box::new(move |db, ctx| crate::core::import::uploads::add(db, ctx, &up))));
        }
        crate::core::library::thumbnailing::find_old(db, &ctx);
    };
    loop {
        if shutdown.load(Ordering::Relaxed) {
            break;
        }
        let mut wait = if !startup_done {
            gate_deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(200))
        } else if animated_pending {
            Duration::from_millis(50)
        } else {
            Duration::from_secs(4)
        };
        if startup_done {
            if let Some(ms) = ai_schedule.next_recheck_ms(crate::core::model::now_ms()) {
                let cap = if ai_schedule.manual_waiting().is_some() { ms.clamp(100, 200) } else { ms.max(100) };
                wait = wait.min(Duration::from_millis(cap));
            }
        }
        // while the app rests jobs keep their turn, except those that bring in what the person shared
        let resting = rest::resting();
        let next = if resting {
            rx.recv().map_err(|_| crossbeam_channel::RecvTimeoutError::Disconnected)
        } else if let Some(j) = kept.pop_front() {
            Ok(j)
        } else {
            rx.recv_timeout(wait)
        };
        let job = match next {
            Ok(ScanJob::Shutdown) => break,
            Ok(j) if !resting || (matches!(j, ScanJob::Run(_)) && rest::sends()) => Some(j),
            Ok(ScanJob::Wake) => continue,
            Ok(j) => {
                kept.push_back(j);
                continue;
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
            Err(_) => break,
        };
        if shutdown.load(Ordering::Relaxed) {
            break;
        }
        if !resting && !startup_done && (matches!(job, Some(ScanJob::Startup)) || ctx.startup_ready.load(Ordering::Acquire) || Instant::now() >= gate_deadline) {
            startup_done = true;
            if !ctx.startup_ready.swap(true, Ordering::AcqRel) {
                ctx.kick_file_ops();
                ctx.meta_wake.notify_all();
            }
            guard("startup", || run_startup(&mut db, &mut watcher, &mut unsettled_tries, &mut store_tries));
            if matches!(job, Some(ScanJob::Startup)) {
                continue;
            }
        }
        if startup_done && !resting {
            if ai_schedule.manual_waiting().is_some() && ctx.cancel.swap(false, Ordering::Relaxed) {
                ai_schedule.cancel_manual();
                *ctx.import.lock() = None;
            }
            let maint_every = Duration::from_secs(ctx.settings.read().maintenance_minutes.max(5) * 60);
            if last_maint.elapsed() > maint_every {
                last_maint = Instant::now();
                guard("maintenance", || { let _ = run_maintenance(&mut db, &ctx, false); });
            }
            if ctx.backup_dirty.load(Ordering::Relaxed) && !dirty_saved {
                dirty_saved = db.meta_set("backup_dirty", "1").is_ok();
            }
            if Instant::now() >= next_backup_check {
                next_backup_check = Instant::now() + Duration::from_secs(60);
                if backup_due(&db, &ctx) {
                    if guard("backup", || run_backup(&db, &ctx, "scheduled")).is_some_and(|r| r.is_ok()) {
                        dirty_saved = false;
                    } else {
                        // retried after an hour, not on every check
                        next_backup_check = Instant::now() + Duration::from_secs(3600);
                    }
                }
            }
            let poll_due = last_auto_import.elapsed() > auto_import_gap;
            let recheck_due = ai_schedule.next_recheck_ms(crate::core::model::now_ms()) == Some(0);
            if poll_due || recheck_due {
                let started = Instant::now();
                if guard("auto-import", || auto_import(&mut db, &ctx, &mut ai_schedule, poll_due)).is_none() {
                    db.rollback_open();
                    *ctx.import.lock() = None;
                }
                if poll_due {
                    last_auto_import = Instant::now();
                    // a big watched tree is walked less often: a pass may not take over 5 % of the time
                    auto_import_gap = Duration::from_secs(crate::core::consts::AUTO_IMPORT_POLL_SECS).max(started.elapsed() * 20);
                }
            }
            if animated_pending {
                match db.backfill_animated(ANIMATED_BATCH) {
                    Ok((checked, found)) => {
                        animated_pending = checked as i64 >= ANIMATED_BATCH;
                        if !found.is_empty() {
                            ctx.send(LibEvent::Changed(Changed::shown(&found, Aspect::File)));
                        }
                    }
                    Err(_) => animated_pending = false,
                }
            }
            // removable / network storage: notice roots that come back online or go away
            if last_online_check.elapsed() > Duration::from_secs(30) {
                last_online_check = Instant::now();
                for r in db.roots().unwrap_or_default().into_iter().filter(|r| r.enabled && r.kind != RootKind::Unknown) {
                    // an empty mount point stays offline (see `scan_root`)
                    let path = Path::new(&r.path);
                    let now_online = filesystem::root_online(path) && (r.online || r.explicit_only || !filesystem::says_nothing(path));
                    if now_online != r.online {
                        if now_online {
                            logging::info(&format!("storage for {} is back; reconciling", r.label));
                            let _ = self_tx.send(ScanJob::Root(r.id));
                        } else {
                            let _ = db.set_root_online(r.id, false);
                            watcher.unwatch(r.id);
                            ctx.send(LibEvent::Changed(Changed::parts(Parts::LOCATIONS)));
                        }
                    } else if now_online && watcher.has_stopped(r.id) {
                        logging::info(&format!("storage for {} was away for a moment; reconciling", r.label));
                        watcher.watch(r.id, PathBuf::from(&r.path));
                        let _ = self_tx.send(ScanJob::Root(r.id));
                    }
                }
            }
        }
        let Some(job) = job else { continue };
        ctx.cancel.store(false, Ordering::Relaxed);
        let asked = matches!(job, ScanJob::Run(_));
        ctx.scanner_works.store(true, Ordering::Relaxed);
        let finished = guard("a background job", || match job {
            ScanJob::All => {
                for r in db.roots().unwrap_or_default().into_iter().filter(|r| r.enabled && r.kind != RootKind::Unknown) {
                    scan_one(&mut db, &ctx, &mut watcher, &self_tx, r.id, &mut unsettled_tries, &shutdown);
                }
            }
            ScanJob::Startup | ScanJob::Wake => {}
            ScanJob::Tell(to) => {
                let _ = to.send(());
            }
            ScanJob::Root(id) => scan_one(&mut db, &ctx, &mut watcher, &self_tx, id, &mut unsettled_tries, &shutdown),
            ScanJob::Watch(b) => {
                let Some(root) = db.root(b.root_id) else { return };
                if root.kind == RootKind::Unknown {
                    return;
                }
                if root.kind == RootKind::Managed {
                    reconcile_store(&mut db, &ctx, &self_tx, (!b.rescan).then_some(b.paths.as_slice()), &mut unsettled_tries, &shutdown);
                } else if b.rescan {
                    scan_one(&mut db, &ctx, &mut watcher, &self_tx, root.id, &mut unsettled_tries, &shutdown);
                } else {
                    let opts = ctx.scan_options();
                    match scan::reconcile_paths(&mut db, &root, &b.paths, &opts) {
                        Ok((stats, events)) => {
                            if !events.is_empty() || stats.dirs_changed {
                                let mut ch = if events.is_empty() { Changed::default() } else { Changed::of_scan(&events) };
                                if stats.dirs_changed {
                                    ch = ch.with(Parts::LOCATIONS);
                                }
                                apply_auto_tags(&mut db, Some(&root), &mut ch);
                                ctx.send(LibEvent::Changed(ch));
                            }
                        }
                        Err(e) => logging::error(&e),
                    }
                }
            }
            ScanJob::Maintenance => {
                match run_maintenance(&mut db, &ctx, true) {
                    Ok(()) => ctx.send(LibEvent::Done(Said::new("results.maintenance.done", Value::Null, "Maintenance finished"))),
                    Err(e) => ctx.send(LibEvent::Error(Said::new("errors.maintenance.failed", json!({"error": e}), format!("Optimization failed: {e}")))),
                }
            }
            ScanJob::Backup => {
                if let Ok(dir) = run_backup(&db, &ctx, "manual") {
                    dirty_saved = false;
                    ctx.send(LibEvent::Done(Said::new("results.backup.saved", json!({"folder": dir.display().to_string()}), format!("Backup saved to {}", dir.display()))));
                }
            }
            ScanJob::SyncStore => {
                sync_store(&mut db, &ctx, &self_tx, &mut store_tries);
            }
            ScanJob::RetryStore(ids) => {
                if let Err(e) = db.mark_store_dirty(&ids) {
                    logging::error(&format!("arranging files: {e}"));
                }
                let failed = sync_store(&mut db, &ctx, &self_tx, &mut store_tries);
                for id in ids.iter().filter(|id| !failed.contains(id)) {
                    store_tries.remove(id);
                }
            }
            ScanJob::AutoImportWatch(id) => auto_import_watch(&mut db, &ctx, &mut ai_schedule, &id),
            ScanJob::Unwatch(id) => watcher.unwatch(id),
            ScanJob::FileOps => {
                let moved = crate::core::store::recovery::recover(&mut db, &ctx.paths);
                if !moved.is_empty() {
                    ctx.send(LibEvent::Changed(Changed::files(&moved)));
                }
                *ctx.busy.lock() = Some("Moving deleted copies to the Recycle Bin".into());
                match crate::core::store::journal::run_recycles(&db, 100, &shutdown) {
                    Ok((_, failed, more, emptied)) => {
                        if emptied {
                            ctx.send(LibEvent::Changed(Changed::parts(Parts::LOCATIONS)));
                        }
                        if failed > 0 {
                            let said = if phone::is_phone() {
                                Said::new("errors.store.notRemoved", json!({"count": failed}), format!("{failed} deleted file{} couldn't be removed. See Settings › Storage.", if failed == 1 { "" } else { "s" }))
                            } else {
                                Said::new("errors.store.notRecycled", json!({"count": failed}), format!("{failed} deleted cop{} couldn't go to the Recycle Bin. See Settings › Storage.", if failed == 1 { "y" } else { "ies" }))
                            };
                            ctx.send(LibEvent::Error(said));
                        }
                        // the rest after any waiting scans; once empty, prune any deleted folder directories waiting on them
                        if more {
                            let _ = self_tx.send(ScanJob::FileOps);
                        } else if db.store_dirty_any() {
                            let _ = self_tx.send(ScanJob::SyncStore);
                        }
                    }
                    Err(e) => logging::error(&e),
                }
                *ctx.busy.lock() = None;
            }
            ScanJob::Shutdown => {}
            ScanJob::Run(f) => {
                *ctx.busy.lock() = Some("Working".into());
                match f(&mut db, &ctx) {
                    Ok(mut ch) => {
                        apply_auto_tags(&mut db, None, &mut ch);
                        ctx.send(LibEvent::Changed(ch));
                    }
                    Err(e) => {
                        logging::error(&e);
                        ctx.send(LibEvent::Error(e.into()));
                    }
                }
                db.end_adding();
                *ctx.busy.lock() = None;
                if db.store_dirty_any() {
                    let _ = self_tx.send(ScanJob::SyncStore);
                }
                // new roots may have been added by the job
                for r in db.roots().unwrap_or_default().into_iter().filter(|r| r.enabled && r.watch && r.kind == RootKind::Linked && !r.explicit_only) {
                    if ctx.settings.read().watch_folders && !watcher.is_watching(r.id) {
                        watcher.watch(r.id, PathBuf::from(&r.path));
                    }
                }
            }
        });
        ctx.scanner_works.store(false, Ordering::Relaxed);
        if asked {
            ctx.asked.fetch_sub(1, Ordering::Relaxed);
        }
        if finished.is_none() {
            db.rollback_open();
            *ctx.busy.lock() = None;
            *ctx.import.lock() = None;
            ctx.send(LibEvent::Error(Said::new("errors.jobs.failed", Value::Null, "A background job failed unexpectedly. Details are in curio.log.")));
        }
    }
}

/// Copy new files from the auto-import folder into managed storage. A file is imported once
/// it has stopped changing (same size on two polls); imported paths are remembered so files
/// that are kept (delete-source off) are not imported again.
/// How many images each background tick checks for animation.
const ANIMATED_BATCH: i64 = 500;

/// How often an auto-import pass flushes new items to the window while still running.
const AUTO_IMPORT_REFRESH: Duration = Duration::from_millis(400);
/// Automatic passes show the progress bar once at least this many files are queued, or once the pass runs longer than `AUTO_IMPORT_PROGRESS_AFTER`.
const AUTO_IMPORT_PROGRESS_MIN: usize = 5;
const AUTO_IMPORT_PROGRESS_AFTER: Duration = Duration::from_millis(500);

fn sync_manual_import_state(ctx: &Ctx, schedule: &crate::core::import::auto_import::Schedule) {
    if let Some((id, label, started)) = schedule.manual_waiting() {
        *ctx.import.lock() = Some(crate::core::library::ImportState { done: 0, total: 0, name: label.to_string(), started, watch_id: Some(id.to_string()), phase: Some("checking") });
    } else {
        *ctx.import.lock() = None;
    }
}

fn finish_auto_import(db: &mut Db, ctx: &Ctx, mut r: crate::core::import::auto_import::RunResult, notify_empty: bool, announced: &HashSet<AssetId>) {
    match crate::core::grouping::companions::after_store_items(db, &ctx.paths, &r.ids, &ctx.scan_options().companions) {
        Ok(pairs) => {
            let grouped_announced = pairs.iter().any(|p| announced.contains(&p.1));
            r.ids.retain(|id| !pairs.iter().any(|p| p.1 == *id));
            let older: Vec<AssetId> = pairs.iter().map(|p| p.0).filter(|i| !r.ids.contains(i)).collect();
            if !older.is_empty() || grouped_announced {
                let mut ch = Changed::items(&older);
                if grouped_announced {
                    ch.requery = true;
                }
                ctx.send(LibEvent::Changed(ch));
            }
        }
        Err(e) => logging::warn(&format!("auto-import: grouping files: {e}")),
    }
    for m in &r.messages {
        logging::warn(&format!("auto-import: {m}"));
    }
    if !r.ids.is_empty() {
        logging::info(&format!("auto-import: {} file(s)", r.ids.len()));
        ctx.thumbs_wanted.store(true, Ordering::Relaxed);
        ctx.send(LibEvent::Done(Said::new("results.autoImport.added", json!({"count": r.ids.len()}), format!("Auto-import: added {} item{}", r.ids.len(), if r.ids.len() == 1 { "" } else { "s" }))));
        let smart_tagged = db.tx(|db| db.apply_smart_auto_tags(&r.ids)).unwrap_or_default();
        // intermediate batches were provisional (window refresh only); announce all final paired items once
        let mut ch = Changed::added(&r.ids, "autoImport");
        if !smart_tagged.is_empty() {
            ch = ch.and(Changed::items(&smart_tagged).with(Parts::TAGS | Parts::SMART));
        }
        ch.skip_smart_auto_tags = true;
        if !ch.is_empty() {
            ctx.send(LibEvent::Changed(ch));
        }
    } else if notify_empty && !r.cancelled {
        ctx.send(LibEvent::Done(Said::new("results.autoImport.none", Value::Null, "Auto-import: no new files")));
    }
}

fn auto_import(db: &mut Db, ctx: &Ctx, schedule: &mut crate::core::import::auto_import::Schedule, poll_due: bool) {
    let settings = ctx.settings.read().clone();
    let cfg = settings.auto_import.clone();
    if cfg.watches.is_empty() {
        return;
    }
    let approved = crate::core::import::auto_import::load_approvals();
    let manual_was_waiting = schedule.manual_waiting().is_some();
    let pass_start = Instant::now();
    let mut batch: Vec<AssetId> = Vec::new();
    let mut last_flush = Instant::now();
    let mut announced: HashSet<AssetId> = HashSet::new();
    let mut showed_progress = false;
    let mut on_step = |s: crate::core::import::auto_import::WatchStep| {
        if s.manual || s.total >= AUTO_IMPORT_PROGRESS_MIN || pass_start.elapsed() >= AUTO_IMPORT_PROGRESS_AFTER {
            showed_progress = true;
            *ctx.import.lock() = Some(crate::core::library::ImportState { done: s.done, total: s.total, name: s.watch_name.to_string(), started: s.started, watch_id: Some(s.watch_id.to_string()), phase: None });
        }
        if !s.new.is_empty() {
            batch.extend_from_slice(s.new);
            if last_flush.elapsed() >= AUTO_IMPORT_REFRESH {
                announced.extend(batch.iter().copied());
                ctx.send(LibEvent::Changed(Changed { provisional: true, ..Changed::added(&batch, "autoImport") }));
                ctx.thumbs_wanted.store(true, Ordering::Relaxed);
                batch.clear();
                last_flush = Instant::now();
            }
        }
    };
    let res = schedule.run_due(db, &ctx.paths, &cfg, &approved, settings.name_suffix, crate::core::model::now_ms(), &ctx.scan_options().companions, poll_due, &ctx.cancel, &mut on_step);
    if showed_progress || manual_was_waiting {
        sync_manual_import_state(ctx, schedule);
    }
    match res {
        Ok((r, notify_empty)) => {
            if r.cancelled {
                ctx.cancel.store(false, Ordering::Relaxed);
            }
            finish_auto_import(db, ctx, r, notify_empty, &announced);
        }
        Err(e) => logging::error(&format!("auto-import: {e}")),
    }
}

fn auto_import_watch(db: &mut Db, ctx: &Ctx, schedule: &mut crate::core::import::auto_import::Schedule, id: &str) {
    let settings = ctx.settings.read().clone();
    let Some(w) = settings.auto_import.watches.iter().find(|w| w.id == id) else { return };
    let approved = crate::core::import::auto_import::load_approvals();
    let started = crate::core::model::now_ms();
    let label = crate::core::import::auto_import::watch_label(w);
    *ctx.import.lock() = Some(crate::core::library::ImportState { done: 0, total: 0, name: label, started, watch_id: Some(w.id.clone()), phase: Some("checking") });
    let mut batch: Vec<AssetId> = Vec::new();
    let mut last_flush = Instant::now();
    let mut announced: HashSet<AssetId> = HashSet::new();
    let mut on_step = |s: crate::core::import::auto_import::WatchStep| {
        *ctx.import.lock() = Some(crate::core::library::ImportState { done: s.done, total: s.total, name: s.watch_name.to_string(), started: s.started, watch_id: Some(s.watch_id.to_string()), phase: None });
        if !s.new.is_empty() {
            batch.extend_from_slice(s.new);
            if last_flush.elapsed() >= AUTO_IMPORT_REFRESH {
                announced.extend(batch.iter().copied());
                ctx.send(LibEvent::Changed(Changed { provisional: true, ..Changed::added(&batch, "autoImport") }));
                ctx.thumbs_wanted.store(true, Ordering::Relaxed);
                batch.clear();
                last_flush = Instant::now();
            }
        }
    };
    let res = schedule.run_now(db, &ctx.paths, w, &approved, settings.name_suffix, started, &ctx.scan_options().companions, started, &ctx.cancel, &mut on_step);
    sync_manual_import_state(ctx, schedule);
    match res {
        Ok((r, notify_empty)) => {
            if r.cancelled {
                ctx.cancel.store(false, Ordering::Relaxed);
            }
            finish_auto_import(db, ctx, r, notify_empty, &announced);
        }
        Err(e) => logging::error(&format!("auto-import: {e}")),
    }
}

/// How often a scan under way says how far it got.
const SCAN_NOTE_EVERY: Duration = Duration::from_secs(1);

fn scan_one(db: &mut Db, ctx: &Ctx, watcher: &mut FsWatcher, self_tx: &Sender<ScanJob>, root_id: i64, unsettled_tries: &mut HashMap<PathBuf, u32>, shutdown: &Arc<AtomicBool>) {
    let Some(root) = db.root(root_id) else { return };
    if root.kind == RootKind::Unknown {
        return;
    }
    if root.kind == RootKind::Managed {
        reconcile_store(db, ctx, self_tx, None, unsettled_tries, shutdown);
        return;
    }
    // moves its drive's going away cut short, before what they left there is taken for new files
    let moved = crate::core::store::transfer::recover(db);
    if !moved.is_empty() {
        ctx.send(LibEvent::Changed(Changed::files(&moved)));
        let _ = self_tx.send(ScanJob::FileOps);
    }
    let label = root.label.clone();
    *ctx.busy.lock() = Some(format!("Scanning {label}"));
    ctx.scan_started(root_id);
    let opts = ctx.scan_options();
    let started = Instant::now();
    let told = std::cell::Cell::new(Instant::now());
    let progress = |n: usize, what: &str| {
        *ctx.busy.lock() = Some(format!("Scanning {label}: {n} files ({what})"));
        if told.get().elapsed() >= SCAN_NOTE_EVERY {
            told.set(Instant::now());
            ctx.send(LibEvent::Scan(ScanNote { location: root_id, files: n, done: None }));
        }
    };
    // a first scan's items show as they are found
    let found = |ids: &[AssetId]| ctx.send(LibEvent::Changed(Changed { provisional: true, ..Changed::added(ids, "scan") }));
    let cut = std::cell::Cell::new(false);
    let stop = || ctx.cancel.load(Ordering::Relaxed) || ctx.is_root_cancelled(root_id) || cut.get() || (rest::resting() && !cut.replace(true));
    match scan::scan_root_with(db, &root, &opts, &progress, &found, &stop) {
        Ok((stats, events)) => {
            if ctx.is_root_cancelled(root_id) || !db.root_exists(root_id) {
                watcher.unwatch(root_id);
                ctx.clear_root_cancel(root_id);
                ctx.scan_ended(root_id, Default::default());
                *ctx.busy.lock() = None;
                return;
            }
            if cut.get() {
                let _ = self_tx.send(ScanJob::Root(root_id));
            }
            if stats.offline {
                watcher.unwatch(root.id);
                // one a phone keeps the app out of says so by itself, once for all
                if phone::access(Path::new(&root.path)).is_none() {
                    ctx.send(LibEvent::Progress(Said::new("results.locations.offline", json!({"location": label}), format!("{label} is offline; its items are marked unavailable"))));
                }
            } else {
                if root.watch && root.kind == RootKind::Linked && !root.explicit_only && ctx.settings.read().watch_folders {
                    watcher.watch(root.id, PathBuf::from(&root.path));
                }
                // files that were to be deleted while the drive was away
                if db.recycle_roots().is_ok_and(|r| r.contains(&root_id)) {
                    let _ = self_tx.send(ScanJob::FileOps);
                }
                let msg = format!(
                    "{label}: {} files checked in {:.1}s - {} new, {} changed, {} moved, {} missing",
                    stats.seen,
                    started.elapsed().as_secs_f32(),
                    stats.added,
                    stats.updated,
                    stats.moved,
                    stats.missing
                );
                logging::info(&msg);
                if !cut.get() && stats.added + stats.updated + stats.moved + stats.missing > 0 {
                    let seconds = (started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
                    let args = json!({"location": label, "count": stats.seen, "seconds": seconds, "added": stats.added, "changed": stats.updated, "moved": stats.moved, "missing": stats.missing});
                    let text = format!("{label}: checked {} files in {seconds} s. New: {}, changed: {}, moved: {}, missing: {}.", stats.seen, stats.added, stats.updated, stats.moved, stats.missing);
                    ctx.send(LibEvent::Done(Said::new("results.scan.summary", args, text)));
                }
            }
            let mut ch = Changed::of_scan(&events).with(Parts::LOCATIONS);
            apply_auto_tags(db, Some(&root), &mut ch);
            ctx.send(LibEvent::Changed(ch));
            ctx.scan_ended(root_id, stats);
        }
        Err(e) => {
            logging::error(&e);
            ctx.send(LibEvent::Error(e.into()));
            ctx.scan_ended(root_id, Default::default());
        }
    }
    *ctx.busy.lock() = None;
}
