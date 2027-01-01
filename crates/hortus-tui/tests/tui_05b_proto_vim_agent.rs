// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Integration tests for TUI-05B A2: tabs/ZWJ/edge sanitization, mux fallback,
//! oversized ImageRegistry, box-free diagram_ascii, math_ascii depth/scripts,
//! ANSI transparent PNG, Repeat/modifier/mouse guards, Vim details,
//! `[external_editor]`, and Agent async CLI start / secret redaction / cleanup.

mod common;

use common::{FORBIDDEN_BOX_CHARS, WorkspaceHarness, open_ws_options, test_dirs};
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use hortus_agent::{AgentEvent, ExitOutcome, TurnId, TurnStatus};
use hortus_config::{AgentProfile, InMemoryApiSecretStore, Store};
use hortus_tui::app::external_editor::resolve_external_editor;
use hortus_tui::app::{build_workspace_layout, handle_workspace_key, handle_workspace_mouse};
use hortus_tui::doc::Mode;
use hortus_tui::doc::layout::RowKind;
use hortus_tui::graphics::Rasterizer;
use hortus_tui::graphics::diagram_ascii::render_mermaid_ascii;
use hortus_tui::graphics::math_ascii::latex_to_unicode;
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::render::{RenderOverlay, render_workspace_frame, workspace_geometry};
use hortus_tui::theme::ANSI_THEME;
use hortus_tui::tty::{
    AssetKind, CellMetrics, FrameImageRef, ImageAssetKey, ImageRegistry, Proto, ProtoArg,
    detect_terminal_caps_with,
};
use hortus_tui::workspace::agent::{
    AgentMessage, AgentRole, ConfiguredProfile, EffortLevel, apply_api_event,
};
use hortus_tui::workspace::{
    CliOpenOptions, FocusPane, Keymap, LiveApiConnectionTester, RightTab, SettingsTab, Workspace,
    WorkspaceEnv,
};
use ratatui_core::buffer::CellDiffOption;
use ratatui_core::layout::Rect;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn open_ws(
    target: &Path,
    mode: Mode,
    keymap: Keymap,
    proto: ProtoArg,
    lang: Lang,
    cols: u16,
    rows: u16,
) -> (tempfile::TempDir, WorkspaceHarness) {
    let tmp = tempfile::tempdir().unwrap();
    let env = WorkspaceEnv::for_dirs(
        test_dirs(&tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let ws = Workspace::open_with_cli_options(
        target,
        CliOpenOptions {
            mode: Some(mode),
            proto_arg: Some(proto),
            theme: None,
            lang: Some(lang),
            keymap: Some(keymap),
        },
        env,
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(ws, cols, rows);
    h.frame();
    (tmp, h)
}

fn press_event(h: &mut WorkspaceHarness, ev: KeyEvent) -> bool {
    let area = Rect::new(0, 0, h.cols, h.rows);
    let geom = workspace_geometry(area, &h.ws);
    let layout = h.last_layout.take().expect("frame before key");
    let quit = handle_workspace_key(
        ev,
        &mut h.ws,
        &layout,
        &mut h.rasterizer,
        &mut h.image_registry,
        h.cell_metrics,
        geom.content_width as usize,
        geom.viewport_rows as usize,
        h.cols,
    );
    h.last_layout = Some(layout);
    quit
}

#[test]
fn tab_expansion_zwj_forced_width_and_modal_cjk_edge_cleanup() {
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("wide.md");
    fs::write(
        &note,
        "# A\tB\n\na\tb\n\n```txt\na\tb\n```\n\n\u{1f469}\u{200d}\u{1f4bb}OK\n\n中文测试文字铺满一整行宽度用于弹窗遮挡检查中文测试文字\n",
    )
    .unwrap();
    let (_t, mut h) = open_ws(
        &note,
        Mode::Read,
        Keymap::Default,
        ProtoArg::Kitty,
        Lang::En,
        60,
        24,
    );
    let layout = h.layout();

    // OSC 66 H1 expands `\t` to 4-column tab stop (`A` at col 0 -> 3 spaces -> `B` at col 4).
    let h1 = layout
        .rows
        .iter()
        .find(|r| r.source_line == Some(0))
        .unwrap();
    match &h1.kind {
        RowKind::ScaledHeading { text, .. } => assert_eq!(text, "A   B"),
        other => panic!("expected ScaledHeading, got {other:?}"),
    }
    // Prose and code block expand `\t` identically.
    let prose = layout
        .rows
        .iter()
        .find(|r| r.source_line == Some(2))
        .unwrap();
    let prose_text: String = prose.spans.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(prose_text, "a   b");
    let code = layout
        .rows
        .iter()
        .find(|r| r.source_line == Some(5))
        .unwrap();
    let code_text: String = code.spans.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(code_text, "a   b");

    // ZWJ emoji uses ForcedWidth(2) + Skip, and trailing ASCII `OK` renders cleanly.
    let buf = h.buffer();
    let mut found_zwj = false;
    for y in 0..h.rows {
        for x in 0..h.cols.saturating_sub(3) {
            let cell = buf.cell((x, y)).unwrap();
            if cell.symbol() == "\u{1f469}\u{200d}\u{1f4bb}" {
                found_zwj = true;
                assert_eq!(
                    cell.diff_option,
                    CellDiffOption::ForcedWidth(std::num::NonZeroU16::new(2).unwrap())
                );
                // `Buffer::diff` omits `CellDiffOption::Skip` when flushing into `TestBackend`,
                // so the continuation column remains blank and trailing ASCII starts at `x + 2`.
                assert_eq!(buf.cell((x + 1, y)).unwrap().symbol(), " ");
                assert_eq!(buf.cell((x + 2, y)).unwrap().symbol(), "O");
                assert_eq!(buf.cell((x + 3, y)).unwrap().symbol(), "K");
            }
        }
    }
    assert!(found_zwj, "expected ZWJ emoji cell in buffer");

    // Modal overlay over wide CJK leaves no orphan Skip cells or uncleaned split wide heads.
    h.ws.open_settings(SettingsTab::Appearance);
    h.frame();
    let b = h.buffer();
    for y in 0..h.rows {
        for x in 0..h.cols {
            let c = b.cell((x, y)).unwrap();
            if c.diff_option == CellDiffOption::Skip {
                assert!(x > 0, "orphan Skip at x=0,y={y}");
                let prev = b.cell((x - 1, y)).unwrap();
                assert!(
                    matches!(prev.diff_option, CellDiffOption::ForcedWidth(w) if w.get() > 1),
                    "orphan Skip at ({x},{y}) after {:?}",
                    prev.symbol()
                );
            }
        }
    }
}

#[test]
fn mux_fallback_oversized_registry_ascii_diagrams_math_limits_and_ansi_alpha() {
    // 1. TMUX / ZELLIJ / STY force `(Proto::Ascii, false)` even when host sets KITTY_WINDOW_ID.
    for (k, v) in [
        ("TMUX", "/tmp/tmux-1/default,1,0"),
        ("ZELLIJ", "0"),
        ("STY", "1234.pts"),
    ] {
        let map: HashMap<_, _> = [("KITTY_WINDOW_ID", "1"), ("TERM", "xterm-kitty"), (k, v)]
            .into_iter()
            .collect();
        let caps = detect_terminal_caps_with(|name| map.get(name).copied().map(str::to_owned));
        assert_eq!(
            (caps.proto, caps.default_osc66),
            (Proto::Ascii, false),
            "{k}={v}"
        );
    }

    // 2. Oversized ImageRegistry asset stays live without delete/re-upload churn across frames,
    // and is reclaimed once it leaves the frame.
    let mut reg = ImageRegistry::new(16, 4);
    let key = ImageAssetKey::new(AssetKind::Diagram, "big", 10, 10, 10, 0);
    let id = reg.id_for(key);
    let png = vec![1u8; 32]; // > max_bytes (4)
    let item = FrameImageRef {
        image_id: id,
        placement_id: 1,
        cols: 2,
        rows: 1,
        png: &png,
    };
    let mut f1 = Vec::new();
    reg.sync_frame_resources(&[item], Proto::Kitty, &mut f1);
    let f1_str = String::from_utf8_lossy(&f1);
    assert!(
        f1_str.contains("a=t") && f1_str.contains("a=p") && f1_str.contains("U=1"),
        "frame 1 missing upload/placement for oversized asset: {f1_str:?}"
    );
    let mut f2 = Vec::new();
    let item2 = FrameImageRef {
        image_id: id,
        placement_id: 1,
        cols: 2,
        rows: 1,
        png: &png,
    };
    reg.sync_frame_resources(&[item2], Proto::Kitty, &mut f2);
    assert!(
        f2.is_empty(),
        "frame 2 should avoid delete/re-upload churn while oversized asset stays visible: {:?}",
        String::from_utf8_lossy(&f2)
    );
    let mut f3 = Vec::new();
    reg.sync_frame_resources(&[], Proto::Kitty, &mut f3);
    let f3_str = String::from_utf8_lossy(&f3);
    assert!(
        f3_str.contains(&format!("a=d,d=I,i={id}")),
        "frame 3 should reclaim oversized asset once hidden: {f3_str:?}"
    );

    // 3. diagram_ascii outputs zero box-drawing chars.
    let rendered = render_mermaid_ascii("flowchart LR\n  A[Start] --> B[Mid]\n  B --> C[End]")
        .unwrap()
        .join("\n");
    for ch in FORBIDDEN_BOX_CHARS {
        assert!(
            !rendered.contains(ch),
            "diagram_ascii leaked {ch:?}:\n{rendered}"
        );
    }

    // 4. math_ascii handles 200-level nesting and unbraced command scripts.
    let deep = format!("{}x{}", "{".repeat(200), "}".repeat(200));
    let _ = latex_to_unicode(&deep);
    let integral = latex_to_unicode(r"\int_0^\infty");
    assert!(
        integral.contains('∞') && !integral.contains("infty"),
        "{integral:?}"
    );
    let sub_cmd = latex_to_unicode(r"x_\alpha");
    assert!(
        sub_cmd.contains('α') && !sub_cmd.contains("alpha"),
        "{sub_cmd:?}"
    );
    let sup_cmd = latex_to_unicode(r"e^\pi");
    assert!(
        sup_cmd.contains('π') && !sup_cmd.contains("pi"),
        "{sup_cmd:?}"
    );

    // 5. `--theme ansi` refuses RGB PNG rasterization so no Mocha pixels ever leak.
    let mut rasterizer = Rasterizer::new();
    assert!(
        rasterizer
            .rasterize_math_fitted("x^2 + 1", true, 40, 4, CellMetrics::DEFAULT, &ANSI_THEME)
            .is_err(),
        "ANSI math rasterization must refuse emitting RGB PNG"
    );
}

#[test]
fn repeat_keys_strict_modifiers_and_right_click_are_ignored() {
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("guard.md");
    fs::write(&note, "hello world\n").unwrap();
    let (_t, mut h) = open_ws(
        &note,
        Mode::Edit,
        Keymap::Default,
        ProtoArg::Ascii,
        Lang::En,
        100,
        30,
    );
    h.ws.active_session_mut().insert_text("dirty");
    assert!(h.ws.active_session().dirty);

    // First Press arms pending quit; Repeat must NOT confirm quit!
    assert!(!press_event(
        &mut h,
        KeyEvent::new_with_kind(
            KeyCode::Char('q'),
            KeyModifiers::CONTROL,
            KeyEventKind::Press
        )
    ));
    assert!(!press_event(
        &mut h,
        KeyEvent::new_with_kind(
            KeyCode::Char('q'),
            KeyModifiers::CONTROL,
            KeyEventKind::Repeat
        )
    ));
    // Ctrl+Shift+C and AltGr+Q (CONTROL | ALT) must NOT quit or confirm.
    assert!(!press_event(
        &mut h,
        KeyEvent::new(
            KeyCode::Char('c'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT
        )
    ));
    assert!(!press_event(
        &mut h,
        KeyEvent::new(
            KeyCode::Char('q'),
            KeyModifiers::CONTROL | KeyModifiers::ALT
        )
    ));
    // Same Repeat protection on Ctrl+W close.
    h.ws.clear_pending_confirms();
    assert!(!press_event(
        &mut h,
        KeyEvent::new_with_kind(
            KeyCode::Char('w'),
            KeyModifiers::CONTROL,
            KeyEventKind::Press
        )
    ));
    assert!(!press_event(
        &mut h,
        KeyEvent::new_with_kind(
            KeyCode::Char('w'),
            KeyModifiers::CONTROL,
            KeyEventKind::Repeat
        )
    ));
    assert_eq!(h.ws.tabs.len(), 1);

    // Right-click over settings button / tab must NOT trigger.
    h.ws.open_settings(SettingsTab::Appearance);
    h.frame();
    let area = Rect::new(0, 0, h.cols, h.rows);
    let geom = workspace_geometry(area, &h.ws);
    let close_rect = h.last_overlay.settings_close_trigger.unwrap();
    let layout = h.last_layout.as_ref().unwrap();
    handle_workspace_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: close_rect.x,
            row: close_rect.y,
            modifiers: KeyModifiers::empty(),
        },
        &mut h.ws,
        layout,
        &h.last_overlay,
        geom.viewport_rows as usize,
        h.cols,
    );
    assert!(h.ws.settings.open, "right-click must not close settings");

    // Vim Normal ignores Alt+d and Super+x.
    h.ws.settings.open = false;
    h.ws.keymap = Keymap::Vim;
    let before = h.ws.active_session().text();
    press_event(&mut h, KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT));
    press_event(
        &mut h,
        KeyEvent::new(KeyCode::Char('x'), KeyModifiers::SUPER),
    );
    assert_eq!(h.ws.active_session().text(), before);
}

#[test]
fn vim_end_ops_find_text_obj_swallow_line0_dd_compound_undo_and_ctrl_c() {
    // 1. `$x`, `$r!`, `$D`, `$C`, `$i` on last char of line.
    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("vim.md");
    fs::write(&note, "abcd\n").unwrap();
    let (_t, mut h) = open_ws(
        &note,
        Mode::Edit,
        Keymap::Vim,
        ProtoArg::Ascii,
        Lang::En,
        100,
        30,
    );
    h.type_str("$x");
    assert_eq!(h.ws.active_session().text().as_ref(), "abc\n");
    h.type_str("$r!");
    assert_eq!(h.ws.active_session().text().as_ref(), "ab!\n");
    h.type_str("$D");
    assert_eq!(h.ws.active_session().text().as_ref(), "ab\n");
    h.type_str("$CXY");
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h.ws.active_session().text().as_ref(), "aXY\n");
    h.type_str("$iZ");
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h.ws.active_session().text().as_ref(), "aXZY\n");

    // 2. `f`/`t`, `iw`/`aw`, and swallowing unrecognized `dip`/`vap`.
    fs::write(&note, "alpha beta gamma\n").unwrap();
    let (_t2, mut h2) = open_ws(
        &note,
        Mode::Edit,
        Keymap::Vim,
        ProtoArg::Ascii,
        Lang::En,
        100,
        30,
    );
    h2.type_str("dip");
    assert_eq!(h2.ws.active_session().text().as_ref(), "alpha beta gamma\n");
    h2.type_str("vap");
    assert_eq!(h2.ws.active_session().text().as_ref(), "alpha beta gamma\n");
    h2.type_str("fb");
    assert_eq!(h2.ws.active_session().cursor.byte_col, 6);
    h2.type_str("ciwONE");
    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h2.ws.active_session().text().as_ref(), "alpha ONE gamma\n");
    h2.type_str("u");
    assert_eq!(h2.ws.active_session().text().as_ref(), "alpha beta gamma\n");
    h2.type_str("0tgx");
    assert_eq!(h2.ws.active_session().text().as_ref(), "alpha betagamma\n");
    h2.type_str("u");
    h2.type_str("0fbdaw");
    assert_eq!(h2.ws.active_session().text().as_ref(), "alpha gamma\n");

    // 3. Compound undo for `cwfoo<Esc>u`.
    h2.type_str("u");
    h2.type_str("0cwfoo");
    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h2.ws.active_session().text().as_ref(), "foo beta gamma\n");
    h2.type_str("u");
    assert_eq!(h2.ws.active_session().text().as_ref(), "alpha beta gamma\n");

    // 4. Line 0 `dd` immediately above table deletes line 0 completely.
    let tbl = vault.path().join("tbl.md");
    fs::write(&tbl, "head\n| a | b |\n| --- | --- |\n| 1 | 2 |\n").unwrap();
    let (_t3, mut h3) = open_ws(
        &tbl,
        Mode::Edit,
        Keymap::Vim,
        ProtoArg::Ascii,
        Lang::En,
        100,
        30,
    );
    h3.type_str("dd");
    assert_eq!(
        h3.ws.active_session().text().as_ref(),
        "| a | b |\n| --- | --- |\n| 1 | 2 |\n"
    );

    // 5. Popup `cursor_screen` is NOT stolen by `ws.vim.prompt`.
    let mut prompt_input = hortus_tui::ui::SingleLineInput::default();
    prompt_input.set("noh");
    h3.ws.vim.prompt = Some(hortus_tui::app::vim::VimPrompt {
        kind: hortus_tui::app::vim::VimPromptKind::Command,
        input: prompt_input,
    });
    h3.ws.open_settings(SettingsTab::Appearance);
    h3.frame();
    if let Some((_, cy)) = h3.last_overlay.cursor_screen {
        assert!(cy < h3.rows - 1, "vim prompt stole popup cursor row {cy}");
    }
    h3.ws.settings.open = false;
    h3.ws.vim.prompt = None;

    // 6. Ctrl+C in Center pane cancels running Agent turn instead of quitting.
    h3.ws.focus = FocusPane::Center;
    h3.ws.agent.active_turn = Some(TurnId(42));
    assert!(!press_event(
        &mut h3,
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
    ));
    assert!(h3.ws.agent.active_turn.is_none());

    // 7. Empty-folder Ctrl+S does NOT toast "Saved".
    let empty_dir = tempfile::tempdir().unwrap();
    let (_te, mut he) = open_ws(
        empty_dir.path(),
        Mode::Read,
        Keymap::Default,
        ProtoArg::Ascii,
        Lang::En,
        100,
        30,
    );
    he.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_ne!(he.ws.toast.as_deref(), Some(tr(Lang::En, Key::StatusSaved)));
}

