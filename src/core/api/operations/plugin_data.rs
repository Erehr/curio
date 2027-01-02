//! What plugins keep: their settings, their data beside items, their pages' storage.

use crate::core::api::operations::write;
use std::path::{Path, PathBuf};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::core::api::{file_reply, read, with_library, ApiError, ApiResult, Ctx, PageWrite};
use crate::core::library::changes::Changed;
use crate::core::plugins::manifest::DownloaderDecl;
use crate::core::plugins::pages::{page_id_ok, plugin_data};
use crate::core::plugins::tools::PLUGIN_TOOLS;
use crate::core::session::pages::unfinished;
use crate::core::system::filesystem::plain_name;
use crate::core::api::operations::done;
use crate::core::api::operations::libraries::Nothing;
use crate::core::api::operations::ItemRef;
use crate::core::api::operations::ids_of;
use crate::core::api::operations::item_reads::Items;
use crate::core::api::operations::one_id;
use crate::core::api::operations::item_reads::OneItem;
use crate::core::api::operations::{bad, base64_bytes, not_found};

/// The calling plugin's id; `plugin.*` keeps each plugin's own.
pub(super) fn plugin_id(c: &Ctx) -> Result<String, ApiError> {
    c.caller.plugin.clone().ok_or_else(|| ApiError::new("not_allowed", "Only a plugin keeps state"))
}

const STATE_LIMIT: usize = 1 << 20;

const ITEM_STATE_LIMIT: usize = 64 << 10;

#[derive(Deserialize, JsonSchema)]
pub(super) struct StateKey {
    key: String,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct StateSet {
    key: String,
    /// Any JSON; null removes the key.
    value: Value,
}

pub(super) fn plugin_state_get(c: &Ctx, p: StateKey) -> ApiResult {
    let id = plugin_id(c)?;
    Ok(json!({ "value": read(c.host, |db| db.plugin_data(&id, &p.key))?.unwrap_or(Value::Null) }))
}

pub(super) fn plugin_state_set(c: &Ctx, p: StateSet) -> ApiResult {
    let id = plugin_id(c)?;
    if p.key.is_empty() || p.key.len() > 200 {
        return Err(bad("`key` is 1 to 200 characters"));
    }
    if p.value.to_string().len() > STATE_LIMIT {
        return Err(bad("A value is kept up to 1 MB"));
    }
    write(c, move |db| {
        db.set_plugin_data(&id, &p.key, Some(&p.value).filter(|v| !v.is_null()))?;
        Ok(Changed::default())
    })
}

pub(super) fn plugin_item_state_get(c: &Ctx, p: OneItem) -> ApiResult {
    let (plugin, id) = (plugin_id(c)?, one_id(c, &p.id)?);
    Ok(json!({ "value": read(c.host, |db| db.plugin_item_data(&plugin, &[id]))?.remove(&id).unwrap_or(Value::Null) }))
}

pub(super) fn plugin_item_state_get_many(c: &Ctx, p: Items) -> ApiResult {
    let plugin = plugin_id(c)?;
    let ids = ids_of(c, &p.ids)?;
    let (kept, names) = read(c.host, |db| Ok((db.plugin_item_data(&plugin, &ids)?, db.uids(&ids)?)))?;
    let out: serde_json::Map<String, Value> = names.into_iter().filter_map(|(id, uid)| kept.get(&id).map(|v| (uid, v.clone()))).collect();
    Ok(Value::Object(out))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct ItemStateSet {
    id: ItemRef,
    /// Any JSON; null removes it.
    value: Value,
}

pub(super) fn plugin_item_state_set(c: &Ctx, p: ItemStateSet) -> ApiResult {
    let (plugin, id) = (plugin_id(c)?, one_id(c, &p.id)?);
    if p.value.to_string().len() > ITEM_STATE_LIMIT {
        return Err(bad("A value is kept up to 64 KB per item"));
    }
    write(c, move |db| {
        db.set_plugin_item_data(&plugin, id, Some(&p.value).filter(|v| !v.is_null()))?;
        Ok(Changed::default())
    })
}

/// What a file kept by `plugin.cache` or `plugin.data` may hold when it comes as base64.
const KEPT_FILE_LIMIT: usize = 32 << 20;

#[derive(Deserialize, JsonSchema)]
pub(super) struct CacheFile {
    /// The file's name: 1 to 100 letters, digits, `.`, `-` and `_`, not starting with a dot.
    name: String,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct CacheSet {
    /// The file's name: 1 to 100 letters, digits, `.`, `-` and `_`, not starting with a dot.
    name: String,
    /// The file as base64, or a data: address; null removes it.
    data: Option<String>,
}

fn cache_dir(c: &Ctx) -> Result<PathBuf, ApiError> {
    let id = plugin_id(c)?;
    Ok(with_library(c.host, |lib| Ok(lib.paths().plugin_cache_of(&id)))?)
}

fn cache_file(c: &Ctx, name: &str) -> Result<PathBuf, ApiError> {
    if !page_id_ok(name) || name.ends_with('.') {
        return Err(bad("`name` is 1 to 100 letters, digits, `.`, `-` and `_`, without a dot at either end"));
    }
    Ok(cache_dir(c)?.join(name))
}

pub(super) fn plugin_cache_list(c: &Ctx, _: Nothing) -> ApiResult {
    let mut files: Vec<(String, u64)> = std::fs::read_dir(cache_dir(c)?).into_iter().flatten().flatten().filter_map(|f| Some((f.file_name().into_string().ok()?, f.metadata().ok().filter(|m| m.is_file())?.len()))).collect();
    files.sort();
    Ok(Value::Array(files.into_iter().map(|(name, size)| json!({"name": name, "size": size})).collect()))
}

pub(super) fn plugin_cache_get(c: &Ctx, p: CacheFile) -> ApiResult {
    let file = cache_file(c, &p.name)?;
    if !file.is_file() {
        return Err(not_found(format!("Nothing is kept as {}", p.name)));
    }
    Ok(file_reply(&file, "application/octet-stream"))
}

pub(super) fn plugin_cache_set(c: &Ctx, p: CacheSet) -> ApiResult {
    let file = cache_file(c, &p.name)?;
    let failed = |e: std::io::Error| ApiError::new("failed", format!("Couldn't save {}: {e}", p.name));
    let Some(data) = p.data else {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(failed(e)),
            _ => Ok(done()),
        };
    };
    let bytes = base64_bytes(&data)?;
    if bytes.len() > KEPT_FILE_LIMIT {
        return Err(bad("A file is kept up to 32 MB"));
    }
    // written beside the thumbnails first, so a file under its name is always whole
    let tmp = with_library(c.host, |lib| Ok(lib.paths().tmp.join(format!("plugin-{}", uuid::Uuid::new_v4()))))?;
    std::fs::create_dir_all(cache_dir(c)?).map_err(failed)?;
    std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &file)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        failed(e)
    })?;
    Ok(done())
}

