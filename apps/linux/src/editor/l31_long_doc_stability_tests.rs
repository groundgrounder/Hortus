// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 长文档编辑器真实 X11 指针、键盘和布局回归。

use super::l19a_xtest_helper::{GtkLogGuard, XTestClient, map_keyval_to_keycode};
use super::live_preview::tests::run_on_gtk_test_thread;
use super::live_preview_blocks::{
    BlockDebugSnapshot, EditBlockKind, LiveBlockSlot, LivePreviewBlocksController,
    PrepareEditBlocksRequest, PreparedEditBlocksPayload, accent_rgba_bits, prepare_edit_blocks_bg,
};
use super::live_preview_overlay::{
    CachedOverlayGeometry, cached_decoration_ys_for_test, draw_live_preview_overlay_cached,
    overlay_paint_layout_query_count, overlay_skipped_stale_count, reset_overlay_paint_probes,
    sample_live_preview_overlay_cache,
};
use crate::core::{CliOptions, Utf16Mapper};
use crate::platform::style::{
    DEFAULT_ACCENT_RGBA, apply_source_styles_diff_timed, create_edit_tag_table,
};
use crate::services::AppServices;
use crate::window::HortusWindow;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use hortus_ffi::WorkspaceCore;
use std::cell::{Cell, RefCell};
use std::fmt::Write;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub(super) const NOTE: &str = "long.md";
const DUPLICATE_CODE: &str = "```text\nA\n```\n\n";
const MID_PROSE: &str = "Middle prose target.";
static NEXT_TEST_APP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(super) fn long_document() -> String {
    let mut text = String::from(
        "---\ntitle: Long document\nstatus: current\ntags: [editor]\nauthor: Example\nlayout: test\nlang: en\nsection: notes\nversion: 1\nreviewed: true\ncategory: samples\n---\n\n# Long document\n\n",
    );
    text.push_str("```text\n");
    for _ in 0..28 {
        text.push_str("A line of code near the top\n");
    }
    text.push_str("```\n\n## Early blocks\n\n$$\n\\int_0^1 x^2 \\, dx\n$$\n\n```mermaid\nflowchart LR\n    A --> B\n```\n\n![Local image](sample.png)\n\n![[Other]]\n\n");
    for index in 0..680 {
        if index == 326 {
            text.push_str("### Middle section\n\nFirst long [link](https://example.test/");
            text.push_str(&"path/".repeat(125));
            text.push_str(").\n\naa | bb | cc\n--- | --- | ---\na\\|b | b<br>c | d\n\nSecond long [link](https://example.test/");
            text.push_str(&"path/".repeat(125));
            text.push_str(").\n\n");
            text.push_str(MID_PROSE);
            text.push_str("\n\n\nTall inline formula $\\frac{\\frac{a}{b}}{\\frac{c}{d}}$ in the middle.\n\n- [ ] ");
            text.push_str(&"A wrapped task with several visual lines. ".repeat(13));
            text.push_str("\n\n");
            text.push_str(DUPLICATE_CODE);
            text.push_str("Text after the first duplicate.\n\n");
            text.push_str(DUPLICATE_CODE);
            text.push_str("Text after the second duplicate.\n\n```text\n- [ ] literal code\n```\n\n| X | Y |\n| --- | --- |\n| m | n |\n\n");
        }
        writeln!(text, "Paragraph {index:03} for scrolling and anchoring.").unwrap();
    }
    text.push_str("\n| End | Value |\n| --- | --- |\n| last | tail |");
    text
}

pub(super) fn drain() {
    let ctx = glib::MainContext::default();
    while ctx.pending() {
        ctx.iteration(false);
    }
}

