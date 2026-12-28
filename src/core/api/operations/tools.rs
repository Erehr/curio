//! The programs Curio finds for plugins, and the copies a plugin downloads for itself.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::core::api::{jobs, with_library, ApiError, ApiResult, CallerKind, Ctx, Perm};
use crate::core::api::operations::libraries::Nothing;
use crate::core::api::operations::{bad, done};
use crate::core::api::operations::plugin_data::plugin_id;
use crate::core::library::{changes::{Changed, Parts}, Ctx as LibraryCtx, LibEvent, Library};
use crate::core::plugins::{manifest::Manifest, tool_downloads, tools};
use crate::core::system::locale;

pub(super) fn tool_list(c: &Ctx, _: Nothing) -> ApiResult {
    // where programs are says something about the computer, so only callers that may run them learn it
    let paths = c.caller.kind == CallerKind::Window || c.caller.may(Perm::Exec);
    let plugin = c.caller.plugin.as_deref().and_then(|id| with_library(c.host, |lib| Ok(manifest_of(lib, id))).ok().flatten());
    Ok(Value::Array(tools::TOOLS.iter().map(|t| tools::describe(t, plugin.as_ref(), paths)).collect()))
}

fn manifest_of(lib: &Library, plugin: &str) -> Option<Manifest> {
    lib.plugins().into_iter().find(|p| p.manifest.id == plugin).map(|p| p.manifest)
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct ToolName {
    /// A name in the plugin's `tool_downloads`.
    name: String,
}

pub(super) fn tool_download(c: &Ctx, p: ToolName) -> ApiResult {
    let id = plugin_id(c)?;
    let job = with_library(c.host, |lib| start(lib, &id, &p.name, c.host.events()))?;
    Ok(json!({ "job": job }))
}

pub(super) fn tool_remove(c: &Ctx, p: ToolName) -> ApiResult {
    let id = plugin_id(c)?;
    let (m, ctx) = with_library(c.host, |lib| Ok((manifest_of(lib, &id), lib.ctx.clone())))?;
    let m = m.ok_or_else(|| bad(format!("The plugin {id} isn't loaded")))?;
    tool_downloads::remove(&m, &p.name).map_err(|e| ApiError::new("failed", e))?;
    ctx.send(LibEvent::Changed(Changed::looks(Parts::SIDEBAR)));
    Ok(done())
}

/// Starts downloading a plugin's own copy of a program and answers the job, whose result says whether it changed.
pub(crate) fn start(lib: &Library, plugin: &str, name: &str, hub: Option<Arc<crate::core::api::events::Hub>>) -> Result<String, String> {
    let m = manifest_of(lib, plugin).ok_or_else(|| format!("The plugin {plugin} isn't loaded"))?;
    if !m.tool_downloads.contains_key(name) {
        return Err(format!("{} doesn't list {name} in its tool_downloads", m.name));
    }
    if let Some(job) = tool_downloads::job(plugin, name) {
        return Ok(job);
    }
    let title = locale::text("tool.downloading", &[("name", tools::tool(name).map_or(name, |t| t.title))]);
    let (job, stop) = jobs::start(hub, Some(plugin), &title, 0.0);
    tool_downloads::begun(plugin, name, &job);
    let (ctx, name, id) = (lib.ctx.clone(), name.to_string(), job.clone());
    // the windows read again how the programs stand
    let told = |ctx: &LibraryCtx| ctx.send(LibEvent::Changed(Changed::looks(Parts::SIDEBAR)));
    told(&ctx);
    std::thread::spawn(move || {
        let shown = AtomicU64::new(0);
        let progress = |done: u64, total: u64| {
            // in megabytes, as a notice shows the numbers
            let (done, total) = (done / 1_000_000, total.div_ceil(1_000_000));
            if shown.swap(done, Ordering::Relaxed) != done {
                let _ = jobs::progress(&id, None, Some(done as f64), Some(total as f64), Some("MB"));
            }
        };
        let got = tool_downloads::download(&m, &name, &stop, &progress);
        tool_downloads::ended(&id);
        let _ = match got {
            Ok(changed) => jobs::finish(&id, None, Some(json!({ "changed": changed })), None),
            Err(e) => {
                if !stop.load(Ordering::Relaxed) {
                    ctx.send(LibEvent::Error(e.clone().into()));
                }
                jobs::finish(&id, None, None, Some(e))
            }
        };
        told(&ctx);
    });
    Ok(job)
}
