//! The commands only a library's own window has, on the computer or phone that keeps it: its settings, locations, files, plugins and upkeep. Another device never reaches them; `calls` has those every front end shares.

use std::collections::HashSet;
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::core::api::operations::plugin_data::read_plugin_settings;
use crate::core::api::ApiError;
use crate::core::config::update_config;
use crate::core::db::pictures::UNSETTLED;
use crate::core::db::Db;
use crate::core::import::auto_import::{self, AutoImportConfig};
use crate::core::library::changes::{Changed, Parts};
use crate::core::library::{backup, edits, upkeep, LibEvent};
use crate::core::model::installation_id;
use crate::core::said::Said;
use crate::core::session::calls::{self, Answer, Runs};
use crate::core::session::pages::{self, ReadAnswer};
use crate::core::session::{media, plugins, Session};
use crate::core::store::orphans;
use crate::core::store::transfer::{self, Bring, Mode};
use crate::core::system::{filesystem, logging, phone};
use crate::core::thumbs;

type R<T> = Result<T, ApiError>;
type Call = calls::Call<ApiError>;

pub(crate) const SWITCHED: &str = "Another library was opened before the change was saved.";

pub(crate) fn find(name: &str) -> Option<&'static Call> {
    CALLS.iter().find(|c| c.name == name)
}

fn json(v: impl serde::Serialize) -> R<Answer> {
    Ok(calls::json(v)?)
}

