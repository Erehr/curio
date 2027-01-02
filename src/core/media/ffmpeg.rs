//! Reads video and sound with the ffmpeg and ffprobe programs: the FFmpeg that comes with Curio, or one of the person's own; docs/features/viewer/media.md says where it is looked for. Plugins get the same one.
//! * probe with `ffprobe -v error -print_format json -show_format -show_streams`
//! * rotation from the stream's side_data_list (else tags.rotate); -90 → 270; 90/270 swap w/h
//! * frame captured at 1.5 s, or at duration × 0.25 when the clip is shorter than 1.5 s

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use image::DynamicImage;

use crate::core::media::live::{self, Making, Recipe};
use crate::core::media::player::{plays_anywhere, video_name};
use crate::core::media::{Moment, Probe, VIDEO_CAPTURE_AT, VIDEO_SHORT_FACTOR};
use crate::core::system::process;

fn exe_name(n: &str) -> String {
    if cfg!(windows) {
        format!("{n}.exe")
    } else {
        n.to_string()
    }
}

/// The folder for an FFmpeg of the person's own, shown in Settings with a button to open it.
pub fn plugin_folder() -> Option<PathBuf> {
    Some(crate::core::system::app_dirs::data_dir().join("plugins").join("ffmpeg"))
}

/// What the person is told when a feature needs FFmpeg and none is found.
pub(crate) fn missing_message() -> String {
    let dir = plugin_folder().map(|d| d.display().to_string()).unwrap_or_default();
    format!("FFmpeg not found. Video thumbnails, video metadata and audio waveforms need it. Put ffmpeg and ffprobe in {dir} or on PATH.")
}

/// An FFmpeg the person put in place: $CURIO_FFMPEG_DIR, then the folder Settings shows.
fn own_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(d) = std::env::var("CURIO_FFMPEG_DIR") {
        dirs.push(PathBuf::from(d));
    }
    dirs.extend(plugin_folder());
    dirs
}

/// The FFmpeg that comes with Curio: next to the program (`resources/ffmpeg/`, in an .app its `Resources`), or the source tree's in development builds.
fn bundled_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())) {
        dirs.push(exe_dir.join("resources").join("ffmpeg"));
        dirs.push(exe_dir.join("ffmpeg"));
        // an .app keeps its resources in Contents/Resources, beside Contents/MacOS
        #[cfg(target_os = "macos")]
        dirs.push(exe_dir.join("..").join("Resources").join("resources").join("ffmpeg"));
    }
    #[cfg(debug_assertions)]
    // dev/ sits beside the app's source
    dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("dev").join("ffmpeg"));
    dirs
}

fn in_dirs(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(exe_name(name))).find(|p| p.is_file())
}

/// `ffmpeg` or `ffprobe`, for Curio and for plugins alike: the one chosen in Settings › Tools, one of the person's own, the one that comes with Curio, the PATH, then the usual install folders. Looked up each time, so programs put in place are seen without restarting.
pub fn find(name: &str) -> Option<PathBuf> {
    crate::core::plugins::tools::overrides().get(name).filter(|p| p.is_file()).cloned().or_else(|| in_dirs(&own_dirs(), name)).or_else(|| in_dirs(&bundled_dirs(), name)).or_else(|| crate::core::system::filesystem::which(name)).or_else(|| in_dirs(&crate::core::plugins::tools::usual_dirs(), name))
}

pub fn ffmpeg() -> Option<PathBuf> {
    find("ffmpeg")
}

pub fn ffprobe() -> Option<PathBuf> {
    find("ffprobe")
}

fn format_tag(v: &serde_json::Value, names: &[&str]) -> Option<String> {
    let tags = v["format"]["tags"].as_object()?;
    for want in names {
        if let Some(val) = tags.iter().find(|(k, _)| k.eq_ignore_ascii_case(want)).and_then(|(_, val)| val.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
            return Some(val.to_string());
        }
    }
    None
}

/// A file to read, as both programs take it. FFmpeg goes by what is in a file, so one named .mp4 can be a playlist of addresses: only files are read, nothing from the network.
pub(super) fn input(src: &Path) -> [String; 4] {
    ["-protocol_whitelist".into(), "file".into(), "-i".into(), src.to_string_lossy().to_string()]
}