pub(super) fn wait_until(ms: u64, mut ready: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_millis(ms);
    loop {
        drain();
        if ready() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

pub(super) fn pump(ms: u64) {
    wait_until(ms, || false);
}

fn wait_blocks_settled(blocks: &LivePreviewBlocksController) {
    assert!(
        wait_until(8000, || !blocks.has_pending_preparation()
            && !blocks.has_pending_reposition()),
        "live preview blocks did not settle"
    );
}

fn line_with_prefix(buffer: &gtk4::TextBuffer, prefix: &str) -> i32 {
    let mut line = 0;
    loop {
        let Some(start) = buffer.iter_at_line(line) else {
            panic!("missing fixture line {prefix}");
        };
        let mut end = start;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        if buffer.text(&start, &end, true).starts_with(prefix) {
            return line;
        }
        line += 1;
    }
}

fn apply_markdown_source_styles(
    buffer: &gtk4::TextBuffer,
    filename: &str,
    content: &str,
) -> Vec<(usize, usize, u32)> {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    std::fs::create_dir(&vault).unwrap();
    std::fs::write(vault.join(filename), content).unwrap();
    let core = WorkspaceCore::in_directories(
        dir.path().join("config").to_str().unwrap().into(),
        dir.path().join("cache").to_str().unwrap().into(),
    )
    .unwrap();
    let root = vault.to_string_lossy().into_owned();
    let _handle = core.open_vault(root.clone()).unwrap();
    let session = core.open_document(root, filename.to_string()).unwrap();
    let styles = session.source_styles(u64::MAX, true).unwrap();
    let mapper = Utf16Mapper::new(content);
    let mut runs = Vec::new();
    let _ = apply_source_styles_diff_timed(buffer, &mapper, &styles.packed_runs, &mut runs);
    runs
}

fn decorated_overlay_document() -> String {
    let mut text = String::new();
    for index in 0..20 {
        writeln!(
            text,
            "Filler paragraph {index:02} with ordinary prose for scrolling."
        )
        .unwrap();
    }
    text.push_str("\n# Decorated heading\n\n");
    text.push_str("- bullet alpha\n- bullet beta\n- bullet gamma\n\n");
    text.push_str("- [ ] task alpha\n- [x] task beta\n\n");
    text.push_str("> quote alpha\n> quote beta\n\n");
    text.push_str("Prose with `inline_code_alpha` here.\n\n");
    text.push_str("Prose with `inline_code_beta` here.\n\n");
    for index in 0..20 {
        writeln!(text, "Trailing paragraph {index:02} with ordinary prose.").unwrap();
    }
    text
}

pub(super) struct Editor {
    _dir: tempfile::TempDir,
    _app: libadwaita::Application,
    pub(super) win: HortusWindow,
    pub(super) host: crate::platform::HortusEditHost,
    pub(super) scrolled: gtk4::ScrolledWindow,
    pub(super) view: gtk4::TextView,
    pub(super) buffer: gtk4::TextBuffer,
    pub(super) blocks: LivePreviewBlocksController,
    pub(super) path: &'static str,
}

impl Editor {
    pub(super) fn new(path: &'static str, text: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        std::fs::write(vault.join(path), text).unwrap();
        std::fs::write(vault.join("Other.md"), "# Embedded note\n\nLocal content.").unwrap();
        let png = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, 48, 32).unwrap();
        png.write_to_png(&mut std::fs::File::create(vault.join("sample.png")).unwrap())
            .unwrap();
        let core = WorkspaceCore::in_directories(
            dir.path().join("config").to_str().unwrap().into(),
            dir.path().join("cache").to_str().unwrap().into(),
        )
        .unwrap();
        let mut config = core.editable_config_full().unwrap();
        config.settings.default_view = hortus_config::ViewMode::Editing;
        let services = AppServices::init_for_test(core);
        services.config.apply_saved_full(&config);
        let app_number = NEXT_TEST_APP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let app = libadwaita::Application::builder()
            .application_id(format!("org.hortus.test.L31LongDoc.App{app_number}"))
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let win = HortusWindow::new_with_services(
            &app,
            CliOptions {
                width: Some(1100),
                height: Some(720),
                ..CliOptions::default()
            },
            Some(services),
        );
        win.present();
        win.inner.open_vault_path(vault);
        assert!(wait_until(4000, || win.inner.state.borrow().scan_complete));
        win.inner.open_note_at(path, None);
        assert!(wait_until(5000, || {
            win.inner
                .state
                .borrow()
                .tabs
                .get(path)
                .is_some_and(|tab| tab.source_loaded && tab.editing && tab.edit_view.is_mapped())
        }));
        let (host, scrolled, view, buffer, blocks) = {
            let state = win.inner.state.borrow();
            let tab = &state.tabs[path];
            (
                tab.edit_host.clone(),
                tab.edit_scrolled.clone(),
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.live_preview_blocks.clone(),
            )
        };
        scrolled.set_overlay_scrolling(false);
        pump(220);
        wait_blocks_settled(&blocks);
        let surface = win.inner.window.surface().expect("mapped X11 window");
        assert_eq!((surface.width(), surface.height()), (1100, 720));
        Self {
            _dir: dir,
            _app: app,
            win,
            host,
            scrolled,
            view,
            buffer,
            blocks,
            path,
        }
    }

    pub(super) fn source(&self) -> String {
        self.buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), true)
            .into()
    }

    pub(super) fn line(&self, prefix: &str) -> i32 {
        self.source()
            .lines()
            .position(|line| line.starts_with(prefix))
            .unwrap_or_else(|| panic!("missing fixture line {prefix}")) as i32
    }

    pub(super) fn cursor(&self) -> gtk4::TextIter {
        self.buffer.iter_at_mark(&self.buffer.get_insert())
    }

    pub(super) fn iter(&self, line: i32) -> gtk4::TextIter {
        self.buffer.iter_at_line(line).expect("fixture line")
    }

    fn point(&self, iter: &gtk4::TextIter) -> (i32, i32) {
        let rect = self.view.iter_location(iter);
        self.view.buffer_to_window_coords(
            gtk4::TextWindowType::Widget,
            rect.x() + 4,
            rect.y() + (rect.height() / 2).max(1),
        )
    }

    pub(super) fn screen_y(&self, iter: &gtk4::TextIter) -> i32 {
        let rect = self.view.iter_location(iter);
        self.view
            .buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, rect.y())
            .1
    }

    pub(super) fn scroll_to(&self, line: i32) {
        let preview = self.win.inner.state.borrow().tabs[self.path]
            .live_preview
            .clone();
        preview.viewport_anchor().cancel();
        let adj = self.scrolled.vadjustment();
        for _ in 0..4 {
            let rect = self.view.iter_location(&self.iter(line));
            adj.set_value(f64::from(rect.y() + self.view.top_margin()) - adj.page_size() * 0.5);
            pump(35);
            if (f64::from(self.screen_y(&self.iter(line))) - adj.page_size() * 0.5).abs() < 16.0 {
                break;
            }
        }
        wait_blocks_settled(&self.blocks);
    }

    pub(super) fn click_iter(&self, xtest: &mut XTestClient, iter: &gtk4::TextIter) -> Instant {
        let (x, y) = self.point(iter);
        assert!(
            (0..self.view.height()).contains(&y),
            "target outside viewport: {y}"
        );
        click(xtest, &self.view, x as f32, y as f32)
    }

    pub(super) fn snapshots(&self, kind: EditBlockKind) -> Vec<BlockDebugSnapshot> {
        self.blocks
            .debug_snapshots()
            .into_iter()
            .filter(|block| block.kind == kind)
            .collect()
    }

    fn code_view(&self, index: usize) -> gtk4::TextView {
        let line = self.snapshots(EditBlockKind::CodeBlock)[index].first_line as i32;
        self.scroll_to(line);
        let inner = self.blocks.code_editors()[index].card().text_view().clone();
        assert!(wait_until(800, || inner.is_mapped()
            && inner.width() > 0
            && inner.height() > 0));
        inner
    }

    pub(super) fn click_code(&self, xtest: &mut XTestClient, index: usize) -> gtk4::TextView {
        let inner = self.code_view(index);
        click(xtest, &inner, 12.0, 10.0);
        assert!(wait_until(1500, || self.blocks.is_code_editing() && inner.has_focus()));
        inner
    }

    pub(super) fn click_cell(
        &self,
        xtest: &mut XTestClient,
        table: usize,
        row: usize,
        column: usize,
    ) -> gtk4::TextView {
        let line = self.snapshots(EditBlockKind::Table)[table].first_line as i32;
        self.scroll_to(line);
        let card = self.blocks.table_cards()[table].clone();
        let cell = card.cell_frame(row, column).unwrap();
        assert!(wait_until(900, || cell.is_mapped()
            && cell.width() > 0
            && cell.height() > 0));
        click(xtest, &cell, 9.0, 9.0);
        assert!(wait_until(1500, || card.active_coords() == Some((row, column))));
        card.active_text_view().unwrap()
    }

    pub(super) fn payload(&self) -> PreparedEditBlocksPayload {
        let state = self.win.inner.state.borrow();
        let tab = &state.tabs[self.path];
        let services = state.services.as_ref().unwrap();
        prepare_edit_blocks_bg(&PrepareEditBlocksRequest {
            note_path: self.path.into(),
            vault_root: tab.vault_root.clone(),
            session: tab.session.as_ref().unwrap().clone(),
            core: services.core.clone(),
            handle: state.vault_handle(),
            diagram_engine: services.diagram_engine.clone(),
            math_service: services.math_service.clone(),
            content_width: 720.0,
            font_size: 15.0,
            dark: false,
            high_contrast: false,
            accent_rgba_bits: accent_rgba_bits(DEFAULT_ACCENT_RGBA),
        })
        .unwrap()
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.win.inner.window.set_visible(false);
        self.win.inner.teardown();
        self.win.inner.window.destroy();
        pump(35);
    }
}

