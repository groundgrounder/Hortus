// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 磁盘指纹对账、批量时间戳采集与热重载滚动/光标锚点辅助。

use crate::editor::EditState;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{
    DocumentIssue, DocumentOutline, DocumentPersistence, DocumentSession, DocumentUpdate,
    SourceStyles,
};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

pub const MAX_CHECKPOINT_RETRIES: u32 = 5;

/// 磁盘文件指纹：用于精确识别自保存回声、权限变更与外部写入。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskStamp {
    pub len: u64,
    pub modified_nanos: u128,
    pub ctime_nanos: i128,
    pub ino: u64,
    pub mode: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditReloadAnchor {
    pub reading_fraction: Option<f64>,
    pub edit_fraction: Option<f64>,
    pub cursor_offset: Option<i32>,
    pub selection_bound_offset: Option<i32>,
}

pub struct ReloadPayload {
    pub text: String,
    pub update: DocumentUpdate,
    pub styles: SourceStyles,
    pub outline: DocumentOutline,
    pub disk_stamp: Option<DiskStamp>,
}

pub enum AcceptExternalOutcome {
    Accepted(Box<ReloadPayload>),
    Rejected(DocumentUpdate),
}

pub fn read_disk_stamp(vault_root: &str, path: &str) -> Option<DiskStamp> {
    let meta = std::fs::metadata(Path::new(vault_root).join(path)).ok()?;
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    #[cfg(unix)]
    let (ctime_nanos, ino, mode) = {
        use std::os::unix::fs::MetadataExt;
        (
            i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec()),
            meta.ino(),
            meta.mode(),
        )
    };
    #[cfg(not(unix))]
    let (ctime_nanos, ino, mode) = (0, 0, 0);
    Some(DiskStamp {
        len: meta.len(),
        modified_nanos,
        ctime_nanos,
        ino,
        mode,
    })
}

pub fn collect_disk_stamps(vault_root: &str, paths: &[String]) -> Vec<(String, Option<DiskStamp>)> {
    paths
        .iter()
        .map(|path| (path.clone(), read_disk_stamp(vault_root, path)))
        .collect()
}

/// 判定磁盘指纹变化是否应触发 `refresh_document_tab`（过滤保存中与自写回声）。
pub fn should_refresh_for_stamp(
    save_inflight: bool,
    last_saved_stamp: Option<DiskStamp>,
    current_stamp: Option<DiskStamp>,
) -> bool {
    if save_inflight {
        return false;
    }
    if let (Some(saved), Some(cur)) = (last_saved_stamp, current_stamp)
        && saved == cur
    {
        return false;
    }
    true
}

/// 2 秒轮询是否发现磁盘指纹偏离已知基线。
pub fn poll_detected_disk_change(
    known: Option<DiskStamp>,
    current: Option<DiskStamp>,
    issue: Option<DocumentIssue>,
) -> bool {
    match (known, current) {
        (Some(known), Some(current)) => known != current,
        (Some(_), None) => true,
        (None, Some(_)) => issue == Some(DocumentIssue::Missing),
        (None, None) => false,
    }
}

/// 将保存回包合入 `EditState`：保存期间若有新输入（`seq_matches == false`），
/// 保留 `dirty = true` 且不以旧 `None` 覆写更新后的错误提示；只要实际落盘成功即推进 `disk_stamp`。
pub fn merge_save_update(
    edit: &mut EditState,
    update: &DocumentUpdate,
    saved_seq: u64,
    saved_stamp: Option<DiskStamp>,
) -> bool {
    let seq_matches = edit.edit_seq == saved_seq;
    if seq_matches {
        edit.dirty = update.dirty;
        edit.revision = update.revision;
        edit.issue = Some(update.issue);
        edit.message = update.message.clone();
    } else {
        edit.dirty = true;
        if update.issue != DocumentIssue::None {
            edit.issue = Some(update.issue);
            edit.message = update.message.clone();
        }
    }
    edit.last_save_micros = update.save_micros;
    edit.saves += 1;
    edit.refresh_gen = edit.refresh_gen.wrapping_add(1);
    if update.issue == DocumentIssue::None {
        edit.last_saved_at = Some(Instant::now());
        if saved_stamp.is_some() {
            edit.disk_stamp = saved_stamp;
            edit.last_saved_stamp = saved_stamp;
        }
    }
    seq_matches
}

#[derive(Debug, PartialEq, Eq)]
pub enum RefreshDecision {
    Ignore,
    Reschedule,
    Apply {
        effective_issue: DocumentIssue,
        locked: bool,
    },
}

