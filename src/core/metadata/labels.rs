//! Tags, rating, title and description that other programs wrote into a picture or an `.xmp` file beside it.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use crate::core::metadata::readers::PartFile;

/// Larger blocks than these hold something else, such as a picture's history.
const MAX_BLOCK: u64 = 16 * 1024 * 1024;
/// How much of a file whose structure isn't read here is searched.
const SEARCHED: u64 = 1024 * 1024;
/// HEIC and AVIF keep theirs anywhere in the file.
const SEARCHED_HEIF: u64 = 32 * 1024 * 1024;
const MAX_TAGS: usize = 200;
const MAX_TAG_CHARS: usize = 200;
/// Tags that darktable and digiKam keep for themselves.
const INTERNAL: [&str; 2] = ["darktable", "_digikam_internal_tags_"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Labels {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rating: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

impl Labels {
    /// Takes from `other` what isn't known yet.
    fn fill(&mut self, other: Labels) {
        if self.tags.is_empty() {
            self.tags = other.tags;
        }
        if self.rating == 0 {
            self.rating = other.rating;
        }
        if self.title.is_empty() {
            self.title = other.title;
        }
        if self.description.is_empty() {
            self.description = other.description;
        }
    }

    fn tidy(mut self) -> Labels {
        let mut seen = std::collections::HashSet::new();
        self.tags = self.tags.iter().map(|t| t.replace(char::is_control, " ").split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty() && t.chars().count() <= MAX_TAG_CHARS && seen.insert(t.to_lowercase())).take(MAX_TAGS).collect();
        self.rating = self.rating.clamp(0, 5);
        self.title = self.title.trim().to_string();
        self.description = self.description.trim().to_string();
        // Windows writes a title as the description too
        if self.description == self.title {
            self.description.clear();
        }
        self
    }
}

/// What an `.xmp` file says counts more than what the picture itself does, as that is where programs save changes to camera raw.
pub fn read(path: &Path, ext: &str, parts: &[PartFile]) -> Labels {
    let mut out = Labels::default();
    for file in sidecars(path, parts) {
        if let Some(bytes) = std::fs::File::open(file).ok().and_then(|f| head(f, MAX_BLOCK)) {
            out.fill(from_xmp(&bytes));
        }
    }
    if crate::core::formats::image::FAMILY.exts.contains(&ext) {
        if let Some(l) = embedded(path, ext) {
            out.fill(l);
        }
    }
    out.tidy()
}

/// `photo.jpg.xmp` before `photo.xmp`, grouped into the item or beside its file.
fn sidecars(path: &Path, parts: &[PartFile]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = parts.iter().map(|p| p.path.clone()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"))).collect();
    out.sort_by_key(|p| std::cmp::Reverse(p.as_os_str().len()));
    if out.is_empty() {
        let mut full = path.as_os_str().to_os_string();
        full.push(".xmp");
        out = vec![full.into(), path.with_extension("xmp")];
    }
    out
}

fn head(f: impl Read, most: u64) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    f.take(most).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn block(f: &mut std::fs::File, at: u64, len: u64) -> Option<Vec<u8>> {
    if len > MAX_BLOCK {
        return None;
    }
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut buf = Vec::new();
    f.take(len).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 == len).then_some(buf)
}

/// The places labels are kept in, in the order they count.
#[derive(Default)]
struct Found {
    xmp: Labels,
    iptc: Labels,
    exif: Labels,
}

fn embedded(path: &Path, ext: &str) -> Option<Labels> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut start = [0u8; 12];
    f.read_exact(&mut start).ok()?;
    let mut found = Found::default();
    match &start {
        [0xff, 0xd8, ..] => jpeg(&mut f, &mut found),
        s if s.starts_with(b"\x89PNG") => {
            if let Some(x) = crate::core::metadata::extract::png_text_chunks(path).ok().and_then(|t| t.get("XML:com.adobe.xmp").cloned()) {
                found.xmp = from_xmp(x.as_bytes());
            }
        }
        s if s.starts_with(b"RIFF") && s.ends_with(b"WEBP") => webp(&mut f, &mut found),
        s if s.starts_with(b"II*\0") || s.starts_with(b"MM\0*") => {
            tiff(&mut f, 0, &mut found);
        }
        s if s.starts_with(b"8BPS") => photoshop_file(&mut f, &mut found)?,
        _ => {
            let most = if matches!(ext, "heic" | "heif" | "hif" | "avif") { SEARCHED_HEIF } else { SEARCHED };
            f.seek(SeekFrom::Start(0)).ok()?;
            found.xmp = from_xmp(&head(f, most)?);
        }
    }
    let mut out = found.xmp;
    out.fill(found.iptc);
    out.fill(found.exif);
    Some(out)
}

fn jpeg(f: &mut std::fs::File, found: &mut Found) {
    let mut at = 2u64;
    while let Some(h) = block(f, at, 4) {
        let len = u16::from_be_bytes([h[2], h[3]]) as u64;
        // the picture itself starts
        if h[0] != 0xff || h[1] == 0xda || len < 2 {
            break;
        }
        if matches!(h[1], 0xe1 | 0xed) {
            let Some(body) = block(f, at + 4, len - 2) else { break };
            if let Some(x) = body.strip_prefix(b"http://ns.adobe.com/xap/1.0/\0") {
                found.xmp.fill(from_xmp(x));
            } else if let Some(x) = body.strip_prefix(b"Photoshop 3.0\0") {
                photoshop(x, found);
            } else if body.starts_with(b"Exif\0\0") {
                tiff(f, at + 10, found);
            }
        }
        at += 2 + len;
    }
}

fn webp(f: &mut std::fs::File, found: &mut Found) {
    let mut at = 12u64;
    while let Some(h) = block(f, at, 8) {
        let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64;
        if &h[..4] == b"XMP " {
            if let Some(x) = block(f, at + 8, len) {
                found.xmp = from_xmp(&x);
            }
            break;
        }
        at += 8 + len + (len & 1);
    }
}

/// The first directory of TIFF data that starts at `base`: whole files, camera raw and the EXIF block of a JPEG.
fn tiff(f: &mut std::fs::File, base: u64, found: &mut Found) -> Option<()> {
    let h = block(f, base, 8)?;
    let be = h.starts_with(b"MM");
    let u16_at = |b: &[u8], i: usize| if be { u16::from_be_bytes([b[i], b[i + 1]]) } else { u16::from_le_bytes([b[i], b[i + 1]]) };
    let u32_at = |b: &[u8], i: usize| if be { u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) } else { u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) };
    let dir = base + u32_at(&h, 4) as u64;
    let count = u16_at(&block(f, dir, 2)?, 0) as u64;
    let entries = block(f, dir + 2, count * 12)?;
    for e in entries.chunks_exact(12) {
        let (tag, kind, n) = (u16_at(e, 0), u16_at(e, 2), u32_at(e, 4) as u64);
        if !matches!(tag, 700 | 18246 | 33723 | 34377 | 40091 | 40092 | 40094 | 40095) {
            continue;
        }
        let len = n * match kind { 3 | 8 => 2, 4 | 9 | 11 => 4, 5 | 10 | 12 => 8, _ => 1 };
        let Some(v) = (if len <= 4 { Some(e[8..8 + len as usize].to_vec()) } else { block(f, base + u32_at(e, 8) as u64, len) }) else { continue };
        let wide = || String::from_utf16_lossy(&v.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect::<Vec<_>>());
        match tag {
            700 => found.xmp.fill(from_xmp(&v)),
            18246 if kind == 3 && v.len() >= 2 => found.exif.rating = u16_at(&v, 0) as i64,
            33723 => found.iptc.fill(iptc(&v)),
            34377 => photoshop(&v, found),
            40091 => found.exif.title = wide(),
            // a comment says more than a subject
            40092 => found.exif.description = wide(),
            40095 if found.exif.description.is_empty() => found.exif.description = wide(),
            40094 => found.exif.tags = wide().split(';').map(String::from).collect(),
            _ => {}
        }
    }
    Some(())
}

