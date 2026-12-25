// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 底部格式工具栏专属 16×16 原生 GSK `SymbolicPaintable` 矢量符号（与 `platform/icons.rs` 同源）。
//! 全部图标通过 `gsk::PathBuilder` / `gtk4::Snapshot` 矢量绘制并复用主题失效监听，
//! 自动跟随浅色、深色、高对比度、激活态与禁用态主题前景色。

use crate::platform::icons::{
    bind_paintable_theme_invalidation, fallback_symbolic_fg, resolve_symbolic_fg,
};
use crate::platform::style::with_alpha;
use gtk4::gdk;
use gtk4::glib;
use gtk4::graphene;
use gtk4::gsk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use hortus_ffi::MarkdownFormatAction;
use std::cell::Cell;

const ICON_SIZE: i32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FormatIconKind {
    Paragraph,
    Bold,
    Italic,
    Strikethrough,
    Highlight,
    InlineCode,
    InlineMath,
    Link,
    Wikilink,
    UnorderedList,
    OrderedList,
    TaskList,
    Blockquote,
    Callout,
    CodeBlock,
    BlockMath,
    Table,
    Diagram,
    HorizontalRule,
    More,
    ChevronDown,
}

impl FormatIconKind {
    pub fn for_action(action: MarkdownFormatAction) -> Self {
        match action {
            MarkdownFormatAction::Paragraph
            | MarkdownFormatAction::Heading1
            | MarkdownFormatAction::Heading2
            | MarkdownFormatAction::Heading3
            | MarkdownFormatAction::Heading4
            | MarkdownFormatAction::Heading5
            | MarkdownFormatAction::Heading6 => Self::Paragraph,
            MarkdownFormatAction::Bold => Self::Bold,
            MarkdownFormatAction::Italic => Self::Italic,
            MarkdownFormatAction::Strikethrough => Self::Strikethrough,
            MarkdownFormatAction::Highlight => Self::Highlight,
            MarkdownFormatAction::InlineCode => Self::InlineCode,
            MarkdownFormatAction::InlineMath => Self::InlineMath,
            MarkdownFormatAction::Link => Self::Link,
            MarkdownFormatAction::Wikilink => Self::Wikilink,
            MarkdownFormatAction::UnorderedList => Self::UnorderedList,
            MarkdownFormatAction::OrderedList => Self::OrderedList,
            MarkdownFormatAction::TaskList => Self::TaskList,
            MarkdownFormatAction::Blockquote => Self::Blockquote,
            MarkdownFormatAction::Callout => Self::Callout,
            MarkdownFormatAction::CodeBlock => Self::CodeBlock,
            MarkdownFormatAction::BlockMath => Self::BlockMath,
            MarkdownFormatAction::Table => Self::Table,
            MarkdownFormatAction::Diagram => Self::Diagram,
            MarkdownFormatAction::HorizontalRule => Self::HorizontalRule,
        }
    }
}

fn make_stroke(width: f32) -> gsk::Stroke {
    let stroke = gsk::Stroke::new(width);
    stroke.set_line_cap(gsk::LineCap::Round);
    stroke.set_line_join(gsk::LineJoin::Round);
    stroke
}

fn add_rounded_rect(builder: &gsk::PathBuilder, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let rr =
        gsk::RoundedRect::from_rect(graphene::Rect::new(x, y, w, h), r.min(w * 0.5).min(h * 0.5));
    builder.add_rounded_rect(&rr);
}

fn stroke_path(snapshot: &gtk4::Snapshot, builder: gsk::PathBuilder, width: f32, fg: &gdk::RGBA) {
    let path = builder.to_path();
    snapshot.append_stroke(&path, &make_stroke(width), fg);
}

fn fill_path(snapshot: &gtk4::Snapshot, builder: gsk::PathBuilder, fg: &gdk::RGBA) {
    let path = builder.to_path();
    snapshot.append_fill(&path, gsk::FillRule::Winding, fg);
}

