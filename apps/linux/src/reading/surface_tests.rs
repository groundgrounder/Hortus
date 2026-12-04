// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 阅读态 `ReadingSurfaceHandle` 集成测试。

use super::*;
use crate::editor::FindBar;
use crate::platform::style::{DEFAULT_ACCENT_RGBA, ThemeContext};
use crate::reading::prepare::{PrepareReadingRequest, prepare_reading_note_bg};
use gtk4::glib;

#[test]
fn reading_surface_code_block_cards_support_find_plain_text_and_zero_cycles() {
    crate::editor::live_preview::tests::run_on_gtk_test_thread(
        "reading_surface_code_block_cards_support_find_plain_text_and_zero_cycles",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let note = concat!(
                "# Code Reading\n\n",
                "Prose mentions FINDME_TOKEN before code.\n\n",
                "```python\n",
                "def FINDME_TOKEN(limit: int) -> int:\n",
                "    return limit + 1\n",
                "```\n\n",
                "```\n",
                "echo plain_block\n",
                "```\n\n",
                "```mermaid\n",
                "flowchart LR\n",
                "  A --> B\n",
                "```\n"
            );
            std::fs::write(vault.join("CodeSurface.md"), note).unwrap();

            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let handle = core
                .open_vault(vault.to_string_lossy().into_owned())
                .unwrap();
            let session = core
                .open_document(
                    vault.to_string_lossy().into_owned(),
                    "CodeSurface.md".into(),
                )
                .unwrap();
            let diagram_engine = DiagramEngine::new().unwrap();
            let math_service = Arc::new(MathRenderService::new());

            let prepared = prepare_reading_note_bg(&PrepareReadingRequest {
                note_path: "CodeSurface.md".into(),
                vault_root: vault.to_string_lossy().into_owned(),
                session,
                core: Arc::clone(&core),
                handle: Some(Arc::clone(&handle)),
                diagram_engine: Arc::clone(&diagram_engine),
                math_service: Arc::clone(&math_service),
                content_width: 720.0,
                font_size: 15.0,
                dark: true,
                main_thread: std::thread::current().id(),
            })
            .unwrap();

            let env = ReadingEnv {
                note_path: "CodeSurface.md".into(),
                shared_note_path: Rc::new(RefCell::new("CodeSurface.md".into())),
                vault_root: vault.to_string_lossy().into_owned(),
                core,
                handle,
                diagram_engine,
                math_service,
                font_size: 15.0,
                content_width: 720.0,
                ancestors: vec!["CodeSurface.md".into()],
                parent_window: None,
                scrolled: None,
                callbacks: EmbedCallbacks {
                    on_open_note: Rc::new(|_, _| {}),
                    on_open_external: Rc::new(|_| {}),
                    on_open_tag: Rc::new(|_| {}),
                    on_export_diagram: Rc::new(|_, _| {}),
                    on_open_focus: Rc::new(|_, _| {}),
                },
                on_open_source: Rc::new(|_, _| {}),
                on_open_tag: Rc::new(|_| {}),
            };

            let surface = build_reading_surface(
                &prepared,
                &env,
                Rc::new(|_, _, _| {}),
                Rc::new(|_, _| {}),
            );

            let code_cards: Vec<&CodeBlockCard> = surface
                .segments
                .iter()
                .filter_map(|seg| match seg {
                    ReadingSegment::CodeBlock { card, .. } => Some(card),
                    _ => None,
                })
                .collect();
            assert_eq!(code_cards.len(), 2);
            assert_eq!(code_cards[0].language(), Some("python"));
            assert_eq!(code_cards[1].language(), None);

            let text_views = surface.text_views();
            assert!(
                text_views.len() >= 3,
                "text_views() must include prose and both code block views, got {}",
                text_views.len()
            );
            let plain = surface.plain_text();
            assert!(plain.contains("def FINDME_TOKEN(limit: int) -> int:"));
            assert!(plain.contains("echo plain_block"));

            // FindBar 跨正文与代码块双向高亮
            let find = FindBar::new();
            find.bind_reading(&surface);
            find.open(false);
            find.set_query("FINDME_TOKEN");
            let code_buf = code_cards[0].buffer();
            let find_match = code_buf.tag_table().lookup("find_match").unwrap();
            let find_cur = code_buf.tag_table().lookup("find_current").unwrap();
            let mut it = code_buf.start_iter();
            let mut found_highlight = false;
            while !it.is_end() {
                if it.has_tag(&find_match) || it.has_tag(&find_cur) {
                    found_highlight = true;
                    break;
                }
                if !it.forward_to_tag_toggle(None::<&gtk4::TextTag>) {
                    break;
                }
            }
            assert!(
                found_highlight,
                "FindBar must highlight matches inside reading-mode code block cards"
            );

            // 实时切换亮色/暗色主题
            surface.apply_code_theme(ThemeContext {
                is_dark: false,
                high_contrast: false,
                accent: DEFAULT_ACCENT_RGBA,
            });
            surface.apply_code_theme(ThemeContext {
                is_dark: true,
                high_contrast: true,
                accent: DEFAULT_ACCENT_RGBA,
            });

            let weak_card0 = code_cards[0].widget().downgrade();
            let weak_card1 = code_cards[1].widget().downgrade();
            find.teardown();
            drop(find);
            drop(surface);
            let ctx = glib::MainContext::default();
            while ctx.pending() {
                ctx.iteration(false);
            }
            assert!(
                weak_card0.upgrade().is_none(),
                "CodeBlockCard[0] leaked after ReadingSurfaceHandle drop"
            );
            assert!(
                weak_card1.upgrade().is_none(),
                "CodeBlockCard[1] leaked after ReadingSurfaceHandle drop"
            );
        },
    );
}

