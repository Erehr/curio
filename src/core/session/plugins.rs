//! Settings › Plugins of a library's own window, on a computer or a phone: the plugins as it lists them, and what it does with them (`owner`). A computer links a plugin's folder where it is, and a ZIP file is unpacked (`plugin_zip`).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::core::config::{load_config, load_config_pruned, plugin_dirs, prune_plugin_dirs, try_update_config, AppConfig};
use crate::core::formats;
use crate::core::library::changes::Changed;
use crate::core::media::{engine, ffmpeg, Engine};
use crate::core::metadata::extract::{AUDIO_OWNER, VIDEO_OWNER};
use crate::core::metadata::readers::Mode;
use crate::core::plugins::contributions::plugin_types;
use crate::core::plugins::loading::WAITING_APPROVAL;
use crate::core::plugins::manifest::{Plugin, Source};
use crate::core::plugins::{always_on, pages};
use crate::core::session::calls::Front;
use crate::core::session::Session;
use crate::core::system::{app_dirs, filesystem, phone};

type R<T> = Result<T, String>;

fn is_linked_external(dir: &Path, cfg: &AppConfig) -> bool {
    if dir.as_os_str().is_empty() {
        return false;
    }
    let target = filesystem::canonical(dir);
    let parent = dir.parent().map(filesystem::canonical);
    cfg.plugin_dirs.iter().any(|entry| {
        let ce = filesystem::canonical(entry);
        ce == target || (!entry.join("plugin.json").is_file() && parent.as_deref() == Some(ce.as_path()))
    })
}

/// Removes `dir` from `cfg.plugin_dirs`, expanding any legacy parent folder entry into its remaining sibling plugin folders.
fn unlink_plugin_dir(dir: &Path, cfg: &mut AppConfig) -> bool {
    let target = filesystem::canonical(dir);
    let parent = dir.parent().map(filesystem::canonical);
    let mut next: Vec<PathBuf> = Vec::with_capacity(cfg.plugin_dirs.len());
    let mut changed = false;
    for entry in &cfg.plugin_dirs {
        let ce = filesystem::canonical(entry);
        if ce == target {
            changed = true;
            continue;
        }
        if !entry.join("plugin.json").is_file() && parent.as_deref() == Some(ce.as_path()) {
            changed = true;
            if let Ok(rd) = std::fs::read_dir(entry) {
                for sub in rd.flatten() {
                    let p = sub.path();
                    if p.is_dir() && p.join("plugin.json").is_file() {
                        let cp = filesystem::canonical(&p);
                        if cp != target && !next.iter().any(|x| filesystem::canonical(x) == cp) {
                            next.push(p);
                        }
                    }
                }
            }
            continue;
        }
        if !next.iter().any(|x| filesystem::canonical(x) == ce) {
            next.push(entry.clone());
        }
    }
    if changed {
        cfg.plugin_dirs = next;
    }
    changed
}

/// The picture beside a built-in plugin in the list.
fn plugin_icon(id: &str) -> &'static str {
    formats::FAMILIES.iter().find(|f| formats::plugin_id(f) == id).map_or("puzzle", |f| f.icon)
}

