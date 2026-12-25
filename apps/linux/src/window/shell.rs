// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 主窗口外壳、关闭解环（C-01/C-02/C-03）、库切换与关闭保护。

use super::center_split::{CenterPane, CenterSplitHost};
use super::tab_overview_overlay::TabOverviewOverlay;
use crate::agent::{AgentPanel, ChangesPanel};
use crate::core::{CliOptions, CommandQueue, PanelRegion, StaticToolKind};
use crate::dock::ToolDock;
use crate::files::VaultTree;
use crate::knowledge::{BacklinksPanel, QuickOpen, SearchPanel, TagsPanel};
use crate::reading::FocusController;
use crate::render::math::MathRenderService;
use crate::services::AppServices;
use crate::services::ui_prefs::load_saved_color_scheme;
use crate::terminal::TerminalHost;
use crate::window::actions::{apply_color_scheme, build_primary_menu};
use crate::window::commands::WindowCommand;

use crate::window::sidebar_resize::{
    DEFAULT_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH, wrap_sidebar_with_resize_handle,
};
use crate::window::standalone::{
    STANDALONE_DEFAULT_HEIGHT, STANDALONE_DEFAULT_WIDTH, StandaloneChrome, StandaloneContext,
    build_standalone_chrome,
};
use crate::window::state::WindowState;
use crate::window::topbar_chrome::TopbarChrome;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_WINDOW_ID: AtomicU64 = AtomicU64::new(1);

pub fn bump_next_window_id_with(counter: &AtomicU64, window_id: &str) {
    if let Some(num) = window_id
        .strip_prefix("win-")
        .and_then(|s| s.parse::<u64>().ok())
    {
        counter.fetch_max(num.saturating_add(1), Ordering::Relaxed);
    }
}

pub fn bump_next_window_id(window_id: &str) {
    bump_next_window_id_with(&NEXT_WINDOW_ID, window_id);
}

pub struct FolderPanels {
    pub vault_tree: VaultTree,
    pub folder_name_label: gtk4::Label,
    pub tool_dock: ToolDock,
    pub terminal_host: TerminalHost,
    pub changes_panel: ChangesPanel,
    pub agent_panel: AgentPanel,
    pub search_panel: SearchPanel,
    pub tags_panel: TagsPanel,
    pub backlinks_panel: BacklinksPanel,
    pub quick_open: QuickOpen,
}

