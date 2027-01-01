//! The thumbnail threads: their queue, visible items first, and what each makes.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use crossbeam_channel::Sender;
use parking_lot::{Condvar, Mutex};
use crate::core::db::{Db, DbResult};
use crate::core::duplicates::fingerprints::Frame;
use crate::core::media::{self, Moment};
use crate::core::system::{filesystem, logging, process, rest};
use crate::core::model::*;
use crate::core::thumbs;
use crate::core::library::writer::guard;
use crate::core::library::WriterJob;
use crate::core::library::changes::Changed;
use crate::core::library::Ctx;
use crate::core::library::ScanJob;
use crate::core::library::file_in_motion;

/// The file types without thumbnails that the log has named.
static UNDRAWN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

pub(super) struct ThumbQueue {
    pub(super) inner: Mutex<TQ>,
    pub(super) cv: Condvar,
}

/// The library's job thread and thumbnail queue, for work that finishes on another thread.
#[derive(Clone)]
pub struct Poster {
    pub(super) scanner: Sender<ScanJob>,
    /// `Ctx::asked`
    pub(super) asked: Arc<AtomicUsize>,
    pub(super) thumbq: Arc<ThumbQueue>,
}

impl Poster {
    pub fn job(&self, f: impl FnOnce(&mut Db, &Ctx) -> DbResult<Changed> + Send + 'static) {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let _ = self.scanner.send(ScanJob::Run(Box::new(f)));
    }

    pub fn kick_thumbs(&self) {
        self.thumbq.inner.lock().exhausted_at = None;
        self.thumbq.cv.notify_all();
    }
}

#[derive(Default)]
pub(super) struct TQ {
    pub(super) urgent: VecDeque<AssetId>,
    pub(super) background: VecDeque<AssetId>,
    pub(super) queued: HashSet<AssetId>,
    pub(super) in_flight: HashSet<AssetId>,
    feeding: bool,
    pub(super) exhausted_at: Option<Instant>,
}

