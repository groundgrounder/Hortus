// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 单文件轻量编辑模式：极简顶栏与可选单文大纲抽屉、后台非递归文件监听、
//! 失焦自动保存、「打开所在文件夹」一键升格及「打开文件…」原生文件选择器。

use crate::core::model::HeadingItem;
use crate::core::{
    CliOptions, FileKind, NotifyQueue, resolve_standalone_syntax_language, session_file_kind,
};
use crate::i18n::{Key, fmt1, localize_core_error, tr};
use crate::knowledge::clear_box;
use crate::reading::{PrepareReadingRequest, prepare_reading_note_bg};
use crate::window::HortusWindow;
use crate::window::commands::WindowCommand;
use crate::window::menu::build_standalone_primary_menu;
use crate::window::shell::WindowInner;
use crate::window::vault_lifecycle::CloseGateAction;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DocumentIssue, SaveChoice, StandaloneFileWatchHandle};
use hortus_vault::note::StandaloneTarget;
use libadwaita as adw;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const STANDALONE_DEFAULT_WIDTH: i32 = 920;
pub const STANDALONE_DEFAULT_HEIGHT: i32 = 760;

pub(crate) const SUPPORTED_FILE_SUFFIXES: [&str; 13] = [
    "md", "markdown", "mkd", "mdown", "mkdn", "mmd", "txt", "yaml", "yml", "toml", "json", "csv",
    "tsv",
];

pub(crate) const STANDALONE_DISABLED_ACTIONS: [&str; 20] = [
    "open-vault",
    "new-window",
    "quick-open",
    "focus-search",
    "new-note",
    "new-folder",
    "rename-active",
    "toggle-left-sidebar",
    "toggle-tab-overview",
    "close-tab-overview",
    "close-all-tabs",
    "tab-menu-close",
    "tab-menu-close-others",
    "dock-new-shell",
    "dock-add-tool",
    "dock-move-tab",
    "dock-close-tab",
    "open-agent-panel",
    "send-path-to-terminal",
    "send-selection-to-terminal",
];

static LIVE_STANDALONE_WATCH_THREADS: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
type StandaloneAfterInitialHook = Box<dyn FnOnce(&Path) + Send>;

#[cfg(test)]
static TEST_STANDALONE_AFTER_INITIAL_HOOK: std::sync::Mutex<Option<StandaloneAfterInitialHook>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
pub(crate) fn set_test_standalone_after_initial_hook(hook: Option<StandaloneAfterInitialHook>) {
    *TEST_STANDALONE_AFTER_INITIAL_HOOK
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = hook;
}

struct WatchThreadGuard;

impl Drop for WatchThreadGuard {
    fn drop(&mut self) {
        LIVE_STANDALONE_WATCH_THREADS.fetch_sub(1, Ordering::Release);
    }
}

/// 单文件非递归外部监听桥：后台阻塞等待 `StandaloneFileWatchHandle` 通知，销毁时立即关闭并回收线程。
pub struct StandaloneWatchBridge {
    handle: Arc<StandaloneFileWatchHandle>,
    queue: Arc<NotifyQueue<()>>,
    waiter: Option<std::thread::JoinHandle<()>>,
}

impl StandaloneWatchBridge {
    pub fn from_handle(handle: Arc<StandaloneFileWatchHandle>) -> (Self, Arc<NotifyQueue<()>>) {
        let queue = NotifyQueue::new();
        let handle_bg = Arc::clone(&handle);
        let queue_bg = Arc::clone(&queue);
        LIVE_STANDALONE_WATCH_THREADS.fetch_add(1, Ordering::Release);
        let waiter = std::thread::Builder::new()
            .name("hortus-standalone-wait".to_string())
            .spawn(move || {
                let _guard = WatchThreadGuard;
                while handle_bg.wait_for_change() {
                    queue_bg.push(());
                }
                queue_bg.close();
            })
            .ok();
        if waiter.is_none() {
            LIVE_STANDALONE_WATCH_THREADS.fetch_sub(1, Ordering::Release);
            queue.close();
        }
        (
            Self {
                handle,
                queue: Arc::clone(&queue),
                waiter,
            },
            queue,
        )
    }

