// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L10b 编辑态块级原地实时预览专项自动化单测（对应验收项 A2 ①–⑧）。

use crate::core::Utf16Mapper;
use crate::editor::findbar::FindBar;
use crate::editor::live_preview::{LivePreviewController, tests::run_on_gtk_test_thread};
use crate::editor::live_preview_blocks::{
    EditBlockKind, LiveBlockHostCallbacks, LiveBlockSlot, LivePreviewBlocksController,
    PrepareEditBlocksRequest, accent_rgba_bits, prepare_edit_blocks_bg,
};
use crate::platform::HortusEditHost;
use crate::platform::style::{
    ThemeContext, apply_source_styles_diff_timed, create_edit_tag_table, create_tag_table_for_mode,
};
use crate::render::math::MathRenderService;
use crate::test_support::pump_until_ms as pump_until;
use gtk4::cairo;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DiagramEngine, WorkspaceCore};
use std::path::Path;
use std::sync::Arc;

const FOUR_BLOCKS_SAMPLE: &str = "\
# 块级实时预览综合文档

首段正文保留普通段落样式与 **行内加粗**。

```mermaid
flowchart LR
    A[开始] --> B[解析] --> C[渲染]
```

公式前的过渡正文。

$$
\\int_0^1 x^2 \\, dx = \\frac{1}{3}
$$

图片前的过渡正文。

![测试样例图](sample.png)

表格前的过渡正文。

| 指标项 | 说明 | 状态 |
| --- | :---: | ---: |
| Alpha | 原生块级渲染 | 100 |
| Beta | 零缓冲侵入 | 200 |

尾段正文用于验证末尾换行不被吞没。
";

fn write_sample_png(path: &Path) {
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 240, 120).unwrap();
    {
        let cr = cairo::Context::new(&surface).unwrap();
        cr.set_source_rgb(0.18, 0.45, 0.78);
        let _ = cr.paint();
        cr.set_source_rgb(0.95, 0.97, 1.0);
        cr.rectangle(24.0, 24.0, 192.0, 72.0);
        let _ = cr.fill();
    }
    let mut file = std::fs::File::create(path).unwrap();
    surface.write_to_png(&mut file).unwrap();
}

fn pump_gtk(iterations: usize) {
    let ctx = glib::MainContext::default();
    for _ in 0..iterations {
        if !ctx.iteration(false) {
            break;
        }
    }
}

fn count_slot_children(root: &impl IsA<gtk4::Widget>) -> usize {
    let mut count = 0usize;
    let mut child = root.first_child();
    while let Some(w) = child {
        if w.is::<LiveBlockSlot>() {
            count += 1;
        } else {
            count += count_slot_children(&w);
        }
        child = w.next_sibling();
    }
    count
}

fn count_visible_slot_children(root: &impl IsA<gtk4::Widget>) -> usize {
    let mut count = 0usize;
    let mut child = root.first_child();
    while let Some(w) = child {
        if w.is::<LiveBlockSlot>() {
            if w.is_visible() {
                count += 1;
            }
        } else {
            count += count_visible_slot_children(&w);
        }
        child = w.next_sibling();
    }
    count
}

struct TestBlockHarness {
    _tmp: tempfile::TempDir,
    window: gtk4::Window,
    host: HortusEditHost,
    view: gtk4::TextView,
    buffer: gtk4::TextBuffer,
    find: FindBar,
    live_preview: LivePreviewController,
    blocks: LivePreviewBlocksController,
    core: Arc<WorkspaceCore>,
    handle: Arc<hortus_ffi::VaultHandle>,
    session: Arc<hortus_ffi::DocumentSession>,
    diagram_engine: Arc<DiagramEngine>,
    math_service: Arc<MathRenderService>,
    vault_root: String,
    note_rel: String,
    raw_text: String,
}

impl TestBlockHarness {
    fn new(note_rel: &str, markdown: &str, dark: bool) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let vault_dir = tmp.path().join("vault");
        std::fs::create_dir_all(&vault_dir).unwrap();
        write_sample_png(&vault_dir.join("sample.png"));
        std::fs::write(vault_dir.join(note_rel), markdown).unwrap();
        std::fs::write(vault_dir.join("OtherNote.md"), "# Other Note\n\nBody.\n").unwrap();

        let core = WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let vault_root = vault_dir.to_string_lossy().into_owned();
        let handle = core.open_vault(vault_root.clone()).unwrap();
        handle.update_search_index(vec![note_rel.to_string(), "OtherNote.md".into()], vec![]);
        let session = core
            .open_document(vault_root.clone(), note_rel.to_string())
            .unwrap();
        let diagram_engine = DiagramEngine::new().unwrap();
        let math_service = Arc::new(MathRenderService::new());

        crate::platform::style::install_css();
        let tag_table = create_tag_table_for_mode(dark, false);
        let buffer = gtk4::TextBuffer::new(Some(&tag_table));
        buffer.set_enable_undo(false);
        buffer.set_text(markdown);
        buffer.set_enable_undo(true);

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
        overlay.set_child(Some(&host));
        let area = gtk4::DrawingArea::new();
        area.set_can_target(false);
        area.set_focusable(false);
        overlay.add_overlay(&area);

        let live_preview = LivePreviewController::new();
        live_preview.bind(&view, &buffer, &area, &scrolled);
        let blocks = LivePreviewBlocksController::new();
        blocks.bind(&view, &buffer, &scrolled, &live_preview);
        blocks.bind_host(&host);
        blocks.bind_overlay(&overlay);

        let find = FindBar::new();
        find.set_on_reveal_match(live_preview.reveal_match_callback());
        let page_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        page_box.append(find.root());
        page_box.append(&overlay);

        let window = gtk4::Window::builder()
            .default_width(1160)
            .default_height(920)
            .child(&page_box)
            .build();
        window.present();
        pump_gtk(60);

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
        let is_mmd = note_rel.to_ascii_lowercase().ends_with(".mmd");
        live_preview.set_enabled(!is_mmd);

        let harness = Self {
            _tmp: tmp,
            window,
            host,
            view,
            buffer,
            find,
            live_preview,
            blocks,
            core,
            handle,
            session,
            diagram_engine,
            math_service,
            vault_root,
            note_rel: note_rel.to_string(),
            raw_text: markdown.to_string(),
        };
        harness.prepare_and_apply_bg(dark);
        harness
    }

    fn prepare_and_apply_bg(&self, dark: bool) {
        let col_w = self.blocks.effective_column_width(820.0);
        let req = PrepareEditBlocksRequest {
            note_path: self.note_rel.clone(),
            vault_root: self.vault_root.clone(),
            session: Arc::clone(&self.session),
            core: Arc::clone(&self.core),
            handle: Some(Arc::clone(&self.handle)),
            diagram_engine: Arc::clone(&self.diagram_engine),
            math_service: Arc::clone(&self.math_service),
            content_width: col_w,
            font_size: 15.0,
            dark,
            high_contrast: false,
            accent_rgba_bits: accent_rgba_bits(ThemeContext::current().accent),
        };
        // 真实工作线程后台准备，验证零主线程阻塞
        let mut payload = std::thread::spawn(move || prepare_edit_blocks_bg(&req))
            .join()
            .unwrap()
            .unwrap();
        self.live_preview
            .set_inline_math(std::mem::take(&mut payload.inline_math));
        self.blocks.apply_prepared_blocks(payload);
        pump_gtk(80);
        self.blocks.reposition_now();
        pump_gtk(40);
    }

    fn place_cursor_on_line(&self, line: usize) {
        let iter = self.buffer.iter_at_line(line as i32).unwrap();
        self.buffer.place_cursor(&iter);
        pump_gtk(40);
        self.blocks.reposition_now();
        pump_gtk(20);
    }

    fn teardown_all(&self) {
        self.find.teardown();
        self.blocks.teardown();
        self.live_preview.teardown();
        self.host.clear_timers();
        self.window.close();
        pump_gtk(40);
    }
}

#[test]
fn live_preview_blocks_01_four_block_types_fold_mount_and_preserve_raw_buffer() {
    run_on_gtk_test_thread(
        "live_preview_blocks_01_four_block_types_fold_mount_and_preserve_raw_buffer",
        || {
            let h = TestBlockHarness::new("four-blocks.md", FOUR_BLOCKS_SAMPLE, false);
            let snaps = h.blocks.debug_snapshots();
            assert_eq!(snaps.len(), 4, "expected 4 renderable blocks: {snaps:?}");

            let kinds: Vec<EditBlockKind> = snaps.iter().map(|s| s.kind).collect();
            assert_eq!(
                kinds,
                vec![
                    EditBlockKind::Mermaid,
                    EditBlockKind::DisplayMath,
                    EditBlockKind::Image,
                    EditBlockKind::Table,
                ]
            );

            let hidden_tag = h.buffer.tag_table().lookup("live_hidden").unwrap();
            let masked_tag = h.buffer.tag_table().lookup("live_masked").unwrap();
            for s in &snaps {
                assert!(
                    s.folded,
                    "block {:?} should be folded when inactive",
                    s.kind
                );
                assert!(s.mounted, "block {:?} should mount overlay widget", s.kind);
                assert!(!s.dirty, "block {:?} should be clean after prepare", s.kind);
                assert!(
                    s.applied_pad_px.is_some(),
                    "block {:?} should have live_block_pad_* applied",
                    s.kind
                );
                assert!(
                    s.size.0 >= 160 && s.size.1 >= 24,
                    "invalid size {:?}",
                    s.size
                );

                let anchor = h.buffer.iter_at_line(s.first_line as i32).unwrap();
                assert!(
                    anchor.has_tag(&masked_tag),
                    "anchor line {} for {:?} must carry live_masked",
                    s.first_line,
                    s.kind
                );
                let mut last_end = h.buffer.iter_at_line(s.last_line as i32).unwrap();
                if !last_end.ends_line() {
                    let _ = last_end.forward_to_line_end();
                }
                // last_line 之后的换行符绝不能被 live_hidden 吞掉
                assert!(
                    !last_end.has_tag(&hidden_tag),
                    "trailing newline after last_line {} for {:?} must remain visible",
                    s.last_line,
                    s.kind
                );
            }

            assert_eq!(count_slot_children(&h.view), 4);
            let raw_in_buf = h
                .buffer
                .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                .to_string();
            assert_eq!(
                raw_in_buf, h.raw_text,
                "edit_buffer text must stay 100% unchanged"
            );
            assert!(
                !raw_in_buf.contains('\u{fffc}'),
                "edit_buffer must never contain U+FFFC / TextChildAnchor"
            );

            h.teardown_all();
        },
    );
}

