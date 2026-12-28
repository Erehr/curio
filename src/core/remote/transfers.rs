//! What a library does as items go from it to another, or come to it, with all they have (`carrier` does the going). An item is packed here (`parcels`) and comes to the other library as an upload; its original goes once that one said it has it.

use std::convert::Infallible;
use std::future::Future;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::prelude::{Engine, BASE64_STANDARD};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::api::ApiError;
use crate::core::db::{Db, DbResult};
use crate::core::import::parcels::{self, Content};
use crate::core::import::transfer::{has_folder, receive_folder, Sent, TransferFolder};
use crate::core::library::changes::{Changed, Parts};
use crate::core::library::edits;
use crate::core::library::paths::LibraryPaths;
use crate::core::library::writer::reply_within;
use crate::core::model::{now_ms, AssetId, Scope};
use crate::core::remote::auto_transfer::Kind;
use crate::core::remote::carrier::{self, Errand};
use crate::core::remote::pushing::Stop;
use crate::core::remote::client::Link;
use crate::core::remote::router::own_library;
use crate::core::remote::service::{self, Service, Shares, Using, DEVICE};
use crate::core::said::Said;
use crate::core::system::filesystem::free_space;

/// How often an answer that takes long says that it is coming.
const SAYS: Duration = Duration::from_secs(5);
/// How long files that aren't where they are to be are waited for (`parcels::soon_has`).
const SETTLES: Duration = Duration::from_secs(10);
/// How long an edit waits for its turn.
const EDIT: Duration = Duration::from_secs(120);

/// `what` of the open library, read where a thread may stand still.
fn reading<T>(host: &dyn Shares, what: impl FnOnce(&Db, &LibraryPaths) -> Result<T, Said>) -> Result<T, ApiError> {
    let paths = host.session().with_lib(|l| Ok(l.paths().clone()))?;
    host.session().read(|db| Ok(what(db, &paths)))?.map_err(|said| ApiError::said("failed", said))
}

