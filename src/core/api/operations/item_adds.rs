//! Adding items: from files, bytes and addresses, as jobs a caller follows.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::core::api::{read, with_library, ApiError, ApiResult, CallerKind, Ctx, PageWrite};
use crate::core::db::{Db, DbResult};
use crate::core::library::{changes::Changed, changes::Parts, Ctx as LibCtx, LibEvent};
use crate::core::model::*;
use crate::core::said::Said;
use crate::core::library::edits::{self};
use crate::core::store::{OnClash, SuffixStyle};
use crate::core::import::downloads;
use crate::core::api::operations::item_edits::{check_plugin_fields, naming_skipped, new_type, skipped_fields, writable};
use crate::core::api::operations::job_for;
use crate::core::api::operations::no_file;
use crate::core::api::operations::not_found;
use crate::core::api::operations::read_checked;
use crate::core::api::operations::one_id;
use crate::core::api::operations::ItemRef;
use crate::core::api::operations::WRITE_WAIT;
use crate::core::api::operations::base64_bytes;
use crate::core::api::operations::URL_WAIT;
use crate::core::api::operations::uids;
use crate::core::api::operations::FILE_WAIT;
use crate::core::api::operations::item_edits::folders_exist;
use crate::core::api::operations::jobs::may_name;
use crate::core::api::operations::bad;

/// Where new items go and what they get.
#[derive(Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct Placing {
    /// Folders to put the new items in.
    #[serde(default)]
    folders: Vec<i64>,
    /// Tags for the new items; new names are created.
    #[serde(default)]
    tags: Vec<String>,
    /// Notes for the new items.
    #[serde(default)]
    annotation: Option<String>,
    /// Where the new items came from, such as the page a video was downloaded from.
    #[serde(default)]
    source_url: Option<String>,
    /// 0 to 5.
    #[serde(default)]
    rating: Option<i64>,
    /// Mark the new items as favorites.
    #[serde(default)]
    favorite: Option<bool>,
    /// Mark the new items as explicit.
    #[serde(default)]
    explicit: Option<bool>,
    /// Custom field values by key.
    #[serde(default)]
    fields: Option<serde_json::Map<String, Value>>,
    /// Names this add: a second call with the same id within ten minutes answers what the first did (`queued` while it runs), with `repeat: true`, and adds nothing. Up to 128 characters.
    #[serde(default)]
    request_id: Option<String>,
}

impl Placing {
    /// The import itself puts items in the first folder, so their files land in its place in the library's store.
    fn first(&self) -> Option<i64> {
        self.folders.first().copied()
    }

    fn apply(&self, db: &Db, ids: &[AssetId]) -> DbResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        for f in self.folders.iter().skip(1) {
            db.add_to_folder(ids, *f)?;
        }
        if !self.tags.is_empty() {
            db.add_tags(ids, &self.tags)?;
        }
        if let Some(a) = self.annotation.as_deref().filter(|a| !a.is_empty()) {
            db.set_annotation(ids, a)?;
        }
        if let Some(u) = self.source_url.as_deref().filter(|u| !u.is_empty()) {
            edits::set_text(db, ids, "url", u)?;
        }
        if let Some(r) = self.rating {
            edits::set_rating(db, ids, r)?;
        }
        if let Some(v) = self.favorite {
            edits::set_favorite(db, ids, v)?;
        }
        if let Some(v) = self.explicit {
            edits::set_explicit(db, ids, v)?;
        }
        edits::set_fields(db, ids, self.fields.as_ref())
    }

    /// For a URL handler's program, which adds the items itself.
    fn json(&self) -> Value {
        json!({ "folders": self.folders, "tags": self.tags, "annotation": self.annotation, "sourceUrl": self.source_url, "rating": self.rating, "favorite": self.favorite, "explicit": self.explicit, "fields": self.fields })
    }
}

