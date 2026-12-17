// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 主窗口外壳、关闭解环（C-01/C-02/C-03）、库切换与关闭保护。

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
use crate::window::menu::build_folder_header_bar;
use crate::window::sidebar_resize::{
    DEFAULT_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH, wrap_sidebar_with_resize_handle,
};
use crate::window::standalone::{
    STANDALONE_DEFAULT_HEIGHT, STANDALONE_DEFAULT_WIDTH, StandaloneChrome, StandaloneContext,
    build_standalone_chrome,
};
use crate::window::state::WindowState;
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

pub struct WindowInner {
    pub window: adw::ApplicationWindow,
    pub toast_overlay: adw::ToastOverlay,
    pub focus: FocusController,
    pub tab_overview: adw::TabOverview,
    pub toolbar_view: adw::ToolbarView,
    #[cfg(test)]
    pub header_bar: adw::HeaderBar,
    pub window_title: adw::WindowTitle,
    pub left_split: adw::OverlaySplitView,
    pub right_split: adw::OverlaySplitView,
    pub left_resize_handle: gtk4::Box,
    pub right_resize_handle: gtk4::Box,
    pub center_paned: gtk4::Paned,
    pub center_stack: gtk4::Stack,
    pub empty_status: adw::StatusPage,
    #[cfg(test)]
    pub tab_bar: adw::TabBar,
    pub tab_view: adw::TabView,
    pub standalone_chrome: StandaloneChrome,
    pub vault_tree: VaultTree,
    pub outline_box: gtk4::Box,
    pub bottom_toggle: gtk4::ToggleButton,
    pub source_mode_toggle: gtk4::ToggleButton,
    pub mode_toggle_btn: gtk4::Button,
    pub primary_menu_button: gtk4::MenuButton,
    pub tool_dock: ToolDock,
    pub terminal_host: TerminalHost,
    pub changes_panel: ChangesPanel,
    pub agent_panel: AgentPanel,
    pub search_panel: SearchPanel,
    pub tags_panel: TagsPanel,
    pub backlinks_panel: BacklinksPanel,
    pub quick_open: QuickOpen,
    pub state: Rc<RefCell<WindowState>>,
    pub outline_sync_pending: std::cell::Cell<bool>,
    pub commands: CommandQueue<WindowCommand>,
    pub options: CliOptions,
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
            apply_color_scheme(scheme);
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
        let tab_overview = adw::TabOverview::new();
        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.set_top_bar_style(adw::ToolbarStyle::Flat);

        let window_title = adw::WindowTitle::new("Hortus", "");
        let header_bar = adw::HeaderBar::new();
        header_bar.add_css_class("hortus-header-bar");
        header_bar.set_title_widget(Some(&window_title));

