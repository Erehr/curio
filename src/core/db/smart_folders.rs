//! Smart folders: saved queries in a tree of their own.

use crate::core::db::row_ids::next_id;
use crate::core::db::e;
use crate::core::db::DbResult;
use crate::core::db::Db;
use rusqlite::types::Value;
use rusqlite::{params, OptionalExtension};
use crate::core::model::*;
use crate::core::query::{self, fields::FieldCatalog};

fn clean_group_min(n: Option<i64>) -> Option<i64> {
    n.filter(|&v| v > 1)
}

impl Db {
    pub fn create_smart_folder(&self, name: &str, query: &str) -> DbResult<i64> {
        self.create_smart_folder_in(name, query, None, None, None)
    }

    pub fn create_smart_folder_in(&self, name: &str, query: &str, parent: Option<i64>, group_by: Option<&str>, group_min: Option<i64>) -> DbResult<i64> {
        let gb = group_by.map(str::trim).filter(|s| !s.is_empty());
        let gm = gb.and_then(|_| clean_group_min(group_min));
        self.conn
            .execute(
                concat!(
                    "INSERT INTO smart_folders(id, uid, parent_id, name, query, group_by, group_min, created_at, sort_order)
                     VALUES(", next_id!("smart_folders"), ", uid_bytes(?1), ?2, ?3, ?4, ?5, ?6, ?7, (SELECT COALESCE(max(sort_order), 0) + 1 FROM smart_folders WHERE parent_id IS ?2))"
                ),
                params![new_uid(), parent, name, query, gb, gm, now_ms()],
            )
            .map_err(e)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// The rules of a smart folder and of each folder above it, outermost first.
    pub fn smart_folder_rules(&self, id: i64) -> DbResult<Vec<String>> {
        let mut out = Vec::new();
        let mut next = Some(id);
        while let Some(cur) = next {
            let row: Option<(String, Option<i64>)> =
                self.conn.query_row("SELECT query, parent_id FROM smart_folders WHERE id = ?", [cur], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(e)?;
            let Some((q, parent)) = row else { break };
            out.push(q);
            // a damaged chain that loops back ends here
            next = parent.filter(|p| *p != id && out.len() < 64);
        }
        out.reverse();
        Ok(out)
    }

    /// What a smart folder finds among the items its parents do: its own rules, everything when it has none but groups them, or else anything one of its subfolders finds. With grouping, only items that fall into one of its groups.
    pub(super) fn smart_own(&self, id: i64, rules: &str, group_by: Option<&str>, cat: &FieldCatalog, depth: usize) -> DbResult<(String, Vec<Value>)> {
        let (sql, mut params) = if !rules.trim().is_empty() {
            query::compile::compile_str(rules, cat).map(|c| (c.sql, c.params))?
        } else if group_by.is_some() {
            ("1".into(), vec![])
        } else {
            self.smart_union(id, cat, depth)?
        };
        Ok(match group_by.and_then(|gb| self.smart_has_group_value_cond(gb, cat)) {
            Some((has, ps)) => {
                params.extend(ps);
                (format!("({sql} AND {has})"), params)
            }
            None => (sql, params),
        })
    }

    /// Anything one of a smart folder's subfolders finds; nothing when it has none.
    fn smart_union(&self, id: i64, cat: &FieldCatalog, depth: usize) -> DbResult<(String, Vec<Value>)> {
        let kids: Vec<(i64, String, Option<String>)> = {
            let mut st = self.conn.prepare_cached("SELECT id, query, NULLIF(group_by, '') FROM smart_folders WHERE parent_id = ? AND id <> ? ORDER BY sort_order").map_err(e)?;
            let rows = st.query_map(params![id, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(e)?;
            rows.collect::<Result<_, _>>().map_err(e)?
        };
        let mut parts = Vec::new();
        let mut params = Vec::new();
        // a damaged tree that loops back ends here
        if depth < 64 {
            for (kid, q, gb) in kids {
                let (sql, ps) = self.smart_own(kid, &q, gb.as_deref(), cat, depth + 1)?;
                if sql != "0" {
                    parts.push(format!("({sql})"));
                    params.extend(ps);
                }
            }
        }
        Ok(if parts.is_empty() { ("0".into(), vec![]) } else { (format!("({})", parts.join(" OR ")), params) })
    }

    /// Put a smart folder under `parent`, just before `before` (or last). Siblings are renumbered.
    pub fn place_smart_folder(&self, id: i64, parent: Option<i64>, before: Option<i64>) -> DbResult<()> {
        let mut p = parent;
        while let Some(pid) = p {
            if pid == id {
                return Err("A smart folder can't be moved into itself".into());
            }
            p = self.conn.query_row("SELECT parent_id FROM smart_folders WHERE id = ?", [pid], |r| r.get(0)).optional().map_err(e)?.flatten();
        }
        self.conn.execute("UPDATE smart_folders SET parent_id = ? WHERE id = ?", params![parent, id]).map_err(e)?;
        let mut list: Vec<i64> = {
            let mut st = self.conn.prepare("SELECT id FROM smart_folders WHERE parent_id IS ? AND id <> ? ORDER BY sort_order, name COLLATE NAME_ORDER").map_err(e)?;
            let rows = st.query_map(params![parent, id], |r| r.get(0)).map_err(e)?;
            rows.filter_map(|r| r.ok()).collect()
        };
        let at = before.and_then(|b| list.iter().position(|x| *x == b)).unwrap_or(list.len());
        list.insert(at, id);
        for (i, f) in list.iter().enumerate() {
            self.conn.execute("UPDATE smart_folders SET sort_order = ? WHERE id = ?", params![i as i64 + 1, f]).map_err(e)?;
        }
        Ok(())
    }

    pub fn update_smart_folder(&self, id: i64, name: &str, query: &str, group_by: Option<&str>, group_min: Option<i64>) -> DbResult<()> {
        let gb = group_by.map(str::trim).filter(|s| !s.is_empty());
        let gm = gb.and_then(|_| clean_group_min(group_min));
        self.conn.execute("UPDATE smart_folders SET name = ?, query = ?, group_by = ?, group_min = ? WHERE id = ?", params![name, query, gb, gm, id]).map_err(e)?;
        Ok(())
    }

    /// Delete a smart folder and its subfolders.
    pub fn delete_smart_folder(&self, id: i64) -> DbResult<()> {
        self.conn
            .execute(
                "WITH RECURSIVE sub(id) AS (SELECT ?1 UNION SELECT s.id FROM smart_folders s JOIN sub ON s.parent_id = sub.id)
                 DELETE FROM smart_folders WHERE id IN (SELECT id FROM sub)",
                [id],
            )
            .map_err(e)?;
        Ok(())
    }

    /// The smart folders with how many items each finds, for the sidebar.
    pub fn smart_folders_counted(&self) -> DbResult<Vec<SmartFolder>> {
        let cat = self.field_catalog();
        let mut list = self.smart_folders()?;
        for f in &mut list {
            f.count = self.search_count(&Scope::SmartFolder(f.id), "", false, &cat).ok();
        }
        Ok(list)
    }

    pub fn smart_folders(&self) -> DbResult<Vec<SmartFolder>> {
        let mut st = self
            .conn
            .prepare("SELECT id, name, query, sort, icon, group_by, group_min, parent_id, sort_order, auto_tags, uid_text(uid) FROM smart_folders ORDER BY sort_order, name COLLATE NAME_ORDER")
            .map_err(e)?;
        let rows = st
            .query_map([], |r| {
                Ok(SmartFolder {
                    id: r.get(0)?,
                    uid: r.get(10)?,
                    name: r.get(1)?,
                    query: r.get(2)?,
                    sort: r.get(3)?,
                    icon: r.get(4)?,
                    group_by: r.get(5)?,
                    group_min: r.get(6)?,
                    parent_id: r.get(7)?,
                    sort_order: r.get(8)?,
                    auto_tags: r.get::<_, Option<String>>(9)?.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
                    count: None,
                })
            })
            .map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    fn smart_auto_tag_rules(&self) -> DbResult<Vec<(i64, Vec<String>)>> {
        let mut st = self.conn.prepare_cached("SELECT id, auto_tags FROM smart_folders WHERE auto_tags IS NOT NULL AND auto_tags <> ''").map_err(e)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(e)?;
        let mut out = Vec::new();
        for (id, raw) in rows.flatten() {
            let tags: Vec<String> = serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default().into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            if !tags.is_empty() {
                out.push((id, tags));
            }
        }
        Ok(out)
    }

    fn backfill_smart_folder_auto_tags(&self, id: i64, tags: &[String], cat: &FieldCatalog) -> DbResult<Vec<AssetId>> {
        if tags.is_empty() {
            return Ok(Vec::new());
        }
        let plan = self.search_plan(&Scope::SmartFolder(id), "", &Sort::default(), false, cat)?;
        let sql = format!("SELECT a.id FROM assets a{} WHERE {}", plan.joins, plan.filter);
        let mut st = self.conn.prepare(&sql).map_err(e)?;
        let matched: Vec<AssetId> = st.query_map(rusqlite::params_from_iter(plan.params.iter()), |r| r.get(0)).map_err(e)?.filter_map(|r| r.ok()).collect();
        self.add_tags_new(&matched, tags)
    }

    /// Saves the tags a smart folder gives, without giving them yet. Answers them cleaned.
    pub fn store_smart_folder_auto_tags(&self, id: i64, tags: &[String]) -> DbResult<Vec<String>> {
        let clean: Vec<String> = tags.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let json = if clean.is_empty() { None } else { serde_json::to_string(&clean).ok() };
        self.conn.execute("UPDATE smart_folders SET auto_tags = ? WHERE id = ?", params![json, id]).map_err(e)?;
        Ok(clean)
    }

    /// Tags added to items matching this smart folder now and on future updates. Returns every item that gained at least one tag, including cascades.
    pub fn set_smart_folder_auto_tags(&self, id: i64, tags: &[String]) -> DbResult<Vec<AssetId>> {
        let clean = self.store_smart_folder_auto_tags(id, tags)?;
        if clean.is_empty() {
            return Ok(Vec::new());
        }
        let cat = self.field_catalog();
        let mut tagged = self.backfill_smart_folder_auto_tags(id, &clean, &cat)?;
        if !tagged.is_empty() {
            let cascaded = self.apply_smart_auto_tags(&tagged)?;
            tagged.extend(cascaded);
            tagged.sort();
            tagged.dedup();
        }
        Ok(tagged)
    }

    /// Backfills smart folders whose matches may have broadened after `id`'s rules or parent changed (itself, its descendants and its ancestors).
    pub fn backfill_smart_related_auto_tags(&self, id: i64) -> DbResult<Vec<AssetId>> {
        let rules = self.smart_auto_tag_rules()?;
        if rules.is_empty() {
            return Ok(Vec::new());
        }
        let mut related: std::collections::HashSet<i64> = {
            let mut st = self
                .conn
                .prepare("WITH RECURSIVE sub(id) AS (SELECT ?1 UNION SELECT s.id FROM smart_folders s JOIN sub ON s.parent_id = sub.id) SELECT id FROM sub")
                .map_err(e)?;
            let rows = st.query_map([id], |r| r.get(0)).map_err(e)?;
            rows.filter_map(|r| r.ok()).collect()
        };
        let mut cur = Some(id);
        let mut hops = 0;
        while let Some(cid) = cur {
            let parent: Option<i64> = self.conn.query_row("SELECT parent_id FROM smart_folders WHERE id = ?", [cid], |r| r.get(0)).optional().map_err(e)?.flatten();
            if let Some(pid) = parent {
                if !related.insert(pid) {
                    break;
                }
            }
            cur = parent;
            hops += 1;
            if hops >= 64 {
                break;
            }
        }
        let cat = self.field_catalog();
        let mut tagged = Vec::new();
        for (sf_id, tags) in rules {
            if related.contains(&sf_id) {
                if let Ok(gained) = self.backfill_smart_folder_auto_tags(sf_id, &tags, &cat) {
                    tagged.extend(gained);
                }
            }
        }
        tagged.sort();
        tagged.dedup();
        if !tagged.is_empty() {
            let cascaded = self.apply_smart_auto_tags(&tagged)?;
            tagged.extend(cascaded);
            tagged.sort();
            tagged.dedup();
        }
        Ok(tagged)
    }

    /// Evaluates smart folders with `auto_tags` against `ids`, cascading up to a small fixed-point limit when new tags trigger other rules.
    pub fn apply_smart_auto_tags(&self, ids: &[AssetId]) -> DbResult<Vec<AssetId>> {
        const MAX_PASSES: usize = 3;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rules = self.smart_auto_tag_rules()?;
        if rules.is_empty() {
            return Ok(Vec::new());
        }
        let cat = FieldCatalog { few: true, ..self.field_catalog() };
        let compiled: Vec<_> = rules.into_iter().filter_map(|(id, tags)| self.search_plan(&Scope::SmartFolder(id), "", &Sort::default(), false, &cat).ok().map(|plan| (id, plan, tags))).collect();
        if compiled.is_empty() {
            return Ok(Vec::new());
        }
        let mut frontier: Vec<AssetId> = ids.to_vec();
        frontier.sort();
        frontier.dedup();
        let mut all_tagged: std::collections::HashSet<AssetId> = std::collections::HashSet::new();
        for _ in 0..MAX_PASSES {
            let mut next_frontier: std::collections::HashSet<AssetId> = std::collections::HashSet::new();
            for (id, plan, tags) in &compiled {
                // a rule that can't run leaves the edit and the other rules alone
                let matched = match self.smart_matches(plan, &frontier) {
                    Ok(m) => m,
                    Err(why) => {
                        crate::core::system::logging::warn(&format!("auto-tags of smart folder {id}: {why}"));
                        continue;
                    }
                };
                if !matched.is_empty() {
                    let gained = self.add_tags_new(&matched, tags)?;
                    next_frontier.extend(gained);
                }
            }
            if next_frontier.is_empty() {
                break;
            }
            all_tagged.extend(&next_frontier);
            frontier = next_frontier.into_iter().collect();
            frontier.sort();
        }
        let mut out: Vec<AssetId> = all_tagged.into_iter().collect();
        out.sort();
        Ok(out)
    }

    /// Which of `ids` a compiled smart folder rule finds.
    fn smart_matches(&self, plan: &crate::core::db::search::SearchPlan, ids: &[AssetId]) -> DbResult<Vec<AssetId>> {
        let chunk_size = 900usize.saturating_sub(plan.params.len()).max(1);
        let mut matched = Vec::new();
        for chunk in ids.chunks(chunk_size) {
            let ph = vec!["?"; chunk.len()].join(",");
            let sql = format!("SELECT a.id FROM assets a{} WHERE ({}) AND a.id IN ({ph})", plan.joins, plan.filter);
            let mut params = Vec::with_capacity(plan.params.len() + chunk.len());
            params.extend(plan.params.iter().cloned());
            params.extend(chunk.iter().map(|id| Value::Integer(*id)));
            let mut st = self.conn.prepare(&sql).map_err(e)?;
            let rows = st.query_map(rusqlite::params_from_iter(params.iter()), |r| r.get::<_, AssetId>(0)).map_err(e)?;
            matched.extend(rows.filter_map(|r| r.ok()));
        }
        Ok(matched)
    }

    pub fn smart_group_by(&self, id: i64) -> DbResult<Option<String>> {
        self.conn.query_row("SELECT group_by FROM smart_folders WHERE id = ?", [id], |r| r.get::<_, Option<String>>(0)).optional().map_err(e).map(|o| o.flatten().filter(|s| !s.is_empty()))
    }

    pub(super) fn smart_group_config(&self, id: i64) -> DbResult<Option<(String, i64)>> {
        let row: Option<(Option<String>, Option<i64>)> = self.conn.query_row("SELECT group_by, group_min FROM smart_folders WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(e)?;
        Ok(row.and_then(|(g, m)| g.filter(|s| !s.is_empty()).map(|s| (s, m.unwrap_or(1).max(1)))))
    }

    pub(super) fn smart_descendants(&self, root_id: i64) -> DbResult<Vec<(i64, String)>> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::from([root_id]);
        let mut stack: Vec<(i64, String, usize)> = vec![(root_id, String::new(), 0)];
        while let Some((pid, prefix, depth)) = stack.pop() {
            if depth >= 64 {
                continue;
            }
            let kids: Vec<(i64, String)> = {
                let mut st = self.conn.prepare_cached("SELECT id, name FROM smart_folders WHERE parent_id = ? ORDER BY sort_order, name COLLATE NAME_ORDER").map_err(e)?;
                let rows = st.query_map([pid], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
                rows.collect::<Result<_, _>>().map_err(e)?
            };
            for (kid, name) in kids.into_iter().rev() {
                if !seen.insert(kid) {
                    continue;
                }
                let path = if prefix.is_empty() { name } else { format!("{prefix} / {name}") };
                out.push((kid, path.clone()));
                stack.push((kid, path, depth + 1));
            }
        }
        Ok(out)
    }

    /// Virtual subfolders of a smart folder with `group_by` set, computed live from its matching items.
    pub fn smart_buckets(&self, id: i64) -> DbResult<Vec<SmartBucket>> {
        const MAX_BUCKETS: i64 = 200;
        let row: Option<(Option<String>, Option<i64>)> = self.conn.query_row("SELECT group_by, group_min FROM smart_folders WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(e)?;
        let Some((Some(gb), group_min)) = row.filter(|(g, _)| g.as_deref().is_some_and(|s| !s.is_empty())) else { return Ok(vec![]) };
        let min = group_min.unwrap_or(1).max(1);
        let cat = self.field_catalog();
        let plan = self.search_plan(&Scope::SmartFolder(id), "", &Sort::default(), false, &cat)?;
        let from = format!("FROM assets a {} WHERE ({})", plan.joins, plan.filter);
        let mut with_min = plan.params.clone();
        with_min.push(Value::Integer(min));
        let date_buckets = |col: &str, fmt: &str| -> DbResult<Vec<SmartBucket>> {
            let sql = format!("SELECT strftime('{fmt}', a.{col} / 1000, 'unixepoch', 'localtime') AS k, count(*) {from} AND a.{col} IS NOT NULL GROUP BY k HAVING k IS NOT NULL AND count(*) >= ? ORDER BY k DESC LIMIT {MAX_BUCKETS}");
            let mut st = self.conn.prepare(&sql).map_err(e)?;
            let rows = st.query_map(rusqlite::params_from_iter(with_min.iter()), |r| {
                let v: String = r.get(0)?;
                Ok(SmartBucket { value: v.clone(), label: v, count: r.get(1)? })
            }).map_err(e)?;
            Ok(rows.filter_map(|r| r.ok()).collect())
        };
        match gb.as_str() {
            "year:added" => date_buckets("added_at", "%Y"),
            "month:added" => date_buckets("added_at", "%Y-%m"),
            "year:created" => date_buckets("ctime", "%Y"),
            "month:created" => date_buckets("ctime", "%Y-%m"),
            "year:modified" => date_buckets("mtime", "%Y"),
            "month:modified" => date_buckets("mtime", "%Y-%m"),
            "rating" => {
                let (mut stars, mut fav, mut exp) = ([0i64; 6], 0i64, 0i64);
                let mut st = self.conn.prepare(&format!("SELECT a.rating, a.favorite, a.explicit {from}")).map_err(e)?;
                let mut rows = st.query(rusqlite::params_from_iter(plan.params.iter())).map_err(e)?;
                while let Some(row) = rows.next().map_err(e)? {
                    let r: i64 = row.get(0).map_err(e)?;
                    if (1..=5).contains(&r) { stars[r as usize] += 1; }
                    if row.get::<_, i64>(1).map_err(e)? == 1 { fav += 1; }
                    if row.get::<_, i64>(2).map_err(e)? == 1 { exp += 1; }
                }
                let mut out = Vec::new();
                for n in (1..=5).rev() {
                    if stars[n] >= min { out.push(SmartBucket { value: n.to_string(), label: n.to_string(), count: stars[n] }); }
                }
                if fav >= min { out.push(SmartBucket { value: "favorite".into(), label: "favorite".into(), count: fav }); }
                if exp >= min { out.push(SmartBucket { value: "explicit".into(), label: "explicit".into(), count: exp }); }
                Ok(out)
            }
            "kind" => {
                let mut st = self.conn.prepare(&format!("SELECT a.kind, count(*) {from} GROUP BY a.kind HAVING count(*) >= ? ORDER BY 2 DESC, 1 ASC")).map_err(e)?;
                let rows = st.query_map(rusqlite::params_from_iter(with_min.iter()), |r| {
                    let v: String = r.get(0)?;
                    Ok(SmartBucket { value: v.clone(), label: v, count: r.get(1)? })
                }).map_err(e)?;
                Ok(rows.filter_map(|r| r.ok()).collect())
            }
            "ext" => {
                let mut st = self.conn.prepare(&format!("SELECT a.ext, count(*) {from} AND a.ext <> '' GROUP BY a.ext HAVING count(*) >= ? ORDER BY 2 DESC, 1 ASC LIMIT {MAX_BUCKETS}")).map_err(e)?;
                let rows = st.query_map(rusqlite::params_from_iter(with_min.iter()), |r| {
                    let v: String = r.get(0)?;
                    Ok(SmartBucket { value: v.clone(), label: v.to_uppercase(), count: r.get(1)? })
                }).map_err(e)?;
                Ok(rows.filter_map(|r| r.ok()).collect())
            }
            "tag" => {
                let mut st = self.conn.prepare(&format!("SELECT t.name, count(DISTINCT x.asset_id) FROM assets a {} JOIN asset_tags x ON x.asset_id = a.id JOIN tags t ON t.id = x.tag_id WHERE ({}) GROUP BY t.id HAVING count(DISTINCT x.asset_id) >= ? ORDER BY 2 DESC, t.name COLLATE NAME_ORDER LIMIT {MAX_BUCKETS}", plan.joins, plan.filter)).map_err(e)?;
                let rows = st.query_map(rusqlite::params_from_iter(with_min.iter()), |r| {
                    let v: String = r.get(0)?;
                    Ok(SmartBucket { value: v.clone(), label: v, count: r.get(1)? })
                }).map_err(e)?;
                Ok(rows.filter_map(|r| r.ok()).collect())
            }
            other => {
                let Some(key) = other.strip_prefix("field:") else { return Ok(vec![]) };
                let Some(f) = cat.by_key.get(&key.to_lowercase()) else { return Ok(vec![]) };
                let mut params = plan.params.clone();
                params.push(Value::Integer(f.id));
                params.push(Value::Integer(min));
                let mut st = self.conn.prepare(&format!(
                    "SELECT CASE WHEN fv.text_value IS NOT NULL THEN fv.text_value ELSE CAST(fv.num_value AS TEXT) END AS k, count(DISTINCT fv.asset_id)
                     FROM assets a {} JOIN field_values fv ON fv.asset_id = a.id
                     WHERE ({}) AND fv.field_id = ? AND (COALESCE(fv.text_value, '') <> '' OR fv.num_value IS NOT NULL)
                     GROUP BY k HAVING count(DISTINCT fv.asset_id) >= ? ORDER BY 2 DESC, k COLLATE NAME_ORDER LIMIT {MAX_BUCKETS}",
                    plan.joins, plan.filter
                )).map_err(e)?;
                let rows = st.query_map(rusqlite::params_from_iter(params.iter()), |r| {
                    let v: String = r.get(0)?;
                    let label = if f.ftype == FieldType::Integer || f.ftype == FieldType::Float {
                        v.strip_suffix(".0").unwrap_or(&v).to_string()
                    } else {
                        v.clone()
                    };
                    Ok(SmartBucket { value: v, label, count: r.get(1)? })
                }).map_err(e)?;
                Ok(rows.filter_map(|r| r.ok()).collect())
            }
        }
    }

    pub(super) fn smart_has_group_value_cond(&self, group_by: &str, cat: &FieldCatalog) -> Option<(String, Vec<Value>)> {
        match group_by {
            "year:added" | "month:added" => Some(("a.added_at IS NOT NULL".into(), vec![])),
            "year:created" | "month:created" => Some(("a.ctime IS NOT NULL".into(), vec![])),
            "year:modified" | "month:modified" => Some(("a.mtime IS NOT NULL".into(), vec![])),
            "rating" => Some(("(a.rating > 0 OR a.favorite = 1 OR a.explicit = 1)".into(), vec![])),
            "kind" => Some(("a.kind <> ''".into(), vec![])),
            "ext" => Some(("a.ext <> ''".into(), vec![])),
            "tag" => Some(("EXISTS (SELECT 1 FROM asset_tags _gt WHERE _gt.asset_id = a.id)".into(), vec![])),
            other => {
                let Some(f) = other.strip_prefix("field:").and_then(|k| cat.by_key.get(&k.to_lowercase())) else { return Some(("0".into(), vec![])) };
                Some((
                    "EXISTS (SELECT 1 FROM field_values _gv WHERE _gv.asset_id = a.id AND _gv.field_id = ? AND (COALESCE(_gv.text_value, '') <> '' OR _gv.num_value IS NOT NULL))".into(),
                    vec![Value::Integer(f.id)],
                ))
            }
        }
    }

    pub(super) fn smart_bucket_cond(&self, group_by: &str, value: &str, cat: &FieldCatalog) -> DbResult<(String, Vec<Value>)> {
        let date_cond = |col: &str, fmt: &str| Ok((format!("strftime('{fmt}', a.{col} / 1000, 'unixepoch', 'localtime') = ?"), vec![Value::Text(value.into())]));
        match group_by {
            "year:added" => date_cond("added_at", "%Y"),
            "month:added" => date_cond("added_at", "%Y-%m"),
            "year:created" => date_cond("ctime", "%Y"),
            "month:created" => date_cond("ctime", "%Y-%m"),
            "year:modified" => date_cond("mtime", "%Y"),
            "month:modified" => date_cond("mtime", "%Y-%m"),
            "rating" => match value {
                "favorite" => Ok(("a.favorite = 1".into(), vec![])),
                "explicit" => Ok(("a.explicit = 1".into(), vec![])),
                _ => Ok(("a.rating = ?".into(), vec![Value::Integer(value.parse::<i64>().unwrap_or(-1))])),
            },
            "kind" => Ok(("a.kind = ?".into(), vec![Value::Text(value.into())])),
            "ext" => Ok(("a.ext = ?".into(), vec![Value::Text(value.into())])),
            "tag" => Ok(("a.id IN (SELECT bt.asset_id FROM asset_tags bt JOIN tags t ON t.id = bt.tag_id WHERE t.name = ?)".into(), vec![Value::Text(value.into())])),
            other => {
                let Some(key) = other.strip_prefix("field:") else { return Ok(("0".into(), vec![])) };
                let Some(f) = cat.by_key.get(&key.to_lowercase()) else { return Ok(("0".into(), vec![])) };
                let pfx: String = value.chars().take(64).collect();
                if let Ok(n) = value.parse::<f64>() {
                    Ok(("a.id IN (SELECT bv.asset_id FROM field_values bv WHERE bv.field_id = ? AND ((substr(bv.text_value, 1, 64) = ? COLLATE NOCASE AND bv.text_value = ?) OR (bv.text_value IS NULL AND bv.num_value = ?)))".into(), vec![Value::Integer(f.id), Value::Text(pfx), Value::Text(value.into()), Value::Real(n)]))
                } else {
                    Ok(("a.id IN (SELECT bv.asset_id FROM field_values bv WHERE bv.field_id = ? AND substr(bv.text_value, 1, 64) = ? COLLATE NOCASE AND bv.text_value = ?)".into(), vec![Value::Integer(f.id), Value::Text(pfx), Value::Text(value.into())]))
                }
            }
        }
    }
}