fn saved(ctx: &LibCtx, names: &[String]) {
    match names {
        [] => {}
        [one] => ctx.send(LibEvent::Done(Said::new("results.saved.one", json!({"name": one}), format!("Saved {one}")))),
        many => ctx.send(LibEvent::Done(Said::new("results.saved.many", json!({"count": many.len()}), format!("Saved {} items", many.len())))),
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct PathsParams {
    /// Files or folders on this computer.
    pub(super) paths: Vec<String>,
    /// Copy folders into the library too, instead of making them locations; files outside the locations are always copied.
    #[serde(default)]
    pub(super) copy: bool,
    /// Move files or folders into the library instead of copying them; empty source folders are removed afterwards. Files alone are answered once they are in, with the ids and an error for each that couldn't be moved.
    #[serde(default, rename = "move")]
    pub(super) take: bool,
    /// When a copied file's name is taken in its folder: keep both (default), replace or skip.
    #[serde(default)]
    pub(super) on_clash: Option<String>,
    /// Skip files whose name and content already match an item in the target folder, even when onClash is keep or replace.
    #[serde(default)]
    pub(super) skip_identical: bool,
    /// Answer once the items are in, with their ids, waiting up to two minutes, instead of at once.
    #[serde(default)]
    pub(super) wait: bool,
    #[serde(flatten)]
    pub(super) place: Placing,
}

pub(super) fn item_add_from_paths(c: &Ctx, p: PathsParams) -> ApiResult {
    if p.paths.is_empty() {
        return Err(bad("No paths given"));
    }
    may_name(c, &p.paths)?;
    once(c, p.place.request_id.clone(), skipped_fields(c, p.place.fields.as_ref())?, |req| add_paths_once(c, p, req))
}

/// Internal import of a file Curio created itself (e.g. `archive.create`), bypassing `files.outside`.
pub(super) fn add_paths_trusted(c: &Ctx, p: PathsParams) -> ApiResult {
    once(c, p.place.request_id.clone(), skipped_fields(c, p.place.fields.as_ref())?, |req| add_paths_once(c, p, req))
}

fn add_paths_once(c: &Ctx, p: PathsParams, req: Option<crate::core::api::requests::Request>) -> ApiResult {
    let clash: OnClash = match &p.on_clash {
        Some(s) => serde_json::from_value(json!(s)).map_err(|_| bad(format!("Unknown onClash {s}: keep, replace or skip")))?,
        None => OnClash::Keep,
    };
    folders_exist(c, &p.place.folders)?;
    check_plugin_fields(c, p.place.fields.as_ref())?;
    check_values(c, p.place.fields.as_ref())?;
    let mut paths: Vec<PathBuf> = p.paths.iter().map(PathBuf::from).collect();
    // what was moved in before this add was cut short is no longer there
    let had = req.as_ref().map_or(Ok(vec![]), |r| read(c.host, |db| r.had(db)))?;
    paths.retain(|p| p.exists() || !had.iter().any(|f| f.starts_with(p)));
    // a caller handing over files hears what came of each; the window shows its moves as they go
    if p.take && c.caller.kind != CallerKind::Window && !paths.iter().any(|f| f.is_dir()) {
        let same = p.skip_identical;
        return import_job(c, FILE_WAIT, p.place, req, move |db, _, lp, style, folder| {
            let mut made = Made::default();
            for f in &paths {
                let name = crate::core::system::filesystem::name_of(f);
                let one = crate::core::import::check_movable(db, lp, std::slice::from_ref(f)).and_then(|_| {
                    if same && !db.had_added(&f.to_string_lossy()) && crate::core::import::identical_there(db, lp, f, &name, folder) {
                        return Ok(None);
                    }
                    let (id, outcome) = crate::core::import::import_one(db, lp, crate::core::import::Incoming::Moved(f), &name, folder, clash, style, None)?;
                    Ok((outcome != crate::core::import::Outcome::Skipped).then_some(id))
                });
                match one {
                    Ok(Some(id)) => made.items.push((id, name)),
                    Ok(None) => {}
                    Err(e) => made.errors.push(format!("{}: {}", f.display(), crate::core::import::why(f, e))),
                }
            }
            made.items.extend(moved_before(db));
            made
        });
    }
    let first = p.place.first();
    let place = p.place;
    let how = how(c);
    let (tx, rx) = crossbeam_channel::bounded::<ApiResult>(1);
    let wait = p.wait;
    let after = Box::new(move |db: &Db, new: &[AssetId], known: &[AssetId]| {
        for f in place.folders.iter().skip(1).filter(|_| !known.is_empty()) {
            db.add_to_folder(known, *f)?;
        }
        place.apply(db, new)
    });
    let follow = req.clone();
    let before = Box::new(move |db: &Db| follow.map_or(Ok(()), |r| r.follow(db)));
    // an import dropped before it ran, as the library closed, frees its id too
    let pending = Pending(req);
    let ended = Box::new(move |db: &Db, got: edits::Imported| {
        let ids = uids(db, &got.ids).unwrap_or_default();
        let answer = match (got.errors, got.unplaced) {
            // a repeat goes on with the rest
            _ if got.cut => Err(ApiError::new("library_closed", CLOSED)),
            _ if got.cancelled => Err(ApiError::new("failed", format!("The import was cancelled in Curio after {} of its items were added", ids.len()))),
            (errors, _) if ids.is_empty() && !errors.is_empty() => Err(ApiError::new("failed", errors.join("\n"))),
            (errors, Some(e)) => {
                if let Some(r) = &pending.0 {
                    r.done_in(db, &json!({"success": false, "ids": ids, "errors": errors.into_iter().chain([e.clone()]).collect::<Vec<_>>()}));
                }
                Err(unplaced(&e))
            }
            (errors, None) if errors.is_empty() => Ok(json!({"success": true, "ids": ids})),
            (errors, None) => Ok(json!({"success": true, "ids": ids, "errors": errors})),
        };
        match (&pending.0, &answer) {
            (Some(r), Ok(v)) => r.done_in(db, v),
            (Some(r), Err(_)) => r.forget(),
            _ => {}
        }
        let _ = tx.send(answer);
    });
    with_library(c.host, |lib| edits::add_paths(lib, paths, p.copy || p.take, p.take, p.skip_identical, first, clash, Some(before), Some(after), Some(ended), how))?;
    if !wait {
        return Ok(json!({"success": true, "queued": true}));
    }
    match rx.recv_timeout(FILE_WAIT) {
        Ok(answer) => answer,
        Err(crossbeam_channel::RecvTimeoutError::Timeout) => Ok(json!({"success": true, "queued": true})),
        Err(_) => Err(ApiError::new("library_closed", CLOSED)),
    }
}

const CLOSED: &str = "The library closed before the work was done";

/// What an add that is made again had moved in before it was cut short, with their names.
fn moved_before(db: &Db) -> Vec<(AssetId, String)> {
    db.rest_added().and_then(|ids| db.assets(&ids)).unwrap_or_default().into_iter().map(|a| (a.id, a.name)).collect()
}

/// Frees a request id that never got an answer.
struct Pending(Option<crate::core::api::requests::Request>);

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(r) = &self.0 {
            r.forget();
        }
    }
}

fn unplaced(e: &str) -> ApiError {
    ApiError::new("failed", format!("Added, but couldn't place the new items: {e}"))
}

/// Refuses values no field takes before any file is touched.
fn check_values(c: &Ctx, fields: Option<&serde_json::Map<String, Value>>) -> Result<(), ApiError> {
    let Some(map) = fields.filter(|m| !m.is_empty()) else { return Ok(()) };
    let cat = read(c.host, |db| Ok(db.field_catalog()))?;
    for (k, v) in map.iter().filter(|(_, v)| !v.is_null()) {
        let f = cat.custom(k).ok_or_else(|| bad(format!("unknown field {k}")))?;
        // left out as it is saved, so its value doesn't matter
        if f.indexed {
            crate::core::db::fields::typed_values(f, &crate::core::plugins::run::json_to_raw(v)).map_err(bad)?;
        }
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct UrlsParams {
    /// Addresses of images, files or web pages.
    urls: Vec<String>,
    /// A name for the item, when only one address is given.
    #[serde(default)]
    name: Option<String>,
    /// Hand addresses a plugin takes over (its `downloaders`, unless `as` is file or link, or `urls` in plugin.json) to that plugin; true unless set to false. A plugin's own addresses never come back to it.
    #[serde(default)]
    handlers: Option<bool>,
    /// Force a specific active downloader plugin by `"<plugin>/<id>"`, handling any address regardless of its declared domains or patterns.
    #[serde(default)]
    downloader: Option<String>,
    /// Fetch title, thumbnail and size only, parking each item paused in the Downloads window until started.
    #[serde(default)]
    probe: bool,
    /// Sent as the `Referer` of each download, as the page that showed the file would; http and https only.
    #[serde(default)]
    referer: Option<String>,
    /// `auto` (unless set): a file, except that an address that looks like a page is asked first and kept as a link unless it answers with a picture, video, sound, PDF or archive. `file` always downloads, `link` never does.
    #[serde(default, rename = "as")]
    save_as: Option<String>,
    /// A downloaded file whose bytes the library already holds, or a link to an address the library already has a link to: `keep` it (unless set), `skip` it, or keep it and `tell`; the answer's `duplicates` lists `{ id, of }`, or `{ of, skipped: true }`.
    #[serde(default, rename = "onDuplicate")]
    on_duplicate: Option<String>,
    /// Wait for the downloads, up to a minute, and answer what they added (unless set to false, and never for a downloader plugin's or with `probe`); with false the answer is `queued` at once, and `items.added` tells of each item with this call's `requestId`.
    #[serde(default)]
    wait: Option<bool>,
    /// A `Cookie` header for each download, as the browser sends it to that site: sent to the address's own host only, never to one a redirect leads to, and never stored. Not for plugins.
    #[serde(default)]
    cookies: Option<String>,
    /// Structured browser cookies for each download (domain, path, secure, expires, name, value): held in memory only and materialized as a temporary Netscape `cookies.txt` for downloader plugins with the `cookies` permission. Not for plugins.
    #[serde(default, rename = "cookieJar")]
    cookie_jar: Option<Vec<downloads::CookieEntry>>,
    /// The `User-Agent` of each download, such as the browser's own.
    #[serde(default, rename = "userAgent")]
    user_agent: Option<String>,
    /// With one address in `urls`: other addresses of the same file, such as larger versions, tried in order before it; the first that answers with a file is kept.
    #[serde(default)]
    alternates: Vec<String>,
    /// With one address in `urls`: a custom thumbnail as base64 or a `data:` picture, scaled to a thumbnail; applied as the item is created so background link previews aren't fetched.
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(flatten)]
    place: Placing,
}

fn parse_thumbnail(data: Option<&str>) -> Result<Option<std::sync::Arc<crate::core::thumbs::CustomThumb>>, ApiError> {
    let Some(d) = data else { return Ok(None) };
    let bytes = base64_bytes(d)?;
    let t = crate::core::thumbs::custom_thumbnail_from_bytes(&bytes).map_err(|e| bad(format!("`thumbnail` isn't a picture: {e}")))?;
    Ok(Some(std::sync::Arc::new(t)))
}

/// Where new items came from, for `items.added`.
pub(super) fn how(c: &Ctx) -> &'static str {
    if c.caller.kind == CallerKind::Window {
        "window"
    } else {
        "api"
    }
}