fn answer(got: Option<Result<Value, ApiError>>) -> Response {
    match got {
        Some(Ok(v)) => Json(v).into_response(),
        Some(Err(e)) => (StatusCode::UNPROCESSABLE_ENTITY, Json(e)).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// An answer that may take long to make. Spaces, which JSON may begin with, say meanwhile that it is coming; why it failed is in it as `error` (`carrier::Library::ask`).
fn patient(work: impl Future<Output = Result<Value, ApiError>> + Send + 'static) -> Response {
    let parts = futures_util::stream::unfold(Some((Box::pin(work), tokio::time::interval(SAYS))), |going| async move {
        let (mut work, mut says) = going?;
        tokio::select! {
            done = &mut work => Some((done.unwrap_or_else(|e| json!({"error": e})).to_string().into(), None)),
            _ = says.tick() => Some((Bytes::from_static(b" "), Some((work, says)))),
        }
    });
    ([(header::CONTENT_TYPE, "application/json")], Body::from_stream(futures_util::StreamExt::map(parts, Ok::<Bytes, Infallible>))).into_response()
}

fn folder_ids(db: &Db, uids: &[String]) -> DbResult<Vec<i64>> {
    let mut st = db.conn.prepare_cached("SELECT id FROM folders WHERE uid = uid_bytes(?)").map_err(|e| e.to_string())?;
    let found = uids.iter().map(|u| st.query_row([u], |r| r.get(0)).optional()).collect::<Result<Vec<Option<i64>>, _>>().map_err(|e| e.to_string())?;
    Ok(found.into_iter().flatten().collect())
}

fn gone() -> Said {
    Said::new("errors.transfer.gone", Value::Null, "The asset no longer exists")
}

/// Whether an asset didn't go as it isn't there any more.
pub(super) fn is_gone(e: &ApiError) -> bool {
    e.said.first().map(|s| &s.id) == gone().0.first().map(|s| &s.id)
}

/// What is to go: the items, or all in the folders, or of those only the items.
#[derive(Deserialize)]
pub(super) struct Chosen {
    items: Option<Vec<String>>,
    #[serde(default)]
    folders: Vec<String>,
}

/// What goes, by name, before anything does.
pub(super) async fn list(State(s): State<Service>, Json(chosen): Json<Chosen>) -> Response {
    let got = s.work(&s.calls, move |host| {
        reading(host, |db, paths| {
            let roots = folder_ids(db, &chosen.folders)?;
            // some may have gone with an earlier transfer
            if roots.is_empty() && !chosen.folders.is_empty() {
                return Err(Said::new("errors.transfer.folderGone", Value::Null, "The folder no longer exists"));
            }
            let ids = chosen.items.map(|uids| uids.iter().filter_map(|u| db.asset_by_uid(u)).collect::<Vec<_>>());
            // a file grouped into an item stands for its item
            let ids = ids.map(|ids| db.items_of(&ids)).transpose()?;
            let (items, folders) = parcels::list(db, paths, ids, &roots)?;
            Ok(json!({"items": items, "folders": folders}))
        })
    });
    answer(got.await)
}

/// The folders an item goes with: those in these, or `all` it is in.
#[derive(Deserialize)]
pub(super) struct Below {
    #[serde(default)]
    folders: Vec<String>,
    #[serde(default)]
    all: bool,
    /// It goes only while an Auto-Transfer would find it.
    #[serde(default)]
    rule: Option<Rule>,
}

/// What an Auto-Transfer from this library takes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Rule {
    pub(super) kind: Kind,
    pub(super) uid: Option<String>,
    /// The library they go to, from which none may have come.
    pub(super) to: String,
}

impl Rule {
    /// Where its assets are and what that is called now, None when it is no longer there.
    fn place(&self, db: &Db) -> DbResult<Option<(Scope, String)>> {
        let uid = self.uid.as_deref().unwrap_or_default();
        Ok(match self.kind {
            Kind::All => Some((Scope::All, String::new())),
            Kind::Folder => db.folder_by_uid(uid)?.map(|id| Ok::<_, String>((Scope::Folder(id), db.folder_path(id)?.pop().unwrap_or_default()))).transpose()?,
            Kind::Location => db.roots()?.into_iter().find(|r| r.uid == uid && r.listed).map(|r| (Scope::Root(r.id), r.label)),
            Kind::Smart => db.smart_folders()?.into_iter().find(|f| f.uid == uid).map(|f| (Scope::SmartFolder(f.id), f.name)),
        })
    }
}

fn unmatched() -> Said {
    Said::new("errors.autoTransfer.unmatched", Value::Null, "The asset no longer matches this Auto-Transfer")
}

/// Whether an asset didn't go as its Auto-Transfer wouldn't find it any more.
pub(super) fn is_unmatched(e: &ApiError) -> bool {
    e.said.first().map(|s| &s.id) == unmatched().0.first().map(|s| &s.id)
}

/// An item packed, with what its files are, for which each is read.
pub(super) async fn item(State(s): State<Service>, Path((_, uid)): Path<(String, String)>, Json(below): Json<Below>) -> Response {
    patient(async move {
        let packed = s.work(&s.calls, move |host| {
            reading(host, |db, paths| {
                let id = db.asset_by_uid(&uid).filter(|id| db.asset(*id).ok().flatten().is_some_and(|a| !a.deleted)).ok_or_else(gone)?;
                let roots = if below.all { db.folders()?.iter().filter(|f| f.parent_id.is_none()).map(|f| f.id).collect() } else { folder_ids(db, &below.folders)? };
                let packed = parcels::pack(db, paths, id, &roots)?;
                // asked of the item as it was packed or later: what changes after that shows as its original is to go
                if let Some(rule) = &below.rule {
                    let scope = rule.place(db)?.ok_or_else(unmatched)?.0;
                    if !db.goes_to(&scope, &rule.to, id)? {
                        return Err(unmatched());
                    }
                }
                Ok(packed)
            })
        });
        let (stamp, item) = packed.await.unwrap_or_else(|| Err("The library closed".into()))?;
        let name = item.name.clone();
        let sealed = s.work(&s.slow, move |_| parcels::seal(stamp, item)).await.ok_or("The library closed")?;
        let parcel = sealed.map_err(|e| ApiError::said("failed", Said::new("errors.transfer.unreadable", json!({"name": name, "error": e.to_string()}), format!("{name} can't be read: {e}"))))?;
        Ok(json!(parcel))
    })
}

/// A file of an item, by its number in the parcel.
pub(super) async fn file(State(s): State<Service>, Path((_, uid, n)): Path<(String, String, usize)>, headers: HeaderMap) -> Response {
    let using = Using::new(&s.host);
    let found = s.work(&s.calls, move |host| {
        reading(host, |db, paths| {
            let id = db.asset_by_uid(&uid).ok_or_else(gone)?;
            Ok(parcels::file_at(db, paths, id, n)?)
        })
    });
    match found.await {
        Some(Ok(Some(path))) => service::file(&path, "application/octet-stream", false, &headers, using).await,
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The picture chosen for a folder.
pub(super) async fn cover(State(s): State<Service>, Path((_, uid)): Path<(String, String)>, headers: HeaderMap) -> Response {
    let using = Using::new(&s.host);
    let found = s.work(&s.calls, move |host| reading(host, |db, paths| Ok(folder_ids(db, &[uid])?.first().and_then(|id| parcels::cover_at(db, paths, *id)))));
    match found.await {
        Some(Ok(Some(path))) => service::file(&path, "application/octet-stream", false, &headers, using).await,
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The assets an Auto-Transfer from this library asks for.
#[derive(Serialize, Deserialize)]
pub(super) struct Wanted {
    #[serde(flatten)]
    pub(super) rule: Rule,
    /// Only those that were there before then, also when nothing of them is to be seen now.
    pub(super) before: Option<i64>,
    /// What the clock said there that `before` is of.
    #[serde(default)]
    pub(super) clock: i64,
    /// The `Found::stamp` of an earlier answer.
    pub(super) known: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Found {
    /// The folder, location or smart folder, as it is called now; None when it is no longer there.
    pub(super) name: Option<String>,
    /// Whether more may follow at once: an import or a scan is under way.
    pub(super) busy: bool,
    /// Whether every location was looked through once. Until then what is new in it isn't told from what was there.
    pub(super) looked: bool,
    pub(super) stamp: String,
    /// None when they are the ones already known.
    pub(super) uids: Option<Vec<String>>,
}

/// What an Auto-Transfer finds now.
pub(super) async fn found(State(s): State<Service>, Json(w): Json<Wanted>) -> Response {
    let got = s.work(&s.calls, move |host| {
        let busy = host.session().with_lib(|l| Ok(l.at_work() || l.scans()))?;
        reading(host, |db, _| {
            let roots = db.roots()?;
            let rule = &w.rule;
            let Some((scope, name)) = rule.place(db)? else { return Ok(json!(Found { name: None, busy, looked: true, stamp: String::new(), uids: None })) };
            let looked = roots.iter().filter(|r| r.listed && r.enabled && r.online && (rule.kind != Kind::Location || Some(&r.uid) == rule.uid.as_ref())).all(|r| r.last_scan.is_some());
            // by the clock here
            let before = w.before.map(|t| if w.clock == 0 { t } else { t.saturating_add(now_ms() - w.clock) });
            let mut uids = db.uids_for(&scope, &rule.to, before)?;
            // one put back from the Trash isn't new
            if before.is_some() && matches!(rule.kind, Kind::All | Kind::Location) {
                uids.extend(db.uids_for(&Scope::Trash, &rule.to, before)?);
            }
            let stamp = blake3::hash(uids.concat().as_bytes()).to_hex().to_string();
            let known = w.known.is_some_and(|k| k == stamp);
            Ok(json!(Found { name: Some(name), busy, looked, stamp, uids: (!known).then_some(uids) }))
        })
    });
    answer(got.await)
}

#[derive(Serialize, Deserialize)]
pub(super) struct Folder {
    #[serde(flatten)]
    pub(super) folder: TransferFolder,
    /// Its picture in Base64.
    pub(super) picture: Option<String>,
}

/// Makes the folders that aren't there, each after its parent. Answers how many that were, the newest row the library has, which tells what it had before anything came (`Handed::known`), those of the list that don't have here all that came with them (`FolderCame::whole`), the room left on its drive and, with `?into=<uid>`, the name of that folder if there is one.
/// With `?there` none is made, and only those that lack something, or aren't there, are answered.
pub(super) async fn folders(State(s): State<Service>, uri: Uri, Json(list): Json<Vec<Folder>>) -> Response {
    if uri.query() == Some("there") {
        let got = s.work(&s.calls, move |host| {
            reading(host, |db, paths| {
                let mut lacking = vec![];
                for (n, f) in list.iter().enumerate() {
                    let picture = f.picture.as_ref().map(|p| BASE64_STANDARD.decode(p).unwrap_or_default());
                    if !has_folder(db, paths, &f.folder, picture.as_deref())? {
                        lacking.push(n);
                    }
                }
                Ok(json!({"lacking": lacking}))
            })
        });
        return answer(got.await);
    }
    let into = uri.query().and_then(|q| q.strip_prefix("into=")).map(String::from);
    let got = s.work(&s.edits, move |host| {
        let paths = host.session().with_lib(|l| Ok(l.paths().clone()))?;
        let rx = host.session().with_lib(|l| {
            Ok(l.write_reply(move |db, _| {
                let known: AssetId = db.conn.query_row("SELECT COALESCE(max(id), 0) FROM assets", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                let (mut made, mut lacking, mut map) = (0, vec![], Default::default());
                for (n, f) in list.into_iter().enumerate() {
                    // it came from another computer
                    let folder = TransferFolder { cover_path: None, path: f.folder.path.into_iter().filter(|n| n != "." && n != "..").collect(), ..f.folder };
                    let came_with = f.picture.is_some();
                    let picture = f.picture.and_then(|p| BASE64_STANDARD.decode(p).ok());
                    let got = receive_folder(db, &paths, &mut map, &folder, picture.as_deref())?;
                    made += got.made as usize;
                    if !got.whole || (came_with && picture.is_none()) {
                        lacking.push(n);
                    }
                }
                let into = into.and_then(|uid| db.folder_by_uid(&uid).transpose()).transpose()?.map(|id| db.folder_path(id)).transpose()?.and_then(|mut path| path.pop());
                Ok((json!({"made": made, "known": known, "lacking": lacking, "free": free_space(&paths.root), "into": into}), if map.is_empty() { Changed::default() } else { Changed::parts(Parts::FOLDERS | Parts::TAGS) }))
            }))
        })?;
        Ok(reply_within(&rx, EDIT)?)
    });
    answer(got.await)
}

/// An item or folder as it was packed, a folder by its stamp alone; one without a stamp stays.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Packed {
    pub(super) stamp: String,
    /// The item's file and those grouped into it, and `Parcel::changed`.
    pub(super) files: Vec<Content>,
    pub(super) changed: Vec<i64>,
    /// `Parcel::pictures`
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) pictures: Vec<(usize, Content)>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Was {
    pub(super) uid: String,
    #[serde(flatten)]
    pub(super) was: Packed,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Moved {
    pub(super) items: Vec<Was>,
    pub(super) folders: Vec<Was>,
}

/// An item that came here, and what its files were.
#[derive(Deserialize)]
pub(super) struct Came {
    uid: String,
    files: Vec<Content>,
    /// `Parcel::pictures`
    #[serde(default)]
    pictures: Vec<(usize, Content)>,
    /// `Receipt::there`
    #[serde(default)]
    there: Vec<i64>,
}

/// Whether the library still has each of these items with its files and the pictures chosen for them. One that changed since they came is read.
pub(super) async fn has(State(s): State<Service>, Json(items): Json<Vec<Came>>) -> Response {
    patient(async move {
        let until = Instant::now() + SETTLES;
        let got = s.work(&s.slow, move |host| reading(host, |db, paths| Ok(json!(items.iter().map(|i| parcels::soon_has(db, paths, &i.uid, &i.files, &i.pictures, &i.there, until)).collect::<DbResult<Vec<_>>>()?))));
        got.await.unwrap_or_else(|| Err("The library closed".into()))
    })
}

/// Takes the originals away of items another library said it has, and the folders left with nothing in them. What changed since it was packed stays.
/// What another device moves away is in the trash here, so a move that went wrong can be undone on this computer.
pub(super) async fn sent(State(s): State<Service>, headers: HeaderMap, Json(moved): Json<Moved>) -> Response {
    patient(take_away(s, headers.contains_key(DEVICE), moved))
}

async fn take_away(s: Service, to_trash: bool, mut moved: Moved) -> Result<Value, ApiError> {
    // read where nothing waits for it, and none is taken for what it was that isn't
    let looked = s.work(&s.slow, move |host| {
        let places = reading(host, |db, _| Ok(moved.items.iter().map(|w| db.asset_by_uid(&w.uid).map(|id| Ok(db.with_members(&[id])?.into_iter().filter_map(|id| db.abs_path(id)).collect())).transpose()).collect::<DbResult<Vec<Option<Vec<PathBuf>>>>>()?))?;
        for (w, files) in moved.items.iter_mut().zip(places) {
            w.was.changed = files.filter(|f| f.len() == w.was.files.len()).and_then(|f| parcels::unchanged(&f, &w.was.files, &w.was.changed)).unwrap_or_default();
        }
        Ok::<_, ApiError>(moved)
    });
    let moved = looked.await.ok_or("The library closed")??;
    let got = s.work(&s.edits, move |host| {
        let paths = host.session().with_lib(|l| Ok(l.paths().clone()))?;
        let rx = host.session().with_lib(|l| {
            Ok(l.write_reply(move |db, _| {
                let (mut gone, mut still, mut uids) = (vec![], vec![], std::collections::HashMap::new());
                let (mut folders, with_folders) = (vec![], !moved.folders.is_empty());
                for w in moved.folders {
                    folders.extend(folder_ids(db, &[w.uid])?.into_iter().map(|id| (id, w.was.stamp.clone())));
                }
                for w in moved.items {
                    let id = db.asset_by_uid(&w.uid).filter(|id| db.asset(*id).ok().flatten().is_some_and(|a| !a.deleted));
                    // it left with an answer that got lost, for good or only these folders
                    let there = |id: AssetId| -> DbResult<bool> { Ok(!with_folders || db.asset_folders(id)?.iter().any(|f| folders.iter().any(|p| p.0 == f.id))) };
                    match id {
                        Some(id) if there(id)? => {
                            uids.insert(id, w.uid);
                            still.push(Sent { id, stamp: w.was.stamp, changed: w.was.changed });
                        }
                        _ => gone.push(w.uid),
                    }
                }
                let (removed, changed) = edits::remove_transferred(db, &paths, &still, &folders, to_trash)?;
                let named = |ids: &[AssetId]| ids.iter().filter_map(|id| uids.get(id).cloned()).collect::<Vec<_>>();
                gone.extend(named(&removed.gone));
                Ok((json!({"gone": gone, "changed": named(&removed.changed)}), changed))
            }))
        })?;
        Ok(reply_within(&rx, EDIT)?)
    });
    got.await.unwrap_or_else(|| Err("The library closed".into()))
}

/// Has this computer bring an item to another of its libraries by itself, for a device that may use both; the router saw to that.
pub(super) async fn over(State(s): State<Service>, Path((library, to)): Path<(String, String)>, Json(errand): Json<Errand>) -> Response {
    patient(async move {
        let using = Using::new(&s.host);
        let (host, id) = (s.host.clone(), to.clone());
        let there = tokio::task::spawn_blocking(move || own_library(&*host, &id)).await.map_err(|e| ApiError::from(e.to_string()))??;
        let from = carrier::Library::new(Link::here(s.port, s.host.me().token), library);
        let came = carrier::bring(&from, &carrier::Library::new(there, to), &errand, &carrier::Unheard).await;
        drop(using);
        match came {
            Ok(came) => Ok(json!(came)),
            Err(Stop::Again(e) | Stop::Final(e)) => Err(e),
            Err(Stop::Dropped) => Err("The transfer was stopped".into()),
        }
    })
}
