// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 自定义 GTK4 原生 `SymbolicPaintable` 符号（源码模式切换、Agent 权限盾牌与表格可视化编辑器图标）。

use gtk4::gdk;
use gtk4::glib;
use gtk4::graphene;
use gtk4::gsk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

const ICON_SIZE: i32 = 16;
const SHIELD_ICON_SIZE: i32 = 13;

/// 当 `Paintable::snapshot` 非符号回退或 `colors` 缺失/异常时，按当前主题返回高对比前景色。
fn fallback_symbolic_fg() -> gdk::RGBA {
    let ctx = crate::platform::style::ThemeContext::current();
    if ctx.is_dark {
        if ctx.high_contrast {
            gdk::RGBA::WHITE
        } else {
            gdk::RGBA::new(0.95, 0.96, 0.98, 1.0)
        }
    } else if ctx.high_contrast {
        gdk::RGBA::BLACK
    } else {
        gdk::RGBA::new(0.12, 0.13, 0.16, 0.92)
    }
}

/// 解析 GTK 传入的符号前景色：
/// - 若 `colors` 为空或全透明，回退到当前主题清晰前景色；
/// - 若处于深色模式（`StyleManager::is_dark()`）且外部用户 `gtk.css` 将未选中态按钮前景色压成近黑色
///   （相对亮度 `< 0.10`，在深色顶栏上会与背景融为一体），自动兜底回深色主题亮前景色并保留原透明度。
fn resolve_symbolic_fg(colors: &[gdk::RGBA]) -> gdk::RGBA {
    let Some(fg) = colors.first().copied() else {
        return fallback_symbolic_fg();
    };
    if fg.alpha() < 0.05 {
        return fallback_symbolic_fg();
    }
    let ctx = crate::platform::style::ThemeContext::current();
    if ctx.is_dark && crate::platform::style::relative_luminance(&fg) < 0.10 {
        let fallback = fallback_symbolic_fg();
        return gdk::RGBA::new(
            fallback.red(),
            fallback.green(),
            fallback.blue(),
            fg.alpha(),
        );
    }
    fg
}

/// 在控件映射期间订阅 `adw::StyleManager` 深浅色、高对比度与强调色变更，
/// 及时通知自定义 `SymbolicPaintable` 失效重绘；解映射时立即断开全部全局监听，避免泄漏。
fn bind_paintable_theme_invalidation<P: IsA<gdk::Paintable>>(
    widget: &impl IsA<gtk4::Widget>,
    paintable: &P,
) {
    let handlers: Rc<RefCell<Vec<glib::SignalHandlerId>>> = Rc::new(RefCell::new(Vec::new()));
    let handlers_map = Rc::clone(&handlers);
    let weak_paintable = paintable.downgrade();
    widget.connect_map(move |_| {
        if let Some(p) = weak_paintable.upgrade() {
            p.invalidate_contents();
        }
        if !adw::is_initialized() {
            return;
        }
        let mut slot = handlers_map.borrow_mut();
        if !slot.is_empty() {
            return;
        }
        let mgr = adw::StyleManager::default();
        let w1 = weak_paintable.clone();
        let h1 = mgr.connect_dark_notify(move |_| {
            if let Some(p) = w1.upgrade() {
                p.invalidate_contents();
            }
        });
        let w2 = weak_paintable.clone();
        let h2 = mgr.connect_high_contrast_notify(move |_| {
            if let Some(p) = w2.upgrade() {
                p.invalidate_contents();
            }
        });
        let w3 = weak_paintable.clone();
        let h3 = mgr.connect_accent_color_rgba_notify(move |_| {
            if let Some(p) = w3.upgrade() {
                p.invalidate_contents();
            }
        });
        slot.extend([h1, h2, h3]);
    });
    widget.connect_unmap(move |_| {
        let taken: Vec<_> = handlers.borrow_mut().drain(..).collect();
        if !taken.is_empty() && adw::is_initialized() {
            let mgr = adw::StyleManager::default();
            for id in taken {
                mgr.disconnect(id);
            }
        }
    });
}

