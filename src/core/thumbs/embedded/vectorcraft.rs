//! VectorCraft documents: JSON, gzip-compressed when saved so, whose `preview` member is a PNG of the first artboard, as base64 (`"data"`) or as `"blob": [offset, length]` into the bytes after the JSON's end marker.
//! The preview comes before the document, so the start of the JSON is enough to find it.

use std::io::{BufReader, Read};
use std::path::Path;

use image::DynamicImage;

const START: u64 = 64 << 20;
/// Ends the JSON when bytes follow it; blob offsets count from just after it.
const BLOB_MAGIC: &[u8] = b"\n\0VCBLOBS\0";
const MAX_FILE: u64 = 1 << 30;

/// The file as one stream, unpacked when it is gzip.
fn open(path: &Path) -> Option<Box<dyn Read>> {
    let gz = super::head(path, 2)?.starts_with(&[0x1F, 0x8B]);
    let file = BufReader::new(std::fs::File::open(path).ok()?);
    Some(if gz { Box::new(flate2::read::GzDecoder::new(file).take(MAX_FILE)) } else { Box::new(file.take(MAX_FILE)) })
}

pub fn preview(path: &Path) -> Option<DynamicImage> {
    let mut json = Vec::new();
    open(path)?.take(START).read_to_end(&mut json).ok()?;
    let at = super::position(&json, b"\"preview\"")? + b"\"preview\"".len();
    // the member's object, up to its closing brace: base64 can't hold one
    let open_brace = at + json[at..].iter().take(16).position(|&c| c == b'{')?;
    let close = open_brace + json[open_brace..].iter().position(|&c| c == b'}')?;
    let member = &json[open_brace..close];
    if let Some(data) = string_after(member, b"\"data\"") {
        let b64: Vec<u8> = data.iter().copied().filter(|&c| c != b'\\').collect();
        return super::picture(&super::xml_base64(&b64)?);
    }
    let (offset, len) = blob_after(member)?;
    super::picture(&tail_bytes(path, offset, len)?)
}

fn string_after<'a>(b: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let at = super::position(b, key)? + key.len();
    let open = at + b[at..].iter().position(|&c| c == b'"')? + 1;
    let len = b[open..].iter().position(|&c| c == b'"')?;
    Some(&b[open..open + len])
}

fn blob_after(b: &[u8]) -> Option<(u64, u64)> {
    let at = super::position(b, b"\"blob\"")? + 6;
    let open = at + b[at..].iter().position(|&c| c == b'[')? + 1;
    let close = open + b[open..].iter().position(|&c| c == b']')?;
    let text = std::str::from_utf8(&b[open..close]).ok()?;
    let mut nums = text.split(',').map(|n| n.trim().parse::<u64>().ok());
    Some((nums.next()??, nums.next()??))
}

/// `len` bytes at `offset` after the end marker, which follows the JSON's last `}`, `]` or `"`.
fn tail_bytes(path: &Path, offset: u64, len: u64) -> Option<Vec<u8>> {
    if len == 0 || len > super::MAX_PICTURE {
        return None;
    }
    let mut r = open(path)?;
    let mut held: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 1 << 20];
    let after = loop {
        let n = r.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        let from = held.len().saturating_sub(BLOB_MAGIC.len() + 1);
        held.extend_from_slice(&chunk[..n]);
        let mut search = from;
        let found = loop {
            let Some(i) = super::position(&held[search..], BLOB_MAGIC) else { break None };
            let m = search + i;
            if m > 0 && matches!(held[m - 1], b'}' | b']' | b'"') {
                break Some(m);
            }
            search = m + 1;
        };
        if let Some(m) = found {
            break held.split_off(m + BLOB_MAGIC.len());
        }
        // keep only what could start the marker, and the byte before it
        let keep = held.len().min(BLOB_MAGIC.len() + 1);
        held.drain(..held.len() - keep);
    };
    let mut rest = std::io::Cursor::new(after).chain(r);
    std::io::copy(&mut (&mut rest).take(offset), &mut std::io::sink()).ok()?;
    let mut out = vec![0u8; len as usize];
    rest.read_exact(&mut out).ok()?;
    Some(out)
}
