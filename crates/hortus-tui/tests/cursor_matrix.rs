mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use hortus_config::InMemoryApiSecretStore;
use hortus_tui::app::{apply_paste_event, handle_workspace_mouse};
use hortus_tui::doc::layout::{RowKind, VisualPos};
use hortus_tui::doc::{DrawerId, Mode, SourcePos, WrapAffinity};
use hortus_tui::i18n::Lang;
use hortus_tui::tty::ProtoArg;
use hortus_tui::ui::grapheme_width;
use hortus_tui::workspace::{LiveApiConnectionTester, OpenOptions, Workspace, WorkspaceEnv};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

fn open_doc(path: &Path, mode: Mode, proto: ProtoArg, cols: u16, rows: u16) -> WorkspaceHarness {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open(
        path,
        OpenOptions {
            mode: Some(mode),
            proto_arg: Some(proto),
            theme: Some("catppuccin_mocha".into()),
            lang: Lang::Zh,
        },
        env,
    )
    .unwrap();
    WorkspaceHarness::new(ws, cols, rows)
}

fn assert_every_glyph_column_aligns(h: &mut WorkspaceHarness, line: usize, label: &str) {
    let text = h.ws.active_session().text();
    let line_text = text.split('\n').nth(line).unwrap_or("").to_owned();
    let glyphs: Vec<(usize, String)> = line_text
        .grapheme_indices(true)
        .map(|(b, g)| (b, g.to_owned()))
        .collect();
    assert!(
        !glyphs.is_empty(),
        "{label}: sample line {line} must contain glyphs"
    );
    for (byte_col, glyph) in glyphs {
        {
            let session = h.ws.active_session_mut();
            session.cursor = SourcePos { line, byte_col };
            session.cursor_affinity = WrapAffinity::Downstream;
            session.active_table_cell = None;
            session.pending_table_space = None;
            session.free_scroll = false;
            session.collapsed_drawer = None;
        }
        h.frame();
        let (cx, cy) = h.last_overlay.cursor_screen.unwrap_or_else(|| {
            panic!("{label}: cursor hidden at line {line} byte {byte_col} glyph {glyph:?}")
        });
        let symbol = h
            .buffer()
            .cell((cx, cy))
            .map(|cell| cell.symbol().to_owned())
            .unwrap_or_default();
        assert_eq!(
            symbol, glyph,
            "{label}: cursor_screen ({cx},{cy}) glyph mismatch at line {line} byte {byte_col}"
        );
        h.click(cx, cy);
        assert_eq!(
            h.ws.active_session().cursor,
            SourcePos { line, byte_col },
            "{label}: click ({cx},{cy}) mapped wrong at line {line} byte {byte_col} glyph {glyph:?}"
        );
    }
}

