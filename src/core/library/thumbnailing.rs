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
use crate::core::library::changes::{Aspect, Changed};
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
                    if ids.is_empty() && room && media::engine() != media::Engine::Off {
                        let left = ctx.openings_left.lock().union(&exclude).copied().collect();
                        ids = db.openings_unknown(64, &left, &ctx.scanning()).unwrap_or_default();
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
            "SELECT r.path, a.rel_path, a.ext, a.kind, uid_text(a.uid), a.thumb_ver, a.thumb_state, a.status, a.source_url FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id = ?",
            [id],
            |r| Ok(ThumbRow { root: r.get(0)?, rel: r.get(1)?, ext: r.get(2)?, kind: r.get(3)?, uid: r.get(4)?, ver: r.get(5)?, state: r.get(6)?, status: r.get(7)?, source_url: r.get(8)? }),
        )
        .ok();
    let Some(row) = row else { return (None, false) };
    let (ver, uid) = (row.ver, row.uid.clone());
    guard("a thumbnail", || make_thumb(db, ctx, id, row, shutdown)).unwrap_or((Some(WriterJob::ThumbDone { id, ver, uid, ok: false, dims: None, aspect: None, palette: vec![], look: None, duration: None, title: None, opening: false }), false))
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

fn make_thumb(db: &Db, ctx: &Ctx, id: AssetId, row: ThumbRow, shutdown: &AtomicBool) -> (Option<WriterJob>, bool) {
    let ThumbRow { root, rel, ext, kind, uid, ver, state, status, source_url } = row;
    let dest = thumbs::thumb_path(&ctx.paths.thumbs, &uid, ver);
    if state == 1 && dest.exists() {
        if kind == "video" {
            look_at_opening(db, ctx, id, ver, uid, &root, &rel, &ext, &dest);
        }
        return (None, false);
    }
    // a picture chosen for the item stands in for its file, even one that is missing
    if let Some(made) = thumbs::from_artwork(&ctx.paths.artwork, &uid, &dest) {
        match made {
            // a picture or video keeps its own shape
            Ok(r) => return (Some(WriterJob::ThumbDone { id, ver, uid, ok: true, dims: None, aspect: r.aspect.filter(|_| !matches!(kind.as_str(), "image" | "video")), palette: r.palette, look: r.look, duration: None, title: None, opening: false }), false),
            Err(e) => logging::warn(&format!("the thumbnail chosen for {rel}: {e}")),
        }
    }
    if status != 0 {
        return (None, false);
    }
    // a cover grouped into the item draws it while its file is there
    let cover: Option<(AssetId, String, String, String, String, String)> = db
        .conn
        .query_row("SELECT m.id, uid_text(m.uid), r.path, m.rel_path, m.ext, m.kind FROM assets m JOIN roots r ON r.id = m.root_id WHERE m.part_of = ? AND m.part_cover = 1 AND m.status = 0 ORDER BY m.id LIMIT 1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .ok();
    // a plugin's page draws the item's own file, so it is asked only for an item no cover draws
    let paged = cover.is_none() && ctx.contrib.read().page_thumb(&ext).is_some();
    let (src_id, src_uid, root, rel, ext, kind) = cover.unwrap_or((id, uid.clone(), root, rel, ext, kind));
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
                    (Some(WriterJob::ThumbDone { id, ver, uid, ok: r.has_thumb, dims: r.dims, aspect: r.aspect, palette: r.palette, look: r.look, duration: r.duration, title: r.title, opening: r.opening && src_id == id }), false)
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
            (Some(WriterJob::ThumbDone { id, ver, uid, ok: false, dims: None, aspect: None, palette: vec![], look: None, duration: None, title: None, opening: false }), false)
        }
    }
}

/// What to do with a video's thumbnail from before they showed the first frame.
enum Before {
    /// Made by an earlier version, a while into the video.
    Automatic(thumbs::CustomThumb),
    /// Chosen by the person or a download. Until 1.4.0 only the thumbnail cache had it.
    Chosen(Vec<u8>),
    Stays,
}

