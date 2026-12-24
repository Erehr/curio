//! The libraries kept on this device, for those here who ask a library as they ask another computer's: the app's page through the door, files on their way (`sending`) and transfers (`carrier`). Nothing leaves the process.

use std::sync::{Arc, OnceLock};

use axum::extract::Request;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use tower_service::Service as _;

use crate::core::api::ApiError;
use crate::core::remote::network::Computer;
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

static OPEN: OnceLock<Open> = OnceLock::new();

pub(crate) fn begin(open: Open) {
    let _ = OPEN.set(open);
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
