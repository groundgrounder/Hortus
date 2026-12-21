// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L26 专项回归测试（上）：编辑态原生底部格式工具栏显隐策略、窄宽溢出与溢出菜单高亮、
//! 25 项格式变换双态覆盖、单步原生 Undo/Redo、UTF-16 代理对精度、后台防抖与标签隔离。

use crate::core::{FileKind, Utf16Mapper, file_kind_for_path};
use crate::editor::format_toolbar::{
    ALL_FORMAT_ACTIONS, ALL_TOP_LEVEL_CONTROLS, FORMAT_TOOLBAR_HEIGHT_PX, FormatToolbar,
    FormatToolbarControl, FormatToolbarLayout, FormatToolbarPolicy, FormatToolbarState,
    HEADING_MENU_ACTIONS,
};
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{TestWindowHarness, pump_ms, pump_until};
use gtk4::prelude::*;
use hortus_ffi::{MarkdownFormatAction, SaveChoice};
use libadwaita as adw;

pub(super) fn set_selection_chars(buf: &gtk4::TextBuffer, start: usize, end: usize) {
    let s = buf.iter_at_offset(start as i32);
    let e = buf.iter_at_offset(end as i32);
    buf.select_range(&e, &s);
}

pub(super) fn buffer_text(buf: &gtk4::TextBuffer) -> String {
    buf.text(&buf.start_iter(), &buf.end_iter(), true)
        .to_string()
}

pub(super) fn wait_toolbar_context(
    win: &HortusWindow,
    rel: &str,
    mut pred: impl FnMut(&FormatToolbarState) -> bool,
) {
    assert!(
        pump_until(2000, || {
            let st = win.inner.state.borrow();
            let Some(tab) = st.tabs.get(rel) else {
                return false;
            };
            let cur = tab.format_toolbar.current_state();
            pred(&cur)
        }),
        "format toolbar context did not converge for {rel}"
    );
}

/// 真实窗口缩放：按宿主实际分配宽逐步逼近目标，驱动 `size_allocate -> on_width_changed` 收敛。
fn resize_toolbar_host_to(window: &adw::ApplicationWindow, tb: &FormatToolbar, target: i32) {
    let mut win_w = window.width().max(720);
    for _ in 0..6 {
        let host_w = tb.host_allocated_width();
        if host_w == target {
            return;
        }
        win_w += target - host_w;
        window.set_default_size(win_w, window.height());
        if pump_until(800, || tb.host_allocated_width() == target) {
            return;
        }
    }
    panic!(
        "format toolbar host did not converge to {target}px (window {}px, host {}px)",
        window.width(),
        tb.host_allocated_width()
    );
}

