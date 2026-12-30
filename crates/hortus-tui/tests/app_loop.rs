mod common;

use common::{WorkspaceHarness, open_ws_options, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::InMemoryApiSecretStore;
use hortus_tui::doc::layout::VisualLayout;
use hortus_tui::doc::{DrawerId, Mode, SourcePos};
use hortus_tui::i18n::Lang;
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::{LiveApiConnectionTester, Workspace, WorkspaceEnv};
use std::sync::Arc;

fn top_source_line(layout: &VisualLayout, scroll: usize) -> usize {
    layout
        .rows
        .get(scroll)
        .and_then(|row| row.source_line)
        .expect("top visible row must map to a source line")
}

fn open_harness(
    path: &std::path::Path,
    mode: Option<Mode>,
    cols: u16,
    rows: u16,
) -> WorkspaceHarness {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open(path, open_ws_options(mode, ProtoArg::Ascii, Lang::Zh), env).unwrap();
    WorkspaceHarness::new(ws, cols, rows)
}

#[test]
fn read_mode_scroll_and_mode_switches_preserve_viewport_anchor() {
    let dir = tempfile::tempdir().unwrap();
    let body = (0..80)
        .map(|i| format!("Line {i:02} content"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(dir.path().join("alpha.md"), body).unwrap();

    let mut app = open_harness(dir.path(), None, 100, 21);
    assert_eq!(app.ws.active_session().mode, Mode::Read);
    assert_eq!(app.ws.active_session().cursor, SourcePos::default());

    app.frame();
    assert_eq!(app.layout().total_rows(), 80);
    assert_eq!(app.ws.active_session().scroll_row, 0);

    for expected in 1..=3 {
        app.press(KeyCode::Down, KeyModifiers::empty());
        app.frame();
        assert_eq!(app.ws.active_session().scroll_row, expected);
        assert_eq!(top_source_line(app.layout(), expected), expected);
        assert_eq!(app.ws.active_session().cursor.line, 0);
    }

    app.press(KeyCode::PageDown, KeyModifiers::empty());
    app.frame();
    let scroll_after_pgdn = app.ws.active_session().scroll_row;
    assert!(scroll_after_pgdn > 3);
    assert_eq!(
        top_source_line(app.layout(), scroll_after_pgdn),
        scroll_after_pgdn
    );

    app.press(KeyCode::PageDown, KeyModifiers::empty());
    app.frame();
    let scroll_after_pgdn2 = app.ws.active_session().scroll_row;
    assert!(scroll_after_pgdn2 > scroll_after_pgdn);

    app.press(KeyCode::Down, KeyModifiers::empty());
    app.frame();
    let scroll_before_switch = app.ws.active_session().scroll_row;
    assert_eq!(scroll_before_switch, scroll_after_pgdn2 + 1);
    assert_eq!(app.ws.active_session().cursor.line, 0);

    let read_edit_before = top_source_line(app.layout(), scroll_before_switch);
    app.press(KeyCode::Char('e'), KeyModifiers::CONTROL);
    app.frame();
    assert_eq!(app.ws.active_session().mode, Mode::Edit);
    let read_edit_after = top_source_line(app.layout(), app.ws.active_session().scroll_row);
    assert!(
        read_edit_after.abs_diff(read_edit_before) <= 1,
        "Read->Edit anchor jumped: {read_edit_before} -> {read_edit_after}"
    );
    assert!(
        app.ws
            .active_session()
            .cursor
            .line
            .abs_diff(read_edit_after)
            <= 1,
        "Read->Edit must align off-screen cursor to visible anchor"
    );

    let edit_source_before = read_edit_after;
    app.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    app.frame();
    assert_eq!(app.ws.active_session().mode, Mode::Source);
    let edit_source_after = top_source_line(app.layout(), app.ws.active_session().scroll_row);
    assert!(edit_source_after.abs_diff(edit_source_before) <= 1);

    app.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    app.frame();
    assert_eq!(app.ws.active_session().mode, Mode::Edit);
    let source_edit_after = top_source_line(app.layout(), app.ws.active_session().scroll_row);
    assert!(source_edit_after.abs_diff(edit_source_after) <= 1);

    app.press(KeyCode::Char('e'), KeyModifiers::CONTROL);
    app.frame();
    assert_eq!(app.ws.active_session().mode, Mode::Read);
    let edit_read_after = top_source_line(app.layout(), app.ws.active_session().scroll_row);
    assert!(edit_read_after.abs_diff(source_edit_after) <= 1);
}

#[test]
fn collapsed_mermaid_drawer_reopens_only_inside_block_and_enter_inserts_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("drawer.md");
    let md = "# Heading\n\nParagraph before.\n\n```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n\nParagraph after.\n";
    std::fs::write(&file, md).unwrap();

    let mut app = open_harness(&file, Some(Mode::Edit), 100, 21);
    app.ws.active_session_mut().set_cursor_1based(6, 1);

    app.frame();
    assert_eq!(app.layout().active_drawer, Some(DrawerId::Diagram(0)));

    app.press(KeyCode::Esc, KeyModifiers::empty());
    app.frame();
    assert_eq!(
        app.ws.active_session().collapsed_drawer,
        Some(DrawerId::Diagram(0))
    );
    assert_eq!(app.layout().active_drawer, None);
    let text_after_collapse = app.ws.active_session().text();

    app.press(KeyCode::Enter, KeyModifiers::empty());
    app.frame();
    assert_eq!(app.ws.active_session().collapsed_drawer, None);
    assert_eq!(app.layout().active_drawer, Some(DrawerId::Diagram(0)));
    assert_eq!(
        app.ws.active_session().text().as_ref(),
        text_after_collapse.as_ref()
    );

    app.press(KeyCode::Esc, KeyModifiers::empty());
    app.frame();
    assert_eq!(
        app.ws.active_session().collapsed_drawer,
        Some(DrawerId::Diagram(0))
    );
    let block_start = app.layout().diagrams[0].start_line;
    let block_end = app.layout().diagrams[0].end_line;

    while app.ws.active_session().cursor.line >= block_start {
        app.press(KeyCode::PageUp, KeyModifiers::empty());
        app.frame();
    }
    assert!(app.ws.active_session().cursor.line < block_start);
    assert!(!(block_start..=block_end).contains(&app.ws.active_session().cursor.line));

    let newlines_before = app.ws.active_session().text().matches('\n').count();
    app.press(KeyCode::Enter, KeyModifiers::empty());
    assert_eq!(
        app.ws.active_session().text().matches('\n').count(),
        newlines_before + 1
    );
    assert_eq!(app.ws.active_session().collapsed_drawer, None);
}
