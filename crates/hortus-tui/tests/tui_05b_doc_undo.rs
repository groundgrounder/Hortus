// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Integration tests for TUI-05B A1: CommonMark inline parsing, prose `$$...$$`,
//! fence/drawer boundaries, `PendingTableSpace`, and bounded `UndoStack`.

mod common;

use common::{WorkspaceHarness, open_ws_options, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::InMemoryApiSecretStore;
use hortus_tui::doc::layout::{RowKind, VisualLayout, VisualRow};
use hortus_tui::doc::undo::{DEFAULT_UNDO_MAX_BYTES, UndoGroupKind, UndoSnapshot, UndoStack};
use hortus_tui::doc::{Mode, PendingTableSpace, SourcePos, WrapAffinity};
use hortus_tui::i18n::Lang;
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::{Keymap, LiveApiConnectionTester, Workspace, WorkspaceEnv};
use std::fs;
use std::path::Path;
use std::sync::Arc;

fn open_ws(
    note: &Path,
    mode: Mode,
    proto: ProtoArg,
    cols: u16,
    rows: u16,
) -> (tempfile::TempDir, WorkspaceHarness) {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let mut ws = Workspace::open(note, open_ws_options(Some(mode), proto, Lang::En), env).unwrap();
    ws.keymap = Keymap::Default;
    let mut h = WorkspaceHarness::new(ws, cols, rows);
    h.frame();
    (tmp, h)
}

fn row_visible_text(row: &VisualRow) -> String {
    row.spans.iter().map(|s| s.text.as_str()).collect()
}

fn text_row_for_line(layout: &VisualLayout, line_idx: usize) -> &VisualRow {
    layout
        .rows
        .iter()
        .find(|r| r.source_line == Some(line_idx))
        .unwrap_or_else(|| panic!("missing visual row for line {line_idx}"))
}

#[test]
fn commonmark_inline_concealment_obsidian_syntax_and_osc66_h1() {
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("inline.md");
    let lines = [
        "# **Intro** [[Note|Title]]",
        "* item with *italic*",
        "2 * 3 * 4",
        "``a ` **b**``",
        "\\*escaped\\*",
        "_italic_ and __bold__ and ~~strike~~",
        "[label](https://example.com/a_b*c)",
        "[[Target|]]",
        "![[Image.png|300]]",
        "  ## Indented",
    ];
    fs::write(&note, lines.join("\n") + "\n").unwrap();

    // Non-Kitty Read mode checks inline rendering + line concealment.
    let (_tmp, h) = open_ws(&note, Mode::Read, ProtoArg::Ascii, 100, 35);
    let layout = h.layout();

    // Line 1: list marker `* ` preserved, `italic` italic.
    let r1 = text_row_for_line(layout, 1);
    assert_eq!(row_visible_text(r1), "* item with italic", "{r1:?}");
    assert!(
        r1.spans
            .iter()
            .any(|s| s.text == "italic" && s.style.italic)
    );

    // Line 2: arithmetic multiplication preserved, never paired as italic.
    let r2 = text_row_for_line(layout, 2);
    assert_eq!(row_visible_text(r2), "2 * 3 * 4", "{r2:?}");
    assert!(!r2.spans.iter().any(|s| s.style.italic));

    // Line 3: multi-backtick code span preserves inner backtick and literal `**b**`.
    let r3 = text_row_for_line(layout, 3);
    assert_eq!(row_visible_text(r3), "a ` **b**", "{r3:?}");
    assert!(r3.spans.iter().all(|s| s.style.inline_code));

    // Line 4: backslash escapes hide backslashes and keep literal asterisks.
    let r4 = text_row_for_line(layout, 4);
    assert_eq!(row_visible_text(r4), "*escaped*", "{r4:?}");
    assert!(!r4.spans.iter().any(|s| s.style.italic));

    // Line 5: `_italic_`, `__bold__`, `~~strike~~`.
    let r5 = text_row_for_line(layout, 5);
    assert_eq!(row_visible_text(r5), "italic and bold and strike", "{r5:?}");
    assert!(
        r5.spans
            .iter()
            .any(|s| s.text == "italic" && s.style.italic)
    );
    assert!(r5.spans.iter().any(|s| s.text == "bold" && s.style.bold));
    assert!(
        r5.spans
            .iter()
            .any(|s| s.text == "strike" && s.style.strike)
    );

    // Line 6: `[label](url)` conceals URL and does not italicize/em inside URL.
    let r6 = text_row_for_line(layout, 6);
    assert_eq!(row_visible_text(r6), "label", "{r6:?}");
    assert!(
        r6.spans
            .iter()
            .any(|s| s.text == "label" && s.style.wiki_link)
    );

    // Line 7: `[[Target|]]` falls back to displaying `Target`.
    let r7 = text_row_for_line(layout, 7);
    assert_eq!(row_visible_text(r7), "Target", "{r7:?}");

    // Line 8: `![[Image.png|300]]` conceals `!`, brackets, and `|300`.
    let r8 = text_row_for_line(layout, 8);
    assert_eq!(row_visible_text(r8), "Image.png", "{r8:?}");

    // Line 9: 2-space indented ATX heading recognized.
    let r9 = text_row_for_line(layout, 9);
    assert_eq!(row_visible_text(r9), "Indented", "{r9:?}");
    assert!(r9.spans.iter().any(|s| s.style.heading == 2));

    // OSC 66 H1 under Kitty emits concealed display text and aligned slots.
    let (_tmp_k, hk) = open_ws(&note, Mode::Read, ProtoArg::Kitty, 100, 35);
    let h1_row = text_row_for_line(hk.layout(), 0);
    match &h1_row.kind {
        RowKind::ScaledHeading { text, level } => {
            assert_eq!(*level, 1);
            assert_eq!(text, "Intro Title");
            assert_eq!(
                h1_row.slots.iter().filter(|s| s.visible).count(),
                "Intro Title".len()
            );
            assert!(h1_row.slots.iter().any(|s| !s.visible && s.byte_start == 0));
        }
        other => panic!("expected ScaledHeading under Kitty, got {other:?}"),
    }
}

#[test]
fn inline_double_dollar_math_preserves_prose_while_standalone_stays_display() {
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("math.md");
    fs::write(
        &note,
        "Compare $$a^2$$ and $$b^2$$ in prose.\n\n$$\nx^2 + y^2 = z^2\n$$\n",
    )
    .unwrap();

    let (_tmp, h) = open_ws(&note, Mode::Read, ProtoArg::Ascii, 100, 30);
    let layout = h.layout();

    let prose_row = text_row_for_line(layout, 0);
    let visible = row_visible_text(prose_row);
    assert!(
        visible.contains("Compare "),
        "lost prefix prose: {visible:?}"
    );
    assert!(visible.contains(" and "), "lost middle prose: {visible:?}");
    assert!(
        visible.contains(" in prose."),
        "lost suffix prose: {visible:?}"
    );
    let math_spans = prose_row
        .spans
        .iter()
        .filter(|s| s.style.inline_math)
        .count();
    assert_eq!(
        math_spans, 2,
        "expected both inline $$ formulas: {prose_row:?}"
    );

    assert!(
        layout
            .rows
            .iter()
            .any(|r| matches!(r.kind, RowKind::AsciiMath)),
        "standalone display $$ block must remain display math"
    );
}

#[test]
fn unclosed_and_empty_code_blocks_and_drawer_fence_protection() {
    // 1. Unclosed line-0 fence Enter -> Up/Left/Backspace & Right from above + body styling.
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("fence.md");
    fs::write(&note, "```rust\n").unwrap();
    let (_tmp, mut h) = open_ws(&note, Mode::Edit, ProtoArg::Ascii, 80, 24);
    h.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 7,
    };
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.active_session().cursor.line, 1);

    // Body line under unclosed opener keeps code surface styling.
    let body_row = h
        .layout()
        .rows
        .iter()
        .find(|r| r.source_line == Some(1))
        .unwrap();
    assert!(
        matches!(body_row.kind, RowKind::CodeSurface { .. })
            || body_row.spans.iter().all(|s| s.style.code_block),
        "unclosed body lost code styling: {body_row:?}"
    );

    h.press(KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(h.ws.active_session().cursor.line, 0);
    h.press(KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(h.ws.active_session().cursor.line, 1);
    h.press(KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(h.ws.active_session().cursor.line, 0);
    h.press(KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(h.ws.active_session().cursor.line, 1);
    h.press(KeyCode::Backspace, KeyModifiers::NONE);
    assert_eq!(h.ws.active_session().cursor.line, 0);
    assert_eq!(h.ws.active_session().text().as_ref(), "```rust\n");

    // 2. Closed empty code block Backspace & Delete remove the entire block (undoable).
    let empty_code = vault.path().join("empty_code.md");
    fs::write(&empty_code, "```rust\n```\n").unwrap();
    let (_t2, mut h2) = open_ws(&empty_code, Mode::Edit, ProtoArg::Ascii, 80, 24);
    h2.press(KeyCode::Backspace, KeyModifiers::NONE);
    assert_eq!(h2.ws.active_session().text().as_ref(), "");
    h2.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(h2.ws.active_session().text().as_ref(), "```rust\n```\n");
    h2.press(KeyCode::Delete, KeyModifiers::NONE);
    assert_eq!(h2.ws.active_session().text().as_ref(), "");

    // 3. Mode::Edit protects non-empty closed DrawerFence from backspace/delete,
    // while typing redirects cleanly into the drawer body.
    let drawer = vault.path().join("drawer.md");
    fs::write(&drawer, "---\ntitle: hi\n---\n\nbody\n").unwrap();
    let (_t3, mut h3) = open_ws(&drawer, Mode::Edit, ProtoArg::Ascii, 80, 24);
    h3.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 1,
    };
    let before = h3.ws.active_session().text();
    h3.ws.active_session_mut().collapsed_drawer = None;
    h3.press(KeyCode::Backspace, KeyModifiers::NONE);
    h3.press(KeyCode::Delete, KeyModifiers::NONE);
    assert_eq!(h3.ws.active_session().text(), before);
    h3.press(KeyCode::Char('X'), KeyModifiers::NONE);
    assert_eq!(
        h3.ws.active_session().text().as_ref(),
        "---\nXtitle: hi\n---\n\nbody\n"
    );

    // 4. Collapsed drawer edit only expands without modifying source text.
    let math_note = vault.path().join("dm.md");
    let orig = "$$\nx+1\n$$\n";
    fs::write(&math_note, orig).unwrap();
    let (_t4, mut h4) = open_ws(&math_note, Mode::Edit, ProtoArg::Ascii, 80, 24);
    h4.ws.active_session_mut().collapsed_drawer = Some(hortus_tui::doc::DrawerId::Math(0));
    h4.ws.active_session_mut().cursor = SourcePos {
        line: 1,
        byte_col: 0,
    };
    h4.press(KeyCode::Char('Z'), KeyModifiers::NONE);
    assert!(h4.ws.active_session().collapsed_drawer.is_none());
    assert_eq!(h4.ws.active_session().text().as_ref(), orig);
}

#[test]
fn pending_table_space_save_clears_top_undo_entry_and_undo_stack_caps_bytes() {
    // 1. save() clears top UndoEntry pending_table_space.
    let mut stack = UndoStack::with_limits(64, DEFAULT_UNDO_MAX_BYTES);
    let snap = |text: &str, v: u64, pending: Option<PendingTableSpace>| UndoSnapshot {
        text: Arc::<str>::from(text),
        cursor: SourcePos::default(),
        cursor_affinity: WrapAffinity::Downstream,
        active_table_cell: None,
        pending_table_space: pending,
        version_id: v,
    };
    let s0 = snap("a", 0, None);
    let s1 = snap(
        "ab",
        1,
        Some(PendingTableSpace {
            table_start_line: 0,
            row: 1,
            col: 0,
            leading: 0,
            trailing: 1,
        }),
    );
    stack.record(s0, s1, UndoGroupKind::Atomic);
    assert!(
        stack
            .undo_snapshot_pair(0)
            .unwrap()
            .1
            .pending_table_space
            .is_some()
    );
    stack.clear_top_pending_table_space();
    assert!(
        stack
            .undo_snapshot_pair(0)
            .unwrap()
            .1
            .pending_table_space
            .is_none()
    );

    // 2. Identical text with only pending_table_space change does not create an undo entry.
    let before_len = stack.undo_len();
    stack.record(
        snap("ab", 1, None),
        snap(
            "ab",
            2,
            Some(PendingTableSpace {
                table_start_line: 0,
                row: 1,
                col: 0,
                leading: 1,
                trailing: 0,
            }),
        ),
        UndoGroupKind::Atomic,
    );
    assert_eq!(stack.undo_len(), before_len);

    // 3. Consecutive DeleteBackward and DeleteForward coalesce into one undo entry each.
    let mut cstack = UndoStack::with_limits(64, DEFAULT_UNDO_MAX_BYTES);
    cstack.record(
        snap("abcd", 0, None),
        snap("abc", 1, None),
        UndoGroupKind::DeleteBackward {
            line: 0,
            table_cell: None,
        },
    );
    cstack.record(
        snap("abc", 1, None),
        snap("ab", 2, None),
        UndoGroupKind::DeleteBackward {
            line: 0,
            table_cell: None,
        },
    );
    assert_eq!(cstack.undo_len(), 1);
    cstack.record(
        snap("ab", 2, None),
        snap("b", 3, None),
        UndoGroupKind::DeleteForward {
            line: 0,
            table_cell: None,
        },
    );
    cstack.record(
        snap("b", 3, None),
        snap("", 4, None),
        UndoGroupKind::DeleteForward {
            line: 0,
            table_cell: None,
        },
    );
    assert_eq!(cstack.undo_len(), 2);

    // 4. 64 MiB byte cap evicts older steps while keeping >= 1 entry even for huge single docs.
    let mut bstack = UndoStack::with_limits(256, DEFAULT_UNDO_MAX_BYTES);
    let chunk = "x".repeat(8 * 1024 * 1024); // 8 MiB
    for i in 0..8u64 {
        let before = format!("{chunk}{i}");
        let after = format!("{chunk}{}", i + 1);
        bstack.record(
            snap(&before, i * 2, None),
            snap(&after, i * 2 + 1, None),
            UndoGroupKind::Atomic,
        );
    }
    assert!(
        bstack.retained_bytes() <= DEFAULT_UNDO_MAX_BYTES,
        "retained {} > {}",
        bstack.retained_bytes(),
        DEFAULT_UNDO_MAX_BYTES
    );
    assert!(bstack.undo_len() <= 4 && bstack.undo_len() >= 1);

    let mut huge_stack = UndoStack::with_limits(256, DEFAULT_UNDO_MAX_BYTES);
    let huge_a = "a".repeat(36 * 1024 * 1024);
    let huge_b = "b".repeat(36 * 1024 * 1024);
    huge_stack.record(
        snap(&huge_a, 0, None),
        snap(&huge_b, 1, None),
        UndoGroupKind::Atomic,
    );
    assert_eq!(
        huge_stack.undo_len(),
        1,
        "single step exceeding 64 MiB must still retain latest entry"
    );
}
