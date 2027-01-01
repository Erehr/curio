//! Metadata extraction. Header-only probes run during scanning; deeper extraction (text
//! chunks, EXIF, AI-generation parameters) runs in the background metadata queue.
//! Extraction only reads files.

use std::collections::HashMap;
use std::io::BufReader;
use std::path::Path;

use crate::core::model::{FieldDef, FieldLink, FieldType, FieldValueMeta, RawValue};

// the entries of the kinds of files (`formats::plugin_id`), which read these fields from their own files
pub const EXIF_OWNER: &str = "builtin.format.image";
/// Fonts' facts belong to the Fonts entry.
pub const FONT_OWNER: &str = "builtin.format.font";
pub const AUDIO_OWNER: &str = "builtin.format.audio";
pub const VIDEO_OWNER: &str = "builtin.format.video";
pub const BOOK_OWNER: &str = "builtin.format.book";
pub const MODEL_OWNER: &str = "builtin.format.model";

/// Field schemas registered by the built-in extractors (they behave exactly like plugin schemas).
pub fn builtin_schemas() -> Vec<FieldDef> {
    let mk = |key: &str, label: &str, t: FieldType, owner: &str, widget: &str, desc: &str| {
        let mut f = FieldDef::new(key, label, t, owner);
        f.widget = widget.into();
        f.description = desc.into();
        f
    };
    let mut v = vec![
        mk("camera", "Camera", FieldType::Text, EXIF_OWNER, "row", ""),
        mk("lens", "Lens", FieldType::Text, EXIF_OWNER, "row", ""),
        mk("iso", "ISO", FieldType::Integer, EXIF_OWNER, "row", ""),
        mk("aperture", "Aperture", FieldType::Float, EXIF_OWNER, "row", "f-number"),
        mk("shutter", "Shutter", FieldType::Text, EXIF_OWNER, "row", "exposure time"),
        mk("focal_length", "Focal length", FieldType::Float, EXIF_OWNER, "row", "mm"),
        mk("taken_at", "Date taken", FieldType::DateTime, EXIF_OWNER, "row", ""),
        mk("artist", "Artist", FieldType::Text, EXIF_OWNER, "row", ""),
        mk("copyright", "Copyright", FieldType::Text, EXIF_OWNER, "row", ""),
        mk("gps_lat", "Latitude", FieldType::Float, EXIF_OWNER, "row", "Degrees, south negative"),
        mk("gps_lon", "Longitude", FieldType::Float, EXIF_OWNER, "row", "Degrees, west negative"),
        mk("gps_alt", "Altitude", FieldType::Float, EXIF_OWNER, "row", "Metres above sea level"),
        // what a video is about; most of it comes from plugins that look it up
        {
            let mut f = mk("title", "Title", FieldType::Text, VIDEO_OWNER, "row", "");
            f.filter_kind = "text".into();
            f
        },
        mk("artist", "Artist", FieldType::Text, VIDEO_OWNER, "row", ""),
        mk("actors", "Actor", FieldType::MultiSelect, VIDEO_OWNER, "", ""),
        mk("studio", "Studio", FieldType::Text, VIDEO_OWNER, "row", ""),
        mk("director", "Director", FieldType::Text, VIDEO_OWNER, "row", ""),
        mk("series", "Series", FieldType::Text, VIDEO_OWNER, "row", ""),
        mk("season", "Season", FieldType::Integer, VIDEO_OWNER, "row", ""),
        {
            let mut f = mk("series_index", "Number in series", FieldType::Float, VIDEO_OWNER, "row", "");
            f.pair = Some("series".into());
            f
        },
        {
            let mut f = mk("released", "Released", FieldType::Date, VIDEO_OWNER, "row", "");
            f.format = "year-date".into();
            f
        },
        {
            let mut f = mk("video_identifiers", "Video identifiers", FieldType::Text, VIDEO_OWNER, "row", "Such as imdb:tt0111161 or tmdb:278");
            f.filter_kind = "none".into();
            f.links.insert("imdb".into(), FieldLink { label: "IMDb".into(), url: "https://www.imdb.com/title/{value}/".into() });
            f.links.insert("tmdb".into(), FieldLink { label: "TMDB".into(), url: "https://www.themoviedb.org/movie/{value}".into() });
            f
        },
        mk("genre", "Genre", FieldType::MultiSelect, VIDEO_OWNER, "chips", ""),
        // how a video or a sound is encoded; sound files say theirs too
        mk("video_codec", "Video codec", FieldType::Text, VIDEO_OWNER, "row", "Such as H.264 or AV1"),
        mk("audio_codec", "Audio codec", FieldType::Text, VIDEO_OWNER, "row", "Such as AAC or Opus"),
        mk("frame_rate", "Frame rate", FieldType::Float, VIDEO_OWNER, "row", "Frames per second"),
        mk("bit_rate", "Bit rate (kb/s)", FieldType::Integer, VIDEO_OWNER, "row", "For the whole file"),
        mk("channels", "Channels", FieldType::Integer, VIDEO_OWNER, "row", "1 mono, 2 stereo, 6 surround"),
        mk("sample_rate", "Sample rate (Hz)", FieldType::Integer, VIDEO_OWNER, "row", ""),
        mk("taken_at", "Date taken", FieldType::DateTime, VIDEO_OWNER, "row", ""),
        mk("gps_lat", "Latitude", FieldType::Float, VIDEO_OWNER, "row", "Degrees, south negative"),
        mk("gps_lon", "Longitude", FieldType::Float, VIDEO_OWNER, "row", "Degrees, west negative"),
        mk("gps_alt", "Altitude", FieldType::Float, VIDEO_OWNER, "row", "Metres above sea level"),
        mk("audio_codec", "Audio codec", FieldType::Text, AUDIO_OWNER, "row", ""),
        mk("bit_rate", "Bit rate (kb/s)", FieldType::Integer, AUDIO_OWNER, "row", ""),
        mk("channels", "Channels", FieldType::Integer, AUDIO_OWNER, "row", ""),
        mk("sample_rate", "Sample rate (Hz)", FieldType::Integer, AUDIO_OWNER, "row", ""),
        {
            let mut f = mk("title", "Title", FieldType::Text, AUDIO_OWNER, "row", "");
            f.filter_kind = "text".into();
            f
        },
        mk("artist", "Artist", FieldType::Text, AUDIO_OWNER, "row", ""),
        mk("album", "Album", FieldType::Text, AUDIO_OWNER, "row", ""),
        mk("album_artist", "Album artist", FieldType::Text, AUDIO_OWNER, "row", ""),
        mk("track", "Track", FieldType::Integer, AUDIO_OWNER, "row", ""),
        mk("disc", "Disc", FieldType::Integer, AUDIO_OWNER, "row", ""),
        mk("year", "Year", FieldType::Integer, AUDIO_OWNER, "row", ""),
        mk("composer", "Composer", FieldType::Text, AUDIO_OWNER, "row", ""),
        {
            let mut f = mk("audio_identifiers", "Audio identifiers", FieldType::Text, AUDIO_OWNER, "row", "Such as musicbrainz:6b9a509f-6907-4a6e-9345-2f12da09ba4b");
            f.filter_kind = "none".into();
            f.links.insert("musicbrainz".into(), FieldLink { label: "MusicBrainz".into(), url: "https://musicbrainz.org/recording/{value}".into() });
            f.links.insert("musicbrainz-release".into(), FieldLink { label: "MusicBrainz album".into(), url: "https://musicbrainz.org/release/{value}".into() });
            f
        },
        mk("genre", "Genre", FieldType::MultiSelect, AUDIO_OWNER, "chips", ""),
    ];
    // some are only offered, kept once switched on in Settings › Fields
    #[allow(clippy::too_many_arguments)]
    let font = |key: &str, label: &str, t: FieldType, widget: &str, desc: &str, options: &[&str], indexed: bool, filter_kind: &str| {
        let mut f = mk(key, label, t, FONT_OWNER, widget, desc);
        f.options = options.iter().map(|o| o.to_string()).collect();
        f.indexed = indexed;
        f.filter_kind = filter_kind.into();
        f
    };
    v.extend([
        font("font_family", "Font family", FieldType::Text, "", "The family the font belongs to", &[], false, ""),
        font("font_style", "Font style", FieldType::Text, "", "The style within its family, such as Bold Italic", &[], true, ""),
        font("font_weight", "Font weight", FieldType::Integer, "", "100 (thin) to 900 (black); 400 is regular, 700 bold", &[], true, "list"),
        font("font_width", "Font width", FieldType::SingleSelect, "", "", &["Ultra condensed", "Extra condensed", "Condensed", "Semi condensed", "Normal", "Semi expanded", "Expanded", "Extra expanded", "Ultra expanded"], true, ""),
        font("font_class", "Font category", FieldType::SingleSelect, "", "Worked out from the font's own data and name; empty when neither tells", &crate::core::metadata::fonts::classify::ALL, true, ""),
        font("font_scripts", "Scripts", FieldType::MultiSelect, "list", "Writing systems the font has the letters for", &crate::core::metadata::fonts::scripts::all(), true, ""),
        font("font_axes", "Variable axes", FieldType::MultiSelect, "list", "What a variable font can change, such as its weight or width", &[], true, ""),
        font("glyphs", "Glyphs", FieldType::Integer, "", "", &[], false, ""),
        font("font_faces", "Faces", FieldType::Integer, "", "The fonts a collection file holds", &[], false, ""),
        font("designer", "Designer", FieldType::Text, "", "", &[], true, ""),
        font("foundry", "Foundry", FieldType::Text, "", "The company that made the font", &[], false, ""),
        font("font_version", "Font version", FieldType::Text, "", "", &[], false, ""),
        font("font_license", "Font license", FieldType::Text, "", "A common licence by its short name, such as OFL-1.1, else the first sentence of the font's own", &[], true, ""),
    ]);
    // Books, PDFs and comics: reading status and bibliographic fields
    let book = |key: &str, label: &str, t: FieldType, desc: &str| mk(key, label, t, BOOK_OWNER, "", desc);
    v.extend([
        {
            let mut f = book("read_state", "Reading status", FieldType::SingleSelect, "");
            f.options = ["unread", "want", "reading", "finished", "dropped"].into_iter().map(String::from).collect();
            for (k, lbl) in [("unread", "Not started"), ("want", "Want to read"), ("reading", "Reading"), ("finished", "Finished"), ("dropped", "Dropped")] {
                f.values.insert(k.into(), FieldValueMeta { label: lbl.into(), ..Default::default() });
            }
            f
        },
        book("read_progress", "Progress (%)", FieldType::Integer, ""),
        book("read_date", "Date read", FieldType::Date, ""),
        {
            let mut f = book("pages", "Pages", FieldType::Integer, "A PDF's or comic's pages; a book's as calibre counted them, its printed pages, or estimated at 1,500 characters of text a page");
            f.format = "number".into();
            f
        },
        {
            let mut f = book("words", "Words", FieldType::Integer, "");
            f.format = "number".into();
            f
        },
        {
            let mut f = book("title", "Title", FieldType::Text, "Title stored in the file");
            f.filter_kind = "text".into();
            f
        },
        book("author", "Author", FieldType::Text, "Writers, in the order the book names them"),
        book("series", "Series", FieldType::Text, ""),
        {
            let mut f = book("series_index", "Number in series", FieldType::Float, "");
            f.pair = Some("series".into());
            f
        },
        {
            let mut f = book("published", "Published", FieldType::Date, "");
            f.format = "year-date".into();
            f
        },
        book("publisher", "Publisher", FieldType::Text, ""),
        {
            let mut f = book("language", "Language", FieldType::Text, "Language code, such as en");
            f.format = "language".into();
            f
        },
        {
            let mut f = book("isbn", "ISBN", FieldType::Text, "");
            f.filter_kind = "none".into();
            f.link = Some("https://www.worldcat.org/isbn/{value}".into());
            f
        },
        {
            let mut f = book("identifiers", "Identifiers", FieldType::Text, "Such as isbn:9780140328721 or goodreads:4981");
            f.filter_kind = "none".into();
            for (k, lbl, url) in [
                ("isbn", "ISBN", "https://www.worldcat.org/isbn/{value}"),
                ("amazon", "Amazon", "https://www.amazon.com/dp/{value}"),
                ("goodreads", "Goodreads", "https://www.goodreads.com/book/show/{value}"),
            ] {
                f.links.insert(k.into(), FieldLink { label: lbl.into(), url: url.into() });
            }
            f
        },
        {
            let mut f = book("genre", "Genre", FieldType::MultiSelect, "");
            f.widget = "chips".into();
            f
        },
    ]);
    // 3D models: geometry, bounding dimensions in millimetres and material flags
    let model = |key: &str, label: &str, t: FieldType, desc: &str, indexed: bool, filter_group: &str| {
        let mut f = mk(key, label, t, MODEL_OWNER, "", desc);
        f.indexed = indexed;
        f.filter_group = (!filter_group.is_empty()).then(|| filter_group.to_string());
        f
    };
    v.extend([
        model("model_triangles", "Triangles", FieldType::Integer, "The faces of the model, counted as triangles", true, ""),
        model("model_width", "Width (mm)", FieldType::Float, "The model's width in millimetres; a file without a unit is taken as millimetres", true, "Model size (mm)"),
        model("model_depth", "Depth (mm)", FieldType::Float, "The model's depth in millimetres; a file without a unit is taken as millimetres", true, "Model size (mm)"),
        model("model_height", "Height (mm)", FieldType::Float, "The model's height in millimetres, along the axis the file stands on; a file without a unit is taken as millimetres", true, "Model size (mm)"),
        model("model_volume", "Volume (cm³)", FieldType::Float, "The model's volume in cubic centimetres, for models without holes; a file without a unit is taken as millimetres", true, ""),
        {
            let mut f = model("model_unit", "Model unit", FieldType::SingleSelect, "The unit the file declares; 3MF and glTF files declare one", true, "");
            f.options = ["µm", "mm", "cm", "m", "in", "ft"].into_iter().map(String::from).collect();
            f
        },
        model("model_textured", "Textured", FieldType::Boolean, "Its materials use pictures", true, ""),
        model("model_vertices", "Vertices", FieldType::Integer, "", false, ""),
        model("model_objects", "Objects", FieldType::Integer, "The separate objects or meshes the file holds", false, ""),
    ]);
    v
}

