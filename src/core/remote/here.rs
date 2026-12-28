//! The libraries kept on this device, for those here who ask a library as they ask another computer's: the app's page through the door, files on their way (`sending`) and transfers (`carrier`). Nothing leaves the process.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use axum::extract::Request;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use tower_service::Service as _;

use crate::core::api::{self, ApiError};
use crate::core::plugins::pages::{page_id_ok, page_mime};
use crate::core::remote::network::Computer;
use crate::core::remote::pages::BASE;
use crate::core::remote::service::{self, Shares, TOKEN};
use crate::core::remote::sharing;

/// Stands for this device where another computer's id does (`network::Place`).
pub(crate) const HERE: &str = "here";

/// A library that is open here, and what answers for it.
pub(crate) struct Inside {
    app: Router,
    host: Arc<dyn Shares>,
}

impl Inside {
    pub(crate) fn new(host: Arc<dyn Shares>) -> Inside {
        Inside { app: service::answers(host.clone(), 0).0, host }
    }
}

/// This device as a computer of the list, for a `Link` to its libraries.
pub(crate) fn computer() -> Computer {
    Computer::new(HERE.into(), sharing::load().shown_name(), String::new(), vec![])
}

/// Finds the library with this id, and opens it if it isn't open yet.
type Open = fn(&str) -> Result<Arc<Inside>, ApiError>;
/// One of the window's own files.
type WebFile = fn(&str) -> Option<Vec<u8>>;

static OPEN: OnceLock<Open> = OnceLock::new();
static FILES: OnceLock<WebFile> = OnceLock::new();

pub(crate) fn begin(open: Open, files: WebFile) {
    let _ = OPEN.set(open);
    let _ = FILES.set(files);
}

/// What an address of `plugin`'s pages carries: it opens that plugin's files in that library and nothing else. `door` is the secret of this device's door, which a page mustn't see.
pub(super) fn page_key(door: &str, library: &str, plugin: &str) -> String {
    let own = blake3::derive_key("Curio plugin pages on this device", door.as_bytes());
    format!("{HERE}.{}", &blake3::keyed_hash(&own, format!("{}\n{plugin}", library.to_lowercase()).as_bytes()).to_hex()[..40])
}

/// Answers a plugin's page: `rest` is the plugin and its file, and `base` where the page has its files.
pub(super) async fn page(library: &str, rest: &str, base: HeaderValue, mut req: Request) -> Response {
    let Ok(to) = format!("/l/{library}/page/{rest}").parse() else { return StatusCode::BAD_REQUEST.into_response() };
    *req.uri_mut() = to;
    req.headers_mut().insert(BASE, base);
    answer(library.to_string(), req).await
}

/// What every plugin's page may load, as `router::page_kit` has it.
pub(super) fn kit(file: &str) -> Response {
    let found = if file == "curio.js" { Some(api::CLIENT_JS.as_bytes().to_vec()) } else { FILES.get().filter(|_| file.split('/').all(page_id_ok)).and_then(|f| f(&format!("plugin/{file}"))) };
    found.map_or_else(|| StatusCode::NOT_FOUND.into_response(), |bytes| ([(header::CONTENT_TYPE, page_mime(Path::new(file))), (header::CACHE_CONTROL, "no-cache")], bytes).into_response())
}

/// Answers a request for `/l/<library>/…`.
pub(super) async fn answer(library: String, mut req: Request) -> Response {
    let Some(open) = OPEN.get() else { return StatusCode::NOT_FOUND.into_response() };
    let inside = match tokio::task::spawn_blocking(move || open(&library)).await {
        Ok(Ok(inside)) => inside,
        Ok(Err(e)) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(e)).into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    // packing takes longer than it saves on the way through one process
    req.headers_mut().remove(header::ACCEPT_ENCODING);
    if let Ok(token) = HeaderValue::from_str(&inside.host.me().token) {
        req.headers_mut().insert(TOKEN, token);
    }
    let mut app = inside.app.clone();
    app.call(req).await.into_response()
}
