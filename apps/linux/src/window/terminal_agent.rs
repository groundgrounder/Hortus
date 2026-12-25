// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 窗口级纯粹终端、原生 Agent 面板、「本次会话改动」面板、统一工具区回调与设置对话框协调。

use crate::agent::{AgentPanelCallbacks, ChangesCallbacks};
use crate::core::StaticToolKind;
use crate::dock::DockCallbacks;
use crate::services::ConfigSnapshot;
use crate::settings::{SettingsDialog, SettingsPage};
use crate::terminal::TerminalHostCallbacks;
use crate::window::actions::{apply_color_scheme, build_primary_menu};
use crate::window::commands::WindowCommand;
use crate::window::shell::WindowInner;
#[cfg(test)]
use gtk4::gio;
use gtk4::prelude::*;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

#[cfg(test)]
pub(super) fn external_agent_link(url: &str) -> bool {
    ["https://", "http://", "mailto:"].iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
    })
}

impl WindowInner {
    pub fn init_terminal_and_changes_panels(self: &Rc<Self>) {
        let weak_create = Rc::downgrade(self);
        let weak_select = Rc::downgrade(self);
        let weak_close = Rc::downgrade(self);
        self.panels()
            .terminal_host
            .set_callbacks(TerminalHostCallbacks {
                on_tab_created: Rc::new(move |id, region, widget, title, icon| {
                    if let Some(win) = weak_create.upgrade() {
                        win.panels()
                            .tool_dock
                            .insert_terminal_tab(id, region, &widget, &title, icon);
                    }
                }),
                on_request_select_tab: Rc::new(move |id| {
                    if let Some(win) = weak_select.upgrade() {
                        win.panels().tool_dock.select_terminal_tab(id);
                    }
                }),
                on_request_close_tab: Rc::new(move |id| {
                    if let Some(win) = weak_close.upgrade() {
                        win.panels().tool_dock.close_terminal_tab(id);
                    }
                }),
            });

        let weak_close_t = Rc::downgrade(self);
        let weak_emptied = Rc::downgrade(self);
        let weak_reveal = Rc::downgrade(self);
        let weak_term_sel = Rc::downgrade(self);
        let weak_term_mov = Rc::downgrade(self);
        let weak_chg = Rc::downgrade(self);
        let weak_layout = Rc::downgrade(self);
        self.panels().tool_dock.set_callbacks(DockCallbacks {
            on_request_close_terminal: Rc::new(move |tid| {
                weak_close_t
                    .upgrade()
                    .map(|win| win.request_close_terminal_tab(tid))
                    .unwrap_or(true)
            }),
            on_region_emptied: Rc::new(move |region| {
                if let Some(win) = weak_emptied.upgrade() {
                    win.set_region_revealed(region, false);
                }
            }),
            on_region_reveal: Rc::new(move |region| {
                if let Some(win) = weak_reveal.upgrade() {
                    win.set_region_revealed(region, true);
                }
            }),
            on_terminal_selected: Rc::new(move |tid| {
                if let Some(win) = weak_term_sel.upgrade() {
                    win.panels().terminal_host.mark_active_tab(tid);
                }
            }),
            on_terminal_moved: Rc::new(move |tid, region| {
                if let Some(win) = weak_term_mov.upgrade() {
                    win.panels().terminal_host.set_tab_region(tid, region);
                }
            }),
            on_static_tool_shown: Rc::new(move |kind| {
                if let Some(win) = weak_chg.upgrade() {
                    win.handle_static_tool_shown(kind);
                }
            }),
            on_layout_changed: Rc::new(move || {
                if let Some(win) = weak_layout.upgrade() {
                    win.mark_user_layout_changed();
                    win.schedule_layout_save();
                }
            }),
        });

        let weak_open = Rc::downgrade(self);
        let weak_rb = Rc::downgrade(self);
        let weak_c_toast = Rc::downgrade(self);
        let weak_win = Rc::downgrade(self);
        let weak_dirty = Rc::downgrade(self);
        let weak_live = Rc::downgrade(self);
        self.panels().changes_panel.set_callbacks(ChangesCallbacks {
            is_dirty: Rc::new(move |path| {
                weak_dirty.upgrade().is_some_and(|win| {
                    win.state.borrow().tabs.get(path).is_some_and(|tab| {
                        tab.edit_state.borrow().dirty
                            || (tab.editing && tab.live_preview_blocks.is_inline_editing())
                            || tab.session.as_ref().is_some_and(|s| {
                                s.persistence() != hortus_ffi::DocumentPersistence::Persisted
                            })
                    })
                })
            }),
            on_open_note: Rc::new(move |relpath| {
                if let Some(win) = weak_open.upgrade() {
                    win.send_command(WindowCommand::OpenNote {
                        relpath,
                        target: None,
                    });
                }
            }),
            on_rolled_back: Rc::new(move |paths: Vec<String>| {
                if let Some(win) = weak_rb.upgrade() {
                    win.handle_changes_rolled_back(&paths);
                }
            }),
            on_toast: Rc::new(move |msg: String| {
                if let Some(win) = weak_c_toast.upgrade() {
                    win.show_toast(&msg);
                }
            }),
            parent_window: Rc::new(move || weak_win.upgrade().map(|w| w.window.clone())),
            active_live_session_ids: Rc::new(move || {
                weak_live
                    .upgrade()
                    .map(|win| win.panels().agent_panel.all_live_session_ids())
                    .unwrap_or_default()
            }),
        });

        let weak_ag_settings = Rc::downgrade(self);
        let weak_ag_changes = Rc::downgrade(self);
        let weak_ag_dirty = Rc::downgrade(self);
        let weak_ag_settled = Rc::downgrade(self);
        let weak_ag_toast = Rc::downgrade(self);
        let weak_ag_note = Rc::downgrade(self);
        let weak_ag_tag = Rc::downgrade(self);
        let weak_ag_ext = Rc::downgrade(self);
        let weak_ag_exp = Rc::downgrade(self);
        let weak_ag_query_note = Rc::downgrade(self);
        let weak_ag_query_sel = Rc::downgrade(self);
        let weak_ag_insert = Rc::downgrade(self);
        self.panels()
            .agent_panel
            .set_callbacks(AgentPanelCallbacks {
                on_open_settings: Rc::new(move || {
                    if let Some(win) = weak_ag_settings.upgrade() {
                        win.send_command(WindowCommand::OpenSettings(Some(SettingsPage::Agent)));
                    }
                }),
                on_open_changes: Rc::new(move || {
                    if let Some(win) = weak_ag_changes.upgrade() {
                        win.activate_static_tool(StaticToolKind::Changes);
                    }
                }),
                on_changes_dirty: Rc::new(move || {
                    if let Some(win) = weak_ag_dirty.upgrade() {
                        win.panels().changes_panel.refresh();
                    }
                }),
                on_turn_settled: Rc::new(move || {
                    if let Some(win) = weak_ag_settled.upgrade() {
                        win.panels().changes_panel.refresh();
                        win.refresh_vault_tabs_and_broadcast();
                    }
                }),
                on_toast: Rc::new(move |msg: String| {
                    if let Some(win) = weak_ag_toast.upgrade() {
                        win.show_toast(&msg);
                    }
                }),
                on_open_note: Rc::new(move |target: String, heading: Option<String>| {
                    if let Some(win) = weak_ag_note.upgrade() {
                        win.send_command(WindowCommand::ResolveWikilink {
                            source_note: crate::agent::message_renderer::VIRTUAL_AGENT_DOC_ID
                                .to_string(),
                            raw_target: target,
                            heading,
                        });
                    }
                }),
                on_open_tag: Rc::new(move |tag: String| {
                    if let Some(win) = weak_ag_tag.upgrade() {
                        win.send_command(WindowCommand::OpenTagFromReading(tag));
                    }
                }),
                on_open_external: Rc::new(move |destination| {
                    if let Some(win) = weak_ag_ext.upgrade() {
                        win.send_command(WindowCommand::FollowSourceLink {
                            source_note: crate::agent::message_renderer::VIRTUAL_AGENT_DOC_ID
                                .into(),
                            link: super::source_nav::SourceLink::Markdown(destination),
                        });
                    }
                }),
                on_export_diagram: Rc::new(move |kind, meta| {
                    if let Some(win) = weak_ag_exp.upgrade() {
                        win.prompt_and_export_diagram(kind, meta);
                    }
                }),
                on_query_active_note: Rc::new(move || {
                    weak_ag_query_note
                        .upgrade()
                        .and_then(|win| win.active_tab_path())
                }),
                on_query_active_selection: Rc::new(move || {
                    let win = weak_ag_query_sel.upgrade()?;
                    let text = win.active_note_selection()?;
                    let source_path = win.active_tab_path();
                    let lines = win.active_selection_lines(&text);
                    Some(crate::agent::context_chips::NoteSelection {
                        source_path,
                        text,
                        lines,
                    })
                }),
                on_insert_reply: Rc::new(move |raw_md: String| {
                    if let Some(win) = weak_ag_insert.upgrade() {
                        let _ = win.insert_text_at_active_editor_cursor(&raw_md);
                    }
                }),
            });
    }

