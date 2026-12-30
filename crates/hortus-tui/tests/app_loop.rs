use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use hortus_tui::app::{build_frame_layout, handle_key};
use hortus_tui::i18n::Lang;
use hortus_tui::layout::VisualLayout;
use hortus_tui::protocol::Proto;
use hortus_tui::raster::Rasterizer;
use hortus_tui::render::{
    FileSwitcherState, RenderOverlay, UploadedImages, content_geometry, render_frame,
};
use hortus_tui::session::{DocSession, Mode, SourcePos};
use hortus_tui::theme::CATPPUCCIN_MOCHA;
use ratatui_core::backend::TestBackend;
use ratatui_core::layout::Rect;
use ratatui_core::terminal::Terminal;

struct AppLoop {
    session: DocSession,
    rasterizer: Rasterizer,
    switcher: FileSwitcherState,
    toast: Option<String>,
    proto: Proto,
    lang: Lang,
    cols: u16,
    rows: u16,
    terminal: Terminal<TestBackend>,
    uploaded: UploadedImages,
    last_layout: Option<VisualLayout>,
}

impl AppLoop {
    fn new(session: DocSession, cols: u16, rows: u16) -> Self {
        Self {
            session,
            rasterizer: Rasterizer::new(),
            switcher: FileSwitcherState::default(),
            toast: None,
            proto: Proto::Ascii,
            lang: Lang::Zh,
            cols,
            rows,
            terminal: Terminal::new(TestBackend::new(cols, rows)).unwrap(),
            uploaded: UploadedImages::default(),
            last_layout: None,
        }
    }

    fn frame(&mut self) {
        let area = Rect::new(0, 0, self.cols, self.rows);
        let (_, content_w, viewport_rows) = content_geometry(area);
        let layout = build_frame_layout(
            &mut self.session,
            self.proto,
            self.lang,
            &CATPPUCCIN_MOCHA,
            &mut self.rasterizer,
            content_w as usize,
            viewport_rows as usize,
        );
        let mut overlay = RenderOverlay::default();
        let session = &self.session;
        let switcher = &self.switcher;
        let toast = self.toast.as_deref();
        let proto = self.proto;
        let lang = self.lang;
        self.terminal
            .draw(|frame| {
                overlay = render_frame(
                    frame,
                    session,
                    &layout,
                    &CATPPUCCIN_MOCHA,
                    lang,
                    proto,
                    toast,
                    switcher,
                );
            })
            .unwrap();
        if proto == Proto::Kitty {
            let _stream = overlay.encode_protocol_stream(
                &layout,
                proto,
                &CATPPUCCIN_MOCHA,
                &mut self.uploaded,
            );
        }
        self.last_layout = Some(layout);
    }

    fn layout(&self) -> &VisualLayout {
        self.last_layout.as_ref().expect("frame before layout")
    }

    fn press(&mut self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        let area = Rect::new(0, 0, self.cols, self.rows);
        let (_, content_w, viewport_rows) = content_geometry(area);
        let layout = self.last_layout.take().expect("frame before press");
        let quit = handle_key(
            KeyEvent::new(code, modifiers),
            &mut self.session,
            &layout,
            &mut self.rasterizer,
            self.proto,
            self.lang,
            &CATPPUCCIN_MOCHA,
            content_w as usize,
            viewport_rows as usize,
            &mut self.switcher,
            &mut self.toast,
        );
        self.last_layout = Some(layout);
        quit
    }
}

fn top_source_line(layout: &VisualLayout, scroll: usize) -> usize {
    layout
        .rows
        .get(scroll)
        .and_then(|row| row.source_line)
        .expect("top visible row must map to a source line")
}

