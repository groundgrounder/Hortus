// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 原生 GTK4/Adwaita Agent 对话面板（`StaticToolKind::Agent`）：
//! 顶栏配置档切换、新建/历史恢复/改动/终端降级入口、流式结构化消息卡片、
//! 权限审批卡片、智能吸底滚动、IME 安全多行输入区以及与 `ChangesPanel`/标签页的联动。

use crate::agent::cards::{
    ApprovalCard, AssistantMessageCard, ThoughtCard, ToolCard, TraceGroup, UserMessageCard,
    format_turn_meta,
};
use crate::agent::context_chips::{
    ContextChip, add_active_note_chip, add_selection_chip, chip_compact_label, chip_icon_name,
    chip_tooltip, compose_prompt_with_context,
};
use crate::agent::history_popover::{HistoryPopover, HistoryPopoverCallbacks, short_session_id};
use crate::agent::message_renderer::{
    AgentLinkCallbacks, AgentRenderContext, effective_agent_render_width,
    spawn_render_assistant_markdown,
};
use crate::agent::protocol_bridge::{
    ProcessRuntimeFactory, RuntimeFactory, is_retryable_runtime_error, is_structured_profile,
    localize_runtime_error, parse_profile_adapter,
};
use crate::agent::session_controller::{
    ActiveSessionClient, CommandKind, ControllerEvent, PanelSessionPhase, SessionStartMode,
    SessionStartRequest, spawn_session_actor,
};
use crate::agent::transcript::{
    AgentPersistenceHandle, PersistedTranscript, TRANSCRIPT_VERSION, TranscriptEntry,
    TranscriptTraceStep, TranscriptWrite, disposition_from_str, disposition_to_str,
    first_user_title_from_transcript, sanitize_step_text, transcript_from_replayed_entries,
};
use crate::i18n::{Key, fmt1, localize_core_error, tr};
use crate::knowledge::widgets::clear_box;
use crate::platform::style::ThemeContext;
use crate::render::diagram::{DiagramExportKind, DiagramExportMeta};
use crate::render::math::MathRenderService;
use crate::services::ui_prefs::AgentChoices;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{
    AgentEvent, ApprovalDecision, ApprovalDisposition, ApprovalId, ApprovalOptionKind, ItemId,
    ModelId, PermissionMode, SessionControls, TurnId, TurnStatus, TurnUsage, UsageScope,
};
use hortus_config::AgentProfile;
use hortus_ffi::{AgentSessionDetailInfo, DiagramEngine, VaultHandle, WorkspaceCore};
use libadwaita as adw;
use libadwaita::prelude::AdwApplicationWindowExt;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static LIVE_SNAPSHOTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct SnapshotGuard;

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

const CHANGES_DIRTY_THROTTLE: Duration = Duration::from_millis(1000);
const NARROW_MERGE_CONTROLS_WIDTH: i32 = 250;
const COMPACT_PERMISSION_WIDTH: i32 = 300;
const POPOVER_MAX_CONTENT_HEIGHT: i32 = 320;
const POPOVER_MAX_CONTENT_WIDTH: i32 = 320;
const MODEL_SEARCH_THRESHOLD: usize = 10;
const POPOVER_ITEM_MAX_WIDTH_CHARS: i32 = 28;
const POPOVER_PROVIDER_TAG_MAX_WIDTH_CHARS: i32 = 16;

type SegmentKey = (TurnId, ItemId, u64);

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
struct ModelMenuEntry {
    button: gtk4::Button,
    name_lower: String,
    id_lower: String,
    selected: bool,
}

#[derive(Clone)]
struct PendingTurnDraft {
    raw_text: String,
    chips: Vec<ContextChip>,
}

enum TraceStepRef {
    Thought(ThoughtCard),
    Tool(ToolCard),
}

enum TimelineItemRef {
    User(UserMessageCard),
    TraceGroup { steps: Vec<TraceStepRef> },
    Approval(ApprovalCard),
    Terminal(String),
    Assistant(SegmentKey),
}

struct AgentPanelState {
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
    #[cfg(test)]
    is_process_runtime_factory: bool,
    auto_preconnect_enabled: bool,
    #[cfg(test)]
    allow_process_preconnect_in_test: bool,
    structured_profiles: Vec<AgentProfile>,
    selected_profile_id: Option<String>,
    suppress_profile_combo: bool,
    callbacks: Option<AgentPanelCallbacks>,
    phase: PanelSessionPhase,
    session_gen: u64,
    session_lock: Arc<Mutex<()>>,
    active_session_profile_id: Option<String>,
    active_adapter: Option<hortus_agent::Adapter>,
    resume_blocked: bool,
    needs_resume: bool,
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
    deferred_profiles: Option<(Vec<AgentProfile>, Option<String>)>,
    selected_permission_mode: PermissionMode,
    session_permission_mode: PermissionMode,
    narrow_merge_controls: bool,
    compact_perm_button: bool,
    active_client: Option<ActiveSessionClient>,
    active_local_session_id: Option<String>,
    active_external_session_id: Option<String>,
    active_session_title: Option<String>,
    preconnected_handle_live: bool,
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
            #[cfg(test)]
            is_process_runtime_factory: true,
            auto_preconnect_enabled: true,
            #[cfg(test)]
            allow_process_preconnect_in_test: false,
            structured_profiles: Vec::new(),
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
            preconnected_handle_live: false,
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

struct AgentPanelInner {
    root: gtk4::Box,
    stack: gtk4::Stack,
    profile_combo: gtk4::DropDown,
    status_box: gtk4::Box,
    status_dot: gtk4::Box,
    phase_hint: gtk4::Label,
    #[cfg_attr(not(test), allow(dead_code))]
    topbar_actions: gtk4::Box,
    #[cfg_attr(not(test), allow(dead_code))]
    more_btn: gtk4::MenuButton,
    more_popover: gtk4::Popover,
    #[cfg_attr(not(test), allow(dead_code))]
    menu_changes_btn: gtk4::Button,
    #[cfg_attr(not(test), allow(dead_code))]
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
    #[cfg_attr(not(test), allow(dead_code))]
    attach_btn: gtk4::MenuButton,
    attach_popover: gtk4::Popover,
    add_note_btn: gtk4::Button,
    add_note_tag: gtk4::Label,
    add_selection_btn: gtk4::Button,
    context_chips_flow: gtk4::FlowBox,
    #[cfg_attr(not(test), allow(dead_code))]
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
    #[cfg_attr(not(test), allow(dead_code))]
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
    pub fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.set_vexpand(true);
        root.set_hexpand(true);

        // 单行舒展顶栏（min-height 40px）：左侧配置档选择 + 按需语义状态点，右侧 3 枚标准图标按钮。
        let topbar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        topbar.add_css_class("hortus-agent-topbar");

        let profile_combo = gtk4::DropDown::from_strings(&[]);
        profile_combo.add_css_class("flat");
        profile_combo.add_css_class("hortus-agent-profile-combo");
        profile_combo.set_hexpand(false);
        profile_combo.set_valign(gtk4::Align::Center);
        profile_combo.set_tooltip_text(Some(tr(Key::AgentPanelStatusIdle)));
        install_ellipsized_dropdown_factory(&profile_combo, 1, 16);

        let status_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        status_box.set_valign(gtk4::Align::Center);
        status_box.set_halign(gtk4::Align::Fill);
        status_box.set_hexpand(true);
        status_box.set_tooltip_text(Some(tr(Key::AgentPanelStatusIdle)));

        let status_dot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        status_dot.add_css_class("hortus-agent-status-dot");
        status_dot.add_css_class("hortus-agent-dot-idle");
        status_dot.set_valign(gtk4::Align::Center);
        status_dot.set_halign(gtk4::Align::Center);
        status_dot.set_visible(false);

        let phase_hint = gtk4::Label::new(None);
        phase_hint.add_css_class("hortus-agent-phase-hint");
        phase_hint.set_single_line_mode(true);
        phase_hint.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        phase_hint.set_width_chars(0);
        phase_hint.set_xalign(0.0);
        phase_hint.set_hexpand(true);
        phase_hint.set_visible(false);

        status_box.append(&status_dot);
        status_box.append(&phase_hint);

        let topbar_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        topbar_actions.add_css_class("hortus-agent-topbar-actions");
        topbar_actions.set_valign(gtk4::Align::Center);

        let new_session_btn = gtk4::Button::builder()
            .icon_name("document-new-symbolic")
            .tooltip_text(tr(Key::AgentPanelNewSessionTooltip))
            .valign(gtk4::Align::Center)
            .build();
        new_session_btn.add_css_class("flat");
        new_session_btn.add_css_class("hortus-agent-topbar-btn");

        let history_popover = HistoryPopover::new();
        let history_btn = gtk4::MenuButton::builder()
            .icon_name("document-open-recent-symbolic")
            .tooltip_text(tr(Key::AgentPanelHistoryTooltip))
            .popover(history_popover.popover())
            .valign(gtk4::Align::Center)
            .build();
        history_btn.add_css_class("flat");
        history_btn.add_css_class("hortus-agent-topbar-btn");

        let more_popover = gtk4::Popover::new();
        more_popover.add_css_class("hortus-agent-more-popover");
        more_popover.set_autohide(true);
        more_popover.set_has_arrow(true);

        let more_menu_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let menu_changes_btn = build_agent_more_menu_item(
            "document-edit-symbolic",
            tr(Key::AgentPanelOpenChangesTooltip),
        );
        let menu_settings_btn =
            build_agent_more_menu_item("system-run-symbolic", tr(Key::AgentPanelAgentSettingsMenu));
        more_menu_box.append(&menu_changes_btn);
        more_menu_box.append(&menu_settings_btn);
        more_popover.set_child(Some(&more_menu_box));

        let more_btn = gtk4::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(tr(Key::AgentPanelMoreActionsTooltip))
            .popover(&more_popover)
            .valign(gtk4::Align::Center)
            .build();
        more_btn.add_css_class("flat");
        more_btn.add_css_class("hortus-agent-topbar-btn");

        topbar_actions.append(&new_session_btn);
        topbar_actions.append(&history_btn);
        topbar_actions.append(&more_btn);

        topbar.append(&profile_combo);
        topbar.append(&status_box);
        topbar.append(&topbar_actions);

        root.append(&topbar);

        // 内容区 Stack：未打开文件夹 / 无结构化配置档 / 正常对话
        let stack = gtk4::Stack::new();
        stack.set_hhomogeneous(false);
        stack.set_vexpand(true);
        stack.set_hexpand(true);

        let no_vault_page = build_empty_state_page(
            "folder-symbolic",
            tr(Key::AgentPanelNoFolderTitle),
            tr(Key::AgentPanelNoFolderHint),
            None,
        );

        let no_profile_actions = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        no_profile_actions.set_halign(gtk4::Align::Center);
        let open_settings_btn = gtk4::Button::with_label(tr(Key::AgentPanelOpenSettingsBtn));
        open_settings_btn.add_css_class("suggested-action");
        no_profile_actions.append(&open_settings_btn);
        let no_profile_page = build_empty_state_page(
            "system-run-symbolic",
            tr(Key::AgentPanelNoProfileTitle),
            tr(Key::AgentPanelNoProfileHint),
            Some(&no_profile_actions),
        );

        // 对话页
        let chat_page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        chat_page.set_vexpand(true);
        chat_page.set_hexpand(true);

        let error_revealer = gtk4::Revealer::new();
        error_revealer.set_reveal_child(false);
        let error_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        error_box.add_css_class("hortus-agent-error-banner");
        let error_label = gtk4::Label::new(None);
        error_label.set_xalign(0.0);
        error_label.set_hexpand(true);
        error_label.set_wrap(true);
        error_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        let retry_err_btn = gtk4::Button::builder()
            .label(tr(Key::AgentRetryConnectionBtn))
            .valign(gtk4::Align::Center)
            .visible(false)
            .build();
        retry_err_btn.add_css_class("hortus-agent-retry-btn");
        let dismiss_err_btn = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(tr(Key::AgentDismissTooltip))
            .valign(gtk4::Align::Center)
            .build();
        dismiss_err_btn.add_css_class("flat");
        error_box.append(&error_label);
        error_box.append(&retry_err_btn);
        let start_new_btn = gtk4::Button::with_label(tr(Key::AgentPanelNewSessionTooltip));
        start_new_btn.set_visible(false);
        error_box.append(&start_new_btn);
        let truncated_banner = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let hint = gtk4::Label::new(Some(tr(Key::AgentTranscriptTruncated)));
        hint.set_wrap(true);
        hint.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        hint.set_hexpand(true);
        hint.add_css_class("caption");
        let dismiss = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(tr(Key::AgentDismissTooltip))
            .build();
        dismiss.add_css_class("flat");
        truncated_banner.append(&hint);
        truncated_banner.append(&dismiss);
        truncated_banner.set_visible(false);
        let weak_banner = truncated_banner.downgrade();
        dismiss.connect_clicked(move |_| {
            if let Some(b) = weak_banner.upgrade() {
                b.set_visible(false);
            }
        });
        error_box.append(&dismiss_err_btn);
        error_revealer.set_child(Some(&error_box));

        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .build();
        let messages_box = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
        messages_box.set_margin_top(12);
        messages_box.set_margin_bottom(16);
        messages_box.set_margin_start(14);
        messages_box.set_margin_end(14);
        messages_box.set_vexpand(true);
        messages_box.set_valign(gtk4::Align::Fill);

        let welcome_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        welcome_box.add_css_class("hortus-agent-welcome");
        welcome_box.set_vexpand(true);
        welcome_box.set_valign(gtk4::Align::Center);
        welcome_box.set_halign(gtk4::Align::Center);

        let welcome_icon = gtk4::Image::from_icon_name("system-run-symbolic");
        welcome_icon.set_pixel_size(28);
        welcome_icon.set_opacity(0.34);

        let welcome_label = gtk4::Label::new(Some(tr(Key::AgentPanelWelcomeHint)));
        welcome_label.add_css_class("dim-label");
        welcome_label.set_wrap(true);
        welcome_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        welcome_label.set_justify(gtk4::Justification::Center);
        welcome_label.set_max_width_chars(28);
        welcome_label.set_halign(gtk4::Align::Center);

        welcome_box.append(&welcome_icon);
        welcome_box.append(&welcome_label);
        messages_box.append(&welcome_box);
        scroll.set_child(Some(&messages_box));

        // 零布局侵入宽度探测层：监听右侧栏缩放（180px–480px）并防抖触发已渲染富消息重排。
        let scroll_overlay = gtk4::Overlay::new();
        scroll_overlay.set_vexpand(true);
        scroll_overlay.set_hexpand(true);
        scroll_overlay.set_child(Some(&scroll));
        let width_probe = gtk4::DrawingArea::new();
        width_probe.set_can_target(false);
        width_probe.set_focusable(false);
        width_probe.set_hexpand(true);
        width_probe.set_vexpand(true);
        scroll_overlay.add_overlay(&width_probe);
        scroll_overlay.set_measure_overlay(&width_probe, false);

        // 底部统一圆角输入卡片：按需上下文芯片行 + 透明多行输入区（带叠加占位提示）+ 内置紧凑底行
        let composer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        composer.add_css_class("hortus-agent-composer");

        let composer_card = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        composer_card.add_css_class("hortus-agent-composer-card");
        composer_card.set_hexpand(true);

        let context_chips_flow = gtk4::FlowBox::new();
        context_chips_flow.add_css_class("hortus-agent-context-chips-flow");
        context_chips_flow.set_selection_mode(gtk4::SelectionMode::None);
        context_chips_flow.set_activate_on_single_click(false);
        context_chips_flow.set_homogeneous(false);
        context_chips_flow.set_min_children_per_line(1);
        context_chips_flow.set_max_children_per_line(6);
        context_chips_flow.set_column_spacing(4);
        context_chips_flow.set_row_spacing(4);
        context_chips_flow.set_halign(gtk4::Align::Start);
        context_chips_flow.set_hexpand(true);
        context_chips_flow.set_visible(false);

        let input_view = gtk4::TextView::new();
        input_view.set_wrap_mode(gtk4::WrapMode::WordChar);
        input_view.set_accepts_tab(false);
        input_view.add_css_class("hortus-agent-input-view");
        // 用户级 gtk.css（优先级 800）的 `.view` 底色会压过应用 CSS；改用 libadwaita 内置的
        // `.inline` 透明文本类，避免输入区出现实心深色底框。
        input_view.remove_css_class("view");
        input_view.add_css_class("inline");
        let input_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .min_content_height(30)
            .max_content_height(140)
            .propagate_natural_height(true)
            .child(&input_view)
            .build();
        input_scroll.add_css_class("hortus-agent-input-scroll");

        let placeholder_label = gtk4::Label::new(Some(tr(Key::AgentPanelInputPlaceholder)));
        placeholder_label.add_css_class("hortus-agent-input-placeholder");
        placeholder_label.set_can_target(false);
        placeholder_label.set_focusable(false);
        placeholder_label.set_halign(gtk4::Align::Start);
        placeholder_label.set_valign(gtk4::Align::Start);
        placeholder_label.set_xalign(0.0);
        placeholder_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let input_overlay = gtk4::Overlay::new();
        input_overlay.set_hexpand(true);
        input_overlay.set_child(Some(&input_scroll));
        input_overlay.add_overlay(&placeholder_label);
        input_overlay.set_measure_overlay(&placeholder_label, false);

        let controls_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        controls_row.add_css_class("hortus-agent-composer-controls");
        controls_row.set_hexpand(true);

        // 左下方无框紧贴文字控件（hug-content）：模型触发器 + 引擎原名思考强度触发器 + 窄栏合并触发器（<= 250px）。
        let leading_controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        leading_controls.add_css_class("hortus-agent-composer-leading");
        leading_controls.set_hexpand(true);
        leading_controls.set_halign(gtk4::Align::Fill);
        leading_controls.set_valign(gtk4::Align::Center);

        let model_trigger = build_frameless_menu_trigger(
            tr(Key::AgentControlModelLabel),
            tr(Key::AgentControlSwitchModelTooltip),
            "hortus-agent-mt-model",
            24,
            true,
        );
        let model_btn = model_trigger.button;
        let model_label = model_trigger.label;
        let model_popover = model_trigger.popover;
        let model_search_entry = model_trigger
            .search_entry
            .expect("model trigger is searchable");
        let model_scroll = model_trigger.scroll;
        let model_menu_box = model_trigger.menu_box;

        let thought_trigger = build_frameless_menu_trigger(
            "",
            tr(Key::AgentControlSwitchThoughtTooltip),
            "hortus-agent-mt-thought",
            14,
            false,
        );
        let thought_btn = thought_trigger.button;
        let thought_label = thought_trigger.label;
        let thought_popover = thought_trigger.popover;
        let thought_scroll = thought_trigger.scroll;
        let thought_menu_box = thought_trigger.menu_box;
        thought_btn.set_visible(false);

        let combined_trigger = build_frameless_menu_trigger(
            tr(Key::AgentControlModelLabel),
            tr(Key::AgentControlCombinedTooltip),
            "hortus-agent-mt-combined",
            18,
            true,
        );
        let combined_mt_btn = combined_trigger.button;
        let combined_mt_label = combined_trigger.label;
        let combined_mt_popover = combined_trigger.popover;
        let combined_mt_search_entry = combined_trigger
            .search_entry
            .expect("combined model trigger is searchable");
        let combined_mt_scroll = combined_trigger.scroll;
        let combined_mt_menu_box = combined_trigger.menu_box;
        combined_mt_btn.set_visible(false);

        leading_controls.append(&model_btn);
        leading_controls.append(&thought_btn);
        leading_controls.append(&combined_mt_btn);

        // 右下动作组：[+ 附加上下文][权限菜单][发送/停止]。
        let right_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        right_actions.add_css_class("hortus-agent-composer-right-actions");
        right_actions.set_halign(gtk4::Align::End);
        right_actions.set_valign(gtk4::Align::Center);
        right_actions.set_hexpand(false);

        let attach_popover = gtk4::Popover::new();
        attach_popover.add_css_class("hortus-agent-composer-popover");
        attach_popover.set_autohide(true);
        attach_popover.set_has_arrow(true);
        attach_popover.set_position(gtk4::PositionType::Top);

        let attach_menu_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let attach_section = gtk4::Label::new(Some(tr(Key::AgentContextAttachTooltip)));
        attach_section.add_css_class("hortus-agent-popover-section");
        attach_section.set_xalign(0.0);
        attach_menu_box.append(&attach_section);

        let (add_note_btn, add_note_tag) = build_attach_menu_item(
            "text-x-generic-symbolic",
            tr(Key::AgentContextAddNoteBtn),
            tr(Key::AgentContextAddNoteTooltip),
        );
        let (add_selection_btn, _) = build_attach_menu_item(
            "edit-select-all-symbolic",
            tr(Key::AgentContextAddSelectionBtn),
            tr(Key::AgentContextAddSelectionTooltip),
        );
        attach_menu_box.append(&add_note_btn);
        attach_menu_box.append(&add_selection_btn);
        attach_popover.set_child(Some(&attach_menu_box));

        let attach_icon = gtk4::Image::from_icon_name("list-add-symbolic");
        attach_icon.set_pixel_size(12);
        attach_icon.set_halign(gtk4::Align::Center);
        attach_icon.set_valign(gtk4::Align::Center);

        let attach_btn = gtk4::MenuButton::builder()
            .child(&attach_icon)
            .tooltip_text(tr(Key::AgentContextAttachTooltip))
            .popover(&attach_popover)
            .valign(gtk4::Align::Center)
            .build();
        attach_btn.add_css_class("flat");
        attach_btn.add_css_class("hortus-agent-ctrl-flat-btn");
        attach_btn.add_css_class("hortus-agent-attach-btn");

        let perm_popover = gtk4::Popover::new();
        perm_popover.add_css_class("hortus-agent-composer-popover");
        perm_popover.set_autohide(true);
        perm_popover.set_has_arrow(true);
        perm_popover.set_position(gtk4::PositionType::Top);

