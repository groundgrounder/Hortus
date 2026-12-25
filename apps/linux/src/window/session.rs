// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 多窗口协调、跨窗口同库/配置桥接与会话持久化恢复（不持久化动态终端 PTY）。

use crate::core::CliOptions;
use crate::services::{
    AppServices, ConfigSnapshot, VaultRenameEvent, WindowBridge, WindowSessionEntry,
};
use crate::window::HortusWindow;
use crate::window::commands::WindowCommand;
use crate::window::shell::WindowInner;
use crate::window::state::RestoredTabsOverride;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

static SESSION_PERSIST_LOCK: Mutex<()> = Mutex::new(());
static PENDING_SESSION_WRITES: AtomicUsize = AtomicUsize::new(0);

pub fn session_write_pending() -> bool {
    PENDING_SESSION_WRITES.load(Ordering::Acquire) > 0
}

struct SessionWriteGuard;

impl Drop for SessionWriteGuard {
    fn drop(&mut self) {
        PENDING_SESSION_WRITES.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SavedWindowEntry {
    pub id: String,
    pub path: String,
    #[serde(default)]
    pub tabs: Vec<String>,
    #[serde(default)]
    pub selected: Option<String>,
    #[serde(default)]
    pub views: HashMap<String, String>,
}

pub struct WindowInnerBridge {
    weak: Weak<WindowInner>,
}

impl WindowInnerBridge {
    pub fn new(weak: Weak<WindowInner>) -> Self {
        Self { weak }
    }
}

impl WindowBridge for WindowInnerBridge {
    fn on_dark_changed(&self) {
        if let Some(win) = self.weak.upgrade()
            && !win.state.borrow().disposing
        {
            win.refresh_all_reading_tabs();
        }
    }

    fn on_config_changed(&self, config: &ConfigSnapshot) {
        if let Some(win) = self.weak.upgrade()
            && !win.state.borrow().disposing
        {
            win.send_command(WindowCommand::ConfigChanged(Box::new(config.clone())));
        }
    }

    fn on_vault_written(&self, vault_root: &str, changed_paths: &[String]) {
        if let Some(win) = self.weak.upgrade()
            && !win.state.borrow().disposing
            && win.state.borrow().vault_root().as_deref() == Some(vault_root)
        {
            win.send_command(WindowCommand::ExternalVaultRefresh(changed_paths.to_vec()));
        }
    }

    fn on_vault_renamed(&self, vault_root: &str, renames: &[VaultRenameEvent]) {
        if let Some(win) = self.weak.upgrade()
            && !win.state.borrow().disposing
            && win.state.borrow().vault_root().as_deref() == Some(vault_root)
        {
            win.send_command(WindowCommand::ExternalVaultRename(renames.to_vec()));
        }
    }

    fn has_rename_target_conflict(
        &self,
        vault_root: &str,
        old_path: &str,
        new_path: &str,
        is_dir: bool,
    ) -> bool {
        self.weak.upgrade().is_some_and(|win| {
            let st = win.state.borrow();
            !st.disposing && st.vault_root().as_deref() == Some(vault_root) && {
                drop(st);
                win.has_rename_target_conflict(old_path, new_path, is_dir)
            }
        })
    }

    fn session_entry(&self) -> Option<WindowSessionEntry> {
        let win = self.weak.upgrade()?;
        if win.state.borrow().disposing {
            return None;
        }
        win.build_session_entry()
    }

    fn is_alive(&self) -> bool {
        self.weak
            .upgrade()
            .is_some_and(|w| !w.state.borrow().disposing)
    }

    fn folder_vault_root(&self) -> Option<String> {
        let win = self.weak.upgrade()?;
        let st = win.state.borrow();
        if st.disposing || st.standalone.is_some() {
            return None;
        }
        st.vault_root().or_else(|| st.pending_vault_root.clone())
    }

    fn standalone_paths(&self) -> Option<(String, String)> {
        let win = self.weak.upgrade()?;
        let st = win.state.borrow();
        if st.disposing {
            return None;
        }
        st.standalone
            .as_ref()
            .map(|ctx| (ctx.canonical_path_str(), ctx.display_path_str()))
    }

    fn present_window(&self) {
        if let Some(win) = self.weak.upgrade()
            && !win.state.borrow().disposing
        {
            win.window.present();
        }
    }

    fn open_vault_relative_note(&self, relpath: &str) -> bool {
        let Some(win) = self.weak.upgrade() else {
            return false;
        };
        let ready = {
            let mut st = win.state.borrow_mut();
            if st.disposing || st.standalone.is_some() {
                return false;
            }
            if st.vault_ctx.is_some() && st.scan_complete {
                let st_mut = &mut *st;
                if let Some(snap) = st_mut
                    .initial_tabs_override
                    .as_mut()
                    .or(st_mut.restoring_session_snapshot.as_mut())
                {
                    if !snap.tabs.iter().any(|t| t == relpath) {
                        snap.tabs.push(relpath.to_string());
                    }
                    snap.selected = Some(relpath.to_string());
                }
                true
            } else {
                let bound_root = st
                    .vault_root()
                    .or_else(|| st.pending_vault_root.clone())
                    .map(|r| {
                        let p = PathBuf::from(&r);
                        std::fs::canonicalize(&p).unwrap_or(p)
                    });
                if let Some(ref mut ov) = st.initial_tabs_override {
                    if !ov.tabs.iter().any(|t| t == relpath) {
                        ov.tabs.push(relpath.to_string());
                    }
                    ov.selected = Some(relpath.to_string());
                    if st.initial_tabs_override_root.is_none() {
                        st.initial_tabs_override_root = bound_root;
                    }
                } else {
                    if !st.pending_open_notes.iter().any(|p| p == relpath) {
                        st.pending_open_notes.push(relpath.to_string());
                    }
                    st.pending_open_notes_root = bound_root;
                }
                false
            }
        };
        if ready {
            win.open_note_at(relpath, None);
        }
        true
    }

    fn show_toast_message(&self, message: &str) {
        if let Some(win) = self.weak.upgrade()
            && !win.state.borrow().disposing
        {
            win.show_toast(message);
        }
    }

    fn is_suppressing_session_save(&self) -> bool {
        self.weak.upgrade().is_some_and(|win| {
            let st = win.state.borrow();
            !st.disposing && st.suppressing_session_save
        })
    }

    fn live_agent_session_ids(&self) -> Vec<String> {
        let Some(win) = self.weak.upgrade() else {
            return Vec::new();
        };
        if win.state.borrow().disposing {
            return Vec::new();
        }
        let Some(folder) = &win.folder else {
            return Vec::new();
        };
        folder.agent_panel.live_session_id().into_iter().collect()
    }
}

impl WindowInner {
    pub fn is_automation_mode(&self) -> bool {
        #[cfg(any(test, feature = "automation"))]
        {
            self.options.has_automation_mode()
                || self.state.borrow().automation_mode
                || crate::services::ui_prefs::is_process_automation_mode()
        }
        #[cfg(not(any(test, feature = "automation")))]
        {
            false
        }
    }

    pub fn build_session_entry(&self) -> Option<WindowSessionEntry> {
        if self.is_standalone() {
            return None;
        }
        let is_auto = self.is_automation_mode();
        let st = self.state.borrow();
        let vault_root = st.vault_root().or_else(|| st.pending_vault_root.clone())?;
        // F-06：恢复抑制期间（含已挂 vault_ctx 但尚未打开全部待恢复标签时），绝不采集空或半残 tab_view。
        if st.vault_ctx.is_none()
            || st.suppressing_session_save
            || st.initial_tabs_override.is_some()
            || !st.restoring_expected_tabs.is_empty()
        {
            let vault_canon =
                std::fs::canonicalize(&vault_root).unwrap_or_else(|_| PathBuf::from(&vault_root));
            let override_matches = st
                .initial_tabs_override_root
                .as_ref()
                .is_none_or(|bound| bound == &vault_canon);
            let pending_matches = st
                .pending_open_notes_root
                .as_ref()
                .is_none_or(|bound| bound == &vault_canon);
            let (tabs, selected, views) = if let Some(ov) = st
                .initial_tabs_override
                .as_ref()
                .filter(|_| override_matches)
                .or(st.restoring_session_snapshot.as_ref())
            {
                (ov.tabs.clone(), ov.selected.clone(), ov.views.clone())
            } else if pending_matches {
                (
                    st.pending_open_notes.clone(),
                    st.pending_open_notes.first().cloned(),
                    HashMap::new(),
                )
            } else {
                (Vec::new(), None, HashMap::new())
            };
            return Some(WindowSessionEntry {
                id: st.window_id.clone(),
                path: vault_root,
                tabs,
                selected,
                views,
                is_automation: is_auto,
            });
        }
        drop(st);
        let selected = self.active_tab_path();
        let st = self.state.borrow();
        let mut tabs = Vec::new();
        let mut views = HashMap::new();
        for page in self.note_pages() {
            if let Some((rel, tab)) = st.tabs.iter().find(|(_, t)| t.page == page) {
                tabs.push(rel.clone());
                views.insert(
                    rel.clone(),
                    if tab.editing {
                        "editing".to_string()
                    } else {
                        "reading".to_string()
                    },
                );
            }
        }
        Some(WindowSessionEntry {
            id: st.window_id.clone(),
            path: vault_root,
            tabs,
            selected,
            views,
            is_automation: is_auto,
        })
    }

    pub fn open_new_window(self: &Rc<Self>) {
        let _ = self.open_new_window_with_vault(None);
    }

    pub fn open_new_window_with_vault(
        self: &Rc<Self>,
        vault_override: Option<PathBuf>,
    ) -> Option<HortusWindow> {
        let Some(app) = self
            .window
            .application()
            .and_then(|a| a.downcast::<adw::Application>().ok())
        else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastCannotOpenNewWindow));
            return None;
        };
        let parent_automation = self.is_automation_mode();
        let (services, vault_root) = {
            let st = self.state.borrow();
            (
                st.services
                    .clone()
                    .or_else(|| crate::services::app_services::peek_shared_app_services(&app)),
                st.vault_root().or_else(|| st.pending_vault_root.clone()),
            )
        };
        let opts = CliOptions {
            vault: vault_override.or_else(|| vault_root.map(PathBuf::from)),
            ..Default::default()
        };
        let win = HortusWindow::new_with_services(&app, opts, services);
        #[cfg(any(test, feature = "automation"))]
        if parent_automation {
            win.inner.state.borrow_mut().automation_mode = true;
        }
        #[cfg(not(any(test, feature = "automation")))]
        let _ = parent_automation;
        win.present();
        self.persist_window_session();
        Some(win)
    }

    pub fn handle_external_vault_refresh(self: &Rc<Self>, paths: &[String]) {
        self.sync_paths_with_disk(paths, false);
        if let Some(folder) = &self.folder {
            folder.changes_panel.refresh();
        }
    }

    pub fn handle_external_vault_rename(self: &Rc<Self>, renames: &[VaultRenameEvent]) {
        self.migrate_renamed_tabs(renames);
        self.refresh_knowledge_after_write();
        if let Some(folder) = &self.folder {
            folder.changes_panel.refresh();
        }
    }

    /// 拖拽分栏把手期间对分栏与会话持久化做 280ms 防抖并下沉后台线程，避免逐帧阻塞 GTK 主线程。
    pub fn schedule_split_session_persist(self: &Rc<Self>) {
        if self.is_automation_mode() || self.is_standalone() {
            return;
        }
        {
            let st = self.state.borrow();
            if st.disposing || st.suppressing_session_save {
                return;
            }
        }
        if let Some(old) = self.split_session_persist_source.borrow_mut().take() {
            old.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(280), move || {
            let Some(win) = weak.upgrade() else {
                return;
            };
            win.split_session_persist_source.borrow_mut().take();
            let services = {
                let mut st = win.state.borrow_mut();
                if st.disposing || st.suppressing_session_save {
                    return;
                }
                if st.restoring_expected_tabs.is_empty() {
                    st.restoring_session_snapshot = None;
                }
                st.services.clone()
            };
            let Some(services) = services else {
                return;
            };
            if services.windows.any_window_suppressing_session_save() {
                return;
            }
            let automation = win.is_automation_mode();
            let splits_job = if win.center_splits.transferring_pages.borrow().is_empty() {
                let st = win.state.borrow();
                if st.vault_switch_lock_gen.is_some() {
                    None
                } else {
                    st.vault_root().map(|vault| {
                        drop(st);
                        (vault, win.capture_note_splits())
                    })
                }
            } else {
                None
            };
            let entries = services.windows.collect_session_entries();
            let core = Arc::clone(&services.core);
            PENDING_SESSION_WRITES.fetch_add(1, Ordering::AcqRel);
            gio::spawn_blocking(move || {
                let _guard = SessionWriteGuard;
                let _lock = SESSION_PERSIST_LOCK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some((vault, splits)) = splits_job
                    && let Err(err) = crate::services::ui_prefs::save_note_splits(
                        &core,
                        Path::new(&vault),
                        splits,
                        automation,
                    )
                {
                    eprintln!("hortus: saving note split layout: {err}");
                }
                write_session_entries_to_core(&core, &entries);
            });
        });
        *self.split_session_persist_source.borrow_mut() = Some(id);
    }

    pub fn persist_window_session(&self) {
        if self.is_automation_mode() || self.is_standalone() {
            return;
        }
        if let Some(old) = self.split_session_persist_source.borrow_mut().take() {
            old.remove();
        }
        let services = {
            let mut st = self.state.borrow_mut();
            if st.disposing || st.suppressing_session_save {
                return;
            }
            if st.restoring_expected_tabs.is_empty() {
                st.restoring_session_snapshot = None;
            }
            st.services.clone()
        };
        let Some(services) = services else {
            return;
        };
        if services.windows.any_window_suppressing_session_save() {
            return;
        }
        let _lock = SESSION_PERSIST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.persist_note_splits(&services);
        let entries = services.windows.collect_session_entries();
        write_session_entries_to_core(&services.core, &entries);
    }

    fn persist_note_splits(&self, services: &AppServices) {
        if !self.center_splits.transferring_pages.borrow().is_empty() {
            return;
        }
        let vault = {
            let st = self.state.borrow();
            if st.vault_switch_lock_gen.is_some() {
                return;
            }
            st.vault_root()
        };
        let Some(vault) = vault else { return };
        if let Err(err) = crate::services::ui_prefs::save_note_splits(
            &services.core,
            Path::new(&vault),
            self.capture_note_splits(),
            self.is_automation_mode(),
        ) {
            eprintln!("hortus: saving note split layout: {err}");
        }
    }

    pub fn persist_session_before_close(&self) {
        if let Some(old) = self.split_session_persist_source.borrow_mut().take() {
            old.remove();
        }
        if self.is_automation_mode() || self.is_standalone() {
            return;
        }
        let services = self.state.borrow().services.clone();
        let Some(services) = services else {
            return;
        };
        let _lock = SESSION_PERSIST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.persist_note_splits(&services);
        let all = services.windows.collect_session_entries();
        let my_entry = self.build_session_entry();
        let others: Vec<WindowSessionEntry> = if all.len() > 1 {
            all.into_iter()
                .filter(|e| my_entry.as_ref().is_none_or(|m| m.id != e.id))
                .collect()
        } else if let Some(entry) = my_entry {
            // 关闭最后一个窗口时保留它的会话快照，确保下次无参启动可恢复。
            vec![entry]
        } else {
            all
        };
        write_session_entries_to_core(&services.core, &others);
    }
}

