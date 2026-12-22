// SPDX-License-Identifier: AGPL-3.0-only

use super::center_split::MIN_NOTE_PANE_WIDTH;
use super::l20b_chrome_focus_tests::close_test_window;
use super::l30_shell_readonly_source_tests::capture_window_rgba;
use super::shell::WindowInner;
use crate::test_support::{pump_until, wait_for_note, with_note_window};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(5);

fn shot(window: &WindowInner, name: &str) {
    if let Some(dir) = std::env::var_os("HORTUS_L31B_SCREENSHOTS") {
        let path = PathBuf::from(dir).join(format!("{name}.png"));
        super::audit_l17b_lifecycle_tests::pump_ms(350);
        let (width, height, _) = capture_window_rgba(&window.window, &path).unwrap();
        eprintln!("L31b {name} {width}x{height}");
    }
}

fn note(window: &Rc<WindowInner>, name: &str, data: &str) -> adw::TabPage {
    let root = window.state.borrow().vault_root().unwrap();
    std::fs::write(PathBuf::from(root).join(name), data).unwrap();
    window.open_note_at(name, None);
    wait_for_note(window, name);
    window.state.borrow().tabs[name].page.clone()
}

fn wait_for_panes(window: &WindowInner, count: usize) {
    assert!(pump_until(WAIT, || {
        let panes = window.center_splits.panes.borrow();
        panes.len() == count
            && panes
                .iter()
                .all(|pane| pane.root.width() >= 260 && pane.bar.row.height() == 44)
            && panes.iter().map(|pane| pane.root.width()).sum::<i32>()
                <= window.center_splits.root.width()
    }));
}

fn find_tab(root: &gtk4::Widget, name: &str) -> Option<gtk4::Widget> {
    if let Some(label) = root.downcast_ref::<gtk4::Label>()
        && label.label() == name
    {
        let mut parent = root.parent();
        while let Some(widget) = parent {
            if widget.css_name() == "tab" {
                return Some(widget);
            }
            parent = widget.parent();
        }
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        if let Some(tab) = find_tab(&widget, name) {
            return Some(tab);
        }
        child = widget.next_sibling();
    }
    None
}

fn collect_menu_entries(menu: &gio::MenuModel, out: &mut Vec<(String, Option<String>)>) {
    for idx in 0..menu.n_items() {
        let label = menu
            .item_attribute_value(idx, "label", Some(glib::VariantTy::STRING))
            .and_then(|v| v.str().map(str::to_string));
        let action = menu
            .item_attribute_value(idx, "action", Some(glib::VariantTy::STRING))
            .and_then(|v| v.str().map(str::to_string));
        if let Some(label) = label {
            out.push((label, action));
        }
        if let Some(section) = menu.item_link(idx, gio::MENU_LINK_SECTION) {
            collect_menu_entries(&section, out);
        }
        if let Some(submenu) = menu.item_link(idx, gio::MENU_LINK_SUBMENU) {
            collect_menu_entries(&submenu, out);
        }
    }
}

