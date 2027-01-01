// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Regression tests for startup guards, incremental indexing, new files, viewport lockout,
//! control/PUA sanitization, and bounded non-blocking font fallback.

mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_agent::ApprovalId;
use hortus_config::{
    DiagramState, InMemoryApiSecretStore, SessionState, Store, VaultState, WindowState,
};
use hortus_tui::app::{apply_paste_event, build_workspace_layout};
use hortus_tui::doc::Mode;
use hortus_tui::graphics::Rasterizer;
use hortus_tui::graphics::fonts::FontAtlas;
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::render::{is_viewport_too_small, should_show_cursor};
use hortus_tui::tty::{CellMetrics, ImageRegistry, ProtoArg};
use hortus_tui::ui::SingleLineInput;
use hortus_tui::workspace::agent::{AgentApprovalState, AgentPicker};
use hortus_tui::workspace::startup::{
    is_forbidden_folder_root, record_last_opened_folder, resolve_startup_target,
};
use hortus_tui::workspace::{
    CliOpenOptions, Keymap, LeftTab, LiveApiConnectionTester, RightTab, SettingsTab, Workspace,
    WorkspaceEnv,
};
use ratatui_core::layout::Rect;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

fn make_env(tmp: &tempfile::TempDir) -> WorkspaceEnv {
    WorkspaceEnv::for_dirs(
        test_dirs(tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    )
}

fn open_ws(
    target: &Path,
    tmp: &tempfile::TempDir,
    mode: Option<Mode>,
    proto: ProtoArg,
    keymap: Option<Keymap>,
    lang: Option<Lang>,
) -> Workspace {
    Workspace::open_with_cli_options(
        target,
        CliOpenOptions {
            mode,
            proto_arg: Some(proto),
            theme: None,
            lang,
            keymap,
        },
        make_env(tmp),
    )
    .unwrap()
}

#[test]
fn forbidden_roots_block_exact_roots_fallback_via_session_and_preserve_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.cache).unwrap();

    // Direct system roots are rejected; subdirectories under /tmp are allowed.
    for root in [
        "/",
        "/Users",
        "/home",
        "/var",
        "/private",
        "/private/var",
        "/tmp",
        "/private/tmp",
    ] {
        assert!(
            is_forbidden_folder_root(Path::new(root)),
            "expected {root} to be blocked"
        );
        let err = resolve_startup_target(Path::new(root), true, Some(&dirs)).unwrap_err();
        assert!(
            err.contains("note folder") && !err.to_ascii_lowercase().contains("vault"),
            "unexpected error copy: {err}"
        );
    }

    let valid_notes = tmp.path().join("notes");
    let recent_notes = tmp.path().join("recent_notes");
    let other_notes = tmp.path().join("other_notes");
    fs::create_dir_all(&valid_notes).unwrap();
    fs::create_dir_all(&recent_notes).unwrap();
    fs::create_dir_all(&other_notes).unwrap();
    assert!(!is_forbidden_folder_root(&valid_notes));

    let store = Store {
        directories: dirs.clone(),
    };

    // Implicit open of a forbidden root with no session.toml fails in < 10 ms.
    let start = Instant::now();
    assert!(resolve_startup_target(Path::new("/tmp"), false, Some(&dirs)).is_err());
    assert!(
        start.elapsed().as_millis() < 10,
        "root rejection took {:?}",
        start.elapsed()
    );

    // Explicit forbidden root ignores session.toml fallback.
    store
        .remember_diagram(DiagramState {
            vault: valid_notes.to_string_lossy().into_owned(),
            note: "a.md".into(),
            block: 0,
            collapsed: vec!["node1".into()],
            focus_scale: Some(1.5),
            focus_offset_x: None,
            focus_offset_y: None,
        })
        .unwrap();
    store
        .save_windows(SessionState {
            diagrams: Vec::new(),
            last_vault: Some(valid_notes.to_string_lossy().into_owned()),
            recent: vec![VaultState {
                path: recent_notes.to_string_lossy().into_owned(),
                tabs: vec!["r.md".into()],
                selected: Some("r.md".into()),
                views: BTreeMap::new(),
                visible: None,
            }],
            windows: Some(vec![WindowState {
                id: "w1".into(),
                path: valid_notes.to_string_lossy().into_owned(),
                tabs: vec!["a.md".into()],
                selected: Some("a.md".into()),
                views: BTreeMap::new(),
                frame: None,
                visible: None,
                layout: None,
            }]),
            default_visible: BTreeMap::new(),
        })
        .unwrap();
    assert!(resolve_startup_target(Path::new("/tmp"), true, Some(&dirs)).is_err());

    // Implicit open falls back to last_vault and sets localized toast key.
    let (resolved, toast_key) =
        resolve_startup_target(Path::new("/tmp"), false, Some(&dirs)).unwrap();
    assert_eq!(resolved, valid_notes);
    assert_eq!(toast_key, Some(Key::StatusOpenedLastFolder));
    assert!(
        !tr(Lang::En, Key::StatusOpenedLastFolder)
            .to_ascii_lowercase()
            .contains("vault")
    );
    assert!(
        !tr(Lang::Zh, Key::StatusOpenedLastFolder)
            .to_ascii_lowercase()
            .contains("vault")
    );

    // Non-existent last_vault skips to windows -> recent.
    let missing_dir = tmp.path().join("gone");
    store
        .save_windows(SessionState {
            diagrams: Vec::new(),
            last_vault: Some(missing_dir.to_string_lossy().into_owned()),
            recent: vec![VaultState {
                path: recent_notes.to_string_lossy().into_owned(),
                ..VaultState::default()
            }],
            windows: Some(vec![WindowState {
                id: "w2".into(),
                path: "/tmp".into(),
                ..WindowState::default()
            }]),
            default_visible: BTreeMap::new(),
        })
        .unwrap();
    let (resolved_recent, _) =
        resolve_startup_target(Path::new("/tmp"), false, Some(&dirs)).unwrap();
    assert_eq!(resolved_recent, recent_notes);

    // Non-destructive update of last_vault preserves windows, diagrams, and recent.
    record_last_opened_folder(Some(&dirs.cache), &other_notes);
    let after = store.session().unwrap();
    assert_eq!(
        after.last_vault.as_deref(),
        Some(
            fs::canonicalize(&other_notes)
                .unwrap()
                .to_string_lossy()
                .as_ref()
        )
    );
    assert_eq!(after.diagrams.len(), 1);
    assert_eq!(after.diagrams[0].collapsed, vec!["node1".to_string()]);
    assert_eq!(after.windows.as_ref().unwrap().len(), 1);
    assert_eq!(after.windows.as_ref().unwrap()[0].id, "w2");
    assert_eq!(after.recent.len(), 1);
    assert_eq!(
        after.recent[0].path,
        recent_notes.to_string_lossy().into_owned()
    );
}

