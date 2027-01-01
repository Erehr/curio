//! Platform-independent filesystem layer. Every filesystem access of the core goes through
//! here so path rules, identity and "is this storage reachable" logic live in one place.
//! Nothing in this module modifies or deletes user files; the only writes are into the
//! library's own folders (managed store, caches, exports chosen by the user).

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::core::consts::QUICK_HASH_CHUNK;
use crate::core::system::phone;

#[derive(Clone, Debug, PartialEq)]
pub struct FileStat {
    pub size: u64,
    /// milliseconds since epoch
    pub mtime: Option<i64>,
    pub ctime: Option<i64>,
    /// Filesystem identity (volume + file index / device + inode) when available.
    pub file_key: Option<String>,
    pub is_dir: bool,
}

fn to_ms(t: std::io::Result<std::time::SystemTime>) -> Option<i64> {
    t.ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
}

/// What a file has, nothing when there is none. One that is there and can't be read, as while another program has it open, is an error, which is not to be taken for a file that isn't there.
pub fn read_if_there(path: &Path) -> std::io::Result<Vec<u8>> {
    match fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        got => got,
    }
}

/// Writes a file whole or not at all: beside it first, then in its place, so another process starting at the same time never reads half of it.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.{:016x}.tmp", std::process::id(), fastrand::u64(..)));
    let tmp = std::path::PathBuf::from(tmp);
    fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Reads a file of settings, a few times when it can't be read at once: a virus scanner or a backup may have it open for a moment.
pub fn read_settings(path: &Path) -> std::io::Result<String> {
    for _ in 0..5 {
        match fs::read_to_string(path) {
            Err(e) if !matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidData) => std::thread::sleep(Duration::from_millis(20)),
            read => return read,
        }
    }
    fs::read_to_string(path)
}

/// What a JSON file of settings says, the default when there is none. An error of the kind `InvalidData` means that it is damaged, any other that it can't be read now.
pub fn read_json<T: Default + serde::de::DeserializeOwned>(path: &Path) -> std::io::Result<T> {
    match read_settings(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e),
    }
}

/// As `read_json`, for a file that is written anew next. A damaged one is kept as `<name>.damaged` for the person to look at, and one that can't be read now stays as it is.
pub fn read_json_to_change<T: Default + serde::de::DeserializeOwned>(path: &Path) -> std::io::Result<T> {
    read_json(path).or_else(|e| match e.kind() {
        std::io::ErrorKind::InvalidData => fs::rename(path, path.with_extension("json.damaged")).map(|_| T::default()),
        _ => Err(e),
    })
}