calls! {
    // the library's settings, after the changes in `set`; `library` is the one those were made for
    library_settings(f, set: Option<Map<String, Value>>, library: Option<PathBuf>) Now => json(f.with_lib(|l| {
        if let Some(patch) = set {
            if library.is_some_and(|p| p != l.paths().root) {
                return Err(SWITCHED.into());
            }
            l.patch_settings(patch);
        }
        Ok(l.settings())
    })?);
    // `dir` for `backup-dir` and `cache-dir`
    maintenance(f, op: String, dir: Option<PathBuf>) Waiting => json(maintenance(f, &op, dir)?);
    // its backup folder, plus pre-migration copies and databases set aside by earlier restores
    backup_list(f) Beside => {
        let (dirs, id) = f.with_lib(|l| Ok((vec![l.ctx.backup_dest(), l.paths().backups.clone(), l.paths().root.clone()], l.ctx.library_id.clone())))?;
        json(backup::list_backups(&dirs, &id))
    };
    // files in the library's own folder that belong to no item: `list`, or `adopt` / `recycle` the given ones
    managed_orphans(f, action: String, paths: Vec<PathBuf>) Beside => json(managed_orphans(f, &action, paths)?);
    // file work that is waiting or failed (`list`), or act on failed ops: `retry` or `forget` (the file stays where it is)
    file_ops(f, action: String, ids: Vec<i64>) Writing => json(file_ops(f, &action, ids)?);
    // `copy_in` / `move_in` bring linked items into the library's store (into `folder`, which they join, when given), `to_folder` moves files to `dir`, and `to_dir` moves `ids` into `root`/`path`, where `copy_to_dir` makes copies of them
    transfer(f, action: String, ids: Vec<i64>, folder: Option<i64>, root: Option<i64>, path: Option<String>, dir: Option<PathBuf>) Beside => json(transfer(f, action, ids, folder, root, path, dir)?);
    // the directories inside Full-access locations, and what goes between the library's folders and its locations: moved with `move_files`, else copied into a location and linked into the library, or copied there too with `copy_files`; `to_library` without a path takes a whole location, which goes once everything in it is in the library
    location_dir_op(f, op: String, root: i64, path: Option<String>, name: Option<String>, to_root: Option<i64>, to_path: Option<String>, folder: Option<i64>, move_files: Option<bool>, copy_files: Option<bool>) Waiting => {
        json(location_dir_op(f, op, DirArgs { root, path: path.unwrap_or_default(), name, to_root, to_path, folder, move_files: move_files.unwrap_or(false), copy_files: copy_files.unwrap_or(false) })?)
    };
    // a location's place in the list, its watching and showing it in the file manager; the rest goes through the API's `location.*`
    root_op(f, op: String, id: i64, flag: Option<bool>, before: Option<i64>) Beside => json(root_op(f, &op, id, flag, before)?);
    // how many files an import would copy onto names already taken in their folders, plus the library's clash policy
    import_clashes(f, paths: Vec<PathBuf>, copy: bool, folder: Option<i64>) Beside => {
        let (scan, lp, policy) = f.with_lib(|l| Ok((l.ctx_scan_options(), l.paths().clone(), l.settings().import_clash)))?;
        let (count, identical, names) = if policy == "ask" { f.read(|db| crate::core::import::count_clashes(db, &lp, &paths, copy, folder, &scan))? } else { (0, 0, vec![]) };
        json(json!({"count": count, "identical": identical, "names": names, "policy": policy}))
    };
    cancel_import(f) Now => json(f.with_lib(|l| {
        l.cancel_jobs();
        Ok(())
    })?);
    // the watched folders, and which of them can run here
    auto_import_get(f) Beside => json(watched(f)?);
    // what the person just made or changed here counts as allowed; one that arrived with the library and wasn't touched keeps waiting for `auto_import_allow`. `library` is the one they were read from
    auto_import_save(f, library: PathBuf, config: AutoImportConfig) Beside => json(save_watched(f, library, config)?);
    auto_import_allow(f, id: String) Beside => {
        let cfg = f.with_lib(|l| Ok(l.settings().auto_import))?;
        auto_import::allow(&cfg.watches.iter().filter(|w| w.id == id).map(auto_import::fingerprint).collect::<Vec<_>>());
        json(watched(f)?)
    };
    // looks through one now
    auto_import_run(f, id: String) Beside => json(f.with_lib(|l| {
        let cfg = l.settings().auto_import;
        let w = cfg.watches.iter().find(|w| w.id == id).ok_or("That watched folder isn't there.")?;
        if !auto_import::load_approvals().contains(&auto_import::fingerprint(w)) {
            return Err("Allow this folder on this computer first.".into());
        }
        if let Some(p) = f.read(|db| Ok(auto_import::stopped(db, l.paths(), w)))? {
            return Err(p.text().to_string());
        }
        l.run_auto_import_watch(id);
        Ok(())
    })?);
    plugin_list(f) Beside => json(plugins::list(f)?);
    plugin_op(f, op: String, id: Option<String>, enabled: Option<bool>, granted: Option<Vec<String>>, ids: Option<Vec<i64>>, kind: Option<String>, dir: Option<PathBuf>) Waiting => json(plugins::op(f, &op, id, enabled, granted, ids, kind, dir)?);
    plugin_settings_get(f, plugin: String) Beside => json(read_plugin_settings(&f.host.plugin_settings_dir(), &plugin));
    // the work plugins' pages do in the window (web/src/plugins/pageJobs.js): thumbnails, files to read and downloads
    page_jobs(f, limit: i64, skip: Option<Vec<i64>>) Beside => json(media::page_jobs(f, limit, &skip.unwrap_or_default())?);
    // without `image` the system's thumbnailer gets a try
    page_job_done(f, id: i64, uid: String, ver: Option<i64>, image: Option<String>, width: Option<i64>, height: Option<i64>) Waiting => json(media::page_thumb_done(f, id, &uid, ver, image, width, height)?);
    page_reads(f, limit: usize, skip: Option<Vec<(i64, String)>>) Beside => json(pages::reads(f, limit, &skip.unwrap_or_default(), &Default::default())?);
    page_read_done(f, id: i64, uid: String, reader: String, mode: i64, values: Option<Map<String, Value>>, error: Option<String>, timed_out: bool) Beside => json(pages::read_done(f, ReadAnswer { id, uid, reader, mode, values, error, timed_out })?);
    downloads_page_claim(f, fresh: Option<bool>) Beside => json(f.downloads()?.claim_page(fresh.unwrap_or(false)));
    downloads_page_unopened(f, id: String) Beside => json(f.downloads()?.page_unopened(&id));
    // how many downloads run at once
    downloads_concurrency_set(f, limit: usize) Beside => {
        let limit = limit.clamp(1, 6);
        update_config(|cfg| cfg.max_concurrent_downloads = Some(limit))?;
        json(f.downloads()?.set_concurrency(limit))
    };
}

