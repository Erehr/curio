//! Photoshop documents (PSD, PSB): the merged picture Photoshop saves after the layers, read straight from the file and shrunk while it is read, or the small JPEG among the image resources when the document was saved without a real one.
//! The merged picture is planar, one channel after another, each raw or PackBits rows; PSB widens the section lengths to 8 bytes and the row lengths to 4.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use image::{DynamicImage, RgbImage, RgbaImage};

const MAX_SIDE: u32 = 300_000;
/// Image resources larger than this are skipped, thumbnail and all.
const MAX_RESOURCES: u64 = 32 << 20;
/// The most pixels the shrunk picture may have; a larger document is shrunk further.
const MAX_OUT: u64 = 40 << 20;
const RESOURCE_VERSION: u16 = 1057;
const RESOURCE_THUMB: u16 = 1036;
/// Photoshop 4's thumbnail, its JPEG holding blue where red is.
const RESOURCE_THUMB_OLD: u16 = 1033;

struct Doc {
    psb: bool,
    channels: u16,
    width: u32,
    height: u32,
    depth: u16,
    mode: u16,
    palette: Option<Vec<u8>>,
    /// false when Photoshop saved a blank merged picture ("Maximize compatibility" off)
    real_merged: bool,
    thumb: Option<(u16, Vec<u8>)>,
    /// the first channel after the colors is the merged picture's transparency
    merged_alpha: bool,
}

/// The merged picture at about `max` pixels on its long side (never less), or the small thumbnail when the merged one is blank; `None` when neither is readable, so others may try.
pub fn preview(path: &Path, max: u32) -> Option<DynamicImage> {
    let mut f = BufReader::new(File::open(path).ok()?);
    let doc = read_doc(&mut f)?;
    if !doc.real_merged {
        return thumbnail_of(&doc);
    }
    // cells of at most a few thousand pixels a side keep the sums within 32 bits
    merged(&mut f, &doc, max.max(256))
}

/// The small JPEG thumbnail among the image resources.
pub fn thumbnail(path: &Path) -> Option<DynamicImage> {
    thumbnail_of(&read_doc(&mut BufReader::new(File::open(path).ok()?))?)
}

fn thumbnail_of(doc: &Doc) -> Option<DynamicImage> {
    let (id, data) = doc.thumb.as_ref()?;
    // format 1 is JPEG, after a 28-byte header of sizes
    if be32(data, 0)? != 1 {
        return None;
    }
    let img = super::picture(data.get(28..)?)?;
    if *id != RESOURCE_THUMB_OLD {
        return Some(img);
    }
    let mut rgb = img.to_rgb8();
    for p in rgb.pixels_mut() {
        p.0.swap(0, 2);
    }
    Some(DynamicImage::ImageRgb8(rgb))
}

fn read_doc(f: &mut BufReader<File>) -> Option<Doc> {
    let mut head = [0u8; 26];
    f.read_exact(&mut head).ok()?;
    if &head[..4] != b"8BPS" {
        return None;
    }
    let version = be16(&head, 4)?;
    let psb = match version {
        1 => false,
        2 => true,
        _ => return None,
    };
    let (channels, height, width, depth, mode) = (be16(&head, 12)?, be32(&head, 14)?, be32(&head, 18)?, be16(&head, 22)?, be16(&head, 24)?);
    if !(1..=56).contains(&channels) || width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return None;
    }
    // color mode data: the palette of an indexed picture
    let len = u64::from(read32(f)?);
    let palette = if mode == 2 && len == 768 {
        let mut p = vec![0; 768];
        f.read_exact(&mut p).ok()?;
        Some(p)
    } else {
        f.seek_relative(i64::try_from(len).ok()?).ok()?;
        None
    };
    // image resources
    let len = u64::from(read32(f)?);
    let (mut real_merged, mut thumb) = (true, None);
    if len <= MAX_RESOURCES {
        let mut res = vec![0; len as usize];
        f.read_exact(&mut res).ok()?;
        let mut i = 0usize;
        while i + 12 <= res.len() {
            let id = be16(&res, i + 4)?;
            // a Pascal name, its length byte included, padded to even
            let name = (usize::from(res[i + 6]) + 2) & !1;
            let at = i + 6 + name;
            let size = be32(&res, at)? as usize;
            let Some(data) = res.get(at + 4..(at + 4).checked_add(size)?) else { break };
            match id {
                RESOURCE_VERSION if data.len() > 4 => real_merged = data[4] != 0,
                RESOURCE_THUMB => thumb = Some((id, data.to_vec())),
                RESOURCE_THUMB_OLD if thumb.is_none() => thumb = Some((id, data.to_vec())),
                _ => {}
            }
            i = at + 4 + size + (size & 1);
        }
    } else {
        f.seek_relative(i64::try_from(len).ok()?).ok()?;
    }
    // layer and mask information: a negative layer count says the merged picture has transparency
    let len = if psb { read64(f)? } else { u64::from(read32(f)?) };
    let start = f.stream_position().ok()?;
    let wide = if psb { 8 } else { 4 };
    let mut merged_alpha = false;
    if len >= wide + 2 {
        let layers_len = if psb { read64(f)? } else { u64::from(read32(f)?) };
        if layers_len >= 2 {
            let mut c = [0u8; 2];
            f.read_exact(&mut c).ok()?;
            merged_alpha = i16::from_be_bytes(c) < 0;
        }
    }
    f.seek(SeekFrom::Start(start.checked_add(len)?)).ok()?;
    Some(Doc { psb, channels, width, height, depth, mode, palette, real_merged, thumb, merged_alpha })
}

