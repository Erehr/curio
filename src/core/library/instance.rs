//! One library, one writer. Every window of the app is its own process, so different libraries
//! can be open side by side. A library is held with an operating-system file lock: the second
//! window that asks for it is sent to the window that already has it, because two processes
//! would each run a scanner, a thumbnail queue and in-memory caches over the same data.
//! The lock disappears by itself when a process ends, so a crash never leaves a library stuck.
//!
//! Each process also listens on a private loopback port (with a random token kept in the
//! library folder, readable only by this user) so another window can bring it to the front or
//! hand it files ("Add to Other Library").
//! A process may hold a library in the background for the API, with no window (`Holder::background`); it gives the library up when asked.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::library::backup;
use crate::core::system::phone;

const LOCK_FILE: &str = "instance.lock";
const INFO_FILE: &str = "instance.json";

/// Whether a library's file of this name is about the process that holds it.
pub fn is_lock(name: &str) -> bool {
    [LOCK_FILE, INFO_FILE].contains(&name)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Holder {
    pub pid: u32,
    pub port: u16,
    pub token: String,
    /// When this window took the library and when it last had the focus, for the API's default library.
    #[serde(default)]
    pub opened: i64,
    #[serde(default)]
    pub focused: i64,
    /// Held for the API with no window (`--headless`); it ends when idle, and gives the library up to a window that asks.
    #[serde(default)]
    pub background: bool,
    /// The window's id for the API's window operations; it stays when the window switches libraries.
    #[serde(default)]
    pub window: String,
}

/// Held for as long as this process has the library open.
pub struct InstanceLock {
    file: Arc<File>,
    info: PathBuf,
}

/// Looks after the drive a library was opened on; apart from its lock, since a drive on a lost network can take a minute to answer.
pub struct DriveCheck {
    file: Arc<File>,
    pub library: PathBuf,
}

impl DriveCheck {
    /// Whether the library is out of reach for what was opened with it: its drive is away, or was for a moment, which nothing open on it survives.
    pub fn lost(&self) -> bool {
        !is_library(&self.library) || self.file.metadata().is_err() || File::open(self.library.join(LOCK_FILE)).is_ok_and(|now| mounted_anew(&self.file, &now))
    }
}

/// Whether the drive was mounted again between the openings of two files on it. An open file keeps the mount it came from, so the numbers differ.
#[cfg(any(target_os = "android", target_os = "linux"))]
fn mounted_anew(old: &File, now: &File) -> bool {
    use std::os::fd::AsRawFd;
    let mount = |f: &File| std::fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd())).ok()?.lines().find_map(|l| l.strip_prefix("mnt_id:").map(|n| n.trim().to_string()));
    mount(old).zip(mount(now)).is_some_and(|(a, b)| a != b)
}

#[cfg(target_os = "macos")]
fn mounted_anew(old: &File, now: &File) -> bool {
    use std::os::unix::fs::MetadataExt;
    old.metadata().ok().zip(now.metadata().ok()).is_some_and(|(a, b)| a.dev() != b.dev())
}

/// A file opened before then can't even be asked about, which `lost` finds first.
#[cfg(windows)]
fn mounted_anew(_: &File, _: &File) -> bool {
    false
}

impl InstanceLock {
    /// Rewrites what other processes read about this holder.
    pub fn update(&self, me: &Holder) {
        write_private(&self.info, &serde_json::to_vec(me).unwrap_or_default());
    }

    pub fn drive_check(&self) -> DriveCheck {
        DriveCheck { file: self.file.clone(), library: self.info.parent().map(Path::to_path_buf).unwrap_or_default() }
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // after its drive was away another process may hold the library
        if self.info.parent().and_then(read_info).is_some_and(|h| h.pid == std::process::id()) {
            let _ = std::fs::remove_file(&self.info);
        }
    }
}

pub enum Acquired {
    Mine(InstanceLock),
    /// Another window has it (details are missing only in the instant it is starting up).
    Elsewhere(Option<Holder>),
}

fn read_info(lib: &Path) -> Option<Holder> {
    serde_json::from_str(&std::fs::read_to_string(lib.join(INFO_FILE)).ok()?).ok()
}

pub use crate::core::consts::LIBRARY_SUFFIX;

/// A library folder's name without its suffix.
pub fn library_name(path: &Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    name.strip_suffix(LIBRARY_SUFFIX).map(String::from).unwrap_or(name)
}

/// Only a folder holding a library database counts, or a restored one still to take its place; opening must never turn other folders into libraries.
pub fn is_library(path: &Path) -> bool {
    ["library.db", backup::PENDING].iter().any(|f| path.join(f).is_file())
}

