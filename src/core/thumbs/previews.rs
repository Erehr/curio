//! The viewer's previews: decoded at the size asked, kept in memory, a few at a time.

use std::path::Path;
use std::sync::LazyLock;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageEncoder};
use crate::core::model::AssetKind;
use crate::core::thumbs::decode::{decode_bytes_with_orientation, decode_full};
use crate::core::thumbs::ExternalHandler;

/// The viewer's previews made lately, by item, version and size, so zooming back or stepping to the item before doesn't decode its file again. Memory only: nothing of a preview is written to disk.
const PREVIEW_MEMORY_BYTES: usize = 192 << 20;

#[derive(Default)]
struct PreviewMemory {
    held: std::collections::VecDeque<(String, std::sync::Arc<Vec<u8>>)>,
    bytes: usize,
}

static PREVIEW_MEMORY: LazyLock<parking_lot::Mutex<PreviewMemory>> = LazyLock::new(Default::default);

fn remembered(key: &str) -> Option<std::sync::Arc<Vec<u8>>> {
    let mut m = PREVIEW_MEMORY.lock();
    let i = m.held.iter().position(|(k, _)| k == key)?;
    let hit = m.held.remove(i)?;
    let bytes = hit.1.clone();
    m.held.push_back(hit);
    Some(bytes)
}

fn remember(key: String, bytes: std::sync::Arc<Vec<u8>>) {
    let mut m = PREVIEW_MEMORY.lock();
    // two requests that missed at once both make it; it is held once
    if let Some(i) = m.held.iter().position(|(k, _)| *k == key) {
        if let Some((_, old)) = m.held.remove(i) {
            m.bytes -= old.len();
        }
    }
    m.bytes += bytes.len();
    m.held.push_back((key, bytes));
    while m.bytes > PREVIEW_MEMORY_BYTES && m.held.len() > 1 {
        if let Some((_, old)) = m.held.pop_front() {
            m.bytes -= old.len();
        }
    }
}

/// A picture scaled to `max` on its long edge for the viewer, made when asked for: JPEG, or PNG when see-through. `key` names the item's version.
pub fn preview(key: &str, src: &Path, ext: &str, kind: AssetKind, max: u32, handlers: &[ExternalHandler], tmp_dir: &Path) -> Result<std::sync::Arc<Vec<u8>>, String> {
    let key = format!("{key}_{max}");
    if let Some(b) = remembered(&key) {
        return Ok(b);
    }
    let _slot = preview_slot();
    // the same preview may have been finished while waiting for a slot
    if let Some(b) = remembered(&key) {
        return Ok(b);
    }
    let by_plugin = handlers.iter().any(|h| h.exts.iter().any(|e| e == ext));
    let (img, icc) = if !by_plugin && crate::core::formats::image::scalable_decode(ext) {
        match decode_jpeg_scaled_full(src, max) {
            Ok(d) => (d.img, d.icc),
            Err(_) => decode_full(src, ext, kind, max, handlers, tmp_dir, None).map(|(i, r)| (i, r.icc))?,
        }
    } else {
        decode_full(src, ext, kind, max, handlers, tmp_dir, None).map(|(i, r)| (i, r.icc))?
    };
    let bytes = std::sync::Arc::new(encode_preview(fit_fast(img, max), PREVIEW_JPEG_QUALITY, if by_plugin { None } else { icc })?);
    remember(key, bytes.clone());
    Ok(bytes)
}

/// A picture held in memory (an archive's page) at `max` on its long edge, as JPEG or, with transparency, PNG. `key` names the page of the item's version; `load` runs only when the page isn't among the previews made lately.
pub fn bytes_preview(key: &str, load: impl FnOnce() -> Result<Vec<u8>, String>, max: u32) -> Result<std::sync::Arc<Vec<u8>>, String> {
    let key = format!("{key}_{max}");
    if let Some(b) = remembered(&key) {
        return Ok(b);
    }
    let _slot = preview_slot();
    if let Some(b) = remembered(&key) {
        return Ok(b);
    }
    let bytes = load()?;
    let (img, icc) = if bytes.starts_with(&[0xFF, 0xD8]) {
        match decode_jpeg_scaled_bytes_full(&bytes, max) {
            Ok(d) => (d.img, d.icc),
            Err(_) => decode_bytes_with_orientation(&bytes).map_err(|e| format!("Not a picture Curio reads: {e}"))?,
        }
    } else {
        decode_bytes_with_orientation(&bytes).map_err(|e| format!("Not a picture Curio reads: {e}"))?
    };
    let out = std::sync::Arc::new(encode_preview(fit_fast(img, max), PREVIEW_JPEG_QUALITY, icc)?);
    remember(key, out.clone());
    Ok(out)
}

