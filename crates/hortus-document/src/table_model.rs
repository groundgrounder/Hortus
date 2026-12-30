// Hortus - Core document model
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Lossless GFM table editing model: parsing, escaping/unescaping, CJK double-width
//! alignment serialization, boundary-guarded row/column/alignment mutations, and
//! contiguous table block detection.

pub use crate::media::{source_columns, source_width};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TableAlign {
    Left,
    Center,
    Right,
}

impl TableAlign {
    pub fn from_u8(val: u8) -> Self {
        match val {
            1 => Self::Center,
            2 => Self::Right,
            _ => Self::Left,
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::Center => 1,
            Self::Right => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableAction {
    InsertRowAbove,
    InsertRowBelow,
    DeleteRow,
    InsertColLeft,
    InsertColRight,
    DeleteCol,
    Align(TableAlign),
    EditSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableEditorModel {
    pub prefix: String,
    pub line_ending: String,
    pub trailing_newline: bool,
    pub alignments: Vec<TableAlign>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableBlock {
    /// 0-based inclusive starting line index (header row).
    pub start_line: usize,
    /// 0-based inclusive ending line index.
    pub end_line: usize,
    pub model: TableEditorModel,
}

/// Normalizes display/editable user input into safe GFM cell source:
/// - converts `\r\n`, `\n`, `\r` into `<br>`;
/// - trims leading/trailing horizontal spaces and tabs;
/// - escapes every `\` as `\\` and every `|` as `\|` symmetrically with `unescape_cell_for_display`.
pub fn escape_cell_for_gfm(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace(['\n', '\r'], "<br>");
    let trimmed = normalized.trim_matches([' ', '\t']);
    let mut out = String::with_capacity(trimmed.len() + 4);
    for ch in trimmed.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '|' => out.push_str(r"\|"),
            _ => out.push(ch),
        }
    }
    out
}

/// Normalizes already-escaped GFM cell source during serialization without doubling `\\` or `\|`.
fn normalize_stored_cell_for_gfm(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace(['\n', '\r'], "<br>");
    let trimmed = normalized.trim_matches([' ', '\t']);
    let mut out = String::with_capacity(trimmed.len() + 4);
    let mut backslashes = 0usize;
    for ch in trimmed.chars() {
        if ch == '|' {
            if backslashes.is_multiple_of(2) {
                out.push('\\');
            }
            out.push('|');
            backslashes = 0;
        } else if ch == '\\' {
            out.push('\\');
            backslashes += 1;
        } else {
            out.push(ch);
            backslashes = 0;
        }
    }
    out
}

/// Converts stored GFM cell source back into readable text for display and editing:
/// - unescapes `\|` to `|` and `\\` to `\`;
/// - converts `<br>`, `<br/>`, `<br />` (ASCII case-insensitive) to `\n`.
pub fn unescape_cell_for_display(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    let bytes = raw.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if next == b'|' {
                out.push('|');
                i += 2;
                continue;
            }
            if next == b'\\' {
                out.push('\\');
                i += 2;
                continue;
            }
        }
        if bytes[i] == b'<'
            && let Some(tag_len) = br_tag_len(&raw[i..])
        {
            out.push('\n');
            i += tag_len;
            continue;
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Maps a UTF-8 byte offset within `unescape_cell_for_display(raw)` back to the
/// corresponding UTF-8 byte offset in `raw`.
pub fn display_byte_to_source_byte(raw: &str, display_byte: usize) -> usize {
    let mut raw_i = 0usize;
    let mut disp_i = 0usize;
    let bytes = raw.as_bytes();
    while raw_i < bytes.len() && disp_i < display_byte {
        if bytes[raw_i] == b'\\' && raw_i + 1 < bytes.len() {
            let next = bytes[raw_i + 1];
            if next == b'|' || next == b'\\' {
                raw_i += 2;
                disp_i += 1;
                continue;
            }
        }
        if bytes[raw_i] == b'<'
            && let Some(tag_len) = br_tag_len(&raw[raw_i..])
        {
            raw_i += tag_len;
            disp_i += 1;
            continue;
        }
        let ch = raw[raw_i..].chars().next().unwrap();
        raw_i += ch.len_utf8();
        disp_i += ch.len_utf8();
    }
    raw_i
}

/// Maps a UTF-8 byte offset within `raw` to the corresponding UTF-8 byte offset
/// in `unescape_cell_for_display(raw)`.
pub fn source_byte_to_display_byte(raw: &str, source_byte: usize) -> usize {
    let target = source_byte.min(raw.len());
    let mut raw_i = 0usize;
    let mut disp_i = 0usize;
    let bytes = raw.as_bytes();
    while raw_i < target {
        if bytes[raw_i] == b'\\' && raw_i + 1 < bytes.len() {
            let next = bytes[raw_i + 1];
            if next == b'|' || next == b'\\' {
                if target == raw_i + 1 {
                    return disp_i;
                }
                raw_i += 2;
                disp_i += 1;
                continue;
            }
        }
        if bytes[raw_i] == b'<'
            && let Some(tag_len) = br_tag_len(&raw[raw_i..])
        {
            if target < raw_i + tag_len {
                return disp_i;
            }
            raw_i += tag_len;
            disp_i += 1;
            continue;
        }
        let ch = raw[raw_i..].chars().next().unwrap();
        if target < raw_i + ch.len_utf8() {
            return disp_i;
        }
        raw_i += ch.len_utf8();
        disp_i += ch.len_utf8();
    }
    disp_i
}

fn br_tag_len(slice: &str) -> Option<usize> {
    let bytes = slice.as_bytes();
    if bytes.len() < 4 || bytes[0] != b'<' {
        return None;
    }
    if !bytes[1].eq_ignore_ascii_case(&b'b') || !bytes[2].eq_ignore_ascii_case(&b'r') {
        return None;
    }
    let mut i = 3usize;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'/' {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'>' {
        Some(i + 1)
    } else {
        None
    }
}

/// Maps an edit cell to its trimmed source character offset and slice, keeping
/// empty cells anchored at their delimiter and ignoring quote/indent prefixes.
pub fn source_cell_span(line: &str, column: usize) -> Option<(usize, &str)> {
    let prefix = leading_table_prefix(line);
    let cells = source_columns(&line[prefix.len()..]);
    let cell = *cells.get(column)?;
    let byte_start = cell.as_ptr() as usize - line.as_ptr() as usize;
    Some((line[..byte_start].chars().count(), cell))
}

/// Maps an edit cell to its trimmed source UTF-8 byte offset and slice.
pub fn source_cell_byte_span(line: &str, column: usize) -> Option<(usize, &str)> {
    let prefix = leading_table_prefix(line);
    let cells = source_columns(&line[prefix.len()..]);
    let cell = *cells.get(column)?;
    let byte_start = cell.as_ptr() as usize - line.as_ptr() as usize;
    Some((byte_start, cell))
}

/// Returns the `(byte_start, byte_end)` delimiter-bounded byte ranges of every
/// column in a GFM table line (excluding quote/indentation prefix and outer pipes).
pub fn source_cell_pipe_ranges(line: &str) -> Vec<(usize, usize)> {
    let prefix_len = leading_table_prefix(line).len();
    let rest = &line[prefix_len..];
    let left_trim = rest.len() - rest.trim_start().len();
    let trimmed = rest.trim();
    let mut inner_start = prefix_len + left_trim;
    let mut inner = trimmed;
    if let Some(after_open) = inner.strip_prefix('|') {
        inner_start += 1;
        inner = after_open;
    }
    if inner.ends_with('|')
        && inner[..inner.len() - 1]
            .bytes()
            .rev()
            .take_while(|b| *b == b'\\')
            .count()
            % 2
            == 0
    {
        inner = &inner[..inner.len() - 1];
    }
    let mut ranges = Vec::new();
    let mut start = 0usize;
    let mut escaped = false;
    for (idx, ch) in inner.char_indices() {
        if ch == '|' && !escaped {
            ranges.push((inner_start + start, inner_start + idx));
            start = idx + 1;
        }
        escaped = ch == '\\' && !escaped;
    }
    ranges.push((inner_start + start, inner_start + inner.len()));
    ranges
}

/// Resolves a UTF-8 byte offset on a GFM table line to the column index containing it.
pub fn column_at_byte(line: &str, byte_col: usize) -> usize {
    let ranges = source_cell_pipe_ranges(line);
    if ranges.is_empty() {
        return 0;
    }
    for (idx, &(_, end)) in ranges.iter().enumerate() {
        if byte_col <= end {
            return idx;
        }
    }
    ranges.len() - 1
}

fn parse_delimiter_cell(cell: &str) -> Option<TableAlign> {
    let trimmed = cell.trim();
    if trimmed.is_empty() {
        return None;
    }
    let left_colon = trimmed.starts_with(':');
    let right_colon = trimmed.ends_with(':');
    let inner_start = usize::from(left_colon);
    let inner_end = trimmed.len().saturating_sub(usize::from(right_colon));
    if inner_end <= inner_start {
        return None;
    }
    let dashes = &trimmed[inner_start..inner_end];
    if dashes.is_empty() || !dashes.bytes().all(|b| b == b'-') {
        return None;
    }
    Some(match (left_colon, right_colon) {
        (true, true) => TableAlign::Center,
        (false, true) => TableAlign::Right,
        _ => TableAlign::Left,
    })
}

fn leading_table_prefix(line: &str) -> &str {
    let end = line
        .char_indices()
        .find(|&(_, c)| !matches!(c, ' ' | '\t' | '>'))
        .map_or(line.len(), |(idx, _)| idx);
    &line[..end]
}

fn common_prefix<'a>(a: &'a str, b: &str) -> &'a str {
    let mut end = 0usize;
    for ((idx, ca), cb) in a.char_indices().zip(b.chars()) {
        if ca != cb {
            break;
        }
        end = idx + ca.len_utf8();
    }
    &a[..end]
}

fn is_valid_table_header_and_delim(header: &str, delim: &str) -> bool {
    let h_trimmed = header.trim_start_matches([' ', '\t', '>']);
    let d_trimmed = delim.trim_start_matches([' ', '\t', '>']);
    if h_trimmed.trim().is_empty() || d_trimmed.trim().is_empty() {
        return false;
    }
    if !h_trimmed.contains('|') || !d_trimmed.contains('|') {
        return false;
    }
    if h_trimmed.trim_start().starts_with("```")
        || h_trimmed.trim_start().starts_with("~~~")
        || d_trimmed.trim_start().starts_with("```")
        || d_trimmed.trim_start().starts_with("~~~")
    {
        return false;
    }
    let prefix = common_prefix(leading_table_prefix(header), leading_table_prefix(delim));
    let (Some(h_body), Some(d_body)) = (header.strip_prefix(prefix), delim.strip_prefix(prefix))
    else {
        return false;
    };
    let h_cols = source_columns(h_body);
    let d_cols = source_columns(d_body);
    if h_cols.is_empty() || h_cols.len() != d_cols.len() {
        return false;
    }
    d_cols.iter().all(|c| parse_delimiter_cell(c).is_some())
}

/// Scans `text` for contiguous GFM table blocks, skipping YAML frontmatter,
/// fenced code blocks, and display math blocks.
pub fn detect_tables(text: &str) -> Vec<TableBlock> {
    let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let mut excluded = vec![false; lines.len()];
    let mut i = 0usize;

    // Skip leading YAML frontmatter.
    if lines.first().copied() == Some("---") {
        for (idx, line) in lines.iter().enumerate().skip(1) {
            if *line == "---" || *line == "..." {
                excluded[..=idx].fill(true);
                i = idx + 1;
                break;
            }
        }
    }

    // Skip fenced code blocks and $$ display math blocks.
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        if let Some((sym, width)) = parse_fence_opener(trimmed) {
            let mut end = lines.len().saturating_sub(1);
            for (j, cand) in lines.iter().enumerate().skip(i + 1) {
                let ct = cand.trim_start();
                let count = ct.bytes().take_while(|&b| b == sym as u8).count();
                if count >= width && ct[count..].trim().is_empty() {
                    end = j;
                    break;
                }
            }
            excluded[i..=end].fill(true);
            i = end + 1;
            continue;
        }
        if trimmed == "$$"
            && let Some(rel) = lines[i + 1..].iter().position(|l| l.trim() == "$$")
        {
            let end = i + 1 + rel;
            excluded[i..=end].fill(true);
            i = end + 1;
            continue;
        }
        i += 1;
    }

    detect_tables_in_lines(&lines, &excluded)
}

fn parse_fence_opener(trimmed: &str) -> Option<(char, usize)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == first as u8).count();
    if count < 3 {
        return None;
    }
    let info = &trimmed[count..];
    if first == '`' && info.contains('`') {
        return None;
    }
    Some((first, count))
}

