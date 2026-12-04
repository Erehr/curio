//! GIMP images (XCF) keep no preview, so their visible layers are drawn together: normal mode, with opacity, offsets and masks, each layer shrunk while its tiles are read.
//! Other blend modes are drawn as normal. Pointers widen to 8 bytes from version 11; pixels run from 8-bit to 64-bit float, linear or not, in 64-pixel tiles kept raw, RLE or zlib.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use image::{DynamicImage, RgbaImage};

const MAGIC: &[u8] = b"gimp xcf ";
const TILE: usize = 64;
const MAX_SIDE: u32 = 300_000;
/// The most pixels of the drawn picture; a larger image is shrunk further.
const MAX_OUT: u64 = 8 << 20;
const MAX_LAYERS: usize = 4096;
/// Pixels read over all layers, as a bound on time.
const MAX_WORK: u64 = 4 << 30;
const MAX_PROP: u32 = 1 << 20;

const PROP_END: u32 = 0;
const PROP_COLORMAP: u32 = 1;
const PROP_FLOATING_SELECTION: u32 = 5;
const PROP_OPACITY: u32 = 6;
const PROP_VISIBLE: u32 = 8;
const PROP_APPLY_MASK: u32 = 11;
const PROP_OFFSETS: u32 = 15;
const PROP_COMPRESSION: u32 = 17;
const PROP_GROUP_ITEM: u32 = 29;
const PROP_ITEM_PATH: u32 = 30;
const PROP_FLOAT_OPACITY: u32 = 33;

#[derive(Clone, Copy)]
struct Precision {
    bytes: usize,
    float: bool,
    linear: bool,
}

struct Xcf {
    f: BufReader<File>,
    size: u64,
    wide: bool,
    precision: Precision,
    compression: u8,
    colormap: Vec<u8>,
}

#[derive(Default)]
struct Props {
    visible: bool,
    opacity: f32,
    offsets: (i64, i64),
    group: bool,
    depth: usize,
    apply_mask: bool,
    floating: bool,
}

struct Layer {
    width: usize,
    height: usize,
    /// 0 RGB, 1 RGBA, 2 grey, 3 grey and alpha, 4 indexed, 5 indexed and alpha
    kind: u32,
    props: Props,
    hierarchy: u64,
    mask: u64,
}

