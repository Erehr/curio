//! Bringing files in: picking and adding them, transfers and their clashes, the clipboard, Eagle libraries, locations, relinking and copies.

use crate::desktop::AppState;
use crate::desktop::R;
use std::path::{Path, PathBuf};
use std::time::Duration;
use crate::core::library::{changes::Changed, LibEvent, changes::Parts};
use crate::core::system::logging;
use crate::core::model::*;
use crate::core::library::edits;
use crate::core::said::Said;
use crate::core::store::OnClash;
use crate::desktop::files::leave_transfer;

#[tauri::command]
pub(super) async fn pick(kind: String, title: Option<String>) -> Option<Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let d = match title {
            Some(t) => rfd::FileDialog::new().set_title(t),
            None => rfd::FileDialog::new(),
        };
        let r: Option<Vec<PathBuf>> = match kind.as_str() {
            "folder" => d.pick_folder().map(|p| vec![p]),
            "files" => d.pick_files(),
            "file" => d.pick_file().map(|p| vec![p]),
            "image" => d.add_filter(crate::desktop::locale::text("dialog.pictures", &[]), &["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "avif"]).pick_file().map(|p| vec![p]),
            "subtitles" => d.add_filter(crate::desktop::locale::text("dialog.subtitles", &[]), &["srt", "vtt"]).pick_file().map(|p| vec![p]),
            _ => None,
        };
        r.map(|v| v.into_iter().map(|p| p.to_string_lossy().to_string()).collect())
    })
    .await
    .ok()
    .flatten()
}

/// Move items' files between the library and its locations: `copy_in` / `move_in` bring linked items into the library's store (into `folder`, which they join, when given), `to_folder` moves files into a folder picked here, and `to_dir` moves `ids` into `root`/`path`. For `copy_in`/`move_in` with `root`, the items are all those of that location or its folder `path`. Returns false when the picker was cancelled.
#[tauri::command]
pub(super) async fn transfer(state: tauri::State<'_, AppState>, action: String, ids: Vec<i64>, folder: Option<i64>, root: Option<i64>, path: Option<String>) -> R<bool> {
    use crate::core::store::transfer::{self, Mode};
    let dir = if action == "to_folder" {
        let picked = tauri::async_runtime::spawn_blocking(|| rfd::FileDialog::new().set_title(crate::desktop::locale::text("dialog.moveFiles", &[])).pick_folder()).await.map_err(|e| e.to_string())?;
        match picked {
            Some(d) => Some(d),
            None => return Ok(false),
        }
    } else {
        None
    };
    state.with_lib(|lib| {
        let style = lib.settings().name_suffix;
        let lp = lib.paths().clone();
        lib.job(move |db, ctx| {
            let (ids, target_dir) = if action == "to_dir" {
                let rid = root.ok_or("no destination location")?;
                let r = db.root(rid).ok_or("no such location")?;
                let rel = path.as_deref().unwrap_or("").trim_matches('/');
                let d = if rel.is_empty() { PathBuf::from(&r.path) } else { crate::core::system::filesystem::db_to_abs(&r.path, rel) };
                (ids, Some(d))
            } else {
                let ids = match root {
                    Some(r) => db.items_under(r, path.as_deref())?,
                    None => ids,
                };
                (ids, dir)
            };
            let out = match (action.as_str(), &target_dir) {
                ("copy_in", _) => transfer::into_library(db, &lp, &ids, Mode::Copy, folder, style)?,
                ("move_in", _) => transfer::into_library(db, &lp, &ids, Mode::Move, folder, style)?,
                ("to_folder" | "to_dir", Some(d)) => transfer::to_folder(db, &ids, d, style)?,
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
                let args = serde_json::json!({"count": n, "linked": out.linked});
                ctx.send(LibEvent::Done(match action.as_str() {
                    "copy_in" if out.linked == n => Said::new("results.transfer.linked", args, format!("{items} brought into the library as hard links, taking no extra space")),
                    "copy_in" if out.linked > 0 => Said::new("results.transfer.partlyLinked", args, format!("{items} brought into the library, {} as hard links", out.linked)),
                    "copy_in" => Said::new("results.transfer.copied", args, format!("{items} copied into the library")),
                    "move_in" => Said::new("results.transfer.movedIn", args, format!("{items} moved into the library")),
                    _ => Said::new("results.transfer.moved", args, format!("{items} moved")),
                }));
            } else if root.is_some() && action != "to_dir" && out.problems.is_empty() {
                ctx.send(LibEvent::Done(Said::new("results.transfer.allThere", serde_json::Value::Null, "Every item there is already in the library")));
            }
            Ok(Changed::files(&out.moved).with(Parts::LOCATIONS))
        });
        // sources of moves across drives wait in the Recycle Bin queue
        lib.kick_file_ops();
        Ok(true)
    })
}

