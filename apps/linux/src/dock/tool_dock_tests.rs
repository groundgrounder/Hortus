// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use std::cell::Cell;

fn dummy_static_widgets() -> HashMap<StaticToolKind, gtk4::Widget> {
    StaticToolKind::ALL
        .into_iter()
        .map(|k| {
            let b = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            b.set_widget_name(k.id());
            (k, b.upcast::<gtk4::Widget>())
        })
        .collect()
}

#[test]
fn tool_dock_drops_without_reference_cycle() {
    crate::platform::style::run_on_gtk_test_thread(
        "tool_dock_drops_without_reference_cycle",
        || {
            let dock = ToolDock::new(dummy_static_widgets());
            dock.apply_default_layout();
            let _ = ToolDock::show_context_menu_for_tab(
                &dock.inner,
                DockTabId::Static(StaticToolKind::Changes),
            );
            let weak = Rc::downgrade(&dock.inner);
            assert_eq!(weak.strong_count(), 1);
            dock.teardown();
            drop(dock);
            assert_eq!(weak.strong_count(), 0);
        },
    );
}

#[test]
fn tool_dock_transfer_preserves_widget_identity_and_auto_collapses() {
    crate::platform::style::run_on_gtk_test_thread(
        "tool_dock_transfer_preserves_widget_identity_and_auto_collapses",
        || {
            let widgets = dummy_static_widgets();
            let backlinks_ptr = widgets[&StaticToolKind::Backlinks].as_ptr();
            let dock = ToolDock::new(widgets);
            dock.apply_default_layout();

            let emptied_regions: Rc<RefCell<Vec<PanelRegion>>> = Rc::new(RefCell::new(Vec::new()));
            let emptied_cb = Rc::clone(&emptied_regions);
            dock.set_callbacks(DockCallbacks {
                on_request_close_terminal: Rc::new(|_| true),
                on_region_emptied: Rc::new(move |r| emptied_cb.borrow_mut().push(r)),
                on_region_reveal: Rc::new(|_| {}),
                on_terminal_selected: Rc::new(|_| {}),
                on_terminal_moved: Rc::new(|_, _| {}),
                on_static_tool_shown: Rc::new(|_| {}),
                on_layout_changed: Rc::new(|| {}),
            });

            assert_eq!(
                dock.static_tool_region(StaticToolKind::Backlinks),
                Some(PanelRegion::Right)
            );
            // 将左栏所有工具迁到右栏，左栏清空后必须触发自动收起回调
            for tool in [
                StaticToolKind::Files,
                StaticToolKind::Search,
                StaticToolKind::Tags,
            ] {
                dock.move_tab(DockTabId::Static(tool), PanelRegion::Right);
            }
            assert_eq!(dock.tab_count(PanelRegion::Left), 0);
            assert_eq!(&*emptied_regions.borrow(), &[PanelRegion::Left]);

            dock.move_tab(
                DockTabId::Static(StaticToolKind::Backlinks),
                PanelRegion::Left,
            );
            assert_eq!(
                dock.static_tool_region(StaticToolKind::Backlinks),
                Some(PanelRegion::Left)
            );
            assert_eq!(dock.tab_count(PanelRegion::Left), 1);

            let page_child_ptr = dock.inner.state.borrow().entries
                [&DockTabId::Static(StaticToolKind::Backlinks)]
                .page
                .child()
                .as_ptr();
            assert_eq!(page_child_ptr, backlinks_ptr);

            dock.teardown();
        },
    );
}

