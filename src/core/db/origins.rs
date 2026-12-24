//! The libraries an asset came from by itself (`remote::auto_transfer`), to which it doesn't go by itself again, and which assets such a transfer finds.

use rusqlite::params;
use rusqlite::types::Value;

use crate::core::db::{e, Db, DbResult};
use crate::core::model::{uid_bytes, uid_text, AssetId, Scope, Sort};

impl Db {
    pub fn origins(&self, id: AssetId) -> DbResult<Vec<String>> {
        let mut st = self.conn.prepare_cached("SELECT library FROM origins WHERE asset_id = ? ORDER BY library").map_err(e)?;
        let rows = st.query_map([id], |r| r.get::<_, Vec<u8>>(0)).map_err(e)?.collect::<Result<Vec<_>, _>>().map_err(e)?;
        Ok(rows.iter().filter_map(|b| uid_text(b)).collect())
    }

    pub fn add_origins<'a>(&self, id: AssetId, libraries: impl IntoIterator<Item = &'a str>) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("INSERT OR IGNORE INTO origins(asset_id, library) VALUES(?, ?)").map_err(e)?;
        for library in libraries.into_iter().filter_map(uid_bytes) {
            st.execute(params![id, library]).map_err(e)?;
        }
        Ok(())
    }

    /// The uids of the items in `scope`, its subfolders among it, that didn't come from the library `to`: those whose files are there now or, with `before`, all that were added or whose file was last changed before then, as a drive may only be unplugged.
    pub fn uids_for(&self, scope: &Scope, to: &str, before: Option<i64>) -> DbResult<Vec<String>> {
        let plan = self.search_plan(scope, "", &Sort::default(), true, &self.field_catalog())?;
        let mut sql = format!("SELECT uid_text(a.uid) FROM assets a{} WHERE {} AND NOT EXISTS (SELECT 1 FROM origins o WHERE o.asset_id = a.id AND o.library = ?)", plan.joins, plan.filter);
        let mut params = plan.params;
        params.push(Value::Blob(uid_bytes(to).unwrap_or_default().to_vec()));
        match before {
            Some(t) => {
                sql.push_str(" AND (a.added_at < ? OR a.mtime < ?)");
                params.extend([Value::Integer(t), Value::Integer(t)]);
            }
            None => sql.push_str(" AND a.status = 0"),
        }
        let mut st = self.conn.prepare(&(sql + " ORDER BY a.id")).map_err(e)?;
        let rows = st.query_map(rusqlite::params_from_iter(params), |r| r.get(0)).map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }
}