/// Header-only dimension probe (fast; used during scans).
pub fn probe_dims(path: &Path, ext: &str) -> Option<(i64, i64)> {
    if ext == "svg" {
        let data = crate::core::thumbs::decode::read_svg(path).ok()?;
        let tree = resvg::usvg::Tree::from_data(&data, &crate::core::thumbs::decode::svg_options(false)).ok()?;
        let s = tree.size();
        return Some((s.width().round() as i64, s.height().round() as i64));
    }
    let s = imagesize::size(path).ok()?;
    if s.width == 0 || s.height == 0 {
        return None;
    }
    let (w, h) = (s.width as i64, s.height as i64);
    if turned_by_exif(ext) && exif_swaps_dims(path) {
        Some((h, w))
    } else {
        Some((w, h))
    }
}

/// HEIC and AVIF say in themselves how they are turned, which `imagesize` follows; their EXIF only repeats it.
fn turned_by_exif(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "jfif" | "jpe" | "tif" | "tiff" | "webp" | "png")
}

/// Whether an earlier version, or the library an item came from, may have stored an upright picture with width and height swapped.
pub fn may_be_sideways(ext: &str) -> bool {
    turned_by_exif(ext) || matches!(ext, "heic" | "heif" | "hif" | "avif")
}

fn exif_swaps_dims(path: &Path) -> bool {
    read_exif(path)
        .and_then(|ex| ex.get_field(exif::Tag::Orientation, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)))
        .is_some_and(|o| (5..=8).contains(&o))
}

