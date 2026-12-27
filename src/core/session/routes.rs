//! A library's pictures, media and text by the addresses front ends ask for them, which `web/src/platform/fileUrls.js` builds; how an answer travels is the front end's own.

use std::path::PathBuf;

use crate::core::media::live;
use crate::core::media::player::Player;
use crate::core::session::media::{self, Conversion, Full, MediaError};
use crate::core::session::Session;
use crate::core::thumbs::raw::RawPreviewMode;

pub(crate) enum Found {
    /// Made for the asking, or small enough to read whole.
    Bytes {
        body: Vec<u8>,
        mime: &'static str,
        /// Which picture of a camera file it shows.
        raw_source: Option<&'static str>,
        /// The address names a version, so it always means these bytes.
        versioned: bool,
    },
    /// A file sent whole or in the parts asked for.
    File { path: PathBuf, mime: String, versioned: bool },
}

impl Found {
    /// A video FFmpeg converted.
    pub(crate) fn converted(path: PathBuf) -> Found {
        Found::File { path, mime: "video/mp4".into(), versioned: false }
    }

    /// Some of one that is being converted (`live`).
    pub(crate) fn part(body: Vec<u8>) -> Found {
        Found::Bytes { body, mime: "application/octet-stream", raw_source: None, versioned: false }
    }
}

/// The largest SVG whose colours are matched to the theme.
const TINTED_SVG: u64 = 32 << 20;

/// A video that has to be converted.
pub(crate) enum ToConvert {
    /// All of it, before there is an answer.
    Whole(Conversion),
    /// What is there from these seconds on, while the rest is made, or only word of it.
    Part(Conversion, f64, bool),
}

/// As `find_ready`, but a video that has to be converted first is converted here, however long that takes.
pub(crate) fn find(s: &Session, path: &str, query: &str, ranged: bool) -> Result<Found, MediaError> {
    find_ready(s, path, query, ranged)?.or_else(|wanted| match wanted {
        ToConvert::Whole(c) => c.run(&std::sync::atomic::AtomicBool::new(false)).map(Found::converted).map_err(MediaError::Unreadable),
        ToConvert::Part(c, from, still) => {
            c.begin();
            Ok(Found::part(c.part(from, still)))
        }
    })
}

/// What `path` (`/t/<uid>/<ver>`, `/f/<id>`…) with `query` names, or the conversion it needs first. `ranged`: only a part of a file is asked for.
pub(crate) fn find_ready(s: &Session, path: &str, query: &str, ranged: bool) -> Result<Result<Found, ToConvert>, MediaError> {
    let asked = |key: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v));
    let versioned = asked("v").is_some();
    let raw_mode = RawPreviewMode::parse(asked("raw"));
    let bytes = |body: Vec<u8>, mime, versioned| Found::Bytes { body, mime, raw_source: None, versioned };
    let raw_picture = |(body, raw_source): (Vec<u8>, _)| Found::Bytes { mime: media::picture_mime(&body), body, raw_source, versioned };
    let id = |id: &str| id.parse().unwrap_or(0);
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let found = match parts.as_slice() {
        // /t/<uid>/<ver> — thumbnail
        ["t", uid, ver] => media::thumbnail(s, uid, ver.parse().unwrap_or(0)).map(bytes_of_picture).ok_or(MediaError::NotFound),
        // /p/<id>/<size> — scaled preview (progressive loading of large images)
        ["p", item, size] => {
            let (body, raw_source, stands_in) = media::preview_with_raw(s, id(item), size.parse().unwrap_or(2048).clamp(256, 8192), raw_mode)?;
            // the next try may succeed, as Android's decoders refuse when memory is short
            Ok(Found::Bytes { mime: media::picture_mime(&body), body, raw_source, versioned: versioned && !stands_in })
        }
        // /w/<id> — loudness peaks of a sound, for waveforms
        ["w", item] => media::waveform(s, id(item)).map(|b| bytes(b, "application/octet-stream", false)),
        // /f/<id> — the original, or a full-size decoded copy for formats a web view can't show
        ["f", item] => match media::full_with_raw(s, id(item), raw_mode, web_view_shows)? {
            Full::File(path, "image/svg+xml") if !ranged => match asked("fg").filter(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit())) {
                Some(fg) if std::fs::metadata(&path).is_ok_and(|m| m.len() <= TINTED_SVG) => {
                    let raw = std::fs::read(&path).map_err(|_| MediaError::NotFound)?;
                    Ok(bytes(crate::core::thumbs::decode::tint_svg(&raw, fg), "image/svg+xml", versioned))
                }
                _ => Ok(Found::File { path, mime: "image/svg+xml".into(), versioned }),
            },
            Full::File(path, mime) => Ok(Found::File { path, mime: mime.into(), versioned }),
            Full::Decoded(b, raw_source) => Ok(raw_picture((b, raw_source))),
        },
        // /o/<id> — the original as it is, to keep
        ["o", item] => media::original(s, id(item)).map(|(path, mime)| Found::File { path, mime: mime.into(), versioned }).ok_or(MediaError::NotFound),
        // /v/<id>?plays= — video or audio for a player that reads what the address says (the original when that is enough, else a cached converted copy); /v/<id>/compat forces a re-encoded copy after a player error
        ["v", item] => return playable(s, item, query, false),
        ["v", item, "compat"] => return playable(s, item, query, true),
        // /v/<id>/from/<seconds>, /v/<id>/compat/from/<seconds> — the pieces of a copy that is being made, from there on, or word that /v/<id> plays by itself (`live`); with still=1 only word of how it goes
        ["v", item, "from", at] => return part(s, item, query, false, at),
        ["v", item, "compat", "from", at] => return part(s, item, query, true, at),
        // /v/<id>/keys — when the keyframes of what /v/<id> plays show, in seconds, as JSON; null where the file doesn't say
        ["v", item, "keys"] => match playable(s, item, query, false)? {
            Ok(Found::File { path, .. }) => Ok(bytes(serde_json::to_vec(&crate::core::media::mp4::keyframes(&path)).unwrap_or_default(), "application/json", false)),
            _ => Err(MediaError::NotFound),
        },
        // /x/<id>[/<bytes>|/thumb] — text content (txt, md, json, code), capped at 4 MB; the grid asks for what a thumbnail reads
        ["x", item] | ["x", item, _] => {
            let cap = match parts.get(2).copied() {
                Some("thumb") => crate::core::consts::TEXT_THUMB_BYTES,
                other => other.and_then(|n| n.parse().ok()).unwrap_or(media::TEXT_CAP),
            };
            media::text(s, id(item), cap).map(|b| bytes(b, "text/plain; charset=utf-8", false))
        }
        // /a/<id>/<size>/<name...> — one entry of a ZIP/CBZ/EPUB/7z/CB7 archive, scaled when size > 0
        ["a", item, size, rest @ ..] if !rest.is_empty() => {
            let name = crate::core::plugins::pages::percent_decode(&rest.join("/")).ok_or(MediaError::NotFound)?;
            media::archive_entry(s, id(item), &name, size.parse().unwrap_or(0)).map(|(mime, b)| bytes(b, mime, versioned)).ok_or(MediaError::NotFound)
        }
        // /m/<id>/<rel...> — a 3D model and its grouped members or sibling materials, buffers and textures
        ["m", item, rest @ ..] if !rest.is_empty() => {
            let path = media::model_file(s, id(item), &rest.join("/")).ok_or(MediaError::NotFound)?;
            Ok(Found::File { mime: crate::core::plugins::pages::page_mime(&path).into(), path, versioned })
        }
        _ => Err(MediaError::NotFound),
    };
    found.map(Ok)
}

