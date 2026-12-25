//! Copies and moves items with all they have between two libraries of which at least one is on another computer. Both ends answer as a library does to any device (`transfers`, `uploads`), a library of this computer too, so every direction goes the same way. Between two libraries of one other computer that one does it by itself.
//! A transfer is noted in `transfers/` beside the settings: `<id>.json` says what is to go and `<id>.log` what became of it. One whose process ended is gone on with by the next (`go_on`), and nothing arrives twice: an item gets its id there from the transfer's.

use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::{header, Method, StatusCode};
use base64::prelude::{Engine, BASE64_STANDARD};
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{watch, Notify};
use tokio_util::sync::CancellationToken;

use crate::core::api::{same_path, ApiError};
use crate::core::import::parcels::{Content, Listed, ListedFolder, Parcel};
use crate::core::import::transfer::TransferFolder;
use crate::core::library::instance;
use crate::core::model::{now_ms, uid_bytes};
use crate::core::remote::auto_transfer;
use crate::core::remote::client::{runtime, Link};
use crate::core::remote::keeper;
use crate::core::remote::network::{self, Place};
use crate::core::remote::pushing::{passes, pause, push, refused, Source, Stop};
use crate::core::remote::transfers::{Folder, Moved, Packed, Rule, Was};
use crate::core::said::Said;
use crate::core::system::{app_dirs, filesystem, logging, rest};

const AT_ONCE: usize = 3;
/// An item from this size on is asked room for before it is packed, which reads all of it.
const LARGE: u64 = 64 << 20;
/// How often an item that changes on its way is packed anew.
const PACKED: usize = 3;
/// Originals are taken away so many at a time, or after so long.
const TAKEN_AT_ONCE: usize = 50;
const TAKEN_EVERY: Duration = Duration::from_secs(2);
/// How long a caller waits for a transfer that gets no further.
const PATIENCE: Duration = Duration::from_secs(60);
/// How often one that waits for a network that costs nothing looks for it.
const COSTS: Duration = Duration::from_secs(3);
/// Folders are sent together up to this size.
const FOLDERS_AT_ONCE: usize = 4 << 20;

// ---------------------------------------------------------------- one item

/// A library as a transfer reaches it.
pub(crate) struct Library {
    link: Arc<Link>,
    id: String,
}

/// Who follows an item on its way.
pub(super) trait Hears: Sync {
    /// All its files together.
    fn weighs(&self, _bytes: u64) {}
    fn went(&self, _bytes: u64) {}
    fn stopped(&self) -> bool {
        false
    }
    /// Whether it may go on now.
    fn may(&self) -> Result<(), ApiError> {
        Ok(())
    }
}

pub(super) struct Unheard;

impl Hears for Unheard {}

/// An item to be brought.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Errand {
    uid: String,
    /// The id it gets.
    becomes: String,
    /// The folders it goes with.
    folders: Vec<String>,
    /// `Handed::into`
    #[serde(default)]
    into: Option<String>,
    #[serde(default)]
    by_itself: Option<ByItself>,
    moving: bool,
    drop_fields: Vec<String>,
    /// `Handed::known`.
    known: i64,
}

/// What a transfer has that an entry of `auto_transfer` began.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct ByItself {
    pub(super) entry: String,
    /// `Entry::saved` then.
    pub(super) saved: i64,
    /// Added to what arrives.
    pub(super) tags: Vec<String>,
    /// Whether the folders assets are in come along.
    pub(super) folders: bool,
    /// What an asset has to be in as it goes, whatever it was in as the transfer began.
    #[serde(default)]
    pub(super) rule: Option<Rule>,
}

impl ByItself {
    /// The details of an asset of the library `from` as they are to arrive: it won't go back there by itself.
    fn mark(&self, meta: &mut Value, from: &str) {
        for (key, more) in [("tags", self.tags.as_slice()), ("origins", &[from.to_string()])] {
            let mut list: Vec<Value> = meta[key].as_array().cloned().unwrap_or_default();
            list.extend(more.iter().map(|m| json!(m)));
            meta[key] = json!(list);
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Came {
    Arrived(Receipt),
    Left(Left),
}

/// What a library said it has: an item as it was then, by which its original may go.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Receipt {
    /// Its id there, which is another when it was there before.
    item: String,
    /// When its files there last changed as they had come, by that computer's clock. Not known of those it had before.
    #[serde(default)]
    there: Vec<i64>,
    #[serde(flatten)]
    was: Packed,
}

/// Why an item didn't go, as `transfer::Kept` says it between libraries of one computer.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Left {
    /// `fields`, `exists`, `changed` or `failed`.
    pub(crate) reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<ApiError>,
}

impl Left {
    fn failed(e: ApiError) -> Left {
        Left { reason: "failed".into(), fields: vec![], error: Some(e) }
    }
}

pub(super) fn said(code: &str, id: &str, args: Value, text: String) -> ApiError {
    ApiError::said(code, Said::new(id, args, text))
}

/// Whether a library may answer otherwise by itself: its computer comes back, or its drive or another process gives it free.
fn waits(e: ApiError) -> Stop {
    if matches!(e.code.as_str(), "busy" | "library_closed" | "library_offline" | "library_unavailable" | "lost") { Stop::Again(e) } else { passes(e) }
}

fn changing() -> ApiError {
    said("changed", "errors.transfer.changing", Value::Null, "The file changed during the transfer".into())
}

impl Library {
    pub(super) fn new(link: Arc<Link>, id: String) -> Library {
        Library { link, id }
    }

    fn base(&self) -> String {
        format!("/l/{}", self.id)
    }

