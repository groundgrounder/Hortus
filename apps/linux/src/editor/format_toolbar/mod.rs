// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态原生底部格式工具栏（纯函数策略/状态/响应式分区、共享缓冲补丁与 GTK4 控件）。

mod apply;
mod model;
mod widget;

pub use apply::{apply_format_to_buffer, buffer_selection_chars, compute_format_context_for_chars};
#[cfg(test)]
pub use model::{
    ALL_FORMAT_ACTIONS, ALL_TOP_LEVEL_CONTROLS, FORMAT_TOOLBAR_HEIGHT_PX, FormatToolbarControl,
    FormatToolbarLayout, HEADING_MENU_ACTIONS, INLINE_FORMAT_ACTIONS,
};
pub use model::{FormatToolbarPolicy, FormatToolbarState};
pub use widget::FormatToolbar;
