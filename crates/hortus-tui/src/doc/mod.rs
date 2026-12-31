// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Document session, shared Markdown block scanning, editing helpers, and visual layout.

pub mod blocks;
pub mod cache;
mod cursor_landing;
pub mod edit_blocks;
mod edit_table;
pub mod layout;
pub mod session;
mod session_io;
pub(crate) mod staging;
pub mod undo;

pub use cache::{LineRole, ParsedDoc};
pub use session::DocSession;

use cache::{
    compute_line_starts, source_pos_to_utf16_with_starts, utf16_to_source_pos_with_starts,
};
use hortus_vault::note::WriteFailure;
use std::io;
use std::path::PathBuf;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Read,
    Edit,
    Source,
}

impl Mode {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "read" | "reading" => Ok(Self::Read),
            "edit" | "live" => Ok(Self::Edit),
            "source" | "src" => Ok(Self::Source),
            other => Err(format!(
                "invalid --mode value {other}; expected read, edit, or source"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SourcePos {
    pub line: usize,
    pub byte_col: usize,
}

/// Visual segment affinity at soft-wrap byte boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum WrapAffinity {
    #[default]
    Downstream,
    Upstream,
}

/// Unified identifier for collapsible source drawers in `Edit` mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DrawerId {
    Diagram(usize),
    Math(usize),
    Frontmatter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingTableSpace {
    pub table_start_line: usize,
    pub row: usize,
    pub col: usize,
    pub leading: usize,
    pub trailing: usize,
}

#[derive(Clone, Debug)]
pub enum SessionScope {
    Folder {
        root: PathBuf,
        root_id: Option<staging::DirIdentity>,
    },
    Standalone {
        canonical_path: PathBuf,
        display_path: PathBuf,
    },
}

#[derive(Debug)]
pub enum SaveError {
    Changed,
    Missing,
    TooLarge,
    Io(io::Error),
}

impl From<WriteFailure> for SaveError {
    fn from(value: WriteFailure) -> Self {
        match value {
            WriteFailure::Changed => Self::Changed,
            WriteFailure::Missing => Self::Missing,
            WriteFailure::Io(err) => Self::Io(err),
        }
    }
}

pub fn snap_to_grapheme_boundary(line: &str, byte_col: usize) -> usize {
    let target = byte_col.min(line.len());
    if target == line.len() {
        return line.len();
    }
    line.grapheme_indices(true)
        .take_while(|(idx, _)| *idx <= target)
        .last()
        .map_or(0, |(idx, _)| idx)
}

pub fn prev_grapheme_boundary(line: &str, byte_col: usize) -> usize {
    let target = byte_col.min(line.len());
    line.grapheme_indices(true)
        .take_while(|(idx, _)| *idx < target)
        .last()
        .map_or(0, |(idx, _)| idx)
}

pub fn next_grapheme_boundary(line: &str, byte_col: usize) -> usize {
    let target = byte_col.min(line.len());
    for (idx, g) in line.grapheme_indices(true) {
        if idx == target {
            return idx + g.len();
        }
        if idx > target {
            return idx;
        }
    }
    line.len()
}

pub fn source_pos_to_utf16(text: &str, pos: SourcePos) -> usize {
    let (byte_starts, u16_starts, total_u16_len) = compute_line_starts(text);
    source_pos_to_utf16_with_starts(text, &byte_starts, &u16_starts, total_u16_len, pos)
}

pub fn utf16_to_source_pos(text: &str, target_u16: usize) -> SourcePos {
    let (byte_starts, u16_starts, _) = compute_line_starts(text);
    utf16_to_source_pos_with_starts(text, &byte_starts, &u16_starts, target_u16)
}
