//! A library of another computer while that one can't be reached: its copy here (`replica`) answers what a window asks, with the code and in the contract of `service`, but for reading alone.

use std::path::PathBuf;
use std::sync::{Arc, Weak};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Request};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::broadcast::Receiver;
use tokio_util::sync::CancellationToken;

use crate::core::api::{self, ApiConfig, ApiError, Caller, LibraryChange};
use crate::core::db::Db;
use crate::core::library::instance::Holder;
use crate::core::library::{reading, Library, Openings};
use crate::core::model::AssetKind;
use crate::core::remote::feed::Feed;
use crate::core::remote::kept::{self, File, Form};
use crate::core::remote::network::Place;
use crate::core::remote::opened;
use crate::core::remote::outbox::{self, Read};
use crate::core::remote::overlay::{Overlay, Wanted};
use crate::core::remote::replica::Replica;
use crate::core::remote::service::{answered, error, facts, found, takes_gzip, HERE, OPENED, PING};
use crate::core::said::Said;
use crate::core::session::calls::{self, Answer, Front};
use crate::core::session::media::source;
use crate::core::session::routes;
use crate::core::session::Session;
use crate::core::system::{logging, net};

type R<T> = Result<T, String>;

/// The shared commands that only read, which a copy answers as the library would.
const READS: &[&str] = &[
    "search", "card_field_counts", "spectrum_colors", "filter_facets", "field_facets", "smart_buckets", "root_dirs", "root_dir_covers", "folder_items", "place_items", "place_types", "folder_covers", "tag_group_covers", "tag_group_items", "tags_together",
    "item_uids", "item_summaries", "item_summaries_by_uid", "asset_detail", "assets_brief", "list_cells", "selection_summary", "sidebar", "status",
    "font_describe", "font_glyph_names", "font_face_bytes", "item_histogram", "subtitle_tracks", "subtitle_part", "model_state_get",
];

/// Those that are answered from here in another way, or that a window sends along without anyone asking for them.
const OWN: &[&str] = &["contributions", "library_json", "downloads_list", "downloader_options", "prioritize_thumbs", "mark_used"];

/// What is asked about reading, which goes on here and is sent once the library is there again (`outbox`).
const READING: &[&str] = &["reader_state_get", "reader_state_set", "asset_detail", "item.get", "item.update"];

/// The edits that can be made without the library (`overlay`), which gets them once it can be reached.
const EDITS: &[&str] = &["item.update", "item.addTags", "item.removeTags", "item.addToFolders", "item.removeFromFolders"];

/// The API operations that only read the library's database and files.
const OPERATIONS: &[&str] = &[
    "item.query", "item.count", "item.values", "item.get", "item.getMany", "item.exif", "item.pngText", "item.similar",
    "folder.list", "folder.get", "folder.items", "folder.recent",
    "smartFolder.list", "smartFolder.get", "smartFolder.items",
    "tag.list", "tag.get", "tagGroup.list",
    "field.list", "field.get", "field.facets",
    "location.list", "library.stats", "query.validate", "query.facets", "archive.list",
];

/// Whether this may be asked again when nobody knows whether it was heard, by another computer or by its copy here.
pub(super) fn repeats(name: &str) -> bool {
    [READS, OWN, READING, OPERATIONS].iter().any(|list| list.contains(&name))
}

/// What the engine asks of a process, for a copy: it has a library to read and nothing else.
struct Host {
    session: Session,
    name: String,
}

impl api::Host for Host {
    /// Names the library in messages and nothing more; no such folder has to be there.
    fn library(&self) -> Option<PathBuf> {
        self.session.db_path.read().as_ref().map(|_| PathBuf::from(&self.name))
    }

    fn me(&self) -> Holder {
        Holder { pid: std::process::id(), ..Default::default() }
    }

    fn read(&self, f: &mut dyn FnMut(&Db)) -> R<()> {
        self.session.read(|db| {
            f(db);
            Ok(())
        })
    }

    fn with_library(&self, _: &mut dyn FnMut(&Library)) -> R<()> {
        Err(NOT_HERE.into())
    }

