//! What a device's player reads, as its page asked it (`web/src/platform/player.js`), which decides whether a video or sound plays as it is or is converted first.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use parking_lot::RwLock;

use crate::core::media::Probe;

/// Codecs by the names FFmpeg gives them, with `-10` where ten bits make a color, and `mkv` for that container.
#[derive(Clone)]
pub struct Player(Vec<String>);

/// In the address of a video or sound, followed by what the device's player reads, with commas.
pub(crate) const PLAYS: &str = "plays=";

/// Chromium's on every system, for who doesn't say.
const ANY: &str = "h264,av1,vp9,vp8,theora,aac,mp3,opus,vorbis,flac,pcm";

/// This device's own, once one of its windows has said.
static HERE: LazyLock<RwLock<Option<Player>>> = LazyLock::new(Default::default);

/// How long after the first question a window may take to say.
const SAID_BY: Duration = Duration::from_secs(30);

/// Codecs an MP4 can hold as they are.
const FIT_MP4: [&str; 4] = ["h264", "hevc", "av1", "vp9"];

impl Player {
    pub fn new(reads: Vec<String>) -> Player {
        Player(reads)
    }

    pub(crate) fn asked(query: &str) -> Player {
        Player(query.split('&').find_map(|q| q.strip_prefix(PLAYS)).unwrap_or(ANY).split(',').map(String::from).collect())
    }

    /// This device's, for what is fetched ahead: `ANY` where no window opens to say.
    pub(crate) fn here() -> Option<Player> {
        static ASKED: LazyLock<Instant> = LazyLock::new(Instant::now);
        HERE.read().clone().or_else(|| (ASKED.elapsed() > SAID_BY).then(|| Player::asked("")))
    }

    pub fn is_here(self) {
        *HERE.write() = Some(self);
    }

    /// As `asked` takes it.
    pub(crate) fn query(&self) -> String {
        format!("{PLAYS}{}", self.0.join(","))
    }

    fn reads(&self, what: &str) -> bool {
        self.0.iter().any(|r| r == what)
    }

    fn reads_video(&self, p: &Probe) -> bool {
        p.video_codec.is_none() || video_name(p).is_some_and(|name| self.reads(&name))
    }

    fn reads_sound(&self, p: &Probe) -> bool {
        match p.audio_codec.as_deref() {
            None => true,
            Some("pcm_s16le" | "pcm_s24le" | "pcm_f32le") => self.reads("pcm"),
            Some(c) => self.reads(c),
        }
    }

    /// Whether it plays a file with this ending as it is.
    pub(crate) fn plays(&self, ext: &str, p: &Probe) -> bool {
        // MP4 and its kin (mov, which Chromium reads as MP4), MP3, WAV, FLAC and AAC play everywhere; WebM and Ogg only where the player reads their codecs
        let container = match ext {
            "mp4" | "m4v" | "3gp" | "mov" | "mp3" | "wav" | "m4a" | "flac" | "aac" => true,
            "webm" => self.reads("vp9") || self.reads("vp8"),
            "ogv" | "ogm" | "ogg" | "oga" | "opus" => self.reads("theora") || self.reads("opus") || self.reads("vorbis"),
            "mkv" => self.reads("mkv"),
            _ => false,
        };
        container && self.reads_video(p) && self.reads_sound(p)
    }

    /// Whether a copy for it can hold the video as it is, which not every other player reads.
    pub(crate) fn takes_video(&self, p: &Probe) -> bool {
        p.video_codec.as_deref().is_some_and(|c| FIT_MP4.contains(&c)) && !plays_anywhere(p) && self.reads_video(p)
    }
}

/// What a page asks its player about for this video; none for what no player is known to read.
pub(crate) fn video_name(p: &Probe) -> Option<String> {
    match (p.video_codec.as_deref()?, p.pix_fmt.as_deref()) {
        (c @ ("h264" | "hevc"), Some("yuv420p10le")) => Some(format!("{c}-10")),
        // the decoders of graphics cards seldom read 4:2:2 and 4:4:4, whatever the player says
        ("h264" | "hevc", Some(f)) if f != "yuv420p" && f != "yuvj420p" => None,
        (c, _) => Some(c.into()),
    }
}

/// Whether every player reads the video, 8-bit H.264.
pub(crate) fn plays_anywhere(p: &Probe) -> bool {
    p.video_codec.as_deref() == Some("h264") && matches!(p.pix_fmt.as_deref(), None | Some("yuv420p" | "yuvj420p"))
}
