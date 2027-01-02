//! What every build needs about video and sound: which files they are, the thumbnail rules, saved
//! frames, subtitles and page captures. FFmpeg reads the media (`ffmpeg.rs`): the one that comes with Curio, or one of the person's own. On a phone Android's decoders do (`android.rs`).
//! Video thumbnails:
//! * the cover the file carries, or its first frame
//! * where that frame is blank, the one at 1.5 s, or a quarter of the way in when the clip is shorter than that
//! * at most 512 px wide

#[cfg(target_os = "android")]
pub(crate) mod android;
pub mod ffmpeg;
pub(crate) mod live;
pub(crate) mod mp4;
pub mod player;
pub mod sound;

/// What reads the files here. Both offer `probe`, `frame`, `opening`, `picture`, `gray_frames` and `sound`.
#[cfg(target_os = "android")]
pub(crate) use android as reader;
#[cfg(not(target_os = "android"))]
pub(crate) use ffmpeg as reader;

use std::path::{Path, PathBuf};

/// A thumbnail that waits for what reads its file (thumb_state 4): made once FFmpeg is found again, or an app came that has Android's decoders do it.
pub const NEEDS_FFMPEG: &str = "waiting for FFmpeg";

/// What reads video and sound: FFmpeg, once its two programs are found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Ffmpeg,
    #[cfg(target_os = "android")]
    Android,
    Off,
}

pub fn engine() -> Engine {
    #[cfg(target_os = "android")]
    let (engine, there) = (Engine::Android, android::ready());
    #[cfg(not(target_os = "android"))]
    let (engine, there) = (Engine::Ffmpeg, ffmpeg::ffmpeg().is_some() && ffmpeg::ffprobe().is_some());
    if there { engine } else { Engine::Off }
}

/// What a video or sound is, its codecs by the names FFmpeg gives them.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Probe {
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration: Option<f64>,
    pub rotation: i64,
    pub video_codec: Option<String>,
    pub pix_fmt: Option<String>,
    /// Its colors are made for a brighter screen (PQ or HLG).
    pub hdr: bool,
    pub audio_codec: Option<String>,
    pub container: Option<String>,
    pub fps: Option<f64>,
    pub bitrate: Option<i64>,
    pub channels: Option<i64>,
    pub sample_rate: Option<i64>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub director: Option<String>,
    /// As the file has it.
    pub released: Option<String>,
    /// Which of the file's streams is its cover.
    #[serde(skip)]
    pub cover: Option<i64>,
}

/// Whether a cover is better than the frame it would stand in for, unlike a blank one or the tiny ones some cameras add.
fn worth_showing(cover: &image::DynamicImage) -> bool {
    cover.width().max(cover.height()) >= crate::core::consts::THUMBNAIL_SHORT_SIDE && !crate::core::duplicates::fingerprints::Frame::of(cover).flat
}

/// Which of a video's frames is asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Moment {
    /// The one a player opens with.
    Opening,
    /// One `VIDEO_CAPTURE_AT` seconds in, for a video that opens on a blank frame.
    Later,
    /// The one shown at these seconds.
    At(f64),
}

/// How far in `Moment::Later` is …
pub const VIDEO_CAPTURE_AT: f64 = 1.5;
/// … or this share of a clip too short for that
pub const VIDEO_SHORT_FACTOR: f64 = 0.25;

/// Additional video stream extensions outside `formats::video::FAMILY.exts`.
const EXTRA_VIDEO_EXTS: &[&str] = &["av1", "hevc", "rm", "rmvb", "vp8", "vp9"];

pub fn is_video_ext(ext: &str) -> bool {
    crate::core::formats::video::FAMILY.exts.contains(&ext) || EXTRA_VIDEO_EXTS.contains(&ext)
}

/// What a saved frame is called: the video's name, then the time to two places.
pub fn frame_file_name(stem: &str, time: f64) -> String {
    format!("{stem} frame {:.2}s.jpg", time.max(0.0))
}

pub const SUBTITLE_EXTS: [&str; 4] = ["vtt", "srt", "ass", "ssa"];
const SUBTITLE_MAX_BYTES: u64 = 2 * 1024 * 1024;

