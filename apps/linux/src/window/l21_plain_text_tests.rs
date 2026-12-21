// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L21 窗口级专项回归测试：
//! 1. 7 种伴随纯文本文件树准入、Adwaita 图标区分、Quick Open / 全文搜索 / 知识图谱零污染、
//!    超 4 MiB 安全拦截本地化、`ChangesPanel` 一键打开与新建/重命名语义；
//! 2. 双态等宽排版、OKLCH 词法高亮与主题刷新、128 KiB / 16 KiB 降级护栏、
//!    零 Undo 污染、`Ctrl+E` 与双击正文零跳动保锚及保存落盘；
//! 3. Markdown 专属交互严格豁免（Live Preview/块覆盖层、源码模式、`[[` 补全、列表续写、任务/对齐表格、空大纲）。

use crate::editor::l19a_xtest_helper::{GtkLogGuard, XTestClient};
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::files::vault_tree::tree_icon_name_for_entry;
use crate::i18n::{Key, Lang, localize_core_error_for, tr};
use crate::platform::READING_COLUMN_MAX_WIDTH;
use crate::platform::plain_text::PLAIN_TEXT_SYNTAX_TAG_NAMES;
use crate::reading::surface::ReadingSegment;
use crate::window::audit_l17b_lifecycle_tests::{TestWindowHarness, pump_ms, pump_until};
use crate::window::l19b_reading_dblclick_tests::{
    current_edit_cursor_line_text, find_text_point_for_substring, scroll_reading_widget_into_middle,
};
use gtk4::gdk;
use gtk4::gio;
use gtk4::graphene;
use gtk4::prelude::*;
use hortus_ffi::{
    ReviewCounts, ReviewEntryInfo, ReviewMetadata, SaveChoice, SearchCancellation,
    SessionReviewSummary,
};
use libadwaita as adw;
use std::collections::HashMap;

fn collect_all_labels(root: &gtk4::Widget, out: &mut Vec<String>) {
    if let Ok(lbl) = root.clone().downcast::<gtk4::Label>() {
        out.push(lbl.text().to_string());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        collect_all_labels(&c, out);
        child = c.next_sibling();
    }
}

fn collect_tree_row_icons(root: &gtk4::Widget, out: &mut Vec<(String, Option<String>)>) {
    if let Ok(bx) = root.clone().downcast::<gtk4::Box>()
        && let Some(icon) = bx.first_child().and_downcast::<gtk4::Image>()
        && icon.has_css_class("hortus-tree-icon")
        && let Some(label) = icon.next_sibling().and_downcast::<gtk4::Label>()
    {
        out.push((
            label.text().to_string(),
            icon.icon_name().map(|s| s.to_string()),
        ));
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        collect_tree_row_icons(&c, out);
        child = c.next_sibling();
    }
}

fn buffer_has_any_tag(buf: &gtk4::TextBuffer, names: &[&str]) -> bool {
    let table = buf.tag_table();
    let tags: Vec<gtk4::TextTag> = names.iter().filter_map(|n| table.lookup(n)).collect();
    if tags.is_empty() {
        return false;
    }
    let mut it = buf.start_iter();
    loop {
        if tags.iter().any(|t| it.has_tag(t)) {
            return true;
        }
        if !it.forward_char() {
            break;
        }
    }
    false
}

fn collect_changes_open_buttons(entries_box: &gtk4::Box) -> HashMap<String, gtk4::Button> {
    let mut open_btns = HashMap::new();
    let mut row_opt = entries_box.first_child();
    while let Some(row_w) = row_opt {
        if let Ok(row_box) = row_w.clone().downcast::<gtk4::Box>() {
            let (mut id_text, mut doc_open) = (None, None);
            let mut child_opt = row_box.first_child();
            while let Some(cw) = child_opt {
                if let Ok(btn) = cw.clone().downcast::<gtk4::Button>() {
                    if btn.icon_name().as_deref() == Some("document-open-symbolic") {
                        doc_open = Some(btn);
                    } else if let Some(lbl) = btn.label() {
                        id_text = Some(lbl.to_string());
                    }
                }
                child_opt = cw.next_sibling();
            }
            if let (Some(id), Some(btn)) = (id_text, doc_open) {
                open_btns.insert(id, btn);
            }
        }
        row_opt = row_w.next_sibling();
    }
    open_btns
}