/// What an import made: items with a name for the window's message, errors, and duplicates found (the item made, none when skipped, and the item it duplicates).
#[derive(Default)]
struct Made {
    items: Vec<(AssetId, String)>,
    errors: Vec<String>,
    dups: Vec<(Option<AssetId>, AssetId)>,
}

impl Made {
    fn one(r: DbResult<(Option<AssetId>, Option<AssetId>)>, name: String) -> Self {
        match r {
            Ok((id, of)) => Made { items: id.map(|i| (i, name)).into_iter().collect(), errors: vec![], dups: of.map(|o| (id, o)).into_iter().collect() },
            Err(e) => Made { errors: vec![e], ..Default::default() },
        }
    }
}

/// `onDuplicate`, for adds that bring a file.
fn on_duplicate(v: Option<&str>) -> Result<edits::OnDuplicate, ApiError> {
    match v.unwrap_or("keep") {
        "keep" => Ok(edits::OnDuplicate::Keep),
        "skip" => Ok(edits::OnDuplicate::Skip),
        "tell" => Ok(edits::OnDuplicate::Tell),
        other => Err(bad(format!("`onDuplicate` is keep, skip or tell, not {other}"))),
    }
}

/// An add named by `requestId` runs once: a repeat gets the first one's answer. Each answer names the fields `skipped`.
fn once(c: &Ctx, request_id: Option<String>, skipped: Vec<String>, f: impl FnOnce(Option<crate::core::api::requests::Request>) -> ApiResult) -> ApiResult {
    let req = match crate::core::api::requests::begin(c, request_id.as_deref())? {
        crate::core::api::requests::Begun::Repeat(v) => return Ok(naming_skipped(v, skipped)),
        crate::core::api::requests::Begun::Fresh(r) => r,
    };
    let out = f(req.clone());
    if let Some(r) = &req {
        r.finish(&out);
    }
    out.map(|answer| naming_skipped(answer, skipped))
}

/// Imports on the scanner thread; the answer is kept for `req` once the job ends, however long the call waited.
fn import_job(c: &Ctx, wait: Duration, place: Placing, req: Option<crate::core::api::requests::Request>, f: impl FnOnce(&mut Db, &LibCtx, &crate::core::library::paths::LibraryPaths, crate::core::store::SuffixStyle, Option<i64>) -> Made + Send + 'static) -> ApiResult {
    folders_exist(c, &place.folders)?;
    check_plugin_fields(c, place.fields.as_ref())?;
    check_values(c, place.fields.as_ref())?;
    let (tx, rx) = crossbeam_channel::bounded(1);
    let how = how(c);
    // a caller outside Curio has no window to say what failed
    let outside = c.caller.kind == CallerKind::Web;
    // one that fails, or is dropped as the library closes, frees its id
    let pending = Pending(req);
    with_library(c.host, |lib| {
        let style = lib.settings().name_suffix;
        let lp = lib.paths().clone();
        lib.job(move |db, ctx| {
            let before = db.list_sizes()?;
            if let Some(r) = &pending.0 {
                r.follow(db)?;
            }
            let made = f(db, ctx, &lp, style, place.first());
            let ids: Vec<AssetId> = made.items.iter().map(|m| m.0).collect();
            // the reader tells of the pages it adds itself
            let (answer, mut changed) = settle(db, ctx, &place, &made, how, how != "window", before)?;
            if outside {
                let piece = piece_of(db, &place, &made, &answer);
                if let Some(n) = crate::core::import::notices::of_rest(ctx.paths.root.clone(), &[(piece, None)]) {
                    crate::core::import::notices::post(n);
                }
            }
            if let Some(r) = &pending.0 {
                // once something was added, a repeat must not add it again, even when placing it failed
                match &answer {
                    Ok(v) => r.done_in(db, v),
                    Err(e) if !ids.is_empty() => r.done_in(db, &json!({"success": false, "ids": uids(db, &ids).unwrap_or_default(), "errors": [e.message]})),
                    Err(_) => {}
                }
            }
            let _ = tx.send(answer);
            changed.request = pending.0.as_ref().map(|r| r.id.clone());
            Ok(changed)
        });
        lib.kick_thumbs();
        Ok(())
    })?;
    match rx.recv_timeout(wait) {
        Ok(answer) => answer,
        Err(crossbeam_channel::RecvTimeoutError::Timeout) => Ok(json!({"success": true, "queued": true})),
        Err(_) => Err(ApiError::new("library_closed", CLOSED)),
    }
}

