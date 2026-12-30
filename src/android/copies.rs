//! Copies of libraries on this phone (`core::remote::copies`). They are kept up to date while the window is on show. Out of sight only what is under way is gone on with, and that only while the app is kept running (`core::system::rest`).

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use serde_json::Value;
use tauri::{Emitter, Manager};

use crate::android::libraries::announce_list;
use crate::android::{host, App};
use crate::core::api::ApiError;
use crate::core::remote::copies::Asked;
use crate::core::remote::keeper::Keeper;
use crate::core::remote::kept::Chosen;
use crate::core::remote::outbox::Apart;
use crate::core::system::rest;

const TURN: Duration = Duration::from_secs(1);

static KEEPER: LazyLock<Keeper> = LazyLock::new(Keeper::default);

/// Keeps the copies for the window, and tells it when one got further.
pub(super) fn follow(app: &tauri::AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("copies".into()).spawn(move || loop {
        if rest::resting() {
            KEEPER.rest();
            rest::wait(|| false);
        }
        KEEPER.keep();
        if KEEPER.got_further() {
            let _ = app.emit("copies", ());
        }
        std::thread::sleep(TURN);
    });
}

/// Copies of libraries of other computers on this phone (`copies::Asked`); `make` turns one into a library of the phone.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(super) async fn network_copy(app: tauri::AppHandle, op: String, path: Option<PathBuf>, mode: Option<String>, locations: Option<bool>, chosen: Option<Vec<Chosen>>, limit: Option<u64>, ids: Option<Vec<String>>, mine: Option<bool>, on: Option<bool>, reading: Option<Apart>) -> Result<Value, ApiError> {
    let state = app.state::<App>();
    let open = state.open.lock().clone();
    let asked = Asked { op, path, mode, locations, chosen, limit, ids, mine, on, reading };
    if asked.op == "make" {
        let made = asked.make(open, host::libraries_folder()?).await?;
        announce_list();
        return Ok(made);
    }
    asked.done(open, |c| state.link(c), &KEEPER).await
}