pub fn write_session_entries_to_core(
    core: &Arc<hortus_ffi::WorkspaceCore>,
    entries: &[WindowSessionEntry],
) {
    // 磁盘 session.toml 语法损坏时 core.session_json() 返回 Err：此处直接跳过，
    // 绝不调用 save_window_session 覆写用户损坏原件。
    let Ok(existing_json) = core.session_json() else {
        return;
    };
    let Ok(mut root) = serde_json::from_str::<serde_json::Value>(&existing_json) else {
        return;
    };
    let existing_by_id: HashMap<String, serde_json::Value> = root
        .get("windows")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let id = item.get("id")?.as_str()?.to_string();
                    Some((id, item.clone()))
                })
                .collect()
        })
        .unwrap_or_default();
    let saved_windows: Vec<serde_json::Value> = entries
        .iter()
        .map(|entry| {
            let prev = existing_by_id.get(&entry.id);
            let frame = prev
                .and_then(|p| p.get("frame"))
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let visible = prev
                .and_then(|p| p.get("visible"))
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let layout = prev
                .and_then(|p| p.get("layout"))
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            serde_json::json!({
                "id": entry.id,
                "path": entry.path,
                "tabs": entry.tabs,
                "selected": entry.selected,
                "views": entry.views,
                "frame": frame,
                "visible": visible,
                "layout": layout,
            })
        })
        .collect();
    if let Some(first) = entries.first() {
        root["last_vault"] = serde_json::Value::String(first.path.clone());
    }
    root["windows"] = serde_json::Value::Array(saved_windows);
    if let Ok(serialized) = serde_json::to_string(&root) {
        let _ = core.save_window_session(serialized);
    }
}