    fn selection(&self) -> Vec<i64> {
        vec![]
    }

    fn recent_folders(&self) -> Vec<i64> {
        vec![]
    }

    fn config(&self) -> ApiConfig {
        ApiConfig::default()
    }

    fn change_library(&self, _: LibraryChange) -> R<PathBuf> {
        Err(NOT_HERE.into())
    }

    fn windows(&self) -> bool {
        false
    }

    fn open_address(&self, _: &str) -> R<()> {
        Err(NOT_HERE.into())
    }
}

const NOT_HERE: &str = "This needs the computer with the library";

/// One library as its copy shows it.
pub(crate) struct Away {
    host: Arc<Host>,
    computer: String,
    pub(super) replica: Replica,
    /// Shown instead of the copy while that lacks what was edited here.
    overlay: Mutex<Option<Overlay>>,
    /// Tells the windows of those edits.
    feed: Feed,
}

/// The copies this process shows, which let go of one that is deleted.
static SHOWN: Mutex<Vec<Weak<Away>>> = Mutex::new(Vec::new());

/// Closes the copy of a library wherever this process shows it, so that its files can be removed.
pub(super) fn let_go(place: &Place) {
    close(|p| p == place);
}

/// The computer answers for itself again: the databases with the edits made here, each as large as the library's, are made anew when they are needed.
pub(super) fn rest(computer: &str) {
    close(|p| p.computer == computer);
}

/// The person decided about edits that weren't made: windows that show the copy show it without them, or with them again.
pub(super) fn decided(place: &Place) {
    close(|p| p == place);
    for away in SHOWN.lock().iter().filter_map(Weak::upgrade).filter(|a| a.replica.place == *place) {
        away.feed.tell(&json!({"kind": "missed"}));
    }
}

fn close(of: impl Fn(&Place) -> bool) {
    let shown: Vec<Arc<Away>> = SHOWN.lock().iter().filter_map(Weak::upgrade).collect();
    for away in shown.iter().filter(|a| of(&a.replica.place)) {
        let mut overlay = away.overlay.lock();
        away.session().show_copy(None);
        *overlay = None;
    }
}

/// A change was asked for that only the computer with the library can make.
fn read_only(computer: &str) -> Response {
    let said = Said::new("errors.copy.readOnly", json!({"computer": computer}), format!("Not available while {computer} can't be reached."));
    (StatusCode::UNPROCESSABLE_ENTITY, Json(ApiError::said("offline", said))).into_response()
}

impl Away {
    /// The copy of a library, when there is one that can be read.
    pub(crate) fn of(place: &Place, name: &str, computer: &str) -> Option<Arc<Away>> {
        let away = Arc::new(Away { host: Arc::new(Host { session: Session::default(), name: name.into() }), computer: computer.into(), replica: Replica::of(place), overlay: Mutex::new(None), feed: Feed::default() });
        let mut shown = SHOWN.lock();
        shown.retain(|a| a.strong_count() > 0);
        shown.push(Arc::downgrade(&away));
        drop(shown);
        away.there().then_some(away)
    }

    /// Whether there is a copy to read; it is the newest one from then on.
    pub(crate) fn there(&self) -> bool {
        let mut overlay = self.overlay.lock();
        let Some(state) = self.replica.state() else {
            return self.replica.show_in(self.session());
        };
        let base = self.replica.dir.join(&state.file);
        if overlay.as_ref().map_or_else(|| self.session().db_path.read().as_ref() == Some(&base), |o| o.base == base) {
            return true;
        }
        if !self.replica.show_in(self.session()) {
            return false;
        }
        *overlay = None;
        if outbox::mark(&self.replica.place, state.current).is_ok_and(|(n, _)| n > 0) {
            if let Err(e) = self.begin(&mut overlay) {
                logging::warn(&format!("changes made offline can't be shown: {e}"));
            }
        }
        true
    }

