// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态块级卡片的精确锁宽容器 `LiveBlockSlot` 及其垂直滚轮透传。

use super::MIN_COLUMN_WIDTH_PX;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// 精确锁定覆盖控件宽度的轻量容器：
/// 避免 `GtkTextView::add_overlay` 按子控件自然宽分配导致窄块不居中或宽表越出右边界。
mod slot_imp {
    use super::*;

    pub struct LiveBlockSlot {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub limited_content: RefCell<Option<gtk4::Widget>>,
        pub target_width: Cell<i32>,
        pub max_viewport_width: Cell<i32>,
        pub max_viewport_height: Cell<i32>,
        pub measured_full_height: Cell<i32>,
        pub notified_full_height: Cell<i32>,
        pub child_y_offset: Cell<i32>,
        pub on_height_changed: RefCell<Option<Rc<dyn Fn()>>>,
    }

    impl Default for LiveBlockSlot {
        fn default() -> Self {
            Self {
                child: RefCell::new(None),
                limited_content: RefCell::new(None),
                target_width: Cell::new(640),
                max_viewport_width: Cell::new(0),
                max_viewport_height: Cell::new(0),
                measured_full_height: Cell::new(24),
                notified_full_height: Cell::new(24),
                child_y_offset: Cell::new(0),
                on_height_changed: RefCell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LiveBlockSlot {
        const NAME: &'static str = "HortusLiveBlockSlot";
        type Type = super::LiveBlockSlot;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for LiveBlockSlot {
        fn dispose(&self) {
            *self.on_height_changed.borrow_mut() = None;
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for LiveBlockSlot {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.child.borrow().clone() else {
                return (0, 0, -1, -1);
            };
            let max_vw = self.max_viewport_width.get();
            let raw_w = self.target_width.get().max(MIN_COLUMN_WIDTH_PX);
            let w = if max_vw > 0 {
                raw_w.min(max_vw).max(1)
            } else {
                raw_w
            };
            match orientation {
                gtk4::Orientation::Horizontal => (w, w, -1, -1),
                _ => {
                    let (min_h, nat_h, _, _) = child.measure(gtk4::Orientation::Vertical, w);
                    let full_h = nat_h.max(min_h).max(20);
                    self.measured_full_height.set(full_h);
                    let max_vh = self.max_viewport_height.get();
                    let clamped_nat = if max_vh > 0 {
                        full_h.min(max_vh).max(1)
                    } else {
                        full_h
                    };
                    // GtkTextViewChild 按 overlay 子控件的 minimum_size 分配实际高度：
                    // 视口高度已知（max_vh > 0）时返回精确 clamped_nat 避免块级卡片被截断；
                    // 首帧尚未拿到视口高度（max_vh == 0）时暂以 20px 保底，待首帧 idle 同步 max_vh 后立即展开。
                    let clamped_min = if max_vh > 0 {
                        clamped_nat
                    } else {
                        clamped_nat.clamp(1, 20)
                    };
                    (clamped_min, clamped_nat, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().clone() {
                let _ = child.measure(gtk4::Orientation::Horizontal, -1);
                let (min_h, nat_h, _, _) = child.measure(gtk4::Orientation::Vertical, width);
                let full_h = nat_h.max(min_h).max(height);
                self.measured_full_height.set(full_h);
                let prev_h = self.notified_full_height.replace(full_h);
                if prev_h != full_h
                    && let Some(cb) = self.on_height_changed.borrow().clone()
                {
                    cb();
                }
                let y_off = if full_h > height {
                    self.child_y_offset.get().clamp(-(full_h - height), 0)
                } else {
                    0
                };
                let transform = (y_off != 0).then(|| {
                    gtk4::gsk::Transform::new()
                        .translate(&gtk4::graphene::Point::new(0.0, y_off as f32))
                });
                child.allocate(width, full_h, baseline, transform);
            }
        }
    }
}

glib::wrapper! {
    pub struct LiveBlockSlot(ObjectSubclass<slot_imp::LiveBlockSlot>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl LiveBlockSlot {
    pub fn new(target_width: i32, child: &impl IsA<gtk4::Widget>) -> Self {
        let obj: Self = glib::Object::new();
        obj.set_overflow(gtk4::Overflow::Hidden);
        obj.imp()
            .target_width
            .set(target_width.max(MIN_COLUMN_WIDTH_PX));
        let w: gtk4::Widget = child.clone().upcast();
        w.set_parent(&obj);
        *obj.imp().child.borrow_mut() = Some(w);
        install_slot_pointer_barrier(&obj);
        install_slot_scroll_passthrough(&obj);
        obj
    }

    /// 卸下当前子控件并隐藏壳体（用于复用 `GtkTextViewChild` 内已挂载槽位，严禁销毁共享覆盖祖先）。
    pub fn clear_child(&self) {
        let imp = self.imp();
        self.remove_height_limit();
        *imp.on_height_changed.borrow_mut() = None;
        if let Some(old) = imp.child.borrow_mut().take() {
            old.unparent();
        }
        imp.child_y_offset.set(0);
        imp.measured_full_height.set(0);
        imp.notified_full_height.set(0);
        self.set_visible(false);
    }

    /// 复用已挂载的空槽位承载新块子控件。
    pub fn replace_child(&self, target_width: i32, child: &impl IsA<gtk4::Widget>) {
        self.remove_height_limit();
        let imp = self.imp();
        if let Some(old) = imp.child.borrow_mut().take() {
            old.unparent();
        }
        imp.target_width.set(target_width.max(MIN_COLUMN_WIDTH_PX));
        imp.child_y_offset.set(0);
        let w: gtk4::Widget = child.clone().upcast();
        w.set_parent(self);
        *imp.child.borrow_mut() = Some(w);
        self.queue_resize();
    }

    pub fn set_target_width(&self, width: i32) -> bool {
        let clamped = width.max(MIN_COLUMN_WIDTH_PX);
        if self.imp().target_width.get() != clamped {
            self.imp().target_width.set(clamped);
            #[cfg(test)]
            crate::platform::viewport::note_slot_queue_resize();
            self.queue_resize();
            true
        } else {
            false
        }
    }

    /// 同步视口上限与目标列宽；任意值变化时主动失效 GTK 尺寸缓存，确保 `GtkTextViewChild` 立即重测不告警。
    pub fn set_viewport_bounds(&self, col_w: i32, max_vw: i32, max_vh: i32) -> bool {
        let imp = self.imp();
        let next_w = col_w.max(1);
        let next_vw = max_vw.max(0);
        let next_vh = max_vh.max(0);
        if imp.target_width.get() != next_w
            || imp.max_viewport_width.get() != next_vw
            || imp.max_viewport_height.get() != next_vh
        {
            imp.target_width.set(next_w);
            imp.max_viewport_width.set(next_vw);
            imp.max_viewport_height.set(next_vh);
            #[cfg(test)]
            crate::platform::viewport::note_slot_queue_resize();
            self.queue_resize();
            true
        } else {
            false
        }
    }

    pub fn set_child_y_offset(&self, offset: i32) {
        let clamped = offset.min(0);
        if self.imp().child_y_offset.get() != clamped {
            self.imp().child_y_offset.set(clamped);
            self.queue_allocate();
        }
    }

    pub fn set_on_height_changed(&self, cb: Option<Rc<dyn Fn()>>) {
        *self.imp().on_height_changed.borrow_mut() = cb;
    }

    /// An exceptional card uses its own vertical adjustment when a single
    /// paragraph pad cannot reserve enough room for its natural height.
    pub(crate) fn fit_oversize_content(&self, width: i32, viewport_height: i32) {
        let imp = self.imp();
        let original = imp
            .limited_content
            .borrow()
            .clone()
            .or_else(|| imp.child.borrow().clone());
        let Some(original) = original else { return };
        let (min, natural, _, _) = original.measure(gtk4::Orientation::Vertical, width);
        let pad_limit =
            super::MAX_BLOCK_PAD_PX - 2 * crate::platform::typography::BLOCK_CARD_SPACING_PX;
        if min.max(natural) <= pad_limit {
            self.remove_height_limit();
            return;
        }
        let height = if viewport_height > 0 {
            viewport_height.min(pad_limit)
        } else {
            pad_limit
        };
        if imp.limited_content.borrow().is_some() {
            if let Some(scroll) = imp
                .child
                .borrow()
                .as_ref()
                .and_then(|widget| widget.downcast_ref::<gtk4::ScrolledWindow>())
                && scroll.min_content_height() != height
            {
                scroll.set_min_content_height(height);
            }
            return;
        }
        original.unparent();
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .min_content_height(height)
            .child(&original)
            .build();
        if let Some(vp) = scroll
            .child()
            .and_then(|c| c.downcast::<gtk4::Viewport>().ok())
        {
            vp.set_scroll_to_focus(false);
        }
        scroll.set_parent(self);
        *imp.child.borrow_mut() = Some(scroll.upcast());
        *imp.limited_content.borrow_mut() = Some(original);
    }

    fn remove_height_limit(&self) {
        let imp = self.imp();
        let Some(original) = imp.limited_content.borrow_mut().take() else {
            return;
        };
        if let Some(scroll) = imp
            .child
            .borrow_mut()
            .take()
            .and_downcast::<gtk4::ScrolledWindow>()
        {
            if let Some(viewport) = scroll.child().and_downcast::<gtk4::Viewport>() {
                viewport.set_child(gtk4::Widget::NONE);
            }
            scroll.unparent();
        }
        original.set_parent(self);
        *imp.child.borrow_mut() = Some(original);
    }

    pub fn measure_full_height(&self, col_w: i32) -> i32 {
        let w = col_w.max(MIN_COLUMN_WIDTH_PX);
        let Some(child) = self.imp().child.borrow().clone() else {
            return 20;
        };
        let (min_h, nat_h, _, _) = child.measure(gtk4::Orientation::Vertical, w);
        let full_h = nat_h.max(min_h).max(20);
        self.imp().measured_full_height.set(full_h);
        full_h
    }
}

/// 在 `LiveBlockSlot` 冒泡阶段截断指针/触摸事件，防止代码块、表格、Mermaid 与嵌入卡片内的点击、
/// 双击、拖选或边框点击冒泡至外层 `edit_view` 内置 `GtkGestureDrag` 抢焦或展开原始源码；
/// 显式放行 `Scroll` 与键盘事件，保证滚轮透传、卡片内横向滚动、双击选词与拖选均原生可用。
fn install_slot_pointer_barrier(slot: &LiveBlockSlot) {
    let legacy = gtk4::EventControllerLegacy::new();
    legacy.set_propagation_phase(gtk4::PropagationPhase::Bubble);
    legacy.connect_event(|_, event| match event.event_type() {
        gdk::EventType::ButtonPress
        | gdk::EventType::ButtonRelease
        | gdk::EventType::MotionNotify
        | gdk::EventType::TouchBegin
        | gdk::EventType::TouchUpdate
        | gdk::EventType::TouchEnd => glib::Propagation::Stop,
        _ => glib::Propagation::Proceed,
    });
    slot.add_controller(legacy);
}

/// 兜底将无内层滚动容器的块卡片（图片、错误降级卡片等）上的垂直滚轮平滑透传给外层 `edit_scrolled`。
fn install_slot_scroll_passthrough(slot: &LiveBlockSlot) {
    let ctrl = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
    ctrl.set_propagation_phase(gtk4::PropagationPhase::Bubble);
    let weak_slot = slot.downgrade();
    ctrl.connect_scroll(move |controller, dx, dy| {
        let Some(slot) = weak_slot.upgrade() else {
            return glib::Propagation::Proceed;
        };
        crate::platform::viewport::forward_vertical_scroll_to_ancestor(&slot, controller, dx, dy)
    });
    slot.add_controller(ctrl);
}
