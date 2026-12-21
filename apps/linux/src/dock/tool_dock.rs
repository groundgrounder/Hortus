// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 统一单层工具标签容器：左右侧栏共用一套原生 GTK4 纯单图标工具条（内联末尾 `+`）
//! 与底层 `adw::TabView` 内容宿主；静态工具与终端实例平级同层、支持 `+` 添加、
//! 同侧多终端轻序号角标、右键菜单 / 中键关闭以及左右双栏无损迁移（`transfer_page`）。

use crate::core::{PanelRegion, StaticToolKind};
use crate::i18n::{Key, fmt1, tr};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_config::{LayoutState, PanelGroup, RegionLayout};
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DockTabId {
    Static(StaticToolKind),
    Terminal(u64),
}

impl DockTabId {
    pub fn encode(self) -> String {
        match self {
            Self::Static(kind) => format!("static:{}", kind.id()),
            Self::Terminal(id) => format!("term:{id}"),
        }
    }

    pub fn decode(raw: &str) -> Option<Self> {
        if let Some(rest) = raw.strip_prefix("static:") {
            return StaticToolKind::parse(rest).map(Self::Static);
        }
        if let Some(rest) = raw.strip_prefix("term:") {
            return rest.parse::<u64>().ok().map(Self::Terminal);
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppliedLayoutState {
    pub left_size: f64,
    pub right_size: f64,
    pub left_visible: Option<bool>,
    pub right_visible: Option<bool>,
}

#[derive(Clone)]
pub struct DockCallbacks {
    /// 返回 `true` 立即关闭该终端标签页；返回 `false` 保持标签页与子进程打开（由调用方弹确认后再调用 `force_close_terminal_tab`）。
    pub on_request_close_terminal: Rc<dyn Fn(u64) -> bool>,
    pub on_region_emptied: Rc<dyn Fn(PanelRegion)>,
    pub on_region_reveal: Rc<dyn Fn(PanelRegion)>,
    pub on_terminal_selected: Rc<dyn Fn(u64)>,
    pub on_terminal_moved: Rc<dyn Fn(u64, PanelRegion)>,
    pub on_static_tool_shown: Rc<dyn Fn(StaticToolKind)>,
    pub on_layout_changed: Rc<dyn Fn()>,
}

struct TabStripChipInner {
    region: Cell<PanelRegion>,
    root: gtk4::Box,
    term_badge: Option<gtk4::Label>,
    selected: Cell<bool>,
}

#[derive(Clone)]
struct TabStripChip {
    inner: Rc<TabStripChipInner>,
}

impl TabStripChip {
    fn sync_visual(&self) {
        let selected = self.inner.selected.get();
        if selected {
            self.inner.root.add_css_class("selected");
        } else {
            self.inner.root.remove_css_class("selected");
        }
    }

    fn set_selected(&self, selected: bool) {
        self.inner.selected.set(selected);
        self.sync_visual();
    }

    fn set_region(&self, region: PanelRegion) {
        self.inner.region.set(region);
    }

    fn set_tooltip_and_a11y(&self, title: &str) {
        self.inner.root.set_tooltip_text(Some(title));
        self.inner
            .root
            .update_property(&[gtk4::accessible::Property::Label(title)]);
    }

    fn set_terminal_badge(&self, ordinal: Option<usize>) {
        if let Some(ref badge) = self.inner.term_badge {
            match ordinal {
                Some(n) => {
                    badge.set_text(&n.to_string());
                    badge.set_visible(true);
                }
                None => {
                    badge.set_text("");
                    badge.set_visible(false);
                }
            }
        }
    }

    fn widget(&self) -> &gtk4::Box {
        &self.inner.root
    }
}

struct DockTabEntry {
    region: PanelRegion,
    page: adw::TabPage,
    title: String,
    chip: TabStripChip,
}

struct RegionWidgets {
    root: gtk4::Box,
    strip_bar: gtk4::Box,
    strip_scroll: gtk4::ScrolledWindow,
    tabs_box: gtk4::Box,
    tab_view: adw::TabView,
    content_stack: gtk4::Stack,
    add_btn: gtk4::MenuButton,
    add_menu: gio::Menu,
}

struct ActiveContextMenu {
    #[cfg(feature = "automation")]
    tab_id: DockTabId,
    popover: gtk4::PopoverMenu,
    _menu: gio::Menu,
}

struct ToolDockState {
    static_widgets: HashMap<StaticToolKind, gtk4::Widget>,
    entries: HashMap<DockTabId, DockTabEntry>,
    force_close_terminals: std::collections::HashSet<u64>,
    preferred_terminal_region: PanelRegion,
    /// F-16：在多组视觉 UI 落地前无损记住加载进来的多组 `layout.toml` 结构，
    /// 仅调宽或切换显隐时原样导出而不压平为单组 `left-main`/`right-main`。
    preserved_groups: BTreeMap<PanelRegion, Vec<PanelGroup>>,
    callbacks: Option<DockCallbacks>,
    suppress_callbacks: bool,
    disposing: bool,
}

struct ToolDockInner {
    regions: HashMap<PanelRegion, RegionWidgets>,
    state: RefCell<ToolDockState>,
    active_context_menu: RefCell<Option<ActiveContextMenu>>,
}

#[derive(Clone)]
pub struct ToolDock {
    inner: Rc<ToolDockInner>,
}

#[cfg(feature = "automation")]
#[derive(Clone, Debug, serde::Serialize)]
pub struct TabChipBounds {
    pub id: String,
    pub title: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub fits_in_strip: bool,
    pub selected: bool,
    pub has_close_button: bool,
    pub has_motion_controller: bool,
    pub label_visible: bool,
    pub ellipsized: bool,
}

#[cfg(feature = "automation")]
#[derive(Clone, Debug, serde::Serialize)]
pub struct StripLayoutMetrics {
    pub region: String,
    pub strip_width: f32,
    pub tabs: Vec<TabChipBounds>,
}

impl ToolDock {
    pub fn new(static_widgets: HashMap<StaticToolKind, gtk4::Widget>) -> Self {
        let mut regions = HashMap::new();
        for region in PanelRegion::ALL {
            regions.insert(region, Self::build_region_widgets(region));
        }

        let inner = Rc::new(ToolDockInner {
            regions,
            state: RefCell::new(ToolDockState {
                static_widgets,
                entries: HashMap::new(),
                force_close_terminals: std::collections::HashSet::new(),
                preferred_terminal_region: PanelRegion::Right,
                preserved_groups: BTreeMap::new(),
                callbacks: None,
                suppress_callbacks: false,
                disposing: false,
            }),
            active_context_menu: RefCell::new(None),
        });

        Self::bind_region_signals(&inner);
        Self::rebuild_add_menus(&inner);
        Self { inner }
    }

    fn build_region_widgets(region: PanelRegion) -> RegionWidgets {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.set_vexpand(true);
        root.set_hexpand(true);
        root.add_css_class("hortus-tool-region");
        root.add_css_class("hortus-sidebar-region");

        let tab_view = adw::TabView::new();
        tab_view.set_vexpand(true);
        tab_view.set_hexpand(true);
        tab_view.remove_shortcuts(adw::TabViewShortcuts::ALL_SHORTCUTS);

        // 纯单图标侧栏工具条 + 固定于末尾的内联 `+` 按钮（图标溢出滚动时 `+` 始终固定可见）
        let strip_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        strip_bar.add_css_class("hortus-tool-strip");
        strip_bar.set_widget_name(&format!("hortus-tool-strip-{}", region.id()));
        strip_bar.set_hexpand(true);

        let tabs_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 1);
        tabs_box.add_css_class("hortus-tool-tabs-box");
        tabs_box.set_hexpand(false);
        tabs_box.set_halign(if region == PanelRegion::Left {
            gtk4::Align::Start
        } else {
            gtk4::Align::End
        });
        tabs_box.set_valign(gtk4::Align::Center);

        let strip_scroll = gtk4::ScrolledWindow::new();
        strip_scroll.set_hexpand(true);
        strip_scroll.set_vexpand(false);
        strip_scroll.set_policy(gtk4::PolicyType::External, gtk4::PolicyType::Never);
        strip_scroll.set_propagate_natural_width(false);
        strip_scroll.set_propagate_natural_height(true);
        strip_scroll.set_min_content_width(0);
        strip_scroll.set_child(Some(&tabs_box));

        let add_menu = gio::Menu::new();
        let add_tooltip = match region {
            PanelRegion::Left => tr(Key::DockAddLeftTooltip),
            PanelRegion::Right => tr(Key::DockAddRightTooltip),
        };
        let add_btn = gtk4::MenuButton::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(add_tooltip)
            .menu_model(&add_menu)
            .valign(gtk4::Align::Center)
            .hexpand(false)
            .build();
        add_btn.add_css_class("flat");
        add_btn.add_css_class("hortus-tool-action-btn");
        add_btn.set_widget_name(&format!("hortus-tool-add-{}", region.id()));

        strip_bar.append(&strip_scroll);
        if region == PanelRegion::Left {
            strip_bar.append(&add_btn);
        } else {
            strip_bar.prepend(&add_btn);
        }

        let empty_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        empty_box.set_valign(gtk4::Align::Center);
        empty_box.set_halign(gtk4::Align::Center);
        empty_box.add_css_class("hortus-tool-empty");

        let empty_lbl = gtk4::Label::new(Some(tr(Key::DockEmptyLabel)));
        empty_lbl.add_css_class("dim-label");
        empty_lbl.add_css_class("caption");
        empty_lbl.set_wrap(true);
        empty_lbl.set_justify(gtk4::Justification::Center);
        let empty_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        empty_actions.set_halign(gtk4::Align::Center);
        let new_shell_btn = gtk4::Button::builder()
            .label(tr(Key::DockNewTerminal))
            .action_name("win.dock-new-shell")
            .action_target(&region.id().to_variant())
            .build();
        new_shell_btn.add_css_class("flat");
        new_shell_btn.add_css_class("caption");
        let new_agent_btn = gtk4::Button::builder()
            .label(tr(Key::MenuOpenAgentPanel))
            .action_name("win.dock-add-tool")
            .action_target(&format!("{}:{}", region.id(), StaticToolKind::Agent.id()).to_variant())
            .build();
        new_agent_btn.add_css_class("flat");
        new_agent_btn.add_css_class("caption");
        empty_actions.append(&new_shell_btn);
        empty_actions.append(&new_agent_btn);
        empty_box.append(&empty_lbl);
        empty_box.append(&empty_actions);

        let content_stack = gtk4::Stack::new();
        content_stack.set_hhomogeneous(false);
        content_stack.set_vexpand(true);
        content_stack.set_hexpand(true);
        content_stack.add_named(&tab_view, Some("tabs"));
        content_stack.add_named(&empty_box, Some("empty"));
        content_stack.set_visible_child_name("empty");

        root.append(&strip_bar);
        root.append(&content_stack);

        RegionWidgets {
            root,
            strip_bar,
            strip_scroll,
            tabs_box,
            tab_view,
            content_stack,
            add_btn,
            add_menu,
        }
    }

    fn build_tab_chip(
        inner: &Rc<ToolDockInner>,
        tab_id: DockTabId,
        region: PanelRegion,
        title: &str,
        icon_name: &str,
    ) -> TabStripChip {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        root.add_css_class("hortus-tool-tab");
        root.set_hexpand(false);
        root.set_overflow(gtk4::Overflow::Hidden);
        root.set_valign(gtk4::Align::Center);
        root.set_tooltip_text(Some(title));
        root.update_property(&[gtk4::accessible::Property::Label(title)]);

        let icon = gtk4::Image::from_icon_name(icon_name);
        icon.set_pixel_size(16);
        icon.set_halign(gtk4::Align::Center);
        icon.set_valign(gtk4::Align::Center);
        icon.set_hexpand(true);
        icon.set_vexpand(true);

        let term_badge = if matches!(tab_id, DockTabId::Terminal(_)) {
            let overlay = gtk4::Overlay::new();
            overlay.set_hexpand(true);
            overlay.set_vexpand(true);
            overlay.set_child(Some(&icon));

            let badge = gtk4::Label::new(None);
            badge.add_css_class("hortus-term-idx-badge");
            badge.set_halign(gtk4::Align::End);
            badge.set_valign(gtk4::Align::End);
            badge.set_can_target(false);
            badge.set_visible(false);
            overlay.add_overlay(&badge);
            overlay.set_measure_overlay(&badge, false);

            root.append(&overlay);
            Some(badge)
        } else {
            root.append(&icon);
            None
        };

        let chip = TabStripChip {
            inner: Rc::new(TabStripChipInner {
                region: Cell::new(region),
                root: root.clone(),
                term_badge,
                selected: Cell::new(false),
            }),
        };

        // 左键点击切换标签页（不注册悬停布局控制器，确保鼠标滑过标签栏纹丝不动）
        let left_click = gtk4::GestureClick::new();
        left_click.set_button(1);
        {
            let dock_weak = Rc::downgrade(inner);
            left_click.connect_released(move |_, _, _, _| {
                if let Some(this) = dock_weak.upgrade() {
                    Self::select_tab_impl(&this, tab_id);
                }
            });
        }
        root.add_controller(left_click);

        // 中键点击关闭标签页
        let mid_click = gtk4::GestureClick::new();
        mid_click.set_button(2);
        {
            let dock_weak = Rc::downgrade(inner);
            mid_click.connect_released(move |_, _, _, _| {
                if let Some(this) = dock_weak.upgrade() {
                    Self::close_tab_impl(&this, tab_id);
                }
            });
        }
        root.add_controller(mid_click);

        // 右键点击弹出独立 PopoverMenu（关闭时不清空 GMenu，由 idle_add_local_once 延迟卸载）
        let right_click = gtk4::GestureClick::new();
        right_click.set_button(3);
        {
            let dock_weak = Rc::downgrade(inner);
            right_click.connect_pressed(move |gesture, _, _, _| {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                if let Some(this) = dock_weak.upgrade() {
                    Self::show_context_menu_for_tab(&this, tab_id);
                }
            });
        }
        root.add_controller(right_click);

        chip
    }

    fn bind_region_signals(inner: &Rc<ToolDockInner>) {
        for (&region, rw) in &inner.regions {
            {
                let weak = Rc::downgrade(inner);
                rw.tab_view.connect_close_page(move |view, page| {
                    let Some(this) = weak.upgrade() else {
                        return glib::Propagation::Proceed;
                    };
                    if this.state.borrow().disposing {
                        return glib::Propagation::Proceed;
                    }
                    Self::handle_close_page(&this, region, view, page);
                    glib::Propagation::Stop
                });
            }
            {
                let weak = Rc::downgrade(inner);
                rw.tab_view.connect_selected_page_notify(move |view| {
                    let Some(this) = weak.upgrade() else { return };
                    if this.state.borrow().disposing {
                        return;
                    }
                    Self::sync_strip_selection(&this, region);
                    if this.state.borrow().suppress_callbacks {
                        return;
                    }
                    let Some(page) = view.selected_page() else {
                        return;
                    };
                    let tab_id = this
                        .state
                        .borrow()
                        .entries
                        .iter()
                        .find(|(_, entry)| entry.page == page)
                        .map(|(id, _)| *id);
                    if let Some(tab_id) = tab_id {
                        let cbs = this.state.borrow().callbacks.clone();
                        match tab_id {
                            DockTabId::Terminal(tid) => {
                                if let Some(ref cbs) = cbs {
                                    (cbs.on_terminal_selected)(tid);
                                }
                            }
                            DockTabId::Static(kind) => {
                                if let Some(ref cbs) = cbs {
                                    (cbs.on_static_tool_shown)(kind);
                                    (cbs.on_layout_changed)();
                                }
                            }
                        }
                    }
                });
            }
            if let Some(popover) = rw.add_btn.popover() {
                let weak = Rc::downgrade(inner);
                popover.connect_show(move |_| {
                    if let Some(this) = weak.upgrade() {
                        Self::rebuild_add_menus(&this);
                    }
                });
            }
        }
    }

    /// 刷新指定侧栏内全部终端标签的轻序号角标与 tooltip：
    /// - 仅有 1 个终端时隐藏角标，tooltip 显示「终端」/「Terminal」；
    /// - 存在 >= 2 个终端时按当前侧栏顺序显示 `1`, `2`, … 角标，tooltip 显示「终端 1」/「Terminal 1」等。
    fn sync_terminal_badges(inner: &Rc<ToolDockInner>, region: PanelRegion) {
        let Some(rw) = inner.regions.get(&region) else {
            return;
        };
        let n_pages = rw.tab_view.n_pages();
        let mut ordered_terms: Vec<(DockTabId, adw::TabPage, TabStripChip)> = Vec::new();
        {
            let st = inner.state.borrow();
            for idx in 0..n_pages {
                let page = rw.tab_view.nth_page(idx);
                if let Some((&tab_id, entry)) = st
                    .entries
                    .iter()
                    .find(|(id, e)| matches!(id, DockTabId::Terminal(_)) && e.page == page)
                {
                    ordered_terms.push((tab_id, entry.page.clone(), entry.chip.clone()));
                }
            }
        }
        let multi = ordered_terms.len() >= 2;
        let mut updates: Vec<(DockTabId, String)> = Vec::with_capacity(ordered_terms.len());
        for (idx, (tab_id, page, chip)) in ordered_terms.into_iter().enumerate() {
            let (badge_ord, title) = if multi {
                let ord = idx + 1;
                (Some(ord), fmt1(Key::TermTabShellTitle, ord))
            } else {
                (None, tr(Key::TermTabSingleTitle).to_string())
            };
            chip.set_terminal_badge(badge_ord);
            chip.set_tooltip_and_a11y(&title);
            page.set_title(&title);
            page.set_tooltip(&title);
            updates.push((tab_id, title));
        }
        if !updates.is_empty() {
            let mut st = inner.state.borrow_mut();
            for (tab_id, title) in updates {
                if let Some(entry) = st.entries.get_mut(&tab_id) {
                    entry.title = title;
                }
            }
        }
    }

    fn sync_strip_selection(inner: &Rc<ToolDockInner>, region: PanelRegion) {
        let Some(rw) = inner.regions.get(&region) else {
            return;
        };
        let selected_page = rw.tab_view.selected_page();
        let mut selected_chip: Option<gtk4::Box> = None;
        {
            let st = inner.state.borrow();
            for entry in st.entries.values() {
                if entry.region == region {
                    let is_sel = selected_page.as_ref() == Some(&entry.page);
                    entry.chip.set_selected(is_sel);
                    if is_sel {
                        selected_chip = Some(entry.chip.widget().clone());
                    }
                }
            }
        }
        if let Some(chip_widget) = selected_chip {
            Self::ensure_chip_visible(rw, &chip_widget);
        }
    }

    fn ensure_chip_visible(rw: &RegionWidgets, chip_widget: &gtk4::Box) {
        let Some(bounds) = chip_widget.compute_bounds(&rw.tabs_box) else {
            return;
        };
        let adj = rw.strip_scroll.hadjustment();
        let page_size = adj.page_size();
        if page_size <= 0.0 || adj.upper() <= page_size + 0.5 {
            return;
        }
        let left = f64::from(bounds.x());
        let right = left + f64::from(bounds.width());
        let cur = adj.value();
        if left < cur {
            adj.set_value(left.max(adj.lower()));
        } else if right > cur + page_size {
            adj.set_value((right - page_size).min(adj.upper() - page_size));
        }
    }

    fn select_tab_impl(inner: &Rc<ToolDockInner>, tab_id: DockTabId) {
        let info = inner
            .state
            .borrow()
            .entries
            .get(&tab_id)
            .map(|e| (e.region, e.page.clone()));
        let Some((region, page)) = info else {
            return;
        };
        if let Some(rw) = inner.regions.get(&region) {
            rw.tab_view.set_selected_page(&page);
        }
    }

    fn show_context_menu_for_tab(inner: &Rc<ToolDockInner>, tab_id: DockTabId) -> bool {
        if let Some(prev) = inner.active_context_menu.borrow_mut().take() {
            prev.popover.popdown();
            if prev.popover.parent().is_some() {
                prev.popover.unparent();
            }
        }
        let info = inner
            .state
            .borrow()
            .entries
            .get(&tab_id)
            .map(|e| (e.region, e.chip.widget().clone()));
        let Some((region, chip_widget)) = info else {
            return false;
        };
        let Some(rw) = inner.regions.get(&region) else {
            return false;
        };

        let menu = gio::Menu::new();
        Self::fill_context_menu_for_tab(&menu, region, tab_id);
        let popover = gtk4::PopoverMenu::from_model(Some(&menu));
        popover.set_has_arrow(true);
        // 挂载到不随标签迁移销毁的区域 root 容器，防止 move_tab 移除旧芯片时触发子控件未解绑警告。
        popover.set_parent(&rw.root);
        if let Some(rect) = chip_widget.compute_bounds(&rw.root) {
            let gdk_rect = gtk4::gdk::Rectangle::new(
                rect.x().round() as i32,
                rect.y().round() as i32,
                rect.width().round().max(1.0) as i32,
                rect.height().round().max(1.0) as i32,
            );
            popover.set_pointing_to(Some(&gdk_rect));
        }

        // 关键防坑：Popover 关闭时绝不在动作派发前清空 menu，仅在下一帧空闲安全 unparent 并释放。
        let dock_weak = Rc::downgrade(inner);
        let pop_weak = popover.downgrade();
        popover.connect_closed(move |_| {
            let dock_weak = dock_weak.clone();
            let pop_weak = pop_weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(pop) = pop_weak.upgrade() {
                    if pop.parent().is_some() {
                        pop.unparent();
                    }
                    if let Some(this) = dock_weak.upgrade() {
                        let mut slot = this.active_context_menu.borrow_mut();
                        if slot.as_ref().is_some_and(|ctx| ctx.popover == pop) {
                            *slot = None;
                        }
                    }
                }
            });
        });

        *inner.active_context_menu.borrow_mut() = Some(ActiveContextMenu {
            #[cfg(feature = "automation")]
            tab_id,
            popover: popover.clone(),
            _menu: menu,
        });
        if rw.root.native().and_then(|n| n.surface()).is_some() {
            popover.popup();
        }
        true
    }