    /// Asks one of its `transfer/` routes.
    pub(super) async fn ask(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value, Stop> {
        let name = self.link.name();
        let old = |e: ApiError| if e.code == "missing" { said("version", "errors.transfer.updateThere", json!({"computer": name}), format!("{name} runs an older version of Curio. Update it to transfer assets to or from its libraries.")) } else { e };
        let got = self.link.whole(method, &format!("{}/transfer/{path}", self.base()), body).await.map_err(|e| waits(old(e)))?;
        let mut answer: Value = serde_json::from_slice(&got).map_err(|e| Stop::Final(e.to_string().into()))?;
        match answer.get_mut("error").map(Value::take) {
            Some(e) => Err(waits(serde_json::from_value(e).unwrap_or_else(|e| e.to_string().into()))),
            None => Ok(answer),
        }
    }

    /// How it stands before anything comes to it (`transfers::folders`), with the name of the folder `into`, which has to be there.
    pub(super) async fn ready(&self, into: Option<&str>) -> Result<Value, Stop> {
        let there = self.ask(Method::POST, &into.map_or("folders".into(), |f| format!("folders?into={f}")), Some(json!([]))).await?;
        if into.is_some() && !there["into"].is_string() { Err(Stop::Final(no_folder())) } else { Ok(there) }
    }

    /// The lists of its sidebar, and its id.
    pub(super) async fn sidebar(&self) -> Result<Value, Stop> {
        let mut side = self.link.answer(Method::POST, &format!("{}/call/sidebar", self.base()), Some(json!({}))).await.map_err(waits)?;
        side["id"] = json!(self.id);
        Ok(side)
    }

    /// Bytes of one of its files.
    async fn read(&self, path: &str, range: Option<(u64, u64)>, into: &mut Vec<u8>) -> Result<(), ApiError> {
        let headers: Vec<_> = range.map(|(from, to)| (header::RANGE, format!("bytes={from}-{}", to - 1))).into_iter().collect();
        let mut parts = self.link.begin(Method::GET, &format!("{}/transfer/{path}", self.base()), None, &headers).await?.into_body().into_data_stream();
        while let Some(part) = self.link.go_on(&mut parts).await? {
            into.extend_from_slice(&part);
        }
        Ok(())
    }
}

/// The files of a parcel as they lie in the library it is from.
struct Files<'a, H> {
    from: &'a Library,
    uid: &'a str,
    files: &'a [Content],
    hears: &'a H,
}

impl<H: Hears> Source for Files<'_, H> {
    fn size(&self) -> u64 {
        self.files.iter().map(|c| c.size).sum()
    }

    async fn read(&self, from: u64, to: u64) -> Result<Bytes, Stop> {
        self.hears.may().map_err(Stop::Again)?;
        let mut out = Vec::with_capacity((to - from) as usize);
        let mut began = 0;
        for (n, c) in self.files.iter().enumerate() {
            let (a, b) = (from.max(began), to.min(began + c.size));
            if a < b {
                self.from.read(&format!("file/{}/{n}", self.uid), Some((a - began, b - began)), &mut out).await.map_err(|e| match waits(e) {
                    // it is packed again, which says what is wrong with it
                    Stop::Final(_) => Stop::Again(changing()),
                    again => again,
                })?;
            }
            began += c.size;
        }
        if out.len() as u64 == to - from { Ok(out.into()) } else { Err(Stop::Again(changing())) }
    }

    fn went(&self, sent: u64) {
        self.hears.went(sent);
    }

    fn stopped(&self) -> bool {
        self.hears.stopped()
    }
}

/// Brings one item to another library. Asked again after it was cut short it goes on, or finds the item there.
pub(super) async fn bring(from: &Library, to: &Library, errand: &Errand, hears: &impl Hears) -> Result<Came, Stop> {
    for _ in 0..PACKED {
        let all = errand.by_itself.as_ref().is_some_and(|b| b.folders);
        let rule = errand.by_itself.as_ref().and_then(|b| b.rule.as_ref());
        let parcel = from.ask(Method::POST, &format!("item/{}", errand.uid), Some(json!({"folders": errand.folders, "all": all, "rule": rule}))).await?;
        let mut parcel: Parcel = serde_json::from_value(parcel).map_err(|e| Stop::Final(e.to_string().into()))?;
        if let Some(b) = &errand.by_itself {
            b.mark(&mut parcel.item.meta, &from.id);
        }
        let source = Files { from, uid: &errand.uid, files: &parcel.files, hears };
        hears.weighs(source.size());
        let handed = json!({"id": errand.becomes, "parcel": parcel, "moving": errand.moving, "dropFields": errand.drop_fields, "known": errand.known, "into": errand.into});
        let what = json!({"key": errand.becomes, "name": parcel.item.name, "size": source.size(), "handed": handed});
        let begun = to.link.ask_with(Method::POST, &format!("{}/uploads", to.base()), &[("content-type", "application/json".into())], what).await.map_err(waits)?;
        let at = match begun {
            (s, at) if s.is_success() => at,
            (StatusCode::INSUFFICIENT_STORAGE, _) => return Ok(Came::Left(Left::failed(no_space()))),
            (s, e) => return Err(refused(s, &e)),
        };
        let at = match push(&to.link, &to.base(), at, &source).await {
            Ok(Some(at)) => at,
            Ok(None) => continue,
            Err(Stop::Final(e)) if e.code == "no_space" => return Ok(Came::Left(Left::failed(no_space()))),
            Err(e) => return Err(e),
        };
        match at["state"].as_str() {
            // what the answer is about has to be the item as it is now, with files that were read back and are the same
            Some("added") if at["stamp"] == json!(parcel.stamp) && at["files"] == json!(parcel.files) => {
                let (own, pictures) = (parcel.own(), parcel.pictures());
                return Ok(Came::Arrived(Receipt { item: at["item"].as_str().unwrap_or(&errand.becomes).into(), there: serde_json::from_value(at["there"].clone()).unwrap_or_default(), was: Packed { stamp: parcel.stamp, files: parcel.files.into_iter().take(own).collect(), changed: parcel.changed, pictures } }));
            }
            Some("added") => {}
            // its files weren't what they were to be
            Some("kept") if at["kept"]["reason"] == "changed" => {}
            Some("kept") if at["kept"]["reason"] == "folder" => return Err(Stop::Final(no_folder())),
            Some("kept") => {
                let fields = serde_json::from_value(at["kept"]["fields"].clone()).unwrap_or_default();
                return Ok(Came::Left(Left { reason: at["kept"]["reason"].as_str().unwrap_or("failed").into(), fields, error: None }));
            }
            Some("cancelled") => return Err(Stop::Dropped),
            _ => return Ok(Came::Left(Left::failed(at["error"].as_str().unwrap_or("The library couldn't add it").into()))),
        }
    }
    Ok(Came::Left(Left::failed(changing())))
}

