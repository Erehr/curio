//! An item on its way between libraries that don't share a disk: what travels between libraries of one computer (`transfer`), whose paths mean nothing elsewhere, with what each of its files has to be on arrival. It comes as an upload (`uploads`) whose bytes are those files one after another.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::core::db::{fold_path, Db, DbResult};
use crate::core::export::transfer_json;
use crate::core::import::transfer::{build_items, copy_item, disagrees, homeless, item_folders, keep_views, look_of_part, part_disagrees, paths_below, trees, Comes, FolderMap, Kept, TransferFolder, TransferItem};
use crate::core::import::{apply_transferred_thumb, fill_incoming, is_number, load_transferred_thumb, origins};
use crate::core::library::paths::LibraryPaths;
use crate::core::model::AssetId;
use crate::core::said::Said;
use crate::core::store::{self, SuffixStyle};
use crate::core::system::filesystem;

/// What a file is, wherever it lies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Content {
    pub size: u64,
    /// BLAKE3, in hex.
    pub hash: String,
    /// When it was last changed, in milliseconds.
    pub modified: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Parcel {
    /// What the item was as it was packed (`Db::stamp`).
    pub stamp: String,
    /// Its paths are empty.
    pub item: TransferItem,
    /// Its file, those grouped into it in their order, its thumbnail when it has one, and the pictures chosen for those grouped into it.
    pub files: Vec<Content>,
    /// When the first of these, which are the item's own, last changed as they were read (`filesystem::change_time`).
    #[serde(default)]
    pub changed: Vec<i64>,
}

/// What another library knows an item by before it is sent.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Listed {
    pub uid: String,
    pub name: String,
    /// With the files grouped into it.
    pub size: u64,
}

/// A folder to be transferred, without its cover.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ListedFolder {
    pub uid: String,
    pub stamp: String,
    pub cover: bool,
    #[serde(flatten)]
    pub folder: TransferFolder,
}

/// The files of a packed item, in the order of `Parcel::files`.
pub fn files_of(item: &TransferItem) -> Vec<PathBuf> {
    let picture = |meta: &serde_json::Value| meta["thumb_path"].as_str().map(PathBuf::from);
    let own = std::iter::once(&item.path).chain(item.members.iter().map(|m| &m.path)).cloned();
    own.chain(picture(&item.meta)).chain(item.members.iter().filter_map(|m| picture(m.thumb.as_ref()?))).collect()
}

/// The file `n` of an item as its parcel numbers them.
pub fn file_at(db: &Db, paths: &LibraryPaths, id: AssetId, n: usize) -> DbResult<Option<PathBuf>> {
    let own = db.with_members(&[id])?;
    if let Some(&file) = own.get(n) {
        return Ok(db.abs_path(file));
    }
    let thumb = db.asset(id)?.and_then(|a| transfer_json(db, Some(paths), &[a]).pop()).and_then(|(_, meta)| meta["thumb_path"].as_str().map(PathBuf::from));
    let chosen = own[1..].iter().filter_map(|m| db.chosen_picture(paths, *m).ok().flatten());
    Ok(thumb.into_iter().chain(chosen).nth(n - own.len()))
}

/// The picture chosen for a folder.
pub fn cover_at(db: &Db, paths: &LibraryPaths, folder: i64) -> Option<PathBuf> {
    let (uid, ver, _) = db.folder_covers_custom(&[folder]).ok()?.remove(&folder)?;
    Some(db.thumb_file(&paths.thumbs, &paths.artwork, &uid, ver)).filter(|p| p.is_file())
}

/// The item `id` packed with its files' places here; `roots` are the folders transferred with it.
pub fn pack(db: &Db, paths: &LibraryPaths, id: AssetId, roots: &[i64]) -> Result<(String, TransferItem), Said> {
    let below = paths_below(db, roots)?;
    let folders: Vec<Vec<String>> = if below.is_empty() { vec![] } else { db.asset_folders(id)?.iter().filter_map(|f| below.get(&f.id).cloned()).collect() };
    let (sent, items) = build_items(db, paths, &[id], Some(&[(id, folders)].into()), &below)?;
    sent.into_iter().zip(items).next().map(|(s, i)| (s.stamp, i)).ok_or_else(|| Said::from("The asset is no longer there"))
}

