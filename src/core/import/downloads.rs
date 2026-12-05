//! Curio's own downloads: one connection per file, streamed to disk, resumed with `Range`, outside the library's job so its writes go on meanwhile.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::api::events::Hub;
use crate::core::api::{jobs, ApiError};
use crate::core::library::{changes::Changed, thumbnailing::Poster, Ctx as LibCtx, LibEvent};
use crate::core::plugins::contributions::downloader_key;
use crate::core::system::logging;
use crate::core::model::now_ms;

const MAX_HOPS: usize = 5;
/// Free space a download leaves on its drive.
const MARGIN: u64 = 512 << 20;
/// How often a download of unknown size looks at the free space again.
const ROOM_EVERY: u64 = 64 << 20;

/// One browser cookie entry passed in memory for a download; never stored on disk.
#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CookieEntry {
    /// Cookie domain, e.g. `.youtube.com` or `www.youtube.com`.
    pub domain: String,
    /// Cookie path; defaults to `/`.
    #[serde(default)]
    pub path: Option<String>,
    /// Whether the cookie requires HTTPS.
    #[serde(default)]
    pub secure: bool,
    /// Expiration as Unix seconds; 0 or omitted for session cookies.
    #[serde(default)]
    pub expires: Option<i64>,
    pub name: String,
    pub value: String,
}

/// A folder that goes with what worked in it.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Removes a short-lived secret file (such as a temporary Netscape cookie jar) as soon as its scope ends.
pub(crate) struct RemoveOnDrop(pub Option<PathBuf>);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Writes bytes to a new private file (owner-readable only on Unix).
pub(crate) fn write_private_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(data)?;
    f.flush()
}

fn cookie_field_clean(s: &str) -> bool {
    !s.contains(['\r', '\n', '\t', '\0'])
}

/// Formats structured cookie entries (or falls back to a flat `Cookie` header) as a Netscape `cookies.txt` file.
pub(crate) fn format_netscape_cookies(url: &str, jar: Option<&[CookieEntry]>, header: Option<&str>) -> Option<String> {
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    let mut count = 0usize;
    if let Some(entries) = jar.filter(|v| !v.is_empty()) {
        for c in entries {
            let domain = c.domain.trim();
            let name = c.name.trim();
            let path = c.path.as_deref().map(str::trim).filter(|p| !p.is_empty()).unwrap_or("/");
            if domain.is_empty() || name.is_empty() || !cookie_field_clean(domain) || !cookie_field_clean(path) || !cookie_field_clean(name) || !cookie_field_clean(&c.value) {
                continue;
            }
            // Netscape parsers require column 2 to match whether the domain starts with a dot.
            let include_sub = if domain.starts_with('.') { "TRUE" } else { "FALSE" };
            let secure = if c.secure { "TRUE" } else { "FALSE" };
            let expires = c.expires.unwrap_or(0).max(0);
            out.push_str(&format!("{domain}\t{include_sub}\t{path}\t{secure}\t{expires}\t{name}\t{}\n", c.value));
            count += 1;
        }
    } else if let Some(h) = header.map(str::trim).filter(|s| !s.is_empty()) {
        let parsed = url::Url::parse(url).ok()?;
        let host = parsed.host_str()?;
        let secure = if parsed.scheme() == "https" { "TRUE" } else { "FALSE" };
        for pair in h.split(';') {
            let Some((raw_k, raw_v)) = pair.split_once('=') else { continue };
            let name = raw_k.trim();
            let val = raw_v.trim();
            if name.is_empty() || !cookie_field_clean(name) || !cookie_field_clean(val) {
                continue;
            }
            out.push_str(&format!("{host}\tFALSE\t/\t{secure}\t0\t{name}\t{val}\n"));
            count += 1;
        }
    }
    (count > 0).then_some(out)
}

/// What is asked for one address. `cookies`, `cookie_jar` and `user_agent` live only in memory.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    pub url: String,
    pub referer: Option<String>,
    pub cookies: Option<String>,
    pub cookie_jar: Option<Vec<CookieEntry>>,
    pub user_agent: Option<String>,
}

/// How far a file got, kept between tries and across a restart.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Partial {
    pub received: u64,
    #[serde(default)]
    pub total: Option<u64>,
    /// The first answer's `ETag`, else its `Last-Modified`; a resume is asked only with one.
    #[serde(default)]
    pub validator: Option<String>,
    #[serde(default)]
    pub ranges: bool,
    #[serde(default)]
    pub name: Option<String>,
    /// The address the file is coming from: the one asked for, or an alternate of it.
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Got {
    /// The file is complete; its name.
    File(String),
    /// The address answered with a page, and was asked as one that might be.
    Page,
}

#[derive(Debug, PartialEq)]
pub enum Failed {
    Status(u16),
    /// The connection failed or broke off; worth another try.
    Net(String),
    Cancelled,
    NoRoom,
    /// Not an address Curio fetches.
    Refused(String),
}

impl Failed {
    /// Whether another try may succeed.
    pub fn passing(&self) -> bool {
        match self {
            Failed::Net(_) => true,
            Failed::Status(s) => matches!(s, 408 | 425 | 429 | 500 | 502 | 503 | 504),
            _ => false,
        }
    }

    /// In words for a person, never a raw resolver or TLS error.
    pub fn words(&self) -> String {
        match self {
            Failed::Status(401 | 403) => "Access denied. Send it again from the browser.".into(),
            Failed::Status(404 | 410) => "Not found".into(),
            Failed::Status(429) => "Rate limited. Try again later.".into(),
            Failed::Status(s) if *s >= 500 => format!("Server error ({s})"),
            Failed::Status(s) => format!("HTTP error {s}"),
            Failed::Net(e) => net_words(e),
            Failed::Cancelled => "Cancelled".into(),
            Failed::NoRoom => "Not enough disk space".into(),
            Failed::Refused(e) => e.clone(),
        }
    }
}

fn net_words(e: &str) -> String {
    let l = e.to_ascii_lowercase();
    if l.contains("not a public") {
        "Local network addresses are blocked".into()
    } else if l.contains("dns") || l.contains("resolve") || l.contains("no such host") || l.contains("failed to lookup") {
        "Site not found".into()
    } else if l.contains("timed out") || l.contains("timeout") {
        "Timed out".into()
    } else if l.contains("broke off") || l.contains("redirect") {
        e.to_string()
    } else {
        "Connection failed".into()
    }
}

fn host_of(url: &str) -> Option<(String, String)> {
    url::Url::parse(url).ok().map(|u| (u.scheme().to_string(), u.host_str().unwrap_or("").to_ascii_lowercase()))
}

/// The ask for an alternate of `first`: the cookies were given for `first`'s host, so another host's alternate goes without them.
fn alternate(ask: &Ask, first: &str, alt: &str) -> Ask {
    let cookies = ask.cookies.clone().filter(|_| host_of(alt) == host_of(first));
    Ask { url: alt.to_string(), cookies, ..ask.clone() }
}

/// One request, redirects followed by hand: `Referer` goes with every hop, `Cookie` only while the host and scheme are still the first ones.
fn open(agent: &ureq::Agent, ask: &Ask, range: Option<(u64, &str)>) -> Result<(ureq::Response, String), Failed> {
    let mut url = ask.url.clone();
    let first = host_of(&url);
    let mut cookies = ask.cookies.as_deref();
    for _ in 0..=MAX_HOPS {
        crate::core::import::links::check_web_url(&url).map_err(Failed::Refused)?;
        if host_of(&url) != first {
            cookies = None;
        }
        let mut req = agent.get(&url).set("Accept-Encoding", "identity");
        if let Some(r) = ask.referer.as_deref().filter(|r| crate::core::import::links::referer_ok(r)) {
            req = req.set("Referer", r);
        }
        if let Some(ua) = ask.user_agent.as_deref() {
            req = req.set("User-Agent", ua);
        }
        if let Some(c) = cookies {
            req = req.set("Cookie", c);
        }
        if let Some((from, validator)) = range {
            req = req.set("Range", &format!("bytes={from}-")).set("If-Range", validator);
        }
        let resp = match req.call() {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            // no such host, or not one on the internet: another try would end the same
            Err(ureq::Error::Transport(t)) if t.kind() == ureq::ErrorKind::Dns => return Err(Failed::Refused(net_words(&t.to_string()))),
            Err(e) => return Err(Failed::Net(e.to_string())),
        };
        if matches!(resp.status(), 301 | 302 | 303 | 307 | 308) {
            let loc = resp.header("location").unwrap_or("").to_string();
            url = url::Url::parse(&url).and_then(|b| b.join(&loc)).map(|u| u.to_string()).map_err(|_| Failed::Net(format!("Invalid redirect: {loc}")))?;
            continue;
        }
        return Ok((resp, url));
    }
    Err(Failed::Net(format!("Too many redirects (over {MAX_HOPS})")))
}

/// The start of a `Content-Range: bytes <start>-<end>/<total>` answer, and its total when known.
fn content_range(h: &str) -> Option<(u64, Option<u64>)> {
    let rest = h.trim().strip_prefix("bytes ")?;
    let (span, total) = rest.split_once('/')?;
    let start = span.split_once('-')?.0.trim().parse().ok()?;
    Some((start, total.trim().parse().ok()))
}

fn room(dir: &Path, need: u64) -> Result<(), Failed> {
    match crate::core::system::filesystem::free_space(dir) {
        Some(free) if need.saturating_add(MARGIN) > free => Err(Failed::NoRoom),
        _ => Ok(()),
    }
}

/// Fetches `ask` into `file`, going on from `part` when the site allows it; `sniff` keeps a page's answer as a page.
pub fn transfer(agent: &ureq::Agent, ask: &Ask, file: &Path, part: &mut Partial, sniff: bool, cancel: &AtomicBool, progress: &mut dyn FnMut(&Partial)) -> Result<Got, Failed> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Failed::Cancelled);
    }
    // only this download writes the file, front to back, so its length is what arrived
    let on_disk = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
    let resume = on_disk > 0 && part.ranges && part.validator.is_some() && part.url.as_deref().is_none_or(|u| u == ask.url);
    if resume {
        part.received = on_disk;
    } else {
        *part = Partial::default();
    }
    let (resp, url) = open(agent, ask, resume.then(|| (part.received, part.validator.as_deref().unwrap_or(""))))?;
    let status = resp.status();
    let append = match status {
        206 if resume => match resp.header("content-range").and_then(content_range) {
            Some((start, total)) if start == part.received => {
                if total.is_some() {
                    part.total = total;
                }
                true
            }
            _ => {
                *part = Partial::default();
                return Err(Failed::Net("Resume failed; restarting".into()));
            }
        },
        // the file changed or the site ignored the range: the whole file comes again
        200..=299 if status != 206 => false,
        416 => {
            *part = Partial::default();
            return Err(Failed::Net("Resume failed; restarting".into()));
        }
        s => return Err(Failed::Status(s)),
    };
    if !append {
        let ctype = resp.header("content-type").unwrap_or("").to_string();
        let disposition = resp.header("content-disposition").map(str::to_string);
        let attachment = disposition.as_deref().is_some_and(|d| d.trim().to_ascii_lowercase().starts_with("attachment"));
        // bytes of no stated kind are a download, never a page
        let binary = ctype.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/octet-stream");
        if sniff && !crate::core::import::links::is_file_type(&ctype) && !attachment && !binary {
            return Ok(Got::Page);
        }
        *part = Partial {
            received: 0,
            total: resp.header("content-length").and_then(|l| l.trim().parse().ok()),
            validator: resp.header("etag").or_else(|| resp.header("last-modified")).map(str::to_string),
            ranges: resp.header("accept-ranges").is_some_and(|r| r.trim().eq_ignore_ascii_case("bytes")),
            name: Some(crate::core::import::links::file_name(&url, disposition.as_deref().and_then(crate::core::import::links::disposition_name), &ctype)),
            url: Some(ask.url.clone()),
        };
    }
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| Failed::Refused(e.to_string()))?;
    if let Some(t) = part.total {
        room(dir, t.saturating_sub(part.received))?;
    }
    let mut out = std::fs::OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(file).map_err(|e| Failed::Refused(e.to_string()))?;
    let mut body = resp.into_reader();
    let mut buf = vec![0u8; 64 << 10];
    let mut since_room = 0u64;
    progress(part);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Failed::Cancelled);
        }
        let n = match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => return Err(Failed::Net(e.to_string())),
        };
        out.write_all(&buf[..n]).map_err(|e| Failed::Refused(e.to_string()))?;
        part.received += n as u64;
        since_room += n as u64;
        if since_room >= ROOM_EVERY {
            since_room = 0;
            room(dir, 0)?;
        }
        progress(part);
    }
    out.flush().map_err(|e| Failed::Refused(e.to_string()))?;
    if part.total.is_some_and(|t| t != part.received) {
        return Err(Failed::Net("Connection lost".into()));
    }
    Ok(Got::File(part.name.clone().unwrap_or_else(|| crate::core::import::links::file_name(&url, None, ""))))
}

// ------------------------------------------------------------------ the queue

/// How many files download at once in one library unless the settings say otherwise; never two from one host.
const AT_ONCE: usize = 3;
/// The most files each library downloads at once, as the settings have it.
static MAX_ACTIVE: AtomicUsize = AtomicUsize::new(AT_ONCE);
/// Tries after the first, for a failure that may pass.
const TRIES: u32 = 3;
const KEEP_MS: i64 = 24 * 3600 * 1000;
const KEEP_FINISHED: usize = 200;
/// A page runner silent this long, with no program of its own running and no import under way, is taken as lost.
const PAGE_SILENT: Duration = Duration::from_secs(15 * 60);
const PROGRESS_EVERY: Duration = Duration::from_millis(300);
const LOG_LIMIT: usize = 8 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Waiting,
    Running,
    /// Complete on disk and handed to the library's job.
    Importing,
    /// Metadata fetched (or queued paused); waits until the user starts downloading it.
    Ready,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunnerKind {
    Page,
    Program,
}

/// Downloader plugin handler assigned to a record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloaderRef {
    pub plugin: String,
    pub id: String,
    pub title: String,
    pub kind: RunnerKind,
    #[serde(default)]
    pub page: Option<String>,
}

/// Optional per-file metadata a downloader plugin attaches to a produced file.
#[derive(Clone, Debug, Default)]
pub struct FileMeta {
    pub name: Option<String>,
    pub url: Option<String>,
    pub annotation: Option<String>,
    pub tags: Vec<String>,
    pub fields: Option<serde_json::Map<String, Value>>,
}

/// One child entry created when a downloader expands a playlist or multi-item post into separate queue rows.
#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExpandEntry {
    pub url: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub status_text: Option<String>,
}