pub(super) fn plugin_cache_clear(c: &Ctx, _: Nothing) -> ApiResult {
    removed(&cache_dir(c)?)
}

/// Folders a file of `plugin.data` may lie in, and its own name.
const DATA_DEPTH: usize = 5;

#[derive(Deserialize, JsonSchema)]
pub(super) struct DataFile {
    /// The file's name, as `model.bin` or `v2/model.bin`: up to 5 parts of 1 to 100 letters, digits, `.`, `-` and `_`, none starting with a dot.
    name: String,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct DataSet {
    /// The file's name, as `model.bin` or `v2/model.bin`: up to 5 parts of 1 to 100 letters, digits, `.`, `-` and `_`, none starting with a dot.
    name: String,
    /// The file as base64, or a data: address; null removes it.
    data: Option<String>,
}

fn data_file(c: &Ctx, name: &str) -> Result<PathBuf, ApiError> {
    let parts: Vec<&str> = name.split('/').collect();
    if parts.len() > DATA_DEPTH || !parts.iter().all(|p| page_id_ok(p) && !p.ends_with('.')) {
        return Err(bad("`name` is up to 5 parts with `/` between them, each 1 to 100 letters, digits, `.`, `-` and `_`, without a dot at either end"));
    }
    Ok(parts.iter().fold(plugin_data(&plugin_id(c)?), |dir, p| dir.join(p)))
}

/// The same for a file to be written, which can't be one of the programs `tool.download` puts there.
fn written_file(c: &Ctx, name: &str) -> Result<PathBuf, ApiError> {
    if name.split('/').next().is_some_and(|first| first.eq_ignore_ascii_case(PLUGIN_TOOLS)) {
        return Err(bad("`tools` holds the programs of tool.download"));
    }
    data_file(c, name)
}

/// The file kept as `name`, which may be any that `plugin.data.list` gives: people put files of other names in the folder too.
fn kept_file(c: &Ctx, name: &str) -> Result<PathBuf, ApiError> {
    let dir = plugin_data(&plugin_id(c)?);
    let mut files = vec![];
    data_files(&dir, "", &mut files);
    if !files.iter().any(|(n, _)| n == name) {
        return Err(not_found(format!("Nothing is kept as {name}")));
    }
    Ok(name.split('/').fold(dir, |dir, p| dir.join(p)))
}

fn data_files(dir: &Path, under: &str, out: &mut Vec<(String, u64)>) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (Ok(name), Ok(meta)) = (f.file_name().into_string(), f.metadata()) else { continue };
        if name.starts_with('.') {
            continue;
        }
        let name = format!("{under}{name}");
        if meta.is_dir() {
            data_files(&f.path(), &format!("{name}/"), out);
        } else if meta.is_file() {
            out.push((name, meta.len()));
        }
    }
}