pub fn probe(src: &Path) -> Result<Probe, String> {
    let fp = ffprobe().ok_or("ffprobe is not available")?;
    let args: Vec<String> =
        ["-v", "error", "-print_format", "json", "-show_format", "-show_streams"].iter().map(|s| s.to_string()).chain(input(src)).collect();
    let out = process::run(&fp.to_string_lossy(), &args, None, Duration::from_secs(30))?;
    if out.status != Some(0) {
        return Err(format!("ffprobe failed: {}", out.stderr.trim()));
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let streams = v["streams"].as_array().cloned().unwrap_or_default();
    let video = streams.iter().find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"].as_i64() != Some(1));
    let audio = streams.iter().find(|s| s["codec_type"] == "audio");
    let mut p = Probe {
        duration: v["format"]["duration"].as_str().and_then(|d| d.parse().ok()),
        container: v["format"]["format_name"].as_str().map(String::from),
        bitrate: v["format"]["bit_rate"].as_str().and_then(|d| d.parse().ok()),
        audio_codec: audio.and_then(|a| a["codec_name"].as_str()).map(String::from),
        channels: audio.and_then(|a| a["channels"].as_i64()),
        sample_rate: audio.and_then(|a| a["sample_rate"].as_str()).and_then(|r| r.parse().ok()),
        title: format_tag(&v, &["title"]),
        director: format_tag(&v, &["director"]),
        released: format_tag(&v, &["date_released", "release_date", "date", "year"]),
        artist: format_tag(&v, &["artist", "author", "uploader", "album_artist"]),
        cover: cover_stream(&streams),
        ..Default::default()
    };
    if let Some(vs) = video {
        p.video_codec = vs["codec_name"].as_str().map(String::from);
        p.pix_fmt = vs["pix_fmt"].as_str().map(String::from);
        p.hdr = matches!(vs["color_transfer"].as_str(), Some("smpte2084" | "arib-std-b67"));
        p.width = vs["width"].as_i64();
        p.height = vs["height"].as_i64();
        p.fps = vs["avg_frame_rate"].as_str().and_then(|r| {
            let (a, b) = r.split_once('/')?;
            let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
            (b > 0.0).then(|| a / b)
        });
        let mut rot = vs["side_data_list"].as_array().and_then(|l| l.iter().find_map(|d| d["rotation"].as_i64())).unwrap_or(0);
        if rot == 0 {
            rot = vs["tags"]["rotate"].as_str().and_then(|r| r.parse().ok()).unwrap_or(0);
        }
        rot = rot.rem_euclid(360);
        p.rotation = rot;
        if rot == 90 || rot == 270 {
            std::mem::swap(&mut p.width, &mut p.height);
        }
        if p.duration.is_none() {
            p.duration = vs["duration"].as_str().and_then(|d| d.parse().ok());
        }
    }
    Ok(p)
}

/// A subtitle track inside a video.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Inside {
    pub stream: i64,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    /// Only what has to be translated, such as signs.
    pub forced: bool,
}

/// The format a track's lines are taken out in, and whether they are as they are in the file. None for pictures of text, as on discs.
fn subtitle_format(codec: &str) -> Option<(&'static str, bool)> {
    match codec {
        "subrip" | "srt" | "text" => Some(("srt", true)),
        "ass" | "ssa" => Some(("ass", true)),
        "webvtt" => Some(("webvtt", true)),
        "mov_text" => Some(("srt", false)),
        _ => None,
    }
}

pub fn subtitles(src: &Path) -> Result<Vec<Inside>, String> {
    let fp = ffprobe().ok_or("ffprobe is not available")?;
    let args: Vec<String> = ["-v", "error", "-print_format", "json", "-select_streams", "s", "-show_entries", "stream=index,codec_name:stream_tags=language,title:stream_disposition=forced"].iter().map(|s| s.to_string()).chain(input(src)).collect();
    let out = process::run(&fp.to_string_lossy(), &args, None, Duration::from_secs(30))?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let text = |s: &serde_json::Value, tag: &str| s["tags"][tag].as_str().map(str::trim).filter(|t| !t.is_empty()).map(String::from);
    Ok(v["streams"].as_array().into_iter().flatten().filter_map(|s| {
        let codec = s["codec_name"].as_str().filter(|c| subtitle_format(c).is_some())?;
        Some(Inside { stream: s["index"].as_i64()?, codec: codec.into(), language: text(s, "language").filter(|l| l != "und"), title: text(s, "title"), forced: s["disposition"]["forced"].as_i64() == Some(1) })
    }).collect())
}