#[test]
fn l26_a1_visibility_policy_responsive_layout_and_real_window_geometry() {
    // 1. 显隐纯函数完整覆盖矩阵
    assert!(FormatToolbarPolicy::is_visible(
        true, true, true, false, true
    ));
    assert!(!FormatToolbarPolicy::is_visible(
        false, true, true, false, true
    ));
    assert!(!FormatToolbarPolicy::is_visible(
        true, false, true, false, true
    ));
    assert!(!FormatToolbarPolicy::is_visible(
        true, true, false, false, true
    ));
    assert!(!FormatToolbarPolicy::is_visible(
        true, true, true, true, true
    ));
    assert!(!FormatToolbarPolicy::is_visible(
        true, true, true, false, false
    ));

    let non_md_samples = [
        "chart.mmd",
        "plain.txt",
        "cfg.yaml",
        "cfg.yml",
        "cfg.toml",
        "data.json",
        "table.csv",
        "table.tsv",
    ];
    for name in non_md_samples {
        let is_md = file_kind_for_path(name) == Some(FileKind::Markdown);
        assert!(!is_md, "{name} must not be Markdown");
        assert!(!FormatToolbarPolicy::is_visible(
            true, true, is_md, false, true
        ));
    }

    // 2. 窄宽响应式分区纯函数逐档断言（1200 / 720 / 620 / 480 / 380 / 280 / 200 px）
    assert_eq!(ALL_TOP_LEVEL_CONTROLS[0], FormatToolbarControl::HeadingMenu);
    assert_eq!(HEADING_MENU_ACTIONS.len(), 7);
    for &w in &[1200, 720, 620] {
        let part = FormatToolbarLayout::compute(w);
        assert_eq!(part.visible.len(), ALL_TOP_LEVEL_CONTROLS.len());
        assert!(
            part.overflow.is_empty(),
            "width {w} should have no overflow"
        );
        assert!(part.estimated_width <= w);
    }
    let mut prev_vis_count = ALL_TOP_LEVEL_CONTROLS.len();
    for &w in &[480, 380, 280, 200] {
        let part = FormatToolbarLayout::compute(w);
        assert!(part.has_overflow(), "width {w} must collapse into overflow");
        assert!(
            part.visible.len() <= prev_vis_count,
            "visible controls must shrink monotonically at {w}"
        );
        prev_vis_count = part.visible.len();
        assert!(
            part.estimated_width <= w,
            "width {w} estimated {} must fit within available width",
            part.estimated_width
        );
    }
    // 任意宽度下可见项 + 溢出项并集恒覆盖全部 25 项且零重复
    for &w in &[1200, 720, 620, 480, 380, 280, 200, 80] {
        let part = FormatToolbarLayout::compute(w);
        let mut union = part.visible_actions();
        union.extend(part.overflow_actions());
        assert_eq!(union.len(), 25, "width {w} union must cover 25 actions");
        for action in ALL_FORMAT_ACTIONS {
            let count = union.iter().filter(|&&a| a == action).count();
            assert_eq!(count, 1, "action {action:?} count at width {w}");
        }
    }

    // 3. 真实 Xvfb 窗口验证显隐、几何、溢出菜单高亮/禁用与底部终端分隔线无冲突
    run_on_gtk_test_thread(
        "l26_a1_visibility_policy_responsive_layout_and_real_window_geometry",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(
                vault.join("note.md"),
                "# Title\n\nParagraph with **bold**.\n\n> quoted line\n\n```mermaid\nflowchart TD\n    A --> B\n```\n",
            )
            .unwrap();
            std::fs::write(vault.join("chart.mmd"), "flowchart TD\n    A --> B\n").unwrap();
            for name in [
                "a.txt", "b.yaml", "c.yml", "d.toml", "e.json", "f.csv", "g.tsv",
            ] {
                std::fs::write(vault.join(name), "sample = 1\n").unwrap();
            }

            TestWindowHarness::run_with_vault(&vault, |h| {
                // 阅读态隐藏
                h.win.inner.open_note_at("note.md", None);
                assert!(pump_until(4000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note.md")
                        .is_some_and(|t| t.source_loaded && t.reading_loaded)
                }));
                assert!(
                    !h.win.inner.state.borrow().tabs["note.md"]
                        .format_toolbar
                        .is_visible()
                );

                // 实时预览编辑态显示
                h.win.inner.switch_edit_mode();
                pump_ms(140);
                let (buf, tb) = {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["note.md"];
                    (tab.edit_buffer.clone(), tab.format_toolbar.clone())
                };
                assert!(tb.is_visible());
                assert!(tb.is_heading_button_visible());
                assert!(tb.host_allocated_height() >= FORMAT_TOOLBAR_HEIGHT_PX);
                assert!(tb.strip_allocated_width() <= tb.host_allocated_width());

                // 源码模式仍显示
                h.win.inner.toggle_source_mode();
                pump_ms(80);
                assert!(tb.is_visible());
                h.win.inner.toggle_source_mode();
                pump_ms(80);

                // 展开右侧终端面板：工具栏与侧栏不撑宽、不遮挡
                h.win.inner.right_split.set_show_sidebar(true);
                h.win
                    .inner
                    .panels()
                    .terminal_host
                    .open_shell_in_region(crate::core::PanelRegion::Right);
                pump_ms(120);
                assert!(tb.is_visible());
                assert!(tb.host_allocated_width() <= h.win.inner.window.width());

                // 窄宽自适应溢出验证（含溢出菜单中的激活态勾标）
                let full = buffer_text(&buf);
                let quote_off = full
                    .find("quoted")
                    .map(|b| full[..b].chars().count())
                    .unwrap();
                let it_q = buf.iter_at_offset(quote_off as i32);
                buf.place_cursor(&it_q);
                wait_toolbar_context(&h.win, "note.md", |s| s.context.blockquote);

                tb.sync_for_width(380);
                pump_ms(50);
                assert!(tb.current_partition().has_overflow());
                assert!(tb.is_more_button_visible());
                assert!(!tb.is_action_button_visible(MarkdownFormatAction::Blockquote));
                assert!(!tb.is_action_button_visible(MarkdownFormatAction::Table));
                let overflow_rows = tb.overflow_row_states_for_test();
                let quote_row = overflow_rows
                    .iter()
                    .find(|(a, _, _)| *a == MarkdownFormatAction::Blockquote)
                    .expect("Blockquote must appear in 380px overflow menu");
                assert!(quote_row.1, "Blockquote overflow row must be sensitive");
                assert!(
                    quote_row.2,
                    "Blockquote overflow row must show active check"
                );

                tb.sync_for_width(1200);
                pump_ms(50);
                assert!(!tb.current_partition().has_overflow());
                assert!(!tb.is_more_button_visible());
                assert!(tb.is_action_button_visible(MarkdownFormatAction::Table));

                // 3b. 真实窗口缩放临界宽回归：宿主宽落在全显临界下方 1–15px 盲区时，
                // 真实 size_allocate -> on_width_changed 必须及时收折，外盒实测零超宽裁切。
                let full_w = FormatToolbarLayout::estimate_width(&ALL_TOP_LEVEL_CONTROLS, false);
                let padding = FormatToolbar::horizontal_padding_px();
                assert_eq!(full_w, 608, "full-fit estimated width drifted");
                assert_eq!(padding, 16, "toolbar horizontal padding drifted");
                for target in [full_w - 8, full_w - padding] {
                    resize_toolbar_host_to(&h.win.inner.window, &tb, target);
                    assert_eq!(tb.host_allocated_width(), target);
                    assert!(
                        tb.current_partition().has_overflow(),
                        "host {target}px inside [{}, {}] blind spot must collapse into overflow",
                        full_w - padding,
                        full_w - 1
                    );
                    assert!(tb.is_more_button_visible());
                    assert!(!tb.is_action_button_visible(MarkdownFormatAction::Diagram));
                    assert!(
                        tb.bar_box_min_width() <= target,
                        "bar box measured {}px exceeds host {target}px",
                        tb.bar_box_min_width()
                    );
                    assert!(
                        tb.strip_allocated_width() + padding <= target,
                        "strip {}px + padding {padding}px exceeds host {target}px",
                        tb.strip_allocated_width()
                    );
                }

                // 放宽回充裕宽度后恢复 5 组全显，且外盒与条带仍零超宽
                resize_toolbar_host_to(&h.win.inner.window, &tb, 900);
                assert!(!tb.current_partition().has_overflow());
                assert!(!tb.is_more_button_visible());
                assert!(tb.is_action_button_visible(MarkdownFormatAction::Diagram));
                assert!(tb.bar_box_min_width() <= tb.host_allocated_width());
                assert!(tb.strip_allocated_width() + padding <= tb.host_allocated_width());
                assert_eq!(
                    tb.bar_box_min_width(),
                    tb.strip_min_width() + padding,
                    "bar box measure must include the {padding}px horizontal padding"
                );

                // Mermaid 专注浮层开启时隐藏，关闭后恢复
                h.win.inner.open_focus_mode("note.md", 1);
                pump_ms(80);
                assert!(h.win.inner.focus.is_open());
                assert!(!tb.is_visible(), "focus overlay open must hide toolbar");
                h.win.inner.focus.close();
                pump_ms(80);
                assert!(!h.win.inner.focus.is_open());
                assert!(tb.is_visible(), "focus overlay close must restore toolbar");

                // .mmd 与 7 种伴随纯文本一律隐藏
                for name in [
                    "chart.mmd",
                    "a.txt",
                    "b.yaml",
                    "c.yml",
                    "d.toml",
                    "e.json",
                    "f.csv",
                    "g.tsv",
                ] {
                    h.open_note_in_edit_mode(name);
                    assert!(
                        !h.win.inner.state.borrow().tabs[name]
                            .format_toolbar
                            .is_visible(),
                        "{name} must hide format toolbar in edit mode"
                    );
                }

                // 不存在文件加载失败态隐藏
                h.win.inner.open_note_at("missing.md", None);
                assert!(pump_until(3000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("missing.md")
                        .is_some_and(|t| t.source_loaded)
                }));
                assert!(
                    !h.win.inner.state.borrow().tabs["missing.md"]
                        .format_toolbar
                        .is_visible()
                );

                h.cleanup();
            });
            log_guard.assert_zero_warnings("l26_a1");
        },
    );
}

