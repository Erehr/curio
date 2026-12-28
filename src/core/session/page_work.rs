//! What plugins' pages do for a library in a process without a window, a server or a library open in the background: downloads, and reading files' metadata.
//! The pages run in `system::scripting` and reach the library as they do from a window's hidden frame (`web/src/tools/downloads.js`, `web/src/plugins/pageJobs.js`, `web/src/plugins/bridge.js`). Thumbnails need something to draw on, so they wait for a window.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;
use serde_json::{json, Value};

use crate::core::api::{self, ApiError, ApiResult, CLIENT_JS};
use crate::core::import::downloads::Queue;
use crate::core::library::LibEvent;
use crate::core::model::now_ms;
use crate::core::plugins::pages::{page_file, page_label, page_mime};
use crate::core::remote::service::Shares;
use crate::core::session::pages::{self, Ended, Following, PageHost, PageWindow, ReadAnswer};
use crate::core::session::routes::Found;
use crate::core::system::logging;
use crate::core::system::scripting::{self, File, Outside, Part};

/// While pages work, one gone silent is looked for this often; files to read are asked for no more often than this either.
const TICK: Duration = Duration::from_millis(1500);
/// Files to read are looked for this often when nothing tells of any.
const QUIET: Duration = Duration::from_secs(60);
/// A page without work is closed after this.
const CLOSE_AFTER: Duration = Duration::from_secs(30);
/// How long a page has until it listens for its work.
const START: Duration = Duration::from_secs(20);
/// How often a page's subscription looks whether the page is still there.
const FOLLOW_CHECK: Duration = Duration::from_millis(500);
/// Files read at once, how many are asked for at once, and the longest one may take.
const READS: usize = 3;
const BATCH: usize = 32;
const READ_LIMIT: Duration = Duration::from_secs(60);
/// A file that was read stays queued until the library takes the answer, and isn't given out again meanwhile.
const ANSWERED: Duration = Duration::from_secs(15);
/// The most a page may have of a file in one piece.
const MAX_PIECE: u64 = 96 << 20;

enum Heard {
    Downloads,
    Cancelled(Vec<Value>),
    /// Files may have to be read.
    Files,
}

/// The thread that has them work, for as long as this is kept.
pub(crate) struct PageWork(Sender<Heard>);

impl PageWork {
    pub(crate) fn start(host: Arc<dyn Shares>) -> PageWork {
        let (tell, heard) = crossbeam_channel::unbounded();
        // apart from the library's events, whose end is the end of this too
        let (back, answers) = crossbeam_channel::unbounded();
        let _ = std::thread::Builder::new().name("page-work".into()).spawn(move || Work { host, back, open: HashMap::new(), fresh: true, reads: Reads::default() }.run(&heard, &answers));
        PageWork(tell)
    }

    /// Takes the library's events, as a window does.
    pub(crate) fn hear(&self, ev: &LibEvent) {
        let _ = match ev {
            LibEvent::Downloads => self.0.send(Heard::Downloads),
            LibEvent::DownloadCancel(items) => self.0.send(Heard::Cancelled(items.clone())),
            LibEvent::Changed(_) | LibEvent::Status => self.0.send(Heard::Files),
            _ => Ok(()),
        };
    }

    /// Goes on with what the library had left when it was closed.
    pub(crate) fn look(&self) {
        let _ = self.0.send(Heard::Downloads).and_then(|_| self.0.send(Heard::Files));
    }
}

/// A page, with the downloads it was given.
struct Open {
    page: Arc<Page>,
    downloads: HashSet<String>,
    used: Instant,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.page.close();
    }
}

type PageKey = (String, String);

/// A file a page reads.
struct Reading {
    page: PageKey,
    job: Value,
    since: Instant,
}

#[derive(Default)]
struct Reads {
    waiting: VecDeque<Value>,
    /// By the number each was asked with.
    running: HashMap<i64, Reading>,
    last: i64,
    answered: HashMap<(i64, String), Instant>,
    /// The readers whose page works only in a window, where their files wait for one.
    left: HashSet<String>,
    asked: Option<Instant>,
    /// Something happened since that may have left files to read.
    more: bool,
}

