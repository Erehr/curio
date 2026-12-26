//! The program's windows: the main, item and Settings windows, showing them behind others in a background run, and quitting.
//! A window is looked up and passed to commands as a `tauri::Window`: while a link's page shows in it too, Tauri has no `WebviewWindow` for it.

use crate::desktop::AppState;
use crate::desktop::background;
use crate::desktop::window_places;
use crate::desktop::R;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use tauri::{Emitter, Manager};
use crate::core::library::instance;
use crate::core::system::{logging, process};
use crate::core::model::*;
use crate::core::remote::network::Place;
use crate::desktop::process::HOLDING;
use crate::desktop::process::RELAUNCH_WAIT;
use crate::desktop::protocol::browser_args;
use crate::core::config::load_config;
use crate::desktop::libraries::library_title;
use crate::desktop::network::name_of;
use crate::desktop::settings::saved_look;

/// Settings is a window of its own; asking again brings it forward at the given page.
#[tauri::command]
pub(super) async fn open_prefs_window(app: tauri::AppHandle, tab: Option<String>) -> R<()> {
    show_prefs(&app, tab)
}

pub(crate) fn show_prefs(app: &tauri::AppHandle, tab: Option<String>) -> R<()> {
    let tab = tab.unwrap_or_else(|| "general".into());
    if let Some(w) = app.get_window(PREFS_WINDOW) {
        raise(&w);
        let _ = app.emit("prefs-tab", tab);
        return Ok(());
    }
    let url = format!("index.html?prefs={tab}");
    let b = crate::desktop::system::material::frame(own_data(tauri::WebviewWindowBuilder::new(app, PREFS_WINDOW, tauri::WebviewUrl::App(url.into()))))
        .title(crate::core::system::locale::text("window.settings", &[]))
        .additional_browser_args(&browser_args())
        .min_inner_size(640.0, 420.0)
        .resizable(true);
    let w = window_places::build(app, "settings".into(), PREFS_WIDTH, PREFS_HEIGHT, b)?;
    crate::desktop::system::material::apply(&w.as_ref().window(), saved_look());
    configure_webview(&w);
    reveal_fallback(&w);
    Ok(())
}

const PREFS_WINDOW: &str = "prefs";

const PREFS_WIDTH: f64 = 1080.0;

const PREFS_HEIGHT: f64 = 760.0;

/// The main window says what it shows, for the API's `view.changed` and viewer events.
#[tauri::command]
pub(super) async fn window_shown(window: tauri::Window, state: tauri::State<'_, AppState>, what: String, value: serde_json::Value) -> R<()> {
    if window.label() != "main" {
        return Ok(());
    }
    let Some(lib) = state.library_id() else { return Ok(()) };
    let w = state.me.lock().window.clone();
    match what.as_str() {
        "view" => {
            let mut data = value;
            data["window"] = serde_json::json!(w);
            state.hub.publish("view.changed", Some(&lib), data);
        }
        "viewer" => {
            let uid = |v: &serde_json::Value| -> R<Option<String>> {
                Ok(match v.as_i64() {
                    Some(i) => state.read(|db| db.uids(&[i]))?.into_iter().next().map(|n| n.1),
                    None => None,
                })
            };
            let shown = match uid(&value["id"])? {
                Some(id) => Some((id.clone(), uid(&value["file"])?.unwrap_or(id))),
                None => None,
            };
            let before = std::mem::replace(&mut *state.viewer_shown.lock(), shown.clone());
            match (shown, before) {
                (Some((id, file)), before) if before.as_ref() != Some(&(id.clone(), file.clone())) => state.hub.publish("viewer.opened", Some(&lib), serde_json::json!({"window": w, "id": id, "file": file})),
                (None, Some((id, _))) => state.hub.publish("viewer.closed", Some(&lib), serde_json::json!({"window": w, "id": id})),
                _ => {}
            }
        }
        _ => return Err(format!("unknown: {what}")),
    }
    Ok(())
}

