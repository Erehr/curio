//! Camera RAW files: cameras store a JPEG of the shot beside the sensor data, often in several sizes; the largest is shown.
//! The turn comes from the file's first IFD (TIFF-based formats, with ORF and RW2's own magic numbers), from CR3's `CMT1` block, or else from the JPEG's own EXIF (RAF, X3F).

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use image::metadata::Orientation;
use image::DynamicImage;

/// Larger files are not scanned for their preview.
const MAX_FILE: u64 = 512 << 20;
const MAX_MOOV: u64 = 16 << 20;
/// Canon's metadata box inside a CR3's `moov`.
const CANON_BOX: [u8; 16] = [0x85, 0xC0, 0xB6, 0x87, 0x82, 0x0F, 0x11, 0xE0, 0x81, 0x11, 0xF4, 0xCE, 0x46, 0x2B, 0x6A, 0x48];
/// Canon's preview container box at the top level of a CR3.
const CANON_PRVW_BOX: [u8; 16] = [0xEA, 0xF4, 0x2B, 0x5E, 0x1C, 0x98, 0x4B, 0x88, 0xB9, 0xFB, 0xB7, 0xDC, 0x40, 0x6E, 0x4D, 0x16];

pub fn handles(ext: &str) -> bool {
    crate::core::formats::image::RAW.contains(&ext)
}

pub fn preview(path: &Path, max: u32) -> Option<DynamicImage> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    if size < 16 || size > MAX_FILE {
        return None;
    }
    let mut head = [0u8; 16];
    file.read_exact(&mut head).ok()?;
    let (jpeg, turn) = match &head[..4] {
        b"II*\0" | b"MM\0*" | b"IIRO" | b"IIRS" | b"MMOR" | b"IIU\0" => {
            let (cand, turn) = tiff_preview(&mut file, size, &head);
            let jpeg = cand.and_then(|(off, len)| super::bytes_at(&mut file, off, len)).or_else(|| stream_largest_jpeg(&mut file, size));
            (jpeg?, turn)
        }
        _ if &head[4..8] == b"ftyp" => {
            let (cand, turn) = cr3_preview(&mut file, size);
            let jpeg = cand.or_else(|| stream_largest_jpeg(&mut file, size));
            (jpeg?, turn)
        }
        _ if &head[..15] == b"FUJIFILMCCD-RAW" => {
            let jpeg = raf_preview(&mut file, size).or_else(|| stream_largest_jpeg(&mut file, size));
            (jpeg?, None)
        }
        _ => (stream_largest_jpeg(&mut file, size)?, None),
    };
    if let Ok(img) = crate::core::thumbs::previews::decode_jpeg_scaled_bytes_with_turn(&jpeg, max, turn) {
        return Some(img);
    }
    let reader = image::ImageReader::with_format(std::io::Cursor::new(&jpeg), image::ImageFormat::Jpeg);
    let mut img = super::decoded(reader.into_decoder().ok()?, turn.is_none())?;
    if let Some(o) = turn {
        img.apply_orientation(o);
    }
    Some(img)
}

fn probe_jpeg_pixels(file: &mut File, size: u64, off: u64, len: u64) -> Option<u64> {
    if len < 32 || len > super::MAX_PICTURE || off.checked_add(len)? > size {
        return None;
    }
    file.seek(SeekFrom::Start(off)).ok()?;
    let mut buf = vec![0u8; (len.min(65_536)) as usize];
    file.read_exact(&mut buf).ok()?;
    if !buf.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return None;
    }
    frame_pixels(&buf)
}

fn raf_preview(file: &mut File, size: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(84)).ok()?;
    let mut b = [0u8; 8];
    file.read_exact(&mut b).ok()?;
    let off = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64;
    let len = u32::from_be_bytes([b[4], b[5], b[6], b[7]]) as u64;
    probe_jpeg_pixels(file, size, off, len)?;
    super::bytes_at(file, off, len)
}