#[test]
fn reading_surface_multilevel_lists_hanging_indent_h1_overlay_and_narrow_clamp() {
    crate::editor::live_preview::tests::run_on_gtk_test_thread(
        "reading_surface_multilevel_lists_hanging_indent_h1_overlay_and_narrow_clamp",
        || {
            crate::platform::style::install_css();
            crate::platform::style::update_editor_font_size_css(15.0);

            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let note = concat!(
                "# 首行标题与底线测试\n\n",
                "这是一段普通正文段落，用于核验阅读态行距与正文段后留白层次。\n\n",
                "- 一级无序列表超长折行验证内容：用来测试当这一条中文与英文混合长文本超过阅读列宽自动换行到第二行时，折行起点应当像素级对齐首行正文首字。\n",
                "  - 二级无序列表空心圆环符号验证与缩进台阶测试文本。\n",
                "    - 三级无序列表小方点符号验证与更深一级缩进台阶测试文本。\n",
                "      - 四级循环回实心圆点验证。\n",
                "12. 有序列表超长折行对齐测试内容：确保两位数字前缀在阅读态发生自动折行之后，第二行文字左侧与首行正文首字精确左对齐。\n",
                "- [ ] 任务列表超长折行对齐测试内容：确保复选框符号在阅读态发生自动折行之后，第二行文字左侧与首行正文首字精确左对齐。\n",
                "- [x] 已完成任务条目。\n\n",
                "> 引用块正文内容。\n\n",
                "> [!note] 提示标题\n",
                "> 提示块正文内容。\n"
            );
            std::fs::write(vault.join("TypoRead.md"), note).unwrap();

            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let handle = core
                .open_vault(vault.to_string_lossy().into_owned())
                .unwrap();
            let session = core
                .open_document(vault.to_string_lossy().into_owned(), "TypoRead.md".into())
                .unwrap();
            let diagram_engine = DiagramEngine::new().unwrap();
            let math_service = Arc::new(MathRenderService::new());

            let prepared = prepare_reading_note_bg(&PrepareReadingRequest {
                note_path: "TypoRead.md".into(),
                vault_root: vault.to_string_lossy().into_owned(),
                session,
                core: Arc::clone(&core),
                handle: Some(Arc::clone(&handle)),
                diagram_engine: Arc::clone(&diagram_engine),
                math_service: Arc::clone(&math_service),
                content_width: 480.0,
                font_size: 15.0,
                dark: false,
                main_thread: std::thread::current().id(),
            })
            .unwrap();

            let env = ReadingEnv {
                note_path: "TypoRead.md".into(),
                shared_note_path: Rc::new(RefCell::new("TypoRead.md".into())),
                vault_root: vault.to_string_lossy().into_owned(),
                core,
                handle,
                diagram_engine,
                math_service,
                font_size: 15.0,
                content_width: 480.0,
                ancestors: vec!["TypoRead.md".into()],
                parent_window: None,
                scrolled: None,
                callbacks: EmbedCallbacks {
                    on_open_note: Rc::new(|_, _| {}),
                    on_open_external: Rc::new(|_| {}),
                    on_open_tag: Rc::new(|_| {}),
                    on_export_diagram: Rc::new(|_, _| {}),
                    on_open_focus: Rc::new(|_, _| {}),
                },
                on_open_source: Rc::new(|_, _| {}),
                on_open_tag: Rc::new(|_| {}),
            };

            let surface = build_reading_surface(
                &prepared,
                &env,
                Rc::new(|_, _, _| {}),
                Rc::new(|_, _| {}),
            );

            // 1. 验证原地替换层级循环符号 • / ◦ / ▪ 与透明占位标签
            let plain = surface.plain_text();
            assert!(
                plain.contains("• 一级无序列表"),
                "missing L0 bullet in {plain}"
            );
            assert!(
                plain.contains("◦ 二级无序列表"),
                "missing L1 hollow bullet in {plain}"
            );
            assert!(
                plain.contains("▪ 三级无序列表"),
                "missing L2 square bullet in {plain}"
            );
            assert!(
                plain.contains("• 四级循环"),
                "missing L3 wrapped bullet in {plain}"
            );
            assert!(
                plain.contains("☐  任务列表"),
                "missing unchecked task in {plain}"
            );
            assert!(
                plain.contains("☑  已完成任务"),
                "missing checked task in {plain}"
            );

            // 2. 验证首段 H1 / 列表触发 Overlay 包裹（绘制底线 + 竖条 + 共享矢量符号）与首行段前距归零
            let first_child = surface.content_box.first_child().unwrap();
            assert!(
                first_child.is::<gtk4::Overlay>(),
                "reading text segment with H1/lists must be wrapped in gtk4::Overlay"
            );
            let (tv, buf) = surface.text_views().into_iter().next().unwrap();
            let first_tag = buf.tag_table().lookup("first_line_no_top_pad").unwrap();
            assert!(buf.start_iter().has_tag(&first_tag));
            let bullet_masked = buf.tag_table().lookup("reading_bullet_masked").unwrap();
            let task_masked = buf.tag_table().lookup("reading_task_masked").unwrap();
            let callout_block_tag = buf.tag_table().lookup("callout_block").unwrap();
            let quote_block_tag = buf.tag_table().lookup("quote_block").unwrap();

            let raw_check = buf
                .text(&buf.start_iter(), &buf.end_iter(), true)
                .to_string();
            let off_of = |needle: &str| -> i32 {
                let b = raw_check
                    .find(needle)
                    .unwrap_or_else(|| panic!("missing {needle} in {raw_check}"));
                raw_check[..b].chars().count() as i32
            };
            assert!(buf.iter_at_offset(off_of("• 一级")).has_tag(&bullet_masked));
            assert!(buf.iter_at_offset(off_of("◦ 二级")).has_tag(&bullet_masked));
            assert!(buf.iter_at_offset(off_of("▪ 三级")).has_tag(&bullet_masked));
            assert!(buf.iter_at_offset(off_of("☐  任务")).has_tag(&task_masked));
            assert!(
                buf.iter_at_offset(off_of("☑  已完成"))
                    .has_tag(&task_masked)
            );

            // Callout 整块（标题行 + 正文行）均挂有 callout_block 且无 quote_block；普通引用仅挂 quote_block
            let quote_it = buf.iter_at_offset(off_of("引用块正文"));
            assert!(quote_it.has_tag(&quote_block_tag));
            assert!(!quote_it.has_tag(&callout_block_tag));
            let callout_title_it = buf.iter_at_offset(off_of("提示标题"));
            let callout_body_it = buf.iter_at_offset(off_of("提示块正文"));
            assert!(
                callout_title_it.has_tag(&callout_block_tag)
                    && !callout_title_it.has_tag(&quote_block_tag),
                "reading callout title must carry callout_block without quote_block"
            );
            assert!(
                callout_body_it.has_tag(&callout_block_tag)
                    && !callout_body_it.has_tag(&quote_block_tag),
                "reading callout body must carry callout_block without quote_block"
            );

            // 3. 真实 GTK4 布局测量：块级台阶缩进 + 折行第 2 行像素级悬挂对齐（误差 <= 2px）
            let win = gtk4::Window::builder()
                .default_width(480)
                .default_height(720)
                .child(&surface.root)
                .build();
            win.present();
            let ctx = glib::MainContext::default();
            for _ in 0..40 {
                while ctx.pending() {
                    ctx.iteration(false);
                }
                if tv.is_mapped() && tv.width() >= 400 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(12));
            }

            let full = buf
                .text(&buf.start_iter(), &buf.end_iter(), true)
                .to_string();
            let char_of = |needle: &str| -> i32 {
                let b = full
                    .find(needle)
                    .unwrap_or_else(|| panic!("missing {needle}"));
                full[..b].chars().count() as i32
            };

            let x_l0 = tv
                .iter_location(&buf.iter_at_offset(char_of("一级无序")))
                .x();
            let x_l1 = tv
                .iter_location(&buf.iter_at_offset(char_of("二级无序")))
                .x();
            let x_l2 = tv
                .iter_location(&buf.iter_at_offset(char_of("三级无序")))
                .x();
            assert!(
                x_l0 < x_l1 && x_l1 < x_l2,
                "expected stepped list indentation x0({x_l0}) < x1({x_l1}) < x2({x_l2})"
            );

            for needle in ["一级无序", "有序列表", "任务列表"] {
                let content_off = char_of(needle);
                let content_it = buf.iter_at_offset(content_off);
                let content_rect = tv.iter_location(&content_it);
                let mut scan = content_it;
                let mut wrapped_x = None;
                while !scan.ends_line() && scan.forward_char() {
                    let r = tv.iter_location(&scan);
                    if r.y() > content_rect.y() + 4 {
                        wrapped_x = Some(r.x());
                        break;
                    }
                }
                let line2_x = wrapped_x.unwrap_or_else(|| {
                    panic!("expected '{needle}' list line to wrap onto line 2")
                });
                assert!(
                    (line2_x - content_rect.x()).abs() <= 2,
                    "reading hanging indent mismatch for '{needle}': line1_x={}, line2_x={line2_x}",
                    content_rect.x()
                );
            }

            // 4. 窄窗 45% 保护：缩窄至 260px 后深层列表 left_margin <= round(260 * 0.45)
            surface.relayout_to_width(260.0);
            let l3_it = buf.iter_at_offset(char_of("四级循环"));
            let mut l3_line_start = l3_it;
            l3_line_start.set_line_offset(0);
            let max_narrow = (260.0f64 * 0.45).round() as i32;
            let applied_left = l3_line_start
                .tags()
                .into_iter()
                .find(|t| t.name().is_some_and(|n| n.starts_with("reading_list_")))
                .map(|t| t.left_margin())
                .expect("expected reading_list_* tag on L3 item");
            assert!(
                applied_left <= max_narrow,
                "narrow window guard failed: left_margin={applied_left} > {max_narrow}"
            );

            let weak_root = surface.root.downgrade();
            let weak_tv = tv.downgrade();
            win.set_child(None::<&gtk4::Widget>);
            win.close();
            drop(tv);
            drop(buf);
            drop(first_child);
            drop(surface);
            drop(win);
            for _ in 0..10 {
                while ctx.pending() {
                    ctx.iteration(false);
                }
            }
            assert!(
                weak_root.upgrade().is_none() && weak_tv.upgrade().is_none(),
                "reading surface with vector list marker overlay must drop with zero reference cycles (root_alive={}, tv_alive={})",
                weak_root.upgrade().is_some(),
                weak_tv.upgrade().is_some()
            );
        },
    );
}

