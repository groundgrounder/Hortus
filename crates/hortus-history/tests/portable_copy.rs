//! Portable copy-path snapshot fidelity and same-second byte review checks.
#![cfg(unix)]

use hortus_history::review::ChangeKind;
use hortus_history::{HistoryStore, SessionState};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn portable_snapshot_preserves_bytes_readonly_mode_and_mtime() {
    let root = tempfile::TempDir::new().unwrap();
    let vault = root.path().join("vault");
    let readonly_dir = vault.join("locked");
    fs::create_dir_all(&readonly_dir).unwrap();
    let file = readonly_dir.join("note.md");
    fs::write(&file, b"snapshot payload 123\n").unwrap();

    let fixed_mtime = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let dir_mtime = UNIX_EPOCH + Duration::from_secs(1_699_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(fixed_mtime))
        .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    fs::File::open(&readonly_dir)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(dir_mtime))
        .unwrap();
    fs::set_permissions(&readonly_dir, fs::Permissions::from_mode(0o555)).unwrap();

    let store = HistoryStore::new(root.path().join("data"));
    let rec = store.begin(&vault, None).unwrap();
    assert_eq!(rec.state, SessionState::Ready);

    let snap_dir = store.snapshot_directory(&rec.id).unwrap().join("locked");
    let snap_file = snap_dir.join("note.md");
    let res = || {
        assert_eq!(fs::read(&snap_file).unwrap(), b"snapshot payload 123\n");
        let snap_meta = fs::symlink_metadata(&snap_file).unwrap();
        assert_eq!(snap_meta.permissions().mode() & 0o777, 0o444);
        assert_eq!(snap_meta.modified().unwrap(), fixed_mtime);
        let dir_meta = fs::symlink_metadata(&snap_dir).unwrap();
        assert_eq!(dir_meta.permissions().mode() & 0o777, 0o555);
        assert_eq!(dir_meta.modified().unwrap(), dir_mtime);
    };
    let outcome = std::panic::catch_unwind(res);

    let _ = fs::set_permissions(&readonly_dir, fs::Permissions::from_mode(0o755));
    let _ = fs::set_permissions(&file, fs::Permissions::from_mode(0o644));
    let _ = fs::set_permissions(&snap_dir, fs::Permissions::from_mode(0o755));
    let _ = fs::set_permissions(&snap_file, fs::Permissions::from_mode(0o644));
    if let Err(err) = outcome {
        std::panic::resume_unwind(err);
    }
}

#[test]
fn review_detects_same_second_same_length_modification() {
    let root = tempfile::TempDir::new().unwrap();
    let vault = root.path().join("vault");
    fs::create_dir(&vault).unwrap();
    let file = vault.join("same.md");
    let fixed_mtime = UNIX_EPOCH + Duration::from_secs(1_700_000_123);

    fs::write(&file, b"abcd\n").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(fixed_mtime))
        .unwrap();

    let store = HistoryStore::new(root.path().join("data"));
    let rec = store.begin(&vault, None).unwrap();
    assert_eq!(rec.state, SessionState::Ready);

    fs::write(&file, b"wxyz\n").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(fixed_mtime))
        .unwrap();

    let summary = store.review(&rec.id, None).unwrap();
    assert_eq!(summary.counts.modified, 1);
    assert_eq!(summary.entries.len(), 1);
    assert_eq!(summary.entries[0].change, ChangeKind::Modified);
    assert_eq!(summary.entries[0].display_path(), "same.md");
    assert!(!summary.entries[0].content_identical);
}