fn no_folder() -> ApiError {
    said("no_folder", "errors.transfer.noFolder", Value::Null, "The destination folder no longer exists".into())
}

fn no_space() -> ApiError {
    said("no_space", "errors.transfer.noSpace", Value::Null, "Not enough free space on the other library's drive".into())
}

// ---------------------------------------------------------------- a transfer

/// How a library of this computer is reached: the way to it and its id. The process holding it answers, started when there is none.
type Here = Box<dyn Fn(&Path) -> Result<(Arc<Link>, String), ApiError> + Send + Sync>;

static HERE: OnceLock<Here> = OnceLock::new();

/// Said once by the program that has libraries here, before it asks for any transfer.
pub(crate) fn set_here(here: Here) {
    let _ = HERE.set(here);
}

/// What is to go, as a window or the API asks for it. The libraries are named by their folders in the list.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Asked {
    pub(crate) from: PathBuf,
    pub(crate) to: PathBuf,
    /// The items, or with `folders` those of theirs that are to go; None for all.
    pub(crate) items: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) folders: Vec<String>,
    /// A folder there, by its uid.
    #[serde(default)]
    pub(crate) into: Option<String>,
    #[serde(default)]
    pub(crate) moving: bool,
    #[serde(default)]
    pub(crate) drop_fields: Vec<String>,
    /// For no window to say.
    #[serde(skip)]
    pub(crate) by_itself: Option<ByItself>,
}

/// `<id>.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Order {
    from: PathBuf,
    to: PathBuf,
    moving: bool,
    drop_fields: Vec<String>,
    /// The folders chosen, and those with all below them.
    roots: Vec<String>,
    folders: Vec<ListedFolder>,
    #[serde(default)]
    into: Option<String>,
    #[serde(default)]
    by_itself: Option<ByItself>,
    items: Vec<Listed>,
    at: i64,
}

/// A line of `<id>.log`; `n` numbers the order's items.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Line {
    /// Folders were made there, which had rows up to `known` before.
    Folders { made: usize, known: i64 },
    /// All of them are there; `lacking` numbers those that lack something the original has.
    Ready { lacking: Vec<usize> },
    /// They can't be made there.
    NoFolders { why: ApiError },
    /// It is there with all it had.
    Arrived { n: usize, receipt: Receipt },
    /// Its original was taken away.
    Gone { n: usize },
    Left { n: usize, why: Left },
    /// The person stopped it.
    Stopped,
    Over,
}

/// What became of an item so far.
#[derive(Clone)]
pub(super) enum End {
    Arrived(Receipt),
    Gone,
    Left(Left),
}

#[derive(Default)]
struct Told {
    ends: HashMap<usize, End>,
    made: usize,
    known: Option<i64>,
    ready: bool,
    lacking: Vec<usize>,
    no_folders: Option<ApiError>,
    stopped: bool,
    over: bool,
}

impl Told {
    fn hear(&mut self, line: Line) {
        match line {
            Line::Folders { made, known } => {
                self.made += made;
                self.known.get_or_insert(known);
            }
            Line::Ready { lacking } => (self.ready, self.lacking) = (true, lacking),
            Line::NoFolders { why } => self.no_folders = Some(why),
            Line::Arrived { n, receipt } => drop(self.ends.insert(n, End::Arrived(receipt))),
            Line::Gone { n } => drop(self.ends.insert(n, End::Gone)),
            Line::Left { n, why } => drop(self.ends.insert(n, End::Left(why))),
            Line::Stopped => self.stopped = true,
            Line::Over => self.over = true,
        }
    }
}

#[derive(Default)]
struct Now {
    /// Each item on its way: all its bytes, and those that are there.
    going: HashMap<usize, (u64, u64)>,
    /// Why nothing moves, and since when.
    waiting: Option<(ApiError, Instant)>,
}

pub(super) struct Run {
    pub(super) id: String,
    order: Order,
    log: Mutex<File>,
    told: Mutex<Told>,
    now: Mutex<Now>,
    /// The libraries it goes from and to, while they answer.
    open: Mutex<[Option<Arc<Library>>; 2]>,
    stop: CancellationToken,
    over: watch::Sender<bool>,
    /// Held while this process has the transfer.
    _lock: File,
}

static RUNS: Mutex<Vec<Arc<Run>>> = Mutex::new(Vec::new());

/// Something changed for those who show the transfers.
pub(crate) static CHANGED: LazyLock<Notify> = LazyLock::new(Notify::new);

fn folder() -> PathBuf {
    app_dirs::config_dir().join("transfers")
}

/// A step of a transfer, which can be taken again.
enum Step {
    Folders,
    Item(usize),
    /// Takes away the originals of these, and at `last` the folders left empty.
    Originals { ns: Vec<usize>, last: bool },
}

/// Another computer won't answer otherwise until the person does something.
pub(super) fn ends_all(code: &str) -> bool {
    matches!(code, "sign_in" | "not_shared" | "version" | "not_listed" | "no_folder" | "no_space_at_all")
}

