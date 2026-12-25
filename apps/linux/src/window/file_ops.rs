// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 知识库文件树右键菜单、新建、重命名改链、回收站及监听批次防抖处理。

use crate::core::is_note_file_name;
use crate::editor::save_sync::{apply_session_update_to_edit, read_disk_stamp};
use crate::files;
#[cfg(feature = "automation")]
use crate::files::operations::count_dir_files;
use crate::files::operations::{collect_note_relpaths, remap_renamed_prefix, short_error};
use crate::services::VaultRenameEvent;
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DocumentIssue, DocumentPersistence, DocumentSession, DocumentUpdate, TreeBatch};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

type PreparedCloseUpdate = (u64, String, Arc<DocumentSession>, DocumentUpdate);
type FileOpSessionItem = (u64, String, Arc<DocumentSession>, String);
type ApprovedTrashTab = (u64, String, Option<Arc<DocumentSession>>, u64, u64);
type PreparedRenameTabs = (
    Vec<FileOpSessionItem>,
    Vec<(u64, String)>,
    Vec<gtk4::TextView>,
);
type PreparedTrashTabs = (
    Vec<FileOpSessionItem>,
    Vec<ApprovedTrashTab>,
    Vec<gtk4::TextView>,
);

pub(crate) fn path_matches_entry(rel: &str, target: &str, is_dir: bool) -> bool {
    if rel == target {
        return true;
    }
    if is_dir {
        let prefix = format!("{target}/");
        return rel.starts_with(&prefix);
    }
    false
}

impl WindowInner {
    pub fn handle_vault_batches(self: &Rc<Self>, batches: &[TreeBatch]) {
        let mut changed = Vec::new();
        for batch in batches {
            for entry in &batch.upserted {
                if !entry.directory && is_note_file_name(&entry.path) {
                    changed.push(entry.path.clone());
                }
            }
            changed.extend(batch.removed.iter().cloned());
        }
        if changed.is_empty() {
            return;
        }
        {
            let mut st = self.state.borrow_mut();
            if st.files_busy || st.disposing {
                return;
            }
            st.pending_file_changes.extend(changed);
            if st.file_change_source.is_some() {
                return;
            }
        }
        let weak = Rc::downgrade(self);
        let src_id = glib::timeout_add_local_once(Duration::from_millis(120), move || {
            let Some(win) = weak.upgrade() else { return };
            let (paths, busy, disposing) = {
                let mut st = win.state.borrow_mut();
                st.file_change_source = None;
                (
                    std::mem::take(&mut st.pending_file_changes),
                    st.files_busy,
                    st.disposing,
                )
            };
            if busy || disposing {
                return;
            }
            win.process_file_changes(&paths);
        });
        self.state.borrow_mut().file_change_source = Some(src_id);
    }

    pub fn process_file_changes(self: &Rc<Self>, paths: &[String]) {
        let mut seen = HashSet::new();
        let mut any_external = false;
        for path in paths {
            if !seen.insert(path.as_str()) {
                continue;
            }
            let is_open = self.state.borrow().tabs.contains_key(path);
            if is_open {
                if self.maybe_refresh_tab(path) {
                    any_external = true;
                }
            } else {
                any_external = true;
            }
        }
        let (open_paths, vault_root) = {
            let st = self.state.borrow();
            (st.tabs.keys().cloned().collect::<Vec<_>>(), st.vault_root())
        };
        for rel in open_paths {
            if seen.contains(rel.as_str()) {
                continue;
            }
            let missing = vault_root
                .as_deref()
                .is_some_and(|root| !root.is_empty() && !Path::new(root).join(&rel).exists());
            if missing && self.maybe_refresh_tab(&rel) {
                any_external = true;
            }
        }
        if any_external {
            self.refresh_knowledge_after_write();
        }
    }

    pub fn install_tree_context_menu(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.panels()
            .vault_tree
            .set_on_context_menu(move |widget, path, is_dir| {
                if let Some(win) = weak.upgrade() {
                    win.show_tree_context_menu(widget, &path, is_dir);
                }
            });
    }