#[test]
fn tool_dock_layout_state_roundtrip_excludes_dynamic_terminals_and_migrates_legacy_bottom() {
    crate::platform::style::run_on_gtk_test_thread(
        "tool_dock_layout_state_roundtrip_excludes_dynamic_terminals_and_migrates_legacy_bottom",
        || {
            let dock = ToolDock::new(dummy_static_widgets());
            dock.apply_default_layout();
            assert_eq!(dock.preferred_terminal_region(), PanelRegion::Right);

            let term_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            dock.insert_terminal_tab(
                99,
                PanelRegion::Right,
                term_box.upcast_ref(),
                "Terminal",
                "utilities-terminal-symbolic",
            );

            let layout = dock.export_layout_state(300.0, false, 340.0, true);
            assert!(layout.validate().is_ok());
            let bottom = layout.regions.get("bottom").expect("bottom placeholder");
            assert!(bottom.groups.is_empty());
            assert_eq!(bottom.visible, Some(false));
            assert!((bottom.size - 230.0).abs() < 0.01);
            let json = serde_json::to_string(&layout).unwrap();
            assert!(!json.contains("99"));
            assert!(json.contains("\"terminal\""));
            let applied = dock.apply_layout_state(&layout);
            assert_eq!(applied.left_visible, Some(false));
            assert_eq!(applied.right_visible, Some(true));

            // 旧 layout.toml 含 bottom 静态工具与 terminal：迁入右栏且保留右栏原有选中项
            let legacy_with_bottom = LayoutState {
                regions: BTreeMap::from([
                    (
                        "left".into(),
                        RegionLayout {
                            groups: vec![PanelGroup {
                                id: "left-main".into(),
                                tabs: vec!["files".into(), "search".into(), "tags".into()],
                                selected: "files".into(),
                            }],
                            visible: Some(true),
                            size: 260.0,
                        },
                    ),
                    (
                        "right".into(),
                        RegionLayout {
                            groups: vec![PanelGroup {
                                id: "right-main".into(),
                                tabs: vec!["outline".into(), "backlinks".into()],
                                selected: "backlinks".into(),
                            }],
                            visible: Some(true),
                            size: 300.0,
                        },
                    ),
                    (
                        "bottom".into(),
                        RegionLayout {
                            groups: vec![PanelGroup {
                                id: "bottom-main".into(),
                                tabs: vec!["changes".into(), "agent".into(), "terminal".into()],
                                selected: "changes".into(),
                            }],
                            visible: Some(true),
                            size: 240.0,
                        },
                    ),
                ]),
            };
            assert!(legacy_with_bottom.validate().is_ok());
            let _ = dock.apply_layout_state(&legacy_with_bottom);
            assert_eq!(
                dock.static_tool_region(StaticToolKind::Changes),
                Some(PanelRegion::Right)
            );
            assert_eq!(
                dock.static_tool_region(StaticToolKind::Agent),
                Some(PanelRegion::Right)
            );
            assert_eq!(
                dock.active_tab_in_region(PanelRegion::Right),
                Some(DockTabId::Static(StaticToolKind::Backlinks)),
                "right sidebar existing selected static tool must be preserved"
            );
            assert_eq!(dock.preferred_terminal_region(), PanelRegion::Right);

            // 当右栏原本无静态工具选中项时，采用迁移项选中态
            let legacy_empty_right = LayoutState {
                regions: BTreeMap::from([
                    (
                        "left".into(),
                        RegionLayout {
                            groups: vec![PanelGroup {
                                id: "left-main".into(),
                                tabs: vec!["files".into()],
                                selected: "files".into(),
                            }],
                            visible: Some(true),
                            size: 260.0,
                        },
                    ),
                    (
                        "right".into(),
                        RegionLayout {
                            groups: Vec::new(),
                            visible: Some(true),
                            size: 280.0,
                        },
                    ),
                    (
                        "bottom".into(),
                        RegionLayout {
                            groups: vec![PanelGroup {
                                id: "bottom-main".into(),
                                tabs: vec!["changes".into(), "agent".into()],
                                selected: "agent".into(),
                            }],
                            visible: Some(true),
                            size: 240.0,
                        },
                    ),
                ]),
            };
            assert!(legacy_empty_right.validate().is_ok());
            let _ = dock.apply_layout_state(&legacy_empty_right);
            assert_eq!(
                dock.active_tab_in_region(PanelRegion::Right),
                Some(DockTabId::Static(StaticToolKind::Agent))
            );

            let closed_count = Rc::new(Cell::new(0usize));
            let closed_cb = Rc::clone(&closed_count);
            dock.set_callbacks(DockCallbacks {
                on_request_close_terminal: Rc::new(move |_| {
                    closed_cb.set(closed_cb.get() + 1);
                    true
                }),
                on_region_emptied: Rc::new(|_| {}),
                on_region_reveal: Rc::new(|_| {}),
                on_terminal_selected: Rc::new(|_| {}),
                on_terminal_moved: Rc::new(|_, _| {}),
                on_static_tool_shown: Rc::new(|_| {}),
                on_layout_changed: Rc::new(|| {}),
            });
            dock.close_terminal_tab(99);
            assert_eq!(closed_count.get(), 1);
            dock.teardown();
        },
    );
}

