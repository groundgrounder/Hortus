// SPDX-License-Identifier: AGPL-3.0-only

use super::HortusWindow;
use super::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use super::l20b_chrome_focus_tests::{close_test_window, run_isolated_window};
use super::l30_shell_readonly_source_tests::capture_window_rgba;
use super::sidebar_resize::compute_split_fractions;
use crate::core::{
    CliOptions,
    PanelRegion::{Left, Right},
    StaticToolKind::*,
};
use crate::dock::{
    DockTabId::{Static, Terminal},
    split_group::max_groups,
};
use crate::editor::l19a_xtest_helper::{GtkLogGuard, XTestClient, map_keyval_to_keycode};
use crate::i18n::{Key, tr};
use crate::platform::style::run_on_gtk_test_thread;
use gtk4::{gdk, prelude::*};
use libadwaita as adw;
use vte4::prelude::TerminalExt;

fn with_window(id: &'static str, body: impl FnOnce(HortusWindow) + 'static + Send) {
    run_on_gtk_test_thread(id, move || {
        let guard = GtkLogGuard::install();
        run_isolated_window(&format!("org.hortus.test.{id}"), 1320, 840, body);
        guard.assert_zero_warnings(id);
    });
}

fn capture(win: &HortusWindow, name: &str) {
    if let Some(dir) = std::env::var_os("HORTUS_L31A_SCREENSHOTS") {
        pump_ms(250);
        let path = std::path::PathBuf::from(dir).join(format!("{name}.png"));
        let (w, h, _) = capture_window_rgba(&win.inner.window, &path).unwrap();
        eprintln!("L31a {name} {w} x {h}");
    }
}

fn walk(root: &gtk4::Widget, visitor: &mut impl FnMut(&gtk4::Widget)) {
    visitor(root);
    let mut child = root.first_child();
    while let Some(c) = child {
        child = c.next_sibling();
        walk(&c, visitor);
    }
}

fn check_slots(win: &HortusWindow) {
    let w = &win.inner;
    let chrome = &w.chrome;
    let sides = chrome.sides.as_ref().unwrap();
    let note_pane = w.center_splits.focused();
    let center = if w.note_page_count() == 0 {
        &chrome.center.row
    } else {
        &note_pane.bar.row
    };
    for (i, split, slot) in [
        (0, &w.left_split, &chrome.left_chrome_slot),
        (1, &w.right_split, &chrome.right_chrome_slot),
    ] {
        let host = if split.shows_sidebar() && !split.is_collapsed() {
            &sides[i].row
        } else {
            center
        };
        assert_eq!(slot.parent().as_ref(), Some(host.upcast_ref()));
        assert_eq!(
            if i == 0 {
                host.first_child()
            } else {
                host.last_child()
            }
            .as_ref(),
            Some(slot.upcast_ref())
        );
    }
    let mut controls = [0, 0];
    let mut menus = 0;
    walk(w.window.upcast_ref(), &mut |child| {
        if let Some(ctrl) = child.downcast_ref::<gtk4::WindowControls>() {
            controls[usize::from(ctrl.side() == gtk4::PackType::End)] += 1;
        }
        if child
            .downcast_ref::<gtk4::MenuButton>()
            .is_some_and(|m| m.icon_name().as_deref() == Some("open-menu-symbolic"))
        {
            menus += 1;
        }
    });
    assert_eq!(controls, [1, 1]);
    assert_eq!(menus, 1);
}

