// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::InMemoryApiSecretStore;
use hortus_document::table_model::{escape_cell_for_gfm, unescape_cell_for_display};
use hortus_tui::app::vim::VimMode;
use hortus_tui::doc::layout::RowKind;
use hortus_tui::doc::{Mode, SourcePos, WrapAffinity};
use hortus_tui::i18n::Lang;
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::{
    Keymap, LiveApiConnectionTester, OpenOptions, RightTab, Workspace, WorkspaceEnv,
};
use std::fs;
use std::path::Path;
use std::sync::Arc;

fn open_ws(
    path: &Path,
    mode: Mode,
    keymap: Keymap,
    cols: u16,
    rows: u16,
) -> (tempfile::TempDir, WorkspaceHarness) {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws = Workspace::open(
        path,
        OpenOptions {
            mode: Some(mode),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::En,
        },
        env,
    )
    .unwrap();
    ws.keymap = keymap;
    let mut h = WorkspaceHarness::new(ws, cols, rows);
    h.frame();
    (tmp, h)
}

#[test]
fn mode_edit_hand_typed_rust_and_mermaid_fences_and_backspace_to_empty() {
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("blank.md");
    fs::write(&note, "").unwrap();

    // 1. Hand-type ```rust + Enter + let x = 1;
    let (_t, mut h) = open_ws(&note, Mode::Edit, Keymap::Default, 100, 30);
    h.type_str("```rust");
    h.frame();
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    h.frame();
    h.type_str("let x = 1;");
    h.frame();
    assert_eq!(h.ws.active_session().text().as_ref(), "```rust\nlet x = 1;");

    // 2. Hand-type ```mermaid + Enter + flowchart LR
    let note_m = vault.path().join("mermaid.md");
    fs::write(&note_m, "").unwrap();
    let (_t2, mut h2) = open_ws(&note_m, Mode::Edit, Keymap::Default, 100, 30);
    h2.type_str("```mermaid");
    h2.frame();
    h2.press(KeyCode::Enter, KeyModifiers::NONE);
    h2.frame();
    h2.type_str("flowchart LR");
    h2.frame();
    assert_eq!(
        h2.ws.active_session().text().as_ref(),
        "```mermaid\nflowchart LR"
    );

    // 3. Hand-type ``` then 3x Backspace -> empty string
    let note_b = vault.path().join("bs.md");
    fs::write(&note_b, "").unwrap();
    let (_t3, mut h3) = open_ws(&note_b, Mode::Edit, Keymap::Default, 100, 30);
    h3.type_str("```");
    h3.frame();
    for _ in 0..3 {
        h3.press(KeyCode::Backspace, KeyModifiers::NONE);
        h3.frame();
    }
    assert_eq!(h3.ws.active_session().text().as_ref(), "");
}

#[test]
fn indented_two_space_code_block_home_backspace_insert_and_align() {
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("indented.md");
    fs::write(&note, "  ```rust\n  let a = 1;\n  ```\n").unwrap();
    let (_t, mut h) = open_ws(&note, Mode::Edit, Keymap::Default, 100, 30);

    h.ws.active_session_mut().cursor = SourcePos {
        line: 1,
        byte_col: 6,
    };
    h.frame();
    h.press(KeyCode::Home, KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.active_session().cursor.line, 1);
    assert_eq!(h.ws.active_session().cursor.byte_col, 2);

    let (cx, cy) = h.last_overlay.cursor_screen.expect("cursor visible");
    assert_eq!(h.buffer().cell((cx, cy)).unwrap().symbol(), "l");

    h.press(KeyCode::Char('a'), KeyModifiers::NONE);
    h.frame();
    assert_eq!(
        h.ws.active_session().text().as_ref(),
        "  ```rust\n  alet a = 1;\n  ```\n"
    );
    let (cx2, cy2) = h.last_overlay.cursor_screen.expect("cursor visible");
    assert_eq!(h.buffer().cell((cx2, cy2)).unwrap().symbol(), "l");

    h.press(KeyCode::Backspace, KeyModifiers::NONE);
    h.frame();
    assert_eq!(
        h.ws.active_session().text().as_ref(),
        "  ```rust\n  let a = 1;\n  ```\n"
    );
}

