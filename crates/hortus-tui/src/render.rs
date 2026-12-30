// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless Ratatui renderer, Kitty virtual-cell projection, and single-row statusline.

use crate::i18n::{Key, Lang, tr};
use crate::layout::{
    ImagePlacement, RowKind, SpanStyle, VisualLayout, VisualRow, display_width, grapheme_width,
};
use crate::protocol::{
    Proto, encode_image_upload, encode_osc66_heading, encode_placeholder_slice,
    encode_virtual_placement, image_id_fg, placeholder_symbol, placement_id_underline,
};
use crate::session::{DocSession, Mode};
use crate::theme::Palette;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};
use ratatui_core::terminal::Frame;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug)]
pub struct Osc66Run {
    pub screen_row: u16,
    pub screen_col: u16,
    pub scale: u8,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct VisibleSlice {
    pub placement_idx: usize,
    pub image_id: u32,
    pub placement_id: u32,
    pub screen_x: u16,
    pub screen_y: u16,
    pub img_row_start: usize,
    pub img_row_end: usize,
    pub cols: u16,
}

#[derive(Clone, Debug, Default)]
pub struct UploadedImages {
    data: std::collections::HashSet<u32>,
    placements: std::collections::HashSet<(u32, u32, u16, u16)>,
}

impl UploadedImages {
    pub fn image_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.data.iter().copied()
    }
}

#[derive(Clone, Debug, Default)]
pub struct RenderOverlay {
    pub visible_slices: Vec<VisibleSlice>,
    pub osc66_runs: Vec<Osc66Run>,
    pub content_origin_x: u16,
    pub content_width: u16,
    pub viewport_rows: u16,
    pub cursor_screen: Option<(u16, u16)>,
}

impl RenderOverlay {
    /// Produces the protocol byte stream for visible images and `OSC 66` headings.
    ///
    /// Returns an empty string in `Proto::Ascii` mode (`0` bytes of graphics escapes).
    pub fn encode_protocol_stream(
        &self,
        layout: &VisualLayout,
        proto: Proto,
        palette: &Palette,
        uploaded: &mut UploadedImages,
    ) -> String {
        if proto != Proto::Kitty {
            return String::new();
        }
        let mut out = String::new();
        for slice in &self.visible_slices {
            let Some(placement) = layout.placements.get(slice.placement_idx) else {
                continue;
            };
            if uploaded.data.insert(placement.image_id) {
                out.push_str(&encode_image_upload(
                    placement.image_id,
                    &placement.image.png,
                ));
            }
            let placement_key = (
                placement.image_id,
                placement.placement_id,
                placement.cols,
                placement.rows,
            );
            if uploaded.placements.insert(placement_key) {
                out.push_str(&encode_virtual_placement(
                    placement.image_id,
                    placement.placement_id,
                    placement.cols,
                    placement.rows,
                ));
            }
            out.push_str(&encode_placeholder_slice(
                placement.image_id,
                placement.placement_id,
                slice.screen_x,
                slice.screen_y,
                slice.img_row_start,
                slice.img_row_end,
                0,
                slice.cols as usize,
            ));
        }
        for run in &self.osc66_runs {
            out.push_str(&encode_osc66_heading(
                run.scale,
                &run.text,
                run.screen_row,
                run.screen_col,
                palette.heading_fg,
                palette.doc_bg,
                palette.ansi,
            ));
        }
        out
    }
}

#[derive(Default)]
pub struct FileSwitcherState {
    pub open: bool,
    pub query: String,
    pub selected: usize,
}

