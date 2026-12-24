//! Files another device adds to the library, in pieces (`core::import::uploads`): `POST uploads` begins one or finds the one begun before, `PATCH uploads/<id>` sends the piece at `Upload-Offset`, `GET` says how far it is and `DELETE` drops it. Every answer is where the upload stands.
//! An item of another library that is here already ends as it begins, without its bytes.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

use crate::core::import::uploads::{self, Asked, Refused, Upload, Uploads};
use crate::core::library::paths::LibraryPaths;
use crate::core::remote::service::{error, Service, Using};
use crate::core::session::Session;
use crate::core::system::logging;

/// How long an answer waits for the file to be added; after that the device asks again.
const ADDING: Duration = Duration::from_secs(20);

type Got = Result<Arc<Upload>, Refused>;

fn refused(why: Refused) -> Response {
    match why {
        Refused::Unknown => error(StatusCode::NOT_FOUND, "unknown_upload", "There is no such upload"),
        Refused::Offset(at) => (StatusCode::CONFLICT, Json(json!({"code": "offset", "message": format!("The next piece begins at {at}"), "offset": at}))).into_response(),
        Refused::NoSpace => error(StatusCode::INSUFFICIENT_STORAGE, "no_space", "The library's drive doesn't have enough free space"),
        Refused::Invalid(why) => error(StatusCode::BAD_REQUEST, "bad_request", why),
        Refused::Failed(e) => error(StatusCode::INTERNAL_SERVER_ERROR, "failed", &e),
    }
}

/// Runs `f` on the uploads of the open library. The library is free for others meanwhile: writing a piece may take a while.
async fn on(s: &Service, f: impl FnOnce(&Session, &Uploads, &LibraryPaths) -> Got + Send + 'static) -> Got {
    let done = s.work(&s.uploads, move |host| {
        let ctx = host.session().with_lib(|l| Ok(l.ctx.clone())).map_err(Refused::Failed)?;
        f(host.session(), &ctx.uploads, &ctx.paths)
    });
    done.await.unwrap_or_else(|| Err(Refused::Failed("The library closed".into())))
}

/// Where an upload stands, once a file that is whole was added.
async fn stands(s: &Service, got: Got) -> Response {
    let up = match got {
        Ok(up) => up,
        Err(e) => return refused(e),
    };
    if up.take_turn() {
        soon(add(s.clone(), up.clone())).await;
    }
    Json(up.state()).into_response()
}

/// Goes on with `work` however long it takes, and waits for it as long as an answer may.
async fn soon(work: impl std::future::Future<Output = ()> + Send + 'static) {
    let _ = tokio::time::timeout(ADDING, tokio::spawn(work)).await;
}

/// Has a whole upload added. An item handed over is checked before its turn comes, as nothing else is added meanwhile.
async fn add(s: Service, up: Arc<Upload>) {
    let checks = up.clone();
    s.work(&s.uploads, move |host| host.session().with_lib(|l| Ok(l.ctx.clone())).and_then(|ctx| checks.check(&ctx.paths))).await;
    let (told, added) = tokio::sync::oneshot::channel();
    let using = Using::new(&s.host);
    let queued = s.host.session().with_lib(|l| {
        l.job(move |db, ctx| {
            let _using = using;
            let changed = uploads::add(db, ctx, &up);
            let _ = told.send(());
            changed
        });
        l.kick_thumbs();
        Ok(())
    });
    if queued.is_ok() {
        let _ = added.await;
    }
}

/// Looks whether the library has the item handed over, which then only gets what it lacks.
async fn search(s: Service, up: Arc<Upload>) {
    let searches = up.clone();
    let found = s.work(&s.uploads, move |host| {
        let paths = host.session().with_lib(|l| Ok(l.paths().clone()))?;
        host.session().read(|db| searches.search(db, &paths))
    });
    let found = found.await;
    let twin = found.and_then(|f| f.inspect_err(|e| logging::warn(&format!("looking for an asset that is being sent: {e}"))).ok()).flatten();
    if up.found(twin) {
        add(s, up).await;
    }
}

pub(super) async fn begin(State(s): State<Service>, Json(asked): Json<Asked>) -> Response {
    match on(&s, move |session, all, paths| session.read(|db| Ok(all.begin(db, paths, asked))).unwrap_or_else(|e| Err(Refused::Failed(e)))).await {
        Ok(up) => {
            if up.begin_search() {
                soon(search(s.clone(), up.clone())).await;
            }
            Json(up.state()).into_response()
        }
        Err(e) => refused(e),
    }
}

pub(super) async fn piece(State(s): State<Service>, Path((_, id)): Path<(String, String)>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(at) = headers.get("upload-offset").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()) else {
        return refused(Refused::Invalid("Upload-Offset says where the piece begins"));
    };
    let got = on(&s, move |_, all, paths| all.append(paths, &id, at, &body)).await;
    stands(&s, got).await
}

pub(super) async fn state(State(s): State<Service>, Path((_, id)): Path<(String, String)>) -> Response {
    let asked = id.clone();
    let got = on(&s, move |_, all, paths| all.find(paths, &id)).await;
    // one that ended a while ago is known by its item
    if matches!(got, Err(Refused::Unknown)) {
        let known = s.work(&s.uploads, move |host| host.session().read(|db| Ok(db.asset_by_uid(&asked))).ok().flatten().map(|_| asked)).await;
        if let Some(Some(item)) = known {
            return Json(json!({"id": item, "state": "added", "item": item, "outcome": "new"})).into_response();
        }
    }
    stands(&s, got).await
}

pub(super) async fn cancel(State(s): State<Service>, Path((_, id)): Path<(String, String)>) -> Response {
    match on(&s, move |_, all, paths| all.cancel(paths, &id)).await {
        Ok(up) => Json(up.state()).into_response(),
        Err(e) => refused(e),
    }
}
