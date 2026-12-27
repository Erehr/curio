//! Web tokens: made in Settings › API, kept hashed in this computer's app settings, never in a library.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::Perm;
use crate::core::config::try_update_config;

pub const PREFIX: &str = "curio_";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiToken {
    pub id: String,
    pub name: String,
    /// The secret itself is shown once, when the token is made.
    pub hash: String,
    #[serde(default)]
    pub perms: Vec<String>,
    /// Browser origins allowed to use it, such as `chrome-extension://<id>`; empty for any.
    #[serde(default)]
    pub origins: Vec<String>,
    /// Ids of the libraries it may reach; empty for all.
    #[serde(default)]
    pub libraries: Vec<String>,
    #[serde(default)]
    pub created: i64,
    /// Made by pairing a browser extension, which never reaches files outside the library nor deletes any (`pair::REFUSED`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paired: bool,
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

impl ApiToken {
    pub fn known_perms(&self) -> Vec<Perm> {
        self.perms.iter().filter_map(|p| Perm::parse(p)).collect()
    }

    pub fn has_perm(&self, p: Perm) -> bool {
        self.perms.iter().any(|s| s == p.name())
    }
}

pub fn hash(secret: &str) -> String {
    blake3::hash(secret.trim().as_bytes()).to_hex().to_string()
}

/// Whether two secrets are the same. How long that takes says nothing of how much of one was right.
pub fn same(a: &str, b: &str) -> bool {
    blake3::hash(a.as_bytes()) == blake3::hash(b.as_bytes())
}

/// A new token and its secret.
pub fn make(name: &str, perms: Vec<Perm>, origins: Vec<String>, libraries: Vec<String>) -> (ApiToken, String) {
    let secret = format!("{PREFIX}{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let perms: Vec<String> = Perm::FOR_TOKENS.into_iter().filter(|p| perms.contains(p)).map(|p| p.name().to_string()).collect();
    let origins = origins.iter().map(|o| clean_origin(o)).filter(|o| !o.is_empty()).collect();
    let name = if name.trim().is_empty() { "Token".to_string() } else { name.trim().to_string() };
    let t = ApiToken { id: crate::core::model::new_uid(), name, hash: hash(&secret), perms, origins, libraries, created: crate::core::model::now_ms(), paired: false, extra: BTreeMap::new() };
    (t, secret)
}

/// A token as Settings lists it.
pub fn shown(t: &ApiToken) -> Value {
    json!({"id": t.id, "name": t.name, "perms": t.perms, "origins": t.origins, "libraries": t.libraries, "created": t.created})
}

/// What Settings does with web tokens: `create` (answers the secret, shown once), `update` and `delete`.
pub fn change(op: &str, id: Option<String>, name: Option<String>, perms: Option<Vec<String>>, origins: Option<Vec<String>>, libraries: Option<Vec<String>>) -> Result<Value, String> {
    let parse = |list: Option<Vec<String>>| list.map(|l| l.iter().filter_map(|p| Perm::parse(p)).filter(|p| Perm::FOR_TOKENS.contains(p)).collect::<Vec<_>>());
    try_update_config(|cfg| {
        let out = match op {
            "create" => {
                let (t, secret) = make(name.as_deref().unwrap_or(""), parse(perms).unwrap_or_default(), origins.unwrap_or_default(), libraries.unwrap_or_default());
                let v = json!({"token": shown(&t), "secret": secret});
                cfg.api_tokens.push(t);
                v
            }
            "update" => {
                let t = cfg.api_tokens.iter_mut().find(|t| Some(&t.id) == id.as_ref()).ok_or("That token was deleted")?;
                if let Some(n) = name.filter(|n| !n.trim().is_empty()) {
                    t.name = n.trim().to_string();
                }
                if let Some(p) = parse(perms) {
                    let mut next: Vec<String> = p.into_iter().map(|x| x.name().to_string()).collect();
                    for existing in &t.perms {
                        if Perm::parse(existing).is_none() && !next.contains(existing) {
                            next.push(existing.clone());
                        }
                    }
                    t.perms = next;
                }
                if let Some(o) = origins {
                    t.origins = o.iter().map(|x| clean_origin(x)).filter(|x| !x.is_empty()).collect();
                }
                if let Some(l) = libraries {
                    t.libraries = l;
                }
                shown(t)
            }
            "delete" => {
                cfg.api_tokens.retain(|t| Some(&t.id) != id.as_ref());
                Value::Null
            }
            other => return Err(format!("Unknown token op {other}")),
        };
        Ok((out, true))
    })
}

pub fn find<'a>(tokens: &'a [ApiToken], secret: &str) -> Option<&'a ApiToken> {
    let h = hash(secret);
    tokens.iter().find(|t| t.hash == h)
}

/// The secret from `Authorization: Bearer <secret>`.
pub fn bearer(header: Option<&str>) -> Option<&str> {
    let v = header?.trim();
    let (scheme, rest) = v.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| rest.trim()).filter(|s| !s.is_empty())
}

pub fn clean_origin(o: &str) -> String {
    o.trim().trim_end_matches('/').to_lowercase()
}

pub fn is_loopback_origin(o: &str) -> bool {
    let name = o.strip_prefix("http://").or_else(|| o.strip_prefix("https://")).unwrap_or("");
    let name = if name.starts_with('[') { name.split_inclusive(']').next().unwrap_or("") } else { name.split(':').next().unwrap_or("") };
    matches!(name, "127.0.0.1" | "localhost" | "[::1]")
}

/// Requests without an Origin come from programs, not web pages; pages on this computer are let through too.
pub fn origin_allowed(t: &ApiToken, origin: Option<&str>) -> bool {
    match origin {
        None => true,
        Some(o) if is_loopback_origin(o) => true,
        Some(o) => t.origins.is_empty() || t.origins.contains(&clean_origin(o)),
    }
}