#[cfg(unix)]
#[test]
fn external_editor_config_template_missing_visual_and_unchanged_undo_preserved() {
    let tmp = tempfile::tempdir().unwrap();
    let note = tmp.path().join("ext.md");
    fs::write(&note, "alpha\nbeta\n").unwrap();
    let dirs = test_dirs(&tmp);
    let store = Store::open(dirs.clone()).unwrap();
    let cfg_path = dirs.config.join("config.toml");
    let mut cfg = fs::read_to_string(&cfg_path).unwrap();
    cfg.push_str("\n[external_editor]\ncommand = \"/bin/sh\"\nargs = [\"-c\", \"true\", \"{file}\", \"{line}\", \"{col}\"]\n");
    fs::write(&cfg_path, cfg).unwrap();

    // Desktop GUI `[external_editor]` must NOT override `$EDITOR` when `$VISUAL` is missing;
    // `[tui].editor` wins when explicitly configured.
    let bin_dir = tmp.path().join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fallback_sh = bin_dir.join("sh_ed");
    let tui_sh = bin_dir.join("tui_ed");
    fs::write(&fallback_sh, "#!/bin/sh\nexit 0\n").unwrap();
    fs::write(&tui_sh, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for p in [&fallback_sh, &tui_sh] {
            let mut perms = fs::metadata(p).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(p, perms).unwrap();
        }
    }
    let env_cfg = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let mut ws_cfg = Workspace::open(
        &note,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env_cfg,
    )
    .unwrap();
    ws_cfg.active_session_mut().cursor = hortus_tui::doc::SourcePos {
        line: 1,
        byte_col: 2,
    };
    assert!(ws_cfg.queue_external_editor_with_env(
        Some("/nonexistent-visual-bin"),
        Some(fallback_sh.to_str().unwrap()),
        None,
    ));
    let launch = ws_cfg.pending_external_editor.take().unwrap();
    assert_eq!(
        Path::new(&launch.program).canonicalize().unwrap(),
        fallback_sh.canonicalize().unwrap()
    );
    assert_eq!(
        Path::new(&launch.args[0]).canonicalize().unwrap(),
        note.canonicalize().unwrap()
    );

    ws_cfg.tui_config.editor = Some(tui_sh.to_string_lossy().into_owned());
    assert!(ws_cfg.queue_external_editor_with_env(
        Some(fallback_sh.to_str().unwrap()),
        Some(fallback_sh.to_str().unwrap()),
        None,
    ));
    let tui_launch = ws_cfg.pending_external_editor.take().unwrap();
    assert_eq!(
        Path::new(&tui_launch.program).canonicalize().unwrap(),
        tui_sh.canonicalize().unwrap()
    );

    // Nonexistent `$VISUAL` without config override fails before suspend.
    let no_cfg = tempfile::tempdir().unwrap();
    let no_cfg_dirs = test_dirs(&no_cfg);
    let env_missing = WorkspaceEnv::for_dirs(
        no_cfg_dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let mut ws_missing = Workspace::open(
        &note,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env_missing,
    )
    .unwrap();
    assert!(!ws_missing.queue_external_editor_with_env(
        Some("/definitely/missing/editor-bin"),
        None,
        None,
    ));
    assert!(ws_missing.pending_external_editor.is_none());
    assert_eq!(
        ws_missing.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusExternalEditorMissing))
    );
    // Pure parser still rejects unclosed quotes.
    assert!(resolve_external_editor(Some("\"unclosed"), None, None, &note, 1, 1).is_none());

    // Unchanged disk file preserves undo stack.
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let mut ws = Workspace::open(
        &note,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    ws.active_session_mut().insert_text("x");
    assert_eq!(ws.active_session().undo.undo_len(), 1);
    let saved_text = ws.active_session().text();
    ws.active_session_mut().save().unwrap();
    assert_eq!(
        fs::read_to_string(&note).unwrap().as_str(),
        saved_text.as_ref()
    );
    let _ = store;
    assert_eq!(ws.active_session().undo.undo_len(), 1);
    ws.reload_after_external_editor(true);
    assert_eq!(
        ws.active_session().undo.undo_len(),
        1,
        "unchanged file on disk must preserve undo stack"
    );
}

