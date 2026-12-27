//! Files a window opened of a library on another computer, kept here by their addresses until room is needed (`kept`), so that they open at once the next time, and without that computer where the library has a copy.
//! That computer is still asked each time whether a file is the same, by its ETag, so none is ever shown that has changed there.

use std::collections::HashSet;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::Response;
use futures_util::{Stream, StreamExt};
use parking_lot::Mutex;
use tokio::sync::watch;

use crate::core::media::player::PLAYS;
use crate::core::remote::client::Link;
use crate::core::remote::kept::{self, File, Form};
use crate::core::remote::network::{self, Place};
use crate::core::remote::replica::Replica;
use crate::core::remote::service::{self, RAW_SOURCE};
use crate::core::system::{filesystem, net};

/// The families of `session::routes` that are kept; thumbnails come with a copy, and are left to the web view without one.
const FAMILIES: [&str; 7] = ["f", "p", "v", "w", "a", "x", "m"];
/// One file may take this part of the room.
const PART_OF_ROOM: u64 = 4;
/// How long nothing may have been on its way to the window before a file that was opened in parts is fetched whole.
/// A video that plays needs the connection to itself.
const LATER: Duration = Duration::from_secs(3);
/// The end of the names of files that aren't whole yet, and how long after its last byte one counts as cut off.
const PART: &str = "part";
const CUT_OFF: Duration = Duration::from_secs(24 * 60 * 60);

/// Removes what programs that ended left of files on their way.
pub(crate) fn tidy() {
    // <library>/opened/<two letters>/<name>
    let files = walkdir::WalkDir::new(kept::folder()).min_depth(4).max_depth(4).into_iter().filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == PART) && e.path().ancestors().nth(2).is_some_and(|f| f.ends_with("opened")));
    for f in files.filter(|e| e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|t| t > CUT_OFF)) {
        let _ = std::fs::remove_file(f.path());
    }
}

/// In the address of a clip that only plays under the pointer (`HoverPlayer.vue`), which is no reason to fetch the whole of it.
const GLANCE: &str = "glance=1";

/// Names a file by its address, without what changes with each opening of the library or is the same for all this device asks.
pub(super) fn key(path: &str, query: Option<&str>) -> Option<String> {
    // the pieces of a video that is being converted are of no use without the others
    let kept = FAMILIES.contains(&path.split('/').next()?) && !path.contains("/from/");
    kept.then(|| {
        let asked: Vec<&str> = query.unwrap_or("").split('&').filter(|q| !q.is_empty() && !q.starts_with("o=") && !q.starts_with(PLAYS) && *q != GLANCE).collect();
        if asked.is_empty() { path.to_string() } else { format!("{path}?{}", asked.join("&")) }
    })
}

/// A file kept here, as the answer it was.
pub(super) async fn send(f: &File, asked: &HeaderMap) -> Response {
    let versioned = f.key.contains("v=");
    let mut res = service::file_as(&kept::folder().join(&f.path), &f.mime, versioned, Some(&f.etag), asked, ()).await;
    if let Ok(v) = HeaderValue::from_str(&f.source) {
        if !f.source.is_empty() {
            res.headers_mut().insert(RAW_SOURCE, v);
        }
    }
    res
}

fn of_header<'a>(h: &'a HeaderMap, name: &header::HeaderName) -> &'a str {
    h.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default()
}

/// A request for a file, with what is here that may answer it.
#[derive(Clone)]
pub(super) struct Opening {
    place: Place,
    key: String,
    /// Below the library's address.
    route: String,
    glance: bool,
    here: Vec<File>,
}

impl Opening {
    /// `what`: the address below the library's.
    pub(super) async fn of(place: &Place, method: &Method, what: &str, query: Option<&str>) -> Option<Opening> {
        let path = what.strip_prefix("media/").filter(|_| method == Method::GET)?;
        let key = key(path, query)?;
        let mut o = Opening { place: place.clone(), route: format!("/{what}{}", query.map(|q| format!("?{q}")).unwrap_or_default()), glance: query.is_some_and(|q| q.split('&').any(|q| q == GLANCE)), key, here: vec![] };
        tokio::task::spawn_blocking(move || {
            let library = o.place.name();
            o.here.extend(kept::find(&library, Form::Answer, &o.key));
            // an item's own file, kept with the copy, is what these mostly answer with
            let id = o.key.split_once('/').filter(|(family, _)| matches!(*family, "f" | "v")).and_then(|(_, id)| id.split(['/', '?']).next()?.parse::<i64>().ok());
            if let Some(uid) = id.and_then(|id| Some(Replica::of(&o.place).open()?.read().ok()?.uids(&[id]).ok()?.pop()?.1)) {
                o.here.extend([Form::Original, Form::Converted].into_iter().filter_map(|form| kept::find(&library, form, &uid)));
            }
            o.here.retain(|f| !f.path.is_empty() && !f.etag.is_empty() && kept::folder().join(&f.path).is_file());
            o
        })
        .await
        .ok()
    }

