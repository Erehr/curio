//! Editing items: their fields, names, groups, trash and files.

use crate::core::api::operations::{write, write_for};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::core::api::{file_reply, library_named, read, same_path, with_library, ApiError, ApiResult, Ctx};
use crate::core::db::Db;
use crate::core::library::instance;
use crate::core::library::{changes::Aspect, changes::Changed, changes::Parts};
use crate::core::model::*;
use crate::core::library::edits::{self, FolderArgs};
use crate::core::import::transfer::{package_items, receive_transfer, Delivered, Kept, Sent, TransferPackage, TransferPlan};
use crate::core::library::paths::LibraryPaths;
use crate::core::thumbs;
use crate::core::api::operations::image_type;
use crate::core::api::operations::item_adds::how;
use crate::core::api::operations::unreachable_library;
use crate::core::api::operations::file_missing;
use crate::core::api::operations::base64_bytes;
use crate::core::api::operations::no_file;
use crate::core::api::operations::jobs::may_name;
use crate::core::api::operations::said;
use crate::core::api::operations::done;
use crate::core::api::operations::item_reads::OneItem;
use crate::core::api::operations::uids;
use crate::core::api::operations::folder_uids;
use crate::core::remote::calling;
use crate::core::remote::carrier;
use crate::core::remote::network::Place;
use crate::core::api::operations::FILE_WAIT;
use crate::core::api::operations::job_for;
use crate::core::api::operations::bad;
use crate::core::api::operations::one_id;
use crate::core::api::operations::item_reads::Items;
use crate::core::api::operations::ids_of;
use crate::core::api::operations::not_found;
use crate::core::api::operations::read_checked;
use crate::core::api::operations::either;
use crate::core::api::operations::items_of;
use crate::core::api::operations::ItemRef;

#[derive(Deserialize, JsonSchema)]
pub(super) struct UpdateParams {
    /// One item's id.
    #[serde(default)]
    id: Option<ItemRef>,
    /// Several items' ids, all given the same values.
    #[serde(default)]
    ids: Option<Vec<ItemRef>>,
    #[serde(default)]
    name: Option<String>,
    /// Notes.
    #[serde(default)]
    annotation: Option<String>,
    /// Write `annotation` only to items that have no notes as it is written.
    #[serde(default, rename = "annotationIfEmpty")]
    annotation_if_empty: bool,
    /// Where the item came from.
    #[serde(default)]
    url: Option<String>,
    /// 0 to 5.
    #[serde(default)]
    rating: Option<i64>,
    #[serde(default)]
    favorite: Option<bool>,
    #[serde(default)]
    explicit: Option<bool>,
    /// Custom field key to value; null clears a field.
    #[serde(default)]
    fields: Option<serde_json::Map<String, Value>>,
}

pub(super) fn check_plugin_fields(c: &Ctx, fields: Option<&serde_json::Map<String, Value>>) -> Result<(), ApiError> {
    let (Some(plugin_id), Some(map)) = (c.caller.plugin.as_deref(), fields) else { return Ok(()) };
    if map.is_empty() {
        return Ok(());
    }
    let cat = read(c.host, |db| Ok(db.field_catalog()))?;
    for k in map.keys() {
        if let Some(f) = cat.custom(k) {
            if !crate::core::plugins::may_write_field(plugin_id, f) && !c.caller.write_fields.iter().any(|w| w == k) {
                return Err(ApiError::new("not_allowed", format!("{plugin_id} may not write field '{k}', which belongs to {}", f.owner)));
            }
        }
    }
    Ok(())
}

/// The fields given a value though they aren't indexed: those values are left out, and the answer names them.
pub(super) fn skipped_fields(c: &Ctx, fields: Option<&serde_json::Map<String, Value>>) -> Result<Vec<String>, ApiError> {
    let Some(map) = fields.filter(|m| !m.is_empty()) else { return Ok(vec![]) };
    let cat = read(c.host, |db| Ok(db.field_catalog()))?;
    Ok(map.keys().filter(|k| cat.custom(k).is_some_and(|f| !f.indexed)).cloned().collect())
}

pub(super) fn naming_skipped(mut answer: Value, skipped: Vec<String>) -> Value {
    if !skipped.is_empty() {
        answer["skippedFields"] = json!(skipped);
    }
    answer
}