    fn fill_context_menu_for_tab(menu: &gio::Menu, current_region: PanelRegion, tab_id: DockTabId) {
        menu.remove_all();
        let move_sec = gio::Menu::new();
        for target in PanelRegion::ALL {
            if target == current_region {
                continue;
            }
            let item = gio::MenuItem::new(Some(&fmt1(Key::DockMoveTabTo, target.title())), None);
            item.set_action_and_target_value(
                Some("win.dock-move-tab"),
                Some(&format!("{}:{}", target.id(), tab_id.encode()).to_variant()),
            );
            move_sec.append_item(&item);
        }
        menu.append_section(None, &move_sec);

        let close_sec = gio::Menu::new();
        let close_item = gio::MenuItem::new(Some(tr(Key::DockCloseTab)), None);
        close_item.set_action_and_target_value(
            Some("win.dock-close-tab"),
            Some(&tab_id.encode().to_variant()),
        );
        close_sec.append_item(&close_item);
        menu.append_section(None, &close_sec);
    }

    fn rebuild_add_menus(inner: &Rc<ToolDockInner>) {
        let locations: HashMap<StaticToolKind, PanelRegion> = {
            let st = inner.state.borrow();
            StaticToolKind::ALL
                .into_iter()
                .filter_map(|k| {
                    st.entries
                        .get(&DockTabId::Static(k))
                        .map(|entry| (k, entry.region))
                })
                .collect()
        };
        for (&region, rw) in &inner.regions {
            rw.add_menu.remove_all();

            let term_sec = gio::Menu::new();
            let shell_item = gio::MenuItem::new(Some(tr(Key::DockNewTerminal)), None);
            shell_item.set_action_and_target_value(
                Some("win.dock-new-shell"),
                Some(&region.id().to_variant()),
            );
            term_sec.append_item(&shell_item);
            rw.add_menu.append_section(None, &term_sec);

            let tools_sec = gio::Menu::new();
            for tool in StaticToolKind::ALL {
                let label = match locations.get(&tool) {
                    None => tool.title().to_string(),
                    Some(cur) if *cur == region => fmt1(Key::DockToolHere, tool.title()),
                    Some(_) => fmt1(Key::DockToolMoveHere, tool.title()),
                };
                let item = gio::MenuItem::new(Some(&label), None);
                item.set_action_and_target_value(
                    Some("win.dock-add-tool"),
                    Some(&format!("{}:{}", region.id(), tool.id()).to_variant()),
                );
                tools_sec.append_item(&item);
            }
            rw.add_menu
                .append_section(Some(tr(Key::DockToolsSection)), &tools_sec);
        }
    }

