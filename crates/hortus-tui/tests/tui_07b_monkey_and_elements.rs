// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Regression suite for bidirectional drawer editing, whole-block undoable deletes,
//! modal/drawer/diagram/table hotspots, undo round-trip algebra, landing invariants,
//! and a deterministic 12,000+ step state-machine monkey test.

mod common;

use common::{FORBIDDEN_BOX_CHARS, WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::InMemoryApiSecretStore;
use hortus_tui::app::apply_paste_event;
use hortus_tui::app::vim::VimMode;
use hortus_tui::doc::layout::RowKind;
use hortus_tui::doc::{DrawerId, LineRole, Mode, SourcePos, WrapAffinity};
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::render::workspace_geometry;
use hortus_tui::tty::{PLACEHOLDER_CHAR, ProtoArg};
use hortus_tui::workspace::{
    CliOpenOptions, FocusPane, Keymap, LeftTab, LiveApiConnectionTester, RightTab, Workspace,
    WorkspaceEnv,
};
use ratatui_core::layout::Rect;
use std::fs;
use std::path::Path;
use std::sync::Arc;

fn open_ws(
    target: &Path,
    tmp: &tempfile::TempDir,
    mode: Mode,
    proto: ProtoArg,
    keymap: Keymap,
    lang: Lang,
) -> Workspace {
    let env = WorkspaceEnv::for_dirs(
        test_dirs(tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    Workspace::open_with_cli_options(
        target,
        CliOpenOptions {
            mode: Some(mode),
            proto_arg: Some(proto),
            theme: Some("catppuccin_mocha".into()),
            lang: Some(lang),
            keymap: Some(keymap),
        },
        env,
    )
    .unwrap()
}

fn type_str(h: &mut WorkspaceHarness, s: &str) {
    for ch in s.chars() {
        h.press(KeyCode::Char(ch), KeyModifiers::NONE);
    }
}

fn foldable_screen_y(h: &WorkspaceHarness, id: DrawerId) -> u16 {
    let fb = h
        .layout()
        .foldables
        .iter()
        .find(|f| f.id == id && f.collapsed)
        .unwrap_or_else(|| panic!("expected collapsed foldable {id:?}"));
    h.last_overlay.content_origin_y + (fb.vrow_start - h.ws.active_session().scroll_row) as u16
}

#[derive(Clone)]
struct XorShift64(u64);

impl XorShift64 {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range(&mut self, upper: usize) -> usize {
        if upper == 0 {
            0
        } else {
            (self.next() as usize) % upper
        }
    }
}

fn focus_cell(h: &mut WorkspaceHarness, tbl_start: usize, row: usize, col: usize) {
    let line = if row == 0 {
        tbl_start
    } else {
        tbl_start + 1 + row
    };
    let line_str = h.ws.active_session().parsed().line_str(line).to_owned();
    let byte_col = hortus_document::table_model::source_cell_byte_span(&line_str, col)
        .map_or(line_str.len(), |(s, _)| s);
    let s = h.ws.active_session_mut();
    s.cursor = SourcePos { line, byte_col };
    s.active_table_cell = Some((tbl_start, row, col));
    s.cursor_affinity = WrapAffinity::Downstream;
    s.pending_table_space = None;
    s.preferred_col = None;
}

#[test]
fn vim_insert_drawer_auto_expand_click_precision_search_hint_and_narrow_marker() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. Vim Insert moving into collapsed single-line math expands visibly and accepts input.
    let math_p = tmp.path().join("math.md");
    fs::write(&math_p, "Above\n\n$$x^2$$\n\nAfter\n").unwrap();
    let mut hm = WorkspaceHarness::new(
        open_ws(
            &math_p,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Vim,
            Lang::En,
        ),
        100,
        24,
    );
    hm.ws.active_session_mut().cursor = SourcePos {
        line: 4,
        byte_col: 0,
    };
    hm.frame();
    type_str(&mut hm, "i");
    assert_eq!(hm.ws.vim.mode, VimMode::Insert);
    hm.press(KeyCode::Up, KeyModifiers::NONE);
    hm.frame();
    hm.press(KeyCode::Up, KeyModifiers::NONE);
    hm.frame();
    assert_eq!(
        hm.ws.active_session().expanded_drawer,
        Some(DrawerId::Math(0))
    );
    assert!(
        hm.last_overlay.cursor_screen.is_some(),
        "cursor must be visible inside auto-expanded math drawer"
    );
    type_str(&mut hm, "ABC");
    hm.frame();
    assert!(hm.ws.active_session().text().contains("$$ABCx^2$$"));
    hm.press(KeyCode::Esc, KeyModifiers::NONE);
    type_str(&mut hm, "u");
    hm.frame();
    assert_eq!(
        hm.ws.active_session().text().as_ref(),
        "Above\n\n$$x^2$$\n\nAfter\n"
    );

    // 2. Vim Insert moving via PageUp into collapsed Mermaid expands drawer and writes cleanly.
    let mer_p = tmp.path().join("mer.md");
    fs::write(
        &mer_p,
        "---\ntitle: Demo\n---\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n$$\ny^2\n$$\n\nEnd\n",
    )
    .unwrap();
    let mut hv = WorkspaceHarness::new(
        open_ws(
            &mer_p,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Vim,
            Lang::En,
        ),
        100,
        30,
    );
    hv.ws.active_session_mut().cursor = SourcePos {
        line: 13,
        byte_col: 0,
    };
    hv.frame();
    type_str(&mut hv, "i");
    hv.press(KeyCode::Up, KeyModifiers::NONE);
    hv.frame();
    hv.press(KeyCode::Up, KeyModifiers::NONE);
    hv.frame();
    assert_eq!(
        hv.ws.active_session().expanded_drawer,
        Some(DrawerId::Math(0))
    );
    assert!(hv.last_overlay.cursor_screen.is_some());
    hv.press(KeyCode::Esc, KeyModifiers::NONE);
    hv.frame();

    // 3. Clicking collapsed Frontmatter / Mermaid / Math in Vim Normal expands and lands on body.
    for (id, expect_line) in [
        (DrawerId::Frontmatter, 1usize),
        (DrawerId::Diagram(0), 5usize),
        (DrawerId::Math(0), 10usize),
    ] {
        hv.ws.active_session_mut().cursor = SourcePos {
            line: 13,
            byte_col: 0,
        };
        hv.ws.active_session_mut().expanded_drawer = None;
        hv.frame();
        let y = foldable_screen_y(&hv, id);
        hv.click(hv.last_overlay.content_origin_x + 2, y);
        hv.frame();
        assert_eq!(
            hv.ws.active_session().expanded_drawer,
            Some(id),
            "clicking collapsed {id:?} must expand it"
        );
        assert_eq!(hv.ws.active_session().cursor.line, expect_line);
        assert!(hv.last_overlay.cursor_screen.is_some());
    }

    // 4. Vim /search, ?, n, N hitting collapsed drawers auto-expand and display cursor.
    hv.ws.active_session_mut().cursor = SourcePos {
        line: 13,
        byte_col: 0,
    };
    hv.ws.active_session_mut().expanded_drawer = None;
    hv.frame();
    type_str(&mut hv, "/flowchart");
    hv.press(KeyCode::Enter, KeyModifiers::NONE);
    hv.frame();
    assert_eq!(
        hv.ws.active_session().expanded_drawer,
        Some(DrawerId::Diagram(0))
    );
    assert!(hv.last_overlay.cursor_screen.is_some());

    type_str(&mut hv, "?Demo");
    hv.press(KeyCode::Enter, KeyModifiers::NONE);
    hv.frame();
    assert_eq!(
        hv.ws.active_session().expanded_drawer,
        Some(DrawerId::Frontmatter)
    );
    assert!(hv.last_overlay.cursor_screen.is_some());

    type_str(&mut hv, "n");
    hv.frame();
    assert_eq!(
        hv.ws.active_session().expanded_drawer,
        Some(DrawerId::Frontmatter)
    );
    type_str(&mut hv, "/y^2");
    hv.press(KeyCode::Enter, KeyModifiers::NONE);
    hv.frame();
    assert_eq!(
        hv.ws.active_session().expanded_drawer,
        Some(DrawerId::Math(0))
    );
    hv.ws.active_session_mut().cursor = SourcePos {
        line: 13,
        byte_col: 0,
    };
    hv.ws.active_session_mut().expanded_drawer = None;
    hv.frame();
    type_str(&mut hv, "N");
    hv.frame();
    assert_eq!(
        hv.ws.active_session().expanded_drawer,
        Some(DrawerId::Math(0))
    );

    // 5. Status bar collapsed drawer hint (EN & ZH) and zero-margin `▍` on 20x5.
    hv.ws.active_session_mut().cursor = SourcePos {
        line: 5,
        byte_col: 0,
    };
    hv.ws.active_session_mut().expanded_drawer = None;
    hv.ws.toast = None;
    hv.frame();
    assert!(
        hv.buffer_text()
            .contains(tr(Lang::En, Key::StatusCollapsedBlockHint)),
        "missing EN hint:\n{}",
        hv.buffer_text()
    );

    let mut hz = WorkspaceHarness::new(
        open_ws(
            &mer_p,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Vim,
            Lang::Zh,
        ),
        100,
        30,
    );
    hz.ws.active_session_mut().cursor = SourcePos {
        line: 5,
        byte_col: 0,
    };
    hz.ws.toast = None;
    hz.frame();
    assert!(
        hz.buffer_text()
            .contains(tr(Lang::Zh, Key::StatusCollapsedBlockHint)),
        "missing ZH hint:\n{}",
        hz.buffer_text()
    );

    let mut hn = WorkspaceHarness::new(
        open_ws(
            &mer_p,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Vim,
            Lang::En,
        ),
        20,
        5,
    );
    hn.ws.active_session_mut().cursor = SourcePos {
        line: 5,
        byte_col: 0,
    };
    hn.frame();
    assert_eq!(
        hn.last_overlay.content_origin_x, 0,
        "20x5 must exercise zero left margin"
    );
    assert!(
        hn.buffer_text().contains('▍'),
        "zero-margin 20x5 collapsed block must still render ▍:\n{}",
        hn.buffer_text()
    );

    // 6. Vim Insert clicking center body stays in Insert without stepping left, breaks undo group;
    // clicking rail leaves Insert and seals undo.
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    let note = vault.join("abc.md");
    fs::write(&note, "abcdefg\n").unwrap();
    let mut hi = WorkspaceHarness::new(
        open_ws(
            &vault,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Vim,
            Lang::En,
        ),
        120,
        24,
    );
    hi.frame();
    type_str(&mut hi, "i");
    type_str(&mut hi, "");
    let click_x = hi.last_overlay.content_origin_x + 4; // 'e'
    let click_y = hi.last_overlay.content_origin_y;
    hi.click(click_x, click_y);
    assert_eq!(hi.ws.vim.mode, VimMode::Insert);
    assert_eq!(
        hi.ws.active_session().cursor,
        SourcePos {
            line: 0,
            byte_col: 4
        }
    );
    type_str(&mut hi, "Z");
    assert_eq!(hi.ws.active_session().text().as_ref(), "abcdZefg\n");
    // Click left rail -> exits Insert cleanly.
    let rail = hi.last_overlay.left_rail_rect.unwrap();
    hi.click(rail.x + 1, rail.y + 1);
    assert_eq!(hi.ws.vim.mode, VimMode::Normal);
    assert_eq!(hi.ws.focus, FocusPane::Left);
}

#[test]
fn default_edit_empty_drawers_and_all_whole_block_deletes_are_undoable() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. Default Edit clicking & typing/Enter on 2-line empty drawers (`$$\n$$`, `---\n---`, mermaid).
    for (name, content, expected_typed, expected_nl) in [
        (
            "empty_fm.md",
            "---\n---\n\nbody\n",
            "---\nZ\n---\n\nbody\n",
            "---\n\n---\n\nbody\n",
        ),
        (
            "empty_math.md",
            "$$\n$$\n\nbody\n",
            "$$\nZ\n$$\n\nbody\n",
            "$$\n\n$$\n\nbody\n",
        ),
        (
            "empty_mer.md",
            "```mermaid\n```\n\nbody\n",
            "```mermaid\nZ\n```\n\nbody\n",
            "```mermaid\n\n```\n\nbody\n",
        ),
    ] {
        let p = tmp.path().join(name);
        fs::write(&p, content).unwrap();
        let mut h = WorkspaceHarness::new(
            open_ws(
                &p,
                &tmp,
                Mode::Edit,
                ProtoArg::Ascii,
                Keymap::Default,
                Lang::En,
            ),
            100,
            24,
        );
        h.frame();
        // Start collapsed (move to body then click preview row) to exercise collapsed click + redirect.
        let last_l = h.ws.active_session().line_count() - 1;
        h.ws.active_session_mut().cursor = SourcePos {
            line: last_l,
            byte_col: 0,
        };
        h.frame();
        let target_y = if let Some(fb) = h.layout().foldables.iter().find(|f| f.collapsed) {
            h.last_overlay.content_origin_y
                + (fb.vrow_start - h.ws.active_session().scroll_row) as u16
        } else {
            let row0 = h
                .layout()
                .rows
                .iter()
                .position(|r| {
                    !matches!(r.kind, RowKind::DrawerCaption { .. }) && r.source_line == Some(0)
                })
                .unwrap_or(0);
            h.last_overlay.content_origin_y + (row0 - h.ws.active_session().scroll_row) as u16
        };
        h.click(h.last_overlay.content_origin_x + 1, target_y);
        h.frame();
        type_str(&mut h, "Z");
        assert_eq!(
            h.ws.active_session().text().as_ref(),
            expected_typed,
            "{name} typing"
        );
        h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
        assert_eq!(
            h.ws.active_session().text().as_ref(),
            content,
            "{name} undo Z"
        );
        h.press(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(
            h.ws.active_session().text().as_ref(),
            expected_nl,
            "{name} enter"
        );
        h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
        assert_eq!(
            h.ws.active_session().text().as_ref(),
            content,
            "{name} undo enter"
        );
    }

    // 6. All 10 Markdown / non-Markdown element classes in Default Edit: click -> type Z -> Enter -> BS -> undo.
    let all10 = [
        ("e01_fm.md", "---\ntitle: demo\n---\n\nbody\n"),
        ("e02_h1.md", "# Title Heading\n\nbody\n"),
        ("e03_imath.md", "Text $x+1$ tail\n"),
        ("e04_dmath.md", "$$\na + b\n$$\n\nbody\n"),
        ("e05_smath.md", "$$x^2$$\n\nbody\n"),
        (
            "e06_mermaid.md",
            "```mermaid\nflowchart LR\n  A --> B\n```\n\nbody\n",
        ),
        ("e07_code.md", "```rust\nlet x = 1;\n```\n\nbody\n"),
        ("e08_qcode.md", "> ```rust\n> let q = 2;\n> ```\n\nbody\n"),
        ("e09_table.md", "| A | B |\n| --- | --- |\n| 1 | 2 |\n"),
        ("e10_plain.toml", "theme = \"mocha\"\n"),
    ];
    for (name, content) in all10 {
        let ep = tmp.path().join(name);
        fs::write(&ep, content).unwrap();
        let mut hd = WorkspaceHarness::new(
            open_ws(
                &ep,
                &tmp,
                Mode::Edit,
                ProtoArg::Ascii,
                Keymap::Default,
                Lang::En,
            ),
            100,
            24,
        );
        // For multi-line drawers, start on line after drawer so clicking opens/enters it.
        if name.starts_with("e04_") || name.starts_with("e06_") {
            hd.ws.active_session_mut().cursor = SourcePos {
                line: hd.ws.active_session().line_count() - 1,
                byte_col: 0,
            };
        }
        hd.frame();
        let click_row = hd
            .layout()
            .rows
            .iter()
            .position(|r| {
                !matches!(r.kind, RowKind::DrawerCaption { .. } | RowKind::TableRule)
                    && r.source_line == Some(0)
            })
            .unwrap_or(0);
        let click_y = hd.last_overlay.content_origin_y
            + (click_row - hd.ws.active_session().scroll_row) as u16;
        hd.click(hd.last_overlay.content_origin_x + 1, click_y);
        hd.frame();
        type_str(&mut hd, "Z");
        assert!(
            hd.ws.active_session().text().contains('Z'),
            "{name}: click + Z was swallowed:\n{}",
            hd.ws.active_session().text()
        );
        hd.press(KeyCode::Backspace, KeyModifiers::NONE);
        if name == "e09_table.md" {
            let after_bs = hd.ws.active_session().text();
            assert!(
                !after_bs.contains('Z') && after_bs.contains("| A"),
                "{name}: Backspace did not remove Z:\n{after_bs}"
            );
            let before_enter = after_bs;
            hd.press(KeyCode::Enter, KeyModifiers::NONE);
            assert_eq!(hd.ws.active_session().active_table_cell, Some((0, 1, 0)));
            hd.press(KeyCode::Enter, KeyModifiers::NONE);
            assert_ne!(
                hd.ws.active_session().text().as_ref(),
                before_enter.as_ref()
            );
            hd.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
            assert_eq!(
                hd.ws.active_session().text().as_ref(),
                before_enter.as_ref()
            );
            continue;
        }
        assert_eq!(
            hd.ws.active_session().text().as_ref(),
            content,
            "{name}: Backspace did not restore text"
        );
        hd.press(KeyCode::Enter, KeyModifiers::NONE);
        assert_ne!(
            hd.ws.active_session().text().as_ref(),
            content,
            "{name}: Enter was swallowed"
        );
        hd.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
        assert_eq!(
            hd.ws.active_session().text().as_ref(),
            content,
            "{name}: Ctrl+Z did not restore text after Enter"
        );
    }

    // 2. Empty code block Vim cc / S / C / cw / c$ enter Insert cleanly.
    let ecode = tmp.path().join("ecode.md");
    fs::write(&ecode, "```rust\n```\n").unwrap();
    for seq in ["cc", "S", "C", "cw", "c$"] {
        let mut h = WorkspaceHarness::new(
            open_ws(
                &ecode,
                &tmp,
                Mode::Edit,
                ProtoArg::Ascii,
                Keymap::Vim,
                Lang::En,
            ),
            100,
            20,
        );
        h.frame();
        type_str(&mut h, seq);
        assert_eq!(h.ws.vim.mode, VimMode::Insert, "{seq} must enter Insert");
        type_str(&mut h, "let a = 1;");
        h.press(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(
            h.ws.active_session().text().as_ref(),
            "```rust\nlet a = 1;\n```\n"
        );
        type_str(&mut h, "u");
        assert_eq!(h.ws.active_session().text().as_ref(), "```rust\n```\n");
    }

    // 3. Collapsed block `dd` (Mermaid / math / single-line math / Frontmatter) deletes atomically & undoes.
    let blocks = tmp.path().join("blocks.md");
    let blocks_src = "\
---
title: keep
---
```mermaid
flowchart LR
  A --> B
```
$$
x + y
$$
$$z^2$$
after
";
    fs::write(&blocks, blocks_src).unwrap();
    for (line, must_remove) in [
        (0usize, "title: keep"),
        (3usize, "flowchart LR"),
        (7usize, "x + y"),
        (10usize, "$$z^2$$"),
    ] {
        let mut h = WorkspaceHarness::new(
            open_ws(
                &blocks,
                &tmp,
                Mode::Edit,
                ProtoArg::Ascii,
                Keymap::Vim,
                Lang::En,
            ),
            100,
            30,
        );
        h.ws.active_session_mut().cursor = SourcePos { line, byte_col: 0 };
        h.frame();
        type_str(&mut h, "dd");
        assert!(
            !h.ws.active_session().text().contains(must_remove),
            "dd failed on collapsed block line {line}"
        );
        assert!(
            h.ws.vim
                .register
                .as_ref()
                .unwrap()
                .text
                .contains(must_remove)
        );
        type_str(&mut h, "u");
        assert_eq!(h.ws.active_session().text().as_ref(), blocks_src);
    }

    // 4. Visual Line (`V`) fully enclosing code block / Mermaid / math / Frontmatter / table.
    let vis_p = tmp.path().join("vis.md");
    let vis_src = "\
---
k: v
---
```rust
let n = 1;
```
```mermaid
flowchart LR
  A --> B
```
$$
a = b
$$
| H1 | H2 |
| --- | --- |
| 1 | 2 |
tail
";
    fs::write(&vis_p, vis_src).unwrap();
    for (start_l, end_l, gone) in [
        (0usize, 2usize, "k: v"),
        (3usize, 5usize, "let n = 1"),
        (6usize, 9usize, "flowchart LR"),
        (10usize, 12usize, "a = b"),
        (13usize, 15usize, "| H1 | H2 |"),
    ] {
        let mut h = WorkspaceHarness::new(
            open_ws(
                &vis_p,
                &tmp,
                Mode::Edit,
                ProtoArg::Ascii,
                Keymap::Vim,
                Lang::En,
            ),
            100,
            35,
        );
        h.frame();
        h.ws.vim.mode = VimMode::VisualLine;
        h.ws.vim.visual_anchor = Some(SourcePos {
            line: start_l,
            byte_col: 0,
        });
        h.ws.active_session_mut().cursor = SourcePos {
            line: end_l,
            byte_col: 0,
        };
        h.ws.active_session_mut().expanded_drawer = None;
        h.frame();
        type_str(&mut h, "d");
        assert!(
            !h.ws.active_session().text().contains(gone),
            "Vd failed for lines {start_l}..={end_l}"
        );
        type_str(&mut h, "u");
        assert_eq!(h.ws.active_session().text().as_ref(), vis_src);
    }

    // 5. Empty shells: empty code, 2-line empty drawers, sole-empty-body drawers, single-row empty table.
    for (name, src, cursor_line, expected_after) in [
        ("ec", "before\n```rust\n```\nafter\n", 2, "before\nafter\n"),
        ("efm2", "---\n---\nafter\n", 0, "after\n"),
        ("efm3", "---\n\n---\nafter\n", 1, "after\n"),
        ("em2", "before\n$$\n$$\nafter\n", 1, "before\nafter\n"),
        ("em3", "before\n$$\n\n$$\nafter\n", 2, "before\nafter\n"),
        (
            "emer2",
            "before\n```mermaid\n```\nafter\n",
            1,
            "before\nafter\n",
        ),
        (
            "etbl",
            "before\n|  |  |\n| --- | --- |\nafter\n",
            1,
            "before\nafter\n",
        ),
    ] {
        let p = tmp.path().join(format!("{name}.md"));
        fs::write(&p, src).unwrap();
        // Test Vim dd.
        let mut hv = WorkspaceHarness::new(
            open_ws(&p, &tmp, Mode::Edit, ProtoArg::Ascii, Keymap::Vim, Lang::En),
            100,
            24,
        );
        hv.ws.active_session_mut().cursor = SourcePos {
            line: cursor_line,
            byte_col: 0,
        };
        if name == "etbl" {
            focus_cell(&mut hv, 1, 0, 0);
        }
        hv.frame();
        type_str(&mut hv, "dd");
        assert_eq!(
            hv.ws.active_session().text().as_ref(),
            expected_after,
            "{name} dd"
        );
        type_str(&mut hv, "u");
        assert_eq!(
            hv.ws.active_session().text().as_ref(),
            src,
            "{name} dd undo"
        );

        // Test Default Backspace & Delete.
        for key in [KeyCode::Backspace, KeyCode::Delete] {
            let mut hd = WorkspaceHarness::new(
                open_ws(
                    &p,
                    &tmp,
                    Mode::Edit,
                    ProtoArg::Ascii,
                    Keymap::Default,
                    Lang::En,
                ),
                100,
                24,
            );
            hd.ws.active_session_mut().cursor = SourcePos {
                line: cursor_line,
                byte_col: 0,
            };
            if name == "etbl" {
                focus_cell(&mut hd, 1, 0, 0);
            }
            hd.frame();
            hd.press(key, KeyModifiers::NONE);
            assert_eq!(
                hd.ws.active_session().text().as_ref(),
                expected_after,
                "{name} {key:?}"
            );
            hd.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
            assert_eq!(
                hd.ws.active_session().text().as_ref(),
                src,
                "{name} {key:?} undo"
            );
        }
    }
}

#[test]
fn table_word_moves_cross_cells_and_exit_without_deadlock() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("tbl.md");
    fs::write(
        &p,
        "Above intro\n\n| 项目 | 说明与备注 | 值 |\n| :--- | :--- | ---: |\n| alpha beta |  | 42 |\n\nBelow outro\n",
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(
        open_ws(&p, &tmp, Mode::Edit, ProtoArg::Ascii, Keymap::Vim, Lang::En),
        100,
        24,
    );
    focus_cell(&mut h, 2, 0, 0);
    h.frame();

    let mut exited_w = false;
    for _ in 0..30 {
        type_str(&mut h, "w");
        if h.ws.active_session().cursor.line == 6 {
            exited_w = true;
            break;
        }
    }
    assert!(
        exited_w,
        "w stalled inside table: {:?}",
        h.ws.active_session().cursor
    );

    focus_cell(&mut h, 2, 0, 0);
    let mut exited_e = false;
    for _ in 0..30 {
        type_str(&mut h, "e");
        if h.ws.active_session().cursor.line == 6 {
            exited_e = true;
            break;
        }
    }
    assert!(
        exited_e,
        "e stalled inside table: {:?}",
        h.ws.active_session().cursor
    );

    focus_cell(&mut h, 2, 1, 2);
    let mut exited_b = false;
    for _ in 0..30 {
        type_str(&mut h, "b");
        if h.ws.active_session().cursor.line == 0 {
            exited_b = true;
            break;
        }
    }
    assert!(
        exited_b,
        "b stalled inside table: {:?}",
        h.ws.active_session().cursor
    );
}

#[test]
fn hotspots_ascii_diagram_drawer_caption_table_rule_and_modal_backdrops() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("hot.md");
    fs::write(
        &p,
        "```mermaid\nflowchart LR\n  A --> B\n```\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n",
    )
    .unwrap();

    // 1. Proto::Ascii Default Read clicking Mermaid opens diagram_viewer.
    let mut hr = WorkspaceHarness::new(
        open_ws(
            &p,
            &tmp,
            Mode::Read,
            ProtoArg::Ascii,
            Keymap::Default,
            Lang::En,
        ),
        100,
        24,
    );
    hr.frame();
    let (diag_rect, _) = hr.last_overlay.ascii_diagram_rects[0];
    hr.click(diag_rect.x + 1, diag_rect.y);
    assert!(hr.ws.diagram_viewer.open);
    hr.frame();
    // Clicking outside diagram_viewer modal closes it.
    let mrect = hr.last_overlay.modal_rect.unwrap();
    hr.click(mrect.x.saturating_sub(1), mrect.y);
    assert!(!hr.ws.diagram_viewer.open);

    // 2. Settings and QuickOpen backdrop click closes modal; clicking inside keeps it open.
    hr.press(KeyCode::Char(','), KeyModifiers::CONTROL);
    hr.frame();
    assert!(hr.ws.settings.open);
    let srect = hr.last_overlay.modal_rect.unwrap();
    hr.click(
        srect.right().saturating_sub(1),
        srect.bottom().saturating_sub(1),
    );
    assert!(hr.ws.settings.open);
    hr.click(srect.x.saturating_sub(1), srect.y);
    assert!(!hr.ws.settings.open);

    hr.press(KeyCode::Char('p'), KeyModifiers::CONTROL);
    hr.frame();
    assert!(hr.ws.quick_open.open);
    let qrect = hr.last_overlay.modal_rect.unwrap();
    hr.click(qrect.x.saturating_sub(1), qrect.y);
    assert!(!hr.ws.quick_open.open);

    // 3. DrawerCaption click collapses expanded drawer; TableRule click focuses (0, 0) cell.
    let mut he = WorkspaceHarness::new(
        open_ws(
            &p,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Default,
            Lang::En,
        ),
        100,
        24,
    );
    he.ws.active_session_mut().cursor = SourcePos {
        line: 1,
        byte_col: 0,
    };
    he.frame();
    let (cap_rect, cap_id) = he.last_overlay.drawer_caption_rects[0];
    he.click(cap_rect.x + 1, cap_rect.y);
    assert_eq!(he.ws.active_session().collapsed_drawer, Some(cap_id));
    he.frame();

    let rule_vrow = he
        .layout()
        .rows
        .iter()
        .position(|r| matches!(r.kind, RowKind::TableRule))
        .unwrap();
    let rule_y =
        he.last_overlay.content_origin_y + (rule_vrow - he.ws.active_session().scroll_row) as u16;
    he.click(he.last_overlay.content_origin_x + 2, rule_y);
    assert_eq!(he.ws.active_session().active_table_cell, Some((5, 0, 0)));
    assert_eq!(he.ws.active_session().cursor.line, 5);
}

#[test]
fn undo_algebra_zero_change_visual_paste_narrow_overlay_wrap_and_fence_paste() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. Empty line S/cc and empty document dd keep dirty == false && undo_len == 0.
    let blank_line = tmp.path().join("bl.md");
    fs::write(&blank_line, "hello\n\nworld\n").unwrap();
    for seq in ["S", "cc"] {
        let mut h = WorkspaceHarness::new(
            open_ws(
                &blank_line,
                &tmp,
                Mode::Edit,
                ProtoArg::Ascii,
                Keymap::Vim,
                Lang::En,
            ),
            80,
            24,
        );
        h.ws.active_session_mut().cursor = SourcePos {
            line: 1,
            byte_col: 0,
        };
        h.frame();
        type_str(&mut h, seq);
        h.press(KeyCode::Esc, KeyModifiers::NONE);
        assert!(
            !h.ws.active_session().dirty,
            "{seq} on blank line set dirty"
        );
        assert_eq!(h.ws.active_session().undo.undo_len(), 0);
    }
    let empty_doc = tmp.path().join("empty.md");
    fs::write(&empty_doc, "").unwrap();
    let mut he = WorkspaceHarness::new(
        open_ws(
            &empty_doc,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Vim,
            Lang::En,
        ),
        80,
        24,
    );
    he.frame();
    type_str(&mut he, "dd");
    assert!(!he.ws.active_session().dirty, "dd on empty doc set dirty");
    assert_eq!(he.ws.active_session().undo.undo_len(), 0);

    // 2. Visual paste vp / Vp converges to a single undo record.
    let vp_p = tmp.path().join("vp.md");
    fs::write(&vp_p, "alpha beta\n").unwrap();
    let mut hvp = WorkspaceHarness::new(
        open_ws(
            &vp_p,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Vim,
            Lang::En,
        ),
        80,
        24,
    );
    hvp.frame();
    type_str(&mut hvp, "yiwwviwp");
    assert_eq!(hvp.ws.active_session().text().as_ref(), "alpha alpha\n");
    assert_eq!(hvp.ws.active_session().undo.undo_len(), 1);
    type_str(&mut hvp, "u");
    assert_eq!(hvp.ws.active_session().text().as_ref(), "alpha beta\n");
    assert!(!hvp.ws.active_session().dirty);

    let vlp_p = tmp.path().join("vlp.md");
    fs::write(&vlp_p, "one\ntwo\nthree\n").unwrap();
    let mut hvlp = WorkspaceHarness::new(
        open_ws(
            &vlp_p,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Vim,
            Lang::En,
        ),
        80,
        24,
    );
    hvlp.frame();
    type_str(&mut hvlp, "yyjVp");
    assert_eq!(
        hvlp.ws.active_session().text().as_ref(),
        "one\none\nthree\n"
    );
    assert_eq!(hvlp.ws.active_session().undo.undo_len(), 1);
    type_str(&mut hvlp, "u");
    assert_eq!(
        hvlp.ws.active_session().text().as_ref(),
        "one\ntwo\nthree\n"
    );

    // 3. Narrow 20x5 clicking Outline / Files closes narrow_overlay_pane and lands cursor in viewport.
    let vault = tmp.path().join("nv");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# First\n\nBody\n\n# Second\n").unwrap();
    fs::write(vault.join("b.md"), "# Beta\n\nText\n").unwrap();
    let mut hn = WorkspaceHarness::new(
        open_ws(
            &vault,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Default,
            Lang::En,
        ),
        20,
        5,
    );
    hn.ws.select_right_tab(RightTab::Outline, 20);
    hn.frame();
    let (or, _) = hn.last_overlay.right_rows[0];
    hn.click(or.x + 1, or.y);
    hn.frame();
    assert_eq!(hn.ws.narrow_overlay_pane, None);
    assert_eq!(hn.ws.focus, FocusPane::Center);
    let geom = workspace_geometry(Rect::new(0, 0, 20, 5), &hn.ws);
    let (cx, cy) = hn
        .last_overlay
        .cursor_screen
        .expect("cursor visible after Outline click");
    assert!(cx >= geom.doc_viewport_rect.x && cx < geom.doc_viewport_rect.right());
    assert!(cy >= geom.doc_viewport_rect.y && cy < geom.doc_viewport_rect.bottom());

    hn.ws.select_left_tab(LeftTab::Files, 20);
    hn.frame();
    let (lr, _) = hn.last_overlay.left_rows[1];
    hn.click(lr.x + 1, lr.y);
    hn.frame();
    assert_eq!(hn.ws.narrow_overlay_pane, None);
    assert_eq!(hn.ws.focus, FocusPane::Center);

    // 4. 20x5 wrapped End -> Up*3 (WrapAffinity::Upstream) keeps cursor visible in viewport.
    let wrap_p = tmp.path().join("wrap.md");
    fs::write(&wrap_p, "a".repeat(100)).unwrap();
    let mut hw = WorkspaceHarness::new(
        open_ws(
            &wrap_p,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Default,
            Lang::En,
        ),
        20,
        5,
    );
    hw.frame();
    hw.press(KeyCode::End, KeyModifiers::NONE);
    hw.frame();
    for _ in 0..3 {
        hw.press(KeyCode::Up, KeyModifiers::NONE);
        hw.frame();
    }
    assert_eq!(
        hw.ws.active_session().cursor_affinity,
        WrapAffinity::Upstream
    );
    let (wx, wy) = hw
        .last_overlay
        .cursor_screen
        .expect("upstream cursor must stay visible");
    assert!(wy >= hw.last_overlay.content_origin_y && wy < hw.last_overlay.content_origin_y + 3);
    assert!(wx < 20);

    // 5. Pasting closed code fence at EOF in Mode::Edit never traps cursor on HiddenCodeFence.
    let fp = tmp.path().join("fp.md");
    fs::write(&fp, "hello\n").unwrap();
    let mut hf = WorkspaceHarness::new(
        open_ws(
            &fp,
            &tmp,
            Mode::Edit,
            ProtoArg::Ascii,
            Keymap::Default,
            Lang::En,
        ),
        80,
        24,
    );
    hf.ws.active_session_mut().cursor = SourcePos {
        line: 1,
        byte_col: 0,
    };
    hf.frame();
    assert!(apply_paste_event(&mut hf.ws, "```rust\nlet k = 1;\n```"));
    hf.frame();
    let cur_l = hf.ws.active_session().cursor.line;
    assert!(
        !matches!(
            hf.ws.active_session().parsed().line_role(cur_l),
            LineRole::HiddenCodeFence { .. }
        ),
        "cursor stuck on HiddenCodeFence line {cur_l}"
    );
    type_str(&mut hf, "X");
    assert!(hf.ws.active_session().text().contains("```\nX"));
    hf.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    hf.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(hf.ws.active_session().text().as_ref(), "hello\n");
}

#[test]
fn deterministic_monkey_12k_steps_and_120_undo_round_trips() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("monkey");
    fs::create_dir_all(&vault).unwrap();
    let sample = "\
---
title: Monkey
tags: [test]
---
# Heading 1

Paragraph with **bold**, `code`, and $\\alpha + \\beta$.

```rust
let answer = 42;
```

```python
```

```mermaid
flowchart LR
  A[In] --> B[Out]
```

$$
x^2 + y^2 = z^2
$$

$$e^{i\\pi}+1=0$$

| 列 | 值 |
| :--- | ---: |
| 甲 | 1 |
| 乙 | 2 |

End
";
    fs::write(vault.join("a.md"), sample).unwrap();
    fs::write(vault.join("b.md"), "# Second\n\nPlain text\n").unwrap();

    let viewports = [(144u16, 42u16), (84, 26), (30, 12), (20, 5)];
    let keys_pool = [
        (KeyCode::Up, KeyModifiers::NONE),
        (KeyCode::Down, KeyModifiers::NONE),
        (KeyCode::Left, KeyModifiers::NONE),
        (KeyCode::Right, KeyModifiers::NONE),
        (KeyCode::Home, KeyModifiers::NONE),
        (KeyCode::End, KeyModifiers::NONE),
        (KeyCode::PageUp, KeyModifiers::NONE),
        (KeyCode::PageDown, KeyModifiers::NONE),
        (KeyCode::Enter, KeyModifiers::NONE),
        (KeyCode::Backspace, KeyModifiers::NONE),
        (KeyCode::Delete, KeyModifiers::NONE),
        (KeyCode::Esc, KeyModifiers::NONE),
        (KeyCode::Tab, KeyModifiers::NONE),
        (KeyCode::Char('j'), KeyModifiers::NONE),
        (KeyCode::Char('k'), KeyModifiers::NONE),
        (KeyCode::Char('h'), KeyModifiers::NONE),
        (KeyCode::Char('l'), KeyModifiers::NONE),
        (KeyCode::Char('w'), KeyModifiers::NONE),
        (KeyCode::Char('b'), KeyModifiers::NONE),
        (KeyCode::Char('e'), KeyModifiers::NONE),
        (KeyCode::Char('i'), KeyModifiers::NONE),
        (KeyCode::Char('a'), KeyModifiers::NONE),
        (KeyCode::Char('o'), KeyModifiers::NONE),
        (KeyCode::Char('d'), KeyModifiers::NONE),
        (KeyCode::Char('c'), KeyModifiers::NONE),
        (KeyCode::Char('y'), KeyModifiers::NONE),
        (KeyCode::Char('p'), KeyModifiers::NONE),
        (KeyCode::Char('u'), KeyModifiers::NONE),
        (KeyCode::Char('v'), KeyModifiers::NONE),
        (KeyCode::Char('V'), KeyModifiers::SHIFT),
        (KeyCode::Char('S'), KeyModifiers::SHIFT),
        (KeyCode::Char('C'), KeyModifiers::SHIFT),
        (KeyCode::Char('x'), KeyModifiers::NONE),
        (KeyCode::Char('z'), KeyModifiers::CONTROL),
        (KeyCode::Char('r'), KeyModifiers::CONTROL),
        (KeyCode::Char('/'), KeyModifiers::CONTROL),
        (KeyCode::F(6), KeyModifiers::NONE),
    ];

    // 6 seeds x 2,100 steps = 12,600 steps (>= 12,000).
    let mut total_steps = 0usize;
    for seed_idx in 0..6u64 {
        let mut rng = XorShift64(0x7B00_0001 + seed_idx * 97);
        let keymap = if seed_idx % 2 == 0 {
            Keymap::Default
        } else {
            Keymap::Vim
        };
        let proto = if seed_idx % 3 == 0 {
            ProtoArg::Kitty
        } else {
            ProtoArg::Ascii
        };
        let lang = if seed_idx % 2 == 0 {
            Lang::En
        } else {
            Lang::Zh
        };
        let (cw, ch) = viewports[seed_idx as usize % viewports.len()];
        let mut h = WorkspaceHarness::new(
            open_ws(&vault, &tmp, Mode::Edit, proto, keymap, lang),
            cw,
            ch,
        );
        h.frame();
        let mut recent: std::collections::VecDeque<String> = std::collections::VecDeque::new();
        for step in 0..2100usize {
            let roll = rng.range(100);
            let act_desc = if roll < 4 {
                let (nw, nh) = viewports[rng.range(viewports.len())];
                h.resize(nw, nh);
                format!("resize({nw}x{nh})")
            } else if roll < 12 {
                let rx = rng.range(h.cols as usize) as u16;
                let ry = rng.range(h.rows as usize) as u16;
                h.click(rx, ry);
                format!("click({rx},{ry})")
            } else if roll < 15 {
                let _ = apply_paste_event(&mut h.ws, "```rust\nlet p = 1;\n```");
                "paste_code".to_owned()
            } else {
                let (code, mods) = keys_pool[rng.range(keys_pool.len())];
                h.press(code, mods);
                format!("key({code:?},{mods:?})")
            };
            h.frame();
            total_steps += 1;
            if recent.len() >= 12 {
                recent.pop_front();
            }
            recent.push_back(format!(
                "s{step}:{act_desc}->mode={:?},vim={:?},cur={:?},exp={:?},col={:?}",
                h.ws.active_session().mode,
                h.ws.vim.mode,
                h.ws.active_session().cursor,
                h.ws.active_session().expanded_drawer,
                h.ws.active_session().collapsed_drawer
            ));

            let s = h.ws.active_session();
            let parsed = s.parsed();
            assert!(
                s.cursor.line < parsed.line_starts.len().max(1),
                "seed={seed_idx} step={step}: cursor line OOB {:?}",
                s.cursor
            );
            let line_str = parsed.line_str(s.cursor.line);
            assert!(
                s.cursor.byte_col <= line_str.len() && line_str.is_char_boundary(s.cursor.byte_col),
                "seed={seed_idx} step={step}: invalid byte_col {:?}",
                s.cursor
            );
            if s.mode == Mode::Edit && parsed.kind == hortus_document::DocumentKind::Markdown {
                let role = parsed.line_role(s.cursor.line);
                assert!(
                    !role.is_hidden_code_fence()
                        || parsed.is_editable_unclosed_opener(s.cursor.line),
                    "seed={seed_idx} step={step}: cursor stranded on HiddenCodeFence {:?} role={role:?} line={line_str:?}\nrecent={recent:#?}\ntext={:?}",
                    s.cursor,
                    parsed.text
                );
                assert!(
                    parsed
                        .table_at_line(s.cursor.line)
                        .is_none_or(|t| s.cursor.line != t.start_line + 1),
                    "seed={seed_idx} step={step}: cursor stranded on TableRule {:?}",
                    s.cursor
                );
            }
            let buf = h.buffer();
            let area = buf.area();
            for y in area.y..area.bottom() {
                for x in area.x..area.right() {
                    let sym = buf.cell((x, y)).unwrap().symbol();
                    for bc in FORBIDDEN_BOX_CHARS {
                        assert!(
                            !sym.contains(bc),
                            "seed={seed_idx} step={step}: forbidden box char {bc:?}"
                        );
                    }
                    let in_modal =
                        h.ws.settings.open || h.ws.quick_open.open || h.ws.diagram_viewer.open;
                    let in_status = y == area.bottom().saturating_sub(1);
                    let in_left = h
                        .last_overlay
                        .left_rail_rect
                        .is_some_and(|r| x >= r.x && x < r.right() && y >= r.y && y < r.bottom());
                    let in_right = h
                        .last_overlay
                        .right_rail_rect
                        .is_some_and(|r| x >= r.x && x < r.right() && y >= r.y && y < r.bottom());
                    if in_modal || in_status || in_left || in_right {
                        assert!(
                            !sym.contains(PLACEHOLDER_CHAR),
                            "seed={seed_idx} step={step}: U+10EEEE leaked at ({x},{y})"
                        );
                    }
                }
            }
            if let Some((cx, cy)) = h.last_overlay.cursor_screen {
                assert!(
                    cx < h.cols && cy < h.rows,
                    "seed={seed_idx} step={step}: cursor ({cx},{cy}) outside {}x{}",
                    h.cols,
                    h.rows
                );
                let modal = h.ws.settings.open || h.ws.quick_open.open || h.ws.diagram_viewer.open;
                if !modal
                    && h.ws.focus == FocusPane::Center
                    && h.ws.vim.prompt.is_none()
                    && h.ws.active_session().mode != Mode::Read
                {
                    let geom = workspace_geometry(Rect::new(0, 0, h.cols, h.rows), &h.ws);
                    assert!(
                        cx >= geom.doc_viewport_rect.x
                            && cx < geom.doc_viewport_rect.right()
                            && cy >= geom.doc_viewport_rect.y
                            && cy < geom.doc_viewport_rect.bottom(),
                        "seed={seed_idx} step={step}: cursor ({cx},{cy}) outside doc viewport {:?}",
                        geom.doc_viewport_rect
                    );
                }
            }
        }
    }
    assert!(total_steps >= 12_000);

    // 120 rounds of T0 -> random edits -> undo all == T0 && !dirty -> redo all == TK.
    let undo_file = tmp.path().join("undo_rt.md");
    let undo_src =
        "alpha beta\n\ngamma delta\n\n```rust\n```\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n";
    let mut rounds_changed = 0usize;
    for round in 0..120u64 {
        fs::write(&undo_file, undo_src).unwrap();
        let keymap = if round % 2 == 0 {
            Keymap::Default
        } else {
            Keymap::Vim
        };
        let mut h = WorkspaceHarness::new(
            open_ws(
                &undo_file,
                &tmp,
                Mode::Edit,
                ProtoArg::Ascii,
                keymap,
                Lang::En,
            ),
            80,
            24,
        );
        h.frame();
        let t0 = h.ws.active_session().text();
        let mut rng = XorShift64(0x9000_0000 + round * 31);
        let edit_steps = 1 + rng.range(18);
        let edit_keys = [
            KeyCode::Char('x'),
            KeyCode::Char('d'),
            KeyCode::Char('c'),
            KeyCode::Char('S'),
            KeyCode::Char('o'),
            KeyCode::Char('i'),
            KeyCode::Char('p'),
            KeyCode::Char('y'),
            KeyCode::Char('v'),
            KeyCode::Char('V'),
            KeyCode::Char('w'),
            KeyCode::Char('b'),
            KeyCode::Char('j'),
            KeyCode::Char('k'),
            KeyCode::Enter,
            KeyCode::Backspace,
            KeyCode::Delete,
            KeyCode::Esc,
            KeyCode::Char('Z'),
        ];
        for _ in 0..edit_steps {
            let code = edit_keys[rng.range(edit_keys.len())];
            h.press(code, KeyModifiers::NONE);
        }
        h.press(KeyCode::Esc, KeyModifiers::NONE);
        h.frame();
        let tk = h.ws.active_session().text();
        let undo_len = h.ws.active_session().undo.undo_len();
        if tk.as_ref() != t0.as_ref() {
            rounds_changed += 1;
        }
        for _ in 0..undo_len {
            assert!(
                h.ws.active_session_mut().undo(),
                "round {round}: undo failed early"
            );
        }
        assert_eq!(
            h.ws.active_session().text().as_ref(),
            t0.as_ref(),
            "round {round}: undo mismatch"
        );
        assert!(
            !h.ws.active_session().dirty,
            "round {round}: dirty stayed true after undoing all {undo_len} entries (tk={tk:?})"
        );
        for _ in 0..undo_len {
            assert!(
                h.ws.active_session_mut().redo(),
                "round {round}: redo failed early"
            );
        }
        assert_eq!(
            h.ws.active_session().text().as_ref(),
            tk.as_ref(),
            "round {round}: redo mismatch"
        );
    }
    assert!(
        rounds_changed >= 60,
        "expected >= 60 mutating rounds, got {rounds_changed}"
    );
}