struct Work {
    host: Arc<dyn Shares>,
    back: Sender<Value>,
    open: HashMap<PageKey, Open>,
    /// Whether what ran before lost its pages.
    fresh: bool,
    reads: Reads,
}

impl Work {
    fn run(mut self, heard: &Receiver<Heard>, answers: &Receiver<Value>) {
        loop {
            let busy = !self.open.is_empty() || self.reads.more;
            let (mut downloads, mut cancelled) = (false, vec![]);
            let first = crossbeam_channel::select! {
                recv(heard) -> h => match h {
                    Ok(h) => Some(h),
                    Err(_) => return,
                },
                recv(answers) -> a => {
                    a.iter().for_each(|a| self.was_read(a));
                    None
                }
                default(if busy { TICK } else { QUIET }) => {
                    (downloads, self.reads.more) = (true, true);
                    None
                }
            };
            for h in first.into_iter().chain(heard.try_iter()) {
                match h {
                    Heard::Downloads => downloads = true,
                    Heard::Cancelled(items) => cancelled.extend(items),
                    Heard::Files => self.reads.more = true,
                }
            }
            answers.try_iter().for_each(|a| self.was_read(&a));
            let queue = self.host.session().lib.lock().as_ref().and_then(|l| l.open_downloads());
            // a window that opened meanwhile does all of it itself, and begins with the downloads that were running here
            let Some(queue) = queue.filter(|_| !self.host.windows() || self.host.me().background) else {
                self.open.clear();
                (self.fresh, self.reads) = (true, Reads::default());
                if let Err(RecvTimeoutError::Disconnected) = heard.recv_timeout(TICK) {
                    return;
                }
                continue;
            };
            for item in cancelled {
                if let Some(o) = self.open.get(&(text(&item["plugin"]), text(&item["page"]))) {
                    o.page.tell("plugin.downloadCancel", json!({"id": item["id"]}));
                }
            }
            if downloads {
                self.download(&queue);
            }
            self.read();
            self.look_after(&queue);
        }
    }

    fn page(&mut self, key: &PageKey) -> &mut Open {
        let (host, back) = (&self.host, &self.back);
        let o = self.open.entry(key.clone()).or_insert_with(|| Open { page: Page::open(host.clone(), back.clone(), &key.0, &key.1), downloads: HashSet::new(), used: Instant::now() });
        o.used = Instant::now();
        o
    }

    fn download(&mut self, queue: &Arc<Queue>) {
        let fresh = std::mem::take(&mut self.fresh);
        for mut job in queue.claim_page(fresh) {
            let key = (text(&job["plugin"]), text(&job["page"]));
            for own in ["plugin", "page"] {
                job.as_object_mut().map(|j| j.remove(own));
            }
            let o = self.page(&key);
            o.downloads.insert(text(&job["id"]));
            o.page.tell("plugin.download", job);
        }
    }

    /// Gives files to pages that read them, a few at a time.
    fn read(&mut self) {
        let r = &mut self.reads;
        r.answered.retain(|_, at| at.elapsed() < ANSWERED);
        if r.waiting.is_empty() && r.more && r.running.len() < READS && r.asked.is_none_or(|at| at.elapsed() >= TICK || !r.answered.is_empty()) {
            let under_way = r.running.values().map(|x| read_key(&x.job));
            let skip: Vec<(i64, String)> = under_way.chain(r.answered.keys().cloned()).collect();
            let found = pages::reads(self.host.session(), BATCH, &skip, &r.left).unwrap_or_default();
            (r.more, r.asked) = (!found.is_empty(), Some(Instant::now()));
            r.waiting.extend(found);
        }
        while self.reads.running.len() < READS {
            let Some(job) = self.reads.waiting.pop_front() else { return };
            if self.reads.left.contains(job["reader"].as_str().unwrap_or_default()) {
                continue;
            }
            self.reads.last += 1;
            let (request, key) = (self.reads.last, (text(&job["plugin"]), text(&job["page"])));
            let page = self.page(&key).page.clone();
            let address = |uid: &Value| page.call("item.fileUrl", json!({"id": uid}))["ok"]["url"].clone();
            let parts: Vec<Value> = job["parts"].as_array().into_iter().flatten().map(|p| json!({"role": p["role"], "name": p["name"], "item": p["uid"], "size": p["size"], "fileUrl": address(&p["uid"])})).collect();
            let url = address(&job["uid"]);
            // one whose file went away meanwhile is asked for again
            if url.is_null() {
                self.reads.answered.insert(read_key(&job), Instant::now());
                continue;
            }
            page.tell("plugin.extract", json!({"request": request, "reader": job["reader"], "item": job["uid"], "ext": job["ext"], "name": job["name"], "size": job["size"], "fileUrl": url, "parts": parts}));
            self.reads.running.insert(request, Reading { page: key, job, since: Instant::now() });
        }
    }