/// Operations on directories inside Full-access locations and cross-moves between Library Folders and Locations.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(super) async fn location_dir_op(
    state: tauri::State<'_, AppState>,
    op: String,
    root: i64,
    path: Option<String>,
    name: Option<String>,
    to_root: Option<i64>,
    to_path: Option<String>,
    folder: Option<i64>,
    move_files: Option<bool>,
) -> R<serde_json::Value> {
    use crate::core::store::transfer;
    if op == "reveal" {
        let abs = state.read(|db| {
            let r = db.root(root).ok_or_else(|| "no such location".to_string())?;
            let rel = path.as_deref().unwrap_or("").trim_matches('/');
            Ok(if rel.is_empty() { PathBuf::from(&r.path) } else { crate::core::system::filesystem::db_to_abs(&r.path, rel) })
        })?;
        crate::core::system::filesystem::open_default(&abs)?;
        return Ok(serde_json::json!({ "ok": true }));
    }
    let (tx, rx) = crossbeam_channel::bounded(1);
    state.with_lib(|lib| {
        let style = lib.settings().name_suffix;
        let lp = lib.paths().clone();
        lib.job(move |db, ctx| {
            let rel = path.unwrap_or_default();
            let res: Result<(serde_json::Value, Changed), String> = match op.as_str() {
                "create" => {
                    let n = name.as_deref().unwrap_or("New folder");
                    transfer::create_dir(db, root, &rel, n).map(|created| (serde_json::json!({ "path": created }), Changed::parts(Parts::LOCATIONS)))
                }
                "rename" => {
                    let n = name.as_deref().unwrap_or("");
                    transfer::rename_dir(db, root, &rel, n).map(|(new_path, ids)| (serde_json::json!({ "path": new_path }), Changed::files(&ids).with(Parts::LOCATIONS)))
                }
                "delete" => transfer::delete_dir(db, root, &rel).map(|ids| {
                    let ch = if ids.is_empty() { Changed::parts(Parts::LOCATIONS) } else { Changed::removed(&ids, true).with(Parts::LOCATIONS | Parts::FOLDERS | Parts::TAGS) };
                    (serde_json::json!({ "deleted": ids.len() }), ch)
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
                        (serde_json::json!({ "path": new_path, "moved": ids.len() }), Changed::files(&ids).with(Parts::LOCATIONS))
                    })
                }
                "to_library" => {
                    let mv = move_files.unwrap_or(false);
                    transfer::location_dir_to_library(db, &lp, root, &rel, folder, mv, style).map(|(fid, out)| {
                        for p in &out.problems {
                            logging::warn(&format!("moving folder to library: {p}"));
                        }
                        if let Some(first) = out.problems.first() {
                            ctx.send(LibEvent::Error(Said::from(first.as_str()).and_more(out.problems.len())));
                        }
                        let ch = Changed::files(&out.moved).with(Parts::FOLDERS | Parts::LOCATIONS);
                        (serde_json::json!({ "folder": fid, "moved": out.moved.len(), "problems": out.problems.len() }), ch)
                    })
                }
                "from_library" => {
                    let fid = folder.ok_or("no folder")?;
                    transfer::library_folder_to_location(db, fid, root, &rel, style).map(|(new_path, out, removed_all)| {
                        for p in &out.problems {
                            logging::warn(&format!("moving library folder to location: {p}"));
                        }
                        if let Some(first) = out.problems.first() {
                            ctx.send(LibEvent::Error(Said::from(first.as_str()).and_more(out.problems.len())));
                        }
                        let ch = Changed::files(&out.moved).with(Parts::FOLDERS | Parts::LOCATIONS);
                        (serde_json::json!({ "path": new_path, "moved": out.moved.len(), "removedAll": removed_all, "problems": out.problems.len() }), ch)
                    })
                }
                other => Err(format!("unknown location dir op {other}")),
            };
            match res {
                Ok((val, ch)) => {
                    let _ = tx.send(Ok(val));
                    Ok(ch)
                }
                Err(e) => {
                    let _ = tx.send(Err(e.clone()));
                    Err(e)
                }
            }
        });
        lib.kick_file_ops();
        Ok(())
    })?;
    tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|_| "The operation was interrupted".to_string())?
}