/// As `write_whole`, for a file with a secret in it: on Unix only this user may read it. It is on the drive before it takes the old one's place, since a power cut would otherwise sign every device out.
pub fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("{}.{:016x}.tmp", std::process::id(), fastrand::u64(..)));
    let mut open = fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    // closed before it is renamed
    let wrote = open.open(&tmp).and_then(|mut f| std::io::Write::write_all(&mut f, data).and_then(|_| f.sync_all()));
    wrote.and_then(|_| fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// The lock file `path` for a change that other processes make too, waiting for theirs; `None` where the file system has no locks, `Err` when it took longer than `wait`.
pub fn lock_for_change(path: &Path, wait: std::time::Duration) -> Result<Option<fs::File>, ()> {
    if let Some(d) = path.parent() {
        let _ = fs::create_dir_all(d);
    }
    let Ok(file) = fs::OpenOptions::new().create(true).truncate(false).write(true).open(path) else { return Ok(None) };
    let started = std::time::Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(fs::TryLockError::Error(_)) => return Ok(None),
            Err(fs::TryLockError::WouldBlock) if started.elapsed() > wait => return Err(()),
            Err(fs::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
}

/// What a directory listing says of a file, without opening it (Windows lists sizes and times with the names); `file_key`, which opens the file, is left for `file_key`.
pub fn listed(md: &fs::Metadata) -> FileStat {
    FileStat { size: md.len(), mtime: to_ms(md.modified()), ctime: to_ms(md.created()), file_key: None, is_dir: md.is_dir() }
}

pub fn stat(path: &Path) -> std::io::Result<FileStat> {
    let md = fs::metadata(path)?;
    Ok(FileStat {
        size: md.len(),
        mtime: to_ms(md.modified()),
        ctime: to_ms(md.created()),
        file_key: file_key(path),
        is_dir: md.is_dir(),
    })
}

/// When anything of an open file last changed, its content, date or name, in the system's own unit; 0 where that isn't known. A program can set the modification date back, not this.
#[cfg(windows)]
pub fn change_time(file: &impl std::os::windows::io::AsRawHandle) -> i64 {
    use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::{FileBasicInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO}};
    let mut info = FILE_BASIC_INFO::default();
    let read = unsafe { GetFileInformationByHandleEx(HANDLE(file.as_raw_handle()), FileBasicInfo, (&raw mut info).cast(), size_of::<FILE_BASIC_INFO>() as u32) };
    if read.is_ok() { info.ChangeTime } else { 0 }
}

#[cfg(unix)]
pub fn change_time(file: &impl std::os::fd::AsRawFd) -> i64 {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(file.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return 0;
    }
    let stat = unsafe { stat.assume_init() };
    (stat.st_ctime as i64).wrapping_mul(1_000_000_000).wrapping_add(stat.st_ctime_nsec as i64)
}

/// The same of a file by its path, 0 also for one that can't be opened.
pub fn changed_at(path: &Path) -> i64 {
    fs::File::open(path).map_or(0, |f| change_time(&f))
}

/// Whether the system's own drives take `Photo.jpg` and `photo.jpg` for the same file.
pub const IGNORES_CASE: bool = cfg!(any(windows, target_os = "macos"));

/// Whether the disk writes a path below `root` in another case than given: the name a file or folder had before a rename that changed only that, which still opens it.
/// `real_root` is `root` as `canonical` gives it.
pub fn renamed_in_case(path: &Path, root: &Path, real_root: &Path) -> bool {
    if !IGNORES_CASE {
        return false;
    }
    let real = canonical(path);
    match (path.strip_prefix(root), real.strip_prefix(real_root)) {
        (Ok(given), Ok(real)) => given != real && given.to_string_lossy().to_lowercase() == real.to_string_lossy().to_lowercase(),
        _ => false,
    }
}

/// Of names that differ only in case, those the disk doesn't have: where case is ignored each of them leads to the one file, and not every system says under which name.
pub fn old_cases(paths: &[PathBuf]) -> std::collections::HashSet<&Path> {
    let mut spelled: std::collections::HashMap<String, Vec<&Path>> = Default::default();
    for p in paths {
        let of = spelled.entry(p.to_string_lossy().to_lowercase()).or_default();
        if !of.contains(&p.as_path()) {
            of.push(p);
        }
    }
    let listed = |p: &Path| p.parent().and_then(|d| fs::read_dir(d).ok()).is_none_or(|d| d.flatten().any(|e| Some(e.file_name().as_os_str()) == p.file_name()));
    spelled.into_values().filter(|of| of.len() > 1).flatten().filter(|p| !listed(p)).collect()
}

/// Stable identity of a file on its filesystem (survives rename/move within a volume).
pub fn file_key(path: &Path) -> Option<String> {
    match file_id::get_file_id(path) {
        Ok(id) => Some(format!("{id:?}")),
        Err(_) => None,
    }
}

/// `file_key` of a directory together with when it was made, where that is known: most file systems give the number of a deleted one to the next one made.
pub fn dir_key(path: &Path) -> Option<String> {
    let st = stat(path).ok()?;
    let key = st.file_key?;
    Some(st.ctime.map_or_else(|| key.clone(), |made| format!("{key} {made}")))
}

/// Canonical absolute path as a String with native separators (no `\\?\` prefix on Windows).
pub fn canonical(path: &Path) -> PathBuf {
    let p = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    strip_verbatim(p)
}

/// `canonical` for a path that may not exist yet: its nearest existing folder is resolved and the rest added back.
pub fn canonical_existing_part(path: &Path) -> PathBuf {
    let mut rest = vec![];
    let mut at = path;
    loop {
        if let Ok(c) = fs::canonicalize(at) {
            return strip_verbatim(rest.iter().rev().fold(c, |p: PathBuf, n| p.join(n)));
        }
        match (at.parent(), at.file_name()) {
            (Some(up), Some(n)) => {
                rest.push(n.to_os_string());
                at = up;
            }
            _ => return path.to_path_buf(),
        }
    }
}

pub fn strip_verbatim(p: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = p.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest.to_string());
        }
    }
    p
}

