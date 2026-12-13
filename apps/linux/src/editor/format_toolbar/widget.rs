// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! GTK4 原生底部格式工具栏控件：零 `size_allocate` 震荡宿主、不抢焦点按钮组、标题下拉与窄宽溢出菜单。

use super::model::{
    ALL_TOP_LEVEL_CONTROLS, FORMAT_TOOLBAR_BUTTON_SIZE_PX, FORMAT_TOOLBAR_HEIGHT_PX,
    FormatToolbarControl, FormatToolbarGroup, FormatToolbarLayout, FormatToolbarPartition,
    FormatToolbarState, HEADING_MENU_ACTIONS, action_label_key, action_tooltip_key,
    heading_action_badge,
};
use crate::i18n::{Key, tr};
use crate::platform::format_icons::{
    FormatIconKind, create_format_icon_image, create_format_icon_image_sized,
};
use gtk4::glib;
use gtk4::graphene;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use hortus_ffi::MarkdownFormatAction;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type WidthChangedCb = Rc<dyn Fn(i32)>;
type ActionCb = Rc<dyn Fn(MarkdownFormatAction)>;
type PopoverClosedCb = Rc<dyn Fn()>;

mod host_imp {
    use super::*;

    pub struct FormatToolbarHost {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub last_allocated_w: Cell<i32>,
        pub idle_source: RefCell<Option<glib::SourceId>>,
        pub on_width_changed: RefCell<Option<WidthChangedCb>>,
    }

