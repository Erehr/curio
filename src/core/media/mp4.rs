//! Fast ISO BMFF (`mp4`, `m4v`, `mov`, `3gp`) codec sniff from `moov`, avoiding a cold `ffprobe` spawn on common web-playable videos.
//! Returns `None` for anything ambiguous (multiple tracks, HEVC, 10-bit profiles, uncommon audio or malformed boxes) so `ffprobe` remains the authority.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::core::media::ffmpeg::Probe;

const MAX_MOOV_BYTES: u64 = 16 << 20;
const MAX_TOP_BOXES: usize = 256;

/// Reads only the `moov` box of an MP4/MOV file and returns a `Probe` when every video and audio track is an unambiguous 8-bit web codec.
pub(crate) fn quick_probe(path: &Path) -> Option<Probe> {
    let mut f = File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    let moov = read_moov(&mut f, file_len)?;
    parse_moov(&moov)
}

fn read_moov(f: &mut File, file_len: u64) -> Option<Vec<u8>> {
    let mut pos: u64 = 0;
    let mut head = [0u8; 8];
    for _ in 0..MAX_TOP_BOXES {
        if pos + 8 > file_len {
            return None;
        }
        f.seek(SeekFrom::Start(pos)).ok()?;
        f.read_exact(&mut head).ok()?;
        let raw_size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64;
        let kind = [head[4], head[5], head[6], head[7]];
        let (size, header) = match raw_size {
            0 => (file_len - pos, 8u64),
            1 => {
                if pos + 16 > file_len {
                    return None;
                }
                let mut ext = [0u8; 8];
                f.read_exact(&mut ext).ok()?;
                (u64::from_be_bytes(ext), 16u64)
            }
            n => (n, 8u64),
        };
        if size < header || pos.checked_add(size)? > file_len {
            return None;
        }
        if &kind == b"moov" {
            let body_len = size - header;
            if body_len > MAX_MOOV_BYTES {
                return None;
            }
            let mut buf = vec![0u8; body_len as usize];
            f.read_exact(&mut buf).ok()?;
            return Some(buf);
        }
        pos += size;
    }
    None
}

fn find_box<'a>(data: &'a [u8], want: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).find(|(k, _)| k == want).map(|(_, b)| b)
}

fn boxes(mut data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        if data.len() < 8 {
            return None;
        }
        let raw = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as u64;
        let kind = [data[4], data[5], data[6], data[7]];
        let (size, header) = match raw {
            0 => (data.len() as u64, 8usize),
            1 => {
                if data.len() < 16 {
                    return None;
                }
                let ext = u64::from_be_bytes([data[8], data[9], data[10], data[11], data[12], data[13], data[14], data[15]]);
                (ext, 16usize)
            }
            n => (n, 8usize),
        };
        let end = usize::try_from(size).ok()?;
        if end < header || end > data.len() {
            return None;
        }
        let body = &data[header..end];
        data = &data[end..];
        Some((kind, body))
    })
}

fn parse_moov(moov: &[u8]) -> Option<Probe> {
    let mut video_codec: Option<String> = None;
    let mut pix_fmt: Option<String> = None;
    let mut audio_codec: Option<String> = None;
    for (kind, trak) in boxes(moov) {
        if &kind != b"trak" {
            continue;
        }
        let mdia = find_box(trak, b"mdia")?;
        let hdlr = find_box(mdia, b"hdlr")?;
        let handler = hdlr.get(8..12)?;
        if handler != b"vide" && handler != b"soun" {
            continue;
        }
        let stsd = find_box(find_box(find_box(mdia, b"minf")?, b"stbl")?, b"stsd")?;
        if stsd.len() < 8 {
            return None;
        }
        let count = u32::from_be_bytes([stsd[4], stsd[5], stsd[6], stsd[7]]);
        if count != 1 {
            return None;
        }
        let (fourcc, entry) = boxes(&stsd[8..]).next()?;
        if handler == b"vide" {
            if video_codec.is_some() {
                return None;
            }
            let (vc, pf) = parse_video_entry(&fourcc, entry)?;
            video_codec = Some(vc.to_string());
            pix_fmt = Some(pf.to_string());
        } else {
            if audio_codec.is_some() {
                return None;
            }
            audio_codec = Some(parse_audio_entry(&fourcc, entry)?.to_string());
        }
    }
    if video_codec.is_none() && audio_codec.is_none() {
        return None;
    }
    Some(Probe { video_codec, pix_fmt, audio_codec, ..Default::default() })
}

