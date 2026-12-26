//! Thumbnail and preview generation. Thumbnails are disposable cache files kept apart from
//! originals, partitioned into sub-directories by the random tail of the asset id.
//!
//! Order of attempts (thumb.js: plugin handler first, then built-in):
//!   1. plugin format handlers
//!   2. OS thumbnailer for the formats whose own programs draw them best (shellthumb), then the preview a RAW or design file carries (embedded)
//!   3. links (.url): YouTube poster (i.ytimg.com) or the page's preview image
//!   4. videos and sound: FFmpeg, or on a phone Android's own decoders
//!   5. built-in decoders (png, jpg, gif, webp, bmp, tiff, ico, tga, qoi, dds, hdr, svg, cbz/zip)
//!   6. what those decode (AVIF, HEIC, with FFmpeg PSD, EXR …), and PDFs via pdftoppm
//!   7. OS thumbnailer as last resort (480 px), then the small preview inside EPS and AI files

pub mod books;
pub mod decode;
pub mod embedded;
pub mod histogram;
pub mod links;
pub mod previews;
pub mod raw;
pub mod shell;

use std::path::{Path, PathBuf};

use image::{DynamicImage, GenericImageView, ImageEncoder};

use crate::core::images::color;
use crate::core::consts::*;
use crate::core::model::{AssetKind, PaletteColor};
use crate::core::thumbs::decode::decode_full;

/// A format handler provided by a plugin: an external command that writes an image.
#[derive(Clone, Debug)]
pub struct ExternalHandler {
    pub plugin_id: String,
    pub exts: Vec<String>,
    /// argv template with {input}, {output}, {size}
    pub command: Vec<String>,
    /// the plugin's folder, where the command runs
    pub dir: Option<PathBuf>,
    pub report: HandlerReport,
}

/// Told whether each run of a handler worked (`None`) or why it failed, so a failing plugin is switched off like its other programs.
#[derive(Clone, Default)]
pub struct HandlerReport(pub Option<std::sync::Arc<dyn Fn(Option<&str>) + Send + Sync>>);

impl std::fmt::Debug for HandlerReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HandlerReport")
    }
}

#[derive(Default)]
pub struct ThumbResult {
    pub dims: Option<(i64, i64)>,
    /// aspect ratio of the generated thumbnail, for non-visual items (books, comics, PDFs, links) that carry no pixel dimensions of their own
    pub aspect: Option<f64>,
    pub palette: Vec<PaletteColor>,
    pub look: Option<crate::core::duplicates::fingerprints::Look>,
    pub has_thumb: bool,
    pub duration: Option<f64>,
    /// links: the page title, when the asset has no display name yet
    pub title: Option<String>,
    pub icc: Option<Vec<u8>>,
    /// videos: it is the frame the player opens with
    pub opening: bool,
}

/// The name an item's cached files go by. Uids are short ASCII codes, but they come from the library file, so anything else (a path, a separator) is replaced by its hash.
pub fn cache_key(uid: &str) -> std::borrow::Cow<'_, str> {
    if crate::core::model::uid_bytes(uid).is_some() {
        return uid.replace('-', "").to_ascii_lowercase().into();
    }
    if (2..=64).contains(&uid.len()) && uid.bytes().all(|b| b.is_ascii_alphanumeric()) {
        uid.into()
    } else {
        blake3::hash(uid.as_bytes()).to_hex()[..26].to_string().into()
    }
}

pub fn thumb_path(cache_dir: &Path, uid: &str, ver: i64) -> PathBuf {
    let key = cache_key(uid);
    cache_dir.join(&key[key.len() - 2..]).join(format!("{key}_{ver}.img"))
}

/// The files of `uid` in the cache or among the chosen pictures, with their versions. A chosen picture had none until each got a name of its own.
pub fn versions(dir: &Path, uid: &str) -> Vec<(Option<i64>, PathBuf)> {
    let key = cache_key(uid);
    let mine = |name: &str| if name.strip_suffix(".img") == Some(&*key) { Some(None) } else { version_of(name, &key).map(Some) };
    std::fs::read_dir(dir.join(&key[key.len() - 2..])).into_iter().flatten().flatten().filter_map(|f| Some((mine(f.file_name().to_str()?)?, f.path()))).collect()
}

/// Removes the asset's thumbnails from before `ver`: its version can go up more than once before the next thumbnail is written (a rescan, then a plugin turned on), so not only the one before it.
pub fn remove_older(cache_dir: &Path, uid: &str, ver: i64) {
    // a first thumbnail has none before it
    if ver > 0 {
        versions(cache_dir, uid).into_iter().filter(|(v, _)| v.is_some_and(|v| v < ver)).for_each(|(_, p)| drop(std::fs::remove_file(p)));
    }
}