fn watched(s: &Session) -> R<Value> {
    let (mut cfg, paths) = s.with_lib(|l| Ok((l.settings().auto_import, l.paths().clone())))?;
    // the window has no switch for all of them, so where they are off together each shows as off
    if !cfg.enabled {
        cfg.enabled = true;
        cfg.watches.iter_mut().for_each(|w| w.enabled = false);
    }
    let approved = auto_import::load_approvals();
    let watches: Vec<Value> = s.read(|db| Ok(cfg.watches.iter().map(|w| {
        let offline = auto_import::watch_offline(w);
        json!({"id": w.id, "allowed": approved.contains(&auto_import::fingerprint(w)), "problem": if offline { None } else { auto_import::stopped(db, &paths, w) }, "leaves": auto_import::left_alone(db, w), "offline": offline})
    }).collect()))?;
    Ok(json!({"config": cfg, "watches": watches, "library": paths.root}))
}

fn save_watched(s: &Session, library: PathBuf, config: AutoImportConfig) -> R<Value> {
    let patch = Map::from_iter([("auto_import".to_string(), serde_json::to_value(&config).map_err(|e| e.to_string())?)]);
    s.with_lib(|l| {
        if l.paths().root != library {
            return Err(SWITCHED.into());
        }
        let before: HashSet<String> = l.settings().auto_import.watches.iter().map(auto_import::fingerprint).collect();
        auto_import::allow(&config.watches.iter().map(auto_import::fingerprint).filter(|f| !before.contains(f)).collect::<Vec<_>>());
        l.patch_settings(patch);
        Ok(())
    })?;
    watched(s)
}

fn maintenance(s: &Session, op: &str, dir: Option<PathBuf>) -> Result<String, String> {
    let given = || dir.clone().ok_or("no folder was given");
    match op {
        "backup-dir" | "backup-default" => {
            let to = if op == "backup-dir" { given()?.to_string_lossy().to_string() } else { String::new() };
            return s.with_lib(|lib| {
                lib.patch_settings(Map::from_iter([("backup_dir".to_string(), Value::String(to))]));
                Ok(format!("New backups go to {}", lib.ctx.backup_dest().display()))
            });
        }
        "cache-dir" | "cache-default" => {
            let to = if op == "cache-dir" { Some(given()?) } else { None };
            update_config(|cfg| cfg.cache_dir = to)?;
            return Ok("Applies when the library reopens".into());
        }
        // on a connection of its own: one that searched before an edit still has the search index in mind as it was, and calls the new one malformed
        // not under the library lock: the status poll waits on it, so a long check would freeze the window
        "integrity" => {
            let path = s.with_lib(|lib| Ok(lib.paths().db.clone()))?;
            return Ok(format!("Integrity check: {}", Db::open_unmigrated(&path)?.integrity_check(false)?.join(", ")));
        }
        "paths" => {
            let (root, db_path, thumbs, backups, id) = s.with_lib(|lib| Ok((lib.paths().root.clone(), lib.paths().db.clone(), lib.paths().thumbs.clone(), lib.ctx.backup_dest(), lib.ctx.library_id.clone())))?;
            let db_size = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
            let mut wal_os = db_path.as_os_str().to_os_string();
            wal_os.push("-wal");
            let wal_size = std::fs::metadata(PathBuf::from(wal_os)).map(|m| m.len()).unwrap_or(0);
            let (schema, backup, (logical_bytes, freelist)) = s.read(|db| Ok((db.schema_version(), upkeep::backup_status(db), db.page_bytes())))?;
            let db_freelist = freelist.saturating_add(db_size.saturating_sub(logical_bytes));
            return Ok(json!({"root": root, "thumbs": thumbs, "backups": backups, "schema": schema, "library_id": id, "installation_id": installation_id(), "backup": backup, "db_size": db_size, "wal_size": wal_size, "db_freelist": db_freelist}).to_string());
        }
        _ => {}
    }
    s.with_lib(|lib| match op {
        "backup" => {
            lib.backup_now();
            Ok("Backing up".into())
        }
        "optimize" => {
            lib.maintenance();
            Ok("Optimizing in the background".into())
        }
        "rescan" => {
            lib.scan_all();
            Ok(String::new())
        }
        "clear-thumbs" => {
            let paths = lib.paths().clone();
            lib.job(move |db, _| {
                upkeep::keep_folder_covers(db, &paths);
                // one an earlier version wrote may be a choice that is nowhere else, and is made again once somebody looked
                let stay = db.unsettled_thumbs(&paths.thumbs)?;
                thumbs::clear(&paths.thumbs, &stay);
                db.conn.execute(&format!("UPDATE assets SET thumb_state = 0, thumb_ver = thumb_ver + 1 WHERE NOT ({UNSETTLED})"), []).map_err(|e| e.to_string())?;
                Ok(Changed::parts(Parts::SIDEBAR))
            });
            lib.kick_thumbs();
            Ok("Thumbnails will be rebuilt".into())
        }
        other => Err(format!("unknown op {other}")),
    })
}