/// Read at once for a part of a track; its lines lie between the picture and sound.
const SUBTITLE_PART: f64 = 200e6;
/// A line showing at `from` began some time before.
const SUBTITLE_BEFORE: f64 = 15.0;

/// A track's lines, and from when until when they are all there; no end when they go on to the last. A large file is read in parts, as all of it would take as long as copying it.
pub fn subtitle_part(src: &Path, stream: i64, codec: &str, from: f64, duration: f64) -> Result<(String, f64, Option<f64>), String> {
    let ff = ffmpeg().ok_or("ffmpeg is not available")?;
    let (format, as_is) = subtitle_format(codec).ok_or("these subtitles are pictures")?;
    let len = std::fs::metadata(src).map_err(|e| e.to_string())?.len() as f64;
    // an MP4 says where each line is, so all of them are read at no more than that
    let seconds = (as_is && len > SUBTITLE_PART && duration > 0.0).then(|| (SUBTITLE_PART * duration / len).clamp(120.0, 1800.0)).filter(|s| from + s < duration);
    let begin = if as_is && len > SUBTITLE_PART { (from - SUBTITLE_BEFORE).max(0.0) } else { 0.0 };
    let mut args: Vec<String> = ["-v", "error", "-nostdin", "-copyts"].map(String::from).to_vec();
    if begin > 0.0 {
        args.extend(["-ss".into(), hhmmss(begin)]);
    }
    if let Some(s) = seconds {
        args.extend(["-t".into(), format!("{:.3}", from - begin + s)]);
    }
    args.extend(input(src));
    args.extend(["-map".into(), format!("0:{stream}"), "-c:s".into(), if as_is { "copy" } else { format }.into(), "-f".into(), format.into(), "pipe:1".into()]);
    let r = process::run(&ff.to_string_lossy(), &args, None, Duration::from_secs(300))?;
    if r.status != Some(0) {
        return Err(format!("ffmpeg could not read the subtitles: {}", r.stderr.trim()));
    }
    Ok((String::from_utf8_lossy(&r.stdout).into_owned(), if begin > 0.0 { from } else { 0.0 }, seconds.map(|s| from + s)))
}

/// Matroska names its attachments and may hold other pictures than the cover, whose name begins with "cover"; "cover_land" is a second one.
fn cover_stream(streams: &[serde_json::Value]) -> Option<i64> {
    let name = |s: &serde_json::Value| s["tags"]["filename"].as_str().map(str::to_lowercase);
    let covers = streams.iter().filter(|s| s["disposition"]["attached_pic"].as_i64() == Some(1) && name(s).map_or(true, |n| n.starts_with("cover")));
    covers.min_by_key(|s| name(s).is_some_and(|n| !n.starts_with("cover."))).and_then(|s| s["index"].as_i64())
}

fn hhmmss(sec: f64) -> String {
    let ms = (sec.fract() * 1000.0).floor() as u64;
    let s = sec.floor() as u64;
    format!("{:02}:{:02}:{:02}.{:03}", s / 3600, (s % 3600) / 60, s % 60, ms)
}

/// A picture FFmpeg writes to a file in `tmp`, which goes again.
fn drawn<T>(tmp: &Path, draw: impl FnOnce(&Path) -> Result<T, String>) -> Result<(DynamicImage, T), String> {
    std::fs::create_dir_all(tmp).map_err(|e| e.to_string())?;
    let out = tmp.join(format!("ff_{}.png", fastrand::u64(..)));
    let drew = draw(&out).and_then(|t| image::open(&out).map(|img| (img, t)).map_err(|e| e.to_string()));
    let _ = std::fs::remove_file(&out);
    drew
}

/// A video's frame, no larger than `max`, and what the video is.
pub fn frame(src: &Path, tmp: &Path, max: u32, moment: Moment) -> Result<(DynamicImage, Probe), String> {
    drawn(tmp, |out| video_frame(src, out, max, moment, probe(src).unwrap_or_default()))
}

/// What stands for a video: the cover its file carries, then `true`, or the frame a player opens with.
pub fn opening(src: &Path, tmp: &Path, max: u32) -> Result<(DynamicImage, Probe, bool), String> {
    let pr = probe(src).unwrap_or_default();
    if let Some(n) = pr.cover {
        if let Some((img, _)) = drawn(tmp, |out| video_cover(src, out, max, n)).ok().filter(|(img, _)| super::worth_showing(img)) {
            return Ok((img, pr, true));
        }
    }
    drawn(tmp, |out| video_frame(src, out, max, Moment::Opening, pr)).map(|(img, pr)| (img, pr, false))
}