/// Companion file attached to a `download.fetch` primary download (such as a model preview cover or `.metadata.json` sidecar).
#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompanionSpec {
    /// Companion role, e.g. `"preview"` or `"metadata"`.
    pub role: String,
    /// Suffix appended to the primary file's stem, e.g. `".preview.webp"` or `".metadata.json"`.
    pub suffix: String,
    /// Whether this companion supplies the asset's cover thumbnail.
    #[serde(default)]
    pub cover: bool,
    /// Web address to download this companion from (mutually exclusive with `text`).
    #[serde(default)]
    pub url: Option<String>,
    /// UTF-8 text content written directly as the companion file (mutually exclusive with `url`).
    #[serde(default)]
    pub text: Option<String>,
}

/// Staged companion file on disk ready to be imported and grouped onto its primary asset.
pub struct PreparedCompanion {
    pub path: PathBuf,
    pub role: String,
    pub suffix: String,
    pub cover: bool,
}

/// Parameters for `Queue::plugin_fetch_file`.
pub struct PluginFetch {
    pub url: String,
    pub filename: Option<String>,
    pub headers: HashMap<String, String>,
    pub use_cookies: bool,
    pub meta: FileMeta,
    pub companions: Vec<CompanionSpec>,
}

/// One address on its way into the library, as the queue file keeps it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub alternates: Vec<String>,
    /// Where the item goes and what it gets, as `Placing` takes it.
    pub place: Value,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub referer: Option<String>,
    /// `auto`, `file` or `link`.
    pub save_as: String,
    pub on_duplicate: String,
    /// `window` or `api`, for `items.added`.
    pub how: String,
    pub state: State,
    #[serde(default)]
    pub part: Partial,
    #[serde(default)]
    pub tries: u32,
    #[serde(default)]
    pub error: Option<String>,
    pub added: i64,
    #[serde(default)]
    pub ended: Option<i64>,
    /// The file it is written to, in the library's `downloading` folder.
    pub file: String,
    /// The address the file came from, once complete: this one or an alternate.
    #[serde(default)]
    pub from: Option<String>,
    /// The caller's `requestId`, for the events of what it adds.
    #[serde(default)]
    pub request_id: Option<String>,
    /// A hash of who asked with which `requestId`, so a repeat after a restart adds nothing.
    #[serde(default)]
    pub request_key: Option<String>,
    /// What it added, failed or found, once finished: `{ ids, names, errors, duplicates, folder }`.
    #[serde(default)]
    pub answer: Option<Value>,
    /// What fails of it, or was there already, is told in Curio's notice: asked from outside Curio, where nothing else would say so.
    #[serde(default)]
    pub notify: bool,
    #[serde(default)]
    pub downloader: Option<DownloaderRef>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub status_text: Option<String>,
    #[serde(default)]
    pub done: u64,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub progress: Option<f64>,
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub log: Option<String>,
    #[serde(default)]
    pub expanded: bool,
    /// When true, fetch title, thumbnail and size only, then park the record in `State::Ready`.
    #[serde(default)]
    pub probe: bool,
}

impl Record {
    fn open(&self) -> bool {
        matches!(self.state, State::Waiting | State::Running | State::Importing)
    }

    pub fn display_title(&self) -> String {
        self.title
            .clone()
            .filter(|t| !t.trim().is_empty())
            .or_else(|| self.name.clone().filter(|n| !n.trim().is_empty()))
            .or_else(|| self.part.name.clone().filter(|n| !n.trim().is_empty()))
            .unwrap_or_else(|| fallback_title_from_url(&self.url))
    }
}

fn fallback_title_from_url(raw: &str) -> String {
    if let Some(vid) = crate::core::thumbs::links::youtube_id(raw) {
        return format!("YouTube ({vid})");
    }
    if let Ok(u) = url::Url::parse(raw) {
        let host = u.host_str().unwrap_or("").trim_start_matches("www.");
        let seg = u.path_segments().and_then(|s| s.filter(|p| !p.is_empty()).next_back()).unwrap_or("");
        let generic = matches!(seg.to_ascii_lowercase().as_str(), "" | "watch" | "embed" | "view" | "index" | "index.html" | "download" | "playlist");
        if !generic {
            return seg.to_string();
        }
        if let Some((_, val)) = u.query_pairs().find(|(k, v)| matches!(k.as_ref(), "v" | "id" | "list" | "modelVersionId") && !v.is_empty()) {
            return if host.is_empty() { val.to_string() } else { format!("{host} · {val}") };
        }
        if !host.is_empty() {
            return host.to_string();
        }
    }
    raw.to_string()
}

/// How a download ended, for the library's job to import.
pub enum Outcome {
    File { path: PathBuf, name: String, url: String },
    Link,
}

/// One address to add.
pub struct New {
    pub ask: Ask,
    pub alternates: Vec<String>,
    pub place: Value,
    pub name: Option<String>,
    pub save_as: &'static str,
    pub on_duplicate: String,
    pub how: &'static str,
    pub request_id: Option<String>,
    pub request_key: Option<String>,
    pub notify: bool,
    pub downloader: Option<DownloaderRef>,
    pub probe: bool,
    pub thumbnail: Option<Arc<crate::core::thumbs::CustomThumb>>,
}

/// Hears a call's answer once every address it gave has ended.
pub type Answer = Box<dyn FnOnce(Result<Value, ApiError>) + Send>;

/// The records of one call, answered and told of together.
struct Batch {
    pieces: Vec<Option<Value>>,
    records: Vec<String>,
    answer: Option<Answer>,
    notify: bool,
}

/// What a record has only in memory.
struct Live {
    cookies: Option<String>,
    cookie_jar: Option<Vec<CookieEntry>>,
    user_agent: Option<String>,
    thumbnail: Option<Arc<crate::core::thumbs::CustomThumb>>,
    batch: Option<(Arc<Mutex<Batch>>, usize)>,
    job: String,
    child_job: Option<String>,
    /// Every program run bound to the download, whose folders go with it.
    runs: Vec<String>,
    cancel: Arc<AtomicBool>,
    pieces: Vec<Value>,
    /// When a page runner last said something.
    heard: Instant,
}

impl Live {
    fn has_cookies(&self) -> bool {
        self.cookie_jar.as_ref().is_some_and(|v| !v.is_empty()) || self.cookies.as_deref().is_some_and(|s| !s.trim().is_empty())
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    library: PathBuf,
    records: Vec<Record>,
}

struct Inner {
    records: Vec<Record>,
    live: HashMap<String, Live>,
    hosts: Vec<String>,
    downloader_active: HashMap<String, usize>,
    /// Covers as data addresses, each with a number that changes with it.
    previews: HashMap<String, (u32, String)>,
    preview_count: u32,
    preview_urls: HashMap<String, String>,
    thumb_queue: VecDeque<(String, String)>,
    thumb_workers: usize,
}

/// One library's downloads: kept in a file of the app's data, since they are this computer's (its cookies, its partial files) and never the library's, run here, and imported by the library's job one file at a time.
pub struct Queue {
    library: PathBuf,
    data_dir: PathBuf,
    file: PathBuf,
    dir: PathBuf,
    post: Poster,
    ctx: Arc<LibCtx>,
    hub: Option<Arc<Hub>>,
    inner: Mutex<Inner>,
    last_emit: Mutex<Instant>,
    closed: AtomicBool,
}

/// The queue file's name for a library: its folder's name and a hash of its path, as a shared cache folder names it.
fn key_of(root: &Path) -> String {
    let name: String = crate::core::system::filesystem::name_of(root).chars().map(|c| if c.is_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
    let id = blake3::hash(crate::core::system::filesystem::canonical(root).to_string_lossy().to_lowercase().as_bytes()).to_hex();
    format!("{name}-{}", &id[..8])
}

/// Where the app keeps the queue files.
pub fn queue_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("downloads")
}

/// The libraries whose queue file has downloads not yet finished.
pub fn unfinished(data_dir: &Path) -> Vec<PathBuf> {
    let Ok(list) = std::fs::read_dir(queue_dir(data_dir)) else { return vec![] };
    list.flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice::<Saved>(&std::fs::read(e.path()).ok()?).ok())
        .filter(|s| s.records.iter().any(Record::open))
        .map(|s| s.library)
        .collect()
}

fn host_key(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)).unwrap_or_default()
}

/// A given name with the downloaded file's extension.
fn named(given: Option<&str>, fetched: &str) -> String {
    let Some(g) = given.map(str::trim).filter(|g| !g.is_empty()) else { return fetched.to_string() };
    let ext = crate::core::system::filesystem::ext_of(Path::new(fetched));
    if ext.is_empty() || crate::core::system::filesystem::ext_of(Path::new(g)).eq_ignore_ascii_case(&ext) {
        return crate::core::import::sanitize_name(g);
    }
    crate::core::import::sanitize_name(&format!("{g}.{ext}"))
}

fn release_slot(active: &mut HashMap<String, usize>, d: &DownloaderRef) {
    let key = downloader_key(&d.plugin, &d.id);
    if let Some(n) = active.get_mut(&key) {
        *n = n.saturating_sub(1);
        if *n == 0 {
            active.remove(&key);
        }
    }
}

fn failed_piece(url: &str, e: &str) -> Value {
    json!({"ids": [], "errors": [format!("{url}: {e}")]})
}

/// What a person cancelled is told of to nobody.
fn told(pieces: &[(Value, Option<String>)]) -> Vec<(Value, Option<String>)> {
    pieces.iter().filter(|(p, _)| p["cancelled"].as_bool() != Some(true)).cloned().collect()
}

/// The answer of several pieces, in the order they were asked: failed when nothing was added and something went wrong.
pub fn merge(pieces: &[Value]) -> Result<Value, ApiError> {
    let (mut ids, mut errors, mut dups) = (Vec::new(), Vec::new(), Vec::new());
    for p in pieces {
        ids.extend(p["ids"].as_array().cloned().unwrap_or_default());
        errors.extend(p["errors"].as_array().cloned().unwrap_or_default());
        dups.extend(p["duplicates"].as_array().cloned().unwrap_or_default());
    }
    if ids.is_empty() && !errors.is_empty() {
        let text: Vec<String> = errors.iter().filter_map(|e| e.as_str().map(String::from)).collect();
        return Err(ApiError::new("failed", text.join("; ")));
    }
    let mut v = json!({"success": true, "ids": ids, "errors": errors});
    if !dups.is_empty() {
        v["duplicates"] = json!(dups);
    }
    Ok(v)
}

fn append_log(buf: &mut String, line: &str) {
    if !buf.is_empty() {
        buf.push('\n');
    }
    buf.push_str(line);
    if buf.len() > LOG_LIMIT {
        let mut cut = buf.len() - LOG_LIMIT;
        while cut < buf.len() && !buf.is_char_boundary(cut) {
            cut += 1;
        }
        buf.drain(..cut);
    }
}

fn combine_pieces(pieces: &[Value]) -> Value {
    let (mut ids, mut names, mut errors, mut dups) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut folder = Value::Null;
    for p in pieces {
        ids.extend(p["ids"].as_array().cloned().unwrap_or_default());
        names.extend(p["names"].as_array().cloned().unwrap_or_default());
        errors.extend(p["errors"].as_array().cloned().unwrap_or_default());
        dups.extend(p["duplicates"].as_array().cloned().unwrap_or_default());
        if folder.is_null() && !p["folder"].is_null() {
            folder = p["folder"].clone();
        }
    }
    json!({"ids": ids, "names": names, "errors": errors, "duplicates": dups, "folder": folder})
}

fn plugin_settings(data_dir: &Path, plugin: &str) -> Value {
    let name: String = plugin.chars().map(|ch| if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') { ch } else { '_' }).collect();
    std::fs::read_to_string(data_dir.join("plugin-settings").join(format!("{name}.json"))).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({}))
}

/// Takes the number of simultaneous downloads the settings have.
pub fn sync_concurrency(limit: usize) {
    MAX_ACTIVE.store(limit.clamp(1, 6), Ordering::Relaxed);
}

