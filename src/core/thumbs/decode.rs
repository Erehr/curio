//! Files decoded to pictures: images, SVG, PDF and what handlers make.

use crate::core::thumbs::log;
use std::path::Path;
use std::time::Duration;
use image::{DynamicImage, ImageDecoder};
use crate::core::consts::*;
use crate::core::media;
use crate::core::model::AssetKind;
use crate::core::system::process;
use crate::core::thumbs::links::link_image;
use crate::core::thumbs::links::url_from_file;
use crate::core::thumbs::ThumbResult;
use crate::core::thumbs::ExternalHandler;

/// The error for a type nothing here draws.
pub const NO_GENERATOR: &str = "no thumbnail generator for this type";

/// An archive's first picture in reading order; a JPEG page is decoded at the fraction of its size that still covers `max`, a quarter or less of a full page's work.
fn archive_cover(src: &Path, max: u32) -> Result<(DynamicImage, Option<Vec<u8>>), String> {
    let bytes = crate::core::archive::first_picture(src).ok_or("no image inside archive")?;
    if bytes.starts_with(&[0xFF, 0xD8]) {
        if let Ok(d) = crate::core::thumbs::previews::decode_jpeg_scaled_bytes_full(&bytes, max) {
            return Ok((d.img, d.icc));
        }
    }
    decode_bytes_with_orientation(&bytes)
}

