// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Linux 轻量编辑模式 GTK 集成测试，覆盖桌面路由、单文件编辑渲染、外改监听与文件夹升格。

use crate::core::{CliOptions, FileKind};
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::editor::live_preview::tests::run_on_gtk_test_thread;
use crate::i18n::{Key, tr};
use crate::platform::plain_text::PLAIN_TEXT_SYNTAX_TAG_NAMES;
use crate::services::AppServices;
use crate::window::HortusWindow;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use crate::window::open_router::{RouteOutcome, route_open_targets};
use crate::window::standalone::{
    STANDALONE_DEFAULT_HEIGHT, STANDALONE_DEFAULT_WIDTH, SUPPORTED_FILE_SUFFIXES,
    format_friendly_parent_dir, live_standalone_watch_threads,
};
use gtk4::gio;
use gtk4::prelude::*;
use hortus_ffi::{DocumentIssue, WorkspaceCore};
use libadwaita as adw;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn activate_win_action(win: &adw::ApplicationWindow, name: &str) {
    gio::prelude::ActionGroupExt::activate_action(win, name, None);
}

fn run_isolated_app(app_id: &str, body: impl FnOnce(&adw::Application) + 'static) {
    let app = adw::Application::builder()
        .application_id(app_id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let body_slot = std::cell::RefCell::new(Some(body));
    let panic_slot: Rc<std::cell::RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let panic_cb = Rc::clone(&panic_slot);
    app.connect_activate(move |app| {
        let Some(f) = body_slot.borrow_mut().take() else {
            return;
        };
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::platform::style::install_css();
            f(app);
        }));
        if let Err(payload) = res {
            *panic_cb.borrow_mut() = Some(payload);
        }
        for w in app.windows() {
            w.close();
        }
        pump_ms(120);
        app.quit();
    });
    let _ = app.run_with_args(&Vec::<String>::new());
    if let Some(payload) = panic_slot.borrow_mut().take() {
        std::panic::resume_unwind(payload);
    }
}

fn close_and_assert_zero_leak(win: HortusWindow) {
    let weak = win.downgrade();
    let gtk_win = win.inner.window.clone();
    win.inner.state.borrow_mut().close_approved = true;
    drop(win);
    gtk_win.close();
    drop(gtk_win);
    assert!(
        pump_until(2000, || weak.strong_count() == 0),
        "HortusWindow leaked: strong_count={}",
        weak.strong_count()
    );
}

fn wait_standalone_loaded(win: &HortusWindow) -> String {
    assert!(pump_until(5000, || {
        let st = win.inner.state.borrow();
        !st.tabs.is_empty()
            && st
                .tabs
                .values()
                .all(|t| t.source_loaded && t.reading_loaded && t.session.is_some())
    }));
    pump_ms(120);
    win.inner.active_tab_path().expect("standalone active tab")
}

fn route_targets(
    app: &adw::Application,
    services: &Arc<AppServices>,
    targets: &[PathBuf],
) -> crate::window::open_router::OpenRoutingReport {
    route_open_targets(
        app,
        targets,
        Some(Arc::clone(services)),
        &CliOptions::default(),
    )
}

fn open_single_standalone(
    app: &adw::Application,
    services: &Arc<AppServices>,
    path: &Path,
) -> (HortusWindow, String) {
    let r = route_targets(app, services, &[path.to_path_buf()]);
    let win = r.opened_windows.into_iter().next().expect("standalone");
    let key = wait_standalone_loaded(&win);
    (win, key)
}

fn with_tab<R>(
    win: &HortusWindow,
    key: &str,
    f: impl FnOnce(&crate::window::state::OpenNoteTab) -> R,
) -> R {
    let st = win.inner.state.borrow();
    f(st.tabs.get(key).expect("standalone tab"))
}

fn outline_toggle_visible(win: &HortusWindow) -> bool {
    win.inner
        .standalone_chrome
        .outline_toggle
        .as_ref()
        .is_some_and(|b| b.is_visible())
}

fn append_text_in_tab(win: &HortusWindow, key: &str, text: &str) {
    let buf = with_tab(win, key, |t| t.edit_buffer.clone());
    let mut end = buf.end_iter();
    buf.begin_user_action();
    buf.insert(&mut end, text);
    buf.end_user_action();
}

fn make_test_services(tmp: &tempfile::TempDir) -> Arc<AppServices> {
    let core = WorkspaceCore::in_directories(
        tmp.path().join("cfg").to_string_lossy().into_owned(),
        tmp.path().join("cache").to_string_lossy().into_owned(),
    )
    .unwrap();
    AppServices::init_for_test(core)
}

