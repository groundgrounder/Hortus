// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑缓冲区实时同步、列表续写、节流样式重放、自动保存、检查点与文内动作。

use crate::core::model::HeadingItem;
use crate::core::{
    FileKind, Utf16Mapper, decode_source_styles, normalize_line_endings,
    task_checkbox_char_toggle_at,
};
use crate::editor::save_sync::{finish_checkpoint_attempt, should_run_checkpoint};
use crate::editor::session_controller::{
    EditCommitOutcome, commit_delete_to_session, commit_insert_to_session,
    execute_native_list_return, should_continue_list_on_key,
};
use crate::platform::plain_text::{apply_restyle_if_current, clear_plain_text_syntax_tags};
use crate::platform::source_styles::{
    MASK_CALLOUT_BLOCK, MaskTagSet, apply_mask_tags_cached, apply_source_styles_diff_timed,
};
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DocumentSession, SaveChoice};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) fn selection_lines(buffer: &gtk4::TextBuffer) -> Option<(i32, i32)> {
    let (start, end) = buffer.selection_bounds()?;
    // GTK 的右端点不属于选区，选到下一行行首时仍只计上一行。
    let first = start.line() + 1;
    let last = end.line() + i32::from(end.line_offset() != 0);
    Some((first, last.max(first)))
}

impl WindowInner {
    pub(super) fn active_selection_lines(&self, text: &str) -> Option<(i32, i32)> {
        let path = self.active_tab_path()?;
        let st = self.state.borrow();
        let tab = st.tabs.get(&path)?;
        if tab.editing || tab.source_mode {
            return selection_lines(&tab.edit_buffer);
        }
        // 阅读视图可能省略 Markdown 标记。仅在源码中能唯一定位时显示行号。
        let edit = tab.edit_state.borrow();
        let mut matches = edit.text.match_indices(text);
        let (offset, _) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let first = edit.text[..offset].bytes().filter(|&b| b == b'\n').count() as i32 + 1;
        Some((first, first + (text.lines().count() as i32 - 1).max(0)))
    }

    pub fn bind_edit_sync(self: &Rc<Self>, rel: &str) {
        let (
            tab_id,
            vault_open_gen,
            edit_buffer,
            edit_view,
            edit_state,
            session,
            completion,
            live_preview,
            live_preview_blocks,
            readonly_source,
        ) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(rel) else {
                return;
            };
            (
                tab.tab_id,
                st.vault_open_gen,
                tab.edit_buffer.clone(),
                tab.edit_view.clone(),
                tab.edit_state.clone(),
                tab.session.clone(),
                tab.completion.clone(),
                tab.live_preview.clone(),
                tab.live_preview_blocks.clone(),
                tab.is_readonly_source(),
            )
        };
        let Some(session) = session else {
            return;
        };
        let locked = {
            let mut edit = edit_state.borrow_mut();
            edit.suppress = false;
            edit.is_edit_locked()
        };
        edit_view.set_editable(!locked && !readonly_source);
        edit_view.set_cursor_visible(!readonly_source);
        self.update_tab_notice(rel);

