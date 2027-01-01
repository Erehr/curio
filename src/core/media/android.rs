//! Reads video, sound and pictures with Android's own decoders. They work in a process of their own (`DecoderService.kt` in `app/android/`), which a damaged file may hang or end and one too large for the memory may cost its life, and answer as FFmpeg does: into a pipe.
//! An answer is parts, each with its length before it, and ends with an empty one. The first is JSON.

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::sync::OnceLock;

use image::{DynamicImage, RgbaImage};
use parking_lot::RwLock;
use serde_json::{json, Value};

use crate::core::media::{Moment, Probe, NEEDS_FFMPEG};

/// The shell's way to the process.
pub(crate) struct Way {
    /// Has it answer into the pipe this end belongs to. Not while Android doesn't start it.
    pub(crate) ask: fn(&str, OwnedFd) -> bool,
    /// The answer was read, or isn't wanted any more.
    pub(crate) done: fn(),
    pub(crate) end: fn(),
}

static WAY: OnceLock<Way> = OnceLock::new();

/// The app gives it as it starts.
pub(crate) fn begin(way: Way) {
    let _ = WAY.set(way);
}

pub(crate) fn ready() -> bool {
    WAY.get().is_some()
}

/// Silent for so long, it hangs. The largest pictures and videos take some seconds.
const SILENT_MS: i32 = 30_000;

/// Shared by all who ask, and held alone for a file that got no answer among others: a phone has few decoders to give at once, and another file may have ended the process.
static ASKING: RwLock<()> = RwLock::new(());

/// Why there is no answer, or no whole one.
enum Cut {
    Refused,
    /// The process ended.
    Ended,
    Silent,
    Said(String),
}

struct Answer(File);

