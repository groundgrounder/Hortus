// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Integration checks for in-app folder switching, collapsible file tree & CRUD,
//! tab overflow/middle-click, Search filename + Esc, right-rail clamping, Read mode Enter,
//! table inline styles, Visual selection on block surfaces, and 5,000+ line layout cache perf.

mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use hortus_config::{Directories, InMemoryApiSecretStore, Store};
use hortus_tui::app::{build_workspace_layout_cached, handle_workspace_mouse};
use hortus_tui::doc::Mode;
use hortus_tui::doc::layout::{RowKind, VisualLayoutCache};
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::render::workspace_geometry;
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::{
    CliOpenOptions, FileTreeRow, FocusPane, FolderDialogKind, Keymap, LeftTab,
    LiveApiConnectionTester, RightTab, Workspace, WorkspaceEnv,
};
use ratatui_core::layout::Rect;
use std::fs;
use std::os::unix::fs::symlink;
use std::sync::Arc;
use std::time::Instant;

fn open_folder(vault: &std::path::Path, dirs: Directories, mode: Mode) -> Workspace {
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    Workspace::open_with_cli_options(
        vault,
        CliOpenOptions {
            mode: Some(mode),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Some(Lang::En),
            keymap: Some(Keymap::Default),
        },
        env,
    )
    .unwrap()
}

#[test]
fn in_app_folder_switch_lists_recent_guards_roots_confirms_dirty_and_updates_session_toml() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault_a = tmp.path().join("vault_a");
    let vault_b = tmp.path().join("vault_b");
    let link_b = tmp.path().join("link_b");
    fs::create_dir_all(&vault_a).unwrap();
    fs::create_dir_all(&vault_b).unwrap();
    fs::write(vault_a.join("a.md"), "# Vault A\n").unwrap();
    fs::write(vault_b.join("b.md"), "# Vault B\n").unwrap();
    symlink(&vault_b, &link_b).unwrap();

    fs::create_dir_all(&dirs.cache).unwrap();
    let store = Store {
        directories: dirs.clone(),
    };
    store
        .remember(hortus_config::VaultState {
            path: vault_b.to_string_lossy().into_owned(),
            ..Default::default()
        })
        .unwrap();

    let ws = open_folder(&vault_a, dirs.clone(), Mode::Edit);
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();

    // Folder mode Ctrl+O opens folder switcher listing recent vault_b.
    h.press(KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert!(h.ws.folder_dialog.open);
    assert_eq!(h.ws.folder_dialog.kind, FolderDialogKind::OpenFolder);
    assert_eq!(
        h.ws.folder_dialog.recent,
        vec![fs::canonicalize(&vault_b).unwrap()]
    );
    let modal_txt = h.frame_text();
    assert!(modal_txt.contains("Open folder"), "{modal_txt}");
    assert!(modal_txt.contains("vault_b"), "{modal_txt}");

    // Refuses /tmp root.
    assert!(h.ws.switch_folder_input("/tmp").is_err());
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusUpgradeForbiddenRoot))
    );

    // Dirty tab requires second confirm to switch via symlink.
    h.ws.close_folder_dialog();
    h.ws.active_session_mut().insert_text("unsaved");
    assert!(h.ws.active_session().dirty);
    assert!(!h.ws.switch_folder_path(&link_b).unwrap());
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusSwitchFolderDirtyPrompt))
    );
    assert_eq!(h.ws.active_tab_ref().display_name, "a.md");

    // Second attempt confirms switch, canonicalizes symlink, zero eager snapshot, updates session.toml.
    assert!(h.ws.switch_folder_path(&link_b).unwrap());
    let canon_b = fs::canonicalize(&vault_b).unwrap();
    assert_eq!(h.ws.folder_root(), Some(canon_b.as_path()));
    assert_eq!(h.ws.active_tab_ref().display_name, "b.md");
    assert!(h.ws.history_session_id.is_none());
    let session = store.session().unwrap();
    assert_eq!(
        session.last_vault.as_deref(),
        Some(canon_b.to_string_lossy().as_ref())
    );

    // Quick Open exposes `Open folder…` and opens the folder switcher modal.
    h.press(KeyCode::Char('p'), KeyModifiers::CONTROL);
    assert!(h.ws.quick_open.open);
    h.type_str("Open folder");
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert!(h.ws.folder_dialog.open);
    assert_eq!(h.ws.folder_dialog.kind, FolderDialogKind::OpenFolder);
    h.ws.close_folder_dialog();

    // Vim `:open <dir>` switches directly to vault_a.
    h.ws.apply_keymap(Keymap::Vim);
    h.ws.focus = FocusPane::Center;
    h.press(KeyCode::Char(':'), KeyModifiers::NONE);
    h.type_str(&format!("open {}", vault_a.display()));
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    let canon_a = fs::canonicalize(&vault_a).unwrap();
    assert_eq!(h.ws.folder_root(), Some(canon_a.as_path()));
    assert_eq!(h.ws.active_tab_ref().display_name, "a.md");
}