pub(crate) fn decode_full(
    src: &Path,
    ext: &str,
    kind: AssetKind,
    max: u32,
    handlers: &[ExternalHandler],
    tmp_dir: &Path,
    link: Option<&str>,
) -> Result<(DynamicImage, ThumbResult), String> {
    let _ = std::fs::create_dir_all(tmp_dir);
    let plain = |img: DynamicImage| (img, ThumbResult::default());
    // 1) plugin handlers
    for h in handlers.iter().filter(|h| h.exts.iter().any(|e| e == ext)) {
        let r = run_handler(h, src, tmp_dir, max);
        if let Some(report) = &h.report.0 {
            report(r.as_ref().err().map(String::as_str));
        }
        match r {
            Ok(img) => return Ok(plain(img)),
            Err(err) => log::warn(&format!("plugin {} thumbnail failed: {err}", h.plugin_id)),
        }
    }
    // 2) OS thumbnailer first for the formats it draws best
    if crate::core::thumbs::shell::NATIVE_FIRST.contains(&ext) {
        if let Ok(img) = crate::core::thumbs::shell::thumbnail(src, crate::core::thumbs::shell::NATIVE_THUMB_SIZE) {
            return Ok(plain(img));
        }
    }
    // the preview the file carries; small ones (PostScript, office documents) wait for a render or the system's thumbnail
    if crate::core::thumbs::embedded::handles(ext) && !crate::core::thumbs::embedded::small(ext) {
        if let Some(img) = crate::core::thumbs::embedded::preview(src, ext, max) {
            return Ok(plain(img));
        }
        // Camera RAWs without an embedded JPEG (e.g. uncompressed DNG) fall back to full sensor decode.
        if crate::core::thumbs::embedded::raw::handles(ext) {
            if let Ok(r) = crate::core::thumbs::raw::decode_raw(src, max, crate::core::thumbs::raw::RawPreviewMode::Matched, crate::core::thumbs::raw::For::Thumbnail) {
                return Ok(plain(r.img));
            }
        }
    }
    // 3) links
    if matches!(ext, "url" | "webloc" | "website") || link.is_some() {
        let url = link.map(String::from).or_else(|| url_from_file(src)).ok_or("no URL in this link file")?;
        let (img, title) = link_image(&url, tmp_dir)?;
        return Ok((img, ThumbResult { title, ..Default::default() }));
    }
    // 4) videos: FFmpeg, or they wait for it
    if kind == AssetKind::Video || (kind != AssetKind::Code && media::is_video_ext(ext)) {
        if media::engine() != media::Engine::Ffmpeg {
            // a phone has decoders of its own, and no FFmpeg
            return if cfg!(target_os = "android") { waits_for_system(src, max) } else { Err(media::NEEDS_FFMPEG.into()) };
        }
        {
            let out = tmp_dir.join(format!("vf_{}.png", fastrand::u64(..)));
            let frame = crate::core::media::ffmpeg::video_frame(src, &out, max, None);
            let img = image::open(&out).map_err(|e| e.to_string());
            let _ = std::fs::remove_file(&out);
            let why = match (frame, img) {
                (Ok(p), Ok(img)) => {
                    let dims = match (p.width, p.height) {
                        (Some(w), Some(h)) => Some((w, h)),
                        _ => None,
                    };
                    return Ok((img, ThumbResult { dims, duration: p.duration, ..Default::default() }));
                }
                (Err(e), _) | (_, Err(e)) => e,
            };
            if let Ok(img) = crate::core::thumbs::shell::thumbnail(src, crate::core::thumbs::shell::NATIVE_THUMB_DEFAULT) {
                return Ok(plain(img));
            }
            // FFmpeg stopped at its time limit, as its first runs can be while a Mac checks the new program: the video waits for it and is made again when the library next opens
            if process::timed_out(&why) {
                return Err(media::NEEDS_FFMPEG.into());
            }
            return Err(format!("video thumbnail failed: {why}"));
        }
    }
    // audio: the picture stored in the file, read by lofty whatever the engine; without one the engines may still find it
    if kind == AssetKind::Audio {
        let (cover, duration) = crate::core::metadata::audio_tags::cover_and_duration(src);
        if let Some(img) = cover {
            return Ok((img, ThumbResult { duration, ..Default::default() }));
        }
        if media::engine() != media::Engine::Ffmpeg {
            return Err(media::NEEDS_FFMPEG.into());
        }
        {
            let out = tmp_dir.join(format!("cv_{}.png", fastrand::u64(..)));
            let ok = crate::core::media::ffmpeg::audio_cover(src, &out).is_ok();
            let img = if ok { image::open(&out).ok() } else { None };
            let _ = std::fs::remove_file(&out);
            if let Some(i) = img {
                return Ok((i, ThumbResult { duration, ..Default::default() }));
            }
        }
    }
    // 5) built-in decoders
    match ext {
        "svg" => return render_svg(src, max).map(plain),
        // comics too: their cover is their first page
        "zip" | "7z" | "cbz" | "cb7" => return archive_cover(src, max).map(|(img, icc)| (img, ThumbResult { icc, ..Default::default() })),
        "epub" | "mobi" | "azw3" | "azw" | "prc" | "fb2" | "fbz" => {
            if let Some((img, icc)) = crate::core::thumbs::books::book_cover(src, ext, max) {
                return Ok((img, ThumbResult { icc, ..Default::default() }));
            }
        }
        _ => {}
    }
    if kind == AssetKind::Image || ext == "ico" {
        if kind == AssetKind::Image && crate::core::formats::image::scalable_decode(ext) {
            if let Ok(d) = crate::core::thumbs::previews::decode_jpeg_scaled_full(src, max) {
                return Ok((d.img, ThumbResult { dims: d.dims, icc: d.icc, ..Default::default() }));
            }
        }
        if let Ok((img, icc)) = decode_with_orientation_and_icc(src) {
            let (w, h) = image::GenericImageView::dimensions(&img);
            let dims = (kind == AssetKind::Image && w > 0 && h > 0).then_some((w as i64, h as i64));
            return Ok((img, ThumbResult { dims, icc, ..Default::default() }));
        }
        // 6) FFmpeg reads AVIF, HEIC, PSD, EXR …; an AVIF waits for it
        if cfg!(target_os = "android") && matches!(ext, "avif" | "heic" | "heif" | "hif") {
            return waits_for_system(src, max);
        }
        if ext == "avif" && media::engine() != media::Engine::Ffmpeg {
            return Err(media::NEEDS_FFMPEG.into());
        }
        if media::engine() == media::Engine::Ffmpeg && crate::core::media::ffmpeg::ffmpeg().is_some() {
            let out = tmp_dir.join(format!("im_{}.png", fastrand::u64(..)));
            let ok = crate::core::media::ffmpeg::image_to_png(src, &out, max).is_ok();
            let img = if ok { image::open(&out).ok() } else { None };
            let _ = std::fs::remove_file(&out);
            if let Some(i) = img {
                return Ok(plain(i));
            }
        }
    }
    // an Illustrator file saved PDF-compatible is a PDF inside
    if ext == "pdf" || (matches!(ext, "ai" | "ait") && pdf_inside(src)) {
        if let Some(img) = crate::core::thumbs::books::pdf_cover(src, max) {
            return Ok(plain(img));
        }
        if let Some(pp) = crate::core::system::filesystem::which("pdftoppm") {
            let prefix = tmp_dir.join(format!("pdf_{}", fastrand::u64(..)));
            let args = vec![
                "-png".into(),
                "-f".into(),
                "1".into(),
                "-l".into(),
                "1".into(),
                "-scale-to".into(),
                format!("{max}"),
                "-singlefile".into(),
                src.to_string_lossy().to_string(),
                prefix.to_string_lossy().to_string(),
            ];
            let _ = process::run(&pp.to_string_lossy(), &args, None, Duration::from_millis(THUMBNAIL_TIMEOUT_MS));
            let out = prefix.with_extension("png");
            if out.exists() {
                let img = image::open(&out).map_err(|e| e.to_string());
                let _ = std::fs::remove_file(&out);
                return img.map(plain);
            }
        }
    }
    // 7) whatever thumbnail provider the OS has (utils/nativeThumb.js `size || 480`); for sound without a cover Quick Look draws a generic note, which Curio's own card beats
    let system_draws = !matches!(kind, AssetKind::Document) || ext == "pdf" || ext.starts_with("doc") || ext.starts_with("xls") || ext.starts_with("ppt");
    if system_draws && !(cfg!(target_os = "macos") && kind == AssetKind::Audio) {
        if let Ok(img) = crate::core::thumbs::shell::thumbnail(src, crate::core::thumbs::shell::NATIVE_THUMB_DEFAULT.max(max)) {
            return Ok(plain(img));
        }
    }
    if let Some(img) = crate::core::thumbs::embedded::fallback(src, ext, max) {
        return Ok(plain(img));
    }
    Err(NO_GENERATOR.into())
}