pub(super) fn click(
    xtest: &mut XTestClient,
    widget: &impl IsA<gtk4::Widget>,
    x: f32,
    y: f32,
) -> Instant {
    let mut point = xtest.widget_point_to_root(widget, x, y);
    xtest.move_pointer(point.0, point.1);
    for _ in 0..16 {
        pump(20);
        let next = xtest.widget_point_to_root(widget, x, y);
        if next == point {
            break;
        }
        point = next;
        xtest.move_pointer(point.0, point.1);
    }
    xtest.button_press(1);
    pump(15);
    xtest.button_release(1);
    let released = Instant::now();
    drain();
    released
}

fn block_folded_at(editor: &Editor, kind: EditBlockKind, first_line: usize) -> bool {
    editor
        .blocks
        .debug_snapshots()
        .into_iter()
        .find(|snap| snap.kind == kind && snap.first_line == first_line)
        .map(|snap| snap.folded)
        .unwrap_or_else(|| panic!("missing {kind:?} block at line {first_line}"))
}

pub(super) fn block_slot_at(
    editor: &Editor,
    kind: EditBlockKind,
    first_line: usize,
) -> LiveBlockSlot {
    let snapshots = editor.blocks.debug_snapshots();
    let slots = editor.blocks.block_slots();
    assert_eq!(snapshots.len(), slots.len());
    snapshots
        .into_iter()
        .zip(slots)
        .find_map(|(snap, (slot_kind, slot))| {
            (snap.kind == kind && slot_kind == kind && snap.first_line == first_line)
                .then_some(slot)
        })
        .unwrap_or_else(|| panic!("missing {kind:?} slot at line {first_line}"))
}

fn slot_edge_point(slot: &LiveBlockSlot, spec: usize) -> (f32, f32, &'static str) {
    match spec {
        0 => (10.0, -3.0, "top-3px"),
        1 => (10.0, slot.height() as f32 + 3.0, "bottom+3px"),
        _ => (
            slot.width() as f32 + 6.0,
            slot.height() as f32 * 0.5,
            "right-gap-6px",
        ),
    }
}

pub(super) fn key(xtest: &mut XTestClient, key: gdk::Key) {
    xtest.press_key(key, |_| drain());
}

pub(super) fn gtk_test(name: &'static str, test: impl FnOnce(&mut XTestClient) + Send + 'static) {
    run_on_gtk_test_thread(name, move || {
        let guard = GtkLogGuard::install();
        let settings = gtk4::Settings::default().unwrap();
        let animations = settings.is_gtk_enable_animations();
        settings.set_gtk_enable_animations(false);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            test(&mut XTestClient::connect());
        }));
        settings.set_gtk_enable_animations(animations);
        guard.assert_zero_warnings(name);
        eprintln!("{name}: GTK Warning/Critical=0");
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    });
}

fn sample_click(editor: &Editor, xtest: &mut XTestClient, line: i32) -> ([i32; 4], i32) {
    let iter = editor.iter(line);
    let before = editor.screen_y(&iter);
    let start = editor.click_iter(xtest, &iter);
    let drift = [0, 32, 120, 400].map(|ms| {
        let remaining = Duration::from_millis(ms).saturating_sub(start.elapsed());
        pump(remaining.as_millis() as u64);
        editor.screen_y(&iter) - before
    });
    (drift, editor.cursor().line() - line)
}

#[test]
fn l31_long_doc_stability_01_mid_document_click_and_plain_control() {
    gtk_test("LD-01", |xtest| {
        {
            let text = (0..720).fold(String::new(), |mut text, index| {
                writeln!(text, "Plain control paragraph {index:03}.").unwrap();
                text
            });
            let editor = Editor::new("plain.txt", &text);
            editor.scroll_to(360);
            let (drift, error) = sample_click(&editor, xtest, 360);
            eprintln!(
                "LD-01 plain control: upper={:.0}, scroll={:.0}, Y samples={drift:?}, line error={error}",
                editor.scrolled.vadjustment().upper(),
                editor.scrolled.vadjustment().value()
            );
            assert_eq!(error, 0);
            assert_eq!(drift, [0; 4]);
        }
        let editor = Editor::new(NOTE, &long_document());
        assert!(editor.buffer.line_count() >= 680);
        let front_folded = editor.blocks.block_range_at_line(0, true).is_some();
        let first_link = editor.line("First long");
        let targets = [
            editor.line("Paragraph 328"),
            editor.line(MID_PROSE) + 1,
            editor.line("Tall inline formula"),
            editor.line(MID_PROSE),
        ];
        let mut observations = Vec::new();
        for line in targets {
            editor.buffer.place_cursor(&editor.iter(first_link));
            pump(60);
            editor.scroll_to(line);
            assert!(editor.scrolled.vadjustment().value() >= 2500.0);
            let (drift, error) = sample_click(&editor, xtest, line);
            eprintln!("LD-01 line {line}: Y samples={drift:?}, line error={error}");
            observations.push((drift, error));
            pump(80);
        }
        eprintln!("LD-01 initial frontmatter folded={front_folded}");
        assert!(front_folded, "initial frontmatter must stay folded");
        for (drift, error) in observations {
            assert_eq!(error, 0);
            assert!(
                drift
                    .iter()
                    .zip([2, 2, 1, 1])
                    .all(|(dy, limit)| dy.abs() <= limit)
            );
        }
    });
}