    /// A page's answer `{ request, values, error }`, null for none in time.
    fn was_read(&mut self, answer: &Value) {
        let Some(r) = answer["request"].as_i64().and_then(|n| self.reads.running.remove(&n)) else { return };
        self.reads.answered.insert(read_key(&r.job), Instant::now());
        self.reads.more = true;
        let _ = pages::read_done(self.host.session(), ReadAnswer {
            id: r.job["id"].as_i64().unwrap_or_default(),
            uid: text(&r.job["uid"]),
            reader: text(&r.job["reader"]),
            mode: r.job["mode"].as_i64().unwrap_or_default(),
            values: answer["values"].as_object().cloned(),
            error: answer["error"].as_str().map(String::from),
            timed_out: answer["late"] == true,
        });
    }

    /// Ends pages that can't be used or have nothing to do.
    fn look_after(&mut self, queue: &Arc<Queue>) {
        let late: Vec<i64> = self.reads.running.iter().filter(|(_, r)| r.since.elapsed() > READ_LIMIT).map(|(n, _)| *n).collect();
        for request in late {
            self.was_read(&json!({"request": request, "late": true}));
        }
        let reads = &mut self.reads;
        self.open.retain(|key, o| {
            let (plugin, page) = key;
            o.downloads.retain(|id| queue.owns_running(id, plugin));
            if let Some(why) = o.page.broken() {
                logging::warn(&format!("plugin {plugin}: {page} doesn't work without a window: {why}"));
                for id in &o.downloads {
                    let _ = queue.plugin_finish(id, plugin, Some("This plugin downloads only in a window of Curio".into()), Some(why.clone()), false);
                }
                reads.left.extend(reads.running.values().filter(|r| r.page == *key).map(|r| text(&r.job["reader"])));
                reads.running.retain(|_, r| r.page != *key);
                return false;
            }
            if !o.downloads.is_empty() || reads.running.values().any(|r| r.page == *key) {
                o.used = Instant::now();
            }
            o.used.elapsed() < CLOSE_AFTER
        });
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn read_key(job: &Value) -> (i64, String) {
    (job["id"].as_i64().unwrap_or_default(), text(&job["reader"]))
}

/// There is none to ask.
struct NoWindow;

impl PageWindow for NoWindow {
    fn window(&self, _: &str, _: Value, _: bool) -> Option<ApiResult> {
        None
    }
}

/// What a page follows.
#[derive(Default)]
struct Follows {
    /// The events told here rather than by the API, by subscription.
    told: HashMap<i64, Vec<String>>,
    /// The subscriptions the API answers.
    heard: HashSet<i64>,
    /// What came before the page listened for it.
    waiting: Vec<(&'static str, Value)>,
}

struct Page {
    host: Arc<dyn Shares>,
    plugin: String,
    /// Where the plugin's files are for its page.
    base: String,
    kit: String,
    /// Gone once the page is closed.
    to: Mutex<Option<Sender<Value>>>,
    /// Takes what it read.
    back: Mutex<Option<Sender<Value>>>,
    follows: Mutex<Follows>,
    began: Instant,
    broken: Mutex<Option<String>>,
}

impl Page {
    fn open(host: Arc<dyn Shares>, back: Sender<Value>, plugin: &str, page: &str) -> Arc<Page> {
        let origin = format!("plugin://{}", page_label(plugin));
        let base = format!("{origin}/{plugin}");
        let it = Arc::new(Page { host, plugin: plugin.into(), kit: format!("{origin}/curio/ui/curio.js"), to: Mutex::new(None), back: Mutex::new(Some(back)), follows: Default::default(), began: Instant::now(), broken: Mutex::new(None), base });
        let address = format!("{}/{page}", it.base);
        // the page may ask something before its thread's start is answered here, and what it is told waits for this
        let mut to = it.to.lock();
        let started = match it.file(&address, None) {
            Some(f) if f.status == 200 => {
                let page = scripting::Page { address, html: String::from_utf8_lossy(&f.bytes).into_owned(), language: it.host.language() };
                scripting::start(page, it.clone()).map_err(|e| e.to_string())
            }
            _ => Err(format!("{page} isn't there")),
        };
        match started {
            Ok(way) => *to = Some(way),
            Err(e) => *it.broken.lock() = Some(e),
        }
        drop(to);
        it
    }

    fn close(&self) {
        self.to.lock().take();
        self.back.lock().take();
        *self.follows.lock() = Follows::default();
    }

    /// Why it can't be used, once that is known.
    fn broken(&self) -> Option<String> {
        let deaf = || (self.began.elapsed() > START && !self.follows.lock().waiting.is_empty()).then(|| "It doesn't listen for its work".to_string());
        self.broken.lock().clone().or_else(deaf)
    }

    fn send(&self, mut message: Value) {
        message["curio"] = json!(1);
        if let Some(to) = &*self.to.lock() {
            let _ = to.send(message);
        }
    }

    /// Tells the page an event of its own, or keeps it until the page listens.
    fn tell(&self, name: &'static str, data: Value) {
        self.tell_among(&mut self.follows.lock(), name, data);
    }

    fn tell_among(&self, f: &mut Follows, name: &'static str, data: Value) {
        let cancels = name == "plugin.downloadCancel";
        if cancels {
            f.waiting.retain(|(waits, d)| *waits != "plugin.download" || d["id"] != data["id"]);
        }
        let subs: Vec<i64> = f.told.iter().filter(|(_, names)| names.iter().any(|n| n == name || n == "plugin.*")).map(|(sub, _)| *sub).collect();
        for sub in &subs {
            self.send(json!({"sub": sub, "event": {"id": null, "name": name, "library": null, "at": now_ms(), "data": data}}));
        }
        // a page needn't listen for a cancelled download
        if subs.is_empty() && !cancels {
            f.waiting.push((name, data));
        }
    }

    fn call(&self, op: &str, args: Value) -> Value {
        let session = self.host.session();
        let r = pages::plugin(session, &self.plugin).map_err(|e| ApiError::new("not_allowed", e)).and_then(|p| {
            PageHost { session, host: &*self.host, window: &NoWindow, plugin: &p, base: self.base.clone(), bound: None }.call(op, args)
        });
        match r {
            Ok(v) if api::as_file(&v).is_some() && api::find(op).is_some_and(|o| o.bytes) => ApiError::new("not_available", format!("{op} answers with a file only in a window")).json(),
            Ok(v) => json!({"ok": v}),
            Err(e) => e.json(),
        }
    }

    /// What the page is to hear for a subscription: its own events by name, and the API's.
    fn subscribe(&self, filter: &Value) -> Result<(Vec<String>, Option<Following>), ApiError> {
        let (own, rest): (Vec<String>, Vec<String>) = filter["events"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).partition(|n| n.starts_with("plugin."));
        if rest.is_empty() && !own.is_empty() {
            return Ok((own, None));
        }
        let plugin = pages::plugin(self.host.session(), &self.plugin).map_err(|e| ApiError::new("not_allowed", e))?;
        let following = Following::start(&*self.host, &plugin, json!({"events": rest, "ids": filter["ids"].as_array().cloned().unwrap_or_default()}))?;
        Ok((own, Some(following)))
    }

    /// Begins to tell it, once the page knows the subscription by its answer: before, it would drop what comes.
    fn listens(self: &Arc<Self>, sub: i64, own: Vec<String>, following: Option<Following>) {
        let mut f = self.follows.lock();
        if let Some(following) = following {
            f.heard.insert(sub);
            let page = Arc::downgrade(self);
            let _ = std::thread::Builder::new().name("page-events".into()).spawn(move || follow(&page, sub, following));
        }
        if !own.is_empty() {
            f.told.insert(sub, own);
        }
        for (name, data) in std::mem::take(&mut f.waiting) {
            self.tell_among(&mut f, name, data);
        }
    }

    /// The page's message `m`, answered.
    fn answer(self: &Arc<Self>, m: &Value) {
        let id = m["id"].as_i64().unwrap_or_default();
        let mut subscribed = None;
        let mut answer = if let Some(op) = m["op"].as_str() {
            self.call(op, m["args"].clone())
        } else if m["subscribe"].is_object() {
            match self.subscribe(&m["subscribe"]) {
                Ok(to) => {
                    subscribed = Some(to);
                    json!({"ok": {"sub": id}})
                }
                Err(e) => e.json(),
            }
        } else if let Some(sub) = m["unsubscribe"].as_i64() {
            let mut f = self.follows.lock();
            f.told.remove(&sub);
            f.heard.remove(&sub);
            json!({"ok": {}})
        } else if m["extractDone"].is_object() {
            if let Some(back) = &*self.back.lock() {
                let _ = back.send(m["extractDone"].clone());
            }
            json!({"ok": {}})
        } else if m["hello"] == true {
            json!({"ok": {"plugin": self.plugin}})
        } else {
            ApiError::new("not_available", "Without a window there is only the library").json()
        };
        answer["id"] = json!(id);
        self.send(answer);
        if let Some((own, following)) = subscribed {
            self.listens(id, own, following);
        }
    }
}

fn follow(page: &Weak<Page>, sub: i64, mut following: Following) {
    while let Some(p) = page.upgrade().filter(|p| p.follows.lock().heard.contains(&sub)) {
        match following.next(p.host.session(), &*p.host, FOLLOW_CHECK) {
            Ok(Some(event)) => p.send(json!({"sub": sub, "event": event})),
            Ok(None) => {}
            Err(Ended) => return,
        }
    }
}

/// The part of a file that was asked for, or all of it.
fn piece(path: &Path, kind: &str, part: Option<Part>) -> std::io::Result<File> {
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    let (from, to) = part.map_or((0, size), |p| (p.from, p.to.map_or(size, |t| t.saturating_add(1)).min(size)));
    let refused = |status| Ok(File { status, bytes: vec![], kind: kind.into() });
    if from >= to && part.is_some() {
        return refused(416);
    }
    if to - from > MAX_PIECE {
        return refused(413);
    }
    let mut bytes = Vec::with_capacity((to - from) as usize);
    f.seek(SeekFrom::Start(from))?;
    f.take(to - from).read_to_end(&mut bytes)?;
    Ok(File { status: if part.is_some() { 206 } else { 200 }, bytes, kind: kind.into() })
}

impl Outside for Page {
    fn file(&self, address: &str, part: Option<Part>) -> Option<File> {
        if address == self.kit {
            return Some(File { status: 200, bytes: CLIENT_JS.as_bytes().to_vec(), kind: "text/javascript; charset=utf-8".into() });
        }
        let rel = address.strip_prefix(&self.base)?.strip_prefix('/')?.split(['?', '#']).next()?;
        let found = || {
            let session = self.host.session();
            let plugin = pages::plugin(session, &self.plugin).ok()?;
            let Some(item) = rel.strip_prefix("~item/") else {
                let path = page_file(&plugin.dir, rel)?;
                return piece(&path, page_mime(&path), part).ok();
            };
            match pages::find_item(session, &self.plugin, item).ok()? {
                Found::File { path, mime, .. } => piece(&path, &mime, part).ok(),
                Found::Bytes { body, mime, .. } => Some(File { status: 200, bytes: body, kind: mime.into() }),
            }
        };
        Some(found().unwrap_or(File { status: 404, bytes: vec![], kind: String::new() }))
    }

    fn said(self: Arc<Self>, message: Value) {
        // where the pointer is and which keys were pressed come without an id
        if message["id"].is_i64() {
            let _ = std::thread::Builder::new().name("page-call".into()).spawn(move || self.answer(&message));
        }
    }

    fn log(&self, level: &str, text: &str) {
        let line = format!("plugin {}: {}", self.plugin, text.chars().take(4000).collect::<String>());
        match level {
            "error" => logging::error(&line),
            "warn" => logging::warn(&line),
            _ => logging::info(&line),
        }
    }

    fn went(&self, how: Result<(), String>) {
        if let Err(e) = how {
            *self.broken.lock() = Some(e);
        }
    }
}