fn managed_orphans(s: &Session, action: &str, paths: Vec<PathBuf>) -> Result<Value, String> {
    let lp = s.with_lib(|l| Ok(l.paths().clone()))?;
    if action == "list" {
        let found = s.read(|db| orphans::managed_orphans(db, &lp, false))?;
        let items: Vec<String> = found.iter().take(200).map(|p| p.to_string_lossy().to_string()).collect();
        return Ok(json!({ "count": found.len(), "items": items }));
    }
    let adopt = match action {
        "adopt" => true,
        "recycle" => false,
        other => return Err(format!("unknown action {other}")),
    };
    s.with_lib(|l| {
        l.job(move |db, ctx| {
            if adopt {
                let ids = orphans::adopt_orphans(db, &lp, &paths)?;
                ctx.send(LibEvent::Done(Said::new("results.orphans.adopted", json!({"count": ids.len()}), format!("{} files added back to the library", ids.len()))));
                return Ok(Changed::added(&ids, "window"));
            }
            let n = orphans::recycle_orphans(db, &lp, &paths)?;
            // a phone has no bin for files of the library
            let said = if phone::is_phone() { Said::new("results.orphans.deleted", json!({"count": n}), format!("{n} files deleted")) } else { Said::new("results.orphans.recycled", json!({"count": n}), format!("{n} files moved to the Recycle Bin")) };
            ctx.send(LibEvent::Done(said));
            Ok(Changed::default())
        });
        if adopt {
            l.kick_thumbs();
        }
        Ok(json!({}))
    })
}

fn file_ops(s: &Session, action: &str, ids: Vec<i64>) -> Result<Value, String> {
    if action == "list" {
        return s.read(|db| {
            let (pending, failed) = db.file_op_counts()?;
            let mut items = vec![];
            for op in db.file_ops(None, Some("failed"), 200)? {
                let path = db.file_op_path(&op).map(|p| p.to_string_lossy().to_string()).unwrap_or(op.rel_path.clone());
                items.push(json!({ "id": op.id, "kind": op.kind, "path": path, "error": op.error, "at": op.created_at }));
            }
            Ok(json!({ "pending": pending, "failed": failed, "items": items }))
        });
    }
    let retry = match action {
        "retry" => true,
        "forget" => false,
        other => return Err(format!("unknown action {other}")),
    };
    s.write_answered(move |db| edits::retry_file_ops(db, &ids, retry).map(|_| Changed::default()))?;
    s.with_lib(|l| {
        l.kick_file_ops();
        Ok(())
    })?;
    Ok(json!({}))
}