#[test]
fn core03_01_standalone_markdown_aliases_open_edit_and_save() {
    let name = "core03_01_standalone_markdown_aliases_open_edit_and_save";
    run_on_gtk_test_thread(name, move || {
        let log_guard = GtkLogGuard::install();
        run_isolated_app("org.hortus.test.Core03Standalone", |app| {
            let tmp = tempfile::tempdir().unwrap();
            let services = make_test_services(&tmp);
            assert_eq!(SUPPORTED_FILE_SUFFIXES.len(), 13);
            for suffix in ["md", "markdown", "mkd", "mdown", "mkdn"] {
                assert!(
                    SUPPORTED_FILE_SUFFIXES.contains(&suffix),
                    "missing suffix {suffix}"
                );
            }
            let docs = tmp.path().join("docs");
            std::fs::create_dir_all(&docs).unwrap();
            let files = [
                ("legacy.mkd", "# Legacy\n\nBody.\n"),
                ("UPPER.MKD", "# Upper\n\nBody.\n"),
                ("outline.mdown", "# Outline\n\nBody.\n"),
                ("field.mkdn", "# Field\n\nBody.\n"),
            ]
            .into_iter()
            .map(|(file_name, text)| {
                let path = docs.join(file_name);
                std::fs::write(&path, text).unwrap();
                (file_name, path)
            })
            .collect::<Vec<_>>();

            // 前两个走位置参数，后两个走 --open file:// URI。
            let options = CliOptions::parse([
                "hortus-gtk",
                "--",
                files[0].1.to_str().unwrap(),
                files[1].1.to_str().unwrap(),
            ])
            .unwrap();
            let first = route_open_targets(
                app,
                &options.open_targets,
                Some(Arc::clone(&services)),
                &options,
            );
            assert!(first.errors.is_empty(), "{:?}", first.errors);
            assert_eq!(first.opened_windows.len(), 2);

            let uri_mdown = gio::File::for_path(&files[2].1).uri();
            let uri_mkdn = gio::File::for_path(&files[3].1).uri();
            let options = CliOptions::parse([
                "hortus-gtk",
                "--open",
                uri_mdown.as_str(),
                "--open",
                uri_mkdn.as_str(),
            ])
            .unwrap();
            let second = route_open_targets(
                app,
                &options.open_targets,
                Some(Arc::clone(&services)),
                &options,
            );
            assert!(second.errors.is_empty(), "{:?}", second.errors);
            assert_eq!(second.opened_windows.len(), 2);

            let windows = first
                .opened_windows
                .into_iter()
                .chain(second.opened_windows)
                .collect::<Vec<_>>();
            for (index, win) in windows.into_iter().enumerate() {
                let (file_name, path) = &files[index];
                assert!(win.inner.is_standalone());
                let key = wait_standalone_loaded(&win);
                assert_eq!(win.inner.window_title.title().as_str(), *file_name);
                with_tab(&win, &key, |tab| {
                    assert!(
                        tab.editing
                            && tab.file_kind == FileKind::Markdown
                            && tab.live_preview.is_enabled(),
                        "{file_name}"
                    );
                });
                let marker = format!("\nSaved alias {file_name}.\n");
                append_text_in_tab(&win, &key, &marker);
                pump_ms(60);
                let weak = win.downgrade();
                let gtk_win = win.inner.window.clone();
                drop(win);
                activate_win_action(&gtk_win, "close-tab");
                drop(gtk_win);
                assert!(pump_until(4000, || weak.strong_count() == 0));
                assert!(
                    std::fs::read_to_string(path).unwrap().contains(&marker),
                    "{file_name} edit not saved"
                );
            }
            assert_eq!(live_standalone_watch_threads(), 0);
        });
        log_guard.assert_zero_warnings(name);
    });
}

#[test]
fn core03_02_folder_routes_markdown_aliases_to_tree_and_tabs() {
    let name = "core03_02_folder_routes_markdown_aliases_to_tree_and_tabs";
    run_on_gtk_test_thread(name, move || {
        let log_guard = GtkLogGuard::install();
        run_isolated_app("org.hortus.test.Core03Folder", |app| {
            let tmp = tempfile::tempdir().unwrap();
            let services = make_test_services(&tmp);
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(vault.join("notes")).unwrap();
            let aliases = [
                ("notes/legacy.mkd", "# Legacy\n\nBody.\n"),
                ("notes/outline.mdown", "# Outline\n\nBody.\n"),
                ("notes/field.mkdn", "# Field\n\nBody.\n"),
                ("notes/UPPER.MKDN", "# Upper\n\nBody.\n"),
            ];
            for (rel, text) in aliases {
                std::fs::write(vault.join(rel), text).unwrap();
            }
            let folder_win = HortusWindow::new_with_services(
                app,
                CliOptions {
                    vault: Some(vault.clone()),
                    ..Default::default()
                },
                Some(Arc::clone(&services)),
            );
            folder_win.present();
            assert!(pump_until(5000, || {
                folder_win.inner.state.borrow().scan_complete
            }));
            let tree_paths = folder_win.inner.panels().vault_tree.test_entry_paths();
            for (rel, _) in aliases {
                assert!(
                    tree_paths.iter().any(|path| path == rel),
                    "missing {rel} in file tree"
                );
            }
            let report = route_targets(
                app,
                &services,
                &[
                    vault.join("notes/legacy.mkd"),
                    vault.join("notes/UPPER.MKDN"),
                ],
            );
            assert!(report.opened_windows.is_empty());
            assert!(matches!(
                report.outcomes.as_slice(),
                [
                    RouteOutcome::RoutedToFolder(_),
                    RouteOutcome::RoutedToFolder(_)
                ]
            ));
            assert!(pump_until(4000, || {
                let state = folder_win.inner.state.borrow();
                ["notes/legacy.mkd", "notes/UPPER.MKDN"].iter().all(|rel| {
                    state
                        .tabs
                        .get(*rel)
                        .is_some_and(|tab| tab.source_loaded && tab.reading_loaded)
                })
            }));
            assert_eq!(
                folder_win.inner.active_tab_path().as_deref(),
                Some("notes/UPPER.MKDN")
            );
            close_and_assert_zero_leak(folder_win);
            assert_eq!(live_standalone_watch_threads(), 0);
        });
        log_guard.assert_zero_warnings(name);
    });
}

