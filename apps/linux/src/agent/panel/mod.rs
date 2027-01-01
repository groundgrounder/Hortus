// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 原生 GTK4/Adwaita Agent 对话面板（`StaticToolKind::Agent`）：
//! 顶栏配置档切换、新建/历史恢复/改动/终端降级入口、流式结构化消息卡片、
//! 权限审批卡片、智能吸底滚动、IME 安全多行输入区以及与 `ChangesPanel`/标签页的联动。

mod controls;
#[cfg(test)]
mod panel_tests;
mod session;
mod status;
#[cfg(test)]
mod test_hooks;
mod timeline;
mod ui;
mod widgets;

use crate::agent::api_session_bridge::PanelProfile;
use crate::agent::cards::{
    ApprovalCard, AssistantMessageCard, ThoughtCard, ToolCard, TraceGroup, UserMessageCard,
};
use crate::agent::context_chips::ContextChip;
use crate::agent::history_popover::HistoryPopover;
use crate::agent::message_renderer::effective_agent_render_width;
use crate::agent::protocol_bridge::{ProcessRuntimeFactory, RuntimeFactory};
use crate::agent::session_controller::{ActiveSessionClient, PanelSessionPhase};
use crate::agent::transcript::AgentPersistenceHandle;
use crate::platform::style::ThemeContext;
use crate::render::diagram::{DiagramExportKind, DiagramExportMeta};
use crate::render::math::MathRenderService;
use crate::services::api_secret_store::{ApiModelsCache, ApiSecretStore};
use crate::services::ui_prefs::AgentChoices;
use crate::services::window_registry::WindowRegistry;
use crate::settings::dialog::{ApiRuntimeFactory, LiveApiRuntimeFactory};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{
    ApprovalId, ItemId, ModelId, PermissionMode, SessionControls, TurnId, TurnUsage,
};
use hortus_config::{AgentProfile, ApiAgentProfile};
use hortus_ffi::{ApiRequestCancellation, DiagramEngine, VaultHandle, WorkspaceCore};
use libadwaita as adw;
use libadwaita::prelude::AdwApplicationWindowExt;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(super) static LIVE_SNAPSHOTS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

pub(super) struct SnapshotGuard;

impl Drop for SnapshotGuard {
    fn drop(&mut self) {
        LIVE_SNAPSHOTS.fetch_sub(1, Ordering::Release);
    }
}

pub(crate) fn background_work_pending() -> bool {
    LIVE_SNAPSHOTS.load(Ordering::Acquire) != 0
        || super::session_controller::live_agent_session_threads() != 0
        || super::transcript::live_agent_persistence_threads() != 0
}

pub(super) const CHANGES_DIRTY_THROTTLE: Duration = Duration::from_millis(1000);
pub(super) const NARROW_MERGE_CONTROLS_WIDTH: i32 = 250;
pub(super) const COMPACT_PERMISSION_WIDTH: i32 = 300;
pub(super) const POPOVER_MAX_CONTENT_HEIGHT: i32 = 320;
pub(super) const POPOVER_MAX_CONTENT_WIDTH: i32 = 320;
pub(super) const MODEL_SEARCH_THRESHOLD: usize = 10;
pub(super) const POPOVER_ITEM_MAX_WIDTH_CHARS: i32 = 28;
pub(super) const POPOVER_PROVIDER_TAG_MAX_WIDTH_CHARS: i32 = 16;

pub(super) type SegmentKey = (TurnId, ItemId, u64);

#[derive(Clone)]
pub struct AgentPanelCallbacks {
    pub on_open_settings: Rc<dyn Fn()>,
    pub on_open_changes: Rc<dyn Fn()>,
    pub on_changes_dirty: Rc<dyn Fn()>,
    pub on_turn_settled: Rc<dyn Fn()>,
    pub on_toast: Rc<dyn Fn(String)>,
    pub on_open_note: Rc<dyn Fn(String, Option<String>)>,
    pub on_open_tag: Rc<dyn Fn(String)>,
    pub on_open_external: Rc<dyn Fn(String)>,
    pub on_export_diagram: Rc<dyn Fn(DiagramExportKind, DiagramExportMeta)>,
    pub on_query_active_note: Rc<dyn Fn() -> Option<String>>,
    pub on_query_active_selection:
        Rc<dyn Fn() -> Option<crate::agent::context_chips::NoteSelection>>,
    pub on_insert_reply: Rc<dyn Fn(String)>,
}

