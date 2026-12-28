//! The app's own settings on this computer (`app.json`): the libraries it knows, where its data is, its installation id and the plugin folders.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use crate::core::api::{self, LibraryChange};
use crate::core::library::instance;
use crate::core::remote::network::Place;
use crate::core::system::logging;
use crate::core::model::*;
use crate::core::system::app_dirs::{config_dir, data_dir};
use crate::core::system::filesystem;

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct AppConfig {
    #[serde(default)]
    pub(crate) libraries: Vec<PathBuf>,
    #[serde(default)]
    pub(crate) current_library: Option<PathBuf>,
    #[serde(default)]
    pub(crate) plugin_dirs: Vec<PathBuf>,
    #[serde(default)]
    pub(crate) cache_dir: Option<PathBuf>,
    /// User-picked CSS file overlaid on the active theme (set only via `pick_theme_file`).
    #[serde(default)]
    pub(crate) theme_file: Option<PathBuf>,
    /// the theme file the window kept in its own settings before `theme_file` was taken over, once
    #[serde(default)]
    pub(crate) theme_file_adopted: bool,
    /// GPU acceleration of the web view (on by default; off adds --disable-gpu, needs restart)
    #[serde(default = "yes")]
    pub(crate) gpu: bool,
    /// The API for scripts and extensions (on by default; every call needs a token)
    #[serde(default = "yes")]
    pub(crate) api_enabled: bool,
    /// The same in the app for Android (off by default), which stays running for it with a notification
    #[serde(default)]
    pub(crate) api_on_phone: bool,
    #[serde(default, alias = "mcp_port")]
    pub(crate) api_port: Option<u16>,
    #[serde(default)]
    pub(crate) api_tokens: Vec<api::tokens::ApiToken>,
    /// MCP at the API's address (off by default)
    #[serde(default)]
    pub(crate) mcp_enabled: bool,
    /// MCP tools turned off in Settings
    #[serde(default)]
    pub(crate) mcp_disabled: Vec<String>,
    /// Downloader handlers switched off in the Downloads window (`"<plugin>/<id>"`)
    #[serde(default)]
    pub(crate) disabled_downloaders: Vec<String>,
    /// Maximum simultaneous active downloads (1 to 6; 3 unless set)
    #[serde(default)]
    pub(crate) max_concurrent_downloads: Option<usize>,
    /// fetch previews of web links (off by default: a scanned link file must not make requests by itself)
    #[serde(default)]
    pub(crate) link_previews: bool,
    /// identifies this computer's installation; made on first start
    #[serde(default)]
    pub(crate) installation_id: String,
    /// closing a library's window keeps it running in the tray (on by default)
    #[serde(default = "yes")]
    pub(crate) close_to_tray: bool,
    /// each library's own icon and colour in the library lists, by its folder
    #[serde(default)]
    pub(crate) library_looks: std::collections::BTreeMap<PathBuf, LibraryLook>,
    /// the order the person gave the library lists, where those of other computers stand among this one's
    #[serde(default)]
    pub(crate) library_order: Vec<PathBuf>,
    /// each library's id, learnt when it was last open, so API callers can name libraries that aren't open
    #[serde(default)]
    pub(crate) library_ids: std::collections::BTreeMap<PathBuf, String>,
    /// `curio://` links from the browser start Curio unless this is set (Settings › API)
    #[serde(default)]
    pub(crate) no_browser_start: bool,
    #[serde(flatten, default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    extra: std::collections::BTreeMap<String, serde_json::Value>,
    /// Known fields whose stored value didn't parse in this build, kept intact on save unless changed.
    #[serde(skip)]
    raw_fallbacks: std::collections::BTreeMap<String, serde_json::Value>,
    /// Token entries from a newer format that didn't parse, kept intact on save.
    #[serde(skip)]
    raw_tokens: Vec<serde_json::Value>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            libraries: Vec::new(),
            current_library: None,
            plugin_dirs: Vec::new(),
            cache_dir: None,
            theme_file: None,
            theme_file_adopted: false,
            gpu: true,
            api_enabled: true,
            api_on_phone: false,
            api_port: None,
            api_tokens: Vec::new(),
            mcp_enabled: false,
            mcp_disabled: Vec::new(),
            disabled_downloaders: Vec::new(),
            max_concurrent_downloads: None,
            link_previews: false,
            installation_id: String::new(),
            close_to_tray: true,
            library_looks: std::collections::BTreeMap::new(),
            library_order: Vec::new(),
            library_ids: std::collections::BTreeMap::new(),
            no_browser_start: false,
            extra: std::collections::BTreeMap::new(),
            raw_fallbacks: std::collections::BTreeMap::new(),
            raw_tokens: Vec::new(),
        }
    }
}