/// Places what an import made, with a notice of it if `tell`: the call's answer, and the change to publish.
fn settle(db: &mut Db, ctx: &LibCtx, place: &Placing, made: &Made, how: &'static str, tell: bool, before: (i64, i64)) -> DbResult<(ApiResult, Changed)> {
    let ids: Vec<AssetId> = made.items.iter().map(|m| m.0).collect();
    let placed = db.tx(|db| place.apply(db, &ids));
    if tell {
        saved(ctx, &made.items.iter().map(|m| m.1.clone()).collect::<Vec<_>>());
    }
    let one = |id: AssetId| uids(db, &[id]).ok().and_then(|u| u.into_iter().next());
    let dups: Vec<Value> = made.dups.iter().filter_map(|(id, of)| Some(match id { Some(i) => json!({"id": one(*i)?, "of": one(*of)?}), None => json!({"of": one(*of)?, "skipped": true}) })).collect();
    let answer = match (ids.is_empty() && !made.errors.is_empty(), placed) {
        (true, _) => Err(ApiError::new("failed", made.errors.join("; "))),
        (false, Err(e)) => Err(unplaced(&e)),
        (false, Ok(())) => {
            let mut v = json!({"success": true, "ids": uids(db, &ids).unwrap_or_default(), "errors": made.errors});
            if !dups.is_empty() {
                v["duplicates"] = json!(dups);
            }
            Ok(v)
        }
    };
    let changed = Changed::added(&ids, how).with(edits::new_lists(db, before)?);
    let changed = if place.favorite.is_some() { changed.with(Parts::SIDEBAR) } else { changed };
    Ok((answer, changed))
}

fn prepare_download_place(db: &Db, rec: &downloads::Record) -> Placing {
    let mut place: Placing = serde_json::from_value(rec.place.clone()).unwrap_or_default();
    // a folder deleted while the file came is left out; with none left, the item goes to the top level
    if let Ok(have) = db.folders() {
        place.folders.retain(|f| have.iter().any(|h| h.id == *f));
    }
    place
}

fn finalize_download_import(db: &mut Db, ctx: &LibCtx, rec: &downloads::Record, place: &Placing, mut made: Made, url: &str, before: (i64, i64)) -> (Value, Changed) {
    let how = if rec.how == "window" { "window" } else { "api" };
    for e in made.errors.iter_mut().filter(|e| !e.starts_with(url)) {
        *e = format!("{url}: {e}");
    }
    let (answer, mut changed) = match settle(db, ctx, place, &made, how, true, before) {
        Ok(x) => x,
        Err(e) => return (json!({"ids": [], "errors": [if e.starts_with(url) { e } else { format!("{url}: {e}") }]}), Changed::default()),
    };
    changed.request = rec.request_id.clone();
    (piece_of(db, place, &made, &answer), changed)
}

/// Imports a finished download on the library's job: its piece of the call's answer (`{ ids, errors, duplicates }`), and the change to publish.
pub(crate) fn import_download(db: &mut Db, ctx: &LibCtx, rec: &downloads::Record, outcome: downloads::Outcome, thumb: Option<&crate::core::thumbs::CustomThumb>) -> (Value, Changed) {
    let place = prepare_download_place(db, rec);
    let dup = on_duplicate(Some(&rec.on_duplicate)).unwrap_or_default();
    let style = ctx.settings.read().name_suffix;
    let folder = place.first();
    let url = rec.url.as_str();
    let before = match db.list_sizes() {
        Ok(b) => b,
        Err(e) => return (json!({"ids": [], "errors": [if e.starts_with(url) { e } else { format!("{url}: {e}") }]}), Changed::default()),
    };
    let made = match outcome {
        downloads::Outcome::File { path, name, url } => {
            let r = edits::import_checked_with_thumb(db, &ctx.paths, crate::core::import::Incoming::Moved(&path), &name, Some(&url), folder, style, dup, thumb);
            // taken into the store, or left here when skipped as a duplicate
            let _ = std::fs::remove_file(&path);
            Made::one(r, name)
        }
        downloads::Outcome::Link => Made::one(link_checked(db, &ctx.paths, &rec.url, rec.name.as_deref(), folder, style, dup, thumb), rec.name.clone().unwrap_or_else(|| rec.url.clone())),
    };
    finalize_download_import(db, ctx, rec, &place, made, url, before)
}

/// Imports a file a downloader plugin brought, merging optional per-file metadata while preserving the caller's destination and enforcing plugin field ownership, with companion files (such as a model's preview or a video's subtitles) grouped onto the item.
pub(crate) fn import_download_file(
    db: &mut Db,
    ctx: &LibCtx,
    rec: &downloads::Record,
    path: &Path,
    meta: downloads::FileMeta,
    companions: Vec<downloads::PreparedCompanion>,
    plugin_id: &str,
) -> (Value, Changed) {
    let mut place = prepare_download_place(db, rec);
    if place.annotation.as_deref().is_none_or(|a| a.trim().is_empty()) {
        if let Some(a) = meta.annotation.filter(|s| !s.trim().is_empty()) {
            place.annotation = Some(a);
        }
    }
    for tag in meta.tags {
        let t = tag.trim();
        if !t.is_empty() && !place.tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            place.tags.push(t.to_string());
        }
    }
    if let Some(mf) = meta.fields {
        let defs = db.fields().unwrap_or_default();
        let target = place.fields.get_or_insert_with(serde_json::Map::new);
        for (k, v) in mf {
            if target.contains_key(&k) {
                continue;
            }
            if defs.iter().find(|f| f.key == k).is_some_and(|f| f.indexed && crate::core::plugins::may_write_field(plugin_id, f)) {
                target.insert(k, v);
            }
        }
    }
    let dup = on_duplicate(Some(&rec.on_duplicate)).unwrap_or_default();
    let style = ctx.settings.read().name_suffix;
    let folder = place.first();
    let url = meta.url.filter(|u| !u.trim().is_empty()).or_else(|| place.source_url.clone()).unwrap_or_else(|| rec.url.clone());
    let file_name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "download".into());
    let titled = |n: String| Some(crate::core::import::fit_title(&n)).filter(|n| !n.is_empty());
    let raw_name = rec.name.clone().and_then(titled).or_else(|| meta.name.and_then(titled)).unwrap_or_else(|| file_name.clone());
    let ext = crate::core::system::filesystem::ext_of(Path::new(&file_name));
    let name = if !ext.is_empty() && !crate::core::system::filesystem::ext_of(Path::new(&raw_name)).eq_ignore_ascii_case(&ext) {
        crate::core::import::sanitize_name(&format!("{raw_name}.{ext}"))
    } else {
        crate::core::import::sanitize_name(&raw_name)
    };
    let before = match db.list_sizes() {
        Ok(b) => b,
        Err(e) => return (json!({"ids": [], "errors": [if e.starts_with(url.as_str()) { e } else { format!("{url}: {e}") }]}), Changed::default()),
    };
    // only what lies in a folder Curio made for the download is taken and emptied
    let homes: Vec<PathBuf> = [super::jobs::runs_dir(), ctx.paths.root.join("downloading")].iter().filter_map(|d| std::fs::canonicalize(d).ok()).collect();
    let own = |p: &Path| std::fs::canonicalize(p).is_ok_and(|p| homes.iter().any(|d| p.starts_with(d)));
    let (primary_own, primary_in) = incoming_of(path, &own);
    let r = edits::import_checked(db, &ctx.paths, primary_in, &name, Some(&url), folder, style, dup);
    // left behind when skipped as a duplicate; a file that couldn't be imported stays for another try
    if primary_own && r.is_ok() {
        let _ = std::fs::remove_file(path);
    }
    let primary_id = r.as_ref().ok().and_then(|(id, _)| *id);
    let mut apart = Made::default();
    if let (Some(pid), false) = (primary_id, companions.is_empty()) {
        // Match the primary file's stored stem so companions pair cleanly even when a filename clash appended a suffix.
        let stored_name = db.asset(pid).ok().flatten().map(|a| a.name).unwrap_or_else(|| name.clone());
        let stem = Path::new(&stored_name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| stored_name.clone());
        let rule = format!("plugin:{plugin_id}");
        for comp in companions {
            let comp_name = crate::core::import::sanitize_name(&format!("{stem}{}", comp.suffix));
            let (comp_own, comp_in) = incoming_of(&comp.path, &own);
            let imported = crate::core::import::import_one(db, &ctx.paths, comp_in, &comp_name, None, OnClash::Keep, style, None);
            if comp_own && imported.is_ok() {
                let _ = std::fs::remove_file(&comp.path);
            }
            match imported {
                // one that can't join stays an item of its own
                Ok((cid, _)) => {
                    if let Err(e) = db.group(pid, cid, &comp.role, &rule, Some(&comp.suffix), comp.cover) {
                        apart.errors.push(format!("{comp_name}: {e}"));
                        apart.items.push((cid, comp_name));
                    }
                }
                Err(e) => apart.errors.push(format!("{comp_name}: {e}")),
            }
        }
    }
    let mut made = Made::one(r, name);
    made.items.extend(apart.items);
    made.errors.extend(apart.errors);
    finalize_download_import(db, ctx, rec, &place, made, &url, before)
}

