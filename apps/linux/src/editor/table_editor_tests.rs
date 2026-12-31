// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L15 编辑态原生可视化表格格内编辑器全套专项非跳过单测（覆盖 A2 ①–⑧）。

use crate::core::Utf16Mapper;
use crate::editor::findbar::FindBar;
use crate::editor::live_preview::{LivePreviewController, tests::run_on_gtk_test_thread};
use crate::editor::live_preview_blocks::{
    EditBlockKind, LivePreviewBlocksController, PrepareEditBlocksRequest, accent_rgba_bits,
    prepare_edit_blocks_bg,
};
use crate::editor::table_editor::TableCellKeyAction;
use crate::editor::table_editor_model::{
    TableAction, TableAlign, TableEditorModel, escape_cell_for_gfm, source_width,
};
use crate::platform::HortusEditHost;
use crate::platform::style::{
    ThemeContext, apply_source_styles_diff_timed, create_tag_table_for_mode,
};
use crate::render::math::MathRenderService;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DiagramEngine, WorkspaceCore};
use std::sync::Arc;

const SAMPLE_TABLE_DOC: &str = "\
# 表格格内编辑器样本

前置普通段落正文。

| 项目 | 说明 | 数值 |
| --- | :---: | ---: |
| **Alpha** | 含公式 $x^2 + 1$ 与 `code` | 100 |
| Beta | [[双链目标]] 与 [外链](https://example.org) | 200 |

后置普通段落正文。
";

fn pump_gtk(iterations: usize) {
    let ctx = glib::MainContext::default();
    for _ in 0..iterations {
        if !ctx.iteration(false) {
            break;
        }
    }
}

fn pump_gtk_ms(ms: u64) {
    let ctx = glib::MainContext::default();
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let done_cb = std::rc::Rc::clone(&done);
    glib::timeout_add_local_once(std::time::Duration::from_millis(ms), move || {
        done_cb.set(true);
    });
    while !done.get() {
        ctx.iteration(true);
    }
    pump_gtk(40);
}

fn roundtrip_rust_table(markdown: &str) -> (usize, usize, Vec<u8>, Vec<String>) {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    std::fs::write(vault.join("rt.md"), markdown).unwrap();
    let core = WorkspaceCore::in_directories(
        tmp.path().join("cfg").to_string_lossy().into_owned(),
        tmp.path().join("cache").to_string_lossy().into_owned(),
    )
    .unwrap();
    let session = core
        .open_document(vault.to_string_lossy().into_owned(), "rt.md".into())
        .unwrap();
    let blocks = session.media_blocks(720.0, 15.0).unwrap();
    let tbl = blocks
        .iter()
        .find(|b| !b.columns.is_empty())
        .expect("Rust Table::parse must parse serialized GFM table");
    (
        tbl.rows as usize,
        tbl.columns.len(),
        tbl.alignments.clone(),
        tbl.cells.iter().map(|c| c.source.clone()).collect(),
    )
}

struct TableHarness {
    _tmp: tempfile::TempDir,
    window: gtk4::Window,
    host: HortusEditHost,
    overlay: gtk4::Overlay,
    scrolled: gtk4::ScrolledWindow,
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
}

impl TableHarness {
    fn new(note_rel: &str, markdown: &str, dark: bool) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let vault_dir = tmp.path().join("vault");
        std::fs::create_dir_all(&vault_dir).unwrap();
        std::fs::write(vault_dir.join(note_rel), markdown).unwrap();
        std::fs::write(vault_dir.join("双链目标.md"), "# 双链目标\n").unwrap();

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
        let tag_table = create_tag_table_for_mode(dark, false);
        let buffer = gtk4::TextBuffer::new(Some(&tag_table));
        buffer.set_enable_undo(false);
        buffer.set_text(markdown);
        buffer.set_enable_undo(true);

        // 实时同步缓冲区编辑到内核 DocumentSession，模拟真实 edit_sync 链路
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
            .default_width(1080)
            .default_height(720)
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
        live_preview.set_enabled(true);

        let harness = Self {
            _tmp: tmp,
            window,
            host,
            overlay,
            scrolled,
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

    fn buffer_text(&self) -> String {
        self.buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), true)
            .to_string()
    }

    fn set_active_cell_text(&self, text: &str) {
        let tv = self
            .blocks
            .active_table_text_view()
            .expect("active cell TextView missing");
        let buf = tv.buffer();
        buf.set_text(text);
        let end = buf.end_iter();
        buf.place_cursor(&end);
        pump_gtk(15);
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

/// A2 ①：纯模型无损解析、转义（`|`/`\|`/`<br>`）、缩进与 `> ` 引用前缀、CRLF、CJK 宽度对齐、Rust `Table::parse` 往返一致与边界禁用。
#[test]
fn table_editor_01_model_parse_escape_cjk_alignment_roundtrip_and_guards() {
    // 1. 转义：未转义 `|` 自动转义，已有 `\|` 不重复转义，换行转 `<br>`
    assert_eq!(escape_cell_for_gfm("a | b"), "a \\| b");
    assert_eq!(escape_cell_for_gfm("a \\| b"), "a \\| b");
    assert_eq!(escape_cell_for_gfm("a \\\\| b"), "a \\\\\\| b");
    assert_eq!(
        escape_cell_for_gfm("第一行\r\n第二行\n第三行"),
        "第一行<br>第二行<br>第三行"
    );
    assert_eq!(source_width("abc"), 3);
    assert_eq!(source_width("中文"), 4);
    assert_eq!(source_width("e\u{0301}中"), 3);

    // 2. 缩进 + 引用前缀 + CRLF + 对齐 + 行内语法保留
    let raw =
        "> | 名称 | 公式 | 数值 |\r\n> | :--- | :---: | ---: |\r\n> | **中文** | $x^2$ | 42 |\r\n";
    let mut model = TableEditorModel::parse(raw).expect("parse quoted CRLF table");
    assert_eq!(model.prefix, "> ");
    assert_eq!(model.line_ending, "\r\n");
    assert!(model.trailing_newline);
    assert_eq!(
        model.alignments,
        vec![TableAlign::Left, TableAlign::Center, TableAlign::Right]
    );
    assert_eq!(model.cell(1, 0), "**中文**");
    assert_eq!(model.cell(1, 1), "$x^2$");

    // 3. 写入含未转义 `|`、已有 `\|` 与换行的内容
    assert!(model.set_cell(1, 0, "A | B \\| C\nD"));
    assert_eq!(model.cell(1, 0), "A \\| B \\| C<br>D");
    assert!(!model.set_cell(1, 0, "A | B \\| C\nD"));
    // 奇数尾反斜杠在填充表格原样提交时保持 unchanged，不翻倍改写
    let mut path_tbl = TableEditorModel::parse("| P |\n| --- |\n| path\\ |\n").unwrap();
    assert!(!path_tbl.set_cell(1, 0, "path\\"));
    assert_eq!(path_tbl.cell(1, 0), "path\\");

    let out = model.serialize();
    assert!(out.contains("\r\n"));
    assert!(out.ends_with("\r\n"));
    for line in out.lines() {
        assert!(line.starts_with("> | "), "prefix lost: {line:?}");
    }

    // 4. 验证 Rust 内核 `Table::parse` 往返 100% 一致（列数不拆裂、对齐不丢失）
    let plain_model = TableEditorModel {
        prefix: String::new(),
        line_ending: "\n".into(),
        trailing_newline: true,
        alignments: model.alignments.clone(),
        rows: model.rows.clone(),
    };
    let serialized = plain_model.serialize();
    let (rt_rows, rt_cols, rt_aligns, rt_cells) = roundtrip_rust_table(&serialized);
    assert_eq!(rt_rows, 2);
    assert_eq!(rt_cols, 3);
    assert_eq!(rt_aligns, vec![0, 1, 2]);
    assert_eq!(rt_cells[3], "A \\| B \\| C<br>D");

    // 5. CJK 宽度对齐验证：每列实际显示宽度与分隔线等宽
    let cjk = "| 列一 | Column |\n| --- | :---: |\n| 短 | 中英A |\n";
    let cjk_model = TableEditorModel::parse(cjk).unwrap();
    let cjk_ser = cjk_model.serialize();
    let cjk_lines: Vec<&str> = cjk_ser.lines().collect();
    assert_eq!(cjk_lines.len(), 3);
    assert_eq!(source_width(cjk_lines[0]), source_width(cjk_lines[1]));
    assert_eq!(source_width(cjk_lines[1]), source_width(cjk_lines[2]));

    // 6. 结构边界保护：表头不可上插/删除；单列不可删除
    let mut single = TableEditorModel::parse("| 唯一列 |\n| --- |\n| 值 |\n").unwrap();
    assert!(!single.can_insert_row_above(0));
    assert!(!single.can_delete_row(0));
    assert!(single.can_insert_row_below(0));
    assert!(!single.can_delete_col(0));
    assert_eq!(single.insert_row_above(0, 0), None);
    assert_eq!(single.delete_row(0, 0), None);
    assert_eq!(single.delete_col(0, 0), None);

    assert_eq!(single.insert_col_right(0, 0), Some((0, 1)));
    assert_eq!(single.col_count(), 2);
    assert!(single.can_delete_col(1));
    assert_eq!(single.insert_row_below(1, 0), Some((2, 0)));
    assert_eq!(single.row_count(), 3);
    assert_eq!(single.insert_row_above(1, 0), Some((1, 0)));
    assert_eq!(single.row_count(), 4);
    assert_eq!(single.delete_row(1, 0), Some((1, 0)));
    assert_eq!(single.delete_col(1, 1), Some((1, 0)));
    assert_eq!(single.col_count(), 1);
    assert!(!single.can_delete_col(0));
}

/// A2 ②：原位单击编辑、Tab/末格自动增行/Shift+Tab/Return/Shift+Return/Up/Down/Esc/点外退出。
#[test]
fn table_editor_02_inline_edit_keyboard_flow_and_outside_exit() {
    run_on_gtk_test_thread(
        "table_editor_02_inline_edit_keyboard_flow_and_outside_exit",
        || {
            let h = TableHarness::new("flow.md", SAMPLE_TABLE_DOC, false);
            let snaps = h.blocks.debug_snapshots();
            assert_eq!(snaps.len(), 1);
            assert_eq!(snaps[0].kind, EditBlockKind::Table);
            assert!(snaps[0].folded && snaps[0].mounted);

            // 1. 单击进入 (1, 0)：原位激活格内编辑，显示原始 Markdown `**Alpha**`，表格保持可视化投影不闪回源码
            assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            pump_gtk(20);
            assert_eq!(h.blocks.active_table_cell(), Some((1, 0)));
            assert!(h.blocks.debug_snapshots()[0].folded);
            assert!(h.blocks.table_action_bar().unwrap().is_visible());
            let tv = h.blocks.active_table_text_view().unwrap();
            let initial_src = tv
                .buffer()
                .text(&tv.buffer().start_iter(), &tv.buffer().end_iter(), true)
                .to_string();
            assert_eq!(initial_src, "**Alpha**");

            // 2. 改内容并 Tab -> 移至 (1, 1)，再模拟 Shift+Return 插入 <br>
            h.set_active_cell_text("**Alpha-Edited**");
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::TabForward)
            );
            pump_gtk(20);
            assert_eq!(h.blocks.active_table_cell(), Some((1, 1)));
            assert!(h.buffer_text().contains("**Alpha-Edited**"));

            {
                let tv11 = h.blocks.active_table_text_view().unwrap();
                let buf11 = tv11.buffer();
                buf11.insert_at_cursor("<br>换行补充");
            }
            // Shift+Tab 回退至 (1, 0)
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::TabBackward)
            );
            pump_gtk(20);
            assert_eq!(h.blocks.active_table_cell(), Some((1, 0)));
            assert!(h.buffer_text().contains("<br>换行补充"));

            // 3. Up 移至表头 (0, 0)，再 Shift+Tab 留在 (0, 0)
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::UpEdge)
            );
            pump_gtk(20);
            assert_eq!(h.blocks.active_table_cell(), Some((0, 0)));
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::TabBackward)
            );
            pump_gtk(10);
            assert_eq!(h.blocks.active_table_cell(), Some((0, 0)));

            // 4. 在表头 (0, 0) 按 Up：提交退出，光标落至表格上方正文
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::UpEdge)
            );
            pump_gtk(20);
            assert!(!h.blocks.is_table_editing());
            assert!(!h.blocks.table_action_bar().unwrap().is_visible());
            let cursor_above = h.buffer.iter_at_mark(&h.buffer.get_insert()).line().max(0) as usize;
            assert!(cursor_above < h.blocks.debug_snapshots()[0].first_line);

            // 5. 进入最后一行最后一格 (2, 2)，按 Tab 自动新增空数据行并聚焦 (3, 0)
            assert!(h.blocks.activate_table_cell_by_table_index(0, 2, 2));
            pump_gtk(20);
            assert_eq!(h.blocks.active_table_cell(), Some((2, 2)));
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::TabForward)
            );
            pump_gtk(30);
            assert_eq!(h.blocks.active_table_cell(), Some((3, 0)));
            assert_eq!(
                h.blocks.active_table_card().unwrap().row_col_counts(),
                (4, 3)
            );

            // 6. 在新末行 (3, 0) 录入后按 Return：提交退出并将光标落至表格后正文
            h.set_active_cell_text("新增行首格");
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::ReturnNextRow)
            );
            pump_gtk(30);
            assert!(!h.blocks.is_table_editing());
            assert!(h.buffer_text().contains("新增行首格"));
            let cursor_below = h.buffer.iter_at_mark(&h.buffer.get_insert()).line().max(0) as usize;
            assert!(cursor_below > h.blocks.debug_snapshots()[0].last_line);

            // 7. 再次进格并按 Esc：提交并收起，焦点归还 edit_view
            assert!(h.blocks.activate_table_cell_by_table_index(0, 3, 1));
            pump_gtk(20);
            h.set_active_cell_text("Esc提交");
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::Escape)
            );
            pump_gtk(20);
            assert!(!h.blocks.is_table_editing());
            assert!(h.buffer_text().contains("Esc提交"));
            assert!(h.blocks.debug_snapshots()[0].folded);

            // 8. 再次进格并调用外部退出（模拟点外/切标签）：立即提交收起
            assert!(h.blocks.activate_table_cell_by_table_index(0, 3, 2));
            pump_gtk(20);
            h.set_active_cell_text("点外提交");
            h.blocks.commit_and_close_table_editor(false);
            pump_gtk(20);
            assert!(!h.blocks.is_table_editing());
            assert!(h.buffer_text().contains("点外提交"));

            h.teardown_all();
        },
    );
}