#[test]
fn l31b_capacity_alignment_controls_and_screenshots() {
    with_note_window("L31bCapacity", |win| {
        let window = &win.inner;
        let manager = adw::StyleManager::default();
        let original = manager.color_scheme();
        manager.set_color_scheme(adw::ColorScheme::ForceLight);
        let doc = "# Field notes\n\nA native workspace for reading and editing.\n\n| Topic | Notes |\n| --- | --- |\n| Reading | Tables and links |\n| Editing | Markdown |\n\n$$\n\\frac{a}{b} = c\n$$\n";
        let beta = note(window, "Beta.md", doc);
        let first = window.center_splits.focused_pane.get();
        let handle = window.center_splits.handle_width();
        let boundary = 4.0 * MIN_NOTE_PANE_WIDTH + 3.0 * handle;
        assert_eq!(window.center_splits.capacity(boundary - 1.0), 3);
        assert_eq!(window.center_splits.capacity(boundary), 4);
        window.split_note_page(&beta, first);
        wait_for_panes(window, 2);
        shot(window, "01-light-two-panes");
        manager.set_color_scheme(adw::ColorScheme::ForceDark);
        assert!(pump_until(WAIT, || manager.is_dark()));
        shot(window, "02-dark-two-panes");
        manager.set_color_scheme(adw::ColorScheme::ForceLight);

        window.left_split.set_show_sidebar(false);
        window.right_split.set_show_sidebar(false);
        assert!(pump_until(WAIT, || window
            .center_splits
            .capacity(f64::from(window.center_splits.root.width()))
            >= 4));
        shot(window, "05-sidebar-slots");
        let gamma = note(window, "Gamma.md", "# Gamma\n\nThree visible notes.\n");
        window.split_note_page(&gamma, window.center_splits.focused_pane.get());
        wait_for_panes(window, 3);
        shot(window, "03-three-panes");
        window.set_tab_overview_open(true);
        assert_eq!(window.tab_overview.card_count(), 3);
        shot(window, "04-tab-overview");
        window.set_tab_overview_open(false);

        let delta = note(window, "Delta.md", "# Delta\n\nFourth pane.\n");
        window.split_note_page(&delta, window.center_splits.focused_pane.get());
        wait_for_panes(window, 4);
        let panes = window.center_splits.panes.borrow().clone();
        for pane in &panes {
            let bar = pane.bar.row.compute_bounds(&window.window).unwrap();
            let body = pane.view.compute_bounds(&window.window).unwrap();
            eprintln!("L31b pane {:?} bar {bar:?} body {body:?}", pane.id);
            assert!((bar.height() - 44.0).abs() <= 1.0);
            assert!((bar.x() - body.x()).abs() <= 1.0);
            assert!((bar.width() - body.width()).abs() <= 1.0);
            assert!((body.y() - bar.height() - bar.y()).abs() <= 1.0);
        }
        assert_eq!(
            panes[0].bar.row.first_child(),
            Some(window.chrome.left_chrome_slot.clone().upcast())
        );
        assert_eq!(
            panes[3].bar.row.last_child(),
            Some(window.chrome.right_chrome_slot.clone().upcast())
        );
        assert_eq!(
            window.source_mode_toggle.parent(),
            Some(panes[0].bar.row.clone().upcast())
        );
        assert_eq!(
            window.mode_toggle_btn.parent(),
            Some(panes[3].bar.row.clone().upcast())
        );
        manager.set_color_scheme(original);
        close_test_window(win);
    });
}

