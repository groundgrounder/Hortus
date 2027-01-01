// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Sole terminal output committer (`CSI ?2026h/l`) and staged RAII `TerminalGuard`.

use crate::tty::{
    ALT_SCREEN_ENTER, ALT_SCREEN_LEAVE, BRACKETED_PASTE_DISABLE, BRACKETED_PASTE_ENABLE,
    CLEAR_SCREEN_HOME, CURSOR_HIDE, CURSOR_RESET_SHAPE, CURSOR_SHOW, CellMetrics, CursorShape,
    FrameImageRef, ImageRegistry, KEYBOARD_ENHANCE_DISABLE, KEYBOARD_ENHANCE_ENABLE, MOUSE_DISABLE,
    MOUSE_ENABLE, Proto, SGR_RESET, SYNC_BEGIN, SYNC_END, encode_osc52, encode_osc66_heading,
    encode_virtual_delete, probe_cell_metrics, supports_kitty_keyboard_from_env,
};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use ratatui_core::backend::Backend as _;
use ratatui_core::buffer::{Cell, CellDiffOption};
use ratatui_core::layout::{Position, Rect};
use ratatui_core::terminal::{Frame, Terminal, TerminalOptions, Viewport};
use ratatui_crossterm::CrosstermBackend;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io::{self, Write};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

static PANIC_TTY_ACTIVE: AtomicBool = AtomicBool::new(false);
static PANIC_RAW_MODE: AtomicBool = AtomicBool::new(false);
static PANIC_ALT_SCREEN: AtomicBool = AtomicBool::new(false);
static PANIC_MOUSE_CAPTURE: AtomicBool = AtomicBool::new(false);
static PANIC_BRACKETED_PASTE: AtomicBool = AtomicBool::new(false);
static PANIC_KEYBOARD_ENHANCED: AtomicBool = AtomicBool::new(false);
static PANIC_CURSOR_HIDDEN: AtomicBool = AtomicBool::new(false);
static PANIC_CURSOR_SHAPE_MODIFIED: AtomicBool = AtomicBool::new(false);
static PANIC_SYNC_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Best-effort synchronous terminal restore invoked from the panic hook before printing traces.
pub fn restore_terminal_on_panic() {
    if !PANIC_TTY_ACTIVE.swap(false, Ordering::AcqRel) {
        return;
    }
    let alt = PANIC_ALT_SCREEN.swap(false, Ordering::AcqRel);
    let sync = PANIC_SYNC_ACTIVE.swap(false, Ordering::AcqRel);
    let kbd = PANIC_KEYBOARD_ENHANCED.swap(false, Ordering::AcqRel);
    let shape = PANIC_CURSOR_SHAPE_MODIFIED.swap(false, Ordering::AcqRel);
    let paste = PANIC_BRACKETED_PASTE.swap(false, Ordering::AcqRel);
    let mouse = PANIC_MOUSE_CAPTURE.swap(false, Ordering::AcqRel);
    let hidden = PANIC_CURSOR_HIDDEN.swap(false, Ordering::AcqRel);
    let raw = PANIC_RAW_MODE.swap(false, Ordering::AcqRel);

    let mut out = io::stdout();
    if sync || alt {
        let _ = out.write_all(SYNC_END.as_bytes());
    }
    if kbd {
        let _ = out.write_all(KEYBOARD_ENHANCE_DISABLE.as_bytes());
    }
    if alt || shape {
        let _ = out.write_all(CURSOR_RESET_SHAPE.as_bytes());
    }
    let _ = out.write_all(SGR_RESET.as_bytes());
    if paste {
        let _ = out.write_all(BRACKETED_PASTE_DISABLE.as_bytes());
    }
    if mouse {
        let _ = out.write_all(MOUSE_DISABLE.as_bytes());
    }
    if hidden || alt {
        let _ = out.write_all(CURSOR_SHOW.as_bytes());
    }
    if alt {
        let _ = out.write_all(ALT_SCREEN_LEAVE.as_bytes());
    }
    let _ = out.flush();
    if raw {
        let _ = disable_raw_mode();
    }
}