#[test]
fn strip_reading_list_indents_remaps_all_offsets_precisely() {
    let mut text = concat!(
        "标题中文😀\n",
        "\n",
        "• 一级中文项\n",
        "  • 二级嵌套中文含 \u{fffc} 与双链目标 和 #标签 以及 \u{fffc} 结尾\n",
        "    • 三级中文项含外链文字\n",
        "\t\t• 四级制表符缩进项\n",
        "  ☐  嵌套任务含 \u{fffc} 公式\n",
        ">   • 保留引用前缀后缩进项\n",
        "  • 代码块内受保护不剥离\n",
    )
    .to_string();

    let char_pos_of = |s: &str, needle: &str| -> usize {
        let b = s.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
        s[..b].chars().count()
    };
    let char_range_of = |s: &str, needle: &str| -> (i32, i32) {
        let start = char_pos_of(s, needle);
        let len = needle.chars().count();
        (start as i32, (start + len) as i32)
    };

    let l2_indent_start = char_pos_of(&text, "  • 二级");
    let l3_indent_start = char_pos_of(&text, "    • 三级");
    let protected_range = char_range_of(&text, "  • 代码块内受保护不剥离");
    let quote_line_range = char_range_of(&text, ">   • 保留引用前缀后缩进项");
    let wiki_range = char_range_of(&text, "双链目标");
    let tag_range = char_range_of(&text, "#标签");
    let ext_range = char_range_of(&text, "外链文字");

    // 覆盖：完全在缩进内（应丢弃）、起点在缩进内（左裁剪）、终点在缩进内（右裁剪）、跨多行嵌套缩进、受保护代码行
    let mut runs: Vec<(i32, i32, u32)> = vec![
        (l2_indent_start as i32, (l2_indent_start + 2) as i32, 1),
        (
            (l2_indent_start + 1) as i32,
            (l2_indent_start + 8) as i32,
            2,
        ),
        (0, (l3_indent_start + 2) as i32, 4),
        (quote_line_range.0, quote_line_range.1, 64),
        (protected_range.0, protected_range.1, 32),
    ];

    // 收集原始文本中全部 3 个行内公式占位符 '\u{fffc}' 的字符偏移
    let mut inline_positions: Vec<usize> = text
        .chars()
        .enumerate()
        .filter_map(|(i, c)| (c == '\u{fffc}').then_some(i))
        .collect();
    assert_eq!(inline_positions.len(), 3);

    let mut link_spans = vec![
        LinkSpan {
            char_start: wiki_range.0,
            char_end: wiki_range.1,
            action: LinkAction::Wiki {
                target: "TargetNote".into(),
                heading: None,
                resolved_path: Some("TargetNote.md".into()),
            },
        },
        LinkSpan {
            char_start: tag_range.0,
            char_end: tag_range.1,
            action: LinkAction::Tag("标签".into()),
        },
        LinkSpan {
            char_start: ext_range.0,
            char_end: ext_range.1,
            action: LinkAction::ExternalUrl("https://example.invalid".into()),
        },
    ];

    let total_old_chars = text.chars().count() as i32;
    let mut source_anchors = vec![
        (0u64, 0i32),
        (10, l2_indent_start as i32),
        (25, (l2_indent_start + 1) as i32),
        (40, l3_indent_start as i32),
        (70, protected_range.0),
        (100, total_old_chars),
    ];

    let list_lines = strip_reading_list_indents(
        &mut text,
        &mut runs,
        &mut inline_positions,
        |p| p,
        &mut link_spans,
        &mut source_anchors,
    );

    let expected = concat!(
        "标题中文😀\n",
        "\n",
        "• 一级中文项\n",
        "◦ 二级嵌套中文含 \u{fffc} 与双链目标 和 #标签 以及 \u{fffc} 结尾\n",
        "▪ 三级中文项含外链文字\n",
        "• 四级制表符缩进项\n",
        "☐  嵌套任务含 \u{fffc} 公式\n",
        "> • 保留引用前缀后缩进项\n",
        "  • 代码块内受保护不剥离\n",
    );
    assert_eq!(text, expected);

    let chars: Vec<char> = text.chars().collect();
    let slice_chars =
        |s: i32, e: i32| -> String { chars[s as usize..e as usize].iter().collect() };

    // 1. runs：完全被剥离的 mask=1 已丢弃；跨缩进边界裁剪与跨行缩短全部精确
    assert!(runs.iter().all(|(_, _, m)| *m != 1));
    let run2 = runs.iter().find(|(_, _, m)| *m == 2).unwrap();
    assert_eq!(slice_chars(run2.0, run2.1), "◦ 二级嵌套");
    let run4 = runs.iter().find(|(_, _, m)| *m == 4).unwrap();
    assert_eq!(
        slice_chars(run4.0, run4.1),
        "标题中文😀\n\n• 一级中文项\n◦ 二级嵌套中文含 \u{fffc} 与双链目标 和 #标签 以及 \u{fffc} 结尾\n"
    );
    let run_quote = runs.iter().find(|(_, _, m)| *m == 64).unwrap();
    assert_eq!(
        slice_chars(run_quote.0, run_quote.1),
        "> • 保留引用前缀后缩进项"
    );
    let run_prot = runs.iter().find(|(_, _, m)| *m == 32).unwrap();
    assert_eq!(
        slice_chars(run_prot.0, run_prot.1),
        "  • 代码块内受保护不剥离"
    );

    // 2. inline_anchors：3 处公式占位符均精确指向 '\u{fffc}'
    assert_eq!(inline_positions.len(), 3);
    for &pos in &inline_positions {
        assert_eq!(chars[pos], '\u{fffc}', "inline anchor offset {pos} drifted");
    }
    assert_eq!(
        inline_positions,
        text.chars()
            .enumerate()
            .filter_map(|(i, c)| (c == '\u{fffc}').then_some(i))
            .collect::<Vec<_>>()
    );

    // 3. link_spans：精确覆盖目标文字且不含任何前导空白
    assert_eq!(link_spans.len(), 3);
    assert_eq!(
        slice_chars(link_spans[0].char_start, link_spans[0].char_end),
        "双链目标"
    );
    assert_eq!(
        slice_chars(link_spans[1].char_start, link_spans[1].char_end),
        "#标签"
    );
    assert_eq!(
        slice_chars(link_spans[2].char_start, link_spans[2].char_end),
        "外链文字"
    );

    // 4. source_anchors：严格单调不减且末锚点落于新 EOF
    let new_total = chars.len() as i32;
    assert_eq!(source_anchors.last().unwrap().1, new_total);
    for w in source_anchors.windows(2) {
        assert!(w[0].0 <= w[1].0 && w[0].1 <= w[1].1);
    }
    assert_eq!(chars[source_anchors[1].1 as usize], '◦');
    assert_eq!(chars[source_anchors[2].1 as usize], '◦');
    assert_eq!(chars[source_anchors[3].1 as usize], '▪');

    // 5. list_lines：6 条非受保护列表行 marker_char_offset 精确落位各自符号，受保护代码行未入列
    assert_eq!(list_lines.len(), 6);
    let expected_markers = ['•', '◦', '▪', '•', '☐', '•'];
    for (meta, expected_sym) in list_lines.iter().zip(expected_markers) {
        assert_eq!(
            chars[meta.marker_char_offset as usize], expected_sym,
            "marker_char_offset {} mismatch on line {}",
            meta.marker_char_offset, meta.line_idx
        );
    }
}