fn parse_video_entry(fourcc: &[u8; 4], entry: &[u8]) -> Option<(&'static str, &'static str)> {
    // VisualSampleEntry has 78 fixed bytes after the 8-byte box header before its child configuration boxes.
    let children = entry.get(78..)?;
    match fourcc {
        b"avc1" | b"avc3" => {
            let avcc = find_box(children, b"avcC")?;
            // Profile IDC 66 (Baseline), 77 (Main), 88 (Extended) and 100 (High) are 8-bit 4:2:0; High 10/4:2:2/4:4:4 defer to ffprobe.
            if avcc.len() >= 2 && avcc[0] == 1 && matches!(avcc[1], 66 | 77 | 88 | 100) {
                Some(("h264", "yuv420p"))
            } else {
                None
            }
        }
        b"vp09" => {
            let vpcc = find_box(children, b"vpcC")?;
            if vpcc.len() >= 7 && vpcc[4] == 0 && (vpcc[6] >> 4) == 8 {
                Some(("vp9", "yuv420p"))
            } else {
                None
            }
        }
        b"av01" => {
            let av1c = find_box(children, b"av1C")?;
            if av1c.len() >= 4 && av1c[0] == 0x81 && (av1c[1] >> 5) == 0 && (av1c[2] & 0x40) == 0 {
                Some(("av1", "yuv420p"))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn parse_audio_entry(fourcc: &[u8; 4], entry: &[u8]) -> Option<&'static str> {
    match fourcc {
        b"mp4a" => {
            let ver = u16::from_be_bytes([*entry.get(8)?, *entry.get(9)?]);
            let offset = match ver {
                0 => 28,
                1 => 44,
                2 => 64,
                _ => return None,
            };
            let children = entry.get(offset..)?;
            let esds = find_box(children, b"esds").or_else(|| find_box(children, b"wave").and_then(|w| find_box(w, b"esds")))?;
            parse_esds_audio(esds.get(4..)?)
        }
        b"Opus" => Some("opus"),
        b"fLaC" => Some("flac"),
        _ => None,
    }
}

fn read_descr<'a>(data: &'a [u8]) -> Option<(u8, &'a [u8], &'a [u8])> {
    let tag = *data.first()?;
    let mut i = 1usize;
    let mut len = 0usize;
    for _ in 0..4 {
        let b = *data.get(i)?;
        i += 1;
        len = (len << 7) | (b & 0x7f) as usize;
        if b & 0x80 == 0 {
            let end = i.checked_add(len)?;
            return (end <= data.len()).then(|| (tag, &data[i..end], &data[end..]));
        }
    }
    None
}

fn parse_esds_audio(data: &[u8]) -> Option<&'static str> {
    let (tag, es, _) = read_descr(data)?;
    if tag != 0x03 || es.len() < 3 {
        return None;
    }
    let flags = es[2];
    let mut p = 3usize;
    if flags & 0x80 != 0 {
        p += 2;
    }
    if flags & 0x40 != 0 {
        let n = *es.get(p)? as usize;
        p += 1 + n;
    }
    if flags & 0x20 != 0 {
        p += 2;
    }
    let mut cur = es.get(p..)?;
    while !cur.is_empty() {
        let (t, body, rest) = read_descr(cur)?;
        if t == 0x04 {
            return match *body.first()? {
                0x40 | 0x66 | 0x67 | 0x68 => Some("aac"),
                0x69 | 0x6b => Some("mp3"),
                _ => None,
            };
        }
        cur = rest;
    }
    None
}
