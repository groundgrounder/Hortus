mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::{Directories, InMemoryApiSecretStore};
use hortus_tui::app::vim::VimMode;
use hortus_tui::doc::{DrawerId, Mode};
use hortus_tui::i18n::Lang;
use hortus_tui::render::{SettingsClick, desired_cursor_shape, should_show_cursor};
use hortus_tui::tty::{CursorShape, ProtoArg};
use hortus_tui::workspace::{
    CliOpenOptions, Keymap, LiveApiConnectionTester, SettingsTab, Workspace, WorkspaceEnv,
};
use ratatui_core::style::Modifier;
use std::fs;
use std::sync::Arc;

fn open_ws(
    target: &std::path::Path,
    dirs: Directories,
    mode: Option<Mode>,
    keymap: Option<Keymap>,
    lang: Option<Lang>,
    proto_arg: ProtoArg,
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
            proto_arg: Some(proto_arg),
            theme: Some("catppuccin_mocha".into()),
            lang,
            keymap,
        },
        env,
    )
    .unwrap()
}

fn row_text(h: &WorkspaceHarness, y: u16) -> String {
    let buf = h.buffer();
    let mut s = String::new();
    let mut x = 0u16;
    while x < buf.area().width {
        if let Some(cell) = buf.cell((x, y)) {
            let sym = cell.symbol();
            s.push_str(sym);
            let w = hortus_tui::ui::display_width(sym).max(1) as u16;
            x += w;
        } else {
            x += 1;
        }
    }
    s
}

#[test]
fn vim_normalizes_read_mode_on_open_and_live_keymap_switch_preserving_scroll() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let body: Vec<String> = (1..=60).map(|i| format!("Line number {i}")).collect();
    fs::write(vault.join("long.md"), body.join("\n")).unwrap();
    fs::write(vault.join("other.md"), "# Other\n\nBody\n").unwrap();

    // 1. Opening a folder with Keymap::Vim and no --mode lands in Mode::Edit + Normal + block cursor.
    let ws1 = open_ws(
        &vault,
        test_dirs(&tmp),
        None,
        Some(Keymap::Vim),
        Some(Lang::En),
        ProtoArg::Ascii,
    );
    let mut h1 = WorkspaceHarness::new(ws1, 100, 20);
    h1.frame();
    assert_eq!(h1.ws.active_session().mode, Mode::Edit);
    assert_eq!(h1.ws.vim.mode, VimMode::Normal);
    assert!(should_show_cursor(&h1.ws));
    assert_eq!(desired_cursor_shape(&h1.ws), CursorShape::Block);
    assert!(h1.last_overlay.cursor_screen.is_some());

    // 2. Explicit --mode read under Keymap::Vim also normalizes to Mode::Edit + Normal.
    let ws2 = open_ws(
        &vault,
        test_dirs(&tmp),
        Some(Mode::Read),
        Some(Keymap::Vim),
        Some(Lang::En),
        ProtoArg::Ascii,
    );
    assert_eq!(ws2.active_session().mode, Mode::Edit);
    assert_eq!(ws2.vim.mode, VimMode::Normal);

    // 3. config.toml default_mode = "read" with keymap = "vim" also normalizes to Mode::Edit.
    let dirs3 = test_dirs(&tmp);
    fs::create_dir_all(&dirs3.config).unwrap();
    fs::write(
        dirs3.config.join("config.toml"),
        "[tui]\nkeymap = \"vim\"\ndefault_mode = \"read\"\n",
    )
    .unwrap();
    let ws3 = open_ws(&vault, dirs3, None, None, Some(Lang::En), ProtoArg::Ascii);
    assert_eq!(ws3.active_session().mode, Mode::Edit);
    assert_eq!(ws3.vim.mode, VimMode::Normal);
    assert_eq!(ws3.configured_default_mode(), Mode::Edit);

    // 4. Online switch Keymap::Default (in Mode::Read scrolled to line ~20) -> Keymap::Vim
    //    upgrades to Mode::Edit + Normal and keeps viewport/cursor in the middle instead of line 0.
    let dirs4 = test_dirs(&tmp);
    let ws4 = open_ws(
        &vault,
        dirs4,
        Some(Mode::Read),
        Some(Keymap::Default),
        Some(Lang::En),
        ProtoArg::Ascii,
    );
    let mut h4 = WorkspaceHarness::new(ws4, 100, 20);
    h4.frame();
    assert_eq!(h4.ws.active_session().mode, Mode::Read);
    assert_eq!(h4.ws.active_session().cursor.line, 0);
    h4.ws.active_session_mut().scroll_row = 20;
    h4.frame();
    assert_eq!(h4.ws.active_session().scroll_row, 20);
    h4.ws.open_config_toml_tab().unwrap();
    assert_eq!(h4.ws.active_session().mode, Mode::Source);
    h4.ws.switch_tab(0);
    assert_eq!(h4.ws.active_session().mode, Mode::Read);
    assert_eq!(h4.ws.active_session().scroll_row, 20);

    h4.ws.open_settings(SettingsTab::Editor);
    h4.frame();
    let vim_btn = h4
        .last_overlay
        .settings_controls
        .iter()
        .find(|(_, a)| *a == SettingsClick::SetKeymap(Keymap::Vim))
        .expect("Vim keymap option must exist")
        .0;
    h4.click_rect(vim_btn);
    h4.press(KeyCode::Esc, KeyModifiers::NONE);
    h4.frame();

    assert_eq!(h4.ws.keymap, Keymap::Vim);
    assert_eq!(h4.ws.active_session().mode, Mode::Edit);
    assert_eq!(h4.ws.vim.mode, VimMode::Normal);
    assert!(
        h4.ws.active_session().cursor.line >= 18 && h4.ws.active_session().cursor.line <= 22,
        "cursor must align near scrolled row 20, got {}",
        h4.ws.active_session().cursor.line
    );
    assert!(
        h4.ws.active_session().scroll_row >= 15,
        "viewport must not jump back to top, got scroll_row={}",
        h4.ws.active_session().scroll_row
    );
    // Raw config tab must stay in Mode::Source.
    h4.ws.switch_tab(1);
    assert_eq!(h4.ws.active_session().mode, Mode::Source);
}