    pub fn set_callbacks(&self, callbacks: DockCallbacks) {
        self.inner.state.borrow_mut().callbacks = Some(callbacks);
    }

    pub fn region_widget(&self, region: PanelRegion) -> &gtk4::Box {
        &self.inner.regions[&region].root
    }

    pub fn apply_default_layout(&self) {
        self.inner.state.borrow_mut().suppress_callbacks = true;
        for kind in StaticToolKind::ALL {
            Self::insert_or_move_static_impl(
                &self.inner,
                kind,
                kind.default_region(),
                false,
                false,
            );
        }
        if let Some(first) = self
            .inner
            .state
            .borrow()
            .entries
            .get(&DockTabId::Static(StaticToolKind::Files))
            .map(|e| e.page.clone())
        {
            self.inner.regions[&PanelRegion::Left]
                .tab_view
                .set_selected_page(&first);
        }
        if let Some(first) = self
            .inner
            .state
            .borrow()
            .entries
            .get(&DockTabId::Static(StaticToolKind::Outline))
            .map(|e| e.page.clone())
        {
            self.inner.regions[&PanelRegion::Right]
                .tab_view
                .set_selected_page(&first);
        }
        for region in PanelRegion::ALL {
            Self::sync_strip_selection(&self.inner, region);
        }
        self.inner.state.borrow_mut().preferred_terminal_region = PanelRegion::Right;
        self.inner.state.borrow_mut().suppress_callbacks = false;
        Self::rebuild_add_menus(&self.inner);
    }