fn incoming_of<'a>(path: &'a Path, own: &dyn Fn(&Path) -> bool) -> (bool, crate::core::import::Incoming<'a>) {
    if own(path) {
        (true, crate::core::import::Incoming::Moved(path))
    } else {
        (false, crate::core::import::Incoming::File(path))
    }
}

/// An add's part of its call's answer, with what its notice shows: `{ ids, names, errors, duplicates, folder }`.
fn piece_of(db: &Db, place: &Placing, made: &Made, answer: &ApiResult) -> Value {
    let ids: Vec<AssetId> = made.items.iter().map(|m| m.0).collect();
    let folder = place.first().and_then(|f| db.folders().ok()?.into_iter().find(|x| x.id == f).map(|x| x.name));
    let names: Vec<&String> = made.items.iter().map(|m| &m.1).collect();
    match answer {
        Ok(v) => json!({"ids": v["ids"], "names": names, "errors": v["errors"], "duplicates": v.get("duplicates").cloned().unwrap_or_else(|| json!([])), "folder": folder}),
        // added, but not placed: what was added still counts
        Err(e) => json!({"ids": uids(db, &ids).unwrap_or_default(), "names": names, "errors": [e.message], "folder": folder}),
    }
}

/// A link, compared with the library's links by address unless `dup` is Keep: the item made (none when skipped) and the link it repeats.
#[allow(clippy::too_many_arguments)]
fn link_checked(db: &mut Db, paths: &crate::core::library::paths::LibraryPaths, url: &str, title: Option<&str>, folder: Option<i64>, style: crate::core::store::SuffixStyle, dup: edits::OnDuplicate, thumb: Option<&crate::core::thumbs::CustomThumb>) -> DbResult<(Option<AssetId>, Option<AssetId>)> {
    let of = if dup == edits::OnDuplicate::Keep { None } else { db.link_with_address(url)? };
    if let (Some(o), edits::OnDuplicate::Skip) = (of, dup) {
        return Ok((None, Some(o)));
    }
    Ok((Some(crate::core::import::import_link_with_thumb(db, paths, url, title, folder, style, thumb)?), of))
}

/// Addresses plugins take over go to them: a program runs with them, or the plugin's page opens in the window with them in `plugin.run`. Answers the addresses left, what was handed over and what couldn't be, each with why.
fn hand_over(c: &Ctx, urls: Vec<String>, place: &Placing) -> Result<(Vec<String>, Vec<Value>, Vec<(String, String)>), ApiError> {
    let contrib = with_library(c.host, |lib| Ok(lib.contributions()))?;
    let mut groups: Vec<(String, crate::core::plugins::manifest::UrlDecl, Vec<String>)> = Vec::new();
    let mut rest = Vec::new();
    for u in urls {
        match contrib.url_handler(&u, c.caller.plugin.as_deref()).filter(|(_, h)| h.opens.is_none() || !(c.caller.elsewhere() || c.host.elsewhere())) {
            Some((plugin, h)) => match groups.iter_mut().find(|g| g.0 == *plugin && g.1.id == h.id) {
                Some(g) => g.2.push(u),
                None => groups.push((plugin.clone(), h.clone(), vec![u])),
            },
            None => rest.push(u),
        }
    }
    let (mut handed, mut errors) = (Vec::new(), Vec::new());
    for (plugin, h, list) in groups {
        let ok = match &h.opens {
            Some(opens) => match c.host.window("plugin.open", json!({ "plugin": plugin, "opens": opens, "run": { "handler": h.id, "urls": list, "place": place.json() } }), false) {
                Some(Ok(_)) => true,
                Some(Err(e)) => {
                    errors.extend(list.iter().map(|u| (u.clone(), format!("{u}: {}", e.message))));
                    false
                }
                None => {
                    errors.extend(list.iter().map(|u| (u.clone(), format!("{u}: {} opens it in a window, and this library has none open", h.title))));
                    false
                }
            },
            None => {
                let (pl, h2, l2, pj) = (plugin.clone(), h.clone(), list.clone(), place.json());
                // the program reports through the window's messages; the call doesn't wait for it
                with_library(c.host, move |lib| {
                    lib.run_url_program(pl, h2, l2, pj);
                    Ok(())
                })?;
                true
            }
        };
        if ok {
            handed.extend(list.iter().map(|u| json!({ "url": u, "plugin": plugin, "handler": h.id })));
        }
    }
    Ok((rest, handed, errors))
}

pub(super) fn item_add_from_urls(c: &Ctx, p: UrlsParams) -> ApiResult {
    if p.urls.is_empty() {
        return Err(bad("No addresses given"));
    }
    on_duplicate(p.on_duplicate.as_deref())?;
    once(c, p.place.request_id.clone(), skipped_fields(c, p.place.fields.as_ref())?, |req| add_urls_once(c, p, req))
}

