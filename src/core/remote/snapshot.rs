//! The library's database as another device copies it: a snapshot of the live one, and the hashes that tell the device which of its pages changed since it last asked, as `sqlite3_rsync` does it.
//! `GET copy` describes the newest snapshot, `POST copy/<id>/hashes` gives the hashes of some groups of pages and `POST copy/<id>/pages` pages. A snapshot that is gone is answered with `410`, and the device begins again.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Path as At, RawQuery, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::prelude::{Engine, BASE64_STANDARD};
use parking_lot::Mutex;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::core::db::Db;
use crate::core::library::paths::LibraryPaths;
use crate::core::remote::service::{error, Service};
use crate::core::session::Session;
use crate::core::system::{filesystem, logging};

/// Part of a BLAKE3 hash; what it guards comes over a connection that is encrypted already.
pub(super) type Hash = [u8; 16];
/// Pages whose hashes are compared together first.
pub(super) const GROUP: usize = 256;
/// The most pages in one answer.
pub(super) const PAGES_AT_ONCE: usize = 2048;
/// The most groups whose hashes are in one answer.
pub(super) const GROUPS_AT_ONCE: usize = 4096;

/// A snapshot nobody read for this long goes; a device still at it is told to begin again.
const KEPT: Duration = Duration::from_secs(300);
/// The same once there is a newer one, as each is as large as the database.
const KEPT_OLD: Duration = Duration::from_secs(60);
/// Taking one costs reading and writing the whole database, so the next waits for this many times as long as the last took, within bounds.
const PAUSE: u32 = 10;
const PAUSE_LEAST: Duration = Duration::from_secs(1);
const PAUSE_MOST: Duration = Duration::from_secs(30);
/// Left free on the drive beside a snapshot.
const SPARE_SPACE: u64 = 64 << 20;
/// Begins the names of snapshots in the cache's `tmp`.
const NAMED: &str = "snapshot-";

/// The hashes of a database file's first `count` pages.
pub(super) fn page_hashes(file: &mut std::fs::File, page: usize, count: usize) -> std::io::Result<Vec<Hash>> {
    file.seek(SeekFrom::Start(0))?;
    let mut out = Vec::with_capacity(count);
    let mut buf = vec![0u8; page * GROUP];
    while out.len() < count {
        let n = GROUP.min(count - out.len());
        file.read_exact(&mut buf[..n * page])?;
        out.extend(buf[..n * page].chunks_exact(page).map(hash));
    }
    Ok(out)
}

pub(super) fn hash(bytes: &[u8]) -> Hash {
    let mut h = [0; 16];
    h.copy_from_slice(&blake3::hash(bytes).as_bytes()[..16]);
    h
}

pub(super) fn group_hashes(pages: &[Hash]) -> Vec<Hash> {
    pages.chunks(GROUP).map(|g| hash(g.as_flattened())).collect()
}

/// Names the content of a whole database.
pub(super) fn whole(groups: &[Hash]) -> String {
    blake3::hash(groups.as_flattened()).to_hex()[..32].to_string()
}

/// What a device needs to know of a snapshot before it fetches it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct About {
    pub(super) id: String,
    /// Names its content (`whole`).
    pub(super) hash: String,
    /// How long ago the library had it, in milliseconds; 0 when it still has.
    pub(super) age: u64,
    /// The schema's version, and the lowest one that still reads it.
    pub(super) schema: i64,
    pub(super) floor: i64,
    pub(super) page_size: usize,
    pub(super) pages: usize,
    /// The groups' hashes in Base64; left out where the device has this content already.
    pub(super) groups: Option<String>,
}

pub(super) struct Snapshot {
    about: About,
    file: PathBuf,
    hashes: Vec<Hash>,
}

