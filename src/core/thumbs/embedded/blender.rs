//! Blender keeps the thumbnail of a saved scene in a `TEST` block near the start of the file: width, height, then RGBA rows from the bottom.
//! Files saved compressed are gzip or, from Blender 3.0, zstd in frames one after another.

use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use image::{DynamicImage, RgbaImage};

/// The thumbnail comes before the scene data, so only the start of the file is needed.
const START: u64 = 16 << 20;
const MAX_SIDE: usize = 4096;

pub fn preview(path: &Path) -> Option<DynamicImage> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut magic = [0u8; 7];
    let n = file.read(&mut magic).ok()?;
    if n < 4 {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    if magic[..4] == [0x28, 0xB5, 0x2F, 0xFD] {
        let dec = ruzstd::decoding::StreamingDecoder::new(BufReader::new(file)).ok()?;
        return thumbnail_from_reader(ZstdFrames(Some(dec)).take(START));
    }
    if magic[..2] == [0x1F, 0x8B] {
        let dec = flate2::read::GzDecoder::new(BufReader::new(file)).take(START);
        return thumbnail_from_reader(dec);
    }
    if n < 7 || &magic != b"BLENDER" {
        return None;
    }
    thumbnail_from_reader(BufReader::new(file).take(START))
}

/// zstd frames read as one stream: the crate's decoder ends with its frame, and Blender writes many; the seek table's skippable frame at the end ends the stream.
struct ZstdFrames<R: Read>(Option<ruzstd::decoding::StreamingDecoder<R, ruzstd::decoding::FrameDecoder>>);

impl<R: Read> Read for ZstdFrames<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let Some(dec) = self.0.as_mut() else { return Ok(0) };
            let n = dec.read(buf)?;
            if n > 0 || buf.is_empty() {
                return Ok(n);
            }
            let source = self.0.take().map(|d| d.into_inner());
            self.0 = source.and_then(|s| ruzstd::decoding::StreamingDecoder::new(s).ok());
        }
    }
}

/// How blocks are laid out, from the file header.
struct Layout {
    first_block: usize,
    big_endian: bool,
    /// Where the block's length is, from the block's start, and its width in bytes.
    length_at: usize,
    length_size: usize,
    header_size: usize,
}

fn layout(d: &[u8]) -> Option<Layout> {
    let h = d.get(..12)?;
    if !h.starts_with(b"BLENDER") {
        return None;
    }
    if h[7].is_ascii_digit() {
        // "BLENDER17-01v0500": header size, file format 1: code, SDNA index, old address, length, count
        let size: usize = std::str::from_utf8(&h[7..9]).ok()?.parse().ok()?;
        return Some(Layout { first_block: size, big_endian: false, length_at: 16, length_size: 8, header_size: 32 });
    }
    // "BLENDER_v279": pointer size ('_' 4, '-' 8), byte order ('v' little, 'V' big): code, length, old address, SDNA index, count
    let ptr = match h[7] {
        b'_' => 4,
        b'-' => 8,
        _ => return None,
    };
    Some(Layout { first_block: 12, big_endian: h[8] == b'V', length_at: 4, length_size: 4, header_size: 16 + ptr })
}

fn skip_exact<R: Read>(r: &mut R, len: u64) -> Option<()> {
    if len == 0 {
        return Some(());
    }
    let skipped = std::io::copy(&mut r.take(len), &mut std::io::sink()).ok()?;
    (skipped == len).then_some(())
}

fn thumbnail_from_reader<R: Read>(mut r: R) -> Option<DynamicImage> {
    let mut head = [0u8; 12];
    r.read_exact(&mut head).ok()?;
    let l = layout(&head)?;
    if l.first_block < 12 || l.header_size > 32 {
        return None;
    }
    skip_exact(&mut r, (l.first_block - 12) as u64)?;
    let int = |buf: &[u8], at: usize, width: usize| -> Option<u64> {
        let b = buf.get(at..at.checked_add(width)?)?;
        let mut v = 0u64;
        for i in 0..width {
            let byte = if l.big_endian { b[i] } else { b[width - 1 - i] };
            v = v << 8 | u64::from(byte);
        }
        Some(v)
    };
    let mut hdr = [0u8; 32];
    for _ in 0..100_000 {
        r.read_exact(&mut hdr[..l.header_size]).ok()?;
        let code = &hdr[..4];
        let len = int(&hdr, l.length_at, l.length_size)?;
        match code {
            b"ENDB" => return None,
            b"TEST" => {
                if len < 8 || len > START {
                    return None;
                }
                let mut dims = [0u8; 8];
                r.read_exact(&mut dims).ok()?;
                let (w, h) = (int(&dims, 0, 4)? as usize, int(&dims, 4, 4)? as usize);
                if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
                    return None;
                }
                let px_len = w.checked_mul(h)?.checked_mul(4)?;
                if len < 8 + px_len as u64 {
                    return None;
                }
                let mut px = vec![0u8; px_len];
                r.read_exact(&mut px).ok()?;
                let mut img = RgbaImage::from_raw(w as u32, h as u32, px)?;
                image::imageops::flip_vertical_in_place(&mut img);
                return Some(DynamicImage::ImageRgba8(img));
            }
            _ => skip_exact(&mut r, len)?,
        }
    }
    None
}
