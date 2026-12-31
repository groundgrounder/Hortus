// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Headless frame dumper exporting text/style snapshots or visual SVGs with inline PNGs.

use crate::app::build_workspace_layout;
use crate::doc::Mode;
use crate::doc::layout::VisualLayout;
use crate::graphics::Rasterizer;
use crate::i18n::Lang;
use crate::render::{
    RenderOverlay, desired_cursor_shape, render_workspace_frame, should_show_cursor,
    workspace_geometry,
};
use crate::theme::Palette;
use crate::tty::{CellMetrics, CursorShape, ImageRegistry, PLACEHOLDER_CHAR, ProtoArg};
use crate::ui::grapheme_width;
use crate::workspace::agent::AgentPicker;
use crate::workspace::{
    CliOpenOptions, Keymap, LeftTab, RightTab, SettingsTab, Workspace, WorkspaceEnv,
};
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
    pub proto_arg: Option<ProtoArg>,
    pub lang: Option<Lang>,
    pub theme: Option<&'a str>,
    pub keymap: Option<Keymap>,
    pub cols: u16,
    pub rows: u16,
    pub cursor: Option<(usize, usize)>,
    pub out_path: Option<&'a Path>,
    pub left_tab: Option<LeftTab>,
    pub right_tab: Option<RightTab>,
    pub open_settings: Option<SettingsTab>,
    pub open_quick_open: Option<&'a str>,
    pub agent_picker: Option<AgentPicker>,
}

fn clean_lexical_abs(path: &Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Recursively expands all existing symlink ancestors (up to `MAX_SYMLINK_DEPTH`) and rejects
/// symlink loops or unresolvable dangling symlink chains.
fn resolve_dump_target_strict(
    out: &Path,
) -> Result<(std::path::PathBuf, std::ffi::OsString), String> {
    const MAX_SYMLINK_DEPTH: usize = 40;
    let out_abs = std::path::absolute(out).map_err(|e| e.to_string())?;
    let file_name = out_abs
        .file_name()
        .map(std::ffi::OsStr::to_os_string)
        .ok_or_else(|| "invalid --out-svg-or-txt target path".to_string())?;
    if fs::symlink_metadata(&out_abs).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err("refusing to follow symlink output path with --out-svg-or-txt".into());
    }
    let parent = out_abs
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("/"));

    let mut current = parent.to_path_buf();
    let mut depth = 0usize;
    let parent_canon = loop {
        if let Ok(canon) = fs::canonicalize(&current) {
            break canon;
        }
        let mut rebuilt = std::path::PathBuf::new();
        let mut expanded = false;
        let comps: Vec<_> = current.components().collect();
        for (idx, comp) in comps.iter().enumerate() {
            rebuilt.push(comp.as_os_str());
            match fs::symlink_metadata(&rebuilt) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    depth += 1;
                    if depth > MAX_SYMLINK_DEPTH {
                        return Err("symlink loop while resolving --out-svg-or-txt".into());
                    }
                    let target = fs::read_link(&rebuilt).map_err(|e| e.to_string())?;
                    if fs::metadata(&rebuilt).is_err() {
                        return Err(
                            "refusing to follow dangling symlink in --out-svg-or-txt".into()
                        );
                    }
                    let mut next = if target.is_absolute() {
                        target
                    } else {
                        rebuilt
                            .parent()
                            .unwrap_or_else(|| Path::new("/"))
                            .join(target)
                    };
                    for rem in &comps[idx + 1..] {
                        next.push(rem.as_os_str());
                    }
                    current = std::path::absolute(&next).map_err(|e| e.to_string())?;
                    expanded = true;
                    break;
                }
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
                Err(err) => return Err(err.to_string()),
            }
        }
        if !expanded {
            break clean_lexical_abs(&current);
        }
    };
    let final_candidate = parent_canon.join(&file_name);
    if fs::symlink_metadata(&final_candidate).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err("refusing to follow symlink output path with --out-svg-or-txt".into());
    }
    Ok((parent_canon, file_name))
}