fn make_changes_summary(vault: &std::path::Path, entries: &[(&str, bool)]) -> SessionReviewSummary {
    let meta = ReviewMetadata {
        kind: "file".into(),
        size: 16,
        mode: 0o644,
        modified_ms: Some(1),
        link: None,
    };
    SessionReviewSummary {
        session_id: "s-l21".into(),
        vault: vault.to_string_lossy().into_owned(),
        state: "exited".into(),
        snapshot_at_ms: 1,
        counts: ReviewCounts {
            added: 0,
            modified: entries.len() as u64,
            deleted: 0,
            renamed: 0,
            type_changed: 0,
        },
        elapsed_ms: 1,
        entries: entries
            .iter()
            .map(|&(id, text)| ReviewEntryInfo {
                id: id.into(),
                old_path: Some(id.into()),
                new_path: Some(id.into()),
                change: "modified".into(),
                before: Some(meta.clone()),
                after: Some(meta.clone()),
                text,
                content_identical: false,
                before_digest: Some("a".into()),
                after_digest: Some("b".into()),
            })
            .collect(),
    }
}

fn buf_text(buf: &gtk4::TextBuffer) -> String {
    buf.text(&buf.start_iter(), &buf.end_iter(), false)
        .to_string()
}

fn tab_rebuilds(h: &TestWindowHarness, path: &str) -> u32 {
    h.win
        .inner
        .state
        .borrow()
        .tabs
        .get(path)
        .map_or(0, |t| t.surface_rebuilds)
}

fn wait_tab_mode(h: &TestWindowHarness, path: &str, want_editing: bool) {
    assert!(
        pump_until(3000, || {
            h.win
                .inner
                .state
                .borrow()
                .tabs
                .get(path)
                .is_some_and(|t| t.editing == want_editing && (want_editing || t.reading_loaded))
        }),
        "tab {path} did not reach editing={want_editing}"
    );
}

fn wait_tab_loaded(h: &TestWindowHarness, path: &str) {
    assert!(
        pump_until(5000, || {
            h.win
                .inner
                .state
                .borrow()
                .tabs
                .get(path)
                .is_some_and(|t| t.reading_loaded && t.source_loaded)
        }),
        "tab {path} did not finish loading"
    );
}

