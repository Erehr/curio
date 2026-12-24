//! The commands of `core::session` (those every front end shares, `calls`, and the owner's, `owner`), answered to a window ahead of the shell's own in `generate_handler!`.

use tauri::ipc::{Invoke, InvokeBody, InvokeError, InvokeResponseBody};
use tauri::Manager;

use crate::core::session::calls::{self, Answer, Call, Front, Runs};
use crate::core::session::owner;
use crate::desktop::api_host::AppHost;
use crate::desktop::AppState;

/// Tauri's handler for a window's commands: the core's, then the shell's `own`.
pub(super) fn core_first(own: impl Fn(Invoke) -> bool + Send + Sync + 'static) -> impl Fn(Invoke) -> bool + Send + Sync + 'static {
    move |invoke| {
        let name = invoke.message.command();
        if let Some(call) = calls::find(name) {
            answer(call, invoke);
        } else if let Some(call) = owner::find(name) {
            answer(call, invoke);
        } else {
            return own(invoke);
        }
        true
    }
}

fn answer<E: Into<InvokeError>>(call: &'static Call<E>, invoke: Invoke) {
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
        }).map_err(Into::into));
    };
    match call.runs {
        Runs::Now => work(),
        Runs::Beside => drop(tauri::async_runtime::spawn(async move { work() })),
        Runs::Waiting | Runs::Writing => drop(tauri::async_runtime::spawn_blocking(work)),
    }
}
