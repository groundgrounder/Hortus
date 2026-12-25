// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::core::{Utf16Mapper, task_checkbox_char_toggle_at};
use crate::editor::{FindBar, LinkCompletion};
use crate::platform::HortusEditHost;
pub(crate) use crate::platform::style::run_on_gtk_test_thread;
use crate::platform::style::{
    apply_source_styles_diff_timed, create_edit_tag_table, create_tag_table_for_mode,
};
use std::time::{Duration, Instant};

/// 使用真实 Rust 内核 `DocumentSession::source_styles` 计算整篇文档的字符级 runs。
fn kernel_runs_for_markdown(filename: &str, content: &str) -> Vec<(usize, usize, u32)> {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    std::fs::write(vault.join("TargetNote.md"), "# TargetNote\n").unwrap();
    std::fs::write(vault.join(filename), content).unwrap();

    let core = hortus_ffi::WorkspaceCore::in_directories(
        tmp.path().join("cfg").to_string_lossy().into_owned(),
        tmp.path().join("cache").to_string_lossy().into_owned(),
    )
    .unwrap();
    let root = vault.to_string_lossy().into_owned();
    let _handle = core.open_vault(root.clone()).unwrap();
    let session = core.open_document(root, filename.to_string()).unwrap();
    let styles = session.source_styles(u64::MAX, true).unwrap();

    let table = create_edit_tag_table();
    let buffer = gtk4::TextBuffer::new(Some(&table));
    buffer.set_text(content);
    let mapper = Utf16Mapper::new(content);
    let mut applied = Vec::new();
    let _ = apply_source_styles_diff_timed(&buffer, &mapper, &styles.packed_runs, &mut applied);
    applied
}

fn setup_live_preview_harness(
    text: &str,
    runs: &[(usize, usize, u32)],
    enabled: bool,
) -> (
    gtk4::TextBuffer,
    gtk4::TextView,
    gtk4::ScrolledWindow,
    gtk4::DrawingArea,
    LivePreviewController,
) {
    let table = create_edit_tag_table();
    let buffer = gtk4::TextBuffer::new(Some(&table));
    buffer.set_enable_undo(true);
    buffer.set_text(text);
    let view = gtk4::TextView::with_buffer(&buffer);
    view.set_editable(true);
    let scrolled = gtk4::ScrolledWindow::builder().child(&view).build();
    let area = gtk4::DrawingArea::new();
    area.set_can_target(false);
    area.set_focusable(false);
    let ctrl = LivePreviewController::new();
    ctrl.bind(&view, &buffer, &area, &scrolled);
    ctrl.set_runs(runs);
    ctrl.set_enabled(enabled);
    (buffer, view, scrolled, area, ctrl)
}

fn line_visible_and_masked_text(
    buffer: &gtk4::TextBuffer,
    line_idx: i32,
) -> (String, String, String) {
    let start = buffer.iter_at_line(line_idx).unwrap();
    let mut end = start;
    if !end.ends_line() {
        let _ = end.forward_to_line_end();
    }
    let raw = buffer.text(&start, &end, true).to_string();
    let visible = buffer.text(&start, &end, false).to_string();
    let masked_tag = buffer.tag_table().lookup("live_masked").unwrap();
    let mut masked_chars = String::new();
    let mut it = start;
    while it.offset() < end.offset() {
        if it.has_tag(&masked_tag) {
            masked_chars.push(it.char());
        }
        if !it.forward_char() {
            break;
        }
    }
    (raw, visible, masked_chars)
}

#[test]
fn live_preview_01_whitelist_hiding_and_preserved_constructs() {
    run_on_gtk_test_thread(
        "live_preview_01_whitelist_hiding_and_preserved_constructs",
        || {
            let doc = concat!(
                "---\n",
                "title: Frontmatter\n",
                "---\n",
                "# 主标题 ##\n",
                "## 二级标题\n",
                "正文 **粗体** __粗体二__ *斜体* _斜体二_ ~~删除~~ `code` ``code `in` `` ==高亮== 结束\n",
                "普通链接 [Hortus 官网](https://hortus.example/docs) 与双链 [[TargetNote]] 及 [[TargetNote|自定义别名]]\n",
                "> 普通引用内容\n",
                "\n",
                "> [!tip] 实用提示\n",
                "\n",
                "> [!warning]\n",
                "---\n",
                "- 无序项一\n",
                "  * 嵌套无序项\n",
                "+ 加号无序项\n",
                "- [ ] 待办任务\n",
                "* [x] 已完成任务\n",
                "+ [X] 大写勾选\n",
                "1. 有序列表项一\n",
                "2) 有序列表项二\n",
                "```rust\n",
                "let x = **not_bold**;\n",
                "```\n",
                "%% 块内注释 %% 与 <!-- HTML 注释 -->\n",
                "图片 ![配图说明](assets/demo.png) 与嵌入 ![[TargetNote]]\n",
                "末尾活动行\n",
            );

            let runs = kernel_runs_for_markdown("sample.md", doc);
            let (buffer, _view, _scrolled, _area, ctrl) =
                setup_live_preview_harness(doc, &runs, true);
            // 将光标置于最后一行（“末尾活动行”），其余所有行均处于非活动折叠态
            let last_line = buffer.line_count() - 2;
            let cur = buffer.iter_at_line(last_line).unwrap();
            buffer.place_cursor(&cur);
            assert_eq!(
                ctrl.active_lines(),
                Some((last_line as usize, last_line as usize))
            );

            // Frontmatter（行 0..=2）必须完整可见
            for line in 0..=2 {
                let (raw, vis, masked) = line_visible_and_masked_text(&buffer, line);
                assert_eq!(
                    vis, raw,
                    "frontmatter line {line} must remain fully visible"
                );
                assert!(
                    masked.is_empty(),
                    "frontmatter line {line} must not be masked"
                );
            }

            // H1 带闭合 ##（行 3）与 H2（行 4）：隐藏 `# ` 与 ` ##`
            let (_, vis_h1, masked_h1) = line_visible_and_masked_text(&buffer, 3);
            assert_eq!(vis_h1, "主标题");
            assert!(masked_h1.is_empty());
            let (_, vis_h2, _) = line_visible_and_masked_text(&buffer, 4);
            assert_eq!(vis_h2, "二级标题");

            // 行内格式（行 5）：隐藏 ** / __ / * / _ / ~~ / ` / `` / ==
            let (_, vis_inline, _) = line_visible_and_masked_text(&buffer, 5);
            assert_eq!(
                vis_inline,
                "正文 粗体 粗体二 斜体 斜体二 删除 code code `in`  高亮 结束"
            );

            // 普通链接与双链/别名双链（行 6）：隐藏 [ / ](url) / [[ / ]] / TargetNote|
            let (_, vis_links, _) = line_visible_and_masked_text(&buffer, 6);
            assert_eq!(
                vis_links,
                "普通链接 Hortus 官网 与双链 TargetNote 及 自定义别名"
            );

            // 引用（行 7）与 Callout（行 9 有标题、行 11 无标题保留类型词）
            let (_, vis_quote, _) = line_visible_and_masked_text(&buffer, 7);
            assert_eq!(vis_quote, "普通引用内容");
            let (_, vis_callout_title, _) = line_visible_and_masked_text(&buffer, 9);
            assert_eq!(vis_callout_title, "实用提示");
            let (_, vis_callout_empty, _) = line_visible_and_masked_text(&buffer, 11);
            assert_eq!(vis_callout_empty, "warning");

            // 水平分隔线（行 12）：使用 live_masked 占位，绝不用 live_hidden 坍缩行高
            let (raw_hr, vis_hr, masked_hr) = line_visible_and_masked_text(&buffer, 12);
            assert_eq!(
                vis_hr, raw_hr,
                "horizontal rule must use live_masked, not live_hidden"
            );
            assert_eq!(masked_hr, "---");

            // 无序列表（行 13, 14, 15）：隐藏嵌套前导空白（交由 live_list_* 块级台阶对齐），仅遮罩单个 - / * / +
            for (line, expected_sym) in [(13, "-"), (14, "*"), (15, "+")] {
                let (raw, vis, masked) = line_visible_and_masked_text(&buffer, line);
                assert_eq!(
                    vis,
                    raw.trim_start(),
                    "unordered list line {line} keeps marker/text visible via live_masked while delegating indent to live_list_*"
                );
                assert_eq!(masked, expected_sym);
            }

            // 任务列表（行 16, 17, 18）：隐藏 `- ` / `* ` / `+ `，遮罩 `[ ]` / `[x]` / `[X]`
            let (_, vis_t1, masked_t1) = line_visible_and_masked_text(&buffer, 16);
            assert_eq!(vis_t1, "[ ] 待办任务");
            assert_eq!(masked_t1, "[ ]");
            let (_, vis_t2, masked_t2) = line_visible_and_masked_text(&buffer, 17);
            assert_eq!(vis_t2, "[x] 已完成任务");
            assert_eq!(masked_t2, "[x]");
            let (_, vis_t3, masked_t3) = line_visible_and_masked_text(&buffer, 18);
            assert_eq!(vis_t3, "[X] 大写勾选");
            assert_eq!(masked_t3, "[X]");

            // 明确保留可见项：有序列表（行 19, 20）、围栏代码块（行 21..=23）、注释（行 24）、图片与嵌入（行 25）
            for line in 19..=25 {
                let (raw, vis, masked) = line_visible_and_masked_text(&buffer, line);
                assert_eq!(
                    vis, raw,
                    "preserved line {line} ({raw}) must remain 100% visible"
                );
                assert!(
                    masked.is_empty(),
                    "preserved line {line} ({raw}) must not be masked (got {masked:?})"
                );
            }

            // 独立 .mmd 文件豁免：set_enabled(false) 后全篇零 live_hidden / live_masked
            ctrl.set_enabled(false);
            assert!(!ctrl.is_enabled());
            assert_eq!(
                buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
                doc
            );
            ctrl.teardown();
        },
    );
}

