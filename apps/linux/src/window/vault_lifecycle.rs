// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 知识库打开/切换竞态防护、服务初始化、磁盘轮询（C-03）与窗口关闭保护。

use crate::platform::fonts::ensure_katex_fonts_registered_async;
use crate::services::AppServices;
use crate::terminal::process::{LoginShellEnvironment, resolve_login_shell_env};
use crate::window::session::WindowInnerBridge;
use crate::window::shell::WindowInner;
use crate::window::tab_overview::BatchCloseScope;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::DocumentPersistence;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

pub(super) type CloseSaveJob = (String, String, Arc<hortus_ffi::DocumentSession>);
type TrackedCloseTab = (
    u64,
    String,
    u64,
    u64,
    Option<Arc<hortus_ffi::DocumentSession>>,
);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActiveTasksSummary {
    pub active_agents: usize,
    pub active_terminals: usize,
}

impl ActiveTasksSummary {
    pub fn is_empty(self) -> bool {
        self.active_agents == 0 && self.active_terminals == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveTaskGuardKind {
    TerminalTab(u64),
    CloseWindow,
    SwitchVault,
}

pub(super) enum CloseGateAction {
    CloseWindow,
    OpenContainingFolder,
    SwitchVault {
        path: PathBuf,
        services: Arc<AppServices>,
    },
    CloseTabs {
        open_gen: u64,
        scope: BatchCloseScope,
        target_pages: Vec<glib::WeakRef<adw::TabPage>>,
    },
}

pub(super) struct CloseTabSnapshot {
    tab_id: u64,
    path: String,
    vault_root: String,
    session: Option<Arc<hortus_ffi::DocumentSession>>,
    edit_seq: u64,
    revision: u64,
    needs_save: bool,
    edit_view: gtk4::TextView,
}

impl WindowInner {
    pub(crate) fn flush_all_inline_editors(&self, close: bool) {
        let active: Vec<crate::editor::LivePreviewBlocksController> = {
            let st = self.state.borrow();
            st.tabs
                .values()
                .filter(|t| t.editing && t.live_preview_blocks.is_inline_editing())
                .map(|t| t.live_preview_blocks.clone())
                .collect()
        };
        for blk in active {
            if close {
                blk.commit_and_close_inline_editors(false);
            } else {
                blk.flush_active_inline_editors();
            }
        }
    }

    pub(crate) fn flush_inline_editors_for_paths(&self, paths: &[String], close: bool) {
        let active: Vec<crate::editor::LivePreviewBlocksController> = {
            let st = self.state.borrow();
            paths
                .iter()
                .filter_map(|p| st.tabs.get(p))
                .filter(|t| t.editing && t.live_preview_blocks.is_inline_editing())
                .map(|t| t.live_preview_blocks.clone())
                .collect()
        };
        for blk in active {
            if close {
                blk.commit_and_close_inline_editors(false);
            } else {
                blk.flush_active_inline_editors();
            }
        }
    }

    fn collect_close_tab_snapshots(&self) -> (u64, Vec<CloseTabSnapshot>) {
        self.collect_close_tab_snapshots_for(|_| true)
    }

    pub(super) fn collect_close_tab_snapshots_for(
        &self,
        include: impl Fn(&crate::window::state::OpenNoteTab) -> bool,
    ) -> (u64, Vec<CloseTabSnapshot>) {
        let st = self.state.borrow();
        let fallback_root = st.vault_root().unwrap_or_default();
        let list = st
            .tabs
            .iter()
            .filter(|(_, tab)| include(tab))
            .map(|(path, tab)| {
                let session = tab.session.clone();
                let root = if tab.vault_root.is_empty() {
                    fallback_root.clone()
                } else {
                    tab.vault_root.clone()
                };
                let edit = tab.edit_state.borrow();
                let inline_dirty = tab.editing && tab.live_preview_blocks.is_inline_editing();
                let needs_save = session
                    .as_ref()
                    .is_some_and(|s| s.persistence() == DocumentPersistence::Unsaved)
                    || edit.dirty
                    || inline_dirty;
                CloseTabSnapshot {
                    tab_id: tab.tab_id,
                    path: path.clone(),
                    vault_root: root,
                    session,
                    edit_seq: edit.edit_seq,
                    revision: edit.revision,
                    needs_save,
                    edit_view: tab.edit_view.clone(),
                }
            })
            .collect();
        (st.vault_open_gen, list)
    }

    pub(super) fn build_unsaved_close_jobs(
        &self,
        all_tabs: &[CloseTabSnapshot],
    ) -> (Vec<CloseSaveJob>, Vec<String>) {
        let mut jobs = Vec::new();
        let mut failed_paths = Vec::new();
        for item in all_tabs.iter().filter(|item| item.needs_save) {
            let Some(ref session) = item.session else {
                continue;
            };
            if session.is_standalone() {
                jobs.push((item.path.clone(), String::new(), Arc::clone(session)));
                continue;
            }
            let temp = if item.vault_root.is_empty() {
                Ok(std::env::temp_dir())
            } else {
                self.save_temp_for(&item.vault_root, &item.path)
            };
            match temp {
                Ok(dir) => jobs.push((
                    item.path.clone(),
                    dir.to_string_lossy().into_owned(),
                    Arc::clone(session),
                )),
                Err(reason) => {
                    let _ = session.failed_save(reason);
                    failed_paths.push(item.path.clone());
                }
            }
        }
        (jobs, failed_paths)
    }

    fn lock_tabs_for_close_gate(&self, all_tabs: &[CloseTabSnapshot], blocks_new_tabs: bool) {
        {
            let mut st = self.state.borrow_mut();
            st.window_close_inflight = true;
            if blocks_new_tabs {
                st.close_gate_blocks_new_tabs = true;
            }
            for tab in st.tabs.values() {
                if all_tabs.iter().any(|snap| snap.tab_id == tab.tab_id) {
                    tab.edit_state.borrow_mut().close_inflight = true;
                }
            }
        }
        for item in all_tabs {
            item.edit_view.set_editable(false);
        }
    }

    fn force_close_all_tabs(&self) {
        let existing_pages: Vec<adw::TabPage> = (0..self.tab_view.n_pages())
            .map(|i| self.tab_view.nth_page(i))
            .collect();
        {
            let mut st = self.state.borrow_mut();
            let tab_ids: Vec<u64> = st.tabs.values().map(|t| t.tab_id).collect();
            for tab_id in tab_ids {
                st.force_close_tab_ids.insert(tab_id);
            }
        }
        self.close_tab_overview_before_emptying();
        for page in existing_pages {
            self.tab_view.close_page(&page);
        }
        self.sync_tab_actions_enabled();
    }

    pub fn initialize_services_async(self: &Rc<Self>) {
        let preloaded = self.state.borrow().services.clone();
        let is_standalone = self.is_standalone();
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let init_res = if let Some(svcs) = preloaded {
                if is_standalone {
                    Ok((svcs, None, LoginShellEnvironment::default()))
                } else {
                    gio::spawn_blocking(resolve_login_shell_env)
                        .await
                        .map(|env| (svcs, None, env))
                        .map_err(|_| crate::i18n::tr(crate::i18n::Key::ErrThread).to_string())
                }
            } else {
                gio::spawn_blocking(move || {
                    let (svcs, warn) = AppServices::init_blocking()?;
                    let env = if is_standalone {
                        LoginShellEnvironment::default()
                    } else {
                        resolve_login_shell_env()
                    };
                    Ok::<_, String>((svcs, warn, env))
                })
                .await
                .unwrap_or_else(|_| Err(crate::i18n::tr(crate::i18n::Key::ErrThread).into()))
            };
            let _ = ensure_katex_fonts_registered_async().await;
            let Some(win) = weak.upgrade() else { return };
            if win.state.borrow().disposing {
                return;
            }
            match init_res {
                Ok((services, font_warning, login_env)) => {
                    services.ensure_dark_listener();
                    services.config.ensure_monitor_and_css();
                    let reg_id = {
                        let existing = win.state.borrow().window_reg_id;
                        if let Some(id) = existing {
                            id
                        } else {
                            let id = services.windows.allocate_id();
                            services
                                .windows
                                .register(id, WindowInnerBridge::new(Rc::downgrade(&win)));
                            id
                        }
                    };
                    let cfg_snap = services.config.snapshot();
                    let term_font = cfg_snap.terminal_font.clone();
                    {
                        let mut st = win.state.borrow_mut();
                        st.math_service = Arc::clone(&services.math_service);
                        st.services = Some(Arc::clone(&services));
                        st.window_reg_id = Some(reg_id);
                        st.login_path = login_env.path;
                        st.login_proxy_env = login_env.proxy_env;
                    }
                    if !win.state.borrow().format_toolbar_pref_user_set {
                        let saved_show =
                            crate::services::ui_prefs::load_show_format_toolbar_with_core(
                                &services.core,
                            );
                        win.apply_format_toolbar_pref_without_saving(saved_show);
                    }
                    if is_standalone {
                        if let Some(warn) = font_warning {
                            win.show_toast(&crate::i18n::fmt1(
                                crate::i18n::Key::ToastKatexNotice,
                                warn,
                            ));
                        }
                        win.open_initial_standalone_file();
                        return;
                    }
                    win.terminal_host.apply_font(term_font);
                    win.sync_agent_profiles_menus(&cfg_snap);
                    let resolved_code = crate::platform::monospace::resolve_code_font(
                        cfg_snap.code_font.as_deref(),
                    );
                    win.agent_panel.set_render_services(
                        Arc::clone(&services.diagram_engine),
                        Arc::clone(&services.math_service),
                        cfg_snap.font_size,
                        resolved_code.code_family,
                        Some(win.window.upcast_ref()),
                    );
                    let (vault_root, vault_handle, login_path, login_proxy_env) = {
                        let st = win.state.borrow();
                        (
                            st.vault_root(),
                            st.vault_handle(),
                            st.login_path.clone(),
                            st.login_proxy_env.clone(),
                        )
                    };
                    win.agent_panel.set_vault_context(
                        Arc::clone(&services.core),
                        vault_root,
                        vault_handle,
                        login_path,
                        login_proxy_env,
                    );
                    win.load_saved_layout();
                    if win.is_static_tool_visible(crate::core::StaticToolKind::Agent) {
                        win.agent_panel.preconnect_if_needed();
                    }
                    if let Some(warn) = font_warning {
                        win.show_toast(&crate::i18n::fmt1(
                            crate::i18n::Key::ToastKatexNotice,
                            warn,
                        ));
                    }
                    if let Some(vault) = win.options.vault.clone() {
                        win.open_vault_path(vault);
                    } else {
                        #[cfg(feature = "automation")]
                        crate::automation::maybe_schedule_automation(&win);
                    }
                }
                Err(err) => {
                    win.show_toast(&crate::i18n::fmt1(crate::i18n::Key::ToastInitFailed, err));
                }
            }
        });
    }

