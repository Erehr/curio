//! The window's settings and their sync between windows, the app's config as the window reads it, system fonts and auto-import.

use crate::desktop::AppState;
use crate::desktop::R;
use parking_lot::Mutex;
use tauri::Emitter;
use crate::core::api;
use crate::core::library::{changes::Changed, changes::Parts};
use crate::core::system::app_dirs::config_dir;
use crate::core::system::filesystem;
use crate::desktop::api_host::token_json;
use crate::desktop::api_host::claim_api_port;
use crate::core::config::load_config;
use crate::desktop::media::media_engine_info;

/// The window settings as this process last read or wrote them; another library's process may have saved others since.
static UI_SEEN: Mutex<Option<String>> = Mutex::new(None);
const WAIT: std::time::Duration = std::time::Duration::from_secs(10);

#[tauri::command]
pub(super) async fn ui_settings_load() -> Option<String> {
    let mut seen = UI_SEEN.lock();
    let text = read_ui_settings();
    // a window opened later doesn't mark another library's save as seen before the others take it
    if seen.is_none() {
        *seen = text.clone();
    }
    text
}

/// The window settings when another process saved them since this one last read or wrote them, with the ones it had then, so a window can take only what changed.
#[tauri::command]
pub(super) async fn ui_settings_changed() -> R<Option<serde_json::Value>> {
    Ok(saved_elsewhere(&mut UI_SEEN.lock()))
}

fn saved_elsewhere(seen: &mut Option<String>) -> Option<serde_json::Value> {
    let text = read_ui_settings()?;
    if seen.as_deref() == Some(text.as_str()) {
        return None;
    }
    let base = seen.replace(text.clone());
    Some(serde_json::json!({ "text": text, "base": base }))
}

pub(crate) fn read_ui_settings() -> Option<String> {
    std::fs::read_to_string(config_dir().join("ui-settings.json")).ok()
}

/// Earlier versions kept the theme file's path in the window's own settings; it is taken over once, as the app starts and before any window could change those, since only a file dialog sets it now.
pub(super) fn adopt_window_theme_file() {
    let _ = crate::core::config::try_update_config(|cfg| {
        if cfg.theme_file_adopted {
            return Ok(((), false));
        }
        cfg.theme_file_adopted = true;
        if cfg.theme_file.is_none() {
            let ui: serde_json::Value = read_ui_settings().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
            cfg.theme_file = ui["themeFile"].as_str().filter(|p| !p.is_empty()).map(std::path::PathBuf::from).filter(|p| p.is_file());
        }
        Ok(((), true))
    });
}

/// Saves the window settings, unless another process saved others meanwhile: those come back as from `ui_settings_changed`, for the window to put its own changes on top and save again.
#[tauri::command]
pub(super) async fn ui_settings_save(json: String) -> R<Option<serde_json::Value>> {
    let mut seen = UI_SEEN.lock();
    let dir = config_dir();
    // two processes saving at the same moment would both find nothing new, and one would write over the other
    let _one = filesystem::lock_for_change(&dir.join("ui-settings.json.lock"), WAIT).map_err(|_| "Settings not saved: another Curio window is still changing them")?;
    if let Some(others) = saved_elsewhere(&mut seen) {
        return Ok(Some(others));
    }
    filesystem::write_whole(&dir.join("ui-settings.json"), json.as_bytes()).map_err(|e| e.to_string())?;
    *seen = Some(json);
    Ok(None)
}

/// The window material saved in the UI settings, so a new window starts with it instead of waiting for its page.
pub(super) fn saved_look() -> crate::desktop::system::material::Look {
    let ui: serde_json::Value = read_ui_settings().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let mut look: crate::desktop::system::material::Look = serde_json::from_value(serde_json::json!({
        "material": ui["windowMaterial"],
    }))
    .unwrap_or_default();
    look.dark = match ui["themeMode"].as_str() {
        Some("dark") => Some(true),
        Some("light") => Some(false),
        _ => None,
    };
    look
}