pub const OPEN_LIBRARY_RENAME: &str = "That library is open. Close its window first, or rename it from another window.";

/// Rename a library folder to `<name>.curio` beside it. Refused while any window holds it.
pub fn rename_library(from: &Path, name: &str) -> Result<PathBuf, String> {
    if holder(from).is_some() {
        return Err(OPEN_LIBRARY_RENAME.into());
    }
    if name.trim().is_empty() {
        return Err("The name is empty".into());
    }
    let clean = crate::core::import::sanitize_name(name.trim());
    let to = from.with_file_name(format!("{clean}{LIBRARY_SUFFIX}"));
    if to == from {
        return Ok(to);
    }
    // on a file system that ignores case, a name changed only in case is the folder itself
    if to.exists() && std::fs::canonicalize(&to).ok() != std::fs::canonicalize(from).ok() {
        return Err(format!("{} already exists there", to.display()));
    }
    // a background holder that just let go may still be closing its files
    let started = std::time::Instant::now();
    loop {
        match std::fs::rename(from, &to) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && started.elapsed() < RELEASE_WAIT => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(e) => return Err(format!("Couldn't rename the library folder: {e}")),
        }
    }
}

/// Wait until the process `pid` no longer holds a library, as one ending by itself does.
pub fn wait_gone(lib: &Path, pid: u32, limit: std::time::Duration) {
    let started = std::time::Instant::now();
    while holder(lib).is_some_and(|h| h.pid == pid) && started.elapsed() < limit {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Ask a library's background holder to give it up. False when a window holds it, or the holder is busy; with `show` a busy holder then shows its window.
pub fn release(lib: &Path, show: bool) -> bool {
    let Some(h) = holder(lib).filter(|h| h.background) else { return false };
    let released = tell(&h, "release", &serde_json::json!({ "show": show })).is_ok_and(|r| r["released"] == true);
    if released {
        wait_gone(lib, h.pid, RELEASE_WAIT);
    }
    released && holder(lib).is_none()
}

const RELEASE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Wait for the process holding a library to finish, for a relaunch that replaces it.
pub fn wait_until_free(lib: &Path, limit: std::time::Duration) {
    let started = std::time::Instant::now();
    while holder(lib).is_some() && started.elapsed() < limit {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

pub fn acquire(lib: &Path, me: &Holder) -> Result<Acquired, String> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lib.join(LOCK_FILE))
        .map_err(|e| format!("cannot open the library lock: {e}"))?;
    let mut tries = 0;
    let got = loop {
        match file.try_lock() {
            // another window may only be looking (see `holder`); after a crash the details of a window that is gone are still there
            Err(std::fs::TryLockError::WouldBlock) if tries < if read_info(lib).is_none() { LOOK_TRIES } else { STALE_TRIES } => {
                tries += 1;
                std::thread::sleep(LOOK_PAUSE);
            }
            // a phone's shared storage has no such locks, and the app no second process that could open the library
            Err(std::fs::TryLockError::Error(e)) if phone::is_phone() && e.kind() == std::io::ErrorKind::Unsupported => break Ok(()),
            other => break other,
        }
    };
    match got {
        Ok(()) => {
            let info = lib.join(INFO_FILE);
            write_private(&info, &serde_json::to_vec(me).unwrap_or_default());
            Ok(Acquired::Mine(InstanceLock { file: Arc::new(file), info }))
        }
        Err(std::fs::TryLockError::WouldBlock) => Ok(Acquired::Elsewhere(read_info(lib))),
        Err(std::fs::TryLockError::Error(e)) => Err(format!("cannot lock the library: {e}")),
    }
}

/// Looking takes the lock for an instant, so two looks at once would each see the other as a holder.
static LOOKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
const LOOK_TRIES: u32 = 10;
const STALE_TRIES: u32 = 3;
const LOOK_PAUSE: std::time::Duration = std::time::Duration::from_millis(20);

/// Who has this library open right now, without keeping any lock.
pub fn holder(lib: &Path) -> Option<Holder> {
    let _one_at_a_time = LOOKING.lock().unwrap_or_else(|e| e.into_inner());
    let file = OpenOptions::new().read(true).write(true).open(lib.join(LOCK_FILE)).ok()?;
    for _ in 0..LOOK_TRIES {
        match file.try_lock() {
            Ok(()) => {
                // left by a window that crashed
                let _ = std::fs::remove_file(lib.join(INFO_FILE));
                return None;
            }
            // a window holding the library writes its details straight away; without them it is most likely another window looking
            Err(std::fs::TryLockError::WouldBlock) => {
                if let Some(h) = read_info(lib) {
                    return Some(h);
                }
                std::thread::sleep(LOOK_PAUSE);
            }
            Err(_) => return None,
        }
    }
    Some(Holder::default())
}

/// Ask the window holding a library to do something. Returns Err when it can't be reached.
pub fn tell(holder: &Holder, route: &str, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    static AGENT: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(5)).timeout_read(std::time::Duration::from_secs(120)).build());
    tell_with(&AGENT, holder, route, body)
}