#[derive(Clone)]
pub(super) struct ModelMenuEntry {
    button: gtk4::Button,
    name_lower: String,
    id_lower: String,
    selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum RetryAction {
    #[default]
    None,
    ReconnectSession,
    RefreshApiModels,
    RetryApiTurn,
}

#[derive(Clone)]
pub(super) struct PendingTurnDraft {
    raw_text: String,
    chips: Vec<ContextChip>,
}

pub(super) enum TraceStepRef {
    Thought(ThoughtCard),
    Tool(ToolCard),
}

pub(super) enum TimelineItemRef {
    User(UserMessageCard),
    TraceGroup { steps: Vec<TraceStepRef> },
    Approval(ApprovalCard),
    Terminal(String),
    Assistant(SegmentKey),
}

pub(super) struct AgentPanelState {
    core: Option<Arc<WorkspaceCore>>,
    persistence: Option<AgentPersistenceHandle>,
    vault_root: Option<String>,
    handle: Option<Arc<VaultHandle>>,
    diagram_engine: Option<Arc<DiagramEngine>>,
    math_service: Option<Arc<MathRenderService>>,
    font_size: f64,
    code_font_family: String,
    parent_window: Option<glib::WeakRef<gtk4::Window>>,
    style_handlers: Vec<glib::SignalHandlerId>,
    resize_relayout_source: Option<glib::SourceId>,
    last_panel_width: i32,
    login_path: Option<String>,
    login_proxy_env: BTreeMap<String, String>,
    runtime_factory: Arc<dyn RuntimeFactory>,
    api_runtime_factory: Arc<dyn ApiRuntimeFactory>,
    api_secrets: Option<Arc<dyn ApiSecretStore>>,
    api_models_cache: Option<Arc<ApiModelsCache>>,
    windows: Option<Arc<WindowRegistry>>,
    api_models_refreshing: bool,
    api_models_refresh_gen: u64,
    api_models_refresh_cancel: Option<Arc<ApiRequestCancellation>>,
    api_key_lookup_gen: u64,
    api_prefs_load_gen: u64,
    retry_action: RetryAction,
    last_api_turn_prompt: Option<String>,
    profiles: Vec<PanelProfile>,
    api_idle_choices: HashMap<String, AgentChoices>,
    pending_api_key: Option<String>,
    selected_profile_id: Option<String>,
    suppress_profile_combo: bool,
    callbacks: Option<AgentPanelCallbacks>,
    phase: PanelSessionPhase,
    session_gen: u64,
    session_lock: Arc<Mutex<()>>,
    active_session_profile_id: Option<String>,
    active_adapter: Option<String>,
    resume_blocked: bool,
    needs_resume: bool,
    panel_visible: bool,
    auto_preconnect_enabled: bool,
    warm_preconnect: bool,
    warm_profile_id: Option<String>,
    warm_permission_mode: PermissionMode,
    snapshot_cancel_flag: Option<Arc<AtomicBool>>,
    prepared_local_id: Option<String>,
    pending_permission: bool,
    controls_busy: bool,
    remember_control: bool,
    restore: AgentChoices,
    protocol_ready: bool,
    pending_cancel: bool,
    hidden_auto_approvals: Vec<ApprovalId>,
    truncated: bool,
    turn_started: Option<Instant>,
    deferred_profiles: Option<(Vec<AgentProfile>, Vec<ApiAgentProfile>, Option<String>)>,
    selected_permission_mode: PermissionMode,
    session_permission_mode: PermissionMode,
    narrow_merge_controls: bool,
    compact_perm_button: bool,
    active_client: Option<ActiveSessionClient>,
    active_local_session_id: Option<String>,
    active_external_session_id: Option<String>,
    active_session_title: Option<String>,
    active_turn: Option<TurnId>,
    session_model: Option<ModelId>,
    session_controls: SessionControls,
    last_rendered_controls: Option<SessionControls>,
    model_menu_entries: Vec<ModelMenuEntry>,
    model_empty_label: Option<gtk4::Label>,
    combined_model_menu_entries: Vec<ModelMenuEntry>,
    combined_model_empty_label: Option<gtk4::Label>,
    turn_usage: Option<TurnUsage>,
    last_changes_notify: Option<Instant>,
    has_messages: bool,
    next_seg_id: u64,
    active_text_seg: Option<SegmentKey>,
    active_thought_seg: Option<SegmentKey>,
    active_trace_group: Option<TraceGroup>,
    active_trace_timeline_idx: Option<usize>,
    timeline_items: Vec<TimelineItemRef>,
    trace_groups: Vec<TraceGroup>,
    user_cards: Vec<UserMessageCard>,
    assistant_cards: HashMap<SegmentKey, AssistantMessageCard>,
    assistant_order: Vec<SegmentKey>,
    last_assistant_by_turn: HashMap<TurnId, SegmentKey>,
    thought_cards: HashMap<SegmentKey, ThoughtCard>,
    thought_order: Vec<SegmentKey>,
    tool_cards: HashMap<(TurnId, ItemId), ToolCard>,
    tool_order: Vec<(TurnId, ItemId)>,
    tool_groups: HashMap<(TurnId, ItemId), TraceGroup>,
    approval_cards: HashMap<ApprovalId, ApprovalCard>,
    approval_order: Vec<ApprovalId>,
    context_chips: Vec<ContextChip>,
    pending_first_turn_draft: Option<PendingTurnDraft>,
    last_error: Option<String>,
    #[cfg(test)]
    hortus_cli_command_override: Option<String>,
}

impl Default for AgentPanelState {
    fn default() -> Self {
        Self {
            core: None,
            persistence: None,
            vault_root: None,
            handle: None,
            diagram_engine: None,
            math_service: None,
            font_size: 15.0,
            code_font_family: String::new(),
            parent_window: None,
            style_handlers: Vec::new(),
            resize_relayout_source: None,
            last_panel_width: 0,
            login_path: None,
            login_proxy_env: BTreeMap::new(),
            runtime_factory: Arc::new(ProcessRuntimeFactory),
            api_runtime_factory: Arc::new(LiveApiRuntimeFactory),
            api_secrets: None,
            api_models_cache: None,
            windows: None,
            api_models_refreshing: false,
            api_models_refresh_gen: 0,
            api_models_refresh_cancel: None,
            api_key_lookup_gen: 0,
            api_prefs_load_gen: 0,
            retry_action: RetryAction::None,
            last_api_turn_prompt: None,
            profiles: Vec::new(),
            api_idle_choices: HashMap::new(),
            pending_api_key: None,
            selected_profile_id: None,
            suppress_profile_combo: false,
            callbacks: None,
            phase: PanelSessionPhase::Idle,
            session_gen: 0,
            session_lock: Arc::default(),
            active_session_profile_id: None,
            active_adapter: None,
            resume_blocked: false,
            needs_resume: false,
            panel_visible: false,
            auto_preconnect_enabled: true,
            warm_preconnect: false,
            warm_profile_id: None,
            warm_permission_mode: PermissionMode::Interactive,
            snapshot_cancel_flag: None,
            prepared_local_id: None,
            pending_permission: false,
            controls_busy: false,
            remember_control: false,
            restore: AgentChoices::default(),
            protocol_ready: false,
            pending_cancel: false,
            hidden_auto_approvals: Vec::new(),
            truncated: false,
            turn_started: None,
            deferred_profiles: None,
            selected_permission_mode: PermissionMode::Interactive,
            session_permission_mode: PermissionMode::Interactive,
            narrow_merge_controls: false,
            compact_perm_button: false,
            active_client: None,
            active_local_session_id: None,
            active_external_session_id: None,
            active_session_title: None,
            active_turn: None,
            session_model: None,
            session_controls: SessionControls::default(),
            last_rendered_controls: None,
            model_menu_entries: Vec::new(),
            model_empty_label: None,
            combined_model_menu_entries: Vec::new(),
            combined_model_empty_label: None,
            turn_usage: None,
            last_changes_notify: None,
            has_messages: false,
            next_seg_id: 1,
            active_text_seg: None,
            active_thought_seg: None,
            active_trace_group: None,
            active_trace_timeline_idx: None,
            timeline_items: Vec::new(),
            trace_groups: Vec::new(),
            user_cards: Vec::new(),
            assistant_cards: HashMap::new(),
            assistant_order: Vec::new(),
            last_assistant_by_turn: HashMap::new(),
            thought_cards: HashMap::new(),
            thought_order: Vec::new(),
            tool_cards: HashMap::new(),
            tool_order: Vec::new(),
            tool_groups: HashMap::new(),
            approval_cards: HashMap::new(),
            approval_order: Vec::new(),
            context_chips: Vec::new(),
            pending_first_turn_draft: None,
            last_error: None,
            #[cfg(test)]
            hortus_cli_command_override: None,
        }
    }
}

impl AgentPanelState {
    /// 是否存在由用户触发且仍在执行中的回合/快照/建链（后台未发言预连接不阻塞切档、关窗与发送）。
    pub(super) fn is_user_busy(&self) -> bool {
        self.phase.has_active_turn()
            && !(self.warm_preconnect && self.pending_first_turn_draft.is_none())
    }