fn transfer(s: &Session, action: String, ids: Vec<i64>, folder: Option<i64>, root: Option<i64>, path: Option<String>, dir: Option<PathBuf>) -> Result<bool, String> {
    s.with_lib(|lib| {
        let style = lib.settings().name_suffix;
        let lp = lib.paths().clone();
        lib.job(move |db, ctx| {
            let into_location = matches!(action.as_str(), "to_dir" | "copy_to_dir");
            let target_dir = if into_location {
                let rid = root.ok_or("no destination location")?;
                let r = db.root(rid).ok_or("no such location")?;
                let rel = path.as_deref().unwrap_or("").trim_matches('/');
                let d = if rel.is_empty() { PathBuf::from(&r.path) } else { filesystem::db_to_abs(&r.path, rel) };
                Some(d)
            } else {
                dir
            };
            let out = match (action.as_str(), &target_dir) {
                ("copy_in", _) => transfer::into_library(db, &lp, &ids, Mode::Copy, folder, style)?,
                ("move_in", _) => transfer::into_library(db, &lp, &ids, Mode::Move, folder, style)?,
                ("to_folder" | "to_dir", Some(d)) => transfer::to_folder(db, &ids, d, style)?,
                ("copy_to_dir", Some(d)) => transfer::copy_to_folder(db, &lp, &ids, d, style)?,
                (other, _) => return Err(format!("unknown transfer {other}")),
            };
            for p in &out.problems {
                logging::warn(&format!("moving files: {p}"));
            }
            if let Some(first) = out.problems.first() {
                ctx.send(LibEvent::Error(Said::from(first.as_str()).and_more(out.problems.len())));
            }
            if !out.moved.is_empty() {
                let n = out.moved.len();
                let items = format!("{n} item{}", if n == 1 { "" } else { "s" });
                let args = json!({"count": n, "linked": out.linked});
                ctx.send(LibEvent::Done(match action.as_str() {
                    "copy_in" if out.linked == n => Said::new("results.transfer.linked", args, format!("{items} brought into the library as hard links, taking no extra space")),
                    "copy_in" if out.linked > 0 => Said::new("results.transfer.partlyLinked", args, format!("{items} brought into the library, {} as hard links", out.linked)),
                    "copy_in" => Said::new("results.transfer.copied", args, format!("{items} copied into the library")),
                    "move_in" => Said::new("results.transfer.movedIn", args, format!("{items} moved into the library")),
                    "copy_to_dir" => Said::new("results.transfer.copiedOut", args, format!("{items} copied")),
                    _ => Said::new("results.transfer.moved", args, format!("{items} moved")),
                }));
            }
            let changed = if action == "copy_to_dir" { Changed::added(&out.moved, "duplicate") } else { Changed::files(&out.moved) };
            Ok(changed.with(Parts::LOCATIONS))
        });
        // sources of moves across drives wait in the Recycle Bin queue
        lib.kick_file_ops();
        lib.kick_thumbs();
        Ok(true)
    })
}

struct DirArgs {
    root: i64,
    path: String,
    name: Option<String>,
    to_root: Option<i64>,
    to_path: Option<String>,
    folder: Option<i64>,
    move_files: bool,
    copy_files: bool,
}

