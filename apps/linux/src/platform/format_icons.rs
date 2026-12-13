// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 底部格式工具栏专属 16×16 原生 `SymbolicPaintable` 矢量符号（与 `platform/icons.rs` 同族）。
//! 全部图标以 Cairo 矢量绘制，自动跟随浅色、深色、高对比度、激活态与禁用态主题前景色。

use gtk4::cairo::{LineCap, LineJoin};
use gtk4::gdk;
use gtk4::glib;
use gtk4::graphene;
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

fn draw_rounded_rect(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5);
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -pi * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, pi * 0.5);
    cr.arc(x + r, y + h - r, r, pi * 0.5, pi);
    cr.arc(x + r, y + r, r, pi, pi * 1.5);
    cr.close_path();
}

fn set_rgba(cr: &gtk4::cairo::Context, fg: gdk::RGBA, alpha_mul: f64) {
    cr.set_source_rgba(
        f64::from(fg.red()),
        f64::from(fg.green()),
        f64::from(fg.blue()),
        f64::from(fg.alpha()) * alpha_mul,
    );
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
    let cr = snapshot.append_cairo(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32));
    let _ = cr.save();
    cr.scale(width / 16.0, height / 16.0);
    set_rgba(&cr, fg, 1.0);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);

    match kind {
        FormatIconKind::Paragraph => {
            // Crisp T body-text glyph
            cr.set_line_width(1.65);
            cr.move_to(3.2, 3.4);
            cr.line_to(12.8, 3.4);
            let _ = cr.stroke();
            cr.move_to(8.0, 3.4);
            cr.line_to(8.0, 12.8);
            let _ = cr.stroke();
            cr.set_line_width(1.4);
            cr.move_to(5.8, 12.8);
            cr.line_to(10.2, 12.8);
            let _ = cr.stroke();
        }
        FormatIconKind::Bold => {
            // Geometric bold B
            cr.set_line_width(2.0);
            cr.move_to(4.2, 2.8);
            cr.line_to(4.2, 13.2);
            let _ = cr.stroke();

            cr.move_to(4.2, 2.8);
            cr.line_to(8.6, 2.8);
            cr.curve_to(11.4, 2.8, 11.4, 7.6, 8.6, 7.6);
            cr.line_to(4.2, 7.6);
            let _ = cr.stroke();

            cr.move_to(4.2, 7.6);
            cr.line_to(9.2, 7.6);
            cr.curve_to(12.2, 7.6, 12.2, 13.2, 9.2, 13.2);
            cr.line_to(4.2, 13.2);
            let _ = cr.stroke();
        }
        FormatIconKind::Italic => {
            // Slanted I with clean top and bottom serifs
            cr.set_line_width(1.65);
            cr.move_to(6.2, 3.0);
            cr.line_to(11.6, 3.0);
            let _ = cr.stroke();

            cr.move_to(9.0, 3.0);
            cr.line_to(6.8, 13.0);
            let _ = cr.stroke();

            cr.move_to(4.4, 13.0);
            cr.line_to(9.8, 13.0);
            let _ = cr.stroke();
        }
        FormatIconKind::Strikethrough => {
            // S glyph crossed by crisp horizontal strike bar
            cr.set_line_width(1.55);
            cr.move_to(11.2, 4.6);
            cr.curve_to(10.8, 3.0, 9.2, 2.5, 7.6, 2.6);
            cr.curve_to(5.5, 2.7, 4.6, 4.0, 5.0, 5.5);
            cr.curve_to(5.2, 6.2, 5.9, 6.8, 7.0, 7.2);
            let _ = cr.stroke();

            cr.move_to(9.3, 8.6);
            cr.curve_to(10.8, 9.2, 11.4, 10.3, 11.0, 11.6);
            cr.curve_to(10.5, 13.0, 8.9, 13.6, 7.2, 13.4);
            cr.curve_to(5.6, 13.2, 4.7, 12.3, 4.6, 11.2);
            let _ = cr.stroke();

            cr.set_line_width(1.65);
            cr.move_to(2.2, 8.0);
            cr.line_to(13.8, 8.0);
            let _ = cr.stroke();
        }
        FormatIconKind::Highlight => {
            // Highlighter chisel marker + highlighted text strip
            set_rgba(&cr, fg, 0.28);
            draw_rounded_rect(&cr, 2.0, 11.4, 12.0, 2.8, 1.0);
            let _ = cr.fill();

            set_rgba(&cr, fg, 1.0);
            cr.set_line_width(1.45);
            cr.move_to(4.2, 11.6);
            cr.line_to(6.4, 9.4);
            cr.line_to(11.6, 4.2);
            cr.line_to(9.4, 2.0);
            cr.line_to(4.2, 7.2);
            cr.line_to(3.0, 10.4);
            cr.close_path();
            let _ = cr.stroke();

            cr.move_to(6.0, 5.4);
            cr.line_to(8.2, 7.6);
            let _ = cr.stroke();
        }
        FormatIconKind::InlineCode => {
            // Compact < > chevrons
            cr.set_line_width(1.6);
            cr.move_to(6.0, 4.0);
            cr.line_to(2.0, 8.0);
            cr.line_to(6.0, 12.0);
            let _ = cr.stroke();

            cr.move_to(10.0, 4.0);
            cr.line_to(14.0, 8.0);
            cr.line_to(10.0, 12.0);
            let _ = cr.stroke();
        }
        FormatIconKind::InlineMath => {
            // Crisp `$x$` representation: `$` on left + italic `x` on right
            cr.set_line_width(1.35);
            // Vertical bar of `$`
            cr.move_to(4.6, 2.3);
            cr.line_to(4.6, 13.7);
            let _ = cr.stroke();
            // S curve of `$`
            cr.move_to(6.6, 4.5);
            cr.curve_to(6.2, 3.4, 4.8, 3.2, 3.7, 3.7);
            cr.curve_to(2.5, 4.2, 2.5, 6.2, 4.0, 6.9);
            cr.line_to(5.4, 7.6);
            cr.curve_to(6.9, 8.3, 6.8, 10.7, 5.4, 11.4);
            cr.curve_to(4.2, 12.0, 2.8, 11.5, 2.4, 10.4);
            let _ = cr.stroke();

            // Slanted `x`
            cr.set_line_width(1.55);
            cr.move_to(9.2, 6.0);
            cr.line_to(13.6, 11.8);
            let _ = cr.stroke();
            cr.move_to(13.6, 6.0);
            cr.line_to(9.2, 11.8);
            let _ = cr.stroke();
        }
        FormatIconKind::Link => {
            // Interlocking diagonal chain link
            cr.set_line_width(1.55);
            let _ = cr.save();
            cr.translate(8.0, 8.0);
            cr.rotate(-std::f64::consts::FRAC_PI_4);
            draw_rounded_rect(&cr, -6.4, -2.5, 6.0, 5.0, 2.4);
            let _ = cr.stroke();
            draw_rounded_rect(&cr, 0.4, -2.5, 6.0, 5.0, 2.4);
            let _ = cr.stroke();
            cr.move_to(-2.2, 0.0);
            cr.line_to(2.2, 0.0);
            let _ = cr.stroke();
            let _ = cr.restore();
        }
        FormatIconKind::Wikilink => {
            // Crisp `[[ ]]` double square brackets
            cr.set_line_width(1.45);
            // Outer left `[`
            cr.move_to(4.2, 3.0);
            cr.line_to(1.8, 3.0);
            cr.line_to(1.8, 13.0);
            cr.line_to(4.2, 13.0);
            let _ = cr.stroke();
            // Inner left `[`
            cr.move_to(7.0, 3.0);
            cr.line_to(4.8, 3.0);
            cr.line_to(4.8, 13.0);
            cr.line_to(7.0, 13.0);
            let _ = cr.stroke();
            // Inner right `]`
            cr.move_to(9.0, 3.0);
            cr.line_to(11.2, 3.0);
            cr.line_to(11.2, 13.0);
            cr.line_to(9.0, 13.0);
            let _ = cr.stroke();
            // Outer right `]`
            cr.move_to(11.8, 3.0);
            cr.line_to(14.2, 3.0);
            cr.line_to(14.2, 13.0);
            cr.line_to(11.8, 13.0);
            let _ = cr.stroke();
        }
        FormatIconKind::UnorderedList => {
            cr.set_line_width(1.55);
            for y in [3.8, 8.0, 12.2] {
                cr.arc(2.8, y, 1.15, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
                cr.move_to(6.2, y);
                cr.line_to(14.0, y);
                let _ = cr.stroke();
            }
        }
        FormatIconKind::OrderedList => {
            cr.set_line_width(1.4);
            // 1
            cr.move_to(2.8, 2.5);
            cr.line_to(2.8, 5.2);
            let _ = cr.stroke();
            // 2
            cr.move_to(1.9, 7.2);
            cr.line_to(3.8, 7.2);
            cr.line_to(1.9, 9.1);
            cr.line_to(3.8, 9.1);
            let _ = cr.stroke();
            // 3
            cr.move_to(1.9, 11.3);
            cr.line_to(3.7, 11.3);
            cr.line_to(2.6, 12.4);
            cr.line_to(3.8, 13.5);
            cr.line_to(1.9, 13.5);
            let _ = cr.stroke();
            // Lines
            cr.set_line_width(1.55);
            for y in [3.8, 8.0, 12.2] {
                cr.move_to(6.4, y);
                cr.line_to(14.0, y);
                let _ = cr.stroke();
            }
        }
        FormatIconKind::TaskList => {
            // Checked box on top row + unchecked box on bottom row + lines
            cr.set_line_width(1.4);
            draw_rounded_rect(&cr, 1.6, 2.2, 4.6, 4.6, 1.0);
            let _ = cr.stroke();
            cr.move_to(2.7, 4.6);
            cr.line_to(3.7, 5.6);
            cr.line_to(5.4, 3.4);
            let _ = cr.stroke();

            draw_rounded_rect(&cr, 1.6, 9.2, 4.6, 4.6, 1.0);
            let _ = cr.stroke();

            cr.set_line_width(1.55);
            cr.move_to(8.4, 4.5);
            cr.line_to(14.2, 4.5);
            let _ = cr.stroke();
            cr.move_to(8.4, 11.5);
            cr.line_to(14.2, 11.5);
            let _ = cr.stroke();
        }
        FormatIconKind::Blockquote => {
            // Vertical bar on left + three quote lines
            draw_rounded_rect(&cr, 2.0, 2.6, 2.2, 10.8, 1.0);
            let _ = cr.fill();

            cr.set_line_width(1.55);
            cr.move_to(6.6, 4.2);
            cr.line_to(13.8, 4.2);
            let _ = cr.stroke();
            cr.move_to(6.6, 8.0);
            cr.line_to(13.8, 8.0);
            let _ = cr.stroke();
            cr.move_to(6.6, 11.8);
            cr.line_to(11.4, 11.8);
            let _ = cr.stroke();
        }
        FormatIconKind::Callout => {
            // Rounded card with stronger left accent bar and info dot/lines
            set_rgba(&cr, fg, 0.14);
            draw_rounded_rect(&cr, 2.0, 2.4, 12.0, 11.2, 2.2);
            let _ = cr.fill();

            set_rgba(&cr, fg, 1.0);
            cr.set_line_width(1.35);
            draw_rounded_rect(&cr, 2.0, 2.4, 12.0, 11.2, 2.2);
            let _ = cr.stroke();

            draw_rounded_rect(&cr, 2.0, 2.4, 2.4, 11.2, 1.2);
            let _ = cr.fill();

            // Info dot + line
            cr.arc(6.8, 5.6, 0.9, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
            cr.set_line_width(1.4);
            cr.move_to(6.8, 7.6);
            cr.line_to(6.8, 10.8);
            let _ = cr.stroke();
            cr.move_to(9.4, 6.2);
            cr.line_to(12.2, 6.2);
            let _ = cr.stroke();
            cr.move_to(9.4, 9.8);
            cr.line_to(11.6, 9.8);
            let _ = cr.stroke();
        }
        FormatIconKind::CodeBlock => {
            // Rounded code frame with subtle `</>` inside
            set_rgba(&cr, fg, 0.12);
            draw_rounded_rect(&cr, 1.6, 2.2, 12.8, 11.6, 2.2);
            let _ = cr.fill();

            set_rgba(&cr, fg, 1.0);
            cr.set_line_width(1.35);
            draw_rounded_rect(&cr, 1.6, 2.2, 12.8, 11.6, 2.2);
            let _ = cr.stroke();

            cr.set_line_width(1.35);
            cr.move_to(5.8, 5.8);
            cr.line_to(3.8, 8.0);
            cr.line_to(5.8, 10.2);
            let _ = cr.stroke();

            cr.move_to(10.2, 5.8);
            cr.line_to(12.2, 8.0);
            cr.line_to(10.2, 10.2);
            let _ = cr.stroke();

            cr.move_to(8.8, 5.0);
            cr.line_to(7.2, 11.0);
            let _ = cr.stroke();
        }
        FormatIconKind::BlockMath => {
            // Crisp mathematical Sigma `∑`
            cr.set_line_width(1.65);
            cr.move_to(12.4, 3.8);
            cr.line_to(12.4, 2.8);
            cr.line_to(3.6, 2.8);
            cr.line_to(8.6, 8.0);
            cr.line_to(3.6, 13.2);
            cr.line_to(12.4, 13.2);
            cr.line_to(12.4, 12.2);
            let _ = cr.stroke();
        }
        FormatIconKind::Table => {
            // Rounded 3×3 table grid with shaded header row
            set_rgba(&cr, fg, 0.22);
            draw_rounded_rect(&cr, 1.8, 2.4, 12.4, 3.6, 1.4);
            let _ = cr.fill();

            set_rgba(&cr, fg, 1.0);
            cr.set_line_width(1.35);
            draw_rounded_rect(&cr, 1.8, 2.4, 12.4, 11.2, 1.8);
            let _ = cr.stroke();

            cr.move_to(1.8, 6.0);
            cr.line_to(14.2, 6.0);
            let _ = cr.stroke();
            cr.move_to(1.8, 9.8);
            cr.line_to(14.2, 9.8);
            let _ = cr.stroke();
            cr.move_to(6.0, 2.4);
            cr.line_to(6.0, 13.6);
            let _ = cr.stroke();
            cr.move_to(10.2, 2.4);
            cr.line_to(10.2, 13.6);
            let _ = cr.stroke();
        }
        FormatIconKind::Diagram => {
            // Clean 3-node flowchart: top root node branching to two bottom nodes
            cr.set_line_width(1.35);
            draw_rounded_rect(&cr, 5.2, 1.8, 5.6, 3.6, 1.0);
            let _ = cr.stroke();
            draw_rounded_rect(&cr, 1.6, 10.6, 5.0, 3.6, 1.0);
            let _ = cr.stroke();
            draw_rounded_rect(&cr, 9.4, 10.6, 5.0, 3.6, 1.0);
            let _ = cr.stroke();

            cr.move_to(8.0, 5.4);
            cr.line_to(8.0, 8.0);
            let _ = cr.stroke();
            cr.move_to(4.1, 8.0);
            cr.line_to(11.9, 8.0);
            let _ = cr.stroke();
            cr.move_to(4.1, 8.0);
            cr.line_to(4.1, 10.6);
            let _ = cr.stroke();
            cr.move_to(11.9, 8.0);
            cr.line_to(11.9, 10.6);
            let _ = cr.stroke();
        }
        FormatIconKind::HorizontalRule => {
            // Strong centered divider line with subtle paragraph context bars above and below
            set_rgba(&cr, fg, 0.36);
            cr.set_line_width(1.35);
            cr.move_to(4.0, 4.0);
            cr.line_to(12.0, 4.0);
            let _ = cr.stroke();
            cr.move_to(4.0, 12.0);
            cr.line_to(10.0, 12.0);
            let _ = cr.stroke();

            set_rgba(&cr, fg, 1.0);
            cr.set_line_width(1.9);
            cr.move_to(1.8, 8.0);
            cr.line_to(14.2, 8.0);
            let _ = cr.stroke();
        }
        FormatIconKind::More => {
            for x in [3.4, 8.0, 12.6] {
                cr.arc(x, 8.0, 1.35, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            }
        }
        FormatIconKind::ChevronDown => {
            cr.set_line_width(1.65);
            cr.move_to(4.2, 6.2);
            cr.line_to(8.0, 10.2);
            cr.line_to(11.8, 6.2);
            let _ = cr.stroke();
        }
    }

    let _ = cr.restore();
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
            draw_format_icon(self.kind.get(), snapshot, width, height, gdk::RGBA::BLACK);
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
            let fg = colors.first().copied().unwrap_or(gdk::RGBA::BLACK);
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