#[derive(Clone, Default)]
struct SharedBuf(Rc<RefCell<Vec<u8>>>);

impl Write for SharedBuf {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Osc66Payload<'a> {
    pub screen_row: u16,
    pub screen_col: u16,
    pub scale: u8,
    pub text: &'a str,
    pub fg: crate::theme::Rgb,
    pub bg: crate::theme::Rgb,
    pub ansi: bool,
}

pub struct FrameCommit<'a> {
    pub proto: Proto,
    pub images: Vec<FrameImageRef<'a>>,
    pub osc66: Vec<Osc66Payload<'a>>,
    pub clipboard_osc52: Option<&'a str>,
    pub in_tmux: bool,
    pub cursor: Option<(u16, u16)>,
    pub cursor_shape: CursorShape,
}

/// Staged RAII terminal lifecycle owner.
///
/// Each mode flag is flipped only after activation succeeds; `Drop` independently restores
/// every active mode so mid-init errors, panics, and normal exits leave the terminal clean.
pub struct TerminalGuard {
    raw_mode: bool,
    alt_screen: bool,
    mouse_capture: bool,
    mouse_enabled: bool,
    bracketed_paste: bool,
    keyboard_enhanced: bool,
    allow_keyboard_enhance: bool,
    cursor_hidden: bool,
    cursor_shape_modified: bool,
    sync_active: bool,
    drop_to_stdout: bool,
    pub registry: ImageRegistry,
    pub proto: Proto,
    pub cell_metrics: CellMetrics,
}

impl TerminalGuard {
    pub fn enter(proto: Proto) -> Result<Self, String> {
        Self::enter_with_options(proto, true, supports_kitty_keyboard_from_env())
    }

    pub fn enter_with_options(
        proto: Proto,
        mouse_enabled: bool,
        allow_keyboard_enhance: bool,
    ) -> Result<Self, String> {
        if proto == Proto::Kitty {
            // Kitty placeholders require RGB SGR (`38;2`/`48;2`/`58;2`) even when NO_COLOR is set.
            crossterm::style::force_color_output(true);
        }
        let mut guard = Self {
            raw_mode: false,
            alt_screen: false,
            mouse_capture: false,
            mouse_enabled,
            bracketed_paste: false,
            keyboard_enhanced: false,
            allow_keyboard_enhance,
            cursor_hidden: false,
            cursor_shape_modified: false,
            sync_active: false,
            drop_to_stdout: true,
            registry: ImageRegistry::default(),
            proto,
            cell_metrics: probe_cell_metrics(),
        };
        enable_raw_mode().map_err(|e| e.to_string())?;
        guard.raw_mode = true;
        guard.sync_panic_state();

        let mut out = io::stdout();
        write_and_flush(&mut out, ALT_SCREEN_ENTER).map_err(|e| e.to_string())?;
        guard.alt_screen = true;
        guard.sync_panic_state();

        if mouse_enabled {
            // Enable button/scroll/drag + SGR coordinates without `?1003h` hover spam.
            write_and_flush(&mut out, MOUSE_ENABLE).map_err(|e| e.to_string())?;
            guard.mouse_capture = true;
            guard.sync_panic_state();
        }

        write_and_flush(&mut out, BRACKETED_PASTE_ENABLE).map_err(|e| e.to_string())?;
        guard.bracketed_paste = true;
        guard.sync_panic_state();

        write_and_flush(&mut out, CURSOR_HIDE).map_err(|e| e.to_string())?;
        guard.cursor_hidden = true;
        guard.sync_panic_state();

        if allow_keyboard_enhance {
            write_and_flush(&mut out, KEYBOARD_ENHANCE_ENABLE).map_err(|e| e.to_string())?;
            guard.keyboard_enhanced = true;
            guard.sync_panic_state();
        }

        Ok(guard)
    }

    pub fn mouse_capture_active(&self) -> bool {
        self.mouse_capture
    }

    pub fn keyboard_enhanced_active(&self) -> bool {
        self.keyboard_enhanced
    }