    pub fn send_path_to_terminal(self: &Rc<Self>) {
        let Some(relpath) = self.active_tab_path() else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastSendPathNoNote));
            return;
        };
        let fallback = self.panels().tool_dock.preferred_terminal_region();
        let (_id, region, quoted) = self
            .panels()
            .terminal_host
            .send_note_path(&relpath, fallback);
        self.set_region_revealed(region, true);
        self.show_toast(&crate::i18n::fmt1(crate::i18n::Key::ToastSentPath, quoted));
    }

    pub fn active_note_selection(&self) -> Option<String> {
        let active_path = self.active_tab_path()?;
        let st = self.state.borrow();
        let tab = st.tabs.get(&active_path)?;
        if tab.editing || tab.source_mode {
            let (start, end) = tab.edit_buffer.selection_bounds()?;
            let txt = tab.edit_buffer.text(&start, &end, true).to_string();
            if txt.is_empty() { None } else { Some(txt) }
        } else {
            let reading = tab.reading.as_ref()?;
            let mut parts = Vec::new();
            for (_tv, buf) in reading.text_views() {
                if let Some((start, end)) = buf.selection_bounds() {
                    let s = start.text(&end).to_string();
                    if !s.is_empty() {
                        parts.push(s);
                    }
                }
            }
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("\n"))
            }
        }
    }

    pub fn send_selection_to_terminal(self: &Rc<Self>) {
        let Some(text) = self.active_note_selection() else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastSendSelEmpty));
            return;
        };
        let fallback = self.panels().tool_dock.preferred_terminal_region();
        if let Some((_id, region, _)) = self.panels().terminal_host.send_selection(&text, fallback)
        {
            self.set_region_revealed(region, true);
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastSentSelection));
        } else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastSelControlOnly));
        }
    }

    pub fn sync_agent_profiles_menus(&self, cfg: &ConfigSnapshot) {
        if self.is_standalone() {
            self.primary_menu_button
                .set_menu_model(Some(&crate::window::menu::build_standalone_primary_menu()));
            return;
        }
        self.primary_menu_button
            .set_menu_model(Some(&build_primary_menu()));
        self.panels().agent_panel.set_all_profiles(
            cfg.agent_profiles_full.clone(),
            cfg.api_profiles.clone(),
            cfg.agent_default_profile.clone(),
        );
    }

    pub fn build_settings_dialog(self: &Rc<Self>) -> Option<SettingsDialog> {
        let (services, login_path, login_proxy_env) = {
            let st = self.state.borrow();
            (
                st.services.clone(),
                st.login_path.clone(),
                st.login_proxy_env.clone(),
            )
        };
        let Some(services) = services else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastCoreNotReady));
            return None;
        };
        let scheme = crate::window::actions::current_color_scheme();
        let weak_toast = Rc::downgrade(self);
        let weak_scheme = Rc::downgrade(self);
        let weak_vault = Rc::downgrade(self);
        let core_scheme = Arc::clone(&services.core);
        Some(SettingsDialog::new(
            services,
            login_path,
            login_proxy_env,
            scheme,
            Rc::new(move |msg| {
                if let Some(win) = weak_toast.upgrade() {
                    win.show_toast(&msg);
                }
            }),
            Rc::new(move |choice| {
                apply_color_scheme(choice);
                let digests =
                    crate::services::ui_prefs::save_color_scheme_with_digests(&core_scheme, choice)
                        .ok();
                if let Some(win) = weak_scheme.upgrade() {
                    win.sync_color_scheme_action_with_digests(choice, digests.as_ref());
                }
                digests
            }),
            Rc::new(move || {
                weak_vault
                    .upgrade()
                    .and_then(|w| w.state.borrow().vault_root())
            }),
        ))
    }

    pub fn open_settings_dialog(self: &Rc<Self>, page: Option<SettingsPage>) {
        let old = self.state.borrow_mut().settings_dialog.take();
        if let Some(old) = old {
            old.force_close();
        }
        if let Some(dlg) = self.build_settings_dialog() {
            let weak = Rc::downgrade(self);
            dlg.connect_closed(move |closed_dlg| {
                if let Some(win) = weak.upgrade() {
                    let mut st = win.state.borrow_mut();
                    if st
                        .settings_dialog
                        .as_ref()
                        .is_some_and(|cur| cur.same_instance(closed_dlg))
                    {
                        st.settings_dialog = None;
                    }
                }
            });
            self.state.borrow_mut().settings_dialog = Some(dlg.clone());
            dlg.present(&self.window, page);
        }
    }

    #[cfg(feature = "automation")]
    pub fn settings_dialog(&self) -> Option<SettingsDialog> {
        self.state.borrow().settings_dialog.clone()
    }

    pub fn apply_config_update(self: &Rc<Self>, cfg: &ConfigSnapshot) {
        let prev = {
            let mut st = self.state.borrow_mut();
            st.last_applied_config.replace(cfg.clone())
        };
        let font_size_changed = prev
            .as_ref()
            .is_none_or(|p| (p.font_size - cfg.font_size).abs() > f64::EPSILON);
        let body_font_changed = prev.as_ref().is_none_or(|p| p.body_font != cfg.body_font);
        let code_font_changed = prev.as_ref().is_none_or(|p| p.code_font != cfg.code_font);
        let terminal_font_changed = prev
            .as_ref()
            .is_none_or(|p| p.terminal_font != cfg.terminal_font);
        let agent_profiles_changed = prev.as_ref().is_none_or(|p| {
            p.agent_profiles_full != cfg.agent_profiles_full
                || p.api_profiles != cfg.api_profiles
                || p.agent_default_profile != cfg.agent_default_profile
        });

        if terminal_font_changed && let Some(folder) = &self.folder {
            folder.terminal_host.apply_font(cfg.terminal_font.clone());
        }
        if agent_profiles_changed {
            self.sync_agent_profiles_menus(cfg);
        }

        if !(font_size_changed || body_font_changed || code_font_changed) {
            return;
        }

        let resolved_body = crate::platform::body_font::resolve_body_font(cfg.body_font.as_deref());
        let resolved_code = crate::platform::monospace::resolve_code_font(cfg.code_font.as_deref());
        crate::platform::style::update_editor_typography_css(
            cfg.font_size,
            resolved_body.resolved_family.as_deref(),
            &resolved_code.code_family,
        );
        if (font_size_changed || code_font_changed)
            && let Some(folder) = &self.folder
        {
            folder
                .agent_panel
                .apply_typography(cfg.font_size, &resolved_code.code_family);
        }

        let (live_previews, live_blocks, edit_tables, readings) = {
            let st = self.state.borrow();
            let lps: Vec<_> = st.tabs.values().map(|t| t.live_preview.clone()).collect();
            let lbs: Vec<_> = st
                .tabs
                .values()
                .map(|t| t.live_preview_blocks.clone())
                .collect();
            let mut tables = Vec::new();
            let mut readings = Vec::new();
            for tab in st.tabs.values() {
                tables.push(tab.edit_buffer.tag_table());
                if let Some(ref reading) = tab.reading {
                    readings.push((reading.clone(), tab.layout_width));
                }
            }
            (lps, lbs, tables, readings)
        };
        if code_font_changed {
            for table in edit_tables {
                crate::platform::style::apply_tag_table_monospace_family(
                    &table,
                    &resolved_code.code_family,
                );
            }
            for (reading, _) in &readings {
                reading.apply_code_font(&resolved_code.code_family);
            }
        }
        if font_size_changed || code_font_changed {
            for lb in live_blocks {
                lb.refresh_typography(cfg.font_size, &resolved_code.code_family);
            }
        }
        if font_size_changed || body_font_changed {
            for lp in live_previews {
                lp.refresh_typography(cfg.font_size);
            }
        }
        if font_size_changed {
            self.refresh_all_reading_tabs_rebuild();
        } else if body_font_changed {
            for (reading, width) in readings {
                if width > 0.0 {
                    reading.relayout_to_width(width);
                }
            }
        }
    }

    fn handle_changes_rolled_back(self: &Rc<Self>, paths: &[String]) {
        self.sync_paths_with_disk(paths, true);
        let (services, reg_id, vault_root) = {
            let st = self.state.borrow();
            (st.services.clone(), st.window_reg_id, st.vault_root())
        };
        if let (Some(svcs), Some(root)) = (services, vault_root) {
            svcs.windows.notify_vault_written(reg_id, &root, paths);
        }
    }

    pub(crate) fn refresh_vault_tabs_and_broadcast(self: &Rc<Self>) {
        let open_paths: Vec<String> = self.state.borrow().tabs.keys().cloned().collect();
        self.sync_paths_with_disk(&open_paths, false);
        let (services, reg_id, vault_root) = {
            let st = self.state.borrow();
            (st.services.clone(), st.window_reg_id, st.vault_root())
        };
        if let (Some(svcs), Some(root)) = (services, vault_root) {
            svcs.windows
                .notify_vault_written(reg_id, &root, &open_paths);
        }
    }

    pub(crate) fn sync_paths_with_disk(
        self: &Rc<Self>,
        paths: &[String],
        close_clean_missing: bool,
    ) {
        let Some(vault_root) = self.state.borrow().vault_root() else {
            return;
        };
        let targets: Vec<String> = if paths.is_empty() {
            self.state.borrow().tabs.keys().cloned().collect()
        } else {
            paths.to_vec()
        };
        self.flush_inline_editors_for_paths(&targets, false);
        let mut to_close = Vec::new();
        let mut to_refresh = Vec::new();
        {
            let st = self.state.borrow();
            for rel in targets {
                let Some(tab) = st.tabs.get(&rel) else {
                    continue;
                };
                let abs = Path::new(&vault_root).join(&rel);
                if abs.exists() {
                    to_refresh.push(rel);
                } else if close_clean_missing
                    && !tab.edit_state.borrow().dirty
                    && !(tab.editing && tab.live_preview_blocks.is_inline_editing())
                    && tab.session.as_ref().is_some_and(|s| {
                        s.persistence() == hortus_ffi::DocumentPersistence::Persisted
                    })
                {
                    to_close.push(rel);
                } else {
                    to_refresh.push(rel);
                }
            }
        }
        if !to_close.is_empty() {
            let mut st = self.state.borrow_mut();
            for rel in &to_close {
                st.force_close.insert(rel.clone());
            }
        }
        for rel in &to_close {
            self.close_tab_by_path(rel);
        }
        for rel in &to_refresh {
            self.refresh_document_tab(rel);
        }
        self.refresh_knowledge_after_write();
    }

    pub fn notify_sibling_windows_written(&self, paths: &[String]) {
        let (services, reg_id, vault_root) = {
            let st = self.state.borrow();
            (st.services.clone(), st.window_reg_id, st.vault_root())
        };
        if let (Some(svcs), Some(root)) = (services, vault_root) {
            svcs.windows.notify_vault_written(reg_id, &root, paths);
        }
    }

    pub fn notify_sibling_windows_renamed(&self, renames: &[crate::services::VaultRenameEvent]) {
        let (services, reg_id, vault_root) = {
            let st = self.state.borrow();
            (st.services.clone(), st.window_reg_id, st.vault_root())
        };
        if let (Some(svcs), Some(root)) = (services, vault_root) {
            svcs.windows.notify_vault_renamed(reg_id, &root, renames);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::CliOptions;
    use crate::window::HortusWindow;
    use gtk4::glib;
    use libadwaita as adw;
    use std::cell::RefCell;

    #[test]
    fn reopening_settings_dialog_avoids_refcell_panic_and_cycles() {
        crate::platform::style::run_on_gtk_test_thread(
            "reopening_settings_dialog_avoids_refcell_panic_and_cycles",
            || {
                let app = adw::Application::builder()
                    .application_id("org.hortus.test.ReopenDialogs")
                    .flags(gio::ApplicationFlags::NON_UNIQUE)
                    .build();
                let weak_slot: Rc<RefCell<Option<std::rc::Weak<WindowInner>>>> =
                    Rc::new(RefCell::new(None));
                let weak_slot_act = Rc::clone(&weak_slot);
                app.connect_activate(move |app| {
                    let win = HortusWindow::new(app, CliOptions::default());
                    if let Ok((services, _)) = crate::services::AppServices::init_blocking() {
                        win.inner.state.borrow_mut().services = Some(services);
                    }
                    *weak_slot_act.borrow_mut() = Some(win.downgrade());
                    win.present();

                    // 连续两次打开设置弹窗：旧弹窗关闭、新弹窗可用且无 RefCell 重入 panic
                    win.inner
                        .open_settings_dialog(Some(SettingsPage::Appearance));
                    let first_settings = win
                        .inner
                        .state
                        .borrow()
                        .settings_dialog
                        .clone()
                        .expect("first settings dialog");
                    win.inner.open_settings_dialog(Some(SettingsPage::Agent));
                    let second_settings = win
                        .inner
                        .state
                        .borrow()
                        .settings_dialog
                        .clone()
                        .expect("second settings dialog");
                    assert!(
                        !first_settings.same_instance(&second_settings),
                        "second settings dialog should replace the first"
                    );
                    second_settings.select_page(SettingsPage::Terminal);
                    drop(first_settings);
                    drop(second_settings);

                    let gtk_win = win.inner.window.clone();
                    drop(win);
                    let app_on_close = app.clone();
                    let app_timeout = app.clone();
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(3000),
                        move || {
                            app_timeout.quit();
                        },
                    );
                    glib::idle_add_local_once(move || {
                        // libadwaita 1.9+ 的 AdwDialogHost 会拦截前序 close-request 逐层关闭活动 AdwDialog，
                        // 随后再次 close() 进入 handle_window_close() -> teardown() 并销毁主窗。
                        gtk_win.close();
                        let gtk_win_2 = gtk_win.clone();
                        let app_2 = app_on_close.clone();
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(350),
                            move || {
                                for _ in 0..3 {
                                    if gtk_win_2.is_visible() {
                                        gtk_win_2.close();
                                    }
                                }
                                if gtk_win_2.is_visible() {
                                    gtk_win_2.destroy();
                                }
                                glib::idle_add_local_once(move || app_2.quit());
                            },
                        );
                    });
                });
                app.run_with_args(&Vec::<String>::new());
                let weak = weak_slot
                    .borrow()
                    .as_ref()
                    .expect("activate should construct HortusWindow")
                    .clone();
                assert_eq!(
                    weak.strong_count(),
                    0,
                    "WindowInner remained strongly referenced after reopening dialogs and closing"
                );
            },
        );
    }
}
