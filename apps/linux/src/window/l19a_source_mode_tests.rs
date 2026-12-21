// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L19a 窗口级专项回归测试（A3 零铅笔按钮、Capture 阶段真实 `Ctrl+/` 与 `Ctrl+KP_Divide`、
//! 类 Typora 源码模式原子交接与零折叠标签、`B-L19-7` 竞态防错折、FindBar/多标签/`.mmd` 隔离，
//! 以及 A4 切模/切标签强制复位 preedit）。

use crate::editor::l19a_xtest_helper::{GtkLogGuard, XTestClient};
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::editor::live_preview_blocks::{
    EditBlockKind, PrepareEditBlocksRequest, accent_rgba_bits, prepare_edit_blocks_bg,
};
use crate::platform::style::DEFAULT_ACCENT_RGBA;
use crate::window::audit_l17b_lifecycle_tests::{TestWindowHarness, pump_ms, pump_until};
use gtk4::gdk;
use gtk4::prelude::*;
use std::sync::Arc;

/// 最小有效 1x1 PNG 像素字节，用于构建本地 Image 块测试。
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn collect_descendant_buttons(root: &gtk4::Widget, out: &mut Vec<gtk4::Button>) {
    if let Ok(btn) = root.clone().downcast::<gtk4::Button>() {
        out.push(btn);
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        collect_descendant_buttons(&c, out);
        child = c.next_sibling();
    }
}

fn collect_all_widgets(root: &gtk4::Widget, out: &mut Vec<gtk4::Widget>) {
    out.push(root.clone());
    let mut child = root.first_child();
    while let Some(c) = child {
        collect_all_widgets(&c, out);
        child = c.next_sibling();
    }
}

fn buffer_has_any_live_fold_tags(buf: &gtk4::TextBuffer) -> Vec<String> {
    let table = buf.tag_table();
    let mut tag_names = vec![
        "live_hidden".to_string(),
        "live_masked".to_string(),
        "live_block_hidden".to_string(),
    ];
    table.foreach(|tag| {
        if let Some(name) = tag.name() {
            let s = name.as_str();
            if s.starts_with("live_block_pad_")
                || s.starts_with("live_math_w_")
                || s.starts_with("live_math_vpad_")
            {
                tag_names.push(s.to_string());
            }
        }
    });
    let mut found = Vec::new();
    let mut it = buf.start_iter();
    loop {
        for name in &tag_names {
            if let Some(tag) = table.lookup(name)
                && it.has_tag(&tag)
                && !found.contains(name)
            {
                found.push(name.clone());
            }
        }
        if !it.forward_char() {
            break;
        }
    }
    found
}

