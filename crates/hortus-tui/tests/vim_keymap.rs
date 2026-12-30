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

    // `G`, `gg`, `3gg`, `3j`, `Ctrl+d`, `Ctrl+u`.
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

    // `dd` removes duplicated line; `cw` replaces word; `D`/`C`/`Y`.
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

    // 1. Code block: `O`/`o` stay strictly inside fences; `dd`/`J`/`x`/`D`/`C` never break fences.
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

    // 2. Mermaid drawer: Insert -> Esc -> Normal -> Esc collapses; Enter reopens.
    let diag_line =
        h.ws.active_session()
            .text()
            .lines()
            .position(|l| l.contains("flowchart LR"))
            .unwrap()
            + 1;
    h.ws.active_session_mut().set_cursor_1based(diag_line, 1);
    h.frame();
    assert_eq!(h.layout().active_drawer, Some(DrawerId::Diagram(0)));
    h.press(KeyCode::Char('i'), KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    assert_eq!(h.layout().active_drawer, Some(DrawerId::Diagram(0)));
    h.press(KeyCode::Esc, KeyModifiers::empty());
    h.frame();
    assert_eq!(
        h.ws.active_session().collapsed_drawer,
        Some(DrawerId::Diagram(0))
    );
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_session().collapsed_drawer, None);

    // 3. Table in Normal mode: `l`/`h`/`j`/`k` move cells; `i` edits inside cell.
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

    // Digits in Read mode must NOT switch rails in Vim keymap.
    h.press(KeyCode::Char('2'), KeyModifiers::empty());
    assert_eq!(h.ws.focus, FocusPane::Center);
    h.press(KeyCode::Char('j'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().scroll_row, 2);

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

    // `i` jumps directly from Read -> Edit + Insert.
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

    // Empty code block: `dd`/`x` do not eat fences; `o` and `p` insert strictly inside fences.
    h.ws.active_session_mut().set_cursor_1based(4, 1);
    h.frame();
    h.press(KeyCode::Char('x'), KeyModifiers::empty());
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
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

    // Math drawer: `O`/`o` stay strictly inside `$$` fences; `J` refuses closing `$$`.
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

    // `r`, `D`, `C`, `Y`, `2p`, `X`, `s`, `S`.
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

    // `Ctrl+d` / `Ctrl+u` move half screen; `:wq` saves and closes/quits.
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
