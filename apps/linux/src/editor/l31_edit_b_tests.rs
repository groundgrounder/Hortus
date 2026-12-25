// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::l31_long_doc_stability_tests::*;
use super::live_preview_blocks::{
    EditBlockKind, block_move_overlay_count_for_test, inline_focus_regrab_count_for_test,
    reset_block_move_overlay_probe_for_test, reset_inline_focus_regrab_probe_for_test,
};
use crate::core::text::EditOffsets;
use crate::core::{CliOptions, Utf16Mapper};
use crate::editor::live_preview::{
    inline_math_refresh_lines_for_test, last_math_slot_width_for_test,
    reset_live_preview_probes_for_test, reset_math_slot_width_probe_for_test,
    typography_full_scan_count_for_test,
};
use crate::platform::callout::CalloutKind;
use crate::services::AppServices;
use crate::window::mode_anchor::{EditAnchorMeasure, ModeSwitchAnchor};
use crate::window::open_router::route_open_targets;
use crate::window::reading_dblclick::{ReadingDoubleClickRequest, ReadingDoubleClickTarget};
use gtk4::gio;
use gtk4::prelude::*;
use hortus_ffi::{MarkdownFormatAction, WorkspaceCore};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_EB02_STANDALONE_APP: AtomicUsize = AtomicUsize::new(1);

fn live_preview_of(editor: &Editor) -> crate::editor::LivePreviewController {
    editor.win.inner.state.borrow().tabs[NOTE]
        .live_preview
        .clone()
}

fn cursor_in_host_visible(editor: &Editor) -> bool {
    let insert = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
    let (rect, _) = editor.view.cursor_locations(Some(&insert));
    let (tx, ty) =
        editor
            .view
            .buffer_to_window_coords(gtk4::TextWindowType::Widget, rect.x(), rect.y());
    let (bx, by) = editor.view.buffer_to_window_coords(
        gtk4::TextWindowType::Widget,
        rect.x(),
        rect.y() + rect.height().max(1),
    );
    let top = editor.view.compute_point(
        &editor.host,
        &gtk4::graphene::Point::new(tx as f32, ty as f32),
    );
    let bottom = editor.view.compute_point(
        &editor.host,
        &gtk4::graphene::Point::new(bx as f32, by as f32),
    );
    let (Some(top), Some(bottom)) = (top, bottom) else {
        return false;
    };
    f64::from(top.y()) >= -0.5 && f64::from(bottom.y()) <= f64::from(editor.host.height()) + 0.5
}

fn line_tag_i32(editor: &Editor, line: i32, prefix: &str) -> Option<i32> {
    let mut it = editor.iter(line);
    loop {
        for tag in it.tags() {
            if let Some(name) = tag.name()
                && let Some(rest) = name.as_str().strip_prefix(prefix)
                && let Ok(value) = rest.parse::<i32>()
            {
                return Some(value);
            }
        }
        if it.ends_line() {
            break;
        }
        it.forward_char();
    }
    None
}

fn live_list_tags_at(editor: &Editor, line: i32) -> Vec<String> {
    editor
        .iter(line)
        .tags()
        .into_iter()
        .filter_map(|tag| tag.name().map(|name| name.to_string()))
        .filter(|name| name.starts_with("live_list_"))
        .collect()
}

fn assert_list_wrapped_alignment(editor: &Editor, needle: &str) {
    let full = editor.source();
    let byte = full
        .find(needle)
        .unwrap_or_else(|| panic!("missing list text {needle:?}"));
    let char_off = full[..byte].chars().count() as i32;
    let content_it = editor.buffer.iter_at_offset(char_off);
    let (content_rect, _) = editor.view.cursor_locations(Some(&content_it));
    let mut scan = content_it;
    let mut wrapped_x = None;
    while !scan.ends_line() && scan.forward_char() {
        let (rect, _) = editor.view.cursor_locations(Some(&scan));
        if rect.y() > content_rect.y() + 4 {
            wrapped_x = Some(rect.x());
            break;
        }
    }
    let wrapped_x = wrapped_x.unwrap_or_else(|| panic!("list text {needle:?} did not wrap"));
    assert!(
        (wrapped_x - content_rect.x()).abs() <= 2,
        "hanging indent mismatch for {needle:?}: first_x={}, wrapped_x={wrapped_x}",
        content_rect.x()
    );
}

fn note_text() -> String {
    format!("# Start\n\nfirst match\n\n{}\n", long_document())
}

fn glyph_y(editor: &Editor, iter: &gtk4::TextIter) -> f64 {
    let (rect, _) = editor.view.cursor_locations(Some(iter));
    f64::from(rect.y() + editor.view.top_margin()) - editor.scrolled.vadjustment().value()
}

fn child_with_css(widget: &gtk4::Widget, name: &str) -> Option<gtk4::Widget> {
    if widget.css_name() == name {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if let Some(found) = child_with_css(&widget, name) {
            return Some(found);
        }
    }
    None
}

