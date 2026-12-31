// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L16 编辑态原生代码块卡片原位编辑与实时词法高亮全套专项非跳过单测（覆盖 A2 ①–⑥）。

use crate::core::Utf16Mapper;
use crate::editor::code_block_editor::{CodeBlockKeyAction, FencedCodeModel};
use crate::editor::findbar::FindBar;
use crate::editor::live_preview::{LivePreviewController, tests::run_on_gtk_test_thread};
use crate::editor::live_preview_blocks::{
    EditBlockKind, LivePreviewBlocksController, PrepareEditBlocksRequest, accent_rgba_bits,
    prepare_edit_blocks_bg,
};
use crate::platform::HortusEditHost;
use crate::platform::style::{
    DEFAULT_ACCENT_RGBA, ThemeContext, apply_source_styles_diff_timed, create_tag_table_for_mode,
};
use crate::render::math::MathRenderService;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DiagramEngine, WorkspaceCore};
use std::sync::Arc;

const SAMPLE_CODE_DOC: &str = "\
# 代码块原位编辑样本

前置普通段落正文。

```rust
pub fn compute(limit: usize) -> usize {
    let label = \"ok\";
    limit + 42
}
```

~~~python
def greet(name: str) -> str:
    return f\"hello {name}\"
~~~

    indented_code_must_stay_text = 1

```mermaid
flowchart LR
    A --> B
```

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

struct CodeBlockHarness {
    _tmp: tempfile::TempDir,
    window: gtk4::Window,
    #[allow(dead_code)]
    host: HortusEditHost,
    #[allow(dead_code)]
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

impl CodeBlockHarness {
    fn new(note_rel: &str, markdown: &str, dark: bool) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let vault_dir = tmp.path().join("vault");
        std::fs::create_dir_all(&vault_dir).unwrap();
        std::fs::write(vault_dir.join(note_rel), markdown).unwrap();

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

        // 实时同步外层缓冲区到 DocumentSession，模拟真实 edit_sync 链路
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
        harness.refresh_blocks(dark);
        harness
    }

    fn refresh_blocks(&self, dark: bool) {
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
        let payload = std::thread::spawn(move || prepare_edit_blocks_bg(&req))
            .join()
            .unwrap()
            .unwrap();
        self.blocks.apply_prepared_blocks(payload);
        pump_gtk(80);
        self.blocks.reposition_now();
        pump_gtk(40);
    }

    fn full_text(&self) -> String {
        self.buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), true)
            .to_string()
    }

    fn teardown_all(&self) {
        self.find.close();
        self.blocks.teardown();
        self.live_preview.teardown();
        self.window.close();
        pump_gtk(60);
    }
}

/// A2 ①：纯围栏模型无损往返（反引号/波浪号、info string/无语言、CRLF/LF、前导缩进）与围栏碰撞自动扩容保护。
#[test]
fn code_block_editor_01_model_lossless_roundtrip_and_fence_collision_expansion() {
    // 1. 多种合法围栏风格 100% 无损往返
    let cases = [
        ("```rust,no_run\nlet a = 1;\n```", '`', 3, Some("rust")),
        (
            "~~~ts title=\"demo.ts\"\r\nconst x = 1;\r\nconst y = 2;\r\n~~~\r\n",
            '~',
            3,
            Some("ts"),
        ),
        ("```\necho plain\n```", '`', 3, None),
        (
            "  ```python\n  def f():\n      return 1\n  ```",
            '`',
            3,
            Some("python"),
        ),
        ("   ~~~~bash\necho hi\n   ~~~~", '~', 4, Some("bash")),
    ];
    for (raw, expected_char, expected_len, expected_lang) in cases {
        let model = FencedCodeModel::parse(raw).expect("valid fenced block must parse");
        assert_eq!(model.fence_char(), expected_char);
        assert_eq!(model.opening_fence_len(), expected_len);
        assert_eq!(model.effective_fence_len(), expected_len);
        assert_eq!(model.language().as_deref(), expected_lang);
        assert_eq!(
            model.serialize(),
            raw,
            "unchanged fenced code block must round-trip byte-for-byte"
        );
    }

    // 2. 缩进代码块与非围栏文本必须被拒绝
    assert!(FencedCodeModel::parse("    let indented = 1;").is_none());
    assert!(FencedCodeModel::parse("plain paragraph").is_none());
    assert!(FencedCodeModel::parse("```rust`bad\nlet x = 1;\n```").is_none());
    assert!(FencedCodeModel::parse("> ~~~\n> a\n> ~~~\n> tail").is_none());
    assert!(FencedCodeModel::parse("> ~~~\n> a\n> ~~~\n> ~~~\n> b\n> ~~~").is_none());
    assert_eq!(
        FencedCodeModel::parse("> ~~~rs\n>abc\n> ~~~")
            .unwrap()
            .body_char_offset_to_source_offset(0),
        9
    );
    assert_eq!(
        FencedCodeModel::parse(">~~~\n>  x\n>~~~")
            .unwrap()
            .serialize(),
        ">~~~\n>  x\n>~~~"
    );

    // 3. 正文无冲突时严格保持原围栏长度
    let mut no_conflict = FencedCodeModel::parse("```rust\nlet a = 1;\n```").unwrap();
    assert!(no_conflict.set_body("let a = 2;\nlet b = \"``\";"));
    assert_eq!(no_conflict.effective_fence_len(), 3);
    assert_eq!(
        no_conflict.serialize(),
        "```rust\nlet a = 2;\nlet b = \"``\";\n```"
    );

    // 4. 正文写入 ``` 冲突行时自动扩容至 ````，写入 ```` 时扩容至 `````，波浪号同理
    let mut backtick_collision = FencedCodeModel::parse("```markdown\nhello\n```").unwrap();
    assert!(backtick_collision.set_body("示例：\n```rust\nlet x = 1;\n```"));
    assert_eq!(backtick_collision.effective_fence_len(), 4);
    let expanded_bt = backtick_collision.serialize();
    assert_eq!(
        expanded_bt,
        "````markdown\n示例：\n```rust\nlet x = 1;\n```\n````"
    );
    let reparsed_bt = FencedCodeModel::parse(&expanded_bt).unwrap();
    assert_eq!(reparsed_bt.opening_fence_len(), 4);
    assert_eq!(reparsed_bt.body(), "示例：\n```rust\nlet x = 1;\n```");

    let mut tilde_collision = FencedCodeModel::parse("~~~md\nhello\n~~~").unwrap();
    assert!(tilde_collision.set_body("~~~\ninner\n~~~~"));
    assert_eq!(tilde_collision.effective_fence_len(), 5);
    let expanded_tilde = tilde_collision.serialize();
    assert!(expanded_tilde.starts_with("~~~~~md\n"));
    assert!(expanded_tilde.ends_with("\n~~~~~"));

    // 5. 与 Rust 内核 extract_fenced_code_blocks_for_edit 往返 100% 一致
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    let doc = format!("# 围栏扩容往返\n\n{expanded_bt}\n\n尾段。\n");
    std::fs::write(vault.join("fence.md"), &doc).unwrap();
    let core = WorkspaceCore::in_directories(
        tmp.path().join("cfg").to_string_lossy().into_owned(),
        tmp.path().join("cache").to_string_lossy().into_owned(),
    )
    .unwrap();
    let vault_root = vault.to_string_lossy().into_owned();
    let handle = core.open_vault(vault_root.clone()).unwrap();
    let session = core
        .open_document(vault_root.clone(), "fence.md".into())
        .unwrap();
    let req = PrepareEditBlocksRequest {
        note_path: "fence.md".into(),
        vault_root,
        session,
        core,
        handle: Some(handle),
        diagram_engine: DiagramEngine::new().unwrap(),
        math_service: Arc::new(MathRenderService::new()),
        content_width: 720.0,
        font_size: 15.0,
        dark: true,
        high_contrast: false,
        accent_rgba_bits: accent_rgba_bits(DEFAULT_ACCENT_RGBA),
    };
    let payload = prepare_edit_blocks_bg(&req).unwrap();
    assert_eq!(payload.blocks.len(), 1);
    assert_eq!(payload.blocks[0].kind, EditBlockKind::CodeBlock);
    match &payload.blocks[0].data {
        crate::editor::live_preview_blocks::PreparedEditBlockData::CodeBlock { code, language } => {
            assert_eq!(language.as_deref(), Some("markdown"));
            assert_eq!(code, "示例：\n```rust\nlet x = 1;\n```");
        }
        _ => panic!("expected CodeBlock"),
    }
}

