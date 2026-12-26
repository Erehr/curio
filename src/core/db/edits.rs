//! Edits to what a person sets on items: names, ratings, notes, colors and the like.

use crate::core::db::{find_link_recycles, insert_link_recycles, IN_TRASH};
use crate::core::db::PURGE_FORGET;
use crate::core::db::PURGE_OPS;
use crate::core::db::PURGE_PHOTO;
use crate::core::db::e;
use crate::core::db::DbResult;
use crate::core::db::Db;
use std::path::Path;
use rusqlite::{params, OptionalExtension};
use crate::core::system::{filesystem, phone};
use crate::core::model::*;

impl Db {
    /// Record a metadata edit (`modified_at`); an edit isn't a use, so imports and bulk edits leave Recently used alone.
    pub fn touch(&self, ids: &[AssetId]) -> DbResult<()> {
        let now = now_ms();
        let mut st = self.conn.prepare_cached("UPDATE assets SET modified_at = ? WHERE id = ?").map_err(e)?;
        for id in ids {
            st.execute(params![now, id]).map_err(e)?;
        }
        Ok(())
    }

    /// Record an opening (`last_used`), in the viewer or another program, for Recently used.
    pub fn mark_used(&self, id: AssetId) -> DbResult<()> {
        self.conn.execute("UPDATE assets SET last_used = ? WHERE id = ?", params![now_ms(), id]).map_err(e)?;
        Ok(())
    }

    /// Clear the Recently used list (`last_used`).
    pub fn clear_used(&self) -> DbResult<()> {
        self.conn.execute("UPDATE assets SET last_used = NULL WHERE last_used IS NOT NULL", []).map_err(e)?;
        Ok(())
    }