const MAX_PNG_TEXT_BYTES: usize = 8 << 20;
const MAX_PNG_TEXT_TOTAL: usize = 16 << 20;
// a picture's data alone can be tens of thousands of chunks
const MAX_PNG_CHUNKS: usize = 1 << 17;

fn inflate_zlib_capped(src: &[u8], cap: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(src).take(cap as u64 + 1).read_to_end(&mut out).ok()?;
    (out.len() <= cap).then_some(out)
}

fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// Where a PNG's last piece of picture begins, with `f` past the header of the first one, `len` long. Programs cut a picture into equal pieces, and going from one to the next has a hard disk search for each. None when they differ or are few; `f` is anywhere then.
fn last_png_piece(f: &mut std::fs::File, first: u64, len: usize) -> Option<u64> {
    use std::io::{Read, Seek, SeekFrom};
    let piece = len as u64 + 12;
    let most = f.metadata().ok()?.len().saturating_sub(first) / piece;
    if most < 4 {
        return None;
    }
    // the last piece is shorter and what follows it is small, so it is one of the last few that fit
    (most - 2..=most).rev().map(|n| first + n * piece).find(|at| {
        let mut hdr = [0u8; 8];
        f.seek(SeekFrom::Start(*at)).and_then(|_| f.read_exact(&mut hdr)).is_ok() && &hdr[4..] == b"IDAT" && u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize <= len
    })
}

