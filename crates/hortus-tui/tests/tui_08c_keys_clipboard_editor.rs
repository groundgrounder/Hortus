// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Integration and PTY checks for Vim dirty tab close, Linux/Ghostty conflict-free shortcuts,
//! protocol gating, safe clipboard/OSC 52, mouse toggle, and external editor fallbacks.

mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::{Directories, InMemoryApiSecretStore, Store, TuiConfigPatch};
use hortus_tui::doc::Mode;
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::tty::{
    MOUSE_DISABLE, MOUSE_ENABLE, Proto, ProtoArg, TerminalGuard, detect_terminal_caps_with,
    encode_osc52,
};
use hortus_tui::workspace::agent::{AgentMessage, AgentPicker, ConfiguredProfile, EffortLevel};
use hortus_tui::workspace::{
    CliOpenOptions, FocusPane, Keymap, LeftTab, LiveApiConnectionTester, QuickOpenCmd, RightTab,
    Workspace, WorkspaceEnv,
};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

fn open_folder_ws(
    vault: &std::path::Path,
    dirs: Directories,
    keymap: Keymap,
    mode: Option<Mode>,
) -> Workspace {
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    Workspace::open_with_cli_options(
        vault,
        CliOpenOptions {
            mode,
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Some(Lang::En),
            keymap: Some(keymap),
        },
        env,
    )
    .unwrap()
}

fn make_exec(path: &std::path::Path) {
    fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

#[test]
fn vim_ctrl_w_c_closes_dirty_tab_on_second_confirm() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "alpha\n").unwrap();
    fs::write(vault.join("b.md"), "beta\n").unwrap();

    let ws = open_folder_ws(&vault, test_dirs(&tmp), Keymap::Vim, Some(Mode::Edit));
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.ws.open_note_tab("b.md", None).unwrap();
    h.frame();
    assert_eq!(h.ws.tabs.len(), 2);

    // Dirty b.md in Vim Insert then return to Normal.
    h.press(KeyCode::Char('i'), KeyModifiers::NONE);
    h.press(KeyCode::Char('!'), KeyModifiers::NONE);
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert!(h.ws.active_session().dirty);

    // First Ctrl+W c prompts with Vim-accurate text and keeps tab open.
    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(KeyCode::Char('c'), KeyModifiers::NONE);
    assert_eq!(h.ws.tabs.len(), 2);
    assert!(h.ws.pending_close_tab.is_some());
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusCloseDirtyPromptVim))
    );

    // Second Ctrl+W c actually closes the dirty tab instead of looping forever.
    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(KeyCode::Char('c'), KeyModifiers::NONE);
    assert_eq!(h.ws.tabs.len(), 1);
    assert_eq!(h.ws.active_tab_ref().display_name, "a.md");
}

