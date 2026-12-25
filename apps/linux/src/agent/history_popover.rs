// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Agent 会话历史搜索与管理弹层：
//! - 防抖后台调用 `WorkspaceCore::search_agent_history`（可取消，零主线程阻塞）；
//! - 适配器与 5 档状态筛选、中英文大小写不敏感检索标题与正文摘要、十进制 KB/MB 体积徽标；
//! - 原位行内重命名、右键菜单、不可恢复条目原地展开详情；
//! - 运行中会话禁删双重护栏、带可用快照单删与批量清理 `adw::AlertDialog` 二次确认。

use crate::agent::api_session_bridge::normalize_panel_adapter;
use crate::i18n::{
    Key, Lang, current_lang, fmt1_for, fmt2_for, fmt3_for, localize_core_error_for, tr, tr_for,
};
use adw::prelude::*;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{
    AgentHistoryCleanupPreviewInfo, AgentHistoryItemInfo, AgentHistorySearchQueryInfo,
    AgentSessionDetailInfo, ReviewCancellation, WorkspaceCore,
};
use libadwaita as adw;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const HISTORY_POPOVER_WIDTH: i32 = 356;
const HISTORY_LIST_MAX_HEIGHT: i32 = 340;
const HISTORY_SEARCH_DEBOUNCE_MS: u64 = 140;
const HISTORY_SEARCH_LIMIT: u32 = 200;

/// 历史列表状态筛选档位（单选枚举，直映 Rust `SessionSearchQuery`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HistoryStateFilter {
    #[default]
    All,
    Recoverable,
    Running,
    Ended,
    Failed,
}

impl HistoryStateFilter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Recoverable,
        Self::Running,
        Self::Ended,
        Self::Failed,
    ];

    pub fn from_index(idx: u32) -> Self {
        Self::ALL.get(idx as usize).copied().unwrap_or(Self::All)
    }

    #[cfg(test)]
    pub fn index(self) -> u32 {
        match self {
            Self::All => 0,
            Self::Recoverable => 1,
            Self::Running => 2,
            Self::Ended => 3,
            Self::Failed => 4,
        }
    }

    pub fn states(self) -> Vec<String> {
        match self {
            Self::All | Self::Recoverable => Vec::new(),
            Self::Running => vec!["running".into(), "preparing".into(), "ready".into()],
            Self::Ended => vec!["exited".into(), "interrupted".into()],
            Self::Failed => vec!["failed".into(), "cancelled".into()],
        }
    }

    pub fn only_recoverable(self) -> bool {
        self == Self::Recoverable
    }

    pub fn label_for(self, lang: Lang) -> &'static str {
        match self {
            Self::All => tr_for(lang, Key::AgentHistoryAllStates),
            Self::Recoverable => tr_for(lang, Key::AgentHistoryStateRecoverable),
            Self::Running => tr_for(lang, Key::StateRunning),
            Self::Ended => tr_for(lang, Key::AgentHistoryStateEnded),
            Self::Failed => tr_for(lang, Key::StateFailed),
        }
    }

    pub fn label(self) -> &'static str {
        self.label_for(current_lang())
    }
}

/// 单条历史会话删除前的冻结确认上下文（精确区分快照体积与总释放体积）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryDeleteConfirmation {
    pub session_id: String,
    pub title: String,
    pub has_usable_snapshot: bool,
    pub snapshot_bytes: u64,
    pub disk_bytes: u64,
    pub confirm_title: String,
    pub message: String,
    pub destructive_label: String,
}

/// 批量清理已结束会话前的冻结确认上下文（持有只读预览快照）。
#[derive(Clone, Debug)]
pub struct HistoryCleanupConfirmation {
    pub preview: AgentHistoryCleanupPreviewInfo,
    pub confirm_title: String,
    pub message: String,
    pub destructive_label: String,
}

pub type HistoryRenameCallback = Rc<dyn Fn(String, Option<String>)>;

/// 历史弹层与宿主 `AgentPanel` 的轻量联动回调集合（回调内部只捕获 `Weak`）。
#[derive(Default)]
pub struct HistoryPopoverCallbacks {
    pub active_live_session_ids: Option<Rc<dyn Fn() -> BTreeSet<String>>>,
    pub current_session_id: Option<Rc<dyn Fn() -> Option<String>>>,
    pub parent_window: Option<Rc<dyn Fn() -> Option<gtk4::Window>>>,
    pub available_adapters: Option<Rc<dyn Fn() -> Vec<String>>>,
    pub on_renamed: Option<HistoryRenameCallback>,
    pub on_deleted: Option<Rc<dyn Fn(Vec<String>)>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum BannerKind {
    Error,
    Notice,
}

#[derive(Default)]
struct HistoryPopoverState {
    core: Option<Arc<WorkspaceCore>>,
    vault_root: Option<String>,
    profile_names: HashMap<String, String>,
    on_resume: Option<Rc<dyn Fn(AgentSessionDetailInfo)>>,
    callbacks: HistoryPopoverCallbacks,
    context_gen: u64,
    search_gen: u64,
    search_debounce_source: Option<glib::SourceId>,
    active_search_cancel: Option<Arc<ReviewCancellation>>,
    active_dialog: Option<glib::WeakRef<adw::AlertDialog>>,
    row_popovers: Vec<gtk4::PopoverMenu>,
    loading: bool,
    busy: bool,
    query: String,
    adapter_filter: Option<String>,
    state_filter: HistoryStateFilter,
    available_adapters: Vec<String>,
    suppress_filter_signals: bool,
    items: Vec<AgentHistoryItemInfo>,
    banner: Option<(BannerKind, String)>,
    renaming_session_id: Option<String>,
    rename_draft: String,
    rename_error: Option<String>,
    expanded_session_id: Option<String>,
}

struct HistoryPopoverInner {
    popover: gtk4::Popover,
    spinner: gtk4::Spinner,
    cleanup_btn: gtk4::Button,
    search_entry: gtk4::SearchEntry,
    adapter_dropdown: gtk4::DropDown,
    state_dropdown: gtk4::DropDown,
    count_label: gtk4::Label,
    banner_box: gtk4::Box,
    banner_icon: gtk4::Image,
    banner_label: gtk4::Label,
    list_box: gtk4::Box,
    state: RefCell<HistoryPopoverState>,
}

#[derive(Clone)]
pub struct HistoryPopover {
    inner: Rc<HistoryPopoverInner>,
}

impl Default for HistoryPopover {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryPopover {
    pub fn new() -> Self {
        let popover = gtk4::Popover::new();
        popover.add_css_class("hortus-agent-composer-popover");
        popover.add_css_class("hortus-agent-history-popover");
        popover.set_has_arrow(true);

        let container = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        container.set_width_request(HISTORY_POPOVER_WIDTH);

        // 顶栏：标题 + 加载 Spinner + 清理…
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        header.add_css_class("hortus-agent-history-header");

        let title = gtk4::Label::new(Some(tr(Key::AgentHistoryTitle)));
        title.add_css_class("hortus-agent-history-heading");
        title.set_xalign(0.0);
        title.set_single_line_mode(true);
        title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        header.append(&title);

        let spinner = gtk4::Spinner::new();
        spinner.set_visible(false);
        spinner.set_valign(gtk4::Align::Center);
        header.append(&spinner);

        let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.append(&spacer);

        let cleanup_btn_content = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let cleanup_icon = gtk4::Image::from_icon_name("user-trash-symbolic");
        cleanup_icon.set_pixel_size(12);
        let cleanup_lbl = gtk4::Label::new(Some(tr(Key::AgentHistoryCleanUpBtn)));
        cleanup_btn_content.append(&cleanup_icon);
        cleanup_btn_content.append(&cleanup_lbl);

        let cleanup_btn = gtk4::Button::new();
        cleanup_btn.set_child(Some(&cleanup_btn_content));
        cleanup_btn.add_css_class("flat");
        cleanup_btn.add_css_class("hortus-agent-history-cleanup-btn");
        cleanup_btn.set_tooltip_text(Some(tr(Key::AgentHistoryCleanUpBtn)));
        cleanup_btn.update_property(&[gtk4::accessible::Property::Label(tr(
            Key::AgentHistoryCleanUpBtn,
        ))]);
        header.append(&cleanup_btn);
        container.append(&header);

        // 搜索框
        let search_entry = gtk4::SearchEntry::new();
        search_entry.set_placeholder_text(Some(tr(Key::AgentHistorySearchPlaceholder)));
        search_entry.add_css_class("hortus-agent-history-search");
        search_entry.update_property(&[gtk4::accessible::Property::Label(tr(
            Key::AgentHistorySearchPlaceholder,
        ))]);
        container.append(&search_entry);

        // 筛选条：适配器下拉 + 状态下拉 + 右侧计数
        let filter_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        filter_row.add_css_class("hortus-agent-history-filter-row");

        let adapter_model = gtk4::StringList::new(&[tr(Key::AgentHistoryAllAdapters)]);
        let adapter_dropdown = gtk4::DropDown::new(Some(adapter_model), gtk4::Expression::NONE);
        adapter_dropdown.add_css_class("hortus-agent-history-filter-dropdown");
        adapter_dropdown.set_tooltip_text(Some(tr(Key::AgentHistoryAdapterLabel)));
        adapter_dropdown.update_property(&[gtk4::accessible::Property::Label(tr(
            Key::AgentHistoryAdapterLabel,
        ))]);
        filter_row.append(&adapter_dropdown);

        let state_labels: Vec<&str> = HistoryStateFilter::ALL.iter().map(|f| f.label()).collect();
        let state_model = gtk4::StringList::new(&state_labels);
        let state_dropdown = gtk4::DropDown::new(Some(state_model), gtk4::Expression::NONE);
        state_dropdown.add_css_class("hortus-agent-history-filter-dropdown");
        state_dropdown.set_tooltip_text(Some(tr(Key::AgentHistoryStatusLabel)));
        state_dropdown.update_property(&[gtk4::accessible::Property::Label(tr(
            Key::AgentHistoryStatusLabel,
        ))]);
        filter_row.append(&state_dropdown);

        let filter_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        filter_spacer.set_hexpand(true);
        filter_row.append(&filter_spacer);

        let count_label = gtk4::Label::new(Some(&fmt1_for(
            current_lang(),
            Key::AgentHistorySessionCount,
            0,
        )));
        count_label.add_css_class("hortus-agent-history-count");
        count_label.set_single_line_mode(true);
        filter_row.append(&count_label);
        container.append(&filter_row);

        // 内联错误/通知提示条
        let banner_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        banner_box.add_css_class("hortus-agent-history-banner");
        banner_box.set_visible(false);

        let banner_icon = gtk4::Image::from_icon_name("dialog-warning-symbolic");
        banner_icon.set_pixel_size(12);
        banner_icon.set_valign(gtk4::Align::Start);
        banner_icon.set_margin_top(2);
        banner_box.append(&banner_icon);

        let banner_label = gtk4::Label::new(None);
        banner_label.set_xalign(0.0);
        banner_label.set_hexpand(true);
        banner_label.set_wrap(true);
        banner_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        banner_box.append(&banner_label);

        let banner_close = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(tr(Key::AgentDismissTooltip))
            .valign(gtk4::Align::Start)
            .build();
        banner_close.add_css_class("flat");
        banner_close.add_css_class("hortus-agent-history-banner-close");
        banner_box.append(&banner_close);
        container.append(&banner_box);

        let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
        container.append(&sep);

        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .max_content_height(HISTORY_LIST_MAX_HEIGHT)
            .propagate_natural_height(true)
            .build();
        scroll.add_css_class("hortus-agent-popover-scroll");

        let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
        list_box.add_css_class("hortus-agent-history-list");
        scroll.set_child(Some(&list_box));
        container.append(&scroll);
        popover.set_child(Some(&container));

        let inner = Rc::new(HistoryPopoverInner {
            popover,
            spinner,
            cleanup_btn,
            search_entry,
            adapter_dropdown,
            state_dropdown,
            count_label,
            banner_box,
            banner_icon,
            banner_label,
            list_box,
            state: RefCell::new(HistoryPopoverState::default()),
        });
        let panel = Self { inner };

        // 弹出时刷新，关闭时取消防抖与在途搜索（保留可能刚拉起的确认弹窗）。
        let weak = Rc::downgrade(&panel.inner);
        panel.inner.popover.connect_show(move |_| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).reload();
            }
        });