impl Queue {
    /// Reads the library's queue file and goes on with what it left unfinished, without the cookies it had.
    pub fn open(data_dir: &Path, paths: &crate::core::library::paths::LibraryPaths, post: Poster, ctx: Arc<LibCtx>, hub: Option<Arc<Hub>>) -> Arc<Queue> {
        let key = key_of(&paths.root);
        let file = queue_dir(data_dir).join(format!("{key}.json"));
        // beside the store, so a finished file goes in with a rename
        let dir = paths.root.join("downloading");
        let saved: Saved = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // fetched-only records lose their in-memory preview thumbnails and cookies on restart, so start fresh
        let mut records = saved.records;
        records.retain(|r| r.state != State::Ready);
        let mut live = HashMap::new();
        let mut import = Vec::new();
        for r in records.iter_mut().filter(|r| r.state == State::Importing) {
            // the import took the file: it is in the library, though its answer was lost
            if r.downloader.is_some() || !dir.join(&r.file).is_file() || r.save_as == "link" {
                r.state = State::Done;
                r.ended = Some(now_ms());
                r.answer.get_or_insert_with(|| json!({"ids": r.items, "errors": []}));
            } else {
                import.push(r.id.clone());
            }
        }
        for r in records.iter_mut().filter(|r| r.open()) {
            if r.state != State::Importing {
                r.state = State::Waiting;
                if r.downloader.is_none() {
                    // the file holds what reached the disk before the process ended
                    r.part.received = std::fs::metadata(dir.join(&r.file)).map(|m| m.len()).unwrap_or(0);
                    r.done = r.part.received;
                    r.total = r.part.total;
                }
            }
            let (job, cancel) = jobs::start(hub.clone(), None, &r.display_title(), r.part.total.unwrap_or(0) as f64);
            live.insert(r.id.clone(), Live { cookies: None, cookie_jar: None, user_agent: None, thumbnail: None, batch: None, job, child_job: None, runs: Vec::new(), cancel, pieces: Vec::new(), heard: Instant::now() });
        }
        if let Ok(list) = std::fs::read_dir(&dir) {
            for e in list.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if !records.iter().any(|r| r.open() && (r.file == name || r.id == name)) {
                    if e.path().is_dir() {
                        let _ = std::fs::remove_dir_all(e.path());
                    } else {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
        crate::core::api::operations::jobs::sweep_runs();
        let q = Arc::new(Queue {
            library: paths.root.clone(),
            data_dir: data_dir.to_path_buf(),
            file,
            dir,
            post,
            ctx,
            hub,
            inner: Mutex::new(Inner { records, live, hosts: vec![], downloader_active: HashMap::new(), previews: HashMap::new(), preview_count: 0, preview_urls: HashMap::new(), thumb_queue: VecDeque::new(), thumb_workers: 0 }),
            last_emit: Mutex::new(Instant::now() - PROGRESS_EVERY),
            closed: AtomicBool::new(false),
        });
        for id in import {
            if let Some(r) = q.record(&id) {
                let outcome = Outcome::File { path: q.dir.join(&r.file), name: named(r.name.as_deref(), r.part.name.as_deref().unwrap_or("download")), url: r.from.clone().unwrap_or_else(|| r.url.clone()) };
                q.import(r, outcome);
            }
        }
        q.pump();
        q
    }

    fn emit_now(&self) {
        *self.last_emit.lock() = Instant::now();
        self.ctx.send(LibEvent::Downloads);
    }

    fn emit_throttled(&self) {
        let mut last = self.last_emit.lock();
        if last.elapsed() >= Duration::from_millis(200) {
            *last = Instant::now();
            drop(last);
            self.ctx.send(LibEvent::Downloads);
        }
    }

    /// Queues `news`; `answer` hears once all of them ended, and so does Curio's notice when they asked for one.
    pub fn add(self: &Arc<Self>, news: Vec<New>, answer: Option<Answer>) {
        let ids: Vec<String> = news.iter().map(|_| format!("dl-{}", uuid::Uuid::new_v4().simple())).collect();
        let notify = news.iter().any(|n| n.notify);
        let batch = (answer.is_some() || notify).then(|| Arc::new(Mutex::new(Batch { pieces: vec![None; news.len()], records: ids.clone(), answer, notify })));
        {
            let mut inner = self.inner.lock();
            for (i, (n, id)) in news.into_iter().zip(ids).enumerate() {
                let r = Record {
                    file: format!("{id}.part"),
                    from: None,
                    id: id.clone(),
                    url: n.ask.url,
                    alternates: n.alternates,
                    place: n.place,
                    name: n.name,
                    referer: n.ask.referer,
                    save_as: n.save_as.into(),
                    on_duplicate: n.on_duplicate,
                    how: n.how.into(),
                    state: State::Waiting,
                    part: Partial::default(),
                    tries: 0,
                    error: None,
                    added: now_ms(),
                    ended: None,
                    request_id: n.request_id,
                    request_key: n.request_key,
                    answer: None,
                    notify: n.notify,
                    downloader: n.downloader,
                    title: None,
                    status_text: None,
                    done: 0,
                    total: None,
                    progress: None,
                    items: Vec::new(),
                    log: None,
                    expanded: false,
                    probe: n.probe,
                };
                let (job, cancel) = jobs::start(self.hub.clone(), None, &r.display_title(), 0.0);
                let _ = jobs::progress(&job, None, None, None, Some(&host_key(&r.url)));
                inner.live.insert(id, Live { cookies: n.ask.cookies, cookie_jar: n.ask.cookie_jar, user_agent: n.ask.user_agent, thumbnail: n.thumbnail, batch: batch.clone().map(|b| (b, i)), job, child_job: None, runs: Vec::new(), cancel, pieces: Vec::new(), heard: Instant::now() });
                inner.records.push(r);
            }
            self.save(&mut inner);
        }
        self.emit_now();
        self.pump();
    }

    /// Compact counts and average progress for the sidebar counter and status polling.
    pub fn summary(&self) -> Value {
        let inner = self.inner.lock();
        let mut active = 0usize;
        let mut waiting = 0usize;
        let mut ready = 0usize;
        let mut failed = 0usize;
        let mut sum = 0.0f64;
        let mut count = 0usize;
        for r in &inner.records {
            match r.state {
                State::Running | State::Importing => {
                    active += 1;
                    if let Some(p) = r.progress {
                        sum += p.clamp(0.0, 1.0);
                        count += 1;
                    }
                }
                State::Waiting => waiting += 1,
                State::Ready => ready += 1,
                State::Failed => failed += 1,
                _ => {}
            }
        }
        let progress = if count > 0 { Some(sum / count as f64) } else { None };
        json!({"active": active, "waiting": waiting, "ready": ready, "failed": failed, "progress": progress})
    }

    /// Full queue snapshot for the Downloads view: open records first, then newest finished.
    pub fn max_concurrent(&self) -> usize {
        MAX_ACTIVE.load(Ordering::Relaxed).clamp(1, 6)
    }

    pub fn set_concurrency(self: &Arc<Self>, limit: usize) -> usize {
        let clamped = limit.clamp(1, 6);
        sync_concurrency(clamped);
        self.emit_now();
        self.pump();
        clamped
    }

    /// What the main window needs of the downloads: the open ones' states and jobs.
    pub fn brief(&self) -> Value {
        let records: Vec<Value> = {
            let inner = self.inner.lock();
            let open = inner.records.iter().filter(|r| r.open());
            open.map(|r| {
                let live = inner.live.get(&r.id);
                json!({"id": r.id, "state": r.state, "jobId": live.map(|l| &l.job), "childJobId": live.and_then(|l| l.child_job.as_ref())})
            })
            .collect()
        };
        json!({"records": records, "summary": self.summary(), "maxConcurrent": self.max_concurrent()})
    }

    /// The log of one download.
    pub fn log_of(&self, id: &str) -> Option<String> {
        self.inner.lock().records.iter().find(|r| r.id == id).and_then(|r| r.log.clone())
    }

    /// The downloads as their window shows them; `have`, the number of each cover it holds already.
    pub fn list(&self, have: &HashMap<String, u32>) -> Value {
        let summary = self.summary();
        let records: Vec<Value> = {
            let inner = self.inner.lock();
            let mut sorted: Vec<&Record> = inner.records.iter().collect();
            sorted.sort_by(|a, b| {
                let rank = |r: &Record| if r.open() { 2u8 } else if r.state == State::Ready { 1u8 } else { 0u8 };
                rank(b).cmp(&rank(a)).then_with(|| b.added.cmp(&a.added))
            });
            sorted
                .into_iter()
                .map(|r| {
                    let mut v = json!({
                        "id": r.id,
                        "url": r.url,
                        "displayTitle": r.display_title(),
                        "state": r.state,
                        "probe": r.probe,
                        "saveAs": r.save_as,
                        "downloader": r.downloader,
                        "statusText": r.status_text,
                        "done": r.done,
                        "total": r.total,
                        "progress": r.progress,
                        "items": r.items.iter().take(4).collect::<Vec<_>>(),
                        "itemCount": r.items.len(),
                        "error": r.error,
                        "hasLog": r.log.is_some(),
                        "folder": r.place["folders"][0],
                    });
                    if let Some((n, data)) = inner.previews.get(&r.id) {
                        v["previewNumber"] = json!(n);
                        if have.get(&r.id) != Some(n) {
                            v["preview"] = json!(data);
                        }
                    }
                    v
                })
                .collect()
        };
        json!({"records": records, "summary": summary, "maxConcurrent": self.max_concurrent()})
    }

    /// Running `Page` downloads whose window was loaded again wait once more: the frames that ran them are gone.
    fn requeue_pages(&self) {
        let mut child_jobs = Vec::new();
        let mut old_jobs = Vec::new();
        {
            let mut inner = self.inner.lock();
            let Inner { records, live, downloader_active, .. } = &mut *inner;
            for r in records.iter_mut().filter(|r| r.state == State::Running) {
                let Some(d) = r.downloader.as_ref().filter(|d| d.kind == RunnerKind::Page) else { continue };
                release_slot(downloader_active, d);
                if let Some(l) = live.get_mut(&r.id) {
                    child_jobs.extend(l.child_job.take());
                    // a fetch still under way for the lost page stops, and the re-queued run gets a fresh job and cancel flag
                    l.cancel.store(true, Ordering::Relaxed);
                    let (job, cancel) = jobs::start(self.hub.clone(), None, &r.display_title(), r.part.total.unwrap_or(0) as f64);
                    let old = std::mem::replace(&mut l.job, job);
                    if !old.is_empty() {
                        old_jobs.push(old);
                    }
                    l.cancel = cancel;
                }
                r.state = State::Waiting;
                r.progress = None;
                r.done = 0;
                r.status_text = None;
            }
            self.save(&mut inner);
        }
        for j in child_jobs.into_iter().chain(old_jobs) {
            let _ = jobs::cancel(&j, None);
        }
    }

    /// Ends running `Page` downloads whose downloader is gone, or whose page has been silent for long with no program of its own running.
    fn end_lost_pages(self: &Arc<Self>) {
        let contrib = self.ctx.contrib.read().clone();
        let lost: Vec<(String, String, String, Option<String>)> = {
            let inner = self.inner.lock();
            let running = inner.records.iter().filter(|r| r.state == State::Running);
            running
                .filter_map(|r| {
                    let d = r.downloader.as_ref().filter(|d| d.kind == RunnerKind::Page)?;
                    let live = inner.live.get(&r.id)?;
                    let why = if !contrib.downloaders.iter().any(|(p, x)| *p == d.plugin && x.id == d.id && x.page.is_some()) {
                        format!("{} is no longer active", d.title)
                    } else if live.heard.elapsed() > PAGE_SILENT && !live.child_job.as_deref().is_some_and(jobs::is_running) {
                        format!("{} stopped answering", d.title)
                    } else {
                        return None;
                    };
                    Some((r.id.clone(), r.url.clone(), why, live.child_job.clone()))
                })
                .collect()
        };
        for (id, url, why, child) in lost {
            if let Some(j) = child {
                let _ = jobs::cancel(&j, None);
            }
            self.end_failed(&id, &url, &why);
        }
    }

    /// Fails a plugin's download, keeping what it added so far.
    fn end_failed(self: &Arc<Self>, id: &str, url: &str, why: &str) {
        let pieces = self.inner.lock().live.get(id).map(|l| l.pieces.clone()).unwrap_or_default();
        let mut piece = combine_pieces(&pieces);
        if let Some(arr) = piece["errors"].as_array_mut() {
            arr.push(json!(format!("{url}: {why}")));
        }
        self.finish(id, piece, State::Failed);
    }

    /// A claimed download whose page couldn't be opened in the window.
    pub fn page_unopened(self: &Arc<Self>, id: &str) {
        let found = self.inner.lock().records.iter().find(|r| r.id == id && r.state == State::Running).and_then(|r| Some((r.url.clone(), r.downloader.as_ref()?.title.clone())));
        if let Some((url, title)) = found {
            self.end_failed(id, &url, &format!("{title} couldn't be opened"));
        }
    }

    /// Claims waiting `Page`-backed downloads respecting concurrency limits, for the main window's hidden runner frame; `fresh` on a window's first claim.
    pub fn claim_page(self: &Arc<Self>, fresh: bool) -> Vec<Value> {
        if self.closed.load(Ordering::Relaxed) {
            return vec![];
        }
        if fresh {
            self.requeue_pages();
        }
        self.end_lost_pages();
        let contrib = self.ctx.contrib.read().clone();
        let plugins = self.ctx.plugins.read().clone();
        let cap = self.max_concurrent();
        let mut claimed = Vec::new();
        let mut missing = Vec::new();
        {
            let mut inner = self.inner.lock();
            let mut running = inner.records.iter().filter(|r| r.state == State::Running && r.save_as != "link").count();
            let ids: Vec<String> = inner.records.iter().filter(|r| r.state == State::Waiting && r.downloader.as_ref().is_some_and(|d| d.kind == RunnerKind::Page)).map(|r| r.id.clone()).collect();
            for id in ids {
                if running >= cap {
                    break;
                }
                let Some(r) = inner.records.iter().find(|r| r.id == id).cloned() else { continue };
                let Some(dref) = r.downloader.clone() else { continue };
                let Some((_, decl)) = contrib.downloaders.iter().find(|(p, d)| *p == dref.plugin && d.id == dref.id && d.page.is_some()) else {
                    missing.push((id, r.url, dref.title));
                    continue;
                };
                let key = downloader_key(&dref.plugin, &dref.id);
                let limit = decl.concurrency.unwrap_or(1).clamp(1, cap);
                let used = inner.downloader_active.get(&key).copied().unwrap_or(0);
                if used >= limit {
                    continue;
                }
                running += 1;
                *inner.downloader_active.entry(key).or_insert(0) += 1;
                let may_cookies = plugins.iter().any(|p| p.manifest.id == dref.plugin && p.active() && p.has("cookies"));
                let has_cookies = may_cookies && inner.live.get(&id).is_some_and(Live::has_cookies);
                if let Some(rec) = inner.records.iter_mut().find(|x| x.id == id) {
                    rec.state = State::Running;
                }
                if let Some(l) = inner.live.get_mut(&id) {
                    l.heard = Instant::now();
                }
                claimed.push(json!({
                    "id": r.id,
                    "plugin": dref.plugin,
                    "handler": dref.id,
                    "page": decl.page,
                    "url": r.url,
                    "referer": r.referer,
                    "name": r.name,
                    "hasCookies": has_cookies,
                    "expanded": r.expanded,
                    "probe": r.probe,
                    "place": r.place,
                }));
            }
            if !claimed.is_empty() {
                self.save(&mut inner);
            }
        }
        for (id, url, title) in missing {
            self.finish(&id, failed_piece(&url, &format!("{title} is no longer active")), State::Failed);
        }
        if !claimed.is_empty() {
            self.emit_now();
        }
        claimed
    }

    /// Formats the in-memory cookies for a running download as Netscape `cookies.txt`, verifying plugin ownership.
    pub fn cookies_for_plugin(&self, id: &str, plugin: &str) -> Result<Option<String>, String> {
        let inner = self.inner.lock();
        let Some(r) = inner.records.iter().find(|r| r.id == id) else { return Err(format!("No download {id}")) };
        if r.downloader.as_ref().map(|d| d.plugin.as_str()) != Some(plugin) {
            return Err("That download belongs to another plugin".into());
        }
        if r.state != State::Running {
            return Err("That download is no longer running".into());
        }
        let Some(live) = inner.live.get(id) else { return Ok(None) };
        Ok(format_netscape_cookies(&r.url, live.cookie_jar.as_deref(), live.cookies.as_deref()))
    }

    /// Updates progress, resolved title, status text, preview thumbnail or bound `process.run` child job for a running plugin download.
    #[allow(clippy::too_many_arguments)]
    pub fn plugin_progress(self: &Arc<Self>, id: &str, plugin: &str, done: Option<f64>, total: Option<f64>, text: Option<&str>, title: Option<&str>, child_job: Option<&str>, thumbnail: Option<&str>) -> Result<bool, String> {
        let mut job_update = None;
        let cancelled = {
            let mut inner = self.inner.lock();
            let Inner { records, live, .. } = &mut *inner;
            let Some(r) = records.iter_mut().find(|r| r.id == id) else { return Err(format!("No download {id}")) };
            if r.downloader.as_ref().map(|d| d.plugin.as_str()) != Some(plugin) {
                return Err("That download belongs to another plugin".into());
            }
            if r.state == State::Cancelled || live.get(id).is_some_and(|l| l.cancel.load(Ordering::Relaxed)) {
                return Ok(true);
            }
            if r.state != State::Running {
                return Ok(false);
            }
            if let Some(d) = done {
                r.done = d.max(0.0) as u64;
            }
            if let Some(t) = total {
                r.total = (t > 0.0).then_some(t as u64);
            }
            if let (Some(d), Some(t)) = (done, total) {
                if t > 0.0 {
                    r.progress = Some((d / t).clamp(0.0, 1.0));
                }
            } else if let Some(t) = r.total.filter(|t| *t > 0) {
                r.progress = Some((r.done as f64 / t as f64).clamp(0.0, 1.0));
            }
            if let Some(t) = text {
                r.status_text = (!t.trim().is_empty()).then(|| t.chars().take(240).collect());
            }
            if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
                r.title = Some(t.chars().take(240).collect());
            }
            if let Some(entry) = live.get_mut(id) {
                entry.heard = Instant::now();
                if let Some(cj) = child_job {
                    if jobs::get(cj, Some(plugin)).is_ok() {
                        entry.child_job = Some(cj.to_string());
                        if !entry.runs.iter().any(|x| x == cj) {
                            entry.runs.push(cj.to_string());
                        }
                    }
                }
                job_update = Some((entry.job.clone(), done, total, r.status_text.clone()));
            }
            false
        };
        if let Some(thumb) = thumbnail.map(str::trim).filter(|t| !t.is_empty()) {
            self.queue_preview_thumb(id, thumb);
        }
        if let Some((job, d, t, text)) = job_update {
            let _ = jobs::progress(&job, None, d, t, text.as_deref());
        }
        self.emit_throttled();
        Ok(cancelled)
    }

    fn queue_preview_thumb(self: &Arc<Self>, id: &str, url: &str) {
        if crate::core::import::links::check_web_url(url).is_err() {
            return;
        }
        let spawn = {
            let mut inner = self.inner.lock();
            if inner.preview_urls.get(id).is_some_and(|u| u == url) {
                return;
            }
            inner.preview_urls.insert(id.to_string(), url.to_string());
            inner.thumb_queue.push_back((id.to_string(), url.to_string()));
            if inner.thumb_workers < 4 {
                inner.thumb_workers += 1;
                true
            } else {
                false
            }
        };
        if spawn {
            let q = self.clone();
            let _ = std::thread::Builder::new().name("dl-thumb".into()).spawn(move || q.run_thumb_worker());
        }
    }

    fn run_thumb_worker(&self) {
        let agent = crate::core::system::net::download_agent();
        loop {
            let next = {
                let mut inner = self.inner.lock();
                if self.closed.load(Ordering::Relaxed) {
                    inner.thumb_workers = inner.thumb_workers.saturating_sub(1);
                    return;
                }
                match inner.thumb_queue.pop_front() {
                    Some(item) => item,
                    None => {
                        inner.thumb_workers = inner.thumb_workers.saturating_sub(1);
                        return;
                    }
                }
            };
            let (id, url) = next;
            if let Some(data_url) = fetch_preview_data_url(&agent, &url) {
                let (updated, drained) = {
                    let mut inner = self.inner.lock();
                    let u = if inner.records.iter().any(|r| r.id == id) {
                        inner.preview_count += 1;
                        let n = inner.preview_count;
                        inner.previews.insert(id, (n, data_url));
                        true
                    } else {
                        false
                    };
                    (u, inner.thumb_queue.is_empty())
                };
                if updated {
                    if drained {
                        self.emit_now();
                    } else {
                        self.emit_throttled();
                    }
                }
            }
        }
    }

    /// Replaces a running playlist or multi-item post container record with individual queue records inheriting destination and cookies.
    pub fn plugin_expand(self: &Arc<Self>, id: &str, plugin: &str, entries: Vec<ExpandEntry>, ready: bool) -> Result<Vec<String>, String> {
        if entries.is_empty() || entries.len() > 500 {
            return Err("`entries` must contain between 1 and 500 items".into());
        }
        for e in &entries {
            crate::core::import::links::check_web_url(&e.url)?;
        }
        let mut created_ids = Vec::with_capacity(entries.len());
        let mut thumbs: Vec<(String, String)> = Vec::new();
        let (parent_job, parent_batch) = {
            let mut inner = self.inner.lock();
            let Some(pos) = inner.records.iter().position(|r| r.id == id) else { return Err(format!("No download {id}")) };
            if inner.records[pos].downloader.as_ref().map(|d| d.plugin.as_str()) != Some(plugin) {
                return Err("That download belongs to another plugin".into());
            }
            if inner.records[pos].state != State::Running {
                return Err("That download is no longer running".into());
            }
            if inner.records[pos].expanded {
                return Err("That download is an entry of an expanded one already".into());
            }
            let parent = inner.records.remove(pos);
            let parent_live = inner.live.remove(id);
            inner.previews.remove(id);
            inner.preview_urls.remove(id);
            if let Some(d) = &parent.downloader {
                let key = downloader_key(&d.plugin, &d.id);
                if let Some(n) = inner.downloader_active.get_mut(&key) {
                    *n = n.saturating_sub(1);
                    if *n == 0 {
                        inner.downloader_active.remove(&key);
                    }
                }
            }
            let cookies = parent_live.as_ref().and_then(|l| l.cookies.clone());
            let cookie_jar = parent_live.as_ref().and_then(|l| l.cookie_jar.clone());
            let user_agent = parent_live.as_ref().and_then(|l| l.user_agent.clone());
            let base_ts = now_ms();
            for (idx, e) in entries.into_iter().enumerate() {
                let child_id = format!("dl-{}", uuid::Uuid::new_v4().simple());
                // the plain header was made for the parent's host
                let cookies = cookies.clone().filter(|_| host_of(&e.url) == host_of(&parent.url));
                let title = e.title.map(|s| s.trim().chars().take(240).collect::<String>()).filter(|s| !s.is_empty());
                let name = e.name.map(|s| s.trim().chars().take(240).collect::<String>()).filter(|s| !s.is_empty());
                let status_text = e.status_text.map(|s| s.trim().chars().take(240).collect::<String>()).filter(|s| !s.is_empty());
                let child = Record {
                    id: child_id.clone(),
                    url: e.url,
                    alternates: Vec::new(),
                    place: parent.place.clone(),
                    name,
                    referer: e.referer.or_else(|| parent.referer.clone()),
                    save_as: parent.save_as.clone(),
                    on_duplicate: parent.on_duplicate.clone(),
                    how: parent.how.clone(),
                    state: if ready { State::Ready } else { State::Waiting },
                    part: Partial::default(),
                    tries: 0,
                    error: None,
                    // Reverse offset keeps the first playlist entry at the top when sorted newest-first.
                    added: base_ts.saturating_sub(idx as i64),
                    ended: None,
                    file: format!("{child_id}.part"),
                    from: None,
                    request_id: parent.request_id.clone(),
                    request_key: parent.request_key.clone(),
                    answer: None,
                    notify: parent.notify,
                    downloader: parent.downloader.clone(),
                    title,
                    status_text,
                    done: 0,
                    total: e.total,
                    progress: None,
                    items: Vec::new(),
                    log: None,
                    expanded: true,
                    probe: false,
                };
                if let Some(t) = e.thumbnail.filter(|t| !t.trim().is_empty()) {
                    thumbs.push((child_id.clone(), t));
                }
                if ready {
                    // Keep in-memory cookies for when the user starts downloading, without opening active status jobs yet.
                    inner.live.insert(child_id.clone(), Live { cookies, cookie_jar: cookie_jar.clone(), user_agent: user_agent.clone(), thumbnail: None, batch: None, job: String::new(), child_job: None, runs: Vec::new(), cancel: Arc::new(AtomicBool::new(false)), pieces: Vec::new(), heard: Instant::now() });
                } else {
                    let (job, cancel) = jobs::start(self.hub.clone(), None, &child.display_title(), 0.0);
                    let _ = jobs::progress(&job, None, None, None, Some(&host_key(&child.url)));
                    // the call that queued the parent is answered once its entries ended too
                    let batch = parent_live.as_ref().and_then(|l| l.batch.as_ref()).map(|(b, _)| {
                        let mut slots = b.lock();
                        slots.pieces.push(None);
                        slots.records.push(child_id.clone());
                        (b.clone(), slots.pieces.len() - 1)
                    });
                    inner.live.insert(child_id.clone(), Live { cookies, cookie_jar: cookie_jar.clone(), user_agent: user_agent.clone(), thumbnail: None, batch, job, child_job: None, runs: Vec::new(), cancel, pieces: Vec::new(), heard: Instant::now() });
                }
                inner.records.push(child);
                created_ids.push(child_id);
            }
            self.save(&mut inner);
            if let Some(l) = &parent_live {
                crate::core::api::operations::jobs::empty_runs(l.runs.clone(), false);
            }
            (parent_live.as_ref().map(|l| l.job.clone()), parent_live.and_then(|l| l.batch))
        };
        if let Some(job) = parent_job {
            let _ = jobs::finish(&job, None, Some(json!({"expanded": created_ids.len()})), None);
        }
        if let Some((b, i)) = parent_batch {
            let piece = json!({"ids": [], "names": [], "errors": [], "duplicates": [], "folder": null, "expanded": created_ids.len()});
            let ready = {
                let mut b = b.lock();
                b.pieces[i] = Some(piece);
                if b.pieces.iter().all(Option::is_some) {
                    let pieces: Vec<Value> = b.pieces.iter().flatten().cloned().collect();
                    Some((b.answer.take(), pieces))
                } else {
                    None
                }
            };
            if let Some((Some(a), pieces)) = ready {
                a(merge(&pieces));
            }
        }
        for (cid, t) in thumbs {
            self.queue_preview_thumb(&cid, &t);
        }
        self.emit_now();
        self.pump();
        Ok(created_ids)
    }

    /// Small UTF-8 HTTP GET for downloader plugins, enforcing `manifest.network` on every hop and keeping auth/cookies on the initial host only.
    pub fn plugin_http_request(&self, id: &str, plugin: &str, url: &str, headers: &HashMap<String, String>, use_cookies: bool, allowed_hosts: &[String]) -> Result<Value, String> {
        let (cookie_hdr, ua, cancel) = {
            let inner = self.inner.lock();
            let Some(r) = inner.records.iter().find(|r| r.id == id) else { return Err(format!("No download {id}")) };
            if r.downloader.as_ref().map(|d| d.plugin.as_str()) != Some(plugin) {
                return Err("That download belongs to another plugin".into());
            }
            if r.state != State::Running {
                return Err("That download is no longer running".into());
            }
            let live = inner.live.get(id);
            let ck = if use_cookies {
                live.and_then(|l| cookie_header_for_url(url, &r.url, l.cookie_jar.as_deref(), l.cookies.as_deref()))
            } else {
                None
            };
            (ck, live.and_then(|l| l.user_agent.clone()), live.map(|l| l.cancel.clone()).unwrap_or_else(|| Arc::new(AtomicBool::new(false))))
        };
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let agent = crate::core::system::net::download_agent();
        let (resp, final_url) = open_plugin_http(&agent, url, headers, cookie_hdr.as_deref(), ua.as_deref(), allowed_hosts, true, false, None).map_err(|f| f.words())?;
        let status = resp.status();
        let content_type = resp.header("content-type").unwrap_or("").to_string();
        let mut buf = Vec::new();
        resp.into_reader().take((2 << 20) + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        if buf.len() > 2 << 20 {
            return Err("Response exceeded 2 MB limit".into());
        }
        let body = String::from_utf8_lossy(&buf).into_owned();
        let parsed = serde_json::from_str::<Value>(&body).ok();
        Ok(json!({ "status": status, "url": final_url, "contentType": content_type, "body": body, "json": parsed }))
    }

    /// Streams a file (plus optional preview/metadata companions) directly to disk in Rust with live progress and cancellation, then imports and groups them.
    pub fn plugin_fetch_file(self: &Arc<Self>, id: &str, plugin: &str, req: PluginFetch, allowed_hosts: &[String]) -> Result<Value, String> {
        let (rec, cookie_hdr, ua, job, cancel) = {
            let inner = self.inner.lock();
            let Some(r) = inner.records.iter().find(|r| r.id == id) else { return Err(format!("No download {id}")) };
            if r.downloader.as_ref().map(|d| d.plugin.as_str()) != Some(plugin) {
                return Err("That download belongs to another plugin".into());
            }
            if r.state != State::Running {
                return Err("That download is no longer running".into());
            }
            let live = inner.live.get(id);
            let ck = if req.use_cookies {
                live.and_then(|l| cookie_header_for_url(&req.url, &r.url, l.cookie_jar.as_deref(), l.cookies.as_deref()))
            } else {
                None
            };
            (
                r.clone(),
                ck,
                live.and_then(|l| l.user_agent.clone()),
                live.map(|l| l.job.clone()).unwrap_or_default(),
                live.map(|l| l.cancel.clone()).unwrap_or_else(|| Arc::new(AtomicBool::new(false))),
            )
        };
        for c in &req.companions {
            validate_companion_spec(c)?;
        }
        // one download may fetch several files at once
        let work_dir = self.dir.join(format!("{}-{}", rec.id, uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&work_dir).map_err(|e| format!("Couldn't prepare download folder: {e}"))?;
        let _scratch = Scratch(work_dir.clone());
        let agent = crate::core::system::net::download_agent();
        let (resp, final_url) = open_plugin_http(&agent, &req.url, &req.headers, cookie_hdr.as_deref(), ua.as_deref(), allowed_hosts, false, false, None).map_err(|f| f.words())?;
        let status = resp.status();
        if !(200..300).contains(&status) {
            return Err(Failed::Status(status).words());
        }
        let total: Option<u64> = resp.header("content-length").and_then(|l| l.trim().parse().ok());
        if let Some(t) = total {
            room(&work_dir, t).map_err(|f| f.words())?;
        }
        let ctype = resp.header("content-type").unwrap_or("").to_string();
        let disposition = resp.header("content-disposition").and_then(crate::core::import::links::disposition_name);
        let fallback_name = crate::core::import::links::file_name(&final_url, disposition, &ctype);
        let chosen_name = req.filename.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(crate::core::import::sanitize_name).unwrap_or_else(|| crate::core::import::sanitize_name(&fallback_name));
        let primary_path = work_dir.join(&chosen_name);
        let mut out = std::fs::File::create(&primary_path).map_err(|e| e.to_string())?;
        let mut reader = resp.into_reader();
        let mut buf = vec![0u8; 64 << 10];
        let mut received = 0u64;
        let mut since_room = 0u64;
        let started = Instant::now();
        let mut last = Instant::now() - PROGRESS_EVERY;
        loop {
            if cancel.load(Ordering::Relaxed) || self.closed.load(Ordering::Relaxed) {
                return Err(Failed::Cancelled.words());
            }
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => return Err(Failed::Net(e.to_string()).words()),
            };
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            received += n as u64;
            since_room += n as u64;
            if since_room >= ROOM_EVERY {
                since_room = 0;
                room(&work_dir, 0).map_err(|f| f.words())?;
            }
            if last.elapsed() >= PROGRESS_EVERY || total == Some(received) {
                last = Instant::now();
                let secs = started.elapsed().as_secs_f64().max(0.05);
                let rate = format_rate(received as f64 / secs);
                let status_line = match total {
                    Some(t) if t > 0 => format!("{} / {} · {rate}", format_bytes(received), format_bytes(t)),
                    _ => format!("{} · {rate}", format_bytes(received)),
                };
                {
                    let mut inner = self.inner.lock();
                    if let Some(r) = inner.records.iter_mut().find(|r| r.id == id) {
                        r.done = received;
                        r.total = total;
                        r.progress = total.filter(|t| *t > 0).map(|t| (received as f64 / t as f64).clamp(0.0, 1.0));
                        r.status_text = Some(status_line.clone());
                    }
                    if let Some(l) = inner.live.get_mut(id) {
                        l.heard = Instant::now();
                    }
                }
                if !job.is_empty() {
                    let _ = jobs::progress(&job, None, Some(received as f64), total.map(|t| t as f64), Some(&status_line));
                }
                self.emit_throttled();
            }
        }
        out.flush().map_err(|e| e.to_string())?;
        drop(out);
        if total.is_some_and(|t| t != received) {
            return Err("Connection lost".into());
        }
        // Stage optional companion files (preview cover, LoRA Manager `.metadata.json`, etc.).
        let mut prepared = Vec::new();
        for (idx, comp) in req.companions.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) || self.closed.load(Ordering::Relaxed) {
                return Err(Failed::Cancelled.words());
            }
            let staged = work_dir.join(format!("companion-{idx}{}", comp.suffix));
            let ok = if let Some(text) = comp.text {
                text.len() <= (4 << 20) && std::fs::write(&staged, text.as_bytes()).is_ok()
            } else if let Some(comp_url) = comp.url {
                let comp_ck = if req.use_cookies {
                    self.inner.lock().live.get(id).and_then(|l| cookie_header_for_url(&comp_url, &rec.url, l.cookie_jar.as_deref(), l.cookies.as_deref()))
                } else {
                    None
                };
                let comp_headers: HashMap<String, String> = if host_of(&comp_url) == host_of(&req.url) {
                    req.headers.clone()
                } else {
                    req.headers.iter().filter(|(k, _)| goes_anywhere(&k.trim().to_ascii_lowercase())).map(|(k, v)| (k.clone(), v.clone())).collect()
                };
                match open_plugin_http(&agent, &comp_url, &comp_headers, comp_ck.as_deref(), ua.as_deref(), allowed_hosts, false, false, None) {
                    Ok((cresp, _)) if (200..300).contains(&cresp.status()) => {
                        let mut cbytes = Vec::new();
                        cresp.into_reader().take((64 << 20) + 1).read_to_end(&mut cbytes).is_ok() && cbytes.len() <= (64 << 20) && std::fs::write(&staged, &cbytes).is_ok()
                    }
                    _ => false,
                }
            } else {
                false
            };
            if ok {
                prepared.push(PreparedCompanion { path: staged, role: comp.role, suffix: comp.suffix, cover: comp.cover });
            }
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let plugin_owned = plugin.to_string();
        let meta = req.meta;
        let q = self.clone();
        self.post.job(move |db, ctx| {
            if !q.still_running(&rec.id) {
                return Ok(Changed::default());
            }
            let (piece, changed) = crate::core::api::operations::item_adds::import_download_file(db, ctx, &rec, &primary_path, meta, prepared, &plugin_owned);
            let _ = tx.send(piece);
            Ok(changed)
        });
        let piece = self.imported(id, &rx)?;
        self.post.kick_thumbs();
        {
            let mut inner = self.inner.lock();
            if let Some(r) = inner.records.iter_mut().find(|r| r.id == id) {
                if let Some(arr) = piece["ids"].as_array() {
                    for u in arr.iter().filter_map(|v| v.as_str()) {
                        if !r.items.iter().any(|x| x == u) {
                            r.items.push(u.to_string());
                        }
                    }
                }
            }
            if let Some(live) = inner.live.get_mut(id) {
                live.heard = Instant::now();
                live.pieces.push(piece.clone());
            }
            self.save(&mut inner);
        }
        self.emit_now();
        Ok(piece)
    }

    fn still_running(&self, id: &str) -> bool {
        self.inner.lock().records.iter().any(|r| r.id == id && r.state == State::Running)
    }

    /// Waits for the library's job to take a download's file, however long a scan holds it back, while the download runs.
    fn imported(&self, id: &str, rx: &crossbeam_channel::Receiver<Value>) -> Result<Value, String> {
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(piece) => return Ok(piece),
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Err(Failed::Cancelled.words()),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    if self.closed.load(Ordering::Relaxed) || !self.still_running(id) {
                        return Err(Failed::Cancelled.words());
                    }
                    if let Some(l) = self.inner.lock().live.get_mut(id) {
                        l.heard = Instant::now();
                    }
                }
            }
        }
    }

    /// Imports one file produced by a running downloader plugin, merging its optional metadata with the download's destination and grouping its companions onto it.
    pub fn import_plugin_file(self: &Arc<Self>, id: &str, plugin: &str, path: PathBuf, meta: FileMeta, companions: Vec<PreparedCompanion>) -> Result<Value, String> {
        for c in &companions {
            validate_companion(&c.role, &c.suffix)?;
        }
        let rec = {
            let inner = self.inner.lock();
            let Some(r) = inner.records.iter().find(|r| r.id == id) else { return Err(format!("No download {id}")) };
            if r.downloader.as_ref().map(|d| d.plugin.as_str()) != Some(plugin) {
                return Err("That download belongs to another plugin".into());
            }
            if r.state != State::Running {
                return Err("That download is no longer running".into());
            }
            r.clone()
        };
        if !path.is_file() {
            return Err("Produced file does not exist".into());
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let plugin_owned = plugin.to_string();
        let q = self.clone();
        self.post.job(move |db, ctx| {
            if !q.still_running(&rec.id) {
                return Ok(Changed::default());
            }
            let (piece, changed) = crate::core::api::operations::item_adds::import_download_file(db, ctx, &rec, &path, meta, companions, &plugin_owned);
            let _ = tx.send(piece);
            Ok(changed)
        });
        let piece = self.imported(id, &rx)?;
        self.post.kick_thumbs();
        {
            let mut inner = self.inner.lock();
            if let Some(r) = inner.records.iter_mut().find(|r| r.id == id) {
                if let Some(arr) = piece["ids"].as_array() {
                    for u in arr.iter().filter_map(|v| v.as_str()) {
                        if !r.items.iter().any(|x| x == u) {
                            r.items.push(u.to_string());
                        }
                    }
                }
            }
            if let Some(live) = inner.live.get_mut(id) {
                live.heard = Instant::now();
                live.pieces.push(piece.clone());
            }
            self.save(&mut inner);
        }
        self.emit_now();
        Ok(piece)
    }

    /// Ends a `Page`-backed plugin download as done, failed, or parked in `State::Ready` after a metadata probe.
    pub fn plugin_finish(self: &Arc<Self>, id: &str, plugin: &str, error: Option<String>, log: Option<String>, ready: bool) -> Result<(), String> {
        if ready && error.as_deref().is_none_or(|e| e.trim().is_empty()) {
            let mut job_to_end = None;
            let mut batch_to_end = None;
            {
                let mut inner = self.inner.lock();
                let Inner { records, live, downloader_active, .. } = &mut *inner;
                let Some(r) = records.iter_mut().find(|r| r.id == id) else { return Err(format!("No download {id}")) };
                if r.downloader.as_ref().map(|d| d.plugin.as_str()) != Some(plugin) {
                    return Err("That download belongs to another plugin".into());
                }
                if r.state != State::Running {
                    return Ok(());
                }
                if let Some(d) = &r.downloader {
                    let key = downloader_key(&d.plugin, &d.id);
                    if let Some(n) = downloader_active.get_mut(&key) {
                        *n = n.saturating_sub(1);
                        if *n == 0 {
                            downloader_active.remove(&key);
                        }
                    }
                }
                r.state = State::Ready;
                r.probe = false;
                r.progress = None;
                r.done = 0;
                if let Some(l) = live.get_mut(id) {
                    if !l.job.is_empty() {
                        job_to_end = Some(std::mem::take(&mut l.job));
                    }
                    l.child_job = None;
                    batch_to_end = l.batch.take();
                }
                self.save(&mut inner);
            }
            if let Some(job) = job_to_end {
                let _ = jobs::finish(&job, None, Some(json!({"ready": true})), None);
            }
            if let Some((b, i)) = batch_to_end {
                let piece = json!({"ids": [], "names": [], "errors": [], "duplicates": [], "folder": null, "ready": true});
                let ready_batch = {
                    let mut b = b.lock();
                    b.pieces[i] = Some(piece);
                    if b.pieces.iter().all(Option::is_some) {
                        let pieces: Vec<Value> = b.pieces.iter().flatten().cloned().collect();
                        Some((b.answer.take(), pieces))
                    } else {
                        None
                    }
                };
                if let Some((Some(a), pieces)) = ready_batch {
                    a(merge(&pieces));
                }
            }
            self.emit_now();
            self.pump();
            return Ok(());
        }
        let (url, pieces) = {
            let mut inner = self.inner.lock();
            let Inner { records, live, .. } = &mut *inner;
            let Some(r) = records.iter_mut().find(|r| r.id == id) else { return Err(format!("No download {id}")) };
            if r.downloader.as_ref().map(|d| d.plugin.as_str()) != Some(plugin) {
                return Err("That download belongs to another plugin".into());
            }
            if r.state != State::Running {
                return Ok(());
            }
            if let Some(l) = log.filter(|s| !s.trim().is_empty()) {
                let mut buf = r.log.take().unwrap_or_default();
                append_log(&mut buf, &l);
                r.log = Some(buf);
            }
            let pieces = live.get(id).map(|l| l.pieces.clone()).unwrap_or_default();
            (r.url.clone(), pieces)
        };
        let (piece, state) = match error.filter(|e| !e.trim().is_empty()) {
            Some(e) => {
                let mut combined = combine_pieces(&pieces);
                if let Some(arr) = combined["errors"].as_array_mut() {
                    arr.push(json!(format!("{url}: {e}")));
                }
                (combined, State::Failed)
            }
            None => (combine_pieces(&pieces), State::Done),
        };
        self.finish(id, piece, state);
        Ok(())
    }

    /// Starts staged `State::Ready` records (all when `ids` is empty), preserving fetched titles, thumbnails and in-memory cookies.
    pub fn start_ready(self: &Arc<Self>, ids: &[String]) -> usize {
        let mut count = 0usize;
        {
            let mut inner = self.inner.lock();
            let Inner { records, live, .. } = &mut *inner;
            for r in records.iter_mut() {
                if r.state != State::Ready || (!ids.is_empty() && !ids.contains(&r.id)) {
                    continue;
                }
                r.state = State::Waiting;
                r.probe = false;
                r.error = None;
                r.log = None;
                r.status_text = None;
                r.progress = None;
                r.done = 0;
                let (job, cancel) = jobs::start(self.hub.clone(), None, &r.display_title(), r.total.unwrap_or(0) as f64);
                let _ = jobs::progress(&job, None, None, None, Some(&host_key(&r.url)));
                if let Some(existing) = live.get_mut(&r.id) {
                    existing.job = job;
                    existing.cancel = cancel;
                    existing.child_job = None;
                    existing.pieces.clear();
                } else {
                    live.insert(r.id.clone(), Live { cookies: None, cookie_jar: None, user_agent: None, thumbnail: None, batch: None, job, child_job: None, runs: Vec::new(), cancel, pieces: Vec::new(), heard: Instant::now() });
                }
                count += 1;
            }
            if count > 0 {
                self.save(&mut inner);
            }
        }
        if count > 0 {
            self.emit_now();
            self.pump();
        }
        count
    }

    /// Cancels the download a job stands for, as cancelling it in the Downloads window does.
    pub fn cancel_job(self: &Arc<Self>, job: &str) {
        let id = self.inner.lock().live.iter().find(|(_, l)| l.job == job).map(|(id, _)| id.clone());
        if let Some(id) = id {
            self.cancel(&[id], false);
        }
    }

    /// Cancels selected (or all open) downloads; the window tells the frames of running `Page` downloads.
    pub fn cancel(self: &Arc<Self>, ids: &[String], all: bool) {
        let mut to_finish = Vec::new();
        let mut notify_pages = Vec::new();
        let mut jobs_to_cancel = Vec::new();
        {
            let inner = self.inner.lock();
            for r in &inner.records {
                if !r.open() || (!all && !ids.contains(&r.id)) {
                    continue;
                }
                if let Some(live) = inner.live.get(&r.id) {
                    live.cancel.store(true, Ordering::Relaxed);
                    jobs_to_cancel.push(live.job.clone());
                    if let Some(cj) = &live.child_job {
                        jobs_to_cancel.push(cj.clone());
                    }
                }
                if r.state == State::Waiting {
                    to_finish.push((r.id.clone(), r.url.clone()));
                } else if r.state == State::Running {
                    if let Some(d) = &r.downloader {
                        if d.kind == RunnerKind::Page {
                            if let Some(page) = &d.page {
                                notify_pages.push(json!({"id": r.id, "plugin": d.plugin, "page": page}));
                            }
                            to_finish.push((r.id.clone(), r.url.clone()));
                        }
                    }
                }
            }
        }
        for j in jobs_to_cancel {
            let _ = jobs::cancel(&j, None);
        }
        for (id, url) in to_finish {
            let _ = std::fs::remove_dir_all(self.dir.join(&id));
            let _ = std::fs::remove_file(self.dir.join(format!("{id}.part")));
            let mut piece = failed_piece(&url, &Failed::Cancelled.words());
            piece["cancelled"] = json!(true);
            self.finish(&id, piece, State::Cancelled);
        }
        if !notify_pages.is_empty() {
            self.ctx.send(LibEvent::DownloadCancel(notify_pages));
        }
        self.emit_now();
    }

    /// Re-queues failed or cancelled downloads, re-matching active enabled downloaders unless the record was saved as a plain link.
    pub fn retry(self: &Arc<Self>, ids: &[String], disabled: &[String]) -> usize {
        let contrib = self.ctx.contrib.read().clone();
        let mut count = 0usize;
        {
            let mut inner = self.inner.lock();
            let Inner { records, live, .. } = &mut *inner;
            for r in records.iter_mut() {
                if !matches!(r.state, State::Failed | State::Cancelled) || (!ids.is_empty() && !ids.contains(&r.id)) {
                    continue;
                }
                if let Some(existing) = &r.downloader {
                    let key = downloader_key(&existing.plugin, &existing.id);
                    let kept = (!disabled.contains(&key))
                        .then(|| contrib.downloaders.iter().find(|(p, d)| *p == existing.plugin && d.id == existing.id))
                        .flatten();
                    r.downloader = kept.or_else(|| contrib.downloader_for(&r.url, None, disabled)).map(|(p, d)| DownloaderRef {
                        plugin: p.clone(),
                        id: d.id.clone(),
                        title: d.title.clone(),
                        kind: if d.page.is_some() { RunnerKind::Page } else { RunnerKind::Program },
                        page: d.page.clone(),
                    });
                } else if r.save_as != "link" && r.save_as != "file" {
                    r.downloader = contrib.downloader_for(&r.url, None, disabled).map(|(p, d)| DownloaderRef {
                        plugin: p.clone(),
                        id: d.id.clone(),
                        title: d.title.clone(),
                        kind: if d.page.is_some() { RunnerKind::Page } else { RunnerKind::Program },
                        page: d.page.clone(),
                    });
                }
                r.state = State::Waiting;
                r.error = None;
                r.log = None;
                r.status_text = None;
                r.progress = None;
                r.done = 0;
                r.total = None;
                r.tries = 0;
                r.ended = None;
                r.answer = None;
                let (job, cancel) = jobs::start(self.hub.clone(), None, &r.display_title(), 0.0);
                live.insert(r.id.clone(), Live { cookies: None, cookie_jar: None, user_agent: None, thumbnail: None, batch: None, job, child_job: None, runs: Vec::new(), cancel, pieces: Vec::new(), heard: Instant::now() });
                count += 1;
            }
            if count > 0 {
                self.save(&mut inner);
            }
        }
        if count > 0 {
            self.emit_now();
            self.pump();
        }
        count
    }

    /// Removes non-active records by id and cleans up any scratch files.
    pub fn remove(&self, ids: &[String]) -> usize {
        let mut removed = Vec::new();
        {
            let mut inner = self.inner.lock();
            inner.records.retain(|r| {
                if !r.open() && ids.contains(&r.id) {
                    removed.push((r.id.clone(), r.file.clone()));
                    false
                } else {
                    true
                }
            });
            for (id, _) in &removed {
                inner.live.remove(id);
            }
            if !removed.is_empty() {
                self.save(&mut inner);
            }
        }
        for (id, file) in &removed {
            let _ = std::fs::remove_dir_all(self.dir.join(id));
            let _ = std::fs::remove_file(self.dir.join(file));
        }
        if !removed.is_empty() {
            self.emit_now();
        }
        removed.len()
    }

    /// Bulk clears non-active records (`finished`, `failed`, `ready`, or `all` which keeps staged `ready` items).
    pub fn clear(&self, scope: &str) -> usize {
        let mut removed = Vec::new();
        {
            let mut inner = self.inner.lock();
            inner.records.retain(|r| {
                let drop = !r.open()
                    && match scope {
                        "finished" => r.state == State::Done,
                        "failed" => matches!(r.state, State::Failed | State::Cancelled),
                        "ready" => r.state == State::Ready,
                        _ => matches!(r.state, State::Done | State::Failed | State::Cancelled),
                    };
                if drop {
                    removed.push((r.id.clone(), r.file.clone()));
                }
                !drop
            });
            for (id, _) in &removed {
                inner.live.remove(id);
            }
            if !removed.is_empty() {
                self.save(&mut inner);
            }
        }
        for (id, file) in &removed {
            let _ = std::fs::remove_dir_all(self.dir.join(id));
            let _ = std::fs::remove_file(self.dir.join(file));
        }
        if !removed.is_empty() {
            self.emit_now();
        }
        removed.len()
    }

    /// The answer kept for a `requestId` seen before a restart: `queued` while any of its downloads runs.
    pub fn repeat(&self, request_key: &str) -> Option<Value> {
        let inner = self.inner.lock();
        let mine: Vec<&Record> = inner.records.iter().filter(|r| r.request_key.as_deref() == Some(request_key)).collect();
        if mine.is_empty() {
            return None;
        }
        let mut v = if mine.iter().any(|r| r.open()) {
            json!({"success": true, "queued": true})
        } else {
            let pieces: Vec<Value> = mine.iter().filter_map(|r| r.answer.clone()).collect();
            // an add that failed whole frees its id for a retry
            merge(&pieces).ok()?
        };
        v["repeat"] = json!(true);
        Some(v)
    }

    /// Sends finished downloads again, without the cookies they had; `keep` adds them even when the library holds the same file.
    pub fn again(self: &Arc<Self>, ids: &[String], keep: bool) -> usize {
        let news: Vec<New> = {
            let inner = self.inner.lock();
            inner
                .records
                .iter()
                .filter(|r| ids.contains(&r.id) && !r.open())
                .map(|r| New {
                    ask: Ask { url: r.url.clone(), referer: r.referer.clone(), cookies: None, cookie_jar: None, user_agent: None },
                    alternates: r.alternates.clone(),
                    place: r.place.clone(),
                    name: r.name.clone(),
                    save_as: if r.save_as == "link" { "link" } else if r.save_as == "file" { "file" } else { "auto" },
                    on_duplicate: if keep { "keep".into() } else { r.on_duplicate.clone() },
                    how: if r.how == "window" { "window" } else { "api" },
                    request_id: None,
                    request_key: None,
                    notify: true,
                    downloader: r.downloader.clone(),
                    probe: false,
                    thumbnail: None,
                })
                .collect()
        };
        let n = news.len();
        if n > 0 {
            self.add(news, None);
        }
        n
    }

    /// Downloads waiting or running that can run without a window (excludes `Page` downloaders, which wait until the library opens in a window).
    pub fn busy(&self) -> bool {
        self.inner.lock().records.iter().any(|r| r.open() && r.downloader.as_ref().is_none_or(|d| d.kind != RunnerKind::Page))
    }

    /// Stops the transfers for the library's closing; they go on when it opens again.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::Relaxed) {
            return;
        }
        let mut child_jobs = Vec::new();
        {
            let mut inner = self.inner.lock();
            for l in inner.live.values() {
                l.cancel.store(true, Ordering::Relaxed);
                let _ = jobs::finish(&l.job, None, None, Some("Paused until the library reopens".into()));
                if let Some(cj) = &l.child_job {
                    child_jobs.push(cj.clone());
                }
            }
            for r in inner.records.iter_mut().filter(|r| r.state == State::Running) {
                r.state = State::Waiting;
            }
            self.save(&mut inner);
        }
        for cj in child_jobs {
            let _ = jobs::cancel(&cj, None);
        }
    }

    /// Marks the record as importing before the library's job takes the file, so a process ending in between neither loses it nor adds it twice.
    fn import(self: &Arc<Self>, mut rec: Record, outcome: Outcome) {
        let thumb = {
            let mut inner = self.inner.lock();
            if let Some(r) = inner.records.iter_mut().find(|r| r.id == rec.id) {
                r.state = State::Importing;
                if let Outcome::File { url, name, .. } = &outcome {
                    r.from = Some(url.clone());
                    r.part.name.get_or_insert_with(|| name.clone());
                }
                rec = r.clone();
            }
            let thumb = inner.live.get_mut(&rec.id).and_then(|l| l.thumbnail.take());
            self.save(&mut inner);
            thumb
        };
        self.emit_now();
        let q = self.clone();
        self.post.job(move |db, ctx| {
            let (piece, changed) = crate::core::api::operations::item_adds::import_download(db, ctx, &rec, outcome, thumb.as_deref());
            let failed = piece["ids"].as_array().is_some_and(|a| a.is_empty()) && piece["errors"].as_array().is_some_and(|a| !a.is_empty());
            q.finish(&rec.id, piece, if failed { State::Failed } else { State::Done });
            q.post.kick_thumbs();
            Ok(changed)
        });
    }

    /// Writes the queue file whole, through a temporary file; finished records stay a day, at most 200 of them.
    fn save(&self, inner: &mut Inner) {
        let now = now_ms();
        let keep = |r: &Record| r.open() || r.state == State::Ready;
        inner.records.retain(|r| keep(r) || r.ended.is_some_and(|e| now - e < KEEP_MS));
        let mut surplus = inner.records.iter().filter(|r| !keep(r)).count().saturating_sub(KEEP_FINISHED);
        inner.records.retain(|r| {
            let drop = surplus > 0 && !keep(r);
            surplus -= drop as usize;
            !drop
        });
        let keep_ids: std::collections::HashSet<&str> = inner.records.iter().map(|r| r.id.as_str()).collect();
        inner.previews.retain(|k, _| keep_ids.contains(k.as_str()));
        inner.preview_urls.retain(|k, _| keep_ids.contains(k.as_str()));
        let persisted: Vec<&Record> = inner.records.iter().filter(|r| r.state != State::Ready).collect();
        let body = serde_json::to_vec_pretty(&json!({"library": self.library, "records": persisted})).unwrap_or_default();
        let tmp = self.file.with_extension(format!("json.{}.tmp", std::process::id()));
        let res = self.file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&tmp, &body)).and_then(|_| std::fs::rename(&tmp, &self.file));
        if let Err(e) = res {
            let _ = std::fs::remove_file(&tmp);
            logging::warn(&format!("couldn't save the downloads of {}: {e}", self.library.display()));
        }
    }

    /// Starts what may start: links at once, direct files and `Program` downloaders up to `MAX_ACTIVE`; `Page` downloaders stay waiting for `claim_page`.
    fn pump(self: &Arc<Self>) {
        if self.closed.load(Ordering::Relaxed) {
            return;
        }
        let contrib = self.ctx.contrib.read().clone();
        let cap = self.max_concurrent();
        let mut cancelled = Vec::new();
        let mut start = Vec::new();
        {
            let mut inner = self.inner.lock();
            let mut running = inner.records.iter().filter(|r| r.state == State::Running && r.save_as != "link").count();
            let ids: Vec<String> = inner.records.iter().filter(|r| r.state == State::Waiting).map(|r| r.id.clone()).collect();
            for id in ids {
                if inner.live.get(&id).is_some_and(|l| l.cancel.load(Ordering::Relaxed)) {
                    cancelled.push(id);
                    continue;
                }
                let Some(r) = inner.records.iter().find(|r| r.id == id).cloned() else { continue };
                if let Some(dref) = &r.downloader {
                    if dref.kind == RunnerKind::Page {
                        continue;
                    }
                    let key = downloader_key(&dref.plugin, &dref.id);
                    let limit = contrib.downloaders.iter().find(|(p, d)| *p == dref.plugin && d.id == dref.id).and_then(|(_, d)| d.concurrency).unwrap_or(1).clamp(1, cap);
                    let used = inner.downloader_active.get(&key).copied().unwrap_or(0);
                    if running >= cap || used >= limit {
                        continue;
                    }
                    running += 1;
                    *inner.downloader_active.entry(key).or_insert(0) += 1;
                } else {
                    let (link, host) = (r.save_as == "link", host_key(&r.url));
                    if !link && (running >= cap || inner.hosts.contains(&host)) {
                        continue;
                    }
                    if !link {
                        running += 1;
                        inner.hosts.push(host);
                    }
                }
                if let Some(rec) = inner.records.iter_mut().find(|x| x.id == id) {
                    rec.state = State::Running;
                }
                start.push(id);
            }
        }
        for id in cancelled {
            let url = self.record(&id).map(|r| r.url).unwrap_or_default();
            let mut piece = failed_piece(&url, &Failed::Cancelled.words());
            piece["cancelled"] = json!(true);
            self.finish(&id, piece, State::Cancelled);
        }
        if !start.is_empty() {
            self.emit_now();
        }
        for id in start {
            let q = self.clone();
            let _ = std::thread::Builder::new().name("download".into()).spawn(move || q.run(&id));
        }
    }

    fn run(self: &Arc<Self>, id: &str) {
        let snapshot = {
            let inner = self.inner.lock();
            inner.records.iter().find(|r| r.id == id).cloned().zip(inner.live.get(id).map(|l| (l.cookies.clone(), l.user_agent.clone(), l.job.clone(), l.cancel.clone())))
        };
        let Some((rec, (cookies, user_agent, job, cancel))) = snapshot else { return };
        if let Some(dref) = rec.downloader.clone() {
            if rec.probe {
                // External CLI programs are parked directly as Ready so Fetch never triggers a full download unexpectedly.
                let _ = self.plugin_finish(&rec.id, &dref.plugin, None, None, true);
                return;
            }
            self.run_program(rec, dref, &job, &cancel, user_agent);
            return;
        }
        if rec.probe && rec.save_as != "link" {
            self.probe_http(&rec, Ask { url: rec.url.clone(), referer: rec.referer.clone(), cookies, cookie_jar: None, user_agent }, &job, &cancel);
            return;
        }
        let outcome = if rec.save_as == "link" { Ok(Outcome::Link) } else { self.fetch(&rec, Ask { url: rec.url.clone(), referer: rec.referer.clone(), cookies, cookie_jar: None, user_agent }, &job, &cancel) };
        if self.closed.load(Ordering::Relaxed) {
            return;
        }
        match outcome {
            Err(e) => {
                let _ = std::fs::remove_file(self.dir.join(&rec.file));
                let state = if cancel.load(Ordering::Relaxed) { State::Cancelled } else { State::Failed };
                let mut piece = failed_piece(&rec.url, &e);
                if state == State::Cancelled {
                    piece["cancelled"] = json!(true);
                }
                self.finish(id, piece, state);
            }
            Ok(outcome) => self.import(self.record(id).unwrap_or(rec), outcome),
        }
    }

    /// Runs an external program downloader (`downloaders[].run`), streaming stdout JSON lines into the queue.
    fn run_program(self: &Arc<Self>, rec: Record, dref: DownloaderRef, job: &str, cancel: &AtomicBool, user_agent: Option<String>) {
        let fail = |msg: String, log: Option<String>| {
            if let Some(l) = log {
                let mut inner = self.inner.lock();
                if let Some(r) = inner.records.iter_mut().find(|r| r.id == rec.id) {
                    r.log = Some(l);
                }
            }
            let _ = std::fs::remove_dir_all(self.dir.join(&rec.id));
            self.end_failed(&rec.id, &rec.url, &msg);
        };
        let plugin = self.ctx.plugins.read().iter().find(|p| p.manifest.id == dref.plugin).cloned();
        let Some(plugin) = plugin.filter(|p| p.active() && p.has("exec")) else {
            return fail(format!("{} is no longer active or lacks exec permission", dref.title), None);
        };
        let decl = self.ctx.contrib.read().downloaders.iter().find(|(p, d)| p == &dref.plugin && d.id == dref.id && !d.run.is_empty()).map(|(_, d)| d.clone());
        let Some(decl) = decl else {
            return fail(format!("{} is no longer registered", dref.title), None);
        };
        let work_dir = self.dir.join(&rec.id);
        if let Err(e) = std::fs::create_dir_all(&work_dir) {
            return fail(format!("Couldn't prepare download folder: {e}"), None);
        }
        let canon_dir = std::fs::canonicalize(&work_dir).unwrap_or_else(|_| work_dir.clone());
        let mut _cookie_guard = RemoveOnDrop(None);
        let cookies_file = if plugin.has("cookies") {
            match self.cookies_for_plugin(&rec.id, &dref.plugin).ok().flatten() {
                Some(netscape) => {
                    // Keep the cookie jar outside `work_dir` so `file` messages cannot import it.
                    let path = self.dir.join(format!("{}.cookies.txt", rec.id));
                    if write_private_file(&path, netscape.as_bytes()).is_ok() {
                        _cookie_guard.0 = Some(path.clone());
                        Some(path.to_string_lossy().to_string())
                    } else {
                        None
                    }
                }
                None => None,
            }
        } else {
            None
        };
        let tools: serde_json::Map<String, Value> = plugin
            .manifest
            .tools
            .iter()
            .filter_map(|name| crate::core::plugins::tools::find(name).map(|p| (name.clone(), json!(p.to_string_lossy().to_string()))))
            .collect();
        let payload = json!({
            "api": 1,
            "event": "download",
            "id": rec.id,
            "handler": dref.id,
            "url": rec.url,
            "referer": rec.referer,
            "userAgent": user_agent,
            "name": rec.name,
            "dir": work_dir.to_string_lossy(),
            "cookiesFile": cookies_file,
            "place": rec.place,
            "settings": plugin_settings(&self.data_dir, &dref.plugin),
            "tools": tools,
        });
        let stdin = serde_json::to_vec(&payload).unwrap_or_default();
        let token = crate::core::api::programs::issue(&dref.plugin);
        let mut env = token.env.clone();
        env.push(("CURIO_DOWNLOAD_DIR".into(), work_dir.to_string_lossy().to_string()));
        env.push(("CURIO_JOB".into(), job.to_string()));
        let timeout = Duration::from_secs(decl.timeout.unwrap_or(7200).clamp(30, 86400));
        let mut log_buf = String::new();
        let mut reported_error: Option<String> = None;
        let mut explicit_done = false;
        let mut imported_any = false;
        let mut on_line = |pipe: crate::core::system::process::Pipe, line: &str| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return;
            }
            if pipe == crate::core::system::process::Pipe::Out && trimmed.starts_with('{') {
                if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                    match v["type"].as_str() {
                        Some("progress") => {
                            let _ = self.plugin_progress(&rec.id, &dref.plugin, v["done"].as_f64(), v["total"].as_f64(), v["text"].as_str(), v["title"].as_str(), None, v["thumbnail"].as_str());
                            return;
                        }
                        Some("file") => {
                            if let Some(raw_path) = v["path"].as_str() {
                                let candidate = {
                                    let p = PathBuf::from(raw_path);
                                    if p.is_absolute() { p } else { work_dir.join(p) }
                                };
                                match std::fs::canonicalize(&candidate) {
                                    Ok(canon) if canon.starts_with(&canon_dir) && canon.is_file() => {
                                        let meta = FileMeta {
                                            name: v["name"].as_str().map(String::from),
                                            url: v["url"].as_str().map(String::from),
                                            annotation: v["annotation"].as_str().map(String::from),
                                            tags: v["tags"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
                                            fields: v["fields"].as_object().cloned(),
                                        };
                                        match self.import_plugin_file(&rec.id, &dref.plugin, canon, meta, Vec::new()) {
                                            Ok(_) => imported_any = true,
                                            Err(e) => append_log(&mut log_buf, &format!("import error: {e}")),
                                        }
                                    }
                                    _ => append_log(&mut log_buf, &format!("rejected path outside download folder: {raw_path}")),
                                }
                            }
                            return;
                        }
                        Some("error") => {
                            if let Some(m) = v["message"].as_str() {
                                reported_error = Some(m.to_string());
                            }
                            return;
                        }
                        Some("done") => {
                            explicit_done = true;
                            return;
                        }
                        _ => {}
                    }
                }
            }
            append_log(&mut log_buf, trimmed);
        };
        let run_dir = decl.dir.as_deref().unwrap_or(&work_dir);
        let res = crate::core::system::process::run_lines(&decl.run[0], &decl.run[1..], Some(&stdin), Some(run_dir), &env, timeout, cancel, &mut on_line, LOG_LIMIT);
        drop(token);
        if self.closed.load(Ordering::Relaxed) {
            return;
        }
        let pieces = self.inner.lock().live.get(&rec.id).map(|l| l.pieces.clone()).unwrap_or_default();
        match res {
            Ok(out) if out.stopped || cancel.load(Ordering::Relaxed) => {
                let _ = std::fs::remove_dir_all(&work_dir);
                let mut piece = failed_piece(&rec.url, &Failed::Cancelled.words());
                piece["cancelled"] = json!(true);
                self.finish(&rec.id, piece, State::Cancelled);
            }
            Ok(out) if out.status == Some(0) && reported_error.is_none() && (imported_any || explicit_done) => {
                let _ = std::fs::remove_dir_all(&work_dir);
                self.finish(&rec.id, combine_pieces(&pieces), State::Done);
            }
            Ok(out) => {
                let err = reported_error.unwrap_or_else(|| {
                    if out.status == Some(0) {
                        "Downloader finished without producing any files".into()
                    } else {
                        out.stderr.lines().rev().find(|l| !l.trim().is_empty()).map(|s| s.trim().to_string()).unwrap_or_else(|| format!("Downloader exited with {:?}", out.status))
                    }
                });
                let log = (!log_buf.is_empty()).then_some(log_buf);
                fail(err, log);
            }
            Err(e) => fail(e, (!log_buf.is_empty()).then_some(log_buf)),
        }
    }

    fn record(&self, id: &str) -> Option<Record> {
        self.inner.lock().records.iter().find(|r| r.id == id).cloned()
    }

    /// Probes a direct HTTP address (`HEAD`, falling back to `Range: bytes=0-0`) for filename, size and image preview, then parks the record as `State::Ready`.
    fn probe_http(self: &Arc<Self>, rec: &Record, ask: Ask, job: &str, cancel: &AtomicBool) {
        if self.closed.load(Ordering::Relaxed) {
            return;
        }
        if cancel.load(Ordering::Relaxed) {
            let mut piece = failed_piece(&rec.url, &Failed::Cancelled.words());
            piece["cancelled"] = json!(true);
            self.finish(&rec.id, piece, State::Cancelled);
            return;
        }
        let agent = crate::core::system::net::download_agent();
        let (title, total, status_text, thumb_url) = match probe_head_or_range(&agent, &ask) {
            Ok((name, size, ctype, final_url)) => {
                if self.closed.load(Ordering::Relaxed) {
                    return;
                }
                if cancel.load(Ordering::Relaxed) {
                    let mut piece = failed_piece(&rec.url, &Failed::Cancelled.words());
                    piece["cancelled"] = json!(true);
                    self.finish(&rec.id, piece, State::Cancelled);
                    return;
                }
                let mut parts = Vec::new();
                if let Some(s) = size.filter(|n| *n > 0) {
                    parts.push(format_bytes(s));
                }
                let short_ct = ctype.split(';').next().unwrap_or("").trim();
                if let Some(sub) = short_ct.split('/').nth(1).filter(|s| !s.is_empty() && *s != "octet-stream") {
                    parts.push(sub.to_ascii_uppercase());
                }
                let thumb = short_ct.to_ascii_lowercase().starts_with("image/").then_some(final_url);
                (Some(name), size, (!parts.is_empty()).then(|| parts.join(" · ")), thumb)
            }
            Err(e) => {
                self.finish(&rec.id, failed_piece(&rec.url, &e), State::Failed);
                return;
            }
        };
        let host = host_key(&rec.url);
        let batch_to_end = {
            let mut inner = self.inner.lock();
            if let Some(i) = inner.hosts.iter().position(|h| *h == host) {
                inner.hosts.remove(i);
            }
            if let Some(r) = inner.records.iter_mut().find(|r| r.id == rec.id) {
                if r.state != State::Running {
                    return;
                }
                r.state = State::Ready;
                r.probe = false;
                r.progress = None;
                r.done = 0;
                r.total = total;
                if let Some(t) = title.filter(|s| !s.trim().is_empty()) {
                    r.part.name = Some(t.clone());
                    if r.title.is_none() {
                        r.title = Some(t);
                    }
                }
                r.status_text = status_text;
            }
            let batch = inner.live.get_mut(&rec.id).and_then(|l| {
                l.job.clear();
                l.batch.take()
            });
            self.save(&mut inner);
            batch
        };
        if !job.is_empty() {
            let _ = jobs::finish(job, None, Some(json!({"ready": true})), None);
        }
        if let Some((b, i)) = batch_to_end {
            let piece = json!({"ids": [], "names": [], "errors": [], "duplicates": [], "folder": null, "ready": true});
            let ready_batch = {
                let mut b = b.lock();
                b.pieces[i] = Some(piece);
                if b.pieces.iter().all(Option::is_some) {
                    let pieces: Vec<Value> = b.pieces.iter().flatten().cloned().collect();
                    Some((b.answer.take(), pieces))
                } else {
                    None
                }
            };
            if let Some((Some(a), pieces)) = ready_batch {
                a(merge(&pieces));
            }
        }
        if let Some(u) = thumb_url {
            self.queue_preview_thumb(&rec.id, &u);
        }
        self.emit_now();
        self.pump();
    }

    /// The file, from an alternate address first, tried again while a failure may pass; the error in words.
    fn fetch(&self, rec: &Record, ask: Ask, job: &str, cancel: &AtomicBool) -> Result<Outcome, String> {
        let agent = crate::core::system::net::download_agent();
        let file = self.dir.join(&rec.file);
        let mut last = Instant::now() - PROGRESS_EVERY;
        let mut kept: Option<String> = None;
        let mut progress = |p: &Partial| {
            // once per address, as its answer's head comes: what a restart needs to go on with this file
            if p.url != kept {
                kept = p.url.clone();
                self.keep(&rec.id, p);
            }
            if last.elapsed() >= PROGRESS_EVERY || p.total == Some(p.received) {
                last = Instant::now();
                {
                    let mut inner = self.inner.lock();
                    if let Some(r) = inner.records.iter_mut().find(|r| r.id == rec.id) {
                        r.done = p.received;
                        r.total = p.total;
                        r.progress = p.total.filter(|t| *t > 0).map(|t| (p.received as f64 / t as f64).clamp(0.0, 1.0));
                        if r.title.is_none() {
                            r.title = p.name.clone();
                        }
                    }
                }
                let _ = jobs::progress(job, None, Some(p.received as f64), p.total.map(|t| t as f64), None);
                self.emit_throttled();
            }
        };
        let mut part = rec.part.clone();
        // a file begun before a restart goes on from the alternate it was coming from
        let begun = part.url.clone().filter(|u| part.received > 0 && rec.alternates.contains(u));
        let alternates: Vec<&String> = match &begun {
            Some(u) => vec![u],
            None if part.received == 0 => rec.alternates.iter().collect(),
            None => vec![],
        };
        for alt in alternates {
            let a = alternate(&ask, &rec.url, alt);
            match transfer(&agent, &a, &file, &mut part, true, cancel, &mut progress) {
                Ok(Got::File(name)) => return Ok(Outcome::File { path: file, name: named(rec.name.as_deref(), &name), url: alt.clone() }),
                Err(Failed::Cancelled) => return Err(Failed::Cancelled.words()),
                _ => part = Partial::default(),
            }
        }
        let sniff = rec.save_as == "auto" && crate::core::import::links::is_page_url(&rec.url);
        let mut tries = rec.tries;
        loop {
            match transfer(&agent, &ask, &file, &mut part, sniff, cancel, &mut progress) {
                Ok(Got::File(name)) => return Ok(Outcome::File { path: file, name: named(rec.name.as_deref(), &name), url: rec.url.clone() }),
                Ok(Got::Page) => return Ok(Outcome::Link),
                // whatever goes wrong while asking what a page address holds leaves it a link
                Err(f) if sniff && f != Failed::Cancelled => return Ok(Outcome::Link),
                Err(f) if f.passing() && tries < TRIES && !cancel.load(Ordering::Relaxed) && !self.closed.load(Ordering::Relaxed) => {
                    tries += 1;
                    self.note(&rec.id, &part, tries, &f.words());
                    let until = Instant::now() + Duration::from_secs([2, 5, 10][(tries as usize - 1).min(2)]);
                    while Instant::now() < until && !cancel.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                Err(f) => {
                    self.note(&rec.id, &part, tries, &f.words());
                    return Err(f.words());
                }
            }
        }
    }

    /// Keeps what a download's answer said of its file, so a restart resumes it.
    fn keep(&self, id: &str, part: &Partial) {
        let mut inner = self.inner.lock();
        if let Some(r) = inner.records.iter_mut().find(|r| r.id == id) {
            r.part = part.clone();
            if r.title.is_none() {
                r.title = part.name.clone();
            }
        }
        self.save(&mut inner);
    }

    /// Keeps how far a download got and why its last try failed.
    fn note(&self, id: &str, part: &Partial, tries: u32, error: &str) {
        let mut inner = self.inner.lock();
        if let Some(r) = inner.records.iter_mut().find(|r| r.id == id) {
            r.part = part.clone();
            r.tries = tries;
            r.error = Some(error.to_string());
        }
        self.save(&mut inner);
    }

    /// A record ended: its job, its call's answer once all of the call's records ended, and what may start next.
    fn finish(self: &Arc<Self>, id: &str, piece: Value, state: State) {
        let error = piece["errors"].as_array().and_then(|e| e.first()).and_then(|e| e.as_str()).map(String::from);
        let live = {
            let mut inner = self.inner.lock();
            let slot = inner.records.iter().find(|r| r.id == id).map(|r| (r.state == State::Running || r.state == State::Importing, r.downloader.clone(), r.save_as != "link", host_key(&r.url)));
            if let Some((was_active, dref, is_file, host)) = slot {
                if was_active {
                    if let Some(d) = dref {
                        let key = downloader_key(&d.plugin, &d.id);
                        if let Some(n) = inner.downloader_active.get_mut(&key) {
                            *n = n.saturating_sub(1);
                            if *n == 0 {
                                inner.downloader_active.remove(&key);
                            }
                        }
                    } else if is_file {
                        if let Some(i) = inner.hosts.iter().position(|x| *x == host) {
                            inner.hosts.remove(i);
                        }
                    }
                }
            }
            if let Some(r) = inner.records.iter_mut().find(|r| r.id == id) {
                r.state = state;
                r.ended = Some(now_ms());
                r.answer = Some(piece.clone());
                if let Some(arr) = piece["ids"].as_array() {
                    for u in arr.iter().filter_map(|v| v.as_str()) {
                        if !r.items.iter().any(|x| x == u) {
                            r.items.push(u.to_string());
                        }
                    }
                }
                if state == State::Done {
                    r.progress = Some(1.0);
                    r.status_text = None;
                } else {
                    r.error = error.clone();
                }
            }
            let live = inner.live.remove(id);
            self.save(&mut inner);
            live
        };
        self.emit_now();
        let notify = self.record(id).is_some_and(|r| r.notify);
        let Some(live) = live else { return self.pump() };
        crate::core::api::operations::jobs::empty_runs(live.runs.clone(), state == State::Failed);
        match state {
            State::Done => {
                let _ = jobs::finish(&live.job, None, Some(piece.clone()), None);
            }
            // job.cancel ended it already
            State::Cancelled => {}
            _ => {
                let _ = jobs::finish(&live.job, None, None, error.or_else(|| Some("Failed".into())));
            }
        }
        match live.batch {
            Some((b, i)) => {
                let ready = {
                    let mut b = b.lock();
                    b.pieces[i] = Some(piece);
                    if b.pieces.iter().all(Option::is_some) {
                        let pieces: Vec<Value> = b.pieces.iter().flatten().cloned().collect();
                        let told: Vec<(Value, Option<String>)> = pieces.iter().cloned().zip(b.records.iter().cloned().map(Some)).collect();
                        Some((b.answer.take(), pieces, b.notify.then_some(told)))
                    } else {
                        None
                    }
                };
                if let Some((answer, pieces, told_of)) = ready {
                    if let Some(a) = answer {
                        a(merge(&pieces));
                    }
                    if let Some(n) = told_of.and_then(|t| crate::core::import::notices::of_rest(self.library.clone(), &told(&t))) {
                        crate::core::import::notices::post(n);
                    }
                }
            }
            // a download that went on after a restart is told of by itself
            None if notify => {
                if let Some(n) = crate::core::import::notices::of_rest(self.library.clone(), &told(&[(piece, Some(id.to_string()))])) {
                    crate::core::import::notices::post(n);
                }
            }
            None => {}
        }
        self.pump();
    }
}

