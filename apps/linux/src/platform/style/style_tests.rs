// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use gtk4::prelude::*;

#[test]
fn base_css_has_zero_parse_errors() {
    run_on_gtk_test_thread("base_css_has_zero_parse_errors", || {
        let provider = gtk4::CssProvider::new();
        let errors = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let errors_cb = std::rc::Rc::clone(&errors);
        provider.connect_parsing_error(move |_, section, err| {
            errors_cb.borrow_mut().push(format!(
                "{}:{} - {}",
                section.start_location().lines() + 1,
                section.start_location().line_chars() + 1,
                err
            ));
        });
        assert!(
            !BASE_CSS.contains("@media") && !HIGH_CONTRAST_CSS.contains("@media"),
            "GTK 4.18 (Debian 13) does not support CSS @media rules; toggle HIGH_CONTRAST_CSS via StyleManager instead"
        );
        provider.load_from_string(BASE_CSS);
        assert!(
            errors.borrow().is_empty(),
            "BASE_CSS parse errors: {:?}",
            errors.borrow()
        );
        provider.load_from_string(HIGH_CONTRAST_CSS);
        assert!(
            errors.borrow().is_empty(),
            "HIGH_CONTRAST_CSS parse errors: {:?}",
            errors.borrow()
        );
        let approval_start = BASE_CSS
            .find(".hortus-agent-approval-card {")
            .expect("approval pending rule must exist");
        let approval_end = approval_start
            + BASE_CSS[approval_start..]
                .find('}')
                .expect("approval pending rule closing brace");
        let approval_rule = &BASE_CSS[approval_start..approval_end];
        assert!(approval_rule.contains("background-color: transparent;"));
        assert!(approval_rule.contains("border: none;"));
        assert!(approval_rule.contains("border-left: 1.5px solid alpha(@accent_color, 0.55);"));
        assert!(approval_rule.contains("border-radius: 0px;"));
        assert!(
            !approval_rule.contains("@warning_bg_color")
                && !approval_rule.contains("@warning_color"),
            "pending approval rule must not carry orange/yellow card fill or border"
        );
    });
}

