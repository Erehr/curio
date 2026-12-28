//! The computers whose libraries are listed here, as a person changes and sees them, for every shell that has such a list; `client` reaches them and `network` keeps them.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::Method;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::core::api::ApiError;
use crate::core::library::instance;
use crate::core::remote::client::{self, Link};
use crate::core::remote::network::{self, Computer, Place, Shared};
use crate::core::remote::replica::Replica;
use crate::core::remote::{keeper, tls};
use crate::core::said::Said;
use crate::core::system::logging;

/// Runs what asks other computers where its connections live, whichever thread waits for it.
pub(crate) async fn ask<T: Send + 'static>(work: impl std::future::Future<Output = Result<T, ApiError>> + Send + 'static) -> Result<T, ApiError> {
    client::runtime().spawn(work).await.map_err(|e| ApiError::from(e.to_string()))?
}

/// Which computers couldn't say what they share, and why; None for one that did.
pub(crate) type Problems = Vec<(String, Option<ApiError>)>;

/// Keeps what a computer says it shares, with what was chosen for its libraries here. Answers whether the list changed.
pub(super) fn keep(computer: &str, there: Vec<Shared>) -> Result<bool, String> {
    network::change(|n| Ok(n.computers.iter_mut().find(|c| c.id == computer).is_some_and(|c| c.shares(there))))
}

/// Asks every computer, each through its `link`, what it shares now. Answers which couldn't say, and whether the list changed.
pub(crate) async fn refresh(link: impl Fn(&Computer) -> Arc<Link>) -> Result<(Problems, bool), ApiError> {
    let asked: Vec<(Computer, Arc<Link>)> = network::load().computers.into_iter().map(|c| (c.clone(), link(&c))).collect();
    let got = ask(async move { Ok(futures_util::future::join_all(asked.into_iter().map(|(c, link)| async move { (c.id, link.libraries().await) })).await) }).await?;
    let mut changed = false;
    let mut out = vec![];
    for (id, there) in got {
        out.push(match there {
            Ok(list) => {
                changed |= keep(&id, list)?;
                (id, None)
            }
            Err(e) => (id, Some(e)),
        });
    }
    Ok((out, changed))
}

/// How often reading the list of libraries has the computers asked for what changed there: one may have been renamed, shared or taken back.
const ASK_AGAIN: Duration = Duration::from_secs(60);

/// Whether it is time to ask them again; the caller then does.
pub(crate) fn due() -> bool {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock();
    if last.is_some_and(|t| t.elapsed() < ASK_AGAIN) || network::load().computers.is_empty() {
        return false;
    }
    *last = Some(Instant::now());
    true
}

/// Counts the libraries chosen to be shown.
static CHOSEN: AtomicU64 = AtomicU64::new(0);

/// Notes that a library was chosen to be shown, so one chosen before that is still opening on another computer no longer is.
pub(crate) fn chosen() -> u64 {
    CHOSEN.fetch_add(1, Ordering::Relaxed) + 1
}

/// Has its computer open the library of `place`, unless a copy of it here is shown instead; what can't be opened is an error, before anything here has changed. Notes what else that computer shares now, and answers whether that changed the list.
pub(crate) async fn opens(link: Arc<Link>, computer: &Computer, place: &Place) -> Result<bool, ApiError> {
    let mine = chosen();
    let copied = Replica::of(place).state().is_some();
    if copied && link.is_away() {
        return Ok(false);
    }
    let there = link.clone();
    let asked = ask(async move {
        if copied {
            there.reach_soon().await?;
        }
        there.libraries().await
    });
    let there = match asked.await {
        // its copy here is shown
        Err(e) if copied && client::unreached(&e) => return Ok(false),
        got => got?,
    };
    if !there.iter().any(|l| l.id == place.library) {
        let name = &computer.name;
        return Err(ApiError::said("not_shared", Said::new("errors.network.notShared", json!({"computer": name}), format!("{name} no longer shares this library."))));
    }
    // listed there, it may still not open, as with its drive unplugged
    let start = format!("/l/{}/start", place.library);
    match ask(async move { link.begin(Method::GET, &start, None, &[]).await.map(drop) }).await {
        Err(e) if copied && client::unreached(&e) => {}
        opened => opened?,
    }
    if CHOSEN.load(Ordering::Relaxed) != mine {
        return Err("Another library was chosen meanwhile".into());
    }
    Ok(keep(&computer.id, there)?)
}

/// The libraries of other computers as they stand in the list, `current` the folder of the one that is open.
pub(crate) fn listed(current: Option<&Path>) -> Vec<Value> {
    let n = network::load();
    let all = n.computers.iter().flat_map(|c| c.libraries.iter().filter(|l| !l.hidden).map(move |l| (c, l)));
    all.map(|(c, l)| {
        let folder = Place::new(&c.id, &l.id).folder();
        let me = current == Some(folder.as_path());
        json!({"path": folder, "id": l.id, "name": l.name, "icon": l.icon, "color": l.color, "current": me, "openElsewhere": !me && instance::holder(&folder).is_some(), "exists": true, "computer": {"id": c.id, "name": c.name}})
    })
    .collect()
}