#[test]
fn l24_01_desktop_entry_exec_and_mime_types() {
    let desktop_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("data/io.github.groundgrounder.Hortus.desktop");
    let raw = std::fs::read_to_string(&desktop_path).expect("read .desktop file");
    let (mut in_group, mut exec_val, mut mime_val, mut wm_class, mut entry_type) =
        (false, None, None, None, None);
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed == "[Desktop Entry]" {
            in_group = true;
            continue;
        }
        assert!(in_group, "line {} outside [Desktop Entry]", idx + 1);
        let (k, v) = trimmed
            .split_once('=')
            .unwrap_or_else(|| panic!("invalid desktop line {}: {line}", idx + 1));
        assert!(!k.is_empty() && !v.is_empty());
        match k {
            "Exec" => exec_val = Some(v),
            "MimeType" => mime_val = Some(v),
            "StartupWMClass" => wm_class = Some(v),
            "Type" => entry_type = Some(v),
            _ => {}
        }
    }
    assert_eq!(entry_type, Some("Application"));
    assert_eq!(exec_val, Some("hortus-gtk %F"));
    assert_eq!(wm_class, Some("io.github.groundgrounder.Hortus"));
    let mime = mime_val.expect("MimeType= required");
    assert!(mime.ends_with(';'));
    let mimes: Vec<&str> = mime.split(';').filter(|s| !s.is_empty()).collect();
    for expected in [
        "text/markdown",
        "text/x-markdown",
        "text/plain",
        "application/yaml",
        "text/yaml",
        "application/x-yaml",
        "application/toml",
        "text/x-toml",
        "application/json",
        "text/csv",
        "text/tab-separated-values",
    ] {
        assert!(mimes.contains(&expected), "missing MimeType {expected}");
    }
}