fn check_not_input_target(
    input_canon: &Path,
    parent_canon: &Path,
    file_name: &std::ffi::OsStr,
) -> Result<std::path::PathBuf, String> {
    let target = parent_canon.join(file_name);
    if target == input_canon {
        return Err("refusing to overwrite input path with --out-svg-or-txt".into());
    }
    if input_canon.is_dir()
        && (parent_canon.starts_with(input_canon) || target.starts_with(input_canon))
    {
        return Err("refusing to write --out-svg-or-txt inside input folder".into());
    }
    #[cfg(unix)]
    if input_canon.is_file()
        && let Ok(input_meta) = fs::metadata(input_canon)
        && let Ok(out_meta) = fs::symlink_metadata(&target)
    {
        use std::os::unix::fs::MetadataExt;
        if out_meta.dev() == input_meta.dev() && out_meta.ino() == input_meta.ino() {
            return Err("refusing to overwrite input file with --out-svg-or-txt".into());
        }
    }
    Ok(target)
}

/// Rejects `--out-svg-or-txt` targets matching the input file (including hardlinks/symlinks),
/// using terminal/dangling/looping symlinks, or landing inside an input folder.
pub fn validate_dump_output_path(input: &Path, out: &Path) -> Result<(), String> {
    let input_abs = std::path::absolute(input).map_err(|e| e.to_string())?;
    let input_canon = fs::canonicalize(&input_abs).unwrap_or(input_abs);
    let (parent_canon, file_name) = resolve_dump_target_strict(out)?;
    let _ = check_not_input_target(&input_canon, &parent_canon, &file_name)?;
    Ok(())
}

/// Writes `bytes` to a brand-new exclusive temp file inside the verified outside-vault parent
/// directory and atomically renames it over the target directory entry (never truncating shared inodes).
fn write_dump_atomic(input: &Path, out: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    let input_abs = std::path::absolute(input).map_err(|e| e.to_string())?;
    let input_canon = fs::canonicalize(&input_abs).unwrap_or(input_abs);
    let (parent_canon, file_name) = resolve_dump_target_strict(out)?;
    let _ = check_not_input_target(&input_canon, &parent_canon, &file_name)?;
    fs::create_dir_all(&parent_canon).map_err(|e| e.to_string())?;
    let verified_parent = fs::canonicalize(&parent_canon).map_err(|e| e.to_string())?;
    let target = check_not_input_target(&input_canon, &verified_parent, &file_name)?;
    if fs::symlink_metadata(&target).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err("refusing to follow symlink output path with --out-svg-or-txt".into());
    }

    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut tmp_path = None;
    let mut tmp_file = None;
    for attempt in 0..32u32 {
        let cand = verified_parent.join(format!(".hortus-dump-{pid}-{nanos}-{attempt}.tmp"));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(crate::doc::staging::UNIX_OPEN_FLAGS);
        }
        match opts.open(&cand) {
            Ok(file) => {
                tmp_path = Some(cand);
                tmp_file = Some(file);
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.to_string()),
        }
    }
    let (Some(tmp_path), Some(mut file)) = (tmp_path, tmp_file) else {
        return Err("failed to create temporary output file for --out-svg-or-txt".into());
    };
    let write_res = file
        .write_all(bytes)
        .and_then(|()| file.flush())
        .map_err(|e| e.to_string());
    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    let final_check =
        check_not_input_target(&input_canon, &verified_parent, &file_name).and_then(|checked| {
            if fs::symlink_metadata(&checked).is_ok_and(|meta| meta.file_type().is_symlink()) {
                Err("refusing to follow symlink output path with --out-svg-or-txt".into())
            } else {
                Ok(checked)
            }
        });
    let checked = match final_check {
        Ok(p) => p,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };
    if let Err(err) = fs::rename(&tmp_path, &checked) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.to_string());
    }
    Ok(())
}

