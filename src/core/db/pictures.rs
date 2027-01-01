//! Thumbnails and covers by what their rows say: which picture was chosen, and which an earlier version of Curio wrote since, that knows nothing of these columns.

use std::path::{Path, PathBuf};
use rusqlite::{params, OptionalExtension};
use crate::core::db::search::not_in_roots;
use crate::core::db::{e, Db, DbResult};
use crate::core::library::paths::LibraryPaths;
use crate::core::model::AssetId;
use crate::core::thumbs;
use std::collections::{HashMap, HashSet};

/// The items whose thumbnail nobody has looked at yet: an earlier version wrote it, or it came without a word about it (`library::thumbnailing`). The words of the index `idx_assets_unsettled`.
pub(crate) const UNSETTLED: &str = "thumb_state = 1 AND settled_ver IS NOT thumb_ver";

/// By how much of itself a thumbnail's shape differs from its file's when it shows something else, more than sizes rounded to whole pixels do.
const OTHER_SHAPE: f64 = 0.02;

/// What an item's thumbnail is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The person's choice, or one that came with a download.
    Chosen,
    /// Drawn from the file; for a video, whether it is the frame the player opens with.
    Made { opening: bool },
    Unknown,
}

/// A file that goes with what the open transaction changes.
pub(super) enum Beside {
    /// Written for it, so it goes again when that comes to nothing.
    Made(PathBuf),
    /// Of no more use once it is committed.
    Over(PathBuf),
}

impl Db {
    /// Writes a file that goes with what the open transaction changes, under a name nothing else has: when that comes to nothing it goes again, and `over`, the files it takes the place of, stay until it is committed.
    fn write_beside(&self, dest: PathBuf, bytes: &[u8], over: Vec<PathBuf>) -> DbResult<()> {
        thumbs::write_bytes(bytes, &dest)?;
        self.beside.borrow_mut().push(Beside::Made(dest));
        self.let_go(over);
        Ok(())
    }

    /// These files are of no more use once the open transaction is committed.
    fn let_go(&self, files: Vec<PathBuf>) {
        self.beside.borrow_mut().extend(files.into_iter().map(Beside::Over));
    }

    /// Before a transaction, or a savepoint begun when there were `from` files beside it, is taken back: what was written for it goes while the database is still locked, as the next edit may use the same names.
    pub(super) fn undo_beside(&self, from: usize) {
        for file in self.beside.borrow_mut().drain(from..) {
            if let Beside::Made(p) = file {
                let _ = std::fs::remove_file(p);
            }
        }
    }

    /// Once everything is committed.
    pub(super) fn done_beside(&self) {
        let files = std::mem::take(&mut *self.beside.borrow_mut());
        for (n, file) in files.iter().enumerate() {
            let Beside::Over(p) = file else { continue };
            if !files[n..].iter().any(|later| matches!(later, Beside::Made(made) if made == p)) {
                let _ = std::fs::remove_file(p);
            }
        }
    }

    /// Writes version `ver` of the thumbnail of an item, or of a folder's cover, in place of those before it.
    pub(crate) fn write_thumb(&self, paths: &LibraryPaths, uid: &str, ver: i64, bytes: &[u8]) -> DbResult<()> {
        let dest = thumbs::thumb_path_of(&paths.thumbs, uid, ver, bytes);
        let older = thumbs::versions(&paths.thumbs, uid).into_iter().filter(|(v, p)| v.is_some_and(|v| v <= ver) && *p != dest).map(|(_, p)| p).collect();
        self.write_beside(dest, bytes, older)
    }

    /// Keeps `bytes` as the picture chosen for an item or a folder, whose thumbnail gets version `ver` with it.
    pub(crate) fn write_artwork(&self, paths: &LibraryPaths, uid: &str, ver: i64, bytes: &[u8]) -> DbResult<()> {
        let dest = thumbs::artwork_path(&paths.artwork, uid, ver);
        let over = thumbs::versions(&paths.artwork, uid).into_iter().map(|(_, p)| p).filter(|p| *p != dest).collect();
        self.write_beside(dest, bytes, over)
    }

    /// Makes `bytes` the picture chosen for an item and its thumbnail. Answers its version.
    pub(crate) fn choose_picture(&self, paths: &LibraryPaths, id: AssetId, bytes: &[u8]) -> DbResult<i64> {
        let (uid, ver, _) = self.next_thumb_version(id)?;
        self.keep_shown(paths, id, &uid, ver, bytes)?;
        self.write_thumb(paths, &uid, ver, bytes)?;
        Ok(ver)
    }

