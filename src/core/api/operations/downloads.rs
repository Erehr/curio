//! Plugin-only downloader queue callbacks: report progress, expand playlists/posts, perform scoped network fetches, hand downloaded files to Curio for import, and finish a download.

use std::collections::HashMap;
use std::path::PathBuf;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::core::api::{with_library, ApiError, ApiResult, Ctx, Perm};
use crate::core::api::operations::{done, jobs::may_name, plugin_data::plugin_id};
use crate::core::import::downloads::{CompanionSpec, ExpandEntry, FileMeta, PluginFetch, PreparedCompanion};

#[derive(Deserialize, JsonSchema)]
pub(super) struct DownloadProgress {
    /// Download record id given in `plugin.download`.
    id: String,
    #[serde(default)]
    done: Option<f64>,
    #[serde(default)]
    total: Option<f64>,
    /// Live status line shown under the progress bar.
    #[serde(default)]
    text: Option<String>,
    /// Resolved title replacing the raw URL in the Downloads list.
    #[serde(default)]
    title: Option<String>,
    /// Optional `process.run` job id started by this plugin, cancelled automatically if the user cancels the download.
    #[serde(default)]
    job: Option<String>,
    /// Optional public cover image URL fetched in the background and shown on the queue row while downloading. Left out when the plugin could not fetch it itself, by its `network` permission and allowlist or by `exec`.
    #[serde(default)]
    thumbnail: Option<String>,
}

/// A picture's address given with a download, for Curio to fetch: only what the plugin could reach itself, by its network permission or by a program it runs.
fn may_show(c: &Ctx, plugin: &str, thumbnail: Option<String>) -> Option<String> {
    let url = thumbnail?;
    let reaches = c.caller.may(Perm::Exec) || plugin_network_hosts(c, plugin).is_ok_and(|hosts| crate::core::plugins::pages::network_url_allowed(&url, &hosts).is_ok());
    reaches.then_some(url)
}

