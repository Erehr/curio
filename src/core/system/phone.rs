//! What a phone lets the app do with its shared storage, where photos, downloads and other apps' files are. The app for Android tells it (`src/android/native.rs`) before anything is read; a computer has none of this.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::RwLock;

use crate::core::consts::LIBRARY_SUFFIX;
use crate::core::system::{app_dirs, filesystem};

/// What of the shared storage the app may see and change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Its own files alone. A listing leaves out all others without a word, so it says nothing about them.
    Nothing,
    /// The pictures and videos the person chose, to read. Listings leave out every other file, and one no longer chosen looks the same as one that is gone.
    Chosen,
    /// Everyone's pictures and videos, to read. Listings leave out every other file.
    Pictures,
    /// Every file, to read and change.
    All,
}

#[derive(PartialEq)]
struct Shared {
    /// The phone's own shared storage, then its memory cards.
    volumes: Vec<PathBuf>,
    access: Access,
}

static SHARED: RwLock<Option<Shared>> = RwLock::new(None);

/// Files Android counts as pictures or videos on every version. Others that show here may be hidden from the app on some phones.
const PICTURES: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "heif", "avif", "mp4", "m4v", "3gp", "3g2", "mkv", "webm", "mov", "avi"];

/// Whether libraries are kept the way a phone needs it. Tests set the variable, to have that on a computer.
pub fn is_phone() -> bool {
    cfg!(target_os = "android") || std::env::var_os("CURIO_AS_PHONE").is_some()
}

/// Answers whether that is something new.
pub fn set_shared(volumes: Vec<PathBuf>, access: Access) -> bool {
    let now = Some(Shared { volumes, access });
    let mut shared = SHARED.write();
    let changed = *shared != now;
    *shared = now;
    changed
}

/// What the app may do at `path`; None where no permission decides it.
pub fn access(path: &Path) -> Option<Access> {
    SHARED.read().as_ref().filter(|s| s.volumes.iter().any(|v| path.starts_with(v))).map(|s| s.access)
}

/// Whether this is all of the shared storage, or a whole memory card.
pub fn is_volume(path: &Path) -> bool {
    SHARED.read().as_ref().is_some_and(|s| s.volumes.iter().any(|v| v == path))
}

/// The phone's own shared storage, which stays when the app is uninstalled.
pub fn shared_storage() -> Option<PathBuf> {
    SHARED.read().as_ref().and_then(|s| s.volumes.first().cloned())
}

/// Where a library keeps thumbnails when not in its own folder. Android's media service has a hand in every file of the shared storage, so thousands of small ones are made and opened many times faster in the app's own.
pub fn thumbnails_for(library: &Path) -> Option<PathBuf> {
    access(library).map(|_| app_dirs::data_dir().join("Thumbnails"))
}

/// Has galleries and other apps leave out what is in the library in this folder.
pub fn keep_from_gallery(library: &Path) -> std::io::Result<()> {
    if access(library).is_some() { std::fs::write(library.join(".nomedia"), []) } else { Ok(()) }
}

/// Whether the app would see a file of this name at `path` if it was there.
pub fn shows(path: &Path) -> bool {
    match access(path) {
        None | Some(Access::All) => true,
        Some(Access::Pictures) => PICTURES.contains(&filesystem::ext_of(path).as_str()),
        Some(Access::Nothing | Access::Chosen) => false,
    }
}

/// How long Android keeps what is in its bin.
const BIN: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Puts a file into the phone's own bin, where the gallery shows it until Android deletes it: it stays in its folder, under a name that says so. A folder's files go to the folder above it.
/// The files of a library have no bin, since no gallery shows them, and are deleted.
pub fn bin(path: &Path) -> io::Result<()> {
    if access(path).is_none() || path.ancestors().any(|a| a.to_string_lossy().ends_with(LIBRARY_SUFFIX)) {
        return std::fs::remove_file(path);
    }
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if !path.is_dir() {
        return bin_into(dir, path);
    }
    for entry in walkdir::WalkDir::new(path).contents_first(true) {
        let entry = entry?;
        if entry.file_type().is_dir() { std::fs::remove_dir(entry.path())? } else { bin_into(dir, entry.path())? }
    }
    Ok(())
}

fn bin_into(dir: &Path, file: &Path) -> io::Result<()> {
    let ends = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default() + BIN;
    let name = filesystem::name_of(file);
    let to = (0..).map(|n| dir.join(format!(".trashed-{}-{name}", ends.as_secs() + n))).find(|to| !to.exists()).ok_or(io::ErrorKind::AlreadyExists)?;
    std::fs::rename(file, to)
}
