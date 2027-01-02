//! The writer thread: edits and workers' results batched into short transactions, one writer at a time.

use std::sync::Arc;
use std::time::Duration;
use crossbeam_channel::Receiver;
use crate::core::db::{row_ids, Db, DbResult};
use crate::core::system::logging;
use crate::core::model::*;
use crate::core::library::changes::Aspect;
use crate::core::library::changes::Changed;
use crate::core::library::changes::Parts;
use crate::core::library::metadata::apply_extracted;
use crate::core::library::LibEvent;
use crate::core::library::WriteFn;
use crate::core::library::Ctx;
use crate::core::library::WriterJob;

/// One corrupt file or bad job must not stop a worker for the rest of the session. The panic hook has already logged the details.
pub(super) fn guard<T>(what: &str, f: impl FnOnce() -> T) -> Option<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => Some(v),
        Err(_) => {
            logging::error(&format!("{what} failed unexpectedly; the worker carries on"));
            None
        }
    }
}

fn flush_guarded(db: &mut Db, results: &mut Vec<WriterJob>, ctx: &Ctx, ready: &mut Vec<AssetId>) {
    if guard("saving worker results", || flush_results(db, results, ctx, ready)).is_none() {
        db.rollback_open();
        results.clear();
    }
}

pub(super) fn writer_loop(mut db: Db, rx: Receiver<WriterJob>, ctx: Arc<Ctx>) {
    let mut pending_ready: Vec<AssetId> = Vec::new();
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        while batch.len() < 256 {
            match rx.try_recv() {
                Ok(j) => batch.push(j),
                Err(_) => break,
            }
        }
        // worker results go into one transaction; user edits run individually in order
        let mut results: Vec<WriterJob> = Vec::new();
        for job in batch {
            match job {
                WriterJob::Run(f) => {
                    flush_guarded(&mut db, &mut results, &ctx, &mut pending_ready);
                    if let Err(e) = run_edit(&mut db, &ctx, f) {
                        ctx.send(LibEvent::Error(e.into()));
                    }
                }
                WriterJob::RunThen(f, done) => {
                    flush_guarded(&mut db, &mut results, &ctx, &mut pending_ready);
                    let made = run_edit(&mut db, &ctx, f);
                    let failed = made.as_ref().err().cloned();
                    if let (false, Some(e)) = (done(made), failed) {
                        ctx.send(LibEvent::Error(e.into()));
                    }
                }
                WriterJob::Shutdown(done) => {
                    flush_guarded(&mut db, &mut results, &ctx, &mut pending_ready);
                    if let Err(e) = row_ids::note_last_ids(&db.conn) {
                        logging::warn(&format!("the ids given out couldn't be noted: {e}"));
                    }
                    drop(db);
                    drop(ctx);
                    let _ = done.send(());
                    return;
                }
                other => results.push(other),
            }
        }
        flush_guarded(&mut db, &mut results, &ctx, &mut pending_ready);
    }
}

/// Wait for a reply from `Library::write_reply`; on timeout the edit stays queued.
pub fn reply_within<T>(rx: &Receiver<DbResult<T>>, timeout: Duration) -> DbResult<T> {
    match rx.recv_timeout(timeout) {
        Ok(r) => r,
        Err(crossbeam_channel::RecvTimeoutError::Timeout) => Err("The library is busy; the change is still queued".into()),
        Err(_) => Err("The library closed before the change was made".into()),
    }
}

/// One transaction per edit: a bulk change lands whole or not at all.
fn run_edit(db: &mut Db, ctx: &Ctx, f: WriteFn) -> DbResult<()> {
    match guard("an edit", || {
        db.in_tx(|db| {
            let mut ch = f(db, ctx)?;
            if !ch.skip_smart_auto_tags {
                let mut targets = Vec::with_capacity(ch.ids.len() + ch.added.len());
                targets.extend_from_slice(&ch.ids);
                targets.extend_from_slice(&ch.added);
                if !targets.is_empty() {
                    let tagged = db.apply_smart_auto_tags(&targets)?;
                    if !tagged.is_empty() {
                        ch.ids.extend(tagged);
                        ch.ids.sort();
                        ch.ids.dedup();
                        ch.parts = ch.parts | Parts::TAGS | Parts::SMART;
                        ch.requery = true;
                    }
                }
            }
            Ok(ch)
        })
    }) {
        Some(Ok(ch)) => {
            // the scanner reads the queue on a connection of its own, so only once the edit is committed
            if ch.purged {
                ctx.kick_file_ops();
            }
            for uid in &ch.covers_gone {
                crate::core::thumbs::remove_all(&ctx.paths.thumbs, uid);
                crate::core::thumbs::remove_all(&ctx.paths.artwork, uid);
            }
            if !ch.is_empty() {
                ctx.send(LibEvent::Changed(ch));
            }
            if db.store_dirty_any() {
                ctx.kick_store();
            }
            Ok(())
        }
        Some(Err(e)) => {
            logging::error(&e);
            Err(e)
        }
        None => {
            db.rollback_open();
            Err("An edit failed unexpectedly. Details are in curio.log.".to_string())
        }
    }
}

