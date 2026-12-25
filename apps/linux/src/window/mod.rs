// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

pub mod actions;
pub(crate) mod center_split;
pub mod commands;
pub mod edit_sync;
pub mod file_ops;
pub mod format_toolbar;
pub mod menu;
pub mod mode_anchor;
pub mod open_router;
pub mod outline;
pub mod reading_dblclick;
pub mod reading_layout;
pub mod reload_sync;
pub mod save_notice;
pub mod session;
pub mod shell;
pub mod sidebar_resize;
pub mod source_mode;
pub(crate) mod source_nav;
pub mod standalone;
pub mod state;
pub mod tab_manager;
pub mod tab_overview;
mod tab_overview_overlay;
pub mod terminal_agent;
mod topbar_chrome;
pub mod vault_lifecycle;

#[cfg(test)]
mod audit_l17b_lifecycle_tests;
#[cfg(test)]
mod audit_l17b_sync_tests;
#[cfg(test)]
mod l19a_source_mode_tests;
#[cfg(test)]
mod l19b_media_embed_tests;
#[cfg(test)]
mod l19b_reading_dblclick_tests;
#[cfg(test)]
mod l19b_zero_jump_tests;
#[cfg(test)]
pub(crate) mod l20b_chrome_focus_tests;
#[cfg(test)]
mod l21_plain_text_tests;
#[cfg(test)]
mod l22_tab_overview_tests;
#[cfg(test)]
mod l23_monospace_terminal_tests;
#[cfg(test)]
mod l24_standalone_mode_tests;
#[cfg(test)]
mod l25_custom_fonts_tests;
#[cfg(test)]
mod l26_format_toolbar_guards_tests;
#[cfg(test)]
mod l26_format_toolbar_tests;
#[cfg(test)]
mod l27a_agent_panel_tests;
#[cfg(test)]
mod l27b_agent_rendering_tests;
#[cfg(test)]
mod l29a_settings_resilience_guard_tests;
#[cfg(test)]
mod l29b_agent_controls_resume_tests;
#[cfg(test)]
mod l30_shell_readonly_source_tests;
#[cfg(test)]
mod l30c_agent_hardening_tests;
#[cfg(test)]
mod l31_pre_a_lifecycle_tests;
#[cfg(test)]
mod l31_pre_a_safety_tests;

#[cfg(test)]
mod l31a_topbar_splits_tests;
#[cfg(test)]
mod l31b_note_splits_tests;
#[cfg(test)]
mod l32_source_nav_tests;
#[cfg(test)]
mod l33a_agent_cli_presets_probe_tests;
#[cfg(test)]
mod l33b_agent_history_management_tests;
#[cfg(test)]
mod l34a_agent_api_settings_tests;
#[cfg(test)]
mod l34b_agent_api_panel_tests;
#[cfg(test)]
mod lnx_160a_regression_tests;
#[cfg(test)]
mod lnx_160b_regression_tests;

pub use shell::HortusWindow;