fn add_urls_once(c: &Ctx, p: UrlsParams, req: Option<crate::core::api::requests::Request>) -> ApiResult {
    let name = if p.urls.len() == 1 { p.name } else { None };
    let save_as = match p.save_as.as_deref().unwrap_or("auto") {
        "auto" => "auto",
        "file" => "file",
        "link" => "link",
        other => return Err(bad(format!("`as` is auto, file or link, not {other}"))),
    };
    if let Some(r) = &p.referer {
        if !crate::core::import::links::referer_ok(r) {
            return Err(bad("`referer` is a web address"));
        }
    }
    if let Some(k) = &p.cookies {
        if c.caller.plugin.is_some() {
            return Err(ApiError::new("not_allowed", "`cookies` aren't for plugins"));
        }
        if k.len() > 16 << 10 || k.contains(['\r', '\n']) {
            return Err(bad("`cookies` is one `Cookie` header, up to 16 KB"));
        }
    }
    if let Some(jar) = &p.cookie_jar {
        if c.caller.plugin.is_some() {
            return Err(ApiError::new("not_allowed", "`cookieJar` isn't for plugins"));
        }
        if jar.len() > 250 {
            return Err(bad("`cookieJar` takes at most 250 entries"));
        }
        let mut total = 0usize;
        for entry in jar {
            let bad_field = |s: &str| s.contains(['\r', '\n', '\t', '\0']);
            if entry.domain.trim().is_empty() || entry.name.trim().is_empty() || bad_field(&entry.domain) || bad_field(&entry.name) || bad_field(&entry.value) || entry.path.as_deref().is_some_and(bad_field) {
                return Err(bad("`cookieJar` entries need clean domain, path, name and value fields"));
            }
            total += entry.domain.len() + entry.name.len() + entry.value.len() + entry.path.as_deref().map_or(1, str::len);
            if total > 64 << 10 {
                return Err(bad("`cookieJar` is up to 64 KB"));
            }
        }
    }
    if p.user_agent.as_deref().is_some_and(|u| u.trim().is_empty() || u.len() > 512 || u.contains(['\r', '\n'])) {
        return Err(bad("`userAgent` is one line, up to 512 characters"));
    }
    if !p.alternates.is_empty() {
        if p.urls.len() != 1 || p.alternates.len() > 8 {
            return Err(bad("`alternates` are up to 8 addresses, with one address in `urls`"));
        }
        for a in &p.alternates {
            crate::core::import::links::check_web_url(a).map_err(bad)?;
        }
    }
    if p.thumbnail.is_some() && p.urls.len() != 1 {
        return Err(bad("`thumbnail` goes with one address in `urls`"));
    }
    let thumbnail = parse_thumbnail(p.thumbnail.as_deref())?;
    let queue = with_library(c.host, |lib| Ok(lib.downloads(&c.host.data_dir(), c.host.events())))?;
    if let Some(v) = req.as_ref().and_then(|r| queue.repeat(r.key())) {
        return Ok(v);
    }
    // a downloader's program would take anything else for one of its options
    let (urls, wrong): (Vec<String>, Vec<String>) = p.urls.into_iter().partition(|u| crate::core::import::links::check_web_url(u).is_ok());
    // the addresses that aren't taken, each with why
    let wrong: Vec<(String, String)> = wrong.into_iter().map(|u| (u.clone(), format!("{u} isn't a web address"))).collect();
    if urls.is_empty() {
        return Err(bad(wrong.into_iter().map(|(_, why)| why).collect::<Vec<_>>().join("; ")));
    }
    let (entries, handed, mut refused) = if let Some(forced) = p.downloader.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let contrib = with_library(c.host, |lib| Ok(lib.contributions()))?;
        let Some((plugin, d)) = contrib.downloaders.iter().find(|(pl, d)| crate::core::plugins::contributions::downloader_key(pl, &d.id) == forced && Some(pl.as_str()) != c.caller.plugin.as_deref()) else {
            return Err(ApiError::new("not_found", format!("Downloader {forced} isn't active")));
        };
        let dref = downloads::DownloaderRef::from_decl(plugin, d);
        (urls.into_iter().map(|u| (u, Some(dref.clone()))).collect(), vec![], vec![])
    } else if p.handlers.unwrap_or(true) {
        let contrib = with_library(c.host, |lib| Ok(lib.contributions()))?;
        let disabled = c.host.config().disabled_downloaders;
        let mut matched: Vec<(String, Option<downloads::DownloaderRef>)> = Vec::new();
        let mut rest_urls = Vec::new();
        for u in urls {
            // a caller that says file or link means just that
            let found = if save_as == "auto" { contrib.downloader_for(&u, c.caller.plugin.as_deref(), &disabled) } else { None };
            if let Some((plugin, d)) = found {
                matched.push((u, Some(downloads::DownloaderRef::from_decl(plugin, d))));
            } else {
                rest_urls.push(u);
            }
        }
        let (rest, handed, refused) = hand_over(c, rest_urls, &p.place)?;
        for u in rest {
            matched.push((u, None));
        }
        (matched, handed, refused)
    } else {
        (urls.into_iter().map(|u| (u, None)).collect(), vec![], vec![])
    };
    refused.splice(0..0, wrong);
    let (refused, why): (Vec<String>, Vec<String>) = refused.into_iter().unzip();
    if entries.is_empty() {
        if handed.is_empty() {
            return Err(ApiError::new("failed", why.join("; ")));
        }
        return Ok(json!({ "success": true, "ids": [], "errors": why, "refused": refused, "handed": handed }));
    }
    folders_exist(c, &p.place.folders)?;
    check_plugin_fields(c, p.place.fields.as_ref())?;
    check_values(c, p.place.fields.as_ref())?;
    let (place, how) = (p.place.json(), how(c));
    let on_duplicate = p.on_duplicate.unwrap_or_else(|| "keep".into());
    let has_plugin_dl = entries.iter().any(|(_, d)| d.is_some());
    let news: Vec<downloads::New> = entries
        .into_iter()
        .map(|(url, downloader)| {
            let link = downloader.is_none() && (save_as == "link" || (save_as == "auto" && crate::core::thumbs::links::youtube_id(&url).is_some()));
            downloads::New {
                ask: downloads::Ask { url, referer: p.referer.clone(), cookies: p.cookies.clone(), cookie_jar: p.cookie_jar.clone(), user_agent: p.user_agent.clone() },
                alternates: p.alternates.clone(),
                place: place.clone(),
                name: name.clone(),
                save_as: if downloader.is_some() { "auto" } else if link { "link" } else { save_as },
                on_duplicate: on_duplicate.clone(),
                how,
                request_id: req.as_ref().map(|r| r.id.clone()),
                request_key: req.as_ref().map(|r| r.key().to_string()),
                notify: c.caller.kind == CallerKind::Web,
                downloader,
                probe: p.probe,
                thumbnail: thumbnail.clone(),
            }
        })
        .collect();
    let (tx, rx) = crossbeam_channel::bounded(1);
    let r = req.clone();
    queue.add(
        news,
        Some(Box::new(move |out: ApiResult| {
            if let Some(r) = &r {
                match &out {
                    Ok(v) => r.done(v),
                    Err(_) => r.forget(),
                }
            }
            let _ = tx.send(out);
        })),
    );
    let queued = json!({"success": true, "queued": true});
    let mut out = if p.wait.unwrap_or(true) && !has_plugin_dl && !p.probe { rx.recv_timeout(URL_WAIT).unwrap_or(Ok(queued))? } else { queued };
    if !handed.is_empty() || !refused.is_empty() {
        let mut errors = out["errors"].as_array().cloned().unwrap_or_default();
        errors.extend(why.into_iter().map(Value::String));
        out["errors"] = json!(errors);
        out["refused"] = json!(refused);
        out["handed"] = json!(handed);
    }
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct BytesParams {
    /// The file as base64, or a data: address; up to 64 MB of request.
    #[serde(default)]
    data: Option<String>,
    /// In place of `data`: the id `POST /api/v1/upload` answered, for files up to 2 GB. It works once, for the token that sent it, within ten minutes.
    #[serde(default)]
    upload: Option<String>,
    /// The file's name with its extension, e.g. `sunset.jpg`.
    name: String,
    /// Where the file came from.
    #[serde(default)]
    url: Option<String>,
    /// A file whose bytes the library already holds: `keep` it (unless set), `skip` it, or keep it and `tell`; the answer's `duplicates` lists `{ id, of }`, or `{ of, skipped: true }`.
    #[serde(default, rename = "onDuplicate")]
    on_duplicate: Option<String>,
    #[serde(flatten)]
    place: Placing,
}