/// Relative path stored in the database: always '/'-separated so libraries move between OSes.
pub fn rel_to_db(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The database may come from someone else: a part that isn't a plain name (`..`, a drive, a path) becomes `_`, so the result never leaves `root`.
pub fn db_to_abs(root: &str, rel: &str) -> PathBuf {
    let mut p = PathBuf::from(root);
    for part in rel.split('/').filter(|s| !s.is_empty()) {
        let mut parts = Path::new(part).components();
        match (parts.next(), parts.next()) {
            (Some(std::path::Component::Normal(_)), None) => p.push(part),
            _ => p.push("_"),
        }
    }
    p
}

/// Is the storage that holds `root` reachable right now? A missing root directory on a
/// removable or network drive means "offline", not "files deleted", and so does a phone's folder the app may not look into.
pub fn root_online(root: &Path) -> bool {
    phone::access(root) != Some(phone::Access::Nothing) && fs::read_dir(root).is_ok()
}

/// Whether a root's folder has nothing to say of the files known in it: it can't be listed, or is empty. The folder a drive is mounted at stays without it, where a desktop's trash may just have made its own folder. A phone tells what the app may see, so there an empty folder is one.
pub fn says_nothing(root: &Path) -> bool {
    if !root_online(root) {
        return true;
    }
    let shows = |mut listed: fs::ReadDir| listed.any(|e| e.is_ok_and(|e| !is_ignored_name(&e.file_name().to_string_lossy())));
    phone::access(root).is_none() && !fs::read_dir(root).is_ok_and(shows)
}

/// Whether an error says that the drive itself doesn't answer, as after its unplugging, rather than something about the file.
pub fn drive_failed(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    let codes = [libc::EIO, libc::ENXIO, libc::ENODEV, libc::ESTALE, libc::EROFS];
    // winerror.h ERROR_NOT_READY, ERROR_DEV_NOT_EXIST, ERROR_NO_SUCH_DEVICE, ERROR_IO_DEVICE, ERROR_DEVICE_NOT_CONNECTED
    #[cfg(windows)]
    let codes = [21, 55, 433, 1117, 1167];
    e.raw_os_error().is_some_and(|c| codes.contains(&c))
}

/// Whether the drive with this file is gone although it still looks mounted, as between its unplugging and the system taking the mount down. For looking after something failed there, as it waits for the drive.
pub fn drive_dead(file: &Path) -> bool {
    // Windows takes the drive's letter away at once
    cfg!(unix) && fs::File::open(file).and_then(|f| f.sync_all()).is_err_and(|e| drive_failed(&e))
}

/// Follows a walk, to tell which folder a listing broke off in: the walk's error then says how deep that was, not where.
#[derive(Default)]
pub struct WalkTrail(Vec<PathBuf>);

impl WalkTrail {
    /// Called with every folder the walk gives, the first included.
    pub fn enter(&mut self, dir: &walkdir::DirEntry) {
        self.0.truncate(dir.depth());
        self.0.push(dir.path().to_path_buf());
    }

    /// The folder `err` left unread, whole or in part, relative to where the walk began; empty when that is all of it.
    pub fn unread(&self, err: &walkdir::Error) -> String {
        let dir = err.path().or_else(|| self.0.get(err.depth().saturating_sub(1)).map(PathBuf::as_path));
        dir.zip(self.0.first()).and_then(|(d, start)| d.strip_prefix(start).ok()).map(rel_to_db).unwrap_or_default()
    }
}

/// Whether `rel` is one of `dirs` or below one; an empty one holds everything.
pub fn is_under(rel: &str, dirs: &[String]) -> bool {
    dirs.iter().any(|d| d.is_empty() || rel.strip_prefix(d.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
}

/// Volume-ish prefix of a path (drive letter, UNC share or mount point guess).
pub fn volume_of(path: &Path) -> String {
    let s = path.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        if s.starts_with(r"\\") {
            let parts: Vec<&str> = s.trim_start_matches('\\').splitn(3, '\\').collect();
            if parts.len() >= 2 {
                return format!(r"\\{}\{}", parts[0], parts[1]);
            }
        }
        if s.len() >= 2 && s.as_bytes()[1] == b':' {
            return s[..2].to_uppercase();
        }
    }
    #[cfg(not(windows))]
    {
        for prefix in ["/media/", "/mnt/", "/run/media/", "/Volumes/"] {
            if let Some(rest) = s.strip_prefix(prefix) {
                let mut it = rest.split('/');
                let first = it.next().unwrap_or("");
                if prefix == "/run/media/" {
                    let second = it.next().unwrap_or("");
                    return format!("{prefix}{first}/{second}");
                }
                return format!("{prefix}{first}");
            }
        }
        return "/".into();
    }
    #[allow(unreachable_code)]
    s
}

/// What kind of storage holds `path`: `network`, `removable` or `read_only_media`, or nothing for a local disk.
/// Only a hint for the user; it never decides what Curio may write.
#[cfg(windows)]
pub fn volume_hint(path: &Path) -> Option<&'static str> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW};
    // winbase.h DRIVE_* and FILE_READ_ONLY_VOLUME
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_REMOTE: u32 = 4;
    const DRIVE_CDROM: u32 = 5;
    const FILE_READ_ONLY_VOLUME: u32 = 0x80000;
    let vol = volume_of(path);
    if vol.starts_with(r"\\") {
        return Some("network");
    }
    if vol.len() != 2 {
        return None;
    }
    let wide: Vec<u16> = std::ffi::OsStr::new(&format!("{vol}\\")).encode_wide().chain(Some(0)).collect();
    let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
    match kind {
        DRIVE_REMOTE => return Some("network"),
        DRIVE_CDROM => return Some("read_only_media"),
        _ => {}
    }
    let mut flags = 0u32;
    if unsafe { GetVolumeInformationW(PCWSTR(wide.as_ptr()), None, None, None, Some(&mut flags), None) }.is_ok() && flags & FILE_READ_ONLY_VOLUME != 0 {
        return Some("read_only_media");
    }
    (kind == DRIVE_REMOVABLE).then_some("removable")
}

/// Whether the drive holding `path` reads anywhere at once, as an SSD does and a hard disk doesn't; nothing where the system doesn't say.
#[cfg(windows)]
pub fn solid_state(path: &Path) -> Option<bool> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{Owned, PCWSTR};
    use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows::Win32::System::Ioctl::{PropertyStandardQuery, StorageDeviceSeekPenaltyProperty, DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_PROPERTY_QUERY};
    use windows::Win32::System::IO::DeviceIoControl;
    let volume = volume_of(path);
    if volume.len() != 2 {
        return None;
    }
    let device: Vec<u16> = std::ffi::OsStr::new(&format!(r"\\.\{volume}")).encode_wide().chain(Some(0)).collect();
    let query = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, ..Default::default() };
    let mut says = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    unsafe {
        // asking needs no right to read the drive, which only an administrator has
        let drive = Owned::new(CreateFileW(PCWSTR(device.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?);
        DeviceIoControl(*drive, IOCTL_STORAGE_QUERY_PROPERTY, Some(&query as *const _ as _), size_of_val(&query) as u32, Some(&mut says as *mut _ as _), size_of_val(&says) as u32, None, None).ok()?;
    }
    Some(!says.IncursSeekPenalty)
}

#[cfg(target_os = "linux")]
pub fn solid_state(path: &Path) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    let dev = fs::metadata(path).ok()?.dev();
    let device = fs::canonicalize(format!("/sys/dev/block/{}:{}", libc::major(dev), libc::minor(dev))).ok()?;
    // a partition leaves this to the drive it is on, the folder above
    let turns = [device.as_path(), device.parent()?].into_iter().find_map(|d| fs::read_to_string(d.join("queue/rotational")).ok())?;
    Some(turns.trim() == "0")
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn solid_state(_: &Path) -> Option<bool> {
    None
}

/// Bytes free for this user on the drive holding `path`.
#[cfg(windows)]
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

#[cfg(unix)]
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    Some(s.f_bavail as u64 * s.f_frsize as u64)
}

