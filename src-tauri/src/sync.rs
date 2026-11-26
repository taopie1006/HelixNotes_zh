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
use helix_sync::sync::{try_lock_vault_sync, SyncLockError, VaultSyncLock};

/// How long a sync waits for helixnotes-cli to finish its own sync of the same vault.
const VAULT_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Take the vault's cross-process sync lock, waiting a while if helixnotes-cli holds it. A vault
/// or file system where locking is not possible syncs as it always has, without the lock.
fn wait_for_vault_sync_lock(vault: &str) -> Result<Option<VaultSyncLock>, String> {
    wait_for_lock(
        VAULT_LOCK_WAIT,
        std::time::Duration::from_millis(250),
        || try_lock_vault_sync(vault),
    )
}

fn wait_for_lock<T>(
    wait: std::time::Duration,
    step: std::time::Duration,
    mut attempt: impl FnMut() -> Result<T, SyncLockError>,
) -> Result<Option<T>, String> {
    let deadline = std::time::Instant::now() + wait;
    loop {
        match attempt() {
            Ok(lock) => return Ok(Some(lock)),
            Err(SyncLockError::Unavailable(reason)) => {
                log::warn!("Syncing without the vault sync lock: {reason}");
                return Ok(None);
            }
            Err(SyncLockError::Busy) if std::time::Instant::now() >= deadline => {
                return Err(
                    "helixnotes-cli is syncing this vault right now; the next sync will try again"
                        .to_string(),
                );
            }
            Err(SyncLockError::Busy) => std::thread::sleep(step),
        }
    }
}

/// Run a full sync. Mutes the file watcher while applying local writes, then
/// queues only changed notes for search and publishes their final local state.
pub fn run_sync(
    app: tauri::AppHandle,
    vault: String,
    bookmark_id: Option<String>,
    cfg: WebdavConfig,
) -> Result<SyncSummary, String> {
    // helixnotes-cli may be syncing this vault from outside the app: take turns. Wait before
    // taking the app's own lock, so nothing else in the app is held up meanwhile. The app runs
    // one sync at a time (`AppState::syncing`), so a busy lock is always another process.
    let _vault_lock = wait_for_vault_sync_lock(&vault)?;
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

#[cfg(test)]
mod tests {
    use super::{wait_for_lock, SyncLockError};
    use std::time::Duration;

    #[test]
    fn waits_for_a_cli_sync_then_takes_the_lock() {
        let mut busy = 3;
        let got = wait_for_lock(Duration::from_secs(5), Duration::from_millis(1), || {
            if busy > 0 {
                busy -= 1;
                Err(SyncLockError::Busy)
            } else {
                Ok("lock")
            }
        });
        assert_eq!(got, Ok(Some("lock")));
    }

    #[test]
    fn a_cli_sync_that_outlasts_the_wait_is_reported() {
        let got: Result<Option<()>, String> =
            wait_for_lock(Duration::from_millis(5), Duration::from_millis(1), || {
                Err(SyncLockError::Busy)
            });
        assert!(got
            .unwrap_err()
            .contains("helixnotes-cli is syncing this vault"));
    }

    #[test]
    fn a_file_system_without_locks_syncs_as_before() {
        let got: Result<Option<()>, String> = wait_for_lock(Duration::ZERO, Duration::ZERO, || {
            Err(SyncLockError::Unavailable("no locks on this mount".into()))
        });
        assert_eq!(got, Ok(None));
    }
}
