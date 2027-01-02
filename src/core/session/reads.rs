//! What a window reads: the search and the grid, facets, the sidebar, an item's detail, folder covers and the selection.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::core::api;
use crate::core::library::changes::Changed;
use crate::core::library::LibEvent;
use crate::core::model::*;
use crate::core::plugins;
use crate::core::session::{pages, Session};

type R<T> = Result<T, String>;

#[derive(Deserialize)]
pub(crate) struct SearchReq {
    scope: String,
    #[serde(default)]
    scope_id: i64,
    text: String,
    sort_key: String,
    #[serde(default)]
    sort_field: String,
    descending: bool,
    #[serde(default)]
    subfolders: bool,
    /// What the person typed, for recent searches; `text` may be longer once scoped.
    #[serde(default)]
    history: String,
    /// Several selected folders or locations (`scope` = "folders" or "roots").
    #[serde(default)]
    scope_ids: Vec<i64>,
    /// A folder inside a location (`scope` = "rootdir"), relative, with `/` between levels.
    #[serde(default)]
    scope_path: String,
    /// Active tile card field ids: when non-empty, the answer includes one byte per match encoding the count of populated pill rows (`tags` and multi-select fields, bits 0..2) and populated regular card fields (bits 3..7).
    #[serde(default)]
    card_fields: Vec<String>,
    #[serde(default)]
    group_by: String,
    #[serde(default)]
    group_field: String,
    #[serde(default)]
    group_desc: bool,
    /// Local calendar boundary timestamps (epoch ms): [tomorrow, today, yesterday, thisWeek, lastWeek, thisMonth, lastMonth, thisYear].
    #[serde(default)]
    date_bounds: Vec<i64>,
    #[serde(default)]
    tz_offset_ms: i64,
}

impl SearchReq {
    fn scope(&self) -> Scope {
        parse_scope(&self.scope, self.scope_id, &self.scope_ids, &self.scope_path)
    }
}

/// One or several places of the sidebar of one kind, with what is inside them.
#[derive(Deserialize)]
pub(crate) struct Place {
    scope: String,
    #[serde(default)]
    id: i64,
    #[serde(default)]
    ids: Vec<i64>,
    #[serde(default)]
    path: String,
}

impl Place {
    fn scope(&self) -> Scope {
        parse_scope(&self.scope, self.id, &self.ids, &self.path)
    }
}

fn parse_scope(s: &str, id: i64, ids: &[i64], path: &str) -> Scope {
    match s {
        "rootdir" => Scope::RootDir(id, path.to_string()),
        "folders" => Scope::Folders(ids.to_vec()),
        "roots" => Scope::Roots(ids.to_vec()),
        "listed" => Scope::Listed(ids.to_vec()),
        "favorites" => Scope::Favorites,
        "uncategorized" => Scope::Uncategorized,
        "untagged" => Scope::Untagged,
        "recent" => Scope::Recent,
        "random" => Scope::Random,
        "trash" => Scope::Trash,
        "missing" => Scope::Missing,
        "folder" => Scope::Folder(id),
        "smart" => Scope::SmartFolder(id),
        "smartBucket" => Scope::SmartBucket(id, path.to_string()),
        "tag" => Scope::Tag(id),
        "tagGroup" => Scope::TagGroup(id),
        "root" => Scope::Root(id),
        _ => Scope::All,
    }
}

fn parse_sort(key: &str, field: &str, descending: bool) -> Sort {
    let key = match key {
        "manual" => SortKey::Manual,
        "modified" => SortKey::Modified,
        "created" => SortKey::Created,
        "name" => SortKey::Name,
        "ext" => SortKey::Ext,
        "size" => SortKey::Size,
        "resolution" => SortKey::Resolution,
        "rating" => SortKey::Rating,
        "duration" => SortKey::Duration,
        "random" => SortKey::Random,
        "field" => SortKey::Field(field.to_string()),
        _ => SortKey::Imported,
    };
    Sort { key, descending }
}

fn parse_group(key: &str, field: &str, descending: bool, bounds: &[i64], tz_offset_ms: i64) -> GroupBy {
    let key = match key {
        "kind" => GroupKey::Kind,
        "ext" => GroupKey::Ext,
        "imported" => GroupKey::Imported,
        "modified" => GroupKey::Modified,
        "created" => GroupKey::Created,
        "rating" => GroupKey::Rating,
        "size" => GroupKey::Size,
        "name" => GroupKey::Name,
        "folder" => GroupKey::Folder,
        "location" => GroupKey::Location,
        "field" if !field.is_empty() => GroupKey::Field(field.to_string()),
        _ => GroupKey::None,
    };
    let dates = if bounds.len() >= 8 {
        DateBounds { tomorrow: bounds[0], today: bounds[1], yesterday: bounds[2], this_week: bounds[3], last_week: bounds[4], this_month: bounds[5], last_month: bounds[6], this_year: bounds[7], tz_offset_ms }
    } else {
        let day = 86_400_000i64;
        let today = (now_ms() / day) * day;
        DateBounds { tomorrow: today + day, today, yesterday: today - day, this_week: today - 7 * day, last_week: today - 14 * day, this_month: today - 30 * day, last_month: today - 60 * day, this_year: today - 365 * day, tz_offset_ms: 0 }
    };
    GroupBy { key, descending, dates }
}

