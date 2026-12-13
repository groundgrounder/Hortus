// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! VTE4 原生终端管理器：直接托管于 `ToolDock` 单层工具标签栏（无内嵌双层 TabBar），
//! 支持普通 Shell 与独立 Agent 实例、最近聚焦终端追踪、主题/字体自适应、
//! 子进程退出非自动重启状态栏及进程组安全清理。

use crate::core::PanelRegion;
use crate::platform::monospace::{
    ResolvedMonospaceFont, is_generic_monospace_alias, open_desktop_interface_settings,
    resolve_terminal_font,
};
use crate::terminal::process::{
    build_terminal_env, is_pid_alive, signal_process_group, terminate_pids_async,
    user_shell_program,
};
use crate::terminal::sanitize::{sanitize_selection_for_terminal, shell_quote_relative_path};
use crate::terminal::theme::{TerminalPalette, apply_vte_theme};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
#[cfg(feature = "automation")]
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use vte4::prelude::*;

static NEXT_TERM_ID: AtomicU64 = AtomicU64::new(1);

pub const TERMINAL_ZOOM_MIN: f64 = 0.5;
pub const TERMINAL_ZOOM_MAX: f64 = 3.0;
pub const TERMINAL_ZOOM_STEP: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalZoomAction {
    ZoomIn,
    ZoomOut,
    Reset,
}

/// 识别终端内快捷缩放组合键：`Ctrl+=`/`Ctrl++`/`Ctrl+KP_Add`、`Ctrl+-`/`Ctrl+KP_Subtract`、`Ctrl+0`/`Ctrl+KP_0`。
/// 显式放行 `Ctrl+Shift+_`（保留给 readline/emacs 撤销）及含 `Alt`/`Super`/`Meta`/`Hyper` 的组合键。
pub fn classify_terminal_zoom_key(
    key: gdk::Key,
    mods: gdk::ModifierType,
) -> Option<TerminalZoomAction> {
    let forbidden = gdk::ModifierType::ALT_MASK
        | gdk::ModifierType::SUPER_MASK
        | gdk::ModifierType::META_MASK
        | gdk::ModifierType::HYPER_MASK;
    if !mods.contains(gdk::ModifierType::CONTROL_MASK) || mods.intersects(forbidden) {
        return None;
    }
    match key {
        gdk::Key::equal | gdk::Key::plus | gdk::Key::KP_Add => Some(TerminalZoomAction::ZoomIn),
        gdk::Key::minus | gdk::Key::KP_Subtract => Some(TerminalZoomAction::ZoomOut),
        gdk::Key::_0 | gdk::Key::KP_0 => Some(TerminalZoomAction::Reset),
        _ => None,
    }
}

pub fn next_terminal_font_scale(current: f64, action: TerminalZoomAction) -> f64 {
    let base = if current.is_finite() && current > 0.0 {
        current
    } else {
        1.0
    };
    let raw = match action {
        TerminalZoomAction::ZoomIn => base + TERMINAL_ZOOM_STEP,
        TerminalZoomAction::ZoomOut => base - TERMINAL_ZOOM_STEP,
        TerminalZoomAction::Reset => 1.0,
    };
    ((raw * 100.0).round() / 100.0).clamp(TERMINAL_ZOOM_MIN, TERMINAL_ZOOM_MAX)
}

