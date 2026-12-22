// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 零外部依赖 X11 XTEST 真实硬件指针/键盘事件注入器（仅 `#[cfg(test)]`）：
//! 直接通过 `$DISPLAY` Unix 域套接字与 `$XAUTHORITY` MIT-MAGIC-COOKIE-1 认证向私有 Xvfb
//! 发送真实 `XTestFakeInput` 事件（移动、单击、双击、拖拽、滚轮、快捷键），让事件完整穿透
//! X11 -> GDK4 -> GTK4 真实派发链路（`Window -> edit_view -> GtkTextViewChild -> LiveBlockSlot -> inner_tv`），
//! 并附带 GLib Critical/Warning 零日志守卫。

use gtk4::gdk;
use gtk4::glib;
use gtk4::graphene;
use gtk4::prelude::*;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, Once, Weak};
use std::time::Duration;

/// 在测试区间内监听 GTK / GDK / GLib / Adwaita 的 Warning 与 Critical 日志，结束时可断言零告警。
type LogMessages = Mutex<Vec<String>>;
static STRUCTURED_LOGS: Mutex<Vec<Weak<LogMessages>>> = Mutex::new(Vec::new());
static STRUCTURED_LOG_WRITER: Once = Once::new();
const LOG_DOMAINS: [&str; 6] = ["Gtk", "Gdk", "GLib", "GLib-GObject", "Adwaita", "Pango"];

pub(crate) struct GtkLogGuard {
    messages: Arc<Mutex<Vec<String>>>,
    handlers: Vec<(&'static str, glib::LogHandlerId)>,
}

fn is_known_gtk418_upstream_warning(domain: &str, level: glib::LogLevel, message: &str) -> bool {
    is_known_gtk418_warning_for_version(
        gtk4::major_version(),
        gtk4::minor_version(),
        domain,
        level,
        message,
    )
}

fn is_known_gtk418_warning_for_version(
    major: u32,
    minor: u32,
    domain: &str,
    level: glib::LogLevel,
    message: &str,
) -> bool {
    if major != 4 || minor >= 20 {
        return false;
    }
    if domain != "Gtk" || level != glib::LogLevel::Warning {
        return false;
    }
    message.starts_with("Broken accounting of active state for widget ")
        || (message.starts_with("Trying to snapshot GtkGizmo ")
            && message.ends_with(" without a current allocation"))
}

impl GtkLogGuard {
    pub(crate) fn install() -> Self {
        let messages = Arc::new(Mutex::new(Vec::new()));
        STRUCTURED_LOG_WRITER.call_once(|| {
            glib::log_set_writer_func(|level, fields| {
                if matches!(
                    level,
                    glib::LogLevel::Warning | glib::LogLevel::Critical | glib::LogLevel::Error
                ) {
                    let field = |key| {
                        fields
                            .iter()
                            .find(|field| field.key() == key)
                            .and_then(|field| field.value_str())
                    };
                    if let Some(domain) =
                        field("GLIB_DOMAIN").filter(|domain| LOG_DOMAINS.contains(domain))
                    {
                        let message = field("MESSAGE").unwrap_or_default();
                        if !is_known_gtk418_upstream_warning(domain, level, message) {
                            let mut listeners = STRUCTURED_LOGS.lock().unwrap();
                            listeners.retain(|listener| {
                                let Some(sink) = listener.upgrade() else {
                                    return false;
                                };
                                sink.lock()
                                    .unwrap()
                                    .push(format!("[{domain}:{level:?}] {message}"));
                                true
                            });
                        }
                    }
                }
                glib::log_writer_default(level, fields)
            });
        });
        STRUCTURED_LOGS
            .lock()
            .unwrap()
            .push(Arc::downgrade(&messages));
        let levels = glib::LogLevels::LEVEL_CRITICAL
            | glib::LogLevels::LEVEL_WARNING
            | glib::LogLevels::LEVEL_ERROR;
        let mut handlers = Vec::with_capacity(LOG_DOMAINS.len());
        for domain in LOG_DOMAINS {
            let sink = Arc::clone(&messages);
            let id =
                glib::log_set_handler(Some(domain), levels, false, false, move |dom, lvl, msg| {
                    let dom_name = dom.unwrap_or("");
                    if is_known_gtk418_upstream_warning(dom_name, lvl, msg) {
                        return;
                    }
                    let text = format!("[{dom_name}:{lvl:?}] {msg}");
                    if let Ok(mut guard) = sink.lock() {
                        guard.push(text);
                    }
                });
            handlers.push((domain, id));
        }
        Self { messages, handlers }
    }

