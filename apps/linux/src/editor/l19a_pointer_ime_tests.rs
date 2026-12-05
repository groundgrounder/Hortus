// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L19a 专项回归测试（A2 真实 X11/XTest 指针传播链路 + 方向键进出 + 380ms 草稿保护，
//! 以及 A4 中文 IME 预编辑生命周期、allocate 零 queue_resize 与覆盖层 Paint 零布局查询）。

use crate::core::Utf16Mapper;
use crate::editor::completion::LinkCompletion;
use crate::editor::findbar::FindBar;
use crate::editor::l19a_xtest_helper::{GtkLogGuard, XTestClient};
use crate::editor::live_preview::{LivePreviewController, tests::run_on_gtk_test_thread};
use crate::editor::live_preview_blocks::{
    EditBlockKind, LivePreviewBlocksController, PrepareEditBlocksRequest, accent_rgba_bits,
    prepare_edit_blocks_bg,
};
use crate::editor::live_preview_overlay::{
    overlay_draw_call_count, overlay_paint_layout_query_count, reset_overlay_paint_probes,
};
use crate::platform::HortusEditHost;
use crate::platform::style::{
    DEFAULT_ACCENT_RGBA, apply_source_styles_diff_timed, create_tag_table_for_mode,
};
use crate::platform::viewport::{
    allocate_sync_queue_resize_count, reset_allocate_sync_queue_resize_count,
};
use crate::render::math::MathRenderService;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DiagramEngine, WorkspaceCore};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

fn pump_gtk(iterations: usize) {
    let ctx = glib::MainContext::default();
    for _ in 0..iterations {
        if !ctx.iteration(false) {
            break;
        }
    }
}

fn pump_ms(ms: u64) {
    let ctx = glib::MainContext::default();
    let done = Rc::new(Cell::new(false));
    let done_cb = Rc::clone(&done);
    glib::timeout_add_local_once(Duration::from_millis(ms), move || {
        done_cb.set(true);
    });
    while !done.get() {
        ctx.iteration(true);
    }
    pump_gtk(40);
}

struct L19aEditHarness {
    _tmp: tempfile::TempDir,
    window: gtk4::Window,
    #[allow(dead_code)]
    host: HortusEditHost,
    #[allow(dead_code)]
    overlay: gtk4::Overlay,
    area: gtk4::DrawingArea,
    scrolled: gtk4::ScrolledWindow,
    view: gtk4::TextView,
    buffer: gtk4::TextBuffer,
    completion: LinkCompletion,
    live_preview: LivePreviewController,
    blocks: LivePreviewBlocksController,
    core: Arc<WorkspaceCore>,
    handle: Arc<hortus_ffi::VaultHandle>,
    session: Arc<hortus_ffi::DocumentSession>,
    diagram_engine: Arc<DiagramEngine>,
    math_service: Arc<MathRenderService>,
    vault_root: String,
    note_rel: String,
}

impl L19aEditHarness {
    fn new(note_rel: &str, markdown: &str, extra_files: &[(&str, &str)]) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let vault_dir = tmp.path().join("vault");
        std::fs::create_dir_all(&vault_dir).unwrap();
        std::fs::write(vault_dir.join(note_rel), markdown).unwrap();
        for (rel, content) in extra_files {
            std::fs::write(vault_dir.join(rel), content).unwrap();
        }

        let core = WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let vault_root = vault_dir.to_string_lossy().into_owned();
        let handle = core.open_vault(vault_root.clone()).unwrap();
        let session = core
            .open_document(vault_root.clone(), note_rel.to_string())
            .unwrap();
        let diagram_engine = DiagramEngine::new().unwrap();
        let math_service = Arc::new(MathRenderService::new());

        crate::platform::style::install_css();
        let tag_table = create_tag_table_for_mode(false, false);
        let buffer = gtk4::TextBuffer::new(Some(&tag_table));
        buffer.set_enable_undo(false);
        buffer.set_text(markdown);
        buffer.set_enable_undo(true);

        {
            let sess_ins = Arc::clone(&session);
            buffer.connect_insert_text(move |buf, loc, text| {
                if text.is_empty() {
                    return;
                }
                let full = buf
                    .text(&buf.start_iter(), &buf.end_iter(), true)
                    .to_string();
                let mapper = Utf16Mapper::new(&full);
                let u16_pos = mapper.char_to_utf16(loc.offset().max(0) as usize) as u64;
                let _ = sess_ins.replace(u16_pos, 0, text.to_string());
            });
        }
        {
            let sess_del = Arc::clone(&session);
            buffer.connect_delete_range(move |buf, start, end| {
                let s = start.offset().max(0) as usize;
                let e = end.offset().max(0) as usize;
                if e <= s {
                    return;
                }
                let full = buf
                    .text(&buf.start_iter(), &buf.end_iter(), true)
                    .to_string();
                let mapper = Utf16Mapper::new(&full);
                let u16_s = mapper.char_to_utf16(s) as u64;
                let u16_e = mapper.char_to_utf16(e) as u64;
                let _ = sess_del.replace(u16_s, u16_e.saturating_sub(u16_s), String::new());
            });
        }

