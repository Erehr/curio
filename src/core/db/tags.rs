//! Tags and tag groups.

use crate::core::db::row_ids::next_id;
use crate::core::db::e;
use crate::core::db::DbResult;
use crate::core::db::Db;
use rusqlite::{params, OptionalExtension};
use crate::core::system::filesystem;
use crate::core::model::*;

impl Db {
    pub fn tag_id(&self, name: &str) -> Option<i64> {
        self.conn.query_row("SELECT id FROM tags WHERE name = ?", [name.trim()], |r| r.get(0)).optional().ok().flatten()
    }

    pub fn get_or_create_tag(&self, name: &str) -> DbResult<i64> {
        let name = name.trim();
        if name.is_empty() {
            return Err("empty tag".into());
        }
        if let Some(id) = self.tag_id(name) {
            return Ok(id);
        }
        self.conn.execute(concat!("INSERT INTO tags(id, uid, name) VALUES(", next_id!("tags"), ", uid_bytes(?), ?)"), params![new_uid(), name]).map_err(e)?;
        Ok(self.conn.last_insert_rowid())
    }

    pub(crate) fn add_tags_raw(&self, ids: &[AssetId], names: &[String]) -> DbResult<()> {
        let mut tag_ids = Vec::new();
        for n in names {
            if !n.trim().is_empty() {
                tag_ids.push(self.get_or_create_tag(n)?);
            }
        }
        let mut st = self.conn.prepare_cached("INSERT OR IGNORE INTO asset_tags(tag_id, asset_id) VALUES(?, ?)").map_err(e)?;
        for id in ids {
            for t in &tag_ids {
                st.execute(params![t, id]).map_err(e)?;
            }
        }
        self.touch(ids)
    }

    pub fn add_tags(&self, ids: &[AssetId], names: &[String]) -> DbResult<()> {
        self.add_tags_raw(ids, names)?;
        self.refresh_fts(ids)
    }

