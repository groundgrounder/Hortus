// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Regression tests for full cross-pane traversal, sliding doc tabs, and prominent left `showcmd`.

mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::InMemoryApiSecretStore;
use hortus_tui::app::vim::VimMode;
use hortus_tui::doc::Mode;
use hortus_tui::i18n::Lang;
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::agent::AgentPicker;
use hortus_tui::workspace::{
    CliOpenOptions, FocusPane, Keymap, LeftTab, LiveApiConnectionTester, RightTab, Workspace,
    WorkspaceEnv,
};
use ratatui_core::style::Modifier;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;

fn open_vault(vault: &Path, tmp: &tempfile::TempDir, keymap: Keymap) -> Workspace {
    Workspace::open_with_cli_options(
        vault,
        CliOpenOptions {
            mode: Some(Mode::Edit),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Some(Lang::En),
            keymap: Some(keymap),
        },
        WorkspaceEnv::for_dirs(
            test_dirs(tmp),
            Arc::new(InMemoryApiSecretStore::new()),
            Arc::new(LiveApiConnectionTester),
            false,
        ),
    )
    .unwrap()
}

fn ctrl_w(h: &mut WorkspaceHarness, second: KeyCode) {
    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(second, KeyModifiers::NONE);
}

#[test]
fn vim_ctrl_w_traverses_all_panes_and_tabs_without_input_pollution() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "alpha beta gamma\n").unwrap();
    fs::write(vault.join("b.md"), "delta epsilon\n").unwrap();

    let mut h = WorkspaceHarness::new(open_vault(&vault, &tmp, Keymap::Vim), 144, 42);
    h.frame();

    // Starting from every rail tab and Center (Normal, VisualChar, VisualLine).
    for (start_focus, left_tab, right_tab, visual_key) in [
        (FocusPane::Center, LeftTab::Files, RightTab::Outline, None),
        (
            FocusPane::Center,
            LeftTab::Files,
            RightTab::Outline,
            Some('v'),
        ),
        (
            FocusPane::Center,
            LeftTab::Files,
            RightTab::Outline,
            Some('V'),
        ),
        (FocusPane::Left, LeftTab::Files, RightTab::Outline, None),
        (FocusPane::Left, LeftTab::Search, RightTab::Outline, None),
        (FocusPane::Left, LeftTab::Tags, RightTab::Outline, None),
        (FocusPane::Right, LeftTab::Files, RightTab::Outline, None),
        (FocusPane::Right, LeftTab::Files, RightTab::Backlinks, None),
        (FocusPane::Right, LeftTab::Files, RightTab::Changes, None),
        (FocusPane::Right, LeftTab::Files, RightTab::Agent, None),
    ] {
        for nav_key in ['w', 'l', 'h'] {
            h.ws.search_query.clear();
            h.ws.agent.draft.clear();
            h.ws.left_tab = left_tab;
            h.ws.right_tab = right_tab;
            h.ws.focus = start_focus;
            h.ws.vim.reset_to_normal();
            if let Some(vk) = visual_key {
                h.press(KeyCode::Char(vk), KeyModifiers::NONE);
                assert_ne!(h.ws.vim.mode, VimMode::Normal);
            }
            h.frame();

            let mut visited = BTreeSet::new();
            visited.insert(format!("{:?}", h.ws.focus));
            for _ in 0..3 {
                ctrl_w(&mut h, KeyCode::Char(nav_key));
                assert_eq!(h.ws.vim.mode, VimMode::Normal, "Visual must exit cleanly");
                visited.insert(format!("{:?}", h.ws.focus));
            }
            assert_eq!(
                visited.len(),
                3,
                "Ctrl+W {nav_key} from {start_focus:?} ({left_tab:?}/{right_tab:?}/{visual_key:?}) missed panes: {visited:?}"
            );
            assert!(
                h.ws.search_query.is_empty(),
                "Search input polluted: {:?}",
                h.ws.search_query.as_str()
            );
            assert!(
                h.ws.agent.draft.is_empty(),
                "Agent draft polluted: {:?}",
                h.ws.agent.draft.as_str()
            );
        }
    }

    // Pending Ctrl+W passes through F6, Shift+F6, F2, Ctrl+,, and Ctrl+Q.
    h.ws.focus = FocusPane::Center;
    h.ws.left_rail_manual = Some(true);
    h.ws.right_rail_manual = Some(true);
    h.frame();
    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(h.ws.pending_ctrl_w);
    h.press(KeyCode::F(6), KeyModifiers::NONE);
    assert!(!h.ws.pending_ctrl_w);
    assert_eq!(h.ws.focus, FocusPane::Right);

    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(KeyCode::BackTab, KeyModifiers::NONE);
    h.ws.focus = FocusPane::Center;
    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(KeyCode::F(6), KeyModifiers::SHIFT);
    assert!(!h.ws.pending_ctrl_w);
    assert_eq!(h.ws.focus, FocusPane::Left);

    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(KeyCode::F(2), KeyModifiers::NONE);
    assert!(!h.ws.pending_ctrl_w);
    assert!(h.ws.settings.open);
    h.press(KeyCode::Esc, KeyModifiers::NONE);

    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(KeyCode::Char(','), KeyModifiers::CONTROL);
    assert!(!h.ws.pending_ctrl_w);
    assert!(h.ws.settings.open);
    h.press(KeyCode::Esc, KeyModifiers::NONE);

    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(h.press_quit(KeyCode::Char('q'), KeyModifiers::CONTROL));
}

