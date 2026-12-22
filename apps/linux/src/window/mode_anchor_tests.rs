// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 阅读↔编辑双向零跳变保锚专项 GTK4 回归测试。

use super::*;
use crate::editor::live_preview::{LivePreviewController, tests::run_on_gtk_test_thread};
use crate::editor::live_preview_blocks::{
    LivePreviewBlocksController, PrepareEditBlocksRequest, accent_rgba_bits, prepare_edit_blocks_bg,
};
use crate::platform::style::{
    ThemeContext, apply_source_styles_diff_timed, create_tag_table_for_mode, install_css,
};
use crate::platform::{HortusEditHost, READING_COLUMN_MAX_WIDTH, typography};
use crate::reading::{
    PrepareReadingRequest, ReadingEnv, build_reading_surface, prepare_reading_note_bg,
};
use crate::render::embed::EmbedCallbacks;
use crate::render::math::MathRenderService;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use hortus_ffi::{DiagramEngine, WorkspaceCore};
use std::sync::Arc;

fn wait_reading_ready(read_scrolled: &gtk4::ScrolledWindow, surface: &ReadingSurfaceHandle) {
    assert!(
        pump_until(3000, || {
            let vadj = read_scrolled.vadjustment();
            read_scrolled.is_mapped()
                && read_scrolled.width() > 0
                && surface.content_box.height() > 0
                && vadj.page_size() > 0.0
                && vadj.upper() > vadj.page_size()
        }),
        "reading view should finish mapping and scrollable layout"
    );
}

fn wait_edit_ready(edit_view: &gtk4::TextView, edit_scrolled: &gtk4::ScrolledWindow) {
    assert!(
        pump_until(3000, || {
            let vadj = edit_scrolled.vadjustment();
            edit_view.is_mapped()
                && edit_view.width() > 0
                && vadj.page_size() > 0.0
                && vadj.upper() > vadj.page_size()
        }),
        "edit view should finish mapping and scrollable layout"
    );
}

fn build_long_multiblock_doc() -> String {
    let mut s = String::from(
        "---\ntitle: Mode Anchor Test\ntags: [linux, gtk4]\nstatus: active\n---\n\n# Mode Switch Anchor Document\n\n",
    );
    for i in 1..=6 {
        s.push_str(&format!(
            "## Section {i}\n\nParagraph {i}A verifies steady viewport anchoring across long mixed documents with inline math $a_{i}^2 + b_{i}^2 = c_{i}^2$ and emphasis.\n\nParagraph {i}B adds vertical span so mid-document and near-bottom scroll offsets exercise realistic viewport coordinates.\n\n"
        ));
        if i == 2 {
            s.push_str("```rust\npub fn anchor_sample(x: i32) -> i32 {\n    let y = x * 2;\n    y + 1\n}\n```\n\n");
        } else if i == 3 {
            s.push_str("| Key | Description | Value |\n| --- | --- | ---: |\n| A | Alpha row | 10 |\n| B | Beta row | 20 |\n| C | Gamma row | 30 |\n\n");
        } else if i == 4 {
            s.push_str("$$\n\\int_0^1 x^2 \\, dx = \\frac{1}{3}\n$$\n\n");
        } else if i == 5 {
            s.push_str("![[OtherNote]]\n\n");
        }
    }
    s.push_str("Tail anchor line.\n");
    s
}