/// The library at a folder of the list.
pub(super) async fn open(path: &Path) -> Result<Library, Stop> {
    if let Some(place) = Place::of(path) {
        let computer = network::load().there(&place).cloned().map_err(|e| Stop::Final(ApiError::new("not_listed", e)))?;
        return Ok(Library::new(Link::new(&computer), place.library));
    }
    let path = path.to_path_buf();
    let found = tokio::task::spawn_blocking(move || HERE.get().ok_or_else(|| ApiError::from("No library of this device can be used here"))?(&path)).await;
    let (link, id) = found.map_err(|e| Stop::Final(e.to_string().into()))?.map_err(waits)?;
    Ok(Library::new(link, id))
}

/// Whether one other computer has both libraries, and which.
fn same_computer(from: &Path, to: &Path) -> bool {
    Place::of(from).zip(Place::of(to)).is_some_and(|(a, b)| a.computer == b.computer)
}

pub(super) fn failure(stop: Stop) -> ApiError {
    match stop {
        Stop::Again(e) | Stop::Final(e) => e,
        Stop::Dropped => "The transfer was stopped".into(),
    }
}

/// Begins a transfer once both libraries answered. It then goes on by itself, whether anyone waits for it or not, and is named by the id this answers.
pub(crate) async fn start(asked: Asked) -> Result<String, ApiError> {
    if same_path(&asked.from, &asked.to) {
        return Err(said("bad_request", "errors.library.alreadyThere", Value::Null, "The items are already in that library".into()));
    }
    runtime().spawn(begin(asked)).await.map_err(|e| ApiError::from(e.to_string()))?.map_err(failure)
}

/// The same on the network's own runtime, saying what may pass by itself.
pub(super) async fn begin(asked: Asked) -> Result<String, Stop> {
    let (from, to) = (open(&asked.from).await?, open(&asked.to).await?);
    let list = from.ask(Method::POST, "list", Some(json!({"items": asked.items, "folders": asked.folders}))).await?;
    let read = |e: serde_json::Error| Stop::Final(e.to_string().into());
    let (items, folders): (Vec<Listed>, Vec<ListedFolder>) = (serde_json::from_value(list["items"].clone()).map_err(read)?, serde_json::from_value(list["folders"].clone()).map_err(read)?);
    if items.is_empty() && folders.is_empty() && asked.items.is_some_and(|i| !i.is_empty()) {
        return Err(Stop::Final(said("not_found", "errors.transfer.gone", Value::Null, "The asset no longer exists".into())));
    }
    // asked now, so that one that can't take anything says so at once
    let there = to.ready(asked.into.as_deref()).await?;
    let order = Order { from: asked.from, to: asked.to, moving: asked.moving, drop_fields: asked.drop_fields, roots: asked.folders, folders, into: asked.into, by_itself: asked.by_itself, items, at: now_ms() };
    let run = Run::new(order).map_err(|e| Stop::Final(format!("The transfer can't be noted: {e}").into()))?;
    run.note(Line::Folders { made: 0, known: there["known"].as_i64().unwrap_or(0) });
    let id = run.id.clone();
    RUNS.lock().push(run.clone());
    tokio::spawn(run.go());
    Ok(id)
}

/// Goes on with the transfers no process has any more, and begins those that begin by themselves. Called every few seconds by every process that stays.
pub(crate) fn go_on() {
    if HERE.get().is_none() {
        return;
    }
    auto_transfer::go_on();
    for e in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
        let path = e.path();
        let id = filesystem::stem_of(&path);
        if path.extension().is_none_or(|x| x != "json") || uid_bytes(&id).is_none() || RUNS.lock().iter().any(|r| r.id == id) {
            continue;
        }
        if let Some(run) = Run::again(&id) {
            logging::info(&format!("going on with a transfer of {} assets", run.order.items.len()));
            RUNS.lock().push(run.clone());
            if run.told.lock().over {
                CHANGED.notify_one();
            } else {
                runtime().spawn(run.go());
            }
        }
    }
}

/// Does a transfer for a caller who waits, and answers what became of it. One that gets no further for a while is left to go on by itself.
pub(crate) fn carry(asked: Asked) -> Result<Value, ApiError> {
    // in the words the API has for it
    let known = |e: ApiError| ApiError { code: match e.code.as_str() { "unreachable" | "local_network" => "library_offline", "bad_request" | "busy" | "library_closed" | "library_offline" => &e.code, _ => "failed" }.into(), ..e.clone() };
    runtime().block_on(async {
        let id = start(asked).await.map_err(known)?;
        let run = RUNS.lock().iter().find(|r| r.id == id).cloned().ok_or("The transfer ended")?;
        let mut over = run.over.subscribe();
        while tokio::time::timeout(Duration::from_secs(1), over.wait_for(|over| *over)).await.is_err() {
            if let Some((e, _)) = run.now.lock().waiting.clone().filter(|(_, since)| since.elapsed() > PATIENCE) {
                return Err(ApiError::new("busy", format!("{} What has not arrived goes on by itself once it can.", e.message)));
            }
        }
        let result = run.result();
        seen(&id);
        Ok(result)
    })
}

/// What a window asks of the transfers: `start` begins `what` and answers its id, `list` answers how far each of this process is, `stop` ends one and `seen` forgets one whose end the person was told.
pub(crate) async fn asked(op: &str, what: Option<Asked>, id: Option<String>) -> Result<Value, ApiError> {
    let id = id.unwrap_or_default();
    match op {
        "start" => return Ok(json!(start(what.ok_or("Nothing to copy was named")?).await?)),
        "list" => {}
        "stop" => stop(&id),
        // what became of one that began by itself is for `auto_transfer` to note
        "seen" if by_themselves().iter().all(|(_, r)| r.id != id) => seen(&id),
        "seen" => {}
        other => return Err(format!("unknown transfer op {other}").into()),
    }
    Ok(state())
}

/// The transfers of this process: how far each is, and what became of those nobody heard of yet.
pub(crate) fn state() -> Value {
    RUNS.lock().iter().map(|r| r.state()).collect()
}