    pub(crate) fn assert_zero_warnings(&self, context: &str) {
        let msgs = self.messages.lock().unwrap().clone();
        assert!(
            msgs.is_empty(),
            "{context}: expected 0 GTK/GLib Warning/Critical logs, got {}:\n{}",
            msgs.len(),
            msgs.join("\n")
        );
    }
}

impl Drop for GtkLogGuard {
    fn drop(&mut self) {
        for (domain, id) in self.handlers.drain(..) {
            glib::log_remove_handler(Some(domain), id);
        }
    }
}

/// 轻量级纯 Rust X11 XTEST 客户端（支持真实硬件鼠标点击、双击、拖拽、滚轮及键盘组合键）。
pub(crate) struct XTestClient {
    stream: UnixStream,
    root_window: u32,
    xtest_opcode: u8,
}

impl XTestClient {
    pub(crate) fn connect() -> Self {
        assert!(
            crate::platform::style::ensure_virtual_screen_for_gtk_tests(),
            "XTestClient requires an isolated Xvfb virtual screen; run via `./tools/test-linux.sh`"
        );
        let display =
            std::env::var("DISPLAY").expect("XTestClient requires DISPLAY under xvfb-run");
        let display_num =
            parse_display_number(&display).unwrap_or_else(|| panic!("invalid DISPLAY={display:?}"));
        let socket_path = format!("/tmp/.X11-unix/X{display_num}");
        let mut stream = UnixStream::connect(&socket_path)
            .unwrap_or_else(|e| panic!("failed to connect X11 socket {socket_path}: {e}"));
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set_read_timeout");
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .expect("set_write_timeout");

        let (auth_name, auth_data) = read_xauthority_cookie(&display_num.to_string())
            .unwrap_or_else(|| (Vec::new(), Vec::new()));

        let mut setup = Vec::with_capacity(32 + auth_name.len() + auth_data.len());
        setup.push(b'l'); // LSB-first
        setup.push(0);
        setup.extend_from_slice(&11u16.to_le_bytes()); // major 11
        setup.extend_from_slice(&0u16.to_le_bytes()); // minor 0
        setup.extend_from_slice(&(auth_name.len() as u16).to_le_bytes());
        setup.extend_from_slice(&(auth_data.len() as u16).to_le_bytes());
        setup.extend_from_slice(&0u16.to_le_bytes());
        setup.extend_from_slice(&auth_name);
        pad4(&mut setup);
        setup.extend_from_slice(&auth_data);
        pad4(&mut setup);
        stream.write_all(&setup).expect("write X11 setup");

        let mut hdr = [0u8; 8];
        stream.read_exact(&mut hdr).expect("read X11 setup header");
        assert_eq!(
            hdr[0], 1,
            "X11 connection setup failed with status={} (DISPLAY={display})",
            hdr[0]
        );
        let extra_words = u16::from_le_bytes([hdr[6], hdr[7]]) as usize;
        let mut body = vec![0u8; extra_words * 4];
        stream.read_exact(&mut body).expect("read X11 setup body");

        let vendor_len = u16::from_le_bytes([body[16], body[17]]) as usize;
        let num_formats = body[21] as usize;
        let vendor_padded = (vendor_len + 3) & !3;
        let screen_offset = 32 + vendor_padded + num_formats * 8;
        let root_window = u32::from_le_bytes([
            body[screen_offset],
            body[screen_offset + 1],
            body[screen_offset + 2],
            body[screen_offset + 3],
        ]);

        let mut client = Self {
            stream,
            root_window,
            xtest_opcode: 0,
        };
        client.xtest_opcode = client
            .query_extension("XTEST")
            .expect("Xvfb must support XTEST");
        client
    }

    fn read_reply(&mut self) -> (Vec<u8>, Vec<u8>) {
        loop {
            let mut buf = [0u8; 32];
            self.stream.read_exact(&mut buf).expect("read X11 packet");
            match buf[0] {
                1 => {
                    let extra_words = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
                    let mut extra = vec![0u8; extra_words * 4];
                    if !extra.is_empty() {
                        self.stream
                            .read_exact(&mut extra)
                            .expect("read X11 reply extra");
                    }
                    return (buf.to_vec(), extra);
                }
                0 => {
                    panic!(
                        "X11 protocol error code={} major={} minor={}",
                        buf[1],
                        buf[10],
                        u16::from_le_bytes([buf[8], buf[9]])
                    );
                }
                _ => {
                    // 忽略异步 X11 事件
                }
            }
        }
    }

