// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

pub mod driver;
pub mod l0_smoke;
pub mod l1_reading;
pub mod l2_edit_knowledge;
pub mod l2_knowledge_files;
pub mod l3_terminal_agent;
pub mod layout_width;
pub mod matrix_fuzz;
pub mod scenes;

use crate::core::CliOptions;
use crate::window::shell::WindowInner;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

pub fn preflight_cli_isolation(opts: &CliOptions) -> Result<(), String> {
    l3_terminal_agent::preflight_cli_isolation(opts)
}

pub fn maybe_schedule_automation(win: &Rc<WindowInner>) {
    let ready = {
        let st = win.state.borrow();
        if st.automation_triggered || st.disposing {
            return;
        }
        if st.vault_ctx.is_some() && !st.scan_complete {
            return;
        }
        if !st.pending_open_notes.is_empty() {
            return;
        }
        if st.standalone.is_some() && st.tabs.is_empty() {
            return;
        }
        if win.options.edit_knowledge_scene.as_deref() == Some("site-linux-standalone")
            && st.standalone.is_none()
        {
            return;
        }
        if !st
            .tabs
            .values()
            .all(|t| t.source_loaded && t.reading_loaded)
        {
            return;
        }
        true
    };
    if !ready {
        return;
    }

    let opts = &win.options;
    if opts.smoke_json.is_none()
        && opts.reading_json.is_none()
        && opts.edit_knowledge_json.is_none()
        && opts.edit_knowledge_scene.is_none()
        && opts.wikilink_json.is_none()
        && opts.layout_width_json.is_none()
        && opts.live_resize_json.is_none()
        && opts.terminal_agent_json.is_none()
        && opts.matrix_audit_json.is_none()
        && opts.fuzz_json.is_none()
        && opts.screenshot.is_none()
        && opts.focus_diagram.is_none()
        && !opts.edit_mode
        && opts.scroll_fraction.is_none()
        && !opts.overview
    {
        if let Some(ms) = opts.quit_after_ms {
            let weak = Rc::downgrade(win);
            let src = glib::timeout_add_local_once(Duration::from_millis(ms), move || {
                if let Some(w) = weak.upgrade() {
                    w.automation_source_done();
                    w.close_now_clean();
                }
            });
            win.state.borrow_mut().automation_source = Some(src);
        }
        return;
    }

    win.state.borrow_mut().automation_triggered = true;

    if opts.edit_mode
        && let Some(active) = win.active_tab_path()
    {
        let is_editing = win
            .state
            .borrow()
            .tabs
            .get(&active)
            .is_some_and(|t| t.editing);
        if !is_editing {
            win.toggle_active_tab_edit_mode();
        }
    }

    if let Some(ord) = opts.focus_diagram
        && let Some(active) = win.active_tab_path()
    {
        win.open_focus_mode(&active, ord);
    }

    if opts.overview {
        let total = win.note_page_count();
        if total == 0 {
            win.sync_tab_actions_enabled();
            let weak_run = Rc::downgrade(win);
            let src = glib::timeout_add_local_once(Duration::from_millis(120), move || {
                if let Some(w2) = weak_run.upgrade() {
                    w2.automation_source_done();
                    run_automation(&w2);
                }
            });
            win.state.borrow_mut().automation_source = Some(src);
            return;
        }
        let weak = Rc::downgrade(win);
        let index = Rc::new(Cell::new(0i32));
        let ov_src = glib::timeout_add_local(Duration::from_millis(90), move || {
            let Some(w) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if w.state.borrow().disposing {
                return glib::ControlFlow::Break;
            }
            let current = index.get();
            let live_total = w.note_page_count();
            if current < live_total {
                let page = w.note_pages()[current as usize].clone();
                w.select_note_page(&page);
                page.child().queue_draw();
                index.set(current + 1);
                glib::ControlFlow::Continue
            } else {
                w.state.borrow_mut().overview_source = None;
                if live_total > 0 {
                    let first = w.note_pages()[0].clone();
                    w.select_note_page(&first);
                    w.set_tab_overview_open(true);
                } else {
                    w.sync_tab_actions_enabled();
                }
                let weak_run = Rc::downgrade(&w);
                let src = glib::timeout_add_local_once(Duration::from_millis(450), move || {
                    if let Some(w2) = weak_run.upgrade() {
                        w2.automation_source_done();
                        run_automation(&w2);
                    }
                });
                w.state.borrow_mut().automation_source = Some(src);
                glib::ControlFlow::Break
            }
        });
        win.state.borrow_mut().overview_source = Some(ov_src);
        return;
    }

    let weak = Rc::downgrade(win);
    let src = glib::timeout_add_local_once(Duration::from_millis(500), move || {
        let Some(w) = weak.upgrade() else { return };
        w.automation_source_done();
        if let Some(frac) = w.options.scroll_fraction
            && let Some(active) = w.active_tab_path()
        {
            if let Some(reading) = w
                .state
                .borrow()
                .tabs
                .get(&active)
                .and_then(|t| t.reading.clone())
            {
                reading.scroll_fraction(frac);
            }
            let weak2 = Rc::downgrade(&w);
            let src2 = glib::timeout_add_local_once(Duration::from_millis(120), move || {
                if let Some(w2) = weak2.upgrade() {
                    w2.automation_source_done();
                    run_automation(&w2);
                }
            });
            w.state.borrow_mut().automation_source = Some(src2);
        } else {
            run_automation(&w);
        }
    });
    win.state.borrow_mut().automation_source = Some(src);
}

