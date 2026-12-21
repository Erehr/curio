//! Ids that no row had before. SQLite gives a table's highest id again once that row is deleted, and a device that last saw the library before then would act on the wrong row; so the highest id of a deleted row stays in `meta`.

use rusqlite::Connection;

/// The tables whose ids front ends hold on to.
const NUMBERED: [&str; 7] = ["assets", "folders", "smart_folders", "tags", "tag_groups", "fields", "roots"];

/// The id for a row about to be inserted into a table, as an SQL expression.
macro_rules! next_id {
    ($table:literal) => {
        concat!("(SELECT max(COALESCE((SELECT max(id) FROM ", $table, "), 0), COALESCE((SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'last_id.", $table, "'), 0)) + 1)")
    };
}
pub(super) use next_id;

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