#[test]
fn live_preview_02_one_mib_line_switch_is_o1_and_fast() {
    run_on_gtk_test_thread("live_preview_02_one_mib_line_switch_is_o1_and_fast", || {
        let unit = "## 小节标题\n正文 **粗体** 与 [文档](https://example.org/long) 及 [[Target|别名]]\n- 无序项\n- [ ] 待办\n---\n\n";
        let mut doc = String::with_capacity(1024 * 1024 + unit.len());
        while doc.len() < 1024 * 1024 {
            doc.push_str(unit);
        }
        // 构造每行真实的掩码 runs（避免 1 MiB 额外临时盘 I/O，直接用内核等价模式验证切行 O(1)）
        let mut runs = Vec::new();
        let mut ch_off = 0usize;
        for line in doc.split_inclusive('\n') {
            let len = line.chars().count();
            if line.starts_with("## ") {
                runs.push((ch_off, ch_off + 3, (2u32 << 24) | MASK_MARKER));
                runs.push((ch_off + 3, ch_off + len.saturating_sub(1), 2u32 << 24));
            } else if line.starts_with("- [ ] ") {
                runs.push((ch_off, ch_off + 5, MASK_MARKER));
            } else if line.starts_with("- ") {
                runs.push((ch_off, ch_off + 2, MASK_MARKER));
            } else if line.starts_with("---") {
                runs.push((ch_off, ch_off + 3, MASK_RULE | MASK_MARKER));
            }
            ch_off += len;
        }

        let (buffer, _view, _scrolled, _area, ctrl) = setup_live_preview_harness(&doc, &runs, true);
        let total_lines = buffer.line_count() as usize;
        assert!(total_lines > 8_000, "1 MiB doc should have >8000 lines");

        let targets = [0, 4000, 12, 7500, 7501, 2, 6000, 100, 5000, 1];
        let started = Instant::now();
        let mut switches = 0usize;
        for _ in 0..5 {
            for &line in &targets {
                let target = line.min(total_lines - 1) as i32;
                let it = buffer.iter_at_line(target).unwrap();
                buffer.place_cursor(&it);
                switches += 1;
            }
        }
        let elapsed = started.elapsed();
        let avg_us = elapsed.as_micros() as u64 / switches as u64;
        eprintln!(
            "1 MiB live-preview line switches: count={switches} total={}us avg={avg_us}us",
            elapsed.as_micros()
        );
        assert!(
            avg_us < 2_500,
            "O(1) line switch avg {avg_us}us exceeded 2.5ms budget"
        );
        // 核验最后停留在第 1 行：第 0 行（## 小节标题）已折叠，第 1 行展开
        let (_, vis_line0, _) = line_visible_and_masked_text(&buffer, 0);
        assert_eq!(vis_line0, "小节标题");
        let (raw_line1, vis_line1, _) = line_visible_and_masked_text(&buffer, 1);
        assert_eq!(vis_line1, raw_line1);
        ctrl.teardown();
    });
}

#[test]
fn live_preview_03_multiline_selection_and_ctrl_a_copy_raw_markdown() {
    run_on_gtk_test_thread(
        "live_preview_03_multiline_selection_and_ctrl_a_copy_raw_markdown",
        || {
            let mut doc = String::from(
                "# 标题\n**粗体** 与 [链接](https://hortus.example)\n- [ ] 任务\n[[TargetNote|别名]]\n",
            );
            for i in 0..90 {
                doc.push_str(&format!("- 列表项 **{i}**\n"));
            }
            let runs = kernel_runs_for_markdown("sel.md", &doc);
            let (buffer, _view, _scrolled, _area, ctrl) =
                setup_live_preview_harness(&doc, &runs, true);

            // 1. 选区末尾恰好落在下一行第 0 列：绝不误展开下一行
            let s0 = buffer.iter_at_line(0).unwrap();
            let e1_col0 = buffer.iter_at_line(1).unwrap();
            buffer.select_range(&s0, &e1_col0);
            assert_eq!(ctrl.active_lines(), Some((0, 0)));
            let (_, vis_l1, _) = line_visible_and_masked_text(&buffer, 1);
            assert_eq!(
                vis_l1, "粗体 与 链接",
                "line 1 must remain folded when selection ends at col 0"
            );

            // 2. 跨行选区（行 1..=3）：所选范围内所有隐藏标记展开，可见文本 100% 等于原始 Markdown
            let s1 = buffer.iter_at_line(1).unwrap();
            let mut e3 = buffer.iter_at_line(3).unwrap();
            let _ = e3.forward_to_line_end();
            buffer.select_range(&s1, &e3);
            assert_eq!(ctrl.active_lines(), Some((1, 3)));
            assert_eq!(
                buffer.text(&s1, &e3, false),
                buffer.text(&s1, &e3, true),
                "multiline selection visible text must equal raw Markdown source"
            );

            // 3. Ctrl+A 全选（>64 行走单次区间 remove_tag 快路径）：全篇零隐藏，复制得 100% 源码
            let all_s = buffer.start_iter();
            let all_e = buffer.end_iter();
            buffer.select_range(&all_s, &all_e);
            assert_eq!(
                buffer.text(&all_s, &all_e, false),
                doc,
                "Ctrl+A selection must expose 100% raw Markdown source"
            );

            // 4. 收缩选区回第 0 行：非活动行重新折叠
            buffer.place_cursor(&all_s);
            let (_, vis_l3, _) = line_visible_and_masked_text(&buffer, 3);
            assert_eq!(vis_l3, "别名");
            ctrl.teardown();
        },
    );
}

#[test]
fn live_preview_04_line_switch_and_restyle_preserve_native_undo_stack() {
    run_on_gtk_test_thread(
        "live_preview_04_line_switch_and_restyle_preserve_native_undo_stack",
        || {
            let initial = "# Title\n\n**Bold** paragraph\n";
            let runs = kernel_runs_for_markdown("undo.md", initial);
            let (buffer, _view, _scrolled, _area, ctrl) =
                setup_live_preview_harness(initial, &runs, true);
            // 重置初始撤销基线
            buffer.set_enable_undo(false);
            buffer.set_enable_undo(true);

            // 在第 2 行执行用户编辑
            let mut end = buffer.end_iter();
            buffer.place_cursor(&end);
            buffer.begin_user_action();
            buffer.insert(&mut end, "Added **text**\n");
            buffer.end_user_action();
            assert!(buffer.can_undo());

            // 移走光标（触发折叠）→ 刷新 runs → 移回光标（触发展开）
            buffer.place_cursor(&buffer.start_iter());
            let updated = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .to_string();
            let updated_runs = kernel_runs_for_markdown("undo.md", &updated);
            ctrl.set_runs(&updated_runs);
            buffer.place_cursor(&buffer.end_iter());

            assert!(
                buffer.can_undo(),
                "live preview fold/unfold/restyle must never clear GTK undo stack"
            );
            buffer.undo();
            assert_eq!(
                buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                initial
            );
            assert!(buffer.can_redo());
            buffer.redo();
            assert_eq!(
                buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                updated
            );
            ctrl.teardown();
        },
    );
}

#[test]
fn live_preview_05_findbar_reveals_hidden_url_and_replaces_precisely() {
    run_on_gtk_test_thread(
        "live_preview_05_findbar_reveals_hidden_url_and_replaces_precisely",
        || {
            let doc = concat!(
                "光标停在首行\n",
                "参考 [开发文档](https://secret-host.example/guide) 详情\n",
                "另一处 **secret-host** 标记\n",
            );
            let runs = kernel_runs_for_markdown("find.md", doc);
            let (buffer, view, _scrolled, _area, ctrl) =
                setup_live_preview_harness(doc, &runs, true);
            buffer.place_cursor(&buffer.start_iter());

            // 确认第 1 行初始处于折叠态（URL 被隐藏）
            let (_, vis_before, _) = line_visible_and_masked_text(&buffer, 1);
            assert_eq!(vis_before, "参考 开发文档 详情");

            let find = FindBar::new();
            find.set_on_reveal_match(ctrl.reveal_match_callback());
            find.bind(&view, &buffer, true);
            find.open(true);
            find.set_query("secret-host");

            // 查找命中隐藏 URL 后，第 1 行自动展开使 find_current 清晰可见
            let (raw_l1, vis_after_find, _) = line_visible_and_masked_text(&buffer, 1);
            assert_eq!(
                vis_after_find, raw_l1,
                "FindBar match inside hidden URL must automatically expand line 1"
            );
            let cur_tag = buffer.tag_table().lookup("find_current").unwrap();
            let url_off = doc.find("secret-host").unwrap();
            let url_char = doc[..url_off].chars().count() as i32;
            assert!(
                buffer.iter_at_offset(url_char).has_tag(&cur_tag),
                "find_current must land on exact hidden URL char offset"
            );

            // 跳转到下一个命中（行 2）：行 2 展开且行 1 自动恢复折叠，再跳回行 1
            find.next();
            let (raw_l2, vis_l2, _) = line_visible_and_masked_text(&buffer, 2);
            assert_eq!(vis_l2, raw_l2, "next() match on line 2 must expand line 2");
            let (_, vis_l1_refolded, _) = line_visible_and_masked_text(&buffer, 1);
            assert_eq!(vis_l1_refolded, "参考 开发文档 详情");
            find.next(); // 回到第 1 个命中

            // 单次替换精准修改隐藏 URL，不偏位
            find.set_replacement("public-host");
            find.replace_current();
            let after_one = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .to_string();
            assert!(after_one.contains("[开发文档](https://public-host.example/guide)"));
            assert!(after_one.contains("**secret-host**"));

            // 全部替换精准替换剩余命中
            find.replace_all();
            let after_all = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .to_string();
            assert!(!after_all.contains("secret-host"));
            assert_eq!(after_all.matches("public-host").count(), 2);

            // 关闭查找条后重新同步 runs，非活动行恢复折叠
            let new_runs = kernel_runs_for_markdown("find.md", &after_all);
            ctrl.set_runs(&new_runs);
            find.close();
            let (_, vis_after_close, _) = line_visible_and_masked_text(&buffer, 1);
            assert_eq!(vis_after_close, "参考 开发文档 详情");

            find.teardown();
            ctrl.teardown();
        },
    );
}

#[test]
fn live_preview_06_link_completion_offsets_stay_exact_after_hidden_markers() {
    run_on_gtk_test_thread(
        "live_preview_06_link_completion_offsets_stay_exact_after_hidden_markers",
        || {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("TargetNote.md"), "# TargetNote\n").unwrap();

            let core = hortus_ffi::WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let handle = core
                .open_vault(vault.to_string_lossy().into_owned())
                .unwrap();
            handle.update_search_index(vec!["TargetNote.md".into()], vec![]);

            let initial = concat!(
                "# 标题\n",
                "前文 **加粗** [链接](https://very-long-hidden-url.example/a/b/c) [[TargetNote|别名]]\n",
                "见 [[Tar",
            );
            let runs = kernel_runs_for_markdown("comp.md", initial);

            let win = gtk4::Window::builder()
                .default_width(520)
                .default_height(260)
                .build();
            let overlay = gtk4::Overlay::new();
            let table = create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_text(initial);
            let view = gtk4::TextView::with_buffer(&buffer);
            view.set_editable(true);
            let scrolled = gtk4::ScrolledWindow::builder().child(&view).build();
            let area = gtk4::DrawingArea::new();
            area.set_can_target(false);
            area.set_focusable(false);
            overlay.set_child(Some(&scrolled));
            overlay.add_overlay(&area);
            win.set_child(Some(&overlay));
            win.present();
            view.grab_focus();

            let ctx = glib::MainContext::default();
            let ready = Instant::now() + Duration::from_secs(2);
            while Instant::now() < ready {
                if view.is_mapped() && view.has_focus() {
                    break;
                }
                ctx.iteration(false);
                std::thread::sleep(Duration::from_millis(10));
            }

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &area, &scrolled);
            let end = buffer.end_iter();
            buffer.place_cursor(&end);
            ctrl.set_runs(&runs);
            ctrl.set_enabled(true);

            // 验证前文确实存在 live_hidden 隐藏字符（可见文本严格短于原始源码）
            let visible_len = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), false)
                .chars()
                .count();
            let raw_len = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .chars()
                .count();
            assert!(
                visible_len < raw_len,
                "preceding lines must have hidden markers (vis={visible_len}, raw={raw_len})"
            );

            let completion = LinkCompletion::new();
            completion.set_handle(handle);
            completion.bind(&view, &buffer, &overlay);
            // 追加一个字符 `g` 触发真实 `buffer::changed` 补全流
            let mut end = buffer.end_iter();
            buffer.insert(&mut end, "g");

            let wait_items = Instant::now() + Duration::from_secs(2);
            while Instant::now() < wait_items {
                if completion.item_count() > 0 {
                    break;
                }
                ctx.iteration(false);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(completion.item_count() > 0, "completion items should load");
            completion.accept_selected();

            let result = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .to_string();
            assert!(
                result.ends_with("\n见 [[TargetNote]]"),
                "completion after hidden markers drifted: {result:?}"
            );
            assert!(result.starts_with(
                "# 标题\n前文 **加粗** [链接](https://very-long-hidden-url.example/a/b/c)"
            ));

            completion.teardown();
            ctrl.teardown();
            win.close();
            while ctx.pending() {
                ctx.iteration(false);
            }
        },
    );
}

