//! Files other apps gave Curio, and those on their way to a library (`core::remote::sending`).

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::Emitter;

use crate::android::api::Front;
use crate::android::{phone, R};
use crate::core::api::{self, ApiResult, Caller};
use crate::core::config::load_config;
use crate::core::remote::client;
use crate::core::remote::here::HERE;
use crate::core::remote::network::{self, Place};
use crate::core::remote::sending::{self, QUEUE};

/// How often the page hears of what is on its way.
const TOLD: Duration = Duration::from_millis(250);

/// Tells the page of every change in what is on its way.
pub(super) fn follow(app: &tauri::AppHandle) {
    let app = app.clone();
    client::runtime().spawn(async move {
        loop {
            QUEUE.changed.notified().await;
            let _ = app.emit("sending", QUEUE.state());
            tokio::time::sleep(TOLD).await;
        }
    });
}

/// Has Android go on with the sending when this process has ended or sleeps.
pub(super) fn go_on_later(app: &tauri::AppHandle) {
    phone::tell(app, "sendLater", json!({}));
}

#[tauri::command]
pub(super) async fn shared_list() -> Value {
    sending::waiting()
}

#[tauri::command]
pub(super) async fn shared_send(app: tauri::AppHandle, id: String, library: PathBuf, folder: Option<i64>, opened: Option<String>, on_clash: Option<String>) -> R<()> {
    let place = Place::of(&library).or_else(|| load_config().library_ids.get(&library).map(|own| Place::new(HERE, own))).ok_or(network::GONE)?;
    sending::send(&id, &place, folder, opened, on_clash)?;
    go_on_later(&app);
    phone::tell(&app, "notices", json!({}));
    Ok(())
}

/// Has links saved in a library that needn't be the open one, as programs do through the API.
#[tauri::command]
pub(super) async fn shared_links(urls: Vec<String>, library: PathBuf) -> ApiResult {
    let saved = tauri::async_runtime::spawn_blocking(move || api::handle(&Front::default(), &Caller::window(), "item.add.fromUrls", json!({"library": library, "urls": urls, "wait": false})));
    saved.await.unwrap_or_else(|e| Err(e.to_string().into()))
}

#[tauri::command]
pub(super) async fn shared_drop(id: String) -> R<()> {
    sending::drop_gift(&id)
}

#[tauri::command]
pub(super) async fn sending_state() -> Value {
    QUEUE.state()
}

#[tauri::command]
pub(super) async fn sending_op(app: tauri::AppHandle, op: String, id: Option<String>) -> R<()> {
    match op.as_str() {
        "cancel" => QUEUE.cancel(),
        "forget" => sending::settle(&id.unwrap_or_default(), false)?,
        "retry" => {
            sending::settle(&id.unwrap_or_default(), true)?;
            go_on_later(&app);
        }
        other => return Err(format!("unknown sending op {other}")),
    }
    Ok(())
}