#[test]
fn l31_long_doc_stability_02_wrapped_checkbox_and_literal_source() {
    gtk_test("LD-02", |xtest| {
        let editor = Editor::new(NOTE, &long_document());
        let line = editor.line("- [ ] A wrapped");
        editor.scroll_to(line);
        let first = editor.iter(line);
        let (x, y) = editor.point(&first);
        click(xtest, &editor.view, (x + 7) as f32, y as f32);
        assert!(wait_until(1500, || editor
            .source()
            .contains("- [x] A wrapped")));
        pump(450);
        let third_visual = (0..2).fold(editor.iter(line), |mut iter, _| {
            assert!(editor.view.forward_display_line(&mut iter));
            iter
        });
        let (_, third_y) = editor.point(&third_visual);
        let (_, first_y) = editor.point(&editor.iter(line));
        assert!(third_y > first_y + 20);
        click(xtest, &editor.view, (x + 7) as f32, third_y as f32);
        pump(120);
        assert!(
            editor.source().contains("- [x] A wrapped"),
            "continuation click toggled task"
        );
        assert_eq!(editor.cursor().line(), line);
        assert_eq!(
            editor.screen_y(&editor.cursor()),
            editor.screen_y(&third_visual)
        );

        let variant = editor.source();
        let source = Editor::new(NOTE, &variant);
        let preview = source.win.inner.state.borrow().tabs[NOTE]
            .live_preview
            .clone();
        preview.set_enabled(false);
        pump(400);
        let literal = source.line("- [ ] literal");
        source.scroll_to(literal);
        let mut bracket = source.iter(literal);
        bracket.forward_chars(3);
        source.click_iter(xtest, &bracket);
        assert!(source.source().contains("- [ ] literal code"));
        drop(source);

        let literal = editor.line("- [ ] literal");
        let literal_index = editor
            .blocks
            .debug_snapshots()
            .iter()
            .position(|block| {
                block.kind == EditBlockKind::CodeBlock && block.last_line == literal as usize + 1
            })
            .unwrap();
        assert!(editor.blocks.enter_block_source_by_index(literal_index));
        editor.scroll_to(literal);
        let mut bracket = editor.iter(literal);
        bracket.forward_chars(3);
        editor.click_iter(xtest, &bracket);
        assert!(editor.source().contains("- [ ] literal code"));
    });
}