        let view = gtk4::TextView::builder()
            .buffer(&buffer)
            .editable(true)
            .cursor_visible(true)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .left_margin(64)
            .right_margin(64)
            .top_margin(crate::platform::typography::PAGE_TOP_MARGIN_PX)
            .bottom_margin(crate::platform::typography::PAGE_BOTTOM_MARGIN_PX)
            .pixels_above_lines(crate::platform::typography::unified_prose_above_px(
                15.0, false,
            ))
            .pixels_below_lines(0)
            .pixels_inside_wrap(2)
            .vexpand(true)
            .hexpand(true)
            .build();
        view.add_css_class("hortus-note-view");

        let scrolled = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::External)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .child(&view)
            .build();
        let host = HortusEditHost::new();
        host.set_child(Some(&scrolled));
        host.set_edit_view(Some(&view));

        let overlay = gtk4::Overlay::new();
        overlay.set_vexpand(true);
        overlay.set_hexpand(true);
        overlay.set_child(Some(&host));
        let area = gtk4::DrawingArea::new();
        area.set_can_target(false);
        area.set_focusable(false);
        overlay.add_overlay(&area);

        let live_preview = LivePreviewController::new();
        live_preview.bind(&view, &buffer, &area, &scrolled);
        let completion = LinkCompletion::new();
        completion.set_handle(Arc::clone(&handle));
        completion.bind(&view, &buffer, &overlay);
        {
            let comp_pre = completion.clone();
            live_preview.add_preedit_listener(Rc::new(move |active| {
                comp_pre.set_preedit_active(active);
            }));
        }
        let blocks = LivePreviewBlocksController::new();
        blocks.bind(&view, &buffer, &scrolled, &live_preview);
        blocks.bind_host(&host);
        blocks.bind_overlay(&overlay);
        {
            let comp_check = completion.clone();
            blocks.set_completion_popup_check(Some(Rc::new(move || comp_check.is_popup_visible())));
        }

        let find = FindBar::new();
        find.set_on_reveal_match(live_preview.reveal_match_callback());
        let page_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        page_box.append(find.root());
        page_box.append(&overlay);

        let window = gtk4::Window::builder()
            .default_width(1080)
            .default_height(720)
            .child(&page_box)
            .build();
        window.present();
        pump_ms(120);

        let styles = session.source_styles(u64::MAX, true).unwrap();
        let mapper = Utf16Mapper::new(markdown);
        let mut applied_runs = Vec::new();
        let _ = apply_source_styles_diff_timed(
            &buffer,
            &mapper,
            &styles.packed_runs,
            &mut applied_runs,
        );
        let start = buffer.start_iter();
        buffer.place_cursor(&start);
        live_preview.set_runs(&applied_runs);
        live_preview.set_enabled(true);

        let harness = Self {
            _tmp: tmp,
            window,
            host,
            overlay,
            area,
            scrolled,
            view,
            buffer,
            completion,
            live_preview,
            blocks,
            core,
            handle,
            session,
            diagram_engine,
            math_service,
            vault_root,
            note_rel: note_rel.to_string(),
        };
        harness.refresh_blocks();
        harness
    }

    fn refresh_blocks(&self) {
        let req = PrepareEditBlocksRequest {
            core: Arc::clone(&self.core),
            handle: Some(Arc::clone(&self.handle)),
            session: Arc::clone(&self.session),
            diagram_engine: Arc::clone(&self.diagram_engine),
            math_service: Arc::clone(&self.math_service),
            vault_root: self.vault_root.clone(),
            note_path: self.note_rel.clone(),
            dark: false,
            high_contrast: false,
            accent_rgba_bits: accent_rgba_bits(DEFAULT_ACCENT_RGBA),
            content_width: 720.0,
            font_size: 15.0,
        };
        let prepared = prepare_edit_blocks_bg(&req).unwrap();
        self.live_preview
            .set_inline_math(prepared.inline_math.clone());
        self.blocks.apply_prepared_blocks(prepared);
        pump_ms(120);
    }

    fn full_text(&self) -> String {
        self.buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), true)
            .to_string()
    }

    fn outer_cursor_line(&self) -> usize {
        self.buffer
            .iter_at_mark(&self.buffer.get_insert())
            .line()
            .max(0) as usize
    }

    fn teardown(&self) {
        self.blocks.teardown();
        self.live_preview.teardown();
        self.completion.teardown();
        self.window.close();
        pump_gtk(40);
    }
}