#[test]
fn l31a_topbars_slots_and_drawers() {
    with_window("L31aBars", |win| {
        let w = &win.inner;
        let c = &w.chrome;
        let [l, r] = c.sides.as_ref().unwrap();
        let mgr = adw::StyleManager::default();
        let old = mgr.color_scheme();
        for (scheme, scene) in [
            (adw::ColorScheme::ForceLight, "01-light"),
            (adw::ColorScheme::ForceDark, "02-dark"),
        ] {
            mgr.set_color_scheme(scheme);
            pump_ms(200);
            let pane = w.center_splits.focused();
            for bar in [l, &pane.bar, r] {
                let bounds = bar.row.compute_bounds(&w.window).unwrap();
                eprintln!("L31a {scene} {bounds:?}");
                assert!(bounds.y().abs() <= 1. && (bounds.height() - 44.).abs() <= 1.);
                assert!(bar.row.parent().unwrap().is::<gtk4::WindowHandle>());
            }
            capture(&win, scene);
        }
        mgr.set_color_scheme(old);
        check_slots(&win);
        let dock = &w.panels().tool_dock;
        let right = dock.strip_bar_widget(Right).unwrap();
        assert_eq!(
            right.first_child(),
            Some(dock.add_button_widget(Right).unwrap().upcast())
        );
        assert_eq!(
            w.source_mode_toggle.next_sibling(),
            Some(w.center_splits.focused().tabs.clone().upcast())
        );
        assert_eq!(
            w.center_splits.focused().tabs.next_sibling(),
            Some(w.mode_toggle_btn.clone().upcast())
        );
        for (left, right) in [(false, true), (true, false), (false, false)] {
            w.left_split.set_show_sidebar(left);
            w.right_split.set_show_sidebar(right);
            check_slots(&win);
        }
        capture(&win, "04-hidden");
        w.left_split.set_show_sidebar(true);
        w.right_split.set_show_sidebar(true);
        pump_ms(260);
        w.window.set_default_size(800, 720);
        assert!(pump_until(2000, || w.left_split.is_collapsed()
            && w.right_split.is_collapsed()));
        assert!(w.window.width() <= 819);
        check_slots(&win);
        w.left_split.set_show_sidebar(true);
        pump_ms(350);
        check_slots(&win);
        capture(&win, "05-drawer");
        w.left_split.set_show_sidebar(false);
        w.window.set_default_size(1320, 840);
        assert!(pump_until(2000, || !w.left_split.is_collapsed()
            && !w.right_split.is_collapsed()));
        check_slots(&win);
        gtk4::prelude::WidgetExt::activate_action(&w.window, "win.toggle-top-bar", None).unwrap();
        assert!(!w.topbars_revealed());
        w.window.fullscreen();
        pump_ms(60);
        w.window.unfullscreen();
        pump_ms(60);
        w.sync_topbars_revealed();
        assert!(!w.topbars_revealed() && !c.center.revealer.reveals_child());
        assert_eq!(w.focus.root().parent(), w.tab_overview.root.parent());
        w.set_topbars_revealed(true);

        let tmp = tempfile::tempdir().unwrap();
        let title =
            "A folder name long enough for the file panel to ellipsize at its minimum width";
        let vault = tmp.path().join(title);
        std::fs::create_dir(&vault).unwrap();
        std::fs::write(
            vault.join("Diagram.md"),
            "# Diagram\n\n```mermaid\ngraph TD\n  A --> B\n```\n",
        )
        .unwrap();
        w.open_vault_path(vault.clone());
        assert!(pump_until(3000, || w.window.title().as_deref()
            == Some(title)
            && w.state.borrow().scan_complete));
        assert!(w.state.borrow().tabs.is_empty());
        w.left_split.set_show_sidebar(false);
        w.right_split.set_show_sidebar(false);
        check_slots(&win);
        w.left_split.set_show_sidebar(true);
        w.apply_sidebar_widths(180., 280.);
        dock.activate_static_tool(Files);
        pump_ms(350);
        let label = &w.panels().folder_name_label;
        assert_eq!(label.text(), title);
        assert_eq!(label.tooltip_text().as_deref(), vault.to_str());
        assert_eq!(label.ellipsize(), gtk4::pango::EllipsizeMode::End);
        assert!(label.layout().is_ellipsized());
        let header = label.parent().unwrap();
        let mut child = label.next_sibling();
        for action in ["win.new-note", "win.new-folder"] {
            let button = child.take().and_downcast::<gtk4::Button>().unwrap();
            assert_eq!(button.action_name().as_deref(), Some(action));
            let rect = button.compute_bounds(&header).unwrap();
            assert!(rect.width() > 20.0 && rect.x() + rect.width() <= header.width() as f32);
            child = button.next_sibling();
        }
        eprintln!(
            "L31a file header {} px and ellipsized label {} px",
            header.width(),
            label.width()
        );
        w.open_note_at("Diagram.md", None);
        assert!(pump_until(3000, || w
            .state
            .borrow()
            .tabs
            .get("Diagram.md")
            .is_some_and(|t| t.reading_loaded)));
        w.open_focus_mode("Diagram.md", 1);
        assert!(w.focus.is_open());
        pump_ms(220);
        let bounds = w.focus.root().compute_bounds(&w.window).unwrap();
        assert!(bounds.y() <= 1. && bounds.height() >= w.window.height() as f32 - 1.);
        w.focus.close();
        assert!(!w.focus.is_open());
        close_test_window(win);
    });
}

