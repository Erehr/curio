//! What programs send to a library of another computer through the API of this one (`api::handle`): new items, and what is needed to say where they go. Also which of those libraries can be reached, for `library.list`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::Method;
use crossbeam_channel::RecvTimeoutError;
use parking_lot::{Condvar, Mutex};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::core::api::operations::base64_bytes;
use crate::core::api::{same_path, upload, ApiError, ApiResult, Caller, CallerKind, Host};
use crate::core::import::notices::{self, Kind, Notice};
use crate::core::library::instance;
use crate::core::remote::client::{self, unreached, Link};
use crate::core::remote::computers;
use crate::core::remote::network::{self, Computer, Network, Place, Shared};
use crate::core::remote::pushing::{passes, pause, push, refused, Source, Stop};

/// What a call may do there: add items, see where they can go, and complete one the library had already.
pub(super) const CALLS: &[&str] = &[
    "item.add.fromUrls", "item.add.fromBytes", "item.add.bookmark",
    "folder.list", "folder.recent", "folder.create", "tag.list", "tagGroup.list", "field.list",
    "item.getMany", "item.update", "item.addTags", "item.addToFolders", "item.setThumbnail",
];

/// How long what a computer said counts as so.
const FRESH: Duration = Duration::from_secs(5);
/// How long a list waits for a computer that wasn't asked before.
const LIST_WAIT: Duration = Duration::from_millis(600);
/// How long an add that isn't to wait for its downloads does so all the same, to answer what went wrong at once.
const SOON: Duration = Duration::from_millis(2500);
/// How long a file on its way is tried again without a word from the computer.
const SILENCE: Duration = Duration::from_secs(20);

/// What a computer said last: the ids of the libraries it shares, None when it couldn't be reached.
#[derive(Default)]
struct Seen {
    said: Option<(Instant, Option<Vec<String>>)>,
    asking: bool,
}

/// By its sign-in, which a computer removed and added again has anew.
static LINKS: LazyLock<Mutex<HashMap<String, Arc<Link>>>> = LazyLock::new(Mutex::default);
/// By the computer's id.
static SEEN: LazyLock<Mutex<HashMap<String, Seen>>> = LazyLock::new(Mutex::default);
static SAID: Condvar = Condvar::new();

fn link(computer: &Computer) -> Arc<Link> {
    LINKS.lock().entry(computer.token.clone()).or_insert_with(|| Link::new(computer)).clone()
}

/// The libraries of other computers in this one's list.
fn listed(n: &Network) -> impl Iterator<Item = (&Computer, &Shared, Place)> {
    n.computers.iter().flat_map(|c| c.libraries.iter().filter(|l| !l.hidden).map(move |l| (c, l, Place::new(&c.id, &l.id))))
}

/// Whether a token for certain libraries is for this one: two computers may have a library with the same id, so the list gives each an id of its own.
fn may_reach(caller: &Caller, l: &Shared, place: &Place) -> bool {
    caller.libraries.is_empty() || caller.libraries.iter().any(|x| *x == place.name() || *x == l.id)
}

/// These libraries as a person chooses which a token is for, by the ids their computers have for them.
pub(crate) fn choices() -> Vec<(String, String)> {
    listed(&network::load()).map(|(_, l, _)| (l.id.clone(), l.name.clone())).collect()
}

/// A library of another computer named by its id, folder or name; None when none is.
pub(crate) fn named(caller: &Caller, wanted: &str) -> Option<Result<PathBuf, ApiError>> {
    let n = network::load();
    let all: Vec<_> = listed(&n).collect();
    let by_id: Vec<_> = all.iter().filter(|(_, l, p)| p.name() == wanted || l.id == wanted || same_path(&p.folder(), Path::new(wanted))).collect();
    let found = if by_id.is_empty() { all.iter().filter(|(_, l, _)| l.name.to_lowercase() == wanted.to_lowercase()).collect() } else { by_id };
    match found.as_slice() {
        [] => None,
        [(_, l, p)] if may_reach(caller, l, p) => Some(Ok(p.folder())),
        [(_, l, _)] => Some(Err(ApiError::new("not_allowed", format!("{} may not use the library {}", caller.name, l.name)))),
        _ => Some(Err(ApiError::new("unknown_library", format!("Several libraries are called {wanted}; use its id")))),
    }
}

/// When the window that shows one of these was used last and opened, if one does.
fn window(place: &Place) -> Option<(i64, i64)> {
    instance::holder(&place.folder()).filter(|h| !h.background && !h.window.is_empty()).map(|h| (h.focused, h.opened))
}