/// A2 ②：单击原位激活、精准光标落点、实时词法高亮与主题联动、`Tab`/`Shift+Tab`/`Return`/`Up`/`Down`/`Esc` 及点外退出。
#[test]
fn code_block_editor_02_single_click_cursor_placement_live_highlight_and_keyboard_flow() {
    run_on_gtk_test_thread(
        "code_block_editor_02_single_click_cursor_placement_live_highlight_and_keyboard_flow",
        || {
            let h = CodeBlockHarness::new("code-edit-flow.md", SAMPLE_CODE_DOC, true);
            let snaps = h.blocks.debug_snapshots();
            assert_eq!(
                snaps.iter().map(|s| s.kind).collect::<Vec<_>>(),
                vec![
                    EditBlockKind::CodeBlock,
                    EditBlockKind::CodeBlock,
                    EditBlockKind::Mermaid,
                ]
            );
            assert!(snaps.iter().all(|s| s.folded && s.mounted));

            let editors = h.blocks.code_editors();
            assert_eq!(editors.len(), 2);
            let ed0 = editors[0].clone();
            let card0 = ed0.card().clone();
            let tv0 = card0.text_view().clone();
            let buf0 = card0.buffer().clone();

            // 1. 计算第 1 行中间字符（"label"）的真实控件坐标并模拟单击激活：验证精准落点而非强制跳首/尾
            let target_char = card0.code_text().find("label").unwrap();
            let target_offset = card0.code_text()[..target_char].chars().count() as i32;
            let iter_loc = tv0.iter_location(&buf0.iter_at_offset(target_offset));
            let (wx, wy) = tv0.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                iter_loc.x() + 2,
                iter_loc.y() + iter_loc.height() / 2,
            );
            assert!(ed0.simulate_click_at_point(f64::from(wx), f64::from(wy)));
            pump_gtk(40);

            assert!(h.blocks.is_code_editing());
            assert!(tv0.is_editable());
            assert!(tv0.is_cursor_visible());
            assert!(card0.widget().has_css_class("hortus-code-card-editing"));
            // 保持围栏折叠隐藏（绝不闪回 ```rust 源码）
            assert!(h.blocks.debug_snapshots()[0].folded);
            let placed_off = buf0.iter_at_mark(&buf0.get_insert()).offset();
            assert!(
                placed_off > 0 && placed_off < buf0.char_count(),
                "click must place cursor near clicked character, got {placed_off} (target={target_offset})"
            );
            assert!(
                (placed_off - target_offset).abs() <= 2,
                "cursor offset {placed_off} drifted too far from clicked target {target_offset}"
            );

            // 2. 实时词法高亮 + 主题切换在活动编辑态同步生效
            let kw_tag = buf0.tag_table().lookup("syn_keyword").unwrap();
            let str_tag = buf0.tag_table().lookup("syn_string").unwrap();
            let comment_tag = buf0.tag_table().lookup("syn_comment").unwrap();
            let end_it = buf0.end_iter();
            buf0.place_cursor(&end_it);
            buf0.insert_at_cursor("\nconst TAG: &str = \"live\"; // 实时注释");
            pump_gtk(30);
            let updated_text = card0.code_text();
            let const_off = updated_text[..updated_text.find("const ").unwrap()]
                .chars()
                .count() as i32;
            let live_str_off = updated_text[..updated_text.find("\"live\"").unwrap()]
                .chars()
                .count() as i32;
            let cmt_off = updated_text[..updated_text.find("// 实时注释").unwrap()]
                .chars()
                .count() as i32;
            assert!(
                buf0.iter_at_offset(const_off).has_tag(&kw_tag),
                "newly typed keyword must receive syn_keyword live"
            );
            assert!(
                buf0.iter_at_offset(live_str_off).has_tag(&str_tag),
                "newly typed string must receive syn_string live"
            );
            assert!(
                buf0.iter_at_offset(cmt_off).has_tag(&comment_tag),
                "newly typed comment must receive syn_comment live"
            );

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
            assert_ne!(light_kw, dark_kw);

            // 3. Tab 缩进（含多行选区批量缩进）/ Shift+Tab（含 ISO_Left_Tab 批量反缩进）/ Return 自动延续缩进
            let last_line_start = buf0.iter_at_line(buf0.line_count() - 1).unwrap();
            buf0.place_cursor(&last_line_start);
            assert_eq!(
                ed0.simulate_key(gdk::Key::Tab, gdk::ModifierType::empty()),
                glib::Propagation::Stop
            );
            let after_tab = card0.code_text();
            assert!(after_tab.ends_with("\n    const TAG: &str = \"live\"; // 实时注释"));

            // 在缩进行尾按 Return：自动延续 4 空格缩进
            let eof = buf0.end_iter();
            buf0.place_cursor(&eof);
            assert_eq!(
                ed0.simulate_key(gdk::Key::Return, gdk::ModifierType::empty()),
                glib::Propagation::Stop
            );
            buf0.insert_at_cursor("let next = 1;");
            assert!(card0.code_text().ends_with("\n    let next = 1;"));

            // 多行选区批量 Tab 缩进与 Shift+Tab 反缩进
            let total_lines = buf0.line_count();
            let sel_s = buf0.iter_at_line(total_lines - 2).unwrap();
            let sel_e = buf0.end_iter();
            buf0.select_range(&sel_s, &sel_e);
            assert_eq!(
                ed0.simulate_key(gdk::Key::Tab, gdk::ModifierType::empty()),
                glib::Propagation::Stop
            );
            assert!(card0.code_text().ends_with("\n        let next = 1;"));
            assert_eq!(
                ed0.simulate_key(gdk::Key::ISO_Left_Tab, gdk::ModifierType::SHIFT_MASK),
                glib::Propagation::Stop
            );
            assert!(card0.code_text().ends_with("\n    let next = 1;"));

            // 单行 Shift+Tab 反缩进回 0 空格
            let eof2 = buf0.end_iter();
            buf0.place_cursor(&eof2);
            assert_eq!(
                ed0.simulate_key(gdk::Key::ISO_Left_Tab, gdk::ModifierType::SHIFT_MASK),
                glib::Propagation::Stop
            );
            assert!(card0.code_text().ends_with("\nlet next = 1;"));

            // 4. Esc 提交修改并退出编辑态，焦点归还外层 edit_view
            assert_eq!(
                ed0.simulate_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                glib::Propagation::Stop
            );
            pump_gtk(30);
            assert!(!h.blocks.is_code_editing());
            assert!(!tv0.is_editable());
            assert!(!tv0.is_cursor_visible());
            assert!(!card0.widget().has_css_class("hortus-code-card-editing"));
            let outer_after_esc = h.full_text();
            assert!(outer_after_esc.contains("let next = 1;"));
            assert!(outer_after_esc.contains("```rust\n"));

            // 5. Up 首行穿出至代码块上一行正文，Down 末行穿出至代码块下一行正文
            let block0_first = h.blocks.debug_snapshots()[0].first_line;
            let block0_last = h.blocks.debug_snapshots()[0].last_line;
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            pump_gtk(20);
            assert_eq!(
                ed0.simulate_key(gdk::Key::Up, gdk::ModifierType::empty()),
                glib::Propagation::Stop
            );
            pump_gtk(20);
            assert!(!h.blocks.is_code_editing());
            let outer_line_above = h.buffer.iter_at_mark(&h.buffer.get_insert()).line() as usize;
            assert_eq!(outer_line_above, block0_first - 1);

            let end_off = buf0.char_count();
            assert!(h.blocks.activate_code_block_by_index(0, Some(end_off)));
            pump_gtk(20);
            assert_eq!(
                ed0.simulate_key(gdk::Key::Down, gdk::ModifierType::empty()),
                glib::Propagation::Stop
            );
            pump_gtk(20);
            assert!(!h.blocks.is_code_editing());
            let outer_line_below = h.buffer.iter_at_mark(&h.buffer.get_insert()).line() as usize;
            assert_eq!(outer_line_below, block0_last + 1);

            // 6. 点击卡片外部提交并收起
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            buf0.insert_at_cursor("// outside-commit\n");
            h.blocks.commit_and_close_code_editor(true);
            pump_gtk(20);
            assert!(!h.blocks.is_code_editing());
            assert!(h.full_text().contains("// outside-commit"));

            h.teardown_all();
        },
    );
}

