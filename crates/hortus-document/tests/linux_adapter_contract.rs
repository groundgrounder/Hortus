// Hortus - Core document model
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Compile-and-behavior contract tests verifying `apps/linux` thin adapters directly.

#[path = "../../../apps/linux/src/render/code_syntax.rs"]
mod linux_code_syntax;

#[path = "../../../apps/linux/src/editor/table_editor_model.rs"]
mod linux_table_model;

#[test]
fn linux_code_syntax_adapter_exports_and_highlights() {
    use hortus_document::code_syntax::CodeLanguage;
    use linux_code_syntax::{
        SyntaxKind, SyntaxSpan, extract_fence_language, find_opening_fence_line, highlight_code,
    };

    assert_eq!(CodeLanguage::from_label(Some("rs")), CodeLanguage::Rust);
    assert_eq!(SyntaxKind::Keyword.tag_name(), "syn_keyword");
    assert_eq!(
        extract_fence_language("```rust title=x\n"),
        Some("rust".into())
    );
    let md = "```python\nprint(1)\n```\n";
    let body_b0 = md.find("print").unwrap();
    let (_, fence_line) = find_opening_fence_line(md, 0, body_b0).unwrap();
    assert_eq!(fence_line, "```python");

    let spans: Vec<SyntaxSpan> = highlight_code("pub fn run() { let x = 42; }", Some("rust"));
    assert!(
        spans
            .iter()
            .any(|s| s.kind == SyntaxKind::Keyword && s.char_start == 0)
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind == SyntaxKind::Number && s.char_end > s.char_start)
    );
}

#[test]
fn linux_table_editor_model_adapter_exports_and_round_trips() {
    use hortus_document::table_model::{source_columns, unescape_cell_for_display};
    use linux_table_model::{
        TableAction, TableAlign, TableEditorModel, escape_cell_for_gfm, escape_cell_for_padded_gfm,
        source_cell_span, source_width,
    };

    let _ = TableAction::InsertRowBelow;
    assert_eq!(source_width("中文a"), 5);
    assert_eq!(source_columns("| a | b |"), vec!["a", "b"]);
    assert_eq!(source_cell_span("| a | b |", 1), Some((6, "b")));
    assert_eq!(escape_cell_for_gfm("a | b"), r"a \| b");
    assert_eq!(escape_cell_for_gfm(r"a \| b"), r"a \| b");
    assert_eq!(escape_cell_for_gfm(r"a \\| b"), r"a \\\| b");
    assert_eq!(escape_cell_for_gfm(r"$\alpha$"), r"$\alpha$");
    assert_eq!(escape_cell_for_gfm(r"path\"), r"path\\");
    assert_eq!(escape_cell_for_padded_gfm(r"path\"), r"path\");
    assert_eq!(escape_cell_for_padded_gfm("a | b"), r"a \| b");
    assert_eq!(unescape_cell_for_display("`<br>`"), "`<br>`");

    let mut model = TableEditorModel::parse("| H |\n| :--- |\n| v |\n").unwrap();
    assert_eq!(model.alignment(0), TableAlign::Left);
    assert!(model.set_cell(1, 0, r"$\alpha + \beta$"));
    assert!(model.serialize().contains(r"$\alpha + \beta$"));
}