#[test]
fn l25_format_typography_css_body_optional_priority_and_zero_parse_errors() {
    // 1. body_family == None 时不输出正文 font-family，与 1.3.0 逐像素一致
    let css_default = format_typography_css(15.0, None, "DejaVu Sans Mono");
    assert!(
        !css_default.contains(".hortus-table-cell-editor text { font-family:"),
        "None body_family must not emit body font-family rule"
    );
    assert!(css_default.contains("\"DejaVu Sans Mono\", monospace"));

    // 2. 指定正文字体与代码字体时：正文选择器完整、代码规则排在正文规则之后、且包含高优先级复合纯文本选择器
    let css_custom = format_typography_css(16.0, Some("Noto Serif CJK SC"), "JetBrains Mono");
    for body_sel in [
        ".hortus-note-view",
        ".hortus-note-view text",
        ".hortus-reading-view",
        ".hortus-reading-view text",
        ".hortus-embedded-reading-view",
        ".hortus-embedded-reading-view text",
        ".hortus-table-wrap",
        ".hortus-table-cell-text",
        ".hortus-table-cell-editor",
        ".hortus-table-cell-editor text",
    ] {
        assert!(
            css_custom.contains(body_sel),
            "missing body selector {body_sel} in CSS"
        );
    }
    for code_sel in [
        ".hortus-note-view.hortus-plain-text-view",
        ".hortus-note-view.hortus-plain-text-view text",
        ".hortus-reading-view.hortus-plain-text-view",
        ".hortus-reading-view.hortus-plain-text-view text",
        ".hortus-plain-text-view",
        ".hortus-plain-text-view text",
        ".hortus-code-view",
        ".hortus-code-view text",
        ".hortus-note-view .hortus-code-view",
        ".hortus-note-view .hortus-code-view text",
        ".hortus-code-lang",
        ".hortus-diff-hunk-header",
        ".hortus-diff-add",
        ".hortus-diff-del",
        ".hortus-diff-ctx",
        ".hortus-fallback-code",
        ".hortus-fallback-code text",
        ".hortus-math-inline-fallback",
        ".monospace",
    ] {
        assert!(
            css_custom.contains(code_sel),
            "missing code selector {code_sel} in CSS"
        );
    }
    let body_pos = css_custom
        .find("\"Noto Serif CJK SC\", sans-serif")
        .expect("body font rule");
    let code_pos = css_custom
        .find("\"JetBrains Mono\", monospace")
        .expect("code font rule");
    assert!(
        body_pos < code_pos,
        "code font rule must appear after body font rule"
    );
    // 严禁覆盖应用壳层 UI 选择器
    for chrome_sel in [
        ".hortus-col-topbar",
        ".hortus-tab-bar",
        ".hortus-sidebar-region",
        ".hortus-bottom-panel",
        ".hortus-terminal-surface",
    ] {
        assert!(
            !css_custom.contains(chrome_sel),
            "typography CSS must never touch app chrome selector {chrome_sel}"
        );
    }

    // 3. 通用别名与含引号/反斜杠/控制字符的特殊字体名均由 CssProvider 零报错解析
    crate::editor::live_preview::tests::run_on_gtk_test_thread(
        "l25_format_typography_css_body_optional_priority_and_zero_parse_errors",
        || {
            for (body_opt, code_fam) in [
                (None, "DejaVu Sans Mono"),
                (Some("Noto Serif CJK SC"), "DejaVu Sans Mono"),
                (Some("serif"), "monospace"),
                (Some("sans-serif"), "Quote \"Mono\" \\ Font"),
                (Some("system-ui"), "DejaVu Sans Mono"),
                (
                    Some("Body \"Quote\" \\ \n\tName"),
                    "Code \"Quote\" \\ \rName",
                ),
            ] {
                let css = format_typography_css(15.0, body_opt, code_fam);
                let provider = gtk4::CssProvider::new();
                let errs = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
                let errs_cb = std::rc::Rc::clone(&errs);
                provider.connect_parsing_error(move |_, sec, err| {
                    errs_cb.borrow_mut().push(format!(
                        "{}:{} - {}",
                        sec.start_location().lines() + 1,
                        sec.start_location().line_chars() + 1,
                        err
                    ));
                });
                provider.load_from_string(&css);
                assert!(
                    errs.borrow().is_empty(),
                    "typography CSS parse errors for body={body_opt:?}, code={code_fam:?}: {:?}",
                    errs.borrow()
                );
            }
        },
    );
}

#[test]
fn tag_table_switches_between_light_and_dark_themes() {
    run_on_gtk_test_thread("tag_table_switches_between_light_and_dark_themes", || {
        let table = create_tag_table_for_theme(false);
        let light_link = table.lookup("link").unwrap().foreground_rgba().unwrap();
        let light_callout_title = table
            .lookup("callout_title_note")
            .unwrap()
            .foreground_rgba()
            .unwrap();
        assert!(
            table
                .lookup("callout_block")
                .unwrap()
                .paragraph_background_rgba()
                .is_none(),
            "callout_block must not carry rectangular paragraph_background_rgba"
        );
        apply_tag_table_theme(&table, true);
        let dark_link = table.lookup("link").unwrap().foreground_rgba().unwrap();
        let dark_callout_title = table
            .lookup("callout_title_note")
            .unwrap()
            .foreground_rgba()
            .unwrap();
        assert_ne!(light_link, dark_link);
        assert_ne!(light_callout_title, dark_callout_title);
        assert_eq!(dark_link, palette_for_theme(true).link);
    });
}