    /// 恢复已保存的 `LayoutState`（仅静态工具与 `"terminal"` 区域偏好，绝不恢复动态终端 PTY）。
    /// 若旧 `layout.toml` 的 `"bottom"` 含有静态工具或 `"terminal"`，自动无损迁入 `PanelRegion::Right`
    /// （去重且保留右栏原有有效选中静态工具，仅当右栏原本无选中项时采用迁移项选中态）。
    pub fn apply_layout_state(&self, layout: &LayoutState) -> AppliedLayoutState {
        self.inner.state.borrow_mut().suppress_callbacks = true;
        // 先关闭全部静态工具页（保留 static_widgets），再按布局文件重新挂载。
        let static_pages: Vec<(PanelRegion, adw::TabPage, TabStripChip)> = {
            let mut st = self.inner.state.borrow_mut();
            let mut out = Vec::new();
            for kind in StaticToolKind::ALL {
                if let Some(entry) = st.entries.remove(&DockTabId::Static(kind)) {
                    out.push((entry.region, entry.page, entry.chip));
                }
            }
            out
        };
        for (region, page, chip) in static_pages {
            if let Some(rw) = self.inner.regions.get(&region) {
                rw.tabs_box.remove(chip.widget());
                rw.tab_view.close_page(&page);
            }
        }

        let mut preferred_term = PanelRegion::Right;
        let mut left_selected_static: Option<StaticToolKind> = None;
        let mut right_selected_static: Option<StaticToolKind> = None;
        for region in PanelRegion::ALL {
            let Some(rl) = layout.regions.get(region.id()) else {
                continue;
            };
            let mut selected_static: Option<StaticToolKind> = None;
            for group in &rl.groups {
                for tab_name in &group.tabs {
                    if tab_name == "terminal" {
                        preferred_term = region;
                        continue;
                    }
                    if let Some(kind) = StaticToolKind::parse(tab_name) {
                        Self::insert_or_move_static_impl(&self.inner, kind, region, false, false);
                        if tab_name == &group.selected {
                            selected_static = Some(kind);
                        }
                    }
                }
            }
            match region {
                PanelRegion::Left => left_selected_static = selected_static,
                PanelRegion::Right => right_selected_static = selected_static,
            }
        }

        // 旧 layout.toml 的 `"bottom"` 静态工具与 `"terminal"` 无损迁入右侧栏
        let mut migrated_from_bottom = false;
        let mut migrated_right_selected: Option<StaticToolKind> = None;
        if let Some(bottom_rl) = layout.regions.get("bottom") {
            for group in &bottom_rl.groups {
                for tab_name in &group.tabs {
                    if tab_name == "terminal" {
                        preferred_term = PanelRegion::Right;
                        migrated_from_bottom = true;
                        continue;
                    }
                    if let Some(kind) = StaticToolKind::parse(tab_name) {
                        migrated_from_bottom = true;
                        if self.static_tool_region(kind).is_none() {
                            Self::insert_or_move_static_impl(
                                &self.inner,
                                kind,
                                PanelRegion::Right,
                                false,
                                false,
                            );
                        }
                        if tab_name == &group.selected
                            && self.static_tool_region(kind) == Some(PanelRegion::Right)
                        {
                            migrated_right_selected = Some(kind);
                        }
                    }
                }
            }
        }

        // F-16：无损记录已加载的合法多组结构（受 bottom 迁移影响的右侧除外）。
        let mut preserved_groups = BTreeMap::new();
        for region in PanelRegion::ALL {
            if region == PanelRegion::Right && migrated_from_bottom {
                continue;
            }
            if let Some(rl) = layout.regions.get(region.id())
                && rl.groups.len() > 1
            {
                preserved_groups.insert(region, rl.groups.clone());
            }
        }

        for (region, selected_opt) in [
            (PanelRegion::Left, left_selected_static),
            (
                PanelRegion::Right,
                right_selected_static.or(migrated_right_selected),
            ),
        ] {
            if let Some(sel_kind) = selected_opt
                && let Some(page) = self
                    .inner
                    .state
                    .borrow()
                    .entries
                    .get(&DockTabId::Static(sel_kind))
                    .map(|e| e.page.clone())
                && let Some(rw) = self.inner.regions.get(&region)
            {
                rw.tab_view.set_selected_page(&page);
            }
        }

        for region in PanelRegion::ALL {
            Self::sync_strip_selection(&self.inner, region);
            Self::sync_region_empty_stack(&self.inner, region);
        }
        {
            let mut st = self.inner.state.borrow_mut();
            st.preferred_terminal_region = preferred_term;
            st.preserved_groups = preserved_groups;
            st.suppress_callbacks = false;
        }
        Self::rebuild_add_menus(&self.inner);

        let left = layout.regions.get("left");
        let right = layout.regions.get("right");
        AppliedLayoutState {
            left_size: left.map(|r| r.size.clamp(180.0, 480.0)).unwrap_or(280.0),
            right_size: right.map(|r| r.size.clamp(180.0, 480.0)).unwrap_or(280.0),
            left_visible: left.and_then(|r| r.visible),
            right_visible: right.and_then(|r| r.visible),
        }
    }

