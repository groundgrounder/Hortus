// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Headless frame dumper exporting text/style snapshots or visual SVGs with inline PNGs.

use crate::i18n::Lang;
use crate::layout::{LayoutParams, build_visual_layout, ensure_cursor_visible};
use crate::protocol::{PLACEHOLDER_CHAR, Proto};
use crate::raster::Rasterizer;
use crate::render::{
    FileSwitcherState, RenderOverlay, UploadedImages, content_geometry, render_frame,
};
use crate::session::{DocSession, Mode};
use crate::theme::Palette;
use base64::Engine as _;
use ratatui_core::backend::TestBackend;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Color, Modifier};
use ratatui_core::terminal::Terminal;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

pub struct DumpOptions<'a> {
    pub path: &'a Path,
    pub mode: Option<Mode>,
    pub proto: Proto,
    pub lang: Lang,
    pub cols: u16,
    pub rows: u16,
    pub cursor: Option<(usize, usize)>,
    pub out_path: Option<&'a Path>,
    pub palette: &'a Palette,
}

pub fn run_dump(opts: DumpOptions<'_>) -> Result<(), String> {
    let mut session = DocSession::open(opts.path, opts.mode).map_err(|e| e.to_string())?;
    if let Some((line_1, col_1)) = opts.cursor {
        session.set_cursor_1based(line_1, col_1);
    }

    let area = Rect::new(0, 0, opts.cols, opts.rows);
    let (_, content_w, viewport_rows) = content_geometry(area);
    let mut rasterizer = Rasterizer::new();
    let text = session.text();
    let layout = build_visual_layout(LayoutParams {
        text: &text,
        mode: session.mode,
        proto: opts.proto,
        lang: opts.lang,
        cursor: session.cursor,
        is_mmd: session.is_mmd,
        syntax_lang: session.syntax_lang.as_deref(),
        pending_table_space: session.pending_table_space,
        content_width: content_w as usize,
        diagram_drawer_collapsed: session.diagram_drawer_collapsed,
        palette: opts.palette,
        rasterizer: &mut rasterizer,
    });
    if opts.cursor.is_some() {
        ensure_cursor_visible(
            &layout,
            session.cursor,
            &mut session.scroll_row,
            viewport_rows as usize,
        );
    }

    let mut terminal =
        Terminal::new(TestBackend::new(opts.cols, opts.rows)).map_err(|e| e.to_string())?;
    let mut overlay = RenderOverlay::default();
    terminal
        .draw(|frame| {
            overlay = render_frame(
                frame,
                &session,
                &layout,
                opts.palette,
                opts.lang,
                opts.proto,
                None,
                &FileSwitcherState::default(),
            );
        })
        .map_err(|e| e.to_string())?;

    let mut uploaded = UploadedImages::default();
    let proto_stream =
        overlay.encode_protocol_stream(&layout, opts.proto, opts.palette, &mut uploaded);

    let buffer = terminal.backend().buffer();
    let output = match opts
        .out_path
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
    {
        Some(ext) if ext.eq_ignore_ascii_case("svg") => render_frame_svg(
            buffer,
            &layout,
            &overlay,
            opts.palette,
            opts.cols,
            opts.rows,
            &session,
        ),
        _ => render_frame_text(
            buffer,
            &layout,
            &overlay,
            opts.proto,
            &session,
            proto_stream.len(),
        ),
    };

    if let Some(out) = opts.out_path {
        if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(out, output.as_bytes()).map_err(|e| e.to_string())?;
    } else {
        print!("{output}");
    }
    Ok(())
}

