//! What a window shows of an item's files, without saying how it travels: thumbnails, scaled previews, the original or a decoded copy, what a player can play, waveforms, text and a 3D model's companion files.
//! Also video frames kept as thumbnails, copies or files, the thumbnails plugin pages make, and subtitles.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine;
use parking_lot::Mutex;

use crate::core::library::changes::{Aspect, Changed};
use crate::core::library::edits;
use crate::core::media::ffmpeg::Copied;
use crate::core::media::live;
use crate::core::media::player::Player;
use crate::core::media::Probe;
use crate::core::metadata::models;
use crate::core::model::*;
use crate::core::session::{Session, NO_LIBRARY};

type R<T> = Result<T, String>;

/// Why an item's media isn't answered.
pub(crate) enum MediaError {
    /// No such item, file or library.
    NotFound,
    /// The file is there but can't be made into what was asked for.
    Unreadable(String),
}

/// The file behind an item and the version its thumbnails and previews are kept under.
pub(crate) struct Source {
    pub(crate) abs: PathBuf,
    pub(crate) ext: String,
    pub(crate) kind: AssetKind,
    pub(crate) uid: String,
    pub(crate) ver: i64,
}

pub(crate) fn source(s: &Session, id: AssetId) -> Option<Source> {
    match s.read(|db| Ok(db.asset_source(id)?.map(|(abs, ext, kind, uid, ver)| Source { abs, ext, kind, uid, ver }))) {
        Ok(src) => src,
        Err(err) => {
            crate::core::system::logging::warn(&format!("asset_source({id}) failed: {err}"));
            None
        }
    }
}

/// Names an item's version among the previews held in memory; the library's file tells one library's items from another's.
pub(crate) fn preview_key(s: &Session, uid: &str, ver: i64) -> String {
    format!("{}|{uid}_{ver}", s.db_path.read().as_deref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
}

/// Previews are JPEG or PNG, and thumbnails WebP, unless an earlier version wrote them.
pub(crate) fn picture_mime(bytes: &[u8]) -> &'static str {
    match bytes {
        _ if crate::core::thumbs::is_webp(bytes) => "image/webp",
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        _ => "image/jpeg",
    }
}

/// A saved thumbnail; a missing one is made again in the background and asked for again by the window.
pub(crate) fn thumbnail(s: &Session, uid: &str, ver: i64) -> Option<Vec<u8>> {
    let dir = s.thumbs_dir.read().clone()?;
    match crate::core::thumbs::read_thumb(&dir, uid, ver) {
        Ok(b) => Some(b),
        Err(e) => {
            if e.kind() == std::io::ErrorKind::NotFound {
                // a chosen picture the cache let go of
                let artwork = s.artwork_dir.read().clone();
                if let Some(b) = artwork.and_then(|d| s.read(|db| Ok(db.artwork_of(&d, uid))).ok().flatten()).and_then(|p| std::fs::read(p).ok()) {
                    let _ = crate::core::thumbs::write_bytes(&b, &crate::core::thumbs::thumb_path_of(&dir, uid, ver, &b));
                    return Some(b);
                }
                let _ = s.with_lib(|lib| {
                    lib.remake_missing_thumb(uid.to_string(), ver);
                    Ok(())
                });
            }
            None
        }
    }
}

/// A thumbnail as it is on disk, without making a missing one.
fn saved_thumbnail(s: &Session, uid: &str, ver: i64) -> Option<Vec<u8>> {
    let (dir, artwork) = (s.thumbs_dir.read().clone()?, s.artwork_dir.read().clone()?);
    std::fs::read(s.read(|db| Ok(db.thumb_file(&dir, &artwork, uid, ver))).ok()?).ok()
}

/// The item's picture at `size` on its long edge, decoded by the viewer's own scaler.
pub(crate) fn scaled(s: &Session, id: AssetId, size: u32) -> Result<Vec<u8>, MediaError> {
    let src = source(s, id).ok_or(MediaError::NotFound)?;
    scaled_source_raw(s, &src, size, crate::core::thumbs::raw::RawPreviewMode::Embedded).map(|(b, _)| b).map_err(MediaError::Unreadable)
}

fn scaled_source_raw(s: &Session, src: &Source, size: u32, raw_mode: crate::core::thumbs::raw::RawPreviewMode) -> R<(Vec<u8>, Option<&'static str>)> {
    let handlers = s.handlers.read().clone();
    let tmp = s.tmp_dir.read().clone().unwrap_or_else(std::env::temp_dir);
    crate::core::thumbs::previews::preview_with_raw(&preview_key(s, &src.uid, src.ver), &src.abs, &src.ext, src.kind, size, raw_mode, &handlers, &tmp).map(|(b, tag)| (b.to_vec(), tag))
}

