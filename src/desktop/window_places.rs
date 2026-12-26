//! Where Curio's other windows were last. Each kind, such as Downloads, Settings or one window of a plugin, opens again in its place, at its size or maximized; the size a window is declared with is for its first time.
//! The main window's place is kept by `tauri-plugin-window-state`, which goes by labels, and these windows get a new one each time.

use crate::core::system::{app_dirs, logging};
use crate::desktop::system::material;
use crate::desktop::{background, AppState, R};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use tauri::Manager;

const FILE: &str = "windows.json";
/// A place is written once the window has been still for this long, so it is known even when Curio ends without closing it.
const STILL: Duration = Duration::from_millis(400);
/// How much of a window stays on the screen, in physical pixels.
const IN_REACH: i32 = 160;
/// How far a window opens from another in the same place.
const ASIDE: f64 = 28.0;

/// The window as it is when not maximized: its corner in physical pixels, which tell the monitors apart, and its size in logical ones, which look the same on each.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    x: i32,
    y: i32,
    width: f64,
    height: f64,
    #[serde(default)]
    maximized: bool,
}

/// An open window whose place is kept.
pub(super) struct Kept {
    kind: String,
    place: Option<Place>,
    moved: Instant,
    /// Whether a thread already waits for the window to be still.
    waiting: bool,
}

fn read() -> BTreeMap<String, Place> {
    std::fs::read_to_string(app_dirs::config_dir().join(FILE)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn write(kind: &str, place: Place) {
    static ONE: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
    let _one = ONE.lock();
    // read again each time, as other libraries' windows belong to other processes
    let mut all = read();
    all.insert(kind.to_string(), place);
    let path = app_dirs::config_dir().join(FILE);
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let done = serde_json::to_vec_pretty(&all).map_err(std::io::Error::from).and_then(|s| std::fs::write(&tmp, s)).and_then(|_| std::fs::rename(&tmp, &path));
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        logging::error(&format!("window place not saved: {e}"));
    }
}

/// Where the place falls on today's monitors, as `[x, y, width, height]` in physical pixels with the monitor. Nothing when the monitor it was on is gone.
fn on_screen(app: &tauri::AppHandle, place: &Place) -> Option<([i32; 4], tauri::Monitor)> {
    let monitors = app.available_monitors().ok()?;
    let size = |m: &tauri::Monitor| ((place.width * m.scale_factor()).round() as i32, (place.height * m.scale_factor()).round() as i32);
    let shared = |m: &tauri::Monitor| {
        let ((w, h), at, area) = (size(m), m.position(), m.size());
        let wide = (place.x + w).min(at.x + area.width as i32) - place.x.max(at.x);
        let high = (place.y + h).min(at.y + area.height as i32) - place.y.max(at.y);
        wide.max(0) as i64 * high.max(0) as i64
    };
    let areas: Vec<_> = monitors.iter().map(|m| *m.work_area()).collect();
    let m = monitors.into_iter().filter(|m| shared(m) > 0).max_by_key(shared)?;
    // a window may lie across monitors, but not be larger than all of them
    let across = areas.iter().map(|a| a.position.x + a.size.width as i32).max()? - areas.iter().map(|a| a.position.x).min()?;
    let down = areas.iter().map(|a| a.position.y + a.size.height as i32).max()? - areas.iter().map(|a| a.position.y).min()?;
    let (w, h) = size(&m);
    let (w, h) = (w.min(across), h.min(down));

    let (mut x, mut y) = (place.x, place.y);
    let taken: Vec<_> = app.windows().into_values().filter(|o| o.is_visible().unwrap_or(false)).filter_map(|o| o.outer_position().ok()).collect();
    let aside = (ASIDE * m.scale_factor()).round() as i32;
    while !place.maximized && taken.iter().any(|p| (p.x, p.y) == (x, y)) {
        x += aside;
        y += aside;
    }
    let area = *m.work_area();
    let x = x.min(area.position.x + area.size.width as i32 - IN_REACH).max(area.position.x - w + IN_REACH);
    let y = y.min(area.position.y + area.size.height as i32 - IN_REACH).max(area.position.y);
    Some(([x, y, w, h], m))
}

/// Builds a window hidden, for `reveal_window` to show, where the last of its `kind` was. The first opens at `width` by `height`.
pub(super) fn build<'a>(app: &tauri::AppHandle, kind: String, width: f64, height: f64, b: tauri::WebviewWindowBuilder<'a, tauri::Wry, tauri::AppHandle>) -> R<tauri::WebviewWindow> {
    let b = b.focused(!background()).always_on_bottom(background()).visible(false);
    let last = read().remove(&kind);
    let at = last.as_ref().and_then(|p| on_screen(app, p));
    let maximized = last.is_some_and(|p| p.maximized) && !background();
    let full = at.as_ref().filter(|_| cfg!(windows) && maximized).map(|(_, m)| {
        let (area, scale) = (m.work_area(), m.scale_factor());
        (area.position.to_logical::<f64>(scale), area.size.to_logical::<f64>(scale))
    });
    let b = match (&full, &last) {
        // drawn at its full size before it shows, and given its normal place as it does
        (Some((pos, size)), _) => b.position(pos.x, pos.y).inner_size(size.width, size.height),
        (None, Some(p)) => material::sized(b, app, p.width, p.height),
        (None, None) => material::sized(b, app, width, height),
    };
    let w = b.build().map_err(|e| e.to_string())?;
    let st = app.state::<AppState>();
    let place = if let (Some(_), Some((rect, _))) = (&full, &at) {
        crate::desktop::app_windows::open_maximized(&w, *rect);
        last
    } else {
        if let Some(([x, y, width, height], _)) = at {
            let _ = w.set_position(tauri::PhysicalPosition { x, y });
            let _ = w.set_size(tauri::PhysicalSize { width: width as u32, height: height as u32 });
        }
        let place = measured(&w.as_ref().window());
        if maximized {
            let _ = w.maximize();
        }
        place
    };
    st.window_places.lock().insert(w.label().to_string(), Kept { kind, place, moved: Instant::now(), waiting: false });
    Ok(w)
}