    /// Notes that `bytes`, which are version `ver` of an item's thumbnail, were chosen for it.
    pub(crate) fn keep_shown(&self, paths: &LibraryPaths, id: AssetId, uid: &str, ver: i64, bytes: &[u8]) -> DbResult<()> {
        self.write_artwork(paths, uid, ver, bytes)?;
        self.conn.prepare_cached("UPDATE assets SET artwork_ver = ? WHERE id = ?").map_err(e)?.execute(params![ver, id]).map_err(e)?;
        self.set_cover_aspect(id, thumbs::aspect_of_bytes(bytes))
    }

    /// Lets go of the picture chosen for an item.
    pub(crate) fn drop_picture(&self, paths: &LibraryPaths, id: AssetId, uid: &str) -> DbResult<()> {
        self.conn.prepare_cached("UPDATE assets SET artwork_ver = 0, cover_aspect = NULL WHERE id = ?").map_err(e)?.execute([id]).map_err(e)?;
        self.let_go(thumbs::versions(&paths.artwork, uid).into_iter().map(|(_, p)| p).collect());
        Ok(())
    }

    /// Notes the shape of the cover an image or video shows, which its card takes, or that it shows its own picture. Other kinds have no shape but their cover's, in `aspect`.
    pub(crate) fn set_cover_aspect(&self, id: AssetId, aspect: Option<f64>) -> DbResult<()> {
        self.conn.prepare_cached("UPDATE assets SET cover_aspect = CASE WHEN kind IN ('image', 'video') THEN ? END WHERE id = ?").map_err(e)?.execute(params![aspect, id]).map_err(e)?;
        Ok(())
    }

    /// Notes the shape of a thumbnail that may be a cover: one shaped as the image or video itself counts as its own picture.
    pub(crate) fn note_thumb_aspect(&self, id: AssetId, aspect: f64) -> DbResult<()> {
        let own: f64 = self.conn.query_row("SELECT aspect FROM assets WHERE id = ?", [id], |r| r.get(0)).map_err(e)?;
        self.set_cover_aspect(id, Some(aspect).filter(|a| (a / own.max(0.001) - 1.0).abs() > OTHER_SHAPE))
    }

    /// Images and videos that may show a cover: id, uid, version and whether it was chosen for certain.
    pub(crate) fn maybe_covered(&self) -> DbResult<Vec<(AssetId, String, i64, bool)>> {
        let sql = "SELECT id, uid_text(uid), thumb_ver, ifnull(artwork_ver, 0) > 0 FROM assets
                   WHERE thumb_state = 1 AND cover_aspect IS NULL AND (kind = 'image' AND thumb_ver > 0 AND artwork_ver IS NOT 0 OR kind = 'video' AND (artwork_ver > 0 OR opening_ver IS NOT thumb_ver))";
        let mut st = self.conn.prepare(sql).map_err(e)?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    /// The picture kept as chosen for the item, or folder, `uid`.
    pub fn artwork_of(&self, artwork: &Path, uid: &str) -> Option<PathBuf> {
        let ver = |sql: &str| self.conn.prepare_cached(sql).and_then(|mut st| st.query_row([uid], |r| r.get::<_, Option<i64>>(0)).optional());
        match ver("SELECT artwork_ver FROM assets WHERE uid = uid_bytes(?)") {
            Ok(None) => ver("SELECT cover_ver FROM folders WHERE uid = uid_bytes(?) AND cover_ver > 0").ok().flatten().and_then(|v| thumbs::artwork(artwork, uid, v)),
            // the copy of a network library from an earlier version doesn't say
            v => thumbs::artwork(artwork, uid, v.ok().flatten().flatten()),
        }
    }

    /// Where version `ver` of a thumbnail or cover is now: in the cache, or the picture chosen when the cache let go of that.
    pub fn thumb_file(&self, cache: &Path, artwork: &Path, uid: &str, ver: i64) -> PathBuf {
        thumbs::thumb_here(cache, uid, ver).or_else(|| self.artwork_of(artwork, uid)).unwrap_or_else(|| thumbs::thumb_path(cache, uid, ver))
    }

    /// An item's thumbnail with where it is from. The picture the cache shows counts for more than the one kept as chosen when an earlier version wrote it after that, as it knew only the cache.
    pub fn picture_of(&self, paths: &LibraryPaths, id: AssetId) -> DbResult<Option<(PathBuf, Origin)>> {
        let sql = "SELECT uid_text(uid), thumb_ver, thumb_state = 1, settled_ver IS thumb_ver, opening_ver IS thumb_ver FROM assets WHERE id = ?";
        let row: Option<(String, i64, bool, bool, bool)> = self.conn.prepare_cached(sql).map_err(e)?.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).optional().map_err(e)?;
        let Some((uid, ver, made, settled, opening)) = row else { return Ok(None) };
        let shown = thumbs::thumb_here(&paths.thumbs, &uid, ver).filter(|_| made);
        Ok(match (self.artwork_of(&paths.artwork, &uid), shown) {
            (Some(_), Some(shown)) if !settled => Some((shown, Origin::Chosen)),
            (Some(kept), _) => Some((kept, Origin::Chosen)),
            (None, Some(shown)) => Some((shown, if settled { Origin::Made { opening } } else { Origin::Unknown })),
            (None, None) => None,
        })
    }