#[test]
fn l31_long_doc_stability_03_inline_exit_and_outside_click() {
    gtk_test("LD-03", |xtest| {
        let editor = Editor::new(NOTE, &long_document());
        let first_line = editor.source().lines().next().unwrap().to_owned();
        let code = editor.snapshots(EditBlockKind::CodeBlock)[1].clone();
        editor.buffer.place_cursor(&editor.buffer.start_iter());
        editor.click_code(xtest, 1);
        assert_eq!(editor.cursor().line(), 0);
        key(xtest, gdk::Key::b);
        let target = editor.line("Text after the first duplicate.");
        let before = editor.screen_y(&editor.iter(target));
        key(xtest, gdk::Key::Escape);
        let shift = map_keyval_to_keycode(gdk::Key::Shift_L);
        xtest.key_press(shift);
        for name in ["a", "f", "t", "e", "r", "minus", "e", "s", "c"] {
            key(xtest, gdk::Key::from_name(name).unwrap());
        }
        xtest.key_release(shift);
        pump(120);
        let distance = editor.cursor().line().abs_diff(code.last_line as i32);
        let after = editor.screen_y(&editor.iter(target));
        eprintln!(
            "LD-03 Esc: outer line={}, block end={}, drift={}",
            editor.cursor().line(),
            code.last_line,
            after - before
        );
        assert_eq!(editor.source().lines().next(), Some(first_line.as_str()));
        assert!(distance <= 2);
        assert!(editor.source().contains("AFTER_ESC"));
        assert!((after - before).abs() <= 2);

        editor.click_code(xtest, 2);
        key(xtest, gdk::Key::End);
        for _ in 0..4 {
            key(xtest, gdk::Key::Return);
        }
        let text = "Text after the second duplicate.";
        let line = editor.line(text);
        // Wait for the new card size to be allocated, still before its
        // 1200 ms text writeback. Target the next exposed prose glyph.
        pump(90);
        editor.click_iter(xtest, &editor.iter(line));
        pump(450);
        assert_eq!(editor.cursor().line(), editor.line(text));
        let blocks = editor.snapshots(EditBlockKind::CodeBlock);
        eprintln!(
            "LD-03 outside: outer={}, target={}, folded={}",
            editor.cursor().line(),
            editor.line(text),
            blocks[2].folded
        );
        assert!(blocks[2].folded);

        for kind in [EditBlockKind::CodeBlock, EditBlockKind::Table] {
            let selected = editor.snapshots(kind)[1].clone();
            editor.scroll_to(selected.first_line as i32);
            let (_, slot) = editor
                .blocks
                .block_slots()
                .into_iter()
                .filter(|(kind_at_slot, _)| *kind_at_slot == kind)
                .nth(1)
                .unwrap();
            for edge in [-3.0, slot.height() as f32 + 3.0] {
                click(xtest, &slot, 10.0, edge);
                pump(55);
                assert!(
                    editor.snapshots(kind)[1].folded,
                    "{kind:?} expanded on the card margin"
                );
            }
        }

        let last_table = editor.snapshots(EditBlockKind::Table).len() - 1;
        let cell = editor.click_cell(xtest, last_table, 1, 1);
        for edge in [gdk::Key::Return, gdk::Key::Down] {
            key(xtest, edge);
            assert!(editor.blocks.is_table_editing() && cell.has_focus());
        }
        key(xtest, gdk::Key::x);
        assert_eq!(editor.source().lines().next(), Some(first_line.as_str()));

        key(xtest, gdk::Key::Escape);
        assert!(!editor.blocks.is_table_editing());
        assert_eq!(editor.cursor().line(), editor.buffer.line_count() - 4);
        {
            let top = Editor::new(
                NOTE,
                &format!(
                    "| First | Cell |\n| --- | --- |\n| a | b |\n\n{}",
                    long_document()
                ),
            );
            let cell = top.click_cell(xtest, 0, 0, 0);
            key(xtest, gdk::Key::Up);
            assert!(top.blocks.is_table_editing() && cell.has_focus());
            key(xtest, gdk::Key::x);
            assert!(
                cell.buffer()
                    .text(&cell.buffer().start_iter(), &cell.buffer().end_iter(), true)
                    .contains('x')
            );
        }

        editor.win.inner.window.set_visible(false);
        pump(35);
        for target_kind in [EditBlockKind::Table, EditBlockKind::CodeBlock] {
            for edge_spec in [0usize, 1usize, 2usize] {
                let matrix = Editor::new(NOTE, &long_document());
                let active_code_first = matrix.snapshots(EditBlockKind::CodeBlock)[1].first_line;
                let target_first = matrix.snapshots(target_kind)[1].first_line;
                let _inner = matrix.click_code(xtest, 1);
                assert!(matrix.blocks.is_code_editing());
                matrix.scroll_to(target_first as i32);
                let slot = block_slot_at(&matrix, target_kind, target_first);
                assert!(wait_until(1500, || slot.is_mapped()
                    && slot.width() > 0
                    && slot.height() > 0));
                let (click_x, click_y, edge_label) = slot_edge_point(&slot, edge_spec);
                click(xtest, &slot, click_x, click_y);
                assert!(
                    wait_until(700, || !matrix.blocks.is_code_editing()
                        && !matrix.blocks.has_pending_reposition()),
                    "active code did not exit on {target_kind:?} {edge_label}"
                );
                pump(60);
                assert!(
                    block_folded_at(&matrix, EditBlockKind::CodeBlock, active_code_first),
                    "active code block expanded after {target_kind:?} {edge_label}"
                );
                assert!(
                    block_folded_at(&matrix, target_kind, target_first),
                    "{target_kind:?} expanded after {edge_label}"
                );
                let cursor_line = matrix.cursor().line() as usize;
                assert!(
                    matrix
                        .blocks
                        .block_range_at_line(cursor_line, false)
                        .is_none(),
                    "cursor landed inside block at line {cursor_line} \
                     (active {active_code_first}, target {target_first}, {edge_label})"
                );
                eprintln!(
                    "LD-03 active code edge {target_kind:?} {edge_label}: cursor={cursor_line}"
                );
                let before = matrix.source();
                key(xtest, gdk::Key::x);
                assert!(
                    wait_until(1500, || matrix.source() != before),
                    "typed char did not reach outer prose"
                );
                let after = matrix.source();
                assert_eq!(after.chars().count(), before.chars().count() + 1);
                assert!(
                    after
                        .lines()
                        .nth(cursor_line)
                        .is_some_and(|line| line.contains('x')),
                    "typed char missing on outer line {cursor_line}"
                );
                pump(70);
                assert!(block_folded_at(
                    &matrix,
                    EditBlockKind::CodeBlock,
                    active_code_first
                ));
                assert!(block_folded_at(&matrix, target_kind, target_first));
            }
        }
        for (target_kind, target_index) in [
            (EditBlockKind::CodeBlock, 2usize),
            (EditBlockKind::Table, 0usize),
        ] {
            for edge_spec in [0usize, 1usize, 2usize] {
                let matrix = Editor::new(NOTE, &long_document());
                let active_table_first = matrix.snapshots(EditBlockKind::Table)[0].first_line;
                let target_first = matrix.snapshots(target_kind)[target_index].first_line;
                let _cell = matrix.click_cell(xtest, 0, 0, 0);
                assert!(matrix.blocks.is_table_editing());
                matrix.scroll_to(target_first as i32);
                let slot = block_slot_at(&matrix, target_kind, target_first);
                assert!(wait_until(1500, || slot.is_mapped()
                    && slot.width() > 0
                    && slot.height() > 0));
                let (click_x, click_y, edge_label) = slot_edge_point(&slot, edge_spec);
                click(xtest, &slot, click_x, click_y);
                assert!(
                    wait_until(700, || !matrix.blocks.is_table_editing()
                        && !matrix.blocks.has_pending_reposition()),
                    "active table did not exit on {target_kind:?} {edge_label}"
                );
                pump(60);
                assert!(
                    block_folded_at(&matrix, EditBlockKind::Table, active_table_first),
                    "active table block expanded after {target_kind:?} {edge_label}"
                );
                assert!(
                    block_folded_at(&matrix, target_kind, target_first),
                    "{target_kind:?} expanded after {edge_label}"
                );
                let cursor_line = matrix.cursor().line() as usize;
                assert!(
                    matrix
                        .blocks
                        .block_range_at_line(cursor_line, false)
                        .is_none(),
                    "cursor landed inside block at line {cursor_line} \
                     (active {active_table_first}, target {target_first}, {edge_label})"
                );
                eprintln!(
                    "LD-03 active table edge {target_kind:?} {edge_label}: cursor={cursor_line}"
                );
                let before = matrix.source();
                key(xtest, gdk::Key::x);
                assert!(
                    wait_until(1500, || matrix.source() != before),
                    "typed char did not reach outer prose"
                );
                let after = matrix.source();
                assert_eq!(after.chars().count(), before.chars().count() + 1);
                assert!(
                    after
                        .lines()
                        .nth(cursor_line)
                        .is_some_and(|line| line.contains('x')),
                    "typed char missing on outer line {cursor_line}"
                );
                pump(70);
                assert!(block_folded_at(
                    &matrix,
                    EditBlockKind::Table,
                    active_table_first
                ));
                assert!(block_folded_at(&matrix, target_kind, target_first));
            }
        }
    });
}