#[cfg(feature = "automation")]
pub fn launch_initial_windows(app: &adw::Application, opts: CliOptions) {
    let shared = RefCell::new(None);
    launch_initial_windows_with_shared(app, opts, &shared);
}

fn launch_initial_windows_with_ready_services(
    app: &adw::Application,
    opts: CliOptions,
    services: Arc<AppServices>,
    font_warning: Option<String>,
) {
    services.ensure_dark_listener();
    services.config.ensure_monitor_and_css();

    if let Some(scheme) = opts.color_scheme {
        crate::window::actions::apply_color_scheme(scheme);
    } else if app.windows().is_empty() {
        crate::window::actions::apply_color_scheme(
            crate::services::ui_prefs::load_color_scheme_with_core(&services.core),
        );
    }

    if opts.vault.is_some() || opts.has_automation_mode() {
        let mut vault_opts = opts.clone();
        vault_opts.open_targets.clear();
        let win = HortusWindow::new_with_services(app, vault_opts, Some(Arc::clone(&services)));
        win.present();
        if let Some(warn) = font_warning {
            win.inner
                .show_toast(&crate::i18n::fmt1(crate::i18n::Key::ToastKatexNotice, warn));
        }
        if !opts.open_targets.is_empty() {
            let mut target_opts = opts.clone();
            target_opts.vault = None;
            target_opts.open_notes.clear();
            let report = crate::window::open_router::route_open_targets(
                app,
                &opts.open_targets,
                Some(Arc::clone(&services)),
                &target_opts,
            );
            crate::window::open_router::present_routing_errors(
                app,
                &report,
                !opts.has_automation_mode(),
            );
        }
        return;
    }

    if !opts.open_targets.is_empty() {
        let report = crate::window::open_router::route_open_targets(
            app,
            &opts.open_targets,
            Some(Arc::clone(&services)),
            &opts,
        );
        if let Some(warn) = font_warning {
            let _ = services
                .windows
                .show_toast_on_any_window(&crate::i18n::fmt1(
                    crate::i18n::Key::ToastKatexNotice,
                    warn,
                ));
        }
        crate::window::open_router::present_routing_errors(
            app,
            &report,
            !opts.has_automation_mode(),
        );
        return;
    }

    let saved = parse_restorable_entries(&services.core);
    if saved.is_empty() {
        let win = HortusWindow::new_with_services(app, opts, Some(Arc::clone(&services)));
        win.present();
        if let Some(warn) = font_warning {
            win.inner
                .show_toast(&crate::i18n::fmt1(crate::i18n::Key::ToastKatexNotice, warn));
        }
        return;
    }

    for entry in &saved {
        crate::window::shell::bump_next_window_id(&entry.id);
    }

    let mut restored_windows = Vec::with_capacity(saved.len());
    for entry in saved {
        let vault_path = PathBuf::from(&entry.path);
        let canon_vault = std::fs::canonicalize(&vault_path).unwrap_or_else(|_| vault_path.clone());
        let win_opts = CliOptions {
            vault: Some(vault_path.clone()),
            width: opts.width,
            height: opts.height,
            color_scheme: opts.color_scheme,
            ..Default::default()
        };
        let valid_tabs: Vec<String> = entry
            .tabs
            .into_iter()
            .filter(|rel| vault_path.join(rel).is_file())
            .collect();
        let selected = entry
            .selected
            .filter(|sel| valid_tabs.iter().any(|t| t == sel));
        let win = HortusWindow::new_with_services(app, win_opts, Some(Arc::clone(&services)));
        {
            let mut st = win.inner.state.borrow_mut();
            st.window_id = entry.id;
            st.pending_vault_root = Some(entry.path);
            st.suppressing_session_save = true;
            st.initial_tabs_override_root = Some(canon_vault);
            st.initial_tabs_override = Some(RestoredTabsOverride {
                tabs: valid_tabs,
                selected,
                views: entry.views,
            });
        }
        restored_windows.push(win);
    }

    for (idx, win) in restored_windows.into_iter().enumerate() {
        win.present();
        if idx == 0
            && let Some(ref warn) = font_warning
        {
            win.inner
                .show_toast(&crate::i18n::fmt1(crate::i18n::Key::ToastKatexNotice, warn));
        }
    }
}