#[test]
fn live_preview_07_preedit_active_keeps_cursor_line_expanded() {
    run_on_gtk_test_thread(
        "live_preview_07_preedit_active_keeps_cursor_line_expanded",
        || {
            let doc = "# 标题\n**粗体行**\n第三行\n";
            let runs = kernel_runs_for_markdown("ime.md", doc);
            let (buffer, _view, _scrolled, _area, ctrl) =
                setup_live_preview_harness(doc, &runs, true);

            let line1 = buffer.iter_at_line(1).unwrap();
            buffer.place_cursor(&line1);
            let (raw_l1, vis_l1, _) = line_visible_and_masked_text(&buffer, 1);
            assert_eq!(vis_l1, raw_l1);

            // fcitx5 preedit 激活期间，不误折叠当前行
            ctrl.set_preedit_active(true);
            let line2 = buffer.iter_at_line(2).unwrap();
            buffer.place_cursor(&line2);
            let (_, vis_l1_during_preedit, _) = line_visible_and_masked_text(&buffer, 1);
            assert_eq!(
                vis_l1_during_preedit, raw_l1,
                "active line must not fold while preedit_active == true"
            );

            // preedit 结束后经主循环空闲同步恢复正常按行折叠（对齐 F-IME1 异步防重入）
            ctrl.set_preedit_active(false);
            let ctx = glib::MainContext::default();
            while ctx.pending() {
                ctx.iteration(false);
            }
            let (_, vis_l1_after, _) = line_visible_and_masked_text(&buffer, 1);
            assert_eq!(vis_l1_after, "粗体行");
            ctrl.teardown();
        },
    );
}

#[test]
fn live_preview_08_inactive_task_checkbox_click_toggles_directly() {
    run_on_gtk_test_thread(
        "live_preview_08_inactive_task_checkbox_click_toggles_directly",
        || {
            let doc = "# 清单\n- [ ] 待办甲\n* [x] 已办乙\n+ [ ] 待办丙\n";
            let runs = kernel_runs_for_markdown("tasks.md", doc);

            let win = gtk4::Window::builder()
                .default_width(520)
                .default_height(260)
                .build();
            let overlay = gtk4::Overlay::new();
            let table = create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_text(doc);
            let view = gtk4::TextView::with_buffer(&buffer);
            view.set_editable(true);
            let scrolled = gtk4::ScrolledWindow::builder().child(&view).build();
            let area = gtk4::DrawingArea::new();
            area.set_can_target(false);
            area.set_focusable(false);
            overlay.set_child(Some(&scrolled));
            overlay.add_overlay(&area);
            win.set_child(Some(&overlay));
            win.present();

            let ctx = glib::MainContext::default();
            let ready = Instant::now() + Duration::from_secs(2);
            while Instant::now() < ready {
                if view.is_mapped() && view.height() > 50 {
                    break;
                }
                ctx.iteration(false);
                std::thread::sleep(Duration::from_millis(10));
            }

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &area, &scrolled);
            buffer.place_cursor(&buffer.start_iter()); // 光标停在第 0 行，任务行 1..=3 均为非活动行
            ctrl.set_runs(&runs);
            ctrl.set_enabled(true);
            while ctx.pending() {
                ctx.iteration(false);
            }

            // 计算非活动第 1 行渲染复选框 `[ ]` 的控件坐标并执行命中检测（GTK4 按行首可见缩进偏移定位）
            let line1_start = buffer.iter_at_line(1).unwrap().offset() as usize;
            let box_iter = buffer.iter_at_offset(line1_start as i32);
            let box_rect = view.iter_location(&box_iter);
            let (wx, wy) = view.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                box_rect.x() + 4,
                box_rect.y() + box_rect.height() / 2,
            );
            let hit = ctrl.hit_test_task_checkbox(f64::from(wx), f64::from(wy));
            assert_eq!(
                hit,
                Some(line1_start + 2),
                "must hit rendered checkbox on inactive line 1"
            );

            // 模拟一键点击切换（不移动光标、不展开第 1 行源码）
            let raw_now = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .to_string();
            let (s_ch, e_ch, rep) = task_checkbox_char_toggle_at(&raw_now, hit.unwrap()).unwrap();
            let mut s_it = buffer.iter_at_offset(s_ch as i32);
            let mut e_it = buffer.iter_at_offset(e_ch as i32);
            buffer.begin_user_action();
            buffer.delete(&mut s_it, &mut e_it);
            buffer.insert(&mut s_it, rep);
            buffer.end_user_action();

            let after_toggle = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .to_string();
            assert!(after_toggle.contains("\n- [x] 待办甲\n"));
            assert_eq!(
                ctrl.active_lines(),
                Some((0, 0)),
                "clicking inactive checkbox must not move cursor away from line 0"
            );
            let (_, vis_l1, masked_l1) = line_visible_and_masked_text(&buffer, 1);
            assert_eq!(vis_l1, "[x] 待办甲");
            assert_eq!(masked_l1, "[x]");

            // 活动行复选框同样可点击命中并切回 `[ ]`
            let line1_it = buffer.iter_at_line(1).unwrap();
            buffer.place_cursor(&line1_it);
            while ctx.pending() {
                ctx.iteration(false);
            }
            let active_box_rect =
                view.iter_location(&buffer.iter_at_offset((line1_start + 2) as i32));
            let (ax, ay) = view.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                active_box_rect.x() + 4,
                active_box_rect.y() + active_box_rect.height() / 2,
            );
            let hit_active = ctrl.hit_test_task_checkbox(f64::from(ax), f64::from(ay));
            assert_eq!(hit_active, Some(line1_start + 2));

            ctrl.teardown();
            win.close();
            while ctx.pending() {
                ctx.iteration(false);
            }
        },
    );
}

#[test]
fn live_preview_09_edit_tag_table_has_zero_margins_and_valid_priorities() {
    run_on_gtk_test_thread(
        "live_preview_09_edit_tag_table_has_zero_margins_and_valid_priorities",
        || {
            for is_dark in [false, true] {
                let table = create_tag_table_for_mode(is_dark, false);
                let mut checked = 0usize;
                table.foreach(|tag| {
                    checked += 1;
                    let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                    if tag.property::<bool>("left-margin-set")
                        || tag.property::<bool>("right-margin-set")
                    {
                        assert!(
                            tag.is_accumulative_margin(),
                            "F03 violation: edit tag '{name}' set non-accumulative left/right margin"
                        );
                    }
                    if matches!(
                        name.as_str(),
                        "h1" | "h2"
                            | "h3"
                            | "h4"
                            | "h5"
                            | "h6"
                            | "codeblock"
                            | "first_line_no_top_pad"
                            | "live_hidden"
                            | "live_masked"
                            | "live_bullet_spacing"
                            | "live_task_unchecked_spacing"
                            | "live_task_checked_spacing"
                    ) {
                        assert!(
                            !tag.property::<bool>("left-margin-set")
                                && !tag.property::<bool>("right-margin-set"),
                            "F03 violation: edit tag '{name}' must keep zero margins"
                        );
                    }
                });
                assert!(checked >= 20);

                let live_hidden = table.lookup("live_hidden").expect("live_hidden missing");
                let live_masked = table.lookup("live_masked").expect("live_masked missing");
                let find_match = table.lookup("find_match").expect("find_match missing");
                let find_current = table.lookup("find_current").expect("find_current missing");
                let marker = table.lookup("marker").expect("marker missing");
                let link = table.lookup("link").expect("link missing");

                assert!(live_hidden.is_invisible());
                assert!(live_hidden.priority() < find_match.priority());
                assert!(live_masked.priority() < find_match.priority());
                assert!(find_match.priority() < find_current.priority());
                assert!(live_masked.priority() > marker.priority());
                assert!(live_masked.priority() > link.priority());
            }
        },
    );
}

#[test]
fn live_preview_10_controller_and_overlay_drop_without_reference_cycle() {
    run_on_gtk_test_thread(
        "live_preview_10_controller_and_overlay_drop_without_reference_cycle",
        || {
            let table = create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_text("# Title\n- [ ] Item\n");
            let view = gtk4::TextView::with_buffer(&buffer);
            let scrolled = gtk4::ScrolledWindow::builder().child(&view).build();
            let host = HortusEditHost::new();
            host.set_child(Some(&scrolled));
            host.set_edit_view(Some(&view));
            let overlay = gtk4::Overlay::new();
            overlay.set_child(Some(&host));
            let area = gtk4::DrawingArea::new();
            area.set_can_target(false);
            area.set_focusable(false);
            overlay.add_overlay(&area);

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &area, &scrolled);
            let find = FindBar::new();
            find.set_on_reveal_match(ctrl.reveal_match_callback());
            find.bind(&view, &buffer, true);

            let weak = Rc::downgrade(&ctrl.inner);
            assert_eq!(ctrl.weak_strong_count(), 1);
            assert_eq!(weak.strong_count(), 1);

            find.teardown();
            ctrl.teardown();
            host.clear_timers();
            drop(find);
            drop(ctrl);
            assert_eq!(
                weak.strong_count(),
                0,
                "LivePreviewController leaked via signal/overlay reference cycle"
            );
        },
    );
}