/// Closing a window with a library open only hides it, while the setting is on or it is the last one and other devices use this computer's libraries.
pub(super) fn keeps_running(app: &tauri::AppHandle) -> bool {
    let st = app.state::<AppState>();
    st.at().is_some() && (load_config().close_to_tray || (crate::core::remote::sharing::load().on && other_holders(true).is_empty()))
}

/// The other processes of this app holding a library: with `windows`, only those with a window rather than background holders.
pub(super) fn other_holders(windows: bool) -> Vec<instance::Holder> {
    let cfg = load_config();
    let me = std::process::id();
    let mut libs = cfg.libraries;
    libs.extend(cfg.current_library);
    libs.extend(crate::desktop::network::folders());
    libs.dedup();
    libs.iter().filter_map(|l| instance::holder(l)).filter(|h| h.pid != me && h.port != 0 && !(windows && h.background)).collect()
}

/// Libraries open in some window of the app right now, with their names, in the order of the library list.
pub(crate) fn open_libraries(app: &tauri::AppHandle) -> Vec<(PathBuf, String)> {
    let mine = app.state::<AppState>().at();
    let cfg = load_config();
    let mut libs = cfg.libraries;
    libs.extend(cfg.current_library);
    libs.extend(crate::desktop::network::folders());
    libs.extend(mine.clone());
    let mut seen = std::collections::HashSet::new();
    libs.retain(|l| seen.insert(l.clone()));
    libs.into_iter().filter(|l| mine.as_deref() == Some(l.as_path()) || instance::holder(l).is_some_and(|h| h.port != 0 && !h.background)).map(|l| (l.clone(), name_of(&l))).collect()
}

/// Bring back the window of one library.
pub(crate) fn show_library(app: &tauri::AppHandle, lib: &Path) {
    if app.state::<AppState>().at().as_deref() == Some(lib) {
        if let Some(w) = app.get_window("main") {
            raise(&w);
        }
    } else if let Some(h) = instance::holder(lib) {
        let _ = instance::tell_quick(&h, "focus", &serde_json::json!({}));
    }
}

/// Bring back every window, hidden in the tray or not.
pub(crate) fn show_all(app: &tauri::AppHandle) {
    if let Some(w) = app.get_window("main") {
        raise(&w);
    }
    for h in other_holders(true) {
        let _ = instance::tell_quick(&h, "focus", &serde_json::json!({}));
    }
}

/// End every window of the app, then this one.
pub(crate) fn quit_all(app: &tauri::AppHandle) {
    let handles: Vec<_> = other_holders(false).into_iter().map(|h| std::thread::spawn(move || { let _ = instance::tell_quick(&h, "quit", &serde_json::json!({})); })).collect();
    for t in handles {
        let _ = t.join();
    }
    app.exit(0);
}

#[tauri::command]
pub(super) async fn quit_app(app: tauri::AppHandle) {
    quit_all(&app);
}

/// Start another window of the app, on a library or on the welcome page.
#[tauri::command]
pub(super) async fn new_window(path: Option<String>) -> R<()> {
    spawn_window(path)
}

pub(crate) fn spawn_window(path: Option<String>) -> R<()> {
    if let Some(p) = &path {
        if Place::of(Path::new(p)).is_none() && !instance::is_library(Path::new(p)) {
            return Err(format!("This library is no longer at {p}"));
        }
        if let Some(h) = instance::holder(Path::new(p)) {
            match instance::tell_quick(&h, "focus", &serde_json::json!({})) {
                Ok(_) => return Ok(()),
                // it was ending in the background; the new window takes the library
                Err(_) if h.background => instance::wait_gone(Path::new(p), h.pid, RELAUNCH_WAIT),
                Err(e) => return Err(e),
            }
        }
    }
    match &path {
        Some(p) => process::start_curio(&["--library".as_ref(), p.as_ref()]),
        None => process::start_curio(&["--welcome".as_ref()]),
    }
    .map_err(|e| format!("could not open another window: {e}"))
}

