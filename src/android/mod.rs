//! The app for Android (feature `android`, built by `app/android/`): one window, on a library kept on the phone (`host`) or on another computer. The page is the one a browser gets and asks through the door of `core::remote::client`, which answers from a library's copy here where there is one. What only Android can do is Kotlin, reached through `phone::Phone`.

mod api;
mod copies;
mod decoders;
mod host;
mod kotlin;
mod libraries;
mod native;
mod notices;
mod phone;
mod plugins;
mod shares;
mod storage;
mod transfers;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use serde_json::{json, Value};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

use crate::core::config::load_config;
use crate::core::consts;
use crate::core::library::instance::{self, Acquired, Holder, InstanceLock};
use crate::core::model::now_ms;
use crate::core::remote::client::{Door, Link};
use crate::core::remote::here::HERE;
use crate::core::remote::network::{self, Computer, Place};
use crate::core::remote::sending;
use crate::core::system::app_dirs::config_dir;
use crate::core::system::logging;

type R<T> = Result<T, String>;

/// The running app, for what Kotlin tells of (`native`); a process that only works in the background has none.
static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

/// The link the app was opened with to add a computer, until the page took it.
static INVITED: Mutex<Option<String>> = Mutex::new(None);

/// Android ended the app while it was out of sight, and the person is back in it: the page goes to where it was, once.
static BACK: AtomicBool = AtomicBool::new(false);

struct App {
    /// The library the window is on.
    open: Mutex<Option<Place>>,
    /// Says that a window is on it where it is another computer's, whose copy is then kept up to date more often.
    lock: Mutex<Option<InstanceLock>>,
    door: Arc<Door>,
}

impl App {
    /// The folder that stands for the open library in the list.
    fn at(&self) -> Option<PathBuf> {
        let place = self.open.lock().clone()?;
        if place.computer == HERE { host::path_of(&place.library) } else { Some(place.folder()) }
    }

    /// The page for what is open. The window goes to it, so the one on show answers nothing more.
    fn page(&self) -> String {
        api::page_leaves();
        self.open.lock().as_ref().map_or("index.html".into(), |p| self.door.page(p))
    }

    /// The connection to a computer, the open library's where that is the one.
    fn link(&self, computer: &Computer) -> Arc<Link> {
        self.door.link_or_new(computer, self.open.lock().as_ref())
    }

    /// Has the door lead to the computer of `place`, or nowhere.
    fn enter(&self, place: Option<Place>) {
        self.door.enter(place.as_ref().map(|p| p.computer.as_str()));
        if let Some(c) = place.as_ref().and_then(|p| network::load().computer(&p.computer).cloned()) {
            self.door.link(&c);
        }
        let mut lock = self.lock.lock();
        // the one before may be the same library's
        *lock = None;
        *lock = place.as_ref().filter(|p| p.computer != HERE).map(Place::folder).and_then(|folder| {
            std::fs::create_dir_all(&folder).ok()?;
            let me = Holder { pid: std::process::id(), opened: now_ms(), ..Default::default() };
            match instance::acquire(&folder, &me) {
                Ok(Acquired::Mine(lock)) => Some(lock),
                _ => None,
            }
        });
        *self.open.lock() = place;
        host::show(self.at().as_deref().filter(|p| Place::of(p).is_none()));
    }

    /// The library the window was last on: one kept here, or another computer's that is still in the list.
    fn last(&self) -> Option<Place> {
        let (cfg, n) = (load_config(), network::load());
        let own = cfg.current_library.filter(|p| instance::is_library(p)).and_then(|p| cfg.library_ids.get(&p).map(|id| Place::new(HERE, id)));
        own.or_else(|| n.current.as_deref().and_then(Place::named).filter(|p| n.library(p).is_some()))
    }
}

/// What the page itself may go to; everything else is for the browser. Frames are asked about too.
fn is_ours(url: &tauri::Url) -> bool {
    matches!(url.scheme(), "about" | "blob" | "data") || matches!(url.host_str(), Some("tauri.localhost" | "127.0.0.1" | "www.youtube-nocookie.com"))
}

#[tauri::mobile_entry_point]
fn run() {
    let door = match Door::open() {
        Ok(d) => Arc::new(d),
        Err(e) => {
            logging::error(&e);
            return;
        }
    };
    let result = tauri::Builder::default()
        .manage(App { open: Mutex::new(None), lock: Mutex::new(None), door })
        .plugin(phone::plugin())
        .setup(|app| {
            let handle = app.handle().clone();
            let state = handle.state::<App>();
            // its own page says when the computer isn't there, and tries again
            state.enter(state.last());
            let page = state.page();
            shares::follow(&handle);
            copies::follow(&handle);
            transfers::follow(&handle);
            if sending::any() {
                sending::QUEUE.kick();
                shares::go_on_later(&handle);
            }
            let _ = APP.set(handle.clone());
            let elsewhere = handle.clone();
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App(page.into()))
                .on_navigation(move |url| {
                    let ours = is_ours(url);
                    if !ours {
                        phone::open_outside(&elsewhere, url.as_str());
                    }
                    ours
                })
                .build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            startup,
            startup_painted,
            ui_settings_load,
            ui_settings_save,
            media_codecs_found,
            libraries::library_list,
            libraries::library_order,
            libraries::open_library,
            libraries::new_library,
            libraries::delete_library,
            libraries::move_library,
            libraries::open_library_folder,
            libraries::backup_restore,
            libraries::api,
            api::app_config,
            api::api_token_op,
            api::api_window_ready,
            api::api_window_reply,
            libraries::owner,
            libraries::network_libraries,
            libraries::network_op,
            libraries::network_save,
            libraries::share,
            libraries::open_item,
            copies::network_copy,
            transfers::network_transfer,
            transfers::auto_transfer,
            storage::storage_access,
            storage::storage_folders,
            storage::pick,
            plugins::plugin_add,
            plugins::plugin_settings_set,
            plugins::downloader_toggle,
            phone::phone_look,
            phone::phone_fullscreen,
            phone::local_network,
            phone::app_settings,
            phone::open_url,
            phone::qr_read,
            shares::shared_list,
            shares::shared_send,
            shares::shared_links,
            shares::shared_drop,
            shares::sending_state,
            shares::sending_op,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        logging::error(&format!("the app's window can't open: {e}"));
    }
}

/// `invited` is a link another app gave to add a computer with, and `back` whether the page is to go to where it was; each is told once.
#[tauri::command]
fn startup() -> Value {
    api::page_listens();
    let (problems, warnings) = host::shown().told();
    consts::start_facts(json!({"invited": INVITED.lock().take(), "back": BACK.swap(false, Ordering::Relaxed), "platform": std::env::consts::OS, "version": consts::build_version(), "app": host::NAME, "problems": problems, "warnings": warnings}))
}

/// The page shows the library, so what was put off until then begins.
#[tauri::command]
fn startup_painted() {
    host::shown().painted();
}

#[tauri::command]
fn media_codecs_found(plays: Vec<String>) {
    crate::core::media::player::Player::new(plays).is_here();
}

#[tauri::command]
async fn ui_settings_load() -> Option<String> {
    std::fs::read_to_string(config_dir().join("ui-settings.json")).ok()
}

#[tauri::command]
async fn ui_settings_save(json: String) -> R<()> {
    crate::core::system::filesystem::write_whole(&config_dir().join("ui-settings.json"), json.as_bytes()).map_err(|e| e.to_string())
}