fn draw_source_mode_icon(snapshot: &gdk::Snapshot, width: f64, height: f64, fg: gdk::RGBA) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let Some(snapshot) = snapshot.downcast_ref::<gtk4::Snapshot>() else {
        return;
    };
    snapshot.save();
    snapshot.scale((width / 16.0) as f32, (height / 16.0) as f32);

    let builder = gsk::PathBuilder::new();
    // 左尖括号 `<`
    builder.move_to(5.2, 4.2);
    builder.line_to(1.6, 8.0);
    builder.line_to(5.2, 11.8);

    // 右尖括号 `>`
    builder.move_to(10.8, 4.2);
    builder.line_to(14.4, 8.0);
    builder.line_to(10.8, 11.8);

    // 中间斜杠 `/`
    builder.move_to(9.4, 3.0);
    builder.line_to(6.6, 13.0);

    let path = builder.to_path();
    let stroke = gsk::Stroke::new(1.7);
    stroke.set_line_cap(gsk::LineCap::Round);
    stroke.set_line_join(gsk::LineJoin::Round);
    snapshot.append_stroke(&path, &stroke, &fg);
    snapshot.restore();
}

mod source_icon_imp {
    use super::*;

    #[derive(Default)]
    pub struct SourceModeSymbolicIcon;

    #[glib::object_subclass]
    impl ObjectSubclass for SourceModeSymbolicIcon {
        const NAME: &'static str = "HortusSourceModeSymbolicIcon";
        type Type = super::SourceModeSymbolicIcon;
        type Interfaces = (gdk::Paintable, gtk4::SymbolicPaintable);
    }

    impl ObjectImpl for SourceModeSymbolicIcon {}

    impl PaintableImpl for SourceModeSymbolicIcon {
        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::STATIC_SIZE
        }

        fn intrinsic_width(&self) -> i32 {
            ICON_SIZE
        }

        fn intrinsic_height(&self) -> i32 {
            ICON_SIZE
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            draw_source_mode_icon(snapshot, width, height, fallback_symbolic_fg());
        }
    }

    impl SymbolicPaintableImpl for SourceModeSymbolicIcon {
        fn snapshot_symbolic(
            &self,
            snapshot: &gdk::Snapshot,
            width: f64,
            height: f64,
            colors: &[gdk::RGBA],
        ) {
            let fg = resolve_symbolic_fg(colors);
            draw_source_mode_icon(snapshot, width, height, fg);
        }
    }
}

glib::wrapper! {
    pub struct SourceModeSymbolicIcon(ObjectSubclass<source_icon_imp::SourceModeSymbolicIcon>)
        @implements gdk::Paintable, gtk4::SymbolicPaintable;
}

impl Default for SourceModeSymbolicIcon {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceModeSymbolicIcon {
    pub fn new() -> Self {
        glib::Object::new()
    }
}

/// 创建顶栏“源码模式”切换按钮（原生 `</>` 矢量符号，绑定 `win.toggle-source-mode`）。
pub fn create_source_mode_toggle(tooltip: &str) -> gtk4::ToggleButton {
    let paintable = SourceModeSymbolicIcon::new();
    let image = gtk4::Image::from_paintable(Some(&paintable));
    image.set_pixel_size(ICON_SIZE);
    bind_paintable_theme_invalidation(&image, &paintable);
    let button = gtk4::ToggleButton::builder()
        .child(&image)
        .tooltip_text(tooltip)
        .action_name("win.toggle-source-mode")
        .visible(false)
        .build();
    button.add_css_class("flat");
    button.add_css_class("image-button");
    button.add_css_class("hortus-source-mode-toggle");
    button
}

fn draw_permission_shield_icon(snapshot: &gdk::Snapshot, width: f64, height: f64, fg: gdk::RGBA) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let Some(snapshot) = snapshot.downcast_ref::<gtk4::Snapshot>() else {
        return;
    };
    snapshot.save();
    snapshot.scale(
        (width / f64::from(SHIELD_ICON_SIZE)) as f32,
        (height / f64::from(SHIELD_ICON_SIZE)) as f32,
    );