#[test]
fn caps_lock_ctrl_q_shift_underscore_conflict_free_keys_and_focus_loops() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(
        vault.join("a.md"),
        "# Alpha\n\n```mermaid\nflowchart LR\n  A[One] --> B[Two]\n```\n",
    )
    .unwrap();
    fs::write(vault.join("b.md"), "# Beta\n").unwrap();
    fs::write(vault.join("c.md"), "# Gamma\n").unwrap();

    let ws = open_folder_ws(&vault, test_dirs(&tmp), Keymap::Default, Some(Mode::Read));
    let mut h = WorkspaceHarness::new(ws, 130, 36);
    h.ws.open_note_tab("b.md", None).unwrap();
    h.ws.open_note_tab("c.md", None).unwrap();
    // Seed an assistant message with a thought block for global Ctrl+T.
    let mut msg = AgentMessage::assistant("Test".into(), EffortLevel::Medium, Some(1));
    msg.thought = "thinking".into();
    msg.thought_open = true;
    msg.text = "Done".into();
    h.ws.agent.messages.push(msg);
    h.frame();

    // CapsLock / uppercase Ctrl+Q quits cleanly.
    assert!(h.press_quit(KeyCode::Char('Q'), KeyModifiers::CONTROL));

    // Ctrl+Shift+_ toggles Source mode.
    h.press(
        KeyCode::Char('_'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(h.ws.active_session().mode, Mode::Source);
    h.press(
        KeyCode::Char('_'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(h.ws.active_session().mode, Mode::Edit);

    // F2 opens Settings; j/k/h/l navigate without editing mode.
    h.press(KeyCode::F(2), KeyModifiers::NONE);
    assert!(h.ws.settings.open);
    h.press(KeyCode::Char('j'), KeyModifiers::NONE);
    assert_eq!(h.ws.settings.selected_row, 1);
    h.press(KeyCode::Char('k'), KeyModifiers::NONE);
    assert_eq!(h.ws.settings.selected_row, 0);
    let slug_before = h.ws.palette.slug.clone();
    h.press(KeyCode::Char('l'), KeyModifiers::NONE);
    assert_ne!(h.ws.palette.slug, slug_before);
    h.press(KeyCode::Char('h'), KeyModifiers::NONE);
    assert_eq!(h.ws.palette.slug, slug_before);
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert!(!h.ws.settings.open);

    // Quick Open Ctrl+N / Ctrl+P / Ctrl+J / Ctrl+K.
    h.press(KeyCode::Char('p'), KeyModifiers::CONTROL);
    assert!(h.ws.quick_open.open);
    assert_eq!(h.ws.quick_open.selected, 0);
    h.press(KeyCode::Char('n'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.quick_open.selected, 1);
    h.press(KeyCode::Char('j'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.quick_open.selected, 2);
    h.press(KeyCode::Char('k'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.quick_open.selected, 1);
    h.press(KeyCode::Char('p'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.quick_open.selected, 0);
    h.press(KeyCode::Esc, KeyModifiers::NONE);

    // Conflict-free tab switches: Alt+[/] and F7/F8.
    assert_eq!(h.ws.active_tab, 2);
    h.press(KeyCode::Char('['), KeyModifiers::ALT);
    assert_eq!(h.ws.active_tab, 1);
    h.press(KeyCode::Char(']'), KeyModifiers::ALT);
    assert_eq!(h.ws.active_tab, 2);
    h.press(KeyCode::F(7), KeyModifiers::NONE);
    assert_eq!(h.ws.active_tab, 1);
    h.press(KeyCode::F(8), KeyModifiers::NONE);
    assert_eq!(h.ws.active_tab, 2);

    // Alt+B / F3 toggle left rail; F4 toggles right rail.
    h.press(KeyCode::Char('b'), KeyModifiers::ALT);
    assert!(!h.ws.left_rail_visible(130));
    h.press(KeyCode::F(3), KeyModifiers::NONE);
    assert!(h.ws.left_rail_visible(130));
    h.press(KeyCode::F(4), KeyModifiers::NONE);
    assert!(!h.ws.right_rail_visible(130));
    h.press(KeyCode::F(4), KeyModifiers::NONE);
    assert!(h.ws.right_rail_visible(130));

    // Global Ctrl+T from Center focuses Agent and toggles latest thought.
    h.ws.focus = FocusPane::Center;
    h.press(KeyCode::Char('t'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.focus, FocusPane::Right);
    assert_eq!(h.ws.right_tab, RightTab::Agent);
    assert!(!h.ws.agent.messages[0].thought_open);

    // Alt+M opens Agent model picker; Esc closes picker.
    h.ws.focus = FocusPane::Center;
    h.press(KeyCode::Char('m'), KeyModifiers::ALT);
    assert_eq!(h.ws.right_tab, RightTab::Agent);
    assert_eq!(h.ws.agent.picker, Some(AgentPicker::Model));
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h.ws.agent.picker, None);

    // Alt+E cycles Agent effort even from Center.
    h.ws.agent.profiles = vec![ConfiguredProfile::Api(hortus_config::ApiAgentProfile {
        id: "openai".into(),
        name: "OpenAI".into(),
        format: "openai".into(),
        base_url: "http://127.0.0.1:9/v1".into(),
        model: "gpt-4o-mini".into(),
        proxy: None,
        reasoning_effort: None,
        temperature: None,
        max_tokens: None,
        max_steps: None,
    })];
    h.ws.agent.selected_profile_id = "openai".into();
    h.ws.agent.selected_model_id = "gpt-4o-mini".into();
    h.ws.focus = FocusPane::Center;
    let eff_before = h.ws.agent.effort;
    h.press(KeyCode::Char('e'), KeyModifiers::ALT);
    assert_ne!(h.ws.agent.effort, eff_before);
    assert_eq!(h.ws.agent.effort, EffortLevel::Low);

    // Right rail Shift+Tab bidirectional loop never traps inside Agent!
    h.ws.select_right_tab(RightTab::Outline, 130);
    h.press(KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(h.ws.right_tab, RightTab::Agent);
    h.press(KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(h.ws.right_tab, RightTab::Changes);
    h.press(KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(h.ws.right_tab, RightTab::Backlinks);
    h.press(KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(h.ws.right_tab, RightTab::Outline);

    // Right rail `i` clears wide_overlay_cycle so subsequent F6 opens Left (not jumps erratically).
    h.ws.left_rail_manual = Some(false);
    h.ws.right_rail_manual = Some(false);
    h.ws.focus = FocusPane::Center;
    h.press(KeyCode::F(6), KeyModifiers::NONE); // opens Left
    assert_eq!(h.ws.focus, FocusPane::Left);
    h.press(KeyCode::F(6), KeyModifiers::NONE); // opens Right
    assert_eq!(h.ws.focus, FocusPane::Right);
    h.press(KeyCode::Char('i'), KeyModifiers::NONE); // returns to Center, clears wide_overlay_cycle
    assert_eq!(h.ws.focus, FocusPane::Center);
    h.press(KeyCode::F(6), KeyModifiers::NONE); // normal visible cycle into Right (still open)
    assert_eq!(h.ws.focus, FocusPane::Right);
    assert!(!h.ws.left_rail_visible(130));

    // Diagram viewer supports h/j/k/l panning and guards shortcut modifiers.
    h.ws.open_diagram_viewer(0, "flowchart LR\n  A --> B\n".into());
    h.ws.diagram_viewer.set_pan_bounds(20, 20);
    h.press(KeyCode::Char('l'), KeyModifiers::NONE);
    h.press(KeyCode::Char('j'), KeyModifiers::NONE);
    assert_eq!(
        (h.ws.diagram_viewer.pan_x, h.ws.diagram_viewer.pan_y),
        (4, 2)
    );
    h.press(KeyCode::Char('h'), KeyModifiers::NONE);
    h.press(KeyCode::Char('k'), KeyModifiers::NONE);
    assert_eq!(
        (h.ws.diagram_viewer.pan_x, h.ws.diagram_viewer.pan_y),
        (0, 0)
    );
    h.press(KeyCode::Char('j'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.diagram_viewer.pan_y, 0);
    h.press(KeyCode::Esc, KeyModifiers::NONE);

    // Vim Ctrl+W 1..7 and :settings work from any pane.
    h.ws.apply_keymap(Keymap::Vim);
    h.ws.focus = FocusPane::Center;
    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(KeyCode::Char('3'), KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Left);
    assert_eq!(h.ws.left_tab, LeftTab::Tags);
    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(KeyCode::Char('6'), KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Right);
    assert_eq!(h.ws.right_tab, RightTab::Changes);
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    h.type_str(":settings");
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert!(h.ws.settings.open);
    h.press(KeyCode::Esc, KeyModifiers::NONE);
}

#[test]
fn standalone_mode_folder_shortcuts_show_guidance_toast() {
    let tmp = tempfile::tempdir().unwrap();
    let note = tmp.path().join("solo.md");
    fs::write(&note, "# Solo\n").unwrap();
    let env = WorkspaceEnv::for_dirs(
        test_dirs(&tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open_with_cli_options(
        &note,
        CliOpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Some(Lang::En),
            keymap: Some(Keymap::Default),
        },
        env,
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();

    for (code, mods, expected_agent) in [
        (KeyCode::Char('b'), KeyModifiers::CONTROL, false),
        (KeyCode::Char('b'), KeyModifiers::ALT, false),
        (KeyCode::F(3), KeyModifiers::NONE, false),
        (KeyCode::Char('r'), KeyModifiers::ALT, false),
        (KeyCode::F(4), KeyModifiers::NONE, false),
        (KeyCode::Char('w'), KeyModifiers::CONTROL, false),
        (KeyCode::F(6), KeyModifiers::NONE, false),
        (KeyCode::F(7), KeyModifiers::NONE, false),
        (KeyCode::F(8), KeyModifiers::NONE, false),
        (KeyCode::Char('['), KeyModifiers::ALT, false),
        (KeyCode::Char(']'), KeyModifiers::ALT, false),
        (KeyCode::Char('1'), KeyModifiers::ALT, false),
        (KeyCode::PageDown, KeyModifiers::CONTROL, false),
        (KeyCode::Char('4'), KeyModifiers::NONE, false),
        (KeyCode::Char('m'), KeyModifiers::CONTROL, true),
        (KeyCode::Char('m'), KeyModifiers::ALT, true),
        (KeyCode::Char('t'), KeyModifiers::CONTROL, true),
        (KeyCode::Char('e'), KeyModifiers::ALT, true),
    ] {
        h.ws.toast = None;
        h.press(code, mods);
        let expected = tr(
            Lang::En,
            if expected_agent {
                Key::AgentStandaloneOnlyHint
            } else {
                Key::StatusFolderOnlyShortcutHint
            },
        );
        assert_eq!(
            h.ws.toast.as_deref(),
            Some(expected),
            "shortcut ({code:?}, {mods:?}) lacked guidance toast"
        );
    }
}

#[test]
fn vim_deletes_do_not_clobber_clipboard_yanks_do_and_mouse_osc52_controls_work() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let store = Store::open(dirs.clone()).unwrap();
    store
        .save_tui_config(&TuiConfigPatch {
            mouse: Some(false),
            ..Default::default()
        })
        .unwrap();
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "hello world\nsecond line\n").unwrap();

    let ws = open_folder_ws(&vault, dirs, Keymap::Vim, Some(Mode::Edit));
    assert!(!ws.mouse_enabled);
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();

    // Deletes (`x`, `dw`, `dd`) must never queue OSC 52.
    h.ws.pending_clipboard_osc52 = None;
    h.press(KeyCode::Char('x'), KeyModifiers::NONE);
    assert_eq!(h.ws.pending_clipboard_osc52, None);
    h.type_str("dw");
    assert_eq!(h.ws.pending_clipboard_osc52, None);
    h.type_str("dd");
    assert_eq!(h.ws.pending_clipboard_osc52, None);

    // Explicit yank (`yiw` and `yy`) must queue OSC 52.
    h.type_str("yiw");
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("second"));
    h.ws.pending_clipboard_osc52 = None;
    h.type_str("yy");
    assert_eq!(
        h.ws.pending_clipboard_osc52.as_deref(),
        Some("second line\n")
    );

    // Default Ctrl+Shift+C copies current line; Quick Open Copy note copies full note.
    h.ws.apply_keymap(Keymap::Default);
    h.ws.pending_clipboard_osc52 = None;
    h.press(
        KeyCode::Char('C'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(h.ws.pending_clipboard_osc52.as_deref(), Some("second line"));

    h.ws.pending_clipboard_osc52 = None;
    h.ws.open_quick_open(">copy note");
    assert!(h.ws.quick_open.entries.iter().any(|e| matches!(
        e,
        hortus_tui::workspace::QuickOpenEntry::Command {
            cmd: QuickOpenCmd::CopyNote,
            ..
        }
    )));
    h.ws.execute_quick_open_selected();
    assert_eq!(
        h.ws.pending_clipboard_osc52.as_deref(),
        Some("second line\n")
    );

    // TMUX DCS passthrough and 64 KiB cap.
    let (seq, trunc) = encode_osc52("abc", true);
    assert!(!trunc);
    assert!(seq.starts_with("\x1bPtmux;\x1b\x1b]52;c;"));
    assert!(seq.ends_with("\x07\x1b\\"));
    let huge = "x".repeat(70 * 1024);
    assert!(!h.ws.copy_to_clipboard(&huge));
    assert_eq!(
        h.ws.pending_clipboard_osc52.as_ref().map(String::len),
        Some(64 * 1024)
    );
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusClipboardTruncated))
    );

    // Mouse runtime toggle updates config and TerminalGuard emits exact escape codes.
    h.ws.toggle_mouse_capture();
    assert!(h.ws.mouse_enabled);
    assert_eq!(h.ws.pending_mouse_toggle, Some(true));
    let mut guard = TerminalGuard::detached(Proto::Ascii, hortus_tui::tty::CellMetrics::DEFAULT);
    let mut bytes = Vec::new();
    guard.set_mouse_capture(&mut bytes, true).unwrap();
    assert_eq!(String::from_utf8(bytes).unwrap(), MOUSE_ENABLE);
    let mut off_bytes = Vec::new();
    guard.set_mouse_capture(&mut off_bytes, false).unwrap();
    assert_eq!(String::from_utf8(off_bytes).unwrap(), MOUSE_DISABLE);

    // Capability detection gates Kitty keyboard enhancement off under TMUX/Linux VT.
    let caps = |pairs: &[(&str, &str)]| {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
        detect_terminal_caps_with(|k| map.get(k).cloned())
    };
    assert!(!caps(&[("TERM", "xterm-256color"), ("TMUX", "/tmp/tmux,1,0")]).kitty_keyboard);
    assert!(!caps(&[("TERM", "linux")]).kitty_keyboard);
    assert!(caps(&[("TERM_PROGRAM", "ghostty")]).kitty_keyboard);
}

#[test]
fn external_editor_falls_back_past_desktop_gui_and_bad_visual_and_handles_oversized_reload() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        "[external_editor]\npreset = \"xcode\"\n",
    )
    .unwrap();
    let bin = tmp.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let fake_ed = bin.join("my-term-ed");
    make_exec(&fake_ed);
    let non_exec = bin.join("non-exec-ed");
    fs::write(&non_exec, "#!/bin/sh\n").unwrap();
    assert!(!hortus_config::is_executable_file(&non_exec));

    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "alpha\n").unwrap();
    fs::write(vault.join("b.md"), "beta\n").unwrap();

    let mut ws = open_folder_ws(&vault, dirs, Keymap::Default, Some(Mode::Read));
    // Desktop GUI [external_editor] + invalid $VISUAL must fall back to $EDITOR.
    assert!(ws.queue_external_editor_with_env(
        Some("nonexistent_xyz"),
        Some(fake_ed.to_str().unwrap()),
        Some(bin.as_os_str()),
    ));
    assert_eq!(
        ws.pending_external_editor.as_ref().unwrap().program,
        fake_ed.to_str().unwrap()
    );
    ws.pending_external_editor = None;

    // Non-executable $VISUAL also falls back to $EDITOR.
    assert!(ws.queue_external_editor_with_env(
        Some(non_exec.to_str().unwrap()),
        Some(fake_ed.to_str().unwrap()),
        Some(bin.as_os_str()),
    ));
    assert_eq!(
        ws.pending_external_editor.as_ref().unwrap().program,
        fake_ed.to_str().unwrap()
    );
    ws.pending_external_editor = None;

    // Ctrl+G works when focus is in the Left rail.
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.ws.focus = FocusPane::Left;
    h.frame();
    h.press(KeyCode::Char('g'), KeyModifiers::CONTROL);
    // Just verify it did not silently reject because of Left focus (may find system editor or toast missing).
    assert!(
        h.ws.pending_external_editor.is_some()
            || h.ws.toast.as_deref() == Some(tr(Lang::En, Key::StatusExternalEditorMissing))
    );

    // External edit expanding a.md past 4 MiB keeps b.md open instead of empty untitled.
    let big = "x".repeat(4 * 1024 * 1024 + 1024);
    fs::write(vault.join("a.md"), big).unwrap();
    h.ws.reload_after_external_editor(true);
    assert_eq!(h.ws.active_tab_ref().display_name, "b.md");
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusFileTooLarge))
    );
}