fn render_frame_text(
    buf: &Buffer,
    layout: &crate::layout::VisualLayout,
    overlay: &RenderOverlay,
    proto: Proto,
    session: &DocSession,
    proto_stream_bytes: usize,
) -> String {
    let area = buf.area();
    let mut out = String::new();
    let (line_1, col_1) = session.cursor_1based_display();
    let _ = writeln!(
        out,
        "# frame={}x{} mode={:?} proto={:?} cursor={}:{} scroll={} total_rows={} placements={} osc66={} proto_bytes={}",
        area.width,
        area.height,
        session.mode,
        proto,
        line_1,
        col_1,
        session.scroll_row,
        layout.total_rows(),
        overlay.visible_slices.len(),
        overlay.osc66_runs.len(),
        proto_stream_bytes,
    );
    for slice in &overlay.visible_slices {
        if let Some(p) = layout.placements.get(slice.placement_idx) {
            let _ = writeln!(
                out,
                "# image id={} kind={:?} pos=({},{}) cols={} rows={}:{} px={}x{} png_bytes={}",
                p.image_id,
                p.kind,
                slice.screen_x,
                slice.screen_y,
                slice.cols,
                slice.img_row_start,
                slice.img_row_end,
                p.image.width_px,
                p.image.height_px,
                p.image.png.len(),
            );
        }
    }
    for y in area.y..area.bottom() {
        let mut line = String::new();
        let mut x = area.x;
        while x < area.right() {
            let sym = buf.cell((x, y)).map_or(" ", |c| c.symbol());
            if sym.is_empty() {
                x += 1;
                continue;
            }
            if sym.starts_with(PLACEHOLDER_CHAR) {
                line.push('█');
                x += 1;
            } else {
                line.push_str(sym);
                x += crate::layout::grapheme_width(sym).max(1) as u16;
            }
        }
        let _ = writeln!(out, "{}", line.trim_end());
    }
    out
}