pub fn run_dump(opts: DumpOptions<'_>) -> Result<(), String> {
    if let Some(out) = opts.out_path {
        validate_dump_output_path(opts.path, out)?;
    }

    let mut ws = Workspace::open_with_cli_options(
        opts.path,
        CliOpenOptions {
            mode: opts.mode,
            proto_arg: opts.proto_arg,
            theme: opts.theme.map(str::to_owned),
            lang: opts.lang,
            keymap: opts.keymap,
        },
        WorkspaceEnv::from_env(false),
    )
    .map_err(|e| e.to_string())?;

    if let Some((line_1, col_1)) = opts.cursor {
        ws.active_session_mut().set_cursor_1based(line_1, col_1);
    }
    if let Some(left) = opts.left_tab {
        ws.select_left_tab(left, opts.cols);
    }
    if let Some(right) = opts.right_tab {
        ws.select_right_tab(right, opts.cols);
    }
    if let Some(tab) = opts.open_settings {
        ws.open_settings(tab);
    } else if let Some(query) = opts.open_quick_open {
        ws.open_quick_open(query);
    } else if let Some(picker) = opts.agent_picker {
        ws.select_right_tab(RightTab::Agent, opts.cols);
        if picker == AgentPicker::Slash {
            ws.agent.draft.set("/");
            ws.agent.sync_slash_picker();
        } else {
            ws.agent.picker = None;
            ws.toggle_agent_picker(picker);
        }
    }

    let output = dump_workspace_frame(
        &mut ws,
        opts.cols,
        opts.rows,
        opts.cursor.is_some(),
        opts.out_path,
    )?;
    if let Some(out) = opts.out_path {
        write_dump_atomic(opts.path, out, output.as_bytes())?;
    } else {
        print!("{output}");
    }
    Ok(())
}

/// Renders one deterministic frame of an existing `Workspace` into SVG or text format.
pub fn dump_workspace_frame(
    ws: &mut Workspace,
    cols: u16,
    rows: u16,
    scroll_to_cursor: bool,
    out_path: Option<&Path>,
) -> Result<String, String> {
    ws.last_frame_width = cols;
    ws.clamp_focus_for_width(cols);
    let area = Rect::new(0, 0, cols, rows);
    let geom = workspace_geometry(area, ws);
    let mut rasterizer = Rasterizer::new();
    let mut image_registry = ImageRegistry::default();
    let cell_metrics = CellMetrics::DEFAULT;
    if scroll_to_cursor {
        ws.active_session_mut().pending_scroll_to_cursor = true;
    }
    let layout = build_workspace_layout(
        ws,
        &mut rasterizer,
        &mut image_registry,
        cell_metrics,
        geom.content_width as usize,
        geom.viewport_rows as usize,
    );

    let mut terminal = Terminal::new(TestBackend::new(cols, rows)).map_err(|e| e.to_string())?;
    let mut overlay = RenderOverlay::default();
    terminal
        .draw(|frame| {
            overlay = render_workspace_frame(
                frame,
                ws,
                &layout,
                &mut rasterizer,
                &mut image_registry,
                cell_metrics,
            );
        })
        .map_err(|e| e.to_string())?;

    let mut proto_buf = Vec::new();
    let frame_imgs = overlay.collect_frame_images(&layout);
    image_registry.sync_frame_resources(&frame_imgs, ws.proto, &mut proto_buf);
    let proto_stream_len = proto_buf.len()
        + overlay
            .osc66_runs
            .iter()
            .map(|r| {
                crate::tty::encode_osc66_heading(
                    r.scale,
                    &r.text,
                    r.screen_row,
                    r.screen_col,
                    ws.palette.heading_fg,
                    ws.palette.doc_bg,
                    ws.palette.ansi,
                )
                .len()
            })
            .sum::<usize>();

    let buffer = terminal.backend().buffer();
    let is_svg = out_path
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
    Ok(if is_svg {
        render_frame_svg(buffer, &layout, &overlay, &ws.palette, cols, rows, ws)
    } else {
        render_frame_text(buffer, &layout, &overlay, ws, proto_stream_len)
    })
}