#[cfg(not(any(windows, unix)))]
pub fn free_space(_path: &Path) -> Option<u64> {
    None
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn volume_hint(path: &Path) -> Option<&'static str> {
    const NETWORK: [&str; 9] = ["nfs", "nfs4", "cifs", "smb3", "smbfs", "fuse.sshfs", "fuse.rclone", "9p", "afs"];
    let mounts = fs::read_to_string("/proc/self/mounts").ok()?;
    // the longest mount point that contains the path is the one holding it
    let (point, fstype, opts) = mounts
        .lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            let (_, point, fstype, opts) = (f.next()?, f.next()?, f.next()?, f.next()?);
            Some((point.replace(r"\040", " ").replace(r"\011", "\t"), fstype.to_string(), opts.to_string()))
        })
        .filter(|(point, _, _)| path.starts_with(point))
        .max_by_key(|(point, _, _)| point.len())?;
    if NETWORK.contains(&fstype.as_str()) {
        Some("network")
    } else if opts.split(',').any(|o| o == "ro") {
        Some("read_only_media")
    } else if point.starts_with("/media/") || point.starts_with("/run/media/") {
        Some("removable")
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
pub fn volume_hint(path: &Path) -> Option<&'static str> {
    use std::os::unix::ffi::OsStrExt;
    const NETWORK: [&str; 4] = ["smbfs", "nfs", "afpfs", "webdav"];
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let text = |b: &[libc::c_char]| String::from_utf8_lossy(&b.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect::<Vec<u8>>()).into_owned();
    let flags = st.f_flags as u32;
    if flags & libc::MNT_LOCAL as u32 == 0 || NETWORK.contains(&text(&st.f_fstypename).as_str()) {
        Some("network")
    } else if flags & libc::MNT_RDONLY as u32 != 0 {
        Some("read_only_media")
    } else if text(&st.f_mntonname).starts_with("/Volumes/") {
        // the startup disk is mounted at / and /System/Volumes/Data, everything else under /Volumes
        Some("removable")
    } else {
        None
    }
}