#[test]
fn l31_long_doc_stability_04_duplicate_code_keeps_its_own_source() {
    gtk_test("LD-04", |xtest| {
        let editor = Editor::new(NOTE, &long_document());
        editor.click_code(xtest, 1);
        xtest.press_ctrl_key(gdk::Key::a, |_| drain());
        key(xtest, gdk::Key::b);
        key(xtest, gdk::Key::Escape);
        assert!(editor.source().contains("```text\nb\n```"));
        pump(550);
        let second = editor.click_code(xtest, 2);
        let buffer = second.buffer();
        assert_eq!(
            buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
            "A"
        );
        key(xtest, gdk::Key::End);
        key(xtest, gdk::Key::x);
        key(xtest, gdk::Key::Escape);
        let text = editor.source();
        assert!(text.contains("```text\nb\n```\n\nText after the first duplicate."));
        assert!(text.contains("```text\nAx\n```\n\nText after the second duplicate."));
    });
}

#[test]
fn l31_long_doc_stability_05_stale_overlay_and_local_height_swap() {
    gtk_test("LD-05", |xtest| {
        let editor = Editor::new(NOTE, &long_document());
        let host_parent = editor
            .host
            .parent()
            .unwrap()
            .downcast::<gtk4::Overlay>()
            .unwrap();
        editor.win.inner.window.set_visible(false);
        host_parent.set_child(gtk4::Widget::NONE);
        let layout_window = gtk4::Window::builder()
            .default_width(1100)
            .default_height(720)
            .child(&editor.host)
            .build();
        layout_window.present();
        pump(120);
        let upper_link = editor.line("First long");
        let lower_link = editor.line("Second long");
        editor.scroll_to(upper_link);
        editor.click_iter(xtest, &editor.iter(upper_link));
        pump(175);
        let table = editor.snapshots(EditBlockKind::Table)[0].clone();
        let table_start = editor.iter(table.first_line as i32);
        let (table_y, _) = editor.view.line_yrange(&table_start);
        let gap = table.pos.unwrap().1 - table_y;
        editor.scroll_to(lower_link);
        editor.click_iter(xtest, &editor.iter(lower_link));
        pump(160);
        let (new_y, _) = editor.view.line_yrange(&table_start);
        let new_gap = editor.snapshots(EditBlockKind::Table)[0].pos.unwrap().1 - new_y;

        layout_window.destroy();
        pump(35);

        let area = gtk4::DrawingArea::new();
        let horizontal = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        let table = create_edit_tag_table();
        let buffer = gtk4::TextBuffer::new(Some(&table));
        let document = decorated_overlay_document();
        buffer.set_text(&document);
        let view = gtk4::TextView::builder()
            .buffer(&buffer)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .left_margin(24)
            .right_margin(24)
            .build();
        let runs = apply_markdown_source_styles(&buffer, "overlay-decorations.md", &document);
        let scrolled = gtk4::ScrolledWindow::builder()
            .child(&view)
            .hexpand(true)
            .build();
        horizontal.append(&scrolled);
        horizontal.append(&area);
        let window = gtk4::Window::builder()
            .default_width(1100)
            .default_height(720)
            .child(&horizontal)
            .build();
        window.present();
        pump(120);

        let adj = scrolled.vadjustment();
        let heading_line = line_with_prefix(&buffer, "# Decorated heading");
        let (heading_y, _) = view.line_yrange(&buffer.iter_at_line(heading_line).unwrap());
        adj.set_value(f64::from(heading_y - 30).max(0.0));
        pump(80);

        let cache = Rc::new(RefCell::new(CachedOverlayGeometry::default()));
        let runs = Rc::new(RefCell::new(runs));
        sample_live_preview_overlay_cache(
            &mut cache.borrow_mut(),
            &view,
            &buffer,
            &runs.borrow(),
            &[],
            None,
            None,
            &[],
            None,
        );
        let initial_upper = adj.upper();
        {
            let cache_ref = cache.borrow();
            assert!(cache_ref.valid);
            assert!(
                (cache_ref.layout_key.vadj_upper_px as f64 - initial_upper).abs() <= 1.0,
                "initial cache must record current upper={initial_upper}, got {}",
                cache_ref.layout_key.vadj_upper_px
            );
        }

        let pending = Rc::new(RefCell::new(false));
        let armed = Rc::new(Cell::new(false));
        let changed_id = {
            let pending_signal = pending.clone();
            let armed_signal = armed.clone();
            let view_signal = view.clone();
            let buffer_signal = buffer.clone();
            let cache_signal = cache.clone();
            let runs_signal = runs.clone();
            adj.connect_changed(move |_| {
                if *pending_signal.borrow() {
                    return;
                }
                *pending_signal.borrow_mut() = true;
                let pending_idle = pending_signal.clone();
                let armed_idle = armed_signal.clone();
                let view_idle = view_signal.clone();
                let buffer_idle = buffer_signal.clone();
                let cache_idle = cache_signal.clone();
                let runs_idle = runs_signal.clone();
                glib::idle_add_local_once(move || {
                    *pending_idle.borrow_mut() = false;
                    if !armed_idle.get() {
                        return;
                    }
                    let mut cache_guard = cache_idle.borrow_mut();
                    let runs_guard = runs_idle.borrow();
                    sample_live_preview_overlay_cache(
                        &mut cache_guard,
                        &view_idle,
                        &buffer_idle,
                        &runs_guard,
                        &[],
                        None,
                        None,
                        &[],
                        None,
                    );
                });
            })
        };

        let mut inserted = String::new();
        for index in 0..14 {
            writeln!(
                inserted,
                "Inserted above-decorations line {index:02} for real height growth."
            )
            .unwrap();
        }
        let delta_chars = inserted.chars().count();
        let mut insert_pos = buffer.start_iter();
        buffer.insert(&mut insert_pos, &inserted);
        for (start_off, end_off, _) in runs.borrow_mut().iter_mut() {
            *start_off += delta_chars;
            *end_off += delta_chars;
        }
        assert!(
            wait_until(600, || adj.upper() - initial_upper >= 180.0),
            "real content growth must raise vadj.upper by >=180px, got {}",
            adj.upper() - initial_upper
        );
        let grown_upper = adj.upper();
        let upper_growth = grown_upper - initial_upper;
        eprintln!("LD-05 upper growth={upper_growth:.1} (initial={initial_upper:.1})");
        let grown_heading = line_with_prefix(&buffer, "# Decorated heading");
        let (grown_heading_y, _) = view.line_yrange(&buffer.iter_at_line(grown_heading).unwrap());
        adj.set_value(f64::from(grown_heading_y - 30).max(0.0));
        pump(40);

        reset_overlay_paint_probes();
        let surface =
            gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, 1100, 720).unwrap();
        let cr = gtk4::cairo::Context::new(&surface).unwrap();
        let drew_stale =
            draw_live_preview_overlay_cached(&area, &cr, 1100, 720, &view, &cache.borrow(), 0);
        let skipped = overlay_skipped_stale_count();
        assert!(
            !drew_stale && skipped >= 1,
            "upper change must reject stale overlay cache (drew={drew_stale}, skipped={skipped})"
        );
        armed.set(true);
        adj.emit_by_name::<()>("changed", &[]);
        assert!(
            wait_until(600, || {
                let cache_ref = cache.borrow();
                cache_ref.valid
                    && (adj.upper() - f64::from(cache_ref.layout_key.vadj_upper_px)).abs() <= 1.0
            }),
            "vadj::changed resample did not converge (upper={}, cache_upper={})",
            adj.upper(),
            cache.borrow().layout_key.vadj_upper_px
        );

        reset_overlay_paint_probes();
        let drew_valid =
            draw_live_preview_overlay_cached(&area, &cr, 1100, 720, &view, &cache.borrow(), 0);
        assert!(
            drew_valid,
            "resampled overlay cache must draw at current geometry"
        );
        assert_eq!(overlay_paint_layout_query_count(), 0);

        let ys = cached_decoration_ys_for_test(&cache.borrow());
        let line_y = |prefix: &str| -> f64 {
            let line = line_with_prefix(&buffer, prefix);
            let iter = buffer.iter_at_line(line).unwrap();
            f64::from(view.line_yrange(&iter).0)
        };
        let inline_code_y = |prefix: &str| -> f64 {
            let line = line_with_prefix(&buffer, prefix);
            let line_iter = buffer.iter_at_line(line).unwrap();
            let mut line_end = line_iter;
            if !line_end.ends_line() {
                line_end.forward_to_line_end();
            }
            let line_text = buffer.text(&line_iter, &line_end, true);
            let token_byte = line_text
                .find("inline_code")
                .expect("inline code token on line");
            let token_char = line_text[..token_byte].chars().count() as i32;
            let token_iter = buffer.iter_at_offset(line_iter.offset() + token_char);
            let loc = view.iter_location(&token_iter);
            let (cursor, _) = view.cursor_locations(Some(&token_iter));
            let line_top = view.line_yrange(&line_iter).0;
            eprintln!(
                "LD-05 inline anchor {prefix}: iter_location.y={}, cursor.y={}, line_yrange.y={}",
                loc.y(),
                cursor.y(),
                line_top
            );
            f64::from(loc.y())
        };
        let assert_ys = |label: &str, actual: &[i32], expected: &[f64]| {
            assert_eq!(
                actual.len(),
                expected.len(),
                "{label}: cached={actual:?}, expected_lines={expected:?}"
            );
            for (index, (actual_y, expected_y)) in actual.iter().zip(expected).enumerate() {
                let error = (f64::from(*actual_y) - *expected_y).abs();
                eprintln!(
                    "LD-05 {label}[{index}]: cache_y={actual_y}, line_y={expected_y:.1}, error={error:.2}"
                );
                assert!(
                    error <= 1.5,
                    "{label}[{index}] vertical error {error:.2}px > 1.5px \
                     (cache={actual_y}, line={expected_y:.1})"
                );
            }
        };
        assert_ys("h1_rules", &ys.h1_rules, &[line_y("# Decorated heading")]);
        assert_ys(
            "bullets",
            &ys.bullets,
            &[
                line_y("- bullet alpha"),
                line_y("- bullet beta"),
                line_y("- bullet gamma"),
            ],
        );
        assert_ys(
            "task_boxes",
            &ys.task_boxes,
            &[line_y("- [ ] task alpha"), line_y("- [x] task beta")],
        );
        assert_ys(
            "quotes",
            &ys.quotes,
            &[line_y("> quote alpha"), line_y("> quote beta")],
        );
        assert_ys(
            "inline_code_pills",
            &ys.inline_code_pills,
            &[
                inline_code_y("Prose with `inline_code_alpha`"),
                inline_code_y("Prose with `inline_code_beta`"),
            ],
        );

        adj.disconnect(changed_id);
        window.destroy();
        pump(40);
        eprintln!(
            "LD-05 card gap before={gap}, after={new_gap}, upper growth={upper_growth:.1}, skipped stale={skipped}"
        );
        assert!(
            (f64::from(new_gap - gap)).abs() <= 1.5,
            "equal-height link swap card gap drift >1.5px (before={gap}, after={new_gap})"
        );
    });
}