fn merged(f: &mut BufReader<File>, doc: &Doc, max: u32) -> Option<DynamicImage> {
    let compression = read16(f)?;
    if compression > 1 || !matches!(doc.depth, 1 | 8 | 16) {
        return None;
    }
    // Bitmap, Grayscale, Indexed, RGB, CMYK, Duotone (drawn as its grey)
    let colors: u16 = match (doc.mode, doc.depth) {
        (0, 1) => 1,
        (1 | 8, 8 | 16) => 1,
        (2, 8) if doc.palette.is_some() => 1,
        (3, 8 | 16) => 3,
        (4, 8 | 16) => 4,
        _ => return None,
    };
    if doc.channels < colors {
        return None;
    }
    let alpha = doc.merged_alpha && matches!(doc.mode, 1 | 3 | 4 | 8) && doc.channels > colors;
    let planes = colors + u16::from(alpha);
    let (w, h) = (doc.width as usize, doc.height as usize);
    // whole steps, so the picture stays at least `max` on its long side
    let mut k = (doc.width.max(doc.height) / max).max(1) as usize;
    while (w.div_ceil(k) * h.div_ceil(k)) as u64 > MAX_OUT {
        k += 1;
    }
    let (ow, oh) = (w.div_ceil(k), h.div_ceil(k));
    let row_bytes = match doc.depth {
        1 => w.div_ceil(8),
        d => w * usize::from(d / 8),
    };
    // PackBits rows: every row's length first, for every channel
    let counts = if compression == 1 {
        let n = usize::from(planes) * h;
        let entry = if doc.psb { 4 } else { 2 };
        let mut table = vec![0u8; n * entry];
        f.read_exact(&mut table).ok()?;
        let rest = (usize::from(doc.channels - planes) * h * entry) as i64;
        f.seek_relative(rest).ok()?;
        let lens: Vec<usize> = table.chunks_exact(entry).map(|c| if entry == 4 { u32::from_be_bytes([c[0], c[1], c[2], c[3]]) as usize } else { usize::from(u16::from_be_bytes([c[0], c[1]])) }).collect();
        // PackBits grows a row by at most one byte in 128
        if lens.iter().any(|&l| l > row_bytes + row_bytes / 64 + 16) {
            return None;
        }
        Some(lens)
    } else {
        None
    };
    let mut out: Vec<Vec<u8>> = Vec::with_capacity(usize::from(planes));
    let mut row = vec![0u8; row_bytes];
    let mut packed = Vec::new();
    let mut sums = vec![0u32; ow];
    for p in 0..usize::from(planes) {
        let mut plane = vec![0u8; ow * oh];
        for y in 0..h {
            match &counts {
                Some(lens) => {
                    packed.resize(lens[p * h + y], 0);
                    f.read_exact(&mut packed).ok()?;
                    unpack(&packed, &mut row);
                }
                None => f.read_exact(&mut row).ok()?,
            }
            add_row(&row, doc.depth, w, k, &mut sums);
            if (y + 1) % k == 0 || y + 1 == h {
                let rows = (y % k + 1) as u32;
                let line = &mut plane[(y / k) * ow..(y / k + 1) * ow];
                for (ox, (s, o)) in sums.iter_mut().zip(line.iter_mut()).enumerate() {
                    let cols = k.min(w - ox * k) as u32;
                    *o = (*s / (rows * cols)) as u8;
                    *s = 0;
                }
            }
        }
        out.push(plane);
    }
    Some(compose(doc, &out, ow as u32, oh as u32, alpha))
}

