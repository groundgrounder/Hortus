// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态原生可视化表格的纯数据模型：无损解析、安全转义、CJK 宽度对齐序列化及带边界保护的行列/对齐操作。
//! 与 `crates/hortus-document/src/media.rs` 保持 100% 一致的列拆分、宽度度量与对齐符号口径。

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

/// 与 `crates/hortus-document/src/media.rs::source_width` 保持同口径：
/// ASCII 计 1，组合音标/变体选择符计 0，其余字符（含 CJK 与全角符号）计 2。
pub fn source_width(text: &str) -> usize {
    text.chars()
        .map(|c| {
            if c.is_ascii() {
                1
            } else if matches!(c, '\u{300}'..='\u{36f}' | '\u{fe00}'..='\u{fe0f}') {
                0
            } else {
                2
            }
        })
        .sum()
}

/// 将用户输入的单元格文本规范化为安全的 GFM 单元格源码：
/// - 换行符（`\r\n` / `\n` / `\r`）替换为 `<br>`；
/// - 去除首尾水平空格/制表符；
/// - 仅将未转义的 `|` 转义为 `\|`，不重复转义已存在的 `\|`。
pub fn escape_cell_for_gfm(raw: &str) -> String {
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

/// 与 `crates/hortus-document/src/media.rs::source_columns` 一致的单行管道切分逻辑。
fn split_source_columns(line: &str) -> impl Iterator<Item = &str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = if line.ends_with('|')
        && line[..line.len() - 1]
            .bytes()
            .rev()
            .take_while(|b| *b == b'\\')
            .count()
            % 2
            == 0
    {
        &line[..line.len() - 1]
    } else {
        line
    };
    let mut cells = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if character == '|' && !escaped {
            cells.push(line[start..index].trim());
            start = index + 1;
        }
        escaped = character == '\\' && !escaped;
    }
    cells.push(line[start..].trim());
    cells.into_iter()
}

pub fn source_columns(line: &str) -> Vec<&str> {
    split_source_columns(line).collect()
}

/// Map an edit cell to the trimmed source span, keeping an empty cell at
/// its original delimiter and ignoring quote and indentation prefixes.
pub(crate) fn source_cell_span(line: &str, column: usize) -> Option<(usize, &str)> {
    let prefix = leading_table_prefix(line);
    let cell = split_source_columns(&line[prefix.len()..]).nth(column)?;
    let byte_start = cell.as_ptr() as usize - line.as_ptr() as usize;
    Some((line[..byte_start].chars().count(), cell))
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

impl TableEditorModel {
    /// 从原始 GFM 表格文本切片无损解析模型，保留缩进/`> ` 引用前缀、行尾风格、对齐与各单元格源码。
    pub fn parse(raw: &str) -> Option<Self> {
        let line_ending = if raw.contains("\r\n") { "\r\n" } else { "\n" }.to_string();
        let trailing_newline = raw.ends_with('\n');
        let raw_lines: Vec<&str> = raw.lines().collect();
        if raw_lines.len() < 2 {
            return None;
        }

        // 跳过尾随纯空行（如果有）
        let mut usable_end = raw_lines.len();
        while usable_end > 0 && raw_lines[usable_end - 1].trim().is_empty() {
            usable_end -= 1;
        }
        let lines = &raw_lines[..usable_end];
        if lines.len() < 2 {
            return None;
        }

        // 计算所有表格行共享的前导缩进或引用前缀（仅由 ' ' / '\t' / '>' 构成）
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
            line_ending,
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

    pub fn alignment(&self, col: usize) -> TableAlign {
        self.alignments
            .get(col)
            .copied()
            .unwrap_or(TableAlign::Left)
    }

    /// 更新单元格源码（自动执行安全转义）；返回是否有实质变化。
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

    /// 序列化为整洁对齐的 GFM 表格源码，复用 `media.rs` 宽度与对齐口径（每列最小宽 3）。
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
                    .map(|c| escape_cell_for_gfm(r.get(c).map(String::as_str).unwrap_or("")))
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

        // 第 0 行：表头
        append_data_row(&mut out, &escaped_rows[0]);

        // 第 1 行：对齐分隔行（与 media.rs:540-543 口径完全一致）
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

        // 第 2..N 行：数据行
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