#[test]
fn l21_01_file_tree_icons_search_quick_open_too_large_changes_create_rename() {
    run_on_gtk_test_thread(
        "l21_01_file_tree_icons_search_quick_open_too_large_changes_create_rename",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(vault.join("sub")).unwrap();

            let supported_files = [
                ("guide.md", "# Guide Heading\n\nBody with #real_tag.\n"),
                ("diagram.mmd", "flowchart LR\n  A --> B\n"),
                (
                    "roadmap.yaml",
                    "# YAML comment must not become title\nname: \"hortus\"\nsearch_token: alpha_yaml_needle\nref: \"[[guide]] #fake_yaml_tag\"\n",
                ),
                ("config.yml", "mode: native\n"),
                ("settings.toml", "[agent]\nname = \"hortus\"\n"),
                (
                    "data.json",
                    "{\"service\": \"hortus\", \"enabled\": true}\n",
                ),
                (
                    "notes.txt",
                    "# Not a heading\nPlain text needle_txt_token\n[[guide]] #fake_txt_tag\n",
                ),
                ("table.csv", "name,score\nhortus,100\n"),
                ("grid.tsv", "col1\tcol2\nval1\tval2\n"),
            ];
            for (name, body) in supported_files {
                std::fs::write(vault.join(name), body).unwrap();
            }
            for rejected in ["script.py", "main.rs", "app.log", ".env", ".hidden.yaml"] {
                std::fs::write(vault.join(rejected), "ignored\n").unwrap();
            }
            let huge_content = "x".repeat(4 * 1024 * 1024 + 64);
            std::fs::write(vault.join("huge.txt"), &huge_content).unwrap();

            assert_eq!(
                localize_core_error_for(Lang::En, "vault.file_too_large"),
                "This text file exceeds the 4 MB size limit"
            );
            assert_eq!(
                localize_core_error_for(Lang::ZhHans, "vault.file_too_large"),
                "该文本文件超过 4 MB 大小限制"
            );

            let vault_arg = vault.clone();
            TestWindowHarness::run_with_vault(&vault_arg, move |h| {
                // 1. Adwaita 图标主题覆盖验证
                let display = gdk::Display::default().expect("default display");
                let icon_theme = gtk4::IconTheme::for_display(&display);
                for icon_name in [
                    "folder-symbolic",
                    "x-office-document-symbolic",
                    "document-properties-symbolic",
                    "text-x-generic-symbolic",
                ] {
                    assert!(
                        icon_theme.has_icon(icon_name),
                        "Adwaita icon theme must contain {icon_name}"
                    );
                }

                // 2. 文件树准入 7 种伴随后缀，排除非受支持后缀、隐藏文件与超 4 MiB 文件
                let entries = h.win.inner.panels().vault_tree.test_entry_paths();
                for (name, _) in supported_files {
                    assert!(entries.iter().any(|p| p == name), "missing {name}");
                }
                for rejected in [
                    "script.py",
                    "main.rs",
                    "app.log",
                    ".env",
                    ".hidden.yaml",
                    "huge.txt",
                ] {
                    assert!(
                        !entries.iter().any(|p| p == rejected),
                        "unexpected {rejected}"
                    );
                }

                for (path, is_dir, expected) in [
                    ("sub", true, "folder-symbolic"),
                    ("guide.md", false, "x-office-document-symbolic"),
                    ("roadmap.yaml", false, "document-properties-symbolic"),
                    ("settings.toml", false, "document-properties-symbolic"),
                    ("data.json", false, "document-properties-symbolic"),
                    ("notes.txt", false, "text-x-generic-symbolic"),
                    ("table.csv", false, "text-x-generic-symbolic"),
                    ("grid.tsv", false, "text-x-generic-symbolic"),
                ] {
                    assert_eq!(tree_icon_name_for_entry(path, is_dir), expected);
                }

                pump_ms(120);
                let mut rendered_icons = Vec::new();
                collect_tree_row_icons(
                    h.win.inner.panels().vault_tree.widget().upcast_ref(),
                    &mut rendered_icons,
                );
                let icon_of = |name: &str| {
                    rendered_icons
                        .iter()
                        .find(|(n, _)| n == name)
                        .and_then(|(_, ic)| ic.clone())
                };
                assert_eq!(
                    icon_of("guide.md").as_deref(),
                    Some("x-office-document-symbolic")
                );
                assert_eq!(
                    icon_of("roadmap.yaml").as_deref(),
                    Some("document-properties-symbolic")
                );
                assert_eq!(
                    icon_of("notes.txt").as_deref(),
                    Some("text-x-generic-symbolic")
                );

                // 3. Quick Open、全文搜索命中且标题固定文件名，标签/反链零污染
                let handle = h.win.inner.state.borrow().vault_handle().unwrap();
                assert!(pump_until(4000, || {
                    !handle.quick_open("roadmap".into(), 10).is_empty()
                        && !handle
                            .search("alpha_yaml_needle".into(), 5, SearchCancellation::new())
                            .is_empty()
                }));
                let yaml_hit = handle
                    .quick_open("roadmap".into(), 10)
                    .into_iter()
                    .find(|hit| hit.path == "roadmap.yaml")
                    .expect("Quick Open must find roadmap.yaml");
                assert_eq!(yaml_hit.title, "roadmap.yaml");

                let txt_hits =
                    handle.search("needle_txt_token".into(), 5, SearchCancellation::new());
                let txt_hit = txt_hits
                    .iter()
                    .find(|r| r.path == "notes.txt")
                    .expect("full-text search must hit notes.txt");
                assert_eq!(txt_hit.title, "notes.txt");

                let tags = handle.tags();
                assert!(tags.iter().any(|t| t.tag == "real_tag"));
                assert!(
                    !tags
                        .iter()
                        .any(|t| t.tag == "fake_yaml_tag" || t.tag == "fake_txt_tag")
                );
                let backlinks = handle.backlinks("guide.md".into());
                assert!(
                    !backlinks
                        .iter()
                        .any(|b| b.source == "roadmap.yaml" || b.source == "notes.txt")
                );

                // 4. 超 4 MiB 安全拦截并显示本地化错误提示，磁盘原文件完好
                h.win.inner.open_note_at("huge.txt", None);
                wait_tab_loaded(&h, "huge.txt");
                let huge_err_text = {
                    let st = h.win.inner.state.borrow();
                    let tab = st.tabs.get("huge.txt").unwrap();
                    assert!(!tab.edit_view.is_editable());
                    let mut labels = Vec::new();
                    collect_all_labels(tab.reading_slot.upcast_ref(), &mut labels);
                    labels.join("\n")
                };
                assert!(huge_err_text.contains(tr(Key::ErrVaultFileTooLarge)));
                assert_eq!(
                    std::fs::metadata(vault.join("huge.txt")).unwrap().len(),
                    huge_content.len() as u64
                );

                // 5. ChangesPanel 支持打开修改过的 .yaml/.json/.txt，拒绝 .py/.png
                let summary = make_changes_summary(
                    &vault,
                    &[
                        ("roadmap.yaml", true),
                        ("data.json", true),
                        ("notes.txt", true),
                        ("script.py", true),
                        ("image.png", false),
                    ],
                );
                h.win
                    .inner
                    .panels()
                    .changes_panel
                    .test_render_summary(summary);
                let open_btns = collect_changes_open_buttons(
                    &h.win.inner.panels().changes_panel.test_entries_box(),
                );
                for allowed in ["roadmap.yaml", "data.json", "notes.txt"] {
                    assert!(open_btns.contains_key(allowed), "missing {allowed}");
                }
                for denied in ["script.py", "image.png"] {
                    assert!(!open_btns.contains_key(denied), "allowed {denied}");
                }
                open_btns["roadmap.yaml"].emit_clicked();
                wait_tab_loaded(&h, "roadmap.yaml");
                assert_eq!(
                    h.win.inner.active_tab_path().as_deref(),
                    Some("roadmap.yaml")
                );

                // 6. 带伴随后缀新建保留原后缀，无后缀补 .md
                for (input, expected) in [
                    ("fresh.yaml", "fresh.yaml"),
                    ("memo.txt", "memo.txt"),
                    ("plain_note", "plain_note.md"),
                ] {
                    assert_eq!(
                        handle
                            .create_note(String::new(), input.into())
                            .unwrap()
                            .path,
                        expected
                    );
                }

                // 7. 重命名 PlainText 遵循内核空计划，不改写双链
                let rename_plan =
                    handle.plan_rename_links("roadmap.yaml".into(), "roadmap-v2.yaml".into());
                assert_eq!(rename_plan.affected_notes, 0);
                assert_eq!(rename_plan.total_rewrites, 0);
                h.win
                    .inner
                    .perform_rename("roadmap.yaml", "roadmap-v2.yaml", true, false);
                assert!(pump_until(4000, || {
                    h.win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .contains_key("roadmap-v2.yaml")
                        && !h.win.inner.state.borrow().files_busy
                }));
                let last_op = h.win.inner.state.borrow().last_file_op.clone().unwrap();
                assert_eq!(last_op["new"], "roadmap-v2.yaml");
                assert_eq!(last_op["update_links"], false);
                assert_eq!(last_op["rewrites"], 0);

                h.cleanup();
            });

            log_guard.assert_zero_warnings("l21_01");
        },
    );
}