    pub fn is_active(&self) -> bool {
        self.waiter.is_some()
    }

    pub fn close(&mut self) {
        self.queue.close();
        self.handle.close();
        if let Some(join) = self.waiter.take() {
            let _ = join.join();
        }
    }
}

impl Drop for StandaloneWatchBridge {
    fn drop(&mut self) {
        self.close();
    }
}

pub struct StandaloneContext {
    pub display_path: PathBuf,
    pub canonical_path: PathBuf,
    pub parent_dir: PathBuf,
    pub file_kind: FileKind,
    pub syntax_language: Option<&'static str>,
    pub watch: Option<StandaloneWatchBridge>,
    pending_nav: Option<super::state::NoteNavTarget>,
}

impl StandaloneContext {
    pub fn from_target(target: StandaloneTarget) -> Self {
        let disp = target.display_path.to_string_lossy();
        let canon = target.canonical_path.to_string_lossy();
        let syntax_language = resolve_standalone_syntax_language(&disp, Some(&canon));
        Self {
            display_path: target.display_path,
            canonical_path: target.canonical_path,
            parent_dir: target.parent_dir,
            file_kind: target.kind,
            syntax_language,
            watch: None,
            pending_nav: None,
        }
    }

    pub fn display_path_str(&self) -> String {
        self.display_path.to_string_lossy().into_owned()
    }

    pub fn canonical_path_str(&self) -> String {
        self.canonical_path.to_string_lossy().into_owned()
    }

    pub fn parent_dir_str(&self) -> String {
        self.parent_dir.to_string_lossy().into_owned()
    }

    pub fn display_filename(&self) -> String {
        self.display_path
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| self.display_path_str())
    }

    pub fn friendly_parent_dir(&self) -> String {
        let dir = self
            .display_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(self.parent_dir.as_path());
        format_friendly_parent_dir(dir)
    }
}

pub struct StandaloneChrome {
    pub outline_toggle: Option<gtk4::ToggleButton>,
    pub header_sep: Option<gtk4::Separator>,
    pub outline_pane: Option<gtk4::Box>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub open_folder_btn: Option<gtk4::Button>,
}

impl StandaloneChrome {
    pub fn none() -> Self {
        Self {
            outline_toggle: None,
            header_sep: None,
            outline_pane: None,
            open_folder_btn: None,
        }
    }
}

/// 将用户主目录前缀缩写为 `~`，供轻量窗口标题栏副标题显示清晰易读的父目录路径。
pub fn format_friendly_parent_dir(parent: &Path) -> String {
    if let Some(home_os) = std::env::var_os("HOME") {
        let home = PathBuf::from(home_os);
        if parent == home {
            return "~".to_string();
        }
        if let Ok(rest) = parent.strip_prefix(&home) {
            return format!("~/{}", rest.display());
        }
    }
    parent.display().to_string()
}