    /// Has the computer answer that a file is still the same, when it is one of those here.
    pub(super) fn ask(&self, h: &mut HeaderMap) {
        let known: Vec<&str> = h.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).into_iter().chain(self.here.iter().map(|f| f.etag.as_str())).collect();
        if let (false, Ok(v)) = (self.here.is_empty(), HeaderValue::from_str(&known.join(", "))) {
            h.insert(header::IF_NONE_MATCH, v);
        }
    }

    /// The file here that this answer means, unless the window has it itself.
    pub(super) async fn same(&self, res: &HeaderMap, asked: &HeaderMap) -> Option<Response> {
        let etag = of_header(res, &header::ETAG);
        let f = self.here.iter().find(|f| f.etag == etag)?;
        if of_header(asked, &header::IF_NONE_MATCH).contains(etag) {
            return None;
        }
        let (library, form, key) = (self.place.name(), f.form, f.key.clone());
        tokio::task::spawn_blocking(move || kept::used(&library, form, &key));
        Some(send(f, asked).await)
    }

    /// Passes an answer on and keeps it once it was whole. One asked for in parts is fetched whole afterwards.
    pub(super) fn keep(self, link: &Arc<Link>, later: &Arc<Later>, res: Response) -> Response {
        let busy = later.busy();
        let etag = of_header(res.headers(), &header::ETAG).to_string();
        let length: Option<u64> = of_header(res.headers(), &header::CONTENT_LENGTH).parse().ok();
        // what a part is of
        let whole = match res.status() {
            StatusCode::OK => length,
            StatusCode::PARTIAL_CONTENT => of_header(res.headers(), &header::CONTENT_RANGE).rsplit('/').next().and_then(|n| n.parse().ok()),
            _ => None,
        };
        let (parts, body) = res.into_parts();
        let pass = |parts, writing, fetch| Response::from_parts(parts, Body::from_stream(Passing { body: body.into_data_stream().boxed(), writing, fetch, _busy: busy }));
        let Some(whole) = whole.filter(|n| *n > 0 && !etag.is_empty() && *n <= network::load().cache_limit() / PART_OF_ROOM) else { return pass(parts, None, None) };
        let writing = if length == Some(whole) { Writing::begin(&self, &parts.headers, whole) } else { None };
        let fetch = (!self.glance).then(|| Fetch { opening: self, link: link.clone(), later: later.clone() });
        if length != Some(whole) {
            fetch.into_iter().for_each(Fetch::later);
            return pass(parts, None, None);
        }
        let fetch = fetch.filter(|_| writing.is_some());
        pass(parts, writing, fetch)
    }
}

/// Files being fetched whole, or waiting for it.
pub(super) struct Later {
    wanted: Mutex<HashSet<(String, String)>>,
    one: tokio::sync::Semaphore,
    /// How many answers are on their way to the window.
    passing: watch::Sender<usize>,
}

impl Default for Later {
    fn default() -> Self {
        Later { wanted: Default::default(), one: tokio::sync::Semaphore::new(1), passing: watch::Sender::new(0) }
    }
}

impl Later {
    fn busy(self: &Arc<Self>) -> Busy {
        self.passing.send_modify(|n| *n += 1);
        Busy(self.clone())
    }

    /// Waits until nothing has been on its way for a while.
    async fn quiet(&self) {
        let mut passing = self.passing.subscribe();
        loop {
            let _ = passing.wait_for(|n| *n == 0).await;
            if tokio::time::timeout(LATER, passing.wait_for(|n| *n > 0)).await.is_err() {
                return;
            }
        }
    }
}

/// Counts an answer for as long as it is on its way.
struct Busy(Arc<Later>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.passing.send_modify(|n| *n -= 1);
    }
}

struct Fetch {
    opening: Opening,
    link: Arc<Link>,
    later: Arc<Later>,
}

