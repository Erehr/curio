//! CorelDRAW drawings: from version 14 a zip package with a preview entry (`packages`), before that a RIFF file whose top-level `DISP` chunk holds an uncompressed Windows bitmap without its file header.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use image::DynamicImage;

/// What leads a `DISP` chunk that holds a bitmap.
const DISP_BITMAP: [u8; 4] = [8, 0, 0, 0];
const INFO_LEN: usize = 40;
const FILE_HEADER_LEN: usize = 14;
const MAX_CHUNKS: usize = 4096;

pub fn preview(path: &Path) -> Option<DynamicImage> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut head = [0u8; 12];
    file.read_exact(&mut head).ok()?;
    if &head[..4] != b"RIFF" || !head[8..11].eq_ignore_ascii_case(b"cdr") {
        return None;
    }
    let mut at = 12u64;
    for _ in 0..MAX_CHUNKS {
        let chunk = super::bytes_at(&mut file, at, 8)?;
        let len = u64::from(super::u32_le(&chunk, 4)?);
        if &chunk[..4] == b"DISP" {
            return bitmap(&super::bytes_at(&mut file, at + 8, len)?);
        }
        // chunks are padded to an even length
        at = at.checked_add(8 + len + (len & 1))?;
        if at + 8 > size {
            return None;
        }
    }
    None
}

/// The chunk's bitmap with a file header in front, as the image crate reads BMP.
fn bitmap(disp: &[u8]) -> Option<DynamicImage> {
    if disp.get(..4)? != DISP_BITMAP {
        return None;
    }
    let dib = disp.get(4..)?;
    if super::u32_le(dib, 0)? as usize != INFO_LEN {
        return None;
    }
    let bits = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?) as usize;
    let compression = super::u32_le(dib, 16)?;
    let used = super::u32_le(dib, 32)? as usize;
    let colors = if bits <= 8 && used == 0 { 1 << bits } else { used };
    let masks = if compression == 3 { 12 } else { 0 };
    let pixels = FILE_HEADER_LEN + INFO_LEN + masks + colors.checked_mul(4)?;
    let total = FILE_HEADER_LEN + dib.len();
    let mut bmp = Vec::with_capacity(total);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&u32::try_from(total).ok()?.to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&u32::try_from(pixels).ok()?.to_le_bytes());
    bmp.extend_from_slice(dib);
    super::picture(&bmp)
}
