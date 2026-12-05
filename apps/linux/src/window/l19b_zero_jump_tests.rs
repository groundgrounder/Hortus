// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L19b A3 窗口级专项回归测试：长文档中段零跳动（<= 2.0 px）、链接冲突防护、源码模式兼容与过时表面防护。

use crate::editor::l19a_xtest_helper::{GtkLogGuard, XTestClient};
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::reading::surface::ReadingSegment;
use crate::window::audit_l17b_lifecycle_tests::{TestWindowHarness, pump_ms, pump_until};
use crate::window::commands::WindowCommand;
use crate::window::l19b_reading_dblclick_tests::{
    current_edit_cursor_line_text, find_text_point_for_substring, make_test_png_48x48,
    scroll_reading_widget_into_middle, switch_back_to_reading, wait_tab_editing,
};
use crate::window::reading_dblclick::{ReadingDoubleClickRequest, ReadingDoubleClickTarget};
use gtk4::graphene;
use gtk4::prelude::*;

fn edit_cursor_viewport_y(h: &TestWindowHarness, path: &str) -> f64 {
    let st = h.win.inner.state.borrow();
    let tab = st.tabs.get(path).unwrap();
    let it = tab.edit_buffer.iter_at_mark(&tab.edit_buffer.get_insert());
    let r = tab.edit_view.iter_location(&it);
    let doc_y = f64::from(tab.edit_view.top_margin()) + f64::from(r.y());
    doc_y - tab.edit_scrolled.vadjustment().value()
}