    pub fn export_layout_state(
        &self,
        left_size: f64,
        left_visible: bool,
        right_size: f64,
        right_visible: bool,
    ) -> LayoutState {
        let st = self.inner.state.borrow();
        let mut regions = BTreeMap::new();
        for region in PanelRegion::ALL {
            let rw = &self.inner.regions[&region];
            let n_pages = rw.tab_view.n_pages();
            let mut tabs = Vec::new();
            let mut selected_tab: Option<String> = None;
            let active_page = rw.tab_view.selected_page();
            for idx in 0..n_pages {
                let page = rw.tab_view.nth_page(idx);
                if let Some((DockTabId::Static(kind), _)) =
                    st.entries.iter().find(|(_, entry)| entry.page == page)
                {
                    let id_str = kind.id().to_string();
                    if active_page.as_ref() == Some(&page) {
                        selected_tab = Some(id_str.clone());
                    }
                    tabs.push(id_str);
                }
            }
            if st.preferred_terminal_region == region {
                tabs.push("terminal".to_string());
                if selected_tab.is_none() {
                    selected_tab = Some("terminal".to_string());
                }
            }
            let preserved_match = st.preserved_groups.get(&region).and_then(|groups| {
                if groups.is_empty() {
                    return None;
                }
                let mut expected: Vec<String> =
                    groups.iter().flat_map(|g| g.tabs.iter().cloned()).collect();
                let mut current = tabs.clone();
                expected.sort();
                current.sort();
                (expected == current).then(|| groups.clone())
            });
            let groups = if let Some(preserved) = preserved_match {
                preserved
            } else if tabs.is_empty() {
                Vec::new()
            } else {
                let selected = selected_tab.unwrap_or_else(|| tabs[0].clone());
                vec![PanelGroup {
                    id: format!("{}-main", region.id()),
                    tabs,
                    selected,
                }]
            };
            let (size, visible) = match region {
                PanelRegion::Left => (left_size.clamp(180.0, 480.0), Some(left_visible)),
                PanelRegion::Right => (right_size.clamp(180.0, 480.0), Some(right_visible)),
            };
            regions.insert(
                region.id().to_string(),
                RegionLayout {
                    groups,
                    visible,
                    size,
                },
            );
        }
        // 保持与共享 crates/hortus-config LayoutState::validate() 及 macOS 跨端兼容的合法空占位
        regions.insert(
            "bottom".to_string(),
            RegionLayout {
                groups: Vec::new(),
                visible: Some(false),
                size: 230.0,
            },
        );
        LayoutState { regions }
    }

    pub fn open_or_move_static_tool(
        &self,
        kind: StaticToolKind,
        target_region: PanelRegion,
        reveal: bool,
    ) {
        Self::insert_or_move_static_impl(&self.inner, kind, target_region, true, reveal);
    }

    pub fn activate_static_tool(&self, kind: StaticToolKind) {
        let region = self
            .static_tool_region(kind)
            .unwrap_or_else(|| kind.default_region());
        Self::insert_or_move_static_impl(&self.inner, kind, region, true, true);
    }

    fn insert_or_move_static_impl(
        inner: &Rc<ToolDockInner>,
        kind: StaticToolKind,
        target_region: PanelRegion,
        activate: bool,
        reveal: bool,
    ) {
        let tab_id = DockTabId::Static(kind);
        let existing_region = inner.state.borrow().entries.get(&tab_id).map(|e| e.region);
        if let Some(src_region) = existing_region {
            if src_region == target_region {
                if activate
                    && let Some(page) = inner
                        .state
                        .borrow()
                        .entries
                        .get(&tab_id)
                        .map(|e| e.page.clone())
                    && let Some(rw) = inner.regions.get(&target_region)
                {
                    rw.tab_view.set_selected_page(&page);
                }
                let cbs = inner.state.borrow().callbacks.clone();
                if let Some(ref cbs) = cbs {
                    if reveal {
                        (cbs.on_region_reveal)(target_region);
                    }
                    if activate {
                        (cbs.on_static_tool_shown)(kind);
                    }
                }
                return;
            }
            Self::move_tab_impl(inner, tab_id, target_region, reveal);
            return;
        }

        let widget = inner.state.borrow().static_widgets.get(&kind).cloned();
        let Some(widget) = widget else {
            return;
        };
        let Some(rw) = inner.regions.get(&target_region) else {
            return;
        };
        let page = rw.tab_view.append(&widget);
        page.set_title(kind.title());
        page.set_icon(Some(&gio::ThemedIcon::new(kind.icon_name())));
        page.set_tooltip(kind.title());
        let chip =
            Self::build_tab_chip(inner, tab_id, target_region, kind.title(), kind.icon_name());
        rw.tabs_box.append(chip.widget());
        inner.state.borrow_mut().entries.insert(
            tab_id,
            DockTabEntry {
                region: target_region,
                page: page.clone(),
                title: kind.title().to_string(),
                chip,
            },
        );
        Self::sync_region_empty_stack(inner, target_region);
        if activate {
            rw.tab_view.set_selected_page(&page);
        }
        Self::sync_strip_selection(inner, target_region);
        let suppress = inner.state.borrow().suppress_callbacks;
        if !suppress {
            inner
                .state
                .borrow_mut()
                .preserved_groups
                .remove(&target_region);
            Self::rebuild_add_menus(inner);
            let cbs = inner.state.borrow().callbacks.clone();
            if let Some(ref cbs) = cbs {
                if reveal {
                    (cbs.on_region_reveal)(target_region);
                }
                if activate {
                    (cbs.on_static_tool_shown)(kind);
                }
                (cbs.on_layout_changed)();
            }
        }
    }

