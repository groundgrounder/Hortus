// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 每标签独立文档会话状态：增量编辑同步、世代防竞态与定时器管理。

use crate::core::text::EditOffsets;
use crate::core::{FileKind, file_kind_for_path, line_list_continuation, syntax_language_for_path};
use crate::editor::save_sync::DiskStamp;
use crate::platform::style::{shift_applied_runs_for_delete, shift_applied_runs_for_insert};
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DocumentIssue, DocumentSession, SaveChoice};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

/// 每个编辑标签页与内核同步的状态；拆出后避免信号回调重入窗口状态借用。
pub struct EditState {
    pub path: String,
    pub file_kind: FileKind,
    pub syntax_language: Option<&'static str>,
    pub text: String,
    offsets: EditOffsets,
    /// 程序加载/重置正文时暂停把缓冲区变更发给内核。
    pub suppress: bool,
    /// 是否已绑定真实会话；未加载完成或加载失败前始终锁定编辑。
    pub session_bound: bool,
    pub dirty: bool,
    pub revision: u64,
    pub issue: Option<DocumentIssue>,
    pub message: String,
    pub read_only_reason: Option<String>,
    pub save_inflight: bool,
    pub save_queued: Option<(SaveChoice, bool)>,
    pub pending_external_recheck: bool,
    pub external_accept_inflight: bool,
    pub external_accept_gen: u64,
    pub close_inflight: bool,
    pub file_op_locked: bool,
    pub rollback_gen: u64,
    pub rollback_pending: bool,
    pub save_after_rollback: Option<(SaveChoice, bool)>,
    pub user_action_depth: u32,
    pub user_action_failed: bool,
    pub pending_deleted_in_action: Option<(u64, usize, String)>,
    pub preedit_active: bool,
    pub pending_restyle_after_preedit: bool,
    pub pending_reload_after_preedit: bool,
    pub last_save_micros: u64,
    pub restyle_gen: u64,
    pub autosave_gen: u64,
    pub refresh_gen: u64,
    pub edit_seq: u64,
    pub last_checkpoint_seq: u64,
    pub checkpoint_inflight: bool,
    pub checkpoint_failures: u32,
    pub checkpoint_backoff_ticks: u8,
    pub restyles: u32,
    pub saves: u32,
    pub reading_reloads: u32,
    pub last_style_micros: u64,
    pub load_style_micros: u64,
    pub last_saved_at: Option<Instant>,
    pub last_saved_stamp: Option<DiskStamp>,
    pub refreshes: u32,
    pub poll_refreshes: u32,
    pub last_refresh_issue: Option<DocumentIssue>,
    pub disk_stamp: Option<DiskStamp>,
    pub last_applied_runs: Vec<(usize, usize, u32)>,
    pub note_edited_pending: bool,
    pub note_edited_source: Option<glib::SourceId>,
    pub rendered_notice: Option<(DocumentIssue, String)>,
    pub restyle_source: Option<glib::SourceId>,
    pub autosave_source: Option<glib::SourceId>,
    pub checkpoint_source: Option<glib::SourceId>,
    pub blocks_refresh_gen: u64,
    pub blocks_refresh_source: Option<glib::SourceId>,
}

