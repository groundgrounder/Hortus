// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use crate::core::FileKind;
use crate::core::model::HeadingItem;
use crate::editor::{
    EditState, FindBar, FormatToolbar, LinkCompletion, LivePreviewBlocksController,
    LivePreviewController,
};
use crate::platform::{HortusEditHost, HortusReadingViewport};
use crate::reading::ReadingSurfaceHandle;
use crate::render::diagram::RenderedDiagram;
use crate::render::math::MathRenderService;
use crate::services::{AppServices, VaultContext};
use gtk4::glib;
use hortus_ffi::DocumentSession;
use libadwaita as adw;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(feature = "automation")]
use std::time::Instant;

pub fn allocate_tab_id() -> u64 {
    static NEXT_TAB_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_TAB_ID.fetch_add(1, Ordering::Relaxed)
}

pub enum NoteNavTarget {
    Heading(String),
    Utf16(u64),
    SourceLine {
        start_line: u32,
        end_line: Option<u32>,
        column: Option<u32>,
        enter_edit: bool,
    },
}

pub struct OpenNoteTab {
    pub tab_id: u64,
    pub pane_id: super::center_split::PaneId,
    pub path: String,
    pub shared_path: Rc<RefCell<String>>,
    pub vault_root: String,
    pub file_kind: FileKind,
    pub syntax_language: Option<&'static str>,
    pub page: adw::TabPage,
    pub content_stack: gtk4::Stack,
    pub reading_scrolled: gtk4::ScrolledWindow,
    pub reading_viewport: HortusReadingViewport,
    pub reading_slot: gtk4::Box,
    pub reading: Option<ReadingSurfaceHandle>,
    pub prepared_diagrams: Vec<RenderedDiagram>,
    /// 当前阅读表面使用的排版内容宽；用于防抖阈值判断与自动化报告。
    pub layout_width: f64,
    /// 阅读表面重建代号：丢弃过期的后台重排结果。
    pub reading_generation: u64,
    /// 当前阅读表面对应的文档修订号：用于判断切回阅读态是否需要刷新预览。
    pub reading_revision: u64,
    /// 最近一次已应用到编辑缓冲区的源码样式修订号（用于增量 `source_styles(since, false)`）。
    pub last_styled_revision: Option<u64>,
    /// 当前编辑缓冲区是否曾应用过纯文本词法标签（Markdown 模式下可跳过全缓冲清扫）。
    pub plain_text_tags_applied: bool,
    /// 阅读表面整棵销毁重建次数（窗口缩放期间应保持为 0）。
    pub surface_rebuilds: u32,
    /// 原地宽度重排次数。
    pub in_place_relayouts: u32,
    /// 编辑态延迟滚动代号：防止切回阅读态或重复切换后旧 idle 覆盖当前滚动。
    pub edit_scroll_gen: u64,
    pub edit_host: HortusEditHost,
    pub edit_scrolled: gtk4::ScrolledWindow,
    pub edit_view: gtk4::TextView,
    pub edit_buffer: gtk4::TextBuffer,
    pub text: String,
    pub headings: Vec<HeadingItem>,
    pub session: Option<Arc<DocumentSession>>,
    pub editing: bool,
    pub source_mode: bool,
    pub source_loaded: bool,
    pub reading_loaded: bool,
    pub pending_nav: Option<NoteNavTarget>,
    pub(super) source_highlight: Rc<super::source_nav::LineHighlight>,
    pub notice: gtk4::Revealer,
    pub notice_label: gtk4::Label,
    pub notice_actions: gtk4::Box,
    pub find: FindBar,
    pub completion: LinkCompletion,
    pub live_preview: LivePreviewController,
    pub live_preview_blocks: LivePreviewBlocksController,
    pub format_toolbar: FormatToolbar,
    pub format_toolbar_sync: Rc<RefCell<crate::window::format_toolbar::FormatToolbarSync>>,
    pub mode_anchor: Rc<crate::window::mode_anchor::EditAnchorGuard>,
    pub edit_state: Rc<RefCell<EditState>>,
}

