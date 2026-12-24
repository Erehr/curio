//! The API for browsers and other programs on this phone (`core::api::http`), off until the person turns it on. Android stops a process out of sight within seconds of another app being opened, so one that answers calls is kept running with a notification (`KeepService.kt`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use crossbeam_channel::{bounded, Sender};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tauri::Emitter;

use crate::android::host::{self, Host};
use crate::android::notices::Question;
use crate::android::{phone, APP, R};
use crate::core::api::events::{Hub, Since};
use crate::core::api::{self, http, tokens, Activity, ApiConfig, ApiError, ApiResult, LibraryChange};
use crate::core::config::{load_config, try_update_config, update_config};
use crate::core::db::Db;
use crate::core::library::instance::{self, Holder};
use crate::core::library::Library;
use crate::core::system::{locale, logging, rest};

static SERVER: Mutex<Option<http::Server>> = Mutex::new(None);
/// The events of every library open here.
static EVENTS: LazyLock<Arc<Hub>> = LazyLock::new(Arc::default);
static ACTIVITY: LazyLock<Activity> = LazyLock::new(Activity::default);

/// Whether the page is there to answer what is asked of a window.
static PAGE: AtomicBool = AtomicBool::new(false);
/// Whether it hears what the app tells it, also while it has no library.
static HEARS: AtomicBool = AtomicBool::new(false);
/// What the page was asked, by numbers, until it answers.
static ASKED: LazyLock<Mutex<HashMap<u64, Sender<ApiResult>>>> = LazyLock::new(Mutex::default);
static LAST: AtomicU64 = AtomicU64::new(1);
/// Held while the person is asked something.
static ASKING: Mutex<()> = Mutex::new(());

/// Answers on the API's port while it is turned on, and has the app work out of sight for that long.
pub(super) fn claim() {
    let cfg = load_config();
    let (on, port) = (cfg.api_on_phone, cfg.api_port());
    let mut server = SERVER.lock();
    if server.as_ref().is_some_and(|s| !on || s.port != port) {
        if let Some(s) = server.take() {
            s.stop();
        }
    }
    if on && server.is_none() {
        match http::start(Arc::new(Front::default()), port) {
            Ok(s) => *server = Some(s),
            Err(e) => logging::warn(&e),
        }
    }
    rest::keep(on);
}

/// Whether Android is to keep the app running.
pub(super) fn on() -> bool {
    load_config().api_on_phone
}

/// Has the API tell of what happens in a library that was opened.
pub(super) fn follow(events: &Hub) {
    let told = events.subscribe(&Since::Now);
    let _ = std::thread::Builder::new().name("api-events-library".into()).spawn(move || told.iter().for_each(|e| EVENTS.put(e)));
}

pub(super) fn has_page() -> bool {
    PAGE.load(Ordering::Relaxed)
}

pub(super) fn page_hears() -> bool {
    HEARS.load(Ordering::Relaxed)
}

/// The page listens by the time it asks how the app started (`followPhone` in web/src/library/shares.js).
pub(super) fn page_listens() {
    HEARS.store(true, Ordering::Relaxed);
}

/// The page is about to go to another library, so it answers nothing more.
pub(super) fn page_leaves() {
    PAGE.store(false, Ordering::Relaxed);
    HEARS.store(false, Ordering::Relaxed);
}

/// This process as the API's callers meet it: the library on show, and through it any other kept here.
#[derive(Default)]
pub(super) struct Front {
    /// The one library a call works on (`Host::bound`), None for the one on show.
    library: Option<PathBuf>,
}

impl Front {
    fn host(&self) -> R<Arc<Host>> {
        let Some(mine) = &self.library else { return Ok(host::shown()) };
        let host = host::at(mine).unwrap_or_else(host::shown);
        if api::Host::library(&*host).as_ref() == Some(mine) { Ok(host) } else { Err(api::MEANWHILE.into()) }
    }
}

impl api::Host for Front {
    fn library(&self) -> Option<PathBuf> {
        self.library.clone().or_else(host::on_show)
    }