    /// The picture chosen for an item, as far as is known.
    pub fn chosen_picture(&self, paths: &LibraryPaths, id: AssetId) -> DbResult<Option<PathBuf>> {
        Ok(self.picture_of(paths, id)?.filter(|(_, from)| *from == Origin::Chosen).map(|(p, _)| p))
    }

    /// Items whose thumbnail nobody has looked at yet, newest first; without `videos`, those that aren't any.
    pub fn unsettled(&self, limit: usize, exclude: &HashSet<AssetId>, skip_roots: &[i64], videos: bool) -> DbResult<Vec<AssetId>> {
        let sql = format!("SELECT id FROM assets WHERE {UNSETTLED} AND status = 0 AND deleted = 0{}{} ORDER BY added_at DESC LIMIT ?", if videos { "" } else { " AND kind <> 'video'" }, not_in_roots(skip_roots));
        let mut st = self.conn.prepare_cached(&sql).map_err(e)?;
        let rows = st.query_map([(limit + exclude.len()) as i64], |r| r.get::<_, i64>(0)).map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).filter(|id| !exclude.contains(id)).take(limit).collect())
    }

    /// The thumbnails of those items, which are the only place an earlier version keeps a choice in.
    pub fn unsettled_thumbs(&self, cache: &Path) -> DbResult<HashSet<PathBuf>> {
        let mut st = self.conn.prepare(&format!("SELECT uid_text(uid), thumb_ver FROM assets WHERE {UNSETTLED}")).map_err(e)?;
        let rows = st.query_map([], |r| Ok(thumbs::thumb_here(cache, &r.get::<_, String>(0)?, r.get(1)?))).map_err(e)?;
        rows.filter_map(Result::transpose).collect::<Result<_, _>>().map_err(e)
    }

    /// Notes what an item's thumbnail is, now that somebody looked or it was made here: for a video, whether it is its first frame.
    pub fn settle_thumb(&self, id: AssetId, opening: bool) -> DbResult<()> {
        self.conn.prepare_cached("UPDATE assets SET settled_ver = thumb_ver, opening_ver = CASE WHEN ? AND kind = 'video' THEN thumb_ver END WHERE id = ?").map_err(e)?.execute(params![opening, id]).map_err(e)?;
        Ok(())
    }

    /// An item's thumbnail came without a word about where it is from.
    pub fn unsettle_thumb(&self, id: AssetId) -> DbResult<()> {
        self.conn.prepare_cached("UPDATE assets SET settled_ver = NULL WHERE id = ?").map_err(e)?.execute([id]).map_err(e)?;
        Ok(())
    }

    /// Which of `ids` are videos whose thumbnail is their first frame.
    pub fn opening_thumbs(&self, ids: &[AssetId]) -> DbResult<HashSet<AssetId>> {
        let mut out = HashSet::new();
        for chunk in ids.chunks(500) {
            let ph = vec!["?"; chunk.len()].join(",");
            let mut st = self.conn.prepare(&format!("SELECT id FROM assets WHERE id IN ({ph}) AND opening_ver = thumb_ver AND thumb_state = 1")).map_err(e)?;
            let rows = st.query_map(rusqlite::params_from_iter(chunk.iter()), |r| r.get::<_, i64>(0)).map_err(e)?;
            out.extend(rows.filter_map(|r| r.ok()));
        }
        Ok(out)
    }

    /// The version of the picture kept for each item and folder, by the name its files go by (`thumbs::cache_key`): 0 for none, null where only an earlier version could say.
    pub fn artwork_versions(&self) -> DbResult<HashMap<String, Option<i64>>> {
        let mut st = self.conn.prepare("SELECT uid_text(uid), artwork_ver FROM assets UNION ALL SELECT uid_text(uid), max(cover_ver, 0) FROM folders").map_err(e)?;
        let rows = st.query_map([], |r| Ok((thumbs::cache_key(&r.get::<_, String>(0)?).into_owned(), r.get(1)?))).map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }
}