/// How many previews may be decoded at once, so stepping quickly through very large images can't
/// use up the machine.
const PREVIEW_SLOTS: u32 = 3;

const PREVIEW_JPEG_QUALITY: u8 = 90;

static PREVIEW_GATE: (std::sync::Mutex<u32>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());

struct PreviewSlot;

fn preview_slot() -> PreviewSlot {
    let (m, cv) = &PREVIEW_GATE;
    let mut n = m.lock().unwrap_or_else(|p| p.into_inner());
    while *n >= PREVIEW_SLOTS {
        n = cv.wait(n).unwrap_or_else(|p| p.into_inner());
    }
    *n += 1;
    PreviewSlot
}

impl Drop for PreviewSlot {
    fn drop(&mut self) {
        let (m, cv) = &PREVIEW_GATE;
        *m.lock().unwrap_or_else(|p| p.into_inner()) -= 1;
        cv.notify_one();
    }
}

const JPEG_MAX_SIDE: u32 = 32_768;
const JPEG_MAX_PIXELS: u64 = 256_000_000;

pub(super) struct DecodedJpeg {
    pub img: DynamicImage,
    pub dims: Option<(i64, i64)>,
    pub icc: Option<Vec<u8>>,
}

/// A JPEG read at the smallest of 1/1, 1/2, 1/4 or 1/8 size that still covers `max`: a 7000 x 5000
/// photo meant for a 1400 px window costs a quarter of the full decode or less.
pub fn decode_jpeg_scaled(src: &Path, max: u32) -> Result<DynamicImage, String> {
    decode_jpeg_scaled_full(src, max).map(|d| d.img)
}

pub(super) fn decode_jpeg_scaled_full(src: &Path, max: u32) -> Result<DecodedJpeg, String> {
    let reader = std::fs::File::open(src).map(std::io::BufReader::new).map_err(|e| e.to_string())?;
    jpeg_scaled(reader, max, None)
}

/// The same for a JPEG held in memory, such as an archive's page.
pub fn decode_jpeg_scaled_bytes(bytes: &[u8], max: u32) -> Result<DynamicImage, String> {
    decode_jpeg_scaled_bytes_full(bytes, max).map(|d| d.img)
}

pub(super) fn decode_jpeg_scaled_bytes_full(bytes: &[u8], max: u32) -> Result<DecodedJpeg, String> {
    jpeg_scaled(std::io::Cursor::new(bytes), max, None)
}

pub(super) fn decode_jpeg_scaled_bytes_with_turn(bytes: &[u8], max: u32, turn: Option<image::metadata::Orientation>) -> Result<DynamicImage, String> {
    jpeg_scaled(std::io::Cursor::new(bytes), max, turn).map(|d| d.img)
}

fn jpeg_scaled<R: std::io::BufRead + std::io::Seek>(mut reader: R, max: u32, forced_turn: Option<image::metadata::Orientation>) -> Result<DecodedJpeg, String> {
    use image::metadata::Orientation;
    use jpeg_decoder::{Decoder, PixelFormat};
    let (turn, icc) = match forced_turn {
        Some(t) => (t, None),
        None => {
            let meta = image::ImageReader::new(&mut reader)
                .with_guessed_format()
                .ok()
                .and_then(|r| r.into_decoder().ok())
                .map(|mut d| (d.orientation().unwrap_or(Orientation::NoTransforms), d.icc_profile().ok().flatten().filter(|p| !p.is_empty())))
                .unwrap_or((Orientation::NoTransforms, None));
            reader.seek(std::io::SeekFrom::Start(0)).map_err(|e| e.to_string())?;
            meta
        }
    };
    let mut d = Decoder::new(reader);
    d.read_info().map_err(|e| e.to_string())?;
    let info = d.info().ok_or("no JPEG header")?;
    let (orig_w, orig_h) = (info.width as u32, info.height as u32);
    if orig_w == 0 || orig_h == 0 || orig_w > JPEG_MAX_SIDE || orig_h > JPEG_MAX_SIDE || orig_w as u64 * orig_h as u64 > JPEG_MAX_PIXELS {
        return Err("JPEG dimensions exceed limit".into());
    }
    let long = orig_w.max(orig_h);
    let (tw, th) = if long > max { ((orig_w as u64 * max as u64 / long as u64).max(1) as u32, (orig_h as u64 * max as u64 / long as u64).max(1) as u32) } else { (orig_w, orig_h) };
    d.scale(tw as u16, th as u16).map_err(|e| e.to_string())?;
    let px = d.decode().map_err(|e| e.to_string())?;
    let info = d.info().ok_or("no JPEG header")?;
    let (w, h) = (info.width as u32, info.height as u32);
    let mut img = match info.pixel_format {
        PixelFormat::RGB24 => image::RgbImage::from_raw(w, h, px).map(DynamicImage::ImageRgb8),
        PixelFormat::L8 => image::GrayImage::from_raw(w, h, px).map(DynamicImage::ImageLuma8),
        // CMYK and 16-bit files take the ordinary route
        _ => None,
    }
    .ok_or("unsupported JPEG pixel format")?;
    img.apply_orientation(turn);
    let swapped = matches!(turn, Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH);
    let dims = if swapped { Some((orig_h as i64, orig_w as i64)) } else { Some((orig_w as i64, orig_h as i64)) };
    Ok(DecodedJpeg { img, dims, icc })
}