#[test]
fn tool_dock_pure_icon_strip_inline_add_and_multi_terminal_badges() {
    crate::platform::style::run_on_gtk_test_thread(
        "tool_dock_pure_icon_strip_inline_add_and_multi_terminal_badges",
        || {
            let dock = ToolDock::new(dummy_static_widgets());
            dock.apply_default_layout();

            // 纯单图标工具条：无内联关闭按钮、无悬停布局控制器、无可见文字标签、tooltip 完整
            let st = dock.inner.state.borrow();
            let files_entry = &st.entries[&DockTabId::Static(StaticToolKind::Files)];
            let search_entry = &st.entries[&DockTabId::Static(StaticToolKind::Search)];
            assert!(files_entry.chip.inner.selected.get());
            assert!(files_entry.chip.widget().has_css_class("selected"));
            assert!(!search_entry.chip.inner.selected.get());
            assert!(!search_entry.chip.widget().has_css_class("selected"));
            for (&tab_id, entry) in &st.entries {
                assert!(!widget_has_button_descendant(
                    entry.chip.widget().upcast_ref()
                ));
                assert!(!widget_has_motion_controller(
                    entry.chip.widget().upcast_ref()
                ));
                assert!(!widget_has_visible_non_badge_label(
                    entry.chip.widget().upcast_ref()
                ));
                if let DockTabId::Static(kind) = tab_id {
                    assert_eq!(
                        entry.chip.widget().tooltip_text().as_deref(),
                        Some(kind.title())
                    );
                }
            }
            drop(st);

            // `+` 按钮直接位于左右侧栏 strip_bar 末尾
            for region in PanelRegion::ALL {
                assert!(dock.region_has_add_button(region));
            }

            // 全部静态工具右键菜单仅包含另一侧栏移动项与关闭项（无底栏项）
            for kind in StaticToolKind::ALL {
                let id = DockTabId::Static(kind);
                let region = dock.static_tool_region(kind).expect("tool in layout");
                let labels = dock.context_menu_labels_for(id);
                assert_eq!(labels.len(), 3);
                assert!(labels.iter().any(|l| l == tr(Key::DockSplit)));
                assert!(labels.iter().any(|l| l == tr(Key::DockCloseTab)));
                for target in PanelRegion::ALL {
                    let move_lbl = tr(if target == PanelRegion::Left {
                        Key::DockMoveLeft
                    } else {
                        Key::DockMoveRight
                    })
                    .to_string();
                    if target == region {
                        assert!(!labels.iter().any(|l| l == &move_lbl));
                    } else {
                        assert!(labels.iter().any(|l| l == &move_lbl));
                    }
                }
            }

            // 多终端轻序号角标：1 个终端无角标 -> 2 个终端显示 1/2 -> 关闭其一退回无角标
            let t1_w: gtk4::Widget = gtk4::Box::new(gtk4::Orientation::Vertical, 0).upcast();
            dock.insert_terminal_tab(
                101,
                PanelRegion::Right,
                &t1_w,
                "Terminal",
                "utilities-terminal-symbolic",
            );
            assert_eq!(dock.tab_terminal_badge_text(DockTabId::Terminal(101)), None);
            assert_eq!(
                dock.tab_tooltip(DockTabId::Terminal(101)).as_deref(),
                Some(tr(Key::TermTabSingleTitle))
            );

            let t2_w: gtk4::Widget = gtk4::Box::new(gtk4::Orientation::Vertical, 0).upcast();
            dock.insert_terminal_tab(
                102,
                PanelRegion::Right,
                &t2_w,
                "Terminal",
                "utilities-terminal-symbolic",
            );
            assert_eq!(
                dock.tab_terminal_badge_text(DockTabId::Terminal(101))
                    .as_deref(),
                Some("1")
            );
            assert_eq!(
                dock.tab_terminal_badge_text(DockTabId::Terminal(102))
                    .as_deref(),
                Some("2")
            );
            assert_eq!(
                dock.tab_tooltip(DockTabId::Terminal(101)).as_deref(),
                Some(fmt1(Key::TermTabShellTitle, 1).as_str())
            );
            assert_eq!(
                dock.tab_tooltip(DockTabId::Terminal(102)).as_deref(),
                Some(fmt1(Key::TermTabShellTitle, 2).as_str())
            );

            dock.close_terminal_tab(101);
            assert_eq!(dock.tab_terminal_badge_text(DockTabId::Terminal(102)), None);
            assert_eq!(
                dock.tab_tooltip(DockTabId::Terminal(102)).as_deref(),
                Some(tr(Key::TermTabSingleTitle))
            );

            dock.teardown();
        },
    );
}

