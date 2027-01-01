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

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use image::{DynamicImage, GenericImageView, ImageEncoder, RgbImage, RgbaImage};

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
    /// aspect ratio of the generated thumbnail, for non-visual items (books, comics, PDFs, links) that carry no pixel dimensions of their own, and for a video's `cover`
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
    /// videos: it is the cover the file carries
    pub cover: bool,
}

/// The name an item's cached files go by. Uids are short ASCII codes, but they come from the library file, so anything else (a path, a separator) is replaced by its hash.
pub fn cache_key(uid: &str) -> Cow<'_, str> {
    if crate::core::model::uid_bytes(uid).is_some() {
        return uid.replace('-', "").to_ascii_lowercase().into();
    }
    if (2..=64).contains(&uid.len()) && uid.bytes().all(|b| b.is_ascii_alphanumeric()) {
        uid.into()
    } else {
        blake3::hash(uid.as_bytes()).to_hex()[..26].to_string().into()
    }
}

/// What a thumbnail's name ends in, and what it ended in while they were JPEG and PNG. A picture chosen for an item keeps the latter, as versions up to 1.5 find it by no other name.
const WEBP: &str = "webp";
const OLD: &str = "img";

fn named(dir: &Path, uid: &str, ver: i64, ending: &str) -> PathBuf {
    let key = cache_key(uid);
    dir.join(&key[key.len() - 2..]).join(format!("{key}_{ver}.{ending}"))
}

/// Where version `ver` of a thumbnail is written.
pub fn thumb_path(cache_dir: &Path, uid: &str, ver: i64) -> PathBuf {
    named(cache_dir, uid, ver, WEBP)
}

/// Where it is now, under either name.
pub fn thumb_here(cache_dir: &Path, uid: &str, ver: i64) -> Option<PathBuf> {
    [WEBP, OLD].map(|ending| named(cache_dir, uid, ver, ending)).into_iter().find(|p| p.is_file())
}

/// Where a thumbnail made elsewhere is written, which may be by an earlier version.
pub fn thumb_path_of(cache_dir: &Path, uid: &str, ver: i64, bytes: &[u8]) -> PathBuf {
    named(cache_dir, uid, ver, if is_webp(bytes) { WEBP } else { OLD })
}

pub fn read_thumb(cache_dir: &Path, uid: &str, ver: i64) -> std::io::Result<Vec<u8>> {
    std::fs::read(thumb_path(cache_dir, uid, ver)).or_else(|_| std::fs::read(named(cache_dir, uid, ver, OLD)))
}

pub fn is_webp(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
}

/// Thumbnails that earlier versions wrote, by the item or folder and version they are of.
pub fn old_ones(cache_dir: &Path) -> Vec<(String, i64)> {
    let files = std::fs::read_dir(cache_dir).into_iter().flatten().flatten().filter(|d| d.file_name().len() == 2).flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten());
    files.filter_map(|f| f.file_name().to_str()?.strip_suffix(".img")?.split_once('_').and_then(|(key, ver)| Some((key.to_string(), ver.parse().ok()?)))).collect()
}

/// The files of `uid` in the cache or among the chosen pictures, with their versions. A chosen picture had none until each got a name of its own.
pub fn versions(dir: &Path, uid: &str) -> Vec<(Option<i64>, PathBuf)> {
    let key = cache_key(uid);
    let mine = |name: &str| if name.strip_suffix(".img") == Some(&*key) { Some(None) } else { version_of(name, &key).map(Some) };
    std::fs::read_dir(dir.join(&key[key.len() - 2..])).into_iter().flatten().flatten().filter_map(|f| Some((mine(f.file_name().to_str()?)?, f.path()))).collect()
}

/// Removes the asset's thumbnails that the one of `ver` takes the place of: its version can go up more than once before the next thumbnail is written (a rescan, then a plugin turned on), so not only the one before it.
pub fn remove_older(cache_dir: &Path, uid: &str, ver: i64) {
    // a first thumbnail has none before it
    if ver > 0 {
        let old = named(cache_dir, uid, ver, OLD);
        versions(cache_dir, uid).into_iter().filter(|(v, p)| v.is_some_and(|v| v < ver) || *p == old).for_each(|(_, p)| drop(std::fs::remove_file(p)));
    }
}