impl OpenNoteTab {
    pub fn is_markdown(&self) -> bool {
        self.file_kind == FileKind::Markdown
    }

    pub fn is_mmd(&self) -> bool {
        self.file_kind == FileKind::Mermaid
    }

    pub fn is_readonly_source(&self) -> bool {
        !self.editing && self.source_mode
    }

    pub fn should_edit_view_be_editable(&self, locked: bool) -> bool {
        !locked && !self.is_readonly_source()
    }
}

#[derive(Clone)]
pub struct RestoredTabsOverride {
    pub tabs: Vec<String>,
    pub selected: Option<String>,
    pub views: HashMap<String, String>,
}

pub struct WindowState {
    #[cfg(feature = "automation")]
    pub started_at: Instant,
    pub self_keepalive: Option<Rc<crate::window::shell::WindowInner>>,
    pub services: Option<Arc<AppServices>>,
    pub vault_ctx: Option<Arc<VaultContext>>,
    pub pending_vault_root: Option<String>,
    pub standalone: Option<crate::window::standalone::StandaloneContext>,
    pub vault_sub_id: Option<u64>,
    pub vault_open_gen: u64,
    pub vault_switch_gen: u64,
    pub vault_switch_lock_gen: Option<u64>,
    pub window_reg_id: Option<u64>,
    pub window_reg_token: Option<u64>,
    pub window_id: String,
    pub login_path: Option<String>,
    pub login_proxy_env: BTreeMap<String, String>,
    pub initial_tabs_override: Option<RestoredTabsOverride>,
    pub initial_tabs_override_root: Option<PathBuf>,
    pub initial_tab_views: HashMap<String, String>,
    pub initial_tab_views_open_gen: u64,
    pub suppressing_session_save: bool,
    pub restoring_expected_tabs: HashSet<String>,
    pub restoring_session_snapshot: Option<RestoredTabsOverride>,
    pub math_service: Arc<MathRenderService>,
    pub scan_complete: bool,
    pub scan_micros: u64,
    pub pending_open_notes: Vec<String>,
    pub pending_open_notes_root: Option<PathBuf>,
    pub tabs: HashMap<String, OpenNoteTab>,
    pub outline_items: Vec<(u64, gtk4::Button)>,
    pub active_outline_index: Option<usize>,
    pub desired_left_width: f64,
    pub desired_right_width: f64,
    pub left_sidebar_width: f64,
    pub right_sidebar_width: f64,
    /// 用户在宽屏下显式选择的左右侧栏显隐意图；窄窗 `adw::Breakpoint` 临时折叠绝不改写这两项（F-15）。
    pub left_user_visible: bool,
    pub right_user_visible: bool,
    pub left_was_collapsed: bool,
    pub right_was_collapsed: bool,
    pub restoring_collapse_visibility: bool,
    pub pending_sidebar_widths: bool,
    pub resize_clamp_source: Option<glib::SourceId>,
    pub suppressing_layout_save: bool,
    pub layout_loaded: bool,
    pub layout_load_degraded: bool,
    pub degraded_baseline_left_width: f64,
    pub degraded_baseline_right_width: f64,
    pub layout_save_source: Option<glib::SourceId>,
    pub split_session_persist_source: Option<glib::SourceId>,
    pub last_applied_config: Option<crate::services::ConfigSnapshot>,
    /// 窗口是否运行于自动化模式（继承父窗及进程级标记，F-19）。
    pub automation_mode: bool,
    /// 用户级底部格式工具栏显隐开关（持久化于 `linux-prefs.toml`，默认 `true`）。
    pub show_format_toolbar: bool,
    pub format_toolbar_pref_user_set: bool,
    #[cfg(feature = "automation")]
    pub automation_triggered: bool,
    /// 原子保存与冲突副本的临时目录，始终位于笔记库之外。
    pub temp_dir: PathBuf,
    pub last_toast: Option<String>,
    /// 重命名/回收站执行期间暂停外部文件刷新，避免把自身操作误判为外部改动。
    pub files_busy: bool,
    pub pending_file_changes: Vec<String>,
    pub file_change_source: Option<glib::SourceId>,
    pub disk_poll_source: Option<glib::SourceId>,
    pub disk_poll_inflight: bool,
    #[cfg(feature = "automation")]
    pub automation_source: Option<glib::SourceId>,
    #[cfg(feature = "automation")]
    pub overview_source: Option<glib::SourceId>,
    pub close_approved: bool,
    pub window_close_inflight: bool,
    pub close_gate_blocks_new_tabs: bool,
    pub frozen_file_op_paths: Vec<(String, bool)>,
    pub queued_open_notes: Vec<(String, Option<NoteNavTarget>)>,
    pub active_tasks_close_confirmed: bool,
    pub active_tasks_prompt_inflight: bool,
    #[cfg(test)]
    pub active_task_guard_log: Vec<(
        crate::window::vault_lifecycle::ActiveTaskGuardKind,
        crate::window::vault_lifecycle::ActiveTasksSummary,
        String,
        String,
    )>,
    pub last_alert: Option<String>,
    pub last_alert_dialog: glib::WeakRef<adw::AlertDialog>,
    pub tab_menu_target: glib::WeakRef<adw::TabPage>,
    pub tab_menu_gen: u64,
    pub settings_dialog: Option<crate::settings::SettingsDialog>,
    /// 窗口销毁期间不再拦截 close-page，避免对已关闭页面调用 close_page_finish。
    pub disposing: bool,
    #[cfg(feature = "automation")]
    pub last_stage: String,
    #[cfg(feature = "automation")]
    pub theme_refreshes: u32,
    pub close_requests: u32,
    pub close_unsaved: u32,
    /// 回收站等已确认删除的路径：绕过关闭保护直接关闭对应标签页。
    pub force_close: HashSet<String>,
    /// 按精确 `tab_id` 放行的强关集合，避免同名新页误中路径级放行。
    pub force_close_tab_ids: HashSet<u64>,
    pub last_file_op: Option<serde_json::Value>,
}

