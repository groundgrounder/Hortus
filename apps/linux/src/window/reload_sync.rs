// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 外部变更原子接受、冲突恢复、草稿恢复与跨页/跨库竞态安全重载。

use crate::core::model::HeadingItem;
use crate::editor::save_sync::{
    AcceptExternalOutcome, RefreshDecision, ReloadPayload, accept_external_and_fetch_payload,
    apply_session_update_to_edit, capture_edit_reload_anchor, fetch_consistent_reload_payload,
    merge_refresh_update, read_disk_stamp, restore_edit_reload_selection,
    use_disk_and_fetch_payload,
};
use crate::files::operations::short_error;
use crate::platform::plain_text::{apply_edit_buffer_styles_for_kind, sync_edit_view_for_kind};
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DocumentIssue, DocumentSession};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

impl WindowInner {
    fn tab_ime_composing(tab: &crate::window::state::OpenNoteTab) -> bool {
        let edit = tab.edit_state.borrow();
        tab.live_preview.is_preedit_active()
            || edit.preedit_active
            || tab.live_preview_blocks.is_inline_preedit_active()
    }

    fn spawn_pending_reload_watch(self: &Rc<Self>, path: &str) {
        let weak = Rc::downgrade(self);
        let path_bg = path.to_string();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(win) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let composing = {
                let st = win.state.borrow();
                if st.disposing {
                    return glib::ControlFlow::Break;
                }
                let Some(tab) = st.tabs.get(&path_bg) else {
                    return glib::ControlFlow::Break;
                };
                if !tab.edit_state.borrow().pending_reload_after_preedit {
                    return glib::ControlFlow::Break;
                }
                Self::tab_ime_composing(tab)
            };
            if composing {
                return glib::ControlFlow::Continue;
            }
            let should_refresh = {
                let st = win.state.borrow();
                let Some(tab) = st.tabs.get(&path_bg) else {
                    return glib::ControlFlow::Break;
                };
                let mut edit = tab.edit_state.borrow_mut();
                std::mem::take(&mut edit.pending_reload_after_preedit)
            };
            if should_refresh {
                win.refresh_document_tab(&path_bg);
            }
            glib::ControlFlow::Break
        });
    }
    pub(crate) fn conflict_use_disk(self: &Rc<Self>, path: &str) {
        let info = {
            let st = self.state.borrow();
            st.tabs.get(path).and_then(|tab| {
                let session = tab.session.clone()?;
                let root = if !tab.vault_root.is_empty() {
                    tab.vault_root.clone()
                } else {
                    st.vault_root().unwrap_or_default()
                };
                Some((
                    tab.tab_id,
                    st.vault_open_gen,
                    session,
                    tab.edit_state.clone(),
                    tab.edit_view.clone(),
                    root,
                ))
            })
        };
        let Some((tab_id, vault_open_gen, session, edit_state, edit_view, vault_root)) = info
        else {
            return;
        };
        let (accept_gen, edit_seq_before) = {
            let mut edit = edit_state.borrow_mut();
            if edit.external_accept_inflight || edit.close_inflight {
                return;
            }
            edit.external_accept_inflight = true;
            edit.external_accept_gen = edit.external_accept_gen.wrapping_add(1);
            (edit.external_accept_gen, edit.edit_seq)
        };
        edit_view.set_editable(false);
        let weak = Rc::downgrade(self);
        let path_bg = path.to_string();
        let session_id = Arc::clone(&session);
        glib::MainContext::default().spawn_local(async move {
            let result = gio::spawn_blocking(move || {
                use_disk_and_fetch_payload(&session, &vault_root, &path_bg)
            })
            .await;
            let Some(win) = weak.upgrade() else { return };
            win.finish_external_accept(
                tab_id,
                vault_open_gen,
                &session_id,
                accept_gen,
                edit_seq_before,
                result.map_err(|_| ()),
                false,
                crate::i18n::Key::ToastLoadedDisk,
                crate::i18n::Key::ToastLoadDiskFailed,
            );
        });
    }

    pub fn recover_draft(self: &Rc<Self>, path: &str, restore: bool) {
        let info = {
            let st = self.state.borrow();
            st.tabs.get(path).and_then(|tab| {
                let session = tab.session.clone()?;
                let root = if !tab.vault_root.is_empty() {
                    tab.vault_root.clone()
                } else {
                    st.vault_root().unwrap_or_default()
                };
                Some((
                    tab.tab_id,
                    st.vault_open_gen,
                    session,
                    tab.edit_state.clone(),
                    tab.edit_view.clone(),
                    root,
                ))
            })
        };
        let Some((tab_id, vault_open_gen, session, edit_state, edit_view, vault_root)) = info
        else {
            return;
        };
        let (accept_gen, edit_seq_before) = {
            let mut edit = edit_state.borrow_mut();
            if edit.external_accept_inflight || edit.close_inflight {
                return;
            }
            edit.external_accept_inflight = true;
            edit.external_accept_gen = edit.external_accept_gen.wrapping_add(1);
            (edit.external_accept_gen, edit.edit_seq)
        };
        edit_view.set_editable(false);
        let weak = Rc::downgrade(self);
        let path_bg = path.to_string();
        let session_id = Arc::clone(&session);
        glib::MainContext::default().spawn_local(async move {
            let outcome = gio::spawn_blocking(move || {
                let _ = session.recover(restore).map_err(|e| e.to_string())?;
                fetch_consistent_reload_payload(&session, &vault_root, &path_bg)
            })
            .await;
            let Some(win) = weak.upgrade() else { return };
            let Some((path_now, view_now, readonly_source)) = win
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
            let gen_ok = {
                let mut edit = edit_state.borrow_mut();
                if edit.external_accept_gen != accept_gen {
                    false
                } else {
                    edit.external_accept_inflight = false;
                    true
                }
            };
            if !gen_ok {
                return;
            }
            match outcome {
                Ok(Ok(payload)) => {
                    let applied = win.apply_reloaded_tab_payload(
                        tab_id,
                        vault_open_gen,
                        &session_id,
                        edit_seq_before,
                        false,
                        false,
                        payload,
                    );
                    if applied && restore {
                        let should_autosave = {
                            let edit = edit_state.borrow();
                            edit.dirty && edit.read_only_reason.is_none()
                        };
                        if should_autosave {
                            win.schedule_autosave(&path_now);
                        }
                    }
                    win.show_toast(if restore {
                        crate::i18n::tr(crate::i18n::Key::ToastDraftRestored)
                    } else {
                        crate::i18n::tr(crate::i18n::Key::ToastDraftDiscarded)
                    });
                }
                Ok(Err(err)) => {
                    let locked = edit_state.borrow().is_edit_locked();
                    view_now.set_editable(!locked && !readonly_source);
                    win.show_toast(&short_error(
                        crate::i18n::tr(crate::i18n::Key::ToastDraftFailed),
                        &err,
                    ));
                }
                Err(_) => {
                    let locked = edit_state.borrow().is_edit_locked();
                    view_now.set_editable(!locked && !readonly_source);
                    win.show_toast(crate::i18n::tr(crate::i18n::Key::ErrThread));
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_external_accept(
        self: &Rc<Self>,
        tab_id: u64,
        vault_open_gen: u64,
        session_id: &Arc<DocumentSession>,
        accept_gen: u64,
        edit_seq_before: u64,
        result: Result<Result<AcceptExternalOutcome, String>, ()>,
        abort_on_inline_draft: bool,
        ok_toast: crate::i18n::Key,
        err_toast: crate::i18n::Key,
    ) {
        let Some((path_now, edit_state, edit_view, readonly_source)) = self
            .state
            .borrow()
            .tab_by_identity(tab_id, vault_open_gen, Some(session_id))
            .map(|tab| {
                (
                    tab.path.clone(),
                    tab.edit_state.clone(),
                    tab.edit_view.clone(),
                    tab.is_readonly_source(),
                )
            })
        else {
            return;
        };
        let gen_ok = {
            let mut edit = edit_state.borrow_mut();
            if edit.external_accept_gen != accept_gen {
                false
            } else {
                edit.external_accept_inflight = false;
                true
            }
        };
        if !gen_ok {
            return;
        }
        if edit_state.borrow().rollback_pending {
            edit_view.set_editable(false);
            return;
        }
        match result {
            Ok(Ok(AcceptExternalOutcome::Accepted(payload))) => {
                let applied = self.apply_reloaded_tab_payload(
                    tab_id,
                    vault_open_gen,
                    session_id,
                    edit_seq_before,
                    true,
                    abort_on_inline_draft,
                    *payload,
                );
                if applied {
                    self.show_toast(crate::i18n::tr(ok_toast));
                } else if abort_on_inline_draft && edit_state.borrow().edit_seq != edit_seq_before {
                    self.refresh_document_tab(&path_now);
                }
            }
            Ok(Ok(AcceptExternalOutcome::Rejected(update))) => {
                let locked = {
                    let mut edit = edit_state.borrow_mut();
                    apply_session_update_to_edit(&mut edit, &update);
                    edit.is_edit_locked()
                };
                edit_view.set_editable(!locked && !readonly_source);
                self.update_tab_notice(&path_now);
                self.update_tab_title(&path_now);
            }
            Ok(Err(err)) => {
                let locked = edit_state.borrow().is_edit_locked();
                edit_view.set_editable(!locked && !readonly_source);
                let localized = crate::i18n::localize_core_error(&err);
                self.show_toast(&crate::i18n::fmt1(err_toast, localized));
            }
            Err(_) => {
                let locked = edit_state.borrow().is_edit_locked();
                edit_view.set_editable(!locked && !readonly_source);
                self.show_toast(crate::i18n::tr(crate::i18n::Key::ErrThread));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_reloaded_tab_payload(
        self: &Rc<Self>,
        tab_id: u64,
        vault_open_gen: u64,
        session_id: &Arc<DocumentSession>,
        edit_seq_before: u64,
        preserve_position: bool,
        abort_on_inline_draft: bool,
        payload: ReloadPayload,
    ) -> bool {
        let Some((
            path,
            editing,
            readonly_source,
            reading,
            mode_anchor,
            buffer,
            edit_state,
            edit_view,
            edit_scrolled,
            edit_host,
            find,
            live_preview,
            live_preview_blocks,
        )) = self
            .state
            .borrow()
            .tab_by_identity(tab_id, vault_open_gen, Some(session_id))
            .map(|tab| {
                (
                    tab.path.clone(),
                    tab.editing,
                    tab.is_readonly_source(),
                    tab.reading.clone(),
                    Rc::clone(&tab.mode_anchor),
                    tab.edit_buffer.clone(),
                    tab.edit_state.clone(),
                    tab.edit_view.clone(),
                    tab.edit_scrolled.clone(),
                    tab.edit_host.clone(),
                    tab.find.clone(),
                    tab.live_preview.clone(),
                    tab.live_preview_blocks.clone(),
                )
            })
        else {
            return false;
        };
        let composing = {
            let edit = edit_state.borrow();
            live_preview.is_preedit_active()
                || edit.preedit_active
                || live_preview_blocks.is_inline_preedit_active()
        };
        if composing {
            let newly_deferred = {
                let mut edit = edit_state.borrow_mut();
                let was = edit.pending_reload_after_preedit;
                edit.pending_reload_after_preedit = true;
                !was
            };
            let locked = edit_state.borrow().is_edit_locked();
            edit_view.set_editable(!locked && !readonly_source);
            if newly_deferred {
                self.spawn_pending_reload_watch(&path);
            }
            return false;
        }
        if abort_on_inline_draft && editing && live_preview_blocks.is_inline_editing() {
            live_preview_blocks.flush_active_inline_editors();
        }
        if edit_state.borrow().edit_seq != edit_seq_before
            || (abort_on_inline_draft
                && (edit_state.borrow().dirty
                    || (editing && live_preview_blocks.is_inline_editing())))
        {
            let locked = edit_state.borrow().is_edit_locked();
            edit_view.set_editable(!locked && !readonly_source);
            return false;
        }
        let ReloadPayload {
            text,
            update,
            styles,
            outline,
            disk_stamp,
        } = payload;
        // Read marks and viewport at apply time. User navigation can change while
        // the document is being accepted on the worker.
        let anchor = if preserve_position {
            capture_edit_reload_anchor(
                reading.as_ref().map(|surface| &surface.scrolled),
                editing || readonly_source,
                &edit_scrolled,
                &edit_view,
                &edit_state.borrow().text,
                &text,
            )
        } else {
            Default::default()
        };
        mode_anchor.cancel();
        let (file_kind, syntax_language) = {
            let actual_kind = crate::core::session_file_kind(session_id);
            let canonical = session_id.canonical_path();
            let actual_lang = crate::core::effective_syntax_language(
                &path,
                session_id.is_standalone(),
                (!canonical.is_empty()).then_some(canonical.as_str()),
                actual_kind,
            );
            (actual_kind, actual_lang)
        };
        let font_size = self
            .state
            .borrow()
            .services
            .as_ref()
            .map(|s| s.config.snapshot().font_size)
            .unwrap_or(15.0);
        {
            let mut edit = edit_state.borrow_mut();
            edit.suppress = true;
            edit.file_kind = file_kind;
            edit.syntax_language = syntax_language;
            edit.set_text(text.clone());
            edit.last_applied_runs.clear();
            edit.last_saved_stamp = None;
            apply_session_update_to_edit(&mut edit, &update);
            if disk_stamp.is_some() {
                edit.disk_stamp = disk_stamp;
            }
        }
        sync_edit_view_for_kind(file_kind, &edit_view, font_size);
        live_preview_blocks.clear_blocks();
        live_preview_blocks.set_current_revision(update.revision);
        live_preview.clear_inline_math();
        buffer.set_text(&text);
        let mut applied_runs = Vec::new();
        let _ = apply_edit_buffer_styles_for_kind(
            file_kind,
            syntax_language,
            &buffer,
            &text,
            &styles.packed_runs,
            &mut applied_runs,
        );
        live_preview.set_runs(&applied_runs);
        let locked = {
            let mut edit = edit_state.borrow_mut();
            edit.last_applied_runs = applied_runs;
            edit.suppress = false;
            edit.is_edit_locked()
        };
        edit_view.set_editable(!locked && !readonly_source);
        restore_edit_reload_selection(anchor, &buffer);
        find.refresh_highlights();
        let headings: Vec<HeadingItem> = outline
            .headings
            .into_iter()
            .map(HeadingItem::from)
            .collect();
        let is_active = self.active_tab_path().as_deref() == Some(path.as_str());
        let post_reload = {
            let mut st = self.state.borrow_mut();
            if session_id.is_standalone()
                && let Some(ref mut ctx) = st.standalone
            {
                let canon = session_id.canonical_path();
                if !canon.is_empty() {
                    ctx.canonical_path = std::path::PathBuf::from(canon);
                }
                let parent = session_id.parent_dir();
                if !parent.is_empty() {
                    ctx.parent_dir = std::path::PathBuf::from(parent);
                }
                ctx.file_kind = file_kind;
                ctx.syntax_language = syntax_language;
            }
            st.tab_by_identity_mut(tab_id, vault_open_gen, Some(session_id))
                .map(|tab| {
                    if session_id.is_standalone() {
                        let parent = session_id.parent_dir();
                        if !parent.is_empty() {
                            tab.vault_root = parent;
                        }
                    }
                    let is_md = file_kind == crate::core::FileKind::Markdown;
                    let cleared_source_mode = !is_md && tab.source_mode;
                    if cleared_source_mode {
                        tab.source_mode = false;
                    }
                    tab.file_kind = file_kind;
                    tab.syntax_language = syntax_language;
                    tab.text = text;
                    tab.headings = headings.clone();
                    tab.edit_state.borrow_mut().reading_reloads += 1;
                    (
                        tab.completion.clone(),
                        tab.live_preview.clone(),
                        tab.content_stack.clone(),
                        tab.edit_view.clone(),
                        tab.find.clone(),
                        tab.editing,
                        tab.source_mode,
                        is_md,
                        cleared_source_mode,
                    )
                })
        };
        if let Some((
            completion,
            live_preview_after,
            content_stack,
            edit_view_after,
            find_after,
            editing_after,
            source_mode_after,
            is_md,
            cleared_source_mode,
        )) = post_reload
        {
            completion.set_enabled(is_md && !self.is_standalone());
            live_preview_after.set_enabled(is_md && !source_mode_after);
            if cleared_source_mode {
                let locked_now = edit_state.borrow().is_edit_locked();
                let readonly_after = !editing_after && source_mode_after;
                edit_view_after.set_editable(!locked_now && !readonly_after);
                edit_view_after.set_cursor_visible(!readonly_after);
                if !editing_after {
                    content_stack.set_visible_child_name("reading");
                    if find_after.is_open() || find_after.has_targets() {
                        find_after.unbind_and_clear();
                    }
                }
            }
        }
        if self.is_standalone() {
            self.sync_standalone_chrome_ui();
        }
        self.sync_source_mode_ui();
        if is_active {
            self.render_outline(&path, &headings);
        }
        self.refresh_reading_tab(
            &path,
            anchor
                .reading_fraction
                .map(crate::window::reading_layout::ReadingScrollTarget::Fraction),
        );
        if let Some((offset, anchor)) = anchor.viewport {
            mode_anchor.follow(
                &edit_view,
                &edit_scrolled,
                &edit_host,
                &live_preview_blocks,
                offset,
                anchor,
                crate::window::mode_anchor::EditAnchorMeasure::CursorTop,
            );
        }
        if disk_stamp.is_none() {
            self.update_disk_stamp(&path);
        }
        self.update_tab_title(&path);
        self.update_tab_notice(&path);
        if let Some(folder) = &self.folder
            && !edit_state.borrow().dirty
        {
            folder.changes_panel.note_saved_or_reverted(&path);
        }
        true
    }

    pub fn refresh_document_tab(self: &Rc<Self>, path: &str) {
        {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(path) else {
                return;
            };
            if Self::tab_ime_composing(tab) {
                let newly_deferred = {
                    let mut edit = tab.edit_state.borrow_mut();
                    let was = edit.pending_reload_after_preedit;
                    edit.pending_reload_after_preedit = true;
                    !was
                };
                drop(st);
                if newly_deferred {
                    self.spawn_pending_reload_watch(path);
                }
                return;
            }
        }
        self.flush_inline_editors_for_paths(&[path.to_string()], false);
        let info = {
            let st = self.state.borrow();
            st.tabs.get(path).and_then(|tab| {
                let session = tab.session.clone()?;
                let mut edit = tab.edit_state.borrow_mut();
                edit.refresh_gen = edit.refresh_gen.wrapping_add(1);
                let root = if !tab.vault_root.is_empty() {
                    tab.vault_root.clone()
                } else {
                    st.vault_root().unwrap_or_default()
                };
                Some((
                    tab.tab_id,
                    st.vault_open_gen,
                    session,
                    edit.dirty,
                    edit.refresh_gen,
                    edit.edit_seq,
                    root,
                ))
            })
        };
        let Some((
            tab_id,
            vault_open_gen,
            session,
            dirty_before,
            refresh_gen,
            edit_seq_before,
            vault_root,
        )) = info
        else {
            return;
        };
        let weak = Rc::downgrade(self);
        let path_bg = path.to_string();
        let session_id = Arc::clone(&session);
        let root_for_accept = vault_root.clone();
        glib::MainContext::default().spawn_local(async move {
            let outcome = gio::spawn_blocking(move || {
                let res = session.refresh();
                let stamp = (!vault_root.is_empty())
                    .then(|| read_disk_stamp(&vault_root, &path_bg))
                    .flatten();
                (res, stamp)
            })
            .await;
            let (Some(win), Ok((Ok(update), current_stamp))) = (weak.upgrade(), outcome) else {
                return;
            };
            let external_text = update.text.clone();
            let revision = update.revision;
            let Some((path_now, edit_view, decision, editable_now)) = ({
                let st = win.state.borrow();
                st.tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                    .map(|tab| {
                        let mut edit = tab.edit_state.borrow_mut();
                        let decision = merge_refresh_update(
                            &mut edit,
                            &update,
                            dirty_before,
                            refresh_gen,
                            edit_seq_before,
                            current_stamp,
                        );
                        let editable_now = tab.should_edit_view_be_editable(edit.is_edit_locked());
                        (
                            tab.path.clone(),
                            tab.edit_view.clone(),
                            decision,
                            editable_now,
                        )
                    })
            }) else {
                return;
            };
            if matches!(decision, RefreshDecision::Apply { .. }) {
                edit_view.set_editable(editable_now);
            }
            let effective_issue = match decision {
                RefreshDecision::Ignore => return,
                RefreshDecision::Reschedule => {
                    win.refresh_document_tab(&path_now);
                    return;
                }
                RefreshDecision::Apply {
                    effective_issue, ..
                } => effective_issue,
            };
            match effective_issue {
                DocumentIssue::Conflict
                | DocumentIssue::Missing
                | DocumentIssue::Recovery
                | DocumentIssue::SaveFailed => {
                    win.update_tab_notice(&path_now);
                    win.update_tab_title(&path_now);
                }
                _ if external_text.is_some() => {
                    win.flush_inline_editors_for_paths(std::slice::from_ref(&path_now), false);
                    let clean_inline = {
                        let st = win.state.borrow();
                        st.tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                            .and_then(|tab| {
                                let edit = tab.edit_state.borrow();
                                (tab.editing
                                    && tab.live_preview_blocks.is_inline_editing()
                                    && edit.edit_seq == edit_seq_before
                                    && !edit.dirty)
                                    .then(|| tab.live_preview_blocks.clone())
                            })
                    };
                    if let Some(blk) = clean_inline {
                        blk.commit_and_close_inline_editors(false);
                    }
                    let mut deferred_watch = false;
                    let accept_prep = {
                        let st = win.state.borrow();
                        st.tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                            .map(|tab| {
                                let mut edit = tab.edit_state.borrow_mut();
                                if edit.edit_seq != edit_seq_before
                                    || edit.dirty
                                    || (tab.editing && tab.live_preview_blocks.is_inline_editing())
                                {
                                    return Err(true);
                                }
                                if tab.live_preview.is_preedit_active()
                                    || edit.preedit_active
                                    || tab.live_preview_blocks.is_inline_preedit_active()
                                {
                                    if !edit.pending_reload_after_preedit {
                                        edit.pending_reload_after_preedit = true;
                                        deferred_watch = true;
                                    }
                                    return Err(false);
                                }
                                if edit.external_accept_inflight || edit.close_inflight {
                                    return Err(false);
                                }
                                edit.external_accept_inflight = true;
                                edit.external_accept_gen = edit.external_accept_gen.wrapping_add(1);
                                Ok((
                                    edit.external_accept_gen,
                                    tab.edit_view.clone(),
                                    tab.path.clone(),
                                ))
                            })
                    };
                    if deferred_watch {
                        win.spawn_pending_reload_watch(&path_now);
                    }
                    match accept_prep {
                        Some(Ok((accept_gen, view_lock, rel_now))) => {
                            view_lock.set_editable(false);
                            let session_bg = Arc::clone(&session_id);
                            let rel_bg = rel_now.clone();
                            let accepted = gio::spawn_blocking(move || {
                                accept_external_and_fetch_payload(
                                    &session_bg,
                                    revision,
                                    &root_for_accept,
                                    &rel_bg,
                                )
                            })
                            .await;
                            let Some(win) = weak.upgrade() else { return };
                            win.finish_external_accept(
                                tab_id,
                                vault_open_gen,
                                &session_id,
                                accept_gen,
                                edit_seq_before,
                                accepted.map_err(|_| ()),
                                true,
                                crate::i18n::Key::ToastExternalRefreshed,
                                crate::i18n::Key::ToastRefreshFailed,
                            );
                        }
                        Some(Err(true)) => win.refresh_document_tab(&path_now),
                        Some(Err(false)) => {}
                        _ => {}
                    }
                }
                _ => {
                    win.update_tab_notice(&path_now);
                    win.update_tab_title(&path_now);
                }
            }
        });
    }

    pub fn maybe_refresh_tab(self: &Rc<Self>, path: &str) -> bool {
        let vault_root = {
            let st = self.state.borrow();
            match st.tabs.get(path) {
                Some(tab) if !tab.vault_root.is_empty() => tab.vault_root.clone(),
                Some(_) => st.vault_root().unwrap_or_default(),
                None => return false,
            }
        };
        let current = (!vault_root.is_empty())
            .then(|| read_disk_stamp(&vault_root, path))
            .flatten();
        self.maybe_refresh_tab_with_stamp(path, current, false)
    }

    pub fn maybe_refresh_tab_with_stamp(
        self: &Rc<Self>,
        path: &str,
        current_stamp: Option<crate::editor::save_sync::DiskStamp>,
        from_poll: bool,
    ) -> bool {
        let should_refresh = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(path) else {
                return false;
            };
            if tab.session.is_none() || !tab.source_loaded {
                return false;
            }
            let mut edit = tab.edit_state.borrow_mut();
            let refresh = crate::editor::save_sync::should_refresh_for_stamp(
                edit.save_inflight,
                edit.last_saved_stamp,
                current_stamp,
            );
            if !refresh {
                if edit.save_inflight {
                    edit.pending_external_recheck = true;
                }
                if current_stamp.is_some() && edit.last_saved_stamp == current_stamp {
                    edit.disk_stamp = current_stamp;
                }
                false
            } else {
                if from_poll {
                    edit.poll_refreshes += 1;
                }
                true
            }
        };
        if should_refresh {
            self.refresh_document_tab(path);
        }
        should_refresh
    }

    pub fn update_disk_stamp(&self, path: &str) {
        let root = {
            let st = self.state.borrow();
            st.tabs
                .get(path)
                .map(|t| t.vault_root.clone())
                .filter(|r| !r.is_empty())
                .or_else(|| st.vault_root())
        };
        let Some(root) = root else {
            return;
        };
        let stamp = read_disk_stamp(&root, path);
        let st = self.state.borrow();
        if let Some(tab) = st.tabs.get(path) {
            tab.edit_state.borrow_mut().disk_stamp = stamp;
        }
    }
}
