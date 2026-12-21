//! The store's file operations and its orphans.

use crate::desktop::R;
use crate::desktop::AppState;
use std::path::PathBuf;
use crate::core::library::{changes::Changed, LibEvent};
use crate::core::library::edits;
use crate::core::said::Said;

/// Files in the library's own folder that belong to no item: `list`, or `adopt` / `recycle` the given ones.
#[tauri::command]
pub(super) async fn managed_orphans(state: tauri::State<'_, AppState>, action: String, paths: Vec<String>) -> R<serde_json::Value> {
    let lp = state.with_lib(|l| Ok(l.paths().clone()))?;
    if action == "list" {
        let found = state.read(|db| crate::core::store::orphans::managed_orphans(db, &lp, false))?;
        let items: Vec<String> = found.iter().take(200).map(|p| p.to_string_lossy().to_string()).collect();
        return Ok(serde_json::json!({ "count": found.len(), "items": items }));
    }
    let files: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let adopt = match action.as_str() {
        "adopt" => true,
        "recycle" => false,
        other => return Err(format!("unknown action {other}")),
    };
    state.with_lib(|l| {
        l.job(move |db, ctx| {
            if adopt {
                let ids = crate::core::store::orphans::adopt_orphans(db, &lp, &files)?;
                ctx.send(LibEvent::Done(Said::new("results.orphans.adopted", serde_json::json!({"count": ids.len()}), format!("{} files added back to the library", ids.len()))));
                return Ok(Changed::added(&ids, "window"));
            }
            let n = crate::core::store::orphans::recycle_orphans(db, &lp, &files)?;
            ctx.send(LibEvent::Done(Said::new("results.orphans.recycled", serde_json::json!({"count": n}), format!("{n} files moved to the Recycle Bin"))));
            Ok(Changed::default())
        });
        if adopt {
            l.kick_thumbs();
        }
        Ok(serde_json::json!({}))
    })
}

/// File work that is waiting or failed (`list`), or act on failed ops: `retry` or `forget` (the file stays where it is).
#[tauri::command]
pub(super) async fn file_ops(state: tauri::State<'_, AppState>, action: String, ids: Vec<i64>) -> R<serde_json::Value> {
    if action == "list" {
        return state.read(|db| {
            let (pending, failed) = db.file_op_counts()?;
            let mut items = vec![];
            for op in db.file_ops(None, Some("failed"), 200)? {
                let path = db.file_op_path(&op).map(|p| p.to_string_lossy().to_string()).unwrap_or(op.rel_path.clone());
                items.push(serde_json::json!({ "id": op.id, "kind": op.kind, "path": path, "error": op.error, "at": op.created_at }));
            }
            Ok(serde_json::json!({ "pending": pending, "failed": failed, "items": items }))
        });
    }
    let retry = match action.as_str() {
        "retry" => true,
        "forget" => false,
        other => return Err(format!("unknown action {other}")),
    };
    state.write_wait_async(move |db| edits::retry_file_ops(db, &ids, retry)).await?;
    state.with_lib(|l| {
        l.kick_file_ops();
        Ok(())
    })?;
    Ok(serde_json::json!({}))
}