        let mode_toggle_btn = gtk4::Button::builder()
            .icon_name("document-edit-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::TooltipToggleEditMode))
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
        let bottom_toggle = crate::platform::icons::create_bottom_panel_toggle(crate::i18n::tr(
            crate::i18n::Key::TooltipToggleBottomPanel,
        ));
        toolbar_view.add_top_bar(&header_bar);

        #[cfg(feature = "automation")]
        if options.hide_top_bar {
            toolbar_view.set_reveal_top_bars(false);
        }

        // 静态工具视图：文件 / 搜索 / 标签 / 大纲 / 反链 / 改动
        let vault_tree = VaultTree::new();
        let search_panel = SearchPanel::new();
        let tags_panel = TagsPanel::new();

        let files_page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let files_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        files_actions.add_css_class("hortus-files-actions");
        files_actions.set_halign(gtk4::Align::End);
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
        files_actions.append(&new_note_btn);
        files_actions.append(&new_folder_btn);
        files_page.append(&files_actions);
        files_page.append(vault_tree.widget());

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

        let backlinks_panel = BacklinksPanel::new();
        let changes_panel = ChangesPanel::new();
        let agent_panel = AgentPanel::new();
        let terminal_host = TerminalHost::new();

        let dock_outline_widget: gtk4::Widget = if is_standalone {
            gtk4::Box::new(gtk4::Orientation::Vertical, 0).upcast()
        } else {
            outline_scroll.clone().upcast()
        };
        let static_widgets = HashMap::from([
            (StaticToolKind::Files, files_page.upcast::<gtk4::Widget>()),
            (StaticToolKind::Search, search_panel.root().clone().upcast()),
            (StaticToolKind::Tags, tags_panel.root().clone().upcast()),
            (StaticToolKind::Outline, dock_outline_widget),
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

        let folder_toggles = (!is_standalone).then(|| {
            let left_add_btn = tool_dock
                .sidebar_add_button(PanelRegion::Left)
                .expect("left sidebar add button");
            let right_add_btn = tool_dock
                .sidebar_add_button(PanelRegion::Right)
                .expect("right sidebar add button");
            build_folder_header_bar(
                &header_bar,
                &left_add_btn,
                &right_add_btn,
                &source_mode_toggle,
                &mode_toggle_btn,
                &bottom_toggle,
                &menu_button,
            )
        });

        // 中央阅读/编辑标签区
        let tab_view = adw::TabView::new();
        tab_view.set_vexpand(true);
        tab_view.set_hexpand(true);
        let tab_bar = adw::TabBar::new();
        tab_bar.add_css_class("inline");
        tab_bar.add_css_class("hortus-tab-bar");
        tab_bar.set_view(Some(&tab_view));
        tab_bar.set_autohide(false);
        tab_bar.set_expand_tabs(false);

        let tabs_container = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        tabs_container.add_css_class("hortus-content-surface");
        tabs_container.set_vexpand(true);
        tabs_container.set_hexpand(true);
        tabs_container.append(&tab_bar);
        tabs_container.append(&tab_view);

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
        center_stack.add_named(&empty_status, Some("empty"));
        center_stack.add_named(&tabs_container, Some("tabs"));
        center_stack.set_visible_child_name("empty");

        let bottom_panel_box = tool_dock.region_widget(PanelRegion::Bottom);
        bottom_panel_box.set_visible(false);
        bottom_panel_box.set_size_request(-1, 120);

        let center_paned = gtk4::Paned::builder()
            .orientation(gtk4::Orientation::Vertical)
            .vexpand(true)
            .hexpand(true)
            .resize_start_child(true)
            .shrink_start_child(false)
            .resize_end_child(false)
            .shrink_end_child(false)
            .start_child(&center_stack)
            .end_child(bottom_panel_box)
            .build();

        let right_split = adw::OverlaySplitView::builder()
            .content(&center_paned)
            .sidebar_position(gtk4::PackType::End)
            .min_sidebar_width(MIN_SIDEBAR_WIDTH)
            .max_sidebar_width(MAX_SIDEBAR_WIDTH)
            .sidebar_width_fraction(0.24)
            .show_sidebar(!is_standalone)
            .build();
        let standalone_chrome = if let Some(ref ctx) = standalone_ctx {
            build_standalone_chrome(
                &header_bar,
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
        let right_sidebar_target: &gtk4::Widget = standalone_chrome
            .outline_pane
            .as_ref()
            .map(|b| b.upcast_ref::<gtk4::Widget>())
            .unwrap_or_else(|| tool_dock.region_widget(PanelRegion::Right).upcast_ref());
        let (right_sidebar_wrap, right_resize_handle) =
            wrap_sidebar_with_resize_handle(right_sidebar_target, PanelRegion::Right);
        right_split.set_sidebar(Some(&right_sidebar_wrap));

        let (left_sidebar_wrap, left_resize_handle) = wrap_sidebar_with_resize_handle(
            tool_dock.region_widget(PanelRegion::Left),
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
            tab_bar.set_visible(false);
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
        window.add_breakpoint(breakpoint);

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

        toolbar_view.set_content(Some(&left_split));
        tab_overview.set_child(Some(&toolbar_view));
        tab_overview.set_view(Some(&tab_view));

        let resize_probe = gtk4::DrawingArea::new();
        resize_probe.set_can_target(false);
        resize_probe.set_focusable(false);
        resize_probe.set_hexpand(true);
        resize_probe.set_vexpand(true);

        root_overlay.set_child(Some(&tab_overview));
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
        let window_num = NEXT_WINDOW_ID.fetch_add(1, Ordering::Relaxed);
        let mut init_state = WindowState::new(
            format!("win-{window_num}"),
            preloaded_services,
            pending_open_notes,
            math_service,
        );
        init_state.standalone = standalone_ctx;
        if !is_standalone {
            init_state.pending_vault_root = options
                .vault
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned());
        }
        let state = Rc::new(RefCell::new(init_state));

        let inner = Rc::new(WindowInner {
            window,
            toast_overlay,
            focus,
            tab_overview,
            toolbar_view,
            #[cfg(test)]
            header_bar,
            window_title,
            left_split,
            right_split,
            left_resize_handle,
            right_resize_handle,
            center_paned,
            center_stack,
            empty_status,
            #[cfg(test)]
            tab_bar,
            tab_view,
            standalone_chrome,
            vault_tree,
            outline_box,
            bottom_toggle,
            source_mode_toggle,
            mode_toggle_btn,
            primary_menu_button: menu_button,
            tool_dock,
            terminal_host,
            changes_panel,
            agent_panel,
            search_panel,
            tags_panel,
            backlinks_panel,
            quick_open: QuickOpen::new(),
            state,
            outline_sync_pending: std::cell::Cell::new(false),
            commands: CommandQueue::new(),
            options,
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

        inner.bind_signals();
        if let Some((left_toggle, right_toggle)) = folder_toggles {
            for toggle in [left_toggle, right_toggle] {
                let weak = Rc::downgrade(&inner);
                toggle.connect_clicked(move |_| {
                    if let Some(win) = weak.upgrade() {
                        win.mark_user_layout_changed();
                        win.schedule_layout_save();
                    }
                });
            }
        }
        inner.install_sidebar_resize_handlers();
        inner.install_width_probe(&resize_probe);
        inner.apply_sidebar_widths(DEFAULT_SIDEBAR_WIDTH, DEFAULT_SIDEBAR_WIDTH);
        inner.register_actions();
        if is_standalone {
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
    fn bind_signals(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.vault_tree.set_on_open_note(move |path| {
            if let Some(win) = weak.upgrade() {
                win.send_command(WindowCommand::OpenNote {
                    relpath: path,
                    heading: None,
                });
            }
        });

        let weak = Rc::downgrade(self);
        self.tab_view.connect_selected_page_notify(move |_| {
            if let Some(win) = weak.upgrade() {
                win.sync_active_tab_ui();
                win.check_active_tab_width_alignment();
                win.persist_window_session();
            }
        });

        let weak = Rc::downgrade(self);
        self.tab_view.connect_close_page(move |_, page| {
            let Some(win) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if win.state.borrow().disposing {
                return glib::Propagation::Proceed;
            }
            if let Some(path) = win.path_for_page(page)
                && win.state.borrow_mut().force_close.remove(&path)
            {
                win.close_tab_overview_before_last_page_close();
                return glib::Propagation::Proceed;
            }
            win.send_command(WindowCommand::CloseTabPage(page.clone()));
            glib::Propagation::Stop
        });

        let weak = Rc::downgrade(self);
        self.tab_view.connect_page_detached(move |_, page, _| {
            if let Some(win) = weak.upgrade() {
                win.handle_tab_closed(page);
            }
        });

        let weak = Rc::downgrade(self);
        self.bottom_toggle.connect_toggled(move |btn| {
            let Some(win) = weak.upgrade() else { return };
            let active = btn.is_active();
            if win.state.borrow().bottom_revealed != active {
                win.send_command(WindowCommand::ToggleBottomPanel(active));
            }
        });

        let weak = Rc::downgrade(self);
        self.center_paned.connect_position_notify(move |paned| {
            let Some(win) = weak.upgrade() else { return };
            let total_h = paned.height();
            let (changed, user_drag) = {
                let mut st = win.state.borrow_mut();
                let prev_h = st.last_center_paned_height;
                if total_h > 200 {
                    st.last_center_paned_height = total_h;
                }
                if !st.bottom_revealed || st.suppressing_bottom_pos || total_h <= 200 {
                    (false, false)
                } else {
                    let new_bh = f64::from(total_h - paned.position()).clamp(120.0, 520.0);
                    if (new_bh - st.bottom_height).abs() >= 2.0 {
                        st.bottom_height = new_bh;
                        (true, prev_h > 0 && prev_h == total_h)
                    } else {
                        (false, false)
                    }
                }
            };
            if changed {
                if user_drag {
                    win.mark_user_layout_changed();
                }
                win.schedule_layout_save();
            }
        });

        let weak = Rc::downgrade(self);
        self.window.connect_fullscreened_notify(move |win| {
            let Some(this) = weak.upgrade() else { return };
            let fs = win.is_fullscreen();
            this.toolbar_view.set_reveal_top_bars(!fs);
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
            weak.upgrade()
                .map(|win| win.handle_agent_escape_key(key, mods))
                .unwrap_or(glib::Propagation::Proceed)
        });
        self.window.add_controller(esc_ctrl);

        self.bind_format_toolbar_focus_sync();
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
            || self.agent_panel.has_visible_popover()
            || self.agent_panel.is_ime_preediting()
            || !self.agent_panel.can_cancel_with_escape()
        {
            return glib::Propagation::Proceed;
        }
        let Some(focus_widget) = gtk4::prelude::GtkWindowExt::focus(&self.window) else {
            return glib::Propagation::Proceed;
        };
        let agent_root: &gtk4::Widget = self.agent_panel.root().upcast_ref();
        if focus_widget != *agent_root && !focus_widget.is_ancestor(agent_root) {
            return glib::Propagation::Proceed;
        }
        self.agent_panel.stop_or_cancel();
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
            vault_ctx,
            vault_sub_id,
            tabs,
            settings_dlg,
            standalone_ctx,
            pending_alert,
        ) = taken;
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
            svcs.windows.unregister(id);
        }
        for (_, tab) in tabs {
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
        }
        self.focus.teardown();
        self.quick_open.close_if_open();
        self.tool_dock.teardown();
        self.agent_panel.teardown();
        self.terminal_host.teardown();
        self.vault_tree.clear();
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