impl Fetch {
    fn later(self) {
        if net::metered() {
            return;
        }
        let name = (self.opening.place.name(), self.opening.key.clone());
        if !self.later.wanted.lock().insert(name.clone()) {
            return;
        }
        tokio::spawn(async move {
            if let Ok(_one) = self.later.one.acquire().await {
                self.later.quiet().await;
                // the window may be on another library by now
                if !self.link.is_over() {
                    self.whole().await;
                }
            }
            self.later.wanted.lock().remove(&name);
        });
    }

    async fn whole(&self) -> Option<()> {
        let route = format!("/l/{}{}", self.opening.place.library, self.opening.route);
        let res = self.link.begin(Method::GET, &route, None, &[]).await.ok()?;
        let length: u64 = of_header(res.headers(), &header::CONTENT_LENGTH).parse().ok()?;
        let mut writing = Writing::begin(&self.opening, res.headers(), length)?;
        let mut parts = res.into_body().into_data_stream();
        while let Some(part) = self.link.go_on(&mut parts).await.ok()? {
            writing.add(&part);
            if self.link.is_over() {
                return None;
            }
            if *self.later.passing.borrow() > 0 {
                self.later.quiet().await;
            }
        }
        writing.end();
        Some(())
    }
}

/// A file on its way, which goes again unless it came whole.
struct Writing {
    library: String,
    file: Option<std::fs::File>,
    tmp: PathBuf,
    length: u64,
    written: u64,
    as_kept: File,
}

impl Writing {
    fn begin(o: &Opening, h: &HeaderMap, length: u64) -> Option<Writing> {
        let library = o.place.name();
        let name = blake3::hash(o.key.as_bytes()).to_hex();
        let folder = kept::folder().join(&library).join("opened");
        if filesystem::free_space(&kept::folder()).is_some_and(|free| free < length + crate::core::remote::replica::SPARE_SPACE) {
            return None;
        }
        let to = folder.join(&name[..2]).join(&name[..32]);
        std::fs::create_dir_all(to.parent()?).ok()?;
        let tmp = to.with_extension(format!("{:x}.{PART}", fastrand::u32(..)));
        let as_kept = File { form: Form::Answer, key: o.key.clone(), path: kept::named_in(&to), bytes: length, size: 0, mtime: None, etag: of_header(h, &header::ETAG).into(), mime: of_header(h, &header::CONTENT_TYPE).into(), source: of_header(h, &RAW_SOURCE).into(), kept: false };
        Some(Writing { library, file: Some(std::fs::File::create(&tmp).ok()?), tmp, length, written: 0, as_kept })
    }

    /// Small pieces go to the system's own cache, which takes no longer than passing them on.
    fn add(&mut self, part: &Bytes) {
        use std::io::Write;
        self.written += part.len() as u64;
        if self.file.as_mut().is_some_and(|f| f.write_all(part).is_err()) {
            self.file = None;
        }
    }

    fn end(mut self) {
        let Some(file) = self.file.take().filter(|_| self.written == self.length) else { return };
        tokio::task::spawn_blocking(move || {
            if file.sync_all().is_err() {
                return;
            }
            drop(file);
            let to = kept::folder().join(&self.as_kept.path);
            // one that is being read stays, and is asked about again the next time
            if std::fs::rename(&self.tmp, &to).is_ok() && kept::note(&self.library, &self.as_kept).is_ok() {
                let _ = kept::trim(network::load().cache_limit());
            }
        });
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        // closed first, or Windows keeps it
        self.file = None;
        let _ = std::fs::remove_file(&self.tmp);
    }
}

/// An answer on its way to the window.
struct Passing {
    body: futures_util::stream::BoxStream<'static, Result<Bytes, axum::Error>>,
    writing: Option<Writing>,
    fetch: Option<Fetch>,
    _busy: Busy,
}

impl Stream for Passing {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let next = std::task::ready!(self.body.as_mut().poll_next(cx));
        match &next {
            Some(Ok(part)) => {
                if let Some(w) = self.writing.as_mut() {
                    w.add(part);
                }
            }
            Some(Err(_)) => self.writing = None,
            None => {
                self.fetch = None;
                if let Some(w) = self.writing.take() {
                    w.end();
                }
            }
        }
        Poll::Ready(next)
    }
}

impl Drop for Passing {
    fn drop(&mut self) {
        // the length is known, so a server may end without the last word being read here
        match self.writing.take() {
            Some(w) if w.written == w.length => w.end(),
            // a player reads as far as it needs
            _ => {
                if let Some(f) = self.fetch.take() {
                    f.later();
                }
            }
        }
    }
}