    pub fn prompt_open_vault(self: &Rc<Self>) {
        let dialog = gtk4::FileDialog::builder()
            .title(crate::i18n::tr(crate::i18n::Key::SelectFolderTitle))
            .modal(true)
            .build();
        let weak = Rc::downgrade(self);
        dialog.select_folder(Some(&self.window), gio::Cancellable::NONE, move |res| {
            if let Ok(file) = res
                && let Some(path) = file.path()
                && let Some(win) = weak.upgrade()
            {
                win.open_vault_path(path);
            }
        });
    }

    pub fn active_tasks_summary(&self) -> ActiveTasksSummary {
        if self.is_standalone() {
            return ActiveTasksSummary::default();
        }
        ActiveTasksSummary {
            active_agents: usize::from(self.agent_panel.has_active_turn()),
            active_terminals: self.terminal_host.active_foreground_task_count(),
        }
    }

    pub fn request_close_terminal_tab(self: &Rc<Self>, tid: u64) -> bool {
        if self.options.has_automation_mode() || !self.terminal_host.has_foreground_task(tid) {
            self.terminal_host.close_tab_from_dock(tid);
            return true;
        }
        if self.state.borrow().active_tasks_prompt_inflight {
            return false;
        }
        self.present_active_tasks_guard_dialog(
            ActiveTaskGuardKind::TerminalTab(tid),
            ActiveTasksSummary {
                active_agents: 0,
                active_terminals: 1,
            },
            move |win, confirmed| {
                if !confirmed {
                    return;
                }
                let weak = Rc::downgrade(win);
                glib::idle_add_local_once(move || {
                    if let Some(win) = weak.upgrade()
                        && !win.state.borrow().disposing
                    {
                        win.tool_dock.force_close_terminal_tab(tid);
                        win.terminal_host.close_tab_from_dock(tid);
                    }
                });
            },
        );
        false
    }