impl EditState {
    pub fn new(path: &str) -> Self {
        Self {
            path: path.to_string(),
            file_kind: file_kind_for_path(path).unwrap_or(FileKind::Markdown),
            syntax_language: syntax_language_for_path(path),
            text: String::new(),
            offsets: EditOffsets::default(),
            suppress: false,
            session_bound: false,
            dirty: false,
            revision: 0,
            issue: None,
            message: String::new(),
            read_only_reason: None,
            save_inflight: false,
            save_queued: None,
            pending_external_recheck: false,
            external_accept_inflight: false,
            external_accept_gen: 0,
            close_inflight: false,
            file_op_locked: false,
            rollback_gen: 0,
            rollback_pending: false,
            save_after_rollback: None,
            user_action_depth: 0,
            user_action_failed: false,
            pending_deleted_in_action: None,
            preedit_active: false,
            pending_restyle_after_preedit: false,
            pending_reload_after_preedit: false,
            last_save_micros: 0,
            restyle_gen: 0,
            autosave_gen: 0,
            refresh_gen: 0,
            edit_seq: 0,
            last_checkpoint_seq: 0,
            checkpoint_inflight: false,
            checkpoint_failures: 0,
            checkpoint_backoff_ticks: 0,
            restyles: 0,
            saves: 0,
            reading_reloads: 0,
            last_style_micros: 0,
            load_style_micros: 0,
            last_saved_at: None,
            last_saved_stamp: None,
            refreshes: 0,
            poll_refreshes: 0,
            last_refresh_issue: None,
            disk_stamp: None,
            last_applied_runs: Vec::new(),
            note_edited_pending: false,
            note_edited_source: None,
            rendered_notice: None,
            restyle_source: None,
            autosave_source: None,
            checkpoint_source: None,
            blocks_refresh_gen: 0,
            blocks_refresh_source: None,
        }
    }

    pub(crate) fn set_text(&mut self, text: String) {
        self.text = text;
        self.offsets = EditOffsets::default();
    }

    /// 借用稀疏检查点索引在 `O(log N)` 内将字符偏移转为 UTF-16 偏移（首次或文本变更后自动按需重建检查点）。
    pub(crate) fn char_to_utf16(&mut self, char_index: usize) -> usize {
        self.offsets
            .at(&self.text, char_index)
            .map(|off| off.utf16)
            .unwrap_or_else(|| self.text.encode_utf16().count())
    }

    /// 只读查询 UTF-16 偏移：命中已有稀疏检查点时 `O(log N)` 返回，避免主线程 `O(N)` 扫描全文。
    pub(crate) fn char_to_utf16_ref(&self, char_index: usize) -> usize {
        if char_index == 0 {
            return 0;
        }
        self.offsets
            .at_existing(&self.text, char_index)
            .map(|off| off.utf16)
            .unwrap_or_else(|| {
                self.text
                    .chars()
                    .take(char_index)
                    .map(char::len_utf16)
                    .sum()
            })
    }

    /// 统一判定编辑视图是否应锁定为只读（未绑定会话、待恢复草稿、磁盘只读、外部接受中、关闭保护或文件操作冻结中）。
    pub fn is_edit_locked(&self) -> bool {
        !self.session_bound
            || self.issue == Some(DocumentIssue::Recovery)
            || self.read_only_reason.is_some()
            || self.external_accept_inflight
            || self.close_inflight
            || self.file_op_locked
            || self.rollback_pending
    }

    pub fn cancel_timers(&mut self) {
        self.note_edited_pending = false;
        if let Some(id) = self.note_edited_source.take() {
            id.remove();
        }
        if let Some(id) = self.restyle_source.take() {
            id.remove();
        }
        if let Some(id) = self.autosave_source.take() {
            id.remove();
        }
        if let Some(id) = self.checkpoint_source.take() {
            id.remove();
        }
        if let Some(id) = self.blocks_refresh_source.take() {
            id.remove();
        }
    }
}

impl Drop for EditState {
    fn drop(&mut self) {
        self.cancel_timers();
    }
}

/// 判断按键是否为应触发列表续写的原生回车（排除修饰键、补全可见、输入法组合态及不可编辑态）。
pub fn should_continue_list_on_key(
    keyval: gtk4::gdk::Key,
    state: gtk4::gdk::ModifierType,
    preedit_active: bool,
    completion_visible: bool,
    editable: bool,
) -> bool {
    use gtk4::gdk::{Key, ModifierType};
    if !editable || preedit_active || completion_visible {
        return false;
    }
    if !matches!(keyval, Key::Return | Key::KP_Enter) {
        return false;
    }
    let blocked = ModifierType::SHIFT_MASK
        | ModifierType::CONTROL_MASK
        | ModifierType::ALT_MASK
        | ModifierType::SUPER_MASK
        | ModifierType::META_MASK;
    (state & blocked).is_empty()
}

