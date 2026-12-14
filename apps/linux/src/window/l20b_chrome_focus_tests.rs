// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L20b 专项回归测试：顶栏减负与视觉分组、左文件树去冗余标题、三栏顶线像素级对齐与侧栏标签芯片均衡。

use crate::core::{CliOptions, PanelRegion, StaticToolKind};
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::i18n::{Key, tr};
use crate::services::AppServices;
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use crate::window::shell::WindowInner;
use crate::window::sidebar_resize::DEFAULT_SIDEBAR_WIDTH;
use gtk4::gio;
use gtk4::prelude::*;
use hortus_ffi::WorkspaceCore;
use libadwaita as adw;
use std::rc::Rc;

fn find_descendants_matching(
    root: &gtk4::Widget,
    pred: &impl Fn(&gtk4::Widget) -> bool,
    out: &mut Vec<gtk4::Widget>,
) {
    if pred(root) {
        out.push(root.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        find_descendants_matching(&c, pred, out);
        child = c.next_sibling();
    }
}

fn run_isolated_window(
    app_id: &str,
    width: i32,
    height: i32,
    body: impl FnOnce(HortusWindow) + 'static,
) {
    let app = adw::Application::builder()
        .application_id(app_id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let body_slot = std::cell::RefCell::new(Some(body));
    let panic_slot: Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let panic_cb = Rc::clone(&panic_slot);

    app.connect_activate(move |app| {
        let Some(f) = body_slot.borrow_mut().take() else {
            return;
        };
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::platform::style::install_css();
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(
                vault.join("Alpha.md"),
                "# Alpha\n\nParagraph with [[Beta]].\n\n## Section\n\nDetails.\n",
            )
            .unwrap();
            std::fs::write(vault.join("Beta.md"), "# Beta\n\nSecond note.\n").unwrap();

            let core = WorkspaceCore::in_directories(
                tmp.path().join("cfg").to_string_lossy().into_owned(),
                tmp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap();
            let services = AppServices::init_for_test(core);
            let win = HortusWindow::new_with_services(
                app,
                CliOptions {
                    width: Some(width),
                    height: Some(height),
                    ..CliOptions::default()
                },
                Some(services),
            );
            win.present();
            win.inner.open_vault_path(vault);
            assert!(
                pump_until(4000, || win.inner.state.borrow().scan_complete),
                "vault scan should complete"
            );
            win.inner.open_note_at("Alpha.md", None);
            assert!(
                pump_until(4000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Alpha.md")
                        .is_some_and(|t| t.reading_loaded)
                        && win.inner.window.width() >= width - 40
                }),
                "Alpha.md should load and window should map"
            );
            pump_ms(140);
            f(win);
            drop(tmp);
        }));
        if let Err(payload) = res {
            *panic_cb.borrow_mut() = Some(payload);
        }
        app.quit();
    });
    let _ = app.run_with_args(&Vec::<String>::new());
    if let Some(payload) = panic_slot.borrow_mut().take() {
        std::panic::resume_unwind(payload);
    }
}

fn close_test_window(win: HortusWindow) {
    let weak = win.downgrade();
    let gtk_win = win.inner.window.clone();
    drop(win);
    gtk_win.close();
    drop(gtk_win);
    pump_ms(100);
    assert_eq!(
        weak.strong_count(),
        0,
        "HortusWindow leaked strong reference"
    );
}

fn measure_three_column_bottom_ys(inner: &Rc<WindowInner>) -> (f32, f32, f32) {
    let left_strip = inner
        .tool_dock
        .strip_bar_widget(PanelRegion::Left)
        .expect("left strip bar");
    let right_strip = inner
        .tool_dock
        .strip_bar_widget(PanelRegion::Right)
        .expect("right strip bar");
    let lb = left_strip
        .compute_bounds(&inner.window)
        .expect("left strip bounds");
    let cb = inner
        .tab_bar
        .compute_bounds(&inner.window)
        .expect("center tab bar bounds");
    let rb = right_strip
        .compute_bounds(&inner.window)
        .expect("right strip bounds");
    (
        lb.y() + lb.height(),
        cb.y() + cb.height(),
        rb.y() + rb.height(),
    )
}