/// Like `scaled`, honoring per-request `raw_mode` for RAW files. Where none can be made the saved thumbnail stands in, which the last value says.
pub(crate) fn preview_with_raw(s: &Session, id: AssetId, size: u32, raw_mode: crate::core::thumbs::raw::RawPreviewMode) -> Result<(Vec<u8>, Option<&'static str>, bool), MediaError> {
    let src = source(s, id).ok_or(MediaError::NotFound)?;
    match scaled_source_raw(s, &src, size, raw_mode) {
        Ok((b, tag)) => Ok((b, tag, false)),
        Err(e) => saved_thumbnail(s, &src.uid, src.ver).map(|b| (b, None, true)).ok_or(MediaError::Unreadable(e)),
    }
}

/// Formats a window can't draw itself are decoded once at up to this size.
const FULL_PREVIEW: u32 = 8192;

/// What the full view of an item shows.
pub(crate) enum Full {
    /// The file itself, with its type.
    File(PathBuf, &'static str),
    /// A decoded copy, PNG or JPEG, with optional RAW source tag (`"embedded"`, `"matched"`, or `"decoded"`).
    Decoded(Vec<u8>, Option<&'static str>),
}

/// The original when `shows` says the front end draws its extension itself, else a full-size decoded copy.
pub(crate) fn full_with_raw(s: &Session, id: AssetId, raw_mode: crate::core::thumbs::raw::RawPreviewMode, shows: impl Fn(&str) -> bool) -> Result<Full, MediaError> {
    let src = source(s, id).ok_or(MediaError::NotFound)?;
    if shows(&src.ext) {
        return Ok(Full::File(src.abs.clone(), mime_for_ext(&src.ext)));
    }
    scaled_source_raw(s, &src, FULL_PREVIEW, raw_mode).map(|(b, tag)| Full::Decoded(b, tag)).map_err(MediaError::Unreadable)
}

/// The item's own file, whatever its format.
pub(crate) fn original(s: &Session, id: AssetId) -> Option<(PathBuf, &'static str)> {
    let src = source(s, id)?;
    let mime = mime_for_ext(&src.ext);
    Some((src.abs, mime))
}

/// 256-bin RGB + BT.709 luminance histogram (4100-byte little-endian binary buffer) for an image item; empty for non-images.
pub(crate) fn histogram(s: &Session, id: AssetId, raw_mode: crate::core::thumbs::raw::RawPreviewMode) -> R<Vec<u8>> {
    use crate::core::thumbs::{histogram as hist, previews, raw::RawPreviewMode};
    let Some(src) = source(s, id) else { return Ok(Vec::new()) };
    if src.kind != AssetKind::Image {
        return Ok(Vec::new());
    }
    let pkey = preview_key(s, &src.uid, src.ver);
    let is_raw = crate::core::thumbs::embedded::raw::handles(&src.ext);
    let cache_key = if is_raw { format!("{pkey}|raw:{}", raw_mode.as_str()) } else { pkey.clone() };
    if let Some(hit) = hist::cached(&cache_key) {
        return Ok(hit);
    }
    let computed = if is_raw && raw_mode != RawPreviewMode::Embedded {
        let prefix = format!("{pkey}|raw:{}|", raw_mode.as_str());
        if let Some(bytes) = previews::cached_bytes_with_prefix(&prefix) {
            hist::from_encoded_bytes(&bytes)
        } else {
            scaled_source_raw(s, &src, 1024, raw_mode).ok().and_then(|(b, _)| hist::from_encoded_bytes(&b))
        }
    } else {
        let prefix = if is_raw { format!("{pkey}|raw:embedded|") } else { format!("{pkey}_") };
        previews::cached_bytes_with_prefix(&prefix)
            .and_then(|b| hist::from_encoded_bytes(&b))
            .or_else(|| {
                hist::from_encoded_bytes(&saved_thumbnail(s, &src.uid, src.ver)?)
            })
            .or_else(|| {
                let handlers = s.handlers.read().clone();
                let tmp = s.tmp_dir.read().clone().unwrap_or_else(std::env::temp_dir);
                crate::core::thumbs::decode::decode_full(&src.abs, &src.ext, src.kind, 512, &handlers, &tmp, None).ok().map(|(img, _)| hist::from_image(&img))
            })
    };
    let Some(bytes) = computed.filter(|b| !b.is_empty()) else { return Ok(Vec::new()) };
    hist::store(cache_key, bytes.clone());
    Ok(bytes)
}

/// The copy FFmpeg made for the player, of a file it can't read itself.
pub(crate) fn copy_file(s: &Session, uid: &str, ver: i64) -> Option<PathBuf> {
    let dir = s.previews_dir.read().clone()?.join("video");
    let key = format!("{}_{ver}", crate::core::thumbs::cache_key(uid));
    let compat = dir.join(format!("{key}_c.mp4"));
    Some(if compat.exists() { compat } else { dir.join(format!("{key}.mp4")) })
}

/// The file to play for an item without FFmpeg: the copy it made earlier when there is one, else the original.
fn playable_plain(s: &Session, id: AssetId) -> Result<(PathBuf, String), MediaError> {
    let src = source(s, id).ok_or(MediaError::NotFound)?;
    if let Some(copy) = copy_file(s, &src.uid, src.ver).filter(|p| p.exists()) {
        return Ok((copy, "video/mp4".to_string()));
    }
    Ok((src.abs, mime_for_ext(&src.ext).to_string()))
}

/// What a file holds, by its path and version; asked on every seek, so kept.
static KNOWN: std::sync::OnceLock<Mutex<std::collections::HashMap<(PathBuf, i64), Probe>>> = std::sync::OnceLock::new();

fn what_it_holds(src: &Source) -> Option<Probe> {
    let known = KNOWN.get_or_init(Default::default);
    let key = (src.abs.clone(), src.ver);
    if let Some(p) = known.lock().get(&key) {
        return Some(p.clone());
    }
    let fast = matches!(src.ext.as_str(), "mp4" | "m4v" | "mov" | "3gp").then(|| crate::core::media::mp4::quick_probe(&src.abs)).flatten();
    let p = fast.or_else(|| crate::core::media::ffmpeg::probe(&src.abs).ok())?;
    let mut g = known.lock();
    if g.len() >= KNOWN_CAP {
        g.clear();
    }
    g.insert(key, p.clone());
    Some(p)
}

/// A copy the player can read that FFmpeg still has to make, which takes from a second to as long as the video.
#[derive(Clone)]
pub(crate) struct Conversion {
    item: AssetId,
    src: PathBuf,
    dir: PathBuf,
    key: String,
    how: Copied,
}

impl Conversion {
    /// Tells it from every other conversion.
    pub(crate) fn place(&self) -> PathBuf {
        self.dir.join(&self.key)
    }

    /// Makes the copy, an MP4, and keeps it.
    pub(crate) fn run(&self, stop: &AtomicBool) -> Result<PathBuf, String> {
        let making = live::enter(&self.place());
        let made = crate::core::media::ffmpeg::playable_copy(&self.src, &self.dir, &self.key, self.how, &making, stop).inspect_err(|why| {
            if !stop.load(Ordering::Relaxed) {
                crate::core::system::logging::warn(&format!("playable copy for item {} failed: {why}", self.item));
            }
        });
        making.leave(made.is_ok(), stop.load(Ordering::Relaxed));
        made
    }

    /// Makes it on a thread of its own, unless that is under way.
    pub(crate) fn begin(&self) {
        if live::claim(&self.place()) {
            let me = self.clone();
            std::thread::spawn(move || drop(me.run(&AtomicBool::new(false))));
        }
    }

    /// What is made of it from `from` seconds on, for a page that watches meanwhile (`live`), or without any of it `still`.
    pub(crate) fn part(&self, from: f64, still: bool) -> Vec<u8> {
        live::of(&self.place()).map_or_else(
            || {
                // it waits for others to end, and the page asks again at once
                std::thread::sleep(Duration::from_millis(200));
                live::nothing_yet()
            },
            |m| if still { m.still(from) } else { m.part(from) },
        )
    }
}

/// The file to play for an item: the original when `player` can play it, else the copy FFmpeg made, or the conversion that makes it.
/// `compat` forces a re-encoded 8-bit H.264/AAC copy after the player failed to decode what looked playable.
pub(crate) fn playable(s: &Session, id: AssetId, player: &Player, compat: bool) -> Result<Result<(PathBuf, String), Conversion>, MediaError> {
    let copy = match to_play(s, id, player, compat)? {
        Ok(file) => return Ok(Ok(file)),
        Err(copy) => copy,
    };
    let made = copy.place().with_extension("mp4");
    Ok(if made.exists() { Ok((made, "video/mp4".into())) } else { Err(copy) })
}

/// The copy to watch while it is made, or a moment after; none where a file plays by itself.
pub(crate) fn to_watch(s: &Session, id: AssetId, player: &Player, compat: bool) -> Result<Option<Conversion>, MediaError> {
    let copy = to_play(s, id, player, compat)?.err();
    Ok(copy.filter(|c| live::of(&c.place()).is_some() || !c.place().with_extension("mp4").exists()))
}

/// The file for an item, or the copy it needs, which may be there.
fn to_play(s: &Session, id: AssetId, player: &Player, compat: bool) -> Result<Result<(PathBuf, String), Conversion>, MediaError> {
    if crate::core::media::engine() != crate::core::media::Engine::Ffmpeg {
        return if compat { Err(MediaError::Unreadable("ffmpeg is not available".to_string())) } else { playable_plain(s, id).map(Ok) };
    }
    let src = source(s, id).ok_or(MediaError::NotFound)?;
    let key_base = format!("{}_{}", crate::core::thumbs::cache_key(&src.uid), src.ver);
    let prev = s.previews_dir.read().clone();
    if let Some(prev) = &prev {
        let compat_path = prev.join("video").join(format!("{key_base}_c.mp4"));
        if compat_path.exists() {
            return Ok(Ok((compat_path, "video/mp4".to_string())));
        }
    }
    if compat {
        let dir = prev.ok_or(MediaError::NotFound)?.join("video");
        return Ok(Err(Conversion { item: id, src: src.abs, dir, key: format!("{key_base}_c"), how: Copied::Anew }));
    }
    let holds = what_it_holds(&src);
    if player.plays(&src.ext, holds.as_ref().unwrap_or(&Probe::default())) {
        return Ok(Ok((src.abs, mime_for_ext(&src.ext).to_string())));
    }
    let dir = prev.ok_or(MediaError::NotFound)?.join("video");
    let (key, how) = if holds.is_some_and(|p| player.takes_video(&p)) { (format!("{key_base}_own"), Copied::AsItIs) } else { (key_base, Copied::ForAny) };
    Ok(Err(Conversion { item: id, src: src.abs, dir, key, how }))
}

const KNOWN_CAP: usize = 4096;

/// Loudness peaks of a sound, for waveforms.
pub(crate) fn waveform(s: &Session, id: AssetId) -> Result<Vec<u8>, MediaError> {
    let src = source(s, id).ok_or(MediaError::NotFound)?;
    let prev = s.previews_dir.read().clone().ok_or(MediaError::NotFound)?;
    crate::core::media::sound::waveform(&src.abs, &prev.join("wave"), &format!("{}_{}", crate::core::thumbs::cache_key(&src.uid), src.ver)).map_err(MediaError::Unreadable)
}

/// The text viewer reads at most this much of a file.
pub(crate) const TEXT_CAP: u64 = 4 << 20;

/// The start of a text file, up to `cap` bytes (at most `TEXT_CAP`), never cutting a UTF-8 character in half.
pub(crate) fn text(s: &Session, id: AssetId, cap: u64) -> Result<Vec<u8>, MediaError> {
    use std::io::Read;
    let src = source(s, id).ok_or(MediaError::NotFound)?;
    let cap = cap.min(TEXT_CAP);
    let mut buf = Vec::new();
    let _ = std::fs::File::open(&src.abs).map_err(|_| MediaError::NotFound)?.take(cap).read_to_end(&mut buf);
    while !buf.is_empty() && std::str::from_utf8(&buf).is_err() && buf.len() as u64 >= cap.saturating_sub(4) {
        buf.pop();
    }
    Ok(buf)
}

/// Resolves an item's own file (`rel` = `_` or matching own path/previous names), one of its grouped members, or a sibling companion file under the item's folder (up to 3 folders deep, non-hidden).
pub(crate) fn resolve_item_file(s: &Session, item: AssetId, rel: &str, own_names: &[String], siblings: bool, extra_ext: impl Fn(&str) -> bool) -> Option<PathBuf> {
    let abs = s.read(|db| Ok(db.abs_path(item))).ok().flatten()?;
    let (dir, own) = (abs.parent()?, abs.canonicalize().ok()?);
    if rel == "_" {
        return Some(own);
    }
    if let Some(f) = crate::core::plugins::pages::page_file(dir, rel).filter(|f| *f == own) {
        return Some(f);
    }
    let decoded = crate::core::plugins::pages::percent_decode(rel);
    if decoded.as_deref().is_some_and(|r| !r.contains('/') && !r.contains('\\') && own_names.iter().any(|n| n == r)) && own.is_file() {
        // the item was renamed while a plugin page was still reading slices of it via its previous address
        return Some(own);
    }
    let wanted = decoded.unwrap_or_default().to_lowercase();
    let wanted = wanted.rsplit('/').next().unwrap_or_default().to_string();
    let member = s
        .read(|db| {
            let parts = db.members_of(item)?;
            if parts.is_empty() {
                return Ok(None);
            }
            let ids: Vec<_> = parts.iter().map(|p| p.id).collect();
            let paths = db.abs_paths(&ids);
            Ok(ids.into_iter().filter_map(|pid| paths.get(&pid).cloned()).find(|f| f.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == wanted)))
        })
        .ok()
        .flatten();
    let allowed = |rel_path: &str, f: &Path| {
        let dec = crate::core::plugins::pages::percent_decode(rel_path).unwrap_or_default();
        let segs: Vec<&str> = dec.split('/').collect();
        if segs.len() > 4 || segs.iter().any(|seg| seg.starts_with('.')) {
            return false;
        }
        let ext = f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        matches!(ext.as_str(), "mtl" | "bin" | "tga" | "dds" | "ktx" | "ktx2" | "hdr" | "exr") || kind_for_ext(&ext) == AssetKind::Image || extra_ext(&ext)
    };
    let beside = |r: &str| crate::core::plugins::pages::page_file(dir, r).filter(|f| siblings && allowed(r, f));
    let flat = rel.rsplit('/').next().unwrap_or(rel);
    member.filter(|f| f.is_file()).or_else(|| beside(rel)).or_else(|| (flat != rel).then(|| beside(flat)).flatten())
}

/// A 3D model item (`rel` = `_`), one of its grouped members, or a texture, material or buffer beside it, never outside the item's folder.
pub(crate) fn model_file(s: &Session, item: AssetId, rel: &str) -> Option<PathBuf> {
    let wanted = crate::core::plugins::pages::percent_decode(rel)?;
    let wanted = wanted.rsplit(['/', '\\']).next().unwrap_or_default();
    let renamed = |pick: fn(&[String], &str) -> Option<usize>| {
        s.read(|db| {
            let parts = db.members_of(item)?;
            let names: Vec<String> = parts.iter().map(|p| p.name.clone()).collect();
            Ok(pick(&names, wanted).and_then(|i| db.abs_path(parts[i].id)))
        })
        .ok()
        .flatten()
        .filter(|f| f.is_file())
    };
    renamed(models::part_named).or_else(|| resolve_item_file(s, item, rel, &[], true, |ext| crate::core::formats::model3d::FAMILY.exts.contains(&ext))).or_else(|| renamed(models::only_part)).or_else(|| {
        let abs = s.read(|db| Ok(db.abs_path(item))).ok().flatten()?;
        models::in_picture_folder(&abs, wanted).filter(|f| f.extension().is_some_and(|e| kind_for_ext(&e.to_string_lossy().to_lowercase()) == AssetKind::Image))
    })
}

/// One entry of an item's archive; a picture asked for at `size > 0` comes scaled, unless it is smaller already, animated, or unscalable.
pub(crate) fn archive_entry(s: &Session, item: AssetId, name: &str, size: u32) -> Option<(&'static str, Vec<u8>)> {
    let src = source(s, item)?;
    let file = src.abs.as_path();
    let mime = crate::core::plugins::pages::page_mime(Path::new(name));
    if size == 0 || !crate::core::archive::is_picture(name) {
        return crate::core::archive::read(file, name).ok().map(|b| (mime, b));
    }
    let size = size.clamp(64, 8192);
    let mut original = None;
    let scaled = crate::core::thumbs::previews::bytes_preview(
        &format!("{}|{name}", preview_key(s, &src.uid, src.ver)),
        || {
            let bytes = crate::core::archive::read(file, name)?;
            let ext = name.rsplit('.').next().map(str::to_ascii_lowercase).unwrap_or_default();
            let unscaled = matches!(ext.as_str(), "avif" | "jxl");
            let web_native = matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp");
            match crate::core::archive::head_look(&bytes) {
                _ if unscaled => {
                    original = Some(bytes);
                    Err(String::new())
                }
                // Skip Rust decode+re-encode when a native web picture wouldn't shrink by at least 1/3 (DCT 1/2 wouldn't even trigger on JPEG).
                Some(l) if l.animated || l.width.max(l.height) <= if web_native { size.saturating_mul(3) / 2 } else { size } => {
                    original = Some(bytes);
                    Err(String::new())
                }
                _ => Ok(bytes),
            }
        },
        size,
    );
    match (scaled, original) {
        (_, Some(bytes)) => Some((mime, bytes)),
        (Ok(b), None) => Some((picture_mime(&b), b.to_vec())),
        // a picture Curio can't scale (AVIF, JPEG XL) still shows: the web view draws it at full size
        (Err(_), None) => crate::core::archive::read(file, name).ok().map(|b| (mime, b)),
    }
}

/// Use a picture as the thumbnail of these items of the library that had this `opening`. Refresh Thumbnail goes back to the automatic one.
fn apply_thumbnail(s: &Session, opening: &str, ids: Vec<i64>, img: image::DynamicImage) -> R<()> {
    let t = crate::core::thumbs::custom_thumbnail(&img)?;
    s.with_same_lib(opening, |lib| {
        lib.write(move |db, ctx| edits::custom_thumbnail(db, &ctx.paths, &ids, &t));
        Ok(())
    })
}

fn opening(s: &Session) -> R<String> {
    s.with_lib(|lib| Ok(lib.ctx.opening().to_string()))
}

/// The picture on the clipboard as the thumbnail of these items.
pub(crate) fn clipboard_thumbnail(s: &Session, ids: Vec<i64>) -> R<()> {
    let opening = opening(s)?;
    let img = image::load_from_memory(&crate::core::system::clipboard::clipboard_image_png()?).map_err(|e| e.to_string())?;
    apply_thumbnail(s, &opening, ids, img)
}

const FRAME_MAX_WIDTH: u32 = 16384;

const FRAME_JPEG_QUALITY: u8 = 92;

fn frame_at(s: &Session, src: &Path, time: f64) -> R<image::DynamicImage> {
    if crate::core::media::engine() == crate::core::media::Engine::Off {
        return Err(crate::core::media::ffmpeg::missing_message());
    }
    let tmp = s.tmp_dir.read().clone().unwrap_or_else(std::env::temp_dir);
    crate::core::media::reader::frame(src, &tmp, FRAME_MAX_WIDTH, crate::core::media::Moment::At(time)).map(|(img, _)| img)
}

/// A video's frame at a moment: as its thumbnail (`thumb`), on the clipboard (`copy`), or saved beside it (`save`). Blocks while it is read; answers what was done.
pub(crate) fn video_frame(s: &Session, id: i64, time: f64, op: &str) -> R<String> {
    // reading a frame takes a while, in which another library can be opened
    let opening = opening(s);
    let (a, root) = s.read(|db| {
        let a = db.asset(id)?.ok_or_else(|| "not found".to_string())?;
        let root = db.require_writable(a.root_id).map(|_| db.root(a.root_id));
        Ok((a, root))
    })?;
    let src = PathBuf::from(&a.abs_path);
    let frame = frame_at(s, &src, time)?;
    match op {
        "thumb" => {
            apply_thumbnail(s, &opening?, vec![id], frame)?;
            Ok("Thumbnail set".into())
        }
        "copy" => {
            crate::core::system::clipboard::put_image(frame.to_rgba8())?;
            Ok("Copied to clipboard".into())
        }
        "save" => save_frame(s, &opening?, &a, root?.is_some_and(|r| r.kind == RootKind::Managed), time, frame),
        other => Err(format!("unknown frame action {other}")),
    }
}

/// Next to the video, as a JPEG, in the same folders with the same source link. `managed`: the video is in the library's own folder.
fn save_frame(s: &Session, opening: &str, a: &Asset, managed: bool, time: f64, frame: image::DynamicImage) -> R<String> {
    let id = a.id;
    let src = Path::new(&a.abs_path);
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "frame".into());
    if managed {
        // a copied video's frame becomes a copied item of its own, in each of the video's folders
        let img = frame.to_rgb8();
        let mut bytes = Vec::new();
        let enc = jpeg_encoder::Encoder::new(&mut bytes, FRAME_JPEG_QUALITY);
        enc.encode(img.as_raw(), img.width() as u16, img.height() as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
        let name = crate::core::media::frame_file_name(&stem, time);
        let source_url = a.source_url.clone();
        let shown = name.clone();
        s.with_same_lib(opening, |l| {
            let style = l.settings().name_suffix;
            let lp = l.paths().clone();
            l.job(move |db, _| {
                let folders: Vec<i64> = db.asset_folders(id)?.into_iter().map(|f| f.id).collect();
                let url = (!source_url.is_empty()).then_some(source_url.as_str());
                let new = crate::core::import::import_bytes(db, &lp, &name, &bytes, url, folders.first().copied(), style)?;
                db.tx(|db| {
                    for f in folders.iter().skip(1) {
                        db.add_to_folder(&[new], *f)?;
                    }
                    Ok(())
                })?;
                Ok(Changed::added(&[new], "window"))
            });
            l.kick_thumbs();
            Ok(())
        })?;
        return Ok(format!("Saved {shown}"));
    }
    let style = s.with_same_lib(opening, |l| Ok(l.settings().name_suffix))?;
    let dir = src.parent().ok_or("no folder")?.to_path_buf();
    let wanted = crate::core::media::frame_file_name(&stem, time);
    let mut dest = dir.join(&wanted);
    let mut n = 1;
    while dest.exists() {
        n += 1;
        dest = dir.join(style.apply(&wanted, n));
    }
    let img = frame.to_rgb8();
    let enc = jpeg_encoder::Encoder::new_file(&dest, FRAME_JPEG_QUALITY).map_err(|e| e.to_string())?;
    enc.encode(img.as_raw(), img.width() as u16, img.height() as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
    // just after the video when sorted by date
    if let Ok(t) = std::fs::metadata(src).and_then(|m| m.modified()) {
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&dest) {
            let _ = f.set_modified(t + std::time::Duration::from_millis(1));
        }
    }
    let source_url = a.source_url.clone();
    let name = dest.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    s.with_same_lib(opening, |l| {
        l.write(move |db, _| {
            let new = crate::core::scan::add_loose_files(db, &[dest], &[])?;
            for f in db.asset_folders(id)? {
                db.add_to_folder(&new, f.id)?;
            }
            if !source_url.is_empty() {
                db.set_source_url(&new, &source_url)?;
            }
            Ok(Changed::added(&new, "window"))
        });
        l.kick_thumbs();
        Ok(())
    })?;
    Ok(format!("Saved {name}"))
}

/// Items whose thumbnails plugin pages make, while a window is open (see web/src/plugins/pageJobs.js).
pub(crate) fn page_jobs(s: &Session, limit: i64, skip: &[i64]) -> R<Vec<serde_json::Value>> {
    let rows = s.read(|db| db.page_jobs(limit, skip))?;
    let contrib = s.with_lib(|l| Ok(l.contributions()))?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, uid, ext, ver)| contrib.page_thumb(&ext).map(|t| serde_json::json!({ "id": id, "uid": uid, "ext": ext, "ver": ver, "plugin": t.plugin, "page": t.page, "size": t.size })))
        .collect())
}

