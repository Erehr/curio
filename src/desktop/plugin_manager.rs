//! What only a computer's window does with plugins: linking their folders, making examples and finding the programs they use. The rest is `core::session::plugins`.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use tauri::{Emitter, Manager};

use crate::core::api::operations::plugin_data::write_plugin_settings;
use crate::core::api::operations::tools::start as start_download;
use crate::core::api::{ApiError, Host as _};
use crate::core::media::ffmpeg;
use crate::core::plugins::{examples, loading, manifest::Manifest, tools};
use crate::core::session::plugin_zip::{self, Zip};
use crate::core::session::plugins;
use crate::core::system::{filesystem, locale};
use crate::desktop::api_host::AppHost;
use crate::desktop::{AppState, R};

/// Has the person choose a folder in a dialog with this title.
async fn folder(title: String) -> R<Option<PathBuf>> {
    tauri::async_runtime::spawn_blocking(move || rfd::FileDialog::new().set_title(title).pick_folder()).await.map_err(|e| e.to_string())
}

async fn link(app: tauri::AppHandle, dir: PathBuf, id: String) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || plugins::link(&app.state::<AppState>(), dir, &id)).await.map_err(|e| e.to_string())?
}

/// Adds plugins the person picks: a folder, used where it is, or for `from` = `zip` those in a ZIP file, with `ids` once they have chosen from it (`plugin_zip::add`, whose answer this has for both).
#[tauri::command]
pub(super) async fn plugin_add(app: tauri::AppHandle, from: String, ids: Option<Vec<String>>) -> Result<Value, ApiError> {
    if from != "zip" {
        return Ok(link_folder(app).await?);
    }
    let adding = move || {
        let picked = match ids {
            Some(_) => None,
            None => match rfd::FileDialog::new().set_title(locale::text("dialog.pluginZip", &[])).add_filter("ZIP", &["zip"]).pick_file() {
                Some(file) => Some(Zip { file, copy: false }),
                None => return Ok(Value::Null),
            },
        };
        plugin_zip::add(&app.state::<AppState>(), picked, ids)
    };
    tauri::async_runtime::spawn_blocking(adding).await.map_err(|e| ApiError::from(e.to_string()))?
}

async fn link_folder(app: tauri::AppHandle) -> R<Value> {
    let Some(dir) = folder(locale::text("dialog.pluginFolder", &[])).await? else { return Ok(Value::Null) };
    if !dir.join("plugin.json").is_file() {
        return Err("That folder has no plugin.json. Choose a single plugin folder.".into());
    }
    let p = loading::load_dir(&dir).ok_or("Couldn't read plugin.json in that folder.")?;
    if let Some(why) = p.problem {
        return Err(format!("{}: {why}", p.manifest.name));
    }
    let added = json!({"added": [{"id": p.manifest.id, "name": p.manifest.name}]});
    link(app, dir, p.manifest.id).await.map(|()| added)
}

/// A plugin of the kind asked for, written where the person chooses, listed and switched on. Answers what to tell them.
#[tauri::command]
pub(super) async fn plugin_example(app: tauri::AppHandle, kind: String) -> R<String> {
    let Some(dir) = folder(locale::text("dialog.examplePlugin", &[])).await? else { return Ok(String::new()) };
    let (made, id) = examples::write_example(&dir, &kind)?;
    let said = format!("Example plugin made in {}", made.display());
    link(app, made, id).await.map(|()| said)
}

/// Shows a plugin's folder in the file manager.
#[tauri::command]
pub(super) async fn plugin_reveal(state: tauri::State<'_, AppState>, id: String) -> R<()> {
    let dir = state.with_lib(|l| Ok(l.plugins().iter().find(|p| p.manifest.id == id).map(|p| p.dir.clone())))?.ok_or("That plugin isn't there")?;
    filesystem::reveal(&dir.join("plugin.json"))
}

/// Opens the folder where Curio looks for an FFmpeg of its own.
#[tauri::command]
pub(super) async fn ffmpeg_folder() -> R<()> {
    let dir = ffmpeg::plugin_folder().ok_or("no data folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    opener::open(&dir).map_err(|e| e.to_string())
}

/// The tools plugins use, with which plugins list each and which have a copy of their own; `set` chooses a tool's program, or with no path forgets the choice, and `download` starts getting `plugin` its own copy.
#[tauri::command]
pub(super) async fn tool_op(state: tauri::State<'_, AppState>, op: String, name: Option<String>, path: Option<String>, plugin: Option<String>) -> R<Value> {
    match op.as_str() {
        "set" => tools::set_path(name.as_deref().unwrap_or(""), path.as_deref().map(Path::new))?,
        "download" => {
            let hub = Some(state.hub.clone());
            state.with_lib(|l| start_download(l, plugin.as_deref().unwrap_or(""), name.as_deref().unwrap_or(""), hub))?;
        }
        _ => {}
    }
    let users: Vec<Manifest> = state.with_lib(|l| Ok(l.plugins().into_iter().map(|p| p.manifest).collect())).unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        tools::TOOLS.iter().map(|t| {
            let mut v = tools::describe(t, None, true);
            let using: Vec<&Manifest> = users.iter().filter(|m| m.tools.iter().any(|x| x == t.name)).collect();
            v["usedBy"] = json!(using.iter().map(|m| &m.name).collect::<Vec<_>>());
            v["copies"] = json!(using.iter().map(|m| (m, tools::plugin_copy(&m.id, t.exe))).filter(|(_, copy)| copy.is_file()).map(|(m, copy)| json!({"plugin": m.id, "name": m.name, "version": tools::version(t, &copy)})).collect::<Vec<_>>());
            v
        }).collect::<Vec<_>>()
    }).await.map(Value::Array).map_err(|e| e.to_string())
}

/// Writes keys into one plugin's persisted settings object and tells the windows, whose frames of that plugin read them again.
#[tauri::command]
pub(super) async fn plugin_settings_set(app: tauri::AppHandle, plugin: String, values: Map<String, Value>) -> R<Value> {
    let all = write_plugin_settings(&AppHost::new(app.clone()).plugin_settings_dir(), &plugin, values)?;
    let _ = app.emit("plugin-settings", json!({"plugin": plugin, "from": "curio"}));
    Ok(Value::Object(all))
}
