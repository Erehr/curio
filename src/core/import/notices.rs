//! What Curio tells of an add in a system notification: the app tells of the items every add made, and the core works out from an add's pieces what failed or was there already.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::api::{self, Caller, Host};
use crate::core::db::Db;
use crate::core::library::changes::Changed;
use crate::core::library::instance;
use crate::core::remote::carrier;
use crate::core::system::locale;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Added,
    /// Skipped: the library already holds it.
    Already,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notice {
    pub kind: Kind,
    pub library: PathBuf,
    /// The items added, by id.
    pub items: Vec<String>,
    pub names: Vec<String>,
    /// The folder they went to, by name and id.
    pub folder: Option<String>,
    pub folder_id: Option<i64>,
    /// What failed, in words, without the address.
    pub errors: Vec<String>,
    /// The item the library already held.
    pub of: Option<String>,
    /// Downloads that may be sent again: those that failed, or were skipped as already there.
    pub again: Vec<String>,
}

impl Notice {
    /// Takes in a later add to the same library, so a run of saves is told once.
    pub fn absorb(&mut self, o: Notice) {
        self.items.extend(o.items);
        self.names.extend(o.names);
        self.errors.extend(o.errors);
        if self.folder_id != o.folder_id || self.folder != o.folder {
            self.folder = None;
            self.folder_id = None;
        }
    }
}

type Sink = Box<dyn Fn(Notice) + Send + Sync>;

static SINK: OnceLock<Sink> = OnceLock::new();

/// Where notices go; the app sets it once. Without one, as in tools, they go nowhere.
pub fn set_sink(f: Sink) {
    let _ = SINK.set(f);
}

/// Whether anyone is told of notices.
pub fn heard() -> bool {
    SINK.get().is_some()
}

pub fn post(n: Notice) {
    if let Some(s) = SINK.get() {
        s(n);
    }
}

/// An error without the address it starts with, which a person has just sent.
fn plain(e: &str) -> String {
    match e.split_once(": ") {
        Some((head, rest)) if head.contains("://") => rest.to_string(),
        _ => e.to_string(),
    }
}

/// What is left to tell of an add made of `pieces` (`{ ids, names, errors, duplicates, folder }`, each with the download it came from, if any), its items being told of as the library adds them: what failed, or that all of it was there already.
pub fn of_rest(library: PathBuf, pieces: &[(Value, Option<String>)]) -> Option<Notice> {
    let mut n = Notice { kind: Kind::Failed, library, items: vec![], names: vec![], folder: None, folder_id: None, errors: vec![], of: None, again: vec![] };
    let strings = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() };
    let (mut skipped, mut failed) = (vec![], vec![]);
    let mut added = false;
    for (p, record) in pieces {
        added |= p["ids"].as_array().is_some_and(|a| !a.is_empty());
        let errors = strings(&p["errors"]);
        if !errors.is_empty() && p["ids"].as_array().is_none_or(|a| a.is_empty()) {
            failed.extend(record.clone());
        }
        n.errors.extend(errors.iter().map(|e| plain(e)));
        for d in p["duplicates"].as_array().into_iter().flatten().filter(|d| d["skipped"].as_bool() == Some(true)) {
            n.of = n.of.or_else(|| d["of"].as_str().map(String::from));
            skipped.extend(record.clone());
        }
    }
    if !n.errors.is_empty() {
        n.again = failed;
        return Some(n);
    }
    if n.of.is_some() && !added {
        n.kind = Kind::Already;
        n.again = skipped;
        return Some(n);
    }
    None
}

/// A notice of what was just added by a drop on the window, over the API or by Auto-Import; a scan, a copy, a restore and provisional mid-import batches add nothing new to tell of.
pub fn of_added(db: &Db, library: &Path, c: &Changed) -> Option<Notice> {
    if c.provisional || c.added.is_empty() || !matches!(c.how, "window" | "api" | "autoImport") {
        return None;
    }
    let first = c.added[0];
    let items: Vec<String> = db.uids(&c.added).ok()?.into_iter().map(|i| i.1).collect();
    let name = db.asset(first).ok()?.map(|a| a.name);
    let folders = db.assets_folders(&c.added).ok()?;
    let common = folders.get(&first).and_then(|fs| fs.first()).filter(|f| c.added.iter().all(|id| folders.get(id).is_some_and(|list| list.iter().any(|x| x.id == f.id))));
    let (folder_id, folder) = common.map(|f| (f.id, f.name.clone())).unzip();
    (!items.is_empty()).then(|| Notice { kind: Kind::Added, library: library.to_path_buf(), items, names: name.into_iter().collect(), folder, folder_id, errors: vec![], of: None, again: vec![] })
}