#[derive(Debug)]
struct StripChipMetrics {
    text: String,
    label_visible: bool,
    label_width: i32,
    x: f32,
    width: f32,
    tooltip: Option<String>,
    selected: bool,
}

/// 读取指定侧栏标签条的可见宽度与每枚芯片的名称、标签、几何范围与提示文本。
fn measure_strip_chips(
    inner: &Rc<WindowInner>,
    region: PanelRegion,
) -> (f32, Vec<StripChipMetrics>) {
    let strip = inner
        .tool_dock
        .strip_bar_widget(region)
        .expect("strip bar");
    let scroll = strip
        .first_child()
        .and_downcast::<gtk4::ScrolledWindow>()
        .expect("first child of strip bar should be ScrolledWindow");
    let scroll_w = scroll.width() as f32;
    let mut tabs_boxes = Vec::new();
    find_descendants_matching(
        strip.upcast_ref(),
        &|w| w.has_css_class("hortus-tool-tabs-box"),
        &mut tabs_boxes,
    );
    assert_eq!(tabs_boxes.len(), 1);
    let mut chips = Vec::new();
    let mut c = tabs_boxes[0].first_child();
    while let Some(chip) = c {
        let bounds = chip.compute_bounds(&scroll).expect("chip bounds");
        let mut lbls = Vec::new();
        find_descendants_matching(&chip, &|w| w.is::<gtk4::Label>(), &mut lbls);
        let label = lbls[0].clone().downcast::<gtk4::Label>().unwrap();
        chips.push(StripChipMetrics {
            text: label.text().to_string(),
            label_visible: label.is_visible(),
            label_width: label.width(),
            x: bounds.x(),
            width: bounds.width(),
            tooltip: chip.tooltip_text().map(|t| t.to_string()),
            selected: chip.has_css_class("selected"),
        });
        c = chip.next_sibling();
    }
    (scroll_w, chips)
}

fn assert_chips_within_strip(
    tag: &str,
    region: PanelRegion,
    scroll_w: f32,
    chips: &[StripChipMetrics],
) {
    for chip in chips {
        assert!(
            chip.x >= -0.5 && chip.x + chip.width <= scroll_w + 0.5,
            "{tag}: chip `{}` overflows strip in {region:?}: x={} w={} scroll_w={scroll_w}",
            chip.text,
            chip.x,
            chip.width
        );
    }
    for pair in chips.windows(2) {
        assert!(
            pair[0].x + pair[0].width <= pair[1].x + 0.5,
            "{tag}: chips overlap or cross in {region:?}: `{}` ends at {}, `{}` starts at {}",
            pair[0].text,
            pair[0].x + pair[0].width,
            pair[1].text,
            pair[1].x
        );
    }
}