    fn present_active_tasks_guard_dialog(
        self: &Rc<Self>,
        kind: ActiveTaskGuardKind,
        summary: ActiveTasksSummary,
        on_decision: impl FnOnce(&Rc<Self>, bool) + 'static,
    ) {
        let (heading, body) = match kind {
            ActiveTaskGuardKind::TerminalTab(_) => (
                crate::i18n::tr(crate::i18n::Key::ActiveTasksTerminalTabHeading),
                crate::i18n::tr(crate::i18n::Key::ActiveTasksTerminalTabBody),
            ),
            ActiveTaskGuardKind::CloseWindow | ActiveTaskGuardKind::SwitchVault => {
                let body_key = match (summary.active_agents > 0, summary.active_terminals > 0) {
                    (true, true) => crate::i18n::Key::ActiveTasksBodyBoth,
                    (true, false) => crate::i18n::Key::ActiveTasksBodyAgent,
                    (false, _) => crate::i18n::Key::ActiveTasksBodyTerminal,
                };
                (
                    crate::i18n::tr(crate::i18n::Key::ActiveTasksHeading),
                    crate::i18n::tr(body_key),
                )
            }
        };
        let dialog = adw::AlertDialog::builder()
            .heading(heading)
            .body(body)
            .build();
        dialog.add_response("cancel", crate::i18n::tr(crate::i18n::Key::Cancel));
        dialog.add_response(
            "confirm",
            crate::i18n::tr(crate::i18n::Key::ActiveTasksConfirmClose),
        );
        dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        {
            let mut st = self.state.borrow_mut();
            st.active_tasks_prompt_inflight = true;
            st.last_alert = Some(heading.to_string());
            st.last_alert_dialog.set(Some(&dialog));
            #[cfg(test)]
            st.active_task_guard_log
                .push((kind, summary, heading.to_string(), body.to_string()));
        }
        let weak = Rc::downgrade(self);
        let handled = std::cell::Cell::new(false);
        let callback = std::cell::RefCell::new(Some(on_decision));
        dialog.connect_response(None, move |_, response| {
            if handled.replace(true) {
                return;
            }
            if let Some(win) = weak.upgrade() {
                let disposing = {
                    let mut st = win.state.borrow_mut();
                    st.active_tasks_prompt_inflight = false;
                    st.last_alert_dialog.set(None);
                    st.disposing
                };
                if !disposing && let Some(cb) = callback.borrow_mut().take() {
                    cb(&win, response == "confirm");
                }
            }
        });
        dialog.present(Some(&self.window));
    }

