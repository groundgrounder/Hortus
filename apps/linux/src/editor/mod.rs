// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

pub mod code_block_editor;
#[cfg(test)]
mod code_block_editor_tests;
pub mod completion;
pub mod findbar;
pub mod format_toolbar;
#[cfg(test)]
mod l19a_pointer_ime_tests;
#[cfg(test)]
pub(crate) mod l19a_xtest_helper;
#[cfg(test)]
mod l31_edit_b_tests;
#[cfg(test)]
mod l31_long_doc_stability_tests;
pub mod live_preview;
pub mod live_preview_blocks;
pub mod live_preview_blocks_sync;
#[cfg(test)]
mod live_preview_blocks_tests;
pub mod live_preview_math;
pub mod live_preview_overlay;
pub mod save_sync;
pub mod session_controller;
pub mod table_editor;
pub mod table_editor_model;
#[cfg(test)]
mod table_editor_tests;

pub(crate) mod viewport_anchor;

pub use completion::LinkCompletion;
pub use findbar::FindBar;
pub use format_toolbar::FormatToolbar;
pub use live_preview::LivePreviewController;
pub use live_preview_blocks::LivePreviewBlocksController;
pub use session_controller::EditState;