pub(super) fn thumb_loop(db: Db, q: Arc<ThumbQueue>, writer: Sender<WriterJob>, ctx: Arc<Ctx>, shutdown: Arc<AtomicBool>) {
    loop {
        if shutdown.load(Ordering::Relaxed) {
            return;
        }
        let next = {
            let mut g = q.inner.lock();
            loop {
                if shutdown.load(Ordering::Relaxed) {
                    return;
                }
                if rest::resting() {
                    drop(g);
                    rest::wait(|| shutdown.load(Ordering::Relaxed));
                    g = q.inner.lock();
                    continue;
                }
                if let Some(id) = g.urgent.pop_front().or_else(|| g.background.pop_front()) {
                    g.queued.remove(&id);
                    if !g.in_flight.insert(id) {
                        continue;
                    }
                    break Some(id);
                }
                let recently_empty = g.exhausted_at.map(|t| t.elapsed() < Duration::from_secs(5)).unwrap_or(false) && !ctx.thumbs_wanted.swap(false, Ordering::Relaxed);
                if !g.feeding && !recently_empty {
                    g.feeding = true;
                    let exclude: HashSet<AssetId> = g.in_flight.union(&g.queued).copied().collect();
                    drop(g);
                    let room = !no_room(&ctx);
                    let mut ids = if room { db.pending_thumbs(256, &exclude, &ctx.scanning()).unwrap_or_default() } else { vec![] };
                    if ids.is_empty() && room {
                        let left = ctx.unsettled_left.lock().union(&exclude).copied().collect();
                        ids = db.unsettled(64, &left, &ctx.scanning(), media::engine() != media::Engine::Off).unwrap_or_default();
                    }
                    g = q.inner.lock();
                    g.feeding = false;
                    if ids.is_empty() {
                        g.exhausted_at = Some(Instant::now());
                    }
                    for id in ids {
                        if g.queued.insert(id) {
                            g.background.push_back(id);
                        }
                    }
                    q.cv.notify_all();
                    continue;
                }
                let old = ctx.old_thumbs.lock().pop();
                if let Some((uid, ver)) = old {
                    drop(g);
                    if !no_room(&ctx) {
                        guard("a thumbnail", || renew(&db, &ctx, &uid, ver));
                    }
                    g = q.inner.lock();
                    continue;
                }
                q.cv.wait_for(&mut g, Duration::from_secs(2));
            }
        };
        let Some(id) = next else { continue };
        // one the grid asked for first waits, as the rest of its location does, for the location's scan to end
        let under_scan = || {
            let roots = ctx.scanning();
            !roots.is_empty() && db.conn.query_row("SELECT root_id FROM assets WHERE id = ?", [id], |r| r.get::<_, i64>(0)).is_ok_and(|r| roots.contains(&r))
        };
        if under_scan() || no_room(&ctx) {
            q.inner.lock().in_flight.remove(&id);
            continue;
        }
        let (job, requeue) = run_thumb(&db, &ctx, id, &shutdown);
        {
            let mut g = q.inner.lock();
            g.in_flight.remove(&id);
            if requeue {
                g.exhausted_at = None;
            }
        }
        if requeue {
            ctx.thumbs_wanted.store(true, Ordering::Relaxed);
            q.cv.notify_all();
        }
        if let Some(j) = job {
            let _ = writer.send(j);
            ctx.thumbs_done.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Whether the drive is too full for thumbnails: they wait until it isn't, as one that failed would leave its file without a thumbnail for good.
fn no_room(ctx: &Ctx) -> bool {
    filesystem::free_space(&ctx.paths.thumbs).is_some_and(|free| free < 8 << 20)
}

struct ThumbRow {
    root: String,
    rel: String,
    ext: String,
    kind: String,
    uid: String,
    ver: i64,
    state: i64,
    status: i64,
    source_url: String,
}

fn run_thumb(db: &Db, ctx: &Ctx, id: AssetId, shutdown: &AtomicBool) -> (Option<WriterJob>, bool) {
    let row: Option<ThumbRow> = db
        .conn
        .query_row(
            &format!("SELECT r.path, a.rel_path, a.ext, a.kind, uid_text(a.uid), a.thumb_ver, a.thumb_state, a.status, {} FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id = ?", crate::core::db::assets::SOURCE_URL),
            [id],
            |r| Ok(ThumbRow { root: r.get(0)?, rel: r.get(1)?, ext: r.get(2)?, kind: r.get(3)?, uid: r.get(4)?, ver: r.get(5)?, state: r.get(6)?, status: r.get(7)?, source_url: r.get(8)? }),
        )
        .ok();
    let Some(row) = row else { return (None, false) };
    let (ver, uid) = (row.ver, row.uid.clone());
    guard("a thumbnail", || make_thumb(db, ctx, id, row, shutdown)).unwrap_or((Some(WriterJob::ThumbDone { id, ver, uid, ok: false, dims: None, aspect: None, palette: vec![], look: None, duration: None, title: None, opening: false, cover: None }), false))
}

#[allow(clippy::too_many_arguments)]
fn should_retry_thumb(db: &Db, id: AssetId, src_id: AssetId, src_uid: &str, ver: i64, root: &str, rel: &str, src: &Path, shutdown: &AtomicBool) -> Option<bool> {
    let check = || -> Option<bool> {
        let Some((cur_ver, cur_state)) = db.conn.query_row("SELECT thumb_ver, thumb_state FROM assets WHERE id = ?", [id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).ok() else {
            return Some(false);
        };
        if cur_ver != ver {
            return Some(cur_state != 1);
        }
        let cur_src: Option<(String, String)> = db.conn.query_row("SELECT r.path, a.rel_path FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id = ?", [src_id], |r| Ok((r.get(0)?, r.get(1)?))).ok();
        match cur_src {
            Some((cur_root, cur_rel)) if cur_root != root || cur_rel != rel => Some(true),
            None if src_id != id => Some(true),
            _ => None,
        }
    };
    if let Some(requeue) = check() {
        return Some(requeue);
    }
    let missing = !src.exists();
    let mut moving = file_in_motion(db, src_id, src_uid);
    if !missing && !moving {
        return None;
    }
    let mut settled_grace = false;
    for _ in 0..40 {
        if shutdown.load(Ordering::Relaxed) {
            return Some(false);
        }
        std::thread::sleep(Duration::from_millis(50));
        if let Some(requeue) = check() {
            return Some(requeue);
        }
        if missing && src.exists() {
            return Some(true);
        }
        let still = file_in_motion(db, src_id, src_uid);
        if !still {
            // store::sync clears store_dirty right before renaming on disk, so give it one extra tick when it just cleared
            if moving && !settled_grace {
                moving = false;
                settled_grace = true;
                continue;
            }
            break;
        }
        moving = true;
    }
    None
}

struct Cover {
    id: AssetId,
    uid: String,
    root: String,
    rel: String,
    ext: String,
    kind: String,
}

/// The cover grouped into an item, which draws it while its file is there.
fn drawn_by_cover(db: &Db, item: AssetId) -> Option<Cover> {
    let sql = "SELECT m.id, uid_text(m.uid), r.path, m.rel_path, m.ext, m.kind FROM assets m JOIN roots r ON r.id = m.root_id WHERE m.part_of = ? AND m.part_cover = 1 AND m.status = 0 ORDER BY m.id LIMIT 1";
    db.conn.query_row(sql, [item], |r| Ok(Cover { id: r.get(0)?, uid: r.get(1)?, root: r.get(2)?, rel: r.get(3)?, ext: r.get(4)?, kind: r.get(5)? })).ok()
}

/// A video whose size nobody has read since its file was changed: drawing its thumbnail does that, unless one was chosen.
fn unmeasured(db: &Db, id: AssetId) -> bool {
    db.conn.query_row("SELECT kind = 'video' AND width IS NULL AND status = 0 FROM assets WHERE id = ?", [id], |r| r.get(0)).unwrap_or(false)
}

fn make_thumb(db: &Db, ctx: &Ctx, id: AssetId, row: ThumbRow, shutdown: &AtomicBool) -> (Option<WriterJob>, bool) {
    let ThumbRow { root, rel, ext, kind, uid, ver, state, status, source_url } = row;
    if let Some(now) = thumbs::thumb_here(&ctx.paths.thumbs, &uid, ver).filter(|_| state == 1) {
        look_at(db, ctx, id, ThumbRow { root, rel, ext, kind, uid, ver, state, status, source_url }, &now);
        return (None, false);
    }
    let dest = thumbs::thumb_path(&ctx.paths.thumbs, &uid, ver);
    // a picture chosen for the item stands in for its file, even one that is missing
    if let Some(chosen) = db.artwork_of(&ctx.paths.artwork, &uid) {
        match thumbs::from_artwork(&chosen, &dest) {
            // a picture or video keeps its own shape beside its cover's
            Ok(r) => {
                let probe = unmeasured(db, id).then(|| crate::core::media::reader::probe(&filesystem::db_to_abs(&root, &rel)).ok()).flatten().unwrap_or_default();
                return (Some(WriterJob::ThumbDone { id, ver, uid, ok: true, dims: probe.width.zip(probe.height), aspect: r.aspect.filter(|_| !matches!(kind.as_str(), "image" | "video")), palette: r.palette, look: r.look, duration: probe.duration, title: None, opening: false, cover: r.aspect }), false);
            }
            Err(e) => logging::warn(&format!("the thumbnail chosen for {rel}: {e}")),
        }
    }
    if status != 0 {
        return (None, false);
    }
    let cover = drawn_by_cover(db, id);
    // a plugin's page draws the item's own file, so it is asked only for an item no cover draws
    let paged = cover.is_none() && ctx.contrib.read().page_thumb(&ext).is_some();
    let (src_id, src_uid, root, rel, ext, kind) = cover.map_or((id, uid.clone(), root, rel, ext, kind), |c| (c.id, c.uid, c.root, c.rel, c.ext, c.kind));
    let src = crate::core::system::filesystem::db_to_abs(&root, &rel);
    let handlers = ctx.contrib.read().thumb_handlers.clone();
    // with the library's drive away its folders would be made again where the drive belongs
    if !ctx.paths.root.exists() {
        return (None, false);
    }
    let _ = std::fs::create_dir_all(&ctx.paths.tmp);
    let kind = AssetKind::parse(&kind);
    if paged {
        return (Some(WriterJob::ThumbPage { id, ver }), false);
    }
    let link = if matches!(ext.as_str(), "url" | "webloc" | "website") && !source_url.is_empty() { Some(source_url.as_str()) } else { None };
    match thumbs::generate_with(&src, &ext, kind, &dest, &handlers, &ctx.paths.tmp, link) {
        Ok(r) => {
            // drop the result if a custom thumbnail or invalidation moved thumb_ver on while we worked
            let current: Option<(i64, i64)> = db.conn.query_row("SELECT thumb_ver, thumb_state FROM assets WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).ok();
            match current {
                Some((cur_ver, _)) if cur_ver == ver => {
                    thumbs::remove_older(&ctx.paths.thumbs, &uid, ver);
                    (Some(WriterJob::ThumbDone { id, ver, uid, ok: r.has_thumb, dims: r.dims, aspect: r.aspect.filter(|_| !r.cover), palette: r.palette, look: r.look, duration: r.duration, title: r.title, opening: r.opening && src_id == id, cover: r.aspect.filter(|_| r.cover) }), false)
                }
                Some((_, cur_state)) => {
                    let _ = std::fs::remove_file(&dest);
                    (None, cur_state != 1)
                }
                None => {
                    let _ = std::fs::remove_file(&dest);
                    (None, false)
                }
            }
        }
        Err(e) if e == crate::core::media::NEEDS_FFMPEG => (Some(WriterJob::ThumbWaiting { id, ver }), false),
        Err(e) => {
            if let Some(requeue) = should_retry_thumb(db, id, src_id, &src_uid, ver, &root, &rel, &src, shutdown) {
                return (None, requeue);
            }
            if no_room(ctx) {
                return (None, false);
            }
            // a library may hold thousands of a type without thumbnails, so the log names each once
            if e != thumbs::decode::NO_GENERATOR || UNDRAWN.lock().insert(ext) {
                logging::warn(&format!("thumbnail {}: {e}", src.display()));
            }
            (Some(WriterJob::ThumbDone { id, ver, uid, ok: false, dims: None, aspect: None, palette: vec![], look: None, duration: None, title: None, opening: false, cover: None }), false)
        }
    }
}

/// Lists the thumbnails that earlier versions wrote, as JPEG and PNG, for `renew`. One that may be a choice is looked at first (`look_at`).
pub(super) fn find_old(db: &Db, ctx: &Ctx) {
    let mut old = thumbs::old_ones(&ctx.paths.thumbs);
    if old.is_empty() {
        return;
    }
    let Ok(stay) = db.unsettled_thumbs(&ctx.paths.thumbs) else { return };
    old.retain(|(uid, ver)| thumbs::thumb_here(&ctx.paths.thumbs, uid, *ver).is_some_and(|p| !stay.contains(&p)));
    *ctx.old_thumbs.lock() = old;
}

/// Measures the covers shown by images and videos once, as chosen pictures and covers in files from before have no shape noted.
pub(super) fn measure_covers(db: &Db, ctx: &Ctx, shutdown: &AtomicBool) {
    const DONE: &str = "covers_measured";
    if db.meta_get(DONE).is_some() {
        return;
    }
    let Ok(rows) = db.maybe_covered() else { return };
    for some in rows.chunks(200) {
        if shutdown.load(Ordering::Relaxed) {
            return;
        }
        let measured: Vec<_> = some
            .iter()
            .filter_map(|(id, uid, ver, chosen)| {
                let kept = db.artwork_of(&ctx.paths.artwork, uid);
                let aspect = thumbs::aspect_of_file(&kept.clone().or_else(|| thumbs::thumb_here(&ctx.paths.thumbs, uid, *ver))?)?;
                Some((*id, *ver, aspect, *chosen || kept.is_some()))
            })
            .collect();
        ctx.write(move |db, _| {
            let mut reshaped = vec![];
            for (id, ver, aspect, chosen) in measured {
                let now: Option<(i64, bool)> = db.conn.query_row("SELECT thumb_ver, cover_aspect IS NULL FROM assets WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).ok();
                if now != Some((ver, true)) {
                    continue;
                }
                if chosen {
                    db.set_cover_aspect(id, Some(aspect))?;
                } else {
                    db.note_thumb_aspect(id, aspect)?;
                }
                reshaped.push(id);
            }
            Ok(if reshaped.is_empty() { Changed::default() } else { Changed::reshaped(&reshaped) })
        });
    }
    ctx.write(|db, _| db.meta_set(DONE, "1").map(|_| Changed::default()));
}

/// Brings a thumbnail to WebP under the same version, as it shows the same. A JPEG would lose quality a second time, so it is drawn from the item's file where that is here and what it shows.
fn renew(db: &Db, ctx: &Ctx, uid: &str, ver: i64) {
    let dest = thumbs::thumb_path(&ctx.paths.thumbs, uid, ver);
    let Some(old) = thumbs::thumb_here(&ctx.paths.thumbs, uid, ver) else { return };
    if old != dest {
        let Ok(bytes) = std::fs::read(&old) else { return };
        if !(bytes.starts_with(&[0xFF, 0xD8]) && redraw(db, ctx, uid, ver, &dest)) {
            if let Err(e) = thumbs::rewrite(&bytes, &dest) {
                return logging::warn(&format!("the thumbnail {}: {e}", old.display()));
            }
        }
    }
    thumbs::remove_old(&ctx.paths.thumbs, uid, ver);
}

/// Not a video with a cover, which showed a frame when this was made.
fn redraw(db: &Db, ctx: &Ctx, uid: &str, ver: i64, dest: &Path) -> bool {
    let sql = "SELECT a.id, r.path, a.rel_path, a.ext, a.kind FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.uid = uid_bytes(?) AND a.thumb_ver = ? AND a.thumb_state = 1 AND a.settled_ver IS a.thumb_ver AND a.status = 0";
    let row = db.conn.query_row(sql, rusqlite::params![uid, ver], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?)));
    let Ok((id, root, rel, ext, kind)) = row else { return false };
    if db.artwork_of(&ctx.paths.artwork, uid).is_some() {
        return false;
    }
    let cover = drawn_by_cover(db, id);
    let contrib = ctx.contrib.read();
    // the page behind a link may be gone, and a plugin's page draws in the window alone
    if cover.is_none() && (AssetKind::parse(&kind) == AssetKind::Link || contrib.page_thumb(&ext).is_some()) {
        return false;
    }
    let handlers = contrib.thumb_handlers.clone();
    drop(contrib);
    let (root, rel, ext, kind) = cover.map_or((root, rel, ext, kind), |c| (c.root, c.rel, c.ext, c.kind));
    let src = filesystem::db_to_abs(&root, &rel);
    let _ = std::fs::create_dir_all(&ctx.paths.tmp);
    src.is_file() && thumbs::generate_with(&src, &ext, AssetKind::parse(&kind), dest, &handlers, &ctx.paths.tmp, None).is_ok_and(|r| r.has_thumb && !r.cover)
}

/// What a thumbnail turns out to be that an earlier version wrote, or that came without a word about it.
enum Found {
    /// As good as any made from the file, or nobody can tell. For a video, whether it is the first frame.
    Stays { opening: bool },
    /// The person's choice, or a download's. An earlier version keeps it in the thumbnail cache alone.
    Chosen(Vec<u8>),
    /// Made from the file, in place of this one: the picture chosen before, or a video's first frame.
    Gives(thumbs::CustomThumb, bool),
}

/// Whether a picture is what comes of the item's file.
enum Made {
    /// For certain, by an earlier version, which showed a video a while in. With its first frame, when that isn't blank.
    ByUs(Option<thumbs::CustomThumb>),
    /// It is a video's first frame.
    Opening,
    /// It looks like it, which a picture chosen from the file may too.
    Alike,
    Not,
    NobodyKnows,
}

/// Looks at a thumbnail nobody has yet (`Db::unsettled`). What was chosen is kept as those chosen since are, and a video's own is brought to its first frame.
fn look_at(db: &Db, ctx: &Ctx, id: AssetId, row: ThumbRow, now: &Path) {
    match db.conn.query_row("SELECT settled_ver IS thumb_ver FROM assets WHERE id = ?", [id], |r| r.get::<_, bool>(0)) {
        Ok(false) => {}
        _ => return,
    }
    // asked again when the library next opens
    let Some(found) = find_out(db, ctx, id, &row, now) else {
        ctx.unsettled_left.lock().insert(id);
        return;
    };
    let ThumbRow { uid, ver, .. } = row;
    ctx.write(move |db, ctx| {
        let current: Option<(i64, i64)> = db.conn.query_row("SELECT thumb_ver, thumb_state FROM assets WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).ok();
        if current != Some((ver, 1)) {
            return Ok(Changed::default());
        }
        match found {
            Found::Stays { opening } => db.settle_thumb(id, opening)?,
            Found::Chosen(bytes) => {
                db.keep_shown(&ctx.paths, id, &uid, ver, &bytes)?;
                db.settle_thumb(id, false)?;
            }
            Found::Gives(t, opening) => {
                let (_, ver, _) = db.next_thumb_version(id)?;
                db.write_thumb(&ctx.paths, &uid, ver, &t.bytes)?;
                db.set_thumb_done(id, true, None, Some(&t.palette), Some(&t.look))?;
                db.settle_thumb(id, opening)?;
                db.set_cover_aspect(id, Some(t.aspect).filter(|_| !opening))?;
                return Ok(Changed::reshaped(&[id]));
            }
        }
        ctx.old_thumbs.lock().push((uid, ver));
        Ok(Changed::default())
    });
}

/// `None` when it can't be told right now: the drive is away, or the file was changed since its thumbnail was made, which a scan has yet to notice.
fn find_out(db: &Db, ctx: &Ctx, id: AssetId, row: &ThumbRow, now: &Path) -> Option<Found> {
    let shown = std::fs::read(now).ok()?;
    let chosen = db.artwork_of(&ctx.paths.artwork, &row.uid).and_then(|p| std::fs::read(p).ok());
    if chosen.as_ref() == Some(&shown) {
        return Some(Found::Stays { opening: false });
    }
    let made = who_made(db, ctx, id, row, &shown, chosen.is_some())?;
    // made anew by an earlier version, which didn't know of the choice
    let back = chosen.as_ref().filter(|_| matches!(made, Made::ByUs(_) | Made::Opening | Made::Alike)).and_then(|c| Some(thumbs::CustomThumb { bytes: c.clone(), ..thumbs::custom_thumbnail_from_bytes(c).ok()? }));
    Some(match (made, back) {
        (_, Some(t)) => Found::Gives(t, false),
        (Made::ByUs(Some(first)), None) => Found::Gives(first, true),
        (Made::Not, None) => Found::Chosen(shown),
        (Made::NobodyKnows, None) if chosen.is_some() => Found::Chosen(shown),
        (made, None) => Found::Stays { opening: matches!(made, Made::Opening) },
    })
}

fn who_made(db: &Db, ctx: &Ctx, id: AssetId, row: &ThumbRow, shown: &[u8], chosen: bool) -> Option<Made> {
    let cover = drawn_by_cover(db, id);
    let contrib = ctx.contrib.read();
    let (paged, handlers) = (contrib.page_thumb(&row.ext).is_some(), contrib.thumb_handlers.clone());
    drop(contrib);
    let video = row.kind == "video" && cover.is_none() && !paged && !handlers.iter().any(|h| h.exts.contains(&row.ext));
    // the first thumbnail an item gets is version 0 only when it is made from the file
    if row.ver == 0 && !video {
        return Some(Made::Alike);
    }
    if paged && cover.is_none() {
        return Some(Made::NobodyKnows);
    }
    let (of, root, rel, ext, kind) = match &cover {
        Some(c) => (c.id, &c.root, &c.rel, &c.ext, &c.kind),
        None => (id, &row.root, &row.rel, &row.ext, &row.kind),
    };
    let src = filesystem::db_to_abs(root, rel);
    let size: i64 = db.conn.query_row("SELECT size FROM assets WHERE id = ?", [of], |r| r.get(0)).ok()?;
    if !std::fs::metadata(&src).is_ok_and(|m| m.len() as i64 == size) {
        return None;
    }
    if video {
        return which_frame(&src, &ctx.paths.tmp, row.ver, shown, chosen);
    }
    let Ok(old) = image::load_from_memory(shown) else { return Some(Made::NobodyKnows) };
    let link = matches!(ext.as_str(), "url" | "webloc" | "website").then_some(row.source_url.as_str()).filter(|u| !u.is_empty());
    let out = ctx.paths.tmp.join(format!("look_{:016x}.img", fastrand::u64(..)));
    let drew = thumbs::generate_with(&src, ext, AssetKind::parse(kind), &out, &handlers, &ctx.paths.tmp, link).and_then(|_| image::load_from_memory(&std::fs::read(&out).map_err(|e| e.to_string())?).map_err(|e| e.to_string()));
    let _ = std::fs::remove_file(&out);
    match drew {
        Ok(new) => Some(if Frame::of(&new).is_same(&Frame::of(&old)) { Made::Alike } else { Made::Not }),
        Err(e) if e == media::NEEDS_FFMPEG || process::timed_out(&e) => None,
        // nothing draws such a file
        Err(e) if e == thumbs::decode::NO_GENERATOR => Some(Made::Not),
        Err(_) => Some(Made::NobodyKnows),
    }
}

/// Earlier versions gave version 0 to a video's thumbnail made from the file alone. A later one counts as chosen: a frame the person picked where they took theirs is as near to it as the one another FFmpeg draws, or the very same. Only where another was `chosen` before does one that looks like theirs say that they made it anew.
fn which_frame(src: &Path, tmp: &Path, ver: i64, shown: &[u8], chosen: bool) -> Option<Made> {
    if media::engine() == media::Engine::Off {
        return None;
    }
    let frame = |moment| match media::reader::frame(src, tmp, crate::core::consts::THUMBNAIL_SIZE, moment) {
        Err(why) if process::timed_out(&why) => None,
        got => Some(got.ok().and_then(|(img, _)| Some((Frame::of(&img), thumbs::custom_thumbnail(&img).ok()?)))),
    };
    let first = frame(Moment::Opening)?;
    if ver == 0 {
        return Some(Made::ByUs(first.filter(|(f, _)| !f.flat).map(|(_, t)| t)));
    }
    if first.as_ref().is_some_and(|(f, t)| !f.flat && t.bytes == shown) {
        return Some(Made::Opening);
    }
    if !chosen {
        return Some(Made::Not);
    }
    let Ok(old) = image::load_from_memory(shown).map(|i| Frame::of(&i)) else { return Some(Made::NobodyKnows) };
    let Some((later, _)) = frame(Moment::Later)? else { return Some(Made::NobodyKnows) };
    Some(if later.is_same(&old) || first.is_some_and(|(f, _)| f.is_same(&old)) { Made::Alike } else { Made::Not })
}
