//! The libraries of the person's computers in the app, and those computers (`core::remote::computers` does the work).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{json, Value};
use tauri::{Emitter, Manager};

use crate::android::{phone, App};
use crate::core::api::ApiError;
use crate::core::remote::client::Link;
use crate::core::remote::computers::{self, ask, Change, Problems};
use crate::core::remote::network::{self, Computer, Place};
use crate::core::system::{app_dirs, logging};

/// How often reading the list has the computers asked for what changed there.
const ASK_AGAIN: Duration = Duration::from_secs(60);

fn announce_list(app: &tauri::AppHandle) {
    let _ = app.emit("event", json!({"name": "library.listChanged"}));
}

async fn refresh(app: &tauri::AppHandle) -> Result<Problems, ApiError> {
    // the open library's connection is of use for the others of that computer
    let (door, open) = {
        let state = app.state::<App>();
        let open = state.open.lock().as_ref().map(|p| p.computer.clone());
        (state.door.clone(), open)
    };
    let (problems, changed) = computers::refresh(move |c: &Computer| if open.as_ref() == Some(&c.id) { door.link(c) } else { Link::new(c) }).await?;
    if changed {
        announce_list(app);
    }
    Ok(problems)
}

#[tauri::command]
pub(super) async fn library_list(app: tauri::AppHandle) -> Vec<Value> {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let due = !LAST.lock().is_some_and(|t| t.elapsed() < ASK_AGAIN) && !network::load().computers.is_empty();
    if due {
        *LAST.lock() = Some(Instant::now());
        let app = app.clone();
        tauri::async_runtime::spawn(async move { refresh(&app).await });
    }
    computers::listed(app.state::<App>().at().as_deref())
}

/// Shows this library, once its computer answers; until then the window stays on what it has. Answers the page to go to.
#[tauri::command]
pub(super) async fn open_library(app: tauri::AppHandle, path: String) -> Result<String, ApiError> {
    let n = network::load();
    let place = Place::of(Path::new(&path)).filter(|p| n.library(p).is_some()).ok_or("This library is no longer in the list")?;
    let computer = n.computer(&place.computer).cloned().ok_or("This library is no longer in the list")?;
    let state = app.state::<App>();
    let link = if state.open.lock().as_ref().is_some_and(|p| p.computer == place.computer) { state.door.link(&computer) } else { Link::new(&computer) };
    if computers::still_shared(link, &computer, &place).await? {
        announce_list(&app);
    }
    if let Err(e) = network::change(|n| {
        n.current = Some(place.name());
        Ok(())
    }) {
        logging::warn(&e);
    }
    state.enter(Some(place));
    Ok(state.page())
}

/// The computers whose libraries are listed here; with `ask` each is asked anew what it shares.
#[tauri::command]
pub(super) async fn network_libraries(app: tauri::AppHandle, ask: bool) -> Result<Value, ApiError> {
    let problems = if ask && !network::load().computers.is_empty() { refresh(&app).await? } else { vec![] };
    Ok(computers::shown(&problems))
}

/// Changes which computers and libraries are listed (`computers::Change`). Signing out where the open library is leaves the window without one, which `left` tells it.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(super) async fn network_op(app: tauri::AppHandle, op: String, given: Option<String>, code: Option<String>, fingerprint: Option<String>, id: Option<String>, library: Option<String>, show: Option<bool>) -> Result<Value, ApiError> {
    let open = app.state::<App>().open.lock().as_ref().map(|p| p.computer.clone());
    let left = op == "remove" && open.is_some() && open == id;
    let mut now = Change { op, given, code, fingerprint, id, library, show }.done(|_| false, || announce_list(&app)).await?;
    if left {
        app.state::<App>().enter(None);
        now["left"] = json!(true);
    }
    Ok(now)
}

/// Where originals are until they are in the phone's Downloads.
fn saving() -> PathBuf {
    app_dirs::config_dir().join("saving")
}

/// Drops what a process that was ended left there, before any is saved.
pub(super) fn tidy() {
    let _ = std::fs::remove_dir_all(saving());
}

/// Saves items' files of the open library in the phone's Downloads. Answers how many.
#[tauri::command]
pub(super) async fn network_save(app: tauri::AppHandle, ids: Vec<i64>) -> Result<usize, ApiError> {
    let (place, door) = {
        let state = app.state::<App>();
        let place = state.open.lock().clone().ok_or("No library is open")?;
        (place, state.door.clone())
    };
    let computer = network::load().computer(&place.computer).cloned().ok_or("This library is no longer in the list")?;
    let link = door.link(&computer);
    for id in &ids {
        // each in a folder of its own, where its name is the only one
        let folder = saving().join(uuid::Uuid::new_v4().simple().to_string());
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let (link, from, to) = (link.clone(), format!("/l/{}/media/o/{id}", place.library), folder.clone());
        let got = ask(async move { link.save(&from, &to).await }).await;
        let file = std::fs::read_dir(&folder).ok().and_then(|mut d| d.next()?.ok()).map(|e| e.path());
        let kept = match (got, file) {
            (Ok(()), Some(file)) => phone::to_downloads(&app, &file).await,
            (Err(e), _) => Err(e),
            _ => Err("The file didn't arrive".into()),
        };
        let _ = std::fs::remove_dir_all(&folder);
        kept?;
    }
    Ok(ids.len())
}