/// Open items in their own viewer window ("Open Item(s) in New Window").
#[tauri::command]
pub(super) async fn open_item_window(app: tauri::AppHandle, ids: Vec<i64>) -> R<()> {
    item_window(&app, &ids)
}

pub(super) fn item_window(app: &tauri::AppHandle, ids: &[i64]) -> R<()> {
    let state = app.state::<AppState>();
    let lib_id = state.library_id().unwrap_or_default();
    let by_id: std::collections::HashMap<i64, String> = state.read(|db| db.uids(ids))?.into_iter().collect();
    let uids: Vec<&str> = ids.iter().filter_map(|id| by_id.get(id).map(String::as_str)).collect();
    if uids.is_empty() {
        return Ok(());
    }
    open_item_page(app, if lib_id.is_empty() { format!("index.html?items={}", uids.join(",")) } else { format!("index.html?items={}&lib={lib_id}", uids.join(",")) })
}

pub(super) fn open_item_page(app: &tauri::AppHandle, url: String) -> R<()> {
    let b = crate::desktop::system::material::frame(own_data(tauri::WebviewWindowBuilder::new(app, format!("item{}", fastrand::u32(..)), tauri::WebviewUrl::App(url.into()))))
        .title("Curio")
        .additional_browser_args(&browser_args())
        .min_inner_size(320.0, 240.0);
    let w = window_places::build(app, "asset".into(), ITEM_WINDOW_WIDTH, ITEM_WINDOW_HEIGHT, b)?;
    crate::desktop::system::material::apply(&w.as_ref().window(), saved_look());
    configure_webview(&w);
    reveal_fallback(&w);
    Ok(())
}

/// Reveals a window once its page has painted its first frame, avoiding white/transparent and pre-restore size flashes.
#[tauri::command]
pub(super) fn reveal_window(window: tauri::Window) {
    if window.label() == "main" && !window.app_handle().state::<AppState>().main_reveal.swap(false, Ordering::Relaxed) {
        return;
    }
    if window.is_visible().unwrap_or(false) {
        return;
    }
    if background() {
        keep_behind(&window);
        return;
    }
    #[cfg(windows)]
    if window.is_maximized().unwrap_or(false) {
        let normal = window.app_handle().state::<AppState>().normal_rects.lock().remove(window.label());
        reveal_maximized_win(&window, normal);
        return;
    }
    let _ = window.show();
    let _ = window.set_focus();
}

/// Makes a hidden window open maximized, and go back to `normal` when it is restored: its corner and inner size in physical pixels.
pub(super) fn open_maximized(w: &tauri::WebviewWindow, [x, y, width, height]: [i32; 4]) {
    // a placement counts the unseen borders a window without its frame is resized by, which measure differently once it is maximized
    let (dx, dy) = match (w.outer_size(), w.inner_size()) {
        (Ok(o), Ok(i)) => (o.width.saturating_sub(i.width) as i32, o.height.saturating_sub(i.height) as i32),
        _ => (0, 0),
    };
    w.state::<AppState>().normal_rects.lock().insert(w.label().to_string(), [x, y, width + dx, height + dy]);
    let _ = w.maximize();
}