#[test]
fn files_tree_collapse_middle_truncate_crud_and_tag_clear() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("vault");
    let deep = vault.join("projects/2026/architecture/specs");
    fs::create_dir_all(&deep).unwrap();
    fs::write(
        deep.join("final_design.md"),
        "---\ntags: [Project]\n---\n# Final Design\n",
    )
    .unwrap();

    let ws = open_folder(&vault, dirs.clone(), Mode::Read);
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.ws.focus = FocusPane::Left;
    let txt = h.frame_text();
    // Leaf filename remains visible even in a 22-col left rail!
    assert!(txt.contains("final_design.md"), "{txt}");

    // Collapse top dir with `h`, verify child hidden, expand with `Space`.
    h.press(KeyCode::Char('h'), KeyModifiers::NONE);
    assert!(matches!(
        h.ws.file_tree_rows()[0],
        FileTreeRow::Dir {
            collapsed: true,
            ..
        }
    ));
    assert_eq!(h.ws.file_tree_rows().len(), 1);
    h.press(KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(h.ws.file_tree_rows().len() > 1);

    // Create folder (`A`), create note (`a`), rename note (`r`).
    h.ws.left_selected = 0;
    h.ws.create_folder_in_folder("", "inbox").unwrap();
    let created = h.ws.create_note_in_folder("inbox", "hello").unwrap();
    assert_eq!(created, "inbox/hello.md");
    let renamed =
        h.ws.rename_entry_in_folder("inbox/hello.md", "renamed.md")
            .unwrap();
    assert_eq!(renamed, "inbox/renamed.md");
    assert_eq!(h.ws.active_tab_ref().display_name, "inbox/renamed.md");
    assert!(vault.join("inbox/renamed.md").is_file());

    // Raw tag name displayed and Clear button stays reachable in narrow rail, cleared via `x`.
    h.ws.toggle_tag_filter("project");
    assert_eq!(h.ws.active_tag_raw.as_deref(), Some("Project"));
    h.resize(100, 30);
    h.ws.focus = FocusPane::Left;
    h.ws.narrow_overlay_pane = Some(FocusPane::Left);
    let filtered_txt = h.frame_text();
    assert!(filtered_txt.contains("Clear"), "{filtered_txt}");
    assert!(h.last_overlay.clear_tag_rect.is_some());
    h.press(KeyCode::Char('x'), KeyModifiers::NONE);
    assert!(h.ws.active_tag_filter.is_none());
    assert_eq!(h.ws.left_selected, 0);

    // Empty folder can create its first note directly.
    let empty_vault = tmp.path().join("empty");
    fs::create_dir_all(&empty_vault).unwrap();
    let mut ews = open_folder(&empty_vault, dirs, Mode::Edit);
    ews.create_note_in_folder("", "first").unwrap();
    assert_eq!(ews.active_tab_ref().display_name, "first.md");
    assert!(empty_vault.join("first.md").is_file());
}

