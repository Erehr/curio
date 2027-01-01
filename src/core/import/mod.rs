//! Bringing files into a library from outside: auto-import of watched folders, downloads from addresses, and the notices that tell of them.

use crate::core::import::links::check_web_url;
use crate::core::export::transfer_json;
use crate::core::library::paths::LibraryPaths;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use crate::core::db::{Db, DbResult, assets::ScannedFile};
use crate::core::system::{filesystem, rest};
use crate::core::model::*;
use crate::core::store::{self, OnClash, SuffixStyle};

pub mod auto_import;
pub mod downloads;
pub mod eagle;
pub mod links;
pub mod notices;
pub mod parcels;
pub mod transfer;
pub mod uploads;

pub fn sanitize_name(name: &str) -> String {
    if name.trim().is_empty() {
        return "file".into();
    }
    crate::core::store::clean_name(name, false)
}

/// A page's or video's title with a hyphen for each character a file name can't have, as Chromium names a link dragged out of it.
/// The window's `shared/fileNames.js` has the same rule for what is typed.
pub(crate) fn fit_title(title: &str) -> String {
    title.trim().chars().map(|c| if c.is_control() { ' ' } else if "<>:\"/\\|?*".contains(c) { '-' } else { c }).collect()
}

pub fn managed_root(db: &Db, paths: &LibraryPaths) -> DbResult<i64> {
    db.add_root(&paths.managed.to_string_lossy(), RootKind::Managed, true)
}

/// Probe file stats, kind, dimensions, animation and quick hash off any SQLite write transaction.
pub fn probe_managed_file(paths: &LibraryPaths, target: &Path) -> DbResult<ScannedFile> {
    let st = filesystem::stat(target).map_err(|e| e.to_string())?;
    let rel = filesystem::rel_to_db(target.strip_prefix(&paths.managed).unwrap_or(target));
    let ext = filesystem::ext_of(target);
    let kind = crate::core::formats::kind_for_file(target, &ext);
    let dims = if kind == AssetKind::Image { crate::core::metadata::extract::probe_dims(target, &ext) } else { None };
    let animated = matches!(ext.as_str(), "gif" | "webp" | "png" | "apng").then(|| crate::core::metadata::extract::is_animated(target, &ext));
    let display = filesystem::name_of(target);
    Ok(ScannedFile {
        uid: None,
        rel_path: rel,
        name: display,
        ext,
        size: st.size as i64,
        mtime: st.mtime,
        ctime: st.ctime,
        file_key: st.file_key,
        quick_hash: filesystem::quick_hash(target, st.size).ok(),
        width: dims.map(|d| d.0),
        height: dims.map(|d| d.1),
        duration: None,
        animated,
        kind: Some(kind),
    })
}

/// Insert an already-probed file in the managed store as a new item placed in `folder`.
pub fn insert_scanned_managed_file(db: &Db, root_id: i64, f: &ScannedFile, source_url: Option<&str>, folder: Option<i64>) -> DbResult<AssetId> {
    // a savepoint nests inside a caller's transaction and also works without one
    db.conn.execute_batch("SAVEPOINT managed_file").map_err(|e| e.to_string())?;
    let res = db
        .insert_scanned(root_id, f)
        .and_then(|id| db.add_placement(id, folder, &f.rel_path, true).map(|_| id))
        .and_then(|id| match folder {
            Some(fid) => db.add_to_folder(&[id], fid).map(|_| id),
            None => Ok(id),
        })
        .and_then(|id| match source_url {
            Some(u) => db.set_source_url(&[id], u).map(|_| id),
            None => Ok(id),
        });
    if res.is_err() {
        let _ = db.conn.execute_batch("ROLLBACK TO managed_file");
    }
    let _ = db.conn.execute_batch("RELEASE managed_file");
    res
}

/// What happened to one incoming file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    New,
    Replaced,
    Skipped,
}

/// The content of an incoming file.
pub enum Incoming<'a> {
    File(&'a Path),
    /// A file copied with fsync and BLAKE3 content-hash verification before renaming into place.
    VerifiedFile(&'a Path),
    /// A file whose data the library shares through a hard link, such as one in another program's library on the same drive; a copy where a link can't be made.
    Linked(&'a Path),
    /// A file the library takes rather than copies, such as a download in a temporary folder.
    Moved(&'a Path),
    Bytes(&'a [u8]),
}

impl Incoming<'_> {
    /// Its path, or its name where it has none.
    pub(crate) fn named(&self, name: &str) -> String {
        match self {
            Incoming::File(f) | Incoming::VerifiedFile(f) | Incoming::Linked(f) | Incoming::Moved(f) => f.to_string_lossy().into_owned(),
            Incoming::Bytes(_) => name.to_string(),
        }
    }
}

/// A pre-built thumbnail copied directly from another library (or item) without re-encoding.
pub(crate) struct TransferredThumb {
    pub bytes: Vec<u8>,
    /// chosen by the person there, so kept here too
    pub custom: bool,
    /// Made from the file, and whether it is a video's first frame. None for one that came without a word about it, which is looked at here.
    pub opening: Option<bool>,
    pub dims: Option<(i64, i64)>,
    pub aspect: Option<f64>,
    pub duration: Option<f64>,
    pub palette: Vec<PaletteColor>,
    pub look: Option<crate::core::duplicates::fingerprints::Look>,
}

enum IncomingThumb<'a> {
    Custom(&'a crate::core::thumbs::CustomThumb),
    Transferred(&'a TransferredThumb),
}

fn is_thumb_image(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0xD8]) || bytes.starts_with(b"\x89PNG") || (bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}

/// Reads the source thumbnail file named in transfer metadata, outside any database transaction.
pub(crate) fn load_transferred_thumb(meta: &serde_json::Value) -> Option<TransferredThumb> {
    let path = meta["thumb_path"].as_str().filter(|s| !s.is_empty())?;
    let bytes = std::fs::read(path).ok().filter(|b| is_thumb_image(b))?;
    let dims = match (meta["width"].as_i64(), meta["height"].as_i64()) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
        _ => None,
    };
    let aspect = meta["aspect"].as_f64().filter(|a| a.is_finite() && *a > 0.0);
    let duration = meta["duration"].as_f64().filter(|d| d.is_finite() && *d > 0.0);
    let palette: Vec<PaletteColor> = serde_json::from_value(meta["palette"].clone()).unwrap_or_default();
    let look = meta.get("look").and_then(|l| {
        let key = l["key"].as_i64()?;
        let data: Vec<u8> = l["data"].as_array()?.iter().map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok())).collect::<Option<_>>()?;
        crate::core::duplicates::fingerprints::Look::from_row(key, &data)
    });
    Some(TransferredThumb { bytes, custom: meta["thumb_custom"] == true, opening: meta["thumb_opening"].as_bool(), dims, aspect, duration, palette, look })
}