    fn query_extension(&mut self, name: &str) -> Option<u8> {
        let bytes = name.as_bytes();
        let padded = (bytes.len() + 3) & !3;
        let req_words = ((8 + padded) / 4) as u16;
        let mut req = Vec::with_capacity(8 + padded);
        req.push(98); // QueryExtension
        req.push(0);
        req.extend_from_slice(&req_words.to_le_bytes());
        req.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
        req.extend_from_slice(&0u16.to_le_bytes());
        req.extend_from_slice(bytes);
        pad4(&mut req);
        self.stream.write_all(&req).expect("write QueryExtension");
        let (reply, _) = self.read_reply();
        if reply[8] == 1 { Some(reply[9]) } else { None }
    }

    /// 同步屏障：等待 Xvfb 处理完之前发出的全部 XTest 请求。
    pub(crate) fn sync(&mut self) {
        self.stream
            .write_all(&[43, 0, 1, 0]) // GetInputFocus
            .expect("write GetInputFocus");
        let _ = self.read_reply();
    }

    fn query_tree(&mut self, win: u32) -> Vec<u32> {
        let mut req = [0u8; 8];
        req[0] = 15; // QueryTree
        req[2..4].copy_from_slice(&2u16.to_le_bytes());
        req[4..8].copy_from_slice(&win.to_le_bytes());
        self.stream.write_all(&req).expect("write QueryTree");
        let (reply, extra) = self.read_reply();
        let count = u16::from_le_bytes([reply[16], reply[17]]) as usize;
        (0..count)
            .map(|i| {
                let off = i * 4;
                u32::from_le_bytes([extra[off], extra[off + 1], extra[off + 2], extra[off + 3]])
            })
            .collect()
    }

    fn get_window_viewable_size(&mut self, win: u32) -> Option<(i32, i32)> {
        let mut attr_req = [0u8; 8];
        attr_req[0] = 3; // GetWindowAttributes
        attr_req[2..4].copy_from_slice(&2u16.to_le_bytes());
        attr_req[4..8].copy_from_slice(&win.to_le_bytes());
        self.stream
            .write_all(&attr_req)
            .expect("write GetWindowAttributes");
        let (attr_reply, _) = self.read_reply();
        if attr_reply[26] != 2 {
            // 2 = IsViewable
            return None;
        }
        let mut geom_req = [0u8; 8];
        geom_req[0] = 14; // GetGeometry
        geom_req[2..4].copy_from_slice(&2u16.to_le_bytes());
        geom_req[4..8].copy_from_slice(&win.to_le_bytes());
        self.stream.write_all(&geom_req).expect("write GetGeometry");
        let (geom_reply, _) = self.read_reply();
        let w = u16::from_le_bytes([geom_reply[16], geom_reply[17]]) as i32;
        let h = u16::from_le_bytes([geom_reply[18], geom_reply[19]]) as i32;
        Some((w, h))
    }

    fn translate_to_root(&mut self, win: u32) -> (i16, i16) {
        let mut req = [0u8; 16];
        req[0] = 40; // TranslateCoordinates
        req[2..4].copy_from_slice(&4u16.to_le_bytes());
        req[4..8].copy_from_slice(&win.to_le_bytes());
        req[8..12].copy_from_slice(&self.root_window.to_le_bytes());
        self.stream
            .write_all(&req)
            .expect("write TranslateCoordinates");
        let (reply, _) = self.read_reply();
        let dst_x = i16::from_le_bytes([reply[12], reply[13]]);
        let dst_y = i16::from_le_bytes([reply[14], reply[15]]);
        (dst_x, dst_y)
    }

    /// 查找与给定 GTK4 顶层窗口 `gdk::Surface` 尺寸匹配的最上层可见 X11 窗口根坐标原点。
    pub(crate) fn find_surface_root_origin(&mut self, surface: &gdk::Surface) -> (i16, i16) {
        let target_w = surface.width();
        let target_h = surface.height();
        let mut stack = vec![self.root_window];
        let mut best: Option<u32> = None;
        while let Some(parent) = stack.pop() {
            for child in self.query_tree(parent) {
                if let Some((w, h)) = self.get_window_viewable_size(child) {
                    if (w - target_w).abs() <= 2 && (h - target_h).abs() <= 2 {
                        best = Some(child);
                    }
                    stack.push(child);
                }
            }
        }
        let win = best.unwrap_or_else(|| {
            panic!("could not locate X11 window matching surface {target_w}x{target_h}")
        });
        self.translate_to_root(win)
    }