#[test]
fn l31_edit_b_01_navigation_and_user_scroll() {
    gtk_test("EB-01", |xtest| {
        let editor = Editor::new(NOTE, &note_text());
        let (guard, find) = {
            let st = editor.win.inner.state.borrow();
            (
                st.tabs[NOTE].mode_anchor.clone(),
                st.tabs[NOTE].find.clone(),
            )
        };
        find.bind(&editor.view, &editor.buffer, true);
        find.open(true);
        find.set_query("first match");
        pump(20);
        let middle = editor.line("Paragraph 335");
        editor.scroll_to(middle);
        editor.click_iter(xtest, &editor.iter(middle));
        let after_click = editor.scrolled.vadjustment().value();
        pump(140);
        assert!((after_click - editor.scrolled.vadjustment().value()).abs() <= 2.0);
        assert_eq!(editor.cursor().line(), middle);
        find.close();
        pump(65);

        editor.click_code(xtest, 1);
        let heading = editor.iter(editor.line("### Middle section"));
        let offset = Utf16Mapper::new(&editor.source()).char_to_utf16(heading.offset() as usize);
        editor.win.inner.scroll_to_utf16_offset(NOTE, offset as u64);
        assert!(!editor.blocks.is_inline_editing());
        assert!(wait_until(900, || !guard.is_active()));
        let (line_y, _) = editor.view.line_yrange(&heading);
        let heading_y =
            f64::from(line_y + editor.view.top_margin()) - editor.scrolled.vadjustment().value();
        assert!((heading_y - 12.0).abs() <= 2.0, "heading Y={heading_y}");

        let pending = editor.blocks.track_preparation();
        guard.follow(
            &editor.view,
            &editor.scrolled,
            &editor.host,
            &editor.blocks,
            heading.offset() as usize,
            ModeSwitchAnchor {
                source_utf16: offset as u64,
                viewport_offset_y: 12.0,
            },
            EditAnchorMeasure::LineTop,
        );
        pump(78);
        assert!(guard.is_active());
        let scrollbar = editor.scrolled.vscrollbar();
        let slider = child_with_css(&scrollbar, "slider").unwrap();
        let (x, y) = xtest.widget_point_to_root(
            &slider,
            slider.width() as f32 * 0.5,
            slider.height() as f32 * 0.5,
        );
        xtest.move_pointer(x, y);
        xtest.button_press(1);
        pump(20);
        assert!(!guard.is_active());
        xtest.move_pointer(x, y + 45);
        pump(35);
        xtest.button_release(1);
        drain();
        let adj = editor.scrolled.vadjustment();
        let drag_target = adj.value();
        drop(pending);
        pump(140);
        assert!((adj.value() - drag_target).abs() <= 2.0);
        assert!((drag_target - after_click).abs() > 180.0);
        eprintln!(
            "EB-01 heading Y={heading_y:.1}, scrollbar settled at {:.1}",
            adj.value()
        );

        // ③ 阅读态双击进入原位代码块后，用户主动把焦点切去查找框，settle 期间不得拉回焦点
        editor.blocks.commit_and_close_inline_editors(true);
        pump(80);
        editor.win.inner.switch_edit_mode();
        assert!(wait_until(4000, || {
            let st = editor.win.inner.state.borrow();
            st.tabs
                .get(NOTE)
                .is_some_and(|t| !t.editing && t.reading_loaded && t.reading.is_some())
        }));
        pump(160);
        let source = editor.source();
        let open_byte = source.find("```text").unwrap();
        let after_open_line = source[open_byte..].find('\n').unwrap() + open_byte + 1;
        let close_byte = source[after_open_line..].find("```").unwrap() + after_open_line;
        let first_line = source[..open_byte].matches('\n').count();
        let (reading_revision, surface_id, blocks_ctl, guard3, find3) = {
            let st = editor.win.inner.state.borrow();
            let tab = st.tabs.get(NOTE).unwrap();
            (
                tab.reading_revision,
                tab.reading.as_ref().unwrap().surface_id(),
                tab.live_preview_blocks.clone(),
                tab.mode_anchor.clone(),
                tab.find.clone(),
            )
        };
        reset_inline_focus_regrab_probe_for_test();
        editor
            .win
            .inner
            .handle_reading_double_click(ReadingDoubleClickRequest {
                note_path: NOTE.into(),
                reading_revision,
                surface_id,
                source_byte_start: open_byte as u64,
                source_byte_end: (close_byte + 3) as u64,
                viewport_offset_y: 0.0,
                target: ReadingDoubleClickTarget::CodeBlock {
                    inner_char_offset: Some(0),
                },
            });
        assert!(
            wait_until(3000, || {
                blocks_ctl.is_code_editing()
                    && editor
                        .win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get(NOTE)
                        .is_some_and(|t| t.editing)
            }),
            "reading code double-click must enter inline code (line {first_line})"
        );
        assert!(wait_until(1200, || {
            blocks_ctl
                .active_code_editor_for_test()
                .is_some_and(|ed| ed.card().text_view().has_focus())
        }));
        assert!(wait_until(800, || inline_focus_regrab_count_for_test() >= 1));
        reset_inline_focus_regrab_probe_for_test();
        find3.bind(&editor.view, &editor.buffer, true);
        find3.open(true);
        pump(60);
        let find_root: &gtk4::Widget = find3.root().upcast_ref();
        let focused = gtk4::prelude::GtkWindowExt::focus(&editor.win.inner.window);
        assert!(
            focused
                .as_ref()
                .is_some_and(|f| f == find_root || f.is_ancestor(find_root)),
            "find entry must hold focus after the user switches focus away"
        );
        assert!(wait_until(1100, || !guard3.is_active()));
        pump(80);
        assert_eq!(
            inline_focus_regrab_count_for_test(),
            0,
            "mode_anchor settle must not re-grab focus after the user moved it outside the editor"
        );
        let focused_after = gtk4::prelude::GtkWindowExt::focus(&editor.win.inner.window);
        assert!(
            focused_after
                .as_ref()
                .is_some_and(|f| f == find_root || f.is_ancestor(find_root))
        );
        find3.close();
        pump(60);

        // ⑥ 只读源码双击与 Ctrl+E 进入编辑后先滚 +180px，旧延后任务不得反覆写新滚动值
        editor.blocks.commit_and_close_inline_editors(true);
        pump(80);
        editor.win.inner.switch_edit_mode();
        assert!(wait_until(3000, || {
            !editor.win.inner.state.borrow().tabs[NOTE].editing
        }));
        pump(140);
        editor.win.inner.toggle_source_mode();
        assert!(wait_until(3000, || {
            let st = editor.win.inner.state.borrow();
            st.tabs
                .get(NOTE)
                .is_some_and(|t| !t.editing && t.source_mode && t.is_readonly_source())
        }));
        assert!(wait_until(1500, || {
            editor.view.is_mapped() && editor.view.height() > 0
        }));
        pump(120);
        let adj = editor.scrolled.vadjustment();
        let max_scroll = (adj.upper() - adj.page_size()).max(0.0);
        adj.set_value(max_scroll * 0.35);
        pump(80);
        let (rx, ry) = xtest.widget_point_to_root(
            &editor.view,
            editor.view.width() as f32 * 0.5,
            editor.view.height() as f32 * 0.5,
        );
        xtest.double_click_at(rx, ry, pump);
        assert!(wait_until(2500, || {
            let st = editor.win.inner.state.borrow();
            st.tabs
                .get(NOTE)
                .is_some_and(|t| t.editing && t.source_mode && t.edit_view.is_editable())
        }));
        let scroll_base = adj.value();
        let scroll_target = (scroll_base + 180.0).min(max_scroll);
        assert!(scroll_target - scroll_base > 170.0);
        adj.set_value(scroll_target);
        pump(320);
        assert!(wait_until(1000, || !guard3.is_active()));
        assert!(
            (adj.value() - scroll_target).abs() <= 2.0,
            "readonly-source double-click delayed anchor overwrote user scroll: got {:.1}, want {:.1}",
            adj.value(),
            scroll_target
        );

        // Ctrl+E 路径：先切回只读源码态，再经 win.toggle-edit-mode 进入编辑态并立即滚动 +180px
        let _ = gtk4::prelude::WidgetExt::activate_action(
            &editor.win.inner.window,
            "win.toggle-edit-mode",
            None,
        );
        assert!(wait_until(2500, || {
            let st = editor.win.inner.state.borrow();
            st.tabs
                .get(NOTE)
                .is_some_and(|t| !t.editing && t.source_mode && !t.edit_view.is_editable())
        }));
        pump(120);
        let _ = gtk4::prelude::WidgetExt::activate_action(
            &editor.win.inner.window,
            "win.toggle-edit-mode",
            None,
        );
        assert!(wait_until(2500, || {
            let st = editor.win.inner.state.borrow();
            st.tabs
                .get(NOTE)
                .is_some_and(|t| t.editing && t.source_mode && t.edit_view.is_editable())
        }));
        let scroll_base = adj.value();
        let scroll_target = (scroll_base + 180.0).min(max_scroll);
        assert!(scroll_target - scroll_base > 170.0);
        adj.set_value(scroll_target);
        pump(320);
        assert!(wait_until(1000, || !guard3.is_active()));
        assert!(
            (adj.value() - scroll_target).abs() <= 2.0,
            "Ctrl+E delayed anchor overwrote user scroll: got {:.1}, want {:.1}",
            adj.value(),
            scroll_target
        );
        eprintln!(
            "EB-01 focus regrab=0, readonly-source/Ctrl+E user scroll stayed at {scroll_target:.1}"
        );
    });
}