impl WindowState {
    pub fn vault_root(&self) -> Option<String> {
        self.vault_ctx.as_ref().map(|ctx| ctx.root.clone())
    }

    pub fn vault_handle(&self) -> Option<Arc<hortus_ffi::VaultHandle>> {
        self.vault_ctx.as_ref().map(|ctx| Arc::clone(&ctx.handle))
    }

    pub fn is_path_frozen_for_file_op(&self, relpath: &str) -> bool {
        self.frozen_file_op_paths.iter().any(|(target, is_dir)| {
            relpath == target
                || (*is_dir && {
                    let prefix = format!("{target}/");
                    relpath.starts_with(&prefix)
                })
        })
    }

    pub fn has_any_tab_close_or_save_inflight(&self) -> bool {
        self.tabs.values().any(|tab| {
            let edit = tab.edit_state.borrow();
            edit.close_inflight || edit.save_inflight || edit.file_op_locked
        })
    }

    pub fn tab_by_identity(
        &self,
        tab_id: u64,
        vault_open_gen: u64,
        session_id: Option<&Arc<DocumentSession>>,
    ) -> Option<&OpenNoteTab> {
        if self.disposing || self.vault_open_gen != vault_open_gen {
            return None;
        }
        self.tabs.values().find(|tab| {
            tab.tab_id == tab_id
                && match session_id {
                    Some(expected) => tab
                        .session
                        .as_ref()
                        .is_some_and(|cur| Arc::ptr_eq(cur, expected)),
                    None => true,
                }
        })
    }