impl Snapshot {
    /// Upkeep removes old files of the cache's `tmp`, a snapshot read for long among them.
    fn there(&self) -> bool {
        self.file.is_file()
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

#[derive(Default)]
pub(crate) struct Snapshots(Mutex<Kept>);

#[derive(Default)]
struct Kept {
    /// Reads the library's database, and tells by its `data_version` whether anything changed since the last snapshot.
    source: Option<Db>,
    taken: Option<Taken>,
    /// When each was read last, the newest snapshot last.
    list: Vec<(Instant, Arc<Snapshot>)>,
}

struct Taken {
    version: i64,
    at: Instant,
    took: Duration,
    about: About,
}

pub(super) enum Untaken {
    NoSpace,
    Failed(String),
}

impl From<String> for Untaken {
    fn from(e: String) -> Self {
        Untaken::Failed(e)
    }
}

impl From<std::io::Error> for Untaken {
    fn from(e: std::io::Error) -> Self {
        Untaken::Failed(e.to_string())
    }
}

impl From<rusqlite::Error> for Untaken {
    fn from(e: rusqlite::Error) -> Self {
        Untaken::Failed(e.to_string())
    }
}

impl Snapshots {
    /// The library as it is now, or as it was moments ago when it keeps changing. `have`: the content the device has.
    fn newest(&self, paths: &LibraryPaths, have: Option<&str>) -> Result<About, Untaken> {
        let mut kept = self.0.lock();
        let kept = &mut *kept;
        if kept.source.is_none() {
            // left by a process that ended without a word
            for e in std::fs::read_dir(&paths.tmp).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(NAMED)) {
                let _ = std::fs::remove_file(e.path());
            }
            kept.source = Some(Db::open(&paths.db)?);
        }
        let source = kept.source.as_ref().expect("just opened");
        let version: i64 = source.conn.query_row("PRAGMA data_version", [], |r| r.get(0))?;
        if let Some(last) = &kept.taken {
            let pause = (last.took * PAUSE).clamp(PAUSE_LEAST, PAUSE_MOST);
            let age = if last.version == version { 0 } else { (last.at.elapsed() + last.took).as_millis() as u64 };
            let good = age == 0 || last.at.elapsed() < pause;
            if good && have == Some(&last.about.hash) {
                return Ok(About { age, groups: None, ..last.about.clone() });
            }
            if let Some((read, _)) = kept.list.iter_mut().find(|(_, s)| good && s.about.id == last.about.id && s.there()) {
                *read = Instant::now();
                return Ok(About { age, ..last.about.clone() });
            }
        }
        kept.list.retain(|(read, _)| read.elapsed() < KEPT_OLD);
        let start = Instant::now();
        let made = take(paths, source)?;
        let took = start.elapsed();
        logging::info(&format!("copied the library's database for other devices: {} pages in {} ms", made.about.pages, took.as_millis()));
        let about = made.about.clone();
        kept.taken = Some(Taken { version, at: Instant::now(), took, about: about.clone() });
        kept.list.push((Instant::now(), Arc::new(made)));
        Ok(if have == Some(&about.hash) { About { groups: None, ..about } } else { about })
    }

    fn named(&self, id: &str) -> Option<Arc<Snapshot>> {
        self.0.lock().list.iter_mut().find(|(_, s)| s.about.id == id && s.there()).map(|(read, s)| {
            *read = Instant::now();
            s.clone()
        })
    }

    /// Lets go of what no device reads any more.
    pub(super) fn tidy(&self) {
        // one is being taken: that is work for a device
        if let Some(mut kept) = self.0.try_lock() {
            kept.list.retain(|(read, _)| read.elapsed() < KEPT);
        }
    }
}

fn take(paths: &LibraryPaths, source: &Db) -> Result<Snapshot, Untaken> {
    if filesystem::free_space(&paths.tmp).is_some_and(|free| free < source.page_bytes().0 + SPARE_SPACE) {
        return Err(Untaken::NoSpace);
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    // removed again when anything below fails
    let mut made = Snapshot { about: About { id: id.clone(), ..Default::default() }, file: paths.tmp.join(format!("{NAMED}{id}.db")), hashes: vec![] };
    {
        let mut to = Connection::open(&made.file)?;
        // it is made anew after a crash, so nothing has to be waited for
        to.execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;")?;
        // in one step the source is read at one moment, whatever is written to it meanwhile
        let copied = Backup::new(&source.conn, &mut to)?.step(-1)?;
        if !matches!(copied, StepResult::Done) {
            return Err(Untaken::Failed("The library's database is busy".into()));
        }
        let number = |sql: &str| to.query_row(sql, [], |r| r.get::<_, i64>(0));
        made.about.page_size = number("PRAGMA page_size")? as usize;
        made.about.pages = number("PRAGMA page_count")? as usize;
        made.about.schema = number("PRAGMA user_version")?;
        made.about.floor = number("SELECT COALESCE((SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'schema_floor'), 1)")?;
    }
    made.hashes = page_hashes(&mut std::fs::File::open(&made.file)?, made.about.page_size, made.about.pages)?;
    let groups = group_hashes(&made.hashes);
    made.about.hash = whole(&groups);
    made.about.groups = Some(BASE64_STANDARD.encode(groups.as_flattened()));
    Ok(made)
}

/// Pages of a snapshot, packed.
fn packed(s: &Snapshot, pages: &[usize]) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(&s.file)?;
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut page = vec![0u8; s.about.page_size];
    for n in pages {
        file.seek(SeekFrom::Start((n * s.about.page_size) as u64))?;
        file.read_exact(&mut page)?;
        out.write_all(&page)?;
    }
    out.finish()
}

// ---------------------------------------------------------------- answers

fn paths(session: &Session) -> Result<(Arc<crate::core::library::Ctx>, LibraryPaths), String> {
    session.with_lib(|l| Ok((l.ctx.clone(), l.paths().clone())))
}

fn untaken(e: Untaken) -> Response {
    match e {
        Untaken::NoSpace => error(StatusCode::INSUFFICIENT_STORAGE, "no_space", "The drive of the computer with the library doesn't have enough free space"),
        Untaken::Failed(e) => {
            logging::error(&format!("couldn't copy the library's database for another device: {e}"));
            error(StatusCode::INTERNAL_SERVER_ERROR, "failed", &e)
        }
    }
}

/// The newest snapshot (`About`); `?have=` names the content the device has.
pub(super) async fn newest(State(s): State<Service>, RawQuery(asked): RawQuery) -> Response {
    let have = asked.as_deref().and_then(|q| q.strip_prefix("have=")).map(String::from);
    let got = s.work(&s.copies, move |host| {
        let (ctx, paths) = paths(host.session())?;
        ctx.snapshots.newest(&paths, have.as_deref())
    });
    match got.await {
        Some(Ok(about)) => Json(about).into_response(),
        Some(Err(e)) => untaken(e),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Answers from the snapshot `id`, or that it is gone.
async fn from(s: &Service, id: String, f: impl FnOnce(&Snapshot) -> std::io::Result<Vec<u8>> + Send + 'static) -> Response {
    let got = s.work(&s.copies, move |host| paths(host.session()).ok().and_then(|(ctx, _)| ctx.snapshots.named(&id)).map(|snapshot| f(&snapshot)));
    match got.await {
        Some(Some(Ok(bytes))) => ([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response(),
        Some(None) => (StatusCode::GONE, Json(json!({"code": "gone", "message": "This copy of the database is no longer there"}))).into_response(),
        Some(Some(Err(e))) => untaken(e.into()),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The hashes of the pages in these groups, one after another.
pub(super) async fn hashes(State(s): State<Service>, At((_, id)): At<(String, String)>, Json(groups): Json<Vec<usize>>) -> Response {
    if groups.len() > GROUPS_AT_ONCE {
        return StatusCode::BAD_REQUEST.into_response();
    }
    from(&s, id, move |snapshot| {
        let of = |g: usize| snapshot.hashes.chunks(GROUP).nth(g).ok_or(std::io::ErrorKind::InvalidInput);
        groups.into_iter().try_fold(vec![], |mut out, g| {
            out.extend_from_slice(of(g)?.as_flattened());
            Ok(out)
        })
    })
    .await
}

/// These pages, one after another, packed.
pub(super) async fn pages(State(s): State<Service>, At((_, id)): At<(String, String)>, Json(pages): Json<Vec<usize>>) -> Response {
    if pages.len() > PAGES_AT_ONCE {
        return StatusCode::BAD_REQUEST.into_response();
    }
    from(&s, id, move |snapshot| packed(snapshot, &pages)).await
}

/// The most thumbnails in one answer.
pub(super) const THUMBS_AT_ONCE: usize = 256;

/// Thumbnails by item and version, each after its length in four bytes; one that isn't there has none.
pub(super) async fn thumbs(State(s): State<Service>, Json(asked): Json<Vec<(String, i64)>>) -> Response {
    if asked.len() > THUMBS_AT_ONCE {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let got = s.work(&s.copies, move |host| {
        let session = host.session();
        let (Some(dir), Some(artwork)) = (session.thumbs_dir.read().clone(), session.artwork_dir.read().clone()) else { return vec![] };
        let files = session.read(|db| Ok(asked.iter().map(|(uid, ver)| db.thumb_file(&dir, &artwork, uid, *ver)).collect::<Vec<_>>())).unwrap_or_default();
        files.iter().fold(vec![], |mut out, file| {
            let picture = std::fs::read(file).unwrap_or_default();
            out.extend_from_slice(&(picture.len() as u32).to_le_bytes());
            out.extend_from_slice(&picture);
            out
        })
    });
    match got.await {
        Some(bytes) => ([(header::CONTENT_TYPE, "application/octet-stream")], Bytes::from(bytes)).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The pictures chosen as thumbnails and covers, which are kept apart from what can be made again: their names, sizes and dates.
pub(super) async fn artwork(State(s): State<Service>) -> Response {
    let got = s.work(&s.copies, |host| {
        let Some(dir) = host.session().artwork_dir.read().clone() else { return vec![] };
        let files = walkdir::WalkDir::new(&dir).min_depth(2).max_depth(2).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file());
        files.filter_map(|e| Some((filesystem::rel_to_db(e.path().strip_prefix(&dir).ok()?), e.metadata().ok()?.len(), filesystem::stat(e.path()).ok()?.mtime))).collect::<Vec<_>>()
    });
    got.await.map_or_else(|| StatusCode::INTERNAL_SERVER_ERROR.into_response(), |list| Json(list).into_response())
}

/// One of those pictures.
pub(super) async fn artwork_file(State(s): State<Service>, At((_, folder, name)): At<(String, String, String)>, headers: axum::http::HeaderMap) -> Response {
    let plain = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._".contains(&b)) && !part.starts_with('.');
    let dir = s.host.session().artwork_dir.read().clone();
    let (Some(dir), true) = (dir, plain(&folder) && plain(&name)) else { return StatusCode::NOT_FOUND.into_response() };
    let using = crate::core::remote::service::Using::new(&s.host);
    crate::core::remote::service::file(&dir.join(folder).join(name), "application/octet-stream", false, &headers, using).await
}

/// Keeps snapshots no longer than they are read.
pub(super) async fn tidy(s: Service) {
    let mut every = tokio::time::interval(Duration::from_secs(60));
    loop {
        every.tick().await;
        let host = s.host.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok((ctx, _)) = paths(host.session()) {
                ctx.snapshots.tidy();
            }
        })
        .await;
    }
}