/// A cover's picture larger than this isn't decoded: it comes from the web, and several are read at once.
const PREVIEW_SIDE: u32 = 8192;
const PREVIEW_ALLOC: u64 = 128 << 20;

fn fetch_preview_data_url(agent: &ureq::Agent, raw_url: &str) -> Option<String> {
    let mut url = raw_url.to_string();
    let resp = loop {
        let mut hops = 0;
        let mut cur = url.clone();
        break loop {
            crate::core::import::links::check_web_url(&cur).ok()?;
            let r = match agent.get(&cur).call() {
                Ok(r) => r,
                Err(ureq::Error::Status(_, r)) => r,
                Err(_) => return None,
            };
            if matches!(r.status(), 301 | 302 | 303 | 307 | 308) && hops < MAX_HOPS {
                hops += 1;
                let loc = r.header("location").unwrap_or("");
                cur = url::Url::parse(&cur).ok()?.join(loc).ok()?.to_string();
                continue;
            }
            url = cur;
            break r;
        };
    };
    let _ = url;
    if !(200..300).contains(&resp.status()) {
        return None;
    }
    let mut raw = Vec::new();
    resp.into_reader().take((1 << 20) + 1).read_to_end(&mut raw).ok()?;
    if raw.is_empty() || raw.len() > (1 << 20) {
        return None;
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&raw)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(PREVIEW_SIDE);
    limits.max_image_height = Some(PREVIEW_SIDE);
    limits.max_alloc = Some(PREVIEW_ALLOC);
    reader.limits(limits);
    let small = reader.decode().ok()?.thumbnail(160, 160).to_rgb8();
    let mut jpeg = Vec::new();
    let mut enc = jpeg_encoder::Encoder::new(&mut jpeg, 78);
    enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_2_0);
    enc.encode(small.as_raw(), small.width() as u16, small.height() as u16, jpeg_encoder::ColorType::Rgb).ok()?;
    Some(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&jpeg)))
}