/// The transfers of this process that entries of `auto_transfer` began, each with its entry's id.
pub(super) fn by_themselves() -> Vec<(String, Arc<Run>)> {
    RUNS.lock().iter().filter_map(|r| Some((r.order.by_itself.as_ref()?.entry.clone(), r.clone()))).collect()
}

/// Stops a transfer. What arrived stays there, the rest stays here. One that began by itself would begin again, so its entry is turned off.
pub(crate) fn stop(id: &str) {
    let Some(run) = RUNS.lock().iter().find(|r| r.id == id).cloned() else { return };
    if let Some(b) = &run.order.by_itself {
        auto_transfer::turn_off(&b.entry);
    }
    run.halt();
}

/// The person was told what became of an ended transfer.
pub(crate) fn seen(id: &str) {
    let mut runs = RUNS.lock();
    if let Some(at) = runs.iter().position(|r| r.id == id && r.told.lock().over) {
        drop(runs.remove(at));
        // the order first: without it there is no transfer
        for ext in ["json", "log", "lock"] {
            let _ = std::fs::remove_file(folder().join(format!("{id}.{ext}")));
        }
    }
    drop(runs);
    CHANGED.notify_one();
}

/// Whether anything is still on its way.
pub(crate) fn any() -> bool {
    RUNS.lock().iter().any(|r| !r.told.lock().over)
}

impl Run {
    fn with(id: String, order: Order, told: Told, lock: File) -> std::io::Result<Arc<Run>> {
        let log = std::fs::OpenOptions::new().create(true).append(true).open(folder().join(format!("{id}.log")))?;
        let stop = CancellationToken::new();
        if told.stopped {
            stop.cancel();
        }
        Ok(Arc::new(Run { id, order, log: Mutex::new(log), over: watch::Sender::new(told.over), told: Mutex::new(told), now: Default::default(), open: Default::default(), stop, _lock: lock }))
    }

    fn lock(id: &str) -> Option<File> {
        let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(folder().join(format!("{id}.lock"))).ok()?;
        file.try_lock().is_ok().then_some(file)
    }

    fn new(order: Order) -> std::io::Result<Arc<Run>> {
        let id = crate::core::model::new_uid();
        std::fs::create_dir_all(folder())?;
        let lock = Run::lock(&id).ok_or_else(|| std::io::Error::other("its lock can't be had"))?;
        filesystem::write_whole(&folder().join(format!("{id}.json")), &serde_json::to_vec(&order)?)?;
        Run::with(id, order, Told::default(), lock)
    }