impl FolderPanels {
    fn new(outline_scroll: &gtk4::ScrolledWindow) -> Self {
        // 静态工具视图：文件 / 搜索 / 标签 / 大纲 / 反链 / 改动
        let vault_tree = VaultTree::new();
        let search_panel = SearchPanel::new();
        let tags_panel = TagsPanel::new();

        let files_page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let files_header = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        files_header.add_css_class("hortus-files-actions");
        let folder_name_label = gtk4::Label::builder()
            .hexpand(true)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .width_chars(4)
            .visible(false)
            .build();
        folder_name_label.add_css_class("heading");
        files_header.append(&folder_name_label);
        let new_note_btn = gtk4::Button::builder()
            .icon_name("document-new-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::TooltipNewNote))
            .action_name("win.new-note")
            .build();
        new_note_btn.add_css_class("flat");
        let new_folder_btn = gtk4::Button::builder()
            .icon_name("folder-new-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::TooltipNewFolder))
            .action_name("win.new-folder")
            .build();
        new_folder_btn.add_css_class("flat");
        files_header.append(&new_note_btn);
        files_header.append(&new_folder_btn);
        files_page.append(&files_header);
        files_page.append(vault_tree.widget());

        let backlinks_panel = BacklinksPanel::new();
        let changes_panel = ChangesPanel::new();
        let agent_panel = AgentPanel::new();
        let terminal_host = TerminalHost::new();

        let static_widgets = HashMap::from([
            (StaticToolKind::Files, files_page.upcast::<gtk4::Widget>()),
            (StaticToolKind::Search, search_panel.root().clone().upcast()),
            (StaticToolKind::Tags, tags_panel.root().clone().upcast()),
            (StaticToolKind::Outline, outline_scroll.clone().upcast()),
            (
                StaticToolKind::Backlinks,
                backlinks_panel.root().clone().upcast(),
            ),
            (
                StaticToolKind::Changes,
                changes_panel.root().clone().upcast(),
            ),
            (StaticToolKind::Agent, agent_panel.root().clone().upcast()),
        ]);

        let tool_dock = ToolDock::new(static_widgets);
        tool_dock.apply_default_layout();

        Self {
            vault_tree,
            folder_name_label,
            tool_dock,
            terminal_host,
            changes_panel,
            agent_panel,
            search_panel,
            tags_panel,
            backlinks_panel,
            quick_open: QuickOpen::new(),
        }
    }
}

pub struct WindowInner {
    pub window: adw::ApplicationWindow,
    pub toast_overlay: adw::ToastOverlay,
    pub focus: FocusController,
    pub(crate) tab_overview: TabOverviewOverlay,
    pub(crate) center_splits: CenterSplitHost,
    pub chrome: TopbarChrome,
    pub window_title: adw::WindowTitle,
    pub left_split: adw::OverlaySplitView,
    pub(super) sidebar_breakpoint: adw::Breakpoint,
    pub right_split: adw::OverlaySplitView,
    pub left_resize_handle: gtk4::Box,
    pub right_resize_handle: gtk4::Box,
    pub center_stack: gtk4::Stack,
    pub empty_status: adw::StatusPage,
    pub standalone_chrome: StandaloneChrome,
    pub folder: Option<FolderPanels>,
    pub outline_box: gtk4::Box,
    pub source_mode_toggle: gtk4::ToggleButton,
    pub mode_toggle_btn: gtk4::Button,
    pub primary_menu_button: gtk4::MenuButton,
    pub state: Rc<RefCell<WindowState>>,
    pub(super) split_session_persist_source: RefCell<Option<glib::SourceId>>,
    pub(super) last_applied_config: RefCell<Option<crate::services::ConfigSnapshot>>,
    pub(super) tab_style_sync: RefCell<HashMap<u64, (Option<u64>, bool)>>,
    pub outline_sync_pending: std::cell::Cell<bool>,
    pub commands: CommandQueue<WindowCommand>,
    pub options: CliOptions,
    #[cfg(test)]
    pub(super) source_launch_stub: super::source_nav::SourceLaunchStub,
}

#[derive(Clone)]
pub struct HortusWindow {
    pub(crate) inner: Rc<WindowInner>,
}

impl HortusWindow {
    pub fn new(app: &adw::Application, options: CliOptions) -> Self {
        Self::new_with_services(app, options, None)
    }

    pub fn new_with_services(
        app: &adw::Application,
        options: CliOptions,
        preloaded_services: Option<Arc<AppServices>>,
    ) -> Self {
        Self::new_inner(app, options, preloaded_services, None)
    }

    pub fn new_standalone(
        app: &adw::Application,
        target: hortus_vault::note::StandaloneTarget,
        options: CliOptions,
        preloaded_services: Option<Arc<AppServices>>,
    ) -> Self {
        Self::new_inner(
            app,
            options,
            preloaded_services,
            Some(StandaloneContext::from_target(target)),
        )
    }

    fn new_inner(
        app: &adw::Application,
        options: CliOptions,
        preloaded_services: Option<Arc<AppServices>>,
        standalone_ctx: Option<StandaloneContext>,
    ) -> Self {
        let is_standalone = standalone_ctx.is_some();
        let initial_width = options.width.unwrap_or(if is_standalone {
            STANDALONE_DEFAULT_WIDTH
        } else {
            1320
        });
        let initial_height = options.height.unwrap_or(if is_standalone {
            STANDALONE_DEFAULT_HEIGHT
        } else {
            840
        });
        let lock_size = options.locks_window_size();
        let initial_win_title = standalone_ctx
            .as_ref()
            .map(StandaloneContext::display_filename)
            .unwrap_or_else(|| "Hortus".to_string());

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title(&initial_win_title)
            .default_width(initial_width)
            .default_height(initial_height)
            .resizable(!lock_size)
            .build();

        if let Some(scheme) = options.color_scheme {
            if crate::window::actions::current_color_scheme() != scheme {
                apply_color_scheme(scheme);
            }
        } else if app.windows().is_empty() {
            let saved = preloaded_services
                .as_ref()
                .map(|svcs| crate::services::ui_prefs::load_color_scheme_with_core(&svcs.core))
                .unwrap_or_else(load_saved_color_scheme);
            apply_color_scheme(saved);
        }

        let toast_overlay = adw::ToastOverlay::new();
        let root_overlay = gtk4::Overlay::new();
        let focus = FocusController::new();
        let tab_overview = TabOverviewOverlay::new();
        let center_splits = CenterSplitHost::new(is_standalone);
        let chrome = TopbarChrome::new(is_standalone);
        let window_title = adw::WindowTitle::new("Hortus", "");
        let mode_toggle_btn = gtk4::Button::builder()
            .icon_name("document-edit-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::TooltipSwitchToEditing))
            .action_name("win.toggle-edit-mode")
            .build();
        mode_toggle_btn.add_css_class("flat");

        let source_mode_toggle = crate::platform::icons::create_source_mode_toggle(
            crate::i18n::tr(crate::i18n::Key::TooltipSourceMode),
        );

        let menu_button = gtk4::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::TooltipMainMenu))
            .primary(true)
            .menu_model(&build_primary_menu())
            .build();
        let outline_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .build();
        let outline_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        outline_box.set_margin_top(8);
        outline_box.set_margin_bottom(12);
        outline_box.set_margin_start(6);
        outline_box.set_margin_end(6);
        outline_scroll.set_child(Some(&outline_box));

        let folder = (!is_standalone).then(|| FolderPanels::new(&outline_scroll));

        let open_empty_btn = gtk4::Button::builder()
            .label(crate::i18n::tr(crate::i18n::Key::OpenFolderEllipsis))
            .action_name("win.open-vault")
            .halign(gtk4::Align::Center)
            .build();
        open_empty_btn.add_css_class("suggested-action");
        open_empty_btn.add_css_class("pill");

        let empty_status = adw::StatusPage::builder()
            .icon_name("accessories-text-editor-symbolic")
            .title("Hortus")
            .description(crate::i18n::tr(crate::i18n::Key::EmptyStateDescription))
            .child(&open_empty_btn)
            .vexpand(true)
            .hexpand(true)
            .build();

        let center_stack = gtk4::Stack::new();
        center_stack.set_vexpand(true);
        center_stack.set_hexpand(true);
        let empty_column = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        if !is_standalone {
            empty_column.append(&chrome.center.revealer);
        }
        empty_column.append(&empty_status);
        center_stack.add_named(&empty_column, Some("empty"));
        center_stack.add_named(&center_splits.root, Some("tabs"));
        center_stack.set_visible_child_name("empty");

        let right_split = adw::OverlaySplitView::builder()
            .content(&center_stack)
            .sidebar_position(gtk4::PackType::End)
            .min_sidebar_width(MIN_SIDEBAR_WIDTH)
            .max_sidebar_width(MAX_SIDEBAR_WIDTH)
            .sidebar_width_fraction(0.24)
            .show_sidebar(!is_standalone)
            .build();
        let standalone_chrome = if let Some(ref ctx) = standalone_ctx {
            build_standalone_chrome(
                &chrome,
                &window_title,
                &source_mode_toggle,
                &mode_toggle_btn,
                &menu_button,
                &right_split,
                &outline_scroll,
                ctx,
            )
        } else {
            StandaloneChrome::none()
        };
        let folder_toggles = folder
            .as_ref()
            .map(|panels| chrome.build_folder(&panels.tool_dock, &menu_button));
        let placeholder = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let sidebar = |region| folder.as_ref().map(|p| p.tool_dock.region_widget(region));
        let (right_sidebar_wrap, right_resize_handle) = wrap_sidebar_with_resize_handle(
            standalone_chrome
                .outline_pane
                .as_ref()
                .or_else(|| sidebar(PanelRegion::Right))
                .expect("outline or tools"),
            PanelRegion::Right,
        );
        right_split.set_sidebar(Some(&right_sidebar_wrap));
        let (left_sidebar_wrap, left_resize_handle) = wrap_sidebar_with_resize_handle(
            sidebar(PanelRegion::Left).unwrap_or(&placeholder),
            PanelRegion::Left,
        );
        let left_split = adw::OverlaySplitView::builder()
            .sidebar(&left_sidebar_wrap)
            .content(&right_split)
            .sidebar_position(gtk4::PackType::Start)
            .min_sidebar_width(MIN_SIDEBAR_WIDTH)
            .max_sidebar_width(MAX_SIDEBAR_WIDTH)
            .sidebar_width_fraction(0.24)
            .show_sidebar(!is_standalone)
            .build();

        if is_standalone {
            center_splits.focused().tabs.set_visible(false);
            left_split.set_enable_show_gesture(false);
            left_split.set_enable_hide_gesture(false);
            left_resize_handle.set_visible(false);
            center_stack.set_visible_child_name("tabs");
        }

        let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            if is_standalone { 559.0 } else { 819.0 },
            adw::LengthUnit::Px,
        ));
        breakpoint.add_setter(&left_split, "collapsed", Some(&true.to_value()));
        breakpoint.add_setter(&right_split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(breakpoint.clone());

        if let Some((left_toggle, right_toggle)) = &folder_toggles {
            left_split
                .bind_property("show-sidebar", left_toggle, "active")
                .bidirectional()
                .sync_create()
                .build();
            right_split
                .bind_property("show-sidebar", right_toggle, "active")
                .bidirectional()
                .sync_create()
                .build();
        }

        if is_standalone {
            let column = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            column.append(&chrome.center.revealer);
            column.append(&left_split);
            root_overlay.set_child(Some(&column));
        } else {
            root_overlay.set_child(Some(&left_split));
        }

        let resize_probe = gtk4::DrawingArea::new();
        resize_probe.set_can_target(false);
        resize_probe.set_focusable(false);
        resize_probe.set_hexpand(true);
        resize_probe.set_vexpand(true);

        root_overlay.add_overlay(&tab_overview.root);
        root_overlay.add_overlay(focus.root());
        root_overlay.add_overlay(&resize_probe);
        root_overlay.set_measure_overlay(&resize_probe, false);
        toast_overlay.set_child(Some(&root_overlay));
        window.set_content(Some(&toast_overlay));

        let pending_open_notes = options.open_notes.clone();
        let math_service = preloaded_services
            .as_ref()
            .map(|s| Arc::clone(&s.math_service))
            .unwrap_or_else(|| Arc::new(MathRenderService::new()));
        let initial_show_format_toolbar = preloaded_services
            .as_ref()
            .map(|s| crate::services::ui_prefs::load_show_format_toolbar_with_core(&s.core))
            .unwrap_or_else(crate::services::ui_prefs::load_saved_show_format_toolbar);
        let window_num = NEXT_WINDOW_ID.fetch_add(1, Ordering::Relaxed);
        let mut init_state = WindowState::new(
            format!("win-{window_num}"),
            preloaded_services,
            pending_open_notes,
            math_service,
        );
        init_state.show_format_toolbar = initial_show_format_toolbar;
        init_state.standalone = standalone_ctx;
        init_state.left_user_visible = !is_standalone;
        init_state.right_user_visible = !is_standalone;
        #[cfg(any(test, feature = "automation"))]
        {
            init_state.automation_mode = options.has_automation_mode()
                || crate::services::ui_prefs::is_process_automation_mode();
        }
        if !is_standalone && let Some(ref vault) = options.vault {
            let canon = std::fs::canonicalize(vault).unwrap_or_else(|_| vault.clone());
            init_state.pending_vault_root = Some(vault.to_string_lossy().into_owned());
            if !init_state.pending_open_notes.is_empty() {
                init_state.pending_open_notes_root = Some(canon);
            }
        }
        let state = Rc::new(RefCell::new(init_state));

        let inner = Rc::new(WindowInner {
            window,
            toast_overlay,
            focus,
            tab_overview,
            center_splits,
            chrome,
            window_title,
            left_split,
            sidebar_breakpoint: breakpoint,
            right_split,
            left_resize_handle,
            right_resize_handle,
            center_stack,
            empty_status,
            standalone_chrome,
            folder,
            outline_box,
            source_mode_toggle,
            mode_toggle_btn,
            primary_menu_button: menu_button,
            state,
            split_session_persist_source: RefCell::new(None),
            last_applied_config: RefCell::new(None),
            tab_style_sync: RefCell::new(HashMap::new()),
            outline_sync_pending: std::cell::Cell::new(false),
            commands: CommandQueue::new(),
            options,
            #[cfg(test)]
            source_launch_stub: RefCell::new(None),
        });

        let preloaded_svcs = inner.state.borrow().services.clone();
        if let Some(svcs) = preloaded_svcs {
            let reg_id = svcs.windows.allocate_id();
            svcs.windows.register(
                reg_id,
                crate::window::session::WindowInnerBridge::new(Rc::downgrade(&inner)),
            );
            inner.state.borrow_mut().window_reg_id = Some(reg_id);
        }

        #[cfg(feature = "automation")]
        if inner.options.hide_top_bar {
            inner.set_topbars_revealed(false);
        }
        inner.bind_signals();
        inner.sync_chrome_slots();
        if let Some((left_toggle, right_toggle)) = folder_toggles {
            for (toggle, is_left) in [(left_toggle, true), (right_toggle, false)] {
                let weak = Rc::downgrade(&inner);
                toggle.connect_clicked(move |_| {
                    if let Some(win) = weak.upgrade() {
                        let collapsed = if is_left {
                            win.left_split.is_collapsed()
                        } else {
                            win.right_split.is_collapsed()
                        };
                        if !collapsed {
                            win.mark_user_layout_changed();
                            win.schedule_layout_save();
                        }
                    }
                });
            }
        }
        inner.install_sidebar_resize_handlers();
        inner.install_width_probe(&resize_probe);
        inner.apply_sidebar_widths(DEFAULT_SIDEBAR_WIDTH, DEFAULT_SIDEBAR_WIDTH);
        inner.register_actions();
        if is_standalone {
            inner.register_linked_standalone();
            inner.disable_folder_only_actions_for_standalone();
            inner.sync_standalone_chrome_ui();
            inner.install_standalone_focus_out_autosave();
        } else {
            inner.install_tab_overview_and_menus();
            inner.init_knowledge_panels();
            inner.init_terminal_and_changes_panels();
            inner.install_tree_context_menu();
            inner.start_disk_poll_timer();
        }
        inner.render_outline_empty(crate::i18n::tr(crate::i18n::Key::NoNoteOpen));
        inner.initialize_services_async();

        // 由自持字段 keepalive 在窗口打开期间维持控制器存活；teardown/destroy 时置 None 解环（C-01）。
        inner.state.borrow_mut().self_keepalive = Some(Rc::clone(&inner));
        let weak_destroy = Rc::downgrade(&inner);
        inner.window.connect_destroy(move |_| {
            if let Some(win) = weak_destroy.upgrade() {
                win.teardown();
            }
        });

        Self { inner }
    }

