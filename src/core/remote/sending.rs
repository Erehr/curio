//! Files this device was given for a library, of another computer or its own. Each gift is a folder under `shared/`: its files, named by their numbers, `share.json`, written once all of them are there, and `going.json` once the person said where they go. From then on they are sent as the uploads a page makes (`uploads`), however often the program ends in between, and the folder goes when nothing of it is left.

use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::Method;
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::Notify;

use crate::core::api::ApiError;
use crate::core::config::load_config;
use crate::core::import::notices::{self, Kind, Notice};
use crate::core::remote::client::{self, Link};
use crate::core::remote::here::{self, HERE};
use crate::core::remote::network::{self, Place};
use crate::core::remote::pushing::{passes, pause, push, refused, stands, Source, Stop};
use crate::core::said::Said;
use crate::core::system::{app_dirs, filesystem, logging};

const AT_ONCE: usize = 3;
/// The code of an error that says that nothing can be written here.
const FULL: &str = "storage";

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

impl Going {
    /// Nothing of it is left to send, nor to be told of.
    fn is_through(&self) -> bool {
        self.files.iter().all(|w| matches!(w.ended, Some(End::Added | End::Dropped)))
    }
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

/// Drops the gifts whose copying was cut short, before any is received, and those that are through.
pub(crate) fn tidy() {
    for e in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
        if !e.path().join("share.json").exists() || read::<Going>(&e.path(), "going.json").is_some_and(|g| g.is_through()) {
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

/// Sends the files of a gift to the library at `place`.
pub(crate) fn send(id: &str, place: &Place, folder: Option<i64>, opened: Option<String>, on_clash: Option<String>) -> Result<(), String> {
    let dir = gift(id)?;
    let given: Given = read(&dir, "share.json").ok_or("These files are no longer there")?;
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
    /// `Going::library`
    library: String,
    /// How many of its bytes are there.
    sent: AtomicU64,
    /// What became of it, with its id there: from then on nothing of it is sent.
    end: Mutex<Option<(End, Option<String>)>>,
    /// That is noted too, so it is through.
    over: AtomicBool,
}

impl Job {
    fn computer(&self) -> &str {
        self.library.split_once('.').map_or("", |(computer, _)| computer)
    }

    fn is_over(&self) -> bool {
        self.over.load(Ordering::Relaxed)
    }
}

/// What gets no further now.
struct Waits {
    /// An error's `code`.
    code: String,
    until: Instant,
    tries: u32,
}

impl Waits {
    /// After one more try that came to nothing. Of several at once only the first counts.
    fn after(before: Option<Waits>, code: &str) -> Waits {
        match before {
            Some(w) if w.until > Instant::now() => w,
            w => {
                let tries = w.map_or(0, |w| w.tries + 1);
                Waits { code: code.into(), until: Instant::now() + pause(tries), tries }
            }
        }
    }
}

/// A file that is through, to be told of.
struct Told {
    library: String,
    name: String,
    item: Option<String>,
    error: Option<String>,
}

#[derive(Default)]
struct Now {
    /// The files since the queue was last empty, those that went among them.
    jobs: Vec<Arc<Job>>,
    running: bool,
    /// The computers that can't be reached. Their files wait without holding up others.
    away: HashMap<String, Waits>,
    /// Nothing can be noted here, as on a full phone, so nothing else begins.
    full: Option<Waits>,
    /// When something last moved.
    moved: Option<Instant>,
    told: Vec<Told>,
}

impl Now {
    /// The files to begin with beside those on their way, and when there may be others. Each computer gets its turn; one that was away is tried with a single file.
    fn next(&self, begun: &[Arc<Job>]) -> (Vec<Arc<Job>>, Option<Instant>) {
        let at = Instant::now();
        let most = self.full.as_ref().map_or(AT_ONCE, |f| usize::from(f.until <= at));
        let mut all = begun.to_vec();
        while all.len() < most {
            let busy = |j: &Job| all.iter().filter(|b| b.computer() == j.computer()).count();
            let may = |j: &&Arc<Job>| j.end.lock().is_none() && !all.iter().any(|b| Arc::ptr_eq(b, j)) && self.away.get(j.computer()).is_none_or(|w| w.until <= at && busy(j) == 0);
            let Some(next) = self.jobs.iter().filter(may).min_by_key(|j| busy(j)).cloned() else { break };
            all.push(next);
        }
        let later = self.away.values().chain(&self.full).map(|w| w.until).filter(|t| *t > at).min();
        (all.split_off(begun.len()), later)
    }

    /// Why nothing moves, an error's `code`.
    fn held(&self) -> Option<&str> {
        if let Some(f) = &self.full {
            return Some(&f.code);
        }
        let mut left = self.jobs.iter().filter(|j| !j.is_over()).map(|j| self.away.get(j.computer()));
        let first = left.next()??;
        left.all(|w| w.is_some()).then_some(&first.code)
    }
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

/// Changes how far a file of a gift is; the folder goes with the last one that is through. Answers whether the gift is still there.
fn note(gift: &str, n: usize, f: impl FnOnce(&mut Way)) -> Result<bool, String> {
    let _one = WRITING.lock();
    let dir = folder().join(gift);
    let Some(mut going) = read::<Going>(&dir, "going.json") else { return Ok(false) };
    let Some(way) = going.files.get_mut(n) else { return Ok(false) };
    f(way);
    let through = matches!(way.ended, Some(End::Added | End::Dropped));
    // which a full phone can still do
    if going.is_through() && std::fs::remove_dir_all(&dir).is_ok() {
        return Ok(true);
    }
    save(&dir, &going)?;
    if through {
        let _ = std::fs::remove_file(dir.join(n.to_string()));
    }
    Ok(true)
}

fn not_there() -> ApiError {
    "These files are no longer there".into()
}

/// One file's way there, as `push` sends it.
struct Sending<'a> {
    queue: &'a Queue,
    job: &'a Job,
}

impl Source for Sending<'_> {
    fn size(&self) -> u64 {
        self.job.file.size
    }

    async fn read(&self, from: u64, to: u64) -> Result<Bytes, Stop> {
        let path = folder().join(&self.job.gift).join(self.job.n.to_string());
        let read = async {
            let mut f = tokio::fs::File::open(&path).await?;
            f.seek(SeekFrom::Start(from)).await?;
            let mut bytes = vec![0; (to - from) as usize];
            f.read_exact(&mut bytes).await.map(|_| bytes.into())
        };
        read.await.map_err(|e: std::io::Error| Stop::Final(format!("{} can't be read: {e}", path.display()).into()))
    }

    fn went(&self, sent: u64) {
        self.job.sent.store(sent, Ordering::Relaxed);
        self.queue.now.lock().away.remove(self.job.computer());
        self.queue.moved();
    }

    fn stopped(&self) -> bool {
        self.job.end.lock().is_some()
    }
}

impl Queue {
    fn take_in(&self, id: &str, given: &Given, going: &Going) {
        let mut now = self.now.lock();
        for (n, (file, way)) in given.files.iter().zip(&going.files).enumerate() {
            let known = now.jobs.iter().any(|j| j.gift == id && j.n == n && !j.is_over());
            if way.ended.is_none() && !known {
                now.jobs.push(Arc::new(Job { gift: id.into(), n, file: file.clone(), library: going.library.clone(), sent: AtomicU64::new(0), end: Mutex::new(None), over: AtomicBool::new(false) }));
            }
        }
    }

    /// Has what waits sent, now rather than when its turn comes.
    pub(crate) fn kick(&'static self) {
        let mut now = self.now.lock();
        let Now { away, full, .. } = &mut *now;
        away.values_mut().chain(full).for_each(|w| w.until = Instant::now());
        self.wake.notify_waiters();
        if now.running || now.jobs.iter().all(|j| j.is_over()) {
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
        self.now.lock().moved = Some(Instant::now());
        self.changed.notify_one();
    }

    async fn run(&'static self) {
        let mut links: Vec<(String, Arc<Link>)> = vec![];
        let mut going = FuturesUnordered::new();
        let mut begun: Vec<Arc<Job>> = vec![];
        loop {
            let woken = self.wake.notified();
            tokio::pin!(woken);
            // from here on, so a file added while the next ones are chosen isn't missed
            woken.as_mut().enable();
            let unnoted: Vec<Arc<Job>> = { let now = self.now.lock(); now.jobs.iter().filter(|j| !j.is_over() && j.end.lock().is_some() && now.full.as_ref().is_none_or(|f| f.until <= Instant::now())).cloned().collect() };
            for job in unnoted {
                self.finish(&job);
            }
            let (next, later) = {
                let mut now = self.now.lock();
                if begun.is_empty() && now.jobs.iter().all(|j| j.is_over()) {
                    // whoever adds a file from here on begins anew
                    *now = Now::default();
                    break;
                }
                now.next(&begun)
            };
            for job in next {
                begun.push(job.clone());
                let link = self.link_for(&job, &mut links);
                going.push(async move {
                    let done = match link {
                        Ok((place, link)) => self.bring(&job, &place, &link).await,
                        Err(e) => Err(Stop::Final(e)),
                    };
                    (job, done)
                });
            }
            let (job, done) = tokio::select! {
                Some(done) = going.next() => done,
                _ = &mut woken => continue,
                _ = tokio::time::sleep_until(later.unwrap_or_else(Instant::now).into()), if later.is_some() => continue,
            };
            begun.retain(|b| !Arc::ptr_eq(b, &job));
            let end = match done {
                Ok(item) => (End::Added, item),
                Err(Stop::Final(e)) => (End::Failed(json!(e)), None),
                Err(Stop::Dropped) => (End::Dropped, None),
                Err(Stop::Again(e)) => {
                    if e.code != FULL {
                        let mut now = self.now.lock();
                        let before = now.away.remove(job.computer());
                        now.away.insert(job.computer().into(), Waits::after(before, &e.code));
                    }
                    self.changed.notify_one();
                    continue;
                }
            };
            // one the person stopped has its end
            job.end.lock().get_or_insert(end);
            self.finish(&job);
        }
        self.changed.notify_one();
    }

    /// Notes what became of a file, after which it is through. While that can't be written it is tried again and again.
    fn finish(&self, job: &Job) {
        let Some((end, item)) = job.end.lock().clone().filter(|_| !job.is_over()) else { return };
        if self.note(job, |w| w.ended = Some(end.clone())).is_err() {
            return;
        }
        job.over.store(true, Ordering::Relaxed);
        let mut now = self.now.lock();
        let error = match &end {
            End::Failed(e) => Some(e["message"].as_str().unwrap_or_default().to_string()),
            _ => None,
        };
        if let Some(e) = &error {
            logging::warn(&format!("{} wasn't sent: {e}", job.file.name));
        }
        if !matches!(end, End::Dropped) {
            now.told.push(Told { library: job.library.clone(), name: job.file.name.clone(), item, error });
        }
        // each library's files are told of once none is left, whatever others wait for
        let last = now.jobs.iter().all(|j| j.library != job.library || j.is_over());
        let (these, rest) = std::mem::take(&mut now.told).into_iter().partition(|t| last && t.library == job.library);
        now.told = rest;
        drop(now);
        self.moved();
        tell_of(&job.library, these);
    }

    /// `note`, which says here that nothing can be written, or can again.
    fn note(&self, job: &Job, f: impl FnOnce(&mut Way)) -> Result<bool, Stop> {
        let noted = note(&job.gift, job.n, f);
        let mut now = self.now.lock();
        now.full = match &noted {
            Ok(_) => None,
            Err(_) => Some(Waits::after(now.full.take(), FULL)),
        };
        noted.map_err(|e| {
            logging::warn(&e);
            Stop::Again(ApiError::new(FULL, e))
        })
    }

    /// The library a file goes to and the way there, one for all files of a computer.
    fn link_for(&self, job: &Job, links: &mut Vec<(String, Arc<Link>)>) -> Result<(Place, Arc<Link>), ApiError> {
        let gone = || ApiError::said("not_listed", Said::new("errors.sending.notListed", Value::Null, "This library is no longer in the list. Add its computer again, then try again.".to_string()));
        let place = Place::named(&job.library).ok_or_else(gone)?;
        let computer = if place.computer == HERE { here::computer() } else { network::load().computer(&place.computer).cloned().ok_or_else(gone)? };
        // signed in anew, a computer gives another token
        let known = links.iter().find(|(token, _)| *token == computer.token).map(|(_, l)| l.clone());
        let link = known.unwrap_or_else(|| {
            let new = Link::new(&computer);
            links.push((computer.token.clone(), new.clone()));
            new
        });
        Ok((place, link))
    }

    /// Sends one file, from where the last try got to, and answers its id there.
    async fn bring(&self, job: &Job, place: &Place, link: &Link) -> Result<Option<String>, Stop> {
        let file = Sending { queue: self, job };
        let dir = folder().join(&job.gift);
        let base = format!("/l/{}", place.library);
        let going: Going = read(&dir, "going.json").ok_or_else(|| Stop::Final(not_there()))?;
        let id = going.files.get(job.n).and_then(|w| w.upload.clone());
        let known = match &id {
            Some(id) => stands(link, &base, id).await?,
            None => None,
        };
        // one the library couldn't add is asked for once more under its key, which has it tried again with what is there
        let at = match known.filter(|at| at["state"] != "failed") {
            Some(at) => at,
            None => {
                let new = self.begin(job, &base, link, &going).await?;
                // noted before the first piece, since an upload that ended isn't found by its key
                if !self.note(job, |w| w.upload = new["id"].as_str().map(String::from))? {
                    return Err(Stop::Final(not_there()));
                }
                new
            }
        };
        // dropped there meanwhile, it begins anew
        let at = push(link, &base, at, &file).await?.ok_or_else(|| Stop::Again("The upload was forgotten".into()))?;
        match at["state"].as_str() {
            Some("added") => {
                job.sent.store(job.file.size, Ordering::Relaxed);
                Ok(at["item"].as_str().map(String::from))
            }
            Some("cancelled") => Err(Stop::Dropped),
            _ => Err(Stop::Final(at["error"].as_str().unwrap_or("The computer couldn't add the file").to_string().into())),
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
        let bytes: u64 = now.jobs.iter().map(|j| j.file.size).sum();
        let sent: u64 = now.jobs.iter().map(|j| if j.is_over() { j.file.size } else { j.sent.load(Ordering::Relaxed) }).sum();
        let left = || now.jobs.iter().filter(|j| !j.is_over());
        // one that moves rather than one that waits
        let at = left().find(|j| !now.away.contains_key(j.computer())).or_else(|| left().next());
        let (files, done, name) = (now.jobs.len(), now.jobs.len() - left().count(), at.map(|j| j.file.name.clone()));
        let held = now.held().map(|h| if [FULL, "local_network"].contains(&h) { h } else { "unreachable" }.to_string());
        drop(now);
        json!({"files": files, "done": done, "bytes": bytes, "sent": sent, "name": name.unwrap_or_default(), "waiting": held, "failed": failed()})
    }

    /// Stops everything that isn't through.
    pub(crate) fn cancel(&self) {
        let left: Vec<Arc<Job>> = self.now.lock().jobs.iter().filter(|j| !j.is_over()).cloned().collect();
        for job in left {
            let new = { let mut end = job.end.lock(); let new = end.is_none(); end.get_or_insert((End::Dropped, None)); new };
            if new {
                self.finish(&job);
            }
        }
        self.wake.notify_waiters();
        self.changed.notify_one();
    }
}

/// The folder chosen can't be told any more, because the library was replaced meanwhile or the folder deleted. A second try goes without it.
fn lost_folder(going: &Going) -> Option<Stop> {
    going.folder?;
    let said = Said::new("errors.sending.folder", Value::Null, "The destination folder no longer exists. Try again to add the file to the library's top level.".to_string());
    Some(Stop::Final(ApiError::said("no_folder", said)))
}

/// Has a library's files that got there and those that didn't told of in a notification. A library kept here tells of what it took in itself.
fn tell_of(library: &str, these: Vec<Told>) {
    let Some(place) = Place::named(library) else { return };
    let here = place.computer == HERE;
    let path = if here { load_config().library_ids.into_iter().find(|(_, id)| *id == place.library).map(|l| l.0).unwrap_or_default() } else { place.folder() };
    let (failed, added): (Vec<_>, Vec<_>) = these.into_iter().partition(|t| t.error.is_some());
    let errors: Vec<String> = failed.into_iter().map(|t| format!("{}: {}", t.name, t.error.unwrap_or_default())).collect();
    let notice = |kind, items, names, errors| Notice { kind, library: path.clone(), items, names, folder: None, folder_id: None, errors, of: None, again: vec![] };
    if !added.is_empty() && !here {
        let (names, items): (Vec<String>, Vec<Option<String>>) = added.into_iter().map(|t| (t.name, t.item)).unzip();
        notices::post(notice(Kind::Added, items.into_iter().flatten().collect(), names, vec![]));
    }
    if !errors.is_empty() {
        notices::post(notice(Kind::Failed, vec![], vec![], errors));
    }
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
        note(gift_id, n, |w| w.ended = Some(End::Dropped)).map(drop)?;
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
    !QUEUE.now.lock().jobs.iter().all(|j| j.is_over())
}