#[test]
fn l24_02_unified_router_folder_hit_hidden_outside_dedup_and_multi_window() {
    run_on_gtk_test_thread(
        "l24_02_unified_router_folder_hit_hidden_outside_dedup_and_multi_window",
        || {
            let log_guard = GtkLogGuard::install();
            run_isolated_app("org.hortus.test.L24Router", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let services = make_test_services(&tmp);
                let vault_a = tmp.path().join("vault_a");
                std::fs::create_dir_all(vault_a.join("sub")).unwrap();
                std::fs::create_dir_all(vault_a.join(".obsidian")).unwrap();
                std::fs::write(vault_a.join("sub/note.md"), "# In Vault\n\nBody.\n").unwrap();
                std::fs::write(vault_a.join(".hidden.md"), "# Hidden MD\n").unwrap();
                std::fs::write(vault_a.join(".obsidian/app.json"), "{\"tabSize\": 2}\n").unwrap();

                let other = tmp.path().join("other");
                std::fs::create_dir_all(&other).unwrap();
                let (doc_md, multi_a, multi_b, unsupported) = (
                    other.join("doc.md"),
                    other.join("a.md"),
                    other.join("b.toml"),
                    other.join("archive.bin"),
                );
                std::fs::write(&doc_md, "# Outside Doc\n").unwrap();
                std::fs::write(&multi_a, "# Multi A\n").unwrap();
                std::fs::write(&multi_b, "name = \"b\"\n").unwrap();
                std::fs::write(&unsupported, "binary").unwrap();
                #[cfg(unix)]
                let doc_link = {
                    let link = other.join("doc-link.md");
                    std::os::unix::fs::symlink(&doc_md, &link).unwrap();
                    link
                };

                let folder_win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(vault_a.clone()),
                        ..Default::default()
                    },
                    Some(Arc::clone(&services)),
                );
                folder_win.present();
                assert!(pump_until(5000, || {
                    folder_win.inner.state.borrow().scan_complete
                }));

                // 1. 库内可见文件命中已开文件夹窗口并打开标签
                let r1 = route_targets(app, &services, &[vault_a.join("sub/note.md")]);
                assert!(matches!(
                    r1.outcomes.as_slice(),
                    [RouteOutcome::RoutedToFolder(_)]
                ));
                assert!(r1.opened_windows.is_empty());
                assert!(pump_until(4000, || {
                    folder_win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .get("sub/note.md")
                        .is_some_and(|t| t.source_loaded && t.reading_loaded)
                }));
                assert_eq!(
                    folder_win.inner.active_tab_path().as_deref(),
                    Some("sub/note.md")
                );

                // 2. 隐藏文件与隐藏目录文件进入独立轻量窗
                let r2 = route_targets(
                    app,
                    &services,
                    &[
                        vault_a.join(".hidden.md"),
                        vault_a.join(".obsidian/app.json"),
                    ],
                );
                assert_eq!(r2.opened_windows.len(), 2);
                assert!(r2.opened_windows.iter().all(|w| w.inner.is_standalone()));
                assert!(
                    !folder_win
                        .inner
                        .state
                        .borrow()
                        .tabs
                        .contains_key(".hidden.md")
                );

                // 3. 库外文件独立轻量窗；重复路由与符号链接同规范目标去重激活
                let r3 = route_targets(app, &services, std::slice::from_ref(&doc_md));
                assert_eq!(r3.opened_windows.len(), 1);
                let mut dup_targets: Vec<PathBuf> = vec![doc_md.clone()];
                #[cfg(unix)]
                dup_targets.push(doc_link);
                let r3_dup = route_targets(app, &services, &dup_targets);
                assert!(r3_dup.opened_windows.is_empty());
                assert!(
                    r3_dup
                        .outcomes
                        .iter()
                        .all(|o| matches!(o, RouteOutcome::ActivatedStandalone(_)))
                );

                // 4. 一次路由 2 个库外散落文件 -> 2 个独立轻量窗；不支持/缺失文件明确拒绝
                let r4 = route_targets(app, &services, &[multi_a, multi_b]);
                assert_eq!(r4.opened_windows.len(), 2);
                let r5 = route_targets(app, &services, &[unsupported, other.join("missing.md")]);
                assert!(r5.opened_windows.is_empty() && r5.errors.len() == 2);

                for w in r2
                    .opened_windows
                    .into_iter()
                    .chain(r3.opened_windows)
                    .chain(r4.opened_windows)
                {
                    close_and_assert_zero_leak(w);
                }
                close_and_assert_zero_leak(folder_win);
                assert_eq!(live_standalone_watch_threads(), 0);
            });
            log_guard.assert_zero_warnings(
                "l24_02_unified_router_folder_hit_hidden_outside_dedup_and_multi_window",
            );
        },
    );
}

#[test]
fn fix_f45_open_with_new_instance_routes_valid_notes_and_reports_missing_file() {
    let name = "fix_f45_open_with_new_instance_routes_valid_notes_and_reports_missing_file";
    run_on_gtk_test_thread(name, move || {
        let log_guard = GtkLogGuard::install();
        run_isolated_app("org.hortus.test.FixF45Open", |app| {
            let tmp = tempfile::tempdir().unwrap();
            let services = make_test_services(&tmp);
            let first = tmp.path().join("笔记 with space.md");
            let second = tmp.path().join("-dash.md");
            let missing = tmp.path().join("missing.md");
            std::fs::write(&first, "# First note\n").unwrap();
            std::fs::write(&second, "# Second note\n").unwrap();
            let first_uri = gio::File::for_path(&first).uri();
            let options = CliOptions::parse([
                "hortus-gtk",
                "--new-instance",
                "--open",
                first_uri.as_str(),
                "--open",
                missing.to_str().unwrap(),
                "--",
                second.to_str().unwrap(),
            ])
            .unwrap();
            assert!(options.wants_non_unique());

            let report = route_open_targets(app, &options.open_targets, Some(services), &options);
            assert_eq!(report.errors.len(), 1);
            assert!(matches!(
                report.outcomes.as_slice(),
                [RouteOutcome::OpenedStandalone(a), RouteOutcome::Failed { target, .. },
                    RouteOutcome::OpenedStandalone(b)]
                    if a == &first && target == &missing && b == &second
            ));
            crate::window::open_router::present_routing_errors(app, &report, true);
            assert_eq!(report.opened_windows.len(), 2);
            for window in report.opened_windows {
                let key = wait_standalone_loaded(&window);
                assert!(window.inner.is_standalone());
                assert!(with_tab(&window, &key, |tab| tab.editing));
                close_and_assert_zero_leak(window);
            }
            assert_eq!(live_standalone_watch_threads(), 0);
        });
        log_guard.assert_zero_warnings(name);
    });
}