        let perm_menu_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let perm_section = gtk4::Label::new(Some(tr(Key::AgentPanelPermSection)));
        perm_section.add_css_class("hortus-agent-popover-section");
        perm_section.set_xalign(0.0);
        perm_menu_box.append(&perm_section);

        let (perm_ask_btn, perm_ask_check) =
            build_checkable_popover_item(tr(Key::AgentPanelPermMenuAsk), true);
        let (perm_auto_btn, perm_auto_check) =
            build_checkable_popover_item(tr(Key::AgentPanelPermMenuAuto), false);
        let (perm_readonly_btn, perm_readonly_check) =
            build_checkable_popover_item(tr(Key::AgentPanelPermMenuReadOnly), false);
        perm_menu_box.append(&perm_ask_btn);
        perm_menu_box.append(&perm_auto_btn);
        perm_menu_box.append(&perm_readonly_btn);
        perm_popover.set_child(Some(&perm_menu_box));

        let perm_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        perm_row.set_valign(gtk4::Align::Center);
        perm_row.set_halign(gtk4::Align::Center);
        let perm_icon = crate::platform::icons::create_permission_shield_image();
        perm_icon.set_visible(false);
        let perm_label = gtk4::Label::new(Some(tr(Key::AgentPanelPermAsk)));
        perm_label.set_single_line_mode(true);
        perm_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        perm_label.set_width_chars(0);
        let perm_chevron = gtk4::Image::from_icon_name("pan-down-symbolic");
        perm_chevron.set_pixel_size(11);
        perm_chevron.add_css_class("hortus-agent-mt-chevron");
        perm_row.append(&perm_icon);
        perm_row.append(&perm_label);
        perm_row.append(&perm_chevron);

        let perm_btn = gtk4::MenuButton::builder()
            .child(&perm_row)
            .tooltip_text(tr(Key::AgentPanelPermTooltip))
            .popover(&perm_popover)
            .valign(gtk4::Align::Center)
            .build();
        perm_btn.add_css_class("flat");
        perm_btn.add_css_class("hortus-agent-ctrl-flat-btn");
        perm_btn.add_css_class("hortus-agent-perm-btn");

        let send_stop_btn = gtk4::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text(tr(Key::AgentPanelSendTooltip))
            .valign(gtk4::Align::Center)
            .build();
        send_stop_btn.add_css_class("hortus-agent-send-btn");
        send_stop_btn.add_css_class("hortus-agent-send-idle");

        right_actions.append(&attach_btn);
        right_actions.append(&perm_btn);
        right_actions.append(&send_stop_btn);

        controls_row.append(&leading_controls);
        controls_row.append(&right_actions);

        composer_card.append(&context_chips_flow);
        composer_card.append(&input_overlay);
        composer_card.append(&controls_row);
        composer.append(&composer_card);

        chat_page.append(&error_revealer);
        chat_page.append(&truncated_banner);
        chat_page.append(&scroll_overlay);
        chat_page.append(&composer);

        stack.add_named(&no_vault_page, Some("no_vault"));
        stack.add_named(&no_profile_page, Some("no_profile"));
        stack.add_named(&chat_page, Some("chat"));
        stack.set_visible_child_name("no_vault");

        root.append(&stack);

        let inner = Rc::new(AgentPanelInner {
            root,
            stack,
            profile_combo,
            status_box,
            status_dot,
            phase_hint,
            topbar_actions,
            more_btn,
            more_popover: more_popover.clone(),
            menu_changes_btn: menu_changes_btn.clone(),
            menu_settings_btn: menu_settings_btn.clone(),
            error_revealer,
            error_label,
            retry_err_btn: retry_err_btn.clone(),
            start_new_btn: start_new_btn.clone(),
            truncated_banner,
            scroll,
            messages_box,
            welcome_box,
            model_btn,
            model_label,
            model_popover,
            model_search_entry,
            model_scroll,
            model_menu_box,
            thought_btn,
            thought_label,
            thought_popover,
            thought_scroll,
            thought_menu_box,
            combined_mt_btn,
            combined_mt_label,
            combined_mt_popover,
            combined_mt_search_entry,
            combined_mt_scroll,
            combined_mt_menu_box,
            attach_btn,
            attach_popover: attach_popover.clone(),
            add_note_btn,
            add_note_tag,
            add_selection_btn,
            context_chips_flow,
            input_scroll,
            input_view,
            placeholder_label,
            ime_preediting: Cell::new(false),
            perm_btn,
            perm_icon,
            perm_label,
            perm_chevron,
            perm_popover: perm_popover.clone(),
            perm_ask_btn,
            perm_ask_check,
            perm_auto_btn,
            perm_auto_check,
            perm_readonly_btn,
            perm_readonly_check,
            send_stop_btn,
            history_btn,
            history_popover,
            auto_scroll: Cell::new(true),
            suppressing_scroll: Cell::new(false),
            scroll_pending: Cell::new(false),
            pending_breakpoint_width: Cell::new(0),
            breakpoint_sync_pending: Cell::new(false),
            state: RefCell::new(AgentPanelState::default()),
        });
        let panel = Self { inner };

        // 绑定所有控件信号（仅捕获 Weak，防止任何循环引用）。
        let weak_resume = Rc::downgrade(&panel.inner);
        panel
            .inner
            .history_popover
            .set_on_resume(Rc::new(move |rec| {
                if let Some(inner) = weak_resume.upgrade() {
                    (AgentPanel { inner }).resume_session(rec);
                }
            }));

        let weak_busy = Rc::downgrade(&panel.inner);
        let weak_current = Rc::downgrade(&panel.inner);
        let weak_win = Rc::downgrade(&panel.inner);
        let weak_adapters = Rc::downgrade(&panel.inner);
        let weak_renamed = Rc::downgrade(&panel.inner);
        let weak_deleted = Rc::downgrade(&panel.inner);
        panel
            .inner
            .history_popover
            .set_callbacks(HistoryPopoverCallbacks {
                active_busy_session_id: Some(Rc::new(move || {
                    let inner = weak_busy.upgrade()?;
                    let st = inner.state.borrow();
                    if st.phase.is_busy() {
                        st.active_local_session_id.clone()
                    } else {
                        None
                    }
                })),
                current_session_id: Some(Rc::new(move || {
                    let inner = weak_current.upgrade()?;
                    inner.state.borrow().active_local_session_id.clone()
                })),
                parent_window: Some(Rc::new(move || {
                    let inner = weak_win.upgrade()?;
                    inner
                        .state
                        .borrow()
                        .parent_window
                        .as_ref()
                        .and_then(glib::WeakRef::upgrade)
                })),
                available_adapters: Some(Rc::new(move || {
                    let Some(inner) = weak_adapters.upgrade() else {
                        return Vec::new();
                    };
                    inner
                        .state
                        .borrow()
                        .structured_profiles
                        .iter()
                        .filter_map(|p| {
                            p.adapter
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_ascii_lowercase)
                        })
                        .collect()
                })),
                on_renamed: Some(Rc::new(move |id, title| {
                    if let Some(inner) = weak_renamed.upgrade() {
                        (AgentPanel { inner })
                            .apply_renamed_current_session_title_if_needed(&id, title.as_deref());
                    }
                })),
                on_deleted: Some(Rc::new(move |deleted_ids| {
                    if let Some(inner) = weak_deleted.upgrade() {
                        let panel = AgentPanel { inner };
                        panel.reset_displayed_session_after_deletion(&deleted_ids);
                        panel.emit_changes_dirty();
                    }
                })),
            });

