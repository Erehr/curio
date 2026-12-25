//! What Android does for the page, through the Kotlin class `PhonePlugin`.

use std::path::{Path, PathBuf};

use base64::prelude::{Engine, BASE64_STANDARD};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::plugin::{PluginHandle, TauriPlugin};
use tauri::{Manager, Wry};

use crate::android::R;
use crate::core::api::ApiError;
use crate::core::system::logging;

struct Phone(PluginHandle<Wry>);

pub(super) fn plugin() -> TauriPlugin<Wry> {
    tauri::plugin::Builder::new("phone")
        .setup(|app, api| {
            app.manage(Phone(api.register_android_plugin("io.github.erehr.curio", "PhonePlugin")?));
            Ok(())
        })
        .build()
}

pub(super) async fn ask<T: DeserializeOwned>(app: &tauri::AppHandle, command: &str, args: impl Serialize) -> R<T> {
    app.state::<Phone>().0.run_mobile_plugin_async(command, args).await.map_err(|e| e.to_string())
}

/// Has Android do something nobody waits for.
pub(super) fn tell(app: &tauri::AppHandle, command: &'static str, args: Value) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = ask::<Value>(&app, command, args).await {
            logging::warn(&format!("Android didn't {command}: {e}"));
        }
    });
}

pub(super) fn open_outside(app: &tauri::AppHandle, url: &str) {
    tell(app, "open", json!({"url": url}));
}

/// Moves a finished file into the phone's Downloads.
pub(super) async fn to_downloads(app: &tauri::AppHandle, file: &Path) -> Result<(), ApiError> {
    ask::<Value>(app, "toDownloads", json!({"path": file})).await.map(|_| ()).map_err(|e| format!("Couldn't save {}: {e}", file.file_name().unwrap_or_default().to_string_lossy()).into())
}

/// Opens Android's list of apps for files or a web address.
pub(super) async fn share(app: &tauri::AppHandle, files: &[PathBuf], text: Option<String>) -> Result<(), ApiError> {
    ask::<Value>(app, "share", json!({"paths": files, "text": text})).await.map(|_| ()).map_err(ApiError::from)
}

/// Opens a file in the app Android has for its kind.
pub(super) async fn open_file(app: &tauri::AppHandle, file: &Path) -> Result<(), ApiError> {
    ask::<Value>(app, "openFile", json!({"path": file})).await.map(|_| ()).map_err(ApiError::from)
}

/// Shows a folder of the shared storage in the phone's file manager.
pub(super) async fn show_folder(app: &tauri::AppHandle, folder: &Path) -> Result<(), ApiError> {
    ask::<Value>(app, "showFolder", json!({"path": folder})).await.map(|_| ()).map_err(ApiError::from)
}

/// The colour around the page, behind the system's bars.
#[tauri::command]
pub(super) async fn phone_look(app: tauri::AppHandle, color: String, dark: bool) -> R<()> {
    ask::<Value>(&app, "look", json!({"color": color, "dark": dark})).await.map(|_| ())
}

#[tauri::command]
pub(super) async fn phone_fullscreen(app: tauri::AppHandle, on: bool) -> R<()> {
    ask::<Value>(&app, "fullscreen", json!({"on": on})).await.map(|_| ())
}

#[derive(Deserialize)]
struct Stands {
    state: String,
}

/// Whether the app may use the local network: `allowed`, `ask` or `refused`; with `ask` Android puts the question to the person first.
#[tauri::command]
pub(super) async fn local_network(app: tauri::AppHandle, ask: bool) -> R<String> {
    self::ask::<Stands>(&app, "localNetwork", json!({"ask": ask})).await.map(|s| s.state)
}

#[tauri::command]
pub(super) async fn app_settings(app: tauri::AppHandle) -> R<()> {
    ask::<Value>(&app, "settings", json!({})).await.map(|_| ())
}

#[tauri::command]
pub(super) async fn open_url(app: tauri::AppHandle, url: String) -> R<()> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("only web links can be opened".into());
    }
    ask::<Value>(&app, "open", json!({"url": url})).await.map(|_| ())
}

/// The text of a QR code in a picture of grey values, one byte each.
#[tauri::command]
pub(super) async fn qr_read(pixels: String, width: usize, height: usize) -> R<Option<String>> {
    let grey = BASE64_STANDARD.decode(pixels).map_err(|e| e.to_string())?;
    if width == 0 || grey.len() != width * height {
        return Err("the picture isn't of that size".into());
    }
    let mut picture = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| grey[y * width + x]);
    Ok(picture.detect_grids().into_iter().find_map(|g| g.decode().ok()).map(|(_, text)| text))
}
