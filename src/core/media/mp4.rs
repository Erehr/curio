//! Fast ISO BMFF (`mp4`, `m4v`, `mov`, `3gp`) codec sniff from `moov`, avoiding a cold `ffprobe` spawn on common web-playable videos.
//! The probe is `None` for anything ambiguous (multiple tracks, 10-bit profiles of H.264, uncommon audio or malformed boxes) so `ffprobe` remains the authority.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::core::media::Probe;

const MAX_MOOV_BYTES: u64 = 16 << 20;
const MAX_TOP_BOXES: usize = 256;

/// Reads only the `moov` box of an MP4/MOV file and returns a `Probe` when every video and audio track is of a codec web views read.
pub(crate) fn quick_probe(path: &Path) -> Option<Probe> {
    let mut f = File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    let moov = read_moov(&mut f, file_len)?;
    parse_moov(&moov)
}

/// When the frames that need no other to be drawn show, in seconds, for a file that lists them. A jump to one of these reads and decodes a single frame, one between them all since the last.
pub(crate) fn keyframes(path: &Path) -> Option<Vec<f64>> {
    let mut f = File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    let moov = read_moov(&mut f, file_len)?;
    let trak = boxes(&moov).filter(|(k, _)| k == b"trak").map(|(_, t)| t).find(|t| find_box(t, b"mdia").and_then(|m| find_box(m, b"hdlr")).and_then(|h| h.get(8..12)) == Some(b"vide".as_slice()))?;
    let mdia = find_box(trak, b"mdia")?;
    let stbl = find_box(find_box(mdia, b"minf")?, b"stbl")?;
    let scale = timescale(find_box(mdia, b"mdhd")?)?;
    let (start, delay) = find_box(trak, b"edts").and_then(|e| find_box(e, b"elst")).map_or((0, 0.0), |e| edits(e, find_box(&moov, b"mvhd").and_then(timescale).unwrap_or(scale)));
    let mut decoded = Runs::of(find_box(stbl, b"stts")?);
    let mut shift = find_box(stbl, b"ctts").map(Runs::of);
    let listed = find_box(stbl, b"stss")?.get(8..)?.chunks_exact(4).map(|n| u64::from(be32(n)));
    listed.map(|n| {
        let (before, _) = decoded.at(n.checked_sub(1)?)?;
        let later = shift.as_mut().map_or(Some(0), |s| s.at(n - 1).map(|(_, v)| v))?;
        Some(((before + later - start) as f64 / scale + delay).max(0.0))
    }).collect()
}

/// When and where a phone or a camera recorded a video.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Recorded {
    /// the clock on the wall: `2024-05-01 14:33:21`
    pub at: Option<String>,
    /// latitude, longitude and metres above the sea
    pub place: Option<(f64, f64, Option<f64>)>,
}

/// Brands and boxes that only cameras write: Sony, Canon, Nikon, Panasonic, Fujifilm, GoPro, Samsung.
const CAMERA_BRANDS: &[&[u8; 4]] = &[b"XAVC", b"CAEP", b"niko", b"pana"];
const CAMERA_BOXES: &[&[u8; 4]] = &[b"CNTH", b"NCDT", b"PANA", b"MVTG", b"GPMF", b"FIRM", b"smta", b"\xa9mak", b"\xa9mod"];
/// From 1904, where the dates of these files begin, to 1970.
const EPOCH_1904: i64 = 2_082_844_800;