#[test]
fn empty_code_block_protects_closing_fence_and_virtual_slot_navigation() {
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("empty_code.md");
    fs::write(&note, "```rust\n```\nafter\n").unwrap();
    let (_t, mut h) = open_ws(&note, Mode::Edit, Keymap::Default, 100, 30);

    // Backspace from start of line after closing fence must not merge closing fence.
    h.ws.active_session_mut().cursor = SourcePos {
        line: 2,
        byte_col: 0,
    };
    h.frame();
    h.press(KeyCode::Backspace, KeyModifiers::NONE);
    h.frame();
    assert_eq!(
        h.ws.active_session().text().as_ref(),
        "```rust\n```\nafter\n"
    );

    // On empty code block at start of doc, End stays byte_col 0 and Left/Right never enter backticks.
    h.ws.active_session_mut().cursor = SourcePos {
        line: 1,
        byte_col: 0,
    };
    h.frame();
    h.press(KeyCode::End, KeyModifiers::NONE);
    h.frame();
    assert_eq!(
        h.ws.active_session().cursor,
        SourcePos {
            line: 1,
            byte_col: 0
        }
    );
    h.press(KeyCode::Left, KeyModifiers::NONE);
    h.frame();
    assert_eq!(
        h.ws.active_session().cursor,
        SourcePos {
            line: 1,
            byte_col: 0
        },
        "Left at top-of-file empty code block must stay at virtual slot, not enter hidden opener"
    );
    h.press(KeyCode::Right, KeyModifiers::NONE);
    h.frame();
    assert_eq!(
        h.ws.active_session().cursor,
        SourcePos {
            line: 2,
            byte_col: 0
        },
        "Right must step out past closing fence, never into hidden backticks"
    );

    // With a preceding line, Left steps out before the empty block to line 0.
    let note2 = vault.path().join("empty_code_mid.md");
    fs::write(&note2, "before\n```rust\n```\nafter\n").unwrap();
    let (_t2, mut h2) = open_ws(&note2, Mode::Edit, Keymap::Default, 100, 30);
    h2.ws.active_session_mut().cursor = SourcePos {
        line: 2,
        byte_col: 0,
    };
    h2.frame();
    h2.press(KeyCode::Left, KeyModifiers::NONE);
    h2.frame();
    assert_eq!(
        h2.ws.active_session().cursor,
        SourcePos {
            line: 0,
            byte_col: "before".len()
        },
        "Left must step out before empty block"
    );
}

#[test]
fn plaintext_txt_and_csv_stay_isolated_in_read_and_edit() {
    let vault = tempfile::tempdir().unwrap();
    let sample = "---\ntitle: x\n---\n$10 + $20$\n| a | b |\n| --- | --- |\n";
    for name in ["notes.txt", "data.csv"] {
        let path = vault.path().join(name);
        fs::write(&path, sample).unwrap();
        for mode in [Mode::Read, Mode::Edit] {
            let (_t, h) = open_ws(&path, mode, Keymap::Default, 100, 30);
            for row in &h.layout().rows {
                assert!(
                    matches!(row.kind, RowKind::Text),
                    "{name} in {mode:?} must stay plain text, found {:?}",
                    row.kind
                );
            }
            let rendered = h.buffer_text();
            assert!(
                rendered.contains("| a | b |") && rendered.contains("$10 + $20$"),
                "{name} in {mode:?} altered literal text:\n{rendered}"
            );
        }
    }
}

