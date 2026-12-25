//! The public API's host in the shell: the `api` command, calls answered by a window, API tokens and the API port.

use crate::core::config::AppConfig;
use crate::desktop::app_windows::item_window;
use crate::desktop::calls;
use crate::desktop::libraries::change_list;
use crate::desktop::app_windows::spawn_window;
use crate::desktop::app_windows::raise;
use crate::desktop::app_windows::show_main;
use crate::desktop::process::end_holding;
use crate::desktop::settings::read_ui_settings;
use crate::desktop::AppState;
use crate::desktop::R;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use parking_lot::Mutex;
use tauri::{Emitter, Manager};
use crate::core::api;
use crate::core::library::control::Holds;
use crate::core::library::instance;
use crate::core::db::Db;
use crate::core::remote::{carrier, feed::Feed, service::Shares};
use crate::core::session::Session;
use crate::core::library::Library;
use crate::core::system::{logging, process};
use crate::core::config::load_config;

/// Web tokens (`tokens::change`).
#[tauri::command]
pub(super) async fn api_token_op(op: String, id: Option<String>, name: Option<String>, perms: Option<Vec<String>>, origins: Option<Vec<String>>, libraries: Option<Vec<String>>) -> R<serde_json::Value> {
    api::tokens::change(&op, id, name, perms, origins, libraries)
}

/// The window's way into the API: every permission, and its own library unless `library` names another.
#[tauri::command]
pub(super) async fn api(app: tauri::AppHandle, op: String, args: Option<serde_json::Value>, opened: Option<String>) -> Result<serde_json::Value, api::ApiError> {
    // a call may wait on another process, or on the person answering a question
    let work = move || {
        if !calls::is_of(&app.state::<AppState>(), opened.as_deref()) {
            return Err(api::ApiError::from(calls::ANOTHER));
        }
        api::handle(&AppHost::new(app), &api::Caller::window(), &op, args.unwrap_or_default())
    };
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| api::ApiError::from(e.to_string()))?
}

/// How long a call waits for a window's page to load.
const WINDOW_START: Duration = Duration::from_secs(30);

/// What this process offers the API.
pub(crate) struct AppHost {
    pub(crate) app: tauri::AppHandle,
    /// The one library a call works on (`Host::bound`), None for whichever the window shows.
    library: Option<PathBuf>,
}

impl AppHost {
    pub(crate) fn new(app: tauri::AppHandle) -> AppHost {
        AppHost { app, library: None }
    }

    /// Whether a folder is that of the library a call works on.
    fn is_mine(&self, library: Option<&Path>) -> bool {
        self.library.as_deref().is_none_or(|mine| library == Some(mine))
    }
}

impl api::Host for AppHost {
    fn library(&self) -> Option<PathBuf> {
        if self.library.is_some() {
            return self.library.clone();
        }
        self.app.state::<AppState>().db_path.read().as_ref().and_then(|p| p.parent()).map(Path::to_path_buf)
    }

    fn me(&self) -> instance::Holder {
        self.app.state::<AppState>().me.lock().clone()
    }

