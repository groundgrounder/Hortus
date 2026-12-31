mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::{Directories, InMemoryApiSecretStore};
use hortus_tui::app::build_workspace_layout;
use hortus_tui::app::vim::VimMode;
use hortus_tui::doc::{DrawerId, Mode};
use hortus_tui::graphics::Rasterizer;
use hortus_tui::i18n::Lang;
use hortus_tui::render::{
    SettingsClick, desired_cursor_shape, render_workspace_frame, should_show_cursor,
    workspace_geometry,
};
use hortus_tui::tty::{
    CURSOR_RESET_SHAPE, CURSOR_STEADY_BAR, CURSOR_STEADY_BLOCK, CursorShape, FrameCommit,
    FrameWriter, Proto, ProtoArg, TerminalGuard,
};
use hortus_tui::workspace::{
    CliOpenOptions, FocusPane, Keymap, LeftTab, LiveApiConnectionTester, RightTab, SettingsTab,
    Workspace, WorkspaceEnv,
};
use ratatui_core::layout::Rect;
use std::fs;
use std::sync::Arc;

fn open_ws(
    target: &std::path::Path,
    dirs: Directories,
    mode: Option<Mode>,
    keymap: Option<Keymap>,
    lang: Option<Lang>,
) -> Workspace {
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    Workspace::open_with_cli_options(
        target,
        CliOpenOptions {
            mode,
            proto_arg: Some(ProtoArg::Ascii),
            theme: Some("catppuccin_mocha".into()),
            lang,
            keymap,
        },
        env,
    )
    .unwrap()
}

#[test]
fn keymap_priority_settings_toggle_compact_layout_and_hot_reload() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Title\n\nhello world\n").unwrap();
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    let cfg_path = dirs.config.join("config.toml");

    // 1. Default keymap has zero Vim noise in statusline.
    let ws = open_ws(&vault, dirs.clone(), Some(Mode::Edit), None, Some(Lang::En));
    assert_eq!(ws.keymap, Keymap::Default);
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    let def_frame = h.frame_text();
    assert!(!def_frame.contains("Normal"), "{def_frame}");

    // 2. Config keymap = "vim" takes effect when CLI override is absent; CLI default wins.
    fs::write(
        &cfg_path,
        "# Header comment\n[tui]\n# Keymap comment\nkeymap = \"vim\"\n",
    )
    .unwrap();
    let ws_cfg = open_ws(&vault, dirs.clone(), Some(Mode::Edit), None, Some(Lang::En));
    assert_eq!(ws_cfg.keymap, Keymap::Vim);
    let ws_cli = open_ws(
        &vault,
        dirs.clone(),
        Some(Mode::Edit),
        Some(Keymap::Default),
        Some(Lang::En),
    );
    assert_eq!(ws_cli.keymap, Keymap::Default);

    // 3. Settings Editor tab switches keymap live (click + keyboard) and clears footer cleanly.
    for (cols, rows, min_blank) in [(120u16, 36u16, 2u16), (100, 18, 1)] {
        let ws = open_ws(
            &vault,
            dirs.clone(),
            Some(Mode::Edit),
            Some(Keymap::Default),
            Some(Lang::En),
        );
        let mut h = WorkspaceHarness::new(ws, cols, rows);
        h.frame();
        h.press(KeyCode::Char(','), KeyModifiers::CONTROL);
        h.frame();
        let tab_rect = h
            .last_overlay
            .settings_tabs
            .iter()
            .find(|(_, t)| *t == SettingsTab::Editor)
            .unwrap()
            .0;
        h.click_rect(tab_rect);
        h.frame();

        let keymap_rect = h
            .last_overlay
            .settings_controls
            .iter()
            .find(|(_, a)| *a == SettingsClick::SetKeymap(Keymap::Vim))
            .unwrap()
            .0;
        let footer_rect = h
            .last_overlay
            .settings_controls
            .iter()
            .find(|(_, a)| *a == SettingsClick::OpenConfigToml)
            .unwrap()
            .0;
        let text = h.buffer_text();
        let cfg_line_idx = text
            .lines()
            .position(|l| l.contains("Config dir"))
            .expect("Config dir row must be visible");
        assert!(
            cfg_line_idx as u16 + min_blank < footer_rect.y,
            "{cols}x{rows}: Config dir y={cfg_line_idx}, footer y={}",
            footer_rect.y
        );
        assert!(keymap_rect.bottom() <= footer_rect.y);

        h.click_rect(keymap_rect);
        h.frame();
        assert_eq!(h.ws.keymap, Keymap::Vim);
        let saved = fs::read_to_string(&cfg_path).unwrap();
        assert!(saved.contains("# Header comment"), "{saved}");
        assert!(saved.contains("# Keymap comment"), "{saved}");
        assert!(saved.contains("keymap = \"vim\""), "{saved}");

        // Keyboard toggle back to Default.
        for _ in 0..3 {
            h.press(KeyCode::Down, KeyModifiers::empty());
        }
        h.press(KeyCode::Left, KeyModifiers::empty());
        assert_eq!(h.ws.keymap, Keymap::Default);
    }

    // 4. Editing and saving config.toml hot-reloads keymap and clears cli_keymap_override.
    let ws = open_ws(
        &vault,
        dirs.clone(),
        Some(Mode::Edit),
        Some(Keymap::Default),
        Some(Lang::En),
    );
    assert_eq!(ws.cli_keymap_override, Some(Keymap::Default));
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();
    h.ws.open_config_toml_tab().unwrap();
    let updated = "# Header comment\n[tui]\nkeymap = \"vim\"\n";
    let session = h.ws.active_session_mut();
    let len = session.text().encode_utf16().count();
    session.doc.replace(0, len, updated).unwrap();
    session.dirty = true;
    h.frame();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.keymap, Keymap::Vim);
    assert_eq!(h.ws.cli_keymap_override, None);
}