#[cfg(windows)]
fn reveal_maximized_win(window: &tauri::Window, normal: Option<[i32; 4]>) {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, SetWindowPlacement, SW_SHOWMAXIMIZED, WINDOWPLACEMENT};

    let w = window.clone();
    let _ = window.run_on_main_thread(move || {
        let hwnd = w.hwnd().ok().map(|h| h.0 as isize);
        if let Some(h) = hwnd {
            let on = BOOL::from(true);
            unsafe {
                let _ = DwmSetWindowAttribute(HWND(h as _), DWMWA_TRANSITIONS_FORCEDISABLED, &on as *const _ as _, size_of::<BOOL>() as u32);
            }
        }
        let _ = w.show();
        let _ = w.set_focus();
        if let (Some(h), Some([x, y, width, height])) = (hwnd, normal) {
            unsafe {
                let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                if GetWindowPlacement(HWND(h as _), &mut wp).is_ok() {
                    wp.rcNormalPosition = RECT { left: x, top: y, right: x + width, bottom: y + height };
                    wp.showCmd = SW_SHOWMAXIMIZED.0 as u32;
                    let _ = SetWindowPlacement(HWND(h as _), &wp);
                }
            }
        }
        if let Some(h) = hwnd {
            let w2 = w.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(120));
                let _ = w2.run_on_main_thread(move || unsafe {
                    let off = BOOL::from(false);
                    let _ = DwmSetWindowAttribute(HWND(h as _), DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const _ as _, size_of::<BOOL>() as u32);
                });
            });
        }
    });
}

/// Disables WebView2's form autofill and password autosave popups on Curio's own windows.
pub(super) fn configure_webview(w: &tauri::WebviewWindow) {
    #[cfg(windows)]
    let _ = w.with_webview(|pw| unsafe {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings4;
        use windows::core::Interface;
        if let Ok(s) = pw.controller().CoreWebView2().and_then(|c| c.Settings()).and_then(|s| s.cast::<ICoreWebView2Settings4>()) {
            let _ = s.SetIsGeneralAutofillEnabled(false);
            let _ = s.SetIsPasswordAutosaveEnabled(false);
        }
    });
    #[cfg(not(windows))]
    let _ = w;
}

/// Safety net so a secondary window built hidden still appears if its page fails before calling `reveal_window`.
pub(super) fn reveal_fallback(w: &tauri::WebviewWindow) {
    let w = w.as_ref().window();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(2500));
        if !w.is_visible().unwrap_or(true) {
            reveal_window(w);
        }
    });
}

const ITEM_WINDOW_WIDTH: f64 = 1100.0;

const ITEM_WINDOW_HEIGHT: f64 = 760.0;

// Hides YouTube's embed overlays (title, center pause button, watermark, More videos) in hover-preview frames only, leaving LinkView's full player untouched.
const YT_HOVER_SCRIPT: &str = r#"(() => {
  if (window === window.top || location.hostname !== 'www.youtube-nocookie.com' || location.hash !== '#curio-hover') return;
  const css = 'html, body { margin: 0 !important; padding: 0 !important; background: #000 !important; overflow: hidden !important; } body > :not(#player):not(:has(video)):not(script):not(style), #player > :not(.html5-video-player):not(:has(video)), .html5-video-player > :not(.html5-video-container) { display: none !important; }';
  try {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(css);
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  } catch {}
  const add = () => {
    const host = document.head || document.documentElement;
    if (!host || document.getElementById('curio-yt-hover')) return !!host;
    const s = document.createElement('style');
    s.id = 'curio-yt-hover';
    s.textContent = css;
    host.appendChild(s);
    return true;
  };
  if (!add()) {
    const mo = new MutationObserver(() => { if (add()) mo.disconnect(); });
    mo.observe(document, { childList: true, subtree: true });
  }
})();"#;