/// 默认 280px 侧栏：左栏 3 枚芯片全展；右栏 4 枚芯片零溢出，激活项 `Outline`
/// 保留完整标签，其余 3 项响应式收起为图标并保留悬停提示。
fn assert_default_strips(tag: &str, inner: &Rc<WindowInner>) {
    let (left_w, left) = measure_strip_chips(inner, PanelRegion::Left);
    assert_eq!(
        left.len(),
        3,
        "{tag}: expected 3 chips in Left, got {left:?}"
    );
    assert_chips_within_strip(tag, PanelRegion::Left, left_w, &left);
    assert!(
        left.iter().all(|c| c.label_visible && c.label_width > 0),
        "{tag}: default 280px sidebar in Left should show all 3 labels: {left:?}"
    );

    let (right_w, right) = measure_strip_chips(inner, PanelRegion::Right);
    assert_eq!(
        right.len(),
        4,
        "{tag}: expected 4 chips in Right, got {right:?}"
    );
    assert_chips_within_strip(tag, PanelRegion::Right, right_w, &right);
    let outline_title = tr(Key::ToolOutline);
    let active = right
        .iter()
        .find(|c| c.text == outline_title)
        .unwrap_or_else(|| panic!("{tag}: missing Outline chip in Right: {right:?}"));
    assert!(
        active.selected,
        "{tag}: Outline should be the active chip: {right:?}"
    );
    assert!(
        active.label_visible && active.label_width > 0,
        "{tag}: active Outline chip should keep its full label: {right:?}"
    );
    let collapsed: Vec<&StripChipMetrics> =
        right.iter().filter(|c| c.text != outline_title).collect();
    assert_eq!(
        collapsed.len(),
        3,
        "{tag}: expected 3 collapsed chips in Right, got {collapsed:?}"
    );
    for chip in collapsed {
        assert!(
            !chip.label_visible,
            "{tag}: chip `{}` should collapse to an icon at 280px: {right:?}",
            chip.text
        );
        assert!(
            chip.width >= 20.0,
            "{tag}: collapsed chip `{}` should stay compact but visible, w={}",
            chip.text,
            chip.width
        );
        assert!(
            chip.tooltip
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty()),
            "{tag}: collapsed chip `{}` should expose a tooltip: {right:?}",
            chip.text
        );
    }
    eprintln!("L20b strips ({tag}): left={left:?} right={right:?}");
}

fn assert_right_strip_expanded(tag: &str, inner: &Rc<WindowInner>) {
    let (right_w, right) = measure_strip_chips(inner, PanelRegion::Right);
    assert_eq!(
        right.len(),
        4,
        "{tag}: expected 4 chips in Right, got {right:?}"
    );
    assert_chips_within_strip(tag, PanelRegion::Right, right_w, &right);
    assert!(
        right.iter().all(|c| c.label_visible && c.label_width > 0),
        "{tag}: widened right sidebar should show all 4 full labels: {right:?}"
    );
    eprintln!("L20b strips ({tag}): right={right:?}");
}