#[test]
fn live_preview_11_list_hanging_indent_active_inactive_tabs_and_f03_zero_margins() {
    run_on_gtk_test_thread(
        "live_preview_11_list_hanging_indent_active_inactive_tabs_and_f03_zero_margins",
        || {
            crate::platform::style::install_css();
            crate::platform::style::update_editor_font_size_css(15.0);

            let text = concat!(
                "# 标题\n",
                "- 一级无序列表超长折行验证内容：用来测试编辑态非活动行与活动行在超长内容自动折行后第二行像素级左对齐首行正文起点。\n",
                "\t- Tab 缩进二级列表超长折行验证内容：验证紧凑 TabArray 制表位下折行第二行与首行正文起点精确对齐。\n",
                "12. 有序列表超长折行验证内容：确保两位数字前缀在编辑态自动折行之后第二行与首行正文起点像素级左对齐。\n",
                "- [ ] 任务列表超长折行验证内容：确保任务复选框在非活动态与活动态之间切换时第二行都能像素级对齐首行正文起点。\n",
                "末尾普通段落。\n"
            );

            let table = create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_enable_undo(true);
            buffer.set_text(text);
            buffer.set_enable_undo(false);
            buffer.set_enable_undo(true);

            // 先制造一条用户可撤销编辑，验证悬挂缩进与切行绝不清空原生撤销栈
            buffer.begin_user_action();
            let mut end_it = buffer.end_iter();
            buffer.insert(&mut end_it, "\n");
            buffer.end_user_action();
            assert!(buffer.can_undo());

            let full_now = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .to_string();
            let runs = kernel_runs_for_markdown("HangTest.md", &full_now);

            let view = gtk4::TextView::builder()
                .buffer(&buffer)
                .wrap_mode(gtk4::WrapMode::WordChar)
                .left_margin(24)
                .right_margin(24)
                .build();
            view.add_css_class("hortus-note-view");
            let scrolled = gtk4::ScrolledWindow::builder()
                .hexpand(true)
                .vexpand(true)
                .child(&view)
                .build();
            let overlay = gtk4::Overlay::new();
            overlay.set_child(Some(&scrolled));
            let area = gtk4::DrawingArea::new();
            area.set_can_target(false);
            area.set_focusable(false);
            overlay.add_overlay(&area);

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &area, &scrolled);
            ctrl.refresh_typography(15.0);
            ctrl.set_runs(&runs);
            ctrl.set_enabled(true);

            // 校验紧凑制表位 >= 12 级
            let tabs = view.tabs().expect("edit_view must configure TabArray");
            assert!(tabs.size() >= 12);

            let win = gtk4::Window::builder()
                .default_width(500)
                .default_height(640)
                .child(&overlay)
                .build();
            win.present();
            let ctx = glib::MainContext::default();
            let pump = |rounds: usize| {
                for _ in 0..rounds {
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
            };
            pump(25);

            let assert_wrapped_aligned = |needle: &str, mode_label: &str| {
                let b = full_now.find(needle).unwrap();
                let content_off = full_now[..b].chars().count() as i32;
                let content_it = buffer.iter_at_offset(content_off);
                // 使用 cursor_locations 免疫 GTK4 4.22 行首 invisible(true) 字符导致的 iter_location 横向漂移
                let (content_rect, _) = view.cursor_locations(Some(&content_it));
                let mut scan = content_it;
                let mut wrapped_x = None;
                while !scan.ends_line() && scan.forward_char() {
                    let (r, _) = view.cursor_locations(Some(&scan));
                    if r.y() > content_rect.y() + 4 {
                        wrapped_x = Some(r.x());
                        break;
                    }
                }
                let line2_x = wrapped_x.unwrap_or_else(|| {
                    panic!("expected '{needle}' ({mode_label}) to wrap onto line 2")
                });
                assert!(
                    (line2_x - content_rect.x()).abs() <= 2,
                    "edit hanging indent mismatch for '{needle}' ({mode_label}): line1_x={}, line2_x={line2_x}",
                    content_rect.x()
                );
            };

            // 1. 光标落在末尾段落：四类列表均为非活动态，校验像素级悬挂对齐 <= 2px
            let tail_iter = buffer.iter_at_line(5).unwrap();
            buffer.place_cursor(&tail_iter);
            pump(10);
            for needle in ["一级无序", "Tab 缩进", "有序列表", "任务列表"] {
                assert_wrapped_aligned(needle, "inactive");
            }

            // 2. 光标依次移入任务列表行与无序列表行：校验活动态动态切换悬挂缩进仍 <= 2px
            for (line_idx, needle) in [(4, "任务列表"), (1, "一级无序"), (2, "Tab 缩进")]
            {
                let it = buffer.iter_at_line(line_idx).unwrap();
                buffer.place_cursor(&it);
                pump(10);
                assert_wrapped_aligned(needle, "active");
            }

            // 3. 升级 F03 全表护栏断言：凡启用 left/right_margin 的编辑态标签必须同时 accumulative_margin == true
            let mut found_list_tag = false;
            buffer.tag_table().foreach(|tag| {
                let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                if name.starts_with("live_list_") {
                    found_list_tag = true;
                    assert!(
                        tag.indent() < 0,
                        "live_list tag '{name}' must use negative indent"
                    );
                }
                if tag.property::<bool>("left-margin-set")
                    || tag.property::<bool>("right-margin-set")
                {
                    assert!(
                        tag.is_accumulative_margin(),
                        "F03 violation: edit tag '{name}' set non-accumulative margin"
                    );
                }
                if name.starts_with("live_block_pad_")
                    || matches!(
                        name.as_str(),
                        "h1" | "h2"
                            | "h3"
                            | "h4"
                            | "h5"
                            | "h6"
                            | "codeblock"
                            | "first_line_no_top_pad"
                    )
                {
                    assert!(
                        !tag.property::<bool>("left-margin-set")
                            && !tag.property::<bool>("right-margin-set"),
                        "F03 violation: edit tag '{name}' must keep zero margins"
                    );
                }
            });
            assert!(
                found_list_tag,
                "expected pooled live_list_* tags in edit tag table"
            );
            assert!(
                buffer.can_undo(),
                "live hanging indents must preserve native undo stack"
            );

            ctrl.teardown();
            win.close();
            while ctx.pending() {
                ctx.iteration(false);
            }
        },
    );
}

#[test]
fn live_preview_12_one_mib_list_cursor_switch_stays_o1() {
    run_on_gtk_test_thread(
        "live_preview_12_one_mib_list_cursor_switch_stays_o1",
        || {
            let mut text = String::with_capacity(1024 * 1024 + 4096);
            text.push_str("# 大文档列表性能测试\n\n");
            let unit = "- [ ] 这是一条用于 1 MiB 编辑态列表悬挂缩进切行性能验证的常规待办条目，包含 **加粗** 与 `code`。\n";
            while text.len() < 1024 * 1024 {
                text.push_str(unit);
            }
            let runs = kernel_runs_for_markdown("BigList.md", &text);
            let table = create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_text(&text);
            let view = gtk4::TextView::with_buffer(&buffer);
            let scrolled = gtk4::ScrolledWindow::builder().child(&view).build();
            let area = gtk4::DrawingArea::new();

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &area, &scrolled);
            ctrl.refresh_typography(15.0);
            ctrl.set_runs(&runs);
            ctrl.set_enabled(true);

            let total_lines = buffer.line_count().max(1) as usize;
            let started = std::time::Instant::now();
            for step in 0..40usize {
                let target_line = ((step * 173) % total_lines) as i32;
                let it = buffer.iter_at_line(target_line).unwrap();
                buffer.place_cursor(&it);
            }
            let elapsed_ms = started.elapsed().as_millis();
            assert!(
                elapsed_ms < 250,
                "40 cursor line switches on 1 MiB list doc took {elapsed_ms}ms (expected < 250ms)"
            );
            ctrl.teardown();
        },
    );
}

