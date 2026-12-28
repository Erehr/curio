//! Plugins in the app: added from a ZIP file the person picks, and their pages' settings. The rest is `core::session::plugins`, reached through `libraries::owner`.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{json, Map, Value};
use tauri::Emitter;

use crate::android::{host, phone, R};
use crate::core::api::operations::plugin_data::write_plugin_settings;
use crate::core::api::{ApiError, Host as _};
use crate::core::config::switch_downloader;
use crate::core::remote::service::Shares as _;
use crate::core::session::plugin_zip::{self, Zip};

#[derive(Deserialize)]
struct Picked {
    path: Option<PathBuf>,
}

/// Adds plugins from a ZIP file the person picks, or with `ids` those chosen from it (`plugin_zip::add`).
#[tauri::command]
pub(super) async fn plugin_add(app: tauri::AppHandle, ids: Option<Vec<String>>) -> Result<Value, ApiError> {
    let picked = if ids.is_none() {
        let Some(file) = phone::ask::<Picked>(&app, "pickZip", json!({})).await?.path else { return Ok(Value::Null) };
        Some(Zip { file, copy: true })
    } else {
        None
    };
    tauri::async_runtime::spawn_blocking(move || plugin_zip::add(host::shown().session(), picked, ids)).await.map_err(|e| ApiError::from(e.to_string()))?
}

/// Writes keys into one plugin's settings and tells its pages in the window.
#[tauri::command]
pub(super) async fn plugin_settings_set(app: tauri::AppHandle, plugin: String, values: Map<String, Value>) -> R<Value> {
    let all = write_plugin_settings(&host::shown().plugin_settings_dir(), &plugin, values)?;
    let _ = app.emit("plugin-settings", json!({"plugin": plugin, "from": "curio"}));
    Ok(Value::Object(all))
}

#[tauri::command]
pub(super) async fn downloader_toggle(key: String, enabled: bool) -> R<()> {
    switch_downloader(key, enabled)?;
    host::shown().feed().tell(&json!({"kind": "downloaders"}));
    Ok(())
}
