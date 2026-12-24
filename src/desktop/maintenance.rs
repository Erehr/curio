//! Export, and restoring a backup.

use crate::desktop::AppState;
use crate::desktop::R;
use std::path::{Path, PathBuf};
use crate::core::library::LibEvent;
use crate::core::said::Said;
use crate::core::system::process;

#[tauri::command]
pub(super) async fn export(state: tauri::State<'_, AppState>, kind: String, ids: Vec<i64>) -> R<bool> {
    let kind_pick = kind.clone();
    let target: Option<PathBuf> = crate::desktop::import::picked(&state, move || match kind_pick.as_str() {
        "json" => rfd::FileDialog::new().set_file_name("metadata.json").save_file(),
        "csv" => rfd::FileDialog::new().set_file_name("metadata.csv").save_file(),
        "sidecar-folder" => rfd::FileDialog::new().pick_folder(),
        "sidecar-beside" => Some(PathBuf::new()),
        _ => None,
    })
    .await;
    let Some(t) = target else { return Ok(false) };
    state.with_lib(|lib| {
        lib.job(move |db, ctx| {
            let (n, refused) = match kind.as_str() {
                "json" => (crate::core::export::export_json(db, &ids, &t)?, 0),
                "csv" => (crate::core::export::export_csv(db, &ids, &t)?, 0),
                "sidecar-folder" => crate::core::export::write_sidecars(db, &ids, Some(&t))?,
                _ => crate::core::export::write_sidecars(db, &ids, None)?,
            };
            let s = if n == 1 { "" } else { "s" };
            let msg = match refused {
                0 => Said::new("results.export.done", serde_json::json!({"count": n}), format!("Exported {n} item{s}")),
                r => Said::new("results.export.someSkipped", serde_json::json!({"count": n, "skipped": r}), format!("Exported {n} item{s}; skipped in read-only locations: {r}")),
            };
            let _ = ctx.events.send(LibEvent::Done(msg));
            Ok(Default::default())
        });
        Ok(true)
    })
}

/// A staged restore can only replace the database once this process's connections are gone, so a new process takes over. The library lock stays held until this one exits, which is what the new one waits for.
fn relaunch_on(app: &tauri::AppHandle, state: &AppState, lib: &Path) -> R<()> {
    process::start_curio(&["--relaunch".as_ref(), "--library".as_ref(), lib.as_os_str()]).map_err(|e| format!("Restart Curio to finish restoring the backup: {e}"))?;
    if let Some(old) = state.lib.lock().take() {
        old.shutdown();
    }
    state.readers.lock().clear();
    app.exit(0);
    Ok(())
}

/// Restore `path` (empty: pick a file). Returns `{confirm}` when the user must accept a warning
/// first (call again with `confirmed`), or `{message}` once the app is relaunching.
#[tauri::command]
pub(super) async fn backup_restore(app: tauri::AppHandle, state: tauri::State<'_, AppState>, path: String, confirmed: bool) -> R<serde_json::Value> {
    let (lp, dest, id) = state.with_lib(|l| Ok((l.paths().clone(), l.ctx.backup_dest(), l.ctx.library_id.clone())))?;
    let file = if path.is_empty() {
        let dest_pick = dest.clone();
        let picked = tauri::async_runtime::spawn_blocking(move || rfd::FileDialog::new().set_directory(&dest_pick).add_filter(crate::core::system::locale::text("dialog.database", &[]), &["db"]).pick_file())
            .await
            .map_err(|e| e.to_string())?;
        let Some(f) = picked else { return Ok(serde_json::json!({})) };
        f
    } else {
        PathBuf::from(path)
    };
    match crate::core::library::backup::stage_restore(&lp, &file, &id, confirmed, |_| None)? {
        crate::core::library::backup::Staged::NeedsConfirm(w) => Ok(serde_json::json!({ "confirm": w, "path": file })),
        crate::core::library::backup::Staged::Ready => {
            relaunch_on(&app, &state, &lp.root)?;
            Ok(serde_json::json!({ "message": "Restarting to restore the backup" }))
        }
    }
}