        {
            let weak_win = Rc::downgrade(self);
            let edit_pre = edit_state.clone();
            let comp_pre = completion.clone();
            live_preview.add_preedit_listener(Rc::new(move |active| {
                comp_pre.set_preedit_active(active);
                let (pre_path, restyle, refresh) = {
                    let mut edit = edit_pre.borrow_mut();
                    edit.preedit_active = active;
                    (
                        edit.path.clone(),
                        !active && std::mem::take(&mut edit.pending_restyle_after_preedit),
                        !active && std::mem::take(&mut edit.pending_reload_after_preedit),
                    )
                };
                if let Some(win) = weak_win.upgrade() {
                    win.sync_format_toolbar_for_tab(&pre_path, true);
                }
                if restyle || refresh {
                    let weak_replay = weak_win.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(win) = weak_replay.upgrade() {
                            if restyle {
                                win.reapply_styles_for_tab(&pre_path);
                            }
                            if refresh {
                                win.refresh_document_tab(&pre_path);
                            }
                        }
                    });
                }
            }));
        }
        {
            let edit_begin = edit_state.clone();
            edit_buffer.connect_begin_user_action(move |_| {
                let mut edit = edit_begin.borrow_mut();
                if edit.user_action_depth == 0 {
                    edit.user_action_failed = false;
                    edit.pending_deleted_in_action = None;
                }
                edit.user_action_depth = edit.user_action_depth.saturating_add(1);
            });
            let edit_end = edit_state.clone();
            edit_buffer.connect_end_user_action(move |_| {
                let mut edit = edit_end.borrow_mut();
                edit.user_action_depth = edit.user_action_depth.saturating_sub(1);
                if edit.user_action_depth == 0 {
                    edit.user_action_failed = false;
                    edit.pending_deleted_in_action = None;
                }
            });
        }
        {
            let key = gtk4::EventControllerKey::new();
            key.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak_view = edit_view.downgrade();
            let weak_buf = edit_buffer.downgrade();
            let edit_key = edit_state.clone();
            let completion_key = completion;
            key.connect_key_pressed(move |_, keyval, _, state| {
                let (Some(view), Some(buf)) = (weak_view.upgrade(), weak_buf.upgrade()) else {
                    return glib::Propagation::Proceed;
                };
                if !view.has_focus() {
                    return glib::Propagation::Proceed;
                }
                let preedit_active = edit_key.borrow().preedit_active;
                if !should_continue_list_on_key(
                    keyval,
                    state,
                    preedit_active,
                    completion_key.is_popup_visible(),
                    view.is_editable(),
                ) {
                    return glib::Propagation::Proceed;
                }
                if execute_native_list_return(&view, &buf, &edit_key) {
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            });
            edit_view.add_controller(key);
        }

        {
            let weak = Rc::downgrade(self);
            let live_blocks_ins = live_preview_blocks.clone();
            let edit_state_ins = edit_state.clone();
            let session_ins = Arc::clone(&session);
            let weak_buf = edit_buffer.downgrade();
            let weak_view = edit_view.downgrade();
            edit_buffer.connect_insert_text(move |buf, location, text| {
                if text.is_empty() {
                    return;
                }
                let Some(win) = weak.upgrade() else { return };
                {
                    let edit = edit_state_ins.borrow();
                    if edit.suppress {
                        return;
                    }
                    if edit.rollback_pending {
                        buf.stop_signal_emission_by_name("insert-text");
                        return;
                    }
                }
                if text.contains('\r') {
                    let normalized = normalize_line_endings(text);
                    buf.stop_signal_emission_by_name("insert-text");
                    buf.insert(location, &normalized);
                    return;
                }
                let outcome = {
                    let mut edit = edit_state_ins.borrow_mut();
                    let res =
                        commit_insert_to_session(&mut edit, &session_ins, location.offset(), text);
                    if matches!(res, EditCommitOutcome::Committed) {
                        live_blocks_ins.set_current_revision(edit.revision);
                        schedule_note_edited(&win, &edit_state_ins, &mut edit);
                    }
                    res
                };
                if let EditCommitOutcome::Rollback {
                    expected_seq,
                    rollback_gen,
                    ..
                } = outcome
                {
                    buf.stop_signal_emission_by_name("insert-text");
                    if let Some(view) = weak_view.upgrade() {
                        view.set_editable(false);
                    }
                    schedule_buffer_rollback(
                        &win,
                        tab_id,
                        vault_open_gen,
                        &session_ins,
                        &edit_state_ins,
                        &weak_buf,
                        expected_seq,
                        rollback_gen,
                    );
                }
            });
        }

        {
            let weak = Rc::downgrade(self);
            let live_blocks_del = live_preview_blocks.clone();
            let edit_state_del = edit_state.clone();
            let session_del = Arc::clone(&session);
            let weak_buf = edit_buffer.downgrade();
            let weak_view = edit_view.downgrade();
            edit_buffer.connect_delete_range(move |buf, start, end| {
                {
                    let edit = edit_state_del.borrow();
                    if edit.suppress {
                        return;
                    }
                    if edit.rollback_pending {
                        buf.stop_signal_emission_by_name("delete-range");
                        return;
                    }
                }
                let Some(win) = weak.upgrade() else { return };
                let outcome = {
                    let mut edit = edit_state_del.borrow_mut();
                    let res = commit_delete_to_session(
                        &mut edit,
                        &session_del,
                        start.offset(),
                        end.offset(),
                    );
                    if matches!(res, EditCommitOutcome::Committed) {
                        live_blocks_del.set_current_revision(edit.revision);
                        schedule_note_edited(&win, &edit_state_del, &mut edit);
                    }
                    res
                };
                if let EditCommitOutcome::Rollback {
                    expected_seq,
                    rollback_gen,
                    ..
                } = outcome
                {
                    buf.stop_signal_emission_by_name("delete-range");
                    if let Some(view) = weak_view.upgrade() {
                        view.set_editable(false);
                    }
                    schedule_buffer_rollback(
                        &win,
                        tab_id,
                        vault_open_gen,
                        &session_del,
                        &edit_state_del,
                        &weak_buf,
                        expected_seq,
                        rollback_gen,
                    );
                }
            });
        }

        {
            let edit = edit_state.clone();
            edit_buffer.connect_undo(move |buffer| {
                if edit.borrow().rollback_pending {
                    buffer.stop_signal_emission_by_name("undo");
                }
            });
            let edit = edit_state.clone();
            edit_buffer.connect_redo(move |buffer| {
                if edit.borrow().rollback_pending {
                    buffer.stop_signal_emission_by_name("redo");
                }
            });
        }

        {
            let weak = Rc::downgrade(self);
            let click = gtk4::GestureClick::new();
            click.set_button(1);
            click.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak_view = edit_view.downgrade();
            let edit_state_click = edit_state;
            let live_preview_click = live_preview;
            click.connect_pressed(move |gesture, n_press, x, y| {
                let (Some(win), Some(view_c)) = (weak.upgrade(), weak_view.upgrade()) else {
                    return;
                };
                if n_press == 2 {
                    let mods = gesture.current_event_state();
                    let has_mod = mods.intersects(
                        gtk4::gdk::ModifierType::SHIFT_MASK
                            | gtk4::gdk::ModifierType::CONTROL_MASK
                            | gtk4::gdk::ModifierType::ALT_MASK
                            | gtk4::gdk::ModifierType::SUPER_MASK
                            | gtk4::gdk::ModifierType::META_MASK,
                    );
                    if !has_mod {
                        let path_now = edit_state_click.borrow().path.clone();
                        if win.handle_readonly_source_double_click_at(&path_now, x, y) {
                            gesture.set_state(gtk4::EventSequenceState::Claimed);
                        }
                    }
                    return;
                }
                if n_press != 1 {
                    return;
                }
                if !view_c.is_editable() {
                    return;
                }
                let Some(char_off) = live_preview_click.hit_test_task_checkbox(x, y) else {
                    return;
                };
                let path_now = edit_state_click.borrow().path.clone();
                if win.perform_toggle_task_at(&path_now, char_off) {
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                }
            });
            edit_view.add_controller(click);
        }
    }

    fn note_edited(self: &Rc<Self>, path: &str) {
        if let Some(folder) = &self.folder
            && folder.changes_panel.root().is_mapped()
        {
            folder.changes_panel.note_edited(path);
        }
        self.update_tab_title(path);
        self.schedule_restyle(path);
        crate::editor::live_preview_blocks_sync::schedule_edit_blocks_refresh(self, path, 380);
        self.sync_format_toolbar_for_tab(path, false);
        self.schedule_autosave(path);
    }

    fn schedule_restyle(self: &Rc<Self>, path: &str) {
        let (tab_id, vault_open_gen, session, edit_state, generation) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(path) else {
                return;
            };
            let Some(session) = tab.session.clone() else {
                return;
            };
            let edit_state = tab.edit_state.clone();
            let generation = {
                let mut edit = edit_state.borrow_mut();
                if let Some(id) = edit.restyle_source.take() {
                    id.remove();
                }
                edit.restyle_gen += 1;
                edit.restyle_gen
            };
            (
                tab.tab_id,
                st.vault_open_gen,
                session,
                edit_state,
                generation,
            )
        };
        let since_rev = self
            .tab_style_sync
            .borrow()
            .get(&tab_id)
            .and_then(|(rev, _)| *rev);
        let weak = Rc::downgrade(self);
        let edit_timer = edit_state.clone();
        let session_id = Arc::clone(&session);
        let src_id = glib::timeout_add_local_once(Duration::from_millis(260), move || {
            edit_timer.borrow_mut().restyle_source = None;
            let Some(win) = weak.upgrade() else { return };
            let current = win
                .state
                .borrow()
                .tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                .map(|tab| tab.edit_state.borrow().restyle_gen);
            let Some(cur_gen) = current else {
                return;
            };
            if cur_gen != generation {
                return;
            }
            let cur_since = win
                .tab_style_sync
                .borrow()
                .get(&tab_id)
                .and_then(|(rev, _)| *rev);
            let req_since = cur_since.or(since_rev);
            let session_bg = Arc::clone(&session);
            let session_check = Arc::clone(&session);
            let edit_state_bg = edit_timer.clone();
            let weak_inner = Rc::downgrade(&win);
            glib::MainContext::default().spawn_local(async move {
                let started = Instant::now();
                let result = gio::spawn_blocking(move || {
                    for _ in 0..3 {
                        let (mut styles, mut incremental) = match req_since {
                            Some(since) => (
                                session_bg
                                    .source_styles(since, false)
                                    .map_err(|e| e.to_string())?,
                                true,
                            ),
                            None => (
                                session_bg
                                    .source_styles(u64::MAX, true)
                                    .map_err(|e| e.to_string())?,
                                false,
                            ),
                        };
                        // 若增量改动触及引用/Callout 行，切到全量样式以保持多行 Callout 提升语义一致。
                        if incremental && packed_runs_touch_quote_or_callout(&styles.packed_runs) {
                            styles = session_bg
                                .source_styles(u64::MAX, true)
                                .map_err(|e| e.to_string())?;
                            incremental = false;
                        }
                        let outline = session_bg.outline().map_err(|e| e.to_string())?;
                        if styles.revision == outline.revision {
                            return Ok::<_, String>((styles, outline, incremental));
                        }
                    }
                    Err("restyle.revision_mismatch".into())
                })
                .await;
                let (Some(win), Ok(Ok((styles, outline, incremental)))) =
                    (weak_inner.upgrade(), result)
                else {
                    return;
                };
                let Some((path_now, buffer, live_preview, is_plain_file)) = win
                    .state
                    .borrow()
                    .tab_by_identity(tab_id, vault_open_gen, Some(&session_check))
                    .map(|tab| {
                        (
                            tab.path.clone(),
                            tab.edit_buffer.clone(),
                            tab.live_preview.clone(),
                            tab.file_kind == crate::core::FileKind::PlainText,
                        )
                    })
                else {
                    return;
                };
                let (tab_since, plain_tags_applied) = win
                    .tab_style_sync
                    .borrow()
                    .get(&tab_id)
                    .copied()
                    .unwrap_or((None, is_plain_file));
                if styles.revision != outline.revision {
                    return;
                }
                let use_incremental = incremental && req_since.is_some() && tab_since == req_since;
                let Some((apply_micros, next_plain_tags_applied)) = apply_edit_restyle_optimized(
                    &path_now,
                    &buffer,
                    &live_preview,
                    &edit_state_bg,
                    styles.revision,
                    &styles.packed_runs,
                    use_incremental,
                    plain_tags_applied,
                ) else {
                    return;
                };
                {
                    let mut edit = edit_state_bg.borrow_mut();
                    edit.restyles += 1;
                    edit.last_style_micros = styles
                        .analysis_micros
                        .max(apply_micros)
                        .max(started.elapsed().as_micros() as u64);
                }
                let headings: Vec<HeadingItem> = outline
                    .headings
                    .into_iter()
                    .map(HeadingItem::from)
                    .collect();
                let is_active = win.active_tab_path().as_deref() == Some(path_now.as_str());
                let mut headings_changed = false;
                if let Some(tab) = win.state.borrow_mut().tab_by_identity_mut(
                    tab_id,
                    vault_open_gen,
                    Some(&session_check),
                ) {
                    win.tab_style_sync
                        .borrow_mut()
                        .insert(tab_id, (Some(styles.revision), next_plain_tags_applied));
                    if tab.headings != headings {
                        tab.headings = headings.clone();
                        headings_changed = true;
                    }
                }
                if is_active {
                    if headings_changed {
                        win.render_outline(&path_now, &headings);
                    } else {
                        win.schedule_outline_highlight_sync();
                    }
                }
            });
        });
        edit_state.borrow_mut().restyle_source = Some(src_id);
    }

    pub fn reapply_styles_for_tab(self: &Rc<Self>, path: &str) {
        let (tab_id, vault_open_gen, session, edit_state) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(path) else {
                return;
            };
            (
                tab.tab_id,
                st.vault_open_gen,
                tab.session.clone(),
                tab.edit_state.clone(),
            )
        };
        let Some(session) = session else { return };
        let weak = Rc::downgrade(self);
        let session_id = Arc::clone(&session);
        glib::MainContext::default().spawn_local(async move {
            let styles = gio::spawn_blocking(move || session.source_styles(u64::MAX, true)).await;
            let (Some(win), Ok(Ok(styles))) = (weak.upgrade(), styles) else {
                return;
            };
            let Some((path_now, buffer, live_preview, is_plain_file)) = win
                .state
                .borrow()
                .tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                .map(|t| {
                    (
                        t.path.clone(),
                        t.edit_buffer.clone(),
                        t.live_preview.clone(),
                        t.file_kind == crate::core::FileKind::PlainText,
                    )
                })
            else {
                return;
            };
            let plain_tags_applied = win
                .tab_style_sync
                .borrow()
                .get(&tab_id)
                .map_or(is_plain_file, |(_, applied)| *applied);
            if let Some((_, next_plain_tags_applied)) = apply_edit_restyle_optimized(
                &path_now,
                &buffer,
                &live_preview,
                &edit_state,
                styles.revision,
                &styles.packed_runs,
                false,
                plain_tags_applied,
            ) && win
                .state
                .borrow()
                .tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                .is_some()
            {
                win.tab_style_sync
                    .borrow_mut()
                    .insert(tab_id, (Some(styles.revision), next_plain_tags_applied));
            }
        });
    }

    pub(crate) fn schedule_autosave(self: &Rc<Self>, path: &str) {
        let (tab_id, vault_open_gen, session_id, edit_state, generation) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(path) else {
                return;
            };
            let Some(session) = tab.session.clone() else {
                return;
            };
            let edit_state = tab.edit_state.clone();
            let generation = {
                let mut edit = edit_state.borrow_mut();
                if let Some(id) = edit.autosave_source.take() {
                    id.remove();
                }
                edit.autosave_gen += 1;
                edit.autosave_gen
            };
            (
                tab.tab_id,
                st.vault_open_gen,
                session,
                edit_state,
                generation,
            )
        };
        let weak = Rc::downgrade(self);
        let edit_timer = edit_state.clone();
        let src_id = glib::timeout_add_local_once(Duration::from_millis(1000), move || {
            edit_timer.borrow_mut().autosave_source = None;
            let Some(win) = weak.upgrade() else { return };
            let Some((path_now, current, dirty)) = ({
                let st = win.state.borrow();
                st.tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                    .map(|tab| {
                        let edit = tab.edit_state.borrow();
                        (tab.path.clone(), edit.autosave_gen, edit.dirty)
                    })
            }) else {
                return;
            };
            if current != generation || !dirty {
                return;
            }
            win.request_save(&path_now, SaveChoice::Normal, false);
        });
        edit_state.borrow_mut().autosave_source = Some(src_id);
    }

    pub fn start_checkpoint_timer(self: &Rc<Self>, rel: &str) {
        let Some((tab_id, vault_open_gen, edit_state)) = ({
            let st = self.state.borrow();
            st.tabs
                .get(rel)
                .map(|tab| (tab.tab_id, st.vault_open_gen, tab.edit_state.clone()))
        }) else {
            return;
        };
        let weak = Rc::downgrade(self);
        let src_id = glib::timeout_add_seconds_local(4, move || {
            let Some(win) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let dispatch = {
                let st = win.state.borrow();
                if st.disposing || st.vault_open_gen != vault_open_gen {
                    return glib::ControlFlow::Break;
                }
                let Some(tab) = st.tab_by_identity(tab_id, vault_open_gen, None) else {
                    return glib::ControlFlow::Break;
                };
                let mut edit = tab.edit_state.borrow_mut();
                should_run_checkpoint(&mut edit)
                    .and_then(|seq| tab.session.clone().map(|s| (seq, s)))
            };
            if let Some((attempted_seq, session)) = dispatch {
                let weak_done = Rc::downgrade(&win);
                let session_id = Arc::clone(&session);
                glib::MainContext::default().spawn_local(async move {
                    let ok = gio::spawn_blocking(move || session.checkpoint().is_ok())
                        .await
                        .unwrap_or(false);
                    let Some(win) = weak_done.upgrade() else {
                        return;
                    };
                    if let Some(tab) = win.state.borrow().tab_by_identity(
                        tab_id,
                        vault_open_gen,
                        Some(&session_id),
                    ) {
                        finish_checkpoint_attempt(
                            &mut tab.edit_state.borrow_mut(),
                            attempted_seq,
                            ok,
                        );
                    }
                });
            }
            glib::ControlFlow::Continue
        });
        edit_state.borrow_mut().checkpoint_source = Some(src_id);
    }

    pub fn find_open(&self, replace: bool) {
        if self.focus.is_open() {
            return;
        }
        let Some(path) = self.active_tab_path() else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastNoNoteOpen));
            return;
        };
        let (editing, source_mode, find, edit_view, edit_buffer, reading, active_inline_blocks) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(&path) else {
                return;
            };
            let blk = (tab.editing && tab.live_preview_blocks.is_inline_editing())
                .then(|| tab.live_preview_blocks.clone());
            (
                tab.editing,
                tab.source_mode,
                tab.find.clone(),
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.reading.clone(),
                blk,
            )
        };
        if editing || source_mode {
            if let Some(blk) = active_inline_blocks {
                blk.commit_and_close_inline_editors(false);
            }
            let can_edit = editing && edit_view.is_editable();
            find.bind(&edit_view, &edit_buffer, can_edit);
            find.open(replace && can_edit);
        } else if let Some(surface) = reading {
            find.bind_reading(&surface);
            find.open(false);
        } else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastReadingNotReady));
        }
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn trigger_edit_return(&self, path: &str) -> bool {
        let Some((view, buf, edit_state)) = ({
            let st = self.state.borrow();
            st.tabs.get(path).map(|tab| {
                (
                    tab.edit_view.clone(),
                    tab.edit_buffer.clone(),
                    tab.edit_state.clone(),
                )
            })
        }) else {
            return false;
        };
        execute_native_list_return(&view, &buf, &edit_state)
    }

    pub fn perform_toggle_task(&self) {
        let Some(path) = self.active_tab_path() else {
            return;
        };
        let caret = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(&path) else {
                return;
            };
            tab.edit_buffer
                .iter_at_mark(&tab.edit_buffer.get_insert())
                .offset()
                .max(0) as usize
        };
        let _ = self.perform_toggle_task_at(&path, caret);
    }

    pub fn perform_toggle_task_at(&self, path: &str, caret: usize) -> bool {
        let (is_md, editing, editable, buffer, text) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(path) else {
                return false;
            };
            (
                tab.is_markdown(),
                tab.editing,
                tab.edit_view.is_editable(),
                tab.edit_buffer.clone(),
                tab.edit_state.borrow().text.clone(),
            )
        };
        if !is_md || !editing || !editable {
            return false;
        }
        let Some((start_char, end_char, replacement)) = task_checkbox_char_toggle_at(&text, caret)
        else {
            return false;
        };
        let mut s_it = buffer.iter_at_offset(start_char as i32);
        let mut e_it = buffer.iter_at_offset(end_char as i32);
        buffer.begin_user_action();
        buffer.delete(&mut s_it, &mut e_it);
        buffer.insert(&mut s_it, replacement);
        buffer.end_user_action();
        true
    }

    pub fn perform_align_table(&self) {
        let Some(path) = self.active_tab_path() else {
            return;
        };
        let active_inline_blocks = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(&path) else {
                return;
            };
            if !tab.is_markdown() {
                return;
            }
            (tab.editing && tab.live_preview_blocks.is_inline_editing())
                .then(|| tab.live_preview_blocks.clone())
        };
        if let Some(blk) = active_inline_blocks {
            blk.commit_and_close_inline_editors(true);
        }
        let (editing, buffer, session, text) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(&path) else {
                return;
            };
            (
                tab.editing,
                tab.edit_buffer.clone(),
                tab.session.clone(),
                tab.edit_state.borrow().text.clone(),
            )
        };
        if !editing {
            self.show_toast(crate::i18n::tr(
                crate::i18n::Key::ToastAlignTableRequiresEdit,
            ));
            return;
        }
        let Some(session) = session else { return };
        let caret_char = buffer.iter_at_mark(&buffer.get_insert()).offset().max(0) as usize;
        let mapper = Utf16Mapper::new(&text);
        let caret_u16 = mapper.char_to_utf16(caret_char) as u64;
        let Ok(Some(patch)) = session.align_table(caret_u16) else {
            return;
        };
        let start = mapper.utf16_to_char(patch.start as usize);
        let end = mapper.utf16_to_char((patch.start + patch.length) as usize);
        let mut s_it = buffer.iter_at_offset(start as i32);
        let mut e_it = buffer.iter_at_offset(end as i32);
        buffer.begin_user_action();
        buffer.delete(&mut s_it, &mut e_it);
        buffer.insert(&mut s_it, &patch.replacement);
        buffer.end_user_action();
    }

    /// 将 Agent 回复等 Markdown 正文插入当前活动笔记光标处（若有选区则原子替换选区）：
    /// - 无打开笔记、`.mmd` 图表文件、加载未就绪或只读/锁定态安全拒插并弹提示；
    /// - 阅读态自动切入编辑态，实时预览有活动内嵌编辑器时先提交退出；
    /// - 全部删选+插入包裹于单次 `begin_user_action` / `end_user_action`，确保单次 `Ctrl+Z` 完整撤销。
    pub fn insert_text_at_active_editor_cursor(self: &Rc<Self>, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let Some(path) = self.active_tab_path() else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastNoNoteOpen));
            return false;
        };
        let (is_mmd, source_loaded, locked, editing, readonly_source) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(&path) else {
                self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastNoNoteOpen));
                return false;
            };
            let edit = tab.edit_state.borrow();
            (
                tab.is_mmd(),
                tab.source_loaded,
                edit.is_edit_locked() || !edit.session_bound,
                tab.editing,
                tab.is_readonly_source(),
            )
        };
        if is_mmd {
            self.show_toast(crate::i18n::tr(
                crate::i18n::Key::AgentInsertUnsupportedMmdToast,
            ));
            return false;
        }
        if !source_loaded {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::AgentInsertNotReadyToast));
            return false;
        }
        if locked || readonly_source {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::AgentInsertLockedToast));
            return false;
        }
        if !editing {
            self.switch_edit_mode();
        }
        let (active_inline_blocks, live_preview, edit_view, edit_buffer, still_locked) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(&path) else {
                return false;
            };
            let edit = tab.edit_state.borrow();
            let blk = (tab.editing && tab.live_preview_blocks.is_inline_editing())
                .then(|| tab.live_preview_blocks.clone());
            (
                blk,
                tab.live_preview.clone(),
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                !tab.editing || edit.is_edit_locked() || !tab.edit_view.is_editable(),
            )
        };
        if still_locked {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::AgentInsertLockedToast));
            return false;
        }
        live_preview.reset_preedit();
        if let Some(blk) = active_inline_blocks {
            blk.commit_and_close_inline_editors(true);
        }

        let normalized = normalize_line_endings(text);
        edit_buffer.begin_user_action();
        if let Some((mut sel_start, mut sel_end)) = edit_buffer.selection_bounds() {
            edit_buffer.delete(&mut sel_start, &mut sel_end);
        }
        let mut cursor = edit_buffer.iter_at_mark(&edit_buffer.get_insert());
        edit_buffer.insert(&mut cursor, &normalized);
        edit_buffer.end_user_action();

        edit_view.scroll_mark_onscreen(&edit_buffer.get_insert());
        edit_view.grab_focus();
        self.show_toast(crate::i18n::tr(crate::i18n::Key::AgentInsertSuccessToast));
        true
    }
}