/// A2 ③：连续录字 + 后台 `apply_prepared_blocks` 零失焦不丢字原地复用 + IME `preedit` 护栏。
#[test]
fn code_block_editor_03_continuous_typing_bg_refresh_reuse_and_ime_preedit_guard() {
    run_on_gtk_test_thread(
        "code_block_editor_03_continuous_typing_bg_refresh_reuse_and_ime_preedit_guard",
        || {
            let h = CodeBlockHarness::new("code-bg-ime.md", SAMPLE_CODE_DOC, true);
            assert!(h.blocks.activate_code_block_by_index(0, Some(6)));
            pump_gtk(30);

            let active_tv_before = h.blocks.active_code_text_view().expect("active tv");
            let ptr_before = active_tv_before.as_ptr() as usize;
            let buf = active_tv_before.buffer();

            // 连续录字（未提交到外层 edit_buffer）
            buf.insert_at_cursor("/* draft */");
            let draft_expected = buf
                .text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string();
            let cursor_expected = buf.iter_at_mark(&buf.get_insert()).offset();

            // 模拟后台新 revision 到达：外层头部插入一行触发新 revision，随后执行 apply_prepared_blocks
            {
                let mut start = h.buffer.start_iter();
                h.buffer.begin_user_action();
                h.buffer.insert(&mut start, "顶部外部更新\n");
                h.buffer.end_user_action();
            }
            h.refresh_blocks(true);

            assert!(
                h.blocks.is_code_editing(),
                "bg refresh must keep code editing active"
            );
            let active_tv_after = h.blocks.active_code_text_view().expect("active tv after");
            assert_eq!(
                active_tv_after.as_ptr() as usize,
                ptr_before,
                "active CodeBlockCard TextView must be reused in place across bg refresh"
            );
            let draft_after = active_tv_after
                .buffer()
                .text(
                    &active_tv_after.buffer().start_iter(),
                    &active_tv_after.buffer().end_iter(),
                    false,
                )
                .to_string();
            assert_eq!(
                draft_after, draft_expected,
                "uncommitted draft must survive bg refresh"
            );
            assert_eq!(
                active_tv_after
                    .buffer()
                    .iter_at_mark(&active_tv_after.buffer().get_insert())
                    .offset(),
                cursor_expected,
                "cursor offset must stay intact across bg refresh"
            );

            // 中文 IME preedit 激活期间：Tab / Shift+Tab / ISO_Left_Tab / Return / Up / Down / Esc 必须全放行
            let ed = h.blocks.active_code_editor().expect("active code editor");
            ed.set_preedit_active_for_test(true);
            for (key, mods) in [
                (gdk::Key::Tab, gdk::ModifierType::empty()),
                (gdk::Key::Tab, gdk::ModifierType::SHIFT_MASK),
                (gdk::Key::ISO_Left_Tab, gdk::ModifierType::SHIFT_MASK),
                (gdk::Key::Return, gdk::ModifierType::empty()),
                (gdk::Key::Up, gdk::ModifierType::empty()),
                (gdk::Key::Down, gdk::ModifierType::empty()),
                (gdk::Key::Escape, gdk::ModifierType::empty()),
            ] {
                assert_eq!(
                    ed.simulate_key(key, mods),
                    glib::Propagation::Proceed,
                    "IME preedit must pass through {key:?}"
                );
                assert!(
                    h.blocks.is_code_editing(),
                    "IME key must not exit code editor"
                );
            }
            assert_eq!(ed.current_code(), draft_expected);

            // 结束 IME 组字后 Esc 正常提交退出
            ed.set_preedit_active_for_test(false);
            assert_eq!(
                ed.simulate_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                glib::Propagation::Stop
            );
            assert!(!h.blocks.is_code_editing());
            assert!(h.full_text().contains("/* draft */"));

            h.teardown_all();
        },
    );
}