#[test]
fn l24_03_default_edit_mode_rendering_hidden_symlink_readonly_and_chrome() {
    run_on_gtk_test_thread(
        "l24_03_default_edit_mode_rendering_hidden_symlink_readonly_and_chrome",
        || {
            let log_guard = GtkLogGuard::install();
            run_isolated_app("org.hortus.test.L24EditChrome", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let services = make_test_services(&tmp);
                let docs = tmp.path().join("docs");
                std::fs::create_dir_all(docs.join("assets")).unwrap();
                std::fs::write(docs.join("assets/pixel.png"), TINY_PNG).unwrap();
                let md_path = docs.join("guide.md");
                std::fs::write(
                    &md_path,
                    concat!(
                        "# Standalone Guide\n\nParagraph with **bold** and $E = mc^2$.\n\n",
                        "![Pixel](assets/pixel.png)\n\n## Diagram Section\n\n",
                        "```mermaid\nflowchart LR\n  A[Edit] --> B[Preview]\n```\n",
                    ),
                )
                .unwrap();
                let mmd_path = docs.join("arch.mmd");
                std::fs::write(&mmd_path, "flowchart LR\n  Start --> Done\n").unwrap();
                let hidden_dir = tmp.path().join(".config/hortus");
                std::fs::create_dir_all(&hidden_dir).unwrap();
                let toml_path = hidden_dir.join("config.toml");
                std::fs::write(
                    &toml_path,
                    "# Hortus config\n[editor]\nfont_size = 15\ndefault_view = \"editing\"\n",
                )
                .unwrap();
                let dot_json = docs.join(".prettierrc.json");
                std::fs::write(&dot_json, "{\"singleQuote\": true, \"tabWidth\": 2}\n").unwrap();
                let raw_target = docs.join("raw_note_no_ext");
                std::fs::write(&raw_target, "# Symlink Target\n\nPlain body.\n").unwrap();
                #[cfg(unix)]
                let alias_md = {
                    let p = docs.join("alias.md");
                    std::os::unix::fs::symlink(&raw_target, &p).unwrap();
                    p
                };
                let ro_path = docs.join("readonly.md");
                std::fs::write(&ro_path, "# Locked Document\n\nCannot edit.\n").unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&ro_path, std::fs::Permissions::from_mode(0o444))
                        .unwrap();
                }

                // 1. 普通 Markdown：920x760、无标签栏/左侧栏/底栏、默认编辑态、Live Preview、大纲抽屉、Ctrl+E/Ctrl+/、本地图片零索引
                let (md_win, md_key) = open_single_standalone(app, &services, &md_path);
                assert_eq!(
                    md_win.inner.window.default_width(),
                    STANDALONE_DEFAULT_WIDTH
                );
                assert_eq!(
                    md_win.inner.window.default_height(),
                    STANDALONE_DEFAULT_HEIGHT
                );
                assert!(!md_win.inner.center_splits.focused().tabs.is_visible());
                assert!(!md_win.inner.left_split.shows_sidebar());
                assert!(
                    md_win
                        .inner
                        .window
                        .lookup_action("toggle-bottom-panel")
                        .is_none()
                );
                assert!(!md_win.inner.right_split.shows_sidebar());
                assert!(
                    md_win
                        .inner
                        .standalone_chrome
                        .open_folder_btn
                        .as_ref()
                        .is_some_and(|w| w.is_visible())
                );
                assert!(outline_toggle_visible(&md_win));
                assert_eq!(md_win.inner.window_title.title().as_str(), "guide.md");
                assert_eq!(
                    md_win.inner.window_title.subtitle().as_str(),
                    format_friendly_parent_dir(&docs)
                );

                for disabled in [
                    "open-vault",
                    "quick-open",
                    "focus-search",
                    "new-note",
                    "new-folder",
                    "rename-active",
                    "toggle-left-sidebar",
                    "toggle-tab-overview",
                    "close-all-tabs",
                    "open-agent-panel",
                    "send-path-to-terminal",
                    "send-selection-to-terminal",
                ] {
                    let act = md_win
                        .inner
                        .window
                        .lookup_action(disabled)
                        .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
                        .unwrap_or_else(|| panic!("missing action {disabled}"));
                    assert!(!act.is_enabled(), "action {disabled} must be disabled");
                }
                assert!(
                    md_win.inner.window.lookup_action("launch-agent").is_none(),
                    "legacy launch-agent action must be removed"
                );
                {
                    let st = md_win.inner.state.borrow();
                    let tab = st.tabs.get(&md_key).unwrap();
                    assert!(
                        tab.editing
                            && tab.live_preview.is_enabled()
                            && tab.file_kind == FileKind::Markdown
                    );
                    assert_eq!(tab.headings.len(), 2);
                    let session = tab.session.as_ref().unwrap();
                    assert!(session.is_standalone() && session.attachment_metrics().builds == 0);
                }

                activate_win_action(&md_win.inner.window, "toggle-right-sidebar");
                pump_ms(80);
                assert!(
                    md_win.inner.right_split.shows_sidebar()
                        && md_win.inner.state.borrow().outline_items.len() == 2
                );
                activate_win_action(&md_win.inner.window, "toggle-right-sidebar");
                pump_ms(60);
                assert!(!md_win.inner.right_split.shows_sidebar());

                md_win.inner.switch_edit_mode();
                pump_ms(100);
                assert!(!with_tab(&md_win, &md_key, |t| t.editing));
                md_win.inner.switch_edit_mode();
                pump_ms(100);
                assert!(with_tab(&md_win, &md_key, |t| t.editing));
                md_win.inner.toggle_source_mode();
                pump_ms(80);
                assert!(with_tab(&md_win, &md_key, |t| t.source_mode));
                md_win.inner.toggle_source_mode();
                pump_ms(80);
                assert!(!with_tab(&md_win, &md_key, |t| t.source_mode));

                // Ctrl+W (win.close-tab) 走统一未保存关闭闸门自动落盘并关闭
                append_text_in_tab(&md_win, &md_key, "\nAppended before Ctrl+W.\n");
                pump_ms(60);
                let weak_md = md_win.downgrade();
                let win_ref = md_win.inner.window.clone();
                drop(md_win);
                activate_win_action(&win_ref, "close-tab");
                drop(win_ref);
                assert!(pump_until(4000, || weak_md.strong_count() == 0));
                assert!(
                    std::fs::read_to_string(&md_path)
                        .unwrap()
                        .contains("Appended before Ctrl+W.")
                );

                // 2. .mmd 默认编辑态 + 无大纲按钮 + 专注模式可用
                let (mmd_win, mmd_key) = open_single_standalone(app, &services, &mmd_path);
                assert!(with_tab(&mmd_win, &mmd_key, |t| {
                    t.editing && t.file_kind == FileKind::Mermaid
                }));
                assert!(!outline_toggle_visible(&mmd_win));
                mmd_win.inner.open_focus_mode(&mmd_key, 1);
                pump_ms(80);
                assert!(mmd_win.inner.focus.is_open());
                mmd_win.inner.focus.close();
                close_and_assert_zero_leak(mmd_win);

                // 3. 隐藏目录 config.toml 与点开头 .prettierrc.json：默认编辑态 + 等宽 + syn_* 词法高亮
                for (cfg_path, expected_lang) in [(&toml_path, "toml"), (&dot_json, "json")] {
                    let (win, key) = open_single_standalone(app, &services, cfg_path);
                    with_tab(&win, &key, |tab| {
                        assert!(tab.editing && tab.file_kind == FileKind::PlainText);
                        assert_eq!(tab.syntax_language, Some(expected_lang));
                        assert!(tab.edit_view.has_css_class("hortus-plain-text-view"));
                        let table = tab.edit_buffer.tag_table();
                        let has_syn = (0..tab.edit_buffer.char_count()).any(|off| {
                            let it = tab.edit_buffer.iter_at_offset(off);
                            PLAIN_TEXT_SYNTAX_TAG_NAMES
                                .iter()
                                .filter_map(|n| table.lookup(n))
                                .any(|tag| it.has_tag(&tag))
                        });
                        assert!(has_syn, "standalone {expected_lang} must apply syn_* tags");
                    });
                    assert!(!outline_toggle_visible(&win));
                    close_and_assert_zero_leak(win);
                }

                // 4. 符号链接 alias.md -> 无后缀目标 raw_note_no_ext
                #[cfg(unix)]
                {
                    let (sym_win, sym_key) = open_single_standalone(app, &services, &alias_md);
                    assert_eq!(sym_win.inner.window_title.title().as_str(), "alias.md");
                    assert!(with_tab(&sym_win, &sym_key, |t| {
                        t.editing
                            && t.file_kind == FileKind::Markdown
                            && t.live_preview.is_enabled()
                    }));
                    close_and_assert_zero_leak(sym_win);
                }

                // 5. 只读文件正常打开并锁定编辑，展示只读提示条不拒开
                let (ro_win, ro_key) = open_single_standalone(app, &services, &ro_path);
                with_tab(&ro_win, &ro_key, |tab| {
                    assert!(
                        tab.editing
                            && !tab.edit_view.is_editable()
                            && tab.edit_state.borrow().read_only_reason.is_some()
                            && tab.notice.is_visible()
                    );
                });
                close_and_assert_zero_leak(ro_win);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ =
                        std::fs::set_permissions(&ro_path, std::fs::Permissions::from_mode(0o644));
                }
                assert_eq!(live_standalone_watch_threads(), 0);
            });
            log_guard.assert_zero_warnings(
                "l24_03_default_edit_mode_rendering_hidden_symlink_readonly_and_chrome",
            );
        },
    );
}