fn schedule_note_edited(
    win: &Rc<WindowInner>,
    edit_state: &Rc<std::cell::RefCell<crate::editor::EditState>>,
    edit: &mut crate::editor::EditState,
) {
    if edit.note_edited_pending {
        return;
    }
    edit.note_edited_pending = true;
    let weak_win = Rc::downgrade(win);
    let edit_idle = Rc::clone(edit_state);
    let src_id = glib::idle_add_local_once(move || {
        let path_now = {
            let mut edit = edit_idle.borrow_mut();
            edit.note_edited_pending = false;
            edit.note_edited_source = None;
            edit.path.clone()
        };
        let Some(win) = weak_win.upgrade() else {
            return;
        };
        if win.state.borrow().disposing {
            return;
        }
        win.note_edited(&path_now);
    });
    edit.note_edited_source = Some(src_id);
}

#[allow(clippy::too_many_arguments)]
fn schedule_buffer_rollback(
    win: &Rc<WindowInner>,
    tab_id: u64,
    vault_open_gen: u64,
    session: &Arc<DocumentSession>,
    edit_state: &Rc<std::cell::RefCell<crate::editor::EditState>>,
    weak_buf: &glib::WeakRef<gtk4::TextBuffer>,
    expected_seq: u64,
    expected_rollback_gen: u64,
) {
    use crate::window::mode_anchor::{capture_source_mode_anchor, launch_source_mode_anchor_sync};

    let Some((cursor, bound, anchor, scroll_gen)) = win
        .state
        .borrow()
        .tab_by_identity(tab_id, vault_open_gen, Some(session))
        .map(|tab| {
            let edit = edit_state.borrow();
            let buffer = &tab.edit_buffer;
            let anchor =
                capture_source_mode_anchor(&tab.edit_view, buffer, &tab.edit_scrolled, &edit.text);
            (
                buffer.cursor_position(),
                buffer.iter_at_mark(&buffer.selection_bound()).offset(),
                anchor,
                tab.edit_scroll_gen,
            )
        })
    else {
        return;
    };
    let weak_win = Rc::downgrade(win);
    let edit_rb = Rc::clone(edit_state);
    let weak_b = weak_buf.clone();
    let session_id = Arc::clone(session);
    glib::idle_add_local_once(move || {
        let (Some(w), Some(buf)) = (weak_win.upgrade(), weak_b.upgrade()) else {
            return;
        };
        let Some((path_now, view, readonly_source)) = w
            .state
            .borrow()
            .tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
            .map(|tab| {
                (
                    tab.path.clone(),
                    tab.edit_view.clone(),
                    tab.is_readonly_source(),
                )
            })
        else {
            return;
        };
        let current_text = buf.text(&buf.start_iter(), &buf.end_iter(), true);
        let replacement = {
            let mut edit = edit_rb.borrow_mut();
            if edit.edit_seq != expected_seq || edit.rollback_gen != expected_rollback_gen {
                return;
            }
            if let Ok(snap) = session_id.snapshot() {
                edit.set_text(snap.text);
                edit.revision = snap.revision;
            }
            // 已拦截的单笔操作没有改动 GTK 缓冲区，保留其原生撤销记录。
            (current_text.as_str() != edit.text).then(|| {
                edit.suppress = true;
                edit.last_applied_runs.clear();
                edit.text.clone()
            })
        };
        if let Some(text) = replacement {
            buf.set_text(&text);
            let max = buf.char_count();
            buf.select_range(
                &buf.iter_at_offset(cursor.clamp(0, max)),
                &buf.iter_at_offset(bound.clamp(0, max)),
            );
            launch_source_mode_anchor_sync(&w, &path_now, anchor.0, anchor.1, scroll_gen, 16);
        }
        let (locked, deferred_save) = {
            let mut edit = edit_rb.borrow_mut();
            edit.suppress = false;
            edit.rollback_pending = false;
            (edit.is_edit_locked(), edit.save_after_rollback.take())
        };
        if w.state
            .borrow()
            .tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
            .is_some()
            && let Some((rev, _)) = w.tab_style_sync.borrow_mut().get_mut(&tab_id)
        {
            *rev = None;
        }
        view.set_editable(!locked && !readonly_source);
        w.reapply_styles_for_tab(&path_now);
        crate::editor::live_preview_blocks_sync::refresh_edit_blocks_now(&w, &path_now);
        w.update_tab_notice(&path_now);
        w.update_tab_title(&path_now);
        if let Some((choice, announce)) = deferred_save {
            w.request_save(&path_now, choice, announce);
        }
    });
}