fn bytes_of_picture(body: Vec<u8>) -> Found {
    Found::Bytes { mime: media::picture_mime(&body), body, raw_source: None, versioned: true }
}

/// The playable file for `/v/<id>`, the conversion it needs, or why there is none.
fn playable(s: &Session, id: &str, query: &str, compat: bool) -> Result<Result<Found, ToConvert>, MediaError> {
    Ok(media::playable(s, id.parse().unwrap_or(0), &Player::asked(query), compat)?.map(|(path, mime)| Found::File { path, mime, versioned: false }).map_err(ToConvert::Whole))
}

fn part(s: &Session, id: &str, query: &str, compat: bool, at: &str) -> Result<Result<Found, ToConvert>, MediaError> {
    let at = at.parse().ok().filter(|at: &f64| at.is_finite() && *at >= 0.0).ok_or(MediaError::NotFound)?;
    let copy = media::to_watch(s, id.parse().unwrap_or(0), &Player::asked(query), compat)?;
    Ok(copy.map_or_else(|| Ok(Found::part(live::plain())), |c| Err(ToConvert::Part(c, at, query.split('&').any(|q| q == "still=1")))))
}

/// Extensions the web view draws or plays itself, or that the window's readers and font samples read in ranges; the rest are decoded for it.
fn web_view_shows(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "jfif" | "jpe" | "png" | "apng" | "gif" | "webp" | "avif" | "svg" | "bmp" | "ico")
        || matches!(ext, "mp4" | "webm" | "m4v" | "mp3" | "wav" | "ogg" | "oga" | "m4a" | "flac" | "aac" | "opus" | "pdf")
        // books and comics read in ranges by the built-in reader
        || matches!(ext, "epub" | "fb2" | "fbz" | "mobi" | "azw3" | "azw" | "prc" | "cbz" | "cb7" | "zip")
        // the list's font samples load the file itself
        || matches!(ext, "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2")
        // the text viewer unpacks a saved page's parts itself, past the text's limit
        || matches!(ext, "mhtml" | "mht")
}

/// What a library's own file may do when it is opened as a page: draw, and nothing else.
pub(crate) const FILE_POLICY: &str = "sandbox; default-src 'none'; style-src 'unsafe-inline'";

/// Whether a browser would run what is inside such a file.
pub(crate) fn is_active(mime: &str) -> bool {
    mime.contains("svg") || mime.contains("html") || mime.contains("xml")
}

/// The span a `Range` header asks for and whether its end was left open: `Ok(None)` without one, `Err` when it lies outside the file.
pub(crate) fn byte_range(range: Option<&str>, len: u64) -> Result<Option<(u64, u64, bool)>, ()> {
    let Some(r) = range.and_then(|r| r.trim().strip_prefix("bytes=")) else { return Ok(None) };
    let Some((a, b)) = r.split_once('-') else { return Ok(None) };
    let (start, end, open) = if a.is_empty() {
        let n: u64 = b.trim().parse().map_err(|_| ())?;
        (len.saturating_sub(n), len.saturating_sub(1), false)
    } else {
        let start: u64 = a.trim().parse().map_err(|_| ())?;
        let open = b.trim().is_empty();
        let end = if open { len.saturating_sub(1) } else { b.trim().parse::<u64>().map_err(|_| ())?.min(len.saturating_sub(1)) };
        (start, end, open)
    };
    if len == 0 || start > end || start >= len {
        return Err(());
    }
    Ok(Some((start, end, open)))
}