pub(super) fn download_progress(c: &Ctx, p: DownloadProgress) -> ApiResult {
    let plugin = plugin_id(c)?;
    let queue = with_library(c.host, |lib| Ok(lib.downloads(&c.host.data_dir(), c.host.events())))?;
    let thumbnail = may_show(c, &plugin, p.thumbnail);
    let cancelled = queue.plugin_progress(&p.id, &plugin, p.done, p.total, p.text.as_deref(), p.title.as_deref(), p.job.as_deref(), thumbnail.as_deref()).map_err(|e| ApiError::new("not_found", e))?;
    Ok(json!({ "cancelled": cancelled }))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct DownloadExpand {
    /// Running playlist or multi-item post download id to split into separate queue rows.
    id: String,
    /// Individual entries (1..=5000) inheriting destination, handler and in-memory cookies.
    entries: Vec<ExpandEntry>,
    /// When true, park each expanded entry paused in `ready` state until the user starts downloading it.
    #[serde(default)]
    ready: bool,
}

pub(super) fn download_expand(c: &Ctx, mut p: DownloadExpand) -> ApiResult {
    let plugin = plugin_id(c)?;
    for e in &mut p.entries {
        e.thumbnail = may_show(c, &plugin, e.thumbnail.take());
    }
    let queue = with_library(c.host, |lib| Ok(lib.downloads(&c.host.data_dir(), c.host.events())))?;
    let ids = queue.plugin_expand(&p.id, &plugin, p.entries, p.ready).map_err(|e| ApiError::new("failed", e))?;
    Ok(json!({ "ids": ids }))
}

pub(super) fn plugin_network_hosts(c: &Ctx, plugin: &str) -> Result<Vec<String>, ApiError> {
    if !c.caller.may(Perm::Network) {
        return Err(ApiError::new("not_allowed", format!("Connecting to the internet needs the network permission, which {} doesn't have", c.caller.name)));
    }
    let found = with_library(c.host, |lib| Ok(lib.plugins().into_iter().find(|p| p.manifest.id == plugin).map(|p| p.manifest.network)))?;
    found.ok_or_else(|| ApiError::new("not_allowed", format!("The plugin {plugin} isn't loaded")))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct DownloadRequest {
    /// Running download id owned by this plugin.
    id: String,
    /// Public web URL to GET (must match the plugin's `network` allowlist when set).
    url: String,
    /// Optional request headers such as `Authorization`, sent only to the initial host (`Accept` and `Accept-Language` follow redirects).
    #[serde(default)]
    headers: HashMap<String, String>,
    /// Attach in-memory browser cookies from the download on the initial host (requires the `cookies` permission).
    #[serde(default)]
    use_cookies: bool,
}

pub(super) fn download_request(c: &Ctx, p: DownloadRequest) -> ApiResult {
    let plugin = plugin_id(c)?;
    let allowed = plugin_network_hosts(c, &plugin)?;
    if p.use_cookies && !c.caller.may(Perm::Cookies) {
        return Err(ApiError::new("not_allowed", format!("Using browser cookies needs the cookies permission, which {} doesn't have", c.caller.name)));
    }
    let queue = with_library(c.host, |lib| Ok(lib.downloads(&c.host.data_dir(), c.host.events())))?;
    queue.plugin_http_request(&p.id, &plugin, &p.url, &p.headers, p.use_cookies, &allowed).map_err(|e| ApiError::new("failed", e))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct DownloadFetch {
    /// Running download id owned by this plugin.
    id: String,
    /// Public web URL of the primary file to stream to disk and import into the library.
    url: String,
    /// Optional filename with extension (otherwise inferred from `Content-Disposition`, URL path or `Content-Type`).
    #[serde(default)]
    filename: Option<String>,
    /// Optional request headers such as `Authorization`, sent only to the initial host (`Accept` and `Accept-Language` follow redirects).
    #[serde(default)]
    headers: HashMap<String, String>,
    /// Attach in-memory browser cookies from the download on the initial host (requires the `cookies` permission).
    #[serde(default)]
    use_cookies: bool,
    /// Optional display name override for the imported asset.
    #[serde(default)]
    name: Option<String>,
    /// Optional source URL override (defaults to the download URL).
    #[serde(default)]
    source_url: Option<String>,
    /// Optional note applied when the caller did not specify one.
    #[serde(default)]
    annotation: Option<String>,
    /// Optional tags merged with the caller's destination tags.
    #[serde(default)]
    tags: Vec<String>,
    /// Optional custom fields (plugin-owned or user fields only).
    #[serde(default)]
    fields: Option<serde_json::Map<String, Value>>,
    /// Optional companion files (such as a cover preview image or `.metadata.json` sidecar) grouped onto the imported asset.
    #[serde(default)]
    companions: Vec<CompanionSpec>,
}

pub(super) fn download_fetch(c: &Ctx, p: DownloadFetch) -> ApiResult {
    let plugin = plugin_id(c)?;
    let allowed = plugin_network_hosts(c, &plugin)?;
    if p.use_cookies && !c.caller.may(Perm::Cookies) {
        return Err(ApiError::new("not_allowed", format!("Using browser cookies needs the cookies permission, which {} doesn't have", c.caller.name)));
    }
    let queue = with_library(c.host, |lib| Ok(lib.downloads(&c.host.data_dir(), c.host.events())))?;
    let fetch = PluginFetch {
        url: p.url,
        filename: p.filename,
        headers: p.headers,
        use_cookies: p.use_cookies,
        meta: FileMeta { name: p.name, url: p.source_url, annotation: p.annotation, tags: p.tags, fields: p.fields },
        companions: p.companions,
    };
    queue.plugin_fetch_file(&p.id, &plugin, fetch, &allowed).map_err(|e| ApiError::new("failed", e))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct DownloadFile {
    /// Download record id given in `plugin.download`.
    id: String,
    /// Path to a downloaded file inside one of the plugin's own `process.run` folders (or anywhere with `files.outside`).
    path: String,
    /// Optional filename/title override for the imported asset.
    #[serde(default)]
    name: Option<String>,
    /// Optional source URL override (defaults to the download URL).
    #[serde(default)]
    url: Option<String>,
    /// Optional note applied when the caller did not specify one.
    #[serde(default)]
    annotation: Option<String>,
    /// Optional tags merged with the caller's destination tags.
    #[serde(default)]
    tags: Vec<String>,
    /// Optional custom fields (plugin-owned or user fields only).
    #[serde(default)]
    fields: Option<serde_json::Map<String, Value>>,
    /// Files grouped onto the imported asset, such as a video's subtitles.
    #[serde(default)]
    companions: Vec<FileCompanion>,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct FileCompanion {
    /// Path, under the same rule as the file's own.
    path: String,
    /// Companion role, e.g. `"subtitles"`.
    role: String,
    /// Suffix appended to the file's stem, e.g. `".vtt"`.
    suffix: String,
    /// Whether this companion supplies the asset's cover thumbnail.
    #[serde(default)]
    cover: bool,
}

pub(super) fn download_file(c: &Ctx, p: DownloadFile) -> ApiResult {
    let plugin = plugin_id(c)?;
    may_name(c, std::slice::from_ref(&p.path))?;
    for f in &p.companions {
        may_name(c, std::slice::from_ref(&f.path))?;
    }
    let queue = with_library(c.host, |lib| Ok(lib.downloads(&c.host.data_dir(), c.host.events())))?;
    let meta = FileMeta { name: p.name, url: p.url, annotation: p.annotation, tags: p.tags, fields: p.fields };
    let companions = p.companions.into_iter().map(|f| PreparedCompanion { path: PathBuf::from(f.path), role: f.role, suffix: f.suffix, cover: f.cover }).collect();
    queue.import_plugin_file(&p.id, &plugin, PathBuf::from(&p.path), meta, companions).map_err(|e| ApiError::new("failed", e))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct DownloadFinish {
    /// Download record id given in `plugin.download`.
    id: String,
    /// Error message when the download failed.
    #[serde(default)]
    error: Option<String>,
    /// Diagnostic output tail shown under an expandable log disclosure on failure.
    #[serde(default)]
    log: Option<String>,
    /// When true (with no `error`), park the record paused in `ready` state after fetching metadata instead of marking it done.
    #[serde(default)]
    ready: bool,
}

pub(super) fn download_finish(c: &Ctx, p: DownloadFinish) -> ApiResult {
    let plugin = plugin_id(c)?;
    let queue = with_library(c.host, |lib| Ok(lib.downloads(&c.host.data_dir(), c.host.events())))?;
    queue.plugin_finish(&p.id, &plugin, p.error, p.log, p.ready).map_err(|e| ApiError::new("not_found", e))?;
    Ok(done())
}
