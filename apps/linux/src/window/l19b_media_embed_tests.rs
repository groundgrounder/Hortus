// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L19b A2 窗口级专项回归测试：本地图片 Decision 1A（双击进编辑、`Ctrl+单击` / 右键菜单外部打开）、
//! 嵌入笔记 `EmbedCard` 路由隔离与独立 `.mmd` 图表文件阅读态双击回退源码编辑。

use crate::editor::l19a_xtest_helper::{GtkLogGuard, XTestClient};
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::i18n::{Key, tr};
use crate::reading::surface::ReadingSegment;
use crate::render::media::ExternalImageLaunchSpyGuard;
use crate::window::audit_l17b_lifecycle_tests::{TestWindowHarness, pump_ms, pump_until};
use crate::window::l19b_reading_dblclick_tests::{
    current_edit_cursor_line_text, find_descendant_button_with_label, find_descendant_popover,
    find_text_point_for_substring, make_test_png_48x48, scroll_reading_widget_into_middle,
    switch_back_to_reading, wait_tab_editing,
};
use gtk4::prelude::*;

fn find_first_descendant_button(root: &gtk4::Widget) -> Option<gtk4::Button> {
    if let Ok(btn) = root.clone().downcast::<gtk4::Button>() {
        return Some(btn);
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find_first_descendant_button(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

/// A2-⑤/⑦：本地图片 Decision 1A（双击进编辑、`Ctrl+单击` 与右键菜单外部打开不切编辑）、
/// 嵌入笔记（`EmbedCard` 双击内嵌正文与代码块均路由至父笔记 `![[...]]`，顶栏按钮仍打开子笔记）
/// 及独立 `.mmd` 文件阅读态双击进入纯源码编辑。
#[test]
fn l19b_a2_local_image_decision_1a_and_embed_isolation_xtest() {
    run_on_gtk_test_thread(
        "l19b_a2_local_image_decision_1a_and_embed_isolation_xtest",
        || {
            let log_guard = GtkLogGuard::install();
            let launch_spy = ExternalImageLaunchSpyGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("demo.png"), make_test_png_48x48()).unwrap();
            std::fs::write(
                vault.join("child.md"),
                "# 子笔记标题\n\n子笔记独有正文内容。\n\n```python\nprint('inside_embed')\n```\n",
            )
            .unwrap();
            std::fs::write(vault.join("standalone.mmd"), "flowchart LR\n  A --> B\n").unwrap();
            let parent_md = "\
# 父笔记首行

第一段占位内容。

第二段占位内容。

第三段占位内容。

![示例本地图](demo.png)

第四段占位内容。

![[child]]

末尾占位段落。
";
            std::fs::write(vault.join("parent.md"), parent_md).unwrap();

            TestWindowHarness::run_with_vault(&vault, move |h| {
                let h = &h;
                let mut xtest = XTestClient::connect();
                h.win.inner.open_note_at("parent.md", None);
                assert!(pump_until(5000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("parent.md")
                        .is_some_and(|t| t.reading_loaded && t.source_loaded && t.reading.is_some())
                }));
                pump_ms(200);

                // 1. 本地图片：Ctrl+单击、右键菜单外部打开、普通双击进编辑
                {
                    let (img_w, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("parent.md").unwrap();
                        let w = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::Image { image, .. } => Some(image.widget().clone()),
                                _ => None,
                            })
                            .expect("ImageBlock");
                        (w, tab.reading_scrolled.clone())
                    };
                    scroll_reading_widget_into_middle(&scrolled, &img_w, 20.0);
                    pump_ms(60);
                    let (rx, ry) = xtest.widget_point_to_root(
                        &img_w,
                        (img_w.width() as f32 * 0.5).max(16.0),
                        (img_w.height() as f32 * 0.5).max(16.0),
                    );
                    let _ = launch_spy.take_paths();
                    xtest.ctrl_click_at(rx, ry, pump_ms);
                    pump_ms(80);
                    let launched = launch_spy.take_paths();
                    assert_eq!(
                        launched.len(),
                        1,
                        "ctrl_click on image must launch externally"
                    );
                    assert!(launched[0].ends_with("demo.png"));
                    assert!(
                        !h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("parent.md")
                            .unwrap()
                            .editing
                    );

                    xtest.right_click_at(rx, ry, pump_ms);
                    pump_ms(100);
                    let pop = find_descendant_popover(&img_w).expect("image context menu popover");
                    let btn = find_descendant_button_with_label(
                        pop.upcast_ref(),
                        tr(Key::ImageOpenExternally),
                    )
                    .expect("Open Externally button");
                    btn.emit_clicked();
                    pump_ms(120);
                    let launched2 = launch_spy.take_paths();
                    assert_eq!(launched2.len(), 1);
                    assert!(launched2[0].ends_with("demo.png"));
                    assert!(
                        !h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("parent.md")
                            .unwrap()
                            .editing
                    );

                    xtest.double_click_at(rx, ry, pump_ms);
                    wait_tab_editing(h, "parent.md");
                    assert!(launch_spy.take_paths().is_empty());
                    assert_eq!(
                        current_edit_cursor_line_text(h, "parent.md").2,
                        "![示例本地图](demo.png)"
                    );
                }
                switch_back_to_reading(h, "parent.md");

                // 2. 嵌入笔记：双击内嵌正文 -> 路由到父笔记 `![[child]]`
                {
                    let (embed_card, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("parent.md").unwrap();
                        let card = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::Embed { embed, .. } => Some(embed.clone()),
                                _ => None,
                            })
                            .expect("EmbedCard");
                        (card, tab.reading_scrolled.clone())
                    };
                    let (inner_tv, lx, ly) = embed_card
                        .embedded_text_views()
                        .into_iter()
                        .find_map(|(tv, buf)| {
                            find_text_point_for_substring(&tv, &buf, "子笔记独有正文内容")
                                .map(|(x, y)| (tv, x, y))
                        })
                        .expect("embedded paragraph");
                    scroll_reading_widget_into_middle(&scrolled, inner_tv.upcast_ref(), ly);
                    pump_ms(80);
                    let (rx, ry) = xtest.widget_point_to_root(&inner_tv, lx, ly);
                    xtest.double_click_at(rx, ry, pump_ms);
                    wait_tab_editing(h, "parent.md");
                    let (line, _, text) = current_edit_cursor_line_text(h, "parent.md");
                    assert!(line >= 10 && text == "![[child]]", "got L{line} {text:?}");
                }
                switch_back_to_reading(h, "parent.md");

                // 3. 嵌入笔记：双击内嵌代码块也路由到父笔记 `![[child]]`（绝不激活内嵌代码卡或错跳子偏移）
                {
                    let (embed_card, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("parent.md").unwrap();
                        let card = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::Embed { embed, .. } => Some(embed.clone()),
                                _ => None,
                            })
                            .unwrap();
                        (card, tab.reading_scrolled.clone())
                    };
                    let (code_tv, lx, ly) = embed_card
                        .embedded_text_views()
                        .into_iter()
                        .find_map(|(tv, buf)| {
                            find_text_point_for_substring(&tv, &buf, "inside_embed")
                                .map(|(x, y)| (tv, x, y))
                        })
                        .expect("embedded code block");
                    scroll_reading_widget_into_middle(&scrolled, code_tv.upcast_ref(), ly);
                    pump_ms(80);
                    let (rx, ry) = xtest.widget_point_to_root(&code_tv, lx, ly);
                    xtest.double_click_at(rx, ry, pump_ms);
                    wait_tab_editing(h, "parent.md");
                    assert!(
                        !h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("parent.md")
                            .unwrap()
                            .live_preview_blocks
                            .is_code_editing()
                    );
                    let (line, _, text) = current_edit_cursor_line_text(h, "parent.md");
                    assert!(line >= 10 && text == "![[child]]", "got L{line} {text:?}");
                }
                switch_back_to_reading(h, "parent.md");

                // 4. 嵌入笔记顶栏“打开笔记”按钮保持打开 `child.md`
                {
                    let (embed_w, scrolled) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("parent.md").unwrap();
                        let w = tab
                            .reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::Embed { embed, .. } => Some(embed.widget().clone()),
                                _ => None,
                            })
                            .unwrap();
                        (w, tab.reading_scrolled.clone())
                    };
                    scroll_reading_widget_into_middle(&scrolled, &embed_w, 8.0);
                    pump_ms(60);
                    let header_btn =
                        find_first_descendant_button(&embed_w).expect("EmbedCard header button");
                    let (rx, ry) = xtest.widget_point_to_root(
                        &header_btn,
                        (header_btn.width() as f32 * 0.5).max(8.0),
                        (header_btn.height() as f32 * 0.5).max(8.0),
                    );
                    xtest.click_at(rx, ry, pump_ms);
                    assert!(pump_until(3000, || {
                        h.win.inner.active_tab_path().as_deref() == Some("child.md")
                    }));
                }

                // 5. 独立 `.mmd` 文件阅读态双击 -> 进入纯源码编辑（不启用 live_preview）
                {
                    h.win.inner.open_note_at("standalone.mmd", None);
                    assert!(pump_until(5000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("standalone.mmd")
                            .is_some_and(|t| {
                                t.reading_loaded && t.source_loaded && t.reading.is_some()
                            })
                    }));
                    pump_ms(180);
                    let card_w = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get("standalone.mmd").unwrap();
                        tab.reading
                            .as_ref()
                            .unwrap()
                            .segments
                            .iter()
                            .find_map(|s| match s {
                                ReadingSegment::Diagram { card, .. } => Some(card.widget().clone()),
                                _ => None,
                            })
                            .expect("standalone .mmd diagram card")
                    };
                    let (rx, ry) = xtest.widget_point_to_root(
                        &card_w,
                        16.0,
                        (card_w.height() as f32 * 0.6).max(40.0),
                    );
                    xtest.double_click_at(rx, ry, pump_ms);
                    wait_tab_editing(h, "standalone.mmd");
                    assert!(
                        !h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("standalone.mmd")
                            .unwrap()
                            .live_preview
                            .is_enabled()
                    );
                    assert_eq!(
                        current_edit_cursor_line_text(h, "standalone.mmd").2,
                        "flowchart LR"
                    );
                }
            });
            log_guard
                .assert_zero_warnings("l19b_a2_local_image_decision_1a_and_embed_isolation_xtest");
        },
    );
}