/// Adds a row's samples, as 8 bits, into the sums of the `k`-wide cells they fall in.
fn add_row(row: &[u8], depth: u16, w: usize, k: usize, sums: &mut [u32]) {
    let (mut cell, mut left) = (0usize, k);
    for x in 0..w {
        let v = match depth {
            // bitmap: a set bit is black
            1 => (row[x / 8] & (0x80 >> (x % 8)) == 0) as u32 * 255,
            8 => u32::from(row[x]),
            _ => u32::from(row[x * 2]),
        };
        sums[cell] += v;
        left -= 1;
        if left == 0 {
            cell += 1;
            left = k;
        }
    }
}

/// PackBits into `dst`; a row that runs short is left with zeros.
fn unpack(src: &[u8], dst: &mut [u8]) {
    let (mut i, mut o) = (0usize, 0usize);
    while o < dst.len() && i < src.len() {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let len = (n as usize + 1).min(src.len() - i).min(dst.len() - o);
            dst[o..o + len].copy_from_slice(&src[i..i + len]);
            i += n as usize + 1;
            o += len;
        } else if n != -128 {
            let Some(&v) = src.get(i) else { break };
            i += 1;
            let len = ((1 - i32::from(n)) as usize).min(dst.len() - o);
            dst[o..o + len].fill(v);
            o += len;
        }
    }
    dst[o..].fill(0);
}

fn compose(doc: &Doc, planes: &[Vec<u8>], w: u32, h: u32, alpha: bool) -> DynamicImage {
    let n = (w * h) as usize;
    let mut rgb = vec![0u8; n * 3];
    for i in 0..n {
        let px = match doc.mode {
            2 => {
                let pal = doc.palette.as_deref().unwrap_or(&[]);
                let v = usize::from(planes[0][i]);
                [pal.get(v).copied().unwrap_or(0), pal.get(256 + v).copied().unwrap_or(0), pal.get(512 + v).copied().unwrap_or(0)]
            }
            3 => [planes[0][i], planes[1][i], planes[2][i]],
            // CMYK is kept as 255 minus the ink
            4 => {
                let k = u32::from(planes[3][i]);
                [0, 1, 2].map(|c| (u32::from(planes[c][i]) * k / 255) as u8)
            }
            _ => [planes[0][i]; 3],
        };
        rgb[i * 3..i * 3 + 3].copy_from_slice(&px);
    }
    if !alpha {
        return DynamicImage::ImageRgb8(RgbImage::from_raw(w, h, rgb).unwrap_or_default());
    }
    // Photoshop mattes a transparent document's colors with white, which leaves its clear pixels white; other programs write them as they are
    let a = &planes[planes.len() - 1];
    let matted = (0..n).filter(|&i| a[i] == 0).all(|i| rgb[i * 3..i * 3 + 3].iter().all(|&v| v >= 250));
    let mut rgba = Vec::with_capacity(n * 4);
    for i in 0..n {
        let al = u32::from(a[i]);
        for c in 0..3 {
            let v = u32::from(rgb[i * 3 + c]);
            rgba.push(match (matted, al) {
                (_, 0) => 0,
                (true, _) => 255u32.saturating_sub((255 - v) * 255 / al) as u8,
                (false, _) => v as u8,
            });
        }
        rgba.push(a[i]);
    }
    DynamicImage::ImageRgba8(RgbaImage::from_raw(w, h, rgba).unwrap_or_default())
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn read16(f: &mut impl Read) -> Option<u16> {
    let mut b = [0u8; 2];
    f.read_exact(&mut b).ok()?;
    Some(u16::from_be_bytes(b))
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