#[test]
fn l31b_visible_inline_editor_is_preserved_and_transfer_keeps_session() {
    with_note_window("L31bTransfer", |win| {
        let window = &win.inner;
        let code = note(
            window,
            "Code.md",
            "# Code\n\n```rust\nfn main() { }\n```\n\nBelow.\n",
        );
        let beta = note(window, "Beta.md", "# Beta\n\nThe other pane.\n");
        let first = window.center_splits.focused_pane.get();
        window.split_note_page(&beta, first);
        wait_for_panes(window, 2);
        window.select_note_page(&code);
        window.switch_edit_mode();
        let (blocks, session, tab_id) = {
            let st = window.state.borrow();
            let tab = &st.tabs["Code.md"];
            (
                tab.live_preview_blocks.clone(),
                tab.session.clone().unwrap(),
                tab.tab_id,
            )
        };
        assert!(pump_until(WAIT, || blocks.activate_code_block_by_index(0, None)));
        let inline = blocks.active_code_text_view().expect("inline code view");
        let buffer = inline.buffer();
        let mut end = buffer.end_iter();
        buffer.insert(&mut end, "\n// unsaved");
        let pane = window.pane_of_page(&beta).unwrap();
        let beta_focus = window.state.borrow().tabs["Beta.md"]
            .reading_scrolled
            .clone();
        assert!(beta_focus.grab_focus() || beta_focus.child_focus(gtk4::DirectionType::TabForward));
        assert!(pump_until(WAIT, || window.active_tab_path().as_deref()
            == Some("Beta.md")));
        assert!(blocks.is_code_editing());
        assert_eq!(window.visible_tab_ids().len(), 2);
        assert!(
            buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .contains("unsaved")
        );
        window.move_note_page(&code, pane.id);
        {
            let st = window.state.borrow();
            let tab = &st.tabs["Code.md"];
            assert_eq!(tab.tab_id, tab_id);
            assert_eq!(tab.pane_id, pane.id);
            assert!(std::sync::Arc::ptr_eq(
                &session,
                tab.session.as_ref().unwrap()
            ));
        }
        window.open_note_at("Code.md", Some("Below".into()));
        assert_eq!(window.active_tab_path().as_deref(), Some("Code.md"));
        assert_eq!(window.note_page_count(), 3);
        window.close_note_page(&beta);
        assert!(pump_until(WAIT, || window.note_page_count() == 2));
        window.send_command(super::commands::WindowCommand::SaveNote {
            path: "Code.md".into(),
            choice: hortus_ffi::SaveChoice::Normal,
            announce: false,
        });
        assert!(pump_until(WAIT, || !window.state.borrow().tabs["Code.md"]
            .edit_state
            .borrow()
            .dirty));
        close_test_window(win);
    });
}

#[test]
fn l31b_background_reading_uses_pane_width_and_restores_topology() {
    use super::HortusWindow;
    use super::state::RestoredTabsOverride;
    use crate::services::ui_prefs::{load_note_splits, save_note_splits};
    with_note_window("L31bRestore", |win| {
        let window = &win.inner;
        let mixed_tables = [
            "| A | Long field |\n| --- | --- |\n| 标题 | 这是需要在窄列换行的中文文本和 math $x^2$ |\n| short | narrow |\n\n",
            "| A | B | C | D | E | F |\n| --- | --- | --- | --- | --- | --- |\n| one | two | three | four | five | six |\n\n",
        ].repeat(7).concat();
        let beta = note(window, "Beta.md", "# Beta\n\nWide reading pane.\n");
        let owner = window.center_splits.focused_pane.get();
        window.split_note_page(&beta, owner);
        wait_for_panes(window, 2);
        window.left_split.set_show_sidebar(false);
        window.right_split.set_show_sidebar(false);
        assert!(pump_until(WAIT, || window.center_splits.root.width()
            == window.left_split.width()));
        let splitter = window
            .center_splits
            .root
            .first_child()
            .and_downcast::<gtk4::Paned>()
            .unwrap();
        assert!(pump_until(WAIT, || splitter.max_position() >= 777));
        window.focus_note_pane(owner);
        let _ = note(window, "Tables.md", &mixed_tables);
        let viewport = window.state.borrow().tabs["Tables.md"]
            .reading_viewport
            .clone();
        splitter.set_position(777);
        assert!(
            pump_until(WAIT, || viewport.last_allocated_width() == 729),
            "pane minimum: {}, position: {}, viewport: {}",
            splitter.min_position(),
            splitter.position(),
            viewport.last_allocated_width()
        );
        splitter.set_position(260);
        assert!(
            pump_until(WAIT, || viewport.last_allocated_width() == 212),
            "pane min: {}, position: {}, viewport width: {}",
            splitter.min_position(),
            splitter.position(),
            viewport.last_allocated_width()
        );
        eprintln!(
            "L31b reading table reflow 729 -> {}",
            viewport.last_allocated_width()
        );
        window.select_note_page(&beta);
        let before = window.state.borrow().tabs["Tables.md"].surface_rebuilds;
        window.refresh_reading_tab("Tables.md", None);
        assert!(pump_until(WAIT, || window.state.borrow().tabs["Tables.md"]
            .surface_rebuilds
            > before));
        assert_eq!(window.state.borrow().tabs["Tables.md"].layout_width, 212.0);
        assert_eq!(window.active_tab_path().as_deref(), Some("Beta.md"));
        let mut width = 0;
        for viewport in 760..=870 {
            let next = crate::platform::effective_reading_column_width(viewport, Some(920)).0;
            assert!(next >= width);
            width = next;
        }

        let session = window.build_session_entry().expect("workspace session");
        assert_eq!(session.tabs, ["Alpha.md", "Tables.md", "Beta.md"]);
        let snapshot = window.capture_note_splits().expect("two-pane topology");
        assert!(snapshot.matches_session(&session.tabs));
        let services = window.state.borrow().services.clone().unwrap();
        let vault = PathBuf::from(&session.path);
        save_note_splits(&services.core, &vault, Some(snapshot.clone()), true).unwrap();
        assert_eq!(
            load_note_splits(&services.core, &vault),
            Some(snapshot.clone())
        );
        let app = window
            .window
            .application()
            .and_downcast::<adw::Application>()
            .unwrap();
        let restored = HortusWindow::new_with_services(
            &app,
            crate::core::CliOptions::default(),
            Some(services),
        );
        {
            let mut st = restored.inner.state.borrow_mut();
            st.initial_tabs_override = Some(RestoredTabsOverride {
                tabs: session.tabs,
                selected: session.selected,
                views: session.views,
            });
            st.initial_tabs_override_root = Some(vault.clone());
            st.suppressing_session_save = true;
        }
        restored.present();
        restored.inner.open_vault_path(vault);
        wait_for_note(&restored.inner, "Tables.md");
        wait_for_note(&restored.inner, "Beta.md");
        assert_eq!(restored.inner.capture_note_splits(), Some(snapshot));
        assert_eq!(restored.inner.active_tab_path().as_deref(), Some("Beta.md"));
        assert_eq!(
            restored.inner.visible_tab_paths(),
            ["Tables.md".to_owned(), "Beta.md".to_owned()]
                .into_iter()
                .collect()
        );
        close_test_window(restored);
        close_test_window(win);
    });
}