/// Binary layout: 8-byte header (u32 count, u32 meta_json_len), then count * (u32 id, f32 aspect) LE pairs, optional count card-field bytes when `!req.card_fields.is_empty()`, and trailing UTF-8 JSON `{ groups, summary }`.
pub(crate) fn search(s: &Session, req: SearchReq) -> R<Vec<u8>> {
    let scope = req.scope();
    let sort = parse_sort(&req.sort_key, &req.sort_field, req.descending);
    let group = parse_group(&req.group_by, &req.group_field, req.group_desc, &req.date_bounds, req.tz_offset_ms);
    let (rows, groups, summary, card_meta) = s.read(|db| {
        let cat = db.field_catalog();
        let (rows, groups, summary) = if group.key == GroupKey::None {
            let (rows, summary) = db.search_with_summary(&scope, &req.text, &sort, req.subfolders, &cat)?;
            (rows, vec![], summary)
        } else {
            db.search_grouped(&scope, &req.text, &sort, &group, req.subfolders, &cat)?
        };
        let card_meta = if !req.card_fields.is_empty() {
            Some(db.card_field_counts(&rows, &req.card_fields, &cat)?)
        } else {
            None
        };
        Ok((rows, groups, summary, card_meta))
    })?;
    if !req.history.trim().is_empty() {
        let text = req.history.clone();
        s.write(move |db| db.record_search(&text).map(|_| Changed::default()))?;
    }
    let meta = serde_json::to_vec(&serde_json::json!({ "groups": groups, "summary": summary })).unwrap_or_default();
    let mut buf = Vec::with_capacity(8 + rows.len() * (if card_meta.is_some() { 9 } else { 8 }) + meta.len());
    buf.extend_from_slice(&(rows.len() as u32).to_le_bytes());
    buf.extend_from_slice(&(meta.len() as u32).to_le_bytes());
    for (id, a) in rows {
        buf.extend_from_slice(&(id as u32).to_le_bytes());
        buf.extend_from_slice(&a.to_le_bytes());
    }
    if let Some(flags) = card_meta {
        buf.extend_from_slice(&flags);
    }
    if !meta.is_empty() {
        buf.extend_from_slice(&meta);
    }
    Ok(buf)
}

/// The card-field bytes of these items, in their order, as `search` gives them for its matches.
pub(crate) fn card_field_counts(s: &Session, ids: Vec<i64>, fields: &[String]) -> R<Vec<u8>> {
    let rows: Vec<(i64, f32)> = ids.into_iter().map(|id| (id, 0.0)).collect();
    s.read(|db| db.card_field_counts(&rows, fields, &db.field_catalog()))
}

/// Where each match sits in the Spectrum view, in the search's order, for those with a palette: packed little-endian u32 id, u16 hue in tenths of a degree, u8 chroma, u8 lightness (0 to 255), and the picture's main colour as three bytes and one spare.
pub(crate) fn spectrum_colors(s: &Session, req: SearchReq) -> R<Vec<u8>> {
    let scope = req.scope();
    s.read(|db| {
        let cat = db.field_catalog();
        let ids: Vec<i64> = db.search(&scope, &req.text, &Sort::default(), req.subfolders, &cat)?.into_iter().map(|(id, _)| id).collect();
        let palettes = db.palettes_of(&ids)?;
        let mut buf = Vec::with_capacity(palettes.len() * 12);
        for id in ids {
            let Some(p) = palettes.get(&id) else { continue };
            let Some((h, c, l)) = crate::core::images::color::spectrum_point(p) else { continue };
            buf.extend_from_slice(&(id as u32).to_le_bytes());
            buf.extend_from_slice(&((h * 10.0).round() as u16 % 3600).to_le_bytes());
            buf.push(c.round().clamp(0.0, 255.0) as u8);
            buf.push((l * 2.55).round().clamp(0.0, 255.0) as u8);
            buf.extend_from_slice(&p[0].color);
            buf.push(0);
        }
        Ok(buf)
    })
}

/// Counts for the Rating and Shape filter menus, within the current scope and other filters.
pub(crate) fn filter_facets(s: &Session, req: SearchReq) -> R<serde_json::Value> {
    let scope = req.scope();
    s.read(|db| {
        let cat = db.field_catalog();
        let ids: Vec<i64> = db.search(&scope, &req.text, &Sort::default(), req.subfolders, &cat)?.into_iter().map(|(id, _)| id).collect();
        db.filter_facets(&ids)
    })
}