    fn bound<'a>(&'a self, library: &Path) -> Option<Box<dyn api::Host + 'a>> {
        Some(Box::new(AppHost { app: self.app.clone(), library: Some(library.to_path_buf()) }))
    }

    fn read(&self, f: &mut dyn FnMut(&Db)) -> R<()> {
        self.app.state::<AppState>().read(|db| {
            if !self.is_mine(db.path.parent()) {
                return Err(api::MEANWHILE.into());
            }
            f(db);
            Ok(())
        })
    }

    fn with_library(&self, f: &mut dyn FnMut(&Library)) -> R<()> {
        self.app.state::<AppState>().with_lib(|lib| {
            if !self.is_mine(lib.paths().db.parent()) {
                return Err(api::MEANWHILE.into());
            }
            f(lib);
            Ok(())
        })
    }

    fn selection(&self) -> Vec<i64> {
        self.app.state::<AppState>().selection.lock().clone()
    }

    fn recent_folders(&self) -> Vec<i64> {
        let (Some(lib), Some(ui)) = (self.library(), read_ui_settings()) else { return vec![] };
        let v: serde_json::Value = serde_json::from_str(&ui).unwrap_or_default();
        v["recents"][lib.to_string_lossy().as_ref()]["folders"].as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default()
    }

    fn change_library(&self, change: api::LibraryChange) -> R<PathBuf> {
        use api::LibraryChange as C;
        let mine = self.library();
        let open_here = |p: &Path| mine.as_deref() == Some(p);
        if let C::Open(p) = change {
            if open_here(&p) {
                show_main(&self.app)?;
            } else {
                spawn_window(Some(p.to_string_lossy().to_string()))?;
            }
            return Ok(p);
        }
        // a holder is told to let go before the settings are locked: it may be changing them itself
        match &change {
            C::Rename(from, _) if open_here(from) => return Err(instance::OPEN_LIBRARY_RENAME.into()),
            C::Forget(target) if open_here(target) => crate::desktop::libraries::close_library_inner(&self.app, &self.app.state::<AppState>()),
            C::Rename(target, _) | C::Forget(target) => {
                instance::release(target, false);
            }
            _ => {}
        }
        change_list(&self.app, |cfg| cfg.change_library(change))
    }

    fn activity(&self) -> Option<&api::Activity> {
        Some(&self.app.state::<AppState>().inner().activity)
    }

    fn events(&self) -> Option<Arc<api::events::Hub>> {
        Some(self.app.state::<AppState>().hub.clone())
    }

    fn window(&self, op: &str, args: serde_json::Value, ask: bool) -> Option<api::ApiResult> {
        window_call(&self.app, "main", op, args, ask)
    }

    fn theme(&self) -> Option<serde_json::Value> {
        self.app.state::<AppState>().theme.lock().clone()
    }

    fn language(&self) -> String {
        crate::core::system::locale::current()
    }

    fn start_holder(&self, library: &Path) -> R<()> {
        // the window waiting for its drive is about to open it
        if self.app.state::<AppState>().away.lock().as_deref() == Some(library) {
            return Ok(());
        }
        let name = instance::library_name(library);
        logging::info(&format!("opening {name} in the background for the API"));
        process::start_curio(&["--headless".as_ref(), "--library".as_ref(), library.as_os_str()]).map_err(|e| format!("Couldn't open {name} in the background: {e}"))
    }

    fn config(&self) -> api::ApiConfig {
        load_config().for_api()
    }

    fn add_token(&self, token: api::tokens::ApiToken) -> R<()> {
        crate::core::config::update_config(|cfg| cfg.api_tokens.push(token))
    }

    fn drop_token(&self, id: &str) {
        let _ = crate::core::config::update_config(|cfg| cfg.api_tokens.retain(|t| t.id != id));
    }
}

impl Holds for AppHost {
    fn service_port(&self) -> &Mutex<Option<u16>> {
        &self.app.state::<AppState>().inner().service
    }

    fn opening(&self) -> bool {
        let state = self.app.state::<AppState>();
        let background = state.me.lock().background;
        background || state.switching.is_locked()
    }

    fn ending(&self) -> bool {
        self.app.state::<AppState>().ending.load(Ordering::Relaxed)
    }

    fn release(&self) -> bool {
        end_holding(&self.app, Duration::ZERO)
    }

    fn quit(&self) {
        self.app.exit(0);
    }

    fn show(&self) {
        let _ = show_main(&self.app);
    }

    fn changed_elsewhere(&self, event: &serde_json::Value) {
        let _ = self.app.emit("event", event);
    }
}

impl Shares for AppHost {
    fn session(&self) -> &Session {
        &self.app.state::<AppState>().inner().session
    }

    fn feed(&self) -> &Feed {
        &self.app.state::<AppState>().inner().feed
    }
}

