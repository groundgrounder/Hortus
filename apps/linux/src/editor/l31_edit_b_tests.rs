// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::l31_long_doc_stability_tests::*;
use super::live_preview_blocks::EditBlockKind;
use crate::core::Utf16Mapper;
use crate::core::text::EditOffsets;
use crate::window::mode_anchor::{EditAnchorMeasure, ModeSwitchAnchor};
use gtk4::prelude::*;
use std::collections::HashSet;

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
        let editor = Editor::new(NOTE, &content);
        editor.view.grab_focus();
        let completion = editor.win.inner.state.borrow().tabs[NOTE]
            .completion
            .clone();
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
        eprintln!(
            "EB-03 verified {} offsets and rejected stale completion",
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
        let editor = Editor::new(NOTE, &note_text());
        let edit_overlay = take_edit_overlay(&editor.host);
        let window = gtk4::Window::builder()
            .default_width(760)
            .default_height(600)
            .child(&edit_overlay)
            .build();
        editor.scrolled.set_overlay_scrolling(true);
        window.present();
        assert!(wait_until(700, || editor.host.width() == 760));
        assert_eq!(editor.view.left_margin(), 24);
        assert_eq!(editor.blocks.effective_column_width(0.0), 712.0);
        let caret = editor.cursor().offset();
        window.set_default_size(260, 600);
        assert!(wait_until(900, || editor.host.width() == 260
            && editor.blocks.effective_column_width(0.0) == 212.0
            && editor.blocks.block_slots().iter().all(|(_, slot)| {
                !slot.is_visible() || slot.width() <= 212
            })));
        assert_eq!(editor.cursor().offset(), caret);
        assert_eq!(
            (editor.view.left_margin(), editor.view.right_margin()),
            (24, 24)
        );
        for (kind, slot) in editor.blocks.block_slots() {
            if slot.is_visible() && slot.is_mapped() {
                assert!(slot.width() <= 212, "{kind:?} width={}", slot.width());
            }
        }
        window.destroy();
        pump(35);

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
        eprintln!("EB-05 allocated reading and editor content widths are both 212 px");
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
