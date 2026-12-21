// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑区重排期间，用随文本移动的标记保持字形在视口中的位置。

use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Anchor {
    buffer: glib::WeakRef<gtk4::TextBuffer>,
    mark: gtk4::TextMark,
    screen_y: f64,
    initial_doc_y: f64,
    has_reflowed: bool,
    frames: u8,
}

impl Drop for Anchor {
    fn drop(&mut self) {
        if let Some(buffer) = self.buffer.upgrade()
            && !self.mark.is_deleted()
        {
            buffer.delete_mark(&self.mark);
        }
    }
}

#[derive(Default)]
pub(crate) struct EditViewportAnchor {
    view: glib::WeakRef<gtk4::TextView>,
    active: RefCell<Option<Anchor>>,
    ticking: Cell<bool>,
    applying_scroll: Cell<bool>,
    apply_queued: Cell<bool>,
    input_controller: RefCell<Option<gtk4::EventControllerLegacy>>,
    mode_switch_active: RefCell<Option<Box<dyn Fn() -> bool>>>,
}

impl EditViewportAnchor {
    pub(crate) fn bind(self: &Rc<Self>, view: &gtk4::TextView, scrolled: &gtk4::ScrolledWindow) {
        self.unbind();
        self.view.set(Some(view));
        let controller = gtk4::EventControllerLegacy::new();
        controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        controller.connect_event(move |_, event| {
            let navigation_key = event.downcast_ref::<gdk::KeyEvent>().is_some_and(|event| {
                event.event_type() == gdk::EventType::KeyPress
                    && matches!(
                        event.keyval(),
                        gdk::Key::Up
                            | gdk::Key::Down
                            | gdk::Key::Page_Up
                            | gdk::Key::Page_Down
                            | gdk::Key::Home
                            | gdk::Key::End
                            | gdk::Key::Left
                            | gdk::Key::Right
                            | gdk::Key::Escape
                    )
            });
            if let Some(anchor) = weak.upgrade()
                && (navigation_key
                    || matches!(
                        event.event_type(),
                        gdk::EventType::ButtonPress
                            | gdk::EventType::TouchBegin
                            | gdk::EventType::Scroll
                    ))
            {
                anchor.cancel();
            }
            glib::Propagation::Proceed
        });
        scrolled.add_controller(controller.clone());
        *self.input_controller.borrow_mut() = Some(controller);
    }

    pub(crate) fn unbind(&self) {
        self.cancel();
        self.view.set(None);
        if let Some(controller) = self.input_controller.borrow_mut().take()
            && let Some(widget) = controller.widget()
        {
            widget.remove_controller(&controller);
        }
    }

