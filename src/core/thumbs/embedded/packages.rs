//! Zip packages: Sketch, XMind, Keynote, IDML, XD, Figma, Krita, OpenRaster, PhotoCraft, Procreate, CorelDRAW, OpenDocument and Office files, and SketchUp models saved as zips, read through `archive` as comics are.
//! Their preview is a known entry; the first picture in reading order is usually one the document contains instead.

use std::path::Path;

use image::DynamicImage;

use crate::core::archive;

pub fn handles(ext: &str) -> bool {
    matches!(ext, "sketch" | "xmind" | "key" | "idml" | "xd" | "fig" | "kra" | "ora" | "pcraft" | "procreate") || small(ext)
}

/// Documents whose preview is small and often missing: the system's thumbnail is tried before it.
pub fn small(ext: &str) -> bool {
    matches!(ext, "odt" | "ods" | "odp" | "odg" | "docx" | "xlsx" | "pptx" | "potx")
}

/// How well an entry, by its lowercase name, serves as the package's preview: lower is better, `None` not at all.
fn rank(ext: &str, name: &str) -> Option<u32> {
    let file = name.rsplit('/').next().unwrap_or(name);
    let picture = [".png", ".jpg", ".jpeg"].iter().any(|e| file.ends_with(e));
    // Keynote packages may sit in a `<name>.key/` folder of their own
    let inner = match name.split_once('/') {
        Some((top, rest)) if ext == "key" && top.ends_with(".key") => rest,
        _ => name,
    };
    match ext {
        "sketch" => (name == "previews/preview.png").then_some(0),
        "xmind" => (name == "thumbnails/thumbnail.png").then_some(0),
        "key" => match inner {
            "preview.jpg" | "preview.png" => Some(0),
            "quicklook/thumbnail.jpg" | "quicklook/thumbnail.png" => Some(1),
            // slide pictures, in slide order by name
            _ if picture && inner.strip_prefix("data/").is_some_and(|f| f.starts_with("st-") && !f.contains('/')) => Some(2),
            _ => None,
        },
        "idml" | "skp" | "xd" | "fig" => (picture && (file.starts_with("thumbnail") || file.starts_with("preview"))).then_some(0),
        // the flattened picture at full size, then the small preview
        "kra" => match name {
            "mergedimage.png" => Some(0),
            "preview.png" => Some(1),
            _ => None,
        },
        "ora" => match name {
            "mergedimage.png" => Some(0),
            "thumbnails/thumbnail.png" => Some(1),
            _ => None,
        },
        "procreate" => (name == "quicklook/thumbnail.png").then_some(0),
        "cdr" => match name {
            "previews/thumbnail.png" => Some(0),
            "metadata/thumbnails/thumbnail.bmp" => Some(1),
            _ => None,
        },
        "odt" | "ods" | "odp" | "odg" => (name == "thumbnails/thumbnail.png").then_some(0),
        "docx" | "xlsx" | "pptx" | "potx" => (picture && name.starts_with("docprops/thumbnail.")).then_some(0),
        "pcraft" => match name {
            "composite/full.png" => Some(0),
            "composite/preview.png" => Some(1),
            "thumb.png" => Some(2),
            _ => None,
        },
        _ => None,
    }
}

pub fn preview(path: &Path, ext: &str) -> Option<DynamicImage> {
    let entries = archive::list(path).ok()?;
    let mut ranked: Vec<(u32, String, &str)> = entries.iter().filter(|e| e.size <= super::MAX_PICTURE).filter_map(|e| {
        let lower = e.name.to_lowercase();
        rank(ext, &lower).map(|r| (r, lower, e.name.as_str()))
    }).collect();
    ranked.sort();
    let tried = ranked.iter().take(8).find_map(|(_, _, name)| archive::read(path, name).ok().and_then(|b| super::picture(&b)));
    if tried.is_some() || ext != "idml" {
        return tried;
    }
    // IDML keeps its thumbnail in the XMP metadata, as InDesign documents do
    let meta = entries.iter().find(|e| e.name.eq_ignore_ascii_case("META-INF/metadata.xml") && e.size <= super::MAX_PICTURE * 2)?;
    let xml = archive::read(path, &meta.name).ok()?;
    let open = super::position(&xml, b"<xmpGImg:image>")? + b"<xmpGImg:image>".len();
    let len = super::position(&xml[open..], b"</xmpGImg:image>")?;
    super::picture(&super::xml_base64(&xml[open..open + len])?)
}