/// A2 ④：未改动零污染撤销栈、退出单步原生 Undo/Redo、卡内撤销耗尽透传外层撤销与主动刷盘（Ctrl+S）不丢焦点。
#[test]
fn code_block_editor_04_single_step_native_undo_redo_clean_exit_and_flush_save() {
    run_on_gtk_test_thread(
        "code_block_editor_04_single_step_native_undo_redo_clean_exit_and_flush_save",
        || {
            let h = CodeBlockHarness::new("code-undo.md", SAMPLE_CODE_DOC, true);
            assert!(!h.buffer.can_undo());

            // 1. 进卡未改动退出：严禁写回，外层 can_undo() 必须保持 false
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            let ed0 = h.blocks.active_code_editor().unwrap();
            assert_eq!(
                ed0.simulate_key(gdk::Key::Escape, gdk::ModifierType::empty()),
                glib::Propagation::Stop
            );
            pump_gtk(20);
            assert!(!h.blocks.is_code_editing());
            assert!(
                !h.buffer.can_undo(),
                "exiting without edits must not pollute outer undo stack"
            );
            assert_eq!(h.full_text(), SAMPLE_CODE_DOC);

            // 2. 进卡修改代码退出：单步 undo() 完整还原、单步 redo() 完整重现
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            let tv0 = h.blocks.active_code_text_view().unwrap();
            let buf0 = tv0.buffer();
            buf0.begin_user_action();
            buf0.insert_at_cursor("// step-1\n");
            buf0.end_user_action();
            buf0.begin_user_action();
            let mut end = buf0.end_iter();
            buf0.insert(&mut end, "\n// step-1-tail");
            buf0.end_user_action();
            h.blocks.commit_and_close_code_editor(true);
            pump_gtk(30);

            let after_first_edit = h.full_text();
            assert!(after_first_edit.contains("// step-1\n"));
            assert!(after_first_edit.contains("// step-1-tail"));
            assert!(h.buffer.can_undo());

            h.buffer.undo();
            pump_gtk(30);
            assert_eq!(
                h.full_text(),
                SAMPLE_CODE_DOC,
                "single undo() must revert entire code block edit"
            );

            assert!(h.buffer.can_redo());
            h.buffer.redo();
            pump_gtk(30);
            assert_eq!(
                h.full_text(),
                after_first_edit,
                "single redo() must restore entire code block edit"
            );

            // 3. 刷新后再次进卡，验证卡内本地 Undo/Redo 正常，且耗尽后 Ctrl+Z / Ctrl+Shift+Z 透传外层撤销/重做
            h.refresh_blocks(true);
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            let ed_after = h.blocks.active_code_editor().unwrap();
            let local_buf = ed_after.card().buffer();
            assert!(!local_buf.can_undo());
            local_buf.begin_user_action();
            local_buf.insert_at_cursor("// local-only\n");
            local_buf.end_user_action();
            assert!(local_buf.can_undo());
            // 本地有可撤销历史时 Ctrl+Z 交由卡片原生缓冲区处理，不退出卡片
            assert_eq!(
                ed_after.simulate_key(gdk::Key::z, gdk::ModifierType::CONTROL_MASK),
                glib::Propagation::Proceed
            );
            local_buf.undo();
            assert!(!local_buf.can_undo());
            assert!(h.blocks.is_code_editing());

            // 本地 Undo 耗尽后再次 Ctrl+Z：平滑收起卡片并透传外层撤销
            assert_eq!(
                ed_after.simulate_key(gdk::Key::z, gdk::ModifierType::CONTROL_MASK),
                glib::Propagation::Stop
            );
            pump_gtk(30);
            assert!(!h.blocks.is_code_editing());
            assert_eq!(
                h.full_text(),
                SAMPLE_CODE_DOC,
                "Ctrl+Z when local card undo is empty must forward undo to outer edit_buffer"
            );

            // 刷新后进卡且本地 Redo 为空时按 Ctrl+Shift+Z：平滑收起并透传外层重做
            h.refresh_blocks(true);
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            let ed_redo = h.blocks.active_code_editor().unwrap();
            assert!(!ed_redo.card().buffer().can_redo());
            assert_eq!(
                ed_redo.simulate_key(
                    gdk::Key::Z,
                    gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
                ),
                glib::Propagation::Stop
            );
            pump_gtk(30);
            assert!(!h.blocks.is_code_editing());
            assert_eq!(
                h.full_text(),
                after_first_edit,
                "Ctrl+Shift+Z when local card redo is empty must forward redo to outer edit_buffer"
            );

            // 再次进卡验证 Ctrl+S 主动刷盘（flush_active_inline_editors）不踢走焦点、不丢光标
            h.refresh_blocks(true);
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            let tv_save = h.blocks.active_code_text_view().unwrap();
            let buf_save = tv_save.buffer();
            buf_save.insert_at_cursor("// ctrl-s-flush\n");
            let cursor_before_flush = buf_save.iter_at_mark(&buf_save.get_insert()).offset();

            assert!(h.blocks.flush_active_inline_editors());
            pump_gtk(30);
            assert!(
                h.blocks.is_code_editing(),
                "Ctrl+S flush must keep code block editing active"
            );
            assert!(tv_save.is_editable());
            assert_eq!(
                buf_save.iter_at_mark(&buf_save.get_insert()).offset(),
                cursor_before_flush,
                "Ctrl+S flush must preserve cursor offset"
            );
            assert!(h.full_text().contains("// ctrl-s-flush\n"));
            assert!(
                h.session
                    .snapshot()
                    .unwrap()
                    .text
                    .contains("// ctrl-s-flush\n"),
                "flushed edits must be synchronized to DocumentSession for saving"
            );

            // 紧接 redo() 之后的刷盘应被 seal_gtk_undo_group 独立分栈，可单步撤销
            h.blocks.commit_and_close_code_editor(true);
            pump_gtk(20);
            h.buffer.undo();
            pump_gtk(20);
            assert_eq!(h.full_text(), after_first_edit);

            h.teardown_all();
        },
    );
}

