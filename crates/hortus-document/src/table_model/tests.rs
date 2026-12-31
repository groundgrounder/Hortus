// Hortus - Core document model
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn escape_and_unescape_preserve_latex_matrix_pipes_and_code_span_breaks() {
    assert_eq!(escape_cell_for_gfm("  a | b  "), r"a \| b");
    assert_eq!(escape_cell_for_gfm(r"a \| b"), r"a \| b");
    assert_eq!(escape_cell_for_gfm(r"a \\| b"), r"a \\\| b");
    assert_eq!(
        escape_cell_for_gfm(r"$\alpha + \beta$"),
        r"$\alpha + \beta$"
    );
    assert_eq!(
        escape_cell_for_gfm(r"$\begin{matrix} a \\ b \end{matrix}$"),
        r"$\begin{matrix} a \\ b \end{matrix}$"
    );
    assert_eq!(escape_cell_for_gfm("`<br>`"), "`<br>`");
    assert_eq!(escape_cell_for_gfm(r"path\"), r"path\\");
    assert_eq!(escape_cell_for_gfm(r"path\\"), r"path\\");
    assert_eq!(
        escape_cell_for_gfm("l1\r\nl2\rl3\nl4"),
        "l1<br>l2<br>l3<br>l4"
    );

    assert_eq!(unescape_cell_for_display(r"a \| b"), "a | b");
    assert_eq!(unescape_cell_for_display(r"a \\\| b"), r"a \| b");
    assert_eq!(unescape_cell_for_display(r"$\\\|x\\\|$"), r"$\|x\|$");
    assert_eq!(
        unescape_cell_for_display(r"$\alpha + \beta$"),
        r"$\alpha + \beta$"
    );
    assert_eq!(
        unescape_cell_for_display(r"$\begin{matrix} a \\ b \end{matrix}$"),
        r"$\begin{matrix} a \\ b \end{matrix}$"
    );
    assert_eq!(unescape_cell_for_display(r"a \\"), r"a \\");
    assert_eq!(unescape_cell_for_display(r"path\"), r"path\");
    assert_eq!(
        unescape_cell_for_display("a<br>b<BR/>c<br />d"),
        "a\nb\nc\nd"
    );
    assert_eq!(unescape_cell_for_display("`<br>`"), "`<br>`");
    assert_eq!(
        unescape_cell_for_display("a<br>`<br>`<BR />b"),
        "a\n`<br>`\nb"
    );
    assert_eq!(unescape_cell_for_display(r"\`<br>\`"), "\\`\n\\`");
    assert_eq!(
        unescape_cell_for_display("``a `<br>` b``"),
        "``a `<br>` b``"
    );
    assert_eq!(unescape_cell_for_display("`unclosed<br>x"), "`unclosed\nx");
    assert_eq!(unescape_cell_for_display(r"`a \| b`"), "`a | b`");

    for sample in [
        r"$\alpha + \beta$",
        r"$\begin{matrix} a \\ b \end{matrix}$",
        r"$\|x\|$",
        r"a | b",
        r"a \| b",
        r"a \\",
        r"C:\tmp\x|y",
        r"path\",
        "`<br>`",
        "top\n`<br>`\nbottom",
    ] {
        let escaped = escape_display_cell_for_gfm(sample);
        assert_eq!(
            unescape_cell_for_display(&escaped),
            sample,
            "display round-trip failed for {sample:?} -> {escaped:?}"
        );
    }

    let raw = r"左 \| 中 \\ 右<br>`<br>`末";
    let disp = unescape_cell_for_display(raw);
    assert_eq!(disp, "左 | 中 \\\\ 右\n`<br>`末");
    for (disp_off, _) in disp.char_indices() {
        let src_off = display_byte_to_source_byte(raw, disp_off);
        assert_eq!(source_byte_to_display_byte(raw, src_off), disp_off);
    }
    assert_eq!(display_byte_to_source_byte(raw, disp.len()), raw.len());

    let norm_raw = r"a \\\| b";
    let norm_disp = unescape_cell_for_display(norm_raw);
    assert_eq!(norm_disp, r"a \| b");
    for (disp_off, _) in norm_disp.char_indices() {
        let src_off = display_byte_to_source_byte(norm_raw, disp_off);
        assert_eq!(source_byte_to_display_byte(norm_raw, src_off), disp_off);
    }
    assert_eq!(
        display_byte_to_source_byte(norm_raw, norm_disp.len()),
        norm_raw.len()
    );
}

#[test]
fn table_model_round_trips_latex_matrix_pipe_trailing_backslash_and_code_br() {
    let raw = concat!(
        "| 项 | 内容 |\n",
        "| :--- | :--- |\n",
        "| 公式 | $\\alpha + \\beta$ |\n",
        "| 矩阵 | $\\begin{matrix} a \\\\ b \\end{matrix}$ |\n",
        "| 管道 | a \\| b |\n",
        "| 尾部 | dir\\\\ |\n",
        "| 代码 | `<br>` |\n",
    );
    let mut model = TableEditorModel::parse(raw).expect("valid table");
    for row in 1..model.row_count() {
        let shown = model.display_cell(row, 1);
        let edited = format!("{shown} ");
        model.set_cell(row, 1, edited.trim_end());
    }
    let out = model.serialize();
    assert!(out.contains(r"$\alpha + \beta$"), "{out}");
    assert!(!out.contains(r"\\alpha"), "{out}");
    assert!(
        out.contains(r"$\begin{matrix} a \\ b \end{matrix}$"),
        "{out}"
    );
    assert!(out.contains(r"a \| b"), "{out}");
    assert!(out.contains(r"dir\\"), "{out}");
    assert!(out.contains("`<br>`"), "{out}");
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
    assert!(!model.set_cell(1, 2, r"x\|y"));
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

#[test]
fn reading_inline_matches_table_odd_backslash_decoding_and_set_cell_preserves_trailing_backslash() {
    let c0 = crate::reading::inline(r"a \| b");
    assert_eq!(c0.text, "a | b");
    let c1 = crate::reading::inline(r"a \\\| b");
    assert_eq!(c1.text, r"a \| b");
    let c2 = crate::reading::inline(r"a \\\\\| b");
    assert_eq!(c2.text, r"a \\| b");

    let mut tbl = TableEditorModel::parse("| F |\n| --- |\n| old |\n").unwrap();
    assert!(tbl.set_display_cell(1, 0, r"$\|x\|$"));
    let md = tbl.serialize();
    let doc = crate::Document::new(&md);
    let _ = doc;
    let stored_cell = TableEditorModel::parse(&md).unwrap().cell(1, 0).to_owned();
    assert_eq!(stored_cell, r"$\\\|x\\\|$");
    let math_content = crate::reading::inline(&stored_cell);
    assert_eq!(math_content.math.len(), 1);
    assert_eq!(math_content.math[0].latex, r"\|x\|");
    assert_eq!(math_content.math[0].display_source, r"$\|x\|$");

    // Trailing single backslash stays unchanged when submitted back through `set_cell`.
    let mut path_tbl = TableEditorModel::parse("| P |\n| --- |\n| path\\ |\n").unwrap();
    assert!(!path_tbl.set_cell(1, 0, r"path\"));
    assert_eq!(path_tbl.cell(1, 0), r"path\");
    // Bare `escape_cell_for_gfm` contract remains unchanged.
    assert_eq!(escape_cell_for_gfm(r"path\"), r"path\\");
}