    /// 将任意 GTK4 子控件内的局部坐标 `(lx, ly)` 精确映射为 X11 根屏幕坐标 `(root_x, root_y)`。
    pub(crate) fn widget_point_to_root<W: IsA<gtk4::Widget>>(
        &mut self,
        widget: &W,
        lx: f32,
        ly: f32,
    ) -> (i16, i16) {
        let native = widget
            .native()
            .expect("widget must be attached to a realized Native window");
        let surface = native.surface().expect("native must have a gdk::Surface");
        let (root_x, root_y) = self.find_surface_root_origin(&surface);
        let native_widget: gtk4::Widget = native.clone().upcast();
        let pt = widget
            .compute_point(&native_widget, &graphene::Point::new(lx, ly))
            .expect("compute_point(widget -> native) must succeed");
        let (tx, ty) = native.surface_transform();
        let rx = root_x as f64 + pt.x() as f64 + tx;
        let ry = root_y as f64 + pt.y() as f64 + ty;
        (rx.round() as i16, ry.round() as i16)
    }

    fn fake_input(&mut self, event_type: u8, detail: u8, root_x: i16, root_y: i16) {
        let mut req = [0u8; 36];
        req[0] = self.xtest_opcode;
        req[1] = 2; // X_XTestFakeInput
        req[2..4].copy_from_slice(&9u16.to_le_bytes()); // 36 bytes = 9 words
        req[4] = event_type;
        req[5] = detail;
        req[12..16].copy_from_slice(&self.root_window.to_le_bytes());
        req[24..26].copy_from_slice(&root_x.to_le_bytes());
        req[26..28].copy_from_slice(&root_y.to_le_bytes());
        self.stream.write_all(&req).expect("write XTestFakeInput");
    }

    pub(crate) fn move_pointer(&mut self, x: i16, y: i16) {
        self.fake_input(6, 0, x, y);
        self.sync();
    }

    pub(crate) fn button_press(&mut self, button: u8) {
        self.fake_input(4, button, 0, 0);
        self.sync();
    }

    pub(crate) fn button_release(&mut self, button: u8) {
        self.fake_input(5, button, 0, 0);
        self.sync();
    }

    pub(crate) fn key_press(&mut self, keycode: u8) {
        self.fake_input(2, keycode, 0, 0);
        self.sync();
    }

    pub(crate) fn key_release(&mut self, keycode: u8) {
        self.fake_input(3, keycode, 0, 0);
        self.sync();
    }

    pub(crate) fn click_at(&mut self, x: i16, y: i16, pump: impl Fn(u64)) {
        self.move_pointer(x, y);
        pump(20);
        self.button_press(1);
        pump(15);
        self.button_release(1);
        pump(40);
    }

    pub(crate) fn right_click_at(&mut self, x: i16, y: i16, pump: impl Fn(u64)) {
        self.move_pointer(x, y);
        pump(20);
        self.button_press(3);
        pump(15);
        self.button_release(3);
        pump(50);
    }

    pub(crate) fn ctrl_click_at(&mut self, x: i16, y: i16, pump: impl Fn(u64)) {
        let ctrl_kc = map_keyval_to_keycode(gdk::Key::Control_L);
        self.move_pointer(x, y);
        pump(30);
        self.key_press(ctrl_kc);
        pump(45);
        self.button_press(1);
        pump(35);
        self.button_release(1);
        pump(35);
        self.key_release(ctrl_kc);
        pump(50);
    }

    pub(crate) fn double_click_at(&mut self, x: i16, y: i16, pump: impl Fn(u64)) {
        self.move_pointer(x, y);
        pump(20);
        self.button_press(1);
        pump(10);
        self.button_release(1);
        pump(25);
        self.button_press(1);
        pump(10);
        self.button_release(1);
        pump(50);
    }

    pub(crate) fn drag_between(&mut self, x1: i16, y1: i16, x2: i16, y2: i16, pump: impl Fn(u64)) {
        self.move_pointer(x1, y1);
        pump(20);
        self.button_press(1);
        pump(20);
        for step in 1..=8 {
            let t = step as f64 / 8.0;
            let mx = (x1 as f64 + (x2 as f64 - x1 as f64) * t).round() as i16;
            let my = (y1 as f64 + (y2 as f64 - y1 as f64) * t).round() as i16;
            self.move_pointer(mx, my);
            pump(12);
        }
        self.button_release(1);
        pump(45);
    }

    pub(crate) fn scroll_wheel_at(
        &mut self,
        x: i16,
        y: i16,
        down: bool,
        clicks: usize,
        pump: impl Fn(u64),
    ) {
        let btn = if down { 5 } else { 4 };
        self.move_pointer(x, y);
        pump(20);
        for _ in 0..clicks {
            self.button_press(btn);
            pump(10);
            self.button_release(btn);
            pump(20);
        }
        pump(40);
    }