    pub(crate) fn settle_soon(self: &Rc<Self>) {
        if self.blocked() || self.active.borrow().is_none() || self.apply_queued.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(anchor) = weak.upgrade() {
                anchor.apply_queued.set(false);
                anchor.apply();
            }
        });
    }

    pub(crate) fn set_mode_switch_check(&self, check: impl Fn() -> bool + 'static) {
        *self.mode_switch_active.borrow_mut() = Some(Box::new(check));
    }

    pub(crate) fn cancel(&self) {
        self.active.borrow_mut().take();
    }

    fn blocked(&self) -> bool {
        self.applying_scroll.get()
            || self
                .mode_switch_active
                .borrow()
                .as_ref()
                .is_some_and(|active| active())
    }

    pub(crate) fn preserve(
        self: &Rc<Self>,
        preferred: Option<&gtk4::TextIter>,
        occupied: &[(usize, usize)],
    ) {
        if self.blocked() {
            return;
        }
        if let Some(anchor) = self.active.borrow_mut().as_mut() {
            anchor.frames = anchor.frames.max(3);
            return;
        }
        let Some(view) = self.view.upgrade().filter(|view| view.is_mapped()) else {
            return;
        };
        let visible = view.visible_rect();
        let in_block = |iter: &gtk4::TextIter| {
            let line = iter.line() as usize;
            occupied
                .iter()
                .find(|&&(first, last)| (first..=last).contains(&line))
        };
        let on_screen = |iter: &gtk4::TextIter| {
            let glyph = view.iter_location(iter);
            glyph.y() + glyph.height() > visible.y() && glyph.y() < visible.y() + visible.height()
        };
        let buffer = view.buffer();
        let caret = buffer.iter_at_mark(&buffer.get_insert());
        let iter = preferred
            .copied()
            .filter(|iter| in_block(iter).is_none() && on_screen(iter))
            .or_else(|| (in_block(&caret).is_none() && on_screen(&caret)).then_some(caret))
            .or_else(|| {
                let (mut first, _) = view.line_at_y(visible.y());
                while let Some(&(_, last)) = in_block(&first) {
                    first = buffer.iter_at_line(i32::try_from(last + 1).ok()?)?;
                }
                on_screen(&first).then_some(first)
            });
        if let Some(iter) = iter {
            self.preserve_iter(&view, &iter);
        }
    }

    pub(crate) fn preserve_iter(self: &Rc<Self>, view: &gtk4::TextView, iter: &gtk4::TextIter) {
        if self.blocked() || self.active.borrow().is_some() || !view.is_mapped() {
            return;
        }
        let Some(adj) = view.vadjustment() else {
            return;
        };
        self.arm(view, iter, &adj, false);
    }

    pub(crate) fn preserve_block_top(
        self: &Rc<Self>,
        view: &gtk4::TextView,
        iter: &gtk4::TextIter,
    ) {
        if self.blocked() || !view.is_mapped() {
            return;
        }
        if let Some(anchor) = self.active.borrow_mut().as_mut() {
            anchor.frames = anchor.frames.max(8);
            return;
        }
        if let Some(adj) = view.vadjustment() {
            self.arm(view, iter, &adj, true);
        }
    }

    fn arm(
        self: &Rc<Self>,
        view: &gtk4::TextView,
        iter: &gtk4::TextIter,
        adj: &gtk4::Adjustment,
        block_top: bool,
    ) {
        let buffer = view.buffer();
        let screen_y = glyph_doc_y(view, iter) - adj.value();
        if !block_top && !(0.0..adj.page_size()).contains(&screen_y) {
            return;
        }
        let mark = buffer.create_mark(None, iter, false);
        *self.active.borrow_mut() = Some(Anchor {
            buffer: buffer.downgrade(),
            mark,
            screen_y,
            initial_doc_y: screen_y + adj.value(),
            has_reflowed: block_top,
            frames: if block_top { 8 } else { 3 },
        });
        if self.ticking.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        view.add_tick_callback(move |view, _| {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            this.apply();
            let finished = {
                let mut active = this.active.borrow_mut();
                active.as_mut().is_none_or(|anchor| {
                    anchor.frames -= 1;
                    anchor.frames == 0
                })
            };
            if finished || !view.is_mapped() {
                this.cancel();
                this.ticking.set(false);
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    pub(crate) fn apply(&self) {
        if self.blocked() {
            return;
        }
        let Some(view) = self.view.upgrade().filter(|view| view.is_mapped()) else {
            return;
        };
        let Some(adj) = view.vadjustment() else {
            return;
        };
        let Some((mark, screen_y, initial_doc_y, has_reflowed)) = self
            .active
            .borrow()
            .as_ref()
            .map(|a| (a.mark.clone(), a.screen_y, a.initial_doc_y, a.has_reflowed))
        else {
            return;
        };
        if mark.is_deleted() {
            return;
        }
        let buffer = view.buffer();
        let doc_y = glyph_doc_y(&view, &buffer.iter_at_mark(&mark));
        if !has_reflowed {
            if (doc_y - initial_doc_y).abs() <= 0.5 {
                return;
            }
            if let Some(anchor) = self.active.borrow_mut().as_mut() {
                anchor.has_reflowed = true;
            }
        }
        let min = adj.lower();
        let max = (adj.upper() - adj.page_size()).max(min);
        let target = (doc_y - screen_y).clamp(min, max);
        if (target - adj.value()).abs() > 0.5 {
            self.applying_scroll.set(true);
            adj.set_value(target);
            self.applying_scroll.set(false);
        }
    }
}

fn glyph_doc_y(view: &gtk4::TextView, iter: &gtk4::TextIter) -> f64 {
    f64::from(view.iter_location(iter).y() + view.top_margin())
}