/// A2 ③ & ④：连续快录 + 后台 `apply_prepared` 刷新不踢焦点、不丢字、不闪回源码；IME `preedit` 组合态保护。
#[test]
fn table_editor_03_rapid_typing_bg_refresh_zero_focus_loss_and_ime_guard() {
    run_on_gtk_test_thread(
        "table_editor_03_rapid_typing_bg_refresh_zero_focus_loss_and_ime_guard",
        || {
            let h = TableHarness::new("rapid.md", SAMPLE_TABLE_DOC, false);
            assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            pump_gtk(20);

            // 1. 改写 (1, 0) -> Tab 至 (1, 1) -> 立即连续录入未提交草稿
            h.set_active_cell_text("FastCell1");
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::TabForward)
            );
            pump_gtk(15);
            assert_eq!(h.blocks.active_table_cell(), Some((1, 1)));
            h.set_active_cell_text("TypingInProgress");
            let active_tv_before = h.blocks.active_table_text_view().unwrap();

            // 2. 此时后台 prepare_edit_blocks_bg + apply_prepared_blocks 到达（含新 revision 与不同 fingerprint）
            h.prepare_and_apply_bg(false);

            // 断言：表格仍处于折叠可视化编辑态，不闪回源码，活动 TextView 实例未销毁，未提交草稿 100% 保留！
            assert!(h.blocks.is_table_editing());
            assert_eq!(h.blocks.active_table_cell(), Some((1, 1)));
            assert!(h.blocks.debug_snapshots()[0].folded && h.blocks.debug_snapshots()[0].mounted);
            let active_tv_after = h.blocks.active_table_text_view().unwrap();
            assert_eq!(
                active_tv_before, active_tv_after,
                "background apply_prepared_blocks must reuse active cell TextView without stealing focus"
            );
            let draft = active_tv_after
                .buffer()
                .text(
                    &active_tv_after.buffer().start_iter(),
                    &active_tv_after.buffer().end_iter(),
                    true,
                )
                .to_string();
            assert_eq!(
                draft, "TypingInProgress",
                "background refresh must never drop in-progress cell draft"
            );

            // 3. IME preedit 保护：preedit 非空期间 Tab/Return/Up/Down/Esc 全部放行给输入法，不切格不提交
            let card = h.blocks.active_table_card().unwrap();
            card.set_preedit_active_for_test(true);
            for key in [
                TableCellKeyAction::TabForward,
                TableCellKeyAction::TabBackward,
                TableCellKeyAction::ReturnNextRow,
                TableCellKeyAction::UpEdge,
                TableCellKeyAction::DownEdge,
                TableCellKeyAction::Escape,
            ] {
                assert!(
                    !h.blocks.dispatch_table_key_for_test(key),
                    "IME preedit must block {key:?} from navigating/committing"
                );
            }
            assert_eq!(h.blocks.active_table_cell(), Some((1, 1)));
            assert!(h.blocks.is_table_editing());

            // 结束 preedit 后恢复正常 Esc 提交
            card.set_preedit_active_for_test(false);
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::Escape)
            );
            pump_gtk(20);
            assert!(!h.blocks.is_table_editing());
            assert!(h.buffer_text().contains("TypingInProgress"));

            h.teardown_all();
        },
    );
}

