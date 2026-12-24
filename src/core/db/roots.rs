//! Locations: the folders a library reads, their state and what they hold.

use crate::core::db::row_ids::next_id;
use crate::core::db::{find_link_recycles, insert_link_recycles};
use crate::core::db::fold_path;
use crate::core::db::read_only_message;
use crate::core::db::e;
use crate::core::db::DbResult;
use crate::core::db::Db;
use std::path::{Path, PathBuf};
use rusqlite::{params, OptionalExtension};
use crate::core::system::{filesystem, phone};
use crate::core::model::*;

/// Matches the rows below a directory, by the pattern `below` makes of it. Linux tells names apart by case, which LIKE doesn't: it would also match `Photos/` for `photos`.
pub(crate) const BELOW: &str = if filesystem::IGNORES_CASE { "rel_path LIKE ? ESCAPE '\\'" } else { "rel_path GLOB ?" };

/// A directory as the pattern `BELOW` takes.
pub(crate) fn below(dir: &str) -> String {
    if filesystem::IGNORES_CASE {
        format!("{}/%", crate::core::query::compile::escape_like(dir))
    } else {
        format!("{}/*", dir.replace('[', "[[]").replace('*', "[*]").replace('?', "[?]"))
    }
}

/// A path to compare with others: resolved and, where the filesystem ignores case, folded, so another spelling of the same folder is still caught.
pub(crate) fn compared(p: &Path) -> PathBuf {
    let c = filesystem::canonical_existing_part(p);
    if filesystem::IGNORES_CASE { fold_path(&c.to_string_lossy()).into() } else { c }
}

/// What Curio may do in a location at `path` now: what was set for it, unless a phone lets the app only look.
pub(super) fn access_now(path: &str, set: &str) -> RootAccess {
    match phone::access(Path::new(path)) {
        None | Some(phone::Access::All) => RootAccess::parse(set),
        _ => RootAccess::ReadOnly,
    }
}

fn root_row(r: &rusqlite::Row) -> rusqlite::Result<Root> {
    let path: String = r.get(1)?;
    let kind = RootKind::parse(&r.get::<_, String>(2)?);
    let explicit_only = r.get::<_, i64>(6)? != 0;
    let access = if kind == RootKind::Unknown { RootAccess::ReadOnly } else { access_now(&path, &r.get::<_, String>(10)?) };
    Ok(Root {
        id: r.get(0)?,
        uid: r.get(14)?,
        listed: kind == RootKind::Linked && (!explicit_only || crate::core::import::eagle::eagle_images_path(&path)),
        path,
        kind,
        label: r.get(3)?,
        enabled: r.get::<_, i64>(4)? != 0,
        watch: r.get::<_, i64>(5)? != 0,
        explicit_only,
        online: kind != RootKind::Unknown && r.get::<_, i64>(7)? != 0,
        last_scan: r.get(8)?,
        asset_count: r.get(9)?,
        access,
        hint: None,
        icon: r.get(11)?,
        color: r.get(12)?,
        auto_tags: r.get::<_, Option<String>>(13)?.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
    })
}

impl Db {
    pub fn root_exists(&self, id: i64) -> bool {
        self.conn.query_row("SELECT 1 FROM roots WHERE id = ?", [id], |_| Ok(())).is_ok()
    }