/// A3-①：全部 7 类编辑态块卡（Frontmatter / CodeBlock / Table / DisplayMath / Mermaid / Image / Embed）
/// 零铅笔编辑按钮，且原有复制、聚焦、导出与打开嵌入笔记按钮完整保留。
#[test]
fn l19a_a3_zero_pencil_buttons_across_all_7_block_kinds_and_retained_actions() {
    run_on_gtk_test_thread(
        "l19a_a3_zero_pencil_buttons_across_all_7_block_kinds_and_retained_actions",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("pixel.png"), TINY_PNG).unwrap();
            std::fs::write(vault.join("sub.md"), "# 嵌入子笔记\n\n子笔记正文。").unwrap();
            let all_blocks_md = "\
---
title: 七类块验证
tags: [linux, gtk4]
---

首段普通正文。

```rust
fn hello() -> &'static str { \"world\" }
```

| 名称 | 值 |
| --- | --- |
| A | 1 |

$$
\\int_0^1 x^2 \\, dx = \\frac{1}{3}
$$

```mermaid
flowchart LR
    X --> Y
```

![像素图](pixel.png)

![[sub]]

结尾普通正文。
";
            std::fs::write(vault.join("all7.md"), all_blocks_md).unwrap();

            TestWindowHarness::run_with_vault(&vault, move |h| {
                h.win.inner.open_note_at("all7.md", None);
                assert!(pump_until(4000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("all7.md")
                        .is_some_and(|t| t.reading_loaded)
                }));
                h.win.inner.switch_edit_mode();
                assert!(pump_until(5000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("all7.md")
                        .is_some_and(|t| {
                            t.editing
                                && t.source_loaded
                                && t.live_preview_blocks.debug_snapshots().len() == 7
                        })
                }));
                pump_ms(100);

                let slots = {
                    let st = h.win.inner.state.borrow();
                    let tab = st.tabs.get("all7.md").unwrap();
                    tab.live_preview_blocks.block_slots()
                };
                assert_eq!(slots.len(), 7, "must mount all 7 edit block kinds");

                let mut seen_kinds = Vec::new();
                for (kind, slot) in &slots {
                    seen_kinds.push(*kind);
                    let mut all_widgets = Vec::new();
                    collect_all_widgets(slot.upcast_ref::<gtk4::Widget>(), &mut all_widgets);
                    for w in &all_widgets {
                        assert!(
                            !w.has_css_class("hortus-live-block-edit-btn")
                                && !w.has_css_class("hortus-frontmatter-edit-btn")
                                && !w.has_css_class("hortus-embed-edit-btn"),
                            "block kind {kind:?} must NOT contain removed pencil edit button CSS class"
                        );
                    }
                    let mut buttons = Vec::new();
                    collect_descendant_buttons(slot.upcast_ref::<gtk4::Widget>(), &mut buttons);
                    for btn in &buttons {
                        assert_ne!(
                            btn.icon_name().as_deref(),
                            Some("document-edit-symbolic"),
                            "block kind {kind:?} must NOT contain document-edit-symbolic pencil button"
                        );
                    }
                    match kind {
                        EditBlockKind::CodeBlock => {
                            assert!(
                                buttons
                                    .iter()
                                    .any(|b| b.icon_name().as_deref() == Some("edit-copy-symbolic")),
                                "CodeBlockCard must retain Copy button"
                            );
                        }
                        EditBlockKind::Mermaid => {
                            assert!(
                                buttons.len() >= 2,
                                "Mermaid DiagramCard must retain Focus & Export buttons, got {}",
                                buttons.len()
                            );
                        }
                        EditBlockKind::Embed => {
                            assert!(
                                !buttons.is_empty(),
                                "EmbedCard must retain Open-Note action button"
                            );
                        }
                        _ => {}
                    }
                }
                for required in [
                    EditBlockKind::Frontmatter,
                    EditBlockKind::CodeBlock,
                    EditBlockKind::Table,
                    EditBlockKind::DisplayMath,
                    EditBlockKind::Mermaid,
                    EditBlockKind::Image,
                    EditBlockKind::Embed,
                ] {
                    assert!(
                        seen_kinds.contains(&required),
                        "expected block kind {required:?} in {seen_kinds:?}"
                    );
                }
                h.cleanup();
            });

            log_guard.assert_zero_warnings("l19a_a3_zero_pencil_buttons");
        },
    );
}