/// A2 ⑤：单步原生 `Ctrl+Z` 撤销 / `Ctrl+Shift+Z` 重做与未改动退出零污染撤销栈。
#[test]
fn table_editor_04_single_step_undo_redo_and_clean_exit_no_pollution() {
    run_on_gtk_test_thread(
        "table_editor_04_single_step_undo_redo_and_clean_exit_no_pollution",
        || {
            let h = TableHarness::new("undo-table.md", SAMPLE_TABLE_DOC, false);
            let original = h.buffer_text();
            assert!(!h.buffer.can_undo(), "initial undo stack must be clean");

            // 1. 进格不改内容直接 Esc：零写回、零污染撤销栈
            assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            pump_gtk(15);
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::Escape)
            );
            pump_gtk(15);
            assert!(
                !h.buffer.can_undo(),
                "closing unmodified cell must not pollute native undo stack"
            );
            assert_eq!(h.buffer_text(), original);

            // 2. 改一格并退出 -> 单步 undo 完整还原 -> 单步 redo 完整重现
            assert!(h.blocks.activate_table_cell_by_table_index(0, 2, 0));
            pump_gtk(15);
            h.set_active_cell_text("Beta-Updated");
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::Escape)
            );
            pump_gtk(20);
            let after_edit = h.buffer_text();
            assert!(after_edit.contains("Beta-Updated"));
            assert!(h.buffer.can_undo());

            h.buffer.undo();
            pump_gtk(20);
            assert_eq!(
                h.buffer_text(),
                original,
                "single-step undo must restore exact original"
            );
            assert!(h.buffer.can_redo());

            h.buffer.redo();
            pump_gtk(20);
            assert_eq!(
                h.buffer_text(),
                after_edit,
                "single-step redo must restore edited table"
            );

            // 3. 结构操作（下插行）也支持单步撤销
            h.prepare_and_apply_bg(false);
            assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            pump_gtk(15);
            h.blocks.trigger_table_action(TableAction::InsertRowBelow);
            pump_gtk(20);
            let after_row = h.buffer_text();
            assert_ne!(after_row, after_edit);
            h.blocks.commit_and_close_table_editor(true);
            pump_gtk(15);

            h.buffer.undo();
            pump_gtk(20);
            assert_eq!(
                h.buffer_text(),
                after_edit,
                "single-step undo must revert structural row insertion"
            );

            h.teardown_all();
        },
    );
}