/// How many files an import would copy onto names already taken in their folders, plus the library's clash policy.
#[tauri::command]
pub(super) async fn import_clashes(state: tauri::State<'_, AppState>, paths: Vec<String>, copy: bool, folder: Option<i64>) -> R<serde_json::Value> {
    let files: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let (scan, lp, policy) = state.with_lib(|l| Ok((l.ctx_scan_options(), l.paths().clone(), l.settings().import_clash)))?;
    let (count, identical, names) = if policy == "ask" {
        state.read(|db| crate::core::import::count_clashes(db, &lp, &files, copy, folder, &scan))?
    } else {
        (0, 0, vec![])
    };
    Ok(serde_json::json!({ "count": count, "identical": identical, "names": names, "policy": policy }))
}

/// Files handed over by another window, the API or the command line, linked where they are.
pub(super) fn add_files(state: &AppState, paths: Vec<PathBuf>, how: &'static str) -> R<()> {
    state.with_lib(|lib| edits::add_paths(lib, paths, false, false, false, None, OnClash::Keep, None, None, how))
}

/// Receive a cross-library transfer package synchronously on the scanner thread, returning only after every file is copied (and verified when requested) and committed.
pub(super) fn receive_transfer_package(state: &AppState, pkg: crate::core::import::transfer::TransferPackage) -> R<crate::core::import::transfer::Delivered> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    state.with_lib(|lib| {
        let style = lib.settings().name_suffix;
        let lp = lib.paths().clone();
        lib.job(move |db, ctx| {
            let opts = ctx.scan_options();
            let started = chrono::Utc::now().timestamp_millis();
            let how: &'static str = if pkg.how == "api" { "api" } else { "window" };
            let progress = |done: usize, total: usize, name: &str| {
                *ctx.import.lock() = Some(crate::core::library::ImportState { done, total, name: name.to_string(), started, watch_id: None, phase: None });
            };
            let res = crate::core::import::transfer::receive_transfer(db, &lp, &pkg, style, &opts, &progress, &ctx.cancel);
            *ctx.import.lock() = None;
            match res {
                Ok(got) => {
                    let mut ch = if got.ids.is_empty() { Changed::default() } else { Changed::added(&got.ids, how) };
                    if got.delivered.folders > 0 || got.covers_changed {
                        ch = ch.with(Parts::FOLDERS);
                    }
                    if !got.ids.is_empty() {
                        ch = ch.with(Parts::TAGS);
                        ctx.thumbs_wanted.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    let _ = tx.send(Ok(got.delivered));
                    Ok(ch)
                }
                Err(e) => {
                    let _ = tx.send(Err(e.clone()));
                    Err(e)
                }
            }
        });
        Ok(())
    })?;
    rx.recv().map_err(|_| "The receiving library closed before the transfer finished".to_string())?
}