/// 组装轻量编辑模式的极简顶栏与纯净单文大纲抽屉（不含左侧文件树、标签栏、底栏与多工具 Dock）。
#[allow(clippy::too_many_arguments)]
pub fn build_standalone_chrome(
    chrome: &crate::window::topbar_chrome::TopbarChrome,
    window_title: &adw::WindowTitle,
    source_mode_toggle: &gtk4::ToggleButton,
    mode_toggle_btn: &gtk4::Button,
    menu_button: &gtk4::MenuButton,
    right_split: &adw::OverlaySplitView,
    outline_scroll: &gtk4::ScrolledWindow,
    ctx: &StandaloneContext,
) -> StandaloneChrome {
    let title = ctx.display_filename();
    let subtitle = ctx.friendly_parent_dir();
    window_title.set_title(&title);
    window_title.set_subtitle(&subtitle);

    let open_folder_btn = gtk4::Button::builder()
        .icon_name("folder-open-symbolic")
        .tooltip_text(tr(Key::TooltipOpenContainingFolder))
        .action_name("win.open-containing-folder")
        .build();
    open_folder_btn.add_css_class("flat");
    chrome.left_chrome_slot.append(&open_folder_btn);

    let outline_toggle = gtk4::ToggleButton::builder()
        .icon_name("view-list-symbolic")
        .tooltip_text(tr(Key::TooltipToggleOutline))
        .active(false)
        .build();
    outline_toggle.add_css_class("flat");
    right_split
        .bind_property("show-sidebar", &outline_toggle, "active")
        .bidirectional()
        .sync_create()
        .build();

    let header_sep = gtk4::Separator::new(gtk4::Orientation::Vertical);
    header_sep.add_css_class("hortus-header-sep");
    header_sep.set_valign(gtk4::Align::Center);

    menu_button.set_menu_model(Some(&build_standalone_primary_menu()));

    window_title.set_hexpand(true);
    chrome.center.row.append(window_title);
    chrome.center.row.append(source_mode_toggle);
    chrome.center.row.append(mode_toggle_btn);
    chrome.center.row.append(&header_sep);
    chrome.right_chrome_slot.prepend(menu_button);
    chrome.right_chrome_slot.prepend(&outline_toggle);
    chrome.place_slots(&chrome.center.row, &chrome.center.row);

    let outline_pane = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    outline_pane.add_css_class("hortus-sidebar");
    outline_pane.set_hexpand(true);
    outline_pane.set_vexpand(true);
    outline_pane.append(outline_scroll);

    StandaloneChrome {
        outline_toggle: Some(outline_toggle),
        header_sep: Some(header_sep),
        outline_pane: Some(outline_pane),
        open_folder_btn: Some(open_folder_btn),
    }
}

impl WindowInner {
    pub fn is_standalone(&self) -> bool {
        self.folder.is_none()
    }

    pub fn disable_folder_only_actions_for_standalone(&self) {
        if !self.is_standalone() {
            return;
        }
        for name in STANDALONE_DISABLED_ACTIONS {
            if let Some(action) = self
                .window
                .lookup_action(name)
                .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
            {
                action.set_enabled(false);
            }
        }
        if let Some(action) = self
            .window
            .lookup_action("close-tab")
            .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
        {
            action.set_enabled(true);
        }
    }

    pub fn sync_standalone_chrome_ui(&self) {
        let info = {
            let st = self.state.borrow();
            let Some(ref ctx) = st.standalone else {
                return;
            };
            let is_md = st
                .tabs
                .get(&ctx.display_path_str())
                .map(|tab| tab.is_markdown())
                .unwrap_or(ctx.file_kind == FileKind::Markdown);
            (is_md, ctx.friendly_parent_dir())
        };
        let (is_md, subtitle) = info;
        self.window_title.set_subtitle(&subtitle);
        if let Some(ref btn) = self.standalone_chrome.outline_toggle {
            btn.set_visible(is_md);
        }
        if let Some(ref sep) = self.standalone_chrome.header_sep {
            sep.set_visible(is_md);
        }
        if let Some(action) = self
            .window
            .lookup_action("toggle-right-sidebar")
            .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
        {
            action.set_enabled(is_md);
        }
        if !is_md {
            if self.right_split.shows_sidebar() {
                self.right_split.set_show_sidebar(false);
            }
            self.right_split.set_enable_show_gesture(false);
            self.right_split.set_enable_hide_gesture(false);
        } else {
            self.right_split.set_enable_show_gesture(true);
            self.right_split.set_enable_hide_gesture(true);
        }
    }

