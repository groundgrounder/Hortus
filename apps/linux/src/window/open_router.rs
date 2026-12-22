// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 命令行、`.desktop` 与菜单「打开文件…」统一打开路由器：
//! 目录命中/新建文件夹窗；文件优先命中已开文件夹可见树转标签，否则去重或弹单文件轻量窗。

use crate::core::CliOptions;
use crate::services::AppServices;
use crate::window::HortusWindow;
use gtk4::gio;
use gtk4::prelude::*;
use libadwaita as adw;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteOutcome {
    ActivatedFolder(PathBuf),
    OpenedFolder(PathBuf),
    RoutedToFolder(PathBuf),
    ActivatedStandalone(PathBuf),
    OpenedStandalone(PathBuf),
    Failed { target: PathBuf, message: String },
}

pub struct OpenRoutingReport {
    pub services: Option<Arc<AppServices>>,
    pub outcomes: Vec<RouteOutcome>,
    #[cfg(test)]
    pub opened_windows: Vec<HortusWindow>,
    pub errors: Vec<String>,
}

impl OpenRoutingReport {
    fn new(services: Option<Arc<AppServices>>) -> Self {
        Self {
            services,
            outcomes: Vec::new(),
            #[cfg(test)]
            opened_windows: Vec::new(),
            errors: Vec::new(),
        }
    }

    pub fn failed_init(targets: &[PathBuf], msg: String) -> Self {
        let mut report = Self::new(None);
        for target in targets {
            report.push_error(target.clone(), msg.clone());
        }
        report
    }

    pub(crate) fn push_error(&mut self, target: PathBuf, message: String) {
        self.errors.push(message.clone());
        self.outcomes.push(RouteOutcome::Failed { target, message });
    }
}

/// 将 `GApplication::open` 传入的一批 `GFile` 分流为本地路径与被拒绝的非本地 URI（如 `smb://`/`sftp://`/`http://`）。
pub fn classify_open_files(files: &[gio::File]) -> (Vec<PathBuf>, Vec<String>) {
    let mut targets = Vec::new();
    let mut rejected = Vec::new();
    for file in files {
        if let Some(path) = file.path() {
            targets.push(path);
            continue;
        }
        let uri = file.uri();
        if uri.starts_with("file://")
            && let Ok(path) = crate::core::cli::decode_file_uri(uri.as_str())
        {
            targets.push(path);
        } else if !uri.is_empty() {
            rejected.push(uri.to_string());
        }
    }
    (targets, rejected)
}

/// 将被拒绝的非本地 URI 合并进 `OpenRoutingReport.errors`，确保界面明确提示用户。
pub fn append_rejected_uris(report: &mut OpenRoutingReport, rejected_uris: &[String]) {
    for uri in rejected_uris {
        let msg = crate::i18n::fmt1(crate::i18n::Key::ErrNonLocalUri, uri);
        report.push_error(PathBuf::from(uri), msg);
    }
}

fn ensure_services(
    app: &adw::Application,
    preloaded: Option<Arc<AppServices>>,
    opts_template: &CliOptions,
) -> Result<Arc<AppServices>, String> {
    let services =
        match preloaded.or_else(|| crate::services::app_services::peek_shared_app_services(app)) {
            Some(svcs) => svcs,
            None => {
                let svcs = AppServices::init_blocking()?.0;
                crate::services::app_services::register_shared_app_services(app, Arc::clone(&svcs));
                svcs
            }
        };
    services.ensure_dark_listener();
    services.config.ensure_monitor_and_css();
    if let Some(scheme) = opts_template.color_scheme {
        crate::window::actions::apply_color_scheme(scheme);
    } else if app.windows().is_empty() {
        let saved = crate::services::ui_prefs::load_color_scheme_with_core(&services.core);
        crate::window::actions::apply_color_scheme(saved);
    }
    Ok(services)
}

pub(super) fn localize_standalone_error(raw: &str, display_path: &Path) -> String {
    let disp = display_path.display();
    match raw {
        "document.unsupported_file" => {
            crate::i18n::fmt1(crate::i18n::Key::ErrUnsupportedFile, disp)
        }
        "document.missing" => crate::i18n::fmt1(crate::i18n::Key::ErrFileMissing, disp),
        "document.not_file" => crate::i18n::fmt1(crate::i18n::Key::ErrNotFile, disp),
        _ => crate::i18n::fmt1(
            crate::i18n::Key::OpenNoteFailed,
            crate::i18n::localize_core_error(raw),
        ),
    }
}