#[test]
fn l24_04_external_watcher_zero_leak_session_layout_purity_and_folder_promotion() {
    run_on_gtk_test_thread(
        "l24_04_external_watcher_zero_leak_session_layout_purity_and_folder_promotion",
        || {
            let log_guard = GtkLogGuard::install();
            run_isolated_app("org.hortus.test.L24WatchPurityPromote", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let (cfg_dir, cache_dir) = (tmp.path().join("cfg"), tmp.path().join("cache"));
                let services = make_test_services(&tmp);

                // 1. 通过真实文件夹窗口产出 session.toml 与 layout.toml 并快照原始字节
                let saved_vault = tmp.path().join("saved_vault");
                std::fs::create_dir_all(&saved_vault).unwrap();
                std::fs::write(saved_vault.join("Home.md"), "# Home\n").unwrap();
                let seed_win = HortusWindow::new_with_services(
                    app,
                    CliOptions {
                        vault: Some(saved_vault.clone()),
                        open_notes: vec!["Home.md".into()],
                        ..Default::default()
                    },
                    Some(Arc::clone(&services)),
                );
                seed_win.present();
                assert!(pump_until(5000, || {
                    let st = seed_win.inner.state.borrow();
                    st.scan_complete
                        && st
                            .tabs
                            .get("Home.md")
                            .is_some_and(|t| t.source_loaded && t.reading_loaded)
                }));
                seed_win.inner.persist_layout_now();
                seed_win.inner.persist_window_session();
                pump_ms(180);
                close_and_assert_zero_leak(seed_win);
                pump_ms(120);

                let (session_file, layout_file) =
                    (cache_dir.join("session.toml"), cfg_dir.join("layout.toml"));
                let session_before = std::fs::read(&session_file).expect("read session.toml");
                let session_json_before = services.core.session_json().unwrap();
                let layout_before = std::fs::read(&layout_file).expect("read layout.toml");
                assert!(session_json_before.contains("Home.md"));

                // 2. 非递归外改监听：忽略兄弟文件、2s 内自动刷新、脏态冲突横幅
                let work_dir = tmp.path().join("work");
                std::fs::create_dir_all(&work_dir).unwrap();
                let (note_path, sibling_path) =
                    (work_dir.join("notes.md"), work_dir.join("sibling.md"));
                std::fs::write(&note_path, "# Initial\n\nLine 1.\n").unwrap();
                std::fs::write(&sibling_path, "# Sibling\n").unwrap();

                let (win, key) = open_single_standalone(app, &services, &note_path);
                assert!(live_standalone_watch_threads() >= 1);
                assert!(win.inner.build_session_entry().is_none());

                std::fs::write(&sibling_path, "# Sibling Updated\n").unwrap();
                pump_ms(450);
                assert_eq!(with_tab(&win, &key, |t| t.edit_state.borrow().refreshes), 0);

                std::fs::write(&note_path, "# External Update\n\nFresh content.\n").unwrap();
                assert!(pump_until(2000, || {
                    with_tab(&win, &key, |t| {
                        t.edit_state.borrow().text.contains("Fresh content.")
                    })
                }));

                append_text_in_tab(&win, &key, "Local unsaved line.\n");
                pump_ms(80);
                std::fs::write(&note_path, "# Conflicting Disk\n\nOther edit.\n").unwrap();
                assert!(pump_until(2000, || {
                    with_tab(&win, &key, |t| {
                        t.edit_state.borrow().issue == Some(DocumentIssue::Conflict)
                            && t.notice.is_visible()
                    })
                }));

                // 3. 切态、开关大纲、调窗尺寸、关闭最后轻量窗 -> 零泄漏、零线程、逐字节零污染
                win.inner.switch_edit_mode();
                pump_ms(80);
                win.inner.switch_edit_mode();
                pump_ms(80);
                activate_win_action(&win.inner.window, "toggle-right-sidebar");
                pump_ms(60);
                win.inner.window.set_default_size(1024, 780);
                pump_ms(80);
                close_and_assert_zero_leak(win);
                assert_eq!(live_standalone_watch_threads(), 0);
                assert_eq!(std::fs::read(&session_file).unwrap(), session_before);
                assert_eq!(services.core.session_json().unwrap(), session_json_before);
                assert_eq!(std::fs::read(&layout_file).unwrap(), layout_before);

                // 4. 「打开所在文件夹」一键升格：保存未保存改动、打开文件夹选中文件、关闭轻量窗
                let promo_dir = tmp.path().join("promo");
                std::fs::create_dir_all(&promo_dir).unwrap();
                let (article, secret) =
                    (promo_dir.join("article.md"), promo_dir.join(".secret.toml"));
                std::fs::write(&article, "# Article\n").unwrap();
                std::fs::write(&secret, "secret = true\n").unwrap();

                let (promo_win, promo_key) = open_single_standalone(app, &services, &article);
                append_text_in_tab(&promo_win, &promo_key, "\nPromoted unsaved text.\n");
                pump_ms(60);
                let weak_promo = promo_win.downgrade();
                let promo_gtk = promo_win.inner.window.clone();
                drop(promo_win);
                activate_win_action(&promo_gtk, "open-containing-folder");
                drop(promo_gtk);
                assert!(pump_until(5000, || weak_promo.strong_count() == 0));
                assert!(
                    std::fs::read_to_string(&article)
                        .unwrap()
                        .contains("Promoted unsaved text.")
                );
                let promo_canon = std::fs::canonicalize(&promo_dir).unwrap();
                assert!(services.windows.activate_folder_window(&promo_canon, None));

                // 5. 脏态隐藏文件升格：常规保存并激活文件夹窗、克制提示、保留轻量窗且编辑器不锁死
                let (hidden_win, hidden_key) = open_single_standalone(app, &services, &secret);
                append_text_in_tab(&hidden_win, &hidden_key, "stage1 = \"unsaved\"\n");
                assert!(pump_until(2000, || {
                    with_tab(&hidden_win, &hidden_key, |t| t.edit_state.borrow().dirty)
                        && hidden_win.inner.window_title.title().contains('●')
                }));
                activate_win_action(&hidden_win.inner.window, "open-containing-folder");
                {
                    let st = hidden_win.inner.state.borrow();
                    assert!(!st.disposing && st.last_alert_dialog.upgrade().is_none());
                    assert_eq!(
                        st.last_toast.as_deref(),
                        Some(tr(Key::ToastOpenedFolderFileNotInTree))
                    );
                }
                assert!(with_tab(&hidden_win, &hidden_key, |t| {
                    !t.edit_state.borrow().close_inflight && t.edit_view.is_editable()
                }));
                assert!(pump_until(4000, || {
                    with_tab(&hidden_win, &hidden_key, |t| {
                        let e = t.edit_state.borrow();
                        !e.dirty
                            && !e.save_inflight
                            && !e.close_inflight
                            && t.edit_view.is_editable()
                            && e.disk_stamp.is_some()
                    }) && !hidden_win.inner.window_title.title().contains('●')
                        && std::fs::read_to_string(&secret)
                            .unwrap()
                            .contains("stage1 = \"unsaved\"")
                }));
                // 升格后继续追加第二段文本并经 Ctrl+W 正常落盘关闭
                append_text_in_tab(&hidden_win, &hidden_key, "stage2 = \"follow_up\"\n");
                pump_ms(60);
                assert!(with_tab(&hidden_win, &hidden_key, |t| {
                    t.edit_state.borrow().dirty
                }));
                let weak_hidden = hidden_win.downgrade();
                let hidden_gtk = hidden_win.inner.window.clone();
                drop(hidden_win);
                activate_win_action(&hidden_gtk, "close-tab");
                drop(hidden_gtk);
                assert!(pump_until(4000, || weak_hidden.strong_count() == 0));
                let secret_disk = std::fs::read_to_string(&secret).unwrap();
                assert!(
                    secret_disk.contains("stage1 = \"unsaved\"")
                        && secret_disk.contains("stage2 = \"follow_up\"")
                );

                // 6. 关闭闸门进入 finish_open_containing_folder 却未关闭时，纵深防御解锁并同步状态
                let gate_dir = tmp.path().join("promo_gate");
                std::fs::create_dir_all(&gate_dir).unwrap();
                let gate_doc = gate_dir.join("gate_fallback.md");
                std::fs::write(&gate_doc, "# Gate Fallback\n").unwrap();
                let (gate_win, gate_key) = open_single_standalone(app, &services, &gate_doc);
                append_text_in_tab(&gate_win, &gate_key, "\nSaved inside gate.\n");
                assert!(pump_until(2000, || {
                    with_tab(&gate_win, &gate_key, |t| t.edit_state.borrow().dirty)
                        && gate_win.inner.window_title.title().contains('●')
                }));
                activate_win_action(&gate_win.inner.window, "open-containing-folder");
                assert!(gate_win.inner.state.borrow().window_close_inflight);
                assert!(with_tab(&gate_win, &gate_key, |t| {
                    t.edit_state.borrow().close_inflight && !t.edit_view.is_editable()
                }));
                app.remove_window(&gate_win.inner.window);
                assert!(pump_until(4000, || {
                    !gate_win.inner.state.borrow().window_close_inflight
                }));
                {
                    let st = gate_win.inner.state.borrow();
                    assert!(!st.disposing);
                    assert_eq!(
                        st.last_toast.as_deref(),
                        Some(tr(Key::ToastCannotOpenNewWindow))
                    );
                }
                assert!(with_tab(&gate_win, &gate_key, |t| {
                    let e = t.edit_state.borrow();
                    !e.close_inflight
                        && t.edit_view.is_editable()
                        && !e.dirty
                        && e.disk_stamp.is_some()
                        && e.last_saved_stamp == e.disk_stamp
                }));
                assert!(!gate_win.inner.window_title.title().contains('●'));
                assert!(
                    std::fs::read_to_string(&gate_doc)
                        .unwrap()
                        .contains("Saved inside gate.")
                );
                append_text_in_tab(&gate_win, &gate_key, "After gate unlock.\n");
                pump_ms(60);
                assert!(with_tab(&gate_win, &gate_key, |t| {
                    t.edit_state.borrow().dirty
                }));
                close_and_assert_zero_leak(gate_win);
                for w in app.windows() {
                    w.close();
                }
                pump_ms(140);
                assert_eq!(live_standalone_watch_threads(), 0);
            });
            log_guard.assert_zero_warnings(
                "l24_04_external_watcher_zero_leak_session_layout_purity_and_folder_promotion",
            );
        },
    );
}