#[test]
fn decscusr_cursor_shape_emits_only_on_change_and_resets_on_teardown() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("cur.md");
    fs::write(&file, "hello world\n").unwrap();
    let mut ws = open_ws(
        &file,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let area = Rect::new(0, 0, 100, 24);
    let mut writer = FrameWriter::new(area).unwrap();
    let mut guard = TerminalGuard::detached(Proto::Ascii, hortus_tui::tty::CellMetrics::DEFAULT);
    let mut rasterizer = Rasterizer::new();

    let mut flush =
        |writer: &mut FrameWriter, guard: &mut TerminalGuard, ws: &mut Workspace| -> Vec<u8> {
            let geom = workspace_geometry(area, ws);
            let layout = build_workspace_layout(
                ws,
                &mut rasterizer,
                &mut guard.registry,
                guard.cell_metrics,
                geom.content_width as usize,
                geom.viewport_rows as usize,
            );
            let show = should_show_cursor(ws);
            let shape = desired_cursor_shape(ws);
            let cm = guard.cell_metrics;
            let proto = ws.proto;
            let (_, cursor) = writer
                .render(area, &mut guard.registry, |f, reg| {
                    let ov = render_workspace_frame(f, ws, &layout, &mut rasterizer, reg, cm);
                    let cur = show.then_some(ov.cursor_screen).flatten();
                    (ov, cur)
                })
                .unwrap();
            let mut out = Vec::new();
            writer
                .flush_frame(
                    guard,
                    &mut out,
                    FrameCommit {
                        proto,
                        images: Vec::new(),
                        osc66: Vec::new(),
                        clipboard_osc52: None,
                        cursor,
                        cursor_shape: shape,
                    },
                )
                .unwrap();
            out
        };

    // Normal mode -> steady block `\x1b[2 q`.
    let normal_bytes = String::from_utf8(flush(&mut writer, &mut guard, &mut ws)).unwrap();
    assert!(
        normal_bytes.contains(CURSOR_STEADY_BLOCK),
        "{normal_bytes:?}"
    );

    // Second frame with unchanged shape emits zero DECSCUSR bytes.
    let repeat_bytes = String::from_utf8(flush(&mut writer, &mut guard, &mut ws)).unwrap();
    assert!(!repeat_bytes.contains(CURSOR_STEADY_BLOCK));
    assert!(!repeat_bytes.contains(CURSOR_STEADY_BAR));

    // Insert mode -> steady bar `\x1b[6 q`.
    ws.vim.mode = VimMode::Insert;
    assert_eq!(desired_cursor_shape(&ws), CursorShape::Bar);
    let insert_bytes = String::from_utf8(flush(&mut writer, &mut guard, &mut ws)).unwrap();
    assert!(insert_bytes.contains(CURSOR_STEADY_BAR), "{insert_bytes:?}");

    // VisualChar -> steady block `\x1b[2 q`.
    ws.vim.mode = VimMode::VisualChar;
    ws.vim.visual_anchor = Some(ws.active_session().cursor);
    assert_eq!(desired_cursor_shape(&ws), CursorShape::Block);
    let visual_bytes = String::from_utf8(flush(&mut writer, &mut guard, &mut ws)).unwrap();
    assert!(visual_bytes.contains(CURSOR_STEADY_BLOCK));

    // Teardown resets cursor shape with `\x1b[0 q`.
    let mut td = Vec::new();
    guard.write_teardown_into(&mut td);
    assert!(String::from_utf8(td).unwrap().contains(CURSOR_RESET_SHAPE));
}