#[test]
fn standalone_mmd_esc_does_not_lock_and_embedded_drawer_hides_cursor_and_marks_active_line() {
    let vault = tempfile::tempdir().unwrap();
    let mmd = vault.path().join("flow.mmd");
    fs::write(&mmd, "flowchart LR\n  A --> B\n").unwrap();
    let (_t, mut h) = open_ws(&mmd, Mode::Edit, Keymap::Default, 100, 30);
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    h.frame();
    assert!(
        h.ws.active_session().collapsed_drawer.is_none(),
        "standalone .mmd must not collapse into a locked drawer on Esc"
    );
    h.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 0,
    };
    h.frame();
    h.press(KeyCode::Char(' '), KeyModifiers::NONE);
    h.frame();
    assert!(h.ws.active_session().text().starts_with(' '));

    let note = vault.path().join("embedded.md");
    fs::write(
        &note,
        "Intro\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\nEnd\n",
    )
    .unwrap();
    let (_t2, mut h2) = open_ws(&note, Mode::Edit, Keymap::Default, 100, 30);
    h2.ws.active_session_mut().cursor = SourcePos {
        line: 3,
        byte_col: 0,
    };
    h2.frame();
    assert!(
        h2.layout()
            .rows
            .iter()
            .any(|r| r.in_drawer && r.in_active_line),
        "expanded diagram drawer must mark active cursor line"
    );
    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    h2.frame();
    assert!(h2.ws.active_session().collapsed_drawer.is_some());
    assert!(
        h2.last_overlay.cursor_screen.is_none(),
        "collapsed drawer must hide residual cursor"
    );
}

#[test]
fn table_backslash_and_pipe_round_trip_is_lossless() {
    for raw in [
        r"a \ b",
        r"a \\ b",
        r"a | b",
        r"a \| b",
        r"$\|x\|$",
        r"$\alpha + \beta$",
        r"$\begin{matrix} a \\ b \end{matrix}$",
        "`<br>`",
        r"path\",
        r"a \\",
        r"path\to|cell\\end",
    ] {
        let escaped = hortus_document::table_model::escape_display_cell_for_gfm(raw);
        assert_eq!(unescape_cell_for_display(&escaped), raw, "round-trip {raw}");
    }
    // Already-escaped pipes stay idempotent (matching Linux table_editor_tests).
    assert_eq!(escape_cell_for_gfm(r"a \| b"), r"a \| b");
    assert_eq!(escape_cell_for_gfm(r"a \\| b"), r"a \\\| b");

    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("table.md");
    let src = "| Left | Right |\n| --- | --- |\n| a \\\\ b | a \\| b |\n| edit | keep |\n";
    fs::write(&note, src).unwrap();
    let (_t, mut h) = open_ws(&note, Mode::Edit, Keymap::Default, 100, 30);

    for ch in ['1', '2', '3'] {
        let row3_slot = h
            .layout()
            .rows
            .iter()
            .flat_map(|r| r.slots.iter())
            .find(|s| s.source_line == 3 && s.table_cell == Some((0, 2, 0)) && !s.is_cell_pad)
            .copied()
            .expect("cell (2,0) slot");
        h.ws.active_session_mut().cursor = SourcePos {
            line: 3,
            byte_col: row3_slot.byte_start,
        };
        h.ws.active_session_mut().active_table_cell = Some((0, 2, 0));
        h.frame();
        h.press(KeyCode::Char(ch), KeyModifiers::NONE);
        h.frame();
    }
    let final_text = h.ws.active_session().text();
    assert!(
        final_text.contains(r"a \\ b") && final_text.contains(r"a \| b"),
        "repeated edits corrupted escapes:\n{final_text}"
    );
}

