//! SQLite persistence. One row per asset, incremental writes, WAL journaling, versioned
//! migrations. Every write touches only the rows it changes — renaming, tagging or rating one
//! asset never rewrites the library.

pub mod assets;
pub mod connections;
mod duplicates;
mod edits;
pub mod fields;
mod file_ops;
mod folders;
mod origins;
pub(crate) mod pictures;
mod placements;
mod plugins;
mod reader_queue;
mod requests;
pub(crate) mod roots;
pub(crate) mod row_ids;
pub mod schema;
mod search;
mod smart_folders;
mod tags;
mod text_index;

use crate::core::db::schema::SCHEMA_VERSION;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::functions::FunctionFlags;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{params, Connection, OptionalExtension};

use crate::core::images::color;
use crate::core::system::filesystem;
use crate::core::model::*;
use crate::core::db::schema::MIGRATIONS;

pub type DbResult<T> = Result<T, String>;

pub fn read_only_message(label: &str) -> String {
    format!("“{label}” is read-only in this library, so Curio doesn't write files there. Change it in Settings › Storage.")
}

/// Queues every file entry of the trashed managed items for the Recycle Bin; `?1` is the time. Linked originals aren't ours to remove.
/// `sub`: folder `?1` and every folder below it.
const SUBTREE: &str = "WITH RECURSIVE sub(id) AS (SELECT ?1 UNION ALL SELECT f.id FROM folders f JOIN sub ON f.parent_id = sub.id)";

/// An item wholly in the trash, or with a folder entry there.
const IN_TRASH: &str = "a.deleted = 1 OR EXISTS (SELECT 1 FROM trashed_entries t WHERE t.asset_id = a.id)";

/// A row that is an item of its own, not a file grouped into another item; every query listing or counting items needs it.
pub const ITEMS: &str = "a.part_of IS NULL";

/// An `assets` row whose file is in the library's store: only those take a placement's path as their own.
const IN_STORE: &str = "root_id IN (SELECT id FROM roots WHERE kind = 'managed')";

/// Items in no folder, excluding full locations whose files already live in their own folders on disk.
const UNCATEGORIZED: &str = "NOT EXISTS (SELECT 1 FROM asset_folders f WHERE f.asset_id = a.id) AND a.root_id IN (SELECT id FROM roots WHERE kind = 'managed' OR explicit_only <> 0)";

const PURGE_OPS: &str = "INSERT INTO file_ops(kind, root_id, rel_path, asset_uid, size, mtime, created_at) SELECT 'recycle', a.root_id, COALESCE(p.rel_path, a.rel_path), a.uid, a.size, a.mtime, ?1 FROM assets a JOIN roots r ON r.id = a.root_id LEFT JOIN placements p ON p.asset_id = a.id WHERE a.deleted = 1 AND r.kind = 'managed'";

/// The file of a purged item (`?2`) in a location, on a phone: the photo itself is what a person deletes there, so it goes to the phone's bin where Curio organizes files.
const PURGE_PHOTO: &str = "INSERT INTO file_ops(kind, root_id, rel_path, asset_uid, size, mtime, created_at) SELECT 'recycle', a.root_id, a.rel_path, a.uid, a.size, a.mtime, ?1 FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.deleted = 1 AND a.status <> 2 AND a.id = ?2 AND r.kind = 'linked' AND access_now(r.path, r.access) = 'organize'";

/// Remembers a purged linked file (`?1`, the item) so the scanner doesn't add it back. Roots of single added files never pick up new files, so they need no rows.
/// The item's filter is part of the WHERE here: anything appended would land after the upsert clause.
const PURGE_FORGET: &str = "INSERT INTO forgotten_files(root_id, rel_path, size, mtime) SELECT a.root_id, a.rel_path, a.size, a.mtime FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.deleted = 1 AND r.kind = 'linked' AND r.explicit_only = 0 AND a.id = ?1 ON CONFLICT(root_id, rel_path) DO UPDATE SET size = excluded.size, mtime = excluded.mtime";