/// 基于选区起点所在行（起点之前的文本）计算列表续写前缀。
pub fn compute_return_list_prefix(buffer: &gtk4::TextBuffer) -> Option<String> {
    let insert = buffer.iter_at_mark(&buffer.get_insert());
    let bound = buffer.iter_at_mark(&buffer.selection_bound());
    let start = if insert.offset() <= bound.offset() {
        insert
    } else {
        bound
    };
    let mut line_start = start;
    line_start.set_line_offset(0);
    let line_before = buffer.text(&line_start, &start, true);
    line_list_continuation(line_before.as_str())
}

/// 原子执行原生回车列表续写：将选区删除、换行与续写前缀合并在单个原生撤销动作内。
pub fn execute_native_list_return(
    view: &gtk4::TextView,
    buffer: &gtk4::TextBuffer,
    edit_state: &Rc<RefCell<EditState>>,
) -> bool {
    let (locked, is_markdown) = {
        let edit = edit_state.borrow();
        (
            edit.suppress || edit.is_edit_locked(),
            edit.file_kind == FileKind::Markdown,
        )
    };
    if locked || !is_markdown || !view.is_editable() || !view.has_focus() {
        return false;
    }
    let Some(prefix) = compute_return_list_prefix(buffer) else {
        return false;
    };
    let insertion = format!("\n{prefix}");
    buffer.begin_user_action();
    if buffer.has_selection() {
        buffer.delete_selection(true, true);
    }
    let mut iter = buffer.iter_at_mark(&buffer.get_insert());
    buffer.insert(&mut iter, &insertion);
    buffer.end_user_action();
    view.scroll_mark_onscreen(&buffer.get_insert());
    true
}

pub enum EditCommitOutcome {
    Ignored,
    Committed,
    Rollback {
        expected_seq: u64,
        rollback_gen: u64,
    },
}

fn record_replace_error(edit: &mut EditState, reason: &str) {
    edit.issue = Some(DocumentIssue::SaveFailed);
    edit.message = reason.to_string();
    if reason.contains("read_only") || reason.contains("readonly") {
        edit.read_only_reason = Some(reason.to_string());
    }
}

fn bump_rollback_epoch(edit: &mut EditState) -> (u64, u64) {
    edit.rollback_pending = true;
    edit.rollback_gen = edit.rollback_gen.wrapping_add(1);
    (edit.edit_seq, edit.rollback_gen)
}

fn restore_pending_deleted_in_action(
    edit: &mut EditState,
    session: &DocumentSession,
    expected_char_off: Option<usize>,
    reason: &str,
) {
    if edit.user_action_depth == 0 || reason.contains("read_only") || reason.contains("readonly") {
        return;
    }
    let Some((del_u16, del_char, del_text)) = edit.pending_deleted_in_action.take() else {
        return;
    };
    if expected_char_off.is_some_and(|off| off != del_char) {
        return;
    }
    if let Ok(restored_rev) = session.replace(del_u16, 0, del_text.clone())
        && let Some(at) = edit.offsets.at(&edit.text, del_char)
    {
        let restored_chars = del_text.chars().count();
        edit.offsets.replace(&mut edit.text, at, at, &del_text);
        shift_applied_runs_for_insert(&mut edit.last_applied_runs, del_char, restored_chars);
        edit.revision = restored_rev;
        edit.edit_seq = edit.edit_seq.wrapping_add(1);
    }
}