impl AppConfig {
    pub(crate) fn api_port(&self) -> u16 {
        self.api_port.unwrap_or(api::DEFAULT_PORT)
    }

    /// What the API reads of these settings.
    pub(crate) fn for_api(self) -> api::ApiConfig {
        let look = |p: &PathBuf| self.library_looks.get(p).cloned().unwrap_or_default();
        let libraries = self.libraries.iter().map(|p| api::KnownLibrary { path: p.clone(), id: self.library_ids.get(p).cloned(), icon: look(p).icon, color: look(p).color }).collect();
        api::ApiConfig { libraries, tokens: self.api_tokens, mcp_enabled: self.mcp_enabled, mcp_disabled: self.mcp_disabled, disabled_downloaders: self.disabled_downloaders, current: self.current_library }
    }

    /// Changes the library list; a library to rename or forget has to be let go by its process first.
    pub(crate) fn change_library(&mut self, change: LibraryChange) -> Result<PathBuf, String> {
        use LibraryChange as C;
        Ok(match change {
            C::Open(p) => p,
            C::Add { path, id } => {
                if !self.libraries.contains(&path) {
                    self.libraries.push(path.clone());
                }
                self.library_ids.insert(path.clone(), id);
                path
            }
            C::Rename(from, name) => {
                let to = instance::rename_library(&from, &name)?;
                if to == from {
                    return Ok(to);
                }
                self.library_moved(&from, &to);
                to
            }
            C::Forget(target) => {
                if instance::holder(&target).is_some() {
                    return Err("That library is open. Close its window first.".into());
                }
                self.libraries.retain(|p| p != &target);
                self.library_looks.remove(&target);
                self.library_order.retain(|p| p != &target);
                self.library_ids.remove(&target);
                if self.current_library.as_deref() == Some(target.as_path()) {
                    self.current_library = None;
                }
                target
            }
            C::Place(p, before) => {
                let Some(from) = self.libraries.iter().position(|x| x == &p) else { return Err("That library is not on the list".into()) };
                self.libraries.remove(from);
                let at = before.and_then(|b| self.libraries.iter().position(|x| x == &b)).unwrap_or(self.libraries.len());
                self.libraries.insert(at, p.clone());
                self.settle_order();
                p
            }
            C::Look { path, icon, color } => {
                let look = self.library_looks.entry(path.clone()).or_default();
                if let Some(i) = icon {
                    look.icon = Some(i).filter(|v| !v.is_empty());
                }
                if let Some(c) = color {
                    look.color = Some(c).filter(|v| !v.is_empty());
                }
                if look.icon.is_none() && look.color.is_none() {
                    self.library_looks.remove(&path);
                }
                path
            }
        })
    }

    /// The library that was in `from` is in `to` now, with its place on the list and its look.
    pub(crate) fn library_moved(&mut self, from: &Path, to: &Path) {
        for p in self.libraries.iter_mut().chain(self.library_order.iter_mut()).filter(|p| *p == from) {
            *p = to.to_path_buf();
        }
        if self.current_library.as_deref() == Some(from) {
            self.current_library = Some(to.to_path_buf());
        }
        if let Some(look) = self.library_looks.remove(from) {
            self.library_looks.insert(to.to_path_buf(), look);
        }
        if let Some(id) = self.library_ids.remove(from) {
            self.library_ids.insert(to.to_path_buf(), id);
        }
    }

    /// Puts the libraries of the lists, this computer's and others', in the order given.
    pub(crate) fn order_libraries(&mut self, order: Vec<PathBuf>) {
        self.library_order = order;
        let place = |p: &PathBuf| self.library_order.iter().position(|x| x == p).unwrap_or(usize::MAX);
        self.libraries.sort_by_key(place);
    }

