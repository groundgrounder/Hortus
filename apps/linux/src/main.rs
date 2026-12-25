// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

mod agent;
#[cfg(feature = "automation")]
mod automation;
mod core;
mod dock;
mod editor;
mod files;
mod i18n;
mod knowledge;
mod platform;
mod reading;
mod render;
mod services;
mod settings;
mod terminal;
#[cfg(test)]
mod test_support;
mod ui;
mod window;

use crate::core::{APP_ID, CliOptions};
use crate::services::AppServices;
use gtk4::gio;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

fn main() -> std::process::ExitCode {
    platform::fonts::mark_main_thread();
    let argv0 = std::env::args_os()
        .next()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "hortus-gtk".to_string());
    let options = match CliOptions::parse_os(std::env::args_os()) {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("{err}");
            eprintln!("{}", CliOptions::usage());
            return std::process::ExitCode::FAILURE;
        }
    };
    if options.show_help {
        println!("{}", CliOptions::usage());
        return std::process::ExitCode::SUCCESS;
    }
    #[cfg(feature = "automation")]
    if let Err(err) = automation::preflight_cli_isolation(&options) {
        eprintln!("hortus-gtk: {err}");
        return std::process::ExitCode::from(2);
    }
    #[cfg(any(test, feature = "automation"))]
    if options.has_automation_mode() {
        services::ui_prefs::mark_process_automation_mode();
    }

    let wants_non_unique = options.wants_non_unique();
    let initial_open_targets = options.open_targets.clone();
    let flags = if wants_non_unique {
        gio::ApplicationFlags::NON_UNIQUE
    } else {
        gio::ApplicationFlags::HANDLES_OPEN
    };

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(flags)
        .build();

    register_app_accelerators(&app);

    let options_cell: Rc<RefCell<Option<CliOptions>>> = Rc::new(RefCell::new(Some(options)));
    let shared_services: Rc<RefCell<Option<Arc<AppServices>>>> = Rc::new(RefCell::new(None));

    {
        let opts_act = Rc::clone(&options_cell);
        let svcs_act = Rc::clone(&shared_services);
        app.connect_activate(move |app| {
            platform::style::install_css();
            let options = opts_act.borrow_mut().take();
            if let Some(opts) = options {
                window::session::launch_initial_windows_with_shared(app, opts, &svcs_act);
            } else if let Some(win) = app.active_window() {
                win.present();
            }
        });
    }
    {
        let opts_open = Rc::clone(&options_cell);
        let svcs_open = Rc::clone(&shared_services);
        app.connect_open(move |app, files, _hint| {
            platform::style::install_css();
            let opts_template = opts_open.borrow_mut().take().unwrap_or_default();
            let (targets, rejected_uris) = window::open_router::classify_open_files(files);
            if targets.is_empty() && rejected_uris.is_empty() {
                if let Some(win) = app.active_window() {
                    win.present();
                }
                return;
            }
            let existing = svcs_open
                .borrow()
                .clone()
                .or_else(|| services::app_services::peek_shared_app_services(app));
            if let Some(svcs) = existing {
                let mut report = window::open_router::route_open_targets(
                    app,
                    &targets,
                    Some(Arc::clone(&svcs)),
                    &opts_template,
                );
                window::open_router::append_rejected_uris(&mut report, &rejected_uris);
                window::open_router::present_routing_errors(
                    app,
                    &report,
                    !opts_template.has_automation_mode(),
                );
                return;
            }
            let app_clone = app.clone();
            let svcs_done = Rc::clone(&svcs_open);
            services::app_services::request_shared_app_services(app, move |res| match res {
                Ok((svcs, font_warning)) => {
                    *svcs_done.borrow_mut() = Some(Arc::clone(&svcs));
                    let mut report = window::open_router::route_open_targets(
                        &app_clone,
                        &targets,
                        Some(Arc::clone(&svcs)),
                        &opts_template,
                    );
                    window::open_router::append_rejected_uris(&mut report, &rejected_uris);
                    if let Some(warn) = font_warning {
                        let _ = svcs.windows.show_toast_on_any_window(&crate::i18n::fmt1(
                            crate::i18n::Key::ToastKatexNotice,
                            warn,
                        ));
                    }
                    window::open_router::present_routing_errors(
                        &app_clone,
                        &report,
                        !opts_template.has_automation_mode(),
                    );
                }
                Err(err) => {
                    let mut report = window::open_router::OpenRoutingReport::failed_init(
                        &targets,
                        crate::i18n::fmt1(crate::i18n::Key::ToastInitFailed, err),
                    );
                    window::open_router::append_rejected_uris(&mut report, &rejected_uris);
                    window::open_router::present_routing_errors(
                        &app_clone,
                        &report,
                        !opts_template.has_automation_mode(),
                    );
                }
            });
        });
    }

    if wants_non_unique || initial_open_targets.is_empty() {
        app.run_with_args(&Vec::<String>::new());
    } else {
        let mut gtk_args = Vec::with_capacity(initial_open_targets.len() + 2);
        gtk_args.push(argv0);
        gtk_args.push("--".to_string());
        for target in initial_open_targets {
            gtk_args.push(core::cli::encode_local_file_uri(&target));
        }
        app.run_with_args(&gtk_args);
    }
    std::process::ExitCode::SUCCESS
}

pub(crate) fn register_app_accelerators(app: &adw::Application) {
    app.set_accels_for_action("win.open-vault", &["<Control>o"]);
    app.set_accels_for_action("win.close-tab", &["<Control>w"]);
    app.set_accels_for_action("win.save-note", &["<Control>s"]);
    app.set_accels_for_action("win.new-note", &["<Control>n"]);
    app.set_accels_for_action("win.find-in-note", &["<Control>f"]);
    app.set_accels_for_action("win.replace-in-note", &["<Control>h"]);
    app.set_accels_for_action("win.quick-open", &["<Control>p"]);
    app.set_accels_for_action("win.focus-search", &["<Control><Shift>f"]);
    app.set_accels_for_action("win.align-table", &["<Control><Shift>t"]);
    app.set_accels_for_action("win.toggle-task", &["<Control>Return"]);
    app.set_accels_for_action("win.toggle-edit-mode", &["<Control>e"]);
    app.set_accels_for_action("win.toggle-source-mode", &["<Control>slash"]);
    app.set_accels_for_action("win.focus-diagram", &["<Control><Shift>d"]);
    app.set_accels_for_action("win.toggle-left-sidebar", &["<Control><Shift>s"]);
    app.set_accels_for_action("win.toggle-right-sidebar", &["<Control><Shift>i"]);
    app.set_accels_for_action("win.toggle-format-toolbar", &["<Control><Alt>b"]);
    app.set_accels_for_action("win.toggle-tab-overview", &["<Control><Shift>o"]);
    app.set_accels_for_action("win.toggle-top-bar", &["<Control><Shift>h"]);
    app.set_accels_for_action("win.toggle-fullscreen", &["F11"]);
    app.set_accels_for_action("win.new-window", &["<Control><Shift>n"]);
    app.set_accels_for_action("win.open-settings", &["<Control>comma"]);
    app.set_accels_for_action("win.open-agent-panel", &["<Control><Shift>a"]);
    app.set_accels_for_action("win.send-path-to-terminal", &["<Control><Shift>l"]);
    app.set_accels_for_action("win.send-selection-to-terminal", &["<Control><Shift>k"]);
}