#[test]
fn mode_anchor_01_bidirectional_zero_jump_and_manual_scroll_release() {
    run_on_gtk_test_thread(
        "mode_anchor_01_bidirectional_zero_jump_and_manual_scroll_release",
        || {
            install_css();
            let md = build_long_multiblock_doc();
            let tmp = tempfile::tempdir().unwrap();
            let vault_dir = tmp.path().join("vault");
            std::fs::create_dir_all(&vault_dir).unwrap();
            std::fs::write(vault_dir.join("long.md"), &md).unwrap();
            std::fs::write(
                vault_dir.join("OtherNote.md"),
                "# Other\n\nEmbedded body.\n",
            )
            .unwrap();

            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let vault_root = vault_dir.to_string_lossy().into_owned();
            let handle = core.open_vault(vault_root.clone()).unwrap();
            handle.update_search_index(vec!["long.md".into(), "OtherNote.md".into()], vec![]);
            let session = core
                .open_document(vault_root.clone(), "long.md".into())
                .unwrap();
            let diagram_engine = DiagramEngine::new().unwrap();
            let math_service = Arc::new(MathRenderService::new());

            let col_w = f64::from(READING_COLUMN_MAX_WIDTH);
            let prepared = prepare_reading_note_bg(&PrepareReadingRequest {
                note_path: "long.md".into(),
                vault_root: vault_root.clone(),
                session: Arc::clone(&session),
                core: Arc::clone(&core),
                handle: Some(Arc::clone(&handle)),
                diagram_engine: Arc::clone(&diagram_engine),
                math_service: Arc::clone(&math_service),
                content_width: col_w,
                font_size: 15.0,
                dark: false,
                main_thread: std::thread::current().id(),
            })
            .unwrap();

            let read_scrolled = gtk4::ScrolledWindow::builder()
                .vscrollbar_policy(gtk4::PolicyType::Automatic)
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .vexpand(true)
                .hexpand(true)
                .build();
            let env = ReadingEnv {
                note_path: "long.md".into(),
                shared_note_path: Rc::new(RefCell::new("long.md".into())),
                vault_root: vault_root.clone(),
                core: Arc::clone(&core),
                handle: Some(Arc::clone(&handle)),
                diagram_engine: Arc::clone(&diagram_engine),
                math_service: Arc::clone(&math_service),
                font_size: 15.0,
                content_width: col_w,
                ancestors: vec!["long.md".into()],
                parent_window: None,
                scrolled: Some(read_scrolled.clone()),
                callbacks: EmbedCallbacks {
                    on_open_note: Rc::new(|_, _| {}),
                    on_open_external: Rc::new(|_| {}),
                    on_open_tag: Rc::new(|_| {}),
                    on_export_diagram: Rc::new(|_, _| {}),
                    on_open_focus: Rc::new(|_, _| {}),
                },
                on_double_click: None,
                on_open_tag: Rc::new(|_| {}),
            };
            let surface =
                build_reading_surface(&prepared, &env, Rc::new(|_, _, _| {}), Rc::new(|_, _| {}));
            let read_vp = crate::platform::HortusReadingViewport::new();
            read_vp.set_max_content_width(Some(READING_COLUMN_MAX_WIDTH));
            read_vp.set_child(Some(&surface.root));
            read_scrolled.set_child(Some(&read_vp));

            let tag_table = create_tag_table_for_mode(false, false);
            let buffer = gtk4::TextBuffer::new(Some(&tag_table));
            buffer.set_text(&md);
            let edit_view = gtk4::TextView::builder()
                .buffer(&buffer)
                .editable(true)
                .wrap_mode(gtk4::WrapMode::WordChar)
                .top_margin(typography::PAGE_TOP_MARGIN_PX)
                .bottom_margin(typography::PAGE_BOTTOM_MARGIN_PX)
                .pixels_above_lines(typography::unified_prose_above_px(15.0, false))
                .pixels_below_lines(0)
                .pixels_inside_wrap(2)
                .vexpand(true)
                .hexpand(true)
                .build();
            edit_view.add_css_class("hortus-note-view");
            let edit_scrolled = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::External)
                .vscrollbar_policy(gtk4::PolicyType::Automatic)
                .vexpand(true)
                .hexpand(true)
                .child(&edit_view)
                .build();
            let host = HortusEditHost::new();
            host.set_child(Some(&edit_scrolled));
            host.set_edit_view(Some(&edit_view));
            let overlay = gtk4::Overlay::new();
            overlay.set_child(Some(&host));
            let area = gtk4::DrawingArea::new();
            area.set_can_target(false);
            overlay.add_overlay(&area);

            let live_preview = LivePreviewController::new();
            live_preview.bind(&edit_view, &buffer, &area, &edit_scrolled);
            let blocks = LivePreviewBlocksController::new();
            blocks.bind(&edit_view, &buffer, &edit_scrolled, &live_preview);
            blocks.bind_host(&host);
            let guard = EditAnchorGuard::new();
            guard.bind_user_detectors(&edit_view, &edit_scrolled, &blocks);

            let stack = gtk4::Stack::new();
            stack.add_named(&read_scrolled, Some("reading"));
            stack.add_named(&overlay, Some("edit"));
            stack.set_visible_child_name("reading");

            let win = gtk4::Window::builder()
                .default_width(1100)
                .default_height(720)
                .child(&stack)
                .build();
            win.present();
            assert!(
                pump_until(3000, || win.is_mapped()),
                "test window should be mapped"
            );
            wait_reading_ready(&read_scrolled, &surface);
            pump_ms(40);

            let styles = session.source_styles(u64::MAX, true).unwrap();
            let mapper = Utf16Mapper::new(&md);
            let mut runs = Vec::new();
            let _ =
                apply_source_styles_diff_timed(&buffer, &mapper, &styles.packed_runs, &mut runs);
            live_preview.set_runs(&runs);
            live_preview.set_enabled(true);
            let mut payload = prepare_edit_blocks_bg(&PrepareEditBlocksRequest {
                note_path: "long.md".into(),
                vault_root,
                session,
                core,
                handle: Some(handle),
                diagram_engine,
                math_service,
                content_width: col_w,
                font_size: 15.0,
                dark: false,
                high_contrast: false,
                accent_rgba_bits: accent_rgba_bits(ThemeContext::current().accent),
            })
            .unwrap();
            live_preview.set_inline_math(std::mem::take(&mut payload.inline_math));
            blocks.apply_prepared_blocks(payload);

            // 测试中段 (45%) 与接近底端 (80%) 双向保锚，误差 <= 12px
            for frac in [0.45_f64, 0.80_f64] {
                stack.set_visible_child_name("reading");
                wait_reading_ready(&read_scrolled, &surface);
                pump_ms(40);
                surface.scroll_fraction(frac);
                pump_ms(40);
                let r_anchor = capture_reading_anchor(&surface);
                assert!(
                    r_anchor.source_utf16 > 0,
                    "mid/bottom anchor must be non-zero"
                );

                // Reading -> Editing
                stack.set_visible_child_name("edit");
                host.sync_margins_for_width(1100);
                wait_edit_ready(&edit_view, &edit_scrolled);
                pump_ms(40);
                let anchor_char = mapper
                    .utf16_to_char(r_anchor.source_utf16 as usize)
                    .min(buffer.char_count().max(0) as usize);
                let cursor_char = choose_edit_cursor_char(&buffer, &blocks, anchor_char, false);
                buffer.place_cursor(&buffer.iter_at_offset(cursor_char as i32));
                guard.arm(ActiveEditAnchor {
                    anchor: r_anchor,
                    anchor_char_off: anchor_char,
                    measure: EditAnchorMeasure::LineTop,
                    expected_cursor: buffer.cursor_position(),
                    last_applied_scroll: None,
                    last_allocation: None,
                    last_anchor_doc_y: None,
                    stable_ticks: 0,
                    deadline: Instant::now() + Duration::from_millis(450),
                    focus_inline: false,
                });
                blocks.reposition_now();
                assert!(
                    pump_until(3000, || !blocks.has_pending_reposition()),
                    "edit blocks reposition should settle"
                );
                wait_edit_ready(&edit_view, &edit_scrolled);
                pump_ms(40);
                assert!(guard.reapply_if_active(&edit_view, &buffer, &edit_scrolled));
                pump_ms(40);

                let edit_scroll = edit_scrolled.vadjustment().value();
                let edit_screen_y = edit_char_doc_y(&edit_view, &buffer, anchor_char) - edit_scroll;
                let max_edit_scroll = (edit_scrolled.vadjustment().upper()
                    - edit_scrolled.vadjustment().page_size())
                .max(0.0);
                if edit_scroll < max_edit_scroll - 1.0 && edit_scroll > 1.0 {
                    assert!(
                        (edit_screen_y - r_anchor.viewport_offset_y).abs() <= 12.0,
                        "frac={frac}: Reading->Editing drift too large: edit_screen_y={edit_screen_y:.1}, expected={:.1}",
                        r_anchor.viewport_offset_y
                    );
                }

                // Editing -> Reading
                guard.cancel();
                let e_anchor =
                    capture_edit_anchor(&edit_view, &buffer, &edit_scrolled, &blocks, &md);
                stack.set_visible_child_name("reading");
                wait_reading_ready(&read_scrolled, &surface);
                pump_ms(40);
                surface.scroll_to_anchor(e_anchor);
                pump_ms(40);
                let r_scroll = read_scrolled.vadjustment().value();
                let r_doc_y = surface.source_utf16_doc_y(e_anchor.source_utf16).unwrap();
                let r_screen_y = r_doc_y - r_scroll;
                let max_r_scroll = (read_scrolled.vadjustment().upper()
                    - read_scrolled.vadjustment().page_size())
                .max(0.0);
                if r_scroll < max_r_scroll - 1.0 && r_scroll > 1.0 {
                    assert!(
                        (r_screen_y - e_anchor.viewport_offset_y).abs() <= 12.0,
                        "frac={frac}: Editing->Reading drift too large: r_screen_y={r_screen_y:.1}, expected={:.1}",
                        e_anchor.viewport_offset_y
                    );
                }
            }

            // 顶边对齐验证：scroll == 0.0 -> TOP -> 0.0
            surface.scroll_fraction(0.0);
            pump_ms(40);
            assert!(capture_reading_anchor(&surface).is_top());

            // 用户手动滚动立即释放保锚，绝不抢回滚动条
            stack.set_visible_child_name("edit");
            host.sync_margins_for_width(1100);
            wait_edit_ready(&edit_view, &edit_scrolled);
            pump_ms(40);
            blocks.reposition_now();
            assert!(
                pump_until(3000, || !blocks.has_pending_reposition()),
                "edit blocks reposition should settle"
            );
            wait_edit_ready(&edit_view, &edit_scrolled);
            pump_ms(40);
            let mid_char = buffer.char_count().max(1) as usize / 2;
            let cur_char = choose_edit_cursor_char(&buffer, &blocks, mid_char, false);
            buffer.place_cursor(&buffer.iter_at_offset(cur_char as i32));
            guard.arm(ActiveEditAnchor {
                anchor: ModeSwitchAnchor {
                    source_utf16: mapper.char_to_utf16(mid_char) as u64,
                    viewport_offset_y: 20.0,
                },
                anchor_char_off: mid_char,
                measure: EditAnchorMeasure::LineTop,
                expected_cursor: buffer.cursor_position(),
                last_applied_scroll: None,
                last_allocation: None,
                last_anchor_doc_y: None,
                stable_ticks: 0,
                deadline: Instant::now() + Duration::from_millis(450),
                focus_inline: false,
            });
            assert!(guard.reapply_if_active(&edit_view, &buffer, &edit_scrolled));
            assert!(guard.is_active());
            let anchored_scroll = edit_scrolled.vadjustment().value();
            assert!(
                anchored_scroll > 50.0,
                "mid-doc anchored scroll should be > 50px, got {anchored_scroll:.1}"
            );
            let manual_target = (anchored_scroll - 180.0).max(0.0);
            edit_scrolled.vadjustment().set_value(manual_target);
            pump_ms(40);
            assert!(
                !guard.is_active(),
                "manual user scroll must immediately release EditAnchorGuard (anchored={anchored_scroll:.1}, target={manual_target:.1})"
            );
            blocks.reposition_now();
            pump_ms(40);
            assert!(
                (edit_scrolled.vadjustment().value() - manual_target).abs() <= 1.0,
                "guard must never pull scroll back after manual scroll"
            );

            blocks.teardown();
            live_preview.teardown();
            host.clear_timers();
            win.close();
            pump_ms(40);
        },
    );
}
