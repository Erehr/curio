//! Libraries of the person's other computers in this one's windows, and those computers, as Settings › Network libraries changes and shows them; `core::remote::client` does the work.
//! A window on one shows a page that asks that computer (web/src/platform/webBridge.js), while this process holds the library's folder under `network/` as it would hold one of its own.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::prelude::{Engine, BASE64_STANDARD};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tauri::Manager;

use crate::core::api::ApiError;
use crate::core::library::instance;
use crate::core::model::now_ms;
use crate::core::remote::client::{self, Door, Link, OwnFile};
use crate::core::remote::kept::Chosen;
use crate::core::remote::network::{self, Computer, Keep, Place, Shared};
use crate::core::remote::replica::Replica;
use crate::core::remote::{adopt, copies, keeper, outbox};
use crate::core::remote::tls;
use crate::core::said::Said;
use crate::core::system::{app_dirs, clipboard, logging};
use crate::desktop::app_windows::open_item_page;
use crate::desktop::libraries::{announce, close_open_library, library_title, OPEN_ELSEWHERE};
use crate::desktop::{AppState, R};

/// The window's page for the library of `place`, at whose door it asks.
fn page(door: &Door, place: &Place) -> String {
    let asked = url::form_urlencoded::Serializer::new(String::new()).append_pair("network", &place.name()).append_pair("door", &door.address()).finish();
    format!("index.html?{asked}")
}

impl AppState {
    /// The folder of the library this process has open, one of this computer's or the one that stands for another's.
    pub(super) fn at(&self) -> Option<PathBuf> {
        self.network.lock().as_ref().map(Place::folder).or_else(|| self.db_path.read().as_ref().and_then(|p| p.parent()).map(Path::to_path_buf))
    }

    fn door(&self) -> R<Arc<Door>> {
        let mut door = self.door.lock();
        if door.is_none() {
            *door = Some(Arc::new(Door::open()?));
        }
        Ok(door.clone().expect("just opened"))
    }

    /// The page of the main window for what is open.
    pub(super) fn main_page(&self) -> String {
        let place = self.network.lock().clone();
        place.and_then(|p| self.door().ok().map(|d| page(&d, &p))).unwrap_or_else(|| "index.html".into())
    }


    /// Nothing of another computer is open any more.
    pub(super) fn leave_network(&self) -> bool {
        let left = self.network.lock().take().is_some();
        if let Some(d) = self.door.lock().as_ref() {
            d.enter(None);
        }
        left
    }
}

/// A library's name in lists, the tray and titles, wherever it is.
pub(super) fn name_of(library: &Path) -> String {
    match Place::of(library) {
        Some(p) => network::load().library(&p).map(|l| l.name.clone()).unwrap_or_default(),
        None => instance::library_name(library),
    }
}

/// The folders that stand for the libraries of other computers in this one's list.
pub(super) fn folders() -> Vec<PathBuf> {
    network::load().computers.iter().flat_map(|c| c.libraries.iter().map(|l| Place::new(&c.id, &l.id).folder())).collect()
}

/// Runs what asks other computers where its connections live, whichever thread waits for it.
async fn ask<T: Send + 'static>(work: impl std::future::Future<Output = Result<T, ApiError>> + Send + 'static) -> Result<T, ApiError> {
    client::runtime().spawn(work).await.map_err(|e| ApiError::from(e.to_string()))?
}

