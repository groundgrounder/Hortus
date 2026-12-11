// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

pub mod async_bus;
pub mod cli;
pub mod model;
pub mod text;

pub use async_bus::{CommandQueue, NotifyQueue};
pub use cli::CliOptions;
#[cfg(test)]
pub use model::is_markdown_path;
pub use model::{
    APP_ID, APP_VERSION, ColorSchemeChoice, FileKind, PanelRegion, StaticToolKind, TreeEntryItem,
    effective_syntax_language, file_kind_for_path, is_mmd_path, is_note_file_name,
    is_plain_text_path, is_supported_file_name, resolve_standalone_syntax_language,
    session_file_kind, sort_tree_entries, syntax_language_for_path,
};
pub use text::{
    Utf16Mapper, decode_source_styles, find_char_ranges, line_list_continuation,
    normalize_line_endings, task_checkbox_char_toggle_at, task_toggle_at,
    utf16_offset_to_char_offset,
};