    /// One another process began, unless that still has it.
    fn again(id: &str) -> Option<Arc<Run>> {
        let lock = Run::lock(id)?;
        let order: Order = serde_json::from_slice(&std::fs::read(folder().join(format!("{id}.json"))).ok()?).ok()?;
        if order.by_itself.is_some() && !auto_transfer::runs_here() {
            return None;
        }
        let mut told = Told::default();
        // a last line cut short is as if it had not been written; one that can't be read now has it go on later
        let text = filesystem::read_if_there(&folder().join(format!("{id}.log"))).ok()?;
        text.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice(l).ok()).for_each(|l| told.hear(l));
        Run::with(id.into(), order, told, lock).ok()
    }

    pub(super) fn halt(&self) {
        if !self.stop.is_cancelled() {
            self.note(Line::Stopped);
            self.stop.cancel();
            rest::stir();
        }
    }

    pub(super) fn is_over(&self) -> bool {
        self.told.lock().over
    }

    /// Whether it ever came to its items: both libraries answered.
    pub(super) fn got_to_items(&self) -> bool {
        self.told.lock().ready
    }

    /// Whether its entry was another then.
    pub(super) fn began_before(&self, saved: i64) -> bool {
        self.order.by_itself.as_ref().is_some_and(|b| b.saved != saved)
    }

    /// The library it goes to, by the rule it began with.
    pub(super) fn destination(&self) -> Option<&str> {
        Some(&self.order.by_itself.as_ref()?.rule.as_ref()?.to)
    }

    /// Ends one that began by itself once its entry is another: nothing goes by a rule the person took back.
    fn holds_good(&self) -> Result<(), Stop> {
        let Some(b) = &self.order.by_itself else { return Ok(()) };
        if auto_transfer::entry_now(&b.entry).map_err(|e| Stop::Again(e.into()))?.is_some_and(|now| now.on && now.saved == b.saved) {
            return Ok(());
        }
        self.halt();
        Err(Stop::Dropped)
    }

    /// The uid, name and end of each of its items, None for one it didn't get to.
    pub(super) fn ends(&self) -> Vec<(String, String, Option<End>)> {
        let told = self.told.lock();
        self.order.items.iter().enumerate().map(|(n, i)| (i.uid.clone(), i.name.clone(), told.ends.get(&n).cloned())).collect()
    }

    /// How many of its items are through, of how many, and why nothing moves.
    pub(super) fn progress(&self) -> (usize, usize, Option<ApiError>) {
        (self.told.lock().ends.len(), self.order.items.len(), self.now.lock().waiting.as_ref().map(|w| w.0.clone()))
    }

    /// Whether one that began by itself may go on: the app is on show, and it doesn't cost the person anything they didn't allow. One begun by hand they wanted now.
    fn may(&self) -> Result<(), ApiError> {
        if self.order.by_itself.is_none() {
            return Ok(());
        }
        if rest::out_of_sight() {
            return Err(ApiError::new("resting", "It goes on once the app is on show"));
        }
        if costs(&self.order.from, &self.order.to) { Err(metered()) } else { Ok(()) }
    }

    /// Stands still while the app rests, one that began by itself also while something else keeps the app at work out of sight.
    async fn rests(&self) {
        let by_itself = self.order.by_itself.is_some();
        if if by_itself { rest::out_of_sight() } else { rest::resting() } {
            let stop = self.stop.clone();
            let over = move || stop.is_cancelled();
            let _ = tokio::task::spawn_blocking(move || if by_itself { rest::wait_for_sight(over) } else { rest::wait(over) }).await;
        }
    }

    /// Nothing moves, for this reason.
    fn waits_for(&self, e: ApiError) {
        let mut now = self.now.lock();
        let since = now.waiting.take().map_or_else(Instant::now, |w| w.1);
        now.waiting = Some((e, since));
        drop(now);
        CHANGED.notify_one();
    }

    /// Written first, so that a process that goes on with it knows.
    fn note(&self, line: Line) {
        // on a line of its own even after one that was cut short
        let text = format!("\n{}\n", serde_json::to_string(&line).unwrap_or_default());
        if let Err(e) = self.log.lock().write_all(text.as_bytes()) {
            logging::warn(&format!("a transfer can't note how far it is: {e}"));
        }
        self.told.lock().hear(line);
        CHANGED.notify_one();
    }

    /// The id item `n` gets, the same however often the transfer is gone on with.
    fn becomes(&self, n: usize) -> String {
        let hash = blake3::hash(format!("{} {n}", self.id).as_bytes());
        let mut bytes: [u8; 16] = hash.as_bytes()[..16].try_into().expect("a hash is longer");
        // in the order of the transfer among the library's other ids, which begin with the time
        let begins = uid_bytes(&self.id).unwrap_or(bytes);
        bytes[..6].copy_from_slice(&begins[..6]);
        uuid::Builder::from_bytes(bytes).with_version(uuid::Version::SortRand).with_variant(uuid::Variant::RFC4122).into_uuid().hyphenated().to_string()
    }

    async fn go(self: Arc<Run>) {
        // one gone on with makes them again: the library there may have been restored since
        let begun = (self.told.lock().ready && self.stop.is_cancelled()) || self.done(Step::Folders).await;
        let mut going = FuturesUnordered::new();
        let mut left = (0..self.order.items.len()).filter(|_| begun);
        let mut taken = Instant::now();
        loop {
            while going.len() < AT_ONCE && !self.stop.is_cancelled() {
                let Some(n) = left.next() else { break };
                if !self.told.lock().ends.contains_key(&n) {
                    going.push(self.done(Step::Item(n)));
                }
            }
            // the originals of what arrived go also while the rest has to wait
            if matches!(tokio::time::timeout(TAKEN_EVERY, going.next()).await, Ok(None)) {
                break;
            }
            if self.order.moving {
                let arrived = self.arrived();
                if arrived.len() >= TAKEN_AT_ONCE || (taken.elapsed() > TAKEN_EVERY && !arrived.is_empty()) {
                    self.done(Step::Originals { ns: arrived, last: false }).await;
                    taken = Instant::now();
                }
            }
        }
        if self.order.moving {
            let arrived = self.arrived();
            let some_went = self.told.lock().ends.values().any(|e| matches!(e, End::Gone));
            if !arrived.is_empty() || (begun && !self.order.folders.is_empty() && (some_went || !self.stop.is_cancelled())) {
                self.done(Step::Originals { ns: arrived, last: true }).await;
            }
        }
        self.note(Line::Over);
        self.over.send_replace(true);
        CHANGED.notify_one();
    }

    /// The items that are there whose originals are still here.
    fn arrived(&self) -> Vec<usize> {
        let mut all: Vec<usize> = self.told.lock().ends.iter().filter(|(_, e)| matches!(e, End::Arrived(_))).map(|(n, _)| *n).collect();
        all.sort_unstable();
        all
    }

    /// Takes a step however often the way there is lost, and answers whether it came to an end of its own.
    async fn done(&self, step: Step) -> bool {
        let mut tries = 0;
        loop {
            self.rests().await;
            // originals cost next to nothing, and are there twice until then
            if let (Err(e), false) = (self.may(), self.stop.is_cancelled() || matches!(step, Step::Originals { .. })) {
                self.waits_for(e);
                tokio::select! {
                    _ = tokio::time::sleep(COSTS) => {}
                    _ = self.stop.cancelled() => {}
                }
                continue;
            }
            let why = match self.take(&step).await {
                Ok(()) => {
                    // originals say nothing of the way to the other library
                    if tries > 0 || !matches!(step, Step::Originals { .. }) {
                        self.now.lock().waiting = None;
                    }
                    self.forget(&step);
                    return true;
                }
                Err(why) => why,
            };
            let last = match why {
                Stop::Dropped => None,
                Stop::Final(e) => Some(e),
                // with the transfer stopped, what is there already gets one try more
                Stop::Again(e) if self.stop.is_cancelled() => Some(e).filter(|_| matches!(step, Step::Originals { .. })),
                Stop::Again(e) => {
                    *self.open.lock() = Default::default();
                    if !matches!(e.code.as_str(), "changed" | "resting") {
                        self.waits_for(e);
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(pause(tries)) => {}
                        _ = self.stop.cancelled() => {}
                    }
                    tries += 1;
                    continue;
                }
            };
            self.forget(&step);
            if let Some(e) = last {
                self.failed(step, e);
            }
            return false;
        }
    }

    fn forget(&self, step: &Step) {
        if let Step::Item(n) = step {
            self.now.lock().going.remove(n);
        }
    }

    fn failed(&self, step: Step, e: ApiError) {
        logging::warn(&format!("a transfer couldn't go on: {}", e.message));
        let all = matches!(step, Step::Folders) || ends_all(&e.code);
        match step {
            Step::Item(n) => self.note(Line::Left { n, why: Left::failed(e.clone()) }),
            Step::Originals { ns, last } => {
                if last {
                    self.note(Line::Ready { lacking: (0..self.order.folders.len()).collect() });
                }
                let e = said("failed", "errors.transfer.original", json!({"error": e.message}), format!("Copied, but the original couldn't be removed: {}", e.message));
                ns.into_iter().for_each(|n| self.note(Line::Left { n, why: Left::failed(e.clone()) }));
                return;
            }
            Step::Folders => self.note(Line::NoFolders { why: e.clone() }),
        }
        if all {
            let rest: Vec<usize> = { let told = self.told.lock(); (0..self.order.items.len()).filter(|n| !told.ends.contains_key(n)).collect() };
            rest.into_iter().for_each(|n| self.note(Line::Left { n, why: Left::failed(e.clone()) }));
        }
    }

    async fn from(&self) -> Result<Arc<Library>, Stop> {
        self.end(0, &self.order.from).await
    }

    async fn to(&self) -> Result<Arc<Library>, Stop> {
        self.end(1, &self.order.to).await
    }

    async fn end(&self, which: usize, path: &Path) -> Result<Arc<Library>, Stop> {
        if let Some(l) = self.open.lock()[which].clone() {
            return Ok(l);
        }
        let l = Arc::new(open(path).await?);
        self.open.lock()[which] = Some(l.clone());
        Ok(l)
    }

    async fn take(&self, step: &Step) -> Result<(), Stop> {
        let o = &self.order;
        if !matches!(step, Step::Originals { .. }) {
            self.holds_good()?;
        }
        match step {
            Step::Folders => {
                let lacking = self.through_folders(true).await?;
                self.note(Line::Ready { lacking });
            }
            Step::Item(n) => {
                let known = self.told.lock().known.unwrap_or(0);
                let errand = Errand { uid: o.items[*n].uid.clone(), becomes: self.becomes(*n), folders: o.roots.clone(), into: o.into.clone(), by_itself: o.by_itself.clone(), moving: o.moving, drop_fields: o.drop_fields.clone(), known };
                self.now.lock().going.insert(*n, (o.items[*n].size, 0));
                let (from, to) = (self.from().await?, self.to().await?);
                if o.items[*n].size >= LARGE && to.ask(Method::POST, "folders", Some(json!([]))).await?["free"].as_u64().is_some_and(|free| free < o.items[*n].size) {
                    self.note(Line::Left { n: *n, why: Left::failed(no_space()) });
                    return Ok(());
                }
                let came = if same_computer(&o.from, &o.to) {
                    let came = from.ask(Method::POST, &format!("over/{}", to.id), Some(json!(errand))).await?;
                    serde_json::from_value(came).map_err(|e| Stop::Final(e.to_string().into()))?
                } else {
                    bring(&from, &to, &errand, &Following { run: self, n: *n }).await?
                };
                self.note(match came {
                    Came::Arrived(receipt) => Line::Arrived { n: *n, receipt },
                    Came::Left(why) => Line::Left { n: *n, why },
                });
            }
            Step::Originals { ns, last } => {
                // the person has them copied by now, and what arrived is that
                if let Some(b) = &o.by_itself {
                    if auto_transfer::entry_now(&b.entry).map_err(|e| Stop::Again(e.into()))?.is_some_and(|now| !now.moving) {
                        return Ok(());
                    }
                }
                let ns = &self.still_there(ns).await?;
                let from = self.from().await?;
                let items: Vec<Was> = { let told = self.told.lock(); ns.iter().filter_map(|n| match told.ends.get(n) { Some(End::Arrived(r)) => Some(Was { uid: o.items[*n].uid.clone(), was: r.was.clone() }), _ => None }).collect() };
                if ns.is_empty() && !last {
                    return Ok(());
                }
                // folders go last, once the other library says that it has them as it had them then
                if *last && !o.folders.is_empty() {
                    let (gone, before) = (self.through_folders(false).await?, self.told.lock().lacking.clone());
                    if gone.iter().any(|i| !before.contains(i)) {
                        self.note(Line::Ready { lacking: (0..o.folders.len()).filter(|i| gone.contains(i) || before.contains(i)).collect() });
                    }
                }
                let lacking = self.told.lock().lacking.clone();
                let stamp = |(i, f): (usize, &ListedFolder)| if !last || lacking.contains(&i) { String::new() } else { f.stamp.clone() };
                let folders = o.folders.iter().enumerate().map(|(i, f)| Was { uid: f.uid.clone(), was: Packed { stamp: stamp((i, f)), ..Default::default() } }).collect();
                let moved = from.ask(Method::POST, "sent", Some(json!(Moved { items, folders }))).await?;
                for &n in ns {
                    let gone = moved["gone"].as_array().is_some_and(|g| g.iter().any(|u| *u == o.items[n].uid));
                    self.note(if gone { Line::Gone { n } } else { Line::Left { n, why: Left { reason: "changed".into(), ..Default::default() } } });
                }
            }
        }
        Ok(())
    }

    /// Goes through the folders at the other library, some at a time: `make`s those that aren't there, or only asks. Answers those that lack something there.
    async fn through_folders(&self, make: bool) -> Result<Vec<usize>, Stop> {
        let o = &self.order;
        let (from, to) = (self.from().await?, self.to().await?);
        let (mut batch, mut size, mut lacking) = (vec![], 0, vec![]);
        for (i, f) in o.folders.iter().enumerate() {
            let mut picture = vec![];
            if f.cover {
                match from.read(&format!("cover/{}", f.uid), None, &mut picture).await {
                    // gone since, or another program has it
                    Err(e) if e.code == "missing" => lacking.push(i),
                    got => got.map_err(waits)?,
                }
            }
            size += picture.len() + 200;
            let folder: TransferFolder = f.folder.clone();
            batch.push(Folder { folder, picture: (!picture.is_empty()).then(|| BASE64_STANDARD.encode(picture)) });
            if size > FOLDERS_AT_ONCE || i + 1 == o.folders.len() {
                let first = i + 1 - batch.len();
                let there = to.ask(Method::POST, if make { "folders" } else { "folders?there" }, Some(json!(std::mem::take(&mut batch)))).await?;
                lacking.extend(there["lacking"].as_array().into_iter().flatten().filter_map(|n| Some(first + n.as_u64()? as usize)));
                if make {
                    self.note(Line::Folders { made: there["made"].as_u64().unwrap_or(0) as usize, known: there["known"].as_i64().unwrap_or(0) });
                }
                size = 0;
            }
        }
        Ok(lacking)
    }

    /// Of these the items the other library has for certain. It is asked each time: a file may be gone or another a moment after it came, and the original with it.
    async fn still_there(&self, ns: &[usize]) -> Result<Vec<usize>, Stop> {
        let came: Vec<(usize, Receipt)> = { let told = self.told.lock(); ns.iter().filter_map(|n| match told.ends.get(n) { Some(End::Arrived(r)) => Some((*n, r.clone())), _ => None }).collect() };
        if came.is_empty() {
            return Ok(vec![]);
        }
        let asked: Vec<Value> = came.iter().map(|(_, r)| json!({"uid": r.item, "files": r.was.files, "pictures": r.was.pictures, "there": r.there})).collect();
        let there = self.to().await?.ask(Method::POST, "has", Some(json!(asked))).await?;
        let (have, lost): (Vec<_>, Vec<_>) = came.iter().enumerate().partition(|(i, _)| there[*i] == true);
        for (_, (n, _)) in lost {
            let why = said("lost", "errors.transfer.lost", Value::Null, "The copy is missing or was changed, so the original was kept".into());
            self.note(Line::Left { n: *n, why: Left::failed(why) });
        }
        Ok(have.into_iter().map(|(_, (n, _))| *n).collect())
    }

    fn state(&self) -> Value {
        let o = &self.order;
        let ((from, _), (to, computer)) = (named(&o.from), named(&o.to));
        let (told, now) = (self.told.lock(), self.now.lock());
        let done: u64 = told.ends.keys().map(|n| o.items[*n].size).sum();
        // what a parcel weighs isn't quite what the list said
        let going: u64 = now.going.iter().map(|(n, (all, sent))| (o.items[*n].size as f64 * (*sent as f64 / (*all).max(1) as f64)) as u64).sum();
        let first = now.going.keys().min().map(|n| o.items[*n].name.clone());
        let (total, bytes) = (o.items.len(), o.items.iter().map(|i| i.size).sum::<u64>());
        let mut v = json!({"id": self.id, "from": o.from, "fromName": from, "to": o.to, "toName": to, "computer": computer, "moving": o.moving, "total": total, "done": told.ends.len(), "bytes": bytes, "sent": done + going, "name": first, "waiting": now.waiting.as_ref().map(|w| &w.0), "at": o.at, "stopping": self.stop.is_cancelled(), "entry": o.by_itself.as_ref().map(|b| &b.entry)});
        let over = told.over;
        drop((told, now));
        if over {
            v["result"] = self.result();
        }
        v
    }

    /// What became of it, as the operations between libraries of one computer answer it. `folders` are those chosen, for another try.
    fn result(&self) -> Value {
        let (o, told) = (&self.order, self.told.lock());
        let mut count = 0;
        let mut kept = vec![];
        for (n, item) in o.items.iter().enumerate() {
            match told.ends.get(&n) {
                Some(End::Gone) => count += 1,
                Some(End::Arrived(_)) if !o.moving => count += 1,
                Some(End::Left(why)) => {
                    let mut k = json!({"id": item.uid, "name": item.name, "reason": why.reason});
                    if !why.fields.is_empty() {
                        k["fields"] = json!(why.fields);
                    }
                    if let Some(e) = &why.error {
                        (k["error"], k["said"]) = (json!(e.message), json!(e.said));
                    }
                    kept.push(k);
                }
                _ => {}
            }
        }
        // a folder without all it has there is still here
        let stays = |i: &usize| o.moving && (told.no_folders.is_some() || told.lacking.contains(i));
        let folders: Vec<String> = o.folders.iter().enumerate().filter(|(i, _)| stays(i)).map(|(_, f)| f.folder.path.join("/")).collect();
        let mut v = json!({"count": count, "folders": told.made, "kept": kept, "keptFolders": folders, "left": o.items.len() - count - kept.len(), "chosen": o.roots});
        if let Some(e) = &told.no_folders {
            (v["error"], v["said"]) = (json!(e.message), json!(e.said));
        }
        v
    }
}