    pub fn move_tab(&self, tab_id: DockTabId, target_region: PanelRegion) {
        Self::move_tab_impl(&self.inner, tab_id, target_region, true);
    }

    fn move_tab_impl(
        inner: &Rc<ToolDockInner>,
        tab_id: DockTabId,
        target_region: PanelRegion,
        reveal: bool,
    ) {
        let info = inner
            .state
            .borrow()
            .entries
            .get(&tab_id)
            .map(|e| (e.region, e.page.clone(), e.chip.clone()));
        let Some((src_region, page, chip)) = info else {
            return;
        };
        let Some(target_rw) = inner.regions.get(&target_region) else {
            return;
        };
        if src_region == target_region {
            target_rw.tab_view.set_selected_page(&page);
            Self::sync_strip_selection(inner, target_region);
            let cbs = inner.state.borrow().callbacks.clone();
            if reveal && let Some(ref cbs) = cbs {
                (cbs.on_region_reveal)(target_region);
            }
            return;
        }
        let Some(src_rw) = inner.regions.get(&src_region) else {
            return;
        };

        inner.state.borrow_mut().suppress_callbacks = true;
        src_rw.tabs_box.remove(chip.widget());
        let pos = target_rw.tab_view.n_pages();
        src_rw
            .tab_view
            .transfer_page(&page, &target_rw.tab_view, pos);
        chip.set_region(target_region);
        target_rw.tabs_box.append(chip.widget());
        if let Some(entry) = inner.state.borrow_mut().entries.get_mut(&tab_id) {
            entry.region = target_region;
        }
        if matches!(tab_id, DockTabId::Terminal(_)) {
            inner.state.borrow_mut().preferred_terminal_region = target_region;
        }
        {
            let mut st = inner.state.borrow_mut();
            st.preserved_groups.remove(&src_region);
            st.preserved_groups.remove(&target_region);
        }
        target_rw.tab_view.set_selected_page(&page);
        if matches!(tab_id, DockTabId::Terminal(_)) {
            Self::sync_terminal_badges(inner, src_region);
            Self::sync_terminal_badges(inner, target_region);
        }
        Self::sync_strip_selection(inner, src_region);
        Self::sync_strip_selection(inner, target_region);
        Self::sync_region_empty_stack(inner, src_region);
        Self::sync_region_empty_stack(inner, target_region);
        inner.state.borrow_mut().suppress_callbacks = false;

        Self::rebuild_add_menus(inner);
        let src_empty = src_rw.tab_view.n_pages() == 0;
        let cbs = inner.state.borrow().callbacks.clone();
        if let Some(ref cbs) = cbs {
            if src_empty {
                (cbs.on_region_emptied)(src_region);
            }
            if reveal {
                (cbs.on_region_reveal)(target_region);
            }
            match tab_id {
                DockTabId::Terminal(tid) => {
                    (cbs.on_terminal_moved)(tid, target_region);
                    (cbs.on_terminal_selected)(tid);
                }
                DockTabId::Static(kind) => {
                    (cbs.on_static_tool_shown)(kind);
                }
            }
            (cbs.on_layout_changed)();
        }
    }

    pub fn close_tab(&self, tab_id: DockTabId) {
        Self::close_tab_impl(&self.inner, tab_id);
    }

    fn close_tab_impl(inner: &Rc<ToolDockInner>, tab_id: DockTabId) {
        let info = inner
            .state
            .borrow()
            .entries
            .get(&tab_id)
            .map(|e| (e.region, e.page.clone()));
        let Some((region, page)) = info else {
            return;
        };
        if let Some(rw) = inner.regions.get(&region) {
            rw.tab_view.close_page(&page);
        }
    }

    fn handle_close_page(
        inner: &Rc<ToolDockInner>,
        region: PanelRegion,
        view: &adw::TabView,
        page: &adw::TabPage,
    ) {
        let (tab_id, suppress_callbacks, forced_terminal, cbs) = {
            let mut st = inner.state.borrow_mut();
            let id = st
                .entries
                .iter()
                .find(|(_, entry)| &entry.page == page)
                .map(|(k, _)| *k);
            let forced = match id {
                Some(DockTabId::Terminal(tid)) => st.force_close_terminals.remove(&tid),
                _ => false,
            };
            (id, st.suppress_callbacks, forced, st.callbacks.clone())
        };

        if !suppress_callbacks
            && !forced_terminal
            && let Some(DockTabId::Terminal(tid)) = tab_id
            && let Some(ref cbs) = cbs
            && !(cbs.on_request_close_terminal)(tid)
        {
            view.close_page_finish(page, false);
            return;
        }

        let removed_chip =
            tab_id.and_then(|k| inner.state.borrow_mut().entries.remove(&k).map(|e| e.chip));
        if let Some(chip) = removed_chip
            && let Some(rw) = inner.regions.get(&region)
        {
            rw.tabs_box.remove(chip.widget());
        }
        view.close_page_finish(page, true);
        if matches!(tab_id, Some(DockTabId::Terminal(_))) {
            Self::sync_terminal_badges(inner, region);
        }
        Self::sync_strip_selection(inner, region);
        Self::sync_region_empty_stack(inner, region);
        if suppress_callbacks {
            return;
        }
        Self::rebuild_add_menus(inner);

        if let Some(ref cbs) = cbs {
            if matches!(tab_id, Some(DockTabId::Static(_))) {
                inner.state.borrow_mut().preserved_groups.remove(&region);
                (cbs.on_layout_changed)();
            }
            if view.n_pages() == 0 {
                (cbs.on_region_emptied)(region);
            }
        }
    }

    pub fn insert_terminal_tab(
        &self,
        term_id: u64,
        region: PanelRegion,
        widget: &gtk4::Widget,
        title: &str,
        icon_name: &str,
    ) {
        let Some(rw) = self.inner.regions.get(&region) else {
            return;
        };
        let tab_id = DockTabId::Terminal(term_id);
        let page = rw.tab_view.append(widget);
        page.set_title(title);
        page.set_icon(Some(&gio::ThemedIcon::new(icon_name)));
        page.set_tooltip(title);
        let chip = Self::build_tab_chip(&self.inner, tab_id, region, title, icon_name);
        rw.tabs_box.append(chip.widget());
        {
            let mut st = self.inner.state.borrow_mut();
            st.entries.insert(
                tab_id,
                DockTabEntry {
                    region,
                    page: page.clone(),
                    title: title.to_string(),
                    chip,
                },
            );
            if st.preferred_terminal_region != region {
                st.preferred_terminal_region = region;
            }
        }
        Self::sync_terminal_badges(&self.inner, region);
        Self::sync_region_empty_stack(&self.inner, region);
        rw.tab_view.set_selected_page(&page);
        Self::sync_strip_selection(&self.inner, region);
        let cbs = self.inner.state.borrow().callbacks.clone();
        if let Some(ref cbs) = cbs {
            (cbs.on_region_reveal)(region);
            (cbs.on_layout_changed)();
        }
    }

    pub fn select_terminal_tab(&self, term_id: u64) {
        let info = self
            .inner
            .state
            .borrow()
            .entries
            .get(&DockTabId::Terminal(term_id))
            .map(|e| (e.region, e.page.clone()));
        let Some((region, page)) = info else {
            return;
        };
        if let Some(rw) = self.inner.regions.get(&region) {
            rw.tab_view.set_selected_page(&page);
            Self::sync_strip_selection(&self.inner, region);
        }
        let cbs = self.inner.state.borrow().callbacks.clone();
        if let Some(ref cbs) = cbs {
            (cbs.on_region_reveal)(region);
        }
    }