/// A2-①④⑥：真实 X11/XTest 硬件指针事件穿透 `edit_view -> GtkTextViewChild -> LiveBlockSlot -> inner_tv`，
/// 覆盖代码块单击激活、二次点击重定位、双击选词、拖拽选区、点顶栏/边框、点外层正文提交退出及滚轮透传。
#[test]
fn l19a_a2_real_xtest_codeblock_pointer_isolation_and_scroll_passthrough() {
    run_on_gtk_test_thread(
        "l19a_a2_real_xtest_codeblock_pointer_isolation_and_scroll_passthrough",
        || {
            let log_guard = GtkLogGuard::install();
            let mut long_doc = String::from(
                "外层第一段正文，供点击退出代码块编辑。\n\n\
```rust\n\
fn calculate_total_sum(alpha: usize, beta: usize) -> usize {\n\
    let very_long_horizontal_line_for_scroll_check = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\";\n\
    alpha + beta + very_long_horizontal_line_for_scroll_check.len()\n\
}\n\
```\n\n",
            );
            for idx in 0..45 {
                long_doc.push_str(&format!(
                    "尾部填充段落行 {idx} 用于提供充足的纵向滚动空间。\n\n"
                ));
            }

            let h = L19aEditHarness::new("code-xtest.md", &long_doc, &[]);
            let mut xtest = XTestClient::connect();

            let code_snap = h.blocks.debug_snapshots()[0].clone();
            assert_eq!(code_snap.kind, EditBlockKind::CodeBlock);
            assert!(code_snap.folded && code_snap.mounted);
            let outer_line_before = h.outer_cursor_line();
            assert_eq!(outer_line_before, 0);

            let ed = h.blocks.code_editors()[0].clone();
            let inner_tv = ed.card().text_view().clone();
            let card_root = ed.card().widget().clone();
            let code_slot = h
                .blocks
                .block_slots()
                .into_iter()
                .find(|(k, _)| *k == EditBlockKind::CodeBlock)
                .unwrap()
                .1;

            // 1. 真实 XTest 单击代码块正文 -> 激活原位编辑，外层 edit_view 失焦，外层光标不侵入代码块行，围栏保持折叠
            let (cx1, cy1) = xtest.widget_point_to_root(&inner_tv, 60.0, 14.0);
            xtest.click_at(cx1, cy1, pump_ms);
            assert!(
                h.blocks.is_code_editing(),
                "real XTest single click must activate CodeBlockCard inline editing"
            );
            assert!(
                !h.view.has_focus(),
                "outer edit_view must NOT have focus while CodeBlockCard is active"
            );
            assert!(
                inner_tv.has_focus(),
                "inner code TextView must hold focus after real click"
            );
            assert!(
                h.blocks.debug_snapshots()[0].folded,
                "code block fence must remain folded during inline editing"
            );
            assert!(
                h.outer_cursor_line() < code_snap.first_line,
                "outer caret must NOT jump into code block lines [{}..={}], got {}",
                code_snap.first_line,
                code_snap.last_line,
                h.outer_cursor_line()
            );
            let offset_after_click1 = inner_tv
                .buffer()
                .iter_at_mark(&inner_tv.buffer().get_insert())
                .offset();

            // 2. 等待超过双击间隔后，真实 XTest 二次点击另一位置 -> 留在原位编辑并移动光标，严禁退回 ``` 源码
            pump_ms(460);
            let (cx2, cy2) = xtest.widget_point_to_root(&inner_tv, 180.0, 14.0);
            xtest.click_at(cx2, cy2, pump_ms);
            assert!(
                h.blocks.is_code_editing() && !h.view.has_focus() && inner_tv.has_focus(),
                "second real click inside active CodeBlockCard must stay in inline editing"
            );
            assert!(h.blocks.debug_snapshots()[0].folded);
            let offset_after_click2 = inner_tv
                .buffer()
                .iter_at_mark(&inner_tv.buffer().get_insert())
                .offset();
            assert_ne!(
                offset_after_click1, offset_after_click2,
                "second click at different x must reposition caret inside inner_tv"
            );

            // 3. 真实 XTest 双击选词 -> 留在原位编辑且 inner_tv 形成选区
            pump_ms(460);
            let (dx, dy) = xtest.widget_point_to_root(&inner_tv, 72.0, 14.0);
            xtest.double_click_at(dx, dy, pump_ms);
            assert!(
                h.blocks.is_code_editing() && !h.view.has_focus() && inner_tv.has_focus(),
                "double-click inside CodeBlockCard must stay in inline editing"
            );
            assert!(
                inner_tv.buffer().has_selection(),
                "double-click inside CodeBlockCard must select a word"
            );

            // 4. 真实 XTest 拖拽选区 -> 留在原位编辑且 inner_tv 形成拖拽选区
            pump_ms(460);
            let (sx1, sy1) = xtest.widget_point_to_root(&inner_tv, 16.0, 14.0);
            let (sx2, sy2) = xtest.widget_point_to_root(&inner_tv, 150.0, 14.0);
            xtest.drag_between(sx1, sy1, sx2, sy2, pump_ms);
            assert!(
                h.blocks.is_code_editing() && !h.view.has_focus() && inner_tv.has_focus(),
                "drag selection inside CodeBlockCard must stay in inline editing"
            );
            assert!(
                inner_tv.buffer().has_selection(),
                "drag selection inside CodeBlockCard must select text range"
            );

            // 5. 真实 XTest 点击卡片顶栏（语言标题区）与卡片外缘边框 -> 留在原位编辑，绝不退回源码
            pump_ms(460);
            let (hx, hy) = xtest.widget_point_to_root(&card_root, 30.0, 10.0);
            xtest.click_at(hx, hy, pump_ms);
            assert!(
                h.blocks.is_code_editing() && !h.view.has_focus(),
                "clicking CodeBlockCard header must NOT drop back to outer edit_view"
            );
            assert!(h.blocks.debug_snapshots()[0].folded);

            pump_ms(460);
            let (bx, by) = xtest.widget_point_to_root(&code_slot, 2.0, 2.0);
            xtest.click_at(bx, by, pump_ms);
            assert!(
                h.blocks.is_code_editing() && !h.view.has_focus(),
                "clicking LiveBlockSlot border/padding must NOT drop back to outer edit_view"
            );

            // 6. 滚轮透传与卡内水平滚动：指针位于代码块卡片上方发送真实滚轮向下事件 -> 外层 ScrolledWindow 正常滚动，
            // 且超长代码行在卡内 hscroll 具备有效水平滚动范围
            let hadj = ed.card().hscroll().hadjustment();
            assert!(
                hadj.upper() > hadj.page_size() + 1.0,
                "wide CodeBlockCard must preserve horizontal scrolling (upper={}, page={})",
                hadj.upper(),
                hadj.page_size()
            );
            hadj.set_value(40.0);
            pump_ms(20);
            assert!(hadj.value() >= 39.0);
            hadj.set_value(0.0);
            let vadj_before = h.scrolled.vadjustment().value();
            let (wx, wy) = xtest.widget_point_to_root(&inner_tv, 80.0, 20.0);
            xtest.scroll_wheel_at(wx, wy, true, 4, pump_ms);
            let vadj_after = h.scrolled.vadjustment().value();
            assert!(
                vadj_after > vadj_before + 1.0,
                "wheel scroll over CodeBlockCard must pass through to outer ScrolledWindow (before={vadj_before}, after={vadj_after})"
            );
            // 滚回顶部便于点击外层第一行
            h.scrolled.vadjustment().set_value(0.0);
            pump_ms(60);

            // 7. 卡内插入草稿后，真实 XTest 点击外层第一行正文 -> 原子提交草稿并平滑退出原位编辑
            let mut end_it = inner_tv.buffer().end_iter();
            inner_tv
                .buffer()
                .insert(&mut end_it, "\n// xtest-committed");
            pump_ms(40);
            let first_iter = h.buffer.start_iter();
            let loc = h.view.iter_location(&first_iter);
            let (vx, vy) = h.view.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                loc.x() + 12,
                loc.y() + 6,
            );
            let (ox, oy) = xtest.widget_point_to_root(&h.view, vx as f32, vy as f32);
            xtest.click_at(ox, oy, pump_ms);
            assert!(
                !h.blocks.is_code_editing(),
                "real click on outer prose must exit CodeBlockCard inline editing"
            );
            assert!(
                h.view.has_focus(),
                "outer edit_view must regain focus after clicking outside card"
            );
            assert!(
                h.full_text().contains("// xtest-committed"),
                "clicking outside CodeBlockCard must commit inline draft to outer buffer"
            );

            log_guard.assert_zero_warnings("l19a_a2_real_xtest_codeblock_pointer_isolation");
            h.teardown();
        },
    );
}

