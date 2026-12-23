//! Files this device was given for a library of another computer. Each gift is a folder under `shared/`: its files, named by their numbers, `share.json`, written once all of them are there, and `going.json` once the person said where they go. From then on they are sent as the uploads a page makes (`uploads`), however often the program ends in between, and the folder goes when nothing of it is left.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use axum::http::{Method, StatusCode};
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::core::api::ApiError;
use crate::core::remote::client::{self, Link, Piece};
use crate::core::remote::network::{self, Place};
use crate::core::said::Said;
use crate::core::system::{app_dirs, filesystem, logging};

const AT_ONCE: usize = 3;
const PIECE_LEAST: u64 = 1 << 20;
const PIECE_MOST: u64 = 16 << 20;
/// How long a piece should take: a lost connection costs no more than that.
const PIECE_TIME: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(1);
const RETRY_MOST: Duration = Duration::from_secs(30);

/// What another program gave, as the shell writes it.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Given {
    files: Vec<GivenFile>,
    /// A link or other text in place of files.
    text: Option<String>,
    /// When it came, in milliseconds.
    at: i64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct GivenFile {
    name: String,
    size: u64,
    modified: Option<i64>,
}

/// Where the files of a gift go, and how far each is.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Going {
    /// `Place::name` of the library.
    library: String,
    /// A folder's row id there, good in the opening of the library `opened` names (`Ctx::seen`).
    folder: Option<i64>,
    opened: Option<String>,
    /// What to do about a name that is taken; None for what the library's settings say.
    on_clash: Option<String>,
    files: Vec<Way>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Way {
    /// The upload there, once begun.
    upload: Option<String>,
    ended: Option<End>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum End {
    Added,
    Failed(Value),
    /// The person doesn't want it sent any more.
    Dropped,
}

fn folder() -> PathBuf {
    app_dirs::config_dir().join("shared")
}

/// Ids name folders here and come from the page.
fn gift(id: &str) -> Result<PathBuf, String> {
    if network::id_ok(id) { Ok(folder().join(id)) } else { Err(format!("{id} isn't an id")) }
}

fn read<T: serde::de::DeserializeOwned>(dir: &Path, name: &str) -> Option<T> {
    serde_json::from_slice(&std::fs::read(dir.join(name)).ok()?).ok()
}

fn save(dir: &Path, going: &Going) -> Result<(), String> {
    let text = serde_json::to_vec(going).map_err(|e| e.to_string())?;
    filesystem::write_whole(&dir.join("going.json"), &text).map_err(|e| format!("What is on its way couldn't be saved: {e}"))
}

/// Every whole gift, the oldest first.
fn gifts() -> Vec<(String, Given)> {
    let dirs = std::fs::read_dir(folder()).into_iter().flatten().flatten();
    let mut all: Vec<(String, Given)> = dirs.filter_map(|e| Some((e.file_name().to_str()?.to_string(), read(&e.path(), "share.json")?))).collect();
    all.sort_by(|a, b| (a.1.at, &a.0).cmp(&(b.1.at, &b.0)));
    all
}

/// Drops the gifts whose copying was cut short, before any is received.
pub(crate) fn tidy() {
    for e in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
        if !e.path().join("share.json").exists() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// The gifts that wait for the person to say where they go.
pub(crate) fn waiting() -> Value {
    let waiting = gifts().into_iter().filter(|(id, _)| !folder().join(id).join("going.json").exists());
    waiting.map(|(id, g)| json!({"id": id, "files": g.files.iter().map(|f| json!({"name": f.name, "size": f.size})).collect::<Vec<_>>(), "text": g.text})).collect()
}

/// The link an invitation of another computer came as, when that is what was given; it is no gift then.
pub(crate) fn invitation(id: &str) -> Option<String> {
    let dir = gift(id).ok()?;
    let text = read::<Given>(&dir, "share.json")?.text?;
    let link = text.split_whitespace().find(|w| client::met(w).is_ok_and(|m| m.secret.is_some() && m.fingerprint.is_some()))?.to_string();
    let _ = std::fs::remove_dir_all(&dir);
    Some(link)
}

/// The person doesn't want this one added.
pub(crate) fn drop_gift(id: &str) -> Result<(), String> {
    let dir = gift(id)?;
    match std::fs::remove_dir_all(&dir) {
        Err(e) if dir.exists() => Err(format!("{} can't be removed: {e}", dir.display())),
        _ => Ok(()),
    }
}

/// Sends the files of a gift to the library whose folder in the list is `library`.
pub(crate) fn send(id: &str, library: &Path, folder: Option<i64>, opened: Option<String>, on_clash: Option<String>) -> Result<(), String> {
    let dir = gift(id)?;
    let given: Given = read(&dir, "share.json").ok_or("These files are no longer there")?;
    let place = Place::of(library).ok_or("This library is no longer in the list")?;
    let going = Going { library: place.name(), folder, opened: opened.filter(|_| folder.is_some()), on_clash, files: vec![Way::default(); given.files.len()] };
    save(&dir, &going)?;
    QUEUE.take_in(id, &given, &going);
    QUEUE.kick();
    Ok(())
}

// ---------------------------------------------------------------- on their way

/// One file on its way.
struct Job {
    gift: String,
    n: usize,
    file: GivenFile,
    /// How many of its bytes are there.
    sent: AtomicU64,
    ended: Mutex<bool>,
}

#[derive(Default)]
struct Now {
    /// The files since the queue was last empty, those that went among them.
    jobs: Vec<Arc<Job>>,
    running: bool,
    /// Why nothing moves, an error's `code`.
    held: Option<String>,
    /// When something last moved.
    moved: Option<Instant>,
}

pub(crate) struct Queue {
    now: Mutex<Now>,
    /// What waits for its next try goes on.
    wake: Notify,
    /// Something changed for those who show it.
    pub(crate) changed: Notify,
}

pub(crate) static QUEUE: LazyLock<Queue> = LazyLock::new(|| {
    let q = Queue { now: Default::default(), wake: Notify::new(), changed: Notify::new() };
    for (id, given) in gifts() {
        if let Some(going) = read::<Going>(&folder().join(&id), "going.json") {
            q.take_in(&id, &given, &going);
        }
    }
    q
});

/// Writes to one `going.json` one at a time.
static WRITING: Mutex<()> = Mutex::new(());

/// Changes how far a file of a gift is; the folder goes with the last one that is through.
fn note(gift: &str, n: usize, f: impl FnOnce(&mut Way)) -> Result<(), String> {
    let _one = WRITING.lock();
    let dir = folder().join(gift);
    let mut going: Going = read(&dir, "going.json").ok_or("These files are no longer there")?;
    let way = going.files.get_mut(n).ok_or("There is no such file")?;
    f(way);
    if matches!(way.ended, Some(End::Added | End::Dropped)) {
        let _ = std::fs::remove_file(dir.join(n.to_string()));
    }
    if going.files.iter().all(|w| matches!(w.ended, Some(End::Added | End::Dropped))) {
        return std::fs::remove_dir_all(&dir).map_err(|e| e.to_string());
    }
    save(&dir, &going)
}

/// What a try ended with.
enum Stop {
    /// The way there is gone for now.
    Again(ApiError),
    /// An answer that won't change by itself.
    Final(ApiError),
    /// The person stopped it.
    Dropped,
}

fn refused(status: StatusCode, said: &Value) -> Stop {
    let e = ApiError { code: said["code"].as_str().unwrap_or("failed").into(), message: said["message"].as_str().map_or_else(|| format!("The computer answered {status}"), String::from), said: vec![] };
    if matches!(status.as_u16(), 408 | 421 | 429 | 502 | 503 | 504) { Stop::Again(e) } else { Stop::Final(e) }
}

/// Whether trying again by itself may help.
fn passes(e: ApiError) -> Stop {
    if matches!(e.code.as_str(), "unreachable" | "local_network") { Stop::Again(e) } else { Stop::Final(e) }
}

/// Where an upload stands; None when the computer doesn't know it any more.
async fn stands(link: &Link, base: &str, id: &str) -> Result<Option<Value>, Stop> {
    match link.call(Method::GET, &format!("{base}/uploads/{id}"), &[], None).await.map_err(passes)? {
        (s, at) if s.is_success() => Ok(Some(at)),
        (_, said) if said["code"] == "unknown_upload" => Ok(None),
        (s, said) => Err(refused(s, &said)),
    }
}

impl Queue {
    fn take_in(&self, id: &str, given: &Given, going: &Going) {
        let mut now = self.now.lock();
        for (n, (file, way)) in given.files.iter().zip(&going.files).enumerate() {
            let known = now.jobs.iter().any(|j| j.gift == id && j.n == n && !*j.ended.lock());
            if way.ended.is_none() && !known {
                now.jobs.push(Arc::new(Job { gift: id.into(), n, file: file.clone(), sent: AtomicU64::new(0), ended: Mutex::new(false) }));
            }
        }
    }

    /// Has what waits sent, now rather than when its turn comes.
    pub(crate) fn kick(&'static self) {
        self.wake.notify_waiters();
        let mut now = self.now.lock();
        if now.running || now.jobs.iter().all(|j| *j.ended.lock()) {
            return;
        }
        now.running = true;
        now.moved = Some(Instant::now());
        drop(now);
        self.changed.notify_one();
        client::runtime().spawn(self.run());
    }

    /// Waits until everything is through, or for as long as something moves and `patience` more. Answers whether nothing is left to send.
    pub(crate) async fn settled(&self, patience: Duration) -> bool {
        loop {
            {
                let now = self.now.lock();
                if !now.running {
                    return true;
                }
                if now.moved.is_none_or(|t| t.elapsed() > patience) {
                    return false;
                }
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    fn moved(&self) {
        let mut now = self.now.lock();
        now.held = None;
        now.moved = Some(Instant::now());
        drop(now);
        self.changed.notify_one();
    }

    fn held(&self, e: &ApiError) {
        self.now.lock().held = Some(e.code.clone());
        self.changed.notify_one();
    }

    async fn run(&'static self) {
        let mut links: Vec<(String, Arc<Link>)> = vec![];
        let mut going = FuturesUnordered::new();
        let mut begun: HashSet<(String, usize)> = HashSet::new();
        loop {
            let woken = self.wake.notified();
            tokio::pin!(woken);
            // from here on, so a file added while the next ones are chosen isn't missed
            woken.as_mut().enable();
            let next: Vec<Arc<Job>> = {
                let mut now = self.now.lock();
                let next: Vec<Arc<Job>> = now.jobs.iter().filter(|j| !*j.ended.lock() && !begun.contains(&(j.gift.clone(), j.n))).take(AT_ONCE.saturating_sub(going.len())).cloned().collect();
                if next.is_empty() && going.is_empty() {
                    // whoever adds a file from here on begins anew
                    now.running = false;
                    now.held = None;
                    now.jobs.clear();
                    break;
                }
                next
            };
            for job in next {
                begun.insert((job.gift.clone(), job.n));
                let link = self.link_for(&job, &mut links);
                going.push(async move {
                    let end = match link {
                        Ok((place, link)) => self.bring(&job, &place, &link).await,
                        Err(e) => End::Failed(json!(e)),
                    };
                    (job, end)
                });
            }
            let (job, end) = tokio::select! {
                Some(done) = going.next() => done,
                _ = &mut woken => continue,
            };
            // one the person stopped is noted already
            if !*job.ended.lock() {
                if let End::Failed(e) = &end {
                    logging::warn(&format!("{} wasn't sent: {}", job.file.name, e["message"].as_str().unwrap_or("")));
                }
                if let Err(e) = note(&job.gift, job.n, |w| w.ended = Some(end)) {
                    logging::warn(&e);
                }
                *job.ended.lock() = true;
            }
            begun.remove(&(job.gift.clone(), job.n));
            self.moved();
        }
        self.changed.notify_one();
    }

    /// The library a file goes to and the way there, one for all files of a computer.
    fn link_for(&self, job: &Job, links: &mut Vec<(String, Arc<Link>)>) -> Result<(Place, Arc<Link>), ApiError> {
        let gone = || ApiError::said("not_listed", Said::new("errors.sending.notListed", Value::Null, "This library is no longer in your list. Add its computer again, then try again.".to_string()));
        let going: Going = read(&folder().join(&job.gift), "going.json").ok_or("These files are no longer there")?;
        let place = Place::named(&going.library).ok_or_else(gone)?;
        let computer = network::load().computer(&place.computer).cloned().ok_or_else(gone)?;
        // signed in anew, a computer gives another token
        let known = links.iter().find(|(token, _)| *token == computer.token).map(|(_, l)| l.clone());
        let link = known.unwrap_or_else(|| {
            let new = Link::new(&computer);
            links.push((computer.token.clone(), new.clone()));
            new
        });
        Ok((place, link))
    }

    /// Sends one file, however often the way there is lost.
    async fn bring(&self, job: &Job, place: &Place, link: &Link) -> End {
        let mut tries = 0u32;
        loop {
            if *job.ended.lock() {
                return End::Dropped;
            }
            match self.once(job, place, link, &mut tries).await {
                Ok(()) => return End::Added,
                Err(Stop::Final(e)) => return End::Failed(json!(e)),
                Err(Stop::Dropped) => return End::Dropped,
                Err(Stop::Again(e)) => {
                    self.held(&e);
                    let wait = RETRY_MOST.min(RETRY * 2u32.saturating_pow(tries.min(10))).mul_f64(0.7 + fastrand::f64() * 0.6);
                    tries += 1;
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = self.wake.notified() => {}
                    }
                }
            }
        }
    }

    /// One try, from where the last one got to.
    async fn once(&self, job: &Job, place: &Place, link: &Link, tries: &mut u32) -> Result<(), Stop> {
        let dir = folder().join(&job.gift);
        let base = format!("/l/{}", place.library);
        let going: Going = read(&dir, "going.json").ok_or_else(|| Stop::Final("These files are no longer there".into()))?;
        let mut id = going.files.get(job.n).and_then(|w| w.upload.clone());
        let mut at = match &id {
            Some(id) => stands(link, &base, id).await?,
            None => None,
        };
        if at.is_none() {
            let new = self.begin(job, &base, link, &going).await?;
            id = new["id"].as_str().map(String::from);
            // noted before the first piece, since an upload that ended isn't found by its key
            note(&job.gift, job.n, |w| w.upload = id.clone()).map_err(|e| Stop::Final(e.into()))?;
            at = Some(new);
        }
        let (id, mut at) = (id.unwrap_or_default(), at.unwrap_or_default());
        let mut size = PIECE_LEAST;
        loop {
            self.moved();
            *tries = 0;
            match at["state"].as_str() {
                Some("added") => {
                    job.sent.store(job.file.size, Ordering::Relaxed);
                    return Ok(());
                }
                Some("receiving") => {}
                Some("adding") => {
                    tokio::time::sleep(RETRY).await;
                    at = stands(link, &base, &id).await?.unwrap_or_default();
                    continue;
                }
                Some("cancelled") => return Err(Stop::Dropped),
                _ => return Err(Stop::Final(at["error"].as_str().unwrap_or("The computer couldn't add the file").to_string().into())),
            }
            if *job.ended.lock() {
                let _ = link.call(Method::DELETE, &format!("{base}/uploads/{id}"), &[], None).await;
                return Err(Stop::Dropped);
            }
            let from = at["offset"].as_u64().unwrap_or(0);
            job.sent.store(from, Ordering::Relaxed);
            let piece = Piece { path: dir.join(job.n.to_string()), from, to: (from + size).min(job.file.size) };
            let headers = [("content-type", "application/offset+octet-stream".to_string()), ("upload-offset", from.to_string())];
            let began = Instant::now();
            let sent = |n: u64| {
                job.sent.store(from + n, Ordering::Relaxed);
                self.moved();
            };
            at = match link.call(Method::PATCH, &format!("{base}/uploads/{id}"), &headers, Some((&piece, &sent))).await.map_err(passes)? {
                (s, at) if s.is_success() => at,
                // the answer to an earlier piece got lost
                (_, said) if said["code"] == "offset" => stands(link, &base, &id).await?.unwrap_or_default(),
                (s, said) => return Err(refused(s, &said)),
            };
            if piece.to - piece.from == size {
                let fits = size as f64 * PIECE_TIME.as_secs_f64() / began.elapsed().as_secs_f64().max(0.001);
                size = (fits as u64).clamp(PIECE_LEAST, (4 * size).min(PIECE_MOST));
            }
        }
    }

    /// Tells the library what comes. Names that are taken follow its settings where the person didn't choose.
    async fn begin(&self, job: &Job, base: &str, link: &Link, going: &Going) -> Result<Value, Stop> {
        let f = &job.file;
        let opened: Vec<(&'static str, String)> = going.opened.iter().map(|o| ("x-curio-opened", o.clone())).collect();
        let mut headers = vec![("content-type", "application/json".to_string())];
        headers.extend(opened);
        let (mut on_clash, mut skip_identical) = (going.on_clash.clone().unwrap_or("keep".into()), going.on_clash.is_some());
        if going.on_clash.is_none() {
            let plan = json!({"files": [{"name": f.name, "size": f.size, "path": []}], "folder": going.folder});
            match link.ask_with(Method::POST, &format!("{base}/call/upload_plan"), &headers, plan).await.map_err(passes)? {
                (s, plan) if s.is_success() => match plan["policy"].as_str() {
                    // nobody is there to be asked, and nothing is lost by keeping both
                    Some("ask") | None => skip_identical = true,
                    Some(p) => on_clash = p.into(),
                },
                (s, said) => return Err(lost_folder(going).filter(|_| said["code"] == "reopened").unwrap_or_else(|| refused(s, &said))),
            }
        }
        let what = json!({"key": format!("shared {} {}", job.gift, job.n), "name": f.name, "size": f.size, "modified": f.modified, "folder": going.folder, "path": [], "onClash": on_clash, "skipIdentical": skip_identical});
        match link.ask_with(Method::POST, &format!("{base}/uploads"), &headers, what).await.map_err(passes)? {
            (s, at) if s.is_success() => Ok(at),
            (s, said) => Err(lost_folder(going).filter(|_| said["code"] == "reopened" || (said["code"] == "bad_request" && going.folder.is_some())).unwrap_or_else(|| refused(s, &said))),
        }
    }

    /// What is on its way and what didn't get there, for those who show it.
    pub(crate) fn state(&self) -> Value {
        let now = self.now.lock();
        let ended = |j: &&Arc<Job>| *j.ended.lock();
        let bytes: u64 = now.jobs.iter().map(|j| j.file.size).sum();
        let sent: u64 = now.jobs.iter().map(|j| if *j.ended.lock() { j.file.size } else { j.sent.load(Ordering::Relaxed) }).sum();
        let at = now.jobs.iter().find(|j| !*j.ended.lock());
        let (files, done, name, held) = (now.jobs.len(), now.jobs.iter().filter(ended).count(), at.map(|j| j.file.name.clone()), now.held.clone().map(|h| if h == "local_network" { "local_network" } else { "unreachable" }));
        drop(now);
        json!({"files": files, "done": done, "bytes": bytes, "sent": sent, "name": name.unwrap_or_default(), "waiting": held, "failed": failed()})
    }

    /// Stops everything that isn't through.
    pub(crate) fn cancel(&self) {
        let left: Vec<Arc<Job>> = self.now.lock().jobs.iter().filter(|j| !*j.ended.lock()).cloned().collect();
        for job in left {
            *job.ended.lock() = true;
            if let Err(e) = note(&job.gift, job.n, |w| w.ended = Some(End::Dropped)) {
                logging::warn(&e);
            }
        }
        self.wake.notify_waiters();
        self.changed.notify_one();
    }
}

/// The folder chosen can't be told any more, because the library was replaced meanwhile or the folder deleted. A second try goes without it.
fn lost_folder(going: &Going) -> Option<Stop> {
    going.folder?;
    let said = Said::new("errors.sending.folder", Value::Null, "The folder chosen for this file can't be found any more. Try again to add the file to the library's top level.".to_string());
    Some(Stop::Final(ApiError::said("no_folder", said)))
}

/// The files that didn't get there, by `<gift>.<number>`.
fn failed() -> Vec<Value> {
    let mut out = vec![];
    for (id, given) in gifts() {
        let Some(going) = read::<Going>(&folder().join(&id), "going.json") else { continue };
        let name = Place::named(&going.library).and_then(|p| network::load().library(&p).map(|l| l.name.clone())).unwrap_or_default();
        for (n, (f, w)) in given.files.iter().zip(&going.files).enumerate() {
            if let Some(End::Failed(e)) = &w.ended {
                out.push(json!({"id": format!("{id}.{n}"), "name": f.name, "library": name, "error": e}));
            }
        }
    }
    out
}

/// What becomes of a file that failed: `retry` sends it again, else it is forgotten.
pub(crate) fn settle(id: &str, retry: bool) -> Result<(), String> {
    let (gift_id, n) = id.rsplit_once('.').and_then(|(g, n)| Some((g, n.parse::<usize>().ok()?))).ok_or("There is no such file")?;
    let dir = gift(gift_id)?;
    if !retry {
        note(gift_id, n, |w| w.ended = Some(End::Dropped))?;
        QUEUE.changed.notify_one();
        return Ok(());
    }
    {
        let _one = WRITING.lock();
        let mut going: Going = read(&dir, "going.json").ok_or("These files are no longer there")?;
        let way = going.files.get_mut(n).ok_or("There is no such file")?;
        let folder_gone = matches!(&way.ended, Some(End::Failed(e)) if e["code"] == "no_folder");
        way.ended = None;
        if folder_gone {
            (going.folder, going.opened) = (None, None);
        }
        save(&dir, &going)?;
    }
    let (given, going) = (read::<Given>(&dir, "share.json"), read::<Going>(&dir, "going.json"));
    if let (Some(given), Some(going)) = (given, going) {
        QUEUE.take_in(gift_id, &given, &going);
    }
    QUEUE.kick();
    Ok(())
}

/// Whether anything waits to be sent.
pub(crate) fn any() -> bool {
    !QUEUE.now.lock().jobs.iter().all(|j| *j.ended.lock())
}
