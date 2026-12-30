//! What a person does with the copies of libraries on other computers: which are kept and how much of them (`Keep`), the items, folders and smart folders chosen with Keep offline, and the room for opened files. `keeper` does the rest.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::api::ApiError;
use crate::core::db::Db;
use crate::core::remote::{adopt, away};
use crate::core::remote::client::{self, Link};
use crate::core::remote::computers::ask;
use crate::core::remote::keeper::{self, Keeper};
use crate::core::remote::kept::{self, Chosen, Form};
use crate::core::remote::network::{self, Computer, Keep, Place};
use crate::core::remote::outbox::{self, Apart};
use crate::core::remote::replica::{Replica, SPARE_SPACE};
use crate::core::remote::service::Service;
use crate::core::said::Said;
use crate::core::system::{app_dirs, filesystem};

/// The most that can be chosen at once.
const CHOSEN_AT_ONCE: usize = 100_000;

/// What a window asks about copies (`network_copy` of the shells). `list` says what is kept and how far it is, `set` picks a library's mode and `update` brings its copy up to date now.
/// `size`, `keep`, `release`, `chosen` and `marks` are about what is chosen with Keep offline, `cache` sets the room for opened files, and `mobile` whether copies are kept up to date over mobile data (`on`).
/// `refused` lists the changes made offline that the library didn't take, `settle` decides about some of them (`ids`) and `held` about all that wait, to be made (`mine`) or not.
/// `read` notes what was read (`reading`) while a library without a copy couldn't be reached, and `send` gives the library all that waits, now rather than in its turn.
#[derive(Default)]
pub(crate) struct Asked {
    pub(crate) op: String,
    /// The library by its folder in the list; None for the one that is open.
    pub(crate) path: Option<PathBuf>,
    pub(crate) mode: Option<String>,
    pub(crate) locations: Option<bool>,
    pub(crate) chosen: Option<Vec<Chosen>>,
    pub(crate) limit: Option<u64>,
    pub(crate) ids: Option<Vec<String>>,
    pub(crate) mine: Option<bool>,
    pub(crate) on: Option<bool>,
    pub(crate) reading: Option<Apart>,
}

impl Asked {
    /// The library asked about, `open` where none is named.
    pub(crate) fn place(&self, open: Option<Place>) -> Result<Place, String> {
        self.path.as_deref().map_or(open, Place::of).filter(|p| network::load().library(p).is_some()).ok_or(network::GONE.into())
    }

    /// Makes the copy a library of this device, in a new folder of `base`.
    pub(crate) async fn make(self, open: Option<Place>, base: PathBuf) -> Result<Value, ApiError> {
        let place = self.place(open)?;
        let made = aside(move || adopt::make_library(&place, &base)).await?;
        Ok(json!({"path": made}))
    }

