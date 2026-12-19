//! Camera RAW preview policy, full sensor decoding via `rawler` and luminance-CDF tone-curve matching against the camera's embedded JPEG preview.

use std::path::Path;
use image::{DynamicImage, GenericImageView, GrayImage, RgbImage};
use parking_lot::{Condvar, Mutex};
use rawler::imgop::develop::{Intermediate, RawDevelop};

/// Per-request RAW display policy (never stored in global decoder state).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RawPreviewMode {
    /// Camera's embedded JPEG preview (instant; falls back to decoded RAW if absent or tiny).
    #[default]
    Embedded,
    /// Full sensor decode with luminance-CDF tone-curve matching against the embedded camera JPEG.
    Matched,
    /// Full sensor decode with neutral linear-to-sRGB gamma and as-shot white balance.
    Decoded,
}

impl RawPreviewMode {
    pub fn parse(s: Option<&str>) -> Self {
        match s.map(str::trim) {
            Some("matched") => Self::Matched,
            Some("decoded") => Self::Decoded,
            _ => Self::Embedded,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Embedded => "embedded",
            Self::Matched => "matched",
            Self::Decoded => "decoded",
        }
    }
}

pub struct RawRendered {
    pub img: DynamicImage,
    /// Which source actually produced `img`: `"embedded"`, `"matched"`, or `"decoded"`.
    pub source: &'static str,
}

const MAX_RAW_SIDE: usize = 32_768;
const MAX_RAW_PIXELS: usize = 256_000_000;
/// Embedded previews smaller than this on their long edge are treated as tiny thumbnails for full viewer display.
const MIN_EMBEDDED_VIEWER_LONG: u32 = 480;

/// Who wants a RAW: the viewer, which someone is looking at, or a thumbnail, which waits for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    Viewer,
    Thumbnail,
}

/// Developing a sensor takes hundreds of megabytes for a moment, so one is developed at a time however many workers ask.
struct Gate {
    busy: bool,
    viewers: usize,
}

static GATE: (Mutex<Gate>, Condvar) = (Mutex::new(Gate { busy: false, viewers: 0 }), Condvar::new());

struct Turn;

impl Turn {
    fn take(who: For) -> Turn {
        let (gate, freed) = &GATE;
        let mut g = gate.lock();
        if who == For::Viewer {
            g.viewers += 1;
            while g.busy {
                freed.wait(&mut g);
            }
            g.viewers -= 1;
        } else {
            while g.busy || g.viewers > 0 {
                freed.wait(&mut g);
            }
        }
        g.busy = true;
        Turn
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        GATE.0.lock().busy = false;
        GATE.1.notify_all();
    }
}

pub fn decode_raw(path: &Path, max: u32, mode: RawPreviewMode, who: For) -> Result<RawRendered, String> {
    if mode == RawPreviewMode::Embedded {
        if let Some(img) = crate::core::thumbs::embedded::raw::preview(path, max) {
            let (w, h) = img.dimensions();
            if max < 1024 || w.max(h) >= MIN_EMBEDDED_VIEWER_LONG {
                return Ok(RawRendered { img, source: "embedded" });
            }
            // Tiny thumbnail embedded inside RAW: try full decode, keeping the tiny preview only if decoding fails.
            if let Ok(full) = develop_raw(path, RawPreviewMode::Matched, who) {
                return Ok(full);
            }
            return Ok(RawRendered { img, source: "embedded" });
        }
        return develop_raw(path, RawPreviewMode::Matched, who);
    }
    match develop_raw(path, mode, who) {
        Ok(r) => Ok(r),
        Err(err) => {
            if let Some(img) = crate::core::thumbs::embedded::raw::preview(path, max) {
                return Ok(RawRendered { img, source: "embedded" });
            }
            Err(err)
        }
    }
}

