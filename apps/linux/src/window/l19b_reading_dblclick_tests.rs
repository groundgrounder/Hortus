// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L19b A2 窗口级专项回归测试（真实 X11/XTest 阅读态全元素双击精准路由与 Decision 1A / Embed 隔离）。

use crate::editor::l19a_xtest_helper::{GtkLogGuard, XTestClient};
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::i18n::{Key, tr};
use crate::reading::surface::ReadingSegment;
use crate::window::audit_l17b_lifecycle_tests::{TestWindowHarness, pump_ms, pump_until};
use crate::window::reading_dblclick::{
    map_display_char_to_source_byte, resolve_code_block_fallback_source_char,
    resolve_table_fallback_source_char,
};
use gtk4::graphene;
use gtk4::prelude::*;

pub(crate) fn make_test_png_48x48() -> Vec<u8> {
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 48, 48).unwrap();
    let cr = cairo::Context::new(&surface).unwrap();
    cr.set_source_rgb(0.25, 0.55, 0.85);
    let _ = cr.paint();
    drop(cr);
    let mut out = Vec::new();
    surface.write_to_png(&mut out).unwrap();
    out
}

pub(crate) fn find_descendant_button_with_label(
    root: &gtk4::Widget,
    label: &str,
) -> Option<gtk4::Button> {
    if let Ok(btn) = root.clone().downcast::<gtk4::Button>() {
        let mut stack = vec![btn.clone().upcast::<gtk4::Widget>()];
        while let Some(w) = stack.pop() {
            if let Ok(lbl) = w.clone().downcast::<gtk4::Label>()
                && lbl.text().as_str() == label
            {
                return Some(btn);
            }
            let mut ch = w.first_child();
            while let Some(c) = ch {
                stack.push(c.clone());
                ch = c.next_sibling();
            }
        }
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find_descendant_button_with_label(&c, label) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

pub(crate) fn find_descendant_popover(root: &gtk4::Widget) -> Option<gtk4::Popover> {
    if let Ok(pop) = root.clone().downcast::<gtk4::Popover>()
        && pop.is_visible()
    {
        return Some(pop);
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find_descendant_popover(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

pub(crate) fn find_text_point_for_substring(
    tv: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    needle: &str,
) -> Option<(f32, f32)> {
    let text = buf
        .slice(&buf.start_iter(), &buf.end_iter(), true)
        .to_string();
    let byte_pos = text.find(needle)?;
    let char_off = text[..byte_pos].chars().count() as i32;
    let iter = buf.iter_at_offset(char_off);
    let rect = tv.iter_location(&iter);
    let (wx, wy) = tv.buffer_to_window_coords(
        gtk4::TextWindowType::Widget,
        rect.x() + (rect.width().max(6) / 2),
        rect.y() + (rect.height().max(8) / 2),
    );
    Some((wx as f32, wy as f32))
}

pub(crate) fn scroll_reading_widget_into_middle(
    scrolled: &gtk4::ScrolledWindow,
    widget: &gtk4::Widget,
    local_y: f32,
) {
    if let Some(pt) = widget.compute_point(scrolled, &graphene::Point::new(0.0, local_y)) {
        let adj = scrolled.vadjustment();
        let cur = adj.value();
        let page = adj.page_size().max(240.0);
        let max_y = (adj.upper() - page).max(0.0);
        adj.set_value((cur + f64::from(pt.y()) - page * 0.4).clamp(0.0, max_y));
    }
}

pub(crate) fn current_edit_cursor_line_text(
    h: &TestWindowHarness,
    path: &str,
) -> (usize, usize, String) {
    let st = h.win.inner.state.borrow();
    let tab = st.tabs.get(path).unwrap();
    let buf = &tab.edit_buffer;
    let it = buf.iter_at_mark(&buf.get_insert());
    let line = it.line().max(0) as usize;
    let col = it.line_offset().max(0) as usize;
    let line_start = buf.iter_at_line(line as i32).unwrap();
    let mut line_end = line_start;
    if !line_end.ends_line() {
        let _ = line_end.forward_to_line_end();
    }
    let text = buf.text(&line_start, &line_end, true).to_string();
    (line, col, text)
}

pub(crate) fn wait_tab_editing(h: &TestWindowHarness, path: &str) {
    assert!(pump_until(3000, || {
        h.win
            .inner
            .state
            .borrow()
            .tabs
            .get(path)
            .is_some_and(|t| t.editing)
    }));
    pump_ms(120);
}

pub(crate) fn switch_back_to_reading(h: &TestWindowHarness, path: &str) {
    let is_editing = h
        .win
        .inner
        .state
        .borrow()
        .tabs
        .get(path)
        .is_some_and(|t| t.editing);
    if is_editing {
        h.win.inner.switch_edit_mode();
        assert!(pump_until(3000, || {
            h.win
                .inner
                .state
                .borrow()
                .tabs
                .get(path)
                .is_some_and(|t| !t.editing && t.reading_loaded)
        }));
        // Allow the replaced reading surface and its scrolling gizmos to complete one
        // allocation cycle before the next XTest target is resolved.
        pump_ms(320);
    }
}

/// 纯函数单测：验证中文/emoji 精确映射、粗体/高亮/列表剥离回推、代码块与表格源码降级映射。
#[test]
fn l19b_unit_prose_and_fallback_mapping() {
    let plain = "你好🎉世界";
    let b_world = map_display_char_to_source_byte(plain, 3, plain, 100);
    assert_eq!(&plain[(b_world - 100) as usize..], "世界");

    let src_bold = "**粗体🎉文字**";
    let b_char = map_display_char_to_source_byte("粗体🎉文字", 2, src_bold, 50);
    assert_eq!(&src_bold[(b_char - 50) as usize..], "🎉文字**");

    let src_hl = "==高亮目标==";
    let b_hl = map_display_char_to_source_byte("高亮目标", 2, src_hl, 20);
    assert_eq!(&src_hl[(b_hl - 20) as usize..], "目标==");

    let src_list = "  - 嵌套列表项";
    let b_list = map_display_char_to_source_byte("◦ 嵌套列表项", 4, src_list, 10);
    assert_eq!(&src_list[(b_list - 10) as usize..], "列表项");

    let fenced_doc = "前文\n```rust\nlet a = 1;\nlet b = 2;\n```\n";
    let f_start = fenced_doc.find("```rust").unwrap();
    let body_off = "let a = 1;\nlet ".chars().count();
    let mapped_char = resolve_code_block_fallback_source_char(
        fenced_doc,
        f_start,
        fenced_doc.len() - 1,
        Some(body_off),
    );
    let byte_at_char = fenced_doc.char_indices().nth(mapped_char).unwrap().0;
    assert!(fenced_doc[byte_at_char..].starts_with("b = 2;"));

    let indent_doc = "前文\n\n    alpha = 1\n    beta = 2\n";
    let i_start = indent_doc.find("    alpha").unwrap();
    let ind_off = "alpha = 1\nbe".chars().count();
    let ind_char = resolve_code_block_fallback_source_char(
        indent_doc,
        i_start,
        indent_doc.len(),
        Some(ind_off),
    );
    let ind_byte = indent_doc.char_indices().nth(ind_char).unwrap().0;
    assert!(indent_doc[ind_byte..].starts_with("ta = 2"));

    let tbl_doc = "前文\n\n| H1 | H2 |\n| --- | --- |\n| R1C0 | R1C1 |\n| R2C0 | R2C1 |\n";
    let t_start = tbl_doc.find("| H1").unwrap();
    let r0_ch = resolve_table_fallback_source_char(tbl_doc, t_start, 0);
    let r2_ch = resolve_table_fallback_source_char(tbl_doc, t_start, 2);
    assert!(tbl_doc[tbl_doc.char_indices().nth(r0_ch).unwrap().0..].starts_with("| H1 | H2 |"));
    assert!(tbl_doc[tbl_doc.char_indices().nth(r2_ch).unwrap().0..].starts_with("| R2C0 | R2C1 |"));
}

/// A2-①/②/⑥：真实 X11/XTest 双击阅读态 Frontmatter、标题、中文/粗体/高亮/emoji、列表、引用、
/// 行内公式 `$...$`、块级公式 `$$...$$`、水平分隔线及 Mermaid（含单点折叠隔离验证）。
#[test]
fn l19b_a2_prose_inline_math_and_source_blocks_xtest() {
    run_on_gtk_test_thread("l19b_a2_prose_inline_math_and_source_blocks_xtest", || {
        let log_guard = GtkLogGuard::install();
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let md = "\
---
title: 阅读态全元素测试
tags: [l19b]
---

## 标题定位章节

这里包含 **粗体中文🎉标记** 与 ==高亮段落== 正文。

- 一级列表项
  - 二级嵌套列表目标

> 这是一段引用内容测试。

行内公式前后 $E = mc^2$ 结尾文本。

$$
a^2 + b^2 = c^2
$$

---

```mermaid
mindmap
  root((核心架构))
    BranchA
      Leaf1
      Leaf2
    BranchB
      Leaf3
```

末尾收尾段落。
";
        std::fs::write(vault.join("elements.md"), md).unwrap();

        TestWindowHarness::run_with_vault(&vault, move |h| {
            let h = &h;
            h.win.inner.window.set_default_size(1080, 960);
            pump_ms(120);
            let mut xtest = XTestClient::connect();
            h.win.inner.open_note_at("elements.md", None);
            assert!(pump_until(5000, || {
                h.win
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get("elements.md")
                    .is_some_and(|t| t.reading_loaded && t.source_loaded && t.reading.is_some())
            }));
            pump_ms(160);

            let get_reading = || {
                let st = h.win.inner.state.borrow();
                let tab = st.tabs.get("elements.md").unwrap();
                (tab.reading.clone().unwrap(), tab.reading_scrolled.clone())
            };

            // 1. Frontmatter 条
            {
                let (surface, scrolled) = get_reading();
                let ReadingSegment::Text(t) = &surface.segments[0] else {
                    panic!("expected initial text segment");
                };
                let (lx, ly) = find_text_point_for_substring(
                    &t.view,
                    &t.buffer,
                    tr(Key::ReadingPropertiesLabel),
                )
                .expect("frontmatter bar");
                scroll_reading_widget_into_middle(&scrolled, t.view.upcast_ref(), ly);
                pump_ms(60);
                let (rx, ry) = xtest.widget_point_to_root(&t.view, lx, ly);
                xtest.double_click_at(rx, ry, pump_ms);
                wait_tab_editing(h, "elements.md");
                let (line, _, text) = current_edit_cursor_line_text(h, "elements.md");
                assert_eq!((line, text.as_str()), (0, "---"));
            }
            switch_back_to_reading(h, "elements.md");

            // 2. 标题、粗体中文/emoji、高亮、多级列表、引用
            for (needle, expected_sub) in [
                ("标题定位章节", "## 标题定位章节"),
                ("🎉标记", "**粗体中文🎉标记**"),
                ("高亮段落", "==高亮段落=="),
                ("二级嵌套列表目标", "  - 二级嵌套列表目标"),
                ("引用内容测试", "> 这是一段引用内容测试。"),
            ] {
                let (surface, scrolled) = get_reading();
                let (tv, lx, ly) = surface
                    .segments
                    .iter()
                    .find_map(|seg| match seg {
                        ReadingSegment::Text(t) => {
                            find_text_point_for_substring(&t.view, &t.buffer, needle)
                                .map(|(x, y)| (t.view.clone(), x, y))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing reading text {needle:?}"));
                scroll_reading_widget_into_middle(&scrolled, tv.upcast_ref(), ly);
                pump_ms(60);
                let (rx, ry) = xtest.widget_point_to_root(&tv, lx, ly);
                xtest.double_click_at(rx, ry, pump_ms);
                wait_tab_editing(h, "elements.md");
                let (_, _, line_text) = current_edit_cursor_line_text(h, "elements.md");
                assert!(
                    line_text.contains(expected_sub),
                    "needle={needle:?} got {line_text:?}"
                );
                switch_back_to_reading(h, "elements.md");
            }

            // 3. 行内数学公式 `$E = mc^2$`
            {
                let (surface, scrolled) = get_reading();
                let (tv, lx, ly) = surface
                    .segments
                    .iter()
                    .find_map(|seg| match seg {
                        ReadingSegment::Text(t) => {
                            find_text_point_for_substring(&t.view, &t.buffer, "\u{fffc}")
                                .map(|(x, y)| (t.view.clone(), x, y))
                        }
                        _ => None,
                    })
                    .expect("inline math anchor");
                scroll_reading_widget_into_middle(&scrolled, tv.upcast_ref(), ly);
                pump_ms(60);
                let (rx, ry) = xtest.widget_point_to_root(&tv, lx, ly);
                xtest.double_click_at(rx, ry, pump_ms);
                wait_tab_editing(h, "elements.md");
                let (_, col, line_text) = current_edit_cursor_line_text(h, "elements.md");
                let expected_col = line_text[..line_text.find("$E = mc^2$").unwrap()]
                    .chars()
                    .count();
                assert_eq!(col, expected_col);
            }
            switch_back_to_reading(h, "elements.md");

            // 4. 块级公式 `$$`
            {
                let (surface, scrolled) = get_reading();
                let math_w = surface
                    .segments
                    .iter()
                    .find_map(|s| match s {
                        ReadingSegment::DisplayMath { math, .. } => Some(math.widget().clone()),
                        _ => None,
                    })
                    .expect("DisplayMath");
                scroll_reading_widget_into_middle(&scrolled, &math_w, 10.0);
                pump_ms(60);
                let (rx, ry) = xtest.widget_point_to_root(
                    &math_w,
                    (math_w.width() as f32 * 0.5).max(12.0),
                    (math_w.height() as f32 * 0.5).max(8.0),
                );
                xtest.double_click_at(rx, ry, pump_ms);
                wait_tab_editing(h, "elements.md");
                assert!(
                    current_edit_cursor_line_text(h, "elements.md")
                        .2
                        .starts_with("$$")
                );
            }
            switch_back_to_reading(h, "elements.md");

            // 5. 水平分隔线 `---`
            {
                let (surface, scrolled) = get_reading();
                let hr_w = surface
                    .segments
                    .iter()
                    .find_map(|s| match s {
                        ReadingSegment::Hr { root, .. } => {
                            Some(root.clone().upcast::<gtk4::Widget>())
                        }
                        _ => None,
                    })
                    .expect("Hr");
                scroll_reading_widget_into_middle(&scrolled, &hr_w, 10.0);
                pump_ms(60);
                let (rx, ry) = xtest.widget_point_to_root(
                    &hr_w,
                    (hr_w.width() as f32 * 0.5).max(16.0),
                    (hr_w.height() as f32 * 0.5).max(4.0),
                );
                xtest.double_click_at(rx, ry, pump_ms);
                wait_tab_editing(h, "elements.md");
                let (line, _, text) = current_edit_cursor_line_text(h, "elements.md");
                assert!(line > 5 && text == "---", "got L{line} {text:?}");
            }
            switch_back_to_reading(h, "elements.md");

            // 6. Mermaid：单点折叠、双击折叠节点不误切编辑且不连折两次、双击空白区切编辑
            {
                let (surface, scrolled) = get_reading();
                let diag_card = surface
                    .segments
                    .iter()
                    .find_map(|s| match s {
                        ReadingSegment::Diagram { card, .. } => Some(card.clone()),
                        _ => None,
                    })
                    .expect("DiagramCard");
                let diag_w = diag_card.widget().clone();
                scroll_reading_widget_into_middle(&scrolled, &diag_w, 20.0);
                pump_ms(80);
                if let Some((nx, ny)) = diag_card.first_collapsible_node_point_in_root() {
                    let (rx, ry) = xtest.widget_point_to_root(&diag_w, nx as f32, ny as f32);
                    xtest.click_at(rx, ry, pump_ms);
                    assert!(pump_until(2000, || !diag_card
                        .collapsed_node_ids_for_test()
                        .is_empty()));
                    assert!(
                        !h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("elements.md")
                            .unwrap()
                            .editing
                    );

                    let before = diag_card.collapsed_node_ids_for_test();
                    // 等待超过 GTK 默认 400ms 双击窗口，确保下一次双击从 n_press==1 开始计次
                    pump_ms(450);
                    if let Some((nx2, ny2)) = diag_card.first_collapsible_node_point_in_root() {
                        let (rx2, ry2) =
                            xtest.widget_point_to_root(&diag_w, nx2 as f32, ny2 as f32);
                        xtest.double_click_at(rx2, ry2, pump_ms);
                        pump_ms(450);
                        assert!(
                            !h.win
                                .inner
                                .state
                                .borrow()
                                .tabs
                                .get("elements.md")
                                .unwrap()
                                .editing,
                            "double-clicking collapsible node at ({nx2:.1},{ny2:.1}) must NOT switch to edit"
                        );
                        assert_ne!(diag_card.collapsed_node_ids_for_test(), before);
                    }
                }
                scroll_reading_widget_into_middle(&scrolled, &diag_w, 12.0);
                pump_ms(80);
                let (rx, ry) = xtest.widget_point_to_root(&diag_w, 8.0, 8.0);
                xtest.double_click_at(rx, ry, pump_ms);
                wait_tab_editing(h, "elements.md");
                assert!(
                    current_edit_cursor_line_text(h, "elements.md")
                        .2
                        .starts_with("```mermaid")
                );
            }
        });
        log_guard.assert_zero_warnings("l19b_a2_prose_inline_math_and_source_blocks_xtest");
    });
}

/// A2-③/④：围栏代码块直达原位编辑器（正文/顶栏/复制按钮隔离）、4 空格缩进降级、表格直达 `(2, 1)` 单元格。
#[test]
fn l19b_a2_code_block_and_table_inline_activation_xtest() {
    run_on_gtk_test_thread(
        "l19b_a2_code_block_and_table_inline_activation_xtest",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let md = "\
# 代码与表格双击直达

首段介绍文字。

```rust
fn first_line() -> i32 { 1 }
fn second_target_line() -> i32 { 42 }
fn third_line() -> i32 { 99 }
```

中间分隔段落。

    indented_first = 10
    indented_second_target = 20

| 列零 | 列一 | 列二 |
| --- | --- | --- |
| R1C0 | R1C1 | R1C2 |
| R2C0 | R2C1目标 | R2C2 |

结尾段落。
";
            std::fs::write(vault.join("code_table.md"), md).unwrap();

            TestWindowHarness::run_with_vault(&vault, move |h| {
                let h = &h;
                let mut xtest = XTestClient::connect();
                h.win.inner.open_note_at("code_table.md", None);
                assert!(pump_until(5000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("code_table.md")
                        .is_some_and(|t| t.reading_loaded && t.source_loaded && t.reading.is_some())
                }));
                pump_ms(160);

                // 1. 复制按钮纯单击 + 正文第 2 行双击直达原位卡
                {
                    let (card, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("code_table.md").unwrap();
                        let c = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::CodeBlock { card, .. }
                                    if card.language() == Some("rust") =>
                                {
                                    Some(card.clone())
                                }
                                _ => None,
                            })
                            .expect("rust CodeBlockCard");
                        (c, tab.reading_scrolled.clone())
                    };
                    scroll_reading_widget_into_middle(&scrolled, card.widget(), 12.0);
                    pump_ms(60);
                    let copy_btn = card.tools_box().first_child().expect("copy button");
                    let (rx, ry) = xtest.widget_point_to_root(
                        &copy_btn,
                        (copy_btn.width() as f32 * 0.5).max(4.0),
                        (copy_btn.height() as f32 * 0.5).max(4.0),
                    );
                    xtest.click_at(rx, ry, pump_ms);
                    pump_ms(450);
                    assert!(
                        !h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("code_table.md")
                            .unwrap()
                            .editing
                    );

                    let tv = card.text_view().clone();
                    let buf = card.buffer().clone();
                    let (lx, ly) =
                        find_text_point_for_substring(&tv, &buf, "second_target_line").unwrap();
                    let (rx2, ry2) = xtest.widget_point_to_root(&tv, lx, ly);
                    xtest.double_click_at(rx2, ry2, pump_ms);
                    assert!(
                        pump_until(3000, || {
                            h.win
                                .inner
                                .state
                                .borrow()
                                .tabs
                                .get("code_table.md")
                                .is_some_and(|t| {
                                    t.editing && t.live_preview_blocks.is_code_editing()
                                })
                        }),
                        "code block double-click must activate InlineCodeBlockEditor"
                    );
                    pump_ms(120);
                    let (has_focus, cursor_line) = {
                        let st = h.win.inner.state.borrow();
                        let ed = st
                            .tabs
                            .get("code_table.md")
                            .unwrap()
                            .live_preview_blocks
                            .active_code_editor_for_test()
                            .expect("active code editor");
                        let cur = ed
                            .card()
                            .buffer()
                            .iter_at_mark(&ed.card().buffer().get_insert());
                        (ed.card().text_view().has_focus(), cur.line())
                    };
                    assert!(has_focus, "InlineCodeBlockEditor must hold focus");
                    assert_eq!(
                        cursor_line, 1,
                        "cursor must land on line 1 (2nd code line), not 0"
                    );
                }
                switch_back_to_reading(h, "code_table.md");

                // 2. 代码卡顶栏非按钮区双击 -> 偏移 0 进入原位卡
                {
                    let (card, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("code_table.md").unwrap();
                        let c = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::CodeBlock { card, .. }
                                    if card.language() == Some("rust") =>
                                {
                                    Some(card.clone())
                                }
                                _ => None,
                            })
                            .unwrap();
                        (c, tab.reading_scrolled.clone())
                    };
                    scroll_reading_widget_into_middle(&scrolled, card.widget(), 8.0);
                    pump_ms(60);
                    let header = card.widget().first_child().unwrap();
                    let (rx, ry) = xtest.widget_point_to_root(
                        &header,
                        24.0,
                        (header.height() as f32 * 0.5).max(4.0),
                    );
                    xtest.double_click_at(rx, ry, pump_ms);
                    assert!(pump_until(3000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("code_table.md")
                            .is_some_and(|t| t.editing && t.live_preview_blocks.is_code_editing())
                    }));
                    pump_ms(100);
                    let off = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("code_table.md")
                        .unwrap()
                        .live_preview_blocks
                        .active_code_editor_for_test()
                        .unwrap()
                        .selection_char_offsets()
                        .0;
                    assert_eq!(off, 0);
                }
                switch_back_to_reading(h, "code_table.md");

                // 3. 4 空格缩进代码块 -> 安全降级定位至精确源码行
                {
                    let (card, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("code_table.md").unwrap();
                        let c = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::CodeBlock { card, .. }
                                    if card.language().is_none() =>
                                {
                                    Some(card.clone())
                                }
                                _ => None,
                            })
                            .unwrap();
                        (c, tab.reading_scrolled.clone())
                    };
                    let tv = card.text_view().clone();
                    let buf = card.buffer().clone();
                    let (lx, ly) =
                        find_text_point_for_substring(&tv, &buf, "indented_second_target").unwrap();
                    scroll_reading_widget_into_middle(&scrolled, tv.upcast_ref(), ly);
                    pump_ms(60);
                    let (rx, ry) = xtest.widget_point_to_root(&tv, lx, ly);
                    xtest.double_click_at(rx, ry, pump_ms);
                    wait_tab_editing(h, "code_table.md");
                    pump_ms(80);
                    assert!(
                        !h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("code_table.md")
                            .unwrap()
                            .live_preview_blocks
                            .is_code_editing()
                    );
                    assert!(
                        current_edit_cursor_line_text(h, "code_table.md")
                            .2
                            .contains("indented_second_target")
                    );
                }
                switch_back_to_reading(h, "code_table.md");

                // 4. 表格单元格 `(2, 1)` 双击 -> 保持折叠为 EditableTableCard 并直接激活 `(2, 1)`
                {
                    let (frame, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("code_table.md").unwrap();
                        let f = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::Table { table, .. } => table
                                    .cells()
                                    .iter()
                                    .find(|c| c.row == 2 && c.col == 1)
                                    .map(|c| c.frame.clone()),
                                _ => None,
                            })
                            .expect("table cell (2, 1)");
                        (f, tab.reading_scrolled.clone())
                    };
                    scroll_reading_widget_into_middle(&scrolled, frame.upcast_ref(), 10.0);
                    pump_ms(60);
                    let (rx, ry) = xtest.widget_point_to_root(
                        &frame,
                        (frame.width() as f32 * 0.5).max(8.0),
                        (frame.height() as f32 * 0.5).max(8.0),
                    );
                    xtest.double_click_at(rx, ry, pump_ms);
                    assert!(pump_until(3000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("code_table.md")
                            .is_some_and(|t| t.editing && t.live_preview_blocks.is_table_editing())
                    }));
                    pump_ms(120);
                    let (coords, focused) = {
                        let st = h.win.inner.state.borrow();
                        let card = st
                            .tabs
                            .get("code_table.md")
                            .unwrap()
                            .live_preview_blocks
                            .active_table_card_for_test()
                            .unwrap();
                        (
                            card.active_coords(),
                            card.active_text_view().is_some_and(|tv| tv.has_focus()),
                        )
                    };
                    assert_eq!(coords, Some((2, 1)));
                    assert!(focused, "activated table cell TextView must hold focus");
                }
            });
            log_guard.assert_zero_warnings("l19b_a2_code_block_and_table_inline_activation_xtest");
        },
    );
}
