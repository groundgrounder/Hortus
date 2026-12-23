// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::gtk_thread::*;

#[test]
fn run_on_gtk_test_thread_surfaces_panic_message() {
    assert_eq!(format_panic_payload(&"static msg"), "static msg");
    assert_eq!(
        format_panic_payload(&String::from("owned msg")),
        "owned msg"
    );
    assert_eq!(format_panic_payload(&42i32), "non-string panic payload");

    if !ensure_virtual_screen_for_gtk_tests() {
        eprintln!("skipping run_on_gtk_test_thread_surfaces_panic_message: headless environment");
        return;
    }
    let res = std::panic::catch_unwind(|| {
        run_on_gtk_test_thread("synthetic_gtk_panic_probe", || {
            panic!("gtk_worker_assertion_detail_{}", 42);
        });
    });
    let payload = res.expect_err("expected panic to propagate from GTK test thread");
    let msg = format_panic_payload(payload.as_ref());
    assert!(
        msg.contains("synthetic_gtk_panic_probe") && msg.contains("gtk_worker_assertion_detail_42"),
        "unexpected propagated panic message: {msg:?}"
    );
}

#[test]
fn virtual_screen_guard_rules_reject_real_desktop_and_allow_headless_or_xvfb() {
    assert_eq!(
        check_virtual_screen_env(None, None, None, None, None, None),
        Ok(false)
    );
    assert_eq!(
        check_virtual_screen_env(Some(""), Some(""), None, None, None, None),
        Ok(false)
    );
    let err_required_headless =
        check_virtual_screen_env(None, None, None, None, None, Some("1")).unwrap_err();
    assert!(err_required_headless.contains("HORTUS_REQUIRE_GTK_TESTS=1"));
    assert_eq!(
        check_virtual_screen_env(Some(":99"), None, Some("x11"), Some("1"), None, Some("1")),
        Ok(true)
    );
    assert_eq!(
        check_virtual_screen_env(Some(":99"), None, Some("x11"), Some("1"), None, None),
        Ok(true)
    );
    assert_eq!(
        check_virtual_screen_env(Some(":0"), Some("wayland-1"), None, None, Some("1"), None),
        Ok(true)
    );

    let err_wayland = check_virtual_screen_env(
        Some(":99"),
        Some("wayland-fake"),
        Some("x11"),
        Some("1"),
        None,
        None,
    )
    .unwrap_err();
    assert!(err_wayland.contains("./tools/test-linux.sh"));

    let err_real_x11 =
        check_virtual_screen_env(Some(":0"), None, Some("x11"), None, None, None).unwrap_err();
    assert!(err_real_x11.contains("./tools/test-linux.sh"));

    let err_wrong_backend =
        check_virtual_screen_env(Some(":99"), None, Some("wayland"), Some("1"), None, None)
            .unwrap_err();
    assert!(err_wrong_backend.contains("./tools/test-linux.sh"));
}