/// A2 ⑥：悬浮操作条、右键菜单动作、只读态豁免与 `FindBar` 命中展开源码。
#[test]
fn table_editor_05_action_bar_context_menu_readonly_exemption_and_findbar() {
    run_on_gtk_test_thread(
        "table_editor_05_action_bar_context_menu_readonly_exemption_and_findbar",
        || {
            let h = TableHarness::new("actions.md", SAMPLE_TABLE_DOC, false);

            // 1. 只读态豁免：`!edit_view.is_editable()` 严禁进入可视化格内编辑
            h.view.set_editable(false);
            assert!(!h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            assert!(!h.blocks.is_table_editing());
            assert!(!h.blocks.table_action_bar().unwrap().is_visible());
            assert!(h.blocks.open_table_context_menu_for_test(0, 1, 0).is_none());
            h.view.set_editable(true);

            // 2. 表头行 (0, 0)：悬浮操作条精确禁用“上插行”和“删除当前行”
            assert!(h.blocks.activate_table_cell_by_table_index(0, 0, 0));
            pump_gtk(20);
            let bar = h.blocks.table_action_bar().unwrap();
            assert!(bar.is_visible());
            assert_eq!(
                bar.button_sensitivities(),
                (false, true, false, true, true, true),
                "header row must disable InsertRowAbove and DeleteRow"
            );

            // 3. 通过悬浮操作条在右侧插入列、下插行、调整对齐
            bar.trigger_button(TableAction::InsertColRight);
            pump_gtk(20);
            assert_eq!(
                h.blocks.active_table_card().unwrap().row_col_counts(),
                (3, 4)
            );
            bar.trigger_button(TableAction::Align(TableAlign::Center));
            pump_gtk(20);
            assert!(
                h.buffer_text().contains(" :-: ") || h.buffer_text().contains(":---:"),
                "new centered column delimiter missing in:\n{}",
                h.buffer_text()
            );

            // 删除刚才新增的列，再移到数据行验证上插行/删行启用
            bar.trigger_button(TableAction::DeleteCol);
            pump_gtk(20);
            assert_eq!(
                h.blocks.active_table_card().unwrap().row_col_counts(),
                (3, 3)
            );
            assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            pump_gtk(15);
            assert_eq!(
                bar.button_sensitivities(),
                (true, true, true, true, true, true)
            );

            // 4. 单元格右键原生 Popover 菜单正常弹出并在关闭后清理
            let pop = h
                .blocks
                .open_table_context_menu_for_test(0, 1, 1)
                .expect("context menu popover should open in editable mode");
            pump_gtk(20);
            assert!(pop.is_visible());
            pop.popdown();
            pump_gtk(20);

            // 5. 处于格内编辑期间 `FindBar` 命中表内文本：自动退出格内编辑并展开原始 GFM 源码
            assert!(h.blocks.is_table_editing());
            h.find.bind(&h.view, &h.buffer, true);
            h.find.open(false);
            h.find.set_query("Alpha");
            pump_gtk(50);
            assert!(
                !h.blocks.is_table_editing(),
                "FindBar match inside table must exit visual table editor"
            );
            assert!(
                !h.blocks.debug_snapshots()[0].folded,
                "FindBar match inside table must unfold raw GFM source"
            );
            h.find.close();
            pump_gtk(40);
            assert!(h.blocks.debug_snapshots()[0].folded);

            // 6. 点击悬浮操作条“编辑源码”：退出可视化编辑并展开原始管道源码
            assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            pump_gtk(20);
            bar.trigger_button(TableAction::EditSource);
            pump_gtk(30);
            assert!(!h.blocks.is_table_editing());
            assert!(!h.blocks.debug_snapshots()[0].folded);

            h.teardown_all();
        },
    );
}

/// A2 ⑦：长文滚动稳定性回归（吸收 M15 v2 经验）：
/// 滚至中部表格（scrollY > 200），全程进出编辑、单行录入、连续 Tab、后台 `apply_prepared` 刷新：
/// - 外层 `vadjustment` 漂移 `<= 1.0px`；
/// - 表格高度波动 `<= 1.0px`；
/// - 末格 `Tab` 自动新增空数据行时，表高单调平滑增长（无先缩后涨或空行回弹），且 `vadjustment` 不跳飞。
#[test]
fn table_editor_06_long_doc_scroll_and_height_stability_regression() {
    run_on_gtk_test_thread(
        "table_editor_06_long_doc_scroll_and_height_stability_regression",
        || {
            let mut long_md = String::from("# 长文表格滚动稳定性回归\n\n");
            for i in 1..=28 {
                long_md.push_str(&format!(
                "前文第 {i} 段：用于构造足够长的顶部滚动距离，验证编辑中部表格时外层视口与滚动条零跳动。\n\n"
            ));
            }
            long_md.push_str(
                "| 指标 | 描述 | 数值 |\n\
             | --- | :---: | ---: |\n\
             | 延迟 | 原位格内编辑 | 12 |\n\
             | 抖动 | 零高度波动 | 0 |\n\n",
            );
            for i in 1..=28 {
                long_md.push_str(&format!(
                "后文第 {i} 段：用于确保表格下方仍有充足正文，防止视口底边触底掩盖高度塌缩回弹。\n\n"
            ));
            }

            let h = TableHarness::new("long-scroll.md", &long_md, false);
            let vadj = h.scrolled.vadjustment();
            assert!(
                vadj.upper() > vadj.page_size() + 600.0,
                "long doc must significantly exceed viewport height: upper={}, page={}",
                vadj.upper(),
                vadj.page_size()
            );

            // 滚动到中部表格清晰可见的位置（scrollY > 200）
            let table_snap_init = h.blocks.debug_snapshots()[0].clone();
            let table_y = f64::from(table_snap_init.pos.unwrap().1);
            let initial_scroll = (table_y - 160.0).max(240.0);
            vadj.set_value(initial_scroll);
            pump_gtk(50);
            h.blocks.reposition_now();
            pump_gtk(30);

            let base_scroll = vadj.value();
            assert!(
                base_scroll > 200.0,
                "expected scrollY > 200, got {base_scroll}"
            );
            let base_table_h = h.blocks.debug_snapshots()[0].size.1;
            let mut max_scroll_drift = 0.0f64;
            let mut max_height_delta = 0i32;

            let mut sample = |stage: &str| {
                pump_gtk(40);
                let cur_scroll = vadj.value();
                let cur_h = h.blocks.debug_snapshots()[0].size.1;
                let s_drift = (cur_scroll - base_scroll).abs();
                let h_delta = (cur_h - base_table_h).abs();
                max_scroll_drift = max_scroll_drift.max(s_drift);
                max_height_delta = max_height_delta.max(h_delta);
                assert!(
                    s_drift <= 1.0,
                    "stage '{stage}': outer vadjustment drifted by {s_drift:.2}px (> 1.0px), base={base_scroll:.2}, cur={cur_scroll:.2}"
                );
                assert!(
                    h_delta <= 1,
                    "stage '{stage}': table height jittered by {h_delta}px (> 1px), base={base_table_h}, cur={cur_h}"
                );
            };

            // 1. 单击进表
            assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            sample("enter_cell_1_0");

            // 2. 单行录入 + 连续 Tab 切格
            h.set_active_cell_text("稳定");
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::TabForward)
            );
            sample("tab_to_1_1");

            h.set_active_cell_text("纯浮层操作条");
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::TabForward)
            );
            sample("tab_to_1_2");

            // 3. 后台刷新到达
            h.prepare_and_apply_bg(false);
            sample("after_bg_refresh");

            // 4. Esc 退出编辑
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::Escape)
            );
            sample("after_escape_exit");

            eprintln!(
                "L15 scroll stability: base_scroll={base_scroll:.1}px, max_scroll_drift={max_scroll_drift:.2}px, base_table_h={base_table_h}px, max_height_delta={max_height_delta}px"
            );

            // 5. 末格 Tab 自动新增空数据行 -> 表高单调平滑增长（无先缩后涨或空行塌缩回弹），且后台刷新后高度稳定
            assert!(h.blocks.activate_table_cell_by_table_index(0, 2, 2));
            pump_gtk(30);
            let h_before_add = h.blocks.debug_snapshots()[0].size.1;
            let scroll_before_add = vadj.value();

            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::TabForward)
            );
            pump_gtk(40);
            let h_after_add_opt = h.blocks.debug_snapshots()[0].size.1;
            let scroll_after_add_opt = vadj.value();
            assert!(
                h_after_add_opt >= h_before_add + 28,
                "adding empty row must monotonically grow table height (before={h_before_add}, after={h_after_add_opt})"
            );
            assert!(
                (scroll_after_add_opt - scroll_before_add).abs() <= 1.0,
                "adding row must not jump outer scroll: before={scroll_before_add}, after={scroll_after_add_opt}"
            );

            // 后台刷新后空行高度不得回弹（|ΔH| <= 1px）
            h.prepare_and_apply_bg(false);
            let h_after_add_bg = h.blocks.debug_snapshots()[0].size.1;
            assert!(
                (h_after_add_bg - h_after_add_opt).abs() <= 1,
                "empty row height must not rebound after bg refresh: optimistic={h_after_add_opt}, bg={h_after_add_bg}"
            );
            assert!(
                (vadj.value() - scroll_before_add).abs() <= 1.0,
                "outer scroll must stay stable after bg refresh of new empty row"
            );

            // 6. 验证表顶靠近视口顶端时悬浮操作条自动翻停至表底，绝不裁切也不压表头
            let cur_slot_y = f64::from(
                h.blocks
                    .active_table_card()
                    .unwrap()
                    .widget()
                    .compute_bounds(&h.overlay)
                    .unwrap()
                    .y(),
            );
            vadj.set_value((vadj.value() + cur_slot_y - 10.0).max(0.0));
            pump_gtk_ms(80);
            let bar = h.blocks.table_action_bar().unwrap();
            let slot_bounds = h
                .blocks
                .active_table_card()
                .unwrap()
                .widget()
                .compute_bounds(&h.overlay)
                .unwrap();
            let bar_bounds = bar.widget().compute_bounds(&h.overlay).unwrap();
            assert!(
                bar_bounds.y() >= slot_bounds.y() + slot_bounds.height() - 1.0,
                "floating bar near viewport top must flip below table: slot={slot_bounds:?}, bar={bar_bounds:?}"
            );
            assert!(
                bar_bounds.y() + bar_bounds.height() <= f64::from(h.overlay.height()) as f32,
                "flipped floating bar must stay within overlay bounds: bar={bar_bounds:?}, overlay_h={}",
                h.overlay.height()
            );

            h.teardown_all();
        },
    );
}