fn develop_raw(path: &Path, mode: RawPreviewMode, who: For) -> Result<RawRendered, String> {
    // first, so it is given back after everything below is freed
    let _turn = Turn::take(who);
    let raw = rawler::decode_file(path).map_err(|e| format!("RAW decode failed: {e}"))?;
    if raw.width == 0 || raw.height == 0 || raw.width > MAX_RAW_SIDE || raw.height > MAX_RAW_SIDE || raw.width.saturating_mul(raw.height) > MAX_RAW_PIXELS {
        return Err("RAW dimensions exceed limit".into());
    }
    let orientation = image::metadata::Orientation::from_exif(raw.orientation.to_u16() as u8);
    let developed = RawDevelop::default().develop_intermediate(&raw).map_err(|e| format!("RAW develop failed: {e}"))?;

    let ref_embedded = if mode == RawPreviewMode::Matched {
        crate::core::thumbs::embedded::raw::preview(path, 512)
    } else {
        None
    };

    let (mut img, matched) = match developed {
        Intermediate::Monochrome(pix) => {
            let mut luma_lut = None;
            if let Some(ref emb) = ref_embedded {
                let raw_hist = mono_luma_hist(&pix.data, pix.width, pix.height);
                if let Some(ref_hist) = reference_luma_hist(emb, pix.width, pix.height, orientation) {
                    luma_lut = build_cdf_lut(&raw_hist, &ref_hist);
                }
            }
            let out: Vec<u8> = if let Some(lut) = &luma_lut {
                pix.data.iter().map(|&v| (sample_lut(lut, v.clamp(0.0, 1.0)) * 255.0).round().clamp(0.0, 255.0) as u8).collect()
            } else {
                pix.data.iter().map(|&v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect()
            };
            let gray = GrayImage::from_raw(pix.width as u32, pix.height as u32, out).ok_or("RAW monochrome buffer")?;
            (DynamicImage::ImageLuma8(gray), luma_lut.is_some())
        }
        Intermediate::ThreeColor(pix) => {
            let mut luma_lut = None;
            if let Some(ref emb) = ref_embedded {
                let raw_hist = rgb_luma_hist(&pix.data, pix.width, pix.height);
                if let Some(ref_hist) = reference_luma_hist(emb, pix.width, pix.height, orientation) {
                    luma_lut = build_cdf_lut(&raw_hist, &ref_hist);
                }
            }
            let mut out = Vec::with_capacity(pix.data.len() * 3);
            if let Some(lut) = &luma_lut {
                for &[r, g, b] in &pix.data {
                    let (r, g, b) = apply_luma_lut(r, g, b, lut);
                    out.push((r * 255.0).round().clamp(0.0, 255.0) as u8);
                    out.push((g * 255.0).round().clamp(0.0, 255.0) as u8);
                    out.push((b * 255.0).round().clamp(0.0, 255.0) as u8);
                }
            } else {
                for &[r, g, b] in &pix.data {
                    out.push((r.clamp(0.0, 1.0) * 255.0).round() as u8);
                    out.push((g.clamp(0.0, 1.0) * 255.0).round() as u8);
                    out.push((b.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            }
            let rgb = RgbImage::from_raw(pix.width as u32, pix.height as u32, out).ok_or("RAW RGB buffer")?;
            (DynamicImage::ImageRgb8(rgb), luma_lut.is_some())
        }
        Intermediate::FourColor(pix) => {
            let mut luma_lut = None;
            if let Some(ref emb) = ref_embedded {
                let raw_hist = rgba_luma_hist(&pix.data, pix.width, pix.height);
                if let Some(ref_hist) = reference_luma_hist(emb, pix.width, pix.height, orientation) {
                    luma_lut = build_cdf_lut(&raw_hist, &ref_hist);
                }
            }
            let mut out = Vec::with_capacity(pix.data.len() * 3);
            if let Some(lut) = &luma_lut {
                for &[r, g, b, _] in &pix.data {
                    let (r, g, b) = apply_luma_lut(r, g, b, lut);
                    out.push((r * 255.0).round().clamp(0.0, 255.0) as u8);
                    out.push((g * 255.0).round().clamp(0.0, 255.0) as u8);
                    out.push((b * 255.0).round().clamp(0.0, 255.0) as u8);
                }
            } else {
                for &[r, g, b, _] in &pix.data {
                    out.push((r.clamp(0.0, 1.0) * 255.0).round() as u8);
                    out.push((g.clamp(0.0, 1.0) * 255.0).round() as u8);
                    out.push((b.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            }
            let rgb = RgbImage::from_raw(pix.width as u32, pix.height as u32, out).ok_or("RAW 4ch buffer")?;
            (DynamicImage::ImageRgb8(rgb), luma_lut.is_some())
        }
    };

    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Ok(RawRendered { img, source: if matched { "matched" } else { "decoded" } })
}

#[inline]
fn bt709_luma(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn sample_stride(w: usize, h: usize) -> usize {
    let long = w.max(h);
    (long / 384).max(1)
}

fn mono_luma_hist(data: &[f32], w: usize, h: usize) -> [u64; 256] {
    let mut hist = [0u64; 256];
    let step = sample_stride(w, h);
    for y in (0..h).step_by(step) {
        let row = &data[y * w..(y + 1) * w];
        for x in (0..w).step_by(step) {
            let bin = (row[x].clamp(0.0, 1.0) * 255.0).round() as usize;
            hist[bin.min(255)] += 1;
        }
    }
    hist
}

fn rgb_luma_hist(data: &[[f32; 3]], w: usize, h: usize) -> [u64; 256] {
    let mut hist = [0u64; 256];
    let step = sample_stride(w, h);
    for y in (0..h).step_by(step) {
        let row = &data[y * w..(y + 1) * w];
        for x in (0..w).step_by(step) {
            let [r, g, b] = row[x];
            let luma = bt709_luma(r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
            let bin = (luma * 255.0).round() as usize;
            hist[bin.min(255)] += 1;
        }
    }
    hist
}

fn rgba_luma_hist(data: &[[f32; 4]], w: usize, h: usize) -> [u64; 256] {
    let mut hist = [0u64; 256];
    let step = sample_stride(w, h);
    for y in (0..h).step_by(step) {
        let row = &data[y * w..(y + 1) * w];
        for x in (0..w).step_by(step) {
            let [r, g, b, _] = row[x];
            let luma = bt709_luma(r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
            let bin = (luma * 255.0).round() as usize;
            hist[bin.min(255)] += 1;
        }
    }
    hist
}

/// Luminance histogram of the camera's embedded JPEG preview, trimming pure-black letterbox bars some cameras (e.g. Sony ARW 4:3 thumbnails) add around 3:2/16:9 shots.
fn reference_luma_hist(emb: &DynamicImage, raw_w: usize, raw_h: usize, orientation: Option<image::metadata::Orientation>) -> Option<[u64; 256]> {
    let rgb = emb.to_rgb8();
    let (ew, eh) = (rgb.width() as usize, rgb.height() as usize);
    if ew < 32 || eh < 32 {
        return None;
    }
    let swapped = matches!(
        orientation,
        Some(image::metadata::Orientation::Rotate90 | image::metadata::Orientation::Rotate270 | image::metadata::Orientation::Rotate90FlipH | image::metadata::Orientation::Rotate270FlipH)
    );
    let (ow, oh) = if swapped { (raw_h, raw_w) } else { (raw_w, raw_h) };
    let row_is_black = |y: usize| -> bool {
        let mut bright = 0usize;
        for x in (0..ew).step_by((ew / 32).max(1)) {
            let p = rgb.get_pixel(x as u32, y as u32).0;
            if p[0] > 6 || p[1] > 6 || p[2] > 6 {
                bright += 1;
            }
        }
        bright == 0
    };
    let mut top = 0usize;
    let mut bottom = eh;
    let max_trim = eh / 4;
    while top < max_trim && row_is_black(top) {
        top += 1;
    }
    while bottom > eh - max_trim && bottom > top + 32 && row_is_black(bottom - 1) {
        bottom -= 1;
    }
    let active_h = bottom - top;
    // Skip matching only when the embedded preview represents a heavily cropped/incompatible aspect ratio.
    let raw_ratio = ow as f64 / oh.max(1) as f64;
    let emb_ratio = ew as f64 / active_h.max(1) as f64;
    if (emb_ratio / raw_ratio - 1.0).abs() > 0.22 {
        return None;
    }
    let mut hist = [0u64; 256];
    for y in top..bottom {
        for x in 0..ew {
            let p = rgb.get_pixel(x as u32, y as u32).0;
            let luma = (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32).round() as usize;
            hist[luma.min(255)] += 1;
        }
    }
    Some(hist)
}

/// Builds a smooth, monotonic, slope-bounded luminance transfer LUT (normalized `0..=1`) mapping decoded RAW luminance CDF onto the camera's embedded JPEG luminance CDF.
fn build_cdf_lut(raw_hist: &[u64; 256], ref_hist: &[u64; 256]) -> Option<[f32; 256]> {
    let raw_total: u64 = raw_hist.iter().sum();
    let ref_total: u64 = ref_hist.iter().sum();
    if raw_total < 256 || ref_total < 256 {
        return None;
    }
    let mut cdf_raw = [0.0f64; 256];
    let mut cdf_ref = [0.0f64; 256];
    let (mut acc_raw, mut acc_ref) = (0u64, 0u64);
    for i in 0..256 {
        acc_raw += raw_hist[i];
        acc_ref += ref_hist[i];
        cdf_raw[i] = acc_raw as f64 / raw_total as f64;
        cdf_ref[i] = acc_ref as f64 / ref_total as f64;
    }

    // Exact monotonic quantile mapping with linear sub-bin interpolation.
    let mut raw_lut = [0.0f32; 256];
    let mut j = 0usize;
    for i in 0..256 {
        let p = cdf_raw[i];
        while j < 255 && cdf_ref[j] < p {
            j += 1;
        }
        let mapped = if j == 0 {
            0.0
        } else {
            let lo = cdf_ref[j - 1];
            let hi = cdf_ref[j];
            let frac = if hi > lo + 1e-9 { ((p - lo) / (hi - lo)).clamp(0.0, 1.0) } else { 0.0 };
            (j - 1) as f64 + frac
        };
        raw_lut[i] = (mapped / 255.0) as f32;
    }

    // Clamp excessive shadow lift and local slope so dark noise isn't amplified and flat regions don't posterize.
    let mut bounded = raw_lut;
    const MIN_STEP: f32 = 0.25 / 255.0;
    const MAX_STEP: f32 = 3.0 / 255.0;
    bounded[0] = bounded[0].min(12.0 / 255.0);
    for i in 1..256 {
        let lo = bounded[i - 1] + MIN_STEP;
        let hi = bounded[i - 1] + MAX_STEP;
        // Softly blend toward the slope-clamped curve, also capping absolute shadow gain at 3.5x.
        let x = i as f32 / 255.0;
        let max_gain = (x * 3.5 + 0.04).min(1.0);
        bounded[i] = bounded[i].min(max_gain).clamp(lo, hi).min(1.0);
    }

    // Gaussian-smooth the LUT (radius 5, sigma 2.2) to remove stair-stepping from quantized JPEG histograms.
    let mut smooth = [0.0f32; 256];
    for i in 0..256 {
        let mut sum = 0.0f32;
        let mut wsum = 0.0f32;
        for d in -5isize..=5 {
            let k = (i as isize + d).clamp(0, 255) as usize;
            let w = (-(d * d) as f32 / (2.0 * 2.2 * 2.2)).exp();
            sum += bounded[k] * w;
            wsum += w;
        }
        smooth[i] = (sum / wsum).clamp(0.0, 1.0);
    }
    smooth[0] = bounded[0];
    smooth[255] = bounded[255].max(smooth[254]);
    for i in 1..256 {
        if smooth[i] < smooth[i - 1] {
            smooth[i] = smooth[i - 1];
        }
    }
    Some(smooth)
}

#[inline]
fn sample_lut(lut: &[f32; 256], y: f32) -> f32 {
    let pos = (y.clamp(0.0, 1.0) * 255.0).clamp(0.0, 255.0);
    let i0 = pos.floor() as usize;
    let i1 = (i0 + 1).min(255);
    let t = pos - i0 as f32;
    lut[i0] + (lut[i1] - lut[i0]) * t
}

/// Applies the luminance transfer LUT while preserving chroma ratios and smoothly rolling off saturated highlights instead of clipping channels into hue shifts.
#[inline]
fn apply_luma_lut(r: f32, g: f32, b: f32, lut: &[f32; 256]) -> (f32, f32, f32) {
    let (r, g, b) = (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
    let y = bt709_luma(r, g, b);
    let y_out = sample_lut(lut, y);
    if y <= 1e-5 {
        return (y_out, y_out, y_out);
    }
    let scale = (y_out / y).min(4.0);
    let (mut nr, mut ng, mut nb) = (r * scale, g * scale, b * scale);
    let peak = nr.max(ng).max(nb);
    if peak > 1.0 && peak > y_out + 1e-5 {
        // Compress chroma toward target luminance so clipped highlights desaturate naturally rather than turning magenta/yellow.
        let keep = ((1.0 - y_out) / (peak - y_out)).clamp(0.0, 1.0);
        nr = y_out + (nr - y_out) * keep;
        ng = y_out + (ng - y_out) * keep;
        nb = y_out + (nb - y_out) * keep;
    }
    (nr.clamp(0.0, 1.0), ng.clamp(0.0, 1.0), nb.clamp(0.0, 1.0))
}
