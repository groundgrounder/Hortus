// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use crate::automation::driver::capture_widget_png;
use crate::core::{PanelRegion, StaticToolKind};
use crate::files;
use crate::window::shell::WindowInner;
use gtk4::prelude::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub fn setup_l2_scene(win: &Rc<WindowInner>, scene: &str) {
    match scene {
        "search-backlinks" => {
            win.left_split.set_show_sidebar(true);
            win.right_split.set_show_sidebar(true);
            win.activate_static_tool(StaticToolKind::Search);
            win.panels().search_panel.set_query("Hortus");
            win.activate_static_tool(StaticToolKind::Backlinks);
            win.refresh_backlinks(true);
            win.focus_search_panel();
        }
        "tags" => {
            win.left_split.set_show_sidebar(true);
            win.activate_static_tool(StaticToolKind::Tags);
            let first_tag = win
                .state
                .borrow()
                .vault_handle()
                .and_then(|handle| handle.tags().into_iter().next());
            if let Some(tag) = first_tag {
                win.panels().tags_panel.select_tag(&tag.tag);
            }
        }
        "quick-open" => {
            win.open_quick_open();
            win.panels().quick_open.set_query("Start");
        }
        "edit-find-completion" => {
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if !editing {
                win.switch_edit_mode();
            }
            win.find_open(false);
            let Some(path) = win.active_tab_path() else {
                return;
            };
            let (buffer, view, find) = {
                let st = win.state.borrow();
                let Some(tab) = st.tabs.get(&path) else {
                    return;
                };
                (
                    tab.edit_buffer.clone(),
                    tab.edit_view.clone(),
                    tab.find.clone(),
                )
            };
            find.set_query("Hortus");
            {
                let end = buffer.end_iter();
                buffer.place_cursor(&end);
                view.grab_focus();
            }
            buffer.begin_user_action();
            {
                let mut end = buffer.end_iter();
                buffer.insert(&mut end, "\n\n[[Start");
            }
            buffer.end_user_action();
        }
        "rename-links" => {
            let Some(path) = win.active_tab_path() else {
                return;
            };
            let Some(handle) = win.state.borrow().vault_handle() else {
                return;
            };
            let weak = Rc::downgrade(win);
            let scene_path = path.clone();
            let stem = Path::new(&path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("note")
                .to_string();
            let ext = Path::new(&path)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("md")
                .to_string();
            files::dialogs::prompt_rename(
                &win.window,
                handle,
                path,
                false,
                Some(format!("{stem}-改名预览.{ext}")),
                Rc::new(move |new_name, update_links| {
                    if let Some(w) = weak.upgrade() {
                        w.perform_rename(&scene_path, &new_name, update_links, false);
                    }
                }),
            );
        }
        "terminal-theme" => {
            win.left_split.set_show_sidebar(true);
            win.right_split.set_show_sidebar(true);
            win.panels()
                .terminal_host
                .open_shell_in_region(PanelRegion::Right);
            win.panels().terminal_host.apply_theme();
            let weak = Rc::downgrade(win);
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
                if let Some(w) = weak.upgrade()
                    && let Some(tid) = w.panels().terminal_host.tab_ids().first().copied()
                {
                    let demo_cmd = "printf '\\033[1;34mhortus\\033[0m \\033[32m✓\\033[0m theme-sync  \\033[33mwarn\\033[0m  \\033[31merr\\033[0m  \\033[35mtag\\033[0m  \\033[36minfo\\033[0m\\n'\n";
                    w.panels().terminal_host.feed_tab_command(tid, demo_cmd);
                }
            });
        }
        "codeblock-theme" => {
            win.left_split.set_show_sidebar(false);
            win.right_split.set_show_sidebar(false);
        }
        "live-preview" => {
            win.left_split.set_show_sidebar(false);
            win.right_split.set_show_sidebar(false);
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if !editing {
                win.switch_edit_mode();
            }
            if let Some(path) = win.active_tab_path()
                && let Some((buffer, view)) = win
                    .state
                    .borrow()
                    .tabs
                    .get(&path)
                    .map(|t| (t.edit_buffer.clone(), t.edit_view.clone()))
            {
                let full = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                let target_char = full
                    .find("正在编辑的这一行")
                    .or_else(|| full.find("**"))
                    .map(|b| full[..b].chars().count())
                    .unwrap_or(0);
                let iter = buffer.iter_at_offset(target_char as i32);
                buffer.place_cursor(&iter);
                view.grab_focus();
            }
        }
        "live-preview-blocks" | "live-preview-blocks-expanded" => {
            win.left_split.set_show_sidebar(false);
            win.right_split.set_show_sidebar(false);
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if !editing {
                win.switch_edit_mode();
            }
            if let Some(path) = win.active_tab_path()
                && let Some((buffer, view, blocks)) = win.state.borrow().tabs.get(&path).map(|t| {
                    (
                        t.edit_buffer.clone(),
                        t.edit_view.clone(),
                        t.live_preview_blocks.clone(),
                    )
                })
            {
                let start = buffer.start_iter();
                buffer.place_cursor(&start);
                view.grab_focus();
                blocks.reposition_now();
                if scene == "live-preview-blocks-expanded" {
                    let blocks_delayed = blocks.clone();
                    gtk4::glib::timeout_add_local_once(
                        std::time::Duration::from_millis(220),
                        move || {
                            let _ = blocks_delayed.enter_block_source_by_index(0);
                            blocks_delayed.reposition_now();
                        },
                    );
                } else {
                    let blocks_delayed = blocks.clone();
                    gtk4::glib::timeout_add_local_once(
                        std::time::Duration::from_millis(220),
                        move || {
                            blocks_delayed.reposition_now();
                        },
                    );
                }
            }
        }
        "typography-reading" => {
            win.left_split.set_show_sidebar(false);
            win.right_split.set_show_sidebar(false);
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if editing {
                win.switch_edit_mode();
            }
        }
        "typography-edit" | "typography-edit-active-list" => {
            win.left_split.set_show_sidebar(false);
            win.right_split.set_show_sidebar(false);
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if !editing {
                win.switch_edit_mode();
            }
            if let Some(path) = win.active_tab_path()
                && let Some((buffer, view, blocks)) = win.state.borrow().tabs.get(&path).map(|t| {
                    (
                        t.edit_buffer.clone(),
                        t.edit_view.clone(),
                        t.live_preview_blocks.clone(),
                    )
                })
            {
                let full = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                let needle = if scene == "typography-edit-active-list" {
                    "二级列表"
                } else {
                    "普通正文"
                };
                let target_char = full
                    .find(needle)
                    .map(|b| full[..b].chars().count())
                    .unwrap_or_else(|| full.chars().count());
                let iter = buffer.iter_at_offset(target_char as i32);
                buffer.place_cursor(&iter);
                view.grab_focus();
                blocks.reposition_now();
                let blocks_delayed = blocks.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(220),
                    move || {
                        blocks_delayed.reposition_now();
                    },
                );
            }
        }
        "l12-edit" | "l12-edit-expanded" => {
            win.left_split.set_show_sidebar(false);
            win.right_split.set_show_sidebar(false);
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if !editing {
                win.switch_edit_mode();
            }
            if let Some(path) = win.active_tab_path()
                && let Some((buffer, view, blocks)) = win.state.borrow().tabs.get(&path).map(|t| {
                    (
                        t.edit_buffer.clone(),
                        t.edit_view.clone(),
                        t.live_preview_blocks.clone(),
                    )
                })
            {
                let full = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                let target_char = if scene == "l12-edit-expanded" {
                    full.find("\\frac")
                        .or_else(|| full.find('$'))
                        .map(|b| full[..b].chars().count())
                        .unwrap_or(0)
                } else {
                    0
                };
                let iter = buffer.iter_at_offset(target_char as i32);
                buffer.place_cursor(&iter);
                view.grab_focus();
                blocks.reposition_now();
                let blocks_delayed = blocks.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(220),
                    move || {
                        blocks_delayed.reposition_now();
                    },
                );
            }
        }
        "l15-table-editing" | "l15-table-updated" => {
            win.left_split.set_show_sidebar(false);
            win.right_split.set_show_sidebar(false);
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if !editing {
                win.switch_edit_mode();
            }
            if let Some(path) = win.active_tab_path()
                && let Some((buffer, view, blocks)) = win.state.borrow().tabs.get(&path).map(|t| {
                    (
                        t.edit_buffer.clone(),
                        t.edit_view.clone(),
                        t.live_preview_blocks.clone(),
                    )
                })
            {
                let start = buffer.start_iter();
                buffer.place_cursor(&start);
                view.grab_focus();
                blocks.reposition_now();
                let is_updated = scene == "l15-table-updated";
                let blocks_delayed = blocks.clone();
                let weak_win = Rc::downgrade(win);
                let path_owned = path.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(240),
                    move || {
                        blocks_delayed.reposition_now();
                        let _ = blocks_delayed.activate_table_cell_by_table_index(0, 1, 1);
                        if is_updated {
                            blocks_delayed.trigger_table_action(
                                crate::editor::table_editor_model::TableAction::InsertRowBelow,
                            );
                            let set_cell = |r: usize, c: usize, txt: &str| {
                                let _ = blocks_delayed.activate_table_cell_by_table_index(0, r, c);
                                if let Some(tv) = blocks_delayed.active_table_text_view() {
                                    tv.buffer().set_text(txt);
                                }
                            };
                            set_cell(2, 0, "**增量行**");
                            set_cell(2, 1, "行内公式 $E = mc^2$ 与 `rust`");
                            set_cell(2, 2, "320");
                            blocks_delayed.trigger_table_action(
                                crate::editor::table_editor_model::TableAction::Align(
                                    crate::editor::table_editor_model::TableAlign::Center,
                                ),
                            );
                            blocks_delayed.commit_and_close_table_editor(true);
                            if let Some(w) = weak_win.upgrade() {
                                crate::editor::live_preview_blocks_sync::refresh_edit_blocks_now(
                                    &w,
                                    &path_owned,
                                );
                            }
                        }
                        blocks_delayed.reposition_now();
                    },
                );
            }
        }
        "l16-code-editing" | "l16-code-updated" => {
            win.left_split.set_show_sidebar(false);
            win.right_split.set_show_sidebar(false);
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if !editing {
                win.switch_edit_mode();
            }
            if let Some(path) = win.active_tab_path()
                && let Some((buffer, view, blocks)) = win.state.borrow().tabs.get(&path).map(|t| {
                    (
                        t.edit_buffer.clone(),
                        t.edit_view.clone(),
                        t.live_preview_blocks.clone(),
                    )
                })
            {
                let start = buffer.start_iter();
                buffer.place_cursor(&start);
                view.grab_focus();
                blocks.reposition_now();
                let is_updated = scene == "l16-code-updated";
                let blocks_delayed = blocks.clone();
                let weak_win = Rc::downgrade(win);
                let path_owned = path.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(240),
                    move || {
                        blocks_delayed.reposition_now();
                        let _ = blocks_delayed.activate_code_block_by_index(0, Some(0));
                        if let Some(tv) = blocks_delayed.active_code_text_view() {
                            let buf = tv.buffer();
                            let full_code = buf
                                .text(&buf.start_iter(), &buf.end_iter(), false)
                                .to_string();
                            let insert_off = full_code
                                .rfind("\n    total")
                                .or_else(|| full_code.rfind("\n}"))
                                .map(|b| full_code[..b].chars().count() as i32)
                                .unwrap_or_else(|| buf.char_count());
                            let it = buf.iter_at_offset(insert_off);
                            buf.place_cursor(&it);
                            buf.insert_at_cursor(
                                "\n    let status = \"ready\"; // 实时词法高亮\n    println!(\"{status}: {total}\");",
                            );
                        }
                        if is_updated {
                            blocks_delayed.commit_and_close_code_editor(true);
                            if let Some(w) = weak_win.upgrade() {
                                crate::editor::live_preview_blocks_sync::refresh_edit_blocks_now(
                                    &w,
                                    &path_owned,
                                );
                            }
                        }
                        blocks_delayed.reposition_now();
                    },
                );
            }
        }
        "l23-terminal-dark" => {
            win.left_split.set_show_sidebar(false);
            win.right_split.set_show_sidebar(true);
            win.panels()
                .terminal_host
                .open_shell_in_region(PanelRegion::Right);
            win.panels().terminal_host.apply_theme();
            let weak = Rc::downgrade(win);
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(380), move || {
                if let Some(w) = weak.upgrade()
                    && let Some(tid) = w.panels().terminal_host.tab_ids().first().copied()
                {
                    let cmd = concat!(
                        "clear && printf '",
                        "\\033[1;36m",
                        "  █████╗  \\033[0m  Hortus Terminal Monospace Verification\\n",
                        "\\033[1;36m",
                        " ██╔══██╗ \\033[0m  Equal-length 22-char column check:\\n",
                        "\\033[1;36m",
                        " ███████║ \\033[0m  |0123456789012345678901|  (ruler)\\n",
                        "\\033[1;36m",
                        " ██╔══██║ \\033[0m  |Hortus Native CLI 1.21|  (22 chars)\\n",
                        "\\033[1;36m",
                        " ██║  ██║ \\033[0m  |iiiiiiiiiiiiWWWWWWWWWW|  (22 chars)\\n",
                        "\\033[1;36m",
                        " ╚═╝  ╚═╝ \\033[0m  |il1I O0 mW {} [] () =>|  (22 chars)\\n\\n",
                        "\\033[32m ▄▀▄▀▄▀▄▀▄▀  ███  ▀▄▀  ███  ▄▀▄▀▄▀▄▀▄▀\\033[0m\\n\\n",
                        "  Key         | Value               | 中文对齐说明\\n",
                        "  ------------+---------------------+------------------\\n",
                        "  Font        | True Monospace      | 等宽网格与方块端正\\n",
                        "  Zoom        | Ctrl+= / - / 0      | 终端内快捷缩放\\n",
                        "'\n"
                    );
                    let _ = w.panels().terminal_host.feed_tab_command(tid, cmd);
                }
            });
        }
        "l23-terminal-code-light" => {
            win.left_split.set_show_sidebar(true);
            win.right_split.set_show_sidebar(true);
            win.panels()
                .terminal_host
                .open_shell_in_region(PanelRegion::Right);
            win.panels().terminal_host.apply_theme();
            let weak = Rc::downgrade(win);
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(380), move || {
                if let Some(w) = weak.upgrade()
                    && let Some(tid) = w.panels().terminal_host.tab_ids().first().copied()
                {
                    let cmd = concat!(
                        "clear && printf '",
                        "\\033[1;34m$ hortus check-monospace\\033[0m\\n",
                        "  |01234567890123456789|  ruler\\n",
                        "  |il1I O0 mW {} [] => |  glyphs\\n",
                        "  |▀▄█ ▀▄█ ▀▄█ ▀▄█ ▀▄█ |  blocks\\n",
                        "  |状态: 等宽字体一致  |  OK\\n",
                        "'\n"
                    );
                    let _ = w.panels().terminal_host.feed_tab_command(tid, cmd);
                }
            });
        }
        "l23-settings-terminal-font" => {
            win.open_settings_dialog(Some(crate::settings::SettingsPage::Terminal));
        }
        "l25-settings-appearance-fonts" => {
            win.open_settings_dialog(Some(crate::settings::SettingsPage::Appearance));
        }
        "settings-agent" => {
            win.open_settings_dialog(Some(crate::settings::SettingsPage::Agent));
        }
        "l24-standalone-outline" if win.is_standalone() => {
            win.right_split.set_show_sidebar(true);
            win.sync_standalone_chrome_ui();
        }
        "l26-folder-live-preview-light" => {
            win.left_split.set_show_sidebar(true);
            win.right_split.set_show_sidebar(true);
            win.panels()
                .terminal_host
                .open_shell_in_region(PanelRegion::Right);
            win.panels().terminal_host.apply_theme();
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if !editing {
                win.switch_edit_mode();
            }
            if let Some(path) = win.active_tab_path()
                && let Some((buffer, view, blocks)) = win.state.borrow().tabs.get(&path).map(|t| {
                    (
                        t.edit_buffer.clone(),
                        t.edit_view.clone(),
                        t.live_preview_blocks.clone(),
                    )
                })
            {
                let full = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                let target_char = full
                    .find("**")
                    .map(|b| full[..b].chars().count() + 3)
                    .unwrap_or(0);
                let iter = buffer.iter_at_offset(target_char as i32);
                buffer.place_cursor(&iter);
                view.grab_focus();
                blocks.reposition_now();
                win.sync_format_toolbar_for_tab(&path, true);
            }
            let weak = Rc::downgrade(win);
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(320), move || {
                if let Some(w) = weak.upgrade() {
                    if let Some(tid) = w.panels().terminal_host.tab_ids().first().copied() {
                        let cmd = "export PS1='$ ' && clear && printf '\\033[1;34mhortus\\033[0m  workspace ready · Live Preview + Bottom Format Toolbar\\n'\n";
                        let _ = w.panels().terminal_host.feed_tab_command(tid, cmd);
                    }
                    if let Some(path) = w.active_tab_path() {
                        w.sync_format_toolbar_for_tab(&path, true);
                    }
                }
            });
        }
        "l26-folder-source-mode-dark" => {
            win.left_split.set_show_sidebar(true);
            win.right_split.set_show_sidebar(false);
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if !editing {
                win.switch_edit_mode();
            }
            let is_source = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.source_mode);
            if !is_source {
                win.toggle_source_mode();
            }
            if let Some(path) = win.active_tab_path()
                && let Some((buffer, view)) = win
                    .state
                    .borrow()
                    .tabs
                    .get(&path)
                    .map(|t| (t.edit_buffer.clone(), t.edit_view.clone()))
            {
                let full = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                let target_char = full
                    .find("## ")
                    .map(|b| full[..b].chars().count() + 4)
                    .unwrap_or(0);
                let iter = buffer.iter_at_offset(target_char as i32);
                buffer.place_cursor(&iter);
                view.grab_focus();
                win.sync_format_toolbar_for_tab(&path, true);
            }
        }
        "l26-standalone-narrow-overflow-light" if win.is_standalone() => {
            win.right_split.set_show_sidebar(true);
            win.sync_standalone_chrome_ui();
            if let Some(path) = win.active_tab_path()
                && let Some((buffer, view)) = win
                    .state
                    .borrow()
                    .tabs
                    .get(&path)
                    .map(|t| (t.edit_buffer.clone(), t.edit_view.clone()))
            {
                let full = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                let target_char = full
                    .find("**")
                    .map(|b| full[..b].chars().count() + 3)
                    .unwrap_or(0);
                let iter = buffer.iter_at_offset(target_char as i32);
                buffer.place_cursor(&iter);
                view.grab_focus();
                win.sync_format_toolbar_for_tab(&path, true);
            }
        }
        "l26-table-cell-inline-editing" => {
            win.left_split.set_show_sidebar(false);
            win.right_split.set_show_sidebar(false);
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if !editing {
                win.switch_edit_mode();
            }
            if let Some(path) = win.active_tab_path()
                && let Some((buffer, view, blocks)) = win.state.borrow().tabs.get(&path).map(|t| {
                    (
                        t.edit_buffer.clone(),
                        t.edit_view.clone(),
                        t.live_preview_blocks.clone(),
                    )
                })
            {
                let start = buffer.start_iter();
                buffer.place_cursor(&start);
                view.grab_focus();
                blocks.reposition_now();
                let blocks_delayed = blocks.clone();
                let weak_win = Rc::downgrade(win);
                let path_owned = path.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(260),
                    move || {
                        blocks_delayed.reposition_now();
                        let _ = blocks_delayed.activate_table_cell_by_table_index(0, 1, 1);
                        if let Some(tv) = blocks_delayed.active_table_text_view() {
                            let buf = tv.buffer();
                            let txt = buf
                                .text(&buf.start_iter(), &buf.end_iter(), true)
                                .to_string();
                            if let Some(b) = txt.find("**") {
                                let off = txt[..b].chars().count() + 3;
                                let it = buf.iter_at_offset(off as i32);
                                buf.place_cursor(&it);
                            }
                            tv.grab_focus();
                        }
                        if let Some(w) = weak_win.upgrade() {
                            w.sync_format_toolbar_for_tab(&path_owned, true);
                        }
                        blocks_delayed.reposition_now();
                    },
                );
            }
        }
        "l26-disabled-guard-in-code-block" => {
            win.left_split.set_show_sidebar(false);
            win.right_split.set_show_sidebar(false);
            let editing = win
                .state
                .borrow()
                .tabs
                .get(&win.active_tab_path().unwrap_or_default())
                .is_some_and(|tab| tab.editing);
            if !editing {
                win.switch_edit_mode();
            }
            if let Some(path) = win.active_tab_path()
                && let Some((buffer, view, blocks)) = win.state.borrow().tabs.get(&path).map(|t| {
                    (
                        t.edit_buffer.clone(),
                        t.edit_view.clone(),
                        t.live_preview_blocks.clone(),
                    )
                })
            {
                let start = buffer.start_iter();
                buffer.place_cursor(&start);
                view.grab_focus();
                blocks.reposition_now();
                let blocks_delayed = blocks.clone();
                let weak_win = Rc::downgrade(win);
                let path_owned = path.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(260),
                    move || {
                        blocks_delayed.reposition_now();
                        let _ = blocks_delayed.activate_code_block_by_index(0, Some(6));
                        if let Some(w) = weak_win.upgrade() {
                            w.sync_format_toolbar_for_tab(&path_owned, true);
                        }
                        blocks_delayed.reposition_now();
                    },
                );
            }
        }
        "readme-workspace" => {
            win.left_split.set_show_sidebar(true);
            win.right_split.set_show_sidebar(true);
            win.apply_sidebar_widths(240.0, 240.0);
            win.activate_static_tool(StaticToolKind::Files);
            win.panels()
                .vault_tree
                .select_path("Learning/Study loop.md");
            win.panels()
                .vault_tree
                .select_path("Markdown field guide.md");

            let right_dock = &win.panels().tool_dock;
            win.activate_static_tool(StaticToolKind::Outline);
            if right_dock.selected_tabs(PanelRegion::Right).len() < 2 {
                let _ =
                    right_dock.split_tab(crate::dock::DockTabId::Static(StaticToolKind::Outline));
            }

            let left_pane_id = win.center_splits.panes.borrow()[0].id;
            let guide_page = win
                .state
                .borrow()
                .tabs
                .get("Markdown field guide.md")
                .map(|tab| tab.page.clone());
            let study_page = win
                .state
                .borrow()
                .tabs
                .get("Learning/Study loop.md")
                .map(|tab| tab.page.clone());

            if let Some(ref guide) = guide_page {
                win.select_note_page(guide);
            }
            if let Some(ref study) = study_page {
                let study_editing = win
                    .state
                    .borrow()
                    .tabs
                    .get("Learning/Study loop.md")
                    .is_some_and(|tab| tab.editing);
                if study_editing {
                    win.select_note_page(study);
                    win.switch_edit_mode();
                }
                win.split_note_page(study, left_pane_id);
            }

            win.focus_note_pane(left_pane_id);
            if let Some(ref guide) = guide_page {
                win.select_note_page(guide);
            }
            let guide_editing = win
                .state
                .borrow()
                .tabs
                .get("Markdown field guide.md")
                .is_some_and(|tab| tab.editing);
            if !guide_editing {
                win.switch_edit_mode();
            }
            if let Some((buffer, view, blocks)) = win
                .state
                .borrow()
                .tabs
                .get("Markdown field guide.md")
                .map(|tab| {
                    (
                        tab.edit_buffer.clone(),
                        tab.edit_view.clone(),
                        tab.live_preview_blocks.clone(),
                    )
                })
            {
                let full = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                let target_char = full
                    .find("**bold**")
                    .map(|b| full[..b].chars().count() + 3)
                    .unwrap_or(0);
                let iter = buffer.iter_at_offset(target_char as i32);
                buffer.place_cursor(&iter);
                view.grab_focus();
                blocks.reposition_now();
                let blocks_delayed = blocks.clone();
                let weak_win = Rc::downgrade(win);
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(260),
                    move || {
                        blocks_delayed.reposition_now();
                        if let Some(w) = weak_win.upgrade() {
                            w.apply_sidebar_widths(240.0, 240.0);
                            w.refresh_backlinks(true);
                        }
                    },
                );
            }
            win.refresh_backlinks(true);
        }
        "site-linux-standard" | "site-linux-sidebar" => {
            let split_right = scene == "site-linux-sidebar";
            win.left_split.set_show_sidebar(true);
            win.right_split.set_show_sidebar(true);
            win.apply_sidebar_widths(240.0, 240.0);
            win.activate_static_tool(StaticToolKind::Files);
            win.panels()
                .vault_tree
                .select_path("Markdown field guide.md");

            let right_dock = &win.panels().tool_dock;
            win.activate_static_tool(StaticToolKind::Outline);
            if split_right && right_dock.selected_tabs(PanelRegion::Right).len() < 2 {
                let _ =
                    right_dock.split_tab(crate::dock::DockTabId::Static(StaticToolKind::Outline));
            }

            let guide_page = win
                .state
                .borrow()
                .tabs
                .get("Markdown field guide.md")
                .map(|tab| tab.page.clone());
            if let Some(guide_page) = guide_page {
                win.select_note_page(&guide_page);
            }
            let guide_editing = win
                .state
                .borrow()
                .tabs
                .get("Markdown field guide.md")
                .is_some_and(|tab| tab.editing);
            if guide_editing {
                win.switch_edit_mode();
            }
            let reading = win
                .state
                .borrow()
                .tabs
                .get("Markdown field guide.md")
                .and_then(|tab| tab.reading.clone());
            if let Some(reading) = reading {
                reading.scroll_fraction(0.0);
            }
            if split_right {
                win.refresh_backlinks(true);
            }
            let weak_win = Rc::downgrade(win);
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(240), move || {
                if let Some(w) = weak_win.upgrade() {
                    w.apply_sidebar_widths(240.0, 240.0);
                    if split_right {
                        w.refresh_backlinks(true);
                    }
                }
            });
        }
        "site-linux-split" => {
            win.left_split.set_show_sidebar(true);
            win.right_split.set_show_sidebar(true);
            win.apply_sidebar_widths(240.0, 240.0);
            win.activate_static_tool(StaticToolKind::Files);
            win.panels()
                .vault_tree
                .select_path("Markdown field guide.md");
            win.activate_static_tool(StaticToolKind::Outline);

            let left_pane_id = win.center_splits.panes.borrow()[0].id;
            let guide_page = win
                .state
                .borrow()
                .tabs
                .get("Markdown field guide.md")
                .map(|tab| tab.page.clone());
            let study_page = win
                .state
                .borrow()
                .tabs
                .get("Learning/Study loop.md")
                .map(|tab| tab.page.clone());

            if let Some(ref guide) = guide_page {
                win.select_note_page(guide);
            }
            if let Some(ref study) = study_page {
                let study_editing = win
                    .state
                    .borrow()
                    .tabs
                    .get("Learning/Study loop.md")
                    .is_some_and(|tab| tab.editing);
                if study_editing {
                    win.select_note_page(study);
                    win.switch_edit_mode();
                }
                win.split_note_page(study, left_pane_id);
            }

            win.focus_note_pane(left_pane_id);
            if let Some(ref guide) = guide_page {
                win.select_note_page(guide);
            }
            let guide_editing = win
                .state
                .borrow()
                .tabs
                .get("Markdown field guide.md")
                .is_some_and(|tab| tab.editing);
            if !guide_editing {
                win.switch_edit_mode();
            }
            let edit_parts = win
                .state
                .borrow()
                .tabs
                .get("Markdown field guide.md")
                .map(|tab| {
                    (
                        tab.edit_buffer.clone(),
                        tab.edit_view.clone(),
                        tab.live_preview_blocks.clone(),
                    )
                });
            if let Some((buffer, view, blocks)) = edit_parts {
                let full = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                let target_char = full
                    .find("**bold**")
                    .map(|b| full[..b].chars().count() + 3)
                    .unwrap_or(0);
                let iter = buffer.iter_at_offset(target_char as i32);
                buffer.place_cursor(&iter);
                view.grab_focus();
                blocks.reposition_now();
                win.sync_format_toolbar_for_tab("Markdown field guide.md", true);
                let blocks_delayed = blocks.clone();
                let weak_win = Rc::downgrade(win);
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(260),
                    move || {
                        blocks_delayed.reposition_now();
                        if let Some(w) = weak_win.upgrade() {
                            w.apply_sidebar_widths(240.0, 240.0);
                            w.sync_format_toolbar_for_tab("Markdown field guide.md", true);
                        }
                    },
                );
            }
        }
        "site-linux-standalone" if win.state.borrow().standalone.is_some() => {
            win.right_split.set_show_sidebar(false);
            win.sync_standalone_chrome_ui();
            let active_path = win.active_tab_path();
            let editing = active_path.as_deref().is_some_and(|p| {
                win.state
                    .borrow()
                    .tabs
                    .get(p)
                    .is_some_and(|tab| tab.editing)
            });
            if !editing {
                win.switch_edit_mode();
            }
            let is_source = active_path.as_deref().is_some_and(|p| {
                win.state
                    .borrow()
                    .tabs
                    .get(p)
                    .is_some_and(|tab| tab.source_mode)
            });
            if is_source {
                win.toggle_source_mode();
            }
            if let Some(path) = active_path {
                let edit_parts = win.state.borrow().tabs.get(&path).map(|t| {
                    (
                        t.edit_buffer.clone(),
                        t.edit_view.clone(),
                        t.live_preview_blocks.clone(),
                    )
                });
                if let Some((buffer, view, blocks)) = edit_parts {
                    let start = buffer.start_iter();
                    buffer.place_cursor(&start);
                    view.grab_focus();
                    blocks.reposition_now();
                    win.sync_format_toolbar_for_tab(&path, true);
                    let blocks_delayed = blocks.clone();
                    let weak_win = Rc::downgrade(win);
                    let path_owned = path.clone();
                    gtk4::glib::timeout_add_local_once(
                        std::time::Duration::from_millis(260),
                        move || {
                            blocks_delayed.reposition_now();
                            if let Some(w) = weak_win.upgrade() {
                                w.sync_format_toolbar_for_tab(&path_owned, true);
                            }
                        },
                    );
                }
            }
        }
        _ => {}
    }
}