#[test]
fn reading_surface_nested_lists_zero_invisible_and_hit_test_safety() {
    crate::editor::live_preview::tests::run_on_gtk_test_thread(
        "reading_surface_nested_lists_zero_invisible_and_hit_test_safety",
        || {
            crate::platform::style::install_css();
            crate::platform::style::update_editor_font_size_css(15.0);

            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("TargetNote.md"), "# Target\n\n目标笔记正文。\n")
                .unwrap();
            std::fs::write(
                vault.join("EmbedNote.md"),
                concat!(
                    "- 嵌入一级列表\n",
                    "  - 嵌入二级多字节中文列表含 [[TargetNote|嵌入双链]] 与公式 $a^2 + b^2 = c^2$\n",
                    "    - 嵌入三级短\n",
                ),
            )
            .unwrap();

            let note = concat!(
                "# 阅读态嵌套列表安全与重映射回归\n\n",
                "- 一级无序列表超长折行验证内容：用于确认多字节中文与英文混合长文本超过阅读列宽自动换行到第二行时悬挂对齐仍然精确。\n",
                "  - 二级嵌套列表含多字节中文、[[TargetNote|中文双链]]、[外部链接](https://example.invalid/doc)、#知识标签 与行内公式 $E = mc^2$ 用于测试底距命中与偏移重映射\n",
                "    - 三级短\n",
                "      - 四级循环实心点含多字节中文与公式 $\\frac{\\alpha + \\beta}{\\gamma}$ 与 [[TargetNote]]\n",
                "  - [ ] 嵌套未完成任务列表含中文与外链 [示例链接](https://example.invalid/task) 及公式 $x_1 + x_2$\n",
                "  - [x] 嵌套已完成短\n",
                "1. 一级有序列表\n",
                "   1. 二级有序嵌套含多字节中文与 [[TargetNote|有序双链]] 与公式 $\\sum_{i=1}^n i$\n",
                "      1. 三级短\n\n",
                "> 引用内列表：\n",
                "> - 引用一级列表\n",
                ">   - 引用二级长多字节中文列表含 [[TargetNote|引用双链]] 与公式 $\\pi r^2$\n",
                ">     - 引用三级短\n\n",
                "> [!note] 提示块内列表\n",
                "> - 提示一级列表\n",
                ">   - 提示二级长多字节中文列表含 [提示链接](https://example.invalid/callout) 与 #提示标签\n",
                ">     - 提示三级短\n\n",
                "![[EmbedNote]]\n",
            );
            std::fs::write(vault.join("NestedRead.md"), note).unwrap();

            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let handle = core
                .open_vault(vault.to_string_lossy().into_owned())
                .unwrap();
            handle.update_search_index(
                vec![
                    "TargetNote.md".into(),
                    "EmbedNote.md".into(),
                    "NestedRead.md".into(),
                ],
                vec![],
            );
            let session = core
                .open_document(vault.to_string_lossy().into_owned(), "NestedRead.md".into())
                .unwrap();
            let diagram_engine = DiagramEngine::new().unwrap();
            let math_service = Arc::new(MathRenderService::new());

            let req = PrepareReadingRequest {
                note_path: "NestedRead.md".into(),
                vault_root: vault.to_string_lossy().into_owned(),
                session,
                core: Arc::clone(&core),
                handle: Some(Arc::clone(&handle)),
                diagram_engine: Arc::clone(&diagram_engine),
                math_service: Arc::clone(&math_service),
                content_width: 480.0,
                font_size: 15.0,
                dark: false,
                main_thread: std::thread::current().id(),
            };
            let prepared = std::thread::spawn(move || prepare_reading_note_bg(&req))
                .join()
                .unwrap()
                .unwrap();

            let env = ReadingEnv {
                note_path: "NestedRead.md".into(),
                shared_note_path: Rc::new(RefCell::new("NestedRead.md".into())),
                vault_root: vault.to_string_lossy().into_owned(),
                core,
                handle,
                diagram_engine,
                math_service,
                font_size: 15.0,
                content_width: 480.0,
                ancestors: vec!["NestedRead.md".into()],
                parent_window: None,
                scrolled: None,
                callbacks: EmbedCallbacks {
                    on_open_note: Rc::new(|_, _| {}),
                    on_open_external: Rc::new(|_| {}),
                    on_open_tag: Rc::new(|_| {}),
                    on_export_diagram: Rc::new(|_, _| {}),
                    on_open_focus: Rc::new(|_, _| {}),
                },
                on_open_source: Rc::new(|_, _| {}),
                on_open_tag: Rc::new(|_| {}),
            };

            let surface = build_reading_surface(
                &prepared,
                &env,
                Rc::new(|_, _, _| {}),
                Rc::new(|_, _| {}),
            );

            // 收集全部阅读文本视图（含 EmbedCard 内嵌文本视图）
            let mut all_views: Vec<(gtk4::TextView, gtk4::TextBuffer)> = surface.text_views();
            let mut embed_view_count = 0usize;
            let mut weak_embeds = Vec::new();
            for seg in &surface.segments {
                if let ReadingSegment::Embed { embed, .. } = seg {
                    weak_embeds.push(embed.widget().downgrade());
                    let evs = embed.embedded_text_views();
                    embed_view_count += evs.len();
                    all_views.extend(evs);
                }
            }
            assert!(
                embed_view_count >= 1,
                "expected embedded note TextView inside EmbedCard, got {embed_view_count}"
            );

            // 1. 静态不变量断言：全部阅读分段（含 EmbedCard）TextTagTable 零 invisible(true) 且无 reading_list_indent_hidden
            let mut inspected_tags = 0usize;
            for (_, buf) in &all_views {
                let table = buf.tag_table();
                assert!(
                    table.lookup("reading_list_indent_hidden").is_none(),
                    "reading TextTagTable must not define reading_list_indent_hidden"
                );
                table.foreach(|tag| {
                    inspected_tags += 1;
                    let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                    assert!(
                        !tag.is_invisible(),
                        "reading tag '{name}' must never set invisible(true)"
                    );
                });
            }
            assert!(
                inspected_tags >= 20,
                "expected >= 20 inspected reading tags"
            );

            // 挂载至真实 GTK4 窗口以完成 Pango 布局与映射
            let win = gtk4::Window::builder()
                .default_width(500)
                .default_height(820)
                .child(&surface.root)
                .build();
            win.present();
            let ctx = glib::MainContext::default();
            for _ in 0..40 {
                while ctx.pending() {
                    ctx.iteration(false);
                }
                if all_views
                    .first()
                    .is_some_and(|(tv, _)| tv.is_mapped() && tv.width() >= 400)
                {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(12));
            }

            // 2. 坐标命中网格扫描断言：对全部阅读文本分段逐行（含底距边沿 y_top + line_h - 1、行尾右侧及末行下方 120px 空白区）
            let mut scanned_points = 0usize;
            for (tv, buf) in &all_views {
                let line_count = buf.line_count();
                let char_count = buf.char_count();
                let vw = tv.width().max(480);
                for line in 0..line_count {
                    let line_it = buf.iter_at_line(line).unwrap();
                    let (y_top, line_h) = tv.line_yrange(&line_it);
                    let y_samples = [
                        y_top,
                        y_top + (line_h / 2).max(1),
                        y_top + line_h.saturating_sub(1),
                    ];
                    for by in y_samples {
                        let mut bx = 0i32;
                        while bx <= vw + 40 {
                            if let Some(loc_it) = tv.iter_at_location(bx, by) {
                                assert!(loc_it.offset() >= 0 && loc_it.offset() <= char_count);
                            }
                            if let Some((pos_it, trailing)) = tv.iter_at_position(bx, by) {
                                assert!(pos_it.offset() >= 0 && pos_it.offset() <= char_count);
                                assert!(trailing >= 0);
                            }
                            scanned_points += 1;
                            bx += 16;
                        }
                    }
                }
                if line_count > 0 {
                    let last_it = buf.iter_at_line(line_count - 1).unwrap();
                    let (last_y, last_h) = tv.line_yrange(&last_it);
                    for extra_y in [0, 20, 120] {
                        let by = last_y + last_h + extra_y;
                        for bx in [0, 80, vw / 2, vw + 20] {
                            if let Some(loc_it) = tv.iter_at_location(bx, by) {
                                assert!(loc_it.offset() >= 0 && loc_it.offset() <= char_count);
                            }
                            if let Some((pos_it, trailing)) = tv.iter_at_position(bx, by) {
                                assert!(pos_it.offset() >= 0 && pos_it.offset() <= char_count);
                                assert!(trailing >= 0);
                            }
                            scanned_points += 1;
                        }
                    }
                }
            }
            assert!(
                scanned_points > 1000,
                "expected > 1000 hit-test grid points, got {scanned_points}"
            );
            eprintln!(
                "reading_surface_nested_lists_zero_invisible_and_hit_test_safety: inspected_tags={inspected_tags}, views={}, scanned_points={scanned_points}: 0 crash",
                all_views.len()
            );

            // 3. 偏移重映射精确性断言（主文本分段）
            let main_seg = surface
                .segments
                .iter()
                .find_map(|s| match s {
                    ReadingSegment::Text(t) => Some(t),
                    _ => None,
                })
                .expect("expected main reading TextSegment");
            let buf = &main_seg.buffer;
            let tv = &main_seg.view;
            // 注意：GtkTextBuffer::text 会跳过 ChildAnchor，只有 slice 与 iter_at_offset 保持精确 1:1 字符偏移对齐
            let full_slice = buf
                .slice(&buf.start_iter(), &buf.end_iter(), true)
                .to_string();

            // 3a. LinkSpan 精确覆盖链接文字本身（不含前导空白、无错位）
            let mut matched_link_texts: Vec<String> = Vec::new();
            for span in main_seg.link_spans.iter() {
                assert!(
                    span.char_start >= 0
                        && span.char_start < span.char_end
                        && span.char_end <= buf.char_count(),
                    "invalid LinkSpan range {}..{} (char_count={})",
                    span.char_start,
                    span.char_end,
                    buf.char_count()
                );
                let covered = buf
                    .text(
                        &buf.iter_at_offset(span.char_start),
                        &buf.iter_at_offset(span.char_end),
                        true,
                    )
                    .to_string();
                assert!(
                    !covered.starts_with(char::is_whitespace)
                        && !covered.ends_with(char::is_whitespace),
                    "LinkSpan must cover exact link text without leading/trailing whitespace: '{covered}'"
                );
                matched_link_texts.push(covered);
            }
            for expected_link in [
                "中文双链",
                "外部链接",
                "知识标签",
                "TargetNote",
                "示例链接",
                "有序双链",
                "引用双链",
                "提示链接",
                "提示标签",
            ] {
                assert!(
                    matched_link_texts.iter().any(|s| s == expected_link),
                    "expected exact LinkSpan for '{expected_link}', got {matched_link_texts:?}"
                );
            }

            // 3b. 行内公式 InlineAnchor 位于正确字符位且 Widget 已挂载
            let mut anchor_offsets: Vec<i32> = Vec::new();
            let mut scan_it = buf.start_iter();
            loop {
                if let Some(anchor) = scan_it.child_anchor() {
                    assert_eq!(
                        anchor.widgets().len(),
                        1,
                        "inline math anchor at offset {} must have 1 mounted widget",
                        scan_it.offset()
                    );
                    anchor_offsets.push(scan_it.offset());
                }
                if !scan_it.forward_char() {
                    break;
                }
            }
            assert!(
                anchor_offsets.len() >= 5,
                "expected >= 5 mounted inline math anchors inside nested lists, got {}",
                anchor_offsets.len()
            );
            // 核验二级嵌套列表内公式锚点紧邻预期上下文：“与行内公式 \u{fffc} 用于测试”
            let ctx_prefix = "与行内公式 ";
            let ctx_b = full_slice
                .find(ctx_prefix)
                .expect("missing nested list inline math context");
            let expected_anchor_off =
                full_slice[..ctx_b + ctx_prefix.len()].chars().count() as i32;
            assert!(
                anchor_offsets.contains(&expected_anchor_off),
                "nested list inline math anchor drifted: expected offset {expected_anchor_off}, got {anchor_offsets:?}"
            );

            // 3c. source_anchors 单调合法
            assert!(!main_seg.source_anchors.is_empty());
            for &(src, ch) in &main_seg.source_anchors {
                assert!(
                    ch >= 0 && ch <= buf.char_count(),
                    "source_anchor ({src}, {ch}) out of bounds (char_count={})",
                    buf.char_count()
                );
            }
            for w in main_seg.source_anchors.windows(2) {
                assert!(
                    w[0].0 <= w[1].0 && w[0].1 <= w[1].1,
                    "source_anchors not monotonic: {:?} -> {:?}",
                    w[0],
                    w[1]
                );
            }

            // 3d. 多级台阶缩进（x_l0 < x_l1 < x_l2）与折行悬挂对齐（<= 2px）无回归
            let char_of = |needle: &str| -> i32 {
                let b = full_slice
                    .find(needle)
                    .unwrap_or_else(|| panic!("missing {needle} in {full_slice}"));
                full_slice[..b].chars().count() as i32
            };
            let x_l0 = tv
                .iter_location(&buf.iter_at_offset(char_of("一级无序")))
                .x();
            let x_l1 = tv
                .iter_location(&buf.iter_at_offset(char_of("二级嵌套")))
                .x();
            let x_l2 = tv.iter_location(&buf.iter_at_offset(char_of("三级短"))).x();
            assert!(
                x_l0 < x_l1 && x_l1 < x_l2,
                "expected stepped list indentation x0({x_l0}) < x1({x_l1}) < x2({x_l2})"
            );
            let l0_it = buf.iter_at_offset(char_of("一级无序"));
            let l0_rect = tv.iter_location(&l0_it);
            let mut wrap_scan = l0_it;
            let mut wrapped_x = None;
            while !wrap_scan.ends_line() && wrap_scan.forward_char() {
                let r = tv.iter_location(&wrap_scan);
                if r.y() > l0_rect.y() + 4 {
                    wrapped_x = Some(r.x());
                    break;
                }
            }
            let line2_x = wrapped_x.expect("expected L0 long item to wrap onto line 2");
            assert!(
                (line2_x - l0_rect.x()).abs() <= 2,
                "reading hanging indent regression: line1_x={}, line2_x={line2_x}",
                l0_rect.x()
            );

            // 4. 销毁后零循环引用
            let weak_root = surface.root.downgrade();
            let weak_tv = tv.downgrade();
            win.set_child(None::<&gtk4::Widget>);
            win.close();
            drop(all_views);
            drop(surface);
            drop(win);
            for _ in 0..10 {
                while ctx.pending() {
                    ctx.iteration(false);
                }
            }
            assert!(
                weak_root.upgrade().is_none()
                    && weak_tv.upgrade().is_none()
                    && weak_embeds.iter().all(|w| w.upgrade().is_none()),
                "reading surface leaked after drop"
            );
        },
    );
}

