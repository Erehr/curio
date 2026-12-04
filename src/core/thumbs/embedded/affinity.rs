//! Affinity documents (Designer, Photo, Publisher and the unified app): the header gives the offset of a `Thmb` record holding Affinity's own PNG render, at most 512 pixels on the long side.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use image::DynamicImage;

const MAGIC: &[u8] = b"\x00\xffKA";
const RECORD: &[u8] = b"\xff\xff\xff\xffThmb";
/// The record's fields before the PNG.
const RECORD_LEN: u64 = 29;
const HEADER_LEN: u64 = 72;

pub fn preview(path: &Path) -> Option<DynamicImage> {
    let mut file = File::open(path).ok()?;
    let mut head = [0u8; 32];
    file.read_exact(&mut head).ok()?;
    // bytes 8..16 are "nsrP#Inf" in documents; libraries and other variants keep no thumbnail
    if !head.starts_with(MAGIC) || &head[8..16] != b"nsrP#Inf" {
        return None;
    }
    let offset = u64::from_le_bytes(head[24..32].try_into().ok()?);
    if offset < HEADER_LEN {
        return None;
    }
    let record = super::bytes_at(&mut file, offset, RECORD_LEN)?;
    if !record.starts_with(RECORD) {
        return None;
    }
    let size = u64::from(super::u32_le(&record, 24)?);
    let png = super::bytes_at(&mut file, offset + RECORD_LEN, size)?;
    png.starts_with(b"\x89PNG\r\n\x1a\n").then(|| super::picture(&png)).flatten()
}
