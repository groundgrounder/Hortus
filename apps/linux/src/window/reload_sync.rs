// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 外部变更原子接受、冲突恢复、草稿恢复与跨页/跨库竞态安全重载。

use crate::core::Utf16Mapper;
use crate::core::model::HeadingItem;
use crate::editor::save_sync::{
    AcceptExternalOutcome, EditReloadAnchor, RefreshDecision, ReloadPayload,
    accept_external_and_fetch_payload, apply_session_update_to_edit, capture_edit_reload_anchor,
    fetch_consistent_reload_payload, merge_refresh_update, read_disk_stamp,
    restore_edit_reload_anchor, use_disk_and_fetch_payload,
};
use crate::files::operations::short_error;
use crate::platform::style::apply_source_styles_diff_timed;
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DocumentIssue, DocumentSession};
use std::rc::Rc;
use std::sync::Arc;

impl WindowInner {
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
                let anchor = capture_edit_reload_anchor(
                    true,
                    tab.reading.as_ref().map(|r| &r.scrolled),
                    tab.editing,
                    &tab.edit_scrolled,
                    &tab.edit_buffer,
                );
                Some((
                    tab.tab_id,
                    st.vault_open_gen,
                    session,
                    tab.edit_state.clone(),
                    tab.edit_view.clone(),
                    root,
                    anchor,
                ))
            })
        };
        let Some((tab_id, vault_open_gen, session, edit_state, edit_view, vault_root, anchor)) =
            info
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
                anchor,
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
            let Some((path_now, view_now)) = win
                .state
                .borrow()
                .tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                .map(|tab| (tab.path.clone(), tab.edit_view.clone()))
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
                        EditReloadAnchor::default(),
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
                    view_now.set_editable(!locked);
                    win.show_toast(&short_error(
                        crate::i18n::tr(crate::i18n::Key::ToastDraftFailed),
                        &err,
                    ));
                }
                Err(_) => {
                    let locked = edit_state.borrow().is_edit_locked();
                    view_now.set_editable(!locked);
                    win.show_toast(crate::i18n::tr(crate::i18n::Key::ErrThread));
                }
            }
        });
    }

    #[allow(dead_code)]
    pub fn reload_tab_from_session(self: &Rc<Self>, path: &str, preserve_scroll: bool) {
        let info = {
            let st = self.state.borrow();
            st.tabs.get(path).and_then(|tab| {
                let session = tab.session.clone()?;
                let root = if !tab.vault_root.is_empty() {
                    tab.vault_root.clone()
                } else {
                    st.vault_root().unwrap_or_default()
                };
                let anchor = capture_edit_reload_anchor(
                    preserve_scroll,
                    tab.reading.as_ref().map(|r| &r.scrolled),
                    tab.editing,
                    &tab.edit_scrolled,
                    &tab.edit_buffer,
                );
                Some((
                    tab.tab_id,
                    st.vault_open_gen,
                    session,
                    tab.edit_state.borrow().edit_seq,
                    anchor,
                    root,
                ))
            })
        };
        let Some((tab_id, vault_open_gen, session, edit_seq_before, anchor, vault_root)) = info
        else {
            return;
        };
        let weak = Rc::downgrade(self);
        let path_bg = path.to_string();
        let session_id = Arc::clone(&session);
        glib::MainContext::default().spawn_local(async move {
            let result = gio::spawn_blocking(move || {
                fetch_consistent_reload_payload(&session, &vault_root, &path_bg)
            })
            .await;
            let (Some(win), Ok(Ok(payload))) = (weak.upgrade(), result) else {
                return;
            };
            let _ = win.apply_reloaded_tab_payload(
                tab_id,
                vault_open_gen,
                &session_id,
                edit_seq_before,
                anchor,
                false,
                payload,
            );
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
        anchor: EditReloadAnchor,
        result: Result<Result<AcceptExternalOutcome, String>, ()>,
        abort_on_inline_draft: bool,
        ok_toast: crate::i18n::Key,
        err_toast: crate::i18n::Key,
    ) {
        let Some((path_now, edit_state, edit_view)) = self
            .state
            .borrow()
            .tab_by_identity(tab_id, vault_open_gen, Some(session_id))
            .map(|tab| {
                (
                    tab.path.clone(),
                    tab.edit_state.clone(),
                    tab.edit_view.clone(),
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
        match result {
            Ok(Ok(AcceptExternalOutcome::Accepted(payload))) => {
                let applied = self.apply_reloaded_tab_payload(
                    tab_id,
                    vault_open_gen,
                    session_id,
                    edit_seq_before,
                    anchor,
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
                edit_view.set_editable(!locked);
                self.update_tab_notice(&path_now);
                self.update_tab_title(&path_now);
            }
            Ok(Err(err)) => {
                let locked = edit_state.borrow().is_edit_locked();
                edit_view.set_editable(!locked);
                self.show_toast(&crate::i18n::fmt1(err_toast, err));
            }
            Err(_) => {
                let locked = edit_state.borrow().is_edit_locked();
                edit_view.set_editable(!locked);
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
        anchor: EditReloadAnchor,
        abort_on_inline_draft: bool,
        payload: ReloadPayload,
    ) -> bool {
        let Some((
            path,
            editing,
            buffer,
            edit_state,
            edit_view,
            edit_scrolled,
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
                    tab.edit_buffer.clone(),
                    tab.edit_state.clone(),
                    tab.edit_view.clone(),
                    tab.edit_scrolled.clone(),
                    tab.find.clone(),
                    tab.live_preview.clone(),
                    tab.live_preview_blocks.clone(),
                )
            })
        else {
            return false;
        };
        if abort_on_inline_draft && editing && live_preview_blocks.is_inline_editing() {
            live_preview_blocks.flush_active_inline_editors();
        }
        if edit_state.borrow().edit_seq != edit_seq_before
            || (abort_on_inline_draft
                && (edit_state.borrow().dirty
                    || (editing && live_preview_blocks.is_inline_editing())))
        {
            let locked = edit_state.borrow().is_edit_locked();
            edit_view.set_editable(!locked);
            return false;
        }
        let ReloadPayload {
            text,
            update,
            styles,
            outline,
            disk_stamp,
        } = payload;
        {
            let mut edit = edit_state.borrow_mut();
            edit.suppress = true;
            edit.text = text.clone();
            edit.last_applied_runs.clear();
            edit.last_saved_stamp = None;
            apply_session_update_to_edit(&mut edit, &update);
            if disk_stamp.is_some() {
                edit.disk_stamp = disk_stamp;
            }
        }
        live_preview_blocks.clear_blocks();
        live_preview.clear_inline_math();
        buffer.set_text(&text);
        let mapper = Utf16Mapper::new(&text);
        let mut applied_runs = Vec::new();
        let _ = apply_source_styles_diff_timed(
            &buffer,
            &mapper,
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
        edit_view.set_editable(!locked);
        restore_edit_reload_anchor(anchor, &edit_state, &edit_scrolled, &buffer);
        find.refresh_highlights();
        let headings: Vec<HeadingItem> = outline
            .headings
            .into_iter()
            .map(HeadingItem::from)
            .collect();
        let is_active = self.active_tab_path().as_deref() == Some(path.as_str());
        if let Some(tab) =
            self.state
                .borrow_mut()
                .tab_by_identity_mut(tab_id, vault_open_gen, Some(session_id))
        {
            tab.text = text;
            tab.headings = headings.clone();
            tab.edit_state.borrow_mut().reading_reloads += 1;
        }
        if is_active {
            self.render_outline(&path, &headings);
        }
        self.refresh_reading_tab(
            &path,
            anchor
                .reading_fraction
                .map(crate::window::reading_layout::ReadingScrollTarget::Fraction),
        );
        if disk_stamp.is_none() {
            self.update_disk_stamp(&path);
        }
        self.update_tab_title(&path);
        self.update_tab_notice(&path);
        true
    }

    pub fn refresh_document_tab(self: &Rc<Self>, path: &str) {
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
            let Some((path_now, edit_view, decision, locked_now)) = ({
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
                        (
                            tab.path.clone(),
                            tab.edit_view.clone(),
                            decision,
                            edit.is_edit_locked(),
                        )
                    })
            }) else {
                return;
            };
            if matches!(decision, RefreshDecision::Apply { .. }) {
                edit_view.set_editable(!locked_now);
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
                                if edit.external_accept_inflight || edit.close_inflight {
                                    return Err(false);
                                }
                                let anchor = capture_edit_reload_anchor(
                                    true,
                                    tab.reading.as_ref().map(|r| &r.scrolled),
                                    tab.editing,
                                    &tab.edit_scrolled,
                                    &tab.edit_buffer,
                                );
                                edit.external_accept_inflight = true;
                                edit.external_accept_gen = edit.external_accept_gen.wrapping_add(1);
                                Ok((
                                    edit.external_accept_gen,
                                    anchor,
                                    tab.edit_view.clone(),
                                    tab.path.clone(),
                                ))
                            })
                    };
                    match accept_prep {
                        Some(Ok((accept_gen, anchor, view_lock, rel_now))) => {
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
                                anchor,
                                accepted.map_err(|_| ()),
                                true,
                                crate::i18n::Key::ToastExternalRefreshed,
                                crate::i18n::Key::ToastRefreshFailed,
                            );
                        }
                        Some(Err(true)) => win.refresh_document_tab(&path_now),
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

    pub fn update_disk_stamp(&self, path: &str) {
        let Some(root) = self.state.borrow().vault_root() else {
            return;
        };
        let stamp = read_disk_stamp(&root, path);
        let st = self.state.borrow();
        if let Some(tab) = st.tabs.get(path) {
            tab.edit_state.borrow_mut().disk_stamp = stamp;
        }
    }
}