/// 校验并合入后台 `session.refresh()` 回包：若期间用户继续编辑（`edit_seq` 变化），
/// 严禁覆写活跃编辑态的 `dirty` 与 `revision`，仅在外部状态变化时要求重新调度刷新。
pub fn merge_refresh_update(
    edit: &mut EditState,
    update: &DocumentUpdate,
    dirty_before: bool,
    refresh_gen: u64,
    edit_seq_before: u64,
    current_stamp: Option<DiskStamp>,
) -> RefreshDecision {
    if edit.refresh_gen != refresh_gen || edit.save_inflight {
        return RefreshDecision::Ignore;
    }
    if edit.edit_seq != edit_seq_before {
        let external_signal = update.issue != DocumentIssue::None
            || update.text.is_some()
            || update.read_only_reason != edit.read_only_reason;
        return if external_signal {
            RefreshDecision::Reschedule
        } else {
            RefreshDecision::Ignore
        };
    }
    if (dirty_before && !edit.dirty && (update.dirty || update.issue == DocumentIssue::Conflict))
        || (update.text.is_none() && update.revision < edit.revision)
    {
        return RefreshDecision::Ignore;
    }
    edit.read_only_reason = update.read_only_reason.clone();
    let effective_issue = if update.issue == DocumentIssue::None {
        if let Some(ref reason) = update.read_only_reason {
            edit.message = reason.clone();
            DocumentIssue::SaveFailed
        } else {
            edit.message = update.message.clone();
            DocumentIssue::None
        }
    } else {
        edit.message = update.message.clone();
        update.issue
    };
    edit.issue = Some(effective_issue);
    edit.dirty = update.dirty;
    edit.revision = update.revision;
    edit.refreshes += 1;
    edit.last_refresh_issue = Some(effective_issue);
    if update.text.is_none() {
        edit.disk_stamp = current_stamp;
    }
    let locked = effective_issue == DocumentIssue::Recovery || update.read_only_reason.is_some();
    RefreshDecision::Apply {
        effective_issue,
        locked,
    }
}

pub fn save_error_detail(message: &str) -> &str {
    match message {
        "document.save_failed" => crate::i18n::tr(crate::i18n::Key::SaveErrWrite),
        "readonly.no_write_permission" | "document.read_only" => {
            crate::i18n::tr(crate::i18n::Key::SaveErrPermission)
        }
        "readonly.invalid_utf8" => crate::i18n::tr(crate::i18n::Key::SaveErrUtf8),
        "note.different_volume" => crate::i18n::tr(crate::i18n::Key::SaveErrMountRoot),
        "" => crate::i18n::tr(crate::i18n::Key::SaveErrUnknown),
        other => other,
    }
}

/// 通知条去重判断：返回 `Some(target)` 表示需要重建/隐藏，`None` 表示状态未变可直接早退。
pub enum NoticeTransition {
    NoChange,
    Hide,
    Render(DocumentIssue, String),
}

pub fn compute_notice_transition(
    issue: Option<DocumentIssue>,
    message: &str,
    rendered: &Option<(DocumentIssue, String)>,
    notice_visible: bool,
    notice_revealed: bool,
) -> NoticeTransition {
    let target = match issue {
        Some(DocumentIssue::None) | None => None,
        Some(other) => Some((other, message.to_string())),
    };
    match target {
        None => {
            if rendered.is_none() && !notice_visible && !notice_revealed {
                NoticeTransition::NoChange
            } else {
                NoticeTransition::Hide
            }
        }
        Some((iss, msg)) => {
            if rendered
                .as_ref()
                .is_some_and(|(ri, rm)| *ri == iss && rm == &msg)
                && notice_visible
            {
                NoticeTransition::NoChange
            } else {
                NoticeTransition::Render(iss, msg)
            }
        }
    }
}

pub fn apply_session_update_to_edit(edit: &mut EditState, update: &DocumentUpdate) {
    edit.revision = update.revision;
    edit.dirty = update.dirty;
    edit.read_only_reason = update.read_only_reason.clone();
    if update.issue == DocumentIssue::Recovery {
        edit.issue = Some(DocumentIssue::Recovery);
        edit.message = update.message.clone();
    } else if let Some(ref reason) = update.read_only_reason
        && update.issue == DocumentIssue::None
    {
        edit.issue = Some(DocumentIssue::SaveFailed);
        edit.message = reason.clone();
    } else if update.issue == DocumentIssue::None {
        edit.issue = None;
        edit.message.clear();
    } else {
        edit.issue = Some(update.issue);
        edit.message = update.message.clone();
    }
}