        let weak = Rc::downgrade(&panel.inner);
        panel.inner.popover.connect_closed(move |_| {
            if let Some(inner) = weak.upgrade() {
                let this = HistoryPopover { inner };
                this.cancel_in_flight_search();
                let mut st = this.inner.state.borrow_mut();
                st.renaming_session_id = None;
                st.rename_draft.clear();
                st.rename_error = None;
            }
        });

        let weak = Rc::downgrade(&panel.inner);
        panel.inner.cleanup_btn.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).request_cleanup_ended();
            }
        });

        let weak = Rc::downgrade(&panel.inner);
        banner_close.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).clear_banner();
            }
        });

        let weak = Rc::downgrade(&panel.inner);
        panel
            .inner
            .search_entry
            .connect_search_changed(move |entry| {
                let Some(inner) = weak.upgrade() else { return };
                let this = HistoryPopover { inner };
                if this.inner.state.borrow().suppress_filter_signals {
                    return;
                }
                let text = entry.text().to_string();
                let empty = text.trim().is_empty();
                this.inner.state.borrow_mut().query = text;
                this.schedule_search(if empty { 0 } else { HISTORY_SEARCH_DEBOUNCE_MS });
            });

        let weak = Rc::downgrade(&panel.inner);
        panel.inner.search_entry.connect_activate(move |_| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).schedule_search(0);
            }
        });

        let weak = Rc::downgrade(&panel.inner);
        panel
            .inner
            .adapter_dropdown
            .connect_selected_notify(move |dd| {
                let Some(inner) = weak.upgrade() else { return };
                let this = HistoryPopover { inner };
                let next = {
                    let st = this.inner.state.borrow();
                    if st.suppress_filter_signals {
                        return;
                    }
                    let idx = dd.selected();
                    if idx == 0 {
                        None
                    } else {
                        st.available_adapters.get((idx - 1) as usize).cloned()
                    }
                };
                this.inner.state.borrow_mut().adapter_filter = next;
                this.sync_filter_dropdown_styles();
                this.schedule_search(0);
            });

        let weak = Rc::downgrade(&panel.inner);
        panel
            .inner
            .state_dropdown
            .connect_selected_notify(move |dd| {
                let Some(inner) = weak.upgrade() else { return };
                let this = HistoryPopover { inner };
                if this.inner.state.borrow().suppress_filter_signals {
                    return;
                }
                let next = HistoryStateFilter::from_index(dd.selected());
                this.inner.state.borrow_mut().state_filter = next;
                this.sync_filter_dropdown_styles();
                this.schedule_search(0);
            });

        panel
    }

    pub fn popover(&self) -> &gtk4::Popover {
        &self.inner.popover
    }

    pub fn set_on_resume(&self, cb: Rc<dyn Fn(AgentSessionDetailInfo)>) {
        self.inner.state.borrow_mut().on_resume = Some(cb);
    }

    pub fn set_callbacks(&self, callbacks: HistoryPopoverCallbacks) {
        self.inner.state.borrow_mut().callbacks = callbacks;
    }

    pub fn set_profile_names(&self, names: HashMap<String, String>) {
        self.inner.state.borrow_mut().profile_names = names;
    }

    pub fn set_context(&self, core: Arc<WorkspaceCore>, vault_root: Option<String>) {
        self.force_close_active_dialog();
        self.cancel_in_flight_search();
        {
            let mut st = self.inner.state.borrow_mut();
            st.context_gen = st.context_gen.wrapping_add(1);
            st.core = Some(core);
            st.vault_root = vault_root;
            st.items.clear();
            st.available_adapters.clear();
            st.banner = None;
            st.renaming_session_id = None;
            st.rename_draft.clear();
            st.rename_error = None;
            st.expanded_session_id = None;
            st.loading = false;
            st.busy = false;
        }
        self.sync_banner_ui();
        self.sync_status_ui();
        self.rebuild_adapter_dropdown();
        self.clear_list_widgets();
    }

    pub fn clear_for_vault_switch(&self) {
        self.force_close_active_dialog();
        self.cancel_in_flight_search();
        {
            let mut st = self.inner.state.borrow_mut();
            st.context_gen = st.context_gen.wrapping_add(1);
            st.vault_root = None;
            st.items.clear();
            st.available_adapters.clear();
            st.banner = None;
            st.renaming_session_id = None;
            st.rename_draft.clear();
            st.rename_error = None;
            st.expanded_session_id = None;
            st.loading = false;
            st.busy = false;
        }
        self.inner.popover.popdown();
        self.sync_banner_ui();
        self.sync_status_ui();
        self.rebuild_adapter_dropdown();
        self.clear_list_widgets();
    }

    pub fn teardown(&self) {
        self.force_close_active_dialog();
        self.cancel_in_flight_search();
        self.inner.popover.popdown();
        {
            let mut st = self.inner.state.borrow_mut();
            st.context_gen = st.context_gen.wrapping_add(1);
            st.core = None;
            st.vault_root = None;
            st.profile_names.clear();
            st.on_resume = None;
            st.callbacks = HistoryPopoverCallbacks::default();
            st.items.clear();
            st.available_adapters.clear();
            st.banner = None;
            st.renaming_session_id = None;
            st.rename_draft.clear();
            st.rename_error = None;
            st.expanded_session_id = None;
            st.loading = false;
            st.busy = false;
        }
        self.clear_list_widgets();
    }

    /// 立即刷新历史列表（供弹层展开、操作完成与回归测试使用）。
    pub fn reload(&self) {
        self.schedule_search(0);
    }

    pub fn has_active_filters(&self) -> bool {
        let st = self.inner.state.borrow();
        !st.query.trim().is_empty()
            || st.adapter_filter.is_some()
            || st.state_filter != HistoryStateFilter::All
    }

    pub fn clear_filters(&self) {
        {
            let mut st = self.inner.state.borrow_mut();
            st.suppress_filter_signals = true;
            st.query.clear();
            st.adapter_filter = None;
            st.state_filter = HistoryStateFilter::All;
            st.banner = None;
        }
        self.inner.search_entry.set_text("");
        self.inner.adapter_dropdown.set_selected(0);
        self.inner.state_dropdown.set_selected(0);
        self.inner.state.borrow_mut().suppress_filter_signals = false;
        self.sync_filter_dropdown_styles();
        self.sync_banner_ui();
        self.schedule_search(0);
    }

    fn cancel_in_flight_search(&self) {
        let (debounce, cancel) = {
            let mut st = self.inner.state.borrow_mut();
            st.search_gen = st.search_gen.wrapping_add(1);
            (
                st.search_debounce_source.take(),
                st.active_search_cancel.take(),
            )
        };
        if let Some(src) = debounce {
            src.remove();
        }
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
    }

    fn force_close_active_dialog(&self) {
        let dialog = self
            .inner
            .state
            .borrow_mut()
            .active_dialog
            .take()
            .and_then(|w| w.upgrade());
        if let Some(dialog) = dialog {
            dialog.force_close();
        }
    }

    fn schedule_search(&self, debounce_ms: u64) {
        self.cancel_in_flight_search();
        if debounce_ms == 0 {
            self.run_search();
            return;
        }
        let weak = Rc::downgrade(&self.inner);
        let src = glib::timeout_add_local_once(
            std::time::Duration::from_millis(debounce_ms),
            move || {
                let Some(inner) = weak.upgrade() else { return };
                inner.state.borrow_mut().search_debounce_source = None;
                (HistoryPopover { inner }).run_search();
            },
        );
        self.inner.state.borrow_mut().search_debounce_source = Some(src);
    }

    fn run_search(&self) {
        let (core, vault_root, gen_id, query, cancel, was_empty) = {
            let mut st = self.inner.state.borrow_mut();
            st.search_gen = st.search_gen.wrapping_add(1);
            if let Some(prev) = st.active_search_cancel.take() {
                prev.cancel();
            }
            let cancel = ReviewCancellation::new();
            st.active_search_cancel = Some(Arc::clone(&cancel));
            st.loading = true;
            let q = AgentHistorySearchQueryInfo {
                vault: st.vault_root.clone(),
                query: st.query.clone(),
                adapter: st.adapter_filter.clone(),
                states: st.state_filter.states(),
                only_recoverable: st.state_filter.only_recoverable(),
                limit: Some(HISTORY_SEARCH_LIMIT),
            };
            (
                st.core.clone(),
                st.vault_root.clone(),
                st.search_gen,
                q,
                cancel,
                st.items.is_empty(),
            )
        };
        self.sync_status_ui();

        let (Some(core), Some(_vault_root)) = (core, vault_root) else {
            {
                let mut st = self.inner.state.borrow_mut();
                st.loading = false;
                st.active_search_cancel = None;
                st.items.clear();
            }
            self.sync_status_ui();
            self.render_items();
            return;
        };

        if was_empty {
            self.render_loading_placeholder();
        }

        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            let loaded = gio::spawn_blocking(move || core.search_agent_history(query, cancel))
                .await
                .unwrap_or_else(|_| Ok(Vec::new()));

            let Some(inner) = weak.upgrade() else { return };
            let is_current = {
                let st = inner.state.borrow();
                st.search_gen == gen_id
            };
            if !is_current {
                return;
            }
            let this = HistoryPopover { inner };
            {
                let mut st = this.inner.state.borrow_mut();
                st.loading = false;
                st.active_search_cancel = None;
            }
            match loaded {
                Ok(items) => {
                    this.merge_available_adapters(&items);
                    this.inner.state.borrow_mut().items = items;
                    this.sync_status_ui();
                    this.render_items();
                }
                Err(err) => {
                    let raw = err.to_string();
                    if raw.contains("history.cancelled") {
                        this.sync_status_ui();
                        return;
                    }
                    this.set_banner(
                        BannerKind::Error,
                        localize_core_error_for(current_lang(), &raw),
                    );
                    this.sync_status_ui();
                    this.render_items();
                }
            }
        });
    }

    fn merge_available_adapters(&self, items: &[AgentHistoryItemInfo]) {
        let profile_adapters = self
            .inner
            .state
            .borrow()
            .callbacks
            .available_adapters
            .as_ref()
            .map(|cb| cb())
            .unwrap_or_default();
        let changed = {
            let mut st = self.inner.state.borrow_mut();
            let mut set: BTreeSet<String> = st.available_adapters.iter().cloned().collect();
            for raw in profile_adapters {
                let norm = raw.trim().to_ascii_lowercase();
                if !norm.is_empty() {
                    set.insert(norm);
                }
            }
            for item in items {
                if let Some(raw) = item
                    .detail
                    .adapter
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    set.insert(raw.to_ascii_lowercase());
                }
            }
            if let Some(active) = st.adapter_filter.as_deref()
                && !active.trim().is_empty()
            {
                set.insert(active.trim().to_ascii_lowercase());
            }
            let next: Vec<String> = set.into_iter().collect();
            let diff = next != st.available_adapters;
            st.available_adapters = next;
            diff
        };
        if changed {
            self.rebuild_adapter_dropdown();
        }
    }

    fn rebuild_adapter_dropdown(&self) {
        let (adapters, selected_idx) = {
            let mut st = self.inner.state.borrow_mut();
            st.suppress_filter_signals = true;
            let idx = st
                .adapter_filter
                .as_deref()
                .and_then(|sel| st.available_adapters.iter().position(|a| a == sel))
                .map(|i| (i + 1) as u32)
                .unwrap_or(0);
            (st.available_adapters.clone(), idx)
        };
        let mut labels = Vec::with_capacity(adapters.len() + 1);
        labels.push(tr(Key::AgentHistoryAllAdapters).to_string());
        for a in &adapters {
            labels.push(adapter_display_name(a));
        }
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let model = gtk4::StringList::new(&refs);
        self.inner.adapter_dropdown.set_model(Some(&model));
        self.inner.adapter_dropdown.set_selected(selected_idx);
        self.inner.state.borrow_mut().suppress_filter_signals = false;
        self.sync_filter_dropdown_styles();
    }

    fn sync_filter_dropdown_styles(&self) {
        let (adapter_active, state_active) = {
            let st = self.inner.state.borrow();
            (
                st.adapter_filter.is_some(),
                st.state_filter != HistoryStateFilter::All,
            )
        };
        if adapter_active {
            self.inner.adapter_dropdown.add_css_class("active");
        } else {
            self.inner.adapter_dropdown.remove_css_class("active");
        }
        if state_active {
            self.inner.state_dropdown.add_css_class("active");
        } else {
            self.inner.state_dropdown.remove_css_class("active");
        }
    }

    fn sync_status_ui(&self) {
        let (loading, busy, count) = {
            let st = self.inner.state.borrow();
            (st.loading, st.busy, st.items.len())
        };
        let show_spin = loading || busy;
        self.inner.spinner.set_visible(show_spin);
        self.inner.spinner.set_spinning(show_spin);
        self.inner.cleanup_btn.set_sensitive(!busy);
        self.inner.count_label.set_text(&fmt1_for(
            current_lang(),
            Key::AgentHistorySessionCount,
            count,
        ));
    }

    fn set_banner(&self, kind: BannerKind, text: String) {
        self.inner.state.borrow_mut().banner = Some((kind, text));
        self.sync_banner_ui();
    }

    fn clear_banner(&self) {
        self.inner.state.borrow_mut().banner = None;
        self.sync_banner_ui();
    }

    fn sync_banner_ui(&self) {
        let banner = self.inner.state.borrow().banner.clone();
        self.inner
            .banner_box
            .remove_css_class("hortus-agent-history-banner-error");
        self.inner
            .banner_box
            .remove_css_class("hortus-agent-history-banner-notice");
        match banner {
            Some((BannerKind::Error, msg)) => {
                self.inner
                    .banner_box
                    .add_css_class("hortus-agent-history-banner-error");
                self.inner.banner_icon.set_visible(true);
                self.inner.banner_label.set_text(&msg);
                self.inner.banner_box.set_visible(true);
            }
            Some((BannerKind::Notice, msg)) => {
                self.inner
                    .banner_box
                    .add_css_class("hortus-agent-history-banner-notice");
                self.inner.banner_icon.set_visible(false);
                self.inner.banner_label.set_text(&msg);
                self.inner.banner_box.set_visible(true);
            }
            None => {
                self.inner.banner_box.set_visible(false);
                self.inner.banner_label.set_text("");
            }
        }
    }

    fn clear_list_widgets(&self) {
        let popovers = std::mem::take(&mut self.inner.state.borrow_mut().row_popovers);
        for pop in popovers {
            pop.popdown();
            pop.unparent();
        }
        crate::knowledge::widgets::clear_box(&self.inner.list_box);
    }

    fn render_loading_placeholder(&self) {
        self.clear_list_widgets();
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        row.set_halign(gtk4::Align::Center);
        row.add_css_class("hortus-agent-history-empty");
        let spin = gtk4::Spinner::new();
        spin.set_spinning(true);
        let lbl = gtk4::Label::new(Some(tr(Key::AgentHistoryLoading)));
        row.append(&spin);
        row.append(&lbl);
        self.inner.list_box.append(&row);
    }

    fn active_live_session_ids(&self) -> BTreeSet<String> {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .active_live_session_ids
            .clone();
        cb.map(|f| f()).unwrap_or_default()
    }

    fn current_session_id(&self) -> Option<String> {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .current_session_id
            .clone();
        cb.and_then(|f| f())
    }

    fn parent_window(&self) -> Option<gtk4::Window> {
        let cb = self.inner.state.borrow().callbacks.parent_window.clone();
        cb.and_then(|f| f())
    }

    fn render_items(&self) {
        self.clear_list_widgets();
        let (items, profile_names, busy, renaming_id, rename_draft, rename_error, expanded_id) = {
            let st = self.inner.state.borrow();
            (
                st.items.clone(),
                st.profile_names.clone(),
                st.busy,
                st.renaming_session_id.clone(),
                st.rename_draft.clone(),
                st.rename_error.clone(),
                st.expanded_session_id.clone(),
            )
        };
        let live_ids = self.active_live_session_ids();
        let current_id = self.current_session_id();
        let has_filters = self.has_active_filters();

        if items.is_empty() {
            let empty_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
            empty_box.set_halign(gtk4::Align::Center);
            empty_box.set_valign(gtk4::Align::Center);
            empty_box.add_css_class("hortus-agent-history-empty");

            let lbl = gtk4::Label::new(Some(tr(if has_filters {
                Key::AgentHistoryNoMatching
            } else {
                Key::AgentHistoryEmpty
            })));
            lbl.add_css_class("dim-label");
            empty_box.append(&lbl);

            if has_filters {
                let clear_btn = gtk4::Button::with_label(tr(Key::AgentHistoryClearFilters));
                clear_btn.set_halign(gtk4::Align::Center);
                clear_btn.add_css_class("pill");
                let weak = Rc::downgrade(&self.inner);
                clear_btn.connect_clicked(move |_| {
                    if let Some(inner) = weak.upgrade() {
                        (HistoryPopover { inner }).clear_filters();
                    }
                });
                empty_box.append(&clear_btn);
            }
            self.inner.list_box.append(&empty_box);
            return;
        }

        for item in items {
            let id = item.detail.base.id.clone();
            let is_current = current_id.as_deref() == Some(id.as_str());
            let is_renaming = renaming_id.as_deref() == Some(id.as_str());
            let is_expanded = expanded_id.as_deref() == Some(id.as_str());
            let recoverable = is_history_item_recoverable(&item);
            let can_delete = can_delete_history_item_with_live(&item, &live_ids);

            let card = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            card.add_css_class("hortus-agent-history-row-card");
            if is_current {
                card.add_css_class("hortus-agent-history-row-current");
            }

            if is_renaming {
                card.append(&self.build_rename_editor(
                    &id,
                    &rename_draft,
                    rename_error.as_deref(),
                    busy,
                ));
                self.inner.list_box.append(&card);
                continue;
            }

            let top_hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
            top_hbox.set_hexpand(true);
            top_hbox.set_valign(gtk4::Align::Center);

            let content_col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            content_col.set_hexpand(true);

            // 主行：语义圆点 + 标题 + 十进制总占用徽标
            let title_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            title_row.set_hexpand(true);
            title_row.set_valign(gtk4::Align::Center);

            let dot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            dot.add_css_class("hortus-agent-history-dot");
            dot.add_css_class(state_dot_class(&item.detail.base.state));
            dot.set_valign(gtk4::Align::Center);
            dot.set_size_request(6, 6);
            title_row.append(&dot);

            let display_title = history_display_title(&item.detail);
            let title_lbl = gtk4::Label::new(Some(&display_title));
            title_lbl.add_css_class("hortus-agent-history-title");
            title_lbl.set_xalign(0.0);
            title_lbl.set_hexpand(true);
            title_lbl.set_single_line_mode(true);
            title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            title_lbl.set_tooltip_text(Some(&display_title));
            title_row.append(&title_lbl);

            let size_lbl = gtk4::Label::new(Some(&format_history_bytes(item.disk_bytes)));
            size_lbl.add_css_class("hortus-agent-history-size-badge");
            size_lbl.set_valign(gtk4::Align::Center);
            size_lbl.set_single_line_mode(true);
            title_row.append(&size_lbl);

            content_col.append(&title_row);

            // 次行：友好时间 · 配置档/适配器标签 · 本地化状态 + 快照小图标
            let meta_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
            meta_row.add_css_class("hortus-agent-history-meta");
            meta_row.set_hexpand(true);

            let ts_ms = item
                .detail
                .updated_at_ms
                .unwrap_or(item.detail.base.created_at_ms);
            let time_lbl = gtk4::Label::new(Some(&format_friendly_session_time(ts_ms)));
            time_lbl.set_single_line_mode(true);
            meta_row.append(&time_lbl);

            let badge_text = history_badge_label(&item.detail, &profile_names);
            if !badge_text.is_empty() {
                let sep1 = gtk4::Label::new(Some("·"));
                sep1.set_single_line_mode(true);
                meta_row.append(&sep1);

                // 确保配置档标签处于主按钮子树中（兼容 l29b 断言）。
                let badge_lbl = gtk4::Label::new(Some(&badge_text));
                badge_lbl.set_single_line_mode(true);
                badge_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                badge_lbl.set_max_width_chars(14);
                meta_row.append(&badge_lbl);
            }

            let sep2 = gtk4::Label::new(Some("·"));
            sep2.set_single_line_mode(true);
            meta_row.append(&sep2);

            let state_lbl = gtk4::Label::new(Some(localize_history_state(&item.detail.base.state)));
            state_lbl.set_single_line_mode(true);
            let state_lower = item.detail.base.state.trim().to_ascii_lowercase();
            if state_lower == "failed" || state_lower == "cancelled" {
                state_lbl.add_css_class("hortus-agent-history-meta-err");
            }
            meta_row.append(&state_lbl);

            let meta_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            meta_spacer.set_hexpand(true);
            meta_row.append(&meta_spacer);

            if item.has_usable_snapshot {
                let snap_icon = gtk4::Image::from_icon_name("document-revert-symbolic");
                snap_icon.set_pixel_size(11);
                snap_icon.add_css_class("hortus-agent-history-snap-icon");
                snap_icon.set_tooltip_text(Some(tr(Key::AgentHistorySnapshotAvailable)));
                snap_icon.update_property(&[gtk4::accessible::Property::Label(tr(
                    Key::AgentHistorySnapshotAvailable,
                ))]);
                meta_row.append(&snap_icon);
            }

            content_col.append(&meta_row);

            // 正文命中摘要（1-2 行紧凑展示）
            if let Some(snippet) = item
                .matched_snippet
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let snippet_wrap = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                snippet_wrap.add_css_class("hortus-agent-history-snippet-wrap");

                let bar = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                bar.add_css_class("hortus-agent-history-snippet-bar");
                bar.set_size_request(2, -1);
                snippet_wrap.append(&bar);

                let snippet_lbl = gtk4::Label::new(Some(snippet));
                snippet_lbl.add_css_class("hortus-agent-history-snippet");
                snippet_lbl.set_xalign(0.0);
                snippet_lbl.set_hexpand(true);
                snippet_lbl.set_wrap(true);
                snippet_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                snippet_lbl.set_lines(2);
                snippet_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                snippet_wrap.append(&snippet_lbl);

                content_col.append(&snippet_wrap);
            }

            let main_btn = gtk4::Button::new();
            main_btn.add_css_class("flat");
            main_btn.add_css_class("hortus-agent-history-row-btn");
            main_btn.set_hexpand(true);
            main_btn.set_child(Some(&content_col));

            let weak = Rc::downgrade(&self.inner);
            let item_for_click = item.clone();
            main_btn.connect_clicked(move |_| {
                let Some(inner) = weak.upgrade() else { return };
                (HistoryPopover { inner }).handle_primary_click(item_for_click.clone());
            });
            top_hbox.append(&main_btn);

            // 行内紧凑操作按钮：重命名 + 删除
            let actions_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 1);
            actions_box.add_css_class("hortus-agent-history-row-actions");
            actions_box.set_valign(gtk4::Align::Start);
            actions_box.set_margin_top(2);

            let rename_btn = gtk4::Button::builder()
                .icon_name("document-edit-symbolic")
                .tooltip_text(tr(Key::AgentHistoryRenameAction))
                .sensitive(!busy)
                .build();
            rename_btn.add_css_class("flat");
            rename_btn.add_css_class("hortus-agent-history-row-action");
            rename_btn.update_property(&[gtk4::accessible::Property::Label(tr(
                Key::AgentHistoryRenameAction,
            ))]);
            let weak = Rc::downgrade(&self.inner);
            let item_for_rename = item.clone();
            rename_btn.connect_clicked(move |_| {
                let Some(inner) = weak.upgrade() else { return };
                (HistoryPopover { inner }).begin_rename(&item_for_rename);
            });
            actions_box.append(&rename_btn);

            let del_tooltip = if can_delete {
                tr(Key::AgentHistoryDeleteAction)
            } else {
                tr(Key::AgentHistoryRunningNoDelete)
            };
            let delete_btn = gtk4::Button::builder()
                .icon_name("user-trash-symbolic")
                .tooltip_text(del_tooltip)
                .sensitive(can_delete && !busy)
                .build();
            delete_btn.add_css_class("flat");
            delete_btn.add_css_class("hortus-agent-history-row-action");
            delete_btn.add_css_class("hortus-agent-history-row-action-danger");
            delete_btn.update_property(&[gtk4::accessible::Property::Label(del_tooltip)]);
            let weak = Rc::downgrade(&self.inner);
            let item_for_del = item.clone();
            delete_btn.connect_clicked(move |_| {
                let Some(inner) = weak.upgrade() else { return };
                (HistoryPopover { inner }).request_delete_item(item_for_del.clone());
            });
            actions_box.append(&delete_btn);

            top_hbox.append(&actions_box);
            card.append(&top_hbox);

            // 不可恢复条目点击后展开紧凑只读详情
            if is_expanded && !recoverable {
                card.append(&self.build_non_recoverable_details(&item, can_delete, busy));
            }

            // 右键上下文菜单
            self.attach_context_menu(&card, &item, recoverable, can_delete, busy);

            self.inner.list_box.append(&card);
        }
    }

    fn build_non_recoverable_details(
        &self,
        item: &AgentHistoryItemInfo,
        can_delete: bool,
        busy: bool,
    ) -> gtk4::Box {
        let details = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        details.add_css_class("hortus-agent-history-details");

        let info_text = format!(
            "{} · {}",
            tr(Key::AgentHistoryCannotResume),
            tr(if item.has_usable_snapshot {
                Key::AgentHistorySnapshotAvailable
            } else {
                Key::AgentHistoryNoSnapshot
            })
        );
        let info_lbl = gtk4::Label::new(Some(&info_text));
        info_lbl.set_xalign(0.0);
        info_lbl.set_wrap(true);
        info_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        details.append(&info_lbl);

        if let Some(raw_err) = item
            .detail
            .base
            .error
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let err_lbl = gtk4::Label::new(Some(&localize_core_error_for(current_lang(), raw_err)));
            err_lbl.add_css_class("hortus-agent-history-details-err");
            err_lbl.set_xalign(0.0);
            err_lbl.set_wrap(true);
            err_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            err_lbl.set_lines(2);
            err_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            details.append(&err_lbl);
        }

        let quick_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let rename_btn = gtk4::Button::with_label(tr(Key::AgentHistoryRenameAction));
        rename_btn.add_css_class("flat");
        rename_btn.add_css_class("caption");
        rename_btn.set_sensitive(!busy);
        let weak = Rc::downgrade(&self.inner);
        let item_for_rename = item.clone();
        rename_btn.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).begin_rename(&item_for_rename);
            }
        });
        quick_row.append(&rename_btn);

        let delete_btn = gtk4::Button::with_label(tr(Key::AgentHistoryDeleteAction));
        delete_btn.add_css_class("flat");
        delete_btn.add_css_class("caption");
        if can_delete {
            delete_btn.add_css_class("destructive-action");
        }
        delete_btn.set_sensitive(can_delete && !busy);
        delete_btn.set_tooltip_text(Some(if can_delete {
            tr(Key::AgentHistoryDeleteAction)
        } else {
            tr(Key::AgentHistoryRunningNoDelete)
        }));
        let weak = Rc::downgrade(&self.inner);
        let item_for_del = item.clone();
        delete_btn.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).request_delete_item(item_for_del.clone());
            }
        });
        quick_row.append(&delete_btn);
        details.append(&quick_row);

        details
    }

    fn build_rename_editor(
        &self,
        id: &str,
        draft: &str,
        error: Option<&str>,
        busy: bool,
    ) -> gtk4::Box {
        let box_v = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        box_v.add_css_class("hortus-agent-history-rename-box");

        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let entry = gtk4::Entry::new();
        entry.set_placeholder_text(Some(tr(Key::AgentHistoryTitlePlaceholder)));
        entry.set_text(draft);
        entry.set_hexpand(true);
        entry.set_sensitive(!busy);

        let weak = Rc::downgrade(&self.inner);
        entry.connect_changed(move |e| {
            if let Some(inner) = weak.upgrade() {
                inner.state.borrow_mut().rename_draft = e.text().to_string();
            }
        });

        let weak = Rc::downgrade(&self.inner);
        let id_enter = id.to_string();
        entry.connect_activate(move |_| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).commit_rename(&id_enter);
            }
        });

        let key_ctrl = gtk4::EventControllerKey::new();
        let weak = Rc::downgrade(&self.inner);
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Escape {
                if let Some(inner) = weak.upgrade() {
                    (HistoryPopover { inner }).cancel_rename();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        entry.add_controller(key_ctrl);
        row.append(&entry);

        let save_btn = gtk4::Button::with_label(tr(Key::AgentHistorySaveBtn));
        save_btn.add_css_class("suggested-action");
        save_btn.set_sensitive(!busy);
        let weak = Rc::downgrade(&self.inner);
        let id_save = id.to_string();
        save_btn.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).commit_rename(&id_save);
            }
        });
        row.append(&save_btn);

        let cancel_btn = gtk4::Button::with_label(tr(Key::Cancel));
        cancel_btn.set_sensitive(!busy);
        let weak = Rc::downgrade(&self.inner);
        cancel_btn.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).cancel_rename();
            }
        });
        row.append(&cancel_btn);

        box_v.append(&row);

        if let Some(err_msg) = error {
            let err_lbl = gtk4::Label::new(Some(err_msg));
            err_lbl.add_css_class("hortus-agent-history-rename-err");
            err_lbl.set_xalign(0.0);
            err_lbl.set_wrap(true);
            box_v.append(&err_lbl);
        }

        let entry_weak = entry.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(e) = entry_weak.upgrade()
                && e.is_mapped()
            {
                e.grab_focus();
            }
        });

        box_v
    }

    fn attach_context_menu(
        &self,
        card: &gtk4::Box,
        item: &AgentHistoryItemInfo,
        recoverable: bool,
        can_delete: bool,
        busy: bool,
    ) {
        let menu_model = gio::Menu::new();
        let group = gio::SimpleActionGroup::new();

        if recoverable {
            let resume_act = gio::SimpleAction::new("resume", None);
            resume_act.set_enabled(!busy);
            let weak = Rc::downgrade(&self.inner);
            let item_clone = item.clone();
            resume_act.connect_activate(move |_, _| {
                if let Some(inner) = weak.upgrade() {
                    (HistoryPopover { inner }).handle_primary_click(item_clone.clone());
                }
            });
            group.add_action(&resume_act);
            menu_model.append(Some(tr(Key::AgentHistoryResumeAction)), Some("hist.resume"));
        }

        let rename_act = gio::SimpleAction::new("rename", None);
        rename_act.set_enabled(!busy);
        let weak = Rc::downgrade(&self.inner);
        let item_clone = item.clone();
        rename_act.connect_activate(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).begin_rename(&item_clone);
            }
        });
        group.add_action(&rename_act);
        menu_model.append(Some(tr(Key::AgentHistoryRenameAction)), Some("hist.rename"));

        let del_sec = gio::Menu::new();
        let delete_act = gio::SimpleAction::new("delete", None);
        delete_act.set_enabled(can_delete && !busy);
        let weak = Rc::downgrade(&self.inner);
        let item_clone = item.clone();
        delete_act.connect_activate(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).request_delete_item(item_clone.clone());
            }
        });
        group.add_action(&delete_act);
        del_sec.append(Some(tr(Key::AgentHistoryDeleteAction)), Some("hist.delete"));
        menu_model.append_section(None, &del_sec);

        card.insert_action_group("hist", Some(&group));

        let ctx_pop = gtk4::PopoverMenu::from_model(Some(&menu_model));
        ctx_pop.set_parent(card);
        ctx_pop.set_has_arrow(false);
        ctx_pop.set_halign(gtk4::Align::Start);
        self.inner
            .state
            .borrow_mut()
            .row_popovers
            .push(ctx_pop.clone());

        let click = gtk4::GestureClick::builder().button(3).build();
        let pop_weak = ctx_pop.downgrade();
        click.connect_pressed(move |gesture, _, x, y| {
            let Some(pop) = pop_weak.upgrade() else {
                return;
            };
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            pop.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            pop.popup();
        });
        card.add_controller(click);
    }

    fn handle_primary_click(&self, item: AgentHistoryItemInfo) {
        if self.inner.state.borrow().renaming_session_id.as_deref()
            == Some(item.detail.base.id.as_str())
        {
            return;
        }
        if is_history_item_recoverable(&item) {
            self.inner.popover.popdown();
            let cb = self.inner.state.borrow().on_resume.clone();
            if let Some(cb) = cb {
                cb(item.detail);
            }
        } else {
            let id = item.detail.base.id;
            {
                let mut st = self.inner.state.borrow_mut();
                if st.expanded_session_id.as_deref() == Some(id.as_str()) {
                    st.expanded_session_id = None;
                } else {
                    st.expanded_session_id = Some(id);
                }
            }
            self.render_items();
        }
    }

    fn begin_rename(&self, item: &AgentHistoryItemInfo) {
        let draft = item
            .detail
            .title
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        {
            let mut st = self.inner.state.borrow_mut();
            st.renaming_session_id = Some(item.detail.base.id.clone());
            st.rename_draft = draft;
            st.rename_error = None;
        }
        self.render_items();
    }

    fn cancel_rename(&self) {
        {
            let mut st = self.inner.state.borrow_mut();
            st.renaming_session_id = None;
            st.rename_draft.clear();
            st.rename_error = None;
        }
        self.render_items();
    }

    fn commit_rename(&self, id: &str) {
        let (core, trimmed, expected_gen, expected_vault) = {
            let st = self.inner.state.borrow();
            (
                st.core.clone(),
                st.rename_draft.trim().to_string(),
                st.context_gen,
                st.vault_root.clone(),
            )
        };
        if trimmed.is_empty() {
            self.inner.state.borrow_mut().rename_error = Some(localize_core_error_for(
                current_lang(),
                "history.invalid_title",
            ));
            self.render_items();
            return;
        }
        let Some(core) = core else { return };
        {
            let mut st = self.inner.state.borrow_mut();
            st.busy = true;
            st.rename_error = None;
            st.banner = None;
        }
        self.sync_banner_ui();
        self.sync_status_ui();
        self.render_items();

        let id_owned = id.to_string();
        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || {
                core.rename_agent_session(id_owned, trimmed)
                    .map_err(|e| e.to_string())
            })
            .await
            .unwrap_or_else(|_| Err("history.session_missing".to_string()));
            let Some(inner) = weak.upgrade() else { return };
            let this = HistoryPopover { inner };
            {
                let st = this.inner.state.borrow();
                if st.context_gen != expected_gen || st.vault_root != expected_vault {
                    return;
                }
            }
            this.inner.state.borrow_mut().busy = false;
            match res {
                Ok(updated) => {
                    let updated_id = updated.base.id.clone();
                    let updated_title = updated.title.clone();
                    let on_renamed = {
                        let mut st = this.inner.state.borrow_mut();
                        st.renaming_session_id = None;
                        st.rename_draft.clear();
                        st.rename_error = None;
                        if let Some(slot) = st
                            .items
                            .iter_mut()
                            .find(|it| it.detail.base.id == updated_id)
                        {
                            slot.detail = updated;
                        }
                        st.callbacks.on_renamed.clone()
                    };
                    if let Some(cb) = on_renamed {
                        cb(updated_id, updated_title);
                    }
                    this.sync_status_ui();
                    this.render_items();
                    this.reload();
                }
                Err(err) => {
                    let msg = localize_core_error_for(current_lang(), &err.to_string());
                    {
                        let mut st = this.inner.state.borrow_mut();
                        if st.renaming_session_id.is_some() {
                            st.rename_error = Some(msg.clone());
                        }
                    }
                    this.set_banner(BannerKind::Error, msg);
                    this.sync_status_ui();
                    this.render_items();
                }
            }
        });
    }

    /// 发起单条删除：先做活动会话护栏校验（覆盖本窗及兄弟窗口存活 `Ready` 会话），再弹出 `adw::AlertDialog` 二次确认。
    pub fn request_delete_item(&self, item: AgentHistoryItemInfo) -> bool {
        let live_ids = self.active_live_session_ids();
        let Some(confirmation) =
            build_delete_confirmation_with_live(&item, &live_ids, current_lang())
        else {
            self.set_banner(
                BannerKind::Error,
                localize_core_error_for(current_lang(), "history.session_active"),
            );
            return false;
        };
        let Some(win) = self.parent_window() else {
            return false;
        };
        self.clear_banner();
        self.inner.popover.popdown();
        let dialog = self.build_delete_dialog(confirmation);
        self.present_dialog(&dialog, &win);
        true
    }

    fn build_delete_dialog(&self, confirmation: HistoryDeleteConfirmation) -> adw::AlertDialog {
        let (expected_gen, expected_vault) = {
            let st = self.inner.state.borrow();
            (st.context_gen, st.vault_root.clone())
        };
        let dialog = adw::AlertDialog::builder()
            .heading(&confirmation.confirm_title)
            .body(&confirmation.message)
            .build();
        dialog.add_response("cancel", tr(Key::Cancel));
        dialog.add_response("delete", &confirmation.destructive_label);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(&self.inner);
        dialog.connect_response(None, move |_, resp| {
            let Some(inner) = weak.upgrade() else { return };
            inner.state.borrow_mut().active_dialog = None;
            {
                let st = inner.state.borrow();
                if st.context_gen != expected_gen || st.vault_root != expected_vault {
                    return;
                }
            }
            if resp == "delete" {
                (HistoryPopover { inner }).confirm_delete_session(confirmation.clone());
            }
        });
        dialog
    }

    fn confirm_delete_session(&self, confirmation: HistoryDeleteConfirmation) {
        let live_ids = self.active_live_session_ids();
        if live_ids.contains(&confirmation.session_id) {
            self.set_banner(
                BannerKind::Error,
                localize_core_error_for(current_lang(), "history.session_active"),
            );
            return;
        }
        let blocked_by_state = self
            .inner
            .state
            .borrow()
            .items
            .iter()
            .find(|it| it.detail.base.id == confirmation.session_id)
            .is_some_and(|it| !can_delete_history_item_with_live(it, &live_ids));
        if blocked_by_state {
            self.set_banner(
                BannerKind::Error,
                localize_core_error_for(current_lang(), "history.session_active"),
            );
            return;
        }
        let (core, expected_gen, expected_vault) = {
            let st = self.inner.state.borrow();
            (st.core.clone(), st.context_gen, st.vault_root.clone())
        };
        let Some(core) = core else {
            return;
        };
        {
            let mut st = self.inner.state.borrow_mut();
            st.busy = true;
            st.banner = None;
        }
        self.sync_banner_ui();
        self.sync_status_ui();

        let session_id = confirmation.session_id;
        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            let id_call = session_id.clone();
            let res = gio::spawn_blocking(move || {
                core.delete_agent_session_checked(id_call)
                    .map_err(|e| e.to_string())
            })
            .await
            .unwrap_or_else(|_| Err("history.session_missing".to_string()));
            let Some(inner) = weak.upgrade() else { return };
            let this = HistoryPopover { inner };
            {
                let st = this.inner.state.borrow();
                if st.context_gen != expected_gen || st.vault_root != expected_vault {
                    return;
                }
            }
            this.inner.state.borrow_mut().busy = false;
            match res {
                Ok(_) => {
                    let on_deleted = this.inner.state.borrow().callbacks.on_deleted.clone();
                    if let Some(cb) = on_deleted {
                        cb(vec![session_id]);
                    }
                    this.set_banner(
                        BannerKind::Notice,
                        tr(Key::AgentHistoryDeletedNotice).to_string(),
                    );
                    this.sync_status_ui();
                    this.reload();
                }
                Err(err) => {
                    this.set_banner(
                        BannerKind::Error,
                        localize_core_error_for(current_lang(), &err.to_string()),
                    );
                    this.sync_status_ui();
                }
            }
        });
    }

    fn active_cleanup_exclude_ids(&self) -> Vec<String> {
        self.active_live_session_ids().into_iter().collect()
    }

    /// 发起批量清理：先后台只读预览；若 0 条可清理则仅展示提示不弹窗。
    pub fn request_cleanup_ended(&self) {
        let (core, vault_root, expected_gen) = {
            let st = self.inner.state.borrow();
            (st.core.clone(), st.vault_root.clone(), st.context_gen)
        };
        let (Some(core), Some(vault_root)) = (core, vault_root) else {
            return;
        };
        let exclude_ids = self.active_cleanup_exclude_ids();
        {
            let mut st = self.inner.state.borrow_mut();
            st.busy = true;
            st.banner = None;
        }
        self.sync_banner_ui();
        self.sync_status_ui();

        let expected_vault = Some(vault_root.clone());
        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || {
                core.preview_cleanup_ended_agent_sessions(Some(vault_root), exclude_ids)
                    .map_err(|e| e.to_string())
            })
            .await
            .unwrap_or_else(|_| Err("history.session_missing".to_string()));
            let Some(inner) = weak.upgrade() else { return };
            let this = HistoryPopover { inner };
            {
                let st = this.inner.state.borrow();
                if st.context_gen != expected_gen || st.vault_root != expected_vault {
                    return;
                }
            }
            this.inner.state.borrow_mut().busy = false;
            this.sync_status_ui();
            match res {
                Ok(preview) => {
                    let Some(confirmation) = build_cleanup_confirmation(preview, current_lang())
                    else {
                        this.set_banner(
                            BannerKind::Notice,
                            tr(Key::AgentHistoryNoCleanup).to_string(),
                        );
                        return;
                    };
                    let Some(win) = this.parent_window() else {
                        return;
                    };
                    this.inner.popover.popdown();
                    let dialog = this.build_cleanup_dialog(confirmation);
                    this.present_dialog(&dialog, &win);
                }
                Err(err) => {
                    this.set_banner(
                        BannerKind::Error,
                        localize_core_error_for(current_lang(), &err.to_string()),
                    );
                }
            }
        });
    }

    fn build_cleanup_dialog(&self, confirmation: HistoryCleanupConfirmation) -> adw::AlertDialog {
        let (expected_gen, expected_vault) = {
            let st = self.inner.state.borrow();
            (st.context_gen, st.vault_root.clone())
        };
        let dialog = adw::AlertDialog::builder()
            .heading(&confirmation.confirm_title)
            .body(&confirmation.message)
            .build();
        dialog.add_response("cancel", tr(Key::Cancel));
        dialog.add_response("cleanup", &confirmation.destructive_label);
        dialog.set_response_appearance("cleanup", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(&self.inner);
        dialog.connect_response(None, move |_, resp| {
            let Some(inner) = weak.upgrade() else { return };
            inner.state.borrow_mut().active_dialog = None;
            {
                let st = inner.state.borrow();
                if st.context_gen != expected_gen || st.vault_root != expected_vault {
                    return;
                }
            }
            if resp == "cleanup" {
                (HistoryPopover { inner }).execute_cleanup_ended(confirmation.clone());
            }
        });
        dialog
    }

    fn execute_cleanup_ended(&self, confirmation: HistoryCleanupConfirmation) {
        let (core, vault_root, expected_gen) = {
            let st = self.inner.state.borrow();
            (st.core.clone(), st.vault_root.clone(), st.context_gen)
        };
        let (Some(core), Some(vault_root)) = (core, vault_root) else {
            return;
        };
        let session_ids = confirmation.preview.session_ids;
        let exclude_ids = self.active_cleanup_exclude_ids();
        {
            let mut st = self.inner.state.borrow_mut();
            st.busy = true;
            st.banner = None;
        }
        self.sync_banner_ui();
        self.sync_status_ui();

        let expected_vault = Some(vault_root.clone());
        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || {
                core.cleanup_ended_agent_sessions(Some(vault_root), Some(session_ids), exclude_ids)
                    .map_err(|e| e.to_string())
            })
            .await
            .unwrap_or_else(|_| Err("history.session_missing".to_string()));
            let Some(inner) = weak.upgrade() else { return };
            let this = HistoryPopover { inner };
            {
                let st = this.inner.state.borrow();
                if st.context_gen != expected_gen || st.vault_root != expected_vault {
                    return;
                }
            }
            this.inner.state.borrow_mut().busy = false;
            match res {
                Ok(report) => {
                    let on_deleted = this.inner.state.borrow().callbacks.on_deleted.clone();
                    if let Some(cb) = on_deleted {
                        cb(report.deleted_ids.clone());
                    }
                    let size_text = format_history_bytes(report.reclaimed_bytes);
                    let notice = if report.skipped_active_ids.is_empty() {
                        fmt2_for(
                            current_lang(),
                            Key::AgentHistoryCleanupDoneNotice,
                            report.deleted_ids.len(),
                            size_text,
                        )
                    } else {
                        fmt3_for(
                            current_lang(),
                            Key::AgentHistoryCleanupDoneKeptNotice,
                            report.deleted_ids.len(),
                            size_text,
                            report.skipped_active_ids.len(),
                        )
                    };
                    if let Some(first_fail) = report.failed.first() {
                        this.set_banner(
                            BannerKind::Error,
                            localize_core_error_for(current_lang(), &first_fail.reason),
                        );
                    } else {
                        this.set_banner(BannerKind::Notice, notice);
                    }
                    this.sync_status_ui();
                    this.reload();
                }
                Err(err) => {
                    this.set_banner(
                        BannerKind::Error,
                        localize_core_error_for(current_lang(), &err.to_string()),
                    );
                    this.sync_status_ui();
                }
            }
        });
    }

    fn present_dialog(&self, dialog: &adw::AlertDialog, parent: &gtk4::Window) {
        self.force_close_active_dialog();
        let weak_dlg = glib::WeakRef::new();
        weak_dlg.set(Some(dialog));
        self.inner.state.borrow_mut().active_dialog = Some(weak_dlg);
        dialog.present(Some(parent));
    }

    #[cfg(test)]
    pub fn items(&self) -> Vec<AgentHistoryItemInfo> {
        self.inner.state.borrow().items.clone()
    }

    #[cfg(test)]
    pub fn records(&self) -> Vec<AgentSessionDetailInfo> {
        self.inner
            .state
            .borrow()
            .items
            .iter()
            .map(|i| i.detail.clone())
            .collect()
    }

    #[cfg(test)]
    pub fn list_box(&self) -> &gtk4::Box {
        &self.inner.list_box
    }

    #[cfg(test)]
    pub fn banner_text(&self) -> Option<String> {
        self.inner
            .state
            .borrow()
            .banner
            .as_ref()
            .map(|(_, s)| s.clone())
    }

    #[cfg(test)]
    pub fn is_loading(&self) -> bool {
        self.inner.state.borrow().loading
    }

    #[cfg(test)]
    pub fn is_busy(&self) -> bool {
        self.inner.state.borrow().busy
    }

    #[cfg(test)]
    pub fn set_search_query_for_test(&self, query: &str, debounce_ms: u64) {
        {
            let mut st = self.inner.state.borrow_mut();
            st.suppress_filter_signals = true;
            st.query = query.to_string();
        }
        self.inner.search_entry.set_text(query);
        self.inner.state.borrow_mut().suppress_filter_signals = false;
        self.schedule_search(debounce_ms);
    }

    #[cfg(test)]
    pub fn set_state_filter_for_test(&self, filter: HistoryStateFilter) {
        {
            let mut st = self.inner.state.borrow_mut();
            st.suppress_filter_signals = true;
            st.state_filter = filter;
        }
        self.inner.state_dropdown.set_selected(filter.index());
        self.inner.state.borrow_mut().suppress_filter_signals = false;
        self.sync_filter_dropdown_styles();
        self.schedule_search(0);
    }

    #[cfg(test)]
    pub fn set_adapter_filter_for_test(&self, adapter: Option<&str>) {
        let idx = {
            let mut st = self.inner.state.borrow_mut();
            st.suppress_filter_signals = true;
            st.adapter_filter = adapter.map(|s| s.trim().to_ascii_lowercase());
            st.adapter_filter
                .as_deref()
                .and_then(|sel| st.available_adapters.iter().position(|a| a == sel))
                .map(|i| (i + 1) as u32)
                .unwrap_or(0)
        };
        self.inner.adapter_dropdown.set_selected(idx);
        self.inner.state.borrow_mut().suppress_filter_signals = false;
        self.sync_filter_dropdown_styles();
        self.schedule_search(0);
    }

    #[cfg(test)]
    pub fn click_primary_for_test(&self, id: &str) {
        let item = self
            .inner
            .state
            .borrow()
            .items
            .iter()
            .find(|it| it.detail.base.id == id)
            .cloned();
        if let Some(item) = item {
            self.handle_primary_click(item);
        }
    }

    #[cfg(test)]
    pub fn expanded_session_id_for_test(&self) -> Option<String> {
        self.inner.state.borrow().expanded_session_id.clone()
    }

    #[cfg(test)]
    pub fn begin_rename_for_test(&self, id: &str) {
        let item = self
            .inner
            .state
            .borrow()
            .items
            .iter()
            .find(|it| it.detail.base.id == id)
            .cloned();
        if let Some(item) = item {
            self.begin_rename(&item);
        }
    }

    #[cfg(test)]
    pub fn set_rename_draft_for_test(&self, draft: &str) {
        self.inner.state.borrow_mut().rename_draft = draft.to_string();
    }

    #[cfg(test)]
    pub fn commit_rename_for_test(&self, id: &str) {
        self.commit_rename(id);
    }

    #[cfg(test)]
    pub fn rename_error_for_test(&self) -> Option<String> {
        self.inner.state.borrow().rename_error.clone()
    }

    #[cfg(test)]
    pub fn confirm_delete_for_test(&self, confirmation: HistoryDeleteConfirmation) {
        self.confirm_delete_session(confirmation);
    }

    #[cfg(test)]
    pub fn execute_cleanup_for_test(&self, confirmation: HistoryCleanupConfirmation) {
        self.execute_cleanup_ended(confirmation);
    }

    #[cfg(test)]
    pub fn has_active_dialog_for_test(&self) -> bool {
        self.inner
            .state
            .borrow()
            .active_dialog
            .as_ref()
            .and_then(|w| w.upgrade())
            .is_some()
    }
}