#[test]
fn l20b_01_header_bar_icon_open_folder_and_right_group_separator() {
    run_on_gtk_test_thread(
        "l20b_01_header_bar_icon_open_folder_and_right_group_separator",
        || {
            let log_guard = GtkLogGuard::install();
            run_isolated_window("org.hortus.test.L20bHeader", 1320, 840, |win| {
                // 1. 左侧打开文件夹按钮为纯图标 flat 按钮（无文本 label）
                let mut open_btns = Vec::new();
                find_descendants_matching(
                    win.inner.header_bar.upcast_ref(),
                    &|w| {
                        w.downcast_ref::<gtk4::Button>()
                            .is_some_and(|b| b.action_name().as_deref() == Some("win.open-vault"))
                    },
                    &mut open_btns,
                );
                assert_eq!(
                    open_btns.len(),
                    1,
                    "header bar should have exactly one open-vault button"
                );
                let open_btn = open_btns[0].clone().downcast::<gtk4::Button>().unwrap();
                assert!(
                    open_btn.label().is_none(),
                    "open_vault_btn must be icon-only without label, got {:?}",
                    open_btn.label()
                );
                assert_eq!(
                    open_btn.icon_name().as_deref(),
                    Some("folder-open-symbolic")
                );
                assert_eq!(
                    open_btn.tooltip_text().as_deref(),
                    Some(tr(Key::TooltipOpenFolder))
                );
                assert!(open_btn.has_css_class("flat"));

                // 空状态页主按钮文案保持不变
                let mut empty_open_btns = Vec::new();
                find_descendants_matching(
                    win.inner.empty_status.upcast_ref(),
                    &|w| {
                        w.downcast_ref::<gtk4::Button>()
                            .is_some_and(|b| b.action_name().as_deref() == Some("win.open-vault"))
                    },
                    &mut empty_open_btns,
                );
                assert_eq!(empty_open_btns.len(), 1);
                assert_eq!(
                    empty_open_btns[0]
                        .clone()
                        .downcast::<gtk4::Button>()
                        .unwrap()
                        .label()
                        .as_deref(),
                    Some(tr(Key::OpenFolderEllipsis))
                );

                // 2. 右侧存在 .hortus-header-sep 分组分割线，且位于文档模式组与工作区面板组之间
                let mut seps = Vec::new();
                find_descendants_matching(
                    win.inner.header_bar.upcast_ref(),
                    &|w| w.has_css_class("hortus-header-sep"),
                    &mut seps,
                );
                assert_eq!(
                    seps.len(),
                    1,
                    "header bar should contain one .hortus-header-sep"
                );
                let sep = &seps[0];

                let mut overview_btns = Vec::new();
                find_descendants_matching(
                    win.inner.header_bar.upcast_ref(),
                    &|w| {
                        w.downcast_ref::<gtk4::Button>().is_some_and(|b| {
                            b.action_name().as_deref() == Some("win.toggle-tab-overview")
                        })
                    },
                    &mut overview_btns,
                );
                assert_eq!(overview_btns.len(), 1);

                let mode_bounds = win
                    .inner
                    .mode_toggle_btn
                    .compute_bounds(&win.inner.header_bar)
                    .expect("mode_toggle_btn bounds");
                let sep_bounds = sep
                    .compute_bounds(&win.inner.header_bar)
                    .expect("header_sep bounds");
                let overview_bounds = overview_btns[0]
                    .compute_bounds(&win.inner.header_bar)
                    .expect("overview_btn bounds");
                assert!(
                    mode_bounds.x() + mode_bounds.width() <= sep_bounds.x() + 0.5
                        && sep_bounds.x() + sep_bounds.width() <= overview_bounds.x() + 0.5,
                    "header separator must sit between document mode group and workspace panel group: mode=({}, {}), sep=({}, {}), overview=({}, {})",
                    mode_bounds.x(),
                    mode_bounds.width(),
                    sep_bounds.x(),
                    sep_bounds.width(),
                    overview_bounds.x(),
                    overview_bounds.width()
                );

                // 3. 顶栏不渲染冗余 .hortus-mode-badge，切换编辑态与源码态时按钮图标与开关语义完好
                let mut mode_badges = Vec::new();
                find_descendants_matching(
                    win.inner.header_bar.upcast_ref(),
                    &|w| w.has_css_class("hortus-mode-badge"),
                    &mut mode_badges,
                );
                assert!(
                    mode_badges.is_empty(),
                    "header bar must not render redundant mode badge"
                );
                assert_eq!(
                    win.inner.mode_toggle_btn.icon_name().as_deref(),
                    Some("document-edit-symbolic")
                );
                assert!(!win.inner.source_mode_toggle.is_visible());

                win.inner.switch_edit_mode();
                pump_ms(80);
                assert_eq!(
                    win.inner.mode_toggle_btn.icon_name().as_deref(),
                    Some("view-reveal-symbolic")
                );
                assert!(win.inner.source_mode_toggle.is_visible());
                assert!(!win.inner.source_mode_toggle.is_active());

                win.inner.toggle_source_mode();
                pump_ms(80);
                assert!(win.inner.source_mode_toggle.is_visible());
                assert!(win.inner.source_mode_toggle.is_active());

                close_test_window(win);
            });
            log_guard.assert_zero_warnings(
                "l20b_01_header_bar_icon_open_folder_and_right_group_separator",
            );
        },
    );
}