/// 在后台线程中以单修订一致性读取正文、元数据、源码样式与大纲（版本变化时有限重试）。
pub fn fetch_consistent_reload_payload(
    session: &DocumentSession,
    vault_root: &str,
    path: &str,
) -> Result<ReloadPayload, String> {
    for _ in 0..3 {
        let update = session.initial().map_err(|e| e.to_string())?;
        let styles = session
            .source_styles(u64::MAX, true)
            .map_err(|e| e.to_string())?;
        let outline = session.outline().map_err(|e| e.to_string())?;
        if update.revision == styles.revision && update.revision == outline.revision {
            let text = update.text.clone().unwrap_or_default();
            let disk_stamp = (!vault_root.is_empty())
                .then(|| read_disk_stamp(vault_root, path))
                .flatten();
            return Ok(ReloadPayload {
                text,
                update,
                styles,
                outline,
                disk_stamp,
            });
        }
    }
    Err("reload.revision_changed".into())
}

/// 原子执行 `accept_external(revision)`：仅当内核返回 `DocumentIssue::None` 时继续采集一致重载载荷；
/// 若修订号已变更返回 `Conflict` 等异常状态，直接以 `Rejected` 回传真实 `DocumentUpdate`。
pub fn accept_external_and_fetch_payload(
    session: &DocumentSession,
    revision: u64,
    vault_root: &str,
    path: &str,
) -> Result<AcceptExternalOutcome, String> {
    let accepted = session
        .accept_external(revision)
        .map_err(|e| e.to_string())?;
    if accepted.issue != DocumentIssue::None {
        return Ok(AcceptExternalOutcome::Rejected(accepted));
    }
    let payload = fetch_consistent_reload_payload(session, vault_root, path)?;
    Ok(AcceptExternalOutcome::Accepted(Box::new(payload)))
}

/// 冲突条“改用磁盘版本”原子事务：仅当 `use_disk` 确实提议到磁盘正文且 `accept_external` 返回 `None` 才接受重载。
pub fn use_disk_and_fetch_payload(
    session: &DocumentSession,
    vault_root: &str,
    path: &str,
) -> Result<AcceptExternalOutcome, String> {
    let proposed = session.use_disk().map_err(|e| e.to_string())?;
    if proposed.text.is_none() {
        return Ok(AcceptExternalOutcome::Rejected(proposed));
    }
    accept_external_and_fetch_payload(session, proposed.revision, vault_root, path)
}

/// 整窗关闭后台保存结果评估：线程异常（`Err`）必须把全部待保存路径计入 `still_unsaved`，严禁静默放行。
pub fn evaluate_window_close_results(
    job_paths: &[String],
    outcome: Result<Vec<(String, DocumentPersistence)>, ()>,
) -> Vec<String> {
    match outcome {
        Ok(results) => results
            .into_iter()
            .filter(|(_, persistence)| *persistence == DocumentPersistence::Unsaved)
            .map(|(path, _)| path)
            .collect(),
        Err(()) => job_paths.to_vec(),
    }
}

/// 4s 检查点周期调度：区分 inflight 与已成功序号，失败后按有限退避重试。
pub fn should_run_checkpoint(edit: &mut EditState) -> Option<u64> {
    if !edit.dirty || edit.checkpoint_inflight || edit.edit_seq == edit.last_checkpoint_seq {
        return None;
    }
    if edit.checkpoint_failures >= MAX_CHECKPOINT_RETRIES {
        return None;
    }
    if edit.checkpoint_backoff_ticks > 0 {
        edit.checkpoint_backoff_ticks -= 1;
        return None;
    }
    edit.checkpoint_inflight = true;
    Some(edit.edit_seq)
}

/// 检查点后台完成回包：仅 `ok == true` 推进 `last_checkpoint_seq`，失败则累加退避等待下次周期重试。
pub fn finish_checkpoint_attempt(edit: &mut EditState, attempted_seq: u64, ok: bool) {
    edit.checkpoint_inflight = false;
    if ok {
        edit.last_checkpoint_seq = attempted_seq;
        edit.checkpoint_failures = 0;
        edit.checkpoint_backoff_ticks = 0;
    } else {
        edit.checkpoint_failures = edit.checkpoint_failures.saturating_add(1);
        // 首次失败下个周期立即重试（0 tick 跳过），随后按 1、2、4 周期有限退避避免刷盘。
        edit.checkpoint_backoff_ticks = if edit.checkpoint_failures <= 1 {
            0
        } else {
            1u8 << (edit.checkpoint_failures - 2).min(2)
        };
    }
}

pub fn capture_scrolled_fraction(scrolled: &gtk4::ScrolledWindow) -> Option<f64> {
    let adj = scrolled.vadjustment();
    let max = adj.upper() - adj.page_size();
    (max > 0.0).then(|| (adj.value() / max).clamp(0.0, 1.0))
}