/// The library's window, brought forward even in a background run since the user asked for it, or made when this process is a background holder.
pub(crate) fn show_library_window(app: &tauri::AppHandle) {
    match app.get_window("main") {
        Some(w) => {
            #[cfg(windows)]
            if !w.is_visible().unwrap_or(false) && w.is_maximized().unwrap_or(false) {
                let normal = app.state::<AppState>().normal_rects.lock().remove("main");
                reveal_maximized_win(&w, normal);
                return;
            }
            let _ = w.show();
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
        None => {
            let _ = show_main(app);
        }
    }
}

/// The main window, made the first time a background holder's library is opened: from then on it is an ordinary window. Fails when the window can't be made or the holder is already ending.
pub(super) fn show_main(app: &tauri::AppHandle) -> R<()> {
    let _one = HOLDING.lock();
    if let Some(w) = app.get_window("main") {
        raise(&w);
        return Ok(());
    }
    let st = app.state::<AppState>();
    if st.ending.load(Ordering::Relaxed) {
        return Err("The library is closing in the background; try again shortly".into());
    }
    build_main_window(app, false, false).map_err(|e| format!("Couldn't open the window: {e}")).inspect_err(|e| logging::error(e))?;
    let me = {
        let mut me = st.me.lock();
        me.background = false;
        me.focused = now_ms();
        me.clone()
    };
    if let Some(lock) = st.instance.lock().as_ref() {
        lock.update(&me);
    }
    if let Some(p) = st.db_path.read().as_ref().and_then(|p| p.parent()) {
        let p = p.to_path_buf();
        let _ = crate::core::config::update_config(|cfg| cfg.current_library = Some(p));
    }
    crate::desktop::system::tray::start(app);
    Ok(())
}

#[cfg(windows)]
#[derive(serde::Deserialize)]
struct SavedMainState {
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    prev_x: i32,
    #[serde(default)]
    prev_y: i32,
    #[serde(default)]
    maximized: bool,
}

#[cfg(windows)]
fn saved_main_state() -> Option<SavedMainState> {
    let text = std::fs::read_to_string(crate::core::system::app_dirs::config_dir().join("window-state.json")).ok()?;
    let mut map: std::collections::HashMap<String, SavedMainState> = serde_json::from_str(&text).ok()?;
    map.remove("main")
}

#[cfg(windows)]
fn saved_maximized_monitor(app: &tauri::AppHandle, s: &SavedMainState) -> Option<tauri::Monitor> {
    let monitors = app.available_monitors().ok()?;
    let (px, py, pw, ph) = (s.prev_x, s.prev_y, s.width as i32, s.height as i32);
    monitors
        .into_iter()
        .find(|m| {
            let p = m.position();
            let sz = m.size();
            px < p.x + sz.width as i32 && px + pw > p.x && py < p.y + sz.height as i32 && py + ph > p.y
        })
        .or_else(|| app.primary_monitor().ok().flatten())
}

pub(super) fn build_main_window(app: &tauri::AppHandle, hidden: bool, on_main: bool) -> tauri::Result<tauri::WebviewWindow> {
    use tauri_plugin_window_state::WindowExt;

    let st = app.state::<AppState>();
    st.window_ready.store(false, Ordering::Relaxed);
    st.main_reveal.store(!hidden, Ordering::Relaxed);
    st.normal_rects.lock().remove("main");
    #[cfg(windows)]
    let mut normal = None;
    let title = st.at().as_deref().map(library_title).unwrap_or_else(|| "Curio".into());
    let base = crate::desktop::system::material::frame(own_data(tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::App(st.main_page().into())))).title(title).min_inner_size(720.0, 480.0).visible(false);
    #[cfg(windows)]
    let (mut b, pre_maximized) = if let Some(saved) = saved_main_state().filter(|s| s.maximized) {
        if let Some(m) = saved_maximized_monitor(app, &saved) {
            let scale = m.scale_factor();
            let wa = m.work_area();
            let pos = wa.position.to_logical::<f64>(scale);
            let sz = wa.size.to_logical::<f64>(scale);
            if saved.width > 0 && saved.height > 0 {
                // Keep the unmaximized rect inside the target work area so clicking Restore never puts the window off-screen.
                let nx = saved.prev_x.max(wa.position.x).min(wa.position.x + (wa.size.width as i32 - 200).max(0));
                let ny = saved.prev_y.max(wa.position.y).min(wa.position.y + (wa.size.height as i32 - 200).max(0));
                normal = Some([nx, ny, saved.width as i32, saved.height as i32]);
            }
            (base.position(pos.x, pos.y).inner_size(sz.width, sz.height), true)
        } else {
            (crate::desktop::system::material::sized(base, app, 1440.0, 900.0), false)
        }
    } else {
        (crate::desktop::system::material::sized(base, app, 1440.0, 900.0), false)
    };
    #[cfg(not(windows))]
    let (mut b, pre_maximized) = (crate::desktop::system::material::sized(base, app, 1440.0, 900.0), false);
    if background() {
        // stays behind whatever the user is working in
        b = b.focused(false).always_on_bottom(true);
    }
    b = b.additional_browser_args(&browser_args()).initialization_script_for_all_frames(YT_HOVER_SCRIPT);
    let w = b.build()?;
    #[cfg(windows)]
    match normal {
        Some(rect) => open_maximized(&w, rect),
        None if pre_maximized => drop(w.maximize()),
        None => {}
    }
    if !pre_maximized {
        if on_main {
            let _ = w.restore_state(crate::desktop::MAIN_WINDOW_FLAGS);
        } else {
            // tauri-plugin-window-state holds WindowStateCache across main-thread window queries, which deadlocks its on_window_event handler when called off the main thread
            let (tx, rx) = crossbeam_channel::bounded(1);
            let w2 = w.clone();
            if w.run_on_main_thread(move || {
                let _ = w2.restore_state(crate::desktop::MAIN_WINDOW_FLAGS);
                let _ = tx.send(());
            })
            .is_ok()
            {
                let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
            }
        }
    }
    crate::desktop::system::material::apply(&w.as_ref().window(), saved_look());
    configure_webview(&w);
    if !hidden {
        reveal_fallback(&w);
    }
    Ok(w)
}

