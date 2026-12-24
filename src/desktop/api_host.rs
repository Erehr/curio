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

pub(super) fn token_json(t: &api::tokens::ApiToken) -> serde_json::Value {
    serde_json::json!({"id": t.id, "name": t.name, "perms": t.perms, "origins": t.origins, "libraries": t.libraries, "created": t.created})
}

/// Web tokens: `create` (returns the secret, shown once), `update` and `delete`.
#[tauri::command]
pub(super) async fn api_token_op(op: String, id: Option<String>, name: Option<String>, perms: Option<Vec<String>>, origins: Option<Vec<String>>, libraries: Option<Vec<String>>) -> R<serde_json::Value> {
    let parse = |list: Option<Vec<String>>| list.map(|l| l.iter().filter_map(|p| api::Perm::parse(p)).filter(|p| api::Perm::FOR_TOKENS.contains(p)).collect::<Vec<_>>());
    crate::core::config::try_update_config(|cfg| {
        let out = match op.as_str() {
            "create" => {
                let (t, secret) = api::tokens::make(name.as_deref().unwrap_or(""), parse(perms).unwrap_or_default(), origins.unwrap_or_default(), libraries.unwrap_or_default());
                let v = serde_json::json!({"token": token_json(&t), "secret": secret});
                cfg.api_tokens.push(t);
                v
            }
            "update" => {
                let t = cfg.api_tokens.iter_mut().find(|t| Some(&t.id) == id.as_ref()).ok_or("That token was deleted")?;
                if let Some(n) = name.filter(|n| !n.trim().is_empty()) {
                    t.name = n.trim().to_string();
                }
                if let Some(p) = parse(perms) {
                    let mut next: Vec<String> = p.into_iter().map(|x| x.name().to_string()).collect();
                    for existing in &t.perms {
                        if api::Perm::parse(existing).is_none() && !next.contains(existing) {
                            next.push(existing.clone());
                        }
                    }
                    t.perms = next;
                }
                if let Some(o) = origins {
                    t.origins = o.iter().map(|x| api::tokens::clean_origin(x)).filter(|x| !x.is_empty()).collect();
                }
                if let Some(l) = libraries {
                    t.libraries = l;
                }
                token_json(t)
            }
            "delete" => {
                cfg.api_tokens.retain(|t| Some(&t.id) != id.as_ref());
                serde_json::Value::Null
            }
            other => return Err(format!("Unknown token op {other}")),
        };
        Ok((out, true))
    })
}

/// The window's way into the API: every permission, and its own library unless `library` names another.
#[tauri::command]
pub(super) async fn api(app: tauri::AppHandle, op: String, args: Option<serde_json::Value>, opened: Option<String>) -> Result<serde_json::Value, api::ApiError> {
    // a call may wait on another process, or on the person answering a question
    let work = move || {
        if !calls::is_of(&app.state::<AppState>(), opened.as_deref()) {
            return Err(api::ApiError::from(calls::ANOTHER));
        }
        api::handle(&AppHost(app), &api::Caller::window(), &op, args.unwrap_or_default())
    };
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| api::ApiError::from(e.to_string()))?
}

/// How long a call waits for a window's page to load.
const WINDOW_START: Duration = Duration::from_secs(30);

/// What this process offers the API.
pub(crate) struct AppHost(pub(crate) tauri::AppHandle);

impl api::Host for AppHost {
    fn library(&self) -> Option<PathBuf> {
        self.0.state::<AppState>().db_path.read().as_ref().and_then(|p| p.parent()).map(Path::to_path_buf)
    }

    fn me(&self) -> instance::Holder {
        self.0.state::<AppState>().me.lock().clone()
    }

    fn read(&self, f: &mut dyn FnMut(&Db)) -> R<()> {
        self.0.state::<AppState>().read(|db| {
            f(db);
            Ok(())
        })
    }

    fn with_library(&self, f: &mut dyn FnMut(&Library)) -> R<()> {
        self.0.state::<AppState>().with_lib(|lib| {
            f(lib);
            Ok(())
        })
    }

    fn selection(&self) -> Vec<i64> {
        self.0.state::<AppState>().selection.lock().clone()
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
                show_main(&self.0)?;
            } else {
                spawn_window(Some(p.to_string_lossy().to_string()))?;
            }
            return Ok(p);
        }
        // a holder is told to let go before the settings are locked: it may be changing them itself
        match &change {
            C::Rename(from, _) if open_here(from) => return Err(instance::OPEN_LIBRARY_RENAME.into()),
            C::Forget(target) if open_here(target) => crate::desktop::libraries::close_library_inner(&self.0, &self.0.state::<AppState>()),
            C::Rename(target, _) | C::Forget(target) => {
                instance::release(target, false);
            }
            _ => {}
        }
        change_list(&self.0, |cfg| cfg.change_library(change))
    }

    fn activity(&self) -> Option<&api::Activity> {
        Some(&self.0.state::<AppState>().inner().activity)
    }

    fn events(&self) -> Option<Arc<api::events::Hub>> {
        Some(self.0.state::<AppState>().hub.clone())
    }

    fn window(&self, op: &str, args: serde_json::Value, ask: bool) -> Option<api::ApiResult> {
        window_call(&self.0, "main", op, args, ask)
    }

    fn theme(&self) -> Option<serde_json::Value> {
        self.0.state::<AppState>().theme.lock().clone()
    }

    fn language(&self) -> String {
        crate::desktop::locale::current()
    }

    fn start_holder(&self, library: &Path) -> R<()> {
        // the window waiting for its drive is about to open it
        if self.0.state::<AppState>().away.lock().as_deref() == Some(library) {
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
        &self.0.state::<AppState>().inner().service
    }

    fn opening(&self) -> bool {
        let state = self.0.state::<AppState>();
        let background = state.me.lock().background;
        background || state.switching.is_locked()
    }

    fn ending(&self) -> bool {
        self.0.state::<AppState>().ending.load(Ordering::Relaxed)
    }

    fn release(&self) -> bool {
        end_holding(&self.0, Duration::ZERO)
    }

    fn quit(&self) {
        self.0.exit(0);
    }

    fn show(&self) {
        let _ = show_main(&self.0);
    }

    fn changed_elsewhere(&self, event: &serde_json::Value) {
        let _ = self.0.emit("event", event);
    }
}

impl Shares for AppHost {
    fn session(&self) -> &Session {
        &self.0.state::<AppState>().inner().session
    }

    fn feed(&self) -> &Feed {
        &self.0.state::<AppState>().inner().feed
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
        if let Ok(s) = api::http::start(Arc::new(AppHost(app.clone())), port) {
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
