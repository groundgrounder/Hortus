// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! A single strip per sidebar, ordered by group then by page.

use crate::core::{PanelRegion, StaticToolKind};
use crate::dock::split_group::{Group, SplitStack};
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
    root: gtk4::Button,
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

    fn widget(&self) -> &gtk4::Button {
        &self.inner.root
    }
}

struct DockTabEntry {
    region: PanelRegion,
    group: Rc<Group>,
    page: adw::TabPage,
    title: String,
    chip: TabStripChip,
}

struct RegionWidgets {
    root: gtk4::Box,
    stack: SplitStack,
    strip_bar: gtk4::Box,
    strip_scroll: gtk4::ScrolledWindow,
    tabs_box: gtk4::Box,
    content_stack: gtk4::Stack,
    add_btn: gtk4::MenuButton,
    add_menu: gio::Menu,
}

struct ActiveContextMenu {
    #[cfg(any(test, feature = "automation"))]
    tab_id: DockTabId,
    popover: gtk4::PopoverMenu,
    _menu: gio::Menu,
}

struct ToolDockState {
    static_widgets: HashMap<StaticToolKind, gtk4::Widget>,
    entries: HashMap<DockTabId, DockTabEntry>,
    force_close_terminals: std::collections::HashSet<u64>,
    preferred_terminal_region: PanelRegion,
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

impl RegionWidgets {
    fn pages(&self) -> Vec<adw::TabPage> {
        self.stack
            .groups
            .borrow()
            .iter()
            .flat_map(|g| g.pages())
            .collect()
    }
}

impl ToolDockInner {
    fn id_for(&self, page: &adw::TabPage) -> Option<DockTabId> {
        self.state
            .borrow()
            .entries
            .iter()
            .find(|(_, e)| e.page == *page)
            .map(|(&id, _)| id)
    }
    fn info(&self, id: DockTabId) -> Option<(PanelRegion, Rc<Group>, adw::TabPage, TabStripChip)> {
        self.state
            .borrow()
            .entries
            .get(&id)
            .map(|e| (e.region, e.group.clone(), e.page.clone(), e.chip.clone()))
    }
    fn selected(&self) -> Vec<DockTabId> {
        self.regions
            .values()
            .flat_map(|rw| rw.stack.groups.borrow().clone())
            .filter_map(|g| self.id_for(&g.view.selected_page()?))
            .collect()
    }
    fn focused_terminal(&self) -> Option<(DockTabId, gtk4::Widget)> {
        let w = self.regions[&PanelRegion::Left].root.root()?.focus()?;
        self.state.borrow().entries.iter().find_map(|(&id, e)| {
            (matches!(id, DockTabId::Terminal(_)) && w.is_ancestor(&e.page.child()))
                .then(|| (id, w.clone()))
        })
    }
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

        let stack = SplitStack::new();
        let content_stack = gtk4::Stack::new();
        content_stack.set_hhomogeneous(false);
        content_stack.set_vexpand(true);
        content_stack.set_hexpand(true);
        content_stack.add_named(&stack.root, Some("tabs"));
        content_stack.add_named(&empty_box, Some("empty"));
        content_stack.set_visible_child_name("empty");

        root.append(&strip_bar);
        root.append(&content_stack);

