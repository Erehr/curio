//! Copies of libraries on this phone (`core::remote::copies`). They are kept up to date while the window is on show and never in the background.

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use serde_json::Value;
use tauri::{Emitter, Manager};

use crate::android::App;
use crate::core::api::ApiError;
use crate::core::remote::carrier;
use crate::core::remote::copies::Asked;
use crate::core::remote::keeper::Keeper;
use crate::core::remote::kept::Chosen;

const TURN: Duration = Duration::from_secs(1);
/// What is under way goes on for this long after the window is gone, so a look at another app interrupts nothing.
const LINGER: Duration = Duration::from_secs(10);

static KEEPER: LazyLock<Keeper> = LazyLock::new(Keeper::default);

static SHOWN: Mutex<bool> = Mutex::new(false);
static CHANGED: Condvar = Condvar::new();

/// Keeps the copies for the window, and tells it when one got further. Transfers rest with them.
pub(super) fn follow(app: &tauri::AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("copies".into()).spawn(move || {
        let mut last = Instant::now();
        loop {
            let on_show = {
                let mut shown = SHOWN.lock();
                if !*shown && last.elapsed() > LINGER {
                    KEEPER.rest();
                    carrier::rest(true);
                    CHANGED.wait_while(&mut shown, |shown| !*shown);
                    carrier::rest(false);
                }
                if *shown {
                    last = Instant::now();
                }
                *shown
            };
            KEEPER.keep();
            if KEEPER.got_further() && on_show {
                let _ = app.emit("copies", ());
            }
            std::thread::sleep(TURN);
        }
    });
}

/// The window is on show, or no longer.
pub(super) fn shown(shown: bool) {
    *SHOWN.lock() = shown;
    CHANGED.notify_all();
}

/// Copies of libraries of other computers on this phone (`copies::Asked`).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(super) async fn network_copy(app: tauri::AppHandle, op: String, path: Option<PathBuf>, mode: Option<String>, locations: Option<bool>, chosen: Option<Vec<Chosen>>, limit: Option<u64>, ids: Option<Vec<String>>, mine: Option<bool>, on: Option<bool>) -> Result<Value, ApiError> {
    let state = app.state::<App>();
    let open = state.open.lock().clone();
    Asked { op, path, mode, locations, chosen, limit, ids, mine, on }.done(open, |c| state.link(c), &KEEPER).await
}