/// Has this process show the library of `place`. With `ahead` nothing changes when neither it nor a copy of it can be read, so a window stays on what it shows; a window that starts on it says so itself.
pub(super) async fn open(app: &tauri::AppHandle, place: Place, ahead: bool) -> Result<(), ApiError> {
    let n = network::load();
    let computer = n.computer(&place.computer).filter(|_| n.library(&place).is_some()).ok_or("This library is no longer in the list")?.clone();
    let state = app.state::<AppState>();
    if state.network.lock().as_ref() == Some(&place) {
        return Ok(());
    }
    let door = state.door()?;
    if ahead {
        let (link, id, name) = (door.link(&computer), place.library.clone(), computer.name.clone());
        let copied = Replica::of(&place).state().is_some();
        let asked = ask(async move {
            if copied {
                link.reach_soon().await?;
            }
            link.libraries().await
        });
        match asked.await {
            // its copy here is shown
            Err(e) if copied && e.code == "unreachable" => {}
            Err(e) => return Err(e),
            Ok(there) if !there.iter().any(|l| l.id == id) => return Err(ApiError::said("not_shared", Said::new("errors.network.notShared", json!({"computer": name}), format!("{name} no longer shares this library.")))),
            Ok(there) => keep_libraries(app, &computer.id, there)?,
        }
    }
    let _one = state.switching.lock();
    let folder = place.folder();
    std::fs::create_dir_all(&folder).map_err(|e| format!("cannot create {}: {e}", folder.display()))?;
    let me = {
        let mut me = state.me.lock();
        me.opened = now_ms();
        me.clone()
    };
    let lock = match instance::acquire(&folder, &me)? {
        instance::Acquired::Mine(l) => l,
        instance::Acquired::Elsewhere(h) => {
            if let Some(h) = h {
                let _ = instance::tell_quick(&h, "focus", &json!({}));
            }
            return Err(OPEN_ELSEWHERE.into());
        }
    };
    close_open_library(app, &state);
    door.enter(Some(&place.computer));
    door.link(&computer);
    *state.instance.lock() = Some(lock);
    *state.network.lock() = Some(place.clone());
    if let Err(e) = network::change(|n| {
        n.current = Some(place.name());
        Ok(())
    }) {
        logging::warn(&e);
    }
    if let Some(w) = app.get_window("main") {
        let _ = w.set_title(&library_title(&folder));
    }
    Ok(())
}

fn announce_list(app: &tauri::AppHandle) {
    announce(app, "library.listChanged");
}

/// Keeps what a computer says it shares, with what is left out of the list here.
fn keep_libraries(app: &tauri::AppHandle, computer: &str, there: Vec<Shared>) -> R<()> {
    let changed = network::change(|n| Ok(n.computers.iter_mut().find(|c| c.id == computer).is_some_and(|c| c.shares(there))))?;
    if changed {
        announce_list(app);
    }
    Ok(())
}

/// How often reading the list of libraries has the computers asked for what changed there.
const ASK_AGAIN: Duration = Duration::from_secs(60);

/// Brings the list up to date behind the window's back, now and then: a library may have been renamed, shared or taken back.
pub(super) fn keep_current(app: &tauri::AppHandle) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock();
    if last.is_some_and(|t| t.elapsed() < ASK_AGAIN) || network::load().computers.is_empty() {
        return;
    }
    *last = Some(Instant::now());
    let app = app.clone();
    tauri::async_runtime::spawn(async move { refresh(&app).await });
}

/// Asks every computer what it shares now, and answers which of them couldn't say and why.
async fn refresh(app: &tauri::AppHandle) -> Result<Vec<(String, Option<ApiError>)>, ApiError> {
    let state = app.state::<AppState>();
    // the open library's connection is of use for the others of that computer
    let current = state.network.lock().as_ref().map(|p| p.computer.clone()).zip(state.door.lock().clone());
    let link = |c: &Computer| current.as_ref().filter(|(id, _)| *id == c.id).map_or_else(|| Link::new(c), |(_, door)| door.link(c));
    let asked: Vec<(Computer, Arc<Link>)> = network::load().computers.into_iter().map(|c| (c.clone(), link(&c))).collect();
    let got = ask(async move { Ok(futures_util::future::join_all(asked.into_iter().map(|(c, link)| async move { (c.id, link.libraries().await) })).await) }).await?;
    let mut out = vec![];
    for (id, there) in got {
        out.push(match there {
            Ok(list) => {
                keep_libraries(app, &id, list)?;
                (id, None)
            }
            Err(e) => (id, Some(e)),
        });
    }
    Ok(out)
}

/// The libraries of other computers as they stand in this one's list (`libraries::library_list`).
pub(super) fn listed(current: Option<&Path>) -> Vec<Value> {
    let n = network::load();
    let all = n.computers.iter().flat_map(|c| c.libraries.iter().filter(|l| !l.hidden).map(move |l| (c, l)));
    all.map(|(c, l)| {
        let folder = Place::new(&c.id, &l.id).folder();
        let me = current == Some(folder.as_path());
        json!({"path": folder, "id": l.id, "name": l.name, "icon": l.icon, "color": l.color, "current": me, "openElsewhere": !me && instance::holder(&folder).is_some(), "exists": true, "computer": {"id": c.id, "name": c.name}})
    })
    .collect()
}