fn location_dir_op(s: &Session, op: String, args: DirArgs) -> R<Value> {
    if op == "reveal" {
        let abs = s.read(|db| {
            let r = db.root(args.root).ok_or_else(|| "no such location".to_string())?;
            let rel = args.path.trim_matches('/');
            Ok(if rel.is_empty() { PathBuf::from(&r.path) } else { filesystem::db_to_abs(&r.path, rel) })
        })?;
        filesystem::open_default(&abs)?;
        return Ok(json!({"ok": true}));
    }
    let (tx, rx) = crossbeam_channel::bounded(1);
    s.with_lib(|lib| {
        let style = lib.settings().name_suffix;
        let lp = lib.paths().clone();
        lib.job(move |db, ctx| {
            let DirArgs { root, path: rel, name, to_root, to_path, folder, move_files, copy_files } = args;
            let res: Result<(Value, Changed), Said> = match op.as_str() {
                "create" => {
                    let n = name.as_deref().unwrap_or("New folder");
                    transfer::create_dir(db, root, &rel, n).map(|created| (json!({ "path": created }), Changed::parts(Parts::LOCATIONS))).map_err(Said::from)
                }
                "rename" => {
                    let n = name.as_deref().unwrap_or("");
                    transfer::rename_dir(db, root, &rel, n).map(|(new_path, ids)| (json!({ "path": new_path }), Changed::files(&ids).with(Parts::LOCATIONS)))
                }
                "delete" => transfer::delete_dir(db, root, &rel).map(|ids| {
                    let ch = if ids.is_empty() { Changed::parts(Parts::LOCATIONS) } else { Changed::removed(&ids, true).with(Parts::LOCATIONS | Parts::FOLDERS | Parts::TAGS) };
                    (json!({ "deleted": ids.len() }), ch)
                }),
                "move" => {
                    let dst_root = to_root.unwrap_or(root);
                    let dst_parent = to_path.as_deref().unwrap_or("");
                    transfer::move_dir(db, root, &rel, dst_root, dst_parent, style).map(|(new_path, ids, problems)| {
                        for p in &problems {
                            logging::warn(&format!("moving folder: {p}"));
                        }
                        if let Some(first) = problems.first() {
                            ctx.send(LibEvent::Error(Said::from(first.as_str()).and_more(problems.len())));
                        }
                        (json!({ "path": new_path, "moved": ids.len() }), Changed::files(&ids).with(Parts::LOCATIONS))
                    })
                }
                "copy" => {
                    let (dst_root, dst_parent) = (to_root.unwrap_or(root), to_path.as_deref().unwrap_or(""));
                    transfer::copy_dir(db, &lp, root, &rel, dst_root, dst_parent, style).map(|(new_path, ids, problems)| {
                        for p in &problems {
                            logging::warn(&format!("copying folder: {p}"));
                        }
                        if let Some(first) = problems.first() {
                            ctx.send(LibEvent::Error(Said::from(first.as_str()).and_more(problems.len())));
                        }
                        (json!({ "path": new_path, "copied": ids.len() }), Changed::added(&ids, "duplicate").with(Parts::LOCATIONS))
                    })
                }
                "to_library" => {
                    let bring = if move_files { Bring::Move } else if copy_files { Bring::Copy } else { Bring::Link };
                    transfer::location_dir_to_library(db, &lp, root, &rel, folder, bring, style).and_then(|(fid, out)| {
                        for p in &out.problems {
                            logging::warn(&format!("bringing a folder into the library: {p}"));
                        }
                        if let Some(first) = out.problems.first() {
                            ctx.send(LibEvent::Error(Said::from(first.as_str()).and_more(out.problems.len())));
                        }
                        // the whole location is in the library now
                        let removed = rel.trim_matches('/').is_empty() && out.problems.is_empty() && transfer::remove_taken(db, root, move_files).unwrap_or_else(|e| {
                            logging::error(&format!("removing a location: {e}"));
                            false
                        });
                        if removed {
                            ctx.cancel_root(root);
                        }
                        let ch = Changed::files(&out.moved).with(Parts::FOLDERS | Parts::LOCATIONS);
                        Ok((json!({ "folder": fid, "moved": out.moved.len(), "linked": out.linked, "problems": out.problems.len(), "removed": removed }), ch))
                    })
                }
                "from_library" => {
                    let fid = folder.ok_or("no folder")?;
                    transfer::library_folder_to_location(db, &lp, fid, root, &rel, move_files, style).map(|(new_path, out, removed_all)| {
                        for p in &out.problems {
                            logging::warn(&format!("library folder to location: {p}"));
                        }
                        if let Some(first) = out.problems.first() {
                            ctx.send(LibEvent::Error(Said::from(first.as_str()).and_more(out.problems.len())));
                        }
                        let ch = if move_files { Changed::files(&out.moved).with(Parts::FOLDERS | Parts::LOCATIONS) } else { Changed::added(&out.moved, "duplicate").with(Parts::LOCATIONS) };
                        (json!({ "path": new_path, "moved": out.moved.len(), "removedAll": removed_all, "problems": out.problems.len() }), ch)
                    })
                    .map_err(Said::from)
                }
                other => Err(format!("unknown location dir op {other}").into()),
            };
            match res {
                Ok((val, ch)) => {
                    let _ = tx.send(Ok(val));
                    Ok(ch)
                }
                Err(e) => {
                    // the window that asked says it
                    logging::error(&e.text());
                    let _ = tx.send(Err(ApiError::said("failed", e)));
                    Ok(Changed::default())
                }
            }
        });
        lib.kick_file_ops();
        lib.kick_thumbs();
        Ok(())
    })?;
    rx.recv().map_err(|_| "The operation was interrupted")?
}

fn root_op(s: &Session, op: &str, id: i64, flag: Option<bool>, before: Option<i64>) -> Result<(), String> {
    match op {
        "reveal" => {
            let path = s.read(|db| db.root(id).map(|r| r.path).ok_or_else(|| "no such location".into()))?;
            filesystem::open_default(path.as_ref())
        }
        "place" => s.write(move |db| {
            db.place_root(id, before)?;
            Ok(Changed::parts(Parts::LOCATIONS))
        }),
        "watch" => s.write(move |db| {
            db.set_root_flags(id, true, flag.unwrap_or(true))?;
            Ok(Changed::parts(Parts::LOCATIONS))
        }),
        other => Err(format!("unknown root op {other}")),
    }
}