/// Removes every version of `uid` from the cache or the chosen pictures.
pub fn remove_all(dir: &Path, uid: &str) {
    versions(dir, uid).into_iter().for_each(|(_, p)| drop(std::fs::remove_file(p)));
}

/// Empties the cache but for the files `stay`.
pub fn clear(cache_dir: &Path, stay: &std::collections::HashSet<PathBuf>) {
    if stay.is_empty() {
        let _ = std::fs::remove_dir_all(cache_dir);
        let _ = std::fs::create_dir_all(cache_dir);
        return;
    }
    for f in walkdir::WalkDir::new(cache_dir).into_iter().flatten().filter(|f| f.file_type().is_file() && !stay.contains(f.path())) {
        let _ = std::fs::remove_file(f.path());
    }
}

/// Where a picture chosen for `uid` is kept, under the version its thumbnail got with it: the row says which one stands, so a change that comes to nothing leaves the one before.
pub fn artwork_path(artwork_dir: &Path, uid: &str, ver: i64) -> PathBuf {
    thumb_path(artwork_dir, uid, ver)
}

/// The picture chosen for `uid` by what its row says of it (`artwork_ver`): 0 for none, null for the one without a version, if there is one. A restored backup may name one that was replaced since, for which the newest stands in.
pub fn artwork(artwork_dir: &Path, uid: &str, ver: Option<i64>) -> Option<PathBuf> {
    match ver {
        Some(0) => None,
        Some(ver) => Some(artwork_path(artwork_dir, uid, ver)).filter(|p| p.is_file()).or_else(|| versions(artwork_dir, uid).into_iter().max_by_key(|(v, _)| *v).map(|(_, p)| p)),
        None => {
            let key = cache_key(uid);
            Some(artwork_dir.join(&key[key.len() - 2..]).join(format!("{key}.img"))).filter(|p| p.is_file())
        }
    }
}

/// The thumbnail made from a chosen picture, written to `dest`.
pub fn from_artwork(chosen: &Path, dest: &Path) -> Result<ThumbResult, String> {
    let bytes = std::fs::read(chosen).map_err(|e| e.to_string())?;
    write_bytes(&bytes, dest)?;
    custom_thumbnail_from_bytes(&bytes).map(|t| ThumbResult { has_thumb: true, aspect: Some(t.aspect), palette: t.palette, look: Some(t.look), ..Default::default() })
}

/// Chosen pictures whose item or folder is gone or has another by now (`Db::artwork_versions`). Those written lately stay, as a restored backup may bring them back.
pub fn remove_stray_artwork(artwork_dir: &Path, current: &std::collections::HashMap<String, Option<i64>>, older_than: std::time::Duration) -> usize {
    let mut n = 0;
    for dir in std::fs::read_dir(artwork_dir).into_iter().flatten().flatten().filter(|d| d.file_name().len() == 2) {
        for f in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let stray = f.file_name().to_str().and_then(|name| name.strip_suffix(".img")).is_some_and(|name| {
                let key = name.split_once('_').map_or(name, |(key, _)| key);
                current.get(key).is_none_or(|ver| artwork(artwork_dir, key, *ver).is_some_and(|kept| kept != f.path()) || *ver == Some(0))
            });
            let old = f.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > older_than);
            if stray && old && std::fs::remove_file(f.path()).is_ok() {
                n += 1;
            }
        }
    }
    n
}

/// Thumbnails left behind by versions written before `remove_older` took every older one: each `<key>_<n>.img` whose asset is at a later version than `n`. `current` maps each asset's cache key to its version.
pub fn remove_old_versions(cache_dir: &Path, current: &std::collections::HashMap<String, i64>) -> usize {
    let mut n = 0;
    for dir in std::fs::read_dir(cache_dir).into_iter().flatten().flatten().filter(|d| d.file_name().len() == 2) {
        for f in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let Some(name) = f.file_name().to_str().map(str::to_string) else { continue };
            let Some((key, _)) = name.split_once('_') else { continue };
            let old = current.get(key).is_some_and(|ver| version_of(&name, key).is_some_and(|v| v < *ver));
            if old && std::fs::remove_file(f.path()).is_ok() {
                n += 1;
            }
        }
    }
    n
}