pub fn preview(path: &Path, max: u32) -> Option<DynamicImage> {
    let file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut f = BufReader::new(file);
    let mut head = [0u8; 14];
    f.read_exact(&mut head).ok()?;
    if &head[..9] != MAGIC || head[13] != 0 {
        return None;
    }
    let version: u32 = match &head[9..13] {
        b"file" => 0,
        [b'v', d @ ..] if d.iter().all(u8::is_ascii_digit) => std::str::from_utf8(d).ok()?.parse().ok()?,
        _ => return None,
    };
    let (width, height, _base) = (read32(&mut f)?, read32(&mut f)?, read32(&mut f)?);
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return None;
    }
    let precision = if version >= 4 { precision(version, read32(&mut f)?)? } else { Precision { bytes: 1, float: false, linear: false } };
    let mut x = Xcf { f, size, wide: version >= 11, precision, compression: 0, colormap: Vec::new() };
    // the image's own properties: compression and the indexed colors
    loop {
        let (kind, len) = (read32(&mut x.f)?, read32(&mut x.f)?);
        match kind {
            PROP_END => break,
            _ if len > MAX_PROP => return None,
            PROP_COMPRESSION => {
                x.compression = read_n(&mut x.f, len)?.first().copied()?;
            }
            // its length is often wrong: the count says it
            PROP_COLORMAP => {
                let n = read32(&mut x.f)?.min(256) as usize;
                x.colormap = vec![0; n * 3];
                x.f.read_exact(&mut x.colormap).ok()?;
            }
            _ => skip(&mut x.f, len)?,
        }
    }
    if x.compression > 2 {
        return None;
    }
    let mut pointers = Vec::new();
    loop {
        let p = x.ptr()?;
        if p == 0 {
            break;
        }
        if pointers.len() == MAX_LAYERS {
            return None;
        }
        pointers.push(p);
    }
    let mut layers = Vec::with_capacity(pointers.len());
    for p in pointers {
        layers.push(x.layer(p)?);
    }
    // whole steps, so the picture stays at least `max` on its long side
    let (w, h) = (width as usize, height as usize);
    let mut k = (width.max(height) / max.max(1)).max(1) as usize;
    while (w.div_ceil(k) * h.div_ceil(k)) as u64 > MAX_OUT {
        k += 1;
    }
    let (ow, oh) = (w.div_ceil(k), h.div_ceil(k));
    // premultiplied, bottom layer first
    let mut canvas = vec![[0f32; 4]; ow * oh];
    let mut cells: Vec<[f32; 4]> = Vec::new();
    let mut work = 0u64;
    // groups the layers below sit in, by depth: whether they show, and their opacity
    let mut shown: Vec<(bool, f32)> = Vec::new();
    let mut draw = Vec::new();
    for l in &layers {
        let d = l.props.depth.max(1);
        shown.truncate(d - 1);
        let (up_visible, up_opacity) = shown.last().copied().unwrap_or((true, 1.0));
        let visible = up_visible && l.props.visible && !l.props.floating;
        let opacity = up_opacity * l.props.opacity;
        if l.props.group {
            shown.push((visible, opacity));
        } else if visible && opacity > 0.0 {
            draw.push((l, opacity));
        }
    }
    for (l, opacity) in draw.into_iter().rev() {
        work += (l.width * l.height) as u64;
        if work > MAX_WORK {
            break;
        }
        x.draw(l, opacity, (w, h), k, ow, &mut cells, &mut canvas)?;
    }
    let mut out = Vec::with_capacity(ow * oh * 4);
    for c in &canvas {
        let a = c[3].clamp(0.0, 1.0);
        for v in &c[..3] {
            out.push(if a > 0.0 { (v / a * 255.0 + 0.5).clamp(0.0, 255.0) as u8 } else { 0 });
        }
        out.push((a * 255.0 + 0.5) as u8);
    }
    Some(DynamicImage::ImageRgba8(RgbaImage::from_raw(ow as u32, oh as u32, out)?))
}

fn precision(version: u32, code: u32) -> Option<Precision> {
    let p = |bytes, float, linear| Some(Precision { bytes, float, linear });
    match (version, code) {
        (4, 0) => p(1, false, false),
        (4, 1) => p(2, false, true),
        (4, 2) => p(4, false, true),
        (4, 3) => p(2, true, true),
        (4, 4) => p(4, true, true),
        (_, 100) => p(1, false, true),
        (_, 150) => p(1, false, false),
        (_, 200) => p(2, false, true),
        (_, 250) => p(2, false, false),
        (_, 300) => p(4, false, true),
        (_, 350) => p(4, false, false),
        (5 | 6, 400) => p(2, true, true),
        (5 | 6, 450) => p(2, true, false),
        (5 | 6, 500) => p(4, true, true),
        (5 | 6, 550) => p(4, true, false),
        (_, 500) => p(2, true, true),
        (_, 550) => p(2, true, false),
        (_, 600) => p(4, true, true),
        (_, 650) => p(4, true, false),
        (_, 700) => p(8, true, true),
        (_, 750) => p(8, true, false),
        _ => None,
    }
}

impl Xcf {
    fn ptr(&mut self) -> Option<u64> {
        let p = if self.wide { read64(&mut self.f)? } else { u64::from(read32(&mut self.f)?) };
        (p < self.size).then_some(p)
    }

    fn at(&mut self, p: u64) -> Option<()> {
        self.f.seek(SeekFrom::Start(p)).ok().map(|_| ())
    }