/// 将单次 `insert-text` 提交给内核会话：严格校验字符边界并在选区替换半失败时尽力还原删掉片段。
pub fn commit_insert_to_session(
    edit: &mut EditState,
    session: &DocumentSession,
    raw_offset: i32,
    text: &str,
) -> EditCommitOutcome {
    if edit.suppress || edit.rollback_pending {
        return EditCommitOutcome::Ignored;
    }
    if edit.user_action_depth > 0 && edit.user_action_failed {
        let (expected_seq, rollback_gen) = bump_rollback_epoch(edit);
        return EditCommitOutcome::Rollback {
            expected_seq,
            rollback_gen,
        };
    }
    let at = usize::try_from(raw_offset)
        .ok()
        .and_then(|char_off| edit.offsets.at(&edit.text, char_off));
    let Some(at) = at else {
        restore_pending_deleted_in_action(edit, session, None, "edit.offset_out_of_bounds");
        if edit.user_action_depth > 0 {
            edit.user_action_failed = true;
        }
        record_replace_error(edit, "edit.offset_out_of_bounds");
        let (expected_seq, rollback_gen) = bump_rollback_epoch(edit);
        return EditCommitOutcome::Rollback {
            expected_seq,
            rollback_gen,
        };
    };
    let char_off = at.chars;
    match session.replace(at.utf16 as u64, 0, text.to_string()) {
        Ok(revision) => {
            let inserted_chars = text.chars().count();
            edit.offsets.replace(&mut edit.text, at, at, text);
            shift_applied_runs_for_insert(&mut edit.last_applied_runs, char_off, inserted_chars);
            edit.edit_seq = edit.edit_seq.wrapping_add(1);
            edit.revision = revision;
            edit.dirty = true;
            edit.checkpoint_failures = 0;
            edit.checkpoint_backoff_ticks = 0;
            edit.pending_deleted_in_action = None;
            EditCommitOutcome::Committed
        }
        Err(err) => {
            let reason = err.to_string();
            restore_pending_deleted_in_action(edit, session, Some(char_off), &reason);
            if edit.user_action_depth > 0 {
                edit.user_action_failed = true;
            }
            record_replace_error(edit, &reason);
            let (expected_seq, rollback_gen) = bump_rollback_epoch(edit);
            EditCommitOutcome::Rollback {
                expected_seq,
                rollback_gen,
            }
        }
    }
}