/// Adds made one after another are told in one notice, once none has come for this long: a long import is told at its end.
const GATHER: Duration = Duration::from_millis(1200);

/// The adds gathered so far, and the turn of the last.
static GATHERED: Mutex<Option<(Notice, u64)>> = Mutex::new(None);
static TURN: AtomicU64 = AtomicU64::new(0);

/// Whether adds are being gathered that nobody was told of yet.
pub fn gathering() -> bool {
    GATHERED.lock().is_some()
}

/// Has `tell` tell of a notice, of adds once they are gathered.
pub fn gather(n: Notice, tell: impl Fn(Notice) + Send + 'static) {
    if n.kind != Kind::Added {
        return tell(n);
    }
    let turn = TURN.fetch_add(1, Ordering::Relaxed);
    let other = {
        let mut g = GATHERED.lock();
        match g.as_mut() {
            Some((held, last)) if held.library == n.library => {
                held.absorb(n);
                *last = turn;
                None
            }
            _ => g.replace((n, turn)).map(|h| h.0),
        }
    };
    // another library's adds, told now that this one's began
    if let Some(o) = other {
        tell(o);
    }
    std::thread::spawn(move || {
        std::thread::sleep(GATHER);
        let due = {
            let mut g = GATHERED.lock();
            if g.as_ref().is_some_and(|(_, last)| *last == turn) { g.take().map(|h| h.0) } else { None }
        };
        if let Some(n) = due {
            tell(n);
        }
    });
}

fn where_to(n: &Notice) -> String {
    let lib = carrier::named(&n.library).0;
    match &n.folder {
        Some(f) => format!("{lib} › {f}"),
        None => lib,
    }
}

/// The title, the text, and the action type that gives the notification its button. Counts follow a colon ("Added: 12"), so the words need no plural forms in any language.
pub fn words(n: &Notice) -> (String, String, Option<&'static str>) {
    match n.kind {
        Kind::Added => {
            let title = match (n.items.len(), n.names.first()) {
                (1, Some(name)) => name.clone(),
                (k, _) => locale::text("notice.added", &[("count", &k.to_string())]),
            };
            let mut body = locale::text("notice.addedTo", &[("place", &where_to(n))]);
            if !n.errors.is_empty() {
                body += &format!(" · {}", locale::text("notice.failed", &[("count", &n.errors.len().to_string())]));
            }
            (title, body, None)
        }
        Kind::Already => (locale::text("notice.already", &[]), instance::library_name(&n.library), (!n.again.is_empty()).then_some("already")),
        Kind::Failed => {
            let title = if n.errors.len() > 1 { locale::text("notice.notAddedCount", &[("count", &n.errors.len().to_string())]) } else { locale::text("notice.notAdded", &[]) };
            (title, n.errors.first().cloned().unwrap_or_default(), (!n.again.is_empty()).then_some("failed"))
        }
    }
}

/// Settings › Notifications › Import notifications: every add, adds made while no window of Curio's is in front (unless set), failures only, or none.
pub fn wanted(settings: &Value, kind: Kind, in_front: bool) -> bool {
    match settings["addNotices"].as_str().unwrap_or("background") {
        "off" => false,
        "failures" => kind != Kind::Added,
        "all" => true,
        _ => kind != Kind::Added || !in_front,
    }
}

/// Has the window show what a notice tells of. One just made answers once it has loaded its library.
pub fn reveal(host: &dyn Host, n: &Notice) -> Result<(), String> {
    let window = Caller::window();
    let items: Vec<String> = if n.kind == Kind::Already { n.of.iter().cloned().collect() } else { n.items.clone() };
    if items.is_empty() {
        return Ok(());
    }
    let ask = |op: &str, args: Value| api::handle(host, &window, op, args);
    let all = || ask("view.show", json!({"what": "all"}));
    let select = || ask("selection.set", json!({"ids": items}));
    let place = n.folder_id.map_or_else(|| json!({"what": "all"}), |id| json!({"what": "folder", "id": id}));
    let mut last = String::new();
    for _ in 0..60 {
        let shown = ask("view.show", place.clone()).or_else(|e| if n.folder_id.is_some() && e.code == "not_found" { all() } else { Err(e) }).and_then(|_| select()).and_then(|found| {
            if n.folder_id.is_some() && found["selected"].as_u64() == Some(0) { all().and_then(|_| select()) } else { Ok(found) }
        });
        match shown {
            Ok(_) => return Ok(()),
            Err(e) => last = e.message,
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(last)
}
