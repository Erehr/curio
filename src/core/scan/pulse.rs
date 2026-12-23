//! Tells when the watch of a folder has ended. The watching library keeps that to itself, so a drive unplugged and put back between two looks at it was never listened to again.

use std::path::Path;

use crossbeam_channel::Sender;

use crate::core::scan::watcher::{Notify, WatchBatch};

#[cfg(windows)]
pub use windows_pulse::Pulse;

#[cfg(windows)]
mod windows_pulse {
    use std::ffi::c_void;
    use std::fs::File;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::PathBuf;

    use parking_lot::Mutex;
    use windows::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES};

    use super::*;

    /// The folder held open, which fails together with the watch: after its drive is unplugged, or the connection to a share drops.
    /// Windows also tells it of the drive, where there is one, so it can be ejected and is known to be gone at once.
    pub struct Pulse {
        held: Box<Held>,
        notice: Option<HCMNOTIFICATION>,
    }

    struct Held {
        root_id: i64,
        path: PathBuf,
        folder: Mutex<Option<File>>,
        watcher: Notify,
        out: Sender<WatchBatch>,
    }

    impl Held {
        /// Closes the folder, here and in the watch.
        fn let_go(&self) {
            let mut watcher = self.watcher.lock();
            let _ = notify::Watcher::unwatch(&mut *watcher, &self.path);
            // answered in turn, so the watch has closed the folder by then
            let _ = notify::Watcher::configure(&mut *watcher, notify::Config::default());
            self.folder.lock().take();
        }
    }

    impl Pulse {
        pub fn of(root_id: i64, path: &Path, watcher: &Notify, out: &Sender<WatchBatch>) -> Option<Pulse> {
            let folder = std::fs::OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(path).ok()?;
            let target = CM_NOTIFY_FILTER_0 { DeviceHandle: CM_NOTIFY_FILTER_0_1 { hTarget: HANDLE(folder.as_raw_handle()) } };
            let filter = CM_NOTIFY_FILTER { cbSize: size_of::<CM_NOTIFY_FILTER>() as u32, FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEHANDLE, u: target, ..Default::default() };
            let held = Box::new(Held { root_id, path: path.to_path_buf(), folder: Mutex::new(Some(folder)), watcher: watcher.clone(), out: out.clone() });
            let mut notice = HCMNOTIFICATION::default();
            let asked = unsafe { CM_Register_Notification(&filter, Some(&raw const *held as *const c_void), Some(on_drive), &mut notice) };
            // a share has no drive to hear of
            Some(Pulse { held, notice: (asked == CR_SUCCESS).then_some(notice) })
        }

        pub fn stopped(&self) -> bool {
            self.held.folder.lock().as_ref().is_none_or(|f| f.metadata().is_err())
        }
    }

    impl Drop for Pulse {
        fn drop(&mut self) {
            // waits for a notice being handled, so `held` outlives it
            if let Some(n) = self.notice {
                unsafe { CM_Unregister_Notification(n) };
            }
        }
    }

    unsafe extern "system" fn on_drive(_: HCMNOTIFICATION, held: *const c_void, action: CM_NOTIFY_ACTION, _: *const CM_NOTIFY_EVENT_DATA, _: u32) -> u32 {
        let held = unsafe { &*(held as *const Held) };
        match action {
            // about to be ejected, which an open folder prevents; when something else prevents it, the next look at the locations watches the folder again
            CM_NOTIFY_ACTION_DEVICEQUERYREMOVE => held.let_go(),
            CM_NOTIFY_ACTION_DEVICEREMOVECOMPLETE => {
                held.let_go();
                let _ = held.out.send(WatchBatch { root_id: held.root_id, paths: vec![], rescan: true });
            }
            _ => {}
        }
        0
    }
}

/// A watch of the folder alone, which the kernel ends with the others when its drive is unmounted. Unlike an open folder it doesn't keep the drive from being unmounted.
#[cfg(target_os = "linux")]
pub struct Pulse(std::os::fd::OwnedFd);

#[cfg(target_os = "linux")]
impl Pulse {
    pub fn of(_: i64, path: &Path, _: &Notify, _: &Sender<WatchBatch>) -> Option<Pulse> {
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
    pub fn of(_: i64, path: &Path, _: &Notify, _: &Sender<WatchBatch>) -> Option<Pulse> {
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
