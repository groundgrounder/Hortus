//! 按处、按文件与按会话的安全回滚，以及显式快照清理。
//!
//! 所有写入都基于 P1-33 快照；不调用 Git、不跟随符号链接。回滚前按审阅
//! 指纹核对磁盘状态，审阅后发生的任何等长改写、权限或链接目标变化都会
//! 拒绝覆盖。写入复用 `hortus-vault` 的同卷原子替换与 macOS 元数据保留。
use crate::digest::{file_state_digest, open_read, state_digest};
use crate::review::{
    ChangeKind, DiffHunk, EntryMetadata, ReviewEntry, check_cancel, disk_entry, key_error,
    safe_join, text_lines, validate_relative,
};
use crate::snapshot::ManifestEntry;
use crate::{HistoryStore, SessionRecord, SessionState, lock_exclusive};
use hortus_vault::note::{DiskVersion, Format, WriteFailure, atomic_replace};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// UI 在发起回滚时提交的审阅记录；`expected_after` 必须来自同一次审阅。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackExpectation {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_path: Option<String>,
    pub change: ChangeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_after: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackFailure {
    pub path: String,
    pub change: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRollbackReport {
    pub reverted_paths: Vec<String>,
    pub skipped_stale: Vec<RollbackFailure>,
    pub failed: Vec<RollbackFailure>,
}

impl SessionRollbackReport {
    pub fn is_complete(&self) -> bool {
        self.skipped_stale.is_empty() && self.failed.is_empty()
    }
}

struct Plan {
    expectation: RollbackExpectation,
    before: Option<ManifestEntry>,
    after: Option<ManifestEntry>,
}

#[derive(Default)]
struct PendingModeGuard(BTreeMap<PathBuf, (fs::File, u32)>);

impl PendingModeGuard {
    fn remember(&mut self, path: PathBuf, mode: u32) -> io::Result<()> {
        self.0.insert(path.clone(), (open_directory(&path)?, mode));
        Ok(())
    }

    fn widen(&mut self, path: PathBuf, mode: u32) -> io::Result<()> {
        self.remember(path.clone(), mode)?;
        self.0[&path]
            .0
            .set_permissions(fs::Permissions::from_mode(mode | 0o200))
    }

    fn restore(&mut self) -> io::Result<()> {
        let mut paths: Vec<_> = self.0.keys().cloned().collect();
        paths.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        let mut result = Ok(());
        for path in paths {
            let (directory, mode) = &self.0[&path];
            let restored = directory.set_permissions(fs::Permissions::from_mode(*mode));
            if restored.is_ok() {
                self.0.remove(&path);
            }
            result = result.and(restored);
        }
        result
    }
}

fn open_directory(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

impl Drop for PendingModeGuard {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

impl HistoryStore {
    fn lock_rollback(&self, id: &str) -> io::Result<(fs::File, SessionRecord)> {
        // Coordinate with mark_running and resume_session for the entire write.
        let directory = open_directory(&self.session_directory(id)?)?;
        lock_exclusive(&directory)?;
        let record = self.record(id)?;
        if matches!(
            record.state,
            SessionState::Preparing | SessionState::Running
        ) {
            return Err(key_error("history.session_active"));
        }
        if !record.state.usable() {
            return Err(key_error("history.session_unusable"));
        }
        Ok((directory, record))
    }

    /// 反向应用一个 hunk；只接受仍与审阅时完全一致的文本文件。
    #[allow(clippy::too_many_arguments)]
    pub fn rollback_hunk(
        &self,
        id: &str,
        path: &str,
        old_path: Option<&str>,
        expectation: &RollbackExpectation,
        hunk_index: usize,
        expected_hunk: &DiffHunk,
        temporary: &Path,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<()> {
        let (_lock, record) = self.lock_rollback(id)?;
        if expectation.change == ChangeKind::TypeChanged {
            return Err(key_error("history.hunk_unsupported"));
        }
        let snapshot = self.snapshot_directory(id)?;
        let detail = self.review_entry(id, path, old_path, cancel)?;
        let entry = &detail.entry;
        if entry.change != expectation.change {
            return Err(key_error("history.review_stale"));
        }
        verify_before(
            &snapshot,
            before_path(entry),
            expectation.expected_before.as_deref(),
        )?;
        verify_after(
            Path::new(&record.vault),
            after_path(entry),
            expectation.expected_after.as_deref(),
        )?;
        if !detail.text || detail.binary || detail.large {
            return Err(key_error("history.hunk_unsupported"));
        }
        let Some(after) = entry.after.as_ref() else {
            return Err(key_error("history.hunk_unsupported"));
        };
        if after.kind != "file" {
            return Err(key_error("history.hunk_unsupported"));
        }
        let actual = detail
            .hunks
            .get(hunk_index)
            .ok_or_else(|| key_error("history.hunk_invalid"))?;
        if actual != expected_hunk {
            return Err(key_error("history.hunk_invalid"));
        }
        apply_hunk(
            Path::new(&record.vault),
            path,
            &detail,
            expected_hunk,
            temporary,
            cancel,
        )
    }

    /// 按文件回滚单条目；任何指纹不匹配都拒绝写入。
    pub fn rollback_entry(
        &self,
        id: &str,
        expectation: &RollbackExpectation,
        temporary: &Path,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<()> {
        let (_lock, record) = self.lock_rollback(id)?;
        validate_expectation(expectation)?;
        let (snapshot, before_index) = self.load_snapshot(&record, cancel, false)?;
        let after_relative = expectation.new_path.as_deref().unwrap_or(&expectation.path);
        let detail =
            self.review_entry(id, after_relative, expectation.old_path.as_deref(), cancel)?;
        let entry = &detail.entry;
        if entry.change != expectation.change {
            return Err(key_error("history.review_stale"));
        }
        verify_before(
            &snapshot,
            before_path(entry),
            expectation.expected_before.as_deref(),
        )?;
        verify_after(
            Path::new(&record.vault),
            after_path(entry),
            expectation.expected_after.as_deref(),
        )?;
        let plan = Plan {
            expectation: expectation.clone(),
            before: before_manifest(entry, &before_index)?.cloned(),
            after: entry.after.clone().map(manifest_from_metadata),
        };
        let mut pending_modes = PendingModeGuard::default();
        revert_plan(
            Path::new(&record.vault),
            &snapshot,
            &before_index,
            &plan,
            temporary,
            &mut pending_modes,
            cancel,
        )?;
        pending_modes.restore()
    }

    /// 按会话回滚整批条目：按依赖顺序执行，逐项汇报成功、stale 与失败。
    pub fn rollback_session(
        &self,
        id: &str,
        expectations: &[RollbackExpectation],
        temporary: &Path,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<SessionRollbackReport> {
        let (_lock, record) = self.lock_rollback(id)?;
        let (snapshot, before_index) = self.load_snapshot(&record, cancel, true)?;
        let vault = Path::new(&record.vault);
        let mut plans = Vec::with_capacity(expectations.len());
        for expectation in expectations {
            check_cancel(cancel)?;
            validate_expectation(expectation)?;
            let after_relative = display_path(expectation);
            let before = match expectation.change {
                ChangeKind::Added => None,
                _ => match before_index.get(before_path_expectation(expectation)) {
                    Some(entry) => Some(entry.clone()),
                    None => return Err(key_error("history.invalid_entry")),
                },
            };
            let after = match expectation.change {
                ChangeKind::Deleted => None,
                _ => match disk_entry(vault, after_relative) {
                    Ok(entry) => Some(entry),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                    Err(error) => return Err(error),
                },
            };
            plans.push(Plan {
                expectation: expectation.clone(),
                before,
                after,
            });
        }

        let mut report = SessionRollbackReport::default();
        let mut pending_modes = PendingModeGuard::default();
        let phases: [fn(&Plan) -> bool; 5] = [
            |plan| {
                plan.expectation.change == ChangeKind::TypeChanged
                    && plan
                        .before
                        .as_ref()
                        .is_some_and(|entry| entry.kind == "directory")
                    && plan
                        .after
                        .as_ref()
                        .is_some_and(|entry| entry.kind != "directory")
            },
            |plan| plan.expectation.change == ChangeKind::Deleted,
            |plan| plan.expectation.change == ChangeKind::Renamed,
            |plan| plan.expectation.change == ChangeKind::Added,
            |plan| {
                plan.expectation.change == ChangeKind::Modified
                    || (plan.expectation.change == ChangeKind::TypeChanged
                        && plan
                            .before
                            .as_ref()
                            .is_none_or(|entry| entry.kind != "directory"))
            },
        ];

        for (phase, matches) in phases.iter().enumerate() {
            let mut indices: Vec<usize> = plans
                .iter()
                .enumerate()
                .filter(|(_, plan)| (*matches)(plan))
                .map(|(index, _)| index)
                .collect();
            // 新增条目的删除必须由深到浅；其余恢复由浅到深，先建父目录。
            indices.sort_by(|a, b| {
                let left = &plans[*a];
                let right = &plans[*b];
                let left_depth = path_depth(display_path(&left.expectation));
                let right_depth = path_depth(display_path(&right.expectation));
                if phase == 3 {
                    right_depth.cmp(&left_depth).then_with(|| {
                        display_path(&left.expectation).cmp(display_path(&right.expectation))
                    })
                } else {
                    left_depth.cmp(&right_depth).then_with(|| {
                        display_path(&left.expectation).cmp(display_path(&right.expectation))
                    })
                }
            });
            for index in indices {
                check_cancel(cancel)?;
                let plan = &plans[index];
                let display = display_path(&plan.expectation).to_string();
                match revert_plan(
                    vault,
                    &snapshot,
                    &before_index,
                    plan,
                    temporary,
                    &mut pending_modes,
                    cancel,
                ) {
                    Ok(()) => report.reverted_paths.push(display),
                    Err(error) if error.to_string() == "history.review_stale" => {
                        report.skipped_stale.push(RollbackFailure {
                            path: display,
                            change: plan.expectation.change.as_str().into(),
                            reason: error.to_string(),
                        });
                    }
                    Err(error) => {
                        report.failed.push(RollbackFailure {
                            path: display,
                            change: plan.expectation.change.as_str().into(),
                            reason: error.to_string(),
                        });
                    }
                }
            }
        }
        // 回滚期间临时放开只读父目录的写权限，全部条目完成后再恢复快照 mode。
        pending_modes.restore()?;
        Ok(report)
    }

    /// 显式删除一个历史会话目录。只清理 `<data>/agent-sessions/<UUID>/`，
    /// 先解除只读权限与 macOS `uchg`/`schg` 标志，绝不触碰用户库。
    pub fn delete_session(&self, id: &str) -> io::Result<()> {
        self.delete_session_with_stats(id).map(|_| ())
    }

    /// 并发锁保护下删除单个非活动历史会话并返回释放字节数。
    ///
    /// 先获取会话目录文件锁并复核 `SessionState`，严禁删除 `Preparing`/`Running` 会话；
    /// 仅清理非符号链接的 `<data>/agent-sessions/<UUID>/`，绝不触碰用户文件夹。
    pub fn delete_session_with_stats(&self, id: &str) -> io::Result<u64> {
        let directory = self.session_directory(id)?;
        let sessions = self.sessions_directory();
        if directory.parent() != Some(sessions.as_path()) {
            return Err(key_error("history.invalid_session"));
        }
        match fs::symlink_metadata(&sessions) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Ok(_) => return Err(key_error("history.invalid_session")),
            Err(error) => return Err(error),
        }
        match fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.file_type().is_dir() && !metadata.file_type().is_symlink() => {
            }
            Ok(_) => return Err(key_error("history.invalid_session")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(key_error("history.session_missing"));
            }
            Err(error) => return Err(error),
        }
        // Acquire the session directory lock before re-checking state so delete
        // serializes cleanly with mark_running, resume_session, and metadata updates.
        let lock_fd = open_directory(&directory)?;
        lock_exclusive(&lock_fd)?;
        let record = self.record(id)?;
        if matches!(
            record.state,
            crate::SessionState::Preparing | crate::SessionState::Running
        ) {
            return Err(key_error("history.session_active"));
        }
        let reclaimed_bytes = crate::manage::directory_disk_bytes(&directory);
        remove_tree(&directory)?;
        drop(lock_fd);
        Ok(reclaimed_bytes)
    }
}

fn validate_expectation(expectation: &RollbackExpectation) -> io::Result<()> {
    validate_relative(&expectation.path)?;
    if let Some(old_path) = &expectation.old_path {
        validate_relative(old_path)?;
    }
    if let Some(new_path) = &expectation.new_path {
        validate_relative(new_path)?;
    }
    Ok(())
}

fn before_path_expectation(expectation: &RollbackExpectation) -> &str {
    expectation.old_path.as_deref().unwrap_or(&expectation.path)
}

fn before_path(entry: &ReviewEntry) -> &str {
    entry.old_path.as_deref().unwrap_or(&entry.id)
}

fn after_path(entry: &ReviewEntry) -> &str {
    entry.new_path.as_deref().unwrap_or(&entry.id)
}

fn display_path(expectation: &RollbackExpectation) -> &str {
    expectation.new_path.as_deref().unwrap_or(&expectation.path)
}

fn path_depth(path: &str) -> usize {
    Path::new(path).components().count()
}

fn before_manifest<'a>(
    entry: &ReviewEntry,
    index: &'a BTreeMap<String, ManifestEntry>,
) -> io::Result<Option<&'a ManifestEntry>> {
    match entry.change {
        ChangeKind::Added => Ok(None),
        _ => index
            .get(before_path(entry))
            .map(Some)
            .ok_or_else(|| key_error("history.invalid_entry")),
    }
}

fn manifest_from_metadata(metadata: EntryMetadata) -> ManifestEntry {
    ManifestEntry {
        path: String::new(),
        kind: metadata.kind,
        size: metadata.size,
        mode: metadata.mode,
        modified_ms: metadata.modified_ms,
        link: metadata.link,
    }
}

fn verify_after(vault: &Path, relative: &str, expected: Option<&str>) -> io::Result<()> {
    let actual = state_digest(vault, relative)?;
    if actual.as_deref() != expected {
        return Err(key_error("history.review_stale"));
    }
    Ok(())
}

fn verify_before(snapshot: &Path, relative: &str, expected: Option<&str>) -> io::Result<()> {
    if expected.is_none() {
        return Ok(());
    }
    let actual = state_digest(snapshot, relative)?;
    if actual.as_deref() != expected {
        return Err(key_error("history.snapshot_corrupt"));
    }
    Ok(())
}

fn revert_plan(
    vault: &Path,
    snapshot: &Path,
    before_index: &BTreeMap<String, ManifestEntry>,
    plan: &Plan,
    temporary: &Path,
    pending_modes: &mut PendingModeGuard,
    cancel: Option<&AtomicBool>,
) -> io::Result<()> {
    check_cancel(cancel)?;
    let expectation = &plan.expectation;
    let after_relative = display_path(expectation);
    verify_after(vault, after_relative, expectation.expected_after.as_deref())?;
    let before_relative = before_path_expectation(expectation);
    verify_before(
        snapshot,
        before_relative,
        expectation.expected_before.as_deref(),
    )?;
    match expectation.change {
        ChangeKind::Added => {
            let after = plan
                .after
                .as_ref()
                .ok_or_else(|| key_error("history.review_stale"))?;
            remove_after(vault, after_relative, after)?;
        }
        ChangeKind::Deleted => {
            let before = plan
                .before
                .as_ref()
                .ok_or_else(|| key_error("history.invalid_entry"))?;
            ensure_parents(
                vault,
                snapshot,
                before_index,
                before_relative,
                pending_modes,
            )?;
            restore_before(
                snapshot,
                vault,
                before_relative,
                before,
                temporary,
                pending_modes,
            )?;
        }
        ChangeKind::Renamed => {
            let before = plan
                .before
                .as_ref()
                .ok_or_else(|| key_error("history.invalid_entry"))?;
            let after = plan
                .after
                .as_ref()
                .ok_or_else(|| key_error("history.review_stale"))?;
            if fs::symlink_metadata(vault_join(vault, before_relative)?).is_ok() {
                return Err(key_error("history.target_exists"));
            }
            ensure_parents(
                vault,
                snapshot,
                before_index,
                before_relative,
                pending_modes,
            )?;
            restore_before(
                snapshot,
                vault,
                before_relative,
                before,
                temporary,
                pending_modes,
            )?;
            // 只有旧路径成功恢复后才删除新路径；任何失败都保留可读副本。
            remove_after(vault, after_relative, after)?;
        }
        ChangeKind::Modified => {
            let before = plan
                .before
                .as_ref()
                .ok_or_else(|| key_error("history.invalid_entry"))?;
            let after = plan
                .after
                .as_ref()
                .ok_or_else(|| key_error("history.review_stale"))?;
            revert_modified(
                snapshot,
                vault,
                before_relative,
                before,
                after,
                temporary,
                expectation.expected_after.as_deref(),
            )?;
        }
        ChangeKind::TypeChanged => {
            let before = plan
                .before
                .as_ref()
                .ok_or_else(|| key_error("history.invalid_entry"))?;
            let source = safe_join(snapshot, before_relative, "history.snapshot_corrupt")?;
            if crate::review::kind_name(&fs::symlink_metadata(&source)?)
                != Some(before.kind.as_str())
            {
                return Err(key_error("history.snapshot_corrupt"));
            }
            match before.kind.as_str() {
                "file" => {
                    open_read(&source)?;
                }
                "directory" => {
                    fs::read_dir(&source)?;
                }
                "symlink" => {
                    fs::read_link(&source)?;
                }
                _ => return Err(key_error("history.unsupported_entry")),
            }
            ensure_parents(vault, snapshot, before_index, after_relative, pending_modes)?;
            let target = safe_join(vault, after_relative, "history.entry_missing")?;
            let target_is_dir = fs::symlink_metadata(&target)?.is_dir();
            if target_is_dir && fs::read_dir(&target)?.next().is_some() {
                return Err(key_error("history.directory_not_empty"));
            }
            let backup_dir = tempfile::Builder::new()
                .prefix("hortus-rollback-")
                .tempdir_in(temporary)?;
            let backup = backup_dir.path().join("original");
            check_cancel(cancel)?;
            fs::rename(&target, &backup)?;
            let restored = (|| {
                // Check the staged object itself so a change before rename cannot be lost.
                verify_after(
                    backup_dir.path(),
                    "original",
                    expectation.expected_after.as_deref(),
                )?;
                if fs::symlink_metadata(&backup)?.is_dir()
                    && fs::read_dir(&backup)?.next().is_some()
                {
                    return Err(key_error("history.directory_not_empty"));
                }
                check_cancel(cancel)?;
                restore_before(
                    snapshot,
                    vault,
                    before_relative,
                    before,
                    temporary,
                    pending_modes,
                )
            })();
            if let Err(error) = restored {
                if let Err(restore_error) = rename_backup(&backup, &target) {
                    return Err(retained_backup(backup_dir, restore_error));
                }
                return Err(error);
            }
            // A concurrent writer can still have the original directory open.
            // An exclusive rmdir keeps newly added children instead of deleting them recursively.
            if target_is_dir && let Err(error) = fs::remove_dir(&backup) {
                return Err(retained_backup(backup_dir, error));
            }
            backup_dir.close()?;
        }
    }
    Ok(())
}

fn revert_modified(
    snapshot: &Path,
    vault: &Path,
    relative: &str,
    before: &ManifestEntry,
    after: &ManifestEntry,
    temporary: &Path,
    expected_after: Option<&str>,
) -> io::Result<()> {
    let absolute = safe_join(vault, relative, "history.entry_missing")?;
    match (before.kind.as_str(), after.kind.as_str()) {
        ("file", "file") => {
            let mut snapshot_bytes = Vec::new();
            open_read(&safe_join(snapshot, relative, "history.snapshot_corrupt")?)?
                .read_to_end(&mut snapshot_bytes)?;
            let (file, current, mode) = read_reviewed_file(&absolute, expected_after)?;
            if current != snapshot_bytes {
                let baseline = DiskVersion::new(current);
                write_existing(
                    &absolute,
                    &snapshot_bytes,
                    &baseline,
                    &file,
                    temporary,
                    vault,
                    before.mode,
                )?;
            } else if mode != before.mode {
                file.set_permissions(fs::Permissions::from_mode(before.mode))?;
            }
        }
        ("symlink", "symlink") => {
            let target = before
                .link
                .as_deref()
                .ok_or_else(|| key_error("history.snapshot_corrupt"))?;
            let actual = fs::read_link(&absolute)?.to_string_lossy().into_owned();
            if actual != target {
                replace_symlink(vault, relative, target, after.link.as_deref(), temporary)?;
            }
        }
        ("directory", "directory") => {
            fs::set_permissions(&absolute, fs::Permissions::from_mode(before.mode))?;
        }
        _ => return Err(key_error("history.invalid_entry")),
    }
    Ok(())
}

fn read_reviewed_file(path: &Path, expected: Option<&str>) -> io::Result<(fs::File, Vec<u8>, u32)> {
    let mut file = open_read(path).map_err(|error| match error.raw_os_error() {
        Some(libc::ENOENT | libc::ELOOP) => key_error("history.review_stale"),
        _ => error,
    })?;
    let metadata = file.metadata()?;
    let mode = metadata.mode() & 0o7777;
    if !metadata.is_file() {
        return Err(key_error("history.review_stale"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if Some(file_state_digest(&bytes, mode).as_str()) != expected {
        return Err(key_error("history.review_stale"));
    }
    Ok((file, bytes, mode))
}

fn retained_backup(directory: tempfile::TempDir, error: io::Error) -> io::Error {
    let path = directory.keep().join("original");
    io::Error::other(format!(
        "history.rollback_backup_retained: {} ({error})",
        path.display()
    ))
}

fn rename_backup(source: &Path, target: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let source = CString::new(source.as_os_str().as_bytes())?;
    let target = CString::new(target.as_os_str().as_bytes())?;
    // SAFETY: both paths are live, nul-terminated C strings; the operation
    // only publishes the backup if the destination was not recreated.
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(source.as_ptr(), target.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
    let result = -1;
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn remove_after(vault: &Path, relative: &str, after: &ManifestEntry) -> io::Result<()> {
    let absolute = vault_join(vault, relative)?;
    let metadata = fs::symlink_metadata(&absolute)?;
    if metadata.file_type().is_symlink() || metadata.is_file() {
        fs::remove_file(&absolute)?;
        return Ok(());
    }
    if metadata.is_dir() {
        if fs::read_dir(&absolute)?.next().is_some() {
            return Err(key_error("history.directory_not_empty"));
        }
        fs::remove_dir(&absolute)?;
        return Ok(());
    }
    let _ = after;
    Err(key_error("history.unsupported_entry"))
}

fn restore_before(
    snapshot: &Path,
    vault: &Path,
    relative: &str,
    before: &ManifestEntry,
    temporary: &Path,
    pending_modes: &mut PendingModeGuard,
) -> io::Result<()> {
    let absolute = vault_join(vault, relative)?;
    match before.kind.as_str() {
        "file" => {
            let mut bytes = Vec::new();
            open_read(&safe_join(snapshot, relative, "history.snapshot_corrupt")?)?
                .read_to_end(&mut bytes)?;
            match atomic_replace(
                &absolute,
                &bytes,
                None,
                temporary,
                vault,
                Some(fs::Permissions::from_mode(before.mode)),
            ) {
                Ok(_) => Ok(()),
                Err(WriteFailure::Changed) | Err(WriteFailure::Missing) => {
                    Err(key_error("history.target_exists"))
                }
                Err(WriteFailure::Io(error)) => Err(error),
            }
        }
        "symlink" => {
            let target = before
                .link
                .as_deref()
                .ok_or_else(|| key_error("history.snapshot_corrupt"))?;
            if fs::symlink_metadata(&absolute).is_ok() {
                return Err(key_error("history.target_exists"));
            }
            std::os::unix::fs::symlink(target, &absolute)?;
            Ok(())
        }
        "directory" => {
            if fs::symlink_metadata(&absolute).is_ok() {
                return Err(key_error("history.target_exists"));
            }
            fs::DirBuilder::new()
                .mode((before.mode | 0o700) & 0o7777)
                .create(&absolute)?;
            pending_modes.remember(absolute, before.mode)
        }
        _ => Err(key_error("history.unsupported_entry")),
    }
}

fn replace_symlink(
    vault: &Path,
    relative: &str,
    target: &str,
    expected_current: Option<&str>,
    temporary: &Path,
) -> io::Result<()> {
    let absolute = vault_join(vault, relative)?;
    let staged = temporary.join(format!(
        "rollback-link-{}-{}",
        std::process::id(),
        crate::now_ms()
    ));
    let _ = fs::remove_file(&staged);
    std::os::unix::fs::symlink(target, &staged)?;
    // 替换前再次核对当前链接目标，防止覆盖审阅后的并发改动。
    let current = fs::read_link(&absolute)
        .ok()
        .map(|link| link.to_string_lossy().into_owned());
    if current.as_deref() != expected_current {
        let _ = fs::remove_file(&staged);
        return Err(key_error("history.review_stale"));
    }
    fs::rename(&staged, &absolute)?;
    let _ = fs::File::open(
        absolute
            .parent()
            .ok_or_else(|| key_error("history.path_invalid"))?,
    )
    .and_then(|directory| directory.sync_all());
    Ok(())
}

fn write_existing(
    path: &Path,
    bytes: &[u8],
    baseline: &DiskVersion,
    original: &fs::File,
    temporary: &Path,
    vault: &Path,
    final_mode: u32,
) -> io::Result<()> {
    // 只读文件也允许显式回滚：临时补上 owner write，写完后恢复期望权限。
    let metadata = original.metadata()?;
    let current = fs::symlink_metadata(path)?;
    if (current.dev(), current.ino()) != (metadata.dev(), metadata.ino()) {
        return Err(key_error("history.review_stale"));
    }
    let original_mode = metadata.mode() & 0o7777;
    let widened = original_mode & 0o200 == 0;
    if widened {
        original.set_permissions(fs::Permissions::from_mode(original_mode | 0o200))?;
    }
    let permissions = Some(fs::Permissions::from_mode(final_mode));
    let result = atomic_replace(path, bytes, Some(baseline), temporary, vault, permissions);
    if widened {
        let _ = original.set_permissions(fs::Permissions::from_mode(original_mode));
    }
    match result {
        Ok(_) => {
            fs::set_permissions(path, fs::Permissions::from_mode(final_mode))?;
            Ok(())
        }
        Err(error) => match error {
            WriteFailure::Changed | WriteFailure::Missing => Err(key_error("history.review_stale")),
            WriteFailure::Io(error) => Err(error),
        },
    }
}

fn apply_hunk(
    vault: &Path,
    relative: &str,
    detail: &crate::review::ReviewDetail,
    hunk: &DiffHunk,
    temporary: &Path,
    cancel: Option<&AtomicBool>,
) -> io::Result<()> {
    let absolute = safe_join(vault, relative, "history.entry_missing")?;
    let (file, bytes, mode) = read_reviewed_file(&absolute, detail.entry.after_digest.as_deref())?;
    let (format, text, valid) = Format::decode(&bytes);
    if !valid {
        return Err(key_error("history.hunk_unsupported"));
    }
    let (mut lines, missing) = text_lines(&text);
    let start = if hunk.new_count == 0 {
        hunk.new_start as usize
    } else {
        (hunk.new_start as usize).saturating_sub(1)
    };
    let end = start.saturating_add(hunk.new_count as usize);
    if start > lines.len() || end > lines.len() {
        return Err(key_error("history.hunk_stale"));
    }
    let expected_new: Vec<&str> = hunk
        .lines
        .iter()
        .filter(|line| line.new_line.is_some())
        .map(|line| line.text.as_str())
        .collect();
    if lines[start..end] != expected_new {
        return Err(key_error("history.hunk_stale"));
    }
    let touches_end = end >= lines.len();
    let expected_old: Vec<String> = hunk
        .lines
        .iter()
        .filter(|line| line.old_line.is_some())
        .map(|line| line.text.clone())
        .collect();
    lines.splice(start..end, expected_old);
    let missing = if touches_end {
        detail.old_no_final_newline
    } else {
        missing
    };
    let mut result = lines.join("\n");
    if !missing && !lines.is_empty() {
        result.push('\n');
    }
    let encoded = format.encode(&result);
    let baseline = DiskVersion::new(bytes);
    check_cancel(cancel)?;
    write_existing(
        &absolute, &encoded, &baseline, &file, temporary, vault, mode,
    )
}

fn ensure_parents(
    vault: &Path,
    snapshot: &Path,
    before_index: &BTreeMap<String, ManifestEntry>,
    relative: &str,
    pending_modes: &mut PendingModeGuard,
) -> io::Result<()> {
    let components: Vec<Component> = Path::new(relative).components().collect();
    if components.len() <= 1 {
        return Ok(());
    }
    let mut current = vault.to_path_buf();
    let mut relative_so_far = String::new();
    for component in &components[..components.len() - 1] {
        let Component::Normal(name) = component else {
            return Err(key_error("history.invalid_path"));
        };
        current.push(name);
        if !relative_so_far.is_empty() {
            relative_so_far.push('/');
        }
        relative_so_far.push_str(&name.to_string_lossy());
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
                let mode = metadata.mode() & 0o7777;
                if mode & 0o200 == 0 {
                    pending_modes.widen(current.clone(), mode)?;
                }
            }
            Ok(_) => return Err(key_error("history.path_blocked")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(entry) = before_index.get(&relative_so_far) else {
                    return Err(key_error("history.path_blocked"));
                };
                if entry.kind != "directory" {
                    return Err(key_error("history.path_blocked"));
                }
                let snapshot_directory =
                    safe_join(snapshot, &relative_so_far, "history.snapshot_corrupt")?;
                if !snapshot_directory.is_dir() {
                    return Err(key_error("history.snapshot_corrupt"));
                }
                fs::DirBuilder::new()
                    .mode((entry.mode | 0o700) & 0o7777)
                    .create(&current)?;
                pending_modes.remember(current.clone(), entry.mode)?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn vault_join(vault: &Path, relative: &str) -> io::Result<PathBuf> {
    validate_relative(relative)?;
    let mut path = vault.to_path_buf();
    for component in Path::new(relative).components() {
        let Component::Normal(name) = component else {
            return Err(key_error("history.invalid_path"));
        };
        path.push(name);
    }
    Ok(path)
}

fn remove_tree(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        clear_immutable(path, &metadata)?;
        fs::remove_file(path)?;
        return Ok(());
    }
    if metadata.is_file() {
        clear_immutable(path, &metadata)?;
        clear_read_only(path, false)?;
        fs::remove_file(path)?;
        return Ok(());
    }
    if metadata.is_dir() {
        clear_immutable(path, &metadata)?;
        clear_read_only(path, true)?;
        let mut entries: Vec<PathBuf> = fs::read_dir(path)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<io::Result<_>>()?;
        entries.sort();
        for entry in entries {
            remove_tree(&entry)?;
        }
        fs::remove_dir(path)?;
        return Ok(());
    }
    Err(key_error("history.unsupported_entry"))
}

#[cfg(target_os = "macos")]
fn clear_immutable(path: &Path, metadata: &fs::Metadata) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::darwin::fs::MetadataExt as DarwinMetadataExt;
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn lchflags(path: *const std::ffi::c_char, flags: std::ffi::c_uint) -> std::ffi::c_int;
    }
    const UF_IMMUTABLE: u32 = 0x0000_0002;
    const UF_APPEND: u32 = 0x0000_0004;
    const SF_IMMUTABLE: u32 = 0x0002_0000;
    const SF_APPEND: u32 = 0x0004_0000;
    let blocking = metadata.st_flags() & (UF_IMMUTABLE | UF_APPEND | SF_IMMUTABLE | SF_APPEND);
    if blocking == 0 {
        return Ok(());
    }
    let path =
        CString::new(path.as_os_str().as_bytes()).map_err(|_| key_error("history.invalid_path"))?;
    let flags = metadata.st_flags() & !blocking;
    if unsafe { lchflags(path.as_ptr(), flags) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn clear_immutable(_path: &Path, _metadata: &fs::Metadata) -> io::Result<()> {
    Ok(())
}

fn clear_read_only(path: &Path, directory: bool) -> io::Result<()> {
    let mode = if directory { 0o700 } else { 0o600 };
    match fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn manifest_file(path: &str) -> ManifestEntry {
        ManifestEntry {
            path: path.to_owned(),
            kind: "file".into(),
            size: 6,
            mode: 0o644,
            modified_ms: None,
            link: None,
        }
    }

    #[test]
    fn modified_rollback_rechecks_the_bytes_read_after_the_initial_verification() {
        let root = tempfile::tempdir().unwrap();
        let vault = root.path().join("vault");
        let snapshot = root.path().join("snapshot");
        fs::create_dir(&vault).unwrap();
        fs::create_dir(&snapshot).unwrap();
        let relative = "note.md";
        let current = vault.join(relative);
        fs::write(snapshot.join(relative), "before").unwrap();
        fs::write(&current, "edited").unwrap();
        let digest = state_digest(&vault, relative).unwrap();
        verify_after(&vault, relative, digest.as_deref()).unwrap();
        std::thread::scope(|scope| {
            scope
                .spawn(|| fs::write(&current, "latest").unwrap())
                .join()
                .unwrap();
        });
        let entry = manifest_file(relative);
        let error = revert_modified(
            &snapshot,
            &vault,
            relative,
            &entry,
            &entry,
            root.path(),
            digest.as_deref(),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "history.review_stale");
        assert_eq!(fs::read_to_string(&current).unwrap(), "latest");
    }

    #[test]
    fn failed_type_restore_moves_original_back_and_restores_parent_modes() {
        let root = tempfile::tempdir().unwrap();
        let vault = root.path().join("vault");
        let snapshot = root.path().join("snapshot");
        fs::create_dir_all(vault.join("parent/note")).unwrap();
        fs::create_dir_all(snapshot.join("parent")).unwrap();
        let parent = vault.join("parent");
        let relative = "parent/note";
        fs::write(snapshot.join(relative), "before").unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();
        let after = disk_entry(&vault, relative).unwrap();
        let plan = Plan {
            expectation: RollbackExpectation {
                path: relative.into(),
                old_path: None,
                new_path: None,
                change: ChangeKind::TypeChanged,
                expected_before: state_digest(&snapshot, relative).unwrap(),
                expected_after: state_digest(&vault, relative).unwrap(),
            },
            before: Some(manifest_file(relative)),
            after: Some(after),
        };
        let original = fs::metadata(vault.join(relative)).unwrap();
        let failed = {
            let mut modes = PendingModeGuard::default();
            // A staging root inside the vault fails atomic_restore after the backup rename.
            revert_plan(
                &vault,
                &snapshot,
                &BTreeMap::new(),
                &plan,
                &parent,
                &mut modes,
                None,
            )
        };
        assert_eq!(failed.unwrap_err().to_string(), "note.temp_inside_vault");
        let kept = fs::metadata(vault.join(relative)).unwrap();
        assert!(kept.is_dir());
        assert_eq!((kept.dev(), kept.ino()), (original.dev(), original.ino()));
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 1);
        assert_eq!(fs::metadata(&parent).unwrap().mode() & 0o777, 0o500);
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn failed_type_restore_preserves_original_file_bytes_and_inode() {
        let root = tempfile::tempdir().unwrap();
        let vault = root.path().join("vault");
        let snapshot = root.path().join("snapshot");
        fs::create_dir(&vault).unwrap();
        fs::create_dir(&snapshot).unwrap();
        let relative = "note";
        let current = vault.join(relative);
        fs::write(&current, "unsaved agent changes").unwrap();
        std::os::unix::fs::symlink("old target", snapshot.join(relative)).unwrap();
        let mut before = disk_entry(&snapshot, relative).unwrap();
        // A corrupt snapshot manifest makes the final symlink creation fail.
        before.link = Some("invalid\0target".into());
        let plan = Plan {
            expectation: RollbackExpectation {
                path: relative.into(),
                old_path: None,
                new_path: None,
                change: ChangeKind::TypeChanged,
                expected_before: state_digest(&snapshot, relative).unwrap(),
                expected_after: state_digest(&vault, relative).unwrap(),
            },
            before: Some(before),
            after: Some(disk_entry(&vault, relative).unwrap()),
        };
        let inode = fs::metadata(&current).unwrap().ino();
        let error = revert_plan(
            &vault,
            &snapshot,
            &BTreeMap::new(),
            &plan,
            root.path(),
            &mut PendingModeGuard::default(),
            None,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::metadata(&current).unwrap().ino(), inode);
        assert_eq!(
            fs::read_to_string(&current).unwrap(),
            "unsaved agent changes"
        );
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }

    #[test]
    fn cancellation_after_widening_restores_all_parent_modes() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("parent");
        let child = parent.join("child");
        fs::create_dir_all(&child).unwrap();
        for path in [&parent, &child] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o500)).unwrap();
        }
        let cancel = AtomicBool::new(false);
        let result = (|| {
            let mut modes = PendingModeGuard::default();
            ensure_parents(
                root.path(),
                root.path(),
                &BTreeMap::new(),
                "parent/child/note",
                &mut modes,
            )?;
            assert_eq!(fs::metadata(&child)?.mode() & 0o777, 0o700);
            cancel.store(true, Ordering::Release);
            check_cancel(Some(&cancel))
        })();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        for path in [&parent, &child] {
            assert_eq!(fs::metadata(path).unwrap().mode() & 0o777, 0o500);
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
}