/// A3-②③④⑤⑥ + A4 切模/切标签 preedit 复位：
/// 真实 X11/XTest `Ctrl+/`（含 `Ctrl+KP_Divide`）在阅读态/外层 edit_view/活动代码块/活动表格中的切换、
/// 零 `select-all` 误触发、光标选区原子交接、全缓冲零折叠标签与零 slot、`B-L19-7` 竞态防错折、
/// FindBar `find_exposed` 恢复、多标签与 `.mmd` 隔离。
#[test]
fn l19a_a3_real_xtest_ctrl_slash_source_mode_handoff_and_bl19_7() {
    run_on_gtk_test_thread(
        "l19a_a3_real_xtest_ctrl_slash_source_mode_handoff_and_bl19_7",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let note_a = "\
# 主测试笔记

首段正文内容。

```rust
fn target_token_fn() -> i32 {
    let value = 42;
    value
}
```

| 键名 | 数值 |
| --- | --- |
| RowOne | 10 |
| RowTwo | 20 |

尾段正文内容。
";
            let note_b = "# 第二标签页\n\n独立实时预览标签页。\n";
            let mmd = "flowchart LR\n    A --> B\n";
            std::fs::write(vault.join("note-a.md"), note_a).unwrap();
            std::fs::write(vault.join("note-b.md"), note_b).unwrap();
            std::fs::write(vault.join("diagram.mmd"), mmd).unwrap();

            TestWindowHarness::run_with_vault(&vault, move |h| {
                h.win.inner.window.set_default_size(1080, 960);
                pump_ms(120);
                let mut xtest = XTestClient::connect();

                h.win.inner.open_note_at("note-a.md", None);
                assert!(pump_until(4000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-a.md")
                        .is_some_and(|t| t.reading_loaded)
                }));
                pump_ms(320);

                // 先点击窗口中央确保 X11 键盘焦点落在本窗口上
                let (wx, wy) = xtest.widget_point_to_root(&h.win.inner.window, 540.0, 360.0);
                xtest.click_at(wx, wy, pump_ms);

                // 1. 阅读态按真实 XTest Ctrl+/ -> 进入阅读态只读源码模式（editing 保持 false、禁止编辑）
                xtest.press_ctrl_key(gdk::Key::slash, pump_ms);
                pump_ms(320);
                assert!(
                    pump_until(3000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("note-a.md")
                            .is_some_and(|t| {
                                !t.editing
                                    && t.source_mode
                                    && t.source_loaded
                                    && !t.edit_view.is_editable()
                            })
                    }),
                    "Ctrl+/ in reading mode must enter read-only source mode"
                );
                assert!(h.win.inner.source_mode_toggle.is_visible());
                assert!(h.win.inner.source_mode_toggle.is_active());
                let action_state = h
                    .win
                    .inner
                    .window
                    .lookup_action("toggle-source-mode")
                    .and_then(|a| a.state())
                    .and_then(|v| v.get::<bool>());
                assert_eq!(action_state, Some(true));

                // 切入编辑态（保持源码模式）再测编辑态下的 Ctrl+KP_Divide / Ctrl+/ 原子交接
                h.win.inner.switch_edit_mode();
                assert!(pump_until(2000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-a.md")
                        .is_some_and(|t| t.editing && t.source_mode && t.edit_view.is_editable())
                }));

                // 2. 源码模式按真实 XTest Ctrl+KP_Divide -> 切回实时预览且块自动折叠
                xtest.press_ctrl_key(gdk::Key::KP_Divide, pump_ms);
                pump_ms(320);
                assert!(
                    pump_until(4000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("note-a.md")
                            .is_some_and(|t| {
                                !t.source_mode
                                    && t.live_preview.is_enabled()
                                    && t.live_preview_blocks.debug_snapshots().len() == 2
                                    && t.live_preview_blocks
                                        .debug_snapshots()
                                        .iter()
                                        .all(|s| s.folded && s.mounted)
                            })
                    }),
                    "Ctrl+KP_Divide must switch from source mode back to live preview and fold blocks"
                );
                assert!(!h.win.inner.source_mode_toggle.is_active());

                // 3. 焦点在外层 edit_view 时按真实 XTest Ctrl+/ -> 切入源码模式且零 select-all、零折叠标签、零挂载 slot
                let (view_a, buf_a) = {
                    let st = h.win.inner.state.borrow();
                    let t = st.tabs.get("note-a.md").unwrap();
                    (t.edit_view.clone(), t.edit_buffer.clone())
                };
                buf_a.place_cursor(&buf_a.start_iter());
                view_a.grab_focus();
                pump_ms(50);
                xtest.press_ctrl_key(gdk::Key::slash, pump_ms);
                pump_ms(320);
                pump_ms(320);
                assert!(pump_until(2000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-a.md")
                        .is_some_and(|t| t.source_mode)
                }));
                assert!(
                    !buf_a.has_selection(),
                    "Ctrl+/ in edit_view must NOT trigger GtkTextView::select-all"
                );
                assert!(
                    view_a.has_focus(),
                    "edit_view must retain focus in source mode"
                );
                assert!(
                    buffer_has_any_live_fold_tags(&buf_a).is_empty(),
                    "source mode buffer must contain ZERO live fold/mask/pad tags, found {:?}",
                    buffer_has_any_live_fold_tags(&buf_a)
                );
                {
                    let st = h.win.inner.state.borrow();
                    let t = st.tabs.get("note-a.md").unwrap();
                    let mounted = t
                        .live_preview_blocks
                        .debug_snapshots()
                        .iter()
                        .filter(|s| s.mounted)
                        .count();
                    assert_eq!(mounted, 0);
                }

                // 验证源码模式原生 Undo/Redo 完好无损
                let before_undo_edit = buf_a
                    .text(&buf_a.start_iter(), &buf_a.end_iter(), true)
                    .to_string();
                let mut ins_it = buf_a.start_iter();
                buf_a.begin_user_action();
                buf_a.insert(&mut ins_it, "源码测试前缀 ");
                buf_a.end_user_action();
                pump_ms(30);
                assert!(buf_a.can_undo());
                buf_a.undo();
                pump_ms(30);
                assert_eq!(
                    buf_a
                        .text(&buf_a.start_iter(), &buf_a.end_iter(), true)
                        .as_str(),
                    before_undo_edit
                );
                assert!(buf_a.can_redo());
                buf_a.redo();
                pump_ms(30);
                buf_a.undo();
                pump_ms(30);

                // 4. 切回实时预览，激活 CodeBlockCard 编辑并选中一段文本后按真实 XTest Ctrl+/
                xtest.press_ctrl_key(gdk::Key::slash, pump_ms);
                pump_ms(320);
                pump_ms(320);
                assert!(pump_until(4000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-a.md")
                        .is_some_and(|t| {
                            !t.source_mode && t.live_preview_blocks.debug_snapshots().len() == 2
                        })
                }));
                {
                    let blk = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-a.md")
                        .unwrap()
                        .live_preview_blocks
                        .clone();
                    assert!(blk.activate_code_block_by_index(0, Some(0)));
                    pump_ms(50);
                    let tv = blk.active_code_text_view().unwrap();
                    assert!(tv.has_focus());
                    tv.buffer().insert_at_cursor("// code-handoff\n");
                    let s = tv.buffer().iter_at_offset(3);
                    let e = tv.buffer().iter_at_offset(15);
                    tv.buffer().select_range(&s, &e);
                    pump_ms(40);
                }
                xtest.press_ctrl_key(gdk::Key::slash, pump_ms);
                pump_ms(320);
                assert!(
                    pump_until(2000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("note-a.md")
                            .is_some_and(|t| {
                                t.source_mode && !t.live_preview_blocks.is_code_editing()
                            })
                    }),
                    "Ctrl+/ inside active CodeBlockCard must commit and enter source mode"
                );
                assert!(view_a.has_focus(), "focus must hand off to outer edit_view");
                let text_after_code = buf_a
                    .text(&buf_a.start_iter(), &buf_a.end_iter(), true)
                    .to_string();
                assert!(text_after_code.contains("// code-handoff\n"));
                let (sel_s, sel_e) = buf_a
                    .selection_bounds()
                    .expect("selection inside CodeBlockCard must map to outer edit_buffer");
                let selected_outer = buf_a.text(&sel_s, &sel_e, true).to_string();
                assert_eq!(
                    selected_outer, "code-handoff",
                    "Ctrl+/ inside CodeBlockCard must preserve exact selection without select-all"
                );
                assert!(buffer_has_any_live_fold_tags(&buf_a).is_empty());

                // 5. 切回实时预览，激活 EditableTableCard 改字后按真实 XTest Ctrl+/
                xtest.press_ctrl_key(gdk::Key::slash, pump_ms);
                pump_ms(320);
                assert!(pump_until(4000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-a.md")
                        .is_some_and(|t| {
                            !t.source_mode && t.live_preview_blocks.debug_snapshots().len() == 2
                        })
                }));
                {
                    let blk = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-a.md")
                        .unwrap()
                        .live_preview_blocks
                        .clone();
                    assert!(blk.activate_table_cell_by_table_index(0, 1, 0));
                    pump_ms(50);
                    let cell_tv = blk.active_table_text_view().unwrap();
                    assert!(cell_tv.has_focus());
                    cell_tv.buffer().set_text("RowOneHandoff");
                    pump_ms(40);
                }
                xtest.press_ctrl_key(gdk::Key::slash, pump_ms);
                assert!(
                    pump_until(2000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("note-a.md")
                            .is_some_and(|t| {
                                t.source_mode && !t.live_preview_blocks.is_table_editing()
                            })
                    }),
                    "Ctrl+/ inside active EditableTableCard must commit and enter source mode"
                );
                assert!(view_a.has_focus());
                assert!(
                    !buf_a.has_selection(),
                    "Ctrl+/ inside EditableTableCard must NOT trigger select-all"
                );
                let text_after_table = buf_a
                    .text(&buf_a.start_iter(), &buf_a.end_iter(), true)
                    .to_string();
                assert!(text_after_table.contains("RowOneHandoff"));

                // 6. B-L19-7 竞态回归：源码模式上方插入 5 行 -> 立刻在 380ms 刷新前退出源码模式 ->
                // 零旧行号错折、注入旧 revision 载荷被拒、新 revision 精准折叠平移后的代码块
                let stale_payload = {
                    let st = h.win.inner.state.borrow();
                    let ctx = st.vault_ctx.as_ref().unwrap();
                    let services = st.services.as_ref().unwrap();
                    let tab = st.tabs.get("note-a.md").unwrap();
                    prepare_edit_blocks_bg(&PrepareEditBlocksRequest {
                        core: Arc::clone(&services.core),
                        handle: Some(Arc::clone(&ctx.handle)),
                        session: Arc::clone(tab.session.as_ref().unwrap()),
                        diagram_engine: Arc::clone(&services.diagram_engine),
                        math_service: Arc::clone(&st.math_service),
                        vault_root: tab.vault_root.clone(),
                        note_path: tab.path.clone(),
                        dark: false,
                        high_contrast: false,
                        accent_rgba_bits: accent_rgba_bits(DEFAULT_ACCENT_RGBA),
                        content_width: 720.0,
                        font_size: 15.0,
                    })
                    .unwrap()
                };
                let old_code_first_line = stale_payload.blocks[0].first_line;

                let mut top = buf_a.start_iter();
                buf_a.begin_user_action();
                buf_a.insert(&mut top, "偏移行1\n偏移行2\n偏移行3\n偏移行4\n偏移行5\n");
                buf_a.end_user_action();
                // 立刻退出源码模式（不等待 380ms）
                h.win.inner.toggle_source_mode();
                let (immediate_folded, blk_ref) = {
                    let st = h.win.inner.state.borrow();
                    let t = st.tabs.get("note-a.md").unwrap();
                    let folded = t
                        .live_preview_blocks
                        .debug_snapshots()
                        .iter()
                        .filter(|s| s.folded)
                        .count();
                    (folded, t.live_preview_blocks.clone())
                };
                assert_eq!(
                    immediate_folded, 0,
                    "B-L19-7: exiting source mode after line shift must NOT fold stale pre-edit lines"
                );
                // 注入旧 revision 载荷必须被 min_valid_revision 门控丢弃
                blk_ref.apply_prepared_blocks(stale_payload);
                assert_eq!(
                    blk_ref.debug_snapshots().len(),
                    0,
                    "B-L19-7: stale pre-edit revision payload must be rejected"
                );
                // 等待新 revision 后台准备落位，校验新行号精确平移 +5
                assert!(
                    pump_until(4000, || {
                        blk_ref.debug_snapshots().len() == 2
                            && blk_ref.debug_snapshots()[0].folded
                            && blk_ref.debug_snapshots()[0].first_line == old_code_first_line + 5
                    }),
                    "fresh revision must fold shifted CodeBlock at exact line {}",
                    old_code_first_line + 5
                );

                // 7. FindBar find_exposed 恢复：命中代码块展开 -> 切入源码模式 -> 切回实时预览仍保持命中块展开
                h.win.inner.find_open(false);
                {
                    let find = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-a.md")
                        .unwrap()
                        .find
                        .clone();
                    find.set_query("target_token_fn");
                }
                assert!(pump_until(2000, || !blk_ref.debug_snapshots()[0].folded));
                h.win.inner.toggle_source_mode();
                pump_ms(80);
                h.win.inner.toggle_source_mode();
                assert!(
                    pump_until(4000, || {
                        blk_ref.debug_snapshots().len() == 2 && !blk_ref.debug_snapshots()[0].folded
                    }),
                    "returning from source mode with FindBar active must restore find_exposed on matched block"
                );
                {
                    let find = h
                        .win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-a.md")
                        .unwrap()
                        .find
                        .clone();
                    find.close();
                }
                assert!(pump_until(2000, || blk_ref.debug_snapshots()[0].folded));

                // 8. 多标签独立 source_mode + 阅读↔编辑保留 source_mode + 切标签/切模强制复位 preedit
                h.win.inner.toggle_source_mode(); // note-a 进入源码模式
                assert!(pump_until(2000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-a.md")
                        .is_some_and(|t| t.source_mode)
                }));
                // 阅读 <-> 编辑保留 source_mode
                h.win.inner.switch_edit_mode(); // -> 阅读态
                pump_ms(120);
                h.win.inner.switch_edit_mode(); // -> 回到编辑态
                assert!(
                    pump_until(2000, || {
                        h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get("note-a.md")
                            .is_some_and(|t| t.editing && t.source_mode)
                    }),
                    "reading <-> editing must preserve tab.source_mode"
                );

                // 打开 note-b 并切换为实时预览编辑态
                h.win.inner.open_note_at("note-b.md", None);
                assert!(pump_until(4000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-b.md")
                        .is_some_and(|t| t.reading_loaded)
                }));
                h.win.inner.switch_edit_mode();
                assert!(pump_until(3000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("note-b.md")
                        .is_some_and(|t| t.editing && !t.source_mode)
                }));
                assert!(!h.win.inner.source_mode_toggle.is_active());

                // A4：模拟 note-b 存在未清预编辑 -> 切标签到 note-a 时强制复位 note-b 的 preedit_active
                {
                    let st = h.win.inner.state.borrow();
                    let tb = st.tabs.get("note-b.md").unwrap();
                    tb.edit_view
                        .emit_by_name::<()>("preedit-changed", &[&"pinyin"]);
                    assert!(tb.live_preview.is_preedit_active());
                    assert!(tb.edit_state.borrow().preedit_active);
                }
                h.win.inner.open_note_at("note-a.md", None);
                pump_ms(80);
                assert!(h.win.inner.source_mode_toggle.is_active());
                {
                    let st = h.win.inner.state.borrow();
                    let tb = st.tabs.get("note-b.md").unwrap();
                    assert!(
                        !tb.live_preview.is_preedit_active()
                            && !tb.edit_state.borrow().preedit_active,
                        "tab switch must force preedit_active == false on deactivated tab"
                    );
                }

                // 9. .mmd 隔离：禁用源码模式按钮与 action，Ctrl+/ 忽略
                h.win.inner.open_note_at("diagram.mmd", None);
                assert!(pump_until(4000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("diagram.mmd")
                        .is_some_and(|t| t.reading_loaded)
                }));
                h.win.inner.switch_edit_mode();
                assert!(pump_until(3000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("diagram.mmd")
                        .is_some_and(|t| t.editing)
                }));
                assert!(!h.win.inner.source_mode_toggle.is_visible());
                let mmd_action_enabled = h
                    .win
                    .inner
                    .window
                    .lookup_action("toggle-source-mode")
                    .is_some_and(|a| a.is_enabled());
                assert!(
                    !mmd_action_enabled,
                    ".mmd must disable win.toggle-source-mode"
                );
                xtest.press_ctrl_key(gdk::Key::slash, pump_ms);
                assert!(
                    !h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("diagram.mmd")
                        .unwrap()
                        .source_mode,
                    "Ctrl+/ on .mmd must remain ignored"
                );
                h.cleanup();
            });

            log_guard.assert_zero_warnings("l19a_a3_real_xtest_ctrl_slash_source_mode");
        },
    );
}