pub fn launch_initial_windows_with_shared(
    app: &adw::Application,
    opts: CliOptions,
    shared_services: &RefCell<Option<Arc<AppServices>>>,
) {
    #[cfg(feature = "automation")]
    if opts.restore_session_json.is_some() {
        crate::automation::l3_terminal_agent::execute_session_restore_check(app, opts);
        return;
    }

    let existing = shared_services
        .borrow()
        .clone()
        .or_else(|| crate::services::app_services::peek_shared_app_services(app));
    if let Some(svcs) = existing {
        crate::services::app_services::register_shared_app_services(app, Arc::clone(&svcs));
        launch_initial_windows_with_ready_services(app, opts, svcs, None);
        return;
    }

    if (opts.vault.is_some() || opts.has_automation_mode()) && opts.open_targets.is_empty() {
        let win = HortusWindow::new_with_services(app, opts, None);
        win.present();
        return;
    }

    let app_clone = app.clone();
    crate::services::app_services::request_shared_app_services(app, move |res| match res {
        Ok((svcs, font_warning)) => {
            launch_initial_windows_with_ready_services(&app_clone, opts, svcs, font_warning);
        }
        Err(err) => {
            let win = HortusWindow::new(&app_clone, opts);
            win.present();
            win.inner
                .show_toast(&crate::i18n::fmt1(crate::i18n::Key::ToastInitFailed, err));
        }
    });
}