/// The calling window's material and tint, set from its page whenever the settings or theme change.
#[tauri::command]
pub(super) fn window_look(window: tauri::Window, look: crate::desktop::system::material::Look) {
    crate::desktop::system::material::apply(&window, look)
}

/// One window's settings changed: keep them and tell the others (Settings has its own window).
#[tauri::command]
pub(super) fn ui_sync(app: tauri::AppHandle, from: String, json: String) -> R<()> {
    let _ = app.emit("ui-sync", serde_json::json!({ "from": from, "json": json }));
    Ok(())
}

#[tauri::command]
pub(super) async fn app_config(app: tauri::AppHandle, state: tauri::State<'_, AppState>, set: Option<serde_json::Value>) -> R<serde_json::Value> {
    let cfg = if let Some(v) = set {
        if let Some(on) = v["autostart"].as_bool() {
            crate::desktop::system::autostart::set(on)?;
        }
        let browser_start = if let Some(on) = v["browserStart"].as_bool() {
            crate::desktop::system::scheme::set(on)?;
            Some(on)
        } else {
            None
        };
        let mut link_previews_turned_on = false;
        let cfg = crate::core::config::try_update_config(|cfg| {
            if let Some(g) = v["gpu"].as_bool() {
                cfg.gpu = g;
            }
            if let Some(t) = v["closeToTray"].as_bool() {
                cfg.close_to_tray = t;
            }
            if let Some(on) = browser_start {
                cfg.no_browser_start = !on;
            }
            if let Some(list) = v["mcpDisabled"].as_array() {
                cfg.mcp_disabled = list.iter().filter_map(|x| x.as_str().map(String::from)).collect();
            }
            if let Some(on) = v["mcpEnabled"].as_bool() {
                cfg.mcp_enabled = on;
            }
            if let Some(on) = v["apiEnabled"].as_bool() {
                cfg.api_enabled = on;
            }
            if let Some(p) = v["apiPort"].as_u64() {
                cfg.api_port = Some(p.clamp(1024, 65535) as u16);
            }
            if let Some(on) = v["linkPreviews"].as_bool() {
                cfg.link_previews = on;
                crate::core::thumbs::links::set_link_previews(on);
                link_previews_turned_on = on;
            }
            Ok((cfg.clone(), true))
        })?;
        if link_previews_turned_on {
            let _ = state.with_lib(|lib| {
                lib.job(|db, _| {
                    db.conn.execute("UPDATE assets SET thumb_state = 0, thumb_ver = thumb_ver + 1 WHERE ext IN ('url', 'webloc', 'website') AND thumb_state = 2", []).map_err(|e| e.to_string())?;
                    Ok(Changed::parts(Parts::SIDEBAR))
                });
                lib.kick_thumbs();
                Ok(())
            });
        }
        claim_api_port(&app, &cfg);
        cfg
    } else {
        load_config()
    };
    let port = cfg.api_port();
    Ok(serde_json::json!({
        "gpu": cfg.gpu, "closeToTray": cfg.close_to_tray, "autostart": crate::desktop::system::autostart::enabled(), "portable": crate::core::system::app_dirs::portable().is_some(), "linkPreviews": cfg.link_previews,
        "browserStart": !cfg.no_browser_start, "browserStartAllowed": crate::desktop::system::scheme::allowed(),
        "apiEnabled": cfg.api_enabled, "apiPort": port, "apiUrl": format!("http://127.0.0.1:{port}{}", api::http::PREFIX),
        "apiServing": state.api.lock().as_ref().is_some_and(|s| s.port == port),
        "apiPermissions": api::Perm::FOR_TOKENS.iter().map(|p| p.name()).collect::<Vec<_>>(),
        "apiTokens": cfg.api_tokens.iter().map(token_json).collect::<Vec<_>>(),
        "mcpEnabled": cfg.mcp_enabled, "mcpTools": api::mcp::tool_names(), "mcpDisabled": cfg.mcp_disabled, "mcpUrl": format!("http://127.0.0.1:{port}/mcp"),
        "mediaEngine": media_engine_info(),
    }))
}