fn shown(problems: &[(String, Option<ApiError>)]) -> Value {
    let n = network::load();
    let computers = n.computers.iter().map(|c| {
        let asked = problems.iter().find(|(id, _)| *id == c.id);
        let libraries: Vec<Value> = c.libraries.iter().map(|l| json!({"id": l.id, "path": Place::new(&c.id, &l.id).folder(), "name": l.name, "icon": l.icon, "color": l.color, "shown": !l.hidden, "copy": l.keep().name()})).collect();
        json!({"id": c.id, "name": c.name, "address": c.addresses.first(), "libraries": libraries, "reached": asked.map(|(_, e)| e.is_none()), "problem": asked.and_then(|(_, e)| e.as_ref())})
    });
    json!({"computers": computers.collect::<Vec<_>>()})
}

/// The computers whose libraries are listed here; with `ask` each is asked anew what it shares.
#[tauri::command]
pub(super) async fn network_libraries(app: tauri::AppHandle, ask: bool) -> Result<Value, ApiError> {
    let problems = if ask && !network::load().computers.is_empty() { refresh(&app).await? } else { vec![] };
    Ok(shown(&problems))
}

/// `find` says who is at a link or address, `add` signs in there with the link's invitation or a code, `remove` signs out of the computer `id`, and `show` has its `library` in the list or not.
#[tauri::command]
pub(super) async fn network_op(app: tauri::AppHandle, op: String, given: Option<String>, code: Option<String>, fingerprint: Option<String>, id: Option<String>, library: Option<String>, show: Option<bool>) -> Result<Value, ApiError> {
    let id = id.unwrap_or_default();
    match op.as_str() {
        "find" => {
            let met = client::met(&given.unwrap_or_default())?;
            let compared = met.fingerprint.is_none();
            let (met, there) = ask(client::look_up(met)).await?;
            let spoken = met.fingerprint.as_deref().filter(|_| compared).map(tls::spoken);
            Ok(json!({"id": there.id, "name": there.name, "address": met.address, "invited": met.secret.is_some(), "fingerprint": met.fingerprint, "spoken": spoken}))
        }
        "add" => {
            let mut met = client::met(&given.unwrap_or_default())?;
            // the one the person compared, so nobody else can step in between
            met.fingerprint = fingerprint.or(met.fingerprint);
            let code = code.or(met.secret.clone()).unwrap_or_default();
            let new = ask(async move { client::pair(met, &code).await }).await?;
            announce_list(&app);
            Ok(json!({"id": new.id, "name": new.name, "libraries": new.libraries.iter().map(|l| json!({"path": Place::new(&new.id, &l.id).folder(), "name": l.name, "icon": l.icon, "color": l.color})).collect::<Vec<_>>()}))
        }
        "remove" => {
            let Some(old) = network::load().computer(&id).cloned() else { return Ok(shown(&[])) };
            if app.state::<AppState>().network.lock().as_ref().is_some_and(|p| p.computer == id) || old.libraries.iter().any(|l| instance::holder(&Place::new(&id, &l.id).folder()).is_some()) {
                return Err(ApiError::said("busy", Said::new("errors.network.inUse", json!({"computer": old.name}), format!("A window shows a library of {}. Open another library in it, or close it.", old.name))));
            }
            network::change(|n| {
                n.computers.retain(|c| c.id != id);
                n.current = n.current.take().filter(|c| Place::named(c).is_some_and(|p| p.computer != id));
                Ok(())
            })?;
            announce_list(&app);
            for l in &old.libraries {
                let place = Place::new(&id, &l.id);
                let there = place.clone();
                if let Err(e) = aside(move || keeper::forget(&there)).await {
                    logging::warn(&format!("a copy of a library that left the list is still there: {}", e.message));
                }
                // only the lock file Curio left there
                let folder = place.folder();
                let _ = std::fs::remove_file(folder.join("instance.lock"));
                let _ = std::fs::remove_dir(&folder);
            }
            // a computer that is off keeps this one in its list, where it can be removed
            let left = ask(async move { Link::new(&old).leave().await }).await.is_ok();
            let mut now = shown(&[]);
            now["signedOut"] = json!(left);
            Ok(now)
        }
        "show" => {
            network::change(|n| {
                for l in n.computers.iter_mut().filter(|c| c.id == id).flat_map(|c| c.libraries.iter_mut()).filter(|l| Some(&l.id) == library.as_ref()) {
                    l.hidden = show == Some(false);
                }
                Ok(())
            })?;
            announce_list(&app);
            Ok(shown(&[]))
        }
        other => Err(format!("unknown network op {other}").into()),
    }
}

