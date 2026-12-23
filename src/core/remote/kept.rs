//! Which files of libraries on other computers are on this device: `kept.db`, one for all of them, since the limit for opened files counts them together.
//! A file is in it once it is whole and in its place. Those `kept` stay for as long as they are wanted; the others are what was opened, or kept once, and go when room is needed, the ones not used for longest first.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::core::model::now_ms;
use crate::core::system::{app_dirs, logging};

type R<T> = Result<T, String>;

/// What a kept file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Form {
    /// The item's own file.
    Original,
    /// A smaller picture of it.
    Preview,
    /// What the other computer made of it for a player here.
    Converted,
    /// An answer of the other computer, by its address.
    Answer,
}

impl Form {
    const ALL: [Form; 4] = [Form::Original, Form::Preview, Form::Converted, Form::Answer];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Form::Original => "original",
            Form::Preview => "preview",
            Form::Converted => "converted",
            Form::Answer => "answer",
        }
    }

    pub(crate) fn named(name: &str) -> Option<Form> {
        Form::ALL.into_iter().find(|f| f.name() == name)
    }
}

#[derive(Clone, Debug)]
pub(super) struct File {
    pub(super) form: Form,
    /// The item's id, or the address of an answer.
    pub(super) key: String,
    /// Below `folder()`.
    pub(super) path: String,
    pub(super) bytes: u64,
    /// The size and date of the item's file this is of, as the library notes them.
    pub(super) size: i64,
    pub(super) mtime: Option<i64>,
    pub(super) etag: String,
    pub(super) mime: String,
    /// Which picture of a camera file it is (`service::RAW_SOURCE`).
    pub(super) source: String,
    pub(super) kept: bool,
}

/// Something the person chose to keep.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Chosen {
    /// `item`, `folder` or `smart`.
    pub(crate) kind: String,
    pub(crate) uid: String,
    /// `original` or `preview`.
    pub(crate) form: String,
}

/// Where the files are, whose paths in the index are relative to it.
pub(super) fn folder() -> PathBuf {
    app_dirs::data_dir().join("network")
}

fn e(err: impl std::fmt::Display) -> String {
    err.to_string()
}

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS files (
        library TEXT NOT NULL, form TEXT NOT NULL, key TEXT NOT NULL, path TEXT NOT NULL, bytes INTEGER NOT NULL,
        size INTEGER NOT NULL DEFAULT 0, mtime INTEGER, etag TEXT NOT NULL DEFAULT '', mime TEXT NOT NULL DEFAULT '', source TEXT NOT NULL DEFAULT '',
        kept INTEGER NOT NULL DEFAULT 0, used INTEGER NOT NULL, PRIMARY KEY (library, form, key)
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS idx_files_used ON files(used) WHERE kept = 0;
    CREATE TABLE IF NOT EXISTS chosen (
        library TEXT NOT NULL, kind TEXT NOT NULL, uid TEXT NOT NULL, form TEXT NOT NULL, added INTEGER NOT NULL, PRIMARY KEY (library, kind, uid)
    ) WITHOUT ROWID;";

/// This process's connection; other processes have their own.
static INDEX: Mutex<Option<Connection>> = Mutex::new(None);

fn open() -> R<Connection> {
    std::fs::create_dir_all(folder()).map_err(e)?;
    let c = Connection::open(folder().join("kept.db")).map_err(e)?;
    c.busy_timeout(Duration::from_secs(10)).map_err(e)?;
    c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;").map_err(e)?;
    c.execute_batch(SCHEMA).map_err(e)?;
    Ok(c)
}

fn with<T>(f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> R<T> {
    let mut index = INDEX.lock();
    if index.is_none() {
        *index = Some(open()?);
    }
    f(index.as_mut().expect("just opened")).map_err(e)
}

const COLUMNS: &str = "form, key, path, bytes, size, mtime, etag, mime, source, kept";

fn file(r: &rusqlite::Row) -> rusqlite::Result<File> {
    let form: String = r.get(0)?;
    Ok(File { form: Form::named(&form).unwrap_or(Form::Answer), key: r.get(1)?, path: r.get(2)?, bytes: r.get::<_, i64>(3)? as u64, size: r.get(4)?, mtime: r.get(5)?, etag: r.get(6)?, mime: r.get(7)?, source: r.get(8)?, kept: r.get::<_, i64>(9)? != 0 })
}

/// The files of a library's items.
pub(super) fn files(library: &str) -> R<HashMap<(Form, String), File>> {
    with(|c| {
        let mut st = c.prepare(&format!("SELECT {COLUMNS} FROM files WHERE library = ? AND form <> 'answer'"))?;
        let rows = st.query_map([library], file)?;
        rows.map(|r| r.map(|f| ((f.form, f.key.clone()), f))).collect()
    })
}

pub(super) fn find(library: &str, form: Form, key: &str) -> Option<File> {
    with(|c| c.query_row(&format!("SELECT {COLUMNS} FROM files WHERE library = ? AND form = ? AND key = ?"), params![library, form.name(), key], file).optional()).ok()?
}

pub(super) fn note(library: &str, f: &File) -> R<()> {
    with(|c| {
        c.execute(
            "INSERT INTO files(library, form, key, path, bytes, size, mtime, etag, mime, source, kept, used) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(library, form, key) DO UPDATE SET path = ?4, bytes = ?5, size = ?6, mtime = ?7, etag = ?8, mime = ?9, source = ?10, kept = ?11, used = ?12",
            params![library, f.form.name(), f.key, f.path, f.bytes as i64, f.size, f.mtime, f.etag, f.mime, f.source, f.kept, now_ms()],
        )
    })
    .map(|_| ())
}

/// It was read just now.
pub(super) fn used(library: &str, form: Form, key: &str) {
    let _ = with(|c| c.execute("UPDATE files SET used = ? WHERE library = ? AND form = ? AND key = ?", params![now_ms(), library, form.name(), key]));
}

/// Whether these stay (`true`) or are let go of when room is needed.
pub(super) fn keep(library: &str, which: &[(Form, String)], kept: bool) -> R<()> {
    with(|c| {
        let tx = c.transaction()?;
        {
            let mut st = tx.prepare("UPDATE files SET kept = ?, used = ? WHERE library = ? AND form = ? AND key = ?")?;
            for (form, key) in which {
                st.execute(params![kept, now_ms(), library, form.name(), key])?;
            }
        }
        tx.commit()
    })
}

/// Deletes files, and forgets those that are gone. One that is being read stays until the next time.
pub(super) fn drop_files(library: &str, which: Vec<File>) -> R<usize> {
    let base = folder();
    let gone: Vec<File> = which
        .into_iter()
        // one without a path only says that the item's own file will do
        .filter(|f| f.path.is_empty() || match std::fs::remove_file(base.join(&f.path)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                logging::warn(&format!("a file of a library on another computer couldn't be removed: {e}"));
                false
            }
            _ => true,
        })
        .collect();
    with(|c| {
        let tx = c.transaction()?;
        {
            let mut st = tx.prepare("DELETE FROM files WHERE library = ? AND form = ? AND key = ?")?;
            for f in &gone {
                st.execute(params![library, f.form.name(), f.key])?;
            }
        }
        tx.commit()
    })?;
    Ok(gone.len())
}

/// Lets go of what wasn't used for longest until the rest that isn't kept fits in `limit`.
pub(super) fn trim(limit: u64) -> R<()> {
    loop {
        let (over, oldest) = with(|c| {
            let all: i64 = c.query_row("SELECT COALESCE(sum(bytes), 0) FROM files WHERE kept = 0", [], |r| r.get(0))?;
            let over = all - limit as i64;
            if over <= 0 {
                return Ok((0, vec![]));
            }
            let mut st = c.prepare(&format!("SELECT {COLUMNS}, library FROM files WHERE kept = 0 ORDER BY used LIMIT 500"))?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(10)?, file(r)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((over, rows))
        })?;
        if oldest.is_empty() {
            return Ok(());
        }
        let mut left = over;
        let mut by_library: HashMap<String, Vec<File>> = HashMap::new();
        for (library, f) in oldest {
            if left <= 0 {
                break;
            }
            left -= f.bytes as i64;
            by_library.entry(library).or_default().push(f);
        }
        let mut dropped = 0;
        for (library, files) in by_library {
            dropped += drop_files(&library, files)?;
        }
        // what is left is being read
        if dropped == 0 {
            return Ok(());
        }
    }
}

/// How much was opened and may go: bytes and files.
pub(crate) fn opened() -> (u64, u64) {
    with(|c| c.query_row("SELECT COALESCE(sum(bytes), 0), count(*) FROM files WHERE kept = 0", [], |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)))).unwrap_or_default()
}