/// Families of the fonts installed on this computer, sorted, without duplicates.
#[cfg(windows)]
pub fn font_families() -> Vec<String> {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::Graphics::Gdi::{EnumFontFamiliesExW, GetDC, ReleaseDC, DEFAULT_CHARSET, LOGFONTW, TEXTMETRICW};
    unsafe extern "system" fn each(lf: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, out: LPARAM) -> i32 {
        let names = unsafe { &mut *(out.0 as *mut Vec<String>) };
        let face = unsafe { &(*lf).lfFaceName };
        let len = face.iter().position(|c| *c == 0).unwrap_or(face.len());
        names.push(String::from_utf16_lossy(&face[..len]));
        1
    }
    let mut names: Vec<String> = Vec::new();
    unsafe {
        let dc = GetDC(None);
        let lf = LOGFONTW { lfCharSet: DEFAULT_CHARSET, ..Default::default() };
        EnumFontFamiliesExW(dc, &lf, Some(each), LPARAM(&mut names as *mut Vec<String> as isize), 0);
        ReleaseDC(None, dc);
    }
    // names starting with @ are the vertical variants of East Asian fonts
    tidy_families(names.into_iter().filter(|n| !n.starts_with('@')).collect())
}

#[cfg(target_os = "macos")]
pub fn font_families() -> Vec<String> {
    use objc2_foundation::{NSArray, NSString};
    let names = unsafe { objc2_core_text::CTFontManagerCopyAvailableFontFamilyNames() };
    // a CFArray of CFStrings is the same object as an NSArray of NSStrings
    let names: &NSArray<NSString> = unsafe { &*(objc2_core_foundation::CFRetained::as_ptr(&names).as_ptr() as *const NSArray<NSString>) };
    tidy_families(names.iter().map(|n| n.to_string()).collect())
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn font_families() -> Vec<String> {
    let out = std::process::Command::new("fc-list").args([":", "family"]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    // a font with names in several languages lists them all, comma separated: the first is enough
    tidy_families(text.lines().filter_map(|l| l.split(',').next()).map(|s| s.trim().to_string()).collect())
}

fn tidy_families(mut names: Vec<String>) -> Vec<String> {
    names.retain(|n| !n.is_empty());
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

pub fn ext_of(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn stem_of(path: &Path) -> String {
    path.file_stem().map(|e| e.to_string_lossy().to_string()).unwrap_or_default()
}

pub fn name_of(path: &Path) -> String {
    path.file_name().map(|e| e.to_string_lossy().to_string()).unwrap_or_default()
}

/// `name` with everything but ASCII letters, digits, `.`, `-` and `_` made an underscore, for files named after ids.
pub fn plain_name(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect()
}

/// What the names of Curio's own unfinished files and probes start with, and nobody else's.
const OWN_TEMP: &str = ".curio-";

/// Where a file is written until it is whole and takes its place at `dest`: beside it, `name` telling it from others there.
pub fn unfinished(dest: &Path, name: &str) -> PathBuf {
    dest.with_file_name(format!("{OWN_TEMP}{name}"))
}

/// Whether a file is certainly one Curio left unfinished, by its name.
pub fn is_own_temp(name: &str) -> bool {
    name.starts_with(OWN_TEMP)
}

/// Endings of unfinished files, which other programs' and a person's own can have too.
pub const TEMP_ENDINGS: &[&str] = &[".partial", ".partial-copy", ".replacing", ".relinking", ".turning"];

/// An unfinished file or probe, never an item.
pub fn is_temp_name(name: &str) -> bool {
    TEMP_ENDINGS.iter().any(|t| name.ends_with(t)) || is_own_temp(name)
}

/// Hidden or system entries we never index.
pub fn is_ignored_name(name: &str) -> bool {
    name.starts_with('.')
        || name.eq_ignore_ascii_case("thumbs.db")
        || name.eq_ignore_ascii_case("desktop.ini")
        || name == "$RECYCLE.BIN"
        || name == "System Volume Information"
        || name.ends_with(".curio")
        || name.ends_with(".tmp")
        || name.ends_with(".part")
        || name.ends_with(".crdownload")
        || name.starts_with("~$")
        || is_temp_name(name)
}

/// Quick identity hash: size + first and last 64 KiB, the whole file up to 128 KiB. Cheap enough for every new file and strong enough to recognise a moved file; not used to claim exact duplicates.
pub fn quick_hash(path: &Path, size: u64) -> std::io::Result<String> {
    let mut f = fs::File::open(path)?;
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    h.update(&size.to_le_bytes());
    let mut buf = vec![0u8; QUICK_HASH_CHUNK];
    let n = read_full(&mut f, &mut buf)?;
    h.update(&buf[..n]);
    if size > (QUICK_HASH_CHUNK * 2) as u64 {
        f.seek(SeekFrom::End(-(QUICK_HASH_CHUNK as i64)))?;
    }
    if size > QUICK_HASH_CHUNK as u64 {
        let n = read_full(&mut f, &mut buf)?;
        h.update(&buf[..n]);
    }
    Ok(format!("{:016x}", h.digest()))
}

fn read_full(f: &mut fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        let n = f.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

/// Full content hash (BLAKE3) for exact-duplicate detection and identity recovery.
pub fn content_hash(path: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(path)?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().to_hex().to_string())
}

/// Quietly to the Recycle Bin: no prompts or error dialogs, and undoable from Explorer.
/// (FOF_SILENT | FOF_NOCONFIRMATION | FOF_ALLOWUNDO | FOF_NOERRORUI | FOFX_RECYCLEONDELETE)
#[cfg(windows)]
const RECYCLE_FLAGS: u32 = 0x0004 | 0x0010 | 0x0040 | 0x0400 | 0x0008_0000;

pub const NO_RECYCLE_BIN: &str = "No Recycle Bin for this location, so the file was kept";

/// Cancels a delete Windows would carry out permanently instead of recycling.
#[cfg(windows)]
#[windows_core::implement(windows::Win32::UI::Shell::IFileOperationProgressSink)]
struct RecycleOnly(std::sync::Arc<std::sync::atomic::AtomicBool>);

#[cfg(windows)]
#[allow(non_snake_case)]
impl windows::Win32::UI::Shell::IFileOperationProgressSink_Impl for RecycleOnly_Impl {
    fn StartOperations(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: windows_core::HRESULT) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: &windows_core::PCWSTR) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: &windows_core::PCWSTR, _: windows_core::HRESULT, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: &windows_core::PCWSTR) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: &windows_core::PCWSTR, _: windows_core::HRESULT, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: &windows_core::PCWSTR) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: &windows_core::PCWSTR, _: windows_core::HRESULT, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, flags: u32, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>) -> windows_core::Result<()> {
        if flags & windows::Win32::UI::Shell::TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0 {
            return Ok(());
        }
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
        Err(windows::Win32::UI::Shell::COPYENGINE_E_USER_CANCELLED.into())
    }
    fn PostDeleteItem(&self, _: u32, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: windows_core::HRESULT, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: &windows_core::PCWSTR) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostNewItem(&self, _: u32, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>, _: &windows_core::PCWSTR, _: &windows_core::PCWSTR, _: u32, _: windows_core::HRESULT, _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>) -> windows_core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows_core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
}

