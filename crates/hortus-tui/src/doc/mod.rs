// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Document session, shared Markdown block scanning, editing helpers, and visual layout.

pub mod blocks;
pub mod edit_blocks;
pub mod layout;
pub mod session;
pub mod undo;

pub use session::DocSession;

use hortus_vault::FileKind;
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
    },
    Standalone {
        canonical_path: PathBuf,
        display_path: PathBuf,
        kind: FileKind,
    },
}

#[derive(Debug)]
pub enum SaveError {
    Changed,
    Missing,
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
    let mut offset_u16 = 0;
    for (idx, line) in text.split('\n').enumerate() {
        if idx == pos.line {
            let b = snap_to_grapheme_boundary(line, pos.byte_col);
            return offset_u16 + line[..b].encode_utf16().count();
        }
        offset_u16 += line.encode_utf16().count() + 1;
    }
    text.encode_utf16().count()
}

pub fn utf16_to_source_pos(text: &str, target_u16: usize) -> SourcePos {
    let mut acc_u16 = 0;
    let lines: Vec<&str> = text.split('\n').collect();
    for (line_idx, line) in lines.iter().enumerate() {
        let line_u16 = line.encode_utf16().count();
        if target_u16 <= acc_u16 + line_u16 {
            let local_u16 = target_u16 - acc_u16;
            let mut cur_u16 = 0;
            let mut byte_col = 0;
            for (idx, g) in line.grapheme_indices(true) {
                if cur_u16 >= local_u16 {
                    byte_col = idx;
                    break;
                }
                cur_u16 += g.encode_utf16().count();
                byte_col = idx + g.len();
            }
            return SourcePos {
                line: line_idx,
                byte_col,
            };
        }
        acc_u16 += line_u16 + 1;
    }
    let last = lines.len().saturating_sub(1);
    SourcePos {
        line: last,
        byte_col: lines.get(last).map_or(0, |l| l.len()),
    }
}