/// 将单次 `delete-range` 提交给内核会话：严格校验起止偏移，越界或失败均转入带代际回滚。
pub fn commit_delete_to_session(
    edit: &mut EditState,
    session: &DocumentSession,
    raw_start: i32,
    raw_end: i32,
) -> EditCommitOutcome {
    if edit.suppress || edit.rollback_pending || raw_end <= raw_start {
        return EditCommitOutcome::Ignored;
    }
    if edit.user_action_depth > 0 && edit.user_action_failed {
        let (expected_seq, rollback_gen) = bump_rollback_epoch(edit);
        return EditCommitOutcome::Rollback {
            expected_seq,
            rollback_gen,
        };
    }
    let bounds = usize::try_from(raw_start)
        .ok()
        .zip(usize::try_from(raw_end).ok())
        .and_then(|(start, end)| {
            Some((
                edit.offsets.at(&edit.text, start)?,
                edit.offsets.at(&edit.text, end)?,
            ))
        });
    let Some((start, end)) = bounds else {
        if edit.user_action_depth > 0 {
            edit.user_action_failed = true;
        }
        record_replace_error(edit, "edit.offset_out_of_bounds");
        let (expected_seq, rollback_gen) = bump_rollback_epoch(edit);
        return EditCommitOutcome::Rollback {
            expected_seq,
            rollback_gen,
        };
    };
    let deleted_slice =
        (edit.user_action_depth > 0).then(|| edit.text[start.byte..end.byte].to_string());
    let start_u16 = start.utf16 as u64;
    match session.replace(start_u16, (end.utf16 - start.utf16) as u64, String::new()) {
        Ok(revision) => {
            edit.offsets.replace(&mut edit.text, start, end, "");
            shift_applied_runs_for_delete(&mut edit.last_applied_runs, start.chars, end.chars);
            edit.edit_seq = edit.edit_seq.wrapping_add(1);
            edit.revision = revision;
            edit.dirty = true;
            edit.checkpoint_failures = 0;
            edit.checkpoint_backoff_ticks = 0;
            edit.pending_deleted_in_action = deleted_slice.map(|txt| (start_u16, start.chars, txt));
            EditCommitOutcome::Committed
        }
        Err(err) => {
            if edit.user_action_depth > 0 {
                edit.user_action_failed = true;
            }
            record_replace_error(edit, &err.to_string());
            let (expected_seq, rollback_gen) = bump_rollback_epoch(edit);
            EditCommitOutcome::Rollback {
                expected_seq,
                rollback_gen,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::normalize_line_endings;

    #[test]
    fn f11_oob_rejected_and_readonly_sets_lock_without_borrowing_widget() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let note = vault.join("oob.md");
        std::fs::write(&note, "hello world").unwrap();

        let core = hortus_ffi::WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let root = vault.to_string_lossy().into_owned();
        let session = core.open_document(root.clone(), "oob.md".into()).unwrap();

        let mut edit = EditState::new("oob.md");
        edit.session_bound = true;
        edit.text = "hello world".into();

        // 越界偏移（负值与超文末）绝不写入内核，转走带 epoch 回滚
        assert!(matches!(
            commit_insert_to_session(&mut edit, &session, -1, "X"),
            EditCommitOutcome::Rollback { .. }
        ));
        assert!(matches!(
            commit_insert_to_session(&mut edit, &session, 3, "X"),
            EditCommitOutcome::Ignored
        ));
        assert!(matches!(
            commit_delete_to_session(&mut edit, &session, 2, 5),
            EditCommitOutcome::Ignored
        ));
        assert_eq!(session.snapshot().unwrap().text, "hello world");

        // 选区替换半失败：delete 成功随后同动作内 insert 失败（如越界），必须恢复被删选区，内容零丢失（F18）
        edit.rollback_pending = false;
        edit.user_action_depth = 1;
        edit.user_action_failed = false;
        assert!(matches!(
            commit_delete_to_session(&mut edit, &session, 6, 11),
            EditCommitOutcome::Committed
        ));
        assert!(edit.pending_deleted_in_action.is_some());
        assert!(matches!(
            commit_insert_to_session(&mut edit, &session, 99, "bad"),
            EditCommitOutcome::Rollback { .. }
        ));
        assert!(edit.user_action_failed);
        assert!(edit.pending_deleted_in_action.is_none());
        assert_eq!(edit.text, "hello world");
        assert_eq!(
            session.snapshot().unwrap().text,
            "hello world",
            "F18: OOB insert after selection delete must restore deleted slice into DocumentSession"
        );

        // 模拟会话只读拒绝：回滚结束后仍需保持只读。
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o444)).unwrap();
            let ro_session = core.open_document(root, "oob.md".into()).unwrap();
            let mut ro_edit = EditState::new("oob.md");
            ro_edit.session_bound = true;
            ro_edit.text = "hello world".into();
            let outcome = commit_insert_to_session(&mut ro_edit, &ro_session, 0, "Z");
            assert!(matches!(outcome, EditCommitOutcome::Rollback { .. }));
            assert!(ro_edit.read_only_reason.is_some());
            std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
    }

    #[test]
    fn f15_and_f16_native_return_single_undo_plain_lf_and_crlf_paste_gtk() {
        use gtk4::gdk::{Key, ModifierType};
        assert!(should_continue_list_on_key(
            Key::Return,
            ModifierType::empty(),
            false,
            false,
            true
        ));
        assert!(!should_continue_list_on_key(
            Key::Return,
            ModifierType::CONTROL_MASK,
            false,
            false,
            true
        ));
        assert!(!should_continue_list_on_key(
            Key::Return,
            ModifierType::ALT_MASK,
            false,
            false,
            true
        ));
        assert!(!should_continue_list_on_key(
            Key::Return,
            ModifierType::SUPER_MASK,
            false,
            false,
            true
        ));
        assert!(!should_continue_list_on_key(
            Key::Return,
            ModifierType::empty(),
            true,
            false,
            true
        ));
        assert!(!should_continue_list_on_key(
            Key::Return,
            ModifierType::empty(),
            false,
            true,
            true
        ));

        crate::platform::style::run_on_gtk_test_thread(
            "f15_and_f16_native_return_single_undo_plain_lf_and_crlf_paste_gtk",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("edit.md"), "- item").unwrap();

                let core = hortus_ffi::WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let root = vault.to_string_lossy().into_owned();
                let session = core.open_document(root.clone(), "edit.md".into()).unwrap();

                let buffer = gtk4::TextBuffer::new(None);
                buffer.set_enable_undo(true);
                let view = gtk4::TextView::with_buffer(&buffer);
                view.set_editable(true);
                let child_view = gtk4::TextView::new();
                let container = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                container.append(&view);
                container.append(&child_view);
                let win = gtk4::Window::builder()
                    .default_width(320)
                    .default_height(200)
                    .child(&container)
                    .build();
                win.present();
                let ctx = glib::MainContext::default();
                while ctx.pending() {
                    ctx.iteration(false);
                }

                let edit_state = Rc::new(RefCell::new(EditState::new("edit.md")));
                {
                    let mut edit = edit_state.borrow_mut();
                    edit.session_bound = true;
                    edit.suppress = true;
                    edit.text = "- item".into();
                }
                buffer.set_text("- item");
                edit_state.borrow_mut().suppress = false;

                let es_ins = Rc::clone(&edit_state);
                let sess_ins = std::sync::Arc::clone(&session);
                buffer.connect_insert_text(move |buf, loc, text| {
                    if text.is_empty() || es_ins.borrow().suppress {
                        return;
                    }
                    if text.contains('\r') {
                        let normalized = normalize_line_endings(text);
                        buf.stop_signal_emission_by_name("insert-text");
                        buf.insert(loc, &normalized);
                        return;
                    }
                    let _ = commit_insert_to_session(
                        &mut es_ins.borrow_mut(),
                        &sess_ins,
                        loc.offset(),
                        text,
                    );
                });
                let es_del = Rc::clone(&edit_state);
                let sess_del = std::sync::Arc::clone(&session);
                buffer.connect_delete_range(move |_, s, e| {
                    let _ = commit_delete_to_session(
                        &mut es_del.borrow_mut(),
                        &sess_del,
                        s.offset(),
                        e.offset(),
                    );
                });

                // 1. 粘贴单 "\n" 绝不误触发列表续写
                let mut end = buffer.end_iter();
                buffer.place_cursor(&end);
                buffer.begin_user_action();
                buffer.insert(&mut end, "\n");
                buffer.end_user_action();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "- item\n"
                );
                // 撤销再重做还原 "\n" 也绝不触发续写
                buffer.undo();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "- item"
                );
                buffer.redo();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "- item\n"
                );
                buffer.undo();

                // 2. F04 防御：焦点不在外层 edit_view（如在子编辑器）时严禁截获回车改写外层列表
                let end = buffer.end_iter();
                buffer.place_cursor(&end);
                child_view.grab_focus();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                assert!(!view.has_focus());
                assert!(
                    !execute_native_list_return(&view, &buffer, &edit_state),
                    "F04: execute_native_list_return must return false when outer view does not hold focus"
                );
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "- item"
                );

                // 2b. 聚焦外层 edit_view 时原生回车续写与换行处于同一撤销动作，单次 undo 无残留
                view.grab_focus();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                assert!(view.has_focus());
                let end = buffer.end_iter();
                buffer.place_cursor(&end);
                assert!(execute_native_list_return(&view, &buffer, &edit_state));
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "- item\n- "
                );
                assert_eq!(session.snapshot().unwrap().text, "- item\n- ");
                buffer.undo();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "- item"
                );
                assert_eq!(session.snapshot().unwrap().text, "- item");

                // 3. F16：粘贴含 CRLF 与 emoji 文本，内存/缓冲/会话/落盘重开完全一致且无多余 \r
                let mut end = buffer.end_iter();
                buffer.begin_user_action();
                buffer.insert(&mut end, "\r\nline2😀\r\nline3");
                buffer.end_user_action();
                let expected = "- item\nline2😀\nline3";
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    expected
                );
                assert_eq!(edit_state.borrow().text, expected);
                assert_eq!(session.snapshot().unwrap().text, expected);
                assert!(!expected.contains('\r'));

                // 后续在 emoji 后继续插入验证偏移完全对齐
                let mut end = buffer.end_iter();
                buffer.insert(&mut end, "!");
                assert_eq!(session.snapshot().unwrap().text, format!("{expected}!"));

                let save_temp = tmp.path().join("save-tmp");
                std::fs::create_dir_all(&save_temp).unwrap();
                let _ = session
                    .save(save_temp.to_string_lossy().into_owned(), SaveChoice::Normal)
                    .unwrap();
                let reopened = core.open_document(root, "edit.md".into()).unwrap();
                assert_eq!(reopened.snapshot().unwrap().text, format!("{expected}!"));
                win.close();
                while ctx.pending() {
                    ctx.iteration(false);
                }
            },
        );
    }

    #[test]
    fn l17a_f04_execute_native_list_return_requires_outer_view_focus() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l17a_f04_execute_native_list_return_requires_outer_view_focus",
            || {
                let buffer = gtk4::TextBuffer::new(None);
                buffer.set_text("- outer list item");
                let view = gtk4::TextView::with_buffer(&buffer);
                view.set_editable(true);
                let inline_child = gtk4::TextView::new();
                let container = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                container.append(&view);
                container.append(&inline_child);
                let win = gtk4::Window::builder()
                    .default_width(360)
                    .default_height(200)
                    .child(&container)
                    .build();
                win.present();
                let ctx = glib::MainContext::default();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                let edit_state = Rc::new(RefCell::new(EditState::new("f04.md")));
                edit_state.borrow_mut().session_bound = true;

                let end = buffer.end_iter();
                buffer.place_cursor(&end);
                inline_child.grab_focus();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                assert!(!view.has_focus());
                assert!(!execute_native_list_return(&view, &buffer, &edit_state));
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "- outer list item"
                );

                view.grab_focus();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                assert!(view.has_focus());
                assert!(execute_native_list_return(&view, &buffer, &edit_state));
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "- outer list item\n- "
                );

                win.close();
                while ctx.pending() {
                    ctx.iteration(false);
                }
            },
        );
    }

    #[test]
    fn l17a_f18_oob_insert_restores_pending_deleted_selection() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(vault.join("f18.md"), "alpha beta gamma").unwrap();
        let core = hortus_ffi::WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let session = core
            .open_document(vault.to_string_lossy().into_owned(), "f18.md".into())
            .unwrap();
        let mut edit = EditState::new("f18.md");
        edit.session_bound = true;
        edit.text = "alpha beta gamma".into();
        edit.user_action_depth = 1;

        assert!(matches!(
            commit_delete_to_session(&mut edit, &session, 6, 10),
            EditCommitOutcome::Committed
        ));
        assert_eq!(session.snapshot().unwrap().text, "alpha  gamma");
        assert!(matches!(
            commit_insert_to_session(&mut edit, &session, 999, "delta"),
            EditCommitOutcome::Rollback { .. }
        ));
        assert!(edit.user_action_failed);
        assert!(edit.pending_deleted_in_action.is_none());
        assert_eq!(edit.text, "alpha beta gamma");
        assert_eq!(session.snapshot().unwrap().text, "alpha beta gamma");
    }
}
