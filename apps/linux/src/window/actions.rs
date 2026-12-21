// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 窗口动作、知识面板联动、左右双栏工具面板显隐及布局持久化。

use crate::core::{ColorSchemeChoice, PanelRegion, StaticToolKind};
use crate::dock::DockTabId;
use crate::window::commands::WindowCommand;
pub use crate::window::menu::{apply_color_scheme, build_primary_menu, current_color_scheme};
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{SaveChoice, VaultHandle};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

static LAYOUT_WRITE_LOCK: Mutex<()> = Mutex::new(());
static PENDING_LAYOUT_WRITES: AtomicUsize = AtomicUsize::new(0);

pub fn layout_write_pending() -> bool {
    PENDING_LAYOUT_WRITES.load(Ordering::Acquire) > 0
}

impl WindowInner {
    pub fn register_actions(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let open_vault = gio::SimpleAction::new("open-vault", None);
        open_vault.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.prompt_open_vault();
            }
        });
        self.window.add_action(&open_vault);

        let weak = Rc::downgrade(self);
        let open_file = gio::SimpleAction::new("open-file", None);
        open_file.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.send_command(WindowCommand::OpenFileDialog);
            }
        });
        self.window.add_action(&open_file);

        let weak = Rc::downgrade(self);
        let open_containing = gio::SimpleAction::new("open-containing-folder", None);
        open_containing.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.send_command(WindowCommand::OpenContainingFolder);
            }
        });
        self.window.add_action(&open_containing);

        let weak = Rc::downgrade(self);
        let toggle_left = gio::SimpleAction::new("toggle-left-sidebar", None);
        toggle_left.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.mark_user_layout_changed();
                let next = !win.left_split.shows_sidebar();
                win.left_split.set_show_sidebar(next);
            }
        });
        self.window.add_action(&toggle_left);

        let weak = Rc::downgrade(self);
        let toggle_right = gio::SimpleAction::new("toggle-right-sidebar", None);
        toggle_right.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                if win.is_standalone() {
                    let is_md = win
                        .active_tab_path()
                        .and_then(|p| win.state.borrow().tabs.get(&p).map(|t| t.is_markdown()))
                        .unwrap_or(false);
                    if !is_md {
                        return;
                    }
                }
                win.mark_user_layout_changed();
                let next = !win.right_split.shows_sidebar();
                win.right_split.set_show_sidebar(next);
            }
        });
        self.window.add_action(&toggle_right);
        self.register_tab_overview_actions();

        let weak = Rc::downgrade(self);
        let toggle_edit = gio::SimpleAction::new("toggle-edit-mode", None);
        toggle_edit.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.send_command(WindowCommand::SwitchActiveEditMode);
            }
        });
        self.window.add_action(&toggle_edit);
        self.register_source_mode_action_and_shortcut();

        let weak = Rc::downgrade(self);
        let focus_diag = gio::SimpleAction::new("focus-diagram", None);
        focus_diag.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                if win.focus.is_open() {
                    win.focus.close();
                } else if let Some(path) = win.active_tab_path() {
                    win.send_command(WindowCommand::OpenFocus {
                        note_path: path,
                        ordinal: 1,
                    });
                } else {
                    win.show_toast(crate::i18n::tr(crate::i18n::Key::ToastOpenDiagramNoteFirst));
                }
            }
        });
        self.window.add_action(&focus_diag);

        let weak = Rc::downgrade(self);
        let toggle_top_bar = gio::SimpleAction::new("toggle-top-bar", None);
        toggle_top_bar.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                let next = !win.chrome.manual_topbars_revealed.get();
                win.set_topbars_revealed(next);
                win.show_toast(if next {
                    crate::i18n::tr(crate::i18n::Key::ToastTopBarShown)
                } else {
                    crate::i18n::tr(crate::i18n::Key::ToastTopBarHidden)
                });
            }
        });
        self.window.add_action(&toggle_top_bar);

        let initial_format_toolbar = self.state.borrow().show_format_toolbar;
        let toggle_format_toolbar = gio::SimpleAction::new_stateful(
            "toggle-format-toolbar",
            None,
            &initial_format_toolbar.to_variant(),
        );
        let weak_activate = Rc::downgrade(self);
        toggle_format_toolbar.connect_activate(move |action, _| {
            let Some(win) = weak_activate.upgrade() else {
                return;
            };
            let cur = action
                .state()
                .and_then(|v| v.get::<bool>())
                .unwrap_or_else(|| win.state.borrow().show_format_toolbar);
            let next = !cur;
            win.state.borrow_mut().format_toolbar_pref_user_set = true;
            let core = win
                .state
                .borrow()
                .services
                .as_ref()
                .map(|s| Arc::clone(&s.core));
            if !crate::services::ui_prefs::should_block_automation_config_write(
                win.is_automation_mode(),
                core.as_deref(),
            ) {
                let save_res = if let Some(core) = core {
                    crate::services::ui_prefs::save_show_format_toolbar_with_core(&core, next)
                } else {
                    crate::services::ui_prefs::save_show_format_toolbar(next)
                };
                if let Err(err) = save_res {
                    eprintln!("hortus: failed to save linux-prefs.toml: {err}");
                }
            }
            if let Some(app) = win.window.application() {
                let self_win: gtk4::Window = win.window.clone().upcast();
                let mut updated_self = false;
                for w in app.windows() {
                    if let Some(app_win) = w.downcast_ref::<gtk4::ApplicationWindow>()
                        && let Some(act) = app_win.lookup_action("toggle-format-toolbar")
                        && let Ok(simple) = act.downcast::<gio::SimpleAction>()
                    {
                        if w == self_win {
                            updated_self = true;
                        }
                        simple.change_state(&next.to_variant());
                    }
                }
                if !updated_self {
                    action.change_state(&next.to_variant());
                }
            } else {
                action.change_state(&next.to_variant());
            }
        });
        let weak_change = Rc::downgrade(self);
        toggle_format_toolbar.connect_change_state(move |action, value| {
            let Some(next) = value.and_then(|v| v.get::<bool>()) else {
                return;
            };
            action.set_state(&next.to_variant());
            if let Some(win) = weak_change.upgrade() {
                {
                    let mut st = win.state.borrow_mut();
                    st.show_format_toolbar = next;
                    st.format_toolbar_pref_user_set = true;
                }
                win.sync_all_format_toolbars(true);
            }
        });
        self.window.add_action(&toggle_format_toolbar);

        let weak = Rc::downgrade(self);
        let toggle_fullscreen = gio::SimpleAction::new("toggle-fullscreen", None);
        toggle_fullscreen.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                if win.window.is_fullscreen() {
                    win.window.unfullscreen();
                } else {
                    win.window.fullscreen();
                }
            }
        });
        self.window.add_action(&toggle_fullscreen);

        let initial_scheme = self
            .options
            .color_scheme
            .unwrap_or_else(current_color_scheme)
            .as_str();
        let weak = Rc::downgrade(self);
        let color_action = gio::SimpleAction::new_stateful(
            "color-scheme",
            Some(glib::VariantTy::STRING),
            &initial_scheme.to_variant(),
        );
        color_action.connect_activate(move |action, param| {
            let Some(val) = param.and_then(|v| v.str()) else {
                return;
            };
            if let Ok(choice) = ColorSchemeChoice::parse(val)
                && let Some(win) = weak.upgrade()
            {
                win.send_command(WindowCommand::ApplyColorScheme(choice));
                action.set_state(&val.to_variant());
            }
        });
        self.window.add_action(&color_action);

        let weak = Rc::downgrade(self);
        let dock_new_shell =
            gio::SimpleAction::new("dock-new-shell", Some(glib::VariantTy::STRING));
        dock_new_shell.connect_activate(move |_, param| {
            let Some(win) = weak.upgrade() else { return };
            let target_str = param.and_then(|v| v.str()).unwrap_or("");
            let reg = if target_str.is_empty() || target_str == "preferred" {
                Some(win.panels().tool_dock.preferred_terminal_region())
            } else {
                PanelRegion::parse(target_str)
            };
            if let Some(reg) = reg {
                win.send_command(WindowCommand::DockNewShell(reg));
            }
        });
        self.window.add_action(&dock_new_shell);

        let weak = Rc::downgrade(self);
        let dock_add_tool = gio::SimpleAction::new("dock-add-tool", Some(glib::VariantTy::STRING));
        dock_add_tool.connect_activate(move |_, param| {
            let Some(raw) = param.and_then(|v| v.str()) else {
                return;
            };
            let Some((reg_str, tool_str)) = raw.split_once(':') else {
                return;
            };
            if let (Some(region), Some(tool)) =
                (PanelRegion::parse(reg_str), StaticToolKind::parse(tool_str))
                && let Some(win) = weak.upgrade()
            {
                win.send_command(WindowCommand::DockAddTool { region, tool });
            }
        });
        self.window.add_action(&dock_add_tool);
        let weak = Rc::downgrade(self);
        let dock_move_tab = gio::SimpleAction::new("dock-move-tab", Some(glib::VariantTy::STRING));
        dock_move_tab.connect_activate(move |_, param| {
            let Some(raw) = param.and_then(|v| v.str()) else {
                return;
            };
            let Some((reg_str, tab_str)) = raw.split_once(':') else {
                return;
            };
            if let (Some(region), Some(tab_id)) =
                (PanelRegion::parse(reg_str), DockTabId::decode(tab_str))
                && let Some(win) = weak.upgrade()
            {
                win.send_command(WindowCommand::DockMoveTab { tab_id, region });
            }
        });
        self.window.add_action(&dock_move_tab);

        let weak = Rc::downgrade(self);
        let dock_close_tab =
            gio::SimpleAction::new("dock-close-tab", Some(glib::VariantTy::STRING));
        dock_close_tab.connect_activate(move |_, param| {
            if let Some(tab_id) = param.and_then(|v| v.str()).and_then(DockTabId::decode)
                && let Some(win) = weak.upgrade()
            {
                win.send_command(WindowCommand::DockCloseTab(tab_id));
            }
        });
        self.window.add_action(&dock_close_tab);

        let weak = Rc::downgrade(self);
        let save_note = gio::SimpleAction::new("save-note", None);
        save_note.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade()
                && let Some(path) = win.active_tab_path()
            {
                win.send_command(WindowCommand::SaveNote {
                    path,
                    choice: SaveChoice::Normal,
                    announce: true,
                });
            }
        });
        self.window.add_action(&save_note);

        let weak = Rc::downgrade(self);
        let new_note = gio::SimpleAction::new("new-note", None);
        new_note.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.prompt_new_entry(false);
            }
        });
        self.window.add_action(&new_note);

        let weak = Rc::downgrade(self);
        let new_folder = gio::SimpleAction::new("new-folder", None);
        new_folder.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.prompt_new_entry(true);
            }
        });
        self.window.add_action(&new_folder);

        let weak = Rc::downgrade(self);
        let find_in_note = gio::SimpleAction::new("find-in-note", None);
        find_in_note.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade()
                && !win.focus.is_open()
            {
                win.find_open(false);
            }
        });
        self.window.add_action(&find_in_note);

        let weak = Rc::downgrade(self);
        let replace_in_note = gio::SimpleAction::new("replace-in-note", None);
        replace_in_note.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade()
                && !win.focus.is_open()
            {
                win.find_open(true);
            }
        });
        self.window.add_action(&replace_in_note);

        let weak = Rc::downgrade(self);
        let quick_open = gio::SimpleAction::new("quick-open", None);
        quick_open.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.send_command(WindowCommand::OpenQuickOpen);
            }
        });
        self.window.add_action(&quick_open);

        let weak = Rc::downgrade(self);
        let new_window = gio::SimpleAction::new("new-window", None);
        new_window.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.send_command(WindowCommand::NewWindow);
            }
        });
        self.window.add_action(&new_window);

        let weak = Rc::downgrade(self);
        let open_settings = gio::SimpleAction::new("open-settings", None);
        open_settings.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.send_command(WindowCommand::OpenSettings(None));
            }
        });
        self.window.add_action(&open_settings);

        let weak = Rc::downgrade(self);
        let open_agent_panel = gio::SimpleAction::new("open-agent-panel", None);
        if self.is_standalone() {
            open_agent_panel.set_enabled(false);
        }
        open_agent_panel.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade()
                && !win.is_standalone()
            {
                win.send_command(WindowCommand::OpenAgentPanel);
            }
        });
        self.window.add_action(&open_agent_panel);

        let weak = Rc::downgrade(self);
        let send_path = gio::SimpleAction::new("send-path-to-terminal", None);
        send_path.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.send_command(WindowCommand::SendPathToTerminal);
            }
        });
        self.window.add_action(&send_path);

        let weak = Rc::downgrade(self);
        let send_sel = gio::SimpleAction::new("send-selection-to-terminal", None);
        send_sel.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.send_command(WindowCommand::SendSelectionToTerminal);
            }
        });
        self.window.add_action(&send_sel);

        let weak = Rc::downgrade(self);
        let focus_search = gio::SimpleAction::new("focus-search", None);
        focus_search.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.send_command(WindowCommand::FocusSearchPanel);
            }
        });
        self.window.add_action(&focus_search);

        let weak = Rc::downgrade(self);
        let align_table = gio::SimpleAction::new("align-table", None);
        align_table.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.perform_align_table();
            }
        });
        self.window.add_action(&align_table);

        let weak = Rc::downgrade(self);
        let toggle_task = gio::SimpleAction::new("toggle-task", None);
        toggle_task.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.perform_toggle_task();
            }
        });
        self.window.add_action(&toggle_task);

        let weak = Rc::downgrade(self);
        let rename_active = gio::SimpleAction::new("rename-active", None);
        rename_active.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade()
                && let Some(path) = win.active_tab_path()
            {
                win.begin_rename(&path, false);
            }
        });
        self.window.add_action(&rename_active);

        let weak = Rc::downgrade(self);
        let copy_note_text = gio::SimpleAction::new("copy-note-text", None);
        copy_note_text.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.copy_active_note_plain_text();
            }
        });
        self.window.add_action(&copy_note_text);

        let weak = Rc::downgrade(self);
        let about = gio::SimpleAction::new("about", None);
        about.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                win.show_about_dialog();
            }
        });
        self.window.add_action(&about);
    }

    pub(crate) fn apply_format_toolbar_pref_without_saving(self: &Rc<Self>, show: bool) {
        let changed = {
            let mut st = self.state.borrow_mut();
            let prev = st.show_format_toolbar;
            st.show_format_toolbar = show;
            prev != show
        };
        if let Some(action) = self
            .window
            .lookup_action("toggle-format-toolbar")
            .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
        {
            action.set_state(&show.to_variant());
        }
        if changed {
            self.sync_all_format_toolbars(true);
        }
    }

    pub fn init_knowledge_panels(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.panels()
            .search_panel
            .set_on_open(Rc::new(move |path, start| {
                if let Some(win) = weak.upgrade() {
                    win.send_command(WindowCommand::OpenNote {
                        relpath: path.clone(),
                        heading: None,
                    });
                    if let Some(start) = start {
                        win.pending_scroll_to(&path, start);
                    }
                }
            }));
        let weak = Rc::downgrade(self);
        self.panels()
            .tags_panel
            .set_on_open(Rc::new(move |path, _| {
                if let Some(win) = weak.upgrade() {
                    win.send_command(WindowCommand::OpenNote {
                        relpath: path,
                        heading: None,
                    });
                }
            }));
        let weak = Rc::downgrade(self);
        self.panels()
            .backlinks_panel
            .set_on_open(Rc::new(move |path, start| {
                if let Some(win) = weak.upgrade() {
                    win.send_command(WindowCommand::OpenNote {
                        relpath: path.clone(),
                        heading: None,
                    });
                    if let Some(start) = start {
                        win.pending_scroll_to(&path, start);
                    }
                }
            }));
        let weak = Rc::downgrade(self);
        self.panels()
            .quick_open
            .set_on_open(Rc::new(move |path, _| {
                if let Some(win) = weak.upgrade() {
                    win.send_command(WindowCommand::OpenNote {
                        relpath: path,
                        heading: None,
                    });
                }
            }));
    }

    pub fn attach_vault_to_panels(&self, handle: &Arc<VaultHandle>) {
        self.panels().search_panel.set_handle(Arc::clone(handle));
        self.panels().tags_panel.set_handle(Arc::clone(handle));
        self.panels().backlinks_panel.set_handle(Arc::clone(handle));
        self.panels().quick_open.set_handle(Arc::clone(handle));
        for tab in self.state.borrow().tabs.values() {
            tab.completion.set_handle(Arc::clone(handle));
        }
    }

    fn pending_scroll_to(&self, path: &str, offset: u64) {
        let loaded = self
            .state
            .borrow()
            .tabs
            .get(path)
            .is_some_and(|tab| tab.source_loaded);
        if loaded {
            self.scroll_to_utf16_offset(path, offset);
        } else if let Some(tab) = self.state.borrow_mut().tabs.get_mut(path) {
            tab.pending_scroll = Some(offset);
        }
    }

    pub fn activate_static_tool(&self, kind: StaticToolKind) {
        if self.folder.is_none() {
            return;
        }
        self.panels().tool_dock.activate_static_tool(kind);
    }

    pub fn open_tag_from_reading(&self, tag: &str) {
        if self.is_standalone() {
            return;
        }
        self.activate_static_tool(StaticToolKind::Tags);
        self.panels().tags_panel.select_tag(tag);
    }

    pub fn focus_search_panel(&self) {
        if self.folder.is_none() {
            return;
        }
        self.activate_static_tool(StaticToolKind::Search);
        self.panels().search_panel.focus_entry();
    }

    pub fn open_quick_open(&self) {
        if self.folder.is_none() {
            return;
        }
        self.panels()
            .quick_open
            .open(self.window.upcast_ref::<gtk4::Window>());
    }

    pub fn refresh_backlinks(&self, force: bool) {
        if self.folder.is_none() {
            return;
        }
        let path = self.active_tab_path();
        self.panels().backlinks_panel.update(path, force);
    }

    pub fn is_static_tool_visible(&self, kind: StaticToolKind) -> bool {
        if self.folder.is_none() {
            return false;
        }
        let Some(region) = self.panels().tool_dock.static_tool_region(kind) else {
            return false;
        };
        let revealed = match region {
            PanelRegion::Left => self.left_split.shows_sidebar(),
            PanelRegion::Right => self.right_split.shows_sidebar(),
        };
        revealed
            && self
                .panels()
                .tool_dock
                .selected_tabs(region)
                .contains(&DockTabId::Static(kind))
    }

    pub fn handle_static_tool_shown(&self, kind: StaticToolKind) {
        match kind {
            StaticToolKind::Changes => self.panels().changes_panel.refresh(),
            StaticToolKind::Tags => self.panels().tags_panel.refresh_if_dirty(),
            StaticToolKind::Search => self.panels().search_panel.refresh_if_dirty(),
            StaticToolKind::Backlinks if self.panels().backlinks_panel.is_dirty() => {
                self.refresh_backlinks(true);
            }
            StaticToolKind::Agent => self.panels().agent_panel.preconnect_if_needed(),
            _ => {}
        }
    }

    pub fn flush_visible_static_tool(&self, region: PanelRegion) {
        if self.folder.is_none() {
            return;
        }
        for id in self.panels().tool_dock.selected_tabs(region) {
            if let DockTabId::Static(kind) = id {
                self.handle_static_tool_shown(kind);
            }
        }
    }

    pub fn refresh_knowledge_after_write(&self) {
        if self.folder.is_none() {
            return;
        }
        if self.is_static_tool_visible(StaticToolKind::Tags) {
            self.panels().tags_panel.refresh();
        } else {
            self.panels().tags_panel.mark_dirty();
        }
        if self.is_static_tool_visible(StaticToolKind::Search) {
            self.panels().search_panel.rerun_now();
        } else {
            self.panels().search_panel.mark_dirty();
        }
        if self.is_static_tool_visible(StaticToolKind::Backlinks) {
            self.refresh_backlinks(true);
        } else {
            self.panels().backlinks_panel.mark_dirty();
        }
    }

    pub fn set_region_revealed(self: &Rc<Self>, region: PanelRegion, revealed: bool) {
        self.mark_user_layout_changed();
        match region {
            PanelRegion::Left => {
                self.left_split.set_show_sidebar(revealed);
                if revealed {
                    self.flush_visible_static_tool(PanelRegion::Left);
                }
            }
            PanelRegion::Right => {
                self.right_split.set_show_sidebar(revealed);
                if revealed {
                    self.flush_visible_static_tool(PanelRegion::Right);
                }
            }
        }
    }

    fn enter_layout_load_degraded(&self) {
        let mut st = self.state.borrow_mut();
        st.layout_loaded = true;
        st.layout_load_degraded = true;
        st.degraded_baseline_left_width = st.desired_left_width;
        st.degraded_baseline_right_width = st.desired_right_width;
        if let Some(old) = st.layout_save_source.take() {
            old.remove();
        }
    }

    pub fn mark_user_layout_changed(&self) {
        let mut st = self.state.borrow_mut();
        if !st.suppressing_layout_save {
            st.layout_load_degraded = false;
        }
    }

    pub fn load_saved_layout(self: &Rc<Self>) {
        if self.is_standalone() {
            return;
        }
        let core = self
            .state
            .borrow()
            .services
            .as_ref()
            .map(|s| Arc::clone(&s.core));
        let Some(core) = core else { return };
        let json = match core.layout_json() {
            Ok(Some(json)) => json,
            Ok(None) => {
                let mut st = self.state.borrow_mut();
                st.layout_loaded = true;
                st.layout_load_degraded = false;
                return;
            }
            Err(_) => {
                self.enter_layout_load_degraded();
                return;
            }
        };
        let Ok(layout) = serde_json::from_str::<hortus_config::LayoutState>(&json) else {
            self.enter_layout_load_degraded();
            return;
        };
        {
            let mut st = self.state.borrow_mut();
            st.layout_loaded = true;
            st.layout_load_degraded = false;
            st.suppressing_layout_save = true;
            if let Some(old) = st.layout_save_source.take() {
                old.remove();
            }
        }
        let weights = crate::services::ui_prefs::linux_prefs_path_with_core(&core)
            .map(|path| crate::services::ui_prefs::load_group_weights(&path))
            .unwrap_or_default();
        let applied = self.panels().tool_dock.restore_layout(&layout, &weights);
        let left_show = applied
            .left_visible
            .unwrap_or_else(|| self.panels().tool_dock.tab_count(PanelRegion::Left) > 0);
        let right_show = applied
            .right_visible
            .unwrap_or_else(|| self.panels().tool_dock.tab_count(PanelRegion::Right) > 0);
        {
            let mut st = self.state.borrow_mut();
            st.left_user_visible = left_show;
            st.right_user_visible = right_show;
            st.left_was_collapsed = self.left_split.is_collapsed();
            st.right_was_collapsed = self.right_split.is_collapsed();
        }
        if !self.left_split.is_collapsed() {
            self.left_split.set_show_sidebar(left_show);
        }
        if !self.right_split.is_collapsed() {
            self.right_split.set_show_sidebar(right_show);
        }
        self.apply_sidebar_widths(applied.left_size, applied.right_size);
        self.state.borrow_mut().suppressing_layout_save = false;
    }

    pub fn schedule_layout_save(self: &Rc<Self>) {
        if self.is_standalone() {
            return;
        }
        let core_for_guard = {
            let mut st = self.state.borrow_mut();
            if st.disposing || st.suppressing_layout_save || !st.layout_loaded {
                return;
            }
            if st.layout_load_degraded {
                let width_changed = (st.desired_left_width - st.degraded_baseline_left_width).abs()
                    > 0.01
                    || (st.desired_right_width - st.degraded_baseline_right_width).abs() > 0.01;
                if width_changed {
                    st.layout_load_degraded = false;
                } else {
                    return;
                }
            }
            st.services.as_ref().map(|s| Arc::clone(&s.core))
        };
        if crate::services::ui_prefs::should_block_automation_config_write(
            self.is_automation_mode(),
            core_for_guard.as_deref(),
        ) {
            return;
        }
        if let Some(old) = self.state.borrow_mut().layout_save_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(self);
        let src = glib::timeout_add_local_once(Duration::from_millis(120), move || {
            if let Some(win) = weak.upgrade() {
                win.state.borrow_mut().layout_save_source = None;
                win.persist_layout_now();
            }
        });
        self.state.borrow_mut().layout_save_source = Some(src);
    }

    /// 窗口获准关闭且控件树仍有效时，冲刷尚未到期的 120 ms 布局防抖快照（F-17）。
    pub fn flush_pending_layout_save_before_close(&self) {
        if self.is_standalone() {
            return;
        }
        let had_pending = self.state.borrow_mut().layout_save_source.take();
        if let Some(src) = had_pending {
            src.remove();
            self.persist_layout_now();
        }
    }

    pub fn persist_layout_now(&self) {
        if self.is_standalone() {
            return;
        }
        let (core, left_w, right_w, left_vis, right_vis, blocked) = {
            let st = self.state.borrow();
            (
                st.services.as_ref().map(|s| Arc::clone(&s.core)),
                st.desired_left_width,
                st.desired_right_width,
                st.left_user_visible,
                st.right_user_visible,
                st.disposing
                    || st.suppressing_layout_save
                    || !st.layout_loaded
                    || st.layout_load_degraded,
            )
        };
        if blocked {
            return;
        }
        let Some(core) = core else { return };
        if crate::services::ui_prefs::should_block_automation_config_write(
            self.is_automation_mode(),
            Some(core.as_ref()),
        ) {
            return;
        }
        let layout = self
            .panels()
            .tool_dock
            .export_layout_state(left_w, left_vis, right_w, right_vis);
        let weights = self.panels().tool_dock.group_weights();
        if let Ok(json) = serde_json::to_string(&layout) {
            PENDING_LAYOUT_WRITES.fetch_add(1, Ordering::AcqRel);
            gio::spawn_blocking(move || {
                struct PendingGuard;
                impl Drop for PendingGuard {
                    fn drop(&mut self) {
                        PENDING_LAYOUT_WRITES.fetch_sub(1, Ordering::AcqRel);
                    }
                }
                let _pending_guard = PendingGuard;
                let _lock = LAYOUT_WRITE_LOCK
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if core.save_layout(json).is_ok()
                    && let Some(path) = crate::services::ui_prefs::linux_prefs_path_with_core(&core)
                {
                    let _ = crate::services::ui_prefs::save_group_weights(&path, &weights);
                }
            });
        }
    }
}