#[test]
fn l17b_f27_strip_reading_list_indents_no_mask_bleed_after_short_run() {
    // 模拟 Callout 跨多行父 run（0..36）后紧跟仅覆盖第 0 行的短 MASK_CODEBLOCK(32) run，
    // 第 1–2 行的嵌套列表绝不得被第 0 行已结束的短 run 污染为 in_protected。
    let mut text = String::from("code header\n- parent item\n  - child item\n");
    let total_chars = text.chars().count() as i32;
    let line0_end = "code header\n".chars().count() as i32;
    let mut runs = vec![
        (0, total_chars, MASK_CALLOUT_BLOCK),
        (0, line0_end, 32u32), // 已在第 0 行结束的保护块短 run
    ];
    let mut anchors: Vec<usize> = Vec::new();
    let mut links: Vec<LinkSpan> = Vec::new();
    let mut src_anchors: Vec<(u64, i32)> = vec![(0, 0), (12, line0_end)];

    let metas = strip_reading_list_indents(
        &mut text,
        &mut runs,
        &mut anchors,
        |p| p,
        &mut links,
        &mut src_anchors,
    );
    assert_eq!(
        metas.len(),
        2,
        "后续列表行不应受前一行已结束的短 MASK_CODEBLOCK run 污染"
    );
    assert_eq!(metas[0].depth, 0);
    assert_eq!(metas[1].depth, 1);
    assert!(
        !text.contains("\n  - child item"),
        "子列表行前导两空格缩进应已被正常剥离: {text:?}"
    );
    eprintln!(
        "PASS [non-skipped]: l17b_f27_strip_reading_list_indents_no_mask_bleed_after_short_run"
    );
}

