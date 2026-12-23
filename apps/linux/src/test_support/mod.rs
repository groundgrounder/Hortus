// SPDX-License-Identifier: AGPL-3.0-only

pub mod agent_fixtures;
pub mod gtk_thread;
mod gtk_thread_tests;
pub mod widget_tree;

pub use gtk_thread::{ensure_virtual_screen_for_gtk_tests, run_on_gtk_test_thread};

use crate::agent::session_controller::live_agent_session_threads;
use crate::agent::transcript::live_agent_persistence_threads;
use crate::core::CliOptions;
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::services::AppServices;
use crate::window::HortusWindow;
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::WorkspaceCore;
use libadwaita as adw;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub fn pump_until_ms(timeout_ms: u64, mut cond: impl FnMut() -> bool) -> bool {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        while ctx.pending() {
            ctx.iteration(false);
        }
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    while ctx.pending() {
        ctx.iteration(false);
    }
    cond()
}

pub fn pump_ms(ms: u64) {
    let _ = pump_until_ms(ms, || false);
}

pub fn pump_until(timeout: Duration, mut ready: impl FnMut() -> bool) -> bool {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + timeout;
    loop {
        while ctx.pending() {
            ctx.iteration(false);
        }
        if ready() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn run_test_app(app_id: &str, body: impl FnOnce(&adw::Application) + 'static) {
    let app = adw::Application::builder()
        .application_id(app_id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let body_slot = std::cell::RefCell::new(Some(body));
    let panic_slot: Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let panic_cb = Rc::clone(&panic_slot);
    app.connect_activate(move |app| {
        crate::platform::style::install_css();
        let Some(f) = body_slot.borrow_mut().take() else {
            return;
        };
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            f(app);
        }));
        if let Err(payload) = res {
            for win in app.windows() {
                win.close();
            }
            let _ = pump_until_ms(3000, || {
                live_agent_session_threads() == 0 && live_agent_persistence_threads() == 0
            });
            *panic_cb.borrow_mut() = Some(payload);
        }
        app.quit();
    });
    let _ = app.run_with_args(&Vec::<String>::new());
    if let Some(payload) = panic_slot.borrow_mut().take() {
        std::panic::resume_unwind(payload);
    }
}

pub fn run_isolated_window(
    app_id: &str,
    width: i32,
    height: i32,
    body: impl FnOnce(HortusWindow) + 'static,
) {
    run_test_app(app_id, move |app| {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(
            vault.join("Alpha.md"),
            "# Alpha\n\nParagraph with [[Beta]].\n\n## Section\n\nDetails.\n",
        )
        .unwrap();
        std::fs::write(vault.join("Beta.md"), "# Beta\n\nSecond note.\n").unwrap();

        let core = WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let services = AppServices::init_for_test(core);
        let win = HortusWindow::new_with_services(
            app,
            CliOptions {
                width: Some(width),
                height: Some(height),
                ..CliOptions::default()
            },
            Some(services),
        );
        win.present();
        win.inner.open_vault_path(vault);
        assert!(
            pump_until_ms(4000, || win.inner.state.borrow().scan_complete),
            "vault scan should complete"
        );
        win.inner.open_note_at("Alpha.md", None);
        assert!(
            pump_until_ms(4000, || {
                win.inner
                    .state
                    .borrow()
                    .tabs
                    .get("Alpha.md")
                    .is_some_and(|t| t.reading_loaded)
                    && win.inner.window.width() >= width - 40
            }),
            "Alpha.md should load and window should map"
        );
        pump_ms(140);
        body(win);
        drop(tmp);
    });
}

pub fn close_test_window(win: HortusWindow) {
    let weak = win.downgrade();
    let gtk_win = win.inner.window.clone();
    drop(win);
    gtk_win.close();
    drop(gtk_win);
    pump_ms(100);
    assert_eq!(
        weak.strong_count(),
        0,
        "HortusWindow leaked strong reference"
    );
}

pub fn with_note_window(id: &'static str, body: impl FnOnce(HortusWindow) + Send + 'static) {
    gtk_thread::run_on_gtk_test_thread(id, move || {
        let warnings = GtkLogGuard::install();
        run_isolated_window(&format!("org.hortus.test.{id}"), 1440, 840, body);
        warnings.assert_zero_warnings(id);
    });
}

pub fn wait_for_note(window: &WindowInner, path: &str) {
    assert!(
        pump_until(Duration::from_secs(5), || {
            window
                .state
                .borrow()
                .tabs
                .get(path)
                .is_some_and(|tab| tab.source_loaded && tab.reading_loaded)
        }),
        "note did not load: {path}"
    );
}
