//! Plugin-only web requests outside a download: what a page's own fetch can't read because the site sends no CORS headers.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;
use parking_lot::Mutex;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::core::api::{file_reply, ApiError, ApiResult, Ctx};
use crate::core::api::operations::{archives::entries_dir, downloads::plugin_network_hosts, plugin_data::plugin_id};

const TEXT_LIMIT: u64 = 2 << 20;
const BYTES_LIMIT: u64 = 25 << 20;
/// Requests one plugin may have open at once, so a page looping over a library can't flood a site from this computer.
const PER_PLUGIN: usize = 6;

static OPEN: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Default::default);

/// One of a plugin's open requests, given back when dropped.
struct Slot(String);

impl Slot {
    fn take(plugin: &str) -> Result<Slot, ApiError> {
        let mut open = OPEN.lock();
        let n = open.entry(plugin.to_string()).or_default();
        if *n >= PER_PLUGIN {
            return Err(ApiError::new("busy", format!("A plugin may have {PER_PLUGIN} requests open at once")));
        }
        *n += 1;
        Ok(Slot(plugin.to_string()))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut open = OPEN.lock();
        if let Some(n) = open.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.0);
            }
        }
    }
}

#[derive(Deserialize, JsonSchema, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Body {
    #[default]
    Text,
    Bytes,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct NetRequest {
    /// Public https address to GET; it and every redirect must match the plugin's `network` allowlist when that lists hosts.
    url: String,
    /// Request headers such as `Authorization` or `User-Agent`, sent to the first host only (`Accept` and `Accept-Language` follow redirects).
    #[serde(default)]
    headers: HashMap<String, String>,
    /// `text`: the answer as UTF-8 text up to 2 MB, with `json` when it parses. `bytes`: the answer itself up to 25 MB, a Blob in a page; a status other than 2xx is an error. Default: `text`.
    #[serde(default, rename = "as")]
    body: Body,
    /// Seconds the request may take, 1 to 60: a site that sometimes never answers can be given up on sooner and asked again. Default: 60.
    #[serde(default)]
    timeout: Option<u64>,
}

/// A response's type as a Blob may carry it: `type/subtype` only.
fn plain_type(content_type: &str) -> &str {
    let t = content_type.split(';').next().unwrap_or("").trim();
    let ok = t.split_once('/').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty()) && t.len() <= 100 && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '+' | '-'));
    if ok { t } else { "application/octet-stream" }
}

pub(super) fn net_request(c: &Ctx, p: NetRequest) -> ApiResult {
    let plugin = plugin_id(c)?;
    let allowed = plugin_network_hosts(c, &plugin)?;
    let _slot = Slot::take(&plugin)?;
    let limit = if p.body == Body::Bytes { BYTES_LIMIT } else { TEXT_LIMIT };
    let reply = crate::core::import::downloads::plugin_get(&p.url, &p.headers, &allowed, limit, Duration::from_secs(p.timeout.unwrap_or(60).clamp(1, 60))).map_err(|e| ApiError::new("failed", e))?;
    if p.body == Body::Text {
        let body = String::from_utf8_lossy(&reply.body).into_owned();
        let parsed = serde_json::from_str::<Value>(&body).ok();
        return Ok(json!({ "status": reply.status, "url": reply.url, "contentType": reply.content_type, "body": body, "json": parsed }));
    }
    if !(200..300).contains(&reply.status) {
        return Err(ApiError::new("failed", crate::core::import::downloads::Failed::Status(reply.status).words()));
    }
    let dir = entries_dir();
    std::fs::create_dir_all(&dir).map_err(|e| ApiError::new("failed", e.to_string()))?;
    let out = dir.join(format!("{}.bin", uuid::Uuid::new_v4().simple()));
    std::fs::write(&out, &reply.body).map_err(|e| ApiError::new("failed", e.to_string()))?;
    Ok(file_reply(&out, plain_type(&reply.content_type)))
}
