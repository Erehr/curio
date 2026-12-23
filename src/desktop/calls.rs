//! The commands every front end shares (`core::session::calls`), answered to a window ahead of the shell's own in `generate_handler!`.

use tauri::ipc::{Invoke, InvokeBody, InvokeError, InvokeResponseBody};
use tauri::Manager;

use crate::core::session::calls::{self, Answer, Front, Runs};
use crate::desktop::api_host::AppHost;
use crate::desktop::AppState;

/// Tauri's handler for a window's commands: the shared ones, then the shell's `own`.
pub(super) fn shared_first(own: impl Fn(Invoke) -> bool + Send + Sync + 'static) -> impl Fn(Invoke) -> bool + Send + Sync + 'static {
    move |invoke| match shared(invoke) {
        Some(invoke) => own(invoke),
        None => true,
    }
}

/// Answers a shared command, or gives back one that isn't.
fn shared(invoke: Invoke) -> Option<Invoke> {
    let Some(call) = calls::find(invoke.message.command()) else { return Some(invoke) };
    let Invoke { message, resolver, .. } = invoke;
    let work = move || {
        let host = AppHost(message.webview_ref().app_handle().clone());
        let state = host.0.state::<AppState>();
        let none = serde_json::json!({});
        let args = match message.payload() {
            InvokeBody::Json(v) => v,
            InvokeBody::Raw(_) => &none,
        };
        let answer = call.run(&Front { session: &state, host: &host }, args);
        resolver.respond(answer.map(|a| match a {
            Answer::Json(s) => InvokeResponseBody::Json(s),
            Answer::Bytes(b) => InvokeResponseBody::Raw(b),
        }).map_err(InvokeError::from));
    };
    match call.runs {
        Runs::Now => work(),
        Runs::Beside => drop(tauri::async_runtime::spawn(async move { work() })),
        Runs::Waiting | Runs::Writing => drop(tauri::async_runtime::spawn_blocking(work)),
    }
    None
}
