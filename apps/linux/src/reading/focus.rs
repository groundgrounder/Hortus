// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Mermaid 图表专注查看模式：Weak 解环（C-07 修复）与后台持久化（`gio::spawn_blocking`）。

use crate::render::diagram::{
    DiagramExportKind, DiagramExportMeta, DiagramHighlight, build_export_popover, draw_scene,
    hit_test, render_block_with_engine,
};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{
    DiagramEngine, DiagramIdentity, DiagramPrevious, SceneColor, SceneData, SceneHit, WorkspaceCore,
};
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const MIN_SCALE: f64 = 0.25;
const MAX_SCALE: f64 = 4.0;
const TOP_HOT_ZONE_PX: f64 = 64.0;
const AUTO_HIDE_DELAY_MS: u64 = 1200;

#[cfg(feature = "automation")]
#[derive(Clone, Debug, serde::Serialize)]
pub struct FocusSnapshot {
    pub note: String,
    pub ordinal: u32,
    pub scale: f64,
    pub offset_x: f64,
    pub offset_y: f64,
    pub scene_width: f64,
    pub scene_height: f64,
    pub collapsed: Vec<String>,
}

pub struct FocusRequest {
    pub vault_root: String,
    pub note_path: String,
    pub ordinal: u32,
    pub source: String,
    pub mmd: bool,
    pub collapsed: Vec<String>,
    pub scene: SceneData,
    pub core: Arc<WorkspaceCore>,
    pub engine: Arc<DiagramEngine>,
    pub persist_state: bool,
}

#[derive(Clone)]
pub struct FocusCallbacks {
    pub on_collapse_changed: Rc<dyn Fn(u32, Vec<String>, SceneData)>,
    pub on_open_link: Rc<dyn Fn(String, Option<String>)>,
    pub on_source: Option<crate::render::diagram_card::DiagramSourceCallback>,
    pub on_export: Rc<dyn Fn(DiagramExportKind, DiagramExportMeta)>,
    pub on_exit: Rc<dyn Fn()>,
}

struct FocusState {
    vault_root: String,
    note_path: String,
    ordinal: u32,
    source: String,
    mmd: bool,
    collapsed: Vec<String>,
    scene: SceneData,
    previous: Option<DiagramPrevious>,
    scale: f64,
    offset_x: f64,
    offset_y: f64,
    fit_on_resize: bool,
    drag_origin: Option<(f64, f64)>,
    hovered: Option<SceneHit>,
    core: Arc<WorkspaceCore>,
    engine: Arc<DiagramEngine>,
    persist_state: bool,
    callbacks: FocusCallbacks,
    persist_source: Option<glib::SourceId>,
    rerender_gen: u64,
    open_gen: u64,
    user_interacted: bool,
}

#[derive(Default)]
struct FocusBarState {
    shown: bool,
    pinned: bool,
    pointer_in_hot_zone: bool,
    pointer_over_bar: bool,
    export_open: bool,
    auto_hide_source: Option<glib::SourceId>,
}

struct FocusInner {
    root: gtk4::Overlay,
    drawing: gtk4::DrawingArea,
    bar_revealer: gtk4::Revealer,
    bar: gtk4::Box,
    pin_btn: gtk4::ToggleButton,
    export_popover: gtk4::Popover,
    zoom_percent_label: gtk4::Label,
    #[cfg(test)]
    zoom_reset_btn: gtk4::Button,
    bar_state: RefCell<FocusBarState>,
    open_gen_counter: Cell<u64>,
    session: RefCell<Option<FocusState>>,
}

impl Drop for FocusInner {
    fn drop(&mut self) {
        if let Some(src) = self.bar_state.borrow_mut().auto_hide_source.take() {
            src.remove();
        }
        if let Some(mut st) = self.session.borrow_mut().take()
            && let Some(src) = st.persist_source.take()
        {
            src.remove();
        }
    }
}

/// 专注模式容器控制器（嵌入主窗口顶层 Overlay，支持截图采集与快捷键）。
#[derive(Clone)]
pub struct FocusController {
    inner: Rc<FocusInner>,
}

impl Default for FocusController {
    fn default() -> Self {
        Self::new()
    }
}

impl FocusController {
    pub fn new() -> Self {
        let root = gtk4::Overlay::new();
        root.add_css_class("hortus-focus-overlay");
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_visible(false);
        root.set_can_focus(true);

        let drawing = gtk4::DrawingArea::new();
        drawing.set_hexpand(true);
        drawing.set_vexpand(true);
        drawing.set_focusable(true);
        root.set_child(Some(&drawing));

        let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        bar.add_css_class("hortus-focus-bar");
        bar.set_margin_top(10);
        bar.set_margin_start(12);
        bar.set_margin_end(12);
        bar.set_margin_bottom(12);

        let zoom_out_btn = gtk4::Button::builder()
            .icon_name("zoom-out-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::FocusZoomOutTooltip))
            .valign(gtk4::Align::Center)
            .build();
        zoom_out_btn.add_css_class("flat");
        zoom_out_btn.add_css_class("circular");

        let zoom_percent_label = gtk4::Label::new(Some("100%"));
        zoom_percent_label.add_css_class("numeric");
        zoom_percent_label.set_width_chars(5);
        zoom_percent_label.set_xalign(0.5);

        let zoom_reset_btn = gtk4::Button::builder()
            .child(&zoom_percent_label)
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::FocusActualTooltip))
            .valign(gtk4::Align::Center)
            .build();
        zoom_reset_btn.add_css_class("flat");
        zoom_reset_btn.add_css_class("hortus-focus-zoom-btn");

        let zoom_in_btn = gtk4::Button::builder()
            .icon_name("zoom-in-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::FocusZoomInTooltip))
            .valign(gtk4::Align::Center)
            .build();
        zoom_in_btn.add_css_class("flat");
        zoom_in_btn.add_css_class("circular");

        let fit_btn = gtk4::Button::with_label(crate::i18n::tr(crate::i18n::Key::FocusFitBtn));
        fit_btn.set_tooltip_text(Some(crate::i18n::tr(crate::i18n::Key::FocusFitTooltip)));
        fit_btn.set_valign(gtk4::Align::Center);
        fit_btn.add_css_class("flat");
        fit_btn.add_css_class("hortus-focus-text-btn");

        let export_divider = gtk4::Separator::new(gtk4::Orientation::Vertical);
        export_divider.add_css_class("hortus-focus-sep");
        export_divider.set_valign(gtk4::Align::Center);

        let export_btn = gtk4::MenuButton::builder()
            .icon_name("document-save-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::DiagramExportBtnTooltip))
            .valign(gtk4::Align::Center)
            .build();
        export_btn.add_css_class("flat");
        export_btn.add_css_class("circular");

        let actions_divider = gtk4::Separator::new(gtk4::Orientation::Vertical);
        actions_divider.add_css_class("hortus-focus-sep");
        actions_divider.set_valign(gtk4::Align::Center);

        let pin_btn = gtk4::ToggleButton::builder()
            .icon_name("view-pin-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::FocusPinBarTooltip))
            .valign(gtk4::Align::Center)
            .build();
        pin_btn.add_css_class("flat");
        pin_btn.add_css_class("circular");

        let close_btn = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::FocusExitTooltip))
            .valign(gtk4::Align::Center)
            .build();
        close_btn.add_css_class("flat");
        close_btn.add_css_class("circular");

        let controls_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        controls_box.append(&zoom_out_btn);
        controls_box.append(&zoom_reset_btn);
        controls_box.append(&zoom_in_btn);
        controls_box.append(&fit_btn);
        controls_box.append(&export_divider);
        controls_box.append(&export_btn);

        let controls_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_width(true)
            .propagate_natural_height(true)
            .min_content_width(0)
            .hexpand(false)
            .child(&controls_box)
            .build();
        controls_scroll.set_has_frame(false);

        bar.append(&controls_scroll);
        bar.append(&actions_divider);
        bar.append(&pin_btn);
        bar.append(&close_btn);

        let bar_revealer = gtk4::Revealer::new();
        bar_revealer.set_transition_type(gtk4::RevealerTransitionType::Crossfade);
        bar_revealer.set_transition_duration(180);
        bar_revealer.set_halign(gtk4::Align::Center);
        bar_revealer.set_valign(gtk4::Align::Start);
        bar_revealer.set_child(Some(&bar));
        bar_revealer.set_reveal_child(false);
        bar_revealer.set_can_target(false);
        bar.set_can_target(false);

        root.add_overlay(&bar_revealer);
        root.set_measure_overlay(&bar_revealer, false);

        let inner = Rc::new_cyclic(|weak| {
            let weak_export = weak.clone();
            let export_popover = build_export_popover(move |kind| {
                if let Some(inner) = weak_export.upgrade() {
                    Self::trigger_export(&inner, kind);
                }
            });
            export_btn.set_popover(Some(&export_popover));
            FocusInner {
                root,
                drawing,
                bar_revealer,
                bar,
                pin_btn,
                export_popover,
                zoom_percent_label,
                #[cfg(test)]
                zoom_reset_btn: zoom_reset_btn.clone(),
                bar_state: RefCell::new(FocusBarState::default()),
                open_gen_counter: Cell::new(0),
                session: RefCell::new(None),
            }
        });
        Self::bind_controllers(
            &inner,
            &zoom_in_btn,
            &zoom_out_btn,
            &fit_btn,
            &zoom_reset_btn,
            &close_btn,
        );
        Self { inner }
    }

