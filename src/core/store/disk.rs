//! The store's file primitives: links, copies, renames and removals on disk.

use std::io;
use std::path::{Path, PathBuf};
use crate::core::db::fold_path;
use crate::core::system::filesystem;
use crate::core::system::logging;
use crate::core::system::phone;

/// What an asset has on disk for the library folders it is in, beside its own file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entries {
    /// A hard link in each.
    Linked,
    /// A copy in each, on a drive without hard links.
    Copied,
    /// Nothing more: an asset of the library has its one file in one of them, one indexed in place its file in the location, and the index alone knows the rest. Android has no hard links, and copies would take the space of every photo in a folder twice. A computer that opens the library gives its folders their entries.
    Own,
}

impl Entries {
    /// What the store in `dir` gets on this system.
    pub fn of(dir: &Path) -> Entries {
        if phone::is_phone() {
            Entries::Own
        } else if probe_hard_links(dir) {
            Entries::Linked
        } else {
            Entries::Copied
        }
    }

    pub fn links(self) -> bool {
        self == Entries::Linked
    }
}

/// Whether `dir` (created when missing) is on a filesystem that supports hard links.
pub fn probe_hard_links(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let a = dir.join(format!(".curio-link-probe-{}", fastrand::u32(..)));
    let b = a.with_extension("2");
    let ok = std::fs::write(&a, b"probe").is_ok() && std::fs::hard_link(&a, &b).is_ok();
    let _ = std::fs::remove_file(&b);
    let _ = std::fs::remove_file(&a);
    ok
}

/// Rename a file or directory without ever replacing what is at `dest`. A change of case only is allowed.
#[cfg(windows)]
pub fn rename_no_clobber(src: &Path, dest: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    // the raw call needs the `\\?\` form for paths past 260 characters, which std adds by itself
    let w = |p: &Path| -> Vec<u16> {
        // the verbatim form takes no forward slashes
        let s = p.as_os_str().to_string_lossy().replace('/', "\\");
        let long = if s.starts_with(r"\\?\") {
            s.to_string()
        } else if let Some(unc) = s.strip_prefix(r"\\") {
            format!(r"\\?\UNC\{unc}")
        } else {
            format!(r"\\?\{s}")
        };
        std::ffi::OsStr::new(&long).encode_wide().chain(std::iter::once(0)).collect()
    };
    let (s, d) = (w(src), w(dest));
    // without MOVEFILE_REPLACE_EXISTING the call fails when `dest` exists, atomically
    unsafe { MoveFileExW(PCWSTR(s.as_ptr()), PCWSTR(d.as_ptr()), MOVE_FILE_FLAGS(0)) }.map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}

/// Rename a file or directory without ever replacing what is at `dest`.
#[cfg(not(windows))]
pub fn rename_no_clobber(src: &Path, dest: &Path) -> io::Result<()> {
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    // RENAME_NOREPLACE refuses an existing `dest` in the same step; a filesystem without it falls back to looking first
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e));
        let (s, d) = (c(src)?, c(dest)?);
        if unsafe { libc::renameat2(libc::AT_FDCWD, s.as_ptr(), libc::AT_FDCWD, d.as_ptr(), libc::RENAME_NOREPLACE) } == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::ENOSYS) | Some(libc::EINVAL) => {}
            Some(libc::EEXIST) if same_entry(src, dest) => return change_case(src, dest),
            _ => return Err(err),
        }
    }
    if std::fs::symlink_metadata(dest).is_ok() {
        if !same_entry(src, dest) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} already exists", dest.display())));
        }
        // Android's shared storage says it did and keeps the name
        #[cfg(target_os = "android")]
        return change_case(src, dest);
    }
    std::fs::rename(src, dest)
}

/// Gives a file a new case of its name on a drive that ignores case, which takes it only by way of another name. That one stays in sight, so a file left there is found again.
#[cfg(any(target_os = "android", target_os = "linux"))]
fn change_case(src: &Path, dest: &Path) -> io::Result<()> {
    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let between = dest.with_file_name(format!("{} {:08x}{ext}", filesystem::stem_of(dest), fastrand::u32(..)));
    std::fs::rename(src, &between)?;
    std::fs::rename(&between, dest).inspect_err(|_| {
        let _ = std::fs::rename(&between, src);
    })
}

/// Whether two paths name one entry, as two cases of a name do where case is ignored. Two links to one file don't.
#[cfg(not(windows))]
fn same_entry(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    if fold_path(&a.to_string_lossy()) != fold_path(&b.to_string_lossy()) {
        return false;
    }
    match (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

/// A second entry for `src` at `dest`: a hard link when `links` and the filesystem allow, else a full copy. Returns whether it is a link. Never replaces `dest`.
pub fn link_or_copy(src: &Path, dest: &Path, links: bool) -> io::Result<bool> {
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    if std::fs::symlink_metadata(dest).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} already exists", dest.display())));
    }
    if links {
        match std::fs::hard_link(src, dest) {
            Ok(()) => return Ok(true),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists || e.kind() == io::ErrorKind::NotFound => return Err(e),
            Err(e) => logging::warn(&format!("couldn't link {}, copying it instead: {e}", dest.display())),
        }
    }
    copy_verified(src, dest)?;
    Ok(false)
}