#[test]
fn l20b_02_files_page_compact_actions_without_redundant_title() {
    run_on_gtk_test_thread(
        "l20b_02_files_page_compact_actions_without_redundant_title",
        || {
            let log_guard = GtkLogGuard::install();
            run_isolated_window("org.hortus.test.L20bFiles", 1320, 840, |win| {
                win.inner
                    .tool_dock
                    .activate_static_tool(StaticToolKind::Files);
                pump_ms(60);

                let files_page = win
                    .inner
                    .vault_tree
                    .widget()
                    .parent()
                    .expect("vault_tree parent should be files_page");

                // 不再存在重复 "Files" / "文件" 二级标题行或冗余全宽水平分隔线
                let mut redundant_titles = Vec::new();
                find_descendants_matching(
                    &files_page,
                    &|w| {
                        w.downcast_ref::<gtk4::Label>().is_some_and(|l| {
                            let txt = l.text();
                            txt == tr(Key::ToolFiles) || txt == "Files" || txt == "文件"
                        })
                    },
                    &mut redundant_titles,
                );
                assert!(
                    redundant_titles.is_empty(),
                    "files_page must not contain redundant Files title label"
                );

                let mut direct_seps = Vec::new();
                let mut ch = files_page.first_child();
                while let Some(c) = ch {
                    if c.is::<gtk4::Separator>() {
                        direct_seps.push(c.clone());
                    }
                    ch = c.next_sibling();
                }
                assert!(
                    direct_seps.is_empty(),
                    "files_page must not contain redundant full-width separator"
                );

                // 紧凑右对齐操作行保留 win.new-note 与 win.new-folder
                let mut actions_rows = Vec::new();
                find_descendants_matching(
                    &files_page,
                    &|w| w.has_css_class("hortus-files-actions"),
                    &mut actions_rows,
                );
                assert_eq!(actions_rows.len(), 1);
                let actions_row = &actions_rows[0];
                assert_eq!(actions_row.halign(), gtk4::Align::End);
                let row_h = actions_row.height();
                assert!(
                    row_h > 0 && row_h <= 36,
                    "compact files actions row should be <= 36px tall, got {row_h}"
                );

                let mut note_btns = Vec::new();
                find_descendants_matching(
                    actions_row,
                    &|w| {
                        w.downcast_ref::<gtk4::Button>()
                            .is_some_and(|b| b.action_name().as_deref() == Some("win.new-note"))
                    },
                    &mut note_btns,
                );
                let mut folder_btns = Vec::new();
                find_descendants_matching(
                    actions_row,
                    &|w| {
                        w.downcast_ref::<gtk4::Button>()
                            .is_some_and(|b| b.action_name().as_deref() == Some("win.new-folder"))
                    },
                    &mut folder_btns,
                );
                assert_eq!(note_btns.len(), 1);
                assert_eq!(folder_btns.len(), 1);

                close_test_window(win);
            });
            log_guard
                .assert_zero_warnings("l20b_02_files_page_compact_actions_without_redundant_title");
        },
    );
}

