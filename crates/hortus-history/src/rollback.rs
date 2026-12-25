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

#[cfg(any(test, feature = "test-hooks"))]
#[doc(hidden)]
pub static TEST_AFTER_TYPE_BACKUP: std::sync::Mutex<Option<Box<dyn Fn() + Send>>> =
    std::sync::Mutex::new(None);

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
        if !self.0.contains_key(&path) {
            self.0.insert(path.clone(), (open_directory(&path)?, mode));
        }
        Ok(())
    }

    fn set_final_mode(&mut self, path: PathBuf, mode: u32) -> io::Result<()> {
        if let Some((_, recorded)) = self.0.get_mut(&path) {
            *recorded = mode;
            return Ok(());
        }
        self.0.insert(path.clone(), (open_directory(&path)?, mode));
        Ok(())
    }

    fn widen(&mut self, path: PathBuf, mode: u32) -> io::Result<()> {
        self.remember(path.clone(), mode)?;
        self.0[&path]
            .0
            .set_permissions(fs::Permissions::from_mode((mode | 0o700) & 0o7777))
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
        let (dir_path, directory) = self.open_session_dir(id, None)?;
        lock_exclusive(&directory)?;
        let record = self.record(id)?;
        self.ensure_dir_outside_vault(&dir_path, Path::new(&record.vault))?;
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
            plans.push(plan_expectation(
                vault,
                &snapshot,
                &before_index,
                expectation,
            )?);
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

        let mut phase_lists: Vec<Vec<usize>> = phases
            .iter()
            .enumerate()
            .map(|(phase, matches)| {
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
                indices
            })
            .collect();

        let record_cancelled_tail =
            |report: &mut SessionRollbackReport, plans: &[Plan], remaining: &[usize]| {
                for &index in remaining {
                    let plan = &plans[index];
                    report.failed.push(RollbackFailure {
                        path: display_path(&plan.expectation).to_string(),
                        change: plan.expectation.change.as_str().into(),
                        reason: "history.cancelled".into(),
                    });
                }
            };

        let mut cancelled = false;
        for (phase, indices) in phase_lists.iter_mut().enumerate() {
            if cancelled {
                record_cancelled_tail(&mut report, &plans, indices);
                continue;
            }
            if phase == 2 && indices.len() > 1 {
                if let Err(error) = rollback_renames(
                    vault,
                    &snapshot,
                    &before_index,
                    &plans,
                    indices,
                    temporary,
                    &mut pending_modes,
                    &mut report,
                    cancel,
                ) {
                    if error.to_string() == "history.cancelled" {
                        if report.reverted_paths.is_empty()
                            && report.skipped_stale.is_empty()
                            && report.failed.is_empty()
                        {
                            return Err(error);
                        }
                        cancelled = true;
                        continue;
                    }
                    return Err(error);
                }
                continue;
            }
            for (position, &index) in indices.iter().enumerate() {
                if let Err(error) = check_cancel(cancel) {
                    if report.reverted_paths.is_empty()
                        && report.skipped_stale.is_empty()
                        && report.failed.is_empty()
                    {
                        return Err(error);
                    }
                    record_cancelled_tail(&mut report, &plans, &indices[position..]);
                    cancelled = true;
                    break;
                }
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
                    Ok(()) => {
                        report.reverted_paths.push(display);
                        #[cfg(test)]
                        if let Some(hook) = tests::TEST_AFTER_REVERT
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .as_ref()
                        {
                            hook();
                        }
                    }
                    Err(error) if error.to_string() == "history.review_stale" => {
                        report.skipped_stale.push(RollbackFailure {
                            path: display,
                            change: plan.expectation.change.as_str().into(),
                            reason: error.to_string(),
                        });
                    }
                    Err(error) if error.to_string() == "history.cancelled" => {
                        if report.reverted_paths.is_empty()
                            && report.skipped_stale.is_empty()
                            && report.failed.is_empty()
                        {
                            return Err(error);
                        }
                        report.failed.push(RollbackFailure {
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
        let (directory, lock_fd) = match self.open_session_dir(id, None) {
            Ok(pair) => pair,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(key_error("history.session_missing"));
            }
            Err(error) => return Err(error),
        };
        // Acquire the session directory lock before re-checking state so delete
        // serializes cleanly with mark_running, resume_session, and metadata updates.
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

fn plan_expectation(
    vault: &Path,
    snapshot: &Path,
    before_index: &BTreeMap<String, ManifestEntry>,
    expectation: &RollbackExpectation,
) -> io::Result<Plan> {
    validate_expectation(expectation)?;
    let before_relative = before_path_expectation(expectation);
    let after_relative = display_path(expectation);
    let before = before_index.get(before_relative).cloned();
    let after = match disk_entry(vault, after_relative) {
        Ok(entry) => Some(entry),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let (expected_before_required, expected_after_required) = match expectation.change {
        ChangeKind::Added => (false, true),
        ChangeKind::Deleted => (true, false),
        ChangeKind::Modified | ChangeKind::Renamed | ChangeKind::TypeChanged => (true, true),
    };
    if expected_before_required && expectation.expected_before.is_none() {
        return Err(key_error("history.review_stale"));
    }
    if expected_after_required && expectation.expected_after.is_none() {
        return Err(key_error("history.review_stale"));
    }
    // Re-derive the entry classification so a mismatched ChangeKind can never delete a modified file.
    match expectation.change {
        ChangeKind::Added => {
            if before.is_some() || after.is_none() || before_relative != after_relative {
                return Err(key_error("history.review_stale"));
            }
        }
        ChangeKind::Deleted => {
            if before.is_none() || after.is_some() || before_relative != after_relative {
                return Err(key_error("history.review_stale"));
            }
        }
        ChangeKind::Renamed => {
            if before.is_none() || after.is_none() || before_relative == after_relative {
                return Err(key_error("history.review_stale"));
            }
        }
        ChangeKind::Modified => {
            let (Some(b), Some(a)) = (&before, &after) else {
                return Err(key_error("history.review_stale"));
            };
            if before_relative != after_relative || b.kind != a.kind {
                return Err(key_error("history.review_stale"));
            }
        }
        ChangeKind::TypeChanged => {
            let (Some(b), Some(a)) = (&before, &after) else {
                return Err(key_error("history.review_stale"));
            };
            if before_relative != after_relative || b.kind == a.kind {
                return Err(key_error("history.review_stale"));
            }
        }
    }
    // Confirm the snapshot entry matches the caller's expected digest before mutating disk.
    verify_before(
        snapshot,
        before_relative,
        expectation.expected_before.as_deref(),
    )?;
    Ok(Plan {
        expectation: expectation.clone(),
        before,
        after,
    })
}

fn ensure_temporary_outside_vault(vault: &Path, temporary: &Path) -> io::Result<()> {
    let resolved_temp = fs::canonicalize(temporary)?;
    let resolved_vault = fs::canonicalize(vault)?;
    if resolved_temp.starts_with(&resolved_vault) {
        return Err(key_error("note.temp_inside_vault"));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn rollback_renames(
    vault: &Path,
    snapshot: &Path,
    before_index: &BTreeMap<String, ManifestEntry>,
    plans: &[Plan],
    indices: &[usize],
    temporary: &Path,
    pending_modes: &mut PendingModeGuard,
    report: &mut SessionRollbackReport,
    cancel: Option<&AtomicBool>,
) -> io::Result<()> {
    let mut remaining: Vec<usize> = indices.to_vec();
    while !remaining.is_empty() {
        let srcs: std::collections::BTreeSet<&str> = remaining
            .iter()
            .map(|&index| display_path(&plans[index].expectation))
            .collect();
        // Pick any rename whose destination is not still occupied by another pending rename's source.
        if let Some(pos) = remaining.iter().position(|&index| {
            let dst = before_path_expectation(&plans[index].expectation);
            !srcs.contains(dst)
        }) {
            let index = remaining.remove(pos);
            if let Err(error) = check_cancel(cancel) {
                if report.reverted_paths.is_empty()
                    && report.skipped_stale.is_empty()
                    && report.failed.is_empty()
                {
                    return Err(error);
                }
                for rest in std::iter::once(index).chain(remaining) {
                    let plan = &plans[rest];
                    report.failed.push(RollbackFailure {
                        path: display_path(&plan.expectation).to_string(),
                        change: plan.expectation.change.as_str().into(),
                        reason: "history.cancelled".into(),
                    });
                }
                return Err(error);
            }
            let plan = &plans[index];
            let display = display_path(&plan.expectation).to_string();
            match revert_plan(
                vault,
                snapshot,
                before_index,
                plan,
                temporary,
                pending_modes,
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
            continue;
        }
        // Remaining renames form one or more cycles (e.g. a <-> b). Stage sources out to temporary first.
        check_cancel(cancel)?;
        ensure_temporary_outside_vault(vault, temporary)?;
        let cycle = std::mem::take(&mut remaining);
        let mut staged: Vec<(usize, tempfile::TempDir, PathBuf)> = Vec::new();
        let mut stage_error: Option<io::Error> = None;
        for &index in &cycle {
            let plan = &plans[index];
            let after_relative = display_path(&plan.expectation);
            let before_relative = before_path_expectation(&plan.expectation);
            let verified = verify_after(
                vault,
                after_relative,
                plan.expectation.expected_after.as_deref(),
            )
            .and_then(|()| {
                verify_before(
                    snapshot,
                    before_relative,
                    plan.expectation.expected_before.as_deref(),
                )
            });
            if let Err(error) = verified {
                stage_error = Some(error);
                break;
            }
            let target = match safe_join(vault, after_relative, "history.entry_missing") {
                Ok(path) => path,
                Err(error) => {
                    stage_error = Some(error);
                    break;
                }
            };
            let backup_dir = match tempfile::Builder::new()
                .prefix("hortus-rename-")
                .tempdir_in(temporary)
            {
                Ok(dir) => dir,
                Err(error) => {
                    stage_error = Some(error);
                    break;
                }
            };
            let backup = backup_dir.path().join("original");
            if let Err(error) = fs::rename(&target, &backup) {
                stage_error = Some(error);
                break;
            }
            staged.push((index, backup_dir, target));
        }
        if let Some(error) = stage_error {
            for (index, backup_dir, target) in staged.into_iter().rev() {
                let backup = backup_dir.path().join("original");
                if let Err(restore_err) = rename_backup(&backup, &target) {
                    let retained = retained_backup(backup_dir, restore_err);
                    report.failed.push(RollbackFailure {
                        path: display_path(&plans[index].expectation).to_string(),
                        change: "renamed".into(),
                        reason: retained.to_string(),
                    });
                }
            }
            for &index in &cycle {
                let plan = &plans[index];
                let display = display_path(&plan.expectation).to_string();
                if !report.failed.iter().any(|item| item.path == display) {
                    let target_bucket = if error.to_string() == "history.review_stale" {
                        &mut report.skipped_stale
                    } else {
                        &mut report.failed
                    };
                    target_bucket.push(RollbackFailure {
                        path: display,
                        change: "renamed".into(),
                        reason: error.to_string(),
                    });
                }
            }
            continue;
        }
        for (index, backup_dir, original_target) in staged {
            let plan = &plans[index];
            let display = display_path(&plan.expectation).to_string();
            let before_relative = before_path_expectation(&plan.expectation);
            let before = match plan.before.as_ref() {
                Some(entry) => entry,
                None => {
                    report.failed.push(RollbackFailure {
                        path: display,
                        change: "renamed".into(),
                        reason: "history.invalid_entry".into(),
                    });
                    continue;
                }
            };
            let restored = ensure_parents(
                vault,
                snapshot,
                before_index,
                before_relative,
                pending_modes,
            )
            .and_then(|()| {
                restore_before(
                    snapshot,
                    vault,
                    before_relative,
                    before,
                    temporary,
                    pending_modes,
                )
            });
            match restored {
                Ok(()) => {
                    let _ = backup_dir.close();
                    report.reverted_paths.push(display);
                }
                Err(error) => {
                    let backup = backup_dir.path().join("original");
                    let reason = match rename_backup(&backup, &original_target) {
                        Ok(()) => error.to_string(),
                        Err(restore_err) => retained_backup(backup_dir, restore_err).to_string(),
                    };
                    report.failed.push(RollbackFailure {
                        path: display,
                        change: "renamed".into(),
                        reason,
                    });
                }
            }
        }
    }
    Ok(())
}

fn verify_after(vault: &Path, relative: &str, expected: Option<&str>) -> io::Result<()> {
    let actual = state_digest(vault, relative)?;
    if actual.as_deref() != expected {
        return Err(key_error("history.review_stale"));
    }
    Ok(())
}

fn verify_before(snapshot: &Path, relative: &str, expected: Option<&str>) -> io::Result<()> {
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
            if let Ok(existing) = safe_join(vault, before_relative, "history.entry_missing")
                && fs::symlink_metadata(existing).is_ok()
            {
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
            ensure_parents(
                vault,
                snapshot,
                before_index,
                before_relative,
                pending_modes,
            )?;
            revert_modified(
                snapshot,
                vault,
                before_relative,
                before,
                after,
                temporary,
                expectation.expected_after.as_deref(),
                pending_modes,
            )?;
        }
        ChangeKind::TypeChanged => {
            let before = plan
                .before
                .as_ref()
                .ok_or_else(|| key_error("history.invalid_entry"))?;
            ensure_temporary_outside_vault(vault, temporary)?;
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
            #[cfg(any(test, feature = "test-hooks"))]
            if let Some(hook) = TEST_AFTER_TYPE_BACKUP
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .as_ref()
            {
                hook();
            }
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

#[allow(clippy::too_many_arguments)]
fn revert_modified(
    snapshot: &Path,
    vault: &Path,
    relative: &str,
    before: &ManifestEntry,
    after: &ManifestEntry,
    temporary: &Path,
    expected_after: Option<&str>,
    pending_modes: &mut PendingModeGuard,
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
            // Defer locking read-only directory modes until all children have rolled back.
            pending_modes.set_final_mode(absolute, before.mode)?;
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
    let absolute = safe_join(vault, relative, "history.entry_missing")?;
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
    let absolute = safe_join(vault, relative, "history.entry_missing")?;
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
    ensure_temporary_outside_vault(vault, temporary)?;
    let absolute = safe_join(vault, relative, "history.entry_missing")?;
    let staging = tempfile::Builder::new()
        .prefix("hortus-rollback-link-")
        .tempdir_in(temporary)?;
    let staged = staging.path().join("link");
    std::os::unix::fs::symlink(target, &staged)?;
    // 替换前再次核对当前链接目标，防止覆盖审阅后的并发改动。
    let current = fs::read_link(&absolute)
        .ok()
        .map(|link| link.to_string_lossy().into_owned());
    if current.as_deref() != expected_current {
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
    // 只读文件也允许显式回滚：临时补上 owner write，最终权限由 atomic_replace 在暂存阶段设好。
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
        Ok(_) => Ok(()),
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
                let snapshot_meta = fs::symlink_metadata(&snapshot_directory)
                    .map_err(|_| key_error("history.snapshot_corrupt"))?;
                if !snapshot_meta.is_dir() || snapshot_meta.file_type().is_symlink() {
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
        let mut pending_modes = PendingModeGuard::default();
        let error = revert_modified(
            &snapshot,
            &vault,
            relative,
            &entry,
            &entry,
            root.path(),
            digest.as_deref(),
            &mut pending_modes,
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
    fn rollback_session_rejects_mismatched_change_kind_and_missing_digests() {
        let root = tempfile::tempdir().unwrap();
        let vault = root.path().join("vault");
        let data = root.path().join("data");
        let temp = root.path().join("temp");
        fs::create_dir(&vault).unwrap();
        fs::create_dir(&temp).unwrap();
        fs::write(vault.join("note.md"), "original").unwrap();
        let store = HistoryStore::new(&data);
        let session = store.begin(&vault, None).unwrap();
        fs::write(vault.join("note.md"), "modified").unwrap();
        let after = state_digest(&vault, "note.md").unwrap();
        let bad = RollbackExpectation {
            path: "note.md".into(),
            old_path: None,
            new_path: None,
            change: ChangeKind::Added,
            expected_before: None,
            expected_after: after,
        };
        assert_eq!(
            store
                .rollback_session(&session.id, &[bad], &temp, None)
                .unwrap_err()
                .to_string(),
            "history.review_stale"
        );
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).unwrap(),
            "modified"
        );

        let missing_before = RollbackExpectation {
            path: "note.md".into(),
            old_path: None,
            new_path: None,
            change: ChangeKind::Modified,
            expected_before: None,
            expected_after: state_digest(&vault, "note.md").unwrap(),
        };
        assert_eq!(
            store
                .rollback_session(&session.id, &[missing_before], &temp, None)
                .unwrap_err()
                .to_string(),
            "history.review_stale"
        );
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).unwrap(),
            "modified"
        );
    }

    #[test]
    fn rollback_session_swaps_and_chains_renames_and_keeps_readonly_parent_restored() {
        let root = tempfile::tempdir().unwrap();
        let vault = root.path().join("vault");
        let data = root.path().join("data");
        let temp = root.path().join("temp");
        fs::create_dir(&vault).unwrap();
        fs::create_dir(&temp).unwrap();
        fs::create_dir(vault.join("ro")).unwrap();
        fs::write(vault.join("ro/child.md"), "before-child").unwrap();
        fs::write(vault.join("a.md"), "alpha").unwrap();
        fs::write(vault.join("b.md"), "beta").unwrap();
        fs::set_permissions(vault.join("ro"), fs::Permissions::from_mode(0o500)).unwrap();
        let store = HistoryStore::new(&data);
        let session = store.begin(&vault, None).unwrap();
        let snap = store.snapshot_directory(&session.id).unwrap();

        fs::set_permissions(vault.join("ro"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(vault.join("ro/child.md"), "after-child").unwrap();
        fs::set_permissions(vault.join("ro"), fs::Permissions::from_mode(0o500)).unwrap();
        fs::rename(vault.join("a.md"), vault.join("swap.tmp")).unwrap();
        fs::rename(vault.join("b.md"), vault.join("a.md")).unwrap();
        fs::rename(vault.join("swap.tmp"), vault.join("b.md")).unwrap();

        let expectations = vec![
            RollbackExpectation {
                path: "ro".into(),
                old_path: None,
                new_path: None,
                change: ChangeKind::Modified,
                expected_before: state_digest(&snap, "ro").unwrap(),
                expected_after: state_digest(&vault, "ro").unwrap(),
            },
            RollbackExpectation {
                path: "ro/child.md".into(),
                old_path: None,
                new_path: None,
                change: ChangeKind::Modified,
                expected_before: state_digest(&snap, "ro/child.md").unwrap(),
                expected_after: state_digest(&vault, "ro/child.md").unwrap(),
            },
            RollbackExpectation {
                path: "b.md".into(),
                old_path: Some("a.md".into()),
                new_path: Some("b.md".into()),
                change: ChangeKind::Renamed,
                expected_before: state_digest(&snap, "a.md").unwrap(),
                expected_after: state_digest(&vault, "b.md").unwrap(),
            },
            RollbackExpectation {
                path: "a.md".into(),
                old_path: Some("b.md".into()),
                new_path: Some("a.md".into()),
                change: ChangeKind::Renamed,
                expected_before: state_digest(&snap, "b.md").unwrap(),
                expected_after: state_digest(&vault, "a.md").unwrap(),
            },
        ];
        let report = store
            .rollback_session(&session.id, &expectations, &temp, None)
            .unwrap();
        assert!(report.is_complete(), "{report:?}");
        assert_eq!(fs::read_to_string(vault.join("a.md")).unwrap(), "alpha");
        assert_eq!(fs::read_to_string(vault.join("b.md")).unwrap(), "beta");
        assert_eq!(
            fs::read_to_string(vault.join("ro/child.md")).unwrap(),
            "before-child"
        );
        assert_eq!(
            fs::metadata(vault.join("ro")).unwrap().mode() & 0o777,
            0o500
        );
        fs::set_permissions(vault.join("ro"), fs::Permissions::from_mode(0o700)).unwrap();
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

    #[cfg(test)]
    pub(crate) static TEST_AFTER_REVERT: std::sync::Mutex<Option<Box<dyn Fn() + Send>>> =
        std::sync::Mutex::new(None);

    #[test]
    fn partial_cancel_after_first_revert_returns_ok_with_reverted_and_restores_parent_mode() {
        let _serial = crate::TEST_SERIAL
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let root = tempfile::tempdir().unwrap();
        let vault = root.path().join("vault");
        let data = root.path().join("data");
        let temp = root.path().join("temp");
        fs::create_dir_all(vault.join("ro")).unwrap();
        fs::create_dir(&temp).unwrap();
        fs::write(vault.join("ro/a.md"), "before-a").unwrap();
        fs::write(vault.join("ro/b.md"), "before-b").unwrap();
        fs::set_permissions(vault.join("ro"), fs::Permissions::from_mode(0o500)).unwrap();
        let store = HistoryStore::new(&data);
        let session = store.begin(&vault, None).unwrap();
        let snap = store.snapshot_directory(&session.id).unwrap();

        fs::set_permissions(vault.join("ro"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(vault.join("ro/a.md"), "after-a").unwrap();
        fs::write(vault.join("ro/b.md"), "after-b").unwrap();
        fs::set_permissions(vault.join("ro"), fs::Permissions::from_mode(0o500)).unwrap();

        let expectations = vec![
            RollbackExpectation {
                path: "ro/a.md".into(),
                old_path: None,
                new_path: None,
                change: ChangeKind::Modified,
                expected_before: state_digest(&snap, "ro/a.md").unwrap(),
                expected_after: state_digest(&vault, "ro/a.md").unwrap(),
            },
            RollbackExpectation {
                path: "ro/b.md".into(),
                old_path: None,
                new_path: None,
                change: ChangeKind::Modified,
                expected_before: state_digest(&snap, "ro/b.md").unwrap(),
                expected_after: state_digest(&vault, "ro/b.md").unwrap(),
            },
        ];
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let cancel_hook = cancel.clone();
        *TEST_AFTER_REVERT.lock().unwrap() = Some(Box::new(move || {
            cancel_hook.store(true, Ordering::Release);
        }));
        let report = store
            .rollback_session(&session.id, &expectations, &temp, Some(&cancel))
            .unwrap();
        *TEST_AFTER_REVERT.lock().unwrap() = None;
        assert_eq!(report.reverted_paths, vec!["ro/a.md".to_string()]);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].path, "ro/b.md");
        assert_eq!(report.failed[0].reason, "history.cancelled");
        assert_eq!(
            fs::metadata(vault.join("ro")).unwrap().mode() & 0o777,
            0o500
        );
        fs::set_permissions(vault.join("ro"), fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            fs::read_to_string(vault.join("ro/a.md")).unwrap(),
            "before-a"
        );
        assert_eq!(
            fs::read_to_string(vault.join("ro/b.md")).unwrap(),
            "after-b"
        );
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
