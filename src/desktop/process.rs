//! The program among its processes: the control server and its token, holding a library no window shows, ending when idle.

use crate::desktop::api_host::AppHost;
use crate::desktop::AppState;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use parking_lot::Mutex;
use tauri::Manager;
use crate::core::api;
use crate::core::library::{control, instance};
use crate::core::remote::carrier;
use crate::core::system::logging;

/// Lets another window of the app raise this one or hand it files (`core::library::control`).
pub(super) fn start_control_server(app: &tauri::AppHandle) {
    let token = app.state::<AppState>().me.lock().token.clone();
    if let Some(port) = control::start(Arc::new(AppHost::new(app.clone())), token) {
        app.state::<AppState>().me.lock().port = port;
    }
}

pub(super) const RELAUNCH_WAIT: Duration = Duration::from_secs(15);

/// A library other devices use is kept longer, so one put down for a moment doesn't open it anew.
const SHARED_IDLE: Duration = Duration::from_secs(600);

const HOLDER_CHECK: Duration = Duration::from_secs(5);

/// Showing the window and ending a background holder exclude each other.
pub(super) static HOLDING: Mutex<()> = Mutex::new(());

/// A background holder lets its library go when no call came for `quiet` and its queues are empty; the caller then ends the process.
pub(super) fn end_holding(app: &tauri::AppHandle, quiet: Duration) -> bool {
    let _one = HOLDING.lock();
    let st = app.state::<AppState>();
    if !st.me.lock().background || app.get_window("main").is_some() || !control::unused(&st, &st.activity, quiet) || carrier::any() || crate::desktop::system::notifications::showing() {
        return false;
    }
    st.ending.store(true, Ordering::Relaxed);
    if let Some(lib) = st.lib.lock().take() {
        lib.shutdown();
    }
    st.instance.lock().take();
    true
}

/// Libraries no process holds whose downloads were left unfinished open in the background, which goes on with them.
pub(super) fn finish_downloads(app: &tauri::AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("downloads".into()).spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        for lib in crate::core::import::downloads::unfinished(&crate::core::system::app_dirs::data_dir()) {
            if lib.join("library.db").is_file() && instance::holder(&lib).is_none() {
                if let Err(e) = api::Host::start_holder(&AppHost::new(app.clone()), &lib) {
                    logging::warn(&e);
                }
            }
        }
    });
}

pub(super) fn end_when_idle(app: &tauri::AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("idle".into()).spawn(move || loop {
        std::thread::sleep(HOLDER_CHECK);
        if !app.state::<AppState>().me.lock().background {
            return;
        }
        let shared = app.state::<AppState>().service.lock().is_some();
        if end_holding(&app, if shared { SHARED_IDLE } else { control::IDLE }) {
            logging::info("background holder idle; ending");
            app.exit(0);
            return;
        }
    });
}
