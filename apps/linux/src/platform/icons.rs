// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 底栏开关专属 GTK4 原生 `SymbolicPaintable` 符号（与左右侧栏 symbolic 图标同族）。

use gtk4::gdk;
use gtk4::glib;
use gtk4::graphene;
use gtk4::gsk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;

const ICON_SIZE: i32 = 16;

fn draw_bottom_panel_icon(snapshot: &gdk::Snapshot, width: f64, height: f64, fg: gdk::RGBA) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let Some(snapshot) = snapshot.downcast_ref::<gtk4::Snapshot>() else {
        return;
    };

    snapshot.save();
    snapshot.scale((width / 16.0) as f32, (height / 16.0) as f32);

    // 外框：x ∈ [0, 16], y ∈ [1, 15]，外圆角 r = 3，边框宽 2px（内腔 x ∈ [2, 14], y ∈ [3, 13]，内圆角 r = 1）
    let outer = gsk::RoundedRect::from_rect(graphene::Rect::new(0.0, 1.0, 16.0, 14.0), 3.0);
    snapshot.append_border(&outer, &[2.0, 2.0, 2.0, 2.0], &[fg, fg, fg, fg]);

    // 水平分隔线：x ∈ [2, 14], y ∈ [9, 10]（高 1px）
    snapshot.append_color(&fg, &graphene::Rect::new(2.0, 9.0, 12.0, 1.0));

    // 底部面板填充区：x ∈ [2, 14], y ∈ [10, 13]（底部两角圆角 r = 1，前景色 alpha * 0.35）
    let bottom_bounds = graphene::Rect::new(2.0, 10.0, 12.0, 3.0);
    let bottom_rounded = gsk::RoundedRect::new(
        bottom_bounds,
        graphene::Size::zero(),
        graphene::Size::zero(),
        graphene::Size::new(1.0, 1.0),
        graphene::Size::new(1.0, 1.0),
    );
    let fill = gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), fg.alpha() * 0.35);
    snapshot.push_rounded_clip(&bottom_rounded);
    snapshot.append_color(&fill, &bottom_bounds);
    snapshot.pop();

    snapshot.restore();
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct BottomPanelSymbolicIcon;

    #[glib::object_subclass]
    impl ObjectSubclass for BottomPanelSymbolicIcon {
        const NAME: &'static str = "HortusBottomPanelSymbolicIcon";
        type Type = super::BottomPanelSymbolicIcon;
        type Interfaces = (gdk::Paintable, gtk4::SymbolicPaintable);
    }

    impl ObjectImpl for BottomPanelSymbolicIcon {}

    impl PaintableImpl for BottomPanelSymbolicIcon {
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
            draw_bottom_panel_icon(snapshot, width, height, gdk::RGBA::BLACK);
        }
    }

    impl SymbolicPaintableImpl for BottomPanelSymbolicIcon {
        fn snapshot_symbolic(
            &self,
            snapshot: &gdk::Snapshot,
            width: f64,
            height: f64,
            colors: &[gdk::RGBA],
        ) {
            let fg = colors.first().copied().unwrap_or(gdk::RGBA::BLACK);
            draw_bottom_panel_icon(snapshot, width, height, fg);
        }
    }
}

glib::wrapper! {
    pub struct BottomPanelSymbolicIcon(ObjectSubclass<imp::BottomPanelSymbolicIcon>)
        @implements gdk::Paintable, gtk4::SymbolicPaintable;
}

impl Default for BottomPanelSymbolicIcon {
    fn default() -> Self {
        Self::new()
    }
}

impl BottomPanelSymbolicIcon {
    pub fn new() -> Self {
        glib::Object::new()
    }
}

/// 创建与左/右侧栏开关同族对齐的底部面板切换按钮。
pub fn create_bottom_panel_toggle(tooltip: &str) -> gtk4::ToggleButton {
    let paintable = BottomPanelSymbolicIcon::new();
    let image = gtk4::Image::from_paintable(Some(&paintable));
    image.set_pixel_size(ICON_SIZE);
    let button = gtk4::ToggleButton::builder()
        .child(&image)
        .tooltip_text(tooltip)
        .active(false)
        .build();
    button.add_css_class("image-button");
    button
}

fn draw_source_mode_icon(snapshot: &gdk::Snapshot, width: f64, height: f64, fg: gdk::RGBA) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let Some(snapshot) = snapshot.downcast_ref::<gtk4::Snapshot>() else {
        return;
    };
    let cr = snapshot.append_cairo(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32));
    let _ = cr.save();
    cr.scale(width / 16.0, height / 16.0);
    cr.set_source_rgba(
        f64::from(fg.red()),
        f64::from(fg.green()),
        f64::from(fg.blue()),
        f64::from(fg.alpha()),
    );
    cr.set_line_width(1.7);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);

    // 左尖括号 `<`
    cr.move_to(5.2, 4.2);
    cr.line_to(1.6, 8.0);
    cr.line_to(5.2, 11.8);
    let _ = cr.stroke();

    // 右尖括号 `>`
    cr.move_to(10.8, 4.2);
    cr.line_to(14.4, 8.0);
    cr.line_to(10.8, 11.8);
    let _ = cr.stroke();

    // 中间斜杠 `/`
    cr.move_to(9.4, 3.0);
    cr.line_to(6.6, 13.0);
    let _ = cr.stroke();

    let _ = cr.restore();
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
            draw_source_mode_icon(snapshot, width, height, gdk::RGBA::BLACK);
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
            let fg = colors.first().copied().unwrap_or(gdk::RGBA::BLACK);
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

/// 创建编辑态顶栏“源码模式”切换按钮（原生 `</>` 矢量符号，绑定 `win.toggle-source-mode`）。
pub fn create_source_mode_toggle(tooltip: &str) -> gtk4::ToggleButton {
    let paintable = SourceModeSymbolicIcon::new();
    let image = gtk4::Image::from_paintable(Some(&paintable));
    image.set_pixel_size(ICON_SIZE);
    let button = gtk4::ToggleButton::builder()
        .child(&image)
        .tooltip_text(tooltip)
        .action_name("win.toggle-source-mode")
        .visible(false)
        .build();
    button.add_css_class("flat");
    button.add_css_class("image-button");
    button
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
            draw_table_action_icon(self.kind.get(), snapshot, width, height, gdk::RGBA::BLACK);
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
            let fg = colors.first().copied().unwrap_or(gdk::RGBA::BLACK);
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
    fn bottom_panel_symbolic_icon_dimensions_and_toggle_widget() {
        crate::platform::style::run_on_gtk_test_thread(
            "bottom_panel_symbolic_icon_dimensions_and_toggle_widget",
            || {
                let icon = BottomPanelSymbolicIcon::new();
                assert_eq!(icon.intrinsic_width(), 16);
                assert_eq!(icon.intrinsic_height(), 16);

                let toggle = create_bottom_panel_toggle("Toggle Bottom Panel");
                assert!(!toggle.is_active());
                assert!(toggle.has_css_class("image-button"));
                assert!(toggle.icon_name().is_none());
                let img = toggle
                    .child()
                    .and_downcast::<gtk4::Image>()
                    .expect("bottom toggle child should be gtk4::Image");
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
}