    // 13×13 矢量盾牌外轮廓（不依赖系统图标主题名，自动跟随浅/深/强调/警告/高对比前景色）
    let shield_builder = gsk::PathBuilder::new();
    shield_builder.move_to(6.5, 1.3);
    shield_builder.line_to(11.1, 2.9);
    shield_builder.line_to(11.1, 6.2);
    shield_builder.cubic_to(11.1, 8.9, 9.0, 10.7, 6.5, 11.7);
    shield_builder.cubic_to(4.0, 10.7, 1.9, 8.9, 1.9, 6.2);
    shield_builder.line_to(1.9, 2.9);
    shield_builder.close();
    let shield_path = shield_builder.to_path();

    let outer_stroke = gsk::Stroke::new(1.35);
    outer_stroke.set_line_cap(gsk::LineCap::Round);
    outer_stroke.set_line_join(gsk::LineJoin::Round);
    snapshot.append_stroke(&shield_path, &outer_stroke, &fg);

    // 盾牌内部极简对勾，增强 13×13 尺寸下的权限语义辨识度
    let check_builder = gsk::PathBuilder::new();
    check_builder.move_to(4.4, 6.5);
    check_builder.line_to(5.9, 8.0);
    check_builder.line_to(8.8, 5.0);
    let check_path = check_builder.to_path();

    let inner_stroke = gsk::Stroke::new(1.25);
    inner_stroke.set_line_cap(gsk::LineCap::Round);
    inner_stroke.set_line_join(gsk::LineJoin::Round);
    snapshot.append_stroke(&check_path, &inner_stroke, &fg);

    snapshot.restore();
}

mod shield_icon_imp {
    use super::*;

    #[derive(Default)]
    pub struct PermissionShieldSymbolicIcon;

    #[glib::object_subclass]
    impl ObjectSubclass for PermissionShieldSymbolicIcon {
        const NAME: &'static str = "HortusPermissionShieldSymbolicIcon";
        type Type = super::PermissionShieldSymbolicIcon;
        type Interfaces = (gdk::Paintable, gtk4::SymbolicPaintable);
    }

    impl ObjectImpl for PermissionShieldSymbolicIcon {}

    impl PaintableImpl for PermissionShieldSymbolicIcon {
        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::STATIC_SIZE
        }

        fn intrinsic_width(&self) -> i32 {
            SHIELD_ICON_SIZE
        }

        fn intrinsic_height(&self) -> i32 {
            SHIELD_ICON_SIZE
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            draw_permission_shield_icon(snapshot, width, height, fallback_symbolic_fg());
        }
    }

    impl SymbolicPaintableImpl for PermissionShieldSymbolicIcon {
        fn snapshot_symbolic(
            &self,
            snapshot: &gdk::Snapshot,
            width: f64,
            height: f64,
            colors: &[gdk::RGBA],
        ) {
            let fg = resolve_symbolic_fg(colors);
            draw_permission_shield_icon(snapshot, width, height, fg);
        }
    }
}

glib::wrapper! {
    pub struct PermissionShieldSymbolicIcon(ObjectSubclass<shield_icon_imp::PermissionShieldSymbolicIcon>)
        @implements gdk::Paintable, gtk4::SymbolicPaintable;
}

impl Default for PermissionShieldSymbolicIcon {
    fn default() -> Self {
        Self::new()
    }
}

impl PermissionShieldSymbolicIcon {
    pub fn new() -> Self {
        glib::Object::new()
    }
}

/// 创建 Agent 底栏极窄态专用 13×13 原生矢量盾牌图标（零系统图标名依赖）。
pub fn create_permission_shield_image() -> gtk4::Image {
    let paintable = PermissionShieldSymbolicIcon::new();
    let image = gtk4::Image::from_paintable(Some(&paintable));
    image.set_pixel_size(SHIELD_ICON_SIZE);
    bind_paintable_theme_invalidation(&image, &paintable);
    image
}

/// 表格可视化编辑器操作条与菜单专属 16×16 原生 `SymbolicPaintable` 符号种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableIconKind {
    RowAbove,
    RowBelow,
    RowDelete,
    ColLeft,
    ColRight,
    ColDelete,
    AlignLeft,
    AlignCenter,
    AlignRight,
}