/// The date inside is when the file was written, so it counts only with something else in it from a phone or a camera: a clip saved by another program has its own.
pub(crate) fn recorded(path: &Path) -> Option<Recorded> {
    let mut f = File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    let mut head = [0u8; 12];
    f.read_exact(&mut head).ok()?;
    let moov = read_moov(&mut f, file_len)?;
    let udta = find_box(&moov, b"udta").unwrap_or_default();
    // phones write them in `moov` itself, FFmpeg a level below
    let notes: Vec<(String, String)> = [&moov, udta].into_iter().filter_map(|b| find_box(b, b"meta")).flat_map(notes).collect();
    let note = |key: &str| notes.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    // a length and a language come before the text
    let xyz = find_box(udta, b"\xa9xyz").and_then(|b| std::str::from_utf8(b.get(4..)?).ok());
    let place = note("com.apple.quicktime.location.ISO6709").or(xyz).and_then(place).or_else(|| find_box(udta, b"loci").and_then(located));
    let at = note("com.apple.quicktime.creationdate").and_then(|s| Some(s.get(..19)?.replace('T', " "))).filter(|s| crate::core::query::compile::parse_date_ms(s).is_some());
    let camera = || place.is_some() || notes.iter().any(|(k, _)| k.starts_with("com.android.") || k == "com.apple.quicktime.model") || CAMERA_BRANDS.iter().any(|b| head[8..] == b[..]) || boxes(udta).any(|(k, _)| CAMERA_BOXES.contains(&&k));
    let at = at.or_else(|| find_box(&moov, b"mvhd").filter(|_| camera()).and_then(written));
    Some(Recorded { at, place })
}

/// The date in `mvhd`, as the clock here showed it.
fn written(mvhd: &[u8]) -> Option<String> {
    let secs = if *mvhd.first()? == 1 { i64::from_be_bytes(mvhd.get(4..12)?.try_into().ok()?) } else { i64::from(be32(mvhd.get(4..8)?)) };
    let at = chrono::DateTime::from_timestamp(secs.checked_sub(EPOCH_1904)?, 0)?;
    // a camera whose clock was never set begins in 1904, 1970 or the year it was made
    let possible = at.timestamp() > 631_152_000 && at <= chrono::Utc::now() + chrono::Duration::days(1);
    possible.then(|| at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
}

/// The named texts in a `meta`, as phones write them: a list of names in `keys`, and values in `ilst` numbered by it.
fn notes(meta: &[u8]) -> Vec<(String, String)> {
    // MP4 has a version before what is in `meta`, QuickTime doesn't
    let meta = if meta.get(4..8) == Some(b"hdlr") { meta } else { meta.get(4..).unwrap_or_default() };
    let (Some(keys), Some(ilst)) = (find_box(meta, b"keys").and_then(|k| k.get(8..)), find_box(meta, b"ilst")) else { return vec![] };
    let names: Vec<String> = boxes(keys).map(|(_, name)| String::from_utf8_lossy(name).into_owned()).collect();
    let text = |b| find_box(b, b"data").and_then(|d| d.get(8..)).and_then(|t| std::str::from_utf8(t).ok());
    boxes(ilst).filter_map(|(n, b)| Some((names.get((be32(&n) as usize).checked_sub(1)?)?.clone(), text(b).unwrap_or_default().to_string()))).collect()
}

/// A place as ISO 6709 has it in degrees, `+52.2297+021.0122+110.000/`.
fn place(s: &str) -> Option<(f64, f64, Option<f64>)> {
    let s = s.split('/').next()?;
    let signs: Vec<usize> = s.match_indices(['+', '-']).map(|(i, _)| i).chain([s.len()]).collect();
    let mut parts = signs.windows(2).map(|w| s[w[0]..w[1]].trim());
    let (lat, lon) = (parts.next()?, parts.next()?);
    // more digits are degrees and minutes written together
    let degrees = |v: &str, digits: usize| v[1..].split('.').next().filter(|w| w.len() <= digits).and_then(|_| v.parse::<f64>().ok());
    Some((degrees(lat, 2)?, degrees(lon, 3)?, parts.next().and_then(|a| a.parse().ok())))
}

/// A place as 3GP has it: a version, a language, a name that ends in 0, what the place is to the video, and three numbers of 16 bits before and after the point.
fn located(loci: &[u8]) -> Option<(f64, f64, Option<f64>)> {
    let name = loci.get(6..)?;
    let at = name.get(name.iter().position(|b| *b == 0)? + 2..)?;
    let n = |i: usize| at.get(i..i + 4).map(|b| f64::from(be32(b) as i32) / 65536.0);
    // the height is always there, as 0 where it isn't known
    Some((n(4)?, n(0)?, n(8).filter(|m| *m != 0.0)))
}

/// The first cover among the tags of an MP4, a JPEG or PNG.
#[cfg(target_os = "android")]
pub(crate) fn cover(path: &Path) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    let moov = read_moov(&mut f, file_len)?;
    // a version comes before what is in `meta`, a type and a language before the picture
    let tags = find_box(find_box(find_box(&moov, b"udta")?, b"meta")?.get(4..)?, b"ilst")?;
    find_box(find_box(tags, b"covr")?, b"data")?.get(8..).map(<[u8]>::to_vec)
}