#[test]
fn l31_edit_b_02_mode_reload_and_failed_commit() {
    gtk_test("EB-02", |_| {
        let content = format!(
            "{}\n\n{}\n\nUnique reload selection.\n\n{}",
            "Opening paragraph.\n".repeat(100),
            "A long wrapped line with mixed text 中文😀. ".repeat(170),
            long_document(),
        );
        let editor = Editor::new(NOTE, &content);
        let mut glyph = editor.iter(editor.line("A long wrapped"));
        glyph.forward_chars(3100);
        editor.buffer.place_cursor(&glyph);
        let adj = editor.scrolled.vadjustment();
        for _ in 0..4 {
            let (rect, _) = editor.view.cursor_locations(Some(&glyph));
            adj.set_value(f64::from(rect.y() + editor.view.top_margin()) - adj.page_size() * 0.5);
            pump(35);
        }
        let initial_y = glyph_y(&editor, &glyph);
        for _ in 0..2 {
            editor.win.inner.toggle_source_mode();
            pump(220);
            let drift = glyph_y(&editor, &glyph) - initial_y;
            assert!(drift.abs() <= 4.0, "wrapped cursor drift={drift:.1}");
        }

        let line = editor.line("Unique reload");
        editor.scroll_to(line);
        let insert = editor.iter(line);
        let mut bound = insert;
        bound.forward_chars(6);
        editor.buffer.select_range(&insert, &bound);
        let reload_y = glyph_y(&editor, &insert);
        let (session, edit, root) = {
            let st = editor.win.inner.state.borrow();
            let tab = &st.tabs[NOTE];
            (
                tab.session.clone().unwrap(),
                tab.edit_state.clone(),
                tab.vault_root.clone(),
            )
        };
        let prefix = "New external 中文😀 paragraph.\n".repeat(100);
        std::fs::write(
            std::path::Path::new(&root).join(NOTE),
            format!("{prefix}{content}"),
        )
        .unwrap();
        editor.win.inner.refresh_document_tab(NOTE);
        assert!(wait_until(3800, || editor.source().starts_with(&prefix)));
        pump(500);
        let (left, right) = editor.buffer.selection_bounds().unwrap();
        assert_eq!(editor.buffer.text(&left, &right, true), "Unique");
        assert_eq!(editor.cursor(), left);
        let drift = glyph_y(&editor, &left) - reload_y;
        assert!(drift.abs() <= 8.0, "reload drift={drift:.1}");

        // The short edit mirror makes the first GTK insertion fail its offset check.
        // The session remains authoritative and a second GTK mutation must be blocked.
        let before = editor.source();
        let previous_cursor = editor.cursor().offset();
        let previous_scroll = adj.value();
        let sequence = edit.borrow().edit_seq;
        edit.borrow_mut().set_text("short".into());
        editor
            .buffer
            .insert(&mut editor.buffer.end_iter(), "failed");
        assert!(edit.borrow().rollback_pending);
        editor
            .buffer
            .insert(&mut editor.buffer.start_iter(), "second");
        editor.buffer.undo();
        editor
            .win
            .inner
            .request_save(NOTE, hortus_ffi::SaveChoice::Normal, false);
        assert_eq!(editor.source(), before);
        assert_eq!(edit.borrow().edit_seq, sequence);
        assert!(!edit.borrow().save_inflight);
        assert!(wait_until(900, || !edit.borrow().rollback_pending));
        assert_eq!(session.snapshot().unwrap().text, editor.source());
        assert_eq!(editor.cursor().offset(), previous_cursor);
        assert!((adj.value() - previous_scroll).abs() <= 8.0);
        eprintln!("EB-02 reload drift={drift:.1}, rollback cursor={previous_cursor}");

        // 文件夹模式：活跃 IME preedit 期间外部热重载必须延后且不覆写缓冲，结束后自动完成并保锚
        let disk_after_reload = format!("{prefix}{content}");
        let second_prefix = "Second external 中文😀 paragraph.\n".repeat(60);
        std::fs::write(
            std::path::Path::new(&root).join(NOTE),
            format!("{second_prefix}{disk_after_reload}"),
        )
        .unwrap();
        let line = editor.line("Unique reload");
        editor.scroll_to(line);
        let insert = editor.iter(line);
        let mut bound = insert;
        bound.forward_chars(6);
        editor.buffer.select_range(&insert, &bound);
        let preedit_anchor_y = glyph_y(&editor, &insert);
        let text_before_preedit = editor.source();
        editor
            .view
            .emit_by_name::<()>("preedit-changed", &[&"pinyin"]);
        assert!(
            editor.win.inner.state.borrow().tabs[NOTE]
                .live_preview
                .is_preedit_active()
        );
        editor.win.inner.refresh_document_tab(NOTE);
        pump(180);
        assert_eq!(
            editor.source(),
            text_before_preedit,
            "folder hot reload must defer while IME preedit is active"
        );
        {
            let st = editor.win.inner.state.borrow();
            let tab = st.tabs.get(NOTE).unwrap();
            assert!(tab.live_preview.is_preedit_active());
            assert!(tab.edit_state.borrow().pending_reload_after_preedit);
        }
        editor.view.emit_by_name::<()>("preedit-changed", &[&""]);
        assert!(wait_until(3800, || {
            editor.source().starts_with(&second_prefix)
        }));
        pump(500);
        let (left, right) = editor.buffer.selection_bounds().unwrap();
        assert_eq!(editor.buffer.text(&left, &right, true), "Unique");
        let preedit_drift = glyph_y(&editor, &left) - preedit_anchor_y;
        assert!(
            preedit_drift.abs() <= 8.0,
            "preedit-deferred reload drift={preedit_drift:.1}"
        );
        assert!(
            !editor.win.inner.state.borrow().tabs[NOTE]
                .edit_state
                .borrow()
                .pending_reload_after_preedit
        );

        // 独立文件模式：同样的 IME preedit 延后、自动重放与锚点保持
        let solo_tmp = tempfile::tempdir().unwrap();
        let solo_path = solo_tmp.path().join("standalone.md");
        let solo_initial = format!(
            "# Solo\n\nOriginal standalone target.\n\n{}",
            "Solo body line for anchor.\n".repeat(80)
        );
        std::fs::write(&solo_path, &solo_initial).unwrap();
        let solo_core = WorkspaceCore::in_directories(
            solo_tmp
                .path()
                .join("config")
                .to_string_lossy()
                .into_owned(),
            solo_tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let solo_services = AppServices::init_for_test(solo_core);
        let solo_app_number = NEXT_EB02_STANDALONE_APP.fetch_add(1, Ordering::Relaxed);
        let solo_app = libadwaita::Application::builder()
            .application_id(format!(
                "org.hortus.test.L31EditB.Standalone{solo_app_number}"
            ))
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        solo_app.register(gio::Cancellable::NONE).unwrap();
        let report = route_open_targets(
            &solo_app,
            std::slice::from_ref(&solo_path),
            Some(solo_services),
            &CliOptions::default(),
        );
        assert_eq!(report.opened_windows.len(), 1);
        let solo_win = report.opened_windows.into_iter().next().unwrap();
        let solo_key = solo_path.to_string_lossy().into_owned();
        assert!(wait_until(6000, || {
            let st = solo_win.inner.state.borrow();
            st.tabs
                .get(&solo_key)
                .is_some_and(|t| t.source_loaded && t.reading_loaded && t.session.is_some())
        }));
        pump(120);
        let (solo_view, solo_buffer, solo_scrolled) = {
            let st = solo_win.inner.state.borrow();
            let tab = st.tabs.get(&solo_key).unwrap();
            (
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.edit_scrolled.clone(),
            )
        };
        let solo_line = solo_initial
            .lines()
            .position(|line| line.starts_with("Original standalone"))
            .unwrap() as i32;
        let solo_insert = solo_buffer.iter_at_line(solo_line).unwrap();
        let mut solo_bound = solo_insert;
        solo_bound.forward_chars(8);
        solo_buffer.select_range(&solo_insert, &solo_bound);
        let solo_adj = solo_scrolled.vadjustment();
        for _ in 0..3 {
            let (rect, _) = solo_view.cursor_locations(Some(&solo_insert));
            solo_adj.set_value(
                f64::from(rect.y() + solo_view.top_margin()) - solo_adj.page_size() * 0.5,
            );
            pump(40);
        }
        let solo_anchor_y = |it: &gtk4::TextIter| {
            let (rect, _) = solo_view.cursor_locations(Some(it));
            f64::from(rect.y() + solo_view.top_margin()) - solo_adj.value()
        };
        let solo_expected_y = solo_anchor_y(&solo_insert);
        let solo_prefix = "Standalone external 中文😀 prefix.\n".repeat(10);
        std::fs::write(&solo_path, format!("{solo_prefix}{solo_initial}")).unwrap();
        let solo_before = solo_buffer
            .text(&solo_buffer.start_iter(), &solo_buffer.end_iter(), true)
            .to_string();
        solo_view.emit_by_name::<()>("preedit-changed", &[&"pinyin"]);
        assert!(
            solo_win.inner.state.borrow().tabs[&solo_key]
                .live_preview
                .is_preedit_active()
        );
        solo_win.inner.refresh_document_tab(&solo_key);
        pump(180);
        let solo_during = solo_buffer
            .text(&solo_buffer.start_iter(), &solo_buffer.end_iter(), true)
            .to_string();
        assert_eq!(
            solo_during, solo_before,
            "standalone hot reload must defer while IME preedit is active"
        );
        {
            let st = solo_win.inner.state.borrow();
            let tab = st.tabs.get(&solo_key).unwrap();
            assert!(tab.live_preview.is_preedit_active());
            assert!(tab.edit_state.borrow().pending_reload_after_preedit);
        }
        solo_view.emit_by_name::<()>("preedit-changed", &[&""]);
        assert!(wait_until(4000, || {
            let st = solo_win.inner.state.borrow();
            let Some(tab) = st.tabs.get(&solo_key) else {
                return false;
            };
            let text = tab
                .edit_buffer
                .text(
                    &tab.edit_buffer.start_iter(),
                    &tab.edit_buffer.end_iter(),
                    true,
                )
                .to_string();
            text.starts_with(&solo_prefix)
        }));
        pump(500);
        let (solo_left, solo_right) = solo_buffer.selection_bounds().unwrap();
        assert_eq!(solo_buffer.text(&solo_left, &solo_right, true), "Original");
        let solo_drift = solo_anchor_y(&solo_left) - solo_expected_y;
        assert!(
            solo_drift.abs() <= 8.0,
            "standalone preedit-deferred reload anchor drift={solo_drift:.1}"
        );
        assert!(
            !solo_win.inner.state.borrow().tabs[&solo_key]
                .edit_state
                .borrow()
                .pending_reload_after_preedit
        );
        solo_win.inner.state.borrow_mut().close_approved = true;
        solo_win.inner.window.close();
        pump(180);
        drop(solo_win);
        eprintln!(
            "EB-02 folder/standalone preedit-deferred reload drift={preedit_drift:.1}/{solo_drift:.1}"
        );
    });
}

#[test]
fn l31_edit_b_03_completion_and_incremental_offsets() {
    gtk_test("EB-03", |_| {
        let mut text = "分段 ASCII 😀\n".repeat(1500);
        let mut offsets = EditOffsets::default();
        for edit_no in 0..240 {
            let mapper = Utf16Mapper::new(&text);
            let first = (edit_no * 1229) % (mapper.char_len() - 19);
            let last = first + edit_no % 16;
            let a = offsets.at(&text, first).unwrap();
            let b = offsets.at(&text, last).unwrap();
            assert_eq!(
                (a.byte, a.utf16),
                (mapper.char_to_byte(first), mapper.char_to_utf16(first))
            );
            assert_eq!(
                (b.byte, b.utf16),
                (mapper.char_to_byte(last), mapper.char_to_utf16(last))
            );
            let replacement = ["", "字", "A😀\n中文", "\n"][edit_no % 4];
            offsets.replace(&mut text, a, b, replacement);
        }
        let mapper = Utf16Mapper::new(&text);
        for char_off in 0..=mapper.char_len() {
            let at = offsets.at(&text, char_off).unwrap();
            assert_eq!(
                (at.byte, at.utf16),
                (
                    mapper.char_to_byte(char_off),
                    mapper.char_to_utf16(char_off)
                )
            );
        }

        let content = "First paragraph.\n".repeat(140);
        {
            let editor = Editor::new(NOTE, &content);
            let completion = editor.win.inner.state.borrow().tabs[NOTE]
                .completion
                .clone();
            assert_eq!(
                live_preview_of(&editor).preedit_listener_count_for_test(),
                1,
                "LinkCompletion preedit listener must be registered exactly once"
            );
            editor.view.grab_focus();
            assert!(wait_until(2800, || {
                editor.buffer.place_cursor(&editor.buffer.start_iter());
                editor.view.has_focus()
            }));
            editor.buffer.insert_at_cursor("[[Oth");
            assert!(wait_until(2400, || completion.item_count() > 0));
            editor.buffer.insert_at_cursor("z");
            completion.accept_selected();
            assert!(editor.source().starts_with("[[OthzFirst"));
            editor.buffer.delete(
                &mut editor.buffer.iter_at_offset(5),
                &mut editor.buffer.iter_at_offset(6),
            );
            assert!(wait_until(2000, || completion.is_popup_visible()));
            let adj = editor.scrolled.vadjustment();
            adj.set_value(adj.upper() - adj.page_size());
            assert!(wait_until(180, || !completion.is_popup_visible()));
        }
        pump(40);

        // line_delta == 0 typing in an earlier paragraph must keep the following block last_pos
        // and must not schedule any redundant move_overlay.
        {
            let editor = Editor::new(
                NOTE,
                "# Typing\n\nIntro paragraph.\n\n```text\ncode line\n```\n\nTrailing paragraph.\n",
            );
            assert!(wait_until(4000, || {
                let snapshots = editor.snapshots(EditBlockKind::CodeBlock);
                snapshots.len() == 1
                    && snapshots[0].folded
                    && snapshots[0].mounted
                    && snapshots[0].pos.is_some()
            }));
            let before = editor.snapshots(EditBlockKind::CodeBlock)[0].clone();
            let pos_before = before.pos.expect("mounted code block position");
            reset_block_move_overlay_probe_for_test();
            let line = editor.line("Intro paragraph.");
            let mut at = editor.iter(line);
            at.forward_chars(6);
            editor.buffer.insert(&mut at, "X");
            pump(120);
            let after = editor.snapshots(EditBlockKind::CodeBlock)[0].clone();
            assert!(after.folded && after.mounted);
            assert_eq!(
                after.pos,
                Some(pos_before),
                "line_delta==0 typing must retain successor block last_pos"
            );
            assert_eq!(
                block_move_overlay_count_for_test(),
                0,
                "line_delta==0 typing must not move overlays redundantly"
            );
        }
        pump(40);

        // Long document (>20_000 chars) format toolbar updates on 40 ms debounce while the
        // background query reads session snapshot text and main-thread captures no full buffer text.
        {
            let long_text = format!(
                "# Start\n\nPlain intro line.\n\n**bold** emphasis line.\n\n> quoted line here\n\n{}\n",
                long_document()
            );
            assert!(
                long_text.chars().count() > 20_000,
                "fixture chars={}",
                long_text.chars().count()
            );
            let editor = Editor::new(NOTE, &long_text);
            editor
                .win
                .inner
                .apply_format_toolbar_pref_without_saving(true);
            assert!(wait_until(1800, || {
                let st = editor.win.inner.state.borrow();
                st.tabs
                    .get(NOTE)
                    .is_some_and(|t| t.format_toolbar.is_visible())
            }));
            let toolbar = editor.win.inner.state.borrow().tabs[NOTE]
                .format_toolbar
                .clone();
            let toolbar_sync = editor.win.inner.state.borrow().tabs[NOTE]
                .format_toolbar_sync
                .clone();
            let anchor = editor.win.inner.state.borrow().tabs[NOTE]
                .mode_anchor
                .clone();

            let mut heading_it = editor.iter(0);
            heading_it.forward_chars(2);
            editor.buffer.place_cursor(&heading_it);
            assert!(wait_until(2800, || {
                let st = editor.win.inner.state.borrow();
                st.tabs
                    .get(NOTE)
                    .is_some_and(|t| t.format_toolbar.current_state().context.heading_level == 1)
            }));
            assert!(toolbar.is_heading_button_active());

            let bold_line = editor.line("**bold**");
            let mut bold_it = editor.iter(bold_line);
            bold_it.forward_chars(3);
            editor.buffer.place_cursor(&bold_it);
            assert!(wait_until(2800, || {
                let st = editor.win.inner.state.borrow();
                st.tabs.get(NOTE).is_some_and(|t| {
                    let ctx = &t.format_toolbar.current_state().context;
                    ctx.bold && ctx.heading_level == 0
                })
            }));
            assert!(toolbar.is_action_button_active(MarkdownFormatAction::Bold));

            let quote_line = editor.line("> quoted");
            let mut quote_it = editor.iter(quote_line);
            quote_it.forward_chars(2);
            editor.buffer.place_cursor(&quote_it);
            assert!(wait_until(2800, || {
                let st = editor.win.inner.state.borrow();
                st.tabs.get(NOTE).is_some_and(|t| {
                    let ctx = &t.format_toolbar.current_state().context;
                    ctx.blockquote && !ctx.bold
                })
            }));
            assert!(toolbar.is_action_button_active(MarkdownFormatAction::Blockquote));

            let (bg_queries, capture_chars, bg_chars, used_session) = {
                let sync = toolbar_sync.borrow();
                (
                    sync.bg_query_count,
                    sync.last_capture_selection_chars,
                    sync.last_bg_text_chars,
                    sync.last_bg_used_session_snapshot,
                )
            };
            assert!(bg_queries > 0, "background format queries must run");
            assert_eq!(
                capture_chars, 0,
                "collapsed-caret capture must not copy full edit_buffer text on main thread"
            );
            assert_eq!(
                bg_chars, 0,
                "outer background format query must use DocumentSession::format_context without copying full text, got bg_chars={bg_chars}"
            );
            assert!(
                used_session,
                "outer document context must be queried directly from DocumentSession::format_context on worker"
            );

            let end = editor.buffer.end_iter();
            editor.buffer.place_cursor(&end);
            pump(100);
            let adj = editor.scrolled.vadjustment();
            adj.set_value((adj.upper() - adj.page_size()).max(0.0));
            pump(140);
            assert!(
                cursor_in_host_visible(&editor),
                "bottom cursor must be visible before toolbar toggles"
            );
            let cursor_offset = editor.cursor().offset();
            editor
                .win
                .inner
                .apply_format_toolbar_pref_without_saving(false);
            assert!(wait_until(1800, || {
                !toolbar.is_visible() && !anchor.is_active()
            }));
            pump(120);
            assert_eq!(editor.cursor().offset(), cursor_offset);
            assert!(
                cursor_in_host_visible(&editor),
                "hiding the format toolbar must keep the bottom cursor inside host viewport"
            );
            editor
                .win
                .inner
                .apply_format_toolbar_pref_without_saving(true);
            assert!(wait_until(1800, || {
                toolbar.is_visible() && !anchor.is_active()
            }));
            pump(120);
            assert!(
                cursor_in_host_visible(&editor),
                "showing the format toolbar must keep the bottom cursor inside host viewport"
            );
        }
        eprintln!(
            "EB-03 verified {} offsets, stale completion, line_delta==0 last_pos and long-doc toolbar",
            mapper.char_len() + 1
        );
    });
}

#[test]
fn l31_edit_b_04_oversize_blocks_and_nested_list() {
    gtk_test("EB-04", |xtest| {
        let nested = (0..240)
            .map(|n| format!("    - Nested list item {n:03}\n"))
            .collect::<String>();
        let content = format!(
            "# Tall card\n\n```text\n{}```\n\nAfter tall card.\n\n- Parent\n{nested}\nOutside list.\n\n{}",
            "A code line in an oversized card.\n".repeat(1000),
            "Trailing text.\n".repeat(40),
        );
        {
            let editor = Editor::new(NOTE, &content);
            let card = editor.snapshots(EditBlockKind::CodeBlock)[0].clone();
            assert!(card.folded);
            editor.scroll_to(card.first_line as i32);
            let slot = block_slot_at(&editor, EditBlockKind::CodeBlock, card.first_line);
            let internal = slot
                .first_child()
                .and_downcast::<gtk4::ScrolledWindow>()
                .expect("capped code card");
            let adj = internal.vadjustment();
            assert!(
                adj.upper() > 16_384.0,
                "card natural height={:.0}",
                adj.upper()
            );
            adj.set_value(adj.upper() - adj.page_size());
            pump(40);
            assert!((adj.value() + adj.page_size() - adj.upper()).abs() <= 1.0);
            let body = editor.iter(editor.line("After tall card."));
            let doc_y = editor.view.iter_location(&body).y();
            let pos = editor.snapshots(EditBlockKind::CodeBlock)[0].pos.unwrap();
            assert!(doc_y >= pos.1 + slot.height());
            let index = editor.line("    - Nested list item 220");
            editor.scroll_to(index);
            let before = editor.view.iter_location(&editor.iter(index)).x();
            editor.click_iter(xtest, &editor.iter(index));
            editor.click_iter(xtest, &editor.iter(index + 3));
            pump(220);
            let deviation = editor.view.iter_location(&editor.iter(index)).x() - before;
            assert!(
                deviation.abs() <= 1,
                "nested indentation changed by {deviation}"
            );
            eprintln!(
                "EB-04 natural height={:.0} px, nested indent drift={deviation} px",
                adj.upper()
            );
        }
        pump(40);

        // set_inline_math must refresh only the actually changed formula lines, never the
        // unrelated body lines between the first and last formula.
        {
            let middle = "Middle irrelevant body line.\n\n".repeat(70);
            let math_doc = format!(
                "# Math\n\nIntro.\n\nBefore first $x^2$ tail.\n\n{middle}Before last $y^2$ tail.\n"
            );
            let editor = Editor::new(NOTE, &math_doc);
            let live = live_preview_of(&editor);
            assert!(wait_until(4000, || {
                live.inline_math_items_for_test().len() >= 2
            }));
            let items = live.inline_math_items_for_test();
            let first_line = editor
                .buffer
                .iter_at_offset(items.first().unwrap().char_start as i32)
                .line() as usize;
            let last_line = editor
                .buffer
                .iter_at_offset(items.last().unwrap().char_start as i32)
                .line() as usize;
            assert!(
                last_line > first_line + 60,
                "formulas must be far apart: {first_line}..{last_line}"
            );
            let mut changed = items;
            changed[0].latex = format!("{} + z", changed[0].latex);
            let last_index = changed.len() - 1;
            changed[last_index].latex = format!("{} + w", changed[last_index].latex);
            reset_live_preview_probes_for_test();
            live.set_inline_math(changed);
            let refreshed = inline_math_refresh_lines_for_test();
            assert_eq!(
                refreshed,
                vec![(first_line, first_line), (last_line, last_line)],
                "set_inline_math must refresh only changed formula lines"
            );
        }
        pump(40);

        // 75-line Callout scrolled to line 70 keeps its Warning semantic kind/color.
        {
            let mut text = String::from("# Callout\n\n> [!warning] Long warning callout\n");
            for index in 0..74 {
                text.push_str(&format!("> Body line {index:02}\n"));
            }
            text.push_str("\nTail paragraph.\n");
            let editor = Editor::new(NOTE, &text);
            let line70 = editor.line("> Body line 70");
            editor.scroll_to(line70);
            pump(140);
            let live = live_preview_of(&editor);
            live.resample_overlay_now_for_test();
            let (line_y, _) = editor.view.line_yrange(&editor.iter(line70));
            let cards = live.callout_cards_for_test();
            assert!(
                cards.iter().any(|&(top, bottom, kind)| {
                    kind == CalloutKind::Warning && top <= line_y && line_y < bottom
                }),
                "line {line70} (y={line_y}) must keep a Warning callout card; cards={cards:?}"
            );
        }
        pump(40);

        // pad_tags prunes stale tags once the pool exceeds the <=16 threshold.
        {
            let pad_doc = "# Pad\n\n```text\nline 0\nline 1\nline 2\nline 3\nline 4\n```\n\nTail paragraph.\n";
            let editor = Editor::new(NOTE, pad_doc);
            assert!(wait_until(4000, || {
                let snapshots = editor.snapshots(EditBlockKind::CodeBlock);
                snapshots.len() == 1
                    && snapshots[0].folded
                    && snapshots[0].mounted
                    && snapshots[0].pos.is_some()
            }));
            let mut observed_pads = HashSet::new();
            for round in 0..20 {
                let snap = editor.snapshots(EditBlockKind::CodeBlock)[0].clone();
                if let Some(px) = snap.applied_pad_px {
                    observed_pads.insert(px);
                }
                let last_line = snap.last_line as i32;
                let mut at = editor.buffer.iter_at_line(last_line).unwrap();
                editor
                    .buffer
                    .insert(&mut at, &format!("extra line {round:02}\n"));
                crate::editor::live_preview_blocks_sync::refresh_edit_blocks_now(
                    &editor.win.inner,
                    NOTE,
                );
                assert!(wait_until(3000, || {
                    let snapshots = editor.snapshots(EditBlockKind::CodeBlock);
                    snapshots.len() == 1
                        && snapshots[0].folded
                        && !snapshots[0].dirty
                        && snapshots[0].mounted
                        && snapshots[0].pos.is_some()
                        && snapshots[0].applied_pad_px.is_some()
                }));
                pump(20);
            }
            let final_pad = editor.snapshots(EditBlockKind::CodeBlock)[0]
                .applied_pad_px
                .expect("final pad");
            observed_pads.insert(final_pad);
            let pad_names = editor.blocks.pad_tag_names();
            assert!(
                observed_pads.len() > 16,
                "need >16 distinct block heights, observed={}",
                observed_pads.len()
            );
            assert!(
                pad_names.len() <= 16,
                "pad tag pool must be pruned to <=16, got {}: {pad_names:?}",
                pad_names.len()
            );
            let mut table_pad_tags = 0usize;
            editor.buffer.tag_table().foreach(|tag| {
                if tag
                    .name()
                    .is_some_and(|name| name.as_str().starts_with("live_block_pad_"))
                {
                    table_pad_tags += 1;
                }
            });
            assert!(
                table_pad_tags <= 16,
                "tag table must clear stale live_block_pad_* tags, got {table_pad_tags}"
            );
        }
        pump(40);

        // refresh_typography performs exactly one full-document idle scan (no duplicate sync+idle scans).
        {
            let typo_doc = format!(
                "# Typo\n\n{}```text\ncode line\n```\n",
                "Paragraph line for typography.\n\n".repeat(30)
            );
            let editor = Editor::new(NOTE, &typo_doc);
            reset_live_preview_probes_for_test();
            let live = live_preview_of(&editor);
            live.refresh_typography(14.5);
            pump(140);
            assert_eq!(
                typography_full_scan_count_for_test(),
                1,
                "refresh_typography must run a single full-document scan"
            );
        }
        eprintln!("EB-04 inline-math lines, callout kind, pad_tags<=16, typography single scan");
    });
}

fn take_edit_overlay(host: &crate::platform::HortusEditHost) -> gtk4::Overlay {
    let overlay = host.parent().and_downcast::<gtk4::Overlay>().unwrap();
    let pane = overlay.parent().and_downcast::<gtk4::Box>().unwrap();
    pane.remove(&overlay);
    overlay
}

#[test]
fn l31_edit_b_05_narrow_reading_and_editing() {
    gtk_test("EB-05", |_| {
        crate::platform::style::install_css();
        let long_list =
            "A long nested list item that wraps across several narrow lines. ".repeat(4);
        let wide_math = "a + b + c + d + e + f + g + h + i + j + k + l + m + n + o + p + q + r + s + t + u + v + w + x + y + z + a + b + c + d + e + f + g + h";
        let narrow_doc = format!(
            "# Narrow doc\n\nAnchor paragraph.\n\n- level zero\n    - level one\n        - level two\n            - level three\n                - {long_list}\n\nWide inline math ${wide_math}$ tail.\n\n![[Other]]\n\n```mermaid\nflowchart LR\n    A --> B\n```\n\n| A | B |\n| --- | --- |\n| a | b |\n\nTail paragraph.\n"
        );
        let editor = Editor::new(NOTE, &narrow_doc);
        let edit_overlay = take_edit_overlay(&editor.host);
        editor.win.inner.window.set_visible(false);
        let window = gtk4::Window::builder()
            .default_width(760)
            .default_height(600)
            .child(&edit_overlay)
            .build();
        editor.scrolled.set_overlay_scrolling(true);
        window.present();
        assert!(wait_until(900, || editor.host.width() == 760));
        assert_eq!(editor.view.left_margin(), 24);
        assert_eq!(editor.blocks.effective_column_width(0.0), 712.0);
        assert!(wait_until(5000, || {
            let snaps = editor.blocks.debug_snapshots();
            snaps
                .iter()
                .filter(|s| s.kind == EditBlockKind::Table)
                .count()
                == 1
                && snaps
                    .iter()
                    .filter(|s| s.kind == EditBlockKind::Mermaid)
                    .count()
                    == 1
                && !editor.blocks.embed_cards().is_empty()
                && snaps
                    .iter()
                    .filter(|s| s.kind == EditBlockKind::Table || s.kind == EditBlockKind::Mermaid)
                    .all(|s| s.folded && s.mounted && s.pos.is_some())
        }));
        pump(160);

        let anchor_line = editor.line("Anchor paragraph.");
        let mut anchor_it = editor.iter(anchor_line);
        anchor_it.forward_to_line_end();
        editor.buffer.place_cursor(&anchor_it);
        pump(100);

        let list_line = editor.line("                - A long nested list item");
        let list_tags_wide = live_list_tags_at(&editor, list_line);
        assert!(
            !list_tags_wide.is_empty(),
            "list hanging tag must be active at 760 px"
        );
        assert_list_wrapped_alignment(&editor, "A long nested list item");
        let math_line = editor.line("Wide inline math");
        let math_tag_wide = line_tag_i32(&editor, math_line, "live_math_w_")
            .expect("inline math slot tag at 760 px");
        assert!(
            math_tag_wide > 196,
            "wide inline math must exceed the narrow cap at 760 px: {math_tag_wide}"
        );

        let caret = editor.cursor().offset();
        reset_math_slot_width_probe_for_test();
        // 连续拖拽缩放（每步 20px）：真实侧栏/窗口拖动路径，全程不移动光标
        let mut step_width = 760;
        loop {
            step_width = (step_width - 20).max(260);
            window.set_default_size(step_width, 600);
            assert!(wait_until(1200, || editor.host.width() == step_width));
            if step_width == 260 {
                break;
            }
            pump(12);
        }
        assert!(wait_until(1800, || {
            editor.host.width() == 260
                && editor.blocks.effective_column_width(0.0) == 212.0
                && editor
                    .blocks
                    .block_slots()
                    .iter()
                    .all(|(_, slot)| !slot.is_visible() || slot.width() <= 212)
        }));
        pump(180);
        assert_eq!(
            editor.cursor().offset(),
            caret,
            "resizing to 260 px must not move the cursor"
        );
        assert_eq!(
            (editor.view.left_margin(), editor.view.right_margin()),
            (24, 24)
        );
        for (kind, slot) in editor.blocks.block_slots() {
            if slot.is_visible() && slot.is_mapped() {
                assert!(slot.width() <= 212, "{kind:?} width={}", slot.width());
            }
        }

        let list_tags_narrow = live_list_tags_at(&editor, list_line);
        assert!(
            !list_tags_narrow.is_empty(),
            "list hanging tag must remain active at 260 px"
        );
        assert_ne!(
            list_tags_narrow,
            list_tags_wide,
            "nested list hanging indent tag must be updated for 212 px content width (host={} view={} margins={}/{} col={})",
            editor.host.width(),
            editor.view.width(),
            editor.view.left_margin(),
            editor.view.right_margin(),
            editor.blocks.effective_column_width(0.0)
        );
        assert_list_wrapped_alignment(&editor, "A long nested list item");

        let math_clamped = wait_until(1500, || {
            let width = last_math_slot_width_for_test();
            width > 0 && width <= 196
        });
        assert!(
            math_clamped,
            "inline math slot width must be clamped to <=196 px, got {} (host={} view={} margins={}/{})",
            last_math_slot_width_for_test(),
            editor.host.width(),
            editor.view.width(),
            editor.view.left_margin(),
            editor.view.right_margin()
        );
        let math_tag_narrow = line_tag_i32(&editor, math_line, "live_math_w_")
            .expect("inline math slot tag at 260 px");
        assert!(
            math_tag_narrow <= 196,
            "inline math applied tag must fit <=196 px, got {math_tag_narrow}"
        );

        assert!(wait_until(1200, || {
            !editor.blocks.embed_cards().is_empty()
                && editor
                    .blocks
                    .embed_cards()
                    .iter()
                    .all(|card| card.widget().width() > 0 && card.widget().width() <= 212)
        }));
        for card in editor.blocks.embed_cards() {
            assert!(
                card.widget().width() <= 212,
                "embed card width={}",
                card.widget().width()
            );
        }
        assert!(wait_until(1200, || {
            !editor.blocks.diagram_cards().is_empty()
                && editor
                    .blocks
                    .diagram_cards()
                    .iter()
                    .all(|card| card.widget().width() > 0 && card.widget().width() <= 212)
        }));
        for card in editor.blocks.diagram_cards() {
            assert!(
                card.widget().width() <= 212,
                "diagram card width={}",
                card.widget().width()
            );
        }

        let table_line = editor
            .blocks
            .debug_snapshots()
            .into_iter()
            .find(|s| s.kind == EditBlockKind::Table)
            .map(|s| s.first_line as i32)
            .unwrap();
        editor.scroll_to(table_line);
        pump(120);
        assert!(
            editor.blocks.activate_table_cell_by_table_index(0, 1, 0),
            "table cell activation must succeed at 260 px"
        );
        assert!(wait_until(1800, || {
            editor
                .blocks
                .table_action_bar()
                .is_some_and(|bar| bar.is_visible() && bar.widget().width() > 0)
        }));
        let bar = editor.blocks.table_action_bar().unwrap();
        let bounds = bar
            .widget()
            .compute_bounds(&edit_overlay)
            .expect("bar bounds in edit overlay");
        assert_eq!(
            bar.widget().orientation(),
            gtk4::Orientation::Vertical,
            "floating table bar must switch to compact layout at 260 px"
        );
        assert!(
            f64::from(bounds.width()) <= 260.0
                && f64::from(bounds.x()) >= -0.5
                && f64::from(bounds.x()) + f64::from(bounds.width()) <= 260.5,
            "table floating bar must stay within 260 px overlay: x={} w={}",
            bounds.x(),
            bounds.width()
        );

        window.destroy();
        pump(35);

        // LinkCompletion popup opened at 760 px stays within the 260 px overlay without moving the cursor.
        {
            let overlay = gtk4::Overlay::new();
            let buffer = gtk4::TextBuffer::new(None);
            let view = gtk4::TextView::with_buffer(&buffer);
            view.set_editable(true);
            overlay.set_child(Some(&view));
            let window = gtk4::Window::builder()
                .default_width(760)
                .default_height(400)
                .child(&overlay)
                .build();
            let completion = crate::editor::LinkCompletion::new();
            let comp_tmp = tempfile::tempdir().unwrap();
            let comp_vault = comp_tmp.path().join("vault");
            std::fs::create_dir_all(&comp_vault).unwrap();
            let long_note_name = "Very_long_note_title_that_should_ellipsize_inside_narrow_completion_panels_0123456789_abcdefghijklmnopqrstuvwxyz.md";
            std::fs::write(comp_vault.join(long_note_name), "# Long\n").unwrap();
            let comp_core = WorkspaceCore::in_directories(
                comp_tmp
                    .path()
                    .join("config")
                    .to_string_lossy()
                    .into_owned(),
                comp_tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let comp_handle = comp_core
                .open_vault(comp_vault.to_string_lossy().into_owned())
                .unwrap();
            comp_handle.update_search_index(vec![long_note_name.into()], vec![]);
            completion.set_handle(comp_handle);
            completion.bind(&view, &buffer, &overlay);
            window.present();
            assert!(wait_until(1500, || {
                view.is_mapped() && view.has_focus()
            }));
            buffer.insert_at_cursor("[[V");
            assert!(
                wait_until(2500, || {
                    completion.item_count() > 0
                        && completion.is_popup_visible()
                        && completion.popover_layout_for_test().is_some_and(
                            |(margin_start, width, overlay_w)| {
                                overlay_w == 760
                                    && margin_start >= 0
                                    && width > 0
                                    && width <= overlay_w.min(320)
                                    && margin_start + width <= overlay_w
                            },
                        )
                        && completion.popover_horizontal_bounds_for_test().is_some_and(
                            |(x, width, overlay_w)| {
                                width <= 320.0
                                    && x >= -0.5
                                    && x + width <= f64::from(overlay_w) + 0.5
                            },
                        )
                }),
                "completion popup must fit at 760 px with the 320 px cap: items={} visible={} layout={:?} bounds={:?}",
                completion.item_count(),
                completion.is_popup_visible(),
                completion.popover_layout_for_test(),
                completion.popover_horizontal_bounds_for_test()
            );
            let wide_width = completion
                .popover_layout_for_test()
                .map(|(_, width, _)| width)
                .unwrap();
            assert!(
                (260..=320).contains(&wide_width),
                "wide column must keep the <=320 px completion width cap, got {wide_width}"
            );
            let caret = buffer.iter_at_mark(&buffer.get_insert()).offset();
            window.set_default_size(260, 400);
            let popup_narrow = wait_until(2000, || {
                completion.popover_layout_for_test().is_some_and(
                    |(margin_start, width, overlay_w)| {
                        overlay_w == 260
                            && margin_start >= 0
                            && width > 0
                            && width <= overlay_w.min(320)
                            && margin_start + width <= overlay_w
                    },
                ) && completion.popover_horizontal_bounds_for_test().is_some_and(
                    |(x, width, _overlay_w)| width <= 260.0 && x >= -0.5 && x + width <= 260.5,
                )
            });
            assert!(
                popup_narrow,
                "completion popup must fit within the 260 px column: layout={:?} bounds={:?} overlay_w={} panel_visible={} focused={}",
                completion.popover_layout_for_test(),
                completion.popover_horizontal_bounds_for_test(),
                overlay.width(),
                completion.is_popup_visible(),
                view.has_focus()
            );
            assert_eq!(buffer.iter_at_mark(&buffer.get_insert()).offset(), caret);
            completion.teardown();
            window.destroy();
            pump(35);
        }

        let reading = crate::platform::HortusReadingViewport::new();
        let content = gtk4::DrawingArea::new();
        reading.set_child(Some(&content));
        let window = gtk4::Window::builder()
            .default_width(260)
            .default_height(600)
            .child(&reading)
            .build();
        window.present();
        assert!(wait_until(700, || reading.last_allocated_width() == 212));
        assert_eq!(content.width(), 212);
        window.destroy();
        pump(35);
        eprintln!(
            "EB-05 list/math/embed/diagram/completion/table-bar all fit 260 px; reading and editor content widths are 212 px"
        );
    });
}

#[test]
fn l31_edit_b_06_two_visible_hosts() {
    gtk_test("EB-06", |_| {
        let editor = Editor::new(NOTE, &note_text());
        let root = editor.win.inner.state.borrow().tabs[NOTE]
            .vault_root
            .clone();
        std::fs::write(std::path::Path::new(&root).join("Other.md"), note_text()).unwrap();
        editor.win.inner.open_note_at("Other.md", None);
        assert!(wait_until(2700, || {
            editor.win.inner.state.borrow().tabs["Other.md"].source_loaded
        }));
        let (right_host, right_scrolled) = {
            let st = editor.win.inner.state.borrow();
            (
                st.tabs["Other.md"].edit_host.clone(),
                st.tabs["Other.md"].edit_scrolled.clone(),
            )
        };
        let rows = gtk4::Box::new(gtk4::Orientation::Horizontal, 40);
        let left = take_edit_overlay(&editor.host);
        let right = take_edit_overlay(&right_host);
        editor.scrolled.set_overlay_scrolling(true);
        right_scrolled.set_overlay_scrolling(true);
        rows.set_homogeneous(true);
        left.set_vexpand(true);
        right.set_vexpand(true);
        rows.append(&left);
        rows.append(&right);
        let window = gtk4::Window::builder()
            .default_width(560)
            .default_height(640)
            .child(&rows)
            .build();
        window.present();
        assert!(wait_until(600, || editor.host.width() == 260
            && right_host.width() == 260));
        let block = editor.snapshots(EditBlockKind::CodeBlock)[0].clone();
        editor.scroll_to(block.first_line as i32);
        assert!(
            editor
                .blocks
                .activate_code_block_at_line(block.first_line, Some(0), false)
        );
        let inner = editor
            .blocks
            .active_code_editor_for_test()
            .unwrap()
            .card()
            .text_view()
            .clone();
        inner.emit_by_name::<()>("preedit-changed", &[&"中"]);
        assert!(editor.blocks.is_inline_preedit_active());
        let both = HashSet::from([NOTE.to_string(), "Other.md".to_string()]);
        editor.win.inner.sync_tab_editor_visibility(&both);
        assert!(editor.blocks.is_code_editing() && editor.blocks.is_inline_preedit_active());
        let before = editor.scrolled.vadjustment().value();
        right_scrolled.vadjustment().set_value(280.0);
        right_scrolled.set_kinetic_scrolling(false);
        pump(180);
        let drift = editor.scrolled.vadjustment().value() - before;
        assert!(drift.abs() <= 1.0);
        assert!(editor.blocks.is_inline_preedit_active());
        inner.emit_by_name::<()>("preedit-changed", &[&""]);
        window.destroy();
        pump(35);
        eprintln!("EB-06 two 260 px hosts, left scroll drift={drift:.1} px");
    });
}