/// The cookies for one request: the jar's entries that match it, or the plain header, which was made for `given_for` and goes to that scheme and host alone.
fn cookie_header_for_url(url: &str, given_for: &str, jar: Option<&[CookieEntry]>, header: Option<&str>) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let is_https = parsed.scheme() == "https";
    if let Some(entries) = jar.filter(|v| !v.is_empty()) {
        let mut parts = Vec::new();
        for c in entries {
            if c.secure && !is_https {
                continue;
            }
            let dom = c.domain.trim().to_ascii_lowercase();
            let matches = if let Some(sub) = dom.strip_prefix('.') { host == sub || host.ends_with(&format!(".{sub}")) } else { host == dom };
            let path = c.path.as_deref().map(str::trim).filter(|p| p.starts_with('/')).unwrap_or("/");
            let under = parsed.path().strip_prefix(path).is_some_and(|rest| path.ends_with('/') || rest.is_empty() || rest.starts_with('/'));
            if matches && under && !c.name.trim().is_empty() {
                parts.push(format!("{}={}", c.name.trim(), c.value));
            }
        }
        let joined = parts.join("; ");
        return (!joined.is_empty()).then_some(joined);
    }
    header.map(str::trim).filter(|s| !s.is_empty() && host_of(url) == host_of(given_for)).map(String::from)
}

