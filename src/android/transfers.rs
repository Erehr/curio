//! Copies and moves between libraries (`core::remote::carrier`), those of the phone and of other computers alike, begun by hand or by themselves (`auto_transfer`). They go on while the app is on show (`core::system::rest`), and where they were at the next start.

use std::time::Duration;

use serde_json::Value;
use tauri::Emitter;

use crate::core::api::ApiError;
use crate::core::config::load_config;
use crate::core::remote::client::{self, Link};
use crate::core::remote::{auto_transfer, carrier, here, network};
use crate::core::system::rest;

/// How often the page hears of what is on its way.
const TOLD: Duration = Duration::from_millis(250);
/// How often an Auto-Transfer looks whether something changed.
const LOOKS: Duration = Duration::from_secs(3);

/// Goes on with what an earlier process left, and tells the page how far everything is.
pub(super) fn follow(app: &tauri::AppHandle) {
    carrier::set_here(Box::new(|path| {
        let id = load_config().library_ids.remove(path).ok_or(network::GONE)?;
        Ok((Link::new(&here::computer()), id))
    }));
    let _ = std::thread::Builder::new().name("transfers".into()).spawn(|| loop {
        carrier::go_on();
        std::thread::sleep(LOOKS);
        rest::wait(|| false);
    });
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

/// The Auto-Transfers of this phone (`auto_transfer::asked`).
#[tauri::command]
pub(super) async fn auto_transfer(what: auto_transfer::Asked) -> Result<Value, ApiError> {
    auto_transfer::asked(what).await
}
