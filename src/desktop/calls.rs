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

/// What a window is told that names a library it no longer has (`callFor` in `ipc.js`).
pub(super) const ANOTHER: &str = "Another library was opened meanwhile";

/// Whether the open library is the one with this opening, when a command names one.
pub(super) fn is_of(state: &AppState, opened: Option<&str>) -> bool {
    opened.is_none_or(|o| state.with_lib(|l| Ok(l.ctx.was_opened_as(o))).unwrap_or(false))
}

fn answer<E: Into<InvokeError>>(call: &'static Call<E>, invoke: Invoke) {
    let Invoke { message, resolver, .. } = invoke;
    let work = move || {
        let host = AppHost::new(message.webview_ref().app_handle().clone());
        let state = host.app.state::<AppState>();
        let none = serde_json::json!({});
        let args = match message.payload() {
            InvokeBody::Json(v) => v,
            InvokeBody::Raw(_) => &none,
        };
        if !is_of(&state, args["opened"].as_str()) {
            return resolver.reject(ANOTHER);
        }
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