fn apply_terminal_zoom(vte: &vte4::Terminal, action: TerminalZoomAction) {
    let next = next_terminal_font_scale(vte.font_scale(), action);
    vte.set_font_scale(next);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalKind {
    Shell,
    Agent { session_id: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalPhase {
    Preparing,
    Running,
    Exited(i32),
    Failed(String),
}

#[derive(Clone)]
pub struct TerminalHostCallbacks {
    pub on_tab_created: Rc<dyn Fn(u64, PanelRegion, gtk4::Widget, String, &'static str)>,
    pub on_tab_updated: Rc<dyn Fn(u64, String, &'static str)>,
    pub on_request_select_tab: Rc<dyn Fn(u64)>,
    pub on_request_close_tab: Rc<dyn Fn(u64)>,
    pub on_agent_ended: Rc<dyn Fn(String, &'static str, Option<i32>)>,
}

struct TerminalTab {
    id: u64,
    kind: TerminalKind,
    phase: TerminalPhase,
    region: PanelRegion,
    title: String,
    stack: gtk4::Stack,
    viewport: gtk4::Box,
    bg_probe: gtk4::Box,
    vte: vte4::Terminal,
    #[cfg_attr(not(any(test, feature = "automation")), allow(dead_code))]
    last_palette: TerminalPalette,
    status_bar: gtk4::Box,
    status_label: gtk4::Label,
    restart_btn: gtk4::Button,
    preparing_label: gtk4::Label,
    working_dir: String,
    child_pid: Option<i32>,
    argv: Vec<String>,
    envv: Vec<String>,
    cancel_flag: Arc<AtomicBool>,
    pending_feeds: Vec<PendingFeed>,
}

#[derive(Clone)]
enum PendingFeed {
    Raw(String),
    Paste(String),
}

#[derive(Default)]
struct HostState {
    vault_root: Option<String>,
    terminal_font: Option<String>,
    resolved_font: Option<ResolvedMonospaceFont>,
    tabs: HashMap<u64, TerminalTab>,
    last_active_id: Option<u64>,
    callbacks: Option<TerminalHostCallbacks>,
    theme_resync_source: Option<glib::SourceId>,
    desktop_settings: Option<(gio::Settings, glib::SignalHandlerId)>,
    disposing: bool,
}

struct TerminalHostInner {
    state: RefCell<HostState>,
}

impl Drop for TerminalHostInner {
    fn drop(&mut self) {
        let mut st = self.state.borrow_mut();
        if let Some(src) = st.theme_resync_source.take() {
            src.remove();
        }
        if let Some((settings, sig_id)) = st.desktop_settings.take() {
            settings.disconnect(sig_id);
        }
    }
}

#[derive(Clone)]
pub struct TerminalHost {
    inner: Rc<TerminalHostInner>,
}

impl Default for TerminalHost {
    fn default() -> Self {
        Self::new()
    }
}

impl TerminalHost {
    pub fn new() -> Self {
        let inner = Rc::new(TerminalHostInner {
            state: RefCell::new(HostState::default()),
        });
        Self::install_desktop_font_listener(&inner);
        Self { inner }
    }

    fn install_desktop_font_listener(inner: &Rc<TerminalHostInner>) {
        let Some(settings) = open_desktop_interface_settings() else {
            return;
        };
        let weak = Rc::downgrade(inner);
        let sig_id = settings.connect_changed(Some("monospace-font-name"), move |_, _| {
            let Some(this) = weak.upgrade() else { return };
            let (disposing, cfg_font, should_follow) = {
                let st = this.state.borrow();
                let follow = st.terminal_font.as_deref().map(str::trim).is_none_or(|s| {
                    s.is_empty()
                        || is_generic_monospace_alias(s)
                        || s.split_once(char::is_whitespace)
                            .is_some_and(|(prefix, _)| is_generic_monospace_alias(prefix))
                });
                (st.disposing, st.terminal_font.clone(), follow)
            };
            if !disposing && should_follow {
                Self::apply_font_inner(&this, cfg_font);
            }
        });
        inner.state.borrow_mut().desktop_settings = Some((settings, sig_id));
    }

    pub fn set_callbacks(&self, callbacks: TerminalHostCallbacks) {
        self.inner.state.borrow_mut().callbacks = Some(callbacks);
    }

    pub fn set_vault_root(&self, vault_root: Option<String>) {
        let prev = self.inner.state.borrow().vault_root.clone();
        if prev == vault_root {
            return;
        }
        self.close_all_tabs();
        self.inner.state.borrow_mut().vault_root = vault_root;
    }

    pub fn apply_font(&self, terminal_font: Option<String>) {
        Self::apply_font_inner(&self.inner, terminal_font);
    }

    fn apply_font_inner(inner: &Rc<TerminalHostInner>, terminal_font: Option<String>) {
        let resolved = resolve_terminal_font(terminal_font.as_deref());
        let vtes: Vec<vte4::Terminal> = {
            let mut st = inner.state.borrow_mut();
            st.terminal_font = terminal_font;
            st.resolved_font = Some(resolved.clone());
            st.tabs.values().map(|t| t.vte.clone()).collect()
        };
        for vte in vtes {
            let prev_scale = vte.font_scale();
            vte.set_font(Some(&resolved.desc));
            if (vte.font_scale() - prev_scale).abs() > f64::EPSILON {
                vte.set_font_scale(prev_scale);
            }
        }
    }

    pub fn apply_theme(&self) {
        Self::sync_all_tabs_theme(&self.inner);
        let mut st = self.inner.state.borrow_mut();
        if st.disposing {
            return;
        }
        if let Some(old) = st.theme_resync_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(&self.inner);
        st.theme_resync_source = Some(glib::timeout_add_local_once(
            Duration::from_millis(60),
            move || {
                if let Some(this) = weak.upgrade() {
                    let disposing = {
                        let mut st = this.state.borrow_mut();
                        st.theme_resync_source = None;
                        st.disposing
                    };
                    if !disposing {
                        Self::sync_all_tabs_theme(&this);
                    }
                }
            },
        ));
    }

    fn sync_all_tabs_theme(inner: &Rc<TerminalHostInner>) {
        let targets: Vec<(u64, vte4::Terminal, gtk4::Box, gtk4::Box)> = inner
            .state
            .borrow()
            .tabs
            .values()
            .map(|t| (t.id, t.vte.clone(), t.viewport.clone(), t.bg_probe.clone()))
            .collect();
        for (id, vte, viewport, bg_probe) in targets {
            let palette = apply_vte_theme(&vte, viewport.upcast_ref(), bg_probe.upcast_ref());
            if let Some(tab) = inner.state.borrow_mut().tabs.get_mut(&id) {
                tab.last_palette = palette;
            }
        }
    }

    fn sync_single_tab_theme(inner: &Rc<TerminalHostInner>, tab_id: u64) {
        let target = inner
            .state
            .borrow()
            .tabs
            .get(&tab_id)
            .map(|t| (t.vte.clone(), t.viewport.clone(), t.bg_probe.clone()));
        if let Some((vte, viewport, bg_probe)) = target {
            let palette = apply_vte_theme(&vte, viewport.upcast_ref(), bg_probe.upcast_ref());
            if let Some(tab) = inner.state.borrow_mut().tabs.get_mut(&tab_id) {
                tab.last_palette = palette;
            }
        }
    }

    pub fn open_shell_in_region(&self, region: PanelRegion) -> u64 {
        Self::open_shell_tab_impl(&self.inner, region)
    }

    pub fn ensure_terminal_in_region(&self, region: PanelRegion) -> (u64, PanelRegion) {
        if let Some(id) = self.last_active_tab_id()
            && let Some(cur_region) = self.tab_region(id)
        {
            return (id, cur_region);
        }
        let id = Self::open_shell_tab_impl(&self.inner, region);
        (id, region)
    }

    pub fn create_preparing_agent_tab_in_region(
        &self,
        region: PanelRegion,
    ) -> (u64, Arc<AtomicBool>) {
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let working_dir = self.default_working_dir();
        let id = Self::insert_tab(
            &self.inner,
            region,
            TerminalKind::Agent { session_id: None },
            TerminalPhase::Preparing,
            working_dir,
            Vec::new(),
            Vec::new(),
            Arc::clone(&cancel_flag),
        );
        (id, cancel_flag)
    }

    pub fn start_agent_in_tab(
        &self,
        tab_id: u64,
        session_id: String,
        title: Option<String>,
        working_dir: String,
        argv: Vec<String>,
        envv: Vec<String>,
    ) -> Result<(), String> {
        let display_title = title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Agent")
            .to_string();
        let (vte, stack, pending_cancel, callbacks) = {
            let mut st = self.inner.state.borrow_mut();
            let cbs = st.callbacks.clone();
            let Some(tab) = st.tabs.get_mut(&tab_id) else {
                return Err(crate::i18n::tr(crate::i18n::Key::TermAgentTabClosed).into());
            };
            if tab.cancel_flag.load(Ordering::Acquire) {
                return Err(crate::i18n::tr(crate::i18n::Key::TermAgentCancelled).into());
            }
            tab.kind = TerminalKind::Agent {
                session_id: Some(session_id.clone()),
            };
            tab.phase = TerminalPhase::Running;
            tab.title = display_title.clone();
            tab.working_dir = working_dir.clone();
            tab.argv = argv.clone();
            tab.envv = envv.clone();
            let out = (
                tab.vte.clone(),
                tab.stack.clone(),
                tab.cancel_flag.clone(),
                cbs,
            );
            st.last_active_id = Some(tab_id);
            out
        };
        if pending_cancel.load(Ordering::Acquire) {
            return Err(crate::i18n::tr(crate::i18n::Key::TermAgentCancelled).into());
        }
        if let Some(ref cbs) = callbacks {
            (cbs.on_tab_updated)(tab_id, display_title, "system-run-symbolic");
            (cbs.on_request_select_tab)(tab_id);
        }
        stack.set_visible_child_name("terminal");
        Self::spawn_in_vte(&self.inner, tab_id, &vte, &working_dir, &argv, &envv);
        vte.grab_focus();
        Ok(())
    }

    pub fn fail_preparing_agent_tab(&self, tab_id: u64, message: &str) {
        let mut st = self.inner.state.borrow_mut();
        if let Some(tab) = st.tabs.get_mut(&tab_id) {
            tab.phase = TerminalPhase::Failed(message.to_string());
            tab.preparing_label.set_text(&crate::i18n::fmt1(
                crate::i18n::Key::TermStartFailed,
                message,
            ));
            tab.status_label.set_text(&crate::i18n::fmt1(
                crate::i18n::Key::TermNotStarted,
                message,
            ));
            tab.status_bar.set_visible(true);
            tab.restart_btn.set_visible(false);
        }
    }

    pub fn set_tab_region(&self, tab_id: u64, region: PanelRegion) {
        let mut st = self.inner.state.borrow_mut();
        if let Some(tab) = st.tabs.get_mut(&tab_id) {
            tab.region = region;
        }
    }

    pub fn tab_region(&self, tab_id: u64) -> Option<PanelRegion> {
        self.inner
            .state
            .borrow()
            .tabs
            .get(&tab_id)
            .map(|t| t.region)
    }

    pub fn mark_active_tab(&self, tab_id: u64) {
        let mut st = self.inner.state.borrow_mut();
        if st.tabs.contains_key(&tab_id) {
            st.last_active_id = Some(tab_id);
        }
    }

    pub fn last_active_tab_id(&self) -> Option<u64> {
        let st = self.inner.state.borrow();
        if let Some(id) = st.last_active_id
            && st.tabs.contains_key(&id)
        {
            return Some(id);
        }
        st.tabs
            .values()
            .find(|t| t.phase == TerminalPhase::Running)
            .or_else(|| st.tabs.values().next())
            .map(|t| t.id)
    }

    pub fn send_note_path(
        &self,
        relpath: &str,
        fallback_region: PanelRegion,
    ) -> (u64, PanelRegion, String) {
        let quoted = shell_quote_relative_path(relpath);
        let (id, region) = self.ensure_terminal_in_region(fallback_region);
        self.deliver_to_tab(id, PendingFeed::Raw(quoted.clone()));
        (id, region, quoted)
    }

    pub fn send_selection(
        &self,
        text: &str,
        fallback_region: PanelRegion,
    ) -> Option<(u64, PanelRegion, String)> {
        let cleaned = sanitize_selection_for_terminal(text);
        if cleaned.is_empty() {
            return None;
        }
        let (id, region) = self.ensure_terminal_in_region(fallback_region);
        self.deliver_to_tab(id, PendingFeed::Paste(cleaned.clone()));
        Some((id, region, cleaned))
    }

    fn deliver_to_tab(&self, tab_id: u64, payload: PendingFeed) {
        let (vte, ready, callbacks) = {
            let mut st = self.inner.state.borrow_mut();
            let cbs = st.callbacks.clone();
            let Some(tab) = st.tabs.get_mut(&tab_id) else {
                return;
            };
            let ready = tab.child_pid.is_some() && tab.phase == TerminalPhase::Running;
            if !ready {
                tab.pending_feeds.push(payload.clone());
            }
            let out = (tab.vte.clone(), ready, cbs);
            st.last_active_id = Some(tab_id);
            out
        };
        if let Some(ref cbs) = callbacks {
            (cbs.on_request_select_tab)(tab_id);
        }
        vte.grab_focus();
        if ready {
            Self::write_payload(&vte, &payload);
        }
    }

    fn write_payload(vte: &vte4::Terminal, payload: &PendingFeed) {
        match payload {
            PendingFeed::Raw(s) => vte.feed_child(s.as_bytes()),
            PendingFeed::Paste(s) => vte.paste_text(s),
        }
    }

    pub fn all_child_pids(&self) -> Vec<i32> {
        self.inner
            .state
            .borrow()
            .tabs
            .values()
            .filter_map(|t| t.child_pid)
            .collect()
    }

    #[cfg(feature = "automation")]
    pub fn tab_count(&self) -> usize {
        self.inner.state.borrow().tabs.len()
    }

    pub fn close_tab_from_dock(&self, tab_id: u64) {
        let (removed, callbacks) = {
            let mut st = self.inner.state.borrow_mut();
            if st.last_active_id == Some(tab_id) {
                st.last_active_id = None;
            }
            (st.tabs.remove(&tab_id), st.callbacks.clone())
        };
        if let Some(tab) = removed {
            tab.cancel_flag.store(true, Ordering::Release);
            if let Some(pid) = tab.child_pid {
                terminate_async_with_kill_fallback(pid);
            }
            if matches!(tab.phase, TerminalPhase::Preparing | TerminalPhase::Running)
                && let TerminalKind::Agent {
                    session_id: Some(sid),
                } = tab.kind
                && let Some(ref cbs) = callbacks
            {
                (cbs.on_agent_ended)(sid, "interrupted", None);
            }
        }
    }

    #[cfg(feature = "automation")]
    pub fn close_tab_by_id(&self, tab_id: u64) {
        let callbacks = self.inner.state.borrow().callbacks.clone();
        if let Some(ref cbs) = callbacks {
            (cbs.on_request_close_tab)(tab_id);
        } else {
            self.close_tab_from_dock(tab_id);
        }
    }

    pub fn close_all_tabs(&self) {
        let pids = self.all_child_pids();
        let (ids, interrupted_sids, callbacks, disposing) = {
            let mut st = self.inner.state.borrow_mut();
            let mut collected = Vec::new();
            let mut sids = Vec::new();
            for tab in st.tabs.values_mut() {
                tab.cancel_flag.store(true, Ordering::Release);
                collected.push(tab.id);
                if matches!(tab.phase, TerminalPhase::Preparing | TerminalPhase::Running)
                    && let TerminalKind::Agent {
                        session_id: Some(ref sid),
                    } = tab.kind
                {
                    sids.push(sid.clone());
                }
            }
            st.tabs.clear();
            st.last_active_id = None;
            (collected, sids, st.callbacks.clone(), st.disposing)
        };
        if let Some(ref cbs) = callbacks {
            for sid in interrupted_sids {
                (cbs.on_agent_ended)(sid, "interrupted", None);
            }
            if !disposing {
                for id in ids {
                    (cbs.on_request_close_tab)(id);
                }
            }
        }
        terminate_pids_async(pids);
    }

    pub fn teardown(&self) {
        {
            let mut st = self.inner.state.borrow_mut();
            st.disposing = true;
            if let Some(src) = st.theme_resync_source.take() {
                src.remove();
            }
            if let Some((settings, sig_id)) = st.desktop_settings.take() {
                settings.disconnect(sig_id);
            }
        }
        self.close_all_tabs();
        self.inner.state.borrow_mut().callbacks = None;
    }

    fn default_working_dir(&self) -> String {
        self.inner
            .state
            .borrow()
            .vault_root
            .clone()
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string()))
    }

    fn open_shell_tab_impl(inner: &Rc<TerminalHostInner>, region: PanelRegion) -> u64 {
        let shell = user_shell_program();
        Self::open_shell_tab_with_argv(inner, region, vec![shell])
    }

    fn open_shell_tab_with_argv(
        inner: &Rc<TerminalHostInner>,
        region: PanelRegion,
        argv: Vec<String>,
    ) -> u64 {
        let working_dir = inner
            .state
            .borrow()
            .vault_root
            .clone()
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string()));
        let envv = build_terminal_env(inner.state.borrow().vault_root.as_deref(), None, None, None);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let id = Self::insert_tab(
            inner,
            region,
            TerminalKind::Shell,
            TerminalPhase::Running,
            working_dir.clone(),
            argv.clone(),
            envv.clone(),
            cancel_flag,
        );
        let vte = inner.state.borrow().tabs.get(&id).map(|t| t.vte.clone());
        if let Some(vte) = vte {
            Self::spawn_in_vte(inner, id, &vte, &working_dir, &argv, &envv);
            vte.grab_focus();
        }
        id
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_tab(
        inner: &Rc<TerminalHostInner>,
        region: PanelRegion,
        kind: TerminalKind,
        phase: TerminalPhase,
        working_dir: String,
        argv: Vec<String>,
        envv: Vec<String>,
        cancel_flag: Arc<AtomicBool>,
    ) -> u64 {
        let id = NEXT_TERM_ID.fetch_add(1, Ordering::Relaxed);
        let vte = vte4::Terminal::new();
        vte.set_vexpand(true);
        vte.set_hexpand(true);
        vte.set_scrollback_lines(10_000);
        vte.set_scroll_on_keystroke(true);
        vte.set_allow_hyperlink(true);

        let resolved = {
            let mut st = inner.state.borrow_mut();
            if let Some(ref existing) = st.resolved_font {
                existing.clone()
            } else {
                let r = resolve_terminal_font(st.terminal_font.as_deref());
                st.resolved_font = Some(r.clone());
                r
            }
        };
        vte.set_font(Some(&resolved.desc));

        // 终端内快捷缩放（Capture 阶段防 shell/PTY 吞键，严格限定聚焦于该 VTE 控件时生效）
        let zoom_key_ctrl = gtk4::EventControllerKey::new();
        zoom_key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let vte_weak = vte.downgrade();
            zoom_key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                let Some(vte_now) = vte_weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                if !vte_now.has_focus() {
                    return glib::Propagation::Proceed;
                }
                if let Some(action) = classify_terminal_zoom_key(key, mods) {
                    apply_terminal_zoom(&vte_now, action);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        vte.add_controller(zoom_key_ctrl);

        // 终端内 Ctrl+滚轮缩放；未按 Ctrl 时 100% 透传给 VTE 滚动缓冲
        let zoom_scroll_ctrl =
            gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        zoom_scroll_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let vte_weak = vte.downgrade();
            zoom_scroll_ctrl.connect_scroll(move |ec, _, dy| {
                let mods = ec.current_event_state();
                let forbidden = gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::SUPER_MASK
                    | gdk::ModifierType::META_MASK
                    | gdk::ModifierType::HYPER_MASK;
                if !mods.contains(gdk::ModifierType::CONTROL_MASK) || mods.intersects(forbidden) {
                    return glib::Propagation::Proceed;
                }
                let Some(vte_now) = vte_weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                if dy < 0.0 {
                    apply_terminal_zoom(&vte_now, TerminalZoomAction::ZoomIn);
                    return glib::Propagation::Stop;
                } else if dy > 0.0 {
                    apply_terminal_zoom(&vte_now, TerminalZoomAction::ZoomOut);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        vte.add_controller(zoom_scroll_ctrl);

        let focus_ctrl = gtk4::EventControllerFocus::new();
        {
            let weak = Rc::downgrade(inner);
            focus_ctrl.connect_enter(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.state.borrow_mut().last_active_id = Some(id);
                }
            });
        }
        vte.add_controller(focus_ctrl);

        let status_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        status_bar.add_css_class("hortus-terminal-status");
        let status_label = gtk4::Label::new(Some(""));
        status_label.set_xalign(0.0);
        status_label.set_hexpand(true);
        status_label.add_css_class("caption");
        let restart_btn =
            gtk4::Button::with_label(crate::i18n::tr(crate::i18n::Key::TermRestartBtn));
        restart_btn.add_css_class("flat");
        restart_btn.add_css_class("caption");
        let close_btn = gtk4::Button::with_label(crate::i18n::tr(crate::i18n::Key::BtnCloseTab));
        close_btn.add_css_class("flat");
        close_btn.add_css_class("caption");
        status_bar.append(&status_label);
        status_bar.append(&restart_btn);
        status_bar.append(&close_btn);
        status_bar.set_visible(false);

        let viewport = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        viewport.add_css_class("hortus-terminal-surface");
        viewport.add_css_class("hortus-terminal-viewport");
        viewport.set_vexpand(true);
        viewport.set_hexpand(true);

        let bg_probe = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        bg_probe.add_css_class("hortus-terminal-bg-probe");
        bg_probe.set_can_target(false);
        bg_probe.set_focusable(false);
        bg_probe.set_halign(gtk4::Align::Start);
        bg_probe.set_valign(gtk4::Align::Start);

        let vscrollbar =
            gtk4::Scrollbar::new(gtk4::Orientation::Vertical, vte.vadjustment().as_ref());
        vscrollbar.add_css_class("hortus-terminal-scrollbar");
        vscrollbar.set_vexpand(true);
        vscrollbar.set_focusable(false);

        viewport.append(&bg_probe);
        viewport.append(&vte);
        viewport.append(&vscrollbar);

        let last_palette = apply_vte_theme(&vte, viewport.upcast_ref(), bg_probe.upcast_ref());

        {
            let weak = Rc::downgrade(inner);
            viewport.connect_map(move |_| {
                if let Some(this) = weak.upgrade()
                    && !this.state.borrow().disposing
                {
                    Self::sync_single_tab_theme(&this, id);
                    let weak_idle = Rc::downgrade(&this);
                    glib::idle_add_local_once(move || {
                        if let Some(this_idle) = weak_idle.upgrade()
                            && !this_idle.state.borrow().disposing
                        {
                            Self::sync_single_tab_theme(&this_idle, id);
                        }
                    });
                }
            });
        }

        let term_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        term_box.set_vexpand(true);
        term_box.set_hexpand(true);
        term_box.append(&status_bar);
        term_box.append(&viewport);

        let prep_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        prep_box.add_css_class("hortus-terminal-surface");
        prep_box.add_css_class("hortus-terminal-preparing");
        prep_box.set_valign(gtk4::Align::Fill);
        prep_box.set_halign(gtk4::Align::Fill);
        prep_box.set_vexpand(true);
        prep_box.set_hexpand(true);
        let prep_inner = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        prep_inner.set_valign(gtk4::Align::Center);
        prep_inner.set_halign(gtk4::Align::Center);
        prep_inner.set_vexpand(true);
        let spinner = gtk4::Spinner::new();
        spinner.set_size_request(24, 24);
        spinner.set_spinning(true);
        let preparing_label =
            gtk4::Label::new(Some(crate::i18n::tr(crate::i18n::Key::TermPreparingMsg)));
        preparing_label.add_css_class("dim-label");
        let cancel_prep_btn = gtk4::Button::with_label(crate::i18n::tr(crate::i18n::Key::Cancel));
        cancel_prep_btn.add_css_class("pill");
        prep_inner.append(&spinner);
        prep_inner.append(&preparing_label);
        prep_inner.append(&cancel_prep_btn);
        prep_box.append(&prep_inner);

        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);
        stack.set_hexpand(true);
        stack.add_named(&term_box, Some("terminal"));
        stack.add_named(&prep_box, Some("preparing"));
        stack.set_visible_child_name(if phase == TerminalPhase::Preparing {
            "preparing"
        } else {
            "terminal"
        });

        let (title, icon_name) = match &kind {
            TerminalKind::Shell => (
                crate::i18n::fmt1(crate::i18n::Key::TermTabShellTitle, id),
                "utilities-terminal-symbolic",
            ),
            TerminalKind::Agent { .. } => (
                crate::i18n::tr(crate::i18n::Key::TermTabAgentPreparing).to_string(),
                "system-run-symbolic",
            ),
        };

        {
            let weak = Rc::downgrade(inner);
            vte.connect_child_exited(move |_, status| {
                if let Some(this) = weak.upgrade() {
                    Self::handle_child_exited(&this, id, status);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            restart_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::restart_tab(&this, id);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            close_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    let cbs = this.state.borrow().callbacks.clone();
                    if let Some(ref cbs) = cbs {
                        (cbs.on_request_close_tab)(id);
                    }
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            let flag = Arc::clone(&cancel_flag);
            cancel_prep_btn.connect_clicked(move |_| {
                flag.store(true, Ordering::Release);
                if let Some(this) = weak.upgrade() {
                    let cbs = this.state.borrow().callbacks.clone();
                    if let Some(ref cbs) = cbs {
                        (cbs.on_request_close_tab)(id);
                    }
                }
            });
        }

        let widget = stack.clone().upcast::<gtk4::Widget>();
        let callbacks = {
            let mut st = inner.state.borrow_mut();
            st.tabs.insert(
                id,
                TerminalTab {
                    id,
                    kind,
                    phase,
                    region,
                    title: title.clone(),
                    stack,
                    viewport,
                    bg_probe,
                    vte,
                    last_palette,
                    status_bar,
                    status_label,
                    restart_btn,
                    preparing_label,
                    working_dir,
                    child_pid: None,
                    argv,
                    envv,
                    cancel_flag,
                    pending_feeds: Vec::new(),
                },
            );
            st.last_active_id = Some(id);
            st.callbacks.clone()
        };
        if let Some(ref cbs) = callbacks {
            (cbs.on_tab_created)(id, region, widget, title, icon_name);
        }
        id
    }

    fn spawn_in_vte(
        inner: &Rc<TerminalHostInner>,
        tab_id: u64,
        vte: &vte4::Terminal,
        working_dir: &str,
        argv: &[String],
        envv: &[String],
    ) {
        if argv.is_empty() {
            return;
        }
        let argv_refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let env_refs: Vec<&str> = envv.iter().map(String::as_str).collect();
        let weak = Rc::downgrade(inner);
        let vte_weak = vte.downgrade();
        vte.spawn_async(
            vte4::PtyFlags::DEFAULT,
            Some(working_dir),
            &argv_refs,
            &env_refs,
            glib::SpawnFlags::DEFAULT,
            || {},
            -1,
            gio::Cancellable::NONE,
            move |res| {
                let Some(this) = weak.upgrade() else {
                    if let Ok(pid) = res {
                        terminate_async_with_kill_fallback(pid.0);
                    }
                    return;
                };
                match res {
                    Ok(pid) => {
                        let pid_i32 = pid.0;
                        let pending = {
                            let mut st = this.state.borrow_mut();
                            let Some(tab) = st.tabs.get_mut(&tab_id) else {
                                drop(st);
                                terminate_async_with_kill_fallback(pid_i32);
                                return;
                            };
                            tab.child_pid = Some(pid_i32);
                            tab.phase = TerminalPhase::Running;
                            tab.status_bar.set_visible(false);
                            std::mem::take(&mut tab.pending_feeds)
                        };
                        if let Some(vte_now) = vte_weak.upgrade() {
                            for p in pending {
                                Self::write_payload(&vte_now, &p);
                            }
                        }
                    }
                    Err(err) => {
                        let msg = err.message().to_string();
                        let agent_cb = {
                            let mut st = this.state.borrow_mut();
                            let callbacks = st.callbacks.clone();
                            let Some(tab) = st.tabs.get_mut(&tab_id) else {
                                return;
                            };
                            tab.phase = TerminalPhase::Failed(msg.clone());
                            tab.status_label.set_text(&crate::i18n::fmt1(
                                crate::i18n::Key::TermStartFailed,
                                &msg,
                            ));
                            tab.status_bar.set_visible(true);
                            tab.restart_btn
                                .set_visible(matches!(tab.kind, TerminalKind::Shell));
                            match &tab.kind {
                                TerminalKind::Agent {
                                    session_id: Some(sid),
                                } => Some((sid.clone(), callbacks.map(|c| c.on_agent_ended))),
                                _ => None,
                            }
                        };
                        if let Some((sid, Some(cb))) = agent_cb {
                            cb(sid, "failed", None);
                        }
                    }
                }
            },
        );
    }

    fn handle_child_exited(inner: &Rc<TerminalHostInner>, tab_id: u64, raw_status: i32) {
        let code = decode_wait_status(raw_status);
        let agent_cb = {
            let mut st = inner.state.borrow_mut();
            let callbacks = st.callbacks.clone();
            let Some(tab) = st.tabs.get_mut(&tab_id) else {
                return;
            };
            tab.child_pid = None;
            tab.phase = TerminalPhase::Exited(code);
            // 退出后严禁自动重启，显示显式退出码与按钮。
            tab.status_label
                .set_text(&crate::i18n::fmt1(crate::i18n::Key::TermExitedCode, code));
            tab.status_bar.set_visible(true);
            tab.restart_btn
                .set_visible(matches!(tab.kind, TerminalKind::Shell));
            match &tab.kind {
                TerminalKind::Agent {
                    session_id: Some(sid),
                } => Some((sid.clone(), callbacks.map(|c| c.on_agent_ended))),
                _ => None,
            }
        };
        if let Some((sid, Some(cb))) = agent_cb {
            cb(sid, "exited", Some(code));
        }
    }

    fn restart_tab(inner: &Rc<TerminalHostInner>, tab_id: u64) {
        let info = {
            let mut st = inner.state.borrow_mut();
            let Some(tab) = st.tabs.get_mut(&tab_id) else {
                return;
            };
            if !matches!(tab.kind, TerminalKind::Shell) {
                return;
            }
            if tab.child_pid.is_some() {
                return;
            }
            tab.vte.reset(true, true);
            tab.status_bar.set_visible(false);
            tab.phase = TerminalPhase::Running;
            (
                tab.vte.clone(),
                tab.working_dir.clone(),
                tab.argv.clone(),
                tab.envv.clone(),
            )
        };
        Self::spawn_in_vte(inner, tab_id, &info.0, &info.1, &info.2, &info.3);
        info.0.grab_focus();
    }
}

#[cfg(feature = "automation")]
impl TerminalHost {
    pub fn tab_ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self.inner.state.borrow().tabs.keys().copied().collect();
        ids.sort();
        ids
    }

    pub fn tab_snapshot(&self, id: u64) -> Option<serde_json::Value> {
        let st = self.inner.state.borrow();
        let tab = st.tabs.get(&id)?;
        let kind_str = match &tab.kind {
            TerminalKind::Shell => "shell",
            TerminalKind::Agent { .. } => "agent",
        };
        let session_id = match &tab.kind {
            TerminalKind::Agent { session_id } => session_id.clone(),
            _ => None,
        };
        let (phase_str, exit_code) = match &tab.phase {
            TerminalPhase::Preparing => ("preparing", None),
            TerminalPhase::Running => ("running", None),
            TerminalPhase::Exited(c) => ("exited", Some(*c)),
            TerminalPhase::Failed(_) => ("failed", None),
        };
        let screen_text = tab
            .vte
            .text_format(vte4::Format::Text)
            .map(|s| s.to_string())
            .unwrap_or_default();
        let font_family = tab
            .vte
            .font()
            .and_then(|f| f.family())
            .map(|s| s.to_string())
            .unwrap_or_default();
        let resolved_ref = st.resolved_font.as_ref();
        let font_size_pt = tab
            .vte
            .font()
            .filter(|f| f.size() > 0)
            .map(|f| f64::from(f.size()) / f64::from(pango::SCALE))
            .or_else(|| resolved_ref.map(|r| r.size_pt))
            .unwrap_or(crate::platform::monospace::DEFAULT_TERMINAL_SIZE_PT);
        let font_scale = tab.vte.font_scale();
        let font_is_monospace = resolved_ref.is_some_and(|r| r.is_monospace);
        let font_fallback_used = resolved_ref.is_some_and(|r| r.fallback_reason.is_some());
        let cell_width = tab.vte.char_width();
        let cell_height = tab.vte.char_height();
        let container_bg =
            crate::terminal::theme::sample_mapped_surface_bg(tab.viewport.upcast_ref())
                .unwrap_or(tab.last_palette.container_bg);
        let bg_diff = TerminalPalette::max_channel_diff(&tab.last_palette.bg, &container_bg);
        let rgba_str = |c: &gtk4::gdk::RGBA| {
            format!(
                "rgba({:.0}, {:.0}, {:.0}, {:.2})",
                c.red() * 255.0,
                c.green() * 255.0,
                c.blue() * 255.0,
                c.alpha()
            )
        };
        Some(serde_json::json!({
            "id": tab.id,
            "kind": kind_str,
            "region": tab.region.id(),
            "session_id": session_id,
            "phase": phase_str,
            "exit_code": exit_code,
            "status_visible": tab.status_bar.is_visible(),
            "status_text": tab.status_label.text().to_string(),
            "working_dir": tab.working_dir,
            "pid": tab.child_pid,
            "font_family": font_family,
            "font_size_pt": font_size_pt,
            "font_scale": font_scale,
            "font_is_monospace": font_is_monospace,
            "font_fallback_used": font_fallback_used,
            "cell_width": cell_width,
            "cell_height": cell_height,
            "screen_text": screen_text,
            "title": tab.title,
            "has_focus": tab.vte.has_focus(),
            "theme_is_dark": tab.last_palette.is_dark,
            "theme_high_contrast": tab.last_palette.high_contrast,
            "theme_bg": rgba_str(&tab.last_palette.bg),
            "theme_fg": rgba_str(&tab.last_palette.fg),
            "theme_cursor": rgba_str(&tab.last_palette.cursor),
            "theme_highlight": rgba_str(&tab.last_palette.highlight_bg),
            "theme_fg_bg_contrast": tab.last_palette.fg_bg_contrast,
            "theme_container_bg": rgba_str(&container_bg),
            "theme_bg_max_channel_diff": bg_diff,
        }))
    }

    pub fn feed_tab_command(&self, id: u64, cmd: &str) -> bool {
        let vte = self
            .inner
            .state
            .borrow()
            .tabs
            .get(&id)
            .map(|t| t.vte.clone());
        let Some(vte) = vte else {
            return false;
        };
        vte.feed_child(cmd.as_bytes());
        true
    }

    pub fn restart_tab_by_id(&self, id: u64) {
        TerminalHost::restart_tab(&self.inner, id);
    }
}

#[cfg(test)]
impl TerminalHost {
    pub(crate) fn tab_vte(&self, id: u64) -> Option<vte4::Terminal> {
        self.inner
            .state
            .borrow()
            .tabs
            .get(&id)
            .map(|t| t.vte.clone())
    }

    pub(crate) fn last_resolved_font(&self) -> Option<ResolvedMonospaceFont> {
        self.inner.state.borrow().resolved_font.clone()
    }
}

fn decode_wait_status(raw: i32) -> i32 {
    #[cfg(unix)]
    {
        if libc::WIFEXITED(raw) {
            libc::WEXITSTATUS(raw)
        } else if libc::WIFSIGNALED(raw) {
            128 + libc::WTERMSIG(raw)
        } else {
            raw
        }
    }
    #[cfg(not(unix))]
    {
        raw
    }
}

fn terminate_async_with_kill_fallback(pid: i32) {
    signal_process_group(pid, false);
    glib::timeout_add_local_once(Duration::from_millis(220), move || {
        if is_pid_alive(pid) {
            signal_process_group(pid, true);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_host_drops_without_reference_cycle() {
        crate::platform::style::run_on_gtk_test_thread(
            "terminal_host_drops_without_reference_cycle",
            || {
                let host = TerminalHost::new();
                let weak = Rc::downgrade(&host.inner);
                assert_eq!(weak.strong_count(), 1);
                host.teardown();
                drop(host);
                assert_eq!(weak.strong_count(), 0);
            },
        );
    }

    #[test]
    fn terminal_host_with_tabs_and_theme_sync_has_zero_reference_cycle() {
        crate::platform::style::run_on_gtk_test_thread(
            "terminal_host_with_tabs_and_theme_sync_has_zero_reference_cycle",
            || {
                crate::platform::style::install_css();
                let host = TerminalHost::new();
                let weak = Rc::downgrade(&host.inner);
                let (_id, _flag) = host.create_preparing_agent_tab_in_region(PanelRegion::Bottom);
                host.apply_theme();
                host.teardown();
                drop(host);
                assert_eq!(weak.strong_count(), 0);
            },
        );
    }
}