#[test]
fn l31_long_doc_stability_06_ime_revision_and_outer_undo() {
    gtk_test("LD-06", |xtest| {
        let editor = Editor::new(NOTE, &long_document());
        let line = editor.line(MID_PROSE);
        editor.scroll_to(line);
        editor.click_iter(xtest, &editor.iter(line));
        let old_payload = editor.payload();
        editor.view.emit_by_name::<()>("preedit-changed", &[&"中"]);
        pump(35);
        editor.blocks.apply_prepared_blocks(old_payload);
        editor.buffer.insert_at_cursor("中文\n");
        let current_line = editor.cursor().line();
        pump(52);
        let before = editor.screen_y(&editor.cursor());
        pump(223);
        eprintln!(
            "LD-06 preedit Y before={before}, after restyle={}",
            editor.screen_y(&editor.cursor())
        );
        editor.view.emit_by_name::<()>("preedit-changed", &[&""]);
        pump(60);
        let new_start = editor.line("Text after the first duplicate.") as usize - 4;
        assert_eq!(
            editor.snapshots(EditBlockKind::CodeBlock)[1].first_line,
            new_start
        );
        assert_eq!(editor.cursor().line(), current_line);
        let lines = editor.win.inner.state.borrow().tabs[NOTE]
            .live_preview
            .last_preedit_dirty_line_count();
        eprintln!("LD-06 dirty lines={lines}");
        assert!((1..=16).contains(&lines));
        pump(425);
        let after = editor.screen_y(&editor.cursor());
        eprintln!("LD-06 settled Y={after}");
        assert!((after - before).abs() <= 2);
        assert!(editor.buffer.can_undo());

        for next in [gdk::Key::x, gdk::Key::y, gdk::Key::z] {
            key(xtest, next);
            let key_y = editor.screen_y(&editor.cursor());
            pump(280);
            assert!((editor.screen_y(&editor.cursor()) - key_y).abs() <= 2);
            pump(145);
            assert!((editor.screen_y(&editor.cursor()) - key_y).abs() <= 2);
        }
        let before = editor.source();
        let inner = editor.click_code(xtest, 1);
        assert!(
            editor.source() == before,
            "activating code changed outer text"
        );
        inner.emit_by_name::<()>("preedit-changed", &[&"字"]);
        assert!(editor.blocks.is_inline_preedit_active());
        xtest.press_ctrl_key(gdk::Key::z, |_| drain());
        pump(65);
        assert!(
            editor.source() == before,
            "inner preedit undid outer text (active={}, focus={})",
            editor.blocks.is_inline_preedit_active(),
            inner.has_focus()
        );
        inner.emit_by_name::<()>("preedit-changed", &[&""]);
        key(xtest, gdk::Key::Escape);

        let cell = editor.click_cell(xtest, 0, 0, 0);
        cell.emit_by_name::<()>("preedit-changed", &[&"字"]);
        xtest.press_ctrl_key(gdk::Key::z, |_| drain());
        pump(65);
        assert!(editor.source() == before, "table preedit undid outer text");
        cell.emit_by_name::<()>("preedit-changed", &[&""]);
    });
}