#[test]
fn read_mode_scroll_and_mode_switches_preserve_viewport_anchor() {
    let dir = tempfile::tempdir().unwrap();
    let body = (0..80)
        .map(|i| format!("Line {i:02} content"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(dir.path().join("alpha.md"), body).unwrap();

    let session = DocSession::open(dir.path(), None).unwrap();
    assert_eq!(session.mode, Mode::Read);
    assert_eq!(session.cursor, SourcePos::default());
    let mut app = AppLoop::new(session, 100, 21);

    app.frame();
    let layout = app.layout();
    assert_eq!(layout.total_rows(), 80);
    assert_eq!(app.session.scroll_row, 0);

    for expected in 1..=3 {
        app.press(KeyCode::Down, KeyModifiers::empty());
        app.frame();
        let layout = app.layout();
        assert_eq!(app.session.scroll_row, expected);
        assert_eq!(top_source_line(layout, expected), expected);
        assert_eq!(app.session.cursor.line, 0);
    }

    app.press(KeyCode::PageDown, KeyModifiers::empty());
    app.frame();
    let layout = app.layout();
    assert_eq!(app.session.scroll_row, 21);
    assert_eq!(top_source_line(layout, 21), 21);

    app.press(KeyCode::PageDown, KeyModifiers::empty());
    app.frame();
    let layout = app.layout();
    assert_eq!(app.session.scroll_row, 39);
    assert_eq!(top_source_line(layout, 39), 39);

    app.press(KeyCode::Down, KeyModifiers::empty());
    app.frame();
    let layout = app.layout();
    assert_eq!(app.session.scroll_row, 40);
    assert_eq!(top_source_line(layout, 40), 40);
    assert_eq!(app.session.cursor.line, 0);

    let read_edit_before = top_source_line(layout, app.session.scroll_row);
    app.press(KeyCode::Char('e'), KeyModifiers::CONTROL);
    app.frame();
    let layout = app.layout();
    assert_eq!(app.session.mode, Mode::Edit);
    let read_edit_after = top_source_line(layout, app.session.scroll_row);
    assert!(
        read_edit_after.abs_diff(read_edit_before) <= 1,
        "Read->Edit anchor jumped: {read_edit_before} -> {read_edit_after}"
    );
    assert!(
        app.session.cursor.line.abs_diff(read_edit_after) <= 1,
        "Read->Edit must align off-screen cursor to visible anchor: cursor={}, anchor={read_edit_after}",
        app.session.cursor.line
    );

    let edit_source_before = top_source_line(layout, app.session.scroll_row);
    app.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    app.frame();
    let layout = app.layout();
    assert_eq!(app.session.mode, Mode::Source);
    let edit_source_after = top_source_line(layout, app.session.scroll_row);
    assert!(
        edit_source_after.abs_diff(edit_source_before) <= 1,
        "Edit->Source anchor jumped: {edit_source_before} -> {edit_source_after}"
    );

    let source_edit_before = top_source_line(layout, app.session.scroll_row);
    app.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    app.frame();
    let layout = app.layout();
    assert_eq!(app.session.mode, Mode::Edit);
    let source_edit_after = top_source_line(layout, app.session.scroll_row);
    assert!(
        source_edit_after.abs_diff(source_edit_before) <= 1,
        "Source->Edit anchor jumped: {source_edit_before} -> {source_edit_after}"
    );

    let edit_read_before = top_source_line(layout, app.session.scroll_row);
    app.press(KeyCode::Char('e'), KeyModifiers::CONTROL);
    app.frame();
    let layout = app.layout();
    assert_eq!(app.session.mode, Mode::Read);
    let edit_read_after = top_source_line(layout, app.session.scroll_row);
    assert!(
        edit_read_after.abs_diff(edit_read_before) <= 1,
        "Edit->Read anchor jumped: {edit_read_before} -> {edit_read_after}"
    );
}

#[test]
fn collapsed_mermaid_drawer_reopens_only_inside_block_and_enter_inserts_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("drawer.md");
    let md = "# Heading\n\nParagraph before.\n\n```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n\nParagraph after.\n";
    std::fs::write(&file, md).unwrap();

    let mut session = DocSession::open(&file, Some(Mode::Edit)).unwrap();
    session.set_cursor_1based(6, 1); // source line `  A[Start] --> B[End]`
    let mut app = AppLoop::new(session, 100, 21);

    app.frame();
    let layout = app.layout();
    assert_eq!(layout.active_diagram_drawer, Some(0));

    app.press(KeyCode::Esc, KeyModifiers::empty());
    app.frame();
    let layout = app.layout();
    assert_eq!(app.session.diagram_drawer_collapsed, Some(0));
    assert_eq!(layout.active_diagram_drawer, None);
    let text_after_collapse = app.session.text();

    app.press(KeyCode::Enter, KeyModifiers::empty());
    app.frame();
    let layout = app.layout();
    assert_eq!(app.session.diagram_drawer_collapsed, None);
    assert_eq!(layout.active_diagram_drawer, Some(0));
    assert_eq!(app.session.text(), text_after_collapse);

    app.press(KeyCode::Esc, KeyModifiers::empty());
    app.frame();
    let layout = app.layout();
    assert_eq!(app.session.diagram_drawer_collapsed, Some(0));
    assert_eq!(layout.active_diagram_drawer, None);
    let block_start = layout.diagrams[0].start_line;
    let block_end = layout.diagrams[0].end_line;

    while app.session.cursor.line >= block_start {
        app.press(KeyCode::PageUp, KeyModifiers::empty());
        app.frame();
    }
    app.frame();
    assert!(app.session.cursor.line < block_start);
    assert!(
        !(block_start..=block_end).contains(&app.session.cursor.line),
        "cursor must be outside the collapsed block"
    );
    assert_eq!(app.session.diagram_drawer_collapsed, Some(0));

    let newlines_before = app.session.text().matches('\n').count();
    app.press(KeyCode::Enter, KeyModifiers::empty());
    let newlines_after = app.session.text().matches('\n').count();
    assert_eq!(newlines_after, newlines_before + 1);
    assert_eq!(app.session.diagram_drawer_collapsed, None);
    app.frame();
    let layout = app.layout();
    assert_eq!(layout.active_diagram_drawer, None);
}