/// One field's values and their counts for its filter menu, within the current scope and the other filters.
pub(crate) fn field_facets(s: &Session, req: SearchReq, key: &str) -> R<serde_json::Value> {
    let scope = req.scope();
    s.read(|db| {
        let cat = db.field_catalog();
        let ids: Vec<i64> = db.search(&scope, &req.text, &Sort::default(), req.subfolders, &cat)?.into_iter().map(|(id, _)| id).collect();
        db.field_facets(&ids, key)
    })
}

/// Virtual subfolders of a smart folder grouped by a property or field.
pub(crate) fn smart_buckets(s: &Session, id: i64) -> R<Vec<SmartBucket>> {
    s.read(|db| db.smart_buckets(id))
}

/// The folders inside a location that hold items, with how many each holds (subfolders included).
pub(crate) fn root_dirs(s: &Session, id: i64) -> R<Vec<(String, i64)>> {
    // an Eagle library's folders are one per item, nothing to browse by
    s.read(|db| if db.root(id).is_some_and(|r| crate::core::import::eagle::eagle_images_path(&r.path)) { Ok(vec![]) } else { db.root_dirs(id) })
}

/// What the rows themselves don't say of their thumbnails.
fn mark_thumbs(s: &Session, db: &crate::core::db::Db, rows: &mut [ItemSummary]) {
    let videos: Vec<i64> = rows.iter().filter(|r| r.kind == AssetKind::Video).map(|r| r.id).collect();
    // the copy of a network library from an earlier version doesn't know
    let opening = if videos.is_empty() { Default::default() } else { db.opening_thumbs(&videos).unwrap_or_default() };
    let artwork = s.artwork_dir.read().clone();
    for row in rows {
        row.opening = opening.contains(&row.id);
        row.custom_thumb = row.ext == "svg" && artwork.as_deref().is_some_and(|d| db.artwork_of(d, &row.uid).is_some());
    }
}

pub(crate) fn item_summaries(s: &Session, ids: &[i64]) -> R<Vec<ItemSummary>> {
    s.read(|db| {
        let mut rows = db.item_summaries(ids)?;
        mark_thumbs(s, db, &mut rows);
        Ok(rows)
    })
}

/// Summary rows of items named by their lasting API ids, for tool and item windows; unknown ids are left out.
pub(crate) fn item_summaries_by_uid(s: &Session, uids: &[String]) -> R<Vec<ItemSummary>> {
    s.read(|db| {
        let ids: Vec<i64> = uids.iter().filter_map(|u| db.asset_by_uid(u)).collect();
        let mut rows = db.item_summaries(&ids)?;
        mark_thumbs(s, db, &mut rows);
        Ok(rows)
    })
}

/// Which dropped files are already items of this library (dragged out of one of its windows), and which aren't.
pub(crate) fn items_at_paths(s: &Session, paths: Vec<PathBuf>) -> R<serde_json::Value> {
    s.read(|db| {
        let (mut ids, mut rest) = (vec![], vec![]);
        for p in paths {
            match db.asset_at_path(&p) {
                Some(id) => ids.push(id),
                None => rest.push(p),
            }
        }
        Ok(serde_json::json!({ "ids": ids, "rest": rest }))
    })
}

pub(crate) fn asset_detail(s: &Session, id: i64) -> R<serde_json::Value> {
    s.read(|db| {
        let a = db.asset(id)?.ok_or("not found")?;
        Ok(serde_json::json!({
            "asset": a,
            "tags": db.asset_tags(id)?,
            "folders": db.asset_folders(id)?,
            "values": db.field_values(id)?.into_iter().map(|v| serde_json::json!({"field_id": v.field_id, "idx": v.idx, "text": v.text, "num": v.num})).collect::<Vec<_>>(),
            "parts": db.members_of(id)?,
        }))
    })
}

/// Tag names, folder names, names, URL and note of many items at once.
pub(crate) fn assets_brief(s: &Session, ids: &[i64]) -> R<serde_json::Value> {
    s.read(|db| {
        let (tags, folders) = crate::core::export::tag_and_folder_names(db, ids);
        let mut out = serde_json::Map::new();
        for a in db.assets(ids)? {
            out.insert(a.id.to_string(), serde_json::json!({ "name": a.name, "source_url": a.source_url, "tags": tags.get(&a.id).cloned().unwrap_or_default(), "folders": folders.get(&a.id).cloned().unwrap_or_default(), "annotation": a.annotation }));
        }
        Ok(serde_json::Value::Object(out))
    })
}

/// A read past this is written to the log with what took the time.
const SLOW_READ_MS: u128 = 300;