#[test]
fn live_preview_blocks_02_cursor_click_edit_and_findbar_expand_and_refold() {
    run_on_gtk_test_thread(
        "live_preview_blocks_02_cursor_click_edit_and_findbar_expand_and_refold",
        || {
            let h = TestBlockHarness::new("interactive.md", FOUR_BLOCKS_SAMPLE, false);
            let initial = h.blocks.debug_snapshots();
            assert_eq!(initial.len(), 4);

            // 1. 光标移入 Mermaid 块：仅 Mermaid 展开源码并卸载覆盖控件，其余 3 块保持渲染
            let mermaid_line = initial[0].first_line + 1;
            h.place_cursor_on_line(mermaid_line);
            let after_cursor = h.blocks.debug_snapshots();
            assert!(!after_cursor[0].folded && !after_cursor[0].mounted);
            assert!(after_cursor[0].applied_pad_px.is_none());
            assert!(after_cursor[1..].iter().all(|s| s.folded && s.mounted));
            assert_eq!(count_visible_slot_children(&h.view), 3);

            // 移出回到首行：Mermaid 自动恢复折叠与渲染
            h.place_cursor_on_line(0);
            let after_leave = h.blocks.debug_snapshots();
            assert!(after_leave.iter().all(|s| s.folded && s.mounted));
            assert_eq!(count_visible_slot_children(&h.view), 4);

            // 2. 触发公式块进入源码：光标自动跳入块内并立即展开源码
            assert!(h.blocks.enter_block_source_by_index(1));
            pump_gtk(40);
            let after_click = h.blocks.debug_snapshots();
            let cursor_line = h.buffer.iter_at_mark(&h.buffer.get_insert()).line().max(0) as usize;
            assert!(
                cursor_line >= after_click[1].first_line && cursor_line <= after_click[1].last_line,
                "cursor_line={cursor_line} should be inside math block [{}..={}]",
                after_click[1].first_line,
                after_click[1].last_line
            );
            assert!(!after_click[1].folded && !after_click[1].mounted);
            assert!(after_click[0].folded && after_click[2].folded && after_click[3].folded);

            // 移回首行恢复全部渲染
            h.place_cursor_on_line(0);
            assert_eq!(count_visible_slot_children(&h.view), 4);

            // 3. FindBar 命中表格内源码（"Alpha"）：立即展开表格并卸载覆盖控件；关闭 FindBar 后恢复渲染
            h.find.bind(&h.view, &h.buffer, true);
            h.find.open(false);
            h.find.set_query("Alpha");
            pump_gtk(40);
            let after_find = h.blocks.debug_snapshots();
            assert!(
                !after_find[3].folded && !after_find[3].mounted,
                "FindBar match inside table must unfold table: {:?}",
                after_find[3]
            );
            assert_eq!(count_visible_slot_children(&h.view), 3);

            h.find.close();
            pump_gtk(40);
            let after_close_find = h.blocks.debug_snapshots();
            assert!(
                after_close_find[3].folded && after_close_find[3].mounted,
                "closing FindBar must refold table"
            );
            assert_eq!(count_visible_slot_children(&h.view), 4);

            h.teardown_all();
        },
    );
}

#[test]
fn live_preview_blocks_03_ctrl_a_and_cross_block_selection_expose_raw_markdown() {
    run_on_gtk_test_thread(
        "live_preview_blocks_03_ctrl_a_and_cross_block_selection_expose_raw_markdown",
        || {
            let h = TestBlockHarness::new("selection.md", FOUR_BLOCKS_SAMPLE, false);
            let snaps = h.blocks.debug_snapshots();
            assert_eq!(snaps.len(), 4);

            // 1. 跨 Mermaid 与公式块的选区：两块均展开并露出完整原始源码
            let sel_start = h.buffer.iter_at_line(snaps[0].first_line as i32).unwrap();
            let mut sel_end = h.buffer.iter_at_line(snaps[1].last_line as i32).unwrap();
            if !sel_end.ends_line() {
                let _ = sel_end.forward_to_line_end();
            }
            h.buffer.select_range(&sel_start, &sel_end);
            pump_gtk(40);
            let mid = h.blocks.debug_snapshots();
            assert!(!mid[0].folded && !mid[0].mounted);
            assert!(!mid[1].folded && !mid[1].mounted);
            assert!(mid[2].folded && mid[3].folded);
            let visible_slice = h.buffer.text(&sel_start, &sel_end, false).to_string();
            let raw_slice = h.buffer.text(&sel_start, &sel_end, true).to_string();
            assert_eq!(visible_slice, raw_slice);

            // 2. Ctrl+A 全选：全部 4 块展开，零覆盖控件，可见文本 100% 等于原始 Markdown 源码
            let start = h.buffer.start_iter();
            let end = h.buffer.end_iter();
            h.buffer.select_range(&start, &end);
            pump_gtk(40);
            let all = h.blocks.debug_snapshots();
            assert!(all.iter().all(|s| !s.folded && !s.mounted));
            assert_eq!(count_slot_children(&h.view), 0);
            let visible_all = h.buffer.text(&start, &end, false).to_string();
            assert_eq!(visible_all, h.raw_text);

            // 取消选区回到首行后恢复全部 4 块原地渲染
            h.place_cursor_on_line(0);
            assert_eq!(count_slot_children(&h.view), 4);

            h.teardown_all();
        },
    );
}

#[test]
fn live_preview_blocks_04_fold_unfold_and_recompute_preserve_native_undo_stack() {
    run_on_gtk_test_thread(
        "live_preview_blocks_04_fold_unfold_and_recompute_preserve_native_undo_stack",
        || {
            let h = TestBlockHarness::new("undo.md", FOUR_BLOCKS_SAMPLE, false);
            assert!(
                !h.buffer.can_undo(),
                "initial load should have clean undo stack"
            );

            // 执行一次用户编辑
            h.buffer.begin_user_action();
            let mut it = h.buffer.iter_at_line(2).unwrap();
            h.buffer.insert(&mut it, "新增前缀 ");
            h.buffer.end_user_action();
            pump_gtk(30);
            assert!(
                h.buffer.can_undo(),
                "user edit must populate GTK undo stack"
            );
            let edited_text = h
                .buffer
                .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                .to_string();
            assert!(edited_text.contains("新增前缀 "));

            // 反复进入/离开不同块并重新提交块数据（验证零污染原生撤销栈）
            let snaps = h.blocks.debug_snapshots();
            h.place_cursor_on_line(snaps[0].first_line);
            h.place_cursor_on_line(0);
            assert!(h.blocks.enter_block_source_by_index(1));
            pump_gtk(30);
            h.place_cursor_on_line(0);
            h.prepare_and_apply_bg(false);
            assert!(
                h.buffer.can_undo(),
                "block fold/unfold/recompute must never clear GTK native undo stack"
            );

            h.buffer.undo();
            pump_gtk(30);
            let after_undo = h
                .buffer
                .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                .to_string();
            assert_eq!(
                after_undo, h.raw_text,
                "undo must restore exact original text"
            );

            assert!(h.buffer.can_redo());
            h.buffer.redo();
            pump_gtk(30);
            let after_redo = h
                .buffer
                .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                .to_string();
            assert_eq!(
                after_redo, edited_text,
                "redo must restore exact edited text"
            );

            h.teardown_all();
        },
    );
}