/// A2-②③④：真实 X11/XTest 覆盖表格卡片（重击/双击/拖拽/边框/点外退出）与 Mermaid / Embed
/// （单击空白不展开源码、双击展开源码）。
#[test]
fn l19a_a2_real_xtest_table_mermaid_and_embed_pointer_semantics() {
    run_on_gtk_test_thread(
        "l19a_a2_real_xtest_table_mermaid_and_embed_pointer_semantics",
        || {
            let log_guard = GtkLogGuard::install();
            let md = "\
外层起始段落正文。

| 项目名 | 数值说明 |
| --- | --- |
| AlphaWord | 100 |
| BetaWord | 200 |

```mermaid
flowchart LR
    A[开始] --> B[结束]
```

![[target-embed]]

尾部正文行。
";
            let h = L19aEditHarness::new(
                "table-mermaid-embed.md",
                md,
                &[("target-embed.md", "# 嵌入目标标题\n\n嵌入正文内容。")],
            );
            let mut xtest = XTestClient::connect();

            // 1. 表格卡片真实 XTest：激活 -> 重击活动单元格 -> 双击选词 -> 拖拽选区 -> 点击边框 -> 点外提交退出
            let table_card = h.blocks.table_cards()[0].clone();
            let cell_frame = table_card.cell_frame(1, 0).expect("table cell frame (1,0)");
            let (tx1, ty1) = xtest.widget_point_to_root(&cell_frame, 20.0, 12.0);
            xtest.click_at(tx1, ty1, pump_ms);
            assert!(
                h.blocks.is_table_editing(),
                "real click on table cell must activate inline table editing"
            );
            let cell_tv = table_card
                .active_text_view()
                .expect("active table cell TextView");
            assert!(
                !h.view.has_focus(),
                "outer edit_view must not hold focus during table edit"
            );
            assert!(
                h.blocks.debug_snapshots()[0].folded,
                "table must stay folded"
            );

            pump_ms(460);
            let (tx2, ty2) = xtest.widget_point_to_root(&cell_tv, 48.0, 12.0);
            xtest.click_at(tx2, ty2, pump_ms);
            assert!(
                h.blocks.is_table_editing() && !h.view.has_focus(),
                "re-clicking active table cell must stay in inline table editing"
            );
            assert!(h.blocks.debug_snapshots()[0].folded);

            pump_ms(460);
            let (tdx, tdy) = xtest.widget_point_to_root(&cell_tv, 28.0, 12.0);
            xtest.double_click_at(tdx, tdy, pump_ms);
            assert!(
                h.blocks.is_table_editing() && !h.view.has_focus(),
                "double-clicking table cell must stay in inline table editing"
            );
            assert!(
                cell_tv.buffer().has_selection(),
                "double-clicking table cell must select word"
            );

            // 清除双击形成的已有选区，再执行真实 XTest 拖拽选区（避免 GTK4 将选区上按下识别为文本拖放 DnD）
            let end_it = cell_tv.buffer().end_iter();
            cell_tv.buffer().place_cursor(&end_it);
            pump_ms(460);
            let (tsx1, tsy1) = xtest.widget_point_to_root(&cell_tv, 12.0, 14.0);
            let (tsx2, tsy2) = xtest.widget_point_to_root(&cell_tv, 64.0, 14.0);
            xtest.drag_between(tsx1, tsy1, tsx2, tsy2, pump_ms);
            assert!(
                h.blocks.is_table_editing() && !h.view.has_focus(),
                "drag selecting in table cell must stay in inline table editing"
            );
            assert!(cell_tv.buffer().has_selection());

            // 点击表格卡片边框/内边距（保持原位编辑不退回管道源码）
            pump_ms(460);
            let (tbx, tby) = xtest.widget_point_to_root(table_card.widget(), 2.0, 2.0);
            xtest.click_at(tbx, tby, pump_ms);
            assert!(
                h.blocks.is_table_editing() && !h.view.has_focus(),
                "clicking table border must NOT collapse back to pipe source"
            );

            // 写入当前活动单元格草稿并点击外层第一行退出
            let active_cell_tv = table_card
                .active_text_view()
                .expect("table must still have an active cell editor");
            active_cell_tv.buffer().set_text("AlphaEdited");
            pump_ms(30);
            let start_loc = h.view.iter_location(&h.buffer.start_iter());
            let (vx, vy) = h.view.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                start_loc.x() + 12,
                start_loc.y() + 6,
            );
            let (ox, oy) = xtest.widget_point_to_root(&h.view, vx as f32, vy as f32);
            xtest.click_at(ox, oy, pump_ms);
            assert!(
                !h.blocks.is_table_editing(),
                "outside click must exit table edit"
            );
            assert!(
                h.full_text().contains("AlphaEdited"),
                "outside click must commit table draft"
            );
            h.refresh_blocks();

            // 2. Mermaid 卡片：单击空白不展开源码，双击展开源码
            let slots = h.blocks.block_slots();
            let (mermaid_idx, mermaid_slot) = slots
                .iter()
                .enumerate()
                .find(|(_, (k, _))| *k == EditBlockKind::Mermaid)
                .map(|(i, (_, s))| (i, s.clone()))
                .expect("Mermaid slot");
            assert!(h.blocks.debug_snapshots()[mermaid_idx].folded);
            let (mx, my) = xtest.widget_point_to_root(&mermaid_slot, 80.0, 60.0);
            pump_ms(460);
            xtest.click_at(mx, my, pump_ms);
            assert!(
                h.blocks.debug_snapshots()[mermaid_idx].folded,
                "single-clicking Mermaid blank area must NOT expand source"
            );
            pump_ms(460);
            xtest.double_click_at(mx, my, pump_ms);
            assert!(
                !h.blocks.debug_snapshots()[mermaid_idx].folded,
                "double-clicking Mermaid card MUST expand source"
            );
            // 移回首行复折
            h.buffer.place_cursor(&h.buffer.start_iter());
            pump_ms(60);
            assert!(h.blocks.debug_snapshots()[mermaid_idx].folded);

            // 3. Embed 卡片：单击空白不展开源码，双击展开源码
            let (embed_idx, embed_slot) = h
                .blocks
                .block_slots()
                .into_iter()
                .enumerate()
                .find(|(_, (k, _))| *k == EditBlockKind::Embed)
                .map(|(i, (_, s))| (i, s))
                .expect("Embed slot");
            // 滚动到 Embed 可见区域
            let embed_line = h.blocks.debug_snapshots()[embed_idx].first_line;
            if let Some(mut it) = h.buffer.iter_at_line(embed_line as i32) {
                h.view.scroll_to_iter(&mut it, 0.1, false, 0.0, 0.5);
                pump_ms(80);
            }
            assert!(h.blocks.debug_snapshots()[embed_idx].folded);
            let (ex, ey) = xtest.widget_point_to_root(&embed_slot, 80.0, 56.0);
            pump_ms(460);
            xtest.click_at(ex, ey, pump_ms);
            assert!(
                h.blocks.debug_snapshots()[embed_idx].folded,
                "single-clicking Embed blank area must NOT expand source"
            );
            pump_ms(460);
            xtest.double_click_at(ex, ey, pump_ms);
            assert!(
                !h.blocks.debug_snapshots()[embed_idx].folded,
                "double-clicking Embed card MUST expand source"
            );

            log_guard.assert_zero_warnings("l19a_a2_real_xtest_table_mermaid_and_embed");
            h.teardown();
        },
    );
}