/// The sidebar's lists; `sent` is when the window asked (epoch ms), to log a request that waited long.
pub(crate) fn sidebar(s: &Session, sent: Option<f64>) -> R<serde_json::Value> {
    // how long the window's request waited before it ran, and what each list cost: written to the log when either is slow
    let waited = sent.map(|s| now_ms() as f64 - s).unwrap_or(0.0);
    let start = std::time::Instant::now();
    let mut parts: Vec<(&str, u128)> = Vec::new();
    let mut at = std::time::Instant::now();
    let mut lap = |name: &'static str| {
        parts.push((name, at.elapsed().as_millis()));
        at = std::time::Instant::now();
    };
    let out = s.read(|db| {
        lap("connection");
        let readers = db.known_readers();
        // each field with the readers that fill it, none for one filled by hand
        let fields: Vec<serde_json::Value> = db.fields()?.into_iter().map(|f| {
            let mut j = serde_json::to_value(&f).unwrap_or_default();
            let fill: Vec<_> = readers.iter().filter(|r| r.fills(&f.key)).collect();
            j["readers"] = serde_json::json!(fill.iter().map(|r| r.id.as_str()).collect::<Vec<_>>());
            // the extensions of the files it applies to; null when it applies to every file
            let every = fill.is_empty() || fill.iter().any(|r| r.exts.is_empty());
            j["exts"] = if !f.exts.is_empty() {
                serde_json::json!(f.exts)
            } else if every {
                serde_json::Value::Null
            } else {
                serde_json::json!(fill.iter().flat_map(|r| r.exts.iter()).collect::<std::collections::BTreeSet<_>>())
            };
            j
        }).collect();
        lap("fields");
        let counts = db.counts()?;
        lap("counts");
        let folders = db.folders()?;
        lap("folders");
        let tags = db.tags()?;
        let tag_groups = db.tag_groups_counted()?;
        lap("tags");
        let smart = db.smart_folders_counted()?;
        lap("smart folders");
        let roots = db.roots()?.into_iter().map(|mut r| {
            r.hint = crate::core::system::filesystem::volume_hint(Path::new(&r.path));
            r
        }).collect::<Vec<_>>();
        lap("locations");
        Ok(serde_json::json!({
            // the library these lists are from, so the window can drop an answer that comes after a switch
            "library": db.path.parent(),
            "counts": counts,
            "folders": folders,
            "tags": tags,
            "tagGroups": tag_groups,
            "smart": smart,
            "roots": roots,
            "fields": fields,
            "history": db.search_history(),
            "favorites": db.favorites(),
        }))
    });
    let took = start.elapsed().as_millis();
    if took > SLOW_READ_MS || waited > SLOW_READ_MS as f64 {
        let each = parts.iter().map(|(n, ms)| format!("{n} {ms} ms")).collect::<Vec<_>>().join(", ");
        crate::core::system::logging::info(&format!("sidebar: waited {waited:.0} ms to start, read in {took} ms ({each})"));
    }
    out
}

/// Asked for every second or faster, so its counts over a large library must not run on a window's main thread.
pub(crate) fn status(s: &Session, windowless: bool) -> serde_json::Value {
    // what plugin pages still have to do in the window: thumbnails to draw, files to read; without one they wait, which is no work under way
    let pages = if windowless { Ok((0, 0)) } else { s.with_lib(|l| Ok(l.page_readers())).and_then(|readers| s.read(|db| Ok((db.page_jobs_left()?, db.queue_left(&readers, None, true))))) }.unwrap_or((0, 0));
    let g = s.lib.lock();
    match g.as_ref() {
        Some(l) => serde_json::json!({"open": true, "busy": l.busy(), "thumbs": l.thumbs_pending(), "pageThumbs": pages.0, "reads": pages.1, "import": l.import_state(), "scanning": l.ctx.scanning(), "jobs": api::jobs::running(), "downloads": l.downloads_summary()}),
        None => serde_json::json!({"open": false, "jobs": api::jobs::running(), "downloads": {"active": 0, "waiting": 0, "failed": 0, "progress": null}}),
    }
}

pub(crate) fn prioritize_thumbs(s: &Session, ids: &[i64]) -> R<()> {
    s.with_lib(|l| {
        l.prioritize_thumbs(ids);
        Ok(())
    })
}

/// The tools a downloader uses: its own, else its plugin's.
fn downloader_tools(plugins: &[plugins::manifest::Plugin], plugin: &str, d: &plugins::manifest::DownloaderDecl) -> Vec<String> {
    if !d.tools.is_empty() {
        return d.tools.clone();
    }
    plugins.iter().find(|x| x.manifest.id == plugin).map(|x| x.manifest.tools.clone()).unwrap_or_default()
}

