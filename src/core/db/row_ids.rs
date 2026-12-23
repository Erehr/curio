//! Ids that no row had before. SQLite gives a table's highest id again once that row is deleted, and a device that last saw the library before then would act on the wrong row; so the highest id of a deleted row stays in `meta`.

use std::path::Path;

use rusqlite::{Connection, OpenFlags};

/// Where the ids of rows begin that are made in a copy of a library, which the library itself never reaches.
pub(crate) const APART: i64 = 1 << 40;

/// Has the tags made from now on begin there (`remote::overlay`).
pub(crate) fn begin_apart(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("INSERT INTO meta(key, value) VALUES('last_id.tags', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value WHERE CAST(excluded.value AS INTEGER) > CAST(value AS INTEGER)", [APART.to_string()]).map(|_| ())
}

/// The tables whose ids front ends hold on to.
const NUMBERED: [&str; 7] = ["assets", "folders", "smart_folders", "tags", "tag_groups", "fields", "roots"];

/// The id for a row about to be inserted into a table, as an SQL expression.
macro_rules! next_id {
    ($table:literal) => {
        concat!("(SELECT max(COALESCE((SELECT max(id) FROM ", $table, "), 0), COALESCE((SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'last_id.", $table, "'), 0)) + 1)")
    };
}
pub(super) use next_id;

/// The highest id a table has given out, as an SQL query.
fn last(table: &str) -> String {
    format!("SELECT max(COALESCE((SELECT max(id) FROM {table}), 0), COALESCE((SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'last_id.{table}'), 0))")
}

/// How many ids the library has given out. It only ever grows, so a database with a lower number is an earlier state of the library.
pub(crate) fn given_out(conn: &Connection) -> rusqlite::Result<i64> {
    let sql = NUMBERED.map(|t| format!("({})", last(t))).join(" + ");
    conn.prepare_cached(&format!("SELECT {sql}"))?.query_row([], |r| r.get(0))
}

/// Keeps the highest id of what this connection deletes, whichever statement does it. Triggers of the connection's own, so the library's schema stays as it is.
pub(super) fn keep_last_ids(conn: &Connection) -> rusqlite::Result<()> {
    let sql: String = NUMBERED
        .iter()
        .map(|t| {
            format!(
                "CREATE TEMP TRIGGER last_id_{t} AFTER DELETE ON main.{t} WHEN OLD.id > COALESCE((SELECT max(id) FROM {t}), 0) BEGIN
                    INSERT INTO meta(key, value) VALUES('last_id.{t}', OLD.id) ON CONFLICT(key) DO UPDATE SET value = excluded.value WHERE CAST(excluded.value AS INTEGER) > CAST(value AS INTEGER);
                 END;\n"
            )
        })
        .collect();
    conn.execute_batch(&sql)
}

/// Notes the highest ids there are, as a library opens and closes: an older Curio using it in between deletes rows without a word.
pub(crate) fn note_last_ids(conn: &Connection) -> rusqlite::Result<()> {
    for t in NUMBERED {
        conn.execute(&format!("INSERT INTO meta(key, value) SELECT 'last_id.{t}', id FROM (SELECT max(id) AS id FROM {t}) WHERE id IS NOT NULL ON CONFLICT(key) DO UPDATE SET value = excluded.value WHERE CAST(excluded.value AS INTEGER) > CAST(value AS INTEGER)"), [])?;
    }
    Ok(())
}

/// Has a library's database that is to take the place of another, as a restored backup does, go on from the ids the other one gave out: pages and pictures kept elsewhere know its rows by them. Tables that either of them lacks are passed over.
pub(crate) fn go_on_from(old: &Path, new: &Path) -> rusqlite::Result<()> {
    let (old, new) = (Connection::open_with_flags(old, OpenFlags::SQLITE_OPEN_READ_ONLY)?, Connection::open(new)?);
    for t in NUMBERED {
        let last = |c: &Connection| c.query_row(&last(t), [], |r| r.get::<_, i64>(0));
        let (Ok(before), Ok(now)) = (last(&old), last(&new)) else { continue };
        if before > now {
            new.execute("INSERT INTO meta(key, value) VALUES(?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value", (format!("last_id.{t}"), before.to_string()))?;
        }
    }
    Ok(())
}