/// Reads every file of a packed item for what it is, which takes as long as they are large.
pub fn seal(stamp: String, mut item: TransferItem) -> std::io::Result<Parcel> {
    let read = |p: &PathBuf| {
        let stat = filesystem::stat(p)?;
        Ok(Content { size: stat.size, hash: filesystem::content_hash(p)?, modified: stat.mtime })
    };
    let places = files_of(&item);
    let changed = places[..=item.members.len()].iter().map(|p| filesystem::changed_at(p)).collect();
    let files = places.iter().map(read).collect::<std::io::Result<_>>()?;
    item.path = PathBuf::new();
    item.members.iter_mut().for_each(|m| m.path = PathBuf::new());
    for meta in std::iter::once(&mut item.meta).chain(item.members.iter_mut().filter_map(|m| m.thumb.as_mut())).filter_map(serde_json::Value::as_object_mut) {
        meta.remove("path");
        meta.remove("thumb_path");
    }
    Ok(Parcel { stamp, item, files, changed })
}

/// Whether files are what they were as they were packed: by the drive's word when they last changed (`Parcel::changed`), or read again where it says something else, which a new name or link does too. Answers those times as they are now, by which the one who deletes them knows that nothing happened since.
pub fn unchanged(files: &[PathBuf], was: &[Content], changed: &[i64]) -> Option<Vec<i64>> {
    let same = |(n, path): (usize, &PathBuf)| {
        let now = filesystem::changed_at(path);
        let known = now != 0 && changed.get(n) == Some(&now);
        (known || is(path, was.get(n)?)).then_some(now)
    };
    files.iter().enumerate().map(same).collect()
}

/// Whether a file has this content, for which it is read.
fn is(path: &Path, c: &Content) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() == c.size) && filesystem::content_hash(path).is_ok_and(|h| h == c.hash)
}

/// Whether an item that came with these files still has them, in the trash too. One that was grouped differently since hasn't. `there` says when its files last changed as they had come (`Db::change_times`): those are not read again.
///
/// Of the pictures chosen for them (`Parcel::pictures`) the ones kept count, as the thumbnail cache can lose its own.
pub fn still_has(db: &Db, paths: &LibraryPaths, uid: &str, files: &[Content], pictures: &[(usize, Content)], there: &[i64]) -> DbResult<bool> {
    let Some(id) = db.asset_by_uid(uid) else { return Ok(false) };
    let mut have: Vec<(PathBuf, Option<PathBuf>)> = vec![];
    for id in db.with_members(&[id])? {
        let Some((path, uid)) = db.abs_path(id).zip(db.uids(&[id])?.pop()) else { continue };
        have.push((path, db.artwork_of(&paths.artwork, &uid.1)));
    }
    if have.len() < files.len() {
        return Ok(false);
    }
    // its own file first, then those grouped into it in any order
    let known = |p: &Path, c: &Content| {
        let now = filesystem::changed_at(p);
        now != 0 && there.contains(&now) && std::fs::metadata(p).is_ok_and(|m| m.len() == c.size)
    };
    let picture = |n: usize| pictures.iter().find(|p| p.0 == n).map(|p| &p.1);
    let same = |(path, kept): &(PathBuf, Option<PathBuf>), n: usize| picture(n).is_none_or(|c| kept.as_ref().is_some_and(|k| is(k, c))) && (known(path, &files[n]) || is(path, &files[n]));
    // of two files alike, the one with the picture is for the one that came with it
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|n| (*n > 0, picture(*n).is_none()));
    Ok(order.into_iter().all(|n| have.iter().take(if n == 0 { 1 } else { usize::MAX }).position(|h| same(h, n)).map(|at| have.remove(at)).is_some()))
}