fn read_subtitle(path: &Path) -> Result<String, String> {
    let md = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if md.len() > SUBTITLE_MAX_BYTES {
        return Err("the subtitle file is too large".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Whether what stands between a video's name and a subtitle file's ending says its language or kind, as in "Movie.en.forced.srt"; anything with a number is the name of another video.
fn says_language(middle: &str) -> bool {
    middle.len() <= 40 && middle.split(['.', '-', '_', ' ']).all(|w| !w.is_empty() && w.chars().all(char::is_alphabetic))
}

/// Subtitles lying next to a video under its name, .vtt first, then those with a language after the name.
pub fn sibling_subtitles(video: &Path) -> Vec<(String, String)> {
    let mut found: Vec<PathBuf> = SUBTITLE_EXTS.iter().map(|ext| video.with_extension(ext)).collect();
    if let (Some(stem), Some(dir)) = (video.file_stem().map(|s| format!("{}.", s.to_string_lossy())), video.parent()) {
        let names = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
        let mut more: Vec<String> = names
            .filter(|n| n.strip_prefix(stem.as_str()).and_then(|rest| rest.rsplit_once('.')).is_some_and(|(middle, ext)| SUBTITLE_EXTS.contains(&ext.to_lowercase().as_str()) && says_language(middle)))
            .collect();
        more.sort();
        found.extend(more.iter().map(|n| dir.join(n)));
    }
    found.iter().filter_map(|path| read_subtitle(path).ok().map(|text| (file_name(path), text))).collect()
}

/// Puts a chosen subtitle file next to the video under the video's name, so it comes back next time.
/// A different file already there is kept: then only the chosen text is returned, with `false`.
/// With `save` off (a read-only location) nothing is written and only the text comes back.
pub fn adopt_subtitle(video: &Path, picked: &Path, save: bool) -> Result<(String, String, bool), String> {
    let ext = picked.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !SUBTITLE_EXTS.contains(&ext.as_str()) {
        return Err("choose a .srt, .vtt or .ass file".into());
    }
    let text = read_subtitle(picked)?;
    let dest = video.with_extension(&ext);
    if dest.exists() {
        let same = read_subtitle(&dest).map(|t| t == text).unwrap_or(false);
        return Ok(if same { (file_name(&dest), text, true) } else { (file_name(picked), text, false) });
    }
    if !save {
        return Ok((file_name(picked), text, false));
    }
    Ok(match std::fs::copy(picked, &dest) {
        Ok(_) => (file_name(&dest), text, true),
        Err(_) => (file_name(picked), text, false),
    })
}

// ------------------------------------------------------------------ website thumbnails

/// A browser able to draw a page without a window (Edge ships with Windows).
fn page_browser() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CURIO_BROWSER") {
        return Some(PathBuf::from(p));
    }
    #[cfg(windows)]
    for base in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Some(b) = std::env::var_os(base) {
            for rel in ["Microsoft/Edge/Application/msedge.exe", "Google/Chrome/Application/chrome.exe"] {
                let p = PathBuf::from(&b).join(rel);
                if p.exists() {
                    return Some(p);
                }
            }
        }
    }
    ["microsoft-edge", "google-chrome", "chromium", "chromium-browser"].iter().find_map(|n| crate::core::system::filesystem::which(n))
}

type PageCapturer = Box<dyn Fn(&str, &Path) -> Result<(), String> + Send + Sync>;

static PAGE_CAPTURER: std::sync::OnceLock<PageCapturer> = std::sync::OnceLock::new();

/// The app's own way to draw a page, in its web view, tried before a headless browser.
pub fn set_page_capturer(f: PageCapturer) {
    let _ = PAGE_CAPTURER.set(f);
}

/// Draw a web page to a PNG. Fails when no browser is available;
/// the caller then falls back to the page's own preview image.
pub fn capture_page(url: &str, out: &Path) -> Result<(), String> {
    use crate::core::consts::{PAGE_CAPTURE_SETTLED_SECS as SETTLED, PAGE_CAPTURE_TIMEOUT_SECS as T};
    // only web addresses: anything else could be read as a browser option
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("only web links can be captured".into());
    }
    if let Some(own) = PAGE_CAPTURER.get() {
        match own(url, out) {
            Ok(()) => return Ok(()),
            Err(e) => crate::core::system::logging::warn(&format!("page capture of {url} in Curio's web view: {e}")),
        }
    }
    let browser = page_browser().ok_or("no browser found for page capture")?;
    // the page as its scripts draw it, given a few seconds of quiet; a page that keeps loading never gets them, and is taken as it stands after a fixed time instead
    capture_with(&browser, url, out, "--virtual-time-budget=6000", SETTLED).or_else(|_| capture_with(&browser, url, out, "--timeout=8000", T))
}

fn capture_with(browser: &Path, url: &str, out: &Path, wait: &str, secs: u64) -> Result<(), String> {
    use crate::core::consts::{PAGE_CAPTURE_HEIGHT as H, PAGE_CAPTURE_WIDTH as W};
    let _ = std::fs::remove_file(out);
    let profile = out.with_extension("profile");
    // the browser fetches through Curio, which goes out to public addresses only; QUIC and WebRTC would go around a proxy
    let proxy = crate::core::system::net::PublicProxy::start().map_err(|e| e.to_string())?;
    let args = vec![
        "--headless=new".to_string(),
        format!("--proxy-server=http://127.0.0.1:{}", proxy.port),
        "--proxy-bypass-list=<-loopback>".into(),
        "--disable-quic".into(),
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp".into(),
        "--disable-gpu".into(),
        "--hide-scrollbars".into(),
        "--mute-audio".into(),
        "--no-first-run".into(),
        "--disable-extensions".into(),
        wait.into(),
        format!("--user-data-dir={}", profile.display()),
        format!("--window-size={W},{H}"),
        format!("--screenshot={}", out.display()),
        url.to_string(),
    ];
    let r = crate::core::system::process::run(&browser.to_string_lossy(), &args, None, std::time::Duration::from_secs(secs));
    let _ = std::fs::remove_dir_all(&profile);
    let r = r?;
    if out.exists() {
        Ok(())
    } else {
        let said = r.stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
        Err(format!("the browser wrote no picture (exit {:?}) {said}", r.status))
    }
}