    pub fn present(&self) {
        self.inner.window.present();
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn downgrade(&self) -> std::rc::Weak<WindowInner> {
        Rc::downgrade(&self.inner)
    }
}

impl WindowInner {
    /// For callbacks installed exclusively on folder windows.
    pub(crate) fn panels(&self) -> &FolderPanels {
        self.folder.as_ref().expect("folder window")
    }

    fn bind_signals(self: &Rc<Self>) {
        if let Some(folder) = &self.folder {
            let weak = Rc::downgrade(self);
            folder.vault_tree.set_on_open_note(move |path| {
                if let Some(win) = weak.upgrade() {
                    win.send_command(WindowCommand::OpenNote {
                        relpath: path,
                        target: None,
                    });
                }
            });
        }

        self.bind_note_pane(&self.center_splits.focused());
        if !self.is_standalone() {
            self.install_last_page_drag();
        }

        let weak = Rc::downgrade(self);
        self.window.connect_fullscreened_notify(move |win| {
            let Some(this) = weak.upgrade() else { return };
            let fs = win.is_fullscreen();
            this.sync_topbars_revealed();
            if fs {
                this.show_toast(crate::i18n::tr(
                    crate::i18n::Key::ToastFullscreenTopBarHidden,
                ));
            }
        });

        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            weak.upgrade()
                .map(|win| win.handle_window_close())
                .unwrap_or(glib::Propagation::Proceed)
        });