impl Answer {
    fn fill(&mut self, buf: &mut [u8]) -> Result<(), Cut> {
        let mut at = 0;
        while at < buf.len() {
            let mut waits = libc::pollfd { fd: self.0.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            match unsafe { libc::poll(&mut waits, 1, SILENT_MS) } {
                0 => return Err(Cut::Silent),
                n if n < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted => return Err(Cut::Ended),
                n if n < 0 => continue,
                _ => {}
            }
            match self.0.read(&mut buf[at..]) {
                Ok(0) | Err(_) => return Err(Cut::Ended),
                Ok(n) => at += n,
            }
        }
        Ok(())
    }

    /// The next part, or none after the last.
    fn part(&mut self) -> Result<Option<Vec<u8>>, Cut> {
        let mut len = [0; 4];
        self.fill(&mut len)?;
        let len = u32::from_be_bytes(len) as usize;
        if len == 0 {
            return Ok(None);
        }
        let mut part = vec![0; len];
        self.fill(&mut part)?;
        Ok(Some(part))
    }

    /// A picture: its width and height, then its pixels.
    fn picture(&mut self) -> Result<DynamicImage, Cut> {
        let mut size = [0; 8];
        let mut pixels = self.part()?.ok_or_else(|| Cut::Said("there is no picture in it".into()))?;
        if pixels.len() > 8 {
            size.copy_from_slice(&pixels[..8]);
            pixels.drain(..8);
        }
        let side = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        crate::core::thumbs::decode::unpremultiply(&mut pixels);
        RgbaImage::from_raw(side(&size), side(&size[4..]), pixels).map(DynamicImage::ImageRgba8).ok_or(Cut::Ended)
    }
}

fn pipe() -> io::Result<(File, OwnedFd)> {
    let mut ends = [0; 2];
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // a thumbnail's pixels are a megabyte
    unsafe { libc::fcntl(ends[1], libc::F_SETPIPE_SZ, 1 << 20) };
    Ok(unsafe { (File::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) })
}

/// Asks for `what` of a file and has `take` read what follows the first part, once more from the start when that fails.
fn ask<T>(what: Value, take: impl Fn(&Value, &mut Answer) -> Result<T, Cut>) -> Result<T, String> {
    let way = WAY.get().ok_or(NEEDS_FFMPEG)?;
    let asked = what.to_string();
    let once = || {
        let (from, to) = pipe().map_err(|e| Cut::Said(e.to_string()))?;
        let mut answer = Answer(from);
        let got = if (way.ask)(&asked, to) {
            answer.part().and_then(|said| {
                let said: Value = serde_json::from_slice(&said.unwrap_or_default()).unwrap_or_default();
                match said["error"].as_str() {
                    Some(why) => Err(Cut::Said(why.into())),
                    None => take(&said, &mut answer),
                }
            })
        } else {
            Err(Cut::Refused)
        };
        if matches!(got, Err(Cut::Silent)) {
            (way.end)();
        }
        (way.done)();
        got
    };
    let mut got = {
        let _one = ASKING.read();
        once()
    };
    if got.is_err() && !matches!(got, Err(Cut::Refused)) {
        let _alone = ASKING.write();
        got = once();
    }
    got.map_err(|cut| match cut {
        Cut::Refused => NEEDS_FFMPEG.into(),
        Cut::Ended => "Android's decoders ended over this file".into(),
        Cut::Silent => "Android's decoders didn't answer".into(),
        Cut::Said(why) => why,
    })
}

/// FFmpeg's name for what Android calls by its media type, or that type's own.
fn codec(mime: &str) -> String {
    let name = mime.split_once('/').map_or(mime, |(_, n)| n);
    match name {
        "avc" => "h264",
        "dolby-vision" => "hevc",
        "av01" => "av1",
        "x-vnd.on2.vp8" => "vp8",
        "x-vnd.on2.vp9" => "vp9",
        "mp4v-es" => "mpeg4",
        "mpeg2" => "mpeg2video",
        "3gpp" if mime.starts_with("video") => "h263",
        "3gpp" => "amr_nb",
        "amr-wb" => "amr_wb",
        "mp4a-latm" => "aac",
        "mpeg" => "mp3",
        "mpeg-L2" => "mp2",
        "raw" => "pcm_s16le",
        "g711-alaw" => "alaw",
        "g711-mlaw" => "ulaw",
        "eac3-joc" => "eac3",
        "vnd.dts" => "dts",
        other => other,
    }
    .into()
}

fn probed(said: &Value) -> Probe {
    let text = |key: &str| said[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let (width, height, rotation) = (said["width"].as_i64(), said["height"].as_i64(), said["rotation"].as_i64().unwrap_or(0).rem_euclid(360));
    let (width, height) = if rotation % 180 == 90 { (height, width) } else { (width, height) };
    Probe {
        width,
        height,
        duration: said["duration"].as_f64(),
        rotation,
        video_codec: text("video").map(|m| codec(&m)),
        audio_codec: text("audio").map(|m| codec(&m)),
        fps: said["fps"].as_f64(),
        channels: said["channels"].as_i64(),
        sample_rate: said["sample_rate"].as_i64(),
        title: text("title"),
        artist: text("artist"),
        ..Default::default()
    }
}

pub(crate) fn probe(src: &Path) -> Result<Probe, String> {
    ask(json!({"what": "probe", "file": src.to_string_lossy()}), |said, _| Ok(probed(said)))
}

/// A video's frame, no larger than `max`, and what the video is.
pub(crate) fn frame(src: &Path, _: &Path, max: u32, moment: Moment) -> Result<(DynamicImage, Probe), String> {
    let at = match moment {
        Moment::Opening => Some(0.0),
        Moment::Later => None,
        Moment::At(t) => Some(t),
    };
    ask(json!({"what": "frame", "file": src.to_string_lossy(), "max": max, "at": at, "now": matches!(moment, Moment::At(_))}), |said, answer| Ok((answer.picture()?, probed(said))))
}

/// What stands for a video: the cover an MP4 carries, then `true`, or the frame a player opens with.
pub(crate) fn opening(src: &Path, tmp: &Path, max: u32) -> Result<(DynamicImage, Probe, bool), String> {
    let cover = super::mp4::cover(src).and_then(|bytes| image::load_from_memory(&bytes).ok()).filter(super::worth_showing);
    if let Some(img) = cover {
        return Ok((img, probe(src)?, true));
    }
    frame(src, tmp, max, Moment::Opening).map(|(img, p)| (img, p, false))
}

/// A picture Android reads, as HEIC and AVIF, no larger than `max`.
pub(crate) fn picture(src: &Path, _: &Path, max: u32) -> Result<DynamicImage, String> {
    ask(json!({"what": "picture", "file": src.to_string_lossy(), "max": max}), |_, answer| answer.picture())
}

/// Whether the viewer has its copy from `copy`.
pub(crate) fn copies(ext: &str) -> bool {
    matches!(ext, "heic" | "heif" | "hif" | "avif")
}

/// The same as a file the web view shows, with the colours and the brightness for bright screens it has.
pub(crate) fn copy(src: &Path, max: u32) -> Result<Vec<u8>, String> {
    ask(json!({"what": "copy", "file": src.to_string_lossy(), "max": max, "now": true}), |_, answer| {
        let mut all = vec![];
        while let Some(mut part) = answer.part()? {
            all.append(&mut part);
        }
        Ok(all)
    })
}

/// Several frames at `times` seconds as `side` × `side` grey pixels, the picture squeezed to that square.
pub(crate) fn gray_frames(src: &Path, times: &[f64], side: u32) -> Result<Vec<Vec<u8>>, String> {
    ask(json!({"what": "frames", "file": src.to_string_lossy(), "max": side * 4, "times": times}), |_, answer| {
        times.iter().map(|_| Ok(answer.picture()?.resize_exact(side, side, image::imageops::FilterType::Triangle).into_luma8().into_raw())).collect()
    })
}

/// The sound of a file as one channel of 16-bit samples at `rate`, or its first `seconds`: each piece goes to `each` as it is decoded.
pub(crate) fn sound<S>(src: &Path, rate: u32, seconds: Option<u32>, begin: impl Fn() -> S, each: impl Fn(&mut S, &[u8])) -> Result<S, String> {
    ask(json!({"what": "sound", "file": src.to_string_lossy(), "seconds": seconds, "now": seconds.is_none()}), |said, answer| {
        let (from, channels) = (said["rate"].as_f64().unwrap_or(0.0), said["channels"].as_u64().unwrap_or(0) as usize);
        if from <= 0.0 || channels == 0 {
            return Err(Cut::Said("could not read the sound".into()));
        }
        let (mut kept, mut lower) = (begin(), Lower::new(from / f64::from(rate), channels));
        while let Some(part) = answer.part()? {
            each(&mut kept, &lower.feed(&part));
        }
        Ok(kept)
    })
}

/// Sound brought to one channel and another rate: a sample is the mean of what it stands for.
struct Lower {
    channels: usize,
    /// How many of the old samples a new one stands for.
    step: f64,
    left: f64,
    sum: f64,
}

impl Lower {
    fn new(step: f64, channels: usize) -> Lower {
        Lower { channels, step, left: step, sum: 0.0 }
    }

    fn feed(&mut self, pcm: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity((pcm.len() as f64 / self.channels as f64 / self.step) as usize + 4);
        for together in pcm.chunks_exact(2 * self.channels) {
            let value = together.chunks_exact(2).map(|b| f64::from(i16::from_le_bytes([b[0], b[1]]))).sum::<f64>() / self.channels as f64;
            let mut width = 1.0;
            while width >= self.left {
                out.extend((((self.sum + value * self.left) / self.step).round() as i16).to_le_bytes());
                width -= self.left;
                (self.left, self.sum) = (self.step, 0.0);
            }
            self.sum += value * width;
            self.left -= width;
        }
        out
    }
}