pub(crate) fn apply_transferred_thumb(db: &Db, paths: &LibraryPaths, id: AssetId, t: &TransferredThumb) -> DbResult<()> {
    if t.custom {
        db.choose_picture(paths, id, &t.bytes)?;
    } else {
        let (uid, ver, _) = db.next_thumb_version(id)?;
        db.write_thumb(paths, &uid, ver, &t.bytes)?;
    }
    let pal = (!t.palette.is_empty()).then_some(t.palette.as_slice());
    db.set_thumb_done(id, true, t.dims, pal, t.look.as_ref())?;
    match t.opening {
        None if !t.custom => db.unsettle_thumb(id)?,
        opening => db.settle_thumb(id, opening == Some(true))?,
    }
    if let Some(d) = t.duration {
        db.set_duration(id, d)?;
    }
    if !t.custom && t.opening != Some(true) {
        if let Some(a) = crate::core::thumbs::aspect_of_bytes(&t.bytes) {
            db.note_thumb_aspect(id, a)?;
        }
    }
    if t.dims.is_none() {
        if let Some(a) = t.aspect.filter(|a| a.is_finite() && *a > 0.0) {
            db.conn.execute("UPDATE assets SET aspect = ? WHERE id = ? AND kind NOT IN ('image', 'video')", rusqlite::params![a, id]).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Bring one file into the store straight into `folder`'s directory (`None` = store root) under `name`. A name taken by an item there follows `clash`. Returns the item it became, replaced or was skipped for.
pub fn import_one(db: &mut Db, paths: &LibraryPaths, src: Incoming, name: &str, folder: Option<i64>, clash: OnClash, style: SuffixStyle, source_url: Option<&str>) -> DbResult<(AssetId, Outcome)> {
    import_one_inner(db, paths, src, name, folder, clash, style, source_url, None, None)
}

/// Like `import_one`, applying `thumb` inside the insert transaction so the item is born with `thumb_state = 1` and background thumbnailers never fetch it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn import_one_with_thumb(db: &mut Db, paths: &LibraryPaths, src: Incoming, name: &str, folder: Option<i64>, clash: OnClash, style: SuffixStyle, source_url: Option<&str>, thumb: Option<&crate::core::thumbs::CustomThumb>) -> DbResult<(AssetId, Outcome)> {
    import_one_inner(db, paths, src, name, folder, clash, style, source_url, thumb.map(IncomingThumb::Custom), None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn import_one_with_transferred(db: &mut Db, paths: &LibraryPaths, src: Incoming, name: &str, folder: Option<i64>, clash: OnClash, style: SuffixStyle, source_url: Option<&str>, thumb: Option<&TransferredThumb>) -> DbResult<(AssetId, Outcome)> {
    import_one_inner(db, paths, src, name, folder, clash, style, source_url, thumb.map(IncomingThumb::Transferred), None)
}

/// An item whose id was given out before its file was all here, so an import cut short and run again still makes one item.
pub(crate) struct Promised<'a> {
    /// None for a file that is grouped into such an item.
    pub uid: Option<&'a str>,
    /// Told the file's place in the store before the file is put there.
    pub going: &'a dyn Fn(&str) -> DbResult<()>,
}

/// Like `import_one`, for a promised item.
#[allow(clippy::too_many_arguments)]
pub(crate) fn import_promised(db: &mut Db, paths: &LibraryPaths, src: Incoming, name: &str, folder: Option<i64>, clash: OnClash, style: SuffixStyle, promised: Promised) -> DbResult<(AssetId, Outcome)> {
    import_one_inner(db, paths, src, name, folder, clash, style, None, None, Some(promised))
}

#[allow(clippy::too_many_arguments)]
fn import_one_inner(db: &mut Db, paths: &LibraryPaths, src: Incoming, name: &str, folder: Option<i64>, clash: OnClash, style: SuffixStyle, source_url: Option<&str>, thumb: Option<IncomingThumb<'_>>, promised: Option<Promised<'_>>) -> DbResult<(AssetId, Outcome)> {
    let apply_thumb = |db: &Db, id: AssetId, t: &IncomingThumb<'_>| match t {
        IncomingThumb::Custom(c) => crate::core::library::edits::custom_thumbnail(db, paths, &[id], c).map(|_| ()),
        IncomingThumb::Transferred(c) => apply_transferred_thumb(db, paths, id, c),
    };
    let from = src.named(name);
    // the API's add it belongs to was cut short after this file, and is made again
    if let Some(id) = db.take_added(&from) {
        return Ok((id, Outcome::New));
    }
    let root_id = managed_root(db, paths)?;
    let rel = match store::target_for(db, paths, folder, name, clash, style)? {
        store::Target::Existing(p) if clash == OnClash::Skip => return Ok((p.asset_id, Outcome::Skipped)),
        store::Target::Existing(p) => {
            match src {
                Incoming::File(f) | Incoming::VerifiedFile(f) | Incoming::Linked(f) => crate::core::store::journal::replace_with(db, paths, p.asset_id, f)?,
                Incoming::Moved(f) => {
                    crate::core::store::journal::replace_with(db, paths, p.asset_id, f)?;
                    let _ = std::fs::remove_file(f);
                }
                Incoming::Bytes(b) => {
                    let tmp = paths.tmp.join(format!("incoming-{}", fastrand::u64(..)));
                    std::fs::create_dir_all(&paths.tmp).map_err(|e| e.to_string())?;
                    std::fs::write(&tmp, b).map_err(|e| e.to_string())?;
                    let r = crate::core::store::journal::replace_with(db, paths, p.asset_id, &tmp);
                    let _ = std::fs::remove_file(&tmp);
                    r?
                }
            }
            if let Some(t) = &thumb {
                db.tx(|db| apply_thumb(db, p.asset_id, t))?;
            }
            return Ok((p.asset_id, Outcome::Replaced));
        }
        store::Target::New(rel) => rel,
    };
    let dest = store::abs(paths, &rel);
    if let Some(p) = &promised {
        (p.going)(&rel)?;
    }
    match src {
        Incoming::File(f) => store::copy_in(f, &dest),
        Incoming::VerifiedFile(f) => store::disk::copy_verified(f, &dest),
        Incoming::Linked(f) => store::disk::link_or_copy(f, &dest, true).map(|_| ()),
        Incoming::Moved(f) => store::move_in(f, &dest),
        Incoming::Bytes(b) => store::write_in(b, &dest),
    }
    .map_err(|e| format!("copy {from}: {e}"))?;
    let mut scanned = probe_managed_file(paths, &dest)?;
    scanned.uid = promised.and_then(|p| p.uid.map(String::from));
    let id = db.tx(|db| {
        let id = insert_scanned_managed_file(db, root_id, &scanned, source_url, folder)?;
        if let Some(t) = &thumb {
            apply_thumb(db, id, t)?;
        }
        db.note_added(&from, id)?;
        Ok(id)
    })?;
    Ok((id, Outcome::New))
}

/// Copies one item's file, transferred metadata, thumbnail, extra folders and grouped members into a new standalone library item.
pub fn duplicate_one(db: &mut Db, paths: &LibraryPaths, from: AssetId, src: &Path, name: &str, meta: &serde_json::Value, folders: &[i64], style: SuffixStyle) -> DbResult<AssetId> {
    let thumb = load_transferred_thumb(meta);
    // the file and its row first, then metadata and extra folders; a crash between leaves an item without them, never a lost file
    let (id, _) = import_one_with_transferred(db, paths, Incoming::File(src), name, folders.first().copied(), OnClash::Keep, style, None, thumb.as_ref())?;
    db.tx(|db| {
        apply_incoming(db, id, meta)?;
        for f in folders.iter().skip(1) {
            db.add_to_folder(&[id], *f)?;
        }
        Ok(())
    })?;
    copy_members(db, from, id, &mut |db, src, name| import_one(db, paths, Incoming::File(src), name, None, OnClash::Keep, style, None).map(|(id, _)| id))?;
    Ok(id)
}

/// Ctrl-drag onto a library folder: each item becomes a new item there with its own copy of the bytes and the item's metadata as it is now; from then on the two are unrelated. Works for items indexed in place too, whose copy is a library item. Returns the new items.
pub fn copy_to_folder(db: &mut Db, paths: &LibraryPaths, ids: &[AssetId], folder: i64, style: SuffixStyle) -> DbResult<Vec<AssetId>> {
    let list = db.assets(ids)?;
    let metas = transfer_json(db, Some(paths), &list);
    let copies: Vec<(AssetId, PathBuf, String, serde_json::Value)> = list.into_iter().zip(metas).map(|(a, (_, meta))| (a.id, PathBuf::from(&a.abs_path), a.name, meta)).collect();
    let mut out = Vec::new();
    for (from, src, name, meta) in &copies {
        out.push(duplicate_one(db, paths, *from, src, name, meta, &[folder], style)?);
    }
    Ok(out)
}

/// The files grouped into `from` copied beside `to`, its copy, and grouped into it the same way; `put` copies a file under a name and answers its item. A file that can't be copied is left out with a line in the log.
pub fn copy_members(db: &mut Db, from: AssetId, to: AssetId, put: &mut dyn FnMut(&mut Db, &Path, &str) -> DbResult<AssetId>) -> DbResult<()> {
    let name: String = db.conn.query_row("SELECT name FROM assets WHERE id = ?", [to], |r| r.get(0)).map_err(|e| e.to_string())?;
    for p in db.members_of(from)? {
        let Some(src) = db.abs_path(p.id) else { continue };
        let want = match &p.suffix {
            Some(s) => format!("{}{s}", crate::core::grouping::companions::stem(&name)),
            None => p.name.clone(),
        };
        match put(db, &src, &want) {
            Ok(copy) => {
                db.group(to, copy, &p.role, &p.rule, p.suffix.as_deref(), p.cover)?;
                let state = crate::core::grouping::compound::PartState { solo: false, ..db.part_state(p.id, &Default::default())? };
                db.give_part(copy, &state, &[])?;
            }
            Err(e) => crate::core::system::logging::warn(&format!("{name}: copying the file grouped into it: {e}")),
        }
    }
    Ok(())
}

/// Save bytes (clipboard image, downloaded URL) as a new managed item in `folder`; a taken name gets a number.
pub fn import_bytes(db: &mut Db, paths: &LibraryPaths, name: &str, bytes: &[u8], source_url: Option<&str>, folder: Option<i64>, style: SuffixStyle) -> DbResult<AssetId> {
    import_one(db, paths, Incoming::Bytes(bytes), name, folder, OnClash::Keep, style, source_url).map(|(id, _)| id)
}

/// Fallback filename (with `.url`) for a link imported without an explicit title.
fn default_link_file(url: &str) -> String {
    let raw: String = url.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.").chars().take(80).collect();
    let stem = sanitize_name(&raw).trim_end_matches('.').to_string();
    crate::core::store::clean_name(&format!("{stem}.url"), false)
}

/// True when `name` is still the auto-generated URL fallback filename from `import_link` (including any clash suffix).
pub(crate) fn is_default_link_name(name: &str, url: &str) -> bool {
    if url.is_empty() {
        return false;
    }
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    if !matches!(ext.to_ascii_lowercase().as_str(), "url" | "webloc" | "website") {
        return false;
    }
    let fallback = default_link_file(url);
    let fallback_stem = fallback.strip_suffix(".url").unwrap_or(&fallback);
    if fallback_stem.is_empty() {
        return false;
    }
    let Some(rest) = stem.strip_prefix(fallback_stem) else { return false };
    if rest.is_empty() {
        return true;
    }
    is_number(rest)
}

/// Whether the end of a name is one a second file of that name gets, in any of the styles.
pub(super) fn is_number(rest: &str) -> bool {
    let digits = rest.strip_prefix(" (").and_then(|s| s.strip_suffix(')')).or_else(|| rest.strip_prefix(" #")).or_else(|| rest.strip_prefix(" - "));
    digits.is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// Save a link as a bookmark item: an InternetShortcut `.url` file in managed storage with the
/// address as its source URL. Its thumbnail is generated from the
/// page (or the YouTube poster).
pub fn import_link(db: &mut Db, paths: &LibraryPaths, url: &str, title: Option<&str>, folder: Option<i64>, style: SuffixStyle) -> DbResult<AssetId> {
    import_link_with_thumb(db, paths, url, title, folder, style, None)
}

/// Like `import_link`, storing `thumb` atomically with the new item when supplied.
pub(crate) fn import_link_with_thumb(db: &mut Db, paths: &LibraryPaths, url: &str, title: Option<&str>, folder: Option<i64>, style: SuffixStyle, thumb: Option<&crate::core::thumbs::CustomThumb>) -> DbResult<AssetId> {
    check_web_url(url)?;
    let file = title
        .map(fit_title)
        .filter(|t| !t.is_empty())
        .map(|t| sanitize_name(&t).trim_end_matches('.').to_string())
        .map(|stem| format!("{stem}.url"))
        .unwrap_or_else(|| default_link_file(url));
    let body = format!("[InternetShortcut]\r\nURL={url}\r\n");
    import_one_with_thumb(db, paths, Incoming::Bytes(body.as_bytes()), &file, folder, OnClash::Keep, style, Some(url), thumb).map(|(id, _)| id)
}

/// What another library knows about a file, in the shape of `asset_json`.
fn neighbour_metadata(src: &Path) -> Option<serde_json::Value> {
    let dir = src.parent()?;
    if !dir.file_name()?.to_string_lossy().to_lowercase().ends_with(".info") {
        return None;
    }
    let meta: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("metadata.json")).ok()?).ok()?;
    Some(serde_json::json!({
        "tags": meta["tags"], "rating": meta["star"],
        "annotation": meta["annotation"], "source_url": meta["url"],
    }))
}

/// The libraries an asset came from by itself, as they come with it.
pub(super) fn origins(meta: &serde_json::Value) -> impl Iterator<Item = &str> {
    meta["origins"].as_array().into_iter().flatten().filter_map(|l| l.as_str())
}

/// Apply tags, rating, notes, link and matching custom fields that came with a file.
pub fn apply_incoming(db: &Db, id: AssetId, meta: &serde_json::Value) -> DbResult<()> {
    db.add_origins(id, origins(meta))?;
    if let Some(list) = meta["tags"].as_array() {
        let names: Vec<String> = list.iter().filter_map(|t| t.as_str().map(String::from)).collect();
        if !names.is_empty() {
            db.add_tags(&[id], &names)?;
        }
    }
    if let Some(r) = meta["rating"].as_i64().filter(|r| *r > 0) {
        db.set_rating(&[id], r)?;
    }
    if meta["favorite"].as_bool() == Some(true) {
        db.set_favorite(&[id], true)?;
    }
    if meta["explicit"].as_bool() == Some(true) {
        db.set_explicit(&[id], true)?;
    }
    if let Some(r) = meta["rotation"].as_i64().filter(|r| *r != 0) {
        db.set_rotation(&[id], r.rem_euclid(360))?;
    }
    if let Some(t) = meta["annotation"].as_str().filter(|t| !t.is_empty()) {
        db.set_annotation(&[id], t)?;
    }
    if let Some(t) = meta["source_url"].as_str().filter(|t| !t.is_empty()) {
        db.set_source_url(&[id], t)?;
    }
    if let Some(fields) = meta["fields"].as_object() {
        let cat = db.field_catalog();
        let read = db.known_readers();
        let by_hand: Vec<&str> = meta["overrides"].as_array().into_iter().flatten().filter_map(|k| k.as_str()).collect();
        let mut fts_dirty = false;
        for (k, v) in fields {
            // a field this library doesn't index is left out, as is a value its field doesn't accept; the rest still comes, with the marks of values set by hand
            let Some(f) = cat.custom(k).filter(|f| f.indexed) else { continue };
            if let Ok(in_fts) = db.set_field_no_fts(&[id], f, &crate::core::plugins::run::json_to_raw(v)) {
                fts_dirty |= in_fts;
                if by_hand.contains(&k.as_str()) && read.iter().any(|r| r.fills(&f.key)) {
                    db.set_overridden(&[id], f.id, true)?;
                }
            }
        }
        if fts_dirty {
            db.refresh_fts(&[id])?;
        }
    }
    Ok(())
}

/// As `apply_incoming`, for a file this library already had: tags are added and blanks filled, and everything it has here stays.
pub fn fill_incoming(db: &Db, id: AssetId, meta: &serde_json::Value) -> DbResult<()> {
    let Some(a) = db.asset(id)? else { return Ok(()) };
    let mut meta = meta.clone();
    if a.rating != 0 {
        meta["rating"] = serde_json::Value::Null;
    }
    if db.rotation(id) != 0 {
        meta["rotation"] = serde_json::Value::Null;
    }
    if !a.annotation.is_empty() {
        meta["annotation"] = serde_json::Value::Null;
    }
    if !a.source_url.is_empty() {
        meta["source_url"] = serde_json::Value::Null;
    }
    let held = manual_values(db, &a);
    let manual: HashSet<String> = meta["manual"].as_array().into_iter().flatten().filter_map(|k| k.as_str().map(String::from)).collect();
    if let Some(fields) = meta["fields"].as_object_mut() {
        fields.retain(|k, _| manual.contains(k) && !held.contains_key(k));
    }
    apply_incoming(db, id, &meta)
}

/// The values of an item that no file could give back, by field key.
fn manual_values(db: &Db, a: &crate::core::model::Asset) -> serde_json::Map<String, serde_json::Value> {
    let Some((_, meta)) = transfer_json(db, None, std::slice::from_ref(a)).pop() else { return Default::default() };
    let keys: Vec<&str> = meta["manual"].as_array().into_iter().flatten().filter_map(|k| k.as_str()).collect();
    meta["fields"].as_object().into_iter().flatten().filter(|(k, _)| keys.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Add files to a library: anything living inside another library's store is copied, the rest
/// follows `copy`. Metadata from the source library comes along, and `folder` receives them all.
#[allow(clippy::too_many_arguments)]
pub fn bring_in(
    db: &mut Db,
    paths: &LibraryPaths,
    files: &[PathBuf],
    copy: bool,
    folder: Option<i64>,
    style: SuffixStyle,
    clash: OnClash,
    transfer: &serde_json::Map<String, serde_json::Value>,
    scan: &crate::core::scan::ScanOptions,
    progress: &dyn Fn(usize, &str),
    cancel: &std::sync::atomic::AtomicBool,
) -> DbResult<Vec<AssetId>> {
    let step = |s: ImportStep| progress(s.done, s.name);
    bring_in_stepped(db, paths, files, copy, false, false, folder, style, clash, transfer, scan, &step, cancel, &|_| false).map(|b| b.ids.into_iter().chain(b.known).collect())
}

/// Where an import has got to, reported as files are checked and added.
pub struct ImportStep<'a> {
    pub done: usize,
    pub total: usize,
    pub name: &'a str,
    /// what arrived since the last report
    pub new: &'a [AssetId],
    pub location: Option<Located>,
    pub phase: Option<&'static str>,
}

/// What an import brought in.
#[derive(Default)]
pub struct Brought {
    pub ids: Vec<AssetId>,
    /// items a folder added again already had here: put in the chosen folder, otherwise left as they are
    pub known: Vec<AssetId>,
    pub skipped: usize,
    /// copied models using files that weren't copied with them, and the first of those files
    pub incomplete: Option<(usize, String)>,
    /// folders inside a copied one that couldn't be read, so their files are left out, and the first of them
    pub unread: Option<(usize, String)>,
    /// a location added in this import was removed while still scanning
    pub removed: bool,
    /// what couldn't be added, or not wholly, and why
    pub failed: Vec<(PathBuf, String)>,
}

/// A location an import makes of a folder: told as soon as it exists, and again once its scan ends.
pub enum Located {
    Started(i64),
    Scanned(i64, crate::core::scan::ScanStats),
}

/// Files inside a dropped folder that would be taken in: all of a folder copied into the library, a linked one's as its location's scan takes them. Hidden folders and those of the system are left out, as a drive's Recycle Bin is. `unread` takes the folders that couldn't be read.
fn files_under(dir: &Path, scan: &crate::core::scan::ScanOptions, copied: bool, unread: &mut Vec<String>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut trail = filesystem::WalkTrail::default();
    // by name, which not every drive lists them in: items keep the order they came in
    for e in walkdir::WalkDir::new(dir).sort_by_file_name().into_iter().filter_entry(|e| e.depth() == 0 || !filesystem::is_ignored_name(&e.file_name().to_string_lossy())) {
        match e {
            Err(e) => {
                let sub = trail.unread(&e);
                unread.push(if sub.is_empty() { filesystem::name_of(dir) } else { sub });
            }
            Ok(e) if e.file_type().is_dir() => trail.enter(&e),
            Ok(e) if e.file_type().is_file() && (copied || crate::core::scan::indexable(&filesystem::ext_of(e.path()), scan)) => out.push(e.into_path()),
            Ok(_) => {}
        }
    }
    out
}

/// The folder locations a dropped file may already be in; a location made for files added one by one isn't one.
fn folder_locations(db: &Db) -> DbResult<Vec<PathBuf>> {
    Ok(db.roots()?.into_iter().filter(|r| !r.explicit_only).map(|r| PathBuf::from(r.path)).collect())
}

/// Whether an add copies this path into the library: a folder is linked as a location unless `copy`, as only folders become locations; a file is linked only where a location already holds it.
fn copies_in(f: &Path, copy: bool, locations: &[PathBuf]) -> bool {
    if copy || crate::core::library::instance::in_library_store(f) {
        return true;
    }
    if f.is_dir() {
        return false;
    }
    let f = filesystem::canonical(f);
    !locations.iter().any(|l| f.starts_with(l))
}

/// Whether two files on disk have identical bytes: fast path via same `file_key` or size + quick hash, then full content hash.
pub fn same_file_bytes(a: &Path, b: &Path) -> bool {
    if store::disk::same_file(a, b) {
        return true;
    }
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else { return false };
    if ma.len() != mb.len() {
        return false;
    }
    let len = ma.len();
    if len == 0 {
        return true;
    }
    let (Ok(qa), Ok(qb)) = (filesystem::quick_hash(a, len), filesystem::quick_hash(b, len)) else { return false };
    if qa != qb {
        return false;
    }
    if len <= 131_072 {
        return true;
    }
    matches!((filesystem::content_hash(a), filesystem::content_hash(b)), (Ok(ha), Ok(hb)) if ha == hb)
}

/// How many of the files an import would copy clash with names already used in the folder they go to: returns `(differing_clashes, identical_clashes, first_differing_names)`. Nothing is created.
pub fn count_clashes(db: &Db, paths: &LibraryPaths, files: &[PathBuf], copy: bool, folder: Option<i64>, scan: &crate::core::scan::ScanOptions) -> DbResult<(usize, usize, Vec<String>)> {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let (mut diff, mut identical, mut names) = (0, 0, vec![]);
    let locations = folder_locations(db)?;
    let mut check = |src: &Path, target: Result<Option<i64>, String>, name: String| {
        // a folder not made yet has no items, only earlier files of this import
        let existing = match &target {
            Ok(f) => store::clash_path(db, *f, &name).filter(|rel| db.member_placement_at(rel, *f).is_some()),
            Err(_) => None,
        };
        let key = (format!("{target:?}"), store::clean_name(&name, false).to_lowercase());
        if !seen.insert(key) {
            diff += 1;
            if names.len() < 5 {
                names.push(name);
            }
        } else if let Some(rel) = existing {
            if same_file_bytes(src, &store::abs(paths, &rel)) {
                identical += 1;
            } else {
                diff += 1;
                if names.len() < 5 {
                    names.push(name);
                }
            }
        }
    };
    for f in files {
        if !copies_in(f, copy, &locations) {
            continue;
        }
        if !f.is_dir() {
            check(f, Ok(folder), filesystem::name_of(f));
            continue;
        }
        let top = f.parent().unwrap_or(f);
        for file in files_under(f, scan, true, &mut Vec::new()) {
            let chain: Vec<String> = file.parent().and_then(|p| p.strip_prefix(top).ok()).map(|p| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect()).unwrap_or_default();
            let mut at = Ok(folder);
            for part in &chain {
                at = match at {
                    Ok(parent) => db.child_folder(parent, part)?.map(Some).ok_or_else(|| chain.join("/")),
                    missing => missing,
                };
            }
            check(&file, at, filesystem::name_of(&file));
        }
    }
    Ok((diff, identical, names))
}

/// Whether `folder` holds an item called `name` with this file's bytes.
pub fn identical_there(db: &Db, paths: &LibraryPaths, f: &Path, name: &str, folder: Option<i64>) -> bool {
    store::clash_path(db, folder, name).is_some_and(|rel| db.member_placement_at(&rel, folder).is_some() && same_file_bytes(f, &store::abs(paths, &rel)))
}

/// Checks that none of `files` are unsafe to move out of their current place (a library's store, a folder containing this library, an Eagle library, or a read-only location).
pub fn check_movable(db: &Db, paths: &LibraryPaths, files: &[PathBuf]) -> DbResult<()> {
    let lib_root = filesystem::canonical(&paths.root);
    for f in files {
        let canon = filesystem::canonical(f);
        if crate::core::import::eagle::is_eagle_library(&canon) {
            return Err("An Eagle library can't be moved in; use Import Eagle library instead".into());
        }
        if crate::core::library::instance::in_library_store(&canon) || canon.starts_with(&lib_root) || lib_root.starts_with(&canon) {
            return Err("Can't move a library's own folder or a folder containing this library".into());
        }
        db.require_writable_path(&canon)?;
    }
    Ok(())
}

/// How many of the models among `copies` use a file that isn't in `coming`, and the first such file's name.
fn left_behind(copies: &[PathBuf], coming: &HashSet<&Path>) -> Option<(usize, String)> {
    let mut out: Option<(usize, String)> = None;
    for model in copies {
        if let Some(f) = crate::core::metadata::models::files_used(model).iter().find(|f| !coming.contains(f.as_path())) {
            out.get_or_insert_with(|| (0, filesystem::name_of(f))).0 += 1;
        }
    }
    out
}

/// Remove empty directories under `dir` (and `dir` itself) bottom-up; anything still holding a file stays untouched.
fn prune_empty_dirs(dir: &Path) {
    let mut dirs: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_dir())
        .map(|e| e.into_path())
        .collect();
    dirs.sort_by(|a, b| b.components().count().cmp(&a.components().count()));
    for d in dirs {
        let _ = std::fs::remove_dir(&d);
    }
}

/// An error of `import_one` without the file, for where it is named beside it.
pub fn why(f: &Path, e: String) -> String {
    e.strip_prefix(&format!("copy {}: ", f.display())).map(String::from).unwrap_or(e)
}

/// Whether an import goes on after a file that failed: the fault is that file's own while the library's folder answers, has room for it and its database takes changes.
fn goes_on(db: &mut Db, paths: &LibraryPaths, f: &Path) -> bool {
    const SPARE: u64 = 1 << 20;
    let size = std::fs::metadata(f).map_or(0, |m| m.len());
    std::fs::create_dir_all(&paths.managed).is_ok() && filesystem::free_space(&paths.root).is_none_or(|free| free > size.saturating_add(SPARE)) && db.tx(|_| Ok(())).is_ok()
}

/// Bring files in one at a time, so they show up (and land in `folder`) while the rest still copy or move. Copies and moves go straight into their folder's directory; a name already taken there follows `clash`.
#[allow(clippy::too_many_arguments)]
pub fn bring_in_stepped(
    db: &mut Db,
    paths: &LibraryPaths,
    files: &[PathBuf],
    copy: bool,
    take: bool,
    skip_identical: bool,
    folder: Option<i64>,
    style: SuffixStyle,
    clash: OnClash,
    transfer: &serde_json::Map<String, serde_json::Value>,
    scan: &crate::core::scan::ScanOptions,
    step: &dyn Fn(ImportStep),
    cancel: &std::sync::atomic::AtomicBool,
    root_cancelled: &dyn Fn(i64) -> bool,
) -> DbResult<Brought> {
    use std::sync::atomic::Ordering;
    if take {
        check_movable(db, paths, files)?;
    }
    let copy = copy || take;
    // a folder being copied is opened up first, so the total is known from the start
    let mut work: Vec<PathBuf> = Vec::new();
    // a copied folder becomes a library folder of the same name, its subfolders too: each file's chain of names
    let mut chains: std::collections::HashMap<PathBuf, Vec<String>> = std::collections::HashMap::new();
    let mut total = 0;
    let mut unread = Vec::new();
    let locations = folder_locations(db)?;
    for f in files {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let as_copy = copies_in(f, copy, &locations);
        if f.is_dir() && !as_copy {
            let label = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            step(ImportStep { done: 0, total: 0, name: &label, new: &[], location: None, phase: Some("checking") });
            let Some(n) = crate::core::scan::count_dir_files(f, scan, &|| cancel.load(Ordering::Relaxed)) else {
                break;
            };
            total += n;
            work.push(f.clone());
        } else if f.is_dir() {
            let inner = files_under(f, scan, as_copy, &mut unread);
            total += inner.len();
            let top = f.parent().unwrap_or(f);
            for file in &inner {
                let rel = file.parent().and_then(|p| p.strip_prefix(top).ok()).map(|p| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect()).unwrap_or_default();
                chains.insert(file.clone(), rel);
            }
            work.extend(inner);
        } else {
            total += 1;
            work.push(f.clone());
        }
    }
    // a copied file's companions in its folder come with it, and join it once both are in, under whatever name it gets
    let copies: Vec<PathBuf> = work.iter().filter(|f| !f.is_dir() && copies_in(f, copy, &locations)).cloned().collect();
    let planned = crate::core::grouping::companions::plan_copies(&copies, &scan.companions);
    let given: HashSet<PathBuf> = work.iter().cloned().collect();
    let mut brought: HashSet<PathBuf> = HashSet::new();
    for (_, member, _) in &planned {
        if !given.contains(member) && brought.insert(member.clone()) {
            work.push(member.clone());
            total += 1;
        }
    }
    let incomplete = left_behind(&copies, &work.iter().map(PathBuf::as_path).collect());
    let mut copied: std::collections::HashMap<PathBuf, AssetId> = std::collections::HashMap::new();
    let mut made: std::collections::HashMap<(Option<i64>, String), i64> = std::collections::HashMap::new();
    let mut ids = Vec::new();
    let mut known_ids: Vec<AssetId> = Vec::new();
    let mut skipped = 0usize;
    let mut removed = false;
    let mut failed: Vec<(PathBuf, String)> = Vec::new();
    let mut done = 0;
    for f in &work {
        rest::step(|| cancel.load(Ordering::Relaxed));
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let as_copy = copies_in(f, copy, &locations);
        // a companion comes only with an item that came in, and never replaces a file
        if brought.contains(f) && !planned.iter().any(|(i, m, _)| m == f && copied.contains_key(i)) {
            done += 1;
            continue;
        }
        let mut replaced = false;
        // indexed here before this import, with work of its own to keep
        let mut known = false;
        let mut seen = 1;
        // what a location's scan told of while it ran, not told again below
        let mut streamed: HashSet<AssetId> = HashSet::new();
        let mut already_in_target = false;
        let mut thumb_applied = false;
        let mut others: Vec<AssetId> = Vec::new();
        let mut bring = || -> DbResult<Vec<AssetId>> {
            Ok(if f.is_dir() {
                let root_path = filesystem::canonical(f);
                let rid = db.add_root(&root_path.to_string_lossy(), RootKind::Linked, false)?;
                step(ImportStep { done, total, name: "", new: &[], location: Some(Located::Started(rid)), phase: None });
                let root = db.root(rid).ok_or("no such location")?;
                let base = done;
                let walked = std::cell::Cell::new(0);
                let told = std::cell::RefCell::new(Vec::new());
                let during = |n: usize, what: &str| {
                    walked.set(n);
                    let cur = base + n;
                    step(ImportStep { done: cur, total: total.max(cur), name: what, new: &[], location: None, phase: None })
                };
                let found = |ids: &[AssetId]| {
                    told.borrow_mut().extend_from_slice(ids);
                    let cur = base + walked.get();
                    step(ImportStep { done: cur, total: total.max(cur), name: "", new: ids, location: None, phase: None })
                };
                let stop = || cancel.load(Ordering::Relaxed) || root_cancelled(rid);
                let (stats, ev) = crate::core::scan::scan_root_with(db, &root, scan, &during, &found, &stop)?;
                seen = stats.seen;
                streamed = told.into_inner().into_iter().collect();
                if root_cancelled(rid) || !db.root_exists(rid) {
                    removed = true;
                    step(ImportStep { done: base + seen, total: total.max(base + seen), name: "", new: &[], location: Some(Located::Scanned(rid, Default::default())), phase: None });
                    vec![]
                } else {
                    step(ImportStep { done: base + seen, total: total.max(base + seen), name: "", new: &[], location: Some(Located::Scanned(rid, stats)), phase: None });
                    let (list, rest): (Vec<_>, Vec<_>) = ev.iter().partition(|e| matches!(e, crate::core::scan::AssetEvent::Discovered(_)));
                    let list: Vec<AssetId> = list.into_iter().map(|e| e.id()).collect();
                    others = rest.into_iter().map(|e| e.id()).collect();
                    // all of a folder that was already known belongs in the chosen folder, not only what the scan found changed
                    if folder.is_some() {
                        let new: HashSet<AssetId> = list.iter().copied().collect();
                        others = db.search(&crate::core::model::Scope::Root(rid), "", &Default::default(), false, &db.field_catalog())?.into_iter().map(|(i, _)| i).filter(|i| !new.contains(i)).collect();
                    }
                    list
                }
            } else if as_copy {
                let target = match chains.get(f) {
                    _ if brought.contains(f) => None,
                    Some(chain) => folder_chain(db, folder, chain.iter().map(String::as_str), Some(&mut made))?,
                    None => folder,
                };
                let clash = if brought.contains(f) { OnClash::Keep } else { clash };
                let name = filesystem::name_of(f);
                let same_existing = skip_identical && !db.had_added(&f.to_string_lossy()) && !brought.contains(f) && clash != OnClash::Skip && identical_there(db, paths, f, &name, target);
                if same_existing {
                    skipped += 1;
                    vec![]
                } else {
                    let incoming = if take { Incoming::Moved(f) } else { Incoming::File(f) };
                    let thumb = if brought.contains(f) { None } else { transfer.get(&crate::core::library::instance::transfer_key(&f.to_string_lossy())).and_then(load_transferred_thumb) };
                    let (id, outcome) = import_one_with_transferred(db, paths, incoming, &name, target, clash, style, None, thumb.as_ref())?;
                    thumb_applied = thumb.is_some();
                    replaced = outcome == Outcome::Replaced;
                    already_in_target = outcome == Outcome::New;
                    if outcome == Outcome::New {
                        copied.insert(f.clone(), id);
                    }
                    if outcome == Outcome::Skipped {
                        skipped += 1;
                        vec![]
                    } else {
                        vec![id]
                    }
                }
            } else {
                std::fs::metadata(f).map_err(|e| e.to_string())?;
                known = crate::core::scan::known_file(db, &db.roots()?, f).is_some();
                crate::core::scan::add_loose_files(db, std::slice::from_ref(f), &scan.companions)?
            })
        };
        let new_ids = match bring() {
            Ok(new_ids) => new_ids,
            Err(e) if goes_on(db, paths, f) => {
                failed.push((f.clone(), why(f, e)));
                vec![]
            }
            Err(e) => return Err(e),
        };
        // a replaced item keeps its own metadata
        let meta = match new_ids.as_slice() {
            _ if brought.contains(f) => None,
            [_] if !replaced => transfer.get(&crate::core::library::instance::transfer_key(&f.to_string_lossy())).cloned().or_else(|| neighbour_metadata(f)),
            _ => None,
        };
        let extra_thumb = if thumb_applied || known { None } else { meta.as_ref().and_then(load_transferred_thumb) };
        let mut place = || -> DbResult<()> {
            let need_folder = if already_in_target || (new_ids.is_empty() && others.is_empty()) {
                None
            } else {
                match chains.get(f) {
                    _ if brought.contains(f) => None,
                    Some(chain) => folder_chain(db, folder, chain.iter().map(String::as_str), Some(&mut made))?,
                    _ => folder,
                }
            };
            if meta.is_some() || need_folder.is_some() {
                db.tx(|db| {
                    if let (Some(m), [id]) = (&meta, new_ids.as_slice()) {
                        if known {
                            fill_incoming(db, *id, m)?;
                        } else {
                            apply_incoming(db, *id, m)?;
                        }
                        if let Some(t) = &extra_thumb {
                            apply_transferred_thumb(db, paths, *id, t)?;
                        }
                    }
                    if let Some(fid) = need_folder {
                        db.add_to_folder(&new_ids, fid)?;
                        db.add_to_folder(&others, fid)?;
                    }
                    Ok(())
                })?;
            }
            Ok(())
        };
        if let Err(e) = place() {
            if !goes_on(db, paths, f) {
                return Err(e);
            }
            failed.push((f.clone(), e));
        }
        done += seen;
        let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let untold: Vec<AssetId> = new_ids.iter().copied().filter(|id| !streamed.contains(id)).collect();
        step(ImportStep { done, total: total.max(done), name: &name, new: &untold, location: None, phase: None });
        ids.extend(new_ids);
        known_ids.extend(others);
    }
    let mut members = HashSet::new();
    for (item, member, p) in &planned {
        let (Some(&i), Some(&m)) = (copied.get(item), copied.get(member)) else { continue };
        // an add cut short may have grouped them already
        if db.group(i, m, &p.role, &p.rule, p.suffix.as_deref(), p.cover).is_ok() || db.items_of(&[m])? == [i] {
            members.insert(m);
        }
    }
    ids.extend(db.rest_added()?);
    let mut listed = HashSet::new();
    ids.retain(|id| !members.contains(id) && listed.insert(*id));
    if take && !cancel.load(Ordering::Relaxed) {
        for f in files {
            if f.is_dir() {
                prune_empty_dirs(f);
            }
        }
    }
    let unread = unread.first().cloned().map(|name| (unread.len(), name));
    Ok(Brought { ids, known: known_ids, skipped, incomplete, unread, removed, failed })
}

/// The library folder at `chain` below `parent`, made where missing; a folder of that name already there is used.
pub(super) fn folder_chain<'a>(db: &Db, parent: Option<i64>, chain: impl IntoIterator<Item = &'a str>, mut made: Option<&mut std::collections::HashMap<(Option<i64>, String), i64>>) -> DbResult<Option<i64>> {
    let mut at = parent;
    for name in chain {
        if name.is_empty() {
            continue;
        }
        let key = (at, name.to_lowercase());
        let id = if let Some(id) = made.as_deref().and_then(|m| m.get(&key).copied()) {
            id
        } else {
            let id = match db.child_folder(at, name)? {
                Some(id) => id,
                None => db.create_folder(name, at)?,
            };
            if let Some(m) = made.as_deref_mut() {
                m.insert(key, id);
            }
            id
        };
        at = Some(id);
    }
    Ok(at)
}