#[test]
fn l31_long_doc_stability_07_slot_height_and_borderless_table_selection() {
    gtk_test("LD-07", |xtest| {
        let editor = Editor::new(NOTE, &long_document());
        assert!(editor.scrolled.width() <= editor.host.width());
        assert!(editor.scrolled.height() <= editor.host.height());
        editor.win.inner.window.set_default_size(1100, 410);
        pump(220);
        assert!(editor.scrolled.width() <= editor.host.width());
        assert!(editor.scrolled.height() <= editor.host.height());

        let tall = editor.snapshots(EditBlockKind::CodeBlock)[0].clone();
        let (_, slot) = editor
            .blocks
            .block_slots()
            .into_iter()
            .find(|(kind, _)| *kind == EditBlockKind::CodeBlock)
            .unwrap();
        let clip = (editor.host.height() - 8).max(1);
        assert!(tall.size.1 > clip);
        assert_eq!(slot.height(), clip);
        let block_top = tall.pos.unwrap().1;
        let adjustment = editor.scrolled.vadjustment();
        adjustment.set_value(f64::from(block_top + tall.size.1));
        pump(90);
        let last_slice = editor.snapshots(EditBlockKind::CodeBlock)[0].pos.unwrap().1;
        assert_eq!(last_slice + slot.height(), block_top + tall.size.1);
        eprintln!(
            "LD-07 tall card: full={}, viewport slice={clip}, last bottom={}",
            tall.size.1,
            last_slice + clip
        );

        let last_prose = editor.iter(editor.line("Paragraph 679"));
        editor.buffer.place_cursor(&last_prose);
        editor
            .view
            .scroll_mark_onscreen(&editor.buffer.get_insert());
        pump(100);
        let caret = editor.view.iter_location(&editor.cursor());
        let y = editor.screen_y(&editor.cursor());
        assert!(y >= 0 && y + caret.height() <= editor.scrolled.height());

        let inner = editor.click_cell(xtest, 0, 0, 0);
        let cell = inner.buffer();
        cell.select_range(&cell.end_iter(), &cell.start_iter());
        editor.win.inner.toggle_source_mode();
        pump(120);
        let selected = editor
            .buffer
            .selection_bounds()
            .map(|(start, end)| editor.buffer.text(&start, &end, true));
        let forward = editor.cursor().offset()
            > editor
                .buffer
                .iter_at_mark(&editor.buffer.selection_bound())
                .offset();

        let escaped = Editor::new(NOTE, &long_document());
        let inner = escaped.click_cell(xtest, 0, 1, 0);
        let cell = inner.buffer();
        cell.select_range(&cell.start_iter(), &cell.end_iter());
        escaped.win.inner.toggle_source_mode();
        pump(180);
        let (start, end) = escaped
            .buffer
            .selection_bounds()
            .expect("escaped cell selection");
        assert_eq!(escaped.buffer.text(&start, &end, true), "a\\|b");
        assert_eq!(escaped.cursor(), start);

        let child = gtk4::DrawingArea::new();
        child.set_content_height(80);
        let slot = LiveBlockSlot::new(320, &child);
        slot.set_viewport_bounds(320, 320, 200);
        let window = gtk4::Window::builder().child(&slot).build();
        window.present();
        pump(70);
        let changed = Rc::new(Cell::new(0));
        let changes = changed.clone();
        slot.set_on_height_changed(Some(Rc::new(move || changes.set(changes.get() + 1))));
        child.set_content_height(140);
        assert_eq!(slot.measure_full_height(320), 140);
        assert_eq!(slot.measure(gtk4::Orientation::Vertical, 320).1, 140);
        slot.allocate(320, 140, -1, None);
        let notifications = changed.get();
        window.destroy();
        pump(40);
        eprintln!(
            "LD-07 selection={selected:?}, forward={forward}, height notifications={notifications}"
        );
        assert_eq!(selected.as_deref(), Some("aa"));
        assert!(forward);
        assert_eq!(notifications, 1);
    });
}