    fn layer(&mut self, p: u64) -> Option<Layer> {
        self.at(p)?;
        let (width, height, kind) = (read32(&mut self.f)? as usize, read32(&mut self.f)? as usize, read32(&mut self.f)?);
        if width > MAX_SIDE as usize || height > MAX_SIDE as usize || kind > 5 {
            return None;
        }
        let name = read32(&mut self.f)?;
        skip(&mut self.f, name)?;
        let props = self.props()?;
        let hierarchy = self.ptr()?;
        let mask = self.ptr()?;
        Some(Layer { width, height, kind, props, hierarchy, mask })
    }

    fn props(&mut self) -> Option<Props> {
        let mut p = Props { visible: true, opacity: 1.0, ..Default::default() };
        loop {
            let (kind, len) = (read32(&mut self.f)?, read32(&mut self.f)?);
            if kind == PROP_END {
                return Some(p);
            }
            if len > MAX_PROP {
                return None;
            }
            let b = read_n(&mut self.f, len)?;
            let int = |at| be32(&b, at);
            match kind {
                PROP_OPACITY => p.opacity = int(0)?.min(255) as f32 / 255.0,
                PROP_FLOAT_OPACITY => p.opacity = f32::from_bits(int(0)?).clamp(0.0, 1.0),
                PROP_VISIBLE => p.visible = int(0)? != 0,
                PROP_APPLY_MASK => p.apply_mask = int(0)? != 0,
                PROP_OFFSETS => p.offsets = (i64::from(int(0)? as i32), i64::from(int(4)? as i32)),
                PROP_FLOATING_SELECTION => p.floating = true,
                PROP_GROUP_ITEM => p.group = true,
                PROP_ITEM_PATH => p.depth = b.len() / 4,
                _ => {}
            }
        }
    }

    /// The first level of a drawable's pixels: its size in bytes a pixel, and where each tile starts.
    fn tiles(&mut self, hierarchy: u64, width: usize, height: usize) -> Option<(usize, Vec<u64>)> {
        self.at(hierarchy)?;
        let (hw, hh, bpp) = (read32(&mut self.f)? as usize, read32(&mut self.f)? as usize, read32(&mut self.f)? as usize);
        if hw != width || hh != height || bpp == 0 || bpp > 32 {
            return None;
        }
        let level = self.ptr()?;
        self.at(level)?;
        let (lw, lh) = (read32(&mut self.f)? as usize, read32(&mut self.f)? as usize);
        if lw != width || lh != height {
            return None;
        }
        let n = width.div_ceil(TILE) * height.div_ceil(TILE);
        let mut starts = Vec::with_capacity(n + 1);
        for _ in 0..n {
            let p = self.ptr()?;
            if p == 0 {
                return None;
            }
            starts.push(p);
        }
        // the end of the last tile, when the file gives it
        starts.push(self.ptr().unwrap_or(0));
        Some((bpp, starts))
    }