/// Send a file to the Recycle Bin. Each step fails with its own message; a person or program
/// cancelling counts as a failure, so the caller knows the file is still there. A location
/// without a Recycle Bin fails with [`NO_RECYCLE_BIN`] instead of deleting the file for good.
#[cfg(windows)]
pub fn to_recycle_bin(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem, SHCreateItemFromParsingName, FILEOPERATION_FLAGS};

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // on its own thread: this needs a single-threaded apartment whatever the caller's is
    std::thread::Builder::new()
        .name("recycle".into())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let run = || -> Result<(), String> {
                let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(|_| "Failed to create FileOperation instance".to_string())?;
                op.SetOperationFlags(FILEOPERATION_FLAGS(RECYCLE_FLAGS)).map_err(|_| "Failed to set operation flags".to_string())?;
                let refused = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let sink: IFileOperationProgressSink = RecycleOnly(refused.clone()).into();
                op.Advise(&sink).map_err(|_| "Failed to watch the delete operation".to_string())?;
                let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).map_err(|_| "Failed to parse path".to_string())?;
                op.DeleteItem(&item, None).map_err(|_| "Failed to enqueue DeleteItem command".to_string())?;
                let done = op.PerformOperations();
                if refused.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(NO_RECYCLE_BIN.into());
                }
                done.map_err(|_| "Failed to perform delete operation".to_string())?;
                if op.GetAnyOperationsAborted().map_err(|_| "Failed to check operation status".to_string())?.as_bool() {
                    return Err("Operation was aborted".into());
                }
                Ok(())
            };
            let r = run();
            CoUninitialize();
            r
        })
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "the file operation crashed".to_string())?
}