/// Goes past a piece of a PNG's picture whose header was just read, past all but the last when it is the first.
fn skip_png_picture(f: &mut std::fs::File, len: usize, first: bool) -> std::io::Result<u64> {
    use std::io::{Seek, SeekFrom};
    let at = f.stream_position()? - 8;
    let last = if first { last_png_piece(f, at, len) } else { None };
    f.seek(SeekFrom::Start(last.unwrap_or(at + 12 + len as u64)))
}

pub fn png_text_chunks(path: &Path) -> Result<HashMap<String, String>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut sig = [0u8; 8];
    f.read_exact(&mut sig).map_err(|e| e.to_string())?;
    if &sig != b"\x89PNG\r\n\x1a\n" {
        return Err("not a PNG file".into());
    }
    let mut map = HashMap::new();
    let mut total = 0usize;
    let mut after_picture = false;
    for _ in 0..MAX_PNG_CHUNKS {
        let mut hdr = [0u8; 8];
        if f.read_exact(&mut hdr).is_err() {
            break;
        }
        let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
        let kind = &hdr[4..8];
        if kind == b"IEND" {
            break;
        }
        // some programs write their texts behind the picture; the ones in front count more
        if kind == b"IDAT" {
            if skip_png_picture(&mut f, len, !after_picture).is_err() {
                break;
            }
            after_picture = true;
            continue;
        }
        if matches!(kind, b"tEXt" | b"zTXt" | b"iTXt") && len <= MAX_PNG_TEXT_BYTES && total < MAX_PNG_TEXT_TOTAL {
            let mut body = vec![0u8; len];
            f.read_exact(&mut body).map_err(|e| e.to_string())?;
            let _ = f.seek(SeekFrom::Current(4));
            let remain = MAX_PNG_TEXT_TOTAL.saturating_sub(total).min(MAX_PNG_TEXT_BYTES);
            if let Some(nul) = body.iter().position(|&b| b == 0) {
                let key = latin1(&body[..nul]);
                let rest = &body[nul + 1..];
                let val = match kind {
                    b"tEXt" => (rest.len() <= remain).then(|| latin1(rest)),
                    b"zTXt" => rest.first().filter(|&&m| m == 0).and_then(|_| inflate_zlib_capped(&rest[1..], remain)).map(|b| latin1(&b)),
                    b"iTXt" => {
                        if rest.len() >= 2 {
                            let (flag, method) = (rest[0], rest[1]);
                            let after_lang = rest[2..].iter().position(|&b| b == 0).map(|i| &rest[2 + i + 1..]);
                            let text_bytes = after_lang.and_then(|s| s.iter().position(|&b| b == 0).map(|i| &s[i + 1..]));
                            match (flag, method, text_bytes) {
                                (0, _, Some(tb)) if tb.len() <= remain => String::from_utf8(tb.to_vec()).ok(),
                                (1, 0, Some(tb)) => inflate_zlib_capped(tb, remain).and_then(|b| String::from_utf8(b).ok()),
                                _ => None,
                            }
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(v) = val {
                    total = total.saturating_add(v.len());
                    if after_picture {
                        map.entry(key).or_insert(v);
                    } else {
                        map.insert(key, v);
                    }
                }
            }
        } else if f.seek(SeekFrom::Current(len as i64 + 4)).is_err() {
            break;
        }
    }
    Ok(map)
}

fn clean_exif_text(raw: &str) -> String {
    raw.trim_matches(|c: char| c == '"' || c == '\0' || c.is_whitespace()).to_string()
}

fn is_zero_lens_placeholder(s: &str) -> bool {
    let mut has_digit = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            if c != '0' {
                return false;
            }
            has_digit = true;
        } else if c.is_alphabetic() && !matches!(c.to_ascii_lowercase(), 'm' | 'f') {
            return false;
        }
    }
    has_digit
}

