//! Video and sound: frames as thumbnails, codecs and the media engine, and subtitles, answered by `core::session::media`.

use crate::desktop::R;
use crate::desktop::AppState;
use std::path::Path;
use tauri::Manager;
use crate::core::session::media;

#[tauri::command]
pub(super) async fn clipboard_thumbnail(app: tauri::AppHandle, ids: Vec<i64>) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || media::clipboard_thumbnail(&app.state::<AppState>(), ids)).await.map_err(|e| e.to_string())?
}

/// A video's frame at a moment: as its thumbnail, on the clipboard, or saved beside it.
#[tauri::command]
pub(super) async fn video_frame_op(app: tauri::AppHandle, id: i64, time: f64, op: String) -> R<String> {
    tauri::async_runtime::spawn_blocking(move || media::video_frame(&app.state::<AppState>(), id, time, &op)).await.map_err(|e| e.to_string())?
}

/// What the window found this computer's player can read, by the names in `player.js`.
#[tauri::command]
pub(super) fn media_codecs_found(plays: Vec<String>) {
    crate::core::media::player::Player::new(plays).is_here();
}

/// Which FFmpeg reads video and sound: its path, none when it isn't found.
pub(super) fn media_engine_info() -> serde_json::Value {
    match crate::core::media::ffmpeg::ffmpeg().filter(|_| crate::core::media::engine() == crate::core::media::Engine::Ffmpeg) {
        Some(p) => serde_json::json!({ "engine": "ffmpeg", "path": p.display().to_string().replace(r"\\?\", "") }),
        None => serde_json::json!({ "engine": "off", "path": null }),
    }
}

#[tauri::command]
pub(super) async fn subtitle_load(state: tauri::State<'_, AppState>, id: i64, path: String) -> R<serde_json::Value> {
    media::subtitle_load(&state, id, Path::new(&path))
}