pub fn parse_restorable_entries(core: &hortus_ffi::WorkspaceCore) -> Vec<SavedWindowEntry> {
    let Ok(json) = core.session_json() else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<serde_json::Value>(&json) else {
        return Vec::new();
    };
    let Some(list) = root
        .get("windows")
        .and_then(|v| serde_json::from_value::<Vec<SavedWindowEntry>>(v.clone()).ok())
    else {
        return Vec::new();
    };
    list.into_iter()
        .filter(|entry| !entry.path.is_empty() && Path::new(&entry.path).is_dir())
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::window::shell::bump_next_window_id_with;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn bump_next_window_id_prevents_collision_with_restored_windows() {
        let counter = AtomicU64::new(1);
        bump_next_window_id_with(&counter, "win-1");
        bump_next_window_id_with(&counter, "win-4");
        bump_next_window_id_with(&counter, "win-2");
        bump_next_window_id_with(&counter, "custom-id");
        assert_eq!(counter.fetch_add(1, Ordering::Relaxed), 5);
        assert_eq!(counter.fetch_add(1, Ordering::Relaxed), 6);
    }

    #[test]
    fn corrupt_session_toml_degrades_empty_and_never_overwrites_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("cfg");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        let session_path = cache.join("session.toml");
        let corrupt = b"last_vault = \"/tmp/vault\"\nwindows = [unclosed_toml\n";
        std::fs::write(&session_path, corrupt).unwrap();

        let core = hortus_ffi::WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .unwrap();

        assert!(super::parse_restorable_entries(&core).is_empty());
        super::write_session_entries_to_core(
            &core,
            &[crate::services::WindowSessionEntry {
                id: "win-1".into(),
                path: tmp.path().to_string_lossy().into_owned(),
                tabs: vec!["a.md".into()],
                selected: Some("a.md".into()),
                views: std::collections::HashMap::new(),
                is_automation: false,
            }],
        );
        assert_eq!(std::fs::read(&session_path).unwrap(), corrupt);
    }
}
