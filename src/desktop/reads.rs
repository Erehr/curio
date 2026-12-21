//! What only this computer's windows read of a library, files' paths, and the selection they tell; the reads every front end shares are in `core::session::calls`.

use crate::desktop::AppState;
use crate::desktop::R;
use std::path::PathBuf;
use crate::core::session::reads;

#[tauri::command]
pub(super) async fn items_at_paths(state: tauri::State<'_, AppState>, paths: Vec<PathBuf>) -> R<serde_json::Value> {
    reads::items_at_paths(&state, paths)
}

#[tauri::command]
pub(super) async fn paths_of(state: tauri::State<'_, AppState>, ids: Vec<i64>) -> R<Vec<String>> {
    reads::paths_of(&state, &ids)
}

/// How many of the selected items `selection.changed` names.
const SELECTION_TOLD: usize = 1000;

#[tauri::command]
pub(super) async fn set_selection(window: tauri::WebviewWindow, state: tauri::State<'_, AppState>, ids: Vec<i64>) -> R<()> {
    if window.label() != "main" {
        return Ok(());
    }
    let first: Vec<i64> = ids.iter().take(SELECTION_TOLD).copied().collect();
    let count = ids.len();
    {
        let mut sel = state.selection.lock();
        if *sel == ids {
            return Ok(());
        }
        *sel = ids;
    }
    if let Some(lib) = state.library_id() {
        let uids: Vec<String> = state.read(|db| db.uids(&first)).unwrap_or_default().into_iter().map(|n| n.1).collect();
        let w = state.me.lock().window.clone();
        state.hub.publish("selection.changed", Some(&lib), serde_json::json!({"window": w, "count": count, "ids": uids}));
    }
    Ok(())
}
