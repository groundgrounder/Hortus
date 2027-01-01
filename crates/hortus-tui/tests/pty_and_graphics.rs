mod common;

use common::test_dirs;
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::InMemoryApiSecretStore;
use hortus_tui::app::{RunOptions, build_workspace_layout, run_interactive};
use hortus_tui::doc::Mode;
use hortus_tui::doc::layout::{PlacementKind, RowKind, VisualLayout};
use hortus_tui::graphics::Rasterizer;
use hortus_tui::i18n::Lang;
use hortus_tui::render::{RenderOverlay, render_workspace_frame, workspace_geometry};
use hortus_tui::theme::{CATPPUCCIN_MOCHA, Rgb};
use hortus_tui::tty::frame_writer::Osc66Payload;
use hortus_tui::tty::{
    ALT_SCREEN_LEAVE, BRACKETED_PASTE_DISABLE, BRACKETED_PASTE_ENABLE, CURSOR_SHOW, CellMetrics,
    FrameCommit, FrameWriter, ImageRegistry, KEYBOARD_ENHANCE_DISABLE, KEYBOARD_ENHANCE_ENABLE,
    MOUSE_DISABLE, Proto, ProtoArg, SGR_RESET, SYNC_BEGIN, SYNC_END, TerminalGuard,
};
use hortus_tui::workspace::{LiveApiConnectionTester, OpenOptions, Workspace, WorkspaceEnv};
use ratatui_core::layout::Rect;
use ratatui_core::style::Modifier;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn decode_png_rgba(png_bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    let mut reader = decoder.read_info().expect("valid PNG header");
    let mut buf = vec![0; reader.output_buffer_size().expect("PNG buffer size")];
    let info = reader.next_frame(&mut buf).expect("decoded PNG frame");
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

fn assert_all_border_pixels_match(
    png: &[u8],
    expected_w: u32,
    expected_h: u32,
    bg: Rgb,
    label: &str,
) {
    let (w, h, rgba) = decode_png_rgba(png);
    assert_eq!(w, expected_w, "{label} width mismatch");
    assert_eq!(h, expected_h, "{label} height mismatch");
    let check = |x: u32, y: u32| {
        let idx = ((y * w + x) * 4) as usize;
        assert!(
            rgba[idx].abs_diff(bg.r) <= 1
                && rgba[idx + 1].abs_diff(bg.g) <= 1
                && rgba[idx + 2].abs_diff(bg.b) <= 1,
            "{label} border pixel ({x},{y}) = RGB({},{},{}), expected {:?}",
            rgba[idx],
            rgba[idx + 1],
            rgba[idx + 2],
            bg
        );
    };
    for x in 0..w {
        check(x, 0);
        check(x, h - 1);
    }
    for y in 0..h {
        check(0, y);
        check(w - 1, y);
    }
}

fn open_kitty_ws(path: &Path, mode: Mode) -> Workspace {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    Workspace::open(
        path,
        OpenOptions {
            mode: Some(mode),
            proto_arg: Some(ProtoArg::Kitty),
            theme: Some("catppuccin_mocha".into()),
            lang: Lang::Zh,
        },
        env,
    )
    .unwrap()
}

fn commit_workspace_frame(
    writer: &mut FrameWriter,
    guard: &mut TerminalGuard,
    ws: &mut Workspace,
    rasterizer: &mut Rasterizer,
    cols: u16,
    rows: u16,
) -> (Vec<u8>, VisualLayout, RenderOverlay) {
    let area = Rect::new(0, 0, cols, rows);
    ws.last_frame_width = cols;
    ws.clamp_focus_for_width(cols);
    let geom = workspace_geometry(area, ws);
    let layout = build_workspace_layout(
        ws,
        rasterizer,
        &mut guard.registry,
        guard.cell_metrics,
        geom.content_width as usize,
        geom.viewport_rows as usize,
    );
    let proto = ws.proto;
    let palette = ws.palette.clone();
    let cell_metrics = guard.cell_metrics;
    let mut out = Vec::new();
    let (overlay, cursor) = writer
        .render(area, &mut guard.registry, |frame, reg| {
            let ov = render_workspace_frame(frame, ws, &layout, rasterizer, reg, cell_metrics);
            let cur = ov.cursor_screen;
            (ov, cur)
        })
        .unwrap();
    let images = overlay.collect_frame_images(&layout);
    let osc66: Vec<Osc66Payload<'_>> = overlay
        .osc66_runs
        .iter()
        .map(|r| Osc66Payload {
            screen_row: r.screen_row,
            screen_col: r.screen_col,
            scale: r.scale,
            text: r.text.as_str(),
            fg: palette.heading_fg,
            bg: palette.doc_bg,
            ansi: palette.ansi,
        })
        .collect();
    writer
        .flush_frame(
            guard,
            &mut out,
            FrameCommit {
                proto,
                images,
                osc66,
                clipboard_osc52: None,
                in_tmux: false,
                cursor,
                cursor_shape: hortus_tui::tty::CursorShape::Bar,
            },
        )
        .unwrap();
    ws.diagram_viewer.set_pan_bounds(
        overlay.diagram_viewer_max_pan.0,
        overlay.diagram_viewer_max_pan.1,
    );
    (out, layout, overlay)
}

#[test]
fn pixel_exact_canvases_unique_ids_round_trip_placements_and_osc66_bounds() {
    let metrics = CellMetrics::from_window_px(2448, 1470, 144, 42);
    assert_eq!(
        metrics,
        CellMetrics {
            width_px: 17,
            height_px: 35,
        }
    );
    assert_eq!(
        CellMetrics::from_window_px(0, 0, 144, 42),
        CellMetrics::DEFAULT
    );
    assert_eq!(
        CellMetrics::from_window_px(1152, 672, 144, 42),
        CellMetrics::DEFAULT
    );

    let dir = tempfile::tempdir().unwrap();
    let note = dir.path().join("canvas.md");
    fs::write(
        &note,
        "\
# Short

Inline $\\Delta t \\le 16\\text{ ms}$ plus $10150$ and $9215$.

```mermaid
flowchart LR
  A[Input] --> B[Layout]
  B --> C[Output]
```

$$
L(\\theta) = \\sum_{i=1}^{n} w_i
$$
",
    )
    .unwrap();

    let mut ws = open_kitty_ws(&note, Mode::Read);
    let mut rasterizer = Rasterizer::new();
    let mut registry = ImageRegistry::default();
    let layout = build_workspace_layout(&mut ws, &mut rasterizer, &mut registry, metrics, 80, 40);
    assert!(
        layout.placements.len() >= 5,
        "expected mermaid + display math + 3 inline math"
    );

    for (idx, p) in layout.placements.iter().enumerate() {
        assert_all_border_pixels_match(
            &p.image.png,
            u32::from(p.cols) * metrics.width_px,
            u32::from(p.rows) * metrics.height_px,
            CATPPUCCIN_MOCHA.doc_bg,
            &format!("placement[{idx}] {:?} (line {})", p.kind, p.source_line),
        );
    }

    let inline_math: Vec<_> = layout
        .placements
        .iter()
        .filter(|p| p.kind == PlacementKind::InlineMath)
        .collect();
    assert_eq!(inline_math.len(), 3, "expected 3 inline math placements");
    let id_10150 = inline_math[1].image_id;
    let id_9215 = inline_math[2].image_id;
    assert_ne!(
        id_10150, id_9215,
        "previously colliding formulas must get unique IDs"
    );

    // Window 140 -> 84 -> 140 round trip resends `a=p,U=1` for 140.
    let mut writer = FrameWriter::new(Rect::new(0, 0, 140, 40)).unwrap();
    let mut guard = TerminalGuard::detached(Proto::Kitty, metrics);
    let (b140, l140, _) =
        commit_workspace_frame(&mut writer, &mut guard, &mut ws, &mut rasterizer, 140, 40);
    let diag140 = l140
        .placements
        .iter()
        .find(|p| p.kind == PlacementKind::Mermaid)
        .unwrap();
    let s140 = String::from_utf8(b140).unwrap();
    assert!(s140.contains(&format!(
        "a=p,U=1,i={},p={},c={},r={}",
        diag140.image_id, diag140.placement_id, diag140.cols, diag140.rows
    )));

    let (_, _, _) =
        commit_workspace_frame(&mut writer, &mut guard, &mut ws, &mut rasterizer, 84, 30);
    let (b140_back, l140_back, _) =
        commit_workspace_frame(&mut writer, &mut guard, &mut ws, &mut rasterizer, 140, 40);
    let diag140_back = l140_back
        .placements
        .iter()
        .find(|p| p.kind == PlacementKind::Mermaid)
        .unwrap();
    let s140_back = String::from_utf8(b140_back).unwrap();
    assert!(
        s140_back.contains(&format!(
            "a=p,U=1,i={},p={},c={},r={}",
            diag140_back.image_id, diag140_back.placement_id, diag140_back.cols, diag140_back.rows
        )),
        "140 -> 84 -> 140 must resend a=p,U=1"
    );

    // Diagram Viewer 1.0 -> 1.15 -> 1.3 -> 1.15 round trip resends `a=p,U=1`.
    let src = "flowchart LR\n  A[Start] --> B[End]".to_owned();
    ws.open_diagram_viewer(0, src);
    let (bv1, _, ov1) =
        commit_workspace_frame(&mut writer, &mut guard, &mut ws, &mut rasterizer, 140, 40);
    assert!(!ov1.extra_images.is_empty());
    let _ = bv1;

    ws.diagram_viewer.zoom = 1.15;
    let (bv115, _, ov115) =
        commit_workspace_frame(&mut writer, &mut guard, &mut ws, &mut rasterizer, 140, 40);
    let (id115, pid115, c115, r115, _) = &ov115.extra_images[0];
    assert!(
        String::from_utf8(bv115)
            .unwrap()
            .contains(&format!("a=p,U=1,i={id115},p={pid115},c={c115},r={r115}"))
    );

    ws.diagram_viewer.zoom = 1.30;
    let _ = commit_workspace_frame(&mut writer, &mut guard, &mut ws, &mut rasterizer, 140, 40);

    ws.diagram_viewer.zoom = 1.15;
    let (bv115_back, _, ov115_back) =
        commit_workspace_frame(&mut writer, &mut guard, &mut ws, &mut rasterizer, 140, 40);
    let (id115b, pid115b, c115b, r115b, _) = &ov115_back.extra_images[0];
    assert_eq!(id115, id115b);
    assert!(
        String::from_utf8(bv115_back).unwrap().contains(&format!(
            "a=p,U=1,i={id115b},p={pid115b},c={c115b},r={r115b}"
        )),
        "viewer 1.0 -> 1.15 -> 1.3 -> 1.15 must resend a=p,U=1"
    );

    // Overwide H1 falls back to single-row bold heading_fg with zero OSC 66.
    let wide_note = dir.path().join("wide_h1.md");
    fs::write(
        &wide_note,
        format!("# {}\n\nbody\n", "VeryLongHeadingToken".repeat(4)),
    )
    .unwrap();
    let mut wide_ws = open_kitty_ws(&wide_note, Mode::Read);
    let (_, wide_layout, wide_overlay) = commit_workspace_frame(
        &mut writer,
        &mut guard,
        &mut wide_ws,
        &mut rasterizer,
        100,
        20,
    );
    assert!(wide_overlay.osc66_runs.is_empty());
    assert!(
        !wide_layout
            .rows
            .iter()
            .any(|r| matches!(r.kind, RowKind::ScaledHeading { .. }))
    );

    // Bottom-edge half-clipped H1 suppresses OSC 66 emission.
    let clip_note = dir.path().join("clip_h1.md");
    let mut clip_body = (0..10)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    clip_body.push_str("\n# Fit\n");
    fs::write(&clip_note, clip_body).unwrap();
    let mut clip_ws = open_kitty_ws(&clip_note, Mode::Read);
    clip_ws.active_session_mut().scroll_row = 1; // viewport height = 10 -> row 10 is last visible row
    let mut clip_writer = FrameWriter::new(Rect::new(0, 0, 100, 12)).unwrap();
    let (_, clip_layout, clip_overlay) = commit_workspace_frame(
        &mut clip_writer,
        &mut guard,
        &mut clip_ws,
        &mut rasterizer,
        100,
        12,
    );
    assert!(
        clip_layout
            .rows
            .iter()
            .any(|r| matches!(r.kind, RowKind::ScaledHeading { .. }))
    );
    assert!(
        clip_overlay.osc66_runs.is_empty(),
        "half-clipped H1 at bottom viewport edge must suppress OSC 66"
    );
    // Keep clip_ws bold heading check clear.
    assert!(clip_ws.osc66_enabled);
    let _ = (KeyCode::Null, KeyModifiers::NONE, Modifier::BOLD);
}

#[cfg(unix)]
mod unix_pty {
    use super::*;
    use std::ffi::CStr;
    use std::os::raw::{c_char, c_int, c_ulong, c_ushort};
    use std::os::unix::io::{FromRawFd, RawFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    #[repr(C)]
    struct Winsize {
        ws_row: c_ushort,
        ws_col: c_ushort,
        ws_xpixel: c_ushort,
        ws_ypixel: c_ushort,
    }

    #[cfg(target_os = "macos")]
    const TIOCSWINSZ: c_ulong = 0x8008_7467;
    #[cfg(target_os = "linux")]
    const TIOCSWINSZ: c_ulong = 0x5414;
    #[cfg(target_os = "macos")]
    const TIOCSCTTY: c_ulong = 0x2000_7461;
    #[cfg(target_os = "linux")]
    const TIOCSCTTY: c_ulong = 0x540E;
    #[cfg(target_os = "macos")]
    const O_NOCTTY: c_int = 0x0002_0000;
    #[cfg(target_os = "linux")]
    const O_NOCTTY: c_int = 0x0100;
    const O_RDWR: c_int = 2;
    const O_NONBLOCK: c_int = {
        #[cfg(target_os = "macos")]
        {
            0x0004
        }
        #[cfg(target_os = "linux")]
        {
            0x0800
        }
    };
    const F_GETFL: c_int = 3;
    const F_SETFL: c_int = 4;

    unsafe extern "C" {
        fn posix_openpt(flags: c_int) -> c_int;
        fn grantpt(fd: c_int) -> c_int;
        fn unlockpt(fd: c_int) -> c_int;
        fn ptsname(fd: c_int) -> *const c_char;
        fn open(path: *const c_char, oflag: c_int, ...) -> c_int;
        fn close(fd: c_int) -> c_int;
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        fn read(fd: c_int, buf: *mut std::ffi::c_void, count: usize) -> isize;
        fn write(fd: c_int, buf: *const std::ffi::c_void, count: usize) -> isize;
        fn setsid() -> c_int;
    }

    fn open_pty_pair(cols: u16, rows: u16, xpx: u16, ypx: u16) -> (RawFd, RawFd) {
        // SAFETY: Standard POSIX PTY setup sequence with error checking on every call.
        unsafe {
            let master = posix_openpt(O_RDWR | O_NOCTTY);
            assert!(master >= 0, "posix_openpt failed");
            assert_eq!(grantpt(master), 0, "grantpt failed");
            assert_eq!(unlockpt(master), 0, "unlockpt failed");
            let name_ptr = ptsname(master);
            assert!(!name_ptr.is_null(), "ptsname returned null");
            let slave_path = CStr::from_ptr(name_ptr);
            let slave = open(slave_path.as_ptr(), O_RDWR | O_NOCTTY);
            assert!(slave >= 0, "open slave pty failed");
            let ws = Winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: xpx,
                ws_ypixel: ypx,
            };
            assert_eq!(ioctl(master, TIOCSWINSZ, &ws), 0, "TIOCSWINSZ failed");
            let flags = fcntl(master, F_GETFL);
            assert!(flags >= 0);
            assert_eq!(fcntl(master, F_SETFL, flags | O_NONBLOCK), 0);
            (master, slave)
        }
    }

    fn drain_pty_until_sync_end(
        master: RawFd,
        idle_quiet: Duration,
        max_wait: Duration,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        let start = Instant::now();
        let mut last_data = Instant::now();
        let mut saw_sync_end = false;
        loop {
            // SAFETY: `master` is a valid non-blocking PTY master fd.
            let n = unsafe { read(master, buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                out.extend_from_slice(&buf[..n as usize]);
                if out
                    .windows(SYNC_END.len())
                    .any(|w| w == SYNC_END.as_bytes())
                {
                    saw_sync_end = true;
                }
                last_data = Instant::now();
                continue;
            }
            if saw_sync_end && last_data.elapsed() >= idle_quiet {
                break;
            }
            if start.elapsed() >= max_wait {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        out
    }

    fn read_window(master: RawFd, dur: Duration) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        let end = Instant::now() + dur;
        while Instant::now() < end {
            // SAFETY: `master` is a valid non-blocking PTY master fd.
            let n = unsafe { read(master, buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                out.extend_from_slice(&buf[..n as usize]);
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        out
    }

    fn write_all_pty(master: RawFd, bytes: &[u8]) {
        let mut off = 0;
        while off < bytes.len() {
            // SAFETY: `master` is a valid PTY master fd.
            let n = unsafe { write(master, bytes[off..].as_ptr().cast(), bytes.len() - off) };
            if n > 0 {
                off += n as usize;
            } else {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    /// Child entrypoint invoked over a real slave PTY by `real_pty_idle_zero_bytes_sync_frames_and_teardown`.
    #[test]
    #[ignore = "internal child entrypoint for real PTY test"]
    fn pty_child_entry() {
        let path = std::env::var("HORTUS_PTY_TEST_DOC").expect("doc path");
        run_interactive(RunOptions {
            path: Path::new(&path),
            explicit_path: true,
            mode: Some(Mode::Edit),
            proto_arg: Some(ProtoArg::Kitty),
            lang: Some(Lang::En),
            theme: Some("catppuccin_mocha"),
            keymap: None,
        })
        .expect("interactive TUI run failed");
    }

    fn verify_placeholders_have_doc_bg_and_no_underline(stream: &str, doc_bg: Rgb) {
        let expected_bg = format!("48;2;{};{};{}", doc_bg.r, doc_bg.g, doc_bg.b);
        let bytes = stream.as_bytes();
        let mut i = 0;
        let mut in_sync = false;
        let mut cur_bg: Option<String> = None;
        let mut underline_on = false;
        let mut placeholder_count = 0usize;
        let mut upload_pos = None;
        let mut placement_pos = None;
        let mut first_placeholder_pos = None;

        while i < bytes.len() {
            if bytes[i] == 0x1b && i + 1 < bytes.len() {
                match bytes[i + 1] {
                    b'[' => {
                        let start = i + 2;
                        let mut end = start;
                        while end < bytes.len() && !(0x40..=0x7E).contains(&bytes[end]) {
                            end += 1;
                        }
                        if end < bytes.len() {
                            let params = &stream[start..end];
                            let final_b = bytes[end];
                            if final_b == b'h' && params == "?2026" {
                                assert!(!in_sync, "nested CSI ?2026h detected");
                                in_sync = true;
                            } else if final_b == b'l' && params == "?2026" {
                                assert!(in_sync, "unmatched CSI ?2026l detected");
                                in_sync = false;
                            } else if final_b == b'm' {
                                let parts: Vec<&str> = if params.is_empty() {
                                    vec!["0"]
                                } else {
                                    params.split(';').collect()
                                };
                                let mut p = 0;
                                while p < parts.len() {
                                    match parts[p] {
                                        "0" => {
                                            cur_bg = None;
                                            underline_on = false;
                                        }
                                        "4" | "4:1" | "4:2" | "4:3" => underline_on = true,
                                        "24" => underline_on = false,
                                        "49" => cur_bg = None,
                                        "48" if parts.get(p + 1) == Some(&"2")
                                            && p + 4 < parts.len() =>
                                        {
                                            cur_bg = Some(format!(
                                                "48;2;{};{};{}",
                                                parts[p + 2],
                                                parts[p + 3],
                                                parts[p + 4]
                                            ));
                                            p += 4;
                                        }
                                        "38" if parts.get(p + 1) == Some(&"2") => p += 4,
                                        "58" if parts.get(p + 1) == Some(&"2") => p += 4,
                                        _ => {}
                                    }
                                    p += 1;
                                }
                            }
                            i = end + 1;
                            continue;
                        }
                    }
                    b'_' => {
                        let start = i;
                        if let Some(rel) = stream[i..].find("\x1b\\") {
                            let apc = &stream[i..i + rel + 2];
                            if apc.contains("a=t,") && upload_pos.is_none() {
                                upload_pos = Some(start);
                            }
                            if apc.contains("a=p,U=1,") && placement_pos.is_none() {
                                placement_pos = Some(start);
                            }
                            i += rel + 2;
                            continue;
                        }
                    }
                    b']' => {
                        if let Some(rel_st) = stream[i..].find("\x1b\\") {
                            let rel_bel = stream[i..].find('\x07');
                            if let Some(b) = rel_bel
                                && b < rel_st
                            {
                                i += b + 1;
                            } else {
                                i += rel_st + 2;
                            }
                            continue;
                        }
                    }
                    _ => {}
                }
            }
            let ch = stream[i..].chars().next().unwrap();
            if ch == '\u{10EEEE}' {
                assert!(in_sync, "placeholder written outside CSI ?2026h/l frame");
                if first_placeholder_pos.is_none() {
                    first_placeholder_pos = Some(i);
                }
                assert_eq!(
                    cur_bg.as_deref(),
                    Some(expected_bg.as_str()),
                    "placeholder missing theme doc_bg {expected_bg} at byte {i} (got {cur_bg:?})"
                );
                assert!(
                    !underline_on,
                    "placeholder must never carry SGR 4 underline"
                );
                placeholder_count += 1;
            }
            i += ch.len_utf8();
        }

        assert!(!in_sync, "unclosed CSI ?2026h in PTY stream");
        assert!(
            placeholder_count > 0,
            "expected Kitty placeholder cells in PTY frame"
        );
        let fp = first_placeholder_pos.unwrap();
        let up = upload_pos.expect("expected a=t upload before placeholder");
        let pl = placement_pos.expect("expected a=p,U=1 placement before placeholder");
        assert!(
            up < fp,
            "upload byte {up} must precede placeholder byte {fp}"
        );
        assert!(
            pl < fp,
            "placement byte {pl} must precede placeholder byte {fp}"
        );
    }

    #[test]
    fn real_pty_idle_zero_bytes_sync_frames_and_teardown() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("cfg");
        let data = tmp.path().join("data");
        let cache = tmp.path().join("cache");
        fs::create_dir_all(&cfg).unwrap();
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&cache).unwrap();
        let doc = tmp.path().join("live.md");
        fs::write(
            &doc,
            "\
# Live

Inline $\\Delta t \\le 16\\text{ ms}$.

```mermaid
flowchart LR
  A[Input] --> B[Render]
```
",
        )
        .unwrap();

        let (master, slave) = open_pty_pair(144, 42, 2448, 1470);
        // SAFETY: `slave` is an owned PTY slave fd duplicated across stdin/stdout/stderr.
        let (stdin_fd, stdout_fd, stderr_fd) = unsafe {
            let dup = |fd: RawFd| {
                let c = fcntl(fd, 0, 0); // F_DUPFD = 0
                assert!(c >= 0, "F_DUPFD failed");
                c
            };
            (
                Stdio::from_raw_fd(dup(slave)),
                Stdio::from_raw_fd(dup(slave)),
                Stdio::from_raw_fd(slave),
            )
        };

        let exe = std::env::current_exe().unwrap();
        let mut cmd = Command::new(exe);
        cmd.args([
            "--exact",
            "unix_pty::pty_child_entry",
            "--ignored",
            "--nocapture",
        ])
        .env("HORTUS_PTY_TEST_DOC", &doc)
        .env("HORTUS_CONFIG_DIR", &cfg)
        .env("HORTUS_DATA_DIR", &data)
        .env("HORTUS_CACHE_DIR", &cache)
        .env("TERM", "xterm-kitty")
        .env_remove("TMUX")
        .env_remove("STY")
        .env_remove("ZELLIJ")
        .env_remove("NO_COLOR")
        .env_remove("CLICOLOR")
        .env_remove("CLICOLOR_FORCE")
        .env_remove("FORCE_COLOR")
        .stdin(stdin_fd)
        .stdout(stdout_fd)
        .stderr(stderr_fd);
        // SAFETY: Only async-signal-safe `setsid` and `ioctl(TIOCSCTTY)` run before `exec`.
        unsafe {
            cmd.pre_exec(|| {
                if setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let _ = ioctl(0, TIOCSCTTY, 0 as c_int);
                Ok(())
            });
        }
        let mut child = cmd.spawn().expect("spawn PTY child");

        let init_bytes =
            drain_pty_until_sync_end(master, Duration::from_millis(250), Duration::from_secs(10));
        let init_str = String::from_utf8_lossy(&init_bytes);
        assert!(init_str.contains(BRACKETED_PASTE_ENABLE), "missing ?2004h");
        assert!(
            init_str.contains(KEYBOARD_ENHANCE_ENABLE),
            "missing CSI > 1 u keyboard enhancement enable"
        );
        assert!(
            !init_str.contains("\x1b[?1003h"),
            "must not enable ?1003h hover tracking"
        );
        assert_eq!(
            init_str.matches(SYNC_BEGIN).count(),
            init_str.matches(SYNC_END).count(),
            "unbalanced sync frame markers"
        );
        assert!(
            init_str.contains(SYNC_BEGIN),
            "expected at least one synced frame"
        );
        verify_placeholders_have_doc_bg_and_no_underline(&init_str, CATPPUCCIN_MOCHA.doc_bg);

        // Idle >= 800 ms must emit 0 bytes.
        let idle = read_window(master, Duration::from_millis(900));
        assert_eq!(
            idle.len(),
            0,
            "idle PTY emitted {} unexpected bytes: {:?}",
            idle.len(),
            String::from_utf8_lossy(&idle)
        );

        // 50 SGR mouse hover events must emit 0 bytes.
        let mut hover = String::new();
        for x in 1..=50 {
            hover.push_str(&format!("\x1b[<35;{x};5M"));
        }
        write_all_pty(master, hover.as_bytes());
        let after_hover = read_window(master, Duration::from_millis(350));
        assert_eq!(
            after_hover.len(),
            0,
            "50 mouse-move events emitted {} unexpected bytes",
            after_hover.len()
        );

        // Kitty CSI u Ctrl+, (`\x1b[44;5u`) opens the Settings panel.
        write_all_pty(master, b"\x1b[44;5u");
        let settings_bytes =
            drain_pty_until_sync_end(master, Duration::from_millis(250), Duration::from_secs(5));
        let settings_str = String::from_utf8_lossy(&settings_bytes);
        assert!(
            settings_str.contains("Settings") && settings_str.contains("Appearance"),
            "Ctrl+, must redraw Settings panel, got {settings_str:?}"
        );

        // Kitty CSI u Escape (`\x1b[27u`) closes Settings and restores the document view.
        write_all_pty(master, b"\x1b[27u");
        let closed_bytes =
            drain_pty_until_sync_end(master, Duration::from_millis(250), Duration::from_secs(5));
        let closed_str = String::from_utf8_lossy(&closed_bytes);
        assert!(
            closed_str.contains("Live"),
            "Esc must repaint the document after closing Settings, got {closed_str:?}"
        );
        assert!(
            !closed_str.contains("Settings") && !closed_str.contains("Appearance"),
            "Settings panel must be closed after Esc, got {closed_str:?}"
        );

        // Quit cleanly via Ctrl+Q and verify full terminal teardown.
        write_all_pty(master, b"\x11");
        let teardown_bytes = read_window(master, Duration::from_millis(800));
        let status = child.wait().expect("wait child");
        // SAFETY: `master` is uniquely owned by this test.
        unsafe { close(master) };
        assert!(status.success(), "child exited with {status}");
        let td = String::from_utf8_lossy(&teardown_bytes);
        assert!(
            td.contains(BRACKETED_PASTE_DISABLE),
            "missing ?2004l in teardown"
        );
        assert!(
            td.contains(MOUSE_DISABLE),
            "missing mouse disable in teardown"
        );
        assert!(td.contains(CURSOR_SHOW), "missing ?25h in teardown");
        assert!(
            td.contains(KEYBOARD_ENHANCE_DISABLE),
            "missing CSI < 1 u keyboard enhancement disable in teardown"
        );
        assert!(td.contains(ALT_SCREEN_LEAVE), "missing ?1049l in teardown");
        assert!(td.contains(SGR_RESET), "missing SGR reset in teardown");
        assert!(
            td.contains("a=d,d=I,i="),
            "missing Kitty image delete in teardown"
        );
    }
}