fn draw_table_action_icon(
    kind: TableIconKind,
    snapshot: &gdk::Snapshot,
    width: f64,
    height: f64,
    fg: gdk::RGBA,
) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let Some(snapshot) = snapshot.downcast_ref::<gtk4::Snapshot>() else {
        return;
    };
    let soft = gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), fg.alpha() * 0.35);

    snapshot.save();
    snapshot.scale((width / 16.0) as f32, (height / 16.0) as f32);

    let draw_plus = |cx: f32, cy: f32| {
        snapshot.append_color(&fg, &graphene::Rect::new(cx - 2.5, cy - 0.75, 5.0, 1.5));
        snapshot.append_color(&fg, &graphene::Rect::new(cx - 0.75, cy - 2.5, 1.5, 5.0));
    };
    let draw_minus = |cx: f32, cy: f32| {
        snapshot.append_color(&fg, &graphene::Rect::new(cx - 2.5, cy - 0.75, 5.0, 1.5));
    };

    match kind {
        TableIconKind::RowAbove => {
            draw_plus(8.0, 4.0);
            let row = gsk::RoundedRect::from_rect(graphene::Rect::new(1.5, 9.0, 13.0, 5.0), 1.5);
            snapshot.append_border(&row, &[1.5, 1.5, 1.5, 1.5], &[fg, fg, fg, fg]);
            snapshot.append_color(&soft, &graphene::Rect::new(3.0, 10.5, 10.0, 2.0));
        }
        TableIconKind::RowBelow => {
            let row = gsk::RoundedRect::from_rect(graphene::Rect::new(1.5, 2.0, 13.0, 5.0), 1.5);
            snapshot.append_border(&row, &[1.5, 1.5, 1.5, 1.5], &[fg, fg, fg, fg]);
            snapshot.append_color(&soft, &graphene::Rect::new(3.0, 3.5, 10.0, 2.0));
            draw_plus(8.0, 12.0);
        }
        TableIconKind::RowDelete => {
            let row = gsk::RoundedRect::from_rect(graphene::Rect::new(1.5, 2.5, 13.0, 5.0), 1.5);
            snapshot.append_border(&row, &[1.5, 1.5, 1.5, 1.5], &[fg, fg, fg, fg]);
            snapshot.append_color(&soft, &graphene::Rect::new(3.0, 4.0, 10.0, 2.0));
            draw_minus(8.0, 12.0);
        }
        TableIconKind::ColLeft => {
            draw_plus(4.0, 8.0);
            let col = gsk::RoundedRect::from_rect(graphene::Rect::new(9.0, 1.5, 5.0, 13.0), 1.5);
            snapshot.append_border(&col, &[1.5, 1.5, 1.5, 1.5], &[fg, fg, fg, fg]);
            snapshot.append_color(&soft, &graphene::Rect::new(10.5, 3.0, 2.0, 10.0));
        }
        TableIconKind::ColRight => {
            let col = gsk::RoundedRect::from_rect(graphene::Rect::new(2.0, 1.5, 5.0, 13.0), 1.5);
            snapshot.append_border(&col, &[1.5, 1.5, 1.5, 1.5], &[fg, fg, fg, fg]);
            snapshot.append_color(&soft, &graphene::Rect::new(3.5, 3.0, 2.0, 10.0));
            draw_plus(12.0, 8.0);
        }
        TableIconKind::ColDelete => {
            let col = gsk::RoundedRect::from_rect(graphene::Rect::new(2.5, 1.5, 5.0, 13.0), 1.5);
            snapshot.append_border(&col, &[1.5, 1.5, 1.5, 1.5], &[fg, fg, fg, fg]);
            snapshot.append_color(&soft, &graphene::Rect::new(4.0, 3.0, 2.0, 10.0));
            draw_minus(12.0, 8.0);
        }
        TableIconKind::AlignLeft => {
            for (y, w) in [(2.5f32, 12.0f32), (6.0, 8.0), (9.5, 11.0), (13.0, 7.0)] {
                snapshot.append_color(&fg, &graphene::Rect::new(2.0, y, w, 1.6));
            }
        }
        TableIconKind::AlignCenter => {
            for (y, w) in [(2.5f32, 12.0f32), (6.0, 8.0), (9.5, 11.0), (13.0, 7.0)] {
                let x = (16.0 - w) * 0.5;
                snapshot.append_color(&fg, &graphene::Rect::new(x, y, w, 1.6));
            }
        }
        TableIconKind::AlignRight => {
            for (y, w) in [(2.5f32, 12.0f32), (6.0, 8.0), (9.5, 11.0), (13.0, 7.0)] {
                let x = 14.0 - w;
                snapshot.append_color(&fg, &graphene::Rect::new(x, y, w, 1.6));
            }
        }
    }

    snapshot.restore();
}