/// A2 ⑤：只读豁免、铅笔“编辑源码”提交并展开完整围栏、`FindBar` 命中自动退出原位编辑并展开源码。
#[test]
fn code_block_editor_05_escape_hatch_readonly_exemption_and_findbar_coordination() {
    run_on_gtk_test_thread(
        "code_block_editor_05_escape_hatch_readonly_exemption_and_findbar_coordination",
        || {
            let h = CodeBlockHarness::new("code-escape.md", SAMPLE_CODE_DOC, true);

            // 1. 只读态严禁单击进入原位编辑
            h.view.set_editable(false);
            let ed0 = h.blocks.code_editors()[0].clone();
            assert!(!ed0.simulate_click_at_point(24.0, 20.0));
            assert!(!h.blocks.activate_code_block_by_index(0, Some(0)));
            assert!(!h.blocks.is_code_editing());
            assert!(!ed0.card().text_view().is_editable());

            // 恢复可写
            h.view.set_editable(true);

            // 2. 卡内改字后逃生舱展开源码：先提交未保存改动，再退出原位编辑并展开原始围栏源码
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            let tv0 = h.blocks.active_code_text_view().unwrap();
            tv0.buffer().insert_at_cursor("// before-escape\n");
            assert!(h.blocks.enter_block_source_by_index(0));
            pump_gtk(40);
            assert!(!h.blocks.is_code_editing());
            assert!(
                !h.blocks.debug_snapshots()[0].folded,
                "enter_block_source_by_index must expand raw fenced markdown"
            );
            assert!(
                h.full_text().contains("// before-escape\n"),
                "enter_block_source_by_index must commit unsaved edits before expanding source"
            );

            // 移出光标复折并刷新
            let start = h.buffer.start_iter();
            h.buffer.place_cursor(&start);
            pump_gtk(40);
            h.refresh_blocks(true);
            assert!(h.blocks.debug_snapshots()[0].folded);

            // 3. FindBar 命中正在编辑的代码块内 token：自动提交并退出原位编辑、展开原始围栏源码
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            let tv_find = h.blocks.active_code_text_view().unwrap();
            tv_find.buffer().insert_at_cursor("// before-find\n");
            h.find.bind(&h.view, &h.buffer, true);
            h.find.open(false);
            h.find.set_query("compute");
            pump_gtk(50);

            assert!(
                !h.blocks.is_code_editing(),
                "FindBar match inside active code block must exit inline editing"
            );
            assert!(
                !h.blocks.debug_snapshots()[0].folded,
                "FindBar match inside code block must unfold raw markdown"
            );
            assert!(
                h.full_text().contains("// before-find\n"),
                "FindBar exit must preserve edits made before search"
            );

            h.find.close();
            pump_gtk(40);
            assert!(h.blocks.debug_snapshots()[0].folded);

            h.teardown_all();
        },
    );
}