thread_local! {
    static RESIZER: std::cell::RefCell<fast_image_resize::Resizer> = std::cell::RefCell::new(fast_image_resize::Resizer::new());
}

/// Shrink to `max` on the long edge with SIMD resampling; transparent pixels are handled properly.
pub fn fit_fast(img: DynamicImage, max: u32) -> DynamicImage {
    use fast_image_resize as fr;
    let (w, h) = img.dimensions();
    if w <= max && h <= max {
        return img;
    }
    let s = max as f64 / w.max(h) as f64;
    let (tw, th) = (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1));
    let alpha = img.color().has_alpha();
    let (buf, pt) = if alpha { (img.into_rgba8().into_raw(), fr::PixelType::U8x4) } else { (img.into_rgb8().into_raw(), fr::PixelType::U8x3) };
    let Ok(from) = fr::images::Image::from_vec_u8(w, h, buf, pt) else { return DynamicImage::new_rgb8(tw, th) };
    let mut to = fr::images::Image::new(tw, th, pt);
    let opts = fr::ResizeOptions::new().resize_alg(fr::ResizeAlg::Convolution(fr::FilterType::CatmullRom));
    let resized = RESIZER.with(|r| r.borrow_mut().resize(&from, &mut to, &opts));
    if resized.is_err() {
        let src = if alpha { image::RgbaImage::from_raw(w, h, from.into_vec()).map(DynamicImage::ImageRgba8) } else { image::RgbImage::from_raw(w, h, from.into_vec()).map(DynamicImage::ImageRgb8) };
        return src.map(|i| i.resize(max, max, image::imageops::FilterType::Triangle)).unwrap_or_else(|| DynamicImage::new_rgb8(tw, th));
    }
    let raw = to.into_vec();
    let out = if alpha { image::RgbaImage::from_raw(tw, th, raw).map(DynamicImage::ImageRgba8) } else { image::RgbImage::from_raw(tw, th, raw).map(DynamicImage::ImageRgb8) };
    out.unwrap_or_else(|| DynamicImage::new_rgb8(tw, th))
}

fn encode_jpeg_rgb(out: &mut Vec<u8>, rgb: &[u8], w: u32, h: u32, quality: u8, icc: Option<Vec<u8>>) -> Result<(), String> {
    let mut enc = jpeg_encoder::Encoder::new(out, quality);
    if let Some(p) = icc {
        let _ = enc.add_icc_profile(&p);
    }
    enc.encode(rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())
}

/// JPEG unless something is actually see-through.
fn encode_preview(img: DynamicImage, quality: u8, icc: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let (w, h) = img.dimensions();
    if img.color().has_alpha() {
        let rgba = img.into_rgba8();
        if rgba.pixels().any(|p| p[3] < 250) {
            let mut enc = image::codecs::png::PngEncoder::new_with_quality(&mut out, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Adaptive);
            if let Some(p) = icc {
                let _ = enc.set_icc_profile(p);
            }
            enc.write_image(rgba.as_raw(), w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
            return Ok(out);
        }
        let rgb = DynamicImage::ImageRgba8(rgba).into_rgb8();
        encode_jpeg_rgb(&mut out, rgb.as_raw(), w, h, quality, icc)?;
        return Ok(out);
    }
    let rgb = img.into_rgb8();
    encode_jpeg_rgb(&mut out, rgb.as_raw(), w, h, quality, icc)?;
    Ok(out)
}