fn fill_rounded_rect(
    snapshot: &gtk4::Snapshot,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    color: &gdk::RGBA,
) {
    let b = gsk::PathBuilder::new();
    add_rounded_rect(&b, x, y, w, h, r);
    fill_path(snapshot, b, color);
}

#[allow(clippy::too_many_arguments)]
fn stroke_rounded_rect(
    snapshot: &gtk4::Snapshot,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    stroke_w: f32,
    color: &gdk::RGBA,
) {
    let b = gsk::PathBuilder::new();
    add_rounded_rect(&b, x, y, w, h, r);
    stroke_path(snapshot, b, stroke_w, color);
}

#[allow(clippy::too_many_lines)]
fn draw_format_icon(
    kind: FormatIconKind,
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
    snapshot.save();
    snapshot.scale((width / 16.0) as f32, (height / 16.0) as f32);

    match kind {
        FormatIconKind::Paragraph => {
            let top = gsk::PathBuilder::new();
            top.move_to(3.2, 3.4);
            top.line_to(12.8, 3.4);
            top.move_to(8.0, 3.4);
            top.line_to(8.0, 12.8);
            stroke_path(snapshot, top, 1.65, &fg);

            let base = gsk::PathBuilder::new();
            base.move_to(5.8, 12.8);
            base.line_to(10.2, 12.8);
            stroke_path(snapshot, base, 1.4, &fg);
        }
        FormatIconKind::Bold => {
            let b = gsk::PathBuilder::new();
            b.move_to(4.2, 2.8);
            b.line_to(4.2, 13.2);
            b.move_to(4.2, 2.8);
            b.line_to(8.6, 2.8);
            b.cubic_to(11.4, 2.8, 11.4, 7.6, 8.6, 7.6);
            b.line_to(4.2, 7.6);
            b.line_to(9.2, 7.6);
            b.cubic_to(12.2, 7.6, 12.2, 13.2, 9.2, 13.2);
            b.line_to(4.2, 13.2);
            stroke_path(snapshot, b, 2.0, &fg);
        }
        FormatIconKind::Italic => {
            let b = gsk::PathBuilder::new();
            b.move_to(6.2, 3.0);
            b.line_to(11.6, 3.0);
            b.move_to(9.0, 3.0);
            b.line_to(6.8, 13.0);
            b.move_to(4.4, 13.0);
            b.line_to(9.8, 13.0);
            stroke_path(snapshot, b, 1.65, &fg);
        }
        FormatIconKind::Strikethrough => {
            let s = gsk::PathBuilder::new();
            s.move_to(11.2, 4.6);
            s.cubic_to(10.8, 3.0, 9.2, 2.5, 7.6, 2.6);
            s.cubic_to(5.5, 2.7, 4.6, 4.0, 5.0, 5.5);
            s.cubic_to(5.2, 6.2, 5.9, 6.8, 7.0, 7.2);
            s.move_to(9.3, 8.6);
            s.cubic_to(10.8, 9.2, 11.4, 10.3, 11.0, 11.6);
            s.cubic_to(10.5, 13.0, 8.9, 13.6, 7.2, 13.4);
            s.cubic_to(5.6, 13.2, 4.7, 12.3, 4.6, 11.2);
            stroke_path(snapshot, s, 1.55, &fg);

            let bar = gsk::PathBuilder::new();
            bar.move_to(2.2, 8.0);
            bar.line_to(13.8, 8.0);
            stroke_path(snapshot, bar, 1.65, &fg);
        }
        FormatIconKind::Highlight => {
            let soft = with_alpha(&fg, fg.alpha() * 0.28);
            fill_rounded_rect(snapshot, 2.0, 11.4, 12.0, 2.8, 1.0, &soft);

            let b = gsk::PathBuilder::new();
            b.move_to(4.2, 11.6);
            b.line_to(6.4, 9.4);
            b.line_to(11.6, 4.2);
            b.line_to(9.4, 2.0);
            b.line_to(4.2, 7.2);
            b.line_to(3.0, 10.4);
            b.close();
            b.move_to(6.0, 5.4);
            b.line_to(8.2, 7.6);
            stroke_path(snapshot, b, 1.45, &fg);
        }
        FormatIconKind::InlineCode => {
            let b = gsk::PathBuilder::new();
            b.move_to(6.0, 4.0);
            b.line_to(2.0, 8.0);
            b.line_to(6.0, 12.0);
            b.move_to(10.0, 4.0);
            b.line_to(14.0, 8.0);
            b.line_to(10.0, 12.0);
            stroke_path(snapshot, b, 1.6, &fg);
        }
        FormatIconKind::InlineMath => {
            let dollar = gsk::PathBuilder::new();
            dollar.move_to(4.6, 2.3);
            dollar.line_to(4.6, 13.7);
            dollar.move_to(6.6, 4.5);
            dollar.cubic_to(6.2, 3.4, 4.8, 3.2, 3.7, 3.7);
            dollar.cubic_to(2.5, 4.2, 2.5, 6.2, 4.0, 6.9);
            dollar.line_to(5.4, 7.6);
            dollar.cubic_to(6.9, 8.3, 6.8, 10.7, 5.4, 11.4);
            dollar.cubic_to(4.2, 12.0, 2.8, 11.5, 2.4, 10.4);
            stroke_path(snapshot, dollar, 1.35, &fg);

            let x = gsk::PathBuilder::new();
            x.move_to(9.2, 6.0);
            x.line_to(13.6, 11.8);
            x.move_to(13.6, 6.0);
            x.line_to(9.2, 11.8);
            stroke_path(snapshot, x, 1.55, &fg);
        }
        FormatIconKind::Link => {
            snapshot.save();
            snapshot.translate(&graphene::Point::new(8.0, 8.0));
            snapshot.rotate(-45.0);
            let b = gsk::PathBuilder::new();
            add_rounded_rect(&b, -6.4, -2.5, 6.0, 5.0, 2.4);
            add_rounded_rect(&b, 0.4, -2.5, 6.0, 5.0, 2.4);
            b.move_to(-2.2, 0.0);
            b.line_to(2.2, 0.0);
            stroke_path(snapshot, b, 1.55, &fg);
            snapshot.restore();
        }
        FormatIconKind::Wikilink => {
            let b = gsk::PathBuilder::new();
            b.move_to(4.2, 3.0);
            b.line_to(1.8, 3.0);
            b.line_to(1.8, 13.0);
            b.line_to(4.2, 13.0);
            b.move_to(7.0, 3.0);
            b.line_to(4.8, 3.0);
            b.line_to(4.8, 13.0);
            b.line_to(7.0, 13.0);
            b.move_to(9.0, 3.0);
            b.line_to(11.2, 3.0);
            b.line_to(11.2, 13.0);
            b.line_to(9.0, 13.0);
            b.move_to(11.8, 3.0);
            b.line_to(14.2, 3.0);
            b.line_to(14.2, 13.0);
            b.line_to(11.8, 13.0);
            stroke_path(snapshot, b, 1.45, &fg);
        }
        FormatIconKind::UnorderedList => {
            let dots = gsk::PathBuilder::new();
            let lines = gsk::PathBuilder::new();
            for y in [3.8f32, 8.0, 12.2] {
                dots.add_circle(&graphene::Point::new(2.8, y), 1.15);
                lines.move_to(6.2, y);
                lines.line_to(14.0, y);
            }
            fill_path(snapshot, dots, &fg);
            stroke_path(snapshot, lines, 1.55, &fg);
        }
        FormatIconKind::OrderedList => {
            let nums = gsk::PathBuilder::new();
            nums.move_to(2.8, 2.5);
            nums.line_to(2.8, 5.2);
            nums.move_to(1.9, 7.2);
            nums.line_to(3.8, 7.2);
            nums.line_to(1.9, 9.1);
            nums.line_to(3.8, 9.1);
            nums.move_to(1.9, 11.3);
            nums.line_to(3.7, 11.3);
            nums.line_to(2.6, 12.4);
            nums.line_to(3.8, 13.5);
            nums.line_to(1.9, 13.5);
            stroke_path(snapshot, nums, 1.4, &fg);

            let lines = gsk::PathBuilder::new();
            for y in [3.8f32, 8.0, 12.2] {
                lines.move_to(6.4, y);
                lines.line_to(14.0, y);
            }
            stroke_path(snapshot, lines, 1.55, &fg);
        }
        FormatIconKind::TaskList => {
            let b = gsk::PathBuilder::new();
            add_rounded_rect(&b, 1.6, 2.2, 4.6, 4.6, 1.0);
            b.move_to(2.7, 4.6);
            b.line_to(3.7, 5.6);
            b.line_to(5.4, 3.4);
            add_rounded_rect(&b, 1.6, 9.2, 4.6, 4.6, 1.0);
            stroke_path(snapshot, b, 1.4, &fg);

            let lines = gsk::PathBuilder::new();
            lines.move_to(8.4, 4.5);
            lines.line_to(14.2, 4.5);
            lines.move_to(8.4, 11.5);
            lines.line_to(14.2, 11.5);
            stroke_path(snapshot, lines, 1.55, &fg);
        }
        FormatIconKind::Blockquote => {
            fill_rounded_rect(snapshot, 2.0, 2.6, 2.2, 10.8, 1.0, &fg);
            let lines = gsk::PathBuilder::new();
            lines.move_to(6.6, 4.2);
            lines.line_to(13.8, 4.2);
            lines.move_to(6.6, 8.0);
            lines.line_to(13.8, 8.0);
            lines.move_to(6.6, 11.8);
            lines.line_to(11.4, 11.8);
            stroke_path(snapshot, lines, 1.55, &fg);
        }
        FormatIconKind::Callout => {
            let soft = with_alpha(&fg, fg.alpha() * 0.14);
            fill_rounded_rect(snapshot, 2.0, 2.4, 12.0, 11.2, 2.2, &soft);
            stroke_rounded_rect(snapshot, 2.0, 2.4, 12.0, 11.2, 2.2, 1.35, &fg);
            fill_rounded_rect(snapshot, 2.0, 2.4, 2.4, 11.2, 1.2, &fg);

            let dot = gsk::PathBuilder::new();
            dot.add_circle(&graphene::Point::new(6.8, 5.6), 0.9);
            fill_path(snapshot, dot, &fg);

            let lines = gsk::PathBuilder::new();
            lines.move_to(6.8, 7.6);
            lines.line_to(6.8, 10.8);
            lines.move_to(9.4, 6.2);
            lines.line_to(12.2, 6.2);
            lines.move_to(9.4, 9.8);
            lines.line_to(11.6, 9.8);
            stroke_path(snapshot, lines, 1.4, &fg);
        }
        FormatIconKind::CodeBlock => {
            let soft = with_alpha(&fg, fg.alpha() * 0.12);
            fill_rounded_rect(snapshot, 1.6, 2.2, 12.8, 11.6, 2.2, &soft);
            stroke_rounded_rect(snapshot, 1.6, 2.2, 12.8, 11.6, 2.2, 1.35, &fg);

            let b = gsk::PathBuilder::new();
            b.move_to(5.8, 5.8);
            b.line_to(3.8, 8.0);
            b.line_to(5.8, 10.2);
            b.move_to(10.2, 5.8);
            b.line_to(12.2, 8.0);
            b.line_to(10.2, 10.2);
            b.move_to(8.8, 5.0);
            b.line_to(7.2, 11.0);
            stroke_path(snapshot, b, 1.35, &fg);
        }
        FormatIconKind::BlockMath => {
            let b = gsk::PathBuilder::new();
            b.move_to(12.4, 3.8);
            b.line_to(12.4, 2.8);
            b.line_to(3.6, 2.8);
            b.line_to(8.6, 8.0);
            b.line_to(3.6, 13.2);
            b.line_to(12.4, 13.2);
            b.line_to(12.4, 12.2);
            stroke_path(snapshot, b, 1.65, &fg);
        }
        FormatIconKind::Table => {
            let soft = with_alpha(&fg, fg.alpha() * 0.22);
            fill_rounded_rect(snapshot, 1.8, 2.4, 12.4, 3.6, 1.4, &soft);

            let b = gsk::PathBuilder::new();
            add_rounded_rect(&b, 1.8, 2.4, 12.4, 11.2, 1.8);
            b.move_to(1.8, 6.0);
            b.line_to(14.2, 6.0);
            b.move_to(1.8, 9.8);
            b.line_to(14.2, 9.8);
            b.move_to(6.0, 2.4);
            b.line_to(6.0, 13.6);
            b.move_to(10.2, 2.4);
            b.line_to(10.2, 13.6);
            stroke_path(snapshot, b, 1.35, &fg);
        }
        FormatIconKind::Diagram => {
            let b = gsk::PathBuilder::new();
            add_rounded_rect(&b, 5.2, 1.8, 5.6, 3.6, 1.0);
            add_rounded_rect(&b, 1.6, 10.6, 5.0, 3.6, 1.0);
            add_rounded_rect(&b, 9.4, 10.6, 5.0, 3.6, 1.0);
            b.move_to(8.0, 5.4);
            b.line_to(8.0, 8.0);
            b.move_to(4.1, 8.0);
            b.line_to(11.9, 8.0);
            b.move_to(4.1, 8.0);
            b.line_to(4.1, 10.6);
            b.move_to(11.9, 8.0);
            b.line_to(11.9, 10.6);
            stroke_path(snapshot, b, 1.35, &fg);
        }
        FormatIconKind::HorizontalRule => {
            let soft = with_alpha(&fg, fg.alpha() * 0.36);
            let ctx = gsk::PathBuilder::new();
            ctx.move_to(4.0, 4.0);
            ctx.line_to(12.0, 4.0);
            ctx.move_to(4.0, 12.0);
            ctx.line_to(10.0, 12.0);
            stroke_path(snapshot, ctx, 1.35, &soft);

            let bar = gsk::PathBuilder::new();
            bar.move_to(1.8, 8.0);
            bar.line_to(14.2, 8.0);
            stroke_path(snapshot, bar, 1.9, &fg);
        }
        FormatIconKind::More => {
            let dots = gsk::PathBuilder::new();
            for x in [3.4f32, 8.0, 12.6] {
                dots.add_circle(&graphene::Point::new(x, 8.0), 1.35);
            }
            fill_path(snapshot, dots, &fg);
        }
        FormatIconKind::ChevronDown => {
            let b = gsk::PathBuilder::new();
            b.move_to(4.2, 6.2);
            b.line_to(8.0, 10.2);
            b.line_to(11.8, 6.2);
            stroke_path(snapshot, b, 1.65, &fg);
        }
    }

    snapshot.restore();
}