/// A2 ⑧：GTK4 4.22.5 安全铁律（全缓冲零 `\n` 挂 `live_hidden`、零非 `live_block_pad_*` 设置 `pixels_below_lines >= 2`、F03 合规、`teardown` 零循环引用）。
#[test]
fn table_editor_07_gtk4_safety_invariants_and_zero_ref_cycles_after_teardown() {
    run_on_gtk_test_thread(
        "table_editor_07_gtk4_safety_invariants_and_zero_ref_cycles_after_teardown",
        || {
            let h = TableHarness::new("safety.md", SAMPLE_TABLE_DOC, true);
            assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            pump_gtk(20);
            h.set_active_cell_text("安全校验 | 管道");
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::TabForward)
            );
            pump_gtk(20);
            h.prepare_and_apply_bg(true);

            // 1. 全缓冲零 `\n` 挂载 `live_hidden`
            let hidden = h.buffer.tag_table().lookup("live_hidden").unwrap();
            let mut it = h.buffer.start_iter();
            loop {
                if it.char() == '\n' {
                    assert!(
                        !it.has_tag(&hidden),
                        "GTK4 safety violation: newline at offset {} carries live_hidden",
                        it.offset()
                    );
                }
                if !it.forward_char() {
                    break;
                }
            }

            // 2. F03 全表合规 & 零非 `live_block_pad_*` 标签设置 `pixels_below_lines >= 2`
            h.buffer.tag_table().foreach(|tag| {
                let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                if tag.is_left_margin_set() || tag.is_right_margin_set() {
                    assert!(
                        tag.is_accumulative_margin(),
                        "F03 violation: tag '{name}' set margin without accumulative_margin(true)"
                    );
                }
                if !name.starts_with("live_block_pad_") && tag.is_pixels_below_lines_set() {
                    assert!(
                        tag.pixels_below_lines() < 2,
                        "GTK4 safety violation: non-pad tag '{name}' sets pixels_below_lines={}",
                        tag.pixels_below_lines()
                    );
                }
            });

            // 3. `teardown` 后彻底卸载悬浮条与块控件，零引用循环
            let probe = h.blocks.downgrade_probe();
            let bar_widget: gtk4::Widget = h
                .blocks
                .table_action_bar()
                .unwrap()
                .widget()
                .clone()
                .upcast();
            h.teardown_all();
            assert!(
                bar_widget.parent().is_none(),
                "floating action bar must be removed from edit_overlay on teardown"
            );
            drop(bar_widget);
            assert_eq!(
                h.blocks.weak_strong_count(),
                1,
                "LivePreviewBlocksController must have strong_count == 1 after teardown"
            );
            drop(h);
            assert_eq!(
                probe.strong_count(),
                0,
                "zero reference cycles expected after dropping TableHarness"
            );
        },
    );
}

