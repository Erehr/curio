//! The app for Android (feature `android`, built by `app/android/`): one window, on a library of another computer. The page is the one a browser gets and asks through the door of `core::remote::client`, which answers from the library's copy here where there is one. What only Android can do is Kotlin, reached through `phone::Phone`.

mod copies;
mod libraries;
mod native;
mod phone;
mod shares;
mod transfers;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

use crate::core::consts;
use crate::core::library::instance::{self, Acquired, Holder, InstanceLock};
use crate::core::model::now_ms;
use crate::core::remote::client::{Door, Link};
use crate::core::remote::network::{self, Computer, Place};
use crate::core::remote::sending;
use crate::core::system::app_dirs::config_dir;
use crate::core::system::logging;

type R<T> = Result<T, String>;

/// The running app, for what Kotlin tells of (`native`); a process that only works in the background has none.
static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

/// The link the app was opened with to add a computer, until the page took it.
static INVITED: Mutex<Option<String>> = Mutex::new(None);

struct App {
    /// The library the window is on.
    open: Mutex<Option<Place>>,
    /// Says that a window is on it, whose copy is then kept up to date more often.
    lock: Mutex<Option<InstanceLock>>,
    door: Arc<Door>,
}

impl App {
    /// The folder that stands for the open library in the list.
    fn at(&self) -> Option<PathBuf> {
        self.open.lock().as_ref().map(Place::folder)
    }

    /// The page for what is open.
    fn page(&self) -> String {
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
        *lock = place.as_ref().map(Place::folder).and_then(|folder| {
            std::fs::create_dir_all(&folder).ok()?;
            let me = Holder { pid: std::process::id(), opened: now_ms(), ..Default::default() };
            match instance::acquire(&folder, &me) {
                Ok(Acquired::Mine(lock)) => Some(lock),
                _ => None,
            }
        });
        *self.open.lock() = place;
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
            let n = network::load();
            let state = handle.state::<App>();
            // its own page says when the computer isn't there, and tries again
            state.enter(n.current.as_deref().and_then(Place::named).filter(|p| n.library(p).is_some()));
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
            ui_settings_load,
            ui_settings_save,
            libraries::library_list,
            libraries::open_library,
            libraries::network_libraries,
            libraries::network_op,
            libraries::network_save,
            copies::network_copy,
            transfers::network_transfer,
            phone::phone_look,
            phone::phone_fullscreen,
            phone::local_network,
            phone::app_settings,
            phone::open_url,
            phone::qr_read,
            shares::shared_list,
            shares::shared_send,
            shares::shared_drop,
            shares::sending_state,
            shares::sending_op,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        logging::error(&format!("the app's window can't open: {e}"));
    }
}

/// `invited` is a link another app gave to add a computer with, told once.
#[tauri::command]
fn startup() -> Value {
    consts::start_facts(json!({"invited": INVITED.lock().take(), "platform": std::env::consts::OS, "version": consts::build_version()}))
}

#[tauri::command]
async fn ui_settings_load() -> Option<String> {
    std::fs::read_to_string(config_dir().join("ui-settings.json")).ok()
}

#[tauri::command]
async fn ui_settings_save(json: String) -> R<()> {
    crate::core::system::filesystem::write_whole(&config_dir().join("ui-settings.json"), json.as_bytes()).map_err(|e| e.to_string())
}