pub(super) fn item_update(c: &Ctx, p: UpdateParams) -> ApiResult {
    check_plugin_fields(c, p.fields.as_ref())?;
    let skipped = skipped_fields(c, p.fields.as_ref())?;
    let ids = items_of(c, &either(p.id, p.ids)?)?;
    write(c, move |db| {
        if let Some(n) = &p.name {
            edits::set_text(db, &ids, "name", n)?;
        }
        if let Some(n) = &p.annotation {
            let blank = if p.annotation_if_empty { Some(db.without_annotation(&ids)?) } else { None };
            edits::set_text(db, blank.as_ref().unwrap_or(&ids), "annotation", n)?;
        }
        if let Some(n) = &p.url {
            edits::set_text(db, &ids, "url", n)?;
        }
        if let Some(r) = p.rating {
            edits::set_rating(db, &ids, r)?;
        }
        if let Some(v) = p.favorite {
            edits::set_favorite(db, &ids, v)?;
        }
        if let Some(v) = p.explicit {
            edits::set_explicit(db, &ids, v)?;
        }
        edits::set_fields(db, &ids, p.fields.as_ref())?;
        let c = Changed::items(&ids);
        Ok(if p.favorite.is_some() { c.with(Parts::SIDEBAR) } else { c })
    })
    .map(|answer| naming_skipped(answer, skipped))
}

