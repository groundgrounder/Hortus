// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 标签总览治理、标签页右键菜单与走统一未保存闸门的批量关闭逻辑。

use super::center_split::CenterPane;
use crate::editor::{LivePreviewBlocksController, LivePreviewController};
use crate::i18n::{Key, fmt1, tr};
use crate::window::commands::WindowCommand;
use crate::window::shell::WindowInner;
use crate::window::vault_lifecycle::CloseGateAction;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::collections::HashSet;
use std::rc::Rc;

pub(crate) enum BatchCloseScope {
    All,
    Except(glib::WeakRef<adw::TabPage>),
}

pub fn build_tab_context_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    populate_base_tab_context_menu(&menu);
    menu
}

fn populate_base_tab_context_menu(menu: &gio::Menu) {
    menu.append(Some(tr(Key::MenuCloseTab)), Some("win.tab-menu-close"));
    menu.append(
        Some(tr(Key::MenuCloseOtherTabs)),
        Some("win.tab-menu-close-others"),
    );
    menu.append(Some(tr(Key::MenuCloseAllTabs)), Some("win.close-all-tabs"));
}

impl WindowInner {
    pub fn register_tab_overview_actions(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let toggle_overview = gio::SimpleAction::new("toggle-tab-overview", None);
        toggle_overview.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                let next = !win.tab_overview.is_open();
                if win.note_page_count() == 0 {
                    win.sync_tab_actions_enabled();
                    return;
                }
                win.set_tab_overview_open(next);
            }
        });
        self.window.add_action(&toggle_overview);

        let weak = Rc::downgrade(self);
        let close_overview = gio::SimpleAction::new("close-tab-overview", None);
        close_overview.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade()
                && win.tab_overview.is_open()
                && win.note_page_count() > 0
            {
                win.set_tab_overview_open(false);
            }
        });
        self.window.add_action(&close_overview);

        let weak = Rc::downgrade(self);
        let close_tab = gio::SimpleAction::new("close-tab", None);
        close_tab.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                if win.focus.is_open() {
                    return;
                }
                if win.is_standalone() {
                    win.window.close();
                } else if let Some(page) = win.focused_view().selected_page() {
                    win.close_note_page(&page);
                }
            }
        });
        self.window.add_action(&close_tab);

        let weak = Rc::downgrade(self);
        let close_all_tabs = gio::SimpleAction::new("close-all-tabs", None);
        close_all_tabs.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.send_command(WindowCommand::CloseAllTabs);
            }
        });
        self.window.add_action(&close_all_tabs);

        let weak = Rc::downgrade(self);
        let tab_menu_close = gio::SimpleAction::new("tab-menu-close", None);
        tab_menu_close.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade()
                && let Some(page) = win.resolve_tab_menu_target()
            {
                win.close_note_page(&page);
            }
        });
        self.window.add_action(&tab_menu_close);

        let weak = Rc::downgrade(self);
        let tab_menu_close_others = gio::SimpleAction::new("tab-menu-close-others", None);
        tab_menu_close_others.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade()
                && let Some(page) = win.resolve_tab_menu_target()
            {
                win.send_command(WindowCommand::CloseOtherTabs(page));
            }
        });
        self.window.add_action(&tab_menu_close_others);

        let weak = Rc::downgrade(self);
        let split = gio::SimpleAction::new("split-note-right", None);
        split.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade()
                && let Some(page) = win.resolve_tab_menu_target()
                && let Some(pane) = win.pane_of_page(&page)
            {
                win.split_note_page(&page, pane.id);
            }
        });
        self.window.add_action(&split);
        let weak = Rc::downgrade(self);
        let move_tab = gio::SimpleAction::new("move-note-to-split", Some(glib::VariantTy::UINT32));
        move_tab.connect_activate(move |_, parameter| {
            if let Some(win) = weak.upgrade()
                && let Some(page) = win.resolve_tab_menu_target()
                && let Some(index) = parameter.and_then(|parameter| parameter.get::<u32>())
            {
                let pane = win
                    .center_splits
                    .panes
                    .borrow()
                    .get(index as usize)
                    .cloned();
                if let Some(pane) = pane {
                    win.move_note_page(&page, pane.id);
                }
            }
        });
        self.window.add_action(&move_tab);
    }

    pub fn install_tab_overview_and_menus(&self) {
        self.sync_tab_actions_enabled();
    }

    pub(super) fn install_pane_menu(self: &Rc<Self>, pane: &Rc<CenterPane>) {
        let menu = build_tab_context_menu();
        pane.view.set_menu_model(Some(&menu));
        let weak = Rc::downgrade(self);
        pane.view.connect_setup_menu(move |_view, page| {
            if let Some(win) = weak.upgrade() {
                win.handle_tab_setup_menu(page);
                if let Some(page) = page {
                    win.rebuild_tab_context_menu(&menu, page);
                }
            }
        });
        let weak = Rc::downgrade(self);
        pane.view.connect_page_reordered(move |_, _, _| {
            if let Some(win) = weak.upgrade() {
                win.refresh_tab_overview();
                win.persist_window_session();
            }
        });
    }

    fn rebuild_tab_context_menu(&self, menu: &gio::Menu, page: &adw::TabPage) {
        menu.remove_all();
        if self.is_standalone() {
            populate_base_tab_context_menu(menu);
            return;
        }
        let section = gio::Menu::new();
        section.append(Some(tr(Key::SplitRight)), Some("win.split-note-right"));
        if let Some(reason) = self.tab_split_reason(page) {
            section.append(Some(tr(reason)), Some("win.split-note-right"));
        }
        let owner = self.pane_of_page(page).map(|pane| pane.id);
        for (index, pane) in self.center_splits.panes.borrow().iter().enumerate() {
            if owner != Some(pane.id) {
                let item = gio::MenuItem::new(Some(&fmt1(Key::MoveToSplit, index + 1)), None);
                item.set_action_and_target_value(
                    Some("win.move-note-to-split"),
                    Some(&(index as u32).to_variant()),
                );
                section.append_item(&item);
            }
        }
        menu.append_section(None, &section);
        let base = gio::Menu::new();
        populate_base_tab_context_menu(&base);
        menu.append_section(None, &base);
    }

    fn tab_split_reason(&self, page: &adw::TabPage) -> Option<Key> {
        if self
            .pane_of_page(page)
            .is_some_and(|pane| pane.view.n_pages() <= 1)
        {
            Some(Key::SplitOnlyTab)
        } else if self.split_limit_reached() {
            Some(Key::SplitWidthUnavailable)
        } else {
            None
        }
    }

    pub(crate) fn handle_tab_setup_menu(self: &Rc<Self>, page: Option<&adw::TabPage>) {
        if self.state.borrow().disposing {
            return;
        }
        if let Some(target) = page {
            {
                let mut st = self.state.borrow_mut();
                st.tab_menu_gen = st.tab_menu_gen.wrapping_add(1);
                st.tab_menu_target.set(Some(target));
            }
            self.sync_tab_actions_enabled();
            return;
        }
        let clear_gen = {
            let mut st = self.state.borrow_mut();
            st.tab_menu_gen = st.tab_menu_gen.wrapping_add(1);
            st.tab_menu_gen
        };
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(win) = weak.upgrade() else { return };
            let cleared = {
                let st = win.state.borrow();
                if !st.disposing && st.tab_menu_gen == clear_gen {
                    st.tab_menu_target.set(None);
                    true
                } else {
                    false
                }
            };
            if cleared {
                win.sync_tab_actions_enabled();
            }
        });
    }

    pub(super) fn is_page_in_tab_view(&self, page: &adw::TabPage) -> bool {
        self.pane_of_page(page).is_some()
    }

    fn resolve_tab_menu_target(&self) -> Option<adw::TabPage> {
        let page = self.state.borrow().tab_menu_target.upgrade()?;
        self.is_page_in_tab_view(&page).then_some(page)
    }

    pub fn sync_tab_actions_enabled(&self) {
        if self.state.borrow().disposing {
            return;
        }
        if self.is_standalone() {
            self.disable_folder_only_actions_for_standalone();
            return;
        }
        let n_pages = self.note_page_count();
        let overview_open = self.tab_overview.is_open();
        let menu_target = self.resolve_tab_menu_target();
        let has_menu_target = menu_target.is_some();
        self.set_simple_action_enabled(
            "split-note-right",
            menu_target
                .as_ref()
                .is_some_and(|p| self.tab_split_reason(p).is_none()),
        );
        self.set_simple_action_enabled(
            "move-note-to-split",
            has_menu_target && self.center_splits.panes.borrow().len() > 1,
        );

        self.set_simple_action_enabled("toggle-tab-overview", n_pages > 0 || overview_open);
        self.set_simple_action_enabled("close-tab-overview", overview_open);
        self.set_simple_action_enabled("close-tab", n_pages > 0);
        self.set_simple_action_enabled("close-all-tabs", n_pages > 0);
        self.set_simple_action_enabled("tab-menu-close", has_menu_target && n_pages > 0);
        self.set_simple_action_enabled("tab-menu-close-others", has_menu_target && n_pages > 1);
    }

    fn set_simple_action_enabled(&self, name: &str, enabled: bool) {
        if let Some(action) = self
            .window
            .lookup_action(name)
            .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
            && action.is_enabled() != enabled
        {
            action.set_enabled(enabled);
        }
    }

    fn close_tab_overview_immediately(&self) {
        self.tab_overview.root.set_visible(false);
        self.tab_overview.clear();
        self.sync_tab_actions_enabled();
    }

    pub(crate) fn close_tab_overview_before_last_page_close(&self) {
        if self.note_page_count() == 1 {
            self.close_tab_overview_immediately();
        }
    }

    pub(crate) fn close_tab_overview_before_emptying(&self) {
        self.close_tab_overview_immediately();
    }

    pub(crate) fn finish_closing_tab_page(&self, page: &adw::TabPage, confirm: bool) {
        if confirm {
            self.close_tab_overview_before_last_page_close();
        }
        if let Some(pane) = self.pane_of_page(page) {
            pane.view.close_page_finish(page, confirm);
        }
    }

    pub fn handle_tab_closed(self: &Rc<Self>, closed_page: &adw::TabPage) {
        let mut removed = None;
        {
            let mut st = self.state.borrow_mut();
            if let Some(key) = st
                .tabs
                .iter()
                .find(|(_, tab)| &tab.page == closed_page)
                .map(|(k, _)| k.clone())
            {
                removed = st.tabs.remove(&key);
            }
        }
        if let Some(mut tab) = removed {
            self.tab_style_sync.borrow_mut().remove(&tab.tab_id);
            if self.focus.is_open()
                && self.focus.active_note_path().as_deref() == Some(tab.path.as_str())
            {
                self.focus.close();
            }
            tab.edit_state.borrow_mut().cancel_timers();
            tab.mode_anchor.cancel();
            tab.reading_viewport.clear_timers();
            tab.edit_host.clear_timers();
            tab.find.teardown();
            tab.completion.teardown();
            tab.live_preview_blocks.teardown();
            tab.live_preview.teardown();
            tab.format_toolbar_sync.borrow_mut().cancel();
            tab.format_toolbar.teardown();
            if let Some(reading) = tab.reading.take() {
                reading.teardown();
            }
            crate::knowledge::clear_box(&tab.reading_slot);
            if self.state.borrow().tabs.is_empty() {
                self.center_stack.set_visible_child_name("empty");
                self.sync_chrome_slots();
                self.sync_source_mode_ui();
                self.render_outline_empty(tr(Key::NoNoteOpen));
                if !self.is_standalone() {
                    self.panels().backlinks_panel.update(None, true);
                }
            } else {
                self.sync_active_tab_ui();
            }
            self.persist_window_session();
        }
        if self.tab_overview.is_open() {
            self.refresh_tab_overview();
        } else {
            self.tab_overview.clear();
        }
        self.sync_tab_overview_after_tab_closed();
    }

    pub(crate) fn sync_tab_overview_after_tab_closed(&self) {
        self.sync_tab_actions_enabled();
    }

    pub fn request_close_all_tabs(self: &Rc<Self>) {
        self.request_close_tabs_inner(BatchCloseScope::All, true);
    }

    pub fn request_close_other_tabs(self: &Rc<Self>, keep_page: adw::TabPage) {
        if !self.is_page_in_tab_view(&keep_page) || self.note_page_count() <= 1 {
            self.sync_tab_actions_enabled();
            return;
        }
        let weak_keep = glib::WeakRef::new();
        weak_keep.set(Some(&keep_page));
        self.request_close_tabs_inner(BatchCloseScope::Except(weak_keep), true);
    }

    pub(crate) fn retry_close_tabs_gate(self: &Rc<Self>, scope: BatchCloseScope) {
        if let BatchCloseScope::Except(ref weak_keep) = scope
            && weak_keep
                .upgrade()
                .is_none_or(|p| !self.is_page_in_tab_view(&p))
        {
            self.sync_tab_actions_enabled();
            return;
        }
        self.request_close_tabs_inner(scope, false);
    }

    fn request_close_tabs_inner(self: &Rc<Self>, scope: BatchCloseScope, allow_retry: bool) {
        {
            let st = self.state.borrow();
            if st.disposing
                || st.window_close_inflight
                || st.active_tasks_prompt_inflight
                || st.files_busy
            {
                return;
            }
        }
        let keep_page = match &scope {
            BatchCloseScope::All => None,
            BatchCloseScope::Except(weak_keep) => {
                let Some(page) = weak_keep.upgrade() else {
                    return;
                };
                if !self.is_page_in_tab_view(&page) {
                    return;
                }
                Some(page)
            }
        };

        let target_pages_strong: Vec<adw::TabPage> = self
            .note_pages()
            .into_iter()
            .filter(|page| keep_page.as_ref().is_none_or(|keep| keep != page))
            .collect();
        if target_pages_strong.is_empty() {
            self.sync_tab_actions_enabled();
            return;
        }

        let (target_paths, target_tab_ids, any_tab_inflight) = {
            let st = self.state.borrow();
            let mut paths = Vec::new();
            let mut ids = HashSet::new();
            let mut inflight = false;
            for (path, tab) in &st.tabs {
                if keep_page.as_ref().is_some_and(|keep| keep == &tab.page) {
                    continue;
                }
                if target_pages_strong.iter().any(|p| p == &tab.page) {
                    let edit = tab.edit_state.borrow();
                    if edit.close_inflight || edit.save_inflight || edit.file_op_locked {
                        inflight = true;
                    }
                    paths.push(path.clone());
                    ids.insert(tab.tab_id);
                }
            }
            (paths, ids, inflight)
        };
        if any_tab_inflight {
            return;
        }

        self.flush_inline_editors_for_paths(&target_paths, true);

        let (open_gen, target_snapshots) =
            self.collect_close_tab_snapshots_for(|tab| target_tab_ids.contains(&tab.tab_id));
        let (unsaved_jobs, immediate_failed) = self.build_unsaved_close_jobs(&target_snapshots);
        let target_pages: Vec<glib::WeakRef<adw::TabPage>> = target_pages_strong
            .iter()
            .map(|page| {
                let weak = glib::WeakRef::new();
                weak.set(Some(page));
                weak
            })
            .collect();

        if unsaved_jobs.is_empty() && immediate_failed.is_empty() {
            self.finish_close_target_tabs(open_gen, target_pages, false);
            return;
        }

        self.run_close_gate_async(
            open_gen,
            target_snapshots,
            unsaved_jobs,
            immediate_failed,
            allow_retry,
            CloseGateAction::CloseTabs {
                open_gen,
                scope,
                target_pages,
            },
        );
    }

    pub(crate) fn finish_close_target_tabs(
        self: &Rc<Self>,
        open_gen: u64,
        target_pages: Vec<glib::WeakRef<adw::TabPage>>,
        saved_any: bool,
    ) {
        if self.state.borrow().disposing || self.state.borrow().vault_open_gen != open_gen {
            self.unlock_tabs_after_window_close();
            return;
        }
        let pages_to_close: Vec<adw::TabPage> = target_pages
            .into_iter()
            .filter_map(|w| w.upgrade())
            .filter(|p| self.is_page_in_tab_view(p))
            .collect();

        let (saved_upserts, handle) = {
            let mut st = self.state.borrow_mut();
            let mut upserts = Vec::new();
            for page in &pages_to_close {
                if let Some((tab_id, path, text)) = st
                    .tabs
                    .iter()
                    .find(|(_, tab)| &tab.page == page)
                    .map(|(p, tab)| (tab.tab_id, p.clone(), tab.edit_state.borrow().text.clone()))
                {
                    st.force_close_tab_ids.insert(tab_id);
                    if saved_any {
                        upserts.push((path, text));
                    }
                }
            }
            (upserts, st.vault_handle())
        };

        if saved_any && let Some(handle) = handle {
            for (path, text) in saved_upserts {
                handle.upsert_note_content(path, text);
            }
        }

        let will_empty = pages_to_close.len() >= self.note_page_count() as usize;
        if will_empty {
            self.close_tab_overview_before_emptying();
        }

        for page in pages_to_close {
            if self.is_page_in_tab_view(&page) {
                self.close_note_page(&page);
            }
        }

        if self.state.borrow().tabs.is_empty() || self.note_page_count() == 0 {
            self.center_stack.set_visible_child_name("empty");
            self.sync_chrome_slots();
            self.sync_source_mode_ui();
            self.render_outline_empty(tr(Key::NoNoteOpen));
            if !self.is_standalone() {
                self.panels().backlinks_panel.update(None, true);
            }
            self.sync_tab_actions_enabled();
            self.persist_window_session();
        } else {
            self.sync_active_tab_ui();
            self.sync_tab_actions_enabled();
            self.persist_window_session();
        }

        if saved_any {
            self.refresh_knowledge_after_write();
        }
    }

    pub fn active_tab_path(&self) -> Option<String> {
        let id = self.focused_tab_id()?;
        self.state
            .borrow()
            .tabs
            .values()
            .find(|t| t.tab_id == id)
            .map(|t| t.path.clone())
    }

    pub(crate) fn focused_tab_id(&self) -> Option<u64> {
        let page = self.focused_view().selected_page()?;
        self.state
            .borrow()
            .tabs
            .values()
            .find(|tab| tab.page == page)
            .map(|tab| tab.tab_id)
    }

    pub(crate) fn visible_tab_ids(&self) -> HashSet<u64> {
        let pages: HashSet<_> = self
            .center_splits
            .panes
            .borrow()
            .iter()
            .filter_map(|pane| pane.view.selected_page())
            .collect();
        self.state
            .borrow()
            .tabs
            .values()
            .filter(|tab| pages.contains(&tab.page))
            .map(|tab| tab.tab_id)
            .collect()
    }

    pub(super) fn visible_tab_paths(&self) -> HashSet<String> {
        let ids = self.visible_tab_ids();
        self.state
            .borrow()
            .tabs
            .values()
            .filter(|tab| ids.contains(&tab.tab_id))
            .map(|tab| tab.path.clone())
            .collect()
    }

    pub(crate) fn sync_tab_editor_visibility(&self, visible: &HashSet<String>) {
        let ids: HashSet<u64> = self
            .state
            .borrow()
            .tabs
            .values()
            .filter(|tab| visible.contains(&tab.path))
            .map(|tab| tab.tab_id)
            .collect();
        let old = self.center_splits.last_visible_ids.replace(ids.clone());
        let hidden: HashSet<_> = old.difference(&ids).copied().collect();
        let (inactive_blocks, inactive_lps): (
            Vec<LivePreviewBlocksController>,
            Vec<LivePreviewController>,
        ) = {
            let st = self.state.borrow();
            let mut blks = Vec::new();
            let mut lps = Vec::new();
            for t in st.tabs.values() {
                if hidden.contains(&t.tab_id) {
                    if t.live_preview_blocks.is_inline_editing() {
                        blks.push(t.live_preview_blocks.clone());
                    }
                    if t.live_preview.is_preedit_active() {
                        lps.push(t.live_preview.clone());
                    }
                }
            }
            (blks, lps)
        };
        for blk in inactive_blocks {
            blk.commit_and_close_inline_editors(false);
        }
        for lp in inactive_lps {
            lp.reset_preedit();
        }
    }

    pub fn sync_active_tab_ui(self: &Rc<Self>) {
        let active_path = self.active_tab_path();
        self.clear_inactive_source_highlights(active_path.as_deref());
        let visible = self.visible_tab_paths();
        self.sync_tab_editor_visibility(&visible);
        let Some(path) = active_path else {
            self.sync_source_mode_ui();
            self.render_outline_empty(tr(Key::NoNoteOpen));
            if !self.is_standalone() {
                self.panels().backlinks_panel.update(None, true);
            }
            return;
        };
        let (editing, headings, loaded) = {
            let st = self.state.borrow();
            if let Some(tab) = st.tabs.get(&path) {
                (tab.editing, tab.headings.clone(), tab.source_loaded)
            } else {
                return;
            }
        };
        self.sync_source_mode_ui();
        self.mode_toggle_btn.set_icon_name(if editing {
            "view-reveal-symbolic"
        } else {
            "document-edit-symbolic"
        });
        if !self.is_standalone() {
            self.panels().vault_tree.select_path(&path);
        }
        if loaded {
            self.render_outline(&path, &headings);
        } else {
            self.render_outline_empty(tr(Key::ParsingOutline));
        }
        if !self.is_standalone() {
            self.refresh_backlinks(false);
        }
        let completion = self
            .state
            .borrow()
            .tabs
            .get(&path)
            .map(|tab| tab.completion.clone());
        if !editing && let Some(completion) = completion {
            completion.hide();
        }
        for path in visible {
            self.sync_format_toolbar_for_tab(&path, true);
        }
    }
}
