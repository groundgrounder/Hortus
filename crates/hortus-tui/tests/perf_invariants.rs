mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::InMemoryApiSecretStore;
use hortus_document::DocumentKind;
use hortus_tui::doc::Mode;
use hortus_tui::doc::SourcePos;
use hortus_tui::doc::layout::{LayoutParams, build_visual_layout};
use hortus_tui::graphics::Rasterizer;
use hortus_tui::i18n::Lang;
use hortus_tui::render::{RenderOverlay, render_workspace_frame};
use hortus_tui::theme::CATPPUCCIN_MOCHA;
use hortus_tui::tty::{AssetKind, CellMetrics, ImageAssetKey, ImageRegistry, Proto, ProtoArg};
use hortus_tui::workspace::{
    CliOpenOptions, Keymap, LiveApiConnectionTester, Workspace, WorkspaceEnv,
};
use ratatui_core::backend::TestBackend;
use ratatui_core::terminal::Terminal;
use std::fs;
use std::sync::Arc;
use std::time::Instant;

fn open_file(path: &std::path::Path, mode: Mode, keymap: Keymap, proto: ProtoArg) -> Workspace {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    Workspace::open_with_cli_options(
        path,
        CliOpenOptions {
            mode: Some(mode),
            proto_arg: Some(proto),
            theme: None,
            lang: Some(Lang::En),
            keymap: Some(keymap),
        },
        env,
    )
    .unwrap()
}

fn build_large_doc(blocks: usize) -> String {
    let mut doc = String::new();
    for i in 0..blocks {
        doc.push_str(&format!(
            "# Heading {i}\n\nParagraph {i} alpha beta gamma delta $x_{i} + 1$.\n\n```rust\nlet val_{i} = {i};\n```\n\n```mermaid\nflowchart LR\n  A{i}[One] --> B{i}[Two]\n```\n\n$$\nz_{i} = \\sum_{{k=1}}^{{n}} k\n$$\n\n| ColA | ColB |\n| :--- | ---: |\n| row_{i} | {i} |\n\n"
        ));
    }
    doc
}

#[test]
fn large_document_reuses_cached_text_arc_and_executes_vim_keys_fast() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("large.md");
    let content = build_large_doc(100);
    assert!(content.lines().count() >= 1500);
    fs::write(&file, &content).unwrap();

    let mut h = WorkspaceHarness::new(
        open_file(&file, Mode::Edit, Keymap::Vim, ProtoArg::Ascii),
        120,
        36,
    );
    h.frame();

    let first = h.ws.active_session().text();
    let second = h.ws.active_session().text();
    assert!(
        Arc::ptr_eq(&first, &second),
        "repeated session.text() at same revision must return the exact cached Arc<str>"
    );

    let start = Instant::now();
    h.press(KeyCode::Char('G'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('g'), KeyModifiers::empty());
    h.press(KeyCode::Char('w'), KeyModifiers::empty());
    h.press(KeyCode::Char('b'), KeyModifiers::empty());
    h.ws.active_session_mut().set_cursor_1based(3, 1);
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    h.press(KeyCode::Char('d'), KeyModifiers::empty());
    let elapsed = start.elapsed();
    assert!(
        elapsed.as_secs() < 5,
        "1,500-line Vim sequence took unexpectedly long: {elapsed:?}"
    );
}

#[test]
fn undo_chain_shares_arc_str_and_skips_boundary_noops() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("undo_arc.md");
    fs::write(&file, "abc").unwrap();

    let mut ws = open_file(&file, Mode::Edit, Keymap::Default, ProtoArg::Ascii);
    let session = ws.active_session_mut();

    // Boundary no-ops at start/end allocate no undo entries and preserve cached Arc<str>.
    let initial_arc = session.text();
    session.set_cursor_1based(1, 1);
    session.backspace();
    assert_eq!(session.undo.undo_len(), 0);
    assert!(Arc::ptr_eq(&initial_arc, &session.text()));

    session.set_cursor_1based(1, 4);
    session.delete_forward();
    assert_eq!(session.undo.undo_len(), 0);
    assert!(Arc::ptr_eq(&initial_arc, &session.text()));

    // Sequential distinct edits share the exact same Arc<str> between after and next before.
    session.insert_text("1");
    session.insert_newline();
    session.insert_text("2");
    assert_eq!(session.undo.undo_len(), 3);
    for i in 0..2 {
        let (_, prev_after) = session.undo.undo_snapshot_pair(i).unwrap();
        let (next_before, _) = session.undo.undo_snapshot_pair(i + 1).unwrap();
        assert!(
            Arc::ptr_eq(&prev_after.text, &next_before.text),
            "adjacent undo entries {i} and {} must share Arc<str>",
            i + 1
        );
    }
}