    /// Dynamically enables or disables SGR mouse capture and keeps panic/teardown state synced.
    pub fn set_mouse_capture(&mut self, out: &mut impl Write, enabled: bool) -> Result<(), String> {
        self.mouse_enabled = enabled;
        if enabled && !self.mouse_capture {
            write_and_flush(out, MOUSE_ENABLE).map_err(|e| e.to_string())?;
            self.mouse_capture = true;
            self.sync_panic_state();
        } else if !enabled && self.mouse_capture {
            write_and_flush(out, MOUSE_DISABLE).map_err(|e| e.to_string())?;
            self.mouse_capture = false;
            self.sync_panic_state();
        }
        Ok(())
    }

    fn sync_panic_state(&self) {
        if !self.drop_to_stdout {
            return;
        }
        let any = self.raw_mode
            || self.alt_screen
            || self.mouse_capture
            || self.bracketed_paste
            || self.keyboard_enhanced
            || self.cursor_hidden
            || self.cursor_shape_modified
            || self.sync_active;
        PANIC_RAW_MODE.store(self.raw_mode, Ordering::Release);
        PANIC_ALT_SCREEN.store(self.alt_screen, Ordering::Release);
        PANIC_MOUSE_CAPTURE.store(self.mouse_capture, Ordering::Release);
        PANIC_BRACKETED_PASTE.store(self.bracketed_paste, Ordering::Release);
        PANIC_KEYBOARD_ENHANCED.store(self.keyboard_enhanced, Ordering::Release);
        PANIC_CURSOR_HIDDEN.store(self.cursor_hidden, Ordering::Release);
        PANIC_CURSOR_SHAPE_MODIFIED.store(self.cursor_shape_modified, Ordering::Release);
        PANIC_SYNC_ACTIVE.store(self.sync_active, Ordering::Release);
        PANIC_TTY_ACTIVE.store(any, Ordering::Release);
    }

    /// Creates a detached guard for off-terminal frame capture without mutating host TTY state.
    pub fn detached(proto: Proto, cell_metrics: CellMetrics) -> Self {
        Self::detached_with_options(proto, cell_metrics, false, false)
    }

    /// Creates a detached guard configured with mouse and keyboard-enhancement flags.
    pub fn detached_with_options(
        proto: Proto,
        cell_metrics: CellMetrics,
        mouse_enabled: bool,
        allow_keyboard_enhance: bool,
    ) -> Self {
        Self {
            raw_mode: false,
            alt_screen: false,
            mouse_capture: false,
            mouse_enabled,
            bracketed_paste: false,
            keyboard_enhanced: false,
            allow_keyboard_enhance,
            cursor_hidden: false,
            cursor_shape_modified: false,
            sync_active: false,
            drop_to_stdout: false,
            registry: ImageRegistry::default(),
            proto,
            cell_metrics,
        }
    }

    pub fn refresh_cell_metrics(&mut self) -> bool {
        let next = probe_cell_metrics();
        if next != self.cell_metrics {
            self.cell_metrics = next;
            true
        } else {
            false
        }
    }

    /// Writes the exact teardown sequence into `out` (also used by unit tests).
    pub fn write_teardown_into(&mut self, out: &mut impl Write) {
        let guard_alt_screen = self.alt_screen;
        if self.sync_active || self.alt_screen {
            let _ = out.write_all(SYNC_END.as_bytes());
            self.sync_active = false;
        }
        if self.keyboard_enhanced {
            let _ = out.write_all(KEYBOARD_ENHANCE_DISABLE.as_bytes());
            self.keyboard_enhanced = false;
        }
        if guard_alt_screen || self.cursor_shape_modified {
            let _ = out.write_all(CURSOR_RESET_SHAPE.as_bytes());
            self.cursor_shape_modified = false;
        }
        let _ = out.write_all(SGR_RESET.as_bytes());
        for id in self.registry.drain_all_for_teardown() {
            let _ = out.write_all(encode_virtual_delete(id).as_bytes());
        }
        if self.bracketed_paste {
            let _ = out.write_all(BRACKETED_PASTE_DISABLE.as_bytes());
            self.bracketed_paste = false;
        }
        if self.mouse_capture {
            let _ = out.write_all(MOUSE_DISABLE.as_bytes());
            self.mouse_capture = false;
        }
        if self.cursor_hidden || self.alt_screen {
            let _ = out.write_all(CURSOR_SHOW.as_bytes());
            self.cursor_hidden = false;
        }
        if self.alt_screen {
            let _ = out.write_all(ALT_SCREEN_LEAVE.as_bytes());
            self.alt_screen = false;
        }
        let _ = out.flush();
        self.sync_panic_state();
    }