/// These libraries as `library.list` tells of them, each with what `window` says.
pub(crate) fn list(caller: &Caller) -> Vec<(Value, Option<(i64, i64)>)> {
    let n = network::load();
    let all: Vec<_> = listed(&n).filter(|(_, l, p)| may_reach(caller, l, p)).collect();
    let mut computers: Vec<&Computer> = vec![];
    for (c, ..) in &all {
        if !computers.iter().any(|x| x.id == c.id) {
            computers.push(c);
        }
    }
    let there = there(&computers);
    let one = |(c, l, place): &(&Computer, &Shared, Place)| {
        let reached = there.get(&c.id).is_some_and(|ids| ids.contains(&l.id));
        let window = window(place);
        let state = if !reached { "offline" } else if window.is_some() { "window" } else { "online" };
        let v = json!({"id": place.name(), "name": l.name, "icon": l.icon, "color": l.color, "state": state, "default": false, "computer": {"id": c.id, "name": c.name}});
        (v, window)
    };
    all.iter().map(one).collect()
}

/// The list id of the library the window was last on, when that was one of these.
pub(crate) fn last_shown() -> Option<String> {
    network::load().current
}

/// What these computers share, without those that can't be reached. Answers what they said last while they are asked again, as nobody should wait for one that is off; subscribers hear of a change (`signature`).
fn there(computers: &[&Computer]) -> HashMap<String, Vec<String>> {
    let mut seen = SEEN.lock();
    for c in computers {
        let s = seen.entry(c.id.clone()).or_default();
        if !s.asking && s.said.as_ref().is_none_or(|(at, _)| at.elapsed() > FRESH) {
            s.asking = true;
            let (c, link) = ((*c).clone(), link(c));
            client::runtime().spawn(async move { note(&c.id, link.libraries_soon().await.ok()).await });
        }
    }
    let until = Instant::now() + LIST_WAIT;
    while computers.iter().any(|c| seen.get(&c.id).is_some_and(|s| s.said.is_none())) {
        if SAID.wait_until(&mut seen, until).timed_out() {
            break;
        }
    }
    computers.iter().filter_map(|c| Some((c.id.clone(), seen.get(&c.id)?.said.as_ref()?.1.clone()?))).collect()
}

async fn note(computer: &str, said: Option<Vec<Shared>>) {
    let ids = said.as_ref().map(|all| all.iter().map(|l| l.id.clone()).collect());
    if let Some(all) = said {
        let id = computer.to_string();
        let _ = tokio::task::spawn_blocking(move || computers::keep(&id, all)).await;
    }
    let mut seen = SEEN.lock();
    let s = seen.entry(computer.to_string()).or_default();
    (s.said, s.asking) = (Some((Instant::now(), ids)), false);
    SAID.notify_all();
}

/// What the list says of these libraries as far as it is known, which is another text once it changes. No computer is asked.
pub(crate) fn signature() -> String {
    let n = network::load();
    let seen = SEEN.lock();
    let reached = |c: &Computer, l: &Shared| seen.get(&c.id).and_then(|s| s.said.as_ref()?.1.as_ref()).is_some_and(|ids| ids.contains(&l.id));
    let all: Vec<Value> = listed(&n).map(|(c, l, place)| json!([place.name(), l.name, l.icon, l.color, c.name, reached(c, l), window(&place).is_some()])).collect();
    if all.is_empty() { String::new() } else { json!([all, n.current]).to_string() }
}

/// Has a computer answer first, unless it just did: one that fell asleep would keep a call waiting long before it is noticed.
async fn reached(computer: &Computer, link: &Link) -> Result<(), ApiError> {
    if SEEN.lock().get(&computer.id).is_some_and(|s| s.said.as_ref().is_some_and(|(at, ids)| ids.is_some() && at.elapsed() < FRESH)) {
        return Ok(());
    }
    let said = link.libraries_soon().await;
    let out = said.as_ref().map(|_| ()).map_err(Clone::clone);
    note(&computer.id, said.ok()).await;
    out
}

/// As programs are told of it: they do the same whatever keeps the computer away.
fn told(e: ApiError, computer: &str) -> ApiError {
    match e.code.as_str() {
        _ if unreached(&e) => ApiError { code: "unreachable".into(), ..e },
        "missing" | "not_available" => ApiError::new("version", format!("{computer} runs an older version of Curio. Update it to save to its libraries from here.")),
        _ => e,
    }
}