    /// 是否存在已正式绑定的历史/活跃会话（未发言预连接视作未绑定）。
    pub(super) fn has_bound_session(&self) -> bool {
        !self.warm_preconnect && self.active_local_session_id.is_some()
    }
}

pub(super) struct AgentPanelInner {
    root: gtk4::Box,
    stack: gtk4::Stack,
    profile_combo: gtk4::DropDown,
    status_box: gtk4::Box,
    status_dot: gtk4::Box,
    phase_hint: gtk4::Label,
    #[cfg(test)]
    topbar_actions: gtk4::Box,
    #[cfg(test)]
    more_btn: gtk4::MenuButton,
    more_popover: gtk4::Popover,
    #[cfg(test)]
    menu_changes_btn: gtk4::Button,
    #[cfg(test)]
    menu_settings_btn: gtk4::Button,
    error_revealer: gtk4::Revealer,
    error_label: gtk4::Label,
    retry_err_btn: gtk4::Button,
    start_new_btn: gtk4::Button,
    truncated_banner: gtk4::Box,
    scroll: gtk4::ScrolledWindow,
    messages_box: gtk4::Box,
    welcome_box: gtk4::Box,
    model_btn: gtk4::MenuButton,
    model_label: gtk4::Label,
    model_popover: gtk4::Popover,
    model_search_entry: gtk4::SearchEntry,
    model_scroll: gtk4::ScrolledWindow,
    model_menu_box: gtk4::Box,
    model_refresh_sep: gtk4::Separator,
    model_refresh_btn: gtk4::Button,
    thought_btn: gtk4::MenuButton,
    thought_label: gtk4::Label,
    thought_popover: gtk4::Popover,
    thought_scroll: gtk4::ScrolledWindow,
    thought_menu_box: gtk4::Box,
    combined_mt_btn: gtk4::MenuButton,
    combined_mt_label: gtk4::Label,
    combined_mt_popover: gtk4::Popover,
    combined_mt_search_entry: gtk4::SearchEntry,
    combined_mt_scroll: gtk4::ScrolledWindow,
    combined_mt_menu_box: gtk4::Box,
    combined_mt_refresh_sep: gtk4::Separator,
    combined_mt_refresh_btn: gtk4::Button,
    #[cfg(test)]
    attach_btn: gtk4::MenuButton,
    attach_popover: gtk4::Popover,
    add_note_btn: gtk4::Button,
    add_note_tag: gtk4::Label,
    add_selection_btn: gtk4::Button,
    context_chips_flow: gtk4::FlowBox,
    #[cfg(test)]
    input_scroll: gtk4::ScrolledWindow,
    input_view: gtk4::TextView,
    placeholder_label: gtk4::Label,
    ime_preediting: Cell<bool>,
    perm_btn: gtk4::MenuButton,
    perm_icon: gtk4::Image,
    perm_label: gtk4::Label,
    perm_chevron: gtk4::Image,
    perm_popover: gtk4::Popover,
    perm_ask_btn: gtk4::Button,
    perm_ask_check: gtk4::Image,
    perm_auto_btn: gtk4::Button,
    perm_auto_check: gtk4::Image,
    perm_readonly_btn: gtk4::Button,
    perm_readonly_check: gtk4::Image,
    send_stop_btn: gtk4::Button,
    #[cfg(test)]
    history_btn: gtk4::MenuButton,
    history_popover: HistoryPopover,
    auto_scroll: Cell<bool>,
    suppressing_scroll: Cell<bool>,
    scroll_pending: Cell<bool>,
    pending_breakpoint_width: Cell<i32>,
    breakpoint_sync_pending: Cell<bool>,
    state: RefCell<AgentPanelState>,
}

#[derive(Clone)]
pub struct AgentPanel {
    inner: Rc<AgentPanelInner>,
}

#[cfg(test)]
#[derive(Clone)]
pub struct AgentPanelWeak(std::rc::Weak<AgentPanelInner>);

#[cfg(test)]
impl AgentPanelWeak {
    pub fn strong_count(&self) -> usize {
        self.0.strong_count()
    }
}

impl Default for AgentPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentPanel {
    pub fn root(&self) -> &gtk4::Box {
        &self.inner.root
    }

