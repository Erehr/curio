//! Tells when the watch of a folder has ended. The watching library keeps that to itself, so a drive unplugged and put back between two looks at it was never listened to again.

use std::path::Path;

/// The folder held open, which fails together with the watch: after its drive is unplugged, or the connection to a share drops.
#[cfg(windows)]
pub struct Pulse(std::fs::File);

#[cfg(windows)]
impl Pulse {
    pub fn of(path: &Path) -> Option<Pulse> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES};
        std::fs::OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(path).ok().map(Pulse)
    }

    pub fn stopped(&self) -> bool {
        self.0.metadata().is_err()
    }
}

/// A watch of the folder alone, which the kernel ends with the others when its drive is unmounted. Unlike an open folder it doesn't keep the drive from being unmounted.
#[cfg(target_os = "linux")]
pub struct Pulse(std::os::fd::OwnedFd);

#[cfg(target_os = "linux")]
impl Pulse {
    pub fn of(path: &Path) -> Option<Pulse> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        let fd = (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })?;
        (unsafe { libc::inotify_add_watch(fd.as_raw_fd(), path.as_ptr(), libc::IN_DELETE_SELF) } >= 0).then_some(Pulse(fd))
    }

    pub fn stopped(&self) -> bool {
        use std::os::fd::AsRawFd;
        // only the end of the watch is ever told, and it stays unread so that it is told again
        let mut waiting: libc::c_int = 0;
        unsafe { libc::ioctl(self.0.as_raw_fd(), libc::FIONREAD, &mut waiting) == 0 && waiting > 0 }
    }
}

/// The volume a folder is on, which gets another number each time it is mounted.
#[cfg(not(any(windows, target_os = "linux")))]
pub struct Pulse(std::path::PathBuf, u64);

#[cfg(not(any(windows, target_os = "linux")))]
impl Pulse {
    pub fn of(path: &Path) -> Option<Pulse> {
        volume(path).map(|v| Pulse(path.to_path_buf(), v))
    }

    pub fn stopped(&self) -> bool {
        volume(&self.0).is_some_and(|v| v != self.1)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn volume(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| m.dev())
}
