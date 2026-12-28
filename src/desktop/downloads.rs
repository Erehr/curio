//! Switching downloader plugins on and off. The rest of downloads is shared with other front ends (`core::session::calls` and `owner`).

use crate::core::config::switch_downloader;
use crate::desktop::libraries::tell_windows;
use crate::desktop::R;

#[tauri::command]
pub(super) async fn downloader_toggle(app: tauri::AppHandle, key: String, enabled: bool) -> R<()> {
    switch_downloader(key, enabled)?;
    tell_windows(&app, serde_json::json!({"kind": "downloaders"}));
    Ok(())
}
