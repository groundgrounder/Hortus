// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 内联 Mermaid 图表卡片控件（弱引用回调解环，支持折叠、双链、专注模式与导出）。

use crate::render::diagram::{
    DiagramExportKind, DiagramExportMeta, DiagramHighlight, RenderedDiagram, build_export_popover,
    draw_highlight, draw_scene, hit_test, render_block_with_engine,
};
use gtk4::cairo;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{
    DiagramEngine, DiagramIdentity, DiagramPrevious, SceneColor, SceneData, SceneHit,
};
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// 内联图表交互回调函数集。
#[derive(Clone)]
pub struct DiagramCallbacks {
    pub on_collapse_changed: Rc<dyn Fn(u32, Vec<String>, SceneData)>,
    pub on_scene_updated: Rc<dyn Fn(u32, SceneData)>,
    pub on_open_link: Rc<dyn Fn(String, Option<String>)>,
    pub on_focus: Rc<dyn Fn(u32)>,
    pub on_export: Rc<dyn Fn(DiagramExportKind, DiagramExportMeta)>,
}

pub(crate) type DiagramSourceCallback = Rc<dyn Fn(u32, u32)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StaticCacheKey {
    scene_rev: u64,
    px_w: i32,
    px_h: i32,
    scale_factor: i32,
    is_dark: bool,
    high_contrast: bool,
}

struct DiagramCardState {
    note_path: String,
    source: Arc<str>,
    mmd: bool,
    ordinal: u32,
    scene: RefCell<SceneData>,
    scene_rev: Cell<u64>,
    static_cache: RefCell<Option<(StaticCacheKey, cairo::ImageSurface)>>,
    static_cache_builds: Cell<u64>,
    static_cache_hits: Cell<u64>,
    collapsed: RefCell<Vec<String>>,
    previous: RefCell<Option<DiagramPrevious>>,
    hovered: RefCell<Option<SceneHit>>,
    focused_hit_idx: Cell<Option<usize>>,
    last_width: Cell<f64>,
    rerender_gen: Cell<u64>,
    pending_relayouts: Cell<u32>,
    pending_collapse_persist: Cell<bool>,
    drawing: gtk4::DrawingArea,
    #[cfg(test)]
    accessible_label: &'static str,
    engine: Arc<DiagramEngine>,
    callbacks: DiagramCallbacks,
    on_source: RefCell<Option<DiagramSourceCallback>>,
}

/// `.hortus-diagram-card` 外壳零边框/零内边距（由 Mermaid 画布自带统一 14px 圆角与 1px 描边），水平 chrome 为 `0px`。
pub const DIAGRAM_CARD_HORIZONTAL_CHROME: f64 = 0.0;

/// 计算传入图引擎的内容宽度：扣除外框 padding/border，避免多余 10px 横向滚动条。
pub fn diagram_render_width(avail_w: f64) -> f64 {
    (avail_w - DIAGRAM_CARD_HORIZONTAL_CHROME).max(160.0)
}

/// 原生块级 Mermaid 图表卡片句柄，支持原地宽度重排而不销毁重建控件。
#[derive(Clone)]
pub struct DiagramCard {
    root: gtk4::Widget,
    #[cfg_attr(not(feature = "automation"), allow(dead_code))]
    canvas: Option<gtk4::ScrolledWindow>,
    state: Option<Rc<DiagramCardState>>,
}

impl DiagramCard {
    #[cfg(test)]
    pub(crate) fn node_point_for_test(&self, id: &str) -> Option<(gtk4::DrawingArea, f32, f32)> {
        let state = self.state.as_ref()?;
        let scene = state.scene.borrow();
        let node = scene.hit_regions.iter().find(|hit| hit.node_id == id)?;
        Some((
            state.drawing.clone(),
            (node.rect.x + node.rect.width / 2.0) as f32,
            (node.rect.y + node.rect.height / 2.0) as f32,
        ))
    }

    pub(crate) fn set_on_source(&self, callback: DiagramSourceCallback) {
        if let Some(state) = &self.state {
            state.on_source.replace(Some(callback));
        }
    }

    #[cfg(test)]
    pub(crate) fn drawing_area_for_test(&self) -> Option<gtk4::DrawingArea> {
        self.state.as_ref().map(|st| st.drawing.clone())
    }