/// 严格十进制体积格式化（`0 KB` / `B` / `KB` / `MB` / `GB`，严禁 `KiB` / `MiB`）。
pub fn format_history_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return "0 KB".to_string();
    }
    if bytes < 1_000 {
        return format!("{bytes} B");
    }
    let kb = bytes as f64 / 1_000.0;
    if bytes < 1_000_000 {
        if kb < 10.0 {
            return format!("{kb:.1} KB");
        }
        return format!("{} KB", kb.round() as u64);
    }
    let mb = bytes as f64 / 1_000_000.0;
    if bytes < 1_000_000_000 {
        if mb < 10.0 {
            return format!("{mb:.1} MB");
        }
        return format!("{} MB", mb.round() as u64);
    }
    let gb = bytes as f64 / 1_000_000_000.0;
    format!("{gb:.2} GB")
}

pub fn adapter_display_name(adapter: &str) -> String {
    let trimmed = adapter.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "codex" => "Codex".to_string(),
        "acp" => "ACP".to_string(),
        "openai" => "OpenAI".to_string(),
        "anthropic" => "Anthropic".to_string(),
        _ => trimmed.to_string(),
    }
}

/// 判断历史项是否可原地恢复（可用完整快照 + 已支持协议适配器 + 非空外部会话 ID）。
pub fn is_history_item_recoverable(item: &AgentHistoryItemInfo) -> bool {
    item.has_usable_snapshot
        && normalize_panel_adapter(item.detail.adapter.as_deref()).is_some()
        && item
            .detail
            .external_session_id
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
}