/// A picture as base64 or a data: address, as plugin pages send them.
fn decode_picture(data: &str) -> R<image::DynamicImage> {
    let b64 = data.split_once(";base64,").map_or(data, |(_, b)| b);
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|e| e.to_string())?;
    image::load_from_memory(&bytes).map_err(|e| e.to_string())
}

/// A thumbnail a plugin page made (`image`, base64), or none: the system's thumbnailer then gets a try. Blocks while it decodes and writes.
/// `uid` is the item's own id: another library, opened while the page worked, has other items under the same numbers.
pub(crate) fn page_thumb_done(s: &Session, id: i64, uid: &str, expected_ver: Option<i64>, image: Option<String>, width: Option<i64>, height: Option<i64>) -> R<()> {
    let a = s.read(|db| db.asset(id)?.ok_or_else(|| "not found".to_string()))?;
    let ver = expected_ver.unwrap_or(a.thumb_ver);
    // drop stale answers (especially failures) if the item was invalidated again while the page worked
    if a.uid != uid || a.thumb_ver != ver {
        return Ok(());
    }
    let dir = s.thumbs_dir.read().clone().ok_or(NO_LIBRARY)?;
    let picture = image
        .and_then(|data| decode_picture(&data).ok())
        .or_else(|| crate::core::thumbs::shell::thumbnail(Path::new(&a.abs_path), crate::core::thumbs::shell::NATIVE_THUMB_DEFAULT).ok());
    let dest = crate::core::thumbs::thumb_path(&dir, &a.uid, ver);
    let current_ver = || s.read(|db| Ok(db.conn.query_row("SELECT thumb_ver FROM assets WHERE id = ?", [id], |r| r.get::<_, i64>(0)).ok()));
    if current_ver()? != Some(ver) {
        return Ok(());
    }
    let written = picture.and_then(|p| crate::core::thumbs::write_custom_thumbnail(&p, &dest).ok());
    if written.is_some() {
        if current_ver()? != Some(ver) {
            let _ = std::fs::remove_file(&dest);
            return Ok(());
        }
        crate::core::thumbs::remove_older(&dir, &a.uid, ver);
    }
    let visual = matches!(a.kind, AssetKind::Image | AssetKind::Video);
    let dims = visual.then(|| width.zip(height).filter(|(w, h)| *w > 0 && *h > 0)).flatten();
    let aspect = written.as_ref().map(|(_, _, asp)| *asp).filter(|a| a.is_finite() && *a > 0.0);
    let uid = uid.to_string();
    s.write(move |db| {
        if db.asset_by_uid(&uid) != Some(id) {
            return Ok(Changed::default());
        }
        let applied = match &written {
            Some((palette, look, _)) => db.set_thumb_done_at(id, ver, true, dims, Some(palette), Some(look))?,
            None => db.set_thumb_done_at(id, ver, false, dims, None, None)?,
        };
        if !applied {
            return Ok(Changed::default());
        }
        db.settle_thumb(id, false)?;
        if let Some((w, h)) = dims {
            db.conn.execute("UPDATE assets SET width = ?, height = ?, aspect = ? WHERE id = ?", rusqlite::params![w, h, w as f64 / h as f64, id]).map_err(|e| e.to_string())?;
        } else if let Some(asp) = aspect {
            // plugin-rendered covers (books, PDFs, comics, 3D) set their grid aspect without storing thumbnail dimensions
            db.conn
                .execute("UPDATE assets SET aspect = ?, width = CASE WHEN kind IN ('image', 'video') THEN width ELSE NULL END, height = CASE WHEN kind IN ('image', 'video') THEN height ELSE NULL END WHERE id = ?", rusqlite::params![asp, id])
                .map_err(|e| e.to_string())?;
        }
        // a new shape is asked for in a while, not with a search of the whole library for each cover
        Ok(if dims.is_some() || aspect.is_some() { Changed::reshaped(&[id]) } else { Changed::shown(&[id], Aspect::Thumbnail) })
    })
}