    /// Re-enters alt-screen, optional mouse capture, bracketed paste, hidden cursor, and optional
    /// Kitty keyboard enhancement into `out`.
    pub fn write_resume_into(&mut self, out: &mut impl Write) -> Result<(), String> {
        write_and_flush(out, ALT_SCREEN_ENTER).map_err(|e| e.to_string())?;
        self.alt_screen = true;
        self.sync_panic_state();
        if self.mouse_enabled {
            write_and_flush(out, MOUSE_ENABLE).map_err(|e| e.to_string())?;
            self.mouse_capture = true;
            self.sync_panic_state();
        }
        write_and_flush(out, BRACKETED_PASTE_ENABLE).map_err(|e| e.to_string())?;
        self.bracketed_paste = true;
        self.sync_panic_state();
        write_and_flush(out, CURSOR_HIDE).map_err(|e| e.to_string())?;
        self.cursor_hidden = true;
        self.sync_panic_state();
        if self.allow_keyboard_enhance {
            write_and_flush(out, KEYBOARD_ENHANCE_ENABLE).map_err(|e| e.to_string())?;
            self.keyboard_enhanced = true;
            self.sync_panic_state();
        }
        self.refresh_cell_metrics();
        Ok(())
    }

    /// Restores the host terminal completely before spawning an interactive child editor.
    pub fn suspend_for_child(&mut self, out: &mut impl Write) -> Result<(), String> {
        self.write_teardown_into(out);
        if self.raw_mode {
            disable_raw_mode().map_err(|e| e.to_string())?;
            self.raw_mode = false;
        }
        self.sync_panic_state();
        Ok(())
    }

    /// Re-acquires all interactive terminal modes after a child editor exits.
    pub fn resume_after_child(&mut self, out: &mut impl Write) -> Result<(), String> {
        if self.proto == Proto::Kitty {
            crossterm::style::force_color_output(true);
        }
        if self.drop_to_stdout && !self.raw_mode {
            enable_raw_mode().map_err(|e| e.to_string())?;
            self.raw_mode = true;
            self.sync_panic_state();
        }
        self.write_resume_into(out)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        if !self.drop_to_stdout {
            return;
        }
        let mut out = io::stdout();
        self.write_teardown_into(&mut out);
        if self.raw_mode {
            let _ = disable_raw_mode();
            self.raw_mode = false;
        }
        self.sync_panic_state();
    }
}

type Osc66Key = (
    u16,
    u16,
    u8,
    String,
    crate::theme::Rgb,
    crate::theme::Rgb,
    bool,
);

/// Sole frame committer wrapping every dirty frame inside one `CSI ?2026h`..`CSI ?2026l` write.
pub struct FrameWriter {
    terminal: Terminal<CrosstermBackend<SharedBuf>>,
    diff_buf: SharedBuf,
    last_area: Rect,
    frame_buf: Vec<u8>,
    last_cursor_shape: Option<CursorShape>,
    pending_clear_screen: bool,
    last_osc66: Vec<Osc66Key>,
    pending_osc_rows: Vec<(u16, Vec<Cell>)>,
}

