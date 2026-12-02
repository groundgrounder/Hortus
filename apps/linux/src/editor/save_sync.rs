// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 磁盘指纹对账、批量时间戳采集与热重载滚动/光标锚点辅助。

use crate::editor::EditState;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DocumentIssue, DocumentUpdate};
use std::path::Path;
use std::time::Instant;

/// 磁盘文件指纹：用于精确识别自保存回声、权限变更与外部写入。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskStamp {
    pub len: u64,
    pub modified_nanos: u128,
    pub ctime_nanos: i128,
    pub ino: u64,
    pub mode: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EditReloadAnchor {
    pub reading_fraction: Option<f64>,
    pub edit_fraction: Option<f64>,
    pub cursor_offset: Option<i32>,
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
    if edit.refresh_gen != refresh_gen {
        return RefreshDecision::Ignore;
    }
    if edit.edit_seq != edit_seq_before {
        let external_signal = update.issue != DocumentIssue::None
            || update.text.is_some()
            || update.read_only_reason != edit.read_only_reason;
        return if external_signal && !edit.save_inflight {
            RefreshDecision::Reschedule
        } else {
            RefreshDecision::Ignore
        };
    }
    if dirty_before && !edit.dirty && update.issue == DocumentIssue::Conflict {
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
    let (edit_fraction, cursor_offset) = if editing {
        let insert = edit_buffer.get_insert();
        let offset = edit_buffer.iter_at_mark(&insert).offset();
        (capture_scrolled_fraction(edit_scrolled), Some(offset))
    } else {
        (None, None)
    };
    EditReloadAnchor {
        reading_fraction,
        edit_fraction,
        cursor_offset,
    }
}

pub fn restore_edit_reload_anchor(
    anchor: EditReloadAnchor,
    edit_scrolled: &gtk4::ScrolledWindow,
    edit_buffer: &gtk4::TextBuffer,
) {
    if let Some(offset) = anchor.cursor_offset {
        let clamped = offset.clamp(0, edit_buffer.char_count());
        let iter = edit_buffer.iter_at_offset(clamped);
        edit_buffer.place_cursor(&iter);
    }
    if let Some(fraction) = anchor.edit_fraction {
        let weak_scrolled = edit_scrolled.downgrade();
        glib::idle_add_local_once(move || {
            let Some(scrolled) = weak_scrolled.upgrade() else {
                return;
            };
            let adj = scrolled.vadjustment();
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
}