/// Subtitle files beside a video, with their text, then the tracks inside it.
pub(crate) fn subtitle_tracks(s: &Session, id: i64) -> R<Vec<serde_json::Value>> {
    let a = s.read(|db| db.asset(id)?.ok_or_else(|| "not found".to_string()))?;
    let path = Path::new(&a.abs_path);
    let beside = crate::core::media::sibling_subtitles(path).into_iter().map(|(name, text)| serde_json::json!({ "name": name, "text": text }));
    let inside = if crate::core::media::engine() == crate::core::media::Engine::Ffmpeg { crate::core::media::ffmpeg::subtitles(path).unwrap_or_default() } else { vec![] };
    Ok(beside.chain(inside.into_iter().map(|t| serde_json::json!(t))).collect())
}

/// The lines of a track inside a video from a moment on, and until when.
pub(crate) fn subtitle_part(s: &Session, id: i64, stream: i64, codec: &str, from: f64) -> R<serde_json::Value> {
    let a = s.read(|db| db.asset(id)?.ok_or_else(|| "not found".to_string()))?;
    let (text, from, to) = crate::core::media::ffmpeg::subtitle_part(Path::new(&a.abs_path), stream, codec, from.max(0.0), a.duration.unwrap_or(0.0))?;
    Ok(serde_json::json!({ "text": text, "from": from, "to": to }))
}

/// A subtitle file the person picked, copied beside the video where its location allows.
pub(crate) fn subtitle_load(s: &Session, id: i64, path: &Path) -> R<serde_json::Value> {
    let a = s.read(|db| db.asset(id)?.ok_or_else(|| "not found".to_string()))?;
    let why = s.read(|db| Ok(db.writes_beside(a.root_id).err()))?;
    let (name, text, saved) = crate::core::media::adopt_subtitle(Path::new(&a.abs_path), path, why.is_none())?;
    Ok(serde_json::json!({ "name": name, "text": text, "saved": saved, "readOnly": why.is_some(), "why": why }))
}