/// A2 ⑥：长文滚动稳定性（`scrollY > 200` 全程 `drift <= 1.0px`、`height_delta <= 1px`，增行单调不跳飞）
/// 与 GTK4 4.22.5 安全铁律及 `teardown()` 零循环引用。
#[test]
fn code_block_editor_06_long_doc_scroll_stability_and_gtk4_safety_invariants() {
    run_on_gtk_test_thread(
        "code_block_editor_06_long_doc_scroll_stability_and_gtk4_safety_invariants",
        || {
            let mut long_md = String::from("# 长文档中部代码块滚动回归\n\n");
            for i in 1..=28 {
                long_md.push_str(&format!(
                    "前置段落第 {i} 节：用于把代码块推至文档中部并触发真实滚动视口。\n\n"
                ));
            }
            long_md.push_str(
                "```rust\n\
                 pub fn score(base: i32) -> i32 {\n\
                     let factor = 3;\n\
                     base * factor + 7\n\
                 }\n\
                 ```\n\n",
            );
            for i in 1..=28 {
                long_md.push_str(&format!(
                    "后置段落第 {i} 节：保持足够可滚动高度用于检验增行无回弹与零漂移。\n\n"
                ));
            }

            let h = CodeBlockHarness::new("code-long-scroll.md", &long_md, true);
            pump_gtk_ms(80);

            let vadj = h.scrolled.vadjustment();
            let max_scroll = (vadj.upper() - vadj.page_size()).max(0.0);
            assert!(
                max_scroll > 300.0,
                "long doc must be scrollable (max_scroll={max_scroll})"
            );

            // 滚动到中部代码块附近（scrollY > 200）
            let code_line = h.blocks.debug_snapshots()[0].first_line;
            let line_it = h.buffer.iter_at_line(code_line as i32).unwrap();
            let (line_y, _) = h.view.line_yrange(&line_it);
            let target_scroll = (f64::from(line_y) - 140.0).clamp(220.0, max_scroll);
            vadj.set_value(target_scroll);
            pump_gtk_ms(60);

            let base_scroll = vadj.value();
            assert!(base_scroll > 200.0, "base_scroll={base_scroll}");
            let base_height = h.blocks.debug_snapshots()[0].size.1;
            let mut max_scroll_drift = 0.0f64;
            let mut max_height_delta = 0i32;

            let mut sample = |blocks: &LivePreviewBlocksController| {
                pump_gtk_ms(40);
                let drift = (vadj.value() - base_scroll).abs();
                max_scroll_drift = max_scroll_drift.max(drift);
                let h_now = blocks.debug_snapshots()[0].size.1;
                max_height_delta = max_height_delta.max((h_now - base_height).abs());
            };

            // 1. 进入编辑、单行改字、后台刷新、退出编辑：全程零滚动跳动、零高度波动
            assert!(h.blocks.activate_code_block_by_index(0, Some(10)));
            sample(&h.blocks);

            let tv = h.blocks.active_code_text_view().unwrap();
            tv.buffer().insert_at_cursor("/* inline */");
            sample(&h.blocks);

            assert!(h.blocks.flush_active_inline_editors());
            sample(&h.blocks);

            h.refresh_blocks(true);
            sample(&h.blocks);

            h.blocks.commit_and_close_code_editor(true);
            sample(&h.blocks);

            assert!(
                max_scroll_drift <= 1.0,
                "single-line edit/refresh/exit scroll drift {max_scroll_drift:.2}px > 1.0px"
            );
            assert!(
                max_height_delta <= 1,
                "single-line edit/refresh/exit height delta {max_height_delta}px > 1px"
            );

            // 2. 增删代码行：卡片高度单调增长、不发生滚动条跳飞
            let scroll_before_grow = vadj.value();
            let height_before_grow = h.blocks.debug_snapshots()[0].size.1;
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            let tv_grow = h.blocks.active_code_text_view().unwrap();
            let end_it = tv_grow.buffer().end_iter();
            tv_grow.buffer().place_cursor(&end_it);
            tv_grow
                .buffer()
                .insert_at_cursor("\n// line-a\n// line-b\n// line-c\n// line-d");
            pump_gtk_ms(60);
            h.blocks.reposition_now();
            pump_gtk(40);
            let height_after_grow = h.blocks.debug_snapshots()[0].size.1;
            assert!(
                height_after_grow > height_before_grow + 40,
                "adding 4 lines must monotonically grow code card height ({height_before_grow} -> {height_after_grow})"
            );
            assert!(
                (vadj.value() - scroll_before_grow).abs() <= 40.0,
                "adding lines must not jump outer scroll away (before={scroll_before_grow}, after={})",
                vadj.value()
            );

            h.blocks.commit_and_close_code_editor(true);
            pump_gtk_ms(50);
            let height_after_commit = h.blocks.debug_snapshots()[0].size.1;
            assert!(
                (height_after_commit - height_after_grow).abs() <= 2,
                "committing added lines must not shrink-then-grow bounce ({height_after_grow} -> {height_after_commit})"
            );
            println!(
                "L16_SCROLL_METRICS: base_scroll={base_scroll:.2}px max_scroll_drift={max_scroll_drift:.2}px max_height_delta={max_height_delta}px grow={height_before_grow}px->{height_after_grow}px->{height_after_commit}px"
            );

            // 3. GTK4 4.22.5 安全铁律全量核验：
            //    a) 全缓冲零 `\n` 挂载 `live_hidden`
            if let Some(hidden) = h.buffer.tag_table().lookup("live_hidden") {
                let mut it = h.buffer.start_iter();
                while !it.is_end() {
                    if it.char() == '\n' {
                        assert!(
                            !it.has_tag(&hidden),
                            "newline at offset {} must never carry live_hidden",
                            it.offset()
                        );
                    }
                    if !it.forward_char() {
                        break;
                    }
                }
            }
            //    b) 零非 `live_block_pad_*` 标签设置 pixels_below_lines >= 2
            //    c) F03：零未设 accumulative_margin 的 left_margin / right_margin 标签
            h.buffer.tag_table().foreach(|tag| {
                let name = tag.name().map(|s| s.to_string()).unwrap_or_default();
                if !name.starts_with("live_block_pad_") && tag.is_pixels_below_lines_set() {
                    assert!(
                        tag.pixels_below_lines() < 2,
                        "non-pad tag '{name}' has pixels_below_lines={}",
                        tag.pixels_below_lines()
                    );
                }
                if tag.is_left_margin_set() || tag.is_right_margin_set() {
                    assert!(
                        tag.is_accumulative_margin(),
                        "F03 violation: tag '{name}' sets margin without accumulative_margin"
                    );
                }
            });

            // 4. teardown + drop 零循环引用（控制器 + 全部 CodeBlockCard）
            let card_weaks: Vec<_> = h
                .blocks
                .code_cards()
                .iter()
                .map(|c| c.widget().downgrade())
                .collect();
            assert_eq!(card_weaks.len(), 1);
            let probe = h.blocks.downgrade_probe();
            h.teardown_all();
            drop(h);
            pump_gtk(60);
            assert_eq!(
                probe.strong_count(),
                0,
                "LivePreviewBlocksController leaked"
            );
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
fn l17a_f06_code_redo_external_discard_reset_and_idle_sync_undo_consistent() {
    run_on_gtk_test_thread(
        "l17a_f06_code_redo_external_discard_reset_and_idle_sync_undo_consistent",
        || {
            let doc = "# 代码 F06\n\n```rust\nlet v = 0;\n```\n\n尾段。\n";
            let h = CodeBlockHarness::new("f06-code.md", doc, true);

            // 1. 外层可 redo 与不可 redo 两种情况下，存在本地草稿按 RedoExternal 均必须保留编辑态与草稿
            let mut head = h.buffer.start_iter();
            h.buffer.begin_user_action();
            h.buffer.insert(&mut head, "P");
            h.buffer.end_user_action();
            h.buffer.undo();
            assert!(h.buffer.can_redo());

            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            let tv = h.blocks.active_code_text_view().unwrap();
            tv.buffer().insert_at_cursor("// unsaved_draft\n");
            assert!(
                h.blocks
                    .dispatch_code_key_for_test(CodeBlockKeyAction::RedoExternal)
            );
            pump_gtk(20);
            assert!(
                h.blocks.is_code_editing(),
                "F06: RedoExternal must not close code editor with draft"
            );
            assert!(
                tv.buffer()
                    .text(&tv.buffer().start_iter(), &tv.buffer().end_iter(), true)
                    .contains("// unsaved_draft\n")
            );

            // 2. close_code_editor_inner(..., false, ...) 丢弃本地改动时必须把卡片文本复位回 synced_body
            h.blocks.discard_active_code_editor_for_test();
            pump_gtk(20);
            assert!(!h.blocks.is_code_editing());
            assert_eq!(
                h.blocks.code_editors()[0].current_code(),
                "let v = 0;",
                "F06: discarding local code draft must reset card buffer back to synced_body"
            );
            assert_eq!(h.full_text(), doc);

            // 3. code_idle_sync 后本地 Ctrl+Z 退回再按 Esc：必须通过撤销外层步数回退，不把旧文重复压入外层撤销栈
            let h2 = CodeBlockHarness::new("f06-code-idle-esc.md", doc, true);
            assert!(!h2.buffer.can_undo());
            assert!(h2.blocks.activate_code_block_by_index(0, Some(0)));
            let tv2 = h2.blocks.active_code_text_view().unwrap();
            tv2.buffer().begin_user_action();
            tv2.buffer().insert_at_cursor("// idle_synced\n");
            tv2.buffer().end_user_action();
            pump_gtk_ms(1350);
            assert!(h2.full_text().contains("// idle_synced\n"));
            assert!(h2.buffer.can_undo());

            // 本地撤销退回原正文，再按 Esc 退出
            assert!(tv2.buffer().can_undo());
            tv2.buffer().undo();
            assert_eq!(
                h2.blocks.active_code_editor().unwrap().current_code(),
                "let v = 0;"
            );
            assert!(
                h2.blocks
                    .dispatch_code_key_for_test(CodeBlockKeyAction::Escape)
            );
            pump_gtk(30);
            assert_eq!(h2.full_text(), doc);
            assert!(
                !h2.buffer.can_undo(),
                "F06: Esc after local undo of code_idle_sync must undo outer step rather than pushing duplicate edit"
            );

            // 4. code_idle_sync 后本地 Ctrl+Z 退回再按 UndoExternal：对齐外层后直接撤销进入代码块前的上一步
            let h3 = CodeBlockHarness::new("f06-code-idle-undoext.md", doc, true);
            let mut top = h3.buffer.start_iter();
            h3.buffer.begin_user_action();
            h3.buffer.insert(&mut top, "PREFIX ");
            h3.buffer.end_user_action();
            assert!(h3.full_text().starts_with("PREFIX "));
            h3.refresh_blocks(true);

            assert!(h3.blocks.activate_code_block_by_index(0, Some(0)));
            let tv3 = h3.blocks.active_code_text_view().unwrap();
            tv3.buffer().begin_user_action();
            tv3.buffer().insert_at_cursor("// synced_step\n");
            tv3.buffer().end_user_action();
            pump_gtk_ms(1350);
            assert!(h3.full_text().contains("// synced_step\n"));

            // 第 1 次本地 Ctrl+Z 退回卡内改动
            tv3.buffer().undo();
            assert!(!tv3.buffer().can_undo());
            // 第 2 次 Ctrl+Z 走 UndoExternal：应直接撤销进入前的 "PREFIX " 一步，不丢步不滞留
            assert!(
                h3.blocks
                    .dispatch_code_key_for_test(CodeBlockKeyAction::UndoExternal)
            );
            pump_gtk(30);
            assert_eq!(
                h3.full_text(),
                doc,
                "F06: UndoExternal after local undo of idle-synced code must cleanly undo prior outer step"
            );

            h.teardown_all();
            h2.teardown_all();
            h3.teardown_all();
        },
    );
}

#[test]
fn l17a_f12_code_ime_preedit_end_reschedules_idle_sync() {
    run_on_gtk_test_thread(
        "l17a_f12_code_ime_preedit_end_reschedules_idle_sync",
        || {
            let doc = "# 代码 IME 重调度\n\n```rust\nlet x = 1;\n```\n";
            let h = CodeBlockHarness::new("f12-code-ime.md", doc, true);
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            let ed = h.blocks.active_code_editor().unwrap();
            let tv = h.blocks.active_code_text_view().unwrap();

            // 在 preedit 活动期间修改代码并跨过 1.2s 空闲定时器：应被跳过并记录待同步标记
            ed.set_preedit_active_for_test(true);
            tv.buffer().insert_at_cursor("// ime_pending\n");
            pump_gtk_ms(1350);
            assert!(
                !h.full_text().contains("// ime_pending\n"),
                "F12: code idle sync must skip while IME preedit is active"
            );

            // preedit 归空后立即补挂空闲同步并在 1.2s 后自动写回外层缓冲且保持原位编辑态
            ed.set_preedit_active_for_test(false);
            pump_gtk_ms(1350);
            assert!(
                h.full_text().contains("// ime_pending\n"),
                "F12: ending code IME preedit must reschedule idle sync and flush pending draft"
            );
            assert!(
                h.session
                    .snapshot()
                    .unwrap()
                    .text
                    .contains("// ime_pending\n"),
                "F12: rescheduled code idle sync must reach DocumentSession"
            );
            assert!(h.blocks.is_code_editing());

            // 若文本未变更，IME 取消不应产生多余外层写入
            let rev_before = h.session.snapshot().unwrap().revision;
            ed.set_preedit_active_for_test(true);
            ed.set_preedit_active_for_test(false);
            pump_gtk_ms(1350);
            assert_eq!(h.session.snapshot().unwrap().revision, rev_before);

            h.teardown_all();
        },
    );
}

#[test]
fn l17a_f13_discarding_unrelated_block_preserves_active_focus_and_ime() {
    run_on_gtk_test_thread(
        "l17a_f13_discarding_unrelated_block_preserves_active_focus_and_ime",
        || {
            let h = CodeBlockHarness::new("f13-multi-card.md", SAMPLE_CODE_DOC, true);
            assert_eq!(h.blocks.code_editors().len(), 2);

            // 在第 0 张代码卡内激活原位编辑，定位光标并置 IME 预编辑态
            assert!(h.blocks.activate_code_block_by_index(0, Some(7)));
            pump_gtk(30);
            let tv0 = h.blocks.active_code_text_view().unwrap();
            let ed0 = h.blocks.active_code_editor().unwrap();
            assert!(
                tv0.has_focus(),
                "active code editor must have focus before theme switch"
            );
            ed0.set_preedit_active_for_test(true);
            let parent_before = tv0.ancestor(gtk4::TextView::static_type());
            assert!(parent_before.is_some());

            // 1. 切换深/浅主题刷新：第 1 张无关代码卡 fingerprint 变化被淘汰重建，
            //    严禁卸载共享 GtkTextViewChild 导致第 0 张活动卡失焦或中断 IME！
            h.refresh_blocks(false);
            pump_gtk_ms(80);

            assert!(
                h.blocks.is_code_editing(),
                "F13: discarding unrelated card on theme switch must not exit active code editor"
            );
            assert!(
                tv0.parent().is_some() && tv0.is_ancestor(&h.view),
                "F13: active code TextView must remain mounted inside edit_view"
            );
            assert!(
                tv0.has_focus(),
                "F13: active code TextView must retain keyboard focus across unrelated block discard"
            );
            assert_eq!(
                tv0.buffer()
                    .iter_at_mark(&tv0.buffer().get_insert())
                    .offset(),
                7,
                "F13: cursor offset inside active code editor must stay unchanged"
            );
            assert!(
                ed0.is_preedit_active(),
                "F13: IME preedit state must remain intact across unrelated block discard"
            );

            // 2. 删除后续无关代码块后再次刷新：活动卡仍保持完整焦点、光标与 IME
            let full = h.full_text();
            let py_pos = full.find("~~~python").unwrap();
            let del_char = full[..py_pos].chars().count() as i32;
            let mut s = h.buffer.iter_at_offset(del_char);
            let mut e = h.buffer.end_iter();
            h.buffer.delete(&mut s, &mut e);
            pump_gtk(30);
            h.refresh_blocks(false);
            pump_gtk_ms(80);

            assert!(h.blocks.is_code_editing());
            assert!(
                tv0.has_focus(),
                "F13: deleting unrelated trailing block must preserve active focus"
            );
            assert_eq!(
                tv0.buffer()
                    .iter_at_mark(&tv0.buffer().get_insert())
                    .offset(),
                7
            );
            assert!(ed0.is_preedit_active());

            h.teardown_all();
        },
    );
}

#[test]
fn l17a_f14_clearing_code_body_stays_in_inline_editing_across_idle_sync() {
    run_on_gtk_test_thread(
        "l17a_f14_clearing_code_body_stays_in_inline_editing_across_idle_sync",
        || {
            let doc = "# 空围栏回归\n\n```rust\nlet x = 1;\n```\n\n尾段。\n";
            let h = CodeBlockHarness::new("f14-empty-fence.md", doc, true);
            assert!(h.blocks.activate_code_block_by_index(0, Some(0)));
            let tv = h.blocks.active_code_text_view().unwrap();

            // 1. 清空正文并保持焦点跨过 1.2s 空闲写回与后台重新准备
            tv.buffer().set_text("");
            pump_gtk_ms(1350);
            assert!(
                h.full_text().contains("```rust\n```"),
                "idle sync should write empty fenced block while preserving fences"
            );
            h.refresh_blocks(true);
            pump_gtk_ms(60);

            assert!(
                h.blocks.is_code_editing(),
                "F14: clearing code body and refreshing after idle sync must NOT exit inline editing"
            );
            assert!(tv.is_editable() && tv.has_focus());

            // 继续键入新代码并提交，确保写回正确
            tv.buffer().insert_at_cursor("let recovered = 99;");
            assert!(
                h.blocks
                    .dispatch_code_key_for_test(CodeBlockKeyAction::Escape)
            );
            pump_gtk(30);
            assert!(h.full_text().contains("```rust\nlet recovered = 99;\n```"));

            // 2. 删除围栏本身（源码模式）仍必须正常卸载卡片、不保留幽灵块
            h.refresh_blocks(true);
            assert_eq!(h.blocks.code_editors().len(), 1);
            let mut s = h.buffer.iter_at_line(2).unwrap();
            let mut e = h.buffer.iter_at_line(5).unwrap();
            h.buffer.delete(&mut s, &mut e);
            pump_gtk(30);
            h.refresh_blocks(true);
            assert_eq!(
                h.blocks.code_editors().len(),
                0,
                "F14: deleting fences themselves must cleanly unmount the code block card"
            );

            h.teardown_all();
        },
    );
}