    pub fn tab_by_identity_mut(
        &mut self,
        tab_id: u64,
        vault_open_gen: u64,
        session_id: Option<&Arc<DocumentSession>>,
    ) -> Option<&mut OpenNoteTab> {
        if self.disposing || self.vault_open_gen != vault_open_gen {
            return None;
        }
        self.tabs.values_mut().find(|tab| {
            tab.tab_id == tab_id
                && match session_id {
                    Some(expected) => tab
                        .session
                        .as_ref()
                        .is_some_and(|cur| Arc::ptr_eq(cur, expected)),
                    None => true,
                }
        })
    }

    pub fn new(
        window_id: String,
        services: Option<Arc<AppServices>>,
        pending_open_notes: Vec<String>,
        math_service: Arc<MathRenderService>,
    ) -> Self {
        let default_w = crate::window::sidebar_resize::DEFAULT_SIDEBAR_WIDTH;
        Self {
            #[cfg(feature = "automation")]
            started_at: Instant::now(),
            self_keepalive: None,
            services,
            vault_ctx: None,
            pending_vault_root: None,
            standalone: None,
            vault_sub_id: None,
            vault_open_gen: 0,
            vault_switch_gen: 0,
            vault_switch_lock_gen: None,
            window_reg_id: None,
            window_reg_token: None,
            window_id,
            login_path: None,
            login_proxy_env: BTreeMap::new(),
            initial_tabs_override: None,
            initial_tabs_override_root: None,
            initial_tab_views: HashMap::new(),
            initial_tab_views_open_gen: 0,
            suppressing_session_save: false,
            restoring_expected_tabs: HashSet::new(),
            restoring_session_snapshot: None,
            math_service,
            scan_complete: false,
            scan_micros: 0,
            pending_open_notes,
            pending_open_notes_root: None,
            tabs: HashMap::new(),
            outline_items: Vec::new(),
            active_outline_index: None,
            desired_left_width: default_w,
            desired_right_width: default_w,
            left_sidebar_width: default_w,
            right_sidebar_width: default_w,
            left_user_visible: true,
            right_user_visible: true,
            left_was_collapsed: false,
            right_was_collapsed: false,
            restoring_collapse_visibility: false,
            pending_sidebar_widths: false,
            resize_clamp_source: None,
            suppressing_layout_save: false,
            layout_loaded: false,
            layout_load_degraded: false,
            degraded_baseline_left_width: default_w,
            degraded_baseline_right_width: default_w,
            layout_save_source: None,
            split_session_persist_source: None,
            last_applied_config: None,
            automation_mode: crate::services::ui_prefs::is_process_automation_mode(),
            show_format_toolbar: true,
            format_toolbar_pref_user_set: false,
            #[cfg(feature = "automation")]
            automation_triggered: false,
            temp_dir: crate::files::operations::default_edit_temp_candidate(),
            last_toast: None,
            files_busy: false,
            pending_file_changes: Vec::new(),
            file_change_source: None,
            disk_poll_source: None,
            disk_poll_inflight: false,
            #[cfg(feature = "automation")]
            automation_source: None,
            #[cfg(feature = "automation")]
            overview_source: None,
            close_approved: false,
            window_close_inflight: false,
            close_gate_blocks_new_tabs: false,
            frozen_file_op_paths: Vec::new(),
            queued_open_notes: Vec::new(),
            active_tasks_close_confirmed: false,
            active_tasks_prompt_inflight: false,
            #[cfg(test)]
            active_task_guard_log: Vec::new(),
            last_alert: None,
            last_alert_dialog: glib::WeakRef::new(),
            tab_menu_target: glib::WeakRef::new(),
            tab_menu_gen: 0,
            settings_dialog: None,
            disposing: false,
            #[cfg(feature = "automation")]
            last_stage: String::new(),
            #[cfg(feature = "automation")]
            theme_refreshes: 0,
            close_requests: 0,
            close_unsaved: 0,
            force_close: HashSet::new(),
            force_close_tab_ids: HashSet::new(),
            last_file_op: None,
        }
    }