/// Does a call in a library of another computer, `library` being its folder here.
pub(crate) fn call(host: &dyn Host, caller: &Caller, library: &Path, op: &str, mut args: Value) -> ApiResult {
    let place = Place::of(library).ok_or(network::GONE)?;
    let computer = network::load().there(&place)?.clone();
    if !CALLS.contains(&op) {
        return Err(ApiError::new("not_available", format!("{op} works only on libraries of this computer. A library of another one takes new items: {}", CALLS.join(", "))));
    }
    let adds = op.starts_with("item.add.");
    if adds {
        // the browser's sign-ins stay on this computer
        for private in ["cookies", "cookieJar"] {
            args.as_object_mut().map(|a| a.remove(private));
        }
        // names the add there too, where it is asked for again when an answer gets lost
        if args["requestId"].as_str().is_none_or(|id| id.trim().is_empty()) {
            args["requestId"] = json!(uuid::Uuid::new_v4().to_string());
        }
    }
    let link = link(&computer);
    client::runtime().block_on(reached(&computer, &link)).map_err(|e| told(e, &computer.name))?;
    let to = There { link, computer: computer.name, library: library.to_path_buf(), base: format!("/l/{}", place.library) };
    let web = caller.kind == CallerKind::Web;
    match op {
        "item.add.fromBytes" => {
            let source = Held::of(host, caller, &mut args)?;
            let name = args["name"].as_str().map(String::from);
            let got = client::runtime().block_on(to.send(source, args));
            if web {
                to.tell(&got, name);
            }
            got
        }
        _ if adds && !(op == "item.add.fromUrls" && args["wait"] == false) => {
            let got = client::runtime().block_on(to.ask(op, &args));
            if web {
                to.tell(&got, args["name"].as_str().map(String::from));
            }
            got
        }
        "item.add.fromUrls" => {
            args["wait"] = json!(true);
            let (tx, rx) = crossbeam_channel::bounded(1);
            std::thread::spawn(move || {
                let got = client::runtime().block_on(to.ask("item.add.fromUrls", &args));
                if web {
                    to.tell(&got, args["name"].as_str().map(String::from));
                }
                let _ = tx.send(got);
            });
            match rx.recv_timeout(SOON) {
                Ok(got) => got,
                Err(RecvTimeoutError::Timeout) => Ok(json!({"success": true, "queued": true})),
                Err(RecvTimeoutError::Disconnected) => Err("The add ended without an answer".into()),
            }
        }
        _ => {
            let mut got = client::runtime().block_on(to.ask(op, &args))?;
            // files of that computer, which this one can't open
            for item in got.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut).filter(|_| op.starts_with("item.")) {
                item.remove("path");
            }
            Ok(got)
        }
    }
}

/// A library there, and the way to it.
struct There {
    link: Arc<Link>,
    computer: String,
    /// Its folder here (`Place::folder`).
    library: PathBuf,
    /// Its address there.
    base: String,
}

impl There {
    async fn ask(&self, op: &str, args: &Value) -> ApiResult {
        self.link.answer(Method::POST, &format!("{}/call/{op}", self.base), Some(args.clone())).await.map_err(|e| told(e, &self.computer))
    }

    /// Sends a file in pieces and then has it added. A file whose sending broke off goes on from there when the add is made again.
    async fn send(&self, source: Held, mut args: Value) -> ApiResult {
        let asked = json!({"key": format!("api {}", args["requestId"].as_str().unwrap_or_default()), "name": args["name"], "size": source.size, "held": true});
        let (mut tries, mut heard, mut begun) = (0, Instant::now(), false);
        let id = loop {
            let e = match self.push(&asked, &source).await {
                Ok(Some(id)) => break id,
                // it was dropped there meanwhile
                Ok(None) => ApiError::from("The file didn't arrive"),
                Err(Stop::Again(e)) => e,
                Err(Stop::Final(e)) => return Err(told(e, &self.computer)),
                Err(Stop::Dropped) => return Err("The file wasn't sent".into()),
            };
            if source.moved() {
                (tries, heard, begun) = (0, Instant::now(), true);
            }
            // with nothing on its way yet the caller hears of it at once, and tries again when it likes
            if heard.elapsed() > SILENCE || (!begun && tries > 0) {
                return Err(told(e, &self.computer));
            }
            tries += 1;
            tokio::time::sleep(pause(tries)).await;
        };
        args["upload"] = json!(id);
        let got = self.ask("item.add.fromBytes", &args).await;
        // an add answered before, or refused, didn't take the file
        if got.as_ref().map_or(true, |v| v["repeat"] == true) {
            self.drop_file(&id).await;
        }
        got
    }