/// Scans `lines` for contiguous GFM table blocks, skipping any line where `excluded[idx]` is true.
pub fn detect_tables_in_lines(lines: &[&str], excluded: &[bool]) -> Vec<TableBlock> {
    let mut tables = Vec::new();
    let is_excluded = |idx: usize| excluded.get(idx).copied().unwrap_or(false);
    let mut i = 0usize;
    while i + 1 < lines.len() {
        if is_excluded(i) || is_excluded(i + 1) {
            i += 1;
            continue;
        }
        let header = lines[i].trim_end_matches('\r');
        let delim = lines[i + 1].trim_end_matches('\r');
        if !is_valid_table_header_and_delim(header, delim) {
            i += 1;
            continue;
        }
        let prefix = common_prefix(leading_table_prefix(header), leading_table_prefix(delim));
        let mut end = i + 1;
        while end + 1 < lines.len() {
            let next_idx = end + 1;
            if is_excluded(next_idx) {
                break;
            }
            let next = lines[next_idx].trim_end_matches('\r');
            let Some(stripped) = next.strip_prefix(prefix) else {
                break;
            };
            let trimmed = stripped.trim();
            if trimmed.is_empty()
                || !trimmed.contains('|')
                || trimmed.starts_with("```")
                || trimmed.starts_with("~~~")
            {
                break;
            }
            end = next_idx;
        }
        let slice: Vec<&str> = lines[i..=end]
            .iter()
            .map(|l| l.trim_end_matches('\r'))
            .collect();
        if let Some(model) = TableEditorModel::parse_lines(&slice, "\n", false) {
            tables.push(TableBlock {
                start_line: i,
                end_line: end,
                model,
            });
            i = end + 1;
        } else {
            i += 1;
        }
    }
    tables
}