#[test]
fn large_folder_indexes_first_512_synchronously_and_flushes_on_queries() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("big_notes");
    fs::create_dir_all(&vault).unwrap();

    fs::write(vault.join("target_note.md"), "# Target\n\nanchor body\n").unwrap();
    for i in 0..2049 {
        let name = format!("n_{i:04}.md");
        let body = if i == 2048 {
            "# Tail\n\n#tailtag tail_unique_token [[target_note]]\n".to_owned()
        } else {
            format!("# Note {i}\n\nbody {i}\n")
        };
        fs::write(vault.join(name), body).unwrap();
    }

    let mut ws = open_ws(
        &vault,
        &tmp,
        Some(Mode::Edit),
        ProtoArg::Ascii,
        Some(Keymap::Default),
        Some(Lang::En),
    );
    assert_eq!(ws.folder_files().len(), 2050);
    assert_eq!(ws.pending_index_files.len(), 2050 - 512);

    // Idle batch drains incrementally.
    assert_eq!(ws.index_next_batch(64), 64);
    assert_eq!(ws.pending_index_files.len(), 2050 - 512 - 64);

    // Search flushes remaining queue immediately and finds the final file.
    ws.search_query.set("tail_unique_token");
    ws.update_search_hits();
    assert!(ws.pending_index_files.is_empty());
    assert!(ws.search_hits.iter().any(|h| h.path == "n_2048.md"));

    // Fresh open: Tags flushes immediately.
    let mut ws_tags = open_ws(
        &vault,
        &tmp,
        Some(Mode::Edit),
        ProtoArg::Ascii,
        Some(Keymap::Default),
        Some(Lang::En),
    );
    assert!(!ws_tags.pending_index_files.is_empty());
    ws_tags.select_left_tab(LeftTab::Tags, 120);
    assert!(ws_tags.pending_index_files.is_empty());
    assert!(ws_tags.tags().iter().any(|t| t.tag == "tailtag"));

    // Fresh open: Backlinks flushes immediately.
    let mut ws_bl = open_ws(
        &vault,
        &tmp,
        Some(Mode::Edit),
        ProtoArg::Ascii,
        Some(Keymap::Default),
        Some(Lang::En),
    );
    ws_bl.open_note_tab("target_note.md", None).unwrap();
    assert!(!ws_bl.pending_index_files.is_empty());
    ws_bl.select_right_tab(RightTab::Backlinks, 120);
    assert!(ws_bl.pending_index_files.is_empty());
    assert!(ws_bl.backlinks().iter().any(|b| b.source == "n_2048.md"));
}