fn measured(w: &tauri::Window) -> Option<Place> {
    let (at, size, scale) = (w.outer_position().ok()?, w.inner_size().ok()?, w.scale_factor().ok()?);
    (size.width > 0 && size.height > 0).then(|| Place { x: at.x, y: at.y, width: size.width as f64 / scale, height: size.height as f64 / scale, maximized: false })
}

/// Keeps the window's place as it is now. Must be called without `window_places` held, since asking a window waits for the main thread.
pub(super) fn note(w: &tauri::Window) {
    let st = w.state::<AppState>();
    if !st.window_places.lock().contains_key(w.label()) || !w.is_visible().unwrap_or(false) || w.is_minimized().unwrap_or(true) || w.is_fullscreen().unwrap_or(true) {
        return;
    }
    // a Mac calls a window without its frame maximized whatever its size (tauri-apps/tauri#5812)
    let maximized = !cfg!(target_os = "macos") && w.is_maximized().unwrap_or(false);
    let normal = if maximized { None } else { measured(w) };
    let (kind, place) = {
        let mut all = st.window_places.lock();
        let Some(kept) = all.get_mut(w.label()) else { return };
        let Some(place) = normal.or_else(|| kept.place.map(|p| Place { maximized, ..p })) else { return };
        if kept.place.replace(place) == Some(place) {
            return;
        }
        (kept.kind.clone(), place)
    };
    write(&kind, place);
}

/// The window moved or changed its size.
pub(super) fn moved(w: &tauri::Window) {
    {
        let st = w.state::<AppState>();
        let mut all = st.window_places.lock();
        let Some(kept) = all.get_mut(w.label()) else { return };
        kept.moved = Instant::now();
        if std::mem::replace(&mut kept.waiting, true) {
            return;
        }
    }
    let w = w.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(STILL);
            let st = w.state::<AppState>();
            let mut all = st.window_places.lock();
            let Some(kept) = all.get_mut(w.label()) else { return };
            if kept.moved.elapsed() >= STILL {
                kept.waiting = false;
                break;
            }
        }
        note(&w);
    });
}

/// The window is gone.
pub(super) fn forget(app: &tauri::AppHandle, label: &str) {
    let st = app.state::<AppState>();
    st.window_places.lock().remove(label);
    st.normal_rects.lock().remove(label);
}