/// What a plugin's details say beyond its manifest: for video and sound, which FFmpeg reads them. A phone reads them itself.
fn plugin_detail(id: &str) -> Option<String> {
    if (id != VIDEO_OWNER && id != AUDIO_OWNER) || phone::is_phone() {
        return None;
    }
    Some(match ffmpeg::ffmpeg().filter(|_| engine() == Engine::Ffmpeg) {
        Some(p) => format!("Uses FFmpeg at {}.", p.display().to_string().replace(r"\\?\", "")),
        None => ffmpeg::missing_message(),
    })
}

/// The folder of the plugins every library has, where those from a ZIP file are unpacked.
pub(crate) fn unpacked() -> PathBuf {
    app_dirs::data_dir().join("plugins")
}

/// Whether the plugin in `dir` is the app's own copy, deleted with the plugin. A linked folder is the person's.
fn is_unpacked(dir: &Path) -> bool {
    dir.parent() == Some(unpacked().as_path())
}

pub(crate) fn list(s: &Session) -> R<Value> {
    let cfg = load_config();
    let all = s.with_lib(|l| Ok(l.plugins()))?;
    // what each active plugin shows or thumbnails itself, by extension
    let claims: Vec<(String, Vec<String>)> = all
        .iter()
        .filter(|p| p.active() && p.source == Source::Native)
        .map(|p| (p.manifest.name.clone(), p.manifest.formats.iter().filter(|f| f.viewer.is_some() || f.thumbnail_page.is_some() || f.thumbnail.is_some()).flat_map(|f| f.exts.iter().map(|e| e.trim_start_matches('.').to_lowercase())).collect()))
        .collect();
    Ok(Value::Array(
        all.iter()
            .map(|p| {
                let m = &p.manifest;
                let own: Vec<String> = m.formats.iter().flat_map(|f| f.exts.iter().map(|e| e.to_lowercase())).collect();
                let overridden: Vec<Value> = if p.source == Source::Builtin {
                    claims.iter().filter_map(|(name, exts)| {
                        let taken: Vec<&String> = exts.iter().filter(|e| own.contains(e)).collect();
                        (!taken.is_empty()).then(|| json!({"plugin": name, "exts": taken}))
                    }).collect()
                } else {
                    vec![]
                };
                let unpacked = p.source == Source::Native && is_unpacked(&p.dir);
                let removable = unpacked || p.source == Source::Native && is_linked_external(&p.dir, &cfg);
                json!({
                    "id": m.id, "name": m.name, "version": m.version, "description": m.description,
                    "source": match p.source { Source::Builtin => "builtin", Source::Native => "plugin" },
                    "enabled": p.enabled, "configured": p.configured, "removable": removable, "unpacked": unpacked, "granted": p.granted, "requested": m.permissions, "problem": p.problem, "blocked": p.blocked, "waitingApproval": p.problem.as_deref() == Some(WAITING_APPROVAL),
                    "locked": always_on(&m.id), "dir": p.dir, "icon": m.icon.clone().unwrap_or_else(|| plugin_icon(&m.id).to_string()), "types": plugin_types(m), "fields": m.fields.len(), "widgets": m.widgets.len(), "actions": m.actions.len(),
                    "filters": m.filters.len(), "formats": m.formats.iter().map(|f| json!({"exts": f.exts, "thumbnail": f.thumbnail.as_ref().map(|t| &t.command)})).collect::<Vec<_>>(),
                    "urls": m.urls.iter().map(|u| json!({"title": u.title, "patterns": u.patterns})).collect::<Vec<_>>(), "downloaders": m.downloaders.iter().map(|d| json!({"id": d.id, "title": d.title, "domains": d.domains, "patterns": d.patterns})).collect::<Vec<_>>(), "settings": m.settings, "author": m.author, "detail": plugin_detail(&m.id), "windows": m.windows, "views": m.views, "network": m.network, "overriddenBy": overridden,
                })
            })
            .collect(),
    ))
}

fn named(s: &Session, id: &str) -> R<Plugin> {
    s.with_lib(|l| l.plugins().into_iter().find(|p| p.manifest.id == id).ok_or_else(|| "That plugin isn't there".to_string()))
}

/// Loads the plugins anew, those added or removed since included.
fn reload(s: &Session) -> R<()> {
    let dirs = plugin_dirs(&load_config_pruned());
    // waited for outside the library lock
    let done = s.with_lib(|l| Ok(l.reload_plugins(&dirs)))?;
    let _ = done.recv();
    s.refresh_handlers();
    Ok(())
}

fn set(s: &Session, id: &str, on: bool, granted: Vec<String>) -> R<()> {
    let dirs = plugin_dirs(&load_config_pruned());
    let done = s.with_lib(|l| Ok(l.set_plugin(id, on, granted, &dirs)))?;
    let _ = done.recv();
    s.refresh_handlers();
    Ok(())
}

/// Has the plugin `id`, whose folder was just put there, work in the open library with what it asks for. One that was there before stays switched off, and without what the person took from it.
pub(crate) fn added(s: &Session, id: &str, before: Option<&Plugin>) -> R<()> {
    reload(s)?;
    let p = named(s, id)?;
    if p.blocked {
        return Err(format!("{}: {}", p.manifest.name, p.problem.as_deref().unwrap_or("can't be loaded")));
    }
    let taken = |perm: &String| before.is_some_and(|b| b.manifest.permissions.contains(perm) && !b.granted.contains(perm));
    let granted = p.manifest.permissions.iter().filter(|perm| !taken(perm)).cloned().collect();
    set(s, id, before.is_none_or(|b| b.enabled), granted)
}

/// Lists the folder `dir` of a plugin for every library and switches the plugin on.
#[cfg(feature = "desktop")]
pub(crate) fn link(s: &Session, dir: PathBuf, id: &str) -> R<()> {
    let canon = filesystem::canonical(&dir);
    try_update_config(|cfg| {
        let pruned = prune_plugin_dirs(cfg);
        let new = !cfg.plugin_dirs.iter().any(|x| filesystem::canonical(x) == canon);
        if new {
            cfg.plugin_dirs.push(dir);
        }
        Ok(((), new || pruned))
    })?;
    added(s, id, None)
}

/// Unlinks a plugin's folder, or deletes the app's own copy. Answers whether it was either, as a plugin inside the library stays.
pub(crate) fn take_away(dir: &Path) -> R<bool> {
    let linked = try_update_config(|cfg| {
        let pruned = prune_plugin_dirs(cfg);
        let linked = unlink_plugin_dir(dir, cfg);
        Ok((linked, linked || pruned))
    })?;
    if !is_unpacked(dir) {
        return Ok(linked);
    }
    // moved away whole first, which fails when one of its files is in use, rather than deleted in part; beside the plugins, as each folder among them is one
    let away = unpacked().with_file_name("plugins-removing");
    let _ = std::fs::remove_dir_all(&away);
    std::fs::rename(dir, &away).map_err(|e| format!("The plugin's folder can't be deleted: {e}"))?;
    let _ = std::fs::remove_dir_all(&away);
    Ok(true)
}

fn remove(s: &Session, id: &str, dir: Option<PathBuf>) -> R<()> {
    let all = s.with_lib(|l| Ok(l.plugins()))?;
    let dir = all.iter().find(|p| p.manifest.id == id && dir.as_ref().is_none_or(|d| p.dir == *d)).ok_or("That plugin isn't there")?.dir.clone();
    if !take_away(&dir)? {
        return Err("Only externally added plugins can be removed here.".into());
    }
    if all.iter().any(|p| p.manifest.id == id && p.dir != dir) {
        // another folder has the same plugin, which keeps its state and data
        return reload(s);
    }
    let dirs = plugin_dirs(&load_config());
    let done = s.with_lib(|l| Ok(l.remove_plugin(id, &dirs)))?;
    let _ = done.recv();
    let _ = std::fs::remove_dir_all(pages::plugin_data(id));
    s.refresh_handlers();
    Ok(())
}

/// A plugin's files read again: what is missing, or everything; its readers through the queue, a format's thumbnails made again.
fn read_again(f: &Front, id: &str, all: bool) -> R<String> {
    let (exts, readers) = f.with_lib(|l| {
        let p = l.plugins().into_iter().find(|p| p.manifest.id == id).ok_or("That plugin isn't there")?;
        if !p.active() {
            return Err(format!("Switch {} on first", p.manifest.name));
        }
        let exts: Vec<String> = p.manifest.formats.iter().flat_map(|f| f.exts.iter().map(|e| e.trim_start_matches('.').to_lowercase())).collect();
        Ok((exts, l.contributions().readers.iter().filter(|r| r.owner == id).map(|r| r.info(true)).collect::<Vec<_>>()))
    })?;
    let gone = |_| "The library closed before the edit was saved".to_string();
    let thumbs = f.with_lib(|l| Ok(l.write_reply(move |db, _| Ok((db.remake_thumbs(&exts, all)?, Changed::default())))))?.recv().map_err(gone)??;
    let files = if readers.is_empty() {
        0
    } else {
        let mode = if all { Mode::All } else { Mode::Missing };
        f.with_lib(|l| Ok(l.rescan(readers, None, mode, f.host.events(), None)))?.recv().map_err(|e| e.to_string())??.1
    };
    Ok(match thumbs.max(files) {
        0 => "Nothing to rescan".into(),
        1 => "Rescanning 1 file".into(),
        n => format!("Rescanning {n} files"),
    })
}

/// Waits for the program, so a step of Curio's own actions runs after the one before; its message reaches the window as the program's reply.
fn run(s: &Session, id: &str, items: Vec<i64>) -> R<()> {
    let (plugin, action) = id.split_once("::").ok_or("bad action id")?;
    let done = s.with_lib(|l| {
        let c = l.contributions();
        let a = c.actions.iter().find(|(p, a)| p == plugin && a.id == action && !a.run.is_empty()).map(|(_, a)| a.clone()).ok_or("That action isn't there")?;
        if let Some(why) = &a.disabled_reason {
            return Err(format!("{}: {why}", a.title));
        }
        Ok(l.run_action(plugin.to_string(), a, items))
    })?;
    done.recv().map_err(|e| e.to_string())?.map(|_| ())
}

/// `set`, `remove` (of two with one id the one in `dir`), `read-again` (`kind`: `missing` or `all`), `run` of an action on items, or `reload`. Answers what to tell the person, if anything.
pub(crate) fn op(f: &Front, op: &str, id: Option<String>, enabled: Option<bool>, granted: Option<Vec<String>>, ids: Option<Vec<i64>>, kind: Option<String>, dir: Option<PathBuf>) -> R<String> {
    if op == "reload" {
        return reload(f).map(|()| String::new());
    }
    let id = id.ok_or("Which plugin isn't said")?;
    match op {
        "set" => {
            let on = enabled.unwrap_or(false);
            if !on && always_on(&id) {
                return Err("Built-in formats can't be switched off".into());
            }
            if let Some(p) = named(f, &id).ok().filter(|p| on && p.blocked) {
                return Err(format!("{}: {}", p.manifest.name, p.problem.as_deref().unwrap_or("can't be enabled")));
            }
            set(f, &id, on, granted.unwrap_or_default())?;
        }
        "remove" => remove(f, &id, dir)?,
        "read-again" => return read_again(f, &id, kind.as_deref() == Some("all")),
        "run" => run(f, &id, ids.unwrap_or_default())?,
        other => return Err(format!("unknown plugin op {other}")),
    }
    Ok(String::new())
}