fn render_frame_text(
    buf: &Buffer,
    layout: &VisualLayout,
    overlay: &RenderOverlay,
    ws: &Workspace,
    proto_stream_bytes: usize,
) -> String {
    let area = buf.area();
    let session = ws.active_session();
    let mut out = String::new();
    let (line_1, col_1) = session.cursor_1based_display();
    let _ = writeln!(
        out,
        "# frame={}x{} mode={:?} proto={:?} cursor={}:{} scroll={} total_rows={} placements={} osc66={} proto_bytes={}",
        area.width,
        area.height,
        session.mode,
        ws.proto,
        line_1,
        col_1,
        session.scroll_row,
        layout.total_rows(),
        overlay.visible_slices.len(),
        overlay.osc66_runs.len(),
        proto_stream_bytes,
    );
    for slice in &overlay.visible_slices {
        if let Some(extra_idx) = slice.extra_image_idx {
            if let Some((id, _, _, _, img)) = overlay.extra_images.get(extra_idx) {
                let _ = writeln!(
                    out,
                    "# image id={} kind=Viewer pos=({},{}) cols={} rows={}:{} px={}x{} png_bytes={}",
                    id,
                    slice.screen_x,
                    slice.screen_y,
                    slice.cols,
                    slice.img_row_start,
                    slice.img_row_end,
                    img.width_px,
                    img.height_px,
                    img.png.len(),
                );
            }
        } else if let Some(p) = layout.placements.get(slice.placement_idx) {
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
                x += grapheme_width(sym).max(1) as u16;
            }
        }
        let _ = writeln!(out, "{}", line.trim_end());
    }
    out
}