/// The version in a thumbnail's name, `<key>_<version>.img`, when it is the thumbnail of `key`.
fn version_of(name: &str, key: &str) -> Option<i64> {
    let digits = name.strip_prefix(key)?.strip_prefix('_')?.strip_suffix(".img")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Scaled previews of items and of archives' pages were once kept on disk as `<key>_*.img` in two-character folders; only files matching that pattern are removed.
pub fn remove_stored_previews(preview_dir: &Path) -> usize {
    let mut n = 0;
    for dir in std::fs::read_dir(preview_dir).into_iter().flatten().flatten().filter(|d| d.file_name().len() == 2 && d.file_name().to_str().is_some_and(|s| s.bytes().all(|b| b.is_ascii_alphanumeric()))) {
        for f in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            if f.path().is_file() && f.file_name().to_str().is_some_and(is_stored_preview_name) && std::fs::remove_file(f.path()).is_ok() {
                n += 1;
            }
        }
    }
    n
}

fn is_stored_preview_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".img") else { return false };
    let Some((key, rest)) = stem.split_once('_') else { return false };
    (2..=64).contains(&key.len()) && !rest.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric()) && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

// ------------------------------------------------------------------ decoding

fn encode_jpeg(out: &mut Vec<u8>, rgb: &[u8], w: u32, h: u32, quality: u8, icc: Option<Vec<u8>>, subsample: bool) -> Result<(), String> {
    // colour at half resolution for thumbnails: a quarter smaller than at full, at 512 px seen only side by side
    // the standard Huffman tables: fitted ones made a flat picture that the `image` crate reads back without its colour
    let mut enc = jpeg_encoder::Encoder::new(out, quality);
    if subsample {
        enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_2_0);
    }
    if let Some(p) = icc {
        let _ = enc.add_icc_profile(&p);
    }
    enc.encode(rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())
}