    #[cfg(test)]
    pub(crate) fn accessible_label_for_test(&self) -> Option<&'static str> {
        self.state.as_ref().map(|st| st.accessible_label)
    }

    #[cfg(test)]
    pub(crate) fn static_cache_stats_for_test(&self) -> Option<(u64, u64)> {
        self.state
            .as_ref()
            .map(|st| (st.static_cache_builds.get(), st.static_cache_hits.get()))
    }

    #[cfg(test)]
    pub(crate) fn trigger_hover_draw_for_test(&self, hit_index: Option<usize>) {
        let Some(ref st) = self.state else { return };
        let next = hit_index.and_then(|idx| {
            st.scene
                .borrow()
                .hit_regions
                .iter()
                .filter(|h| h.can_collapse || h.link_target.is_some())
                .nth(idx)
                .cloned()
        });
        *st.hovered.borrow_mut() = next;
        st.drawing.queue_draw();
    }

    pub fn widget(&self) -> &gtk4::Widget {
        &self.root
    }

    /// 判断卡片根控件坐标 `(x, y)` 是否命中工具栏按钮、弹窗、滚动条、可折叠节点或图内双链（阅读态双击应排除）。
    pub fn should_exclude_double_click_at(&self, x: f64, y: f64) -> bool {
        if let Some(picked) = self.root.pick(x, y, gtk4::PickFlags::DEFAULT)
            && (picked.ancestor(gtk4::Button::static_type()).is_some()
                || picked.ancestor(gtk4::MenuButton::static_type()).is_some()
                || picked.ancestor(gtk4::Popover::static_type()).is_some()
                || picked.ancestor(gtk4::Scrollbar::static_type()).is_some())
        {
            return true;
        }
        if let Some(ref st) = self.state
            && let Some(pt) = self
                .root
                .compute_point(&st.drawing, &gtk4::graphene::Point::new(x as f32, y as f32))
        {
            let s = st.scene.borrow();
            if let Some(hit) = hit_test(&s, f64::from(pt.x()), f64::from(pt.y()))
                && (hit.can_collapse || hit.link_target.is_some())
            {
                return true;
            }
        }
        false
    }

    #[cfg(test)]
    pub fn first_collapsible_node_point_in_root(&self) -> Option<(f64, f64)> {
        let st = self.state.as_ref()?;
        let rect = {
            let s = st.scene.borrow();
            s.hit_regions
                .iter()
                .find(|h| h.can_collapse)
                .map(|h| h.rect.clone())?
        };
        let cx = (rect.x + rect.width * 0.5) as f32;
        let cy = (rect.y + rect.height * 0.5) as f32;
        let pt = st
            .drawing
            .compute_point(&self.root, &gtk4::graphene::Point::new(cx, cy))?;
        Some((f64::from(pt.x()), f64::from(pt.y())))
    }

    #[cfg(test)]
    pub fn collapsed_node_ids_for_test(&self) -> Vec<String> {
        self.state
            .as_ref()
            .map(|st| st.collapsed.borrow().clone())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn has_pending_relayout_for_test(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|st| st.pending_relayouts.get() > 0)
    }

    #[cfg(feature = "automation")]
    pub fn is_relayout_pending(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|st| st.pending_relayouts.get() > 0)
    }

    #[cfg(feature = "automation")]
    pub fn has_horizontal_overflow(&self) -> bool {
        self.canvas.as_ref().is_some_and(|scroll| {
            let adj = scroll.hadjustment();
            adj.upper() > adj.page_size() + 1.0
        })
    }

    pub fn relayout_to_width(&self, avail_w: f64) {
        let Some(ref st) = self.state else {
            return;
        };
        let target_w = diagram_render_width(avail_w);
        if (target_w - st.last_width.get()).abs() < 4.0 {
            return;
        }
        st.last_width.set(target_w);
        let token = st.rerender_gen.get().wrapping_add(1);
        st.rerender_gen.set(token);
        st.pending_relayouts
            .set(st.pending_relayouts.get().saturating_add(1));

        let prev = st.previous.borrow().clone();
        let collapsed_bg = st.collapsed.borrow().clone();
        let dark = adw::StyleManager::default().is_dark();
        let engine_bg = Arc::clone(&st.engine);
        let src_bg = st.source.clone();
        let note_bg = st.note_path.clone();
        let mmd = st.mmd;
        let ordinal = st.ordinal;
        let weak_done = Rc::downgrade(st);

        glib::MainContext::default().spawn_local(async move {
            let rendered = gio::spawn_blocking(move || {
                render_block_with_engine(
                    &engine_bg,
                    &src_bg,
                    mmd,
                    target_w,
                    &collapsed_bg,
                    DiagramIdentity {
                        document: note_bg,
                        block: ordinal,
                        revision: 1,
                        dark,
                        font_generation: 0,
                        request_generation: token,
                    },
                    prev,
                )
            })
            .await;

            let Some(st) = weak_done.upgrade() else {
                return;
            };
            st.pending_relayouts
                .set(st.pending_relayouts.get().saturating_sub(1));
            if st.rerender_gen.get() != token {
                return;
            }
            if let Ok(Ok(new_scene)) = rendered {
                *st.previous.borrow_mut() = new_scene.previous.clone();
                st.drawing
                    .set_content_width(new_scene.width.ceil().max(120.0) as i32);
                st.drawing
                    .set_content_height(new_scene.height.ceil().max(48.0) as i32);
                *st.scene.borrow_mut() = new_scene.clone();
                st.scene_rev.set(st.scene_rev.get().wrapping_add(1));
                st.static_cache.borrow_mut().take();
                st.drawing.queue_draw();
                if st.pending_collapse_persist.replace(false) {
                    let collapsed_now = st.collapsed.borrow().clone();
                    (st.callbacks.on_collapse_changed)(ordinal, collapsed_now, new_scene);
                } else {
                    (st.callbacks.on_scene_updated)(ordinal, new_scene);
                }
            }
        });
    }

    #[cfg(test)]
    pub fn toggle_collapse_node_for_test(&self, node_id: &str) -> bool {
        let Some(ref st) = self.state else {
            return false;
        };
        trigger_collapse_toggle(st, node_id);
        true
    }

    #[cfg(test)]
    pub fn last_width_for_test(&self) -> f64 {
        self.state.as_ref().map_or(0.0, |st| st.last_width.get())
    }

    #[cfg(test)]
    pub fn scene_width_for_test(&self) -> f64 {
        self.state
            .as_ref()
            .map_or(0.0, |st| st.scene.borrow().width)
    }

    #[cfg(test)]
    pub fn drawing_content_width_for_test(&self) -> i32 {
        self.state
            .as_ref()
            .map_or(0, |st| st.drawing.content_width())
    }
}

