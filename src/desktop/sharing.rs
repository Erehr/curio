//! Sharing libraries with the person's other devices, as Settings › Sharing changes and shows it; `core::remote` does the work.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::core::remote::router::Hub;
use crate::core::remote::sharing::{self, Sharing};
use crate::core::system::net;
use crate::desktop::api_host::AppHost;
use crate::desktop::{AppState, R};

impl Hub for AppHost {
    fn web_file(&self, path: &str) -> Option<(Vec<u8>, String)> {
        let files = self.0.asset_resolver();
        // asked for a name it lacks, the resolver gives index.html
        if !files.iter().any(|(name, _)| name.trim_start_matches('/') == path) {
            return None;
        }
        files.get(path.into()).map(|f| (f.bytes, f.mime_type))
    }
}

/// Has this process answer other devices when it should.
pub(super) fn keep_sharing(app: &tauri::AppHandle) {
    use tauri::Manager;
    let host = app.clone();
    app.state::<AppState>().sharer.keep(|| Arc::new(AppHost(host)));
}

/// What a device can open, the address the person gave first.
fn addresses(s: &Sharing) -> Vec<String> {
    let own = s.address.trim().trim_end_matches('/');
    let given = (!own.is_empty()).then(|| own.to_string());
    let network = if s.network { net::own_addresses() } else { vec![] };
    given.into_iter().chain(network.into_iter().map(|ip| format!("http://{ip}:{}", s.port()))).chain([format!("http://127.0.0.1:{}", s.port())]).collect()
}

/// Whether some process of Curio's with these settings answers on the port.
fn answered(s: &Sharing) -> bool {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(1)).build();
    let hello = agent.get(&format!("http://127.0.0.1:{}/r/v1/hello", s.port())).call().ok().and_then(|r| r.into_string().ok());
    hello.and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some_and(|v| v["id"] == s.hub.as_str())
}

fn shown(state: &AppState) -> Value {
    let s = sharing::load();
    let problem = state.sharer.problem();
    let status = if !s.on { "off" } else if state.sharer.serving() || answered(&s) { "on" } else if problem.is_some() { "failed" } else { "starting" };
    let devices: Vec<Value> = s.devices.iter().filter(|d| s.knows(&d.id)).map(|d| json!({"id": d.id, "name": d.name, "added": d.added, "seen": d.seen, "until": d.until})).collect();
    json!({
        "on": s.on, "status": status, "problem": problem, "name": s.name, "shownName": s.shown_name(), "port": s.port(), "network": s.network, "address": s.address,
        "libraries": s.libraries, "devices": devices, "addresses": addresses(&s), "inviting": s.inviting(),
    })
}

/// What is shared and with which devices; `set` changes the parts it names.
#[tauri::command]
pub(super) async fn sharing_settings(app: tauri::AppHandle, state: tauri::State<'_, AppState>, set: Option<Value>) -> R<Value> {
    if let Some(v) = set {
        sharing::change(|s| {
            if let Some(on) = v["on"].as_bool() {
                s.on = on;
            }
            if let Some(on) = v["network"].as_bool() {
                s.network = on;
            }
            if let Some(name) = v["name"].as_str() {
                s.name = name.trim().chars().take(80).collect();
            }
            if let Some(address) = v["address"].as_str() {
                s.address = clean_address(address)?;
            }
            if let Some(port) = v["port"].as_u64() {
                s.port = Some(port.clamp(1024, 65535) as u16);
            }
            if let Some(list) = v["libraries"].as_array() {
                s.libraries = list.iter().filter_map(|x| x.as_str().map(String::from)).collect();
            }
            Ok(())
        })?;
        keep_sharing(&app);
    }
    Ok(shown(&state))
}

/// The site part of a web address; `https` when the person left that out.
fn clean_address(given: &str) -> R<String> {
    let given = given.trim();
    if given.is_empty() {
        return Ok(String::new());
    }
    let full = if given.contains("://") { given.to_string() } else { format!("https://{given}") };
    match url::Url::parse(&full) {
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.host().is_some() => Ok(u.origin().ascii_serialization()),
        _ => Err(format!("{given} isn't a web address")),
    }
}

/// `invite` lets one more device in, `cancel` ends that, and `remove` signs the device `id` out.
#[tauri::command]
pub(super) async fn sharing_op(state: tauri::State<'_, AppState>, op: String, id: Option<String>) -> R<Value> {
    match op.as_str() {
        "invite" => {
            let i = sharing::invite()?;
            // after the #, so it reaches neither a log nor a proxy
            let links: Vec<Value> = addresses(&sharing::load()).iter().map(|a| format!("{a}/#{}", i.secret)).map(|link| json!({"link": link, "qr": qr(&link)})).collect();
            Ok(json!({"code": i.code, "until": i.until, "links": links}))
        }
        "cancel" => sharing::change(|s| {
            s.invite = None;
            Ok(Value::Null)
        }),
        "remove" => {
            sharing::remove(id.as_deref().unwrap_or_default())?;
            Ok(shown(&state))
        }
        other => Err(format!("unknown sharing op {other}")),
    }
}

/// A QR code as the path of its dark squares, in a drawing `size` squares wide.
fn qr(text: &str) -> Value {
    let Ok(code) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium) else { return Value::Null };
    let dark = (0..code.size()).flat_map(|y| (0..code.size()).map(move |x| (x, y))).filter(|(x, y)| code.get_module(*x, *y));
    json!({"size": code.size(), "path": dark.map(|(x, y)| format!("M{x} {y}h1v1h-1z")).collect::<String>()})
}