#[derive(Deserialize, JsonSchema)]
struct NewName {
    id: ItemRef,
    name: String,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct RenameItems {
    items: Vec<NewName>,
}

pub(super) fn item_rename(c: &Ctx, p: RenameItems) -> ApiResult {
    let refs: Vec<ItemRef> = p.items.iter().map(|i| i.id.clone()).collect();
    let files = ids_of(c, &refs)?;
    let ids = items_of(c, &refs)?;
    // a file grouped into an item stands for its item, so two ids can name one
    if ids.len() != files.len() {
        return Err(bad("`items` names the same item more than once"));
    }
    let names: Vec<String> = p.items.into_iter().map(|i| i.name).collect();
    write(c, move |db| {
        for (id, name) in ids.iter().zip(&names) {
            db.rename_item(*id, name)?;
        }
        Ok(Changed::items(&ids))
    })
}

/// A tag by name, or by its number in this library.
#[derive(Deserialize, JsonSchema, Clone)]
#[serde(untagged)]
pub(super) enum TagRef {
    Name(String),
    Id(i64),
}

pub(super) fn tag_ids(c: &Ctx, refs: &[TagRef]) -> Result<Vec<i64>, ApiError> {
    read_checked(c, |db| {
        let mut out = Vec::new();
        for r in refs {
            let id = match r {
                TagRef::Name(n) => db.tag_id(n),
                TagRef::Id(i) => db.conn.query_row("SELECT id FROM tags WHERE id = ?", [i], |r| r.get(0)).ok(),
            };
            match id {
                Some(i) => out.push(i),
                None => {
                    let shown = match r {
                        TagRef::Name(n) => n.clone(),
                        TagRef::Id(i) => i.to_string(),
                    };
                    return Ok(Err(not_found(format!("There is no tag {shown}"))));
                }
            }
        }
        Ok(Ok(out))
    })
}

pub(super) fn one_tag(c: &Ctx, r: &TagRef) -> Result<i64, ApiError> {
    Ok(tag_ids(c, std::slice::from_ref(r))?[0])
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct TagItems {
    ids: Vec<ItemRef>,
    /// Tag names.
    tags: Vec<String>,
}

pub(super) fn item_add_tags(c: &Ctx, p: TagItems) -> ApiResult {
    let ids = ids_of(c, &p.ids)?;
    write(c, move |db| edits::add_tags(db, &ids, &p.tags))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct UntagItems {
    ids: Vec<ItemRef>,
    /// Tags by name or number.
    #[serde(default)]
    tags: Vec<TagRef>,
    /// Every tag the items have.
    #[serde(default)]
    all: bool,
}

pub(super) fn item_remove_tags(c: &Ctx, p: UntagItems) -> ApiResult {
    let ids = ids_of(c, &p.ids)?;
    if p.all {
        return write(c, move |db| {
            db.clear_tags(&ids)?;
            Ok(Changed { skip_smart_auto_tags: true, ..Changed::items(&ids) })
        });
    }
    let tags = tag_ids(c, &p.tags)?;
    write(c, move |db| edits::remove_tags(db, &ids, &tags))
}

pub(super) fn folders_exist(c: &Ctx, folders: &[i64]) -> Result<(), ApiError> {
    if folders.is_empty() {
        return Ok(());
    }
    let have: Vec<i64> = read(c.host, |db| Ok(db.folders()?.into_iter().map(|f| f.id).collect()))?;
    match folders.iter().find(|f| !have.contains(f)) {
        Some(f) => Err(not_found(format!("There is no folder {f}"))),
        None => Ok(()),
    }
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct FolderItems {
    ids: Vec<ItemRef>,
    /// Folder ids.
    folders: Vec<i64>,
}

fn folder_items_op(c: &Ctx, p: FolderItems, op: &'static str) -> ApiResult {
    let ids = ids_of(c, &p.ids)?;
    folders_exist(c, &p.folders)?;
    write(c, move |db| {
        for f in &p.folders {
            edits::folder_op(db, op, FolderArgs { id: Some(*f), ids: ids.clone(), ..Default::default() })?;
        }
        Ok(Changed::items(&ids))
    })
}

pub(super) fn item_add_to_folders(c: &Ctx, p: FolderItems) -> ApiResult {
    folder_items_op(c, p, "add")
}

pub(super) fn item_remove_from_folders(c: &Ctx, p: FolderItems) -> ApiResult {
    folder_items_op(c, p, "unadd")
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct MoveToFolder {
    ids: Vec<ItemRef>,
    /// The folder they go to.
    folder: i64,
    /// The folder they leave, with its subfolders; without it they leave every folder they are in.
    #[serde(default)]
    from: Option<i64>,
}

pub(super) fn item_move_to_folder(c: &Ctx, p: MoveToFolder) -> ApiResult {
    let ids = ids_of(c, &p.ids)?;
    folders_exist(c, &[p.folder])?;
    write(c, move |db| edits::folder_op(db, "move_items", FolderArgs { id: Some(p.folder), ids, value: p.from.map(|f| f.to_string()), ..Default::default() }))
}

pub(super) fn item_trash(c: &Ctx, p: Items) -> ApiResult {
    let ids = ids_of(c, &p.ids)?;
    write(c, move |db| edits::trash(db, &ids, true))
}

pub(super) fn item_restore(c: &Ctx, p: Items) -> ApiResult {
    let ids = ids_of(c, &p.ids)?;
    write(c, move |db| edits::trash(db, &ids, false))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct Purge {
    /// Items in the trash.
    #[serde(default)]
    ids: Vec<ItemRef>,
    /// Everything in the trash.
    #[serde(default)]
    all: bool,
}

pub(super) fn item_purge(c: &Ctx, p: Purge) -> ApiResult {
    let ids = if p.all {
        None
    } else if p.ids.is_empty() {
        return Err(bad("Give the `ids` of items in the trash, or `all: true` to empty it"));
    } else {
        let ids = items_of(c, &p.ids)?;
        if !read(c.host, |db| db.all_in_trash(&ids))? {
            return Err(said("bad_request", "errors.trash.notInTrash", Value::Null, "Only items in the trash can be deleted for good; move them to the trash first"));
        }
        Some(ids)
    };
    with_library(c.host, |lib| {
        lib.purge(ids);
        Ok(())
    })?;
    Ok(done())
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct Rotate {
    ids: Vec<ItemRef>,
    /// 0, 90, 180 or 270, clockwise.
    degrees: i64,
}

pub(super) fn item_rotate(c: &Ctx, p: Rotate) -> ApiResult {
    if p.degrees.rem_euclid(90) != 0 {
        return Err(bad("Turn by 0, 90, 180 or 270 degrees"));
    }
    let ids = items_of(c, &p.ids)?;
    write(c, move |db| {
        db.set_rotation(&ids, p.degrees.rem_euclid(360))?;
        Ok(Changed::shown(&ids, Aspect::Metadata))
    })
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct RotateFile {
    id: ItemRef,
    /// Quarter turns clockwise, 1 by default.
    #[serde(default)]
    turns: Option<u32>,
}

pub(super) fn writable(c: &Ctx, id: AssetId) -> Result<Asset, ApiError> {
    let a = read_checked(c, |db| Ok(db.asset(id)?.ok_or_else(|| not_found("No such item"))))?;
    read(c.host, |db| db.require_writable(a.root_id))?;
    Ok(a)
}

pub(super) fn item_rotate_file(c: &Ctx, p: RotateFile) -> ApiResult {
    let id = one_id(c, &p.id)?;
    let a = writable(c, id)?;
    let animated = read(c.host, |db| Ok(db.item_summaries(&[id])?.first().map(|g| g.animated).unwrap_or(false)))?;
    if !crate::core::images::rotate::can_rotate(&a.ext, animated) {
        return Err(said("bad_request", "errors.files.cantRotate", json!({"ext": a.ext}), format!(".{} files can't be turned; JPG, PNG, BMP and still WebP can", a.ext)));
    }
    let turns = p.turns.unwrap_or(1);
    job_for(c, FILE_WAIT, move |db, ctx| {
        crate::core::store::journal::rewrite_with(db, &ctx.paths, id, |a| crate::core::images::rotate::rotate_in_place(std::path::Path::new(&a.abs_path), &a.ext, turns))?;
        Ok(((), Changed::files(&[id])))
    })?;
    Ok(done())
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct ReplaceFile {
    id: ItemRef,
    /// A file of the same kind on this computer, such as another picture for a picture. One of another type gives the item its extension.
    #[serde(default)]
    path: Option<String>,
    /// The new file's contents as base64, or a data: address, for callers that have no file on this computer, such as plugin pages.
    #[serde(default)]
    data: Option<String>,
    /// The type of `data` when it isn't the item's, such as `jpg`.
    #[serde(default)]
    ext: Option<String>,
}

/// The new type of an item whose file one with the extension `ext` is to replace, none when it stays.
pub(super) fn new_type(a: &Asset, ext: &str) -> Result<Option<String>, ApiError> {
    if ext == a.ext {
        return Ok(None);
    }
    let kind = crate::core::formats::kind_for_ext(ext);
    if kind == AssetKind::Other || kind != crate::core::formats::kind_for_ext(&a.ext) {
        return Err(said("bad_request", "errors.files.sameKind", json!({"ext": a.ext}), format!("A .{} file can only be replaced by one of the same kind", a.ext)));
    }
    if a.part_of.is_some() {
        return Err(said("bad_request", "errors.files.groupedType", json!({}), "The type of a grouped file can't change. Split it off first."));
    }
    Ok(Some(ext.to_string()))
}

pub(super) fn item_replace_file(c: &Ctx, p: ReplaceFile) -> ApiResult {
    let id = one_id(c, &p.id)?;
    let a = writable(c, id)?;
    // bytes are written beside the library's other temporary files, then put in place as a file would be
    let (from, temporary, ext) = match (p.path, p.data) {
        (Some(path), None) => {
            may_name(c, std::slice::from_ref(&path))?;
            let from = PathBuf::from(&path);
            if !from.is_file() {
                return Err(no_file(&path));
            }
            let ext = from.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let ext = new_type(&a, &ext)?;
            (from, false, ext)
        }
        (None, Some(data)) => {
            let ext = p.ext.map(|e| new_type(&a, &e.trim_start_matches('.').to_lowercase())).transpose()?.flatten();
            let bytes = base64_bytes(&data)?;
            let tmp = with_library(c.host, |lib| Ok(lib.paths().tmp.clone()))?;
            std::fs::create_dir_all(&tmp).map_err(|e| ApiError::new("failed", e.to_string()))?;
            let file = tmp.join(format!("replace-{}.{}", fastrand::u64(..), ext.as_ref().unwrap_or(&a.ext)));
            std::fs::write(&file, bytes).map_err(|e| ApiError::new("failed", e.to_string()))?;
            (file, true, ext)
        }
        _ => return Err(bad("Give either `path` or `data`")),
    };
    let out = job_for(c, FILE_WAIT, move |db, ctx| {
        let res = crate::core::store::journal::replace_as(db, &ctx.paths, id, &from, ext.as_deref());
        if temporary {
            let _ = std::fs::remove_file(&from);
        }
        res?;
        Ok(((), Changed::files(&[id])))
    });
    out?;
    Ok(done())
}

/// Previews come in steps of this many pixels, so a slightly larger request reuses the one made.
const PREVIEW_STEP: u32 = 256;

#[derive(Deserialize, JsonSchema)]
pub(super) struct PreviewParams {
    /// The item's id.
    id: ItemRef,
    /// The long edge wanted, in pixels; rounded up to a step of 256, from 256 to 8192.
    size: u32,
}

pub(super) fn item_preview_url(c: &Ctx, p: PreviewParams) -> ApiResult {
    let id = one_id(c, &p.id)?;
    let size = p.size.clamp(PREVIEW_STEP, 8192).div_ceil(PREVIEW_STEP) * PREVIEW_STEP;
    let (ok, ext, ver) = read_checked(c, |db| Ok(db.asset(id)?.map(|a| (a.status == crate::core::model::Availability::Ok, a.ext, a.thumb_ver)).ok_or_else(|| not_found("No such item"))))?;
    if !ok {
        return Err(file_missing());
    }
    let url = c.host.page_file(id, &ext).ok_or_else(|| ApiError::new("not_allowed", "Only a plugin's page reads previews by address"))?;
    let base = url.rsplit_once('/').map_or(url.as_str(), |(b, _)| b);
    Ok(json!({ "url": format!("{base}/~preview/{size}?v={ver}") }))
}

pub(super) fn item_file_url(c: &Ctx, p: OneItem) -> ApiResult {
    let id = one_id(c, &p.id)?;
    // judged by the item's state rather than the file this instant, which may be in the middle of being replaced
    let (ok, ext, ver) = read_checked(c, |db| Ok(db.asset(id)?.map(|a| (a.status == crate::core::model::Availability::Ok, a.ext, a.thumb_ver)).ok_or_else(|| not_found("No such item"))))?;
    if !ok {
        return Err(file_missing());
    }
    let url = c.host.page_file(id, &ext).ok_or_else(|| ApiError::new("not_allowed", "Only a plugin's page reads files by address"))?;
    // cache-bust across file rewrites so WebView2 never mixes cached 206 byte ranges from an older file version
    Ok(json!({ "url": format!("{url}?v={ver}") }))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct SetThumbnail {
    ids: Vec<ItemRef>,
    /// A picture file on this computer.
    #[serde(default)]
    path: Option<String>,
    /// A picture as base64, or a data: address.
    #[serde(default)]
    data: Option<String>,
}

pub(super) fn item_set_thumbnail(c: &Ctx, p: SetThumbnail) -> ApiResult {
    let t = match (&p.path, &p.data) {
        (Some(path), _) => may_name(c, std::slice::from_ref(path)).and_then(|_| thumbs::custom_thumbnail_from_path(std::path::Path::new(path)).map_err(|e| bad(format!("Couldn't read {path} as a picture: {e}"))))?,
        (None, Some(d)) => thumbs::custom_thumbnail_from_bytes(&base64_bytes(d)?).map_err(|e| bad(format!("`data` isn't a picture: {e}")))?,
        (None, None) => return Err(bad("Give a picture as `path` or `data`")),
    };
    let ids = items_of(c, &p.ids)?;
    let paths = with_library(c.host, |lib| Ok(lib.paths().clone()))?;
    write(c, move |db| edits::custom_thumbnail(db, &paths, &ids, &t))
}

pub(super) fn item_refresh_thumbnail(c: &Ctx, p: Items) -> ApiResult {
    let ids = items_of(c, &p.ids)?;
    let paths = with_library(c.host, |lib| Ok(lib.paths().clone()))?;
    let r = write(c, move |db| edits::automatic_thumbnail(db, &paths, &ids))?;
    with_library(c.host, |lib| {
        lib.kick_thumbs();
        Ok(())
    })?;
    Ok(r)
}

pub(super) fn item_refresh_palette(c: &Ctx, p: Items) -> ApiResult {
    let ids = items_of(c, &p.ids)?;
    let (paths, ctx) = with_library(c.host, |lib| Ok((lib.paths().clone(), lib.ctx.clone())))?;
    let thumbs: Vec<(i64, i64, PathBuf)> = read(c.host, |db| Ok(db.assets(&ids)?.into_iter().map(|a| (a.id, a.thumb_ver, db.thumb_file(&paths.thumbs, &paths.artwork, &a.uid, a.thumb_ver))).collect()))?;
    std::thread::spawn(move || {
        // the names of chosen and older thumbnails don't say their format, so it is read from the bytes
        let palettes: Vec<(i64, i64, Vec<PaletteColor>)> = thumbs
            .into_iter()
            .filter_map(|(id, ver, p)| {
                let img = image::load_from_memory(&std::fs::read(p).ok()?).ok()?;
                Some((id, ver, crate::core::images::color::palette_from_rgba(img.to_rgba8().as_raw())))
            })
            .collect();
        ctx.write(move |db, _| {
            let mut applied = Vec::new();
            for (id, ver, palette) in &palettes {
                if db.set_palette_at(*id, *ver, palette)? {
                    applied.push(*id);
                }
            }
            Ok(Changed::shown(&applied, Aspect::Palette))
        });
    });
    Ok(json!({"success": true, "queued": true}))
}

pub(super) fn item_duplicate(c: &Ctx, p: Items) -> ApiResult {
    let ids = ids_of(c, &p.ids)?;
    let (style, lp) = with_library(c.host, |lib| Ok((lib.settings().name_suffix, lib.paths().clone())))?;
    let plan = read(c.host, |db| {
        let list = db.assets(&db.items_of(&ids)?)?;
        let metas = crate::core::export::transfer_json(db, Some(&lp), &list);
        let mut out = Vec::new();
        for (a, (_, meta)) in list.into_iter().zip(metas) {
            let folders: Vec<i64> = db.asset_folders(a.id)?.into_iter().map(|f| f.id).collect();
            out.push((PathBuf::from(&a.abs_path), meta, folders, a.id));
        }
        Ok(out)
    })?;
    let made = job_for(c, FILE_WAIT, move |db, _| {
        let mut made = Vec::new();
        for (src, meta, folders, from) in &plan {
            let id = crate::core::import::duplicate_one(db, &lp, *from, src, &crate::core::system::filesystem::name_of(src), meta, folders, style)?;
            made.push(id);
        }
        let out = uids(db, &made)?;
        Ok((out, Changed::added(&made, "duplicate")))
    })?;
    Ok(json!({"success": true, "ids": made}))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct ToLibrary {
    ids: Vec<ItemRef>,
    /// The library they go to: its id from library.list, its folder or its name. One of another computer in the list of Network libraries goes by its id or name.
    to: String,
    /// Moving: keys of the fields whose values may be lost where that library has no field to hold them. Items with other such values stay.
    #[serde(default)]
    drop_fields: Vec<String>,
}

/// Resolve and check the destination library before reading files or packaging a transfer.
pub(super) fn resolve_transfer_target(c: &Ctx, to: &str) -> Result<PathBuf, ApiError> {
    let target = match library_named(c.host, c.caller, to) {
        Err(e) if e.code == "unknown_library" => return calling::named(c.caller, to).unwrap_or(Err(e)),
        found => found?,
    };
    if c.host.library().is_some_and(|m| same_path(&m, &target.path)) {
        return Err(said("bad_request", "errors.library.alreadyThere", Value::Null, "The items are already in that library"));
    }
    if !instance::is_library(&target.path) {
        return Err(unreachable_library(&target));
    }
    Ok(target.path)
}

/// Has items, or with `folders` all in them or of those only the items, brought to a library of another computer, and answers what became of them. They go on their way without the caller when that computer stops answering.
pub(super) fn send_over_network(c: &Ctx, to: PathBuf, items: Option<Vec<AssetId>>, folders: &[i64], drop_fields: Vec<String>, moving: bool) -> ApiResult {
    let (items, folders) = read(c.host, |db| Ok((items.map(|ids| uids(db, &ids)).transpose()?, folder_uids(db, folders)?)))?;
    let from = c.host.library().ok_or_else(|| ApiError::new("library_closed", "The library closed"))?;
    let got = carrier::carry(carrier::Asked { from, to, items, folders, into: None, moving, drop_fields, by_itself: None })?;
    let kept = got["kept"].as_array().cloned().unwrap_or_default();
    if let Some(e) = got["error"].as_str().filter(|_| kept.is_empty()) {
        return Err(ApiError { code: "failed".into(), message: e.into(), said: serde_json::from_value(got["said"].clone()).unwrap_or_default() });
    }
    if got["count"] == 0 && !kept.is_empty() && kept.iter().all(|k| k["reason"] == "failed") {
        return Err(ApiError { code: "failed".into(), message: kept[0]["error"].as_str().unwrap_or_default().into(), said: serde_json::from_value(kept[0]["said"].clone()).unwrap_or_default() });
    }
    let kept: Vec<Value> = kept.into_iter().map(|mut k| { k.as_object_mut().map(|k| k.remove("said")); k }).collect();
    Ok(json!({"success": kept.is_empty() && got["keptFolders"] == json!([]), "count": got["count"], "folders": got["folders"], "kept": kept, "keptFolders": got["keptFolders"]}))
}

/// Send a built `TransferPackage` to another library (open or closed), waiting until every file is copied and verified.
pub(super) fn deliver_transfer(c: &Ctx, target_path: &std::path::Path, pkg: &TransferPackage) -> Result<Delivered, ApiError> {
    match instance::holder(target_path) {
        Some(h) => {
            let body = serde_json::to_value(pkg).map_err(|e| ApiError::new("failed", e.to_string()))?;
            let reply = instance::tell_long(&h, "transfer", &body).map_err(|e| ApiError::new("busy", e))?;
            if reply["ok"] != true {
                let msg = reply["error"].as_str().unwrap_or("The destination library didn't finish the transfer");
                return Err(ApiError::new("failed", msg));
            }
            serde_json::from_value(reply).map_err(|e| ApiError::new("failed", e.to_string()))
        }
        None => {
            // nobody has it open: hold it just long enough to add the folders and files
            let _lock = match instance::acquire(target_path, &c.host.me())? {
                instance::Acquired::Mine(l) => l,
                instance::Acquired::Elsewhere(_) => return Err(said("busy", "errors.library.opening", Value::Null, "That library is being opened; try again")),
            };
            let lp = crate::core::library::paths::LibraryPaths::new(target_path, None);
            lp.ensure().map_err(|e| e.to_string())?;
            let mut db = Db::open(&lp.db)?;
            db.repoint_managed_root(&lp.managed.to_string_lossy())?;
            crate::core::import::managed_root(&db, &lp)?;
            let style = db.name_suffix();
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let got = receive_transfer(&mut db, &lp, pkg, style, &Default::default(), &|_, _, _| {}, &cancel)?;
            if got.delivered.folders > 0 || db.store_dirty_any() {
                let entries = crate::core::store::disk::Entries::of(&lp.managed);
                let _ = crate::core::store::sync::sync(&mut db, &lp, entries, style, 10_000);
            }
            Ok(got.delivered)
        }
    }
}

/// Why items didn't go, as the answer lists them.
pub(super) fn kept_json(c: &Ctx, plan: &TransferPlan, kept: &[Kept], changed: &[AssetId]) -> Result<Vec<Value>, ApiError> {
    let of = |id: AssetId, reason: &str| (id, reason.to_string(), None, None);
    let mut list: Vec<(AssetId, String, Option<Vec<String>>, Option<String>)> = kept.iter().filter_map(|k| plan.sent.get(k.index).map(|s| (s.id, k.reason.clone(), (!k.fields.is_empty()).then(|| k.fields.clone()), k.error.clone()))).collect();
    list.extend(changed.iter().map(|&id| of(id, "changed")));
    let names: HashMap<AssetId, (String, String)> = read(c.host, |db| Ok(db.assets(&list.iter().map(|k| k.0).collect::<Vec<_>>())?.into_iter().map(|a| (a.id, (a.uid, a.name))).collect()))?;
    Ok(list
        .into_iter()
        .filter_map(|(id, reason, fields, error)| {
            let (uid, name) = names.get(&id)?;
            let mut v = json!({"id": uid, "name": name, "reason": reason});
            if let Some(f) = fields {
                v["fields"] = json!(f);
            }
            if let Some(e) = error {
                v["error"] = json!(e);
            }
            Some(v)
        })
        .collect())
}

/// Deliver a packed transfer; a move then removes what arrived whole and hasn't changed here since it was packed.
pub(super) fn send_transfer(c: &Ctx, target_path: &std::path::Path, paths: LibraryPaths, plan: TransferPlan, then_remove: bool) -> Result<(Delivered, Vec<Value>), ApiError> {
    let mut got = deliver_transfer(c, target_path, &plan.package)?;
    let mut changed = Vec::new();
    if then_remove {
        let arrived: HashSet<usize> = got.arrived.iter().copied().collect();
        let sent: Vec<Sent> = plan.sent.iter().enumerate().filter(|(i, _)| arrived.contains(i)).map(|(_, s)| s.clone()).collect();
        let mut folders = plan.folders.clone();
        for &i in &got.lacking {
            folders.get_mut(i).map(|f| f.1.clear());
        }
        let removed = write_for(c, move |db| edits::remove_transferred(db, &paths, &sent, &folders, false))?;
        got.count = removed.gone.len();
        changed = removed.changed;
    }
    let kept = kept_json(c, &plan, &got.kept, &changed)?;
    // nothing went and the reason is an error, not a choice to make
    if got.count == 0 && changed.is_empty() && !got.kept.is_empty() && got.kept.iter().all(|k| k.reason == "failed") {
        return Err(ApiError::new("failed", got.kept[0].error.clone().unwrap_or_default()));
    }
    Ok((got, kept))
}

fn send_to_library(c: &Ctx, p: ToLibrary, then_remove: bool) -> ApiResult {
    let target_path = resolve_transfer_target(c, &p.to)?;
    let ids = items_of(c, &p.ids)?;
    if ids.is_empty() {
        return Ok(json!({"success": true, "count": 0, "kept": []}));
    }
    if Place::of(&target_path).is_some() {
        let mut got = send_over_network(c, target_path, Some(ids), &[], p.drop_fields, then_remove)?;
        if let Some(g) = got.as_object_mut() {
            g.remove("folders");
            g.remove("keptFolders");
        }
        return Ok(got);
    }
    let paths = with_library(c.host, |lib| Ok(lib.paths().clone()))?;
    let mut plan = read_checked(c, |db| Ok(package_items(db, &paths, &ids, then_remove, how(c)).map_err(|s| ApiError::said("failed", s))))?;
    plan.package.drop_fields = p.drop_fields;
    let (got, kept) = send_transfer(c, &target_path, paths, plan, then_remove)?;
    Ok(json!({"success": kept.is_empty(), "count": got.count, "kept": kept}))
}

pub(super) fn item_copy_to_library(c: &Ctx, p: ToLibrary) -> ApiResult {
    send_to_library(c, p, false)
}

pub(super) fn item_move_to_library(c: &Ctx, p: ToLibrary) -> ApiResult {
    send_to_library(c, p, true)
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct Export {
    ids: Vec<ItemRef>,
    /// A folder on this computer; made when missing. Files already there are kept, the copies get numbered names.
    folder: String,
    /// The files grouped into each item go too; true unless set.
    #[serde(default)]
    members: Option<bool>,
}

pub(super) fn item_export(c: &Ctx, p: Export) -> ApiResult {
    let ids = items_of(c, &p.ids)?;
    let dir = PathBuf::from(&p.folder);
    std::fs::create_dir_all(&dir).map_err(|e| bad(format!("Couldn't make {}: {e}", dir.display())))?;
    let with_members = p.members.unwrap_or(true);
    let files: Vec<PathBuf> = read(c.host, |db| {
        let mut files: Vec<PathBuf> = ids.iter().filter_map(|i| db.abs_path(*i)).collect();
        // a grouped file that is missing stays behind; a missing item is an error, as before
        if with_members {
            let members: Vec<AssetId> = db.with_members(&ids)?.into_iter().skip(ids.len()).collect();
            files.extend(members.iter().filter_map(|i| db.abs_path(*i)).filter(|p| p.is_file()));
        }
        Ok(files)
    })?;
    let style = with_library(c.host, |lib| Ok(lib.settings().name_suffix))?;
    for f in &files {
        let base = crate::core::system::filesystem::name_of(f);
        let dest = dir.join(&base);
        crate::core::store::disk::copy_no_clobber(f, &dest, |n| style.apply(&base, n)).map_err(|e| format!("copy {}: {e}", f.display()))?;
    }
    Ok(json!({"success": true, "count": ids.len()}))
}

pub(super) fn item_thumbnail(c: &Ctx, p: OneItem) -> ApiResult {
    let id = one_id(c, &p.id)?;
    let paths = with_library(c.host, |lib| Ok(lib.paths().clone()))?;
    let path = read_checked(c, |db| Ok(db.asset(id)?.map(|a| db.thumb_file(&paths.thumbs, &paths.artwork, &a.uid, a.thumb_ver)).ok_or_else(|| not_found("No such item"))))?;
    let mut head = [0u8; 12];
    let n = std::fs::File::open(&path).and_then(|mut f| std::io::Read::read(&mut f, &mut head)).map_err(|_| not_found("This item has no thumbnail yet"))?;
    Ok(file_reply(&path, image_type(&head[..n])))
}

pub(super) fn item_file(c: &Ctx, p: OneItem) -> ApiResult {
    let id = one_id(c, &p.id)?;
    let (path, ext) = read_checked(c, |db| Ok(db.asset(id)?.map(|a| (db.abs_path(id), a.ext)).ok_or_else(|| not_found("No such item"))))?;
    match path.filter(|p| p.is_file()) {
        Some(p) => Ok(file_reply(&p, mime_for_ext(&ext))),
        None => Err(file_missing()),
    }
}