    /// Does it, with the shell's connection to a computer and the keeper of this process.
    pub(crate) async fn done(self, open: Option<Place>, link: impl Fn(&Computer) -> Arc<Link>, keeper: &Keeper) -> Result<Value, ApiError> {
        let place = self.place(open);
        let locations = self.locations == Some(true);
        let mine = self.mine == Some(true);
        let chosen = self.chosen.unwrap_or_default();
        match self.op.as_str() {
            "list" => return Ok(list()),
            "cache" => set_cache(self.limit.unwrap_or(0))?,
            "mobile" => network::change(|n| {
                n.mobile = self.on == Some(true);
                Ok(())
            })?,
            "size" => {
                let place = place?;
                let link = link(network::load().there(&place)?);
                let everything = self.mode.as_deref() == Some(Keep::Everything.name());
                return ask(async move { size_of(&link, place, chosen, everything, locations).await }).await;
            }
            "set" => {
                let (place, keep) = (place?, Keep::named(&self.mode.unwrap_or_default()).ok_or("There is no such mode")?);
                aside(move || keeper::set(&place, keep, locations)).await?;
            }
            "update" => keeper::poke(&place?),
            "keep" => {
                let place = place?;
                let on = aside(move || keep(&place, &chosen)).await?;
                keeper.keep();
                let mut now = list();
                now["turnedOn"] = json!(on);
                return Ok(now);
            }
            "release" => release(&place?, &chosen)?,
            "chosen" => {
                let place = place?;
                return Ok(json!(aside(move || self::chosen(&place)).await?));
            }
            "marks" => {
                let place = place?;
                return aside(move || marks(&place)).await;
            }
            "refused" => return Ok(json!(outbox::refused(&place?)?)),
            "read" => {
                let (place, reading) = (place?, self.reading.ok_or("Nothing was read")?);
                aside(move || outbox::note_apart(&place, reading).map(|()| keeper::poke(&place))).await?;
            }
            "send" => {
                let place = place?;
                if outbox::waiting(&place) > 0 {
                    let link = link(network::load().there(&place)?);
                    aside(move || outbox::send(&place, &link)).await?;
                }
                return Ok(Value::Null);
            }
            "settle" | "held" => {
                let (place, ids, held) = (place?, self.ids.unwrap_or_default(), self.op == "held");
                let of = place.clone();
                aside(move || if held { outbox::settle_held(&of, mine) } else { outbox::settle_refused(&of, &ids, mine) }).await?;
                away::decided(&place);
                keeper::poke(&place);
            }
            other => return Err(format!("unknown copy op {other}").into()),
        }
        keeper.keep();
        Ok(list())
    }
}

/// Runs what reads or moves files where a thread may stand still.
pub(crate) async fn aside<T: Send + 'static, E: Into<ApiError> + Send + 'static>(work: impl FnOnce() -> Result<T, E> + Send + 'static) -> Result<T, ApiError> {
    client::runtime().spawn_blocking(work).await.map_err(|e| ApiError::from(e.to_string()))?.map_err(Into::into)
}

/// What is kept of each library, how far it is, and the room for opened files.
fn list() -> Value {
    let n = network::load();
    let libraries: Vec<Value> = n
        .computers
        .iter()
        .flat_map(|c| c.libraries.iter().map(move |l| (Place::new(&c.id, &l.id), l)))
        .map(|(place, l)| {
            let current = Replica::of(&place).state().map(|s| s.current);
            let chosen = kept::chosen(&place.name()).unwrap_or_default().len();
            let (refused, held) = outbox::undecided(&place);
            let status = keeper::status(&place);
            // where nothing is kept, no round answers what was asked last
            let settled = l.keep() == Keep::Off || status.settled(&place);
            json!({"path": place.folder(), "mode": l.keep().name(), "locations": l.copy_locations, "current": current, "chosen": chosen, "unsent": outbox::waiting(&place), "refused": refused, "held": held, "settled": settled, "status": status})
        })
        .collect();
    let (used, files) = kept::opened();
    json!({"cache": {"limit": n.cache_limit(), "used": used, "files": files}, "mobile": n.mobile, "libraries": libraries})
}

/// Sets the room for opened files, in bytes; what is over goes at once.
fn set_cache(limit: u64) -> Result<(), String> {
    network::change(|n| {
        n.cache = Some(limit);
        Ok(())
    })?;
    kept::trim(limit)
}

/// How much something chosen comes to.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Size {
    /// Items, each once, and their files, among them those grouped into an item.
    pub(crate) items: u64,
    pub(crate) files: u64,
    pub(crate) bytes: u64,
    /// Files the computer with the library can't reach now.
    pub(crate) missing: u64,
}

/// What is asked of the computer with the library before there is a copy here.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Measured {
    chosen: Vec<Chosen>,
    everything: bool,
    locations: bool,
}