    pub fn open_vault_path(self: &Rc<Self>, path: PathBuf) {
        self.open_vault_path_inner(path, true, false);
    }

    fn open_vault_path_inner(
        self: &Rc<Self>,
        path: PathBuf,
        allow_retry: bool,
        active_tasks_confirmed: bool,
    ) {
        let (services, inflight, prompt_inflight, tab_busy) = {
            let st = self.state.borrow();
            (
                st.services.clone(),
                st.window_close_inflight,
                st.active_tasks_prompt_inflight,
                st.files_busy || st.has_any_tab_close_or_save_inflight(),
            )
        };
        let Some(services) = services else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastCoreNotReady));
            return;
        };
        if inflight || prompt_inflight || tab_busy {
            return;
        }
        if !self.options.has_automation_mode() && !active_tasks_confirmed {
            let active = self.active_tasks_summary();
            if !active.is_empty() {
                self.present_active_tasks_guard_dialog(
                    ActiveTaskGuardKind::SwitchVault,
                    active,
                    move |win, confirmed| {
                        if !confirmed {
                            return;
                        }
                        let weak = Rc::downgrade(win);
                        glib::idle_add_local_once(move || {
                            if let Some(win) = weak.upgrade()
                                && !win.state.borrow().disposing
                            {
                                win.open_vault_path_inner(path, allow_retry, true);
                            }
                        });
                    },
                );
                return;
            }
        }
        self.flush_all_inline_editors(true);
        let (open_gen, all_tabs) = self.collect_close_tab_snapshots();
        let (unsaved_jobs, immediate_failed) = self.build_unsaved_close_jobs(&all_tabs);
        if unsaved_jobs.is_empty() && immediate_failed.is_empty() {
            self.finish_open_vault_path(path, services);
            return;
        }
        self.run_close_gate_async(
            open_gen,
            all_tabs,
            unsaved_jobs,
            immediate_failed,
            allow_retry,
            CloseGateAction::SwitchVault { path, services },
        );
    }

    fn finish_open_vault_path(self: &Rc<Self>, path: PathBuf, services: Arc<AppServices>) {
        self.force_close_all_tabs();
        self.agent_panel.reset_for_vault_switch();

        let (old_ctx, old_sub_id, open_gen) = {
            let mut st = self.state.borrow_mut();
            st.vault_open_gen = st.vault_open_gen.wrapping_add(1);
            st.scan_complete = false;
            st.scan_micros = 0;
            st.pending_vault_root = Some(path.to_string_lossy().into_owned());
            (
                st.vault_ctx.take(),
                st.vault_sub_id.take(),
                st.vault_open_gen,
            )
        };
        if let (Some(ctx), Some(sub_id)) = (&old_ctx, old_sub_id) {
            ctx.unsubscribe(sub_id);
        }
        drop(old_ctx);

        self.vault_tree.clear();
        crate::render::media::clear_local_image_cache();
        self.render_outline_empty(crate::i18n::tr(crate::i18n::Key::ScanningFolder));

        let weak = Rc::downgrade(self);
        let path_str = path.to_string_lossy().into_owned();
        let core = Arc::clone(&services.core);
        let vaults = Arc::clone(&services.vaults);
        glib::MainContext::default().spawn_local(async move {
            let opened = gio::spawn_blocking(move || vaults.open_or_reuse(&core, &path_str))
                .await
                .unwrap_or_else(|_| Err(crate::i18n::tr(crate::i18n::Key::ErrThread).into()));
            let Some(win) = weak.upgrade() else { return };
            if win.state.borrow().disposing || win.state.borrow().vault_open_gen != open_gen {
                return;
            }
            match opened {
                Ok(ctx) => {
                    let folder_name = Path::new(&ctx.root)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Hortus")
                        .to_string();
                    win.window_title.set_subtitle(&folder_name);
                    win.empty_status.set_description(Some(crate::i18n::tr(
                        crate::i18n::Key::EmptySelectNoteHint,
                    )));
                    let resolved_temp = crate::files::operations::prepare_edit_temp_dir_for_vault(
                        Path::new(&ctx.root),
                    )
                    .unwrap_or_default();
                    let (sub_id, queue) = ctx.subscribe();
                    let temp_dir = {
                        let mut st = win.state.borrow_mut();
                        st.vault_ctx = Some(Arc::clone(&ctx));
                        st.pending_vault_root = None;
                        st.vault_sub_id = Some(sub_id);
                        st.temp_dir = resolved_temp;
                        st.temp_dir.clone()
                    };
                    win.attach_vault_to_panels(&ctx.handle);
                    win.terminal_host.set_vault_root(Some(ctx.root.clone()));
                    win.changes_panel.set_context(
                        Arc::clone(&services.core),
                        Some(ctx.root.clone()),
                        temp_dir,
                    );
                    let (login_path, login_proxy_env) = {
                        let st = win.state.borrow();
                        (st.login_path.clone(), st.login_proxy_env.clone())
                    };
                    win.agent_panel.set_vault_context(
                        Arc::clone(&services.core),
                        Some(ctx.root.clone()),
                        Some(Arc::clone(&ctx.handle)),
                        login_path,
                        login_proxy_env,
                    );
                    if win.is_static_tool_visible(crate::core::StaticToolKind::Agent) {
                        win.agent_panel.preconnect_if_needed();
                    }

                    let weak_ui = Rc::downgrade(&win);
                    glib::MainContext::default().spawn_local(async move {
                        let mut initial_notes_opened = false;
                        while let Some(batches) = queue.next().await {
                            let Some(win_ui) = weak_ui.upgrade() else {
                                break;
                            };
                            if win_ui.state.borrow().disposing
                                || win_ui.state.borrow().vault_open_gen != open_gen
                            {
                                break;
                            }
                            let (complete, micros) = win_ui.vault_tree.apply_batches(&batches);
                            win_ui.handle_vault_batches(&batches);
                            if complete {
                                let (pending, override_state) = {
                                    let mut st = win_ui.state.borrow_mut();
                                    st.scan_complete = true;
                                    st.scan_micros = micros;
                                    if !initial_notes_opened {
                                        initial_notes_opened = true;
                                        (
                                            std::mem::take(&mut st.pending_open_notes),
                                            st.initial_tabs_override.take(),
                                        )
                                    } else {
                                        (Vec::new(), None)
                                    }
                                };
                                if let Some(restored) = override_state {
                                    win_ui.state.borrow_mut().initial_tab_views = restored.views;
                                    for rel in &restored.tabs {
                                        win_ui.open_note_at(rel, None);
                                    }
                                    if let Some(sel) = restored.selected {
                                        win_ui.open_note_at(&sel, None);
                                    }
                                } else {
                                    for rel in &pending {
                                        win_ui.open_note_at(rel, None);
                                    }
                                    if let Some(first) = pending.first() {
                                        win_ui.open_note_at(first, None);
                                    }
                                }
                                win_ui.persist_window_session();
                                #[cfg(feature = "automation")]
                                crate::automation::maybe_schedule_automation(&win_ui);
                            }
                        }
                    });
                }
                Err(err) => {
                    win.state.borrow_mut().pending_vault_root = None;
                    win.show_toast(&crate::i18n::fmt1(crate::i18n::Key::OpenFolderFailed, err));
                }
            }
        });
    }

    pub fn start_disk_poll_timer(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let source_id = glib::timeout_add_seconds_local(2, move || {
            let Some(win) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let (paths, root, open_gen, busy, disposing, inflight) = {
                let st = win.state.borrow();
                (
                    st.tabs.keys().cloned().collect::<Vec<_>>(),
                    st.vault_root().unwrap_or_default(),
                    st.vault_open_gen,
                    st.files_busy,
                    st.disposing,
                    st.disk_poll_inflight,
                )
            };
            if disposing {
                return glib::ControlFlow::Break;
            }
            if busy || root.is_empty() || inflight || paths.is_empty() {
                return glib::ControlFlow::Continue;
            }
            win.state.borrow_mut().disk_poll_inflight = true;
            let weak_done = Rc::downgrade(&win);
            glib::MainContext::default().spawn_local(async move {
                let stamps = gio::spawn_blocking(move || {
                    crate::editor::save_sync::collect_disk_stamps(&root, &paths)
                })
                .await
                .unwrap_or_default();
                let Some(win) = weak_done.upgrade() else {
                    return;
                };
                win.state.borrow_mut().disk_poll_inflight = false;
                if win.state.borrow().disposing || win.state.borrow().vault_open_gen != open_gen {
                    return;
                }
                for (path, current) in stamps {
                    let (known, issue, loaded) = {
                        let st = win.state.borrow();
                        let Some(tab) = st.tabs.get(&path) else {
                            continue;
                        };
                        let edit = tab.edit_state.borrow();
                        (
                            edit.disk_stamp,
                            edit.issue,
                            tab.source_loaded && tab.session.is_some(),
                        )
                    };
                    if !loaded {
                        continue;
                    }
                    if crate::editor::save_sync::poll_detected_disk_change(known, current, issue) {
                        win.maybe_refresh_tab_with_stamp(&path, current, true);
                    } else if known.is_none() && current.is_some() {
                        let st = win.state.borrow();
                        if let Some(tab) = st.tabs.get(&path) {
                            let mut edit = tab.edit_state.borrow_mut();
                            if edit.disk_stamp.is_none() {
                                edit.disk_stamp = current;
                            }
                        }
                    }
                }
            });
            glib::ControlFlow::Continue
        });
        self.state.borrow_mut().disk_poll_source = Some(source_id);
    }

    fn check_close_gate_tracked(
        &self,
        open_gen: u64,
        tracked: &[TrackedCloseTab],
        whole_window: bool,
        still_unsaved: &mut Vec<String>,
    ) -> Option<Vec<String>> {
        let mut concurrent_changed = Vec::new();
        let st = self.state.borrow();
        if st.vault_open_gen != open_gen {
            return None;
        }
        for (tab_id, old_path, seq_before, rev_before, session_before) in tracked {
            if let Some(tab) = st.tab_by_identity(*tab_id, open_gen, session_before.as_ref()) {
                let edit = tab.edit_state.borrow();
                let changed = edit.edit_seq != *seq_before || edit.revision != *rev_before;
                let loaded_dirty = session_before.is_none()
                    && tab.session.as_ref().is_some_and(|s| {
                        s.persistence() == DocumentPersistence::Unsaved || edit.dirty
                    });
                let unsaved_now = tab
                    .session
                    .as_ref()
                    .is_some_and(|s| s.persistence() == DocumentPersistence::Unsaved)
                    || edit.dirty;
                if changed || loaded_dirty {
                    concurrent_changed.push(tab.path.clone());
                } else if unsaved_now
                    && !still_unsaved
                        .iter()
                        .any(|p| p == &tab.path || p == old_path)
                {
                    still_unsaved.push(tab.path.clone());
                }
            }
        }
        if whole_window {
            for tab in st.tabs.values() {
                if tracked.iter().any(|(id, ..)| *id == tab.tab_id) {
                    continue;
                }
                let edit = tab.edit_state.borrow();
                let unsaved_now = tab
                    .session
                    .as_ref()
                    .is_some_and(|s| s.persistence() == DocumentPersistence::Unsaved)
                    || edit.dirty;
                if unsaved_now && !concurrent_changed.contains(&tab.path) {
                    concurrent_changed.push(tab.path.clone());
                }
            }
        }
        Some(concurrent_changed)
    }

    pub fn handle_window_close(self: &Rc<Self>) -> glib::Propagation {
        self.handle_window_close_inner(true)
    }

    fn handle_window_close_inner(self: &Rc<Self>, allow_retry: bool) -> glib::Propagation {
        let (close_approved, inflight, tasks_confirmed, prompt_inflight, tab_busy) = {
            let mut st = self.state.borrow_mut();
            st.close_requests += 1;
            (
                st.close_approved,
                st.window_close_inflight,
                st.active_tasks_close_confirmed,
                st.active_tasks_prompt_inflight,
                st.files_busy || st.has_any_tab_close_or_save_inflight(),
            )
        };
        if close_approved {
            self.persist_session_before_close();
            self.teardown();
            return glib::Propagation::Proceed;
        }
        if inflight || prompt_inflight || tab_busy {
            return glib::Propagation::Stop;
        }
        if !self.options.has_automation_mode() && !tasks_confirmed {
            let active = self.active_tasks_summary();
            if !active.is_empty() {
                self.present_active_tasks_guard_dialog(
                    ActiveTaskGuardKind::CloseWindow,
                    active,
                    move |win, confirmed| {
                        if !confirmed {
                            return;
                        }
                        win.state.borrow_mut().active_tasks_close_confirmed = true;
                        let weak = Rc::downgrade(win);
                        glib::idle_add_local_once(move || {
                            if let Some(win) = weak.upgrade()
                                && !win.state.borrow().disposing
                            {
                                win.continue_window_close_after_active_tasks(allow_retry);
                            }
                        });
                    },
                );
                return glib::Propagation::Stop;
            }
        }
        self.flush_all_inline_editors(true);
        let (open_gen, all_tabs) = self.collect_close_tab_snapshots();
        let (unsaved_jobs, immediate_failed) = self.build_unsaved_close_jobs(&all_tabs);
        self.state.borrow_mut().close_unsaved =
            (unsaved_jobs.len() + immediate_failed.len()) as u32;
        if unsaved_jobs.is_empty() && immediate_failed.is_empty() {
            self.persist_session_before_close();
            self.teardown();
            return glib::Propagation::Proceed;
        }
        self.run_close_gate_async(
            open_gen,
            all_tabs,
            unsaved_jobs,
            immediate_failed,
            allow_retry,
            CloseGateAction::CloseWindow,
        );
        glib::Propagation::Stop
    }

    fn continue_window_close_after_active_tasks(self: &Rc<Self>, allow_retry: bool) {
        {
            let st = self.state.borrow();
            if st.window_close_inflight || st.files_busy || st.has_any_tab_close_or_save_inflight()
            {
                return;
            }
        }
        self.flush_all_inline_editors(true);
        let (open_gen, all_tabs) = self.collect_close_tab_snapshots();
        let (unsaved_jobs, immediate_failed) = self.build_unsaved_close_jobs(&all_tabs);
        self.state.borrow_mut().close_unsaved =
            (unsaved_jobs.len() + immediate_failed.len()) as u32;
        if unsaved_jobs.is_empty() && immediate_failed.is_empty() {
            self.state.borrow_mut().close_approved = true;
            self.window.close();
            return;
        }
        self.run_close_gate_async(
            open_gen,
            all_tabs,
            unsaved_jobs,
            immediate_failed,
            allow_retry,
            CloseGateAction::CloseWindow,
        );
    }

    pub(super) fn run_close_gate_async(
        self: &Rc<Self>,
        open_gen: u64,
        all_tabs: Vec<CloseTabSnapshot>,
        unsaved_jobs: Vec<CloseSaveJob>,
        immediate_failed: Vec<String>,
        allow_retry: bool,
        action: CloseGateAction,
    ) {
        let whole_window = matches!(
            action,
            CloseGateAction::CloseWindow | CloseGateAction::SwitchVault { .. }
        );
        self.lock_tabs_for_close_gate(&all_tabs, whole_window);
        if unsaved_jobs.is_empty() {
            self.present_unsaved_gate_dialog(&immediate_failed, action);
            return;
        }
        let tracked: Vec<TrackedCloseTab> = all_tabs
            .into_iter()
            .map(|i| (i.tab_id, i.path, i.edit_seq, i.revision, i.session))
            .collect();
        let job_paths: Vec<String> = unsaved_jobs.iter().map(|(p, _, _)| p.clone()).collect();
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let blocking = gio::spawn_blocking(move || {
                unsaved_jobs
                    .into_iter()
                    .map(|(path, temp, session)| {
                        let update = session.prepare_close(temp, true);
                        (path, update.persistence)
                    })
                    .collect::<Vec<_>>()
            })
            .await;
            let Some(win) = weak.upgrade() else { return };
            if win.state.borrow().disposing {
                return;
            }
            let mut still_unsaved = crate::editor::save_sync::evaluate_window_close_results(
                &job_paths,
                blocking.map_err(|_| ()),
            );
            for p in immediate_failed {
                if !still_unsaved.contains(&p) {
                    still_unsaved.push(p);
                }
            }
            let Some(concurrent_changed) =
                win.check_close_gate_tracked(open_gen, &tracked, whole_window, &mut still_unsaved)
            else {
                win.unlock_tabs_after_window_close();
                return;
            };
            if still_unsaved.is_empty() && !concurrent_changed.is_empty() {
                win.unlock_tabs_after_window_close();
                if allow_retry {
                    match action {
                        CloseGateAction::CloseWindow => {
                            let _ = win.handle_window_close_inner(false);
                        }
                        CloseGateAction::OpenContainingFolder => {
                            win.request_open_containing_folder_inner(false);
                        }
                        CloseGateAction::SwitchVault { path, .. } => {
                            win.open_vault_path_inner(path, false, true);
                        }
                        CloseGateAction::CloseTabs { scope, .. } => {
                            win.retry_close_tabs_gate(scope);
                        }
                    }
                    return;
                }
                still_unsaved.extend(concurrent_changed);
            } else {
                for p in concurrent_changed {
                    if !still_unsaved.contains(&p) {
                        still_unsaved.push(p);
                    }
                }
            }
            if still_unsaved.is_empty() {
                win.complete_close_gate_action(action, !job_paths.is_empty());
            } else {
                win.present_unsaved_gate_dialog(&still_unsaved, action);
            }
        });
    }

    fn complete_close_gate_action(self: &Rc<Self>, action: CloseGateAction, saved_any: bool) {
        {
            let mut st = self.state.borrow_mut();
            st.window_close_inflight = false;
            st.close_gate_blocks_new_tabs = false;
        }
        match action {
            CloseGateAction::CloseWindow => {
                self.state.borrow_mut().close_approved = true;
                let weak = Rc::downgrade(self);
                glib::idle_add_local_once(move || {
                    if let Some(win) = weak.upgrade()
                        && !win.state.borrow().disposing
                    {
                        win.window.close();
                    }
                });
            }
            CloseGateAction::OpenContainingFolder => {
                let _ = self.finish_open_containing_folder();
            }
            CloseGateAction::SwitchVault { path, services } => {
                self.finish_open_vault_path(path, services);
            }
            CloseGateAction::CloseTabs {
                open_gen,
                target_pages,
                ..
            } => {
                self.finish_close_target_tabs(open_gen, target_pages, saved_any);
            }
        }
    }

    pub(super) fn restore_tabs_after_non_closing_gate(self: &Rc<Self>) {
        self.state.borrow_mut().active_tasks_close_confirmed = false;
        self.sync_tabs_from_sessions_after_close_gate();
        self.unlock_tabs_after_window_close();
        self.drain_queued_open_notes(None, None);
    }

    pub(super) fn unlock_tabs_after_window_close(&self) {
        let views: Vec<(gtk4::TextView, bool)> = {
            let mut st = self.state.borrow_mut();
            st.window_close_inflight = false;
            st.close_gate_blocks_new_tabs = false;
            st.tabs
                .values()
                .map(|tab| {
                    let mut edit = tab.edit_state.borrow_mut();
                    edit.close_inflight = false;
                    (
                        tab.edit_view.clone(),
                        tab.should_edit_view_be_editable(edit.is_edit_locked()),
                    )
                })
                .collect()
        };
        for (view, editable) in views {
            view.set_editable(editable);
        }
    }

    fn present_unsaved_gate_dialog(self: &Rc<Self>, paths: &[String], action: CloseGateAction) {
        let mut body = String::from(crate::i18n::tr(crate::i18n::Key::UnsavedQuitBodyHeader));
        for path in paths {
            body.push_str(&format!("· {path}\n"));
        }
        body.push_str(crate::i18n::tr(crate::i18n::Key::UnsavedQuitBodyFooter));
        let (confirm_id, confirm_label) = match action {
            CloseGateAction::CloseWindow => {
                ("quit", crate::i18n::tr(crate::i18n::Key::BtnDiscardAndQuit))
            }
            CloseGateAction::SwitchVault { .. }
            | CloseGateAction::CloseTabs { .. }
            | CloseGateAction::OpenContainingFolder => (
                "discard",
                crate::i18n::tr(crate::i18n::Key::BtnDiscardAndClose),
            ),
        };
        let dialog = adw::AlertDialog::builder()
            .heading(crate::i18n::tr(crate::i18n::Key::UnsavedHeading))
            .body(&body)
            .build();
        dialog.add_response("cancel", crate::i18n::tr(crate::i18n::Key::Cancel));
        dialog.add_response(confirm_id, confirm_label);
        dialog.set_response_appearance(confirm_id, adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        {
            let mut st = self.state.borrow_mut();
            st.last_alert = Some(dialog.heading().unwrap_or_default().to_string());
            st.last_alert_dialog.set(Some(&dialog));
        }
        let weak = Rc::downgrade(self);
        let handled = std::cell::Cell::new(false);
        let action_slot = std::cell::RefCell::new(Some(action));
        dialog.connect_response(None, move |_, response| {
            if handled.replace(true) {
                return;
            }
            if let Some(win) = weak.upgrade() {
                win.state.borrow_mut().last_alert_dialog.set(None);
                if response == confirm_id {
                    if let Some(act) = action_slot.borrow_mut().take() {
                        win.complete_close_gate_action(act, false);
                    }
                } else {
                    win.restore_tabs_after_non_closing_gate();
                }
            }
        });
        dialog.present(Some(&self.window));
    }
}
