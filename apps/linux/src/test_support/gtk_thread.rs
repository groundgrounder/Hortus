// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use libadwaita as adw;

static GTK_INIT_RESULT: std::sync::OnceLock<(bool, std::thread::ThreadId)> =
    std::sync::OnceLock::new();

pub(super) fn check_virtual_screen_env(
    display: Option<&str>,
    wayland_display: Option<&str>,
    gdk_backend: Option<&str>,
    virtual_screen: Option<&str>,
    allow_real_display: Option<&str>,
    require_gtk_tests: Option<&str>,
) -> Result<bool, String> {
    let has_display = display.is_some_and(|v| !v.is_empty());
    let has_wayland = wayland_display.is_some_and(|v| !v.is_empty());
    if !has_display && !has_wayland {
        if require_gtk_tests == Some("1") {
            return Err(
                "HORTUS_REQUIRE_GTK_TESTS=1 forbids skipping GTK4 tests in a headless environment without DISPLAY/WAYLAND_DISPLAY. Run inside isolated Xvfb via `./tools/test-linux.sh`."
                    .to_string(),
            );
        }
        // 纯无头构建环境（如未要求强制执行 GTK 测试的沙箱）：保持静默跳过，不报错。
        return Ok(false);
    }
    if allow_real_display == Some("1") {
        return Ok(true);
    }
    let backend = gdk_backend.unwrap_or("");
    let vscreen = virtual_screen.unwrap_or("");
    if has_wayland || backend != "x11" || vscreen != "1" {
        return Err(format!(
            "Refusing to initialize GTK4 / XTest on a real desktop session (DISPLAY={display:?}, WAYLAND_DISPLAY={wayland_display:?}, GDK_BACKEND={gdk_backend:?}, HORTUS_VIRTUAL_SCREEN={virtual_screen:?}). Run Linux tests inside the isolated Xvfb virtual screen via `./tools/test-linux.sh` (set HORTUS_ALLOW_REAL_DISPLAY=1 only for explicit manual debugging)."
        ));
    }
    Ok(true)
}

/// 统一虚拟屏防呆护栏：仅允许纯无头跳过或经 `./tools/test-linux.sh` 隔离后的 Xvfb 虚拟屏初始化 GTK4 / XTest；
/// 设置 `HORTUS_REQUIRE_GTK_TESTS=1` 时禁止无头静默跳过。
pub fn ensure_virtual_screen_for_gtk_tests() -> bool {
    let display = std::env::var("DISPLAY").ok();
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    let backend = std::env::var("GDK_BACKEND").ok();
    let vscreen = std::env::var("HORTUS_VIRTUAL_SCREEN").ok();
    let allow_real = std::env::var("HORTUS_ALLOW_REAL_DISPLAY").ok();
    let require_gtk = std::env::var("HORTUS_REQUIRE_GTK_TESTS").ok();
    match check_virtual_screen_env(
        display.as_deref(),
        wayland.as_deref(),
        backend.as_deref(),
        vscreen.as_deref(),
        allow_real.as_deref(),
        require_gtk.as_deref(),
    ) {
        Ok(ready) => ready,
        Err(msg) => panic!("{msg}"),
    }
}

/// 确保常驻 GTK 测试工作线程上 GTK/libadwaita 仅初始化一次。
fn ensure_gtk_test_thread() -> bool {
    if !ensure_virtual_screen_for_gtk_tests() {
        return false;
    }
    let (ok, tid) = *GTK_INIT_RESULT.get_or_init(|| {
        let gtk_ok = gtk4::is_initialized() || gtk4::init().is_ok();
        let adw_ok = gtk_ok && (adw::is_initialized() || adw::init().is_ok());
        (adw_ok, std::thread::current().id())
    });
    ok && (gtk4::is_initialized_main_thread() || tid == std::thread::current().id())
}

type GtkTestJob = (
    Box<dyn FnOnce() + Send + 'static>,
    std::sync::mpsc::SyncSender<std::thread::Result<()>>,
);

pub(super) fn format_panic_payload(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(msg) = payload.downcast_ref::<&str>() {
        (*msg).to_string()
    } else if let Some(msg) = payload.downcast_ref::<String>() {
        msg.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

/// 将同一测试进程内全部 GTK 单测串行派发至同一个常驻 GTK 主线程，
/// 避免 `libtest` 为每个 `#[test]` 新建工作线程导致后续用例被跳过。
pub fn run_on_gtk_test_thread(name: &'static str, f: impl FnOnce() + Send + 'static) {
    if !ensure_virtual_screen_for_gtk_tests() {
        eprintln!("skipping {name}: headless environment without DISPLAY/WAYLAND_DISPLAY");
        return;
    }
    static WORKER: std::sync::OnceLock<Option<std::sync::mpsc::Sender<GtkTestJob>>> =
        std::sync::OnceLock::new();
    if WORKER.get().is_none() && gtk4::is_initialized_main_thread() {
        f();
        eprintln!("PASS [non-skipped]: {name}");
        return;
    }
    let tx_opt = WORKER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<GtkTestJob>();
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<bool>(1);
        std::thread::Builder::new()
            .name("hortus-live-preview-gtk-test".into())
            .spawn(move || {
                let ok = ensure_gtk_test_thread();
                let _ = ready_tx.send(ok);
                if !ok {
                    return;
                }
                while let Ok((job, done_tx)) = rx.recv() {
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    let _ = done_tx.send(res);
                }
            })
            .ok()?;
        if ready_rx.recv().ok() == Some(true) {
            Some(tx)
        } else {
            None
        }
    });
    let tx = tx_opt
        .as_ref()
        .unwrap_or_else(|| panic!("GTK test worker failed to initialize for {name}"));
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
    tx.send((Box::new(f), done_tx))
        .expect("GTK test worker channel closed");
    match done_rx.recv().expect("GTK test worker dropped") {
        Ok(()) => eprintln!("PASS [non-skipped]: {name}"),
        Err(payload) => panic!(
            "{name} panicked on GTK test thread: {}",
            format_panic_payload(payload.as_ref())
        ),
    }
}
