use super::*;
use crate::theme::CATPPUCCIN_MOCHA;
use unicode_segmentation::UnicodeSegmentation;

const SAMPLE_DOC: &str = "\
---
title: Architecture Note
tags: [arch, tui]
date: 2026-12-30
---
# 标题一级 Heading One

## 二级标题 Subheading

中英文混排 **加粗重点** 与 `inline_code` 以及 [[目标文档]] 和 $x^2 + 1$ 行内公式。

这是一段非常长非常长的中文与 English 混合软折行测试段落包含 Emoji 😀🚀 用来验证双向坐标映射在折行与代理对处绝不会发生越界或崩溃。

```rust
let rendered = true;
```

```mermaid
flowchart LR
  A[输入] --> B[渲染]
```

$$
L(\\theta) = \\sum_{i=1}^{n} w_i
$$
";

fn row_plain_text(row: &VisualRow) -> String {
    row.spans.iter().map(|s| s.text.as_str()).collect()
}

fn build(text: &str, mode: Mode, proto: Proto, cursor: SourcePos, width: usize) -> VisualLayout {
    let mut raster = Rasterizer::new();
    let mut registry = ImageRegistry::default();
    build_visual_layout(LayoutParams {
        text,
        mode,
        proto,
        lang: Lang::Zh,
        cursor,
        kind: DocumentKind::Markdown,
        syntax_lang: None,
        active_table_cell: None,
        pending_table_space: None,
        content_width: width,
        collapsed_drawer: None,
        vim_drawer_opt_in: false,
        expanded_drawer: None,
        osc66_heading_scale: true,
        cell_metrics: CellMetrics::DEFAULT,
        image_registry: &mut registry,
        palette: &CATPPUCCIN_MOCHA,
        rasterizer: &mut raster,
        parsed: None,
    })
}

#[test]
fn conceal_and_reveal_toggle_and_round_trip_every_grapheme() {
    let line_idx = 9usize;
    let lines: Vec<&str> = SAMPLE_DOC.split('\n').collect();
    let concealed = build(
        SAMPLE_DOC,
        Mode::Edit,
        Proto::Ascii,
        SourcePos {
            line: 5,
            byte_col: 0,
        },
        60,
    );
    let rendered9 = row_plain_text(&concealed.rows[concealed.line_to_first_vrow[line_idx]]);
    for marker in ["**", "[[", "]]", "`", "$"] {
        assert!(!rendered9.contains(marker), "marker leaked: {rendered9}");
    }
    assert!(matches!(
        concealed.rows[0].kind,
        RowKind::FrontmatterSummary { .. }
    ));
    let rev = build(
        SAMPLE_DOC,
        Mode::Edit,
        Proto::Ascii,
        SourcePos {
            line: line_idx,
            byte_col: 0,
        },
        60,
    );
    let rev_text: String = rev.rows[rev.line_to_first_vrow[line_idx]..]
        .iter()
        .take_while(|r| r.source_line == Some(line_idx))
        .map(row_plain_text)
        .collect();
    for raw in ["**加粗重点**", "`inline_code`", "[[目标文档]]", "$x^2 + 1$"] {
        assert!(rev_text.contains(raw));
    }

    for test_line in [line_idx, 11usize] {
        let line_str = lines[test_line];
        let lyt = build(
            SAMPLE_DOC,
            Mode::Edit,
            Proto::Ascii,
            SourcePos {
                line: test_line,
                byte_col: 0,
            },
            32,
        );
        for (byte_col, g) in line_str.grapheme_indices(true) {
            let s = SourcePos {
                line: test_line,
                byte_col,
            };
            let v = lyt.source_to_visual(s);
            assert_eq!(
                lyt.visual_to_source(v),
                s,
                "mismatch at {test_line}:{byte_col} ({g:?})"
            );
        }
        let eol = SourcePos {
            line: test_line,
            byte_col: line_str.len(),
        };
        assert_eq!(lyt.visual_to_source(lyt.source_to_visual(eol)), eol);
    }
}

#[test]
fn mermaid_drawer_opens_above_diagram_and_mode_switch_preserves_anchor() {
    let lyt = build(
        SAMPLE_DOC,
        Mode::Edit,
        Proto::Kitty,
        SourcePos {
            line: 18,
            byte_col: 0,
        },
        80,
    );
    assert_eq!(lyt.active_drawer, Some(DrawerId::Diagram(0)));
    let cap = lyt
        .rows
        .iter()
        .position(|r| matches!(r.kind, RowKind::DrawerCaption { .. }))
        .unwrap();
    let img = lyt
        .rows
        .iter()
        .position(|r| matches!(r.kind, RowKind::ImageSlice { .. }))
        .unwrap();
    assert!(cap < img);

    let read = build(
        SAMPLE_DOC,
        Mode::Read,
        Proto::Kitty,
        SourcePos {
            line: 9,
            byte_col: 0,
        },
        80,
    );
    let read_scroll = read.line_to_first_vrow[9].saturating_sub(4);
    let read_off = read.line_to_first_vrow[9] - read_scroll;
    let src = build(
        SAMPLE_DOC,
        Mode::Source,
        Proto::Kitty,
        SourcePos {
            line: 9,
            byte_col: 0,
        },
        80,
    );
    let src_scroll = preserve_anchor_scroll(&read, read_scroll, 9, &src, 12);
    let src_off = src.line_to_first_vrow[9].saturating_sub(src_scroll);
    assert!(src_off.abs_diff(read_off) <= 1);
}