impl FileSwitcherState {
    pub fn filtered_indices(&self, files: &[String]) -> Vec<usize> {
        let q = self.query.trim().to_ascii_lowercase();
        files
            .iter()
            .enumerate()
            .filter(|(_, name)| q.is_empty() || name.to_ascii_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect()
    }
}

pub fn content_geometry(area: Rect) -> (u16, u16, u16) {
    let viewport_rows = area.height.saturating_sub(1);
    let max_content = area.width.saturating_sub(4).max(20);
    let content_w = max_content.min(84);
    let origin_x = area.x + area.width.saturating_sub(content_w) / 2;
    (origin_x, content_w, viewport_rows)
}

#[allow(clippy::too_many_arguments)]
pub fn render_frame(
    frame: &mut Frame<'_>,
    session: &DocSession,
    layout: &VisualLayout,
    palette: &Palette,
    lang: Lang,
    proto: Proto,
    toast: Option<&str>,
    switcher: &FileSwitcherState,
) -> RenderOverlay {
    let area = frame.area();
    let buf = frame.buffer_mut();
    let (origin_x, content_w, viewport_rows) = content_geometry(area);

    // Fill entire canvas uniformly with doc_bg (zero borders).
    fill_rect(buf, area, palette.doc_bg_color());

    let mut overlay = RenderOverlay {
        content_origin_x: origin_x,
        content_width: content_w,
        viewport_rows,
        ..RenderOverlay::default()
    };

    if session.open_path.is_none() {
        let msg = tr(lang, Key::EmptyFolder);
        let msg_w = display_width(msg) as u16;
        let x = area.x + area.width.saturating_sub(msg_w) / 2;
        let y = area.y + viewport_rows / 2;
        put_str(
            buf,
            x,
            y,
            area.right(),
            msg,
            Style::default()
                .fg(palette.ink_muted_color())
                .bg(palette.doc_bg_color()),
        );
    } else {
        let top = session.scroll_row;
        let end = (top + viewport_rows as usize).min(layout.total_rows());
        let mut block_slice_ranges: std::collections::BTreeMap<usize, (u16, usize, usize)> =
            std::collections::BTreeMap::new();

        for (screen_dy, vrow_idx) in (top..end).enumerate() {
            let screen_y = area.y + screen_dy as u16;
            let row = &layout.rows[vrow_idx];
            render_row(
                buf,
                row,
                screen_y,
                origin_x,
                content_w,
                area.right(),
                layout,
                palette,
                proto,
                &mut overlay,
                &mut block_slice_ranges,
            );
        }

        for (placement_idx, (screen_y, img_row_start, img_row_end)) in block_slice_ranges {
            let placement = &layout.placements[placement_idx];
            overlay.visible_slices.push(VisibleSlice {
                placement_idx,
                image_id: placement.image_id,
                placement_id: placement.placement_id,
                screen_x: origin_x + placement.col_start as u16,
                screen_y,
                img_row_start,
                img_row_end,
                cols: placement.cols,
            });
        }

        if session.mode != Mode::Read {
            let cv = layout.source_to_visual(session.cursor);
            if cv.vrow >= top && cv.vrow < end {
                let cx = (origin_x + cv.col as u16).min(area.right().saturating_sub(1));
                let cy = area.y + (cv.vrow - top) as u16;
                overlay.cursor_screen = Some((cx, cy));
            }
        }
    }

    if switcher.open && session.is_folder() {
        render_file_switcher(buf, area, session, switcher, palette, lang);
    }

    render_statusline(buf, area, session, palette, lang, toast);
    overlay
}

#[allow(clippy::too_many_arguments)]
fn render_row(
    buf: &mut Buffer,
    row: &VisualRow,
    screen_y: u16,
    origin_x: u16,
    content_w: u16,
    area_right: u16,
    layout: &VisualLayout,
    palette: &Palette,
    proto: Proto,
    overlay: &mut RenderOverlay,
    block_slice_ranges: &mut std::collections::BTreeMap<usize, (u16, usize, usize)>,
) {
    let right_limit = (origin_x + content_w).min(area_right);
    match &row.kind {
        RowKind::Spacer | RowKind::ScaledHeadingContinuation => {}
        RowKind::ScaledHeading { text, level } => {
            let style = Style::default()
                .fg(palette.heading_fg_color())
                .bg(palette.doc_bg_color())
                .add_modifier(Modifier::BOLD);
            put_str(buf, origin_x, screen_y, right_limit, text, style);
            if proto.supports_osc66() && *level == 1 {
                overlay.osc66_runs.push(Osc66Run {
                    screen_row: screen_y,
                    screen_col: origin_x,
                    scale: 2,
                    text: text.clone(),
                });
            }
        }
        RowKind::DrawerCaption { left, right } => {
            fill_band(
                buf,
                origin_x,
                screen_y,
                content_w,
                palette.mantle_bg_color(),
            );
            let muted = Style::default()
                .fg(palette.ink_muted_color())
                .bg(palette.mantle_bg_color());
            put_str(buf, origin_x + 1, screen_y, right_limit, left, muted);
            let rw = display_width(right) as u16;
            if right_limit > origin_x + rw + 2 {
                put_str(
                    buf,
                    right_limit - rw - 1,
                    screen_y,
                    right_limit,
                    right,
                    muted,
                );
            }
        }
        RowKind::FrontmatterSummary { summary } => {
            let style = Style::default()
                .fg(palette.ink_muted_color())
                .bg(palette.doc_bg_color());
            put_str(buf, origin_x, screen_y, right_limit, summary, style);
        }
        RowKind::ImageSlice {
            placement_idx,
            img_row,
        } => {
            if proto.supports_images()
                && let Some(placement) = layout.placements.get(*placement_idx)
            {
                let start_x = origin_x + placement.col_start as u16;
                write_placeholder_row(
                    buf,
                    start_x,
                    screen_y,
                    right_limit,
                    placement,
                    *img_row,
                    palette,
                );
                block_slice_ranges
                    .entry(*placement_idx)
                    .and_modify(|entry| {
                        entry.2 = entry.2.max(*img_row + 1);
                    })
                    .or_insert((screen_y, *img_row, *img_row + 1));
            }
        }
        RowKind::CodeSurface { lang } => {
            fill_band(
                buf,
                origin_x,
                screen_y,
                content_w,
                palette.mantle_bg_color(),
            );
            let mut x = origin_x + 1;
            let code_right = if let Some(tag) = lang {
                let tw = display_width(tag) as u16;
                if right_limit > origin_x + tw + 8 {
                    right_limit.saturating_sub(tw + 2)
                } else {
                    right_limit.saturating_sub(1)
                }
            } else {
                right_limit.saturating_sub(1)
            };
            for span in &row.spans {
                let st = style_for(span.style, palette.mantle_bg_color(), palette);
                x = put_str(buf, x, screen_y, code_right, &span.text, st);
            }
            if let Some(tag) = lang {
                let tw = display_width(tag) as u16;
                if right_limit > origin_x + tw + 2 && x + 1 < right_limit - tw {
                    put_str(
                        buf,
                        right_limit - tw - 1,
                        screen_y,
                        right_limit,
                        tag,
                        Style::default()
                            .fg(palette.ink_muted_color())
                            .bg(palette.mantle_bg_color()),
                    );
                }
            }
        }
        RowKind::TableRow { is_header } => {
            let mut x = origin_x + row.indent_cols as u16;
            for span in &row.spans {
                let bg = if span.style.focused_cell {
                    palette.focus_bg_color()
                } else {
                    palette.doc_bg_color()
                };
                let mut st = Style::default().fg(palette.ink_primary_color()).bg(bg);
                if *is_header || span.style.bold {
                    st = st.add_modifier(Modifier::BOLD);
                }
                x = put_str(buf, x, screen_y, right_limit, &span.text, st);
            }
        }
        RowKind::TableRule => {
            let mut x = origin_x + row.indent_cols as u16;
            let st = Style::default()
                .fg(palette.rule_strong_color())
                .bg(palette.doc_bg_color());
            for span in &row.spans {
                x = put_str(buf, x, screen_y, right_limit, &span.text, st);
            }
        }
        RowKind::AsciiDiagram => {
            fill_band(
                buf,
                origin_x,
                screen_y,
                content_w,
                palette.mantle_bg_color(),
            );
            let mut x = origin_x + 1;
            for span in &row.spans {
                let st = Style::default()
                    .fg(palette.ink_secondary_color())
                    .bg(palette.mantle_bg_color());
                x = put_str(
                    buf,
                    x,
                    screen_y,
                    right_limit.saturating_sub(1),
                    &span.text,
                    st,
                );
            }
        }
        RowKind::AsciiMath => {
            let mut x = origin_x + row.indent_cols as u16;
            for span in &row.spans {
                let st = Style::default()
                    .fg(palette.math_fg_color())
                    .bg(palette.doc_bg_color());
                x = put_str(buf, x, screen_y, right_limit, &span.text, st);
            }
        }
        RowKind::Text => {
            let row_bg = if row.in_drawer {
                palette.mantle_bg_color()
            } else if row.in_active_line {
                palette.focus_bg_color()
            } else {
                palette.doc_bg_color()
            };
            if row.in_drawer || row.in_active_line {
                fill_band(buf, origin_x, screen_y, content_w, row_bg);
            }
            let mut x = origin_x + row.indent_cols as u16;
            if row.in_drawer {
                x = x.saturating_add(1);
            }
            for span in &row.spans {
                if let Some(placement_idx) = span.inline_image_idx
                    && proto.supports_images()
                    && let Some(placement) = layout.placements.get(placement_idx)
                {
                    write_placeholder_row(buf, x, screen_y, right_limit, placement, 0, palette);
                    overlay.visible_slices.push(VisibleSlice {
                        placement_idx,
                        image_id: placement.image_id,
                        placement_id: placement.placement_id,
                        screen_x: x,
                        screen_y,
                        img_row_start: 0,
                        img_row_end: 1,
                        cols: placement.cols,
                    });
                    x = x.saturating_add(placement.cols);
                } else {
                    let st = style_for(span.style, row_bg, palette);
                    x = put_str(buf, x, screen_y, right_limit, &span.text, st);
                }
            }
        }
    }
}

fn write_placeholder_row(
    buf: &mut Buffer,
    start_x: u16,
    screen_y: u16,
    right_limit: u16,
    placement: &ImagePlacement,
    img_row: usize,
    palette: &Palette,
) {
    let fg = image_id_fg(placement.image_id);
    let ul = placement_id_underline(placement.placement_id);
    let bg = palette.doc_bg_color();
    for c in 0..placement.cols as usize {
        let x = start_x.saturating_add(c as u16);
        if x >= right_limit {
            break;
        }
        let symbol = placeholder_symbol(placement.image_id, img_row, c);
        if let Some(cell) = buf.cell_mut((x, screen_y)) {
            cell.set_symbol(&symbol);
            cell.set_style(Style::default().fg(fg).bg(bg).underline_color(ul));
        }
    }
}

fn render_statusline(
    buf: &mut Buffer,
    area: Rect,
    session: &DocSession,
    palette: &Palette,
    lang: Lang,
    toast: Option<&str>,
) {
    if area.height == 0 {
        return;
    }
    let y = area.bottom() - 1;
    let bar_rect = Rect::new(area.x, y, area.width, 1);
    fill_rect(buf, bar_rect, palette.bar_bg_color());

    let mode_label = match session.mode {
        Mode::Read => tr(lang, Key::ModeRead),
        Mode::Edit => tr(lang, Key::ModeEdit),
        Mode::Source => tr(lang, Key::ModeSource),
    };
    let badge = format!(" {mode_label} ");
    let badge_style = Style::default()
        .fg(palette.accent_on_fill_color())
        .bg(palette.accent_fill_color())
        .add_modifier(Modifier::BOLD);
    let mut left_x = put_str(buf, area.x, y, area.right(), &badge, badge_style);

    let bar_fg = Style::default()
        .fg(palette.ink_primary_color())
        .bg(palette.bar_bg_color());
    let bar_muted = Style::default()
        .fg(palette.ink_muted_color())
        .bg(palette.bar_bg_color());

    if !session.display_name.is_empty() {
        left_x = put_str(
            buf,
            left_x + 2,
            y,
            area.right(),
            &session.display_name,
            bar_fg,
        );
    }
    if session.dirty {
        left_x = put_str(
            buf,
            left_x + 1,
            y,
            area.right(),
            tr(lang, Key::StatusModified),
            Style::default()
                .fg(palette.accent_color())
                .bg(palette.bar_bg_color()),
        );
    }
    if let Some(msg) = toast.filter(|m| !m.is_empty()) {
        put_str(buf, left_x + 2, y, area.right(), msg, bar_muted);
    }

    let (line_1, col_1) = session.cursor_1based_display();
    let enc = tr(lang, Key::EncodingUtf8);
    let right_text = format!("{}  {}  {line_1}:{col_1} ", palette.slug, enc);
    let right_w = display_width(&right_text) as u16;
    if area.width > right_w + 4 {
        put_str(
            buf,
            area.right() - right_w,
            y,
            area.right(),
            &right_text,
            bar_muted,
        );
    }
}

fn render_file_switcher(
    buf: &mut Buffer,
    area: Rect,
    session: &DocSession,
    switcher: &FileSwitcherState,
    palette: &Palette,
    lang: Lang,
) {
    let w = area.width.saturating_sub(8).clamp(24, 60);
    let h = area.height.saturating_sub(6).clamp(6, 14);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 4;
    let rect = Rect::new(x, y, w, h);
    fill_rect(buf, rect, palette.mantle_bg_color());

    let head = tr(lang, Key::FileSwitcherTitle);
    let hint = tr(lang, Key::FileSwitcherHint);
    let muted = Style::default()
        .fg(palette.ink_muted_color())
        .bg(palette.mantle_bg_color());
    let primary = Style::default()
        .fg(palette.ink_primary_color())
        .bg(palette.mantle_bg_color());
    put_str(
        buf,
        x + 2,
        y + 1,
        rect.right() - 2,
        head,
        primary.add_modifier(Modifier::BOLD),
    );
    let hw = display_width(hint) as u16;
    if rect.width > hw + 6 {
        put_str(
            buf,
            rect.right() - hw - 2,
            y + 1,
            rect.right() - 2,
            hint,
            muted,
        );
    }
    let prompt = format!("> {}", switcher.query);
    put_str(
        buf,
        x + 2,
        y + 2,
        rect.right() - 2,
        &prompt,
        Style::default()
            .fg(palette.accent_color())
            .bg(palette.mantle_bg_color()),
    );

    let files = session.folder_files();
    let hits = switcher.filtered_indices(files);
    if hits.is_empty() {
        put_str(
            buf,
            x + 2,
            y + 4,
            rect.right() - 2,
            tr(lang, Key::FileSwitcherEmpty),
            muted,
        );
        return;
    }
    let list_rows = h.saturating_sub(5) as usize;
    let start = switcher
        .selected
        .saturating_sub(list_rows.saturating_sub(1));
    for (dy, idx) in hits.iter().skip(start).take(list_rows).enumerate() {
        let ry = y + 4 + dy as u16;
        let selected = start + dy == switcher.selected;
        let bg = if selected {
            palette.active_row_bg_color()
        } else {
            palette.mantle_bg_color()
        };
        if selected {
            fill_band(buf, x, ry, w, bg);
        }
        let fg = if selected {
            palette.ink_primary_color()
        } else {
            palette.ink_secondary_color()
        };
        put_str(
            buf,
            x + 2,
            ry,
            rect.right() - 2,
            &files[*idx],
            Style::default().fg(fg).bg(bg),
        );
    }
}

fn style_for(span: SpanStyle, bg: ratatui_core::style::Color, palette: &Palette) -> Style {
    let mut style = Style::default().bg(bg);
    let mut fg = palette.ink_primary_color();
    let mut mods = Modifier::empty();

    if span.frontmatter || span.marker {
        fg = palette.ink_muted_color();
    }
    if span.code_block {
        fg = palette.ink_primary_color();
    }
    if let Some(syn) = span.syntax {
        fg = palette.syntax_color(syn);
    }
    if span.focused_cell {
        style = style.bg(palette.focus_bg_color());
    }
    if span.inline_code {
        fg = palette.inline_code_fg_color();
        style = style.bg(palette.code_chip_bg_color());
    }
    if span.wiki_link {
        fg = palette.link_fg_color();
        mods |= Modifier::UNDERLINED;
    }
    if span.inline_math {
        fg = palette.math_fg_color();
    }
    if span.highlight {
        style = style.bg(palette.active_row_bg_color());
    }
    if span.heading > 0 {
        fg = if span.marker {
            palette.ink_muted_color()
        } else {
            palette.heading_fg_color()
        };
        mods |= Modifier::BOLD;
    }
    if span.bold {
        mods |= Modifier::BOLD;
    }
    if span.italic {
        mods |= Modifier::ITALIC;
    }
    if span.strike {
        mods |= Modifier::CROSSED_OUT;
    }
    if span.error {
        fg = palette.err_fg_color();
    }
    style.fg(fg).add_modifier(mods)
}

fn fill_rect(buf: &mut Buffer, rect: Rect, bg: ratatui_core::style::Color) {
    for y in rect.y..rect.bottom() {
        for x in rect.x..rect.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(" ");
                cell.set_bg(bg);
            }
        }
    }
}

