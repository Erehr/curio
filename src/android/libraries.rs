//! The libraries in the app: those kept on the phone (`host`), and those of the person's computers (`core::remote::computers` does the work).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{Emitter, Manager};

use crate::android::{host, phone, storage, App, APP};
use crate::core::api::{self, ApiError};
use crate::core::config::{self, load_config};
use crate::core::import::sanitize_name;
use crate::core::library::backup::{stage_restore, Staged};
use crate::core::library::instance;
use crate::core::remote::client::Link;
use crate::core::remote::computers::{self, ask, Change, Problems};
use crate::core::remote::here::HERE;
use crate::core::remote::network::{self, Place};
use crate::core::said::Said;
use crate::core::session::calls::{Answer, Front};
use crate::core::session::owner;
use crate::core::system::{app_dirs, filesystem};
use crate::core::system::phone::keep_from_gallery;

pub(super) fn announce_list() {
    if let Some(app) = APP.get() {
        let _ = app.emit("event", json!({"name": "library.listChanged"}));
    }
}

async fn refresh(app: &tauri::AppHandle) -> Result<Problems, ApiError> {
    let (problems, changed) = computers::refresh(|c| app.state::<App>().link(c)).await?;
    if changed {
        announce_list();
    }
    Ok(problems)
}

#[tauri::command]
pub(super) async fn library_list(app: tauri::AppHandle) -> Vec<Value> {
    if computers::due() {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { refresh(&app).await });
    }
    let at = app.state::<App>().at();
    let mut list = config::listed(&load_config(), at.as_deref(), computers::listed(at.as_deref()));
    // one Android keeps the app out of looks as if it was gone; opening it says what to do
    for l in list.iter_mut().filter(|l| l["path"].as_str().is_some_and(|p| host::closed(Path::new(p)))) {
        l["exists"] = json!(true);
    }
    list
}

/// Puts the libraries of the list in the order given.
#[tauri::command]
pub(super) async fn library_order(paths: Vec<PathBuf>) -> Result<(), ApiError> {
    host::change_list(|cfg| {
        cfg.order_libraries(paths);
        Ok(())
    })?;
    Ok(())
}

/// The way into the API for the window on a library of the phone, with every permission.
#[tauri::command]
pub(super) async fn api(op: String, args: Option<Value>) -> Result<Value, ApiError> {
    tauri::async_runtime::spawn_blocking(move || api::handle(&*host::shown(), &api::Caller::window(), &op, args.unwrap_or_default())).await.map_err(|e| ApiError::from(e.to_string()))?
}

/// The commands only the library's own window has (`core::session::owner`), by their names.
#[tauri::command]
pub(super) async fn owner(app: tauri::AppHandle, name: String, args: Value) -> Result<Value, ApiError> {
    if args["op"] == "reveal" {
        phone::show_folder(&app, &location_folder(&args)?).await?;
        return Ok(json!({"ok": true}));
    }
    let call = owner::find(&name).ok_or("There is no such command")?;
    let run = move || {
        let host = host::shown();
        call.run(&Front { session: host.session(), host: &*host }, &args)
    };
    match tauri::async_runtime::spawn_blocking(run).await.map_err(|e| ApiError::from(e.to_string()))?? {
        Answer::Json(text) => serde_json::from_str(&text).map_err(|e| e.to_string().into()),
        Answer::Bytes(_) => Err("The answer isn't text".into()),
    }
}

/// The folder a location's menu is for: `root` and `path` of one in it, or `id` of the location itself.
fn location_folder(args: &Value) -> Result<PathBuf, ApiError> {
    let root = args["root"].as_i64().or(args["id"].as_i64()).ok_or("Which location isn't said")?;
    let path = host::shown().session().read(|db| db.root(root).map(|r| r.path).ok_or_else(|| "no such location".into()))?;
    Ok(match args["path"].as_str().unwrap_or_default().trim_matches('/') {
        "" => PathBuf::from(path),
        rel => filesystem::db_to_abs(&path, rel),
    })
}

/// Has the window go to a library kept here, once it is open. Answers the page.
async fn enter_own(app: &tauri::AppHandle, path: PathBuf) -> Result<String, ApiError> {
    let opened = path.clone();
    let id = tauri::async_runtime::spawn_blocking(move || host::open(&opened)).await.map_err(|e| ApiError::from(e.to_string()))??;
    host::change_list(|cfg| {
        cfg.current_library = Some(path);
        Ok(())
    })?;
    network::note_current(None);
    let state = app.state::<App>();
    state.enter(Some(Place::new(HERE, &id)));
    Ok(state.page())
}

