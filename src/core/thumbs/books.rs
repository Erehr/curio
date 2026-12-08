//! Covers for books and PDFs: PDF first pages rendered by hayro, and embedded cover pictures read from EPUB, MOBI/AZW3 and FB2/FBZ files.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use base64::Engine;
use image::DynamicImage;

use crate::core::archive;
use crate::core::thumbs::decode::{decode_bytes_with_orientation, svg_options};

const PDF_COVER_LIMIT: u64 = 256 << 20;
const FB2_LIMIT: u64 = 64 << 20;
const COVER_IMAGE_LIMIT: u64 = 32 << 20;

/// Renders page 1 of a PDF with hayro at up to `max` pixels on the long edge.
pub fn pdf_cover(path: &Path, max: u32) -> Option<DynamicImage> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() == 0 || meta.len() > PDF_COVER_LIMIT {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    let pdf = hayro::hayro_syntax::Pdf::new(std::sync::Arc::new(data)).ok()?;
    let page = pdf.pages().first()?;
    let (w, h) = page.render_dimensions();
    if w <= 0.0 || h <= 0.0 || !w.is_finite() || !h.is_finite() {
        return None;
    }
    let scale = (max.max(64) as f32 / w.max(h)).clamp(0.1, 4.0);
    let cache = hayro::RenderCache::new();
    let pixmap = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hayro::render(
            page,
            &cache,
            &hayro::hayro_interpret::InterpreterSettings::default(),
            &hayro::RenderSettings::default(),
            &hayro::PixmapSettings { x_scale: scale, y_scale: scale, bg_color: hayro::vello_cpu::color::palette::css::WHITE },
        )
    }))
    .ok()?;
    let pw = pixmap.width() as u32;
    let ph = pixmap.height() as u32;
    if pw == 0 || ph == 0 {
        return None;
    }
    let rgba = pixmap.data_as_u8_slice().to_vec();
    image::RgbaImage::from_raw(pw, ph, rgba).map(DynamicImage::ImageRgba8)
}

/// Cover picture of an ebook (`epub`, `mobi`, `azw3`, `azw`, `prc`, `fb2`, `fbz`).
pub fn book_cover(path: &Path, ext: &str, max: u32) -> Option<(DynamicImage, Option<Vec<u8>>)> {
    match ext {
        "epub" => epub_cover(path, max),
        "mobi" | "azw3" | "azw" | "prc" => mobi_cover(path),
        "fb2" | "fbz" => fb2_cover(path, ext),
        _ => None,
    }
}

fn decode_cover_bytes(bytes: &[u8], max: u32) -> Option<(DynamicImage, Option<Vec<u8>>)> {
    if bytes.is_empty() || bytes.len() as u64 > COVER_IMAGE_LIMIT {
        return None;
    }
    let head = bytes.iter().take(512).copied().collect::<Vec<u8>>();
    let head_str = String::from_utf8_lossy(&head);
    if head_str.contains("<svg") {
        let tree = resvg::usvg::Tree::from_data(bytes, &svg_options(true)).ok()?;
        let size = tree.size();
        let scale = (max as f32 / size.width().max(size.height())).min(4.0);
        let w = ((size.width() * scale).ceil() as u32).max(1);
        let h = ((size.height() * scale).ceil() as u32).max(1);
        let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h)?;
        resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
        let mut rgba = pixmap.take();
        for px in rgba.chunks_mut(4) {
            let a = px[3] as u32;
            if a > 0 && a < 255 {
                for c in px.iter_mut().take(3) {
                    *c = ((*c as u32 * 255) / a).min(255) as u8;
                }
            }
        }
        return image::RgbaImage::from_raw(w, h, rgba).map(|img| (DynamicImage::ImageRgba8(img), None));
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        if let Ok(d) = crate::core::thumbs::previews::decode_jpeg_scaled_bytes_full(bytes, max) {
            return Some((d.img, d.icc));
        }
    }
    decode_bytes_with_orientation(bytes).ok()
}