fn trigger_collapse_toggle(st: &Rc<DiagramCardState>, node_id: &str) {
    let next_collapsed = {
        let mut list = st.collapsed.borrow_mut();
        if let Some(pos) = list.iter().position(|id| id == node_id) {
            list.remove(pos);
        } else {
            list.push(node_id.to_string());
            list.sort();
        }
        list.clone()
    };
    st.pending_collapse_persist.set(true);
    let token = st.rerender_gen.get().wrapping_add(1);
    st.rerender_gen.set(token);
    let prev = st.previous.borrow().clone();
    // F36：直接采用 `last_width.max(160.0)`，避免取 `drawing.width()` 将窄窗缩放锁死在旧宽画布上。
    let cur_width = st.last_width.get().max(160.0);
    let dark = adw::StyleManager::default().is_dark();
    let engine_bg = Arc::clone(&st.engine);
    let src_bg = st.source.clone();
    let note_bg = st.note_path.clone();
    let mmd = st.mmd;
    let ordinal = st.ordinal;
    let collapsed_bg = next_collapsed.clone();
    let weak_done = Rc::downgrade(st);

    glib::MainContext::default().spawn_local(async move {
        let rendered = gio::spawn_blocking(move || {
            render_block_with_engine(
                &engine_bg,
                &src_bg,
                mmd,
                cur_width,
                &collapsed_bg,
                DiagramIdentity {
                    document: note_bg,
                    block: ordinal,
                    revision: 1,
                    dark,
                    font_generation: 0,
                    request_generation: token,
                },
                prev,
            )
        })
        .await;
        let Some(st) = weak_done.upgrade() else {
            return;
        };
        if st.rerender_gen.get() != token {
            return;
        }
        if let Ok(Ok(new_scene)) = rendered {
            *st.previous.borrow_mut() = new_scene.previous.clone();
            st.drawing
                .set_content_width(new_scene.width.ceil().max(120.0) as i32);
            st.drawing
                .set_content_height(new_scene.height.ceil().max(48.0) as i32);
            *st.scene.borrow_mut() = new_scene.clone();
            st.scene_rev.set(st.scene_rev.get().wrapping_add(1));
            st.static_cache.borrow_mut().take();
            st.drawing.queue_draw();
            st.pending_collapse_persist.set(false);
            (st.callbacks.on_collapse_changed)(ordinal, next_collapsed, new_scene);
        }
    });
}