/// Any still picture FFmpeg understands (AVIF, JPEG XL, HEIC tiles, PSD, EXR …), no larger than `max`.
pub fn picture(src: &Path, tmp: &Path, max: u32) -> Result<DynamicImage, String> {
    drawn(tmp, |out| image_to_png(src, out, max)).map(|(img, _)| img)
}

/// The picture attached to an audio file (its cover).
pub fn cover(src: &Path, tmp: &Path) -> Result<DynamicImage, String> {
    drawn(tmp, |out| audio_cover(src, out)).map(|(img, _)| img)
}

/// The filters that draw a video with `scale`, the best first: the wider colors of an HDR one look washed out where they are taken for ordinary ones. Not every FFmpeg has zimg, and its own scaler maps colors only since 8.0.
fn drawings(p: &Probe, scale: &str) -> Vec<String> {
    let plain = scale.to_string();
    if !p.hdr {
        return vec![plain];
    }
    let zimg = format!("{scale},zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p");
    // darker than zimg's in the middle, which the curve makes up for
    let own = format!("{scale}:out_primaries=bt709:out_transfer=bt709:out_color_matrix=bt709:intent=perceptual:threads=auto,format=yuv420p,lutyuv=y='16+(val-16)*(1.195+(val-16)/219*(1.033-1.234*(val-16)/219))':u='128+(val-128)*1.3':v='128+(val-128)*1.3'");
    vec![zimg, own, plain]
}

fn within(max: u32) -> String {
    format!("scale=w='min({max},iw)':h='min({max},ih)':force_original_aspect_ratio=decrease")
}

fn video_cover(src: &Path, out: &Path, max: u32, stream: i64) -> Result<(), String> {
    picture_in(src, out, &["-map", &format!("0:{stream}"), "-vf", &within(max)])
}

fn video_frame(src: &Path, out: &Path, max: u32, moment: Moment, pr: Probe) -> Result<Probe, String> {
    let ff = ffmpeg().ok_or("ffmpeg is not available")?;
    let dur = pr.duration.unwrap_or(0.0);
    let seek = match moment {
        Moment::Opening => None,
        Moment::At(t) if dur == 0.0 || t <= dur => Some(t),
        _ if dur > 0.0 && dur < VIDEO_CAPTURE_AT => Some(dur * VIDEO_SHORT_FACTOR),
        _ => Some(VIDEO_CAPTURE_AT),
    };
    let fits = drawings(&pr, &within(max));
    let one = |seek: Option<f64>, fit: &str| -> Result<(), String> {
        let mut args: Vec<String> = vec!["-y".into(), "-v".into(), "error".into()];
        if let Some(s) = seek {
            args.extend(["-ss".into(), hhmmss(s)]);
        }
        args.extend(input(src));
        args.extend([
            "-an".into(),
            "-sn".into(),
            "-dn".into(),
            "-frames:v".into(),
            "1".into(),
            "-vf".into(),
            fit.into(),
            out.to_string_lossy().to_string(),
        ]);
        let o = process::run(&ff.to_string_lossy(), &args, None, Duration::from_secs(60))?;
        if o.status == Some(0) { Ok(()) } else { Err(o.stderr.trim().lines().last().unwrap_or("ffmpeg failed").to_string()) }
    };
    let run = |seek: Option<f64>| {
        let mut done = Ok(());
        for fit in &fits {
            done = one(seek, fit);
            if !done.as_ref().is_err_and(|e| !process::timed_out(e)) {
                break;
            }
        }
        done
    };
    let mut why = run(seek).err();
    if seek.is_some() && !out.exists() && !why.as_deref().is_some_and(process::timed_out) {
        // very short or odd files: take the first frame
        why = run(None).err().or(why);
    }
    if out.exists() {
        Ok(pr)
    } else {
        Err(why.unwrap_or_else(|| "ffmpeg could not extract a frame".into()))
    }
}