fn flush_results(db: &mut Db, results: &mut Vec<WriterJob>, ctx: &Ctx, ready: &mut Vec<AssetId>) {
    if results.is_empty() {
        return;
    }
    let jobs = std::mem::take(results);
    let cat = db.field_catalog();
    let mut meta_changed = Vec::new();
    let mut fields_changed = Vec::new();
    let mut searchable = Vec::new();
    let mut auto_check = Vec::new();
    let mut stale_thumbs = Vec::new();
    let mut reshaped = false;
    let mut tagged = false;
    let r = db.tx(|db| {
        for j in jobs {
            match j {
                WriterJob::ThumbWaiting { id, ver } => {
                    db.set_thumb_waiting_at(id, ver)?;
                }
                WriterJob::ThumbPage { id, ver } => {
                    db.set_thumb_page(id, ver)?;
                }
                WriterJob::ThumbDone { id, ver, uid, ok, dims, aspect, palette, look, duration, title, opening, cover } => {
                    let has_attrs = dims.is_some() || duration.is_some() || !palette.is_empty();
                    if !db.set_thumb_done_at(id, ver, ok, dims, if palette.is_empty() { None } else { Some(&palette) }, look.as_ref())? {
                        if ok {
                            stale_thumbs.push(crate::core::thumbs::thumb_path(&ctx.paths.thumbs, &uid, ver));
                        }
                        continue;
                    }
                    db.settle_thumb(id, opening)?;
                    if let Some(d) = duration {
                        db.set_duration(id, d)?;
                    }
                    db.set_cover_aspect(id, cover)?;
                    reshaped |= cover.is_some() || dims.is_some() || aspect.is_some_and(|a| a.is_finite() && a > 0.0);
                    if let Some((w, h)) = dims {
                        // images/videos: real dimensions come from the probe or decoded picture, which also shows when an image's are stored on their side
                        db.conn.execute("UPDATE assets SET width = ?1, height = ?2, aspect = ?3 WHERE id = ?4 AND (width IS NULL OR kind <> 'image' OR (width = ?2 AND height = ?1))",
                            rusqlite::params![w, h, w as f64 / (h.max(1) as f64), id]).map_err(|e| e.to_string())?;
                    } else if let Some(asp) = aspect.filter(|a| a.is_finite() && *a > 0.0) {
                        // non-visual items (books, comics, PDFs, links) take their cover's shape for the grid without storing thumbnail dimensions
                        db.conn.execute("UPDATE assets SET aspect = ?, width = CASE WHEN kind IN ('image', 'video') THEN width ELSE NULL END, height = CASE WHEN kind IN ('image', 'video') THEN height ELSE NULL END WHERE id = ?",
                            rusqlite::params![asp, id]).map_err(|e| e.to_string())?;
                    }
                    // rename an untitled managed bookmark to the page title so disk and app stay in sync
                    let titled = if let Some(t) = title.map(|t| crate::core::import::fit_title(&t)).filter(|t| !t.is_empty()) {
                        let row: Option<(String, String)> = db.conn.query_row("SELECT name, source_url FROM assets WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).ok();
                        if row.is_some_and(|(name, url)| crate::core::import::is_default_link_name(&name, &url)) && db.rename_item(id, &t).is_ok() {
                            meta_changed.push(id);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if has_attrs || titled {
                        auto_check.push(id);
                    }
                    ready.push(id);
                }
                WriterJob::Meta { id, plan, whole, done, ran, failed, duration, dims, later } => {
                    let applied = apply_extracted(db, &cat, id, &plan)?;
                    if applied.searchable {
                        searchable.push(id);
                    }
                    tagged |= applied.tagged;
                    let mut changed = applied.changed;
                    if let Some(d) = duration {
                        changed |= db.set_duration(id, d)?;
                    }
                    if let Some((w, h)) = dims {
                        changed |= db.set_dims(id, w, h)?;
                    }
                    db.meta_read(id, &done, &ran, &failed, whole)?;
                    db.queue_item(id, &later)?;
                    if changed {
                        fields_changed.push(id);
                        auto_check.push(id);
                    } else {
                        meta_changed.push(id);
                    }
                }
                WriterJob::Run(_) | WriterJob::RunThen(..) | WriterJob::Shutdown(_) => {}
            }
        }
        db.refresh_fts(&searchable)?;
        db.apply_smart_auto_tags(&auto_check)
    });
    let auto_tagged = match r {
        Ok(ids) => ids,
        Err(e) => {
            // nothing was kept: the thumbnails in use are the ones from before
            logging::error(&format!("writer batch failed: {e}"));
            ready.clear();
            return;
        }
    };
    for p in stale_thumbs {
        let _ = std::fs::remove_file(p);
    }
    for id in ready.drain(..) {
        ctx.send(LibEvent::ThumbReady(id));
    }
    // the covers made were told of as ready just now
    if reshaped {
        ctx.send(LibEvent::Changed(Changed::reshaped(&[])));
    }
    if !fields_changed.is_empty() {
        let ch = Changed::files(&fields_changed);
        ctx.send(LibEvent::Changed(if tagged { ch.with(Parts::TAGS) } else { ch }));
    }
    if !meta_changed.is_empty() {
        ctx.send(LibEvent::Changed(Changed::shown(&meta_changed, Aspect::File)));
    }
    if !auto_tagged.is_empty() {
        ctx.send(LibEvent::Changed(Changed::items(&auto_tagged).with(Parts::TAGS | Parts::SMART)));
    }
    if db.store_dirty_any() {
        ctx.kick_store();
    }
}
