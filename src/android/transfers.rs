//! Copies and moves between libraries (`core::remote::carrier`), those of the phone and of other computers alike. They go on while the app is on show (`core::system::rest`), and where they were at the next start.

use std::time::Duration;

use serde_json::Value;
use tauri::Emitter;

use crate::core::api::ApiError;
use crate::core::config::load_config;
use crate::core::remote::client::{self, Link};
use crate::core::remote::{carrier, here, network};

/// How often the page hears of what is on its way.
const TOLD: Duration = Duration::from_millis(250);

/// Goes on with what an earlier process left, and tells the page how far everything is.
pub(super) fn follow(app: &tauri::AppHandle) {
    carrier::set_here(Box::new(|path| {
        let id = load_config().library_ids.remove(path).ok_or(network::GONE)?;
        Ok((Link::new(&here::computer()), id))
    }));
    carrier::go_on();
    let app = app.clone();
    client::runtime().spawn(async move {
        loop {
            carrier::CHANGED.notified().await;
            let _ = app.emit("transfers", carrier::state());
            tokio::time::sleep(TOLD).await;
        }
    });
}

/// Copies and moves between libraries (`carrier::asked`).
#[tauri::command]
pub(super) async fn network_transfer(op: String, what: Option<carrier::Asked>, id: Option<String>) -> Result<Value, ApiError> {
    carrier::asked(&op, what, id).await
}