/// What the open library's plugins add to the window; `disabled_downloaders` are the `"<plugin>/<id>"` keys switched off on this computer.
pub(crate) fn contributions(s: &Session, disabled_downloaders: &[String]) -> R<serde_json::Value> {
    // what is looked for on the disk, before the library is held
    let (used, manifests) = s.with_lib(|l| {
        let plugins = l.plugins();
        let used: std::collections::HashSet<(String, String)> = l.contributions().downloaders.iter().flat_map(|(p, d)| downloader_tools(&plugins, p, d).into_iter().map(|t| (p.clone(), t))).collect();
        Ok((used, plugins.into_iter().map(|p| p.manifest).collect::<Vec<_>>()))
    })?;
    let found: std::collections::HashMap<(String, String), serde_json::Value> = used.into_iter().filter_map(|key| Some((plugins::tools::describe_fast(plugins::tools::tool(&key.1)?, manifests.iter().find(|m| m.id == key.0), false), key))).map(|(v, key)| (key, v)).collect();
    s.with_lib(|l| {
        let c = l.contributions();
        let all_plugins = l.plugins();
        let downloaders: Vec<serde_json::Value> = c
            .downloaders
            .iter()
            .map(|(p, d)| {
                let key = plugins::contributions::downloader_key(p, &d.id);
                let tools: Vec<serde_json::Value> = downloader_tools(&all_plugins, p, d).iter().filter_map(|name| found.get(&(p.clone(), name.clone())).cloned()).collect();
                serde_json::json!({
                    "key": key,
                    "plugin": p,
                    "id": d.id,
                    "title": d.title,
                    "icon": d.icon,
                    "domains": d.domains,
                    "patterns": d.patterns,
                    "page": d.page,
                    "settingsKey": d.section(),
                    "options": d.options,
                    "settings": d.settings,
                    "priority": d.priority,
                    "enabled": !disabled_downloaders.contains(&key),
                    "tools": tools,
                })
            })
            .collect();
        Ok(serde_json::json!({
            "widgets": c.widgets.iter().map(|(p, w)| serde_json::json!({"plugin": p, "id": w.id, "title": w.title, "fields": w.fields, "kinds": w.kinds, "exts": w.exts, "defaultVisible": w.default_visible, "page": w.page, "height": w.height, "selection": w.selection, "icon": w.icon, "headless": w.headless})).collect::<Vec<_>>(),
            "views": c.views.iter().map(|(p, v)| serde_json::json!({"plugin": p, "id": v.id, "title": v.title, "icon": v.icon, "page": v.page, "search": v.search, "order": v.order, "query": v.query})).collect::<Vec<_>>(),
            "windows": all_plugins.iter().filter(|p| p.active() && p.source == plugins::manifest::Source::Native).flat_map(|p| p.manifest.windows.iter().map(move |w| serde_json::json!({"plugin": p.manifest.id, "id": w.id, "title": w.title, "icon": w.icon, "page": w.page})).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "viewers": c.viewers.iter().map(|(p, exts, page, screen)| serde_json::json!({"plugin": p, "exts": exts, "kinds": exts.iter().map(|x| crate::core::formats::kind_for_ext(x).as_str()).collect::<std::collections::BTreeSet<_>>(), "page": page, "screen": screen})).collect::<Vec<_>>(),
            "names": all_plugins.iter().map(|p| (p.manifest.id.clone(), p.manifest.name.clone())).collect::<std::collections::HashMap<_, _>>(),
            "icons": all_plugins.iter().filter_map(|p| p.manifest.icon.as_ref().map(|i| (p.manifest.id.clone(), i.clone()))).collect::<std::collections::HashMap<_, _>>(),
            "opensAsFilter": c.opens_as_filter.iter().map(|(p, exts, fields)| serde_json::json!({"plugin": p, "exts": exts, "fields": fields})).collect::<Vec<_>>(),
            "pageThumbExts": c.page_thumbs.iter().flat_map(|t| t.exts.iter()).collect::<Vec<_>>(),
            "viewerTools": c.viewer_tools.iter().map(|(p, t)| serde_json::json!({"plugin": p, "id": t.id, "title": t.title, "icon": t.icon, "kind": t.kind})).collect::<Vec<_>>(),
            "viewerKeys": c.viewer_keys.iter().map(|(p, k)| serde_json::json!({"plugin": p, "id": k.id, "title": k.title, "key": k.key})).collect::<Vec<_>>(),
            "actions": c.actions.iter().map(|(p, a)| serde_json::json!({"plugin": p, "id": a.id, "title": a.title, "icon": a.icon, "where": if a.places.is_empty() { vec!["item-menu".to_string()] } else { a.places.clone() }, "selection": a.selection, "kinds": a.kinds, "exts": a.exts.iter().map(|e| e.trim_start_matches('.').to_lowercase()).collect::<Vec<_>>(), "opens": a.opens, "disabled": a.disabled_reason, "key": a.key})).collect::<Vec<_>>(),
            "filters": c.filters.iter().map(|(p, f)| serde_json::json!({"plugin": p, "id": f.id, "label": f.label, "query": f.query})).collect::<Vec<_>>(),
            "sorts": c.sorts.iter().map(|(p, s)| serde_json::json!({"plugin": p, "label": s.label, "field": s.field})).collect::<Vec<_>>(),
            "panels": c.panels.iter().map(|(p, x)| serde_json::json!({"plugin": p, "id": x.id, "title": x.title, "text": x.text, "filters": x.filters.iter().map(|f| serde_json::json!({"label": f.label, "query": f.query})).collect::<Vec<_>>()})).collect::<Vec<_>>(),
            "columns": c.columns.iter().map(|(p, x)| serde_json::json!({"plugin": p, "id": x.id, "label": x.label, "render": x.render, "width": x.width, "kinds": x.kinds})).collect::<Vec<_>>(),
            "formatTypes": c.format_types.iter().map(|(label, exts)| serde_json::json!({"label": label, "exts": exts})).collect::<Vec<_>>(),
            "downloaders": downloaders,
            "themeVariables": c.theme_variables,
            // plugins whose pages may show on the person's other devices
            "elsewhere": all_plugins.iter().filter(|p| pages::elsewhere(p)).map(|p| p.manifest.id.clone()).collect::<Vec<_>>(),
            // plugins allowed to change items' metadata, whose pages may pass on the rating keys
            "writers": all_plugins.iter().filter(|p| p.active() && p.api_perms().contains(&api::Perm::MetadataWrite)).map(|p| p.manifest.id.clone()).collect::<Vec<_>>(),
        }))
    })
}

/// The settings files kept with the library that are lists, each entry with an `id`.
const LIBRARY_LISTS: [&str; 2] = ["actions", "filter-sets"];

/// Answers a settings file kept with the library (`actions`, `filter-sets`, `layout`, as `<name>.json`) once `change` has given what to replace it with, if anything. One at a time, since every window and device changes the same lists.
fn library_file(s: &Session, name: &str, change: impl FnOnce(&serde_json::Value) -> Option<serde_json::Value>) -> R<serde_json::Value> {
    let list = LIBRARY_LISTS.contains(&name);
    if !list && name != "layout" {
        return Err(format!("unknown library file {name}"));
    }
    let _one = s.library_files.lock();
    let path = s.with_lib(|l| Ok(l.paths().root.join(format!("{name}.json"))))?;
    let now = match std::fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    let now = now.unwrap_or_else(|| if list { serde_json::json!([]) } else { serde_json::Value::Null });
    let Some(new) = change(&now) else { return Ok(now) };
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&new).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    if list {
        // a library closed meanwhile has nobody to tell
        let _ = s.with_lib(|l| {
            l.ctx.send(LibEvent::List(name.into()));
            Ok(())
        });
    }
    Ok(new)
}