#[test]
fn live_preview_blocks_05_mmd_file_and_inline_mixed_image_and_embed_exemptions() {
    run_on_gtk_test_thread(
        "live_preview_blocks_05_mmd_file_and_inline_mixed_image_and_embed_exemptions",
        || {
            // 1. 独立 .mmd 文件始终保持纯源码可见，零块折叠
            let mmd_src = "flowchart TD\n    Start --> End\n";
            let h_mmd = TestBlockHarness::new("diagram.mmd", mmd_src, false);
            assert!(h_mmd.blocks.debug_snapshots().is_empty());
            assert_eq!(count_slot_children(&h_mmd.view), 0);
            let mmd_visible = h_mmd
                .buffer
                .text(&h_mmd.buffer.start_iter(), &h_mmd.buffer.end_iter(), false)
                .to_string();
            assert_eq!(mmd_visible, mmd_src);
            h_mmd.teardown_all();

            // 2. 同行混排图片、同行混排嵌入严格豁免；
            //    YAML Frontmatter 非激活单行折叠、光标落入 0..=2 时展开源码；
            //    独立行 `![[OtherNote]]` 正确渲染为原生 `EmbedCard`，独立本地/远程图片正常块级渲染
            let mixed_md = "\
---
title: 豁免与嵌入边界
---

# 图片与嵌入豁免验证

同行正文前 ![行内图](sample.png) 同行正文后

前文 ![[OtherNote]] 后文

![[OtherNote]]

![独立本地图](sample.png)

![远程占位](https://example.invalid/demo.png)
";
            let h_mix = TestBlockHarness::new("mixed.md", mixed_md, false);
            let snaps = h_mix.blocks.debug_snapshots();
            assert_eq!(
                snaps.len(),
                4,
                "frontmatter + standalone embed + standalone local + standalone remote image should register as blocks: {snaps:?}"
            );
            assert_eq!(
                snaps.iter().map(|s| s.kind).collect::<Vec<_>>(),
                vec![
                    EditBlockKind::Frontmatter,
                    EditBlockKind::Embed,
                    EditBlockKind::Image,
                    EditBlockKind::Image,
                ]
            );
            // 光标位于第 0 行时 Frontmatter 展开露出完整源码，同行混排图片（6）与同行混排嵌入（8）不得被任何块接管
            assert!(!snaps[0].folded && !snaps[0].mounted);
            assert!(snaps.iter().all(|s| s.first_line != 6 && s.first_line != 8));
            for fm_line in 0..=2 {
                let s = h_mix.buffer.iter_at_line(fm_line).unwrap();
                let mut e = s;
                let _ = e.forward_to_line_end();
                assert_eq!(
                    h_mix.buffer.text(&s, &e, false).as_str(),
                    h_mix.buffer.text(&s, &e, true).as_str(),
                    "YAML frontmatter line {fm_line} must stay raw source while cursor is inside"
                );
            }
            // 光标移离 Frontmatter 后单行折叠
            h_mix.place_cursor_on_line(4);
            let folded_snaps = h_mix.blocks.debug_snapshots();
            assert!(folded_snaps[0].folded && folded_snaps[0].mounted);
            let line6_start = h_mix.buffer.iter_at_line(6).unwrap();
            let mut line6_end = line6_start;
            let _ = line6_end.forward_to_line_end();
            assert_eq!(
                h_mix.buffer.text(&line6_start, &line6_end, false).as_str(),
                "同行正文前 ![行内图](sample.png) 同行正文后"
            );
            let line8_start = h_mix.buffer.iter_at_line(8).unwrap();
            let mut line8_end = line8_start;
            let _ = line8_end.forward_to_line_end();
            assert_eq!(
                h_mix.buffer.text(&line8_start, &line8_end, false).as_str(),
                "前文 ![[OtherNote]] 后文"
            );
            assert!(folded_snaps[1].folded && folded_snaps[1].mounted);
            assert_eq!(h_mix.blocks.embed_cards().len(), 1);

            // 3. preedit_active == true 时移出已展开块不触发新折叠
            let img_line = folded_snaps[2].first_line;
            h_mix.place_cursor_on_line(img_line);
            assert!(!h_mix.blocks.debug_snapshots()[2].folded);
            h_mix.live_preview.set_preedit_active(true);
            h_mix.place_cursor_on_line(4);
            assert!(
                !h_mix.blocks.debug_snapshots()[2].folded,
                "preedit_active must not trigger new block folding"
            );
            h_mix.live_preview.set_preedit_active(false);
            pump_gtk(40);
            assert!(
                h_mix.blocks.debug_snapshots()[2].folded,
                "ending preedit must restore block folding"
            );

            h_mix.teardown_all();
        },
    );
}

#[test]
fn live_preview_blocks_06_pad_tags_have_zero_left_or_right_margins() {
    run_on_gtk_test_thread(
        "live_preview_blocks_06_pad_tags_have_zero_left_or_right_margins",
        || {
            for dark in [false, true] {
                let h = TestBlockHarness::new("margins.md", FOUR_BLOCKS_SAMPLE, dark);
                let pad_names = h.blocks.pad_tag_names();
                assert!(
                    !pad_names.is_empty(),
                    "at least one live_block_pad_* tag must be created (dark={dark})"
                );
                let table = h.buffer.tag_table();
                let find_match_prio = table.lookup("find_match").unwrap().priority();
                table.foreach(|tag| {
                    let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                    if tag.is_left_margin_set() || tag.is_right_margin_set() {
                        assert!(
                            tag.is_accumulative_margin(),
                            "F03 violation: edit tag '{name}' set non-accumulative margin (dark={dark})"
                        );
                    }
                    if name.starts_with("live_block_pad_") {
                        assert!(
                            !tag.is_left_margin_set() && !tag.is_right_margin_set(),
                            "F03 violation: pad tag '{name}' must keep zero margins (dark={dark})"
                        );
                        assert!(
                            tag.priority() < find_match_prio,
                            "pad tag '{name}' priority must stay below find_match"
                        );
                    }
                });
                h.teardown_all();
            }
            let base_table = create_edit_tag_table();
            base_table.foreach(|tag| {
                let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                if tag.is_left_margin_set() || tag.is_right_margin_set() {
                    assert!(
                        tag.is_accumulative_margin(),
                        "F03 violation: base edit tag '{name}' set non-accumulative margin"
                    );
                }
            });
        },
    );
}

#[test]
fn live_preview_blocks_07_window_resize_repositions_within_bounds_without_overlap() {
    run_on_gtk_test_thread(
        "live_preview_blocks_07_window_resize_repositions_within_bounds_without_overlap",
        || {
            let h = TestBlockHarness::new("resize.md", FOUR_BLOCKS_SAMPLE, false);

            for width in [1160i32, 680, 1440] {
                h.window.set_default_size(width, 920);
                h.host.sync_margins_for_width(width);
                h.window.queue_resize();
                pump_gtk(80);
                h.blocks.reposition_now();
                pump_gtk(40);

                let vw = h.view.width();
                let lm = h.view.left_margin();
                let rm = h.view.right_margin();
                let expected_col_w = (vw - lm - rm).max(160);
                let snaps = h.blocks.debug_snapshots();
                assert_eq!(snaps.len(), 4);

                let mut prev_bottom: Option<i32> = None;
                for s in &snaps {
                    assert!(s.folded && s.mounted);
                    let (x, y) = s.pos.expect("mounted block must have coordinates");
                    let (w, height) = s.size;
                    assert!(
                        (x - lm).abs() <= 1,
                        "width={width}: overlay x={x} should align to left_margin={lm}"
                    );
                    assert!(
                        w <= expected_col_w + 1 && x + w <= vw - rm + 1,
                        "width={width}: overlay [{x}..{}] exceeds column [{lm}..{}]",
                        x + w,
                        vw - rm
                    );
                    if let Some(pb) = prev_bottom {
                        assert!(
                            y >= pb,
                            "width={width}: block {:?} y={y} overlaps previous block bottom={pb}",
                            s.kind
                        );
                    }
                    prev_bottom = Some(y + height);
                }
            }

            h.teardown_all();
        },
    );
}

#[test]
fn live_preview_blocks_08_teardown_removes_all_overlays_and_zero_ref_cycles() {
    run_on_gtk_test_thread(
        "live_preview_blocks_08_teardown_removes_all_overlays_and_zero_ref_cycles",
        || {
            let h = TestBlockHarness::new("teardown.md", FOUR_BLOCKS_SAMPLE, false);
            h.blocks
                .set_host_callbacks(LiveBlockHostCallbacks::default());
            h.find.bind(&h.view, &h.buffer, true);

            assert_eq!(count_slot_children(&h.view), 4);
            assert!(!h.blocks.pad_tag_names().is_empty());

            let view = h.view.clone();
            let buffer = h.buffer.clone();
            let probe = h.blocks.downgrade_probe();
            h.teardown_all();

            assert_eq!(
                count_slot_children(&view),
                0,
                "all LiveBlockSlot overlays must be removed from TextView after teardown"
            );
            let mut leftover_block_tags = 0usize;
            buffer.tag_table().foreach(|tag| {
                if tag.name().is_some_and(|n| {
                    n.as_str().starts_with("live_block_pad_")
                        || n.as_str() == "live_block_collapsed_line"
                }) {
                    leftover_block_tags += 1;
                }
            });
            assert_eq!(
                leftover_block_tags, 0,
                "all live_block_pad_* / live_block_collapsed_line tags must be removed from TextTagTable after teardown"
            );
            assert_eq!(
                h.blocks.weak_strong_count(),
                1,
                "LivePreviewBlocksController must have zero external strong references after teardown"
            );
            assert_eq!(
                h.live_preview.weak_strong_count(),
                1,
                "LivePreviewController must have zero external strong references after teardown"
            );
            drop(h);
            assert_eq!(
                probe.strong_count(),
                0,
                "Weak::strong_count() must reach 0 after teardown and drop"
            );
        },
    );
}

#[test]
fn live_preview_blocks_09_fenced_code_block_cards_lifecycle_theme_and_exemptions() {
    run_on_gtk_test_thread(
        "live_preview_blocks_09_fenced_code_block_cards_lifecycle_theme_and_exemptions",
        || {
            use crate::platform::style::DEFAULT_ACCENT_RGBA;

            let md = concat!(
                "# 代码块实时预览专项验证\n\n",
                "正文引导段落。\n\n",
                "```rust\n",
                "pub fn FIND_CODE_TOKEN(limit: usize) -> usize {\n",
                "    limit + 42\n",
                "}\n",
                "```\n\n",
                "~~~python\n",
                "def greet(name: str) -> str:\n",
                "    return f\"hello {name}\"\n",
                "~~~\n\n",
                "```\n",
                "echo unlabeled_fence\n",
                "```\n\n",
                "    indented_code_must_stay_text = 1\n\n",
                "```mermaid\n",
                "flowchart LR\n",
                "    A --> B\n",
                "```\n"
            );

            let h = TestBlockHarness::new("code-blocks.md", md, true);
            let snaps = h.blocks.debug_snapshots();
            assert_eq!(
                snaps.len(),
                4,
                "expected 3 fenced CodeBlock cards + 1 Mermaid block (indented exempt): {snaps:?}"
            );
            assert_eq!(
                snaps.iter().map(|s| s.kind).collect::<Vec<_>>(),
                vec![
                    EditBlockKind::CodeBlock,
                    EditBlockKind::CodeBlock,
                    EditBlockKind::CodeBlock,
                    EditBlockKind::Mermaid,
                ]
            );
            assert!(snaps.iter().all(|s| s.folded && s.mounted));
            assert_eq!(count_visible_slot_children(&h.view), 4);

            // 验证零 U+FFFC、零 edit_buffer 改动与语法高亮标签生效
            let raw = h
                .buffer
                .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                .to_string();
            assert_eq!(raw, md);
            assert!(!raw.contains('\u{fffc}'));

            let cards = h.blocks.code_cards();
            assert_eq!(cards.len(), 3);
            assert_eq!(cards[0].language(), Some("rust"));
            assert_eq!(cards[1].language(), Some("python"));
            assert_eq!(cards[2].language(), None);
            let kw_tag = cards[0]
                .buffer()
                .tag_table()
                .lookup("syn_keyword")
                .expect("syn_keyword missing");
            assert!(cards[0].buffer().start_iter().has_tag(&kw_tag));

            // 主题实时联动：切换亮/暗后语法色即时刷新
            h.blocks.apply_theme(ThemeContext {
                is_dark: false,
                high_contrast: false,
                accent: DEFAULT_ACCENT_RGBA,
            });
            let light_kw = kw_tag.foreground_rgba().unwrap();
            h.blocks.apply_theme(ThemeContext {
                is_dark: true,
                high_contrast: false,
                accent: DEFAULT_ACCENT_RGBA,
            });
            let dark_kw = kw_tag.foreground_rgba().unwrap();
            assert_ne!(
                light_kw, dark_kw,
                "apply_theme must update code card colors"
            );

            // 原生撤销栈完整保留
            h.buffer.begin_user_action();
            let mut it = h.buffer.iter_at_line(2).unwrap();
            h.buffer.insert(&mut it, "前缀 ");
            h.buffer.end_user_action();
            pump_gtk(20);
            assert!(h.buffer.can_undo());

            // 1. 触发第 0 个代码块展开源码，移出后自动复折
            assert!(h.blocks.enter_block_source_by_index(0));
            pump_gtk(40);
            let after_btn = h.blocks.debug_snapshots();
            assert!(!after_btn[0].folded && !after_btn[0].mounted);
            assert!(after_btn[1].folded && after_btn[2].folded && after_btn[3].folded);
            h.place_cursor_on_line(0);
            assert!(
                h.blocks
                    .debug_snapshots()
                    .iter()
                    .all(|s| s.folded && s.mounted)
            );

            // 2. FindBar 命中代码块内 token 立即展开，关闭后复折
            h.find.bind(&h.view, &h.buffer, true);
            h.find.open(false);
            h.find.set_query("FIND_CODE_TOKEN");
            pump_gtk(40);
            assert!(!h.blocks.debug_snapshots()[0].folded);
            h.find.close();
            pump_gtk(40);
            assert!(h.blocks.debug_snapshots()[0].folded);

            // 3. Ctrl+A 全选立即暴露 100% 原始围栏 Markdown 源码，退出选区复折
            let s0 = h.buffer.start_iter();
            let s1 = h.buffer.end_iter();
            h.buffer.select_range(&s0, &s1);
            pump_gtk(40);
            assert!(
                h.blocks
                    .debug_snapshots()
                    .iter()
                    .all(|s| !s.folded && !s.mounted)
            );
            assert_eq!(
                h.buffer.text(&s0, &s1, false).as_str(),
                h.buffer.text(&s0, &s1, true).as_str()
            );
            h.place_cursor_on_line(0);
            assert!(
                h.blocks
                    .debug_snapshots()
                    .iter()
                    .all(|s| s.folded && s.mounted)
            );
            assert!(h.buffer.can_undo());

            // 4. teardown + drop 零循环引用（控制器 + 所有 CodeBlockCard）
            let card_weaks: Vec<_> = cards.iter().map(|c| c.widget().downgrade()).collect();
            drop(cards);
            let probe = h.blocks.downgrade_probe();
            h.teardown_all();
            drop(h);
            pump_gtk(40);
            assert_eq!(probe.strong_count(), 0);
            for (idx, w) in card_weaks.iter().enumerate() {
                assert!(
                    w.upgrade().is_none(),
                    "CodeBlockCard[{idx}] leaked reference cycle after teardown"
                );
            }
        },
    );
}

#[test]
fn live_preview_blocks_10_standalone_embed_cards_lifecycle_theme_resize_and_zero_cycles() {
    run_on_gtk_test_thread(
        "live_preview_blocks_10_standalone_embed_cards_lifecycle_theme_resize_and_zero_cycles",
        || {
            use crate::platform::style::DEFAULT_ACCENT_RGBA;

            let md = concat!(
                "---\n",
                "title: 嵌入卡片专项验证\n",
                "---\n\n",
                "# 嵌入综合页\n\n",
                "前文 ![[EmbeddedNote]] 后文\n\n",
                "![[EmbeddedNote]]\n\n",
                "![[EmbeddedNote#核心片段]]\n\n",
                "![[Flow.mmd]]\n\n",
                "尾段锚点。\n",
            );

            // 创建含内嵌正文、公式、代码与独立 .mmd 图表的测试库
            let tmp = tempfile::tempdir().unwrap();
            let vault_dir = tmp.path().join("vault");
            std::fs::create_dir_all(&vault_dir).unwrap();
            std::fs::write(
                vault_dir.join("EmbeddedNote.md"),
                concat!(
                    "# 被嵌入笔记\n\n",
                    "包含正文、[[OtherNote]] 与行内公式 $a^2 + b^2 = c^2$。\n\n",
                    "## 核心片段\n\n",
                    "```rust\n",
                    "let embedded_ok = true;\n",
                    "```\n",
                ),
            )
            .unwrap();
            std::fs::write(vault_dir.join("OtherNote.md"), "# Other\n").unwrap();
            std::fs::write(
                vault_dir.join("Flow.mmd"),
                "flowchart LR\n    Start --> Done\n",
            )
            .unwrap();
            std::fs::write(vault_dir.join("embed-main.md"), md).unwrap();

            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let vault_root = vault_dir.to_string_lossy().into_owned();
            let handle = core.open_vault(vault_root.clone()).unwrap();
            handle.update_search_index(
                vec![
                    "EmbeddedNote.md".into(),
                    "OtherNote.md".into(),
                    "Flow.mmd".into(),
                    "embed-main.md".into(),
                ],
                vec![],
            );
            let session = core
                .open_document(vault_root.clone(), "embed-main.md".into())
                .unwrap();
            let diagram_engine = DiagramEngine::new().unwrap();
            let math_service = Arc::new(MathRenderService::new());

            let tag_table = create_tag_table_for_mode(true, false);
            let buffer = gtk4::TextBuffer::new(Some(&tag_table));
            buffer.set_enable_undo(false);
            buffer.set_text(md);
            buffer.set_enable_undo(true);

            let view = gtk4::TextView::builder()
                .buffer(&buffer)
                .editable(true)
                .cursor_visible(true)
                .wrap_mode(gtk4::WrapMode::WordChar)
                .left_margin(64)
                .right_margin(64)
                .top_margin(24)
                .bottom_margin(48)
                .vexpand(true)
                .hexpand(true)
                .build();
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
            overlay.set_child(Some(&host));
            let area = gtk4::DrawingArea::new();
            area.set_can_target(false);
            area.set_focusable(false);
            overlay.add_overlay(&area);

            let live_preview = LivePreviewController::new();
            live_preview.bind(&view, &buffer, &area, &scrolled);
            let blocks = LivePreviewBlocksController::new();
            blocks.bind(&view, &buffer, &scrolled, &live_preview);
            blocks.bind_host(&host);

            let find = FindBar::new();
            find.set_on_reveal_match(live_preview.reveal_match_callback());
            let page_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            page_box.append(find.root());
            page_box.append(&overlay);
            let window = gtk4::Window::builder()
                .default_width(1160)
                .default_height(920)
                .child(&page_box)
                .build();
            window.present();
            pump_gtk(60);

            let styles = session.source_styles(u64::MAX, true).unwrap();
            let mapper = Utf16Mapper::new(md);
            let mut applied_runs = Vec::new();
            let _ = apply_source_styles_diff_timed(
                &buffer,
                &mapper,
                &styles.packed_runs,
                &mut applied_runs,
            );
            let end_line = buffer.iter_at_line(buffer.line_count() - 2).unwrap();
            buffer.place_cursor(&end_line);
            live_preview.set_runs(&applied_runs);
            live_preview.set_enabled(true);

            let col_w = blocks.effective_column_width(820.0);
            let req = PrepareEditBlocksRequest {
                note_path: "embed-main.md".into(),
                vault_root,
                session: Arc::clone(&session),
                core: Arc::clone(&core),
                handle: Some(Arc::clone(&handle)),
                diagram_engine: Arc::clone(&diagram_engine),
                math_service: Arc::clone(&math_service),
                content_width: col_w,
                font_size: 15.0,
                dark: true,
                high_contrast: false,
                accent_rgba_bits: accent_rgba_bits(ThemeContext::current().accent),
            };
            let payload = std::thread::spawn(move || prepare_edit_blocks_bg(&req))
                .join()
                .unwrap()
                .unwrap();
            blocks.apply_prepared_blocks(payload);
            pump_gtk(80);
            blocks.reposition_now();
            pump_gtk(40);

            // 1. 1 条 Frontmatter 单行折叠 + 3 条独立行嵌入折叠为 EmbedCard，同行混排严格豁免
            let snaps = blocks.debug_snapshots();
            assert_eq!(
                snaps.len(),
                4,
                "expected 1 Frontmatter + 3 standalone EmbedCards: {snaps:?}"
            );
            assert_eq!(
                snaps.iter().map(|s| s.kind).collect::<Vec<_>>(),
                vec![
                    EditBlockKind::Frontmatter,
                    EditBlockKind::Embed,
                    EditBlockKind::Embed,
                    EditBlockKind::Embed,
                ]
            );
            assert!(snaps.iter().all(|s| s.folded && s.mounted));
            assert_eq!(count_visible_slot_children(&view), 4);

            // 验证零 U+FFFC 与零 edit_buffer 改动
            let raw_buf = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .to_string();
            assert_eq!(raw_buf, md);
            assert!(!raw_buf.contains('\u{fffc}'));
            // 同行混排 `前文 ![[EmbeddedNote]] 后文`（行 6）保持原样可见
            let l6s = buffer.iter_at_line(6).unwrap();
            let mut l6e = l6s;
            let _ = l6e.forward_to_line_end();
            assert_eq!(
                buffer.text(&l6s, &l6e, false).as_str(),
                "前文 ![[EmbeddedNote]] 后文"
            );

            // 2. 验证内嵌卡片 CSS 类与主题切换刷新
            let embeds = blocks.embed_cards();
            assert_eq!(embeds.len(), 3);
            assert!(embeds[0].widget().has_css_class("hortus-embed-card"));
            let inner_bufs = embeds[0].embedded_text_buffers();
            assert!(
                !inner_bufs.is_empty(),
                "note embed card must contain embedded reading TextBuffer"
            );
            let link_tag = inner_bufs[0].tag_table().lookup("link").unwrap();
            blocks.apply_theme(ThemeContext {
                is_dark: false,
                high_contrast: false,
                accent: DEFAULT_ACCENT_RGBA,
            });
            let light_link = link_tag.foreground_rgba().unwrap();
            blocks.apply_theme(ThemeContext {
                is_dark: true,
                high_contrast: false,
                accent: DEFAULT_ACCENT_RGBA,
            });
            let dark_link = link_tag.foreground_rgba().unwrap();
            assert_ne!(
                light_link, dark_link,
                "apply_theme must refresh embedded note TextTagTable colors"
            );

            // 3. 触发块进入源码、光标移入、FindBar 命中与 Ctrl+A 展开复折
            assert!(blocks.enter_block_source_by_index(1));
            pump_gtk(40);
            assert!(!blocks.debug_snapshots()[1].folded);
            assert!(blocks.debug_snapshots()[2].folded && blocks.debug_snapshots()[3].folded);
            buffer.place_cursor(&buffer.iter_at_line(buffer.line_count() - 2).unwrap());
            pump_gtk(40);
            assert!(
                blocks
                    .debug_snapshots()
                    .iter()
                    .all(|s| s.folded && s.mounted)
            );

            find.bind(&view, &buffer, true);
            find.open(false);
            find.set_query("核心片段");
            pump_gtk(40);
            assert!(!blocks.debug_snapshots()[2].folded);
            find.close();
            pump_gtk(40);
            assert!(blocks.debug_snapshots()[2].folded);

            let s0 = buffer.start_iter();
            let s1 = buffer.end_iter();
            buffer.select_range(&s0, &s1);
            pump_gtk(40);
            assert!(
                blocks
                    .debug_snapshots()
                    .iter()
                    .all(|s| !s.folded && !s.mounted)
            );
            assert_eq!(buffer.text(&s0, &s1, false).as_str(), md);
            buffer.place_cursor(&buffer.iter_at_line(buffer.line_count() - 2).unwrap());
            pump_gtk(40);
            assert!(
                blocks
                    .debug_snapshots()
                    .iter()
                    .all(|s| s.folded && s.mounted)
            );

            // 4. 窗口缩放重排传播（含 .mmd 嵌入图表）与边界不重叠验证
            for width in [1160i32, 700, 1360] {
                window.set_default_size(width, 920);
                host.sync_margins_for_width(width);
                window.queue_resize();
                let mut settled_view_width = -1;
                let mut settled_rounds = 0;
                assert!(
                    pump_until(3000, || {
                        if window.width() != width || host.width() != width {
                            settled_view_width = -1;
                            settled_rounds = 0;
                            return false;
                        }
                        let vw = view.width();
                        if vw <= 0 {
                            return false;
                        }
                        if vw == settled_view_width {
                            settled_rounds += 1;
                            settled_rounds >= 2
                        } else {
                            settled_view_width = vw;
                            settled_rounds = 0;
                            false
                        }
                    }),
                    "window/view geometry should converge to target width {width}"
                );
                blocks.reposition_now();
                pump_gtk(40);
                let vw = view.width();
                let lm = view.left_margin();
                let rm = view.right_margin();
                let col = (vw - lm - rm).max(160);
                let mut prev_bottom: Option<i32> = None;
                for s in blocks.debug_snapshots() {
                    let (x, y) = s.pos.expect("embed overlay must be positioned");
                    assert!(s.size.0 <= col + 1 && x + s.size.0 <= vw - rm + 1);
                    if let Some(pb) = prev_bottom {
                        assert!(y >= pb, "embed cards overlapped on width={width}");
                    }
                    prev_bottom = Some(y + s.size.1);
                }
            }

            // 5. teardown + drop 零循环引用与零残留覆盖层
            let embed_weaks: Vec<_> = embeds.iter().map(|e| e.widget().downgrade()).collect();
            drop(embeds);
            drop(inner_bufs);
            drop(link_tag);
            let probe = blocks.downgrade_probe();
            find.teardown();
            blocks.teardown();
            live_preview.teardown();
            host.clear_timers();
            window.close();
            drop(blocks);
            drop(live_preview);
            drop(find);
            drop(view);
            drop(buffer);
            drop(host);
            drop(window);
            pump_gtk(60);
            assert_eq!(probe.strong_count(), 0);
            for (idx, w) in embed_weaks.iter().enumerate() {
                assert!(
                    w.upgrade().is_none(),
                    "EmbedCard[{idx}] leaked reference cycle after teardown"
                );
            }
        },
    );
}

#[test]
fn live_preview_blocks_11_multiline_fold_no_invisible_newline_and_click_hit_test_safety() {
    run_on_gtk_test_thread(
        "live_preview_blocks_11_multiline_fold_no_invisible_newline_and_click_hit_test_safety",
        || {
            // 构造包含 >= 5 KB (> 120 行，中英文混排) 围栏代码块、多行 Mermaid 图表、
            // 多行 GFM 表格、多行 $$ 块级公式及独立行 ![[OtherNote]] 嵌入卡片的文档
            let mut md = String::with_capacity(8192);
            md.push_str("# 多行折叠安全与坐标命中回归\n\n首段正文锚点。\n\n```rust\n");
            for i in 0..130 {
                if i == 10 || i == 60 {
                    md.push('\n');
                }
                md.push_str(&format!(
                    "pub fn sample_block_line_{i:03}(input: &str) -> usize {{ /* 中文注释验证多字节偏移 {i:03} */ input.len() + {i} }}\n"
                ));
            }
            md.push_str("```\n\n代码块之后的过渡正文段落。\n\n");
            md.push_str(concat!(
                "```mermaid\n",
                "flowchart TD\n",
                "    A[开始节点] --> B[解析结构]\n",
                "    B --> C[生成场景]\n",
                "    C --> D[渲染完成]\n",
                "```\n\n",
                "图表之后的过渡正文段落。\n\n",
                "| 指标项 | 中文说明 | 数值 |\n",
                "| --- | :---: | ---: |\n",
                "| Row1 | 第一行内容 | 100 |\n",
                "| Row2 | 第二行内容 | 200 |\n",
                "| Row3 | 第三行内容 | 300 |\n\n",
                "表格之后的过渡正文段落。\n\n",
                "$$\n",
                "\\begin{aligned}\n",
                "f(x) &= \\int_0^x t^2 \\, dt \\\\\n",
                "     &= \\frac{x^3}{3}\n",
                "\\end{aligned}\n",
                "$$\n\n",
                "公式之后的过渡正文段落。\n\n",
                "![[OtherNote]]\n\n",
                "尾段锚点正文。\n",
            ));
            assert!(
                md.len() >= 5 * 1024,
                "fenced code block sample must be >= 5 KB, got {} bytes",
                md.len()
            );

            let h = TestBlockHarness::new("multiline-safety.md", &md, false);
            let snaps = h.blocks.debug_snapshots();
            assert_eq!(
                snaps.len(),
                5,
                "expected 5 folded blocks (CodeBlock, Mermaid, Table, DisplayMath, Embed): {snaps:?}"
            );
            assert_eq!(
                snaps.iter().map(|s| s.kind).collect::<Vec<_>>(),
                vec![
                    EditBlockKind::CodeBlock,
                    EditBlockKind::Mermaid,
                    EditBlockKind::Table,
                    EditBlockKind::DisplayMath,
                    EditBlockKind::Embed,
                ]
            );
            assert!(snaps.iter().all(|s| s.folded && s.mounted));
            assert!(
                snaps[0].last_line - snaps[0].first_line >= 130,
                "code block must span > 120 lines"
            );

            // 静态不变量：遍历整个 edit_buffer 的每一个 '\n'，断言均未挂载 live_hidden
            let hidden_tag = h.buffer.tag_table().lookup("live_hidden").unwrap();
            let mut it = h.buffer.start_iter();
            let mut nl_count = 0usize;
            loop {
                if it.char() == '\n' {
                    nl_count += 1;
                    assert!(
                        !it.has_tag(&hidden_tag),
                        "newline at line {} offset {} must never carry live_hidden",
                        it.line(),
                        it.offset()
                    );
                }
                if !it.forward_char() {
                    break;
                }
            }
            assert!(nl_count > 140);

            // 崩溃回归扫描：对每个折叠块的整个垂直带网格调用 iter_at_location / iter_at_position，并记录实测折叠行高
            let vw = h.view.width().max(900);
            let lm = h.view.left_margin().max(0);
            let rm = h.view.right_margin().max(0);
            let x_probes = [
                0,
                (lm / 2).max(1),
                lm,
                lm + 8,
                lm + 40,
                vw / 2,
                (vw - rm - 8).max(lm + 16),
                (vw - rm + 8).max(lm + 20),
                vw + 24,
            ];
            let mut hit_points = 0usize;
            for s in &snaps {
                let first_it = h.buffer.iter_at_line(s.first_line as i32).unwrap();
                let last_it = h.buffer.iter_at_line(s.last_line as i32).unwrap();
                let (y_start, first_h) = h.view.line_yrange(&first_it);
                let (last_y, last_h) = h.view.line_yrange(&last_it);
                let y_end = last_y + last_h;
                let lines_cnt = s.last_line - s.first_line + 1;
                let pad_px = s.applied_pad_px.unwrap_or(0);
                let occupied_wo_pad = (y_end - y_start - pad_px).max(0);
                eprintln!(
                    "live_preview_blocks_11: kind={:?} lines={} first_h={}px occupied_wo_pad={}px ({:.2}px/line) card_h={}px pad_px={}px total_h={}px",
                    s.kind,
                    lines_cnt,
                    first_h,
                    occupied_wo_pad,
                    f64::from(occupied_wo_pad) / (lines_cnt as f64),
                    s.size.1,
                    pad_px,
                    y_end - y_start
                );
                assert!(
                    y_end > y_start,
                    "folded block {:?} yrange invalid: {y_start}..{y_end}",
                    s.kind
                );
                let step_y = ((y_end - y_start) / 10).clamp(4, 32);
                let mut by = y_start;
                while by <= y_end {
                    for &bx in &x_probes {
                        if let Some(it) = h.view.iter_at_location(bx, by) {
                            assert!(it.offset() >= 0 && it.offset() <= h.buffer.char_count());
                        }
                        if let Some((it, trailing)) = h.view.iter_at_position(bx, by) {
                            assert!(it.offset() >= 0 && it.offset() <= h.buffer.char_count());
                            assert!(trailing >= 0);
                        }
                        hit_points += 1;
                    }
                    by += step_y;
                }
                // 额外采样底边最后 1 像素（精确命中 live_block_pad_<px> 底缘）
                for &bx in &x_probes {
                    let _ = h.view.iter_at_location(bx, y_end - 1);
                    let _ = h.view.iter_at_position(bx, y_end - 1);
                    hit_points += 1;
                }
            }
            assert!(hit_points > 200);

            // 布局无重叠断言：每个折叠块后紧接的下一段正文 Y 坐标 >= 卡片底部
            for s in &snaps {
                let (_, card_y) = s.pos.expect("folded block must have pos");
                let card_h = s.size.1;
                let card_bottom = card_y + card_h;
                let next_line = s.last_line + 1;
                if next_line < h.buffer.line_count() as usize {
                    let next_it = h.buffer.iter_at_line(next_line as i32).unwrap();
                    let (next_y, _) = h.view.line_yrange(&next_it);
                    assert!(
                        next_y >= card_bottom,
                        "block {:?} card bottom={card_bottom} overlaps next line {next_line} y={next_y}",
                        s.kind
                    );
                }
            }

            // 展开复原断言：光标进入超长代码块后行高与标签 100% 复原，含块内空行均恢复正常且移出后无残留重新折叠
            let code_first = snaps[0].first_line;
            let code_last = snaps[0].last_line;
            h.place_cursor_on_line(code_first + 2);
            let expanded_snaps = h.blocks.debug_snapshots();
            assert!(!expanded_snaps[0].folded && !expanded_snaps[0].mounted);
            let sample_it = h.buffer.iter_at_line((code_first + 2) as i32).unwrap();
            let (_, expanded_h) = h.view.line_yrange(&sample_it);
            assert!(
                expanded_h >= 14,
                "expanded code block line height must restore to normal (>=14px), got {expanded_h}px"
            );
            let collapsed_tag = h.buffer.tag_table().lookup("live_block_collapsed_line");
            if let Some(ref ctag) = collapsed_tag {
                let mut check_it = h.buffer.iter_at_line(code_first as i32).unwrap();
                let mut check_end = h.buffer.iter_at_line(code_last as i32).unwrap();
                if !check_end.ends_line() {
                    let _ = check_end.forward_to_line_end();
                }
                while check_it.offset() <= check_end.offset() {
                    assert!(
                        !check_it.has_tag(ctag),
                        "expanded block must have zero residual live_block_collapsed_line at offset {}",
                        check_it.offset()
                    );
                    if !check_it.forward_char() {
                        break;
                    }
                }
            }
            let block_start = h.buffer.iter_at_line(code_first as i32).unwrap();
            let mut block_end = h.buffer.iter_at_line(code_last as i32).unwrap();
            if !block_end.ends_line() {
                let _ = block_end.forward_to_line_end();
            }
            assert_eq!(
                h.buffer.text(&block_start, &block_end, false).as_str(),
                h.buffer.text(&block_start, &block_end, true).as_str(),
                "expanded code block must expose 100% raw text"
            );
            // 跨折叠块选区安全（选区横跨整个超长代码块与图表）
            let sel_start = h
                .buffer
                .iter_at_line(code_first.saturating_sub(1) as i32)
                .unwrap();
            let sel_end = h
                .buffer
                .iter_at_line((snaps[1].last_line + 1) as i32)
                .unwrap();
            h.buffer.select_range(&sel_start, &sel_end);
            pump_gtk(40);
            assert!(!h.blocks.debug_snapshots()[0].folded);
            assert!(!h.blocks.debug_snapshots()[1].folded);
            h.place_cursor_on_line(0);
            assert!(
                h.blocks
                    .debug_snapshots()
                    .iter()
                    .all(|s| s.folded && s.mounted),
                "moving cursor back to line 0 must refold all 5 blocks"
            );

            // F03 标签表全量合规断言
            let table = h.buffer.tag_table();
            let find_prio = table.lookup("find_match").unwrap().priority();
            table.foreach(|tag| {
                let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                if tag.is_left_margin_set() || tag.is_right_margin_set() {
                    assert!(
                        tag.is_accumulative_margin(),
                        "F03 violation: edit tag '{name}' set non-accumulative margin"
                    );
                }
                if name.starts_with("live_block_") {
                    assert!(
                        !tag.is_left_margin_set() && !tag.is_right_margin_set(),
                        "F03 violation: '{name}' must not set left/right margin"
                    );
                    assert!(
                        tag.priority() < find_prio,
                        "'{name}' priority must stay below find_match"
                    );
                }
            });

            h.teardown_all();
        },
    );
}

#[test]
fn live_preview_blocks_12_frontmatter_collapse_expand_edit_undo_findbar_and_zero_invisible() {
    run_on_gtk_test_thread(
        "live_preview_blocks_12_frontmatter_collapse_expand_edit_undo_findbar_and_zero_invisible",
        || {
            let md = concat!(
                "---\n",
                "title: 属性折叠验证\n",
                "tags: [rust, gtk4]\n",
                "status: draft\n",
                "date: 2026-12-04\n",
                "---\n\n",
                "# 标题首行\n\n",
                "正文段落内容。\n",
            );
            let h = TestBlockHarness::new("frontmatter-life.md", md, false);

            // 1. 初始光标在第 0 行（Frontmatter 内）时保持展开；移离至 H1 后单行折叠
            assert!(!h.blocks.debug_snapshots()[0].folded);
            h.place_cursor_on_line(7);
            let snaps = h.blocks.debug_snapshots();
            assert_eq!(snaps.len(), 1);
            assert_eq!(snaps[0].kind, EditBlockKind::Frontmatter);
            assert_eq!((snaps[0].first_line, snaps[0].last_line), (0, 5));
            assert!(snaps[0].folded && snaps[0].mounted);
            assert!(
                snaps[0].size.1 <= 44,
                "collapsed frontmatter must be compact single-line height (<=44px), got {}px",
                snaps[0].size.1
            );

            // 2. 零 invisible(true) 强不变量（规避 GTK4 4.22.5 崩溃）
            let mut it = h.buffer.start_iter();
            let end_fm = h.buffer.iter_at_line(6).unwrap();
            while it.offset() < end_fm.offset() {
                for tag in it.tags() {
                    assert!(
                        !tag.is_invisible(),
                        "frontmatter fold must never apply invisible(true) tag {:?} at offset {}",
                        tag.name(),
                        it.offset()
                    );
                }
                if !it.forward_char() {
                    break;
                }
            }

            // 3. 零 edit_buffer 侵入与零 U+FFFC
            let raw = h
                .buffer
                .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                .to_string();
            assert_eq!(raw, md);
            assert!(!raw.contains('\u{fffc}'));

            // 4. 触发 Frontmatter 展开为原始 YAML 源码，光标落入 Frontmatter 区间
            assert!(h.blocks.enter_block_source_by_index(0));
            pump_gtk(40);
            let after_click = h.blocks.debug_snapshots();
            assert!(!after_click[0].folded && !after_click[0].mounted);
            let cur_line = h.buffer.iter_at_mark(&h.buffer.get_insert()).line().max(0) as usize;
            assert!(
                cur_line <= 5,
                "cursor should enter frontmatter [0..=5], got {cur_line}"
            );

            // 5. 编辑 Frontmatter 字段后原生 Undo/Redo 完好无损，移出后重新折叠
            let mut draft_start = h.buffer.iter_at_line(3).unwrap();
            let mut draft_end = draft_start;
            let _ = draft_end.forward_to_line_end();
            h.buffer.begin_user_action();
            h.buffer.delete(&mut draft_start, &mut draft_end);
            h.buffer.insert(&mut draft_start, "status: published");
            h.buffer.end_user_action();
            pump_gtk(30);
            assert!(h.buffer.can_undo());
            let edited_text = h
                .buffer
                .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                .to_string();
            assert!(edited_text.contains("status: published"));
            // 编辑触及块内源码后标记为脏并保持展开，后台重新准备更新摘要后移出光标即自动复折
            assert!(h.blocks.debug_snapshots()[0].dirty);
            let _ = h
                .session
                .replace(0, md.encode_utf16().count() as u64, edited_text.clone());
            h.place_cursor_on_line(7);
            h.prepare_and_apply_bg(false);
            assert!(h.blocks.debug_snapshots()[0].folded);
            assert!(!h.blocks.debug_snapshots()[0].dirty);

            // 6. FindBar 命中 Frontmatter 字段自动展开，关闭后复折
            h.find.bind(&h.view, &h.buffer, true);
            h.find.open(false);
            h.find.set_query("published");
            pump_gtk(40);
            assert!(!h.blocks.debug_snapshots()[0].folded);
            h.find.close();
            pump_gtk(40);
            assert!(h.blocks.debug_snapshots()[0].folded);

            // 7. 光标上移进入结束分隔符行（line 5）展开，移出复折；Ctrl+A 全选展开并露出 100% 原始源码
            h.place_cursor_on_line(5);
            assert!(!h.blocks.debug_snapshots()[0].folded);
            h.place_cursor_on_line(7);
            assert!(h.blocks.debug_snapshots()[0].folded);

            let s0 = h.buffer.start_iter();
            let s1 = h.buffer.end_iter();
            h.buffer.select_range(&s0, &s1);
            pump_gtk(40);
            assert!(!h.blocks.debug_snapshots()[0].folded);
            assert_eq!(h.buffer.text(&s0, &s1, false).as_str(), edited_text);
            h.place_cursor_on_line(7);
            assert!(h.blocks.debug_snapshots()[0].folded);

            // 验证原生撤销栈仍可精确撤销/重做
            assert!(h.buffer.can_undo());
            h.buffer.undo();
            pump_gtk(30);
            assert_eq!(
                h.buffer
                    .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                    .as_str(),
                md
            );
            assert!(h.buffer.can_redo());
            h.buffer.redo();
            pump_gtk(30);
            assert_eq!(
                h.buffer
                    .text(&h.buffer.start_iter(), &h.buffer.end_iter(), true)
                    .as_str(),
                edited_text
            );

            h.teardown_all();
        },
    );
}

#[test]
fn live_preview_blocks_13_reading_vs_editing_quantitative_typography_parity() {
    run_on_gtk_test_thread(
        "live_preview_blocks_13_reading_vs_editing_quantitative_typography_parity",
        || {
            use crate::platform::{HortusReadingViewport, READING_COLUMN_MAX_WIDTH};
            use crate::reading::{
                PrepareReadingRequest, ReadingEnv, build_reading_surface, prepare_reading_note_bg,
            };
            use crate::render::embed::EmbedCallbacks;
            use std::cell::RefCell;
            use std::rc::Rc;

            crate::platform::style::install_css();
            let md = concat!(
                "---\n",
                "title: 排版像素对齐基准\n",
                "tags: [linux, gtk4]\n",
                "status: active\n",
                "---\n\n",
                "# 一级标题排版对齐\n\n",
                "首段正文测试行高与 **行内加粗**、`inline_code` 及公式 $E=mc^2$ 渲染一致性。\n\n",
                "次段正文测试空行压缩与段间距在阅读与编辑双模式下的像素对齐精度。\n\n",
                "## 二级标题与列表\n\n",
                "- 第一项列表内容\n",
                "  - 嵌套子项内容\n",
                "- [x] 已完成任务项\n",
                "- [ ] 待完成任务项\n\n",
                "### 三级标题与引用\n\n",
                "> 这是一段普通引用正文，用于比对缩进与段距。\n\n",
                "> [!note] 提示标题\n",
                "> 这是一段提示正文，用于验证 Callout 对齐。\n\n",
                "$$\n",
                "\\int_0^1 x^2 \\, dx = \\frac{1}{3}\n",
                "$$\n\n",
                "| 指标 | 说明 | 数值 |\n",
                "| --- | --- | ---: |\n",
                "| Alpha | 文本段落 | 100 |\n",
                "| Beta | 块级卡片 | 200 |\n\n",
                "```rust\n",
                "pub fn parity_check(x: i32) -> i32 {\n",
                "    x + 1\n",
                "}\n",
                "```\n\n",
                "![[OtherNote]]\n\n",
                "尾段锚点正文。\n",
            );

            let win_w = 960i32;
            let h = TestBlockHarness::new("parity.md", md, false);
            h.window.set_default_size(win_w, 920);
            h.host.sync_margins_for_width(win_w);
            h.window.queue_resize();
            pump_gtk(80);
            // 将光标放到最后一行（尾段锚点），确保上方全部块及 Frontmatter 均折叠且空行压缩激活
            let tail_line = (h.buffer.line_count() - 2).max(0) as usize;
            h.place_cursor_on_line(tail_line);
            h.prepare_and_apply_bg(false);
            h.place_cursor_on_line(tail_line);

            let col_w = f64::from(
                crate::platform::effective_reading_column_width(
                    win_w,
                    Some(READING_COLUMN_MAX_WIDTH),
                )
                .0,
            );
            let prepared = prepare_reading_note_bg(&PrepareReadingRequest {
                note_path: "parity.md".into(),
                vault_root: h.vault_root.clone(),
                session: Arc::clone(&h.session),
                core: Arc::clone(&h.core),
                handle: Some(Arc::clone(&h.handle)),
                diagram_engine: Arc::clone(&h.diagram_engine),
                math_service: Arc::clone(&h.math_service),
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
                note_path: "parity.md".into(),
                shared_note_path: Rc::new(RefCell::new("parity.md".into())),
                vault_root: h.vault_root.clone(),
                core: Arc::clone(&h.core),
                handle: Some(Arc::clone(&h.handle)),
                diagram_engine: Arc::clone(&h.diagram_engine),
                math_service: Arc::clone(&h.math_service),
                font_size: 15.0,
                content_width: col_w,
                ancestors: vec!["parity.md".into()],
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
            let read_vp = HortusReadingViewport::new();
            read_vp.set_max_content_width(Some(READING_COLUMN_MAX_WIDTH));
            read_vp.set_child(Some(&surface.root));
            read_scrolled.set_child(Some(&read_vp));
            let read_win = gtk4::Window::builder()
                .default_width(win_w)
                .default_height(920)
                .child(&read_scrolled)
                .build();
            read_win.present();
            let settle_deadline = std::time::Instant::now() + std::time::Duration::from_millis(320);
            let ctx = glib::MainContext::default();
            while std::time::Instant::now() < settle_deadline {
                while ctx.iteration(false) {}
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
            pump_gtk(80);
            h.blocks.reposition_now();
            pump_gtk(60);

            // 辅助函数：在阅读态 TextView 中用 forward_search 精确查找文本所在行 (doc_y, line_h)
            // （避免行内公式 Paintable/ChildAnchor 导致的字符偏移错位）
            let read_top_pad = surface.content_box.margin_top();
            let find_reading_line = |needle: &str| -> (i32, i32) {
                for (tv, buf) in surface.text_views() {
                    if let Some((it, _)) = buf.start_iter().forward_search(
                        needle,
                        gtk4::TextSearchFlags::empty(),
                        None,
                    ) {
                        let (ly, lh) = tv.line_yrange(&it);
                        let origin = tv
                            .compute_point(
                                &surface.content_box,
                                &gtk4::graphene::Point::new(0.0, 0.0),
                            )
                            .unwrap();
                        return (
                            read_top_pad + origin.y().round() as i32 + tv.top_margin() + ly,
                            lh,
                        );
                    }
                }
                panic!("reading needle not found: {needle}");
            };

            let find_edit_line = |needle: &str| -> (i32, i32) {
                let (it, _) = h
                    .buffer
                    .start_iter()
                    .forward_search(needle, gtk4::TextSearchFlags::empty(), None)
                    .unwrap_or_else(|| panic!("edit needle not found: {needle}"));
                let (ly, lh) = h.view.line_yrange(&it);
                (h.view.top_margin() + ly, lh)
            };

            // 收集阅读态块级卡片（DisplayMath, Table, CodeBlock, Embed）的 (doc_y, h)
            let reading_cards: Vec<(i32, i32)> = surface
                .debug_block_card_rects()
                .into_iter()
                .map(|(_, y, h)| (y, h))
                .collect();
            assert_eq!(
                reading_cards.len(),
                4,
                "expected 4 reading block cards (Math, Table, Code, Embed), got {:?}",
                reading_cards
            );

            let edit_snaps = h.blocks.debug_snapshots();
            assert_eq!(
                edit_snaps.len(),
                5,
                "expected 5 edit blocks (Frontmatter, Math, Table, Code, Embed): {edit_snaps:?}"
            );
            let edit_top = h.view.top_margin();

            type ParityRow<'a> = (&'a str, (i32, i32), (i32, i32), bool);
            let mut rows: Vec<ParityRow<'_>> = Vec::new();
            let fm_read_raw = find_reading_line("排版像素对齐基准");
            let fm_below = crate::platform::typography::frontmatter_below_px(15.0, false);
            let fm_read = (fm_read_raw.0, (fm_read_raw.1 - fm_below).max(1));
            let fm_edit = (
                edit_top + edit_snaps[0].pos.unwrap().1,
                edit_snaps[0].size.1,
            );
            rows.push(("Frontmatter", fm_read, fm_edit, true));

            for (label, needle) in [
                ("H1", "一级标题排版对齐"),
                ("Prose 1", "首段正文测试行高"),
                ("Prose 2", "次段正文测试空行压缩"),
                ("H2", "二级标题与列表"),
                ("List item", "第一项列表内容"),
                ("Nested list", "嵌套子项内容"),
                ("Task done", "已完成任务项"),
                ("Task todo", "待完成任务项"),
                ("H3", "三级标题与引用"),
                ("Blockquote", "这是一段普通引用正文"),
                ("Callout title", "提示标题"),
                ("Callout body", "这是一段提示正文"),
            ] {
                rows.push((
                    label,
                    find_reading_line(needle),
                    find_edit_line(needle),
                    false,
                ));
            }
            for (idx, label) in ["DisplayMath", "Table", "CodeBlock", "Embed"]
                .into_iter()
                .enumerate()
            {
                let e_snap = &edit_snaps[idx + 1];
                let e_rect = (edit_top + e_snap.pos.unwrap().1, e_snap.size.1);
                rows.push((label, reading_cards[idx], e_rect, true));
            }
            rows.push((
                "Tail prose",
                find_reading_line("尾段锚点正文"),
                find_edit_line("尾段锚点正文"),
                false,
            ));

            eprintln!(
                "| Block | Read Y | Read H | Edit Y | Edit H | dH | Read Gap | Edit Gap | dGap |"
            );
            eprintln!("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
            let mut failures: Vec<String> = Vec::new();
            let mut prev_r_bot: Option<i32> = None;
            let mut prev_e_bot: Option<i32> = None;
            let mut prev_was_card = false;
            for (label, (ry, rh), (ey, eh), is_card) in &rows {
                let dh = (rh - eh).abs();
                let (r_gap, e_gap, dgap) = match (prev_r_bot, prev_e_bot) {
                    (Some(rb), Some(eb)) => {
                        let rg = ry - rb;
                        let eg = ey - eb;
                        (rg, eg, (rg - eg).abs())
                    }
                    _ => (0, 0, 0),
                };
                eprintln!(
                    "| {label} | {ry} | {rh} | {ey} | {eh} | {dh} | {r_gap} | {e_gap} | {dgap} |"
                );
                if !is_card && dh > 2 {
                    failures.push(format!(
                        "Typography height mismatch on '{label}': read_h={rh}px vs edit_h={eh}px (dH={dh}px > 2px)"
                    ));
                }
                if prev_r_bot.is_some() {
                    let limit = if *is_card || prev_was_card { 6 } else { 2 };
                    if dgap > limit {
                        failures.push(format!(
                            "Vertical gap mismatch before '{label}': read_gap={r_gap}px vs edit_gap={e_gap}px (dGap={dgap}px > {limit}px)"
                        ));
                    }
                }
                prev_r_bot = Some(ry + rh);
                prev_e_bot = Some(ey + eh);
                prev_was_card = *is_card;
            }
            assert!(
                failures.is_empty(),
                "Typography parity failures:\n{}",
                failures.join("\n")
            );

            // 验证编辑态空行压缩在光标移入纯空行时自动展开、移出后恢复且零 Undo 污染
            assert!(!h.buffer.can_undo());
            let blank_tag = h.buffer.tag_table().lookup("blank_line").unwrap();
            let blank_line_idx = 7usize; // H1 与 Prose 1 之间的纯空行
            let blank_it = h.buffer.iter_at_line(blank_line_idx as i32).unwrap();
            assert!(
                blank_it.has_tag(&blank_tag),
                "inactive blank line {blank_line_idx} must carry blank_line compression tag"
            );
            let (_, compressed_h) = h.view.line_yrange(&blank_it);
            h.place_cursor_on_line(blank_line_idx);
            let blank_it_active = h.buffer.iter_at_line(blank_line_idx as i32).unwrap();
            assert!(
                !blank_it_active.has_tag(&blank_tag),
                "active blank line must expand without blank_line tag"
            );
            let (_, expanded_h) = h.view.line_yrange(&blank_it_active);
            assert!(
                expanded_h > compressed_h,
                "active blank line ({expanded_h}px) should be taller than compressed ({compressed_h}px)"
            );
            h.place_cursor_on_line(tail_line);
            assert!(
                h.buffer
                    .iter_at_line(blank_line_idx as i32)
                    .unwrap()
                    .has_tag(&blank_tag)
            );
            assert!(
                !h.buffer.can_undo(),
                "blank_line toggle must never pollute native GTK undo stack"
            );

            read_win.close();
            drop(read_win);
            h.teardown_all();
        },
    );
}

#[test]
fn l17a_f05_multiline_insert_on_folded_block_last_line_clears_pad_tag() {
    run_on_gtk_test_thread(
        "l17a_f05_multiline_insert_on_folded_block_last_line_clears_pad_tag",
        || {
            let md = "# 标题\n\n```rust\nlet a = 1;\n```\n\n尾段。\n";
            let h = TestBlockHarness::new("f05-last-line-multiline.md", md, false);
            // 光标在第 0 行使代码块处于折叠态，末行挂有 live_block_pad_<px>
            h.place_cursor_on_line(0);
            let snaps = h.blocks.debug_snapshots();
            assert_eq!(snaps.len(), 1);
            assert!(snaps[0].folded);
            let last_line = snaps[0].last_line;

            // 在折叠块末行插入包含 **粗体** 的多行文本（line_delta = 2 > 0）
            let mut ins = h.buffer.iter_at_line(last_line as i32).unwrap();
            if !ins.ends_line() {
                let _ = ins.forward_to_line_end();
            }
            h.buffer
                .insert(&mut ins, "\n**第一新行粗体**\n**第二新行粗体**");
            pump_gtk(40);

            // 断言全缓冲无任何行同时携带 live_hidden 与 pixels_below_lines >= 2，且零 '\n' 携带 live_hidden
            let hidden = h.buffer.tag_table().lookup("live_hidden").unwrap();
            let line_count = h.buffer.line_count().max(1);
            for line_idx in 0..line_count {
                let mut it = h.buffer.iter_at_line(line_idx).unwrap();
                let mut has_hidden = false;
                let mut has_pad = false;
                loop {
                    if it.char() == '\n' {
                        assert!(
                            !it.has_tag(&hidden),
                            "F05: newline on line {line_idx} must never carry live_hidden"
                        );
                    }
                    if it.has_tag(&hidden) {
                        has_hidden = true;
                    }
                    for tag in it.tags() {
                        let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                        if name.starts_with("live_block_pad_")
                            || (tag.is_pixels_below_lines_set() && tag.pixels_below_lines() >= 2)
                        {
                            has_pad = true;
                        }
                    }
                    if it.ends_line() || !it.forward_char() {
                        break;
                    }
                }
                assert!(
                    !(has_hidden && has_pad),
                    "F05 violation: line {line_idx} carries both live_hidden and pixels_below_lines >= 2 / live_block_pad_*"
                );
            }

            h.teardown_all();
        },
    );
}
