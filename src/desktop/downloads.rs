//! What only this computer's own window does with downloads: running those of plugins' pages, switching downloader plugins and setting how many run at once. The list itself is shared with other devices (`core::session::calls`).

use std::sync::Arc;
use crate::core::import::downloads::Queue;
use crate::core::system::app_dirs::data_dir;
use crate::desktop::config::update_config;
use crate::desktop::libraries::tell_windows;
use crate::desktop::{AppState, R};

fn queue_for(state: &AppState) -> R<Arc<Queue>> {
    let hub = Some(state.hub.clone());
    state.with_lib(|l| Ok(l.downloads(&data_dir(), hub)))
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
    tell_windows(&app, serde_json::json!({"kind": "downloaders"}));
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
