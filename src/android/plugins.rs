//! Plugins in the app: added from a ZIP file the person picks, and their pages' settings. The rest is `core::session::plugins`, reached through `libraries::owner`.

use std::path::PathBuf;

use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tauri::Emitter;

use crate::android::{host, phone, R};
use crate::core::api::operations::plugin_data::write_plugin_settings;
use crate::core::api::{ApiError, Host as _};
use crate::core::config::switch_downloader;
use crate::core::plugins::manifest::Source;
use crate::core::plugins::packed::Packed;
use crate::core::remote::service::Shares as _;
use crate::core::said::Said;
use crate::core::session::plugins;

/// A copy of the ZIP file the person is choosing plugins from.
static PICKED: Mutex<Option<Zip>> = Mutex::new(None);

/// Goes with the last use of it.
struct Zip(PathBuf);

impl Drop for Zip {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[derive(Deserialize)]
struct Picked {
    path: Option<PathBuf>,
}

/// Adds the plugin in a ZIP file the person picks. Answers it as `{added: [{id, name, updated}]}`, null when none was picked, or `{choose: […]}` when the file has several: then this is called again with the `ids` to add, or with none to let the file go.
#[tauri::command]
pub(super) async fn plugin_add(app: tauri::AppHandle, ids: Option<Vec<String>>) -> Result<Value, ApiError> {
    if ids.is_none() {
        let Some(path) = phone::ask::<Picked>(&app, "pickZip", json!({})).await?.path else { return Ok(Value::Null) };
        *PICKED.lock() = Some(Zip(path));
    }
    tauri::async_runtime::spawn_blocking(move || add(ids)).await.map_err(|e| ApiError::from(e.to_string()))?
}

fn add(ids: Option<Vec<String>>) -> Result<Value, ApiError> {
    let Some(zip) = PICKED.lock().take() else { return Ok(Value::Null) };
    let unread = |e: String| ApiError::said("failed", Said::new("errors.plugins.zip", json!({"error": e}), format!("The ZIP file can't be read: {e}")));
    let mut packed = Packed::open(&zip.0).map_err(unread)?;
    let host = host::shown();
    let here = host.session().with_lib(|l| Ok(l.plugins()))?;
    let there = |id: &str| here.iter().find(|p| p.manifest.id == id && p.source == Source::Native);
    let ids = match (ids, packed.found.as_slice()) {
        (Some(ids), _) => ids,
        (None, []) => return Err(ApiError::said("failed", Said::new("errors.plugins.noneInZip", Value::Null, "There is no plugin in this ZIP file"))),
        (None, [one]) => match &one.problem {
            Some(why) => return Err(format!("{}: {why}", one.manifest.name).into()),
            None => vec![one.manifest.id.clone()],
        },
        (None, all) => {
            let choose: Vec<Value> = all.iter().map(|f| json!({"id": f.manifest.id, "name": f.manifest.name, "icon": f.manifest.icon, "description": f.manifest.description, "version": f.manifest.version, "here": there(&f.manifest.id).map(|p| &p.manifest.version), "problem": f.problem})).collect();
            *PICKED.lock() = Some(zip);
            return Ok(json!({"choose": choose}));
        }
    };
    let mut added = vec![];
    for id in ids {
        packed.unpack(&id, &plugins::unpacked())?;
        plugins::added(host.session(), &id, there(&id))?;
        let name = packed.found.iter().find(|f| f.manifest.id == id).map(|f| &f.manifest.name);
        added.push(json!({"id": id, "name": name, "updated": there(&id).is_some()}));
    }
    Ok(json!({"added": added}))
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
