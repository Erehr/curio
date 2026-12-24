//! The storage the phone's apps share, as the page asks for it: what the app may do there, and its folders. `core::system::phone` holds what the engine goes by.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::android::{phone, R};

#[derive(Deserialize)]
struct Stands {
    access: String,
}

/// `all`, `pictures`, `chosen` or `nothing`. With `ask`, `all` or `pictures`, Android puts the question to the person first.
#[tauri::command]
pub(super) async fn storage_access(app: tauri::AppHandle, ask: Option<String>) -> R<String> {
    phone::ask::<Stands>(&app, "storage", json!({"ask": ask})).await.map(|s| s.access)
}

#[derive(Deserialize, Serialize)]
pub(super) struct Folder {
    path: PathBuf,
    /// Pictures and videos directly in it.
    count: u32,
}

#[derive(Deserialize)]
struct Folders {
    folders: Vec<Folder>,
}

/// The folders with pictures or videos, the one with the newest first.
#[tauri::command]
pub(super) async fn storage_folders(app: tauri::AppHandle) -> R<Vec<Folder>> {
    phone::ask::<Folders>(&app, "folders", json!({})).await.map(|f| f.folders)
}

#[derive(Deserialize)]
struct Picked {
    path: Option<PathBuf>,
}

/// A folder the person picks in Android's own dialog.
pub(super) async fn picked(app: &tauri::AppHandle) -> R<Option<PathBuf>> {
    phone::ask::<Picked>(app, "pickFolder", json!({})).await.map(|p| p.path)
}

/// The same, as the desktop's `pick` answers it.
#[tauri::command]
pub(super) async fn pick(app: tauri::AppHandle, kind: String) -> R<Option<Vec<PathBuf>>> {
    if kind != "folder" {
        return Err("Only a folder can be chosen here".into());
    }
    Ok(picked(&app).await?.map(|p| vec![p]))
}