/// 判断历史项是否允许删除（`running` / `preparing` 及任一窗口存活会话（含 `Ready`）一律禁删）。
pub fn can_delete_history_item_with_live(
    item: &AgentHistoryItemInfo,
    live_session_ids: &BTreeSet<String>,
) -> bool {
    let state = item.detail.base.state.trim().to_ascii_lowercase();
    if state == "running" || state == "preparing" {
        return false;
    }
    if live_session_ids.contains(&item.detail.base.id) {
        return false;
    }
    true
}

/// 判断历史项是否允许删除（单 ID 便捷版本）。
#[cfg(test)]
pub fn can_delete_history_item(
    item: &AgentHistoryItemInfo,
    active_busy_session_id: Option<&str>,
) -> bool {
    let live: BTreeSet<String> = active_busy_session_id
        .map(str::to_string)
        .into_iter()
        .collect();
    can_delete_history_item_with_live(item, &live)
}

/// 构造单条删除二次确认冻结数据（按全存活会话集合校验）；存活会话直接拒绝并返回 `None`。
pub fn build_delete_confirmation_with_live(
    item: &AgentHistoryItemInfo,
    live_session_ids: &BTreeSet<String>,
    lang: Lang,
) -> Option<HistoryDeleteConfirmation> {
    if !can_delete_history_item_with_live(item, live_session_ids) {
        return None;
    }
    let title = history_display_title(&item.detail);
    let message = if item.has_usable_snapshot {
        fmt3_for(
            lang,
            Key::AgentHistoryDeleteSnapshotBody,
            &title,
            format_history_bytes(item.snapshot_bytes),
            format_history_bytes(item.disk_bytes),
        )
    } else {
        fmt1_for(lang, Key::AgentHistoryDeleteNoSnapshotBody, &title)
    };
    Some(HistoryDeleteConfirmation {
        session_id: item.detail.base.id.clone(),
        title,
        has_usable_snapshot: item.has_usable_snapshot,
        snapshot_bytes: item.snapshot_bytes,
        disk_bytes: item.disk_bytes,
        confirm_title: tr_for(lang, Key::AgentHistoryDeleteHeading).to_string(),
        message,
        destructive_label: tr_for(lang, Key::AgentHistoryDeleteConfirm).to_string(),
    })
}

