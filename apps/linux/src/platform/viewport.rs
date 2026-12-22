// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! GTK4 真宽度感知阅读容器与编辑宿主：`WidgetImpl::size_allocate` + 统一 920px 列宽 + 空闲首对齐 + 90ms 防抖重排。

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

pub const READING_COLUMN_MAX_WIDTH: i32 = 920;

const H_PADDING_BREAKPOINT: i32 = 820;
const H_PADDING_NARROW: i32 = 24;
const H_PADDING_WIDE: i32 = 44;
const MIN_VIEWPORT_WIDTH: i32 = 240;
const REFLOW_THRESHOLD_PX: i32 = 16;
const DEBOUNCE_MS: u64 = 90;

pub fn responsive_horizontal_padding(width: i32) -> i32 {
    let range = (H_PADDING_WIDE - H_PADDING_NARROW) * 2;
    H_PADDING_NARROW * 2 + (width - (H_PADDING_BREAKPOINT - range)).clamp(0, range)
}

/// 统一计算阅读列与源码编辑区居中列宽和水平留白：`(col_w, side_offset)`。
pub fn effective_reading_column_width(viewport_w: i32, max_w: Option<i32>) -> (i32, i32) {
    let total_pad = responsive_horizontal_padding(viewport_w);
    let unclamped = (viewport_w - total_pad).max(1);
    let col_w = max_w
        .filter(|&m| m > 0)
        .map_or(unclamped, |m| unclamped.min(m));
    let side_offset = ((viewport_w - col_w) / 2).max(total_pad / 2);
    (col_w, side_offset)
}

/// 按宿主实际宽度计算源码编辑区左右留白，保证正文列宽不低于 120px 且不超过 920px。
pub fn expected_edit_side_offset(width: i32) -> i32 {
    if width <= 0 {
        return 0;
    }
    let (_, raw_side_offset) =
        effective_reading_column_width(width, Some(READING_COLUMN_MAX_WIDTH));
    let max_side_offset = (width - 120).max(0) / 2;
    raw_side_offset.min(max_side_offset)
}

pub fn edit_column_width(view: &gtk4::TextView, fallback: i32) -> i32 {
    let host = view
        .ancestor(HortusEditHost::static_type())
        .and_downcast::<HortusEditHost>();
    if let Some(host) = host {
        let width = host.last_allocated_size().0;
        if width > 0 {
            return host.content_width(width);
        }
    }
    if view.width() > 0 {
        (view.width() - view.left_margin() - view.right_margin()).max(1)
    } else {
        fallback.max(1)
    }
}

type WidthCallback = Rc<dyn Fn(i32)>;

mod imp {
    use super::*;

    pub struct HortusReadingViewport {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub max_content_width: Cell<i32>,
        pub horizontal_padding: Cell<i32>,
        pub last_allocated_w: Cell<i32>,
        pub settled_w: Cell<i32>,
        pub resize_alloc_count: Cell<u32>,
        pub reflow_count: Cell<u32>,
        pub idle_source: RefCell<Option<glib::SourceId>>,
        pub debounce_source: RefCell<Option<glib::SourceId>>,
        pub on_relayout: RefCell<Option<WidthCallback>>,
    }