#[cfg(unix)]
#[test]
fn agent_async_cli_cancel_close_settings_secret_redaction_and_empty_session_cleanup() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();
    let dirs = test_dirs(&tmp);

    // 1. Slow CLI startup runs off main thread and Ctrl+C cancels it cleanly.
    let script = tmp.path().join("slow_cli.sh");
    fs::write(&script, "#!/bin/sh\nsleep 5\n").unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();

    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    let profile = AgentProfile {
        id: "slow-cli".into(),
        name: "Slow CLI".into(),
        command: script.to_string_lossy().into_owned(),
        args: Vec::new(),
        adapter: None,
        home_mode: None,
        env: Default::default(),
        env_unset: Vec::new(),
        proxy: None,
    };
    ws.agent.profiles = vec![ConfiguredProfile::Cli(profile)];
    ws.agent.selected_profile_id = "slow-cli".into();
    ws.agent.draft.set("hello");
    common::wait_for_snapshot_ready(&mut ws);
    let t0 = Instant::now();
    ws.select_right_tab(RightTab::Agent, 100);
    ws.send_agent_message("hello".into());
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "CLI start blocked main thread for {:?}",
        t0.elapsed()
    );
    assert!(ws.agent.starting_cli());
    let mut h = WorkspaceHarness::new(ws, 100, 30);
    h.frame();
    assert!(!press_event(
        &mut h,
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
    ));
    assert!(!h.ws.agent.starting_cli());

    // 2. Closing Settings modal via Esc clears api_key_draft and resets show_api_key == false.
    h.ws.open_settings(SettingsTab::Agent);
    h.ws.settings.api_key_draft.set("sk-secret-draft-123456");
    h.ws.settings.show_api_key = true;
    h.frame();
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert!(!h.ws.settings.open);
    assert!(h.ws.settings.api_key_draft.as_str().is_empty());
    assert!(!h.ws.settings.show_api_key);

    // 3. Chunk-boundary secret redaction hides secret split across deltas.
    let secret = "sk-split-secret-987654321";
    h.ws.agent.messages = vec![AgentMessage {
        role: AgentRole::Assistant {
            model_short: "test".into(),
        },
        thought: String::new(),
        thought_tail: String::new(),
        thought_open: false,
        thought_effort: EffortLevel::Default,
        thought_started: None,
        thought_elapsed_fixed: None,
        text: String::new(),
        text_tail: String::new(),
        traces: Vec::new(),
        turn_id: Some(7),
        error_note: None,
        show_open_settings: false,
    }];
    h.ws.agent.record_secret(secret);
    apply_api_event(
        &mut h.ws.agent,
        hortus_agent::api::ApiAgentEvent::TextDelta {
            turn: TurnId(7),
            delta: "token sk-split-".into(),
        },
        Lang::En,
    );
    assert!(
        !h.ws.agent.messages[0].text.contains("sk-split-"),
        "partial secret prefix leaked: {:?}",
        h.ws.agent.messages[0].text
    );
    apply_api_event(
        &mut h.ws.agent,
        hortus_agent::api::ApiAgentEvent::TextDelta {
            turn: TurnId(7),
            delta: "secret-987654321 done".into(),
        },
        Lang::En,
    );
    apply_api_event(
        &mut h.ws.agent,
        hortus_agent::api::ApiAgentEvent::TurnFinished {
            turn: TurnId(7),
            status: TurnStatus::Completed,
        },
        Lang::En,
    );
    assert!(!h.ws.agent.messages[0].text.contains(secret));
    assert!(h.ws.agent.messages[0].text.contains("done"));
    drop(h);

    // 4. Zero-turn folder exit deletes empty Ready session directory.
    let clean_tmp = tempfile::tempdir().unwrap();
    let clean_dirs = test_dirs(&clean_tmp);
    let clean_vault = clean_tmp.path().join("clean_vault");
    fs::create_dir_all(&clean_vault).unwrap();
    fs::write(clean_vault.join("n.md"), "# Hi\n").unwrap();
    let env2 = WorkspaceEnv::for_dirs(
        clean_dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws2 = Workspace::open(
        &clean_vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env2,
    )
    .unwrap();
    assert!(ws2.history_session_id.is_none());
    common::wait_for_snapshot_ready(&mut ws2);
    assert!(ws2.history_session_id.is_some());
    drop(ws2);
    let sessions_dir = clean_dirs.data.join("agent-sessions");
    if sessions_dir.is_dir() {
        let remaining: Vec<_> = fs::read_dir(&sessions_dir)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(
            remaining.is_empty(),
            "zero-turn exit left Ready session dirs: {remaining:?}"
        );
    }

    let _ = (
        AgentEvent::Exited(ExitOutcome {
            code: Some(0),
            signal: None,
            requested: true,
            group_reaped: true,
        }),
        build_workspace_layout,
        render_workspace_frame,
        RenderOverlay::default(),
    );
}