#[test]
fn l17a_f01_table_external_edit_deactivate_no_reentrant_panic() {
    run_on_gtk_test_thread(
        "l17a_f01_table_external_edit_deactivate_no_reentrant_panic",
        || {
            let h = TableHarness::new("f01-table-reentry.md", SAMPLE_TABLE_DOC, false);
            assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            pump_gtk(30);
            let tv = h
                .blocks
                .active_table_card()
                .unwrap()
                .active_text_view()
                .unwrap();
            assert!(
                tv.has_focus(),
                "table cell editor should hold focus before external edit"
            );

            // 外层缓冲直接改写表格所在行（模拟 FindBar Replace / 外部写入触发 on_buffer_lines_edited）
            let tbl_snap = h.blocks.debug_snapshots()[0].clone();
            let mut s = h.buffer.iter_at_line(tbl_snap.first_line as i32).unwrap();
            let mut e = s;
            let _ = e.forward_to_line_end();
            h.buffer.begin_user_action();
            h.buffer.delete(&mut s, &mut e);
            h.buffer.insert(&mut s, "| 改写表头 | 说明 | 数值 |");
            h.buffer.end_user_action();
            pump_gtk(40);

            assert!(
                h.blocks.active_table_cell().is_none(),
                "F01: external edit touching table must cleanly exit cell session without BorrowMutError"
            );
            assert!(!h.blocks.debug_snapshots()[0].folded);
            assert!(h.buffer_text().contains("| 改写表头 | 说明 | 数值 |"));

            h.teardown_all();
        },
    );
}

