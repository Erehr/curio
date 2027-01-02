//! Bringing files in: picking them, the clipboard, Eagle libraries, relinking and copies.

use crate::desktop::AppState;
use crate::desktop::R;
use std::path::PathBuf;
use std::time::Duration;
use crate::core::library::{changes::Changed, LibEvent, changes::Parts};
use crate::core::model::*;
use crate::desktop::files::leave_transfer;

/// What the person picks in a dialog of the system's; nothing once another library is open, where the row numbers it was picked for mean other items, folders and locations.
pub(super) async fn picked<T: Send + 'static>(state: &AppState, ask: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    let gen = *state.lib_gen.lock();
    let answer = tauri::async_runtime::spawn_blocking(ask).await.ok().flatten();
    answer.filter(|_| *state.lib_gen.lock() == gen)
}

#[tauri::command]
pub(super) async fn pick(state: tauri::State<'_, AppState>, kind: String, title: Option<String>) -> R<Option<Vec<String>>> {
    Ok(picked(&state, move || {
        let d = match title {
            Some(t) => rfd::FileDialog::new().set_title(t),
            None => rfd::FileDialog::new(),
        };
        let r: Option<Vec<PathBuf>> = match kind.as_str() {
            "folder" => d.pick_folder().map(|p| vec![p]),
            "files" => d.pick_files(),
            "file" => d.pick_file().map(|p| vec![p]),
            "image" => d.add_filter(crate::core::system::locale::text("dialog.pictures", &[]), &["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "avif"]).pick_file().map(|p| vec![p]),
            "subtitles" => d.add_filter(crate::core::system::locale::text("dialog.subtitles", &[]), &crate::core::media::SUBTITLE_EXTS).pick_file().map(|p| vec![p]),
            _ => None,
        };
        r.map(|v| v.into_iter().map(|p| p.to_string_lossy().to_string()).collect())
    })
    .await)
}

/// How often an import under way refreshes what's on screen.
const IMPORT_REFRESH: Duration = Duration::from_millis(400);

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
    let Some(d) = tauri::async_runtime::spawn_blocking(|| rfd::FileDialog::new().set_title(crate::core::system::locale::text("dialog.eagleLibrary", &[])).pick_folder()).await.map_err(|e| e.to_string())? else { return Ok(false) };
    let copy = copy.unwrap_or(false);
    state.with_lib(|lib| {
        let style = lib.settings().name_suffix;
        let lp = lib.paths().clone();
        let links = lib.entries().links();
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

#[tauri::command]
pub(super) async fn relink(state: tauri::State<'_, AppState>, id: i64) -> R<bool> {
    let Some(f) = picked(&state, || rfd::FileDialog::new().set_title(crate::core::system::locale::text("dialog.relink", &[])).pick_file()).await else { return Ok(false) };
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
                    uid: None,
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

/// Put the files on the clipboard, ready to paste into a file manager.
#[tauri::command]
pub(super) async fn copy_files(state: tauri::State<'_, AppState>, ids: Vec<i64>) -> R<usize> {
    let files: Vec<PathBuf> = state.read(|db| Ok(ids.iter().filter_map(|i| db.abs_path(*i)).collect()))?;
    leave_transfer(&state, &ids);
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set().file_list(&files).map_err(|e| e.to_string())?;
    Ok(files.len())
}