#[test]
fn l31b_native_drag_between_panes_and_to_split_edge() {
    use super::audit_l17b_lifecycle_tests::pump_ms;
    use crate::editor::l19a_xtest_helper::XTestClient;

    fn drag_tab(x: &mut XTestClient, tab: &gtk4::Widget, end: (i16, i16), window: &WindowInner) {
        let start = x.widget_point_to_root(tab, (tab.width() * 2 / 5) as f32, 12.0);
        eprintln!(
            "L31b native drag {start:?} -> {end:?} tab width {}",
            tab.width()
        );
        x.move_pointer(start.0, start.1);
        pump_ms(30);
        x.button_press(1);
        pump_ms(140);
        x.move_pointer(start.0, start.1 + 120);
        pump_ms(120);
        eprintln!(
            "L31b drag detached {}",
            window.center_splits.transferring_pages.borrow().len()
        );
        for step in 1..=8 {
            x.move_pointer(
                start.0 + (end.0 - start.0) * step / 8,
                start.1 + 120 + (end.1 - start.1 - 120) * step / 8,
            );
            pump_ms(45);
        }
        x.button_release(1);
    }

    with_note_window("L31bNativeDrag", |win| {
        let window = &win.inner;
        let beta = note(window, "Beta.md", "# Beta\n");
        let first = window.center_splits.focused();
        window.split_note_page(&beta, first.id);
        wait_for_panes(window, 2);
        let second = window.center_splits.focused();
        let gamma = note(window, "Gamma.md", "# Gamma\n");
        let tab_id = window.state.borrow().tabs["Gamma.md"].tab_id;
        pump_ms(400);
        let mut x = XTestClient::connect();
        let tab = find_tab(second.tabs.upcast_ref(), "Gamma.md").expect("native Gamma tab");
        let edge_log = crate::editor::l19a_xtest_helper::GtkLogGuard::install();
        let edge = x.widget_point_to_root(&second.root, (second.root.width() - 14) as f32, 160.0);
        drag_tab(&mut x, &tab, edge, window);
        wait_for_panes(window, 3);
        edge_log.assert_zero_warnings("L31b native edge");
        assert_eq!(window.state.borrow().tabs["Gamma.md"].tab_id, tab_id);
        let third = window.center_splits.focused();
        assert_eq!(third.view.selected_page(), Some(gamma.clone()));
        pump_ms(500);
        let tab = find_tab(third.tabs.upcast_ref(), "Gamma.md").expect("sole native Gamma tab");
        let end = x.widget_point_to_root(&first.tabs, (first.tabs.width() / 2) as f32, 18.0);
        drag_tab(&mut x, &tab, end, window);
        assert!(pump_until(WAIT, || window
            .pane_of_page(&gamma)
            .is_some_and(|pane| pane.id == first.id)));
        wait_for_panes(window, 2);
        assert_eq!(window.state.borrow().tabs["Gamma.md"].tab_id, tab_id);
        close_test_window(win);
    });
}