#[test]
fn non_existent_file_opens_unsaved_standalone_buffer_and_rejects_invalid_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let new_file = tmp.path().join("new_note.md");
    assert!(!new_file.exists());

    let mut ws = open_ws(
        &new_file,
        &tmp,
        None,
        ProtoArg::Ascii,
        Some(Keymap::Default),
        Some(Lang::En),
    );
    assert!(!ws.is_folder());
    assert!(!ws.active_session().dirty);
    assert!(!new_file.exists());

    ws.active_session_mut().insert_text("# Created\n");
    assert!(ws.active_session().dirty);
    assert!(!new_file.exists());
    ws.save_active_tab().unwrap();
    assert!(new_file.exists());
    assert!(!ws.active_session().dirty);
    assert_eq!(fs::read_to_string(&new_file).unwrap(), "# Created\n");

    // Reject trailing slash, unsupported extension, control char name, and symlink parent.
    assert!(
        Workspace::open_with_cli_options(
            Path::new(&format!("{}/", tmp.path().join("dir_end.md").display())),
            CliOpenOptions {
                mode: None,
                proto_arg: Some(ProtoArg::Ascii),
                theme: None,
                lang: None,
                keymap: None,
            },
            make_env(&tmp),
        )
        .is_err()
    );
    assert!(
        Workspace::open_with_cli_options(
            &tmp.path().join("bad.bin"),
            CliOpenOptions {
                mode: None,
                proto_arg: Some(ProtoArg::Ascii),
                theme: None,
                lang: None,
                keymap: None,
            },
            make_env(&tmp),
        )
        .is_err()
    );
    assert!(
        Workspace::open_with_cli_options(
            &tmp.path().join("bad\x07.md"),
            CliOpenOptions {
                mode: None,
                proto_arg: Some(ProtoArg::Ascii),
                theme: None,
                lang: None,
                keymap: None,
            },
            make_env(&tmp),
        )
        .is_err()
    );

    #[cfg(unix)]
    {
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        let sym_dir = tmp.path().join("sym_dir");
        std::os::unix::fs::symlink(&outside, &sym_dir).unwrap();
        // New standalone files under a symlink parent directory are allowed and canonicalized.
        let mut sym_parent_ws = Workspace::open_with_cli_options(
            &sym_dir.join("escape.md"),
            CliOpenOptions {
                mode: None,
                proto_arg: Some(ProtoArg::Ascii),
                theme: None,
                lang: None,
                keymap: None,
            },
            make_env(&tmp),
        )
        .unwrap();
        assert_eq!(
            sym_parent_ws.active_session().standalone_path(),
            Some(
                fs::canonicalize(&outside)
                    .unwrap()
                    .join("escape.md")
                    .as_path()
            )
        );
        sym_parent_ws.active_session_mut().insert_text("ok\n");
        sym_parent_ws.save_active_tab().unwrap();
        assert_eq!(
            fs::read_to_string(outside.join("escape.md")).unwrap(),
            "ok\n"
        );
        let dangling = tmp.path().join("dangling.md");
        std::os::unix::fs::symlink(outside.join("nope.md"), &dangling).unwrap();
        assert!(
            Workspace::open_with_cli_options(
                &dangling,
                CliOpenOptions {
                    mode: None,
                    proto_arg: Some(ProtoArg::Ascii),
                    theme: None,
                    lang: None,
                    keymap: None,
                },
                make_env(&tmp),
            )
            .is_err()
        );
    }
}