pub(crate) fn resolve_zip_path(base_dir: &str, href: &str) -> String {
    let clean = href.split('#').next().unwrap_or(href).split('?').next().unwrap_or(href);
    let decoded = percent_decode(clean);
    let combined = if base_dir.is_empty() || decoded.starts_with('/') {
        decoded.trim_start_matches('/').to_string()
    } else {
        format!("{base_dir}/{decoded}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for seg in combined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

pub(crate) fn find_epub_opf(path: &Path) -> Option<(String, String)> {
    let container = archive::read(path, "META-INF/container.xml").ok()?;
    let xml = String::from_utf8_lossy(&container);
    let doc = roxmltree::Document::parse(&xml).ok()?;
    let opf_path = doc
        .descendants()
        .find(|n| n.tag_name().name().eq_ignore_ascii_case("rootfile"))
        .and_then(|n| n.attribute("full-path"))
        .map(percent_decode)?;
    let opf_bytes = read_entry_ci(path, &opf_path)?;
    Some((opf_path, String::from_utf8_lossy(&opf_bytes).into_owned()))
}

pub(crate) fn read_entry_ci(path: &Path, target: &str) -> Option<Vec<u8>> {
    if let Ok(b) = archive::read(path, target) {
        return Some(b);
    }
    let entries = archive::list(path).ok()?;
    let entry = entries.iter().find(|e| e.name.eq_ignore_ascii_case(target))?;
    archive::read(path, &entry.name).ok()
}

fn epub_cover(path: &Path, max: u32) -> Option<(DynamicImage, Option<Vec<u8>>)> {
    let (opf_path, opf_xml) = find_epub_opf(path)?;
    let base_dir = opf_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let doc = roxmltree::Document::parse(&opf_xml).ok()?;
    let mut cover_id: Option<String> = None;
    for node in doc.descendants().filter(|n| n.tag_name().name() == "meta") {
        if node.attribute("name").is_some_and(|v| v.eq_ignore_ascii_case("cover")) {
            if let Some(c) = node.attribute("content").map(str::trim).filter(|s| !s.is_empty()) {
                cover_id = Some(c.to_string());
                break;
            }
        }
    }
    let mut items: Vec<(String, String, String, String)> = Vec::new();
    for node in doc.descendants().filter(|n| n.tag_name().name() == "item") {
        let id = node.attribute("id").unwrap_or("").to_string();
        let href = node.attribute("href").unwrap_or("").to_string();
        let media = node.attribute("media-type").unwrap_or("").to_string();
        let props = node.attribute("properties").unwrap_or("").to_string();
        if !href.is_empty() {
            items.push((id, href, media, props));
        }
    }
    let is_image = |m: &str, h: &str| m.starts_with("image/") || archive::is_picture(h) || h.to_ascii_lowercase().ends_with(".svg");
    let mut candidates: Vec<String> = Vec::new();
    // 1) EPUB 3 properties="cover-image"
    for (_, href, media, props) in &items {
        if props.split_whitespace().any(|p| p == "cover-image") && is_image(media, href) {
            candidates.push(resolve_zip_path(base_dir, href));
        }
    }
    // 2) EPUB 2 <meta name="cover" content="id-or-href"/>
    if let Some(cid) = &cover_id {
        if let Some((_, href, media, _)) = items.iter().find(|(id, _, _, _)| id == cid) {
            if is_image(media, href) {
                candidates.push(resolve_zip_path(base_dir, href));
            }
        } else if is_image("", cid) {
            candidates.push(resolve_zip_path(base_dir, cid));
        }
    }
    // 3) Manifest item with cover in id or href
    for (id, href, media, _) in &items {
        if is_image(media, href) && (id.eq_ignore_ascii_case("cover") || id.eq_ignore_ascii_case("cover-image") || id.eq_ignore_ascii_case("cover_image")) {
            candidates.push(resolve_zip_path(base_dir, href));
        }
    }
    for (_, href, media, _) in &items {
        let file = href.rsplit('/').next().unwrap_or(href).to_ascii_lowercase();
        if is_image(media, href) && file.starts_with("cover.") {
            candidates.push(resolve_zip_path(base_dir, href));
        }
    }
    // 4) Cover XHTML page referenced in guide or first spine item: extract its first <img src> or <image href>
    let cover_doc = doc
        .descendants()
        .find(|n| n.tag_name().name() == "reference" && n.attribute("type").is_some_and(|t| t.eq_ignore_ascii_case("cover")))
        .and_then(|n| n.attribute("href"))
        .map(|h| resolve_zip_path(base_dir, h))
        .or_else(|| {
            let first_idref = doc.descendants().find(|n| n.tag_name().name() == "itemref").and_then(|n| n.attribute("idref"))?;
            items.iter().find(|(id, _, _, _)| id == first_idref).map(|(_, href, _, _)| resolve_zip_path(base_dir, href))
        });
    if let Some(doc_path) = cover_doc {
        if let Some(html_bytes) = read_entry_ci(path, &doc_path) {
            let html = String::from_utf8_lossy(&html_bytes);
            if let Some(img_href) = first_html_image(&html) {
                let doc_dir = doc_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
                candidates.push(resolve_zip_path(doc_dir, &img_href));
            }
        }
    }
    for cand in candidates {
        if let Some(bytes) = read_entry_ci(path, &cand) {
            if let Some(img) = decode_cover_bytes(&bytes, max) {
                return Some(img);
            }
        }
    }
    None
}

fn first_html_image(html: &str) -> Option<String> {
    if let Ok(doc) = roxmltree::Document::parse(html) {
        for n in doc.descendants() {
            let name = n.tag_name().name();
            if name.eq_ignore_ascii_case("img") {
                if let Some(s) = n.attribute("src") {
                    return Some(s.to_string());
                }
            } else if name.eq_ignore_ascii_case("image") {
                for a in n.attributes() {
                    if a.name().eq_ignore_ascii_case("href") {
                        return Some(a.value().to_string());
                    }
                }
            }
        }
    }
    let lower = html.to_ascii_lowercase();
    for needle in ["src=\"", "src='", "href=\"", "href='"] {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(needle) {
            let start = from + pos + needle.len();
            let quote = needle.as_bytes()[needle.len() - 1] as char;
            if let Some(end) = html[start..].find(quote) {
                let val = &html[start..start + end];
                if archive::is_picture(val) {
                    return Some(val.to_string());
                }
                from = start + end + 1;
            } else {
                break;
            }
        }
    }
    None
}

/// PalmDB + MOBI/EXTH cover image extraction (records referenced by EXTH 201 CoverOffset or 202 ThumbOffset).
fn mobi_cover(path: &Path) -> Option<(DynamicImage, Option<Vec<u8>>)> {
    let mut f = std::fs::File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    if file_len < 96 {
        return None;
    }
    let mut head = [0u8; 78];
    f.read_exact(&mut head).ok()?;
    let num_records = u16::from_be_bytes([head[76], head[77]]) as usize;
    if num_records < 2 || 78 + num_records * 8 > file_len as usize {
        return None;
    }
    let mut rec_tbl = vec![0u8; num_records * 8];
    f.read_exact(&mut rec_tbl).ok()?;
    let mut offsets = Vec::with_capacity(num_records + 1);
    for i in 0..num_records {
        offsets.push(u32::from_be_bytes([rec_tbl[i * 8], rec_tbl[i * 8 + 1], rec_tbl[i * 8 + 2], rec_tbl[i * 8 + 3]]) as u64);
    }
    offsets.push(file_len);
    let read_rec = |file: &mut std::fs::File, idx: usize| -> Option<Vec<u8>> {
        if idx >= num_records {
            return None;
        }
        let start = offsets[idx];
        let end = offsets[idx + 1].min(file_len);
        if end <= start || end - start > COVER_IMAGE_LIMIT {
            return None;
        }
        let mut buf = vec![0u8; (end - start) as usize];
        file.seek(SeekFrom::Start(start)).ok()?;
        file.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    let rec0 = read_rec(&mut f, 0)?;
    if rec0.len() < 132 || &rec0[16..20] != b"MOBI" {
        return None;
    }
    let mobi_len = u32::from_be_bytes([rec0[20], rec0[21], rec0[22], rec0[23]]) as usize;
    let first_image = u32::from_be_bytes([rec0[108], rec0[109], rec0[110], rec0[111]]) as usize;
    let exth_flags = u32::from_be_bytes([rec0[128], rec0[129], rec0[130], rec0[131]]);
    let mut cover_off: Option<usize> = None;
    let mut thumb_off: Option<usize> = None;
    if exth_flags & 0x40 != 0 {
        let exth_start = 16 + mobi_len;
        if exth_start + 12 <= rec0.len() && &rec0[exth_start..exth_start + 4] == b"EXTH" {
            let count = u32::from_be_bytes([rec0[exth_start + 8], rec0[exth_start + 9], rec0[exth_start + 10], rec0[exth_start + 11]]) as usize;
            let mut pos = exth_start + 12;
            for _ in 0..count {
                if pos + 8 > rec0.len() {
                    break;
                }
                let rtype = u32::from_be_bytes([rec0[pos], rec0[pos + 1], rec0[pos + 2], rec0[pos + 3]]);
                let rlen = u32::from_be_bytes([rec0[pos + 4], rec0[pos + 5], rec0[pos + 6], rec0[pos + 7]]) as usize;
                if rlen < 8 || pos + rlen > rec0.len() {
                    break;
                }
                let data = &rec0[pos + 8..pos + rlen];
                if data.len() == 4 {
                    let val = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
                    if rtype == 201 && val != u32::MAX as usize {
                        cover_off = Some(val);
                    } else if rtype == 202 && val != u32::MAX as usize {
                        thumb_off = Some(val);
                    }
                }
                pos += rlen;
            }
        }
    }
    for off in [cover_off, thumb_off].into_iter().flatten() {
        if let Some(bytes) = read_rec(&mut f, first_image + off) {
            if let Ok(img) = decode_bytes_with_orientation(&bytes) {
                return Some(img);
            }
        }
    }
    None
}

pub(crate) fn read_fb2_xml(path: &Path, ext: &str) -> Option<String> {
    let bytes = if ext == "fbz" {
        let entries = archive::list(path).ok()?;
        let entry = entries.iter().find(|e| e.name.to_ascii_lowercase().ends_with(".fb2") && e.size <= FB2_LIMIT)?;
        archive::read(path, &entry.name).ok()?
    } else {
        let meta = std::fs::metadata(path).ok()?;
        if meta.len() > FB2_LIMIT {
            return None;
        }
        std::fs::read(path).ok()?
    };
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn fb2_cover(path: &Path, ext: &str) -> Option<(DynamicImage, Option<Vec<u8>>)> {
    let xml = read_fb2_xml(path, ext)?;
    let doc = roxmltree::Document::parse(&xml).ok()?;
    let href = doc
        .descendants()
        .find(|n| n.tag_name().name() == "coverpage")
        .and_then(|cp| cp.descendants().find(|n| n.tag_name().name() == "image"))
        .and_then(|img| img.attributes().find(|a| a.name().eq_ignore_ascii_case("href")).map(|a| a.value().trim_start_matches('#').to_string()))?;
    let bin = doc
        .descendants()
        .find(|n| n.tag_name().name() == "binary" && n.attribute("id").is_some_and(|id| id == href))?
        .text()?;
    let cleaned: Vec<u8> = bin.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let decoded = base64::engine::general_purpose::STANDARD.decode(&cleaned).ok()?;
    decode_bytes_with_orientation(&decoded).ok()
}