#[test]
fn l21_02_dual_mode_monospace_syntax_highlight_guardrails_undo_dblclick_save() {
    run_on_gtk_test_thread(
        "l21_02_dual_mode_monospace_syntax_highlight_guardrails_undo_dblclick_save",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();

            let mut lines = vec![
                "# YAML comment must stay literal".to_string(),
                "title: \"**not bold** $x^2$ [[guide]]\"".to_string(),
                "enabled: true".to_string(),
                "retries: 3".to_string(),
            ];
            for i in 1..=70 {
                lines.push(format!("item_{i}: \"value_{i}\""));
            }
            let yaml_body = format!("{}\n", lines.join("\n"));
            std::fs::write(vault.join("roadmap.yaml"), &yaml_body).unwrap();
            std::fs::write(
                vault.join("notes.txt"),
                "# Literal hash\n- [ ] Literal box\n[[NotALink]]\n",
            )
            .unwrap();
            std::fs::write(vault.join("big.yaml"), "key: \"value\"\n".repeat(11_000)).unwrap();
            let minified_json = format!("{{\"items\":[{}]}}", vec!["{\"k\":1}"; 2500].join(","));
            std::fs::write(vault.join("minified.json"), &minified_json).unwrap();

            let vault_arg = vault.clone();
            TestWindowHarness::run_with_vault(&vault_arg, move |h| {
                h.win.inner.open_note_at("roadmap.yaml", None);
                wait_tab_loaded(&h, "roadmap.yaml");
                pump_ms(120);

                // 1. 阅读态与编辑态统一 920px 居中列宽、等宽排版与 OKLCH 词法高亮
                let reading_buf = {
                    let st = h.win.inner.state.borrow();
                    let tab = st.tabs.get("roadmap.yaml").unwrap();
                    assert!(!tab.editing);
                    assert_eq!(
                        tab.reading_viewport.max_content_width(),
                        Some(READING_COLUMN_MAX_WIDTH)
                    );
                    let surface = tab.reading.as_ref().unwrap();
                    assert_eq!(surface.segments.len(), 1);
                    let ReadingSegment::Text(seg) = &surface.segments[0] else {
                        panic!("expected plain text segment");
                    };
                    assert!(seg.view.has_css_class("hortus-plain-text-view"));
                    assert_eq!(seg.view.pixels_above_lines(), 0);
                    assert_eq!(seg.view.pixels_below_lines(), 0);
                    assert_eq!(
                        seg.buffer
                            .text(&seg.buffer.start_iter(), &seg.buffer.end_iter(), false),
                        yaml_body
                    );
                    assert!(buffer_has_any_tag(
                        &seg.buffer,
                        &PLAIN_TEXT_SYNTAX_TAG_NAMES
                    ));
                    assert!(tab.edit_view.has_css_class("hortus-plain-text-view"));
                    assert_eq!(tab.edit_view.pixels_above_lines(), 0);
                    assert_eq!(tab.edit_view.pixels_below_lines(), 0);
                    assert!(buffer_has_any_tag(
                        &tab.edit_buffer,
                        &PLAIN_TEXT_SYNTAX_TAG_NAMES
                    ));
                    seg.buffer.clone()
                };

                // 2. 主题切换实时刷新词法高亮颜色
                let syn_kw_color = |buf: &gtk4::TextBuffer| {
                    buf.tag_table()
                        .lookup("syn_keyword")
                        .unwrap()
                        .foreground_rgba()
                };
                let style_mgr = adw::StyleManager::default();
                style_mgr.set_color_scheme(adw::ColorScheme::ForceLight);
                pump_ms(120);
                let edit_buf_ref = h.win.inner.state.borrow().tabs["roadmap.yaml"]
                    .edit_buffer
                    .clone();
                let light_edit_kw = syn_kw_color(&edit_buf_ref);
                assert_eq!(syn_kw_color(&reading_buf), light_edit_kw);

                let rb_dark = tab_rebuilds(&h, "roadmap.yaml");
                style_mgr.set_color_scheme(adw::ColorScheme::ForceDark);
                assert!(pump_until(3000, || tab_rebuilds(&h, "roadmap.yaml") > rb_dark));
                assert_ne!(light_edit_kw, syn_kw_color(&edit_buf_ref));

                let rb_light = tab_rebuilds(&h, "roadmap.yaml");
                style_mgr.set_color_scheme(adw::ColorScheme::ForceLight);
                assert!(pump_until(3000, || tab_rebuilds(&h, "roadmap.yaml") > rb_light));
                pump_ms(160);

                // 3. 滚到中段双击正文零跳动切编辑态并精准落光标
                let (reading_tv, reading_buf, reading_scrolled) = {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["roadmap.yaml"];
                    let ReadingSegment::Text(seg) = &tab.reading.as_ref().unwrap().segments[0]
                    else {
                        panic!("expected plain text segment");
                    };
                    (
                        seg.view.clone(),
                        seg.buffer.clone(),
                        tab.reading_scrolled.clone(),
                    )
                };
                let needle = "item_40: \"value_40\"";
                let (lx, ly) =
                    find_text_point_for_substring(&reading_tv, &reading_buf, needle).unwrap();
                scroll_reading_widget_into_middle(&reading_scrolled, reading_tv.upcast_ref(), ly);
                pump_ms(120);
                let before_vp_y = f64::from(
                    reading_tv
                        .compute_point(&reading_scrolled, &graphene::Point::new(lx, ly))
                        .unwrap()
                        .y(),
                );
                let mut xtest = XTestClient::connect();
                let (rx, ry) = xtest.widget_point_to_root(&reading_tv, lx, ly);
                xtest.double_click_at(rx, ry, pump_ms);
                wait_tab_mode(&h, "roadmap.yaml", true);
                pump_ms(220);

                let (_, _, cursor_line) = current_edit_cursor_line_text(&h, "roadmap.yaml");
                assert!(cursor_line.contains("item_40"), "got: {cursor_line}");
                let after_vp_y = {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["roadmap.yaml"];
                    let it = tab.edit_buffer.iter_at_mark(&tab.edit_buffer.get_insert());
                    let rect = tab.edit_view.iter_location(&it);
                    let (_, wy) = tab.edit_view.buffer_to_window_coords(
                        gtk4::TextWindowType::Widget,
                        rect.x(),
                        rect.y() + rect.height() / 2,
                    );
                    f64::from(
                        tab.edit_view
                            .compute_point(
                                &tab.edit_scrolled,
                                &graphene::Point::new(0.0, wy as f32),
                            )
                            .unwrap()
                            .y(),
                    )
                };
                assert!(
                    (after_vp_y - before_vp_y).abs() <= 4.0,
                    "double-click jump too large: before={before_vp_y}, after={after_vp_y}"
                );

                // 4. 编辑态输入刷新高亮、不污染 Undo/Redo 并保存落盘
                let (edit_buf, edit_state) = {
                    let st = h.win.inner.state.borrow();
                    let tab = &st.tabs["roadmap.yaml"];
                    (tab.edit_buffer.clone(), tab.edit_state.clone())
                };
                let restyles_before = edit_state.borrow().restyles;
                let mut end = edit_buf.end_iter();
                edit_buf.begin_user_action();
                edit_buf.insert(&mut end, "extra_key: 99\n");
                edit_buf.end_user_action();
                assert!(pump_until(2000, || edit_state.borrow().restyles > restyles_before));
                assert!(buffer_has_any_tag(&edit_buf, &PLAIN_TEXT_SYNTAX_TAG_NAMES));
                assert!(edit_buf.can_undo());
                edit_buf.undo();
                pump_ms(60);
                assert!(!buf_text(&edit_buf).contains("extra_key: 99"));
                edit_buf.redo();
                pump_ms(60);
                assert!(buf_text(&edit_buf).contains("extra_key: 99"));

                h.win
                    .inner
                    .request_save("roadmap.yaml", SaveChoice::Normal, false);
                assert!(pump_until(3000, || !edit_state.borrow().dirty));
                assert!(
                    std::fs::read_to_string(vault.join("roadmap.yaml"))
                        .unwrap()
                        .contains("extra_key: 99")
                );

                // 5. Ctrl+E 双向切换稳定
                h.win.inner.switch_edit_mode();
                wait_tab_mode(&h, "roadmap.yaml", false);
                pump_ms(140);
                h.win.inner.switch_edit_mode();
                wait_tab_mode(&h, "roadmap.yaml", true);

                // 6. notes.txt / >128 KiB YAML / >16 KiB 单行 JSON 均纯净等宽零着色
                for fname in ["notes.txt", "big.yaml", "minified.json"] {
                    h.win.inner.open_note_at(fname, None);
                    wait_tab_loaded(&h, fname);
                    let st = h.win.inner.state.borrow();
                    let tab = st.tabs.get(fname).unwrap();
                    assert!(tab.edit_view.has_css_class("hortus-plain-text-view"));
                    assert!(!buffer_has_any_tag(
                        &tab.edit_buffer,
                        &PLAIN_TEXT_SYNTAX_TAG_NAMES
                    ));
                    let ReadingSegment::Text(seg) = &tab.reading.as_ref().unwrap().segments[0]
                    else {
                        panic!("expected plain text segment for {fname}");
                    };
                    assert!(!buffer_has_any_tag(
                        &seg.buffer,
                        &PLAIN_TEXT_SYNTAX_TAG_NAMES
                    ));
                }

                h.cleanup();
            });

            log_guard.assert_zero_warnings("l21_02");
        },
    );
}