fn is_valid_exif_text(s: &str, camera_like: bool) -> bool {
    if !s.chars().any(|c| c.is_alphanumeric()) {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if matches!(lower.as_str(), "unknown" | "none" | "null" | "nil" | "n/a" | "undefined" | "unspecified" | "not defined" | "not specified" | "default" | "empty" | "unnamed") {
        return false;
    }
    if camera_like {
        if matches!(lower.as_str(), "na" | "true" | "false" | "no camera" | "no lens" | "unknown camera" | "unknown lens" | "default camera") {
            return false;
        }
        if s.chars().filter(|c| c.is_alphanumeric()).all(|c| c == '0') {
            return false;
        }
    }
    true
}

pub(crate) fn exif_fields(path: &Path) -> Vec<(String, RawValue)> {
    let mut out = Vec::new();
    let Some(ex) = read_exif(path) else { return out };
    let get = |tag: exif::Tag| ex.get_field(tag, exif::In::PRIMARY);
    let text = |tag: exif::Tag| -> Option<String> {
        let f = get(tag)?;
        let raw = match &f.value {
            exif::Value::Ascii(parts) => parts.iter().map(|p| clean_exif_text(&String::from_utf8_lossy(p))).find(|s| !s.is_empty()).unwrap_or_default(),
            _ => clean_exif_text(&f.display_value().to_string()),
        };
        Some(raw)
    };
    // ComfyUI saves WebP with its graphs as "prompt:{...}" and "workflow:{...}" in text tags, Make and Model among them: those aren't a camera
    let mut taken: Vec<exif::Tag> = vec![];
    for f in ex.fields().filter(|f| f.ifd_num == exif::In::PRIMARY) {
        let exif::Value::Ascii(parts) = &f.value else { continue };
        let Some(raw) = parts.first() else { continue };
        let t = String::from_utf8_lossy(raw);
        let Some((key, body)) = t.split_once(':') else { continue };
        let body = body.trim_start();
        if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && (body.starts_with('{') || body.starts_with('[')) && serde_json::from_str::<serde_json::Value>(body).is_ok() {
            taken.push(f.tag);
        }
    }
    let mut valid_camera_meta = false;
    let mut invalid_camera_meta = false;
    let mut camera_part = |tag: exif::Tag| -> String {
        if taken.contains(&tag) {
            return String::new();
        }
        let s = text(tag).unwrap_or_default();
        if s.is_empty() {
            String::new()
        } else if is_valid_exif_text(&s, true) {
            s
        } else {
            invalid_camera_meta = true;
            String::new()
        }
    };
    let make = camera_part(exif::Tag::Make);
    let model = camera_part(exif::Tag::Model);
    let cam = if make.is_empty() {
        model
    } else if model.is_empty() {
        make
    } else if model.to_ascii_lowercase().starts_with(&make.to_ascii_lowercase()) {
        model
    } else {
        format!("{make} {model}")
    };
    if !cam.is_empty() {
        out.push(("camera".into(), RawValue::text(cam)));
        valid_camera_meta = true;
    }
    if let Some(l) = text(exif::Tag::LensModel) {
        if !l.is_empty() {
            if is_valid_exif_text(&l, true) && !is_zero_lens_placeholder(&l) {
                out.push(("lens".into(), RawValue::text(l)));
                valid_camera_meta = true;
            } else {
                invalid_camera_meta = true;
            }
        }
    }
    if let Some(f) = get(exif::Tag::PhotographicSensitivity) {
        if let Some(v) = f.value.get_uint(0) {
            if v > 0 {
                out.push(("iso".into(), RawValue::Num(v as f64)));
                valid_camera_meta = true;
            } else {
                invalid_camera_meta = true;
            }
        }
    }
    let rational = |tag: exif::Tag| -> Option<f64> {
        match &get(tag)?.value {
            exif::Value::Rational(v) if !v.is_empty() => Some(v[0].to_f64()),
            _ => None,
        }
    };
    if let Some(v) = rational(exif::Tag::FNumber) {
        let rounded = (v * 10.0).round() / 10.0;
        if v.is_finite() && rounded > 0.0 {
            out.push(("aperture".into(), RawValue::Num(rounded)));
            valid_camera_meta = true;
        } else {
            invalid_camera_meta = true;
        }
    }
    if let Some(v) = rational(exif::Tag::FocalLength) {
        let rounded = (v * 10.0).round() / 10.0;
        if v.is_finite() && rounded > 0.0 {
            out.push(("focal_length".into(), RawValue::Num(rounded)));
            valid_camera_meta = true;
        } else {
            invalid_camera_meta = true;
        }
    }
    if let Some(f) = get(exif::Tag::ExposureTime) {
        let keep = match &f.value {
            exif::Value::Rational(v) if !v.is_empty() => {
                let r = v[0];
                let sec = r.to_f64();
                // 0/1, 0/0 and 1/0 are invalid; 1/1 (APEX 0) alongside placeholder/zeroed camera fields with no valid ones is a dummy EXIF block
                r.num > 0 && r.denom > 0 && sec.is_finite() && sec > 0.0 && !(r.num == r.denom && invalid_camera_meta && !valid_camera_meta)
            }
            _ => {
                let s = f.display_value().to_string();
                let s = s.trim();
                !s.is_empty() && s.chars().any(|c| c.is_ascii_digit() && c != '0')
            }
        };
        if keep {
            out.push(("shutter".into(), RawValue::text(f.display_value().to_string())));
        }
    }
    if let Some(s) = text(exif::Tag::DateTimeOriginal) {
        // "2024-01-02 10:11:12"
        let s = s.replacen(':', "-", 2);
        let year = s.get(..4).and_then(|y| y.parse::<u32>().ok()).unwrap_or(0);
        if year >= 1800 && crate::core::query::compile::parse_date_ms(&s).is_some() {
            out.push(("taken_at".into(), RawValue::text(s)));
        }
    }
    if let Some(a) = text(exif::Tag::Artist).filter(|s| is_valid_exif_text(s, false)) {
        out.push(("artist".into(), RawValue::text(a)));
    }
    if let Some(c) = text(exif::Tag::Copyright).filter(|s| is_valid_exif_text(s, false)) {
        out.push(("copyright".into(), RawValue::text(c)));
    }
    if let (Some(lat), Some(lon)) = (gps_degrees(get(exif::Tag::GPSLatitude), get(exif::Tag::GPSLatitudeRef), "S"), gps_degrees(get(exif::Tag::GPSLongitude), get(exif::Tag::GPSLongitudeRef), "W")) {
        let below = get(exif::Tag::GPSAltitudeRef).and_then(|f| f.value.get_uint(0)) == Some(1);
        out.extend(place_fields(lat, lon, rational(exif::Tag::GPSAltitude).map(|alt| if below { -alt } else { alt })));
    }
    out
}

pub(super) fn place_fields(lat: f64, lon: f64, alt: Option<f64>) -> Vec<(String, RawValue)> {
    // 0,0 is what cameras without a fix write
    if (lat == 0.0 && lon == 0.0) || lat.abs() > 90.0 || lon.abs() > 180.0 {
        return vec![];
    }
    let mut out = vec![("gps_lat".into(), RawValue::Num((lat * 1e6).round() / 1e6)), ("gps_lon".into(), RawValue::Num((lon * 1e6).round() / 1e6))];
    if let Some(alt) = alt.filter(|a| a.is_finite()) {
        out.push(("gps_alt".into(), RawValue::Num((alt * 10.0).round() / 10.0)));
    }
    out
}

/// Degrees, minutes and seconds as signed degrees; `negative` is the reference letter for south or west.
fn gps_degrees(f: Option<&exif::Field>, reference: Option<&exif::Field>, negative: &str) -> Option<f64> {
    let exif::Value::Rational(v) = &f?.value else { return None };
    let part = |i: usize| v.get(i).map(|r| r.to_f64()).filter(|x| x.is_finite()).unwrap_or(0.0);
    let deg = v.first()?.to_f64() + part(1) / 60.0 + part(2) / 3600.0;
    let flip = reference.is_some_and(|r| r.display_value().to_string().trim_matches('"').trim().eq_ignore_ascii_case(negative));
    deg.is_finite().then_some(if flip { -deg } else { deg })
}

/// The primary image's EXIF tags by name, for plugins that read what the built-in readers don't: text as text (comments in UTF-16 decoded), anything else as EXIF shows it; `None` without EXIF. Stops adding tags past `max_bytes` of text.
pub fn exif_tags(path: &Path, max_bytes: usize) -> Option<serde_json::Map<String, serde_json::Value>> {
    let ex = read_exif(path)?;
    let utf16 = |bytes: &[u8], le: bool| String::from_utf16_lossy(&bytes.chunks(2).map(|c| if le { u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)]) } else { u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]) }).collect::<Vec<u16>>());
    let mut out = serde_json::Map::new();
    let mut size = 0;
    for f in ex.fields().filter(|f| f.ifd_num == exif::In::PRIMARY) {
        let text = match (&f.value, f.tag.number()) {
            (exif::Value::Ascii(parts), _) => parts.iter().map(|p| String::from_utf8_lossy(p).to_string()).collect::<Vec<_>>().join("\n"),
            (exif::Value::Undefined(bytes, _), 0x9286) => {
                let body = bytes.get(8..).unwrap_or_default();
                if bytes.starts_with(b"UNICODE\0") {
                    // programs don't keep to the block's byte order; the reading with more ASCII wins, as even a Japanese prompt has some
                    let (be, le) = (utf16(body, false), utf16(body, true));
                    let ascii = |s: &str| s.chars().filter(char::is_ascii).count();
                    if ascii(&be) > ascii(&le) || (ascii(&be) == ascii(&le) && !ex.little_endian()) { be } else { le }
                } else {
                    String::from_utf8_lossy(body).to_string()
                }
            }
            (exif::Value::Byte(bytes), 0x9c9b..=0x9c9f) => utf16(bytes, true),
            _ => f.display_value().with_unit(&ex).to_string(),
        };
        let text = text.trim_end_matches('\0').to_string();
        size += text.len();
        if size > max_bytes {
            break;
        }
        let name = match f.tag.number() {
            0x9c9b => "XPTitle".to_string(),
            0x9c9c => "XPComment".to_string(),
            0x9c9d => "XPAuthor".to_string(),
            0x9c9e => "XPKeywords".to_string(),
            0x9c9f => "XPSubject".to_string(),
            n if f.tag.description().is_none() => format!("0x{n:04x}"),
            _ => f.tag.to_string(),
        };
        out.insert(name, serde_json::Value::String(text));
    }
    Some(out)
}