#[test]
fn f6_and_shift_f6_traverse_all_three_panes_across_widths_and_double_hidden() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# A\n").unwrap();

    let mut h = WorkspaceHarness::new(open_vault(&vault, &tmp, Keymap::Default), 144, 42);
    for (cols, rows, hide_both) in [
        (144u16, 42u16, false),
        (80, 24, false),
        (30, 12, false),
        (144, 42, true),
    ] {
        h.resize(cols, rows);
        h.ws.focus = FocusPane::Center;
        h.ws.narrow_overlay_pane = None;
        h.ws.left_rail_manual = Some(!hide_both);
        h.ws.right_rail_manual = Some(!hide_both);
        h.frame();

        for (code, mods) in [
            (KeyCode::F(6), KeyModifiers::NONE),
            (KeyCode::F(6), KeyModifiers::SHIFT),
        ] {
            let mut visited = BTreeSet::new();
            visited.insert(format!("{:?}", h.ws.focus));
            for _ in 0..3 {
                h.press(code, mods);
                visited.insert(format!("{:?}", h.ws.focus));
            }
            assert_eq!(
                visited.len(),
                3,
                "F6 ({mods:?}) failed full cycle at {cols}x{rows} hide_both={hide_both}: {visited:?}"
            );
            assert_eq!(h.ws.focus, FocusPane::Center);
        }
    }

    // Preserve narrow Right -> F6 -> Center contract.
    h.resize(80, 24);
    h.ws.select_right_tab(RightTab::Outline, 80);
    assert_eq!(h.ws.narrow_overlay_pane, Some(FocusPane::Right));
    h.frame();
    h.press(KeyCode::F(6), KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Center);
    assert_eq!(h.ws.narrow_overlay_pane, None);

    // Wide with only one rail visible preserves visible-only order.
    h.resize(144, 42);
    h.ws.left_rail_manual = Some(false);
    h.ws.right_rail_manual = Some(true);
    h.ws.focus = FocusPane::Center;
    h.frame();
    h.press(KeyCode::F(6), KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Right);
    h.press(KeyCode::F(6), KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Center);
}