/// The same where the library goes on beside this. A file is renamed on the drive before its row says so, as when those grouped into an item follow it into a folder's directory, so one that isn't where its row says is looked for again until `until`.
pub fn soon_has(db: &Db, paths: &LibraryPaths, uid: &str, files: &[Content], pictures: &[(usize, Content)], there: &[i64], until: Instant) -> DbResult<bool> {
    let mut last = false;
    loop {
        if still_has(db, paths, uid, files, pictures, there)? {
            return Ok(true);
        }
        let Some(id) = db.asset_by_uid(uid).filter(|_| !last) else { return Ok(false) };
        let moving = db.with_members(&[id])?.into_iter().any(|id| db.abs_path(id).is_some_and(|p| !p.is_file()));
        // it may have come to rest between the two looks
        last = !moving || Instant::now() >= until;
        if moving {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// The items `ids`, or all in the folders `roots`, and those folders.
pub fn list(db: &Db, paths: &LibraryPaths, ids: Option<Vec<AssetId>>, roots: &[i64]) -> Result<(Vec<Listed>, Vec<ListedFolder>), Said> {
    let failed = |e: rusqlite::Error| Said::from(e.to_string());
    let t = trees(db, paths, roots)?;
    let ids = match ids {
        Some(ids) if roots.is_empty() => ids,
        Some(ids) => {
            let inside: HashSet<AssetId> = t.items.into_iter().collect();
            ids.into_iter().filter(|id| inside.contains(id)).collect()
        }
        None => t.items,
    };
    let mut items = Vec::with_capacity(ids.len());
    let mut row = db.conn.prepare_cached("SELECT uid_text(uid), name, size + COALESCE((SELECT sum(size) FROM assets m WHERE m.part_of = a.id), 0) FROM assets a WHERE id = ? AND deleted = 0").map_err(failed)?;
    for id in ids {
        items.extend(row.query_row([id], |r| Ok(Listed { uid: r.get(0)?, name: r.get(1)?, size: r.get::<_, i64>(2)?.max(0) as u64 })).optional().map_err(failed)?);
    }
    let mut uid = db.conn.prepare_cached("SELECT uid_text(uid) FROM folders WHERE id = ?").map_err(failed)?;
    let folders = t.stamps.into_iter().zip(t.folders).map(|((id, stamp), folder)| Ok(ListedFolder { uid: uid.query_row([id], |r| r.get(0)).map_err(failed)?, stamp, cover: folder.cover_path.is_some(), folder: TransferFolder { cover_path: None, ..folder } })).collect::<Result<_, Said>>()?;
    Ok((items, folders))
}

impl Parcel {
    /// Whether it says as many files as it names, so that each has its place.
    pub fn is_sound(&self) -> bool {
        let (own, chosen) = (self.own(), self.chosen());
        (own + chosen..=own + chosen + 1).contains(&self.files.len()) && self.files[own..].iter().all(|c| c.size <= MOST_THUMB)
    }

    /// How many of its files are the item's and those grouped into it.
    pub fn own(&self) -> usize {
        1 + self.item.members.len()
    }

    /// How many pictures come that were chosen for files grouped into it, which are the last ones.
    fn chosen(&self) -> usize {
        self.item.members.iter().filter(|m| m.thumb.is_some()).count()
    }

    /// The pictures chosen for its files, each with the number of its file.
    pub fn pictures(&self) -> Vec<(usize, Content)> {
        let of_item = self.has_thumb() && self.item.meta["thumb_custom"] == true;
        let own = of_item.then(|| (0, self.files[self.own()].clone()));
        let members = self.item.members.iter().enumerate().filter(|(_, m)| m.thumb.is_some()).map(|(n, _)| n + 1);
        own.into_iter().chain(members.zip(self.files[self.files.len() - self.chosen()..].iter().cloned())).collect()
    }

    fn has_thumb(&self) -> bool {
        self.files.len() > self.own() + self.chosen()
    }

    /// The item with its files as they lie here. Nothing it says of paths itself counts: it came from another computer.
    fn item_at(&self, files: &[PathBuf]) -> TransferItem {
        let mut item = self.item.clone();
        let inside = |list: &mut Vec<Vec<String>>| list.iter_mut().for_each(|path| path.retain(|name| name != "." && name != ".."));
        item.path = files[0].clone();
        for (m, path) in item.members.iter_mut().zip(&files[1..]) {
            m.path = path.clone();
            inside(&mut m.state.folders);
        }
        inside(&mut item.folders);
        item.meta["thumb_path"] = if self.has_thumb() { json!(files[self.own()]) } else { serde_json::Value::Null };
        for (thumb, path) in item.members.iter_mut().filter_map(|m| m.thumb.as_mut()).zip(&files[files.len() - self.chosen()..]) {
            *thumb = thumb.as_object().map_or(json!({}), |t| json!(t));
            thumb["thumb_path"] = json!(path);
            thumb["thumb_custom"] = json!(true);
        }
        item
    }
}

/// The largest thumbnail taken, which is held in memory.
const MOST_THUMB: u64 = 64 << 20;

/// An item of this library beside a parcel.
#[derive(Clone, Debug, PartialEq)]
pub enum Twin {
    /// Has the same files; `parts` are those grouped into it, in the parcel's order. With `lacks_thumb` a picture was chosen for the parcel's, or for one of those files, and none for this one, so the bytes have to come.
    Same { id: AssetId, parts: Vec<AssetId>, lacks_thumb: bool },
    /// Has the parcel's id, and other files by now.
    Other,
}

/// The item `id` when it has these files.
fn with_files(db: &Db, paths: &LibraryPaths, id: AssetId, parcel: &Parcel) -> DbResult<Option<Twin>> {
    let same = |id: AssetId, c: &Content| db.abs_path(id).is_some_and(|p| is(&p, c));
    let mut have = db.members_of(id)?;
    if have.len() != parcel.item.members.len() || !same(id, &parcel.files[0]) {
        return Ok(None);
    }
    let mut parts = vec![];
    let mut lacks_thumb = parcel.has_thumb() && parcel.item.meta["thumb_custom"] == true && db.chosen_picture(paths, id)?.is_none();
    for (m, c) in parcel.item.members.iter().zip(&parcel.files[1..]) {
        let Some(at) = have.iter().position(|p| p.role == m.role && p.size as u64 == c.size && same(p.id, c)) else { return Ok(None) };
        let part = have.remove(at).id;
        lacks_thumb |= m.thumb.is_some() && db.chosen_picture(paths, part)?.is_none();
        parts.push(part);
    }
    Ok(Some(Twin::Same { id, parts, lacks_thumb }))
}

/// Whether an item called `have` may be one that was sent as `sent`: it may have been given a number, or a name this system allows.
fn may_be(have: &str, sent: &str) -> bool {
    let (have, sent) = (fold_path(have), fold_path(&store::clean_name(sent, false)));
    let split = |n: &str| n.rsplit_once('.').map_or((n.to_string(), String::new()), |(a, b)| (a.to_string(), b.to_string()));
    let ((stem, ext), (want, want_ext)) = (split(&have), split(&sent));
    ext == want_ext && stem.strip_prefix(want.as_str()).is_some_and(|rest| rest.is_empty() || is_number(rest))
}

/// The item that is this one already: the one with the id it is to have, or one of its name with the same files, among those up to the row `known`, which were there before the transfer began.
/// Reads files, so not for a thread others wait for.
pub fn twin(db: &Db, paths: &LibraryPaths, uid: &str, parcel: &Parcel, known: AssetId) -> DbResult<Option<Twin>> {
    if let Some(id) = db.asset_by_uid(uid) {
        let whole: bool = db.conn.query_row("SELECT deleted = 0 AND part_of IS NULL FROM assets WHERE id = ?", [id], |r| r.get(0)).map_err(|e| e.to_string())?;
        return Ok(if whole { with_files(db, paths, id, parcel)? } else { None }.or(Some(Twin::Other)));
    }
    let mut st = db.conn.prepare_cached("SELECT id, name FROM assets WHERE size = ? AND id <= ? AND deleted = 0 AND part_of IS NULL AND status = 0").map_err(|e| e.to_string())?;
    let sized = st.query_map([parcel.files[0].size as i64, known], |r| Ok((r.get::<_, AssetId>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    for (id, name) in sized {
        if may_be(&name, &parcel.item.name) {
            let twin = with_files(db, paths, id, parcel)?;
            if twin.is_some() {
                return Ok(twin);
            }
        }
    }
    Ok(None)
}

/// The fields whose values a move would lose here, without those the person gave up.
pub fn lost_fields(db: &Db, parcel: &Parcel, dropped: &[String]) -> Vec<String> {
    let mut lost = homeless(&db.field_catalog(), &parcel.item);
    lost.retain(|k| !dropped.contains(k));
    lost
}

/// What became of a parcel.
pub enum Arrival {
    New(AssetId),
    /// It was here, and has now what it lacked.
    Known(AssetId),
    Kept(Kept),
}

/// How a parcel is taken in.
pub struct Receive<'a> {
    /// The id the item gets.
    pub uid: &'a str,
    pub twin: Option<Twin>,
    /// `Handed::into`
    pub into: Option<&'a str>,
    /// The original is deleted next, so nothing of it may be lost.
    pub moving: bool,
    pub dropped: &'a [String],
    pub style: SuffixStyle,
    /// Hears where in the store each file goes, by its number, before it does.
    pub going: &'a dyn Fn(usize, &str) -> DbResult<()>,
}

/// Makes the item of a parcel whose files lie at `files`, on the library's own drive: with all it has or not at all. The files that moved into the store by then are the caller's to put back.
pub fn receive(db: &mut Db, paths: &LibraryPaths, parcel: &Parcel, files: &[PathBuf], how: Receive) -> DbResult<Arrival> {
    let kept = |reason: &str, fields: Vec<String>| Ok(Arrival::Kept(Kept { index: 0, reason: reason.into(), fields, error: None }));
    let lost = if how.moving { lost_fields(db, parcel, how.dropped) } else { vec![] };
    if !lost.is_empty() {
        return kept("fields", lost);
    }
    let mut item = parcel.item_at(files);
    if let Some(uid) = how.into {
        let Some(folder) = db.folder_by_uid(uid)? else { return kept("folder", vec![]) };
        let path = db.folder_path(folder)?;
        if item.folders.is_empty() {
            item.folders.push(vec![]);
        }
        item.folders.iter_mut().chain(item.members.iter_mut().flat_map(|m| &mut m.state.folders)).for_each(|f| drop(f.splice(0..0, path.iter().cloned())));
    }
    if let Some(Twin::Same { id, parts, .. }) = &how.twin {
        // the same picture is there, so its bytes may not have come
        let there = |id: AssetId, c: &Content, meta: &mut serde_json::Value| -> DbResult<()> {
            if let Some(chosen) = db.chosen_picture(paths, id)?.filter(|p| is(p, c)) {
                meta["thumb_path"] = json!(chosen);
            }
            Ok(())
        };
        if parcel.has_thumb() {
            there(*id, &parcel.files[parcel.own()], &mut item.meta)?;
        }
        for ((thumb, &part), c) in item.members.iter_mut().zip(parts).filter_map(|(m, part)| Some((m.thumb.as_mut()?, part))).zip(&parcel.files[parcel.files.len() - parcel.chosen()..]) {
            there(part, c, thumb)?;
        }
    }
    let known = match how.twin {
        Some(Twin::Other) => return kept("exists", vec![]),
        Some(Twin::Same { id, parts, .. }) if disagrees(db, paths, id, &item.meta, &item.views)? || others(db, paths, &parts, &item)? => return kept("exists", vec![]),
        same => same,
    };
    let to = item_folders(db, &mut FolderMap::new(), &item)?;
    let done = match known {
        Some(Twin::Same { id, parts, lacks_thumb }) => {
            // lacking one of the pictures says nothing of the others
            let had = db.chosen_picture(paths, id)?.is_some();
            let thumb = load_transferred_thumb(&item.meta).filter(|t| t.custom && lacks_thumb && !had);
            let pictures: Vec<_> = item.members.iter().map(|m| m.thumb.as_ref().filter(|_| lacks_thumb).and_then(load_transferred_thumb)).collect();
            db.in_tx(|db| {
                fill_incoming(db, id, &item.meta)?;
                if let Some(t) = &thumb {
                    apply_transferred_thumb(db, paths, id, t)?;
                }
                keep_views(db, id, &item.views)?;
                for &folder in &to.folders {
                    db.add_to_folder(&[id], folder)?;
                }
                for (((m, folders), &part), picture) in item.members.iter().zip(&to.parts).zip(&parts).zip(&pictures) {
                    look_of_part(db, paths, part, m, picture.as_ref())?;
                    db.give_part(part, &m.state, folders)?;
                    // one split off later is as little to go back
                    db.add_origins(part, origins(&item.meta))?;
                    keep_views(db, part, &m.views)?;
                }
                Ok(())
            })?;
            Arrival::Known(id)
        }
        _ => {
            for (path, c) in files.iter().zip(&parcel.files) {
                date(path, c.modified);
            }
            // its directory first: one made with the item would stay if that came to nothing
            store::folder_dir(db, paths, to.folders.first().copied())?;
            Arrival::New(db.in_tx(|db| copy_item(db, paths, &item, &to, Comes::Taken { uid: how.uid, going: how.going }, how.style))?)
        }
    };
    if how.moving {
        db.settle()?;
    }
    Ok(done)
}

/// Whether one of the files grouped into an item here has something else than the one that comes.
fn others(db: &Db, paths: &LibraryPaths, parts: &[AssetId], item: &TransferItem) -> DbResult<bool> {
    for (&part, m) in parts.iter().zip(&item.members) {
        if part_disagrees(db, paths, part, m)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Gives a file the date it had, where the drive takes one.
pub(super) fn date(path: &Path, modified: Option<i64>) {
    if let Some(t) = modified.filter(|t| *t > 0).and_then(|t| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(t as u64))) {
        let _ = std::fs::OpenOptions::new().write(true).open(path).and_then(|f| f.set_modified(t));
    }
}