    impl Default for FormatToolbarHost {
        fn default() -> Self {
            Self {
                child: RefCell::new(None),
                last_allocated_w: Cell::new(0),
                idle_source: RefCell::new(None),
                on_width_changed: RefCell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FormatToolbarHost {
        const NAME: &'static str = "HortusFormatToolbarHost";
        type Type = super::FormatToolbarHost;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for FormatToolbarHost {
        fn dispose(&self) {
            if let Some(src) = self.idle_source.borrow_mut().take() {
                src.remove();
            }
            *self.on_width_changed.borrow_mut() = None;
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for FormatToolbarHost {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let child = self.child.borrow().clone();
            match orientation {
                gtk4::Orientation::Horizontal => {
                    if let Some(ref c) = child {
                        let _ = c.measure(orientation, for_size);
                    }
                    // 水平最小宽保持 0、自然宽封顶 240px：绝不撑宽父 Paned / Window，
                    // 且子控件显隐切换不会改变宿主水平测宽，彻底杜绝 size_allocate 震荡。
                    (0, 240, -1, -1)
                }
                _ => {
                    if let Some(ref c) = child {
                        let (min_h, nat_h, min_b, nat_b) = c.measure(orientation, for_size);
                        (
                            min_h.max(FORMAT_TOOLBAR_HEIGHT_PX),
                            nat_h.max(FORMAT_TOOLBAR_HEIGHT_PX),
                            min_b,
                            nat_b,
                        )
                    } else {
                        (FORMAT_TOOLBAR_HEIGHT_PX, FORMAT_TOOLBAR_HEIGHT_PX, -1, -1)
                    }
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().clone() {
                let (child_min_w, _, _, _) = child.measure(gtk4::Orientation::Horizontal, height);
                child.allocate(width.max(child_min_w), height, baseline, None);
            }
            if width > 0 && self.last_allocated_w.get() != width {
                self.last_allocated_w.set(width);
                if let Some(old) = self.idle_source.borrow_mut().take() {
                    old.remove();
                }
                let weak = self.obj().downgrade();
                let id = glib::idle_add_local_once(move || {
                    let Some(obj) = weak.upgrade() else { return };
                    let imp = obj.imp();
                    imp.idle_source.borrow_mut().take();
                    let cur_w = imp.last_allocated_w.get();
                    if cur_w <= 0 {
                        return;
                    }
                    let cb = imp.on_width_changed.borrow().clone();
                    if let Some(cb) = cb {
                        cb(cur_w);
                    }
                });
                *self.idle_source.borrow_mut() = Some(id);
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let w = obj.width().max(0) as f32;
            let h = obj.height().max(0) as f32;
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            if let Some(child) = self.child.borrow().clone() {
                snapshot.push_clip(&graphene::Rect::new(0.0, 0.0, w, h));
                obj.snapshot_child(&child, snapshot);
                snapshot.pop();
            }
        }
    }
}

glib::wrapper! {
    pub struct FormatToolbarHost(ObjectSubclass<host_imp::FormatToolbarHost>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for FormatToolbarHost {
    fn default() -> Self {
        Self::new()
    }
}

impl FormatToolbarHost {
    pub fn new() -> Self {
        let obj: Self = glib::Object::new();
        obj.set_hexpand(true);
        obj.set_vexpand(false);
        obj.set_halign(gtk4::Align::Fill);
        obj.set_focusable(false);
        obj.set_can_focus(false);
        obj
    }

    pub fn set_child(&self, child: Option<&impl IsA<gtk4::Widget>>) {
        let imp = self.imp();
        if let Some(old) = imp.child.borrow_mut().take() {
            old.unparent();
        }
        if let Some(child) = child {
            let widget: gtk4::Widget = child.clone().upcast();
            widget.set_parent(self);
            *imp.child.borrow_mut() = Some(widget);
        }
    }

    pub fn connect_width_changed(&self, cb: Option<WidthChangedCb>) {
        *self.imp().on_width_changed.borrow_mut() = cb;
    }

    pub fn clear_timers(&self) {
        let imp = self.imp();
        if let Some(src) = imp.idle_source.borrow_mut().take() {
            src.remove();
        }
        *imp.on_width_changed.borrow_mut() = None;
    }
}

enum TopLevelButton {
    Toggle(gtk4::ToggleButton),
    Action(gtk4::Button),
}

impl TopLevelButton {
    fn widget(&self) -> gtk4::Widget {
        match self {
            Self::Toggle(b) => b.clone().upcast(),
            Self::Action(b) => b.clone().upcast(),
        }
    }

    fn set_visible(&self, visible: bool) {
        match self {
            Self::Toggle(b) => b.set_visible(visible),
            Self::Action(b) => b.set_visible(visible),
        }
    }

    fn set_sensitive(&self, sensitive: bool) {
        match self {
            Self::Toggle(b) => b.set_sensitive(sensitive),
            Self::Action(b) => b.set_sensitive(sensitive),
        }
    }

    fn set_active(&self, active: bool) {
        match self {
            Self::Toggle(b) => {
                b.set_active(active);
                if active {
                    b.add_css_class("hortus-format-active");
                } else {
                    b.remove_css_class("hortus-format-active");
                }
            }
            Self::Action(b) => {
                if active {
                    b.add_css_class("hortus-format-active");
                } else {
                    b.remove_css_class("hortus-format-active");
                }
            }
        }
    }

    #[cfg(test)]
    fn is_visible(&self) -> bool {
        match self {
            Self::Toggle(b) => b.is_visible(),
            Self::Action(b) => b.is_visible(),
        }
    }

    #[cfg(test)]
    fn is_sensitive(&self) -> bool {
        match self {
            Self::Toggle(b) => b.is_sensitive(),
            Self::Action(b) => b.is_sensitive(),
        }
    }

    #[cfg(test)]
    fn is_active(&self) -> bool {
        match self {
            Self::Toggle(b) => b.is_active(),
            Self::Action(b) => b.has_css_class("hortus-format-active"),
        }
    }

    #[cfg(test)]
    fn emit_clicked(&self) {
        match self {
            Self::Toggle(b) => b.emit_clicked(),
            Self::Action(b) => b.emit_clicked(),
        }
    }
}

struct MenuRowEntry {
    action: MarkdownFormatAction,
    button: gtk4::Button,
    check_icon: gtk4::Image,
}

struct FormatToolbarInner {
    host: FormatToolbarHost,
    bar_box: gtk4::Box,
    heading_btn: gtk4::MenuButton,
    heading_label: gtk4::Label,
    heading_popover: gtk4::Popover,
    heading_rows: Vec<MenuRowEntry>,
    action_buttons: Vec<(MarkdownFormatAction, TopLevelButton)>,
    group_separators: [gtk4::Separator; 4],
    more_separator: gtk4::Separator,
    more_btn: gtk4::MenuButton,
    more_popover: gtk4::Popover,
    more_box: gtk4::Box,
    more_rows: RefCell<Vec<MenuRowEntry>>,
    partition: RefCell<FormatToolbarPartition>,
    state: RefCell<FormatToolbarState>,
    syncing: Rc<Cell<bool>>,
    popover_closing_guard: Cell<bool>,
    popover_restore_source: RefCell<Option<glib::SourceId>>,
    on_action: RefCell<Option<ActionCb>>,
    on_popover_closed: RefCell<Option<PopoverClosedCb>>,
}

impl Drop for FormatToolbarInner {
    fn drop(&mut self) {
        if let Some(src) = self.popover_restore_source.borrow_mut().take() {
            src.remove();
        }
        self.host.clear_timers();
        *self.on_action.borrow_mut() = None;
        *self.on_popover_closed.borrow_mut() = None;
    }
}

#[derive(Clone)]
pub struct FormatToolbar {
    inner: Rc<FormatToolbarInner>,
}

#[cfg(test)]
pub struct WeakFormatToolbarProbe(std::rc::Weak<FormatToolbarInner>);

#[cfg(test)]
impl WeakFormatToolbarProbe {
    pub fn strong_count(&self) -> usize {
        self.0.strong_count()
    }
}

impl Default for FormatToolbar {
    fn default() -> Self {
        Self::new()
    }
}

fn disable_focus_steal(widget: &impl IsA<gtk4::Widget>) {
    widget.set_focus_on_click(false);
    widget.set_focusable(false);
    widget.set_can_focus(false);
}

fn disable_menu_button_focus_steal(btn: &gtk4::MenuButton) {
    disable_focus_steal(btn);
    if let Some(child) = btn.first_child() {
        disable_focus_steal(&child);
    }
}

fn make_group_separator() -> gtk4::Separator {
    let sep = gtk4::Separator::new(gtk4::Orientation::Vertical);
    sep.add_css_class("hortus-format-sep");
    sep.set_valign(gtk4::Align::Center);
    disable_focus_steal(&sep);
    sep
}

fn make_menu_separator() -> gtk4::Separator {
    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
    sep.add_css_class("hortus-format-menu-sep");
    disable_focus_steal(&sep);
    sep
}

impl FormatToolbar {
    pub fn new() -> Self {
        let host = FormatToolbarHost::new();
        host.set_visible(false);
        host.update_property(&[gtk4::accessible::Property::Label(tr(
            Key::FormatToolbarLabel,
        ))]);

        let bar_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        bar_box.add_css_class("hortus-format-toolbar");
        bar_box.set_hexpand(true);
        bar_box.set_vexpand(false);
        bar_box.set_halign(gtk4::Align::Fill);
        bar_box.set_valign(gtk4::Align::Center);
        disable_focus_steal(&bar_box);

        let strip_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        strip_box.add_css_class("hortus-format-toolbar-strip");
        strip_box.set_halign(gtk4::Align::Center);
        strip_box.set_valign(gtk4::Align::Center);
        strip_box.set_hexpand(true);
        disable_focus_steal(&strip_box);
        bar_box.append(&strip_box);
        host.set_child(Some(&bar_box));

        let heading_label = gtk4::Label::new(Some("T"));
        heading_label.add_css_class("hortus-format-heading-label");
        heading_label.set_width_chars(2);
        heading_label.set_xalign(0.5);
        let chevron = create_format_icon_image_sized(FormatIconKind::ChevronDown, 12);
        let heading_content = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        heading_content.set_halign(gtk4::Align::Center);
        heading_content.set_valign(gtk4::Align::Center);
        heading_content.append(&heading_label);
        heading_content.append(&chevron);

        let heading_popover = gtk4::Popover::new();
        heading_popover.add_css_class("hortus-format-popover");
        heading_popover.set_autohide(true);
        heading_popover.set_has_arrow(false);
        heading_popover.set_position(gtk4::PositionType::Top);

        let heading_btn = gtk4::MenuButton::builder()
            .child(&heading_content)
            .popover(&heading_popover)
            .tooltip_text(tr(Key::FormatHeadingMenu))
            .valign(gtk4::Align::Center)
            .build();
        heading_btn.add_css_class("flat");
        heading_btn.add_css_class("hortus-format-heading-btn");
        heading_btn.update_property(&[gtk4::accessible::Property::Label(tr(
            Key::FormatHeadingMenu,
        ))]);
        disable_menu_button_focus_steal(&heading_btn);

        let more_popover = gtk4::Popover::new();
        more_popover.add_css_class("hortus-format-popover");
        more_popover.set_autohide(true);
        more_popover.set_has_arrow(false);
        more_popover.set_position(gtk4::PositionType::Top);
        let more_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        more_popover.set_child(Some(&more_box));

        let more_icon = create_format_icon_image(FormatIconKind::More);
        let more_btn = gtk4::MenuButton::builder()
            .child(&more_icon)
            .popover(&more_popover)
            .tooltip_text(tr(Key::FormatMoreMenu))
            .valign(gtk4::Align::Center)
            .visible(false)
            .build();
        more_btn.add_css_class("flat");
        more_btn.add_css_class("hortus-format-more-btn");
        more_btn.update_property(&[gtk4::accessible::Property::Label(tr(Key::FormatMoreMenu))]);
        disable_menu_button_focus_steal(&more_btn);

        let group_separators = [
            make_group_separator(),
            make_group_separator(),
            make_group_separator(),
            make_group_separator(),
        ];
        let more_separator = make_group_separator();
        more_separator.set_visible(false);

        let syncing = Rc::new(Cell::new(false));
        let initial_partition = FormatToolbarLayout::compute(1200);

        let inner = Rc::new_cyclic(|weak| {
            let mut action_buttons = Vec::with_capacity(ALL_TOP_LEVEL_CONTROLS.len());
            strip_box.append(&heading_btn);

            let mut sep_idx = 0usize;
            let mut prev_group = FormatToolbarGroup::Heading;
            for &ctrl in ALL_TOP_LEVEL_CONTROLS.iter().skip(1) {
                let FormatToolbarControl::Action(action) = ctrl else {
                    continue;
                };
                let group = ctrl.group();
                if group != prev_group {
                    strip_box.append(&group_separators[sep_idx]);
                    sep_idx += 1;
                    prev_group = group;
                }
                let icon = create_format_icon_image(FormatIconKind::for_action(action));
                let tooltip = tr(action_tooltip_key(action));
                let a11y_label = tr(action_label_key(action));
                let top_btn = if action == MarkdownFormatAction::HorizontalRule {
                    let btn = gtk4::Button::builder()
                        .child(&icon)
                        .tooltip_text(tooltip)
                        .valign(gtk4::Align::Center)
                        .build();
                    btn.add_css_class("flat");
                    btn.add_css_class("hortus-format-btn");
                    btn.update_property(&[gtk4::accessible::Property::Label(a11y_label)]);
                    disable_focus_steal(&btn);
                    let weak_click = weak.clone();
                    btn.connect_clicked(move |_| {
                        if let Some(inner) = weak_click.upgrade() {
                            Self::dispatch_action_inner(&inner, action);
                        }
                    });
                    TopLevelButton::Action(btn)
                } else {
                    let btn = gtk4::ToggleButton::builder()
                        .child(&icon)
                        .tooltip_text(tooltip)
                        .valign(gtk4::Align::Center)
                        .build();
                    btn.add_css_class("flat");
                    btn.add_css_class("hortus-format-btn");
                    btn.update_property(&[gtk4::accessible::Property::Label(a11y_label)]);
                    disable_focus_steal(&btn);
                    let weak_click = weak.clone();
                    let syncing_click = Rc::clone(&syncing);
                    btn.connect_toggled(move |toggle| {
                        if syncing_click.get() {
                            return;
                        }
                        syncing_click.set(true);
                        toggle.set_active(!toggle.is_active());
                        syncing_click.set(false);
                        if let Some(inner) = weak_click.upgrade() {
                            Self::dispatch_action_inner(&inner, action);
                        }
                    });
                    TopLevelButton::Toggle(btn)
                };
                strip_box.append(&top_btn.widget());
                action_buttons.push((action, top_btn));
            }
            strip_box.append(&more_separator);
            strip_box.append(&more_btn);

            let heading_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            let mut heading_rows = Vec::with_capacity(HEADING_MENU_ACTIONS.len());
            for (idx, &action) in HEADING_MENU_ACTIONS.iter().enumerate() {
                if idx == 1 {
                    heading_box.append(&make_menu_separator());
                }
                let entry = Self::build_heading_menu_row(weak.clone(), &heading_popover, action);
                heading_box.append(&entry.button);
                heading_rows.push(entry);
            }
            heading_popover.set_child(Some(&heading_box));

            let weak_hc = weak.clone();
            heading_popover.connect_closed(move |_| {
                if let Some(inner) = weak_hc.upgrade() {
                    Self::schedule_focus_restore_after_popover(&inner);
                }
            });
            let weak_mc = weak.clone();
            more_popover.connect_closed(move |_| {
                if let Some(inner) = weak_mc.upgrade() {
                    Self::schedule_focus_restore_after_popover(&inner);
                }
            });

            let weak_w = weak.clone();
            host.connect_width_changed(Some(Rc::new(move |w| {
                if let Some(inner) = weak_w.upgrade() {
                    // `w` 为宿主外盒总分配宽，与 `sync_for_width` 走同一换算路径
                    Self::apply_width_inner(&inner, w);
                }
            })));

            FormatToolbarInner {
                host,
                bar_box,
                heading_btn,
                heading_label,
                heading_popover,
                heading_rows,
                action_buttons,
                group_separators,
                more_separator,
                more_btn,
                more_popover,
                more_box,
                more_rows: RefCell::new(Vec::new()),
                partition: RefCell::new(initial_partition),
                state: RefCell::new(FormatToolbarState::default()),
                syncing,
                popover_closing_guard: Cell::new(false),
                popover_restore_source: RefCell::new(None),
                on_action: RefCell::new(None),
                on_popover_closed: RefCell::new(None),
            }
        });

        let toolbar = Self { inner };
        toolbar.apply_state(&FormatToolbarState::default());
        toolbar
    }

    fn build_heading_menu_row(
        weak: std::rc::Weak<FormatToolbarInner>,
        popover: &gtk4::Popover,
        action: MarkdownFormatAction,
    ) -> MenuRowEntry {
        let row_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let badge = gtk4::Label::new(Some(heading_action_badge(action)));
        badge.add_css_class("hortus-format-heading-label");
        badge.set_width_chars(2);
        badge.set_xalign(0.5);
        let text = gtk4::Label::new(Some(tr(action_label_key(action))));
        text.set_xalign(0.0);
        text.set_hexpand(true);
        let check_icon = gtk4::Image::from_icon_name("emblem-ok-symbolic");
        check_icon.set_pixel_size(14);
        check_icon.set_opacity(0.0);
        row_box.append(&badge);
        row_box.append(&text);
        row_box.append(&check_icon);

        let button = gtk4::Button::builder().child(&row_box).build();
        button.add_css_class("flat");
        button.add_css_class("hortus-format-menu-item");
        disable_focus_steal(&button);

        let pop_weak = popover.downgrade();
        button.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.popover_closing_guard.set(true);
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                Self::dispatch_action_inner(&inner, action);
                Self::schedule_focus_restore_after_popover(&inner);
            }
        });
        MenuRowEntry {
            action,
            button,
            check_icon,
        }
    }

    fn build_overflow_menu_row(
        weak: std::rc::Weak<FormatToolbarInner>,
        popover: &gtk4::Popover,
        action: MarkdownFormatAction,
    ) -> MenuRowEntry {
        let row_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let is_heading = HEADING_MENU_ACTIONS.contains(&action);
        if is_heading {
            let badge = gtk4::Label::new(Some(heading_action_badge(action)));
            badge.add_css_class("hortus-format-heading-label");
            badge.set_width_chars(2);
            badge.set_xalign(0.5);
            row_box.append(&badge);
        } else {
            let icon = create_format_icon_image(FormatIconKind::for_action(action));
            row_box.append(&icon);
        }
        let text = gtk4::Label::new(Some(tr(action_label_key(action))));
        text.set_xalign(0.0);
        text.set_hexpand(true);
        let check_icon = gtk4::Image::from_icon_name("emblem-ok-symbolic");
        check_icon.set_pixel_size(14);
        check_icon.set_opacity(0.0);
        row_box.append(&text);
        row_box.append(&check_icon);

        let button = gtk4::Button::builder().child(&row_box).build();
        button.add_css_class("flat");
        button.add_css_class("hortus-format-menu-item");
        disable_focus_steal(&button);

        let pop_weak = popover.downgrade();
        button.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.popover_closing_guard.set(true);
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                Self::dispatch_action_inner(&inner, action);
                Self::schedule_focus_restore_after_popover(&inner);
            }
        });
        MenuRowEntry {
            action,
            button,
            check_icon,
        }
    }

    fn dispatch_action_inner(inner: &Rc<FormatToolbarInner>, action: MarkdownFormatAction) {
        if !inner.state.borrow().is_enabled(action) {
            return;
        }
        let cb = inner.on_action.borrow().clone();
        if let Some(cb) = cb {
            cb(action);
        }
    }

    fn schedule_focus_restore_after_popover(inner: &Rc<FormatToolbarInner>) {
        inner.popover_closing_guard.set(true);
        if let Some(old) = inner.popover_restore_source.borrow_mut().take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        let src = glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else { return };
            inner.popover_restore_source.borrow_mut().take();
            let cb = inner.on_popover_closed.borrow().clone();
            if let Some(cb) = cb {
                cb();
            }
            inner.popover_closing_guard.set(false);
        });
        *inner.popover_restore_source.borrow_mut() = Some(src);
    }

    /// 以宿主外盒总宽（含 `.hortus-format-toolbar` 左右内边距）为唯一换算口径收折分区：
    /// 窗口真实缩放回调与 `sync_for_width` 共用此入口，临界宽下不再多算内边距而漏收折被硬裁切。
    fn apply_width_inner(inner: &Rc<FormatToolbarInner>, host_width: i32) {
        let mut total_budget = host_width;
        let mut chosen = FormatToolbarLayout::compute(total_budget);
        Self::apply_visibility_only(inner, &chosen);
        // 极端系统字体缩放下按含内边距的外盒真实 GTK4 测宽逐档收折，确保整条绝不超出宿主分配宽
        for _ in 0..ALL_TOP_LEVEL_CONTROLS.len() {
            let (min_w, _, _, _) = inner.bar_box.measure(gtk4::Orientation::Horizontal, -1);
            if min_w <= host_width || chosen.visible.is_empty() {
                break;
            }
            let step = (min_w - host_width).max(FORMAT_TOOLBAR_BUTTON_SIZE_PX);
            total_budget = total_budget.saturating_sub(step);
            let narrower = FormatToolbarLayout::compute(total_budget);
            if narrower == chosen {
                break;
            }
            chosen = narrower;
            Self::apply_visibility_only(inner, &chosen);
        }
        if *inner.partition.borrow() == chosen {
            return;
        }
        *inner.partition.borrow_mut() = chosen.clone();
        Self::rebuild_more_rows(inner, &chosen);
        let st = inner.state.borrow().clone();
        Self::apply_state_inner(inner, &st);
    }

    fn apply_visibility_only(inner: &Rc<FormatToolbarInner>, partition: &FormatToolbarPartition) {
        let is_vis = |ctrl: FormatToolbarControl| partition.visible.contains(&ctrl);
        inner
            .heading_btn
            .set_visible(is_vis(FormatToolbarControl::HeadingMenu));

        for &(action, ref btn) in &inner.action_buttons {
            btn.set_visible(is_vis(FormatToolbarControl::Action(action)));
        }

        // 仅在前后两组均有可见项时显示组间分隔线
        let group_has_visible = [
            partition
                .visible
                .iter()
                .any(|c| c.group() == FormatToolbarGroup::Heading),
            partition
                .visible
                .iter()
                .any(|c| c.group() == FormatToolbarGroup::Inline),
            partition
                .visible
                .iter()
                .any(|c| c.group() == FormatToolbarGroup::Links),
            partition
                .visible
                .iter()
                .any(|c| c.group() == FormatToolbarGroup::ListsAndQuote),
            partition
                .visible
                .iter()
                .any(|c| c.group() == FormatToolbarGroup::Blocks),
        ];
        for idx in 0..4 {
            let left_any = group_has_visible[..=idx].iter().any(|&v| v);
            let right_any = group_has_visible[idx + 1];
            inner.group_separators[idx].set_visible(left_any && right_any);
        }

        let has_overflow = partition.has_overflow();
        inner
            .more_separator
            .set_visible(has_overflow && !partition.visible.is_empty());
        inner.more_btn.set_visible(has_overflow);
        if !has_overflow && inner.more_popover.is_visible() {
            inner.more_popover.popdown();
        }
    }

    fn rebuild_more_rows(inner: &Rc<FormatToolbarInner>, partition: &FormatToolbarPartition) {
        // 仅当分区发生变化时重建溢出菜单子项，保留原分组分隔线与图标
        while let Some(child) = inner.more_box.first_child() {
            inner.more_box.remove(&child);
        }
        let mut new_rows = Vec::new();
        let mut prev_group: Option<FormatToolbarGroup> = None;
        for &ctrl in &partition.overflow {
            let group = ctrl.group();
            if prev_group.is_some_and(|pg| pg != group) {
                inner.more_box.append(&make_menu_separator());
            }
            for (idx, &action) in ctrl.expand_actions().iter().enumerate() {
                if ctrl == FormatToolbarControl::HeadingMenu && idx == 1 {
                    inner.more_box.append(&make_menu_separator());
                }
                let entry = Self::build_overflow_menu_row(
                    Rc::downgrade(inner),
                    &inner.more_popover,
                    action,
                );
                inner.more_box.append(&entry.button);
                new_rows.push(entry);
            }
            prev_group = Some(group);
        }
        *inner.more_rows.borrow_mut() = new_rows;
    }

    fn apply_state_inner(inner: &FormatToolbarInner, state: &FormatToolbarState) {
        inner.syncing.set(true);

        let heading_enabled = state.is_enabled(MarkdownFormatAction::Heading1);
        inner.heading_label.set_text(state.heading_badge());
        inner.heading_btn.set_sensitive(heading_enabled);
        if state.is_heading_active() {
            inner.heading_btn.add_css_class("hortus-format-active");
        } else {
            inner.heading_btn.remove_css_class("hortus-format-active");
        }
        if !heading_enabled && inner.heading_popover.is_visible() {
            inner.heading_popover.popdown();
        }

        for row in &inner.heading_rows {
            let enabled = state.is_enabled(row.action);
            let active = state.is_active(row.action);
            row.button.set_sensitive(enabled);
            row.check_icon.set_opacity(if active { 1.0 } else { 0.0 });
            if active {
                row.button.add_css_class("hortus-format-active");
            } else {
                row.button.remove_css_class("hortus-format-active");
            }
        }

        for &(action, ref btn) in &inner.action_buttons {
            let enabled = state.is_enabled(action);
            let active = state.is_active(action);
            btn.set_sensitive(enabled);
            btn.set_active(active);
        }

        let mut any_overflow_enabled = false;
        for row in inner.more_rows.borrow().iter() {
            let enabled = state.is_enabled(row.action);
            let active = state.is_active(row.action);
            if enabled {
                any_overflow_enabled = true;
            }
            row.button.set_sensitive(enabled);
            row.check_icon.set_opacity(if active { 1.0 } else { 0.0 });
            if active {
                row.button.add_css_class("hortus-format-active");
            } else {
                row.button.remove_css_class("hortus-format-active");
            }
        }
        let more_sensitive = !state.is_fully_disabled() && any_overflow_enabled;
        inner.more_btn.set_sensitive(more_sensitive);
        if !more_sensitive && inner.more_popover.is_visible() {
            inner.more_popover.popdown();
        }

        inner.syncing.set(false);
    }

    pub fn root(&self) -> &gtk4::Widget {
        self.inner.host.upcast_ref()
    }

    pub fn set_on_action(&self, cb: Option<ActionCb>) {
        *self.inner.on_action.borrow_mut() = cb;
    }

    pub fn set_on_popover_closed(&self, cb: Option<PopoverClosedCb>) {
        *self.inner.on_popover_closed.borrow_mut() = cb;
    }

    pub fn set_visible_policy(&self, visible: bool) {
        if !visible {
            if self.inner.heading_popover.is_visible() {
                self.inner.heading_popover.popdown();
            }
            if self.inner.more_popover.is_visible() {
                self.inner.more_popover.popdown();
            }
        }
        if self.inner.host.is_visible() != visible {
            self.inner.host.set_visible(visible);
        }
    }

    #[cfg(test)]
    pub fn is_visible(&self) -> bool {
        self.inner.host.is_visible()
    }

    pub fn sync_for_width(&self, width: i32) {
        if width > 0 {
            Self::apply_width_inner(&self.inner, width);
        }
    }

    pub fn apply_state(&self, state: &FormatToolbarState) {
        *self.inner.state.borrow_mut() = state.clone();
        Self::apply_state_inner(&self.inner, state);
    }

    /// 判断控件是否属于工具栏或其标题/更多格式弹出菜单（供表格/代码块失焦守卫保护）。
    pub fn contains_widget(&self, widget: &gtk4::Widget) -> bool {
        let root: &gtk4::Widget = self.inner.host.upcast_ref();
        if widget == root || widget.is_ancestor(root) {
            return true;
        }
        let hp: &gtk4::Widget = self.inner.heading_popover.upcast_ref();
        if widget == hp || widget.is_ancestor(hp) {
            return true;
        }
        let mp: &gtk4::Widget = self.inner.more_popover.upcast_ref();
        widget == mp || widget.is_ancestor(mp)
    }

    /// 标题或溢出菜单正打开，或刚关闭尚处于焦点交还保护窗口。
    pub fn is_popover_active(&self) -> bool {
        self.inner.heading_popover.is_visible()
            || self.inner.more_popover.is_visible()
            || self.inner.popover_closing_guard.get()
    }

    /// 返回弱引用控件归属判定回调（供 `LivePreviewBlocksController` 失焦守卫使用，零强引用环）。
    pub fn weak_contains_widget_callback(&self) -> Rc<dyn Fn(&gtk4::Widget) -> bool> {
        let weak = Rc::downgrade(&self.inner);
        Rc::new(move |widget| {
            weak.upgrade()
                .map(|inner| Self { inner }.contains_widget(widget))
                .unwrap_or(false)
        })
    }

    /// 返回弱引用菜单展开状态回调（供 `LivePreviewBlocksController` 失焦守卫使用，零强引用环）。
    pub fn weak_popover_active_callback(&self) -> Rc<dyn Fn() -> bool> {
        let weak = Rc::downgrade(&self.inner);
        Rc::new(move || {
            weak.upgrade()
                .map(|inner| Self { inner }.is_popover_active())
                .unwrap_or(false)
        })
    }

    /// 标签页或窗口销毁前彻底释放定时器、回调与 `Popover`，确保零 `Rc` 泄漏与零 GTK 告警。
    pub fn teardown(&self) {
        if let Some(src) = self.inner.popover_restore_source.borrow_mut().take() {
            src.remove();
        }
        self.inner.popover_closing_guard.set(false);
        self.inner.host.clear_timers();
        *self.inner.on_action.borrow_mut() = None;
        *self.inner.on_popover_closed.borrow_mut() = None;
        self.inner.heading_popover.popdown();
        self.inner.more_popover.popdown();
        self.inner.heading_btn.set_popover(None::<&gtk4::Popover>);
        self.inner.more_btn.set_popover(None::<&gtk4::Popover>);
        self.inner.more_rows.borrow_mut().clear();
    }

    #[cfg(test)]
    pub fn weak_probe(&self) -> WeakFormatToolbarProbe {
        WeakFormatToolbarProbe(Rc::downgrade(&self.inner))
    }

    #[cfg(test)]
    pub fn current_state(&self) -> FormatToolbarState {
        self.inner.state.borrow().clone()
    }

    #[cfg(test)]
    pub fn current_partition(&self) -> FormatToolbarPartition {
        self.inner.partition.borrow().clone()
    }

    #[cfg(test)]
    pub fn heading_button_label(&self) -> String {
        self.inner.heading_label.text().to_string()
    }

    #[cfg(test)]
    pub fn is_heading_button_visible(&self) -> bool {
        self.inner.heading_btn.is_visible()
    }

    #[cfg(test)]
    pub fn is_heading_button_sensitive(&self) -> bool {
        self.inner.heading_btn.is_sensitive()
    }

    #[cfg(test)]
    pub fn is_heading_button_active(&self) -> bool {
        self.inner.heading_btn.has_css_class("hortus-format-active")
    }

    #[cfg(test)]
    pub fn is_more_button_visible(&self) -> bool {
        self.inner.more_btn.is_visible()
    }

    #[cfg(test)]
    pub fn is_more_button_sensitive(&self) -> bool {
        self.inner.more_btn.is_sensitive()
    }

    #[cfg(test)]
    pub fn is_action_button_visible(&self, action: MarkdownFormatAction) -> bool {
        self.inner
            .action_buttons
            .iter()
            .find(|(a, _)| *a == action)
            .is_some_and(|(_, btn)| btn.is_visible())
    }

    #[cfg(test)]
    pub fn is_action_button_sensitive(&self, action: MarkdownFormatAction) -> bool {
        if HEADING_MENU_ACTIONS.contains(&action) {
            return self
                .inner
                .heading_rows
                .iter()
                .find(|r| r.action == action)
                .is_some_and(|r| r.button.is_sensitive());
        }
        self.inner
            .action_buttons
            .iter()
            .find(|(a, _)| *a == action)
            .is_some_and(|(_, btn)| btn.is_sensitive())
    }

    #[cfg(test)]
    pub fn is_action_button_active(&self, action: MarkdownFormatAction) -> bool {
        if HEADING_MENU_ACTIONS.contains(&action) {
            return self
                .inner
                .heading_rows
                .iter()
                .find(|r| r.action == action)
                .is_some_and(|r| r.check_icon.opacity() > 0.5);
        }
        self.inner
            .action_buttons
            .iter()
            .find(|(a, _)| *a == action)
            .is_some_and(|(_, btn)| btn.is_active())
    }

    #[cfg(test)]
    pub fn trigger_action_for_test(&self, action: MarkdownFormatAction) {
        if let Some(row) = self.inner.heading_rows.iter().find(|r| r.action == action) {
            if row.button.is_sensitive() {
                row.button.emit_clicked();
            }
            return;
        }
        if let Some((_, btn)) = self.inner.action_buttons.iter().find(|(a, _)| *a == action)
            && btn.is_sensitive()
        {
            btn.emit_clicked();
        }
    }

    #[cfg(test)]
    pub fn open_more_popover_for_test(&self) -> bool {
        if !self.inner.more_btn.is_visible() || !self.inner.more_btn.is_sensitive() {
            return false;
        }
        self.inner.more_popover.popup();
        true
    }

    #[cfg(test)]
    pub fn trigger_overflow_action_for_test(&self, action: MarkdownFormatAction) -> bool {
        let target = self
            .inner
            .more_rows
            .borrow()
            .iter()
            .find(|r| r.action == action)
            .map(|r| r.button.clone());
        if let Some(btn) = target
            && btn.is_sensitive()
        {
            btn.emit_clicked();
            return true;
        }
        false
    }

    #[cfg(test)]
    pub fn overflow_row_states_for_test(&self) -> Vec<(MarkdownFormatAction, bool, bool)> {
        self.inner
            .more_rows
            .borrow()
            .iter()
            .map(|r| {
                (
                    r.action,
                    r.button.is_sensitive(),
                    r.check_icon.opacity() > 0.5,
                )
            })
            .collect()
    }

    #[cfg(test)]
    pub fn strip_allocated_width(&self) -> i32 {
        self.inner
            .bar_box
            .first_child()
            .map(|strip| strip.width())
            .unwrap_or(0)
    }

    /// 工具栏外盒 CSS 左右内边距合计（`.hortus-format-toolbar` 的 `padding: 4px 8px`）。
    #[cfg(test)]
    pub fn horizontal_padding_px() -> i32 {
        super::model::FORMAT_TOOLBAR_HORIZONTAL_PADDING_PX
    }

    /// 外盒 `.hortus-format-toolbar` 真实最小宽（含 CSS 内边距，GTK4 实测）。
    #[cfg(test)]
    pub fn bar_box_min_width(&self) -> i32 {
        self.inner
            .bar_box
            .measure(gtk4::Orientation::Horizontal, -1)
            .0
    }

    /// 条带 `.hortus-format-toolbar-strip` 真实最小宽（不含外盒内边距，GTK4 实测）。
    #[cfg(test)]
    pub fn strip_min_width(&self) -> i32 {
        self.inner
            .bar_box
            .first_child()
            .map(|strip| strip.measure(gtk4::Orientation::Horizontal, -1).0)
            .unwrap_or(0)
    }

    #[cfg(test)]
    pub fn host_allocated_width(&self) -> i32 {
        self.inner.host.width()
    }

    #[cfg(test)]
    pub fn host_allocated_height(&self) -> i32 {
        self.inner.host.height()
    }
}