#[test]
fn tab_overflow_middle_click_search_filename_esc_right_clamp_and_read_enter() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    for i in 0..10 {
        fs::write(
            vault.join(format!("long_note_name_{i:02}.md")),
            format!("# Note {i}\n\nLine body.\n"),
        )
        .unwrap();
    }
    fs::write(
        vault.join("zzzfindme.md"),
        "# Generic\n\nNo keyword here.\n",
    )
    .unwrap();
    let filler = "Filler paragraph line.\n".repeat(40);
    let trailing = "Trailing paragraph line.\n".repeat(25);
    fs::write(
        vault.join("reader.md"),
        format!("# Top\n\n{filler}\nSee [[zzzfindme]] here.\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n{trailing}"),
    )
    .unwrap();

    let ws = open_folder(&vault, dirs, Mode::Read);
    let mut h = WorkspaceHarness::new(ws, 110, 20);
    for i in 0..10 {
        h.ws.open_note_tab(&format!("long_note_name_{i:02}.md"), None)
            .unwrap();
    }
    h.frame();
    // Overflow prev arrow clickable.
    let prev = h.last_overlay.tab_prev_trigger.expect("tab prev trigger");
    let before = h.ws.active_tab;
    h.click_rect(prev);
    assert_eq!(h.ws.active_tab, before - 1);

    // Middle-click closes clicked tab.
    h.frame();
    let (tab_rect, tab_idx) = h.last_overlay.doc_tabs[0];
    let expected_len = h.ws.tabs.len() - 1;
    let area = Rect::new(0, 0, h.cols, h.rows);
    let geom = workspace_geometry(area, &h.ws);
    let layout = h.last_layout.as_ref().unwrap();
    handle_workspace_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Middle),
            column: tab_rect.x,
            row: tab_rect.y,
            modifiers: KeyModifiers::empty(),
        },
        &mut h.ws,
        layout,
        &h.last_overlay,
        geom.viewport_rows as usize,
        h.cols,
    );
    assert_eq!(h.ws.tabs.len(), expected_len);
    let _ = tab_idx;

    // Search hits filename zzzfindme.md (and reader.md wikilink); Esc clears query first, second Esc returns to Center.
    h.ws.select_left_tab(LeftTab::Search, h.cols);
    h.frame();
    h.type_str("zzzfindme");
    assert!(
        h.ws.search_hits
            .iter()
            .any(|hit| hit.path == "zzzfindme.md" && hit.count == 1 && hit.line == 0),
        "expected filename-only hit for zzzfindme.md in {:?}",
        h.ws.search_hits
    );
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Left);
    assert!(h.ws.search_query.is_empty());
    assert!(h.ws.search_hits.is_empty());
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Center);

    // Right rail clamps right_selected when switching to a shorter outline.
    h.ws.open_note_tab("reader.md", None).unwrap();
    h.ws.select_right_tab(RightTab::Outline, h.cols);
    h.ws.right_selected = 99;
    h.ws.clamp_right_selected();
    assert_eq!(h.ws.right_selected, 0);

    // Read mode keyboard scroll syncs cursor so Enter follows wikilink & opens diagram viewer.
    h.ws.focus = FocusPane::Center;
    h.ws.active_session_mut().mode = Mode::Read;
    h.frame();
    h.press(KeyCode::Char('G'), KeyModifiers::SHIFT);
    assert!(h.ws.active_session().cursor.line > 30);
    h.press(KeyCode::Char('g'), KeyModifiers::NONE);
    assert_eq!(h.ws.active_session().scroll_row, 0);
    // Scroll until the wikilink line is at the top of the viewport, then press Enter.
    let link_line =
        h.ws.active_session()
            .text()
            .lines()
            .position(|l| l.contains("[[zzzfindme]]"))
            .unwrap();
    let vrow = h.layout().line_to_first_vrow[link_line];
    h.ws.active_session_mut().scroll_row = vrow;
    h.press(KeyCode::Char('k'), KeyModifiers::NONE);
    h.press(KeyCode::Char('j'), KeyModifiers::NONE);
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(h.ws.active_tab_ref().display_name, "zzzfindme.md");

    // Read mode keyboard scroll to mermaid fence + Enter opens diagram viewer.
    h.ws.open_note_tab("reader.md", None).unwrap();
    h.ws.active_session_mut().mode = Mode::Read;
    h.ws.focus = FocusPane::Center;
    h.frame();
    let diag_line =
        h.ws.active_session()
            .text()
            .lines()
            .position(|l| l.contains("```mermaid"))
            .unwrap();
    h.ws.active_session_mut().scroll_row = h.layout().line_to_first_vrow[diag_line];
    h.press(KeyCode::Char('k'), KeyModifiers::NONE);
    h.press(KeyCode::Char('j'), KeyModifiers::NONE);
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert!(h.ws.diagram_viewer.open);
    h.ws.diagram_viewer.open = false;

    // Changes preview lines are clickable and select their owning entry.
    let mk_entry = |id: &str| hortus_history::review::ReviewEntry {
        id: id.into(),
        old_path: Some(id.into()),
        new_path: Some(id.into()),
        change: hortus_history::review::ChangeKind::Modified,
        before: None,
        after: None,
        text: true,
        content_identical: false,
        before_digest: None,
        after_digest: None,
    };
    h.resize(120, 30);
    h.ws.select_right_tab(RightTab::Changes, h.cols);
    h.ws.history_session_id = Some("test-session".into());
    h.ws.changes = vec![
        hortus_tui::workspace::ChangeItem {
            entry: mk_entry("a.md"),
            add_count: 1,
            del_count: 0,
            preview_lines: vec![hortus_tui::workspace::DiffPreviewLine {
                kind: hortus_tui::workspace::DiffPreviewKind::Added,
                text: "+first".into(),
            }],
        },
        hortus_tui::workspace::ChangeItem {
            entry: mk_entry("b.md"),
            add_count: 1,
            del_count: 0,
            preview_lines: vec![hortus_tui::workspace::DiffPreviewLine {
                kind: hortus_tui::workspace::DiffPreviewKind::Added,
                text: "+second".into(),
            }],
        },
    ];
    h.ws.focus = FocusPane::Right;
    h.ws.right_selected = 0;
    h.frame();
    let preview_rects: Vec<_> = h
        .last_overlay
        .right_rows
        .iter()
        .filter(|(_, idx)| *idx == 1)
        .map(|(r, _)| *r)
        .collect();
    assert!(
        preview_rects.len() >= 2,
        "expected header + preview line rects for Changes item 1: {preview_rects:?}"
    );
    h.click_rect(preview_rects[1]);
    assert_eq!(h.ws.right_selected, 1);
}