#[test]
fn pending_table_space_undo_resets_dirty_and_pending_state() {
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("space.md");
    fs::write(&note, "| a | b |\n| --- | --- |\n| 1 | 2 |\n").unwrap();

    // Default keymap: Space -> Ctrl+Z
    let (_t, mut h) = open_ws(&note, Mode::Edit, Keymap::Default, 100, 30);
    let slot = h
        .layout()
        .rows
        .iter()
        .flat_map(|r| r.slots.iter())
        .find(|s| s.source_line == 2 && s.table_cell == Some((0, 1, 0)) && !s.is_cell_pad)
        .copied()
        .unwrap();
    h.ws.active_session_mut().cursor = SourcePos {
        line: 2,
        byte_col: slot.byte_end,
    };
    h.ws.active_session_mut().active_table_cell = Some((0, 1, 0));
    h.frame();
    h.press(KeyCode::Char(' '), KeyModifiers::NONE);
    h.frame();
    assert!(h.ws.active_session().pending_table_space.is_some());
    assert!(
        !h.ws.active_session().dirty,
        "transient PendingTableSpace must not mark unchanged serialized text dirty"
    );
    h.press(KeyCode::Backspace, KeyModifiers::NONE);
    h.frame();
    assert!(h.ws.active_session().pending_table_space.is_none());
    assert!(!h.ws.active_session().dirty);

    // Vim keymap: i Space Esc does not leave phantom dirty flag
    let (_t2, mut h2) = open_ws(&note, Mode::Edit, Keymap::Vim, 100, 30);
    h2.ws.active_session_mut().cursor = SourcePos {
        line: 2,
        byte_col: slot.byte_end,
    };
    h2.ws.active_session_mut().active_table_cell = Some((0, 1, 0));
    h2.frame();
    h2.press(KeyCode::Char('i'), KeyModifiers::NONE);
    h2.press(KeyCode::Char(' '), KeyModifiers::NONE);
    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    h2.frame();
    assert!(!h2.ws.active_session().dirty);
    h2.press(KeyCode::Char('u'), KeyModifiers::NONE);
    h2.frame();
    assert!(h2.ws.active_session().pending_table_space.is_none());
    assert!(!h2.ws.active_session().dirty);
}

#[test]
fn table_cursor_edge_cases_first_col_pad_l_short_row_and_br_trailing_slot() {
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("geom.md");
    fs::write(
        &note,
        "Above long text line\n\n| left | center | right |\n| :--- | :---: | ---: |\n| a | x | y |\n| short |\n| foo<br> | z | w |\n\nBelow\n",
    )
    .unwrap();
    let (_t, mut h) = open_ws(&note, Mode::Edit, Keymap::Default, 100, 35);

    // 1. active_table_cell == None and byte_col <= 1 maps to first cell start, not right edge.
    h.ws.active_session_mut().active_table_cell = None;
    let first_col_vp = h.layout().source_to_visual_with_affinity(
        SourcePos {
            line: 4,
            byte_col: 0,
        },
        WrapAffinity::Downstream,
    );
    let first_cell_slot = h.layout().rows[first_col_vp.vrow]
        .slots
        .iter()
        .find(|s| s.table_cell == Some((2, 1, 0)) && !s.is_cell_pad)
        .copied()
        .unwrap();
    assert_eq!(first_col_vp.col, first_cell_slot.col);

    // 2. Center/right column pad_l click lands in that column, not the previous column.
    let (vrow_idx, pad_slot) = h
        .layout()
        .rows
        .iter()
        .enumerate()
        .find_map(|(vi, r)| {
            r.slots
                .iter()
                .find(|s| s.source_line == 4 && s.table_cell == Some((2, 1, 1)) && s.is_cell_pad)
                .map(|s| (vi, *s))
        })
        .expect("center column pad_l slot");
    let click_x = h.last_overlay.content_origin_x + pad_slot.col as u16;
    let click_y = h.last_overlay.content_origin_y + vrow_idx as u16;
    h.click(click_x, click_y);
    h.frame();
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((2, 1, 1)),
        "clicking center pad_l must focus column 1, not column 0"
    );

    // 3. Cross-block vertical entry into short row keeps valid cell / table target.
    let right_slot = h.layout().rows[vrow_idx]
        .slots
        .iter()
        .find(|s| s.table_cell == Some((2, 1, 2)) && !s.is_cell_pad)
        .copied()
        .unwrap();
    h.ws.active_session_mut().cursor = SourcePos {
        line: 4,
        byte_col: right_slot.byte_start,
    };
    h.ws.active_session_mut().active_table_cell = Some((2, 1, 2));
    h.frame();
    let mut pref = Some(right_slot.col);
    let target = h.layout().move_vertical_target(
        h.ws.active_session().cursor,
        WrapAffinity::Downstream,
        1,
        &mut pref,
    );
    assert_eq!(target.0.line, 5, "Down must enter short row line 5");

    // 4. <br> trailing empty sub-line has a Slot.
    let br_rows: Vec<_> = h
        .layout()
        .rows
        .iter()
        .filter(|r| {
            r.slots
                .iter()
                .any(|s| s.source_line == 6 && s.table_cell == Some((2, 3, 0)))
        })
        .collect();
    assert!(
        br_rows.len() >= 2,
        "cell ending in <br> must expose a trailing empty sub-line with a Slot"
    );
}

