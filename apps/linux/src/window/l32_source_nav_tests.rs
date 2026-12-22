// Copyright (C) 2026 groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::audit_l17b_lifecycle_tests::pump_ms;
use super::l20b_chrome_focus_tests::close_test_window;
use super::l30_shell_readonly_source_tests::capture_window_rgba;
use super::shell::WindowInner;
use super::source_nav::{SourceLaunch, SourceLink};
use super::state::NoteNavTarget;
use crate::editor::l19a_xtest_helper::XTestClient;
use crate::reading::surface::ReadingSegment;
use crate::settings::SettingsPage;
use crate::test_support::{pump_until, wait_for_note, with_note_window};
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::{ActionRowExt, ComboRowExt};
use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(5);

fn put_note(window: &Rc<WindowInner>, name: &str, text: &str) -> PathBuf {
    let root = window.state.borrow().vault_root().unwrap();
    let path = Path::new(&root).join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

fn shot(window: &WindowInner, name: &str) {
    if let Some(dir) = std::env::var_os("HORTUS_L32_SCREENSHOTS") {
        let path = PathBuf::from(dir).join(format!("{name}.png"));
        let (width, height, _) = capture_window_rgba(&window.window, &path).unwrap();
        eprintln!("L32 {name} {width}x{height}");
    }
}

fn click_label(view: &gtk4::TextView, needle: &str, ctrl: bool) {
    let buffer = view.buffer();
    let text = buffer.slice(&buffer.start_iter(), &buffer.end_iter(), true);
    let byte = text
        .find(needle)
        .unwrap_or_else(|| panic!("missing label {needle}"));
    let offset = text[..byte].chars().count() as i32;
    let rect = view.iter_location(&buffer.iter_at_offset(offset));
    let (x, y) = view.buffer_to_window_coords(
        gtk4::TextWindowType::Widget,
        rect.x() + rect.width().max(2) / 2,
        rect.y() + rect.height().max(2) / 2,
    );
    let mut mouse = XTestClient::connect();
    let (x, y) = mouse.widget_point_to_root(view, x as f32, y as f32);
    if ctrl {
        mouse.ctrl_click_at(x, y, pump_ms);
    } else {
        mouse.click_at(x, y, pump_ms);
    }
}

fn source_line(window: &WindowInner, path: &str, line: i32) -> bool {
    let state = window.state.borrow();
    state.tabs.get(path).is_some_and(|tab| {
        let cursor = tab.edit_buffer.iter_at_mark(&tab.edit_buffer.get_insert());
        tab.source_highlight.is_active()
            && cursor.line() + 1 == line
            && !tab.edit_state.borrow().dirty
    })
}

#[test]
fn l32_a1_reading_and_editor_links_cross_splits_and_clear_highlight() {
    with_note_window("L32Links", |win| {
        let window = &win.inner;
        let target = (1..=80)
            .map(|line| format!("Source line {line:02}\n"))
            .collect::<String>();
        put_note(window, "Target Text.txt", &target);
        let source = "# Source\n\n[Relative](<../Target Text.txt#L42-L45>)\n\n[Reference][code]\n\n[code]: <../Target Text.txt#L999>\n\n| Field |\n| --- |\n| [Table](<../Target Text.txt#L30>) |\n| [Cell ref][tbl] |\n\n[tbl]: <../Target Text.txt#L31>\n";
        put_note(window, "docs/Source.md", source);
        window.open_note_at("Target Text.txt", None);
        wait_for_note(window, "Target Text.txt");
        window.open_note_at("docs/Source.md", None);
        wait_for_note(window, "docs/Source.md");
        let (source_page, target_pane) = {
            let state = window.state.borrow();
            (
                state.tabs["docs/Source.md"].page.clone(),
                state.tabs["Target Text.txt"].pane_id,
            )
        };
        window.split_note_page(&source_page, target_pane);
        assert!(pump_until(WAIT, || window.active_tab_path().as_deref()
            == Some("docs/Source.md")));
        pump_ms(160);
        let reading = window.state.borrow().tabs["docs/Source.md"]
            .reading
            .clone()
            .unwrap();
        click_label(&reading.text_views()[0].0, "Relative", false);
        assert!(pump_until(WAIT, || {
            let state = window.state.borrow();
            state.tabs["Target Text.txt"].source_highlight.is_active()
                && window.center_splits.focused_pane.get() == target_pane
        }));
        pump_ms(150);
        shot(window, "01-source-line");
        {
            let target_tab = &window.state.borrow().tabs["Target Text.txt"];
            assert!(!target_tab.edit_state.borrow().dirty);
            assert!(target_tab.reading_scrolled.vadjustment().value() > 200.0);
        }
        window.select_note_page(&source_page);
        assert!(
            !window.state.borrow().tabs["Target Text.txt"]
                .source_highlight
                .is_active()
        );

        let table = reading
            .segments
            .iter()
            .find_map(|segment| match segment {
                ReadingSegment::Table { table, .. } => Some(table),
                _ => None,
            })
            .unwrap();
        let cell = table.cells()[1]
            .content
            .clone()
            .downcast::<gtk4::TextView>()
            .unwrap();
        assert!(cell.is_mapped());
        assert!(table.cells()[1].link_ranges.is_some());
        click_label(&cell, "Table", false);
        assert!(pump_until(WAIT, || {
            window.state.borrow().tabs["Target Text.txt"]
                .source_highlight
                .is_active()
        }));

        pump_ms(380);
        window.select_note_page(&source_page);
        let reference = table.cells()[2]
            .content
            .clone()
            .downcast::<gtk4::TextView>()
            .unwrap();
        assert!(table.cells()[2].link_ranges.is_some());
        click_label(&reference, "Cell ref", false);
        assert!(pump_until(WAIT, || {
            window.state.borrow().tabs["Target Text.txt"]
                .source_highlight
                .is_active()
        }));

        pump_ms(380);
        window.select_note_page(&source_page);
        window.toggle_source_mode();
        pump_ms(200);
        let source_view = window.state.borrow().tabs["docs/Source.md"]
            .edit_view
            .clone();
        click_label(&source_view, "Reference", true);
        assert!(pump_until(WAIT, || {
            window.state.borrow().tabs["Target Text.txt"]
                .source_highlight
                .is_active()
        }));
        window.switch_edit_mode();
        window.navigate_note(
            "Target Text.txt",
            NoteNavTarget::SourceLine {
                start_line: 999,
                end_line: None,
                column: Some(2),
                enter_edit: false,
            },
        );
        // GTK retains the final empty line after the last newline.
        assert!(source_line(window, "Target Text.txt", 81));
        let (page, highlight) = {
            let state = window.state.borrow();
            let tab = &state.tabs["Target Text.txt"];
            assert_eq!(tab.edit_state.borrow().text, target);
            (tab.page.clone(), Rc::downgrade(&tab.source_highlight))
        };
        window.close_note_page(&page);
        assert!(pump_until(WAIT, || highlight.upgrade().is_none()));
        put_note(window, "New target.txt", &target);
        window.follow_source_link(
            "docs/Source.md",
            SourceLink::Markdown("../New%20target.txt#L44".into()),
        );
        wait_for_note(window, "New target.txt");
        assert!(pump_until(WAIT, || {
            let state = window.state.borrow();
            let tab = &state.tabs["New target.txt"];
            tab.source_highlight.is_active() && tab.reading_scrolled.vadjustment().value() > 200.0
        }));
        close_test_window(win);
    });
}

#[test]
fn l32_a1_external_launches_and_blocked_targets() {
    with_note_window("L32Launch", |win| {
        let window = &win.inner;
        let seen = Rc::new(RefCell::new(Vec::new()));
        window.source_launch_stub.replace(Some(Rc::new({
            let seen = Rc::clone(&seen);
            move |action| seen.borrow_mut().push(action)
        })));
        let code = put_note(window, "example.rs", "fn example() {}\n");
        let script = put_note(window, "run.sh", "#!/bin/sh\nexit 0\n");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(put_note(window, "bytes", ""), b"\x7fELF\x02\0").unwrap();
        let follow = |destination: &str| {
            window.follow_source_link("Alpha.md", SourceLink::Markdown(destination.into()));
        };
        follow("example.rs#L42");
        follow("run.sh#L2");
        assert_eq!(
            window.state.borrow().last_toast.as_deref(),
            Some(crate::i18n::tr(
                crate::i18n::Key::SourceLinkBlockedExecutable
            ))
        );
        follow("bytes");
        assert_eq!(
            window.state.borrow().last_toast.as_deref(),
            Some(crate::i18n::tr(crate::i18n::Key::SourceLinkBlockedBinary))
        );
        follow("javascript:blocked");
        assert_eq!(
            window.state.borrow().last_toast.as_deref(),
            Some(crate::i18n::tr(crate::i18n::Key::SourceLinkUnsafe))
        );
        follow("https://example.invalid/");
        follow("mailto:notes@example.invalid");
        {
            let seen = seen.borrow();
            assert_eq!(seen.len(), 3);
            assert!(matches!(&seen[0], SourceLaunch::File(path) if Path::new(path) == code));
            assert!(
                matches!(&seen[1], SourceLaunch::Uri(uri) if uri == "https://example.invalid/")
            );
            assert!(
                matches!(&seen[2], SourceLaunch::Uri(uri) if uri == "mailto:notes@example.invalid")
            );
        }
        let config_path = config_path(window);
        let fake = config_path.parent().unwrap().join("editor-stub");
        std::fs::write(&fake, "#!/bin/sh\nexit 99\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(&config_path, format!(
            "[external_editor]\npreset = \"custom\"\ncommand = {:?}\nargs = [\"--at\", \"{{file}}:{{line}}:{{end_line}}:{{col}}\"]\n",
            fake.to_string_lossy(),
        )).unwrap();
        assert!(pump_until(WAIT, || window
            .state
            .borrow()
            .services
            .as_ref()
            .unwrap()
            .config
            .snapshot()
            .external_editor
            .is_configured()));
        window.follow_source_link(
            crate::agent::message_renderer::VIRTUAL_AGENT_DOC_ID,
            SourceLink::Markdown("example.rs#L4-L7".into()),
        );
        assert!(pump_until(WAIT, || seen.borrow().len() == 4));
        let seen = seen.borrow();
        let SourceLaunch::Editor(editor) = &seen[3] else {
            panic!("expected editor command")
        };
        assert_eq!(editor.executable, fake.to_string_lossy());
        assert_eq!(
            editor.args,
            ["--at".to_string(), format!("{}:4:7", code.display())]
        );
        assert_eq!(window.state.borrow().tabs.len(), 1);
        close_test_window(win);
    });
}