#[test]
fn link_priority_beats_quote_and_callout_and_edit_clears_margins() {
    run_on_gtk_test_thread(
        "link_priority_beats_quote_and_callout_and_edit_clears_margins",
        || {
            for is_dark in [false, true] {
                let read_tbl = create_tag_table_for_mode(is_dark, true);
                let edit_tbl = create_tag_table_for_mode(is_dark, false);

                for tbl in [&read_tbl, &edit_tbl] {
                    let link = tbl.lookup("link").unwrap();
                    let unresolved = tbl.lookup("unresolved_link").unwrap();
                    let quote = tbl.lookup("quote").unwrap();
                    let quote_block = tbl.lookup("quote_block").unwrap();
                    let callout_block = tbl.lookup("callout_block").unwrap();
                    assert!(link.priority() > quote.priority());
                    assert!(link.priority() > quote_block.priority());
                    assert!(link.priority() > callout_block.priority());
                    assert!(unresolved.priority() > quote_block.priority());
                    assert!(unresolved.priority() > callout_block.priority());
                }

                let read_callout = read_tbl.lookup("callout_block").unwrap();
                let read_quote = read_tbl.lookup("quote_block").unwrap();
                assert!(read_callout.property::<bool>("left-margin-set"));
                assert_eq!(read_callout.left_margin(), 16);
                assert_eq!(read_callout.right_margin(), 12);
                assert_eq!(read_callout.pixels_above_lines(), 8);
                assert_eq!(read_callout.pixels_below_lines(), 0);
                assert!(read_quote.property::<bool>("left-margin-set"));
                assert_eq!(read_quote.left_margin(), 18);
                assert_eq!(read_quote.pixels_above_lines(), 8);
                assert_eq!(read_quote.pixels_below_lines(), 0);

                let edit_callout = edit_tbl.lookup("callout_block").unwrap();
                let edit_quote = edit_tbl.lookup("quote_block").unwrap();
                assert!(edit_callout.property::<bool>("left-margin-set"));
                assert!(edit_callout.property::<bool>("right-margin-set"));
                assert!(edit_callout.is_accumulative_margin());
                assert_eq!(edit_callout.left_margin(), 16);
                assert_eq!(edit_callout.right_margin(), 12);
                assert_eq!(edit_callout.pixels_above_lines(), 8);
                assert_eq!(edit_callout.pixels_below_lines(), 0);
                assert!(edit_quote.property::<bool>("left-margin-set"));
                assert!(edit_quote.is_accumulative_margin());
                assert_eq!(edit_quote.left_margin(), 18);
                assert_eq!(edit_quote.pixels_above_lines(), 8);
                assert_eq!(edit_quote.pixels_below_lines(), 0);
                let edit_first = edit_tbl.lookup("first_line_no_top_pad").unwrap();
                assert!(!edit_first.property::<bool>("left-margin-set"));
                assert!(!edit_first.property::<bool>("right-margin-set"));
                assert!(edit_first.priority() > edit_tbl.lookup("h1").unwrap().priority());
                // 升级 F03 护栏：编辑态全表凡启用 left/right_margin 的标签必须同时 accumulative_margin == true
                edit_tbl.foreach(|tag| {
                    let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                    if tag.property::<bool>("left-margin-set")
                        || tag.property::<bool>("right-margin-set")
                    {
                        assert!(
                            tag.is_accumulative_margin(),
                            "F03 violation: edit tag '{name}' set non-accumulative margin"
                        );
                    }
                });
            }
        },
    );
}