fn assert_bidirectional_monotonic(
    h: &mut WorkspaceHarness,
    label: &str,
    step_down: KeyCode,
    step_up: KeyCode,
    expect_last_line: usize,
) {
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    let mut visited_down = HashSet::new();
    let mut prev_pos = h.ws.active_session().cursor;
    let mut prev_aff = h.ws.active_session().cursor_affinity;
    let mut prev_vrow = h
        .layout()
        .source_to_visual_with_affinity(prev_pos, prev_aff)
        .vrow;
    visited_down.insert((prev_pos.line, prev_pos.byte_col, prev_aff));

    for step in 0..400 {
        h.press(step_down, KeyModifiers::NONE);
        h.frame();
        let next_pos = h.ws.active_session().cursor;
        let next_aff = h.ws.active_session().cursor_affinity;
        let next_vrow = h
            .layout()
            .source_to_visual_with_affinity(next_pos, next_aff)
            .vrow;
        if next_pos == prev_pos && next_aff == prev_aff {
            if prev_pos.line == expect_last_line {
                break;
            }
            panic!(
                "{label} ({step_down:?}) stalled before last line {expect_last_line} at step {step}: {prev_pos:?} (vrow {prev_vrow})"
            );
        }
        assert!(
            next_pos.line > prev_pos.line
                || (next_pos.line == prev_pos.line
                    && (next_pos.byte_col > prev_pos.byte_col || next_vrow > prev_vrow)),
            "{label} ({step_down:?}) moved backwards at step {step}: {prev_pos:?} -> {next_pos:?} (vrow {prev_vrow} -> {next_vrow})"
        );
        let key = (next_pos.line, next_pos.byte_col, next_aff);
        assert!(
            visited_down.insert(key),
            "{label} ({step_down:?}) entered cycle at {key:?}"
        );
        prev_pos = next_pos;
        prev_aff = next_aff;
        prev_vrow = next_vrow;
    }
    assert_eq!(
        h.ws.active_session().cursor.line,
        expect_last_line,
        "{label} ({step_down:?}) failed to reach last line {expect_last_line}"
    );

    let mut visited_up = HashSet::new();
    let mut prev_pos = h.ws.active_session().cursor;
    let mut prev_aff = h.ws.active_session().cursor_affinity;
    visited_up.insert((prev_pos.line, prev_pos.byte_col, prev_aff));

    for step in 0..400 {
        h.press(step_up, KeyModifiers::NONE);
        h.frame();
        let next_pos = h.ws.active_session().cursor;
        let next_aff = h.ws.active_session().cursor_affinity;
        if next_pos == prev_pos && next_aff == prev_aff {
            if prev_pos.line == 0 {
                break;
            }
            panic!("{label} ({step_up:?}) stalled before line 0 at step {step}: {prev_pos:?}");
        }
        assert!(
            next_pos.line < prev_pos.line
                || (next_pos.line == prev_pos.line && next_pos.byte_col <= prev_pos.byte_col),
            "{label} ({step_up:?}) moved forwards at step {step}: {prev_pos:?} -> {next_pos:?}"
        );
        let key = (next_pos.line, next_pos.byte_col, next_aff);
        assert!(
            visited_up.insert(key),
            "{label} ({step_up:?}) entered cycle at {key:?}"
        );
        prev_pos = next_pos;
        prev_aff = next_aff;
    }
    assert_eq!(
        h.ws.active_session().cursor.line,
        0,
        "{label} ({step_up:?}) failed to return to line 0"
    );
}

#[test]
fn full_document_monotonic_traversal_across_all_blocks_and_protocols() {
    let dir = tempfile::tempdir().unwrap();
    let mixed = dir.path().join("mixed.md");
    let mixed_src = "\
---
title: Matrix
tags: [tui]
---
# Heading One

## Heading Two

### Heading Three

Mixed **bold** `code` [[target]] $\\Delta t \\le 16\\text{ ms}$ 😀🚀 long wrap line with 中文 English 边界测试用来覆盖跨段亲和性。

```rust
let long_first_line = \"value_with_language_tag_on_right_margin_check\";
let ok = true;
```

```python
```

```mermaid
flowchart LR
  A[Input] --> B[Render]
```

$$
L(\\theta) = \\sum_{i=1}^{n} w_i
$$

$$x$$

| 列一 | 列二 |
| :--- | ---: |
| 左 | 右 |

结尾行";
    fs::write(&mixed, mixed_src).unwrap();
    let last_mixed = mixed_src.split('\n').count() - 1;

    let wrap2 = dir.path().join("wrap2.md");
    let wrap2_src = "top\n```\n123456789012345678界\n```\nbottom";
    fs::write(&wrap2, wrap2_src).unwrap();
    let last_wrap2 = wrap2_src.split('\n').count() - 1;

    let mmd = dir.path().join("solo.mmd");
    let mmd_src = "flowchart LR\n  A[Start] --> B[End]";
    fs::write(&mmd, mmd_src).unwrap();

    let toml_file = dir.path().join("cfg.toml");
    let toml_src = "[tui]\ntheme = \"catppuccin_mocha_very_long_value_that_wraps_across_lines_for_affinity_check\"\nosc66 = true";
    fs::write(&toml_file, toml_src).unwrap();

    for proto in [ProtoArg::Kitty, ProtoArg::Ascii] {
        let mut h = open_doc(&mixed, Mode::Edit, proto, 100, 22);
        assert_bidirectional_monotonic(
            &mut h,
            &format!("mixed-{proto:?}"),
            KeyCode::Down,
            KeyCode::Up,
            last_mixed,
        );
        assert_bidirectional_monotonic(
            &mut h,
            &format!("mixed-pg-{proto:?}"),
            KeyCode::PageDown,
            KeyCode::PageUp,
            last_mixed,
        );

        let mut hw = open_doc(&wrap2, Mode::Edit, proto, 24, 16);
        assert_bidirectional_monotonic(
            &mut hw,
            &format!("wrap2-{proto:?}"),
            KeyCode::Down,
            KeyCode::Up,
            last_wrap2,
        );

        // Standalone .mmd stops at last line and never wraps back to line 0.
        let mut hm = open_doc(&mmd, Mode::Edit, proto, 80, 24);
        hm.frame();
        hm.press(KeyCode::Down, KeyModifiers::NONE);
        hm.frame();
        assert_eq!(hm.ws.active_session().cursor.line, 1);
        hm.press(KeyCode::Down, KeyModifiers::NONE);
        hm.frame();
        assert_eq!(
            hm.ws.active_session().cursor.line,
            1,
            ".mmd must stay at last line"
        );

        let mut ht = open_doc(&toml_file, Mode::Edit, proto, 28, 12);
        assert_bidirectional_monotonic(
            &mut ht,
            &format!("toml-{proto:?}"),
            KeyCode::Down,
            KeyCode::Up,
            2,
        );
    }
}