#[test]
fn l31b_edit_blocks_follow_one_step_narrowing() {
    use crate::editor::live_preview_blocks::EditBlockKind;

    fn floating_bar(root: &gtk4::Widget) -> Option<gtk4::Widget> {
        if root.has_css_class("hortus-table-action-bar") {
            return Some(root.clone());
        }
        let mut child = root.first_child();
        while let Some(widget) = child {
            if let Some(bar) = floating_bar(&widget) {
                return Some(bar);
            }
            child = widget.next_sibling();
        }
        None
    }

    with_note_window("L31bNarrowEditor", |win| {
        let window = &win.inner;
        window.left_split.set_show_sidebar(false);
        window.right_split.set_show_sidebar(false);
        assert!(pump_until(WAIT, || window.center_splits.root.width()
            == window.left_split.width()));
        let beta = note(window, "Beta.md", "# Wide pane\n");
        let first = window.center_splits.focused_pane.get();
        window.split_note_page(&beta, first);
        wait_for_panes(window, 2);
        window.focus_note_pane(first);
        let vault = PathBuf::from(window.state.borrow().vault_root().unwrap());
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 800, 120).unwrap();
        let paint = cairo::Context::new(&surface).unwrap();
        paint.set_source_rgb(0.2, 0.4, 0.6);
        paint.paint().unwrap();
        surface
            .write_to_png(&mut std::fs::File::create(vault.join("diagram.png")).unwrap())
            .unwrap();
        let doc = "# Working note\n\n![Diagram](diagram.png)\n\n$$\n\\frac{a+b}{c+d} = \\sum_{i=0}^{n} x_i\n$$\n\n| A | B |\n| --- | --- |\n| Cell one | Cell two |\n";
        let page = note(window, "Blocks.md", doc);
        window.switch_edit_mode();
        let (blocks, host) = {
            let st = window.state.borrow();
            let tab = &st.tabs["Blocks.md"];
            (tab.live_preview_blocks.clone(), tab.edit_host.clone())
        };
        let splitter = window
            .center_splits
            .root
            .first_child()
            .and_downcast::<gtk4::Paned>()
            .unwrap();
        splitter.set_position(777);
        assert!(
            pump_until(WAIT, || host.width() >= 760
                && blocks.effective_column_width(0.0) >= 700.0),
            "editor host {}, column {}, splitter {} [{}..{}]",
            host.width(),
            blocks.effective_column_width(0.0),
            splitter.position(),
            splitter.min_position(),
            splitter.max_position()
        );
        for kind in [
            EditBlockKind::Image,
            EditBlockKind::DisplayMath,
            EditBlockKind::Table,
        ] {
            assert!(pump_until(WAIT, || blocks
                .block_slots()
                .iter()
                .any(|(item, slot)| *item == kind && slot.is_mapped())));
        }
        let wide = (host.width(), blocks.effective_column_width(0.0));
        assert!(blocks.activate_table_cell_by_table_index(0, 1, 0));
        assert!(pump_until(WAIT, || floating_bar(&page.child())
            .is_some_and(|bar| bar.is_mapped())));
        splitter.set_position(260);
        let fits = pump_until(WAIT, || {
            let slots = blocks.block_slots();
            host.width() == 260
                && blocks.effective_column_width(0.0) == 212.0
                && slots
                    .iter()
                    .all(|(_, slot)| !slot.is_mapped() || slot.width() <= 212)
                && floating_bar(&page.child())
                    .is_some_and(|bar| bar.is_mapped() && bar.width() <= 212)
        });
        assert!(
            fits,
            "host {}, content {}, splitter {} [{}..{}], slots {:?}, floating bar {:?}, table active {}",
            host.width(),
            blocks.effective_column_width(0.0),
            splitter.position(),
            splitter.min_position(),
            splitter.max_position(),
            blocks
                .block_slots()
                .iter()
                .map(|(kind, slot)| (kind, slot.width(), slot.is_mapped()))
                .collect::<Vec<_>>(),
            floating_bar(&page.child()).map(|bar| (bar.width(), bar.is_mapped())),
            blocks.is_table_editing()
        );
        eprintln!(
            "L31b one-step editor pane {} -> 260, content {} -> 212",
            wide.0, wide.1
        );
        blocks.commit_and_close_inline_editors(false);
        close_test_window(win);
    });
}