    pub(crate) fn press_key(&mut self, key: gdk::Key, pump: impl Fn(u64)) {
        let kc = map_keyval_to_keycode(key);
        self.key_press(kc);
        pump(15);
        self.key_release(kc);
        pump(40);
    }

    pub(crate) fn press_ctrl_key(&mut self, key: gdk::Key, pump: impl Fn(u64)) {
        let ctrl_kc = map_keyval_to_keycode(gdk::Key::Control_L);
        let key_kc = map_keyval_to_keycode(key);
        self.key_press(ctrl_kc);
        pump(15);
        self.key_press(key_kc);
        pump(15);
        self.key_release(key_kc);
        pump(15);
        self.key_release(ctrl_kc);
        pump(50);
    }
}

pub(crate) fn map_keyval_to_keycode(key: gdk::Key) -> u8 {
    let display = gdk::Display::default().expect("default gdk::Display");
    let keys = display
        .map_keyval(key)
        .unwrap_or_else(|| panic!("gdk::Display::map_keyval({key:?}) returned None"));
    keys[0].keycode() as u8
}

fn pad4(buf: &mut Vec<u8>) {
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

fn parse_display_number(display: &str) -> Option<u32> {
    let after_colon = display.rsplit(':').next()?;
    let num_str = after_colon.split('.').next()?;
    num_str.parse::<u32>().ok()
}

fn read_xauthority_cookie(display_num: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    let path = std::env::var("XAUTHORITY").ok().or_else(|| {
        std::env::var("HOME")
            .ok()
            .map(|h| format!("{h}/.Xauthority"))
    })?;
    let data = std::fs::read(path).ok()?;
    let mut pos = 0usize;
    let mut fallback: Option<(Vec<u8>, Vec<u8>)> = None;
    while pos + 2 <= data.len() {
        let _family = u16::from_be_bytes([data[pos], data[pos + 1]]);
        pos += 2;
        let _addr = read_xauth_counted(&data, &mut pos)?;
        let num = read_xauth_counted(&data, &mut pos)?;
        let name = read_xauth_counted(&data, &mut pos)?;
        let cookie = read_xauth_counted(&data, &mut pos)?;
        if num == display_num.as_bytes() {
            return Some((name, cookie));
        }
        if fallback.is_none() && name == b"MIT-MAGIC-COOKIE-1" {
            fallback = Some((name, cookie));
        }
    }
    fallback
}

fn read_xauth_counted(data: &[u8], pos: &mut usize) -> Option<Vec<u8>> {
    if *pos + 2 > data.len() {
        return None;
    }
    let len = u16::from_be_bytes([data[*pos], data[*pos + 1]]) as usize;
    *pos += 2;
    if *pos + len > data.len() {
        return None;
    }
    let out = data[*pos..*pos + len].to_vec();
    *pos += len;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gtk418_warning_exemption_is_strictly_version_and_prefix_scoped() {
        let active_msg = "Broken accounting of active state for widget 0x1234(GtkBox)";
        let gizmo_msg = "Trying to snapshot GtkGizmo 0x5678 without a current allocation";
        assert!(is_known_gtk418_warning_for_version(
            4,
            18,
            "Gtk",
            glib::LogLevel::Warning,
            active_msg
        ));
        assert!(is_known_gtk418_warning_for_version(
            4,
            18,
            "Gtk",
            glib::LogLevel::Warning,
            gizmo_msg
        ));
        // GTK 4.20+ 必须严格零告警，绝不豁免
        assert!(!is_known_gtk418_warning_for_version(
            4,
            20,
            "Gtk",
            glib::LogLevel::Warning,
            active_msg
        ));
        assert!(!is_known_gtk418_warning_for_version(
            4,
            22,
            "Gtk",
            glib::LogLevel::Warning,
            gizmo_msg
        ));
        // Critical/其他域/任意其他 Gtk Warning 均绝不豁免
        assert!(!is_known_gtk418_warning_for_version(
            4,
            18,
            "Gtk",
            glib::LogLevel::Critical,
            active_msg
        ));
        assert!(!is_known_gtk418_warning_for_version(
            4,
            18,
            "GLib",
            glib::LogLevel::Warning,
            active_msg
        ));
        assert!(!is_known_gtk418_warning_for_version(
            4,
            18,
            "Gtk",
            glib::LogLevel::Warning,
            "Some other Gtk warning"
        ));
    }
}