/// Removes a thumbnail that an earlier version wrote.
pub fn remove_old(cache_dir: &Path, uid: &str, ver: i64) {
    let _ = std::fs::remove_file(named(cache_dir, uid, ver, OLD));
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
    named(artwork_dir, uid, ver, OLD)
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

/// The aspect ratio of an encoded thumbnail or chosen picture, by its header alone.
pub fn aspect_of_bytes(bytes: &[u8]) -> Option<f64> {
    aspect_read(std::io::Cursor::new(bytes))
}

pub fn aspect_of_file(path: &Path) -> Option<f64> {
    aspect_read(std::io::BufReader::new(std::fs::File::open(path).ok()?))
}

fn aspect_read(from: impl std::io::BufRead + std::io::Seek) -> Option<f64> {
    let (w, h) = image::ImageReader::new(from).with_guessed_format().ok()?.into_dimensions().ok()?;
    (w > 0 && h > 0).then(|| w as f64 / h as f64)
}

/// The thumbnail made from a chosen picture, written to `dest`.
pub fn from_artwork(chosen: &Path, dest: &Path) -> Result<ThumbResult, String> {
    let bytes = std::fs::read(chosen).map_err(|e| e.to_string())?;
    let t = custom_thumbnail_from_bytes(&bytes)?;
    write_bytes(if is_webp(&bytes) { &bytes } else { &t.bytes }, dest)?;
    Ok(ThumbResult { has_thumb: true, aspect: Some(t.aspect), palette: t.palette, look: Some(t.look), ..Default::default() })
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

/// Thumbnails left behind by versions written before `remove_older` took every older one: each `<key>_<n>` whose asset is at a later version than `n`. `current` maps each asset's cache key to its version.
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

/// The version in a thumbnail's name, `<key>_<version>.webp`, or `.img` in earlier versions, when it is the thumbnail of `key`.
fn version_of(name: &str, key: &str) -> Option<i64> {
    let digits = name.strip_prefix(key)?.strip_prefix('_')?.rsplit_once('.').filter(|(_, ending)| [WEBP, OLD].contains(ending))?.0;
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

// ------------------------------------------------------------------ encoding

/// What a picture is written with: no alpha where nothing shows through.
enum Pixels<'a> {
    Opaque(Cow<'a, RgbImage>),
    Transparent(Cow<'a, RgbaImage>),
}

impl Pixels<'_> {
    fn of(img: &DynamicImage) -> Pixels<'_> {
        if !img.color().has_alpha() {
            return Pixels::Opaque(img.as_rgb8().map_or_else(|| Cow::Owned(img.to_rgb8()), Cow::Borrowed));
        }
        let rgba = img.as_rgba8().map_or_else(|| Cow::Owned(img.to_rgba8()), Cow::Borrowed);
        if rgba.pixels().any(|p| p[3] < 250) { Pixels::Transparent(rgba) } else { Pixels::Opaque(Cow::Owned(img.to_rgb8())) }
    }
}

/// Encodes a viewer preview, as PNG when any pixel is transparent, else as JPEG, preserving ICC.
pub(super) fn encode_preview(img: &DynamicImage, quality: u8, icc: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let (w, h) = img.dimensions();
    match Pixels::of(img) {
        Pixels::Transparent(rgba) => {
            let mut enc = image::codecs::png::PngEncoder::new_with_quality(&mut out, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Adaptive);
            if let Some(p) = icc {
                let _ = enc.set_icc_profile(p);
            }
            enc.write_image(rgba.as_raw(), w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
        }
        Pixels::Opaque(rgb) => {
            // the standard Huffman tables: fitted ones made a flat picture that the `image` crate reads back without its colour
            let mut enc = jpeg_encoder::Encoder::new(&mut out, quality);
            enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_2_0);
            if let Some(p) = icc {
                let _ = enc.add_icc_profile(&p);
            }
            enc.encode(rgb.as_raw(), w as u16, h as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
        }
    }
    Ok(out)
}

/// The slower methods save a few percent for three times the time.
const METHOD: i32 = 2;
/// Pictures with no more pixels or colours than this are written without loss: WebP otherwise halves the resolution of colour, which blurs pixel art and icons, and such are smaller this way.
const SMALL: u32 = 128 * 128;
const FEW_COLORS: usize = 256;

/// Encodes a thumbnail as WebP, preserving ICC, and extracts its palette.
fn encode_thumb(img: &DynamicImage, icc: Option<&[u8]>) -> Result<(Vec<u8>, Vec<PaletteColor>), String> {
    let (w, h) = img.dimensions();
    let pixels = Pixels::of(img);
    let (enc, few, palette) = match &pixels {
        Pixels::Opaque(p) => (webp::Encoder::from_rgb(p.as_raw(), w, h), has_few_colors(p.pixels()), color::palette_from_rgb(p.as_raw())),
        Pixels::Transparent(p) => (webp::Encoder::from_rgba(p.as_raw(), w, h), has_few_colors(p.pixels()), color::palette_from_rgba(p.as_raw())),
    };
    let mut config = webp::WebPConfig::new().map_err(|()| "WebP isn't available")?;
    config.method = METHOD;
    if few || w * h <= SMALL {
        config.lossless = 1;
    } else {
        config.quality = THUMBNAIL_QUALITY;
    }
    let out = enc.encode_advanced(&config).map_err(|e| format!("The thumbnail can't be written as WebP: {e:?}"))?;
    let out = match icc {
        Some(icc) if !icc.is_empty() => with_icc(&out, icc, w, h, matches!(pixels, Pixels::Transparent(_))),
        _ => out.to_vec(),
    };
    Ok((out, palette))
}

fn has_few_colors<P: Copy + Eq + std::hash::Hash>(pixels: impl Iterator<Item = P>) -> bool {
    let (mut seen, mut last) = (std::collections::HashSet::new(), None);
    for p in pixels {
        if last != Some(p) && seen.insert(p) && seen.len() > FEW_COLORS {
            return false;
        }
        last = Some(p);
    }
    true
}

/// A WebP file with this color profile: libwebp's encoder writes none.
fn with_icc(webp: &[u8], icc: &[u8], w: u32, h: u32, alpha: bool) -> Vec<u8> {
    const HEAD: usize = 12;
    const EXTENDED: usize = 18;
    let mut out = webp[..HEAD].to_vec();
    let rest = if webp[HEAD..].starts_with(b"VP8X") {
        out.extend_from_slice(&webp[HEAD..HEAD + EXTENDED]);
        &webp[HEAD + EXTENDED..]
    } else {
        out.extend_from_slice(b"VP8X\x0a\0\0\0");
        out.extend_from_slice(&[if alpha { 0x10 } else { 0 }, 0, 0, 0]);
        out.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
        out.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
        &webp[HEAD..]
    };
    out[HEAD + 8] |= 0x20;
    out.extend_from_slice(b"ICCP");
    out.extend_from_slice(&(icc.len() as u32).to_le_bytes());
    out.extend_from_slice(icc);
    if icc.len() % 2 == 1 {
        out.push(0);
    }
    out.extend_from_slice(rest);
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    out
}

/// Writes a thumbnail again as WebP from the one there is.
pub fn rewrite(old: &[u8], dest: &Path) -> Result<(), String> {
    let (img, icc) = decode::decode_bytes_with_orientation(old)?;
    write_bytes(&encode_thumb(&img, icc.as_deref())?.0, dest)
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
    if (res.dims.is_none() || res.cover) && tw > 0 && th > 0 {
        res.aspect = Some(tw as f64 / th as f64);
    }
    let (bytes, palette) = encode_thumb(&thumb, res.icc.take().as_deref())?;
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
    let (bytes, palette) = encode_thumb(thumb, icc.as_deref())?;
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
