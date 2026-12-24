//! Native filesystem notifications (ReadDirectoryChangesW / inotify / FSEvents via `notify`),
//! batched and debounced. Notifications are treated as hints: overflow, errors or very large
//! batches fall back to a full reconcile of the affected root.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use notify::{EventKind, RecursiveMode, Watcher};
use parking_lot::Mutex;

use crate::core::consts::{WATCH_BATCH_MS, WATCH_OVERFLOW};
use crate::core::scan::pulse::Pulse;

#[derive(Debug, Clone)]
pub struct WatchBatch {
    pub root_id: i64,
    pub paths: Vec<PathBuf>,
    /// true when notifications were lost or too many arrived: reconcile the whole root
    pub rescan: bool,
}

type RootMap = Arc<Mutex<HashMap<i64, PathBuf>>>;
pub type Notify = Arc<Mutex<notify::RecommendedWatcher>>;

pub struct FsWatcher {
    watcher: Option<Notify>,
    roots: RootMap,
    pulses: HashMap<i64, Pulse>,
    out: Sender<WatchBatch>,
}

impl FsWatcher {
    /// Start the watcher; batches are delivered on `out`.
    pub fn start(out: Sender<WatchBatch>) -> FsWatcher {
        let (tx, rx) = crossbeam_channel::unbounded::<notify::Result<notify::Event>>();
        let watcher = notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        })
        .map_err(|e| crate::core::system::logging::warn(&format!("filesystem notifications unavailable: {e}")))
        .ok()
        .map(|w| Arc::new(Mutex::new(w)));
        let roots: RootMap = Default::default();
        let shared = roots.clone();
        let batches = out.clone();
        std::thread::Builder::new().name("fs-watch-debounce".into()).spawn(move || debounce_loop(rx, batches, shared)).ok();
        FsWatcher { watcher, roots, pulses: HashMap::new(), out }
    }

    pub fn watch(&mut self, root_id: i64, path: PathBuf) {
        if self.roots.lock().get(&root_id) == Some(&path) && !self.has_stopped(root_id) {
            return;
        }
        self.unwatch(root_id);
        if let Some(w) = &self.watcher {
            let watched = watch_below(&mut w.lock(), &path);
            match watched {
                Ok(()) => {
                    if let Some(p) = Pulse::of(root_id, &path, w, &self.out) {
                        self.pulses.insert(root_id, p);
                    }
                    self.roots.lock().insert(root_id, path);
                }
                Err(e) => crate::core::system::logging::warn(&format!("cannot watch {}: {e}", path.display())),
            }
        }
    }

    pub fn unwatch(&mut self, root_id: i64) {
        let removed = self.roots.lock().remove(&root_id);
        if let (Some(p), Some(w)) = (removed, &self.watcher) {
            let _ = w.lock().unwatch(&p);
        }
        // not under the lock above, which a notice it waits for may be waiting for
        self.pulses.remove(&root_id);
    }

    /// Whether a folder's watch ended by itself, as it does when its drive is unplugged. `watch` begins it again.
    pub fn has_stopped(&self, root_id: i64) -> bool {
        self.pulses.get(&root_id).is_some_and(Pulse::stopped)
    }

    pub fn is_watching(&self, root_id: i64) -> bool {
        self.roots.lock().contains_key(&root_id)
    }
}

/// Watches a folder and everything below it.
#[cfg(not(any(target_os = "android", target_os = "linux")))]
fn watch_below(w: &mut notify::RecommendedWatcher, dir: &Path) -> notify::Result<()> {
    w.watch(dir, RecursiveMode::Recursive)
}

/// Watches a folder and everything below it that may be read.
/// Linux watches folder by folder, and one that is refused, as `lost+found` is on every ext4 drive, ends it for all that would follow.
#[cfg(any(target_os = "android", target_os = "linux"))]
fn watch_below(w: &mut notify::RecommendedWatcher, dir: &Path) -> notify::Result<()> {
    use std::io::ErrorKind::{NotFound, PermissionDenied};
    let refused = |e: &notify::Error| matches!(&e.kind, notify::ErrorKind::Io(io) if matches!(io.kind(), NotFound | PermissionDenied));
    match w.watch(dir, RecursiveMode::Recursive) {
        Err(e) if refused(&e) && !e.paths.iter().any(|p| p == dir) => {}
        done => return done,
    }
    for child in std::fs::read_dir(dir).map_err(notify::Error::io)?.flatten().filter(|c| c.file_type().is_ok_and(|t| t.is_dir())) {
        match watch_below(w, &child.path()) {
            Err(e) if refused(&e) => {}
            done => done?,
        }
    }
    Ok(())
}

fn root_for(roots: &HashMap<i64, PathBuf>, p: &Path) -> Option<i64> {
    roots.iter().filter(|(_, r)| p.starts_with(r)).max_by_key(|(_, r)| r.as_os_str().len()).map(|(id, _)| *id)
}

fn debounce_loop(rx: Receiver<notify::Result<notify::Event>>, out: Sender<WatchBatch>, roots: RootMap) {
    let window = Duration::from_millis(WATCH_BATCH_MS * 2);
    let mut pending: HashMap<i64, HashSet<PathBuf>> = HashMap::new();
    let mut rescan: HashSet<i64> = HashSet::new();
    let mut first_at: Option<Instant> = None;
    loop {
        let timeout = match first_at {
            Some(t) => window.saturating_sub(t.elapsed()),
            None => Duration::from_secs(3600),
        };
        match rx.recv_timeout(timeout) {
            Ok(Ok(ev)) => {
                let r = roots.lock();
                let need_rescan = ev.need_rescan();
                if !matches!(ev.kind, EventKind::Access(_)) {
                    for p in ev.paths {
                        if let Some(id) = root_for(&r, &p) {
                            if need_rescan {
                                rescan.insert(id);
                            } else {
                                pending.entry(id).or_default().insert(p);
                            }
                        }
                    }
                    if need_rescan {
                        rescan.extend(r.keys());
                    }
                }
                if first_at.is_none() && (!pending.is_empty() || !rescan.is_empty()) {
                    first_at = Some(Instant::now());
                }
            }
            Ok(Err(_err)) => {
                // errors usually mean overflow or a vanished root: rescan everything watched
                rescan.extend(roots.lock().keys());
                first_at.get_or_insert_with(Instant::now);
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                // a file moved from one location to another has to be missing in the first by the time the second has it, or it would be a new item there
                let several = pending.len() > 1;
                let mut later = vec![];
                for (root_id, paths) in pending.drain() {
                    if rescan.remove(&root_id) || paths.len() > WATCH_OVERFLOW {
                        later.push(WatchBatch { root_id, paths: vec![], rescan: true });
                        continue;
                    }
                    let (there, gone): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| !several || std::fs::symlink_metadata(p).is_ok());
                    if !gone.is_empty() {
                        let _ = out.send(WatchBatch { root_id, paths: gone, rescan: false });
                    }
                    if !there.is_empty() {
                        later.push(WatchBatch { root_id, paths: there, rescan: false });
                    }
                }
                for batch in later {
                    let _ = out.send(batch);
                }
                for root_id in rescan.drain() {
                    let _ = out.send(WatchBatch { root_id, paths: vec![], rescan: true });
                }
                first_at = None;
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
}