    /// The computer went away again: what was sent to it since the last time may have come out differently.
    pub(super) fn again(&self) {
        let mut overlay = self.overlay.lock();
        if overlay.is_none() {
            return;
        }
        let current = self.replica.state().map_or(0, |s| s.current);
        if overlay.as_ref().is_some_and(|o| !o.holds(&self.replica.place, current)) {
            self.session().show_copy(None);
            *overlay = None;
        }
    }

    /// Shows a database of its own from now on, made of the copy with the edits that lacks.
    fn begin<'a>(&self, overlay: &'a mut Option<Overlay>) -> R<&'a mut Overlay> {
        let state = self.replica.state().ok_or(NOT_HERE)?;
        let now = self.replica.open().ok_or(NOT_HERE)?;
        let made = overlay.insert(Overlay::of(&self.replica, &now, state.current)?);
        self.session().show_copy(Some((made.path.clone(), made.files.clone())));
        Ok(made)
    }

    pub(crate) fn session(&self) -> &Session {
        &self.host.session
    }

    /// Answers what a window asks of the library at `path`, its part of the address without the library's: `start`, `call/<name>`, `media/…` or `events`. `back` ends the events, once the computer can be reached again.
    pub(super) async fn answer(self: &Arc<Away>, path: &str, req: Request, back: CancellationToken) -> Response {
        let me = self.clone();
        let seen = req.headers().get(OPENED).and_then(|v| v.to_str().ok()).or_else(|| req.uri().query()?.split('&').find_map(|q| q.strip_prefix("opened="))).map(String::from);
        let shows = !path.starts_with("media/");
        let known = tokio::task::spawn_blocking(move || {
            // another process may have sent or settled some
            if shows {
                me.again();
            }
            if !me.there() {
                return Err(StatusCode::NOT_FOUND);
            }
            // ids from an opening the copy knows nothing of may mean other items there; those given out after it was made are of items it doesn't have, and are given to no other
            let goes_on = seen.is_none_or(|s| me.session().read(|db| Ok(Openings::noted(db).know(&s))).unwrap_or(false));
            if goes_on { Ok(me.session().seen().unwrap_or_default()) } else { Err(StatusCode::CONFLICT) }
        });
        let opened = match known.await {
            Ok(Ok(opened)) => opened,
            Ok(Err(StatusCode::CONFLICT)) => return error(StatusCode::CONFLICT, "reopened", "The copy is of another time, so its ids may mean other items"),
            _ => return error(StatusCode::NOT_FOUND, "unreachable", "There is no copy of this library here"),
        };
        match path.split_once('/').unwrap_or((path, "")) {
            ("start", _) => Json(self.facts(opened)).into_response(),
            ("call", name) => self.call(name, req).await,
            ("media", file) => self.media(file, req).await,
            ("events", _) => {
                let (mut parts, _) = req.into_parts();
                match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
                    Ok(ws) => {
                        let ready = json!({"kind": "ready", "opened": opened, "copy": self.replica.state().map(|s| s.current), "barred": net::kept_off()});
                        let news = self.feed.listen();
                        ws.on_upgrade(move |socket| tell(socket, ready, news, back))
                    }
                    Err(e) => e.into_response(),
                }
            }
            _ => read_only(&self.computer),
        }
    }

    fn facts(&self, opened: String) -> Value {
        let mut facts = facts(json!(self.host.name), Some(self.host.name.clone()), Some(self.replica.place.library.clone()), opened);
        facts["copy"] = json!(self.replica.state().map(|s| s.current));
        facts
    }

    async fn call(self: &Arc<Away>, name: &str, req: Request) -> Response {
        let pack = takes_gzip(req.headers());
        let Ok(body) = axum::body::to_bytes(req.into_body(), 32 << 20).await else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
        let args: Value = if body.is_empty() { json!({}) } else { serde_json::from_slice(&body).unwrap_or_default() };
        let (me, name) = (self.clone(), name.to_string());
        let answer = tokio::task::spawn_blocking(move || me.run(&name, args).map(|a| a.map(|a| answered(a, pack, me.session()))));
        match answer.await {
            Ok(Some(Ok(res))) => res,
            Ok(Some(Err(e))) => (StatusCode::UNPROCESSABLE_ENTITY, Json(e)).into_response(),
            Ok(None) => read_only(&self.computer),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }

    /// None for what a copy can't do.
    fn run(&self, name: &str, mut args: Value) -> Option<Result<Answer, Value>> {
        let host = &*self.host;
        if READING.contains(&name) {
            if let Some(answer) = self.reading(name, &args) {
                return Some(answer.map(|v| Answer::Json(v.to_string())).map_err(Value::from));
            }
        }
        if EDITS.contains(&name) {
            return self.edit(name, &args).map(|r| r.map(|()| Answer::Json(json!({"success": true}).to_string())).map_err(Value::from));
        }
        if OPERATIONS.contains(&name) {
            return Some(api::handle(host, &Caller::device(), name, args).map(|v| Answer::Json(v.to_string())).map_err(|e| json!(e)));
        }
        if OWN.contains(&name) {
            return Some(Ok(Answer::Json(self.own(name, &args).to_string())));
        }
        let call = calls::find(name).filter(|_| READS.contains(&name))?;
        if name == "search" {
            // nothing here keeps what was searched for
            args["req"]["history"] = json!("");
        }
        Some(call.run(&Front { session: &host.session, host }, &args).map_err(Value::from))
    }

    /// See `EDITS`; none for what has to wait for the library.
    fn edit(&self, name: &str, args: &Value) -> Option<R<()>> {
        let given = args.as_object()?;
        let ids: Vec<i64> = given.get("ids").and_then(Value::as_array).into_iter().flatten().chain(given.get("id")).map(|id| self.row(id)).collect::<Option<_>>()?;
        let list = |key: &str| given.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        let tag = |t: &Value| t.as_str().map(String::from).or_else(|| self.session().read(|db| Ok(db.conn.query_row("SELECT name FROM tags WHERE id = ?", [t.as_i64()], |r| r.get(0)).ok())).ok()?);
        let wanted: Vec<Wanted> = match name {
            "item.update" => Wanted::of_update(given)?,
            "item.addTags" => list("tags").iter().map(|t| Some(Wanted::Tag(t.as_str()?.into(), true))).collect::<Option<_>>()?,
            "item.removeTags" if given.get("all") == Some(&json!(true)) => self.session().read(|db| tags_of(db, &ids)).ok()?.into_iter().map(|t| Wanted::Tag(t, false)).collect(),
            "item.removeTags" => list("tags").iter().map(|t| Some(Wanted::Tag(tag(t)?, false))).collect::<Option<_>>()?,
            _ => list("folders").iter().map(|f| Some(Wanted::Folder(f.as_i64()?, name == "item.addToFolders"))).collect::<Option<_>>()?,
        };
        let mut overlay = self.overlay.lock();
        let current = self.replica.state().map_or(0, |s| s.current);
        let made = match overlay.as_mut() {
            Some(o) => Ok(o),
            None => self.begin(&mut overlay),
        };
        let changed = made.and_then(|o| o.edit(&self.replica.place, current, &ids, &wanted));
        Some(changed.map(|c| self.feed.tell(&json!({"kind": "changed", "ids": c.all_ids(), "structure": c.sidebar(), "requery": c.requery, "reshaped": c.reshaped}))))
    }

    /// See `READING`; none for what isn't about that.
    fn reading(&self, name: &str, args: &Value) -> Option<R<Value>> {
        let (place, session) = (&self.replica.place, &self.host.session);
        let current = self.replica.state().map_or(0, |s| s.current);
        if name == "item.update" {
            // a rating or a name has to wait for the library, and so do they together
            let about = args.as_object()?.iter().all(|(k, _)| matches!(k.as_str(), "id" | "ids" | "fields"));
            let fields = args["fields"].as_object().filter(|f| about && outbox::of_reading(f))?;
            let ids: Vec<i64> = args["ids"].as_array().into_iter().flatten().chain(args.get("id")).map(|id| self.row(id)).collect::<Option<_>>()?;
            return Some(session.read(|db| ids.iter().try_for_each(|id| outbox::note(place, db, *id, current, outbox::Change::Fields(fields)))).map(|()| Value::Null));
        }
        let id = self.row(&args["id"])?;
        if name == "reader_state_set" {
            return Some(session.read(|db| outbox::note(place, db, id, current, outbox::Change::Record(&args["value"]))).map(|()| Value::Null));
        }
        let read = match session.read(|db| outbox::read(place, db, id, current)) {
            Ok(read) => read,
            Err(e) => return Some(Err(e)),
        };
        if name == "reader_state_get" {
            return Some(Ok(read.record));
        }
        if !read.changed {
            return None;
        }
        // the item as it is in the copy, with what was read since
        let front = Front { session, host: &*self.host };
        let answer = if name == "item.get" { api::handle(&*self.host, &Caller::device(), name, args.clone()).ok()? } else { json_of(calls::find(name)?.run(&front, args).ok()?)? };
        Some(session.read(|db| Ok(with_reading(answer, name, &read, db))))
    }

    /// An item as a window names it, by its row, or as the API does, by its UUID.
    fn row(&self, id: &Value) -> Option<i64> {
        id.as_i64().or_else(|| self.host.session.read(|db| Ok(db.asset_by_uid(id.as_str().unwrap_or_default()))).ok()?)
    }

    /// See `OWN`.
    fn own(&self, name: &str, args: &Value) -> Value {
        match name {
            "contributions" | "library_json" => {
                let kept = self.extra(if name == "contributions" { name } else { args["name"].as_str().unwrap_or_default() });
                match (name, kept) {
                    ("contributions", Some(mut kept)) => {
                        // their pages come from the other computer
                        kept["elsewhere"] = json!([]);
                        kept
                    }
                    (_, Some(kept)) => kept,
                    ("contributions", None) => no_contributions(),
                    _ => json!([]),
                }
            }
            "downloads_list" => json!({"items": [], "active": 0, "waiting": 0, "failed": 0, "progress": null}),
            "downloader_options" => json!({}),
            _ => Value::Null,
        }
    }

    /// Something the other computer answered as the copy was made, which isn't in the database (`replica::EXTRAS`).
    fn extra(&self, name: &str) -> Option<Value> {
        self.replica.extra(name)
    }

    async fn media(self: &Arc<Away>, path: &str, req: Request) -> Response {
        let (me, path, query) = (self.clone(), path.to_string(), req.uri().query().unwrap_or("").to_string());
        let headers = req.headers().clone();
        let ranged = headers.contains_key(header::RANGE);
        let keep = path.starts_with("o/");
        let got = tokio::task::spawn_blocking(move || {
            if let Some(f) = me.instead(&path, &query) {
                return (Err(f), None);
            }
            let got = routes::find(me.session(), &path, &query, ranged);
            let name = keep.then(|| me.session().read(|db| Ok(db.asset(path[2..].parse().unwrap_or(0))?.map(|a| file_name(&a.rel_path)))).ok().flatten()).flatten();
            (Ok(got), name)
        });
        let (got, name) = match got.await {
            Ok((Ok(got), name)) => (got, name),
            Ok((Err(f), _)) => return opened::send(&f, &headers).await,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
        let mut res = found(got, &headers, ()).await;
        if let Some(v) = name.and_then(|n| HeaderValue::from_str(&crate::core::remote::service::saved_as(&n)).ok()) {
            res.headers_mut().insert(header::CONTENT_DISPOSITION, v);
        }
        if matches!(res.status(), StatusCode::NOT_FOUND | StatusCode::UNSUPPORTED_MEDIA_TYPE) {
            return self.missing();
        }
        res
    }

    /// What was opened before at this address, or a kept preview, where the item's own file isn't here.
    fn instead(&self, path: &str, query: &str) -> Option<File> {
        let mut parts = path.split('/');
        let (family, id) = (parts.next()?, parts.next()?.parse::<i64>().ok()?);
        let src = source(self.session(), id)?;
        if family == "o" || src.abs.is_file() {
            return None;
        }
        let library = self.replica.place.name();
        let opened = kept::find(&library, Form::Answer, &opened::key(path, Some(query))?);
        // a preview shows a picture, it is never the file
        let preview = || kept::find(&library, Form::Preview, &src.uid).filter(|_| matches!(family, "p" | "f") && src.kind == AssetKind::Image);
        let f = opened.or_else(preview).filter(|f| kept::folder().join(&f.path).is_file())?;
        kept::used(&library, f.form, &f.key);
        Some(f)
    }

    /// A file that isn't kept here.
    fn missing(&self) -> Response {
        let said = Said::new("errors.copy.notKept", json!({"computer": self.computer}), format!("This file isn't available offline, and {} can't be reached.", self.computer));
        let mut res = (StatusCode::NOT_FOUND, Json(ApiError::said("not_kept", said))).into_response();
        res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        res
    }
}

/// The names of the tags any of these items has.
fn tags_of(db: &Db, ids: &[i64]) -> R<Vec<String>> {
    let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let mut st = db.conn.prepare(&format!("SELECT DISTINCT t.name FROM asset_tags a JOIN tags t ON t.id = a.tag_id WHERE a.asset_id IN ({list})")).map_err(|e| e.to_string())?;
    let names = st.query_map([], |r| r.get(0)).and_then(Iterator::collect).map_err(|e| e.to_string());
    names
}

fn json_of(answer: Answer) -> Option<Value> {
    match answer {
        Answer::Json(v) => serde_json::from_str(&v).ok(),
        Answer::Bytes(_) => None,
    }
}

/// An item's details with the fields about reading as `read` has them: `item.get` names them, `asset_detail` lists the values of all fields.
fn with_reading(mut item: Value, name: &str, read: &Read, db: &Db) -> Value {
    let status = if read.status.is_empty() { Value::Null } else { json!(read.status) };
    let now = [(reading::STATUS, status), (reading::PROGRESS, read.progress.clone()), (reading::DATES, reading::days_value(read.days.clone()))];
    if name == "item.get" {
        for (key, value) in now {
            item["fields"][key] = value;
        }
        return item;
    }
    let catalog = db.field_catalog();
    let Some(values) = item["values"].as_array_mut() else { return item };
    for (key, value) in now {
        let Some(id) = catalog.custom(key).map(|f| f.id) else { continue };
        values.retain(|v| v["field_id"] != id);
        let several = if let Value::Array(list) = value { list } else { vec![value] };
        values.extend(several.iter().filter(|v| !v.is_null()).enumerate().map(|(i, v)| json!({"field_id": id, "idx": i, "text": v.as_str(), "num": v.as_f64()})));
    }
    item
}

fn file_name(rel: &str) -> String {
    rel.rsplit('/').next().unwrap_or(rel).to_string()
}

/// What plugins and Curio's own formats add to a window where that isn't known.
fn no_contributions() -> Value {
    let mut none = serde_json::Map::new();
    for list in ["widgets", "views", "windows", "viewers", "opensAsFilter", "pageThumbExts", "viewerTools", "viewerKeys", "actions", "filters", "sorts", "panels", "columns", "formatTypes", "downloaders", "elsewhere", "writers"] {
        none.insert(list.into(), json!([]));
    }
    for map in ["names", "icons", "themeVariables"] {
        none.insert(map.into(), json!({}));
    }
    Value::Object(none)
}

/// The connection says that this is a copy, tells of what is edited here, and ends once the computer is back, so that the window connects to that.
async fn tell(mut socket: WebSocket, ready: Value, mut news: Receiver<Arc<str>>, back: CancellationToken) {
    if socket.send(Message::Text(ready.to_string().into())).await.is_err() {
        return;
    }
    let mut ping = tokio::time::interval(PING);
    loop {
        tokio::select! {
            _ = back.cancelled() => break,
            event = news.recv() => match event {
                Ok(e) => if socket.send(Message::Text(e.to_string().into())).await.is_err() { break },
                // it reads everything again as it comes back
                Err(_) => break,
            },
            got = socket.recv() => if !matches!(got, Some(Ok(m)) if !matches!(m, Message::Close(_))) { break },
            _ = ping.tick() => if socket.send(Message::Text(HERE.into())).await.is_err() { break },
        }
    }
}