fn header_clean(s: &str) -> bool {
    !s.contains(['\r', '\n', '\0'])
}

/// Whether a plugin's header goes along to a host other than the first.
fn goes_anywhere(lower: &str) -> bool {
    matches!(lower, "accept" | "accept-language")
}

/// Manual-redirect HTTP GET for plugins: validates public URLs and allowlists, and sends `Cookie` and headers other than `Accept` to the first host only.
#[allow(clippy::too_many_arguments)]
fn open_plugin_http(agent: &ureq::Agent, raw_url: &str, headers: &HashMap<String, String>, cookies: Option<&str>, user_agent: Option<&str>, allowed_hosts: &[String], enforce_hops: bool, https_only: bool, wait: Option<Duration>) -> Result<(ureq::Response, String), Failed> {
    let mut url = raw_url.to_string();
    let first = host_of(&url);
    crate::core::import::links::check_web_url(&url).map_err(Failed::Refused)?;
    crate::core::plugins::pages::network_url_allowed(&url, allowed_hosts).map_err(Failed::Refused)?;
    for _ in 0..=MAX_HOPS {
        crate::core::import::links::check_web_url(&url).map_err(Failed::Refused)?;
        if enforce_hops {
            crate::core::plugins::pages::network_url_allowed(&url, allowed_hosts).map_err(Failed::Refused)?;
        }
        if https_only && !url::Url::parse(&url).is_ok_and(|u| u.scheme() == "https") {
            return Err(Failed::Refused(format!("{url} isn't an https address")));
        }
        let same_host = host_of(&url) == first;
        let mut req = agent.get(&url).set("Accept-Encoding", "identity");
        if let Some(w) = wait {
            req = req.timeout(w);
        }
        if let Some(ua) = user_agent.filter(|s| header_clean(s)) {
            req = req.set("User-Agent", ua);
        }
        for (k, v) in headers {
            if !header_clean(k) || !header_clean(v) || k.trim().is_empty() {
                continue;
            }
            let lower = k.trim().to_ascii_lowercase();
            if matches!(lower.as_str(), "host" | "cookie" | "content-length" | "transfer-encoding") {
                continue;
            }
            // a plugin's keys and tokens, under whatever name, stay with the host they were given for
            if !same_host && !goes_anywhere(&lower) {
                continue;
            }
            req = req.set(k.trim(), v.trim());
        }
        if same_host {
            if let Some(c) = cookies.filter(|s| header_clean(s)) {
                req = req.set("Cookie", c);
            }
        }
        let resp = match req.call() {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) if t.kind() == ureq::ErrorKind::Dns => return Err(Failed::Refused(net_words(&t.to_string()))),
            Err(e) => return Err(Failed::Net(e.to_string())),
        };
        if matches!(resp.status(), 301 | 302 | 303 | 307 | 308) {
            let loc = resp.header("location").unwrap_or("").to_string();
            url = url::Url::parse(&url).and_then(|b| b.join(&loc)).map(|u| u.to_string()).map_err(|_| Failed::Net(format!("Invalid redirect: {loc}")))?;
            continue;
        }
        return Ok((resp, url));
    }
    Err(Failed::Net(format!("Too many redirects (over {MAX_HOPS})")))
}