#[test]
fn l31a_split_capacity_roundtrip_and_weights() {
    with_window("L31aGroups", |win| {
        let w = &win.inner;
        let d = &w.panels().tool_dock;
        assert!(d.split_tab(Static(Outline)));
        assert_eq!(d.selected_tabs(Right), [Static(Outline), Static(Backlinks)]);
        assert!(d.split_tab(Static(Agent)));
        assert!(d.split_tab(Static(Changes)));
        pump_ms(300);
        let (height, h, sizes) = d.group_metrics(Right);
        eprintln!("L31a groups H={height} h={h} sizes={sizes:?}");
        assert_eq!(sizes.len(), 4);
        assert!(sizes.iter().all(|&v| v >= 96));
        assert!(h > 0.0);
        assert_eq!(max_groups(384. + 3. * h, h), 4);
        assert_eq!(max_groups(383. + 3. * h, h), 3);
        assert!(!d.split_tab(Static(Outline)));
        for unit in ["px", "pt"] {
            assert!(!tr(Key::DockNoRoom).contains(unit));
        }
        let mut separators = 0;
        walk(
            d.strip_bar_widget(Right).unwrap().upcast_ref(),
            &mut |child| {
                if child.has_css_class("hortus-dock-group-sep") {
                    separators += 1;
                }
            },
        );
        assert_eq!(separators, 3);
        let layout = d.export_layout_state(230., true, 330., false);
        layout.validate().unwrap();
        let groups = &layout.regions["right"].groups;
        assert_eq!(groups.len(), 4);
        let mut weights = d.group_weights();
        for (g, v) in groups.iter().zip([0.4, 0.2, 0.2, 0.2]) {
            weights.insert(g.id.clone(), v);
        }
        let tmp = tempfile::tempdir().unwrap();
        let prefs = tmp.path().join("linux-prefs.toml");
        let ui = crate::services::ui_prefs::save_group_weights;
        ui(&prefs, &weights).unwrap();
        let read = crate::services::ui_prefs::load_group_weights(&prefs);
        assert_eq!(weights, read);
        d.restore_layout(&layout, &read);
        pump_ms(250);
        assert_eq!(d.export_layout_state(230., true, 330., false), layout);
        let (_, _, sizes) = d.group_metrics(Right);
        eprintln!("L31a restored heights {sizes:?}");
        assert!(sizes[0] > sizes[1] + 60);
        let weights_before = d.group_weights();
        let target_h = (384. + 3. * h) as i32;
        w.window
            .set_default_size(1320, 840 - (height - target_h) - 1);
        assert!(pump_until(2000, || d.group_metrics(Right).0 == target_h - 1));
        assert_eq!(d.group_weights(), weights_before);
        d.merge_groups(Right);
        assert!(d.split_tab(Static(Outline)));
        assert!(d.split_tab(Static(Agent)));
        assert!(!d.split_tab(Static(Changes)));
        assert!(d.open_tab_context_menu(Static(Changes)));
        let (_, menu) = d.active_context_menu_popover().unwrap();
        let mut disabled = false;
        walk(menu.upcast_ref(), &mut |child| {
            if child.tooltip_text().as_deref() == Some(tr(Key::DockNoRoom)) {
                disabled = !child.is_sensitive();
            }
        });
        assert!(disabled);
        menu.popdown();
        w.window.set_default_size(1320, 840 - (height - target_h));
        assert!(pump_until(2000, || d.group_metrics(Right).0 == target_h));
        assert!(d.split_tab(Static(Changes)));
        d.restore_layout(&layout, &read);
        w.window.set_default_size(1320, 840);
        pump_ms(250);
        assert_eq!(d.group_weights(), weights_before);
        assert!(d.move_to_group(Static(Agent), &groups[0].id));
        assert_eq!(d.selected_tabs(Right).len(), 3);
        d.merge_groups(Right);
        assert_eq!(d.selected_tabs(Right).len(), 1);
        close_test_window(win);
    });
}

