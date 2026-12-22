//! Opening, creating and listing libraries, and the window that shows each: its events forwarded to it.

use crate::desktop::AppConfig;
use crate::desktop::R;
use crate::desktop::AppState;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};
use crate::core::api;
use crate::core::library::instance;
use crate::core::library::{changes::Changed, LibEvent, Library};
use crate::core::model::*;
use crate::core::remote::network::{self, Place};
use crate::core::said::Said;
use crate::core::system::app_dirs::{config_dir, data_dir};
use crate::core::system::logging;
use crate::desktop::protocol::MEDIA_BASE;
use crate::desktop::config::plugin_dirs;
use crate::desktop::config::load_config_pruned;
use crate::desktop::config::load_config;
use crate::desktop::app_windows::other_holders;
use crate::desktop::viewer_page::close_viewer_page;

/// Reported to the window when a library was already open elsewhere and that window was raised.
pub(super) const OPEN_ELSEWHERE: &str = "This library is already open in another window.";

/// Closes secondary windows tied to the open library (popped-out item viewers, tools, plugin windows) and any embedded link viewer page in `main`.
fn close_library_windows(app: &tauri::AppHandle, state: &AppState) {
    state.tool_windows.lock().clear();
    state.plugin_windows.lock().clear();
    close_viewer_page(app, "main");
    for (label, w) in app.webview_windows() {
        if label.starts_with("item") || label.starts_with("tool") || label.starts_with("plugin") {
            let _ = w.close();
        }
    }
}

pub(super) fn library_title(path: &Path) -> String {
    let name = crate::desktop::network::name_of(path);
    if name.is_empty() {
        "Curio".into()
    } else {
        format!("{name} - Curio")
    }
}

pub(super) fn close_library_inner(app: &tauri::AppHandle, state: &AppState) {
    let _one = state.switching.lock();
    close_open_library(app, state);
}

/// Closes what is open, for a caller that holds `switching`.
pub(super) fn close_open_library(app: &tauri::AppHandle, state: &AppState) {
    *state.lib_gen.lock() += 1;
    close_library_windows(app, state);
    if let Some(old) = state.lib.lock().take() {
        old.shutdown();
    }
    state.feed.end();
    state.selection.lock().clear();
    *state.viewer_shown.lock() = None;
    *state.instance.lock() = None;
    state.pages.clear();
    state.frame_files.lock().clear();
    state.clear_folders();
    state.leave_network();
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_title("Curio");
    }
}

