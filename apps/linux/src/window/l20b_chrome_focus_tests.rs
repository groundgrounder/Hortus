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

pub(crate) fn run_isolated_window(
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

pub(super) fn close_test_window(win: HortusWindow) {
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
        .panels()
        .tool_dock
        .strip_bar_widget(PanelRegion::Left)
        .expect("left strip bar");
    let right_strip = inner
        .panels()
        .tool_dock
        .strip_bar_widget(PanelRegion::Right)
        .expect("right strip bar");
    let lb = left_strip
        .compute_bounds(&inner.window)
        .expect("left strip bounds");
    let cb = inner
        .center_splits
        .focused()
        .tabs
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
    x: f32,
    width: f32,
    tooltip: Option<String>,
    selected: bool,
}

/// 读取指定侧栏纯图标标签条的可见宽度与每枚图标按钮的名称、几何范围与提示文本。
fn measure_strip_chips(
    inner: &Rc<WindowInner>,
    region: PanelRegion,
) -> (f32, Vec<StripChipMetrics>) {
    let strip = inner
        .panels()
        .tool_dock
        .strip_bar_widget(region)
        .expect("strip bar");
    let scroll = (if region == PanelRegion::Left {
        strip.first_child()
    } else {
        strip.last_child()
    })
    .and_downcast::<gtk4::ScrolledWindow>()
    .expect("strip scroller");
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
        find_descendants_matching(
            &chip,
            &|w| {
                w.downcast_ref::<gtk4::Label>()
                    .is_some_and(|l| l.is_visible() && !l.has_css_class("hortus-term-idx-badge"))
            },
            &mut lbls,
        );
        let tooltip = chip.tooltip_text().map(|t| t.to_string());
        chips.push(StripChipMetrics {
            text: tooltip.clone().unwrap_or_default(),
            label_visible: !lbls.is_empty(),
            x: bounds.x(),
            width: bounds.width(),
            tooltip,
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

/// 默认 280px 纯图标侧栏：左栏 3 枚纯图标按钮、右栏 4 枚纯图标按钮均零溢出、零文字标签且保留悬停提示。
fn assert_default_strips(tag: &str, inner: &Rc<WindowInner>) {
    let (left_w, left) = measure_strip_chips(inner, PanelRegion::Left);
    assert_eq!(
        left.len(),
        3,
        "{tag}: expected 3 chips in Left, got {left:?}"
    );
    assert_chips_within_strip(tag, PanelRegion::Left, left_w, &left);
    assert!(
        left.iter().all(|c| !c.label_visible
            && c.width >= 24.0
            && c.width <= 44.0
            && c.tooltip.as_deref().is_some_and(|t| !t.trim().is_empty())),
        "{tag}: Left sidebar chips must be pure icon buttons with tooltips: {left:?}"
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
    for chip in &right {
        assert!(
            !chip.label_visible && chip.width >= 24.0 && chip.width <= 44.0,
            "{tag}: chip `{}` must stay pure icon without text label: {right:?}",
            chip.text
        );
        assert!(
            chip.tooltip
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty()),
            "{tag}: chip `{}` should expose a tooltip: {right:?}",
            chip.text
        );
    }
    eprintln!("L20b strips ({tag}): left={left:?} right={right:?}");
}

fn assert_right_strip_pure_icons(tag: &str, inner: &Rc<WindowInner>) {
    let (right_w, right) = measure_strip_chips(inner, PanelRegion::Right);
    assert_eq!(
        right.len(),
        4,
        "{tag}: expected 4 chips in Right, got {right:?}"
    );
    assert_chips_within_strip(tag, PanelRegion::Right, right_w, &right);
    assert!(
        right
            .iter()
            .all(|c| !c.label_visible && c.width >= 24.0 && c.width <= 44.0),
        "{tag}: widened right sidebar must remain pure single-icon strip: {right:?}"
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
                // 1. 展开态：左侧顶栏槽位 [WindowControls · open_vault_btn · overview_btn · left_sep] · strip · left_toggle（最右）
                let left_row = &win.inner.chrome.sides.as_ref().unwrap()[0].row;
                let right_row = &win.inner.chrome.sides.as_ref().unwrap()[1].row;
                let mut left_toggles = Vec::new();
                find_descendants_matching(
                    left_row.upcast_ref(),
                    &|w| {
                        w.downcast_ref::<gtk4::ToggleButton>().is_some_and(|b| {
                            b.icon_name().as_deref() == Some("sidebar-show-symbolic")
                        })
                    },
                    &mut left_toggles,
                );
                assert_eq!(
                    left_toggles.len(),
                    1,
                    "left topbar should have exactly one left sidebar toggle"
                );
                let left_toggle = left_toggles[0]
                    .clone()
                    .downcast::<gtk4::ToggleButton>()
                    .unwrap();
                assert_eq!(
                    left_row.last_child().as_ref(),
                    Some(left_toggle.upcast_ref()),
                    "docked left_toggle must sit at the rightmost edge of left.row"
                );
                assert!(
                    win.inner
                        .chrome
                        .left_chrome_slot
                        .last_child()
                        .is_some_and(|w| w.has_css_class("hortus-header-sep")),
                    "docked left_chrome_slot should end with left_sep"
                );

                let mut header_add_btns = Vec::new();
                find_descendants_matching(
                    win.inner.chrome.left_chrome_slot.upcast_ref(),
                    &|w| {
                        w.downcast_ref::<gtk4::MenuButton>()
                            .is_some_and(|b| b.icon_name().as_deref() == Some("list-add-symbolic"))
                    },
                    &mut header_add_btns,
                );
                assert!(
                    header_add_btns.is_empty(),
                    "slimmed header bar must not mount sidebar + buttons"
                );

                let mut open_btns = Vec::new();
                find_descendants_matching(
                    win.inner.chrome.left_chrome_slot.upcast_ref(),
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

                let mut overview_btns = Vec::new();
                find_descendants_matching(
                    win.inner.chrome.left_chrome_slot.upcast_ref(),
                    &|w| {
                        w.downcast_ref::<gtk4::Button>().is_some_and(|b| {
                            b.action_name().as_deref() == Some("win.toggle-tab-overview")
                        })
                    },
                    &mut overview_btns,
                );
                assert_eq!(overview_btns.len(), 1);
                let overview_btn = overview_btns[0].clone().downcast::<gtk4::Button>().unwrap();
                assert_eq!(
                    overview_btn.icon_name().as_deref(),
                    Some("view-grid-symbolic")
                );
                assert_eq!(
                    overview_btn.tooltip_text().as_deref(),
                    Some(tr(Key::TooltipTabOverview))
                );

                let header_mid = win.inner.window.width() as f32 * 0.5;
                let left_add = win
                    .inner
                    .panels()
                    .tool_dock
                    .add_button_widget(PanelRegion::Left)
                    .expect("left inline strip add button");
                let left_toggle_b = left_toggle
                    .compute_bounds(&win.inner.window)
                    .expect("left_toggle bounds");
                let left_add_b = left_add
                    .compute_bounds(&win.inner.window)
                    .expect("left_add bounds");
                let open_b = open_btn
                    .compute_bounds(&win.inner.window)
                    .expect("open_vault_btn bounds");
                let overview_b = overview_btn
                    .compute_bounds(&win.inner.window)
                    .expect("overview_btn bounds");
                assert!(
                    open_b.x() + open_b.width() <= overview_b.x() + 0.5
                        && overview_b.x() + overview_b.width() <= left_add_b.x() + 0.5
                        && left_add_b.x() + left_add_b.width() <= left_toggle_b.x() + 0.5
                        && left_toggle_b.x() + left_toggle_b.width() < header_mid,
                    "docked left topbar icons must be ordered [open overview ... + left_toggle] (mid={header_mid}): open={open_b:?} overview={overview_b:?} add={left_add_b:?} toggle={left_toggle_b:?}"
                );
                assert!(
                    left_toggle_b.x() - (left_add_b.x() + left_add_b.width()) >= 2.0,
                    "docked left_toggle should keep breathing room from left + button: add={left_add_b:?} toggle={left_toggle_b:?}"
                );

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

                // 2. 右侧存在 .hortus-header-sep 分组分割线，位于文档模式组与右侧工作区面板组之间，主菜单 ☰ 保持最右
                let mut seps = Vec::new();
                find_descendants_matching(
                    win.inner.chrome.right_chrome_slot.upcast_ref(),
                    &|w| w.has_css_class("hortus-header-sep"),
                    &mut seps,
                );
                assert_eq!(
                    seps.len(),
                    1,
                    "header bar should contain one .hortus-header-sep"
                );
                let sep = &seps[0];

                let mut right_toggles = Vec::new();
                find_descendants_matching(
                    right_row.upcast_ref(),
                    &|w| {
                        w.downcast_ref::<gtk4::ToggleButton>().is_some_and(|b| {
                            b.icon_name().as_deref() == Some("sidebar-show-right-symbolic")
                        })
                    },
                    &mut right_toggles,
                );
                assert_eq!(
                    right_toggles.len(),
                    1,
                    "right topbar should have exactly one right sidebar toggle"
                );
                let right_toggle = right_toggles[0]
                    .clone()
                    .downcast::<gtk4::ToggleButton>()
                    .unwrap();
                assert_eq!(
                    right_row.first_child().as_ref(),
                    Some(right_toggle.upcast_ref()),
                    "docked right_toggle must sit at the leftmost edge of right.row"
                );

                let right_add = win
                    .inner
                    .panels()
                    .tool_dock
                    .add_button_widget(PanelRegion::Right)
                    .expect("right inline strip add button");
                let mode_b = win
                    .inner
                    .mode_toggle_btn
                    .compute_bounds(&win.inner.window)
                    .expect("mode_toggle_btn bounds");
                let sep_b = sep
                    .compute_bounds(&win.inner.window)
                    .expect("header_sep bounds");
                let right_toggle_b = right_toggle
                    .compute_bounds(&win.inner.window)
                    .expect("right_toggle bounds");
                let right_add_b = right_add
                    .compute_bounds(&win.inner.window)
                    .expect("right_add bounds");
                let menu_b = win
                    .inner
                    .primary_menu_button
                    .compute_bounds(&win.inner.window)
                    .expect("primary_menu_button bounds");
                assert!(
                    mode_b.x() > header_mid
                        && mode_b.x() + mode_b.width() <= right_toggle_b.x() + 0.5
                        && right_toggle_b.x() + right_toggle_b.width() <= right_add_b.x() + 0.5
                        && right_add_b.x() + right_add_b.width() <= sep_b.x() + 0.5
                        && sep_b.x() + sep_b.width() <= menu_b.x() + 0.5,
                    "docked right topbar icons must follow [mode | right_toggle + ... | menu] (mid={header_mid}): mode={mode_b:?} right_toggle={right_toggle_b:?} add={right_add_b:?} sep={sep_b:?} menu={menu_b:?}"
                );
                assert!(
                    right_add_b.x() - (right_toggle_b.x() + right_toggle_b.width()) >= 2.0,
                    "docked right_toggle should keep breathing room from right + button: toggle={right_toggle_b:?} add={right_add_b:?}"
                );

                // 3. 左右侧栏 strip_bar 各自内联承载行末 `+` 按钮（list-add-symbolic），位于 ScrolledWindow 外侧
                for (region, expected_tip) in [
                    (PanelRegion::Left, Key::DockAddLeftTooltip),
                    (PanelRegion::Right, Key::DockAddRightTooltip),
                ] {
                    let strip = win
                        .inner
                        .panels()
                        .tool_dock
                        .strip_bar_widget(region)
                        .expect("sidebar strip bar");
                    let add_btn = win
                        .inner
                        .panels()
                        .tool_dock
                        .add_button_widget(region)
                        .expect("inline strip add button");
                    assert!(
                        add_btn.is_ancestor(&strip),
                        "{region:?} inline + button must be mounted inside strip_bar"
                    );
                    assert_eq!(add_btn.icon_name().as_deref(), Some("list-add-symbolic"));
                    assert_eq!(add_btn.tooltip_text().as_deref(), Some(tr(expected_tip)));
                    assert!(add_btn.has_css_class("hortus-tool-action-btn"));
                }
                assert!(
                    PanelRegion::ALL.iter().all(|r| win
                        .inner
                        .panels()
                        .tool_dock
                        .region_has_add_button(*r)),
                    "all regions must keep their live inline add MenuButton mounted"
                );

                // 4. 弹出左右侧栏内联 + 菜单并验证菜单项与 win.dock-add-tool / win.dock-new-shell 动作生效
                for region in [PanelRegion::Left, PanelRegion::Right] {
                    let labels = win.inner.panels().tool_dock.add_menu_labels(region);
                    assert!(
                        labels.iter().any(|l| l == tr(Key::DockNewTerminal)),
                        "{region:?} add menu should list New Terminal: {labels:?}"
                    );
                    assert!(
                        labels
                            .iter()
                            .any(|l| l.contains(StaticToolKind::Agent.title())),
                        "{region:?} add menu should list Agent tool: {labels:?}"
                    );
                    assert!(
                        labels
                            .iter()
                            .any(|l| l.contains(StaticToolKind::Outline.title())),
                        "{region:?} add menu should list Outline tool: {labels:?}"
                    );
                    assert!(win.inner.panels().tool_dock.popup_add_menu(region));
                    pump_ms(60);
                    let btn = win
                        .inner
                        .panels()
                        .tool_dock
                        .add_button_widget(region)
                        .expect("inline strip add button");
                    assert!(
                        btn.popover().is_some_and(|p| p.is_visible()),
                        "{region:?} inline strip add button popover should open"
                    );
                    win.inner.panels().tool_dock.popdown_add_menu(region);
                    pump_ms(40);
                }

                // 通过顶栏左 + 菜单动作把 Outline 移至左侧再移回右侧
                let _ = gtk4::prelude::WidgetExt::activate_action(
                    &win.inner.window,
                    "win.dock-add-tool",
                    Some(&"left:outline".to_variant()),
                );
                assert!(
                    pump_until(2000, || {
                        win.inner
                            .panels()
                            .tool_dock
                            .static_tool_region(StaticToolKind::Outline)
                            == Some(PanelRegion::Left)
                    }),
                    "win.dock-add-tool should move Outline to Left"
                );
                let _ = gtk4::prelude::WidgetExt::activate_action(
                    &win.inner.window,
                    "win.dock-add-tool",
                    Some(&"right:outline".to_variant()),
                );
                assert!(
                    pump_until(2000, || {
                        win.inner
                            .panels()
                            .tool_dock
                            .static_tool_region(StaticToolKind::Outline)
                            == Some(PanelRegion::Right)
                    }),
                    "win.dock-add-tool should restore Outline to Right"
                );

                // 通过顶栏右 + 菜单动作在右侧新建终端再关闭回收
                let _ = gtk4::prelude::WidgetExt::activate_action(
                    &win.inner.window,
                    "win.dock-new-shell",
                    Some(&"right".to_variant()),
                );
                assert!(
                    pump_until(3000, || {
                        matches!(
                            win.inner
                                .panels()
                                .tool_dock
                                .active_tab_in_region(PanelRegion::Right),
                            Some(crate::dock::DockTabId::Terminal(_))
                        ) && win
                            .inner
                            .panels()
                            .terminal_host
                            .last_active_tab_id()
                            .and_then(|id| win.inner.panels().terminal_host.tab_region(id))
                            == Some(PanelRegion::Right)
                    }),
                    "win.dock-new-shell('right') should open a terminal tab in Right"
                );
                if let Some(crate::dock::DockTabId::Terminal(term_id)) = win
                    .inner
                    .panels()
                    .tool_dock
                    .active_tab_in_region(PanelRegion::Right)
                {
                    win.inner.panels().tool_dock.close_terminal_tab(term_id);
                }
                pump_ms(80);

                // 5. 顶栏不渲染冗余 .hortus-mode-badge，切换编辑态与源码态时按钮图标与开关语义完好
                let mut mode_badges = Vec::new();
                find_descendants_matching(
                    win.inner.center_splits.focused().bar.row.upcast_ref(),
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
                assert_eq!(
                    win.inner.mode_toggle_btn.tooltip_text().as_deref(),
                    Some(tr(Key::TooltipSwitchToEditing))
                );
                assert!(win.inner.source_mode_toggle.is_visible());
                assert!(!win.inner.source_mode_toggle.is_active());

                win.inner.switch_edit_mode();
                pump_ms(80);
                assert_eq!(
                    win.inner.mode_toggle_btn.icon_name().as_deref(),
                    Some("view-reveal-symbolic")
                );
                assert_eq!(
                    win.inner.mode_toggle_btn.tooltip_text().as_deref(),
                    Some(tr(Key::TooltipSwitchToReading))
                );
                assert!(win.inner.source_mode_toggle.is_visible());
                assert!(!win.inner.source_mode_toggle.is_active());

                win.inner.toggle_source_mode();
                pump_ms(80);
                assert!(win.inner.source_mode_toggle.is_visible());
                assert!(win.inner.source_mode_toggle.is_active());

                // 6. 单文件轻量模式下顶栏不得挂载 left_add_btn、right_add_btn 与 overview_btn
                let solo_tmp = tempfile::tempdir().unwrap();
                let solo_file = solo_tmp.path().join("Solo.md");
                std::fs::write(&solo_file, "# Solo\n\nStandalone check.\n").unwrap();
                let solo_target =
                    hortus_vault::note::resolve_standalone_path(&solo_file).expect("resolve solo");
                let app = win
                    .inner
                    .window
                    .application()
                    .and_downcast::<adw::Application>()
                    .expect("adw application");
                let services = win.inner.state.borrow().services.clone();
                let solo_win = HortusWindow::new_standalone(
                    &app,
                    solo_target,
                    CliOptions::default(),
                    services,
                );
                solo_win.present();
                pump_ms(120);

                let mut solo_add_btns = Vec::new();
                find_descendants_matching(
                    solo_win.inner.chrome.center.row.upcast_ref(),
                    &|w| {
                        w.downcast_ref::<gtk4::MenuButton>()
                            .is_some_and(|b| b.icon_name().as_deref() == Some("list-add-symbolic"))
                    },
                    &mut solo_add_btns,
                );
                assert!(
                    solo_add_btns.is_empty(),
                    "standalone header bar must not mount + add buttons"
                );
                let mut solo_overview_btns = Vec::new();
                find_descendants_matching(
                    solo_win.inner.chrome.center.row.upcast_ref(),
                    &|w| {
                        w.downcast_ref::<gtk4::Button>().is_some_and(|b| {
                            b.action_name().as_deref() == Some("win.toggle-tab-overview")
                                || b.icon_name().as_deref() == Some("view-grid-symbolic")
                        })
                    },
                    &mut solo_overview_btns,
                );
                assert!(
                    solo_overview_btns.is_empty(),
                    "standalone header bar must not mount overview_btn"
                );

                close_test_window(solo_win);
                drop(solo_tmp);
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
                    .panels()
                    .tool_dock
                    .activate_static_tool(StaticToolKind::Files);
                pump_ms(60);

                let files_page = win
                    .inner
                    .panels()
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
                assert!(win.inner.panels().folder_name_label.hexpands());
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

                // 默认 280px 纯图标左右侧栏：零溢出/零重叠、无可见文字标签
                assert_default_strips("1320x840", &win.inner);

                // 右侧栏拉宽至 380px 后仍保持纯单图标排布、无宽度跳变
                win.inner.apply_sidebar_widths(DEFAULT_SIDEBAR_WIDTH, 380.0);
                pump_ms(120);
                assert_right_strip_pure_icons("right@380", &win.inner);

                // 恢复默认 280px 并缩至 1280x800 复检三栏顶线对齐与纯图标排布
                win.inner
                    .apply_sidebar_widths(DEFAULT_SIDEBAR_WIDTH, DEFAULT_SIDEBAR_WIDTH);
                pump_ms(100);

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

/// 临时改写 `gtk-decoration-layout` 的 Drop 守卫；正常退出与 panic 展开时都恢复原值。
struct DecorationLayoutGuard {
    settings: gtk4::Settings,
    previous: Option<String>,
}

impl DecorationLayoutGuard {
    fn set(layout: &str) -> Self {
        let settings = gtk4::Settings::default().expect("default GtkSettings");
        let previous = settings.gtk_decoration_layout().map(|s| s.to_string());
        settings.set_gtk_decoration_layout(Some(layout));
        Self { settings, previous }
    }
}

impl Drop for DecorationLayoutGuard {
    fn drop(&mut self) {
        self.settings
            .set_gtk_decoration_layout(self.previous.as_deref());
    }
}

fn visible_window_control_buttons(controls: &gtk4::WindowControls) -> Vec<gtk4::Widget> {
    let mut descendants = Vec::new();
    find_descendants_matching(controls.upcast_ref(), &|_| true, &mut descendants);
    descendants
        .into_iter()
        .filter(|w| {
            w.is_visible()
                && (w.is::<gtk4::Button>()
                    || w.css_classes()
                        .iter()
                        .any(|c| c.as_str().contains("window-control")))
        })
        .collect()
}

fn find_right_toggle(inner: &Rc<WindowInner>) -> gtk4::ToggleButton {
    let right_row = &inner.chrome.sides.as_ref().unwrap()[1].row;
    let mut toggles = Vec::new();
    find_descendants_matching(
        right_row.upcast_ref(),
        &|w| {
            w.downcast_ref::<gtk4::ToggleButton>()
                .is_some_and(|b| b.icon_name().as_deref() == Some("sidebar-show-right-symbolic"))
        },
        &mut toggles,
    );
    assert_eq!(
        toggles.len(),
        1,
        "right topbar should have one right toggle"
    );
    toggles[0].clone().downcast::<gtk4::ToggleButton>().unwrap()
}

fn assert_right_strip_fits(tag: &str, inner: &Rc<WindowInner>) {
    assert_default_strips(tag, inner);
    let (scroll_w, chips) = measure_strip_chips(inner, PanelRegion::Right);
    let right_toggle = find_right_toggle(inner);
    let right_add = inner
        .panels()
        .tool_dock
        .add_button_widget(PanelRegion::Right)
        .expect("right inline strip add button");
    let toggle_b = right_toggle
        .compute_bounds(&inner.window)
        .expect("right_toggle bounds");
    let add_b = right_add
        .compute_bounds(&inner.window)
        .expect("right_add bounds");
    let gap = add_b.x() - (toggle_b.x() + toggle_b.width());
    assert!(
        gap >= 2.0,
        "{tag}: right_toggle should keep >= 2px from right + button: toggle={toggle_b:?} add={add_b:?} gap={gap:.2}"
    );
    let agent = chips
        .iter()
        .find(|c| c.text == tr(Key::ToolAgent))
        .unwrap_or_else(|| panic!("{tag}: missing Agent chip: {chips:?}"));
    let agent_right = agent.x + agent.width;
    assert!(
        agent_right <= scroll_w + 0.5,
        "{tag}: Agent right edge {agent_right:.2} exceeds scroll_w {scroll_w:.2}"
    );
    let coords = chips
        .iter()
        .map(|c| format!("{}:[{:.2},{:.2})", c.text, c.x, c.x + c.width))
        .collect::<Vec<_>>()
        .join(" ");
    eprintln!(
        "L20b three-controls ({tag}): scroll_w={scroll_w:.2} agent_right={agent_right:.2} right_toggle_add_gap={gap:.2} chips={coords}"
    );
}

#[test]
fn l20b_04_right_strip_fits_three_window_controls_decoration_layout() {
    run_on_gtk_test_thread(
        "l20b_04_right_strip_fits_three_window_controls_decoration_layout",
        || {
            let log_guard = GtkLogGuard::install();
            run_isolated_window("org.hortus.test.L20bThreeControls", 1320, 840, |win| {
                let _guard = DecorationLayoutGuard::set(":minimize,maximize,close");
                pump_ms(140);

                let right_row = &win.inner.chrome.sides.as_ref().unwrap()[1].row;
                let mut controls = Vec::new();
                find_descendants_matching(
                    right_row.upcast_ref(),
                    &|w| w.is::<gtk4::WindowControls>(),
                    &mut controls,
                );
                let end_controls = controls
                    .iter()
                    .find_map(|w| {
                        let c = w.downcast_ref::<gtk4::WindowControls>()?;
                        (c.side() == gtk4::PackType::End).then(|| c.clone())
                    })
                    .expect("right row should mount End GtkWindowControls");
                assert!(
                    !end_controls.is_empty(),
                    "right GtkWindowControls should be non-empty for :minimize,maximize,close"
                );
                let buttons = visible_window_control_buttons(&end_controls);
                let button_b = end_controls
                    .compute_bounds(&win.inner.window)
                    .expect("right window controls bounds");
                eprintln!(
                    "L20b three-controls: visible_window_buttons={} controls_bounds={button_b:?}",
                    buttons.len()
                );
                assert_eq!(
                    buttons.len(),
                    3,
                    "right GtkWindowControls should render 3 visible window buttons under :minimize,maximize,close"
                );

                assert_right_strip_fits("1320x840", &win.inner);

                win.inner.window.set_default_size(1280, 800);
                pump_ms(140);
                assert_right_strip_fits("1280x800", &win.inner);

                close_test_window(win);
            });
            log_guard.assert_zero_warnings(
                "l20b_04_right_strip_fits_three_window_controls_decoration_layout",
            );
        },
    );
}