fn tiff_preview(file: &mut File, size: u64, head: &[u8; 16]) -> (Option<(u64, u64)>, Option<Orientation>) {
    let big = &head[..2] == b"MM";
    let r16 = |b: &[u8], at: usize| -> Option<u16> {
        let s: [u8; 2] = b.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if big { u16::from_be_bytes(s) } else { u16::from_le_bytes(s) })
    };
    let r32 = |b: &[u8], at: usize| -> Option<u32> {
        let s: [u8; 4] = b.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if big { u32::from_be_bytes(s) } else { u32::from_le_bytes(s) })
    };
    let Some(first_ifd) = r32(head, 4).map(u64::from) else { return (None, None) };
    let mut stack = vec![(first_ifd, true)];
    let mut seen = HashSet::new();
    let mut best: Option<(u64, u64, u64)> = None;
    let mut orientation = None;
    while let Some((ifd, is_primary)) = stack.pop() {
        if ifd == 0 || ifd + 2 > size || seen.len() >= 64 || !seen.insert(ifd) {
            continue;
        }
        if file.seek(SeekFrom::Start(ifd)).is_err() {
            continue;
        }
        let mut cnt_b = [0u8; 2];
        if file.read_exact(&mut cnt_b).is_err() {
            continue;
        }
        let count = (r16(&cnt_b, 0).unwrap_or(0) as usize).min(512);
        let need = count * 12 + 4;
        if ifd + 2 + need as u64 > size {
            continue;
        }
        let mut entries = vec![0u8; need];
        if file.read_exact(&mut entries).is_err() {
            continue;
        }
        let (mut jpeg_off, mut jpeg_len) = (None, None);
        let (mut strip_off, mut strip_len, mut strip_count, mut compression) = (None, None, 0u32, None);
        let mut rw2_jpg = None;
        for n in 0..count {
            let e = n * 12;
            let (Some(tag), Some(ty), Some(cnt), Some(val)) = (r16(&entries, e), r16(&entries, e + 2), r32(&entries, e + 4), r32(&entries, e + 8)) else { continue };
            let val_u16 = || r16(&entries, e + 8);
            match tag {
                0x0112 if is_primary && ty == 3 => {
                    if let Some(o) = val_u16().filter(|o| (1..=8).contains(o)) {
                        orientation = Orientation::from_exif(o as u8);
                    }
                }
                0x0201 if cnt == 1 => jpeg_off = Some(val as u64),
                0x0202 if cnt == 1 => jpeg_len = Some(val as u64),
                0x0103 if cnt == 1 => compression = val_u16(),
                0x0111 if cnt == 1 => {
                    strip_off = Some(val as u64);
                    strip_count = 1;
                }
                0x0117 if cnt == 1 => strip_len = Some(val as u64),
                0x002E if cnt >= 128 => rw2_jpg = Some((val as u64, cnt as u64)),
                0x014A if cnt >= 1 => {
                    if cnt == 1 {
                        stack.push((val as u64, false));
                    } else {
                        let sub_n = (cnt as usize).min(16);
                        let sub_off = val as u64;
                        if sub_off + (sub_n * 4) as u64 <= size && file.seek(SeekFrom::Start(sub_off)).is_ok() {
                            let mut sb = vec![0u8; sub_n * 4];
                            if file.read_exact(&mut sb).is_ok() {
                                for i in 0..sub_n {
                                    if let Some(o) = r32(&sb, i * 4) {
                                        stack.push((o as u64, false));
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(next) = r32(&entries, count * 12).filter(|&n| n > 0) {
            stack.push((next as u64, false));
        }
        let mut consider = |off: u64, len: u64| {
            if let Some(px) = probe_jpeg_pixels(file, size, off, len) {
                if best.is_none_or(|(b, _, _)| px > b) {
                    best = Some((px, off, len));
                }
            }
        };
        if let (Some(off), Some(len)) = (jpeg_off, jpeg_len) {
            consider(off, len);
        }
        if strip_count == 1 && matches!(compression, Some(6 | 7) | None) {
            if let (Some(off), Some(len)) = (strip_off, strip_len) {
                consider(off, len);
            }
        }
        if let Some((off, len)) = rw2_jpg {
            consider(off, len);
        }
    }
    (best.map(|(_, off, len)| (off, len)), orientation)
}

fn cr3_preview(file: &mut File, size: u64) -> (Option<Vec<u8>>, Option<Orientation>) {
    let mut at = 0u64;
    let mut orientation = None;
    let mut best_loc: Option<(u64, u64, u64)> = None;
    let mut best_mem: Option<(u64, Vec<u8>)> = None;
    for _ in 0..256 {
        if at + 8 > size || file.seek(SeekFrom::Start(at)).is_err() {
            break;
        }
        let mut h = [0u8; 8];
        if file.read_exact(&mut h).is_err() {
            break;
        }
        let raw_size = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
        let kind = &h[4..8];
        let (body_start, end) = match raw_size {
            0 => (at + 8, size),
            1 => {
                let mut ext = [0u8; 8];
                if at + 16 > size || file.read_exact(&mut ext).is_err() {
                    break;
                }
                (at + 16, at.saturating_add(u64::from_be_bytes(ext)))
            }
            n => (at + 8, at.saturating_add(n)),
        };
        if end < body_start || end > size {
            break;
        }
        let body_len = end - body_start;
        if kind == b"moov" && body_len <= MAX_MOOV {
            if let Some(moov) = super::bytes_at(file, body_start, body_len) {
                if let Some(canon) = iso_boxes(&moov).find(|(k, b)| *k == b"uuid" && b.starts_with(&CANON_BOX)).map(|(_, b)| &b[16..]) {
                    if let Some(cmt1) = iso_boxes(canon).find(|(k, _)| *k == b"CMT1").map(|(_, b)| b) {
                        orientation = tiff_orientation(cmt1).and_then(|o| Orientation::from_exif(o as u8));
                    }
                    if let Some(thmb) = iso_boxes(canon).find(|(k, _)| *k == b"THMB").map(|(_, b)| b) {
                        if let Some(i) = super::position(thmb, &[0xFF, 0xD8, 0xFF]) {
                            let jpg = &thmb[i..];
                            if let Some(px) = frame_pixels(jpg) {
                                if best_mem.as_ref().is_none_or(|(b, _)| px > *b) {
                                    best_mem = Some((px, jpg.to_vec()));
                                }
                            }
                        }
                    }
                }
                for (off, len) in cr3_trak_samples(&moov) {
                    if let Some(px) = probe_jpeg_pixels(file, size, off, len) {
                        if best_loc.is_none_or(|(b, _, _)| px > b) {
                            best_loc = Some((px, off, len));
                        }
                    }
                }
            }
        } else if kind == b"uuid" && body_len >= 40 {
            let mut uuid = [0u8; 16];
            if file.seek(SeekFrom::Start(body_start)).is_ok() && file.read_exact(&mut uuid).is_ok() && uuid == CANON_PRVW_BOX {
                let mut sub = [0u8; 24];
                if file.read_exact(&mut sub).is_ok() && &sub[4..8] == b"PRVW" {
                    let jpg_len = u32::from_be_bytes([sub[20], sub[21], sub[22], sub[23]]) as u64;
                    let jpg_off = body_start + 16 + 24;
                    if let Some(px) = probe_jpeg_pixels(file, size, jpg_off, jpg_len) {
                        if best_loc.is_none_or(|(b, _, _)| px > b) {
                            best_loc = Some((px, jpg_off, jpg_len));
                        }
                    }
                }
            }
        }
        at = end;
    }
    let best = match (best_loc, best_mem) {
        (Some((p1, off, len)), Some((p2, mem))) => if p1 >= p2 { super::bytes_at(file, off, len).or(Some(mem)) } else { Some(mem) },
        (Some((_, off, len)), None) => super::bytes_at(file, off, len),
        (None, Some((_, mem))) => Some(mem),
        (None, None) => None,
    };
    (best, orientation)
}

fn cr3_trak_samples(moov: &[u8]) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    for (k, trak) in iso_boxes(moov) {
        if k != b"trak" {
            continue;
        }
        let Some((_, mdia)) = iso_boxes(trak).find(|(k, _)| *k == b"mdia") else { continue };
        let Some((_, minf)) = iso_boxes(mdia).find(|(k, _)| *k == b"minf") else { continue };
        let Some((_, stbl)) = iso_boxes(minf).find(|(k, _)| *k == b"stbl") else { continue };
        let mut off = None;
        let mut len = None;
        for (bk, body) in iso_boxes(stbl) {
            match bk {
                b"stco" if body.len() >= 12 => {
                    let count = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
                    if count >= 1 {
                        off = Some(u32::from_be_bytes([body[8], body[9], body[10], body[11]]) as u64);
                    }
                }
                b"co64" if body.len() >= 16 => {
                    let count = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
                    if count >= 1 {
                        off = Some(u64::from_be_bytes(body[8..16].try_into().unwrap_or_default()));
                    }
                }
                b"stsz" if body.len() >= 12 => {
                    let uniform = u32::from_be_bytes([body[4], body[5], body[6], body[7]]) as u64;
                    if uniform > 0 {
                        len = Some(uniform);
                    } else if body.len() >= 16 {
                        len = Some(u32::from_be_bytes([body[12], body[13], body[14], body[15]]) as u64);
                    }
                }
                _ => {}
            }
        }
        if let (Some(o), Some(l)) = (off, len) {
            out.push((o, l));
        }
    }
    out
}

/// Streaming fallback for RAW formats whose preview offset isn't in standard IFDs or CR3 boxes (e.g. X3F, MakerNote previews).
fn stream_largest_jpeg(file: &mut File, size: u64) -> Option<Vec<u8>> {
    const CHUNK: usize = 1 << 20;
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut best: Option<(u64, u64)> = None;
    let mut buf = vec![0u8; CHUNK + 2];
    let mut keep = 0usize;
    let mut base_off = 0u64;
    loop {
        let n = file.read(&mut buf[keep..keep + CHUNK]).ok()?;
        if n == 0 {
            break;
        }
        let filled = keep + n;
        let mut from = 0;
        while let Some(i) = super::position(&buf[from..filled], &[0xFF, 0xD8, 0xFF]) {
            let at = from + i;
            let file_off = base_off + at as u64;
            let avail = filled - at;
            let px = if avail >= 65_536 || file_off + avail as u64 >= size {
                frame_pixels(&buf[at..filled])
            } else {
                let pos = file.stream_position().ok()?;
                let p = probe_jpeg_pixels(file, size, file_off, (size - file_off).min(super::MAX_PICTURE));
                file.seek(SeekFrom::Start(pos)).ok()?;
                p
            };
            if let Some(px) = px {
                if best.is_none_or(|(b, _)| px > b) {
                    best = Some((px, file_off));
                }
            }
            from = at + 3;
        }
        keep = filled.min(2);
        buf.copy_within(filled - keep..filled, 0);
        base_off += (filled - keep) as u64;
    }
    let (_, off) = best?;
    let len = (size - off).min(super::MAX_PICTURE);
    super::bytes_at(file, off, len)
}

/// Width times height from a JPEG's frame header, read by walking its segments; only 8-bit baseline, extended and progressive frames count, as lossless ones hold sensor data.
fn frame_pixels(j: &[u8]) -> Option<u64> {
    let mut at = 2usize;
    for _ in 0..100 {
        if *j.get(at)? != 0xFF {
            return None;
        }
        let marker = *j.get(at + 1)?;
        if marker == 0xFF {
            at += 1;
            continue;
        }
        let len = u16::from_be_bytes([*j.get(at + 2)?, *j.get(at + 3)?]) as usize;
        match marker {
            0xC0 | 0xC1 | 0xC2 => {
                let precision = *j.get(at + 4)?;
                let h = u16::from_be_bytes([*j.get(at + 5)?, *j.get(at + 6)?]);
                let w = u16::from_be_bytes([*j.get(at + 7)?, *j.get(at + 8)?]);
                return (precision == 8 && w > 0 && h > 0).then(|| u64::from(w) * u64::from(h));
            }
            // other frame types (C4, C8 and CC are tables, not frames), or the data begins before any frame
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xD8..=0xDA => return None,
            _ if len >= 2 => at += 2 + len,
            _ => return None,
        }
    }
    None
}

/// Tag 0x0112 of a TIFF's first IFD; the magic number after the byte order isn't checked, as raw formats change it.
fn tiff_orientation(t: &[u8]) -> Option<u16> {
    let big = match t.get(..2)? {
        b"II" => false,
        b"MM" => true,
        _ => return None,
    };
    let u16_at = |at: usize| -> Option<u16> {
        let b = [*t.get(at)?, *t.get(at + 1)?];
        Some(if big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let b: [u8; 4] = t.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    };
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    (0..count.min(512)).find_map(|n| {
        let entry = ifd.checked_add(2 + n * 12)?;
        // SHORT, one value, stored in the entry
        (u16_at(entry)? == 0x0112 && u16_at(entry + 2)? == 3).then(|| u16_at(entry + 8)).flatten()
    }).filter(|o| (1..=8).contains(o))
}

/// Boxes of an ISO media file: type and contents.
fn iso_boxes(mut d: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let size = u32::from_be_bytes(d.get(..4)?.try_into().ok()?) as usize;
        let kind = d.get(4..8)?;
        let (start, end) = match size {
            0 => (8, d.len()),
            1 => (16, usize::try_from(u64::from_be_bytes(d.get(8..16)?.try_into().ok()?)).ok()?),
            n => (8, n),
        };
        if end < start || end > d.len() {
            return None;
        }
        let body = &d[start..end];
        d = &d[end..];
        Some((kind, body))
    })
}
