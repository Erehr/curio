//! What the font viewer and the font thumbnails read of a font file (web/src/formats/FontView.vue, fontThumb.js), answered by `core::session::reads`.

use crate::core::session::reads;
use crate::desktop::AppState;
use crate::desktop::R;

#[tauri::command]
pub(super) async fn font_describe(state: tauri::State<'_, AppState>, id: i64, face: usize) -> R<serde_json::Value> {
    reads::font_describe(&state, id, face)
}

#[tauri::command]
pub(super) async fn font_glyph_names(state: tauri::State<'_, AppState>, id: i64, face: usize, chars: Vec<u32>) -> R<Vec<Option<String>>> {
    reads::font_glyph_names(&state, id, face, &chars)
}

/// One face of a collection or a dfont as a font file of its own, which the web view can load.
#[tauri::command]
pub(super) async fn font_face_bytes(state: tauri::State<'_, AppState>, id: i64, face: usize) -> R<tauri::ipc::Response> {
    Ok(tauri::ipc::Response::new(reads::font_face_bytes(&state, id, face)?))
}