#[test]
fn l21_03_markdown_interaction_exemptions_and_outline_empty() {
    run_on_gtk_test_thread(
        "l21_03_markdown_interaction_exemptions_and_outline_empty",
        || {
            let log_guard = GtkLogGuard::install();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();

            std::fs::write(vault.join("target.md"), "# Target Note\n\nBody.\n").unwrap();
            let yaml_sample = "# Comment line\nitems:\n  - plain dash\n  - [ ] task-like\ntable_like: |\n  | a | b |\n  | --- | --- |\n  | 1 | 2 |\n";
            std::fs::write(vault.join("roadmap.yaml"), yaml_sample).unwrap();
            std::fs::write(
                vault.join("notes.txt"),
                "# Not a heading\n- plain item\n- [ ] not a task\n",
            )
            .unwrap();

            let vault_arg = vault.clone();
            TestWindowHarness::run_with_vault(&vault_arg, move |h| {
                for fname in ["roadmap.yaml", "notes.txt"] {
                    h.open_note_in_edit_mode(fname);
                    pump_ms(120);

                    // 1. Live Preview 与块覆盖层关闭，零折叠标签，大纲为空态
                    {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get(fname).unwrap();
                        assert!(!tab.live_preview.is_enabled());
                        assert!(tab.live_preview_blocks.debug_snapshots().is_empty());
                        assert!(!buffer_has_any_tag(
                            &tab.edit_buffer,
                            &["live_hidden", "live_masked", "live_block_hidden"]
                        ));
                        assert!(tab.headings.is_empty());
                    }
                    let mut outline_labels = Vec::new();
                    collect_all_labels(h.win.inner.outline_box.upcast_ref(), &mut outline_labels);
                    assert!(outline_labels.iter().any(|t| t == tr(Key::OutlineEmpty)));

                    // 2. 源码模式按钮隐藏、action 禁用、Ctrl+/ 静默忽略
                    assert!(!h.win.inner.source_mode_toggle.is_visible());
                    let action = h
                        .win
                        .inner
                        .window
                        .lookup_action("toggle-source-mode")
                        .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
                        .unwrap();
                    assert!(!action.is_enabled());
                    assert_eq!(
                        h.win.inner.handle_source_mode_shortcut_capture(
                            gdk::Key::slash,
                            gdk::ModifierType::CONTROL_MASK,
                        ),
                        gtk4::glib::Propagation::Proceed
                    );
                    h.win.inner.toggle_source_mode();
                    assert!(
                        !h.win
                            .inner
                            .state
                            .borrow()
                            .tabs
                            .get(fname)
                            .unwrap()
                            .source_mode
                    );

                    // 3. 回车不触发 Markdown 列表续写
                    let (edit_view, edit_buf, completion) = {
                        let st = h.win.inner.state.borrow();
                        let tab = st.tabs.get(fname).unwrap();
                        (
                            tab.edit_view.clone(),
                            tab.edit_buffer.clone(),
                            tab.completion.clone(),
                        )
                    };
                    edit_view.grab_focus();
                    pump_ms(40);
                    let before_text = buf_text(&edit_buf);
                    let dash_needle = if fname == "roadmap.yaml" {
                        "- plain dash"
                    } else {
                        "- plain item"
                    };
                    let dash_pos = before_text.find(dash_needle).unwrap();
                    let dash_end_char =
                        before_text[..dash_pos + dash_needle.len()].chars().count() as i32;
                    edit_buf.place_cursor(&edit_buf.iter_at_offset(dash_end_char));
                    assert!(!h.win.inner.trigger_edit_return(fname));
                    assert_eq!(buf_text(&edit_buf), before_text);

                    // 4. perform_toggle_task / perform_toggle_task_at / perform_align_table 静默忽略
                    let task_char = before_text[..before_text.find("- [ ]").unwrap()]
                        .chars()
                        .count();
                    edit_buf.place_cursor(&edit_buf.iter_at_offset(task_char as i32));
                    assert!(!h.win.inner.perform_toggle_task_at(fname, task_char));
                    h.win.inner.perform_toggle_task();
                    if let Some(tbl_pos) = before_text.find("| a | b |") {
                        let tbl_char = before_text[..tbl_pos].chars().count() as i32;
                        edit_buf.place_cursor(&edit_buf.iter_at_offset(tbl_char));
                    }
                    h.win.inner.perform_align_table();
                    assert_eq!(buf_text(&edit_buf), before_text);

                    // 5. 输入 `[[` 与 `![[` 严禁弹出双链补全浮层
                    for trigger in ["[[tar", "![[tar"] {
                        let mut end = edit_buf.end_iter();
                        edit_buf.place_cursor(&end);
                        edit_buf.begin_user_action();
                        edit_buf.insert(&mut end, trigger);
                        edit_buf.end_user_action();
                        pump_ms(180);
                        assert!(!completion.is_popup_visible());
                        assert_eq!(completion.item_count(), 0);
                        edit_buf.undo();
                        pump_ms(40);
                    }
                }

                h.cleanup();
            });

            log_guard.assert_zero_warnings("l21_03");
        },
    );
}