pub fn capture_edit_reload_anchor(
    preserve_scroll: bool,
    reading_scrolled: Option<&gtk4::ScrolledWindow>,
    editing: bool,
    edit_scrolled: &gtk4::ScrolledWindow,
    edit_buffer: &gtk4::TextBuffer,
) -> EditReloadAnchor {
    if !preserve_scroll {
        return EditReloadAnchor::default();
    }
    let reading_fraction = reading_scrolled.and_then(capture_scrolled_fraction);
    let (edit_fraction, cursor_offset, selection_bound_offset) = if editing {
        let insert = edit_buffer.get_insert();
        let bound = edit_buffer.selection_bound();
        let offset = edit_buffer.iter_at_mark(&insert).offset();
        let bound_offset = edit_buffer.iter_at_mark(&bound).offset();
        (
            capture_scrolled_fraction(edit_scrolled),
            Some(offset),
            Some(bound_offset),
        )
    } else {
        (None, None, None)
    };
    EditReloadAnchor {
        reading_fraction,
        edit_fraction,
        cursor_offset,
        selection_bound_offset,
    }
}

pub fn restore_edit_reload_anchor(
    anchor: EditReloadAnchor,
    edit_state: &Rc<RefCell<EditState>>,
    edit_scrolled: &gtk4::ScrolledWindow,
    edit_buffer: &gtk4::TextBuffer,
) {
    if let Some(offset) = anchor.cursor_offset {
        let max_off = edit_buffer.char_count();
        let ins = edit_buffer.iter_at_offset(offset.clamp(0, max_off));
        if let Some(bound_off) = anchor.selection_bound_offset
            && bound_off != offset
        {
            let bnd = edit_buffer.iter_at_offset(bound_off.clamp(0, max_off));
            edit_buffer.select_range(&ins, &bnd);
        } else {
            edit_buffer.place_cursor(&ins);
        }
    }
    let (expected_seq, expected_gen) = {
        let mut edit = edit_state.borrow_mut();
        edit.reload_anchor_gen = edit.reload_anchor_gen.wrapping_add(1);
        (edit.edit_seq, edit.reload_anchor_gen)
    };
    if let Some(fraction) = anchor.edit_fraction {
        let expected_insert = edit_buffer.iter_at_mark(&edit_buffer.get_insert()).offset();
        let expected_bound = edit_buffer
            .iter_at_mark(&edit_buffer.selection_bound())
            .offset();
        let adj_now = edit_scrolled.vadjustment();
        let initial_scroll = adj_now.value();
        let initial_upper = adj_now.upper();
        let weak_scrolled = edit_scrolled.downgrade();
        let weak_buf = edit_buffer.downgrade();
        let edit_idle = Rc::clone(edit_state);
        glib::idle_add_local_once(move || {
            let (Some(scrolled), Some(buf)) = (weak_scrolled.upgrade(), weak_buf.upgrade()) else {
                return;
            };
            {
                let edit = edit_idle.borrow();
                if edit.edit_seq != expected_seq || edit.reload_anchor_gen != expected_gen {
                    return;
                }
            }
            let cur_insert = buf.iter_at_mark(&buf.get_insert()).offset();
            let cur_bound = buf.iter_at_mark(&buf.selection_bound()).offset();
            let adj = scrolled.vadjustment();
            let layout_revalidated = (adj.upper() - initial_upper).abs() > 1.0;
            let user_scrolled = !layout_revalidated && (adj.value() - initial_scroll).abs() > 2.0;
            if cur_insert != expected_insert || cur_bound != expected_bound || user_scrolled {
                return;
            }
            let max = adj.upper() - adj.page_size();
            if max > 0.0 {
                adj.set_value((max * fraction).clamp(0.0, max));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hortus_ffi::DocumentPersistence;

    fn sample_update(
        revision: u64,
        dirty: bool,
        issue: DocumentIssue,
        text: Option<&str>,
    ) -> DocumentUpdate {
        DocumentUpdate {
            revision,
            text: text.map(str::to_string),
            dirty,
            read_only_reason: None,
            issue,
            message: String::new(),
            copy_path: None,
            save_micros: 42,
            persistence: if dirty {
                DocumentPersistence::Unsaved
            } else {
                DocumentPersistence::Persisted
            },
        }
    }

    #[test]
    fn refresh_update_with_changed_edit_seq_never_clobbers_dirty_or_revision() {
        let mut edit = EditState::new("note.md");
        edit.dirty = true;
        edit.revision = 10;
        edit.edit_seq = 5;
        edit.refresh_gen = 3;

        let stale_clean = sample_update(9, false, DocumentIssue::None, None);
        let decision = merge_refresh_update(&mut edit, &stale_clean, false, 3, 4, None);
        assert_eq!(decision, RefreshDecision::Ignore);
        assert!(edit.dirty, "stale refresh must not clear active dirty");
        assert_eq!(edit.revision, 10, "stale refresh must not rewind revision");

        let stale_conflict = sample_update(9, true, DocumentIssue::Conflict, None);
        let decision = merge_refresh_update(&mut edit, &stale_conflict, true, 3, 4, None);
        assert_eq!(decision, RefreshDecision::Reschedule);
        assert!(edit.dirty);
        assert_eq!(edit.revision, 10);
    }

    #[test]
    fn save_update_with_concurrent_edit_preserves_dirty_and_advances_disk_stamp() {
        let mut edit = EditState::new("note.md");
        edit.dirty = true;
        edit.revision = 12;
        edit.edit_seq = 7;
        edit.issue = Some(DocumentIssue::Conflict);
        edit.message = "document.conflict".into();

        let stamp = DiskStamp {
            len: 100,
            modified_nanos: 123_456,
            ctime_nanos: 123_456,
            ino: 99,
            mode: 0o100644,
        };
        let old_ok = sample_update(11, false, DocumentIssue::None, None);
        let seq_matches = merge_save_update(&mut edit, &old_ok, 6, Some(stamp));
        assert!(!seq_matches);
        assert!(edit.dirty, "concurrent edit must stay dirty");
        assert_eq!(edit.revision, 12);
        assert_eq!(
            edit.issue,
            Some(DocumentIssue::Conflict),
            "old None save must not clear newer issue"
        );
        assert_eq!(edit.disk_stamp, Some(stamp));
        assert_eq!(edit.last_saved_stamp, Some(stamp));
    }

    #[test]
    fn stamp_matching_filters_self_save_echo_detects_external_write_and_converges_touch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let file = dir.path().join("demo.md");
        std::fs::write(&file, "version A\n").unwrap();

        let saved_stamp = read_disk_stamp(&root, "demo.md");
        assert!(saved_stamp.is_some());
        // 自写回声（不论延迟 250ms 还是 2500ms）：磁盘戳一致即精准跳过
        assert!(!should_refresh_for_stamp(false, saved_stamp, saved_stamp));
        // 保存进行中一律跳过
        assert!(!should_refresh_for_stamp(true, None, saved_stamp));

        // 外部写入不同内容：即使紧邻自写也能立即检出
        std::fs::write(&file, "version B external\n").unwrap();
        let ext_stamp = read_disk_stamp(&root, "demo.md");
        assert_ne!(ext_stamp, saved_stamp);
        assert!(should_refresh_for_stamp(false, saved_stamp, ext_stamp));

        // 模拟仅改 mtime（touch）：轮询检出 1 次，刷新返回 None 后更新 disk_stamp 即收敛
        let touched_stamp = DiskStamp {
            modified_nanos: ext_stamp.unwrap().modified_nanos + 1_000_000_000,
            ..ext_stamp.unwrap()
        };
        let mut edit = EditState::new("demo.md");
        edit.disk_stamp = ext_stamp;
        edit.refresh_gen = 1;
        assert!(poll_detected_disk_change(
            edit.disk_stamp,
            Some(touched_stamp),
            edit.issue
        ));
        let clean = sample_update(1, false, DocumentIssue::None, None);
        let decision = merge_refresh_update(&mut edit, &clean, false, 1, 0, Some(touched_stamp));
        assert!(matches!(decision, RefreshDecision::Apply { .. }));
        assert_eq!(edit.disk_stamp, Some(touched_stamp));
        assert!(
            !poll_detected_disk_change(edit.disk_stamp, Some(touched_stamp), edit.issue),
            "subsequent 2s polls must converge after single touch refresh"
        );
    }

    #[test]
    fn notice_transition_deduplicates_hidden_and_identical_states() {
        assert!(matches!(
            compute_notice_transition(None, "", &None, false, false),
            NoticeTransition::NoChange
        ));
        assert!(matches!(
            compute_notice_transition(Some(DocumentIssue::None), "", &None, false, false),
            NoticeTransition::NoChange
        ));
        let rendered = Some((DocumentIssue::Conflict, "document.conflict".to_string()));
        assert!(matches!(
            compute_notice_transition(
                Some(DocumentIssue::Conflict),
                "document.conflict",
                &rendered,
                true,
                true
            ),
            NoticeTransition::NoChange
        ));
        assert!(matches!(
            compute_notice_transition(
                Some(DocumentIssue::Missing),
                "document.missing",
                &rendered,
                true,
                true
            ),
            NoticeTransition::Render(DocumentIssue::Missing, _)
        ));
    }

    #[test]
    fn f09_accept_external_conflict_returns_rejected_and_locks_inflight() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let note = vault.join("doc.md");
        std::fs::write(&note, "version A\n").unwrap();

        let core = hortus_ffi::WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let root = vault.to_string_lossy().into_owned();
        let session = core.open_document(root.clone(), "doc.md".into()).unwrap();

        // 外部改写磁盘 -> refresh 提议 revision 0 的外部版本
        std::fs::write(&note, "version B external\n").unwrap();
        let proposed = session.refresh().unwrap();
        assert!(proposed.text.is_some());
        assert_eq!(proposed.revision, 0);

        // 在 accept_external 前本地发生编辑，revision 升至 1 -> accept_external(0) 必须被拒为 Conflict
        let rev_after_local = session.replace(0, 0, "local ".into()).unwrap();
        assert_eq!(rev_after_local, 1);

        let outcome = accept_external_and_fetch_payload(&session, 0, &root, "doc.md").unwrap();
        match outcome {
            AcceptExternalOutcome::Rejected(update) => {
                assert_eq!(update.issue, DocumentIssue::Conflict);
                let mut edit = EditState::new("doc.md");
                edit.session_bound = true;
                edit.external_accept_inflight = true;
                assert!(
                    edit.is_edit_locked(),
                    "external_accept_inflight must lock edit"
                );
                edit.external_accept_inflight = false;
                apply_session_update_to_edit(&mut edit, &update);
                assert_eq!(edit.issue, Some(DocumentIssue::Conflict));
                assert!(edit.dirty);
                assert!(!edit.is_edit_locked());
            }
            AcceptExternalOutcome::Accepted(_) => {
                panic!("stale revision must not be treated as accepted");
            }
        }

        // use_disk 正常切回磁盘版本 B，应原子返回 Accepted 且 dirty == false
        let accepted = use_disk_and_fetch_payload(&session, &root, "doc.md").unwrap();
        match accepted {
            AcceptExternalOutcome::Accepted(payload) => {
                assert_eq!(payload.text, "version B external\n");
                assert!(!payload.update.dirty);
                assert_eq!(payload.update.issue, DocumentIssue::None);
            }
            AcceptExternalOutcome::Rejected(_) => panic!("use_disk should accept disk version B"),
        }

        // 磁盘文件缺失时 use_disk 应返回 Rejected(Missing) 而非误报成功
        std::fs::remove_file(&note).unwrap();
        let missing = use_disk_and_fetch_payload(&session, &root, "doc.md").unwrap();
        assert!(matches!(
            missing,
            AcceptExternalOutcome::Rejected(u) if u.issue == DocumentIssue::Missing
        ));
    }

    #[test]
    fn f10_recover_draft_preserves_dirty_and_allows_save() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let note = vault.join("draft.md");
        std::fs::write(&note, "disk baseline\n").unwrap();

        let core = hortus_ffi::WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let root = vault.to_string_lossy().into_owned();
        {
            let s1 = core.open_document(root.clone(), "draft.md".into()).unwrap();
            s1.replace(0, 0, "RECOVERED_PREFIX ".into()).unwrap();
            s1.checkpoint().unwrap();
        }
        let s2 = core.open_document(root.clone(), "draft.md".into()).unwrap();
        assert_eq!(s2.initial().unwrap().issue, DocumentIssue::Recovery);
        let _ = s2.recover(true).unwrap();

        let payload = fetch_consistent_reload_payload(&s2, &root, "draft.md").unwrap();
        assert!(payload.text.starts_with("RECOVERED_PREFIX "));
        assert!(payload.update.dirty, "recover(true) must keep dirty=true");
        assert_eq!(payload.update.issue, DocumentIssue::None);

        let mut edit = EditState::new("draft.md");
        edit.session_bound = true;
        apply_session_update_to_edit(&mut edit, &payload.update);
        assert!(
            edit.dirty,
            "reloaded EditState must stay dirty after recover(true)"
        );
        assert_eq!(edit.issue, None);
        assert!(!edit.is_edit_locked());

        let save_temp = tmp.path().join("save-tmp");
        std::fs::create_dir_all(&save_temp).unwrap();
        let saved = s2
            .save(
                save_temp.to_string_lossy().into_owned(),
                hortus_ffi::SaveChoice::Normal,
            )
            .unwrap();
        assert!(!saved.dirty);
        assert_eq!(saved.issue, DocumentIssue::None);
        assert_eq!(
            std::fs::read_to_string(&note).unwrap(),
            "RECOVERED_PREFIX disk baseline\n"
        );
    }

    #[test]
    fn f13_window_close_join_error_never_approves_close() {
        let jobs = vec!["a.md".to_string(), "b.md".to_string()];
        let on_panic = evaluate_window_close_results(&jobs, Err(()));
        assert_eq!(
            on_panic, jobs,
            "spawn_blocking error must keep every pending path in still_unsaved"
        );

        let mixed = evaluate_window_close_results(
            &jobs,
            Ok(vec![
                ("a.md".into(), DocumentPersistence::Persisted),
                ("b.md".into(), DocumentPersistence::Unsaved),
            ]),
        );
        assert_eq!(mixed, vec!["b.md".to_string()]);

        let recovery_ok = evaluate_window_close_results(
            &jobs,
            Ok(vec![
                ("a.md".into(), DocumentPersistence::RecoveryDraft),
                ("b.md".into(), DocumentPersistence::Persisted),
            ]),
        );
        assert!(recovery_ok.is_empty());

        let mut edit = EditState::new("a.md");
        edit.session_bound = true;
        edit.close_inflight = true;
        assert!(edit.is_edit_locked());
        edit.close_inflight = false;
        assert!(!edit.is_edit_locked());
    }

    #[test]
    fn f17_checkpoint_retries_after_failure_with_bounded_backoff() {
        let mut edit = EditState::new("ckpt.md");
        edit.dirty = true;
        edit.edit_seq = 3;

        // 首次进入 inflight；inflight 期间不重复触发
        assert_eq!(should_run_checkpoint(&mut edit), Some(3));
        assert!(edit.checkpoint_inflight);
        assert_eq!(should_run_checkpoint(&mut edit), None);

        // 第 1 次失败：不推进 last_checkpoint_seq，下个周期立即可重试
        finish_checkpoint_attempt(&mut edit, 3, false);
        assert!(!edit.checkpoint_inflight);
        assert_eq!(edit.last_checkpoint_seq, 0);
        assert_eq!(edit.checkpoint_failures, 1);
        assert_eq!(should_run_checkpoint(&mut edit), Some(3));

        // 第 2 次失败：跳过 1 周期后再试
        finish_checkpoint_attempt(&mut edit, 3, false);
        assert_eq!(edit.checkpoint_failures, 2);
        assert_eq!(should_run_checkpoint(&mut edit), None);
        assert_eq!(should_run_checkpoint(&mut edit), Some(3));

        // 成功后推进 last_checkpoint_seq 并清零退避计数
        finish_checkpoint_attempt(&mut edit, 3, true);
        assert_eq!(edit.last_checkpoint_seq, 3);
        assert_eq!(edit.checkpoint_failures, 0);
        assert_eq!(should_run_checkpoint(&mut edit), None);

        // 达到上限后停止刷盘，直到新编辑重置失败计数
        edit.edit_seq = 4;
        for _ in 0..MAX_CHECKPOINT_RETRIES {
            edit.checkpoint_backoff_ticks = 0;
            assert_eq!(should_run_checkpoint(&mut edit), Some(4));
            finish_checkpoint_attempt(&mut edit, 4, false);
        }
        edit.checkpoint_backoff_ticks = 0;
        assert_eq!(should_run_checkpoint(&mut edit), None);
    }

    #[test]
    fn f16_reload_anchor_preserves_selection_direction_and_cancels_on_user_move() {
        crate::platform::style::run_on_gtk_test_thread(
            "f16_reload_anchor_preserves_selection_direction_and_cancels_on_user_move",
            || {
                let buffer = gtk4::TextBuffer::new(None);
                let long_text: String =
                    (0..120).map(|i| format!("line-{i:03} content\n")).collect();
                buffer.set_text(&long_text);
                let view = gtk4::TextView::with_buffer(&buffer);
                let scrolled = gtk4::ScrolledWindow::builder().child(&view).build();
                let win = gtk4::Window::builder()
                    .default_width(480)
                    .default_height(240)
                    .child(&scrolled)
                    .build();
                win.present();
                let ctx = glib::MainContext::default();
                let ready = std::time::Instant::now() + std::time::Duration::from_millis(400);
                while std::time::Instant::now() < ready {
                    ctx.iteration(false);
                    if scrolled.vadjustment().upper() > scrolled.vadjustment().page_size() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }

                // 反向选区（insert < selection_bound）
                let ins = buffer.iter_at_offset(5);
                let bnd = buffer.iter_at_offset(14);
                buffer.select_range(&ins, &bnd);
                let adj = scrolled.vadjustment();
                let max = (adj.upper() - adj.page_size()).max(0.0);
                if max > 0.0 {
                    adj.set_value(max * 0.5);
                }

                let anchor = capture_edit_reload_anchor(true, None, true, &scrolled, &buffer);
                assert_eq!(anchor.cursor_offset, Some(5));
                assert_eq!(anchor.selection_bound_offset, Some(14));

                // 模拟重载重置缓冲并恢复锚点，验证选区方向保持一致
                let edit_state = Rc::new(RefCell::new(EditState::new("anchor.md")));
                buffer.set_text(&long_text);
                adj.set_value(0.0);
                restore_edit_reload_anchor(anchor, &edit_state, &scrolled, &buffer);
                assert_eq!(buffer.iter_at_mark(&buffer.get_insert()).offset(), 5);
                assert_eq!(buffer.iter_at_mark(&buffer.selection_bound()).offset(), 14);

                // idle 执行前模拟用户手动移动光标，必须取消旧滚动恢复
                let moved = buffer.iter_at_offset(20);
                buffer.place_cursor(&moved);
                let scroll_before_idle = adj.value();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                assert!(
                    (adj.value() - scroll_before_idle).abs() <= 2.0,
                    "user cursor move before idle must cancel reload scroll restore"
                );

                // 布局稳定时，idle 执行前用户手动滚动也必须取消旧滚动恢复
                if max > 40.0 {
                    adj.set_value(0.0);
                    restore_edit_reload_anchor(anchor, &edit_state, &scrolled, &buffer);
                    adj.set_value(max * 0.85);
                    let user_scroll = adj.value();
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                    assert!(
                        (adj.value() - user_scroll).abs() <= 2.0,
                        "user manual scroll before idle must cancel reload scroll restore"
                    );
                }
                win.close();
                while ctx.pending() {
                    ctx.iteration(false);
                }
            },
        );
    }

    #[test]
    fn l17a_f17_save_and_refresh_concurrent_race_ignored() {
        let stamp_old = Some(DiskStamp {
            len: 10,
            modified_nanos: 100,
            ctime_nanos: 100,
            ino: 1,
            mode: 0o644,
        });
        let stamp_new = Some(DiskStamp {
            len: 12,
            modified_nanos: 200,
            ctime_nanos: 200,
            ino: 1,
            mode: 0o644,
        });

        let mut edit = EditState::new("race.md");
        edit.session_bound = true;
        edit.dirty = true;
        edit.edit_seq = 5;
        edit.revision = 5;
        edit.disk_stamp = stamp_old;
        let gen_before_save = edit.refresh_gen;

        // 1. 并发保存先完成：推进 refresh_gen、清 dirty、更新 revision 与 disk_stamp
        let save_upd = DocumentUpdate {
            dirty: false,
            revision: 6,
            issue: DocumentIssue::None,
            message: String::new(),
            read_only_reason: None,
            copy_path: None,
            text: None,
            persistence: DocumentPersistence::Persisted,
            save_micros: 42,
        };
        assert!(merge_save_update(&mut edit, &save_upd, 5, stamp_new));
        assert!(!edit.dirty);
        assert_eq!(edit.revision, 6);
        assert_eq!(edit.disk_stamp, stamp_new);
        assert_eq!(edit.refresh_gen, gen_before_save.wrapping_add(1));

        // 迟到的旧刷新回包（携带旧 refresh_gen）必须被忽略
        let stale_refresh = DocumentUpdate {
            dirty: true,
            revision: 5,
            issue: DocumentIssue::None,
            message: String::new(),
            read_only_reason: None,
            copy_path: None,
            text: None,
            persistence: DocumentPersistence::Unsaved,
            save_micros: 0,
        };
        assert_eq!(
            merge_refresh_update(
                &mut edit,
                &stale_refresh,
                true,
                gen_before_save,
                5,
                stamp_old
            ),
            RefreshDecision::Ignore
        );
        assert!(!edit.dirty);
        assert_eq!(edit.revision, 6);
        assert_eq!(edit.disk_stamp, stamp_new);

        // 2. 即使 refresh_gen 一致，只要 save_inflight 为真也必须忽略刷新回包
        let cur_gen = edit.refresh_gen;
        edit.save_inflight = true;
        assert_eq!(
            merge_refresh_update(&mut edit, &stale_refresh, false, cur_gen, 5, stamp_old),
            RefreshDecision::Ignore
        );
        edit.save_inflight = false;

        // 3. dirty_before && !edit.dirty && update.dirty 即使 refresh_gen 一致也必须忽略
        assert_eq!(
            merge_refresh_update(&mut edit, &stale_refresh, true, cur_gen, 5, stamp_old),
            RefreshDecision::Ignore
        );
        assert!(!edit.dirty);
        assert_eq!(edit.revision, 6);

        // 4. update.text.is_none() && update.revision < edit.revision 必须忽略，防止倒退 revision
        let older_clean = DocumentUpdate {
            dirty: false,
            revision: 5,
            issue: DocumentIssue::None,
            message: String::new(),
            read_only_reason: None,
            copy_path: None,
            text: None,
            persistence: DocumentPersistence::Persisted,
            save_micros: 0,
        };
        assert_eq!(
            merge_refresh_update(&mut edit, &older_clean, false, cur_gen, 5, stamp_old),
            RefreshDecision::Ignore
        );
        assert_eq!(edit.revision, 6);
        assert_eq!(edit.disk_stamp, stamp_new);
    }
}