/// The Trash, from which Finder can put the file back; a volume without one fails rather than deleting the file for good.
#[cfg(target_os = "macos")]
pub fn to_recycle_bin(path: &Path) -> Result<(), String> {
    use objc2_foundation::{NSFeatureUnsupportedError, NSFileManager, NSString, NSURL};
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None).map_err(|e| if e.code() == NSFeatureUnsupportedError { NO_RECYCLE_BIN.into() } else { e.localizedDescription().to_string() })
}

/// The phone's own bin.
#[cfg(target_os = "android")]
pub fn to_recycle_bin(path: &Path) -> Result<(), String> {
    phone::bin(path).map_err(|e| format!("{} can't be deleted: {e}", path.display()))
}

/// The desktop's trash, through the standard tool, or the drive's own where that tool is missing, as on a server.
#[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
pub fn to_recycle_bin(path: &Path) -> Result<(), String> {
    match std::process::Command::new("gio").arg("trash").arg(path).status() {
        Ok(status) if status.success() => Ok(()),
        Ok(_) if !has_trash(path) => Err(NO_RECYCLE_BIN.into()),
        Ok(_) => Err("could not move the file to the trash".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => to_drive_trash(path).map_err(|e| format!("could not move the file to the trash: {e}")),
        Err(e) => Err(format!("could not reach the trash: {e}")),
    }
}

/// Whether the file's drive has a trash. The tool's messages come in the person's language, this answer doesn't.
#[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
fn has_trash(path: &Path) -> bool {
    let said = std::process::Command::new("gio").args(["info", "-a", "access::can-trash"]).arg(path).output();
    said.map_or(true, |o| !String::from_utf8_lossy(&o.stdout).contains("access::can-trash: FALSE"))
}

/// Moves a file into `.Trash-<user>` on its own drive, laid out as freedesktop.org's trash specification has it, so a desktop that sees the drive shows it.
/// The highest folder that takes the file has it: folders mounted into a container can look like one drive and still not move files between them.
#[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
fn to_drive_trash(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let path = std::path::absolute(path)?;
    let drive = fs::symlink_metadata(&path)?.dev();
    let trash = format!(".Trash-{}", unsafe { libc::geteuid() });
    let tops: Vec<&Path> = path.ancestors().skip(1).take_while(|a| fs::metadata(a).is_ok_and(|m| m.dev() == drive)).collect();
    let mut failed = std::io::Error::from(std::io::ErrorKind::NotFound);
    for top in tops.into_iter().rev() {
        match into_trash(&path, top, &top.join(&trash)) {
            Ok(()) => return Ok(()),
            Err(e) => failed = e,
        }
    }
    Err(failed)
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
fn into_trash(path: &Path, top: &Path, trash: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let (files, info) = (trash.join("files"), trash.join("info"));
    let moved = (|| {
        for d in [trash, &files, &info] {
            fs::DirBuilder::new().mode(0o700).create(d).or_else(|e| if d.is_dir() { Ok(()) } else { Err(e) })?;
        }
        let from: Vec<String> = path.strip_prefix(top).unwrap_or(path).components().map(|c| super::net::url_segment(&c.as_os_str().to_string_lossy())).collect();
        let said = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", from.join("/"), chrono::Local::now().format("%Y-%m-%dT%H:%M:%S"));
        let name = name_of(path);
        for n in 1.. {
            let free = if n == 1 { name.clone() } else { format!("{n}.{name}") };
            let note = info.join(format!("{free}.trashinfo"));
            // the note takes the name, so two at once never get the same
            let mut f = match fs::OpenOptions::new().write(true).create_new(true).open(&note) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let done = std::io::Write::write_all(&mut f, said.as_bytes()).and_then(|_| fs::rename(path, files.join(&free)));
            if done.is_err() {
                let _ = fs::remove_file(&note);
            }
            return done;
        }
        Ok(())
    })();
    if moved.is_err() {
        // only what is empty goes
        for d in [&files, &info, &trash.to_path_buf()] {
            let _ = fs::remove_dir(d);
        }
    }
    moved
}

/// Send a batch of files to the Recycle Bin in one shell operation when possible, falling back per file on partial failures so valid files still recycle and each failure keeps its exact error. `false` says a file wasn't there when its turn came: gone in the part of the batch that worked, or with its drive.
#[cfg(windows)]
pub fn to_recycle_bin_many(paths: &[PathBuf]) -> Vec<Result<bool, String>> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem, SHCreateItemFromParsingName, FILEOPERATION_FLAGS};

    if paths.len() <= 1 {
        return paths.iter().map(|p| to_recycle_bin(p).map(|_| true)).collect();
    }
    let wides: Vec<Vec<u16>> = paths.iter().map(|p| p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()).collect();
    let batch = std::thread::Builder::new()
        .name("recycle".into())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let run = || -> Result<(), String> {
                let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(|_| "Failed to create FileOperation instance".to_string())?;
                op.SetOperationFlags(FILEOPERATION_FLAGS(RECYCLE_FLAGS)).map_err(|_| "Failed to set operation flags".to_string())?;
                let refused = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let sink: IFileOperationProgressSink = RecycleOnly(refused.clone()).into();
                op.Advise(&sink).map_err(|_| "Failed to watch the delete operation".to_string())?;
                for wide in &wides {
                    let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).map_err(|_| "Failed to parse path".to_string())?;
                    op.DeleteItem(&item, None).map_err(|_| "Failed to enqueue DeleteItem command".to_string())?;
                }
                let done = op.PerformOperations();
                if refused.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(NO_RECYCLE_BIN.into());
                }
                done.map_err(|_| "Failed to perform delete operation".to_string())?;
                if op.GetAnyOperationsAborted().map_err(|_| "Failed to check operation status".to_string())?.as_bool() {
                    return Err("Operation was aborted".into());
                }
                Ok(())
            };
            let r = run();
            CoUninitialize();
            r
        })
        .ok()
        .and_then(|h| h.join().ok())
        .unwrap_or_else(|| Err("the file operation crashed".into()));
    if batch.is_ok() {
        return vec![Ok(true); paths.len()];
    }
    paths.iter().map(|p| if !p.exists() { Ok(false) } else { to_recycle_bin(p).map(|_| true) }).collect()
}