fn render_frame_svg(
    buf: &Buffer,
    layout: &crate::layout::VisualLayout,
    overlay: &RenderOverlay,
    palette: &Palette,
    cols: u16,
    rows: u16,
    session: &DocSession,
) -> String {
    let cw = 8.0_f32;
    let ch = 16.0_f32;
    let width = f32::from(cols) * cw;
    let height = f32::from(rows) * ch;
    let mut svg = String::new();
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width:.0}\" height=\"{height:.0}\" viewBox=\"0 0 {width:.0} {height:.0}\">"
    );
    let _ = writeln!(
        svg,
        "<rect x=\"0\" y=\"0\" width=\"{width:.0}\" height=\"{height:.0}\" fill=\"{}\"/>",
        palette.doc_bg.to_hex()
    );

    // 1. Paint non-default cell background runs
    let default_bg = palette.doc_bg_color();
    for y in 0..rows {
        let mut x = 0u16;
        while x < cols {
            let bg = buf.cell((x, y)).map_or(default_bg, |c| c.bg);
            if bg == default_bg {
                x += 1;
                continue;
            }
            let start = x;
            while x < cols && buf.cell((x, y)).is_some_and(|c| c.bg == bg) {
                x += 1;
            }
            let _ = writeln!(
                svg,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"{}\"/>",
                f32::from(start) * cw,
                f32::from(y) * ch,
                f32::from(x - start) * cw,
                ch,
                color_hex(bg, palette.doc_bg)
            );
        }
    }

    // 2. Embed rasterized Mermaid/RaTeX 2x PNG bitmaps inline
    for slice in &overlay.visible_slices {
        let Some(p) = layout.placements.get(slice.placement_idx) else {
            continue;
        };
        let b64 = base64::engine::general_purpose::STANDARD.encode(&p.image.png);
        let draw_x = f32::from(slice.screen_x) * cw;
        let draw_y = f32::from(slice.screen_y) * ch;
        let full_w = f32::from(p.cols) * cw;
        let full_h = f32::from(p.rows) * ch;
        let vis_rows = (slice.img_row_end - slice.img_row_start) as f32;
        let vis_h = vis_rows * ch;
        let img_y = draw_y - slice.img_row_start as f32 * ch;
        let clip_id = format!("clip-{}-{}", p.image_id, slice.screen_y);
        let _ = writeln!(
            svg,
            "<clipPath id=\"{clip_id}\"><rect x=\"{draw_x:.1}\" y=\"{draw_y:.1}\" width=\"{full_w:.1}\" height=\"{vis_h:.1}\"/></clipPath>"
        );
        let _ = writeln!(
            svg,
            "<image x=\"{draw_x:.1}\" y=\"{img_y:.1}\" width=\"{full_w:.1}\" height=\"{full_h:.1}\" clip-path=\"url(#{clip_id})\" preserveAspectRatio=\"xMidYMid meet\" href=\"data:image/png;base64,{b64}\"/>"
        );
    }

    // 3. Text runs (skipping U+10EEEE placeholders and scaled heading text drawn in step 4)
    let osc_rows: std::collections::HashSet<u16> =
        overlay.osc66_runs.iter().map(|r| r.screen_row).collect();
    for y in 0..rows {
        if osc_rows.contains(&y) {
            continue;
        }
        let mut x = 0u16;
        while x < cols {
            let Some(cell) = buf.cell((x, y)) else {
                x += 1;
                continue;
            };
            let sym = cell.symbol();
            if sym.is_empty() || sym == " " || sym.starts_with(PLACEHOLDER_CHAR) {
                x += 1;
                continue;
            }
            let fg = color_hex(cell.fg, palette.ink_primary);
            let bold = cell.modifier.contains(Modifier::BOLD);
            let italic = cell.modifier.contains(Modifier::ITALIC);
            let mut run = String::from(sym);
            let start_x = x;
            x += crate::layout::grapheme_width(sym).max(1) as u16;
            while x < cols {
                let Some(next) = buf.cell((x, y)) else {
                    break;
                };
                if next.symbol().is_empty() {
                    x += 1;
                    continue;
                }
                if next.symbol().starts_with(PLACEHOLDER_CHAR)
                    || color_hex(next.fg, palette.ink_primary) != fg
                    || next.modifier.contains(Modifier::BOLD) != bold
                    || next.modifier.contains(Modifier::ITALIC) != italic
                {
                    break;
                }
                run.push_str(next.symbol());
                x += crate::layout::grapheme_width(next.symbol()).max(1) as u16;
            }
            let trimmed = run.trim_end();
            if trimmed.is_empty() {
                continue;
            }
            let fw = if bold { " font-weight=\"700\"" } else { "" };
            let fs = if italic { " font-style=\"italic\"" } else { "" };
            let _ = writeln!(
                svg,
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"{fg}\" font-family=\"ui-monospace, SF Mono, Menlo, PingFang SC, Noto Sans CJK SC, monospace\" font-size=\"12.5\" xml:space=\"preserve\"{fw}{fs}>{}</text>",
                f32::from(start_x) * cw,
                f32::from(y) * ch + 12.5,
                escape_xml(trimmed)
            );
        }
    }

    // 4. OSC 66 scaled headings (2x height spanning 2 rows)
    for run in &overlay.osc66_runs {
        let _ = writeln!(
            svg,
            "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"{}\" font-family=\"ui-monospace, SF Mono, Menlo, PingFang SC, Noto Sans CJK SC, monospace\" font-size=\"22\" font-weight=\"700\">{}</text>",
            f32::from(run.screen_col) * cw,
            f32::from(run.screen_row) * ch + 23.0,
            palette.heading_fg.to_hex(),
            escape_xml(&run.text)
        );
    }

    // 5. Caret in Edit / Source mode
    if session.mode != Mode::Read
        && let Some((cx, cy)) = overlay.cursor_screen
    {
        let _ = writeln!(
            svg,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"2\" height=\"{ch:.1}\" fill=\"{}\"/>",
            f32::from(cx) * cw,
            f32::from(cy) * ch,
            palette.accent.to_hex()
        );
    }

    svg.push_str("</svg>\n");
    svg
}

fn color_hex(c: Color, fallback: crate::theme::Rgb) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02X}{g:02X}{b:02X}"),
        Color::Black => "#1E1E2E".into(),
        Color::Red | Color::LightRed => "#F38BA8".into(),
        Color::Green | Color::LightGreen => "#A6E3A1".into(),
        Color::Yellow | Color::LightYellow => "#FAB387".into(),
        Color::Blue | Color::LightBlue => "#89B4FA".into(),
        Color::Magenta | Color::LightMagenta => "#CBA6F7".into(),
        Color::Cyan | Color::LightCyan => "#89DCEB".into(),
        Color::Gray => "#BAC2DE".into(),
        Color::DarkGray => "#6C7086".into(),
        Color::White => "#FFFFFF".into(),
        _ => fallback.to_hex(),
    }
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