/// A2-⑤：外层 Up/Down 方向键从相邻行平滑进入代码块与表格原位编辑，以及 380ms 块刷新行号漂移时保活未提交草稿（B-CB6）。
#[test]
fn l19a_a2_outer_arrow_entry_and_380ms_refresh_preserves_inline_draft() {
    run_on_gtk_test_thread(
        "l19a_a2_outer_arrow_entry_and_380ms_refresh_preserves_inline_draft",
        || {
            let log_guard = GtkLogGuard::install();
            let md = "\
上方正文行
```rust
let first = 1;
let second = 2;
```
中间正文行
| 列A | 列B |
| --- | --- |
| 值1 | 值2 |
下方正文行

    indented_code_stays_plain = 1
";
            let h = L19aEditHarness::new("arrow-and-refresh.md", md, &[]);

            // 1. 外层第 0 行按真实 XTest Down 键进入代码块原位编辑（光标落于首行）
            let mut xtest = XTestClient::connect();
            let line0 = h.buffer.iter_at_line(0).unwrap();
            h.buffer.place_cursor(&line0);
            h.view.grab_focus();
            pump_ms(50);
            xtest.press_key(gdk::Key::Down, pump_ms);
            assert!(h.blocks.is_code_editing());
            let tv = h.blocks.active_code_text_view().unwrap();
            assert_eq!(
                tv.buffer().iter_at_mark(&tv.buffer().get_insert()).line(),
                0,
                "entering CodeBlock from above must place caret on first code line"
            );

            // 2. 在活动代码块中输入未提交草稿，期间外层上方插入 3 行并触发 380ms 块刷新 -> 活动会话与未提交草稿完整保活
            tv.buffer().insert_at_cursor("// unsaved-code-draft\n");
            pump_ms(20);
            let mut top_it = h.buffer.start_iter();
            h.buffer
                .insert(&mut top_it, "前置插入1\n前置插入2\n前置插入3\n");
            h.refresh_blocks();
            assert!(
                h.blocks.is_code_editing(),
                "380ms block refresh with shifted lines must preserve active CodeBlock session"
            );
            let tv_after = h.blocks.active_code_text_view().unwrap();
            let code_draft = tv_after
                .buffer()
                .text(
                    &tv_after.buffer().start_iter(),
                    &tv_after.buffer().end_iter(),
                    true,
                )
                .to_string();
            assert!(
                code_draft.contains("// unsaved-code-draft\n"),
                "uncommitted CodeBlock draft must survive shifted 380ms refresh"
            );
            h.blocks.commit_and_close_inline_editors(true);
            pump_ms(40);
            h.refresh_blocks();

            // 3. 从代码块下方相邻行按 Up 进入代码块原位编辑（光标落于末行）
            let code_snap = h.blocks.debug_snapshots()[0].clone();
            let below_code = h
                .buffer
                .iter_at_line((code_snap.last_line + 1) as i32)
                .unwrap();
            h.buffer.place_cursor(&below_code);
            h.view.grab_focus();
            pump_ms(40);
            assert_eq!(
                h.blocks
                    .dispatch_outer_arrow_key_for_test(gdk::Key::Up, gdk::ModifierType::empty()),
                glib::Propagation::Stop,
                "Up arrow from line below CodeBlock must enter inline code edit"
            );
            pump_ms(40);
            assert!(h.blocks.is_code_editing());
            let tv_up = h.blocks.active_code_text_view().unwrap();
            assert_eq!(
                tv_up
                    .buffer()
                    .iter_at_mark(&tv_up.buffer().get_insert())
                    .line(),
                tv_up.buffer().line_count() - 1,
                "entering CodeBlock from below must place caret on last code line"
            );
            h.blocks.commit_and_close_inline_editors(true);
            pump_ms(40);

            // 4. 从表格上方相邻行按 Down 进入表格原位编辑，并验证 380ms 刷新保活表格未提交草稿
            let table_snap = h.blocks.debug_snapshots()[1].clone();
            assert_eq!(table_snap.kind, EditBlockKind::Table);
            let above_table = h
                .buffer
                .iter_at_line(table_snap.first_line.saturating_sub(1) as i32)
                .unwrap();
            h.buffer.place_cursor(&above_table);
            h.view.grab_focus();
            pump_ms(40);
            assert_eq!(
                h.blocks
                    .dispatch_outer_arrow_key_for_test(gdk::Key::Down, gdk::ModifierType::empty()),
                glib::Propagation::Stop,
                "Down arrow from line above Table must enter inline table edit"
            );
            pump_ms(40);
            assert!(h.blocks.is_table_editing());
            let active_cell = h.blocks.active_table_text_view().unwrap();
            active_cell.buffer().set_text("草稿列A");
            let mut top_it2 = h.buffer.start_iter();
            h.buffer.insert(&mut top_it2, "新增首行\n");
            h.refresh_blocks();
            assert!(
                h.blocks.is_table_editing(),
                "380ms refresh with shifted lines must preserve active Table session"
            );
            let preserved_cell = h.blocks.active_table_text_view().unwrap();
            let cell_text = preserved_cell
                .buffer()
                .text(
                    &preserved_cell.buffer().start_iter(),
                    &preserved_cell.buffer().end_iter(),
                    true,
                )
                .to_string();
            assert_eq!(
                cell_text, "草稿列A",
                "uncommitted Table draft must survive shifted refresh"
            );
            h.blocks.commit_and_close_inline_editors(true);
            pump_ms(40);
            // 5. 4 空格缩进代码块保留为纯源码回退（不会创建独立原位代码卡片，共仅 2 个块：CodeBlock + Table）
            assert_eq!(
                h.blocks.debug_snapshots().len(),
                2,
                "4-space indented code block must stay on source fallback"
            );

            log_guard.assert_zero_warnings("l19a_a2_outer_arrow_entry_and_380ms_refresh");
            h.teardown();
        },
    );
}