fn image_to_png(src: &Path, out: &Path, max: u32) -> Result<(), String> {
    let ff = ffmpeg().ok_or("ffmpeg is not available")?;
    let fit = format!("scale=w='min({max},iw)':h='min({max},ih)':force_original_aspect_ratio=decrease");
    let run = |how: &[&str], drawn: &[&str]| {
        let mut args: Vec<String> = ["-y", "-v", "error"].iter().chain(how).map(|s| s.to_string()).collect();
        args.extend(input(src));
        args.extend(["-frames:v", "1"].iter().chain(drawn).map(|s| s.to_string()));
        args.push(out.to_string_lossy().to_string());
        process::run(&ff.to_string_lossy(), &args, None, Duration::from_secs(60))
    };
    let worked = |r: &Result<process::ProcOutput, String>| r.as_ref().is_ok_and(|r| r.status == Some(0)) && out.exists();
    // `%03d` in a picture's name stands for a series of pictures to FFmpeg, unless told otherwise
    if src.file_name().is_some_and(|n| n.to_string_lossy().contains('%')) && worked(&run(&["-f", "image2", "-pattern_type", "none"], &["-vf", &fit])) {
        return Ok(());
    }
    // phones write a photo as tiles, which FFmpeg puts together only for a filter that names them
    let tiles = src.extension().is_some_and(|e| ["heic", "heif", "hif", "avif"].iter().any(|t| e.eq_ignore_ascii_case(t)));
    if tiles && worked(&run(&[], &["-filter_complex", &format!("[0:g:0]{fit}[whole]"), "-map", "[whole]"])) {
        return Ok(());
    }
    let r = run(&[], &["-vf", &fit]);
    if worked(&r) {
        Ok(())
    } else {
        Err(r?.stderr.trim().lines().last().unwrap_or("ffmpeg could not decode the image").to_string())
    }
}

/// What a copy for a player is made of.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Copied {
    /// The video as it is where every player reads it, else H.264.
    ForAny,
    /// The video as it is, for players that read it.
    AsItIs,
    /// All of it anew, where a player failed on what it should read.
    Anew,
}

/// Makes a copy a player reads, an MP4, and keeps it in the cache. Returns the file, or an error once `stop` is set; `making` is for who watches it meanwhile.
pub(crate) fn playable_copy(src: &Path, cache: &Path, key: &str, how: Copied, making: &Making, stop: &AtomicBool) -> Result<PathBuf, String> {
    let ff = ffmpeg().ok_or("ffmpeg is not available - install it or put ffmpeg next to the program")?;
    std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    let out = cache.join(format!("{key}.mp4"));
    if out.exists() {
        return Ok(out);
    }
    live::tidy(cache);
    // a second request for the same video waits for the first conversion instead of starting its own
    let lock = TRANSCODES.lock().entry(cache.join(key)).or_default().clone();
    let held = lock.lock();
    let r = if out.exists() { Ok(out) } else { transcode(&ff, src, cache, key, out, how, making, stop) };
    drop(held);
    TRANSCODES.lock().retain(|_, l| !std::sync::Arc::ptr_eq(l, &lock) || std::sync::Arc::strong_count(l) > 2);
    r
}

type KeyLocks = std::collections::HashMap<PathBuf, std::sync::Arc<parking_lot::Mutex<()>>>;
static TRANSCODES: std::sync::LazyLock<parking_lot::Mutex<KeyLocks>> = std::sync::LazyLock::new(Default::default);