    /// Adds `names` to `ids`, returning only the items that gained at least one new tag.
    pub fn add_tags_new(&self, ids: &[AssetId], names: &[String]) -> DbResult<Vec<AssetId>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut tag_ids = Vec::new();
        for n in names {
            if !n.trim().is_empty() {
                tag_ids.push(self.get_or_create_tag(n)?);
            }
        }
        if tag_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut st = self.conn.prepare_cached("INSERT OR IGNORE INTO asset_tags(tag_id, asset_id) VALUES(?, ?)").map_err(e)?;
        let mut changed = Vec::new();
        for id in ids {
            let mut added = false;
            for t in &tag_ids {
                if st.execute(params![t, id]).map_err(e)? > 0 {
                    added = true;
                }
            }
            if added {
                changed.push(*id);
            }
        }
        if !changed.is_empty() {
            self.touch(&changed)?;
            self.refresh_fts(&changed)?;
        }
        Ok(changed)
    }

    pub fn remove_tag(&self, ids: &[AssetId], tag_id: i64) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("DELETE FROM asset_tags WHERE tag_id = ? AND asset_id = ?").map_err(e)?;
        for id in ids {
            st.execute(params![tag_id, id]).map_err(e)?;
        }
        self.touch(ids)?;
        self.refresh_fts(ids)
    }

    pub fn clear_tags(&self, ids: &[AssetId]) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("DELETE FROM asset_tags WHERE asset_id = ?").map_err(e)?;
        for id in ids {
            st.execute([id]).map_err(e)?;
        }
        self.touch(ids)?;
        self.refresh_fts(ids)
    }

    pub fn asset_tags(&self, id: AssetId) -> DbResult<Vec<Tag>> {
        let mut st = self
            .conn
            .prepare("SELECT t.id, t.name, t.color FROM asset_tags x JOIN tags t ON t.id = x.tag_id WHERE x.asset_id = ? ORDER BY t.name COLLATE NOCASE")
            .map_err(e)?;
        let rows = st
            .query_map([id], |r| Ok(Tag { id: r.get(0)?, name: r.get(1)?, color: r.get(2)?, group_ids: vec![], count: 0, starred: false }))
            .map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn assets_tags(&self, ids: &[AssetId]) -> DbResult<std::collections::HashMap<AssetId, Vec<Tag>>> {
        let mut out: std::collections::HashMap<AssetId, Vec<Tag>> = std::collections::HashMap::new();
        for chunk in ids.chunks(900) {
            let ph = vec!["?"; chunk.len()].join(",");
            let sql = format!("SELECT x.asset_id, t.id, t.name, t.color FROM asset_tags x JOIN tags t ON t.id = x.tag_id WHERE x.asset_id IN ({ph}) ORDER BY x.asset_id, t.name COLLATE NOCASE");
            let mut st = self.conn.prepare(&sql).map_err(e)?;
            let rows = st.query_map(rusqlite::params_from_iter(chunk.iter()), |r| Ok((r.get::<_, AssetId>(0)?, Tag { id: r.get(1)?, name: r.get(2)?, color: r.get(3)?, group_ids: vec![], count: 0, starred: false }))).map_err(e)?;
            for (aid, tag) in rows.flatten() {
                out.entry(aid).or_default().push(tag);
            }
        }
        Ok(out)
    }

    pub fn tags(&self) -> DbResult<Vec<Tag>> {
        let mut st = self
            .conn
            .prepare("SELECT t.id, t.name, t.color, t.starred FROM tags t ORDER BY t.name COLLATE NOCASE")
            .map_err(e)?;
        let rows = st
            .query_map([], |r| Ok(Tag { id: r.get(0)?, name: r.get(1)?, color: r.get(2)?, group_ids: vec![], count: 0, starred: r.get::<_, i64>(3)? != 0 }))
            .map_err(e)?;
        let mut tags: Vec<Tag> = rows.filter_map(|r| r.ok()).collect();
        // counted in one pass of their own, with the bin's items set aside first, and matched here: a count per tag joined to
        // assets in SQL could, with outdated statistics, read every asset for every tag
        let mut counts: std::collections::HashMap<i64, i64> = Default::default();
        {
            let mut st = self.conn.prepare("SELECT tag_id, count(*) FROM asset_tags WHERE asset_id NOT IN (SELECT id FROM assets WHERE deleted <> 0) GROUP BY tag_id").map_err(e)?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).map_err(e)?;
            counts.extend(rows.flatten());
        }
        for t in tags.iter_mut() {
            t.count = counts.get(&t.id).copied().unwrap_or(0);
        }
        let mut members: std::collections::HashMap<i64, Vec<i64>> = Default::default();
        {
            let mut st = self.conn.prepare("SELECT tag_id, group_id FROM tag_group_members").map_err(e)?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).map_err(e)?;
            for (t, g) in rows.flatten() {
                members.entry(t).or_default().push(g);
            }
        }
        let shown: std::collections::HashMap<i64, usize> = self.tag_groups()?.iter().enumerate().map(|(i, g)| (g.id, i)).collect();
        for t in tags.iter_mut() {
            if let Some(mut list) = members.remove(&t.id) {
                list.sort_by_key(|g| shown.get(g));
                t.group_ids = list;
            }
        }
        Ok(tags)
    }

    pub fn rename_tag(&mut self, id: i64, new_name: &str) -> DbResult<()> {
        let new_name = new_name.trim();
        if new_name.is_empty() {
            return Err("A tag needs a name".into());
        }
        if let Some(other) = self.tag_id(new_name) {
            if other != id {
                // merge into existing tag
                let tx = self.conn.savepoint().map_err(e)?;
                tx.execute("INSERT OR IGNORE INTO asset_tags(tag_id, asset_id) SELECT ?, asset_id FROM asset_tags WHERE tag_id = ?", params![other, id])
                    .map_err(e)?;
                tx.execute("DELETE FROM tags WHERE id = ?", [id]).map_err(e)?;
                tx.commit().map_err(e)?;
                let ids = self.ids_with_tag(other)?;
                return self.refresh_fts(&ids);
            }
        }
        self.conn.execute("UPDATE tags SET name = ? WHERE id = ?", params![new_name, id]).map_err(e)?;
        let ids = self.ids_with_tag(id)?;
        self.refresh_fts(&ids)
    }

    pub fn delete_tag(&self, id: i64) -> DbResult<()> {
        let ids = self.ids_with_tag(id)?;
        self.conn.execute("DELETE FROM tags WHERE id = ?", [id]).map_err(e)?;
        self.refresh_fts(&ids)
    }

    fn ids_with_tag(&self, tag_id: i64) -> DbResult<Vec<AssetId>> {
        let mut st = self.conn.prepare("SELECT asset_id FROM asset_tags WHERE tag_id = ?").map_err(e)?;
        let rows = st.query_map([tag_id], |r| r.get(0)).map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// Move: the tag leaves every other group.
    pub fn set_tag_group(&self, tag_id: i64, group: Option<i64>) -> DbResult<()> {
        self.conn.execute("DELETE FROM tag_group_members WHERE tag_id = ?", [tag_id]).map_err(e)?;
        if let Some(g) = group {
            self.conn.execute("INSERT OR IGNORE INTO tag_group_members(tag_id, group_id) VALUES(?, ?)", params![tag_id, g]).map_err(e)?;
        }
        Ok(())
    }

    /// Add: it stays in the groups it is already in.
    pub fn add_tag_to_group(&self, tag_id: i64, group: i64) -> DbResult<()> {
        self.conn.execute("INSERT OR IGNORE INTO tag_group_members(tag_id, group_id) VALUES(?, ?)", params![tag_id, group]).map_err(e)?;
        Ok(())
    }

    pub fn remove_tag_from_group(&self, tag_id: i64, group: i64) -> DbResult<()> {
        self.conn.execute("DELETE FROM tag_group_members WHERE tag_id = ? AND group_id = ?", params![tag_id, group]).map_err(e)?;
        Ok(())
    }

    pub fn set_tag_group_description(&self, id: i64, text: &str) -> DbResult<()> {
        self.conn.execute("UPDATE tag_groups SET description = ? WHERE id = ?", params![text, id]).map_err(e)?;
        Ok(())
    }

    /// The groups right in `parent`, in their order.
    fn tag_groups_in(&self, parent: Option<i64>) -> DbResult<Vec<i64>> {
        let mut st = self.conn.prepare("SELECT id FROM tag_groups WHERE parent_id IS ? ORDER BY sort_order, name").map_err(e)?;
        let rows = st.query_map([parent], |r| r.get(0)).map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// The place of a new group in `parent`: the last, or by name where nobody has ordered them.
    fn next_tag_group_place(&self, parent: Option<i64>) -> DbResult<i64> {
        self.conn.query_row("SELECT CASE WHEN COALESCE(max(sort_order), 0) = 0 THEN 0 ELSE max(sort_order) + 1 END FROM tag_groups WHERE parent_id IS ?", [parent], |r| r.get(0)).map_err(e)
    }

    fn order_tag_groups(&self, ids: &[i64]) -> DbResult<()> {
        for (i, id) in ids.iter().enumerate() {
            self.conn.execute("UPDATE tag_groups SET sort_order = ? WHERE id = ?", params![i as i64 + 1, id]).map_err(e)?;
        }
        Ok(())
    }

    fn tag_group_parent(&self, id: i64) -> DbResult<Option<i64>> {
        self.conn.query_row("SELECT parent_id FROM tag_groups WHERE id = ?", [id], |r| r.get(0)).optional().map_err(e)?.ok_or_else(|| "There is no such tag group".into())
    }

    /// Put a group into `parent`, or the top level, just before `before` or last. Whether it left the group it was in.
    pub fn place_tag_group(&self, id: i64, parent: Option<i64>, before: Option<i64>) -> DbResult<bool> {
        let mut above = parent;
        while let Some(p) = above {
            if p == id {
                return Err("A tag group can't be moved into itself".into());
            }
            above = self.tag_group_parent(p)?;
        }
        let from = self.tag_group_parent(id)?;
        self.conn.execute("UPDATE tag_groups SET parent_id = ? WHERE id = ?", params![parent, id]).map_err(e)?;
        let mut list = self.tag_groups_in(parent)?;
        list.retain(|x| *x != id);
        let at = before.and_then(|b| list.iter().position(|x| *x == b)).unwrap_or(list.len());
        list.insert(at, id);
        self.order_tag_groups(&list)?;
        Ok(from != parent)
    }

    /// Items carrying any tag of a group or of those inside it.
    pub fn tag_group_items(&self, group: i64) -> DbResult<Vec<AssetId>> {
        let mut st = self
            .conn
            .prepare("WITH RECURSIVE sub(id) AS (SELECT ? UNION SELECT g.id FROM tag_groups g JOIN sub ON g.parent_id = sub.id)
                 SELECT DISTINCT x.asset_id FROM asset_tags x JOIN tag_group_members m ON m.tag_id = x.tag_id JOIN assets a ON a.id = x.asset_id WHERE m.group_id IN (SELECT id FROM sub) AND a.deleted = 0")
            .map_err(e)?;
        let rows = st.query_map([group], |r| r.get(0)).map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// The tags most often on the same items as any of `ids`, with how many items they share.
    pub fn tags_together(&self, ids: &[i64], limit: i64) -> DbResult<Vec<(i64, i64)>> {
        let these = ids.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(",");
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT tag_id, count(*) AS shared FROM asset_tags
                 WHERE asset_id IN (SELECT asset_id FROM asset_tags WHERE tag_id IN ({these})) AND tag_id NOT IN ({these}) AND asset_id NOT IN (SELECT id FROM assets WHERE deleted <> 0)
                 GROUP BY tag_id ORDER BY shared DESC, tag_id LIMIT ?"
            ))
            .map_err(e)?;
        let rows = st.query_map([limit], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// Take items out of every folder.
    pub fn clear_folders(&self, ids: &[AssetId]) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("DELETE FROM asset_folders WHERE asset_id = ?").map_err(e)?;
        for id in ids {
            st.execute([id]).map_err(e)?;
        }
        self.touch(ids)
    }

    pub fn rotation(&self, id: AssetId) -> i64 {
        self.conn.query_row("SELECT rotation FROM assets WHERE id = ?", [id], |r| r.get(0)).unwrap_or(0)
    }

    pub fn set_rotation(&self, ids: &[AssetId], degrees: i64) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("UPDATE assets SET rotation = ? WHERE id = ?").map_err(e)?;
        for id in ids {
            st.execute(params![degrees.rem_euclid(360), id]).map_err(e)?;
        }
        Ok(())
    }

    /// The file itself changed shape or content: new size, new thumbnail and previews.
    pub fn file_rewritten(&self, id: AssetId, dims: Option<(i64, i64)>, size: i64, mtime: Option<i64>) -> DbResult<()> {
        if let Some((w, h)) = dims {
            self.set_dims(id, w, h)?;
        } else {
            self.conn.execute("UPDATE assets SET width = NULL, height = NULL WHERE id = ?", [id]).map_err(e)?;
        }
        let quick = self.abs_path(id).and_then(|p| filesystem::quick_hash(&p, size as u64).ok());
        self.conn.execute("UPDATE assets SET size = ?, mtime = ?, rotation = 0, content_hash = NULL, quick_hash = ? WHERE id = ?", params![size, mtime, quick, id]).map_err(e)?;
        // a rewritten file is usually a new file under the old name; moves are matched by this
        if let Some(key) = self.abs_path(id).and_then(|p| filesystem::file_key(&p)) {
            self.conn.execute("UPDATE assets SET file_key = ? WHERE id = ?", params![key, id]).map_err(e)?;
        }
        self.invalidate_thumbs(&[id])
    }

    /// A new version number for a thumbnail about to be written by hand.
    pub fn next_thumb_version(&self, id: AssetId) -> DbResult<(String, i64, String)> {
        self.conn.execute("UPDATE assets SET thumb_ver = thumb_ver + 1 WHERE id = ?", [id]).map_err(e)?;
        self.conn.query_row("SELECT uid_text(uid), thumb_ver, ext FROM assets WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(e)
    }

    pub fn tag_groups_counted(&self) -> DbResult<Vec<TagGroup>> {
        let mut groups = self.tag_groups()?;
        let parents: std::collections::HashMap<i64, Option<i64>> = groups.iter().map(|g| (g.id, g.parent_id)).collect();
        let mut items: std::collections::HashMap<i64, Vec<AssetId>> = Default::default();
        let mut st = self
            .conn
            .prepare("SELECT m.group_id, x.asset_id FROM tag_group_members m JOIN asset_tags x ON x.tag_id = m.tag_id WHERE x.asset_id NOT IN (SELECT id FROM assets WHERE deleted <> 0)")
            .map_err(e)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, AssetId>(1)?))).map_err(e)?;
        for (group, item) in rows.flatten() {
            let mut at = Some(group);
            while let Some(g) = at {
                items.entry(g).or_default().push(item);
                at = parents.get(&g).copied().flatten();
            }
        }
        for g in groups.iter_mut() {
            if let Some(mut list) = items.remove(&g.id) {
                list.sort_unstable();
                list.dedup();
                g.count = list.len() as i64;
            }
        }
        Ok(groups)
    }

    /// Every tag group, each followed by those inside it, without counting their items.
    pub fn tag_groups(&self) -> DbResult<Vec<TagGroup>> {
        let mut st = self.conn.prepare("SELECT id, uid_text(uid), parent_id, name, color, icon, description FROM tag_groups ORDER BY sort_order, name").map_err(e)?;
        let rows = st.query_map([], |r| Ok(TagGroup { id: r.get(0)?, uid: r.get(1)?, parent_id: r.get(2)?, name: r.get(3)?, color: r.get(4)?, icon: r.get(5)?, description: r.get(6)?, count: 0 })).map_err(e)?;
        let mut inside: std::collections::HashMap<Option<i64>, Vec<TagGroup>> = Default::default();
        for g in rows.flatten() {
            inside.entry(g.parent_id).or_default().push(g);
        }
        let mut out = vec![];
        let mut next: Vec<TagGroup> = inside.remove(&None).into_iter().flatten().rev().collect();
        while let Some(g) = next.pop() {
            next.extend(inside.remove(&Some(g.id)).into_iter().flatten().rev());
            out.push(g);
        }
        Ok(out)
    }

    pub fn rename_tag_group(&self, id: i64, name: &str) -> DbResult<()> {
        self.conn.execute("UPDATE tag_groups SET name = ? WHERE id = ?", params![name, id]).map_err(e)?;
        Ok(())
    }

    pub fn set_tag_group_look(&self, id: i64, color: Option<&str>, icon: Option<&str>) -> DbResult<()> {
        self.conn.execute("UPDATE tag_groups SET color = ?, icon = ? WHERE id = ?", params![color, icon, id]).map_err(e)?;
        Ok(())
    }

    /// Its tags stay, and the groups inside it take its place.
    pub fn delete_tag_group(&self, id: i64) -> DbResult<()> {
        let parent = self.tag_group_parent(id)?;
        let kids = self.tag_groups_in(Some(id))?;
        if !kids.is_empty() {
            let order: Vec<i64> = self.tag_groups_in(parent)?.into_iter().flat_map(|g| if g == id { kids.clone() } else { vec![g] }).collect();
            self.conn.execute("UPDATE tag_groups SET parent_id = ? WHERE parent_id = ?", params![parent, id]).map_err(e)?;
            self.order_tag_groups(&order)?;
        }
        self.conn.execute("DELETE FROM tag_group_members WHERE group_id = ?", [id]).map_err(e)?;
        self.conn.execute("DELETE FROM tag_groups WHERE id = ?", [id]).map_err(e)?;
        Ok(())
    }

    pub fn create_tag_group(&self, name: &str, color: Option<&str>, parent: Option<i64>) -> DbResult<i64> {
        if let Some(p) = parent {
            self.tag_group_parent(p)?;
        }
        let place = self.next_tag_group_place(parent)?;
        self.conn.execute(concat!("INSERT INTO tag_groups(id, uid, name, color, parent_id, sort_order) VALUES(", next_id!("tag_groups"), ", uid_bytes(?), ?, ?, ?, ?)"), params![new_uid(), name, color, parent, place]).map_err(e)?;
        Ok(self.conn.last_insert_rowid())
    }
}