fn photoshop_file(f: &mut std::fs::File, found: &mut Found) -> Option<()> {
    let be = |b: Vec<u8>| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64;
    let colors = be(block(f, 26, 4)?);
    let at = 30 + colors;
    let len = be(block(f, at, 4)?);
    photoshop(&block(f, at + 4, len)?, found);
    Some(())
}

/// Photoshop's image resources, of which 1028 is IPTC and 1060 XMP.
fn photoshop(mut b: &[u8], found: &mut Found) {
    while b.len() >= 12 && b.starts_with(b"8BIM") {
        let id = u16::from_be_bytes([b[4], b[5]]);
        // the name and the data are each padded to an even length
        let at = 6 + (b[6] as usize + 2) / 2 * 2;
        let Some(l) = b.get(at..at + 4) else { return };
        let len = u32::from_be_bytes([l[0], l[1], l[2], l[3]]) as usize;
        let Some(data) = b.get(at + 4..).and_then(|d| d.get(..len)) else { return };
        match id {
            1028 => found.iptc.fill(iptc(data)),
            1060 => found.xmp.fill(from_xmp(data)),
            _ => {}
        }
        b = b.get(at + 4 + len + (len & 1)..).unwrap_or_default();
    }
}

fn iptc(mut b: &[u8]) -> Labels {
    let mut out = Labels::default();
    let text = |v: &[u8]| String::from_utf8(v.to_vec()).unwrap_or_else(|_| v.iter().map(|c| *c as char).collect());
    while let [0x1c, record, set, hi, lo, rest @ ..] = b {
        let len = u16::from_be_bytes([*hi, *lo]) as usize;
        let Some(v) = rest.get(..len) else { break };
        match (record, set) {
            (2, 5) => out.title = text(v),
            (2, 25) => out.tags.push(text(v)),
            (2, 120) => out.description = text(v),
            _ => {}
        }
        b = &rest[len..];
    }
    out
}

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const LIGHTROOM: &str = "http://ns.adobe.com/lightroom/1.0/";
const DIGIKAM: &str = "http://www.digikam.org/ns/1.0/";