#[test]
fn l18_f41_embed_card_propagates_accent_hc_theme_and_list_relayout() {
    crate::editor::live_preview::tests::run_on_gtk_test_thread(
        "l18_f41_embed_card_propagates_accent_hc_theme_and_list_relayout",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(
                vault.join("Child.md"),
                concat!(
                    "# Child Note\n\n",
                    "Visit [[Host]] link.\n\n",
                    "- Top item\n",
                    "  - Nested item 1\n",
                    "    - Nested item 2\n",
                    "      - Nested item 3\n",
                ),
            )
            .unwrap();
            std::fs::write(vault.join("Host.md"), "# Host\n\n![[Child]]\n").unwrap();

            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let handle = core
                .open_vault(vault.to_string_lossy().into_owned())
                .unwrap();
            handle.update_search_index(vec!["Child.md".into(), "Host.md".into()], vec![]);
            let session = core
                .open_document(vault.to_string_lossy().into_owned(), "Host.md".into())
                .unwrap();
            let diagram_engine = DiagramEngine::new().unwrap();
            let math_service = Arc::new(MathRenderService::new());

            let req = PrepareReadingRequest {
                note_path: "Host.md".into(),
                vault_root: vault.to_string_lossy().into_owned(),
                session,
                core: Arc::clone(&core),
                handle: Some(Arc::clone(&handle)),
                diagram_engine: Arc::clone(&diagram_engine),
                math_service: Arc::clone(&math_service),
                content_width: 720.0,
                font_size: 15.0,
                dark: false,
                main_thread: std::thread::current().id(),
            };
            let prepared = std::thread::spawn(move || prepare_reading_note_bg(&req))
                .join()
                .unwrap()
                .unwrap();

            let env = ReadingEnv {
                note_path: "Host.md".into(),
                shared_note_path: Rc::new(RefCell::new("Host.md".into())),
                vault_root: vault.to_string_lossy().into_owned(),
                core,
                handle,
                diagram_engine,
                math_service,
                font_size: 15.0,
                content_width: 720.0,
                ancestors: vec!["Host.md".into()],
                parent_window: None,
                scrolled: None,
                callbacks: EmbedCallbacks {
                    on_open_note: Rc::new(|_, _| {}),
                    on_open_external: Rc::new(|_| {}),
                    on_open_tag: Rc::new(|_| {}),
                    on_export_diagram: Rc::new(|_, _| {}),
                    on_open_focus: Rc::new(|_, _| {}),
                },
                on_open_source: Rc::new(|_, _| {}),
                on_open_tag: Rc::new(|_| {}),
            };

            let surface = build_reading_surface(
                &prepared,
                &env,
                Rc::new(|_, _, _| {}),
                Rc::new(|_, _| {}),
            );
            let embed = surface
                .segments
                .iter()
                .find_map(|seg| match seg {
                    ReadingSegment::Embed { embed, .. } => Some(embed.clone()),
                    _ => None,
                })
                .expect("Host.md should render an EmbedCard for ![[Child]]");

            // 1. EmbedCard::apply_theme 完整透传 accent + high_contrast
            let custom_accent = gtk4::gdk::RGBA::new(0.85, 0.20, 0.45, 1.0);
            let hc_ctx = ThemeContext {
                is_dark: true,
                accent: custom_accent,
                high_contrast: true,
            };
            let expected_link =
                crate::platform::style::palette_for_theme_with(true, custom_accent, true).link;
            embed.apply_theme(hc_ctx);
            let embedded_bufs = embed.embedded_text_buffers();
            assert!(!embedded_bufs.is_empty());
            let link_tag = embedded_bufs[0]
                .tag_table()
                .lookup("link")
                .expect("embedded buffer must have link tag");
            let actual_link = link_tag.foreground_rgba().expect("link rgba");
            assert!(
                (actual_link.red() - expected_link.red()).abs() < 1e-3
                    && (actual_link.green() - expected_link.green()).abs() < 1e-3
                    && (actual_link.blue() - expected_link.blue()).abs() < 1e-3,
                "F41：EmbedCard::apply_theme 必须完整透传 accent/high_contrast，actual={actual_link:?}, expected={expected_link:?}"
            );

            // 2. EmbedCard::relayout_to_width 同步传播至嵌入文本分段列表缩进
            let max_left_margin = |buf: &gtk4::TextBuffer| -> i32 {
                let mut max_m = 0;
                for line in 0..buf.line_count() {
                    if let Some(it) = buf.iter_at_line(line) {
                        for tag in it.tags() {
                            max_m = max_m.max(tag.left_margin());
                        }
                    }
                }
                max_m
            };
            let wide_margin = max_left_margin(&embedded_bufs[0]);
            embed.relayout_to_width(200.0);
            let narrow_margin = max_left_margin(&embedded_bufs[0]);
            assert!(
                wide_margin > 0 && narrow_margin < wide_margin,
                "F41：EmbedCard::relayout_to_width 必须收缩嵌套列表缩进：wide={wide_margin}, narrow={narrow_margin}"
            );
            eprintln!(
                "PASS [non-skipped]: l18_f41_embed_card_propagates_accent_hc_theme_and_list_relayout (wide={wide_margin}px -> narrow={narrow_margin}px)"
            );
        },
    );
}
