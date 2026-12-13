//! What the window reads, answered by `core::session::reads`: the search and the grid, facets, the sidebar, an item's detail, folder covers and the selection.

use crate::desktop::AppState;
use crate::desktop::R;
use std::path::PathBuf;
use crate::core::model::*;
use crate::core::session::reads::{self, SearchReq};

#[tauri::command]
pub(super) async fn search(state: tauri::State<'_, AppState>, req: SearchReq) -> R<tauri::ipc::Response> {
    Ok(tauri::ipc::Response::new(reads::search(&state, req)?))
}

#[tauri::command]
pub(super) async fn card_field_counts(state: tauri::State<'_, AppState>, ids: Vec<i64>, fields: Vec<String>) -> R<tauri::ipc::Response> {
    Ok(tauri::ipc::Response::new(reads::card_field_counts(&state, ids, &fields)?))
}

#[tauri::command]
pub(super) async fn spectrum_colors(state: tauri::State<'_, AppState>, req: SearchReq) -> R<tauri::ipc::Response> {
    Ok(tauri::ipc::Response::new(reads::spectrum_colors(&state, req)?))
}

#[tauri::command]
pub(super) async fn filter_facets(state: tauri::State<'_, AppState>, req: SearchReq) -> R<serde_json::Value> {
    reads::filter_facets(&state, req)
}

#[tauri::command]
pub(super) async fn field_facets(state: tauri::State<'_, AppState>, req: SearchReq, key: String) -> R<serde_json::Value> {
    reads::field_facets(&state, req, &key)
}

#[tauri::command]
pub(super) async fn smart_buckets(state: tauri::State<'_, AppState>, id: i64) -> R<Vec<SmartBucket>> {
    reads::smart_buckets(&state, id)
}

#[tauri::command]
pub(super) async fn root_dirs(state: tauri::State<'_, AppState>, id: i64) -> R<Vec<(String, i64)>> {
    reads::root_dirs(&state, id)
}

#[tauri::command]
pub(super) async fn item_summaries(state: tauri::State<'_, AppState>, ids: Vec<i64>) -> R<Vec<ItemSummary>> {
    reads::item_summaries(&state, &ids)
}

#[tauri::command]
pub(super) async fn item_summaries_by_uid(state: tauri::State<'_, AppState>, uids: Vec<String>) -> R<Vec<ItemSummary>> {
    reads::item_summaries_by_uid(&state, &uids)
}

#[tauri::command]
pub(super) async fn items_at_paths(state: tauri::State<'_, AppState>, paths: Vec<PathBuf>) -> R<serde_json::Value> {
    reads::items_at_paths(&state, paths)
}

#[tauri::command]
pub(super) async fn asset_detail(state: tauri::State<'_, AppState>, id: i64) -> R<serde_json::Value> {
    reads::asset_detail(&state, id)
}

#[tauri::command]
pub(super) async fn assets_brief(state: tauri::State<'_, AppState>, ids: Vec<i64>) -> R<serde_json::Value> {
    reads::assets_brief(&state, &ids)
}

#[tauri::command]
pub(super) async fn sidebar(state: tauri::State<'_, AppState>, sent: Option<f64>) -> R<serde_json::Value> {
    reads::sidebar(&state, sent)
}

/// Asked for every second or faster: async, so its counts over a large library run beside the window's main thread, not on it.
#[tauri::command]
pub(super) async fn status(state: tauri::State<'_, AppState>) -> R<serde_json::Value> {
    Ok(reads::status(&state))
}

#[tauri::command]
pub(super) fn prioritize_thumbs(state: tauri::State<AppState>, ids: Vec<i64>) -> R<()> {
    reads::prioritize_thumbs(&state, &ids)
}

#[tauri::command]
pub(super) async fn contributions(state: tauri::State<'_, AppState>) -> R<serde_json::Value> {
    reads::contributions(&state, &crate::desktop::config::load_config().disabled_downloaders)
}

/// Small JSON files kept with the library: `actions`, `layout`, and `filter-sets`.
#[tauri::command]
pub(super) async fn library_json(state: tauri::State<'_, AppState>, name: String, set: Option<serde_json::Value>) -> R<serde_json::Value> {
    let empty = match name.as_str() {
        "actions" | "filter-sets" => serde_json::json!([]),
        "layout" => serde_json::Value::Null,
        other => return Err(format!("unknown library file {other}")),
    };
    reads::library_file(&state, &name, set, empty)
}

#[tauri::command]
pub(super) async fn list_cells(state: tauri::State<'_, AppState>, ids: Vec<i64>) -> R<serde_json::Value> {
    reads::list_cells(&state, ids)
}

#[tauri::command]
pub(super) async fn folder_covers(state: tauri::State<'_, AppState>, ids: Vec<i64>) -> R<serde_json::Value> {
    reads::folder_covers(&state, ids)
}

#[tauri::command]
pub(super) async fn root_dir_covers(state: tauri::State<'_, AppState>, root: i64, paths: Vec<String>) -> R<serde_json::Value> {
    reads::root_dir_covers(&state, root, paths)
}

#[tauri::command]
pub(super) async fn tag_group_items(state: tauri::State<'_, AppState>, id: i64) -> R<Vec<i64>> {
    reads::tag_group_items(&state, id)
}

#[tauri::command]
pub(super) async fn paths_of(state: tauri::State<'_, AppState>, ids: Vec<i64>) -> R<Vec<String>> {
    reads::paths_of(&state, &ids)
}

#[tauri::command]
pub(super) async fn selection_summary(state: tauri::State<'_, AppState>, ids: Vec<i64>, sent: Option<f64>) -> R<serde_json::Value> {
    reads::selection_summary(&state, &ids, sent)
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

#[tauri::command]
pub(super) async fn folder_items(state: tauri::State<'_, AppState>, id: i64) -> R<Vec<i64>> {
    reads::folder_items(&state, id)
}

/// Kept reading position, bookmarks and per-item view choices; shares the legacy `curio.reader` namespace so existing libraries keep their state.
#[tauri::command]
pub(super) async fn reader_state_get(state: tauri::State<'_, AppState>, id: i64) -> R<serde_json::Value> {
    reads::item_state(&state, "curio.reader", id)
}

/// Kept camera angle and up-axis choice for a 3D model; shares the legacy `curio.models` namespace so existing libraries keep their views.
#[tauri::command]
pub(super) async fn model_state_get(state: tauri::State<'_, AppState>, id: i64) -> R<serde_json::Value> {
    reads::item_state(&state, "curio.models", id)
}