/// Like `tell`, with a short read timeout, for control signals (`quit`, `focus`, `event`) that must not stall on an unresponsive window.
pub fn tell_quick(holder: &Holder, route: &str, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    static AGENT: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(2)).timeout_read(std::time::Duration::from_secs(5)).build());
    tell_with(&AGENT, holder, route, body)
}

/// Like `tell`, without a read timeout, for long cross-drive transfers that must finish and verify before returning.
pub fn tell_long(holder: &Holder, route: &str, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    static AGENT: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(5)).build());
    tell_with(&AGENT, holder, route, body)
}

fn tell_with(agent: &ureq::Agent, holder: &Holder, route: &str, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    if holder.port == 0 {
        return Err("that window is still starting".into());
    }
    let url = format!("http://127.0.0.1:{}/{route}", holder.port);
    let resp = agent
        .post(&url)
        .set("X-Curio-Token", &holder.token)
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
        .map_err(|e| format!("could not reach the other window: {e}"))?;
    // `into_string` stops at 10 MB; a long item list can be larger
    let mut text = String::new();
    std::io::Read::read_to_string(&mut resp.into_reader(), &mut text).map_err(|e| e.to_string())?;
    Ok(serde_json::from_str(&text).unwrap_or(serde_json::Value::Null))
}

// ---------------------------------------------------------------- moving items between libraries

const TRANSFER_MAX_AGE_MS: i64 = 60 * 60 * 1000;

/// What the source window knows about the files it is handing over (tags, rating, notes …),
/// left where the receiving window can read it because a file drop only carries paths. `from` is the library they are of.
pub fn write_transfer(data_dir: &Path, from: &Path, items: Vec<(String, serde_json::Value)>) {
    let map: serde_json::Map<String, serde_json::Value> = items.into_iter().collect();
    let body = serde_json::json!({ "at": crate::core::model::now_ms(), "from": from, "items": map });
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(data_dir.join("transfer.json"), serde_json::to_vec(&body).unwrap_or_default());
}

fn last_transfer(data_dir: &Path) -> Option<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(data_dir.join("transfer.json")).ok()?).ok()?;
    (crate::core::model::now_ms() - v["at"].as_i64()? <= TRANSFER_MAX_AGE_MS).then_some(v)
}

pub fn read_transfer(data_dir: &Path) -> serde_json::Map<String, serde_json::Value> {
    last_transfer(data_dir).and_then(|v| v["items"].as_object().cloned()).unwrap_or_default()
}

/// Which of these files are assets a window handed over: their library and their ids there, and the paths that are none.
pub fn handed_over(data_dir: &Path, paths: Vec<PathBuf>) -> (Option<(PathBuf, Vec<String>)>, Vec<PathBuf>) {
    let Some(v) = last_transfer(data_dir) else { return (None, paths) };
    let Some(from) = v["from"].as_str().map(PathBuf::from).filter(|l| is_library(l)) else { return (None, paths) };
    let (mut ids, mut rest) = (vec![], vec![]);
    for p in paths {
        match v["items"][transfer_key(&p.to_string_lossy())]["uid"].as_str() {
            Some(id) => ids.push(id.to_string()),
            None => rest.push(p),
        }
    }
    ((!ids.is_empty()).then_some((from, ids)), rest)
}

/// Dropped paths and stored paths can differ in case and slashes on Windows.
pub fn transfer_key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// A file inside another library's own store belongs to that library: it has to be copied.
pub fn in_library_store(path: &Path) -> bool {
    path.parent().is_some_and(|dir| {
        dir.components().any(|c| {
            let n = c.as_os_str().to_string_lossy().to_lowercase();
            n.ends_with(".library") || n.ends_with(LIBRARY_SUFFIX)
        })
    })
}

/// The file holds the control token; without it other processes can't reach this one, and nothing else is lost.
fn write_private(path: &Path, data: &[u8]) {
    let _ = crate::core::system::filesystem::write_private(path, data);
}