    /// A tile's pixels, interleaved, `bpp` bytes each.
    fn tile(&mut self, starts: &[u64], i: usize, pixels: usize, bpp: usize, out: &mut Vec<u8>) -> Option<()> {
        let need = pixels * bpp;
        let worst = need + need / 2 + 1024;
        let len = match starts[i + 1] {
            e if e > starts[i] => (e - starts[i]).min(worst as u64),
            _ => (worst as u64).min(self.size - starts[i]),
        };
        self.at(starts[i])?;
        let src = read_n(&mut self.f, len as u32)?;
        out.clear();
        match self.compression {
            0 => out.extend_from_slice(src.get(..need)?),
            1 => {
                out.resize(need, 0);
                rle(&src, out, pixels, bpp)?;
            }
            _ => {
                flate2::read::ZlibDecoder::new(&src[..]).take(need as u64).read_to_end(out).ok()?;
                if out.len() != need {
                    return None;
                }
            }
        }
        Some(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(&mut self, l: &Layer, opacity: f32, (w, h): (usize, usize), k: usize, ow: usize, cells: &mut Vec<[f32; 4]>, canvas: &mut [[f32; 4]]) -> Option<()> {
        let (x0, y0) = l.props.offsets;
        // the part of the layer on the canvas, in canvas pixels
        let (left, top) = (x0.max(0), y0.max(0));
        let (right, bottom) = ((x0 + l.width as i64).min(w as i64), (y0 + l.height as i64).min(h as i64));
        if left >= right || top >= bottom {
            return Some(());
        }
        let (cl, ct, cr, cb) = (left as usize / k, top as usize / k, (right as usize - 1) / k + 1, (bottom as usize - 1) / k + 1);
        let cw = cr - cl;
        cells.clear();
        cells.resize(cw * (cb - ct), [0.0; 4]);
        let channels = [3, 4, 1, 2, 1, 2][l.kind as usize];
        let (bpp, starts) = self.tiles(l.hierarchy, l.width, l.height)?;
        if bpp != channels * self.precision.bytes {
            return None;
        }
        let mask = match (l.props.apply_mask, l.mask) {
            (true, m) if m != 0 => self.mask_tiles(m, l.width, l.height),
            _ => None,
        };
        let (mut px, mut mpx) = (Vec::new(), Vec::new());
        let tiles_x = l.width.div_ceil(TILE);
        for (i, _) in starts.iter().enumerate().take(starts.len() - 1) {
            let (tx, ty) = ((i % tiles_x) * TILE, (i / tiles_x) * TILE);
            let (tw, th) = (TILE.min(l.width - tx), TILE.min(l.height - ty));
            // tiles wholly off the canvas are not read
            let (ax, ay) = (x0 + tx as i64, y0 + ty as i64);
            if ax >= right || ay >= bottom || ax + tw as i64 <= left || ay + th as i64 <= top {
                continue;
            }
            self.tile(&starts, i, tw * th, bpp, &mut px)?;
            let mask_bytes = match &mask {
                Some((mb, ms)) => self.tile(ms, i, tw * th, *mb, &mut mpx).map(|_| *mb),
                None => None,
            };
            for j in 0..tw * th {
                let (cx, cy) = (ax + (j % tw) as i64, ay + (j / tw) as i64);
                if cx < left || cy < top || cx >= right || cy >= bottom {
                    continue;
                }
                let s = &px[j * bpp..(j + 1) * bpp];
                let Some([r, g, b, mut a]) = self.pixel(l.kind, s) else { continue };
                if let Some(mb) = mask_bytes {
                    a *= self.sample(&mpx[j * mb..], false);
                }
                let cell = &mut cells[(cy as usize / k - ct) * cw + (cx as usize / k - cl)];
                cell[0] += r * a;
                cell[1] += g * a;
                cell[2] += b * a;
                cell[3] += a;
            }
        }
        // each cell's average over the canvas pixels it covers, laid over what is below
        for cy in ct..cb {
            let rows = k.min(h - cy * k) as f32;
            for cx in cl..cr {
                let n = rows * k.min(w - cx * k) as f32;
                let c = cells[(cy - ct) * cw + (cx - cl)];
                let a = c[3] / n * opacity;
                if a <= 0.0 {
                    continue;
                }
                let dst = &mut canvas[cy * ow + cx];
                for ch in 0..3 {
                    dst[ch] = c[ch] / n * opacity + dst[ch] * (1.0 - a);
                }
                dst[3] = a + dst[3] * (1.0 - a);
            }
        }
        Some(())
    }

    fn mask_tiles(&mut self, channel: u64, width: usize, height: usize) -> Option<(usize, Vec<u64>)> {
        self.at(channel)?;
        let (cw, ch) = (read32(&mut self.f)? as usize, read32(&mut self.f)? as usize);
        if cw != width || ch != height {
            return None;
        }
        let name = read32(&mut self.f)?;
        skip(&mut self.f, name)?;
        self.props()?;
        let hierarchy = self.ptr()?;
        let (bpp, starts) = self.tiles(hierarchy, width, height)?;
        (bpp == self.precision.bytes).then_some((bpp, starts))
    }

    /// A pixel as display colors and alpha, each 0 to 1; `None` for an indexed color the map lacks.
    fn pixel(&self, kind: u32, s: &[u8]) -> Option<[f32; 4]> {
        let n = self.precision.bytes;
        let c = |i: usize| self.sample(&s[i * n..], true);
        let a = |i: usize| self.sample(&s[i * n..], false);
        Some(match kind {
            0 => [c(0), c(1), c(2), 1.0],
            1 => [c(0), c(1), c(2), a(3)],
            2 => [c(0), c(0), c(0), 1.0],
            3 => [c(0), c(0), c(0), a(1)],
            _ => {
                let at = usize::from(s[0]) * 3;
                let m = self.colormap.get(at..at + 3)?;
                let alpha = if kind == 5 { a(1) } else { 1.0 };
                [f32::from(m[0]) / 255.0, f32::from(m[1]) / 255.0, f32::from(m[2]) / 255.0, alpha]
            }
        })
    }

    /// One sample, big-endian, 0 to 1; a linear color is brought to the display's curve, alpha never is.
    fn sample(&self, b: &[u8], color: bool) -> f32 {
        let p = self.precision;
        let v = match (p.bytes, p.float) {
            (1, _) => f32::from(b[0]) / 255.0,
            (2, false) => f32::from(u16::from_be_bytes([b[0], b[1]])) / 65535.0,
            (4, false) => (f64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])) / f64::from(u32::MAX)) as f32,
            (2, true) => half(u16::from_be_bytes([b[0], b[1]])),
            (4, true) => f32::from_be_bytes([b[0], b[1], b[2], b[3]]),
            _ => f64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32,
        };
        let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        if color && p.linear { srgb(v) } else { v }
    }
}