fn right_click_tab(
    x: &mut crate::editor::l19a_xtest_helper::XTestClient,
    tabs: &adw::TabBar,
    name: &str,
) {
    use super::audit_l17b_lifecycle_tests::pump_ms;
    let tab =
        find_tab(tabs.upcast_ref(), name).unwrap_or_else(|| panic!("native tab not found: {name}"));
    assert!(pump_until(WAIT, || tab.width() > 0 && tab.height() > 0));
    let (rx, ry) = x.widget_point_to_root(&tab, (tab.width() * 2 / 5) as f32, 12.0);
    x.right_click_at(rx, ry, pump_ms);
}

fn dismiss_tab_popover(
    x: &mut crate::editor::l19a_xtest_helper::XTestClient,
    window: &WindowInner,
) {
    use super::audit_l17b_lifecycle_tests::pump_ms;
    x.press_key(gtk4::gdk::Key::Escape, pump_ms);
    assert!(
        pump_until(WAIT, || window
            .state
            .borrow()
            .tab_menu_target
            .upgrade()
            .is_none()),
        "tab popover dismissal must clear tab_menu_target"
    );
}

#[test]
fn l31b_tab_context_menu_keeps_single_model_and_survives_right_click() {
    use super::audit_l17b_lifecycle_tests::pump_ms;
    use crate::editor::l19a_xtest_helper::XTestClient;
    use crate::i18n::{Key, fmt1, tr};

    with_note_window("L31bTabContextMenu", |win| {
        let window = &win.inner;
        let alpha = note(window, "Alpha.md", "# Alpha\n\nFirst note.\n");
        let beta = note(window, "Beta.md", "# Beta\n\nSecond note.\n");
        let pane = window.pane_of_page(&alpha).expect("alpha pane");
        assert_eq!(
            window.pane_of_page(&beta).expect("beta pane").id,
            pane.id,
            "both notes must start in the same pane"
        );
        pump_ms(200);

        let model_before = pane.view.menu_model().expect("tab menu model attached");
        let ptr_before = model_before.as_ptr() as usize;
        let mut x = XTestClient::connect();

        right_click_tab(&mut x, &pane.tabs, "Alpha.md");
        assert!(
            pump_until(WAIT, || window.state.borrow().tab_menu_target.upgrade()
                == Some(alpha.clone())),
            "right click must open the tab context menu for Alpha.md"
        );
        let model_after = pane.view.menu_model().expect("tab menu model attached");
        assert_eq!(
            model_after.as_ptr() as usize,
            ptr_before,
            "single-pane right click must keep the same menu_model instance"
        );
        let mut single_entries = Vec::new();
        collect_menu_entries(&model_after, &mut single_entries);
        assert!(
            single_entries.iter().any(|(label, action)| {
                action.as_deref() == Some("win.split-note-right")
                    && label.as_str() == tr(Key::SplitRight)
            }),
            "single-pane menu must offer Split Right: {single_entries:?}"
        );
        for action in [
            "win.tab-menu-close",
            "win.tab-menu-close-others",
            "win.close-all-tabs",
        ] {
            assert!(
                single_entries
                    .iter()
                    .any(|(_, entry_action)| entry_action.as_deref() == Some(action)),
                "single-pane menu missing {action}: {single_entries:?}"
            );
        }
        assert!(
            !single_entries
                .iter()
                .any(|(_, action)| action.as_deref() == Some("win.move-note-to-split")),
            "single-pane menu must not offer move-to-split: {single_entries:?}"
        );
        dismiss_tab_popover(&mut x, window);

        window.split_note_page(&beta, pane.id);
        wait_for_panes(window, 2);
        assert_eq!(
            window.pane_of_page(&alpha).expect("alpha pane").id,
            pane.id,
            "Alpha.md must remain in the original pane"
        );

        right_click_tab(&mut x, &pane.tabs, "Alpha.md");
        assert!(
            pump_until(WAIT, || window.state.borrow().tab_menu_target.upgrade()
                == Some(alpha.clone())),
            "second right click must open the tab context menu for Alpha.md"
        );
        let model_split = pane.view.menu_model().expect("tab menu model attached");
        assert_eq!(
            model_split.as_ptr() as usize,
            ptr_before,
            "split-pane right click must update the same menu_model instance in place"
        );
        let mut split_entries = Vec::new();
        collect_menu_entries(&model_split, &mut split_entries);
        assert!(
            split_entries.iter().any(|(label, action)| {
                action.as_deref() == Some("win.move-note-to-split")
                    && label == &fmt1(Key::MoveToSplit, 2)
            }),
            "split-pane menu must offer Move to Split 2: {split_entries:?}"
        );
        assert!(
            split_entries.iter().any(|(label, action)| {
                action.as_deref() == Some("win.split-note-right")
                    && label.as_str() == tr(Key::SplitRight)
            }),
            "split-pane menu must still offer Split Right: {split_entries:?}"
        );
        dismiss_tab_popover(&mut x, window);
        close_test_window(win);
    });
}