mod imp {
    use super::*;

    pub struct FormatActionSymbolicIcon {
        pub kind: Cell<FormatIconKind>,
        pub pixel_size: Cell<i32>,
    }

    impl Default for FormatActionSymbolicIcon {
        fn default() -> Self {
            Self {
                kind: Cell::new(FormatIconKind::Bold),
                pixel_size: Cell::new(ICON_SIZE),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FormatActionSymbolicIcon {
        const NAME: &'static str = "HortusFormatActionSymbolicIcon";
        type Type = super::FormatActionSymbolicIcon;
        type Interfaces = (gdk::Paintable, gtk4::SymbolicPaintable);
    }

    impl ObjectImpl for FormatActionSymbolicIcon {}

    impl PaintableImpl for FormatActionSymbolicIcon {
        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::STATIC_SIZE
        }

        fn intrinsic_width(&self) -> i32 {
            self.pixel_size.get()
        }

        fn intrinsic_height(&self) -> i32 {
            self.pixel_size.get()
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            draw_format_icon(
                self.kind.get(),
                snapshot,
                width,
                height,
                fallback_symbolic_fg(),
            );
        }
    }

    impl SymbolicPaintableImpl for FormatActionSymbolicIcon {
        fn snapshot_symbolic(
            &self,
            snapshot: &gdk::Snapshot,
            width: f64,
            height: f64,
            colors: &[gdk::RGBA],
        ) {
            let fg = resolve_symbolic_fg(colors);
            draw_format_icon(self.kind.get(), snapshot, width, height, fg);
        }
    }
}

glib::wrapper! {
    pub struct FormatActionSymbolicIcon(ObjectSubclass<imp::FormatActionSymbolicIcon>)
        @implements gdk::Paintable, gtk4::SymbolicPaintable;
}

impl FormatActionSymbolicIcon {
    pub fn new(kind: FormatIconKind) -> Self {
        Self::with_size(kind, ICON_SIZE)
    }