#[test]
fn vim_visual_ctrl_d_u_extensions_operator_pending_d5g_and_reverse_search() {
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("vim_long.md");
    let body: String = (1..=30)
        .map(|i| format!("line {i:02} alpha needle\n"))
        .collect();
    fs::write(&note, &body).unwrap();
    let (_t, mut h) = open_ws(&note, Mode::Edit, Keymap::Vim, 100, 14);

    // Visual Ctrl+D / Ctrl+U extend selection without deleting.
    h.press(KeyCode::Char('v'), KeyModifiers::NONE);
    assert_eq!(h.ws.vim.mode, VimMode::VisualChar);
    h.press(KeyCode::Char('d'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.active_session().text().as_ref(), body);
    assert!(h.ws.active_session().cursor.line > 0);
    h.press(KeyCode::Char('u'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.active_session().text().as_ref(), body);
    h.press(KeyCode::Esc, KeyModifiers::NONE);

    // Visual extensions: 2j, ^, Y, G, gg
    h.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 0,
    };
    h.press(KeyCode::Char('v'), KeyModifiers::NONE);
    h.press(KeyCode::Char('2'), KeyModifiers::NONE);
    h.press(KeyCode::Char('j'), KeyModifiers::NONE);
    h.press(KeyCode::Char('^'), KeyModifiers::NONE);
    h.press(KeyCode::Char('Y'), KeyModifiers::SHIFT);
    assert_eq!(h.ws.vim.mode, VimMode::Normal);

    // Operator-pending h / l / Arrow / Home / End
    h.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 4,
    };
    h.press(KeyCode::Char('d'), KeyModifiers::NONE);
    h.press(KeyCode::Char('l'), KeyModifiers::NONE);
    h.frame();
    assert!(h.ws.active_session().text().starts_with("line01"));
    h.press(KeyCode::Char('u'), KeyModifiers::NONE);
    h.frame();
    h.press(KeyCode::Char('d'), KeyModifiers::NONE);
    h.press(KeyCode::End, KeyModifiers::NONE);
    h.frame();
    assert!(h.ws.active_session().text().starts_with("line\n"));
    h.press(KeyCode::Char('u'), KeyModifiers::NONE);
    h.frame();

    // d5G deletes lines 1..=5 precisely.
    h.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 0,
    };
    h.press(KeyCode::Char('d'), KeyModifiers::NONE);
    h.press(KeyCode::Char('5'), KeyModifiers::NONE);
    h.press(KeyCode::Char('G'), KeyModifiers::SHIFT);
    h.frame();
    assert!(
        h.ws.active_session().text().starts_with("line 06 "),
        "d5G must delete lines 1..=5, got {:?}",
        h.ws.active_session().text().lines().next()
    );

    // ? reverse search + n/N
    h.ws.active_session_mut().cursor = SourcePos {
        line: 10,
        byte_col: 0,
    };
    h.press(KeyCode::Char('?'), KeyModifiers::NONE);
    h.type_str("needle");
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    let found1 = h.ws.active_session().cursor.line;
    assert!(found1 <= 10);
    h.press(KeyCode::Char('n'), KeyModifiers::NONE);
    let found2 = h.ws.active_session().cursor.line;
    assert!(found2 < found1, "n after ? must search backward");
    h.press(KeyCode::Char('N'), KeyModifiers::SHIFT);
    let found3 = h.ws.active_session().cursor.line;
    assert_eq!(found3, found1, "N after ? must reverse to forward");
}