/// 构造单条删除二次确认冻结数据；活动会话直接拒绝并返回 `None`。
#[cfg(test)]
pub fn build_delete_confirmation(
    item: &AgentHistoryItemInfo,
    active_busy_session_id: Option<&str>,
    lang: Lang,
) -> Option<HistoryDeleteConfirmation> {
    let live: BTreeSet<String> = active_busy_session_id
        .map(str::to_string)
        .into_iter()
        .collect();
    build_delete_confirmation_with_live(item, &live, lang)
}

/// 构造批量清理已结束会话二次确认冻结数据；`session_count == 0` 返回 `None`。
pub fn build_cleanup_confirmation(
    preview: AgentHistoryCleanupPreviewInfo,
    lang: Lang,
) -> Option<HistoryCleanupConfirmation> {
    if preview.session_count == 0 {
        return None;
    }
    let size_text = format_history_bytes(preview.estimated_reclaim_bytes);
    let message = if preview.snapshot_session_count > 0 {
        fmt3_for(
            lang,
            Key::AgentHistoryCleanupSnapshotBody,
            preview.session_count,
            size_text,
            preview.snapshot_session_count,
        )
    } else {
        fmt2_for(
            lang,
            Key::AgentHistoryCleanupNoSnapshotBody,
            preview.session_count,
            size_text,
        )
    };
    Some(HistoryCleanupConfirmation {
        preview,
        confirm_title: tr_for(lang, Key::AgentHistoryCleanupHeading).to_string(),
        message,
        destructive_label: tr_for(lang, Key::AgentHistoryCleanupConfirm).to_string(),
    })
}