fn packed_runs_touch_quote_or_callout(packed_runs: &[u8]) -> bool {
    decode_source_styles(packed_runs)
        .into_iter()
        .any(|run| (run.mask & (64 | 4096 | MASK_CALLOUT_BLOCK)) != 0)
}

#[allow(clippy::too_many_arguments)]
fn apply_edit_restyle_optimized(
    path: &str,
    buffer: &gtk4::TextBuffer,
    live_preview: &crate::editor::LivePreviewController,
    edit_state: &Rc<std::cell::RefCell<crate::editor::EditState>>,
    expected_rev: u64,
    packed_runs: &[u8],
    incremental: bool,
    plain_text_tags_applied: bool,
) -> Option<(u64, bool)> {
    let (text, revision, file_kind) = {
        let edit = edit_state.borrow();
        (edit.text.clone(), edit.revision, edit.file_kind)
    };
    if expected_rev != revision {
        return None;
    }
    if file_kind == FileKind::PlainText {
        let micros = apply_restyle_if_current(
            path,
            buffer,
            live_preview,
            edit_state,
            expected_rev,
            packed_runs,
        )?;
        return Some((micros, true));
    }
    if live_preview.is_preedit_active() {
        edit_state.borrow_mut().pending_restyle_after_preedit = true;
        return None;
    }
    live_preview.preserve_viewport();
    if plain_text_tags_applied {
        clear_plain_text_syntax_tags(buffer);
    }
    let started = Instant::now();
    let mut prev_runs = std::mem::take(&mut edit_state.borrow_mut().last_applied_runs);
    if incremental {
        apply_markdown_incremental_runs(buffer, &text, packed_runs, &mut prev_runs);
    } else {
        let mapper = Utf16Mapper::new(&text);
        let _ = apply_source_styles_diff_timed(buffer, &mapper, packed_runs, &mut prev_runs);
    }
    live_preview.set_runs(&prev_runs);
    edit_state.borrow_mut().last_applied_runs = prev_runs;
    Some((started.elapsed().as_micros() as u64, false))
}