    pub fn set_callbacks(&self, callbacks: AgentPanelCallbacks) {
        self.inner.state.borrow_mut().callbacks = Some(callbacks);
    }

    #[cfg(test)]
    pub fn set_runtime_factory(&self, factory: Arc<dyn RuntimeFactory>) {
        self.inner.state.borrow_mut().runtime_factory = factory;
    }

    #[cfg(test)]
    pub fn set_api_runtime_factory(&self, factory: Arc<dyn ApiRuntimeFactory>) {
        self.inner.state.borrow_mut().api_runtime_factory = factory;
    }

    pub fn set_window_registry(&self, windows: Arc<WindowRegistry>) {
        self.inner.state.borrow_mut().windows = Some(windows);
    }

    /// 返回当前面板仍在存活期（含 `Ready` 且客户端存活、以及快照/连接/运行/等待审批/取消阶段）的本地会话 ID。
    pub fn live_session_id(&self) -> Option<String> {
        let st = self.inner.state.borrow();
        if !st.phase.is_live_session() {
            return None;
        }
        if st.phase == PanelSessionPhase::Ready && st.active_client.is_none() {
            return None;
        }
        st.active_local_session_id
            .clone()
            .or_else(|| st.prepared_local_id.clone())
    }

    /// 汇总本面板与同进程兄弟窗口的所有存活本地会话 ID（禁删集合）。
    pub fn all_live_session_ids(&self) -> BTreeSet<String> {
        let mut ids = BTreeSet::new();
        if let Some(local) = self.live_session_id() {
            ids.insert(local);
        }
        let windows = self.inner.state.borrow().windows.clone();
        if let Some(windows) = windows {
            ids.extend(windows.live_agent_session_ids());
        }
        ids
    }