fn config_path(window: &WindowInner) -> PathBuf {
    PathBuf::from(
        window
            .state
            .borrow()
            .services
            .as_ref()
            .unwrap()
            .config
            .snapshot()
            .config_path,
    )
}

fn diag_state(
    window: &WindowInner,
    stage: &str,
    card: &crate::render::diagram_card::DiagramCard,
    canvas: &gtk4::DrawingArea,
    x: f32,
    y: f32,
    screen: (i16, i16),
) -> String {
    let state = window.state.borrow();
    let tab = &state.tabs["Diagrams.md"];
    let cursor = tab.edit_buffer.iter_at_mark(&tab.edit_buffer.get_insert());
    let rv = tab.reading_scrolled.vadjustment();
    let ev = tab.edit_scrolled.vadjustment();
    let preview = &tab.live_preview_blocks;
    let picked = canvas
        .native()
        .and_then(|native| {
            let native_w: gtk4::Widget = native.upcast();
            let pt = canvas.compute_point(&native_w, &gtk4::graphene::Point::new(x, y))?;
            native_w
                .pick(pt.x() as f64, pt.y() as f64, gtk4::PickFlags::DEFAULT)
                .map(|w| {
                    let classes = w
                        .css_classes()
                        .iter()
                        .map(|c| c.to_string())
                        .collect::<Vec<_>>()
                        .join(".");
                    format!(
                        "{}({classes}) mapped={} {}x{}",
                        w.type_().name(),
                        w.is_mapped(),
                        w.width(),
                        w.height()
                    )
                })
        })
        .unwrap_or_else(|| "none".to_string());
    let canvas_pt = canvas
        .native()
        .and_then(|native| {
            let native_w: gtk4::Widget = native.upcast();
            canvas
                .compute_point(&native_w, &gtk4::graphene::Point::new(x, y))
                .map(|p| format!("({:.1},{:.1})", p.x(), p.y()))
        })
        .unwrap_or_else(|| "none".to_string());
    format!(
        "stage={stage} gtk={}.{}.{} editing={} cursor_line={} highlight_active={} dirty={} focus_open={} native_pt={canvas_pt} screen=({},{}) win={}x{} canvas={}x{} mapped={} picked=[{picked}] card_pending_relayout={} has_pending_reposition={} has_pending_preparation={} read_vadj=({:.1}/{:.1}/{:.1}) edit_vadj=({:.1}/{:.1}/{:.1})",
        gtk4::major_version(),
        gtk4::minor_version(),
        gtk4::micro_version(),
        tab.editing,
        cursor.line() + 1,
        tab.source_highlight.is_active(),
        tab.edit_state.borrow().dirty,
        window.focus.is_open(),
        screen.0,
        screen.1,
        window.window.width(),
        window.window.height(),
        canvas.width(),
        canvas.height(),
        canvas.is_mapped(),
        card.has_pending_relayout_for_test(),
        preview.has_pending_reposition(),
        preview.has_pending_preparation(),
        rv.value(),
        rv.upper(),
        rv.page_size(),
        ev.value(),
        ev.upper(),
        ev.page_size(),
    )
}