mod table_icon_imp {
    use super::*;
    use std::cell::Cell;

    pub struct TableActionSymbolicIcon {
        pub kind: Cell<TableIconKind>,
    }

    impl Default for TableActionSymbolicIcon {
        fn default() -> Self {
            Self {
                kind: Cell::new(TableIconKind::RowBelow),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TableActionSymbolicIcon {
        const NAME: &'static str = "HortusTableActionSymbolicIcon";
        type Type = super::TableActionSymbolicIcon;
        type Interfaces = (gdk::Paintable, gtk4::SymbolicPaintable);
    }

    impl ObjectImpl for TableActionSymbolicIcon {}

    impl PaintableImpl for TableActionSymbolicIcon {
        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::STATIC_SIZE
        }

        fn intrinsic_width(&self) -> i32 {
            ICON_SIZE
        }

        fn intrinsic_height(&self) -> i32 {
            ICON_SIZE
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            draw_table_action_icon(
                self.kind.get(),
                snapshot,
                width,
                height,
                fallback_symbolic_fg(),
            );
        }
    }

    impl SymbolicPaintableImpl for TableActionSymbolicIcon {
        fn snapshot_symbolic(
            &self,
            snapshot: &gdk::Snapshot,
            width: f64,
            height: f64,
            colors: &[gdk::RGBA],
        ) {
            let fg = resolve_symbolic_fg(colors);
            draw_table_action_icon(self.kind.get(), snapshot, width, height, fg);
        }
    }
}

glib::wrapper! {
    pub struct TableActionSymbolicIcon(ObjectSubclass<table_icon_imp::TableActionSymbolicIcon>)
        @implements gdk::Paintable, gtk4::SymbolicPaintable;
}

impl TableActionSymbolicIcon {
    pub fn new(kind: TableIconKind) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().kind.set(kind);
        obj
    }
}

pub fn create_table_icon_image(kind: TableIconKind) -> gtk4::Image {
    let paintable = TableActionSymbolicIcon::new(kind);
    let image = gtk4::Image::from_paintable(Some(&paintable));
    image.set_pixel_size(ICON_SIZE);
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_mode_symbolic_icon_dimensions_and_toggle_widget() {
        crate::platform::style::run_on_gtk_test_thread(
            "source_mode_symbolic_icon_dimensions_and_toggle_widget",
            || {
                let icon = SourceModeSymbolicIcon::new();
                assert_eq!(icon.intrinsic_width(), 16);
                assert_eq!(icon.intrinsic_height(), 16);

                let toggle = create_source_mode_toggle("Source Mode");
                assert!(!toggle.is_active());
                assert!(toggle.has_css_class("image-button"));
                assert!(toggle.has_css_class("hortus-source-mode-toggle"));
                assert!(toggle.icon_name().is_none());
                let img = toggle
                    .child()
                    .and_downcast::<gtk4::Image>()
                    .expect("source toggle child should be gtk4::Image");
                assert_eq!(img.pixel_size(), 16);
                assert!(img.icon_name().is_none());
                assert!(img.paintable().is_some());

                // 验证 snapshot_symbolic 与 snapshot 兜底绘制路径不崩溃
                let snapshot = gtk4::Snapshot::new();
                let fg = gdk::RGBA::new(0.2, 0.2, 0.2, 1.0);
                icon.snapshot_symbolic(snapshot.upcast_ref::<gdk::Snapshot>(), 16.0, 16.0, &[fg]);
                icon.snapshot(snapshot.upcast_ref::<gdk::Snapshot>(), 16.0, 16.0);
                assert!(snapshot.to_node().is_some());
            },
        );
    }

    #[test]
    fn l30b_symbolic_fallback_and_dark_override_guard() {
        crate::platform::style::run_on_gtk_test_thread(
            "l30b_symbolic_fallback_and_dark_override_guard",
            || {
                let mgr = adw::StyleManager::default();
                let prev = mgr.color_scheme();

                // 浅色态：保留合法深色前景，兜底色为深色
                mgr.set_color_scheme(adw::ColorScheme::ForceLight);
                let light_fb = fallback_symbolic_fg();
                assert!(
                    crate::platform::style::relative_luminance(&light_fb) < 0.15,
                    "light fallback should stay dark: {light_fb:?}"
                );
                let light_input = gdk::RGBA::new(0.12, 0.14, 0.18, 0.9);
                assert_eq!(resolve_symbolic_fg(&[light_input]), light_input);
                assert_eq!(resolve_symbolic_fg(&[]), light_fb);

                // 深色态：兜底色为亮色；近黑/全透明覆写自动兜底为亮前景，合法强调色与亮前景原样保留
                mgr.set_color_scheme(adw::ColorScheme::ForceDark);
                let dark_fb = fallback_symbolic_fg();
                assert!(
                    crate::platform::style::relative_luminance(&dark_fb) > 0.80,
                    "dark fallback must be bright, never BLACK: {dark_fb:?}"
                );
                let bad_dark_override = gdk::RGBA::new(0.10, 0.10, 0.14, 0.85);
                let rescued = resolve_symbolic_fg(&[bad_dark_override]);
                assert!(
                    crate::platform::style::relative_luminance(&rescued) > 0.80,
                    "near-black foreground in dark mode must be rescued: {rescued:?}"
                );
                assert!((rescued.alpha() - 0.85).abs() < 0.01);

                let transparent = gdk::RGBA::new(1.0, 1.0, 1.0, 0.0);
                let rescued_alpha = resolve_symbolic_fg(&[transparent]);
                assert!(rescued_alpha.alpha() > 0.9);

                let dark_accent = gdk::RGBA::new(0.47, 0.68, 0.93, 1.0);
                assert_eq!(resolve_symbolic_fg(&[dark_accent]), dark_accent);

                mgr.set_color_scheme(prev);
            },
        );
    }

    #[test]
    fn l30b_permission_shield_symbolic_icon_dimensions_and_semantic_states() {
        crate::platform::style::run_on_gtk_test_thread(
            "l30b_permission_shield_symbolic_icon_dimensions_and_semantic_states",
            || {
                let shield = PermissionShieldSymbolicIcon::new();
                assert_eq!(shield.intrinsic_width(), SHIELD_ICON_SIZE);
                assert_eq!(shield.intrinsic_height(), SHIELD_ICON_SIZE);
                assert_eq!(shield.flags(), gdk::PaintableFlags::STATIC_SIZE);

                let img = create_permission_shield_image();
                assert_eq!(img.pixel_size(), SHIELD_ICON_SIZE);
                assert!(
                    img.icon_name().is_none(),
                    "permission shield must not depend on any system icon name"
                );
                assert!(img.paintable().is_some());

                // 覆盖浅色、深色、自动批准(@accent_color)、只读(@warning_color)与高对比前景色
                let samples = [
                    ("light", gdk::RGBA::new(0.14, 0.16, 0.20, 0.85)),
                    ("dark", gdk::RGBA::new(0.95, 0.96, 0.98, 0.90)),
                    ("auto_accent", gdk::RGBA::new(0.21, 0.52, 0.89, 1.0)),
                    ("readonly_warning", gdk::RGBA::new(0.90, 0.65, 0.04, 1.0)),
                    ("high_contrast", gdk::RGBA::WHITE),
                ];
                for (name, fg) in samples {
                    let snap = gtk4::Snapshot::new();
                    shield.snapshot_symbolic(
                        snap.upcast_ref::<gdk::Snapshot>(),
                        f64::from(SHIELD_ICON_SIZE),
                        f64::from(SHIELD_ICON_SIZE),
                        &[fg],
                    );
                    assert!(
                        snap.to_node().is_some(),
                        "permission shield must produce non-empty render node for {name}"
                    );
                }

                // 兜底非符号绘制同样产出有效节点
                let fallback_snap = gtk4::Snapshot::new();
                shield.snapshot(
                    fallback_snap.upcast_ref::<gdk::Snapshot>(),
                    f64::from(SHIELD_ICON_SIZE),
                    f64::from(SHIELD_ICON_SIZE),
                );
                assert!(fallback_snap.to_node().is_some());
            },
        );
    }
}