#[test]
fn l17b_f31_tool_dock_callbacks_release_state_borrow_before_invoke() {
    crate::editor::live_preview::tests::run_on_gtk_test_thread(
        "l17b_f31_tool_dock_callbacks_release_state_borrow_before_invoke",
        || {
            let dock = ToolDock::new(dummy_static_widgets());
            dock.apply_default_layout();

            let reveal_hits = Rc::new(Cell::new(0usize));
            let shown_hits = Rc::new(Cell::new(0usize));
            let dock_reenter = dock.clone();
            let reveal_hits_cb = Rc::clone(&reveal_hits);
            let shown_hits_cb = Rc::clone(&shown_hits);
            let dock_reenter2 = dock.clone();
            dock.set_callbacks(DockCallbacks {
                on_request_close_terminal: Rc::new(|_| true),
                on_region_emptied: Rc::new(|_| {}),
                on_region_reveal: Rc::new(move |_| {
                    reveal_hits_cb.set(reveal_hits_cb.get() + 1);
                    // 回调内同步可变借用 ToolDock state，若外层持 borrow() 将立即 BorrowMutError panic
                    let _ = dock_reenter.inner.state.borrow_mut();
                }),
                on_terminal_selected: Rc::new(|_| {}),
                on_terminal_moved: Rc::new(|_, _| {}),
                on_static_tool_shown: Rc::new(move |_| {
                    shown_hits_cb.set(shown_hits_cb.get() + 1);
                    let _ = dock_reenter2.inner.state.borrow_mut();
                }),
                on_layout_changed: Rc::new(|| {}),
            });

            // 再次 activate_static_tool + 同区 move_tab + select_terminal_tab 均不得重入 panic
            dock.activate_static_tool(StaticToolKind::Files);
            dock.move_tab(DockTabId::Static(StaticToolKind::Files), PanelRegion::Left);
            let term_w: gtk4::Widget = gtk4::Box::new(gtk4::Orientation::Vertical, 0).upcast();
            dock.insert_terminal_tab(
                99,
                PanelRegion::Right,
                &term_w,
                "sh",
                "utilities-terminal-symbolic",
            );
            dock.select_terminal_tab(99);

            assert!(reveal_hits.get() >= 3);
            assert!(shown_hits.get() >= 1);
            dock.teardown();
        },
    );
}