        let weak_prof = Rc::downgrade(&panel.inner);
        panel
            .inner
            .profile_combo
            .connect_selected_notify(move |dd| {
                let Some(inner) = weak_prof.upgrade() else {
                    return;
                };
                let panel = AgentPanel { inner };
                let mut st = panel.inner.state.borrow_mut();
                if st.suppress_profile_combo {
                    return;
                }
                if st.phase.has_active_turn() {
                    let idx = st
                        .structured_profiles
                        .iter()
                        .position(|p| Some(&p.id) == st.selected_profile_id.as_ref());
                    st.suppress_profile_combo = true;
                    drop(st);
                    if let Some(i) = idx {
                        dd.set_selected(i as u32);
                    }
                    panel.inner.state.borrow_mut().suppress_profile_combo = false;
                    return;
                }
                let Some(next) = st
                    .structured_profiles
                    .get(dd.selected() as usize)
                    .map(|p| p.id.clone())
                else {
                    return;
                };
                if st.selected_profile_id.as_ref() == Some(&next) {
                    return;
                }
                st.selected_profile_id = Some(next);
                drop(st);
                panel.profile_changed();
                panel.preconnect_if_needed();
            });
        let weak = Rc::downgrade(&panel.inner);
        start_new_btn.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                (AgentPanel { inner }).new_session();
            }
        });

        let weak_new = Rc::downgrade(&panel.inner);
        new_session_btn.connect_clicked(move |_| {
            if let Some(inner) = weak_new.upgrade() {
                (AgentPanel { inner }).new_session();
            }
        });

        let weak_chg = Rc::downgrade(&panel.inner);
        let pop_chg = more_popover.downgrade();
        menu_changes_btn.connect_clicked(move |_| {
            if let Some(pop) = pop_chg.upgrade() {
                pop.popdown();
            }
            if let Some(inner) = weak_chg.upgrade() {
                let cb = inner
                    .state
                    .borrow()
                    .callbacks
                    .as_ref()
                    .map(|c| Rc::clone(&c.on_open_changes));
                if let Some(cb) = cb {
                    cb();
                }
            }
        });

        let weak_menu_settings = Rc::downgrade(&panel.inner);
        let pop_settings = more_popover.downgrade();
        menu_settings_btn.connect_clicked(move |_| {
            if let Some(pop) = pop_settings.upgrade() {
                pop.popdown();
            }
            if let Some(inner) = weak_menu_settings.upgrade() {
                let cb = inner
                    .state
                    .borrow()
                    .callbacks
                    .as_ref()
                    .map(|c| Rc::clone(&c.on_open_settings));
                if let Some(cb) = cb {
                    cb();
                }
            }
        });

        let weak_settings = Rc::downgrade(&panel.inner);
        open_settings_btn.connect_clicked(move |_| {
            if let Some(inner) = weak_settings.upgrade() {
                let cb = inner
                    .state
                    .borrow()
                    .callbacks
                    .as_ref()
                    .map(|c| Rc::clone(&c.on_open_settings));
                if let Some(cb) = cb {
                    cb();
                }
            }
        });

        let weak_retry = Rc::downgrade(&panel.inner);
        retry_err_btn.connect_clicked(move |_| {
            if let Some(inner) = weak_retry.upgrade() {
                (AgentPanel { inner }).retry_connection();
            }
        });

        let weak_dismiss = Rc::downgrade(&panel.inner);
        dismiss_err_btn.connect_clicked(move |_| {
            if let Some(inner) = weak_dismiss.upgrade() {
                (AgentPanel { inner }).clear_error_banner();
            }
        });

        let weak_btn = Rc::downgrade(&panel.inner);
        panel.inner.send_stop_btn.connect_clicked(move |_| {
            let Some(inner) = weak_btn.upgrade() else {
                return;
            };
            let this = AgentPanel { inner };
            if this.phase().is_busy() {
                this.stop_or_cancel();
            } else {
                this.submit_from_composer();
            }
        });

        let weak_attach_show = Rc::downgrade(&panel.inner);
        panel.inner.attach_popover.connect_show(move |_| {
            if let Some(inner) = weak_attach_show.upgrade() {
                (AgentPanel { inner }).refresh_attach_popover_tags();
            }
        });

        {
            let weak_filter = Rc::downgrade(&panel.inner);
            panel
                .inner
                .model_search_entry
                .connect_changed(move |entry| {
                    if let Some(inner) = weak_filter.upgrade() {
                        let query = entry.text().to_string();
                        (AgentPanel { inner }).apply_model_popover_filter(false, &query);
                    }
                });
            let pop_stop = panel.inner.model_popover.downgrade();
            panel
                .inner
                .model_search_entry
                .connect_stop_search(move |_| {
                    if let Some(pop) = pop_stop.upgrade() {
                        pop.popdown();
                    }
                });
            let weak_show = Rc::downgrade(&panel.inner);
            panel.inner.model_popover.connect_show(move |_| {
                if let Some(inner) = weak_show.upgrade() {
                    (AgentPanel { inner }).on_model_popover_show(false);
                }
            });
        }

        {
            let weak_filter = Rc::downgrade(&panel.inner);
            panel
                .inner
                .combined_mt_search_entry
                .connect_changed(move |entry| {
                    if let Some(inner) = weak_filter.upgrade() {
                        let query = entry.text().to_string();
                        (AgentPanel { inner }).apply_model_popover_filter(true, &query);
                    }
                });
            let pop_stop = panel.inner.combined_mt_popover.downgrade();
            panel
                .inner
                .combined_mt_search_entry
                .connect_stop_search(move |_| {
                    if let Some(pop) = pop_stop.upgrade() {
                        pop.popdown();
                    }
                });
            let weak_show = Rc::downgrade(&panel.inner);
            panel.inner.combined_mt_popover.connect_show(move |_| {
                if let Some(inner) = weak_show.upgrade() {
                    (AgentPanel { inner }).on_model_popover_show(true);
                }
            });
        }

        {
            let scroll_weak = panel.inner.thought_scroll.downgrade();
            panel.inner.thought_popover.connect_show(move |_| {
                if let Some(scroll) = scroll_weak.upgrade() {
                    let adj = scroll.vadjustment();
                    adj.set_value(adj.lower());
                }
            });
        }

        let weak_add_note = Rc::downgrade(&panel.inner);
        let pop_add_note = panel.inner.attach_popover.downgrade();
        panel.inner.add_note_btn.connect_clicked(move |_| {
            if let Some(pop) = pop_add_note.upgrade() {
                pop.popdown();
            }
            if let Some(inner) = weak_add_note.upgrade() {
                let _ = (AgentPanel { inner }).attach_active_note_from_window();
            }
        });

        let weak_add_sel = Rc::downgrade(&panel.inner);
        let pop_add_sel = panel.inner.attach_popover.downgrade();
        panel.inner.add_selection_btn.connect_clicked(move |_| {
            if let Some(pop) = pop_add_sel.upgrade() {
                pop.popdown();
            }
            if let Some(inner) = weak_add_sel.upgrade() {
                let _ = (AgentPanel { inner }).attach_active_selection_from_window();
            }
        });

        for (btn, mode) in [
            (&panel.inner.perm_ask_btn, PermissionMode::Interactive),
            (&panel.inner.perm_auto_btn, PermissionMode::AutoApprove),
            (&panel.inner.perm_readonly_btn, PermissionMode::ReadOnly),
        ] {
            let weak_perm = Rc::downgrade(&panel.inner);
            let pop_perm = panel.inner.perm_popover.downgrade();
            btn.connect_clicked(move |_| {
                if let Some(pop) = pop_perm.upgrade() {
                    pop.popdown();
                }
                if let Some(inner) = weak_perm.upgrade() {
                    (AgentPanel { inner }).set_permission_mode(mode);
                }
            });
        }

        // 智能吸底：用户向上滚动暂停自动贴底，滚回底部（24px 内）自动恢复；内容增高时保持贴底。
        let vadj = panel.inner.scroll.vadjustment();
        let weak_scroll = Rc::downgrade(&panel.inner);
        vadj.connect_value_changed(move |adj| {
            let Some(inner) = weak_scroll.upgrade() else {
                return;
            };
            if inner.suppressing_scroll.get() {
                return;
            }
            let at_bottom = adj.value() + adj.page_size() >= adj.upper() - 24.0;
            inner.auto_scroll.set(at_bottom);
        });
        let weak_upper = Rc::downgrade(&panel.inner);
        vadj.connect_upper_notify(move |_| {
            if let Some(inner) = weak_upper.upgrade() {
                (AgentPanel { inner }).scroll_to_bottom_if_sticky();
            }
        });
        let weak_page = Rc::downgrade(&panel.inner);
        vadj.connect_page_size_notify(move |_| {
            if let Some(inner) = weak_page.upgrade() {
                (AgentPanel { inner }).scroll_to_bottom_if_sticky();
            }
        });

        // IME 安全 Enter 发送 / Shift+Enter 换行（绝不拦截 Ctrl+Enter / Alt+Enter / Super+Enter），
        // 同时实时同步占位提示文案与发送按钮视觉强调态。
        {
            let weak_buf = Rc::downgrade(&panel.inner);
            panel.inner.input_view.buffer().connect_changed(move |_| {
                if let Some(inner) = weak_buf.upgrade() {
                    (AgentPanel { inner }).sync_composer_input_state();
                }
            });
        }
        {
            let weak_ime = Rc::downgrade(&panel.inner);
            panel
                .inner
                .input_view
                .connect_preedit_changed(move |_, preedit| {
                    if let Some(inner) = weak_ime.upgrade() {
                        inner.ime_preediting.set(!preedit.is_empty());
                        (AgentPanel { inner }).sync_composer_input_state();
                    }
                });
        }

        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak_key = Rc::downgrade(&panel.inner);
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            let Some(inner) = weak_key.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if is_unmodified_escape(key, mods) {
                return (AgentPanel { inner }).handle_input_escape_key(key, mods);
            }
            if !matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) {
                return glib::Propagation::Proceed;
            }
            if inner.ime_preediting.get() {
                return glib::Propagation::Proceed;
            }
            let block_mods = gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK;
            if mods.intersects(block_mods) {
                return glib::Propagation::Proceed;
            }
            (AgentPanel { inner }).submit_from_composer();
            glib::Propagation::Stop
        });
        panel.inner.input_view.add_controller(key_ctrl);

        // 宽度缩放探测：在 size_allocate 之后的下一空闲帧刷新底栏窄栏断点（<= 250px / <= 300px），
        // 避免在 allocate 回调内同步改显隐触发 GTK measure 告警，同时防抖重排已渲染富消息卡片。
        {
            let weak_resize = Rc::downgrade(&panel.inner);
            width_probe.connect_resize(move |_, width, _| {
                if width <= 0 {
                    return;
                }
                let Some(inner) = weak_resize.upgrade() else {
                    return;
                };
                inner.pending_breakpoint_width.set(width);
                if !inner.breakpoint_sync_pending.replace(true) {
                    let weak_bp = Rc::downgrade(&inner);
                    glib::idle_add_local_once(move || {
                        let Some(inner) = weak_bp.upgrade() else {
                            return;
                        };
                        inner.breakpoint_sync_pending.set(false);
                        let w = inner.pending_breakpoint_width.get();
                        if w > 0 {
                            (AgentPanel { inner }).apply_composer_breakpoints(w);
                        }
                    });
                }
                {
                    let mut st = inner.state.borrow_mut();
                    if (width - st.last_panel_width).abs() < 6 {
                        return;
                    }
                    st.last_panel_width = width;
                    if let Some(old) = st.resize_relayout_source.take() {
                        old.remove();
                    }
                }
                let weak_timer = Rc::downgrade(&inner);
                let src = glib::timeout_add_local_once(Duration::from_millis(45), move || {
                    let Some(inner) = weak_timer.upgrade() else {
                        return;
                    };
                    inner.state.borrow_mut().resize_relayout_source = None;
                    let panel_w = inner.scroll.width().max(width);
                    (AgentPanel { inner }).relayout_rendered_cards(panel_w);
                });
                inner.state.borrow_mut().resize_relayout_source = Some(src);
            });
        }

        // 浅/深色、高对比度与强调色热同步（句柄在 teardown 时显式断开，避免全局对象悬垂监听）。
        {
            let style_mgr = adw::StyleManager::default();
            let weak_dark = Rc::downgrade(&panel.inner);
            let h_dark = style_mgr.connect_dark_notify(move |_| {
                if let Some(inner) = weak_dark.upgrade() {
                    (AgentPanel { inner }).apply_theme(ThemeContext::current());
                }
            });
            let weak_hc = Rc::downgrade(&panel.inner);
            let h_hc = style_mgr.connect_high_contrast_notify(move |_| {
                if let Some(inner) = weak_hc.upgrade() {
                    (AgentPanel { inner }).apply_theme(ThemeContext::current());
                }
            });
            let weak_accent = Rc::downgrade(&panel.inner);
            let h_accent = style_mgr.connect_accent_color_rgba_notify(move |_| {
                if let Some(inner) = weak_accent.upgrade() {
                    (AgentPanel { inner }).apply_theme(ThemeContext::current());
                }
            });
            panel
                .inner
                .state
                .borrow_mut()
                .style_handlers
                .extend([h_dark, h_hc, h_accent]);
        }

        panel.sync_controls_ui();
        panel.sync_permission_ui();
        panel
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.inner.root
    }

    pub fn set_callbacks(&self, callbacks: AgentPanelCallbacks) {
        self.inner.state.borrow_mut().callbacks = Some(callbacks);
    }

    #[cfg(test)]
    pub fn set_runtime_factory(&self, factory: Arc<dyn RuntimeFactory>) {
        let mut st = self.inner.state.borrow_mut();
        st.runtime_factory = factory;
        st.is_process_runtime_factory = false;
    }

    #[cfg(test)]
    pub fn set_auto_preconnect_enabled(&self, enabled: bool) {
        self.inner.state.borrow_mut().auto_preconnect_enabled = enabled;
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
        self.sync_stack_page();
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

    pub fn set_profiles(&self, profiles: Vec<AgentProfile>, default_profile: Option<String>) {
        if self.has_active_turn() {
            self.inner.state.borrow_mut().deferred_profiles = Some((profiles, default_profile));
            return;
        }
        let filtered: Vec<AgentProfile> =
            profiles.into_iter().filter(is_structured_profile).collect();
        let (selected_idx, should_reset_idle_session) = {
            let mut st = self.inner.state.borrow_mut();
            let prev_selected = st
                .selected_profile_id
                .as_deref()
                .and_then(|id| st.structured_profiles.iter().find(|p| p.id == id))
                .cloned();
            st.structured_profiles = filtered;
            let keep = st
                .selected_profile_id
                .as_deref()
                .and_then(|cur| st.structured_profiles.iter().position(|p| p.id == cur));
            let idx = keep
                .or_else(|| {
                    default_profile
                        .as_deref()
                        .and_then(|def| st.structured_profiles.iter().position(|p| p.id == def))
                })
                .or_else(|| (!st.structured_profiles.is_empty()).then_some(0));
            let next_selected = idx.and_then(|i| st.structured_profiles.get(i)).cloned();
            st.selected_profile_id = next_selected.as_ref().map(|p| p.id.clone());
            st.suppress_profile_combo = true;
            (idx, prev_selected != next_selected)
        };

        let (labels, profile_names): (Vec<String>, HashMap<String, String>) = {
            let st = self.inner.state.borrow();
            let mut names = HashMap::with_capacity(st.structured_profiles.len());
            let mut list = Vec::with_capacity(st.structured_profiles.len());
            for p in &st.structured_profiles {
                let display = if p.name.trim().is_empty() {
                    p.id.clone()
                } else {
                    p.name.clone()
                };
                names.insert(p.id.clone(), display.clone());
                list.push(display);
            }
            (list, names)
        };
        self.inner.history_popover.set_profile_names(profile_names);
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let model = gtk4::StringList::new(&refs);
        self.inner.profile_combo.set_model(Some(&model));
        if let Some(idx) = selected_idx {
            self.inner.profile_combo.set_selected(idx as u32);
        }
        self.inner.state.borrow_mut().suppress_profile_combo = false;
        self.sync_controls_ui();
        self.sync_stack_page();
        if should_reset_idle_session {
            self.profile_changed();
        }
        if self.inner.root.is_mapped() {
            self.preconnect_if_needed();
        }
    }

    fn profile_changed(&self) {
        self.persist_active_transcript();
        self.detach_client();
        self.clear_error_banner();
        let bound = {
            let mut st = self.inner.state.borrow_mut();
            let bound = st.active_local_session_id.is_some();
            st.phase = if bound {
                PanelSessionPhase::Exited
            } else {
                PanelSessionPhase::Idle
            };
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            bound
        };
        if bound && !self.can_resume() {
            let st = self.inner.state.borrow();
            let missing = !st.structured_profiles.iter().any(|profile| {
                Some(&profile.id) == st.active_session_profile_id.as_ref()
                    && parse_profile_adapter(profile.adapter.as_deref()) == st.active_adapter
            });
            drop(st);
            self.show_resume_block(tr(if missing {
                Key::AgentErrProfileMissing
            } else {
                Key::AgentErrResumeUnavailable
            }));
        }
        self.sync_phase_ui();
    }

    /// 面板可见时按需后台预连接当前选中配置档（0 快照、失败后不自动死循环重试）。
    pub fn preconnect_if_needed(&self) {
        if self.inner.stack.visible_child_name().as_deref() != Some("chat") {
            return;
        }
        let profile = {
            let st = self.inner.state.borrow();
            if !st.auto_preconnect_enabled {
                return;
            }
            #[cfg(test)]
            if st.is_process_runtime_factory && !st.allow_process_preconnect_in_test {
                return;
            }
            if st.core.is_none() || st.vault_root.is_none() {
                return;
            }
            if st.active_client.is_some() || st.phase != PanelSessionPhase::Idle {
                return;
            }
            st.selected_profile_id
                .as_deref()
                .and_then(|id| st.structured_profiles.iter().find(|p| p.id == id))
                .or_else(|| st.structured_profiles.first())
                .cloned()
        };
        let Some(profile) = profile else {
            return;
        };
        self.start_session_actor(profile, SessionStartMode::Preconnect);
    }

    pub fn focus_input(&self) {
        if self.inner.stack.visible_child_name().as_deref() == Some("chat") {
            self.inner.input_view.grab_focus();
        }
    }

    /// 切换文件夹前主动关闭活跃会话并清空当前对话状态，避免跨库写入或线程泄漏。
    pub fn reset_for_vault_switch(&self) {
        self.persist_active_transcript();
        self.close_active_session_internal();
        {
            let mut st = self.inner.state.borrow_mut();
            st.vault_root = None;
            st.handle = None;
            if let Some(src) = st.resize_relayout_source.take() {
                src.remove();
            }
            st.phase = PanelSessionPhase::Idle;
            st.active_local_session_id = None;
            st.active_session_title = None;
            st.preconnected_handle_live = false;
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            st.turn_usage = None;
            st.pending_first_turn_draft = None;
            st.last_error = None;
        }
        self.clear_conversation_cards();
        self.clear_context_chips();
        self.clear_error_banner();
        self.popdown_all_popovers();
        self.inner.history_popover.clear_for_vault_switch();
        self.sync_phase_ui();
        self.sync_stack_page();
    }

    /// 窗口关闭/销毁时非阻塞终止后台会话线程并解除全部回调与引用环。
    pub fn teardown(&self) {
        self.persist_active_transcript();
        self.close_active_session_internal();
        let (handlers, resize_src) = {
            let mut st = self.inner.state.borrow_mut();
            (
                std::mem::take(&mut st.style_handlers),
                st.resize_relayout_source.take(),
            )
        };
        if let Some(src) = resize_src {
            src.remove();
        }
        if !handlers.is_empty() {
            let style_mgr = adw::StyleManager::default();
            for id in handlers {
                style_mgr.disconnect(id);
            }
        }
        self.clear_conversation_cards();
        self.clear_context_chips();
        self.popdown_all_popovers();
        clear_box(&self.inner.model_menu_box);
        clear_box(&self.inner.thought_menu_box);
        clear_box(&self.inner.combined_mt_menu_box);
        self.inner.history_popover.teardown();
        let mut st = self.inner.state.borrow_mut();
        st.callbacks = None;
        st.core = None;
        if let Some(handle) = st.persistence.take() {
            // 最后一个句柄会等待队列排空，移到后台释放。
            gtk4::gio::spawn_blocking(move || drop(handle));
        }
        st.vault_root = None;
        st.handle = None;
        st.diagram_engine = None;
        st.math_service = None;
        st.parent_window = None;
        st.active_local_session_id = None;
        st.active_session_title = None;
        st.preconnected_handle_live = false;
        st.session_controls = SessionControls::default();
        st.last_rendered_controls = None;
        st.model_menu_entries.clear();
        st.model_empty_label = None;
        st.combined_model_menu_entries.clear();
        st.combined_model_empty_label = None;
        st.pending_first_turn_draft = None;
        st.phase = PanelSessionPhase::Idle;
    }

    fn popdown_all_popovers(&self) {
        self.inner.more_popover.popdown();
        self.inner.model_popover.popdown();
        self.inner.thought_popover.popdown();
        self.inner.combined_mt_popover.popdown();
        self.inner.attach_popover.popdown();
        self.inner.perm_popover.popdown();
    }

    pub fn new_session(&self) {
        self.persist_active_transcript();
        self.close_active_session_internal();
        self.clear_conversation_cards();
        self.clear_context_chips();
        self.clear_error_banner();
        {
            let mut st = self.inner.state.borrow_mut();
            st.phase = PanelSessionPhase::Idle;
            st.active_local_session_id = None;
            st.active_session_title = None;
            st.preconnected_handle_live = false;
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            st.turn_usage = None;
            st.pending_first_turn_draft = None;
            st.last_error = None;
        }
        self.sync_stack_page();
        self.sync_phase_ui();
        if self.inner.stack.visible_child_name().as_deref() == Some("chat") {
            self.preconnect_if_needed();
        }
    }

    /// 重命名当前展示的历史会话时同步更新内存中的会话标题。
    pub fn apply_renamed_current_session_title_if_needed(&self, id: &str, title: Option<&str>) {
        let mut st = self.inner.state.borrow_mut();
        if st.active_local_session_id.as_deref() == Some(id) {
            st.active_session_title = title
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }

    /// 删除的会话若包含当前面板正在展示的已结束会话，则干净复位至空闲态且不留悬空引用。
    pub fn reset_displayed_session_after_deletion(&self, deleted_ids: &[String]) {
        let should_reset = {
            let st = self.inner.state.borrow();
            !st.phase.is_busy()
                && st
                    .active_local_session_id
                    .as_deref()
                    .is_some_and(|cur| deleted_ids.iter().any(|id| id == cur))
        };
        if !should_reset {
            return;
        }
        self.close_active_session_internal();
        self.clear_conversation_cards();
        self.clear_context_chips();
        self.clear_error_banner();
        {
            let mut st = self.inner.state.borrow_mut();
            st.phase = PanelSessionPhase::Idle;
            st.active_session_title = None;
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            st.turn_usage = None;
            st.pending_first_turn_draft = None;
            st.last_error = None;
        }
        self.sync_stack_page();
        self.sync_phase_ui();
    }

    pub fn phase(&self) -> PanelSessionPhase {
        self.inner.state.borrow().phase
    }

    pub fn has_active_turn(&self) -> bool {
        self.phase().has_active_turn()
    }

    pub fn can_cancel_with_escape(&self) -> bool {
        self.phase().can_cancel_with_escape()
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

    pub fn set_permission_mode(&self, mode: PermissionMode) {
        let Some(profile) = self.selected_profile() else {
            self.inner.state.borrow_mut().selected_permission_mode = mode;
            self.sync_permission_ui();
            return;
        };
        let can_resume = self.can_resume();
        let mut st = self.inner.state.borrow_mut();
        if mode == st.selected_permission_mode || st.pending_permission {
            return;
        }
        let rebuild = mode == PermissionMode::ReadOnly
            || st.selected_permission_mode == PermissionMode::ReadOnly;
        if rebuild
            && matches!(
                st.phase,
                PanelSessionPhase::Running
                    | PanelSessionPhase::AwaitingApproval
                    | PanelSessionPhase::Cancelling
            )
        {
            drop(st);
            self.show_error_banner(tr(Key::AgentStopBeforePermission));
            return;
        }
        if mode == PermissionMode::ReadOnly
            && parse_profile_adapter(profile.adapter.as_deref()) == Some(hortus_agent::Adapter::Acp)
        {
            drop(st);
            self.show_error_banner(tr(Key::AgentErrUnsupportedReadOnly));
            return;
        }
        if rebuild && st.active_local_session_id.is_some() && !can_resume {
            drop(st);
            self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
            return;
        }
        if !rebuild && let Some(client) = st.active_client.as_ref() {
            if !client.set_permission_mode(mode) {
                drop(st);
                self.show_error_banner(tr(Key::AgentErrTransportClosed));
                return;
            }
            st.pending_permission = true;
            drop(st);
            self.sync_phase_ui();
            return;
        }
        st.selected_permission_mode = mode;
        let has_client = st.active_client.is_some();
        let snapshotting = st.snapshot_cancel_flag.is_some();
        let prepared = st.prepared_local_id.clone();
        let title = st.active_session_title.clone();
        let bound = st.active_local_session_id.is_some();
        drop(st);
        self.sync_permission_ui();
        if !has_client {
            return;
        }
        if snapshotting {
            self.detach_client();
        } else if bound {
            self.resume_bound(profile, false);
        } else if let Some(local_id) = prepared {
            self.start_session_actor(profile, SessionStartMode::Start { local_id, title });
        } else {
            self.start_session_actor(profile, SessionStartMode::Preconnect);
        }
    }

    fn apply_composer_breakpoints(&self, width: i32) {
        let narrow_merge = width > 0 && width <= NARROW_MERGE_CONTROLS_WIDTH;
        let compact_perm = width > 0 && width <= COMPACT_PERMISSION_WIDTH;
        let (controls_changed, perm_changed) = {
            let mut st = self.inner.state.borrow_mut();
            let c_changed = st.narrow_merge_controls != narrow_merge;
            let p_changed = st.compact_perm_button != compact_perm;
            st.narrow_merge_controls = narrow_merge;
            st.compact_perm_button = compact_perm;
            (c_changed, p_changed)
        };
        if controls_changed {
            self.sync_controls_ui();
        }
        if perm_changed {
            self.sync_permission_ui();
        }
    }

    fn sync_permission_ui(&self) {
        let (mode, compact) = {
            let st = self.inner.state.borrow();
            (st.selected_permission_mode, st.compact_perm_button)
        };
        let (short_label, menu_label) = match mode {
            PermissionMode::Interactive => {
                (tr(Key::AgentPanelPermAsk), tr(Key::AgentPanelPermMenuAsk))
            }
            PermissionMode::AutoApprove => {
                (tr(Key::AgentPanelPermAuto), tr(Key::AgentPanelPermMenuAuto))
            }
            PermissionMode::ReadOnly => (
                tr(Key::AgentPanelPermReadOnly),
                tr(Key::AgentPanelPermMenuReadOnly),
            ),
        };
        self.inner.perm_icon.set_visible(compact);
        self.inner.perm_label.set_text(short_label);
        self.inner.perm_label.set_visible(!compact);
        self.inner.perm_chevron.set_visible(!compact);
        if compact {
            self.inner
                .perm_btn
                .add_css_class("hortus-agent-perm-compact");
        } else {
            self.inner
                .perm_btn
                .remove_css_class("hortus-agent-perm-compact");
        }
        self.inner
            .perm_btn
            .remove_css_class("hortus-agent-perm-auto");
        self.inner
            .perm_btn
            .remove_css_class("hortus-agent-perm-readonly");
        match mode {
            PermissionMode::Interactive => {}
            PermissionMode::AutoApprove => {
                self.inner.perm_btn.add_css_class("hortus-agent-perm-auto");
            }
            PermissionMode::ReadOnly => {
                self.inner
                    .perm_btn
                    .add_css_class("hortus-agent-perm-readonly");
            }
        }
        self.inner.perm_btn.set_tooltip_text(Some(&format!(
            "{} · {menu_label}",
            tr(Key::AgentPanelPermTooltip)
        )));
        self.inner
            .perm_ask_check
            .set_opacity(if mode == PermissionMode::Interactive {
                1.0
            } else {
                0.0
            });
        self.inner
            .perm_auto_check
            .set_opacity(if mode == PermissionMode::AutoApprove {
                1.0
            } else {
                0.0
            });
        self.inner
            .perm_readonly_check
            .set_opacity(if mode == PermissionMode::ReadOnly {
                1.0
            } else {
                0.0
            });
    }

    fn refresh_attach_popover_tags(&self) {
        let active_note = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_query_active_note))
            .and_then(|cb| cb());
        if let Some(relpath) = active_note {
            let short = std::path::Path::new(&relpath)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&relpath);
            self.inner.add_note_tag.set_text(short);
            self.inner.add_note_tag.set_visible(true);
        } else {
            self.inner.add_note_tag.set_text("");
            self.inner.add_note_tag.set_visible(false);
        }
    }

    pub fn request_set_model(&self, model_id: String) {
        self.change_control(model_id, true, true);
    }

    pub fn request_set_thought_level(&self, level_id: String) {
        self.change_control(level_id, false, true);
    }

    fn change_control(&self, id: String, model: bool, user: bool) {
        let mut st = self.inner.state.borrow_mut();
        if st.controls_busy || (user && st.phase != PanelSessionPhase::Ready) {
            drop(st);
            self.show_error_banner(tr(Key::AgentErrTurnBusy));
            return;
        }
        if user {
            st.restore = AgentChoices::default();
        }
        let sent = st.active_client.as_ref().is_some_and(|c| {
            if model {
                c.set_model(id)
            } else {
                c.set_thought_level(id)
            }
        });
        if !sent {
            drop(st);
            self.show_error_banner(tr(Key::AgentErrTransportClosed));
            return;
        }
        st.controls_busy = true;
        st.remember_control = user;
        drop(st);
        self.sync_controls_ui();
    }

    fn restore_controls(&self) {
        let mut st = self.inner.state.borrow_mut();
        if !st.protocol_ready
            || st.controls_busy
            || !matches!(
                st.phase,
                PanelSessionPhase::Ready | PanelSessionPhase::Connecting
            )
        {
            return;
        }
        if let Some(id) = st.restore.model.clone() {
            if st.session_controls.models.is_empty() {
                return;
            }
            st.restore.model = None;
            if !st.session_controls.models.iter().any(|m| m.id == id) {
                st.restore.thought = None;
                return;
            }
            if st.session_controls.current_model_id.as_ref() != Some(&id) {
                drop(st);
                self.change_control(id, true, false);
                return;
            }
        }
        // 模型列表和思考档可能分帧到达。未收到档位时保留待恢复值。
        if !st.session_controls.thought_levels.is_empty()
            && let Some(id) = st.restore.thought.take()
            && st.session_controls.current_thought_level_id.as_ref() != Some(&id)
            && st
                .session_controls
                .thought_levels
                .iter()
                .any(|t| t.id == id)
        {
            drop(st);
            self.change_control(id, false, false);
        }
    }

    fn sync_controls_ui(&self) {
        let (phase, controls, session_model, narrow_merge) = {
            let st = self.inner.state.borrow();
            (
                st.phase,
                st.session_controls.clone(),
                st.session_model
                    .as_ref()
                    .map(|m| m.0.trim().to_string())
                    .filter(|s| !s.is_empty()),
                st.narrow_merge_controls,
            )
        };
        let model_display = resolve_current_model_display(&controls, session_model.as_deref());
        let enabled = phase == PanelSessionPhase::Ready && !self.inner.state.borrow().controls_busy;
        let has_thoughts = !controls.thought_levels.is_empty();
        self.inner.profile_combo.set_sensitive(
            !self.inner.state.borrow().structured_profiles.is_empty()
                && !phase.is_busy()
                && !matches!(phase, PanelSessionPhase::Failed | PanelSessionPhase::Exited)
                && !self.inner.state.borrow().controls_busy,
        );
        let thought_display = if has_thoughts {
            resolve_current_thought_display(&controls)
        } else {
            None
        };
        let is_connecting = matches!(
            phase,
            PanelSessionPhase::Preconnecting
                | PanelSessionPhase::Connecting
                | PanelSessionPhase::Snapshotting
        );

        let (model_text, model_muted, model_tip) = if let Some(ref name) = model_display {
            (
                name.clone(),
                false,
                format!("{} · {name}", tr(Key::AgentControlSwitchModelTooltip)),
            )
        } else if is_connecting {
            (
                tr(Key::AgentPanelStatusConnecting).to_string(),
                true,
                tr(Key::AgentPanelStatusConnecting).to_string(),
            )
        } else {
            (
                tr(Key::AgentControlModelLabel).to_string(),
                true,
                tr(Key::AgentControlSwitchModelTooltip).to_string(),
            )
        };

        self.inner.model_label.set_text(&model_text);
        self.inner.model_btn.set_tooltip_text(Some(&model_tip));
        if model_muted {
            self.inner.model_btn.add_css_class("hortus-agent-mt-muted");
        } else {
            self.inner
                .model_btn
                .remove_css_class("hortus-agent-mt-muted");
        }
        self.inner
            .model_btn
            .set_sensitive(enabled && !controls.models.is_empty());

        if let Some(ref thought) = thought_display {
            self.inner.thought_label.set_text(thought);
            self.inner.thought_btn.set_tooltip_text(Some(&format!(
                "{} · {thought}",
                tr(Key::AgentControlSwitchThoughtTooltip)
            )));
            self.inner.thought_btn.set_sensitive(enabled);
        } else {
            self.inner.thought_label.set_text(if has_thoughts {
                tr(Key::AgentControlThoughtLabel)
            } else {
                ""
            });
            self.inner
                .thought_btn
                .set_tooltip_text(Some(tr(Key::AgentControlSwitchThoughtTooltip)));
            self.inner
                .thought_btn
                .set_sensitive(enabled && has_thoughts);
        }

        let combined_text = match (&model_display, &thought_display) {
            (Some(m), Some(t)) if !t.is_empty() => format!("{m} · {t}"),
            _ => model_text.clone(),
        };
        self.inner.combined_mt_label.set_text(&combined_text);
        if model_muted && !has_thoughts {
            self.inner
                .combined_mt_btn
                .add_css_class("hortus-agent-mt-muted");
        } else {
            self.inner
                .combined_mt_btn
                .remove_css_class("hortus-agent-mt-muted");
        }
        self.inner
            .combined_mt_btn
            .set_sensitive(enabled && (!controls.models.is_empty() || has_thoughts));
        let combined_tip = if let Some(ref m) = model_display {
            if let Some(ref t) = thought_display {
                format!("{} · {m} · {t}", tr(Key::AgentControlCombinedTooltip))
            } else {
                format!("{} · {m}", tr(Key::AgentControlCombinedTooltip))
            }
        } else {
            tr(Key::AgentControlCombinedTooltip).to_string()
        };
        self.inner
            .combined_mt_btn
            .set_tooltip_text(Some(&combined_tip));

        if narrow_merge {
            self.inner.model_btn.set_visible(false);
            self.inner.thought_btn.set_visible(false);
            self.inner.combined_mt_btn.set_visible(true);
        } else {
            self.inner.model_btn.set_visible(true);
            self.inner.thought_btn.set_visible(has_thoughts);
            self.inner.combined_mt_btn.set_visible(false);
        }

        let should_rebuild = {
            let st = self.inner.state.borrow();
            st.last_rendered_controls.as_ref() != Some(&controls)
        };
        if should_rebuild {
            self.rebuild_control_popovers(&controls);
            self.inner.state.borrow_mut().last_rendered_controls = Some(controls);
        }
    }

    fn rebuild_control_popovers(&self, controls: &SessionControls) {
        let label_counts = count_duplicate_model_labels(&controls.models);
        let mut model_entries = Vec::with_capacity(controls.models.len());

        clear_box(&self.inner.model_menu_box);
        let model_hdr = gtk4::Label::new(Some(tr(Key::AgentControlModelLabel)));
        model_hdr.add_css_class("hortus-agent-popover-section");
        model_hdr.set_xalign(0.0);
        self.inner.model_menu_box.append(&model_hdr);
        for opt in &controls.models {
            let label = model_option_label(opt);
            let selected = controls.current_model_id.as_deref() == Some(opt.id.as_str());
            let provider_tag = if label_counts.get(label).copied().unwrap_or(0) > 1 {
                model_provider_prefix(&opt.id)
            } else {
                None
            };
            let tooltip = {
                let id_trimmed = opt.id.trim();
                if id_trimmed.is_empty() {
                    label
                } else {
                    id_trimmed
                }
            };
            let (btn, _) = build_checkable_popover_item_with_meta(
                label,
                provider_tag,
                Some(tooltip),
                selected,
            );
            let weak = Rc::downgrade(&self.inner);
            let pop_weak = self.inner.model_popover.downgrade();
            let target_id = opt.id.clone();
            btn.connect_clicked(move |_| {
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                if let Some(inner) = weak.upgrade() {
                    (AgentPanel { inner }).request_set_model(target_id.clone());
                }
            });
            self.inner.model_menu_box.append(&btn);
            model_entries.push(ModelMenuEntry {
                button: btn,
                name_lower: label.to_lowercase(),
                id_lower: opt.id.trim().to_lowercase(),
                selected,
            });
        }
        let model_empty_label = if !controls.models.is_empty() {
            let empty = build_popover_empty_label(tr(Key::AgentControlNoMatchingModels));
            self.inner.model_menu_box.append(&empty);
            Some(empty)
        } else {
            None
        };

        clear_box(&self.inner.thought_menu_box);
        let thought_hdr = gtk4::Label::new(Some(tr(Key::AgentControlThoughtLabel)));
        thought_hdr.add_css_class("hortus-agent-popover-section");
        thought_hdr.set_xalign(0.0);
        self.inner.thought_menu_box.append(&thought_hdr);
        for opt in &controls.thought_levels {
            // 100% 透传引擎原始思考档位名，绝不私自翻译或硬编码映射。
            let label = raw_thought_level_label(opt);
            let selected = controls.current_thought_level_id.as_deref() == Some(opt.id.as_str());
            let (btn, _) = build_checkable_popover_item(label, selected);
            let weak = Rc::downgrade(&self.inner);
            let pop_weak = self.inner.thought_popover.downgrade();
            let target_id = opt.id.clone();
            btn.connect_clicked(move |_| {
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                if let Some(inner) = weak.upgrade() {
                    (AgentPanel { inner }).request_set_thought_level(target_id.clone());
                }
            });
            self.inner.thought_menu_box.append(&btn);
        }

        let mut combined_model_entries = Vec::with_capacity(controls.models.len());
        let mut combined_model_empty_label = None;
        clear_box(&self.inner.combined_mt_menu_box);
        if !controls.models.is_empty() {
            let hdr = gtk4::Label::new(Some(tr(Key::AgentControlModelLabel)));
            hdr.add_css_class("hortus-agent-popover-section");
            hdr.set_xalign(0.0);
            self.inner.combined_mt_menu_box.append(&hdr);
            for opt in &controls.models {
                let label = model_option_label(opt);
                let selected = controls.current_model_id.as_deref() == Some(opt.id.as_str());
                let provider_tag = if label_counts.get(label).copied().unwrap_or(0) > 1 {
                    model_provider_prefix(&opt.id)
                } else {
                    None
                };
                let tooltip = {
                    let id_trimmed = opt.id.trim();
                    if id_trimmed.is_empty() {
                        label
                    } else {
                        id_trimmed
                    }
                };
                let (btn, _) = build_checkable_popover_item_with_meta(
                    label,
                    provider_tag,
                    Some(tooltip),
                    selected,
                );
                let weak = Rc::downgrade(&self.inner);
                let pop_weak = self.inner.combined_mt_popover.downgrade();
                let target_id = opt.id.clone();
                btn.connect_clicked(move |_| {
                    if let Some(pop) = pop_weak.upgrade() {
                        pop.popdown();
                    }
                    if let Some(inner) = weak.upgrade() {
                        (AgentPanel { inner }).request_set_model(target_id.clone());
                    }
                });
                self.inner.combined_mt_menu_box.append(&btn);
                combined_model_entries.push(ModelMenuEntry {
                    button: btn,
                    name_lower: label.to_lowercase(),
                    id_lower: opt.id.trim().to_lowercase(),
                    selected,
                });
            }
            let empty = build_popover_empty_label(tr(Key::AgentControlNoMatchingModels));
            self.inner.combined_mt_menu_box.append(&empty);
            combined_model_empty_label = Some(empty);
        }
        if !controls.thought_levels.is_empty() {
            if !controls.models.is_empty() {
                let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
                sep.add_css_class("hortus-agent-popover-sep");
                self.inner.combined_mt_menu_box.append(&sep);
            }
            let hdr = gtk4::Label::new(Some(tr(Key::AgentControlThoughtLabel)));
            hdr.add_css_class("hortus-agent-popover-section");
            hdr.set_xalign(0.0);
            self.inner.combined_mt_menu_box.append(&hdr);
            for opt in &controls.thought_levels {
                let label = raw_thought_level_label(opt);
                let selected =
                    controls.current_thought_level_id.as_deref() == Some(opt.id.as_str());
                let (btn, _) = build_checkable_popover_item(label, selected);
                let weak = Rc::downgrade(&self.inner);
                let pop_weak = self.inner.combined_mt_popover.downgrade();
                let target_id = opt.id.clone();
                btn.connect_clicked(move |_| {
                    if let Some(pop) = pop_weak.upgrade() {
                        pop.popdown();
                    }
                    if let Some(inner) = weak.upgrade() {
                        (AgentPanel { inner }).request_set_thought_level(target_id.clone());
                    }
                });
                self.inner.combined_mt_menu_box.append(&btn);
            }
        }

        {
            let mut st = self.inner.state.borrow_mut();
            st.model_menu_entries = model_entries;
            st.model_empty_label = model_empty_label;
            st.combined_model_menu_entries = combined_model_entries;
            st.combined_model_empty_label = combined_model_empty_label;
        }

        let show_search = controls.models.len() >= MODEL_SEARCH_THRESHOLD;
        for (combined, entry) in [
            (false, &self.inner.model_search_entry),
            (true, &self.inner.combined_mt_search_entry),
        ] {
            entry.set_visible(show_search);
            if !show_search {
                if !entry.text().is_empty() {
                    entry.set_text("");
                }
            } else {
                let current_query = entry.text().to_string();
                if !current_query.trim().is_empty() {
                    self.apply_model_popover_filter(combined, &current_query);
                }
            }
        }
    }

    fn apply_model_popover_filter(&self, combined: bool, query: &str) {
        let q = query.trim().to_lowercase();
        let (entries, empty_label) = {
            let st = self.inner.state.borrow();
            if combined {
                (
                    st.combined_model_menu_entries.clone(),
                    st.combined_model_empty_label.clone(),
                )
            } else {
                (st.model_menu_entries.clone(), st.model_empty_label.clone())
            }
        };
        let mut visible_count = 0usize;
        for entry in &entries {
            let matched =
                q.is_empty() || entry.name_lower.contains(&q) || entry.id_lower.contains(&q);
            entry.button.set_visible(matched);
            if matched {
                visible_count += 1;
            }
        }
        if let Some(empty_lbl) = empty_label {
            empty_lbl.set_visible(!entries.is_empty() && visible_count == 0);
        }
        let scroll = if combined {
            &self.inner.combined_mt_scroll
        } else {
            &self.inner.model_scroll
        };
        let adj = scroll.vadjustment();
        adj.set_value(adj.lower());
    }

    fn on_model_popover_show(&self, combined: bool) {
        let (search_entry, scroll) = if combined {
            (
                &self.inner.combined_mt_search_entry,
                &self.inner.combined_mt_scroll,
            )
        } else {
            (&self.inner.model_search_entry, &self.inner.model_scroll)
        };
        if !search_entry.text().is_empty() {
            search_entry.set_text("");
        } else {
            self.apply_model_popover_filter(combined, "");
        }
        let adj = scroll.vadjustment();
        adj.set_value(adj.lower());

        let weak = Rc::downgrade(&self.inner);
        glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let this = AgentPanel { inner };
            let entry = if combined {
                &this.inner.combined_mt_search_entry
            } else {
                &this.inner.model_search_entry
            };
            let popover = if combined {
                &this.inner.combined_mt_popover
            } else {
                &this.inner.model_popover
            };
            if popover.is_visible() && entry.is_visible() {
                entry.grab_focus();
            }
            if !this.scroll_selected_model_into_view(combined) {
                let target_scroll = if combined {
                    &this.inner.combined_mt_scroll
                } else {
                    &this.inner.model_scroll
                };
                let weak_tick = Rc::downgrade(&this.inner);
                let remaining = Cell::new(8u8);
                target_scroll.add_tick_callback(move |_, _| {
                    let left = remaining.get();
                    if left == 0 {
                        return glib::ControlFlow::Break;
                    }
                    remaining.set(left - 1);
                    let Some(inner) = weak_tick.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    if (AgentPanel { inner }).scroll_selected_model_into_view(combined) {
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
            }
        });
    }

    fn scroll_selected_model_into_view(&self, combined: bool) -> bool {
        let (popover, search_entry, scroll, menu_box) = if combined {
            (
                &self.inner.combined_mt_popover,
                &self.inner.combined_mt_search_entry,
                &self.inner.combined_mt_scroll,
                &self.inner.combined_mt_menu_box,
            )
        } else {
            (
                &self.inner.model_popover,
                &self.inner.model_search_entry,
                &self.inner.model_scroll,
                &self.inner.model_menu_box,
            )
        };
        if !popover.is_visible() || !search_entry.text().trim().is_empty() {
            return true;
        }
        let selected_btn = {
            let st = self.inner.state.borrow();
            let entries = if combined {
                &st.combined_model_menu_entries
            } else {
                &st.model_menu_entries
            };
            entries
                .iter()
                .find(|e| e.selected && e.button.is_visible())
                .map(|e| e.button.clone())
        };
        let Some(btn) = selected_btn else {
            return true;
        };
        let adj = scroll.vadjustment();
        let page = adj.page_size();
        let upper = adj.upper();
        if page <= 0.0 || upper <= 0.0 {
            return false;
        }
        if upper <= page {
            return true;
        }
        let Some(bounds) = btn.compute_bounds(menu_box) else {
            return false;
        };
        let item_h = f64::from(bounds.height());
        if item_h <= 0.0 {
            return false;
        }
        let item_top = f64::from(bounds.y());
        let item_bottom = item_top + item_h;
        let max_val = (upper - page).max(adj.lower());
        if item_top < adj.value() || item_bottom > adj.value() + page {
            let target = (item_top - (page - item_h) * 0.5).clamp(adj.lower(), max_val);
            adj.set_value(target);
        }
        true
    }

    pub fn submit_from_composer(&self) {
        let buf = self.inner.input_view.buffer();
        let (start, end) = buf.bounds();
        let text = buf.text(&start, &end, true).to_string();
        if text.trim().is_empty() {
            return;
        }
        if self.submit_prompt_text(text) {
            buf.set_text("");
        }
    }

    pub fn attach_active_note_from_window(&self) -> bool {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_query_active_note));
        let Some(relpath) = cb.and_then(|f| f()) else {
            self.emit_toast(tr(Key::ToastNoNoteOpen));
            return false;
        };
        let added = add_active_note_chip(&mut self.inner.state.borrow_mut().context_chips, relpath);
        if added {
            self.rebuild_context_chips_ui();
        }
        added
    }

    pub fn attach_active_selection_from_window(&self) -> bool {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_query_active_selection));
        let Some(crate::agent::context_chips::NoteSelection {
            source_path,
            lines,
            text,
        }) = cb.and_then(|f| f())
        else {
            self.emit_toast(tr(Key::AgentContextNoSelectionToast));
            return false;
        };
        if text.trim().is_empty() {
            self.emit_toast(tr(Key::AgentContextNoSelectionToast));
            return false;
        }
        let changed = add_selection_chip(
            &mut self.inner.state.borrow_mut().context_chips,
            source_path,
            lines,
            text,
        );
        if changed {
            self.rebuild_context_chips_ui();
        }
        changed
    }

    pub fn remove_context_chip(&self, index: usize) {
        let removed = {
            let mut st = self.inner.state.borrow_mut();
            if index < st.context_chips.len() {
                st.context_chips.remove(index);
                true
            } else {
                false
            }
        };
        if removed {
            self.rebuild_context_chips_ui();
        }
    }

    pub fn clear_context_chips(&self) {
        self.inner.state.borrow_mut().context_chips.clear();
        self.rebuild_context_chips_ui();
    }

    fn rebuild_context_chips_ui(&self) {
        let flow = &self.inner.context_chips_flow;
        while let Some(child) = flow.first_child() {
            flow.remove(&child);
        }
        let chips = self.inner.state.borrow().context_chips.clone();
        if chips.is_empty() {
            flow.set_visible(false);
            return;
        }
        for (idx, chip) in chips.iter().enumerate() {
            let pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
            pill.add_css_class("hortus-agent-context-chip");
            pill.set_tooltip_text(Some(&chip_tooltip(chip)));

            let icon = gtk4::Image::from_icon_name(chip_icon_name(chip));
            icon.set_pixel_size(12);

            let label = gtk4::Label::new(Some(&chip_compact_label(chip)));
            label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            label.set_max_width_chars(18);

            let remove_btn = gtk4::Button::builder()
                .icon_name("window-close-symbolic")
                .tooltip_text(tr(Key::AgentContextRemoveChipTooltip))
                .build();
            remove_btn.add_css_class("flat");
            remove_btn.add_css_class("hortus-agent-chip-remove-btn");
            let weak_rem = Rc::downgrade(&self.inner);
            remove_btn.connect_clicked(move |_| {
                if let Some(inner) = weak_rem.upgrade() {
                    (AgentPanel { inner }).remove_context_chip(idx);
                }
            });

            pill.append(&icon);
            pill.append(&label);
            pill.append(&remove_btn);
            flow.append(&pill);
            if let Some(child) = flow.child_at_index(idx as i32) {
                child.set_focusable(false);
            }
        }
        flow.set_visible(true);
    }

    pub fn submit_prompt_text(&self, text: String) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        let Some(profile) = self.selected_profile() else {
            self.show_resume_block(tr(Key::AgentErrNoProfileSelected));
            return false;
        };
        let st = self.inner.state.borrow();
        if st.core.is_none() || st.vault_root.is_none() {
            return false;
        }
        let phase = st.phase;
        let bound = st.active_local_session_id.is_some();
        if phase.is_busy() || st.pending_first_turn_draft.is_some() {
            drop(st);
            self.show_error_banner(tr(Key::AgentErrTurnBusy));
            return false;
        }
        let resume = bound && (phase != PanelSessionPhase::Ready || st.needs_resume);
        drop(st);
        if resume && !self.can_resume() {
            self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
            return false;
        }
        self.clear_error_banner();
        let mut st = self.inner.state.borrow_mut();
        let chips = std::mem::take(&mut st.context_chips);
        st.pending_first_turn_draft = Some(PendingTurnDraft {
            raw_text: text,
            chips,
        });
        drop(st);
        self.inner.welcome_box.set_visible(false);
        self.rebuild_context_chips_ui();
        match phase {
            PanelSessionPhase::Preconnecting => {
                self.inner.state.borrow_mut().phase = PanelSessionPhase::Connecting;
                self.sync_phase_ui();
            }
            _ if resume => self.resume_bound(profile, false),
            PanelSessionPhase::Ready => self.advance_pending(),
            _ => self.begin_snapshot(),
        }
        true
    }

    // 仅在建链、快照和权限确认后提交。收到 TurnStarted 前不改旧标题或时间线。
    fn advance_pending(&self) {
        let mut st = self.inner.state.borrow_mut();
        let Some(draft) = st.pending_first_turn_draft.as_ref() else {
            return;
        };
        if st.pending_permission
            || st.controls_busy
            || !st.protocol_ready
            || st.snapshot_cancel_flag.is_some()
            || st.phase == PanelSessionPhase::Running
        {
            return;
        }
        if st.active_local_session_id.is_none() {
            drop(st);
            self.begin_snapshot();
            return;
        }
        let prompt = compose_prompt_with_context(&draft.chips, &draft.raw_text);
        if st.active_client.as_ref().is_some_and(|c| c.submit(prompt)) {
            st.phase = PanelSessionPhase::Running;
            drop(st);
        } else {
            drop(st);
            self.connect_failed(tr(Key::AgentErrTransportClosed), true);
        }
        self.sync_phase_ui();
    }

    fn begin_snapshot(&self) {
        let mut st = self.inner.state.borrow_mut();
        let (Some(core), Some(vault)) = (st.core.clone(), st.vault_root.clone()) else {
            return;
        };
        let flag = Arc::new(AtomicBool::new(false));
        st.snapshot_cancel_flag = Some(flag.clone());
        st.phase = PanelSessionPhase::Snapshotting;
        drop(st);
        self.sync_phase_ui();
        let weak = Rc::downgrade(&self.inner);
        LIVE_SNAPSHOTS.fetch_add(1, Ordering::Release);
        let guard = SnapshotGuard;
        glib::MainContext::default().spawn_local(async move {
            let _guard = guard;
            let cancel = flag.clone();
            let worker = core.clone();
            let result = gtk4::gio::spawn_blocking(move || {
                worker.begin_agent_session_cancellable(vault, cancel)
            })
            .await
            .map_err(|_| tr(Key::ErrThread).to_owned())
            .and_then(|r| r.map_err(|e| localize_core_error(&e.to_string())));
            let inner = weak.upgrade();
            let cancelled = flag.load(Ordering::Acquire) || inner.is_none();
            if let Ok(record) = &result
                && (cancelled || record.state != hortus_history::SessionState::Ready)
            {
                let id = record.id.clone();
                let _ = gtk4::gio::spawn_blocking(move || {
                    core.mark_agent_session(id, "cancelled".into(), None)
                })
                .await;
            }
            if cancelled || flag.load(Ordering::Acquire) {
                return;
            }
            let panel = AgentPanel {
                inner: inner.unwrap(),
            };
            let mut st = panel.inner.state.borrow_mut();
            st.snapshot_cancel_flag = None;
            match result {
                Ok(record) if record.state == hortus_history::SessionState::Ready => {
                    let local_id = record.id;
                    let title = st
                        .pending_first_turn_draft
                        .as_ref()
                        .map(|draft| derive_session_title(&draft.raw_text));
                    st.active_session_title = title.clone();
                    st.prepared_local_id = Some(local_id.clone());
                    st.phase = PanelSessionPhase::Connecting;
                    let sent = st
                        .active_client
                        .as_ref()
                        .map(|c| c.bind_snapshot(local_id.clone(), title.clone()));
                    drop(st);
                    match sent {
                        None => {
                            if let Some(profile) = panel.selected_profile() {
                                panel.start_session_actor(
                                    profile,
                                    SessionStartMode::Start { local_id, title },
                                );
                            }
                        }
                        Some(false) => panel.connect_failed(tr(Key::AgentErrTransportClosed), true),
                        Some(true) => panel.sync_phase_ui(),
                    }
                }
                failure => {
                    st.phase = if st.preconnected_handle_live {
                        PanelSessionPhase::Ready
                    } else {
                        PanelSessionPhase::Failed
                    };
                    drop(st);
                    panel.restore_pending_first_turn_draft();
                    let error = failure
                        .err()
                        .unwrap_or_else(|| tr(Key::AgentErrResumeUnavailable).into());
                    panel.show_error_banner(&fmt1(Key::AgentErrSnapshotFailed, error));
                    panel.sync_phase_ui();
                }
            }
        });
    }

    fn can_resume(&self) -> bool {
        let st = self.inner.state.borrow();
        !st.resume_blocked
            && st.active_external_session_id.is_some()
            && st.active_session_profile_id == st.selected_profile_id
            && self
                .selected_profile()
                .is_some_and(|p| parse_profile_adapter(p.adapter.as_deref()) == st.active_adapter)
    }

    fn resume_bound(&self, profile: AgentProfile, load_history: bool) {
        if !self.can_resume() {
            self.detach_client();
            self.restore_pending_first_turn_draft();
            self.inner.state.borrow_mut().phase = PanelSessionPhase::Failed;
            self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
            self.sync_phase_ui();
            return;
        }
        let st = self.inner.state.borrow();
        let mode = SessionStartMode::Resume {
            local_id: st.active_local_session_id.clone().unwrap(),
            external_session_id: st.active_external_session_id.clone().unwrap(),
            load_history: load_history || !st.has_messages,
        };
        drop(st);
        self.start_session_actor(profile, mode);
    }

    pub fn resume_session(&self, detail: AgentSessionDetailInfo) {
        if self.has_active_turn() {
            self.show_error_banner(tr(Key::AgentErrTurnBusy));
            return;
        }
        if !detail.base.usable
            || self.inner.state.borrow().vault_root.as_deref() != Some(detail.base.vault.as_str())
        {
            self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
            return;
        }
        let Some(ext_id) = detail
            .external_session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
            return;
        };

        let requested_profile_id = detail
            .profile_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        // 优先严格按 `profile_id` 匹配（同属 `acp` 的不同配置档绝不串引擎）；
        // 仅当旧记录无 `profile_id` 时才回退按 `adapter` 匹配。
        let matched = if let Some(ref pid) = requested_profile_id {
            let st = self.inner.state.borrow();
            st.structured_profiles
                .iter()
                .enumerate()
                .find(|(_, p)| {
                    p.id == *pid
                        && parse_profile_adapter(p.adapter.as_deref())
                            == parse_profile_adapter(detail.adapter.as_deref())
                })
                .map(|(idx, p)| (idx, p.clone()))
        } else {
            let Some(target_adapter) = parse_profile_adapter(detail.adapter.as_deref()) else {
                self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
                return;
            };
            let st = self.inner.state.borrow();
            let cur_matches = st
                .selected_profile_id
                .as_deref()
                .and_then(|id| {
                    st.structured_profiles
                        .iter()
                        .enumerate()
                        .find(|(_, p)| p.id == id)
                })
                .filter(|(_, p)| {
                    parse_profile_adapter(p.adapter.as_deref()) == Some(target_adapter)
                });
            cur_matches
                .or_else(|| {
                    st.structured_profiles.iter().enumerate().find(|(_, p)| {
                        parse_profile_adapter(p.adapter.as_deref()) == Some(target_adapter)
                    })
                })
                .map(|(idx, p)| (idx, p.clone()))
        };

        let Some((idx, profile)) = matched else {
            if requested_profile_id.is_some() {
                self.show_resume_block(tr(Key::AgentErrProfileMissing));
            } else {
                self.show_error_banner(tr(Key::AgentErrNoProfileSelected));
            }
            return;
        };

        self.persist_active_transcript();
        self.close_active_session_internal();

        {
            let mut st = self.inner.state.borrow_mut();
            st.selected_profile_id = Some(profile.id.clone());
            st.suppress_profile_combo = true;
        }
        self.inner.profile_combo.set_selected(idx as u32);
        self.inner.state.borrow_mut().suppress_profile_combo = false;

        self.clear_conversation_cards();
        self.clear_context_chips();
        self.clear_error_banner();

        {
            let mut st = self.inner.state.borrow_mut();
            st.active_local_session_id = Some(detail.base.id);
            st.active_session_profile_id = Some(profile.id.clone());
            st.active_adapter = parse_profile_adapter(profile.adapter.as_deref());
            st.active_external_session_id = Some(ext_id.clone());
            st.active_session_title = detail.title.filter(|t| !t.trim().is_empty());
        }
        self.emit_toast(&fmt1(
            Key::AgentHistoryResumingToast,
            short_session_id(&ext_id),
        ));
        self.resume_bound(profile, true);
    }

    pub fn stop_or_cancel(&self) {
        let mut st = self.inner.state.borrow_mut();
        match st.phase {
            PanelSessionPhase::Snapshotting
            | PanelSessionPhase::Connecting
            | PanelSessionPhase::Preconnecting => {
                let keep = st.preconnected_handle_live && st.snapshot_cancel_flag.is_some();
                let bound = st.active_local_session_id.is_some();
                drop(st);
                self.cancel_snapshot();
                if !keep {
                    self.persist_active_transcript();
                    self.detach_client();
                }
                self.restore_pending_first_turn_draft();
                self.inner.state.borrow_mut().phase = if keep {
                    PanelSessionPhase::Ready
                } else if bound {
                    PanelSessionPhase::Exited
                } else {
                    PanelSessionPhase::Idle
                };
            }
            PanelSessionPhase::Running | PanelSessionPhase::AwaitingApproval => {
                if st.active_client.is_none() {
                    st.phase = PanelSessionPhase::Idle;
                    drop(st);
                    self.sync_phase_ui();
                    return;
                }
                if let Some(turn) = st.active_turn {
                    if !st.active_client.as_ref().is_some_and(|c| c.cancel(turn)) {
                        drop(st);
                        self.show_error_banner(tr(Key::AgentErrTransportClosed));
                        return;
                    }
                } else {
                    st.pending_cancel = true;
                }
                st.phase = PanelSessionPhase::Cancelling;
                drop(st);
            }
            _ => return,
        }
        self.sync_phase_ui();
    }

    fn start_session_actor(&self, profile: AgentProfile, mode: SessionStartMode) {
        if let SessionStartMode::Start { local_id, .. } = &mode {
            // 权限重建可能恰逢旧进程绑定完成，先转交快照，忽略迟到的旧退出状态。
            let persistence = self.ensure_persistence();
            let st = self.inner.state.borrow();
            persistence.claim_session(local_id, st.session_gen.wrapping_add(1));
        }
        self.detach_client();
        let permission_mode = self.selected_permission_mode();
        let initial_phase = if matches!(mode, SessionStartMode::Preconnect)
            && self.inner.state.borrow().pending_first_turn_draft.is_none()
        {
            PanelSessionPhase::Preconnecting
        } else {
            PanelSessionPhase::Connecting
        };
        let persistence = self.ensure_persistence();
        let (
            gen_id,
            core,
            vault_root,
            login_path,
            login_proxy_env,
            runtime_factory,
            hortus_cli_command,
        ) = {
            let mut st = self.inner.state.borrow_mut();
            let (Some(core), Some(vault_root)) = (st.core.clone(), st.vault_root.clone()) else {
                return;
            };
            st.session_gen = st.session_gen.wrapping_add(1);
            st.phase = initial_phase;
            st.restore = AgentChoices::default();
            st.session_permission_mode = permission_mode;
            st.active_session_profile_id = Some(profile.id.clone());
            st.active_adapter = parse_profile_adapter(profile.adapter.as_deref());
            st.active_text_seg = None;
            st.active_thought_seg = None;
            st.active_trace_group = None;
            st.active_trace_timeline_idx = None;
            st.last_assistant_by_turn.clear();
            st.thought_cards.clear();
            st.thought_order.clear();
            st.tool_cards.clear();
            st.tool_order.clear();
            st.tool_groups.clear();
            st.approval_cards.clear();
            st.approval_order.clear();
            st.hidden_auto_approvals.clear();
            st.preconnected_handle_live = false;
            st.active_turn = None;
            st.session_model = None;
            st.session_controls = SessionControls::default();
            st.last_rendered_controls = None;
            st.turn_usage = None;
            st.last_changes_notify = None;
            #[cfg(test)]
            let cli_override = st.hortus_cli_command_override.clone().unwrap_or_default();
            #[cfg(not(test))]
            let cli_override = String::new();
            (
                st.session_gen,
                core,
                vault_root,
                st.login_path.clone(),
                st.login_proxy_env.clone(),
                Arc::clone(&st.runtime_factory),
                cli_override,
            )
        };
        self.sync_phase_ui();

        let (client, queue) = spawn_session_actor(SessionStartRequest {
            session_lock: self.inner.state.borrow().session_lock.clone(),
            gen_id,
            core,
            persistence,
            runtime_factory,
            vault_root,
            login_path,
            login_proxy_env,
            profile,
            permission_mode,
            mode,
            hortus_cli_command,
        });
        self.inner.state.borrow_mut().active_client = Some(client);

        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            while let Some(ev) = queue.next().await {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                (AgentPanel { inner }).handle_controller_event(ev);
            }
        });
    }

    fn handle_controller_event(&self, event: ControllerEvent) {
        let ev_gen = match &event {
            ControllerEvent::Preferences { gen_id, .. }
            | ControllerEvent::SnapshotBound { gen_id, .. }
            | ControllerEvent::History { gen_id, .. }
            | ControllerEvent::ControlChanged { gen_id, .. }
            | ControllerEvent::PermissionChanged { gen_id, .. }
            | ControllerEvent::ConnectFailed { gen_id, .. }
            | ControllerEvent::ReplayedHistory { gen_id, .. }
            | ControllerEvent::Agent { gen_id, .. }
            | ControllerEvent::CommandError { gen_id, .. } => *gen_id,
        };
        if self.inner.state.borrow().session_gen != ev_gen {
            return;
        }

        match event {
            ControllerEvent::Preferences { choices, .. } => {
                self.inner.state.borrow_mut().restore = choices;
            }
            ControllerEvent::SnapshotBound {
                local_session_id,
                external_session_id,
                ..
            } => {
                let mut st = self.inner.state.borrow_mut();
                let preconnected = st.preconnected_handle_live;
                st.active_local_session_id = Some(local_session_id);
                st.active_external_session_id = Some(external_session_id);
                st.prepared_local_id = None;
                st.preconnected_handle_live = false;
                drop(st);
                self.emit_changes_dirty();
                if preconnected {
                    self.advance_pending();
                }
            }
            ControllerEvent::History { transcript, .. } => {
                self.render_persisted_transcript(&transcript)
            }
            ControllerEvent::ConnectFailed {
                error, retryable, ..
            } => self.connect_failed(&error, retryable),
            ControllerEvent::PermissionChanged { mode, .. } => {
                let mut st = self.inner.state.borrow_mut();
                st.session_permission_mode = mode;
                st.selected_permission_mode = mode;
                st.pending_permission = false;
                drop(st);
                self.sync_permission_ui();
                if mode != PermissionMode::AutoApprove {
                    self.reveal_hidden();
                }
                self.after_control_change();
            }
            ControllerEvent::ControlChanged { controls, .. } => {
                let mut st = self.inner.state.borrow_mut();
                st.controls_busy = false;
                if std::mem::take(&mut st.remember_control)
                    && let (Some(core), Some(id)) = (&st.core, &st.active_session_profile_id)
                    && let Some(h) = &st.persistence
                {
                    let choices = AgentChoices {
                        model: controls.current_model_id.clone(),
                        thought: controls.current_thought_level_id.clone(),
                    };
                    h.save_preferences(core.clone(), id.clone(), choices);
                }
                drop(st);
                self.handle_agent_event(AgentEvent::ControlsUpdated(controls));
                self.after_control_change();
            }
            ControllerEvent::ReplayedHistory { entries, .. } => {
                let transcript = transcript_from_replayed_entries(&entries);
                if transcript.items.is_empty() {
                    return;
                }
                let should_render = !self.inner.state.borrow().has_messages;
                if should_render {
                    self.render_persisted_transcript(&transcript);
                }
                // 回写本地持久化 `transcript.json`，并在旧记录尚无标题时补齐首句标题。
                let derived_title = first_user_title_from_transcript(&transcript);
                let title_update = {
                    let mut st = self.inner.state.borrow_mut();
                    if st.active_session_title.is_none()
                        && let Some(title) = derived_title
                    {
                        st.active_session_title = Some(title.clone());
                        match (
                            st.core.clone(),
                            st.active_local_session_id.clone(),
                            st.persistence.clone(),
                        ) {
                            (Some(core), Some(local_id), Some(persistence)) => {
                                Some((core, local_id, st.session_gen, persistence, title))
                            }
                            _ => None,
                        }
                    } else {
                        None
                    }
                };
                if let Some((core, local_id, gen_id, persistence, title)) = title_update {
                    persistence.update_title(core, local_id, gen_id, title);
                }
                self.persist_active_transcript();
            }
            ControllerEvent::CommandError {
                kind,
                error,
                retryable,
                ..
            } => {
                match kind {
                    CommandKind::Control => {
                        let mut st = self.inner.state.borrow_mut();
                        st.controls_busy = false;
                        st.restore = AgentChoices::default();
                        drop(st);
                        self.after_control_change();
                    }
                    CommandKind::Submit => {
                        self.restore_pending_first_turn_draft();
                        let mut st = self.inner.state.borrow_mut();
                        st.pending_cancel = false;
                        st.needs_resume = true;
                        st.phase = PanelSessionPhase::Ready;
                    }
                    CommandKind::Cancel => {
                        let mut st = self.inner.state.borrow_mut();
                        if st.phase == PanelSessionPhase::Cancelling {
                            st.phase = if st.active_turn.is_none() {
                                PanelSessionPhase::Ready
                            } else if st
                                .approval_cards
                                .values()
                                .any(|c| !c.is_resolved() && c.root().is_visible())
                            {
                                PanelSessionPhase::AwaitingApproval
                            } else {
                                PanelSessionPhase::Running
                            };
                        }
                    }
                    CommandKind::Permission => {
                        let mut st = self.inner.state.borrow_mut();
                        st.pending_permission = false;
                        st.selected_permission_mode = st.session_permission_mode;
                        drop(st);
                        self.sync_permission_ui();
                        self.reveal_hidden();
                        self.restore_pending_first_turn_draft();
                        let mut st = self.inner.state.borrow_mut();
                        if st.phase == PanelSessionPhase::Connecting
                            && st.protocol_ready
                            && st.prepared_local_id.is_none()
                        {
                            st.phase = PanelSessionPhase::Ready;
                        }
                    }
                    CommandKind::Decide(id) if retryable => {
                        if let Some(card) = self.inner.state.borrow().approval_cards.get(&id) {
                            card.unlock_decision();
                        }
                    }
                    _ => {}
                }
                self.show_error_banner(&error);
                self.sync_phase_ui();
            }
            ControllerEvent::Agent { event, .. } => self.handle_agent_event(event),
        }
    }

    fn connect_failed(&self, error: &str, retryable: bool) {
        self.cancel_snapshot();
        self.detach_client();
        self.restore_pending_first_turn_draft();
        let mut st = self.inner.state.borrow_mut();
        st.phase = PanelSessionPhase::Failed;
        let bound = st.active_local_session_id.is_some();
        if !bound {
            st.active_session_profile_id = None;
            st.active_external_session_id = None;
            st.active_session_title = None;
        } else if !retryable {
            st.resume_blocked = true;
        }
        drop(st);
        if bound && !retryable {
            self.show_resume_block(error);
        } else {
            self.show_error_banner_with_retry(error, retryable);
        }
        self.sync_phase_ui();
    }

    fn after_control_change(&self) {
        let st = self.inner.state.borrow();
        let advance = st.pending_first_turn_draft.is_some()
            && matches!(
                st.phase,
                PanelSessionPhase::Connecting | PanelSessionPhase::Ready
            )
            && (st.preconnected_handle_live || st.active_local_session_id.is_some())
            && st.prepared_local_id.is_none();
        drop(st);
        if advance {
            self.advance_pending();
        }
        self.sync_phase_ui();
    }

    fn handle_agent_event(&self, event: AgentEvent) {
        match event {
            AgentEvent::Ready {
                identity,
                capabilities,
            } => {
                let confirmed_model = identity
                    .model
                    .turn_confirmed
                    .or(identity.model.session_confirmed);
                let has_local_snapshot = {
                    let mut st = self.inner.state.borrow_mut();
                    if confirmed_model.is_some() {
                        st.session_model = confirmed_model;
                    }
                    let bound = st.active_local_session_id.is_some();
                    st.protocol_ready = true;
                    st.needs_resume = false;
                    st.preconnected_handle_live = !bound;
                    st.resume_blocked = !(capabilities.load_session || capabilities.resume_session);
                    st.phase = if st.pending_first_turn_draft.is_some() {
                        PanelSessionPhase::Connecting
                    } else {
                        PanelSessionPhase::Ready
                    };
                    bound
                };
                self.restore_controls();
                self.after_control_change();
                if has_local_snapshot {
                    self.emit_changes_dirty();
                }
            }
            AgentEvent::TurnStarted { turn } => {
                self.seal_open_text_segment();
                self.seal_open_thought_segment();
                self.finalize_active_trace_group();
                {
                    let mut st = self.inner.state.borrow_mut();
                    st.active_turn = Some(turn);
                    st.turn_started = Some(Instant::now());
                    st.turn_usage = None;
                    st.phase = PanelSessionPhase::Running;
                    if std::mem::take(&mut st.pending_cancel)
                        && st.active_client.as_ref().is_some_and(|c| c.cancel(turn))
                    {
                        st.phase = PanelSessionPhase::Cancelling;
                    }
                }
                let draft = self
                    .inner
                    .state
                    .borrow_mut()
                    .pending_first_turn_draft
                    .take();
                if let Some(draft) = draft {
                    let badges = draft
                        .chips
                        .iter()
                        .map(chip_compact_label)
                        .collect::<Vec<_>>();
                    self.append_user_card(&draft.raw_text, &badges);
                    let mut st = self.inner.state.borrow_mut();
                    if st.active_session_title.is_none() {
                        let title = derive_session_title(&draft.raw_text);
                        if let (Some(core), Some(id), Some(h)) =
                            (&st.core, &st.active_local_session_id, &st.persistence)
                        {
                            h.update_title(core.clone(), id.clone(), st.session_gen, title.clone());
                        }
                        st.active_session_title = Some(title);
                    }
                    drop(st);
                    self.persist_active_transcript();
                }
                self.sync_phase_ui();
            }
            AgentEvent::ThoughtDelta { turn, item, text } => {
                if text.is_empty() {
                    return;
                }
                self.ensure_messages_started();
                self.seal_open_text_segment();
                let existing = {
                    let st = self.inner.state.borrow();
                    st.active_thought_seg
                        .filter(|(t, i, _)| *t == turn && *i == item)
                        .and_then(|key| st.thought_cards.get(&key).cloned())
                };
                let card = if let Some(card) = existing {
                    card
                } else {
                    let created = ThoughtCard::new();
                    let group = self.ensure_active_trace_group();
                    group.append_item(
                        created.root().upcast_ref(),
                        Some(tr(Key::AgentCardThinkingTitle)),
                    );
                    let mut st = self.inner.state.borrow_mut();
                    let seg = st.next_seg_id;
                    st.next_seg_id = seg.wrapping_add(1);
                    let key = (turn, item, seg);
                    st.thought_cards.insert(key, created.clone());
                    st.thought_order.push(key);
                    st.active_thought_seg = Some(key);
                    if let Some(idx) = st.active_trace_timeline_idx
                        && let Some(TimelineItemRef::TraceGroup { steps }) =
                            st.timeline_items.get_mut(idx)
                    {
                        steps.push(TraceStepRef::Thought(created.clone()));
                    }
                    created
                };
                card.append_delta(&text);
                self.scroll_to_bottom_if_sticky();
            }
            AgentEvent::ToolUpdated(update) => {
                self.ensure_messages_started();
                let key = (update.turn, update.item);
                let existing = {
                    let st = self.inner.state.borrow();
                    st.tool_cards
                        .get(&key)
                        .cloned()
                        .map(|card| (card, st.tool_groups.get(&key).cloned()))
                };
                if let Some((card, group)) = existing {
                    card.apply_update(&update);
                    if let Some(group) = group {
                        group.update_live_title(&card.current_title());
                    }
                } else {
                    self.seal_open_text_segment();
                    self.seal_open_thought_segment();
                    let created = ToolCard::new(&update);
                    let title = created.current_title();
                    let group = self.ensure_active_trace_group();
                    group.append_item(created.root().upcast_ref(), Some(&title));
                    let mut st = self.inner.state.borrow_mut();
                    st.tool_cards.insert(key, created.clone());
                    st.tool_order.push(key);
                    st.tool_groups.insert(key, group);
                    if let Some(idx) = st.active_trace_timeline_idx
                        && let Some(TimelineItemRef::TraceGroup { steps }) =
                            st.timeline_items.get_mut(idx)
                    {
                        steps.push(TraceStepRef::Tool(created));
                    }
                }
                self.scroll_to_bottom_if_sticky();
                self.emit_changes_dirty_throttled();
            }
            AgentEvent::TextDelta { turn, item, text } => {
                if text.is_empty() {
                    return;
                }
                self.ensure_messages_started();
                self.seal_open_thought_segment();
                self.finalize_active_trace_group();
                let existing = {
                    let st = self.inner.state.borrow();
                    st.active_text_seg
                        .filter(|(t, i, _)| *t == turn && *i == item)
                        .and_then(|key| st.assistant_cards.get(&key).cloned())
                };
                let card = if let Some(card) = existing {
                    card
                } else {
                    self.seal_open_text_segment();
                    let weak_copy = Rc::downgrade(&self.inner);
                    let weak_ins = Rc::downgrade(&self.inner);
                    let created = AssistantMessageCard::new(
                        Rc::new(move || {
                            if let Some(inner) = weak_copy.upgrade() {
                                (AgentPanel { inner })
                                    .emit_toast(tr(Key::AgentCardCopiedReplyToast));
                            }
                        }),
                        Rc::new(move |raw_md| {
                            if let Some(inner) = weak_ins.upgrade() {
                                let cb = inner
                                    .state
                                    .borrow()
                                    .callbacks
                                    .as_ref()
                                    .map(|c| Rc::clone(&c.on_insert_reply));
                                if let Some(cb) = cb {
                                    cb(raw_md);
                                }
                            }
                        }),
                    );
                    {
                        let mut st = self.inner.state.borrow_mut();
                        let seg = st.next_seg_id;
                        st.next_seg_id = seg.wrapping_add(1);
                        let key = (turn, item, seg);
                        st.assistant_cards.insert(key, created.clone());
                        st.assistant_order.push(key);
                        st.last_assistant_by_turn.insert(turn, key);
                        st.active_text_seg = Some(key);
                        st.timeline_items.push(TimelineItemRef::Assistant(key));
                    }
                    self.inner.messages_box.append(created.root());
                    created
                };
                card.append_delta(&text);
                self.scroll_to_bottom_if_sticky();
            }
            AgentEvent::ApprovalRequested(req) => {
                let weak = Rc::downgrade(&self.inner);
                let card = ApprovalCard::new(
                    &req,
                    Rc::new(move |approval_id, decision| {
                        if let Some(inner) = weak.upgrade() {
                            (AgentPanel { inner }).send_approval_decision(approval_id, decision);
                        }
                    }),
                );
                let mut st = self.inner.state.borrow_mut();
                let hide = st.session_permission_mode == PermissionMode::AutoApprove
                    && req
                        .options
                        .iter()
                        .any(|o| o.kind == ApprovalOptionKind::AllowOnce);
                st.approval_cards.insert(req.id, card.clone());
                st.approval_order.push(req.id);
                if hide {
                    card.root().set_visible(false);
                    st.hidden_auto_approvals.push(req.id);
                } else {
                    drop(st);
                    self.present_approval(card);
                }
            }
            AgentEvent::ApprovalResolved { id, disposition } => {
                let mut st = self.inner.state.borrow_mut();
                let Some(card) = st.approval_cards.get(&id).cloned() else {
                    return;
                };
                let hidden = st.hidden_auto_approvals.contains(&id);
                st.hidden_auto_approvals.retain(|&other| other != id);
                drop(st);
                card.mark_resolved(disposition);
                if hidden && disposition != ApprovalDisposition::Allowed {
                    self.present_approval(card.clone());
                }
                if card.root().is_visible() {
                    self.persist_active_transcript();
                }
                let mut st = self.inner.state.borrow_mut();
                if st.phase == PanelSessionPhase::AwaitingApproval
                    && !st
                        .approval_cards
                        .values()
                        .any(|c| !c.is_resolved() && c.root().is_visible())
                {
                    st.phase = PanelSessionPhase::Running;
                    drop(st);
                    self.sync_phase_ui();
                }
            }
            AgentEvent::UsageUpdated { turn, usage } => {
                let mut st = self.inner.state.borrow_mut();
                if st.active_turn.is_some()
                    && (turn.is_none() || turn == st.active_turn)
                    && usage.scope == UsageScope::Turn
                {
                    st.turn_usage = Some(usage);
                }
            }
            AgentEvent::TurnFinished {
                turn,
                status,
                usage,
                resolved_model,
            } => {
                self.seal_open_thought_segment();
                self.finalize_active_trace_group();
                let (effective_model, effective_usage, target_card, turn_keys) = {
                    let mut st = self.inner.state.borrow_mut();
                    st.active_text_seg = None;
                    let model = resolved_model.clone().or_else(|| st.session_model.clone());
                    let merged_usage = usage
                        .filter(|u| u.scope == UsageScope::Turn)
                        .or(st.turn_usage.take());
                    let card = st
                        .last_assistant_by_turn
                        .get(&turn)
                        .and_then(|k| st.assistant_cards.get(k))
                        .cloned();
                    let keys: Vec<SegmentKey> = st
                        .assistant_order
                        .iter()
                        .copied()
                        .filter(|k @ (t, _, _)| {
                            *t == turn
                                && st.assistant_cards.get(k).is_some_and(|c| {
                                    !c.is_rich_rendered()
                                        && c.current_render_generation() == 0
                                        && !c.raw_text().trim().is_empty()
                                })
                        })
                        .collect();
                    st.active_turn = None;
                    st.needs_resume |= status == TurnStatus::Failed;
                    st.phase = PanelSessionPhase::Ready;
                    (model, merged_usage, card, keys)
                };
                let meta = format_turn_meta(
                    effective_model.as_ref(),
                    effective_usage.as_ref(),
                    status,
                    target_card.is_none(),
                );
                if let Some(card) = target_card {
                    card.set_turn_meta(&meta);
                } else if !meta.is_empty() && status != TurnStatus::Completed {
                    let elapsed = self
                        .inner
                        .state
                        .borrow()
                        .turn_started
                        .map(|t| t.elapsed().as_secs())
                        .unwrap_or_default();
                    self.append_terminal(&format!(
                        "{meta} · {}",
                        fmt1(Key::AgentTurnSeconds, elapsed)
                    ));
                }
                for key in turn_keys {
                    self.schedule_rich_render_for_key(key);
                }
                self.sync_phase_ui();
                self.scroll_to_bottom_if_sticky();
                self.persist_active_transcript();
                self.emit_turn_settled();
            }
            AgentEvent::ControlsUpdated(controls) => {
                {
                    let mut st = self.inner.state.borrow_mut();
                    if let Some(ref model_id) = controls.current_model_id
                        && !model_id.trim().is_empty()
                    {
                        st.session_model = Some(ModelId(model_id.clone()));
                    }
                    st.session_controls = controls;
                }
                self.restore_controls();
                self.sync_phase_ui();
            }
            AgentEvent::Error(err) => {
                self.inner.state.borrow_mut().needs_resume = true;
                self.show_error_banner_with_retry(
                    &localize_runtime_error(&err),
                    is_retryable_runtime_error(&err),
                );
            }
            AgentEvent::Exited(_) => {
                self.restore_pending_first_turn_draft();
                self.cancel_snapshot();
                self.inner.state.borrow_mut().pending_permission = false;
                self.seal_open_thought_segment();
                self.finalize_active_trace_group();
                let (unresolved, unrendered_keys, had_local_snapshot): (
                    Vec<ApprovalCard>,
                    Vec<SegmentKey>,
                    bool,
                ) = {
                    let mut st = self.inner.state.borrow_mut();
                    st.active_text_seg = None;
                    st.active_client = None;
                    st.active_turn = None;
                    st.preconnected_handle_live = false;
                    let bound = st.active_local_session_id.is_some();
                    st.phase = PanelSessionPhase::Exited;
                    let pending_approvals = st
                        .approval_cards
                        .values()
                        .filter(|c| !c.is_resolved())
                        .cloned()
                        .collect();
                    let pending_render = st
                        .assistant_order
                        .iter()
                        .copied()
                        .filter(|k| {
                            st.assistant_cards.get(k).is_some_and(|c| {
                                !c.is_rich_rendered()
                                    && c.current_render_generation() == 0
                                    && !c.raw_text().trim().is_empty()
                            })
                        })
                        .collect();
                    (pending_approvals, pending_render, bound)
                };
                for card in unresolved {
                    card.mark_resolved(ApprovalDisposition::Cancelled);
                }
                for key in unrendered_keys {
                    self.schedule_rich_render_for_key(key);
                }
                self.sync_phase_ui();
                if had_local_snapshot {
                    self.persist_active_transcript();
                    self.emit_turn_settled();
                }
            }
        }
    }

    fn append_terminal(&self, meta: &str) {
        self.ensure_messages_started();
        let note = gtk4::Label::new(Some(meta));
        note.add_css_class("caption");
        note.add_css_class("dim-label");
        note.set_xalign(0.0);
        note.set_wrap(true);
        self.inner.messages_box.append(&note);
        self.inner
            .state
            .borrow_mut()
            .timeline_items
            .push(TimelineItemRef::Terminal(meta.into()));
    }

    fn present_approval(&self, card: ApprovalCard) {
        self.ensure_messages_started();
        self.seal_open_text_segment();
        self.seal_open_thought_segment();
        self.finalize_active_trace_group();
        card.root().set_visible(true);
        self.inner.messages_box.append(card.root());
        let mut st = self.inner.state.borrow_mut();
        if !card.is_resolved() && st.phase != PanelSessionPhase::Cancelling {
            st.phase = PanelSessionPhase::AwaitingApproval;
        }
        st.timeline_items.push(TimelineItemRef::Approval(card));
        drop(st);
        self.sync_phase_ui();
        self.scroll_to_bottom_if_sticky();
    }

    fn reveal_hidden(&self) {
        let ids = std::mem::take(&mut self.inner.state.borrow_mut().hidden_auto_approvals);
        for id in ids {
            let card = self.inner.state.borrow().approval_cards.get(&id).cloned();
            if let Some(c) = card
                && !c.is_resolved()
            {
                self.present_approval(c);
            }
        }
    }

    fn seal_open_text_segment(&self) {
        let sealed_key = self.inner.state.borrow_mut().active_text_seg.take();
        if let Some(key) = sealed_key {
            let should_render = self
                .inner
                .state
                .borrow()
                .assistant_cards
                .get(&key)
                .is_some_and(|c| {
                    !c.is_rich_rendered()
                        && c.current_render_generation() == 0
                        && !c.raw_text().trim().is_empty()
                });
            if should_render {
                self.schedule_rich_render_for_key(key);
            }
        }
    }

    fn seal_open_thought_segment(&self) {
        self.inner.state.borrow_mut().active_thought_seg = None;
    }

    fn finalize_active_trace_group(&self) {
        let group = {
            let mut st = self.inner.state.borrow_mut();
            st.active_trace_timeline_idx = None;
            st.active_trace_group.take()
        };
        if let Some(group) = group {
            group.finalize();
        }
    }

    fn ensure_active_trace_group(&self) -> TraceGroup {
        if let Some(existing) = self.inner.state.borrow().active_trace_group.clone() {
            return existing;
        }
        let created = TraceGroup::new();
        {
            let mut st = self.inner.state.borrow_mut();
            st.active_trace_group = Some(created.clone());
            st.trace_groups.push(created.clone());
            let idx = st.timeline_items.len();
            st.timeline_items
                .push(TimelineItemRef::TraceGroup { steps: Vec::new() });
            st.active_trace_timeline_idx = Some(idx);
        }
        self.inner.messages_box.append(created.root());
        created
    }

    fn schedule_rich_render_for_key(&self, key: SegmentKey) {
        let (card, ctx) = {
            let st = self.inner.state.borrow();
            let Some(card) = st.assistant_cards.get(&key).cloned() else {
                return;
            };
            let (Some(core), Some(diagram_engine), Some(math_service)) = (
                st.core.clone(),
                st.diagram_engine.clone(),
                st.math_service.clone(),
            ) else {
                return;
            };
            let ctx = AgentRenderContext {
                core,
                vault_root: st.vault_root.clone(),
                handle: st.handle.clone(),
                diagram_engine,
                math_service,
                font_size: st.font_size,
                code_font_family: st.code_font_family.clone(),
                content_width: effective_agent_render_width(
                    self.inner.scroll.width().max(st.last_panel_width),
                ),
                dark: adw::StyleManager::default().is_dark(),
                parent_window: st.parent_window.as_ref().and_then(glib::WeakRef::upgrade),
            };
            (card, ctx)
        };
        let markdown = card.raw_text();
        if markdown.trim().is_empty() {
            return;
        }
        let gen_token = card.next_render_generation();
        let weak_panel = Rc::downgrade(&self.inner);
        let weak_note = Rc::downgrade(&self.inner);
        let weak_tag = Rc::downgrade(&self.inner);
        let weak_ext = Rc::downgrade(&self.inner);
        let weak_exp = Rc::downgrade(&self.inner);
        let links = AgentLinkCallbacks {
            on_open_note: Rc::new(move |target, heading| {
                if let Some(inner) = weak_note.upgrade() {
                    let cb = inner
                        .state
                        .borrow()
                        .callbacks
                        .as_ref()
                        .map(|c| Rc::clone(&c.on_open_note));
                    if let Some(cb) = cb {
                        cb(target, heading);
                    }
                }
            }),
            on_open_tag: Rc::new(move |tag| {
                if let Some(inner) = weak_tag.upgrade() {
                    let cb = inner
                        .state
                        .borrow()
                        .callbacks
                        .as_ref()
                        .map(|c| Rc::clone(&c.on_open_tag));
                    if let Some(cb) = cb {
                        cb(tag);
                    }
                }
            }),
            on_open_external: Rc::new(move |url| {
                if let Some(inner) = weak_ext.upgrade() {
                    let cb = inner
                        .state
                        .borrow()
                        .callbacks
                        .as_ref()
                        .map(|c| Rc::clone(&c.on_open_external));
                    if let Some(cb) = cb {
                        cb(url);
                    }
                }
            }),
            on_export_diagram: Rc::new(move |kind, meta| {
                if let Some(inner) = weak_exp.upgrade() {
                    let cb = inner
                        .state
                        .borrow()
                        .callbacks
                        .as_ref()
                        .map(|c| Rc::clone(&c.on_export_diagram));
                    if let Some(cb) = cb {
                        cb(kind, meta);
                    }
                }
            }),
        };
        let card_check = card.clone();
        let weak_check = weak_panel.clone();
        let card_mount = card;
        spawn_render_assistant_markdown(
            markdown,
            ctx,
            links,
            gen_token,
            move |expected| {
                weak_check.upgrade().is_some_and(|inner| {
                    inner.state.borrow().assistant_cards.contains_key(&key)
                        && card_check.current_render_generation() == expected
                })
            },
            move |surface, dark, font_size| {
                card_mount.mount_rendered_surface(surface, dark, font_size);
                if let Some(inner) = weak_panel.upgrade() {
                    (AgentPanel { inner }).scroll_to_bottom_if_sticky();
                }
            },
        );
    }

    fn send_approval_decision(&self, id: ApprovalId, decision: ApprovalDecision) {
        let sent = self
            .inner
            .state
            .borrow()
            .active_client
            .as_ref()
            .is_some_and(|client| client.decide(id, decision));
        if !sent {
            self.show_error_banner(tr(Key::AgentErrTransportClosed));
        }
    }

    fn selected_profile(&self) -> Option<AgentProfile> {
        let st = self.inner.state.borrow();
        st.selected_profile_id
            .as_deref()
            .and_then(|id| st.structured_profiles.iter().find(|p| p.id == id))
            .or_else(|| st.structured_profiles.first())
            .cloned()
    }

    fn ensure_persistence(&self) -> AgentPersistenceHandle {
        let mut st = self.inner.state.borrow_mut();
        if let Some(ref h) = st.persistence {
            return h.clone();
        }
        let handle = AgentPersistenceHandle::new();
        let queue = handle.notices();
        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            while let Some(notice) = queue.next().await {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                let super::transcript::SaveNotice::Transcript { id, result } = notice else {
                    (AgentPanel { inner }).emit_toast(tr(Key::AgentPrefsWriteError));
                    continue;
                };
                let mut st = inner.state.borrow_mut();
                if st.active_local_session_id.as_ref() != Some(&id) {
                    continue;
                }
                if result.is_err() {
                    drop(st);
                    (AgentPanel { inner }).show_error_banner(tr(Key::AgentTranscriptWriteError));
                } else if !st.truncated {
                    st.truncated = true;
                    inner.truncated_banner.set_visible(true);
                }
            }
        });
        st.persistence = Some(handle.clone());
        handle
    }

    fn snapshot_transcript(&self) -> Option<PersistedTranscript> {
        let st = self.inner.state.borrow();
        let mut items = Vec::with_capacity(st.timeline_items.len());
        for entry in &st.timeline_items {
            match entry {
                TimelineItemRef::User(card) => {
                    let text = card.text();
                    if text.trim().is_empty() {
                        continue;
                    }
                    items.push(TranscriptEntry::User {
                        text,
                        context_badges: card.context_badges().to_vec(),
                    });
                }
                TimelineItemRef::TraceGroup { steps } => {
                    let mut out_steps = Vec::with_capacity(steps.len());
                    for step in steps {
                        match step {
                            TraceStepRef::Thought(card) => {
                                let text = card.text();
                                if !text.trim().is_empty() {
                                    out_steps.push(TranscriptTraceStep::Thought {
                                        text: sanitize_step_text(&text),
                                    });
                                }
                            }
                            TraceStepRef::Tool(card) => {
                                out_steps.push(TranscriptTraceStep::Tool {
                                    title: card.title(),
                                    tool_kind: card.tool_kind(),
                                    status: Some(card.status()),
                                    output: sanitize_step_text(&card.output_text()),
                                });
                            }
                        }
                    }
                    if !out_steps.is_empty() {
                        items.push(TranscriptEntry::TraceGroup { steps: out_steps });
                    }
                }
                TimelineItemRef::Terminal(meta) => items.push(TranscriptEntry::Assistant {
                    text: String::new(),
                    meta: meta.clone(),
                }),
                TimelineItemRef::Approval(card) => {
                    if card.root().is_visible() {
                        let disp = card
                            .disposition_value()
                            .unwrap_or(ApprovalDisposition::Cancelled);
                        items.push(TranscriptEntry::Approval {
                            title: card.title_text(),
                            disposition: disposition_to_str(disp).to_string(),
                        });
                    }
                }
                TimelineItemRef::Assistant(key) => {
                    if let Some(card) = st.assistant_cards.get(key) {
                        let text = card.raw_text();
                        if text.trim().is_empty() {
                            continue;
                        }
                        items.push(TranscriptEntry::Assistant {
                            text,
                            meta: card.meta_text(),
                        });
                    }
                }
            }
        }
        (!items.is_empty()).then_some(PersistedTranscript {
            version: TRANSCRIPT_VERSION,
            truncated: st.truncated,
            items,
        })
    }

    fn persist_active_transcript(&self) {
        let (core, local_id, gen_id, persistence) = {
            let st = self.inner.state.borrow();
            (
                st.core.clone(),
                st.active_local_session_id.clone(),
                st.session_gen,
                st.persistence.clone(),
            )
        };
        let (Some(core), Some(local_id), Some(persistence)) = (core, local_id, persistence) else {
            return;
        };
        let Some(transcript) = self.snapshot_transcript() else {
            return;
        };
        persistence.save_transcript(
            core,
            local_id,
            gen_id,
            TranscriptWrite::Timeline(transcript),
        );
    }

    fn render_persisted_transcript(&self, transcript: &PersistedTranscript) {
        self.clear_conversation_cards();
        self.inner.state.borrow_mut().truncated = transcript.truncated;
        self.inner
            .truncated_banner
            .set_visible(transcript.truncated);
        if transcript.items.is_empty() {
            return;
        }
        self.ensure_messages_started();
        let mut render_keys = Vec::new();
        for item in &transcript.items {
            match item {
                TranscriptEntry::User {
                    text,
                    context_badges,
                } => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    let card = UserMessageCard::new_with_context(text, context_badges);
                    {
                        let mut st = self.inner.state.borrow_mut();
                        st.user_cards.push(card.clone());
                        st.timeline_items.push(TimelineItemRef::User(card.clone()));
                    }
                    self.inner.messages_box.append(card.root());
                }
                TranscriptEntry::TraceGroup { steps } => {
                    if steps.is_empty() {
                        continue;
                    }
                    let group = TraceGroup::new();
                    let mut step_refs = Vec::with_capacity(steps.len());
                    for step in steps {
                        match step {
                            TranscriptTraceStep::Thought { text } => {
                                if text.trim().is_empty() {
                                    continue;
                                }
                                let card = ThoughtCard::new();
                                card.append_delta(text);
                                group.append_item(
                                    card.root().upcast_ref(),
                                    Some(tr(Key::AgentCardThinkingTitle)),
                                );
                                let mut st = self.inner.state.borrow_mut();
                                let seg = st.next_seg_id;
                                st.next_seg_id = seg.wrapping_add(1);
                                let key = (TurnId(u64::MAX), ItemId(seg), seg);
                                st.thought_cards.insert(key, card.clone());
                                st.thought_order.push(key);
                                step_refs.push(TraceStepRef::Thought(card));
                            }
                            TranscriptTraceStep::Tool {
                                title,
                                tool_kind,
                                status,
                                output,
                            } => {
                                let card = ToolCard::new_from_transcript(
                                    title,
                                    tool_kind.clone(),
                                    status.clone(),
                                    output,
                                );
                                let cur_title = card.current_title();
                                group.append_item(card.root().upcast_ref(), Some(&cur_title));
                                let mut st = self.inner.state.borrow_mut();
                                let seg = st.next_seg_id;
                                st.next_seg_id = seg.wrapping_add(1);
                                let key = (TurnId(u64::MAX), ItemId(seg));
                                st.tool_cards.insert(key, card.clone());
                                st.tool_order.push(key);
                                st.tool_groups.insert(key, group.clone());
                                step_refs.push(TraceStepRef::Tool(card));
                            }
                        }
                    }
                    if !step_refs.is_empty() {
                        group.finalize();
                        {
                            let mut st = self.inner.state.borrow_mut();
                            st.trace_groups.push(group.clone());
                            st.timeline_items
                                .push(TimelineItemRef::TraceGroup { steps: step_refs });
                        }
                        self.inner.messages_box.append(group.root());
                    }
                }
                TranscriptEntry::Approval { title, disposition } => {
                    let disp = disposition_from_str(disposition);
                    let card = ApprovalCard::new_resolved_from_transcript(title, disp);
                    {
                        let mut st = self.inner.state.borrow_mut();
                        let seg = st.next_seg_id;
                        st.next_seg_id = seg.wrapping_add(1);
                        let id = ApprovalId(u64::MAX.saturating_sub(seg));
                        st.approval_cards.insert(id, card.clone());
                        st.approval_order.push(id);
                        st.timeline_items
                            .push(TimelineItemRef::Approval(card.clone()));
                    }
                    self.inner.messages_box.append(card.root());
                }
                TranscriptEntry::Assistant { text, meta } => {
                    if text.trim().is_empty() {
                        if !meta.is_empty() {
                            self.append_terminal(meta);
                        }
                        continue;
                    }
                    let weak_copy = Rc::downgrade(&self.inner);
                    let weak_ins = Rc::downgrade(&self.inner);
                    let card = AssistantMessageCard::new(
                        Rc::new(move || {
                            if let Some(inner) = weak_copy.upgrade() {
                                (AgentPanel { inner })
                                    .emit_toast(tr(Key::AgentCardCopiedReplyToast));
                            }
                        }),
                        Rc::new(move |raw_md| {
                            if let Some(inner) = weak_ins.upgrade() {
                                let cb = inner
                                    .state
                                    .borrow()
                                    .callbacks
                                    .as_ref()
                                    .map(|c| Rc::clone(&c.on_insert_reply));
                                if let Some(cb) = cb {
                                    cb(raw_md);
                                }
                            }
                        }),
                    );
                    card.append_delta(text);
                    if !meta.trim().is_empty() {
                        card.set_turn_meta(meta);
                    }
                    let key = {
                        let mut st = self.inner.state.borrow_mut();
                        let seg = st.next_seg_id;
                        st.next_seg_id = seg.wrapping_add(1);
                        let key = (TurnId(u64::MAX), ItemId(seg), seg);
                        st.assistant_cards.insert(key, card.clone());
                        st.assistant_order.push(key);
                        st.timeline_items.push(TimelineItemRef::Assistant(key));
                        key
                    };
                    self.inner.messages_box.append(card.root());
                    render_keys.push(key);
                }
            }
        }
        for key in render_keys {
            self.schedule_rich_render_for_key(key);
        }
        // 回放完成后自动吸底到最新消息，且不锁死用户后续向上回看。
        self.inner.auto_scroll.set(true);
        self.scroll_to_bottom_if_sticky();
    }

    fn cancel_snapshot(&self) {
        let mut st = self.inner.state.borrow_mut();
        if let Some(flag) = st.snapshot_cancel_flag.take() {
            flag.store(true, Ordering::Release);
        }
        if let Some(id) = st.prepared_local_id.take()
            && let (Some(core), Some(h)) = (&st.core, &st.persistence)
        {
            h.mark_state(core.clone(), id, st.session_gen, "cancelled".into(), None);
        }
    }

    fn close_active_session_internal(&self) {
        self.cancel_snapshot();
        self.detach_client();
        self.inner.truncated_banner.set_visible(false);
        let mut st = self.inner.state.borrow_mut();
        st.truncated = false;
        st.active_local_session_id = None;
        st.active_external_session_id = None;
        st.active_session_profile_id = None;
        st.active_adapter = None;
        st.needs_resume = false;
        st.resume_blocked = false;
        st.deferred_profiles = None;
    }

    fn detach_client(&self) {
        let mut st = self.inner.state.borrow_mut();
        st.session_gen = st.session_gen.wrapping_add(1);
        st.active_turn = None;
        st.preconnected_handle_live = false;
        st.pending_cancel = false;
        st.pending_permission = false;
        st.protocol_ready = false;
        st.controls_busy = false;
        st.active_client.take();
    }

    fn restore_pending_first_turn_draft(&self) {
        let draft = self
            .inner
            .state
            .borrow_mut()
            .pending_first_turn_draft
            .take();
        let Some(draft) = draft else {
            return;
        };
        self.inner
            .welcome_box
            .set_visible(!self.inner.state.borrow().has_messages);
        let buf = self.inner.input_view.buffer();
        let (s, e) = buf.bounds();
        if buf.text(&s, &e, true).trim().is_empty() && !draft.raw_text.trim().is_empty() {
            buf.set_text(&draft.raw_text);
        }
        if !draft.chips.is_empty() {
            let mut st = self.inner.state.borrow_mut();
            if st.context_chips.is_empty() {
                st.context_chips = draft.chips;
                drop(st);
                self.rebuild_context_chips_ui();
            }
        }
    }

    fn ensure_messages_started(&self) {
        let mut st = self.inner.state.borrow_mut();
        if !st.has_messages {
            st.has_messages = true;
            self.inner.welcome_box.set_visible(false);
        }
    }

    fn append_user_card(&self, text: &str, context_badges: &[String]) -> UserMessageCard {
        self.ensure_messages_started();
        self.seal_open_text_segment();
        self.seal_open_thought_segment();
        self.finalize_active_trace_group();
        let card = UserMessageCard::new_with_context(text, context_badges);
        {
            let mut st = self.inner.state.borrow_mut();
            st.user_cards.push(card.clone());
            st.timeline_items.push(TimelineItemRef::User(card.clone()));
        }
        self.inner.messages_box.append(card.root());
        self.inner.auto_scroll.set(true);
        self.scroll_to_bottom_if_sticky();
        card
    }

    fn clear_conversation_cards(&self) {
        let (assistants, approvals) = {
            let mut st = self.inner.state.borrow_mut();
            st.has_messages = false;
            st.active_text_seg = None;
            st.active_thought_seg = None;
            st.active_trace_group = None;
            st.active_trace_timeline_idx = None;
            st.timeline_items.clear();
            st.trace_groups.clear();
            st.user_cards.clear();
            st.assistant_order.clear();
            st.last_assistant_by_turn.clear();
            st.thought_cards.clear();
            st.thought_order.clear();
            st.tool_cards.clear();
            st.tool_order.clear();
            st.tool_groups.clear();
            st.approval_order.clear();
            (
                std::mem::take(&mut st.assistant_cards),
                std::mem::take(&mut st.approval_cards),
            )
        };
        for card in assistants.into_values() {
            card.clear_callbacks();
        }
        for card in approvals.into_values() {
            card.clear_callbacks();
        }
        clear_box(&self.inner.messages_box);
        self.inner.welcome_box.set_visible(true);
        self.inner.messages_box.append(&self.inner.welcome_box);
        self.inner.auto_scroll.set(true);
    }

    fn sync_stack_page(&self) {
        let (has_vault, has_profiles) = {
            let st = self.inner.state.borrow();
            (
                st.core.is_some() && st.vault_root.is_some(),
                !st.structured_profiles.is_empty() || st.active_local_session_id.is_some(),
            )
        };
        let page = if !has_vault {
            "no_vault"
        } else if !has_profiles {
            "no_profile"
        } else {
            "chat"
        };
        self.inner.stack.set_visible_child_name(page);
    }

    fn sync_phase_ui(&self) {
        let (phase, model_opt) = {
            let st = self.inner.state.borrow();
            (
                st.phase,
                st.session_model
                    .as_ref()
                    .map(|m| m.0.trim().to_string())
                    .filter(|s| !s.is_empty()),
            )
        };
        let (label_key, dot_cls, show_dot, show_hint) = match phase {
            PanelSessionPhase::Idle => (
                Key::AgentPanelStatusIdle,
                "hortus-agent-dot-idle",
                false,
                false,
            ),
            PanelSessionPhase::Preconnecting => (
                Key::AgentPanelStatusConnecting,
                "hortus-agent-dot-running",
                true,
                true,
            ),
            PanelSessionPhase::Snapshotting => (
                Key::AgentPanelStatusSnapshotting,
                "hortus-agent-dot-running",
                true,
                true,
            ),
            PanelSessionPhase::Connecting => (
                Key::AgentPanelStatusConnecting,
                "hortus-agent-dot-running",
                true,
                true,
            ),
            PanelSessionPhase::Ready => (
                Key::AgentPanelStatusReady,
                "hortus-agent-dot-ready",
                false,
                false,
            ),
            PanelSessionPhase::Running => (
                Key::AgentPanelStatusRunning,
                "hortus-agent-dot-running",
                true,
                true,
            ),
            PanelSessionPhase::AwaitingApproval => (
                Key::AgentPanelStatusAwaitingApproval,
                "hortus-agent-dot-warn",
                true,
                true,
            ),
            PanelSessionPhase::Cancelling => (
                Key::AgentPanelStatusCancelling,
                "hortus-agent-dot-warn",
                true,
                true,
            ),
            PanelSessionPhase::Exited => (
                Key::AgentPanelStatusExited,
                "hortus-agent-dot-idle",
                true,
                true,
            ),
            PanelSessionPhase::Failed => (
                Key::AgentPanelStatusFailed,
                "hortus-agent-dot-err",
                true,
                true,
            ),
        };
        let phase_text = tr(label_key);
        for cls in [
            "hortus-agent-dot-idle",
            "hortus-agent-dot-ready",
            "hortus-agent-dot-running",
            "hortus-agent-dot-warn",
            "hortus-agent-dot-err",
        ] {
            self.inner.status_dot.remove_css_class(cls);
        }
        self.inner.status_dot.add_css_class(dot_cls);
        self.inner.status_dot.set_visible(show_dot);

        self.inner.phase_hint.set_text(phase_text);
        self.inner.phase_hint.set_visible(show_hint);

        let tooltip = match model_opt {
            Some(model) => format!("{phase_text} · {model}"),
            None => phase_text.to_string(),
        };
        self.inner.status_box.set_tooltip_text(Some(&tooltip));
        self.inner.profile_combo.set_tooltip_text(Some(&tooltip));
        self.inner
            .perm_btn
            .set_sensitive(!self.inner.state.borrow().pending_permission);
        self.sync_controls_ui();
        self.sync_composer_input_state();
        if !phase.has_active_turn() {
            let deferred = self.inner.state.borrow_mut().deferred_profiles.take();
            if let Some((profiles, default)) = deferred {
                self.set_profiles(profiles, default);
            }
        }
    }

    fn sync_composer_input_state(&self) {
        let buf = self.inner.input_view.buffer();
        let (start, end) = buf.bounds();
        let text = buf.text(&start, &end, true);
        let has_any_char = !text.is_empty();
        let has_non_ws = !text.trim().is_empty();
        let show_placeholder = !has_any_char && !self.inner.ime_preediting.get();
        self.inner.placeholder_label.set_visible(show_placeholder);

        let busy = self.inner.state.borrow().phase.is_busy();
        if busy {
            self.inner
                .send_stop_btn
                .set_icon_name("media-playback-stop-symbolic");
            self.inner
                .send_stop_btn
                .set_tooltip_text(Some(tr(Key::AgentPanelStopTooltip)));
            self.inner
                .send_stop_btn
                .remove_css_class("suggested-action");
            self.inner
                .send_stop_btn
                .remove_css_class("hortus-agent-send-idle");
            self.inner.send_stop_btn.add_css_class("destructive-action");
        } else {
            self.inner.send_stop_btn.set_icon_name("go-up-symbolic");
            self.inner
                .send_stop_btn
                .set_tooltip_text(Some(tr(Key::AgentPanelSendTooltip)));
            self.inner
                .send_stop_btn
                .remove_css_class("destructive-action");
            if has_non_ws {
                self.inner
                    .send_stop_btn
                    .remove_css_class("hortus-agent-send-idle");
                self.inner.send_stop_btn.add_css_class("suggested-action");
            } else {
                self.inner
                    .send_stop_btn
                    .remove_css_class("suggested-action");
                self.inner
                    .send_stop_btn
                    .add_css_class("hortus-agent-send-idle");
            }
        }
    }

    /// 用户点击「重试连接」后主动发起一次重新连接（绝不自动死循环重试）。
    pub fn retry_connection(&self) {
        if self.inner.stack.visible_child_name().as_deref() != Some("chat") {
            return;
        }
        let Some(profile) = self.selected_profile() else {
            self.show_error_banner(tr(Key::AgentErrNoProfileSelected));
            return;
        };
        if self.has_active_turn() {
            return;
        }
        self.clear_error_banner();
        if self.inner.state.borrow().active_local_session_id.is_some() {
            self.resume_bound(profile, false);
        } else {
            self.start_session_actor(profile, SessionStartMode::Preconnect);
        }
    }

    fn show_resume_block(&self, text: &str) {
        self.show_error_banner(text);
        self.inner.start_new_btn.set_visible(true);
    }

    fn show_error_banner(&self, text: &str) {
        self.show_error_banner_with_retry(text, false);
    }

    fn show_error_banner_with_retry(&self, text: &str, show_retry: bool) {
        self.inner.state.borrow_mut().last_error = Some(text.to_string());
        self.inner.error_label.set_text(text);
        self.inner.start_new_btn.set_visible(false);
        self.inner.retry_err_btn.set_visible(show_retry);
        self.inner.error_revealer.set_reveal_child(true);
    }

    fn clear_error_banner(&self) {
        self.inner.state.borrow_mut().last_error = None;
        self.inner.error_label.set_text("");
        self.inner.start_new_btn.set_visible(false);
        self.inner.retry_err_btn.set_visible(false);
        self.inner.error_revealer.set_reveal_child(false);
    }

    fn scroll_to_bottom_if_sticky(&self) {
        if !self.inner.auto_scroll.get() || self.inner.scroll_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(&self.inner);
        glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else { return };
            inner.scroll_pending.set(false);
            if !inner.auto_scroll.get() {
                return;
            }
            let adj = inner.scroll.vadjustment();
            let target = (adj.upper() - adj.page_size()).max(adj.lower());
            inner.suppressing_scroll.set(true);
            adj.set_value(target);
            inner.suppressing_scroll.set(false);
        });
    }

    fn emit_changes_dirty(&self) {
        self.inner.state.borrow_mut().last_changes_notify = Some(Instant::now());
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_changes_dirty));
        if let Some(cb) = cb {
            cb();
        }
    }

    fn emit_changes_dirty_throttled(&self) {
        let now = Instant::now();
        let should_fire = {
            let mut st = self.inner.state.borrow_mut();
            let ok = st
                .last_changes_notify
                .is_none_or(|prev| now.saturating_duration_since(prev) >= CHANGES_DIRTY_THROTTLE);
            if ok {
                st.last_changes_notify = Some(now);
            }
            ok
        };
        if should_fire {
            let cb = self
                .inner
                .state
                .borrow()
                .callbacks
                .as_ref()
                .map(|c| Rc::clone(&c.on_changes_dirty));
            if let Some(cb) = cb {
                cb();
            }
        }
    }

    fn emit_turn_settled(&self) {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_turn_settled));
        if let Some(cb) = cb {
            cb();
        }
    }

    fn emit_toast(&self, msg: &str) {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_toast));
        if let Some(cb) = cb {
            cb(msg.to_string());
        }
    }

    #[cfg(test)]
    pub fn strong_count(&self) -> usize {
        Rc::strong_count(&self.inner)
    }

    #[cfg(test)]
    pub fn downgrade(&self) -> AgentPanelWeak {
        AgentPanelWeak(Rc::downgrade(&self.inner))
    }

    #[cfg(test)]
    pub fn visible_stack_page(&self) -> String {
        self.inner
            .stack
            .visible_child_name()
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub fn new_session_guidance_visible(&self) -> bool {
        self.inner.start_new_btn.is_visible() && self.error_banner_visible()
    }

    #[cfg(test)]
    pub fn last_error(&self) -> Option<String> {
        self.inner.state.borrow().last_error.clone()
    }

    #[cfg(test)]
    pub fn retry_connection_button(&self) -> &gtk4::Button {
        &self.inner.retry_err_btn
    }

    #[cfg(test)]
    pub fn error_banner_visible(&self) -> bool {
        self.inner.error_revealer.reveals_child()
    }

    #[cfg(test)]
    pub fn confirmed_model_text(&self) -> String {
        self.inner
            .state
            .borrow()
            .session_model
            .as_ref()
            .map(|m| m.0.trim().to_string())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub fn selected_profile_id(&self) -> Option<String> {
        self.inner.state.borrow().selected_profile_id.clone()
    }

    #[cfg(test)]
    pub fn set_hortus_cli_command_for_test(&self, cmd: String) {
        self.inner.state.borrow_mut().hortus_cli_command_override = Some(cmd);
    }

    #[cfg(test)]
    pub fn trace_groups(&self) -> Vec<TraceGroup> {
        self.inner.state.borrow().trace_groups.clone()
    }

    #[cfg(test)]
    pub fn messages_box(&self) -> &gtk4::Box {
        &self.inner.messages_box
    }

    #[cfg(test)]
    pub fn scroll_widget(&self) -> &gtk4::ScrolledWindow {
        &self.inner.scroll
    }

    #[cfg(test)]
    pub fn flush_persistence_for_test(&self) {
        let st = self.inner.state.borrow();
        if st.active_client.is_none() {
            // 等已关闭的会话发出最后的状态写入，仅供测试断言。
            drop(st.session_lock.lock().unwrap());
        }
        if let Some(p) = self.inner.state.borrow().persistence.clone() {
            p.flush_sync();
        }
    }

    #[cfg(test)]
    pub fn placeholder_visible(&self) -> bool {
        self.inner.placeholder_label.is_visible()
    }

    #[cfg(test)]
    pub fn phase_hint_visible(&self) -> bool {
        self.inner.phase_hint.is_visible()
    }

    #[cfg(test)]
    pub fn status_dot_visible(&self) -> bool {
        self.inner.status_dot.is_visible()
    }

    #[cfg(test)]
    pub fn status_box(&self) -> &gtk4::Box {
        &self.inner.status_box
    }

    #[cfg(test)]
    pub fn profile_combo(&self) -> &gtk4::DropDown {
        &self.inner.profile_combo
    }

    #[cfg(test)]
    pub fn topbar_actions_box(&self) -> &gtk4::Box {
        &self.inner.topbar_actions
    }

    #[cfg(test)]
    pub fn more_menu_button(&self) -> &gtk4::MenuButton {
        &self.inner.more_btn
    }

    #[cfg(test)]
    pub fn more_menu_buttons(&self) -> (&gtk4::Button, &gtk4::Button) {
        (&self.inner.menu_changes_btn, &self.inner.menu_settings_btn)
    }

    #[cfg(test)]
    pub fn input_scroll(&self) -> &gtk4::ScrolledWindow {
        &self.inner.input_scroll
    }

    #[cfg(test)]
    pub fn welcome_box(&self) -> &gtk4::Box {
        &self.inner.welcome_box
    }

    #[cfg(test)]
    pub fn set_phase_for_test(&self, phase: PanelSessionPhase) {
        self.inner.state.borrow_mut().phase = phase;
        self.sync_phase_ui();
    }

    #[cfg(test)]
    pub fn set_permission_mode_for_test(&self, mode: PermissionMode) {
        self.set_permission_mode(mode);
    }

    #[cfg(test)]
    pub fn apply_composer_breakpoints_for_test(&self, width: i32) {
        self.apply_composer_breakpoints(width);
    }

    #[cfg(test)]
    pub fn session_controls(&self) -> SessionControls {
        self.inner.state.borrow().session_controls.clone()
    }

    #[cfg(test)]
    pub fn model_button(&self) -> &gtk4::MenuButton {
        &self.inner.model_btn
    }

    #[cfg(test)]
    pub fn model_label_text(&self) -> String {
        self.inner.model_label.text().to_string()
    }

    #[cfg(test)]
    pub fn model_menu_box(&self) -> &gtk4::Box {
        &self.inner.model_menu_box
    }

    #[cfg(test)]
    pub fn model_popover(&self) -> &gtk4::Popover {
        &self.inner.model_popover
    }

    #[cfg(test)]
    pub fn model_search_entry(&self) -> &gtk4::SearchEntry {
        &self.inner.model_search_entry
    }

    #[cfg(test)]
    pub fn model_scroll(&self) -> &gtk4::ScrolledWindow {
        &self.inner.model_scroll
    }

    #[cfg(test)]
    pub fn thought_button(&self) -> &gtk4::MenuButton {
        &self.inner.thought_btn
    }

    #[cfg(test)]
    pub fn thought_label_text(&self) -> String {
        self.inner.thought_label.text().to_string()
    }

    #[cfg(test)]
    pub fn thought_menu_box(&self) -> &gtk4::Box {
        &self.inner.thought_menu_box
    }

    #[cfg(test)]
    pub fn thought_popover(&self) -> &gtk4::Popover {
        &self.inner.thought_popover
    }

    #[cfg(test)]
    pub fn thought_scroll(&self) -> &gtk4::ScrolledWindow {
        &self.inner.thought_scroll
    }

    #[cfg(test)]
    pub fn combined_mt_button(&self) -> &gtk4::MenuButton {
        &self.inner.combined_mt_btn
    }

    #[cfg(test)]
    pub fn combined_mt_label_text(&self) -> String {
        self.inner.combined_mt_label.text().to_string()
    }

    #[cfg(test)]
    pub fn combined_mt_menu_box(&self) -> &gtk4::Box {
        &self.inner.combined_mt_menu_box
    }

    #[cfg(test)]
    pub fn combined_mt_popover(&self) -> &gtk4::Popover {
        &self.inner.combined_mt_popover
    }

    #[cfg(test)]
    pub fn combined_mt_search_entry(&self) -> &gtk4::SearchEntry {
        &self.inner.combined_mt_search_entry
    }

    #[cfg(test)]
    pub fn combined_mt_scroll(&self) -> &gtk4::ScrolledWindow {
        &self.inner.combined_mt_scroll
    }

    #[cfg(test)]
    pub fn sync_phase_ui_for_test(&self) {
        self.sync_phase_ui();
    }

    #[cfg(test)]
    pub fn attach_button(&self) -> &gtk4::MenuButton {
        &self.inner.attach_btn
    }

    #[cfg(test)]
    pub fn perm_button(&self) -> &gtk4::MenuButton {
        &self.inner.perm_btn
    }

    #[cfg(test)]
    pub fn perm_icon(&self) -> &gtk4::Image {
        &self.inner.perm_icon
    }

    #[cfg(test)]
    pub fn perm_label(&self) -> &gtk4::Label {
        &self.inner.perm_label
    }

    #[cfg(test)]
    pub fn perm_chevron(&self) -> &gtk4::Image {
        &self.inner.perm_chevron
    }

    #[cfg(test)]
    pub fn perm_menu_buttons(&self) -> (&gtk4::Button, &gtk4::Button, &gtk4::Button) {
        (
            &self.inner.perm_ask_btn,
            &self.inner.perm_auto_btn,
            &self.inner.perm_readonly_btn,
        )
    }

    #[cfg(test)]
    pub fn user_card_texts(&self) -> Vec<String> {
        self.inner
            .state
            .borrow()
            .user_cards
            .iter()
            .map(UserMessageCard::text)
            .collect()
    }

    #[cfg(test)]
    pub fn user_cards(&self) -> Vec<UserMessageCard> {
        self.inner.state.borrow().user_cards.clone()
    }

    #[cfg(test)]
    pub fn context_chips(&self) -> Vec<ContextChip> {
        self.inner.state.borrow().context_chips.clone()
    }

    #[cfg(test)]
    pub fn add_note_button(&self) -> &gtk4::Button {
        &self.inner.add_note_btn
    }

    #[cfg(test)]
    pub fn add_selection_button(&self) -> &gtk4::Button {
        &self.inner.add_selection_btn
    }

    #[cfg(test)]
    pub fn assistant_cards_snapshot(&self) -> Vec<(String, String)> {
        let st = self.inner.state.borrow();
        st.assistant_order
            .iter()
            .filter_map(|k| st.assistant_cards.get(k))
            .map(|c| (c.raw_text(), c.meta_text()))
            .collect()
    }

    #[cfg(test)]
    pub fn assistant_cards(&self) -> Vec<AssistantMessageCard> {
        let st = self.inner.state.borrow();
        st.assistant_order
            .iter()
            .filter_map(|k| st.assistant_cards.get(k).cloned())
            .collect()
    }

    #[cfg(test)]
    pub fn thought_cards(&self) -> Vec<ThoughtCard> {
        let st = self.inner.state.borrow();
        st.thought_order
            .iter()
            .filter_map(|k| st.thought_cards.get(k).cloned())
            .collect()
    }

    #[cfg(test)]
    pub fn tool_cards(&self) -> Vec<ToolCard> {
        let st = self.inner.state.borrow();
        st.tool_order
            .iter()
            .filter_map(|k| st.tool_cards.get(k).cloned())
            .collect()
    }

    #[cfg(test)]
    pub fn approval_cards(&self) -> Vec<ApprovalCard> {
        let st = self.inner.state.borrow();
        st.approval_order
            .iter()
            .filter_map(|k| st.approval_cards.get(k).cloned())
            .collect()
    }

    #[cfg(test)]
    pub fn history_popover(&self) -> &HistoryPopover {
        &self.inner.history_popover
    }

    #[cfg(test)]
    pub fn history_button(&self) -> &gtk4::MenuButton {
        &self.inner.history_btn
    }

    #[cfg(test)]
    pub fn active_session_title_for_test(&self) -> Option<String> {
        self.inner.state.borrow().active_session_title.clone()
    }

    #[cfg(test)]
    pub fn active_local_session_id_for_test(&self) -> Option<String> {
        self.inner.state.borrow().active_local_session_id.clone()
    }

    #[cfg(test)]
    pub fn bind_session_for_test(&self, id: &str, title: Option<&str>, phase: PanelSessionPhase) {
        let mut st = self.inner.state.borrow_mut();
        st.active_local_session_id = Some(id.to_string());
        st.active_session_title = title.map(str::to_string);
        st.phase = phase;
        st.has_messages = true;
        drop(st);
        self.sync_phase_ui();
    }

    #[cfg(test)]
    pub fn send_stop_button(&self) -> &gtk4::Button {
        &self.inner.send_stop_btn
    }

    #[cfg(test)]
    pub fn input_view(&self) -> &gtk4::TextView {
        &self.inner.input_view
    }

    #[cfg(test)]
    pub fn placeholder_label(&self) -> &gtk4::Label {
        &self.inner.placeholder_label
    }

    #[cfg(test)]
    pub fn more_popover(&self) -> &gtk4::Popover {
        &self.inner.more_popover
    }

    #[cfg(test)]
    pub fn set_ime_preediting_for_test(&self, active: bool) {
        self.inner.ime_preediting.set(active);
        self.sync_composer_input_state();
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

fn has_visible_popover_descendant(widget: &gtk4::Widget) -> bool {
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

fn resolve_current_model_display(
    controls: &SessionControls,
    fallback_model: Option<&str>,
) -> Option<String> {
    if let Some(cur_id) = controls
        .current_model_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(opt) = controls.models.iter().find(|m| m.id == cur_id) {
            let label = model_option_label(opt);
            if !label.is_empty() {
                return Some(label.to_string());
            }
        }
        return Some(cur_id.to_string());
    }
    fallback_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn resolve_current_thought_display(controls: &SessionControls) -> Option<String> {
    if let Some(cur_id) = controls
        .current_thought_level_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(opt) = controls.thought_levels.iter().find(|t| t.id == cur_id) {
            let label = raw_thought_level_label(opt);
            if !label.is_empty() {
                return Some(label.to_string());
            }
        }
        return Some(cur_id.to_string());
    }
    None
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

fn count_duplicate_model_labels(models: &[hortus_agent::ModelOption]) -> HashMap<String, usize> {
    let mut counts = HashMap::with_capacity(models.len());
    for opt in models {
        let label = model_option_label(opt);
        if !label.is_empty() {
            *counts.entry(label.to_string()).or_insert(0) += 1;
        }
    }
    counts
}

struct FramelessMenuTrigger {
    button: gtk4::MenuButton,
    label: gtk4::Label,
    popover: gtk4::Popover,
    search_entry: Option<gtk4::SearchEntry>,
    scroll: gtk4::ScrolledWindow,
    menu_box: gtk4::Box,
}

fn build_frameless_menu_trigger(
    initial_text: &str,
    tooltip: &str,
    extra_css: &str,
    max_chars: i32,
    searchable: bool,
) -> FramelessMenuTrigger {
    let popover = gtk4::Popover::new();
    popover.add_css_class("hortus-agent-composer-popover");
    popover.set_autohide(true);
    popover.set_has_arrow(true);
    popover.set_position(gtk4::PositionType::Top);

    let menu_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .max_content_height(POPOVER_MAX_CONTENT_HEIGHT)
        .max_content_width(POPOVER_MAX_CONTENT_WIDTH)
        .child(&menu_box)
        .build();
    scroll.add_css_class("hortus-agent-popover-scroll");

    let search_entry = if searchable {
        let container = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let entry = gtk4::SearchEntry::builder()
            .placeholder_text(tr(Key::AgentControlModelSearchPlaceholder))
            .hexpand(true)
            .visible(false)
            .build();
        entry.add_css_class("hortus-agent-popover-search");
        entry.set_search_delay(0);
        container.append(&entry);
        container.append(&scroll);
        popover.set_child(Some(&container));
        Some(entry)
    } else {
        popover.set_child(Some(&scroll));
        None
    };

    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    row.set_valign(gtk4::Align::Center);
    let label = gtk4::Label::new(Some(initial_text));
    label.set_single_line_mode(true);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_width_chars(0);
    label.set_max_width_chars(max_chars);
    let chevron = gtk4::Image::from_icon_name("pan-down-symbolic");
    chevron.set_pixel_size(11);
    chevron.add_css_class("hortus-agent-mt-chevron");
    row.append(&label);
    row.append(&chevron);

    let button = gtk4::MenuButton::builder()
        .child(&row)
        .tooltip_text(tooltip)
        .popover(&popover)
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Center)
        .hexpand(false)
        .build();
    button.add_css_class("flat");
    button.add_css_class("hortus-agent-mt-btn");
    button.add_css_class(extra_css);
    FramelessMenuTrigger {
        button,
        label,
        popover,
        search_entry,
        scroll,
        menu_box,
    }
}

fn build_popover_empty_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.add_css_class("hortus-agent-popover-empty");
    label.add_css_class("dim-label");
    label.set_xalign(0.0);
    label.set_single_line_mode(true);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_visible(false);
    label
}

fn build_attach_menu_item(
    icon_name: &str,
    label_text: &str,
    tooltip: &str,
) -> (gtk4::Button, gtk4::Label) {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let icon = gtk4::Image::from_icon_name(icon_name);
    icon.set_pixel_size(14);
    let label = gtk4::Label::new(Some(label_text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    let tag = gtk4::Label::new(None);
    tag.add_css_class("hortus-agent-popover-tag");
    tag.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    tag.set_max_width_chars(18);
    tag.set_visible(false);
    row.append(&icon);
    row.append(&label);
    row.append(&tag);
    let btn = gtk4::Button::builder()
        .child(&row)
        .tooltip_text(tooltip)
        .build();
    btn.add_css_class("flat");
    btn.add_css_class("hortus-agent-popover-item");
    btn.set_hexpand(true);
    (btn, tag)
}

fn build_checkable_popover_item(label_text: &str, checked: bool) -> (gtk4::Button, gtk4::Image) {
    build_checkable_popover_item_with_meta(label_text, None, None, checked)
}

fn build_checkable_popover_item_with_meta(
    label_text: &str,
    badge_text: Option<&str>,
    tooltip: Option<&str>,
    checked: bool,
) -> (gtk4::Button, gtk4::Image) {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let label = gtk4::Label::new(Some(label_text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_single_line_mode(true);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_max_width_chars(POPOVER_ITEM_MAX_WIDTH_CHARS);
    row.append(&label);
    if let Some(badge) = badge_text.map(str::trim).filter(|s| !s.is_empty()) {
        let tag = gtk4::Label::new(Some(badge));
        tag.add_css_class("hortus-agent-popover-tag");
        tag.set_valign(gtk4::Align::Center);
        tag.set_single_line_mode(true);
        tag.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        tag.set_max_width_chars(POPOVER_PROVIDER_TAG_MAX_WIDTH_CHARS);
        row.append(&tag);
    }
    let check = gtk4::Image::from_icon_name("object-select-symbolic");
    check.set_pixel_size(12);
    check.set_opacity(if checked { 1.0 } else { 0.0 });
    row.append(&check);
    let btn = gtk4::Button::builder().child(&row).build();
    if let Some(tip) = tooltip.map(str::trim).filter(|s| !s.is_empty()) {
        btn.set_tooltip_text(Some(tip));
    }
    btn.add_css_class("flat");
    btn.add_css_class("hortus-agent-popover-item");
    btn.set_hexpand(true);
    (btn, check)
}

fn build_agent_more_menu_item(icon_name: &str, label_text: &str) -> gtk4::Button {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let icon = gtk4::Image::from_icon_name(icon_name);
    icon.set_pixel_size(14);
    let label = gtk4::Label::new(Some(label_text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    row.append(&icon);
    row.append(&label);
    let btn = gtk4::Button::builder().child(&row).build();
    btn.add_css_class("flat");
    btn.add_css_class("hortus-agent-more-menu-item");
    btn.set_hexpand(true);
    btn
}

fn install_ellipsized_dropdown_factory(dropdown: &gtk4::DropDown, min_chars: i32, max_chars: i32) {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(move |_, obj| {
        let Some(item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_single_line_mode(true);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        label.set_width_chars(min_chars);
        label.set_max_width_chars(max_chars);
        item.set_child(Some(&label));
    });
    factory.connect_bind(|_, obj| {
        let Some(item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let text = item
            .item()
            .and_downcast::<gtk4::StringObject>()
            .map(|s| s.string().to_string())
            .unwrap_or_default();
        if let Some(label) = item.child().and_downcast::<gtk4::Label>() {
            label.set_text(&text);
        }
    });
    dropdown.set_factory(Some(&factory));

    // 弹出列表项使用完整文字，避免被按钮侧的紧凑省略宽度截断。
    let list_factory = gtk4::SignalListItemFactory::new();
    list_factory.connect_setup(|_, obj| {
        let Some(item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_single_line_mode(true);
        item.set_child(Some(&label));
    });
    list_factory.connect_bind(|_, obj| {
        let Some(item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let text = item
            .item()
            .and_downcast::<gtk4::StringObject>()
            .map(|s| s.string().to_string())
            .unwrap_or_default();
        if let Some(label) = item.child().and_downcast::<gtk4::Label>() {
            label.set_text(&text);
        }
    });
    dropdown.set_list_factory(Some(&list_factory));
}

fn build_empty_state_page(
    icon_name: &str,
    title: &str,
    hint: &str,
    actions: Option<&gtk4::Box>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.set_valign(gtk4::Align::Center);
    page.set_halign(gtk4::Align::Center);
    page.set_margin_start(12);
    page.set_margin_end(12);
    page.set_vexpand(true);

    let icon = gtk4::Image::from_icon_name(icon_name);
    icon.set_pixel_size(36);
    icon.add_css_class("dim-label");

    let title_lbl = gtk4::Label::new(Some(title));
    title_lbl.add_css_class("heading");
    title_lbl.set_wrap(true);
    title_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    title_lbl.set_justify(gtk4::Justification::Center);

    let hint_lbl = gtk4::Label::new(Some(hint));
    hint_lbl.add_css_class("dim-label");
    hint_lbl.set_wrap(true);
    hint_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    hint_lbl.set_justify(gtk4::Justification::Center);

    page.append(&icon);
    page.append(&title_lbl);
    page.append(&hint_lbl);
    if let Some(actions) = actions {
        actions.set_margin_top(4);
        page.append(actions);
    }
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_panel_drops_without_reference_cycle() {
        crate::platform::style::run_on_gtk_test_thread(
            "agent_panel_drops_without_reference_cycle",
            || {
                let panel = AgentPanel::new();
                let weak = panel.downgrade();
                assert_eq!(panel.visible_stack_page(), "no_vault");
                assert_eq!(panel.phase(), PanelSessionPhase::Idle);

                panel.set_callbacks(AgentPanelCallbacks {
                    on_open_settings: Rc::new(|| {}),
                    on_open_changes: Rc::new(|| {}),
                    on_changes_dirty: Rc::new(|| {}),
                    on_turn_settled: Rc::new(|| {}),
                    on_toast: Rc::new(|_| {}),
                    on_open_note: Rc::new(|_, _| {}),
                    on_open_tag: Rc::new(|_| {}),
                    on_open_external: Rc::new(|_| {}),
                    on_export_diagram: Rc::new(|_, _| {}),
                    on_query_active_note: Rc::new(|| None),
                    on_query_active_selection: Rc::new(|| None),
                    on_insert_reply: Rc::new(|_| {}),
                });
                assert!(panel.context_chips().is_empty());
                assert!(panel.user_cards().is_empty());
                assert!(!panel.perm_icon().is_visible());
                assert!(panel.perm_label().is_visible());
                assert!(panel.perm_chevron().is_visible());
                assert!(panel.perm_icon().icon_name().is_none());
                assert!(panel.perm_icon().paintable().is_some());
                let attach_img = panel
                    .attach_button()
                    .child()
                    .and_downcast::<gtk4::Image>()
                    .expect("attach_btn child should be gtk4::Image");
                assert_eq!(attach_img.pixel_size(), 12);
                panel.apply_composer_breakpoints_for_test(240);
                assert!(panel.perm_icon().is_visible());
                assert!(!panel.perm_label().is_visible());
                assert!(!panel.perm_chevron().is_visible());
                panel.apply_composer_breakpoints_for_test(360);
                assert!(!panel.perm_icon().is_visible());
                assert!(panel.perm_label().is_visible());
                assert!(panel.perm_chevron().is_visible());
                let _ = (panel.add_note_button(), panel.add_selection_button());
                panel.teardown();
                assert!(panel.assistant_cards().is_empty());
                assert_eq!(panel.strong_count(), 1);
                drop(panel);
                assert_eq!(
                    weak.strong_count(),
                    0,
                    "AgentPanel must drop with zero reference cycles after teardown"
                );
            },
        );
    }
}

#[cfg(test)]
mod hardening_tests {
    use super::*;
    use crate::platform::style::run_on_gtk_test_thread;
    use hortus_agent::{ApprovalOption, ApprovalRequest, StructuredContent, ToolUpdate};

    fn approval(id: u64) -> AgentEvent {
        AgentEvent::ApprovalRequested(ApprovalRequest {
            id: ApprovalId(id),
            turn: TurnId(1),
            item: None,
            title: Some("test".into()),
            options: vec![ApprovalOption {
                kind: ApprovalOptionKind::AllowOnce,
                label: "once".into(),
            }],
        })
    }

    #[test]
    fn l30c_a2_failed_permission_and_decision_restore_pending_approval() {
        run_on_gtk_test_thread("l30c_a2_failure", || {
            let p = AgentPanel::new();
            let mut st = p.inner.state.borrow_mut();
            st.active_turn = Some(TurnId(1));
            st.phase = PanelSessionPhase::Running;
            st.session_permission_mode = PermissionMode::AutoApprove;
            st.selected_permission_mode = PermissionMode::Interactive;
            st.pending_permission = true;
            drop(st);
            p.handle_agent_event(approval(7));
            let card = p.approval_cards().pop().unwrap();
            assert!(!card.root().is_visible());
            let fail = |kind| {
                p.handle_controller_event(ControllerEvent::CommandError {
                    gen_id: 0,
                    kind,
                    error: "temporary".into(),
                    retryable: true,
                })
            };
            fail(CommandKind::Permission);
            assert!(card.root().is_visible());
            assert_eq!(p.phase(), PanelSessionPhase::AwaitingApproval);
            assert_eq!(p.selected_permission_mode(), PermissionMode::AutoApprove);
            card.trigger_option(0);
            assert!(!card.any_button_sensitive());
            fail(CommandKind::Decide(ApprovalId(7)));
            assert!(card.any_button_sensitive());
            p.set_phase_for_test(PanelSessionPhase::Cancelling);
            fail(CommandKind::Cancel);
            assert_eq!(p.phase(), PanelSessionPhase::AwaitingApproval);
            p.teardown();
        });
    }

    #[test]
    fn l30c_a4_order_hidden_approval_usage_and_terminal_roundtrip() {
        run_on_gtk_test_thread("l30c_a4_trace", || {
            let p = AgentPanel::new();
            p.inner.state.borrow_mut().session_permission_mode = PermissionMode::AutoApprove;
            let turn = TurnId(1);
            let thought = |s: &str| {
                p.handle_agent_event(AgentEvent::ThoughtDelta {
                    turn,
                    item: ItemId(1),
                    text: s.into(),
                })
            };
            let text = |id, s: &str| {
                p.handle_agent_event(AgentEvent::TextDelta {
                    turn,
                    item: ItemId(id),
                    text: s.into(),
                })
            };
            let tool = |status: &str| {
                p.handle_agent_event(AgentEvent::ToolUpdated(ToolUpdate {
                    turn,
                    item: ItemId(2),
                    kind: None,
                    title: Some("read".into()),
                    status: Some(status.into()),
                    content: vec!["Demo.md".into(), "Demo.md".into()],
                    structured_content: vec![
                        StructuredContent("\"Demo.md\"".into()),
                        StructuredContent("\"count=1\"".into()),
                    ],
                }))
            };
            let usage = |scope, total| TurnUsage {
                scope,
                total: Some(total),
                input: None,
                output: None,
                cache_write: None,
                cache_read: None,
                reasoning: None,
                cost: None,
            };
            p.handle_agent_event(AgentEvent::TurnStarted { turn });
            thought("a");
            p.handle_agent_event(approval(1));
            p.handle_agent_event(AgentEvent::ApprovalResolved {
                id: ApprovalId(1),
                disposition: ApprovalDisposition::Allowed,
            });
            thought("b");
            tool("running");
            thought("c");
            text(3, "x");
            tool("denied");
            text(3, "y");
            text(4, "z");
            assert_eq!(p.trace_groups().len(), 1);
            assert_eq!(p.assistant_cards_snapshot()[0].0, "xy");
            assert_eq!(p.assistant_cards_snapshot()[1].0, "z");
            let timeline = p.snapshot_transcript().unwrap();
            let TranscriptEntry::TraceGroup { steps } = &timeline.items[0] else {
                panic!()
            };
            assert!(
                matches!(&steps[..],[TranscriptTraceStep::Thought{text:a},TranscriptTraceStep::Tool{output,..},TranscriptTraceStep::Thought{text:b}] if a=="ab" && b=="c" && output=="Demo.md\ncount=1")
            );
            for (scope, n) in [
                (UsageScope::Turn, 42),
                (UsageScope::Session, 222),
                (UsageScope::Unspecified, 333),
            ] {
                p.handle_agent_event(AgentEvent::UsageUpdated {
                    turn: Some(turn),
                    usage: usage(scope, n),
                });
            }
            p.handle_agent_event(AgentEvent::TurnFinished {
                turn,
                status: TurnStatus::Completed,
                usage: Some(usage(UsageScope::Session, 999)),
                resolved_model: Some(ModelId("only-first".into())),
            });
            let meta = p.assistant_cards_snapshot()[1].1.clone();
            assert!(meta.contains("42") && !meta.contains("999"));
            for (id, status) in [(2, TurnStatus::Failed), (3, TurnStatus::Cancelled)] {
                p.handle_agent_event(AgentEvent::TurnStarted { turn: TurnId(id) });
                p.handle_agent_event(AgentEvent::TurnFinished {
                    turn: TurnId(id),
                    status,
                    usage: None,
                    resolved_model: None,
                });
            }
            let json =
                crate::agent::transcript::serialize_transcript(&p.snapshot_transcript().unwrap())
                    .unwrap();
            let restored = crate::agent::transcript::parse_transcript(&json).unwrap();
            assert!(
                matches!(&restored.items[3],TranscriptEntry::Assistant{text,meta} if text.is_empty() && meta.contains(tr(Key::AgentTerminalFailed)) && !meta.contains("only-first") && !meta.contains("42"))
            );
            assert!(
                matches!(&restored.items[4],TranscriptEntry::Assistant{text,meta} if text.is_empty() && meta.contains(tr(Key::AgentCardTurnCancelled)))
            );
            p.render_persisted_transcript(&restored);
            assert_eq!(p.assistant_cards().len(), 2);
            assert_eq!(restored, p.snapshot_transcript().unwrap());
            p.teardown();
        });
    }

    #[test]
    fn l30c_a4_bounded_save_notice_dismiss_reload() {
        use crate::agent::transcript::parse_transcript;
        run_on_gtk_test_thread("l30c_a4_bounded", || {
            let tmp = tempfile::tempdir().unwrap();
            let dir = |s: &str| tmp.path().join(s).to_string_lossy().into_owned();
            std::fs::create_dir_all(dir("notes")).unwrap();
            let core =
                WorkspaceCore::in_directories_with_data(dir("cfg"), dir("cache"), dir("data"))
                    .unwrap();
            let id = core.begin_agent_session(dir("notes")).unwrap().id;
            let panel = AgentPanel::new();
            panel.inner.stack.set_visible_child_name("chat");
            panel.inner.state.borrow_mut().active_local_session_id = Some(id.clone());
            let h = panel.ensure_persistence();
            let json = serde_json::json!({
                "version": 1,
                "items": [
                    {"kind": "user", "text": "x".repeat(8 * 1024 * 1024)},
                    {"kind": "user", "text": "latest"}
                ]
            })
            .to_string();
            let bytes = json.len();
            h.save_transcript(core.clone(), id.clone(), 1, json);
            let ctx = glib::MainContext::default();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !panel.inner.state.borrow().truncated && Instant::now() < deadline {
                while ctx.pending() {
                    ctx.iteration(false);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(
                panel.inner.state.borrow().truncated,
                "error={:?}, saved={:?}, bytes={}, id_active={}",
                panel.last_error(),
                core.load_agent_transcript(id.clone())
                    .map(|v| v.map(|s| s.len())),
                bytes,
                panel.inner.state.borrow().active_local_session_id.is_some()
            );
            assert!(panel.inner.truncated_banner.is_visible());
            panel
                .inner
                .truncated_banner
                .last_child()
                .and_downcast::<gtk4::Button>()
                .unwrap()
                .emit_clicked();
            assert!(!panel.inner.truncated_banner.is_visible());
            let raw = core.load_agent_transcript(id).unwrap().unwrap();
            assert!(raw.len() <= 8 * 1024 * 1024 && raw.contains("latest"));
            eprintln!("bounded transcript {bytes} -> {} bytes", raw.len());
            let parsed = parse_transcript(&raw).unwrap();
            assert!(parsed.truncated);
            panel.render_persisted_transcript(&parsed);
            assert!(panel.inner.truncated_banner.is_visible());
            panel.teardown();
        });
    }
}