#[test]
fn motions_operators_registers_osc52_and_visual_highlight() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("ops.md");
    fs::write(
        &file,
        "  alpha_1 beta, 你好世界\nsecond line\nthird line\nfourth line\n",
    )
    .unwrap();
    let ws = open_ws(
        &file,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 100, 24);
    h.frame();

    // `^` skips leading spaces; `w` moves over ASCII identifier, punctuation, and CJK chunk.
    h.press(KeyCode::Char('^'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.byte_col, 2);
    h.press(KeyCode::Char('2'), KeyModifiers::empty());
    h.press(KeyCode::Char('w'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.byte_col, 14); // comma
    h.press(KeyCode::Char('w'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.byte_col, 16); // 你好世界
    h.press(KeyCode::Char('b'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.byte_col, 14);
    h.press(KeyCode::Char('e'), KeyModifiers::empty());
    assert!(h.ws.active_session().cursor.byte_col >= 16);
    h.press(KeyCode::Char('0'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.byte_col, 0);
    h.press(KeyCode::Char('$'), KeyModifiers::empty());
    assert!(h.ws.active_session().cursor.byte_col > 16);

    // `G`, `gg`, `3j`, `2gg`.
    h.press(KeyCode::Char('G'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 4);
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 0);
    h.press(KeyCode::Char('3'), KeyModifiers::empty());
    h.press(KeyCode::Char('j'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 3);
    h.press(KeyCode::Char('2'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 1);

    // `yy` + `p` populates OSC 52 and pastes linewise.
    h.press(KeyCode::Char('y'), KeyModifiers::empty());
    h.press(KeyCode::Char('y'), KeyModifiers::empty());
    assert_eq!(
        h.ws.pending_clipboard_osc52.as_deref(),
        Some("second line\n")
    );
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('p'), KeyModifiers::empty());
    assert!(
        h.ws.active_session()
            .text()
            .contains("second line\nsecond line\n")
    );

    // `dd` removes duplicated line; `cw` replaces word.
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    assert_eq!(
        h.ws.pending_clipboard_osc52.as_deref(),
        Some("second line\n")
    );
    h.press(KeyCode::Char('0'), KeyModifiers::empty());
    h.press(KeyCode::Char('c'), KeyModifiers::empty());
    h.press(KeyCode::Char('w'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.type_str("updated");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(h.ws.active_session().text().contains("updated line"));

    // VisualChar highlights buffer cells with `active_row_bg_color()` and `y` copies selection.
    h.press(KeyCode::Char('0'), KeyModifiers::empty());
    h.frame();
    h.press(KeyCode::Char('v'), KeyModifiers::empty());
    h.press(KeyCode::Char('l'), KeyModifiers::empty());
    h.press(KeyCode::Char('l'), KeyModifiers::empty());
    h.frame();
    let sel_bg = h.ws.palette.active_row_bg_color();
    let cy = h.last_overlay.cursor_screen.unwrap().1;
    let highlighted_cells = (0..h.cols)
        .filter(|&x| h.buffer().cell((x, cy)).is_some_and(|c| c.bg == sel_bg))
        .count();
    assert!(highlighted_cells >= 3, "expected visual char highlight");
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('y'), KeyModifiers::empty());
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("upd"));
    assert_eq!(h.ws.vim.mode, VimMode::Normal);

    // VisualLine highlights whole row and `d` deletes it.
    h.press(KeyCode::Char('V'), KeyModifiers::empty());
    h.frame();
    let full_row_hl = (0..h.cols)
        .filter(|&x| h.buffer().cell((x, cy)).is_some_and(|c| c.bg == sel_bg))
        .count();
    assert!(full_row_hl >= h.last_overlay.content_width as usize);
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    assert!(!h.ws.active_session().text().contains("updated line"));
}

#[test]
fn wysiwyg_fences_drawers_tables_and_rail_isolation() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let md = "\
Intro

```rust
let a = 1;
```

```mermaid
flowchart LR
  A --> B
```

| H1 | H2 |
| --- | --- |
| c1 | c2 |
";
    fs::write(vault.join("doc.md"), md).unwrap();
    let ws = open_ws(
        &vault,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();

    // 1. Code block: `O`/`o` stay strictly inside fences; `J` does not join the closing fence.
    h.ws.active_session_mut().set_cursor_1based(4, 1);
    h.frame();
    h.press(KeyCode::Char('O'), KeyModifiers::empty());
    h.type_str("// top");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    h.press(KeyCode::Char('j'), KeyModifiers::empty());
    h.frame();
    h.press(KeyCode::Char('o'), KeyModifiers::empty());
    h.type_str("// bottom");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    let text = h.ws.active_session().text();
    assert!(
        text.contains("```rust\n// top\nlet a = 1;\n// bottom\n```"),
        "{text}"
    );
    // `J` on last body line must not join closing fence.
    h.press(KeyCode::Char('J'), KeyModifiers::empty());
    assert!(h.ws.active_session().text().contains("// bottom\n```"));

    // 2. Mermaid drawer (opt-in in Vim): Normal stays collapsed; `i` expands & enters Insert;
    //    first Esc returns to Normal keeping drawer open; second Esc collapses; Enter reopens.
    let diag_line =
        h.ws.active_session()
            .text()
            .lines()
            .position(|l| l.contains("flowchart LR"))
            .unwrap()
            + 1;
    h.ws.active_session_mut().set_cursor_1based(diag_line, 1);
    h.frame();
    assert_eq!(h.layout().active_drawer, None);
    assert_eq!(h.ws.active_session().expanded_drawer, None);
    h.press(KeyCode::Char('i'), KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(
        h.ws.active_session().expanded_drawer,
        Some(DrawerId::Diagram(0))
    );
    assert_eq!(h.layout().active_drawer, Some(DrawerId::Diagram(0)));
    h.press(KeyCode::Esc, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    assert_eq!(
        h.ws.active_session().expanded_drawer,
        Some(DrawerId::Diagram(0))
    );
    assert_eq!(h.layout().active_drawer, Some(DrawerId::Diagram(0)));
    h.press(KeyCode::Esc, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_session().expanded_drawer, None);
    assert_eq!(h.layout().active_drawer, None);
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    assert_eq!(
        h.ws.active_session().expanded_drawer,
        Some(DrawerId::Diagram(0))
    );
    assert_eq!(h.layout().active_drawer, Some(DrawerId::Diagram(0)));

    // 3. Table in Normal mode: `l`/`j`/`h` move cells; `i` edits inside cell.
    let tbl_header =
        h.ws.active_session()
            .text()
            .lines()
            .position(|l| l.starts_with("| H1"))
            .unwrap();
    h.ws.active_session_mut()
        .set_cursor_1based(tbl_header + 1, 3);
    h.frame();
    h.press(KeyCode::Char('l'), KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((tbl_header, 0, 1))
    );
    h.press(KeyCode::Char('j'), KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((tbl_header, 1, 1))
    );
    h.press(KeyCode::Char('h'), KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((tbl_header, 1, 0))
    );
    h.press(KeyCode::Char('i'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.type_str("Z");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(h.ws.active_session().text().contains("Zc1"));

    // 4. Left Search rail & Right Agent rail are NOT hijacked by Vim.
    h.ws.select_left_tab(LeftTab::Search, 120);
    assert_eq!(h.ws.focus, FocusPane::Left);
    h.type_str("jkiq");
    assert_eq!(h.ws.search_query.as_str(), "jkiq");

    h.ws.select_right_tab(RightTab::Agent, 120);
    assert_eq!(h.ws.focus, FocusPane::Right);
    h.type_str("jkiq");
    assert_eq!(h.ws.agent.draft.as_str(), "jkiq");
}

#[test]
fn read_mode_search_ex_commands_and_frameless_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let mut lines = Vec::new();
    for i in 1..=30 {
        if i == 15 {
            lines.push("Target Alpha token".to_owned());
        } else if i == 25 {
            lines.push("target alpha second".to_owned());
        } else {
            lines.push(format!("Filler line {i}"));
        }
    }
    fs::write(vault.join("long.md"), lines.join("\n")).unwrap();
    let ws = open_ws(
        &vault,
        test_dirs(&tmp),
        Some(Mode::Read),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 120, 20);
    h.frame();

    // `Keymap::Vim` normalizes explicit `Mode::Read` to `Mode::Edit` + `VimMode::Normal`.
    assert_eq!(h.ws.active_session().mode, Mode::Edit);
    assert_eq!(h.ws.vim.mode, VimMode::Normal);

    // Digits in Normal mode act as Vim count prefixes, not rail switches.
    h.press(KeyCode::Char('2'), KeyModifiers::empty());
    assert_eq!(h.ws.focus, FocusPane::Center);
    h.press(KeyCode::Char('j'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 2);

    // `/target` smartcase (all lowercase -> case-insensitive matches line 15 and 25).
    h.press(KeyCode::Char('/'), KeyModifiers::empty());
    h.type_str("target");
    h.frame();
    let statusline = h.buffer_text();
    let last_line = statusline.lines().last().unwrap();
    assert!(last_line.contains("/target"), "{last_line}");
    for box_ch in ['│', '┌', '┐', '└', '┘'] {
        assert!(!last_line.contains(box_ch));
    }
    assert!(should_show_cursor(&h.ws));
    assert_eq!(h.last_overlay.cursor_screen.unwrap().1, h.rows - 1);
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_session().cursor.line, 14);
    h.press(KeyCode::Char('n'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 24);
    h.press(KeyCode::Char('N'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 14);

    // `i` enters Insert mode directly inside `Mode::Edit`.
    h.press(KeyCode::Char('i'), KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_session().mode, Mode::Edit);
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.type_str("X");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(h.ws.active_session().dirty);

    // `:q` blocks quitting when dirty; `:12` jumps to line 12; `:w` saves; `:wq` returns quit=true.
    h.press(KeyCode::Char(':'), KeyModifiers::empty());
    h.type_str("q");
    let quit = h.press_quit(KeyCode::Enter, KeyModifiers::empty());
    assert!(!quit);
    assert!(h.ws.toast.as_deref().unwrap().contains(":q!"));

    h.press(KeyCode::Char(':'), KeyModifiers::empty());
    h.type_str("12");
    h.press(KeyCode::Enter, KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 11);

    h.press(KeyCode::Char(':'), KeyModifiers::empty());
    h.type_str("w");
    h.press(KeyCode::Enter, KeyModifiers::empty());
    assert!(!h.ws.active_session().dirty);

    h.press(KeyCode::Char(':'), KeyModifiers::empty());
    h.type_str("q");
    assert!(h.press_quit(KeyCode::Enter, KeyModifiers::empty()));
}

#[test]
fn extra_vim_edge_cases_gj_gk_empty_fence_math_drawer_smartcase_and_ex_variants() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let md = "\
very long wrapped line segment one segment two segment three segment four segment five segment six segment seven

```rust
```

$$
x^2 + y^2
$$

TargetCase
targetcase
";
    fs::write(vault.join("edge.md"), md).unwrap();
    fs::write(vault.join("other.md"), "# Other\n").unwrap();
    let ws = open_ws(
        &vault,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 60, 20);
    h.frame();

    // `gj`/`gk` step visual wrapped rows monotonically.
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('j'), KeyModifiers::empty());
    assert!(h.ws.active_session().cursor.byte_col > 0);
    let after_gj = h.ws.active_session().cursor.byte_col;
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('k'), KeyModifiers::empty());
    assert!(h.ws.active_session().cursor.byte_col < after_gj);

    // Empty code block: `x` does not eat fences; `dd` atomically deletes (undoable); `o` inserts strictly inside fences.
    h.ws.active_session_mut().set_cursor_1based(4, 1);
    h.frame();
    h.press(KeyCode::Char('x'), KeyModifiers::empty());
    assert!(h.ws.active_session().text().contains("```rust\n```"));
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    assert!(!h.ws.active_session().text().contains("```rust\n```"));
    h.press(KeyCode::Char('u'), KeyModifiers::empty());
    assert!(h.ws.active_session().text().contains("```rust\n```"));
    h.press(KeyCode::Char('o'), KeyModifiers::empty());
    h.type_str("fn f() {}");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(
        h.ws.active_session()
            .text()
            .contains("```rust\nfn f() {}\n```"),
        "{}",
        h.ws.active_session().text()
    );

    // Math drawer: `o` stays strictly inside `$$` fences; `J` refuses the closing `$$`.
    let math_line =
        h.ws.active_session()
            .text()
            .lines()
            .position(|l| l.contains("x^2 + y^2"))
            .unwrap()
            + 1;
    h.ws.active_session_mut().set_cursor_1based(math_line, 1);
    h.frame();
    h.press(KeyCode::Char('o'), KeyModifiers::empty());
    h.type_str("z^2");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    h.press(KeyCode::Char('J'), KeyModifiers::empty());
    assert!(
        h.ws.active_session()
            .text()
            .contains("$$\nx^2 + y^2\nz^2\n$$"),
        "{}",
        h.ws.active_session().text()
    );

    // Smartcase search: uppercase pattern matches only `TargetCase`, not `targetcase`.
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    h.press(KeyCode::Char('/'), KeyModifiers::empty());
    h.type_str("TargetCase");
    h.press(KeyCode::Enter, KeyModifiers::empty());
    let first_hit = h.ws.active_session().cursor.line;
    h.press(KeyCode::Char('n'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, first_hit);

    // `r`, `Y`, and `2p` spot checks; D/C/X/s/S are asserted in the dedicated key-coverage tests.
    h.ws.active_session_mut()
        .set_cursor_1based(first_hit + 1, 1);
    h.frame();
    h.press(KeyCode::Char('r'), KeyModifiers::empty());
    h.press(KeyCode::Char('Z'), KeyModifiers::empty());
    assert!(h.ws.active_session().text().contains("ZargetCase"));
    h.press(KeyCode::Char('Y'), KeyModifiers::empty());
    h.press(KeyCode::Char('2'), KeyModifiers::empty());
    h.press(KeyCode::Char('p'), KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().text().matches("ZargetCase").count(),
        3
    );

    // `Ctrl+d` / `Ctrl+u` move half screen and clamp within bounds.
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    h.press(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let after_cd = h.ws.active_session().cursor.line;
    assert!(after_cd > 0);
    h.press(KeyCode::Char('u'), KeyModifiers::CONTROL);
    assert!(h.ws.active_session().cursor.line <= after_cd);

    // Multi-tab `:q` dirty protection and `:q!` force close.
    h.ws.open_note_tab("other.md", None).unwrap();
    h.frame();
    h.press(KeyCode::Char('i'), KeyModifiers::empty());
    h.type_str("dirty");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    h.press(KeyCode::Char(':'), KeyModifiers::empty());
    h.type_str("q");
    assert!(!h.press_quit(KeyCode::Enter, KeyModifiers::empty()));
    assert_eq!(h.ws.tabs.len(), 2);
    h.press(KeyCode::Char(':'), KeyModifiers::empty());
    h.type_str("q!");
    assert!(!h.press_quit(KeyCode::Enter, KeyModifiers::empty()));
    assert_eq!(h.ws.tabs.len(), 1);

    // Single-tab `:wq` saves and returns quit=true.
    h.press(KeyCode::Char(':'), KeyModifiers::empty());
    h.type_str("wq");
    assert!(h.press_quit(KeyCode::Enter, KeyModifiers::empty()));
    assert!(
        fs::read_to_string(vault.join("edge.md"))
            .unwrap()
            .contains("ZargetCase")
    );
}

fn current_line_text(h: &WorkspaceHarness) -> String {
    let s = h.ws.active_session();
    s.text()
        .split('\n')
        .nth(s.cursor.line)
        .unwrap_or("")
        .to_owned()
}

fn set_cursor_to_line_containing(h: &mut WorkspaceHarness, needle: &str, col_1: usize) -> usize {
    let idx =
        h.ws.active_session()
            .text()
            .lines()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("missing line containing {needle:?}"));
    h.ws.active_session_mut().set_cursor_1based(idx + 1, col_1);
    h.frame();
    idx
}

#[test]
fn fence_motions_and_jumps_without_trailing_newline_and_empty_code_slot() {
    let tmp = tempfile::tempdir().unwrap();
    let mermaid_path = tmp.path().join("mermaid.md");
    fs::write(
        &mermaid_path,
        "text\n\n```mermaid\nflowchart LR\n  A --> B\n```",
    )
    .unwrap();
    let mermaid_tail_path = tmp.path().join("mermaid-tail.md");
    fs::write(
        &mermaid_tail_path,
        "text\n\n```mermaid\nflowchart LR\n  A --> B\n```\nend",
    )
    .unwrap();
    let math_path = tmp.path().join("math.md");
    fs::write(&math_path, "intro\n\n$$\nx^2\n$$").unwrap();
    let math_tail_path = tmp.path().join("math-tail.md");
    fs::write(&math_tail_path, "intro\n\n$$\nx^2\n$$\nend").unwrap();
    let empty_path = tmp.path().join("empty.md");
    fs::write(&empty_path, "```rust\n```").unwrap();

    // Mermaid without trailing newline: w/e never touch either ``` fence line.
    let ws = open_ws(
        &mermaid_path,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 80, 24);
    h.frame();
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    let expected_w = [(1, 0), (3, 0), (3, 10), (4, 2), (4, 4), (4, 8), (4, 8)];
    for (step, (line, col)) in expected_w.into_iter().enumerate() {
        h.press(KeyCode::Char('w'), KeyModifiers::empty());
        let pos = h.ws.active_session().cursor;
        assert_eq!((pos.line, pos.byte_col), (line, col), "w step {}", step + 1);
        assert!(
            !current_line_text(&h).contains("```"),
            "w stepped into fence"
        );
    }
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    let expected_e = [
        (0, 3),
        (1, 0),
        (3, 8),
        (3, 11),
        (4, 2),
        (4, 6),
        (4, 8),
        (4, 8),
    ];
    for (step, (line, col)) in expected_e.into_iter().enumerate() {
        h.press(KeyCode::Char('e'), KeyModifiers::empty());
        let pos = h.ws.active_session().cursor;
        assert_eq!((pos.line, pos.byte_col), (line, col), "e step {}", step + 1);
        assert!(
            !current_line_text(&h).contains("```"),
            "e stepped into fence"
        );
    }
    h.ws.active_session_mut().set_cursor_1based(4, 1);
    h.frame();
    h.press(KeyCode::Char('b'), KeyModifiers::empty());
    assert_eq!(
        (
            h.ws.active_session().cursor.line,
            h.ws.active_session().cursor.byte_col
        ),
        (1, 0)
    );
    assert!(!current_line_text(&h).contains("```"));

    // G and count jumps snap to editable body lines, never ending fences.
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    h.press(KeyCode::Char('G'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 4);
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 0);
    h.press(KeyCode::Char('3'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 3);
    h.press(KeyCode::Char('4'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 3);
    h.press(KeyCode::Char('5'), KeyModifiers::empty());
    h.press(KeyCode::Char('G'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 4);
    h.press(KeyCode::Char('6'), KeyModifiers::empty());
    h.press(KeyCode::Char('G'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 4);
    assert!(!current_line_text(&h).contains("```"));

    // `b` skips the closing drawer fence when editable text follows it.
    let ws = open_ws(
        &mermaid_tail_path,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 80, 24);
    h.frame();
    h.ws.active_session_mut().set_cursor_1based(7, 1);
    h.frame();
    h.press(KeyCode::Char('b'), KeyModifiers::empty());
    assert_eq!(
        (
            h.ws.active_session().cursor.line,
            h.ws.active_session().cursor.byte_col
        ),
        (4, 8)
    );
    assert!(!current_line_text(&h).contains("```"));

    // `$$` without trailing newline: w/e/b and G/count jumps skip fence lines.
    let ws = open_ws(
        &math_path,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 80, 24);
    h.frame();
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    let expected_w = [(1, 0), (3, 0), (3, 1), (3, 2), (3, 2)];
    for (step, (line, col)) in expected_w.into_iter().enumerate() {
        h.press(KeyCode::Char('w'), KeyModifiers::empty());
        let pos = h.ws.active_session().cursor;
        assert_eq!((pos.line, pos.byte_col), (line, col), "w step {}", step + 1);
        assert_ne!(current_line_text(&h), "$$");
    }
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    let expected_e = [(0, 4), (1, 0), (3, 0), (3, 1), (3, 2), (3, 2)];
    for (step, (line, col)) in expected_e.into_iter().enumerate() {
        h.press(KeyCode::Char('e'), KeyModifiers::empty());
        let pos = h.ws.active_session().cursor;
        assert_eq!((pos.line, pos.byte_col), (line, col), "e step {}", step + 1);
        assert_ne!(current_line_text(&h), "$$");
    }
    h.press(KeyCode::Char('G'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 3);
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 0);
    h.press(KeyCode::Char('3'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 3);
    h.press(KeyCode::Char('5'), KeyModifiers::empty());
    h.press(KeyCode::Char('G'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 3);
    h.press(KeyCode::Char('2'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 1);
    h.ws.active_session_mut().set_cursor_1based(4, 1);
    h.frame();
    h.press(KeyCode::Char('b'), KeyModifiers::empty());
    let pos = h.ws.active_session().cursor;
    assert_eq!((pos.line, pos.byte_col), (1, 0));
    assert_ne!(current_line_text(&h), "$$");

    let ws = open_ws(
        &math_tail_path,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 80, 24);
    h.frame();
    h.ws.active_session_mut().set_cursor_1based(6, 1);
    h.frame();
    h.press(KeyCode::Char('b'), KeyModifiers::empty());
    let pos = h.ws.active_session().cursor;
    assert_eq!((pos.line, pos.byte_col), (3, 2));
    assert_ne!(current_line_text(&h), "$$");

    // Empty code block without trailing newline: all lines protected -> virtual body slot.
    let ws = open_ws(
        &empty_path,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 80, 24);
    h.frame();
    h.press(KeyCode::Char('G'), KeyModifiers::empty());
    assert_eq!(
        (
            h.ws.active_session().cursor.line,
            h.ws.active_session().cursor.byte_col
        ),
        (1, 0)
    );
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 1);
    h.press(KeyCode::Char('1'), KeyModifiers::empty());
    h.press(KeyCode::Char('G'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 1);
    h.press(KeyCode::Char('2'), KeyModifiers::empty());
    h.press(KeyCode::Char('G'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 1);
    h.press(KeyCode::Char('2'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.line, 1);

    for key in ['w', 'b', 'e'] {
        h.ws.active_session_mut().set_cursor_1based(2, 3);
        h.frame();
        h.press(KeyCode::Char(key), KeyModifiers::empty());
        let pos = h.ws.active_session().cursor;
        assert_eq!(
            (pos.line, pos.byte_col),
            (1, 0),
            "{key} scanned protected fence bytes"
        );
    }
    h.ws.active_session_mut().set_cursor_1based(1, 4);
    h.frame();
    h.press(KeyCode::Char('w'), KeyModifiers::empty());
    assert_eq!(
        (
            h.ws.active_session().cursor.line,
            h.ws.active_session().cursor.byte_col
        ),
        (1, 0)
    );
    h.ws.active_session_mut().set_cursor_1based(2, 3);
    h.frame();
    h.press(KeyCode::Char('^'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().cursor.byte_col, 0);
    h.ws.active_session_mut().set_cursor_1based(2, 3);
    h.frame();
    h.press(KeyCode::Char('I'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(h.ws.active_session().cursor.byte_col, 0);
    h.press(KeyCode::Esc, KeyModifiers::empty());
    h.ws.active_session_mut().set_cursor_1based(2, 3);
    h.frame();
    h.press(KeyCode::Char('a'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(h.ws.active_session().cursor.byte_col, 0);
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert_eq!(h.ws.active_session().text().as_ref(), "```rust\n```");
}

#[test]
fn normal_keys_cover_insert_append_operators_registers_and_insert_redo() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("keys.md");
    fs::write(&file, "  alpha beta gamma\ndelta epsilon\nzeta eta theta\n").unwrap();
    let ws = open_ws(
        &file,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 100, 24);
    h.frame();

    // `I` enters Insert at first non-blank without eating indentation.
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    h.press(KeyCode::Char('I'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(h.ws.active_session().cursor.byte_col, 2);
    h.type_str("X");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    assert!(
        h.ws.active_session()
            .text()
            .starts_with("  Xalpha beta gamma")
    );

    // `a` enters Insert after the grapheme under the cursor.
    h.ws.active_session_mut().set_cursor_1based(2, 2);
    h.frame();
    h.press(KeyCode::Char('a'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(
        (
            h.ws.active_session().cursor.line,
            h.ws.active_session().cursor.byte_col
        ),
        (1, 2)
    );
    h.type_str("A");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(h.ws.active_session().text().contains("deAlta epsilon"));

    // `dw` deletes the word plus trailing space and writes OSC 52.
    h.ws.active_session_mut().set_cursor_1based(2, 1);
    h.frame();
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    h.press(KeyCode::Char('w'), KeyModifiers::empty());
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("deAlta "));
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    assert!(h.ws.active_session().text().contains("\nepsilon\n"));

    // `cc` clears the line, yanks it to OSC 52, and enters Insert.
    h.ws.active_session_mut().set_cursor_1based(3, 1);
    h.frame();
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('c'), KeyModifiers::empty());
    h.press(KeyCode::Char('c'), KeyModifiers::empty());
    assert_eq!(
        h.ws.pending_clipboard_osc52.as_deref(),
        Some("zeta eta theta\n")
    );
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.type_str("CCLINE");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(h.ws.active_session().text().contains("\nCCLINE\n"));

    // `D` deletes to line end into the register/OSC 52.
    h.ws.active_session_mut().set_cursor_1based(1, 4);
    h.frame();
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('D'), KeyModifiers::empty());
    assert_eq!(
        h.ws.pending_clipboard_osc52.as_deref(),
        Some("alpha beta gamma")
    );
    assert_eq!(h.ws.active_session().text().split('\n').next(), Some("  X"));

    // `C` deletes to line end and enters Insert.
    h.ws.active_session_mut().set_cursor_1based(2, 3);
    h.frame();
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('C'), KeyModifiers::empty());
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("silon"));
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.type_str("NEW");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(h.ws.active_session().text().contains("\nepNEW\n"));

    // `Y` writes OSC 52; `P` pastes linewise before the current line.
    h.ws.active_session_mut().set_cursor_1based(2, 1);
    h.frame();
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('Y'), KeyModifiers::empty());
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("epNEW\n"));
    h.ws.pending_clipboard_osc52 = None;
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    h.press(KeyCode::Char('P'), KeyModifiers::empty());
    let lines: Vec<String> =
        h.ws.active_session()
            .text()
            .split('\n')
            .map(str::to_owned)
            .collect();
    assert_eq!(lines[0], "epNEW");
    assert_eq!(lines[1], "  X");
    assert_eq!(lines[2], "epNEW");
    assert_eq!(lines[3], "CCLINE");

    let ccline_idx = set_cursor_to_line_containing(&mut h, "CCLINE", 3);

    // `X` deletes the grapheme before the cursor into OSC 52.
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('X'), KeyModifiers::empty());
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("C"));
    assert_eq!(
        h.ws.active_session().text().split('\n').nth(ccline_idx),
        Some("CLINE")
    );

    // `s` substitutes one grapheme and enters Insert.
    h.ws.active_session_mut()
        .set_cursor_1based(ccline_idx + 1, 1);
    h.frame();
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('s'), KeyModifiers::empty());
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("C"));
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.type_str("Z");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().text().split('\n').nth(ccline_idx),
        Some("ZLINE")
    );

    // `S` substitutes the whole line and enters Insert.
    h.ws.active_session_mut()
        .set_cursor_1based(ccline_idx + 1, 1);
    h.frame();
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('S'), KeyModifiers::empty());
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("ZLINE\n"));
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.type_str("SLINE");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().text().split('\n').nth(ccline_idx),
        Some("SLINE")
    );

    // Vim Insert-mode Ctrl+Z undoes and Ctrl+Shift+Z redoes without leaving Insert.
    h.ws.active_session_mut()
        .set_cursor_1based(ccline_idx + 1, 1);
    h.frame();
    h.press(KeyCode::Char('x'), KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().text().split('\n').nth(ccline_idx),
        Some("LINE")
    );
    h.press(KeyCode::Char('i'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(
        h.ws.active_session().text().split('\n').nth(ccline_idx),
        Some("SLINE")
    );
    h.press(
        KeyCode::Char('z'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(
        h.ws.active_session().text().split('\n').nth(ccline_idx),
        Some("LINE")
    );
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
}

#[test]
fn drawer_fences_and_table_navigation_keys_preserve_wysiwyg() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("drawers.md");
    fs::write(
        &file,
        "Intro\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n$$\nx^2 + y^2\n$$\n\n| H1 | H2 |\n| --- | --- |\n| c1 | c2 |\n",
    )
    .unwrap();
    let ws = open_ws(
        &file,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();

    // Mermaid drawer: `o`, `O`, `dd`, `J`, `x` keep both fences intact.
    set_cursor_to_line_containing(&mut h, "flowchart LR", 1);
    h.press(KeyCode::Char('o'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.type_str("  C --> D");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(
        h.ws.active_session()
            .text()
            .contains("```mermaid\nflowchart LR\n  C --> D\n  A --> B\n```")
    );

    set_cursor_to_line_containing(&mut h, "flowchart LR", 1);
    h.press(KeyCode::Char('O'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.type_str("  T --> U");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(
        h.ws.active_session()
            .text()
            .contains("```mermaid\n  T --> U\nflowchart LR\n  C --> D\n  A --> B\n```")
    );

    set_cursor_to_line_containing(&mut h, "A --> B", 1);
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("  A --> B\n"));
    assert!(
        h.ws.active_session()
            .text()
            .contains("```mermaid\n  T --> U\nflowchart LR\n  C --> D\n```")
    );
    assert!(!h.ws.active_session().text().contains("A --> B"));

    set_cursor_to_line_containing(&mut h, "C --> D", 1);
    let before_j = h.ws.active_session().text();
    h.press(KeyCode::Char('J'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().text().as_ref(), before_j.as_ref());
    assert!(h.ws.active_session().text().contains("  C --> D\n```"));

    set_cursor_to_line_containing(&mut h, "T --> U", 3);
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('x'), KeyModifiers::empty());
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("T"));
    assert!(
        h.ws.active_session()
            .text()
            .contains("   --> U\nflowchart LR")
    );

    // `$$` drawer: `O`, `o`, `dd`, `J`, `x` keep both `$$` fences intact.
    set_cursor_to_line_containing(&mut h, "x^2 + y^2", 1);
    h.press(KeyCode::Char('O'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.type_str("a^2");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(
        h.ws.active_session()
            .text()
            .contains("$$\na^2\nx^2 + y^2\n$$")
    );

    set_cursor_to_line_containing(&mut h, "x^2 + y^2", 1);
    h.press(KeyCode::Char('o'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.type_str("b^2");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(
        h.ws.active_session()
            .text()
            .contains("$$\na^2\nx^2 + y^2\nb^2\n$$")
    );

    set_cursor_to_line_containing(&mut h, "a^2", 1);
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("a^2\n"));
    assert!(
        h.ws.active_session()
            .text()
            .contains("$$\nx^2 + y^2\nb^2\n$$")
    );
    assert!(!h.ws.active_session().text().contains("a^2"));

    set_cursor_to_line_containing(&mut h, "b^2", 1);
    let before_j = h.ws.active_session().text();
    h.press(KeyCode::Char('J'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().text().as_ref(), before_j.as_ref());
    assert!(h.ws.active_session().text().contains("b^2\n$$"));

    set_cursor_to_line_containing(&mut h, "x^2 + y^2", 1);
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('x'), KeyModifiers::empty());
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("x"));
    let text = h.ws.active_session().text();
    assert!(text.contains("$$\n^2 + y^2\nb^2\n$$"), "{text}");
    assert_eq!(text.matches("$$").count(), 2);

    // Table: `k`, `Tab`, `Shift+Tab`, `a`, and `Enter` move cells or enter edit safely.
    let tbl_header =
        h.ws.active_session()
            .text()
            .lines()
            .position(|l| l.starts_with("| H1"))
            .unwrap();
    h.ws.active_session_mut()
        .set_cursor_1based(tbl_header + 3, 3);
    h.frame();
    h.press(KeyCode::Char('k'), KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((tbl_header, 0, 0))
    );

    h.press(KeyCode::Tab, KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((tbl_header, 0, 1))
    );
    h.press(KeyCode::BackTab, KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((tbl_header, 0, 0))
    );
    h.press(KeyCode::Tab, KeyModifiers::empty());
    h.press(KeyCode::Tab, KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((tbl_header, 1, 0))
    );
    h.press(KeyCode::Tab, KeyModifiers::SHIFT);
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((tbl_header, 0, 1))
    );

    // `a` enters Insert at the end of the current cell; `Enter` enters Insert.
    h.press(KeyCode::Char('a'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((tbl_header, 0, 1))
    );
    h.type_str("Z");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    let header_line =
        h.ws.active_session()
            .text()
            .lines()
            .nth(tbl_header)
            .unwrap()
            .to_owned();
    assert!(header_line.contains("H2Z"), "{header_line}");

    h.ws.active_session_mut()
        .set_cursor_1based(tbl_header + 3, 3);
    h.frame();
    h.press(KeyCode::Enter, KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(h.ws.active_session().cursor.line, tbl_header + 2);
    h.press(KeyCode::Enter, KeyModifiers::empty());
    assert_eq!(
        h.ws.active_session().active_table_cell,
        Some((tbl_header, 2, 0))
    );
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
}

#[test]
fn settings_shortcuts_fullwidth_comma_f2_and_vim_ex_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Title\n\nhello\n").unwrap();
    let ws = open_ws(
        &vault,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();

    // Ctrl+， (fullwidth comma under IME) opens and closes Settings.
    h.press(KeyCode::Char('，'), KeyModifiers::CONTROL);
    assert!(h.ws.settings.open);
    h.frame();
    assert!(!h.last_overlay.settings_tabs.is_empty());
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(!h.ws.settings.open);

    // F2 toggles Settings.
    h.frame();
    assert!(h.last_overlay.settings_tabs.is_empty());
    h.press(KeyCode::F(2), KeyModifiers::empty());
    assert!(h.ws.settings.open);
    h.frame();
    assert!(!h.last_overlay.settings_tabs.is_empty());
    h.press(KeyCode::F(2), KeyModifiers::empty());
    assert!(!h.ws.settings.open);

    // Vim `:set` and `:settings` open Settings.
    for cmd in ["set", "settings"] {
        h.frame();
        h.press(KeyCode::Char(':'), KeyModifiers::empty());
        h.type_str(cmd);
        h.press(KeyCode::Enter, KeyModifiers::empty());
        assert!(h.ws.settings.open, ":{cmd} must open Settings");
        assert!(h.ws.vim.prompt.is_none());
        h.frame();
        assert!(!h.last_overlay.settings_tabs.is_empty());
        h.press(KeyCode::Esc, KeyModifiers::empty());
        assert!(!h.ws.settings.open);
    }
    h.frame();
    assert!(h.last_overlay.settings_tabs.is_empty());
}

#[test]
fn empty_prompt_backspace_keeps_command_and_search_prompt_open() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("prompt.md");
    fs::write(&file, "hello world\n").unwrap();
    let ws = open_ws(
        &file,
        test_dirs(&tmp),
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 100, 24);
    h.frame();

    // Command prompt: empty Backspace, repeated empty Backspace, and backspace-to-empty keep it open.
    h.press(KeyCode::Char(':'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.prompt.as_ref().map(|p| p.prefix()), Some(':'));
    h.press(KeyCode::Backspace, KeyModifiers::empty());
    assert_eq!(h.ws.vim.prompt.as_ref().map(|p| p.prefix()), Some(':'));
    assert!(h.ws.vim.prompt.as_ref().unwrap().input.is_empty());
    h.press(KeyCode::Backspace, KeyModifiers::empty());
    assert_eq!(h.ws.vim.prompt.as_ref().map(|p| p.prefix()), Some(':'));
    h.type_str("ab");
    for remaining in ["a", ""] {
        h.press(KeyCode::Backspace, KeyModifiers::empty());
        assert_eq!(h.ws.vim.prompt.as_ref().map(|p| p.prefix()), Some(':'));
        assert_eq!(h.ws.vim.prompt.as_ref().unwrap().input.as_str(), remaining);
    }
    h.press(KeyCode::Backspace, KeyModifiers::empty());
    assert_eq!(h.ws.vim.prompt.as_ref().map(|p| p.prefix()), Some(':'));
    assert!(h.ws.vim.prompt.as_ref().unwrap().input.is_empty());

    // Esc and Ctrl+[ cancel; the prompt stays functionally open until then.
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(h.ws.vim.prompt.is_none());
    h.press(KeyCode::Char(':'), KeyModifiers::empty());
    h.press(KeyCode::Char('['), KeyModifiers::CONTROL);
    assert!(h.ws.vim.prompt.is_none());

    // Search prompt follows the same retention semantics.
    h.press(KeyCode::Char('/'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.prompt.as_ref().map(|p| p.prefix()), Some('/'));
    h.press(KeyCode::Backspace, KeyModifiers::empty());
    assert_eq!(h.ws.vim.prompt.as_ref().map(|p| p.prefix()), Some('/'));
    h.type_str("ab");
    for remaining in ["a", ""] {
        h.press(KeyCode::Backspace, KeyModifiers::empty());
        assert_eq!(h.ws.vim.prompt.as_ref().map(|p| p.prefix()), Some('/'));
        assert_eq!(h.ws.vim.prompt.as_ref().unwrap().input.as_str(), remaining);
    }
    h.press(KeyCode::Backspace, KeyModifiers::empty());
    assert_eq!(h.ws.vim.prompt.as_ref().map(|p| p.prefix()), Some('/'));
    assert!(h.ws.vim.prompt.as_ref().unwrap().input.is_empty());
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(h.ws.vim.prompt.is_none());
}
