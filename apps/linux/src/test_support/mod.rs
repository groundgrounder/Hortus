// SPDX-License-Identifier: AGPL-3.0-only

pub mod gtk_thread;
mod gtk_thread_tests;

pub use gtk_thread::{ensure_virtual_screen_for_gtk_tests, run_on_gtk_test_thread};

use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::window::HortusWindow;
use crate::window::l20b_chrome_focus_tests::run_isolated_window;
use crate::window::shell::WindowInner;
use gtk4::glib;
use std::time::{Duration, Instant};

pub fn pump_until(timeout: Duration, ready: impl Fn() -> bool) -> bool {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + timeout;
    loop {
        while context.pending() {
            context.iteration(false);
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
