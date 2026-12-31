// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Thin re-export of the shared lossless GFM table model in `hortus-document`.

pub use hortus_document::table_model::{
    TableAction, TableAlign, TableEditorModel, escape_cell_for_padded_gfm, source_cell_span,
};
#[cfg(test)]
pub use hortus_document::table_model::{escape_cell_for_gfm, source_width};