#[test]
fn l27a_a2_agent_tool_dock_icon_move_roundtrip_and_legacy_layout_recovery() {
    crate::platform::style::run_on_gtk_test_thread(
        "l27a_a2_agent_tool_dock_icon_move_roundtrip_and_legacy_layout_recovery",
        || {
            let display = gtk4::gdk::Display::default().expect("xvfb display");
            let icon_theme = gtk4::IconTheme::for_display(&display);
            assert!(
                icon_theme.has_icon(StaticToolKind::Agent.icon_name()),
                "Agent tool icon {:?} must exist in Adwaita icon theme",
                StaticToolKind::Agent.icon_name()
            );

            let dock = ToolDock::new(dummy_static_widgets());
            dock.apply_default_layout();
            for kind in StaticToolKind::ALL {
                let id = DockTabId::Static(kind);
                assert!(dock.tab_chip_widget(id).is_some());
                assert!(!dock.tab_has_visible_text_label(id));
                assert_eq!(dock.tab_tooltip(id).as_deref(), Some(kind.title()));
            }
            assert_eq!(
                dock.static_tool_region(StaticToolKind::Agent),
                Some(PanelRegion::Right)
            );
            assert_eq!(
                dock.active_tab_in_region(PanelRegion::Right),
                Some(DockTabId::Static(StaticToolKind::Outline))
            );

            // Move Agent to Left and back to Right and roundtrip layout.
            dock.move_tab(DockTabId::Static(StaticToolKind::Agent), PanelRegion::Left);
            assert_eq!(
                dock.static_tool_region(StaticToolKind::Agent),
                Some(PanelRegion::Left)
            );
            let layout_left = dock.export_layout_state(280.0, true, 280.0, true);
            assert!(layout_left.validate().is_ok());

            dock.move_tab(DockTabId::Static(StaticToolKind::Agent), PanelRegion::Right);
            assert_eq!(
                dock.static_tool_region(StaticToolKind::Agent),
                Some(PanelRegion::Right)
            );
            let layout_right = dock.export_layout_state(280.0, true, 280.0, true);
            assert!(layout_right.validate().is_ok());
            dock.apply_layout_state(&layout_right);
            assert_eq!(
                dock.static_tool_region(StaticToolKind::Agent),
                Some(PanelRegion::Right)
            );

            // Load a 1.4.0 legacy layout without "agent", then activate Agent.
            let legacy_layout = LayoutState {
                regions: BTreeMap::from([
                    (
                        "left".into(),
                        RegionLayout {
                            groups: vec![PanelGroup {
                                id: "left-main".into(),
                                tabs: vec!["files".into(), "search".into(), "tags".into()],
                                selected: "files".into(),
                            }],
                            visible: Some(true),
                            size: 260.0,
                        },
                    ),
                    (
                        "right".into(),
                        RegionLayout {
                            groups: vec![PanelGroup {
                                id: "right-main".into(),
                                tabs: vec!["outline".into(), "backlinks".into(), "changes".into()],
                                selected: "outline".into(),
                            }],
                            visible: Some(false),
                            size: 280.0,
                        },
                    ),
                    (
                        "bottom".into(),
                        RegionLayout {
                            groups: vec![PanelGroup {
                                id: "bottom-main".into(),
                                tabs: vec!["terminal".into()],
                                selected: "terminal".into(),
                            }],
                            visible: Some(false),
                            size: 240.0,
                        },
                    ),
                ]),
            };
            assert!(legacy_layout.validate().is_ok());
            let applied = dock.apply_layout_state(&legacy_layout);
            assert_eq!(applied.right_visible, Some(false));
            assert_eq!(dock.static_tool_region(StaticToolKind::Agent), None);
            assert_eq!(dock.preferred_terminal_region(), PanelRegion::Right);

            let revealed: Rc<RefCell<Vec<PanelRegion>>> = Rc::new(RefCell::new(Vec::new()));
            let revealed_cb = Rc::clone(&revealed);
            dock.set_callbacks(DockCallbacks {
                on_request_close_terminal: Rc::new(|_| true),
                on_region_emptied: Rc::new(|_| {}),
                on_region_reveal: Rc::new(move |region| revealed_cb.borrow_mut().push(region)),
                on_terminal_selected: Rc::new(|_| {}),
                on_terminal_moved: Rc::new(|_, _| {}),
                on_static_tool_shown: Rc::new(|_| {}),
                on_layout_changed: Rc::new(|| {}),
            });

            dock.activate_static_tool(StaticToolKind::Agent);
            assert_eq!(
                dock.static_tool_region(StaticToolKind::Agent),
                Some(PanelRegion::Right)
            );
            assert_eq!(
                dock.active_tab_in_region(PanelRegion::Right),
                Some(DockTabId::Static(StaticToolKind::Agent))
            );
            assert_eq!(&*revealed.borrow(), &[PanelRegion::Right]);

            dock.teardown();
        },
    );
}