/// A picture the system draws; the thumbnail waits while it can't.
fn waits_for_system(src: &Path, max: u32) -> Result<(DynamicImage, ThumbResult), String> {
    crate::core::thumbs::shell::thumbnail(src, max).map(|img| (img, ThumbResult::default())).map_err(|_| media::NEEDS_FFMPEG.into())
}

fn pdf_inside(src: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 5];
    std::fs::File::open(src).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"%PDF-"
}

pub fn decode_with_orientation(src: &Path) -> Result<DynamicImage, String> {
    decode_with_orientation_and_icc(src).map(|(img, _)| img)
}

pub(super) fn decode_with_orientation_and_icc(src: &Path) -> Result<(DynamicImage, Option<Vec<u8>>), String> {
    let reader = image::ImageReader::open(src).map_err(|e| e.to_string())?.with_guessed_format().map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let icc = decoder.icc_profile().ok().flatten().filter(|p| !p.is_empty());
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    Ok((img, icc))
}

pub(super) fn decode_bytes_with_orientation(bytes: &[u8]) -> Result<(DynamicImage, Option<Vec<u8>>), String> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let icc = decoder.icc_profile().ok().flatten().filter(|p| !p.is_empty());
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    Ok((img, icc))
}

const SVG_MAX_BYTES: u64 = 32 << 20;

const SVGZ_MAX_BYTES: u64 = 64 << 20;

fn svg_fonts() -> std::sync::Arc<resvg::usvg::fontdb::Database> {
    static FONTS: std::sync::OnceLock<std::sync::Arc<resvg::usvg::fontdb::Database>> = std::sync::OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            db.load_system_fonts();
            std::sync::Arc::new(db)
        })
        .clone()
}

/// Embedded `data:` images only: a path or URL in `href` could read local files, network shares (sending this computer's credentials) or devices that never end.
pub(crate) fn svg_options(fonts: bool) -> resvg::usvg::Options<'static> {
    let mut opt = resvg::usvg::Options {
        image_href_resolver: resvg::usvg::ImageHrefResolver { resolve_data: resvg::usvg::ImageHrefResolver::default_data_resolver(), resolve_string: Box::new(|_, _| None) },
        ..Default::default()
    };
    if fonts {
        opt.fontdb = svg_fonts();
    }
    opt
}