    pub fn cancel_global_timers(&mut self) {
        if let Some(id) = self.disk_poll_source.take() {
            id.remove();
        }
        if let Some(id) = self.file_change_source.take() {
            id.remove();
        }
        if let Some(id) = self.layout_save_source.take() {
            id.remove();
        }
        if let Some(id) = self.split_session_persist_source.take() {
            id.remove();
        }
        if let Some(id) = self.resize_clamp_source.take() {
            id.remove();
        }
        #[cfg(feature = "automation")]
        {
            if let Some(id) = self.automation_source.take() {
                id.remove();
            }
            if let Some(id) = self.overview_source.take() {
                id.remove();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::core::CliOptions;
    use crate::window::HortusWindow;
    use gtk4::gio;
    use gtk4::glib;
    use gtk4::prelude::*;
    use libadwaita as adw;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn f10_and_f17_tab_identity_loading_lock_and_mode_switch_session_persist() {
        crate::platform::style::run_on_gtk_test_thread(
            "f10_and_f17_tab_identity_loading_lock_and_mode_switch_session_persist",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let vault_a = tmp.path().join("vault-a");
                std::fs::create_dir_all(&vault_a).unwrap();
                std::fs::write(vault_a.join("doc.md"), "# Doc A\n\n- item\n").unwrap();

                let core = hortus_ffi::WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let services = crate::services::AppServices::init_for_test(core);

                let app = adw::Application::builder()
                    .application_id("org.hortus.test.L8TabIdentityAndLoadingLock")
                    .flags(gio::ApplicationFlags::NON_UNIQUE)
                    .build();
                let passed = Rc::new(RefCell::new(false));
                let passed_act = Rc::clone(&passed);
                let vault_act = vault_a.clone();
                let svcs_act = Arc::clone(&services);

                app.connect_activate(move |app| {
                    let opts = CliOptions {
                        vault: Some(vault_act.clone()),
                        ..Default::default()
                    };
                    let win =
                        HortusWindow::new_with_services(app, opts, Some(Arc::clone(&svcs_act)));
                    win.present();
                    let inner = Rc::clone(&win.inner);
                    let app_done = app.clone();
                    let passed_done = Rc::clone(&passed_act);
                    let svcs_done = Arc::clone(&svcs_act);
                    glib::MainContext::default().spawn_local(async move {
                let deadline = Instant::now() + Duration::from_secs(6);
                while Instant::now() < deadline {
                    if inner.state.borrow().scan_complete {
                        break;
                    }
                    glib::timeout_future(Duration::from_millis(20)).await;
                }
                assert!(inner.state.borrow().scan_complete);

                // 1. F17: 未加载完成前 edit_view 必须为 editable(false)
                inner.open_note_at("doc.md", None);
                let initial_editable = inner.state.borrow().tabs.get("doc.md").map(|t| {
                    (
                        t.edit_view.is_editable(),
                        t.edit_state.borrow().session_bound,
                    )
                });
                assert_eq!(initial_editable, Some((false, false)));

                // 等待加载完成后解锁
                let load_deadline = Instant::now() + Duration::from_secs(6);
                while Instant::now() < load_deadline {
                    if inner
                        .state
                        .borrow()
                        .tabs
                        .get("doc.md")
                        .is_some_and(|t| t.source_loaded && t.reading_loaded)
                    {
                        break;
                    }
                    glib::timeout_future(Duration::from_millis(20)).await;
                }
                let (tab_id_1, open_gen_1, sess_1, editable_1) = {
                    let st = inner.state.borrow();
                    let tab = st.tabs.get("doc.md").unwrap();
                    (
                        tab.tab_id,
                        st.vault_open_gen,
                        tab.session.clone().unwrap(),
                        tab.edit_view.is_editable(),
                    )
                };
                assert!(editable_1, "loaded writable tab must unlock edit_view");

                // 2. F17: 打开不存在的笔记加载失败后保持 editable(false)
                inner.open_note_at("missing-note.md", None);
                let miss_deadline = Instant::now() + Duration::from_secs(4);
                while Instant::now() < miss_deadline {
                    if inner
                        .state
                        .borrow()
                        .tabs
                        .get("missing-note.md")
                        .is_some_and(|t| t.source_loaded)
                    {
                        break;
                    }
                    glib::timeout_future(Duration::from_millis(20)).await;
                }
                assert!(
                    !inner
                        .state
                        .borrow()
                        .tabs
                        .get("missing-note.md")
                        .unwrap()
                        .edit_view
                        .is_editable(),
                    "failed load tab must remain non-editable"
                );
                inner.close_tab_by_path("missing-note.md");

                // 3. F10: tab_by_identity 严格校验 (tab_id, vault_open_gen, Arc::ptr_eq)
                assert!(
                    inner
                        .state
                        .borrow()
                        .tab_by_identity(tab_id_1, open_gen_1, Some(&sess_1))
                        .is_some()
                );
                assert!(
                    inner
                        .state
                        .borrow()
                        .tab_by_identity(tab_id_1, open_gen_1 + 1, Some(&sess_1))
                        .is_none()
                );
                // 关闭并重开同名页：新 tab_id 必大于旧值，旧 (tab_id_1, sess_1) 被拒绝
                inner.close_tab_by_path("doc.md");
                let close_deadline = Instant::now() + Duration::from_secs(3);
                while Instant::now() < close_deadline {
                    if !inner.state.borrow().tabs.contains_key("doc.md") {
                        break;
                    }
                    glib::timeout_future(Duration::from_millis(15)).await;
                }
                inner.open_note_at("doc.md", None);
                let reopen_deadline = Instant::now() + Duration::from_secs(6);
                while Instant::now() < reopen_deadline {
                    if inner
                        .state
                        .borrow()
                        .tabs
                        .get("doc.md")
                        .is_some_and(|t| t.source_loaded && t.reading_loaded)
                    {
                        break;
                    }
                    glib::timeout_future(Duration::from_millis(20)).await;
                }
                let tab_id_2 = inner.state.borrow().tabs.get("doc.md").unwrap().tab_id;
                assert!(tab_id_2 > tab_id_1);
                assert!(
                    inner
                        .state
                        .borrow()
                        .tab_by_identity(tab_id_1, open_gen_1, Some(&sess_1))
                        .is_none(),
                    "stale worker for closed/reopened tab must be rejected"
                );

                // 4. F17: 单纯切编辑模式立即持久化窗口会话（views["doc.md"] == "editing"）
                inner.switch_edit_mode();
                let session_json = svcs_done.core.session_json().unwrap_or_default();
                assert!(
                    session_json.contains("\"doc.md\":\"editing\""),
                    "switch_edit_mode must persist editing view in session_json: {session_json}"
                );
                // F15: 验证 WindowInner::trigger_edit_return 走原生列表续写
                {
                    let buf = inner
                        .state
                        .borrow()
                        .tabs
                        .get("doc.md")
                        .unwrap()
                        .edit_buffer
                        .clone();
                    let mut end = buf.end_iter();
                    buf.place_cursor(&end);
                    buf.insert(&mut end, "- task");
                }
                assert!(inner.trigger_edit_return("doc.md"));
                assert!(
                    inner
                        .state
                        .borrow()
                        .tabs
                        .get("doc.md")
                        .unwrap()
                        .edit_state
                        .borrow()
                        .text
                        .contains("- task\n- ")
                );

                *passed_done.borrow_mut() = true;
                inner.state.borrow_mut().close_approved = true;
                inner.window.close();
                glib::idle_add_local_once(move || app_done.quit());
            });
                });
                app.run_with_args(&Vec::<String>::new());
                assert!(
                    *passed.borrow(),
                    "F10/F17 GTK window integration test must complete"
                );
            },
        );
    }
}
