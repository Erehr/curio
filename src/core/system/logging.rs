//! Tiny application log: an append-only file in the config folder (`curio.log`), or for a server what its service manager or container collects.

use std::io::Write;
use std::sync::OnceLock;

use parking_lot::Mutex;

/// The log starts over past this size.
const MAX_BYTES: u64 = 4 << 20;

struct Log {
    file: Option<std::fs::File>,
    path: std::path::PathBuf,
    /// What this process wrote since it last looked at the file, which every open library's process writes to.
    written: u64,
}

static LOG: OnceLock<Mutex<Log>> = OnceLock::new();

/// Set once the log goes to stderr instead: whose lines they are, as several processes write there.
static STDERR: OnceLock<String> = OnceLock::new();

/// Writes the log to stderr, each line with `name` when it has one.
pub fn to_stderr(name: &str) {
    let _ = STDERR.set(if name.is_empty() { String::new() } else { format!("{name}: ") });
}

fn get() -> &'static Mutex<Log> {
    LOG.get_or_init(|| Mutex::new(Log { file: None, path: Default::default(), written: 0 }))
}

pub fn init_file(path: &std::path::Path) {
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    *get().lock() = Log { file: open(path), path: path.to_path_buf(), written: 0 };
}

fn open(path: &std::path::Path) -> Option<std::fs::File> {
    if std::fs::metadata(path).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = std::fs::remove_file(path);
    }
    std::fs::OpenOptions::new().create(true).append(true).open(path).ok()
}

pub fn log(level: &str, msg: &str) {
    let ts = chrono::Local::now().format("%H:%M:%S");
    if let Some(name) = STDERR.get() {
        // eprintln! panics when nobody listens any more
        let _ = writeln!(std::io::stderr(), "{ts} [{level}] {name}{msg}");
        return;
    }
    let line = format!("{ts} [{level}] {msg}");
    let mut l = get().lock();
    if let Some(f) = l.file.as_mut() {
        let _ = writeln!(f, "{line}");
        l.written += line.len() as u64 + 1;
    }
    if l.written > MAX_BYTES / 4 {
        l.written = 0;
        // closed first, so that it can be removed; another process may have started it over already
        l.file = None;
        l.file = open(&l.path);
    }
}

pub fn info(msg: &str) {
    log("info", msg);
}

pub fn warn(msg: &str) {
    log("warn", msg);
}

pub fn error(msg: &str) {
    log("error", msg);
}

/// Panics in worker threads otherwise reach only a console nobody has.
pub fn log_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        error(&format!("panic: {info}"));
        previous(info);
    }));
}