/// How often an import under way refreshes what's on screen.
const IMPORT_REFRESH: Duration = Duration::from_millis(400);

#[tauri::command]
pub(super) fn cancel_import(state: tauri::State<AppState>) -> R<()> {
    state.with_lib(|l| {
        l.cancel_jobs();
        Ok(())
    })
}

#[tauri::command]
pub(super) async fn import_clipboard(state: tauri::State<'_, AppState>, folder: Option<i64>) -> R<String> {
    // files copied in a file manager come first: they can carry a picture of their icon too
    let files = crate::core::system::clipboard::clipboard_files();
    if !files.is_empty() {
        return Ok(format!("files\n{}", files.join("\n")));
    }
    let image = crate::core::system::clipboard::clipboard_image_png();
    match image {
        Ok(png) => state.with_lib(|lib| {
            let style = lib.settings().name_suffix;
            let lp = lib.paths().clone();
            let name = format!("Pasted {}.png", chrono::Local::now().format("%Y-%m-%d %H-%M-%S"));
            lib.job(move |db, _| {
                let id = crate::core::import::import_bytes(db, &lp, &name, &png, None, folder, style)?;
                Ok(Changed::added(&[id], "window"))
            });
            lib.kick_thumbs();
            Ok("image".into())
        }),
        Err(_) => Ok(crate::core::system::clipboard::clipboard_text().unwrap_or_default()),
    }
}

#[tauri::command]
pub(super) async fn import_dot_library(state: tauri::State<'_, AppState>, copy: Option<bool>) -> R<bool> {
    let Some(d) = tauri::async_runtime::spawn_blocking(|| rfd::FileDialog::new().set_title(crate::desktop::locale::text("dialog.eagleLibrary", &[])).pick_folder()).await.map_err(|e| e.to_string())? else { return Ok(false) };
    let copy = copy.unwrap_or(false);
    state.with_lib(|lib| {
        let style = lib.settings().name_suffix;
        let lp = lib.paths().clone();
        let links = lib.hard_links();
        lib.job(move |db, ctx| {
            let (s, added_ids) = if copy {
                let started = chrono::Utc::now().timestamp_millis();
                let batch = std::cell::RefCell::new((Vec::new(), std::time::Instant::now()));
                let step = |s: crate::core::import::ImportStep| {
                    *ctx.import.lock() = Some(crate::core::library::ImportState { done: s.done, total: s.total, name: s.name.to_string(), started, watch_id: None, phase: s.phase });
                    let mut b = batch.borrow_mut();
                    b.0.extend_from_slice(s.new);
                    if !b.0.is_empty() && b.1.elapsed() >= IMPORT_REFRESH {
                        ctx.send(LibEvent::Changed(Changed { provisional: true, ..Changed::added(&b.0, "window") }));
                        ctx.thumbs_wanted.store(true, std::sync::atomic::Ordering::Relaxed);
                        b.0.clear();
                        b.1 = std::time::Instant::now();
                    }
                };
                let got = crate::core::import::eagle::import_dot_library_copy(db, &lp, &d, None, style, links, &step, &ctx.cancel);
                *ctx.import.lock() = None;
                let (s, ids) = got?;
                ctx.thumbs_wanted.store(true, std::sync::atomic::Ordering::Relaxed);
                (s, ids)
            } else {
                (crate::core::import::eagle::import_dot_library(db, &d, None)?, vec![])
            };
            let _ = ctx.events.send(LibEvent::Done(crate::core::import::eagle::eagle_report(&s, copy)));
            Ok(if added_ids.is_empty() { Changed::structure() } else { Changed::added(&added_ids, "window").with(Parts::ALL) })
        });
        lib.kick_thumbs();
        Ok(true)
    })
}