/// One item of a transfer as it goes.
struct Following<'a> {
    run: &'a Run,
    n: usize,
}

impl Hears for Following<'_> {
    fn weighs(&self, bytes: u64) {
        self.run.now.lock().going.insert(self.n, (bytes, 0));
    }

    fn went(&self, bytes: u64) {
        let mut now = self.run.now.lock();
        now.waiting = None;
        if let Some(at) = now.going.get_mut(&self.n) {
            at.1 = bytes;
        }
        drop(now);
        CHANGED.notify_one();
    }

    fn stopped(&self) -> bool {
        self.run.stop.is_cancelled()
    }

    fn may(&self) -> Result<(), ApiError> {
        self.run.may()
    }
}

/// Whether what goes from one library to the other costs something now (`keeper::waits`), which it doesn't within this device or another computer.
pub(super) fn costs(from: &Path, to: &Path) -> bool {
    (Place::of(from).is_some() || Place::of(to).is_some()) && !same_computer(from, to) && keeper::waits()
}

pub(super) fn metered() -> ApiError {
    said("metered", "errors.transfer.metered", Value::Null, "Waiting for Wi-Fi. Mobile data is turned off for Auto-Transfer.".into())
}

/// A library's name in the list, and that of its computer when it is on another.
pub(crate) fn named(path: &Path) -> (String, Option<String>) {
    match Place::of(path) {
        Some(p) => {
            let n = network::load();
            (n.library(&p).map(|l| l.name.clone()).unwrap_or_default(), n.computer(&p.computer).map(|c| c.name.clone()))
        }
        None => (instance::library_name(path), None),
    }
}