#[test]
fn l17a_f02_table_context_menu_replace_teardown_and_discard_no_panic() {
    run_on_gtk_test_thread(
        "l17a_f02_table_context_menu_replace_teardown_and_discard_no_panic",
        || {
            // 1. 右键菜单可见时再次右键替换另一单元格，随后在菜单可见时直接 teardown()
            let h = TableHarness::new("f02-ctx-menu.md", SAMPLE_TABLE_DOC, false);
            let pop1 = h
                .blocks
                .open_table_context_menu_for_test(0, 1, 0)
                .expect("first context menu popover");
            pump_gtk(30);
            assert!(pop1.is_visible());

            let pop2 = h
                .blocks
                .open_table_context_menu_for_test(0, 1, 1)
                .expect("second context menu popover replacing first");
            pump_gtk(30);
            assert!(!pop1.is_visible());
            assert!(pop2.is_visible());
            assert_eq!(h.blocks.active_table_cell(), Some((1, 1)));

            // 菜单仍可见时直接 teardown()：严禁 BorrowMutError panic 或残留 parent
            h.teardown_all();
            pump_gtk(30);
            assert!(!pop2.is_visible());
            assert!(pop2.parent().is_none());

            // 2. 右键菜单可见时外层编辑触及表格（on_buffer_lines_edited）：同样安全卸载零 panic
            let h2 = TableHarness::new("f02-ctx-edit.md", SAMPLE_TABLE_DOC, false);
            let pop3 = h2
                .blocks
                .open_table_context_menu_for_test(0, 1, 0)
                .expect("third context menu popover");
            pump_gtk(30);
            assert!(pop3.is_visible());
            let tbl_line = h2.blocks.debug_snapshots()[0].first_line;
            let mut it = h2.buffer.iter_at_line(tbl_line as i32).unwrap();
            h2.buffer.insert(&mut it, " ");
            pump_gtk(30);
            assert!(!pop3.is_visible());
            assert!(pop3.parent().is_none());
            assert!(h2.blocks.active_table_cell().is_none());

            h2.teardown_all();
        },
    );
}

#[test]
fn l17a_f06_table_redo_external_preserves_draft() {
    run_on_gtk_test_thread("l17a_f06_table_redo_external_preserves_draft", || {
        let h = TableHarness::new("f06-table-redo.md", SAMPLE_TABLE_DOC, false);

        // 先构造外层存在可 redo 步，随后进入表格单元格输入未提交草稿
        let mut head = h.buffer.start_iter();
        h.buffer.begin_user_action();
        h.buffer.insert(&mut head, "X");
        h.buffer.end_user_action();
        h.buffer.undo();
        assert!(h.buffer.can_redo());

        assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
        pump_gtk(20);
        h.set_active_cell_text("未提交草稿");
        assert!(
            h.blocks
                .dispatch_table_key_for_test(TableCellKeyAction::RedoExternal)
        );
        pump_gtk(20);
        assert_eq!(
            h.blocks.active_table_cell(),
            Some((1, 0)),
            "F06: RedoExternal with uncommitted table draft must keep editing active"
        );
        assert_eq!(
            h.blocks.active_table_card().unwrap().current_draft(),
            Some((1, 0, "未提交草稿".to_string())),
            "F06: RedoExternal must preserve uncommitted cell draft"
        );

        // 提交后再测试外层 !can_redo() 时按 RedoExternal 同样保留编辑态
        assert!(
            h.blocks
                .dispatch_table_key_for_test(TableCellKeyAction::TabForward)
        );
        pump_gtk(20);
        assert!(!h.buffer.can_redo());
        assert!(
            h.blocks
                .dispatch_table_key_for_test(TableCellKeyAction::RedoExternal)
        );
        pump_gtk(20);
        assert_eq!(
            h.blocks.active_table_cell(),
            Some((1, 1)),
            "F06: RedoExternal when outer !can_redo() must keep cell editing active"
        );

        h.teardown_all();
    });
}