    pub fn with_size(kind: FormatIconKind, pixel_size: i32) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().kind.set(kind);
        obj.imp().pixel_size.set(pixel_size.max(8));
        obj
    }
}

pub fn create_format_icon_image(kind: FormatIconKind) -> gtk4::Image {
    create_format_icon_image_sized(kind, ICON_SIZE)
}

pub fn create_format_icon_image_sized(kind: FormatIconKind, pixel_size: i32) -> gtk4::Image {
    let paintable = FormatActionSymbolicIcon::with_size(kind, pixel_size);
    let image = gtk4::Image::from_paintable(Some(&paintable));
    image.set_pixel_size(pixel_size);
    bind_paintable_theme_invalidation(&image, &paintable);
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_symbolic_icons_render_all_kinds_cleanly() {
        crate::platform::style::run_on_gtk_test_thread(
            "format_symbolic_icons_render_all_kinds_cleanly",
            || {
                let all_kinds = [
                    FormatIconKind::Paragraph,
                    FormatIconKind::Bold,
                    FormatIconKind::Italic,
                    FormatIconKind::Strikethrough,
                    FormatIconKind::Highlight,
                    FormatIconKind::InlineCode,
                    FormatIconKind::InlineMath,
                    FormatIconKind::Link,
                    FormatIconKind::Wikilink,
                    FormatIconKind::UnorderedList,
                    FormatIconKind::OrderedList,
                    FormatIconKind::TaskList,
                    FormatIconKind::Blockquote,
                    FormatIconKind::Callout,
                    FormatIconKind::CodeBlock,
                    FormatIconKind::BlockMath,
                    FormatIconKind::Table,
                    FormatIconKind::Diagram,
                    FormatIconKind::HorizontalRule,
                    FormatIconKind::More,
                    FormatIconKind::ChevronDown,
                ];
                let fg = gdk::RGBA::new(0.18, 0.22, 0.28, 1.0);
                for kind in all_kinds {
                    let icon = FormatActionSymbolicIcon::new(kind);
                    assert_eq!(icon.intrinsic_width(), 16);
                    assert_eq!(icon.intrinsic_height(), 16);
                    let snap = gtk4::Snapshot::new();
                    icon.snapshot_symbolic(snap.upcast_ref::<gdk::Snapshot>(), 16.0, 16.0, &[fg]);
                    assert!(
                        snap.to_node().is_some(),
                        "format icon {kind:?} must produce render node"
                    );
                }
            },
        );
    }
}