/// What a plugin's request outside a download answered.
pub(crate) struct PluginReply {
    pub status: u16,
    pub url: String,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// A plugin's GET outside any download: https only, `manifest.network` checked on every hop, no cookies, a body of at most `limit` bytes, each hop within `wait`.
pub(crate) fn plugin_get(url: &str, headers: &HashMap<String, String>, allowed_hosts: &[String], limit: u64, wait: Duration) -> Result<PluginReply, String> {
    let agent = crate::core::system::net::request_agent(&host_of(url).map(|(_, h)| h).unwrap_or_default());
    let (resp, final_url) = open_plugin_http(&agent, url, headers, None, None, allowed_hosts, true, true, Some(wait)).map_err(|f| f.words())?;
    let status = resp.status();
    let content_type = resp.header("content-type").unwrap_or("").to_string();
    let mut body = Vec::new();
    resp.into_reader().take(limit + 1).read_to_end(&mut body).map_err(|e| Failed::Net(e.to_string()).words())?;
    if body.len() as u64 > limit {
        return Err(format!("The answer is over {} MB", limit >> 20));
    }
    Ok(PluginReply { status, url: final_url, content_type, body })
}

fn validate_companion(role: &str, suffix: &str) -> Result<(), String> {
    if role.trim().is_empty() || role.len() > 32 {
        return Err("Companion `role` must be non-empty".into());
    }
    if !suffix.starts_with('.') || suffix.len() > 64 || suffix.contains(['/', '\\', '\0']) || suffix.contains("..") {
        return Err(format!("Invalid companion suffix: {suffix}"));
    }
    Ok(())
}

fn validate_companion_spec(c: &CompanionSpec) -> Result<(), String> {
    validate_companion(&c.role, &c.suffix)?;
    match (&c.url, &c.text) {
        (Some(u), None) => crate::core::import::links::check_web_url(u),
        (None, Some(_)) => Ok(()),
        _ => Err("Each companion needs either `url` or `text`".into()),
    }
}

fn format_bytes(b: u64) -> String {
    const K: f64 = 1024.0;
    let v = b as f64;
    if v >= K * K * K {
        format!("{:.2} GiB", v / (K * K * K))
    } else if v >= K * K {
        format!("{:.1} MiB", v / (K * K))
    } else if v >= K {
        format!("{:.0} KiB", v / K)
    } else {
        format!("{b} B")
    }
}

fn format_rate(bps: f64) -> String {
    const K: f64 = 1024.0;
    if bps >= K * K {
        format!("{:.1} MiB/s", bps / (K * K))
    } else if bps >= K {
        format!("{:.0} KiB/s", bps / K)
    } else {
        format!("{:.0} B/s", bps)
    }
}

fn probe_head_or_range(agent: &ureq::Agent, ask: &Ask) -> Result<(String, Option<u64>, String, String), String> {
    let run = |method: &str, range: bool| -> Result<(ureq::Response, String), Failed> {
        let mut url = ask.url.clone();
        let first = host_of(&url);
        let mut cookies = ask.cookies.as_deref();
        for _ in 0..=MAX_HOPS {
            crate::core::import::links::check_web_url(&url).map_err(Failed::Refused)?;
            if host_of(&url) != first {
                cookies = None;
            }
            let mut req = agent.request(method, &url).set("Accept-Encoding", "identity");
            if let Some(r) = ask.referer.as_deref().filter(|r| crate::core::import::links::referer_ok(r)) {
                req = req.set("Referer", r);
            }
            if let Some(ua) = ask.user_agent.as_deref() {
                req = req.set("User-Agent", ua);
            }
            if let Some(c) = cookies {
                req = req.set("Cookie", c);
            }
            if range {
                req = req.set("Range", "bytes=0-0");
            }
            let resp = match req.call() {
                Ok(r) => r,
                Err(ureq::Error::Status(_, r)) => r,
                Err(ureq::Error::Transport(t)) if t.kind() == ureq::ErrorKind::Dns => return Err(Failed::Refused(net_words(&t.to_string()))),
                Err(e) => return Err(Failed::Net(e.to_string())),
            };
            if matches!(resp.status(), 301 | 302 | 303 | 307 | 308) {
                let loc = resp.header("location").unwrap_or("").to_string();
                url = url::Url::parse(&url).and_then(|b| b.join(&loc)).map(|u| u.to_string()).map_err(|_| Failed::Net(format!("Invalid redirect: {loc}")))?;
                continue;
            }
            return Ok((resp, url));
        }
        Err(Failed::Net(format!("Too many redirects (over {MAX_HOPS})")))
    };
    let (resp, final_url) = match run("HEAD", false) {
        Ok((r, _)) if r.status() >= 400 => run("GET", true).map_err(|f| f.words())?,
        Ok(x) => x,
        Err(e) => return Err(e.words()),
    };
    if !(200..300).contains(&resp.status()) {
        return Err(Failed::Status(resp.status()).words());
    }
    let ctype = resp.header("content-type").unwrap_or("").to_string();
    let disposition = resp.header("content-disposition").and_then(crate::core::import::links::disposition_name);
    let total = resp.header("content-range").and_then(content_range).and_then(|(_, t)| t).or_else(|| resp.header("content-length").and_then(|l| l.trim().parse().ok()));
    let name = crate::core::import::links::file_name(&final_url, disposition, &ctype);
    Ok((name, total, ctype, final_url))
}
