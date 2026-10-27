// WebDAV sync: the engine lives in the `helix-sync` crate so a headless client can share it.
// This is the app's side of it: the locks, search indexing and UI events around a sync run.

use crate::state::AppState;
use crate::vault::operations::helixnotes_dir;
use crate::vault::watcher::changed_entry;
use std::path::Path;
use tauri::{Emitter, Manager};

pub use helix_sync::sync::{
    effective_listing_parallelism, forget_baseline, test_connection, SyncSummary, WebdavConfig,
};

/// Run a full sync. Mutes the file watcher while applying local writes, then
/// queues only changed notes for search and publishes their final local state.
pub fn run_sync(
    app: tauri::AppHandle,
    vault: String,
    bookmark_id: Option<String>,
    cfg: WebdavConfig,
) -> Result<SyncSummary, String> {
    let state = app.state::<AppState>();
    let _maintenance = state.vault_maintenance.blocking_lock();
    // Keep the original vault's index even if the user switches vaults while
    // WebDAV is working. No config lock is held during network or file I/O.
    let search = state.vault_snapshot(&vault)?;

    let progress = |status: &str| {
        let _ = app.emit(
            "sync-progress",
            serde_json::json!({ "vault_path": vault, "bookmark_id": bookmark_id, "status": status }),
        );
    };
    let host = helix_sync::sync::SyncHost {
        note_save: &state.note_save,
        importing: &state.importing,
        progress: &progress,
    };

    helix_sync::sync::sync_vault(&vault, cfg, &host, |changes| {
        let active = state
            .config
            .lock()
            .ok()
            .is_some_and(|config| config.active_vault.as_deref() == Some(vault.as_str()));
        let metadata_root = helixnotes_dir(&vault);
        for (path, event_type) in changes {
            let is_note = path.extension().and_then(|extension| extension.to_str()) == Some("md")
                && !path.starts_with(&metadata_root);
            if is_note {
                if let Some(search) = &search {
                    if let Err(error) = search.queue_index_note(&path.to_string_lossy()) {
                        log::error!("Could not queue synced note for search: {error}");
                    }
                }
            }
            if !active {
                continue;
            }
            let event = if is_note {
                changed_entry(path, event_type, Path::new(&vault))
            } else {
                crate::types::FileEvent {
                    vault_path: vault.clone(),
                    event_type: event_type.to_string(),
                    path: path.to_string_lossy().to_string(),
                    note: None,
                }
            };
            let _ = app.emit("file-changed", event);
        }
    })
}