    async fn drop_file(&self, id: &str) {
        let _ = self.link.call(Method::DELETE, &format!("{}/uploads/{id}", self.base), &[], None).await;
    }

    async fn push(&self, asked: &Value, source: &Held) -> Result<Option<String>, Stop> {
        let (status, at) = self.link.ask_with(Method::POST, &format!("{}/uploads", self.base), &[("content-type", "application/json".into())], asked.clone()).await.map_err(passes)?;
        if !status.is_success() {
            return Err(refused(status, &at));
        }
        let id = at["id"].as_str().unwrap_or_default().to_string();
        // an older Curio would add it by itself, without what the call says of it
        if at["held"] != true {
            self.drop_file(&id).await;
            return Err(Stop::Final(ApiError::new("missing", "")));
        }
        let end = push(&self.link, &self.base, at, source).await?;
        Ok(end.filter(|e| e["state"] == "whole").map(|_| id))
    }

    /// Tells of an add as the library's own process would. A caller that hears the computer is away keeps what it has.
    fn tell(&self, got: &ApiResult, name: Option<String>) {
        if !notices::heard() || got.as_ref().is_err_and(|e| e.code == "unreachable") {
            return;
        }
        let piece = match got {
            Ok(v) => v.clone(),
            Err(e) => json!({"errors": [e.message]}),
        };
        let items: Vec<String> = piece["ids"].as_array().into_iter().flatten().filter_map(|i| i.as_str().map(String::from)).collect();
        if !items.is_empty() {
            notices::post(Notice { kind: Kind::Added, library: self.library.clone(), names: name.into_iter().collect(), items, folder: None, folder_id: None, errors: vec![], of: None, again: vec![] });
        }
        if let Some(n) = notices::of_rest(self.library.clone(), &[(piece, None)]) {
            notices::post(n);
        }
    }
}

/// A file to send: bytes that came with the call, or one that was uploaded before it, which is deleted once this ends.
struct Held {
    bytes: Bytes,
    file: Option<PathBuf>,
    size: u64,
    /// How much was sent, and how much of it when last looked at.
    sent: Mutex<(u64, u64)>,
}

impl Held {
    /// Takes it out of the parameters.
    fn of(host: &dyn Host, caller: &Caller, args: &mut Value) -> Result<Held, ApiError> {
        let params = args.as_object_mut().ok_or("The parameters are an object")?;
        let held = |bytes: Bytes, file, size| Held { bytes, file, size, sent: Mutex::default() };
        match (params.remove("data"), params.remove("upload")) {
            (Some(Value::String(data)), None | Some(Value::Null)) => {
                let bytes = base64_bytes(&data)?;
                if bytes.is_empty() {
                    return Err(ApiError::new("bad_request", "`data` is empty"));
                }
                let size = bytes.len() as u64;
                Ok(held(bytes.into(), None, size))
            }
            (None | Some(Value::Null), Some(Value::String(id))) => {
                upload::check(&id, caller.token.as_deref())?;
                let file = upload::claim(&upload::spool(&host.data_dir()), &id, caller.token.as_deref())?;
                let size = std::fs::metadata(&file).map_err(|e| e.to_string())?.len();
                Ok(held(Bytes::new(), Some(file), size))
            }
            _ => Err(ApiError::new("bad_request", "Give `data` or `upload`, one of them")),
        }
    }

    /// Whether more of it was sent since this was last asked.
    fn moved(&self) -> bool {
        let mut sent = self.sent.lock();
        let more = sent.0 > sent.1;
        sent.1 = sent.0;
        more
    }
}

impl Source for Held {
    fn size(&self) -> u64 {
        self.size
    }

    async fn read(&self, from: u64, to: u64) -> Result<Bytes, Stop> {
        let Some(file) = &self.file else { return Ok(self.bytes.slice(from as usize..to as usize)) };
        let read = async {
            let mut f = tokio::fs::File::open(file).await?;
            f.seek(std::io::SeekFrom::Start(from)).await?;
            let mut piece = vec![0; (to - from) as usize];
            f.read_exact(&mut piece).await?;
            std::io::Result::Ok(piece.into())
        };
        read.await.map_err(|e| Stop::Final(format!("The file can't be read: {e}").into()))
    }

    fn went(&self, sent: u64) {
        self.sent.lock().0 = sent;
    }

    fn stopped(&self) -> bool {
        false
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(f) = &self.file {
            let _ = std::fs::remove_file(f);
        }
    }
}