#[test]
fn accent_and_high_contrast_drive_tag_table_sync_and_keep_find_distinct() {
    run_on_gtk_test_thread(
        "accent_and_high_contrast_drive_tag_table_sync_and_keep_find_distinct",
        || {
            let blue = gdk::RGBA::new(0.208, 0.518, 0.894, 1.0);
            let orange = gdk::RGBA::new(0.902, 0.380, 0.0, 1.0);
            let table = create_tag_table_for_mode(true, false);

            apply_tag_table_theme_with(&table, true, blue, false);
            let link_blue = table.lookup("link").unwrap().foreground_rgba().unwrap();
            assert_eq!(
                table.lookup("link").unwrap().underline(),
                pango::Underline::None,
                "standard mode links should omit heavy default underline"
            );
            assert!(
                table
                    .lookup("callout_block")
                    .unwrap()
                    .paragraph_background_rgba()
                    .is_none(),
                "callout_block uses rounded Cairo card instead of rectangular paragraph background"
            );
            let task_blue = table.lookup("task").unwrap().foreground_rgba().unwrap();
            let codeblock_bg = table
                .lookup("codeblock")
                .unwrap()
                .paragraph_background_rgba()
                .unwrap();
            assert!(codeblock_bg.alpha() > 0.0);

            apply_tag_table_theme_with(&table, true, orange, false);
            let link_orange = table.lookup("link").unwrap().foreground_rgba().unwrap();
            let task_orange = table.lookup("task").unwrap().foreground_rgba().unwrap();
            let unresolved = table
                .lookup("unresolved_link")
                .unwrap()
                .foreground_rgba()
                .unwrap();
            let find_match = table
                .lookup("find_match")
                .unwrap()
                .background_rgba()
                .unwrap();
            let find_current = table
                .lookup("find_current")
                .unwrap()
                .background_rgba()
                .unwrap();

            assert_ne!(link_blue, link_orange);
            assert_ne!(task_blue, task_orange);
            assert_ne!(link_orange, unresolved);
            assert_ne!(find_match, find_current);

            let dark_bg = gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0);
            assert!(contrast_ratio(&link_orange, &dark_bg) >= 4.5);

            apply_tag_table_theme_with(&table, true, blue, true);
            let link_hc = table.lookup("link").unwrap().foreground_rgba().unwrap();
            assert!(contrast_ratio(&link_hc, &dark_bg) >= 6.5);
            assert_eq!(
                table.lookup("link").unwrap().underline(),
                pango::Underline::Single,
                "high contrast mode must restore crisp link underline"
            );
            assert_eq!(
                table.lookup("unresolved_link").unwrap().underline(),
                pango::Underline::Single
            );
        },
    );
}

#[test]
fn edit_codeblock_contrast_and_zero_margins_hold() {
    run_on_gtk_test_thread("edit_codeblock_contrast_and_zero_margins_hold", || {
        let dark = palette_for_theme_with(true, DEFAULT_ACCENT_RGBA, false);
        let dark_hc = palette_for_theme_with(true, DEFAULT_ACCENT_RGBA, true);
        let light = palette_for_theme_with(false, DEFAULT_ACCENT_RGBA, false);
        let light_hc = palette_for_theme_with(false, DEFAULT_ACCENT_RGBA, true);

        assert!((0.085..=0.10).contains(&dark.codeblock_bg.alpha()));
        assert!(dark_hc.codeblock_bg.alpha() > dark.codeblock_bg.alpha());
        assert!((0.055..=0.068).contains(&light.codeblock_bg.alpha()));
        assert!(light_hc.codeblock_bg.alpha() > light.codeblock_bg.alpha());

        for is_dark in [false, true] {
            let edit_tbl = create_tag_table_for_mode(is_dark, false);
            let cb = edit_tbl.lookup("codeblock").unwrap();
            let inline = edit_tbl.lookup("code").unwrap();
            assert!((cb.scale() - 0.95).abs() < 1e-6);
            assert!((inline.scale() - 0.94).abs() < 1e-6);
            assert!(
                inline.background_rgba().is_none(),
                "inline code uses compact Cairo pill instead of full line-height background_rgba"
            );
            assert!(!cb.property::<bool>("left-margin-set"));
            assert!(!cb.property::<bool>("right-margin-set"));
            assert!(!inline.property::<bool>("left-margin-set"));
            assert!(!inline.property::<bool>("right-margin-set"));
        }
    });
}

#[test]
fn base_css_preserves_split_section_order_and_high_contrast_non_empty() {
    let topbar = BASE_CSS
        .find(".hortus-col-topbar")
        .expect(".hortus-col-topbar must exist in BASE_CSS");
    let settings = BASE_CSS
        .find(".hortus-settings-default-pill")
        .expect(".hortus-settings-default-pill must exist in BASE_CSS");
    let agent = BASE_CSS
        .find(".hortus-agent-topbar")
        .expect(".hortus-agent-topbar must exist in BASE_CSS");
    let format_toolbar = BASE_CSS
        .find(".hortus-format-toolbar")
        .expect(".hortus-format-toolbar must exist in BASE_CSS");
    assert!(
        topbar < settings && settings < agent && agent < format_toolbar,
        "split BASE_CSS section order regressed: {topbar}, {settings}, {agent}, {format_toolbar}"
    );
    assert!(
        !HIGH_CONTRAST_CSS.trim().is_empty(),
        "HIGH_CONTRAST_CSS must not be empty"
    );
}