const EXIF_MAX_BYTES: usize = 16 << 20;
const EXIF_MAX_CHUNKS: usize = 4096;

/// Reads EXIF via seeking for PNG and WebP (avoiding full-file reads of image payloads), and via `kamadak-exif` for container formats.
fn read_exif(path: &Path) -> Option<exif::Exif> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 12];
    f.read_exact(&mut head).ok()?;
    if &head[..8] == b"\x89PNG\r\n\x1a\n" {
        f.seek(SeekFrom::Start(8)).ok()?;
        let raw = png_exif_from(&mut f)?;
        return exif::Reader::new().read_raw(without_child_links(raw)).ok();
    }
    if &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        let raw = webp_exif_from(&mut f)?;
        return exif::Reader::new().read_raw(without_child_links(raw)).ok();
    }
    f.seek(SeekFrom::Start(0)).ok()?;
    exif::Reader::new().read_from_container(&mut BufReader::new(f)).ok()
}

fn png_exif_from(f: &mut std::fs::File) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut in_picture = false;
    for _ in 0..EXIF_MAX_CHUNKS {
        let mut hdr = [0u8; 8];
        if f.read_exact(&mut hdr).is_err() {
            break;
        }
        let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
        match &hdr[4..8] {
            b"eXIf" => {
                if len > EXIF_MAX_BYTES {
                    return None;
                }
                let mut buf = vec![0u8; len];
                f.read_exact(&mut buf).ok()?;
                return Some(buf);
            }
            b"IEND" => return None,
            b"IDAT" => {
                skip_png_picture(f, len, !in_picture).ok()?;
                in_picture = true;
            }
            _ => {
                let skip = (len as i64).checked_add(4)?;
                f.seek(SeekFrom::Current(skip)).ok()?;
            }
        }
    }
    None
}

