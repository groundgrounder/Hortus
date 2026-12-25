// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 标签页标题、状态通知条（冲突/缺失/恢复/失败）、原子保存与竞态安全重载。

use crate::editor::save_sync::{
    DiskStamp, NoticeTransition, apply_session_update_to_edit, compute_notice_transition,
    merge_save_update, read_disk_stamp, save_error_detail,
};
use crate::files::operations::{resolve_save_temp, save_temp_for as resolve_save_temp_for};
use crate::knowledge::clear_box;
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DocumentIssue, DocumentPersistence, DocumentSession, DocumentUpdate, SaveChoice};
use libadwaita as adw;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

impl WindowInner {
    pub fn update_tab_title(&self, path: &str) {
        let (page, base, dirty, issue) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(path) else {
                return;
            };
            let edit = tab.edit_state.borrow();
            let base = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(path)
                .to_string();
            (tab.page.clone(), base, edit.dirty, edit.issue)
        };
        let has_issue = matches!(
            issue,
            Some(DocumentIssue::Conflict | DocumentIssue::Missing | DocumentIssue::SaveFailed)
        );
        page.set_title(&base);
        page.set_needs_attention(has_issue);
        if has_issue {
            let icon = gio::ThemedIcon::new("dialog-warning-symbolic");
            page.set_indicator_icon(Some(&icon));
        } else if dirty {
            let icon = gio::ThemedIcon::new("media-record-symbolic");
            page.set_indicator_icon(Some(&icon));
        } else {
            page.set_indicator_icon(None::<&gio::Icon>);
        }
        if self.is_standalone() {
            let mut win_title = base;
            if dirty {
                win_title = format!("● {win_title}");
            }
            if has_issue {
                win_title = format!("{win_title} !");
            }
            self.window_title.set_title(&win_title);
            self.window.set_title(Some(&win_title));
        }
    }

    pub fn update_tab_notice(self: &Rc<Self>, path: &str) {
        self.sync_format_toolbar_for_tab(path, false);
        let (notice, label, actions, transition, edit_state) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(path) else {
                return;
            };
            let edit = tab.edit_state.borrow();
            let transition = compute_notice_transition(
                edit.issue,
                &edit.message,
                &edit.rendered_notice,
                tab.notice.is_visible(),
                tab.notice.reveals_child(),
            );
            (
                tab.notice.clone(),
                tab.notice_label.clone(),
                tab.notice_actions.clone(),
                transition,
                tab.edit_state.clone(),
            )
        };
        let (issue, message) = match transition {
            NoticeTransition::NoChange => return,
            NoticeTransition::Hide => {
                edit_state.borrow_mut().rendered_notice = None;
                clear_box(&actions);
                if let Some(row) = label.parent().and_downcast::<gtk4::Box>() {
                    row.remove_css_class("hortus-notice-error");
                    row.remove_css_class("hortus-notice-warning");
                }
                notice.set_reveal_child(false);
                notice.set_visible(false);
                return;
            }
            NoticeTransition::Render(issue, message) => {
                edit_state.borrow_mut().rendered_notice = Some((issue, message.clone()));
                (issue, message)
            }
        };
        clear_box(&actions);
        let Some(row) = label.parent().and_downcast::<gtk4::Box>() else {
            return;
        };
        row.remove_css_class("hortus-notice-error");
        row.remove_css_class("hortus-notice-warning");
        let add_button = |text: &str, destructive: bool, action: fn(&Rc<Self>, &str)| {
            let btn = gtk4::Button::with_label(text);
            btn.add_css_class("flat");
            btn.add_css_class("caption");
            if destructive {
                btn.add_css_class("destructive-action");
            }
            let weak = Rc::downgrade(self);
            let es = edit_state.clone();
            btn.connect_clicked(move |_| {
                if let Some(win) = weak.upgrade() {
                    let p = es.borrow().path.clone();
                    action(&win, &p);
                }
            });
            actions.append(&btn);
        };
        let display_name = if self.is_standalone() {
            Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(path)
        } else {
            path
        };
        match issue {
            DocumentIssue::Conflict => {
                label.set_text(&crate::i18n::fmt1(
                    crate::i18n::Key::NoticeConflict,
                    display_name,
                ));
                row.add_css_class("hortus-notice-warning");
                add_button(
                    crate::i18n::tr(crate::i18n::Key::BtnKeepMine),
                    false,
                    |w, p| w.request_save(p, SaveChoice::KeepMine, true),
                );
                add_button(
                    crate::i18n::tr(crate::i18n::Key::BtnUseDisk),
                    false,
                    |w, p| w.conflict_use_disk(p),
                );
                add_button(
                    crate::i18n::tr(crate::i18n::Key::BtnConflictCopy),
                    false,
                    |w, p| w.request_save(p, SaveChoice::ConflictCopy, true),
                );
            }
            DocumentIssue::Missing => {
                label.set_text(&crate::i18n::fmt1(
                    crate::i18n::Key::NoticeMissing,
                    display_name,
                ));
                row.add_css_class("hortus-notice-error");
                add_button(
                    crate::i18n::tr(crate::i18n::Key::BtnRecreate),
                    false,
                    |w, p| w.request_save(p, SaveChoice::Recreate, true),
                );
                add_button(
                    crate::i18n::tr(crate::i18n::Key::BtnCloseTab),
                    true,
                    |w, p| w.close_tab_by_path(p),
                );
            }
            DocumentIssue::Recovery => {
                label.set_text(&crate::i18n::fmt1(
                    crate::i18n::Key::NoticeRecovery,
                    display_name,
                ));
                row.add_css_class("hortus-notice-warning");
                add_button(
                    crate::i18n::tr(crate::i18n::Key::BtnRestoreDraft),
                    false,
                    |w, p| w.recover_draft(p, true),
                );
                add_button(
                    crate::i18n::tr(crate::i18n::Key::BtnDiscardDraft),
                    true,
                    |w, p| w.recover_draft(p, false),
                );
            }
            DocumentIssue::SaveFailed => {
                let detail = save_error_detail(&message);
                label.set_text(&crate::i18n::fmt2(
                    crate::i18n::Key::NoticeSaveFailed,
                    display_name,
                    detail,
                ));
                row.add_css_class("hortus-notice-error");
                add_button(
                    crate::i18n::tr(crate::i18n::Key::BtnRetry),
                    false,
                    |w, p| w.request_save(p, SaveChoice::Normal, true),
                );
            }
            DocumentIssue::None => {}
        }
        notice.set_visible(true);
        notice.set_reveal_child(true);
    }

    pub fn save_temp_for(&self, vault_root: &str, rel: &str) -> Result<PathBuf, String> {
        resolve_save_temp_for(&self.state.borrow().temp_dir, vault_root, rel)
    }

    pub fn save_temp_info(&self, vault_root: &str, rel: &str) -> Result<(PathBuf, bool), String> {
        resolve_save_temp(&self.state.borrow().temp_dir, vault_root, rel)
    }

    pub fn request_save(self: &Rc<Self>, path: &str, choice: SaveChoice, announce: bool) {
        if let Some(tab) = self.state.borrow().tabs.get(path) {
            let mut edit = tab.edit_state.borrow_mut();
            if edit.rollback_pending {
                edit.save_after_rollback = Some((choice, announce));
                return;
            }
        }
        let active_inline_blocks = {
            let st = self.state.borrow();
            st.tabs
                .get(path)
                .filter(|t| t.editing && t.live_preview_blocks.is_inline_editing())
                .map(|t| t.live_preview_blocks.clone())
        };
        if let Some(blk) = active_inline_blocks {
            blk.flush_active_inline_editors();
        }
        let (tab_id, vault_open_gen, session, edit_state, vault_root) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(path) else {
                return;
            };
            let Some(session) = tab.session.clone() else {
                return;
            };
            let vault_root = if !tab.vault_root.is_empty() {
                tab.vault_root.clone()
            } else {
                let Some(root) = st.vault_root() else {
                    return;
                };
                root
            };
            (
                tab.tab_id,
                st.vault_open_gen,
                session,
                tab.edit_state.clone(),
                vault_root,
            )
        };
        {
            let mut edit = edit_state.borrow_mut();
            if edit.rollback_pending {
                edit.save_after_rollback = Some((choice, announce));
                return;
            }
        }
        let (save_temp, same_volume) = if session.is_standalone() {
            (PathBuf::new(), true)
        } else {
            match self.save_temp_info(&vault_root, path) {
                Ok(info) => info,
                Err(reason) => {
                    let update = session.failed_save(reason);
                    {
                        let mut edit = edit_state.borrow_mut();
                        apply_session_update_to_edit(&mut edit, &update);
                    }
                    self.update_tab_notice(path);
                    self.update_tab_title(path);
                    return;
                }
            }
        };
        let (saved_text, saved_seq) = {
            let mut edit = edit_state.borrow_mut();
            if edit.save_inflight {
                edit.save_queued = Some((choice, announce));
                return;
            }
            edit.save_inflight = true;
            edit.save_queued = None;
            (edit.text.clone(), edit.edit_seq)
        };
        let weak = Rc::downgrade(self);
        let session_id = Arc::clone(&session);
        let root_bg = vault_root;
        let path_bg = path.to_string();
        glib::MainContext::default().spawn_local(async move {
            let temp = save_temp.to_string_lossy().into_owned();
            let outcome = gio::spawn_blocking(move || {
                let res = session.save(temp, choice);
                let stamp = if matches!(&res, Ok(u) if u.issue == DocumentIssue::None) {
                    read_disk_stamp(&root_bg, &path_bg)
                } else {
                    None
                };
                (res, stamp)
            })
            .await;
            let Some(win) = weak.upgrade() else { return };
            let Some(path_now) = win
                .state
                .borrow()
                .tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                .map(|tab| tab.path.clone())
            else {
                return;
            };
            let (queued, needs_external_recheck) = {
                let mut edit = edit_state.borrow_mut();
                edit.save_inflight = false;
                let recheck = std::mem::take(&mut edit.pending_external_recheck);
                (edit.save_queued.take(), recheck)
            };
            match outcome {
                Ok((Ok(mut update), saved_stamp)) => {
                    if !same_volume
                        && update.issue == DocumentIssue::SaveFailed
                        && update.message == "document.save_failed"
                    {
                        update.message = "note.different_volume".into();
                    }
                    let seq_matches = edit_state.borrow().edit_seq == saved_seq;
                    win.apply_save_update(
                        tab_id,
                        vault_open_gen,
                        &path_now,
                        &session_id,
                        update,
                        saved_text,
                        saved_seq,
                        saved_stamp,
                        announce,
                    );
                    if let Some((q_choice, q_announce)) = queued {
                        win.request_save(&path_now, q_choice, q_announce);
                    } else if !seq_matches {
                        win.request_save(&path_now, SaveChoice::Normal, false);
                    } else if needs_external_recheck {
                        let _ = win.maybe_refresh_tab(&path_now);
                    }
                }
                Ok((Err(err), _)) => {
                    {
                        let mut edit = edit_state.borrow_mut();
                        edit.issue = Some(DocumentIssue::SaveFailed);
                        edit.message = err.to_string();
                    }
                    win.update_tab_notice(&path_now);
                    if let Some((q_choice, q_announce)) = queued {
                        win.request_save(&path_now, q_choice, q_announce);
                    } else if needs_external_recheck {
                        let _ = win.maybe_refresh_tab(&path_now);
                    }
                }
                Err(_) => {
                    {
                        let mut edit = edit_state.borrow_mut();
                        edit.issue = Some(DocumentIssue::SaveFailed);
                        edit.message = "document.save_failed".into();
                    }
                    win.update_tab_notice(&path_now);
                    if let Some((q_choice, q_announce)) = queued {
                        win.request_save(&path_now, q_choice, q_announce);
                    } else if needs_external_recheck {
                        let _ = win.maybe_refresh_tab(&path_now);
                    }
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_save_update(
        self: &Rc<Self>,
        tab_id: u64,
        vault_open_gen: u64,
        path: &str,
        session_id: &Arc<DocumentSession>,
        update: DocumentUpdate,
        saved_text: String,
        saved_seq: u64,
        saved_stamp: Option<DiskStamp>,
        announce: bool,
    ) {
        let Some(edit_state) = self
            .state
            .borrow()
            .tab_by_identity(tab_id, vault_open_gen, Some(session_id))
            .map(|tab| tab.edit_state.clone())
        else {
            return;
        };
        let seq_matches = merge_save_update(
            &mut edit_state.borrow_mut(),
            &update,
            saved_seq,
            saved_stamp,
        );
        let saved_clean = seq_matches && update.issue == DocumentIssue::None && !update.dirty;
        if saved_clean {
            let mut edit = edit_state.borrow_mut();
            edit.checkpoint_failures = 0;
            edit.checkpoint_backoff_ticks = 0;
        }
        if saved_clean && let Some(handle) = self.state.borrow().vault_handle() {
            handle.upsert_note_content(path.to_string(), saved_text);
        }
        if let Some(copy) = update.copy_path.clone() {
            self.show_toast(&crate::i18n::fmt1(
                crate::i18n::Key::ToastConflictCopySaved,
                copy,
            ));
        } else if update.issue == DocumentIssue::SaveFailed
            && update.message == "note.different_volume"
        {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::SaveErrMountRoot));
        } else if announce && saved_clean {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastSaved));
        }
        self.update_tab_title(path);
        self.update_tab_notice(path);
        if saved_clean && !self.is_standalone() {
            if let Some(folder) = &self.folder {
                folder.changes_panel.note_saved_or_reverted(path);
            }
            self.refresh_knowledge_after_write();
            self.notify_sibling_windows_written(&[path.to_string()]);
        }
    }

    pub(super) fn path_for_page(&self, page: &adw::TabPage) -> Option<String> {
        self.state
            .borrow()
            .tabs
            .values()
            .find(|tab| &tab.page == page)
            .map(|tab| tab.path.clone())
    }

    pub fn close_tab_by_path(&self, path: &str) {
        if self.is_standalone() {
            self.window.close();
            return;
        }
        let page = self
            .state
            .borrow()
            .tabs
            .get(path)
            .map(|tab| tab.page.clone());
        if let Some(page) = page {
            self.close_note_page(&page);
        }
    }

    pub fn request_close_tab(self: &Rc<Self>, page: adw::TabPage) {
        self.request_close_tab_inner(page, true);
    }

    fn request_close_tab_inner(self: &Rc<Self>, page: adw::TabPage, allow_retry: bool) {
        let Some(path) = self.path_for_page(&page) else {
            let disposing = self.state.borrow().disposing;
            if disposing {
                self.finish_closing_tab_page(&page, true);
            } else {
                self.finish_closing_tab_page(&page, false);
            }
            return;
        };
        let (force_allowed, gate_busy) = {
            let mut st = self.state.borrow_mut();
            let tab_id = st.tabs.get(&path).map(|t| t.tab_id);
            let by_id = tab_id.is_some_and(|id| st.force_close_tab_ids.remove(&id));
            let by_path = st.force_close.remove(&path);
            let busy = st.window_close_inflight || st.active_tasks_prompt_inflight || st.files_busy;
            (by_id || by_path, busy)
        };
        if force_allowed {
            self.finish_closing_tab_page(&page, true);
            return;
        }
        if gate_busy {
            self.finish_closing_tab_page(&page, false);
            return;
        }
        let active_inline_blocks = {
            let st = self.state.borrow();
            st.tabs
                .get(&path)
                .filter(|t| t.editing && t.live_preview_blocks.is_inline_editing())
                .map(|t| t.live_preview_blocks.clone())
        };
        if let Some(blk) = active_inline_blocks {
            blk.commit_and_close_inline_editors(false);
        }
        let tab_info = {
            let st = self.state.borrow();
            st.tabs.get(&path).map(|tab| {
                let root = if !tab.vault_root.is_empty() {
                    tab.vault_root.clone()
                } else {
                    st.vault_root().unwrap_or_default()
                };
                (
                    tab.tab_id,
                    st.vault_open_gen,
                    tab.session.clone(),
                    tab.edit_state.clone(),
                    tab.edit_view.clone(),
                    root,
                )
            })
        };
        let Some((tab_id, vault_open_gen, session, edit_state, edit_view, tab_vault_root)) =
            tab_info
        else {
            self.finish_closing_tab_page(&page, false);
            return;
        };
        let tab_busy = {
            let edit = edit_state.borrow();
            edit.close_inflight || edit.save_inflight || edit.file_op_locked
        };
        if tab_busy {
            self.finish_closing_tab_page(&page, false);
            return;
        }
        let needs_protection = session
            .as_ref()
            .map(|s| s.persistence() == DocumentPersistence::Unsaved)
            .unwrap_or(false)
            || edit_state.borrow().dirty;
        if !needs_protection {
            self.finish_closing_tab_page(&page, true);
            return;
        }
        let (edit_seq_before, rev_before) = {
            let mut edit = edit_state.borrow_mut();
            if edit.close_inflight || edit.save_inflight || edit.file_op_locked {
                drop(edit);
                self.finish_closing_tab_page(&page, false);
                return;
            }
            edit.close_inflight = true;
            (edit.edit_seq, edit.revision)
        };
        edit_view.set_editable(false);
        let weak = Rc::downgrade(self);
        let page_bg = page;
        let path_bg = path;
        glib::MainContext::default().spawn_local(async move {
            let Some(win) = weak.upgrade() else { return };
            let Some(session) = session else {
                edit_state.borrow_mut().close_inflight = false;
                win.finish_closing_tab_page(&page_bg, true);
                return;
            };
            let session_id = Arc::clone(&session);
            let vault_root = if !tab_vault_root.is_empty() {
                tab_vault_root
            } else {
                win.state.borrow().vault_root().unwrap_or_default()
            };
            let temp = if session.is_standalone() {
                Ok(PathBuf::new())
            } else if vault_root.is_empty() {
                Ok(std::env::temp_dir())
            } else {
                win.save_temp_for(&vault_root, &path_bg)
            };
            let update = match temp {
                Ok(dir) => {
                    let temp = dir.to_string_lossy().into_owned();
                    let fallback = Arc::clone(&session);
                    gio::spawn_blocking(move || session.prepare_close(temp, true))
                        .await
                        .unwrap_or_else(|_| fallback.failed_save("document.save_failed".into()))
                }
                Err(reason) => session.failed_save(reason),
            };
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
                if !win.state.borrow().disposing && win.is_page_in_tab_view(&page_bg) {
                    win.finish_closing_tab_page(&page_bg, false);
                }
                return;
            };
            let seq_changed = {
                let edit = edit_state.borrow();
                edit.edit_seq != edit_seq_before || edit.revision != rev_before
            };
            if seq_changed {
                let locked = {
                    let mut edit = edit_state.borrow_mut();
                    edit.close_inflight = false;
                    edit.is_edit_locked()
                };
                view_now.set_editable(!locked && !readonly_source);
                if allow_retry {
                    win.request_close_tab_inner(page_bg, false);
                } else {
                    edit_state.borrow_mut().close_inflight = true;
                    view_now.set_editable(false);
                    win.ask_unsaved_close(&page_bg, &path_now, tab_id);
                }
                return;
            }
            let can_close = update.persistence != DocumentPersistence::Unsaved
                && session_id.persistence() != DocumentPersistence::Unsaved;
            {
                let mut edit = edit_state.borrow_mut();
                apply_session_update_to_edit(&mut edit, &update);
                if can_close {
                    edit.close_inflight = false;
                }
            }
            if can_close {
                win.finish_closing_tab_page(&page_bg, true);
            } else {
                win.update_tab_title(&path_now);
                win.update_tab_notice(&path_now);
                win.ask_unsaved_close(&page_bg, &path_now, tab_id);
            }
        });
    }

    /// 关闭闸门未关闭窗口时，按 `DocumentSession` 真实持久化态同步 `EditState`、磁盘指纹、标题与通知条。
    pub(super) fn sync_tabs_from_sessions_after_close_gate(self: &Rc<Self>) {
        let targets = {
            let st = self.state.borrow();
            let fallback_root = st.vault_root().unwrap_or_default();
            st.tabs
                .iter()
                .filter_map(|(path, tab)| {
                    let session = tab.session.clone()?;
                    let root = if tab.vault_root.is_empty() {
                        fallback_root.clone()
                    } else {
                        tab.vault_root.clone()
                    };
                    Some((path.clone(), root, session, tab.edit_state.clone()))
                })
                .collect::<Vec<_>>()
        };
        for (path, root, session, edit_state) in targets {
            if edit_state.borrow().save_inflight {
                continue;
            }
            let persisted = match session.initial() {
                Ok(update) => {
                    let clean = update.persistence == DocumentPersistence::Persisted
                        && update.issue == DocumentIssue::None
                        && !update.dirty
                        && update.read_only_reason.is_none();
                    let mut edit = edit_state.borrow_mut();
                    apply_session_update_to_edit(&mut edit, &update);
                    if clean {
                        edit.checkpoint_failures = 0;
                        edit.checkpoint_backoff_ticks = 0;
                        edit.refresh_gen = edit.refresh_gen.wrapping_add(1);
                        edit.last_saved_at = Some(Instant::now());
                    }
                    clean
                }
                Err(_) => {
                    let clean = session.persistence() == DocumentPersistence::Persisted;
                    let mut edit = edit_state.borrow_mut();
                    edit.dirty = !clean;
                    if clean {
                        edit.issue = None;
                        edit.message.clear();
                        edit.refresh_gen = edit.refresh_gen.wrapping_add(1);
                        edit.last_saved_at = Some(Instant::now());
                    }
                    clean
                }
            };
            if persisted
                && (!root.is_empty() || Path::new(&path).is_absolute())
                && let Some(stamp) = read_disk_stamp(&root, &path)
            {
                let mut edit = edit_state.borrow_mut();
                edit.disk_stamp = Some(stamp);
                edit.last_saved_stamp = Some(stamp);
            }
            if let Some(folder) = &self.folder
                && persisted
            {
                folder.changes_panel.note_saved_or_reverted(&path);
            }
            self.update_tab_title(&path);
            self.update_tab_notice(&path);
        }
    }
}
