// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 窗口级串行指令：将 GTK 回调与跨模块动作收敛到单一非重入队列。

use super::source_nav::SourceLink;
use crate::core::{ColorSchemeChoice, PanelRegion, StaticToolKind};
use crate::dock::DockTabId;
use crate::services::{ConfigSnapshot, VaultRenameEvent};
use crate::settings::SettingsPage;
use crate::window::reading_dblclick::ReadingDoubleClickRequest;
use crate::window::shell::WindowInner;
use crate::window::state::NoteNavTarget;
use hortus_ffi::SaveChoice;
use libadwaita as adw;
use std::rc::Rc;

pub enum WindowCommand {
    OpenNote {
        relpath: String,
        target: Option<NoteNavTarget>,
    },
    FollowSourceLink {
        source_note: String,
        link: SourceLink,
    },
    ResolveWikilink {
        source_note: String,
        raw_target: String,
        heading: Option<String>,
    },
    RelayoutTab {
        tab_id: u64,
        avail_w: i32,
    },
    SwitchActiveEditMode,
    ToggleSourceMode,
    ReadingDoubleClick(ReadingDoubleClickRequest),
    OpenFocus {
        note_path: String,
        ordinal: u32,
    },
    OpenTagFromReading(String),
    FocusSearchPanel,
    OpenQuickOpen,
    SaveNote {
        path: String,
        choice: SaveChoice,
        announce: bool,
    },
    DockNewShell(PanelRegion),
    DockAddTool {
        region: PanelRegion,
        tool: StaticToolKind,
    },
    DockMoveTab {
        tab_id: DockTabId,
        region: PanelRegion,
    },
    DockCloseTab(DockTabId),
    CloseTabPage(adw::TabPage),
    CloseAllTabs,
    CloseOtherTabs(adw::TabPage),
    ApplyColorScheme(ColorSchemeChoice),
    NewWindow,
    OpenSettings(Option<SettingsPage>),
    OpenAgentPanel,
    SendPathToTerminal,
    SendSelectionToTerminal,
    ConfigChanged(Box<ConfigSnapshot>),
    ExternalVaultRefresh(Vec<String>),
    ExternalVaultRename(Vec<VaultRenameEvent>),
    StandaloneFileChanged,
    OpenContainingFolder,
    OpenFileDialog,
}

impl WindowInner {
    pub fn send_command(self: &Rc<Self>, cmd: WindowCommand) {
        if self.state.borrow().disposing {
            return;
        }
        self.commands
            .dispatch(cmd, |item| self.handle_command(item));
    }

    fn handle_command(self: &Rc<Self>, cmd: WindowCommand) {
        match cmd {
            WindowCommand::OpenNote { relpath, target } => self.open_note_target(&relpath, target),
            WindowCommand::FollowSourceLink { source_note, link } => {
                self.follow_source_link(&source_note, link)
            }
            WindowCommand::ResolveWikilink {
                source_note,
                raw_target,
                heading,
            } => self.follow_source_link(
                &source_note,
                SourceLink::Wiki {
                    target: raw_target,
                    heading,
                },
            ),
            WindowCommand::RelayoutTab { tab_id, avail_w } => {
                self.apply_tab_relayout_width(tab_id, avail_w)
            }
            WindowCommand::SwitchActiveEditMode => self.switch_edit_mode(),
            WindowCommand::ToggleSourceMode => self.toggle_source_mode(),
            WindowCommand::ReadingDoubleClick(req) => self.handle_reading_double_click(req),
            WindowCommand::OpenFocus { note_path, ordinal } => {
                self.open_focus_mode(&note_path, ordinal)
            }
            WindowCommand::OpenTagFromReading(tag) => self.open_tag_from_reading(&tag),
            WindowCommand::FocusSearchPanel => self.focus_search_panel(),
            WindowCommand::OpenQuickOpen => self.open_quick_open(),
            WindowCommand::SaveNote {
                path,
                choice,
                announce,
            } => self.request_save(&path, choice, announce),
            WindowCommand::DockNewShell(region) => {
                self.panels().terminal_host.open_shell_in_region(region);
            }
            WindowCommand::DockAddTool { region, tool } => {
                self.panels()
                    .tool_dock
                    .open_or_move_static_tool(tool, region, true);
            }
            WindowCommand::DockMoveTab { tab_id, region } => {
                self.panels().tool_dock.move_tab(tab_id, region);
                if let DockTabId::Static(tool) = tab_id {
                    self.show_toast(&crate::i18n::fmt2(
                        crate::i18n::Key::ToastMovedTool,
                        tool.title(),
                        region.title(),
                    ));
                }
            }
            WindowCommand::DockCloseTab(tab_id) => self.panels().tool_dock.close_tab(tab_id),
            WindowCommand::CloseTabPage(page) => self.request_close_tab(page),
            WindowCommand::CloseAllTabs => self.request_close_all_tabs(),
            WindowCommand::CloseOtherTabs(page) => self.request_close_other_tabs(page),
            WindowCommand::ApplyColorScheme(scheme) => self.apply_color_scheme_and_sync(scheme),
            WindowCommand::NewWindow => self.open_new_window(),
            WindowCommand::OpenSettings(page) => self.open_settings_dialog(page),
            WindowCommand::OpenAgentPanel => {
                if !self.is_standalone() {
                    self.activate_static_tool(StaticToolKind::Agent);
                    self.panels().agent_panel.focus_input();
                }
            }
            WindowCommand::SendPathToTerminal => self.send_path_to_terminal(),
            WindowCommand::SendSelectionToTerminal => self.send_selection_to_terminal(),
            WindowCommand::ConfigChanged(cfg) => self.apply_config_update(&cfg),
            WindowCommand::ExternalVaultRefresh(paths) => {
                self.handle_external_vault_refresh(&paths)
            }
            WindowCommand::ExternalVaultRename(renames) => {
                self.handle_external_vault_rename(&renames)
            }
            WindowCommand::StandaloneFileChanged => self.handle_standalone_file_changed(),
            WindowCommand::OpenContainingFolder => self.request_open_containing_folder(),
            WindowCommand::OpenFileDialog => self.prompt_open_file(),
        }
    }
}