pub fn capture_scene_pngs(win: &WindowInner, output_path: &Path) -> Result<Vec<PathBuf>, String> {
    if matches!(
        win.options.edit_knowledge_scene.as_deref(),
        Some("terminal-theme" | "l23-terminal-dark" | "l23-terminal-code-light")
    ) {
        for tid in win.panels().terminal_host.tab_ids() {
            if let Some(snap) = win.panels().terminal_host.tab_snapshot(tid) {
                println!("HORTUS_TERMINAL_THEME_METRICS={snap}");
            }
        }
    }
    if win.options.edit_knowledge_scene.as_deref() == Some("codeblock-theme") {
        let ctx = crate::platform::style::ThemeContext::current();
        println!(
            "HORTUS_CODEBLOCK_THEME_METRICS={}",
            crate::render::code_block::format_contrast_report(ctx)
        );
    }
    if matches!(
        win.options.edit_knowledge_scene.as_deref(),
        Some("l23-settings-terminal-font" | "l25-settings-appearance-fonts" | "settings-agent")
    ) {
        let own: gtk4::Window = win.window.clone().upcast();
        for widget in gtk4::Window::list_toplevels() {
            if let Ok(window) = widget.downcast::<gtk4::Window>()
                && window != own
                && window.is_visible()
            {
                capture_widget_png(&window, output_path)?;
                return Ok(vec![output_path.to_path_buf()]);
            }
        }
    }
    if matches!(
        win.options.edit_knowledge_scene.as_deref(),
        Some(
            "readme-workspace"
                | "site-linux-standard"
                | "site-linux-split"
                | "site-linux-sidebar"
                | "site-linux-standalone"
        )
    ) {
        win.capture_rounded_window_png(output_path)?;
        return Ok(vec![output_path.to_path_buf()]);
    } else {
        win.capture_window_png(output_path)?;
    }
    let mut saved = vec![output_path.to_path_buf()];
    let own: gtk4::Window = win.window.clone().upcast();
    let stem = output_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("scene");
    let mut index = 0usize;
    for widget in gtk4::Window::list_toplevels() {
        let Ok(window) = widget.downcast::<gtk4::Window>() else {
            continue;
        };
        if window == own || !window.is_visible() {
            continue;
        }
        index += 1;
        let path = output_path.with_file_name(format!("{stem}-dialog{index}.png"));
        if capture_widget_png(&window, &path).is_ok() {
            saved.push(path);
        }
    }
    Ok(saved)
}