/// A3：长文档中段实测 `viewport_offset_y` 漂移 `<= 2.0 px`（正文、代码块、表格、Mermaid、图片）、
/// 链接防误切、源码模式兼容、过时 surface/revision/切页防护及 teardown 零循环引用。
#[test]
fn l19b_a3_long_doc_zero_jump_links_source_mode_and_stale_guards_xtest() {
    run_on_gtk_test_thread(
        "l19b_a3_long_doc_zero_jump_links_source_mode_and_stale_guards_xtest",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("pic.png"), make_test_png_48x48()).unwrap();

            let mut md = String::from("# 长文档零跳动压测\n\n");
            for i in 1..=36 {
                md.push_str(&format!(
                    "前文占位段落编号 {i:02}：用于构造足够长的文档以便滚动至中段并避开顶部与底部贴边约束。\n\n"
                ));
            }
            md.push_str("## 中段目标章节\n\n");
            md.push_str("中段正文目标行含 [[未解析双链目标]] 与普通文字锚点。\n\n");
            md.push_str("```rust\nfn mid_code_a() -> i32 { 1 }\nfn mid_code_target() -> i32 { 2 }\nfn mid_code_c() -> i32 { 3 }\n```\n\n");
            md.push_str("| 名称 | 数值 |\n| --- | --- |\n| 第一行 | 100 |\n| 第二行 | 200 |\n\n");
            md.push_str("```mermaid\nflowchart LR\n  A --> B\n```\n\n");
            md.push_str("![中段图片](pic.png)\n\n");
            for i in 1..=36 {
                md.push_str(&format!(
                    "后文占位段落编号 {i:02}：确保文档中段双击后视口仍具有充足的上下滚动余量。\n\n"
                ));
            }
            std::fs::write(vault.join("long.md"), &md).unwrap();

            TestWindowHarness::run_with_vault(&vault, move |h| {
                let h = &h;
                let mut xtest = XTestClient::connect();
                h.win.inner.open_note_at("long.md", None);
                assert!(pump_until(5000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("long.md")
                        .is_some_and(|t| t.reading_loaded && t.source_loaded && t.reading.is_some())
                }));
                pump_ms(180);

                // 1. 链接冲突防护：双击阅读态双链文字不误切编辑态
                {
                    let (tv, scrolled, lx, ly) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
                        let (tv, x, y) = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::Text(t) => find_text_point_for_substring(
                                    &t.view,
                                    &t.buffer,
                                    "未解析双链目标",
                                )
                                .map(|(x, y)| (t.view.clone(), x, y)),
                                _ => None,
                            })
                            .expect("wikilink");
                        (tv, tab.reading_scrolled.clone(), x, y)
                    };
                    scroll_reading_widget_into_middle(&scrolled, tv.upcast_ref(), ly);
                    pump_ms(60);
                    let (rx, ry) = xtest.widget_point_to_root(&tv, lx, ly);
                    xtest.double_click_at(rx, ry, pump_ms);
                    pump_ms(120);
                    assert!(
                        !h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("long.md")
                            .unwrap()
                            .editing
                    );
                }

                // 2. 过时 surface_id / 错位 revision / 非当前活动页防护
                {
                    let (real_rev, real_sid) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
                        (
                            tab.reading_revision,
                            tab.reading.as_ref().unwrap().surface_id(),
                        )
                    };
                    for bad_req in [
                        ReadingDoubleClickRequest {
                            note_path: "long.md".into(),
                            reading_revision: real_rev,
                            surface_id: real_sid.wrapping_add(999),
                            source_byte_start: 10,
                            source_byte_end: 20,
                            viewport_offset_y: 120.0,
                            target: ReadingDoubleClickTarget::Prose {
                                exact_source_byte: 10,
                            },
                        },
                        ReadingDoubleClickRequest {
                            note_path: "long.md".into(),
                            reading_revision: real_rev.wrapping_add(1),
                            surface_id: real_sid,
                            source_byte_start: 10,
                            source_byte_end: 20,
                            viewport_offset_y: 120.0,
                            target: ReadingDoubleClickTarget::Prose {
                                exact_source_byte: 10,
                            },
                        },
                        ReadingDoubleClickRequest {
                            note_path: "other.md".into(),
                            reading_revision: real_rev,
                            surface_id: real_sid,
                            source_byte_start: 10,
                            source_byte_end: 20,
                            viewport_offset_y: 120.0,
                            target: ReadingDoubleClickTarget::Prose {
                                exact_source_byte: 10,
                            },
                        },
                    ] {
                        h.win
                            .inner
                            .send_command(WindowCommand::ReadingDoubleClick(bad_req));
                    }
                    pump_ms(60);
                    assert!(
                        !h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("long.md")
                            .unwrap()
                            .editing
                    );
                }

                // 3a. 长文档中段正文零跳动
                {
                    let (tv, buf, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
                        let (tv, buf) = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::Text(t)
                                    if t.buffer
                                        .text(&t.buffer.start_iter(), &t.buffer.end_iter(), false)
                                        .contains("普通文字锚点") =>
                                {
                                    Some((t.view.clone(), t.buffer.clone()))
                                }
                                _ => None,
                            })
                            .expect("mid prose");
                        (tv, buf, tab.reading_scrolled.clone())
                    };
                    let (lx, ly) =
                        find_text_point_for_substring(&tv, &buf, "普通文字锚点").unwrap();
                    scroll_reading_widget_into_middle(&scrolled, tv.upcast_ref(), ly);
                    pump_ms(80);
                    let text_s = buf
                        .slice(&buf.start_iter(), &buf.end_iter(), true)
                        .to_string();
                    let ch = text_s[..text_s.find("普通文字锚点").unwrap()]
                        .chars()
                        .count() as i32;
                    let rect = tv.iter_location(&buf.iter_at_offset(ch));
                    let (_, wy) = tv.buffer_to_window_coords(
                        gtk4::TextWindowType::Widget,
                        rect.x(),
                        rect.y(),
                    );
                    let before_vp_y = f64::from(
                        tv.compute_point(&scrolled, &graphene::Point::new(0.0, wy as f32))
                            .unwrap()
                            .y(),
                    );
                    let (rx, ry) = xtest.widget_point_to_root(&tv, lx, ly);
                    xtest.double_click_at(rx, ry, pump_ms);
                    let ok = pump_until(3000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("long.md")
                            .is_some_and(|t| t.editing)
                    });
                    assert!(
                        ok,
                        "long.md mid prose dblclick did not enter edit: lx={lx}, ly={ly}, rx={rx}, ry={ry}, before_vp_y={before_vp_y}, scroll={}",
                        scrolled.vadjustment().value()
                    );
                    pump_ms(320);
                    let after_vp_y = edit_cursor_viewport_y(h, "long.md");
                    assert!(
                        (after_vp_y - before_vp_y).abs() <= 2.0,
                        "mid prose drift={:.2} (before={before_vp_y:.2}, after={after_vp_y:.2})",
                        (after_vp_y - before_vp_y).abs()
                    );
                }
                switch_back_to_reading(h, "long.md");

                // 3b. 中段代码块直达原位零跳动
                {
                    let (card, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
                        let c = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::CodeBlock { card, .. } => Some(card.clone()),
                                _ => None,
                            })
                            .unwrap();
                        (c, tab.reading_scrolled.clone())
                    };
                    let tv = card.text_view().clone();
                    let buf = card.buffer().clone();
                    let (lx, ly) =
                        find_text_point_for_substring(&tv, &buf, "mid_code_target").unwrap();
                    scroll_reading_widget_into_middle(&scrolled, tv.upcast_ref(), ly);
                    pump_ms(80);
                    let text_s = buf
                        .text(&buf.start_iter(), &buf.end_iter(), false)
                        .to_string();
                    let ch = text_s[..text_s.find("mid_code_target").unwrap()]
                        .chars()
                        .count() as i32;
                    let rect = tv.iter_location(&buf.iter_at_offset(ch));
                    let (_, wy) = tv.buffer_to_window_coords(
                        gtk4::TextWindowType::Widget,
                        rect.x(),
                        rect.y(),
                    );
                    let before_vp_y = f64::from(
                        tv.compute_point(&scrolled, &graphene::Point::new(0.0, wy as f32))
                            .unwrap()
                            .y(),
                    );
                    let (rx, ry) = xtest.widget_point_to_root(&tv, lx, ly);
                    xtest.double_click_at(rx, ry, pump_ms);
                    assert!(pump_until(3000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("long.md")
                            .is_some_and(|t| t.editing && t.live_preview_blocks.is_code_editing())
                    }));
                    pump_ms(320);
                    let after_vp_y = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
                        let ed = tab
                            .live_preview_blocks
                            .active_code_editor_for_test()
                            .unwrap();
                        let etv = ed.card().text_view();
                        let ebuf = ed.card().buffer();
                        let er = etv.iter_location(&ebuf.iter_at_mark(&ebuf.get_insert()));
                        let (_, ewy) = etv.buffer_to_window_coords(
                            gtk4::TextWindowType::Widget,
                            er.x(),
                            er.y(),
                        );
                        f64::from(
                            etv.compute_point(
                                &tab.edit_scrolled,
                                &graphene::Point::new(0.0, ewy as f32),
                            )
                            .unwrap()
                            .y(),
                        )
                    };
                    assert!(
                        (after_vp_y - before_vp_y).abs() <= 2.0,
                        "mid code drift={:.2} (before={before_vp_y:.2}, after={after_vp_y:.2})",
                        (after_vp_y - before_vp_y).abs()
                    );
                }
                switch_back_to_reading(h, "long.md");

                // 3c. 中段表格单元格 `(1, 1)` 直达原位零跳动
                {
                    let (frame, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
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
                                    .find(|c| c.row == 1 && c.col == 1)
                                    .map(|c| c.frame.clone()),
                                _ => None,
                            })
                            .unwrap();
                        (f, tab.reading_scrolled.clone())
                    };
                    scroll_reading_widget_into_middle(&scrolled, frame.upcast_ref(), 10.0);
                    pump_ms(80);
                    let before_vp_y = f64::from(
                        frame
                            .compute_point(&scrolled, &graphene::Point::new(0.0, 0.0))
                            .unwrap()
                            .y(),
                    );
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
                            .get("long.md")
                            .is_some_and(|t| t.editing && t.live_preview_blocks.is_table_editing())
                    }));
                    pump_ms(320);
                    let after_vp_y = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
                        let ef = tab
                            .live_preview_blocks
                            .active_table_card_for_test()
                            .unwrap()
                            .cell_frame(1, 1)
                            .unwrap();
                        f64::from(
                            ef.compute_point(&tab.edit_scrolled, &graphene::Point::new(0.0, 0.0))
                                .unwrap()
                                .y(),
                        )
                    };
                    assert!(
                        (after_vp_y - before_vp_y).abs() <= 2.0,
                        "mid table drift={:.2} (before={before_vp_y:.2}, after={after_vp_y:.2})",
                        (after_vp_y - before_vp_y).abs()
                    );
                }
                switch_back_to_reading(h, "long.md");

                // 3d. 中段 Mermaid 与本地图片零跳动
                for is_mermaid in [true, false] {
                    let (card_w, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
                        let w = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::Diagram { card, .. } if is_mermaid => {
                                    Some(card.widget().clone())
                                }
                                ReadingSegment::Image { image, .. } if !is_mermaid => {
                                    Some(image.widget().clone())
                                }
                                _ => None,
                            })
                            .unwrap();
                        (w, tab.reading_scrolled.clone())
                    };
                    scroll_reading_widget_into_middle(&scrolled, &card_w, 16.0);
                    pump_ms(80);
                    let before_vp_y = f64::from(
                        card_w
                            .compute_point(&scrolled, &graphene::Point::new(0.0, 0.0))
                            .unwrap()
                            .y(),
                    );
                    let (lx, ly) = if is_mermaid {
                        (12.0, (card_w.height() as f32 - 10.0).max(12.0))
                    } else {
                        (
                            (card_w.width() as f32 * 0.5).max(12.0),
                            (card_w.height() as f32 * 0.5).max(12.0),
                        )
                    };
                    let (rx, ry) = xtest.widget_point_to_root(&card_w, lx, ly);
                    xtest.double_click_at(rx, ry, pump_ms);
                    wait_tab_editing(h, "long.md");
                    pump_ms(320);
                    let after_vp_y = edit_cursor_viewport_y(h, "long.md");
                    assert!(
                        (after_vp_y - before_vp_y).abs() <= 2.0,
                        "mid source block (mermaid={is_mermaid}) drift={:.2} (before={before_vp_y:.2}, after={after_vp_y:.2})",
                        (after_vp_y - before_vp_y).abs()
                    );
                    switch_back_to_reading(h, "long.md");
                }

                // 4. 源码模式兼容：tab.source_mode == true 时阅读态双击代码块/表格/正文均走源码精准定位且零跳动
                h.win.inner.toggle_source_mode();
                assert!(pump_until(2500, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("long.md")
                        .is_some_and(|t| t.editing && t.source_mode)
                }));
                switch_back_to_reading(h, "long.md");
                assert!(
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("long.md")
                        .unwrap()
                        .source_mode
                );

                // 4a. 源码模式双击代码块
                {
                    let (card, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
                        let c = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::CodeBlock { card, .. } => Some(card.clone()),
                                _ => None,
                            })
                            .unwrap();
                        (c, tab.reading_scrolled.clone())
                    };
                    let tv = card.text_view().clone();
                    let buf = card.buffer().clone();
                    let (lx, ly) =
                        find_text_point_for_substring(&tv, &buf, "mid_code_target").unwrap();
                    scroll_reading_widget_into_middle(&scrolled, tv.upcast_ref(), ly);
                    pump_ms(80);
                    let text_s = buf
                        .text(&buf.start_iter(), &buf.end_iter(), false)
                        .to_string();
                    let ch = text_s[..text_s.find("mid_code_target").unwrap()]
                        .chars()
                        .count() as i32;
                    let rect = tv.iter_location(&buf.iter_at_offset(ch));
                    let (_, wy) = tv.buffer_to_window_coords(
                        gtk4::TextWindowType::Widget,
                        rect.x(),
                        rect.y(),
                    );
                    let before_vp_y = f64::from(
                        tv.compute_point(&scrolled, &graphene::Point::new(0.0, wy as f32))
                            .unwrap()
                            .y(),
                    );
                    let (rx, ry) = xtest.widget_point_to_root(&tv, lx, ly);
                    xtest.double_click_at(rx, ry, pump_ms);
                    let ok = pump_until(3000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("long.md")
                            .is_some_and(|t| t.editing)
                    });
                    assert!(
                        ok,
                        "long.md mid prose dblclick did not enter edit: lx={lx}, ly={ly}, rx={rx}, ry={ry}, before_vp_y={before_vp_y}, scroll={}",
                        scrolled.vadjustment().value()
                    );
                    pump_ms(300);
                    let (src_mode, inline_code) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
                        (tab.source_mode, tab.live_preview_blocks.is_code_editing())
                    };
                    assert!(src_mode && !inline_code);
                    assert!(
                        current_edit_cursor_line_text(h, "long.md")
                            .2
                            .contains("mid_code_target")
                    );
                    let after_vp_y = edit_cursor_viewport_y(h, "long.md");
                    assert!(
                        (after_vp_y - before_vp_y).abs() <= 2.0,
                        "source_mode code drift={:.2}",
                        (after_vp_y - before_vp_y).abs()
                    );
                }
                switch_back_to_reading(h, "long.md");

                // 4b. 源码模式双击表格单元格 `(1, 1)`
                {
                    let (frame, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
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
                                    .find(|c| c.row == 1 && c.col == 1)
                                    .map(|c| c.frame.clone()),
                                _ => None,
                            })
                            .unwrap();
                        (f, tab.reading_scrolled.clone())
                    };
                    scroll_reading_widget_into_middle(&scrolled, frame.upcast_ref(), 10.0);
                    pump_ms(80);
                    let before_vp_y = f64::from(
                        frame
                            .compute_point(&scrolled, &graphene::Point::new(0.0, 0.0))
                            .unwrap()
                            .y(),
                    );
                    let (rx, ry) = xtest.widget_point_to_root(
                        &frame,
                        (frame.width() as f32 * 0.5).max(8.0),
                        (frame.height() as f32 * 0.5).max(8.0),
                    );
                    xtest.double_click_at(rx, ry, pump_ms);
                    wait_tab_editing(h, "long.md");
                    pump_ms(300);
                    let (src_mode, inline_tbl) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("long.md").unwrap();
                        (tab.source_mode, tab.live_preview_blocks.is_table_editing())
                    };
                    assert!(src_mode && !inline_tbl);
                    assert!(
                        current_edit_cursor_line_text(h, "long.md")
                            .2
                            .contains("第一行")
                    );
                    let after_vp_y = edit_cursor_viewport_y(h, "long.md");
                    assert!(
                        (after_vp_y - before_vp_y).abs() <= 2.0,
                        "source_mode table drift={:.2}",
                        (after_vp_y - before_vp_y).abs()
                    );
                }
            });
            log_guard.assert_zero_warnings(
                "l19b_a3_long_doc_zero_jump_links_source_mode_and_stale_guards_xtest",
            );
        },
    );
}