#[test]
fn l31a_terminal_transfer_preserves_pty_and_focus() {
    with_window("L31aTerminal", |win| {
        let w = &win.inner;
        let d = &w.panels().tool_dock;
        let host = &w.panels().terminal_host;
        w.apply_sidebar_widths(330., 380.);
        let id = host.open_shell_in_region(Right);
        assert!(pump_until(4000, || host
            .tab_child_pid_for_test(id)
            .is_some()));
        let pid = host.tab_child_pid_for_test(id);
        let vte = host.tab_vte(id).unwrap();
        let pty = vte.pty().unwrap();
        vte.grab_focus();
        pump_ms(220);
        assert!(vte.has_focus());
        let samples = host.sample_count();
        let check = || {
            pump_ms(130);
            assert_eq!(host.tab_child_pid_for_test(id), pid);
            assert_eq!(vte.pty().as_ref(), Some(&pty));
            assert!(vte.has_focus());
        };
        assert!(d.split_tab(Terminal(id)));
        check();
        let layout = d.export_layout_state(280., true, 280., true);
        assert!(d.move_to_group(Terminal(id), &layout.regions["right"].groups[1].id));
        check();
        assert!(d.split_tab(Static(Search)));
        check();
        if std::env::var_os("HORTUS_L31A_SCREENSHOTS").is_some() {
            vte.feed_child(
                b"PS1='$ '; clear; printf 'Hortus terminal ready\\n'
",
            );
            assert!(pump_until(3000, || vte
                .text_format(vte4::Format::Text)
                .is_some_and(|s| s.contains("Hortus terminal ready"))));
        }
        capture(&win, "03-groups");
        d.merge_groups(Right);
        check();
        d.move_tab(Terminal(id), Left);
        check();
        d.move_tab(Terminal(id), Right);
        check();
        vte.feed_child(b"printf 'HORTUS_%s\\n' L31A\n");
        assert!(pump_until(3000, || vte
            .text_format(vte4::Format::Text)
            .is_some_and(|s| s.contains("HORTUS_L31A"))));
        eprintln!("L31a VTE samples {samples} -> {}", host.sample_count());
        assert!(samples >= 1 && host.sample_count() <= samples + 1);
        d.force_close_terminal_tab(id);
        host.close_tab_from_dock(id);
        close_test_window(win);
    });
}