/// GIMP's RLE: each byte of a pixel is its own run of codes across the tile.
fn rle(src: &[u8], out: &mut [u8], pixels: usize, bpp: usize) -> Option<()> {
    let mut i = 0usize;
    for plane in 0..bpp {
        let mut o = 0usize;
        while o < pixels {
            let op = *src.get(i)?;
            i += 1;
            let (count, repeat) = match op {
                // a long run of copies, then of literals, counted in two bytes
                127 => (usize::from(*src.get(i)?) << 8 | usize::from(*src.get(i + 1)?), true),
                128 => (usize::from(*src.get(i)?) << 8 | usize::from(*src.get(i + 1)?), false),
                0..=126 => (usize::from(op) + 1, true),
                _ => (256 - usize::from(op), false),
            };
            if op == 127 || op == 128 {
                i += 2;
            }
            if count > pixels - o {
                return None;
            }
            if repeat {
                let v = *src.get(i)?;
                i += 1;
                for _ in 0..count {
                    out[o * bpp + plane] = v;
                    o += 1;
                }
            } else {
                for &v in src.get(i..i + count)? {
                    out[o * bpp + plane] = v;
                    o += 1;
                }
                i += count;
            }
        }
    }
    Some(())
}

fn srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn half(h: u16) -> f32 {
    let (sign, exp, frac) = (h >> 15, (h >> 10) & 0x1F, f32::from(h & 0x3FF));
    let v = match exp {
        0 => frac / 1024.0 * 2f32.powi(-14),
        31 => return 0.0,
        e => (1.0 + frac / 1024.0) * 2f32.powi(i32::from(e) - 15),
    };
    if sign == 1 { -v } else { v }
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn read32(f: &mut impl Read) -> Option<u32> {
    let mut b = [0u8; 4];
    f.read_exact(&mut b).ok()?;
    Some(u32::from_be_bytes(b))
}

fn read64(f: &mut impl Read) -> Option<u64> {
    let mut b = [0u8; 8];
    f.read_exact(&mut b).ok()?;
    Some(u64::from_be_bytes(b))
}

fn read_n(f: &mut impl Read, len: u32) -> Option<Vec<u8>> {
    let mut b = Vec::new();
    f.take(u64::from(len)).read_to_end(&mut b).ok()?;
    (b.len() == len as usize).then_some(b)
}

fn skip(f: &mut BufReader<File>, len: u32) -> Option<()> {
    f.seek_relative(i64::from(len)).ok()
}