pub(super) fn item_add_from_bytes(c: &Ctx, p: BytesParams) -> ApiResult {
    if !p.name.contains('.') {
        return Err(bad("`name` needs the file's extension, e.g. sunset.jpg"));
    }
    let dup = on_duplicate(p.on_duplicate.as_deref())?;
    once(c, p.place.request_id.clone(), skipped_fields(c, p.place.fields.as_ref())?, |req| add_bytes_once(c, p, dup, req))
}

fn add_bytes_once(c: &Ctx, p: BytesParams, dup: edits::OnDuplicate, req: Option<crate::core::api::requests::Request>) -> ApiResult {
    let (name, url) = (p.name, p.url);
    let data = match (p.data, p.upload) {
        (Some(d), None) => d,
        (None, Some(id)) => {
            // another device sent it to the library itself
            let from_device = c.caller.elsewhere();
            if !from_device {
                crate::core::api::upload::check(&id, c.caller.token.as_deref())?;
            }
            let (dir, token) = (crate::core::api::upload::spool(&c.host.data_dir()), c.caller.token.clone());
            // claimed in the job, after the folders were found, so a call refused before it never spends the upload
            return import_job(c, FILE_WAIT, p.place, req, move |db, ctx, lp, style, folder| {
                // it was taken before this add was cut short
                let before = moved_before(db);
                if !before.is_empty() {
                    return Made { items: before, ..Default::default() };
                }
                let taken = if from_device { ctx.uploads.take(lp, &id) } else { crate::core::api::upload::claim(&dir, &id, token.as_deref()) };
                let file = match taken {
                    Ok(f) => f,
                    Err(e) => return Made { errors: vec![e], ..Default::default() },
                };
                let made = edits::import_checked(db, lp, crate::core::import::Incoming::Moved(&file), &name, url.as_deref(), folder, style, dup);
                // taken into the store, or left here when skipped as a duplicate
                let _ = std::fs::remove_file(&file);
                Made::one(made, name)
            });
        }
        _ => return Err(bad("Give `data` or `upload`, one of them")),
    };
    let bytes = base64_bytes(&data)?;
    if bytes.is_empty() {
        return Err(bad("`data` is empty"));
    }
    import_job(c, FILE_WAIT, p.place, req, move |db, _, lp, style, folder| {
        let made = edits::import_checked(db, lp, crate::core::import::Incoming::Bytes(&bytes), &name, url.as_deref(), folder, style, dup);
        Made::one(made, name)
    })
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct BookmarkParams {
    url: String,
    /// The link's name; the address without one.
    #[serde(default)]
    name: Option<String>,
    /// A custom thumbnail as base64 or a `data:` picture, scaled to a thumbnail; applied as the link is created so background link previews aren't fetched.
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(flatten)]
    place: Placing,
}