/// A settings file kept with the library as it is, or replaced by `set`.
pub(crate) fn library_json(s: &Session, name: &str, set: Option<serde_json::Value>) -> R<serde_json::Value> {
    library_file(s, name, |_| set)
}

/// Puts `entry` in the place of the one with its id in a list kept with the library, or removes that one, and leaves what others changed in the list. A new entry follows the one named by `after`, or comes last. Answers the list.
pub(crate) fn library_entry(s: &Session, name: &str, id: &str, entry: Option<serde_json::Value>, after: Option<&str>) -> R<serde_json::Value> {
    if !LIBRARY_LISTS.contains(&name) {
        return Err(format!("{name} isn't a list"));
    }
    if entry.as_ref().is_some_and(|e| e["id"] != id) {
        return Err(format!("the entry's id isn't {id}"));
    }
    library_file(s, name, |now| {
        let mut list = now.as_array().cloned().unwrap_or_default();
        let place = |id: &str| list.iter().position(|e| e["id"] == id);
        match (place(id), entry) {
            (Some(at), Some(e)) => list[at] = e,
            (Some(at), None) => drop(list.remove(at)),
            (None, Some(e)) => list.insert(after.and_then(place).map_or(list.len(), |at| at + 1), e),
            (None, None) => return None,
        }
        Some(list.into())
    })
}

/// What the list view's columns show: dates, notes, colours, folders and every field of each row.
pub(crate) fn list_cells(s: &Session, ids: Vec<i64>) -> R<serde_json::Value> {
    if ids.is_empty() {
        return Ok(serde_json::json!({}));
    }
    s.read(|db| {
        let mut by_id: std::collections::HashMap<i64, Asset> = db.assets(&ids)?.into_iter().map(|a| (a.id, a)).collect();
        let mut tags = db.assets_tags(&ids)?;
        let mut folders = db.assets_folders(&ids)?;
        let mut values = db.assets_field_values(&ids)?;
        let mut out = serde_json::Map::new();
        for id in ids {
            let Some(a) = by_id.remove(&id) else { continue };
            out.insert(
                id.to_string(),
                serde_json::json!({
                    "asset": a,
                    "tags": tags.remove(&id).unwrap_or_default(),
                    "folders": folders.remove(&id).unwrap_or_default(),
                    "values": values.remove(&id).unwrap_or_default().into_iter().map(|v| serde_json::json!({"field_id": v.field_id, "text": v.text, "num": v.num})).collect::<Vec<_>>(),
                }),
            );
        }
        Ok(serde_json::Value::Object(out))
    })
}

