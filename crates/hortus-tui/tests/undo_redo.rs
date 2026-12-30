mod common;

use common::{WorkspaceHarness, open_ws_options, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::InMemoryApiSecretStore;
use hortus_tui::doc::Mode;
use hortus_tui::i18n::Lang;
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::{
    CliOpenOptions, Keymap, LiveApiConnectionTester, Workspace, WorkspaceEnv,
};
use std::fs;
use std::sync::Arc;

fn open_file_harness(
    path: &std::path::Path,
    mode: Mode,
    keymap: Keymap,
) -> (tempfile::TempDir, WorkspaceHarness) {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open_with_cli_options(
        path,
        CliOpenOptions {
            mode: Some(mode),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Some(Lang::En),
            keymap: Some(keymap),
        },
        env,
    )
    .unwrap();
    (tmp, WorkspaceHarness::new(ws, 120, 36))
}

#[test]
fn default_mode_coalesces_typing_breaks_on_boundaries_and_restores_clean_baseline() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.md");
    fs::write(&file, "Hello").unwrap();
    let (_tmp, mut h) = open_file_harness(&file, Mode::Edit, Keymap::Default);
    h.frame();
    h.ws.active_session_mut().set_cursor_1based(1, 6);
    h.frame();

    // Contiguous same-line typing merges into 1 undo step.
    h.type_str(" world");
    assert_eq!(h.ws.active_session().text().as_ref(), "Hello world");
    assert!(h.ws.active_session().dirty);
    assert_eq!(h.ws.active_session().undo.undo_len(), 1);

    // Newline creates a separate undo step.
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    h.type_str("line2");
    assert_eq!(h.ws.active_session().text().as_ref(), "Hello world\nline2");
    assert_eq!(h.ws.active_session().undo.undo_len(), 3);

    // Cursor jump breaks coalescing on the same line.
    h.press(KeyCode::Left, KeyModifiers::empty());
    h.type_str("X");
    assert_eq!(h.ws.active_session().text().as_ref(), "Hello world\nlineX2");
    assert_eq!(h.ws.active_session().undo.undo_len(), 4);

    // Save moves the clean baseline forward and seals any open group.
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(!h.ws.active_session().dirty);
    h.type_str("Y");
    assert_eq!(
        h.ws.active_session().text().as_ref(),
        "Hello world\nlineXY2"
    );
    assert!(h.ws.active_session().dirty);

    // Ctrl+Z returns straight to saved baseline (dirty == false).
    h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().text().as_ref(), "Hello world\nlineX2");
    assert!(!h.ws.active_session().dirty);

    // Undoing further makes the buffer dirty again relative to saved file.
    h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().text().as_ref(), "Hello world\nline2");
    assert!(h.ws.active_session().dirty);
    assert_eq!(h.ws.active_session().cursor.line, 1);
    assert_eq!(h.ws.active_session().cursor.byte_col, 4);

    // Ctrl+Y and Ctrl+Shift+Z both redo cleanly.
    h.press(KeyCode::Char('y'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().text().as_ref(), "Hello world\nlineX2");
    assert!(!h.ws.active_session().dirty);
    h.press(
        KeyCode::Char('Z'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(
        h.ws.active_session().text().as_ref(),
        "Hello world\nlineXY2"
    );
    assert!(h.ws.active_session().dirty);

    // Undoing all the way restores initial file text.
    while h.ws.active_session_mut().undo() {}
    assert_eq!(h.ws.active_session().text().as_ref(), "Hello");
    assert_eq!(h.ws.active_session().cursor.line, 0);
    assert_eq!(h.ws.active_session().cursor.byte_col, 5);
    assert!(h.ws.active_session().dirty);
}

#[test]
fn vim_mode_undo_redo_seals_on_insert_exit_and_supports_counts() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("vim_undo.md");
    fs::write(&file, "alpha\nbeta\ngamma").unwrap();
    let (_tmp, mut h) = open_file_harness(&file, Mode::Edit, Keymap::Vim);
    h.frame();

    // Insert group 1.
    h.press(KeyCode::Char('i'), KeyModifiers::empty());
    h.type_str("one ");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    // Insert group 2.
    h.press(KeyCode::Char('A'), KeyModifiers::empty());
    h.type_str("!");
    h.press(KeyCode::Esc, KeyModifiers::empty());
    // Atomic dd on line 2.
    h.press(KeyCode::Char('j'), KeyModifiers::empty());
    h.frame();
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().text().as_ref(), "one alpha!\ngamma");
    assert!(h.ws.active_session().dirty);

    // Undo all 3 steps in one count command (`3u`) -> back to saved baseline.
    h.press(KeyCode::Char('3'), KeyModifiers::empty());
    h.press(KeyCode::Char('u'), KeyModifiers::empty());
    assert_eq!(h.ws.active_session().text().as_ref(), "alpha\nbeta\ngamma");
    assert!(!h.ws.active_session().dirty);
    assert_eq!(h.ws.active_session().cursor.line, 0);
    assert_eq!(h.ws.active_session().cursor.byte_col, 0);

    // Redo 2 steps (`2Ctrl+r`), then verify Ctrl+Z / Ctrl+Y inside Insert mode.
    h.press(KeyCode::Char('2'), KeyModifiers::empty());
    h.press(KeyCode::Char('r'), KeyModifiers::CONTROL);
    assert_eq!(
        h.ws.active_session().text().as_ref(),
        "one alpha!\nbeta\ngamma"
    );
    assert!(h.ws.active_session().dirty);

    h.press(KeyCode::Char('i'), KeyModifiers::empty());
    h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(
        h.ws.active_session().text().as_ref(),
        "one alpha\nbeta\ngamma"
    );
    h.press(KeyCode::Char('y'), KeyModifiers::CONTROL);
    assert_eq!(
        h.ws.active_session().text().as_ref(),
        "one alpha!\nbeta\ngamma"
    );
}