/// Makes `at` an entry of `src` in one rename, so it is never missing; the file there goes to the Recycle Bin first when `recycle`. Returns whether it is a link.
pub(super) fn swap_entry(src: &Path, at: &Path, links: bool, recycle: bool) -> Result<bool, String> {
    let tmp = PathBuf::from(format!("{}.relinking", at.display()));
    let _ = std::fs::remove_file(&tmp);
    let linked = link_or_copy(src, &tmp, links).map_err(|e| e.to_string())?;
    let mut recycled = false;
    let swapped = if recycle { filesystem::to_recycle_bin(at).inspect(|_| recycled = true) } else { Ok(()) }.and_then(|_| std::fs::rename(&tmp, at).map_err(|e| e.to_string()));
    // with nothing at `at` any more the new entry stays beside it, where the next look at the store finds it
    if swapped.is_err() && !recycled {
        let _ = std::fs::remove_file(&tmp);
    }
    swapped.map(|_| linked)
}

/// Copies a file with the date it was changed, which `std::fs::copy` leaves out on Linux.
pub fn copy_dated(src: &Path, dest: &Path) -> io::Result<()> {
    std::fs::copy(src, dest)?;
    #[cfg(any(target_os = "android", target_os = "linux"))]
    if let Ok(changed) = std::fs::metadata(src).and_then(|m| m.modified()) {
        // a filesystem that takes no dates still takes the file
        let _ = std::fs::File::open(dest).and_then(|f| f.set_modified(changed));
    }
    Ok(())
}

/// Copies `src` to `tmp` and waits until the drive holds it.
pub(super) fn copy_synced(src: &Path, tmp: &Path) -> io::Result<()> {
    copy_dated(src, tmp)?;
    sync(tmp)
}

/// Waits until the drive holds a file, and the name it has there.
pub(super) fn sync(path: &Path) -> io::Result<()> {
    #[cfg(not(windows))]
    {
        std::fs::File::open(path)?.sync_all()?;
        // the name is in the folder; some network drives can't wait for one
        if let Some(dir) = path.parent() {
            let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
        }
    }
    // a read-only file, as the copy of one is, refuses the handle that may write, through which alone Windows waits
    #[cfg(windows)]
    {
        let own = std::fs::metadata(path)?.permissions();
        let locked = own.readonly();
        if locked {
            let mut open = own.clone();
            open.set_readonly(false);
            std::fs::set_permissions(path, open)?;
        }
        std::fs::OpenOptions::new().write(true).open(path)?.sync_all()?;
        if locked {
            std::fs::set_permissions(path, own)?;
        }
    }
    Ok(())
}

/// Where a copy is made until it is whole.
fn unfinished(dest: &Path) -> PathBuf {
    filesystem::unfinished(dest, &format!("{}.partial-copy", filesystem::name_of(dest)))
}

/// Removes what a copy to `dest` left when its drive went away. False when it is still there.
pub(super) fn remove_unfinished(dest: &Path) -> bool {
    std::fs::remove_file(unfinished(dest)).map_or_else(|e| e.kind() == io::ErrorKind::NotFound, |_| true)
}

/// Copy through a file beside `dest`, check size and content hash, then rename into place. Never replaces `dest`.
/// The drive holds the copy under its name when this returns, as the original may be deleted next.
pub fn copy_verified(src: &Path, dest: &Path) -> io::Result<()> {
    let tmp = unfinished(dest);
    let res = (|| {
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p)?;
        }
        copy_synced(src, &tmp)?;
        let (a, b) = (std::fs::metadata(src)?.len(), std::fs::metadata(&tmp)?.len());
        if a != b || filesystem::content_hash(src)? != filesystem::content_hash(&tmp)? {
            return Err(io::Error::other(format!("the copy of {} doesn't match the original", src.display())));
        }
        rename_no_clobber(&tmp, dest)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return res;
    }
    sync(dest).inspect_err(|_| {
        let _ = std::fs::remove_file(dest);
    })
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (filesystem::file_key(a), filesystem::file_key(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

pub(super) fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// Copy a file without overwriting, naming clashing copies with `numbered(n)` starting at 2.
pub fn copy_no_clobber(src: &Path, dest: &Path, numbered: impl Fn(usize) -> String) -> io::Result<PathBuf> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = filesystem::unfinished(dest, &format!("{:016x}.partial-copy", fastrand::u64(..)));
    let copied = copy_dated(src, &tmp).and_then(|_| {
        let mut target = dest.to_path_buf();
        let mut n = 1;
        loop {
            // another program, or another export, may take a name between looking and renaming
            match rename_no_clobber(&tmp, &target) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    n += 1;
                    target = dest.with_file_name(numbered(n));
                }
                r => return r.map(|_| target),
            }
        }
    });
    copied.inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// The name an entry has on disk, which differs from `p`'s only in case on a case-insensitive filesystem.
pub(super) fn name_on_disk(p: &Path) -> Option<String> {
    let want = fold_path(&filesystem::name_of(p));
    std::fs::read_dir(p.parent()?).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_string()).find(|n| fold_path(n) == want)
}
