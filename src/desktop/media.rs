//! Video and sound: frames as thumbnails, codecs and the media engine, the pages' thumbnail jobs and subtitles, answered by `core::session::media`.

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

/// What the window found this computer's player can read, by the names `mediaEngine.js` asks about.
#[tauri::command]
pub(super) fn media_codecs_found(plays: Vec<String>) {
    crate::core::media::ffmpeg::set_player_codecs(plays);
    media::clear_playable_cache();
}

/// Which FFmpeg reads video and sound: its path, none when it isn't found.
pub(super) fn media_engine_info() -> serde_json::Value {
    match crate::core::media::ffmpeg::ffmpeg().filter(|_| crate::core::media::engine() == crate::core::media::Engine::Ffmpeg) {
        Some(p) => serde_json::json!({ "engine": "ffmpeg", "path": p.display().to_string().replace(r"\\?\", "") }),
        None => serde_json::json!({ "engine": "off", "path": null }),
    }
}

/// Items whose thumbnails plugin pages make, while a window is open (see web/src/plugins/pageJobs.js).
#[tauri::command]
pub(super) async fn page_jobs(state: tauri::State<'_, AppState>, limit: i64, skip: Option<Vec<i64>>) -> R<Vec<serde_json::Value>> {
    media::page_jobs(&state, limit, &skip.unwrap_or_default())
}

/// A plugin page's thumbnail, or none: the system's thumbnailer then gets a try.
#[tauri::command]
pub(super) async fn page_job_done(app: tauri::AppHandle, id: i64, ver: Option<i64>, image: Option<String>, width: Option<i64>, height: Option<i64>) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || media::page_thumb_done(&app.state::<AppState>(), id, ver, image, width, height)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub(super) async fn subtitle_tracks(state: tauri::State<'_, AppState>, id: i64) -> R<Vec<serde_json::Value>> {
    media::subtitle_tracks(&state, id)
}

#[tauri::command]
pub(super) async fn subtitle_load(state: tauri::State<'_, AppState>, id: i64, path: String) -> R<serde_json::Value> {
    media::subtitle_load(&state, id, Path::new(&path))
}

#[tauri::command]
pub(super) async fn item_histogram(app: tauri::AppHandle, id: i64, raw_mode: Option<String>) -> R<tauri::ipc::Response> {
    let mode = crate::core::thumbs::raw::RawPreviewMode::parse(raw_mode.as_deref());
    let bytes = tauri::async_runtime::spawn_blocking(move || media::histogram(&app.state::<AppState>(), id, mode)).await.map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}
