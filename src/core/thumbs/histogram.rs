//! 256-bin RGB and BT.709 luminance histograms for the Inspector, cached in memory as compact little-endian binary buffers.

use std::collections::VecDeque;
use std::sync::LazyLock;
use image::{DynamicImage, GenericImageView};

/// Packed binary layout (4100 bytes little-endian):
///   `[0..1024)`    luma[256] (u32 LE, summed alpha 0..255)
///   `[1024..2048)` red[256]  (u32 LE)
///   `[2048..3072)` green[256](u32 LE)
///   `[3072..4096)` blue[256] (u32 LE)
///   `[4096..4100)` total     (u32 LE, total summed alpha across sampled pixels)
pub const HISTOGRAM_BYTES: usize = 4 * 256 * 4 + 4;

const CACHE_CAP: usize = 256;
const SAMPLE_LONG: u32 = 512;

static CACHE: LazyLock<parking_lot::Mutex<VecDeque<(String, Vec<u8>)>>> = LazyLock::new(Default::default);

pub fn cached(key: &str) -> Option<Vec<u8>> {
    let mut c = CACHE.lock();
    let i = c.iter().position(|(k, _)| k == key)?;
    let hit = c.remove(i)?;
    let out = hit.1.clone();
    c.push_back(hit);
    Some(out)
}

pub fn store(key: String, bytes: Vec<u8>) {
    let mut c = CACHE.lock();
    if let Some(i) = c.iter().position(|(k, _)| *k == key) {
        c.remove(i);
    }
    c.push_back((key, bytes));
    while c.len() > CACHE_CAP {
        c.pop_front();
    }
}

pub fn from_image(img: &DynamicImage) -> Vec<u8> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let step = (w.max(h) / SAMPLE_LONG).max(1) as usize;
    let mut luma = [0u32; 256];
    let mut red = [0u32; 256];
    let mut green = [0u32; 256];
    let mut blue = [0u32; 256];
    let mut total = 0u64;

    if img.color().has_alpha() {
        let owned;
        let rgba = match img.as_rgba8() {
            Some(r) => r,
            None => {
                owned = img.to_rgba8();
                &owned
            }
        };
        let raw = rgba.as_raw();
        let (wu, hu) = (w as usize, h as usize);
        for y in (0..hu).step_by(step) {
            let row = y * wu;
            for x in (0..wu).step_by(step) {
                let o = (row + x) * 4;
                let a = raw[o + 3] as u32;
                if a == 0 {
                    continue;
                }
                let (r, g, b) = (raw[o] as usize, raw[o + 1] as usize, raw[o + 2] as usize);
                let l = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32).round() as usize;
                luma[l.min(255)] = luma[l.min(255)].saturating_add(a);
                red[r] = red[r].saturating_add(a);
                green[g] = green[g].saturating_add(a);
                blue[b] = blue[b].saturating_add(a);
                total += a as u64;
            }
        }
    } else {
        let owned;
        let rgb = match img.as_rgb8() {
            Some(r) => r,
            None => {
                owned = img.to_rgb8();
                &owned
            }
        };
        let raw = rgb.as_raw();
        let (wu, hu) = (w as usize, h as usize);
        for y in (0..hu).step_by(step) {
            let row = y * wu;
            for x in (0..wu).step_by(step) {
                let o = (row + x) * 3;
                let (r, g, b) = (raw[o] as usize, raw[o + 1] as usize, raw[o + 2] as usize);
                let l = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32).round() as usize;
                luma[l.min(255)] = luma[l.min(255)].saturating_add(255);
                red[r] = red[r].saturating_add(255);
                green[g] = green[g].saturating_add(255);
                blue[b] = blue[b].saturating_add(255);
                total += 255;
            }
        }
    }

    let mut out = Vec::with_capacity(HISTOGRAM_BYTES);
    for ch in [&luma, &red, &green, &blue] {
        for &v in ch {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out.extend_from_slice(&(total.min(u32::MAX as u64) as u32).to_le_bytes());
    out
}

pub fn from_encoded_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    let img = if bytes.starts_with(&[0xFF, 0xD8]) {
        crate::core::thumbs::previews::decode_jpeg_scaled_bytes(bytes, SAMPLE_LONG).or_else(|_| image::load_from_memory(bytes).map_err(|e| e.to_string())).ok()?
    } else {
        image::load_from_memory(bytes).ok()?
    };
    let out = from_image(&img);
    (!out.is_empty()).then_some(out)
}