pub(super) fn plugin_data_list(c: &Ctx, _: Nothing) -> ApiResult {
    let mut files = vec![];
    data_files(&plugin_data(&plugin_id(c)?), "", &mut files);
    files.sort();
    Ok(Value::Array(files.into_iter().map(|(name, size)| json!({"name": name, "size": size})).collect()))
}

pub(super) fn plugin_data_get(c: &Ctx, p: DataFile) -> ApiResult {
    Ok(file_reply(&kept_file(c, &p.name)?, "application/octet-stream"))
}

pub(super) fn plugin_data_set(c: &Ctx, p: DataSet) -> ApiResult {
    let file = written_file(c, &p.name)?;
    let failed = |e: std::io::Error| ApiError::new("failed", format!("Couldn't save {}: {e}", p.name));
    let Some(data) = p.data else {
        match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed(e)),
            _ => {}
        }
        // the folders it was in go once they are empty
        let own = plugin_data(&plugin_id(c)?);
        for dir in file.ancestors().skip(1).take_while(|d| d.starts_with(&own)) {
            if std::fs::remove_dir(dir).is_err() {
                break;
            }
        }
        return Ok(done());
    };
    let bytes = base64_bytes(&data)?;
    if bytes.len() > KEPT_FILE_LIMIT {
        return Err(bad("A file is kept up to 32 MB this way; plugin.data.writeUrl takes up to 256 MB"));
    }
    let tmp = unfinished(&file).map_err(failed)?;
    std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &file)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        failed(e)
    })?;
    Ok(done())
}

pub(super) fn plugin_data_file_url(c: &Ctx, p: DataFile) -> ApiResult {
    let file = kept_file(c, &p.name)?;
    let url = c.host.page_kept(&file).ok_or_else(|| ApiError::new("not_allowed", "Only a plugin's page reads files by address"))?;
    Ok(json!({ "url": url }))
}

pub(super) fn plugin_data_write_url(c: &Ctx, p: DataFile) -> ApiResult {
    let url = c.host.page_write(PageWrite::Data(written_file(c, &p.name)?)).ok_or_else(|| ApiError::new("not_allowed", "Only a plugin's page writes files by address"))?;
    Ok(json!({ "url": url }))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct DataFolder {
    /// A folder in it, named as files are; the plugin's own folder without it.
    folder: Option<String>,
}

pub(super) fn plugin_data_reveal(c: &Ctx, p: DataFolder) -> ApiResult {
    let dir = match p.folder.as_deref().filter(|f| !f.is_empty()) {
        Some(f) => data_file(c, f)?,
        None => plugin_data(&plugin_id(c)?),
    };
    std::fs::create_dir_all(&dir).map_err(|e| ApiError::new("failed", format!("Couldn't make the folder: {e}")))?;
    crate::core::system::filesystem::open_default(&dir)?;
    Ok(done())
}

pub(super) fn plugin_data_clear(c: &Ctx, _: Nothing) -> ApiResult {
    removed(&plugin_data(&plugin_id(c)?))
}

fn removed(dir: &Path) -> ApiResult {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(ApiError::new("failed", format!("Couldn't remove the files: {e}"))),
        _ => Ok(done()),
    }
}

/// One file per plugin, named after its id.
fn settings_file(dir: &std::path::Path, plugin: &str) -> PathBuf {
    dir.join(format!("{}.json", plain_name(plugin)))
}