/// Makes a library of this name, in `folder` when the person picked one, and shows it. Answers the page.
#[tauri::command]
pub(super) async fn new_library(app: tauri::AppHandle, name: String, folder: Option<PathBuf>) -> Result<String, ApiError> {
    let folder = folder.map_or_else(host::libraries_folder, |f| host::let_in(&f).map(|_| f))?;
    let path = folder.join(format!("{}{}", sanitize_name(name.trim()), instance::LIBRARY_SUFFIX));
    if path.exists() || load_config().libraries.iter().any(|p| p.file_name() == path.file_name()) {
        return Err(host::name_taken(&name));
    }
    std::fs::create_dir_all(&path).and_then(|_| keep_from_gallery(&path)).map_err(|e| format!("The library can't be made: {e}"))?;
    let made = enter_own(&app, path.clone()).await;
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&path);
    }
    made
}

/// Moves a library kept here into the folder `to`.
#[tauri::command]
pub(super) async fn move_library(path: PathBuf, to: PathBuf) -> Result<(), ApiError> {
    host::let_in(&to)?;
    if !load_config().libraries.contains(&path) {
        return Err(network::GONE.into());
    }
    std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || host::move_to(&path, &to)).await.map_err(|e| ApiError::from(e.to_string()))?.map(|_| ())
}

/// Shows the library in a folder of the phone the person picks: one from before the app was installed anew, or copied from a computer. Answers the page, or nothing when no folder was picked.
#[tauri::command]
pub(super) async fn open_library_folder(app: tauri::AppHandle) -> Result<Option<String>, ApiError> {
    let Some(path) = storage::picked(&app).await? else { return Ok(None) };
    host::let_in(&path)?;
    if !instance::is_library(&path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        return Err(ApiError::said("failed", Said::new("errors.library.notOne", json!({"name": name}), format!("{name} isn't a Curio library. Choose a folder ending in \".curio\"."))));
    }
    keep_from_gallery(&path).map_err(|e| e.to_string())?;
    enter_own(&app, path).await.map(Some)
}

/// Has the library on show go back to a backup. Answers what the person has to confirm first, or the page to go on with.
#[tauri::command]
pub(super) async fn backup_restore(app: tauri::AppHandle, path: PathBuf, confirmed: bool) -> Result<Value, ApiError> {
    let shown = host::shown();
    let (lp, id) = shown.session().with_lib(|l| Ok((l.paths().clone(), l.ctx.library_id.clone())))?;
    let (root, file) = (lp.root.clone(), path.clone());
    let staged = tauri::async_runtime::spawn_blocking(move || {
        let staged = stage_restore(&lp, &file, &id, confirmed, |_| None)?;
        if matches!(staged, Staged::Ready) {
            host::make_way(&lp.root)?;
        }
        Ok::<_, ApiError>(staged)
    });
    match staged.await.map_err(|e| ApiError::from(e.to_string()))?? {
        Staged::NeedsConfirm(why) => Ok(json!({"confirm": why, "path": path})),
        Staged::Ready => Ok(json!({"page": enter_own(&app, root).await?})),
    }
}

/// Deletes a library kept here with the files in it. Photos in its locations stay. Answers the page to go to when it was on show.
#[tauri::command]
pub(super) async fn delete_library(app: tauri::AppHandle, path: PathBuf) -> Result<Option<String>, ApiError> {
    if !load_config().libraries.contains(&path) {
        return Err(network::GONE.into());
    }
    let state = app.state::<App>();
    let shown = state.at().as_ref() == Some(&path);
    tauri::async_runtime::spawn_blocking(move || host::delete(&path)).await.map_err(|e| ApiError::from(e.to_string()))??;
    if shown {
        state.enter(None);
    }
    Ok(shown.then(|| state.page()))
}

/// Shows this library, once its computer has opened it; until then the window stays on what it has. Answers the page to go to.
#[tauri::command]
pub(super) async fn open_library(app: tauri::AppHandle, path: PathBuf) -> Result<String, ApiError> {
    let Some(place) = Place::of(&path) else {
        host::let_in(&path)?;
        return if instance::is_library(&path) { enter_own(&app, path).await } else { Err(network::GONE.into()) };
    };
    let computer = network::load().there(&place)?.clone();
    let state = app.state::<App>();
    if computers::opens(state.link(&computer), &computer, &place).await? {
        announce_list();
    }
    network::note_current(Some(&place));
    host::change_list(|cfg| {
        cfg.current_library = None;
        Ok(())
    })?;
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
    let state = app.state::<App>();
    let open = state.open.lock().clone();
    let removes = op == "remove";
    let left = open.filter(|p| removes && Some(&p.computer) == id.as_ref());
    // before its copies go, which nobody may read then
    if left.is_some() {
        state.enter(None);
    }
    let done = Change { op, given, code, fingerprint, id, library, show }.done(|_| false, announce_list).await;
    match (done, left) {
        (Ok(mut now), left) => {
            now["left"] = json!(left.is_some());
            Ok(now)
        }
        (Err(e), left) => {
            if left.is_some() {
                state.enter(left);
            }
            Err(e)
        }
    }
}

