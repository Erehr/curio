//! Sends the bytes of an upload to a library (`uploads`) from where it is, in pieces as large as the way there manages, and says which failures may pass by themselves.

use std::future::Future;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::{Method, StatusCode};
use serde_json::Value;

use crate::core::api::ApiError;
use crate::core::remote::client::Link;

const PIECE_LEAST: u64 = 1 << 20;
const PIECE_MOST: u64 = 16 << 20;
/// How long a piece should take: a lost connection costs no more than that.
const PIECE_TIME: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(1);
const RETRY_MOST: Duration = Duration::from_secs(30);

/// Why sending stopped.
pub(super) enum Stop {
    /// The way there is gone for now.
    Again(ApiError),
    /// An answer that won't change by itself.
    Final(ApiError),
    /// The person stopped it.
    Dropped,
}

/// What an upload's bytes come from, which also hears how far it is.
pub(super) trait Source: Sync {
    fn size(&self) -> u64;
    /// The bytes from `from` up to `to`.
    fn read(&self, from: u64, to: u64) -> impl Future<Output = Result<Bytes, Stop>> + Send;
    /// So many bytes are there or on their way; also said when nothing but time has passed.
    fn went(&self, sent: u64);
    fn stopped(&self) -> bool;
}

/// How long to wait before the next of several tries.
pub(super) fn pause(tries: u32) -> Duration {
    RETRY_MOST.min(RETRY * 2u32.saturating_pow(tries.min(10))).mul_f64(0.7 + fastrand::f64() * 0.6)
}

pub(super) fn refused(status: StatusCode, said: &Value) -> Stop {
    let e = ApiError { code: said["code"].as_str().unwrap_or(if status == StatusCode::NOT_FOUND { "missing" } else { "failed" }).into(), message: said["message"].as_str().map_or_else(|| format!("The computer answered {status}"), String::from), said: vec![] };
    if matches!(status.as_u16(), 408 | 421 | 429 | 502 | 503 | 504) { Stop::Again(e) } else { Stop::Final(e) }
}

/// Whether trying again by itself may help.
pub(super) fn passes(e: ApiError) -> Stop {
    if matches!(e.code.as_str(), "unreachable" | "local_network") { Stop::Again(e) } else { Stop::Final(e) }
}

/// Where an upload stands; None when the computer doesn't know it any more. `base` is the library's address there.
pub(super) async fn stands(link: &Link, base: &str, id: &str) -> Result<Option<Value>, Stop> {
    match link.call(Method::GET, &format!("{base}/uploads/{id}"), &[], None).await.map_err(passes)? {
        (s, at) if s.is_success() => Ok(Some(at)),
        (_, said) if said["code"] == "unknown_upload" => Ok(None),
        (s, said) => Err(refused(s, &said)),
    }
}

/// Sends what is missing of an upload that stands at `at`. Answers how it ended there: `added`, `kept`, `failed` or `cancelled`, or None when it isn't known any more.
pub(super) async fn push(link: &Link, base: &str, mut at: Value, source: &impl Source) -> Result<Option<Value>, Stop> {
    let id = at["id"].as_str().unwrap_or_default().to_string();
    let mut size = PIECE_LEAST;
    // the next piece is read while one is sent
    let mut ahead: Option<(u64, Bytes)> = None;
    loop {
        let from = at["offset"].as_u64().unwrap_or(0);
        source.went(from);
        match at["state"].as_str() {
            Some("receiving") => {}
            Some("adding") => {
                tokio::time::sleep(RETRY).await;
                match stands(link, base, &id).await? {
                    Some(now) => at = now,
                    None => return Ok(None),
                }
                continue;
            }
            _ => return Ok(Some(at)),
        }
        if source.stopped() {
            let _ = link.call(Method::DELETE, &format!("{base}/uploads/{id}"), &[], None).await;
            return Err(Stop::Dropped);
        }
        let piece = match ahead.take().filter(|(at, _)| *at == from) {
            Some((_, piece)) => piece,
            None => source.read(from, (from + size).min(source.size())).await?,
        };
        let to = from + piece.len() as u64;
        let headers = [("content-type", "application/offset+octet-stream".to_string()), ("upload-offset", from.to_string())];
        let path = format!("{base}/uploads/{id}");
        let sent = |n: u64| source.went(from + n);
        let send = async {
            let began = Instant::now();
            (link.call(Method::PATCH, &path, &headers, Some((piece, &sent))).await, began.elapsed())
        };
        let read = async { if to < source.size() { source.read(to, (to + size).min(source.size())).await.ok() } else { None } };
        let ((answer, took), next) = tokio::join!(send, read);
        ahead = next.map(|bytes| (to, bytes));
        at = match answer.map_err(passes)? {
            (s, at) if s.is_success() => at,
            // the answer to an earlier piece got lost
            (_, said) if said["code"] == "offset" => match stands(link, base, &id).await? {
                Some(now) => now,
                None => return Ok(None),
            },
            (_, said) if said["code"] == "unknown_upload" => return Ok(None),
            (s, said) => return Err(refused(s, &said)),
        };
        if to - from == size {
            let fits = size as f64 * PIECE_TIME.as_secs_f64() / took.as_secs_f64().max(0.001);
            size = (fits as u64).clamp(PIECE_LEAST, (4 * size).min(PIECE_MOST));
        }
    }
}
