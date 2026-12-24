//! Items as the scanner writes them and as the window reads them back.

use crate::core::db::row_ids::next_id;
use crate::core::db::ITEMS;
use crate::core::db::UNCATEGORIZED;
use crate::core::db::Counts;
use crate::core::db::e;
use crate::core::db::DbResult;
use crate::core::db::Db;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use rusqlite::{params, params_from_iter, OptionalExtension};
use crate::core::images::color;
use crate::core::system::filesystem;
use crate::core::duplicates::fingerprints::{self, Look};
use crate::core::model::*;
use crate::core::query::fields::FieldCatalog;
use crate::core::db::search::not_in_roots;

const ASSET_COLS: &str = "a.id, uid_text(a.uid), a.root_id, a.rel_path, a.name, a.ext, a.mime, a.kind, a.size, \
    a.width, a.height, a.aspect, a.duration, a.ctime, a.mtime, a.added_at, a.modified_at, a.rating, a.annotation, \
    a.source_url, a.palette, a.quick_hash, a.content_hash, a.status, a.deleted, a.thumb_state, a.thumb_ver, r.path, \
    a.part_of, a.part_role, (SELECT count(*) FROM assets m WHERE m.part_of = a.id), a.favorite, a.explicit";

/// Rows inserted or updated by the scanner.
#[derive(Clone, Debug)]
pub struct ScannedFile {
    /// The id a new item takes when it was given out before; without one it gets its own.
    pub uid: Option<String>,
    pub rel_path: String,
    pub name: String,
    pub ext: String,
    pub size: i64,
    pub mtime: Option<i64>,
    pub ctime: Option<i64>,
    pub file_key: Option<String>,
    pub quick_hash: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration: Option<f64>,
    pub animated: Option<bool>,
    pub kind: Option<AssetKind>,
}

fn aspect_of(w: Option<i64>, h: Option<i64>) -> f64 {
    match (w, h) {
        (Some(w), Some(h)) if w > 0 && h > 0 => w as f64 / h as f64,
        _ => 1.0,
    }
}