#[test]
fn agent_picker_cycles_with_tab_and_rail_pending_g_consumes_non_g() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# A\n").unwrap();
    fs::write(vault.join("b.md"), "# B\n").unwrap();
    fs::write(vault.join("c.md"), "# C\n").unwrap();

    let mut h = WorkspaceHarness::new(open_vault(&vault, &tmp, Keymap::Vim), 120, 36);
    h.ws.select_right_tab(RightTab::Agent, 120);
    h.ws.agent.picker = Some(AgentPicker::Effort);
    h.ws.agent.picker_selected = 0;
    h.frame();
    h.press(KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(h.ws.agent.picker_selected, 1);
    h.press(KeyCode::Tab, KeyModifiers::SHIFT);
    assert_eq!(h.ws.agent.picker_selected, 0);
    h.press(KeyCode::BackTab, KeyModifiers::NONE);
    assert_eq!(h.ws.agent.picker_selected, 3);

    // Left rail `gj` clears pending_rail_g without moving selection.
    h.ws.select_left_tab(LeftTab::Files, 120);
    h.ws.left_selected = 1;
    h.frame();
    h.press(KeyCode::Char('g'), KeyModifiers::NONE);
    assert!(h.ws.pending_rail_g);
    h.press(KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(!h.ws.pending_rail_g);
    assert_eq!(h.ws.left_selected, 1);
}

#[test]
fn tabline_slides_window_to_keep_active_tab_and_hitbox_visible() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    for i in 0..12 {
        fs::write(
            vault.join(format!("note_{i:02}.md")),
            format!("# Note {i}\n"),
        )
        .unwrap();
    }

    let mut h = WorkspaceHarness::new(open_vault(&vault, &tmp, Keymap::Default), 144, 42);
    for i in 0..12 {
        h.ws.open_note_tab(&format!("note_{i:02}.md"), None)
            .unwrap();
    }
    h.ws.switch_tab(10); // 11th tab
    h.frame();
    let first_row = h.buffer_text().lines().next().unwrap().to_owned();
    assert!(
        first_row.contains("note_10.md"),
        "active 11th tab missing from tabline: {first_row:?}"
    );
    assert!(
        first_row.contains('‹'),
        "missing left overflow hint: {first_row:?}"
    );
    let hit = h
        .last_overlay
        .doc_tabs
        .iter()
        .find(|(_, idx)| *idx == 10)
        .copied()
        .expect("doc_tabs missing active 11th tab hitbox");
    assert!(hit.0.width > 0);
    h.click_rect(hit.0);
    assert_eq!(h.ws.active_tab, 10);
}

#[test]
fn showcmd_renders_bold_accent_beside_mode_badge_across_all_widths() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "alpha beta gamma\n").unwrap();

    let mut h = WorkspaceHarness::new(open_vault(&vault, &tmp, Keymap::Vim), 144, 42);
    let accent = h.ws.palette.accent_color();

    // VimState::has_pending() includes op_count.
    h.ws.vim.clear_pending();
    h.ws.vim.op_count = Some(2);
    assert!(h.ws.vim.has_pending());
    h.ws.vim.clear_pending();

    for (cols, rows) in [(144u16, 42u16), (48, 18), (30, 12), (20, 5)] {
        h.resize(cols, rows);
        let status_y = rows - 1;

        for (seq, expected) in [
            ("d", "d"),
            ("2c", "2c"),
            ("g", "g"),
            ("f", "f"),
            ("r", "r"),
            ("di", "di"),
        ] {
            h.ws.focus = FocusPane::Center;
            h.ws.vim.reset_to_normal();
            h.ws.pending_ctrl_w = false;
            h.ws.pending_rail_g = false;
            h.frame();
            h.type_str(seq);
            h.frame();
            let line = h
                .buffer_text()
                .lines()
                .nth(status_y as usize)
                .unwrap()
                .to_owned();
            let prefix = format!(" Normal  {expected}");
            assert!(
                line.starts_with(&prefix),
                "{cols}x{rows} seq={seq} statusline mismatch: {line:?}"
            );
            let cell = h.buffer().cell((9, status_y)).unwrap();
            assert_eq!(cell.fg, accent, "{cols}x{rows} seq={seq} not accent");
            assert!(
                cell.modifier.contains(Modifier::BOLD),
                "{cols}x{rows} seq={seq} not bold"
            );
        }

        // Ctrl+W prefix.
        h.ws.focus = FocusPane::Center;
        h.ws.vim.reset_to_normal();
        h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
        h.frame();
        let line = h
            .buffer_text()
            .lines()
            .nth(status_y as usize)
            .unwrap()
            .to_owned();
        assert!(
            line.starts_with(" Normal  ^W"),
            "{cols}x{rows} ^W mismatch: {line:?}"
        );

        // Rail `g` prefix.
        h.ws.pending_ctrl_w = false;
        h.ws.select_left_tab(LeftTab::Files, cols);
        h.press(KeyCode::Char('g'), KeyModifiers::NONE);
        h.frame();
        let line = h
            .buffer_text()
            .lines()
            .nth(status_y as usize)
            .unwrap()
            .to_owned();
        assert!(
            line.starts_with(" Normal  g"),
            "{cols}x{rows} rail g mismatch: {line:?}"
        );
        h.ws.pending_rail_g = false;
    }
}