    pub fn set_api_services(
        &self,
        secrets: Arc<dyn ApiSecretStore>,
        models_cache: Arc<ApiModelsCache>,
    ) {
        {
            let mut st = self.inner.state.borrow_mut();
            st.api_secrets = Some(secrets);
            st.api_models_cache = Some(models_cache);
        }
        let no_client = self.inner.state.borrow().active_client.is_none();
        if no_client && self.selected_profile().is_some_and(|p| p.is_api()) {
            self.refresh_api_models_controls();
        }
    }

    pub fn set_render_services(
        &self,
        diagram_engine: Arc<DiagramEngine>,
        math_service: Arc<MathRenderService>,
        font_size: f64,
        code_font_family: String,
        parent_window: Option<&gtk4::Window>,
    ) {
        let mut st = self.inner.state.borrow_mut();
        st.diagram_engine = Some(diagram_engine);
        st.math_service = Some(math_service);
        st.font_size = font_size;
        st.code_font_family = code_font_family;
        st.parent_window = parent_window.map(|w| {
            let weak = glib::WeakRef::new();
            weak.set(Some(w));
            weak
        });
    }

    /// 通知面板当前是否可见（由根控件 `map`/`unmap` 联动维护，也供显式调用与单测使用）。
    pub fn set_panel_visible(&self, visible: bool) {
        let changed = {
            let mut st = self.inner.state.borrow_mut();
            let prev = st.panel_visible;
            st.panel_visible = visible;
            prev != visible
        };
        if visible && changed {
            self.preconnect_if_needed();
        }
    }