    impl Default for HortusReadingViewport {
        fn default() -> Self {
            Self {
                child: RefCell::new(None),
                max_content_width: Cell::new(READING_COLUMN_MAX_WIDTH),
                horizontal_padding: Cell::new(H_PADDING_WIDE * 2),
                last_allocated_w: Cell::new(0),
                settled_w: Cell::new(0),
                resize_alloc_count: Cell::new(0),
                reflow_count: Cell::new(0),
                idle_source: RefCell::new(None),
                debounce_source: RefCell::new(None),
                on_relayout: RefCell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HortusReadingViewport {
        const NAME: &'static str = "HortusReadingViewport";
        type Type = super::HortusReadingViewport;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for HortusReadingViewport {
        fn dispose(&self) {
            if let Some(src) = self.idle_source.borrow_mut().take() {
                src.remove();
            }
            if let Some(src) = self.debounce_source.borrow_mut().take() {
                src.remove();
            }
            *self.on_relayout.borrow_mut() = None;
            let old = self.child.borrow_mut().take();
            if let Some(child) = old {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for HortusReadingViewport {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            self.child
                .borrow()
                .as_ref()
                .map(|c| c.request_mode())
                .unwrap_or(gtk4::SizeRequestMode::ConstantSize)
        }

        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let child = self.child.borrow().clone();
            let Some(child) = child else {
                return (0, 0, -1, -1);
            };
            match orientation {
                gtk4::Orientation::Horizontal => {
                    let (min, nat, min_base, nat_base) = child.measure(orientation, for_size);
                    // 安全最小宽封顶 240px：绝不把内部宽块级控件顶破 AdwToastOverlay。
                    let safe_min = (min + H_PADDING_NARROW * 2).clamp(0, MIN_VIEWPORT_WIDTH);
                    let safe_nat = (nat + H_PADDING_WIDE * 2).max(safe_min);
                    (safe_min, safe_nat, min_base, nat_base)
                }
                _ => {
                    let inner_for = if for_size >= 0 {
                        let max_w = self.max_content_width.get();
                        let (col_w, _) =
                            effective_reading_column_width(for_size, (max_w > 0).then_some(max_w));
                        col_w
                    } else {
                        for_size
                    };
                    child.measure(orientation, inner_for)
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let total_pad = responsive_horizontal_padding(width);
            self.horizontal_padding.set(total_pad);
            let max_w = self.max_content_width.get();
            let (col_w, side_offset) =
                effective_reading_column_width(width, (max_w > 0).then_some(max_w));
            let child = self.child.borrow().clone();
            if let Some(child) = child {
                let transform = gtk4::gsk::Transform::new()
                    .translate(&gtk4::graphene::Point::new(side_offset as f32, 0.0));
                child.allocate(col_w, height, baseline, Some(transform));
            }
            let avail_w = col_w;
            if self.last_allocated_w.get() != avail_w {
                self.last_allocated_w.set(avail_w);
                self.resize_alloc_count
                    .set(self.resize_alloc_count.get().saturating_add(1));
                self.schedule_width_callback(avail_w);
            }
        }
    }

    impl HortusReadingViewport {
        fn cancel_pending(&self) {
            if let Some(src) = self.idle_source.borrow_mut().take() {
                src.remove();
            }
            if let Some(src) = self.debounce_source.borrow_mut().take() {
                src.remove();
            }
        }

        fn schedule_width_callback(&self, avail_w: i32) {
            self.cancel_pending();
            let weak = self.obj().downgrade();
            if self.settled_w.get() == 0 {
                let id = glib::idle_add_local_once(move || {
                    let Some(obj) = weak.upgrade() else { return };
                    let imp = obj.imp();
                    imp.idle_source.borrow_mut().take();
                    if imp.last_allocated_w.get() != avail_w {
                        return;
                    }
                    let cb = imp.on_relayout.borrow().clone();
                    if let Some(cb) = cb {
                        cb(avail_w);
                    }
                });
                *self.idle_source.borrow_mut() = Some(id);
            } else {
                let id =
                    glib::timeout_add_local_once(Duration::from_millis(DEBOUNCE_MS), move || {
                        let Some(obj) = weak.upgrade() else { return };
                        let imp = obj.imp();
                        imp.debounce_source.borrow_mut().take();
                        if imp.last_allocated_w.get() != avail_w {
                            return;
                        }
                        let prev = imp.settled_w.get();
                        if (avail_w - prev).abs() < REFLOW_THRESHOLD_PX {
                            return;
                        }
                        imp.settled_w.set(avail_w);
                        imp.reflow_count
                            .set(imp.reflow_count.get().saturating_add(1));
                        let cb = imp.on_relayout.borrow().clone();
                        if let Some(cb) = cb {
                            cb(avail_w);
                        }
                    });
                *self.debounce_source.borrow_mut() = Some(id);
            }
        }
    }
}

glib::wrapper! {
    pub struct HortusReadingViewport(ObjectSubclass<imp::HortusReadingViewport>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for HortusReadingViewport {
    fn default() -> Self {
        Self::new()
    }
}

impl HortusReadingViewport {
    pub fn new() -> Self {
        let obj: Self = glib::Object::new();
        obj.set_hexpand(true);
        obj.set_vexpand(true);
        obj
    }

    pub fn set_child(&self, child: Option<&impl IsA<gtk4::Widget>>) {
        let imp = self.imp();
        let old = imp.child.borrow_mut().take();
        if let Some(old_child) = old {
            old_child.unparent();
        }
        if let Some(child) = child {
            let widget: gtk4::Widget = child.clone().upcast();
            widget.set_parent(self);
            *imp.child.borrow_mut() = Some(widget);
        }
    }

    pub fn connect_relayout_width(&self, cb: impl Fn(i32) + 'static) {
        *self.imp().on_relayout.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn set_max_content_width(&self, max_w: Option<i32>) {
        let normalized = max_w.filter(|&w| w > 0).unwrap_or(0);
        let imp = self.imp();
        if imp.max_content_width.get() != normalized {
            imp.max_content_width.set(normalized);
            self.queue_resize();
        }
    }

    pub fn max_content_width(&self) -> Option<i32> {
        let w = self.imp().max_content_width.get();
        (w > 0).then_some(w)
    }

    pub fn last_allocated_width(&self) -> i32 {
        self.imp().last_allocated_w.get()
    }

    pub fn settled_width(&self) -> i32 {
        self.imp().settled_w.get()
    }

    pub fn set_settled_width(&self, width: i32) {
        self.imp().settled_w.set(width.max(0));
    }

    pub fn mark_reflowed_width(&self, width: i32) {
        let imp = self.imp();
        imp.settled_w.set(width.max(0));
        imp.reflow_count
            .set(imp.reflow_count.get().saturating_add(1));
    }

    pub fn resize_alloc_count(&self) -> u32 {
        self.imp().resize_alloc_count.get()
    }

    pub fn reflow_count(&self) -> u32 {
        self.imp().reflow_count.get()
    }

    pub fn clear_timers(&self) {
        let imp = self.imp();
        if let Some(src) = imp.idle_source.borrow_mut().take() {
            src.remove();
        }
        if let Some(src) = imp.debounce_source.borrow_mut().take() {
            src.remove();
        }
        *imp.on_relayout.borrow_mut() = None;
    }
}

#[cfg(test)]
thread_local! {
    static IN_EDIT_ALLOCATE_DEPTH: Cell<usize> = const { Cell::new(0) };
    static ALLOCATE_SYNC_QUEUE_RESIZE_COUNT: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
struct EnterEditAllocateGuard;

#[cfg(test)]
impl EnterEditAllocateGuard {
    fn enter() -> Self {
        IN_EDIT_ALLOCATE_DEPTH.with(|d| d.set(d.get().saturating_add(1)));
        Self
    }
}

#[cfg(test)]
impl Drop for EnterEditAllocateGuard {
    fn drop(&mut self) {
        IN_EDIT_ALLOCATE_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// 供测试断言 `HortusEditLayout::allocate` 周期内零同步 `queue_resize()` 触发。
#[cfg(test)]
pub(crate) fn note_slot_queue_resize() {
    IN_EDIT_ALLOCATE_DEPTH.with(|d| {
        if d.get() > 0 {
            ALLOCATE_SYNC_QUEUE_RESIZE_COUNT.with(|c| c.set(c.get().saturating_add(1)));
        }
    });
}

#[cfg(test)]
pub(crate) fn reset_allocate_sync_queue_resize_count() {
    ALLOCATE_SYNC_QUEUE_RESIZE_COUNT.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn allocate_sync_queue_resize_count() -> usize {
    ALLOCATE_SYNC_QUEUE_RESIZE_COUNT.with(Cell::get)
}

mod edit_layout_imp {
    use super::*;

    #[derive(Default)]
    pub struct HortusEditLayout;

    #[glib::object_subclass]
    impl ObjectSubclass for HortusEditLayout {
        const NAME: &'static str = "HortusEditLayout";
        type Type = super::HortusEditLayout;
        type ParentType = gtk4::LayoutManager;
    }

    impl ObjectImpl for HortusEditLayout {}

    impl LayoutManagerImpl for HortusEditLayout {
        fn request_mode(&self, widget: &gtk4::Widget) -> gtk4::SizeRequestMode {
            widget
                .first_child()
                .map(|c| c.request_mode())
                .unwrap_or(gtk4::SizeRequestMode::ConstantSize)
        }

        fn measure(
            &self,
            widget: &gtk4::Widget,
            orientation: gtk4::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let Some(child) = widget.first_child() else {
                return (0, 0, -1, -1);
            };
            if !child.should_layout() {
                return (0, 0, -1, -1);
            }
            child.measure(orientation, for_size)
        }

        fn allocate(&self, widget: &gtk4::Widget, width: i32, height: i32, baseline: i32) {
            #[cfg(test)]
            let _alloc_guard = super::EnterEditAllocateGuard::enter();
            let (min_overlay_w, min_overlay_h) = widget
                .downcast_ref::<super::HortusEditHost>()
                .map_or((0, 0), super::HortusEditHost::min_overlay_size);
            if let Some(child) = widget.first_child()
                && child.should_layout()
            {
                // Child minima include mounted TextView overlays and can change
                // immediately when a narrow column wraps more text.
                let allocated_width = width.max(min_overlay_w);
                let (child_min_height, _, _, _) =
                    child.measure(gtk4::Orientation::Vertical, allocated_width);
                child.allocate(
                    allocated_width,
                    height.max(min_overlay_h).max(child_min_height),
                    baseline,
                    None,
                );
            }
            if let Some(host) = widget.downcast_ref::<super::HortusEditHost>() {
                host.on_allocated(width, height);
            }
        }
    }
}

glib::wrapper! {
    pub struct HortusEditLayout(ObjectSubclass<edit_layout_imp::HortusEditLayout>)
        @extends gtk4::LayoutManager;
}

impl HortusEditLayout {
    fn new() -> Self {
        glib::Object::new()
    }
}

type ViewportAllocatedCallback = Rc<dyn Fn(i32, i32, i32)>;

mod edit_imp {
    use super::*;

    #[derive(Default)]
    pub struct HortusEditHost {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub edit_view: RefCell<Option<glib::WeakRef<gtk4::TextView>>>,
        pub margin_guards: RefCell<Vec<(glib::WeakRef<gtk4::TextView>, glib::SignalHandlerId)>>,
        pub hadj_guard: RefCell<Option<(glib::WeakRef<gtk4::Adjustment>, glib::SignalHandlerId)>>,
        pub last_width: Cell<i32>,
        pub last_height: Cell<i32>,
        pub content_width: Cell<i32>,
        pub min_overlay_size: Cell<(i32, i32)>,
        pub idle_source: RefCell<Option<glib::SourceId>>,
        pub on_viewport_allocated: RefCell<Option<ViewportAllocatedCallback>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HortusEditHost {
        const NAME: &'static str = "HortusEditHost";
        type Type = super::HortusEditHost;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for HortusEditHost {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_overflow(gtk4::Overflow::Hidden);
            self.obj().set_layout_manager(Some(HortusEditLayout::new()));
        }

        fn dispose(&self) {
            if let Some(src) = self.idle_source.borrow_mut().take() {
                src.remove();
            }
            for (weak_view, handler_id) in self.margin_guards.borrow_mut().drain(..) {
                if let Some(view) = weak_view.upgrade() {
                    view.disconnect(handler_id);
                }
            }
            if let Some((weak_adj, handler_id)) = self.hadj_guard.borrow_mut().take()
                && let Some(adj) = weak_adj.upgrade()
            {
                adj.disconnect(handler_id);
            }
            *self.edit_view.borrow_mut() = None;
            *self.on_viewport_allocated.borrow_mut() = None;
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for HortusEditHost {
        fn focus(&self, direction: gtk4::DirectionType) -> bool {
            self.child
                .borrow()
                .as_ref()
                .is_some_and(|child| child.child_focus(direction))
        }

        fn grab_focus(&self) -> bool {
            if let Some(view) = self
                .edit_view
                .borrow()
                .as_ref()
                .and_then(glib::WeakRef::upgrade)
            {
                return view.grab_focus();
            }
            self.child
                .borrow()
                .as_ref()
                .is_some_and(gtk4::prelude::WidgetExt::grab_focus)
        }
    }

    impl HortusEditHost {
        pub(super) fn schedule_margin_sync(&self) {
            if let Some(src) = self.idle_source.borrow_mut().take() {
                src.remove();
            }
            let weak = self.obj().downgrade();
            let id = glib::idle_add_local_once(move || {
                let Some(obj) = weak.upgrade() else { return };
                let imp = obj.imp();
                imp.idle_source.borrow_mut().take();
                let w = obj.width();
                let h = obj.height();
                let effective_w = if w > 0 { w } else { imp.last_width.get() };
                let effective_h = if h > 0 { h } else { imp.last_height.get() };
                obj.sync_margins_for_width(effective_w);
                if effective_w > 0 && effective_h > 0 {
                    let content = obj.content_width(effective_w);
                    imp.content_width.set(content);
                    let cb = imp.on_viewport_allocated.borrow().clone();
                    if let Some(cb) = cb {
                        cb(effective_w, effective_h, content);
                    }
                }
            });
            *self.idle_source.borrow_mut() = Some(id);
        }
    }
}

glib::wrapper! {
    /// 轻量编辑视图外包容器：采用标准 `BinLayout` 保持 `edit_scrolled` 原生虚拟滚动，
    /// 并独占按宿主真实宽度同步 `edit_view` 居中列宽留白与水平滚动归零。
    pub struct HortusEditHost(ObjectSubclass<edit_imp::HortusEditHost>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for HortusEditHost {
    fn default() -> Self {
        Self::new()
    }
}

impl HortusEditHost {
    pub fn new() -> Self {
        let obj: Self = glib::Object::new();
        obj.set_hexpand(true);
        obj.set_vexpand(true);
        obj
    }

    /// 绑定分配周期外（单次合并 idle）视口尺寸变更通知，杜绝在 `LayoutManager::allocate` 内部触发 `queue_resize()`。
    pub fn connect_viewport_allocated(&self, cb: impl Fn(i32, i32, i32) + 'static) {
        *self.imp().on_viewport_allocated.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn set_min_overlay_size(&self, width: i32, height: i32) {
        let size = (width.max(0), height.max(0));
        let old = self.imp().min_overlay_size.replace(size);
        if (size.0 < old.0 || size.1 < old.1)
            && let Some(child) = self.first_child()
            && (child.width() > self.width() || child.height() > self.height())
        {
            self.queue_allocate();
        }
    }

    pub fn min_overlay_size(&self) -> (i32, i32) {
        self.imp().min_overlay_size.get()
    }

    pub fn last_allocated_size(&self) -> (i32, i32) {
        (self.imp().last_width.get(), self.imp().last_height.get())
    }

    pub(super) fn on_allocated(&self, width: i32, height: i32) {
        if width <= 0 {
            return;
        }
        let imp = self.imp();
        let expected = expected_edit_side_offset(width);
        let margins_stale = imp
            .edit_view
            .borrow()
            .as_ref()
            .and_then(glib::WeakRef::upgrade)
            .is_some_and(|view| view.left_margin() != expected || view.right_margin() != expected);
        let hadj_drifted = imp
            .child
            .borrow()
            .as_ref()
            .and_then(|c| c.downcast_ref::<gtk4::ScrolledWindow>())
            .is_some_and(|s| s.hadjustment().value().abs() > 0.01);
        let dims_changed =
            imp.last_width.get() != width || (height > 0 && imp.last_height.get() != height);
        if dims_changed
            || margins_stale
            || hadj_drifted
            || self.content_width(width) != imp.content_width.get()
        {
            imp.last_width.set(width);
            if height > 0 {
                imp.last_height.set(height);
            }
            imp.schedule_margin_sync();
        }
    }

    fn content_width(&self, host_width: i32) -> i32 {
        let expected = expected_edit_side_offset(host_width);
        let view_width = self
            .imp()
            .edit_view
            .borrow()
            .as_ref()
            .and_then(glib::WeakRef::upgrade)
            .map_or(host_width, |view| {
                if view.width() > 0 {
                    view.width().min(host_width)
                } else {
                    host_width
                }
            });
        (view_width - expected * 2).max(1)
    }

    pub fn set_child(&self, child: Option<&impl IsA<gtk4::Widget>>) {
        let imp = self.imp();
        if let Some((weak_adj, handler_id)) = imp.hadj_guard.borrow_mut().take()
            && let Some(adj) = weak_adj.upgrade()
        {
            adj.disconnect(handler_id);
        }
        let old = imp.child.borrow_mut().take();
        if let Some(old_child) = old {
            old_child.unparent();
        }
        if let Some(child) = child {
            let widget: gtk4::Widget = child.clone().upcast();
            widget.set_parent(self);
            if let Some(scrolled) = widget.downcast_ref::<gtk4::ScrolledWindow>() {
                let hadj = scrolled.hadjustment();
                if hadj.value().abs() > 0.01 {
                    hadj.set_value(0.0);
                }
                let weak_hadj = hadj.downgrade();
                let handler_id = hadj.connect_value_changed(move |adj| {
                    if adj.value().abs() > 0.01 {
                        adj.set_value(0.0);
                    }
                });
                *imp.hadj_guard.borrow_mut() = Some((weak_hadj, handler_id));
            }
            *imp.child.borrow_mut() = Some(widget);
        }
    }

    pub fn set_edit_view(&self, view: Option<&gtk4::TextView>) {
        let imp = self.imp();
        for (weak_view, handler_id) in imp.margin_guards.borrow_mut().drain(..) {
            if let Some(old_view) = weak_view.upgrade() {
                old_view.disconnect(handler_id);
            }
        }
        *imp.edit_view.borrow_mut() = view.map(glib::object::ObjectExt::downgrade);
        if let Some(view) = view {
            let mut guards = imp.margin_guards.borrow_mut();
            let weak_host_l = self.downgrade();
            let id_l = view.connect_left_margin_notify(move |v| {
                let Some(host) = weak_host_l.upgrade() else {
                    return;
                };
                let w = host.width();
                let real_w = if w > 0 {
                    w
                } else {
                    host.imp().last_width.get()
                };
                if real_w > 0 && v.left_margin() != expected_edit_side_offset(real_w) {
                    host.imp().schedule_margin_sync();
                }
            });
            guards.push((view.downgrade(), id_l));

            let weak_host_r = self.downgrade();
            let id_r = view.connect_right_margin_notify(move |v| {
                let Some(host) = weak_host_r.upgrade() else {
                    return;
                };
                let w = host.width();
                let real_w = if w > 0 {
                    w
                } else {
                    host.imp().last_width.get()
                };
                if real_w > 0 && v.right_margin() != expected_edit_side_offset(real_w) {
                    host.imp().schedule_margin_sync();
                }
            });
            guards.push((view.downgrade(), id_r));
        }
    }

    pub fn sync_margins_for_width(&self, hint_width: i32) {
        let real_w = {
            let w = self.width();
            if w > 0 {
                w
            } else {
                self.imp().last_width.get()
            }
        };
        let effective_w = if real_w > 0 { real_w } else { hint_width };
        if effective_w <= 0 {
            return;
        }
        let side_offset = expected_edit_side_offset(effective_w);
        let Some(view) = self
            .imp()
            .edit_view
            .borrow()
            .as_ref()
            .and_then(glib::WeakRef::upgrade)
        else {
            return;
        };
        let mut changed = false;
        if view.left_margin() != side_offset {
            view.set_left_margin(side_offset);
            changed = true;
        }
        if view.right_margin() != side_offset {
            view.set_right_margin(side_offset);
            changed = true;
        }
        if let Some(scrolled) = self
            .imp()
            .child
            .borrow()
            .as_ref()
            .and_then(|c| c.downcast_ref::<gtk4::ScrolledWindow>())
        {
            let hadj = scrolled.hadjustment();
            if hadj.value().abs() > 0.01 {
                hadj.set_value(0.0);
            }
        }
        if changed || view.measure(gtk4::Orientation::Horizontal, -1).0 > effective_w {
            view.queue_resize();
            if let Some(child) = self.imp().child.borrow().as_ref() {
                child.queue_resize();
            }
            self.queue_resize();
        }
    }

    pub fn clear_timers(&self) {
        let imp = self.imp();
        if let Some(src) = imp.idle_source.borrow_mut().take() {
            src.remove();
        }
        for (weak_view, handler_id) in imp.margin_guards.borrow_mut().drain(..) {
            if let Some(view) = weak_view.upgrade() {
                view.disconnect(handler_id);
            }
        }
        if let Some((weak_adj, handler_id)) = imp.hadj_guard.borrow_mut().take()
            && let Some(adj) = weak_adj.upgrade()
        {
            adj.disconnect(handler_id);
        }
        *imp.edit_view.borrow_mut() = None;
        *imp.on_viewport_allocated.borrow_mut() = None;
    }
}

pub fn should_forward_vertical_scroll(dx: f64, dy: f64, state: gtk4::gdk::ModifierType) -> bool {
    if state.contains(gtk4::gdk::ModifierType::SHIFT_MASK) {
        return false;
    }
    dy.abs() > 0.0 && dy.abs() >= dx.abs()
}

/// 从给定控件的父链向上查找最近启用垂直滚动的祖先 `ScrolledWindow`，
/// 按事件单位换算步长并推进其垂直滚动条，统一捕获与冒泡阶段的透传口径。
pub fn forward_vertical_scroll_to_ancestor(
    widget: &impl IsA<gtk4::Widget>,
    controller: &gtk4::EventControllerScroll,
    dx: f64,
    dy: f64,
) -> glib::Propagation {
    if !should_forward_vertical_scroll(dx, dy, controller.current_event_state()) {
        return glib::Propagation::Proceed;
    }
    let mut cursor = widget.parent();
    while let Some(ancestor) = cursor {
        if let Some(outer) = ancestor.downcast_ref::<gtk4::ScrolledWindow>()
            && outer.vscrollbar_policy() != gtk4::PolicyType::Never
        {
            let adj = outer.vadjustment();
            let upper_bound = (adj.upper() - adj.page_size()).max(adj.lower());
            let delta_px = match controller.unit() {
                gtk4::gdk::ScrollUnit::Wheel => {
                    dy * (f64::from(outer.height().max(240)) * 0.15).max(40.0)
                }
                _ => dy,
            };
            let next = (adj.value() + delta_px).clamp(adj.lower(), upper_bound);
            if (next - adj.value()).abs() > 0.01 {
                adj.set_value(next);
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }
        cursor = ancestor.parent();
    }
    glib::Propagation::Proceed
}

pub fn install_vertical_scroll_passthrough(horizontal_scroll: &gtk4::ScrolledWindow) {
    let ctrl = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
    ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak_self = horizontal_scroll.downgrade();
    ctrl.connect_scroll(move |controller, dx, dy| {
        let Some(scroller) = weak_self.upgrade() else {
            return glib::Propagation::Proceed;
        };
        forward_vertical_scroll_to_ancestor(&scroller, controller, dx, dy)
    });
    horizontal_scroll.add_controller(ctrl);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_column_width_clamps_to_920_and_supports_unclamped_mmd() {
        assert_eq!(
            effective_reading_column_width(1440, Some(READING_COLUMN_MAX_WIDTH)),
            (920, 260)
        );
        assert_eq!(
            effective_reading_column_width(1000, Some(READING_COLUMN_MAX_WIDTH)),
            (912, 44)
        );
        assert_eq!(
            effective_reading_column_width(700, Some(READING_COLUMN_MAX_WIDTH)),
            (652, 24)
        );
        assert_eq!(effective_reading_column_width(1440, None), (1352, 44));
    }

    #[test]
    fn viewport_measure_caps_min_width_and_tracks_allocations() {
        crate::platform::style::run_on_gtk_test_thread(
            "viewport_measure_caps_min_width_and_tracks_allocations",
            || {
                let vp = HortusReadingViewport::new();
                assert_eq!(vp.max_content_width(), Some(READING_COLUMN_MAX_WIDTH));
                let wide_child = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                wide_child.set_size_request(900, 120);
                vp.set_child(Some(&wide_child));

                let (min_w, nat_w, _, _) = vp.measure(gtk4::Orientation::Horizontal, -1);
                assert!(min_w <= 240, "viewport min_w={min_w} exceeded 240");
                assert!(nat_w >= min_w);

                // 1440px 宽屏普通笔记：居中截断至 920px，左右各留 260px
                let _ = vp.measure(gtk4::Orientation::Vertical, 1440);
                vp.allocate(1440, 800, -1, None);
                assert_eq!(vp.last_allocated_width(), READING_COLUMN_MAX_WIDTH);
                assert_eq!(wide_child.width(), READING_COLUMN_MAX_WIDTH);
                let offset_clamped = wide_child
                    .compute_point(&vp, &gtk4::graphene::Point::new(0.0, 0.0))
                    .map(|pt| pt.x());
                assert_eq!(offset_clamped, Some(260.0));
                assert_eq!(vp.resize_alloc_count(), 1);

                // 独立 .mmd 模式（None）：铺满可用宽度（1440 - 88 = 1352）
                vp.set_max_content_width(None);
                assert_eq!(vp.max_content_width(), None);
                let _ = vp.measure(gtk4::Orientation::Horizontal, -1);
                let _ = vp.measure(gtk4::Orientation::Vertical, 1440);
                vp.allocate(1440, 800, -1, None);
                assert_eq!(vp.last_allocated_width(), 1440 - H_PADDING_WIDE * 2);
                assert_eq!(wide_child.width(), 1440 - H_PADDING_WIDE * 2);
                let offset_mmd = wide_child
                    .compute_point(&vp, &gtk4::graphene::Point::new(0.0, 0.0))
                    .map(|pt| pt.x());
                assert_eq!(offset_mmd, Some(H_PADDING_WIDE as f32));
                assert_eq!(vp.resize_alloc_count(), 2);

                // 切回 920px 限制并缩窄到 700px 窄屏（24px 留白）
                wide_child.set_size_request(240, 120);
                vp.set_max_content_width(Some(READING_COLUMN_MAX_WIDTH));
                vp.set_settled_width(920);
                let _ = vp.measure(gtk4::Orientation::Horizontal, -1);
                let _ = vp.measure(gtk4::Orientation::Vertical, 700);
                vp.allocate(700, 800, -1, None);
                assert_eq!(vp.last_allocated_width(), 700 - H_PADDING_NARROW * 2);
                assert_eq!(wide_child.width(), 700 - H_PADDING_NARROW * 2);
                let offset_narrow = wide_child
                    .compute_point(&vp, &gtk4::graphene::Point::new(0.0, 0.0))
                    .map(|pt| pt.x());
                assert_eq!(offset_narrow, Some(H_PADDING_NARROW as f32));
                assert_eq!(vp.resize_alloc_count(), 3);

                vp.clear_timers();
                vp.set_child(None::<&gtk4::Widget>);
            },
        );
    }

    #[test]
    fn edit_host_syncs_margins_and_preserves_zero_cycle() {
        crate::platform::style::run_on_gtk_test_thread(
            "edit_host_syncs_margins_and_preserves_zero_cycle",
            || {
                let host = HortusEditHost::new();
                let edit_view = gtk4::TextView::new();
                let scrolled = gtk4::ScrolledWindow::builder()
                    .hscrollbar_policy(gtk4::PolicyType::External)
                    .vscrollbar_policy(gtk4::PolicyType::Automatic)
                    .child(&edit_view)
                    .build();
                host.set_child(Some(&scrolled));
                host.set_edit_view(Some(&edit_view));

                let _ = host.measure(gtk4::Orientation::Horizontal, -1);
                let _ = host.measure(gtk4::Orientation::Vertical, 1440);
                host.allocate(1440, 800, -1, None);
                let ctx = glib::MainContext::default();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                assert_eq!(edit_view.left_margin(), 260);
                assert_eq!(edit_view.right_margin(), 260);
                assert_eq!(
                    scrolled.width() - edit_view.left_margin() - edit_view.right_margin(),
                    READING_COLUMN_MAX_WIDTH
                );

                let _ = host.measure(gtk4::Orientation::Horizontal, -1);
                let _ = host.measure(gtk4::Orientation::Vertical, 700);
                host.allocate(700, 800, -1, None);
                while ctx.pending() {
                    ctx.iteration(false);
                }
                assert_eq!(edit_view.left_margin(), H_PADDING_NARROW);
                assert_eq!(edit_view.right_margin(), H_PADDING_NARROW);
                assert_eq!(
                    scrolled.width() - edit_view.left_margin() - edit_view.right_margin(),
                    700 - H_PADDING_NARROW * 2
                );

                // 极窄平铺窗口：钳制 side_offset <= ((width - 120).max(0)) / 2，保证正文列宽 >= 120
                let _ = host.measure(gtk4::Orientation::Horizontal, -1);
                let _ = host.measure(gtk4::Orientation::Vertical, 140);
                host.allocate(140, 800, -1, None);
                while ctx.pending() {
                    ctx.iteration(false);
                }
                assert!(edit_view.left_margin() <= (140 - 120) / 2);
                assert_eq!(edit_view.left_margin(), edit_view.right_margin());
                assert!(
                    scrolled.width() - edit_view.left_margin() - edit_view.right_margin() >= 120
                );

                let weak_host = host.downgrade();
                let weak_view = edit_view.downgrade();
                host.clear_timers();
                host.set_child(None::<&gtk4::Widget>);
                scrolled.set_child(None::<&gtk4::Widget>);
                drop(edit_view);
                drop(scrolled);
                drop(host);
                assert!(weak_host.upgrade().is_none(), "HortusEditHost cycle leaked");
                assert!(weak_view.upgrade().is_none(), "TextView cycle leaked");
            },
        );
    }

    #[test]
    fn edit_host_rejects_stale_width_and_keeps_hadj_zero_across_resizes_and_long_line() {
        crate::platform::style::run_on_gtk_test_thread(
            "edit_host_rejects_stale_width_and_keeps_hadj_zero_across_resizes_and_long_line",
            || {
                let ctx = glib::MainContext::default();
                let flush = || {
                    for _ in 0..8 {
                        while ctx.pending() {
                            ctx.iteration(false);
                        }
                    }
                };

                let host = HortusEditHost::new();
                let edit_view = gtk4::TextView::builder()
                    .wrap_mode(gtk4::WrapMode::WordChar)
                    .editable(true)
                    .hexpand(true)
                    .vexpand(true)
                    .build();
                let long_line = format!(
                    "# Heading\n\nIntro paragraph.\n\n{}\n\nTail line.\n",
                    "X".repeat(2000)
                );
                edit_view.buffer().set_text(&long_line);
                let scrolled = gtk4::ScrolledWindow::builder()
                    .hscrollbar_policy(gtk4::PolicyType::External)
                    .vscrollbar_policy(gtk4::PolicyType::Automatic)
                    .hexpand(true)
                    .vexpand(true)
                    .child(&edit_view)
                    .build();
                host.set_child(Some(&scrolled));
                host.set_edit_view(Some(&edit_view));

                let win = gtk4::Window::builder()
                    .default_width(1440)
                    .default_height(600)
                    .child(&host)
                    .build();
                gtk4::prelude::WidgetExt::realize(&win);

                // 模拟宽屏阅读 -> 快速切编辑 -> 窄窗分配 (1440 -> 640 -> 360 -> 1440)
                for &target_w in &[1440, 640, 360, 1440] {
                    let (min_w, _, _, _) = host.measure(gtk4::Orientation::Horizontal, -1);
                    let _ = host.measure(gtk4::Orientation::Vertical, target_w);
                    assert!(
                        min_w <= target_w,
                        "HortusEditHost min_w={min_w} exceeded target_w={target_w}"
                    );
                    host.allocate(target_w, 600, -1, None);
                    flush();

                    // 模拟来自旧阅读视口的过期宽度覆写：已有实宽时必须被拒绝
                    host.sync_margins_for_width(1440);
                    flush();

                    let expected = expected_edit_side_offset(target_w);
                    assert_eq!(edit_view.left_margin(), expected, "w={target_w}");
                    assert_eq!(edit_view.right_margin(), expected, "w={target_w}");
                    assert!(
                        target_w - edit_view.left_margin() - edit_view.right_margin()
                            <= READING_COLUMN_MAX_WIDTH
                    );

                    // 模拟恶意残留 460px 边距后以相同宽度重新 allocate：不得因等宽而跳过校正
                    if target_w == 640 {
                        edit_view.set_left_margin(460);
                        edit_view.set_right_margin(460);
                        let _ = host.measure(gtk4::Orientation::Horizontal, -1);
                        let _ = host.measure(gtk4::Orientation::Vertical, 640);
                        host.allocate(640, 600, -1, None);
                        flush();
                        assert_eq!(edit_view.left_margin(), expected);
                        assert_eq!(edit_view.right_margin(), expected);
                    }

                    let hadj = scrolled.hadjustment();
                    assert_eq!(hadj.value(), 0.0, "hadj value drifted at w={target_w}");
                    if hadj.page_size() > 0.0 {
                        assert!(
                            hadj.upper() <= hadj.page_size() + 1.0,
                            "hadj upper {} > page_size {} at w={target_w}",
                            hadj.upper(),
                            hadj.page_size()
                        );
                    }

                    let start = edit_view.buffer().start_iter();
                    edit_view.buffer().place_cursor(&start);
                    let visible = edit_view.visible_rect();
                    let loc = edit_view.iter_location(&start);
                    if visible.width() > 0 && visible.height() > 0 {
                        assert!(
                            loc.x() >= visible.x() && loc.x() < visible.x() + visible.width(),
                            "cursor x={} outside visible [{}, {}) at w={target_w}",
                            loc.x(),
                            visible.x(),
                            visible.x() + visible.width()
                        );
                    }
                }

                let weak_host = host.downgrade();
                let weak_scrolled = scrolled.downgrade();
                let weak_view = edit_view.downgrade();
                win.set_child(None::<&gtk4::Widget>);
                win.destroy();
                host.clear_timers();
                host.set_child(None::<&gtk4::Widget>);
                scrolled.set_child(None::<&gtk4::Widget>);
                drop(edit_view);
                drop(scrolled);
                drop(host);
                flush();
                assert!(weak_host.upgrade().is_none(), "HortusEditHost cycle leaked");
                assert!(
                    weak_scrolled.upgrade().is_none(),
                    "ScrolledWindow cycle leaked"
                );
                assert!(weak_view.upgrade().is_none(), "TextView cycle leaked");
            },
        );
    }

    #[test]
    fn vertical_scroll_passthrough_predicate_respects_shift_and_dominant_axis() {
        use gtk4::gdk;
        assert!(should_forward_vertical_scroll(
            0.0,
            1.0,
            gdk::ModifierType::empty()
        ));
        assert!(!should_forward_vertical_scroll(
            0.0,
            1.0,
            gdk::ModifierType::SHIFT_MASK
        ));
        assert!(!should_forward_vertical_scroll(
            12.0,
            2.0,
            gdk::ModifierType::empty()
        ));
        assert!(should_forward_vertical_scroll(
            1.5,
            6.0,
            gdk::ModifierType::empty()
        ));
    }
}