    /// Curio before 1.5 orders and renames `libraries` alone, so that order counts: this computer's libraries take their places among the others' by it.
    fn settle_order(&mut self) {
        if self.libraries.is_empty() || self.library_order.is_empty() {
            return;
        }
        let is_here = |p: &PathBuf| Place::of(p).is_none();
        let mut gone = self.library_order.iter().filter(|p| is_here(p)).count().saturating_sub(self.libraries.len());
        self.library_order.retain(|p| {
            let drop = gone > 0 && is_here(p) && !self.libraries.contains(p);
            gone -= usize::from(drop);
            !drop
        });
        let mut own = self.libraries.iter();
        for place in self.library_order.iter_mut().filter(|p| is_here(p)) {
            if let Some(next) = own.next() {
                place.clone_from(next);
            }
        }
        self.library_order.extend(own.cloned());
    }

    /// The libraries on the list, in order, with their ids and looks: what `library.listChanged` is about.
    fn list(&self) -> String {
        let rows: Vec<serde_json::Value> = self.libraries.iter().map(|p| serde_json::json!([p, self.library_ids.get(p), self.library_looks.get(p).map(|l| (&l.icon, &l.color))])).collect();
        serde_json::to_string(&(rows, &self.library_order)).unwrap_or_default()
    }
}

/// The libraries windows list: this computer's and `others`, those of other computers (`remote::computers::listed`), in the order the person gave them. What isn't in it yet comes last.
pub(crate) fn listed(cfg: &AppConfig, current: Option<&Path>, others: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    let row = |p: &PathBuf| {
        let me = current == Some(p.as_path());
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
    };
    let mut list: Vec<serde_json::Value> = cfg.libraries.iter().map(row).chain(others).collect();
    list.sort_by_key(|l| cfg.library_order.iter().position(|p| l["path"].as_str().is_some_and(|x| Path::new(x) == p)).unwrap_or(usize::MAX));
    list
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub(crate) struct LibraryLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) color: Option<String>,
    #[serde(flatten, default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    extra: std::collections::BTreeMap<String, serde_json::Value>,
}

fn yes() -> bool {
    true
}

pub(crate) fn load_config() -> AppConfig {
    load_config_from(&config_dir())
}

fn load_config_from(dir: &Path) -> AppConfig {
    read_config(dir).unwrap_or_default()
}

/// The settings as saved; defaults when there are none yet or the file is damaged, an error when it is there and can't be read.
fn read_config(dir: &Path) -> std::io::Result<AppConfig> {
    let text = match filesystem::read_settings(&dir.join("app.json")) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut c = parse_config(&text).unwrap_or_default();
    if let Some(base) = crate::core::system::app_dirs::portable() {
        map_paths(&mut c, |p| crate::core::system::app_dirs::resolve(base, p));
    }
    c.settle_order();
    Ok(c)
}