pub fn format_friendly_session_time(timestamp_ms: i64) -> String {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(timestamp_ms);
    format_friendly_session_time_at(timestamp_ms, now_ms, current_lang())
}

pub fn format_friendly_session_time_at(timestamp_ms: i64, now_ms: i64, lang: Lang) -> String {
    let delta = now_ms.saturating_sub(timestamp_ms);
    if delta > -60_000 && delta < 60_000 {
        return tr_for(lang, Key::AgentHistoryJustNow).to_string();
    }
    format_session_time(timestamp_ms)
}

/// 仅保留具备有效协议适配器（`acp` / `codex`）与非空 `external_session_id` 的历史会话详情。
#[cfg(test)]
pub fn filter_recoverable_detail_sessions(
    records: Vec<AgentSessionDetailInfo>,
) -> Vec<AgentSessionDetailInfo> {
    let mut seen = std::collections::HashSet::new();
    records
        .into_iter()
        .filter(|rec| {
            normalize_panel_adapter(rec.adapter.as_deref()).is_some()
                && rec
                    .external_session_id
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|id| {
                        !id.is_empty()
                            && seen.insert((
                                rec.profile_id.clone(),
                                rec.adapter.clone(),
                                id.to_owned(),
                            ))
                    })
        })
        .collect()
}