#[test]
fn tiny_viewport_blocks_blind_actions_approval_rejects_modified_enter_and_20x5_keeps_cursor() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# A\n\nhello\n").unwrap();
    fs::write(vault.join("b.md"), "# B\n\nworld\n").unwrap();

    let mut ws = open_ws(
        &vault,
        &tmp,
        Some(Mode::Edit),
        ProtoArg::Ascii,
        Some(Keymap::Default),
        Some(Lang::En),
    );
    ws.open_note_tab("b.md", None).unwrap();
    ws.active_session_mut().insert_text("DIRTY");
    assert_eq!(ws.tabs.len(), 2);

    ws.agent.pending_approval = Some(AgentApprovalState {
        id: ApprovalId(1),
        title: "Modify note".into(),
        selected: 0,
    });
    ws.select_right_tab(RightTab::Agent, 120);

    let mut h = WorkspaceHarness::new(ws, 18, 3);
    assert!(is_viewport_too_small(Rect::new(0, 0, 18, 3)));
    h.frame();
    assert!(h.last_overlay.cursor_screen.is_none());

    for (code, mods) in [
        (KeyCode::Enter, KeyModifiers::NONE),
        (KeyCode::Enter, KeyModifiers::ALT),
        (KeyCode::Enter, KeyModifiers::CONTROL),
        (KeyCode::Enter, KeyModifiers::SHIFT),
        (KeyCode::Enter, KeyModifiers::SUPER),
        (KeyCode::Char('w'), KeyModifiers::CONTROL),
        (KeyCode::Char('w'), KeyModifiers::CONTROL),
        (KeyCode::Char('y'), KeyModifiers::NONE),
        (KeyCode::Char('a'), KeyModifiers::NONE),
        (KeyCode::Char('n'), KeyModifiers::NONE),
        (KeyCode::Char('r'), KeyModifiers::ALT),
    ] {
        h.press(code, mods);
    }
    assert!(!apply_paste_event(&mut h.ws, "BLIND_PASTE"));
    assert_eq!(h.ws.tabs.len(), 2);
    assert!(h.ws.agent.pending_approval.is_some());
    assert!(!h.ws.active_session().text().contains("BLIND_PASTE"));
    assert!(h.ws.agent.draft.is_empty());

    // Resize to normal width: modified Enter must still refuse to approve.
    h.resize(120, 36);
    h.ws.select_right_tab(RightTab::Agent, 120);
    h.frame();
    for mods in [
        KeyModifiers::ALT,
        KeyModifiers::CONTROL,
        KeyModifiers::SHIFT,
        KeyModifiers::SUPER,
    ] {
        h.press(KeyCode::Enter, mods);
        assert!(
            h.ws.agent.pending_approval.is_some(),
            "Enter with {mods:?} must not approve"
        );
    }

    // Small heights 4..=6 at width 20 keep cursor_screen valid inside viewport.
    for rows in [4u16, 5, 6] {
        h.resize(20, rows);

        // Agent rail.
        h.ws.settings.open = false;
        h.ws.quick_open.open = false;
        h.ws.agent.picker = Some(AgentPicker::Effort);
        h.ws.select_right_tab(RightTab::Agent, 20);
        h.frame();
        assert!(should_show_cursor(&h.ws));
        let cur = h.last_overlay.cursor_screen.expect("agent cursor at 20xH");
        assert!(
            cur.0 < 20 && cur.1 < rows,
            "agent cursor out of bounds {cur:?} for 20x{rows}"
        );

        // Quick Open.
        h.ws.open_quick_open("a");
        h.frame();
        assert!(should_show_cursor(&h.ws));
        let cur = h
            .last_overlay
            .cursor_screen
            .expect("quick open cursor at 20xH");
        assert!(
            cur.0 < 20 && cur.1 < rows,
            "quick open cursor out of bounds {cur:?} for 20x{rows}"
        );
        h.ws.quick_open.open = false;

        // Settings editing field.
        h.ws.open_settings(SettingsTab::Agent);
        h.ws.settings.editing_field = Some(hortus_tui::workspace::AgentField::BaseUrl);
        h.frame();
        assert!(should_show_cursor(&h.ws));
        let cur = h
            .last_overlay
            .cursor_screen
            .expect("settings cursor at 20xH");
        assert!(
            cur.0 < 20 && cur.1 < rows,
            "settings cursor out of bounds {cur:?} for 20x{rows}"
        );
        h.ws.settings.editing_field = None;
        h.ws.settings.open = false;
    }
}