#[test]
fn vim_frontmatter_single_line_math_unclosed_mermaid_and_table_guards() {
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("guards.md");
    let src = "\
---
title: demo
---
$$E = mc^2$$

| h1 | h2 |
| --- | --- |
| one two | three |

```mermaid
flowchart LR
  A --> B";
    fs::write(&note, src).unwrap();
    let (_t, mut h) = open_ws(&note, Mode::Edit, Keymap::Vim, 100, 35);

    // Collapsed frontmatter protects `x`, while `dd` atomically deletes the whole block (undoable).
    h.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 0,
    };
    h.frame();
    h.press(KeyCode::Char('x'), KeyModifiers::NONE);
    h.frame();
    assert!(
        h.ws.active_session()
            .text()
            .starts_with("---\ntitle: demo\n---")
    );
    h.press(KeyCode::Char('d'), KeyModifiers::NONE);
    h.press(KeyCode::Char('d'), KeyModifiers::NONE);
    h.frame();
    assert!(!h.ws.active_session().text().contains("title: demo"));
    h.press(KeyCode::Char('u'), KeyModifiers::NONE);
    h.frame();
    assert!(
        h.ws.active_session()
            .text()
            .starts_with("---\ntitle: demo\n---")
    );

    // Single-line $$E = mc^2$$ is protected when collapsed and expands in place on Enter.
    h.ws.active_session_mut().cursor = SourcePos {
        line: 3,
        byte_col: 0,
    };
    h.frame();
    h.press(KeyCode::Char('x'), KeyModifiers::NONE);
    assert!(h.ws.active_session().text().contains("$$E = mc^2$$"));
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.active_session().cursor.line, 3);
    assert_eq!(h.ws.active_session().cursor.byte_col, 2);

    // Unclosed mermaid last line is editable.
    let last_line = h.ws.active_session().text().lines().count() - 1;
    h.ws.active_session_mut().cursor = SourcePos {
        line: last_line,
        byte_col: 2,
    };
    h.frame();
    h.press(KeyCode::Char('x'), KeyModifiers::NONE);
    h.frame();
    assert!(
        h.ws.active_session().text().ends_with(" --> B"),
        "unclosed mermaid last line must be editable:\n{}",
        h.ws.active_session().text()
    );

    // Table guards: dd on the header is refused; w/D/C/o preserve table structure.
    h.ws.active_session_mut().cursor = SourcePos {
        line: 5,
        byte_col: 2,
    };
    h.ws.active_session_mut().active_table_cell = Some((0, 0, 0));
    h.frame();
    h.press(KeyCode::Char('d'), KeyModifiers::NONE);
    h.press(KeyCode::Char('d'), KeyModifiers::NONE);
    h.frame();
    assert!(h.ws.active_session().text().contains("| h1 | h2 |"));
    assert!(h.ws.active_session().text().contains("| --- | --- |"));

    h.ws.active_session_mut().cursor = SourcePos {
        line: 7,
        byte_col: 2,
    };
    h.ws.active_session_mut().active_table_cell = Some((0, 1, 0));
    h.frame();
    h.press(KeyCode::Char('w'), KeyModifiers::NONE);
    h.press(KeyCode::Char('D'), KeyModifiers::SHIFT);
    h.frame();
    let after_table = h.ws.active_session().text();
    let sep_line = after_table.lines().nth(6).unwrap_or("");
    assert!(
        sep_line.starts_with('|')
            && sep_line.ends_with('|')
            && sep_line.contains("---")
            && sep_line.matches('|').count() == 3,
        "table separator row corrupted:\n{after_table}"
    );
    assert!(after_table.contains("| one") && after_table.contains("three |"));

    h.press(KeyCode::Char('u'), KeyModifiers::NONE);
    assert_eq!(
        h.ws.active_session().text().lines().nth(7),
        Some("| one two | three |")
    );
    h.ws.active_session_mut().cursor = SourcePos {
        line: 7,
        byte_col: "| one ".len(),
    };
    h.frame();
    h.press(KeyCode::Char('C'), KeyModifiers::SHIFT);
    h.frame();
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(
        h.ws.active_session().text().lines().nth(7),
        Some("| one | three |"),
        "C must delete only the suffix of the current cell"
    );

    let before_open = h.ws.active_session().text();
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    h.press(KeyCode::Char('o'), KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(h.ws.active_session().cursor.line, 8);
    assert_eq!(h.ws.active_session().active_table_cell, Some((5, 2, 0)));
    let after_open = h.ws.active_session().text();
    let mut lines: Vec<_> = after_open.lines().collect();
    let new_row = lines.remove(8);
    assert_eq!(
        new_row.split('|').map(str::trim).collect::<Vec<_>>(),
        [""; 4]
    );
    assert_eq!(lines, before_open.lines().collect::<Vec<_>>());
}

#[test]
fn cross_path_resets_clear_table_cell_pending_space_and_vim_state() {
    let vault = tempfile::tempdir().unwrap();
    let a = vault.path().join("a.md");
    let b = vault.path().join("b.md");
    fs::write(&a, "# Heading\n\n| x | y |\n| --- | --- |\n| 1 | 2 |\n").unwrap();
    fs::write(&b, "# Other\n\nBody text\n").unwrap();
    let (_t, mut h) = open_ws(vault.path(), Mode::Edit, Keymap::Vim, 120, 35);

    let seed_dirty_vim_table = |h: &mut WorkspaceHarness| {
        h.ws.active_session_mut().active_table_cell = Some((0, 1, 0));
        h.ws.active_session_mut().pending_table_space = Some(hortus_tui::doc::PendingTableSpace {
            table_start_line: 0,
            row: 1,
            col: 0,
            leading: 0,
            trailing: 0,
        });
        h.ws.vim.mode = VimMode::VisualChar;
    };

    // 1. Outline jump resets state
    seed_dirty_vim_table(&mut h);
    h.ws.select_right_tab(RightTab::Outline, 120);
    h.frame();
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    assert!(h.ws.active_session().pending_table_space.is_none());

    // 2. Open-note line jump resets state
    seed_dirty_vim_table(&mut h);
    h.ws.open_note_tab("a.md", Some(1)).unwrap();
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    assert!(h.ws.active_session().active_table_cell.is_none());

    // 3. Close tab resets state
    h.ws.open_note_tab("b.md", None).unwrap();
    seed_dirty_vim_table(&mut h);
    h.ws.close_active_tab();
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    assert!(h.ws.active_session().active_table_cell.is_none());

    // 4. Settings default mode change resets Vim state
    seed_dirty_vim_table(&mut h);
    h.ws.apply_default_mode(Mode::Read);
    assert_eq!(h.ws.vim.mode, VimMode::Normal);

    // 5. External editor reload resets Vim state
    h.ws.apply_default_mode(Mode::Edit);
    seed_dirty_vim_table(&mut h);
    h.ws.reload_after_external_editor(true);
    assert_eq!(h.ws.vim.mode, VimMode::Normal);

    // 6. Mouse click resets Vim state when jumping out of table
    seed_dirty_vim_table(&mut h);
    h.frame();
    let cx = h.last_overlay.content_origin_x + 1;
    let cy = h.last_overlay.content_origin_y;
    h.click(cx, cy);
    assert!(h.ws.active_session().active_table_cell.is_none());
}
