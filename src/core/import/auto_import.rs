//! Auto-import with several watched folders and rules, per library.
//!
//! Each watch has a default destination and tags, a way of treating subfolders, and an ordered
//! list of rules evaluated against the file on disk: a later match replaces the destination
//! folder, tags from every match add up, and a rule can keep a file out altogether.
//!
//! Settings live in the library and travel with it, so they are not trusted on their own: a
//! watch only runs on a computer where it was allowed. Creating or changing one in this app
//! allows it; one that arrives any other way waits for the person to allow it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::db::{Db, DbResult};
use crate::core::system::{filesystem, phone};
use crate::core::import::{import_one, Incoming, Outcome as ImportOutcome};
use crate::core::library::paths::LibraryPaths;
use crate::core::model::{AssetId, Root, RootKind};
use crate::core::said::Said;
use crate::core::scan::known_file;

/// A file must stay unchanged this long, as seen by us, before it is imported. Its own
/// timestamps aren't trusted: copy tools preserve them.
pub const STABLE_MS: i64 = 2500;
const AFTER_FOLDER: &str = ".imported";

fn yes() -> bool {
    true
}
fn flat() -> String {
    "flat".into()
}
fn default_after() -> String {
    "move".into()
}
fn all() -> String {
    "all".into()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AutoImportConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub watches: Vec<Watch>,
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Watch {
    pub id: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    /// off: only files directly inside; flat: everything into one destination; mirror: recreate
    /// the source tree as folders; match: only subfolders that already exist as folders.
    #[serde(default = "flat")]
    pub subfolders: String,
    /// Comma separated, blank means every file.
    #[serde(default)]
    pub extensions: String,
    /// Comma separated patterns such as `*.txt, temp_*, raw/**`.
    #[serde(default)]
    pub ignore: String,
    #[serde(default)]
    pub folder: Option<i64>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// transfer: move directly into the library; move: copy and move original to `.imported` (what a watch saved without one means); delete: copy, verify, and move original to Recycle Bin; keep: copy and leave original in place.
    #[serde(default = "default_after")]
    pub after: String,
    /// live (default): poll continuously; 5m/15m/30m/1h/6h/1d: periodic; reconnect: run once when the folder comes online; manual: run only on demand.
    #[serde(default)]
    pub interval: String,
    /// Minimum time a file must stay unchanged before importing (empty/off, 1m, 5m, 15m, 30m, 1h, 1d).
    #[serde(default)]
    pub delay: String,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

/// Milliseconds between scheduled scans for a periodic interval value, or `None` for live/reconnect/manual.
pub fn interval_ms(v: &str) -> Option<i64> {
    match v {
        "5m" => Some(5 * 60_000),
        "15m" => Some(15 * 60_000),
        "30m" => Some(30 * 60_000),
        "1h" => Some(60 * 60_000),
        "6h" => Some(6 * 60 * 60_000),
        "1d" => Some(24 * 60 * 60_000),
        _ => None,
    }
}

/// Minimum unchanged duration in milliseconds before importing a file, or `0` for the default settle check only.
pub fn delay_ms(v: &str) -> i64 {
    match v {
        "1m" => 60_000,
        "5m" => 5 * 60_000,
        "15m" => 15 * 60_000,
        "30m" => 30 * 60_000,
        "1h" => 60 * 60_000,
        "1d" => 24 * 60 * 60_000,
        _ => 0,
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Rule {
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub name: String,
    /// all or any
    #[serde(default = "all")]
    pub matching: String,
    #[serde(default)]
    pub conditions: Vec<Condition>,
    #[serde(default)]
    pub folder: Option<i64>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub rating: i64,
    #[serde(default)]
    pub note: String,
    /// Do not import at all.
    #[serde(default)]
    pub skip: bool,
    /// Stop evaluating later rules once this one matches.
    #[serde(default)]
    pub stop: bool,
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Condition {
    pub field: String,
    pub op: String,
    #[serde(default)]
    pub value: String,
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

// ------------------------------------------------------------------ what never gets imported

const JUNK_NAMES: &[&str] = &["desktop.ini", "thumbs.db", "ehthumbs.db", "ehthumbs_vista.db", ".ds_store", ".localized", "picasa.ini"];
const JUNK_PREFIXES: &[&str] = &["~$", "._", ".~lock."];
const PARTIAL_EXTS: &[&str] = &[
    "tmp", "temp", "part", "partial", "crdownload", "download", "filepart", "opdownload", "crswap", "aria2", "!qb", "!ut", "bc!", "swp", "swx", "lock", "lck", "lnk", "url", "webloc",
    "icloud",
];
/// Files never imported on their own, but brought in with the file a grouping rule gives them to.
const SIDECAR_EXTS: &[&str] = &["xmp"];
const SKIP_DIRS: &[&str] = &["@eadir", "#recycle", "#snapshot", "@recycle", "$recycle.bin", "recycler", "system volume information", AFTER_FOLDER, "lost+found"];
const SKIP_DIR_EXTS: &[&str] = &["library", "curio", "photoslibrary", "aplibrary", "lrlibrary", "app"];

pub fn file_is_junk(name: &str) -> bool {
    let lower = name.to_lowercase();
    if name.starts_with('.') || JUNK_NAMES.contains(&lower.as_str()) || JUNK_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }
    let ext = lower.rsplit_once('.').map(|x| x.1).unwrap_or("");
    !ext.is_empty() && (PARTIAL_EXTS.contains(&ext) || SIDECAR_EXTS.contains(&ext) || ext.starts_with('~') || ext.starts_with("sb-"))
}

fn is_sidecar(name: &str) -> bool {
    !name.starts_with('.') && name.rsplit_once('.').is_some_and(|(_, e)| SIDECAR_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

pub fn dir_is_skipped(name: &str) -> bool {
    let lower = name.to_lowercase();
    if name.starts_with('.') || SKIP_DIRS.contains(&lower.as_str()) {
        return true;
    }
    lower.rsplit_once('.').map(|x| SKIP_DIR_EXTS.contains(&x.1)).unwrap_or(false)
}

/// What of a watched folder's settings Curio would pass over or take for something else, if anything. What is typed by hand has no list to choose from, and an `after` not known moves the originals away.
pub fn misspelt(w: &Watch) -> Option<String> {
    let unknown = |extra: &BTreeMap<String, Value>, of: &str| extra.keys().next().map(|k| format!("{of} has no setting {k}"));
    let one_of = |key: &str, value: &str, known: &[&str]| (!known.contains(&value)).then(|| format!("{key} can't be \"{value}\", only {}", known.iter().filter(|k| !k.is_empty()).copied().collect::<Vec<_>>().join(", ")));
    let rule = |r: &Rule| {
        unknown(&r.extra, "a rule").or_else(|| one_of("matching", &r.matching, &["all", "any"])).or_else(|| {
            r.conditions.iter().find_map(|c| {
                let ops = if TEXT_FIELDS.contains(&c.field.as_str()) { TEXT_OPS } else { NUMBER_OPS };
                unknown(&c.extra, "a condition").or_else(|| one_of("field", &c.field, &[TEXT_FIELDS, NUMBER_FIELDS].concat())).or_else(|| one_of("op", &c.op, ops))
            })
        })
    };
    unknown(&w.extra, "a watched folder")
        .or_else(|| one_of("after", &w.after, &["transfer", "move", "delete", "keep"]))
        .or_else(|| one_of("subfolders", &w.subfolders, &["off", "flat", "mirror", "match"]))
        .or_else(|| one_of("interval", &w.interval, &["", "live", "5m", "15m", "30m", "1h", "6h", "1d", "reconnect", "manual"]))
        .or_else(|| one_of("delay", &w.delay, &["", "off", "1m", "5m", "15m", "30m", "1h", "1d"]))
        .or_else(|| w.rules.iter().find_map(rule))
}

/// Whether a `reconnect` watch points to a valid absolute path that is simply disconnected right now.
pub fn watch_offline(w: &Watch) -> bool {
    if w.interval != "reconnect" {
        return false;
    }
    let p = w.path.trim();
    if p.is_empty() {
        return false;
    }
    let pb = Path::new(p);
    pb.is_absolute() && !closed(pb) && (!filesystem::root_online(pb) || !pb.is_dir())
}

/// Whether the phone keeps the app from moving files out of here. It may show pictures alone, or nothing, without saying that there is more.
fn closed(path: &Path) -> bool {
    phone::access(path).is_some_and(|a| a != phone::Access::All)
}

/// Why this folder can't be watched, if it can't.
pub fn watch_problem(path: &str, library: &Path) -> Option<Said> {
    let p = path.trim();
    if p.is_empty() {
        return Some(Said::new("errors.autoImport.choose", serde_json::Value::Null, "Choose a folder to watch"));
    }
    let pb = Path::new(p);
    if !pb.is_absolute() {
        return Some(Said::new("errors.autoImport.invalidPath", serde_json::Value::Null, "This path isn't valid on this device"));
    }
    if closed(pb) {
        return Some(Said::new("errors.autoImport.access", serde_json::Value::Null, "Allow access to all files to import from this folder"));
    }
    if !pb.exists() {
        return Some(Said::new("errors.autoImport.missing", serde_json::Value::Null, "This folder doesn't exist right now"));
    }
    let real = filesystem::canonical(pb);
    if phone::is_volume(pb) || phone::is_volume(&real) || real.parent().is_none() || real.parent().map(|x| x.parent().is_none() && cfg!(windows) && real.components().count() < 2).unwrap_or(false) {
        return Some(Said::new("errors.autoImport.drive", serde_json::Value::Null, "A whole drive can't be watched"));
    }
    let lib = filesystem::canonical(library);
    if real.starts_with(&lib) || lib.starts_with(&real) {
        return Some(Said::new("errors.autoImport.library", serde_json::Value::Null, "A folder containing this library, or inside it, can't be watched"));
    }
    if crate::core::library::instance::in_library_store(&real) {
        return Some(Said::new("errors.autoImport.otherLibrary", serde_json::Value::Null, "A folder inside another library can't be watched"));
    }
    if let Some(home) = dirs::home_dir() {
        let home = filesystem::canonical(&home);
        if real == home || home.starts_with(&real) {
            return Some(Said::new("errors.autoImport.home", serde_json::Value::Null, "Your home folder can't be watched; choose a folder inside it"));
        }
    }
    let system: Vec<PathBuf> = if cfg!(windows) {
        ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"].iter().filter_map(|v| std::env::var_os(v)).map(PathBuf::from).collect()
    } else {
        ["/bin", "/boot", "/dev", "/etc", "/lib", "/proc", "/run", "/sbin", "/sys", "/usr", "/var"].iter().map(PathBuf::from).collect()
    };
    if system.iter().any(|s| real.starts_with(filesystem::canonical(s))) {
        return Some(Said::new("errors.autoImport.system", serde_json::Value::Null, "A system folder can't be watched"));
    }
    None
}

/// The locations whose files a watch would take away from where the library has them: it leaves originals alone only when set to.
fn claimed(db: &Db, w: &Watch) -> Vec<Root> {
    if w.after == "keep" {
        return vec![];
    }
    db.roots().unwrap_or_default().into_iter().filter(|r| r.kind != RootKind::Managed).collect()
}

fn has_all(r: &Root) -> bool {
    r.listed && r.enabled && !r.explicit_only
}

/// Why this watch can't run in this library, if it can't.
pub fn stopped(db: &Db, paths: &LibraryPaths, w: &Watch) -> Option<Said> {
    watch_problem(&w.path, &paths.root).or_else(|| in_location(db, w))
}

fn in_location(db: &Db, w: &Watch) -> Option<Said> {
    let locations = claimed(db, w);
    let real = filesystem::canonical(Path::new(w.path.trim()));
    let r = locations.iter().find(|r| has_all(r) && real.starts_with(&r.path))?;
    Some(Said::new("errors.autoImport.location", serde_json::json!({"name": r.label}), format!("This folder is in the location {}, so its files are in the library already. Choose another folder or remove the location.", r.label)))
}

/// The locations inside a watched folder, whose files it leaves.
pub fn left_alone(db: &Db, w: &Watch) -> Vec<String> {
    if w.subfolders == "off" {
        return vec![];
    }
    let real = filesystem::canonical(Path::new(w.path.trim()));
    claimed(db, w).into_iter().filter(|r| has_all(r) && Path::new(&r.path) != real && Path::new(&r.path).starts_with(&real)).map(|r| r.label).collect()
}

// ------------------------------------------------------------------ rules

/// What a rule is tested against.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub fullpath: String,
    pub filename: String,
    pub name: String,
    pub ext: String,
    /// Relative to the watched folder, `/` separated, empty when directly inside it.
    pub relpath: String,
    pub size: i64,
    pub age_days: f64,
    pub width: Option<i64>,
    pub height: Option<i64>,
}

pub fn facts_of(file: &Path, root: &Path, size: i64, age_days: f64, needs_dims: bool) -> Facts {
    let rel = file.strip_prefix(root).unwrap_or(file);
    let relpath = rel.parent().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    let dims = if needs_dims { imagesize::size(file).ok() } else { None };
    Facts {
        fullpath: file.to_string_lossy().to_string(),
        filename: filesystem::name_of(file),
        name: filesystem::stem_of(file),
        ext: filesystem::ext_of(file),
        relpath,
        size,
        age_days,
        width: dims.as_ref().map(|d| d.width as i64),
        height: dims.as_ref().map(|d| d.height as i64),
    }
}

/// "50", "50KB", "2.5 MB", "1gb" → bytes. Bare numbers are bytes.
pub fn parse_size(v: &str) -> Option<f64> {
    let t = v.trim().to_lowercase();
    let split = t.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(t.len());
    let n: f64 = t[..split].parse().ok()?;
    let mult = match t[split..].trim() {
        "" | "b" => 1.0,
        "k" | "kb" => 1024.0,
        "m" | "mb" => 1024.0 * 1024.0,
        "g" | "gb" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some(n * mult)
}

/// `/pattern/flags` is honoured; anything else is a case-insensitive pattern. None when invalid.
pub fn compile_regex(src: &str) -> Option<regex::Regex> {
    let (body, flags) = match src.strip_prefix('/').and_then(|r| r.rsplit_once('/')) {
        Some((b, f)) if f.chars().all(|c| "gimsuy".contains(c)) => (b.to_string(), f.to_string()),
        _ => (src.to_string(), "i".to_string()),
    };
    regex::RegexBuilder::new(&body)
        .case_insensitive(flags.contains('i'))
        .multi_line(flags.contains('m'))
        .dot_matches_new_line(flags.contains('s'))
        .build()
        .ok()
}

const TEXT_FIELDS: &[&str] = &["name", "filename", "ext", "relpath", "fullpath"];
const TEXT_OPS: &[&str] = &["contains", "notcontains", "is", "isnot", "startswith", "endswith", "regex", "notregex"];
const NUMBER_FIELDS: &[&str] = &["size", "width", "height", "ageDays"];
const NUMBER_OPS: &[&str] = &["gt", "gte", "lt", "lte", "eq"];

fn complete(c: &Condition) -> bool {
    if c.value.trim().is_empty() {
        return c.field == "relpath" && (c.op == "is" || c.op == "isnot");
    }
    true
}

fn test(c: &Condition, f: &Facts) -> bool {
    if TEXT_FIELDS.contains(&c.field.as_str()) {
        let actual = match c.field.as_str() {
            "name" => &f.name,
            "filename" => &f.filename,
            "ext" => &f.ext,
            "relpath" => &f.relpath,
            _ => &f.fullpath,
        };
        let a = actual.to_lowercase();
        let e = c.value.to_lowercase();
        return match c.op.as_str() {
            "contains" => a.contains(&e),
            "notcontains" => !a.contains(&e),
            "is" => a == e,
            "isnot" => a != e,
            "startswith" => a.starts_with(&e),
            "endswith" => a.ends_with(&e),
            "regex" => compile_regex(&c.value).map(|r| r.is_match(actual)).unwrap_or(false),
            "notregex" => compile_regex(&c.value).map(|r| !r.is_match(actual)).unwrap_or(false),
            _ => false,
        };
    }
    let (actual, expected) = match c.field.as_str() {
        "size" => (Some(f.size as f64), parse_size(&c.value)),
        "width" => (f.width.map(|v| v as f64), c.value.trim().parse().ok()),
        "height" => (f.height.map(|v| v as f64), c.value.trim().parse().ok()),
        "ageDays" => (Some(f.age_days), c.value.trim().parse().ok()),
        _ => (None, None),
    };
    let (Some(a), Some(e)) = (actual, expected) else { return false };
    match c.op.as_str() {
        "gt" => a > e,
        "gte" => a >= e,
        "lt" => a < e,
        "lte" => a <= e,
        "eq" => (a - e).abs() < 1e-9,
        _ => false,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub skip: bool,
    pub folder: Option<i64>,
    pub tags: Vec<String>,
    pub rating: i64,
    pub note: String,
}

// ------------------------------------------------------------------ file selection

/// `*` within a name, `**` across folders, `?` one character; case-insensitive.
fn glob_regex(pattern: &str) -> Option<regex::Regex> {
    let mut re = String::from("(?i)^");
    let mut it = pattern.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '*' if it.peek() == Some(&'*') => {
                it.next();
                re.push_str(".*");
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    re.push('$');
    regex::Regex::new(&re).ok()
}

fn list_of(s: &str) -> Vec<String> {
    s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

/// Links are left alone, to files and to folders (Windows' junctions too): one leads out of the watched folder, or back up in it for ever.
fn walk(dir: &Path, recursive: bool, out: &mut Vec<(PathBuf, std::fs::Metadata)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if e.file_type().map_or(true, |t| t.is_symlink()) {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            if recursive && !dir_is_skipped(&name) {
                walk(&e.path(), true, out);
            }
        } else if md.is_file() && (!file_is_junk(&name) || is_sidecar(&name)) {
            out.push((e.path(), md));
        }
    }
}

// ------------------------------------------------------------------ approval (per computer)

/// Changing any of these needs a new yes.
pub fn fingerprint(w: &Watch) -> String {
    let s = format!("{}|{}|{}|{}|{}|{}", w.id, w.path.trim(), w.subfolders, w.extensions, w.ignore, w.after);
    blake3::hash(s.as_bytes()).to_hex().to_string()
}

fn approvals_file() -> PathBuf {
    crate::core::system::app_dirs::config_dir().join("auto-import-approvals.json")
}

pub fn load_approvals() -> HashSet<String> {
    std::fs::read_to_string(approvals_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn allow(prints: &[String]) {
    let mut set = load_approvals();
    set.extend(prints.iter().cloned());
    let p = approvals_file();
    if let Err(e) = crate::core::system::filesystem::write_whole(&p, &serde_json::to_vec(&set).unwrap_or_default()) {
        crate::core::system::logging::warn(&format!("Couldn't keep the approved scripts: {e}"));
    }
}

// ------------------------------------------------------------------ running

fn mtime_ms(md: &std::fs::Metadata) -> i64 {
    md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Another program still writing it holds a write handle; Windows refuses a read-only-shared open then, while read-only files succeed.
#[cfg(windows)]
pub fn free_to_read(p: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(1).open(p).is_ok()
}

#[cfg(not(windows))]
pub fn free_to_read(_p: &Path) -> bool {
    true
}

/// Remove empty source subfolders up to (but not including) the watched root.
fn prune_empty_dirs(file: &Path, root: &Path) {
    let mut dir = file.parent().map(Path::to_path_buf);
    while let Some(d) = dir {
        if d == root || std::fs::remove_dir(&d).is_err() {
            break;
        }
        dir = d.parent().map(Path::to_path_buf);
    }
}

/// Deal with the original now that its copy is safely in the library.
fn after_import(w: &Watch, file: &Path, root: &Path, md: &std::fs::Metadata, copy: Option<&Path>, style: crate::core::store::SuffixStyle) -> Result<bool, String> {
    match w.after.as_str() {
        "keep" => return Ok(false),
        "delete" => {
            // still the version imported, and the copy really is the same bytes
            let now = std::fs::metadata(file).map_err(|e| e.to_string())?;
            if now.len() != md.len() || mtime_ms(&now) != mtime_ms(md) {
                return Err("changed since it was imported, so it was kept".into());
            }
            let copy = copy.ok_or("the library's copy couldn't be found, so the original was kept")?;
            let original = filesystem::content_hash(file).ok();
            if original.is_none() || original != filesystem::content_hash(copy).ok() {
                return Err("the library's copy doesn't match, so the original was kept".into());
            }
            filesystem::to_recycle_bin(file)?;
        }
        _ => {
            let rel = file.strip_prefix(root).map_err(|e| e.to_string())?;
            let dest = root.join(AFTER_FOLDER).join(rel);
            if let Some(d) = dest.parent() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            let base = filesystem::name_of(&dest);
            let mut target = dest.clone();
            let mut n = 1;
            while target.exists() {
                n += 1;
                target = dest.with_file_name(style.apply(&base, n));
            }
            std::fs::rename(file, &target).map_err(|e| e.to_string())?;
        }
    }
    prune_empty_dirs(file, root);
    Ok(true)
}

/// Display name for a watched folder, falling back to its directory basename.
pub fn watch_label(w: &Watch) -> String {
    let name = w.name.trim();
    if !name.is_empty() {
        return name.to_string();
    }
    filesystem::name_of(Path::new(w.path.trim()))
}

/// Progress of one watched folder pass, reported before importing begins and after each file.
pub struct WatchStep<'a> {
    pub watch_id: &'a str,
    pub watch_name: &'a str,
    pub done: usize,
    pub total: usize,
    pub new: &'a [AssetId],
    pub manual: bool,
    pub started: i64,
}

#[derive(Debug, Default)]
pub struct RunResult {
    pub ids: Vec<AssetId>,
    pub messages: Vec<String>,
    /// Earliest epoch ms when a currently unsettled matching file will be ready to import.
    pub next_settle: Option<i64>,
    pub cancelled: bool,
}

const RUNS_META_KEY: &str = "auto_import_runs";
const MAX_RECHECK_RETRIES: u32 = 5;

struct Recheck {
    at: i64,
    retries: u32,
    manual: bool,
    notify_empty: bool,
    started: i64,
    label: String,
}

/// Tracks per-watch periodic schedules, reconnect transitions and stability confirmation follow-ups.
#[derive(Default)]
pub struct Schedule {
    last_run: HashMap<String, i64>,
    recheck: HashMap<String, Recheck>,
    was_online: HashMap<String, bool>,
    /// Watches in a location, once the person was told.
    told: HashSet<String>,
}

impl Schedule {
    pub fn load(db: &Db) -> Self {
        let last_run = db.meta_get(RUNS_META_KEY).and_then(|s| serde_json::from_str::<HashMap<String, i64>>(&s).ok()).unwrap_or_default();
        Self { last_run, ..Default::default() }
    }

    fn save(&self, db: &Db) {
        if let Ok(json) = serde_json::to_string(&self.last_run) {
            let _ = db.meta_set(RUNS_META_KEY, &json);
        }
    }

    /// Milliseconds until the next stability confirmation pass is due, or `None` when none are pending.
    pub fn next_recheck_ms(&self, now: i64) -> Option<u64> {
        self.recheck.values().map(|r| (r.at - now).max(0) as u64).min()
    }

    /// Pending manual run still waiting on its initial settle check, for keeping the progress bar up.
    pub fn manual_waiting(&self) -> Option<(&str, &str, i64)> {
        self.recheck.iter().find(|(_, r)| r.manual && r.notify_empty).map(|(id, r)| (id.as_str(), r.label.as_str(), r.started))
    }

    /// Drop pending manual follow-up passes when the user cancels an active auto-import.
    pub fn cancel_manual(&mut self) {
        self.recheck.retain(|_, r| !r.manual);
    }

    /// Run watches that are due on this tick: pending stability rechecks, and (when `poll_due` is true) live, periodic and reconnected watches. Returns `(result, notify_empty)`.
    #[allow(clippy::too_many_arguments)]
    pub fn run_due(&mut self, db: &mut Db, paths: &LibraryPaths, cfg: &AutoImportConfig, approved: &HashSet<String>, style: crate::core::store::SuffixStyle, now: i64, rules: &[crate::core::grouping::companions::Rule], poll_due: bool, cancel: &AtomicBool, on_step: &mut dyn FnMut(WatchStep)) -> DbResult<(RunResult, bool)> {
        let mut out = RunResult::default();
        let mut notify_empty = false;
        let mut dirty = false;
        let valid_ids: HashSet<&str> = cfg.watches.iter().map(|w| w.id.as_str()).collect();
        let before_runs = self.last_run.len();
        self.last_run.retain(|id, _| valid_ids.contains(id.as_str()));
        if self.last_run.len() != before_runs {
            dirty = true;
        }
        self.recheck.retain(|id, _| valid_ids.contains(id.as_str()));
        self.was_online.retain(|id, _| valid_ids.contains(id.as_str()));

        for w in &cfg.watches {
            if cancel.load(Ordering::Relaxed) {
                out.cancelled = true;
                break;
            }
            if !approved.contains(&fingerprint(w)) {
                self.recheck.remove(&w.id);
                continue;
            }
            // files a schedule left settling wait for one again once it is off; only Check folder now asked for goes on
            if !cfg.enabled || !w.enabled || w.interval == "manual" {
                self.recheck.retain(|id, r| *id != w.id || r.manual);
            }
            if cfg.enabled && w.enabled && poll_due {
                match in_location(db, w) {
                    Some(why) if self.told.insert(w.id.clone()) => out.messages.push(format!("{}: {}", watch_label(w), why.text())),
                    None => drop(self.told.remove(&w.id)),
                    Some(_) => {}
                }
            }
            if self.recheck.get(&w.id).is_some_and(|r| now >= r.at) {
                let rc = self.recheck.remove(&w.id).unwrap();
                if stopped(db, paths, w).is_some() {
                    continue;
                }
                let mut one = RunResult::default();
                if let Err(e) = run_watch(db, paths, w, style, now, rules, rc.manual, rc.started, cancel, on_step, &mut one) {
                    one.messages.push(format!("{}: {e}", w.path.trim()));
                }
                if one.cancelled {
                    out.ids.extend(one.ids);
                    out.messages.extend(one.messages);
                    out.cancelled = true;
                    break;
                }
                let mut rescheduled = false;
                if let Some(next_at) = one.next_settle {
                    let allow = if !rc.manual && delay_ms(&w.delay) > STABLE_MS {
                        interval_ms(&w.interval).is_none_or(|gap| next_at < self.last_run.get(&w.id).copied().unwrap_or(now) + gap)
                    } else {
                        rc.retries < MAX_RECHECK_RETRIES
                    };
                    if allow {
                        self.recheck.insert(w.id.clone(), Recheck { at: next_at, retries: rc.retries + 1, manual: rc.manual, notify_empty: rc.notify_empty && one.ids.is_empty(), started: rc.started, label: rc.label });
                        rescheduled = true;
                    }
                }
                if rc.notify_empty && one.ids.is_empty() && !rescheduled {
                    notify_empty = true;
                }
                out.ids.extend(one.ids);
                out.messages.extend(one.messages);
                continue;
            }
            if !poll_due || !cfg.enabled || !w.enabled {
                continue;
            }
            if w.interval != "reconnect" {
                self.was_online.remove(&w.id);
            }
            match w.interval.as_str() {
                "manual" => continue,
                "reconnect" => {
                    let pb = Path::new(w.path.trim());
                    let online = filesystem::root_online(pb) && pb.is_dir() && stopped(db, paths, w).is_none();
                    let prev = self.was_online.insert(w.id.clone(), online);
                    if !online {
                        self.recheck.remove(&w.id);
                        continue;
                    }
                    if prev == Some(true) {
                        continue;
                    }
                    self.last_run.insert(w.id.clone(), now);
                    dirty = true;
                    let mut one = RunResult::default();
                    if let Err(e) = run_watch(db, paths, w, style, now, rules, false, now, cancel, on_step, &mut one) {
                        one.messages.push(format!("{}: {e}", w.path.trim()));
                    }
                    if one.cancelled {
                        out.ids.extend(one.ids);
                        out.messages.extend(one.messages);
                        out.cancelled = true;
                        break;
                    }
                    if let Some(next_at) = one.next_settle {
                        self.recheck.insert(w.id.clone(), Recheck { at: next_at, retries: 0, manual: false, notify_empty: false, started: now, label: watch_label(w) });
                    }
                    out.ids.extend(one.ids);
                    out.messages.extend(one.messages);
                }
                iv if interval_ms(iv).is_some() => {
                    let gap = interval_ms(iv).unwrap();
                    if stopped(db, paths, w).is_some() {
                        continue;
                    }
                    let last = self.last_run.get(&w.id).copied().unwrap_or(0);
                    if now - last < gap {
                        continue;
                    }
                    self.last_run.insert(w.id.clone(), now);
                    dirty = true;
                    let mut one = RunResult::default();
                    if let Err(e) = run_watch(db, paths, w, style, now, rules, false, now, cancel, on_step, &mut one) {
                        one.messages.push(format!("{}: {e}", w.path.trim()));
                    }
                    if one.cancelled {
                        out.ids.extend(one.ids);
                        out.messages.extend(one.messages);
                        out.cancelled = true;
                        break;
                    }
                    if let Some(next_at) = one.next_settle {
                        if next_at < now + gap {
                            self.recheck.insert(w.id.clone(), Recheck { at: next_at, retries: 0, manual: false, notify_empty: false, started: now, label: watch_label(w) });
                        }
                    }
                    out.ids.extend(one.ids);
                    out.messages.extend(one.messages);
                }
                _ => {
                    if stopped(db, paths, w).is_some() {
                        continue;
                    }
                    if let Err(e) = run_watch(db, paths, w, style, now, rules, false, now, cancel, on_step, &mut out) {
                        out.messages.push(format!("{}: {e}", w.path.trim()));
                    }
                    if out.cancelled {
                        break;
                    }
                }
            }
        }
        if dirty {
            self.save(db);
        }
        Ok((out, notify_empty))
    }

    /// Run one watch right now (bypassing any configured wait delay while still checking basic stability). Returns `(result, notify_empty)`.
    #[allow(clippy::too_many_arguments)]
    pub fn run_now(&mut self, db: &mut Db, paths: &LibraryPaths, w: &Watch, approved: &HashSet<String>, style: crate::core::store::SuffixStyle, now: i64, rules: &[crate::core::grouping::companions::Rule], started: i64, cancel: &AtomicBool, on_step: &mut dyn FnMut(WatchStep)) -> DbResult<(RunResult, bool)> {
        let mut out = RunResult::default();
        if !approved.contains(&fingerprint(w)) || stopped(db, paths, w).is_some() {
            return Ok((out, false));
        }
        self.last_run.insert(w.id.clone(), now);
        self.save(db);
        if w.interval == "reconnect" {
            self.was_online.insert(w.id.clone(), true);
        }
        if let Err(e) = run_watch(db, paths, w, style, now, rules, true, started, cancel, on_step, &mut out) {
            out.messages.push(format!("{}: {e}", w.path.trim()));
        }
        if out.cancelled {
            return Ok((out, false));
        }
        if let Some(next_at) = out.next_settle {
            self.recheck.insert(w.id.clone(), Recheck { at: next_at, retries: 0, manual: true, notify_empty: out.ids.is_empty(), started, label: watch_label(w) });
            return Ok((out, false));
        }
        let notify_empty = out.ids.is_empty();
        Ok((out, notify_empty))
    }
}

/// Where a watched file stands: seen whole for long enough, still settling, or imported before and left in place.
#[derive(PartialEq)]
enum Settled {
    Yes,
    NotYet,
    Imported,
}

struct CompiledWatch {
    exts: Vec<String>,
    ignore: Vec<regex::Regex>,
    regexes: HashMap<String, Option<regex::Regex>>,
}

impl CompiledWatch {
    fn of(w: &Watch) -> Self {
        let exts = list_of(&w.extensions).into_iter().map(|e| e.trim_start_matches('.').to_ascii_lowercase()).collect();
        let ignore = list_of(&w.ignore).into_iter().filter_map(|p| glob_regex(&p)).collect();
        let mut regexes = HashMap::new();
        for r in w.rules.iter().filter(|r| r.enabled) {
            for c in &r.conditions {
                if matches!(c.op.as_str(), "regex" | "notregex") {
                    regexes.entry(c.value.clone()).or_insert_with(|| compile_regex(&c.value));
                }
            }
        }
        Self { exts, ignore, regexes }
    }

    fn selected(&self, f: &Facts) -> bool {
        if !self.exts.is_empty() && !self.exts.iter().any(|e| e.eq_ignore_ascii_case(&f.ext)) {
            return false;
        }
        if self.ignore.is_empty() {
            return true;
        }
        let rel = if f.relpath.is_empty() { f.filename.clone() } else { format!("{}/{}", f.relpath, f.filename) };
        !self.ignore.iter().any(|re| re.is_match(&f.filename) || re.is_match(&rel))
    }

    fn test(&self, c: &Condition, f: &Facts) -> bool {
        if TEXT_FIELDS.contains(&c.field.as_str()) {
            let actual = match c.field.as_str() {
                "name" => &f.name,
                "filename" => &f.filename,
                "ext" => &f.ext,
                "relpath" => &f.relpath,
                _ => &f.fullpath,
            };
            if matches!(c.op.as_str(), "regex" | "notregex") {
                let matched = self.regexes.get(&c.value).and_then(|r| r.as_ref()).map(|r| r.is_match(actual));
                return match c.op.as_str() {
                    "regex" => matched.unwrap_or(false),
                    _ => matched.map(|m| !m).unwrap_or(false),
                };
            }
        }
        test(c, f)
    }

    fn decide(&self, w: &Watch, f: &Facts) -> Outcome {
        let mut o = Outcome { folder: w.folder, tags: w.tags.clone(), ..Default::default() };
        for r in w.rules.iter().filter(|r| r.enabled) {
            let usable: Vec<&Condition> = r.conditions.iter().filter(|c| complete(c)).collect();
            let matched = !usable.is_empty() && if r.matching == "any" { usable.iter().any(|c| self.test(c, f)) } else { usable.iter().all(|c| self.test(c, f)) };
            if !matched {
                continue;
            }
            if r.skip {
                o.skip = true;
                return o;
            }
            if r.folder.is_some() {
                o.folder = r.folder;
            }
            for t in &r.tags {
                if !o.tags.contains(t) {
                    o.tags.push(t.clone());
                }
            }
            if r.rating > 0 {
                o.rating = r.rating;
            }
            if !r.note.is_empty() {
                o.note = r.note.clone();
            }
            if r.stop {
                break;
            }
        }
        o
    }
}

fn load_watch_states(db: &Db, keys: &[String]) -> HashMap<String, (i64, i64, i64, i64)> {
    let mut out = HashMap::new();
    for chunk in keys.chunks(900) {
        let ph = vec!["?"; chunk.len()].join(",");
        let sql = format!("SELECT path, size, mtime, stable_since, imported FROM auto_import_state WHERE path IN ({ph})");
        let Ok(mut st) = db.conn.prepare(&sql) else { continue };
        let Ok(rows) = st.query_map(rusqlite::params_from_iter(chunk.iter()), |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))) else { continue };
        for (k, v) in rows.flatten() {
            out.insert(k, v);
        }
    }
    out
}

fn settled_from(states: &HashMap<String, (i64, i64, i64, i64)>, file: &Path, md: &std::fs::Metadata, now: i64, settle_ms: i64) -> Settled {
    match states.get(file.to_string_lossy().as_ref()) {
        Some(&(s, m, _, 1)) if s == md.len() as i64 && m == mtime_ms(md) => Settled::Imported,
        Some(&(s, m, since, 0)) if s == md.len() as i64 && m == mtime_ms(md) && now - since >= settle_ms => Settled::Yes,
        _ => Settled::NotYet,
    }
}

/// The pairs the rules make in one folder, found from either side.
#[derive(Default)]
struct DirPlan {
    /// by member, the files that would take it
    items: HashMap<PathBuf, Vec<PathBuf>>,
    /// by item, what comes with it
    members: HashMap<PathBuf, Vec<(PathBuf, crate::core::grouping::companions::Pair)>>,
}

impl DirPlan {
    fn of(files: &[PathBuf], rules: &[crate::core::grouping::companions::Rule]) -> Self {
        let mut out = Self::default();
        for (item, member, pair) in crate::core::grouping::companions::plan_copies(files, rules) {
            out.items.entry(member.clone()).or_default().push(item.clone());
            out.members.entry(item).or_default().push((member, pair));
        }
        out
    }
}

struct ReadyFile {
    file: PathBuf,
    md: std::fs::Metadata,
    key: String,
    size: i64,
    mtime: i64,
    facts: Facts,
    outcome: Outcome,
    bring: Vec<(PathBuf, crate::core::grouping::companions::Pair, std::fs::Metadata)>,
}

#[allow(clippy::too_many_arguments)]
fn run_watch(db: &mut Db, paths: &LibraryPaths, w: &Watch, style: crate::core::store::SuffixStyle, now: i64, rules: &[crate::core::grouping::companions::Rule], manual: bool, started: i64, cancel: &AtomicBool, on_step: &mut dyn FnMut(WatchStep), out: &mut RunResult) -> DbResult<()> {
    let settle_ms = if manual { STABLE_MS } else { delay_ms(&w.delay).max(STABLE_MS) };
    let note_settle = |out: &mut RunResult, at: i64| {
        out.next_settle = Some(out.next_settle.map_or(at, |prev| prev.min(at)));
    };
    let root = PathBuf::from(w.path.trim());
    let needs_dims = w.rules.iter().any(|r| r.conditions.iter().any(|c| c.field == "width" || c.field == "height"));
    let compiled = CompiledWatch::of(w);
    let mut files = Vec::new();
    walk(&root, w.subfolders != "off", &mut files);
    if files.is_empty() {
        return Ok(());
    }
    let keys: Vec<String> = files.iter().map(|(f, _)| f.to_string_lossy().into_owned()).collect();
    let mut states = load_watch_states(db, &keys);
    // record all newly seen or changed files in a single transaction instead of N individual commits
    let mut to_upsert: Vec<(String, i64, i64)> = Vec::new();
    for ((_, md), key) in files.iter().zip(&keys) {
        let size = md.len() as i64;
        if size == 0 {
            continue;
        }
        let mtime = mtime_ms(md);
        let known = states.get(key).is_some_and(|&(s, m, _, _)| s == size && m == mtime);
        if !known {
            to_upsert.push((key.clone(), size, mtime));
            states.insert(key.clone(), (size, mtime, now, 0));
        }
    }
    if !to_upsert.is_empty() {
        db.tx(|db| {
            let mut st = db.conn.prepare_cached("INSERT INTO auto_import_state(path, size, mtime, stable_since, imported) VALUES(?, ?, ?, ?, 0) ON CONFLICT(path) DO UPDATE SET size = excluded.size, mtime = excluded.mtime, stable_since = excluded.stable_since, imported = excluded.imported").map_err(|e| e.to_string())?;
            for (k, size, mtime) in &to_upsert {
                st.execute(rusqlite::params![k, size, mtime, now]).map_err(|e| e.to_string())?;
            }
            Ok(())
        })?;
    }
    let seen: HashMap<PathBuf, std::fs::Metadata> = files.iter().cloned().collect();
    let mut by_dir: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    if !rules.is_empty() {
        for (f, _) in &files {
            if let Some(p) = f.parent() {
                by_dir.entry(p.to_path_buf()).or_default().push(f.clone());
            }
        }
    }
    // the pairs the rules make in a folder, planned when one of its files is about to come in
    let mut plans: HashMap<PathBuf, DirPlan> = HashMap::new();
    // whether the watch takes this file in, now or once it has settled
    let taken = |file: &Path, md: &std::fs::Metadata| {
        let facts = facts_of(file, &root, md.len() as i64, (now - mtime_ms(md)).max(0) as f64 / 86_400_000.0, needs_dims);
        compiled.selected(&facts) && !compiled.decide(w, &facts).skip
    };
    // what the library has where it lies stays there
    let (locations, real) = (claimed(db, w), filesystem::canonical(&root));
    let has = |file: &Path| {
        let file = real.join(file.strip_prefix(&root).unwrap_or(file));
        locations.iter().any(|r| has_all(r) && file.starts_with(&r.path)) || known_file(db, &locations, &file).is_some()
    };
    let mut theirs: HashSet<PathBuf> = HashSet::new();
    if !locations.is_empty() {
        theirs.extend(files.iter().map(|(f, _)| f).filter(|f| has(f)).cloned());
    }
    // collect every settled, eligible file first so progress knows the exact total before any copy or move
    let mut ready: Vec<ReadyFile> = Vec::new();
    for ((file, md), key) in files.into_iter().zip(keys) {
        if cancel.load(Ordering::Relaxed) {
            out.cancelled = true;
            return Ok(());
        }
        let size = md.len() as i64;
        if size == 0 || theirs.contains(&file) {
            continue;
        }
        let mtime = mtime_ms(&md);
        match states.get(&key) {
            Some(&(s, m, since, 0)) if s == size && m == mtime => {
                if now - since < settle_ms {
                    if !is_sidecar(&filesystem::name_of(&file)) && taken(&file, &md) {
                        note_settle(out, since + settle_ms);
                    }
                    continue;
                }
            }
            _ => continue,
        }
        // a file a rule gives another in its folder comes in with that one, when the watch takes that one
        let dir = file.parent().unwrap_or(&root);
        if !plans.contains_key(dir) {
            plans.insert(dir.to_path_buf(), DirPlan::of(by_dir.get(dir).map(Vec::as_slice).unwrap_or(&[]), rules));
        }
        let plan = &plans[dir];
        if is_sidecar(&filesystem::name_of(&file)) || plan.items.get(&file).into_iter().flatten().any(|item| seen.get(item).is_some_and(|imd| settled_from(&states, item, imd, now, settle_ms) != Settled::Imported && taken(item, imd))) {
            continue;
        }
        let age = (now - mtime).max(0) as f64 / 86_400_000.0;
        let facts = facts_of(&file, &root, size, age, needs_dims);
        if !compiled.selected(&facts) {
            continue;
        }
        let outcome = compiled.decide(w, &facts);
        if outcome.skip {
            continue;
        }
        if !free_to_read(&file) {
            note_settle(out, now + STABLE_MS);
            continue;
        }
        // the files a rule gives this one come with it: one still being written holds it back, one imported before stays where it is
        let mut bring = vec![];
        let mut wait = false;
        for (member, pair) in plan.members.get(&file).into_iter().flatten() {
            // an empty one is never imported, so it holds nothing back
            let Some(mmd) = seen.get(member).filter(|m| m.len() > 0 && !theirs.contains(member)) else { continue };
            match settled_from(&states, member, mmd, now, settle_ms) {
                Settled::Imported => {}
                Settled::Yes if free_to_read(member) => bring.push((member.clone(), pair.clone(), mmd.clone())),
                _ => {
                    wait = true;
                    note_settle(out, now + STABLE_MS);
                }
            }
        }
        if wait {
            continue;
        }
        if w.subfolders == "match" {
            let top = facts.relpath.split('/').next().unwrap_or("");
            if top.is_empty() || db.child_folder(outcome.folder, top)?.is_none() {
                continue; // nothing to match: left where it is
            }
        }
        ready.push(ReadyFile { file, md, key, size, mtime, facts, outcome, bring });
    }
    let total = ready.len();
    if total == 0 {
        return Ok(());
    }
    let label = watch_label(w);
    on_step(WatchStep { watch_id: &w.id, watch_name: &label, done: 0, total, new: &[], manual, started });
    let moving = w.after == "transfer";
    for (idx, item_file) in ready.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            out.cancelled = true;
            break;
        }
        let ReadyFile { file, md, key, size, mtime, facts, outcome: o, bring } = item_file;
        let folder = match w.subfolders.as_str() {
            "match" | "mirror" => crate::core::import::folder_chain(db, o.folder, facts.relpath.split('/'), None)?,
            _ => o.folder,
        };
        if moving {
            if let Err(why) = db.require_writable_path(&file) {
                out.messages.push(format!("{}: {why}", facts.filename));
                on_step(WatchStep { watch_id: &w.id, watch_name: &label, done: idx + 1, total, new: &[], manual, started });
                continue;
            }
        }
        // one file that can't be read mustn't hold back the rest
        let incoming = if moving { Incoming::Moved(&file) } else { Incoming::File(&file) };
        let mut step_ids = match import_one(db, paths, incoming, &facts.filename, folder, crate::core::store::OnClash::Keep, style, None) {
            Ok((id, outcome)) if outcome != ImportOutcome::Skipped => vec![id],
            Ok(_) => vec![],
            Err(e) => {
                out.messages.push(format!("{}: {e}", facts.filename));
                on_step(WatchStep { watch_id: &w.id, watch_name: &label, done: idx + 1, total, new: &[], manual, started });
                continue;
            }
        };
        // marked imported with its metadata in one go: nothing that goes wrong afterwards can import it twice
        db.tx(|db| {
            db.conn.prepare_cached("UPDATE auto_import_state SET imported = 1 WHERE path = ?").and_then(|mut st| st.execute([&key])).map_err(|e| e.to_string())?;
            if !o.tags.is_empty() {
                db.add_tags(&step_ids, &o.tags)?;
            }
            if o.rating > 0 {
                db.set_rating(&step_ids, o.rating)?;
            }
            if !o.note.is_empty() {
                db.set_annotation(&step_ids, &o.note)?;
            }
            Ok(())
        })?;
        states.insert(key.clone(), (size, mtime, now, 1));
        if moving {
            prune_empty_dirs(&file, &root);
            let _ = db.conn.prepare_cached("DELETE FROM auto_import_state WHERE path = ?").and_then(|mut st| st.execute([&key]));
        } else {
            let copy = step_ids.first().and_then(|id| db.abs_path(*id));
            let done = match db.require_writable_path(&file) {
                Err(why) if w.after != "keep" => Err(format!("the original was kept: {why}")),
                _ => after_import(w, &file, &root, &md, copy.as_deref(), style),
            };
            match done {
                Ok(true) => {
                    let _ = db.conn.prepare_cached("DELETE FROM auto_import_state WHERE path = ?").and_then(|mut st| st.execute([&key]));
                }
                Ok(false) => {}
                Err(e) => out.messages.push(format!("{}: {e}", facts.filename)),
            }
        }
        if let Some(item) = step_ids.first().copied() {
            for (member, pair, mmd) in bring {
                let name = filesystem::name_of(&member);
                let mkey = member.to_string_lossy().to_string();
                if moving {
                    if let Err(why) = db.require_writable_path(&member) {
                        out.messages.push(format!("{name}: {why}"));
                        continue;
                    }
                }
                let mincoming = if moving { Incoming::Moved(&member) } else { Incoming::File(&member) };
                let mid = match import_one(db, paths, mincoming, &name, folder, crate::core::store::OnClash::Keep, style, None) {
                    Ok((id, outcome)) if outcome != ImportOutcome::Skipped => Some(id),
                    Ok(_) => None,
                    Err(e) => {
                        out.messages.push(format!("{name}: {e}"));
                        continue;
                    }
                };
                let Some(mid) = mid else { continue };
                db.conn.prepare_cached("UPDATE auto_import_state SET imported = 1 WHERE path = ?").and_then(|mut st| st.execute([&mkey])).map_err(|e| e.to_string())?;
                states.insert(mkey.clone(), (mmd.len() as i64, mtime_ms(&mmd), now, 1));
                // one that can't join stays an item of its own
                if let Err(e) = db.group(item, mid, &pair.role, &pair.rule, pair.suffix.as_deref(), pair.cover) {
                    out.messages.push(format!("{name}: {e}"));
                    step_ids.push(mid);
                }
                if moving {
                    prune_empty_dirs(&member, &root);
                    let _ = db.conn.prepare_cached("DELETE FROM auto_import_state WHERE path = ?").and_then(|mut st| st.execute([&mkey]));
                } else {
                    let copy = db.abs_path(mid);
                    let done = match db.require_writable_path(&member) {
                        Err(why) if w.after != "keep" => Err(format!("the original was kept: {why}")),
                        _ => after_import(w, &member, &root, &mmd, copy.as_deref(), style),
                    };
                    match done {
                        Ok(true) => {
                            let _ = db.conn.prepare_cached("DELETE FROM auto_import_state WHERE path = ?").and_then(|mut st| st.execute([&mkey]));
                        }
                        Ok(false) => {}
                        Err(e) => out.messages.push(format!("{name}: {e}")),
                    }
                }
            }
        }
        out.ids.extend_from_slice(&step_ids);
        on_step(WatchStep { watch_id: &w.id, watch_name: &label, done: idx + 1, total, new: &step_ids, manual, started });
    }
    Ok(())
}
