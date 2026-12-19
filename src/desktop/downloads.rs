//! Window commands for the Downloads tool window: listing, cancelling, retrying, clearing, concurrency, claiming page-backed downloads, and toggling downloader plugins.

use std::collections::HashMap;
use std::sync::Arc;
use tauri::Emitter;
use crate::core::import::downloads::{sync_concurrency, Queue};
use crate::core::system::app_dirs::data_dir;
use crate::desktop::config::{load_config, update_config};
use crate::desktop::{AppState, R};

fn queue_for(state: &AppState) -> R<Arc<Queue>> {
    static INIT: std::sync::Once = std::sync::Once::new();
    let hub = Some(state.hub.clone());
    let queue = state.with_lib(|l| Ok(l.downloads(&data_dir(), hub)))?;
    INIT.call_once(|| {
        if let Some(limit) = load_config().max_concurrent_downloads {
            sync_concurrency(limit);
        }
    });
    Ok(queue)
}

#[tauri::command]
pub(super) async fn downloads_list(state: tauri::State<'_, AppState>, brief: bool, have: Option<HashMap<String, u32>>) -> R<serde_json::Value> {
    let queue = queue_for(&state)?;
    Ok(if brief { queue.brief() } else { queue.list(&have.unwrap_or_default()) })
}

#[tauri::command]
pub(super) async fn downloads_log(state: tauri::State<'_, AppState>, id: String) -> R<Option<String>> {
    Ok(queue_for(&state)?.log_of(&id))
}

#[tauri::command]
pub(super) async fn downloads_cancel(state: tauri::State<'_, AppState>, ids: Option<Vec<String>>, all: Option<bool>) -> R<()> {
    queue_for(&state)?.cancel(&ids.unwrap_or_default(), all.unwrap_or(false));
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
pub(super) async fn downloads_page_claim(state: tauri::State<'_, AppState>, fresh: Option<bool>) -> R<Vec<serde_json::Value>> {
    Ok(queue_for(&state)?.claim_page(fresh.unwrap_or(false)))
}

#[tauri::command]
pub(super) async fn downloads_page_unopened(state: tauri::State<'_, AppState>, id: String) -> R<()> {
    queue_for(&state)?.page_unopened(&id);
    Ok(())
}

#[tauri::command]
pub(super) async fn downloader_toggle(app: tauri::AppHandle, key: String, enabled: bool) -> R<()> {
    update_config(|cfg| {
        if enabled {
            cfg.disabled_downloaders.retain(|k| k != &key);
        } else if !cfg.disabled_downloaders.contains(&key) {
            cfg.disabled_downloaders.push(key.clone());
        }
    })?;
    let _ = app.emit("lib", serde_json::json!({"kind": "downloaders"}));
    Ok(())
}

#[tauri::command]
pub(super) async fn downloads_concurrency_set(state: tauri::State<'_, AppState>, limit: usize) -> R<usize> {
    let clamped = limit.clamp(1, 6);
    update_config(|cfg| {
        cfg.max_concurrent_downloads = Some(clamped);
    })?;
    let queue = queue_for(&state)?;
    Ok(queue.set_concurrency(clamped))
}