    pub fn set_rating(&self, ids: &[AssetId], rating: i64) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("UPDATE assets SET rating = ? WHERE id = ?").map_err(e)?;
        for id in ids {
            st.execute(params![rating.clamp(0, 5), id]).map_err(e)?;
        }
        self.touch(ids)
    }

    pub fn set_favorite(&self, ids: &[AssetId], on: bool) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("UPDATE assets SET favorite = ? WHERE id = ?").map_err(e)?;
        for id in ids {
            st.execute(params![on as i64, id]).map_err(e)?;
        }
        self.touch(ids)
    }

    pub fn set_explicit(&self, ids: &[AssetId], on: bool) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("UPDATE assets SET explicit = ? WHERE id = ?").map_err(e)?;
        for id in ids {
            st.execute(params![on as i64, id]).map_err(e)?;
        }
        self.touch(ids)
    }

    /// Rename an item's file in the managed store or an organizing location (keeping its extension); refuses locations without rename rights.
    pub fn rename_item(&self, id: AssetId, value: &str) -> DbResult<()> {
        let ext = self.may_rename(id)?;
        let value = value.trim();
        let has_ext = !ext.is_empty() && value.to_lowercase().ends_with(&format!(".{ext}"));
        let raw = if has_ext || ext.is_empty() { value.to_string() } else { format!("{value}.{ext}") };
        let file = crate::core::store::clean_name(&raw, false);
        // a letter can take another number of bytes in small, so the ending is cut off as it is written
        let stem = file.rsplit_once('.').filter(|(_, e)| !ext.is_empty() && e.to_lowercase() == ext).map_or(file.as_str(), |(stem, _)| stem);
        if stem.trim().is_empty() {
            return Err("A name can't be empty".into());
        }
        self.conn.execute("UPDATE assets SET name = ? WHERE id = ?", params![file, id]).map_err(e)?;
        self.touch(&[id])?;
        self.refresh_fts(&[id])
    }

    /// Whether the location of an item's file lets it be renamed, an error if not. Answers the file's extension.
    pub fn may_rename(&self, id: AssetId) -> DbResult<String> {
        let (ext, can_rename): (String, bool) = self
            .conn
            .query_row("SELECT a.ext, r.kind = 'managed' OR access_now(r.path, r.access) = 'organize' FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|_| format!("no item {id}"))?;
        if !can_rename {
            return Err("Files in this location can't be renamed. Set its access to Full in Settings › Storage.".into());
        }
        Ok(ext)
    }

    /// The item's file was renamed outside Curio or replaced by one of another type: its name and type follow the file.
    pub fn set_file_name(&self, id: AssetId, file: &str) -> DbResult<()> {
        let ext = filesystem::ext_of(Path::new(file));
        self.conn.execute("UPDATE assets SET name = ?, ext = ? WHERE id = ?", params![file, ext, id]).map_err(e)?;
        self.refresh_fts(&[id])
    }

    /// Writing a file next to an item (subtitles, sidecars): refused in read-only locations, and for copied items, whose folders in the store hold only the items themselves.
    pub fn writes_beside(&self, root_id: i64) -> DbResult<()> {
        self.require_writable(root_id)?;
        let managed = self.conn.query_row("SELECT kind = 'managed' FROM roots WHERE id = ?", [root_id], |r| r.get::<_, bool>(0)).unwrap_or(false);
        if managed {
            return Err("Sidecars can't be written for items copied into the library.".into());
        }
        Ok(())
    }

    pub fn set_annotation(&self, ids: &[AssetId], text: &str) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("UPDATE assets SET annotation = ? WHERE id = ?").map_err(e)?;
        for id in ids {
            st.execute(params![text, id]).map_err(e)?;
        }
        self.touch(ids)?;
        self.refresh_fts(ids)
    }

    /// Those of `ids` that have no notes.
    pub fn without_annotation(&self, ids: &[AssetId]) -> DbResult<Vec<AssetId>> {
        let mut st = self.conn.prepare_cached("SELECT trim(annotation, char(9, 10, 13, 32)) = '' FROM assets WHERE id = ?").map_err(e)?;
        let mut out = Vec::new();
        for id in ids {
            if st.query_row([id], |r| r.get(0)).map_err(e)? {
                out.push(*id);
            }
        }
        Ok(out)
    }

    pub fn set_source_url(&self, ids: &[AssetId], url: &str) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("UPDATE assets SET source_url = ? WHERE id = ?").map_err(e)?;
        for id in ids {
            st.execute(params![url, id]).map_err(e)?;
        }
        self.touch(ids)?;
        self.refresh_fts(ids)
    }

    /// Updates rating, annotation and source URL together without rebuilding FTS; caller refreshes FTS once after merging.
    pub(crate) fn set_merged_meta(&self, id: AssetId, rating: i64, annotation: &str, source_url: &str) -> DbResult<()> {
        self.conn.execute("UPDATE assets SET rating = ?, annotation = ?, source_url = ? WHERE id = ?", params![rating, annotation, source_url, id]).map_err(e)?;
        self.touch(&[id])
    }

    /// Trash is a flag in the index. Files on disk are never deleted by the app.
    pub fn set_deleted(&self, ids: &[AssetId], deleted: bool) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("UPDATE assets SET deleted = ? WHERE id = ?").map_err(e)?;
        for id in ids {
            st.execute(params![deleted as i64, id]).map_err(e)?;
        }
        Ok(())
    }

    /// True when every id is in the trash, either as a trashed item or through a trashed folder entry.
    pub fn all_in_trash(&self, ids: &[AssetId]) -> DbResult<bool> {
        let mut st = self.conn.prepare_cached(&format!("SELECT 1 FROM assets a WHERE a.id = ? AND ({IN_TRASH})")).map_err(e)?;
        for id in ids {
            if st.query_row([id], |_| Ok(())).optional().map_err(e)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Every item in the trash: whole trashed items and items with trashed folder entries.
    pub fn trashed_ids(&self) -> DbResult<Vec<AssetId>> {
        let mut st = self.conn.prepare_cached("SELECT id FROM assets WHERE deleted = 1 UNION SELECT DISTINCT asset_id FROM trashed_entries").map_err(e)?;
        let rows = st.query_map([], |r| r.get(0)).map_err(e)?.collect::<Result<Vec<_>, _>>().map_err(e)?;
        Ok(rows)
    }

    /// Forget these items if they are in the trash, and the folder entries of theirs that are. Anything else is left alone. The library's own copies of forgotten items are queued in `file_ops` for the Recycle Bin; a trashed entry's link goes once the store follows.
    pub fn purge_items(&mut self, ids: &[AssetId]) -> DbResult<usize> {
        // the files grouped into an item go with it; listed before any row goes, as a gone item lets go of its members
        let ids = &self.with_members(ids)?;
        let mut link_recycles = Vec::new();
        for chunk in ids.chunks(900) {
            let list = chunk.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
            if let Some(found) = find_link_recycles(&self.conn, &format!("a.deleted = 1 AND a.id IN ({list})"))? {
                link_recycles.push(found);
            }
        }
        let tx = self.conn.savepoint().map_err(e)?;
        let mut n = 0;
        {
            for pending in link_recycles {
                insert_link_recycles(&tx, Some(pending))?;
            }
            let mut op = tx.prepare_cached(&format!("{PURGE_OPS} AND a.id = ?2")).map_err(e)?;
            let mut photo = if phone::is_phone() { Some(tx.prepare_cached(PURGE_PHOTO).map_err(e)?) } else { None };
            let mut forget = tx.prepare_cached(PURGE_FORGET).map_err(e)?;
            let mut fts = tx.prepare_cached("DELETE FROM asset_fts WHERE rowid = ?1 AND EXISTS (SELECT 1 FROM assets WHERE id = ?1 AND deleted = 1)").map_err(e)?;
            let mut row = tx.prepare_cached("DELETE FROM assets WHERE id = ? AND deleted = 1").map_err(e)?;
            let now = now_ms();
            for id in ids {
                op.execute(params![now, id]).map_err(e)?;
                if let Some(photo) = &mut photo {
                    photo.execute(params![now, id]).map_err(e)?;
                }
                forget.execute([id]).map_err(e)?;
                fts.execute([id]).map_err(e)?;
                n += row.execute([id]).map_err(e)?;
            }
            // items still here only had folder entries in the trash
            let mut entries = tx.prepare_cached("DELETE FROM trashed_entries WHERE asset_id = ?").map_err(e)?;
            for id in ids {
                if entries.execute([id]).map_err(e)? > 0 {
                    n += 1;
                }
            }
        }
        tx.commit().map_err(e)?;
        Ok(n)
    }

}
