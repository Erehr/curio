//! Programs plugins use (FFmpeg, yt-dlp …), found once by Curio rather than searched for by each plugin.
//! A missing one shows in Settings › Plugins with where to get it. Curio downloads none by itself, only a plugin's own copy when asked (`tool_downloads.rs`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};

use super::manifest::Manifest;

pub struct Tool {
    pub name: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    /// The program's name without `.exe`.
    pub exe: &'static str,
    pub version_args: &'static [&'static str],
    pub homepage: &'static str,
}

pub const TOOLS: &[Tool] = &[
    Tool { name: "ffmpeg", title: "FFmpeg", about: "converts and reads video and sound", exe: "ffmpeg", version_args: &["-version"], homepage: "https://ffmpeg.org/download.html" },
    Tool { name: "ffprobe", title: "FFprobe", about: "reads what video and sound files hold; comes with FFmpeg", exe: "ffprobe", version_args: &["-version"], homepage: "https://ffmpeg.org/download.html" },
    Tool { name: "yt-dlp", title: "yt-dlp", about: "downloads video from YouTube and many other sites", exe: "yt-dlp", version_args: &["--version"], homepage: "https://github.com/yt-dlp/yt-dlp#installation" },
    Tool { name: "gallery-dl", title: "gallery-dl", about: "downloads pictures from galleries and social sites", exe: "gallery-dl", version_args: &["--version"], homepage: "https://codeberg.org/mikf/gallery-dl#installation" },
    Tool { name: "exiftool", title: "ExifTool", about: "reads and writes metadata in pictures and video", exe: "exiftool", version_args: &["-ver"], homepage: "https://exiftool.org" },
    Tool { name: "magick", title: "ImageMagick", about: "converts and edits pictures", exe: "magick", version_args: &["-version"], homepage: "https://imagemagick.org/script/download.php" },
    Tool { name: "7z", title: "7-Zip", about: "packs and unpacks archives", exe: "7z", version_args: &[], homepage: "https://www.7-zip.org/download.html" },
];