/// Brings a video's thumbnail made by an earlier version, or in another library, to its first frame. One that was chosen stays and is kept as those chosen since are.
#[allow(clippy::too_many_arguments)]
fn look_at_opening(db: &Db, ctx: &Ctx, id: AssetId, ver: i64, uid: String, root: &str, rel: &str, ext: &str, now: &Path) {
    let src = filesystem::db_to_abs(root, rel);
    let found = match db.conn.query_row("SELECT opening_ver IS NULL, EXISTS (SELECT 1 FROM assets m WHERE m.part_of = a.id AND m.part_cover = 1), a.size FROM assets a WHERE a.id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)?))) {
        Ok((true, covered, size)) => {
            let contrib = ctx.contrib.read();
            let by_plugin = contrib.page_thumb(ext).is_some() || contrib.thumb_handlers.iter().any(|h| h.exts.iter().any(|e| e == ext));
            drop(contrib);
            if covered || by_plugin || thumbs::artwork_path(&ctx.paths.artwork, &uid).is_file() { Some(Before::Stays) } else { before_openings(&src, size, &ctx.paths.tmp, now) }
        }
        _ => return,
    };
    // asked again when the library next opens
    let Some(found) = found else {
        ctx.openings_left.lock().insert(id);
        return;
    };
    ctx.write(move |db, ctx| {
        let current: Option<(i64, i64)> = db.conn.query_row("SELECT thumb_ver, thumb_state FROM assets WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).ok();
        if current != Some((ver, 1)) {
            return Ok(Changed::default());
        }
        match found {
            Before::Stays => db.set_opening(id, ver, false)?,
            Before::Chosen(bytes) => {
                thumbs::write_bytes(&bytes, &thumbs::artwork_path(&ctx.paths.artwork, &uid))?;
                db.set_opening(id, ver, false)?;
            }
            Before::Automatic(t) => {
                let (_, ver, _) = db.next_thumb_version(id)?;
                thumbs::write_bytes(&t.bytes, &thumbs::thumb_path(&ctx.paths.thumbs, &uid, ver))?;
                db.set_thumb_done(id, true, None, Some(&t.palette), Some(&t.look))?;
                db.set_opening(id, ver, true)?;
                thumbs::remove_older(&ctx.paths.thumbs, &uid, ver);
                return Ok(Changed::shown(&[id], Aspect::Thumbnail));
            }
        }
        Ok(Changed::default())
    });
}

/// `None` when it can't be told right now: the drive is away, or the file was changed since its thumbnail was made, which a scan has yet to notice.
fn before_openings(src: &Path, size: i64, tmp: &Path, now: &Path) -> Option<Before> {
    if !std::fs::metadata(src).is_ok_and(|m| m.len() as i64 == size) {
        return None;
    }
    let bytes = std::fs::read(now).ok()?;
    let Ok(old) = image::load_from_memory(&bytes).map(|i| Frame::of(&i)) else { return Some(Before::Stays) };
    let frame = |moment| media::reader::frame(src, tmp, crate::core::consts::THUMBNAIL_SIZE, moment).map(|(img, _)| (Frame::of(&img), img));
    let first = frame(Moment::Opening);
    if !first.as_ref().is_ok_and(|(f, _)| f.is_same(&old)) {
        match frame(Moment::Later) {
            Ok((f, _)) if f.is_same(&old) => {}
            Err(why) if process::timed_out(&why) => return None,
            Err(_) => return Some(Before::Stays),
            Ok(_) => return Some(Before::Chosen(bytes)),
        }
    }
    match first {
        Ok((f, img)) if !f.flat => thumbs::custom_thumbnail(&img).ok().map(Before::Automatic),
        _ => Some(Before::Stays),
    }
}