#[test]
fn raster_cache_hits_all_80_inline_math_formulas_without_thrashing() {
    let mut doc = String::new();
    for i in 0..80 {
        doc.push_str(&format!("Formula {i}: $x_{{{i}}} + {i}$\n\n"));
    }

    let mut raster = Rasterizer::new();
    let mut reg = ImageRegistry::default();
    let first = build_visual_layout(LayoutParams {
        text: &doc,
        mode: Mode::Read,
        proto: Proto::Kitty,
        lang: Lang::En,
        cursor: SourcePos::default(),
        kind: DocumentKind::Markdown,
        syntax_lang: None,
        active_table_cell: None,
        pending_table_space: None,
        content_width: 80,
        collapsed_drawer: None,
        vim_drawer_opt_in: false,
        expanded_drawer: None,
        osc66_heading_scale: false,
        cell_metrics: CellMetrics::DEFAULT,
        image_registry: &mut reg,
        palette: &CATPPUCCIN_MOCHA,
        rasterizer: &mut raster,
        parsed: None,
    });
    let second = build_visual_layout(LayoutParams {
        text: &doc,
        mode: Mode::Read,
        proto: Proto::Kitty,
        lang: Lang::En,
        cursor: SourcePos::default(),
        kind: DocumentKind::Markdown,
        syntax_lang: None,
        active_table_cell: None,
        pending_table_space: None,
        content_width: 80,
        collapsed_drawer: None,
        vim_drawer_opt_in: false,
        expanded_drawer: None,
        osc66_heading_scale: false,
        cell_metrics: CellMetrics::DEFAULT,
        image_registry: &mut reg,
        palette: &CATPPUCCIN_MOCHA,
        rasterizer: &mut raster,
        parsed: None,
    });

    assert_eq!(first.placements.len(), 80);
    assert_eq!(second.placements.len(), 80);
    for (a, b) in first.placements.iter().zip(second.placements.iter()) {
        assert!(
            Arc::ptr_eq(&a.image, &b.image),
            "expected 100% cache hit for 80 inline math formulas without LRU thrashing"
        );
        assert_eq!(a.image_id, b.image_id);
    }
}

#[test]
fn diagram_viewer_assigns_new_image_key_when_zoom_changes_with_same_cell_dimensions() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("diag.md");
    let src = "flowchart LR\n  A[Start] --> B[End]";
    fs::write(&file, format!("```mermaid\n{src}\n```\n")).unwrap();

    let mut ws = open_file(&file, Mode::Read, Keymap::Default, ProtoArg::Kitty);
    ws.open_diagram_viewer(0, src.into());
    ws.diagram_viewer.zoom = 1.0;

    let mut raster = Rasterizer::new();
    let mut reg = ImageRegistry::default();
    let mut term = Terminal::new(TestBackend::new(100, 32)).unwrap();
    let dummy_layout = build_visual_layout(LayoutParams {
        text: src,
        mode: Mode::Read,
        proto: Proto::Kitty,
        lang: Lang::En,
        cursor: SourcePos::default(),
        kind: DocumentKind::Mermaid,
        syntax_lang: None,
        active_table_cell: None,
        pending_table_space: None,
        content_width: 80,
        collapsed_drawer: None,
        vim_drawer_opt_in: false,
        expanded_drawer: None,
        osc66_heading_scale: false,
        cell_metrics: CellMetrics::DEFAULT,
        image_registry: &mut reg,
        palette: &CATPPUCCIN_MOCHA,
        rasterizer: &mut raster,
        parsed: None,
    });

    let mut render_at_zoom = |zoom: f64| -> (u32, u32, u32) {
        ws.diagram_viewer.zoom = zoom;
        let mut ov = RenderOverlay::default();
        term.draw(|frame| {
            ov = render_workspace_frame(
                frame,
                &ws,
                &dummy_layout,
                &mut raster,
                &mut reg,
                CellMetrics::DEFAULT,
            );
        })
        .unwrap();
        let (_, _, _, _, img) = &ov.extra_images[0];
        (ov.visible_slices[0].image_id, img.width_px, img.height_px)
    };

    // Zoom changes inside the same cell width bucket keep identical canvas size yet distinct image_id.
    let (id1, w1, h1) = render_at_zoom(1.002);
    let (id2, w2, h2) = render_at_zoom(1.008);
    assert_eq!((w1, h1), (w2, h2), "expected unchanged target cell canvas");
    assert_ne!(
        id1, id2,
        "viewer zoom change must allocate a distinct image_id even when cell dimensions match"
    );

    // Direct ImageAssetKey equality also distinguishes logical_width_key.
    let k1 = ImageAssetKey::new(AssetKind::Diagram, src, 640, 320, 600, 1);
    let k2 = ImageAssetKey::new(AssetKind::Diagram, src, 640, 320, 620, 1);
    assert_ne!(k1, k2);
}