#[test]
fn l26_a2_all_25_actions_undo_utf16_context_and_tab_isolation() {
    run_on_gtk_test_thread(
        "l26_a2_all_25_actions_undo_utf16_context_and_tab_isolation",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("work.md"), "hello world\n").unwrap();
            std::fs::write(vault.join("tab_b.md"), "## Heading B\n\nplain\n").unwrap();

            let vault_disk = vault.clone();
            TestWindowHarness::run_with_vault(&vault, move |h| {
                h.open_note_in_edit_mode("work.md");
                let (buf, edit_state, session, tb) = {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["work.md"];
                    (
                        tab.edit_buffer.clone(),
                        tab.edit_state.clone(),
                        tab.session.clone().unwrap(),
                        tab.format_toolbar.clone(),
                    )
                };

                // 在实时预览与源码模式双态下完整覆盖全部 25 项 MarkdownFormatAction + 单步 Undo/Redo + Rust 镜像一致
                for source_mode in [false, true] {
                    let cur_source = h.win.inner.state.borrow().tabs["work.md"].source_mode;
                    if cur_source != source_mode {
                        h.win.inner.toggle_source_mode();
                        pump_ms(80);
                    }
                    assert_eq!(
                        h.win.inner.state.borrow().tabs["work.md"].source_mode,
                        source_mode
                    );

                    for action in ALL_FORMAT_ACTIONS {
                        let initial = if action == MarkdownFormatAction::Paragraph {
                            "# Heading Line\n"
                        } else {
                            "hello world\n"
                        };
                        let (sel_s, sel_e) = if FormatToolbarState::is_inline_action(action) {
                            (0usize, 5usize)
                        } else {
                            (2usize, 2usize)
                        };
                        buf.set_text(initial);
                        pump_ms(20);
                        set_selection_chars(&buf, sel_s, sel_e);

                        let mapper = Utf16Mapper::new(initial);
                        let expected_edit = hortus_ffi::apply_markdown_format(
                            initial.to_string(),
                            mapper.char_to_utf16(sel_s) as u64,
                            mapper.char_to_utf16(sel_e) as u64,
                            action,
                        );
                        assert!(expected_edit.changed, "{action:?} must produce change");

                        let ok = h.win.inner.apply_format_action_for_tab("work.md", action);
                        assert!(ok, "{action:?} failed in source_mode={source_mode}");

                        let after = buffer_text(&buf);
                        assert_ne!(after, initial, "{action:?} must modify buffer");
                        assert_eq!(
                            after,
                            edit_state.borrow().text,
                            "mirror text mismatch for {action:?}"
                        );
                        assert_eq!(
                            after,
                            session.snapshot().unwrap().text,
                            "Rust DocumentSession mismatch for {action:?}"
                        );

                        // 验证新选区精准落位
                        let new_mapper = Utf16Mapper::new(&after);
                        let exp_s =
                            new_mapper.utf16_to_char(expected_edit.selection_start as usize);
                        let exp_e = new_mapper.utf16_to_char(expected_edit.selection_end as usize);
                        let ins = buf.iter_at_mark(&buf.get_insert()).offset() as usize;
                        let bound = buf.iter_at_mark(&buf.selection_bound()).offset() as usize;
                        assert_eq!(
                            (ins.min(bound), ins.max(bound)),
                            (exp_s, exp_e),
                            "selection mismatch for {action:?}"
                        );

                        // 二次点击消除行内格式验证
                        if matches!(
                            action,
                            MarkdownFormatAction::Bold
                                | MarkdownFormatAction::Italic
                                | MarkdownFormatAction::Strikethrough
                                | MarkdownFormatAction::Highlight
                                | MarkdownFormatAction::InlineCode
                                | MarkdownFormatAction::InlineMath
                        ) {
                            assert!(h.win.inner.apply_format_action_for_tab("work.md", action));
                            assert_eq!(
                                buffer_text(&buf),
                                initial,
                                "second click must unwrap inline {action:?}"
                            );
                            // 单步撤销回到包裹态
                            buf.undo();
                            assert_eq!(buffer_text(&buf), after);
                        }

                        // 严格单步原生 Undo & Redo
                        assert!(buf.can_undo());
                        buf.undo();
                        assert_eq!(
                            buffer_text(&buf),
                            initial,
                            "single undo must restore original for {action:?}"
                        );
                        assert_eq!(session.snapshot().unwrap().text, initial);
                        assert!(buf.can_redo());
                        buf.redo();
                        assert_eq!(
                            buffer_text(&buf),
                            after,
                            "single redo must replay formatted text for {action:?}"
                        );
                    }
                }

                // 切回实时预览测试中英混排 + Emoji UTF-16 代理对与落盘字节一致
                h.win.inner.toggle_source_mode();
                pump_ms(60);
                let emoji_doc = "前缀中文😀🚀核心词🎉后缀\n";
                buf.set_text(emoji_doc);
                let start_c = emoji_doc
                    .find("核心词")
                    .map(|b| emoji_doc[..b].chars().count())
                    .unwrap();
                let end_c = start_c + "核心词".chars().count();
                set_selection_chars(&buf, start_c, end_c);
                assert!(
                    h.win
                        .inner
                        .apply_format_action_for_tab("work.md", MarkdownFormatAction::Bold)
                );
                assert_eq!(buffer_text(&buf), "前缀中文😀🚀**核心词**🎉后缀\n");
                buf.undo();
                assert_eq!(buffer_text(&buf), emoji_doc);
                buf.redo();
                assert_eq!(buffer_text(&buf), "前缀中文😀🚀**核心词**🎉后缀\n");

                // 保存落盘并校验磁盘字节
                h.win
                    .inner
                    .request_save("work.md", SaveChoice::Normal, false);
                assert!(pump_until(3000, || !edit_state.borrow().dirty));
                assert_eq!(
                    std::fs::read_to_string(vault_disk.join("work.md")).unwrap(),
                    "前缀中文😀🚀**核心词**🎉后缀\n"
                );

                // 后台合并防抖上下文刷新 + 双标签页切换零串态
                let ctx_doc = "# Main\n\nParagraph **bold** and *italic*\n\n- bullet\n\n> quote\n";
                buf.set_text(ctx_doc);
                let bold_pos = ctx_doc
                    .find("bold")
                    .map(|b| ctx_doc[..b].chars().count())
                    .unwrap();
                let before_queries = h.win.inner.state.borrow().tabs["work.md"]
                    .format_toolbar_sync
                    .borrow()
                    .bg_query_count;
                for off in 0..8 {
                    let it = buf.iter_at_offset((bold_pos + off % 3) as i32);
                    buf.place_cursor(&it);
                }
                let it_bold = buf.iter_at_offset((bold_pos + 1) as i32);
                buf.place_cursor(&it_bold);
                wait_toolbar_context(&h.win, "work.md", |s| {
                    s.context.bold && s.context.heading_level == 0
                });
                let after_queries = h.win.inner.state.borrow().tabs["work.md"]
                    .format_toolbar_sync
                    .borrow()
                    .bg_query_count;
                assert!(
                    after_queries - before_queries <= 3,
                    "40ms debounce should coalesce rapid cursor moves (delta={})",
                    after_queries - before_queries
                );
                assert!(tb.is_action_button_active(MarkdownFormatAction::Bold));
                assert_eq!(tb.heading_button_label(), "T");

                let quote_pos = ctx_doc
                    .find("quote")
                    .map(|b| ctx_doc[..b].chars().count())
                    .unwrap();
                let it_q = buf.iter_at_offset(quote_pos as i32);
                buf.place_cursor(&it_q);
                wait_toolbar_context(&h.win, "work.md", |s| {
                    s.context.blockquote && !s.context.bold
                });
                assert!(tb.is_action_button_active(MarkdownFormatAction::Blockquote));

                // 打开第二个标签页 tab_b.md（光标位于 ## Heading B），验证跨标签隔离不串态
                h.open_note_in_edit_mode("tab_b.md");
                let buf_b = h.win.inner.state.borrow().tabs["tab_b.md"]
                    .edit_buffer
                    .clone();
                let tb_b = h.win.inner.state.borrow().tabs["tab_b.md"]
                    .format_toolbar
                    .clone();
                let it_h2 = buf_b.iter_at_offset(4);
                buf_b.place_cursor(&it_h2);
                wait_toolbar_context(&h.win, "tab_b.md", |s| s.context.heading_level == 2);
                assert_eq!(tb_b.heading_button_label(), "H2");
                assert!(tb_b.is_heading_button_active());
                assert!(tb_b.is_action_button_active(MarkdownFormatAction::Heading2));
                // 原标签 work.md 仍保持 blockquote 状态未受污染
                assert_eq!(tb.heading_button_label(), "T");
                assert!(tb.is_action_button_active(MarkdownFormatAction::Blockquote));

                h.cleanup();
            });
            log_guard.assert_zero_warnings("l26_a2");
        },
    );
}
