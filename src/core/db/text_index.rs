//! The full-text index kept beside the items.

use std::collections::HashMap;
use crate::core::db::e;
use crate::core::db::DbResult;
use crate::core::db::Db;
use rusqlite::{params, OptionalExtension};
use crate::core::model::*;

impl Db {
    /// Rebuild the FTS row of each asset from its current data. Cheap per asset. A grouped file is found through its item, so the item's row is rebuilt for it.
    pub fn refresh_fts(&self, ids: &[AssetId]) -> DbResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let ids = self.items_of(ids)?;
        let mut label_maps: HashMap<i64, HashMap<String, String>> = HashMap::new();
        {
            let mut st = self.conn.prepare_cached("SELECT id, json_extract(def, '$.values') FROM fields WHERE json_extract(def, '$.values') IS NOT NULL AND json_extract(def, '$.indexed') IS NOT 0").map_err(e)?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))).map_err(e)?;
            for (fid, raw) in rows.flatten() {
                if let Some(m) = raw.and_then(|j| serde_json::from_str::<HashMap<String, FieldValueMeta>>(&j).ok()) {
                    let labels: HashMap<String, String> = m.into_iter().filter(|(_, v)| !v.label.is_empty()).map(|(k, v)| (k, v.label)).collect();
                    if !labels.is_empty() {
                        label_maps.insert(fid, labels);
                    }
                }
            }
        }
        let mut del = self.conn.prepare_cached("DELETE FROM asset_fts WHERE rowid = ?").map_err(e)?;
        let mut get = self
            .conn
            .prepare_cached(
                "SELECT a.name, a.annotation, a.source_url,
                   (SELECT group_concat(t.name, ' ') FROM asset_tags x JOIN tags t ON t.id = x.tag_id WHERE x.asset_id = a.id),
                   (SELECT group_concat(fv.text_value, ' ') FROM field_values fv JOIN fields f ON f.id = fv.field_id
                      WHERE fv.asset_id = a.id AND fv.text_value IS NOT NULL AND f.type IN ('text', 'single_select', 'multi_select', 'url') AND json_extract(f.def, '$.indexed') IS NOT 0),
                   (SELECT group_concat(m.name, ' ') FROM assets m WHERE m.part_of = a.id AND m.part_rule = 'user')
                 FROM assets a WHERE a.id = ?",
            )
            .map_err(e)?;
        let mut get_labeled = self
            .conn
            .prepare_cached(
                "SELECT fv.field_id, fv.text_value FROM field_values fv JOIN fields f ON f.id = fv.field_id
                 WHERE fv.asset_id = ? AND fv.text_value IS NOT NULL AND f.type IN ('text', 'single_select', 'multi_select', 'url') AND json_extract(f.def, '$.indexed') IS NOT 0 AND json_extract(f.def, '$.values') IS NOT NULL",
            )
            .map_err(e)?;
        let mut ins = self
            .conn
            .prepare_cached("INSERT INTO asset_fts(rowid, name, annotation, url, tags, fields) VALUES(?, ?, ?, ?, ?, ?)")
            .map_err(e)?;
        for id in ids {
            del.execute([id]).map_err(e)?;
            let row: Option<(String, String, String, Option<String>, Option<String>, Option<String>)> = get
                .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
                .optional()
                .map_err(e)?;
            if let Some((name, ann, url, tags, fields, files)) = row {
                let name = files.map_or_else(|| name.clone(), |f| format!("{name} {f}"));
                // split name into words so "IMG_0042.png" matches "img" and "0042"
                let name_words: String = name.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
                let mut fields_text = fields.unwrap_or_default();
                if !label_maps.is_empty() {
                    let rows = get_labeled.query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(e)?;
                    for (fid, val) in rows.flatten() {
                        if let Some(label) = label_maps.get(&fid).and_then(|m| m.get(&val)) {
                            if !fields_text.is_empty() {
                                fields_text.push(' ');
                            }
                            fields_text.push_str(label);
                        }
                    }
                }
                ins.execute(params![id, format!("{name} {name_words}"), ann, url, tags.unwrap_or_default(), fields_text])
                    .map_err(e)?;
            }
        }
        Ok(())
    }
}