/// What a mode with these choices would keep, each item counted once.
pub(super) fn measure(db: &Db, m: &Measured) -> Result<Size, String> {
    let ids = keeper::ids_wanted(db, if m.everything { Keep::Everything } else { Keep::Catalog }, m.locations, &m.chosen)?;
    let mut size = Size { files: ids.len() as u64, ..Default::default() };
    for chunk in ids.chunks(500) {
        let list = chunk.iter().map(|(id, _)| id.to_string()).collect::<Vec<_>>().join(",");
        let sql = format!("SELECT count(*) FILTER (WHERE part_of IS NULL), COALESCE(sum(size), 0), count(*) FILTER (WHERE status <> 0) FROM assets WHERE id IN ({list})");
        let (items, bytes, missing) = db.conn.query_row(&sql, [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))).map_err(|e| e.to_string())?;
        size.items += items as u64;
        size.bytes += bytes as u64;
        size.missing += missing as u64;
    }
    Ok(size)
}

/// About how much the thumbnails take, by the average of some of them.
fn thumbs(db: &Db, dirs: &Option<(PathBuf, PathBuf)>) -> Result<u64, String> {
    let Some((thumbs, artwork)) = dirs else { return Ok(0) };
    let count: i64 = db.conn.query_row("SELECT count(*) FROM assets WHERE thumb_state = 1", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    let mut st = db.conn.prepare("SELECT uid_text(uid), thumb_ver FROM assets WHERE thumb_state = 1 ORDER BY id % 997, id LIMIT 200").map_err(|e| e.to_string())?;
    let some = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(|e| e.to_string())?;
    let sizes: Vec<u64> = some.flatten().filter_map(|(uid, ver)| std::fs::metadata(db.thumb_file(thumbs, artwork, &uid, ver)).ok()).map(|m| m.len()).collect();
    Ok(sizes.iter().sum::<u64>() * count as u64 / sizes.len().max(1) as u64)
}

/// What a library's catalog and its files come to, for a device without a copy yet: `{ database, thumbBytes, chosen: Size }`.
pub(super) async fn measured(State(s): State<Service>, Json(m): Json<Measured>) -> Response {
    if m.chosen.len() > CHOSEN_AT_ONCE {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let got = s.work(&s.copies, move |host| {
        let dirs = host.session().thumbs_dir.read().clone().zip(host.session().artwork_dir.read().clone());
        host.session().read(|db| {
            // the database before the one in use stays beside it
            Ok(json!({"database": db.page_bytes().0 * 2, "thumbBytes": thumbs(db, &dirs)?, "chosen": measure(db, &m)?}))
        })
    });
    match got.await {
        Some(Ok(v)) => Json(v).into_response(),
        Some(Err(e)) => (StatusCode::UNPROCESSABLE_ENTITY, Json(json!(e))).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// What keeping this would take, by the library itself, or by the copy here while that can't be reached.
async fn size_of(link: &Link, place: Place, chosen: Vec<Chosen>, everything: bool, locations: bool) -> Result<Value, ApiError> {
    let m = Measured { chosen, everything, locations };
    let copy = Replica::of(&place);
    let copied = copy.state().is_some();
    let near = if copied { link.reach_soon().await.map(|_| ()) } else { Ok(()) };
    let asked = match near {
        Ok(()) => link.answer(Method::POST, &format!("/l/{}/copy/size", place.library), Some(json!(m))).await,
        Err(e) => Err(e),
    };
    let mut size = match asked {
        // the database and the thumbnails are here already
        Ok(size) if copied => json!({"chosen": size["chosen"]}),
        Err(e) if copied => {
            let found = tokio::task::spawn_blocking(move || copy.open().and_then(|o| o.read().ok()).map(|db| measure(&db, &m)));
            json!({"chosen": found.await.map_err(|e| e.to_string())?.ok_or(e)??})
        }
        asked => asked?,
    };
    size["on"] = json!(network::load().library(&place).is_some_and(|l| l.keep() != Keep::Off));
    size["free"] = json!(filesystem::free_space(&app_dirs::data_dir()).map(|n| n.saturating_sub(SPARE_SPACE)));
    Ok(size)
}

/// Keeps this on the device from now on, and answers whether that turned the copy on.
fn keep(place: &Place, chosen: &[Chosen]) -> Result<bool, ApiError> {
    if chosen.iter().any(|c| !matches!(c.kind.as_str(), "item" | "folder" | "smart") || Form::named(&c.form).is_none_or(|f| !matches!(f, Form::Original | Form::Preview)) || !network::id_ok(&c.uid)) {
        return Err(ApiError::new("bad_request", "Items, folders and smart folders can be kept, as `original` or `preview`"));
    }
    let on = network::change(|n| {
        let l = n.library_mut(place).ok_or(network::GONE)?;
        let off = l.keep() == Keep::Off;
        if off {
            l.set_keep(Keep::Catalog, false);
        }
        Ok(off)
    })?;
    kept::choose(&place.name(), chosen)?;
    keeper::poke(place);
    Ok(on)
}

/// Lets go of what was chosen; its files go when room is needed.
fn release(place: &Place, chosen: &[Chosen]) -> Result<(), String> {
    let which: Vec<(String, String)> = chosen.iter().map(|c| (c.kind.clone(), c.uid.clone())).collect();
    kept::unchoose(&place.name(), &which)?;
    keeper::poke(place);
    Ok(())
}

/// What was chosen, with names, sizes and how much of it is here.
fn chosen(place: &Place) -> Result<Vec<Value>, String> {
    let all = kept::chosen(&place.name())?;
    let Some(db) = Replica::of(place).open().and_then(|o| o.read().ok()) else {
        return Ok(all.iter().map(|c| json!({"kind": c.kind, "uid": c.uid, "form": c.form})).collect());
    };
    let here = kept::files(&place.name())?;
    all.iter()
        .map(|c| {
            let ids: Vec<i64> = keeper::ids_wanted(&db, Keep::Catalog, false, std::slice::from_ref(c))?.into_iter().map(|(id, _)| id).collect();
            let form = Form::named(&c.form).unwrap_or(Form::Original);
            let files: Vec<u64> = db.uids(&ids)?.into_iter().filter_map(|(_, uid)| here.get(&(form, uid)).filter(|f| f.kept).map(|f| f.bytes)).collect();
            let named = |table: &str| db.conn.query_row(&format!("SELECT id, name FROM {table} WHERE uid = uid_bytes(?)"), [&c.uid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).ok();
            let row = named(match c.kind.as_str() {
                "folder" => "folders",
                "smart" => "smart_folders",
                _ => "assets",
            });
            Ok(json!({"kind": c.kind, "uid": c.uid, "form": c.form, "id": row.as_ref().map(|r| r.0), "name": row.map(|r| r.1), "files": ids.len(), "here": files.len(), "bytes": files.iter().sum::<u64>()}))
        })
        .collect()
}

/// What was chosen, and the items that come with it by whether all their files are here: `{ chosen, items: { <uid>: true | false } }`.
fn marks(place: &Place) -> Result<Value, String> {
    let all = kept::chosen(&place.name())?;
    let mut items: HashMap<String, bool> = all.iter().filter(|c| c.kind == "item").map(|c| (c.uid.clone(), false)).collect();
    if let Some(db) = Replica::of(place).open().and_then(|o| o.read().ok()).filter(|_| !all.is_empty()) {
        let here = kept::files(&place.name())?;
        let wanted: HashMap<i64, Form> = keeper::ids_wanted(&db, Keep::Catalog, false, &all)?.into_iter().collect();
        let ids: Vec<i64> = wanted.keys().copied().collect();
        items = db.uids(&ids)?.into_iter().map(|(id, uid)| (here.get(&(wanted[&id], uid.clone())).is_some_and(|f| f.kept), uid)).map(|(whole, uid)| (uid, whole)).collect();
    }
    Ok(json!({"chosen": all, "items": items}))
}

/// What a computer that has none of this says of itself.
pub(super) fn too_old(computer: &str) -> ApiError {
    ApiError::said("version", Said::new("errors.copy.updateThere", json!({"computer": computer}), format!("{computer} runs an older version of Curio. Update it to keep a copy of its library.")))
}