impl TableEditorModel {
    /// Losslessly parses raw GFM table text while preserving quote/indentation prefix,
    /// line ending style, trailing newline, column alignments, and cell sources.
    pub fn parse(raw: &str) -> Option<Self> {
        let line_ending = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let trailing_newline = raw.ends_with('\n');
        let raw_lines: Vec<&str> = raw.lines().collect();
        if raw_lines.len() < 2 {
            return None;
        }
        let mut usable_end = raw_lines.len();
        while usable_end > 0 && raw_lines[usable_end - 1].trim().is_empty() {
            usable_end -= 1;
        }
        Self::parse_lines(&raw_lines[..usable_end], line_ending, trailing_newline)
    }

    fn parse_lines(lines: &[&str], line_ending: &str, trailing_newline: bool) -> Option<Self> {
        if lines.len() < 2 {
            return None;
        }
        let mut prefix = leading_table_prefix(lines[0]);
        for line in &lines[1..] {
            prefix = common_prefix(prefix, leading_table_prefix(line));
        }

        let stripped: Vec<&str> = lines
            .iter()
            .map(|line| line.strip_prefix(prefix))
            .collect::<Option<Vec<_>>>()?;

        let delim_cells = source_columns(stripped[1]);
        if delim_cells.is_empty() {
            return None;
        }
        let mut alignments: Vec<TableAlign> = delim_cells
            .iter()
            .map(|c| parse_delimiter_cell(c))
            .collect::<Option<Vec<_>>>()?;
        if alignments.is_empty() {
            return None;
        }

        let header_cols = source_columns(stripped[0]);
        let body_cols: Vec<Vec<&str>> = stripped[2..]
            .iter()
            .map(|line| source_columns(line))
            .collect();
        let max_cols = alignments
            .len()
            .max(header_cols.len())
            .max(body_cols.iter().map(Vec::len).max().unwrap_or(0));
        alignments.resize(max_cols, TableAlign::Left);

        let normalize_cols = |cols: &[&str]| -> Vec<String> {
            let mut row = Vec::with_capacity(max_cols);
            for c in 0..max_cols {
                row.push(cols.get(c).copied().unwrap_or("").to_string());
            }
            row
        };

        let mut rows = Vec::with_capacity(lines.len().saturating_sub(1));
        rows.push(normalize_cols(&header_cols));
        for cols in &body_cols {
            rows.push(normalize_cols(cols));
        }

        Some(Self {
            prefix: prefix.to_string(),
            line_ending: line_ending.to_string(),
            trailing_newline,
            alignments,
            rows,
        })
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn col_count(&self) -> usize {
        self.alignments.len()
    }

    pub fn cell(&self, row: usize, col: usize) -> &str {
        self.rows
            .get(row)
            .and_then(|r| r.get(col))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn display_cell(&self, row: usize, col: usize) -> String {
        unescape_cell_for_display(self.cell(row, col))
    }

    pub fn alignment(&self, col: usize) -> TableAlign {
        self.alignments
            .get(col)
            .copied()
            .unwrap_or(TableAlign::Left)
    }

    /// Updates cell source with GFM escaping; returns true if the cell changed.
    pub fn set_cell(&mut self, row: usize, col: usize, raw_value: &str) -> bool {
        let Some(slot) = self.rows.get_mut(row).and_then(|r| r.get_mut(col)) else {
            return false;
        };
        let escaped = escape_cell_for_gfm(raw_value);
        if *slot == escaped {
            false
        } else {
            *slot = escaped;
            true
        }
    }

    pub fn can_insert_row_above(&self, row: usize) -> bool {
        row > 0 && row < self.rows.len()
    }

    pub fn can_insert_row_below(&self, row: usize) -> bool {
        row < self.rows.len()
    }

    pub fn can_delete_row(&self, row: usize) -> bool {
        row > 0 && row < self.rows.len()
    }

    pub fn can_insert_col_left(&self, col: usize) -> bool {
        col < self.col_count()
    }

    pub fn can_insert_col_right(&self, col: usize) -> bool {
        col < self.col_count()
    }

    pub fn can_delete_col(&self, col: usize) -> bool {
        self.col_count() > 1 && col < self.col_count()
    }

    pub fn insert_row_above(&mut self, row: usize, col: usize) -> Option<(usize, usize)> {
        if !self.can_insert_row_above(row) {
            return None;
        }
        let cols = self.col_count();
        self.rows.insert(row, vec![String::new(); cols]);
        Some((row, col.min(cols.saturating_sub(1))))
    }

    pub fn insert_row_below(&mut self, row: usize, col: usize) -> Option<(usize, usize)> {
        if !self.can_insert_row_below(row) {
            return None;
        }
        let cols = self.col_count();
        self.rows.insert(row + 1, vec![String::new(); cols]);
        Some((row + 1, col.min(cols.saturating_sub(1))))
    }

    pub fn delete_row(&mut self, row: usize, col: usize) -> Option<(usize, usize)> {
        if !self.can_delete_row(row) {
            return None;
        }
        self.rows.remove(row);
        let next_row = row.min(self.rows.len().saturating_sub(1));
        let next_col = col.min(self.col_count().saturating_sub(1));
        Some((next_row, next_col))
    }

    pub fn insert_col_left(&mut self, row: usize, col: usize) -> Option<(usize, usize)> {
        if !self.can_insert_col_left(col) {
            return None;
        }
        self.alignments.insert(col, TableAlign::Left);
        for r in &mut self.rows {
            r.insert(col, String::new());
        }
        Some((row.min(self.rows.len().saturating_sub(1)), col))
    }

    pub fn insert_col_right(&mut self, row: usize, col: usize) -> Option<(usize, usize)> {
        if !self.can_insert_col_right(col) {
            return None;
        }
        let insert_at = col + 1;
        self.alignments.insert(insert_at, TableAlign::Left);
        for r in &mut self.rows {
            r.insert(insert_at, String::new());
        }
        Some((row.min(self.rows.len().saturating_sub(1)), insert_at))
    }

    pub fn delete_col(&mut self, row: usize, col: usize) -> Option<(usize, usize)> {
        if !self.can_delete_col(col) {
            return None;
        }
        self.alignments.remove(col);
        for r in &mut self.rows {
            if col < r.len() {
                r.remove(col);
            }
        }
        let next_col = col.min(self.col_count().saturating_sub(1));
        Some((row.min(self.rows.len().saturating_sub(1)), next_col))
    }

    pub fn set_col_alignment(&mut self, col: usize, align: TableAlign) -> bool {
        let Some(slot) = self.alignments.get_mut(col) else {
            return false;
        };
        if *slot == align {
            false
        } else {
            *slot = align;
            true
        }
    }

    /// Serializes to CJK double-width aligned GFM table source (minimum column width 3),
    /// matching `crate::media::align_table`.
    pub fn serialize(&self) -> String {
        let col_count = self.alignments.len();
        if col_count == 0 || self.rows.is_empty() {
            return String::new();
        }
        let escaped_rows: Vec<Vec<String>> = self
            .rows
            .iter()
            .map(|r| {
                (0..col_count)
                    .map(|c| {
                        normalize_stored_cell_for_gfm(r.get(c).map(String::as_str).unwrap_or(""))
                    })
                    .collect()
            })
            .collect();

        let mut widths = vec![3usize; col_count];
        for row in &escaped_rows {
            for (c, cell) in row.iter().enumerate() {
                widths[c] = widths[c].max(source_width(cell));
            }
        }

        let mut out = String::new();
        let append_data_row = |buf: &mut String, cells: &[String]| {
            buf.push_str(&self.prefix);
            buf.push('|');
            for (c, width) in widths.iter().enumerate() {
                let cell = cells.get(c).map(String::as_str).unwrap_or("");
                buf.push(' ');
                buf.push_str(cell);
                let pad = width.saturating_sub(source_width(cell));
                for _ in 0..pad {
                    buf.push(' ');
                }
                buf.push_str(" |");
            }
        };

        append_data_row(&mut out, &escaped_rows[0]);

        out.push_str(&self.line_ending);
        out.push_str(&self.prefix);
        out.push('|');
        for (c, width) in widths.iter().enumerate() {
            let align = self.alignments[c];
            out.push(' ');
            out.push(if align == TableAlign::Center {
                ':'
            } else {
                '-'
            });
            for _ in 0..width.saturating_sub(2) {
                out.push('-');
            }
            out.push(if align != TableAlign::Left { ':' } else { '-' });
            out.push_str(" |");
        }

        for row in &escaped_rows[1..] {
            out.push_str(&self.line_ending);
            append_data_row(&mut out, row);
        }

        if self.trailing_newline {
            out.push_str(&self.line_ending);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_and_unescape_preserve_pipes_backslashes_and_breaks() {
        assert_eq!(escape_cell_for_gfm("  a | b  "), r"a \| b");
        assert_eq!(escape_cell_for_gfm(r"a \| b"), r"a \\\| b");
        assert_eq!(escape_cell_for_gfm(r"a \\ b"), r"a \\\\ b");
        assert_eq!(escape_cell_for_gfm(r"a \\| b"), r"a \\\\\| b");
        assert_eq!(
            escape_cell_for_gfm("l1\r\nl2\rl3\nl4"),
            "l1<br>l2<br>l3<br>l4"
        );

        assert_eq!(unescape_cell_for_display(r"a \| b"), "a | b");
        assert_eq!(unescape_cell_for_display(r"a \\ b"), r"a \ b");
        assert_eq!(unescape_cell_for_display(r"a \\\| b"), r"a \| b");
        assert_eq!(unescape_cell_for_display(r"a \\\\ b"), r"a \\ b");
        assert_eq!(
            unescape_cell_for_display("a<br>b<BR/>c<br />d"),
            "a\nb\nc\nd"
        );

        for sample in [r"a \ b", r"a \\ b", r"a | b", r"a \| b", r"C:\tmp\x|y"] {
            let escaped = escape_cell_for_gfm(sample);
            assert_eq!(unescape_cell_for_display(&escaped), sample);
        }

        let raw = r"左 \| 中 \\ 右<br>末";
        let disp = unescape_cell_for_display(raw);
        assert_eq!(disp, "左 | 中 \\ 右\n末");
        for (disp_off, _) in disp.char_indices() {
            let src_off = display_byte_to_source_byte(raw, disp_off);
            assert_eq!(source_byte_to_display_byte(raw, src_off), disp_off);
        }
        assert_eq!(display_byte_to_source_byte(raw, disp.len()), raw.len());
    }

    #[test]
    fn parse_mutate_and_serialize_aligns_cjk_double_width_columns() {
        let raw = "| 名称 | 数量 | 说明 |\n| :--- | :---: | ---: |\n| 苹果 | 2 | A |\n";
        let mut model = TableEditorModel::parse(raw).expect("valid table");
        assert_eq!(model.row_count(), 2);
        assert_eq!(model.col_count(), 3);
        assert_eq!(model.alignment(0), TableAlign::Left);
        assert_eq!(model.alignment(1), TableAlign::Center);
        assert_eq!(model.alignment(2), TableAlign::Right);

        assert!(model.set_cell(1, 2, "x|y"));
        assert!(!model.set_cell(1, 2, "x|y"));
        assert!(model.set_cell(1, 2, r"x\|y"));
        assert_eq!(model.display_cell(1, 2), r"x\|y");
        assert!(model.set_cell(1, 2, "x|y"));
        assert_eq!(model.cell(1, 2), r"x\|y");
        let next = model.insert_row_below(1, 2).expect("append row");
        assert_eq!(next, (2, 2));
        assert!(model.set_cell(2, 0, "香蕉"));
        assert!(model.set_cell(2, 1, "10"));
        assert!(model.set_cell(2, 2, "中文"));

        assert!(!model.can_delete_row(0));
        assert!(model.can_delete_row(1));
        assert!(model.set_col_alignment(0, TableAlign::Center));

        let serialized = model.serialize();
        let lines: Vec<&str> = serialized.lines().collect();
        assert_eq!(lines.len(), 4);
        let expected_width = source_width(lines[0]);
        for line in &lines {
            assert_eq!(
                source_width(line),
                expected_width,
                "row width mismatch in:\n{serialized}"
            );
        }
        assert!(lines[1].contains(":--:"));
        assert!(lines[1].contains("---:"));
        assert!(lines[2].contains(r"x\|y"));
        assert!(serialized.ends_with('\n'));
    }

    #[test]
    fn quote_prefix_crlf_and_col_mutations_round_trip() {
        let raw = "> | A | B |\r\n> | --- | --- |\r\n> | 1 | 2 |";
        let mut model = TableEditorModel::parse(raw).expect("quoted table");
        assert_eq!(model.prefix, "> ");
        assert_eq!(model.line_ending, "\r\n");
        assert!(!model.trailing_newline);

        assert_eq!(model.insert_col_right(0, 0), Some((0, 1)));
        assert_eq!(model.col_count(), 3);
        assert!(model.set_cell(0, 1, "C"));
        assert_eq!(model.delete_col(0, 1), Some((0, 1)));
        assert_eq!(model.col_count(), 2);
        assert!(model.can_delete_col(0));
        assert_eq!(model.delete_col(0, 1), Some((0, 0)));
        assert!(!model.can_delete_col(0));
        assert_eq!(model.delete_col(0, 0), None);

        let out = model.serialize();
        assert!(out.starts_with("> | A"));
        assert!(out.contains("\r\n> |"));
        assert!(!out.ends_with("\r\n"));
    }

    #[test]
    fn detect_tables_skips_frontmatter_fences_and_invalid_delimiters() {
        let md = "\
---
title: Demo
---
| not | a table |
just prose | with pipe

```markdown
| inside | code |
| --- | --- |
| skip | me |
```

| 项 | 值 |
| --- | ---: |
| 延迟 | 16ms |
后接正文没有空行

| A | B |
| --- |
";
        let tables = detect_tables(md);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].start_line, 12);
        assert_eq!(tables[0].end_line, 14);
        assert_eq!(tables[0].model.cell(1, 0), "延迟");
        assert_eq!(tables[0].model.alignment(1), TableAlign::Right);
    }

    #[test]
    fn pipe_ranges_and_column_lookup_handle_escaped_pipes() {
        let line = r"| 一 | a \| b | 末 |";
        let ranges = source_cell_pipe_ranges(line);
        assert_eq!(ranges.len(), 3);
        assert_eq!(line[ranges[1].0..ranges[1].1].trim(), r"a \| b");
        assert_eq!(column_at_byte(line, ranges[0].0), 0);
        assert_eq!(column_at_byte(line, ranges[1].0 + 4), 1);
        assert_eq!(column_at_byte(line, ranges[2].0), 2);
        assert_eq!(source_cell_byte_span(line, 1).unwrap().1, r"a \| b");
    }
}