#[test]
fn l17a_f09_irregular_extra_columns_lossless_edit_and_single_step_undo_redo() {
    // 1. 纯模型校验：超额列自动扩充对齐、保留管道转义与 CRLF
    let crlf_irregular =
        "| A | B |\r\n| --- | ---: |\r\n| 1 | 2 | extra1 | extra2 \\| pipe |\r\n| 3 | 4 |\r\n";
    let mut model =
        TableEditorModel::parse(crlf_irregular).expect("must parse irregular GFM table");
    assert_eq!(model.col_count(), 4);
    assert_eq!(
        model.alignments,
        vec![
            TableAlign::Left,
            TableAlign::Right,
            TableAlign::Left,
            TableAlign::Left
        ]
    );
    assert_eq!(model.cell(1, 2), "extra1");
    assert_eq!(model.cell(1, 3), "extra2 \\| pipe");
    assert!(model.set_cell(2, 0, "30"));
    let serialized = model.serialize();
    assert!(serialized.contains("\r\n"));
    assert!(serialized.contains("extra1"));
    assert!(serialized.contains("extra2 \\| pipe"));
    assert!(serialized.contains("30"));
    let reparsed = TableEditorModel::parse(&serialized).unwrap();
    assert_eq!(reparsed.col_count(), 4);
    assert_eq!(reparsed.cell(1, 2), "extra1");
    assert_eq!(reparsed.cell(1, 3), "extra2 \\| pipe");
    assert_eq!(reparsed.cell(2, 0), "30");

    // 2. GTK4 端到端往返：超列编辑写回 + 单步 Ctrl+Z / Ctrl+Shift+Z 无损还原（A4）
    run_on_gtk_test_thread(
        "l17a_f09_irregular_extra_columns_lossless_edit_and_single_step_undo_redo",
        || {
            let doc = "# 超列表格\n\n| A | B |\n| --- | --- |\n| 1 | 2 | extra1 | extra2 \\| pipe |\n| 3 | 4 |\n\n尾段。\n";
            let h = TableHarness::new("f09-irregular.md", doc, false);
            assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            pump_gtk(30);
            let card = h.blocks.active_table_card().unwrap();
            assert_eq!(
                card.row_col_counts().1,
                4,
                "F09: irregular table must expand editor card grid to max_cols=4"
            );

            h.set_active_cell_text("10");
            assert!(
                h.blocks
                    .dispatch_table_key_for_test(TableCellKeyAction::Escape)
            );
            pump_gtk(30);

            let after_edit = h.buffer_text();
            assert!(after_edit.contains("10"));
            assert!(after_edit.contains("extra1"));
            assert!(after_edit.contains("extra2 \\| pipe"));
            assert_eq!(h.session.snapshot().unwrap().text, after_edit);

            // 单步撤销回到精确原始不规则表格
            assert!(h.buffer.can_undo());
            h.buffer.undo();
            pump_gtk(30);
            assert_eq!(h.buffer_text(), doc);
            assert_eq!(h.session.snapshot().unwrap().text, doc);

            // 单步重做恢复无损 4 列表格
            assert!(h.buffer.can_redo());
            h.buffer.redo();
            pump_gtk(30);
            assert_eq!(h.buffer_text(), after_edit);
            assert_eq!(h.session.snapshot().unwrap().text, after_edit);

            h.teardown_all();
        },
    );
}

#[test]
fn l17a_f12_table_idle_sync_and_ime_preedit_reschedule() {
    run_on_gtk_test_thread(
        "l17a_f12_table_idle_sync_and_ime_preedit_reschedule",
        || {
            let h = TableHarness::new("f12-table-idle.md", SAMPLE_TABLE_DOC, false);
            assert!(h.blocks.activate_table_cell_by_table_index(0, 1, 0));
            pump_gtk(20);

            // 1. 纯键入保持焦点不动：1.2s 空闲同步自动写回外层缓冲与 DocumentSession 且保留焦点
            let tv = h
                .blocks
                .active_table_card()
                .unwrap()
                .active_text_view()
                .unwrap();
            tv.buffer().set_text("自动同步表格内容");
            assert!(
                !h.buffer_text().contains("自动同步表格内容"),
                "idle sync should be debounced before 1.2s"
            );
            pump_gtk_ms(1350);
            assert!(
                h.buffer_text().contains("自动同步表格内容"),
                "F12: table pure typing must sync to outer edit_buffer after 1.2s idle"
            );
            assert!(
                h.session
                    .snapshot()
                    .unwrap()
                    .text
                    .contains("自动同步表格内容"),
                "F12: table idle sync must dirty DocumentSession for autosave/checkpoint"
            );
            assert_eq!(
                h.blocks.active_table_cell(),
                Some((1, 0)),
                "F12: idle sync must keep inline table editing active"
            );
            assert!(
                h.blocks
                    .active_table_card()
                    .unwrap()
                    .active_text_view()
                    .unwrap()
                    .has_focus(),
                "F12: idle sync must preserve focus inside active cell"
            );

            // 2. IME 组合态跳过空闲同步后，preedit 结束必须立即补挂重调度并成功写回
            let card = h.blocks.active_table_card().unwrap();
            card.set_preedit_active_for_test(true);
            tv.buffer().set_text("中文组合态待同步");
            pump_gtk_ms(1350);
            assert!(
                !h.buffer_text().contains("中文组合态待同步"),
                "F12: idle sync must skip while IME preedit is active"
            );
            card.set_preedit_active_for_test(false);
            pump_gtk_ms(1350);
            assert!(
                h.buffer_text().contains("中文组合态待同步"),
                "F12: ending IME preedit must reschedule idle sync and flush draft"
            );

            h.teardown_all();
        },
    );
}