/// Shows a background run's window under the others, where it stays while it opens; built hidden (`.visible(!background())`), since Windows puts a window Tauri shows on top, unfocused but over what the person is working in, and `always_on_bottom` doesn't undo that.
pub(super) fn keep_behind(w: &tauri::Window) {
    #[cfg(windows)]
    if background() {
        use windows::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW;
        push_down(w, SWP_SHOWWINDOW);
        // the web view's first frames can lift it again
        let w = w.clone();
        std::thread::spawn(move || {
            for _ in 0..8 {
                std::thread::sleep(std::time::Duration::from_millis(250));
                push_down(&w, Default::default());
            }
        });
    }
    #[cfg(not(windows))]
    if background() {
        let _ = w.show();
    }
}

#[cfg(windows)]
fn push_down(w: &tauri::Window, extra: windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS) {
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, HWND_BOTTOM, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE};
    if let Ok(h) = w.hwnd() {
        let _ = unsafe { SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | extra) };
    }
}

/// Bring a window to the front; a background run only shows a hidden one, as showing a shown window or restoring one also activates it on Windows.
pub(super) fn raise(w: &tauri::Window) {
    if background() {
        if !w.is_visible().unwrap_or(true) {
            keep_behind(w);
        }
        return;
    }
    let _ = w.show();
    let _ = w.unminimize();
    let _ = w.set_focus();
}

/// Builds, configures and reveals a secondary app window (tool window or plugin window), where the last of its `kind` was or at `width` by `height`.
pub(super) fn open_secondary_window(app: &tauri::AppHandle, label: String, kind: String, url: String, title: &str, width: f64, height: f64) -> R<()> {
    let b = crate::desktop::system::material::frame(own_data(tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::App(url.into()))))
        .title(title)
        .additional_browser_args(&browser_args())
        .min_inner_size(320.0, 240.0);
    let built = window_places::build(app, kind, width, height, b)?;
    crate::desktop::system::material::apply(&built.as_ref().window(), saved_look());
    configure_webview(&built);
    reveal_fallback(&built);
    Ok(())
}

/// In portable mode the web view keeps its storage in the portable folder too.
pub(super) fn own_data<'a, R: tauri::Runtime, M: tauri::Manager<R>>(b: tauri::WebviewWindowBuilder<'a, R, M>) -> tauri::WebviewWindowBuilder<'a, R, M> {
    match crate::core::system::app_dirs::webview_dir() {
        Some(d) => b.data_directory(d),
        None => b,
    }
}