impl FrameWriter {
    pub fn new(initial_area: Rect) -> Result<Self, String> {
        let diff_buf = SharedBuf(Rc::new(RefCell::new(Vec::with_capacity(16 * 1024))));
        let backend = CrosstermBackend::new(diff_buf.clone());
        let terminal = Terminal::with_options(
            backend,
            TerminalOptions {
                viewport: Viewport::Fixed(initial_area),
            },
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            terminal,
            diff_buf,
            last_area: initial_area,
            frame_buf: Vec::with_capacity(32 * 1024),
            last_cursor_shape: None,
            pending_clear_screen: false,
            last_osc66: Vec::new(),
            pending_osc_rows: Vec::new(),
        })
    }

    /// Invalidates cached frame state so the next render emits a full clean redraw and cursor shape.
    pub fn reset_after_resume(&mut self, area: Rect) -> Result<(), String> {
        self.diff_buf.0.borrow_mut().clear();
        let backend = CrosstermBackend::new(self.diff_buf.clone());
        self.terminal = Terminal::with_options(
            backend,
            TerminalOptions {
                viewport: Viewport::Fixed(area),
            },
        )
        .map_err(|e| e.to_string())?;
        self.last_area = area;
        self.last_cursor_shape = None;
        self.pending_clear_screen = true;
        self.last_osc66.clear();
        self.pending_osc_rows.clear();
        Ok(())
    }

    /// Renders one frame into the internal diff buffer using a fixed `area` snapshot.
    pub fn render<T>(
        &mut self,
        area: Rect,
        registry: &mut ImageRegistry,
        render_fn: impl FnOnce(&mut Frame<'_>, &mut ImageRegistry) -> (T, Option<(u16, u16)>),
    ) -> Result<(T, Option<(u16, u16)>), String> {
        if area != self.last_area {
            self.diff_buf.0.borrow_mut().clear();
            let backend = CrosstermBackend::new(self.diff_buf.clone());
            self.terminal = Terminal::with_options(
                backend,
                TerminalOptions {
                    viewport: Viewport::Fixed(area),
                },
            )
            .map_err(|e| e.to_string())?;
            self.last_area = area;
            self.pending_clear_screen = true;
            self.last_osc66.clear();
        }
        self.diff_buf.0.borrow_mut().clear();
        self.pending_osc_rows.clear();
        let osc_rows_to_capture: BTreeSet<u16> = self
            .last_osc66
            .iter()
            .flat_map(|(r, _, scale, _, _, _, _)| {
                let end = r
                    .saturating_add(u16::from((*scale).max(2)))
                    .min(area.bottom());
                *r..end
            })
            .collect();
        let (rendered, cursor) = {
            let mut frame = self.terminal.get_frame();
            let (rendered, cursor) = render_fn(&mut frame, registry);
            if let Some((cx, cy)) = cursor {
                frame.set_cursor_position((cx, cy));
            }
            for row_y in osc_rows_to_capture {
                let buf = frame.buffer_mut();
                let mut cells = Vec::with_capacity(area.width as usize);
                for x in area.x..area.right() {
                    if let Some(cell) = buf.cell((x, row_y)) {
                        cells.push(cell.clone());
                    }
                }
                self.pending_osc_rows.push((row_y, cells));
            }
            (rendered, cursor)
        };
        let cursor_pos = cursor.map(|(x, y)| Position::new(x, y));
        self.terminal
            .apply_buffer_with_cursor(cursor_pos)
            .map_err(|e| e.to_string())?;
        Ok((rendered, cursor))
    }

    /// Assembles uploads, placements, Ratatui's placeholder diff, OSC sequences, and cursor
    /// restoration inside a single `CSI ?2026h`..`CSI ?2026l` write to `out`.
    pub fn flush_frame(
        &mut self,
        guard: &mut TerminalGuard,
        out: &mut impl Write,
        commit: FrameCommit<'_>,
    ) -> Result<(), String> {
        self.frame_buf.clear();
        self.frame_buf.extend_from_slice(SYNC_BEGIN.as_bytes());
        guard.sync_active = true;

        if self.pending_clear_screen {
            self.frame_buf
                .extend_from_slice(CLEAR_SCREEN_HOME.as_bytes());
            self.pending_clear_screen = false;
        }
        if commit.cursor.is_some() && self.last_cursor_shape != Some(commit.cursor_shape) {
            self.frame_buf
                .extend_from_slice(commit.cursor_shape.decscusr().as_bytes());
            self.last_cursor_shape = Some(commit.cursor_shape);
            guard.cursor_shape_modified = true;
        }

        // 1. Emit deletes, LRU evictions, `a=t` uploads, and `a=p,U=1` placements BEFORE diffs.
        guard
            .registry
            .sync_frame_resources(&commit.images, commit.proto, &mut self.frame_buf);

        // 2. Append Ratatui's cell diff (sole writer of `U+10EEEE` placeholders) and cursor update.
        self.frame_buf.extend_from_slice(&self.diff_buf.0.borrow());

        // 3. Force-clear and repaint any 2-row region whose previous `OSC 66` heading changed.
        let mut touched_cursor = false;
        let force_reemit_osc = !self.diff_buf.0.borrow().is_empty();
        let cur_osc66: Vec<Osc66Key> = if commit.proto == Proto::Kitty {
            commit
                .osc66
                .iter()
                .map(|r| {
                    (
                        r.screen_row,
                        r.screen_col,
                        r.scale,
                        r.text.to_owned(),
                        r.fg,
                        r.bg,
                        r.ansi,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        let stale_rows: BTreeSet<u16> = self
            .last_osc66
            .iter()
            .filter(|prev| !cur_osc66.contains(prev))
            .flat_map(|(r, _, scale, _, _, _, _)| {
                let end = r
                    .saturating_add(u16::from((*scale).max(2)))
                    .min(self.last_area.bottom());
                *r..end
            })
            .collect();
        if !stale_rows.is_empty() {
            let mut repaint_buf = Vec::with_capacity(stale_rows.len() * 256);
            for &row_y in &stale_rows {
                let _ = write!(self.frame_buf, "\x1b[{};1H\x1b[2K", row_y + 1);
                if let Some((_, cells)) = self.pending_osc_rows.iter().find(|(y, _)| *y == row_y) {
                    repaint_buf.clear();
                    let mut backend = CrosstermBackend::new(&mut repaint_buf);
                    let updates = cells.iter().enumerate().filter_map(|(dx, cell)| {
                        (cell.diff_option != CellDiffOption::Skip).then_some((
                            self.last_area.x + dx as u16,
                            row_y,
                            cell,
                        ))
                    });
                    let _ = backend.draw(updates);
                    let _ = ratatui_core::backend::Backend::flush(&mut backend);
                    self.frame_buf.extend_from_slice(&repaint_buf);
                }
            }
            touched_cursor = true;
        }
        self.pending_osc_rows.clear();

        // 4. Emit optional `OSC 66` scaled headings only when changed or redrawn, plus `OSC 52`.
        if commit.proto == Proto::Kitty {
            for (run, key) in commit.osc66.iter().zip(cur_osc66.iter()) {
                let unchanged = !force_reemit_osc && self.last_osc66.contains(key);
                if unchanged {
                    continue;
                }
                let seq = encode_osc66_heading(
                    run.scale,
                    run.text,
                    run.screen_row,
                    run.screen_col,
                    run.fg,
                    run.bg,
                    run.ansi,
                );
                self.frame_buf.extend_from_slice(seq.as_bytes());
                touched_cursor = true;
            }
        }
        self.last_osc66 = cur_osc66;
        if let Some(clip) = commit.clipboard_osc52 {
            let (seq, _) = encode_osc52(clip, commit.in_tmux);
            self.frame_buf.extend_from_slice(seq.as_bytes());
            touched_cursor = true;
        }

        // 5. Restore hardware cursor position inside the sync block if OSC or repaint moved it.
        if touched_cursor && let Some((cx, cy)) = commit.cursor {
            let _ = write!(self.frame_buf, "\x1b[{};{}H", cy + 1, cx + 1);
        }

        self.frame_buf.extend_from_slice(SYNC_END.as_bytes());
        let res = out
            .write_all(&self.frame_buf)
            .and_then(|()| out.flush())
            .map_err(|e| e.to_string());
        guard.sync_active = false;
        res
    }

    /// Convenience helper flushing directly to stdout.
    pub fn flush_stdout(
        &mut self,
        guard: &mut TerminalGuard,
        commit: FrameCommit<'_>,
    ) -> Result<(), String> {
        let mut out = io::stdout();
        self.flush_frame(guard, &mut out, commit)
    }
}

fn write_and_flush(out: &mut impl Write, seq: &str) -> io::Result<()> {
    out.write_all(seq.as_bytes())?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::CATPPUCCIN_MOCHA;

    #[test]
    fn frame_writer_wraps_sync_orders_uploads_before_placeholders_and_restores_cursor() {
        let area = Rect::new(0, 0, 20, 4);
        let mut writer = FrameWriter::new(area).unwrap();
        let mut guard = TerminalGuard {
            raw_mode: false,
            alt_screen: true,
            mouse_capture: true,
            mouse_enabled: true,
            bracketed_paste: true,
            keyboard_enhanced: true,
            allow_keyboard_enhance: true,
            cursor_hidden: true,
            cursor_shape_modified: false,
            sync_active: false,
            drop_to_stdout: false,
            registry: ImageRegistry::default(),
            proto: Proto::Kitty,
            cell_metrics: CellMetrics::DEFAULT,
        };
        let mut out = Vec::new();
        let img_id = guard.registry.id_for(crate::tty::ImageAssetKey::new(
            crate::tty::AssetKind::Diagram,
            "a",
            16,
            32,
            560,
            1,
        ));
        let (_, cursor) = writer
            .render(area, &mut guard.registry, |frame, _reg| {
                if let Some(cell) = frame.buffer_mut().cell_mut((0, 1)) {
                    cell.set_symbol("\u{10EEEE}\u{0305}\u{0305}");
                    cell.set_fg(crate::tty::image_id_fg(img_id));
                    cell.set_bg(CATPPUCCIN_MOCHA.doc_bg_color());
                    cell.underline_color = crate::tty::placement_id_underline(1);
                }
                ((), Some((3, 2)))
            })
            .unwrap();
        writer
            .flush_frame(
                &mut guard,
                &mut out,
                FrameCommit {
                    proto: Proto::Kitty,
                    images: vec![FrameImageRef {
                        image_id: img_id,
                        placement_id: 1,
                        cols: 1,
                        rows: 1,
                        png: b"PNG",
                    }],
                    osc66: vec![Osc66Payload {
                        screen_row: 0,
                        screen_col: 0,
                        scale: 2,
                        text: "Hi",
                        fg: CATPPUCCIN_MOCHA.heading_fg,
                        bg: CATPPUCCIN_MOCHA.doc_bg,
                        ansi: false,
                    }],
                    clipboard_osc52: None,
                    in_tmux: false,
                    cursor,
                    cursor_shape: CursorShape::Bar,
                },
            )
            .unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.starts_with(SYNC_BEGIN));
        assert!(s.ends_with(SYNC_END));
        assert!(s.contains(crate::tty::CURSOR_STEADY_BAR));
        let up_pos = s.find("a=t,f=100,").unwrap();
        let pl_pos = s.find("a=p,U=1,").unwrap();
        let ph_pos = s.find('\u{10EEEE}').unwrap();
        assert!(up_pos < ph_pos && pl_pos < ph_pos);
        assert!(s.contains("\x1b[3;4H\x1b[?2026l"));

        let mut teardown = Vec::new();
        guard.write_teardown_into(&mut teardown);
        let td = String::from_utf8(teardown).unwrap();
        assert!(td.contains(SYNC_END));
        assert!(td.contains(KEYBOARD_ENHANCE_DISABLE));
        assert!(td.contains(CURSOR_RESET_SHAPE));
        assert!(td.contains(SGR_RESET));
        assert!(td.contains(BRACKETED_PASTE_DISABLE));
        assert!(td.contains(MOUSE_DISABLE));
        assert!(td.contains(CURSOR_SHOW));
        assert!(td.contains(ALT_SCREEN_LEAVE));
        assert!(td.contains(&format!("a=d,d=I,i={img_id}")));
    }
}
