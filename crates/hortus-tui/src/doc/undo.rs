// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Bounded transactional undo/redo history with coalescing and clean-baseline tracking.

use crate::doc::{PendingTableSpace, SourcePos, WrapAffinity};
use std::collections::VecDeque;
use std::sync::Arc;

pub const DEFAULT_UNDO_CAPACITY: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoSnapshot {
    pub text: Arc<str>,
    pub cursor: SourcePos,
    pub cursor_affinity: WrapAffinity,
    pub active_table_cell: Option<(usize, usize, usize)>,
    pub pending_table_space: Option<PendingTableSpace>,
    pub version_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoGroupKind {
    InsertChar {
        line: usize,
        table_cell: Option<(usize, usize, usize)>,
    },
    Atomic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct UndoEntry {
    before: UndoSnapshot,
    after: UndoSnapshot,
}

#[derive(Clone, Debug)]
pub struct UndoStack {
    capacity: usize,
    undo_entries: VecDeque<UndoEntry>,
    redo_entries: Vec<UndoEntry>,
    open_group: Option<UndoGroupKind>,
    current_version: u64,
    saved_version: u64,
    next_version: u64,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self::new(DEFAULT_UNDO_CAPACITY)
    }
}

impl UndoStack {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            undo_entries: VecDeque::new(),
            redo_entries: Vec::new(),
            open_group: None,
            current_version: 0,
            saved_version: 0,
            next_version: 1,
        }
    }

    pub fn current_version(&self) -> u64 {
        self.current_version
    }

    pub fn is_at_saved_baseline(&self, version_id: u64) -> bool {
        version_id == self.saved_version
    }

    pub fn undo_len(&self) -> usize {
        self.undo_entries.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_entries.len()
    }

    pub fn undo_snapshot_pair(&self, idx: usize) -> Option<(&UndoSnapshot, &UndoSnapshot)> {
        self.undo_entries.get(idx).map(|e| (&e.before, &e.after))
    }

    /// Closes any active typing coalescing group without changing the saved baseline.
    pub fn break_group(&mut self) {
        self.open_group = None;
    }

    /// Anchors the saved-clean baseline at the current document state and seals any open group.
    pub fn mark_saved(&mut self) {
        self.saved_version = self.current_version;
        self.open_group = None;
    }

    /// Clears all history entries and resets the clean baseline (used after disk reload).
    pub fn reset(&mut self) {
        self.undo_entries.clear();
        self.redo_entries.clear();
        self.open_group = None;
        self.current_version = 0;
        self.saved_version = 0;
        self.next_version = 1;
    }

    /// Records a mutation from `before` to `after`, coalescing contiguous single-line typing.
    pub fn record(
        &mut self,
        mut before: UndoSnapshot,
        mut after: UndoSnapshot,
        kind: UndoGroupKind,
    ) {
        if before.text == after.text && before.pending_table_space == after.pending_table_space {
            return;
        }
        before.version_id = self.current_version;
        let new_version = self.next_version;
        self.next_version = self.next_version.saturating_add(1);
        after.version_id = new_version;
        self.current_version = new_version;
        self.redo_entries.clear();

        if let UndoGroupKind::InsertChar { line, table_cell } = kind
            && self.open_group == Some(UndoGroupKind::InsertChar { line, table_cell })
            && let Some(last) = self.undo_entries.back_mut()
            && last.after.version_id == before.version_id
            && last.after.cursor == before.cursor
            && last.after.active_table_cell == before.active_table_cell
            && last.after.pending_table_space == before.pending_table_space
        {
            last.after = after;
            return;
        }

        if self.undo_entries.len() >= self.capacity {
            self.undo_entries.pop_front();
        }
        self.undo_entries.push_back(UndoEntry { before, after });
        self.open_group = match kind {
            UndoGroupKind::InsertChar { .. } => Some(kind),
            UndoGroupKind::Atomic => None,
        };
    }

    /// Pops one undo step and returns `(target_snapshot, is_clean_baseline)`.
    pub fn pop_undo(&mut self) -> Option<(UndoSnapshot, bool)> {
        let entry = self.undo_entries.pop_back()?;
        self.open_group = None;
        let target = entry.before.clone();
        self.current_version = target.version_id;
        let clean = self.is_at_saved_baseline(target.version_id);
        self.redo_entries.push(entry);
        Some((target, clean))
    }

    /// Pops one redo step and returns `(target_snapshot, is_clean_baseline)`.
    pub fn pop_redo(&mut self) -> Option<(UndoSnapshot, bool)> {
        let entry = self.redo_entries.pop()?;
        self.open_group = None;
        let target = entry.after.clone();
        self.current_version = target.version_id;
        let clean = self.is_at_saved_baseline(target.version_id);
        self.undo_entries.push_back(entry);
        Some((target, clean))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(text: &str, line: usize, byte_col: usize) -> UndoSnapshot {
        UndoSnapshot {
            text: Arc::from(text),
            cursor: SourcePos { line, byte_col },
            cursor_affinity: WrapAffinity::Downstream,
            active_table_cell: None,
            pending_table_space: None,
            version_id: 0,
        }
    }

    #[test]
    fn coalesces_contiguous_typing_tracks_baseline_and_enforces_capacity() {
        let mut stack = UndoStack::new(3);
        let g = UndoGroupKind::InsertChar {
            line: 0,
            table_cell: None,
        };
        stack.record(snap("", 0, 0), snap("a", 0, 1), g);
        stack.record(snap("a", 0, 1), snap("ab", 0, 2), g);
        assert_eq!(stack.undo_len(), 1);

        let (u, clean) = stack.pop_undo().unwrap();
        assert_eq!(&*u.text, "");
        assert!(clean);
        let (r, clean) = stack.pop_redo().unwrap();
        assert_eq!(&*r.text, "ab");
        assert!(!clean);

        stack.mark_saved();
        stack.record(snap("ab", 0, 2), snap("abc", 0, 3), g);
        assert_eq!(stack.undo_len(), 2);
        let (u2, clean2) = stack.pop_undo().unwrap();
        assert_eq!(&*u2.text, "ab");
        assert!(clean2);
        let (r2, clean_r2) = stack.pop_redo().unwrap();
        assert_eq!(&*r2.text, "abc");
        assert!(!clean_r2);

        // Exceeding capacity drops the oldest entry while keeping saved baseline honest.
        stack.record(snap("abc", 0, 3), snap("abcd", 0, 4), UndoGroupKind::Atomic);
        stack.record(
            snap("abcd", 0, 4),
            snap("abcde", 0, 5),
            UndoGroupKind::Atomic,
        );
        assert_eq!(stack.undo_len(), 3);
        let (_, c1) = stack.pop_undo().unwrap();
        assert!(!c1);
        let (_, c2) = stack.pop_undo().unwrap();
        assert!(!c2);
        let (oldest, c3) = stack.pop_undo().unwrap();
        assert_eq!(&*oldest.text, "ab");
        assert!(c3);
        assert!(stack.pop_undo().is_none());
    }
}