    pub fn add_root(&self, path: &str, kind: RootKind, explicit_only: bool) -> DbResult<i64> {
        if let Some(id) = self.root_id_for_path(path) {
            // adding a folder as a full location upgrades one that only held individually linked files
            if !explicit_only {
                self.conn.execute("UPDATE roots SET explicit_only = 0 WHERE id = ? AND explicit_only <> 0", [id]).map_err(e)?;
            }
            return Ok(id);
        }
        let label = Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
        let volume = filesystem::volume_of(Path::new(path));
        self.conn
            .execute(
                concat!("INSERT INTO roots(id, uid, path, kind, label, volume, explicit_only, sort_order) VALUES(", next_id!("roots"), ", uid_bytes(?), ?, ?, ?, ?, ?, (SELECT COALESCE(max(sort_order), 0) + 1 FROM roots))"),
                params![new_uid(), path, kind.as_str(), label, volume, explicit_only as i64],
            )
            .map_err(e)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Every folder inside a location (including empty ones indexed in `root_dirs`), with the number of items below it; sorted by path.
    pub fn root_dirs(&self, root: i64) -> DbResult<Vec<(String, i64)>> {
        // rtrim with every character but `/` cuts the file name off, leaving "a/b/" (or "" for the top)
        let mut st = self
            .conn
            .prepare("SELECT rtrim(rel_path, replace(rel_path, '/', '')), count(*) FROM assets WHERE root_id = ? AND deleted = 0 AND part_of IS NULL GROUP BY 1")
            .map_err(e)?;
        let rows: Vec<(String, i64)> = st.query_map([root], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?.filter_map(|r| r.ok()).collect();
        let mut dirs: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
        for (dir, n) in rows {
            let mut at = 0;
            while let Some(i) = dir[at..].find('/') {
                *dirs.entry(dir[..at + i].to_string()).or_default() += n;
                at += i + 1;
            }
        }
        let mut st = self.conn.prepare("SELECT rel_path FROM root_dirs WHERE root_id = ?").map_err(e)?;
        let stored: Vec<String> = st.query_map([root], |r| r.get(0)).map_err(e)?.filter_map(|r| r.ok()).collect();
        for rel in stored {
            let mut at = 0;
            while let Some(i) = rel[at..].find('/') {
                dirs.entry(rel[..at + i].to_string()).or_insert(0);
                at += i + 1;
            }
            if !rel.is_empty() {
                dirs.entry(rel).or_insert(0);
            }
        }
        Ok(dirs.into_iter().collect())
    }

    /// Replace the indexed directory list for a linked location. Returns whether the set changed.
    pub fn sync_root_dirs(&mut self, root: i64, dirs: &[String]) -> DbResult<bool> {
        let mut existing: std::collections::HashSet<String> = {
            let mut st = self.conn.prepare("SELECT rel_path FROM root_dirs WHERE root_id = ?").map_err(e)?;
            let rows = st.query_map([root], |r| r.get(0)).map_err(e)?;
            rows.filter_map(|r| r.ok()).collect()
        };
        let want: std::collections::HashSet<&str> = dirs.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
        if existing.len() == want.len() && want.iter().all(|d| existing.contains(*d)) {
            return Ok(false);
        }
        self.tx(|db| {
            if !db.root_exists(root) {
                return Ok(());
            }
            let mut del = db.conn.prepare_cached("DELETE FROM root_dirs WHERE root_id = ? AND rel_path = ?").map_err(e)?;
            for old in existing.drain() {
                if !want.contains(old.as_str()) {
                    del.execute(params![root, old]).map_err(e)?;
                }
            }
            let mut ins = db.conn.prepare_cached("INSERT OR IGNORE INTO root_dirs(root_id, rel_path) VALUES(?, ?)").map_err(e)?;
            for d in &want {
                ins.execute(params![root, d]).map_err(e)?;
            }
            Ok(())
        })?;
        Ok(true)
    }

    /// Record a directory (and any parent directories) inside a location. Returns true if any row was inserted.
    pub fn add_root_dir(&self, root: i64, rel_path: &str) -> DbResult<bool> {
        let rel = rel_path.trim_matches('/');
        if rel.is_empty() || !self.root_exists(root) {
            return Ok(false);
        }
        let mut added = false;
        let mut ins = self.conn.prepare_cached("INSERT OR IGNORE INTO root_dirs(root_id, rel_path) VALUES(?, ?)").map_err(e)?;
        let mut at = 0;
        while let Some(i) = rel[at..].find('/') {
            added |= ins.execute(params![root, &rel[..at + i]]).map_err(e)? > 0;
            at += i + 1;
        }
        added |= ins.execute(params![root, rel]).map_err(e)? > 0;
        Ok(added)
    }

    /// Remove a directory and all its descendants from `root_dirs`. Returns true if any row was deleted.
    pub fn remove_root_dir_tree(&self, root: i64, rel_path: &str) -> DbResult<bool> {
        let rel = rel_path.trim_matches('/');
        if rel.is_empty() {
            return Ok(false);
        }
        let below = below(rel);
        let n = self.conn.execute(&format!("DELETE FROM root_dirs WHERE root_id = ? AND (rel_path = ? OR {BELOW})"), params![root, rel, below]).map_err(e)?;
        Ok(n > 0)
    }

    /// `remove_root_dir_tree` for a directory whose name changed only in case: the one it has now stays.
    pub fn remove_root_dir_tree_as_written(&self, root: i64, rel: &str) -> DbResult<bool> {
        let below = format!("{rel}/");
        let n = self.conn.execute("DELETE FROM root_dirs WHERE root_id = ? AND (rel_path = ? OR substr(rel_path, 1, length(?3)) = ?3)", params![root, rel, below]).map_err(e)?;
        Ok(n > 0)
    }

    /// Move/rename a directory and its descendants inside `root_dirs` (within the same root or into `to_root`).
    pub fn move_root_dir_tree(&self, from_root: i64, from_rel: &str, to_root: i64, to_rel: &str) -> DbResult<()> {
        let from_rel = from_rel.trim_matches('/');
        let to_rel = to_rel.trim_matches('/');
        let below = below(from_rel);
        let rows: Vec<String> = {
            let mut st = self.conn.prepare(&format!("SELECT rel_path FROM root_dirs WHERE root_id = ? AND (rel_path = ? OR {BELOW})")).map_err(e)?;
            let q = st.query_map(params![from_root, from_rel, below], |r| r.get(0)).map_err(e)?;
            q.filter_map(|r| r.ok()).collect()
        };
        self.remove_root_dir_tree(from_root, from_rel)?;
        self.add_root_dir(to_root, to_rel)?;
        let prefix = format!("{from_rel}/");
        for r in rows {
            if let Some(rest) = r.strip_prefix(&prefix) {
                let next = if to_rel.is_empty() { rest.to_string() } else { format!("{to_rel}/{rest}") };
                self.add_root_dir(to_root, &next)?;
            }
        }
        Ok(())
    }

    /// Put a location just before `before` (or last). All locations are renumbered.
    pub fn place_root(&self, id: i64, before: Option<i64>) -> DbResult<()> {
        let mut list: Vec<i64> = self.roots()?.into_iter().map(|r| r.id).filter(|r| *r != id).collect();
        let at = before.and_then(|b| list.iter().position(|x| *x == b)).unwrap_or(list.len());
        list.insert(at, id);
        for (i, r) in list.iter().enumerate() {
            self.conn.execute("UPDATE roots SET sort_order = ? WHERE id = ?", params![i as i64 + 1, r]).map_err(e)?;
        }
        Ok(())
    }

    /// The managed store moves with its library folder, so its stored path follows. Rows left by opens under an earlier path are merged in.
    pub fn repoint_managed_root(&mut self, path: &str) -> DbResult<()> {
        let rows: Vec<(i64, String)> = {
            let mut st = self.conn.prepare("SELECT id, path FROM roots WHERE kind = ? ORDER BY id").map_err(e)?;
            let rows = st.query_map([RootKind::Managed.as_str()], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
            rows.filter_map(|r| r.ok()).collect()
        };
        if rows.iter().all(|(_, p)| p == path) {
            return Ok(());
        }
        self.tx(|db| {
            let keep = match rows.iter().find(|(_, p)| p == path) {
                Some((id, _)) => *id,
                None => {
                    let id = rows[0].0;
                    db.conn.execute("UPDATE roots SET path = ?, volume = ? WHERE id = ?", params![path, filesystem::volume_of(Path::new(path)), id]).map_err(e)?;
                    id
                }
            };
            for (id, _) in rows.iter().filter(|(id, _)| *id != keep) {
                db.conn.execute("UPDATE OR IGNORE assets SET root_id = ? WHERE root_id = ?", params![keep, id]).map_err(e)?;
                db.conn.execute("UPDATE file_ops SET root_id = ? WHERE root_id = ?", params![keep, id]).map_err(e)?;
                db.conn.execute("UPDATE OR IGNORE forgotten_files SET root_id = ? WHERE root_id = ?", params![keep, id]).map_err(e)?;
                let left: i64 = db.conn.query_row("SELECT count(*) FROM assets WHERE root_id = ?", [id], |r| r.get(0)).map_err(e)?;
                if left == 0 {
                    db.conn.execute("DELETE FROM roots WHERE id = ?", [id]).map_err(e)?;
                }
            }
            Ok(())
        })
    }

    /// Placement keys made by an earlier folding rule are made again.
    pub fn refold_placement_keys(&self) -> DbResult<usize> {
        self.conn.execute("UPDATE OR IGNORE placements SET rel_key = fold_path(rel_path) WHERE rel_key <> fold_path(rel_path)", []).map_err(e)
    }

    pub fn root_id_for_path(&self, path: &str) -> Option<i64> {
        self.conn.query_row("SELECT id FROM roots WHERE path = ?", [path], |r| r.get(0)).optional().ok().flatten()
    }

    pub fn roots(&self) -> DbResult<Vec<Root>> {
        let mut st = self
            .conn
            .prepare(
                "SELECT r.id, r.path, r.kind, r.label, r.enabled, r.watch, r.explicit_only, r.online, r.last_scan,
                        (SELECT count(*) FROM assets a WHERE a.root_id = r.id AND a.deleted = 0 AND a.part_of IS NULL), r.access, r.icon, r.color, r.auto_tags, uid_text(r.uid)
                 FROM roots r ORDER BY r.sort_order, r.kind DESC, r.label COLLATE NOCASE",
            )
            .map_err(e)?;
        let rows = st.query_map([], root_row).map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// One location, without the item count the sidebar shows.
    pub fn root(&self, id: i64) -> Option<Root> {
        self.conn
            .query_row("SELECT r.id, r.path, r.kind, r.label, r.enabled, r.watch, r.explicit_only, r.online, r.last_scan, 0, r.access, r.icon, r.color, r.auto_tags, uid_text(r.uid) FROM roots r WHERE r.id = ?", [id], root_row)
            .optional()
            .ok()
            .flatten()
    }

    /// Remove the locations made for files linked one by one that no item uses any more (the triggers miss those whose file work was still pending).
    pub fn drop_empty_loose_roots(&self) -> DbResult<usize> {
        self.conn
            .execute("DELETE FROM roots WHERE id IN (SELECT r.id FROM roots r WHERE r.kind = 'linked' AND r.explicit_only = 1 AND NOT (r.path LIKE '%.library/images' OR r.path LIKE '%.library\\images') AND NOT EXISTS (SELECT 1 FROM assets a WHERE a.root_id = r.id) AND NOT EXISTS (SELECT 1 FROM file_ops o WHERE o.root_id = r.id))", [])
            .map_err(e)
    }

    /// Whether a root's folder is there right now. One that is no longer part of the library isn't waited for.
    pub fn root_reachable(&self, id: i64) -> bool {
        self.root(id).is_none_or(|r| filesystem::root_online(Path::new(&r.path)))
    }

    /// Whether a location's drive is away: its folder can't be listed, or is empty although files are known there. The folder a drive is mounted at stays without the drive.
    pub fn root_away(&self, root: &Root) -> bool {
        let path = Path::new(&root.path);
        if !filesystem::root_online(path) {
            return true;
        }
        root.kind == RootKind::Linked && !root.explicit_only && filesystem::says_nothing(path) && self.conn.query_row("SELECT EXISTS (SELECT 1 FROM assets WHERE root_id = ? AND status <> 2)", [root.id], |r| r.get(0)).unwrap_or(false)
    }

    pub fn set_root_online(&self, id: i64, online: bool) -> DbResult<()> {
        self.conn.execute("UPDATE roots SET online = ? WHERE id = ?", params![online as i64, id]).map_err(e)?;
        if !online {
            self.conn.execute("UPDATE assets SET status = 1 WHERE root_id = ? AND status = 0", [id]).map_err(e)?;
        }
        Ok(())
    }

    /// The managed store is the library's own, so it always stays writable.
    pub fn set_root_access(&self, id: i64, access: RootAccess) -> DbResult<()> {
        let n = self
            .conn
            .execute("UPDATE roots SET access = ? WHERE id = ? AND kind != 'managed'", params![access.as_str(), id])
            .map_err(e)?;
        if n == 0 {
            return Err("The library's own storage can't be made read-only".into());
        }
        Ok(())
    }

    /// The one check before Curio writes a file inside a root.
    pub fn require_writable(&self, root_id: i64) -> DbResult<()> {
        let row: Option<(String, bool)> = self
            .conn
            .query_row("SELECT label, access_now(path, access) = 'read_only' FROM roots WHERE id = ?", [root_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(e)?;
        match row {
            Some((label, true)) => Err(read_only_message(&label)),
            _ => Ok(()),
        }
    }

    /// `require_writable` for a path that needn't belong to an asset: refused inside any read-only root.
    pub fn require_writable_path(&self, path: &Path) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("SELECT path, label FROM roots WHERE access_now(path, access) = 'read_only'").map_err(e)?;
        let rows: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?.filter_map(|r| r.ok()).collect();
        let at = compared(path);
        match rows.iter().find(|(root, _)| at.starts_with(compared(Path::new(root)))) {
            Some((_, label)) => Err(read_only_message(label)),
            None => Ok(()),
        }
    }

    /// A location's icon or colour; empty clears it.
    pub fn set_root_label(&self, id: i64, label: &str) -> DbResult<()> {
        self.conn.execute("UPDATE roots SET label = ? WHERE id = ?", params![label, id]).map_err(e)?;
        Ok(())
    }

    pub fn set_root_look(&self, id: i64, icon: bool, value: Option<&str>) -> DbResult<()> {
        let col = if icon { "icon" } else { "color" };
        let v = value.filter(|v| !v.is_empty());
        self.conn.execute(&format!("UPDATE roots SET {col} = ? WHERE id = ?"), params![v, id]).map_err(e)?;
        Ok(())
    }

    /// Tags added to files discovered in this location. Returns existing items that gained at least one tag.
    pub fn set_root_auto_tags(&self, id: i64, tags: &[String]) -> DbResult<Vec<AssetId>> {
        let clean: Vec<String> = tags.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let json = if clean.is_empty() { None } else { serde_json::to_string(&clean).ok() };
        self.conn.execute("UPDATE roots SET auto_tags = ? WHERE id = ?", params![json, id]).map_err(e)?;
        if clean.is_empty() {
            return Ok(Vec::new());
        }
        let mut st = self.conn.prepare("SELECT id FROM assets WHERE root_id = ? AND deleted = 0 AND part_of IS NULL").map_err(e)?;
        let inside: Vec<AssetId> = st.query_map([id], |r| r.get(0)).map_err(e)?.filter_map(|r| r.ok()).collect();
        self.add_tags_new(&inside, &clean)
    }

    pub fn set_root_flags(&self, id: i64, enabled: bool, watch: bool) -> DbResult<()> {
        self.conn
            .execute("UPDATE roots SET enabled = ?, watch = ? WHERE id = ?", params![enabled as i64, watch as i64, id])
            .map_err(e)?;
        Ok(())
    }

    pub fn touch_root_scan(&self, id: i64) -> DbResult<()> {
        self.conn.execute("UPDATE roots SET first_scan = CASE WHEN last_scan IS NULL THEN ?1 ELSE first_scan END, last_scan = ?1 WHERE id = ?2", params![now_ms(), id]).map_err(e)?;
        Ok(())
    }

    /// Point a root at a new location (drive letter changed, share remounted, tree moved).
    /// Asset ids, tags and metadata are untouched; status is re-checked by the next scan.
    pub fn relocate_root(&self, id: i64, new_path: &str) -> DbResult<()> {
        let volume = filesystem::volume_of(Path::new(new_path));
        self.conn
            .execute("UPDATE roots SET path = ?, volume = ?, online = 1 WHERE id = ?", params![new_path, volume, id])
            .map_err(e)?;
        Ok(())
    }

    /// Remove a deleted directory's assets, FTS rows, forgotten paths, directory records and any `files/` links in one savepoint.
    pub fn purge_root_dir(&mut self, root_id: i64, rel: &str) -> DbResult<Vec<AssetId>> {
        let rel = rel.trim_matches('/');
        if rel.is_empty() {
            return Ok(Vec::new());
        }
        let below = below(rel);
        let ids: Vec<AssetId> = {
            let mut st = self.conn.prepare(&format!("SELECT id FROM assets WHERE root_id = ? AND {BELOW}")).map_err(e)?;
            let rows = st.query_map(params![root_id, &below], |r| r.get(0)).map_err(e)?;
            rows.filter_map(|r| r.ok()).collect()
        };
        let mut link_recycles = Vec::new();
        for chunk in ids.chunks(900) {
            let list = chunk.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
            if let Some(found) = find_link_recycles(&self.conn, &format!("a.id IN ({list})"))? {
                link_recycles.push(found);
            }
        }
        self.in_tx(|db| {
            db.release_from(&format!("SELECT id FROM assets WHERE root_id = ?1 AND {}", BELOW.replace('?', "?2")), params![root_id, &below])?;
            for pending in link_recycles {
                insert_link_recycles(&db.conn, Some(pending))?;
            }
            db.conn.execute(&format!("DELETE FROM asset_fts WHERE rowid IN (SELECT id FROM assets WHERE root_id = ? AND {BELOW})"), params![root_id, &below]).map_err(e)?;
            db.conn.execute(&format!("DELETE FROM assets WHERE root_id = ? AND {BELOW}"), params![root_id, &below]).map_err(e)?;
            db.conn.execute(&format!("DELETE FROM forgotten_files WHERE root_id = ? AND {BELOW}"), params![root_id, &below]).map_err(e)?;
            db.conn.execute(&format!("DELETE FROM root_dirs WHERE root_id = ? AND (rel_path = ? OR {BELOW})"), params![root_id, rel, &below]).map_err(e)?;
            Ok(())
        })?;
        Ok(ids)
    }

    /// Remove a root from the library. Its index rows go to the trash flag first; files are
    /// never touched. With `purge` the rows (and their tags/fields) are deleted from the index.
    pub fn remove_root(&mut self, id: i64, purge: bool) -> DbResult<()> {
        let pending = if purge { find_link_recycles(&self.conn, &format!("a.root_id = {id}"))? } else { None };
        self.in_tx(|db| {
            db.conn.execute("DELETE FROM forgotten_files WHERE root_id = ?", [id]).map_err(e)?;
            if purge {
                db.release_from("SELECT id FROM assets WHERE root_id = ?1", params![id])?;
                insert_link_recycles(&db.conn, pending)?;
                db.conn.execute("DELETE FROM asset_fts WHERE rowid IN (SELECT id FROM assets WHERE root_id = ?)", [id]).map_err(e)?;
                db.conn.execute("DELETE FROM assets WHERE root_id = ?", [id]).map_err(e)?;
                db.conn.execute("DELETE FROM roots WHERE id = ?", [id]).map_err(e)?;
            } else {
                db.conn.execute("UPDATE roots SET enabled = 0, watch = 0 WHERE id = ?", [id]).map_err(e)?;
                db.conn.execute("UPDATE assets SET deleted = 1 WHERE root_id = ?", [id]).map_err(e)?;
            }
            Ok(())
        })
    }
}