#[cfg(not(windows))]
pub fn to_recycle_bin_many(paths: &[PathBuf]) -> Vec<Result<bool, String>> {
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
    if paths.len() > 1 {
        if std::process::Command::new("gio").arg("trash").args(paths).status().is_ok_and(|s| s.success()) {
            return vec![Ok(true); paths.len()];
        }
    }
    paths.iter().map(|p| if !p.exists() { Ok(false) } else { to_recycle_bin(p).map(|_| true) }).collect()
}

/// Reveal a file in the platform's file manager.
/// Show a file selected in its folder (SHOpenFolderAndSelectItems
/// with one selected item, on a worker thread). A missing file is an error, not a silent no-op.
#[cfg(feature = "desktop")]
pub fn reveal(path: &Path) -> Result<(), String> {
    opener::reveal(path).map_err(|_| format!("Can't open {}", path.display()))
}

/// Open with the default app (folders and files take separate paths,
/// failure reports "Failed to open path").
#[cfg(feature = "desktop")]
pub fn open_default(path: &Path) -> Result<(), String> {
    opener::open(path).map_err(|_| "Failed to open path".to_string())
}

/// Opens a web or mail address with the program for it.
#[cfg(feature = "desktop")]
pub fn open_address(url: &str) -> Result<(), String> {
    opener::open(url).map_err(|e| format!("Failed to open: {e}"))
}

#[cfg(not(feature = "desktop"))]
const NO_DESKTOP: &str = "This computer runs Curio without a desktop, so nothing can be opened on it";

#[cfg(not(feature = "desktop"))]
pub fn reveal(_: &Path) -> Result<(), String> {
    Err(NO_DESKTOP.into())
}

#[cfg(not(feature = "desktop"))]
pub fn open_default(_: &Path) -> Result<(), String> {
    Err(NO_DESKTOP.into())
}

#[cfg(not(feature = "desktop"))]
pub fn open_address(_: &str) -> Result<(), String> {
    Err(NO_DESKTOP.into())
}

/// Find an executable on PATH (used for optional tools such as ffmpeg).
pub fn which(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let p = dir.join(&exe);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}
