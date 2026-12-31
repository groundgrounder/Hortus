// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Bounded transactional undo/redo history with coalescing, byte cap, and clean-baseline tracking.

use crate::doc::{PendingTableSpace, SourcePos, WrapAffinity};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

pub const DEFAULT_UNDO_CAPACITY: usize = 256;
pub const DEFAULT_UNDO_MAX_BYTES: usize = 64 * 1024 * 1024;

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
    DeleteBackward {
        line: usize,
        table_cell: Option<(usize, usize, usize)>,
    },
    DeleteForward {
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

fn text_ptr_key(text: &Arc<str>) -> usize {
    Arc::as_ptr(text).cast::<()>() as usize
}

#[derive(Clone, Debug)]
pub struct UndoStack {
    capacity: usize,
    max_bytes: usize,
    retained_bytes: usize,
    text_refs: HashMap<usize, (usize, usize)>,
    undo_entries: VecDeque<UndoEntry>,
    redo_entries: Vec<UndoEntry>,
    open_group: Option<UndoGroupKind>,
    compound_active: bool,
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
        Self::with_limits(capacity, DEFAULT_UNDO_MAX_BYTES)
    }

    pub fn with_limits(capacity: usize, max_bytes: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            max_bytes: max_bytes.max(1),
            retained_bytes: 0,
            text_refs: HashMap::new(),
            undo_entries: VecDeque::new(),
            redo_entries: Vec::new(),
            open_group: None,
            compound_active: false,
            current_version: 0,
            saved_version: 0,
            next_version: 1,
        }
    }

    fn track_text(&mut self, text: &Arc<str>) {
        let len = text.len();
        if len == 0 {
            return;
        }
        let key = text_ptr_key(text);
        if let Some((count, _)) = self.text_refs.get_mut(&key) {
            *count += 1;
        } else {
            self.text_refs.insert(key, (1, len));
            self.retained_bytes = self.retained_bytes.saturating_add(len);
        }
    }

    fn untrack_text(&mut self, text: &Arc<str>) {
        let len = text.len();
        if len == 0 {
            return;
        }
        let key = text_ptr_key(text);
        let remove = if let Some((count, _)) = self.text_refs.get_mut(&key) {
            *count = count.saturating_sub(1);
            *count == 0
        } else {
            false
        };
        if remove && let Some((_, removed_len)) = self.text_refs.remove(&key) {
            self.retained_bytes = self.retained_bytes.saturating_sub(removed_len);
        }
    }

    fn track_entry(&mut self, entry: &UndoEntry) {
        self.track_text(&entry.before.text);
        self.track_text(&entry.after.text);
    }

    fn untrack_entry(&mut self, entry: &UndoEntry) {
        self.untrack_text(&entry.before.text);
        self.untrack_text(&entry.after.text);
    }

    #[cfg(debug_assertions)]
    fn assert_byte_ledger(&self) {
        let mut unique: HashMap<usize, usize> = HashMap::new();
        for entry in self.undo_entries.iter().chain(self.redo_entries.iter()) {
            if !entry.before.text.is_empty() {
                unique.insert(text_ptr_key(&entry.before.text), entry.before.text.len());
            }
            if !entry.after.text.is_empty() {
                unique.insert(text_ptr_key(&entry.after.text), entry.after.text.len());
            }
        }
        let expected: usize = unique.values().copied().fold(0usize, usize::saturating_add);
        debug_assert_eq!(self.retained_bytes, expected);
    }

    pub fn current_version(&self) -> u64 {
        self.current_version
    }

    pub fn retained_bytes(&self) -> usize {
        self.retained_bytes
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

    /// Closes any active typing or deletion coalescing group without changing the saved baseline.
    pub fn break_group(&mut self) {
        self.open_group = None;
        self.compound_active = false;
    }

    /// Merges subsequent mutations (such as typing after Vim `cw`/`cc`/`o`) into the newest undo entry
    /// until `break_group()` is called.
    pub fn begin_compound_group(&mut self) {
        self.compound_active = !self.undo_entries.is_empty();
        self.open_group = None;
    }

    /// Clears transient table cell padding on the newest undo entry after saving.
    pub fn clear_top_pending_table_space(&mut self) {
        if let Some(last) = self.undo_entries.back_mut() {
            last.after.pending_table_space = None;
        }
    }

    /// Anchors the saved-clean baseline at the current document state and seals any open group.
    pub fn mark_saved(&mut self) {
        self.saved_version = self.current_version;
        self.open_group = None;
        self.compound_active = false;
    }

    /// Clears all history entries and resets the clean baseline (used after disk reload).
    pub fn reset(&mut self) {
        self.undo_entries.clear();
        self.redo_entries.clear();
        self.text_refs.clear();
        self.retained_bytes = 0;
        self.open_group = None;
        self.compound_active = false;
        self.current_version = 0;
        self.saved_version = 0;
        self.next_version = 1;
    }

    /// Records a mutation from `before` to `after`, coalescing contiguous typing or deletion.
    ///
    /// Changes that only touch transient `pending_table_space` without altering document text
    /// are ignored so table padding never creates phantom dirty revisions.
    pub fn record(
        &mut self,
        mut before: UndoSnapshot,
        mut after: UndoSnapshot,
        kind: UndoGroupKind,
    ) {
        if before.text == after.text {
            return;
        }
        before.version_id = self.current_version;
        let new_version = self.next_version;
        self.next_version = self.next_version.saturating_add(1);
        after.version_id = new_version;
        self.current_version = new_version;
        let drained: Vec<UndoEntry> = self.redo_entries.drain(..).collect();
        for redo in &drained {
            self.untrack_entry(redo);
        }

        if self.compound_active
            && let Some(last_version) = self.undo_entries.back().map(|e| e.after.version_id)
            && last_version == before.version_id
        {
            self.track_text(&after.text);
            let old_after =
                std::mem::replace(&mut self.undo_entries.back_mut().unwrap().after, after);
            self.untrack_text(&old_after.text);
            self.evict_overflow();
            #[cfg(debug_assertions)]
            self.assert_byte_ledger();
            return;
        }

        let can_coalesce = matches!(
            kind,
            UndoGroupKind::InsertChar { .. }
                | UndoGroupKind::DeleteBackward { .. }
                | UndoGroupKind::DeleteForward { .. }
        );
        if can_coalesce
            && self.open_group == Some(kind)
            && self.undo_entries.back().is_some_and(|last| {
                last.after.version_id == before.version_id
                    && last.after.cursor == before.cursor
                    && last.after.active_table_cell == before.active_table_cell
                    && last.after.pending_table_space == before.pending_table_space
            })
        {
            self.track_text(&after.text);
            let old_after =
                std::mem::replace(&mut self.undo_entries.back_mut().unwrap().after, after);
            self.untrack_text(&old_after.text);
            self.evict_overflow();
            #[cfg(debug_assertions)]
            self.assert_byte_ledger();
            return;
        }

        let entry = UndoEntry { before, after };
        self.track_entry(&entry);
        self.undo_entries.push_back(entry);
        self.evict_overflow();
        self.open_group = can_coalesce.then_some(kind);
        #[cfg(debug_assertions)]
        self.assert_byte_ledger();
    }

    fn evict_overflow(&mut self) {
        while self.undo_entries.len() > self.capacity
            || (self.undo_entries.len() > 1 && self.retained_bytes > self.max_bytes)
        {
            let Some(dropped) = self.undo_entries.pop_front() else {
                break;
            };
            self.untrack_entry(&dropped);
        }
    }

    /// Pops one undo step and returns `(target_snapshot, is_clean_baseline)`.
    pub fn pop_undo(&mut self) -> Option<(UndoSnapshot, bool)> {
        let entry = self.undo_entries.pop_back()?;
        self.open_group = None;
        self.compound_active = false;
        let target = entry.before.clone();
        self.current_version = target.version_id;
        let clean = self.is_at_saved_baseline(target.version_id);
        self.redo_entries.push(entry);
        #[cfg(debug_assertions)]
        self.assert_byte_ledger();
        Some((target, clean))
    }

    /// Pops one redo step and returns `(target_snapshot, is_clean_baseline)`.
    pub fn pop_redo(&mut self) -> Option<(UndoSnapshot, bool)> {
        let entry = self.redo_entries.pop()?;
        self.open_group = None;
        self.compound_active = false;
        let target = entry.after.clone();
        self.current_version = target.version_id;
        let clean = self.is_at_saved_baseline(target.version_id);
        self.undo_entries.push_back(entry);
        #[cfg(debug_assertions)]
        self.assert_byte_ledger();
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