/// The items kept here, and how much their files take.
pub(crate) fn kept_items(library: &str) -> R<(Vec<String>, u64)> {
    with(|c| {
        let mut st = c.prepare("SELECT key, sum(bytes) FROM files WHERE library = ? AND kept = 1 GROUP BY key")?;
        let rows = st.query_map([library], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let bytes = rows.iter().map(|r| r.1).sum();
        Ok((rows.into_iter().map(|r| r.0).collect(), bytes))
    })
}

pub(crate) fn chosen(library: &str) -> R<Vec<Chosen>> {
    with(|c| {
        let mut st = c.prepare("SELECT kind, uid, form FROM chosen WHERE library = ? ORDER BY added, kind, uid")?;
        let rows = st.query_map([library], |r| Ok(Chosen { kind: r.get(0)?, uid: r.get(1)?, form: r.get(2)? }))?;
        rows.collect()
    })
}

pub(crate) fn choose(library: &str, which: &[Chosen]) -> R<()> {
    with(|c| {
        let tx = c.transaction()?;
        for x in which {
            tx.execute("INSERT INTO chosen(library, kind, uid, form, added) VALUES(?1, ?2, ?3, ?4, ?5) ON CONFLICT(library, kind, uid) DO UPDATE SET form = ?4", params![library, x.kind, x.uid, x.form, now_ms()])?;
        }
        tx.commit()
    })
}

pub(crate) fn unchoose(library: &str, which: &[(String, String)]) -> R<()> {
    with(|c| {
        let tx = c.transaction()?;
        for (kind, uid) in which {
            tx.execute("DELETE FROM chosen WHERE library = ? AND kind = ? AND uid = ?", params![library, kind, uid])?;
        }
        tx.commit()
    })
}

/// Forgets everything of a library whose copy is removed.
pub(super) fn forget(library: &str) -> R<()> {
    with(|c| {
        c.execute("DELETE FROM chosen WHERE library = ?", [library])?;
        c.execute("DELETE FROM files WHERE library = ? AND form <> 'answer'", [library])
    })
    .map(|_| ())
}

/// Forgets what was opened of a library that leaves the list.
pub(super) fn forget_opened(library: &str) -> R<()> {
    with(|c| c.execute("DELETE FROM files WHERE library = ?", [library])).map(|_| ())
}

/// A path of the index for a file below `folder()`.
pub(super) fn named_in(path: &Path) -> String {
    path.strip_prefix(folder()).unwrap_or(path).to_string_lossy().replace('\\', "/")
}