#[test]
fn live_preview_13_reading_edit_list_parity_zero_jump_and_parent_indent_sync() {
    run_on_gtk_test_thread(
        "live_preview_13_reading_edit_list_parity_zero_jump_and_parent_indent_sync",
        || {
            use crate::reading::prepare::{PrepareReadingRequest, prepare_reading_note_bg};
            use crate::reading::surface::{ReadingEnv, build_reading_surface};
            use crate::render::embed::EmbedCallbacks;
            use crate::render::math::MathRenderService;
            use hortus_ffi::{DiagramEngine, WorkspaceCore};
            use std::sync::Arc;

            crate::platform::style::install_css();
            crate::platform::style::update_editor_font_size_css(15.0);

            let doc = concat!(
                "# 双态列表一致性校验\n\n",
                "普通正文段落，用于将编辑态初始光标停留在非列表行。\n\n",
                "- 一级无序条目验证首字与台阶对齐\n",
                "  - 二级无序条目验证首字与台阶对齐\n",
                "    - 三级无序条目验证首字与台阶对齐\n",
                "\t- Tab 二级条目验证活动零横跳\n",
                "  - [ ] 二级待办条目点击命中验证\n",
                "  - [x] 二级已完成条目间距验证\n"
            );

            // 1. 构建阅读态表面（宽度 720px）
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("Parity.md"), doc).unwrap();
            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let handle = core
                .open_vault(vault.to_string_lossy().into_owned())
                .unwrap();
            let session = core
                .open_document(vault.to_string_lossy().into_owned(), "Parity.md".into())
                .unwrap();
            let diagram_engine = DiagramEngine::new().unwrap();
            let math_service = Arc::new(MathRenderService::new());
            let prepared = prepare_reading_note_bg(&PrepareReadingRequest {
                note_path: "Parity.md".into(),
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
            })
            .unwrap();
            let env = ReadingEnv {
                note_path: "Parity.md".into(),
                shared_note_path: Rc::new(RefCell::new("Parity.md".into())),
                vault_root: vault.to_string_lossy().into_owned(),
                core,
                handle: Some(handle),
                diagram_engine,
                math_service,
                font_size: 15.0,
                content_width: 720.0,
                ancestors: vec!["Parity.md".into()],
                parent_window: None,
                scrolled: None,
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
            let (r_view, r_buf) = surface.text_views().into_iter().next().unwrap();

            // 2. 构建同宽编辑态（列宽 720px，left_margin = 40）
            let runs = kernel_runs_for_markdown("Parity.md", doc);
            let e_table = create_edit_tag_table();
            let e_buf = gtk4::TextBuffer::new(Some(&e_table));
            e_buf.set_enable_undo(true);
            e_buf.set_text(doc);
            e_buf.set_enable_undo(false);
            e_buf.set_enable_undo(true);
            let e_view = gtk4::TextView::builder()
                .buffer(&e_buf)
                .wrap_mode(gtk4::WrapMode::WordChar)
                .left_margin(40)
                .right_margin(40)
                .pixels_above_lines(4)
                .pixels_below_lines(0)
                .pixels_inside_wrap(2)
                .hexpand(true)
                .vexpand(true)
                .build();
            e_view.add_css_class("hortus-note-view");
            let e_scrolled = gtk4::ScrolledWindow::builder()
                .hexpand(true)
                .vexpand(true)
                .child(&e_view)
                .build();
            let e_overlay = gtk4::Overlay::new();
            e_overlay.set_child(Some(&e_scrolled));
            let e_area = gtk4::DrawingArea::new();
            e_area.set_can_target(false);
            e_area.set_focusable(false);
            e_overlay.add_overlay(&e_area);
            let ctrl = LivePreviewController::new();
            ctrl.bind(&e_view, &e_buf, &e_area, &e_scrolled);
            ctrl.refresh_typography(15.0);
            ctrl.set_runs(&runs);
            let prose_it = e_buf.iter_at_line(2).unwrap();
            e_buf.place_cursor(&prose_it);
            ctrl.set_enabled(true);

            let r_win = gtk4::Window::builder()
                .default_width(720)
                .default_height(640)
                .child(&surface.root)
                .build();
            let e_win = gtk4::Window::builder()
                .default_width(800)
                .default_height(640)
                .child(&e_overlay)
                .build();
            r_win.present();
            e_win.present();

            let ctx = glib::MainContext::default();
            let pump = |rounds: usize| {
                for _ in 0..rounds {
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
            };
            pump(30);

            // 校验 1–3 级无序列表台阶 X 与首字 X 双态对齐
            let r_full = r_buf
                .text(&r_buf.start_iter(), &r_buf.end_iter(), true)
                .to_string();
            let r_lm = r_view.left_margin();
            let e_lm = e_view.left_margin();
            for (edit_line, needle, expected_step) in [
                (4i32, "一级无序", 17i32),
                (5i32, "二级无序", 39i32),
                (6i32, "三级无序", 61i32),
            ] {
                let r_b = r_full.find(needle).unwrap();
                let r_char = r_full[..r_b].chars().count() as i32;
                let r_line = r_buf.iter_at_offset(r_char).line();
                let r_marker_x = r_view
                    .iter_location(&r_buf.iter_at_line(r_line).unwrap())
                    .x()
                    - r_lm;
                let e_marker_x = e_view
                    .iter_location(&e_buf.iter_at_line(edit_line).unwrap())
                    .x()
                    - e_lm;
                assert_eq!(
                    r_marker_x, expected_step,
                    "reading '{needle}' step expected {expected_step}, got {r_marker_x}"
                );
                assert_eq!(
                    e_marker_x, expected_step,
                    "edit '{needle}' step expected {expected_step}, got {e_marker_x}"
                );

                // 可视首字 X 对比（按可见字符索引扣除行首隐藏空白）
                let mut r_vis_content = r_buf.iter_at_line(r_line).unwrap();
                r_vis_content.forward_chars(2); // 跳过 "• "
                let r_content_x = r_view.iter_location(&r_vis_content).x() - r_lm;
                let mut e_vis_content = e_buf.iter_at_line(edit_line).unwrap();
                e_vis_content.forward_chars(2); // 跳过 "- "（前导空白已隐藏）
                let e_content_x = e_view.iter_location(&e_vis_content).x() - e_lm;
                assert!(
                    (r_content_x - e_content_x).abs() <= 3,
                    "'{needle}' first-char X drift too large: reading={r_content_x} edit={e_content_x}"
                );
            }

            // 校验编辑态进入/退出活动行时，列表标记 X 横跳 <= 2px（含空格嵌套与 Tab 嵌套）
            for (line_idx, marker_offset) in [(4i32, 0i32), (5, 2), (6, 4), (7, 1)] {
                let inactive_x = e_view
                    .iter_location(&e_buf.iter_at_line(line_idx).unwrap())
                    .x();
                let target = e_buf.iter_at_line(line_idx).unwrap();
                e_buf.place_cursor(&target);
                pump(10);
                let mut active_marker_it = e_buf.iter_at_line(line_idx).unwrap();
                active_marker_it.forward_chars(marker_offset);
                let active_x = e_view.iter_location(&active_marker_it).x();
                assert!(
                    (active_x - inactive_x).abs() <= 2,
                    "line {line_idx} marker horizontal jump too large: inactive={inactive_x} active={active_x}"
                );
                e_buf.place_cursor(&e_buf.iter_at_line(2).unwrap());
                pump(10);
            }

            // 校验非活动二级缩进任务复选框点击命中精准
            let task_line_it = e_buf.iter_at_line(8).unwrap();
            let task_line_start = task_line_it.offset() as usize;
            let task_rect = e_view.iter_location(&task_line_it);
            let (tx, ty) = e_view.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                task_rect.x() + 5,
                task_rect.y() + task_rect.height() / 2,
            );
            assert_eq!(
                ctrl.hit_test_task_checkbox(f64::from(tx), f64::from(ty)),
                Some(task_line_start + 4),
                "nested inactive task checkbox hit test must resolve exact '[' char offset"
            );

            // 校验父级缩进改动同步：对第 4 行增加 2 空格后，第 5 行（原二级）深度同步刷新且不破坏原生 Undo 栈
            let l5_before_x = e_view.iter_location(&e_buf.iter_at_line(5).unwrap()).x();
            e_buf.begin_user_action();
            let mut l4_s = e_buf.iter_at_line(4).unwrap();
            e_buf.insert(&mut l4_s, "  ");
            e_buf.end_user_action();
            pump(12);
            let l5_after_x = e_view.iter_location(&e_buf.iter_at_line(5).unwrap()).x();
            assert!(
                l5_after_x < l5_before_x,
                "indenting parent to match child should demote child step from {l5_before_x} to {l5_after_x}"
            );
            assert!(
                e_buf.can_undo(),
                "parent indent sync must preserve GTK native undo stack"
            );

            ctrl.teardown();
            r_win.close();
            e_win.close();
            while ctx.pending() {
                ctx.iteration(false);
            }
        },
    );
}

#[test]
fn live_preview_14_callout_full_block_and_quote_alignment() {
    run_on_gtk_test_thread(
        "live_preview_14_callout_full_block_and_quote_alignment",
        || {
            let doc = concat!(
                "# Callout 与引用统一校验\n\n",
                "> 普通引用正文内容\n\n",
                "> [!note] 提示标题\n",
                "> 提示正文第一行\n",
                "> 提示正文第二行\n",
                "> - 提示内列表条目\n\n",
                "> 独立普通引用\n"
            );
            let runs = kernel_runs_for_markdown("CalloutAlign.md", doc);
            let table = create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_text(doc);
            let mapper = Utf16Mapper::new(doc);
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("CalloutAlign.md"), doc).unwrap();
            let core = hortus_ffi::WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let session = core
                .open_document(
                    vault.to_string_lossy().into_owned(),
                    "CalloutAlign.md".into(),
                )
                .unwrap();
            let styles = session.source_styles(u64::MAX, true).unwrap();
            let mut applied_runs = Vec::new();
            let _ = apply_source_styles_diff_timed(
                &buffer,
                &mapper,
                &styles.packed_runs,
                &mut applied_runs,
            );
            assert!(!runs.is_empty());

            let callout_block = table.lookup("callout_block").unwrap();
            let callout_title = table.lookup("callout").unwrap();
            let quote_block = table.lookup("quote_block").unwrap();

            // 验证整块 Callout（标题 + 正文两行 + 内部列表）均挂 callout_block 且无 quote_block
            assert!(buffer.iter_at_line(2).unwrap().has_tag(&quote_block));
            assert!(!buffer.iter_at_line(2).unwrap().has_tag(&callout_block));
            for line in [4i32, 5, 6, 7] {
                let it = buffer.iter_at_line(line).unwrap();
                assert!(
                    it.has_tag(&callout_block),
                    "callout line {line} must carry callout_block"
                );
                assert!(
                    !it.has_tag(&quote_block),
                    "callout line {line} must not also carry quote_block (prevents double margin)"
                );
            }
            let mut title_text_it = buffer.iter_at_line(4).unwrap();
            title_text_it.forward_chars(10);
            assert!(title_text_it.has_tag(&callout_title));
            assert!(buffer.iter_at_line(9).unwrap().has_tag(&quote_block));
            assert!(!buffer.iter_at_line(9).unwrap().has_tag(&callout_block));

            let view = gtk4::TextView::builder()
                .buffer(&buffer)
                .wrap_mode(gtk4::WrapMode::WordChar)
                .hexpand(true)
                .vexpand(true)
                .build();
            let scrolled = gtk4::ScrolledWindow::builder()
                .hexpand(true)
                .vexpand(true)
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

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &area, &scrolled);
            ctrl.refresh_typography(15.0);
            ctrl.set_runs(&applied_runs);
            buffer.place_cursor(&buffer.start_iter());
            ctrl.set_enabled(true);

            let win = gtk4::Window::builder()
                .default_width(1440)
                .default_height(600)
                .child(&overlay)
                .build();
            win.present();
            let ctx = glib::MainContext::default();
            let pump = |rounds: usize| {
                for _ in 0..rounds {
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
            };
            pump(25);

            for win_w in [1440i32, 1280, 860] {
                win.set_default_size(win_w, 600);
                host.sync_margins_for_width(win_w);
                win.queue_resize();
                pump(25);

                let lm = view.left_margin();
                let quote_x = view.iter_location(&buffer.iter_at_line(2).unwrap()).x();
                let callout_hdr_x = view.iter_location(&buffer.iter_at_line(4).unwrap()).x();
                let callout_body_x = view.iter_location(&buffer.iter_at_line(5).unwrap()).x();
                let callout_list_x = view.iter_location(&buffer.iter_at_line(7).unwrap()).x();
                assert_eq!(quote_x, lm + 18, "win_w={win_w}: quote must be lm + 18");
                assert_eq!(
                    callout_hdr_x,
                    lm + 16 + crate::platform::callout::CALLOUT_TITLE_ICON_INDENT_PX,
                    "win_w={win_w}: folded callout header must reserve icon slot at lm + 16 + icon_indent"
                );
                assert_eq!(
                    callout_body_x,
                    lm + 16,
                    "win_w={win_w}: callout body must be lm + 16"
                );
                assert_eq!(
                    callout_list_x,
                    lm + 16 + 17,
                    "win_w={win_w}: list inside callout must be lm + 16 + 17 without double accumulation"
                );
            }

            ctrl.teardown();
            host.clear_timers();
            win.close();
            while ctx.pending() {
                ctx.iteration(false);
            }
        },
    );
}

#[test]
fn l17a_f05_undo_newline_inside_folded_link_never_retains_live_hidden() {
    run_on_gtk_test_thread(
        "l17a_f05_undo_newline_inside_folded_link_never_retains_live_hidden",
        || {
            let doc = "首行\n[doc](https://ab)\n";
            let runs = kernel_runs_for_markdown("UndoLinkNl.md", doc);
            let table = create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_enable_undo(false);
            buffer.set_text(doc);
            buffer.set_enable_undo(true);
            let view = gtk4::TextView::with_buffer(&buffer);
            let scrolled = gtk4::ScrolledWindow::builder().child(&view).build();
            let overlay = gtk4::Overlay::new();
            overlay.set_child(Some(&scrolled));
            let area = gtk4::DrawingArea::new();
            overlay.add_overlay(&area);

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &area, &scrolled);
            ctrl.set_runs(&runs);
            let line1_start = buffer.iter_at_line(1).unwrap();
            buffer.place_cursor(&line1_start);
            ctrl.set_enabled(true);

            // 在活动行 [doc](https://ab) 的 'a' 与 'b' 之间插入 '\n' 再删除 '\n'
            let pos_between_ab = doc.chars().take_while(|_| true).count() - 3;
            assert_eq!(
                buffer.text(
                    &buffer.iter_at_offset(pos_between_ab as i32 - 1),
                    &buffer.iter_at_offset(pos_between_ab as i32 + 1),
                    true
                ),
                "ab"
            );
            let mut ins_it = buffer.iter_at_offset(pos_between_ab as i32);
            buffer.begin_user_action();
            buffer.insert(&mut ins_it, "\n");
            buffer.end_user_action();
            let mut del_s = buffer.iter_at_offset(pos_between_ab as i32);
            let mut del_e = buffer.iter_at_offset(pos_between_ab as i32 + 1);
            buffer.begin_user_action();
            buffer.delete(&mut del_s, &mut del_e);
            buffer.end_user_action();

            // 光标移回第 0 行使第 1 行折叠（live_hidden 覆盖 ](https://ab)）
            let start0 = buffer.start_iter();
            buffer.place_cursor(&start0);
            let hidden_tag = table.lookup("live_hidden").unwrap();
            assert!(
                buffer
                    .iter_at_offset(pos_between_ab as i32)
                    .has_tag(&hidden_tag),
                "folded URL char must carry live_hidden before undo"
            );

            // 按 Ctrl+Z 还原折叠链接内的 '\n'：全缓冲零 '\n' 可残留 live_hidden
            buffer.undo();
            let assert_no_hidden_nl = |stage: &str| {
                let mut it = buffer.start_iter();
                while !it.is_end() {
                    if it.char() == '\n' {
                        assert!(
                            !it.has_tag(&hidden_tag),
                            "F05 ({stage}): newline at offset {} must never carry live_hidden",
                            it.offset()
                        );
                    }
                    if !it.forward_char() {
                        break;
                    }
                }
            };
            assert_no_hidden_nl("immediately_after_undo");

            // 光标移回首行并重排后仍零 '\n' 挂 live_hidden
            buffer.place_cursor(&buffer.start_iter());
            assert_no_hidden_nl("after_refold");
            let l1 = buffer.iter_at_line(1).unwrap();
            buffer.place_cursor(&l1);
            assert_no_hidden_nl("after_unfold");

            ctrl.teardown();
        },
    );
}