/// The kind and size of the box at the start, once all of it is there.
pub(crate) fn whole_box(b: &[u8]) -> Option<([u8; 4], usize)> {
    let kind = b.get(4..8)?.try_into().ok()?;
    let size = match be32(b) {
        1 => u64::from_be_bytes(b.get(8..16)?.try_into().ok()?),
        n => u64::from(n),
    };
    usize::try_from(size).ok().filter(|n| (8..=b.len()).contains(n)).map(|n| (kind, n))
}

/// The tracks of a fragmented file: their numbers, units in a second and which is the video.
#[derive(Default)]
pub(crate) struct Tracks(Vec<(u32, f64, bool)>);

/// `moov`: that box.
pub(crate) fn tracks(moov: &[u8]) -> Tracks {
    let one = |trak: &[u8]| {
        let (tkhd, mdia) = (find_box(trak, b"tkhd")?, find_box(trak, b"mdia")?);
        let id = be32(tkhd.get(if tkhd.first()? == &1 { 20 } else { 12 }..)?.get(..4)?);
        Some((id, timescale(find_box(mdia, b"mdhd")?)?, find_box(mdia, b"hdlr")?.get(8..12)? == b"vide"))
    };
    Tracks(boxes(moov).next().into_iter().flat_map(|(_, m)| boxes(m)).filter(|(k, _)| k == b"trak").filter_map(|(_, t)| one(t)).collect())
}

/// From when to when, in seconds, the video of a fragment shows, or its sound where it has no video. `moof`: that box.
pub(crate) fn span(moof: &[u8], tracks: &Tracks) -> Option<(f64, f64)> {
    let one = |traf: &[u8]| {
        let (tfhd, tfdt) = (find_box(traf, b"tfhd")?, find_box(traf, b"tfdt")?);
        let (id, flags) = (be32(tfhd.get(4..8)?), be32(tfhd.get(..4)?));
        let (_, scale, video) = *tracks.0.iter().find(|(n, ..)| *n == id)?;
        let at = 8 + if flags & 1 != 0 { 8 } else { 0 } + if flags & 2 != 0 { 4 } else { 0 };
        let each = if flags & 8 != 0 { be32(tfhd.get(at..at + 4)?) } else { 0 };
        let begins = if tfdt.first()? == &1 { i64::from_be_bytes(tfdt.get(4..12)?.try_into().ok()?) } else { i64::from(be32(tfdt.get(4..8)?)) };
        let lasts: u64 = boxes(traf).filter(|(k, _)| k == b"trun").filter_map(|(_, r)| samples_last(r, each)).sum();
        Some((video, begins as f64 / scale, (begins + lasts as i64) as f64 / scale))
    };
    let all: Vec<_> = boxes(moof).next().into_iter().flat_map(|(_, m)| boxes(m)).filter(|(k, _)| k == b"traf").filter_map(|(_, t)| one(t)).collect();
    all.iter().find(|(video, ..)| *video).or(all.first()).map(|(_, from, to)| (*from, *to))
}