const FOLDER_COVER_LOOK: usize = 12;

const FOLDER_COVERS: usize = 3;

fn scope_covers(db: &crate::core::db::Db, entries: Vec<(String, Scope)>) -> crate::core::db::DbResult<serde_json::Value> {
    let cat = db.field_catalog();
    let mut rows = Vec::with_capacity(entries.len());
    let mut cover_ids = Vec::with_capacity(entries.len());
    for (key, scope) in entries {
        let first: Vec<i64> = db.search_first(&scope, "", &Sort::default(), true, &cat, Some(FOLDER_COVER_LOOK))?.into_iter().map(|(i, _)| i).collect();
        let ready: Vec<_> = db.item_summaries(&first)?.into_iter().filter(|g| g.thumb_state == 1).take(FOLDER_COVERS).collect();
        let cover_id = ready.first().map(|g| g.id);
        if let Some(cid) = cover_id {
            cover_ids.push(cid);
        }
        let thumbs: Vec<serde_json::Value> = ready.into_iter().map(|g| serde_json::json!({"uid": g.uid, "ver": g.thumb_ver})).collect();
        let count = db.search_count(&scope, "", true, &cat)?;
        rows.push((key, cover_id, thumbs, count));
    }
    let palettes = if cover_ids.is_empty() { std::collections::HashMap::new() } else { db.palettes_of(&cover_ids)? };
    let mut out = serde_json::Map::new();
    for (key, cover_id, thumbs, count) in rows {
        let color = cover_id.and_then(|id| palettes.get(&id)).and_then(|p| crate::core::images::color::spectrum_point(p)).map(|(h, c, l)| [h, c, l]);
        out.insert(key, serde_json::json!({ "thumbs": thumbs, "count": count, "color": color }));
    }
    Ok(serde_json::Value::Object(out))
}

/// Pictures for subfolder cards: the folder's custom cover when set, else the first few items with a thumbnail.
pub(crate) fn folder_covers(s: &Session, ids: Vec<i64>) -> R<serde_json::Value> {
    let (thumbs_dir, artwork_dir) = (s.thumbs_dir.read().clone(), s.artwork_dir.read().clone());
    let there = |uid: &str, ver: i64| thumbs_dir.as_deref().is_none_or(|d| crate::core::thumbs::thumb_here(d, uid, ver).is_some()) || artwork_dir.as_deref().is_some_and(|d| crate::core::thumbs::artwork(d, uid, Some(ver)).is_some());
    s.read(|db| {
        let custom = db.folder_covers_custom(&ids)?;
        let cat = db.field_catalog();
        let mut out = serde_json::Map::new();
        let mut fallback = Vec::new();
        for id in ids {
            if let Some((uid, ver, pal)) = custom.get(&id).filter(|(uid, ver, _)| there(uid, *ver)) {
                let count = db.search_count(&Scope::Folder(id), "", true, &cat)?;
                let color = (!pal.is_empty()).then(|| crate::core::images::color::spectrum_point(pal)).flatten().map(|(h, c, l)| [h, c, l]);
                out.insert(id.to_string(), serde_json::json!({ "thumbs": [{"uid": uid, "ver": ver}], "count": count, "color": color }));
            } else {
                fallback.push((id.to_string(), Scope::Folder(id)));
            }
        }
        if !fallback.is_empty() {
            if let serde_json::Value::Object(rest) = scope_covers(db, fallback)? {
                out.extend(rest);
            }
        }
        Ok(serde_json::Value::Object(out))
    })
}

/// Pictures for location subfolder cards: the first few items with a thumbnail in each relative directory of a location.
pub(crate) fn root_dir_covers(s: &Session, root: i64, paths: Vec<String>) -> R<serde_json::Value> {
    s.read(|db| scope_covers(db, paths.into_iter().map(|dir| (dir.clone(), Scope::RootDir(root, dir))).collect()))
}

/// Pictures for the cards of the groups inside a tag group.
pub(crate) fn tag_group_covers(s: &Session, ids: Vec<i64>) -> R<serde_json::Value> {
    s.read(|db| scope_covers(db, ids.into_iter().map(|id| (id.to_string(), Scope::TagGroup(id))).collect()))
}

pub(crate) fn tags_together(s: &Session, ids: &[i64], limit: i64) -> R<Vec<(i64, i64)>> {
    s.read(|db| db.tags_together(ids, limit))
}