    fn bind_controllers(
        inner: &Rc<FocusInner>,
        zoom_in_btn: &gtk4::Button,
        zoom_out_btn: &gtk4::Button,
        fit_btn: &gtk4::Button,
        actual_btn: &gtk4::Button,
        close_btn: &gtk4::Button,
    ) {
        {
            let weak = Rc::downgrade(inner);
            zoom_in_btn.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::zoom_factor_inner(&inner, 1.2);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            zoom_out_btn.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::zoom_factor_inner(&inner, 1.0 / 1.2);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            fit_btn.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::fit_to_view_inner(&inner);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            actual_btn.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::actual_size_inner(&inner);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            close_btn.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::close_inner(&inner);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.pin_btn.connect_toggled(move |btn| {
                if let Some(inner) = weak.upgrade() {
                    Self::handle_pin_toggled(&inner, btn.is_active());
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.export_popover.connect_visible_notify(move |pop| {
                if let Some(inner) = weak.upgrade() {
                    Self::handle_export_popover_visible(&inner, pop.is_visible());
                }
            });
        }
        {
            let root_motion = gtk4::EventControllerMotion::new();
            root_motion.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak_enter = Rc::downgrade(inner);
            root_motion.connect_enter(move |_, _, y| {
                if let Some(inner) = weak_enter.upgrade() {
                    Self::handle_root_pointer_motion(&inner, y);
                }
            });
            let weak_move = Rc::downgrade(inner);
            root_motion.connect_motion(move |_, _, y| {
                if let Some(inner) = weak_move.upgrade() {
                    Self::handle_root_pointer_motion(&inner, y);
                }
            });
            let weak_leave = Rc::downgrade(inner);
            root_motion.connect_leave(move |_| {
                if let Some(inner) = weak_leave.upgrade() {
                    Self::handle_root_pointer_leave(&inner);
                }
            });
            inner.root.add_controller(root_motion);
        }
        {
            let bar_motion = gtk4::EventControllerMotion::new();
            let weak_enter = Rc::downgrade(inner);
            bar_motion.connect_enter(move |_, _, _| {
                if let Some(inner) = weak_enter.upgrade() {
                    Self::handle_bar_hover_changed(&inner, true);
                }
            });
            let weak_leave = Rc::downgrade(inner);
            bar_motion.connect_leave(move |_| {
                if let Some(inner) = weak_leave.upgrade() {
                    Self::handle_bar_hover_changed(&inner, false);
                }
            });
            inner.bar.add_controller(bar_motion);
        }

        {
            let weak = Rc::downgrade(inner);
            inner.drawing.set_draw_func(move |area, cr, w, h| {
                let Some(inner) = weak.upgrade() else { return };
                let guard = inner.session.borrow();
                let Some(st) = guard.as_ref() else { return };

                let _ = area.color();
                let theme = crate::platform::style::ThemeContext::current();
                let bg = crate::platform::style::focus_canvas_bg(theme);
                crate::platform::list_markers::set_source_rgba(cr, &bg);
                cr.rectangle(0.0, 0.0, f64::from(w), f64::from(h));
                let _ = cr.fill();

                let _ = cr.save();
                cr.translate(st.offset_x, st.offset_y);
                cr.scale(st.scale, st.scale);

                let (hl_fill, hl_border) = crate::platform::style::diagram_hover_colors(theme);
                let hl = st.hovered.as_ref().and_then(|hit| {
                    (hit.can_collapse || hit.link_target.is_some()).then(|| DiagramHighlight {
                        rect: hit.rect.clone(),
                        fill: SceneColor {
                            r: f64::from(hl_fill.red()),
                            g: f64::from(hl_fill.green()),
                            b: f64::from(hl_fill.blue()),
                            a: f64::from(hl_fill.alpha()),
                        },
                        border: SceneColor {
                            r: f64::from(hl_border.red()),
                            g: f64::from(hl_border.green()),
                            b: f64::from(hl_border.blue()),
                            a: f64::from(hl_border.alpha()),
                        },
                        border_width: if theme.high_contrast { 2.0 } else { 1.0 },
                    })
                });
                draw_scene(cr, &st.scene, None, hl.as_ref());
                let _ = cr.restore();
            });
        }

        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);
        let did_drag = Rc::new(Cell::new(false));
        {
            let weak = Rc::downgrade(inner);
            let dd = did_drag.clone();
            drag.connect_drag_begin(move |_, _, _| {
                dd.set(false);
                let Some(inner) = weak.upgrade() else { return };
                if let Some(st) = inner.session.borrow_mut().as_mut() {
                    st.drag_origin = Some((st.offset_x, st.offset_y));
                    st.user_interacted = true;
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            let dd = did_drag.clone();
            drag.connect_drag_update(move |_, dx, dy| {
                let Some(inner) = weak.upgrade() else { return };
                if dx.hypot(dy) > 3.0 {
                    dd.set(true);
                }
                let changed = {
                    let mut guard = inner.session.borrow_mut();
                    if let Some(st) = guard.as_mut()
                        && let Some((ox, oy)) = st.drag_origin
                        && dd.get()
                    {
                        st.offset_x = ox + dx;
                        st.offset_y = oy + dy;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    inner.drawing.queue_draw();
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            let dd = did_drag.clone();
            drag.connect_drag_end(move |_, _, _| {
                let Some(inner) = weak.upgrade() else { return };
                if dd.get() {
                    Self::schedule_persist(&inner);
                }
                if let Some(st) = inner.session.borrow_mut().as_mut() {
                    st.drag_origin = None;
                }
            });
        }
        inner.drawing.add_controller(drag);

        let click = gtk4::GestureClick::new();
        click.set_button(1);
        {
            let weak = Rc::downgrade(inner);
            let dd = did_drag.clone();
            click.connect_released(move |gesture, presses, x, y| {
                if presses != 1 || dd.get() {
                    return;
                }
                if let Some(inner) = weak.upgrade() {
                    let ctrl = gesture
                        .current_event_state()
                        .contains(gdk::ModifierType::CONTROL_MASK);
                    Self::handle_canvas_click(&inner, x, y, ctrl);
                }
            });
        }
        inner.drawing.add_controller(click);

        let cursor_pos = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
        let motion = gtk4::EventControllerMotion::new();
        {
            let cp = cursor_pos.clone();
            motion.connect_enter(move |_, x, y| {
                cp.set((x, y));
            });
        }
        {
            let weak = Rc::downgrade(inner);
            let cp = cursor_pos.clone();
            motion.connect_motion(move |motion, x, y| {
                cp.set((x, y));
                let Some(inner) = weak.upgrade() else { return };
                let mut redraw = false;
                let mut pointer = false;
                {
                    let mut guard = inner.session.borrow_mut();
                    if let Some(st) = guard.as_mut() {
                        let sx = (x - st.offset_x) / st.scale;
                        let sy = (y - st.offset_y) / st.scale;
                        let hit = hit_test(&st.scene, sx, sy).cloned();
                        let ctrl = motion
                            .current_event_state()
                            .contains(gdk::ModifierType::CONTROL_MASK);
                        pointer = hit.as_ref().is_some_and(|hit| {
                            if ctrl {
                                st.callbacks.on_source.is_some()
                                    && hit.source_end > hit.source_start
                            } else {
                                hit.can_collapse || hit.link_target.is_some()
                            }
                        });
                        redraw = match (&st.hovered, &hit) {
                            (None, None) => false,
                            (Some(a), Some(b)) => a.node_id != b.node_id,
                            _ => true,
                        };
                        st.hovered = hit;
                    }
                }
                inner
                    .drawing
                    .set_cursor_from_name(if pointer { Some("pointer") } else { None });
                if redraw {
                    inner.drawing.queue_draw();
                }
            });
        }
        inner.drawing.add_controller(motion);

        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
        {
            let weak = Rc::downgrade(inner);
            let cp = cursor_pos.clone();
            scroll.connect_scroll(move |ec, dx, dy| {
                let Some(inner) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let state = ec.current_event_state();
                if state.contains(gdk::ModifierType::CONTROL_MASK) {
                    let (ax, ay) = cp.get();
                    let factor = if dy < 0.0 { 1.12 } else { 1.0 / 1.12 };
                    Self::set_scale_around(&inner, factor, ax, ay);
                } else {
                    {
                        let mut guard = inner.session.borrow_mut();
                        if let Some(st) = guard.as_mut() {
                            st.offset_x -= dx * 28.0;
                            st.offset_y -= dy * 28.0;
                            st.user_interacted = true;
                        }
                    }
                    inner.drawing.queue_draw();
                    Self::schedule_persist(&inner);
                }
                glib::Propagation::Stop
            });
        }
        inner.drawing.add_controller(scroll);

        let key_ctrl = gtk4::EventControllerKey::new();
        {
            let weak = Rc::downgrade(inner);
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                let Some(inner) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let ctrl_down = mods.contains(gdk::ModifierType::CONTROL_MASK);
                match key {
                    gdk::Key::Escape => {
                        Self::close_inner(&inner);
                        glib::Propagation::Stop
                    }
                    gdk::Key::_0 | gdk::Key::KP_0 if ctrl_down => {
                        Self::fit_to_view_inner(&inner);
                        glib::Propagation::Stop
                    }
                    gdk::Key::_1 | gdk::Key::KP_1 if ctrl_down => {
                        Self::actual_size_inner(&inner);
                        glib::Propagation::Stop
                    }
                    gdk::Key::equal | gdk::Key::plus | gdk::Key::KP_Add if ctrl_down => {
                        Self::zoom_factor_inner(&inner, 1.2);
                        glib::Propagation::Stop
                    }
                    gdk::Key::minus | gdk::Key::underscore | gdk::Key::KP_Subtract if ctrl_down => {
                        Self::zoom_factor_inner(&inner, 1.0 / 1.2);
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
        }
        inner.root.add_controller(key_ctrl);

        {
            let weak = Rc::downgrade(inner);
            inner.drawing.connect_resize(move |_, w, h| {
                let Some(inner) = weak.upgrade() else { return };
                if w > 10 && h > 10 {
                    let fitted = {
                        let mut guard = inner.session.borrow_mut();
                        if let Some(st) = guard.as_mut()
                            && st.fit_on_resize
                        {
                            let (s, ox, oy) = compute_fit(&st.scene, f64::from(w), f64::from(h));
                            st.scale = s;
                            st.offset_x = ox;
                            st.offset_y = oy;
                            st.fit_on_resize = false;
                            true
                        } else {
                            false
                        }
                    };
                    if fitted {
                        Self::update_percent_label(&inner);
                        inner.drawing.queue_draw();
                    }
                }
            });
        }
    }

    #[cfg(test)]
    pub(crate) fn node_point_for_test(&self, id: &str) -> Option<(gtk4::DrawingArea, f32, f32)> {
        let session = self.inner.session.borrow();
        let session = session.as_ref()?;
        let node = session
            .scene
            .hit_regions
            .iter()
            .find(|hit| hit.node_id == id)?;
        Some((
            self.inner.drawing.clone(),
            (session.offset_x + (node.rect.x + node.rect.width / 2.0) * session.scale) as f32,
            (session.offset_y + (node.rect.y + node.rect.height / 2.0) * session.scale) as f32,
        ))
    }

    #[cfg(test)]
    pub(crate) fn drawing_area_for_test(&self) -> gtk4::DrawingArea {
        self.inner.drawing.clone()
    }

    pub fn root(&self) -> &gtk4::Overlay {
        &self.inner.root
    }

    pub fn is_open(&self) -> bool {
        self.inner.root.is_visible() && self.inner.session.borrow().is_some()
    }

    pub fn open(&self, req: FocusRequest, callbacks: FocusCallbacks) {
        let previous = req.scene.previous.clone();
        let vw = if self.inner.drawing.width() > 10 {
            f64::from(self.inner.drawing.width())
        } else {
            1240.0
        };
        let vh = if self.inner.drawing.height() > 10 {
            f64::from(self.inner.drawing.height())
        } else {
            760.0
        };
        let fit_on_resize = self.inner.drawing.width() <= 10;
        let (scale, offset_x, offset_y) = compute_fit(&req.scene, vw, vh);

        let core_bg = Arc::clone(&req.core);
        let vault_bg = req.vault_root.clone();
        let note_bg = req.note_path.clone();
        let ordinal_bg = req.ordinal;
        let persist_state = req.persist_state;

        let open_gen = {
            let next_gen = self.inner.open_gen_counter.get().wrapping_add(1).max(1);
            self.inner.open_gen_counter.set(next_gen);
            let mut guard = self.inner.session.borrow_mut();
            if let Some(old) = guard.take()
                && let Some(id) = old.persist_source
            {
                id.remove();
            }
            *guard = Some(FocusState {
                vault_root: req.vault_root,
                note_path: req.note_path,
                ordinal: req.ordinal,
                source: req.source,
                mmd: req.mmd,
                collapsed: req.collapsed,
                scene: req.scene,
                previous,
                scale,
                offset_x,
                offset_y,
                fit_on_resize,
                drag_origin: None,
                hovered: None,
                core: req.core,
                engine: req.engine,
                persist_state,
                callbacks,
                persist_source: None,
                rerender_gen: 0,
                open_gen: next_gen,
                user_interacted: false,
            });
            next_gen
        };

        Self::update_percent_label(&self.inner);
        self.inner.root.set_visible(true);
        {
            let mut bs = self.inner.bar_state.borrow_mut();
            if let Some(old) = bs.auto_hide_source.take() {
                old.remove();
            }
            bs.pointer_in_hot_zone = false;
            bs.pointer_over_bar = false;
            bs.export_open = false;
        }
        Self::set_bar_shown(&self.inner, true);
        Self::schedule_auto_hide(&self.inner, AUTO_HIDE_DELAY_MS);
        self.inner.drawing.queue_draw();
        self.inner.drawing.grab_focus();

        if !persist_state {
            return;
        }
        // 异步读取历史专注视口参数，不阻塞 GTK 主线程。
        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            let saved = gio::spawn_blocking(move || {
                core_bg
                    .diagram_focus(vault_bg, note_bg, ordinal_bg)
                    .ok()
                    .flatten()
            })
            .await
            .ok()
            .flatten();
            let Some(saved) = saved else { return };
            let Some(inner) = weak.upgrade() else { return };
            let cur_vw = if inner.drawing.width() > 10 {
                f64::from(inner.drawing.width())
            } else {
                vw
            };
            let cur_vh = if inner.drawing.height() > 10 {
                f64::from(inner.drawing.height())
            } else {
                vh
            };
            let applied = {
                let mut guard = inner.session.borrow_mut();
                if let Some(st) = guard.as_mut()
                    && st.open_gen == open_gen
                    && !st.user_interacted
                {
                    let (scale, ox, oy) = clamp_or_fit_restored_viewport(
                        &st.scene,
                        cur_vw,
                        cur_vh,
                        saved.scale,
                        saved.offset_x,
                        saved.offset_y,
                    );
                    st.scale = scale;
                    st.offset_x = ox;
                    st.offset_y = oy;
                    st.fit_on_resize = false;
                    true
                } else {
                    false
                }
            };
            if applied {
                Self::update_percent_label(&inner);
                inner.drawing.queue_draw();
            }
        });
    }

    pub fn refresh_theme(&self) {
        let params = {
            let mut guard = self.inner.session.borrow_mut();
            let Some(st) = guard.as_mut() else {
                return;
            };
            if !self.inner.root.is_visible() {
                return;
            }
            st.rerender_gen = st.rerender_gen.wrapping_add(1);
            (
                st.note_path.clone(),
                st.ordinal,
                st.source.clone(),
                st.mmd,
                st.collapsed.clone(),
                st.previous.clone(),
                Arc::clone(&st.engine),
                st.open_gen,
                st.rerender_gen,
                st.scene.width.max(700.0),
            )
        };
        let (
            note_path,
            ordinal,
            source,
            mmd,
            collapsed,
            previous,
            engine,
            open_gen,
            gen_token,
            render_w,
        ) = params;
        let dark = adw::StyleManager::default().is_dark();
        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || {
                render_block_with_engine(
                    &engine,
                    &source,
                    mmd,
                    render_w,
                    &collapsed,
                    DiagramIdentity {
                        document: note_path,
                        block: ordinal,
                        revision: 1,
                        dark,
                        font_generation: 0,
                        request_generation: gen_token,
                    },
                    previous,
                )
            })
            .await;
            let Some(inner) = weak.upgrade() else { return };
            if let Ok(Ok(new_scene)) = res {
                let updated = {
                    let mut guard = inner.session.borrow_mut();
                    if let Some(st) = guard.as_mut()
                        && st.open_gen == open_gen
                        && st.rerender_gen == gen_token
                    {
                        st.previous = new_scene.previous.clone();
                        st.scene = new_scene;
                        true
                    } else {
                        false
                    }
                };
                if updated {
                    inner.drawing.queue_draw();
                }
            }
        });
    }

    pub fn close(&self) {
        Self::close_inner(&self.inner);
    }

    pub fn active_note_path(&self) -> Option<String> {
        self.inner
            .session
            .borrow()
            .as_ref()
            .map(|st| st.note_path.clone())
    }

    pub fn teardown(&self) {
        Self::reset_bar_on_close(&self.inner);
        if let Some(mut st) = self.inner.session.borrow_mut().take()
            && let Some(src) = st.persist_source.take()
        {
            src.remove();
        }
        self.inner.root.set_visible(false);
    }

    #[cfg(feature = "automation")]
    pub fn zoom_factor(&self, factor: f64) {
        Self::zoom_factor_inner(&self.inner, factor);
    }

    #[cfg(feature = "automation")]
    pub fn pan_by(&self, dx: f64, dy: f64) {
        {
            let mut guard = self.inner.session.borrow_mut();
            if let Some(st) = guard.as_mut() {
                st.offset_x += dx;
                st.offset_y += dy;
                st.user_interacted = true;
            }
        }
        self.inner.drawing.queue_draw();
    }

    #[cfg(feature = "automation")]
    pub async fn persist_now_async(&self) {
        let Some(p) = Self::take_persist_params(&self.inner) else {
            return;
        };
        let _ = gio::spawn_blocking(move || {
            let _ = p.core.remember_diagram_focus(
                p.vault, p.note, p.ordinal, p.scale, p.offset_x, p.offset_y,
            );
        })
        .await;
    }

    #[cfg(feature = "automation")]
    pub fn snapshot(&self) -> Option<FocusSnapshot> {
        self.inner
            .session
            .borrow()
            .as_ref()
            .map(|st| FocusSnapshot {
                note: st.note_path.clone(),
                ordinal: st.ordinal,
                scale: st.scale,
                offset_x: st.offset_x,
                offset_y: st.offset_y,
                scene_width: st.scene.width,
                scene_height: st.scene.height,
                collapsed: st.collapsed.clone(),
            })
    }

    fn close_inner(inner: &Rc<FocusInner>) {
        Self::persist_now_bg(inner);
        Self::reset_bar_on_close(inner);
        let exit_cb = {
            let mut guard = inner.session.borrow_mut();
            if let Some(mut st) = guard.take() {
                if let Some(src) = st.persist_source.take() {
                    src.remove();
                }
                Some(st.callbacks.on_exit.clone())
            } else {
                None
            }
        };
        inner.root.set_visible(false);
        if let Some(cb) = exit_cb {
            (cb)();
        }
    }

    fn can_auto_hide(bs: &FocusBarState) -> bool {
        !bs.pinned && !bs.pointer_in_hot_zone && !bs.pointer_over_bar && !bs.export_open
    }

    fn cancel_auto_hide(inner: &Rc<FocusInner>) {
        if let Some(src) = inner.bar_state.borrow_mut().auto_hide_source.take() {
            src.remove();
        }
    }

    fn reset_bar_on_close(inner: &Rc<FocusInner>) {
        Self::cancel_auto_hide(inner);
        inner.export_popover.popdown();
        {
            let mut bs = inner.bar_state.borrow_mut();
            bs.pointer_in_hot_zone = false;
            bs.pointer_over_bar = false;
            bs.export_open = false;
        }
        Self::set_bar_shown(inner, false);
    }

    fn set_bar_shown(inner: &Rc<FocusInner>, shown: bool) {
        {
            let mut bs = inner.bar_state.borrow_mut();
            bs.shown = shown;
            if !shown && let Some(src) = bs.auto_hide_source.take() {
                src.remove();
            }
        }
        if shown {
            inner.bar_revealer.set_can_target(true);
            inner.bar.set_can_target(true);
            inner.bar_revealer.set_reveal_child(true);
        } else {
            inner.bar_revealer.set_reveal_child(false);
            inner.bar_revealer.set_can_target(false);
            inner.bar.set_can_target(false);
        }
    }

    fn schedule_auto_hide(inner: &Rc<FocusInner>, delay_ms: u64) {
        let should_schedule = {
            let mut bs = inner.bar_state.borrow_mut();
            if let Some(old) = bs.auto_hide_source.take() {
                old.remove();
            }
            bs.shown && Self::can_auto_hide(&bs)
        };
        if !should_schedule {
            return;
        }
        let weak = Rc::downgrade(inner);
        let src = glib::timeout_add_local_once(Duration::from_millis(delay_ms), move || {
            let Some(inner) = weak.upgrade() else { return };
            let should_hide = {
                let mut bs = inner.bar_state.borrow_mut();
                bs.auto_hide_source = None;
                Self::can_auto_hide(&bs)
            };
            if should_hide {
                Self::set_bar_shown(&inner, false);
            }
        });
        inner.bar_state.borrow_mut().auto_hide_source = Some(src);
    }

    fn handle_root_pointer_motion(inner: &Rc<FocusInner>, y: f64) {
        if !inner.root.is_visible() {
            return;
        }
        let in_zone = y <= TOP_HOT_ZONE_PX;
        let prev = {
            let mut bs = inner.bar_state.borrow_mut();
            let prev = bs.pointer_in_hot_zone;
            bs.pointer_in_hot_zone = in_zone;
            prev
        };
        if in_zone {
            Self::cancel_auto_hide(inner);
            if !inner.bar_state.borrow().shown {
                Self::set_bar_shown(inner, true);
            }
        } else if prev {
            Self::schedule_auto_hide(inner, AUTO_HIDE_DELAY_MS);
        }
    }

    fn handle_root_pointer_leave(inner: &Rc<FocusInner>) {
        {
            let mut bs = inner.bar_state.borrow_mut();
            bs.pointer_in_hot_zone = false;
        }
        Self::schedule_auto_hide(inner, AUTO_HIDE_DELAY_MS);
    }

    fn handle_bar_hover_changed(inner: &Rc<FocusInner>, hovering: bool) {
        {
            let mut bs = inner.bar_state.borrow_mut();
            bs.pointer_over_bar = hovering;
        }
        if hovering {
            Self::cancel_auto_hide(inner);
            if !inner.bar_state.borrow().shown {
                Self::set_bar_shown(inner, true);
            }
        } else {
            Self::schedule_auto_hide(inner, AUTO_HIDE_DELAY_MS);
        }
    }

    fn handle_export_popover_visible(inner: &Rc<FocusInner>, visible: bool) {
        {
            let mut bs = inner.bar_state.borrow_mut();
            bs.export_open = visible;
        }
        if visible {
            Self::cancel_auto_hide(inner);
            if !inner.bar_state.borrow().shown {
                Self::set_bar_shown(inner, true);
            }
        } else {
            Self::schedule_auto_hide(inner, AUTO_HIDE_DELAY_MS);
        }
    }

    fn handle_pin_toggled(inner: &Rc<FocusInner>, pinned: bool) {
        {
            let mut bs = inner.bar_state.borrow_mut();
            bs.pinned = pinned;
        }
        let tip = if pinned {
            crate::i18n::tr(crate::i18n::Key::FocusUnpinBarTooltip)
        } else {
            crate::i18n::tr(crate::i18n::Key::FocusPinBarTooltip)
        };
        inner.pin_btn.set_tooltip_text(Some(tip));
        if pinned {
            Self::cancel_auto_hide(inner);
            Self::set_bar_shown(inner, true);
        } else {
            Self::schedule_auto_hide(inner, AUTO_HIDE_DELAY_MS);
        }
    }

    fn effective_viewport_size(inner: &Rc<FocusInner>) -> (f64, f64) {
        let vw = if inner.drawing.width() > 10 {
            f64::from(inner.drawing.width())
        } else {
            640.0
        };
        let vh = if inner.drawing.height() > 10 {
            f64::from(inner.drawing.height())
        } else {
            420.0
        };
        (vw, vh)
    }

    fn fit_to_view_inner(inner: &Rc<FocusInner>) {
        let (vw, vh) = Self::effective_viewport_size(inner);
        {
            let mut guard = inner.session.borrow_mut();
            if let Some(st) = guard.as_mut() {
                let (s, ox, oy) = compute_fit(&st.scene, vw, vh);
                st.scale = s;
                st.offset_x = ox;
                st.offset_y = oy;
                st.user_interacted = true;
            }
        }
        Self::update_percent_label(inner);
        inner.drawing.queue_draw();
        Self::schedule_persist(inner);
    }

    fn actual_size_inner(inner: &Rc<FocusInner>) {
        let (vw, vh) = Self::effective_viewport_size(inner);
        {
            let mut guard = inner.session.borrow_mut();
            if let Some(st) = guard.as_mut() {
                st.scale = 1.0;
                st.offset_x = (vw - st.scene.width) / 2.0;
                st.offset_y = (vh - st.scene.height) / 2.0;
                st.user_interacted = true;
            }
        }
        Self::update_percent_label(inner);
        inner.drawing.queue_draw();
        Self::schedule_persist(inner);
    }

    fn zoom_factor_inner(inner: &Rc<FocusInner>, factor: f64) {
        let (vw, vh) = Self::effective_viewport_size(inner);
        Self::set_scale_around(inner, factor, vw / 2.0, vh / 2.0);
    }

    fn set_scale_around(inner: &Rc<FocusInner>, factor: f64, anchor_x: f64, anchor_y: f64) {
        {
            let mut guard = inner.session.borrow_mut();
            if let Some(st) = guard.as_mut() {
                let next_scale = (st.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
                let scene_x = (anchor_x - st.offset_x) / st.scale;
                let scene_y = (anchor_y - st.offset_y) / st.scale;
                st.scale = next_scale;
                st.offset_x = anchor_x - scene_x * next_scale;
                st.offset_y = anchor_y - scene_y * next_scale;
                st.user_interacted = true;
            }
        }
        Self::update_percent_label(inner);
        inner.drawing.queue_draw();
        Self::schedule_persist(inner);
    }

    fn update_percent_label(inner: &Rc<FocusInner>) {
        let pct = inner
            .session
            .borrow()
            .as_ref()
            .map(|st| (st.scale * 100.0).round() as i32);
        if let Some(pct) = pct {
            inner.zoom_percent_label.set_text(&format!("{pct}%"));
        }
    }

    fn trigger_export(inner: &Rc<FocusInner>, kind: DiagramExportKind) {
        let meta_and_cb = inner.session.borrow().as_ref().map(|st| {
            (
                DiagramExportMeta {
                    note_path: st.note_path.clone(),
                    ordinal: st.ordinal,
                    scene: st.scene.clone(),
                },
                st.callbacks.on_export.clone(),
            )
        });
        if let Some((meta, cb)) = meta_and_cb {
            (cb)(kind, meta);
        }
    }

    fn handle_canvas_click(inner: &Rc<FocusInner>, x: f64, y: f64, ctrl: bool) {
        enum ClickAction {
            Source(u32, u32, crate::render::diagram_card::DiagramSourceCallback),
            Collapse {
                note_path: String,
                ordinal: u32,
                source: String,
                mmd: bool,
                collapsed: Vec<String>,
                previous: Option<DiagramPrevious>,
                engine: Arc<DiagramEngine>,
                open_gen: u64,
                gen_token: u64,
                render_w: f64,
            },
            Link {
                target: String,
                heading: Option<String>,
                cb: Rc<dyn Fn(String, Option<String>)>,
            },
        }

        let action = {
            let mut guard = inner.session.borrow_mut();
            let Some(st) = guard.as_mut() else { return };
            let sx = (x - st.offset_x) / st.scale;
            let sy = (y - st.offset_y) / st.scale;
            let Some(hit) = hit_test(&st.scene, sx, sy).cloned() else {
                return;
            };
            if ctrl {
                st.callbacks.on_source.as_ref().and_then(|callback| {
                    crate::window::source_nav::diagram_source_lines(
                        &st.source, st.mmd, st.ordinal, &hit,
                    )
                    .map(|(first, last)| ClickAction::Source(first, last, Rc::clone(callback)))
                })
            } else if hit.can_collapse {
                if let Some(pos) = st.collapsed.iter().position(|id| id == &hit.node_id) {
                    st.collapsed.remove(pos);
                } else {
                    st.collapsed.push(hit.node_id.clone());
                    st.collapsed.sort();
                }
                st.rerender_gen = st.rerender_gen.wrapping_add(1);
                Some(ClickAction::Collapse {
                    note_path: st.note_path.clone(),
                    ordinal: st.ordinal,
                    source: st.source.clone(),
                    mmd: st.mmd,
                    collapsed: st.collapsed.clone(),
                    previous: st.previous.clone(),
                    engine: Arc::clone(&st.engine),
                    open_gen: st.open_gen,
                    gen_token: st.rerender_gen,
                    render_w: st.scene.width.max(700.0),
                })
            } else if let Some(target) = hit.link_target {
                Some(ClickAction::Link {
                    target,
                    heading: hit.link_heading,
                    cb: st.callbacks.on_open_link.clone(),
                })
            } else {
                None
            }
        };

        match action {
            Some(ClickAction::Source(first, last, callback)) => {
                Self::close_inner(inner);
                callback(first, last);
            }
            Some(ClickAction::Link {
                target,
                heading,
                cb,
            }) => {
                Self::close_inner(inner);
                (cb)(target, heading);
            }
            Some(ClickAction::Collapse {
                note_path,
                ordinal,
                source,
                mmd,
                collapsed,
                previous,
                engine,
                open_gen,
                gen_token,
                render_w,
            }) => {
                let dark = adw::StyleManager::default().is_dark();
                let weak = Rc::downgrade(inner);
                glib::MainContext::default().spawn_local(async move {
                    let collapsed_bg = collapsed.clone();
                    let note_bg = note_path.clone();
                    let res = gio::spawn_blocking(move || {
                        render_block_with_engine(
                            &engine,
                            &source,
                            mmd,
                            render_w,
                            &collapsed_bg,
                            DiagramIdentity {
                                document: note_bg,
                                block: ordinal,
                                revision: 1,
                                dark,
                                font_generation: 0,
                                request_generation: gen_token,
                            },
                            previous,
                        )
                    })
                    .await;

                    let Some(inner) = weak.upgrade() else { return };
                    if let Ok(Ok(new_scene)) = res {
                        let cb_opt = {
                            let mut guard = inner.session.borrow_mut();
                            if let Some(st) = guard.as_mut()
                                && st.open_gen == open_gen
                                && st.rerender_gen == gen_token
                            {
                                st.previous = new_scene.previous.clone();
                                st.scene = new_scene.clone();
                                Some(st.callbacks.on_collapse_changed.clone())
                            } else {
                                None
                            }
                        };
                        if let Some(cb) = cb_opt {
                            inner.drawing.queue_draw();
                            (cb)(ordinal, collapsed, new_scene);
                        }
                    }
                });
            }
            None => {}
        }
    }

    fn schedule_persist(inner: &Rc<FocusInner>) {
        let mut guard = inner.session.borrow_mut();
        let Some(st) = guard.as_mut() else { return };
        if !st.persist_state {
            return;
        }
        if let Some(old) = st.persist_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        st.persist_source = Some(glib::timeout_add_local_once(
            Duration::from_millis(180),
            move || {
                if let Some(inner) = weak.upgrade() {
                    if let Some(st) = inner.session.borrow_mut().as_mut() {
                        st.persist_source = None;
                    }
                    Self::persist_now_bg(&inner);
                }
            },
        ));
    }

    fn take_persist_params(inner: &Rc<FocusInner>) -> Option<PersistParams> {
        let mut guard = inner.session.borrow_mut();
        let st = guard.as_mut()?;
        if let Some(src) = st.persist_source.take() {
            src.remove();
        }
        if !st.persist_state {
            return None;
        }
        Some(PersistParams {
            core: Arc::clone(&st.core),
            vault: st.vault_root.clone(),
            note: st.note_path.clone(),
            ordinal: st.ordinal,
            scale: st.scale,
            offset_x: st.offset_x,
            offset_y: st.offset_y,
        })
    }

    fn persist_now_bg(inner: &Rc<FocusInner>) {
        let Some(p) = Self::take_persist_params(inner) else {
            return;
        };
        gio::spawn_blocking(move || {
            let _ = p.core.remember_diagram_focus(
                p.vault, p.note, p.ordinal, p.scale, p.offset_x, p.offset_y,
            );
        });
    }
}

struct PersistParams {
    core: Arc<WorkspaceCore>,
    vault: String,
    note: String,
    ordinal: u32,
    scale: f64,
    offset_x: f64,
    offset_y: f64,
}

fn clamp_or_fit_restored_viewport(
    scene: &SceneData,
    vw: f64,
    vh: f64,
    saved_scale: f64,
    saved_ox: f64,
    saved_oy: f64,
) -> (f64, f64, f64) {
    let scale = if saved_scale.is_finite() {
        saved_scale.clamp(MIN_SCALE, MAX_SCALE)
    } else {
        return compute_fit(scene, vw, vh);
    };
    if !saved_ox.is_finite() || !saved_oy.is_finite() {
        return compute_fit(scene, vw, vh);
    }
    let sw = scene.width.max(1.0) * scale;
    let sh = scene.height.max(1.0) * scale;
    let margin = 40.0_f64.min(vw * 0.25).min(vh * 0.25);
    let visible_x = saved_ox + sw > margin && saved_ox < vw - margin;
    let visible_y = saved_oy + sh > margin && saved_oy < vh - margin;
    if visible_x && visible_y {
        (scale, saved_ox, saved_oy)
    } else {
        compute_fit(scene, vw, vh)
    }
}

fn compute_fit(scene: &SceneData, vw: f64, vh: f64) -> (f64, f64, f64) {
    let pad = 36.0;
    let avail_w = (vw - pad * 2.0).max(80.0);
    let avail_h = (vh - pad * 2.0).max(80.0);
    let scale = (avail_w / scene.width.max(1.0))
        .min(avail_h / scene.height.max(1.0))
        .clamp(MIN_SCALE, 1.5);
    let ox = (vw - scene.width * scale) / 2.0;
    let oy = (vh - scene.height * scale) / 2.0;
    (scale, ox, oy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::live_preview::tests::run_on_gtk_test_thread;

    fn pump_gtk_ms(ms: u64) {
        let ctx = glib::MainContext::default();
        let deadline = std::time::Instant::now() + Duration::from_millis(ms);
        while std::time::Instant::now() < deadline {
            while ctx.iteration(false) {}
            std::thread::sleep(Duration::from_millis(12));
        }
        for _ in 0..20 {
            if !ctx.iteration(false) {
                break;
            }
        }
    }

    fn make_dummy_focus_request(tmp: &tempfile::TempDir) -> FocusRequest {
        let core = WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let engine = DiagramEngine::new().unwrap();
        let source = "flowchart LR\n  A[Start] --> B[End]\n";
        let scene = render_block_with_engine(
            &engine,
            source,
            true,
            600.0,
            &[],
            DiagramIdentity {
                document: "demo.mmd".into(),
                block: 1,
                revision: 1,
                dark: false,
                font_generation: 0,
                request_generation: 1,
            },
            None,
        )
        .unwrap();
        FocusRequest {
            vault_root: tmp.path().to_string_lossy().into_owned(),
            note_path: "demo.mmd".into(),
            ordinal: 1,
            source: source.into(),
            mmd: true,
            collapsed: Vec::new(),
            scene,
            core,
            engine,
            persist_state: true,
        }
    }

    fn dummy_callbacks() -> FocusCallbacks {
        FocusCallbacks {
            on_collapse_changed: Rc::new(|_, _, _| {}),
            on_open_link: Rc::new(|_, _| {}),
            on_source: None,
            on_export: Rc::new(|_, _| {}),
            on_exit: Rc::new(|| {}),
        }
    }

    #[test]
    fn focus_controller_drops_without_reference_cycle() {
        run_on_gtk_test_thread("focus_controller_drops_without_reference_cycle", || {
            let focus = FocusController::new();
            let weak = Rc::downgrade(&focus.inner);
            assert_eq!(weak.strong_count(), 1);
            focus.teardown();
            drop(focus);
            assert_eq!(weak.strong_count(), 0);
        });
    }

    #[test]
    fn focus_01_fullscreen_canvas_floating_pill_hot_zone_autohide_passthrough_and_pin() {
        run_on_gtk_test_thread(
            "focus_01_fullscreen_canvas_floating_pill_hot_zone_autohide_passthrough_and_pin",
            || {
                crate::platform::style::install_css();
                let tmp = tempfile::tempdir().unwrap();
                let focus = FocusController::new();
                let win = gtk4::Window::builder()
                    .default_width(1000)
                    .default_height(700)
                    .child(focus.root())
                    .build();
                win.present();
                pump_gtk_ms(80);

                focus.open(make_dummy_focus_request(&tmp), dummy_callbacks());
                pump_gtk_ms(80);

                // 1. 全屏画布：DrawingArea 100% 占满 Focus Overlay，不给顶部条保留独立实体带
                assert!(focus.is_open());
                let root_w = focus.root().width();
                let root_h = focus.root().height();
                assert!(
                    root_w >= 900 && root_h >= 600,
                    "unexpected root size {root_w}x{root_h}"
                );
                assert_eq!(
                    focus.inner.drawing.width(),
                    root_w,
                    "canvas width must fill 100% of focus overlay"
                );
                assert_eq!(
                    focus.inner.drawing.height(),
                    root_h,
                    "canvas height must fill 100% of focus overlay"
                );
                assert!(focus.inner.bar.has_css_class("hortus-focus-bar"));
                assert!(
                    focus.inner.bar_revealer.reveals_child(),
                    "floating bar should briefly reveal on open"
                );
                assert!(focus.inner.bar_revealer.can_target());

                // 2. 1.2s 自动隐藏后隐藏态不拦截命中，顶部热区点击/拖拽 100% 穿透至画布
                pump_gtk_ms(AUTO_HIDE_DELAY_MS + 220);
                assert!(
                    !focus.inner.bar_revealer.reveals_child(),
                    "floating bar must auto-hide after {AUTO_HIDE_DELAY_MS}ms when unpinned"
                );
                assert!(
                    !focus.inner.bar_revealer.can_target(),
                    "hidden floating bar revealer must disable targeting for passthrough"
                );
                let picked =
                    focus
                        .root()
                        .pick(f64::from(root_w) / 2.0, 24.0, gtk4::PickFlags::DEFAULT);
                assert_eq!(
                    picked.as_ref(),
                    Some(focus.inner.drawing.upcast_ref::<gtk4::Widget>()),
                    "pointer at top center must pass through directly to canvas when bar hidden"
                );

                // 3. 指针进入顶部热区（y <= 64px）立即显示控制栏
                FocusController::handle_root_pointer_motion(&focus.inner, 20.0);
                pump_gtk_ms(60);
                assert!(
                    focus.inner.bar_revealer.reveals_child(),
                    "entering top hot zone must reveal floating bar"
                );
                assert!(focus.inner.bar_revealer.can_target());

                // 4. 固定按钮（pin）开启后离开热区仍保持常驻，tooltip 同步切换
                focus.inner.pin_btn.set_active(true);
                assert_eq!(
                    focus.inner.pin_btn.tooltip_text().as_deref(),
                    Some(crate::i18n::tr(crate::i18n::Key::FocusUnpinBarTooltip))
                );
                FocusController::handle_root_pointer_motion(&focus.inner, 320.0);
                pump_gtk_ms(AUTO_HIDE_DELAY_MS + 150);
                assert!(
                    focus.inner.bar_revealer.reveals_child(),
                    "pinned floating bar must stay visible when pointer leaves hot zone"
                );

                // 5. 取消固定并打开导出菜单期间抑制自动隐藏，关闭菜单后恢复自动隐藏
                focus.inner.pin_btn.set_active(false);
                assert_eq!(
                    focus.inner.pin_btn.tooltip_text().as_deref(),
                    Some(crate::i18n::tr(crate::i18n::Key::FocusPinBarTooltip))
                );
                FocusController::handle_export_popover_visible(&focus.inner, true);
                pump_gtk_ms(AUTO_HIDE_DELAY_MS + 150);
                assert!(
                    focus.inner.bar_revealer.reveals_child(),
                    "open export popover must inhibit auto-hide"
                );
                FocusController::handle_export_popover_visible(&focus.inner, false);
                pump_gtk_ms(AUTO_HIDE_DELAY_MS + 220);
                assert!(
                    !focus.inner.bar_revealer.reveals_child(),
                    "closing export popover must allow auto-hide"
                );

                // 6. 关闭与卸载后零循环引用
                let weak = Rc::downgrade(&focus.inner);
                focus.close();
                focus.teardown();
                win.close();
                drop(win);
                drop(focus);
                pump_gtk_ms(60);
                assert_eq!(weak.strong_count(), 0);
            },
        );
    }

    #[test]
    fn l17b_f23_cross_session_rerender_guard_narrow_bar_and_small_viewport_zoom() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l17b_f23_cross_session_rerender_guard_narrow_bar_and_small_viewport_zoom",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let engine = DiagramEngine::new().unwrap();
                let scene_a = render_block_with_engine(
                    &engine,
                    "flowchart LR\n  A1[Alpha] --> A2[Beta]",
                    true,
                    700.0,
                    &[],
                    DiagramIdentity {
                        document: "a.md".into(),
                        block: 1,
                        revision: 1,
                        dark: false,
                        font_generation: 0,
                        request_generation: 1,
                    },
                    None,
                )
                .unwrap();
                let scene_b = render_block_with_engine(
                    &engine,
                    "flowchart TD\n  B1[One] --> B2[Two]\n  B2 --> B3[Three]\n  B3 --> B4[Four]",
                    true,
                    700.0,
                    &[],
                    DiagramIdentity {
                        document: "b.md".into(),
                        block: 1,
                        revision: 1,
                        dark: false,
                        font_generation: 0,
                        request_generation: 1,
                    },
                    None,
                )
                .unwrap();
                let scene_b_w = scene_b.width;
                let scene_b_h = scene_b.height;

                let focus = FocusController::new();
                let win = gtk4::Window::builder()
                    .default_width(420)
                    .default_height(320)
                    .child(focus.root())
                    .build();
                win.present();
                pump_gtk_ms(80);

                // 1. 跨会话交错重绘保护：会话 A 发起 refresh_theme (open_gen=1, rerender_gen=1)，
                //    立刻切到会话 B 并也触发一次 refresh_theme (open_gen=2, rerender_gen=1)，
                //    最终场景必须归属 B，绝不被 A 覆写。
                let make_cbs = || FocusCallbacks {
                    on_open_link: Rc::new(|_, _| {}),
                    on_source: None,
                    on_export: Rc::new(|_, _| {}),
                    on_collapse_changed: Rc::new(|_, _, _| {}),
                    on_exit: Rc::new(|| {}),
                };
                focus.open(
                    FocusRequest {
                        vault_root: tmp.path().to_string_lossy().into_owned(),
                        note_path: "a.md".into(),
                        ordinal: 1,
                        source: "flowchart LR\n  A1[Alpha] --> A2[Beta]".into(),
                        mmd: true,
                        collapsed: Vec::new(),
                        scene: scene_a,
                        core: Arc::clone(&core),
                        engine: Arc::clone(&engine),
                        persist_state: true,
                    },
                    make_cbs(),
                );
                focus.refresh_theme();

                focus.open(
                    FocusRequest {
                        vault_root: tmp.path().to_string_lossy().into_owned(),
                        note_path: "b.md".into(),
                        ordinal: 1,
                        source: "flowchart TD\n  B1[One] --> B2[Two]\n  B2 --> B3[Three]\n  B3 --> B4[Four]".into(),
                        mmd: true,
                        collapsed: Vec::new(),
                        scene: scene_b,
                        core: Arc::clone(&core),
                        engine: Arc::clone(&engine),
                        persist_state: true,
                    },
                    make_cbs(),
                );
                focus.refresh_theme();
                pump_gtk_ms(180);
                {
                    let guard = focus.inner.session.borrow();
                    let st = guard.as_ref().expect("session B active");
                    assert_eq!(st.note_path, "b.md");
                    assert!(
                        (st.scene.width - scene_b_w).abs() < 40.0
                            && (st.scene.height - scene_b_h).abs() < 40.0,
                        "会话 B 场景不得被延迟返回的会话 A 覆写"
                    );
                }

                // 2. 窄窗 (< 560px) 底部/顶部悬浮栏最小宽可控，pin_btn 与 close_btn 始终在可视区内
                let (bar_min_w, _, _, _) =
                    focus.inner.bar.measure(gtk4::Orientation::Horizontal, -1);
                assert!(
                    bar_min_w <= 360,
                    "窄窗下悬浮栏最小宽应远低于 560px，实测 {bar_min_w}"
                );
                FocusController::set_bar_shown(&focus.inner, true);
                pump_gtk_ms(60);
                let root_w = f64::from(focus.inner.root.width());
                let close_widget = focus
                    .inner
                    .bar
                    .last_child()
                    .expect("close button is last child of bar");
                if let Some(bounds) = close_widget.compute_bounds(&focus.inner.root) {
                    assert!(
                        f64::from(bounds.x()) >= 0.0
                            && f64::from(bounds.x() + bounds.width()) <= root_w + 1.0,
                        "420px 窄窗下关闭按钮必须完全在视口内: x={}, w={}, root_w={root_w}",
                        bounds.x(),
                        bounds.width()
                    );
                }

                // 3. 小于 640x420 的真实画布缩放应以真实画布中心锚定，不再强夹 640x420
                let real_w = f64::from(focus.inner.drawing.width());
                if real_w > 10.0 && real_w < 500.0 {
                    FocusController::actual_size_inner(&focus.inner);
                    let guard = focus.inner.session.borrow();
                    let st = guard.as_ref().unwrap();
                    let expected_ox = (real_w - st.scene.width) / 2.0;
                    assert!(
                        (st.offset_x - expected_ox).abs() <= 1.0,
                        "小窗 100% 缩放应按真实宽 {real_w} 居中: got {} expected {expected_ox}",
                        st.offset_x
                    );
                }

                focus.close();
                focus.teardown();
                win.close();
                pump_gtk_ms(40);
            },
        );
    }

    fn collect_widget_labels(root: &gtk4::Widget, out: &mut Vec<String>) {
        if let Some(lbl) = root.downcast_ref::<gtk4::Label>() {
            out.push(lbl.text().to_string());
        }
        let mut child = root.first_child();
        while let Some(c) = child {
            collect_widget_labels(&c, out);
            child = c.next_sibling();
        }
    }

    #[test]
    fn l20b_04_focus_floating_capsule_merged_zoom_compact_width_and_interactions() {
        run_on_gtk_test_thread(
            "l20b_04_focus_floating_capsule_merged_zoom_compact_width_and_interactions",
            || {
                crate::platform::style::install_css();
                let log_guard = crate::editor::l19a_xtest_helper::GtkLogGuard::install();
                let tmp = tempfile::tempdir().unwrap();
                let focus = FocusController::new();
                let win = gtk4::Window::builder()
                    .default_width(1000)
                    .default_height(700)
                    .child(focus.root())
                    .build();
                win.present();
                pump_gtk_ms(80);

                focus.open(make_dummy_focus_request(&tmp), dummy_callbacks());
                pump_gtk_ms(80);

                // 1. 先重置到 100%，验证悬浮栏内不存在重复 "100%" 与 "Diagram Focus" 占宽标题
                FocusController::actual_size_inner(&focus.inner);
                pump_gtk_ms(40);
                let mut labels = Vec::new();
                collect_widget_labels(focus.inner.bar.upcast_ref(), &mut labels);
                let hundred_count = labels.iter().filter(|t| t.as_str() == "100%").count();
                assert_eq!(
                    hundred_count, 1,
                    "focus bar must merge duplicate 100% widgets into a single live readout button, labels={labels:?}"
                );
                assert!(
                    !labels
                        .iter()
                        .any(|t| t == "Diagram Focus" || t == "图表专注模式"),
                    "focus bar must not contain redundant Diagram Focus title, labels={labels:?}"
                );
                assert!(focus.inner.zoom_percent_label.has_css_class("numeric"));
                assert_eq!(
                    focus.inner.zoom_reset_btn.tooltip_text().as_deref(),
                    Some(crate::i18n::tr(crate::i18n::Key::FocusActualTooltip))
                );

                // 2. 缩放后按钮实时更新百分比，单击按钮即重置为 100%
                FocusController::zoom_factor_inner(&focus.inner, 1.45);
                pump_gtk_ms(30);
                let zoomed_text = focus.inner.zoom_percent_label.text().to_string();
                assert_eq!(
                    zoomed_text, "145%",
                    "zoom readout button must reflect live scale percentage"
                );
                focus.inner.zoom_reset_btn.emit_clicked();
                pump_gtk_ms(30);
                assert_eq!(
                    focus.inner.zoom_percent_label.text().as_str(),
                    "100%",
                    "clicking zoom readout button must reset text to 100%"
                );
                let scale_after = focus.inner.session.borrow().as_ref().unwrap().scale;
                assert!(
                    (scale_after - 1.0).abs() < 1e-6,
                    "clicking zoom readout button must reset scale to 1.0, got {scale_after}"
                );

                // 3. 轻量化胶囊尺寸：bar_min_w <= 320 且 close_btn 仍为 bar.last_child()
                let (bar_min_w, bar_nat_w, _, _) =
                    focus.inner.bar.measure(gtk4::Orientation::Horizontal, -1);
                eprintln!(
                    "L20b focus bar width: min={bar_min_w}px nat={bar_nat_w}px labels={labels:?}"
                );
                assert!(
                    bar_min_w <= 320,
                    "focus bar min width must be <= 320px, got {bar_min_w}"
                );
                let last_child = focus
                    .inner
                    .bar
                    .last_child()
                    .expect("close button must remain last child of bar");
                let last_btn = last_child
                    .downcast::<gtk4::Button>()
                    .expect("last child of bar must be close Button");
                assert_eq!(
                    last_btn.icon_name().as_deref(),
                    Some("window-close-symbolic")
                );

                // 4. 热区自动隐藏、悬停穿透、Pin 常驻与导出菜单保活均完好
                FocusController::handle_root_pointer_motion(&focus.inner, 360.0);
                pump_gtk_ms(AUTO_HIDE_DELAY_MS + 200);
                assert!(!focus.inner.bar_revealer.reveals_child());
                assert!(!focus.inner.bar_revealer.can_target());

                FocusController::handle_root_pointer_motion(&focus.inner, 24.0);
                pump_gtk_ms(50);
                assert!(focus.inner.bar_revealer.reveals_child());

                focus.inner.pin_btn.set_active(true);
                FocusController::handle_root_pointer_motion(&focus.inner, 360.0);
                pump_gtk_ms(AUTO_HIDE_DELAY_MS + 120);
                assert!(focus.inner.bar_revealer.reveals_child());

                focus.inner.pin_btn.set_active(false);
                FocusController::handle_export_popover_visible(&focus.inner, true);
                pump_gtk_ms(AUTO_HIDE_DELAY_MS + 120);
                assert!(focus.inner.bar_revealer.reveals_child());
                FocusController::handle_export_popover_visible(&focus.inner, false);

                focus.close();
                focus.teardown();
                win.close();
                pump_gtk_ms(40);
                log_guard.assert_zero_warnings(
                    "l20b_04_focus_floating_capsule_merged_zoom_compact_width_and_interactions",
                );
            },
        );
    }
}