    pub fn install_standalone_focus_out_autosave(self: &Rc<Self>) {
        if !self.is_standalone() {
            return;
        }
        let weak = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |win_widget| {
            if win_widget.is_active() {
                return;
            }
            let Some(win) = weak.upgrade() else { return };
            win.autosave_standalone_if_dirty();
        });
    }

    pub fn autosave_standalone_if_dirty(self: &Rc<Self>) {
        if !self.is_standalone() {
            return;
        }
        let Some(path) = self.active_tab_path() else {
            return;
        };
        let inline_blocks = {
            let st = self.state.borrow();
            if st.disposing || st.window_close_inflight {
                return;
            }
            st.tabs
                .get(&path)
                .filter(|t| t.editing && t.live_preview_blocks.is_inline_editing())
                .map(|t| t.live_preview_blocks.clone())
        };
        if let Some(blk) = inline_blocks {
            blk.flush_active_inline_editors();
        }
        let should_save = {
            let st = self.state.borrow();
            st.tabs.get(&path).is_some_and(|tab| {
                let edit = tab.edit_state.borrow();
                tab.session.is_some()
                    && edit.dirty
                    && !edit.save_inflight
                    && !edit.is_edit_locked()
                    && !matches!(
                        edit.issue,
                        Some(
                            DocumentIssue::Conflict
                                | DocumentIssue::Missing
                                | DocumentIssue::Recovery
                                | DocumentIssue::SaveFailed
                        )
                    )
            })
        };
        if should_save {
            self.request_save(&path, SaveChoice::Normal, false);
        }
    }

    /// 轻量窗口服务就绪后打开目标文件、直接进入编辑态并启动非递归外部监听。
    pub fn open_initial_standalone_file(self: &Rc<Self>) {
        let info = {
            let st = self.state.borrow();
            let services = st.services.clone();
            let ctx = st.standalone.as_ref().map(|c| {
                (
                    c.display_path_str(),
                    c.parent_dir_str(),
                    c.file_kind,
                    c.syntax_language,
                )
            });
            services.zip(ctx)
        };
        let Some((services, (display_path, parent_dir, file_kind, syntax_language))) = info else {
            return;
        };
        if self.state.borrow().tabs.contains_key(&display_path) {
            return;
        }

        let pending_nav = self
            .state
            .borrow_mut()
            .standalone
            .as_mut()
            .and_then(|ctx| ctx.pending_nav.take());
        let (tab_id, vault_open_gen, content_width) = self.create_note_tab_shell(
            &display_path,
            &parent_dir,
            file_kind,
            syntax_language,
            None,
            pending_nav,
            &services,
        );
        self.sync_standalone_chrome_ui();

        let font_size = services.config.snapshot().font_size;
        let dark = adw::StyleManager::default().is_dark();
        let main_thread = std::thread::current().id();
        let weak = Rc::downgrade(self);
        let core_bg = Arc::clone(&services.core);
        let diag_bg = Arc::clone(&services.diagram_engine);
        let math_bg = Arc::clone(&services.math_service);
        let display_bg = display_path.clone();
        let parent_fallback = parent_dir.clone();

        glib::MainContext::default().spawn_local(async move {
            let open_path = display_bg.clone();
            let load_result = gio::spawn_blocking(move || {
                // F-12：先建立单文件非递归监听，再执行 session.initial()，彻底消除首读与建监听间的更新空窗。
                let watch_handle = core_bg.watch_standalone_file(open_path.clone()).ok();
                let session = core_bg
                    .open_standalone_document(open_path.clone())
                    .map_err(|e| e.to_string())?;
                let effective_parent = {
                    let p = session.parent_dir();
                    if p.is_empty() { parent_fallback } else { p }
                };
                // F-12：在 session.initial() 之前采集初始磁盘戳，确保首读期间或首读后到挂监听前的外部改动均能对账捕获。
                let initial_stamp =
                    crate::editor::save_sync::read_disk_stamp(&effective_parent, &open_path);
                let initial = session.initial().map_err(|e| e.to_string())?;
                #[cfg(test)]
                if let Some(hook) = TEST_STANDALONE_AFTER_INITIAL_HOOK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                {
                    hook(Path::new(&open_path));
                }
                let text = initial.text.unwrap_or_default();
                let initial_meta = (
                    initial.issue,
                    initial.message,
                    initial.read_only_reason,
                    initial.dirty,
                );
                let outline = session.outline().map_err(|e| e.to_string())?;
                let headings: Vec<HeadingItem> = outline
                    .headings
                    .into_iter()
                    .map(HeadingItem::from)
                    .collect();
                let styles = session
                    .source_styles(u64::MAX, true)
                    .map_err(|e| e.to_string())?;
                let prepared = prepare_reading_note_bg(&PrepareReadingRequest {
                    note_path: open_path.clone(),
                    vault_root: effective_parent.clone(),
                    session: Arc::clone(&session),
                    core: Arc::clone(&core_bg),
                    handle: None,
                    diagram_engine: diag_bg,
                    math_service: math_bg,
                    content_width,
                    font_size,
                    dark,
                    main_thread,
                })?;
                Ok::<_, String>((
                    session,
                    effective_parent,
                    text,
                    initial_meta,
                    headings,
                    styles.packed_runs,
                    prepared,
                    watch_handle,
                    initial_stamp,
                ))
            })
            .await
            .unwrap_or_else(|_| Err(tr(Key::ErrThread).into()));

            let Some(win) = weak.upgrade() else { return };
            let still_matches = win
                .state
                .borrow()
                .tab_by_identity(tab_id, vault_open_gen, None)
                .is_some_and(|tab| tab.session.is_none());
            if !still_matches {
                return;
            }
            match load_result {
                Ok((
                    session,
                    effective_parent,
                    text,
                    initial_meta,
                    headings,
                    packed_runs,
                    prepared,
                    watch_handle,
                    initial_stamp,
                )) => {
                    let actual_kind = session_file_kind(&session);
                    let canonical = session.canonical_path();
                    let actual_lang = crate::core::effective_syntax_language(
                        &display_bg,
                        true,
                        (!canonical.is_empty()).then_some(canonical.as_str()),
                        actual_kind,
                    );
                    let reconcile_parent = effective_parent.clone();
                    {
                        let mut st = win.state.borrow_mut();
                        if let Some(ref mut ctx) = st.standalone {
                            if !canonical.is_empty() {
                                ctx.canonical_path = PathBuf::from(&canonical);
                            }
                            ctx.parent_dir = PathBuf::from(&effective_parent);
                            ctx.file_kind = actual_kind;
                            ctx.syntax_language = actual_lang;
                        }
                        if let Some(tab) = st.tab_by_identity_mut(tab_id, vault_open_gen, None) {
                            tab.vault_root = effective_parent;
                            tab.file_kind = actual_kind;
                            tab.syntax_language = actual_lang;
                            let mut edit = tab.edit_state.borrow_mut();
                            edit.file_kind = actual_kind;
                            edit.syntax_language = actual_lang;
                            crate::platform::plain_text::sync_edit_view_for_kind(
                                actual_kind,
                                &tab.edit_view,
                                font_size,
                            );
                            tab.reading_viewport.set_max_content_width(
                                (actual_kind != FileKind::Mermaid)
                                    .then_some(crate::platform::READING_COLUMN_MAX_WIDTH),
                            );
                        }
                    }
                    win.install_loaded_tab(
                        tab_id,
                        vault_open_gen,
                        &display_bg,
                        session,
                        text,
                        initial_meta,
                        headings,
                        &packed_runs,
                        prepared,
                        content_width,
                    );
                    if let Some(stamp) = initial_stamp
                        && let Some(tab) = win.state.borrow().tabs.get(&display_bg)
                    {
                        tab.edit_state.borrow_mut().disk_stamp = Some(stamp);
                    }
                    let watch_attached = match watch_handle {
                        Some(handle) => win.attach_standalone_watch(handle),
                        None => false,
                    };
                    if !watch_attached {
                        win.start_standalone_disk_poll_timer();
                    }
                    // 挂监听/降级轮询完成后仅在磁盘戳已变化时立即对账，捕获加载空窗内的外部替换（F-12）且不误增 refreshes。
                    let now_stamp =
                        crate::editor::save_sync::read_disk_stamp(&reconcile_parent, &display_bg);
                    if now_stamp != initial_stamp {
                        let _ = win.maybe_refresh_tab_with_stamp(&display_bg, now_stamp, false);
                    }
                    win.sync_standalone_chrome_ui();
                    win.sync_active_tab_ui();
                    #[cfg(feature = "automation")]
                    crate::automation::maybe_schedule_automation(&win);
                }
                Err(err) => {
                    let widgets = {
                        let mut st = win.state.borrow_mut();
                        st.tab_by_identity_mut(tab_id, vault_open_gen, None)
                            .map(|tab| {
                                tab.source_loaded = true;
                                tab.reading_loaded = true;
                                tab.edit_state.borrow_mut().session_bound = false;
                                (
                                    tab.edit_view.clone(),
                                    tab.edit_buffer.clone(),
                                    tab.reading_slot.clone(),
                                )
                            })
                    };
                    let localized_err = localize_core_error(&err);
                    if let Some((edit_view, edit_buffer, reading_slot)) = widgets {
                        edit_view.set_editable(false);
                        let msg = fmt1(Key::ReadNoteFailed, &localized_err);
                        edit_buffer.set_text(&msg);
                        clear_box(&reading_slot);
                        let err_lbl = gtk4::Label::new(Some(&msg));
                        err_lbl.set_margin_top(24);
                        reading_slot.append(&err_lbl);
                    }
                    win.show_toast(&fmt1(Key::OpenNoteFailed, &localized_err));
                    #[cfg(feature = "automation")]
                    crate::automation::maybe_schedule_automation(&win);
                }
            }
        });
    }

    pub fn attach_standalone_watch(
        self: &Rc<Self>,
        handle: Arc<StandaloneFileWatchHandle>,
    ) -> bool {
        let (bridge, queue) = StandaloneWatchBridge::from_handle(handle);
        if !bridge.is_active() {
            let mut dead = bridge;
            dead.close();
            return false;
        }
        let old = {
            let mut st = self.state.borrow_mut();
            if st.disposing {
                Some(bridge)
            } else if let Some(ref mut ctx) = st.standalone {
                ctx.watch.replace(bridge)
            } else {
                Some(bridge)
            }
        };
        if let Some(mut old_bridge) = old {
            old_bridge.close();
        }
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            while queue.next().await.is_some() {
                let Some(win) = weak.upgrade() else {
                    break;
                };
                if win.state.borrow().disposing {
                    break;
                }
                win.send_command(WindowCommand::StandaloneFileChanged);
            }
        });
        true
    }

    /// 单文件监听或等待线程创建失败时的安全降级：仅轮询当前单文件元数据，绝不扫描父目录树（F-12）。
    pub fn start_standalone_disk_poll_timer(self: &Rc<Self>) {
        if !self.is_standalone() || self.state.borrow().disk_poll_source.is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let source_id = glib::timeout_add_seconds_local(2, move || {
            let Some(win) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let (path, root, open_gen, disposing, inflight) = {
                let st = win.state.borrow();
                let Some(ref ctx) = st.standalone else {
                    return glib::ControlFlow::Break;
                };
                (
                    ctx.display_path_str(),
                    ctx.parent_dir_str(),
                    st.vault_open_gen,
                    st.disposing,
                    st.disk_poll_inflight,
                )
            };
            if disposing {
                return glib::ControlFlow::Break;
            }
            if inflight || path.is_empty() {
                return glib::ControlFlow::Continue;
            }
            win.state.borrow_mut().disk_poll_inflight = true;
            let weak_done = Rc::downgrade(&win);
            glib::MainContext::default().spawn_local(async move {
                let path_bg = path.clone();
                let stamp = gio::spawn_blocking(move || {
                    crate::editor::save_sync::read_disk_stamp(&root, &path_bg)
                })
                .await
                .ok()
                .flatten();
                let Some(win) = weak_done.upgrade() else {
                    return;
                };
                win.state.borrow_mut().disk_poll_inflight = false;
                if win.state.borrow().disposing || win.state.borrow().vault_open_gen != open_gen {
                    return;
                }
                let (known, issue, loaded) = {
                    let st = win.state.borrow();
                    let Some(tab) = st.tabs.get(&path) else {
                        return;
                    };
                    let edit = tab.edit_state.borrow();
                    (
                        edit.disk_stamp,
                        edit.issue,
                        tab.source_loaded && tab.session.is_some(),
                    )
                };
                if !loaded {
                    return;
                }
                if crate::editor::save_sync::poll_detected_disk_change(known, stamp, issue) {
                    let _ = win.maybe_refresh_tab_with_stamp(&path, stamp, true);
                } else if known.is_none()
                    && stamp.is_some()
                    && let Some(tab) = win.state.borrow().tabs.get(&path)
                {
                    let mut edit = tab.edit_state.borrow_mut();
                    if edit.disk_stamp.is_none() {
                        edit.disk_stamp = stamp;
                    }
                }
            });
            glib::ControlFlow::Continue
        });
        self.state.borrow_mut().disk_poll_source = Some(source_id);
    }

    pub fn handle_standalone_file_changed(self: &Rc<Self>) {
        let path = {
            let st = self.state.borrow();
            let Some(ref ctx) = st.standalone else {
                return;
            };
            ctx.display_path_str()
        };
        let _ = self.maybe_refresh_tab(&path);
    }

    fn resolve_containing_folder_target(&self) -> Option<(PathBuf, Option<String>)> {
        let (display_path, parent_dir) = self
            .state
            .borrow()
            .standalone
            .as_ref()
            .map(|c| (c.display_path.clone(), c.parent_dir.clone()))?;
        let target_dir = if parent_dir.is_dir() {
            parent_dir
        } else if let Some(p) = display_path.parent().filter(|p| p.is_dir()) {
            p.to_path_buf()
        } else {
            self.show_toast(&fmt1(Key::OpenFolderFailed, parent_dir.display()));
            return None;
        };
        let dir = std::fs::canonicalize(&target_dir).unwrap_or(target_dir);
        let rel = hortus_vault::resolve_vault_relative_path(&dir, &display_path);
        Some((dir, rel))
    }

    pub fn request_open_containing_folder(self: &Rc<Self>) {
        self.request_open_containing_folder_inner(true);
    }

    pub(crate) fn request_open_containing_folder_inner(self: &Rc<Self>, allow_retry: bool) {
        if !self.is_standalone() || self.state.borrow().window_close_inflight {
            return;
        }
        let Some((dir, visible_rel)) = self.resolve_containing_folder_target() else {
            return;
        };
        if visible_rel.is_none() {
            self.autosave_standalone_if_dirty();
            let _ = self.open_containing_folder_target(dir, None);
            return;
        }
        self.flush_all_inline_editors(true);
        let (open_gen, all_tabs) = self.collect_close_tab_snapshots_for(|_| true);
        let (unsaved_jobs, immediate_failed) = self.build_unsaved_close_jobs(&all_tabs);
        if unsaved_jobs.is_empty() && immediate_failed.is_empty() {
            let _ = self.open_containing_folder_target(dir, visible_rel);
            return;
        }
        self.run_close_gate_async(
            open_gen,
            all_tabs,
            unsaved_jobs,
            immediate_failed,
            allow_retry,
            CloseGateAction::OpenContainingFolder,
        );
    }

    fn open_containing_folder_target(
        self: &Rc<Self>,
        canonical_dir: PathBuf,
        visible_rel: Option<String>,
    ) -> bool {
        let Some(services) = self.state.borrow().services.clone() else {
            return false;
        };
        let Some(app) = self
            .window
            .application()
            .and_then(|a| a.downcast::<adw::Application>().ok())
        else {
            self.show_toast(tr(Key::ToastCannotOpenNewWindow));
            return false;
        };
        if !services
            .windows
            .activate_folder_window(&canonical_dir, visible_rel.as_deref())
        {
            let opts = CliOptions {
                vault: Some(canonical_dir),
                open_notes: visible_rel.iter().cloned().collect(),
                ..Default::default()
            };
            let win = HortusWindow::new_with_services(&app, opts, Some(services));
            #[cfg(any(test, feature = "automation"))]
            if self.is_automation_mode() {
                win.inner.state.borrow_mut().automation_mode = true;
            }
            win.present();
        }
        if visible_rel.is_some() {
            self.state.borrow_mut().close_approved = true;
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                if let Some(win) = weak.upgrade()
                    && !win.state.borrow().disposing
                {
                    win.window.close();
                }
            });
            true
        } else {
            self.show_toast(tr(Key::ToastOpenedFolderFileNotInTree));
            false
        }
    }

    pub(crate) fn finish_open_containing_folder(self: &Rc<Self>) -> bool {
        let closed = self
            .resolve_containing_folder_target()
            .is_some_and(|(dir, rel)| self.open_containing_folder_target(dir, rel));
        if !closed {
            self.restore_tabs_after_non_closing_gate();
        }
        closed
    }

    /// 「打开文件…」菜单入口：支持 13 种扩展名过滤，选定文件后走统一路由器。
    pub fn prompt_open_file(self: &Rc<Self>) {
        let filter = gtk4::FileFilter::new();
        filter.set_name(Some(tr(Key::SupportedFilesFilter)));
        for suffix in SUPPORTED_FILE_SUFFIXES {
            filter.add_suffix(suffix);
        }
        let filters = gio::ListStore::new::<gtk4::FileFilter>();
        filters.append(&filter);
        let dialog = gtk4::FileDialog::builder()
            .title(tr(Key::SelectFileTitle))
            .filters(&filters)
            .default_filter(&filter)
            .modal(true)
            .build();
        let weak = Rc::downgrade(self);
        dialog.open(Some(&self.window), gio::Cancellable::NONE, move |res| {
            let (Ok(file), Some(win)) = (res, weak.upgrade()) else {
                return;
            };
            let Some(path) = file.path() else { return };
            let Some(app) = win
                .window
                .application()
                .and_then(|a| a.downcast::<adw::Application>().ok())
            else {
                return;
            };
            let services = win.state.borrow().services.clone();
            let report = crate::window::open_router::route_open_targets(
                &app,
                &[path],
                services,
                &CliOptions::default(),
            );
            crate::window::open_router::present_routing_errors(&app, &report, false);
        });
    }
}