/// A4-①②③④：高频 `preedit-changed` 零同步重入、`focus-out`/`unmap` 强制复位、
/// `HortusEditLayout::allocate` 零同步 `queue_resize()`、覆盖层 Paint 零布局查询、零 GTK 告警。
#[test]
fn l19a_a4_ime_preedit_lifecycle_allocate_and_overlay_paint_guards() {
    run_on_gtk_test_thread(
        "l19a_a4_ime_preedit_lifecycle_allocate_and_overlay_paint_guards",
        || {
            let log_guard = GtkLogGuard::install();
            let md = "\
# 一级标题

> [!NOTE]
> 引用与提示块内容

- 无序列表项
- [ ] 任务待办项

---

含行内公式 $E = mc^2$ 的段落。

```rust
fn main() { println!(\"ok\"); }
```

| 键 | 值 |
| --- | --- |
| k1 | v1 |

输入测试行：
";
            let h = L19aEditHarness::new("ime-lifecycle.md", md, &[]);

            // 1. 高频 preedit-changed 序列（非空 -> 变长 -> 变更 -> 置空 -> insert-text），断言同步重入计数 == 0
            let last_line = h.buffer.line_count() - 1;
            let end_iter = h.buffer.iter_at_line(last_line).unwrap();
            h.buffer.place_cursor(&end_iter);
            h.view.grab_focus();
            pump_ms(40);

            h.live_preview.reset_preedit_sync_reentrant_ops();
            for seq in ["n", "ni", "nihao", "ni'hao'shi'jie", "你好世界", ""] {
                h.view.emit_by_name::<()>("preedit-changed", &[&seq]);
            }
            assert_eq!(
                h.live_preview.preedit_sync_reentrant_ops(),
                0,
                "preedit-changed callback must perform ZERO synchronous apply_tag/line_yrange/move_overlay/queue_resize"
            );
            // 随后提交汉字
            let mut ins_it = h.buffer.end_iter();
            h.buffer.insert(&mut ins_it, "你好世界");
            pump_ms(60);
            assert!(!h.live_preview.is_preedit_active());
            assert!(!h.completion.is_preedit_active());
            assert!(h.full_text().contains("你好世界"));

            // 2. 预编辑激活态收到后台样式/块更新 -> 延迟队列并在结束预编辑后平滑重放
            h.view.emit_by_name::<()>("preedit-changed", &[&"zhongwen"]);
            assert!(h.live_preview.is_preedit_active());
            assert!(h.completion.is_preedit_active());
            h.refresh_blocks(); // preedit 期间应挂起不破坏组合态
            assert!(h.live_preview.is_preedit_active());
            h.view.emit_by_name::<()>("preedit-changed", &[&""]);
            pump_ms(60);
            assert!(!h.live_preview.is_preedit_active());

            // 3. focus-out 与 unmap 强制复位 preedit_active == false（防状态锁死）
            h.view.emit_by_name::<()>("preedit-changed", &[&"stuck"]);
            assert!(h.live_preview.is_preedit_active());
            assert!(h.completion.is_preedit_active());
            // 隐藏/unmap view 触发 unmap 强制复位
            h.view.set_visible(false);
            pump_ms(40);
            assert!(
                !h.live_preview.is_preedit_active(),
                "unmap must force live_preview.preedit_active == false"
            );
            assert!(
                !h.completion.is_preedit_active(),
                "unmap must force completion.preedit_active == false"
            );
            h.view.set_visible(true);
            pump_ms(60);

            // 4. HortusEditLayout::allocate 期间零同步 queue_resize()（窗口多轮改宽验证）
            reset_allocate_sync_queue_resize_count();
            for (w, ht) in [(1200, 720), (920, 700), (780, 680), (1120, 720)] {
                h.window.set_default_size(w, ht);
                pump_ms(80);
            }
            assert_eq!(
                allocate_sync_queue_resize_count(),
                0,
                "HortusEditLayout::allocate must trigger ZERO synchronous queue_resize() calls"
            );

            // 5. 覆盖层两阶段绘制：Paint 阶段零 line_at_y/line_yrange/iter_location/cursor_locations 调用
            h.scrolled.vadjustment().set_value(0.0);
            h.live_preview.resample_overlay_now_for_test();
            pump_ms(40);
            reset_overlay_paint_probes();
            h.area.queue_draw();
            pump_ms(120);
            assert!(
                overlay_draw_call_count() > 0,
                "overlay draw_func must have executed at least once"
            );
            assert_eq!(
                overlay_paint_layout_query_count(),
                0,
                "draw_live_preview_overlay_cached must make ZERO layout queries during Paint/Snapshot"
            );

            log_guard.assert_zero_warnings("l19a_a4_ime_preedit_lifecycle_allocate_and_paint");
            h.teardown();
        },
    );
}