pub fn run_automation(win: &Rc<WindowInner>) {
    if let Some(ref json_path) = win.options.matrix_audit_json {
        matrix_fuzz::execute_matrix_audit(win, json_path.clone());
        return;
    }
    if let Some(ref json_path) = win.options.fuzz_json {
        matrix_fuzz::execute_fuzz(
            win,
            json_path.clone(),
            win.options.fuzz_seed.unwrap_or(20_261_126),
            win.options.fuzz_steps.unwrap_or(200),
            win.options.fuzz_media.clone(),
        );
        return;
    }
    if let Some(ref json_path) = win.options.terminal_agent_json {
        l3_terminal_agent::execute_terminal_agent_checks(
            win,
            json_path.clone(),
            win.options.terminal_agent_media.clone(),
            win.options.terminal_agent_vault2.clone(),
        );
        return;
    }
    if let Some(ref json_path) = win.options.live_resize_json {
        layout_width::execute_live_resize_checks(win, json_path.clone());
        return;
    }
    if let Some(ref json_path) = win.options.layout_width_json {
        layout_width::execute_layout_width_checks(win, json_path.clone());
        return;
    }
    if let Some(ref json_path) = win.options.wikilink_json {
        layout_width::execute_wikilink_checks(win, json_path.clone());
        return;
    }
    if let Some(ref json_path) = win.options.edit_knowledge_json {
        l2_edit_knowledge::execute_edit_knowledge_checks(win, json_path.clone());
        return;
    }
    if let Some(scene) = win.options.edit_knowledge_scene.clone() {
        scenes::setup_l2_scene(win, &scene);
        let weak = Rc::downgrade(win);
        let started = std::time::Instant::now();
        let scene_for_wait = scene.clone();
        let src = glib::timeout_add_local(Duration::from_millis(80), move || {
            let Some(w) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let elapsed = started.elapsed().as_millis();
            let layout_settled = if elapsed < 1100 {
                false
            } else if matches!(
                scene_for_wait.as_str(),
                "readme-workspace" | "site-linux-split"
            ) {
                let visible_ids = w.visible_tab_ids();
                let panes_ready = w.center_splits.panes.borrow().len() >= 2
                    && visible_ids.len() >= 2
                    && w.state
                        .borrow()
                        .tabs
                        .values()
                        .filter(|tab| visible_ids.contains(&tab.tab_id))
                        .all(|tab| {
                            if tab.editing {
                                tab.source_loaded
                            } else {
                                tab.reading_loaded
                                    && tab.reading.as_ref().is_some_and(|surface| {
                                        surface.table_widgets().iter().all(|tw| tw.height() > 0)
                                            && surface
                                                .diagram_widgets()
                                                .iter()
                                                .all(|dw| dw.width() > 0 && dw.height() > 0)
                                    })
                            }
                        });
                let backlinks_ready = if scene_for_wait == "readme-workspace" {
                    let backlinks = w.panels().backlinks_panel.stats();
                    !w.panels().backlinks_panel.is_loading()
                        && backlinks.path == w.active_tab_path()
                        && backlinks.rows > 0
                } else {
                    true
                };
                panes_ready && backlinks_ready && elapsed >= 1400
            } else if scene_for_wait == "site-linux-sidebar" {
                let reading_ready = w.active_tab_path().is_some_and(|active| {
                    w.state.borrow().tabs.get(&active).is_some_and(|tab| {
                        tab.reading_loaded
                            && tab.reading.as_ref().is_some_and(|surface| {
                                surface.table_widgets().iter().all(|tw| tw.height() > 0)
                                    && surface
                                        .diagram_widgets()
                                        .iter()
                                        .all(|dw| dw.width() > 0 && dw.height() > 0)
                            })
                    })
                });
                let backlinks = w.panels().backlinks_panel.stats();
                let backlinks_ready = !w.panels().backlinks_panel.is_loading()
                    && backlinks.path == w.active_tab_path()
                    && backlinks.rows > 0;
                reading_ready && backlinks_ready && elapsed >= 1400
            } else if scene_for_wait == "site-linux-standalone" {
                let active_ready = w.active_tab_path().is_some_and(|active| {
                    w.state
                        .borrow()
                        .tabs
                        .get(&active)
                        .is_some_and(|tab| tab.editing && tab.source_loaded)
                });
                active_ready && elapsed >= 1800
            } else if let Some(active) = w.active_tab_path() {
                w.state.borrow().tabs.get(&active).is_some_and(|tab| {
                    if tab.editing {
                        tab.source_loaded
                    } else {
                        tab.reading_loaded
                            && tab.reading.as_ref().is_some_and(|surface| {
                                surface.table_widgets().iter().all(|tw| tw.height() > 0)
                                    && surface.diagram_widgets().iter().all(|dw| dw.height() > 0)
                            })
                    }
                })
            } else {
                true
            };
            let max_wait = if matches!(
                scene_for_wait.as_str(),
                "readme-workspace"
                    | "site-linux-standard"
                    | "site-linux-split"
                    | "site-linux-sidebar"
                    | "site-linux-standalone"
            ) {
                6000
            } else {
                3500
            };
            if !layout_settled && elapsed < max_wait {
                return glib::ControlFlow::Continue;
            }
            w.automation_source_done();
            let weak_cap = Rc::downgrade(&w);
            let src_cap = glib::timeout_add_local_once(Duration::from_millis(160), move || {
                let Some(w2) = weak_cap.upgrade() else { return };
                w2.automation_source_done();
                if let Some(ref screenshot_path) = w2.options.screenshot
                    && let Err(err) = scenes::capture_scene_pngs(&w2, screenshot_path)
                {
                    eprintln!("screenshot failed: {err}");
                }
                if w2.options.edit_knowledge_scene.as_deref() == Some("site-linux-standalone")
                    && let Some(app) = w2.window.application()
                {
                    let own: gtk4::Window = w2.window.clone().upcast();
                    for other in app.windows() {
                        if other != own {
                            other.destroy();
                        }
                    }
                }
                w2.close_now_clean();
            });
            w.state.borrow_mut().automation_source = Some(src_cap);
            glib::ControlFlow::Break
        });
        win.state.borrow_mut().automation_source = Some(src);
        return;
    }
    if let Some(ref screenshot_path) = win.options.screenshot
        && let Err(err) = win.capture_window_png(screenshot_path)
    {
        eprintln!("screenshot failed: {err}");
    }
    if let Some(ref reading_path) = win.options.reading_json {
        l1_reading::execute_reading_checks(win, reading_path.clone());
        return;
    }
    if let Some(ref smoke_path) = win.options.smoke_json {
        l0_smoke::execute_smoke_checks(win, smoke_path.clone());
        return;
    }
    if win.options.screenshot.is_some() || win.options.quit_after_ms.is_some() {
        let delay = win.options.quit_after_ms.unwrap_or(80);
        let weak = Rc::downgrade(win);
        let src = glib::timeout_add_local_once(Duration::from_millis(delay), move || {
            if let Some(w) = weak.upgrade() {
                w.automation_source_done();
                w.close_now_clean();
            }
        });
        win.state.borrow_mut().automation_source = Some(src);
    }
}