pub(crate) fn read_svg(src: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut data = Vec::new();
    std::fs::File::open(src).map_err(|e| e.to_string())?.take(SVG_MAX_BYTES + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() as u64 > SVG_MAX_BYTES {
        return Err("svg too large".into());
    }
    if data.starts_with(&[0x1f, 0x8b]) {
        let mut plain = Vec::new();
        flate2::read::GzDecoder::new(&data[..]).take(SVGZ_MAX_BYTES + 1).read_to_end(&mut plain).map_err(|e| e.to_string())?;
        if plain.len() as u64 > SVGZ_MAX_BYTES {
            return Err("svg too large".into());
        }
        return Ok(plain);
    }
    Ok(data)
}

pub(super) fn render_svg_bytes(bytes: &[u8], max: u32) -> Result<DynamicImage, String> {
    let tree = resvg::usvg::Tree::from_data(bytes, &svg_options(true)).map_err(|e| e.to_string())?;
    let size = tree.size();
    let long = size.width().max(size.height()).max(1.0);
    let scale = max as f32 / long;
    let w = ((size.width() * scale).round() as u32).clamp(1, max);
    let h = ((size.height() * scale).round() as u32).clamp(1, max);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).ok_or("svg too large")?;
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
    let img = image::RgbaImage::from_raw(w, h, rgba).ok_or("svg buffer")?;
    Ok(DynamicImage::ImageRgba8(img))
}

fn render_svg(src: &Path, max: u32) -> Result<DynamicImage, String> {
    render_svg_bytes(&read_svg(src)?, max)
}

/// Applies the viewer's theme foreground hex (`rrggbb`) to an SVG's root `<svg>` tag:
/// sets `color` so `currentColor` icons follow the theme, and sets default `fill` only when the SVG declares no explicit paint colors anywhere.
pub(crate) fn tint_svg(bytes: &[u8], fg: &str) -> Vec<u8> {
    if fg.len() != 6 || !fg.bytes().all(|b| b.is_ascii_hexdigit()) || bytes.starts_with(&[0x1f, 0x8b]) {
        return bytes.to_vec();
    }
    let Ok(s) = std::str::from_utf8(bytes) else { return bytes.to_vec() };
    let Some((attrs_start, insert_pos, _)) = find_svg_open_tag(s) else { return bytes.to_vec() };
    let root_attrs = &s[attrs_start..insert_pos];
    let mut has_root_color = false;
    let mut has_root_fill = false;
    for (name, val) in parse_xml_attrs(root_attrs) {
        if name.eq_ignore_ascii_case("color") {
            has_root_color = true;
        } else if name.eq_ignore_ascii_case("fill") {
            has_root_fill = true;
        } else if name.eq_ignore_ascii_case("style") {
            if style_has_prop(val, "color") {
                has_root_color = true;
            }
            if style_has_prop(val, "fill") {
                has_root_fill = true;
            }
        }
    }
    let add_fill = !has_root_fill && !svg_has_explicit_paint(s);
    if has_root_color && !add_fill {
        return bytes.to_vec();
    }
    let mut inject = String::with_capacity(32);
    if !has_root_color {
        inject.push_str(" color=\"#");
        inject.push_str(fg);
        inject.push('"');
    }
    if add_fill {
        inject.push_str(" fill=\"#");
        inject.push_str(fg);
        inject.push('"');
    }
    let mut out = Vec::with_capacity(bytes.len() + inject.len());
    out.extend_from_slice(&bytes[..insert_pos]);
    out.extend_from_slice(inject.as_bytes());
    out.extend_from_slice(&bytes[insert_pos..]);
    out
}

fn find_tag_end(s: &str, from: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = from;
    let mut quote = 0u8;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn skip_markup_special(s: &str, start: usize) -> Option<usize> {
    let rest = &s[start..];
    if rest.starts_with("<!--") {
        rest.find("-->").map(|n| start + n + 3)
    } else if rest.starts_with("<?") {
        rest.find("?>").map(|n| start + n + 2)
    } else if rest.starts_with("<![CDATA[") {
        rest.find("]]>").map(|n| start + n + 3)
    } else if rest.starts_with("<!") {
        find_tag_end(s, start + 2).map(|e| e + 1)
    } else {
        None
    }
}

fn find_svg_open_tag(s: &str) -> Option<(usize, usize, usize)> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let Some(rel) = s[i..].find('<') else { break };
        i += rel;
        if let Some(next) = skip_markup_special(s, i) {
            i = next;
            continue;
        }
        if b.get(i + 1..i + 4).is_some_and(|t| t.eq_ignore_ascii_case(b"svg")) {
            if b.get(i + 4).is_some_and(|c| *c == b'>' || *c == b'/' || c.is_ascii_whitespace()) {
                let end = find_tag_end(s, i + 4)?;
                let insert_pos = if end > i + 4 && b[end - 1] == b'/' { end - 1 } else { end };
                return Some((i + 4, insert_pos, end));
            }
        }
        i += 1;
    }
    None
}