#[cfg(test)]
pub fn live_standalone_watch_threads() -> usize {
    LIVE_STANDALONE_WATCH_THREADS.load(Ordering::Acquire)
}

thread_local! {
    static LINKED_STANDALONE_WINDOWS: std::cell::RefCell<Vec<std::rc::Weak<WindowInner>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

impl WindowInner {
    pub(super) fn register_linked_standalone(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        LINKED_STANDALONE_WINDOWS.with(|windows| windows.borrow_mut().push(weak.clone()));
        self.window.connect_destroy(move |_| {
            LINKED_STANDALONE_WINDOWS.with(|windows| {
                windows.borrow_mut().retain(|item| !item.ptr_eq(&weak));
            });
        });
    }

    pub(super) fn set_standalone_navigation(
        self: &Rc<Self>,
        target: Option<super::state::NoteNavTarget>,
    ) {
        let Some(target) = target else { return };
        let pending = {
            let mut state = self.state.borrow_mut();
            let Some(context) = state.standalone.as_ref() else {
                return;
            };
            let path = context.display_path_str();
            if let Some(tab) = state.tabs.get_mut(&path) {
                tab.pending_nav = Some(target);
                if tab.source_loaded {
                    tab.pending_nav.take().map(|target| (path, target))
                } else {
                    None
                }
            } else {
                state.standalone.as_mut().unwrap().pending_nav = Some(target);
                None
            }
        };
        if let Some((path, target)) = pending {
            self.navigate_note(&path, target);
        }
    }

    pub(super) fn open_linked_standalone(
        self: &Rc<Self>,
        path: &Path,
        navigation: Option<super::state::NoteNavTarget>,
        services: Arc<crate::services::AppServices>,
    ) {
        let target = match hortus_vault::note::resolve_standalone_path(path) {
            Ok(target) => target,
            Err(error) => {
                self.show_toast(&super::open_router::localize_standalone_error(
                    &error.to_string(),
                    path,
                ));
                return;
            }
        };
        let Some(app) = self.window.application().and_downcast::<adw::Application>() else {
            return;
        };
        let existing = LINKED_STANDALONE_WINDOWS.with(|windows| {
            windows
                .borrow()
                .iter()
                .filter_map(std::rc::Weak::upgrade)
                .find(|win| {
                    let st = win.state.borrow();
                    !st.disposing
                        && win.window.application().as_ref() == Some(app.upcast_ref())
                        && st.standalone.as_ref().is_some_and(|ctx| {
                            ctx.canonical_path == target.canonical_path
                                || ctx.display_path == target.display_path
                        })
                })
        });
        if let Some(win) = existing {
            win.window.present();
            win.set_standalone_navigation(navigation);
        } else {
            let win =
                HortusWindow::new_standalone(&app, target, CliOptions::default(), Some(services));
            win.inner.set_standalone_navigation(navigation);
            win.present();
        }
    }
}