/// Reads each known key on its own so one unparseable value falls back without discarding the rest or unknown keys.
fn parse_config(text: &str) -> Result<AppConfig, String> {
    let mut map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut c = AppConfig::default();
    fn take<T: serde::de::DeserializeOwned>(map: &mut serde_json::Map<String, serde_json::Value>, raw: &mut std::collections::BTreeMap<String, serde_json::Value>, key: &str, out: &mut T) {
        let Some(v) = map.remove(key) else { return };
        match serde_json::from_value(v.clone()) {
            Ok(parsed) => *out = parsed,
            Err(_) => {
                raw.insert(key.to_string(), v);
            }
        }
    }
    take(&mut map, &mut c.raw_fallbacks, "libraries", &mut c.libraries);
    take(&mut map, &mut c.raw_fallbacks, "current_library", &mut c.current_library);
    take(&mut map, &mut c.raw_fallbacks, "plugin_dirs", &mut c.plugin_dirs);
    take(&mut map, &mut c.raw_fallbacks, "cache_dir", &mut c.cache_dir);
    take(&mut map, &mut c.raw_fallbacks, "theme_file", &mut c.theme_file);
    take(&mut map, &mut c.raw_fallbacks, "theme_file_adopted", &mut c.theme_file_adopted);
    take(&mut map, &mut c.raw_fallbacks, "gpu", &mut c.gpu);
    take(&mut map, &mut c.raw_fallbacks, "api_enabled", &mut c.api_enabled);
    take(&mut map, &mut c.raw_fallbacks, "api_on_phone", &mut c.api_on_phone);
    if map.contains_key("api_port") {
        take(&mut map, &mut c.raw_fallbacks, "api_port", &mut c.api_port);
    } else if map.contains_key("mcp_port") {
        take(&mut map, &mut c.raw_fallbacks, "mcp_port", &mut c.api_port);
    }
    if let Some(v) = map.remove("api_tokens") {
        if let Some(arr) = v.as_array() {
            for item in arr {
                match serde_json::from_value::<crate::core::api::tokens::ApiToken>(item.clone()) {
                    Ok(t) => c.api_tokens.push(t),
                    Err(_) => c.raw_tokens.push(item.clone()),
                }
            }
        } else {
            c.raw_fallbacks.insert("api_tokens".to_string(), v);
        }
    }
    take(&mut map, &mut c.raw_fallbacks, "mcp_enabled", &mut c.mcp_enabled);
    take(&mut map, &mut c.raw_fallbacks, "mcp_disabled", &mut c.mcp_disabled);
    take(&mut map, &mut c.raw_fallbacks, "disabled_downloaders", &mut c.disabled_downloaders);
    take(&mut map, &mut c.raw_fallbacks, "max_concurrent_downloads", &mut c.max_concurrent_downloads);
    take(&mut map, &mut c.raw_fallbacks, "link_previews", &mut c.link_previews);
    take(&mut map, &mut c.raw_fallbacks, "installation_id", &mut c.installation_id);
    take(&mut map, &mut c.raw_fallbacks, "close_to_tray", &mut c.close_to_tray);
    take(&mut map, &mut c.raw_fallbacks, "library_looks", &mut c.library_looks);
    take(&mut map, &mut c.raw_fallbacks, "library_order", &mut c.library_order);
    take(&mut map, &mut c.raw_fallbacks, "library_ids", &mut c.library_ids);
    take(&mut map, &mut c.raw_fallbacks, "no_browser_start", &mut c.no_browser_start);
    c.extra = map.into_iter().collect();
    Ok(c)
}