#[test]
fn paste_and_single_line_strip_controls_and_private_use_codepoints() {
    let payload = "A\x01\x03\x17\x1b[31m\u{0085}\u{10EEEE}\u{E000}\r\nB\tC";

    let mut input = SingleLineInput::new("");
    input.insert_str(payload);
    assert_eq!(input.as_str(), "A[31mBC");

    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("clean.md");
    fs::write(&file, "").unwrap();
    let ws = open_ws(
        &file,
        &tmp,
        Some(Mode::Edit),
        ProtoArg::Ascii,
        Some(Keymap::Default),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 80, 24);
    h.frame();
    assert!(apply_paste_event(&mut h.ws, payload));
    assert_eq!(h.ws.active_session().text().as_ref(), "A[31m\nB\tC");
    h.frame();
    let text = h.buffer_text();
    for bad in [
        '\x01',
        '\x03',
        '\x17',
        '\x1b',
        '\u{0085}',
        '\u{10EEEE}',
        '\u{E000}',
    ] {
        assert!(!text.contains(bad), "buffer leaked {bad:?}");
    }
}

#[test]
fn emoji_math_does_not_freeze_and_font_atlas_cache_is_bounded() {
    // Bound external font file cache under diverse missing/obscure codepoints.
    let mut atlas = FontAtlas::new();
    let t0 = Instant::now();
    let _ = atlas.measure_math_fallback('🚀');
    let cold_probe = t0.elapsed();
    let t1 = Instant::now();
    let _ = atlas.measure_math_fallback('🚀');
    let hot_probe = t1.elapsed();
    assert!(
        cold_probe.as_millis() < 30 && hot_probe.as_millis() < 30,
        "emoji probe too slow: cold={cold_probe:?}, hot={hot_probe:?}"
    );
    for cp in 0x1F600u32..0x1F640 {
        if let Some(ch) = char::from_u32(cp) {
            let _ = atlas.measure_math_fallback(ch);
        }
    }
    for ch in [
        '⚡', '✨', '☀', '☄', '★', '☆', '♫', '♪', '𐐷', '𒀀', '𓀀', '𔐀', '𖠀', '𝄢',
    ] {
        let _ = atlas.measure_math_fallback(ch);
    }
    assert!(
        atlas.cached_file_count() <= 32,
        "font file cache exceeded bound: {}",
        atlas.cached_file_count()
    );

    // Full Kitty layout build with `$🚀$` stays well under 30 ms.
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("emoji_math.md");
    fs::write(&file, "Line one\n\n$🚀$\n\nAfter\n").unwrap();
    let mut ws = open_ws(
        &file,
        &tmp,
        Some(Mode::Read),
        ProtoArg::Kitty,
        Some(Keymap::Default),
        Some(Lang::En),
    );
    let mut rasterizer = Rasterizer::new();
    let mut registry = ImageRegistry::default();
    let l0 = Instant::now();
    let _ = build_workspace_layout(
        &mut ws,
        &mut rasterizer,
        &mut registry,
        CellMetrics::DEFAULT,
        80,
        24,
    );
    let cold_layout = l0.elapsed();
    let l1 = Instant::now();
    let _ = build_workspace_layout(
        &mut ws,
        &mut rasterizer,
        &mut registry,
        CellMetrics::DEFAULT,
        80,
        24,
    );
    let hot_layout = l1.elapsed();
    assert!(
        hot_layout.as_millis() < 30,
        "hot $🚀$ layout took {hot_layout:?} (cold={cold_layout:?})"
    );
    eprintln!(
        "emoji_math timings: cold_probe={cold_probe:?} hot_probe={hot_probe:?} cold_layout={cold_layout:?} hot_layout={hot_layout:?} cached_files={}",
        atlas.cached_file_count()
    );
}