#[test]
fn collapsed_diagram_and_math_drawers_skip_cleanly_and_enter_at_end_line_from_below() {
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("drawers.md");
    let src = "\
above
```mermaid
flowchart LR
  A --> B
```
mid
$$
x^2 + 1
$$
below";
    fs::write(&doc, src).unwrap();

    for proto in [ProtoArg::Kitty, ProtoArg::Ascii] {
        let mut h = open_doc(&doc, Mode::Edit, proto, 80, 30);
        // Enter Mermaid from above -> lands at start_line (1) and expands.
        h.ws.active_session_mut().set_cursor_1based(1, 1);
        h.frame();
        h.press(KeyCode::Down, KeyModifiers::NONE);
        h.frame();
        assert_eq!(h.ws.active_session().cursor.line, 1);
        assert_eq!(h.layout().active_drawer, Some(DrawerId::Diagram(0)));

        // Collapse via Esc, then Down skips entire block to line 5 ("mid").
        h.press(KeyCode::Esc, KeyModifiers::NONE);
        h.frame();
        assert_eq!(
            h.ws.active_session().collapsed_drawer,
            Some(DrawerId::Diagram(0))
        );
        h.press(KeyCode::Down, KeyModifiers::NONE);
        h.frame();
        assert_eq!(h.ws.active_session().cursor.line, 5);
        assert_eq!(h.ws.active_session().collapsed_drawer, None);

        // From "mid" (5) move Up into collapsed Mermaid -> lands at end_line (4).
        h.press(KeyCode::Up, KeyModifiers::NONE);
        h.frame();
        assert_eq!(h.ws.active_session().cursor.line, 4);

        // Enter Display Math from "mid" (5) -> lands at start_line (6) and expands.
        h.ws.active_session_mut().set_cursor_1based(6, 1);
        h.frame();
        h.press(KeyCode::Down, KeyModifiers::NONE);
        h.frame();
        assert_eq!(h.ws.active_session().cursor.line, 6);
        assert_eq!(h.layout().active_drawer, Some(DrawerId::Math(0)));

        // Collapse math via Esc, Down skips to "below" (9).
        h.press(KeyCode::Esc, KeyModifiers::NONE);
        h.frame();
        assert_eq!(
            h.ws.active_session().collapsed_drawer,
            Some(DrawerId::Math(0))
        );
        h.press(KeyCode::Down, KeyModifiers::NONE);
        h.frame();
        assert_eq!(h.ws.active_session().cursor.line, 9);

        // From "below" (9) move Up into collapsed math -> lands at end_line (8).
        h.press(KeyCode::Up, KeyModifiers::NONE);
        h.frame();
        assert_eq!(h.ws.active_session().cursor.line, 8);
    }
}