    pub fn close_terminal_tab(&self, term_id: u64) {
        self.close_tab(DockTabId::Terminal(term_id));
    }

    pub fn force_close_terminal_tab(&self, term_id: u64) {
        self.inner
            .state
            .borrow_mut()
            .force_close_terminals
            .insert(term_id);
        Self::close_tab_impl(&self.inner, DockTabId::Terminal(term_id));
    }

    fn sync_region_empty_stack(inner: &Rc<ToolDockInner>, region: PanelRegion) {
        if let Some(rw) = inner.regions.get(&region) {
            let name = if rw.tab_view.n_pages() > 0 {
                "tabs"
            } else {
                "empty"
            };
            rw.content_stack.set_visible_child_name(name);
        }
    }

    pub fn tab_count(&self, region: PanelRegion) -> usize {
        self.inner
            .regions
            .get(&region)
            .map(|rw| rw.tab_view.n_pages() as usize)
            .unwrap_or(0)
    }

    pub fn static_tool_region(&self, kind: StaticToolKind) -> Option<PanelRegion> {
        self.inner
            .state
            .borrow()
            .entries
            .get(&DockTabId::Static(kind))
            .map(|e| e.region)
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn tab_region(&self, tab_id: DockTabId) -> Option<PanelRegion> {
        self.inner
            .state
            .borrow()
            .entries
            .get(&tab_id)
            .map(|e| e.region)
    }

    pub fn active_tab_in_region(&self, region: PanelRegion) -> Option<DockTabId> {
        let page = self.inner.regions.get(&region)?.tab_view.selected_page()?;
        self.inner
            .state
            .borrow()
            .entries
            .iter()
            .find(|(_, e)| e.region == region && e.page == page)
            .map(|(id, _)| *id)
    }

    pub fn preferred_terminal_region(&self) -> PanelRegion {
        self.inner.state.borrow().preferred_terminal_region
    }

    pub fn teardown(&self) {
        if let Some(ctx) = self.inner.active_context_menu.borrow_mut().take() {
            ctx.popover.popdown();
            if ctx.popover.parent().is_some() {
                ctx.popover.unparent();
            }
        }
        {
            let mut st = self.inner.state.borrow_mut();
            st.disposing = true;
            st.callbacks = None;
            for (_, entry) in st.entries.drain() {
                if let Some(rw) = self.inner.regions.get(&entry.region) {
                    rw.tabs_box.remove(entry.chip.widget());
                }
            }
            st.static_widgets.clear();
        }
        for rw in self.inner.regions.values() {
            rw.add_btn.popdown();
            rw.add_menu.remove_all();
        }
    }

    #[cfg(test)]
    pub fn tabs_in_region(&self, region: PanelRegion) -> Vec<DockTabId> {
        let Some(rw) = self.inner.regions.get(&region) else {
            return Vec::new();
        };
        let st = self.inner.state.borrow();
        let mut out = Vec::new();
        for idx in 0..rw.tab_view.n_pages() {
            let page = rw.tab_view.nth_page(idx);
            if let Some((&tab_id, _)) = st.entries.iter().find(|(_, e)| e.page == page) {
                out.push(tab_id);
            }
        }
        out
    }

    pub fn strip_bar_widget(&self, region: PanelRegion) -> Option<gtk4::Box> {
        self.inner
            .regions
            .get(&region)
            .map(|rw| rw.strip_bar.clone())
    }

    #[cfg(test)]
    pub fn tab_chip_widget(&self, tab_id: DockTabId) -> Option<gtk4::Box> {
        self.inner
            .state
            .borrow()
            .entries
            .get(&tab_id)
            .map(|e| e.chip.widget().clone())
    }

    #[cfg(test)]
    pub fn tab_tooltip(&self, tab_id: DockTabId) -> Option<String> {
        self.inner
            .state
            .borrow()
            .entries
            .get(&tab_id)
            .and_then(|e| e.chip.widget().tooltip_text().map(|s| s.to_string()))
    }

    #[cfg(test)]
    pub fn tab_terminal_badge_text(&self, tab_id: DockTabId) -> Option<String> {
        self.inner
            .state
            .borrow()
            .entries
            .get(&tab_id)
            .and_then(|e| e.chip.inner.term_badge.as_ref())
            .filter(|b| b.is_visible())
            .map(|b| b.text().to_string())
    }

    #[cfg(test)]
    pub fn tab_has_visible_text_label(&self, tab_id: DockTabId) -> bool {
        let Some(chip) = self.tab_chip_widget(tab_id) else {
            return false;
        };
        widget_has_visible_non_badge_label(chip.upcast_ref())
    }

    #[cfg(feature = "automation")]
    pub fn region_tab_titles(&self, region: PanelRegion) -> Vec<String> {
        let Some(rw) = self.inner.regions.get(&region) else {
            return Vec::new();
        };
        (0..rw.tab_view.n_pages())
            .map(|idx| rw.tab_view.nth_page(idx).title().to_string())
            .collect()
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn region_has_add_button(&self, region: PanelRegion) -> bool {
        self.inner.regions.get(&region).is_some_and(|rw| {
            rw.add_btn.property::<bool>("visible")
                && rw.strip_bar.property::<bool>("visible")
                && rw
                    .add_btn
                    .parent()
                    .is_some_and(|p| p == rw.strip_bar.upcast_ref::<gtk4::Widget>().clone())
        })
    }

    #[cfg(feature = "automation")]
    pub fn region_visible_tab_bars(&self, region: PanelRegion) -> usize {
        let Some(rw) = self.inner.regions.get(&region) else {
            return 0;
        };
        let adw_bars = count_adw_tab_bars_in_widget(rw.root.upcast_ref::<gtk4::Widget>());
        if adw_bars > 0 {
            return adw_bars + 100;
        }
        count_strips_in_widget(rw.root.upcast_ref::<gtk4::Widget>())
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn add_menu_labels(&self, region: PanelRegion) -> Vec<String> {
        Self::rebuild_add_menus(&self.inner);
        let Some(rw) = self.inner.regions.get(&region) else {
            return Vec::new();
        };
        collect_menu_labels(rw.add_menu.upcast_ref())
    }

    #[cfg(test)]
    pub fn context_menu_labels_for(&self, tab_id: DockTabId) -> Vec<String> {
        let Some(region) = self.tab_region(tab_id) else {
            return Vec::new();
        };
        let menu = gio::Menu::new();
        Self::fill_context_menu_for_tab(&menu, region, tab_id);
        collect_menu_labels(menu.upcast_ref())
    }

    #[cfg(feature = "automation")]
    pub fn open_tab_context_menu(&self, tab_id: DockTabId) -> bool {
        Self::show_context_menu_for_tab(&self.inner, tab_id)
    }

    #[cfg(feature = "automation")]
    pub fn active_context_menu_popover(&self) -> Option<(DockTabId, gtk4::PopoverMenu)> {
        self.inner
            .active_context_menu
            .borrow()
            .as_ref()
            .map(|ctx| (ctx.tab_id, ctx.popover.clone()))
    }

    #[cfg(feature = "automation")]
    pub fn activate_context_menu_item(&self, label_text: &str) -> bool {
        let Some(popover) = self
            .inner
            .active_context_menu
            .borrow()
            .as_ref()
            .map(|ctx| ctx.popover.clone())
        else {
            return false;
        };
        if !popover.is_visible() {
            return false;
        }
        let Some(model) = popover.menu_model() else {
            return false;
        };
        let Some((action_name, target_opt)) = find_menu_action(&model, label_text) else {
            return false;
        };
        if !action_name.starts_with("win.dock-") || target_opt.is_none() {
            return false;
        }
        if let Some(btn) = find_popover_item_widget(popover.upcast_ref(), label_text) {
            return btn.activate();
        }
        false
    }

    #[cfg(feature = "automation")]
    pub fn active_context_menu_labels(&self) -> Vec<String> {
        let Some(popover) = self
            .inner
            .active_context_menu
            .borrow()
            .as_ref()
            .map(|ctx| ctx.popover.clone())
        else {
            return Vec::new();
        };
        let Some(model) = popover.menu_model() else {
            return Vec::new();
        };
        collect_menu_labels(&model)
    }

    #[cfg(feature = "automation")]
    pub fn measure_strip_tab_bounds(&self, region: PanelRegion) -> Option<StripLayoutMetrics> {
        let rw = self.inner.regions.get(&region)?;
        let strip_width = rw.strip_scroll.width() as f32;
        let st = self.inner.state.borrow();
        let n_pages = rw.tab_view.n_pages();
        let mut tabs = Vec::with_capacity(n_pages as usize);
        for idx in 0..n_pages {
            let page = rw.tab_view.nth_page(idx);
            let Some((&tab_id, entry)) = st.entries.iter().find(|(_, e)| e.page == page) else {
                continue;
            };
            let chip_w = entry.chip.widget();
            if let Some(bounds) = chip_w.compute_bounds(&rw.strip_scroll) {
                let x = bounds.x();
                let y = bounds.y();
                let width = bounds.width();
                let height = bounds.height();
                let fits_in_strip = x >= -0.5 && x + width <= strip_width + 0.5;
                tabs.push(TabChipBounds {
                    id: tab_id.encode(),
                    title: entry.title.clone(),
                    x,
                    y,
                    width,
                    height,
                    fits_in_strip,
                    selected: entry.chip.inner.selected.get(),
                    has_close_button: widget_has_button_descendant(chip_w.upcast_ref()),
                    has_motion_controller: widget_has_motion_controller(chip_w.upcast_ref()),
                    label_visible: false,
                    ellipsized: false,
                });
            }
        }
        Some(StripLayoutMetrics {
            region: region.id().to_string(),
            strip_width,
            tabs,
        })
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn popup_add_menu(&self, region: PanelRegion) -> bool {
        Self::rebuild_add_menus(&self.inner);
        let Some(rw) = self.inner.regions.get(&region) else {
            return false;
        };
        rw.add_btn.popup();
        true
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn popdown_add_menu(&self, region: PanelRegion) {
        if let Some(rw) = self.inner.regions.get(&region) {
            rw.add_btn.popdown();
        }
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn add_button_widget(&self, region: PanelRegion) -> Option<gtk4::MenuButton> {
        self.inner.regions.get(&region).map(|rw| rw.add_btn.clone())
    }
}

#[cfg(test)]
fn widget_has_visible_non_badge_label(root: &gtk4::Widget) -> bool {
    if let Some(lbl) = root.downcast_ref::<gtk4::Label>()
        && lbl.is_visible()
        && !lbl.has_css_class("hortus-term-idx-badge")
    {
        return true;
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if widget_has_visible_non_badge_label(&c) {
            return true;
        }
        child = c.next_sibling();
    }
    false
}

#[cfg(any(test, feature = "automation"))]
fn widget_has_button_descendant(root: &gtk4::Widget) -> bool {
    if root.is::<gtk4::Button>() {
        return true;
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if widget_has_button_descendant(&c) {
            return true;
        }
        child = c.next_sibling();
    }
    false
}

#[cfg(any(test, feature = "automation"))]
fn widget_has_motion_controller(widget: &gtk4::Widget) -> bool {
    let model = widget.observe_controllers();
    for idx in 0..model.n_items() {
        if let Some(obj) = model.item(idx)
            && obj.is::<gtk4::EventControllerMotion>()
        {
            return true;
        }
    }
    false
}

#[cfg(feature = "automation")]
fn count_adw_tab_bars_in_widget(root: &gtk4::Widget) -> usize {
    let mut count = 0usize;
    if root.is::<adw::TabBar>() {
        count += 1;
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        count += count_adw_tab_bars_in_widget(&c);
        child = c.next_sibling();
    }
    count
}

#[cfg(feature = "automation")]
fn count_strips_in_widget(root: &gtk4::Widget) -> usize {
    let mut count = 0usize;
    if root.has_css_class("hortus-tool-strip") {
        count += 1;
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        count += count_strips_in_widget(&c);
        child = c.next_sibling();
    }
    count
}

#[cfg(feature = "automation")]
fn find_menu_action(
    menu: &gio::MenuModel,
    target_label: &str,
) -> Option<(String, Option<glib::Variant>)> {
    for idx in 0..menu.n_items() {
        if let Some(val) = menu.item_attribute_value(idx, "label", Some(glib::VariantTy::STRING))
            && val.str() == Some(target_label)
        {
            let action = menu
                .item_attribute_value(idx, "action", Some(glib::VariantTy::STRING))
                .and_then(|v| v.str().map(str::to_string))?;
            let target = menu.item_attribute_value(idx, "target", None);
            return Some((action, target));
        }
        if let Some(sub) = menu.item_link(idx, gio::MENU_LINK_SECTION)
            && let Some(found) = find_menu_action(&sub, target_label)
        {
            return Some(found);
        }
        if let Some(sub) = menu.item_link(idx, gio::MENU_LINK_SUBMENU)
            && let Some(found) = find_menu_action(&sub, target_label)
        {
            return Some(found);
        }
    }
    None
}

#[cfg(feature = "automation")]
fn find_popover_item_widget(root: &gtk4::Widget, target_label: &str) -> Option<gtk4::Widget> {
    if let Some(lbl) = root.downcast_ref::<gtk4::Label>()
        && lbl.text() == target_label
    {
        let mut cur = lbl.parent();
        while let Some(w) = cur {
            if w.type_().name() == "GtkModelButton" || w.is::<gtk4::Button>() {
                return Some(w);
            }
            cur = w.parent();
        }
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find_popover_item_widget(&c, target_label) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

#[cfg(any(test, feature = "automation"))]
fn collect_menu_labels(menu: &gio::MenuModel) -> Vec<String> {
    let mut out = Vec::new();
    for idx in 0..menu.n_items() {
        if let Some(val) = menu.item_attribute_value(idx, "label", Some(glib::VariantTy::STRING))
            && let Some(s) = val.str()
        {
            out.push(s.to_string());
        }
        if let Some(sub) = menu.item_link(idx, gio::MENU_LINK_SECTION) {
            out.extend(collect_menu_labels(&sub));
        }
        if let Some(sub) = menu.item_link(idx, gio::MENU_LINK_SUBMENU) {
            out.extend(collect_menu_labels(&sub));
        }
    }
    out
}

#[cfg(test)]
mod tests {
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

                let emptied_regions: Rc<RefCell<Vec<PanelRegion>>> =
                    Rc::new(RefCell::new(Vec::new()));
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
                    assert_eq!(labels.len(), 2);
                    assert!(labels.iter().any(|l| l == tr(Key::DockCloseTab)));
                    for target in PanelRegion::ALL {
                        let move_lbl = fmt1(Key::DockMoveTabTo, target.title());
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
                                    tabs: vec![
                                        "outline".into(),
                                        "backlinks".into(),
                                        "changes".into(),
                                    ],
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
}