/// Has the window `label` do a window operation and waits for its answer; `ask` brings it forward and waits for the person.
pub(super) fn window_call(app: &tauri::AppHandle, label: &str, op: &str, args: serde_json::Value, ask: bool) -> Option<api::ApiResult> {
    let st = app.state::<AppState>();
    if st.me.lock().background {
        return None;
    }
    let w = app.get_window(label)?;
    let _one = match ask.then(|| st.asking.try_lock()) {
        Some(None) => return Some(Err(api::ApiError::new("busy", "The window is already asking something"))),
        Some(g) => g,
        None => None,
    };
    if ask {
        raise(&w);
    }
    match op {
        "item.window" => {
            if !calls::is_of(&st, args["opened"].as_str()) {
                return Some(Err(api::ApiError::from(api::MEANWHILE.to_string())));
            }
            let ids: Vec<i64> = serde_json::from_value(args["ids"].clone()).unwrap_or_default();
            return Some(item_window(app, &ids).map(|_| serde_json::json!({})).map_err(api::ApiError::from));
        }
        "dialog.openFile" | "dialog.openFolder" | "dialog.saveFile" => return Some(api_dialog(&w, op, &args)),
        _ => {}
    }
    let wait = api::window_wait(op, ask);
    let started = std::time::Instant::now();
    // a window just opened may still be loading its page; any other window asking is already loaded
    while label == "main" && !st.window_ready.load(Ordering::Relaxed) {
        if started.elapsed() > WINDOW_START {
            return Some(Err(api::ApiError::new("busy", "The window is still starting")));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let id = st.window_seq.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = crossbeam_channel::bounded(1);
    st.window_calls.lock().insert(id, tx);
    // every window's page hears every event, so the call names the one meant
    let _ = app.emit_to(label, "api-window", serde_json::json!({"id": id, "op": op, "args": args, "to": label}));
    let got = rx.recv_timeout(wait);
    st.window_calls.lock().remove(&id);
    Some(got.unwrap_or_else(|_| {
        let _ = app.emit_to(label, "api-window-cancel", id);
        Err(api::ApiError::new("busy", if ask { "Nobody answered in the window" } else { "The window didn't answer in time" }))
    }))
}

/// Answers on the API's port when it is free; stops when the API is turned off or moved to another port.
pub(super) fn claim_api_port(app: &tauri::AppHandle, cfg: &AppConfig) {
    let st = app.state::<AppState>();
    let mut cur = st.api.lock();
    let port = cfg.api_port();
    if cur.as_ref().is_some_and(|s| !cfg.api_enabled || s.port != port) {
        if let Some(s) = cur.take() {
            s.stop();
        }
    }
    if cfg.api_enabled && cur.is_none() {
        if let Ok(s) = api::http::start(Arc::new(AppHost::new(app.clone())), port) {
            logging::info(&format!("API listening on http://127.0.0.1:{port}{}", api::http::PREFIX));
            *cur = Some(s);
        }
    }
}

/// The process answering the API or other devices may quit at any time; another one then takes that over.
pub(super) fn keep_claiming_ports(app: &tauri::AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("ports".into()).spawn(move || loop {
        claim_api_port(&app, &load_config());
        // a background holder ends when idle, so it leaves this to a process that stays
        if !app.state::<AppState>().me.lock().background {
            crate::desktop::sharing::keep_sharing(&app);
            crate::desktop::network::keep_copies(&app);
            carrier::go_on();
        }
        std::thread::sleep(Duration::from_secs(3));
    });
}

#[tauri::command]
pub(super) fn api_window_ready(window: tauri::Window, state: tauri::State<AppState>) {
    if window.label() == "main" {
        state.window_ready.store(true, Ordering::Relaxed);
    }
}

/// The window's answer to an API call it was handed (see `AppHost::window`).
#[tauri::command]
pub(super) fn api_window_reply(state: tauri::State<AppState>, id: u64, ok: Option<serde_json::Value>, error: Option<api::ApiError>) {
    if let Some(tx) = state.window_calls.lock().remove(&id) {
        let _ = tx.send(error.map_or_else(|| Ok(ok.unwrap_or_default()), Err));
    }
}

/// The system's file dialogs for the API, over the window.
fn api_dialog(w: &tauri::Window, op: &str, args: &serde_json::Value) -> api::ApiResult {
    let mut d = rfd::FileDialog::new().set_parent(w);
    if let Some(t) = args["title"].as_str() {
        d = d.set_title(t);
    }
    for f in args["filters"].as_array().into_iter().flatten() {
        let exts: Vec<&str> = f["extensions"].as_array().into_iter().flatten().filter_map(|e| e.as_str()).collect();
        d = d.add_filter(f["name"].as_str().unwrap_or_default(), &exts);
    }
    let shown = |p: PathBuf| p.to_string_lossy().to_string();
    Ok(match op {
        "dialog.openFile" if args["multiple"] == true => serde_json::json!({"paths": d.pick_files().map(|v| v.into_iter().map(shown).collect::<Vec<_>>())}),
        "dialog.openFile" => serde_json::json!({"paths": d.pick_file().map(|p| vec![shown(p)])}),
        "dialog.openFolder" => serde_json::json!({"path": d.pick_folder().map(shown)}),
        _ => {
            if let Some(n) = args["fileName"].as_str() {
                d = d.set_file_name(n);
            }
            serde_json::json!({"path": d.save_file().map(shown)})
        }
    })
}