/// The EXIF chunk of a WebP file, as TIFF data, read by seeking RIFF chunks.
fn webp_exif_from(f: &mut std::fs::File) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    for _ in 0..EXIF_MAX_CHUNKS {
        let mut hdr = [0u8; 8];
        if f.read_exact(&mut hdr).is_err() {
            break;
        }
        let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
        if &hdr[..4] == b"EXIF" {
            if len > EXIF_MAX_BYTES {
                return None;
            }
            let mut buf = vec![0u8; len];
            f.read_exact(&mut buf).ok()?;
            return Some(buf.strip_prefix(b"Exif\0\0").map(ToOwned::to_owned).unwrap_or(buf));
        }
        let skip = (len as i64).checked_add((len & 1) as i64)?;
        f.seek(SeekFrom::Current(skip)).ok()?;
    }
    None
}

/// TIFF data whose Exif and GPS sub-IFDs claim a following IFD, which they can't have. Pillow writes such files (ComfyUI's WebP among them) and the EXIF reader refuses them whole, so those links are cut.
fn without_child_links(mut t: Vec<u8>) -> Vec<u8> {
    let be = t.starts_with(b"MM");
    let u16_at = |t: &[u8], i: usize| t.get(i..i + 2).map(|b| if be { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) });
    let u32_at = |t: &[u8], i: usize| t.get(i..i + 4).map(|b| if be { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) });
    let Some(ifd0) = u32_at(&t, 4).map(|o| o as usize) else { return t };
    let Some(count) = u16_at(&t, ifd0) else { return t };
    let mut children = vec![];
    for k in 0..count as usize {
        let e = ifd0 + 2 + 12 * k;
        if matches!(u16_at(&t, e), Some(0x8769) | Some(0x8825)) {
            if let Some(o) = u32_at(&t, e + 8) {
                children.push(o as usize);
            }
        }
    }
    for c in children {
        if let Some(n) = u16_at(&t, c) {
            let at = c + 2 + 12 * n as usize;
            if let Some(slot) = t.get_mut(at..at + 4) {
                slot.fill(0);
            }
        }
    }
    t
}

/// The length as whatever reads media here says it.
pub fn probe_duration(path: &Path) -> Option<f64> {
    crate::core::media::reader::probe(path).ok()?.duration
}

/// A codec as people know it, whichever reader named it: an MP4's own `avc1` and ffprobe's `h264` are both H.264, so one filter lists it once.
pub fn codec_label(raw: &str) -> String {
    let c = raw.trim().to_lowercase();
    let known = match c.as_str() {
        "avc" | "avc1" | "h264" => "H.264",
        "hevc" | "hvc1" | "hev1" | "h265" => "H.265",
        "vp8" => "VP8",
        "vp9" => "VP9",
        "av1" => "AV1",
        "mpeg4" => "MPEG-4",
        "mpeg2video" => "MPEG-2",
        "mpeg1video" => "MPEG-1",
        "prores" => "ProRes",
        "dnxhd" => "DNxHD",
        "theora" => "Theora",
        "mjpeg" => "Motion JPEG",
        "vc1" => "VC-1",
        "wmv1" | "wmv2" | "wmv3" => "WMV",
        "h263" => "H.263",
        "aac" | "mp4a" => "AAC",
        "mp3" | "mp3float" => "MP3",
        "mp2" => "MP2",
        "opus" => "Opus",
        "vorbis" => "Vorbis",
        "flac" => "FLAC",
        "alac" => "ALAC",
        "ac3" => "AC-3",
        "eac3" => "E-AC-3",
        "dts" => "DTS",
        "truehd" => "TrueHD",
        "wmav1" | "wmav2" | "wmapro" => "WMA",
        "ape" => "APE",
        "wavpack" => "WavPack",
        "speex" => "Speex",
        "musepack" | "mpc" => "Musepack",
        _ if c.starts_with("pcm") || c == "ulaw" || c == "alaw" => "PCM",
        _ => return raw.trim().to_uppercase(),
    };
    known.into()
}