/// Collects and stats store links of indexed items matching `filter` (on `a`, the item) BEFORE starting a write transaction, so disk I/O stays off the SQLite write lock.
fn find_link_recycles(conn: &Connection, filter: &str) -> DbResult<Option<(i64, Vec<(String, String, Option<i64>, Option<i64>)>)>> {
    let store: Option<(i64, String)> = conn.query_row("SELECT id, path FROM roots WHERE kind = 'managed' ORDER BY id LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(e)?;
    let Some((root, base)) = store else { return Ok(None) };
    let rows: Vec<(String, String)> = {
        let mut st = conn.prepare(&format!("SELECT p.rel_path, uid_text(a.uid) FROM placements p JOIN assets a ON a.id = p.asset_id JOIN roots r ON r.id = a.root_id WHERE r.kind <> 'managed' AND {filter}")).map_err(e)?;
        let q = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
        q.filter_map(|r| r.ok()).collect()
    };
    let statted = rows
        .into_iter()
        .map(|(rel, uid)| {
            let st = filesystem::stat(&filesystem::db_to_abs(&base, &rel)).ok();
            (rel, uid, st.as_ref().map(|s| s.size as i64), st.as_ref().and_then(|s| s.mtime))
        })
        .collect();
    Ok(Some((root, statted)))
}

fn insert_link_recycles(conn: &Connection, pending: Option<(i64, Vec<(String, String, Option<i64>, Option<i64>)>)>) -> DbResult<()> {
    let Some((root, rows)) = pending else { return Ok(()) };
    if rows.is_empty() {
        return Ok(());
    }
    let now = now_ms();
    let mut st = conn.prepare_cached("INSERT INTO file_ops(kind, root_id, rel_path, asset_uid, size, mtime, created_at) VALUES('recycle', ?, ?, uid_bytes(?), ?, ?, ?)").map_err(e)?;
    for (rel, uid, size, mtime) in rows {
        st.execute(params![root, rel, uid, size, mtime, now]).map_err(e)?;
    }
    Ok(())
}

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

/// A path as SQLite takes it with parameters after it.
fn file_uri(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = if cfg!(windows) { path.replace('\\', "/") } else { path.into_owned() };
    let plain = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'.' | b'_' | b':');
    let written: String = path.as_bytes().iter().map(|b| if plain(b) { (*b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("file://{}{written}", if path.starts_with('/') { "" } else { "/" })
}

/// Reads the database through memory where that is safe: outside Windows, reading a mapped page of a drive that went away ends the program, where an ordinary read only fails.
fn map_pages(conn: &Connection, path: &Path) -> DbResult<()> {
    if cfg!(windows) || filesystem::volume_hint(path).is_none() {
        conn.execute_batch("PRAGMA mmap_size = 268435456;").map_err(e)?;
    }
    Ok(())
}

/// Why a field can't be filtered, sorted, searched or written.
pub fn not_indexed(key: &str) -> String {
    format!("Field '{key}' isn't indexed (Settings › Fields)")
}

pub struct Db {
    pub conn: Connection,
    pub path: PathBuf,
    /// Set where this reads a copy of another computer's library (`open_copy`).
    pub(crate) copy: Option<Arc<CopyFiles>>,
    /// Files written for the open transaction, and those it lets go of (`Db::write_beside`).
    beside: std::cell::RefCell<Vec<pictures::Beside>>,
    /// The API's add whose files are being brought in (`Db::begin_adding`).
    adding: std::cell::RefCell<Option<requests::Adding>>,
    /// Dropped after `conn`, which has ended by then.
    _open: connections::Open,
}

/// Where the files of a copy of another computer's library are. Its rows name paths of that computer, which here lead nowhere or to something else, so a file is found by its item instead.
pub(crate) struct CopyFiles {
    pub(crate) dir: PathBuf,
    /// Held for as long as the database file is read, which keeps a sync from writing into it.
    pub(crate) _reading: Option<std::fs::File>,
    /// Set where the database is one of this device's own, with the edits made offline (`remote::overlay`).
    pub(crate) edited: bool,
}

impl CopyFiles {
    /// Where an item's own file is, or would be.
    pub(crate) fn of(dir: &Path, uid: &str, ext: &str) -> PathBuf {
        let key = crate::core::thumbs::cache_key(uid);
        // the extension comes from elsewhere and is part of a path here
        let ext: String = ext.chars().filter(|c| c.is_alphanumeric()).take(16).collect();
        dir.join(&key[key.len() - 2..]).join(if ext.is_empty() { key.to_string() } else { format!("{key}.{ext}") })
    }
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Counts {
    pub all: i64,
    pub favorites: i64,
    pub uncategorized: i64,
    pub untagged: i64,
    pub trash: i64,
    pub missing: i64,
    pub recent: i64,
    pub tags: i64,
    /// Bytes of every file not in the trash.
    pub size: i64,
}

impl Db {
    /// Open a library's database, which must be there: made anew where a drive that went away belongs, an empty one would take its place.
    pub fn open(path: &Path) -> DbResult<Db> {
        Self::open_with(path, rusqlite::OpenFlags::default() - rusqlite::OpenFlags::SQLITE_OPEN_CREATE)
    }

    /// Open the database of a library being opened or made, which may still lack one.
    pub fn open_or_create(path: &Path) -> DbResult<Db> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(e)?;
        }
        Self::open_with(path, rusqlite::OpenFlags::default())
    }

    fn open_with(path: &Path, flags: rusqlite::OpenFlags) -> DbResult<Db> {
        let open = connections::Open::new(path)?;
        let conn = Connection::open_with_flags(path, flags).map_err(e)?;
        Self::setup(conn, path, open)
    }

    /// Open without running migrations, for checking a file that may not be a live library
    /// (a backup about to be restored). Refuses a database whose floor is above this build.
    pub fn open_unmigrated(path: &Path) -> DbResult<Db> {
        let open = connections::Open::new(path)?;
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(e)?;
        conn.busy_timeout(std::time::Duration::from_millis(8000)).map_err(e)?;
        register_functions(&conn).map_err(e)?;
        let db = Db { conn, path: path.to_path_buf(), copy: None, beside: Default::default(), adding: Default::default(), _open: open };
        db.check_floor().map_err(|s| s.text())?;
        Ok(db)
    }

    /// Opens a copy of another computer's library for reading (`remote::replica`). Nothing writes to such a file while it is read, so SQLite is told that it never changes and leaves nothing beside it.
    pub(crate) fn open_copy(path: &Path, files: Arc<CopyFiles>) -> DbResult<Db> {
        if files.edited {
            return Self::open_overlay(path, files);
        }
        let open = connections::Open::new(path)?;
        let conn = Connection::open_with_flags(format!("{}?immutable=1", file_uri(path)), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(e)?;
        conn.execute_batch("PRAGMA query_only = ON; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -65536;").map_err(e)?;
        map_pages(&conn, path)?;
        register_functions(&conn).map_err(e)?;
        let db = Db { conn, path: path.to_path_buf(), copy: Some(files), beside: Default::default(), adding: Default::default(), _open: open };
        db.check_floor().map_err(|s| s.text())?;
        Ok(db)
    }

    /// Opens a database made of such a copy, with the edits made here offline. It is made anew when it is lost, so nothing waits for the drive, and it is never brought to another schema.
    pub(crate) fn open_overlay(path: &Path, files: Arc<CopyFiles>) -> DbResult<Db> {
        let open = connections::Open::new(path)?;
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(e)?;
        conn.busy_timeout(std::time::Duration::from_millis(8000)).map_err(e)?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = OFF; PRAGMA foreign_keys = ON; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -65536;").map_err(e)?;
        register_functions(&conn).map_err(e)?;
        row_ids::keep_last_ids(&conn).map_err(e)?;
        let db = Db { conn, path: path.to_path_buf(), copy: Some(files), beside: Default::default(), adding: Default::default(), _open: open };
        db.check_floor().map_err(|s| s.text())?;
        Ok(db)
    }

    /// The file of an item whose row says `root` and `rel`.
    pub(super) fn file_at(&self, root: &str, rel: &str, uid: &str, ext: &str) -> PathBuf {
        match &self.copy {
            Some(c) => CopyFiles::of(&c.dir, uid, ext),
            None => filesystem::db_to_abs(root, rel),
        }
    }

    /// Check whether a library file on disk requires a newer version of Curio, without modifying it.
    pub fn floor_refusal(path: &Path) -> Option<crate::core::said::Said> {
        let open = connections::Open::new(path).ok()?;
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        let db = Db { conn, path: path.to_path_buf(), copy: None, beside: Default::default(), adding: Default::default(), _open: open };
        db.check_floor().err()
    }

    pub fn schema_floor(&self) -> i64 {
        self.meta_get("schema_floor").and_then(|s| s.parse().ok()).unwrap_or(1)
    }

    pub fn check_floor(&self) -> Result<(), crate::core::said::Said> {
        let current = self.schema_version();
        if current <= SCHEMA_VERSION || self.schema_floor() <= SCHEMA_VERSION {
            return Ok(());
        }
        Err(match self.meta_get("schema_floor_app").filter(|s| !s.trim().is_empty()) {
            Some(ver) => crate::core::said::Said::new("errors.library.needsVersion", serde_json::json!({"version": ver}), format!("This library needs Curio {ver} or newer.")),
            None => crate::core::said::Said::new("errors.library.tooNew", serde_json::Value::Null, "This library was saved by a newer version of Curio."),
        })
    }

    /// Waits until the drive holds what was committed, before files that only it accounts for are deleted: a commit alone can be lost to a power cut or an unplugged drive.
    pub fn settle(&self) -> DbResult<()> {
        self.conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(())).map_err(e)
    }

    fn setup(conn: Connection, path: &Path, open: connections::Open) -> DbResult<Db> {
        conn.busy_timeout(std::time::Duration::from_millis(8000)).map_err(e)?;
        let pragmas = "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -65536;";
        conn.execute_batch(pragmas).map_err(e)?;
        // Windows refuses SetEndOfFile on memory-mapped files (ERROR_USER_MAPPED_FILE), which prevents VACUUM from shrinking library.db while any other connection holds an mmap view.
        #[cfg(not(target_os = "windows"))]
        map_pages(&conn, path)?;
        register_functions(&conn).map_err(e)?;
        let mut db = Db { conn, path: path.to_path_buf(), copy: None, beside: Default::default(), adding: Default::default(), _open: open };
        db.migrate()?;
        row_ids::keep_last_ids(&db.conn).map_err(e)?;
        Ok(db)
    }

    /// Apply pending migrations inside one transaction each; the user_version is the source of truth.
    pub fn migrate(&mut self) -> DbResult<()> {
        let current: i64 = self.conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(e)?;
        if current > SCHEMA_VERSION {
            self.check_floor().map_err(|s| s.text())?;
            return Ok(());
        }
        // only the first connection of an open sees pending migrations; later ones skip this
        if current > 0 && current < SCHEMA_VERSION {
            if self.path != Path::new(":memory:") {
                let dir = self.pre_migration_backup(current)?;
                crate::core::system::logging::info(&format!("backed up the library before migrating from schema {current}: {}", dir.display()));
            }
            // record the pre-migration schema when absent so catch_up_if_needed runs derived-data rebuilds once
            self.conn.execute("INSERT OR IGNORE INTO meta(key, value) VALUES('written_by', ?1)", [current.to_string()]).map_err(e)?;
        }
        for (i, m) in MIGRATIONS.iter().enumerate().skip(current as usize) {
            let ver = (i + 1) as i64;
            let tx = self.conn.transaction().map_err(e)?;
            tx.execute_batch(m.sql).map_err(|err| format!("migration v{ver} failed: {err}"))?;
            if m.floor == schema::Floor::Raise {
                tx.execute("INSERT INTO meta(key, value) VALUES('schema_floor', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [ver.to_string()]).map_err(e)?;
                tx.execute("INSERT INTO meta(key, value) VALUES('schema_floor_app', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [env!("CURIO_VERSION")]).map_err(e)?;
            }
            tx.execute_batch(&format!("PRAGMA user_version = {ver}")).map_err(e)?;
            tx.commit().map_err(e)?;
        }
        Ok(())
    }

    /// Run idempotent catch-up steps for migrations newer than the build that last wrote to this library.
    pub fn catch_up_if_needed(&mut self) -> DbResult<()> {
        let prev: i64 = self.meta_get("written_by").and_then(|s| s.parse().ok()).unwrap_or(0);
        if prev <= 0 || prev >= SCHEMA_VERSION {
            return Ok(());
        }
        let applied = (self.schema_version().min(SCHEMA_VERSION) as usize).min(MIGRATIONS.len());
        let mut refresh_fts = false;
        let mut refresh_groups = false;
        let mut requeue_meta = false;
        let mut requeue_thumbs = false;
        let mut pack_palettes = false;
        for m in &MIGRATIONS[prev as usize..applied] {
            for step in m.catch_up {
                match step {
                    schema::CatchUp::Sql(sql) => self.tx(|db| db.conn.execute_batch(sql).map_err(e))?,
                    schema::CatchUp::RefreshFts => refresh_fts = true,
                    schema::CatchUp::RefreshGroups => refresh_groups = true,
                    schema::CatchUp::RequeueMeta => requeue_meta = true,
                    schema::CatchUp::RequeueThumbs => requeue_thumbs = true,
                    schema::CatchUp::PackPalettes => pack_palettes = true,
                }
            }
        }
        if pack_palettes {
            let asset_rows: Vec<(AssetId, String)> = {
                let mut st = self.conn.prepare("SELECT id, palette FROM assets WHERE typeof(palette) = 'text'").map_err(e)?;
                let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
                rows.filter_map(|r| r.ok()).collect()
            };
            for chunk in asset_rows.chunks(2000) {
                self.tx(|db| {
                    let mut st = db.conn.prepare_cached("UPDATE assets SET palette = ? WHERE id = ?").map_err(e)?;
                    for (id, raw) in chunk {
                        let parsed = color::palette_from_json(raw);
                        let blob = (!parsed.is_empty()).then(|| color::pack_palette(&parsed));
                        st.execute(params![blob, id]).map_err(e)?;
                    }
                    Ok(())
                })?;
            }
            let folder_rows: Vec<(i64, String)> = {
                let mut st = self.conn.prepare("SELECT id, cover_palette FROM folders WHERE typeof(cover_palette) = 'text'").map_err(e)?;
                let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
                rows.filter_map(|r| r.ok()).collect()
            };
            if !folder_rows.is_empty() {
                self.tx(|db| {
                    let mut st = db.conn.prepare_cached("UPDATE folders SET cover_palette = ? WHERE id = ?").map_err(e)?;
                    for (id, raw) in &folder_rows {
                        let parsed = color::palette_from_json(raw);
                        let blob = (!parsed.is_empty()).then(|| color::pack_palette(&parsed));
                        st.execute(params![blob, id]).map_err(e)?;
                    }
                    Ok(())
                })?;
            }
        }
        if refresh_fts || refresh_groups {
            let ids: Vec<AssetId> = {
                let wanted = if refresh_fts { "SELECT id FROM assets WHERE part_of IS NULL" } else { "SELECT DISTINCT part_of FROM assets WHERE part_of IS NOT NULL AND part_rule = 'user'" };
                let mut st = self.conn.prepare(wanted).map_err(e)?;
                let rows = st.query_map([], |r| r.get(0)).map_err(e)?;
                rows.filter_map(|r| r.ok()).collect()
            };
            for chunk in ids.chunks(500) {
                self.tx(|db| db.refresh_fts(chunk))?;
            }
            if refresh_fts {
                self.conn.execute("INSERT INTO asset_fts(asset_fts) VALUES('optimize')", []).map_err(e)?;
            }
        }
        if requeue_meta {
            self.conn.execute("UPDATE assets SET meta_state = 0 WHERE status = 0 AND part_of IS NULL", []).map_err(e)?;
        }
        if requeue_thumbs {
            self.conn.execute("UPDATE assets SET thumb_state = CASE WHEN thumb_state = 0 THEN 0 ELSE 3 END, thumb_ver = thumb_ver + 1 WHERE status = 0 AND part_of IS NULL", []).map_err(e)?;
        }
        Ok(())
    }

    /// Copy the database to `backups/pre-migration-v<from>-<stamp>/library.db` next to it and
    /// check the copy. Any failure stops the migration, so the library stays on its old schema.
    fn pre_migration_backup(&self, from: i64) -> DbResult<PathBuf> {
        let fail = |what: String| format!("Couldn't back up the library before upgrading it, so it was left unchanged: {what}");
        let base = self.path.parent().unwrap_or(Path::new(".")).join("backups");
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let mut dir = base.join(format!("pre-migration-v{from}-{stamp}"));
        let mut n = 1;
        while dir.exists() {
            n += 1;
            dir = base.join(format!("pre-migration-v{from}-{stamp}-{n}"));
        }
        let dest = dir.join("library.db");
        self.backup_to(&dest).map_err(fail)?;
        let copy = Db::open_unmigrated(&dest).map_err(fail)?;
        let ok = copy.integrity_check(true).map_err(fail)?;
        if ok != vec!["ok".to_string()] {
            return Err(fail(format!("the copy failed its check ({})", ok.join("; "))));
        }
        if copy.schema_version() != from {
            return Err(fail(format!("the copy has schema {} instead of {from}", copy.schema_version())));
        }
        Ok(dir)
    }

    pub fn schema_version(&self) -> i64 {
        self.conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap_or(0)
    }

    /// Logical byte size (`page_count * page_size`) and freelist byte size (`freelist_count * page_size`).
    pub fn page_bytes(&self) -> (u64, u64) {
        let page_size: i64 = self.conn.query_row("PRAGMA page_size", [], |r| r.get(0)).unwrap_or(0);
        let page_count: i64 = self.conn.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap_or(0);
        let free_pages: i64 = self.conn.query_row("PRAGMA freelist_count", [], |r| r.get(0)).unwrap_or(0);
        let ps = page_size.max(0) as u64;
        (ps.saturating_mul(page_count.max(0) as u64), ps.saturating_mul(free_pages.max(0) as u64))
    }

    // ------------------------------------------------------------ maintenance

    pub fn integrity_check(&self, quick: bool) -> DbResult<Vec<String>> {
        let sql = if quick { "PRAGMA quick_check" } else { "PRAGMA integrity_check" };
        let mut st = self.conn.prepare(sql).map_err(e)?;
        let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// Database optimisation: refresh planner stats, merge FTS segments, optionally compact with VACUUM, and checkpoint WAL.
    pub fn optimize(&self, compact: bool) -> DbResult<()> {
        self.refresh_statistics()?;
        self.conn.execute("INSERT INTO asset_fts(asset_fts) VALUES('optimize')", []).map_err(e)?;
        if compact {
            self.conn.execute("VACUUM", []).map_err(e)?;
        }
        let tries = if compact { 20 } else { 1 };
        for i in 0..tries {
            let (busy, log): (i64, i64) = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
            if busy == 0 && log == 0 {
                break;
            }
            if i + 1 < tries {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        Ok(())
    }

    /// The planner's statistics brought up to date. Ones taken while an import had only begun make SQLite plan for a tiny
    /// library, so they are measured again when a main table's row count is off by half or more; otherwise SQLite's own
    /// check decides, over every table (0x10002), not only those this connection has read. Sampled, so it stays quick.
    pub fn refresh_statistics(&self) -> DbResult<()> {
        let mut stale = false;
        for table in ["assets", "asset_tags", "asset_folders", "tags", "folders"] {
            let counted: i64 = self.conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).map_err(e)?;
            let noted: Option<i64> = self
                .conn
                .query_row("SELECT max(CAST(stat AS INTEGER)) FROM sqlite_stat1 WHERE tbl = ?", [table], |r| r.get(0))
                .optional()
                .ok()
                .flatten()
                .flatten();
            if noted.is_some_and(|n| counted > n.max(1) * 2 || n > counted.max(1) * 2) {
                stale = true;
                break;
            }
        }
        let measure = if stale { "ANALYZE;" } else { "PRAGMA optimize = 0x10002;" };
        self.conn.execute_batch(&format!("PRAGMA analysis_limit = 1000; {measure} PRAGMA analysis_limit = 0;")).map_err(e)
    }

    /// Consistent online backup into a single file.
    pub fn backup_to(&self, dest: &Path) -> DbResult<()> {
        if dest.exists() {
            return Err(format!("{} already exists", dest.display()));
        }
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p).map_err(e)?;
        }
        self.conn.execute("VACUUM INTO ?", [dest.to_string_lossy().to_string()]).map_err(e)?;
        Self::forget_openings(dest)
    }

    /// For a copy of a library's database: pages elsewhere must not go on with row ids given out after it was made (`library::note_opening`).
    pub fn forget_openings(copy: &Path) -> DbResult<()> {
        Connection::open(copy).and_then(|c| c.execute("DELETE FROM meta WHERE key = 'openings'", [])).map(|_| ()).map_err(e)
    }

    /// For a database about to be restored: it is an earlier state than the files beside it, and says where they belong until `store::outside::reconcile` has looked at them once.
    pub fn note_restored(copy: &Path) -> DbResult<()> {
        Connection::open(copy).and_then(|c| c.execute("INSERT INTO meta(key, value) VALUES('restored', '1') ON CONFLICT(key) DO UPDATE SET value = excluded.value", [])).map(|_| ()).map_err(e)
    }

    pub fn meta_get(&self, key: &str) -> Option<String> {
        self.conn.query_row("SELECT value FROM meta WHERE key = ?", [key], |r| r.get(0)).optional().ok().flatten()
    }

    pub fn meta_set(&self, key: &str, value: &str) -> DbResult<()> {
        self.conn
            .execute("INSERT INTO meta(key, value) VALUES(?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [key, value])
            .map_err(e)?;
        Ok(())
    }

    // ------------------------------------------------------------ transactions helper

    /// After a panic inside a transaction, so the connection can be used again.
    pub fn rollback_open(&self) {
        self.undo_beside(0);
        if !self.conn.is_autocommit() {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }

    pub fn tx<T>(&mut self, f: impl FnOnce(&Db) -> DbResult<T>) -> DbResult<T> {
        self.in_tx(|db| f(db))
    }

    /// All or nothing. Inside another transaction this becomes a savepoint, so it nests (the writer runs every edit in one).
    pub fn in_tx<T>(&mut self, f: impl FnOnce(&mut Db) -> DbResult<T>) -> DbResult<T> {
        let outer = self.conn.is_autocommit();
        self.conn.execute_batch(if outer { "BEGIN IMMEDIATE" } else { "SAVEPOINT tx" }).map_err(e)?;
        let beside = self.beside.borrow().len();
        let res = f(self).and_then(|v| self.conn.execute_batch(if outer { "COMMIT" } else { "RELEASE tx" }).map(|_| v).map_err(e));
        if res.is_err() {
            self.undo_beside(beside);
            let _ = self.conn.execute_batch(if outer { "ROLLBACK" } else { "ROLLBACK TO tx; RELEASE tx" });
        } else if outer {
            self.done_beside();
        }
        res
    }
}

/// Key that two store paths share when they differ only in case: such names can't coexist on Windows, nor in a library moved between systems.
/// Case-folded key of a path, one char for one char: a char whose lower case has another length (Turkish İ) stays as it is, so prefixes and lengths of a path and its key line up.
pub fn fold_path(rel: &str) -> String {
    rel.chars()
        .map(|c| {
            let mut low = c.to_lowercase();
            match (low.next(), low.next()) {
                (Some(l), None) if l.len_utf8() == c.len_utf8() => l,
                _ => c,
            }
        })
        .collect()
}

pub(super) fn palette_from_value(v: ValueRef<'_>) -> Vec<PaletteColor> {
    match v {
        ValueRef::Blob(b) => color::unpack_palette(b),
        ValueRef::Text(t) => color::palette_from_json(&String::from_utf8_lossy(t)),
        _ => Vec::new(),
    }
}

fn register_functions(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_collation("NAME_ORDER", crate::core::natural::collate)?;
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    conn.create_scalar_function("fold_path", 1, flags, |ctx| Ok(fold_path(&ctx.get::<String>(0)?)))?;
    conn.create_scalar_function("fold_text", 1, flags, |ctx| Ok(ctx.get::<Option<String>>(0)?.map(|s| crate::core::query::compile::fold_text(&s))))?;
    conn.create_scalar_function("plain_words", 1, flags, |ctx| Ok(ctx.get::<Option<String>>(0)?.map(|s| crate::core::query::compile::plain_words(&s))))?;
    conn.create_scalar_function("name_fits", 2, flags, |ctx| {
        let (rel, name) = (ctx.get::<String>(0)?, ctx.get::<String>(1)?);
        let base = rel.rsplit_once('/').map(|(_, b)| b).unwrap_or(&rel);
        Ok(crate::core::store::is_variant(base, &crate::core::store::clean_name(&name, false)))
    })?;
    // not deterministic: the phone's answer changes with its permission
    conn.create_scalar_function("access_now", 2, FunctionFlags::SQLITE_UTF8, |ctx| {
        Ok(ctx.get::<Option<String>>(1)?.map(|set| roots::access_now(ctx.get_raw(0).as_str().unwrap_or(""), &set).as_str()))
    })?;
    conn.create_scalar_function("regexp", 2, flags, |ctx| {
        let pat: String = ctx.get(0)?;
        let text: Option<String> = ctx.get(1)?;
        let Some(text) = text else { return Ok(false) };
        thread_local! {
            static CACHE: std::cell::RefCell<HashMap<String, Option<regex::Regex>>> = std::cell::RefCell::new(HashMap::new());
        }
        let m = CACHE.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() > 64 {
                c.clear();
            }
            let re = c.entry(pat.clone()).or_insert_with(|| regex::RegexBuilder::new(&pat).case_insensitive(true).build().ok());
            re.as_ref().map(|r| r.is_match(&text)).unwrap_or(false)
        });
        Ok(m)
    })?;
    conn.create_scalar_function("color_similar", 3, flags, |ctx| {
        let packed: i64 = ctx.get(1)?;
        let limit: f64 = ctx.get(2)?;
        let target = [((packed >> 16) & 255) as u8, ((packed >> 8) & 255) as u8, (packed & 255) as u8];
        Ok(match ctx.get_raw(0) {
            ValueRef::Blob(b) => color::palette_blob_matches(b, target, limit),
            ValueRef::Text(t) => color::palette_matches(&color::palette_from_json(&String::from_utf8_lossy(t)), target, limit),
            _ => false,
        })
    })?;
    conn.create_scalar_function("color_grayscale", 1, flags, |ctx| {
        Ok(match ctx.get_raw(0) {
            ValueRef::Blob(b) => color::palette_blob_grayscale(b),
            ValueRef::Text(t) => color::palette_grayscale(&color::palette_from_json(&String::from_utf8_lossy(t))),
            _ => false,
        })
    })?;
    // ids are kept as the 16 bytes of a UUID and read as its text form
    conn.create_scalar_function("uid_text", 1, flags, |ctx| {
        Ok(match ctx.get_raw(0) {
            ValueRef::Blob(b) => Value::Text(crate::core::model::uid_text(b).unwrap_or_else(|| b.iter().map(|x| format!("{x:02x}")).collect())),
            ValueRef::Text(t) => Value::Text(String::from_utf8_lossy(t).into_owned()),
            _ => Value::Null,
        })
    })?;
    conn.create_scalar_function("uid_bytes", 1, flags, |ctx| {
        Ok(match ctx.get_raw(0) {
            ValueRef::Text(t) => {
                let s = String::from_utf8_lossy(t);
                crate::core::model::uid_bytes(&s).map(|b| Value::Blob(b.to_vec())).unwrap_or_else(|| Value::Text(s.into_owned()))
            }
            ValueRef::Blob(b) => Value::Blob(b.to_vec()),
            _ => Value::Null,
        })
    })?;
    Ok(())
}