#[test]
fn l31b_focus_switch_preserves_both_visible_toolbars_and_active_target() {
    with_note_window("L31bFocus", |win| {
        let window = &win.inner;
        let alpha = note(window, "Alpha.md", "# Alpha\n\nFirst visible editor.\n");
        window.switch_edit_mode();
        let beta = note(window, "Beta.md", "# Beta\n\nSecond visible editor.\n");
        window.switch_edit_mode();
        window.split_note_page(&beta, window.center_splits.focused_pane.get());
        wait_for_panes(window, 2);
        window.select_note_page(&alpha);
        assert_eq!(window.active_tab_path().as_deref(), Some("Alpha.md"));
        let alpha_tab = window.state.borrow().tabs["Alpha.md"].tab_id;
        let beta_tab = window.state.borrow().tabs["Beta.md"].tab_id;
        assert!(window.visible_tab_ids().contains(&alpha_tab));
        assert!(window.visible_tab_ids().contains(&beta_tab));
        window.select_note_page(&beta);
        assert_eq!(window.active_tab_path().as_deref(), Some("Beta.md"));
        let gamma = note(window, "Gamma.md", "# Gamma\n");
        assert_eq!(
            window.pane_of_page(&gamma).unwrap().id,
            window.center_splits.focused_pane.get()
        );
        close_test_window(win);
    });
}