#[test]
fn vim_ctrl_e_never_enters_read_and_settings_default_view_omits_read() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let md = "Intro\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\nOutro\n";
    fs::write(vault.join("doc.md"), md).unwrap();

    let ws = open_ws(
        &vault,
        test_dirs(&tmp),
        None,
        Some(Keymap::Vim),
        Some(Lang::En),
        ProtoArg::Ascii,
    );
    let mut h = WorkspaceHarness::new(ws, 120, 24);
    h.frame();

    // Ctrl+/ enters Source; Ctrl+E returns to Edit + Normal.
    h.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.active_session().mode, Mode::Source);
    h.press(KeyCode::Char('e'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.active_session().mode, Mode::Edit);
    assert_eq!(h.ws.vim.mode, VimMode::Normal);

    // Inside expanded diagram drawer in Insert mode, Ctrl+E exits Insert, steps back,
    // collapses drawer, and stays in Mode::Edit + Normal (never Mode::Read).
    h.ws.active_session_mut().set_cursor_1based(5, 1);
    h.frame();
    h.press(KeyCode::Char('i'), KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(
        h.ws.active_session().expanded_drawer,
        Some(DrawerId::Diagram(0))
    );
    h.type_str("xy");
    let before_col = h.ws.active_session().cursor.byte_col;
    h.press(KeyCode::Char('e'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.active_session().mode, Mode::Edit);
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    assert_eq!(h.ws.active_session().expanded_drawer, None);
    assert!(h.ws.active_session().cursor.byte_col < before_col);

    // In Visual mode, Ctrl+E also exits back to clean Normal in Mode::Edit.
    h.ws.active_session_mut().set_cursor_1based(1, 1);
    h.frame();
    h.press(KeyCode::Char('v'), KeyModifiers::NONE);
    assert_eq!(h.ws.vim.mode, VimMode::VisualChar);
    h.press(KeyCode::Char('e'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().mode, Mode::Edit);
    assert_eq!(h.ws.vim.mode, VimMode::Normal);

    // Settings -> Editor -> Default view under Vim renders only Edit & Source (no Read).
    h.ws.open_settings(SettingsTab::Editor);
    h.frame();
    let mode_clicks: Vec<Mode> = h
        .last_overlay
        .settings_controls
        .iter()
        .filter_map(|(_, a)| match *a {
            SettingsClick::SetDefaultMode(m) => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(mode_clicks, vec![Mode::Edit, Mode::Source]);
    let default_view_row = (0..h.rows)
        .map(|y| row_text(&h, y))
        .find(|line| line.contains("Default view"))
        .expect("Default view row must render");
    assert!(!default_view_row.contains("Read"), "{default_view_row}");
    assert!(default_view_row.contains("Edit"), "{default_view_row}");
    assert!(default_view_row.contains("Source"), "{default_view_row}");

    // Cycling with Left/Right toggles strictly between Edit and Source.
    h.press(KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(h.ws.configured_default_mode(), Mode::Source);
    h.press(KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(h.ws.configured_default_mode(), Mode::Edit);
    h.press(KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(h.ws.configured_default_mode(), Mode::Source);

    // Switching back to Default restores all three options (Read, Edit, Source).
    h.ws.apply_keymap(Keymap::Default);
    h.frame();
    let default_clicks: Vec<Mode> = h
        .last_overlay
        .settings_controls
        .iter()
        .filter_map(|(_, a)| match *a {
            SettingsClick::SetDefaultMode(m) => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(default_clicks, vec![Mode::Read, Mode::Edit, Mode::Source]);
}

#[test]
fn vim_statusline_uses_single_main_badge_and_source_subtitle() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "hello world\n").unwrap();

    for (lang, norm, ins, vis, src_lbl, read_lbl, edit_lbl) in [
        (
            Lang::En,
            " Normal ",
            " Insert ",
            " Visual ",
            "Source",
            "Read",
            "Edit",
        ),
        (
            Lang::Zh,
            " 普通 ",
            " 插入 ",
            " 可视 ",
            "源码",
            "阅读",
            "编辑",
        ),
    ] {
        let ws = open_ws(
            &vault,
            test_dirs(&tmp),
            None,
            Some(Keymap::Vim),
            Some(lang),
            ProtoArg::Ascii,
        );
        let mut h = WorkspaceHarness::new(ws, 100, 20);
        let accent_fill = h.ws.palette.accent_fill_color();
        let accent_on_fill = h.ws.palette.accent_on_fill_color();
        let accent_fg = h.ws.palette.accent_color();
        let bar_bg = h.ws.palette.mantle_bg_color();

        // Normal
        h.frame();
        let status_y = h.rows - 1;
        let line = row_text(&h, status_y);
        assert!(line.starts_with(norm), "{lang:?}: {line:?}");
        assert!(
            !line.contains(read_lbl) && !line.contains(edit_lbl),
            "{lang:?}: {line:?}"
        );
        let c0 = h.buffer().cell((0, status_y)).unwrap();
        assert_eq!(c0.bg, accent_fill);
        assert_eq!(c0.fg, accent_on_fill);
        assert!(c0.modifier.contains(Modifier::BOLD));

        // Insert
        h.press(KeyCode::Char('i'), KeyModifiers::NONE);
        h.frame();
        let line = row_text(&h, status_y);
        assert!(line.starts_with(ins), "{lang:?}: {line:?}");
        assert!(
            !line.contains(read_lbl) && !line.contains(edit_lbl),
            "{lang:?}: {line:?}"
        );

        // Visual
        h.press(KeyCode::Esc, KeyModifiers::NONE);
        h.press(KeyCode::Char('v'), KeyModifiers::NONE);
        h.frame();
        let line = row_text(&h, status_y);
        assert!(line.starts_with(vis), "{lang:?}: {line:?}");
        assert!(
            !line.contains(read_lbl) && !line.contains(edit_lbl),
            "{lang:?}: {line:?}"
        );

        // Source view adds lightweight subtitle right after main badge.
        h.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
        h.frame();
        let line = row_text(&h, status_y);
        assert!(line.starts_with(norm), "{lang:?}: {line:?}");
        let expected_prefix = format!("{norm} {src_lbl}");
        assert!(line.starts_with(&expected_prefix), "{lang:?}: {line:?}");
        let sub_x = hortus_tui::ui::display_width(norm) as u16 + 1;
        let sub_cell = h.buffer().cell((sub_x, status_y)).unwrap();
        assert_eq!(sub_cell.fg, accent_fg);
        assert_eq!(sub_cell.bg, bar_bg);
        assert!(sub_cell.modifier.contains(Modifier::BOLD));
    }

    // Default keymap statusline keeps Read / Edit / Source badges unchanged.
    let ws_def = open_ws(
        &vault,
        test_dirs(&tmp),
        Some(Mode::Read),
        Some(Keymap::Default),
        Some(Lang::En),
        ProtoArg::Ascii,
    );
    let mut hd = WorkspaceHarness::new(ws_def, 100, 20);
    hd.frame();
    assert!(row_text(&hd, hd.rows - 1).starts_with(" Read "));
    hd.press(KeyCode::Char('e'), KeyModifiers::CONTROL);
    hd.frame();
    assert!(row_text(&hd, hd.rows - 1).starts_with(" Edit "));
    hd.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    hd.frame();
    assert!(row_text(&hd, hd.rows - 1).starts_with(" Source "));
}

#[test]
fn vim_normal_traverses_collapsed_drawers_with_focus_bar_and_opt_in_editing() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let md = "\
---
title: Demo
---

Above diagram

```mermaid
flowchart LR
  A[Start] --> B[End]
```

Between

$$
x^2 + y^2
$$

Below math
";
    fs::write(vault.join("drawers.md"), md).unwrap();

    let ws = open_ws(
        &vault,
        test_dirs(&tmp),
        None,
        Some(Keymap::Vim),
        Some(Lang::En),
        ProtoArg::Kitty,
    );
    let mut h = WorkspaceHarness::new(ws, 120, 40);
    h.frame();
    let accent = h.ws.palette.accent_color();
    let origin_x = h.last_overlay.content_origin_x;

    // 1. Start on "Above diagram" (line 4 -> 1-based line 5), step past blank line onto Mermaid.
    h.ws.active_session_mut().set_cursor_1based(5, 1);
    h.frame();
    assert_eq!(h.layout().active_drawer, None);

    h.press(KeyCode::Char('j'), KeyModifiers::NONE);
    h.press(KeyCode::Char('j'), KeyModifiers::NONE);
    h.frame();
    assert_eq!(
        h.layout().active_drawer,
        None,
        "Normal `j` must not open diagram drawer"
    );
    assert_eq!(h.ws.active_session().expanded_drawer, None);
    assert!(
        h.last_overlay.cursor_screen.is_none(),
        "hide cursor over collapsed diagram"
    );

    let diag_fb = h
        .layout()
        .foldables
        .iter()
        .copied()
        .find(|f| f.id == DrawerId::Diagram(0))
        .expect("Mermaid block must be collapsed foldable");
    let expected_bar_x = origin_x - 2;
    for vrow in diag_fb.vrow_start..=diag_fb.vrow_end {
        let sy = h.last_overlay.content_origin_y + (vrow - h.ws.active_session().scroll_row) as u16;
        let cell = h.buffer().cell((expected_bar_x, sy)).unwrap();
        assert_eq!(
            cell.symbol(),
            "▍",
            "missing focus bar at ({expected_bar_x}, {sy})"
        );
        assert_eq!(cell.fg, accent);
    }

    // Pressing `Alt+Enter` on collapsed Mermaid opens DiagramViewer.
    h.press(KeyCode::Enter, KeyModifiers::ALT);
    assert!(h.ws.diagram_viewer.open);
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert!(!h.ws.diagram_viewer.open);

    // Pressing `j` again steps cleanly past entire multi-row diagram to "Between".
    h.press(KeyCode::Char('j'), KeyModifiers::NONE);
    h.frame();
    let cur_line = h.ws.active_session().cursor.line;
    assert!(
        cur_line > diag_fb.end_line,
        "second `j` must pass diagram end_line={}, got {cur_line}",
        diag_fb.end_line
    );

    // 2. Step onto `$$...$$` display math block with `j`, verify collapsed + focus bar, step past.
    let math_fb = h
        .layout()
        .foldables
        .iter()
        .copied()
        .find(|f| f.id == DrawerId::Math(0))
        .expect("Math block must be collapsed foldable");
    while h.ws.active_session().cursor.line < math_fb.start_line {
        h.press(KeyCode::Char('j'), KeyModifiers::NONE);
        h.frame();
    }
    assert_eq!(
        h.layout().active_drawer,
        None,
        "Normal `j` must not open math drawer"
    );
    assert_eq!(h.ws.active_session().expanded_drawer, None);
    let math_sy = h.last_overlay.content_origin_y
        + (math_fb.vrow_start - h.ws.active_session().scroll_row) as u16;
    assert_eq!(
        h.buffer().cell((expected_bar_x, math_sy)).unwrap().symbol(),
        "▍"
    );

    // Step past math in one `j`.
    h.press(KeyCode::Char('j'), KeyModifiers::NONE);
    h.frame();
    assert!(h.ws.active_session().cursor.line > math_fb.end_line);

    // 3. Step back onto Mermaid, press `Enter` -> Normal expands drawer onto editable body line.
    h.ws.active_session_mut()
        .set_cursor_1based(diag_fb.start_line + 1, 1);
    h.frame();
    assert_eq!(h.layout().active_drawer, None);
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    assert_eq!(
        h.ws.active_session().expanded_drawer,
        Some(DrawerId::Diagram(0))
    );
    assert_eq!(h.layout().active_drawer, Some(DrawerId::Diagram(0)));
    assert_eq!(h.ws.active_session().cursor.line, diag_fb.start_line + 1);

    // `Esc` in Normal collapses drawer back to rendered graphic.
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.active_session().expanded_drawer, None);
    assert_eq!(h.layout().active_drawer, None);

    // 4. Press `i` on collapsed diagram -> expands & enters Insert on editable body line.
    h.press(KeyCode::Char('i'), KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.vim.mode, VimMode::Insert);
    assert_eq!(
        h.ws.active_session().expanded_drawer,
        Some(DrawerId::Diagram(0))
    );
    assert_eq!(h.layout().active_drawer, Some(DrawerId::Diagram(0)));
    assert_eq!(h.ws.active_session().cursor.line, diag_fb.start_line + 1);
    // First `Esc` exits Insert while keeping drawer expanded.
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.vim.mode, VimMode::Normal);
    assert_eq!(
        h.ws.active_session().expanded_drawer,
        Some(DrawerId::Diagram(0))
    );
    assert_eq!(h.layout().active_drawer, Some(DrawerId::Diagram(0)));
    // Second `Esc` collapses.
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.active_session().expanded_drawer, None);
    assert_eq!(h.layout().active_drawer, None);

    // Moving out of expanded drawer (up past opening fence) automatically collapses it.
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    h.frame();
    assert_eq!(
        h.ws.active_session().expanded_drawer,
        Some(DrawerId::Diagram(0))
    );
    assert_eq!(h.ws.active_session().cursor.line, diag_fb.start_line + 1);
    h.press(KeyCode::Char('k'), KeyModifiers::NONE);
    h.frame();
    // Moving onto opening fence stays inside the drawer range.
    assert_eq!(
        h.ws.active_session().expanded_drawer,
        Some(DrawerId::Diagram(0))
    );
    h.press(KeyCode::Char('k'), KeyModifiers::NONE);
    h.frame();
    assert_eq!(h.ws.active_session().expanded_drawer, None);
    assert_eq!(h.layout().active_drawer, None);
}

#[test]
fn vim_empty_frontmatter_and_change_operators_expand_drawers_safely() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let md = "---\n---\n\n```mermaid\nflowchart LR\n  Alpha --> Beta\n```\n";
    fs::write(vault.join("empty_fm.md"), md).unwrap();

    // 1. Empty-body frontmatter `---\n---`: `i` inserts blank line between fences and enters Insert.
    let ws1 = open_ws(
        &vault,
        test_dirs(&tmp),
        None,
        Some(Keymap::Vim),
        Some(Lang::En),
        ProtoArg::Ascii,
    );
    let mut h1 = WorkspaceHarness::new(ws1, 100, 24);
    h1.frame();
    assert_eq!(h1.layout().active_drawer, None);
    h1.press(KeyCode::Char('i'), KeyModifiers::NONE);
    h1.frame();
    assert_eq!(h1.ws.vim.mode, VimMode::Insert);
    assert_eq!(
        h1.ws.active_session().expanded_drawer,
        Some(DrawerId::Frontmatter)
    );
    assert_eq!(h1.layout().active_drawer, Some(DrawerId::Frontmatter));
    h1.type_str("title: Hello");
    h1.press(KeyCode::Esc, KeyModifiers::NONE);
    assert!(
        h1.ws
            .active_session()
            .text()
            .starts_with("---\ntitle: Hello\n---\n"),
        "{}",
        h1.ws.active_session().text()
    );

    // 2. Empty-body frontmatter `o` also inserts between fences without breaking them.
    let ws2 = open_ws(
        &vault,
        test_dirs(&tmp),
        None,
        Some(Keymap::Vim),
        Some(Lang::En),
        ProtoArg::Ascii,
    );
    let mut h2 = WorkspaceHarness::new(ws2, 100, 24);
    h2.frame();
    h2.press(KeyCode::Char('o'), KeyModifiers::NONE);
    h2.type_str("tags: [a]");
    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    assert!(
        h2.ws
            .active_session()
            .text()
            .starts_with("---\ntags: [a]\n---\n"),
        "{}",
        h2.ws.active_session().text()
    );

    // 3. `cw` and `ciw` and `cc` on collapsed Mermaid fence expand and edit body line safely.
    let diag_line = h2
        .ws
        .active_session()
        .text()
        .lines()
        .position(|l| l.starts_with("```mermaid"))
        .unwrap()
        + 1;
    h2.ws.active_session_mut().set_cursor_1based(diag_line, 1);
    h2.frame();
    assert_eq!(h2.layout().active_drawer, None);
    h2.press(KeyCode::Char('c'), KeyModifiers::NONE);
    assert_eq!(
        h2.ws.active_session().expanded_drawer,
        None,
        "first `c` must defer drawer expansion until motion is confirmed"
    );
    h2.press(KeyCode::Char('w'), KeyModifiers::NONE);
    assert_eq!(
        h2.ws.active_session().expanded_drawer,
        Some(DrawerId::Diagram(0))
    );
    h2.type_str("graph");
    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    assert!(
        h2.ws
            .active_session()
            .text()
            .contains("```mermaid\ngraph LR\n"),
        "{}",
        h2.ws.active_session().text()
    );

    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    h2.frame();
    assert_eq!(h2.layout().active_drawer, None);
    h2.press(KeyCode::Char('c'), KeyModifiers::NONE);
    h2.press(KeyCode::Char('c'), KeyModifiers::NONE);
    h2.type_str("flowchart TD");
    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    assert!(
        h2.ws
            .active_session()
            .text()
            .contains("```mermaid\nflowchart TD\n"),
        "{}",
        h2.ws.active_session().text()
    );

    // `ciw` after collapsing again (cursor moved to start of body line `flowchart TD`).
    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    h2.ws.active_session_mut().set_cursor_1based(diag_line, 1);
    h2.frame();
    h2.press(KeyCode::Char('c'), KeyModifiers::NONE);
    h2.press(KeyCode::Char('i'), KeyModifiers::NONE);
    h2.press(KeyCode::Char('w'), KeyModifiers::NONE);
    h2.type_str("sequenceDiagram");
    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    assert!(
        h2.ws
            .active_session()
            .text()
            .contains("```mermaid\nsequenceDiagram TD\n"),
        "{}",
        h2.ws.active_session().text()
    );
}