/// How a video or sound is encoded, as field values; the bit rate is the whole file's, from its size and length, the same whichever reader measured the length.
pub fn encoding_fields(video_codec: Option<&str>, audio_codec: Option<&str>, fps: Option<f64>, channels: Option<i64>, sample_rate: Option<i64>, size: i64, duration: Option<f64>) -> Vec<(String, RawValue)> {
    let mut out = Vec::new();
    if let Some(c) = video_codec.filter(|c| !c.trim().is_empty()) {
        out.push(("video_codec".to_string(), RawValue::text(codec_label(c))));
    }
    if let Some(c) = audio_codec.filter(|c| !c.trim().is_empty()) {
        out.push(("audio_codec".to_string(), RawValue::text(codec_label(c))));
    }
    if let Some(f) = fps.filter(|f| f.is_finite() && *f > 0.0 && *f < 1000.0) {
        out.push(("frame_rate".to_string(), RawValue::Num((f * 1000.0).round() / 1000.0)));
    }
    if let Some(c) = channels.filter(|c| *c > 0) {
        out.push(("channels".to_string(), RawValue::Num(c as f64)));
    }
    if let Some(r) = sample_rate.filter(|r| *r > 0) {
        out.push(("sample_rate".to_string(), RawValue::Num(r as f64)));
    }
    if let Some(d) = duration.filter(|d| d.is_finite() && *d > 0.0) {
        if size > 0 {
            out.push(("bit_rate".to_string(), RawValue::Num((size as f64 * 8.0 / d / 1000.0).round())));
        }
    }
    out
}

// ------------------------------------------------------------------ animated images

/// Does this GIF, WebP or PNG have more than one frame? Only reads what it has to.
pub fn is_animated(path: &Path, ext: &str) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    if !matches!(ext, "gif" | "webp" | "png" | "apng") {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let mut head = [0u8; 12];
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    if &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return webp_is_animated(&mut f).unwrap_or(false);
    }
    if &head[0..4] == b"GIF8" {
        return gif_has_frames(&mut f).unwrap_or(false);
    }
    if &head[0..8] == b"\x89PNG\r\n\x1a\n" {
        let _ = f.seek(SeekFrom::Start(8));
        return png_is_animated(&mut f).unwrap_or(false);
    }
    false
}

fn skip_gif_subblocks<R: std::io::BufRead + std::io::Seek>(r: &mut R) -> Option<()> {
    for _ in 0..100_000 {
        let mut n = [0u8; 1];
        r.read_exact(&mut n).ok()?;
        if n[0] == 0 {
            return Some(());
        }
        r.seek(std::io::SeekFrom::Current(n[0] as i64)).ok()?;
    }
    None
}

fn gif_has_frames(f: &mut std::fs::File) -> Option<bool> {
    use std::io::{Read, Seek, SeekFrom};
    f.seek(SeekFrom::Start(6)).ok()?;
    let mut r = BufReader::new(f);
    let mut lsd = [0u8; 7];
    r.read_exact(&mut lsd).ok()?;
    if lsd[4] & 0x80 != 0 {
        let gct = 3i64 * (1i64 << ((lsd[4] & 0x07) + 1));
        r.seek(SeekFrom::Current(gct)).ok()?;
    }
    let mut frames = 0u32;
    for _ in 0..65_536 {
        let mut b = [0u8; 1];
        if r.read_exact(&mut b).is_err() {
            break;
        }
        match b[0] {
            0x3B => return Some(false),
            0x2C => {
                frames += 1;
                if frames >= 2 {
                    return Some(true);
                }
                let mut desc = [0u8; 9];
                r.read_exact(&mut desc).ok()?;
                if desc[8] & 0x80 != 0 {
                    let lct = 3i64 * (1i64 << ((desc[8] & 0x07) + 1));
                    r.seek(SeekFrom::Current(lct)).ok()?;
                }
                r.seek(SeekFrom::Current(1)).ok()?;
                skip_gif_subblocks(&mut r)?;
            }
            0x21 => {
                r.seek(SeekFrom::Current(1)).ok()?;
                skip_gif_subblocks(&mut r)?;
            }
            0x00 => {}
            _ => break,
        }
    }
    Some(false)
}

fn webp_is_animated(f: &mut std::fs::File) -> Option<bool> {
    use std::io::{Read, Seek, SeekFrom};
    for _ in 0..32 {
        let mut ch = [0u8; 8];
        if f.read_exact(&mut ch).is_err() {
            break;
        }
        let len = u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]) as i64;
        match &ch[0..4] {
            b"ANIM" | b"ANMF" => return Some(true),
            b"VP8X" if len >= 1 => {
                let mut flags = [0u8; 1];
                f.read_exact(&mut flags).ok()?;
                if flags[0] & 0x02 != 0 {
                    return Some(true);
                }
                let pad = len + (len & 1) - 1;
                if f.seek(SeekFrom::Current(pad)).is_err() {
                    break;
                }
                continue;
            }
            b"VP8 " | b"VP8L" => return Some(false),
            _ => {}
        }
        let skip = len + (len & 1);
        if f.seek(SeekFrom::Current(skip)).is_err() {
            break;
        }
    }
    Some(false)
}

fn png_is_animated(f: &mut std::fs::File) -> Option<bool> {
    use std::io::{Read, Seek, SeekFrom};
    // the animation chunk has to come before the first image data
    for _ in 0..4096 {
        let mut head = [0u8; 8];
        f.read_exact(&mut head).ok()?;
        match &head[4..8] {
            b"acTL" => return Some(true),
            b"IDAT" | b"IEND" => return Some(false),
            _ => {}
        }
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as i64;
        f.seek(SeekFrom::Current(len + 4)).ok()?;
    }
    Some(false)
}