#[test]
fn l17a_f26_find_exposed_shifts_on_newline_and_quote_task_hit_test() {
    run_on_gtk_test_thread(
        "l17a_f26_find_exposed_shifts_on_newline_and_quote_task_hit_test",
        || {
            let doc = "第一行\n普通行\n> [!note] 提示\n> - [ ] 引用内任务项\n**加粗目标**\n";
            let runs = kernel_runs_for_markdown("F26Test.md", doc);
            let table = create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_text(doc);
            let view = gtk4::TextView::builder()
                .buffer(&buffer)
                .wrap_mode(gtk4::WrapMode::WordChar)
                .hexpand(true)
                .vexpand(true)
                .build();
            let scrolled = gtk4::ScrolledWindow::builder()
                .hexpand(true)
                .vexpand(true)
                .child(&view)
                .build();
            let overlay = gtk4::Overlay::new();
            overlay.set_child(Some(&scrolled));
            let area = gtk4::DrawingArea::new();
            area.set_can_target(false);
            overlay.add_overlay(&area);

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &area, &scrolled);
            ctrl.set_runs(&runs);
            buffer.place_cursor(&buffer.start_iter());
            ctrl.set_enabled(true);

            let win = gtk4::Window::builder()
                .default_width(640)
                .default_height(320)
                .child(&overlay)
                .build();
            win.present();
            let ctx = glib::MainContext::default();
            for _ in 0..30 {
                while ctx.pending() {
                    ctx.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }

            // 1. F26(2)：Callout / 引用块内的任务复选框点击命中检测有效
            let task_line_it = buffer.iter_at_line(3).unwrap();
            let (ty, th) = view.line_yrange(&task_line_it);
            let (_, wy) =
                view.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, ty + th / 2);
            let mut hit = None;
            for x in (0..180).step_by(2) {
                if let Some(pos) = ctrl.hit_test_task_checkbox(f64::from(x), f64::from(wy)) {
                    hit = Some(pos);
                    break;
                }
            }
            assert!(
                hit.is_some(),
                "F26: hit_test_task_checkbox must hit task checkbox inside blockquote/callout"
            );

            // 2. F26(1)：查找展开第 4 行（**加粗目标**）后在第 0 行插入 2 个换行，关闭查找必须重新折叠平移后的第 6 行
            let bold_off = doc[..doc.find("**加粗目标**").unwrap()].chars().count();
            let reveal_cb = ctrl.reveal_match_callback();
            let hidden_tag = table.lookup("live_hidden").unwrap();
            assert!(
                buffer.iter_at_line(4).unwrap().has_tag(&hidden_tag),
                "line 4 should start folded"
            );
            reveal_cb(Some((bold_off, bold_off + 6)));
            assert!(
                !buffer.iter_at_line(4).unwrap().has_tag(&hidden_tag),
                "line 4 should unfold when exposed by FindBar"
            );
            let mut head = buffer.start_iter();
            buffer.insert(&mut head, "\n\n");
            // 原第 4 行已下移至第 6 行；关闭查找应复折第 6 行而非卡死展开态
            reveal_cb(None);
            assert!(
                buffer.iter_at_line(6).unwrap().has_tag(&hidden_tag),
                "F26: shifted find_exposed line 6 must refold when FindBar closes"
            );

            // 再测试删除前导换行同样平移 find_exposed
            let shifted_off = buffer.iter_at_line(6).unwrap().offset() as usize;
            reveal_cb(Some((shifted_off, shifted_off + 6)));
            assert!(!buffer.iter_at_line(6).unwrap().has_tag(&hidden_tag));
            let mut del_s = buffer.start_iter();
            let mut del_e = buffer.iter_at_offset(2);
            buffer.delete(&mut del_s, &mut del_e);
            reveal_cb(None);
            assert!(
                buffer.iter_at_line(4).unwrap().has_tag(&hidden_tag),
                "F26: find_exposed shifted up after newline delete must refold cleanly"
            );

            ctrl.teardown();
            win.close();
            while ctx.pending() {
                ctx.iteration(false);
            }
        },
    );
}

#[test]
fn l18_f41_live_preview_teardown_clears_list_tag_pool() {
    run_on_gtk_test_thread("l18_f41_live_preview_teardown_clears_list_tag_pool", || {
        let table = crate::platform::style::create_edit_tag_table();
        let buffer = gtk4::TextBuffer::new(Some(&table));
        buffer.set_text("- parent\n  - child\n    - leaf\nplain tail\n");
        let view = gtk4::TextView::with_buffer(&buffer);
        let scrolled = gtk4::ScrolledWindow::builder().child(&view).build();
        let overlay_area = gtk4::DrawingArea::new();
        let win = gtk4::Window::new();
        win.set_child(Some(&scrolled));
        win.present();

        let ctrl = LivePreviewController::new();
        ctrl.bind(&view, &buffer, &overlay_area, &scrolled);
        let tail = buffer.iter_at_line(3).unwrap();
        buffer.place_cursor(&tail);
        ctrl.set_runs(&[]);
        ctrl.set_enabled(true);

        let pooled_names: Vec<String> = ctrl
            .inner
            .state
            .borrow()
            .list_tag_pool
            .values()
            .filter_map(|t| t.name().map(|n| n.to_string()))
            .collect();
        assert!(
            !pooled_names.is_empty(),
            "folded nested list should populate list_tag_pool"
        );
        for name in &pooled_names {
            assert!(table.lookup(name).is_some());
        }

        ctrl.teardown();
        assert!(ctrl.inner.state.borrow().list_tag_pool.is_empty());
        for name in &pooled_names {
            assert!(
                table.lookup(name).is_none(),
                "F41：LivePreviewController::teardown 必须清理 list_tag_pool 中的标签 {name}"
            );
        }

        win.close();
        let ctx = glib::MainContext::default();
        while ctx.pending() {
            ctx.iteration(false);
        }
        eprintln!("PASS [non-skipped]: l18_f41_live_preview_teardown_clears_list_tag_pool");
    });
}