/// Opens items of the library of another computer in a window of their own, by their ids there.
#[tauri::command]
pub(super) async fn network_items(app: tauri::AppHandle, state: tauri::State<'_, AppState>, uids: Vec<String>) -> R<()> {
    let Some(place) = state.network.lock().clone() else { return Ok(()) };
    let page = state.main_page();
    if uids.is_empty() || uids.iter().any(|u| !network::id_ok(u)) {
        return Ok(());
    }
    open_item_page(&app, format!("{page}&items={}&lib={}", uids.join(","), place.library))
}

/// These files of this computer and those in the folders among them, with the folders each was in, and the address below which the window can read them by their numbers to send them to the library of another computer.
#[tauri::command]
pub(super) async fn network_files(state: tauri::State<'_, AppState>, paths: Vec<PathBuf>) -> R<Value> {
    let door = state.door()?;
    let found = tauri::async_runtime::spawn_blocking(move || {
        let all = paths.iter().flat_map(|p| walkdir::WalkDir::new(p).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()).map(move |e| (p, e)));
        all.map(|(from, e)| {
            let inside = from.parent().and_then(|top| e.path().strip_prefix(top).ok()).and_then(Path::parent).unwrap_or(Path::new(""));
            let folders: Vec<String> = inside.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            // asked of the file itself, since the folder's listing may be behind while a program writes to it
            let meta = std::fs::metadata(e.path()).ok();
            let (size, modified) = (meta.as_ref().map_or(0, |m| m.len()), meta.and_then(|m| m.modified().ok()));
            let changed = modified.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
            (json!({"name": e.file_name().to_string_lossy(), "path": folders, "size": size, "changed": changed}), OwnFile { path: e.into_path(), size, modified })
        })
        .unzip::<_, _, Vec<_>, Vec<_>>()
    });
    let (about, files) = found.await.map_err(|e| e.to_string())?;
    Ok(json!({"address": (!files.is_empty()).then(|| door.files(files)), "files": about}))
}

/// What the clipboard holds, for a window that adds it to a library of another computer: files' paths, else a picture as a PNG in Base64, else its text.
#[tauri::command]
pub(super) async fn network_clipboard() -> Value {
    let paths = clipboard::clipboard_files();
    let picture = if paths.is_empty() { clipboard::clipboard_image_png().ok() } else { None };
    let text = if paths.is_empty() && picture.is_none() { clipboard::clipboard_text().unwrap_or_default() } else { String::new() };
    json!({"paths": paths, "picture": picture.map(|p| BASE64_STANDARD.encode(p)), "text": text})
}

/// Saves items' files of the library of another computer in a folder the person picks. None when they pick none.
#[tauri::command]
pub(super) async fn network_save(state: tauri::State<'_, AppState>, ids: Vec<i64>) -> Result<Option<usize>, ApiError> {
    let place = state.network.lock().clone().ok_or("This window isn't on a library of another computer")?;
    let computer = network::load().computer(&place.computer).cloned().ok_or("This library is no longer in the list")?;
    let link = state.door()?.link(&computer);
    let picked = tauri::async_runtime::spawn_blocking(|| rfd::FileDialog::new().set_title(crate::desktop::locale::text("dialog.saveFiles", &[])).pick_folder()).await.map_err(|e| e.to_string())?;
    let Some(folder) = picked else { return Ok(None) };
    ask(async move {
        for id in &ids {
            link.save(&format!("/l/{}/media/o/{id}", place.library), &folder).await?;
        }
        Ok(Some(ids.len()))
    })
    .await
}