fn parse_xml_attrs(chunk: &str) -> Vec<(&str, &str)> {
    let b = chunk.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let name_start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' && b[i] != b'>' {
            i += 1;
        }
        let name = &chunk[name_start..i];
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b'=' {
            continue;
        }
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let val = if b[i] == b'"' || b[i] == b'\'' {
            let q = b[i];
            i += 1;
            let vs = i;
            while i < b.len() && b[i] != q {
                i += 1;
            }
            let v = &chunk[vs..i];
            if i < b.len() {
                i += 1;
            }
            v
        } else {
            let vs = i;
            while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'/' && b[i] != b'>' {
                i += 1;
            }
            &chunk[vs..i]
        };
        if !name.is_empty() {
            out.push((name, val));
        }
    }
    out
}

fn style_has_prop(style: &str, prop: &str) -> bool {
    style.split(';').any(|decl| decl.split_once(':').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(prop)))
}

fn is_uncolored_paint(val: &str) -> bool {
    let mut v = val.trim();
    if let Some((prefix, _)) = v.len().checked_sub("!important".len()).and_then(|at| v.split_at_checked(at)).filter(|(_, end)| end.eq_ignore_ascii_case("!important")) {
        v = prefix.trim();
    }
    v.is_empty() || v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case("currentcolor") || v.eq_ignore_ascii_case("transparent") || v.eq_ignore_ascii_case("inherit")
}

fn svg_has_explicit_paint(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let Some(rel) = s[i..].find('<') else { break };
        i += rel;
        if let Some(next) = skip_markup_special(s, i) {
            i = next;
            continue;
        }
        let Some(end) = find_tag_end(s, i + 1) else { break };
        if b.get(i + 1) != Some(&b'/') {
            let mut ns = i + 1;
            while ns < end && b[ns].is_ascii_whitespace() {
                ns += 1;
            }
            let mut ne = ns;
            while ne < end && !b[ne].is_ascii_whitespace() && b[ne] != b'/' {
                ne += 1;
            }
            let tag = &s[ns..ne];
            if tag.eq_ignore_ascii_case("style") || tag.eq_ignore_ascii_case("image") || tag.eq_ignore_ascii_case("lineargradient") || tag.eq_ignore_ascii_case("radialgradient") {
                return true;
            }
            let attr_end = if end > ne && b[end - 1] == b'/' { end - 1 } else { end };
            for (name, val) in parse_xml_attrs(&s[ne..attr_end]) {
                if name.eq_ignore_ascii_case("fill") || name.eq_ignore_ascii_case("stroke") || name.eq_ignore_ascii_case("stop-color") {
                    if !is_uncolored_paint(val) {
                        return true;
                    }
                } else if name.eq_ignore_ascii_case("style") {
                    for decl in val.split(';') {
                        if let Some((k, v)) = decl.split_once(':') {
                            let k = k.trim();
                            if (k.eq_ignore_ascii_case("fill") || k.eq_ignore_ascii_case("stroke") || k.eq_ignore_ascii_case("stop-color")) && !is_uncolored_paint(v) {
                                return true;
                            }
                        }
                    }
                }
            }
        }
        i = end + 1;
    }
    false
}

fn run_handler(h: &ExternalHandler, src: &Path, tmp_dir: &Path, max: u32) -> Result<DynamicImage, String> {
    let out = tmp_dir.join(format!("plug_{}.png", fastrand::u64(..)));
    let argv = process::expand(
        &h.command,
        &[("input", src.to_string_lossy().to_string()), ("output", out.to_string_lossy().to_string()), ("size", max.to_string())],
    );
    let (prog, args) = argv.split_first().ok_or("empty command")?;
    let token = crate::core::api::programs::issue(&h.plugin_id);
    let img = match process::run_in(prog, args, None, Duration::from_millis(THUMBNAIL_TIMEOUT_MS), h.dir.as_deref(), &token.env) {
        Ok(r) if !out.exists() => Err(format!("handler wrote no image (exit {:?}): {}", r.status, r.stderr.trim())),
        Ok(_) => image::open(&out).map_err(|e| e.to_string()),
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_file(&out);
    img
}
