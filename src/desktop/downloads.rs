//! Window commands for the Downloads tool window: listing, cancelling, retrying, clearing, concurrency, claiming page-backed downloads, and toggling downloader plugins.

use std::sync::Arc;
use tauri::Emitter;
use crate::core::import::downloads::Queue;
use crate::core::system::app_dirs::data_dir;
use crate::desktop::config::{load_config, update_config};
use crate::desktop::{AppState, R};

fn queue_for(state: &AppState) -> R<Arc<Queue>> {
    let hub = Some(state.hub.clone());
    let queue = state.with_lib(|l| Ok(l.downloads(&data_dir(), hub)))?;
    if let Some(limit) = load_config().max_concurrent_downloads {
        queue.sync_concurrency(limit);
    }
    Ok(queue)
}

#[tauri::command]
pub(super) async fn downloads_list(state: tauri::State<'_, AppState>) -> R<serde_json::Value> {
    Ok(queue_for(&state)?.list())
}

#[tauri::command]
pub(super) async fn downloads_cancel(app: tauri::AppHandle, state: tauri::State<'_, AppState>, ids: Option<Vec<String>>, all: Option<bool>) -> R<()> {
    let queue = queue_for(&state)?;
    let pages = queue.cancel(&ids.unwrap_or_default(), all.unwrap_or(false));
    if !pages.is_empty() {
        let list: Vec<serde_json::Value> = pages.into_iter().map(|(id, plugin, page)| serde_json::json!({"id": id, "plugin": plugin, "page": page})).collect();
        let _ = app.emit("lib", serde_json::json!({"kind": "download-cancel", "items": list}));
    }
    Ok(())
}

#[tauri::command]
pub(super) async fn downloads_retry(state: tauri::State<'_, AppState>, ids: Option<Vec<String>>) -> R<usize> {
    let queue = queue_for(&state)?;
    let disabled = load_config().disabled_downloaders;
    Ok(queue.retry(&ids.unwrap_or_default(), &disabled))
}

#[tauri::command]
pub(super) async fn downloads_start(state: tauri::State<'_, AppState>, ids: Option<Vec<String>>) -> R<usize> {
    Ok(queue_for(&state)?.start_ready(&ids.unwrap_or_default()))
}

#[tauri::command]
pub(super) async fn downloads_remove(state: tauri::State<'_, AppState>, ids: Vec<String>) -> R<usize> {
    Ok(queue_for(&state)?.remove(&ids))
}

#[tauri::command]
pub(super) async fn downloads_clear(state: tauri::State<'_, AppState>, scope: String) -> R<usize> {
    Ok(queue_for(&state)?.clear(&scope))
}

#[tauri::command]
pub(super) async fn downloads_page_claim(state: tauri::State<'_, AppState>) -> R<Vec<serde_json::Value>> {
    Ok(queue_for(&state)?.claim_page())
}

#[tauri::command]
pub(super) async fn downloader_toggle(app: tauri::AppHandle, key: String, enabled: bool) -> R<()> {
    update_config(|cfg| {
        if enabled {
            cfg.disabled_downloaders.retain(|k| k != &key);
        } else if !cfg.disabled_downloaders.contains(&key) {
            cfg.disabled_downloaders.push(key.clone());
        }
    });
    let _ = app.emit("lib", serde_json::json!({"kind": "downloaders"}));
    Ok(())
}

#[tauri::command]
pub(super) async fn downloads_concurrency_set(state: tauri::State<'_, AppState>, limit: usize) -> R<usize> {
    let clamped = limit.clamp(1, 6);
    update_config(|cfg| {
        cfg.max_concurrent_downloads = Some(clamped);
    });
    let queue = queue_for(&state)?;
    Ok(queue.set_concurrency(clamped))
}