#[test]
fn l31a_keyboard_and_drag() {
    with_window("L31aKeys", |win| {
        let w = &win.inner;
        let d = &w.panels().tool_dock;
        let mut x = XTestClient::connect();
        for (tool, key) in [(Search, gdk::Key::Return), (Tags, gdk::Key::space)] {
            let chip = d.tab_chip_widget(Static(tool)).unwrap();
            assert!(chip.grab_focus());
            pump_ms(40);
            x.press_key(key, pump_ms);
            assert_eq!(d.selected_tabs(Left), [Static(tool)]);
            chip.grab_focus();
            if tool == Tags {
                x.key_press(map_keyval_to_keycode(gdk::Key::Shift_L));
                x.press_key(gdk::Key::F10, pump_ms);
                x.key_release(map_keyval_to_keycode(gdk::Key::Shift_L));
            } else {
                x.press_key(gdk::Key::Menu, pump_ms);
            }
            pump_ms(100);
            let (id, pop) = d.active_context_menu_popover().unwrap();
            assert_eq!(id, Static(tool));
            assert!(pop.is_visible());
            pop.popdown();
            pump_ms(140);
        }

        let src = d.tab_chip_widget(Static(Tags)).unwrap();
        if std::env::var_os("HORTUS_L31A_WINDOW_MANAGER").is_some() {
            let dest = d.tab_chip_widget(Static(Files)).unwrap();
            let (sx, sy) = x.widget_point_to_root(&src, 12., 12.);
            let (dx, dy) = x.widget_point_to_root(&dest, 5., 12.);
            x.move_pointer(sx, sy);
            pump_ms(80);
            x.button_press(1);
            pump_ms(240);
            for i in 1..=12 {
                x.move_pointer(sx + (dx - sx) * i / 12, dy);
                pump_ms(65);
            }
            x.button_release(1);
            pump_ms(300);
            assert_eq!(d.tabs_in_region(Left)[0], Static(Tags));
            eprintln!("L31a X11 pointer reordered Tags before Files");
            let keys = w.window.application().unwrap();
            keys.set_accels_for_action("win.toggle-top-bar", &["<Control><Shift>h"]);
            keys.set_accels_for_action("win.toggle-fullscreen", &["F11"]);
            x.key_press(map_keyval_to_keycode(gdk::Key::Control_L));
            x.key_press(map_keyval_to_keycode(gdk::Key::Shift_L));
            x.press_key(gdk::Key::h, pump_ms);
            x.key_release(map_keyval_to_keycode(gdk::Key::Shift_L));
            x.key_release(map_keyval_to_keycode(gdk::Key::Control_L));
            assert!(!w.topbars_revealed());
            x.press_key(gdk::Key::F11, pump_ms);
            assert!(pump_until(1500, || w.window.is_fullscreen()));
            x.press_key(gdk::Key::F11, pump_ms);
            assert!(pump_until(1500, || !w.window.is_fullscreen()));
            assert!(!w.topbars_revealed());
            w.set_topbars_revealed(true);
            pump_ms(260);
            eprintln!("L31a manual topbar hide persisted through X11 F11")
        }
        let before = d.tabs_in_region(Left);
        assert!(d.drop_for_test(&src, Static(Files), true));
        let after = d.tabs_in_region(Left);
        assert_ne!(before, after);
        assert_eq!(after[0], Static(Files));
        assert_eq!(after[1], Static(Tags));
        let outsider = gtk4::Button::new();
        assert!(!d.drop_for_test(&outsider, Static(Files), true));
        assert_eq!(d.tabs_in_region(Left), after);
        assert!(d.split_tab(Static(Search)));
        assert_eq!(d.selected_tabs(Left).len(), 2);
        assert!(d.drop_for_test(
            &d.tab_chip_widget(Static(Search)).unwrap(),
            Static(Tags),
            true
        ));
        assert_eq!(d.selected_tabs(Left).len(), 1);
        assert!(d.drop_for_test(&src, Static(Agent), true));
        assert_eq!(d.static_tool_region(Tags), Some(Right));
        d.activate_static_tool(Outline);
        let backlinks = &w.panels().backlinks_panel;
        backlinks.mark_dirty();
        assert!(backlinks.is_dirty());
        d.move_tab(Static(Outline), Left);
        assert!(!backlinks.is_dirty());
        close_test_window(win);
    });
}

#[test]
fn l31a_standalone_and_dynamic_center() {
    let (l, r, _, _) = compute_split_fractions(900., 350., 350., true, true, false, false, 520.);
    assert_eq!((l, r), (190., 190.));
    with_window("L31aSolo", |win| {
        let app = win
            .inner
            .window
            .application()
            .and_downcast::<adw::Application>()
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("Guide.md");
        std::fs::write(&path, "# Guide\n\nA standalone document.\n").unwrap();
        let solo = HortusWindow::new_standalone(
            &app,
            hortus_vault::note::resolve_standalone_path(&path).unwrap(),
            CliOptions::default(),
            win.inner.state.borrow().services.clone(),
        );
        assert!(solo.inner.folder.is_none());
        for _ in 0..5 {
            solo.inner.apply_sidebar_widths(245., 270.);
        }
        assert!(solo.inner.state.borrow().pending_sidebar_widths);
        solo.present();
        pump_ms(360);
        assert!(!solo.inner.state.borrow().pending_sidebar_widths);
        let row = &solo.inner.chrome.center.row;
        assert!(
            (row.height() - 44).abs() <= 1,
            "standalone height {}",
            row.height()
        );
        assert!(solo.inner.source_mode_toggle.is_visible());
        capture(&solo, "06-standalone");
        let weak = row.downgrade();
        close_test_window(solo);
        assert!(weak.upgrade().is_none());
        close_test_window(win);
    });
}