fn serialize_config(c: &AppConfig) -> Result<String, serde_json::Error> {
    let mut map = match serde_json::to_value(c)? {
        serde_json::Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    if !c.raw_tokens.is_empty() {
        let arr = map.entry("api_tokens").or_insert_with(|| serde_json::Value::Array(Vec::new()));
        if let Some(list) = arr.as_array_mut() {
            list.extend(c.raw_tokens.iter().cloned());
        }
    }
    if !c.raw_fallbacks.is_empty() {
        if let Ok(serde_json::Value::Object(defaults)) = serde_json::to_value(AppConfig::default()) {
            for (k, raw_v) in &c.raw_fallbacks {
                if map.get(k) == defaults.get(k) {
                    map.insert(k.clone(), raw_v.clone());
                }
            }
        }
    }
    serde_json::to_string_pretty(&map)
}

/// Every path `app.json` holds.
fn map_paths(c: &mut AppConfig, f: impl Fn(&Path) -> PathBuf) {
    for p in c.libraries.iter_mut().chain(c.library_order.iter_mut()).chain(c.plugin_dirs.iter_mut()).chain(c.current_library.iter_mut()).chain(c.cache_dir.iter_mut()).chain(c.theme_file.iter_mut()) {
        *p = f(p);
    }
    c.library_looks = std::mem::take(&mut c.library_looks).into_iter().map(|(p, look)| (f(&p), look)).collect();
    c.library_ids = std::mem::take(&mut c.library_ids).into_iter().map(|(p, id)| (f(&p), id)).collect();
}

static CONFIG_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// How long a change waits for another window's before it is refused.
const CONFIG_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Windows are separate processes sharing `app.json`: the one that holds this lock file is the one changing it. Where the file system has no locks, each process keeps its own changes in order.
fn lock_config(dir: &Path) -> Result<Option<std::fs::File>, String> {
    filesystem::lock_for_change(&dir.join("app.json.lock"), CONFIG_WAIT).map_err(|_| "Settings not saved: another Curio window is still changing them".into())
}

/// Loads, changes and saves `app.json` with no other window changing it meanwhile. `f` mustn't call another window, which may be waiting to change it too.
pub(crate) fn update_config(f: impl FnOnce(&mut AppConfig)) -> Result<(), String> {
    try_update_config(|cfg| {
        f(cfg);
        Ok(((), true))
    })
}

/// Switches a downloader plugin, `<plugin>/<id>`, on or off for every library.
pub(crate) fn switch_downloader(key: String, on: bool) -> Result<(), String> {
    update_config(|cfg| {
        cfg.disabled_downloaders.retain(|k| *k != key);
        if !on {
            cfg.disabled_downloaders.push(key);
        }
    })
}

/// As `update_config`, saving only when `f` answers true beside its result.
pub(crate) fn try_update_config<T>(f: impl FnOnce(&mut AppConfig) -> Result<(T, bool), String>) -> Result<T, String> {
    let _g = CONFIG_LOCK.lock();
    let dir = config_dir();
    let _file = lock_config(&dir)?;
    let mut cfg = read_config(&dir).map_err(|e| format!("Settings not saved: {e}"))?;
    let (out, save) = f(&mut cfg)?;
    if save {
        save_config_in(&dir, &cfg).inspect_err(|e| logging::error(e))?;
    }
    Ok(out)
}

/// Changes the library list or the library last open, saved when they differ; answers whether the list does.
pub(crate) fn change_list<T>(f: impl FnOnce(&mut AppConfig) -> Result<T, String>) -> Result<(T, bool), String> {
    try_update_config(|cfg| {
        let (before, current) = (cfg.list(), cfg.current_library.clone());
        let out = f(cfg)?;
        let changed = cfg.list() != before;
        Ok(((out, changed), changed || cfg.current_library != current))
    })
}

/// The file is replaced whole, so a window reading it meanwhile sees the old or the new one. A file that can't be read back is set aside rather than overwritten.
fn save_config_in(dir: &Path, c: &AppConfig) -> Result<(), String> {
    let path = dir.join("app.json");
    let failed = |e: std::io::Error| format!("Settings not saved: {e}");
    match filesystem::read_settings(&path) {
        Ok(text) if serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&text).is_err() => {
            logging::error("app.json couldn't be read; it was kept as app.json.damaged");
            let _ = std::fs::rename(&path, dir.join("app.json.damaged"));
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed(e)),
        _ => {}
    }
    // a portable copy keeps paths on its own drive relative, so they still work under another drive letter
    let mut c = c.clone();
    if let Some(base) = crate::core::system::app_dirs::portable() {
        map_paths(&mut c, |p| crate::core::system::app_dirs::relative_to(base, p).map(PathBuf::from).unwrap_or_else(|| p.to_path_buf()));
    }
    let s = serialize_config(&c).map_err(|e| format!("Settings not saved: {e}"))?;
    let tmp = dir.join(format!("app.json.{}.{:016x}.tmp", std::process::id(), fastrand::u64(..)));
    std::fs::write(&tmp, s).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        failed(e)
    })
}

pub(crate) fn ensure_installation_id() -> String {
    let cfg = load_config();
    if !cfg.installation_id.is_empty() {
        return cfg.installation_id;
    }
    let made = new_uid();
    let saved = try_update_config(|cfg| {
        let fresh = cfg.installation_id.is_empty();
        if fresh {
            cfg.installation_id = made.clone();
        }
        Ok((cfg.installation_id.clone(), fresh))
    });
    saved.unwrap_or(made)
}

/// The settings without the plugin folders whose path no longer holds a plugin, which are dropped from `app.json` too.
pub(crate) fn load_config_pruned() -> AppConfig {
    let mut cfg = load_config();
    if prune_plugin_dirs(&mut cfg) {
        let _ = try_update_config(|c| Ok(((), prune_plugin_dirs(c))));
    }
    cfg
}

/// Drops plugin folder entries whose path no longer holds a plugin (moved, renamed or deleted); answers whether there were any.
pub(crate) fn prune_plugin_dirs(c: &mut AppConfig) -> bool {
    let before = c.plugin_dirs.len();
    c.plugin_dirs.retain(|d| has_plugin(d));
    c.plugin_dirs.len() != before
}

fn has_plugin(d: &Path) -> bool {
    if !d.is_dir() {
        return false;
    }
    if d.join("plugin.json").is_file() {
        return true;
    }
    std::fs::read_dir(d).ok().into_iter().flatten().flatten().any(|e| {
        let p = e.path();
        p.is_dir() && p.join("plugin.json").is_file()
    })
}

pub(crate) fn plugin_dirs(c: &AppConfig) -> Vec<PathBuf> {
    let mut v = c.plugin_dirs.clone();
    v.push(data_dir().join("plugins"));
    v
}