pub fn history_display_title(rec: &AgentSessionDetailInfo) -> String {
    if let Some(title) = rec
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return title.to_string();
    }
    short_session_id(rec.external_session_id.as_deref().unwrap_or(""))
}

pub fn history_badge_label(
    rec: &AgentSessionDetailInfo,
    profile_names: &HashMap<String, String>,
) -> String {
    if let Some(pid) = rec
        .profile_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Some(name) = profile_names.get(pid)
        && !name.trim().is_empty()
    {
        return name.trim().to_string();
    }
    match normalize_panel_adapter(rec.adapter.as_deref()) {
        Some("acp") => "ACP".to_string(),
        Some("codex") => "Codex".to_string(),
        Some("openai") => "OpenAI".to_string(),
        Some("anthropic") => "Anthropic".to_string(),
        _ => String::new(),
    }
}

pub fn short_session_id(raw: &str) -> String {
    let trimmed = raw.trim();
    let prefix: String = trimmed.chars().take(8).collect();
    if trimmed.chars().count() > 8 {
        format!("{prefix}…")
    } else {
        prefix
    }
}

pub fn format_session_time(timestamp_ms: i64) -> String {
    glib::DateTime::from_unix_utc(timestamp_ms / 1000)
        .and_then(|dt| dt.to_local())
        .and_then(|dt| dt.format("%m-%d %H:%M"))
        .map(|s| s.to_string())
        .unwrap_or_else(|_| timestamp_ms.to_string())
}