fn push_merged(out: &mut Vec<(usize, usize, u32)>, start: usize, end: usize, mask: u32) {
    if end <= start || mask == 0 {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.1 == start
        && last.2 == mask
    {
        last.1 = end;
        return;
    }
    out.push((start, end, mask));
}

fn apply_markdown_incremental_runs(
    buffer: &gtk4::TextBuffer,
    text: &str,
    packed_runs: &[u8],
    prev_runs: &mut Vec<(usize, usize, u32)>,
) {
    let total = buffer.char_count().max(0) as usize;
    if total == 0 {
        prev_runs.clear();
        return;
    }
    let decoded = decode_source_styles(packed_runs);
    if decoded.is_empty() {
        return;
    }
    let mapper = Utf16Mapper::new(text);
    if prev_runs.is_empty() {
        let _ = apply_source_styles_diff_timed(buffer, &mapper, packed_runs, prev_runs);
        return;
    }
    let mut patch_start = total;
    let mut patch_end = 0usize;
    let mut patch_nonzero: Vec<(usize, usize, u32)> = Vec::new();
    for run in decoded {
        let s = mapper.utf16_to_char(run.start_utf16 as usize).min(total);
        let e = mapper
            .utf16_to_char(run.start_utf16.saturating_add(run.length_utf16) as usize)
            .min(total);
        if e <= s {
            continue;
        }
        patch_start = patch_start.min(s);
        patch_end = patch_end.max(e);
        if run.mask != 0 {
            push_merged(&mut patch_nonzero, s, e, run.mask);
        }
    }
    if patch_end <= patch_start {
        return;
    }
    if patch_start == 0 && patch_end >= total {
        let _ = apply_source_styles_diff_timed(buffer, &mapper, packed_runs, prev_runs);
        return;
    }

    let mut spliced = Vec::with_capacity(prev_runs.len() + patch_nonzero.len());
    let mut inserted = false;
    for &(rs, re, rm) in prev_runs.iter() {
        let rs = rs.min(total);
        let re = re.min(total);
        if re <= rs {
            continue;
        }
        if re <= patch_start {
            push_merged(&mut spliced, rs, re, rm);
        } else if rs >= patch_end {
            if !inserted {
                for &(ps, pe, pm) in &patch_nonzero {
                    push_merged(&mut spliced, ps, pe, pm);
                }
                inserted = true;
            }
            push_merged(&mut spliced, rs, re, rm);
        } else {
            if rs < patch_start {
                push_merged(&mut spliced, rs, patch_start, rm);
            }
            if !inserted {
                for &(ps, pe, pm) in &patch_nonzero {
                    push_merged(&mut spliced, ps, pe, pm);
                }
                inserted = true;
            }
            if re > patch_end {
                push_merged(&mut spliced, patch_end, re, rm);
            }
        }
    }
    if !inserted {
        for &(ps, pe, pm) in &patch_nonzero {
            push_merged(&mut spliced, ps, pe, pm);
        }
    }

    let tags = MaskTagSet::new(&buffer.tag_table());
    let p_start_it = buffer.iter_at_offset(patch_start as i32);
    let p_end_it = buffer.iter_at_offset(patch_end as i32);
    tags.remove_all_source_tags(buffer, &p_start_it, &p_end_it);
    let mut cursor = p_start_it;
    let mut cursor_offset = patch_start;
    for (cs, ce, mask) in patch_nonzero {
        if cs < cursor_offset {
            cursor = buffer.iter_at_offset(cs as i32);
        } else if cs > cursor_offset {
            let _ = cursor.forward_chars((cs - cursor_offset) as i32);
        }
        cursor_offset = cs;
        let mut end_iter = cursor;
        let _ = end_iter.forward_chars((ce - cs) as i32);
        apply_mask_tags_cached(buffer, &tags, &cursor, &end_iter, mask);
    }
    if patch_start == 0 {
        crate::platform::typography::sync_first_line_no_top_pad(buffer);
    }
    *prev_runs = spliced;
}