/// Where originals of another computer are until they are in the phone's Downloads.
fn saving() -> PathBuf {
    app_dirs::config_dir().join("saving")
}

/// Where they are for another app to read, which may take its time.
fn sharing() -> PathBuf {
    app_dirs::config_dir().join("sharing")
}

const SHARED_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// Drops what a process that was ended left there, before any is saved, and what was shared long ago.
pub(super) fn tidy() {
    let _ = std::fs::remove_dir_all(saving());
    let old = |d: &std::fs::DirEntry| d.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age > SHARED_FOR));
    for dir in std::fs::read_dir(sharing()).into_iter().flatten().flatten().filter(old) {
        let _ = std::fs::remove_dir_all(dir.path());
    }
}

/// The files of a library of the phone, where they are: all of them, or none when one is missing.
fn own_files(ids: &[i64]) -> Result<Vec<PathBuf>, ApiError> {
    let found: Vec<(String, Option<PathBuf>)> = host::shown().session().read(|db| ids.iter().map(|id| Ok((db.asset(*id)?.map(|a| a.name).unwrap_or_default(), db.abs_path(*id)))).collect())?;
    let is_there = |f: &Option<PathBuf>| f.as_ref().is_some_and(|p| std::fs::File::open(p).is_ok());
    let missing: Vec<&String> = found.iter().filter(|(_, f)| !is_there(f)).map(|(name, _)| name).collect();
    if let Some(name) = missing.first() {
        let count = missing.len();
        return Err(ApiError::said("missing", Said::new("errors.files.notAllThere", json!({"count": count, "name": name}), format!("Missing files: {count}, among them {name}. Take them out of the selection and try again."))));
    }
    Ok(found.into_iter().filter_map(|f| f.1).collect())
}

/// Fetches an item's file from another computer into a folder of its own in `within`, where its name is the only one.
async fn fetch(link: Arc<Link>, place: &Place, id: i64, within: &Path) -> Result<PathBuf, ApiError> {
    let folder = within.join(uuid::Uuid::new_v4().simple().to_string());
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let (from, to) = (format!("/l/{}/media/o/{id}", place.library), folder.clone());
    let got = ask(async move { link.save(&from, &to).await }).await;
    let file = std::fs::read_dir(&folder).ok().and_then(|mut d| d.next()?.ok()).map(|e| e.path());
    let done = got.and_then(|()| file.ok_or_else(|| "The file didn't arrive".into()));
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&folder);
    }
    done
}

/// Saves items' files of the open library in the phone's Downloads. Answers how many.
#[tauri::command]
pub(super) async fn network_save(app: tauri::AppHandle, ids: Vec<i64>) -> Result<usize, ApiError> {
    let place = app.state::<App>().open.lock().clone().ok_or("No library is open")?;
    if place.computer == HERE {
        let files = own_files(&ids)?;
        for file in &files {
            phone::to_downloads(&app, file).await?;
        }
        return Ok(files.len());
    }
    let link = app.state::<App>().link(network::load().there(&place)?);
    for id in &ids {
        let file = fetch(link.clone(), &place, *id, &saving()).await?;
        let kept = phone::to_downloads(&app, &file).await;
        let _ = std::fs::remove_dir_all(file.parent().unwrap_or(&file));
        kept?;
    }
    Ok(ids.len())
}

/// Items' files of the open library for another app to read, those of another computer fetched first.
async fn files_for_others(app: &tauri::AppHandle, ids: &[i64]) -> Result<Vec<PathBuf>, ApiError> {
    let place = app.state::<App>().open.lock().clone().ok_or("No library is open")?;
    if place.computer == HERE {
        return own_files(ids);
    }
    let link = app.state::<App>().link(network::load().there(&place)?);
    let mut files = vec![];
    for id in ids {
        files.push(fetch(link.clone(), &place, *id, &sharing()).await?);
    }
    Ok(files)
}

/// Opens Android's list of apps to give items' files of the open library to, or `text` where there are none.
#[tauri::command]
pub(super) async fn share(app: tauri::AppHandle, ids: Vec<i64>, text: Option<String>) -> Result<(), ApiError> {
    let files = if text.is_some() { vec![] } else { files_for_others(&app, &ids).await? };
    phone::share(&app, &files, text).await
}

/// Opens an item's file in the app Android has for it, or with `reveal` its folder in the file manager, which only a library of the phone has here.
#[tauri::command]
pub(super) async fn open_item(app: tauri::AppHandle, id: i64, how: String) -> Result<(), ApiError> {
    if how == "reveal" {
        let file = own_files(&[id])?.remove(0);
        return phone::show_folder(&app, file.parent().unwrap_or(&file)).await;
    }
    phone::open_file(&app, &files_for_others(&app, &[id]).await?[0]).await
}