/// How long the samples of a `trun` last together; `each` is for those that don't say.
fn samples_last(trun: &[u8], each: u32) -> Option<u64> {
    let (flags, count) = (be32(trun.get(..4)?), be32(trun.get(4..8)?) as usize);
    if flags & 0x100 == 0 {
        return Some(count as u64 * u64::from(each));
    }
    let at = 8 + if flags & 1 != 0 { 4 } else { 0 } + if flags & 4 != 0 { 4 } else { 0 };
    let size = [0x100, 0x200, 0x400, 0x800].iter().filter(|f| flags & **f != 0).count() * 4;
    Some(trun.get(at..)?.chunks_exact(size).take(count).map(|s| u64::from(be32(s))).sum())
}

/// Has the sound of the first fragment begin at 0: AAC begins a moment before, for which a web view's player has no number.
pub(crate) fn begin_at_zero(fragments: &mut [u8]) {
    let start = fragments.as_ptr() as usize;
    let moofs = boxes(fragments).take(1).filter(|(k, _)| k == b"moof").flat_map(|(_, m)| boxes(m)).filter(|(k, _)| k == b"traf");
    let early: Vec<usize> = moofs.filter_map(|(_, t)| find_box(t, b"tfdt")).filter(|d| d.first() == Some(&1) && d.get(4).is_some_and(|b| b & 0x80 != 0)).map(|d| d.as_ptr() as usize - start + 4).collect();
    for at in early {
        if let Some(number) = fragments.get_mut(at..at + 8) {
            number.fill(0);
        }
    }
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// Units in a second, from `mvhd` or `mdhd`, whose dates before it are longer in version 1.
fn timescale(b: &[u8]) -> Option<f64> {
    let at = if *b.first()? == 1 { 20 } else { 12 };
    Some(f64::from(be32(b.get(at..at + 4)?))).filter(|s| *s > 0.0)
}

/// Where in its media a track starts, and how many seconds later than the others.
fn edits(elst: &[u8], movie: f64) -> (i64, f64) {
    let long = elst.first() == Some(&1);
    let mut empty = 0;
    for e in elst.get(8..).unwrap_or_default().chunks_exact(if long { 20 } else { 12 }) {
        let (length, start) = if long { (u64::from(be32(e)) << 32 | u64::from(be32(&e[4..])), i64::from(be32(&e[8..])) << 32 | i64::from(be32(&e[12..]))) } else { (u64::from(be32(e)), i64::from(be32(&e[4..]) as i32)) };
        if start >= 0 {
            return (start, empty as f64 / movie);
        }
        empty += length;
    }
    (0, 0.0)
}

/// A table that gives a value for so many frames after each other (`stts`, `ctts`), read forwards.
struct Runs<'a> {
    left: std::slice::ChunksExact<'a, u8>,
    first: u64,
    count: u64,
    value: i64,
    sum: i64,
}

impl<'a> Runs<'a> {
    fn of(b: &'a [u8]) -> Self {
        Runs { left: b.get(8..).unwrap_or_default().chunks_exact(8), first: 0, count: 0, value: 0, sum: 0 }
    }

    /// The sum of the values before frame `n`, and its own.
    fn at(&mut self, n: u64) -> Option<(i64, i64)> {
        while n >= self.first + self.count {
            self.first += self.count;
            self.sum += self.count as i64 * self.value;
            let run = self.left.next()?;
            (self.count, self.value) = (u64::from(be32(run)), i64::from(be32(&run[4..]) as i32));
        }
        Some((self.sum + (n.checked_sub(self.first)?) as i64 * self.value, self.value))
    }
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
        b"hvc1" | b"hev1" => {
            let hvcc = find_box(children, b"hvcC")?;
            // how colors are stored, 1 for 4:2:0, then the bits of brightness and color beyond eight
            match (hvcc.get(16)? & 3, hvcc.get(17)? & 7, hvcc.get(18)? & 7) {
                (1, 0, 0) => Some(("hevc", "yuv420p")),
                (1, 2, 2) => Some(("hevc", "yuv420p10le")),
                _ => None,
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
        b"ac-3" => Some("ac3"),
        b"ec-3" => Some("eac3"),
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