pub(crate) fn read_plugin_settings(dir: &std::path::Path, plugin: &str) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(settings_file(dir, plugin)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub(crate) fn write_plugin_settings(dir: &std::path::Path, plugin: &str, values: serde_json::Map<String, Value>) -> Result<serde_json::Map<String, Value>, String> {
    change_plugin_settings(dir, plugin, |all| merge(all, values))
}

fn merge(all: &mut serde_json::Map<String, Value>, values: serde_json::Map<String, Value>) {
    for (k, v) in values {
        if v.is_null() {
            all.remove(&k);
        } else {
            all.insert(k, v);
        }
    }
}

/// Saves the plugin's settings as `change` leaves them.
pub(crate) fn change_plugin_settings(dir: &std::path::Path, plugin: &str, change: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Result<serde_json::Map<String, Value>, String> {
    let file = settings_file(dir, plugin);
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    // every process holding a library shares these files, so one save at a time across all of them
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(file.with_extension("json.lock")).map_err(|e| format!("Couldn't save the settings: {e}"))?;
    lock.lock().map_err(|e| format!("Couldn't save the settings: {e}"))?;
    let mut all = read_plugin_settings(dir, plugin);
    change(&mut all);
    let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    if text.len() > STATE_LIMIT {
        return Err("A plugin's settings are kept up to 1 MB".into());
    }
    let tmp = file.with_extension(format!("json.{}.partial", std::process::id()));
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &file)).map_err(|e| format!("Couldn't save the settings: {e}"))?;
    drop(lock);
    Ok(all)
}

/// The downloaders whose options the calling plugin declares, when its page shows on another device: what is typed there stays on this computer, as with `session::downloaders`.
fn guarded(c: &Ctx, plugin: &str) -> Result<Vec<DownloaderDecl>, ApiError> {
    if !c.host.elsewhere() {
        return Ok(vec![]);
    }
    Ok(with_library(c.host, |lib| Ok(lib.plugins().into_iter().filter(|p| p.manifest.id == plugin).flat_map(|p| p.manifest.downloaders).collect()))?)
}

/// Takes out of a plugin's settings what isn't for other devices, as its section, option and value.
fn take_typed(guarded: &[DownloaderDecl], all: &mut serde_json::Map<String, Value>) -> Vec<(String, String, Value)> {
    let mut typed = vec![];
    for d in guarded {
        let Some(section) = all.get_mut(d.section()).and_then(Value::as_object_mut) else { continue };
        for o in &d.options {
            if section.get(&o.key).is_some_and(|v| !o.offers(v)) {
                typed.extend(section.remove(&o.key).map(|v| (d.section().to_string(), o.key.clone(), v)));
            }
        }
    }
    typed
}

pub(super) fn plugin_settings_get(c: &Ctx, _: Nothing) -> ApiResult {
    let plugin = plugin_id(c)?;
    let mut all = read_plugin_settings(&c.host.plugin_settings_dir(), &plugin);
    take_typed(&guarded(c, &plugin)?, &mut all);
    Ok(Value::Object(all))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct SettingsSet {
    /// The settings to change; null removes one.
    values: serde_json::Map<String, Value>,
}

pub(super) fn plugin_settings_set(c: &Ctx, mut p: SettingsSet) -> ApiResult {
    let plugin = plugin_id(c)?;
    let guarded = guarded(c, &plugin)?;
    if let Some((section, option, _)) = take_typed(&guarded, &mut p.values).first() {
        return Err(ApiError::new("not_allowed", format!("{section}.{option} takes only its declared choices from another device; what is typed is set on the computer with the library")));
    }
    let all = change_plugin_settings(&c.host.plugin_settings_dir(), &plugin, |all| {
        let typed = take_typed(&guarded, all);
        merge(all, p.values);
        // the page never saw these, so a section it sends back without them doesn't remove them
        for (section, option, value) in typed {
            let section = all.entry(section).or_insert_with(|| json!({}));
            if !section.is_object() {
                *section = json!({});
            }
            if section.get(&option).is_none() {
                section[option] = value;
            }
        }
    });
    let mut all = all.map_err(|e| ApiError::new("failed", e))?;
    take_typed(&guarded, &mut all);
    Ok(Value::Object(all))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct LogLine {
    /// `info` (the default), `warn` or `error`.
    #[serde(default)]
    level: Option<String>,
    message: String,
}

pub(super) fn plugin_log(c: &Ctx, p: LogLine) -> ApiResult {
    let line = format!("plugin {}: {}", plugin_id(c)?, p.message.chars().take(4000).collect::<String>());
    match p.level.as_deref() {
        Some("error") => crate::core::system::logging::error(&line),
        Some("warn") => crate::core::system::logging::warn(&line),
        _ => crate::core::system::logging::info(&line),
    }
    Ok(done())
}
