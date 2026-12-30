//! Libraries of the person's other computers in this one's windows, and those computers, as Settings › Network libraries changes and shows them; `core::remote::client` does the work.
//! A window on one shows a page that asks that computer (web/src/platform/webBridge.js), while this process holds the library's folder under `network/` as it would hold one of its own.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::prelude::{Engine, BASE64_STANDARD};
use serde_json::{json, Value};
use tauri::Manager;

use crate::core::api::ApiError;
use crate::core::library::instance;
use crate::core::model::now_ms;
use crate::core::remote::client::{Door, Link, OwnFile};
use crate::core::remote::computers::{self, ask, Change, Problems};
use crate::core::remote::copies::Asked;
use crate::core::remote::kept::Chosen;
use crate::core::remote::network::{self, Computer, Place};
use crate::core::remote::outbox::Apart;
use crate::core::remote::{auto_transfer, carrier, router};
use crate::core::system::{app_dirs, clipboard};
use crate::desktop::api_host::AppHost;
use crate::desktop::app_windows::open_item_page;
use crate::desktop::libraries::{announce, close_open_library, library_title, OPEN_ELSEWHERE};
use crate::desktop::{AppState, R};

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
        place.and_then(|p| self.door().ok().map(|d| d.page(&p))).unwrap_or_else(|| "index.html".into())
    }

    /// The connection to a computer, the window's own where the open library is there.
    fn link(&self, computer: &Computer) -> Arc<Link> {
        let open = self.network.lock().clone();
        self.door.lock().as_ref().map_or_else(|| Link::new(computer), |d| d.link_or_new(computer, open.as_ref()))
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

/// Has this process show the library of `place`. With `ahead` nothing changes when neither it nor a copy of it can be read, so a window stays on what it shows; a window that starts on it says so itself.
pub(super) async fn open(app: &tauri::AppHandle, place: Place, ahead: bool) -> Result<(), ApiError> {
    let computer = network::load().there(&place)?.clone();
    let state = app.state::<AppState>();
    if state.network.lock().as_ref() == Some(&place) {
        return Ok(());
    }
    let door = state.door()?;
    if ahead {
        if computers::opens(door.link(&computer), &computer, &place).await? {
            announce_list(app);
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
    network::note_current(Some(&place));
    if let Some(w) = app.get_window("main") {
        let _ = w.set_title(&library_title(&folder));
    }
    Ok(())
}

fn announce_list(app: &tauri::AppHandle) {
    announce(app, "library.listChanged");
}

/// Brings the list up to date behind the window's back, now and then.
pub(super) fn keep_current(app: &tauri::AppHandle) {
    if computers::due() {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { refresh(&app).await });
    }
}

/// Asks every computer what it shares now, and answers which of them couldn't say and why.
async fn refresh(app: &tauri::AppHandle) -> Result<Problems, ApiError> {
    let (problems, changed) = computers::refresh(|c| app.state::<AppState>().link(c)).await?;
    if changed {
        announce_list(app);
    }
    Ok(problems)
}

/// The computers whose libraries are listed here; with `ask` each is asked anew what it shares.
#[tauri::command]
pub(super) async fn network_libraries(app: tauri::AppHandle, ask: bool) -> Result<Value, ApiError> {
    let problems = if ask && !network::load().computers.is_empty() { refresh(&app).await? } else { vec![] };
    Ok(computers::shown(&problems))
}

/// Changes which computers and libraries are listed (`computers::Change`).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(super) async fn network_op(app: tauri::AppHandle, op: String, given: Option<String>, code: Option<String>, fingerprint: Option<String>, id: Option<String>, library: Option<String>, show: Option<bool>) -> Result<Value, ApiError> {
    let open = app.state::<AppState>().network.lock().as_ref().map(|p| p.computer.clone());
    let in_use = move |c: &Computer| open.as_ref() == Some(&c.id) || c.libraries.iter().any(|l| instance::holder(&Place::new(&c.id, &l.id).folder()).is_some());
    Change { op, given, code, fingerprint, id, library, show }.done(in_use, || announce_list(&app)).await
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

/// These files of this computer and those in the folders among them, with the folders each was in, and the address below which the window can read them by their numbers to send them to the library of another computer. Those that a window here handed over as its assets are apart in `assets`, to go with all they have (`network_transfer`).
#[tauri::command]
pub(super) async fn network_files(state: tauri::State<'_, AppState>, paths: Vec<PathBuf>) -> R<Value> {
    let door = state.door()?;
    let found = tauri::async_runtime::spawn_blocking(move || {
        let (assets, paths) = instance::handed_over(&app_dirs::data_dir(), paths);
        let all = paths.iter().flat_map(|p| walkdir::WalkDir::new(p).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()).map(move |e| (p, e)));
        let (about, files) = all.map(|(from, e)| {
            let inside = from.parent().and_then(|top| e.path().strip_prefix(top).ok()).and_then(Path::parent).unwrap_or(Path::new(""));
            let folders: Vec<String> = inside.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            // asked of the file itself, since the folder's listing may be behind while a program writes to it
            let meta = std::fs::metadata(e.path()).ok();
            let (size, modified) = (meta.as_ref().map_or(0, |m| m.len()), meta.and_then(|m| m.modified().ok()));
            let changed = modified.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
            (json!({"name": e.file_name().to_string_lossy(), "path": folders, "size": size, "changed": changed}), OwnFile { path: e.into_path(), size, modified })
        })
        .unzip::<_, _, Vec<_>, Vec<_>>();
        (assets.map(|(from, items)| json!({"from": from, "items": items})), about, files)
    });
    let (assets, about, files) = found.await.map_err(|e| e.to_string())?;
    Ok(json!({"address": (!files.is_empty()).then(|| door.files(files)), "files": about, "assets": assets}))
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
    let link = state.link(network::load().there(&place)?);
    let picked = tauri::async_runtime::spawn_blocking(|| rfd::FileDialog::new().set_title(crate::core::system::locale::text("dialog.saveFiles", &[])).pick_folder()).await.map_err(|e| e.to_string())?;
    let Some(folder) = picked else { return Ok(None) };
    ask(async move {
        for id in &ids {
            link.save(&format!("/l/{}/media/o/{id}", place.library), &folder).await?;
        }
        Ok(Some(ids.len()))
    })
    .await
}

/// Copies of libraries of other computers on this one (`copies::Asked`); `make` turns one into a library of this computer.
#[tauri::command]
pub(super) async fn network_copy(app: tauri::AppHandle, state: tauri::State<'_, AppState>, op: String, path: Option<PathBuf>, mode: Option<String>, locations: Option<bool>, chosen: Option<Vec<Chosen>>, limit: Option<u64>, ids: Option<Vec<String>>, mine: Option<bool>, reading: Option<Apart>) -> Result<Value, ApiError> {
    let open = state.network.lock().clone();
    let asked = Asked { op, path, mode, locations, chosen, limit, ids, mine, on: None, reading };
    if asked.op == "make" {
        let made = asked.make(open, app_dirs::data_dir().join("Libraries")).await?;
        announce_list(&app);
        return Ok(made);
    }
    asked.done(open, |c| state.link(c), &state.keeper).await
}

/// Tells the windows when a copy got further, for the marks and Settings.
pub(super) fn keep_copies(app: &tauri::AppHandle) {
    let keeper = &app.state::<AppState>().keeper;
    keeper.keep();
    if keeper.got_further() {
        use tauri::Emitter;
        let _ = app.emit("copies", ());
    }
}

/// Copies and moves between libraries of which one is on another computer (`carrier::asked`).
#[tauri::command]
pub(super) async fn network_transfer(op: String, what: Option<carrier::Asked>, id: Option<String>) -> Result<Value, ApiError> {
    carrier::asked(&op, what, id).await
}

/// The Auto-Transfers of this computer (`auto_transfer::asked`).
#[tauri::command]
pub(super) async fn auto_transfer(what: auto_transfer::Asked) -> Result<Value, ApiError> {
    auto_transfer::asked(what).await
}

/// Lets transfers reach this computer's libraries, and tells the windows how far they are.
pub(super) fn follow_transfers(app: &tauri::AppHandle) {
    use tauri::Emitter;
    let host = AppHost::new(app.clone());
    carrier::set_here(Box::new(move |path| router::own_library_at(&host, path)));
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            carrier::CHANGED.notified().await;
            let _ = app.emit("transfers", carrier::state());
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    });
}