impl Db {
    pub fn insert_scanned(&self, root_id: i64, f: &ScannedFile) -> DbResult<AssetId> {
        let now = now_ms();
        // added back, by the user or because it changed: no longer forgotten
        self.unforget(root_id, &f.rel_path)?;
        let kind = f.kind.unwrap_or_else(|| kind_for_ext(&f.ext));
        let aspect = aspect_of(f.width, f.height);
        self.conn
            .prepare_cached(
                concat!(
                    "INSERT INTO assets(id, uid, root_id, rel_path, name, ext, mime, kind, size, width, height, aspect, duration,
                        ctime, mtime, added_at, modified_at, quick_hash, file_key, animated, status)
                     VALUES(", next_id!("assets"), ",uid_bytes(?),?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,0)"
                ),
            )
            .and_then(|mut st| {
                st.execute(params![
                    f.uid.clone().unwrap_or_else(new_uid),
                    root_id,
                    f.rel_path,
                    f.name,
                    f.ext,
                    mime_for_ext(&f.ext),
                    kind.as_str(),
                    f.size,
                    f.width,
                    f.height,
                    aspect,
                    f.duration,
                    f.ctime,
                    f.mtime,
                    now,
                    now,
                    f.quick_hash,
                    f.file_key,
                    f.animated.map(|b| b as i64)
                ])
            })
            .map_err(e)?;
        let id = self.conn.last_insert_rowid();
        self.refresh_fts(&[id])?;
        Ok(id)
    }

    /// File content changed in place: keep identity and user metadata, invalidate derived data.
    pub fn update_scanned(&self, id: AssetId, f: &ScannedFile) -> DbResult<()> {
        let aspect = match (f.width, f.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some(w as f64 / h as f64),
            _ => None,
        };
        self.conn
            .execute(
                "UPDATE assets SET size = ?, mtime = ?, ctime = COALESCE(?, ctime), width = COALESCE(?, width),
                    height = COALESCE(?, height), aspect = COALESCE(?, aspect), duration = COALESCE(?, duration), quick_hash = ?,
                    file_key = COALESCE(?, file_key), animated = ?, content_hash = NULL, status = 0,
                    thumb_state = CASE WHEN thumb_state = 0 THEN 0 ELSE 3 END, thumb_ver = thumb_ver + 1, meta_state = 0
                 WHERE id = ?",
                params![f.size, f.mtime, f.ctime, f.width, f.height, aspect, f.duration, f.quick_hash, f.file_key, f.animated.map(|b| b as i64), id],
            )
            .map_err(e)?;
        Ok(())
    }

    /// A format plugin's thumbnails made again: every one (`all`), or those that couldn't be made. Answers how many files.
    pub fn remake_thumbs(&self, exts: &[String], all: bool) -> DbResult<usize> {
        if exts.is_empty() {
            return Ok(0);
        }
        let list = vec!["?"; exts.len()].join(", ");
        let set = if all { "thumb_state = CASE WHEN thumb_state = 0 THEN 0 ELSE 3 END, thumb_ver = thumb_ver + 1" } else { "thumb_state = 0" };
        let only = if all { "" } else { " AND thumb_state = 2" };
        self.conn.execute(&format!("UPDATE assets SET {set} WHERE deleted = 0 AND part_of IS NULL{only} AND ext IN ({list})"), params_from_iter(exts.iter())).map_err(e)
    }

    /// Asset found at a new place (moved/renamed). Identity, tags and fields are preserved.
    pub fn move_asset(&self, id: AssetId, root_id: i64, rel_path: &str, name: &str) -> DbResult<()> {
        let ext = filesystem::ext_of(Path::new(name));
        self.conn
            .execute(
                "UPDATE assets SET root_id = ?, rel_path = ?, name = ?, ext = ?, status = 0 WHERE id = ?",
                params![root_id, rel_path, name, ext, id],
            )
            .map_err(e)?;
        self.refresh_fts(&[id])?;
        Ok(())
    }

    pub fn set_status(&self, ids: &[AssetId], status: Availability) -> DbResult<()> {
        let mut st = self.conn.prepare_cached("UPDATE assets SET status = ? WHERE id = ?").map_err(e)?;
        for id in ids {
            st.execute(params![status as i64, id]).map_err(e)?;
        }
        Ok(())
    }

    /// A missing item a new file may be, moved: by its file key, else by its quick hash and size.
    pub fn find_move_candidate(&self, file_key: Option<&str>, quick_hash: Option<&str>, size: i64) -> Option<AssetId> {
        self.find_move_candidates(file_key, quick_hash, size).into_iter().next()
    }

    /// Every missing item a new file may be, best first, so one already claimed by another file doesn't hide the rest.
    pub fn find_move_candidates(&self, file_key: Option<&str>, quick_hash: Option<&str>, size: i64) -> Vec<AssetId> {
        let mut out: Vec<AssetId> = vec![];
        let mut take = |sql: &str, p: &[&dyn rusqlite::ToSql]| {
            if let Ok(mut st) = self.conn.prepare_cached(sql) {
                if let Ok(rows) = st.query_map(p, |r| r.get::<_, AssetId>(0)) {
                    out.extend(rows.filter_map(|r| r.ok()));
                }
            }
        };
        if let Some(k) = file_key {
            // file systems reuse identities, so a new file can carry a deleted file's key
            take("SELECT id FROM assets WHERE file_key = ?1 AND status = 2 AND deleted = 0 AND size = ?2 AND (?3 IS NULL OR quick_hash IS NULL OR quick_hash = ?3) LIMIT 64", &[&k, &size, &quick_hash]);
        }
        if let Some(h) = quick_hash {
            take("SELECT id FROM assets WHERE quick_hash = ?1 AND size = ?2 AND status = 2 AND deleted = 0 LIMIT 64", &[&h, &size]);
        }
        let mut seen = HashSet::new();
        out.retain(|id| seen.insert(*id));
        out
    }

    fn set_thumb_done_inner(&self, id: AssetId, ver: Option<i64>, ok: bool, dims: Option<(i64, i64)>, palette: Option<&[PaletteColor]>, look: Option<&Look>) -> DbResult<bool> {
        let pal = palette.filter(|p| !p.is_empty()).map(color::pack_palette);
        let (w, h) = dims.map(|(w, h)| (Some(w), Some(h))).unwrap_or((None, None));
        let state = if ok { 1 } else { 2 };
        let denom = h.unwrap_or(1).max(1);
        let n = match ver {
            Some(v) => self.conn.execute(
                "UPDATE assets SET thumb_state = ?, width = COALESCE(width, ?), height = COALESCE(height, ?),
                   aspect = CASE WHEN width IS NULL AND ? IS NOT NULL THEN ? * 1.0 / ? ELSE aspect END,
                   palette = COALESCE(?, palette) WHERE id = ? AND thumb_ver = ?",
                params![state, w, h, w, w, denom, pal, id, v],
            ),
            None => self.conn.execute(
                "UPDATE assets SET thumb_state = ?, width = COALESCE(width, ?), height = COALESCE(height, ?),
                   aspect = CASE WHEN width IS NULL AND ? IS NOT NULL THEN ? * 1.0 / ? ELSE aspect END,
                   palette = COALESCE(?, palette) WHERE id = ?",
                params![state, w, h, w, w, denom, pal, id],
            ),
        }
        .map_err(e)?;
        if n == 0 {
            return Ok(false);
        }
        if let Some(l) = look {
            self.set_look_inner(id, l, ver)?;
        }
        Ok(true)
    }

    pub fn set_thumb_done(&self, id: AssetId, ok: bool, dims: Option<(i64, i64)>, palette: Option<&[PaletteColor]>, look: Option<&Look>) -> DbResult<()> {
        self.set_thumb_done_inner(id, None, ok, dims, palette, look)?;
        Ok(())
    }

    /// Updates thumbnail state, palette and look only while `ver` is still the asset's thumbnail version, so an in-flight worker cannot overwrite a newer thumbnail.
    pub(crate) fn set_thumb_done_at(&self, id: AssetId, ver: i64, ok: bool, dims: Option<(i64, i64)>, palette: Option<&[PaletteColor]>, look: Option<&Look>) -> DbResult<bool> {
        self.set_thumb_done_inner(id, Some(ver), ok, dims, palette, look)
    }

    fn set_look_inner(&self, id: AssetId, l: &Look, ver: Option<i64>) -> DbResult<()> {
        let (k, v) = (fingerprints::LOOK, fingerprints::version(fingerprints::LOOK));
        match ver {
            Some(tv) => self
                .conn
                .prepare_cached("INSERT INTO fingerprints(asset_id, kind, ver, src, size, key, data) SELECT id, ?, ?, thumb_ver, 0, ?, ? FROM assets WHERE id = ? AND thumb_ver = ? ON CONFLICT(asset_id, kind) DO UPDATE SET ver = excluded.ver, src = excluded.src, size = excluded.size, key = excluded.key, data = excluded.data")
                .map_err(e)?
                .execute(params![k, v, l.key(), l.data(), id, tv])
                .map_err(e)?,
            None => self
                .conn
                .prepare_cached("INSERT INTO fingerprints(asset_id, kind, ver, src, size, key, data) SELECT id, ?, ?, thumb_ver, 0, ?, ? FROM assets WHERE id = ? ON CONFLICT(asset_id, kind) DO UPDATE SET ver = excluded.ver, src = excluded.src, size = excluded.size, key = excluded.key, data = excluded.data")
                .map_err(e)?
                .execute(params![k, v, l.key(), l.data(), id])
                .map_err(e)?,
        };
        Ok(())
    }

    /// The look of the item's current thumbnail.
    pub fn set_look(&self, id: AssetId, l: &Look) -> DbResult<()> {
        self.set_look_inner(id, l, None)
    }

    /// A look made from the thumbnail of version `ver`, kept only while that is still the item's thumbnail.
    pub fn set_look_at(&self, id: AssetId, l: &Look, ver: i64) -> DbResult<()> {
        self.set_look_inner(id, l, Some(ver))
    }

    /// A print of a file, made from the file as it was at `mtime` and `size`.
    pub fn set_print(&self, id: AssetId, kind: i64, mtime: i64, size: i64, key: i64, data: &[u8]) -> DbResult<()> {
        self.conn
            .prepare_cached("INSERT INTO fingerprints(asset_id, kind, ver, src, size, key, data) VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT(asset_id, kind) DO UPDATE SET ver = excluded.ver, src = excluded.src, size = excluded.size, key = excluded.key, data = excluded.data")
            .map_err(e)?
            .execute(params![id, kind, fingerprints::version(kind), mtime, size, key, data])
            .map_err(e)?;
        Ok(())
    }

    pub fn set_meta_done(&self, id: AssetId) -> DbResult<()> {
        self.conn.execute("UPDATE assets SET meta_state = 1 WHERE id = ?", [id]).map_err(e)?;
        Ok(())
    }

    /// The thumbnail is left to a plugin's page (thumb_state 5), which the window runs for `page_jobs`.
    pub(crate) fn set_thumb_page(&self, id: AssetId, ver: i64) -> DbResult<bool> {
        let n = self.conn.execute("UPDATE assets SET thumb_state = 5 WHERE id = ? AND thumb_ver = ?", params![id, ver]).map_err(e)?;
        Ok(n > 0)
    }

    /// Items waiting for a plugin page's thumbnail: id, uid and extension, excluding `skip`.
    /// How many items wait for a plugin page's thumbnail, as `page_jobs` hands them out.
    pub fn page_jobs_left(&self) -> DbResult<i64> {
        self.conn.query_row("SELECT count(*) FROM assets WHERE thumb_state = 5 AND status = 0 AND deleted = 0 AND part_of IS NULL", [], |r| r.get(0)).map_err(e)
    }

    pub fn page_jobs(&self, limit: i64, skip: &[AssetId]) -> DbResult<Vec<(AssetId, String, String, i64)>> {
        if skip.is_empty() {
            let mut st = self.conn.prepare_cached("SELECT id, uid_text(uid), ext, thumb_ver FROM assets WHERE thumb_state = 5 AND status = 0 AND deleted = 0 AND part_of IS NULL ORDER BY added_at DESC LIMIT ?").map_err(e)?;
            let rows = st.query_map(params![limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(e)?;
            return rows.collect::<Result<Vec<_>, _>>().map_err(e);
        }
        let skip = &skip[..skip.len().min(500)];
        let sql = format!("SELECT id, uid_text(uid), ext, thumb_ver FROM assets WHERE thumb_state = 5 AND status = 0 AND deleted = 0 AND part_of IS NULL AND id NOT IN ({}) ORDER BY added_at DESC LIMIT ?", vec!["?"; skip.len()].join(", "));
        let mut p: Vec<rusqlite::types::Value> = skip.iter().map(|i| rusqlite::types::Value::Integer(*i)).collect();
        p.push(rusqlite::types::Value::Integer(limit));
        let mut st = self.conn.prepare(&sql).map_err(e)?;
        let rows = st.query_map(rusqlite::params_from_iter(p.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(e)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(e)
    }

    /// After plugins load: items waiting for a page that makes no thumbnails for them now, and failed ones of the extensions `paged` lists, go back in the queue.
    /// So do all of an extension a page makes thumbnails for since the last load, whose thumbnails came from elsewhere: the system's, before the plugin was there or had loaded.
    pub fn requeue_page_thumbs(&self, paged: &[String]) -> DbResult<usize> {
        let mut now: Vec<String> = paged.iter().map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
        now.sort();
        now.dedup();
        let prev_raw = self.meta_get("page_thumb_exts").unwrap_or_default();
        let before: Vec<String> = prev_raw.split(',').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
        let new: Vec<String> = now.iter().filter(|x| !before.contains(x)).cloned().collect();
        let mut clauses = Vec::new();
        let mut values: Vec<rusqlite::types::Value> = Vec::new();
        if now.is_empty() {
            clauses.push("thumb_state = 5".to_string());
        } else {
            let ph = vec!["?"; now.len()].join(", ");
            clauses.push(format!("(thumb_state = 5 AND ext NOT IN ({ph}))"));
            values.extend(now.iter().cloned().map(rusqlite::types::Value::Text));
            clauses.push(format!("(thumb_state = 2 AND ext IN ({ph}))"));
            values.extend(now.iter().cloned().map(rusqlite::types::Value::Text));
        }
        if !new.is_empty() {
            let ph = vec!["?"; new.len()].join(", ");
            clauses.push(format!("(thumb_state = 1 AND ext IN ({ph}))"));
            values.extend(new.iter().cloned().map(rusqlite::types::Value::Text));
        }
        let sql = format!("UPDATE assets SET thumb_ver = thumb_ver + (thumb_state = 1), thumb_state = 3 WHERE part_of IS NULL AND ({})", clauses.join(" OR "));
        let n = self.conn.execute(&sql, params_from_iter(values)).map_err(e)?;
        let joined = now.join(",");
        if joined != prev_raw {
            self.meta_set("page_thumb_exts", &joined)?;
        }
        Ok(n)
    }

    /// Retries previously failed thumbnails for formats that gained a built-in decoder since this library last opened.
    pub fn requeue_builtin_thumbs(&self, exts: &[&str]) -> DbResult<usize> {
        let mut now: Vec<String> = exts.iter().map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
        now.sort();
        now.dedup();
        let prev_raw = self.meta_get("builtin_thumb_exts").unwrap_or_default();
        let before: Vec<String> = prev_raw.split(',').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
        let new: Vec<String> = now.iter().filter(|x| !before.contains(x)).cloned().collect();
        let n = if new.is_empty() {
            0
        } else {
            let ph = vec!["?"; new.len()].join(", ");
            let sql = format!("UPDATE assets SET thumb_state = 3 WHERE part_of IS NULL AND thumb_state = 2 AND ext IN ({ph})");
            let values: Vec<rusqlite::types::Value> = new.into_iter().map(rusqlite::types::Value::Text).collect();
            self.conn.execute(&sql, params_from_iter(values)).map_err(e)?
        };
        let joined = now.join(",");
        if joined != prev_raw {
            self.meta_set("builtin_thumb_exts", &joined)?;
        }
        Ok(n)
    }

    /// The thumbnail waits for FFmpeg (thumb_state 4).
    pub fn set_thumb_waiting(&self, id: AssetId) -> DbResult<()> {
        self.conn.execute("UPDATE assets SET thumb_state = 4 WHERE id = ?", params![id]).map_err(e)?;
        Ok(())
    }

    /// Marks the thumbnail waiting for FFmpeg only while `ver` is still current.
    pub(crate) fn set_thumb_waiting_at(&self, id: AssetId, ver: i64) -> DbResult<bool> {
        let n = self.conn.execute("UPDATE assets SET thumb_state = 4 WHERE id = ? AND thumb_ver = ?", params![id, ver]).map_err(e)?;
        Ok(n > 0)
    }

    /// Thumbnails that waited for FFmpeg are made again, and the lengths and encodings of those files read.
    pub fn requeue_waiting_thumbs(&self) -> DbResult<usize> {
        self.conn.execute("UPDATE assets SET meta_state = 0 WHERE thumb_state = 4 AND kind IN ('video', 'audio') AND part_of IS NULL", []).map_err(e)?;
        self.conn.execute("UPDATE assets SET thumb_state = 0 WHERE thumb_state = 4 AND part_of IS NULL", []).map_err(e)
    }

    /// Answers whether the stored duration changed.
    pub fn set_duration(&self, id: AssetId, duration: f64) -> DbResult<bool> {
        let n = self.conn.prepare_cached("UPDATE assets SET duration = ?1 WHERE id = ?2 AND duration IS NOT ?1").map_err(e)?.execute(params![duration, id]).map_err(e)?;
        Ok(n > 0)
    }

    /// Answers whether the stored dimensions changed.
    pub fn set_dims(&self, id: AssetId, w: i64, h: i64) -> DbResult<bool> {
        let n = self
            .conn
            .prepare_cached("UPDATE assets SET width = ?1, height = ?2, aspect = ?3 WHERE id = ?4 AND (width IS NOT ?1 OR height IS NOT ?2 OR aspect IS NOT ?3)")
            .map_err(e)?
            .execute(params![w, h, aspect_of(Some(w), Some(h)), id])
            .map_err(e)?;
        Ok(n > 0)
    }

    pub fn fill_quick_hash(&self, id: AssetId, hash: &str) -> DbResult<()> {
        self.conn.prepare_cached("UPDATE assets SET quick_hash = ? WHERE id = ? AND quick_hash IS NULL").map_err(e)?.execute(params![hash, id]).map_err(e)?;
        Ok(())
    }

    pub fn set_content_hash(&self, id: AssetId, hash: &str) -> DbResult<()> {
        self.conn.execute("UPDATE assets SET content_hash = ? WHERE id = ?", params![hash, id]).map_err(e)?;
        Ok(())
    }

    /// A hash worked out away from the writer, kept only while the item's file is still the one that was read.
    pub fn set_content_hash_if(&self, id: AssetId, hash: &str, size: i64, mtime: Option<i64>) -> DbResult<()> {
        self.conn.prepare_cached("UPDATE assets SET content_hash = ? WHERE id = ? AND size = ? AND mtime IS ?").map_err(e)?.execute(params![hash, id, size, mtime]).map_err(e)?;
        Ok(())
    }

    /// As `set_content_hash_if`, for the quick hash.
    pub fn set_quick_hash_if(&self, id: AssetId, hash: &str, size: i64, mtime: Option<i64>) -> DbResult<()> {
        self.conn.prepare_cached("UPDATE assets SET quick_hash = ? WHERE id = ? AND size = ? AND mtime IS ?").map_err(e)?.execute(params![hash, id, size, mtime]).map_err(e)?;
        Ok(())
    }

    /// Next batch of assets that need thumbnails (new or invalidated).
    /// Items waiting for a thumbnail, newest first, but those in `skip_roots`.
    pub fn pending_thumbs(&self, limit: usize, exclude: &HashSet<AssetId>, skip_roots: &[i64]) -> DbResult<Vec<AssetId>> {
        let sql = format!("SELECT id FROM assets WHERE thumb_state IN (0, 3) AND status = 0 AND deleted = 0 AND part_of IS NULL{} ORDER BY added_at DESC LIMIT ?", not_in_roots(skip_roots));
        let mut st = self.conn.prepare_cached(&sql).map_err(e)?;
        let rows = st.query_map([(limit + exclude.len()) as i64], |r| r.get::<_, i64>(0)).map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).filter(|id| !exclude.contains(id)).take(limit).collect())
    }

    /// Videos with a thumbnail that isn't known to be their first frame or not, newest first: those of earlier versions and those that came with a thumbnail.
    pub fn openings_unknown(&self, limit: usize, exclude: &HashSet<AssetId>, skip_roots: &[i64]) -> DbResult<Vec<AssetId>> {
        let sql = format!("SELECT id FROM assets WHERE kind = 'video' AND thumb_state = 1 AND opening_ver IS NULL AND status = 0 AND deleted = 0 AND part_of IS NULL{} ORDER BY added_at DESC LIMIT ?", not_in_roots(skip_roots));
        let mut st = self.conn.prepare_cached(&sql).map_err(e)?;
        let rows = st.query_map([(limit + exclude.len()) as i64], |r| r.get::<_, i64>(0)).map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).filter(|id| !exclude.contains(id)).take(limit).collect())
    }

    /// Whether version `ver` of a video's thumbnail is its first frame.
    pub fn set_opening(&self, id: AssetId, ver: i64, opening: bool) -> DbResult<()> {
        self.conn.prepare_cached("UPDATE assets SET opening_ver = ? WHERE id = ? AND kind = 'video'").map_err(e)?.execute(params![if opening { ver } else { -1 }, id]).map_err(e)?;
        Ok(())
    }

    /// Which of `ids` are videos whose thumbnail is their first frame.
    pub fn opening_thumbs(&self, ids: &[AssetId]) -> DbResult<HashSet<AssetId>> {
        let mut out = HashSet::new();
        for chunk in ids.chunks(500) {
            let ph = vec!["?"; chunk.len()].join(",");
            let mut st = self.conn.prepare(&format!("SELECT id FROM assets WHERE id IN ({ph}) AND opening_ver = thumb_ver AND thumb_state = 1")).map_err(e)?;
            let rows = st.query_map(params_from_iter(chunk.iter()), |r| r.get::<_, i64>(0)).map_err(e)?;
            out.extend(rows.filter_map(|r| r.ok()));
        }
        Ok(out)
    }

    fn row_to_asset(&self, r: &rusqlite::Row) -> rusqlite::Result<Asset> {
        let root_path: String = r.get(27)?;
        let rel: String = r.get(3)?;
        let (uid, ext): (String, String) = (r.get(1)?, r.get(5)?);
        let palette = crate::core::db::palette_from_value(r.get_ref(20)?);
        Ok(Asset {
            id: r.get(0)?,
            root_id: r.get(2)?,
            abs_path: self.file_at(&root_path, &rel, &uid, &ext).to_string_lossy().to_string(),
            uid,
            rel_path: rel,
            name: r.get(4)?,
            ext,
            mime: r.get(6)?,
            kind: AssetKind::parse(&r.get::<_, String>(7)?),
            size: r.get(8)?,
            width: r.get(9)?,
            height: r.get(10)?,
            aspect: r.get::<_, f64>(11)? as f32,
            duration: r.get(12)?,
            ctime: r.get(13)?,
            mtime: r.get(14)?,
            added_at: r.get(15)?,
            modified_at: r.get(16)?,
            rating: r.get(17)?,
            favorite: r.get::<_, i64>(31)? != 0,
            explicit: r.get::<_, i64>(32)? != 0,
            annotation: r.get(18)?,
            source_url: r.get(19)?,
            palette,
            quick_hash: r.get(21)?,
            content_hash: r.get(22)?,
            status: Availability::from_i64(r.get(23)?),
            deleted: r.get::<_, i64>(24)? != 0,
            thumb_state: r.get(25)?,
            thumb_ver: r.get(26)?,
            part_of: r.get(28)?,
            part_role: r.get(29)?,
            parts: r.get(30)?,
        })
    }

    pub fn asset(&self, id: AssetId) -> DbResult<Option<Asset>> {
        self.conn
            .query_row(
                &format!("SELECT {ASSET_COLS} FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id = ?"),
                [id],
                |r| self.row_to_asset(r),
            )
            .optional()
            .map_err(e)
    }

    pub fn assets(&self, ids: &[AssetId]) -> DbResult<Vec<Asset>> {
        let mut out = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            let ph = vec!["?"; chunk.len()].join(",");
            let mut st = self
                .conn
                .prepare(&format!("SELECT {ASSET_COLS} FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id IN ({ph})"))
                .map_err(e)?;
            let rows = st.query_map(params_from_iter(chunk.iter()), |r| self.row_to_asset(r)).map_err(e)?;
            out.extend(rows.filter_map(|r| r.ok()));
        }
        Ok(out)
    }

    pub fn abs_path(&self, id: AssetId) -> Option<PathBuf> {
        let mut st = self.conn.prepare_cached("SELECT r.path, a.rel_path, uid_text(a.uid), a.ext FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id = ?").ok()?;
        st.query_row([id], |r| Ok(self.file_at(&r.get::<_, String>(0)?, &r.get::<_, String>(1)?, &r.get::<_, String>(2)?, &r.get::<_, String>(3)?))).optional().ok().flatten()
    }

    /// Lightweight 6-column source lookup for media serving (avoids reading all columns and decoding palette BLOBs).
    pub(crate) fn asset_source(&self, id: AssetId) -> DbResult<Option<(PathBuf, String, AssetKind, String, i64)>> {
        let mut st = self.conn.prepare_cached("SELECT r.path, a.rel_path, a.ext, a.kind, uid_text(a.uid), a.thumb_ver FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id = ?").map_err(e)?;
        st.query_row([id], |r| {
            let ext: String = r.get(2)?;
            let kind = AssetKind::parse(&r.get::<_, String>(3)?);
            let uid: String = r.get(4)?;
            let abs = self.file_at(&r.get::<_, String>(0)?, &r.get::<_, String>(1)?, &uid, &ext);
            let ver: i64 = r.get(5)?;
            Ok((abs, ext, kind, uid, ver))
        })
        .optional()
        .map_err(e)
    }

    /// Batched absolute paths for `ids` in chunks of 500.
    pub fn abs_paths(&self, ids: &[AssetId]) -> HashMap<AssetId, PathBuf> {
        let mut out = HashMap::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            let ph = vec!["?"; chunk.len()].join(",");
            let Ok(mut st) = self.conn.prepare(&format!("SELECT a.id, r.path, a.rel_path, uid_text(a.uid), a.ext FROM assets a JOIN roots r ON r.id = a.root_id WHERE a.id IN ({ph})")) else { continue };
            let Ok(rows) = st.query_map(params_from_iter(chunk.iter()), |r| Ok((r.get::<_, AssetId>(0)?, self.file_at(&r.get::<_, String>(1)?, &r.get::<_, String>(2)?, &r.get::<_, String>(3)?, &r.get::<_, String>(4)?)))) else { continue };
            for (id, p) in rows.filter_map(|r| r.ok()) {
                out.insert(id, p);
            }
        }
        out
    }

    /// Lightweight summary rows for the given item ids.
    pub fn item_summaries(&self, ids: &[AssetId]) -> DbResult<Vec<ItemSummary>> {
        let mut out = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            let ph = vec!["?"; chunk.len()].join(",");
            let mut st = self
                .conn
                .prepare(&format!(
                    "SELECT a.id, uid_text(a.uid), a.name, a.ext, a.kind, a.width, a.height, a.aspect, a.size,
                            a.rating, a.status, a.thumb_state, a.thumb_ver, a.mtime, COALESCE(a.animated, 0),
                            (SELECT group_concat(t.name, ', ') FROM (SELECT t.name FROM asset_tags x JOIN tags t ON t.id = x.tag_id
                               WHERE x.asset_id = a.id LIMIT 4) t),
                            COALESCE(a.rotation, 0), access_now(r.path, r.access) = 'read_only', r.kind = 'managed', access_now(r.path, r.access) = 'organize', substr(COALESCE(a.annotation, ''), 1, 200),
                            (SELECT count(*) FROM assets m WHERE m.part_of = a.id), (SELECT m.part_role FROM assets m WHERE m.part_of = a.id ORDER BY CASE m.part_role WHEN 'motion' THEN 0 WHEN 'raw' THEN 1 WHEN 'jpeg' THEN 1 ELSE 2 END, m.id LIMIT 1), a.solo,
                            (SELECT m.id FROM assets m WHERE m.part_of = a.id AND m.part_role = 'motion' AND m.status = 0 ORDER BY m.id LIMIT 1),
                            (SELECT m.id FROM assets m WHERE m.part_of = a.id AND m.part_role IN ('raw', 'jpeg') AND m.status = 0 ORDER BY m.id LIMIT 1),
                            a.favorite, a.explicit, CASE WHEN a.kind = 'link' THEN a.source_url ELSE '' END
                     FROM assets a LEFT JOIN roots r ON r.id = a.root_id WHERE a.id IN ({ph})"
                ))
                .map_err(e)?;
            let rows = st
                .query_map(params_from_iter(chunk.iter()), |r| {
                    let kind = AssetKind::parse(&r.get::<_, String>(4)?);
                    let youtube = if kind == AssetKind::Link {
                        let url: String = r.get(28)?;
                        crate::core::thumbs::links::youtube_id(&url)
                    } else {
                        None
                    };
                    Ok(ItemSummary {
                        id: r.get(0)?,
                        uid: r.get(1)?,
                        title: r.get(2)?,
                        ext: r.get(3)?,
                        kind,
                        width: r.get(5)?,
                        height: r.get(6)?,
                        aspect: r.get::<_, f64>(7)? as f32,
                        size: r.get(8)?,
                        rating: r.get(9)?,
                        favorite: r.get::<_, i64>(26)? != 0,
                        explicit: r.get::<_, i64>(27)? != 0,
                        status: Availability::from_i64(r.get(10)?),
                        thumb_state: r.get(11)?,
                        thumb_ver: r.get(12)?,
                        mtime: r.get(13)?,
                        animated: r.get::<_, i64>(14)? != 0,
                        tags_preview: r.get::<_, Option<String>>(15)?.unwrap_or_default(),
                        rotation: r.get(16)?,
                        read_only: r.get::<_, Option<bool>>(17)?.unwrap_or(false),
                        managed: r.get::<_, Option<bool>>(18)?.unwrap_or(false),
                        organize: r.get::<_, Option<bool>>(19)?.unwrap_or(false),
                        note: r.get(20)?,
                        parts: r.get(21)?,
                        part_role: r.get(22)?,
                        solo: r.get::<_, i64>(23)? != 0,
                        motion: r.get(24)?,
                        pair: r.get(25)?,
                        youtube,
                        custom_thumb: false,
                        opening: false,
                    })
                })
                .map_err(e)?;
            out.extend(rows.filter_map(|r| r.ok()));
        }
        Ok(out)
    }

    /// The palettes of those of `ids` that have one.
    pub fn palettes_of(&self, ids: &[AssetId]) -> DbResult<HashMap<AssetId, Vec<PaletteColor>>> {
        let mut out = HashMap::new();
        for chunk in ids.chunks(500) {
            let ph = vec!["?"; chunk.len()].join(",");
            let mut st = self.conn.prepare(&format!("SELECT id, palette FROM assets WHERE id IN ({ph}) AND palette IS NOT NULL AND length(palette) > 0")).map_err(e)?;
            let rows = st.query_map(params_from_iter(chunk.iter()), |r| Ok((r.get::<_, AssetId>(0)?, crate::core::db::palette_from_value(r.get_ref(1)?)))).map_err(e)?;
            for (id, p) in rows.filter_map(|r| r.ok()) {
                if !p.is_empty() {
                    out.insert(id, p);
                }
            }
        }
        Ok(out)
    }

    /// Per-result card field layout byte: bit 0 is set when `tags` is active and present; bits 1..7 hold the count of active non-tag card fields present on the item (capped at 127).
    pub fn card_field_counts(&self, rows: &[(AssetId, f32)], keys: &[String], cat: &FieldCatalog) -> DbResult<Vec<u8>> {
        let mut out = vec![0u8; rows.len()];
        if rows.is_empty() || keys.is_empty() {
            return Ok(out);
        }
        let mut seen: HashSet<&str> = HashSet::new();
        let mut always = 0u8;
        let mut asset_exprs: Vec<&'static str> = Vec::new();
        let mut sets: Vec<HashSet<AssetId>> = Vec::new();
        let mut chip_sets: Vec<HashSet<AssetId>> = Vec::new();
        // a few items are looked up by themselves, not through the whole library
        const FEW: usize = 2000;
        let few: Vec<String> = if rows.len() <= FEW { rows.chunks(500).map(|c| c.iter().map(|(id, _)| id.to_string()).collect::<Vec<_>>().join(",")).collect() } else { vec![] };
        // `sql` ends in its conditions; `col` is the item's id in it
        let query_ids = |sql: &str, col: &str| -> DbResult<HashSet<AssetId>> {
            let mut out = HashSet::new();
            if few.is_empty() {
                let mut st = self.conn.prepare_cached(sql).map_err(e)?;
                let ids = st.query_map([], |r| r.get::<_, AssetId>(0)).map_err(e)?;
                out.extend(ids.filter_map(|r| r.ok()));
            }
            for list in &few {
                let mut st = self.conn.prepare(&format!("{sql} AND {col} IN ({list})")).map_err(e)?;
                let ids = st.query_map([], |r| r.get::<_, AssetId>(0)).map_err(e)?;
                out.extend(ids.filter_map(|r| r.ok()));
            }
            Ok(out)
        };
        for raw in keys {
            let key = raw.as_str();
            if !seen.insert(key) {
                continue;
            }
            match key {
                "tags" => chip_sets.push(query_ids("SELECT DISTINCT asset_id FROM asset_tags WHERE true", "asset_id")?),
                "size" | "added" | "kind" | "path" => always = always.saturating_add(1),
                "note" => asset_exprs.push("(annotation <> '')"),
                "dimensions" => asset_exprs.push("(COALESCE(width, 0) > 0 AND COALESCE(height, 0) > 0 AND kind IN ('image', 'video'))"),
                "rating" => asset_exprs.push("(rating > 0)"),
                "ext" => asset_exprs.push("(ext <> '')"),
                "modified" => asset_exprs.push("(mtime IS NOT NULL AND mtime <> 0)"),
                "created" => asset_exprs.push("(ctime IS NOT NULL AND ctime <> 0)"),
                "duration" => asset_exprs.push("(duration IS NOT NULL AND duration > 0)"),
                "colors" => asset_exprs.push("(palette IS NOT NULL AND length(palette) > 0)"),
                "folders" => sets.push(query_ids("SELECT DISTINCT asset_id FROM asset_folders WHERE true", "asset_id")?),
                "url" => asset_exprs.push("(source_url <> '')"),
                _ => {
                    if let Some(fk) = key.strip_prefix("field:") {
                        if let Some(f) = cat.by_key.get(&fk.to_lowercase()) {
                            let paired_hidden = f.pair.as_deref().is_some_and(|pk| pk != f.key && cat.by_key.get(&pk.to_lowercase()).is_some_and(|g| g.visible && g.indexed));
                            if f.visible && f.indexed && f.ftype != FieldType::Json && !paired_hidden {
                                let ids = query_ids(&format!("SELECT DISTINCT asset_id FROM field_values WHERE field_id = {} AND ((text_value IS NOT NULL AND text_value <> '') OR num_value IS NOT NULL)", f.id), "asset_id")?;
                                if f.ftype == FieldType::MultiSelect {
                                    chip_sets.push(ids);
                                } else {
                                    sets.push(ids);
                                }
                            }
                        }
                    }
                }
            }
        }
        // Compute all active built-in `assets` card fields in one scan instead of one full scan + HashSet per field.
        let mut asset_counts: HashMap<AssetId, u8> = HashMap::new();
        if !asset_exprs.is_empty() {
            let sum_expr = asset_exprs.join(" + ");
            let any_expr = asset_exprs.join(" OR ");
            if few.is_empty() {
                let mut st = self.conn.prepare_cached(&format!("SELECT id, ({sum_expr}) FROM assets WHERE {any_expr}")).map_err(e)?;
                let iter = st.query_map([], |r| Ok((r.get::<_, AssetId>(0)?, r.get::<_, i64>(1)? as u8))).map_err(e)?;
                for (id, n) in iter.flatten() {
                    asset_counts.insert(id, n);
                }
            } else {
                for list in &few {
                    let mut st = self.conn.prepare(&format!("SELECT id, ({sum_expr}) FROM assets WHERE ({any_expr}) AND id IN ({list})")).map_err(e)?;
                    let iter = st.query_map([], |r| Ok((r.get::<_, AssetId>(0)?, r.get::<_, i64>(1)? as u8))).map_err(e)?;
                    for (id, n) in iter.flatten() {
                        asset_counts.insert(id, n);
                    }
                }
            }
        }
        for (i, (id, _)) in rows.iter().enumerate() {
            let mut count = always.saturating_add(asset_counts.get(id).copied().unwrap_or(0));
            for s in &sets {
                if s.contains(id) {
                    count = count.saturating_add(1);
                }
            }
            let mut chips = 0u8;
            for s in &chip_sets {
                if s.contains(id) {
                    chips = chips.saturating_add(1);
                }
            }
            out[i] = (count.min(31) << 3) | chips.min(7);
        }
        Ok(out)
    }

    pub fn counts(&self) -> DbResult<Counts> {
        let q = |sql: &str| -> i64 { self.conn.query_row(sql, [], |r| r.get(0)).unwrap_or(0) };
        let (all, favorites, missing, recent, size, uncategorized, untagged) = self
            .conn
            .query_row(
                &format!(
                    "SELECT \
                        COALESCE(SUM(CASE WHEN {ITEMS} THEN 1 ELSE 0 END), 0), \
                        COALESCE(SUM(CASE WHEN {ITEMS} AND a.favorite = 1 THEN 1 ELSE 0 END), 0), \
                        COALESCE(SUM(CASE WHEN {ITEMS} AND a.status > 0 THEN 1 ELSE 0 END), 0), \
                        COALESCE(SUM(CASE WHEN {ITEMS} AND a.last_used IS NOT NULL THEN 1 ELSE 0 END), 0), \
                        COALESCE(SUM(a.size), 0), \
                        COALESCE(SUM(CASE WHEN {ITEMS} AND {UNCATEGORIZED} THEN 1 ELSE 0 END), 0), \
                        COALESCE(SUM(CASE WHEN {ITEMS} AND NOT EXISTS (SELECT 1 FROM asset_tags t WHERE t.asset_id = a.id) THEN 1 ELSE 0 END), 0) \
                     FROM assets a WHERE a.deleted = 0"
                ),
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )
            .unwrap_or((0, 0, 0, 0, 0, 0, 0));
        Ok(Counts {
            all,
            favorites,
            uncategorized,
            untagged,
            trash: q(&format!("SELECT count(*) FROM (SELECT id FROM assets a WHERE {ITEMS} AND a.deleted = 1 UNION SELECT a.id FROM trashed_entries te JOIN assets a ON a.id = te.asset_id WHERE {ITEMS})")),
            missing,
            recent,
            tags: q("SELECT count(*) FROM tags"),
            size,
        })
    }
}