#[cfg(test)]
mod overview_tests {
    use crate::core::CliOptions;
    use crate::platform::style::run_on_gtk_test_thread;
    use crate::services::AppServices;
    use crate::window::HortusWindow;
    use gtk4::glib;
    use gtk4::prelude::*;
    use hortus_ffi::WorkspaceCore;
    use libadwaita as adw;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    async fn wait_until(timeout_ms: u64, mut pred: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            glib::timeout_future(Duration::from_millis(20)).await;
        }
        pred()
    }

    fn make_services(tmp: &tempfile::TempDir) -> Arc<AppServices> {
        let cfg = tmp.path().join("cfg");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .unwrap();
        AppServices::init_for_test(core)
    }

    #[test]
    fn f39_overview_flag_alone_opens_with_pages_and_respects_zero_page_guard() {
        run_on_gtk_test_thread(
            "f39_overview_flag_alone_opens_with_pages_and_respects_zero_page_guard",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("alpha.md"), "# Alpha\n").unwrap();
                let empty_vault = tmp.path().join("empty-vault");
                std::fs::create_dir_all(&empty_vault).unwrap();

                let services = make_services(&tmp);
                let app = adw::Application::builder()
                    .application_id("io.github.groundgrounder.Hortus.TestF39Overview")
                    .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
                    .build();

                let svcs = Arc::clone(&services);
                app.connect_activate(move |app| {
                    let app_clone = app.clone();
                    let svcs_run = Arc::clone(&svcs);
                    let vault_run = vault.clone();
                    let empty_run = empty_vault.clone();
                    let hold = app_clone.hold();
                    glib::MainContext::default().spawn_local(async move {
                        let _hold = hold;
                        // 1. 单独 --overview + 已打开笔记：必须触发并打开 tab overview
                        let win_with_tab = HortusWindow::new_with_services(
                            &app_clone,
                            CliOptions {
                                vault: Some(vault_run),
                                open_notes: vec!["alpha.md".into()],
                                overview: true,
                                ..Default::default()
                            },
                            Some(Arc::clone(&svcs_run)),
                        );
                        win_with_tab.present();
                        let opened = wait_until(4000, || {
                            win_with_tab.inner.state.borrow().automation_triggered
                                && win_with_tab.inner.note_page_count() == 1
                                && win_with_tab.inner.tab_overview.is_open()
                        })
                        .await;
                        assert!(
                            opened,
                            "standalone --overview must open tab overview when tabs exist"
                        );
                        win_with_tab.inner.close_now_clean();
                        let _ =
                            wait_until(1500, || win_with_tab.inner.state.borrow().disposing).await;

                        // 2. --overview 零页场景：遵守零页保护，不得打开空 tab overview
                        let win_empty = HortusWindow::new_with_services(
                            &app_clone,
                            CliOptions {
                                vault: Some(empty_run),
                                overview: true,
                                ..Default::default()
                            },
                            Some(Arc::clone(&svcs_run)),
                        );
                        win_empty.present();
                        let triggered = wait_until(4000, || {
                            win_empty.inner.state.borrow().scan_complete
                                && win_empty.inner.state.borrow().automation_triggered
                        })
                        .await;
                        assert!(
                            triggered,
                            "--overview must trigger automation in empty vault"
                        );
                        glib::timeout_future(Duration::from_millis(260)).await;
                        assert_eq!(win_empty.inner.note_page_count(), 0);
                        assert!(
                            !win_empty.inner.tab_overview.is_open(),
                            "--overview must not open empty tab overview when n_pages == 0"
                        );
                        win_empty.inner.close_now_clean();
                        let _ = wait_until(1500, || win_empty.inner.state.borrow().disposing).await;
                        app_clone.quit();
                    });
                });
                app.run_with_args(&Vec::<String>::new());
            },
        );
    }
}