/// 将一批外部目标（文件或目录）按 L24 统一规则路由至已有或新建窗口。
pub fn route_open_targets(
    app: &adw::Application,
    targets: &[PathBuf],
    preloaded_services: Option<Arc<AppServices>>,
    opts_template: &CliOptions,
) -> OpenRoutingReport {
    let services = match ensure_services(app, preloaded_services, opts_template) {
        Ok(svcs) => svcs,
        Err(err) => {
            let mut report = OpenRoutingReport::new(None);
            let msg = crate::i18n::fmt1(crate::i18n::Key::ToastInitFailed, err);
            for target in targets {
                report.push_error(target.clone(), msg.clone());
            }
            return report;
        }
    };

    let mut report = OpenRoutingReport::new(Some(Arc::clone(&services)));
    for raw_target in targets {
        let display_path = std::path::absolute(raw_target).unwrap_or_else(|_| raw_target.clone());
        if display_path.to_str().is_none() {
            let msg =
                crate::i18n::fmt1(crate::i18n::Key::ErrInvalidUtf8Path, display_path.display());
            report.push_error(display_path, msg);
            continue;
        }
        let meta = match std::fs::metadata(&display_path) {
            Ok(meta) => meta,
            Err(err) => {
                let msg = match err.kind() {
                    std::io::ErrorKind::NotFound => {
                        crate::i18n::fmt1(crate::i18n::Key::ErrFileMissing, display_path.display())
                    }
                    std::io::ErrorKind::PermissionDenied => crate::i18n::fmt1(
                        crate::i18n::Key::ErrPermissionDenied,
                        display_path.display(),
                    ),
                    _ => crate::i18n::fmt1(crate::i18n::Key::OpenNoteFailed, err),
                };
                report.push_error(display_path, msg);
                continue;
            }
        };

        if meta.is_dir() {
            let canonical_dir =
                std::fs::canonicalize(&display_path).unwrap_or_else(|_| display_path.clone());
            if canonical_dir.to_str().is_none() {
                let msg =
                    crate::i18n::fmt1(crate::i18n::Key::ErrInvalidUtf8Path, display_path.display());
                report.push_error(display_path, msg);
                continue;
            }
            if services
                .windows
                .activate_folder_window(&canonical_dir, None)
            {
                report
                    .outcomes
                    .push(RouteOutcome::ActivatedFolder(canonical_dir));
            } else {
                let mut win_opts = opts_template.clone();
                win_opts.vault = Some(display_path.clone());
                win_opts.open_notes.clear();
                win_opts.open_targets.clear();
                let win =
                    HortusWindow::new_with_services(app, win_opts, Some(Arc::clone(&services)));
                win.present();
                #[cfg(test)]
                report.opened_windows.push(win);
                report
                    .outcomes
                    .push(RouteOutcome::OpenedFolder(display_path));
            }
            continue;
        }

        if !meta.is_file() {
            let msg = crate::i18n::fmt1(crate::i18n::Key::ErrNotFile, display_path.display());
            report.push_error(display_path, msg);
            continue;
        }

        // 1. 优先命中已打开文件夹窗口的合法可见树（隐藏路径/库外路径不会命中）
        if services
            .windows
            .try_route_file_to_open_folder(&display_path)
        {
            report
                .outcomes
                .push(RouteOutcome::RoutedToFolder(display_path));
            continue;
        }

        // 2. 按单文件内核规则校验支持格式与大小上限
        let target = match hortus_vault::note::resolve_standalone_path(&display_path) {
            Ok(target) => target,
            Err(err) => {
                let msg = localize_standalone_error(&err.to_string(), &display_path);
                report.push_error(display_path, msg);
                continue;
            }
        };
        if target.canonical_path.to_str().is_none() || target.parent_dir.to_str().is_none() {
            let msg =
                crate::i18n::fmt1(crate::i18n::Key::ErrInvalidUtf8Path, display_path.display());
            report.push_error(display_path, msg);
            continue;
        }

        // 3. 校验可读权限（只读文件可读应正常进入只读锁定态，不可读文件拒绝并明确提示）
        if let Err(err) = std::fs::File::open(&target.canonical_path) {
            let msg = if err.kind() == std::io::ErrorKind::PermissionDenied {
                crate::i18n::fmt1(
                    crate::i18n::Key::ErrPermissionDenied,
                    display_path.display(),
                )
            } else {
                crate::i18n::fmt1(crate::i18n::Key::OpenNoteFailed, err)
            };
            report.push_error(display_path, msg);
            continue;
        }

        // 4. 同一规范文件/显示路径若已有轻量窗口，直接激活去重
        if services
            .windows
            .activate_standalone_window(&target.canonical_path, &target.display_path)
        {
            report
                .outcomes
                .push(RouteOutcome::ActivatedStandalone(target.canonical_path));
            continue;
        }

        // 5. 独立轻量编辑窗口（一文件一窗）
        let mut win_opts = opts_template.clone();
        win_opts.vault = None;
        win_opts.open_notes.clear();
        win_opts.open_targets.clear();
        let canonical = target.canonical_path.clone();
        let win = HortusWindow::new_standalone(app, target, win_opts, Some(Arc::clone(&services)));
        win.present();
        #[cfg(test)]
        report.opened_windows.push(win);
        report
            .outcomes
            .push(RouteOutcome::OpenedStandalone(canonical));
    }
    report
}

/// 路由出错时记录标准错误并给出克制界面提示；若零窗口存活则弹出轻提示窗避免静默无反馈。
pub fn present_routing_errors(
    app: &adw::Application,
    report: &OpenRoutingReport,
    allow_error_window: bool,
) {
    if report.errors.is_empty() {
        return;
    }
    for err in &report.errors {
        eprintln!("[hortus] {err}");
    }
    let summary = report.errors.join("\n");
    if let Some(ref svcs) = report.services
        && svcs.windows.show_toast_on_any_window(&summary)
    {
        return;
    }
    if !allow_error_window || !app.windows().is_empty() {
        return;
    }
    let close_btn = gtk4::Button::builder()
        .label(crate::i18n::tr(crate::i18n::Key::OpenFileErrorCloseBtn))
        .halign(gtk4::Align::Center)
        .build();
    close_btn.add_css_class("pill");
    let status = adw::StatusPage::builder()
        .icon_name("dialog-warning-symbolic")
        .title(crate::i18n::tr(crate::i18n::Key::OpenFileErrorHeading))
        .description(&summary)
        .child(&close_btn)
        .build();
    let header = adw::HeaderBar::new();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&status));
    let err_win = adw::ApplicationWindow::builder()
        .application(app)
        .title("Hortus")
        .default_width(460)
        .default_height(280)
        .content(&toolbar)
        .build();
    let weak_win = err_win.downgrade();
    close_btn.connect_clicked(move |_| {
        if let Some(w) = weak_win.upgrade() {
            w.close();
        }
    });
    err_win.present();
}