    pub fn set_vault_context(
        &self,
        core: Arc<WorkspaceCore>,
        vault_root: Option<String>,
        handle: Option<Arc<VaultHandle>>,
        login_path: Option<String>,
        login_proxy_env: BTreeMap<String, String>,
    ) {
        {
            let mut st = self.inner.state.borrow_mut();
            st.core = Some(Arc::clone(&core));
            st.vault_root = vault_root.clone();
            st.handle = handle;
            st.login_path = login_path;
            st.login_proxy_env = login_proxy_env;
        }
        self.inner.history_popover.set_context(core, vault_root);
        self.load_api_idle_preferences_async();
        self.sync_stack_page();
        self.preconnect_if_needed();
    }

    /// 主题切换时原位刷新已渲染消息配色，并对含 Mermaid 图表的卡片触发后台重绘。
    pub fn apply_theme(&self, ctx: ThemeContext) {
        let cards: Vec<(SegmentKey, AssistantMessageCard)> = {
            let st = self.inner.state.borrow();
            st.assistant_order
                .iter()
                .filter_map(|k| st.assistant_cards.get(k).map(|c| (*k, c.clone())))
                .collect()
        };
        let mut rerender_keys = Vec::new();
        for (key, card) in cards {
            if card.apply_theme(ctx) || card.render_pending() {
                rerender_keys.push(key);
            }
        }
        for key in rerender_keys {
            self.schedule_rich_render_for_key(key);
        }
    }

    /// 配置变更时同步刷新已有富渲染卡片的代码等宽字体与正文字号。
    pub fn apply_typography(&self, font_size: f64, code_font_family: &str) {
        let (size_changed, keys, cards) = {
            let mut st = self.inner.state.borrow_mut();
            let changed =
                (st.font_size - font_size).abs() > 0.1 || st.code_font_family != code_font_family;
            st.font_size = font_size;
            st.code_font_family = code_font_family.to_string();
            let list: Vec<(SegmentKey, AssistantMessageCard)> = st
                .assistant_order
                .iter()
                .filter_map(|k| st.assistant_cards.get(k).map(|c| (*k, c.clone())))
                .collect();
            let keys: Vec<SegmentKey> = list
                .iter()
                .filter(|(_, c)| c.current_render_generation() > 0)
                .map(|(k, _)| *k)
                .collect();
            (changed, keys, list)
        };
        for (_, card) in cards {
            card.apply_code_font(code_font_family);
        }
        if size_changed {
            for key in keys {
                self.schedule_rich_render_for_key(key);
            }
        }
    }