/// H.264 encoders for playable copies, the computer's own first: the GPU's through the system, then x264.
fn h264_encoders() -> Vec<(&'static str, &'static [&'static str])> {
    let mut v: Vec<(&'static str, &'static [&'static str])> = Vec::new();
    if cfg!(windows) {
        v.push(("h264_mf", &["-hw_encoding", "1", "-rate_control", "quality", "-quality", "70", "-pix_fmt", "nv12"]));
    }
    if cfg!(target_os = "macos") {
        v.push(("h264_videotoolbox", &["-q:v", "65", "-pix_fmt", "yuv420p"]));
    }
    v.push(("libx264", &["-preset", "veryfast", "-crf", "22", "-pix_fmt", "yuv420p"]));
    v
}

/// A frame to jump to every two seconds, which the encoders leave ten apart.
const KEY_EVERY: &str = "expr:gte(t,n_forced*2)";

fn transcode(ff: &Path, src: &Path, cache: &Path, key: &str, out: PathBuf, how: Copied, making: &Making, stop: &AtomicBool) -> Result<PathBuf, String> {
    // a file that couldn't be probed isn't taken for one without a video
    let p = probe(src)?;
    // players that take a video in pieces read AAC with it, and seldom MP3
    let copy_audio = how != Copied::Anew && (p.audio_codec.as_deref() == Some("aac") || p.audio_codec.as_deref() == Some("mp3") && p.video_codec.is_none());
    let audio: Vec<String> = if copy_audio { ["-c:a", "copy"].map(String::from).to_vec() } else { ["-c:a", "aac", "-b:a", "192k"].map(String::from).to_vec() };
    let tmp = cache.join(format!("{key}.{:016x}.part.mp4", fastrand::u64(..)));
    let put = |r: Result<(), String>| r.and_then(|()| std::fs::rename(&tmp, &out).map_err(|e| e.to_string())).inspect_err(|_| drop(std::fs::remove_file(&tmp)));
    if p.video_codec.is_none() {
        let args: Vec<String> = input(src).into_iter().chain(["-vn".into()]).chain(audio).collect();
        return put(write_mp4(ff, args, &tmp, stop)).map(|()| out.clone()).map_err(|e| format!("ffmpeg could not convert the sound: {e}"));
    }
    // Apple's players read H.265 under this name alone
    let named: &[&str] = if p.video_codec.as_deref() == Some("hevc") { &["-tag:v", "hvc1"] } else { &[] };
    let copied = (how == Copied::AsItIs || how == Copied::ForAny && plays_anywhere(&p)).then(|| ["-c:v", "copy"].iter().chain(named).map(|s| s.to_string()).collect());
    // 4:2:0 encoders reject odd dimensions; truncating to even keeps even inputs untouched
    let fits = drawings(&p, "scale=trunc(iw/2)*2:trunc(ih/2)*2");
    let anew = fits.iter().flat_map(|fit| h264_encoders().into_iter().map(move |(name, opts)| ["-vf", fit, "-force_key_frames", KEY_EVERY, "-c:v", name].iter().chain(opts.iter()).map(|s| s.to_string()).collect()));
    let videos = copied.into_iter().map(|v: Vec<String>| (v, true)).chain(anew.map(|v| (v, false)));
    let mut last = String::new();
    for (video, copied) in videos {
        // capital V skips attached cover art streams so only the actual video track is encoded
        let made = ["-map", "0:V:0", "-map", "0:a:0?"].map(String::from).into_iter().chain(video).chain(audio.iter().cloned()).collect();
        let recipe = Recipe { ff: ff.into(), src: src.into(), made, copied, video: video_name(&p).filter(|_| copied).unwrap_or("h264".into()), sound: p.audio_codec.is_some(), duration: p.duration.filter(|d| *d > 0.0) };
        let whole = making.run(recipe, stop).and_then(|pieces| {
            // the sound begins a moment before the video, which would be moved to begin with it
            let args = ["-copyts".into()].into_iter().chain(input(&pieces)).chain(["-map".into(), "0".into(), "-c".into(), "copy".into()]).chain(named.iter().filter(|_| copied).map(|s| s.to_string())).collect();
            put(write_mp4(ff, args, &tmp, stop))
        });
        match whole {
            Ok(()) => return Ok(out),
            Err(_) if stop.load(std::sync::atomic::Ordering::Relaxed) => return Err("the conversion was stopped".into()),
            Err(e) => last = e,
        }
    }
    Err(format!("ffmpeg could not convert the video: {last}"))
}

/// An MP4 a player can jump about in as it is read.
fn write_mp4(ff: &Path, args: Vec<String>, to: &Path, stop: &AtomicBool) -> Result<(), String> {
    let args: Vec<String> = ["-y", "-v", "error"].map(String::from).into_iter().chain(args).chain(["-movflags".into(), "+faststart".into(), to.to_string_lossy().to_string()]).collect();
    let r = process::run_lines(&ff.to_string_lossy(), &args, None, None, &[], Duration::from_secs(3600), stop, &mut |_, _| {}, 16 << 10)?;
    if r.status == Some(0) && !r.stopped { Ok(()) } else { Err(r.stderr.trim().to_string()) }
}

fn audio_cover(src: &Path, out: &Path) -> Result<(), String> {
    picture_in(src, out, &["-map", "0:v:0"])
}

fn picture_in(src: &Path, out: &Path, which: &[&str]) -> Result<(), String> {
    let ff = ffmpeg().ok_or("ffmpeg is not available")?;
    let text = |s: &&str| s.to_string();
    let args: Vec<String> = ["-y", "-v", "error"].iter().map(text).chain(input(src)).chain(which.iter().map(text)).chain(["-frames:v".into(), "1".into(), out.to_string_lossy().to_string()]).collect();
    let r = process::run(&ff.to_string_lossy(), &args, None, Duration::from_secs(20))?;
    if r.status == Some(0) && out.exists() {
        Ok(())
    } else {
        Err("no cover".into())
    }
}

/// Several frames at `times` seconds as `side` × `side` grey pixels in one FFmpeg run, falling back to one per frame on odd containers.
pub fn gray_frames(src: &Path, times: &[f64], side: u32) -> Result<Vec<Vec<u8>>, String> {
    if times.is_empty() {
        return Ok(vec![]);
    }
    if times.len() == 1 {
        return gray_frame(src, times[0], side).map(|f| vec![f]);
    }
    let ff = ffmpeg().ok_or("ffmpeg is not available")?;
    let mut args: Vec<String> = vec!["-v".into(), "error".into()];
    for &t in times {
        args.extend(["-ss".into(), hhmmss(t.max(0.0))]);
        args.extend(input(src));
    }
    let mut filter = String::new();
    for i in 0..times.len() {
        filter.push_str(&format!("[{i}:v:0]trim=end_frame=1,setpts=PTS-STARTPTS,scale={side}:{side}:flags=area,format=gray,setsar=1[v{i}];"));
    }
    for i in 0..times.len() {
        filter.push_str(&format!("[v{i}]"));
    }
    filter.push_str(&format!("concat=n={}:v=1:a=0[out]", times.len()));
    args.extend(["-filter_complex".into(), filter, "-map".into(), "[out]".into(), "-an".into(), "-sn".into(), "-dn".into(), "-fps_mode".into(), "passthrough".into(), "-f".into(), "rawvideo".into(), "pipe:1".into()]);
    let frame_bytes = (side * side) as usize;
    if let Ok(r) = process::run(&ff.to_string_lossy(), &args, None, Duration::from_secs(60)) {
        if r.status == Some(0) && r.stdout.len() == frame_bytes * times.len() {
            return Ok(r.stdout.chunks_exact(frame_bytes).map(|c| c.to_vec()).collect());
        }
    }
    times.iter().map(|&t| gray_frame(src, t, side)).collect()
}

/// One frame at `at` seconds as `side` × `side` grey pixels, the picture squeezed to that square.
pub fn gray_frame(src: &Path, at: f64, side: u32) -> Result<Vec<u8>, String> {
    let ff = ffmpeg().ok_or("ffmpeg is not available")?;
    let mut args: Vec<String> = vec!["-v".into(), "error".into(), "-ss".into(), hhmmss(at.max(0.0))];
    args.extend(input(src));
    args.extend(["-frames:v".into(), "1".into(), "-an".into(), "-vf".into(), format!("scale={side}:{side}:flags=area,format=gray"), "-f".into(), "rawvideo".into(), "pipe:1".into()]);
    let r = process::run(&ff.to_string_lossy(), &args, None, Duration::from_secs(60))?;
    if r.stdout.len() == (side * side) as usize {
        Ok(r.stdout)
    } else {
        Err(format!("ffmpeg could not read a frame: {}", r.stderr.trim()))
    }
}

/// The sound of a file as one channel of 16-bit samples at `rate`, or its first `seconds`: each piece goes to `each` as it is decoded.
pub fn sound<S>(src: &Path, rate: u32, seconds: Option<u32>, begin: impl Fn() -> S, each: impl Fn(&mut S, &[u8])) -> Result<S, String> {
    let ff = ffmpeg().ok_or("ffmpeg is not available")?;
    let until: Vec<String> = seconds.iter().flat_map(|s| ["-t".to_string(), s.to_string()]).collect();
    let args: Vec<String> = ["-v", "error"].iter().map(|s| s.to_string()).chain(input(src)).chain(["-vn".into()]).chain(until).chain(["-ac", "1", "-ar", &rate.to_string(), "-f", "s16le", "-"].map(String::from)).collect();
    let (mut kept, mut bytes) = (begin(), 0);
    let r = process::run_streamed(&ff.to_string_lossy(), &args, Duration::from_secs(180), &|| false, &mut |chunk| {
        bytes += chunk.len();
        each(&mut kept, chunk);
    })?;
    if bytes < 2 {
        return Err(format!("could not read the sound: {}", r.stderr.trim()));
    }
    Ok(kept)
}