#[test]
fn l20a_callout_semantic_palette_wcag_and_dual_mode_rendering() {
    use crate::platform::callout::{CalloutKind, callout_palette};
    use crate::platform::style::{
        DEFAULT_ACCENT_RGBA, MaskTagSet, ThemeContext, apply_mask_tags_cached, composite_over,
        contrast_ratio,
    };

    // 1. 语义分类、常见别名、未知兜底与折叠语法 [!] + / -
    assert_eq!(CalloutKind::from_raw("note"), CalloutKind::Note);
    assert_eq!(CalloutKind::from_raw("abstract"), CalloutKind::Note);
    assert_eq!(CalloutKind::from_raw("info"), CalloutKind::Note);
    assert_eq!(CalloutKind::from_raw("todo"), CalloutKind::Note);
    assert_eq!(CalloutKind::from_raw("tip"), CalloutKind::Tip);
    assert_eq!(CalloutKind::from_raw("success"), CalloutKind::Tip);
    assert_eq!(CalloutKind::from_raw("warning"), CalloutKind::Warning);
    assert_eq!(CalloutKind::from_raw("caution"), CalloutKind::Warning);
    assert_eq!(CalloutKind::from_raw("danger"), CalloutKind::Danger);
    assert_eq!(CalloutKind::from_raw("bug"), CalloutKind::Danger);
    assert_eq!(CalloutKind::from_raw("example"), CalloutKind::Example);
    assert_eq!(CalloutKind::from_raw("quote"), CalloutKind::Quote);
    assert_eq!(CalloutKind::from_raw("cite"), CalloutKind::Quote);
    assert_eq!(
        CalloutKind::from_raw("custom-unknown-kind"),
        CalloutKind::Note
    );
    assert_eq!(
        CalloutKind::from_source_line("> [!tip]+ Foldable Tip"),
        Some(CalloutKind::Tip)
    );
    assert_eq!(
        CalloutKind::from_source_line("> [!warning]- Collapsed Warn"),
        Some(CalloutKind::Warning)
    );

    // 2. 浅色/深色/高对比度全语义组 WCAG 对比度校验
    for is_dark in [false, true] {
        let page_bg = if is_dark {
            gtk4::gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0)
        } else {
            gtk4::gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)
        };
        let body_fg = if is_dark {
            gtk4::gdk::RGBA::new(0.92, 0.92, 0.92, 1.0)
        } else {
            gtk4::gdk::RGBA::new(0.10, 0.10, 0.10, 1.0)
        };
        for high_contrast in [false, true] {
            let ctx = ThemeContext {
                is_dark,
                high_contrast,
                accent: DEFAULT_ACCENT_RGBA,
            };
            let min_title = if high_contrast { 6.5 } else { 4.8 };
            for kind in CalloutKind::ALL {
                let pal = callout_palette(kind, ctx);
                let card_surface = composite_over(&pal.fill, &page_bg);
                let title_cr = contrast_ratio(&pal.title, &card_surface);
                let body_cr = contrast_ratio(&body_fg, &card_surface);
                assert!(
                    title_cr >= min_title,
                    "Callout {kind:?} (dark={is_dark}, hc={high_contrast}) title contrast {title_cr:.2} < {min_title}"
                );
                assert!(
                    body_cr >= 10.0,
                    "Callout {kind:?} (dark={is_dark}, hc={high_contrast}) body contrast {body_cr:.2} < 10.0"
                );
            }
        }
    }

    // 3. 编辑态双态同源：折叠态显示矢量图标 + 语义标题色 + 首行缩进；光标进入标题行展开源码后自动隐藏图标
    run_on_gtk_test_thread(
        "l20a_callout_semantic_palette_wcag_and_dual_mode_rendering",
        || {
            let doc = "\
> [!tip] Performance Tip
> Keep overlay paint cache strictly layout-free.

> [!warning] Caution
> Never mutate cursor inside draw_func.

Tail paragraph for cursor parking.
";
            let table = crate::platform::style::create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_text(doc);
            let view = gtk4::TextView::builder()
                .buffer(&buffer)
                .wrap_mode(gtk4::WrapMode::WordChar)
                .left_margin(24)
                .right_margin(24)
                .build();
            let overlay_area = gtk4::DrawingArea::new();
            let overlay = gtk4::Overlay::new();
            overlay.set_child(Some(&view));
            overlay.add_overlay(&overlay_area);
            let scrolled = gtk4::ScrolledWindow::builder().child(&overlay).build();
            let win = gtk4::Window::builder()
                .default_width(820)
                .default_height(540)
                .child(&scrolled)
                .build();
            win.present();

            let ctx = glib::MainContext::default();
            for _ in 0..16 {
                while ctx.pending() {
                    ctx.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &overlay_area, &scrolled);
            let tail = buffer.iter_at_line(6).unwrap();
            buffer.place_cursor(&tail);
            let char_runs = kernel_runs_for_markdown("L20aCallout.md", doc);
            let tag_set = MaskTagSet::new(&table);
            for &(s, e, m) in &char_runs {
                let si = buffer.iter_at_offset(s as i32);
                let ei = buffer.iter_at_offset(e as i32);
                apply_mask_tags_cached(&buffer, &tag_set, &si, &ei, m);
            }
            ctrl.set_runs(&char_runs);
            ctrl.set_enabled(true);
            for _ in 0..12 {
                while ctx.pending() {
                    ctx.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }

            // 验证语义标题色标签与图标缩进标签已按类型施加
            let tip_tag = table.lookup("callout_title_tip").unwrap();
            let warn_tag = table.lookup("callout_title_warning").unwrap();
            let indent_tag = table.lookup("callout_icon_indent").unwrap();
            let tip_title_off = doc[..doc.find("Performance").unwrap()].chars().count() as i32;
            let warn_title_off = doc[..doc.find("Caution").unwrap()].chars().count() as i32;
            assert!(buffer.iter_at_offset(tip_title_off).has_tag(&tip_tag));
            assert!(buffer.iter_at_offset(warn_title_off).has_tag(&warn_tag));
            assert!(buffer.iter_at_line(0).unwrap().has_tag(&indent_tag));
            assert!(buffer.iter_at_line(3).unwrap().has_tag(&indent_tag));

            // 强制采样覆盖层缓存：2 张 Callout 卡片、2 个矢量图标均处于折叠显示态
            ctrl.resample_overlay_now_for_test();
            let (cards_folded, icons_folded, _) =
                crate::editor::live_preview_overlay::cached_overlay_counts_for_test(
                    &ctrl.inner.state.borrow().overlay_cache,
                );
            assert_eq!(cards_folded, 2, "expected 2 callout cards in overlay cache");
            assert_eq!(
                icons_folded, 2,
                "both folded callout headers must carry vector icons"
            );

            // 光标移入第 0 行展开 `> [!tip]` 源码：第 0 张卡片图标必须隐藏，仅剩第 2 张卡片保留图标
            let hdr0 = buffer.iter_at_line(0).unwrap();
            buffer.place_cursor(&hdr0);
            for _ in 0..10 {
                while ctx.pending() {
                    ctx.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            ctrl.resample_overlay_now_for_test();
            let (cards_expanded, icons_expanded, _) =
                crate::editor::live_preview_overlay::cached_overlay_counts_for_test(
                    &ctrl.inner.state.borrow().overlay_cache,
                );
            assert_eq!(cards_expanded, 2);
            assert_eq!(
                icons_expanded, 1,
                "expanding line 0 callout header must hide its vector icon to avoid overlapping `> [!tip]`"
            );
            assert!(
                !buffer.iter_at_line(0).unwrap().has_tag(&indent_tag),
                "expanded callout header line must remove callout_icon_indent"
            );

            ctrl.teardown();
            win.close();
            while ctx.pending() {
                ctx.iteration(false);
            }
            eprintln!(
                "PASS [non-skipped]: l20a_callout_semantic_palette_wcag_and_dual_mode_rendering"
            );
        },
    );
}

#[test]
fn l20a_typography_h1_inline_code_pills_links_tasks_and_low_sat_code() {
    use crate::platform::list_markers::{ListMarkerColors, inline_code_pill_colors};
    use crate::platform::style::code_syntax_palette_for;
    use crate::platform::style::{
        DEFAULT_ACCENT_RGBA, ThemeContext, apply_tag_table_theme_with, contrast_ratio,
        create_tag_table_for_mode, palette_for_theme_with,
    };
    use crate::platform::typography::{h1_rule_alpha, h1_rule_y};

    // 1. H1 底线轻盈 alpha 与 1.46 行高下行部呼吸留白
    let theme_of = |is_dark: bool, high_contrast: bool| ThemeContext {
        is_dark,
        high_contrast,
        accent: DEFAULT_ACCENT_RGBA,
    };
    assert!((h1_rule_alpha(theme_of(false, false)) - 0.10).abs() < 1e-6);
    assert!((h1_rule_alpha(theme_of(true, false)) - 0.12).abs() < 1e-6);
    assert!(h1_rule_alpha(theme_of(false, true)) >= 0.28);
    assert!(h1_rule_alpha(theme_of(true, true)) >= 0.28);
    assert!(
        h1_rule_y(100.0) >= 103.0,
        "H1 rule must leave >= 3px breathing space below descenders"
    );

    // 2. 链接默认无下划线（高对比恢复）+ 已完成任务柔和配色 WCAG 校验
    for is_dark in [false, true] {
        let page_bg = if is_dark {
            gtk4::gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0)
        } else {
            gtk4::gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)
        };
        let body_fg = if is_dark {
            gtk4::gdk::RGBA::new(0.92, 0.92, 0.92, 1.0)
        } else {
            gtk4::gdk::RGBA::new(0.10, 0.10, 0.10, 1.0)
        };
        for hc in [false, true] {
            let pal = palette_for_theme_with(is_dark, DEFAULT_ACCENT_RGBA, hc);
            let min_done = if hc { 7.0 } else { 4.5 };
            let done_cr = contrast_ratio(&pal.task_done_text, &page_bg);
            assert!(
                done_cr >= min_done,
                "task_done_text contrast {done_cr:.2} < {min_done} (dark={is_dark}, hc={hc})"
            );
            let theme = theme_of(is_dark, hc);
            let (pill_fill, pill_border) = inline_code_pill_colors(theme);
            assert!(
                pill_fill.alpha() > 0.05 && pill_fill.alpha() < 0.20,
                "inline code fill alpha should stay subtle: {} (dark={is_dark}, hc={hc})",
                pill_fill.alpha()
            );
            if hc {
                assert!(
                    pill_border.alpha() > pill_fill.alpha(),
                    "high-contrast inline code should keep visible border: {}",
                    pill_border.alpha()
                );
            } else {
                assert!(
                    pill_border.alpha().abs() < 1e-6,
                    "standard light/dark inline code must have zero border alpha, got {} (dark={is_dark})",
                    pill_border.alpha()
                );
            }

            let markers = ListMarkerColors::from_theme(theme, &body_fg);
            let check_cr = contrast_ratio(&markers.checkmark, &markers.checkbox_fill);
            assert!(
                check_cr >= 3.0,
                "completed task checkbox checkmark contrast {check_cr:.2} < 3.0 (dark={is_dark}, hc={hc})"
            );

            // 3. 代码块低饱和 OKLCH 语法色盘严格满足 WCAG 阈值
            let code_pal = code_syntax_palette_for(theme);
            let min_plain = if hc { 9.0 } else { 7.0 };
            let min_main = if hc { 7.0 } else { 4.8 };
            let min_comment = if hc { 4.6 } else { 3.6 };
            assert!(contrast_ratio(&code_pal.plain, &code_pal.card_bg) >= min_plain);
            for (name, c) in [
                ("keyword", code_pal.keyword),
                ("string", code_pal.string),
                ("number", code_pal.number),
                ("type_name", code_pal.type_name),
                ("function", code_pal.function),
                ("attribute", code_pal.attribute),
            ] {
                let cr = contrast_ratio(&c, &code_pal.card_bg);
                assert!(
                    cr >= min_main,
                    "code syntax {name} contrast {cr:.2} < {min_main} (dark={is_dark}, hc={hc})"
                );
            }
            assert!(contrast_ratio(&code_pal.comment, &code_pal.card_bg) >= min_comment);
        }
    }

    // 4. 编辑态行内代码圆角微胶囊预采样 + Paint 期零布局查询 + link_hover / HC 下划线
    run_on_gtk_test_thread(
        "l20a_typography_h1_inline_code_pills_links_tasks_and_low_sat_code",
        || {
            let tbl = create_tag_table_for_mode(false, false);
            assert_eq!(
                tbl.lookup("link").unwrap().underline(),
                pango::Underline::None
            );
            assert_eq!(
                tbl.lookup("link_hover").unwrap().underline(),
                pango::Underline::Single
            );
            assert!(tbl.lookup("code").unwrap().background_rgba().is_none());
            apply_tag_table_theme_with(&tbl, false, DEFAULT_ACCENT_RGBA, true);
            assert_eq!(
                tbl.lookup("link").unwrap().underline(),
                pango::Underline::Single
            );

            let doc = "# Heading One\n\nUse `cargo test` and `gtk4::TextView` here.\n- [x] Done task item\n\nTail line.\n";
            let table = crate::platform::style::create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_text(doc);
            let view = gtk4::TextView::builder()
                .buffer(&buffer)
                .wrap_mode(gtk4::WrapMode::WordChar)
                .left_margin(24)
                .right_margin(24)
                .build();
            let overlay_area = gtk4::DrawingArea::new();
            let overlay = gtk4::Overlay::new();
            overlay.set_child(Some(&view));
            overlay.add_overlay(&overlay_area);
            let scrolled = gtk4::ScrolledWindow::builder().child(&overlay).build();
            let win = gtk4::Window::builder()
                .default_width(820)
                .default_height(480)
                .child(&scrolled)
                .build();
            win.present();

            let ctx = glib::MainContext::default();
            for _ in 0..16 {
                while ctx.pending() {
                    ctx.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &overlay_area, &scrolled);
            let tail = buffer.iter_at_line(5).unwrap();
            buffer.place_cursor(&tail);
            let char_runs = kernel_runs_for_markdown("L20aTypo.md", doc);
            let tag_set = crate::platform::style::MaskTagSet::new(&table);
            for &(s, e, m) in &char_runs {
                let si = buffer.iter_at_offset(s as i32);
                let ei = buffer.iter_at_offset(e as i32);
                crate::platform::style::apply_mask_tags_cached(&buffer, &tag_set, &si, &ei, m);
            }
            ctrl.set_runs(&char_runs);
            ctrl.set_enabled(true);
            for _ in 0..12 {
                while ctx.pending() {
                    ctx.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }

            ctrl.resample_overlay_now_for_test();
            let (_, _, pill_count) =
                crate::editor::live_preview_overlay::cached_overlay_counts_for_test(
                    &ctrl.inner.state.borrow().overlay_cache,
                );
            assert!(
                pill_count >= 2,
                "expected >= 2 cached inline code pills, got {pill_count}"
            );

            // 验证已完成任务行正文已施加 task_done_text 标签
            let done_tag = table.lookup("task_done_text").unwrap();
            let done_off = doc[..doc.find("Done task").unwrap()].chars().count() as i32;
            assert!(
                buffer.iter_at_offset(done_off).has_tag(&done_tag),
                "completed task content must carry task_done_text tag"
            );

            // 主动触发一次离屏 Cairo 绘制，验证 Paint 期严格零布局查询
            crate::editor::live_preview_overlay::reset_overlay_paint_probes();
            let surf =
                gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, 820, 480).unwrap();
            let cr = gtk4::cairo::Context::new(&surf).unwrap();
            let drew = {
                let st = ctrl.inner.state.borrow();
                crate::editor::live_preview_overlay::draw_live_preview_overlay_cached(
                    &overlay_area,
                    &cr,
                    820,
                    480,
                    &view,
                    &st.overlay_cache,
                    st.overlay_layout_gen,
                )
            };
            assert!(drew, "valid cache matching view geometry must draw");
            assert_eq!(
                crate::editor::live_preview_overlay::overlay_draw_call_count(),
                1
            );
            assert_eq!(
                crate::editor::live_preview_overlay::overlay_paint_layout_query_count(),
                0,
                "L20a 3.4: inline code pill & callout overlay paint must perform ZERO layout queries"
            );

            ctrl.teardown();
            win.close();
            while ctx.pending() {
                ctx.iteration(false);
            }
            eprintln!(
                "PASS [non-skipped]: l20a_typography_h1_inline_code_pills_links_tasks_and_low_sat_code"
            );
        },
    );
}

#[test]
fn l20a_overlay_cache_invalidation_prevents_stale_inline_code_jump() {
    use crate::editor::live_preview_overlay::{
        cached_inline_code_pills_for_test, draw_live_preview_overlay_cached,
        overlay_paint_layout_query_count, overlay_skipped_stale_count, reset_overlay_paint_probes,
    };

    run_on_gtk_test_thread(
        "l20a_overlay_cache_invalidation_prevents_stale_inline_code_jump",
        || {
            let doc = "# Heading One\n\nUse `cargo test` and `gtk4::TextView` here.\n\nMiddle line.\n\nTail line.\n";
            let table = crate::platform::style::create_edit_tag_table();
            let buffer = gtk4::TextBuffer::new(Some(&table));
            buffer.set_text(doc);
            let view = gtk4::TextView::builder()
                .buffer(&buffer)
                .wrap_mode(gtk4::WrapMode::WordChar)
                .left_margin(24)
                .right_margin(24)
                .build();
            let overlay_area = gtk4::DrawingArea::new();
            let overlay = gtk4::Overlay::new();
            overlay.set_child(Some(&view));
            overlay.add_overlay(&overlay_area);
            let scrolled = gtk4::ScrolledWindow::builder().child(&overlay).build();
            let win = gtk4::Window::builder()
                .default_width(820)
                .default_height(480)
                .child(&scrolled)
                .build();
            win.present();

            let ctx = glib::MainContext::default();
            let pump = |rounds: usize| {
                for _ in 0..rounds {
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
            };
            pump(14);

            let ctrl = LivePreviewController::new();
            ctrl.bind(&view, &buffer, &overlay_area, &scrolled);
            let tail = buffer.iter_at_line(6).unwrap();
            buffer.place_cursor(&tail);
            let char_runs = kernel_runs_for_markdown("L20aCacheJump.md", doc);
            let tag_set = crate::platform::style::MaskTagSet::new(&table);
            for &(s, e, m) in &char_runs {
                let si = buffer.iter_at_offset(s as i32);
                let ei = buffer.iter_at_offset(e as i32);
                crate::platform::style::apply_mask_tags_cached(&buffer, &tag_set, &si, &ei, m);
            }
            ctrl.set_runs(&char_runs);
            ctrl.set_enabled(true);
            assert!(
                !ctrl.inner.state.borrow().overlay_cache.valid,
                "set_enabled(true) must synchronously keep overlay_cache invalid until resample"
            );
            pump(12);
            ctrl.resample_overlay_now_for_test();

            let initial_pills = {
                let st = ctrl.inner.state.borrow();
                assert!(st.overlay_cache.valid);
                assert_eq!(st.overlay_cache.layout_key.left_margin, 24);
                assert_eq!(st.overlay_cache.layout_key.right_margin, 24);
                assert_eq!(st.overlay_cache.layout_key.view_w, view.width());
                cached_inline_code_pills_for_test(&st.overlay_cache)
            };
            assert_eq!(
                initial_pills.len(),
                2,
                "expected 2 cached inline code pills"
            );

            // 1. 边距变化必须立即同步失效旧缓存；即使强制伪造 valid=true，Paint 期也按布局指纹跳过陈旧坐标且零布局查询
            view.set_left_margin(120);
            view.set_right_margin(120);
            assert!(
                !ctrl.inner.state.borrow().overlay_cache.valid,
                "margin change must synchronously invalidate overlay_cache"
            );

            reset_overlay_paint_probes();
            let surf =
                gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, 820, 480).unwrap();
            let cr = gtk4::cairo::Context::new(&surf).unwrap();
            {
                let mut st = ctrl.inner.state.borrow_mut();
                st.overlay_cache.valid = true; // 模拟尚未清除的旧指纹缓存
                let drew = draw_live_preview_overlay_cached(
                    &overlay_area,
                    &cr,
                    820,
                    480,
                    &view,
                    &st.overlay_cache,
                    st.overlay_layout_gen,
                );
                assert!(
                    !drew,
                    "draw_live_preview_overlay_cached must skip stale geometry when margins mismatch layout_key"
                );
                st.overlay_cache.invalidate();
            }
            assert!(overlay_skipped_stale_count() >= 1);
            assert_eq!(
                overlay_paint_layout_query_count(),
                0,
                "stale layout fingerprint guard must perform ZERO layout queries during Paint"
            );

            pump(12);
            let shifted_pills = {
                let st = ctrl.inner.state.borrow();
                assert!(st.overlay_cache.valid);
                assert_eq!(st.overlay_cache.layout_key.left_margin, 120);
                cached_inline_code_pills_for_test(&st.overlay_cache)
            };
            assert_eq!(shifted_pills.len(), 2);
            let dx = shifted_pills[0].0 - initial_pills[0].0;
            assert!(
                (dx - 96).abs() <= 2,
                "pill x0_buf must shift by exact left_margin delta (+96px), got dx={dx}"
            );

            // 2. 光标进入与离开含行内代码行必须同步失效缓存；
            //    进入活动行后反引号恢复可见，行内代码片段 x0 精确右移并与 cursor_locations 零漂移对齐
            let code_line_it = buffer.iter_at_line(2).unwrap();
            buffer.place_cursor(&code_line_it);
            assert!(
                !ctrl.inner.state.borrow().overlay_cache.valid,
                "sync_active_lines_inner must synchronously invalidate overlay_cache"
            );
            pump(12);
            let expanded_pills = {
                let st = ctrl.inner.state.borrow();
                assert!(st.overlay_cache.valid);
                cached_inline_code_pills_for_test(&st.overlay_cache)
            };
            assert_eq!(expanded_pills.len(), 2);
            assert!(
                expanded_pills[0].0 > shifted_pills[0].0,
                "active-line inline code x0 must shift right once opening backtick unfolds: folded={:?}, expanded={:?}",
                shifted_pills[0],
                expanded_pills[0]
            );
            assert!(
                expanded_pills[1].0 > shifted_pills[1].0,
                "second inline code pill x0 must shift right across 3 unfolded backticks: folded={:?}, expanded={:?}",
                shifted_pills[1],
                expanded_pills[1]
            );
            let cargo_s = doc[..doc.find("cargo test").unwrap()].chars().count() as i32;
            let cargo_e = cargo_s + "cargo test".chars().count() as i32;
            let (c0, _) = view.cursor_locations(Some(&buffer.iter_at_offset(cargo_s)));
            let (c1, _) = view.cursor_locations(Some(&buffer.iter_at_offset(cargo_e)));
            assert_eq!(
                (expanded_pills[0].0, expanded_pills[0].1),
                (c0.x(), c1.x()),
                "cached pill x-span must match cursor_locations with zero drift"
            );

            buffer.place_cursor(&buffer.iter_at_line(6).unwrap());
            assert!(!ctrl.inner.state.borrow().overlay_cache.valid);
            pump(12);
            let refolded_pills =
                cached_inline_code_pills_for_test(&ctrl.inner.state.borrow().overlay_cache);
            assert_eq!(
                refolded_pills[0].0, shifted_pills[0].0,
                "leaving active line must restore exact folded inline code x0"
            );

            // 3. set_owned_block_ranges 与块重排 queue_draw 均必须同步失效缓存
            ctrl.set_owned_block_ranges(vec![(0, 0)]);
            assert!(
                !ctrl.inner.state.borrow().overlay_cache.valid,
                "set_owned_block_ranges must synchronously invalidate overlay_cache"
            );
            pump(10);
            assert!(ctrl.inner.state.borrow().overlay_cache.valid);
            ctrl.queue_draw();
            assert!(
                !ctrl.inner.state.borrow().overlay_cache.valid,
                "queue_draw (block reposition) must synchronously invalidate overlay_cache"
            );
            pump(10);
            assert!(ctrl.inner.state.borrow().overlay_cache.valid);

            // 4. unmap（离开编辑态）与 map（重新切入编辑态）均必须失效旧缓存，严防首帧抢画旧坐标
            view.set_visible(false);
            pump(6);
            assert!(
                !ctrl.inner.state.borrow().overlay_cache.valid,
                "unmap must invalidate overlay_cache so re-entering edit mode never paints stale frame"
            );
            view.set_left_margin(48);
            view.set_right_margin(48);
            view.set_visible(true);
            assert!(
                !ctrl.inner.state.borrow().overlay_cache.valid,
                "first frame after map must keep cache invalid until idle resample completes"
            );
            pump(12);
            reset_overlay_paint_probes();
            let drew_after_map = {
                let st = ctrl.inner.state.borrow();
                assert!(st.overlay_cache.valid);
                assert_eq!(st.overlay_cache.layout_key.left_margin, 48);
                draw_live_preview_overlay_cached(
                    &overlay_area,
                    &cr,
                    820,
                    480,
                    &view,
                    &st.overlay_cache,
                    st.overlay_layout_gen,
                )
            };
            assert!(drew_after_map);
            assert_eq!(overlay_paint_layout_query_count(), 0);

            ctrl.teardown();
            win.close();
            while ctx.pending() {
                ctx.iteration(false);
            }
            eprintln!(
                "PASS [non-skipped]: l20a_overlay_cache_invalidation_prevents_stale_inline_code_jump"
            );
        },
    );
}