#[test]
fn table_inline_styles_and_visual_selection_highlight_block_surfaces() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(
        vault.join("rich.md"),
        "| Name | Info |\n| :--- | :--- |\n| **Bold** | `code` [[link]] |\n\n```mermaid\nflowchart LR\n  A[One] --> B[Two]\n```\n",
    )
    .unwrap();

    let ws = open_folder(&vault, dirs, Mode::Edit);
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.ws.apply_keymap(Keymap::Vim);
    h.ws.focus = FocusPane::Center;
    h.frame();

    let layout = h.layout();
    let has_inline_table_style = layout.rows.iter().any(|r| {
        matches!(r.kind, RowKind::TableRow { is_header: false })
            && r.spans
                .iter()
                .any(|s| s.style.bold || s.style.inline_code || s.style.wiki_link)
    });
    assert!(
        has_inline_table_style,
        "expected inline bold/code/link styles inside table cells"
    );

    // Visual Line across the whole file highlights TableRule and AsciiDiagram rows.
    h.press(KeyCode::Char('V'), KeyModifiers::SHIFT);
    h.press(KeyCode::Char('G'), KeyModifiers::SHIFT);
    h.frame();
    let sel_bg = h.ws.palette.active_row_bg_color();
    let geom = workspace_geometry(Rect::new(0, 0, h.cols, h.rows), &h.ws);
    let buf = h.buffer();
    let rule_y = h
        .layout()
        .rows
        .iter()
        .position(|r| matches!(r.kind, RowKind::TableRule))
        .expect("TableRule row") as u16
        + geom.doc_viewport_rect.y;
    assert_eq!(
        buf.cell((geom.content_origin_x, rule_y)).unwrap().bg,
        sel_bg
    );
    let diag_y = h
        .layout()
        .rows
        .iter()
        .position(|r| matches!(r.kind, RowKind::AsciiDiagram))
        .expect("AsciiDiagram row") as u16
        + geom.doc_viewport_rect.y;
    assert_eq!(
        buf.cell((geom.content_origin_x, diag_y)).unwrap().bg,
        sel_bg
    );
}

#[test]
fn large_5000_line_doc_cursor_moves_hit_layout_cache_and_stay_fast() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    let mut big = String::new();
    for i in 0..1700 {
        big.push_str(&format!(
            "# Heading {i}\n\nParagraph {i} with **bold** and `code` tokens.\n\n"
        ));
    }
    assert!(big.lines().count() >= 5000);
    fs::write(vault.join("long.md"), &big).unwrap();

    let mut ws = open_folder(&vault, dirs, Mode::Edit);
    let mut cache = VisualLayoutCache::new();
    let mut raster = hortus_tui::graphics::Rasterizer::new();
    let mut reg = hortus_tui::tty::ImageRegistry::default();
    let metrics = hortus_tui::tty::CellMetrics::DEFAULT;

    let _cold =
        build_workspace_layout_cached(&mut ws, &mut cache, &mut raster, &mut reg, metrics, 80, 32);
    assert_eq!(ws.layout_build_count, 1);
    assert_eq!(ws.layout_cache_hits, 0);

    // Horizontal move on the same line: pure O(1) cache hit.
    ws.active_session_mut().cursor.byte_col = 4;
    let _hit =
        build_workspace_layout_cached(&mut ws, &mut cache, &mut raster, &mut reg, metrics, 80, 32);
    assert_eq!(ws.layout_build_count, 1);
    assert_eq!(ws.layout_cache_hits, 1);

    // Vertical moves across plain lines: incremental 2-line patch, zero cold rebuilds, < 20 ms each.
    let mut max_step_ms = 0u128;
    for target_line in [2usize, 5, 8, 11, 14] {
        ws.active_session_mut().cursor.line = target_line;
        ws.active_session_mut().cursor.byte_col = 0;
        let t0 = Instant::now();
        let _patched = build_workspace_layout_cached(
            &mut ws,
            &mut cache,
            &mut raster,
            &mut reg,
            metrics,
            80,
            32,
        );
        max_step_ms = max_step_ms.max(t0.elapsed().as_millis());
    }
    assert_eq!(ws.layout_build_count, 1, "expected zero cold rebuilds");
    assert_eq!(ws.layout_cache_hits, 6);
    assert!(
        max_step_ms < 20,
        "cached single-step cursor move exceeded 20 ms: {max_step_ms} ms"
    );
}