    pub fn relayout_rendered_cards(&self, panel_width: i32) {
        let avail_w = effective_agent_render_width(panel_width);
        let cards: Vec<AssistantMessageCard> = {
            let st = self.inner.state.borrow();
            st.assistant_order
                .iter()
                .filter_map(|k| st.assistant_cards.get(k).cloned())
                .collect()
        };
        for card in cards {
            card.relayout_to_width(avail_w);
        }
    }

    pub fn phase(&self) -> PanelSessionPhase {
        self.inner.state.borrow().phase
    }

    pub fn has_active_turn(&self) -> bool {
        self.inner.state.borrow().is_user_busy()
    }

    pub fn can_cancel_with_escape(&self) -> bool {
        self.has_active_turn() && self.phase().can_cancel_with_escape()
    }

    pub fn is_ime_preediting(&self) -> bool {
        self.inner.ime_preediting.get()
    }

    pub fn has_visible_popover(&self) -> bool {
        self.inner.more_popover.is_visible()
            || self.inner.model_popover.is_visible()
            || self.inner.thought_popover.is_visible()
            || self.inner.combined_mt_popover.is_visible()
            || self.inner.attach_popover.is_visible()
            || self.inner.perm_popover.is_visible()
            || self.inner.history_popover.popover().is_visible()
            || has_visible_popover_descendant(self.inner.root.upcast_ref())
    }

    pub fn handle_input_escape_key(
        &self,
        key: gdk::Key,
        mods: gdk::ModifierType,
    ) -> glib::Propagation {
        if !is_unmodified_escape(key, mods)
            || self.inner.ime_preediting.get()
            || self.has_visible_popover()
            || !self.can_cancel_with_escape()
        {
            return glib::Propagation::Proceed;
        }
        if self
            .inner
            .root
            .root()
            .and_then(|r| r.downcast::<adw::ApplicationWindow>().ok())
            .is_some_and(|w| w.visible_dialog().is_some())
        {
            return glib::Propagation::Proceed;
        }
        self.stop_or_cancel();
        glib::Propagation::Stop
    }

    pub fn selected_permission_mode(&self) -> PermissionMode {
        self.inner.state.borrow().selected_permission_mode
    }
}

pub fn derive_session_title(raw: &str) -> String {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for ch in collapsed.chars().take(120) {
        out.push(ch);
    }
    out
}

pub fn is_unmodified_escape(key: gdk::Key, mods: gdk::ModifierType) -> bool {
    if key != gdk::Key::Escape {
        return false;
    }
    let block_mods = gdk::ModifierType::SHIFT_MASK
        | gdk::ModifierType::CONTROL_MASK
        | gdk::ModifierType::ALT_MASK
        | gdk::ModifierType::SUPER_MASK
        | gdk::ModifierType::META_MASK
        | gdk::ModifierType::HYPER_MASK;
    !mods.intersects(block_mods)
}

pub(super) fn has_visible_popover_descendant(widget: &gtk4::Widget) -> bool {
    let mut child = widget.first_child();
    while let Some(c) = child {
        if c.is_visible() {
            if c.downcast_ref::<gtk4::Popover>().is_some() {
                return true;
            }
            if has_visible_popover_descendant(&c) {
                return true;
            }
        }
        child = c.next_sibling();
    }
    false
}

pub fn model_option_label(opt: &hortus_agent::ModelOption) -> &str {
    let name = opt.name.trim();
    if !name.is_empty() {
        name
    } else {
        opt.id.trim()
    }
}

pub fn raw_thought_level_label(opt: &hortus_agent::ThoughtLevelOption) -> &str {
    let name = opt.name.trim();
    if !name.is_empty() {
        name
    } else {
        opt.id.trim()
    }
}

pub fn model_provider_prefix(model_id: &str) -> Option<&str> {
    let trimmed = model_id.trim();
    let (prefix, rest) = trimmed.split_once('/')?;
    let prefix = prefix.trim();
    if prefix.is_empty() || rest.trim().is_empty() {
        None
    } else {
        Some(prefix)
    }
}