/// A location's place in the list, its watching and showing it in the file manager; the rest goes through the API's `location.*`.
#[tauri::command]
pub(super) async fn root_op(state: tauri::State<'_, AppState>, op: String, id: i64, flag: Option<bool>, before: Option<i64>) -> R<()> {
    if op == "reveal" {
        let path = state.read(|db| db.root(id).map(|r| r.path).ok_or_else(|| "no such location".into()))?;
        return crate::core::system::filesystem::open_default(Path::new(&path));
    }
    state.with_lib(|lib| {
        match op.as_str() {
            "place" => lib.write(move |db, _| {
                db.place_root(id, before)?;
                Ok(Changed::parts(Parts::LOCATIONS))
            }),
            "watch" => {
                let on = flag.unwrap_or(true);
                lib.write(move |db, _| {
                    db.set_root_flags(id, true, on)?;
                    Ok(Changed::parts(Parts::LOCATIONS))
                });
            }
            other => return Err(format!("unknown root op {other}")),
        }
        Ok(())
    })
}

#[tauri::command]
pub(super) async fn relink(state: tauri::State<'_, AppState>, id: i64) -> R<bool> {
    let Some(f) = tauri::async_runtime::spawn_blocking(|| rfd::FileDialog::new().set_title(crate::desktop::locale::text("dialog.relink", &[])).pick_file()).await.map_err(|e| e.to_string())? else { return Ok(false) };
    state.with_lib(|lib| {
        lib.job(move |db, _| {
            let f = crate::core::system::filesystem::canonical(&f);
            let roots = db.roots()?;
            let root = match roots.iter().find(|r| f.starts_with(&r.path)) {
                Some(r) => r.id,
                None => db.add_root(&f.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(), RootKind::Linked, true)?,
            };
            let root_path = db.root(root).map(|r| r.path).unwrap_or_default();
            let rel = crate::core::system::filesystem::rel_to_db(f.strip_prefix(&root_path).unwrap_or(&f));
            db.move_asset(id, root, &rel, &crate::core::system::filesystem::name_of(&f))?;
            let st = crate::core::system::filesystem::stat(&f).map_err(|e| e.to_string())?;
            let ext = crate::core::system::filesystem::ext_of(&f);
            let kind = crate::core::formats::kind_for_file(&f, &ext);
            let animated = matches!(ext.as_str(), "gif" | "webp" | "png" | "apng").then(|| crate::core::metadata::extract::is_animated(&f, &ext));
            db.update_scanned(
                id,
                &crate::core::db::assets::ScannedFile {
                    rel_path: rel,
                    name: crate::core::system::filesystem::name_of(&f),
                    ext,
                    size: st.size as i64,
                    mtime: st.mtime,
                    ctime: st.ctime,
                    file_key: st.file_key.clone(),
                    quick_hash: crate::core::system::filesystem::quick_hash(&f, st.size).ok(),
                    width: None,
                    height: None,
                    duration: None,
                    animated,
                    kind: Some(kind),
                },
            )?;
            Ok(Changed::files(&[id]))
        });
        lib.kick_thumbs();
        Ok(true)
    })
}

/// Ctrl-drag onto a folder: see `import::copy_to_folder`.
#[tauri::command]
pub(super) fn copy_to_folder(state: tauri::State<AppState>, ids: Vec<i64>, folder: i64) -> R<()> {
    state.with_lib(|lib| {
        let style = lib.settings().name_suffix;
        let lp = lib.paths().clone();
        lib.job(move |db, _| Ok(Changed::added(&crate::core::import::copy_to_folder(db, &lp, &ids, folder, style)?, "duplicate")));
        lib.kick_thumbs();
        Ok(())
    })
}

/// Put the files on the clipboard, ready to paste into a file manager.
#[tauri::command]
pub(super) async fn copy_files(state: tauri::State<'_, AppState>, ids: Vec<i64>) -> R<usize> {
    let files: Vec<PathBuf> = state.read(|db| Ok(ids.iter().filter_map(|i| db.abs_path(*i)).collect()))?;
    leave_transfer(&state, &ids);
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set().file_list(&files).map_err(|e| e.to_string())?;
    Ok(files.len())
}