pub(crate) fn tag_group_items(s: &Session, id: i64) -> R<Vec<i64>> {
    s.read(|db| db.tag_group_items(id))
}

pub(crate) fn paths_of(s: &Session, ids: &[i64]) -> R<Vec<String>> {
    s.read(|db| {
        let map = db.abs_paths(ids);
        Ok(ids.iter().filter_map(|i| map.get(i)).map(|p| p.to_string_lossy().to_string()).collect())
    })
}

/// What the Inspector shows for several items; `sent` is when the window asked (epoch ms), to log a request that waited long.
pub(crate) fn selection_summary(s: &Session, ids: &[i64], sent: Option<f64>) -> R<serde_json::Value> {
    let waited = sent.map(|s| now_ms() as f64 - s).unwrap_or(0.0);
    let start = std::time::Instant::now();
    let out = s.read(|db| db.selection_summary(ids));
    let took = start.elapsed().as_millis();
    if took > SLOW_READ_MS || waited > SLOW_READ_MS as f64 {
        crate::core::system::logging::info(&format!("selection summary of {} items: waited {waited:.0} ms to start, read in {took} ms", ids.len()));
    }
    out
}

/// The items of a folder and its subfolders, for exporting or sending elsewhere.
pub(crate) fn folder_items(s: &Session, id: i64) -> R<Vec<i64>> {
    s.read(|db| {
        let cat = db.field_catalog();
        Ok(db.search(&Scope::Folder(id), "", &Sort::default(), true, &cat)?.into_iter().map(|(i, _)| i).collect())
    })
}

/// The items in these places, each once, or only those of some `kinds` and `exts`.
pub(crate) fn place_items(s: &Session, places: &[Place], kinds: &[String], exts: &[String]) -> R<Vec<i64>> {
    let any = |field: &str, of: &[String]| (!of.is_empty()).then(|| format!("({})", of.iter().map(|v| format!("{field} = {}", serde_json::json!(v))).collect::<Vec<_>>().join(" OR ")));
    let query = [any("kind", kinds), any("ext", exts)].into_iter().flatten().collect::<Vec<_>>().join(" AND ");
    s.read(|db| {
        let cat = db.field_catalog();
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for p in places {
            out.extend(db.search(&p.scope(), &query, &Sort::default(), true, &cat)?.into_iter().map(|(i, _)| i).filter(|i| seen.insert(*i)));
        }
        Ok(out)
    })
}

/// How many items of each kind and extension are in these places.
pub(crate) fn place_types(s: &Session, places: &[Place]) -> R<Vec<(String, String, i64)>> {
    let scopes: Vec<Scope> = places.iter().map(Place::scope).collect();
    s.read(|db| db.types_in(&scopes))
}

/// Viewer state kept per item under a plugin namespace (`curio.reader`, `curio.models`), as earlier plugin builds kept it.
pub(crate) fn item_state(s: &Session, namespace: &str, id: i64) -> R<serde_json::Value> {
    s.read(|db| Ok(db.plugin_item_data(namespace, &[id])?.remove(&id).unwrap_or(serde_json::Value::Null)))
}

fn font_file(s: &Session, id: i64) -> R<crate::core::metadata::fonts::source::FileSource> {
    let a = s.read(|db| db.asset(id)?.ok_or_else(|| "not found".to_string()))?;
    crate::core::metadata::fonts::source::FileSource::open(Path::new(&a.abs_path))
}

/// What the viewer and thumbnails need of one face of a font item: its name, main script, axes and the characters as ranges, with the names of a collection's faces.
pub(crate) fn font_describe(s: &Session, id: i64, face: usize) -> R<serde_json::Value> {
    use crate::core::metadata::fonts::facts;
    let f = facts::read(font_file(s, id)?, face)?;
    let mut v = f.describe();
    v["face"] = serde_json::json!(face);
    v["faceNames"] = serde_json::json!(if f.faces > 1 { facts::face_names(font_file(s, id)?)? } else { vec![] });
    Ok(v)
}

/// Most characters `font_glyph_names` answers for at once.
const GLYPH_NAMES_MAX: usize = 4096;

/// The glyph names of some characters, where the font names its glyphs.
pub(crate) fn font_glyph_names(s: &Session, id: i64, face: usize, chars: &[u32]) -> R<Vec<Option<String>>> {
    crate::core::metadata::fonts::facts::glyph_names(font_file(s, id)?, face, &chars[..chars.len().min(GLYPH_NAMES_MAX)])
}

/// One face of a collection or a dfont as a font file of its own.
pub(crate) fn font_face_bytes(s: &Session, id: i64, face: usize) -> R<Vec<u8>> {
    crate::core::metadata::fonts::facts::face_file(font_file(s, id)?, face)
}