pub(super) fn open_library_inner(app: &tauri::AppHandle, state: &AppState, path: PathBuf, create: bool) -> R<()> {
    let _one = state.switching.lock();
    let already = state.db_path.read().as_ref().and_then(|p| p.parent().map(Path::to_path_buf));
    if already.as_deref() == Some(path.as_path()) && state.lib.lock().is_some() {
        return Ok(());
    }
    if create {
        std::fs::create_dir_all(&path).map_err(|e| format!("cannot create the library folder: {e}"))?;
    } else if !path.is_dir() {
        return Err(format!("This library is no longer at {}", path.display()));
    } else if !instance::is_library(&path) {
        return Err(format!("{} isn't a Curio library. To bring in a .library folder, use Import.", path.display()));
    }
    // one window per library
    let new_lock = {
        let me = {
            let mut me = state.me.lock();
            me.opened = now_ms();
            me.clone()
        };
        match instance::acquire(&path, &me)? {
            instance::Acquired::Mine(l) => Some(l),
            instance::Acquired::Elsewhere(_) if me.background => return Err("Another process holds this library".into()),
            // a background holder that isn't busy hands the library over; a busy one shows its window instead
            instance::Acquired::Elsewhere(Some(h)) if h.background => match instance::release(&path, true).then(|| instance::acquire(&path, &me)).transpose()? {
                Some(instance::Acquired::Mine(l)) => Some(l),
                _ => return Err(OPEN_ELSEWHERE.into()),
            },
            instance::Acquired::Elsewhere(h) => {
                if let Some(h) = h {
                    let _ = instance::tell_quick(&h, "focus", &serde_json::json!({}));
                }
                return Err(OPEN_ELSEWHERE.into());
            }
        }
    };
    // the new library opens before the old one closes, so a failure leaves the old one in use
    let cfg = load_config_pruned();
    let known_here = cfg.libraries.contains(&path) || cfg.library_ids.contains_key(&path);
    let background = state.me.lock().background;
    let lib = Library::open(&path, cfg.cache_dir.as_deref(), &plugin_dirs(&cfg), known_here, !background)?;
    let mut from = None;
    if let Some(old) = state.lib.lock().take() {
        from = Some(old.ctx.library_id.clone());
        close_library_windows(app, state);
        old.shutdown();
    }
    let from_network = state.leave_network();
    if from_network {
        close_library_windows(app, state);
    }
    state.feed.end();
    state.selection.lock().clear();
    *state.viewer_shown.lock() = None;
    *state.instance.lock() = new_lock;
    state.pages.clear();
    state.frame_files.lock().clear();
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_title(&library_title(&path));
    }
    state.set_folders(&lib);
    let rx = lib.subscribe();
    let gen = {
        let mut g = state.lib_gen.lock();
        *g += 1;
        *g
    };
    let id = lib.ctx.library_id.clone();
    if let Some(limit) = load_config().max_concurrent_downloads {
        crate::core::import::downloads::sync_concurrency(limit);
    }
    // downloads left unfinished go on
    lib.downloads(&crate::core::system::app_dirs::data_dir(), Some(state.hub.clone()));
    *state.lib.lock() = Some(lib);
    // a background holder leaves the list and the last library as they are
    {
        let (path, id) = (path.clone(), id.clone());
        // the library is open either way; what couldn't be saved is in the log
        let _ = change_list(app, move |cfg| {
            if !background && !cfg.libraries.contains(&path) {
                cfg.libraries.push(path.clone());
            }
            if !id.is_empty() && cfg.library_ids.get(&path) != Some(&id) {
                cfg.library_ids.insert(path.clone(), id);
            }
            if !background {
                cfg.current_library = Some(path);
            }
            Ok(())
        });
    }
    if !background {
        if let Err(e) = network::change(|n| {
            n.current = None;
            Ok(())
        }) {
            logging::warn(&e);
        }
        // a window that was on another computer's library has another page to go to
        if !from_network {
            let _ = app.emit("library-switched", path.to_string_lossy().to_string());
        }
    }
    if let Some(from) = from.filter(|_| !background) {
        let window = state.me.lock().window.clone();
        state.hub.publish("library.switched", Some(id.as_str()).filter(|i| !i.is_empty()), serde_json::json!({"window": window, "from": from, "to": id}));
    }
    let (app2, app3) = (app.clone(), app.clone());
    let root = path.clone();
    let hub = state.hub.clone();
    let db_path = state.db_path.read().clone();
    // read only while this library is the one open, so a switch can't name items from the next one
    let names = move |ids: &[AssetId]| app3.state::<AppState>().read(|db| if Some(&db.path) == db_path.as_ref() { db.uids(ids) } else { Ok(vec![]) }).unwrap_or_default();
    std::thread::Builder::new()
        .name("event-forward".into())
        .spawn(move || {
            let mut batch = ToWindow::default();
            api::events::relay(rx, hub, id, names, |ev| {
                if *app2.state::<AppState>().lib_gen.lock() != gen {
                    return false;
                }
                let Some(ev) = ev else {
                    batch.send_due(&app2);
                    return true;
                };
                match ev {
                    LibEvent::Changed(c) => {
                        tell_added(&app2, &root, c);
                        batch.changed(c);
                        batch.send_due(&app2);
                        return true;
                    }
                    LibEvent::ThumbReady(id) => {
                        batch.thumbs.push(*id);
                        batch.send_due(&app2);
                        return true;
                    }
                    _ => {}
                }
                let notice_target = |m: &Said| -> Option<&'static str> {
                    let prefs_notice = m.0.first().and_then(|p| p.id.as_deref()).is_some_and(|id| matches!(id.split('.').nth(1), Some("backup" | "maintenance" | "orphans")));
                    (prefs_notice && app2.get_webview_window("prefs").is_some()).then_some("prefs")
                };
                let payload = match ev {
                    LibEvent::Changed(_) | LibEvent::ThumbReady(_) => return true,
                    LibEvent::Progress(m) => serde_json::json!({"kind": "info", "text": m.text(), "said": m}),
                    LibEvent::Done(m) => serde_json::json!({"kind": "done", "text": m.text(), "said": m, "target": notice_target(m)}),
                    LibEvent::Warning(m) => serde_json::json!({"kind": "warn", "text": m.text(), "said": m}),
                    LibEvent::Error(m) => serde_json::json!({"kind": "error", "text": m.text(), "said": m, "target": notice_target(m)}),
                    // a location's scan starting or ending: its sidebar row shows it under way
                    LibEvent::Scan(n) if n.files == 0 || n.done.is_some() => serde_json::json!({"kind": "scan", "location": n.location, "done": n.done.is_some()}),
                    LibEvent::Scan(_) => return true,
                    LibEvent::Downloads => serde_json::json!({"kind": "downloads"}),
                    LibEvent::DownloadCancel(items) => serde_json::json!({"kind": "download-cancel", "items": items}),
                };
                // what waits goes first, so the window sees events in order
                batch.send(&app2);
                tell_windows(&app2, payload);
                true
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Tells every window on this library, here and on other devices, what happened in it.
pub(super) fn tell_windows(app: &tauri::AppHandle, event: serde_json::Value) {
    app.state::<AppState>().feed.tell(&event);
    let _ = app.emit("lib", event);
}

/// Thumbnails made and changes, for the window, sent together at most every `WINDOW_EVERY`: a large add makes thousands of them in a few seconds, and one event each kept the page busy handling and redrawing.
struct ToWindow {
    thumbs: Vec<AssetId>,
    ids: Vec<AssetId>,
    changed: bool,
    structure: bool,
    requery: bool,
    reshaped: bool,
    sent: Instant,
}

const WINDOW_EVERY: Duration = Duration::from_millis(100);

impl Default for ToWindow {
    fn default() -> Self {
        ToWindow { thumbs: vec![], ids: vec![], changed: false, structure: false, requery: false, reshaped: false, sent: Instant::now().checked_sub(WINDOW_EVERY).unwrap_or_else(Instant::now) }
    }
}

impl ToWindow {
    fn changed(&mut self, c: &Changed) {
        self.changed = true;
        self.ids.extend(c.all_ids());
        self.structure |= c.sidebar();
        self.requery |= c.requery;
        self.reshaped |= c.reshaped;
    }

    /// Sends what waits once `WINDOW_EVERY` has passed since the last send: the first after a quiet spell goes at once.
    fn send_due(&mut self, app: &tauri::AppHandle) {
        if self.sent.elapsed() >= WINDOW_EVERY {
            self.send(app);
        }
    }

    fn send(&mut self, app: &tauri::AppHandle) {
        if self.thumbs.is_empty() && !self.changed {
            return;
        }
        if !self.thumbs.is_empty() {
            tell_windows(app, serde_json::json!({"kind": "thumbs", "ids": std::mem::take(&mut self.thumbs)}));
        }
        if self.changed {
            self.ids.sort_unstable();
            self.ids.dedup();
            tell_windows(app, serde_json::json!({"kind": "changed", "ids": std::mem::take(&mut self.ids), "structure": self.structure, "requery": self.requery, "reshaped": self.reshaped}));
            (self.changed, self.structure, self.requery, self.reshaped) = (false, false, false, false);
        }
        self.sent = Instant::now();
    }
}

/// A notice of what was just added by a drop on the window, over the API or by Auto-Import; a scan, a copy, a restore and provisional mid-import batches add nothing new to tell of.
fn tell_added(app: &tauri::AppHandle, root: &Path, c: &Changed) {
    if c.provisional || c.added.is_empty() || !matches!(c.how, "window" | "api" | "autoImport") {
        return;
    }
    let first = c.added[0];
    let read = app.state::<AppState>().read(|db| {
        let uids = db.uids(&c.added)?;
        let name = db.asset(first)?.map(|a| a.name);
        let folders = db.assets_folders(&c.added)?;
        let common = folders.get(&first).and_then(|fs| fs.first()).filter(|f| c.added.iter().all(|id| folders.get(id).is_some_and(|list| list.iter().any(|x| x.id == f.id))));
        Ok((uids, name, common.map(|f| (f.id, f.name.clone()))))
    });
    let Ok((items, name, folder)) = read else { return };
    if items.is_empty() {
        return;
    }
    let (folder_id, folder) = folder.unzip();
    crate::desktop::system::notifications::added(app, crate::core::import::notices::Notice { kind: crate::core::import::notices::Kind::Added, library: root.to_path_buf(), items: items.into_iter().map(|i| i.1).collect(), names: name.into_iter().collect(), folder, folder_id, errors: vec![], of: None, again: vec![] });
}

/// The libraries on the list, in order, with their ids and looks: what `library.listChanged` is about.
fn list_of(c: &AppConfig) -> String {
    let rows: Vec<serde_json::Value> = c.libraries.iter().map(|p| serde_json::json!([p, c.library_ids.get(p), c.library_looks.get(p).map(|l| (&l.icon, &l.color))])).collect();
    serde_json::to_string(&rows).unwrap_or_default()
}

/// The one way the library list changes: saved, and every window told when it did.
pub(super) fn change_list<T>(app: &tauri::AppHandle, f: impl FnOnce(&mut AppConfig) -> R<T>) -> R<T> {
    let (out, changed) = crate::desktop::config::try_update_config(|cfg| {
        let before = list_of(cfg);
        let current = cfg.current_library.clone();
        let out = f(cfg)?;
        let changed = list_of(cfg) != before;
        Ok(((out, changed), changed || cfg.current_library != current))
    })?;
    if changed {
        announce(app, "library.listChanged");
    }
    Ok(out)
}

/// Tells this process's windows, and the other windows of the app, that something they show changed.
pub(super) fn announce(app: &tauri::AppHandle, name: &'static str) {
    let _ = app.emit("event", serde_json::json!({ "name": name }));
    std::thread::spawn(move || {
        for h in other_holders(true) {
            let _ = instance::tell_quick(&h, "event", &serde_json::json!({ "name": name }));
        }
    });
}

#[tauri::command]
pub(super) async fn startup(state: tauri::State<'_, AppState>) -> R<serde_json::Value> {
    let cfg = load_config();
    Ok(serde_json::json!({
        "frameSeconds": crate::core::consts::PLAYER_FRAME_SECONDS,
        "ratioTolerance": crate::core::consts::RATIO_TOLERANCE,
        "safeMode": state.opts.safe_mode,
        "libraries": cfg.libraries,
        "current": state.db_path.read().as_ref().and_then(|p| p.parent()).map(|p| p.to_path_buf()),
        "libraryId": state.library_id(),
        "libGen": *state.lib_gen.lock(),
        "problems": state.lib.lock().as_ref().map(|l| l.problems.clone()).unwrap_or_default(),
        "warnings": state.lib.lock().as_ref().map(|l| l.warnings.clone()).unwrap_or_default().into_iter().chain(crate::core::system::app_dirs::problem().map(str::to_string)).collect::<Vec<_>>(),
        "platform": std::env::consts::OS,
        "mediaBase": MEDIA_BASE.get(),
        // a build between releases shows its commit after the version
        "version": if env!("CURIO_BUILD").is_empty() { env!("CURIO_VERSION").to_string() } else { format!("{}+{}", env!("CURIO_VERSION"), env!("CURIO_BUILD")) },
        "configDir": config_dir(),
        "portable": crate::core::system::app_dirs::portable().is_some(),
        "materials": crate::desktop::system::material::materials(),
    }))
}

/// Releases deferred startup reconciliation once the window paints its first browse response for this library generation.
#[tauri::command]
pub(super) fn startup_painted(state: tauri::State<AppState>, gen: Option<u64>) {
    if let Some(g) = gen {
        if *state.lib_gen.lock() != g {
            return;
        }
    }
    if let Some(l) = state.lib.lock().as_ref() {
        l.release_startup();
    }
}

/// The language a window shows, and the system's, which an empty setting follows.
#[tauri::command]
pub(super) async fn language() -> serde_json::Value {
    serde_json::json!({ "current": crate::desktop::locale::current(), "system": crate::desktop::locale::system() })
}

/// Shows this library in the window. Answers the page the window has to go to for it, when it isn't the one it has.
#[tauri::command]
pub(super) async fn open_library(app: tauri::AppHandle, state: tauri::State<'_, AppState>, path: String) -> Result<Option<String>, api::ApiError> {
    let p = PathBuf::from(&path);
    let from_network = state.network.lock().is_some();
    if let Some(place) = Place::of(&p) {
        crate::desktop::network::open(&app, place, true).await?;
        return Ok(Some(state.main_page()));
    }
    if let Some(said) = crate::core::db::Db::floor_refusal(&p.join("library.db")) {
        return Err(api::ApiError::said("failed", said));
    }
    open_library_inner(&app, &state, p, false)?;
    Ok(from_network.then(|| "/".to_string()))
}

#[tauri::command]
pub(super) async fn new_library(app: tauri::AppHandle, state: tauri::State<'_, AppState>, name: String, choose: bool) -> Result<Option<String>, api::ApiError> {
    let folder = format!("{}{}", crate::core::import::sanitize_name(name.trim()), instance::LIBRARY_SUFFIX);
    let base = if choose {
        let title = crate::desktop::locale::text("dialog.libraryFolder", &[("folder", &folder)]);
        let picked = tauri::async_runtime::spawn_blocking(move || rfd::FileDialog::new().set_title(title).pick_folder()).await.map_err(|e| api::ApiError::from(e.to_string()))?;
        match picked {
            Some(d) => d,
            None => return Ok(None),
        }
    } else {
        data_dir().join("Libraries")
    };
    let p = base.join(&folder);
    if choose && p.exists() {
        let said = Said::new("errors.library.existsAt", serde_json::json!({"path": p.display().to_string()}), format!("{} already exists. Choose another name, or use Open library folder.", p.display()));
        return Err(api::ApiError::said("failed", said));
    }
    open_library_inner(&app, &state, p.clone(), true)?;
    Ok(Some(p.to_string_lossy().to_string()))
}

#[tauri::command]
pub(super) async fn open_library_dialog(app: tauri::AppHandle, state: tauri::State<'_, AppState>) -> Result<bool, api::ApiError> {
    let picked = tauri::async_runtime::spawn_blocking(|| rfd::FileDialog::new().set_title(crate::desktop::locale::text("dialog.openLibrary", &[])).pick_folder()).await.map_err(|e| api::ApiError::from(e.to_string()))?;
    match picked {
        Some(d) => {
            if let Some(said) = crate::core::db::Db::floor_refusal(&d.join("library.db")) {
                return Err(api::ApiError::said("failed", said));
            }
            open_library_inner(&app, &state, d, false).map_err(api::ApiError::from)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// The libraries this computer knows, its own and those of other computers, and which of them another window has open.
#[tauri::command]
pub(super) async fn library_list(app: tauri::AppHandle, state: tauri::State<'_, AppState>) -> R<serde_json::Value> {
    crate::desktop::network::keep_current(&app);
    let cfg = load_config();
    let current = state.at();
    let mut list: Vec<serde_json::Value> = cfg
        .libraries
        .iter()
        .map(|p| {
            let me = current.as_deref() == Some(p.as_path());
            let look = cfg.library_looks.get(p).cloned().unwrap_or_default();
            serde_json::json!({
                "path": p,
                "id": cfg.library_ids.get(p),
                "name": instance::library_name(p),
                "icon": look.icon,
                "color": look.color,
                "current": me,
                "openElsewhere": !me && instance::holder(p).is_some_and(|h| !h.background),
                "exists": instance::is_library(p),
            })
        })
        .collect();
    list.extend(crate::desktop::network::listed(current.as_deref()));
    Ok(serde_json::json!(list))
}
