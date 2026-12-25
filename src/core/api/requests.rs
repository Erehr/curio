//! Adds named by a request id: a repeat within ten minutes answers what the first answered, or that it still runs, and adds nothing.
//! Kept in the process that holds the library, where the add runs, and once answered in the library too: the repeat may find it in another process. What an add had brought in as that process ended is noted there as well, and a repeat goes on from it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{read, with_library, ApiError, ApiResult, Ctx};
use crate::core::db::{Db, DbResult};

const KEEP: Duration = Duration::from_secs(600);
const MOST: usize = 5000;

/// By opening of a library, caller and id, as a folder may have another library later: when it began, and its answer once it finished.
static SEEN: LazyLock<Mutex<HashMap<String, (Instant, Option<Value>)>>> = LazyLock::new(Default::default);

fn seen() -> MutexGuard<'static, HashMap<String, (Instant, Option<Value>)>> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Debug)]
pub struct Request {
    key: String,
    /// The same for the library's own database.
    kept: String,
    /// The same among the downloads, which are kept by the library's folder.
    named: String,
    pub id: String,
}

pub enum Begun {
    Fresh(Option<Request>),
    Repeat(Value),
}

pub fn begin(c: &Ctx, id: Option<&str>) -> Result<Begun, ApiError> {
    let Some(id) = id.map(str::trim).filter(|i| !i.is_empty()) else { return Ok(Begun::Fresh(None)) };
    if id.len() > 128 {
        return Err(ApiError::new("bad_request", "`requestId` is up to 128 characters"));
    }
    let (opening, library) = with_library(c.host, |lib| Ok((lib.ctx.opening().to_string(), lib.ctx.library_id.clone())))?;
    let caller = c.caller.token.clone().or_else(|| c.caller.plugin.clone()).unwrap_or_else(|| format!("{:?} {}", c.caller.kind, c.caller.name));
    let key = format!("{opening}\n{caller}\n{id}");
    let kept = hash(&format!("{caller}\n{id}"));
    let answered = read(c.host, |db| Ok(db.request_answer(&kept, KEEP)))?;
    let mut seen = seen();
    seen.retain(|_, (at, _)| at.elapsed() < KEEP);
    if let Some(answer) = seen.get(&key).map(|(_, a)| a.clone()).or(answered.map(Some)) {
        let mut v = answer.unwrap_or_else(|| json!({"success": true, "queued": true}));
        v["repeat"] = json!(true);
        return Ok(Begun::Repeat(v));
    }
    if seen.len() >= MOST {
        return Err(ApiError::new("busy", "Too many adds are remembered by request id; try again in a few minutes"));
    }
    seen.insert(key.clone(), (Instant::now(), None));
    Ok(Begun::Fresh(Some(Request { key, kept, named: hash(&format!("{library}\n{caller}\n{id}")), id: id.to_string() })))
}

/// A token's id must not lie in a file in the clear.
fn hash(key: &str) -> String {
    blake3::hash(key.as_bytes()).to_hex()[..32].to_string()
}

impl Request {
    /// Who asked with which id, for the downloads' file.
    pub fn key(&self) -> &str {
        &self.named
    }

    /// Notes each file the job brings in from here on, and has it go on from what an earlier one noted.
    pub fn follow(&self, db: &Db) -> DbResult<()> {
        db.begin_adding(&self.kept, KEEP)
    }

    /// The files an earlier run of this add had brought in.
    pub fn had(&self, db: &Db) -> DbResult<Vec<PathBuf>> {
        Ok(db.added_so_far(&self.kept, KEEP)?.into_iter().map(|(file, _)| PathBuf::from(file)).collect())
    }

    /// The add's answer, once it finished.
    pub fn done(&self, answer: &Value) {
        if let Some(e) = seen().get_mut(&self.key) {
            e.1 = Some(answer.clone());
        }
    }

    /// The same, where the add wrote to its library.
    pub fn done_in(&self, db: &Db, answer: &Value) {
        if let Err(e) = db.keep_request(&self.kept, answer, KEEP) {
            crate::core::system::logging::warn(&format!("a repeated API request may add its files again: {e}"));
        }
        self.done(answer);
    }

    /// An add that ended in an error with nothing added frees the id for a retry.
    pub fn forget(&self) {
        let mut seen = seen();
        if seen.get(&self.key).is_some_and(|e| e.1.is_none()) {
            seen.remove(&self.key);
        }
    }

    /// The call's own answer: kept unless the add still runs; an error with nothing added frees the id for a retry.
    pub fn finish(&self, out: &ApiResult) {
        match out {
            Ok(v) if v["queued"] == true => {}
            Ok(v) => self.done(v),
            Err(_) => self.forget(),
        }
    }
}
