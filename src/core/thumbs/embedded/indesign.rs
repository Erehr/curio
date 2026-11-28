//! InDesign documents and templates keep a JPEG thumbnail as base64 in their XMP metadata (`xmpGImg:image`); each save may add another, so the largest one found is used.

use std::path::Path;

use image::DynamicImage;

pub fn preview(path: &Path, max: u32) -> Option<DynamicImage> {
    let mut best: Option<(u64, Vec<u8>)> = None;
    super::each_between(path, b"<xmpGImg:image>", b"</xmpGImg:image>", (super::MAX_PICTURE as usize) * 4 / 3 + 4096, 32, |text| {
        if let Some(bytes) = super::xml_base64(text) {
            if let Ok(s) = imagesize::blob_size(&bytes) {
                let area = (s.width as u64) * (s.height as u64);
                if area > 0 && best.as_ref().is_none_or(|(b, _)| area > *b) {
                    best = Some((area, bytes));
                }
            }
        }
        false
    });
    let (_, bytes) = best?;
    super::picture_scaled(&bytes, max)
}