#[test]
fn l20b_03_three_column_top_baseline_alignment_and_balanced_strips() {
    run_on_gtk_test_thread(
        "l20b_03_three_column_top_baseline_alignment_and_balanced_strips",
        || {
            let log_guard = GtkLogGuard::install();
            run_isolated_window("org.hortus.test.L20bBaseline", 1320, 840, |win| {
                let mgr = adw::StyleManager::default();

                for (scheme_name, scheme) in [
                    ("light", adw::ColorScheme::ForceLight),
                    ("dark", adw::ColorScheme::ForceDark),
                ] {
                    mgr.set_color_scheme(scheme);
                    pump_ms(80);

                    // 单标签态三栏底边 Y 对齐 <= 1.0px
                    let (ly, cy, ry) = measure_three_column_bottom_ys(&win.inner);
                    let max_diff = (ly - cy).abs().max((ry - cy).abs()).max((ly - ry).abs());
                    eprintln!(
                        "L20b baseline ({scheme_name}, 1 tab): left={ly:.2} center={cy:.2} right={ry:.2} max_diff={max_diff:.2}"
                    );
                    assert!(
                        max_diff <= 1.0,
                        "three-column top baseline mismatch ({scheme_name}, 1 tab): left={ly:.2}, center={cy:.2}, right={ry:.2}, diff={max_diff:.2}"
                    );
                }

                // 打开第二篇笔记验证多标签态同样对齐 <= 1.0px
                win.inner.open_note_at("Beta.md", None);
                let loaded_beta = pump_until(3000, || {
                    win.inner
                        .state
                        .borrow()
                        .tabs
                        .get("Beta.md")
                        .is_some_and(|t| t.reading_loaded)
                });
                assert!(loaded_beta);
                pump_ms(100);
                let (ly2, cy2, ry2) = measure_three_column_bottom_ys(&win.inner);
                let max_diff2 = (ly2 - cy2)
                    .abs()
                    .max((ry2 - cy2).abs())
                    .max((ly2 - ry2).abs());
                eprintln!(
                    "L20b baseline (2 tabs): left={ly2:.2} center={cy2:.2} right={ry2:.2} max_diff={max_diff2:.2}"
                );
                assert!(
                    max_diff2 <= 1.0,
                    "three-column top baseline mismatch (2 tabs): left={ly2:.2}, center={cy2:.2}, right={ry2:.2}, diff={max_diff2:.2}"
                );

                // 默认 280px 右侧栏：4 枚芯片零溢出/零重叠，激活项保留标签，其余折叠为图标。
                assert_default_strips("1320x840", &win.inner);

                // 右侧栏拉宽至 380px 后 4 枚芯片全部恢复完整文字标签。
                win.inner
                    .apply_sidebar_widths(DEFAULT_SIDEBAR_WIDTH, 380.0);
                assert!(
                    pump_until(2000, || {
                        let (_, chips) = measure_strip_chips(&win.inner, PanelRegion::Right);
                        chips.len() == 4
                            && chips.iter().all(|c| c.label_visible && c.label_width > 0)
                    }),
                    "widening right sidebar to 380px should expand all 4 chip labels: {:?}",
                    measure_strip_chips(&win.inner, PanelRegion::Right).1
                );
                assert_right_strip_expanded("right@380", &win.inner);

                // 恢复默认 280px 并等待响应式折叠回归后再缩窗。
                win.inner
                    .apply_sidebar_widths(DEFAULT_SIDEBAR_WIDTH, DEFAULT_SIDEBAR_WIDTH);
                assert!(
                    pump_until(2000, || {
                        let (_, chips) = measure_strip_chips(&win.inner, PanelRegion::Right);
                        chips.len() == 4
                            && chips.iter().filter(|c| c.label_visible).count() == 1
                    }),
                    "restoring 280px right sidebar should collapse non-active labels: {:?}",
                    measure_strip_chips(&win.inner, PanelRegion::Right).1
                );

                // 缩至 1280x800 复检三栏顶线对齐与标签均衡
                win.inner.window.set_default_size(1280, 800);
                pump_ms(140);
                let (ly3, cy3, ry3) = measure_three_column_bottom_ys(&win.inner);
                let max_diff3 = (ly3 - cy3)
                    .abs()
                    .max((ry3 - cy3).abs())
                    .max((ly3 - ry3).abs());
                eprintln!(
                    "L20b baseline (1280x800): left={ly3:.2} center={cy3:.2} right={ry3:.2} max_diff={max_diff3:.2}"
                );
                assert!(
                    max_diff3 <= 1.0,
                    "three-column top baseline mismatch (1280x800): left={ly3:.2}, center={cy3:.2}, right={ry3:.2}, diff={max_diff3:.2}"
                );
                assert_default_strips("1280x800", &win.inner);

                mgr.set_color_scheme(adw::ColorScheme::Default);
                close_test_window(win);
            });
            log_guard.assert_zero_warnings(
                "l20b_03_three_column_top_baseline_alignment_and_balanced_strips",
            );
        },
    );
}