/// Encodes `img` as PNG when any pixel is transparent, else JPEG, preserving ICC; optionally extracts its palette.
pub(super) fn encode_image(img: &DynamicImage, quality: u8, icc: Option<Vec<u8>>, subsample: bool, need_palette: bool) -> Result<(Vec<u8>, Vec<PaletteColor>), String> {
    let mut out = Vec::new();
    let (w, h) = img.dimensions();
    if img.color().has_alpha() {
        let owned;
        let rgba = match img.as_rgba8() {
            Some(r) => r,
            None => {
                owned = img.to_rgba8();
                &owned
            }
        };
        if rgba.pixels().any(|p| p[3] < 250) {
            let mut enc = image::codecs::png::PngEncoder::new_with_quality(&mut out, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Adaptive);
            if let Some(p) = icc {
                let _ = enc.set_icc_profile(p);
            }
            enc.write_image(rgba.as_raw(), w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
        } else {
            let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
            for p in rgba.as_raw().chunks_exact(4) {
                rgb.extend_from_slice(&p[..3]);
            }
            encode_jpeg(&mut out, &rgb, w, h, quality, icc, subsample)?;
        }
        let pal = if need_palette { color::palette_from_rgba(rgba.as_raw()) } else { Vec::new() };
        return Ok((out, pal));
    }
    let owned;
    let rgb = match img.as_rgb8() {
        Some(r) => r,
        None => {
            owned = img.to_rgb8();
            &owned
        }
    };
    encode_jpeg(&mut out, rgb.as_raw(), w, h, quality, icc, subsample)?;
    let pal = if need_palette { color::palette_from_rgb(rgb.as_raw()) } else { Vec::new() };
    Ok((out, pal))
}

fn encode_and_palette(img: &DynamicImage, quality: u8, icc: Option<Vec<u8>>) -> Result<(Vec<u8>, Vec<PaletteColor>), String> {
    encode_image(img, quality, icc, true, true)
}

/// Writes a thumbnail file whole or not at all.
pub fn write_bytes(bytes: &[u8], dest: &Path) -> Result<(), String> {
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension(format!("{:016x}.tmp", fastrand::u64(..)));
    if let Err(e) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    if let Err(e) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

/// The long side of the thumbnail of a picture this shape.
fn long_side(w: u32, h: u32) -> u32 {
    let (long, short) = (w.max(h) as u64, w.min(h).max(1) as u64);
    (THUMBNAIL_SHORT_SIDE as u64 * long).div_ceil(short).clamp(THUMBNAIL_SIZE as u64, THUMBNAIL_LONGEST as u64) as u32
}

/// Build the thumbnail file for one asset and compute palette and look from it.
/// `link` is the asset's source URL for link items.
pub fn generate_with(src: &Path, ext: &str, kind: AssetKind, dest: &Path, handlers: &[ExternalHandler], tmp_dir: &Path, link: Option<&str>) -> Result<ThumbResult, String> {
    let decode = |max| decode_full(src, ext, kind, max, handlers, tmp_dir, link);
    let (mut img, mut res) = decode(THUMBNAIL_SIZE)?;
    let ((w, h), has) = (img.dimensions(), res.dims.map_or(u32::MAX, |(w, h)| w.max(h) as u32));
    // the shape shows only now: a long picture read too small is read again, but a link, which would be fetched again
    if (THUMBNAIL_SIZE..long_side(w, h).min(has)).contains(&w.max(h)) && kind != AssetKind::Link && link.is_none() {
        if let Ok(larger) = decode(long_side(w, h)) {
            (img, res) = larger;
        }
    }
    let max = long_side(img.width(), img.height());
    let thumb = crate::core::thumbs::previews::fit_fast(img, max);
    let (tw, th) = thumb.dimensions();
    if res.dims.is_none() && tw > 0 && th > 0 {
        res.aspect = Some(tw as f64 / th as f64);
    }
    let icc = res.icc.take();
    let (bytes, palette) = encode_and_palette(&thumb, THUMBNAIL_QUALITY, icc)?;
    write_bytes(&bytes, dest)?;
    res.palette = palette;
    res.look = Some(crate::core::duplicates::fingerprints::Look::of(&thumb));
    res.has_thumb = true;
    Ok(res)
}

pub fn generate(src: &Path, ext: &str, kind: AssetKind, dest: &Path, handlers: &[ExternalHandler], tmp_dir: &Path) -> Result<ThumbResult, String> {
    generate_with(src, ext, kind, dest, handlers, tmp_dir, None)
}

/// A picture chosen by the person as the thumbnail, sized and encoded.
#[derive(Clone)]
pub struct CustomThumb {
    pub bytes: Vec<u8>,
    pub aspect: f64,
    pub palette: Vec<PaletteColor>,
    pub look: crate::core::duplicates::fingerprints::Look,
}

pub fn custom_thumbnail(img: &DynamicImage) -> Result<CustomThumb, String> {
    custom_thumbnail_with_icc(img, None)
}

fn custom_thumbnail_with_icc(img: &DynamicImage, icc: Option<Vec<u8>>) -> Result<CustomThumb, String> {
    let (w, h) = img.dimensions();
    let max = long_side(w, h);
    let resized;
    let thumb = if w > max || h > max {
        resized = crate::core::thumbs::previews::fit_fast(img.clone(), max);
        &resized
    } else {
        img
    };
    let (tw, th) = thumb.dimensions();
    let (bytes, palette) = encode_and_palette(thumb, THUMBNAIL_QUALITY, icc)?;
    Ok(CustomThumb { bytes, aspect: tw as f64 / th.max(1) as f64, palette, look: crate::core::duplicates::fingerprints::Look::of(thumb) })
}

pub fn custom_thumbnail_from_path(src: &Path) -> Result<CustomThumb, String> {
    let (img, icc) = decode::decode_with_orientation_and_icc(src)?;
    custom_thumbnail_with_icc(&img, icc)
}

pub fn custom_thumbnail_from_bytes(bytes: &[u8]) -> Result<CustomThumb, String> {
    let (img, icc) = decode::decode_bytes_with_orientation(bytes)?;
    custom_thumbnail_with_icc(&img, icc)
}

/// `custom_thumbnail` written to `dest`. Returns its colours, look and aspect ratio.
pub fn write_custom_thumbnail(img: &DynamicImage, dest: &Path) -> Result<(Vec<PaletteColor>, crate::core::duplicates::fingerprints::Look, f64), String> {
    let t = custom_thumbnail(img)?;
    write_bytes(&t.bytes, dest)?;
    Ok((t.palette, t.look, t.aspect))
}

/// Removes the oldest files across `dirs`, but those that `stay`, until they fit in `max_bytes` together. Returns the size left.
pub fn enforce_cache_limit(dirs: &[&Path], max_bytes: u64, stay: &std::collections::HashSet<PathBuf>) -> u64 {
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = dirs
        .iter()
        .flat_map(|d| walkdir::WalkDir::new(d))
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            let md = e.metadata().ok()?;
            Some((md.modified().ok()?, md.len(), e.into_path()))
        })
        .collect();
    let total: u64 = files.iter().map(|f| f.1).sum();
    if total <= max_bytes {
        return total;
    }
    files.sort_by_key(|f| f.0);
    let mut cur = total;
    for (_, len, p) in files {
        if cur <= max_bytes {
            break;
        }
        if !stay.contains(&p) && std::fs::remove_file(&p).is_ok() {
            cur -= len;
        }
    }
    cur
}

pub mod log {
    pub fn warn(msg: &str) {
        crate::core::system::logging::log("warn", msg);
    }
}
