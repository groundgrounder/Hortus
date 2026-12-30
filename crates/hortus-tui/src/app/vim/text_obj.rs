// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Single-line `f`/`t`/`F`/`T` character find and `iw`/`aw` word text-object helpers.

use super::motions::{WordClass, line_graphemes};
use crate::doc::prev_grapheme_boundary;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VimFind {
    pub forward: bool,
    pub till: bool,
}

impl VimFind {
    pub fn indicator(self) -> char {
        match (self.forward, self.till) {
            (true, false) => 'f',
            (true, true) => 't',
            (false, false) => 'F',
            (false, true) => 'T',
        }
    }
}

/// Returns the start byte offset of the last grapheme on `line` (`0` when empty).
pub(super) fn last_grapheme_col(line: &str) -> usize {
    if line.is_empty() {
        0
    } else {
        prev_grapheme_boundary(line, line.len())
    }
}

/// Finds the `count`-th occurrence of `target` in `line` from `byte_col`.
///
/// Returns `Some((target_col, op_start, op_end))` where `target_col` is the motion landing
/// offset and `op_start..op_end` is the inclusive byte range for operators.
pub(super) fn find_char_in_line(
    line: &str,
    byte_col: usize,
    target: char,
    count: usize,
    find: VimFind,
) -> Option<(usize, usize, usize)> {
    let gs = line_graphemes(line);
    if gs.is_empty() {
        return None;
    }
    let cur_idx = gs
        .iter()
        .position(|&(s, e, _)| byte_col >= s && byte_col < e)
        .unwrap_or_else(|| gs.len() - 1);
    let mut target_buf = [0u8; 4];
    let needle = target.encode_utf8(&mut target_buf);
    let need = count.max(1);
    let mut found_idx = None;
    let mut seen = 0usize;

    if find.forward {
        for (idx, &(s, e, _)) in gs.iter().enumerate().skip(cur_idx + 1) {
            if &line[s..e] == needle {
                seen += 1;
                if seen == need {
                    found_idx = Some(idx);
                    break;
                }
            }
        }
    } else {
        for (idx, &(s, e, _)) in gs[..cur_idx].iter().enumerate().rev() {
            if &line[s..e] == needle {
                seen += 1;
                if seen == need {
                    found_idx = Some(idx);
                    break;
                }
            }
        }
    }
    let idx = found_idx?;
    let land_idx = if find.till {
        if find.forward {
            idx.saturating_sub(1)
        } else {
            (idx + 1).min(gs.len() - 1)
        }
    } else {
        idx
    };
    let land_col = gs[land_idx].0;
    let (lo_idx, hi_idx) = if cur_idx <= land_idx {
        (cur_idx, land_idx)
    } else {
        (land_idx, cur_idx)
    };
    let op_start = gs[lo_idx].0;
    let op_end = gs[hi_idx].1;
    Some((land_col, op_start, op_end))
}

/// Computes the byte span `(start, end)` for Vim `iw` (`inner == true`) or `aw` (`inner == false`).
pub(super) fn word_object_range(
    line: &str,
    byte_col: usize,
    inner: bool,
) -> Option<(usize, usize)> {
    let gs = line_graphemes(line);
    if gs.is_empty() {
        return None;
    }
    let idx = gs
        .iter()
        .position(|&(s, e, _)| byte_col >= s && byte_col < e)
        .unwrap_or_else(|| gs.len() - 1);
    let cls = gs[idx].2;
    let mut lo = idx;
    while lo > 0 && gs[lo - 1].2 == cls {
        lo -= 1;
    }
    let mut hi = idx;
    while hi + 1 < gs.len() && gs[hi + 1].2 == cls {
        hi += 1;
    }
    if !inner {
        if cls == WordClass::Space {
            if hi + 1 < gs.len() {
                let next_cls = gs[hi + 1].2;
                hi += 1;
                while hi + 1 < gs.len() && gs[hi + 1].2 == next_cls {
                    hi += 1;
                }
            }
        } else if hi + 1 < gs.len() && gs[hi + 1].2 == WordClass::Space {
            while hi + 1 < gs.len() && gs[hi + 1].2 == WordClass::Space {
                hi += 1;
            }
        } else if lo > 0 && gs[lo - 1].2 == WordClass::Space {
            while lo > 0 && gs[lo - 1].2 == WordClass::Space {
                lo -= 1;
            }
        }
    }
    Some((gs[lo].0, gs[hi].1))
}