/// The computers with their libraries, as Settings shows them.
pub(crate) fn shown(problems: &Problems) -> Value {
    let n = network::load();
    let computers = n.computers.iter().map(|c| {
        let asked = problems.iter().find(|(id, _)| *id == c.id);
        let libraries: Vec<Value> = c.libraries.iter().map(|l| json!({"id": l.id, "path": Place::new(&c.id, &l.id).folder(), "name": l.name, "icon": l.icon, "color": l.color, "shown": !l.hidden, "copy": l.keep().name()})).collect();
        json!({"id": c.id, "name": c.name, "address": c.addresses.first(), "libraries": libraries, "reached": asked.map(|(_, e)| e.is_none()), "problem": asked.and_then(|(_, e)| e.as_ref())})
    });
    json!({"computers": computers.collect::<Vec<_>>()})
}

/// `find` says who is at a link or address, `add` signs in there with the link's invitation or a code, `remove` signs out of the computer `id`, and `show` has its `library` in the list or not.
#[derive(Deserialize)]
pub(crate) struct Change {
    pub(crate) op: String,
    pub(crate) given: Option<String>,
    pub(crate) code: Option<String>,
    pub(crate) fingerprint: Option<String>,
    pub(crate) id: Option<String>,
    pub(crate) library: Option<String>,
    pub(crate) show: Option<bool>,
}

impl Change {
    /// Does it and answers what Settings shows then; `changed` is called once the list is another. A computer that is `in_use` isn't removed.
    pub(crate) async fn done(self, in_use: impl Fn(&Computer) -> bool, changed: impl Fn()) -> Result<Value, ApiError> {
        let id = self.id.unwrap_or_default();
        match self.op.as_str() {
            "find" => {
                let met = client::met(&self.given.unwrap_or_default())?;
                let compared = met.fingerprint.is_none();
                let (met, there) = ask(client::look_up(met)).await?;
                let spoken = met.fingerprint.as_deref().filter(|_| compared).map(tls::spoken);
                Ok(json!({"id": there.id, "name": there.name, "address": met.address, "invited": met.secret.is_some(), "fingerprint": met.fingerprint, "spoken": spoken}))
            }
            "add" => {
                let mut met = client::met(&self.given.unwrap_or_default())?;
                // the one the person compared, so nobody else can step in between
                met.fingerprint = self.fingerprint.or(met.fingerprint);
                let code = self.code.or(met.secret.clone()).unwrap_or_default();
                let new = ask(async move { client::pair(met, &code).await }).await?;
                changed();
                Ok(json!({"id": new.id, "name": new.name, "libraries": new.libraries.iter().map(|l| json!({"path": Place::new(&new.id, &l.id).folder(), "name": l.name, "icon": l.icon, "color": l.color})).collect::<Vec<_>>()}))
            }
            "remove" => {
                let Some(old) = network::load().computer(&id).cloned() else { return Ok(shown(&vec![])) };
                if in_use(&old) {
                    return Err(ApiError::said("busy", Said::new("errors.network.inUse", json!({"computer": old.name}), format!("A library of {} is open in another window. Close it or switch to another library first.", old.name))));
                }
                network::change(|n| {
                    n.computers.retain(|c| c.id != id);
                    n.current = n.current.take().filter(|c| Place::named(c).is_some_and(|p| p.computer != id));
                    Ok(())
                })?;
                changed();
                for l in &old.libraries {
                    let place = Place::new(&id, &l.id);
                    let folder = place.folder();
                    // waits for what keeps the copy up to date, so not on a thread that others need
                    let gone = client::runtime().spawn_blocking(move || keeper::forget(&place)).await.unwrap_or_else(|e| Err(e.to_string()));
                    if let Err(e) = gone {
                        logging::warn(&format!("a copy of a library that left the list is still there: {e}"));
                    }
                    // only the lock file Curio left there
                    let _ = std::fs::remove_file(folder.join("instance.lock"));
                    let _ = std::fs::remove_dir(&folder);
                }
                // a computer that is off keeps this one in its list, where it can be removed
                let left = ask(async move { Link::new(&old).leave().await }).await.is_ok();
                let mut now = shown(&vec![]);
                now["signedOut"] = json!(left);
                Ok(now)
            }
            "show" => {
                network::change(|n| {
                    for l in n.computers.iter_mut().filter(|c| c.id == id).flat_map(|c| c.libraries.iter_mut()).filter(|l| Some(&l.id) == self.library.as_ref()) {
                        l.hidden = self.show == Some(false);
                    }
                    Ok(())
                })?;
                changed();
                Ok(shown(&vec![]))
            }
            other => Err(format!("unknown network op {other}").into()),
        }
    }
}
