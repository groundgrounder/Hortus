// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

pub mod body_font;
pub mod callout;
pub mod fonts;
pub mod format_icons;
pub mod frontmatter;
pub mod icons;
pub mod list_markers;
pub mod monospace;
pub mod pangocairo;
pub mod plain_text;
pub mod source_styles;
pub mod style;
pub mod syntax_tags;
pub mod typography;
pub mod viewport;

pub use viewport::{
    HortusEditHost, HortusReadingViewport, READING_COLUMN_MAX_WIDTH, effective_reading_column_width,
};
