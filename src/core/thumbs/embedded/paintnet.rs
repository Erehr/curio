//! Paint.NET images: `PDN3`, the length of an XML header, then the header, whose `thumb` element holds a base64 PNG.

use std::path::Path;

use image::DynamicImage;

pub fn preview(path: &Path) -> Option<DynamicImage> {
    let head = super::head(path, 7)?;
    if head.len() < 7 || !head.starts_with(b"PDN3") {
        return None;
    }
    let len = u32::from_le_bytes([head[4], head[5], head[6], 0]) as u64;
    if len == 0 || len > super::MAX_PICTURE {
        return None;
    }
    let xml = super::head(path, 7 + len)?;
    let xml = xml.get(7..)?;
    let open = super::position(xml, b"<thumb png=\"")? + b"<thumb png=\"".len();
    let end = xml[open..].iter().position(|&c| c == b'"')?;
    super::picture(&super::xml_base64(&xml[open..open + end])?)
}