fn render_frame_svg(
    buf: &Buffer,
    layout: &VisualLayout,
    overlay: &RenderOverlay,
    palette: &Palette,
    cols: u16,
    rows: u16,
    ws: &Workspace,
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
                color_hex(bg, palette, palette.doc_bg)
            );
        }
    }

    // 2. Embed rasterized Mermaid/RaTeX 2x PNG bitmaps inline
    for slice in &overlay.visible_slices {
        let (image_id, p_cols, p_rows, png) = if let Some(extra_idx) = slice.extra_image_idx {
            let Some((id, _, c, r, img)) = overlay.extra_images.get(extra_idx) else {
                continue;
            };
            (*id, *c, *r, img.png.as_slice())
        } else {
            let Some(p) = layout.placements.get(slice.placement_idx) else {
                continue;
            };
            (p.image_id, p.cols, p.rows, p.image.png.as_slice())
        };
        let b64 = base64::engine::general_purpose::STANDARD.encode(png);
        let draw_x = f32::from(slice.screen_x) * cw;
        let draw_y = f32::from(slice.screen_y) * ch;
        let full_w = f32::from(p_cols) * cw;
        let full_h = f32::from(p_rows) * ch;
        let vis_cols = (slice.img_col_end.saturating_sub(slice.img_col_start)) as f32;
        let vis_rows = (slice.img_row_end.saturating_sub(slice.img_row_start)) as f32;
        let vis_w = vis_cols * cw;
        let vis_h = vis_rows * ch;
        let img_x = draw_x - slice.img_col_start as f32 * cw;
        let img_y = draw_y - slice.img_row_start as f32 * ch;
        let clip_id = format!("clip-{image_id}-{}", slice.screen_y);
        let _ = writeln!(
            svg,
            "<clipPath id=\"{clip_id}\"><rect x=\"{draw_x:.1}\" y=\"{draw_y:.1}\" width=\"{vis_w:.1}\" height=\"{vis_h:.1}\"/></clipPath>"
        );
        let _ = writeln!(
            svg,
            "<image x=\"{img_x:.1}\" y=\"{img_y:.1}\" width=\"{full_w:.1}\" height=\"{full_h:.1}\" clip-path=\"url(#{clip_id})\" preserveAspectRatio=\"xMidYMid meet\" href=\"data:image/png;base64,{b64}\"/>"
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
            let fg = color_hex(cell.fg, palette, palette.ink_primary);
            let bold = cell.modifier.contains(Modifier::BOLD);
            let italic = cell.modifier.contains(Modifier::ITALIC);
            let underlined = cell.modifier.contains(Modifier::UNDERLINED);
            let mut run = String::from(sym);
            let start_x = x;
            x += grapheme_width(sym).max(1) as u16;
            while x < cols {
                let Some(next) = buf.cell((x, y)) else {
                    break;
                };
                if next.symbol().is_empty() {
                    x += 1;
                    continue;
                }
                if next.symbol().starts_with(PLACEHOLDER_CHAR)
                    || color_hex(next.fg, palette, palette.ink_primary) != fg
                    || next.modifier.contains(Modifier::BOLD) != bold
                    || next.modifier.contains(Modifier::ITALIC) != italic
                    || next.modifier.contains(Modifier::UNDERLINED) != underlined
                {
                    break;
                }
                run.push_str(next.symbol());
                x += grapheme_width(next.symbol()).max(1) as u16;
            }
            let trimmed = run.trim_end();
            if trimmed.is_empty() {
                continue;
            }
            let fw = if bold { " font-weight=\"700\"" } else { "" };
            let fs = if italic { " font-style=\"italic\"" } else { "" };
            let td = if underlined {
                " text-decoration=\"underline\""
            } else {
                ""
            };
            let _ = writeln!(
                svg,
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"{fg}\" font-family=\"ui-monospace, SF Mono, Menlo, PingFang SC, Noto Sans CJK SC, monospace\" font-size=\"12.5\" xml:space=\"preserve\"{fw}{fs}{td}>{}</text>",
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

    // 5. Caret shared via `render::should_show_cursor` and `render::desired_cursor_shape`
    if should_show_cursor(ws)
        && let Some((cx, cy)) = overlay.cursor_screen
    {
        if desired_cursor_shape(ws) == CursorShape::Block {
            let _ = writeln!(
                svg,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{cw:.1}\" height=\"{ch:.1}\" fill=\"{}\" fill-opacity=\"0.45\"/>",
                f32::from(cx) * cw,
                f32::from(cy) * ch,
                palette.accent.to_hex()
            );
        } else {
            let _ = writeln!(
                svg,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"2\" height=\"{ch:.1}\" fill=\"{}\"/>",
                f32::from(cx) * cw,
                f32::from(cy) * ch,
                palette.accent.to_hex()
            );
        }
    }

    svg.push_str("</svg>\n");
    svg
}

fn color_hex(c: Color, palette: &Palette, fallback: crate::theme::Rgb) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02X}{g:02X}{b:02X}"),
        Color::Black => palette.doc_bg.to_hex(),
        Color::Red | Color::LightRed => palette.err_fg.to_hex(),
        Color::Green | Color::LightGreen => palette.add_fg.to_hex(),
        Color::Yellow | Color::LightYellow => palette.math_fg.to_hex(),
        Color::Blue | Color::LightBlue => palette.accent.to_hex(),
        Color::Magenta | Color::LightMagenta => palette.heading_fg.to_hex(),
        Color::Cyan | Color::LightCyan => palette.link_fg.to_hex(),
        Color::Gray => palette.ink_secondary.to_hex(),
        Color::DarkGray => palette.ink_muted.to_hex(),
        Color::White => palette.accent_on_fill.to_hex(),
        _ => fallback.to_hex(),
    }
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