        let esc_ctrl = gtk4::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        esc_ctrl.connect_key_pressed(move |_, key, _, mods| {
            if let Some(win) = weak.upgrade()
                && win.tab_overview.is_open()
                && crate::agent::panel::is_unmodified_escape(key, mods)
            {
                win.set_tab_overview_open(false);
                return glib::Propagation::Stop;
            }
            weak.upgrade()
                .map(|win| win.handle_agent_escape_key(key, mods))
                .unwrap_or(glib::Propagation::Proceed)
        });
        self.window.add_controller(esc_ctrl);

        self.bind_format_toolbar_focus_sync();
    }

    pub(super) fn bind_note_pane(self: &Rc<Self>, pane: &Rc<CenterPane>) {
        let id = pane.id;
        self.install_pane_interactions(pane);
        self.install_pane_menu(pane);
        let weak = Rc::downgrade(self);
        pane.view.connect_selected_page_notify(move |view| {
            if let Some(win) = weak.upgrade()
                && !view.is_transferring_page()
                && !win.state.borrow().disposing
            {
                win.sync_split_focus();
            }
        });

        let weak = Rc::downgrade(self);
        pane.view.connect_close_page(move |_, page| {
            let Some(win) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let force_allowed = {
                let mut st = win.state.borrow_mut();
                if st.disposing {
                    return glib::Propagation::Proceed;
                }
                let found = st
                    .tabs
                    .iter()
                    .find(|(_, tab)| &tab.page == page)
                    .map(|(p, tab)| (p.clone(), tab.tab_id));
                if let Some((path, tab_id)) = found {
                    let by_id = st.force_close_tab_ids.remove(&tab_id);
                    let by_path = st.force_close.remove(&path);
                    by_id || by_path
                } else {
                    false
                }
            };
            if force_allowed {
                win.close_tab_overview_before_last_page_close();
                return glib::Propagation::Proceed;
            }
            win.send_command(WindowCommand::CloseTabPage(page.clone()));
            glib::Propagation::Stop
        });

        let weak = Rc::downgrade(self);
        pane.view
            .connect_page_detached(move |view, page, position| {
                let Some(win) = weak.upgrade() else { return };
                if view.is_transferring_page() {
                    win.center_splits
                        .transferring_pages
                        .borrow_mut()
                        .insert(page.clone(), position);
                    win.center_splits.show_drop_zones(true);
                    return;
                }
                win.remove_empty_note_pane(id);
                win.handle_tab_closed(page);
                win.sync_split_focus();
            });
    }

    pub fn handle_agent_escape_key(
        &self,
        key: gdk::Key,
        mods: gdk::ModifierType,
    ) -> glib::Propagation {
        if !crate::agent::panel::is_unmodified_escape(key, mods) {
            return glib::Propagation::Proceed;
        }
        if self.is_standalone()
            || self.focus.is_open()
            || self.window.visible_dialog().is_some()
            || !self.is_static_tool_visible(StaticToolKind::Agent)
            || self.panels().agent_panel.has_visible_popover()
            || self.panels().agent_panel.is_ime_preediting()
            || !self.panels().agent_panel.can_cancel_with_escape()
        {
            return glib::Propagation::Proceed;
        }
        let Some(focus_widget) = gtk4::prelude::GtkWindowExt::focus(&self.window) else {
            return glib::Propagation::Proceed;
        };
        let agent_root: &gtk4::Widget = self.panels().agent_panel.root().upcast_ref();
        if focus_widget != *agent_root && !focus_widget.is_ancestor(agent_root) {
            return glib::Propagation::Proceed;
        }
        self.panels().agent_panel.stop_or_cancel();
        glib::Propagation::Stop
    }

    pub fn teardown(&self) {
        let taken = {
            let mut st = self.state.borrow_mut();
            if st.disposing {
                return;
            }
            st.disposing = true;
            st.cancel_global_timers();
            st.outline_items.clear();
            st.active_outline_index = None;
            let pending_alert = st.last_alert_dialog.upgrade();
            st.last_alert_dialog.set(None);
            st.tab_menu_target.set(None);
            self.commands.clear();
            (
                st.self_keepalive.take(),
                st.services.take(),
                st.window_reg_id.take(),
                st.window_reg_token.take(),
                st.vault_ctx.take(),
                st.vault_sub_id.take(),
                std::mem::take(&mut st.tabs),
                st.settings_dialog.take(),
                st.standalone.take(),
                pending_alert,
            )
        };
        let (
            keepalive,
            services,
            reg_id,
            reg_token,
            vault_ctx,
            vault_sub_id,
            tabs,
            settings_dlg,
            standalone_ctx,
            pending_alert,
        ) = taken;
        if let Some(id) = self.split_session_persist_source.borrow_mut().take() {
            id.remove();
        }
        self.tab_style_sync.borrow_mut().clear();
        self.last_applied_config.borrow_mut().take();
        if let Some(alert) = pending_alert {
            alert.force_close();
        }
        if let Some(mut ctx) = standalone_ctx
            && let Some(mut watch) = ctx.watch.take()
        {
            watch.close();
        }
        if let Some(dlg) = settings_dlg {
            dlg.force_close();
        }
        if let (Some(ctx), Some(sub_id)) = (&vault_ctx, vault_sub_id) {
            ctx.unsubscribe(sub_id);
        }
        drop(vault_ctx);
        if let (Some(svcs), Some(id)) = (services, reg_id) {
            if let Some(token) = reg_token {
                svcs.windows.unregister_checked(id, token);
            } else {
                svcs.windows.unregister(id);
            }
        }
        for (_, mut tab) in tabs {
            tab.mode_anchor.cancel();
            tab.edit_state.borrow_mut().cancel_timers();
            tab.reading_viewport.clear_timers();
            tab.edit_host.clear_timers();
            tab.find.teardown();
            tab.completion.teardown();
            tab.live_preview_blocks.teardown();
            tab.live_preview.teardown();
            tab.format_toolbar_sync.borrow_mut().cancel();
            tab.format_toolbar.teardown();
            if let Some(reading) = tab.reading.take() {
                reading.teardown();
            }
            crate::knowledge::clear_box(&tab.reading_slot);
        }
        self.tab_overview.clear();
        self.focus.teardown();
        if let Some(folder) = &self.folder {
            folder.quick_open.close_if_open();
            folder.tool_dock.teardown();
            folder.changes_panel.teardown();
            folder.agent_panel.teardown();
            folder.terminal_host.teardown();
            folder.vault_tree.clear();
        }
        // 最后一扇窗口关闭后仍给后台会话回收、转录落盘与待写布局留出时间，窗口之间并发收尾。
        let pending_bg = || {
            crate::agent::panel::background_work_pending()
                || crate::window::actions::layout_write_pending()
                || crate::window::session::session_write_pending()
                || crate::services::api_secret_store::api_models_write_pending()
        };
        if pending_bg()
            && let Some(app) = self.window.application()
        {
            let hold = app.hold();
            let start = std::time::Instant::now();
            glib::timeout_add_local(std::time::Duration::from_millis(10), move || {
                let _keep_alive = &hold;
                if pending_bg() && start.elapsed() < std::time::Duration::from_secs(2) {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            });
        }
        drop(keepalive);
    }

    pub fn show_toast(&self, title: &str) {
        self.state.borrow_mut().last_toast = Some(title.to_string());
        let toast = adw::Toast::new(title);
        toast.set_timeout(3);
        self.toast_overlay.add_toast(toast);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::CliOptions;
    use gtk4::gio;

    #[test]
    fn window_teardown_breaks_reference_cycles() {
        crate::platform::style::run_on_gtk_test_thread(
            "window_teardown_breaks_reference_cycles",
            || {
                let app = adw::Application::builder()
                    .application_id("org.hortus.test.WindowTeardown")
                    .flags(gio::ApplicationFlags::NON_UNIQUE)
                    .build();
                let weak_slot: Rc<RefCell<Option<std::rc::Weak<WindowInner>>>> =
                    Rc::new(RefCell::new(None));
                let weak_slot_act = Rc::clone(&weak_slot);
                app.connect_activate(move |app| {
                    let win = HortusWindow::new(app, CliOptions::default());
                    if let Ok((services, _)) = crate::services::AppServices::init_blocking() {
                        win.inner.state.borrow_mut().services = Some(services);
                    }
                    let weak = win.downgrade();
                    *weak_slot_act.borrow_mut() = Some(weak);
                    win.present();
                    win.inner.open_settings_dialog(None);
                    assert!(
                        win.inner.state.borrow().settings_dialog.is_some(),
                        "SettingsDialog should be tracked when opened"
                    );
                    let gtk_win = win.inner.window.clone();
                    drop(win);
                    let app_on_close = app.clone();
                    let app_timeout = app.clone();
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(3000),
                        move || {
                            app_timeout.quit();
                        },
                    );
                    glib::idle_add_local_once(move || {
                        // libadwaita 1.9+ 的 AdwDialogHost 会拦截首次 close-request 先关闭活动 AdwDialog，
                        // 随后再次 close() 进入 handle_window_close() -> teardown() 并销毁主窗。
                        gtk_win.close();
                        let gtk_win_2 = gtk_win.clone();
                        let app_2 = app_on_close.clone();
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(350),
                            move || {
                                if gtk_win_2.is_visible() {
                                    gtk_win_2.close();
                                }
                                if gtk_win_2.is_visible() {
                                    gtk_win_2.destroy();
                                }
                                glib::idle_add_local_once(move || app_2.quit());
                            },
                        );
                    });
                });
                app.run_with_args(&Vec::<String>::new());
                let weak = weak_slot
                    .borrow()
                    .as_ref()
                    .expect("activate should construct HortusWindow")
                    .clone();
                assert_eq!(
                    weak.strong_count(),
                    0,
                    "WindowInner remained strongly referenced after window.close()"
                );
            },
        );
    }
}