fn state_dot_class(state: &str) -> &'static str {
    match state.trim().to_ascii_lowercase().as_str() {
        "running" | "ready" => "hortus-agent-history-dot-running",
        "preparing" | "interrupted" => "hortus-agent-history-dot-warn",
        "failed" | "cancelled" => "hortus-agent-history-dot-err",
        _ => "hortus-agent-history-dot-idle",
    }
}

fn localize_history_state(state: &str) -> &'static str {
    match state.trim().to_ascii_lowercase().as_str() {
        "preparing" => tr(Key::StatePreparing),
        "ready" => tr(Key::StateReady),
        "running" => tr(Key::StateRunning),
        "exited" => tr(Key::StateExited),
        "interrupted" => tr(Key::StateInterrupted),
        "cancelled" => tr(Key::StateCancelled),
        _ => tr(Key::StateFailed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hortus_ffi::AgentSessionInfo;

    fn sample_detail(
        id: &str,
        adapter: Option<&str>,
        external: Option<&str>,
        profile_id: Option<&str>,
        title: Option<&str>,
    ) -> AgentSessionDetailInfo {
        AgentSessionDetailInfo {
            base: AgentSessionInfo {
                id: id.into(),
                vault: "/tmp/vault".into(),
                state: "exited".into(),
                snapshot_path: "/tmp/snap".into(),
                created_at_ms: 1_700_000_000_000,
                started_at_ms: None,
                ended_at_ms: None,
                entries: 1,
                bytes: 64,
                method: "copy".into(),
                error: None,
                usable: true,
                snapshot_at_ms: 1_700_000_000_000,
                exit_code: Some(0),
            },
            adapter: adapter.map(str::to_string),
            external_session_id: external.map(str::to_string),
            profile_id: profile_id.map(str::to_string),
            title: title.map(str::to_string),
            updated_at_ms: Some(1_700_000_120_000),
            has_transcript: true,
        }
    }

    fn sample_item(
        id: &str,
        state: &str,
        has_usable_snapshot: bool,
        snapshot_bytes: u64,
        disk_bytes: u64,
    ) -> AgentHistoryItemInfo {
        let mut detail = sample_detail(
            id,
            Some("acp"),
            Some("acp-ext-123456789"),
            Some("agy-1"),
            Some("Demo Session"),
        );
        detail.base.state = state.into();
        detail.base.usable = has_usable_snapshot;
        AgentHistoryItemInfo {
            detail,
            has_usable_snapshot,
            snapshot_bytes,
            disk_bytes,
            matched_in_title: false,
            matched_snippet: None,
        }
    }

    #[test]
    fn api_adapters_display_names_badges_and_recoverable_filtering() {
        assert_eq!(adapter_display_name("openai"), "OpenAI");
        assert_eq!(adapter_display_name("anthropic"), "Anthropic");
        assert_eq!(adapter_display_name("Anthropic"), "Anthropic");

        let mk =
            |id: &str, adapter: &str, ext: Option<&str>, usable_snap: bool| AgentHistoryItemInfo {
                detail: sample_detail(id, Some(adapter), ext, Some("p-api"), Some("API chat")),
                has_usable_snapshot: usable_snap,
                snapshot_bytes: 128,
                disk_bytes: 256,
                matched_in_title: false,
                matched_snippet: None,
            };
        let oa = mk("s1", "openai", Some("s1"), true);
        let ant = mk("s2", "anthropic", Some("s2"), true);
        let ant_broken = mk("s3", "anthropic", Some("s3"), false);
        assert!(is_history_item_recoverable(&oa));
        assert!(is_history_item_recoverable(&ant));
        assert!(!is_history_item_recoverable(&ant_broken));
        assert_eq!(history_badge_label(&oa.detail, &HashMap::new()), "OpenAI");
        assert_eq!(
            history_badge_label(&ant.detail, &HashMap::new()),
            "Anthropic"
        );
        let filtered = filter_recoverable_detail_sessions(vec![oa.detail, ant.detail]);
        assert_eq!(filtered.len(), 2);
    }

    #[test]
    fn filter_recoverable_detail_sessions_and_labels_prefer_title_and_profile_name() {
        let records = vec![
            sample_detail(
                "1",
                Some("acp"),
                Some("acp-ext-123456789"),
                Some("agy-1"),
                Some("Summarize architecture"),
            ),
            sample_detail("2", Some("codex"), Some("codex-thread-99"), None, None),
            sample_detail("3", None, Some("orphan-id"), None, None),
            sample_detail("4", Some("acp"), None, None, None),
            sample_detail("5", Some("acp"), Some("   "), None, None),
            sample_detail("6", Some("terminal"), Some("term-1"), None, None),
        ];
        let filtered = filter_recoverable_detail_sessions(records);
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].base.id, "1");
        assert_eq!(filtered[1].base.id, "2");
        assert_eq!(
            history_display_title(&filtered[0]),
            "Summarize architecture"
        );
        assert_eq!(history_display_title(&filtered[1]), "codex-th…");

        let names = HashMap::from([("agy-1".to_string(), "Antigravity CLI".to_string())]);
        assert_eq!(history_badge_label(&filtered[0], &names), "Antigravity CLI");
        assert_eq!(history_badge_label(&filtered[1], &names), "Codex");
        assert_eq!(short_session_id("acp-ext-123456789"), "acp-ext-…");
    }

    #[test]
    fn format_history_bytes_uses_strict_decimal_units() {
        assert_eq!(format_history_bytes(0), "0 KB");
        assert_eq!(format_history_bytes(42), "42 B");
        assert_eq!(format_history_bytes(999), "999 B");
        assert_eq!(format_history_bytes(1_000), "1.0 KB");
        assert_eq!(format_history_bytes(9_460), "9.5 KB");
        assert_eq!(format_history_bytes(12_400), "12 KB");
        assert_eq!(format_history_bytes(1_250_000), "1.2 MB");
        assert_eq!(format_history_bytes(25_600_000), "26 MB");
        assert_eq!(format_history_bytes(1_500_000_000), "1.50 GB");
        for sample in [0, 500, 1_500, 50_000, 2_000_000, 3_000_000_000] {
            let formatted = format_history_bytes(sample);
            assert!(!formatted.contains("KiB") && !formatted.contains("MiB"));
        }
    }

    #[test]
    fn state_filter_mappings_and_friendly_time_match_spec() {
        assert!(HistoryStateFilter::All.states().is_empty());
        assert!(!HistoryStateFilter::All.only_recoverable());
        assert!(HistoryStateFilter::Recoverable.states().is_empty());
        assert!(HistoryStateFilter::Recoverable.only_recoverable());
        assert_eq!(
            HistoryStateFilter::Running.states(),
            vec!["running", "preparing", "ready"]
        );
        assert_eq!(
            HistoryStateFilter::Ended.states(),
            vec!["exited", "interrupted"]
        );
        assert_eq!(
            HistoryStateFilter::Failed.states(),
            vec!["failed", "cancelled"]
        );

        let now = 1_700_000_000_000i64;
        assert_eq!(
            format_friendly_session_time_at(now - 30_000, now, Lang::En),
            "Just now"
        );
        assert_eq!(
            format_friendly_session_time_at(now - 30_000, now, Lang::ZhHans),
            "刚刚"
        );
        assert_ne!(
            format_friendly_session_time_at(now - 120_000, now, Lang::En),
            "Just now"
        );
    }

    #[test]
    fn recoverability_delete_guards_and_confirmation_copy() {
        let exited_snap = sample_item("s1", "exited", true, 4_200, 5_600);
        assert!(is_history_item_recoverable(&exited_snap));
        assert!(can_delete_history_item(&exited_snap, None));
        assert!(!can_delete_history_item(&exited_snap, Some("s1")));

        let broken_snap = sample_item("s2", "exited", false, 0, 1_200);
        assert!(!is_history_item_recoverable(&broken_snap));
        assert!(can_delete_history_item(&broken_snap, None));

        let running = sample_item("s3", "running", true, 1_000, 2_000);
        let preparing = sample_item("s4", "preparing", false, 0, 100);
        assert!(!can_delete_history_item(&running, None));
        assert!(!can_delete_history_item(&preparing, None));
        assert!(build_delete_confirmation(&running, None, Lang::ZhHans).is_none());

        let del_snap_zh = build_delete_confirmation(&exited_snap, None, Lang::ZhHans).unwrap();
        assert!(del_snap_zh.has_usable_snapshot);
        assert!(del_snap_zh.message.contains("4.2 KB"));
        assert!(del_snap_zh.message.contains("5.6 KB"));
        assert!(del_snap_zh.message.contains("无法再恢复"));

        let del_plain_zh = build_delete_confirmation(&broken_snap, None, Lang::ZhHans).unwrap();
        assert!(!del_plain_zh.has_usable_snapshot);
        assert!(del_plain_zh.message.contains("不会修改你的文件夹内容"));

        assert!(
            build_cleanup_confirmation(
                AgentHistoryCleanupPreviewInfo {
                    session_ids: vec![],
                    session_count: 0,
                    snapshot_session_count: 0,
                    estimated_reclaim_bytes: 0,
                    skipped_active_count: 0,
                },
                Lang::ZhHans,
            )
            .is_none()
        );
        let cleanup_zh = build_cleanup_confirmation(
            AgentHistoryCleanupPreviewInfo {
                session_ids: vec!["a".into(), "b".into()],
                session_count: 2,
                snapshot_session_count: 1,
                estimated_reclaim_bytes: 12_300,
                skipped_active_count: 1,
            },
            Lang::ZhHans,
        )
        .unwrap();
        assert!(cleanup_zh.message.contains("2 个已结束会话"));
        assert!(cleanup_zh.message.contains("12 KB"));
        assert!(cleanup_zh.message.contains("1 个包含快照"));
        assert!(cleanup_zh.message.contains("无法再恢复改动"));
        assert!(cleanup_zh.message.contains("运行中的会话将保留"));
    }
}
