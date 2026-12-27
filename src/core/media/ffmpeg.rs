//! Reads video and sound with the ffmpeg and ffprobe programs: the FFmpeg that comes with Curio, or one of the person's own; docs/features/viewer/media.md says where it is looked for. Plugins get the same one.
//! * probe with `ffprobe -v error -print_format json -show_format -show_streams`
//! * rotation from the stream's side_data_list (else tags.rotate); -90 → 270; 90/270 swap w/h
//! * frame captured at 1.5 s, or at duration × 0.25 when the clip is shorter than 1.5 s

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use image::DynamicImage;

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
fn input(src: &Path) -> [String; 4] {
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
        artist: format_tag(&v, &["artist", "author", "uploader", "album_artist"]),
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
    drawn(tmp, |out| video_frame(src, out, max, moment))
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

fn video_frame(src: &Path, out: &Path, max: u32, moment: Moment) -> Result<Probe, String> {
    let ff = ffmpeg().ok_or("ffmpeg is not available")?;
    let pr = probe(src).unwrap_or_default();
    let dur = pr.duration.unwrap_or(0.0);
    let seek = match moment {
        Moment::Opening => None,
        Moment::At(t) if dur == 0.0 || t <= dur => Some(t),
        _ if dur > 0.0 && dur < VIDEO_CAPTURE_AT => Some(dur * VIDEO_SHORT_FACTOR),
        _ => Some(VIDEO_CAPTURE_AT),
    };
    let fits = drawings(&pr, &format!("scale=w='min({max},iw)':h='min({max},ih)':force_original_aspect_ratio=decrease"));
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

/// 8-bit 4:2:0 pixel formats supported across WebView H.264/H.265 decoders; 10-bit and 4:2:2/4:4:4 streams often fail despite `canPlayType`.
fn is_web_pix_fmt(pix_fmt: Option<&str>) -> bool {
    matches!(pix_fmt, None | Some("yuv420p") | Some("yuvj420p"))
}

/// Containers and codecs the window's player plays directly, as it said it reads them (`set_player_codecs`).
pub fn natively_playable(ext: &str, p: &Probe) -> bool {
    // MP4 and its kin (mov, which Chromium reads as MP4), MP3, WAV, FLAC and AAC play everywhere; WebM and Ogg only where the player reads their codecs
    let container_ok = match ext {
        "mp4" | "m4v" | "3gp" | "mov" | "mp3" | "wav" | "m4a" | "flac" | "aac" => true,
        "webm" => plays("VP9") || plays("VP8"),
        "ogv" | "ogm" | "ogg" | "oga" | "opus" => plays("Theora") || plays("Opus") || plays("Vorbis"),
        _ => false,
    };
    let ok = |c: Option<&str>| c.is_none_or(|c| player_name(c).is_some_and(plays));
    let pix_ok = !matches!(p.video_codec.as_deref(), Some("h264") | Some("hevc")) || is_web_pix_fmt(p.pix_fmt.as_deref());
    container_ok && ok(p.video_codec.as_deref()) && pix_ok && ok(p.audio_codec.as_deref())
}

/// The player's name for a codec FFmpeg names, as `mediaEngine.js` asks the player about it.
fn player_name(codec: &str) -> Option<&'static str> {
    Some(match codec {
        "h264" => "H.264",
        "hevc" => "H.265",
        "av1" => "AV1",
        "vp9" => "VP9",
        "vp8" => "VP8",
        "theora" => "Theora",
        "aac" => "AAC",
        "mp3" => "MP3",
        "opus" => "Opus",
        "vorbis" => "Vorbis",
        "flac" => "FLAC",
        "pcm_s16le" | "pcm_s24le" | "pcm_f32le" => "WAV",
        _ => return None,
    })
}

/// What the window's player says it reads: Chromium's until it says (WebView2's on Windows); a Mac's WebKit reads AV1 only with the hardware for it, and Ogg Theora not at all.
static PLAYER: std::sync::LazyLock<parking_lot::RwLock<Vec<String>>> = std::sync::LazyLock::new(|| parking_lot::RwLock::new(["H.264", "AV1", "VP9", "VP8", "Theora", "AAC", "MP3", "Opus", "Vorbis", "FLAC", "WAV"].map(String::from).to_vec()));

fn plays(name: &str) -> bool {
    PLAYER.read().iter().any(|p| p == name)
}

pub fn set_player_codecs(plays: Vec<String>) {
    *PLAYER.write() = plays;
}

/// Make a web-playable copy in the cache: remux when the codecs are fine (fast), otherwise transcode to 8-bit H.264/AAC. Returns the cached file, or an error once `stop` is set.
pub fn playable_copy(src: &Path, cache: &Path, key: &str, force_reencode: bool, stop: &AtomicBool) -> Result<PathBuf, String> {
    let ff = ffmpeg().ok_or("ffmpeg is not available - install it or put ffmpeg next to the program")?;
    std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    let out = cache.join(format!("{key}.mp4"));
    if out.exists() {
        return Ok(out);
    }
    // a second request for the same video waits for the first conversion instead of starting its own
    let lock = TRANSCODES.lock().entry(cache.join(key)).or_default().clone();
    let held = lock.lock();
    let r = if out.exists() { Ok(out) } else { transcode(&ff, src, cache, key, out, force_reencode, stop) };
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

fn transcode(ff: &Path, src: &Path, cache: &Path, key: &str, out: PathBuf, force_reencode: bool, stop: &AtomicBool) -> Result<PathBuf, String> {
    // a file that couldn't be probed isn't taken for one without a video
    let p = probe(src)?;
    let audio_only = p.video_codec.is_none();
    let copy_video = !force_reencode && matches!(p.video_codec.as_deref(), Some("h264")) && is_web_pix_fmt(p.pix_fmt.as_deref());
    let copy_audio = !force_reencode && matches!(p.audio_codec.as_deref(), Some("aac") | Some("mp3"));
    let audio: Vec<String> = if copy_audio { vec!["-c:a".into(), "copy".into()] } else { vec!["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()] };
    let videos: Vec<Vec<String>> = if audio_only {
        vec![vec!["-vn".into()]]
    } else if copy_video {
        vec![vec!["-c:v".into(), "copy".into()]]
    } else {
        // 4:2:0 encoders reject odd dimensions; truncating to even keeps even inputs untouched
        let fits = drawings(&p, "scale=trunc(iw/2)*2:trunc(ih/2)*2");
        fits.iter().flat_map(|fit| h264_encoders().into_iter().map(move |(name, opts)| ["-vf", fit, "-force_key_frames", KEY_EVERY, "-c:v", name].iter().chain(opts.iter()).map(|s| s.to_string()).collect())).collect()
    };
    let mut last = String::new();
    for video in videos {
        let tmp = cache.join(format!("{key}.{:016x}.part.mp4", fastrand::u64(..)));
        let mut args: Vec<String> = ["-y", "-v", "error"].iter().map(|s| s.to_string()).chain(input(src)).collect();
        if !audio_only {
            // capital V skips attached cover art streams so only the actual video track is encoded
            args.extend(["-map".into(), "0:V:0".into(), "-map".into(), "0:a:0?".into()]);
        }
        args.extend(video);
        args.extend(audio.iter().cloned());
        args.extend(["-movflags".into(), "+faststart".into(), tmp.to_string_lossy().to_string()]);
        match process::run_lines(&ff.to_string_lossy(), &args, None, None, &[], Duration::from_secs(3600), stop, &mut |_, _| {}, 16 << 10) {
            Ok(r) if r.stopped => {
                let _ = std::fs::remove_file(&tmp);
                return Err("the conversion was stopped".into());
            }
            Ok(r) if r.status == Some(0) && tmp.exists() => {
                if let Err(e) = std::fs::rename(&tmp, &out) {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(e.to_string());
                }
                return Ok(out);
            }
            Ok(r) => last = r.stderr.trim().to_string(),
            Err(e) => last = e,
        }
        let _ = std::fs::remove_file(&tmp);
    }
    Err(format!("ffmpeg could not convert the video: {last}"))
}

fn audio_cover(src: &Path, out: &Path) -> Result<(), String> {
    let ff = ffmpeg().ok_or("ffmpeg is not available")?;
    let args: Vec<String> = ["-y", "-v", "error"].iter().map(|s| s.to_string()).chain(input(src)).chain(["-map".into(), "0:v:0".into(), "-frames:v".into(), "1".into(), out.to_string_lossy().to_string()]).collect();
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
    let r = process::run_streamed(&ff.to_string_lossy(), &args, Duration::from_secs(180), &mut |chunk| {
        bytes += chunk.len();
        each(&mut kept, chunk);
    })?;
    if bytes < 2 {
        return Err(format!("could not read the sound: {}", r.stderr.trim()));
    }
    Ok(kept)
}