fn wait_reading_text_heights(window: &WindowInner, path: &str) -> Vec<(usize, i32, i32)> {
    let settled = pump_until(WAIT, || {
        let state = window.state.borrow();
        let Some(reading) = state.tabs.get(path).and_then(|tab| tab.reading.as_ref()) else {
            return false;
        };
        let mut count = 0usize;
        let all_ok = reading.segments.iter().all(|seg| match seg {
            ReadingSegment::Text(t) => {
                count += 1;
                t.view.is_mapped() && t.view.height() > 10 && t.view.height() < 200
            }
            _ => true,
        });
        count > 0 && all_ok
    });
    let state = window.state.borrow();
    let heights = state.tabs[path]
        .reading
        .as_ref()
        .unwrap()
        .segments
        .iter()
        .enumerate()
        .filter_map(|(idx, seg)| match seg {
            ReadingSegment::Text(t) => Some((idx, t.view.width(), t.view.height())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        settled,
        "stage1_reading_card text segments did not converge to (10, 200)px: {heights:?}"
    );
    heights
}

#[test]
fn l32_a2_mermaid_nodes_from_reading_focus_and_live_preview() {
    with_note_window("L32Mermaid", |win| {
        let window = &win.inner;
        let note = "---\ntitle: Unicode diagram offsets\n# 标题 😀\n---\n\n```mermaid\nflowchart TD\nA --> B\n```\n\nSecond\n\n```mermaid\nflowchart TD\n%% 节点 😀\nC --> D\n```\n";
        put_note(window, "Diagrams.md", note);
        window.open_note_at("Diagrams.md", None);
        wait_for_note(window, "Diagrams.md");
        pump_ms(240);
        // 显式锁定前驱与中间阅读态 TextView 已收敛为真实非零且未单字折行超高。
        let text_heights = wait_reading_text_heights(window, "Diagrams.md");
        assert!(
            text_heights.len() >= 2,
            "stage1_reading_card expected at least 2 text segments, got {text_heights:?}"
        );
        let card = {
            let state = window.state.borrow();
            state.tabs["Diagrams.md"]
                .reading
                .as_ref()
                .unwrap()
                .segments
                .iter()
                .filter_map(|segment| match segment {
                    ReadingSegment::Diagram { card, .. } => Some(card),
                    _ => None,
                })
                .next_back()
                .unwrap()
                .clone()
        };
        assert!(
            pump_until(WAIT, || !card.has_pending_relayout_for_test()),
            "stage1_reading_card diagram relayout did not settle"
        );
        let (canvas, x, y) = card.node_point_for_test("D").unwrap();
        assert!(
            pump_until(WAIT, || canvas.is_mapped()
                && canvas.width() > 0
                && canvas.height() > 0),
            "stage1_reading_card mermaid canvas should be mapped with non-zero allocation"
        );
        let mut mouse = XTestClient::connect();
        let (screen_x, screen_y) = mouse.widget_point_to_root(&canvas, x, y);
        mouse.click_at(screen_x, screen_y, pump_ms);
        assert!(
            !window.state.borrow().tabs["Diagrams.md"].editing,
            "stage1_reading_card plain click entered edit: {}",
            diag_state(
                window,
                "stage1_plain_click",
                &card,
                &canvas,
                x,
                y,
                (screen_x, screen_y),
            )
        );
        // 将光标移离节点与首张图卡并拉开超过 GTK 400 ms 双击合并窗口的间隔，
        // 避免同坐标 Ctrl+单击被并成 n_press=2，也避免悬停提示残留遮挡点击。
        mouse.move_pointer(16, 80);
        pump_ms(650);
        assert!(
            pump_until(WAIT, || !card.has_pending_relayout_for_test()),
            "stage1_reading_card diagram relayout did not settle before ctrl+click"
        );
        let (canvas, x, y) = card.node_point_for_test("D").unwrap();
        let screen1 = diagram_click((canvas.clone(), x, y));
        let ok1 = pump_until(WAIT, || source_line(window, "Diagrams.md", 16));
        assert!(
            ok1,
            "stage1_reading_card ctrl+click timed out: {}",
            diag_state(window, "stage1_reading_card", &card, &canvas, x, y, screen1,)
        );
        assert!(
            window.state.borrow().tabs["Diagrams.md"].editing,
            "stage1_reading_card editing flag false: {}",
            diag_state(window, "stage1_reading_card", &card, &canvas, x, y, screen1,)
        );

        window.switch_edit_mode();
        pump_ms(210);
        window.open_focus_mode("Diagrams.md", 2);
        assert!(
            pump_until(WAIT, || window.focus.is_open()),
            "stage2_focus_mode did not open"
        );
        pump_ms(320);
        let (fcanvas, fx, fy) = window.focus.node_point_for_test("D").unwrap();
        let fscreen = diagram_click((fcanvas.clone(), fx, fy));
        let ok2 = pump_until(WAIT, || {
            !window.focus.is_open() && source_line(window, "Diagrams.md", 16)
        });
        assert!(
            ok2,
            "stage2_focus_mode ctrl+click timed out: {}",
            diag_state(
                window,
                "stage2_focus_mode",
                &card,
                &fcanvas,
                fx,
                fy,
                fscreen,
            )
        );

        window.navigate_note(
            "Diagrams.md",
            NoteNavTarget::SourceLine {
                start_line: 1,
                end_line: None,
                column: None,
                enter_edit: false,
            },
        );
        let preview = window.state.borrow().tabs["Diagrams.md"]
            .live_preview_blocks
            .clone();
        assert!(
            pump_until(WAIT, || !preview.has_pending_preparation()
                && !preview.has_pending_reposition()
                && preview.diagram_for_test(1).is_some()),
            "stage3_live_preview diagram did not become ready"
        );
        let card3 = preview.diagram_for_test(1).unwrap();
        pump_ms(240);
        assert!(
            pump_until(WAIT, || !preview.has_pending_preparation()
                && !preview.has_pending_reposition()
                && !card3.has_pending_relayout_for_test()),
            "stage3_live_preview layout/relayout did not settle"
        );
        let (pcanvas, px, py) = card3.node_point_for_test("D").unwrap();
        let pscreen = diagram_click((pcanvas.clone(), px, py));
        let ok3 = pump_until(WAIT, || source_line(window, "Diagrams.md", 16));
        assert!(
            ok3,
            "stage3_live_preview ctrl+click timed out: {}",
            diag_state(
                window,
                "stage3_live_preview",
                &card3,
                &pcanvas,
                px,
                py,
                pscreen,
            )
        );
        assert_eq!(
            window.state.borrow().tabs["Diagrams.md"]
                .edit_state
                .borrow()
                .text,
            note
        );
        close_test_window(win);
    });
}

fn diagram_click((canvas, x, y): (gtk4::DrawingArea, f32, f32)) -> (i16, i16) {
    assert!(
        pump_until(WAIT, || canvas.is_mapped()
            && canvas.width() > 0
            && canvas.height() > 0),
        "mermaid canvas should be mapped with non-zero allocation"
    );
    let mut mouse = XTestClient::connect();
    let (x, y) = mouse.widget_point_to_root(&canvas, x, y);
    mouse.ctrl_click_at(x, y, pump_ms);
    (x, y)
}

#[test]
fn l32_a3_settings_probe_atomic_save_conflict_and_theme() {
    with_note_window("L32Settings", |win| {
        let window = &win.inner;
        let config = config_path(window);
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        let executable = config.parent().unwrap().join("viewer");
        std::fs::write(&executable, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(&config, "# Keep this comment\nunknown_key = true\n").unwrap();

        let manager = adw::StyleManager::default();
        let previous = manager.color_scheme();
        manager.set_color_scheme(adw::ColorScheme::ForceLight);
        window.open_settings_dialog(Some(SettingsPage::Appearance));
        let dialog = window.state.borrow().settings_dialog.clone().unwrap();
        assert!(pump_until(WAIT, || dialog.config_loaded_for_test()));
        let (choice, command, arguments, status) = dialog.editor_rows_for_test();
        assert_eq!(choice.selected(), 0);
        let presets = hortus_ffi::external_editor_presets();
        assert_eq!(choice.model().unwrap().n_items(), presets.len() as u32 + 2);
        choice.set_selected(1);
        assert!(!command.is_visible());
        choice.set_selected(presets.len() as u32 + 1);
        command.set_text(&executable.to_string_lossy());
        arguments.set_text("--goto {file}:{line}");
        assert!(pump_until(WAIT, || status
            .subtitle()
            .is_some_and(|value| value.contains("viewer"))));
        pump_ms(250);
        shot(window, "02-editor-settings-light");
        manager.set_color_scheme(adw::ColorScheme::ForceDark);
        pump_ms(300);
        shot(window, "03-editor-settings-dark");
        dialog.save_config_for_test(false);
        assert!(pump_until(WAIT, || dialog.saved_and_closed_for_test()));
        assert!(
            window
                .state
                .borrow()
                .services
                .as_ref()
                .unwrap()
                .config
                .snapshot()
                .external_editor
                .is_configured()
        );
        let saved = std::fs::read_to_string(&config).unwrap();
        assert!(saved.contains("# Keep this comment") && saved.contains("unknown_key = true"));

        window.open_settings_dialog(Some(SettingsPage::Appearance));
        let conflict = window.state.borrow().settings_dialog.clone().unwrap();
        assert!(pump_until(WAIT, || conflict.config_loaded_for_test()));
        std::fs::write(&config, format!("{saved}\n# Concurrent update\n")).unwrap();
        conflict.save_config_for_test(false);
        assert!(pump_until(WAIT, || conflict.last_conflict_for_test()));
        assert!(
            std::fs::read_to_string(config)
                .unwrap()
                .contains("# Concurrent update")
        );
        conflict.force_close();
        manager.set_color_scheme(previous);
        drop(dialog);
        drop(conflict);
        close_test_window(win);
    });
}

#[test]
fn l32_a1_standalone_same_document_wiki_links_and_window_reuse() {
    with_note_window("L32Standalone", |win| {
        let window = &win.inner;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Outside.md");
        let other = temp.path().join("Other.md");
        let config = temp.path().join("config.toml");
        std::fs::write(&config, "a = 1\nb = 2\nc = 3\n").unwrap();
        std::fs::write(&other, "# Other\n\nThird line\nFourth line\n").unwrap();
        std::fs::write(&path, "# Outside\n\n[Jump](#L9)\n\n[Heading](#Details)\n\n[[Other#L3-L4]] and [[config.toml#L3]]\n\n## Details\n\nText\n").unwrap();
        click_standalone_links(window, &path, &other, &config);
        close_test_window(win);
    });
}

fn click_standalone_links(window: &Rc<WindowInner>, path: &Path, other: &Path, config: &Path) {
    use crate::core::CliOptions;
    use crate::window::HortusWindow;

    let services = window.state.borrow().services.clone().unwrap();
    let app = window
        .window
        .application()
        .and_downcast::<adw::Application>()
        .unwrap();
    let outside = HortusWindow::new_standalone(
        &app,
        hortus_vault::note::resolve_standalone_path(path).unwrap(),
        CliOptions::default(),
        Some(services),
    );
    outside.present();
    let key = path.to_str().unwrap();
    wait_for_note(&outside.inner, key);
    pump_ms(200);
    let edit_view = outside.inner.state.borrow().tabs[key].edit_view.clone();
    click_label(&edit_view, "Jump", true);
    assert!(pump_until(WAIT, || source_line(&outside.inner, key, 9)));
    outside.inner.switch_edit_mode();
    pump_ms(240);
    let reading = outside.inner.state.borrow().tabs[key]
        .reading
        .clone()
        .unwrap();
    click_label(&reading.text_views()[0].0, "Heading", false);
    assert_eq!(
        outside.inner.state.borrow().tabs[key]
            .edit_state
            .borrow()
            .text
            .lines()
            .nth(8),
        Some("## Details")
    );

    outside.inner.follow_source_link(
        key,
        SourceLink::Wiki {
            target: "Other".into(),
            heading: Some("L3-L4".into()),
        },
    );
    let other_key = other.to_str().unwrap();
    assert!(pump_until(WAIT, || {
        let keys = app.windows();
        keys.len() == 3
            && keys
                .iter()
                .any(|item| item.title().is_some_and(|title| title.contains("Other")))
    }));
    outside
        .inner
        .follow_source_link(key, SourceLink::Markdown(format!("{other_key}#L4")));
    assert_eq!(app.windows().len(), 3);
    outside.inner.follow_source_link(
        key,
        SourceLink::Wiki {
            target: "config.toml".into(),
            heading: Some("L3".into()),
        },
    );
    assert!(pump_until(WAIT, || app.windows().len() == 4));
    for child in app.windows() {
        if child != outside.inner.window.clone().upcast::<gtk4::Window>()
            && child != window.window.clone().upcast::<gtk4::Window>()
        {
            child.close();
        }
    }
    close_test_window(outside);
    assert!(config.is_file());
}

#[test]
fn l32_a2_independent_mermaid_and_invalid_range_fallback() {
    with_note_window("L32Mmd", |win| {
        let window = &win.inner;
        let source = "flowchart TD\n%% 标题 😀\nA --> B\n";
        put_note(window, "Graph.mmd", source);
        window.open_note_at("Graph.mmd", None);
        wait_for_note(window, "Graph.mmd");
        let (card, mut hit) = {
            let state = window.state.borrow();
            let tab = &state.tabs["Graph.mmd"];
            let ReadingSegment::Diagram { card, .. } = &tab.reading.as_ref().unwrap().segments[0]
            else {
                panic!("expected Mermaid card")
            };
            let hit = tab.prepared_diagrams[0]
                .scene
                .as_ref()
                .unwrap()
                .hit_regions
                .iter()
                .find(|hit| hit.node_id == "B")
                .unwrap()
                .clone();
            (card.clone(), hit)
        };
        assert_eq!(
            super::source_nav::diagram_source_lines(source, true, 1, &hit),
            Some((3, 3))
        );
        hit.source_end = u64::MAX;
        assert_eq!(
            super::source_nav::diagram_source_lines(source, true, 1, &hit),
            Some((1, 1))
        );
        pump_ms(210);
        diagram_click(card.node_point_for_test("B").unwrap());
        assert!(pump_until(WAIT, || source_line(window, "Graph.mmd", 3)));
        assert_eq!(
            window.state.borrow().tabs["Graph.mmd"]
                .edit_state
                .borrow()
                .text,
            source
        );
        close_test_window(win);
    });
}

fn reading_line_has_paragraph_highlight(buffer: &gtk4::TextBuffer, needle: &str) -> bool {
    let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
    let byte = text
        .find(needle)
        .unwrap_or_else(|| panic!("missing reading text {needle}"));
    let offset = text[..byte].chars().count() as i32;
    buffer
        .iter_at_offset(offset)
        .tags()
        .into_iter()
        .any(|tag| tag.paragraph_background_rgba().is_some())
}

#[test]
fn l32_v2_reading_highlight_tracks_segment_boundaries() {
    with_note_window("L32Boundary", |win| {
        let window = &win.inner;
        let note = concat!(
            "Alpha first.\n",
            "Alpha second.\n",
            "```rust\n",
            "fn code() {}\n",
            "```\n",
            "Beta after code.\n",
            "Beta second.\n",
            "\n",
            "| Col | Value |\n",
            "| --- | --- |\n",
            "| a | b |\n",
            "\n",
            "Gamma after table.\n",
            "Delta tail.\n",
        );
        put_note(window, "Boundary.md", note);
        window.open_note_at("Boundary.md", None);
        wait_for_note(window, "Boundary.md");
        assert!(pump_until(WAIT, || {
            window.active_tab_path().as_deref() == Some("Boundary.md")
        }));
        pump_ms(180);
        let reading = window.state.borrow().tabs["Boundary.md"]
            .reading
            .clone()
            .unwrap();
        let mut texts = Vec::new();
        let mut code = None;
        let mut table = None;
        for segment in &reading.segments {
            match segment {
                ReadingSegment::Text(seg) => {
                    texts.push((seg.source_start, seg.source_end, seg.buffer.clone()))
                }
                ReadingSegment::CodeBlock {
                    card,
                    source_start,
                    source_end,
                } => {
                    code = Some((card.widget().clone(), *source_start, *source_end));
                }
                ReadingSegment::Table {
                    table: block,
                    source_start,
                    source_end,
                } => {
                    table = Some((block.widget().clone(), *source_start, *source_end));
                }
                _ => panic!("unexpected reading segment in Boundary.md"),
            }
        }
        assert_eq!(texts.len(), 3);
        let (code_widget, code_start, code_end) = code.unwrap();
        let (table_widget, table_start, table_end) = table.unwrap();
        let (first_start, first_end, first_buffer) = &texts[0];
        let (middle_start, middle_end, middle_buffer) = &texts[1];
        let (last_start, last_end, last_buffer) = &texts[2];
        let total = note.encode_utf16().count() as u64;
        assert_eq!(*first_start, 0);
        assert_eq!(*first_end, code_start);
        assert_eq!(code_end, *middle_start);
        assert_eq!(*middle_end, table_start);
        assert!(table_end > *last_start);
        let line_start = |line: u32| super::source_nav::line_offsets(note, line, None, None).0;
        assert_eq!(line_start(3), code_start);
        assert_eq!(line_start(6), code_end);
        assert_eq!(line_start(9), table_start);
        assert_eq!(line_start(13), table_end);
        assert_eq!(line_start(14), *last_end);
        assert_eq!(line_start(999), total);
        let highlight_class = "hortus-source-line-highlight";
        let navigate = |line: u32| {
            window.navigate_note(
                "Boundary.md",
                NoteNavTarget::SourceLine {
                    start_line: line,
                    end_line: None,
                    column: None,
                    enter_edit: false,
                },
            );
            pump_ms(40);
            assert!(
                window.state.borrow().tabs["Boundary.md"]
                    .source_highlight
                    .is_active()
            );
        };

        // 紧邻文本段后的代码块首行：仅代码卡片高亮，前驱文本段零高亮标签。
        navigate(3);
        assert!(code_widget.has_css_class(highlight_class));
        assert!(!table_widget.has_css_class(highlight_class));
        assert!(!reading_line_has_paragraph_highlight(
            first_buffer,
            "Alpha first."
        ));
        assert!(!reading_line_has_paragraph_highlight(
            first_buffer,
            "Alpha second."
        ));

        // 紧邻代码块后的文本首行：仅中间文本段获高亮，代码卡片不挂高亮类。
        navigate(6);
        assert!(!code_widget.has_css_class(highlight_class));
        assert!(!table_widget.has_css_class(highlight_class));
        assert!(reading_line_has_paragraph_highlight(
            middle_buffer,
            "Beta after code."
        ));
        assert!(!reading_line_has_paragraph_highlight(
            middle_buffer,
            "Beta second."
        ));
        assert!(!reading_line_has_paragraph_highlight(
            first_buffer,
            "Alpha second."
        ));

        // 紧邻文本段后的表格首行：仅表格卡片高亮，前驱文本段零高亮标签。
        navigate(9);
        assert!(table_widget.has_css_class(highlight_class));
        assert!(!code_widget.has_css_class(highlight_class));
        assert!(!reading_line_has_paragraph_highlight(
            middle_buffer,
            "Beta after code."
        ));
        assert!(!reading_line_has_paragraph_highlight(
            middle_buffer,
            "Beta second."
        ));

        // 表格后的文本与文末行继续精准高亮，同时摘除表格高亮类。
        navigate(13);
        assert!(!table_widget.has_css_class(highlight_class));
        assert!(reading_line_has_paragraph_highlight(
            last_buffer,
            "Gamma after table."
        ));
        assert!(!reading_line_has_paragraph_highlight(
            last_buffer,
            "Delta tail."
        ));
        assert!(!reading_line_has_paragraph_highlight(
            middle_buffer,
            "Beta second."
        ));
        navigate(14);
        assert!(reading_line_has_paragraph_highlight(
            last_buffer,
            "Delta tail."
        ));
        assert!(!reading_line_has_paragraph_highlight(
            last_buffer,
            "Gamma after table."
        ));
        assert!(!table_widget.has_css_class(highlight_class));

        // 越界行钳位到文末段，不能误染任何前驱块或前驱文本。
        let (clamped, clamped_end) = (line_start(999), line_start(999));
        let (tags, cards) = reading.source_highlight_targets(clamped, clamped_end);
        assert_eq!(cards.len(), 0);
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].0, *last_buffer);
        navigate(999);
        assert!(!code_widget.has_css_class(highlight_class));
        assert!(!table_widget.has_css_class(highlight_class));
        close_test_window(win);
    });
}

#[test]
fn l32_v2_editor_spawn_returns_immediately_and_reaps_child() {
    let tmp = tempfile::tempdir().unwrap();
    let fifo = tmp.path().join("editor-input.fifo");
    let fifo_c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
    let pid_file = tmp.path().join("editor.pid");
    let script = tmp.path().join("blocking-editor.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\necho $$ > \"$1\"\ncat \"$2\" >/dev/null\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let editor = hortus_ffi::ExternalEditorLaunchInfo {
        executable: script.to_string_lossy().into_owned(),
        args: vec![
            pid_file.to_string_lossy().into_owned(),
            fifo.to_string_lossy().into_owned(),
        ],
    };
    let started = std::time::Instant::now();
    super::source_nav::spawn_editor_process(editor).unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(200),
        "editor startup waited on child process: {elapsed:?}"
    );
    assert!(pump_until(Duration::from_secs(2), || {
        std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|pid| pid.trim().parse::<u32>().ok())
            .is_some()
    }));
    let pid = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse::<u32>()
        .unwrap();
    let proc_entry = Path::new("/proc").join(pid.to_string());
    assert!(
        proc_entry.exists(),
        "blocking editor child exited before the pipe closed"
    );
    drop(std::fs::OpenOptions::new().write(true).open(&fifo).unwrap());
    assert!(
        pump_until(Duration::from_secs(5), || !proc_entry.exists()),
        "reaper thread did not collect exited editor child"
    );
}

#[test]
fn l32_v2_missing_editor_process_fails_and_shows_toast() {
    with_note_window("L32MissingEditor", |win| {
        let window = &win.inner;
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing-editor");
        let err = super::source_nav::spawn_editor_process(hortus_ffi::ExternalEditorLaunchInfo {
            executable: missing.to_string_lossy().into_owned(),
            args: vec![],
        })
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
        window.state.borrow_mut().last_toast = None;
        super::source_nav::launch_editor_async(
            window,
            hortus_ffi::ExternalEditorLaunchInfo {
                executable: missing.to_string_lossy().into_owned(),
                args: vec![],
            },
        );
        assert!(pump_until(WAIT, || {
            window.state.borrow().last_toast.as_deref()
                == Some(crate::i18n::tr(crate::i18n::Key::SourceLinkOpenFailed))
        }));
        close_test_window(win);
    });
}