pub fn tool(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

fn overrides_file() -> PathBuf {
    crate::core::system::app_dirs::data_dir().join("tools.json")
}

/// Paths the person chose in Settings, by tool name.
pub fn overrides() -> HashMap<String, PathBuf> {
    std::fs::read(overrides_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Sets or, with `None`, forgets the path chosen for a tool.
pub fn set_path(name: &str, path: Option<&Path>) -> Result<(), String> {
    let t = tool(name).ok_or_else(|| format!("Curio doesn't know a tool called {name}"))?;
    let mut all = overrides();
    match path {
        Some(p) if !p.is_file() => return Err(format!("{} isn't a file", p.display())),
        Some(p) => {
            all.insert(t.name.into(), p.to_path_buf());
        }
        None => {
            all.remove(t.name);
        }
    }
    let file = overrides_file();
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(&file, serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Folders package managers put programs in, which a program started from the desktop may not have on its PATH.
pub(crate) fn usual_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(windows) {
        if let Some(l) = std::env::var_os("LOCALAPPDATA") {
            v.push(PathBuf::from(&l).join("Microsoft").join("WinGet").join("Links"));
        }
        if let Some(h) = std::env::var_os("USERPROFILE") {
            v.push(PathBuf::from(&h).join("scoop").join("shims"));
        }
        v.push(PathBuf::from(r"C:\ProgramData\chocolatey\bin"));
        v.push(PathBuf::from(r"C:\Program Files\7-Zip"));
        v.push(PathBuf::from(r"C:\Program Files\ImageMagick"));
    } else {
        v.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/snap/bin"].map(PathBuf::from));
        if let Some(h) = std::env::var_os("HOME") {
            v.push(PathBuf::from(h).join(".local").join("bin"));
        }
    }
    v
}

/// Where a server's programs can be put that its container or package manager doesn't have.
fn own_dir() -> PathBuf {
    crate::core::system::app_dirs::data_dir().join("tools")
}

/// The PATH for a program of `plugin` that looks for others itself, such as yt-dlp for a JavaScript runtime, when some are in the data folder or the plugin's own.
pub fn path_with_own(plugin: &str) -> Option<String> {
    let own: Vec<PathBuf> = [plugin_dir(plugin), own_dir()].into_iter().filter(|d| d.is_dir()).collect();
    if own.is_empty() {
        return None;
    }
    let all = own.into_iter().chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>());
    std::env::join_paths(all).ok()?.into_string().ok()
}

/// The folder in a plugin's data with the programs it downloaded for itself. `plugin.data` writes nothing there, so a page shown on another device can't put a program of its choice on this computer.
pub const PLUGIN_TOOLS: &str = "tools";

pub fn plugin_dir(plugin: &str) -> PathBuf {
    super::pages::plugin_data(plugin).join(PLUGIN_TOOLS)
}

fn file_name(exe: &str) -> String {
    if cfg!(windows) { format!("{exe}.exe") } else { exe.to_string() }
}

/// Where a plugin's own copy of a program is, or would be.
pub fn plugin_copy(plugin: &str, exe: &str) -> PathBuf {
    plugin_dir(plugin).join(file_name(exe))
}

fn find_with(t: &'static Tool, plugin: Option<&str>, ov: &HashMap<String, PathBuf>) -> Option<PathBuf> {
    if let Some(p) = ov.get(t.name).filter(|p| p.is_file()) {
        return Some(p.clone());
    }
    if let Some(p) = plugin.map(|id| plugin_copy(id, t.exe)).filter(|p| p.is_file()) {
        return Some(p);
    }
    let exe = file_name(t.exe);
    let found = match t.name {
        "ffmpeg" | "ffprobe" => crate::core::media::ffmpeg::find(t.exe),
        // before the computer's own, which may be older
        _ => Some(own_dir().join(&exe)).filter(|p| p.is_file()).or_else(|| crate::core::system::filesystem::which(t.exe)),
    };
    found.or_else(|| usual_dirs().into_iter().map(|d| d.join(&exe)).find(|p| p.is_file()))
}

/// Where a tool is for a plugin: the path chosen in Settings, the plugin's own copy, `tools` in the data folder, the PATH, then the usual install folders; FFmpeg's two programs as Curio finds its own. Looked up each time, so a program put in place is seen without restarting.
pub fn find(name: &str, plugin: &str) -> Option<PathBuf> {
    find_with(tool(name)?, Some(plugin), &overrides())
}

static VERSIONS: Mutex<Option<HashMap<PathBuf, (SystemTime, Option<String>)>>> = Mutex::new(None);

/// The version already probed for this executable, without running it.
fn cached_version(path: &Path) -> Option<String> {
    let changed = std::fs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    VERSIONS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(path)).and_then(|(at, v)| (*at == changed).then(|| v.clone()).flatten())
}

/// The first line the program prints about its version, kept until the file changes.
pub fn version(t: &Tool, path: &Path) -> Option<String> {
    version_within(t, path, Duration::from_secs(5))
}

/// The same with more time, for a program just downloaded, whose first start is the slowest.
pub fn version_within(t: &Tool, path: &Path, time: Duration) -> Option<String> {
    let changed = std::fs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    if let Some((at, v)) = VERSIONS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).get(path) {
        if *at == changed {
            return v.clone();
        }
    }
    let args: Vec<String> = t.version_args.iter().map(|s| s.to_string()).collect();
    let v = crate::core::system::process::run(&path.to_string_lossy(), &args, None, time).ok().and_then(|o| {
        let text = String::from_utf8_lossy(&o.stdout).to_string() + &o.stderr;
        text.lines().map(str::trim).find(|l| !l.is_empty()).map(short_version)
    });
    VERSIONS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(path.to_path_buf(), (changed, v.clone()));
    v
}

/// A program checked under another name has the version read there.
pub fn moved(from: &Path, to: &Path) {
    let mut all = VERSIONS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = all.as_mut().and_then(|m| m.remove(from)) {
        all.get_or_insert_with(HashMap::new).insert(to.to_path_buf(), v);
    }
}

/// `ffmpeg version 7.1-full_build Copyright …` → `7.1-full_build`: the first word after "version" that is a number, as are `n9.0` and a snapshot's `N-121000`.
fn short_version(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    let after = lower.find("version").map(|i| &line[i + "version".len()..]).unwrap_or(line);
    let words: Vec<&str> = after.split(|c: char| c.is_whitespace() || c == ':').filter(|w| !w.is_empty()).collect();
    let number = |w: &str| w.trim_start_matches("N-").trim_start_matches(['n', 'v']).starts_with(|c: char| c.is_ascii_digit());
    let v = words.iter().find(|w| number(w)).or(words.first()).copied().unwrap_or(line);
    v.chars().take(60).collect()
}

fn describe_with(t: &'static Tool, plugin: Option<&Manifest>, paths: bool, probe_version: bool) -> Value {
    let ov = overrides();
    let found = find_with(t, plugin.map(|m| m.id.as_str()), &ov);
    let version = found.as_deref().and_then(|p| if probe_version { version(t, p) } else { cached_version(p) });
    let mut v = json!({"name": t.name, "title": t.title, "about": t.about, "found": found.is_some(), "version": version, "homepage": t.homepage, "chosen": ov.contains_key(t.name)});
    if let Some(m) = plugin {
        v["own"] = json!(found.as_deref() == Some(plugin_copy(&m.id, t.exe).as_path()));
        v["downloadable"] = json!(m.tool_downloads.get(t.name).is_some_and(|d| super::tool_downloads::address(d).is_some()));
        v["job"] = json!(super::tool_downloads::job(&m.id, t.name));
    }
    if paths {
        v["path"] = json!(found.map(|p| p.to_string_lossy().to_string()));
    }
    v
}

/// What Settings and `tool.list` show for a tool, for `plugin` with its own copy; `path` only when `paths` is set.
pub fn describe(t: &'static Tool, plugin: Option<&Manifest>, paths: bool) -> Value {
    describe_with(t, plugin, paths, true)
}

/// Like `describe`, without spawning the program to probe its version; uses any already-cached version.
pub fn describe_fast(t: &'static Tool, plugin: Option<&Manifest>, paths: bool) -> Value {
    describe_with(t, plugin, paths, false)
}