/// 构造内联 Mermaid 图表控件（支持节点折叠、双链跳转、专注模式、SVG/PNG/PDF 导出及降级源码卡片）。
pub fn build_diagram_card(
    note_path: String,
    source: Arc<str>,
    mmd: bool,
    initial: RenderedDiagram,
    engine: Arc<DiagramEngine>,
    callbacks: DiagramCallbacks,
    content_width: f64,
) -> DiagramCard {
    if let Some(reason) = initial.failure {
        return DiagramCard {
            root: build_diagram_fallback_card(
                &source,
                initial.source_start,
                initial.source_end,
                &reason,
                content_width,
            ),
            canvas: None,
            state: None,
        };
    }
    let Some(scene) = initial.scene else {
        return DiagramCard {
            root: build_diagram_fallback_card(
                &source,
                initial.source_start,
                initial.source_end,
                crate::i18n::tr(crate::i18n::Key::DiagramEmptyScene),
                content_width,
            ),
            canvas: None,
            state: None,
        };
    };

    let ordinal = initial.ordinal;
    let initial_scene_w = scene.width;
    let drawing = gtk4::DrawingArea::new();
    drawing.set_content_width(scene.width.ceil().max(120.0) as i32);
    drawing.set_content_height(scene.height.ceil().max(48.0) as i32);
    drawing.set_hexpand(true);
    drawing.set_halign(gtk4::Align::Fill);
    drawing.set_focusable(true);
    drawing.set_accessible_role(gtk4::AccessibleRole::Group);
    let a11y_label = crate::i18n::tr(crate::i18n::Key::DiagramFocusBtnTooltip);
    drawing.update_property(&[gtk4::accessible::Property::Label(a11y_label)]);

    {
        let sm_handlers: Rc<RefCell<Option<(glib::SignalHandlerId, glib::SignalHandlerId)>>> =
            Rc::new(RefCell::new(None));
        let map_handlers = Rc::clone(&sm_handlers);
        drawing.connect_map(move |area| {
            if map_handlers.borrow().is_some() {
                return;
            }
            let sm = adw::StyleManager::default();
            let weak_dark = area.downgrade();
            let dark_id = sm.connect_dark_notify(move |_| {
                if let Some(a) = weak_dark.upgrade() {
                    a.queue_draw();
                }
            });
            let weak_hc = area.downgrade();
            let hc_id = sm.connect_high_contrast_notify(move |_| {
                if let Some(a) = weak_hc.upgrade() {
                    a.queue_draw();
                }
            });
            *map_handlers.borrow_mut() = Some((dark_id, hc_id));
        });
        drawing.connect_unmap(move |_| {
            if let Some((dark_id, hc_id)) = sm_handlers.borrow_mut().take() {
                let sm = adw::StyleManager::default();
                sm.disconnect(dark_id);
                sm.disconnect(hc_id);
            }
        });
    }

    let state = Rc::new(DiagramCardState {
        note_path,
        source,
        mmd,
        ordinal,
        scene: RefCell::new(scene),
        scene_rev: Cell::new(1),
        static_cache: RefCell::new(None),
        static_cache_builds: Cell::new(0),
        static_cache_hits: Cell::new(0),
        collapsed: RefCell::new(initial.collapsed),
        previous: RefCell::new(initial.previous),
        hovered: RefCell::new(None),
        focused_hit_idx: Cell::new(None),
        last_width: Cell::new(
            if (diagram_render_width(content_width) - initial_scene_w).abs() > 16.0 {
                initial_scene_w.max(160.0)
            } else {
                diagram_render_width(content_width)
            },
        ),
        rerender_gen: Cell::new(0),
        pending_relayouts: Cell::new(0),
        pending_collapse_persist: Cell::new(false),
        drawing: drawing.clone(),
        #[cfg(test)]
        accessible_label: a11y_label,
        engine,
        callbacks,
        on_source: RefCell::new(None),
    });

    {
        let weak = Rc::downgrade(&state);
        drawing.set_draw_func(move |area, cr, _, _| {
            let Some(st) = weak.upgrade() else { return };
            let current = st.scene.borrow();
            let theme = crate::platform::style::ThemeContext::current();
            let scale_factor = area.scale_factor().max(1);
            let logical_w = current.width.ceil().max(120.0) as i32;
            let logical_h = current.height.ceil().max(48.0) as i32;
            let px_w = logical_w.saturating_mul(scale_factor);
            let px_h = logical_h.saturating_mul(scale_factor);
            let key = StaticCacheKey {
                scene_rev: st.scene_rev.get(),
                px_w,
                px_h,
                scale_factor,
                is_dark: theme.is_dark,
                high_contrast: theme.high_contrast,
            };
            // 仅在尺寸/主题/场景代数变化时重栅格化静态图层，悬停移动只叠绘高亮框。
            let painted_cached = if px_w > 0 && px_h > 0 && px_w <= 8192 && px_h <= 8192 {
                let mut cache = st.static_cache.borrow_mut();
                let need_rebuild = cache.as_ref().is_none_or(|(k, _)| *k != key);
                if need_rebuild {
                    if let Ok(surf) = cairo::ImageSurface::create(cairo::Format::ARgb32, px_w, px_h)
                        && let Ok(surf_cr) = cairo::Context::new(&surf)
                    {
                        surf_cr.scale(f64::from(scale_factor), f64::from(scale_factor));
                        draw_scene(&surf_cr, &current, None, None);
                        surf.flush();
                        st.static_cache_builds
                            .set(st.static_cache_builds.get().saturating_add(1));
                        *cache = Some((key, surf));
                    }
                } else {
                    st.static_cache_hits
                        .set(st.static_cache_hits.get().saturating_add(1));
                }
                if let Some((_, ref surf)) = *cache {
                    let _ = cr.save();
                    let inv = 1.0 / f64::from(scale_factor);
                    cr.scale(inv, inv);
                    let _ = cr.set_source_surface(surf, 0.0, 0.0);
                    let _ = cr.paint();
                    let _ = cr.restore();
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if !painted_cached {
                draw_scene(cr, &current, None, None);
            }

            let active_hit = st.hovered.borrow().clone().or_else(|| {
                let idx = st.focused_hit_idx.get()?;
                current
                    .hit_regions
                    .iter()
                    .filter(|h| h.can_collapse || h.link_target.is_some())
                    .nth(idx)
                    .cloned()
            });
            let (hl_fill, hl_border) = crate::platform::style::diagram_hover_colors(theme);
            if let Some(hit) = active_hit
                && (hit.can_collapse || hit.link_target.is_some())
            {
                let hl = DiagramHighlight {
                    rect: hit.rect,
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
                };
                draw_highlight(cr, &hl);
            }
        });
    }

    let key_ctrl = gtk4::EventControllerKey::new();
    {
        let weak = Rc::downgrade(&state);
        key_ctrl.connect_key_pressed(move |_, keyval, _, _| {
            let Some(st) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let interactive_hits: Vec<SceneHit> = st
                .scene
                .borrow()
                .hit_regions
                .iter()
                .filter(|h| h.can_collapse || h.link_target.is_some())
                .cloned()
                .collect();
            match keyval {
                gdk::Key::Right | gdk::Key::Down if !interactive_hits.is_empty() => {
                    let next = st
                        .focused_hit_idx
                        .get()
                        .map_or(0, |i| (i + 1) % interactive_hits.len());
                    st.focused_hit_idx.set(Some(next));
                    st.drawing.queue_draw();
                    glib::Propagation::Stop
                }
                gdk::Key::Left | gdk::Key::Up if !interactive_hits.is_empty() => {
                    let prev = st
                        .focused_hit_idx
                        .get()
                        .map_or(interactive_hits.len() - 1, |i| {
                            (i + interactive_hits.len() - 1) % interactive_hits.len()
                        });
                    st.focused_hit_idx.set(Some(prev));
                    st.drawing.queue_draw();
                    glib::Propagation::Stop
                }
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => {
                    let chosen = st
                        .focused_hit_idx
                        .get()
                        .and_then(|idx| interactive_hits.get(idx))
                        .or_else(|| interactive_hits.first())
                        .cloned();
                    if let Some(hit) = chosen {
                        if hit.can_collapse {
                            trigger_collapse_toggle(&st, &hit.node_id);
                        } else if let Some(target) = hit.link_target {
                            (st.callbacks.on_open_link)(target, hit.link_heading);
                        }
                    } else {
                        (st.callbacks.on_focus)(st.ordinal);
                    }
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
    }
    drawing.add_controller(key_ctrl);

    let motion = gtk4::EventControllerMotion::new();
    {
        let weak = Rc::downgrade(&state);
        motion.connect_motion(move |motion, x, y| {
            let Some(st) = weak.upgrade() else { return };
            let found = {
                let s = st.scene.borrow();
                hit_test(&s, x, y).cloned()
            };
            let ctrl = motion
                .current_event_state()
                .contains(gtk4::gdk::ModifierType::CONTROL_MASK);
            let pointer = found.as_ref().is_some_and(|hit| {
                if ctrl {
                    st.on_source.borrow().is_some() && hit.source_start < hit.source_end
                } else {
                    hit.can_collapse || hit.link_target.is_some()
                }
            });
            st.drawing
                .set_cursor_from_name(if pointer { Some("pointer") } else { None });
            if let Some(ref hit) = found {
                let tip = if let Some(ref target) = hit.link_target {
                    Some(crate::i18n::fmt1(
                        crate::i18n::Key::DiagramOpenNoteTooltip,
                        target,
                    ))
                } else if hit.can_collapse {
                    Some(
                        if hit.collapsed {
                            crate::i18n::tr(crate::i18n::Key::DiagramExpandTooltip)
                        } else {
                            crate::i18n::tr(crate::i18n::Key::DiagramCollapseTooltip)
                        }
                        .to_string(),
                    )
                } else {
                    None
                };
                st.drawing.set_tooltip_text(tip.as_deref());
            } else {
                st.drawing.set_tooltip_text(None);
            }
            let changed = match (&*st.hovered.borrow(), &found) {
                (None, None) => false,
                (Some(a), Some(b)) => a.node_id != b.node_id,
                _ => true,
            };
            if changed {
                *st.hovered.borrow_mut() = found;
                st.drawing.queue_draw();
            }
        });
    }
    {
        let weak = Rc::downgrade(&state);
        motion.connect_leave(move |_| {
            let Some(st) = weak.upgrade() else { return };
            st.drawing.set_cursor_from_name(None);
            st.drawing.set_tooltip_text(None);
            if st.hovered.borrow_mut().take().is_some() {
                st.drawing.queue_draw();
            }
        });
    }
    drawing.add_controller(motion);

    let click = gtk4::GestureClick::new();
    click.set_button(1);
    {
        let weak = Rc::downgrade(&state);
        click.connect_pressed(move |gesture, n_press, x, y| {
            // A-L19-5 / B-L19-4：节点折叠与图内双链严格限定 n_press == 1，
            // 且不在单击普通节点时直接跳源码，避免破坏阅读态双击语义。
            if n_press != 1 {
                return;
            }
            let Some(st) = weak.upgrade() else { return };
            let hit = {
                let s = st.scene.borrow();
                hit_test(&s, x, y).cloned()
            };
            let Some(hit) = hit else { return };
            if gesture
                .current_event_state()
                .contains(gtk4::gdk::ModifierType::CONTROL_MASK)
            {
                let callback = st.on_source.borrow().clone();
                if let Some(callback) = callback
                    && let Some((first, last)) = crate::window::source_nav::diagram_source_lines(
                        &st.source, st.mmd, st.ordinal, &hit,
                    )
                {
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                    callback(first, last);
                }
                return;
            }
            if hit.can_collapse {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                trigger_collapse_toggle(&st, &hit.node_id);
            } else if let Some(target) = hit.link_target {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                (st.callbacks.on_open_link)(target, hit.link_heading);
            }
        });
    }
    drawing.add_controller(click);

    // 悬停/固定微型工具栏：专注查看（Ctrl+Shift+D）与导出 SVG/PNG/PDF
    let tools = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    tools.add_css_class("hortus-diagram-tools");
    tools.set_halign(gtk4::Align::End);
    tools.set_valign(gtk4::Align::Start);
    tools.set_margin_top(10);
    tools.set_margin_end(10);

    let focus_btn = gtk4::Button::builder()
        .icon_name("view-fullscreen-symbolic")
        .tooltip_text(crate::i18n::tr(crate::i18n::Key::DiagramFocusBtnTooltip))
        .build();
    focus_btn.add_css_class("flat");
    focus_btn.add_css_class("circular");
    {
        let weak = Rc::downgrade(&state);
        focus_btn.connect_clicked(move |_| {
            if let Some(st) = weak.upgrade() {
                (st.callbacks.on_focus)(st.ordinal);
            }
        });
    }

    let export_popover = {
        let weak = Rc::downgrade(&state);
        build_export_popover(move |kind| {
            let Some(st) = weak.upgrade() else { return };
            let meta = DiagramExportMeta {
                note_path: st.note_path.clone(),
                ordinal: st.ordinal,
                scene: st.scene.borrow().clone(),
            };
            (st.callbacks.on_export)(kind, meta);
        })
    };

    let export_btn = gtk4::MenuButton::builder()
        .icon_name("document-save-symbolic")
        .tooltip_text(crate::i18n::tr(crate::i18n::Key::DiagramExportBtnTooltip))
        .popover(&export_popover)
        .build();
    export_btn.add_css_class("flat");
    export_btn.add_css_class("circular");

    tools.append(&focus_btn);
    tools.append(&export_btn);

    let canvas = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Automatic)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_width(false)
        .propagate_natural_height(true)
        .min_content_width(120)
        .hexpand(true)
        .halign(gtk4::Align::Fill)
        .child(&drawing)
        .build();
    canvas.add_css_class("hortus-diagram-canvas");
    crate::platform::viewport::install_vertical_scroll_passthrough(&canvas);
    let overlay = gtk4::Overlay::new();
    overlay.set_child(Some(&canvas));
    overlay.add_overlay(&tools);
    overlay.set_hexpand(true);
    overlay.set_halign(gtk4::Align::Fill);
    overlay.add_css_class("hortus-diagram-card");

    let card = DiagramCard {
        root: overlay.upcast(),
        canvas: Some(canvas),
        state: Some(state),
    };
    if (diagram_render_width(content_width) - initial_scene_w).abs() > 16.0 {
        card.relayout_to_width(content_width);
    }
    card
}

fn build_diagram_fallback_card(
    full_source: &str,
    start_byte: u64,
    end_byte: u64,
    reason: &str,
    _content_width: f64,
) -> gtk4::Widget {
    let snippet = full_source
        .get(start_byte as usize..end_byte as usize)
        .unwrap_or(full_source)
        .trim_end();
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    card.add_css_class("hortus-diagram-fallback");
    card.set_halign(gtk4::Align::Fill);
    card.set_hexpand(true);
    card.set_size_request(120, -1);

    let header = gtk4::Label::new(Some(reason));
    header.set_halign(gtk4::Align::Start);
    header.add_css_class("dim-label");
    header.add_css_class("caption");
    header.set_wrap(true);
    card.append(&header);

    let tv = gtk4::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .monospace(true)
        .build();
    tv.buffer().set_text(snippet);
    tv.add_css_class("hortus-fallback-code");
    card.append(&tv);
    card.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn l18_f36_diagram_card_collapse_persists_across_relayout_and_shrinks_width() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l18_f36_diagram_card_collapse_persists_across_relayout_and_shrinks_width",
            || {
                let engine = DiagramEngine::new().expect("diagram engine");
                let source_str = concat!(
                    "mindmap\n",
                    "  root((Architecture))\n",
                    "    BranchA\n",
                    "      LeafA1\n",
                    "      LeafA2\n",
                    "    BranchB\n",
                    "      LeafB1\n",
                    "      LeafB2\n",
                    "    BranchC\n",
                    "      LeafC1\n",
                    "      LeafC2\n",
                );
                let source: Arc<str> = Arc::from(source_str);
                let initial_scene = render_block_with_engine(
                    &engine,
                    source_str,
                    true,
                    diagram_render_width(760.0),
                    &[],
                    DiagramIdentity {
                        document: "f36.mmd".into(),
                        block: 1,
                        revision: 1,
                        dark: false,
                        font_generation: 0,
                        request_generation: 1,
                    },
                    None,
                )
                .expect("render initial mindmap");
                let collapsible_id = initial_scene
                    .hit_regions
                    .iter()
                    .find(|h| h.can_collapse)
                    .map(|h| h.node_id.clone())
                    .expect("mindmap should expose at least one collapsible node");

                let collapsed_log: Rc<RefCell<Vec<Vec<String>>>> =
                    Rc::new(RefCell::new(Vec::new()));
                let scene_updates: Rc<Cell<u32>> = Rc::new(Cell::new(0));
                let callbacks = DiagramCallbacks {
                    on_collapse_changed: {
                        let log = Rc::clone(&collapsed_log);
                        Rc::new(move |_ord, collapsed, _scene| {
                            log.borrow_mut().push(collapsed);
                        })
                    },
                    on_scene_updated: {
                        let cnt = Rc::clone(&scene_updates);
                        Rc::new(move |_ord, _scene| {
                            cnt.set(cnt.get() + 1);
                        })
                    },
                    on_open_link: Rc::new(|_, _| {}),
                    on_focus: Rc::new(|_| {}),
                    on_export: Rc::new(|_, _| {}),
                };

                let card = build_diagram_card(
                    "f36.mmd".into(),
                    source,
                    true,
                    RenderedDiagram {
                        ordinal: 1,
                        source_start: 0,
                        source_end: source_str.len() as u64,
                        previous: initial_scene.previous.clone(),
                        scene: Some(initial_scene),
                        failure: None,
                        collapsed: Vec::new(),
                    },
                    engine,
                    callbacks,
                    760.0,
                );

                // 1. 折叠异步重绘期间立即触发 relayout_to_width，rerender_gen 被递增覆写后仍必须持久化折叠态
                assert!(card.toggle_collapse_node_for_test(&collapsible_id));
                card.relayout_to_width(340.0);

                let ctx = glib::MainContext::default();
                let deadline = Instant::now() + Duration::from_secs(5);
                while collapsed_log.borrow().is_empty() && Instant::now() < deadline {
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert_eq!(
                    collapsed_log.borrow().last().cloned(),
                    Some(vec![collapsible_id.clone()]),
                    "on_collapse_changed must still fire when relayout_to_width supersedes collapse rerender"
                );
                assert!(
                    (card.last_width_for_test() - diagram_render_width(340.0)).abs() < 0.5,
                    "last_width must shrink to target narrow width"
                );

                // 2. 窄窗状态下再次点击折叠/展开：cur_width 使用 last_width.max(160.0)，不再被旧宽画布锁死
                let wide_content_w = card.drawing_content_width_for_test();
                // 模拟旧宽 drawing_content_width 残留或先扩再缩场景：缩到 260px 后再展开
                card.relayout_to_width(260.0);
                let deadline2 = Instant::now() + Duration::from_secs(5);
                let prev_updates = scene_updates.get();
                while scene_updates.get() == prev_updates && Instant::now() < deadline2 {
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(5));
                }
                let prev_collapses = collapsed_log.borrow().len();
                assert!(card.toggle_collapse_node_for_test(&collapsible_id));
                let deadline3 = Instant::now() + Duration::from_secs(5);
                while collapsed_log.borrow().len() == prev_collapses && Instant::now() < deadline3 {
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert_eq!(
                    collapsed_log.borrow().last().cloned(),
                    Some(Vec::new()),
                    "second collapse toggle should expand back to empty collapsed list"
                );
                assert!(
                    card.scene_width_for_test() <= 320.0 && wide_content_w > 0,
                    "narrow collapse rerender must stay bounded to narrow last_width, got {}",
                    card.scene_width_for_test()
                );
            },
        );
    }

    #[test]
    fn l20a_mermaid_card_zero_chrome_and_no_outer_border() {
        assert_eq!(
            DIAGRAM_CARD_HORIZONTAL_CHROME, 0.0,
            "L20a 3.1: Mermaid card outer horizontal chrome must be 0.0px"
        );
        assert!(
            (diagram_render_width(920.0) - 920.0).abs() < 1e-6,
            "L20a 3.1: diagram render width must fill full column width without double-border shrinkage"
        );
        let css = crate::platform::style::BASE_CSS;
        let card_pos = css
            .find(".hortus-diagram-card {")
            .expect(".hortus-diagram-card CSS rule must exist");
        let card_rule_end = css[card_pos..].find('}').expect("closing brace") + card_pos;
        let card_rule = &css[card_pos..=card_rule_end];
        assert!(
            card_rule.contains("border: none;"),
            ".hortus-diagram-card must remove outer border to avoid double frame: {card_rule}"
        );
        assert!(
            card_rule.contains("padding: 0px;"),
            ".hortus-diagram-card must remove outer padding: {card_rule}"
        );
        assert!(
            card_rule.contains("background-color: transparent;"),
            ".hortus-diagram-card must use transparent outer container: {card_rule}"
        );
        eprintln!("PASS [non-skipped]: l20a_mermaid_card_zero_chrome_and_no_outer_border");
    }
}