/// The library a command names, by its path in the list, or the one the window is on.
fn place_of(state: &AppState, path: Option<PathBuf>) -> R<Place> {
    path.as_deref().map_or_else(|| state.network.lock().clone(), Place::of).filter(|p| network::load().library(p).is_some()).ok_or("This library is no longer in the list".into())
}

/// Copies of libraries of other computers on this one (`core::remote::copies`). `list` says what is kept and how far it is; `set` picks a library's mode, `update` brings its copy up to date now and `make` turns it into a library of this computer.
/// `size`, `keep`, `release`, `chosen` and `marks` are about what is chosen with Keep offline, and `cache` sets the room for opened files.
/// `refused` lists the changes made offline that the library didn't take, `settle` decides about some of them (`ids`) and `held` about all that wait, to be made (`mine`) or not.
#[tauri::command]
pub(super) async fn network_copy(app: tauri::AppHandle, state: tauri::State<'_, AppState>, op: String, path: Option<PathBuf>, mode: Option<String>, locations: Option<bool>, chosen: Option<Vec<Chosen>>, limit: Option<u64>, ids: Option<Vec<String>>, mine: Option<bool>) -> Result<Value, ApiError> {
    let place = || place_of(&state, path.clone());
    let locations = locations == Some(true);
    let chosen = chosen.unwrap_or_default();
    match op.as_str() {
        "list" => return Ok(copies::list()),
        "cache" => copies::set_cache(limit.unwrap_or(0))?,
        "size" => {
            let place = place()?;
            let computer = network::load().computer(&place.computer).cloned().ok_or("This library is no longer in the list")?;
            let link = if state.network.lock().as_ref().is_some_and(|p| p.computer == place.computer) { state.door()?.link(&computer) } else { Link::new(&computer) };
            let everything = mode.as_deref() == Some(Keep::Everything.name());
            return ask(async move { copies::size_of(&link, place, chosen, everything, locations).await }).await;
        }
        "set" => {
            let (place, keep) = (place()?, Keep::named(&mode.unwrap_or_default()).ok_or("There is no such mode")?);
            aside(move || keeper::set(&place, keep, locations)).await?;
        }
        "update" => keeper::poke(&place()?),
        "keep" => {
            let place = place()?;
            let on = aside(move || copies::keep(&place, &chosen)).await?;
            let mut now = copies::list();
            now["turnedOn"] = json!(on);
            return Ok(now);
        }
        "release" => copies::release(&place()?, &chosen)?,
        "chosen" => {
            let place = place()?;
            return Ok(json!(aside(move || copies::chosen(&place)).await?));
        }
        "marks" => {
            let place = place()?;
            return Ok(json!(aside(move || copies::marks(&place)).await?));
        }
        "refused" => return Ok(json!(outbox::refused(&place()?)?)),
        "settle" | "held" => {
            let (place, ids, mine, held) = (place()?, ids.unwrap_or_default(), mine == Some(true), op == "held");
            let of = place.clone();
            aside(move || if held { outbox::settle_held(&of, mine) } else { outbox::settle_refused(&of, &ids, mine) }).await?;
            keeper::poke(&place);
        }
        "make" => {
            let place = place()?;
            let made = aside(move || adopt::make_library(&place, &app_dirs::data_dir().join("Libraries"))).await?;
            announce_list(&app);
            return Ok(json!({"path": made}));
        }
        other => return Err(format!("unknown copy op {other}").into()),
    }
    state.keeper.keep();
    Ok(copies::list())
}

/// Runs what reads or moves files where a thread may stand still.
async fn aside<T: Send + 'static, E: Into<ApiError> + Send + 'static>(work: impl FnOnce() -> Result<T, E> + Send + 'static) -> Result<T, ApiError> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| ApiError::from(e.to_string()))?.map_err(Into::into)
}

/// Tells the windows when a copy got further, for the marks and Settings.
pub(super) fn keep_copies(app: &tauri::AppHandle) {
    static TOLD: Mutex<Option<String>> = Mutex::new(None);
    let state = app.state::<AppState>();
    state.keeper.keep();
    let now = keeper::news();
    let mut told = TOLD.lock();
    if told.as_ref() != Some(&now) {
        let first = told.replace(now).is_none();
        if !first {
            use tauri::Emitter;
            let _ = app.emit("copies", ());
        }
    }
}