        RegionWidgets {
            root,
            strip_bar,
            strip_scroll,
            tabs_box,
            stack,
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
        let root = gtk4::Button::new();
        root.add_css_class("hortus-tool-tab");
        root.set_can_focus(true);
        root.set_focus_on_click(false);
        root.set_has_frame(false);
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

            root.set_child(Some(&overlay));
            Some(badge)
        } else {
            root.set_child(Some(&icon));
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
        let weak = Rc::downgrade(inner);
        root.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                Self::select_tab_impl(&inner, tab_id);
            }
        });
        let keys = gtk4::EventControllerKey::new();
        {
            let dock_weak = Rc::downgrade(inner);
            keys.connect_key_pressed(move |_, key, _, mods| {
                if matches!(
                    key,
                    gtk4::gdk::Key::Return | gtk4::gdk::Key::KP_Enter | gtk4::gdk::Key::space
                ) {
                    if let Some(inner) = dock_weak.upgrade() {
                        Self::select_tab_impl(&inner, tab_id);
                    }
                    return glib::Propagation::Stop;
                }
                if key == gtk4::gdk::Key::Menu
                    || (key == gtk4::gdk::Key::F10
                        && mods.contains(gtk4::gdk::ModifierType::SHIFT_MASK))
                {
                    if let Some(dock) = dock_weak.upgrade() {
                        Self::show_context_menu_for_tab(&dock, tab_id);
                    }
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            });
        }
        root.add_controller(keys);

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
        // An in-process widget value cannot import text or arbitrary external data.
        let drag = gtk4::DragSource::new();
        drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
        drag.set_actions(gtk4::gdk::DragAction::MOVE);
        drag.connect_prepare(|source, _, _| {
            let button = source.widget()?.downcast::<gtk4::Button>().ok()?;
            // Xdnd advertises MIME formats, even for a same-process transfer.
            // The empty format allows this negotiation while the Button value
            // stays in-process and identifies the originating window.
            Some(gtk4::gdk::ContentProvider::new_union(&[
                gtk4::gdk::ContentProvider::for_value(&button.to_value()),
                gtk4::gdk::ContentProvider::for_bytes(
                    "application/x-hortus-dock-tab",
                    &glib::Bytes::from_static(b""),
                ),
            ]))
        });
        root.add_controller(drag);
        let drop = gtk4::DropTarget::new(gtk4::Button::static_type(), gtk4::gdk::DragAction::MOVE);
        drop.set_preload(true);
        let weak = Rc::downgrade(inner);
        drop.connect_drop(move |target, value, x, _| {
            let (Some(inner), Some(widget)) = (weak.upgrade(), target.widget()) else {
                return false;
            };
            Self::drop_chip_on(inner, value, tab_id, x, f64::from(widget.width()))
        });
        root.add_controller(drop);

        chip
    }

    fn drop_chip_on(
        inner: Rc<ToolDockInner>,
        value: &glib::Value,
        target: DockTabId,
        x: f64,
        width: f64,
    ) -> bool {
        let (Some((region, group, page, _)), Ok(button)) =
            (inner.info(target), value.get::<gtk4::Button>())
        else {
            return false;
        };
        let pos = group.view.page_position(&page) + i32::from(x >= width / 2.0);
        Self::drop_chip(inner, button, region, Some((group, pos)))
    }

    fn drop_chip(
        inner: Rc<ToolDockInner>,
        button: gtk4::Button,
        region: PanelRegion,
        target: Option<(Rc<Group>, i32)>,
    ) -> bool {
        let id = inner
            .state
            .borrow()
            .entries
            .iter()
            .find_map(|(&id, e)| (*e.chip.widget() == button).then_some(id));
        let Some(id) = id else { return false };
        let Some((_, from, page, _)) = inner.info(id) else {
            return false;
        };
        let (to, mut pos) = target.unwrap_or_else(|| {
            let g = Self::default_group(&inner, region);
            let end = g.view.n_pages();
            (g, end)
        });
        if from.view == to.view {
            let old = from.view.page_position(&page);
            if old < pos {
                pos -= 1;
            }
            if old == pos {
                return true;
            }
        }
        Self { inner }.move_to(id, region, to, Some(pos), true);
        true
    }

    #[cfg(test)]
    pub(crate) fn drop_for_test(
        &self,
        source: &gtk4::Button,
        target: DockTabId,
        after: bool,
    ) -> bool {
        let Some(chip) = self.tab_chip_widget(target) else {
            return false;
        };
        let controllers = chip.observe_controllers();
        let drop = (0..controllers.n_items())
            .find_map(|i| controllers.item(i).and_downcast::<gtk4::DropTarget>())
            .unwrap();
        let x = if after { f64::from(chip.width()) } else { 0.0 };
        drop.emit_by_name(
            "drop",
            &[&glib::BoxedValue(source.to_value()), &x, &0.0_f64],
        )
    }

    fn bind_region_signals(inner: &Rc<ToolDockInner>) {
        for (&region, rw) in &inner.regions {
            let drop =
                gtk4::DropTarget::new(gtk4::Button::static_type(), gtk4::gdk::DragAction::MOVE);
            let weak = Rc::downgrade(inner);
            drop.connect_drop(move |_, value, _, _| {
                let Ok(button) = value.get::<gtk4::Button>() else {
                    return false;
                };
                weak.upgrade()
                    .is_some_and(|inner| Self::drop_chip(inner, button, region, None))
            });
            rw.strip_scroll.add_controller(drop);
            let wheel =
                gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
            let adj = rw.strip_scroll.hadjustment();
            wheel.connect_scroll(move |_, _, dy| {
                if adj.upper() <= adj.page_size() {
                    return glib::Propagation::Proceed;
                }
                adj.set_value(adj.value() + dy * 28.0);
                glib::Propagation::Stop
            });
            rw.strip_scroll.add_controller(wheel);
            let actions = gio::SimpleActionGroup::new();
            let select = gio::SimpleAction::new("select", Some(glib::VariantTy::STRING));
            let weak = Rc::downgrade(inner);
            select.connect_activate(move |_, v| {
                if let Some(id) = v.and_then(|v| v.str()).and_then(DockTabId::decode)
                    && let Some(inner) = weak.upgrade()
                {
                    Self::select_tab_impl(&inner, id);
                }
            });
            actions.add_action(&select);
            rw.add_btn.insert_action_group("tools", Some(&actions));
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

        let mut ordered_terms: Vec<(DockTabId, adw::TabPage, TabStripChip)> = Vec::new();
        {
            let st = inner.state.borrow();
            for page in rw.pages() {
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
        for e in inner
            .state
            .borrow()
            .entries
            .values()
            .filter(|e| e.region == region)
        {
            e.chip
                .set_selected(e.group.view.selected_page().as_ref() == Some(&e.page));
        }
    }

    fn ensure_chip_visible(rw: &RegionWidgets, chip_widget: &gtk4::Button) {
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

    fn select_tab_impl(inner: &Rc<ToolDockInner>, id: DockTabId) {
        if let Some((_, g, page, _)) = inner.info(id) {
            if g.view.selected_page().as_ref() == Some(&page) {
                Self::selected(inner, id);
            } else {
                g.view.set_selected_page(&page);
            }
        }
    }

    fn show_context_menu_for_tab(inner: &Rc<ToolDockInner>, id: DockTabId) -> bool {
        let Some((region, _, _, chip)) = inner.info(id) else {
            return false;
        };
        let rw = &inner.regions[&region];
        let menu = gio::Menu::new();
        let actions = Self::build_context_model(inner, id, &menu);
        if let Some(prev) = inner.active_context_menu.borrow_mut().take() {
            prev.popover.popdown();
            if prev.popover.parent().is_some() {
                prev.popover.unparent();
            }
        }
        let popover = gtk4::PopoverMenu::from_model(Some(&menu));
        popover.insert_action_group("groups", Some(&actions));
        let hint = match Self::split_candidate(inner, id) {
            Ok(target) => fmt1(
                Key::DockSplitTool,
                &inner.state.borrow().entries[&target].title,
            ),
            Err(reason) => tr(reason).to_owned(),
        };
        for (key, tip) in [
            (Key::DockSplit, hint),
            (Key::DockMergeGroups, tr(Key::DockCombine).to_string()),
        ] {
            if let Some(button) = find_popover_item_widget(popover.upcast_ref(), tr(key)) {
                button.set_tooltip_text(Some(&tip));
            }
        }
        popover.set_has_arrow(true);
        popover.set_parent(&rw.root);
        if let Some(rect) = chip.widget().compute_bounds(&rw.root) {
            popover.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(
                rect.x() as i32,
                rect.y() as i32,
                rect.width().max(1.) as i32,
                rect.height().max(1.) as i32,
            )));
        }
        let weak = Rc::downgrade(inner);
        let popweak = popover.downgrade();
        popover.connect_closed(move |_| {
            let popweak = popweak.clone();
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(p) = popweak.upgrade() {
                    if p.parent().is_some() {
                        p.unparent();
                    }
                    if let Some(i) = weak.upgrade() {
                        let mut slot = i.active_context_menu.borrow_mut();
                        if slot.as_ref().is_some_and(|c| c.popover == p) {
                            *slot = None;
                        }
                    }
                }
            });
        });
        *inner.active_context_menu.borrow_mut() = Some(ActiveContextMenu {
            #[cfg(any(test, feature = "automation"))]
            tab_id: id,
            popover: popover.clone(),
            _menu: menu,
        });
        if rw.root.native().and_then(|n| n.surface()).is_some() {
            popover.popup();
        }
        true
    }

    fn build_context_model(
        inner: &Rc<ToolDockInner>,
        id: DockTabId,
        menu: &gio::Menu,
    ) -> gio::SimpleActionGroup {
        let actions = gio::SimpleActionGroup::new();
        let Some((region, group, _, _)) = inner.info(id) else {
            return actions;
        };
        let section = gio::Menu::new();
        let add = |name: &str, label: &str, enabled: bool, run: Box<dyn Fn(&ToolDock)>| {
            let weak = Rc::downgrade(inner);
            let action = gio::SimpleAction::new(name, None);
            action.set_enabled(enabled);
            action.connect_activate(move |_, _| {
                if let Some(inner) = weak.upgrade()
                    && !inner.state.borrow().disposing
                {
                    run(&ToolDock { inner });
                }
            });
            actions.add_action(&action);
            section.append(Some(label), Some(&format!("groups.{name}")));
        };
        add(
            "split",
            tr(Key::DockSplit),
            Self::split_candidate(inner, id).is_ok(),
            Box::new(move |d| {
                d.split_tab(id);
            }),
        );
        let groups = inner.regions[&region].stack.groups.borrow();
        if groups.len() > 1 {
            for (i, g) in groups.iter().enumerate() {
                if g.id == group.id {
                    continue;
                }
                let dest = g.id.clone();
                add(
                    &format!("move-{i}"),
                    &fmt1(Key::DockMoveToGroup, i + 1),
                    true,
                    Box::new(move |d| {
                        d.move_to_group(id, &dest);
                    }),
                );
            }
            add(
                "merge",
                tr(Key::DockMergeGroups),
                true,
                Box::new(move |d| d.merge_groups(region)),
            );
        }
        menu.append_section(None, &section);
        let cross = gio::Menu::new();
        for target in PanelRegion::ALL {
            if target != region {
                let key = if target == PanelRegion::Left {
                    Key::DockMoveLeft
                } else {
                    Key::DockMoveRight
                };
                let item = gio::MenuItem::new(Some(tr(key)), None);
                item.set_action_and_target_value(
                    Some("win.dock-move-tab"),
                    Some(&format!("{}:{}", target.id(), id.encode()).to_variant()),
                );
                cross.append_item(&item);
            }
        }
        let close = gio::Menu::new();
        let item = gio::MenuItem::new(Some(tr(Key::DockCloseTab)), None);
        item.set_action_and_target_value(
            Some("win.dock-close-tab"),
            Some(&id.encode().to_variant()),
        );
        close.append_item(&item);
        menu.append_section(None, &cross);
        menu.append_section(None, &close);
        actions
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

            let adj = rw.strip_scroll.hadjustment();
            if adj.upper() > adj.page_size() + 0.5 {
                let more = gio::Menu::new();
                for page in rw.pages() {
                    if let Some(id) = inner.id_for(&page) {
                        let item = gio::MenuItem::new(Some(&page.title()), None);
                        item.set_action_and_target_value(
                            Some("tools.select"),
                            Some(&id.encode().to_variant()),
                        );
                        more.append_item(&item);
                    }
                }
                rw.add_menu.append_submenu(Some(tr(Key::DockMore)), &more);
            }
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

    fn create_group(inner: &Rc<ToolDockInner>, region: PanelRegion, id: String) -> Rc<Group> {
        let group = Group::new(id, region);
        let weak = Rc::downgrade(inner);
        group.view.connect_close_page(move |view, page| {
            let Some(inner) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if inner.state.borrow().disposing || inner.state.borrow().suppress_callbacks {
                return glib::Propagation::Proceed;
            }
            Self::handle_close_page(&inner, region, view, page);
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(inner);
        group.view.connect_selected_page_notify(move |view| {
            let Some(inner) = weak.upgrade() else { return };
            if inner.state.borrow().disposing || inner.state.borrow().suppress_callbacks {
                return;
            }
            let Some(page) = view.selected_page() else {
                return;
            };
            let Some(id) = inner.id_for(&page) else {
                return;
            };
            Self::selected(&inner, id);
        });
        group
    }

    fn selected(inner: &Rc<ToolDockInner>, id: DockTabId) {
        let Some((region, group, _, chip)) = inner.info(id) else {
            return;
        };
        if let Some((i, _)) = group.launcher.get() {
            group.launcher.set(Some((i, false)));
        }
        let rw = &inner.regions[&region];
        Self::sync_strip_selection(inner, region);
        Self::ensure_chip_visible(rw, chip.widget());
        let callbacks = inner.state.borrow().callbacks.clone();
        if let Some(c) = callbacks {
            match id {
                DockTabId::Static(kind) => (c.on_static_tool_shown)(kind),
                DockTabId::Terminal(tid) => (c.on_terminal_selected)(tid),
            }
            (c.on_layout_changed)();
        }
    }

    fn fresh_group(inner: &Rc<ToolDockInner>, region: PanelRegion) -> Rc<Group> {
        let mut id = format!("{}-main", region.id());
        let mut n = 1;
        while inner
            .regions
            .values()
            .any(|rw| rw.stack.groups.borrow().iter().any(|g| g.id == id))
        {
            n += 1;
            id = format!("{}-{n}", region.id());
        }
        Self::create_group(inner, region, id)
    }

    fn default_group(inner: &Rc<ToolDockInner>, region: PanelRegion) -> Rc<Group> {
        let groups = &inner.regions[&region].stack.groups;
        if let Some(group) = groups.borrow().first() {
            return group.clone();
        }
        let group = Self::fresh_group(inner, region);
        groups.borrow_mut().push(group.clone());
        group
    }

    fn refresh_region(inner: &Rc<ToolDockInner>, region: PanelRegion) {
        let rw = &inner.regions[&region];
        rw.stack
            .groups
            .borrow_mut()
            .retain(|g| g.view.n_pages() > 0 || g.launcher.get().is_some());
        let weak = Rc::downgrade(inner);
        rw.stack.mount(Rc::new(move || {
            if let Some(inner) = weak.upgrade() {
                let c = inner.state.borrow().callbacks.clone();
                if let Some(c) = c {
                    (c.on_layout_changed)();
                }
            }
        }));
        let groups = rw.stack.groups.borrow();
        rw.content_stack
            .set_visible_child_name(if groups.is_empty() { "empty" } else { "tabs" });
        while let Some(child) = rw.tabs_box.first_child() {
            rw.tabs_box.remove(&child);
        }
        for (i, g) in groups.iter().enumerate() {
            if i != 0 {
                let sep = gtk4::Separator::new(gtk4::Orientation::Vertical);
                sep.add_css_class("hortus-dock-group-sep");
                sep.set_valign(gtk4::Align::Center);
                rw.tabs_box.append(&sep);
            }
            for page in g.pages() {
                if let Some(id) = inner.id_for(&page) {
                    rw.tabs_box
                        .append(inner.state.borrow().entries[&id].chip.widget());
                }
            }
        }
        for group in groups.iter() {
            group.sync_placeholder();
        }
        Self::sync_terminal_badges(inner, region);
        Self::sync_strip_selection(inner, region);
    }

    pub fn apply_default_layout(&self) {
        let mut regions = BTreeMap::new();
        for region in PanelRegion::ALL {
            let tabs: Vec<_> = StaticToolKind::ALL
                .into_iter()
                .filter(|t| t.default_region() == region)
                .map(|t| t.id().to_owned())
                .collect();
            let group = PanelGroup {
                id: format!("{}-main", region.id()),
                selected: tabs[0].clone(),
                tabs,
            };
            regions.insert(
                region.id().to_string(),
                RegionLayout {
                    groups: vec![group],
                    size: 280.0,
                    visible: Some(true),
                },
            );
        }
        self.apply_layout_state(&LayoutState { regions });
    }

    pub fn apply_layout_state(&self, layout: &LayoutState) -> AppliedLayoutState {
        self.restore_layout(layout, &BTreeMap::new())
    }

    pub fn restore_layout(
        &self,
        layout: &LayoutState,
        weights: &BTreeMap<String, f64>,
    ) -> AppliedLayoutState {
        let inner = &self.inner;
        let before = inner.selected();
        inner.state.borrow_mut().suppress_callbacks = true;
        let layout = layout.clone().sanitize_for_load();
        // Keep live PTYs even when reloading a layout in an existing window.
        let old: Vec<_> = inner.state.borrow().entries.keys().copied().collect();
        for id in old.iter().filter(|id| matches!(id, DockTabId::Static(_))) {
            let entry = inner.state.borrow_mut().entries.remove(id).unwrap();
            entry.group.view.close_page(&entry.page);
        }
        let mut preferred = PanelRegion::Right;
        for region in PanelRegion::ALL {
            let stack = &inner.regions[&region].stack;
            stack.clear();
            let mut groups = layout.regions[region.id()].groups.clone();
            if region == PanelRegion::Right {
                for legacy in &layout.regions["bottom"].groups {
                    if let Some(first) = groups.first_mut() {
                        first.tabs.extend(legacy.tabs.clone());
                    } else {
                        groups.push(legacy.clone());
                    }
                }
            }
            stack.groups.borrow_mut().clear();
            for spec in groups {
                let group = Self::create_group(inner, region, spec.id);
                if let Some(&weight) = weights.get(&group.id)
                    && weight.is_finite()
                    && weight > 0.0
                {
                    group.weight.set(weight);
                }
                for (index, name) in spec.tabs.iter().enumerate() {
                    if name == "terminal" {
                        preferred = region;
                        group.launcher.set(Some((index, spec.selected == *name)));
                    } else if let Some(kind) = StaticToolKind::parse(name) {
                        Self::append_static(inner, kind, region, &group, spec.selected == *name);
                    }
                }
                stack.groups.borrow_mut().push(group);
            }
        }
        inner.state.borrow_mut().preferred_terminal_region = preferred;
        let live: Vec<_> = old
            .into_iter()
            .filter(|id| matches!(id, DockTabId::Terminal(_)))
            .collect();
        for id in live {
            let region = inner.state.borrow().entries[&id].region;
            let group = self.terminal_group(region);
            let previous = group.view.selected_page();
            let launcher = group.launcher.take();
            let position = launcher.map_or(group.view.n_pages(), |(i, _)| i as i32);
            Self::transfer(inner, id, region, &group, position, false);
            if let Some(selected) = previous
                && !launcher.is_some_and(|(_, active)| active)
            {
                group.view.set_selected_page(&selected);
            }
        }
        for region in PanelRegion::ALL {
            Self::refresh_region(inner, region);
        }
        inner.state.borrow_mut().suppress_callbacks = false;
        Self::rebuild_add_menus(inner);
        Self::notify_exposed(inner, &before);
        let left = &layout.regions["left"];
        let right = &layout.regions["right"];
        AppliedLayoutState {
            left_size: left.size.clamp(180.0, 480.0),
            right_size: right.size.clamp(180.0, 480.0),
            left_visible: left.visible,
            right_visible: right.visible,
        }
    }

    pub fn group_weights(&self) -> BTreeMap<String, f64> {
        let mut weights = BTreeMap::new();
        for rw in self.inner.regions.values() {
            let groups = rw.stack.groups.borrow();
            let total: f64 = groups.iter().map(|g| g.weight.get()).sum();
            for g in groups.iter() {
                weights.insert(g.id.clone(), g.weight.get() / total);
            }
        }
        weights
    }

    pub fn export_layout_state(
        &self,
        left_size: f64,
        left_visible: bool,
        right_size: f64,
        right_visible: bool,
    ) -> LayoutState {
        let inner = &self.inner;
        let mut regions = BTreeMap::new();
        for region in PanelRegion::ALL {
            let rw = &inner.regions[&region];
            let mut groups = Vec::new();
            let mut terminal = false;
            let preferred = self.preferred_terminal_region() == region;
            for g in rw.stack.groups.borrow().iter() {
                let mut tabs = Vec::new();
                let mut selected = None;
                for page in g.pages() {
                    let name = match inner.id_for(&page) {
                        Some(DockTabId::Static(kind)) => kind.id(),
                        Some(DockTabId::Terminal(_)) if preferred && !terminal => {
                            terminal = true;
                            "terminal"
                        }
                        _ => continue,
                    };
                    if g.view.selected_page().as_ref() == Some(&page) {
                        selected = Some(name.to_owned());
                    }
                    tabs.push(name.to_owned());
                }
                if preferred
                    && !terminal
                    && let Some((index, active)) = g.launcher.get()
                {
                    tabs.insert(index.min(tabs.len()), "terminal".into());
                    terminal = true;
                    if active {
                        selected = Some("terminal".into());
                    }
                }
                if !tabs.is_empty() {
                    groups.push(PanelGroup {
                        id: g.id.clone(),
                        selected: selected.unwrap_or_else(|| tabs[0].clone()),
                        tabs,
                    });
                }
            }
            let (size, visible) = match region {
                PanelRegion::Left => (left_size, left_visible),
                PanelRegion::Right => (right_size, right_visible),
            };
            regions.insert(
                region.id().to_owned(),
                RegionLayout {
                    groups,
                    visible: Some(visible),
                    size: size.clamp(180.0, 480.0),
                },
            );
        }
        regions.insert(
            "bottom".into(),
            RegionLayout {
                groups: vec![],
                visible: Some(false),
                size: 230.0,
            },
        );
        LayoutState { regions }
    }

    fn append_static(
        inner: &Rc<ToolDockInner>,
        kind: StaticToolKind,
        region: PanelRegion,
        group: &Rc<Group>,
        activate: bool,
    ) {
        let Some(widget) = inner.state.borrow().static_widgets.get(&kind).cloned() else {
            return;
        };
        let id = DockTabId::Static(kind);
        let page = group.view.append(&widget);
        page.set_title(kind.title());
        page.set_icon(Some(&gio::ThemedIcon::new(kind.icon_name())));
        page.set_tooltip(kind.title());
        let chip = Self::build_tab_chip(inner, id, region, kind.title(), kind.icon_name());
        inner.state.borrow_mut().entries.insert(
            id,
            DockTabEntry {
                region,
                group: group.clone(),
                page: page.clone(),
                title: kind.title().to_owned(),
                chip,
            },
        );
        if activate {
            group.view.set_selected_page(&page);
        }
    }

    pub fn open_or_move_static_tool(
        &self,
        kind: StaticToolKind,
        region: PanelRegion,
        reveal: bool,
    ) {
        let inner = &self.inner;
        let id = DockTabId::Static(kind);
        if let Some(current) = self.static_tool_region(kind) {
            if region != current {
                self.move_to(id, region, Self::default_group(inner, region), None, reveal);
                return;
            }
            Self::select_tab_impl(inner, id);
        } else {
            let group = Self::default_group(inner, region);
            inner.state.borrow_mut().suppress_callbacks = true;
            Self::append_static(inner, kind, region, &group, true);
            inner.state.borrow_mut().suppress_callbacks = false;
            Self::refresh_region(inner, region);
            Self::rebuild_add_menus(inner);
            Self::selected(inner, id);
        }
        let c = inner.state.borrow().callbacks.clone();
        if reveal && let Some(c) = c {
            (c.on_region_reveal)(region);
        }
    }

    pub fn activate_static_tool(&self, kind: StaticToolKind) {
        self.open_or_move_static_tool(
            kind,
            self.static_tool_region(kind)
                .unwrap_or_else(|| kind.default_region()),
            true,
        );
    }

    #[cfg(test)]
    pub fn group_metrics(&self, r: PanelRegion) -> (i32, f64, Vec<i32>) {
        let stack = &self.inner.regions[&r].stack;
        (
            stack.root.height(),
            stack.handle_height(),
            stack
                .groups
                .borrow()
                .iter()
                .map(|g| {
                    let mut node = g.view.upcast_ref::<gtk4::Widget>().clone();
                    loop {
                        node = node.parent().unwrap();
                        if node.is::<gtk4::ScrolledWindow>() {
                            break node.height();
                        }
                    }
                })
                .collect(),
        )
    }

    fn split_candidate(inner: &ToolDockInner, id: DockTabId) -> Result<DockTabId, Key> {
        let (region, group, page, _) = inner.info(id).ok_or(Key::DockOnlyOne)?;
        if group.view.n_pages() < 2 {
            return Err(Key::DockOnlyOne);
        }
        let stack = &inner.regions[&region].stack;
        if stack.groups.borrow().len() >= stack.capacity() {
            return Err(Key::DockNoRoom);
        }
        if group.view.selected_page().as_ref() != Some(&page) {
            return Ok(id);
        }
        group
            .pages()
            .find(|p| *p != page)
            .and_then(|p| inner.id_for(&p))
            .ok_or(Key::DockOnlyOne)
    }

    pub fn split_tab(&self, id: DockTabId) -> bool {
        let Ok(candidate) = Self::split_candidate(&self.inner, id) else {
            return false;
        };
        let Some((region, source, _, _)) = self.inner.info(candidate) else {
            return false;
        };
        let new = Self::fresh_group(&self.inner, region);
        let groups = &self.inner.regions[&region].stack.groups;
        let Some(index) = groups.borrow().iter().position(|g| g.id == source.id) else {
            return false;
        };
        new.weight.set(
            groups.borrow().iter().map(|g| g.weight.get()).sum::<f64>()
                / groups.borrow().len() as f64,
        );
        groups.borrow_mut().insert(index + 1, new.clone());
        self.move_to(candidate, region, new, None, true);
        true
    }

    pub fn move_to_group(&self, id: DockTabId, dest: &str) -> bool {
        let Some((region, from, _, _)) = self.inner.info(id) else {
            return false;
        };
        let to = self.inner.regions[&region]
            .stack
            .groups
            .borrow()
            .iter()
            .find(|g| g.id == dest && g.id != from.id)
            .cloned();
        let Some(to) = to else { return false };
        self.move_to(id, region, to, None, true);
        true
    }

    pub fn merge_groups(&self, region: PanelRegion) {
        let inner = &self.inner;
        let groups = inner.regions[&region].stack.groups.borrow().clone();
        if groups.len() < 2 {
            return;
        }
        let target = &groups[0];
        let focus = inner.focused_terminal();
        let before = inner.selected();
        inner.state.borrow_mut().suppress_callbacks = true;
        for g in &groups[1..] {
            if let Some((index, selected)) = g.launcher.take() {
                target
                    .launcher
                    .set(Some((index + target.view.n_pages() as usize, selected)));
            }
            for page in g.pages().collect::<Vec<_>>() {
                let Some(id) = inner.id_for(&page) else {
                    continue;
                };
                Self::transfer(
                    inner,
                    id,
                    region,
                    target,
                    target.view.n_pages(),
                    focus.as_ref().is_some_and(|(f, _)| *f == id),
                );
            }
        }
        Self::refresh_region(inner, region);
        inner.state.borrow_mut().suppress_callbacks = false;
        Self::rebuild_add_menus(inner);
        Self::notify_exposed(inner, &before);
        if let Some((_, w)) = focus {
            w.grab_focus();
        }
        let c = inner.state.borrow().callbacks.clone();
        if let Some(c) = c {
            (c.on_layout_changed)();
        }
    }

    pub fn move_tab(&self, id: DockTabId, region: PanelRegion) {
        let Some((src, group, _, _)) = self.inner.info(id) else {
            return;
        };
        let target = if src == region {
            group
        } else {
            Self::default_group(&self.inner, region)
        };
        self.move_to(id, region, target, None, true);
    }

    // The only inter-view move primitive. Never ask a terminal to close or respawn.
    fn transfer(
        inner: &Rc<ToolDockInner>,
        id: DockTabId,
        region: PanelRegion,
        to: &Rc<Group>,
        position: i32,
        select: bool,
    ) {
        let Some((_, from, page, chip)) = inner.info(id) else {
            return;
        };
        if from.view == to.view {
            to.view
                .reorder_page(&page, position.min(to.view.n_pages() - 1));
        } else {
            from.view.transfer_page(&page, &to.view, position);
            chip.set_region(region);
            let mut state = inner.state.borrow_mut();
            let entry = state.entries.get_mut(&id).unwrap();
            entry.region = region;
            entry.group = to.clone();
        }
        if select {
            to.view.set_selected_page(&page);
        }
    }

    fn notify_exposed(inner: &Rc<ToolDockInner>, before: &[DockTabId]) {
        let callbacks = inner.state.borrow().callbacks.clone();
        if let Some(c) = callbacks {
            for id in inner.selected() {
                if !before.contains(&id) {
                    match id {
                        DockTabId::Static(kind) => (c.on_static_tool_shown)(kind),
                        DockTabId::Terminal(tid) => (c.on_terminal_selected)(tid),
                    }
                }
            }
        }
    }

    fn move_to(
        &self,
        id: DockTabId,
        region: PanelRegion,
        target: Rc<Group>,
        index: Option<i32>,
        reveal: bool,
    ) {
        let inner = &self.inner;
        let Some((src, from, page, _)) = inner.info(id) else {
            return;
        };
        let before = inner.selected();
        let focus = inner.focused_terminal();
        inner.state.borrow_mut().suppress_callbacks = true;
        let pos = index.unwrap_or_else(|| {
            if from.view == target.view {
                from.view.page_position(&page)
            } else {
                target.view.n_pages()
            }
        });
        Self::transfer(inner, id, region, &target, pos, true);
        if matches!(id, DockTabId::Terminal(_)) {
            inner.state.borrow_mut().preferred_terminal_region = region;
        }
        Self::refresh_region(inner, src);
        if src != region {
            Self::refresh_region(inner, region);
        }
        inner.state.borrow_mut().suppress_callbacks = false;
        Self::rebuild_add_menus(inner);
        let c = inner.state.borrow().callbacks.clone();
        if let Some(c) = c {
            if self.tab_count(src) == 0 {
                (c.on_region_emptied)(src);
            }
            if reveal {
                (c.on_region_reveal)(region);
            }
            if let DockTabId::Terminal(tid) = id {
                (c.on_terminal_moved)(tid, region);
                (c.on_terminal_selected)(tid);
            }
            (c.on_layout_changed)();
        }
        Self::notify_exposed(inner, &before);
        if let Some((_, widget)) = focus {
            widget.grab_focus();
        }
    }

    pub fn close_tab(&self, tab_id: DockTabId) {
        Self::close_tab_impl(&self.inner, tab_id);
    }

    fn close_tab_impl(inner: &Rc<ToolDockInner>, id: DockTabId) {
        if let Some((_, g, page, _)) = inner.info(id) {
            g.view.close_page(&page);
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

        let before = inner.selected();
        if let Some(id) = tab_id {
            inner.state.borrow_mut().entries.remove(&id);
        }
        inner.state.borrow_mut().suppress_callbacks = true;
        view.close_page_finish(page, true);
        Self::refresh_region(inner, region);
        inner.state.borrow_mut().suppress_callbacks = false;
        Self::rebuild_add_menus(inner);
        Self::notify_exposed(inner, &before);
        if let Some(c) = cbs {
            (c.on_layout_changed)();
            if inner.regions[&region].pages().is_empty() {
                (c.on_region_emptied)(region);
            }
        }
    }

    fn terminal_group(&self, region: PanelRegion) -> Rc<Group> {
        let preferred = self.inner.regions[&region]
            .stack
            .groups
            .borrow()
            .iter()
            .find(|g| g.launcher.get().is_some())
            .cloned();
        preferred.unwrap_or_else(|| Self::default_group(&self.inner, region))
    }

    pub fn insert_terminal_tab(
        &self,
        term_id: u64,
        region: PanelRegion,
        widget: &gtk4::Widget,
        title: &str,
        icon_name: &str,
    ) {
        let group = self.terminal_group(region);
        let tab_id = DockTabId::Terminal(term_id);
        self.inner.state.borrow_mut().suppress_callbacks = true;
        let page = if let Some((i, _)) = group.launcher.take() {
            group
                .view
                .insert(widget, (i as i32).min(group.view.n_pages()))
        } else {
            group.view.append(widget)
        };
        page.set_title(title);
        page.set_icon(Some(&gio::ThemedIcon::new(icon_name)));
        page.set_tooltip(title);
        let chip = Self::build_tab_chip(&self.inner, tab_id, region, title, icon_name);

        {
            let mut st = self.inner.state.borrow_mut();
            st.entries.insert(
                tab_id,
                DockTabEntry {
                    group: group.clone(),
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
        group.view.set_selected_page(&page);
        self.inner.state.borrow_mut().suppress_callbacks = false;
        Self::refresh_region(&self.inner, region);
        self.select_terminal_tab(term_id);
    }

    pub fn select_terminal_tab(&self, term_id: u64) {
        let id = DockTabId::Terminal(term_id);
        if let Some((region, _, _, _)) = self.inner.info(id) {
            Self::select_tab_impl(&self.inner, id);
            let c = self.inner.state.borrow().callbacks.clone();
            if let Some(c) = c {
                (c.on_region_reveal)(region);
            }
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

    pub fn tab_count(&self, region: PanelRegion) -> usize {
        self.inner.regions[&region].pages().len()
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

    pub fn selected_tabs(&self, region: PanelRegion) -> Vec<DockTabId> {
        self.inner.regions[&region]
            .stack
            .groups
            .borrow()
            .iter()
            .filter_map(|g| self.inner.id_for(&g.view.selected_page()?))
            .collect()
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn active_tab_in_region(&self, region: PanelRegion) -> Option<DockTabId> {
        self.selected_tabs(region).into_iter().next()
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
        for page in rw.pages() {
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
    pub fn tab_chip_widget(&self, tab_id: DockTabId) -> Option<gtk4::Button> {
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
        rw.pages()
            .into_iter()
            .map(|p| p.title().to_string())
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
        let Some(_) = self.tab_region(tab_id) else {
            return Vec::new();
        };
        let menu = gio::Menu::new();
        Self::build_context_model(&self.inner, tab_id, &menu);
        collect_menu_labels(menu.upcast_ref())
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn open_tab_context_menu(&self, tab_id: DockTabId) -> bool {
        Self::show_context_menu_for_tab(&self.inner, tab_id)
    }

    #[cfg(any(test, feature = "automation"))]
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
        if !action_name.starts_with("groups.")
            && (!action_name.starts_with("win.dock-") || target_opt.is_none())
        {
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
    pub fn strip_reachable(&self, region: PanelRegion) -> bool {
        let rw = &self.inner.regions[&region];
        let adj = rw.strip_scroll.hadjustment();
        let old = adj.value();
        let reachable = rw.pages().iter().all(|page| {
            let Some((_, _, _, chip)) = self.inner.id_for(page).and_then(|id| self.inner.info(id))
            else {
                return false;
            };
            Self::ensure_chip_visible(rw, chip.widget());
            chip.widget().compute_bounds(&rw.tabs_box).is_some_and(|b| {
                f64::from(b.x()) >= adj.value() - 0.5
                    && f64::from(b.x() + b.width()) <= adj.value() + adj.page_size() + 0.5
            })
        });
        adj.set_value(old);
        reachable
    }

    #[cfg(feature = "automation")]
    pub fn measure_strip_tab_bounds(&self, region: PanelRegion) -> Option<StripLayoutMetrics> {
        let rw = self.inner.regions.get(&region)?;
        let strip_width = rw.strip_scroll.width() as f32;
        let st = self.inner.state.borrow();

        let mut tabs = Vec::new();
        for page in rw.pages() {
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
    let mut child = root.first_child();
    while let Some(c) = child {
        if c.is::<gtk4::Button>() || widget_has_button_descendant(&c) {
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