#[test]
fn undo_redo_preserves_code_fences_table_structure_and_resets_on_reload() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("blocks.md");
    let initial = "\
```rust
let a = 1;
```

| Col1 | Col2 |
| --- | --- |
| A | B |
";
    fs::write(&file, initial).unwrap();
    let (_tmp, mut h) = open_file_harness(&file, Mode::Edit, Keymap::Default);
    h.ws.active_session_mut().set_cursor_1based(2, 11);
    h.frame();

    // Edit inside fenced code block.
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.type_str("let b = 2;");
    let after_code = h.ws.active_session().text();
    assert!(after_code.contains("```rust\nlet a = 1;\nlet b = 2;\n```"));

    // Undo restores original code block with fences intact.
    h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().text().as_ref(), initial);
    assert!(!h.ws.active_session().dirty);

    // Edit inside table cell (`| A | B |` is line 7, col 8 is right after `B`).
    h.ws.active_session_mut().set_cursor_1based(7, 8);
    h.frame();
    h.type_str("2");
    let after_cell = h.ws.active_session().text();
    let cell_after = h.ws.active_session().active_table_cell;
    h.press(KeyCode::Tab, KeyModifiers::empty());
    let after_row = h.ws.active_session().text();
    assert!(after_row.lines().count() > after_cell.lines().count());

    // Undo row append and cell edit; active_table_cell and fences stay exact.
    h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().text().as_ref(), after_cell.as_ref());
    assert_eq!(h.ws.active_session().active_table_cell, cell_after);
    h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().text().as_ref(), initial);
    assert!(!h.ws.active_session().dirty);

    // Redo brings table edit back cleanly.
    h.press(KeyCode::Char('y'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().text().as_ref(), after_cell.as_ref());

    // Reload from disk clears undo/redo history.
    h.ws.active_session_mut().reload_from_disk().unwrap();
    assert_eq!(h.ws.active_session().undo.undo_len(), 0);
    assert_eq!(h.ws.active_session().undo.redo_len(), 0);
    assert!(!h.ws.active_session().dirty);
}

#[test]
fn undo_stack_respects_256_step_bound_and_paste_is_single_atomic_step() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cap.md");
    fs::write(&file, "").unwrap();
    let (_tmp, mut h) = open_file_harness(&file, Mode::Edit, Keymap::Default);
    h.frame();

    // Bracketed paste is a single atomic undo step.
    assert!(hortus_tui::app::apply_paste_event(
        &mut h.ws,
        "pasted line 1\npasted line 2"
    ));
    assert_eq!(h.ws.active_session().undo.undo_len(), 1);
    h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().text().as_ref(), "");
    assert!(!h.ws.active_session().dirty);

    // Exceed 256 undo steps via alternating single-line insert + Enter.
    for i in 0..270 {
        h.ws.active_session_mut()
            .insert_text(&format!("chunk-{i}\n"));
    }
    assert_eq!(h.ws.active_session().undo.undo_len(), 256);

    // Undoing all remaining entries stops at 256 and does not falsely mark buffer clean.
    let undone = h.ws.active_session_mut().undo_steps(300);
    assert_eq!(undone, 256);
    assert!(h.ws.active_session().dirty);
}

#[test]
fn open_options_defaults_to_default_keymap() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("plain.md");
    fs::write(&file, "abc").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let env = WorkspaceEnv::for_dirs(
        test_dirs(&tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open(
        &file,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    assert_eq!(ws.keymap, Keymap::Default);
}