/// Reads the first XMP block in `bytes`, which may hold anything around it.
fn from_xmp(bytes: &[u8]) -> Labels {
    let position = |b: &[u8], what: &[u8]| b.windows(what.len()).position(|w| w == what);
    let Some(from) = position(bytes, b"<rdf:RDF") else { return Labels::default() };
    let Some(len) = position(&bytes[from..], b"</rdf:RDF>") else { return Labels::default() };
    let xml = String::from_utf8_lossy(&bytes[from..from + len + b"</rdf:RDF>".len()]);
    // a few programs name their namespaces on the element around this one
    let around = String::from_utf8_lossy(&bytes[from.saturating_sub(2048)..from]).into_owned();
    let names = around.rfind("<x:xmpmeta").and_then(|i| around[i..].find('>').map(|e| around[i + "<x:xmpmeta".len()..i + e].to_string())).unwrap_or_default();
    let whole = format!("<x:xmpmeta{}>{xml}</x:xmpmeta>", if names.contains("xmlns:x=") { names } else { format!("{names} xmlns:x=\"adobe:ns:meta/\"") });
    let Ok(doc) = roxmltree::Document::parse(&whole) else { return Labels::default() };
    let mut out = Labels::default();
    let mut paths: Vec<String> = vec![];
    for d in doc.descendants().filter(|n| n.has_tag_name((RDF, "RDF"))).flat_map(|r| r.children().filter(|n| n.has_tag_name((RDF, "Description")))) {
        let value = |ns: &str, name: &str| d.attribute((ns, name)).map(String::from).or_else(|| d.children().find(|n| n.has_tag_name((ns, name))).and_then(|n| n.text()).map(String::from));
        let list = |ns: &str, name: &str| -> Vec<String> {
            let Some(n) = d.children().find(|n| n.has_tag_name((ns, name))) else { return vec![] };
            n.descendants().filter(|n| n.has_tag_name((RDF, "li"))).filter_map(|n| n.text()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
        };
        // one text in several languages starts with the default one
        let said = |name: &str| list(DC, name).into_iter().next().or_else(|| value(DC, name)).unwrap_or_default();
        out.fill(Labels {
            tags: list(DC, "subject"),
            // -1 is a rejected picture
            rating: value(XMP, "Rating").and_then(|r| r.trim().parse::<f64>().ok()).map_or(0, |r| r.round() as i64).max(0),
            title: said("title"),
            description: said("description"),
        });
        paths.extend(list(LIGHTROOM, "hierarchicalSubject"));
        paths.extend(list(DIGIKAM, "TagsList").into_iter().map(|t| t.replace('/', "|")));
    }
    let (internal, own): (Vec<&String>, Vec<&String>) = paths.iter().partition(|p| INTERNAL.contains(&p.split('|').next().unwrap_or_default().to_lowercase().as_str()));
    let named = |list: &[&String], t: &str| list.iter().any(|p| p.split('|').any(|x| x.eq_ignore_ascii_case(t)));
    if out.tags.is_empty() {
        out.tags = own.iter().filter_map(|p| p.rsplit('|').next()).map(String::from).collect();
    } else {
        out.tags.retain(|t| !named(&internal, t) || named(&own, t));
    }
    out
}