pub(super) fn item_add_bookmark(c: &Ctx, p: BookmarkParams) -> ApiResult {
    let thumb = parse_thumbnail(p.thumbnail.as_deref())?;
    once(c, p.place.request_id.clone(), skipped_fields(c, p.place.fields.as_ref())?, |req| {
        let (url, name) = (p.url, p.name);
        import_job(c, WRITE_WAIT, p.place, req, move |db, _, lp, style, folder| {
            let made = crate::core::import::import_link_with_thumb(db, lp, &url, name.as_deref(), folder, style, thumb.as_deref()).map(|id| (Some(id), None));
            Made::one(made, name.unwrap_or(url))
        })
    })
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct BesideParams {
    /// The item the new one goes beside.
    id: ItemRef,
    /// A file on this computer.
    #[serde(default)]
    path: Option<String>,
    /// The file as base64, or a data: address.
    #[serde(default)]
    data: Option<String>,
    /// The new file's name with its extension; the item's own name with the new file's extension without it.
    #[serde(default)]
    name: Option<String>,
    /// Group the file into the item with this role, such as `version`, instead of making it an item of its own. It is written where the item's file is, also in a location.
    #[serde(default)]
    role: Option<String>,
}

pub(super) fn item_add_beside(c: &Ctx, p: BesideParams) -> ApiResult {
    let id = one_id(c, &p.id)?;
    if p.role.as_deref().is_some_and(|r| !crate::core::grouping::companions::valid_role(r)) {
        return Err(bad("`role` is letters, digits, - or _"));
    }
    // a grouped file stands for its item, which has the tags and folders
    let into = read(c.host, |db| Ok(db.items_of(&[id])?[0]))?;
    let (orig, meta, folders) = read_checked(c, |db| {
        let Some(a) = db.asset(if p.role.is_some() { into } else { id })? else { return Ok(Err(not_found("No such item"))) };
        let fields: HashMap<i64, FieldDef> = db.fields()?.into_iter().map(|f| (f.id, f)).collect();
        let folders: Vec<i64> = db.asset_folders(a.id)?.into_iter().map(|f| f.id).collect();
        Ok(Ok((a.name.clone(), crate::core::export::asset_json(db, &a, &fields), folders)))
    })?;
    enum Source { File(PathBuf), Bytes(Vec<u8>) }
    let src = match (p.path, p.data) {
        (Some(path), None) => {
            may_name(c, std::slice::from_ref(&path))?;
            let pb = PathBuf::from(path);
            if !pb.is_file() {
                return Err(no_file(&pb.display()));
            }
            Source::File(pb)
        }
        (None, Some(data)) => Source::Bytes(base64_bytes(&data)?),
        _ => return Err(bad("Give either `path` or `data`")),
    };
    let name = match (p.name.filter(|n| !n.trim().is_empty()), &src) {
        (Some(n), _) if n.contains('.') => n,
        (Some(n), _) => return Err(bad(format!("`name` needs the file's extension, e.g. {n}.webp"))),
        (None, Source::Bytes(_)) => return Err(bad("`name` needs the file's name with its extension when the file comes as `data`")),
        (None, Source::File(pb)) => {
            let ext = pb.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
            let stem = Path::new(&orig).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(orig.clone());
            if ext.is_empty() { orig.clone() } else { format!("{stem}.{ext}") }
        }
    };
    let (style, lp) = with_library(c.host, |lib| Ok((lib.settings().name_suffix, lib.paths().clone())))?;
    let how = how(c);
    let made = job_for(c, FILE_WAIT, move |db, ctx| {
        let incoming = match &src {
            Source::File(pb) => crate::core::import::Incoming::File(pb),
            Source::Bytes(b) => crate::core::import::Incoming::Bytes(b),
        };
        let Some(role) = p.role else {
            let (id, _) = crate::core::import::import_one(db, &lp, incoming, &name, folders.first().copied(), OnClash::Keep, style, None)?;
            db.tx(|db| settle_beside(db, id, &meta, &folders))?;
            saved(ctx, std::slice::from_ref(&name));
            return Ok((uids(db, &[id])?, Changed::added(&[id], how)));
        };
        let a = db.asset(into)?.ok_or("no such item")?;
        db.require_writable(a.root_id)?;
        let root = db.root(a.root_id).ok_or("no such location")?;
        let new = if root.kind == RootKind::Managed {
            crate::core::import::import_one(db, &lp, incoming, &name, folders.first().copied(), OnClash::Keep, style, None)?.0
        } else {
            let dest = write_beside(Path::new(&a.abs_path), &name, &incoming, style)?;
            crate::core::scan::add_to_root(db, &root, &dest)?
        };
        db.tx(|db| {
            settle_beside(db, new, &meta, &folders)?;
            db.group(into, new, &role, "user", db.suffix_after(into, new)?.as_deref(), false)
        })?;
        saved(ctx, std::slice::from_ref(&name));
        Ok((uids(db, &[new])?, Changed::items(&[into, new])))
    });
    with_library(c.host, |lib| {
        lib.kick_thumbs();
        Ok(())
    })?;
    Ok(json!({ "success": true, "ids": made?, "errors": [] }))
}

/// Gives a new file what the item it was made from has.
fn settle_beside(db: &Db, id: AssetId, meta: &Value, folders: &[i64]) -> DbResult<()> {
    crate::core::import::apply_incoming(db, id, meta)?;
    folders.iter().try_for_each(|f| db.add_to_folder(&[id], *f).map(|_| ()))
}

/// Writes a file into the directory `of` is in, under a name that is free there.
fn write_beside(of: &Path, name: &str, incoming: &crate::core::import::Incoming, style: SuffixStyle) -> DbResult<PathBuf> {
    let dir = of.parent().ok_or("no folder")?;
    let name = crate::core::import::sanitize_name(name);
    let mut n = 1;
    let (dest, mut file) = loop {
        let dest = dir.join(if n == 1 { name.clone() } else { style.apply(&name, n) });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&dest) {
            Ok(f) => break (dest, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(format!("{}: {e}", dest.display())),
        }
    };
    use crate::core::import::Incoming::*;
    let done = match incoming {
        Bytes(b) => std::io::Write::write_all(&mut file, b),
        File(from) | VerifiedFile(from) | Linked(from) | Moved(from) => std::fs::File::open(from).and_then(|mut f| std::io::copy(&mut f, &mut file).map(|_| ())),
    };
    drop(file);
    done.map(|_| dest.clone()).map_err(|e| {
        let _ = std::fs::remove_file(&dest);
        format!("{}: {e}", dest.display())
    })
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct WriteUrlParams {
    id: ItemRef,
    /// `replace` (the default), `beside` or `member`.
    #[serde(default)]
    mode: Option<String>,
    /// For `member`, what the file is to the item, such as `version`; `part` unless set.
    #[serde(default)]
    role: Option<String>,
    /// The new file's name with its extension. For `replace` only the extension counts: another one than the item's gives the item that type.
    #[serde(default)]
    name: Option<String>,
}

pub(super) fn item_write_url(c: &Ctx, p: WriteUrlParams) -> ApiResult {
    let id = one_id(c, &p.id)?;
    let mode = p.mode.as_deref().unwrap_or("replace");
    if !["replace", "beside", "member"].contains(&mode) {
        return Err(bad(format!("Unknown mode {mode}: replace, beside or member")));
    }
    let role = p.role.unwrap_or_else(|| "part".into());
    if !crate::core::grouping::companions::valid_role(&role) {
        return Err(bad("`role` is letters, digits, - or _"));
    }
    if mode == "beside" {
        read_checked(c, |db| Ok(db.asset(id)?.map(|_| ()).ok_or_else(|| not_found("No such item"))))?;
    } else if mode == "member" {
        writable(c, id)?;
    } else {
        let a = writable(c, id)?;
        if let Some((_, ext)) = p.name.as_deref().and_then(|n| n.rsplit_once('.')) {
            new_type(&a, &ext.to_lowercase())?;
        }
    }
    if let Some(n) = p.name.as_deref().filter(|n| !n.contains('.')) {
        return Err(bad(format!("`name` needs the file's extension, e.g. {n}.webp")));
    }
    let write = match mode {
        "beside" => PageWrite::Beside(id, p.name),
        "member" => PageWrite::Member(id, p.name, role),
        _ => PageWrite::Replace(id, p.name),
    };
    let url = c.host.page_write(write).ok_or_else(|| ApiError::new("not_allowed", "Only a plugin's page writes files by address"))?;
    Ok(json!({ "url": url }))
}
