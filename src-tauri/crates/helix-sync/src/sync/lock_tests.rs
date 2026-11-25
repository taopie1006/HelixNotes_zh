use super::{
    sync_lock_path, try_lock_vault_sync, vault_sync_running, SyncLockError, DAILY_TEMPLATE_RELPATH,
};

#[test]
fn one_sync_at_a_time_and_released_on_drop() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".helixnotes")).unwrap();
    let vault = dir.path().to_str().unwrap();
    assert!(!vault_sync_running(vault));
    let first = try_lock_vault_sync(vault).unwrap();
    assert!(vault_sync_running(vault));
    assert!(matches!(
        try_lock_vault_sync(vault),
        Err(SyncLockError::Busy)
    ));
    drop(first);
    assert!(!vault_sync_running(vault));
    assert!(try_lock_vault_sync(vault).is_ok());
}

#[test]
fn the_lock_never_makes_a_folder_a_vault_and_is_never_synced() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().to_str().unwrap();
    assert!(matches!(
        try_lock_vault_sync(vault),
        Err(SyncLockError::Unavailable(_))
    ));
    assert!(!dir.path().join(".helixnotes").exists());
    let relpath = sync_lock_path("")
        .to_string_lossy()
        .trim_start_matches('/')
        .replace('\\', "/");
    assert!(!super::is_synced_relpath(&relpath), "{relpath}");
    assert_ne!(relpath, DAILY_TEMPLATE_RELPATH);
}