#[test]
fn cursor_screen_matches_buffer_glyphs_clicks_are_safe_and_fences_stay_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("align.md");
    fs::write(
        &doc,
        "\
intro

```rust
let alpha = 1;
```

```python
```

```mermaid
flowchart LR
  Doc --> Math
```

| A | B |
| --- | --- |
| 1 | 2 |

tail",
    )
    .unwrap();

    let mut h = open_doc(&doc, Mode::Edit, ProtoArg::Ascii, 100, 34);
    // Code block alignment: line 3 = "let alpha = 1;"
    h.ws.active_session_mut().set_cursor_1based(4, 1); // col 0 ('l')
    h.frame();
    let (cx, cy) = h.last_overlay.cursor_screen.expect("cursor visible");
    assert_eq!(h.buffer().cell((cx, cy)).unwrap().symbol(), "l");

    // Clicking that glyph column maps right back to (3, 0).
    h.click(cx, cy);
    assert_eq!(
        h.ws.active_session().cursor,
        SourcePos {
            line: 3,
            byte_col: 0
        }
    );

    // Drawer alignment: line 11 = "  Doc --> Math"
    h.ws.active_session_mut().set_cursor_1based(12, 3); // 'D'
    h.frame();
    let (dx, dy) = h.last_overlay.cursor_screen.expect("drawer cursor visible");
    assert_eq!(h.buffer().cell((dx, dy)).unwrap().symbol(), "D");
    h.click(dx, dy);
    assert_eq!(
        h.ws.active_session().cursor,
        SourcePos {
            line: 11,
            byte_col: 2
        }
    );

    // Clicking DrawerCaption collapses the expanded drawer without moving the cursor.
    let cap_vrow = h
        .layout()
        .rows
        .iter()
        .position(|r| matches!(r.kind, RowKind::DrawerCaption { .. }))
        .unwrap();
    let cur_before = h.ws.active_session().cursor;
    let cy_cap =
        h.last_overlay.content_origin_y + (cap_vrow - h.ws.active_session().scroll_row) as u16;
    h.click(h.last_overlay.content_origin_x + 2, cy_cap);
    assert_eq!(h.ws.active_session().cursor, cur_before);
    assert_eq!(
        h.ws.active_session().collapsed_drawer,
        Some(DrawerId::Diagram(0))
    );
    h.frame();

    // Clicking TableRule focuses cell (0, 0) of that table instead of jumping to (0, 0).
    let rule_vrow = h
        .layout()
        .rows
        .iter()
        .position(|r| matches!(r.kind, RowKind::TableRule))
        .unwrap();
    let tbl_start = h.layout().rows[rule_vrow].source_line.unwrap() - 1;
    let cy_rule =
        h.last_overlay.content_origin_y + (rule_vrow - h.ws.active_session().scroll_row) as u16;
    h.click(h.last_overlay.content_origin_x + 2, cy_rule);
    assert_eq!(h.ws.active_session().cursor.line, tbl_start);
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((tbl_start, 0, 0))
    );

    // Clicking blank area below document end lands at EOL of last line ("tail").
    let below_y = h.last_overlay.content_origin_y + h.last_overlay.viewport_rows - 1;
    h.click(h.last_overlay.content_origin_x, below_y);
    let last_line = h.ws.active_session().line_count() - 1;
    assert_eq!(
        h.ws.active_session().cursor,
        SourcePos {
            line: last_line,
            byte_col: 4,
        }
    );

    // Hidden fences skipped by Left/Right/Home/End.
    h.ws.active_session_mut().set_cursor_1based(4, 1); // first body line of rust block
    h.frame();
    h.press(KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(
        h.ws.active_session().cursor.line,
        1,
        "Left must skip opening fence line 2"
    );
    h.press(KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(
        h.ws.active_session().cursor.line,
        3,
        "Right must skip opening fence line 2"
    );
    h.ws.active_session_mut().set_cursor_1based(4, 8); // mid body line "let alpha = 1;"
    h.frame();
    h.press(KeyCode::Home, KeyModifiers::NONE);
    assert_eq!(
        h.ws.active_session().cursor,
        SourcePos {
            line: 3,
            byte_col: 0
        },
        "Home must stay at body line start, never jump into hidden opening fence"
    );
    h.press(KeyCode::End, KeyModifiers::NONE);
    h.press(KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(
        h.ws.active_session().cursor.line,
        5,
        "Right must skip closing fence line 4"
    );
    h.press(KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(
        h.ws.active_session().cursor.line,
        3,
        "Left must skip closing fence line 4"
    );

    // Backspace at body start must not merge the hidden opening fence above.
    let before_backspace = h.ws.active_session().text();
    h.ws.active_session_mut().set_cursor_1based(4, 1);
    h.frame();
    h.press(KeyCode::Backspace, KeyModifiers::NONE);
    assert_eq!(
        h.ws.active_session().cursor,
        SourcePos {
            line: 3,
            byte_col: 0
        },
        "Backspace must stay on body slot, never touch hidden opening fence"
    );
    assert_eq!(
        h.ws.active_session().text(),
        before_backspace,
        "Backspace at code body start must leave fence structure intact"
    );

    // Delete at code body EOL must not delete through the hidden closing fence.
    let body_eol = before_backspace.lines().nth(3).unwrap().len();
    h.ws.active_session_mut().set_cursor_1based(4, 1);
    h.frame();
    h.press(KeyCode::End, KeyModifiers::NONE);
    assert_eq!(
        h.ws.active_session().cursor,
        SourcePos {
            line: 3,
            byte_col: body_eol
        }
    );
    h.press(KeyCode::Delete, KeyModifiers::NONE);
    assert_eq!(
        h.ws.active_session().cursor,
        SourcePos {
            line: 3,
            byte_col: body_eol
        },
        "Delete at code body EOL must stay on body line"
    );
    assert_eq!(
        h.ws.active_session().text(),
        before_backspace,
        "Delete at code body EOL must not break the hidden closing fence"
    );

    // Empty python block accepts typing and Backspace returns cleanly to virtual empty slot.
    let py_fence_line_1 =
        h.ws.active_session()
            .text()
            .lines()
            .position(|l| l == "```python")
            .unwrap()
            + 1;
    h.ws.active_session_mut()
        .set_cursor_1based(py_fence_line_1 + 1, 1);
    h.frame();
    h.press(KeyCode::Char('x'), KeyModifiers::NONE);
    assert!(h.ws.active_session().text().contains("```python\nx\n```"));
    h.press(KeyCode::Backspace, KeyModifiers::NONE);
    assert!(h.ws.active_session().text().contains("```python\n```"));
    assert_eq!(
        h.ws.active_session().cursor.line,
        py_fence_line_1,
        "Backspace to empty block must land on virtual body slot, not opening fence"
    );
    let _ = grapheme_width("a");
    let _ = VisualPos { vrow: 0, col: 0 };
}

#[test]
fn short_row_table_spaces_free_scroll_wikilink_mode_and_modal_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let table_doc = dir.path().join("short_table.md");
    fs::write(&table_doc, "| a | b |\n| --- | --- |\n| c |\n").unwrap();

    let mut h = open_doc(&table_doc, Mode::Edit, ProtoArg::Ascii, 80, 20);
    // Start in header col 2 ("b").
    h.ws.active_session_mut().set_cursor_1based(1, 7);
    h.frame();
    h.press(KeyCode::Down, KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.active_session().active_table_cell, Some((0, 1, 1)));
    h.press(KeyCode::Char('x'), KeyModifiers::NONE);
    h.frame();
    let text = h.ws.active_session().text();
    let row2 = text.lines().nth(2).unwrap();
    assert!(row2.contains("| c"), "col 1 must stay 'c', got {row2:?}");
    assert!(row2.contains("| x"), "col 2 must become 'x', got {row2:?}");

    // Leading space before 'h' keeps caret before 'h' (so 'i' inserts before 'h').
    let lead_doc = dir.path().join("lead.md");
    fs::write(&lead_doc, "| col |\n| --- |\n| h |\n").unwrap();
    let mut hl = open_doc(&lead_doc, Mode::Edit, ProtoArg::Ascii, 80, 20);
    hl.ws.active_session_mut().set_cursor_1based(3, 3); // before 'h'
    hl.frame();
    hl.press(KeyCode::Char(' '), KeyModifiers::NONE);
    hl.press(KeyCode::Char('i'), KeyModifiers::NONE);
    hl.frame();
    assert!(
        hl.ws.active_session().text().contains("| ih"),
        "leading space + 'i' must produce 'ih', got:\n{}",
        hl.ws.active_session().text()
    );

    // Trailing spaces advance visual cursor and PageDown clears pending_table_space.
    hl.press(KeyCode::End, KeyModifiers::NONE);
    hl.frame();
    let (cx0, _) = hl.last_overlay.cursor_screen.unwrap();
    hl.press(KeyCode::Char(' '), KeyModifiers::NONE);
    hl.press(KeyCode::Char(' '), KeyModifiers::NONE);
    hl.frame();
    let (cx2, _) = hl.last_overlay.cursor_screen.unwrap();
    assert_eq!(cx2, cx0 + 2);
    hl.press(KeyCode::PageDown, KeyModifiers::NONE);
    assert_eq!(hl.ws.active_session().pending_table_space, None);

    // Escaped pipe `\|` editing stays aligned.
    let esc_doc = dir.path().join("esc.md");
    fs::write(&esc_doc, "| col |\n| --- |\n| a \\| b |\n").unwrap();
    let mut he = open_doc(&esc_doc, Mode::Edit, ProtoArg::Ascii, 80, 20);
    he.ws.active_session_mut().set_cursor_1based(3, 3);
    he.frame();
    he.press(KeyCode::Right, KeyModifiers::NONE);
    he.press(KeyCode::Right, KeyModifiers::NONE);
    he.press(KeyCode::Right, KeyModifiers::NONE); // after '|'
    he.press(KeyCode::Char('Z'), KeyModifiers::NONE);
    assert!(
        he.ws.active_session().text().contains(r"a \|Z b"),
        "got:\n{}",
        he.ws.active_session().text()
    );

    // Free scroll in Edit mode does not snap back to line 0 on next frame, and hides cursor off-screen.
    let long_doc = dir.path().join("long.md");
    let body = (0..60)
        .map(|i| format!("Line {i:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&long_doc, body).unwrap();
    let mut hf = open_doc(&long_doc, Mode::Edit, ProtoArg::Ascii, 80, 12);
    hf.frame();
    hf.scroll(
        hf.last_overlay.content_origin_x,
        hf.last_overlay.content_origin_y + 2,
        false,
    );
    let scrolled = hf.ws.active_session().scroll_row;
    assert!(scrolled > 0);
    hf.frame();
    assert_eq!(
        hf.ws.active_session().scroll_row,
        scrolled,
        "scroll must not snap back"
    );

    // Scroll far enough that cursor line 0 leaves viewport -> cursor hidden.
    for _ in 0..5 {
        hf.scroll(
            hf.last_overlay.content_origin_x,
            hf.last_overlay.content_origin_y + 2,
            false,
        );
    }
    hf.frame();
    assert!(hf.last_overlay.cursor_screen.is_none());

    // Keyboard input resumes cursor following.
    hf.press(KeyCode::Down, KeyModifiers::NONE);
    hf.frame();
    assert!(!hf.ws.active_session().free_scroll);
    assert!(hf.last_overlay.cursor_screen.is_some());

    // Modal exclusivity: wheel and paste never leak to underlying document.
    let before_txt = hf.ws.active_session().text();
    let before_scroll = hf.ws.active_session().scroll_row;
    hf.ws
        .open_diagram_viewer(0, "flowchart LR\n  A --> B".into());
    hf.frame();
    assert!(!apply_paste_event(&mut hf.ws, "SHOULD_NOT_LEAK"));
    let layout_ref = hf.last_layout.as_ref().unwrap();
    assert!(!handle_workspace_mouse(
        MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: hf.last_overlay.content_origin_x,
            row: hf.last_overlay.content_origin_y + 2,
            modifiers: KeyModifiers::NONE,
        },
        &mut hf.ws,
        layout_ref,
        &hf.last_overlay,
        10,
        80,
    ));
    assert_eq!(hf.ws.active_session().text().as_ref(), before_txt.as_ref());
    assert_eq!(hf.ws.active_session().scroll_row, before_scroll);
    hf.ws.diagram_viewer.open = false;
    hf.frame();

    // Settings (Ctrl+,) rejects paste and wheel without touching the document.
    hf.press(KeyCode::Char(','), KeyModifiers::CONTROL);
    hf.frame();
    assert!(hf.ws.settings.open, "Ctrl+, must open Settings");
    assert!(!apply_paste_event(&mut hf.ws, "SHOULD_NOT_LEAK"));
    let layout_ref = hf.last_layout.as_ref().unwrap();
    assert!(!handle_workspace_mouse(
        MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: hf.last_overlay.content_origin_x,
            row: hf.last_overlay.content_origin_y + 2,
            modifiers: KeyModifiers::NONE,
        },
        &mut hf.ws,
        layout_ref,
        &hf.last_overlay,
        10,
        80,
    ));
    assert_eq!(hf.ws.active_session().text().as_ref(), before_txt.as_ref());
    assert_eq!(hf.ws.active_session().scroll_row, before_scroll);
    assert!(hf.ws.settings.open);
    hf.ws.settings.open = false;
    hf.frame();

    // QuickOpen (Ctrl+P) consumes paste in its own query and rejects wheel.
    hf.press(KeyCode::Char('p'), KeyModifiers::CONTROL);
    hf.frame();
    assert!(hf.ws.quick_open.open, "Ctrl+P must open QuickOpen");
    assert!(apply_paste_event(&mut hf.ws, "SHOULD_NOT_LEAK"));
    assert_eq!(hf.ws.quick_open.query.as_str(), "SHOULD_NOT_LEAK");
    let layout_ref = hf.last_layout.as_ref().unwrap();
    assert!(!handle_workspace_mouse(
        MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: hf.last_overlay.content_origin_x,
            row: hf.last_overlay.content_origin_y + 2,
            modifiers: KeyModifiers::NONE,
        },
        &mut hf.ws,
        layout_ref,
        &hf.last_overlay,
        10,
        80,
    ));
    assert_eq!(hf.ws.active_session().text().as_ref(), before_txt.as_ref());
    assert_eq!(hf.ws.active_session().scroll_row, before_scroll);
    assert!(hf.ws.quick_open.open);
    hf.ws.quick_open.open = false;
    hf.ws.quick_open.query.clear();
    hf.frame();
    let _ = MouseButton::Left;

    // Wikilink Enter does not hijack Edit mode, follows in Read mode and via Alt+Enter.
    let vault = tempfile::tempdir().unwrap();
    fs::write(vault.path().join("alpha.md"), "See [[beta]].\n").unwrap();
    fs::write(vault.path().join("beta.md"), "# Beta\n").unwrap();
    let mut hv = open_doc(vault.path(), Mode::Edit, ProtoArg::Ascii, 120, 24);
    hv.ws.active_session_mut().set_cursor_1based(1, 7); // inside [[beta]]
    hv.frame();
    hv.press(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(hv.ws.active_tab_ref().display_name, "alpha.md");
    assert!(
        hv.ws.active_session().text().contains('\n'),
        "Enter in Edit mode must behave as normal editing newline"
    );
    hv.press(KeyCode::Backspace, KeyModifiers::NONE);
    hv.ws.active_session_mut().set_cursor_1based(1, 7);
    hv.frame();
    hv.press(KeyCode::Enter, KeyModifiers::ALT);
    assert_eq!(hv.ws.active_tab_ref().display_name, "beta.md");
    hv.ws.switch_tab(0);
    hv.ws.active_session_mut().mode = Mode::Read;
    hv.ws.active_session_mut().set_cursor_1based(1, 7);
    hv.frame();
    hv.press(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(hv.ws.active_tab_ref().display_name, "beta.md");
}

#[test]
fn cursor_screen_matches_buffer_and_clicks_for_every_glyph_column() {
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("columns.md");
    let src = "\
intro

```rust
let long_first_line = \"value_with_language_tag_on_right\";
let alpha = 1;
let 变量 = \"世界\";
```

```mermaid
flowchart LR
  Doc[文档] --> Math
```

$$
x^2 + 1
$$

tail";
    fs::write(&doc, src).unwrap();
    let mut h = open_doc(&doc, Mode::Edit, ProtoArg::Ascii, 60, 40);

    // Code block first body line carries right-side language tag and indent_cols = 1.
    h.ws.active_session_mut().set_cursor_1based(4, 1);
    h.frame();
    let first_body_vrow = h.layout().line_to_first_vrow[3];
    let first_lang = match &h.layout().rows[first_body_vrow].kind {
        RowKind::CodeSurface { lang } => lang.clone(),
        other => panic!("expected CodeSurface first body row, got {other:?}"),
    };
    assert_eq!(first_lang.as_deref(), Some("rust"));
    assert_eq!(h.layout().rows[first_body_vrow].indent_cols, 1);
    let tag_y = h.last_overlay.content_origin_y
        + (first_body_vrow - h.ws.active_session().scroll_row) as u16;
    let rows: Vec<String> = h.buffer_text().split('\n').map(str::to_owned).collect();
    assert!(
        rows.get(tag_y as usize)
            .is_some_and(|row| row.contains("rust")),
        "language tag must render at right margin; row={:?}",
        rows.get(tag_y as usize)
    );

    let samples = [
        (3, "wrapped first code line with language tag reserve"),
        (4, "ascii code line"),
        (5, "ascii+cjk wide code line"),
        (8, "mermaid opening fence drawer row"),
        (9, "mermaid flowchart drawer row"),
        (10, "mermaid cjk drawer row"),
        (11, "mermaid closing fence drawer row"),
        (13, "math opening fence drawer row"),
        (14, "math expression drawer row"),
        (15, "math closing fence drawer row"),
    ];
    for (line, label) in samples {
        assert_every_glyph_column_aligns(&mut h, line, label);
    }
}