    pub(crate) fn show_tree_context_menu(
        self: &Rc<Self>,
        anchor: gtk4::Widget,
        path: &str,
        is_dir: bool,
    ) -> gtk4::Popover {
        let popover = gtk4::Popover::new();
        popover.set_has_arrow(true);
        popover.set_parent(&anchor);
        let box_v = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        box_v.set_margin_top(4);
        box_v.set_margin_bottom(4);
        box_v.set_margin_start(4);
        box_v.set_margin_end(4);
        let parent_dir = if is_dir {
            path.to_string()
        } else {
            path.rsplit_once('/')
                .map(|(p, _)| p.to_string())
                .unwrap_or_default()
        };
        let add_item = |label: &str, handler: Box<dyn Fn()>| {
            let btn = gtk4::Button::with_label(label);
            btn.add_css_class("flat");
            if let Some(child) = btn.child().and_downcast::<gtk4::Label>() {
                child.set_xalign(0.0);
            }
            // F-18：改用 WeakRef 断开 Popover <-> Button 强引用环。
            let pop_weak = popover.downgrade();
            btn.connect_clicked(move |_| {
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                handler();
            });
            box_v.append(&btn);
            btn
        };
        if !is_dir && crate::core::is_supported_file_name(path) {
            let weak = Rc::downgrade(self);
            let note = path.to_string();
            let button = add_item(
                crate::i18n::tr(crate::i18n::Key::OpenInNewSplit),
                Box::new(move || {
                    if let Some(win) = weak.upgrade() {
                        win.open_note_in_new_split(&note);
                    }
                }),
            );
            if !self.can_open_note_in_new_split(path) {
                button.set_sensitive(false);
                button.set_tooltip_text(Some(crate::i18n::tr(
                    crate::i18n::Key::SplitWidthUnavailable,
                )));
            }
        }
        let weak = Rc::downgrade(self);
        let pd = parent_dir.clone();
        add_item(
            crate::i18n::tr(crate::i18n::Key::TreeNewNoteHere),
            Box::new(move || {
                if let Some(win) = weak.upgrade() {
                    win.prompt_new_entry_in(&pd, false);
                }
            }),
        );
        let weak = Rc::downgrade(self);
        let pd = parent_dir;
        add_item(
            crate::i18n::tr(crate::i18n::Key::TreeNewFolderHere),
            Box::new(move || {
                if let Some(win) = weak.upgrade() {
                    win.prompt_new_entry_in(&pd, true);
                }
            }),
        );
        let weak = Rc::downgrade(self);
        let p = path.to_string();
        add_item(
            crate::i18n::tr(crate::i18n::Key::TreeRename),
            Box::new(move || {
                if let Some(win) = weak.upgrade() {
                    win.begin_rename(&p, is_dir);
                }
            }),
        );
        let weak = Rc::downgrade(self);
        let p = path.to_string();
        add_item(
            crate::i18n::tr(crate::i18n::Key::TreeMoveToTrash),
            Box::new(move || {
                if let Some(win) = weak.upgrade() {
                    win.prompt_trash(&p, is_dir);
                }
            }),
        );
        let weak = Rc::downgrade(self);
        let p = path.to_string();
        add_item(
            crate::i18n::tr(crate::i18n::Key::TreeRevealInFileManager),
            Box::new(move || {
                if let Some(win) = weak.upgrade() {
                    win.reveal_in_file_manager(&p);
                }
            }),
        );
        popover.set_child(Some(&box_v));
        let pop_weak = popover.downgrade();
        popover.connect_closed(move |_| {
            let pop_weak = pop_weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(pop) = pop_weak.upgrade() {
                    pop.set_child(None::<&gtk4::Widget>);
                    if pop.parent().is_some() {
                        pop.unparent();
                    }
                }
            });
        });
        popover.popup();
        popover
    }

    fn current_parent_dir(&self) -> String {
        if let Some((dir, _)) = self.panels().vault_tree.selected_directory() {
            return dir;
        }
        self.active_tab_path()
            .and_then(|p| p.rsplit_once('/').map(|(parent, _)| parent.to_string()))
            .unwrap_or_default()
    }

    pub fn prompt_new_entry(self: &Rc<Self>, directory: bool) {
        let parent = self.current_parent_dir();
        self.prompt_new_entry_in(&parent, directory);
    }

    fn prompt_new_entry_in(self: &Rc<Self>, parent: &str, directory: bool) {
        let Some(handle) = self.state.borrow().vault_handle() else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastOpenFolderFirst));
            return;
        };
        let weak = Rc::downgrade(self);
        files::dialogs::prompt_new_entry(
            &self.window,
            handle,
            parent.to_string(),
            directory,
            Rc::new(move |res| match res {
                Ok(entry) => {
                    if let Some(win) = weak.upgrade() {
                        win.after_create_entry(entry);
                    }
                }
                Err(err) => {
                    if let Some(win) = weak.upgrade() {
                        win.show_toast(&short_error(
                            crate::i18n::tr(crate::i18n::Key::CreateFailed),
                            &err,
                        ));
                    }
                }
            }),
        );
    }

    pub fn after_create_entry(self: &Rc<Self>, entry: hortus_ffi::TreeEntry) {
        if let Some(handle) = self.state.borrow().vault_handle()
            && !entry.directory
            && is_note_file_name(&entry.path)
        {
            handle.update_search_index(vec![entry.path.clone()], Vec::new());
        }
        if !entry.directory && is_note_file_name(&entry.path) {
            self.open_note_at(&entry.path, None);
        } else {
            self.show_toast(&crate::i18n::fmt1(
                crate::i18n::Key::ToastFolderCreated,
                &entry.name,
            ));
        }
        self.refresh_knowledge_after_write();
    }

    pub fn begin_rename(self: &Rc<Self>, path: &str, is_dir: bool) {
        if self.state.borrow().files_busy {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastFileOpBusy));
            return;
        }
        let Some(handle) = self.state.borrow().vault_handle() else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastOpenFolderFirst));
            return;
        };
        let weak = Rc::downgrade(self);
        let old = path.to_string();
        files::dialogs::prompt_rename(
            &self.window,
            handle,
            old.clone(),
            is_dir,
            None,
            Rc::new(move |new_name, update_links| {
                if let Some(win) = weak.upgrade() {
                    win.perform_rename(&old, &new_name, update_links, is_dir);
                }
            }),
        );
    }

    fn affected_open_tabs(&self, path: &str, is_dir: bool) -> Vec<String> {
        self.state
            .borrow()
            .tabs
            .keys()
            .filter(|open| path_matches_entry(open, path, is_dir))
            .cloned()
            .collect()
    }

    pub fn has_rename_target_conflict(&self, old_path: &str, new_path: &str, is_dir: bool) -> bool {
        let st = self.state.borrow();
        st.tabs.keys().any(|open| {
            !path_matches_entry(open, old_path, is_dir)
                && path_matches_entry(open, new_path, is_dir)
        })
    }

    fn sync_prepared_close_updates(
        self: &Rc<Self>,
        updates: &[PreparedCloseUpdate],
        open_gen: u64,
        vault_root: &str,
    ) {
        for (tab_id, _old_path, session, update) in updates {
            let Some((path_now, edit_state)) = self
                .state
                .borrow()
                .tab_by_identity(*tab_id, open_gen, Some(session))
                .map(|tab| (tab.path.clone(), tab.edit_state.clone()))
            else {
                continue;
            };
            let persisted = update.persistence == DocumentPersistence::Persisted
                && update.issue == DocumentIssue::None
                && !update.dirty;
            {
                let mut edit = edit_state.borrow_mut();
                apply_session_update_to_edit(&mut edit, update);
                if persisted {
                    edit.checkpoint_failures = 0;
                    edit.checkpoint_backoff_ticks = 0;
                    edit.refresh_gen = edit.refresh_gen.wrapping_add(1);
                    edit.last_saved_at = Some(Instant::now());
                }
            }
            if persisted
                && !vault_root.is_empty()
                && let Some(stamp) = read_disk_stamp(vault_root, &path_now)
            {
                let mut edit = edit_state.borrow_mut();
                edit.disk_stamp = Some(stamp);
                edit.last_saved_stamp = Some(stamp);
            }
            if let Some(folder) = &self.folder
                && persisted
            {
                folder.changes_panel.note_saved_or_reverted(&path_now);
            }
            self.update_tab_title(&path_now);
            self.update_tab_notice(&path_now);
        }
    }

    fn unlock_file_op_tabs(&self, tab_ids: &[u64]) {
        if tab_ids.is_empty() {
            return;
        }
        let views: Vec<(gtk4::TextView, bool)> = {
            let st = self.state.borrow();
            st.tabs
                .values()
                .filter(|tab| tab_ids.contains(&tab.tab_id))
                .map(|tab| {
                    let mut edit = tab.edit_state.borrow_mut();
                    edit.file_op_locked = false;
                    (
                        tab.edit_view.clone(),
                        tab.should_edit_view_be_editable(edit.is_edit_locked()),
                    )
                })
                .collect()
        };
        for (view, editable) in views {
            view.set_editable(editable);
        }
    }

    pub(super) fn drain_queued_open_notes(
        self: &Rc<Self>,
        remap: Option<(&str, &str, bool)>,
        drop_trashed: Option<(&str, bool)>,
    ) {
        let queued = {
            let mut st = self.state.borrow_mut();
            if st.disposing || st.close_gate_blocks_new_tabs || !st.frozen_file_op_paths.is_empty()
            {
                return;
            }
            std::mem::take(&mut st.queued_open_notes)
        };
        for (rel, nav_target) in queued {
            if let Some((trashed, is_dir)) = drop_trashed
                && path_matches_entry(&rel, trashed, is_dir)
            {
                continue;
            }
            let target = if let Some((old, new, is_dir)) = remap {
                if path_matches_entry(&rel, old, is_dir) {
                    remap_renamed_prefix(&rel, old, new)
                } else {
                    rel
                }
            } else {
                rel
            };
            self.open_note_target(&target, nav_target);
        }
    }

    pub fn perform_rename(
        self: &Rc<Self>,
        old_path: &str,
        new_name: &str,
        update_links: bool,
        is_dir: bool,
    ) {
        let (services, handle, vault_root, open_gen, busy_or_closing) = {
            let st = self.state.borrow();
            (
                st.services.clone(),
                st.vault_handle(),
                st.vault_root(),
                st.vault_open_gen,
                st.disposing
                    || st.files_busy
                    || st.window_close_inflight
                    || st.active_tasks_prompt_inflight,
            )
        };
        if busy_or_closing {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastFileOpBusy));
            return;
        }
        let (Some(services), Some(handle), Some(vault_root)) = (services, handle, vault_root)
        else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastOpenFolderFirst));
            return;
        };
        let trimmed_name = new_name.trim();
        if trimmed_name.is_empty() {
            return;
        }
        let parent = old_path
            .rsplit_once('/')
            .map(|(p, _)| p.to_string())
            .unwrap_or_default();
        let new_path = if parent.is_empty() {
            trimmed_name.to_string()
        } else {
            format!("{parent}/{trimmed_name}")
        };
        if new_path == old_path {
            return;
        }
        if self.has_rename_target_conflict(old_path, &new_path, is_dir)
            || services
                .windows
                .has_rename_target_conflict(&vault_root, old_path, &new_path, is_dir)
        {
            let msg = crate::i18n::tr(crate::i18n::Key::ToastRenameTargetOpen);
            {
                let mut st = self.state.borrow_mut();
                #[cfg(any(test, feature = "automation"))]
                {
                    st.last_file_op = Some(serde_json::json!({
                        "op": "rename",
                        "error": "rename.target_open",
                    }));
                }
                st.last_alert = Some(msg.into());
            }
            self.show_toast(msg);
            return;
        }
        let mut affected = self.affected_open_tabs(old_path, is_dir);
        affected.sort();
        let any_affected_busy = {
            let st = self.state.borrow();
            affected.iter().any(|p| {
                st.tabs.get(p).is_some_and(|tab| {
                    let edit = tab.edit_state.borrow();
                    edit.close_inflight
                        || edit.save_inflight
                        || edit.external_accept_inflight
                        || edit.file_op_locked
                })
            })
        };
        if any_affected_busy {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastFileOpBusy));
            return;
        }
        self.flush_inline_editors_for_paths(&affected, true);
        let temp_bg = match self.save_temp_for(&vault_root, old_path) {
            Ok(dir) => dir.to_string_lossy().into_owned(),
            Err(err) => {
                self.show_toast(&short_error(
                    crate::i18n::tr(crate::i18n::Key::ErrRenameFailed),
                    &err,
                ));
                return;
            }
        };
        let prepared = (|| -> Result<PreparedRenameTabs, String> {
            let st = self.state.borrow();
            let mut loaded_sessions = Vec::new();
            let mut all_tabs = Vec::new();
            let mut views = Vec::new();
            for p in &affected {
                if let Some(tab) = st.tabs.get(p) {
                    if let Some(session) = tab.session.as_ref() {
                        let temp = self.save_temp_for(&vault_root, p)?;
                        loaded_sessions.push((
                            tab.tab_id,
                            p.clone(),
                            Arc::clone(session),
                            temp.to_string_lossy().into_owned(),
                        ));
                    }
                    all_tabs.push((tab.tab_id, p.clone()));
                    views.push(tab.edit_view.clone());
                }
            }
            Ok((loaded_sessions, all_tabs, views))
        })();
        let (sessions, all_affected_tabs, views_to_lock) = match prepared {
            Ok(data) => data,
            Err(err) => {
                self.show_toast(&short_error(
                    crate::i18n::tr(crate::i18n::Key::ErrRenameFailed),
                    &err,
                ));
                return;
            }
        };
        let frozen_tab_ids: Vec<u64> = all_affected_tabs.iter().map(|(id, _)| *id).collect();
        {
            let mut st = self.state.borrow_mut();
            st.frozen_file_op_paths.push((old_path.to_string(), is_dir));
            st.frozen_file_op_paths.push((new_path.clone(), is_dir));
            for tab in st.tabs.values() {
                if frozen_tab_ids.contains(&tab.tab_id) {
                    let mut edit = tab.edit_state.borrow_mut();
                    if let Some(src) = edit.autosave_source.take() {
                        src.remove();
                    }
                    edit.autosave_gen = edit.autosave_gen.wrapping_add(1);
                    edit.file_op_locked = true;
                }
            }
        }
        for view in views_to_lock {
            view.set_editable(false);
        }
        let update_links = update_links && (is_dir || !crate::core::is_plain_text_path(old_path));
        self.set_files_busy(true);
        let weak = Rc::downgrade(self);
        let old_path = old_path.to_string();
        let name_owned = trimmed_name.to_string();
        let core_bg = Arc::clone(&services.core);
        glib::MainContext::default().spawn_local(async move {
            let old_bg = old_path.clone();
            let name_bg = name_owned;
            let root_bg = vault_root.clone();
            let handle_bg = Arc::clone(&handle);
            let result = gio::spawn_blocking(move || {
                let mut saved_updates: Vec<PreparedCloseUpdate> = Vec::new();
                for (tab_id, path, session, temp) in &sessions {
                    let update = session.prepare_close(temp.clone(), true);
                    let persisted = update.persistence == DocumentPersistence::Persisted;
                    saved_updates.push((*tab_id, path.clone(), Arc::clone(session), update));
                    if !persisted {
                        return Err((format!("rename.unsaved:{path}"), saved_updates));
                    }
                }
                let entry = match handle_bg.rename_entry(old_bg.clone(), name_bg) {
                    Ok(e) => e,
                    Err(e) => return Err((e.to_string(), saved_updates)),
                };
                let mut rewrites = 0u64;
                let mut updated_notes = 0usize;
                let mut link_error: Option<String> = None;
                if update_links {
                    let plan = if is_dir {
                        handle_bg.plan_folder_rename_links(old_bg.clone(), entry.path.clone())
                    } else {
                        handle_bg.plan_rename_links(old_bg.clone(), entry.path.clone())
                    };
                    if plan.total_rewrites > 0 || !plan.files.is_empty() {
                        let applied = if is_dir {
                            handle_bg.apply_folder_rename_links_in(
                                old_bg.clone(),
                                entry.path.clone(),
                                Vec::new(),
                                temp_bg,
                            )
                        } else {
                            handle_bg.apply_rename_links_in(
                                old_bg.clone(),
                                entry.path.clone(),
                                Vec::new(),
                                temp_bg,
                            )
                        };
                        match applied {
                            Ok(res) => {
                                rewrites = res.total_rewrites;
                                updated_notes = res.updated.len();
                            }
                            Err(err) => link_error = Some(err.to_string()),
                        }
                    }
                }
                let (added_index, removed_index) = if is_dir {
                    let new_notes = collect_note_relpaths(Path::new(&root_bg), &entry.path);
                    let old_notes: Vec<String> = new_notes
                        .iter()
                        .map(|n| remap_renamed_prefix(n, &entry.path, &old_bg))
                        .collect();
                    (new_notes, old_notes)
                } else {
                    let added = is_note_file_name(&entry.path)
                        .then(|| entry.path.clone())
                        .into_iter()
                        .collect();
                    let removed = is_note_file_name(&old_bg)
                        .then(|| old_bg.clone())
                        .into_iter()
                        .collect();
                    (added, removed)
                };
                handle_bg.update_search_index(added_index, removed_index);
                let _ = core_bg.rename_diagram_state(
                    root_bg,
                    old_bg.clone(),
                    entry.path.clone(),
                    is_dir,
                );
                for (path, session) in sessions.iter().map(|(_, p, s, _)| (p, s)) {
                    let new_rel = remap_renamed_prefix(path, &old_bg, &entry.path);
                    let _ = session.relocate(new_rel);
                }
                let moved: Vec<(String, String)> = all_affected_tabs
                    .iter()
                    .map(|(_, path)| {
                        let new_rel = remap_renamed_prefix(path, &old_bg, &entry.path);
                        (path.clone(), new_rel)
                    })
                    .collect();
                Ok::<_, (String, Vec<PreparedCloseUpdate>)>((
                    entry,
                    rewrites,
                    updated_notes,
                    moved,
                    link_error,
                    saved_updates,
                ))
            })
            .await;
            let Some(win) = weak.upgrade() else { return };
            win.state.borrow_mut().frozen_file_op_paths.clear();
            win.set_files_busy(false);
            if win.state.borrow().disposing || win.state.borrow().vault_open_gen != open_gen {
                win.unlock_file_op_tabs(&frozen_tab_ids);
                return;
            }
            match result {
                Ok(Ok((entry, rewrites, updated_notes, moved, link_error, saved_updates))) => {
                    win.sync_prepared_close_updates(&saved_updates, open_gen, &vault_root);
                    win.unlock_file_op_tabs(&frozen_tab_ids);
                    let moved_tabs = win.apply_renamed_tab_mappings(&moved);
                    #[cfg(any(test, feature = "automation"))]
                    {
                        win.state.borrow_mut().last_file_op = Some(serde_json::json!({
                            "op": "rename",
                            "old": old_path,
                            "new": entry.path,
                            "is_dir": is_dir,
                            "update_links": update_links,
                            "updated_notes": updated_notes,
                            "rewrites": rewrites,
                            "link_error": link_error,
                            "moved_tabs": moved_tabs.iter().map(|(_, new)| new.clone()).collect::<Vec<_>>(),
                        }));
                    }
                    if let Some(ref err) = link_error {
                        win.show_toast(&short_error(
                            crate::i18n::tr(crate::i18n::Key::ErrRenameLinksFailed),
                            err,
                        ));
                    } else if update_links {
                        win.show_toast(&crate::i18n::fmt2(
                            crate::i18n::Key::ToastRenamedWithLinks,
                            updated_notes,
                            rewrites,
                        ));
                    } else {
                        win.show_toast(crate::i18n::tr(crate::i18n::Key::ToastRenamed));
                    }
                    win.refresh_knowledge_after_write();
                    let rename_events = vec![VaultRenameEvent {
                        old_path: old_path.clone(),
                        new_path: entry.path.clone(),
                        is_dir,
                    }];
                    win.notify_sibling_windows_renamed(&rename_events);
                    let mut changed_paths: Vec<String> = moved_tabs
                        .iter()
                        .flat_map(|(old, new)| [old.clone(), new.clone()])
                        .collect();
                    changed_paths.push(old_path.clone());
                    changed_paths.push(entry.path.clone());
                    changed_paths.retain(|p| is_note_file_name(p));
                    if !changed_paths.is_empty() {
                        win.notify_sibling_windows_written(&changed_paths);
                    }
                    win.drain_queued_open_notes(Some((&old_path, &entry.path, is_dir)), None);
                }
                Ok(Err((err, saved_updates))) => {
                    win.sync_prepared_close_updates(&saved_updates, open_gen, &vault_root);
                    win.unlock_file_op_tabs(&frozen_tab_ids);
                    #[cfg(any(test, feature = "automation"))]
                    {
                        win.state.borrow_mut().last_file_op = Some(serde_json::json!({
                            "op": "rename",
                            "error": err,
                        }));
                    }
                    if err.starts_with("rename.unsaved:") {
                        let msg = crate::i18n::tr(crate::i18n::Key::ToastRenameCancelledUnsaved);
                        win.show_toast(msg);
                        win.state.borrow_mut().last_alert = Some(msg.into());
                    } else {
                        win.show_toast(&short_error(
                            crate::i18n::tr(crate::i18n::Key::ErrRenameFailed),
                            &err,
                        ));
                    }
                    win.drain_queued_open_notes(None, None);
                }
                Err(_) => {
                    win.unlock_file_op_tabs(&frozen_tab_ids);
                    win.show_toast(crate::i18n::tr(crate::i18n::Key::ErrThread));
                    win.drain_queued_open_notes(None, None);
                }
            }
        });
    }

    fn prompt_trash(self: &Rc<Self>, path: &str, is_dir: bool) {
        if self.state.borrow().files_busy {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastFileOpBusy));
            return;
        }
        let affected = self.affected_open_tabs(path, is_dir);
        self.flush_inline_editors_for_paths(&affected, false);
        let dirty = affected
            .iter()
            .filter(|open| {
                self.state
                    .borrow()
                    .tabs
                    .get(*open)
                    .is_some_and(|tab| tab.edit_state.borrow().dirty)
            })
            .count();
        let weak = Rc::downgrade(self);
        let p = path.to_string();
        files::dialogs::confirm_trash(
            &self.window,
            p.clone(),
            is_dir,
            dirty,
            Rc::new(move || {
                if let Some(win) = weak.upgrade() {
                    win.perform_trash(&p, is_dir);
                }
            }),
        );
    }

    pub fn perform_trash(self: &Rc<Self>, path: &str, is_dir: bool) {
        let (services, handle, vault_root, open_gen, busy_or_closing) = {
            let st = self.state.borrow();
            (
                st.services.clone(),
                st.vault_handle(),
                st.vault_root(),
                st.vault_open_gen,
                st.disposing
                    || st.files_busy
                    || st.window_close_inflight
                    || st.active_tasks_prompt_inflight,
            )
        };
        if busy_or_closing {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastFileOpBusy));
            return;
        }
        let (Some(services), Some(handle), Some(vault_root)) = (services, handle, vault_root)
        else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastOpenFolderFirst));
            return;
        };
        let affected = self.affected_open_tabs(path, is_dir);
        let any_affected_busy = {
            let st = self.state.borrow();
            affected.iter().any(|open| {
                st.tabs.get(open).is_some_and(|tab| {
                    let edit = tab.edit_state.borrow();
                    edit.close_inflight
                        || edit.save_inflight
                        || edit.external_accept_inflight
                        || edit.file_op_locked
                })
            })
        };
        if any_affected_busy {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastFileOpBusy));
            return;
        }
        self.flush_inline_editors_for_paths(&affected, true);
        let prepared = (|| -> Result<PreparedTrashTabs, String> {
            let st = self.state.borrow();
            let mut loaded_sessions = Vec::new();
            let mut approved = Vec::new();
            let mut views = Vec::new();
            for open in &affected {
                if let Some(tab) = st.tabs.get(open) {
                    if let Some(session) = tab.session.as_ref() {
                        let temp = self.save_temp_for(&vault_root, open)?;
                        loaded_sessions.push((
                            tab.tab_id,
                            open.clone(),
                            Arc::clone(session),
                            temp.to_string_lossy().into_owned(),
                        ));
                    }
                    let edit = tab.edit_state.borrow();
                    approved.push((
                        tab.tab_id,
                        open.clone(),
                        tab.session.clone(),
                        edit.edit_seq,
                        edit.revision,
                    ));
                    views.push(tab.edit_view.clone());
                }
            }
            Ok((loaded_sessions, approved, views))
        })();
        let (sessions, approved_tabs, views_to_lock) = match prepared {
            Ok(data) => data,
            Err(err) => {
                self.show_toast(&short_error(
                    crate::i18n::tr(crate::i18n::Key::ErrTrashFailed),
                    &err,
                ));
                return;
            }
        };
        let frozen_tab_ids: Vec<u64> = approved_tabs.iter().map(|(id, ..)| *id).collect();
        {
            let mut st = self.state.borrow_mut();
            st.frozen_file_op_paths.push((path.to_string(), is_dir));
            for tab in st.tabs.values() {
                if frozen_tab_ids.contains(&tab.tab_id) {
                    let mut edit = tab.edit_state.borrow_mut();
                    if let Some(src) = edit.autosave_source.take() {
                        src.remove();
                    }
                    edit.autosave_gen = edit.autosave_gen.wrapping_add(1);
                    edit.file_op_locked = true;
                }
            }
        }
        for view in views_to_lock {
            view.set_editable(false);
        }
        self.set_files_busy(true);
        let weak = Rc::downgrade(self);
        let path_bg = path.to_string();
        let handle_bg = Arc::clone(&handle);
        let core_bg = Arc::clone(&services.core);
        glib::MainContext::default().spawn_local(async move {
            let handle_job = Arc::clone(&handle_bg);
            let path_job = path_bg.clone();
            let root_job = vault_root.clone();
            let result = gio::spawn_blocking(move || {
                let mut saved_updates: Vec<PreparedCloseUpdate> = Vec::new();
                for (tab_id, open, session, temp) in &sessions {
                    let update = session.prepare_close(temp.clone(), true);
                    let persisted = update.persistence == DocumentPersistence::Persisted;
                    saved_updates.push((*tab_id, open.clone(), Arc::clone(session), update));
                    if !persisted {
                        return Err((format!("trash.unsaved:{open}"), saved_updates));
                    }
                }
                // F40：移入回收站前收集目标路径下全部笔记（含未打开笔记与整目录），删成后一次性清索引。
                let removed_index = if is_dir {
                    collect_note_relpaths(Path::new(&root_job), &path_job)
                } else {
                    is_note_file_name(&path_job)
                        .then(|| path_job.clone())
                        .into_iter()
                        .collect()
                };
                let absolute = match handle_job.resolve_trash_target(path_job) {
                    Ok(a) => a,
                    Err(e) => return Err((e.to_string(), saved_updates)),
                };
                let file = gio::File::for_path(Path::new(&absolute));
                if let Err(e) = file.trash(gio::Cancellable::NONE) {
                    return Err((e.to_string(), saved_updates));
                }
                if !removed_index.is_empty() {
                    handle_job.update_search_index(Vec::new(), removed_index);
                }
                Ok::<_, (String, Vec<PreparedCloseUpdate>)>((absolute, saved_updates))
            })
            .await;
            let Some(win) = weak.upgrade() else { return };
            win.state.borrow_mut().frozen_file_op_paths.clear();
            win.set_files_busy(false);
            if win.state.borrow().disposing || win.state.borrow().vault_open_gen != open_gen {
                win.unlock_file_op_tabs(&frozen_tab_ids);
                return;
            }
            match result {
                Ok(Ok((absolute, saved_updates))) => {
                    win.sync_prepared_close_updates(&saved_updates, open_gen, &vault_root);
                    let mut pages_to_close = Vec::new();
                    let mut closed_paths = Vec::new();
                    let mut keep_missing_paths = Vec::new();
                    {
                        let mut st = win.state.borrow_mut();
                        for (tab_id, _old_path, expected_session, seq_before, rev_before) in
                            &approved_tabs
                        {
                            let Some(tab) =
                                st.tab_by_identity(*tab_id, open_gen, expected_session.as_ref())
                            else {
                                continue;
                            };
                            let edit = tab.edit_state.borrow();
                            let unchanged = edit.edit_seq == *seq_before
                                && edit.revision == *rev_before
                                && !edit.dirty;
                            let persisted_ok = tab
                                .session
                                .as_ref()
                                .is_none_or(|s| s.persistence() != DocumentPersistence::Unsaved);
                            if unchanged && persisted_ok {
                                let p = tab.path.clone();
                                let page = tab.page.clone();
                                drop(edit);
                                st.force_close_tab_ids.insert(*tab_id);
                                closed_paths.push(p);
                                pages_to_close.push(page);
                            } else {
                                keep_missing_paths.push(tab.path.clone());
                            }
                        }
                    }
                    win.unlock_file_op_tabs(&frozen_tab_ids);
                    for page in pages_to_close {
                        win.close_note_page(&page);
                    }
                    for keep_path in keep_missing_paths {
                        win.refresh_document_tab(&keep_path);
                    }
                    let _ = core_bg.remove_diagram_state(vault_root, path_bg.clone(), is_dir);
                    #[cfg(feature = "automation")]
                    {
                        let xdg_data = std::env::var("XDG_DATA_HOME").unwrap_or_default();
                        let trash_dir = Path::new(&xdg_data).join("Trash/files");
                        win.state.borrow_mut().last_file_op = Some(serde_json::json!({
                            "op": "trash",
                            "path": path_bg,
                            "absolute": absolute,
                            "is_dir": is_dir,
                            "trash_dir": trash_dir.to_string_lossy(),
                            "trash_files": count_dir_files(&trash_dir),
                            "closed_tabs": closed_paths,
                        }));
                    }
                    #[cfg(not(feature = "automation"))]
                    let _ = absolute;
                    win.show_toast(crate::i18n::tr(crate::i18n::Key::ToastMovedToTrash));
                    win.refresh_knowledge_after_write();
                    let mut notify_paths = closed_paths;
                    notify_paths.push(path_bg.clone());
                    win.notify_sibling_windows_written(&notify_paths);
                    win.drain_queued_open_notes(None, Some((&path_bg, is_dir)));
                }
                Ok(Err((err, saved_updates))) => {
                    win.sync_prepared_close_updates(&saved_updates, open_gen, &vault_root);
                    win.unlock_file_op_tabs(&frozen_tab_ids);
                    #[cfg(any(test, feature = "automation"))]
                    {
                        win.state.borrow_mut().last_file_op = Some(serde_json::json!({
                            "op": "trash",
                            "error": err,
                        }));
                    }
                    if err.starts_with("trash.unsaved:") {
                        let msg = crate::i18n::tr(crate::i18n::Key::ToastTrashCancelledUnsaved);
                        win.show_toast(msg);
                        win.state.borrow_mut().last_alert = Some(msg.into());
                    } else {
                        win.show_toast(&short_error(
                            crate::i18n::tr(crate::i18n::Key::ErrTrashFailed),
                            &err,
                        ));
                    }
                    win.drain_queued_open_notes(None, None);
                }
                Err(_) => {
                    win.unlock_file_op_tabs(&frozen_tab_ids);
                    win.show_toast(crate::i18n::tr(crate::i18n::Key::ErrThread));
                    win.drain_queued_open_notes(None, None);
                }
            }
        });
    }

    fn reveal_in_file_manager(&self, path: &str) {
        let Some(root) = self.state.borrow().vault_root() else {
            return;
        };
        let target = Path::new(&root).join(path);
        let dir = if target.is_dir() {
            target
        } else {
            target
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(PathBuf::from(root))
        };
        let uri = glib::filename_to_uri(&dir, None)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| format!("file://{}", dir.display()));
        gtk4::UriLauncher::new(&uri).launch(Some(&self.window), gio::Cancellable::NONE, |_| {});
    }

    fn apply_renamed_tab_mappings(
        self: &Rc<Self>,
        moved: &[(String, String)],
    ) -> Vec<(String, String)> {
        let mut moved_tabs = Vec::new();
        let mut conflicts = Vec::new();
        let mut post_updates = Vec::new();
        let font_size = self
            .state
            .borrow()
            .services
            .as_ref()
            .map(|s| s.config.snapshot().font_size)
            .unwrap_or(15.0);
        {
            let mut st = self.state.borrow_mut();
            for (old, new) in moved {
                let Some(old_tab_id) = st.tabs.get(old).map(|tab| tab.tab_id) else {
                    continue;
                };
                if old != new
                    && st
                        .tabs
                        .get(new)
                        .is_some_and(|existing| existing.tab_id != old_tab_id)
                {
                    conflicts.push(new.clone());
                    continue;
                }
                if let Some(mut tab) = st.tabs.remove(old) {
                    let kind = crate::core::file_kind_for_path(new)
                        .unwrap_or(crate::core::FileKind::Markdown);
                    let lang = crate::core::syntax_language_for_path(new);
                    let is_md = kind == crate::core::FileKind::Markdown;
                    let cleared_source_mode = !is_md && tab.source_mode;
                    if cleared_source_mode {
                        tab.source_mode = false;
                    }
                    tab.path = new.clone();
                    tab.file_kind = kind;
                    tab.syntax_language = lang;
                    *tab.shared_path.borrow_mut() = new.clone();
                    {
                        let mut edit = tab.edit_state.borrow_mut();
                        edit.path = new.clone();
                        edit.file_kind = kind;
                        edit.syntax_language = lang;
                    }
                    let session_to_relocate = tab.session.clone();
                    post_updates.push((
                        new.clone(),
                        kind,
                        is_md,
                        cleared_source_mode,
                        tab.editing,
                        tab.source_mode,
                        tab.page.clone(),
                        tab.edit_view.clone(),
                        tab.completion.clone(),
                        tab.live_preview.clone(),
                        tab.content_stack.clone(),
                        tab.find.clone(),
                        tab.edit_state.clone(),
                        session_to_relocate,
                    ));
                    st.tabs.insert(new.clone(), tab);
                    moved_tabs.push((old.clone(), new.clone()));
                }
            }
        }
        if !conflicts.is_empty() {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastRenameTargetOpen));
        }
        let is_standalone = self.is_standalone();
        let mut cleared_paths = Vec::new();
        for (
            new,
            kind,
            is_md,
            cleared_source_mode,
            editing,
            source_mode,
            page,
            edit_view,
            completion,
            live_preview,
            content_stack,
            find,
            edit_state,
            session_to_relocate,
        ) in post_updates
        {
            if let Some(session) = session_to_relocate {
                let _ = session.relocate(new.clone());
            }
            page.set_tooltip(&new);
            crate::platform::plain_text::sync_edit_view_for_kind(kind, &edit_view, font_size);
            completion.set_enabled(is_md && !is_standalone);
            live_preview.set_enabled(is_md && !source_mode);
            if cleared_source_mode {
                cleared_paths.push(new.clone());
                let locked = edit_state.borrow().is_edit_locked();
                edit_view.set_editable(!locked);
                edit_view.set_cursor_visible(true);
                if !editing {
                    content_stack.set_visible_child_name("reading");
                    if find.is_open() || find.has_targets() {
                        find.unbind_and_clear();
                    }
                }
            }
        }
        for (_, new) in &moved_tabs {
            self.update_tab_title(new);
            self.reapply_styles_for_tab(new);
            self.refresh_document_tab(new);
        }
        for cleared in &cleared_paths {
            self.refresh_reading_tab(cleared, None);
        }
        if !moved_tabs.is_empty() {
            self.sync_source_mode_ui();
            self.sync_active_tab_ui();
        }
        moved_tabs
    }

    pub fn migrate_renamed_tabs(self: &Rc<Self>, events: &[VaultRenameEvent]) {
        let mut to_move = Vec::new();
        let mut seen_old = HashSet::new();
        {
            let mut st = self.state.borrow_mut();
            let open_keys: Vec<String> = st.tabs.keys().cloned().collect();
            for event in events {
                for open in &open_keys {
                    if path_matches_entry(open, &event.old_path, event.is_dir)
                        && seen_old.insert(open.clone())
                    {
                        let new_rel = remap_renamed_prefix(open, &event.old_path, &event.new_path);
                        to_move.push((open.clone(), new_rel));
                    }
                }
                for pending in &mut st.pending_open_notes {
                    if path_matches_entry(pending, &event.old_path, event.is_dir) {
                        *pending = remap_renamed_prefix(pending, &event.old_path, &event.new_path);
                    }
                }
                for (queued, _) in &mut st.queued_open_notes {
                    if path_matches_entry(queued, &event.old_path, event.is_dir) {
                        *queued = remap_renamed_prefix(queued, &event.old_path, &event.new_path);
                    }
                }
                if let Some(ref mut ov) = st.initial_tabs_override {
                    for tab_rel in &mut ov.tabs {
                        if path_matches_entry(tab_rel, &event.old_path, event.is_dir) {
                            *tab_rel =
                                remap_renamed_prefix(tab_rel, &event.old_path, &event.new_path);
                        }
                    }
                    if let Some(ref mut sel) = ov.selected
                        && path_matches_entry(sel, &event.old_path, event.is_dir)
                    {
                        *sel = remap_renamed_prefix(sel, &event.old_path, &event.new_path);
                    }
                    let old_views = std::mem::take(&mut ov.views);
                    for (k, v) in old_views {
                        let nk = if path_matches_entry(&k, &event.old_path, event.is_dir) {
                            remap_renamed_prefix(&k, &event.old_path, &event.new_path)
                        } else {
                            k
                        };
                        ov.views.insert(nk, v);
                    }
                }
            }
        }
        if to_move.is_empty() {
            return;
        }
        let flush_paths: Vec<String> = to_move.iter().map(|(old, _)| old.clone()).collect();
        self.flush_inline_editors_for_paths(&flush_paths, true);
        let _ = self.apply_renamed_tab_mappings(&to_move);
    }
}