fn fill_band(buf: &mut Buffer, x: u16, y: u16, width: u16, bg: ratatui_core::style::Color) {
    let right = x.saturating_add(width);
    for col in x..right {
        if let Some(cell) = buf.cell_mut((col, y)) {
            cell.set_bg(bg);
        }
    }
}

fn put_str(
    buf: &mut Buffer,
    start_x: u16,
    y: u16,
    right_limit: u16,
    text: &str,
    style: Style,
) -> u16 {
    let mut x = start_x;
    for g in text.graphemes(true) {
        let w = grapheme_width(g) as u16;
        if w == 0 {
            continue;
        }
        if x.saturating_add(w) > right_limit {
            break;
        }
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_symbol(g);
            cell.set_style(style);
        }
        for pad in 1..w {
            if let Some(cell) = buf.cell_mut((x + pad, y)) {
                cell.set_symbol(" ");
                cell.set_style(style);
            }
        }
        x = x.saturating_add(w);
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{LayoutParams, build_visual_layout};
    use crate::protocol::PLACEHOLDER_CHAR;
    use crate::raster::Rasterizer;
    use crate::session::{DocSession, SourcePos};
    use crate::theme::CATPPUCCIN_MOCHA;
    use ratatui_core::backend::TestBackend;
    use ratatui_core::terminal::Terminal;

    #[test]
    fn ascii_mode_emits_zero_graphics_escapes_and_kitty_clips_on_scroll() {
        let md = "# Title\n\n```mermaid\nflowchart LR\n  A[Start] --> B[Mid]\n  B --> C[End]\n```\n\n$$L(\\theta) = \\sum_{i=1}^n w_i$$\n";
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.md");
        std::fs::write(&file, md).unwrap();

        // 1. ASCII mode
        let session = DocSession::open(&file, Some(Mode::Read)).unwrap();
        let mut raster = Rasterizer::new();
        let lyt_ascii = build_visual_layout(LayoutParams {
            text: &session.text(),
            mode: session.mode,
            proto: Proto::Ascii,
            lang: Lang::Zh,
            cursor: SourcePos::default(),
            is_mmd: false,
            syntax_lang: None,
            pending_table_space: None,
            content_width: 80,
            diagram_drawer_collapsed: None,
            palette: &CATPPUCCIN_MOCHA,
            rasterizer: &mut raster,
        });
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let mut overlay_ascii = RenderOverlay::default();
        term.draw(|f| {
            overlay_ascii = render_frame(
                f,
                &session,
                &lyt_ascii,
                &CATPPUCCIN_MOCHA,
                Lang::Zh,
                Proto::Ascii,
                None,
                &FileSwitcherState::default(),
            );
        })
        .unwrap();
        let mut uploaded = UploadedImages::default();
        let stream_ascii = overlay_ascii.encode_protocol_stream(
            &lyt_ascii,
            Proto::Ascii,
            &CATPPUCCIN_MOCHA,
            &mut uploaded,
        );
        assert!(
            stream_ascii.is_empty(),
            "ASCII mode must emit 0 graphics bytes"
        );
        let buf = term.backend().buffer();
        let mut buf_text = String::new();
        for y in buf.area().y..buf.area().bottom() {
            let mut x = buf.area().x;
            while x < buf.area().right() {
                let sym = buf.cell((x, y)).map_or(" ", |c| c.symbol());
                if sym.starts_with(PLACEHOLDER_CHAR) {
                    buf_text.push(PLACEHOLDER_CHAR);
                    x += 1;
                } else {
                    buf_text.push_str(sym);
                    x += grapheme_width(sym).max(1) as u16;
                }
            }
        }
        assert!(!buf_text.contains(PLACEHOLDER_CHAR));
        assert!(!buf_text.contains("\x1b_G"));
        assert!(!buf_text.contains("\x1b]66;"));
        assert!(buf_text.contains("阅读"));
        assert!(buf_text.contains("catppuccin_mocha  UTF-8  "));
        assert!(!buf_text.contains("纯字符"));

        // 2. Kitty mode with partial scroll clipping
        let mut session_kitty = DocSession::open(&file, Some(Mode::Read)).unwrap();
        let lyt_kitty = build_visual_layout(LayoutParams {
            text: &session_kitty.text(),
            mode: session_kitty.mode,
            proto: Proto::Kitty,
            lang: Lang::Zh,
            cursor: SourcePos::default(),
            is_mmd: false,
            syntax_lang: None,
            pending_table_space: None,
            content_width: 80,
            diagram_drawer_collapsed: None,
            palette: &CATPPUCCIN_MOCHA,
            rasterizer: &mut raster,
        });
        let mermaid_p = lyt_kitty
            .placements
            .iter()
            .find(|p| p.kind == crate::layout::PlacementKind::Mermaid)
            .expect("mermaid placement");
        let crop_rows = (mermaid_p.rows as usize / 2).max(1);
        session_kitty.scroll_row = mermaid_p.vrow_start + crop_rows;
        let mut term_k = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let mut overlay_k = RenderOverlay::default();
        term_k
            .draw(|f| {
                overlay_k = render_frame(
                    f,
                    &session_kitty,
                    &lyt_kitty,
                    &CATPPUCCIN_MOCHA,
                    Lang::Zh,
                    Proto::Kitty,
                    None,
                    &FileSwitcherState::default(),
                );
            })
            .unwrap();
        let sliced = overlay_k
            .visible_slices
            .iter()
            .find(|s| s.image_id == mermaid_p.image_id)
            .expect("clipped mermaid slice visible");
        assert_eq!(sliced.img_row_start, crop_rows);
        assert!(sliced.img_row_end <= mermaid_p.rows as usize);
        let stream_k = overlay_k.encode_protocol_stream(
            &lyt_kitty,
            Proto::Kitty,
            &CATPPUCCIN_MOCHA,
            &mut uploaded,
        );
        assert!(stream_k.contains("U=1"));
        assert!(stream_k.contains(PLACEHOLDER_CHAR));
    }

    #[test]
    fn repeated_images_upload_once_and_emit_each_placement() {
        let md = "\
$x^2+1$

$y$

$x^2+1$

```mermaid
flowchart LR
  A[Shared] --> B[Formula]
```

```mermaid
flowchart LR
  A[Shared] --> B[Formula]
```
";
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("repeat.md");
        std::fs::write(&file, md).unwrap();
        let session = DocSession::open(&file, Some(Mode::Read)).unwrap();
        let mut raster = Rasterizer::new();
        let layout = build_visual_layout(LayoutParams {
            text: &session.text(),
            mode: session.mode,
            proto: Proto::Kitty,
            lang: Lang::Zh,
            cursor: SourcePos::default(),
            is_mmd: false,
            syntax_lang: None,
            pending_table_space: None,
            content_width: 80,
            diagram_drawer_collapsed: None,
            palette: &CATPPUCCIN_MOCHA,
            rasterizer: &mut raster,
        });

        let inline_count = layout
            .placements
            .iter()
            .filter(|p| p.kind == crate::layout::PlacementKind::InlineMath)
            .count();
        assert_eq!(inline_count, 3, "expected three inline placements");
        let repeated_inline: Vec<_> = layout
            .placements
            .iter()
            .filter(|p| p.kind == crate::layout::PlacementKind::InlineMath && p.label == "x^2+1")
            .collect();
        assert_eq!(repeated_inline.len(), 2);
        assert_eq!(repeated_inline[0].image_id, repeated_inline[1].image_id);
        assert_ne!(
            repeated_inline[0].placement_id,
            repeated_inline[1].placement_id
        );

        let diagrams: Vec<_> = layout
            .placements
            .iter()
            .filter(|p| p.kind == crate::layout::PlacementKind::Mermaid)
            .collect();
        assert_eq!(diagrams.len(), 2);
        assert_eq!(diagrams[0].image_id, diagrams[1].image_id);
        assert_ne!(diagrams[0].placement_id, diagrams[1].placement_id);

        let mut terminal = Terminal::new(TestBackend::new(120, 60)).unwrap();
        let mut overlay = RenderOverlay::default();
        terminal
            .draw(|f| {
                overlay = render_frame(
                    f,
                    &session,
                    &layout,
                    &CATPPUCCIN_MOCHA,
                    Lang::Zh,
                    Proto::Kitty,
                    None,
                    &FileSwitcherState::default(),
                );
            })
            .unwrap();

        let mut uploaded = UploadedImages::default();
        let stream =
            overlay.encode_protocol_stream(&layout, Proto::Kitty, &CATPPUCCIN_MOCHA, &mut uploaded);
        for (image_id, placements) in [
            (repeated_inline[0].image_id, &repeated_inline),
            (diagrams[0].image_id, &diagrams),
        ] {
            let uploads = stream.matches(&format!("a=t,f=100,i={image_id},")).count();
            assert_eq!(uploads, 1, "image {image_id} must upload exactly once");
            for placement in placements {
                let virtual_seq = format!(
                    "\x1b_Ga=p,U=1,i={},p={},c={},r={},q=2\x1b\\",
                    placement.image_id, placement.placement_id, placement.cols, placement.rows
                );
                assert!(
                    stream.contains(&virtual_seq),
                    "missing virtual placement for p={}: {virtual_seq:?}",
                    placement.placement_id
                );
                let underline = placement_id_underline(placement.placement_id);
                let ratatui_core::style::Color::Rgb(r, g, b) = underline else {
                    panic!("placement underline must be RGB");
                };
                assert!(
                    stream.contains(&format!("\x1b[58;2;{r};{g};{b}m")),
                    "missing placeholder slice underline color for p={}",
                    placement.placement_id
                );
            }
        }

        let second =
            overlay.encode_protocol_stream(&layout, Proto::Kitty, &CATPPUCCIN_MOCHA, &mut uploaded);
        assert!(!second.contains("a=t,f=100"));
        assert!(!second.contains("a=p,U=1"));
        assert!(second.contains(PLACEHOLDER_CHAR));
    }
}