    fn bound<'a>(&'a self, library: &Path) -> Option<Box<dyn api::Host + 'a>> {
        Some(Box::new(Front { library: Some(library.to_path_buf()) }))
    }

    fn me(&self) -> Holder {
        Holder { background: !has_page(), window: "main".into(), ..host::shown().me() }
    }

    fn holding(&self, library: &Path) -> Option<Holder> {
        let open = host::at(library)?;
        Some(if self.library().as_deref() == Some(library) { self.me() } else { open.me() })
    }

    fn beside(&self, library: &Path) -> Option<Result<Arc<dyn api::Host>, ApiError>> {
        let name = || instance::library_name(library);
        let open = || {
            host::let_in(library)?;
            if !instance::is_library(library) {
                return Err(ApiError::new("library_offline", format!("{} can't be reached at {}", name(), library.display())));
            }
            host::open(library)?;
            host::at(library).ok_or_else(|| ApiError::new("busy", format!("{} is still opening", name())))
        };
        Some(open().map(|h: Arc<Host>| h as Arc<dyn api::Host>))
    }

    fn read(&self, f: &mut dyn FnMut(&Db)) -> R<()> {
        self.host()?.read(f)
    }

    fn with_library(&self, f: &mut dyn FnMut(&Library)) -> R<()> {
        self.host()?.with_library(f)
    }

    fn selection(&self) -> Vec<i64> {
        vec![]
    }

    fn recent_folders(&self) -> Vec<i64> {
        vec![]
    }

    fn config(&self) -> ApiConfig {
        load_config().for_api()
    }

    fn change_library(&self, change: LibraryChange) -> R<PathBuf> {
        host::shown().change_library(change)
    }

    fn activity(&self) -> Option<&Activity> {
        Some(&ACTIVITY)
    }

    fn events(&self) -> Option<Arc<Hub>> {
        Some(EVENTS.clone())
    }

    /// Asked of the page. While the app isn't on show, a notification tells the person of a question.
    fn window(&self, op: &str, args: Value, ask: bool) -> Option<ApiResult> {
        let app = APP.get().filter(|_| has_page())?;
        let _one = match ask.then(|| ASKING.try_lock()) {
            Some(None) => return Some(Err(ApiError::new("busy", "The window is already asking something"))),
            one => one,
        };
        let id = LAST.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = bounded(1);
        ASKED.lock().insert(id, answer);
        let _told = if ask { Question::ask(op, &args) } else { None };
        let _ = app.emit("api-window", json!({"id": id, "op": op, "args": args, "to": "main"}));
        let got = answered.recv_timeout(api::window_wait(op, ask));
        ASKED.lock().remove(&id);
        Some(got.unwrap_or_else(|_| {
            let _ = app.emit("api-window-cancel", id);
            Err(ApiError::new("busy", if ask { "Nobody answered in the window" } else { "The window didn't answer in time" }))
        }))
    }

    fn add_token(&self, token: tokens::ApiToken) -> R<()> {
        update_config(|cfg| cfg.api_tokens.push(token))
    }

    fn drop_token(&self, id: &str) {
        let _ = update_config(|cfg| cfg.api_tokens.retain(|t| t.id != id));
    }

    fn language(&self) -> String {
        locale::current()
    }

    fn windows(&self) -> bool {
        false
    }
}

/// The API's settings, as `desktop::settings::app_config` has them. Turned on, Android asks whether the app may show notifications.
#[tauri::command]
pub(super) async fn app_config(app: tauri::AppHandle, set: Option<Value>) -> R<Value> {
    if let Some(v) = set {
        try_update_config(|cfg| {
            cfg.api_on_phone = v["apiEnabled"].as_bool().unwrap_or(cfg.api_on_phone);
            cfg.api_port = v["apiPort"].as_u64().map(|p| p.clamp(1024, 65535) as u16).or(cfg.api_port);
            Ok(((), true))
        })?;
        tauri::async_runtime::spawn_blocking(claim).await.map_err(|e| e.to_string())?;
        if v["apiEnabled"].is_boolean() {
            phone::ask::<Value>(&app, "keep", json!({"on": on()})).await?;
        }
    }
    let cfg = load_config();
    let port = cfg.api_port();
    Ok(json!({
        "apiEnabled": cfg.api_on_phone, "apiPort": port, "apiUrl": format!("http://127.0.0.1:{port}{}", http::PREFIX),
        "apiServing": SERVER.lock().as_ref().is_some_and(|s| s.port == port),
        "apiPermissions": api::Perm::FOR_TOKENS.iter().map(|p| p.name()).collect::<Vec<_>>(),
        "apiTokens": cfg.api_tokens.iter().map(tokens::shown).collect::<Vec<_>>(),
    }))
}

/// Web tokens (`tokens::change`).
#[tauri::command]
pub(super) async fn api_token_op(op: String, id: Option<String>, name: Option<String>, perms: Option<Vec<String>>, origins: Option<Vec<String>>, libraries: Option<Vec<String>>) -> R<Value> {
    tokens::change(&op, id, name, perms, origins, libraries)
}

#[tauri::command]
pub(super) fn api_window_ready() {
    PAGE.store(true, Ordering::Relaxed);
}

/// The page's answer to what it was asked (`Front::window`).
#[tauri::command]
pub(super) fn api_window_reply(id: u64, ok: Option<Value>, error: Option<ApiError>) {
    if let Some(answer) = ASKED.lock().remove(&id) {
        let _ = answer.send(error.map_or_else(|| Ok(ok.unwrap_or_default()), Err));
    }
}
