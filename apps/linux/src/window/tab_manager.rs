// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 标签页创建、后台首屏加载、页面关闭销毁与活跃标签界面同步。

use crate::core::model::HeadingItem;
use crate::core::{FileKind, file_kind_for_path, syntax_language_for_path};
use crate::editor::live_preview_blocks_sync::{
    extract_edit_preview_from_reading, make_live_block_host_callbacks,
};
use crate::editor::{
    EditState, FindBar, FormatToolbar, LinkCompletion, LivePreviewBlocksController,
    LivePreviewController,
};
use crate::knowledge::clear_box;
use crate::platform::plain_text::{apply_edit_buffer_styles_for_kind, sync_edit_view_for_kind};
use crate::platform::style::create_edit_tag_table_for_font;
use crate::platform::{
    HortusEditHost, HortusReadingViewport, READING_COLUMN_MAX_WIDTH, effective_reading_column_width,
};
use crate::reading::{PrepareReadingRequest, build_reading_surface, prepare_reading_note_bg};
use crate::window::commands::WindowCommand;
use crate::window::shell::WindowInner;
use crate::window::state::{OpenNoteTab, allocate_tab_id};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DocumentIssue, DocumentSession};
use libadwaita as adw;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use super::state::NoteNavTarget;

impl WindowInner {
    pub fn open_note_at(self: &Rc<Self>, relpath: &str, heading: Option<String>) {
        self.open_note_target(relpath, heading.map(NoteNavTarget::Heading));
    }

    pub fn open_note_target(self: &Rc<Self>, relpath: &str, mut target: Option<NoteNavTarget>) {
        {
            let mut st = self.state.borrow_mut();
            if st.disposing {
                return;
            }
            if st.close_gate_blocks_new_tabs || st.is_path_frozen_for_file_op(relpath) {
                if let Some((_, pending)) =
                    st.queued_open_notes.iter_mut().find(|(p, _)| p == relpath)
                {
                    if target.is_some() {
                        *pending = target;
                    }
                } else {
                    st.queued_open_notes.push((relpath.to_string(), target));
                }
                return;
            }
        }
        let already_open = {
            let mut st = self.state.borrow_mut();
            if let Some(tab) = st.tabs.get_mut(relpath) {
                let page = tab.page.clone();
                if target.is_some() {
                    tab.pending_nav = target.take();
                }
                let nav_now = if tab.source_loaded {
                    tab.pending_nav.take()
                } else {
                    None
                };
                drop(st);
                self.select_note_page(&page);
                self.center_stack.set_visible_child_name("tabs");
                self.sync_chrome_slots();
                if let Some(target) = nav_now {
                    self.navigate_note(relpath, target);
                }
                true
            } else {
                false
            }
        };
        if already_open {
            return;
        }

        let (services, vault_root, vault_handle) = {
            let st = self.state.borrow();
            (st.services.clone(), st.vault_root(), st.vault_handle())
        };
        let (Some(services), Some(vault_root)) = (services, vault_root) else {
            return;
        };
        let file_kind = file_kind_for_path(relpath).unwrap_or(FileKind::Markdown);
        let syntax_language = syntax_language_for_path(relpath);
        let (tab_id, vault_open_gen, content_width) = self.create_note_tab_shell(
            relpath,
            &vault_root,
            file_kind,
            syntax_language,
            vault_handle.as_ref(),
            target,
            &services,
        );

        let font_size = services.config.snapshot().font_size;
        let dark = adw::StyleManager::default().is_dark();
        let main_thread = std::thread::current().id();
        let weak = Rc::downgrade(self);
        let rel = relpath.to_string();
        let core_bg = Arc::clone(&services.core);
        let diag_bg = Arc::clone(&services.diagram_engine);
        let math_bg = Arc::clone(&services.math_service);

        glib::MainContext::default().spawn_local(async move {
            let rel_bg = rel.clone();
            let vault_bg = vault_root.clone();
            let load_result = gio::spawn_blocking(move || {
                let session = core_bg
                    .open_document(vault_bg.clone(), rel_bg.clone())
                    .map_err(|e| e.to_string())?;
                let initial = session.initial().map_err(|e| e.to_string())?;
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
                    note_path: rel_bg,
                    vault_root: vault_bg,
                    session: Arc::clone(&session),
                    core: Arc::clone(&core_bg),
                    handle: vault_handle,
                    diagram_engine: diag_bg,
                    math_service: math_bg,
                    content_width,
                    font_size,
                    dark,
                    main_thread,
                })?;
                Ok::<_, String>((
                    session,
                    text,
                    initial_meta,
                    headings,
                    styles.packed_runs,
                    prepared,
                ))
            })
            .await
            .unwrap_or_else(|_| Err(crate::i18n::tr(crate::i18n::Key::ErrThread).into()));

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
                Ok((session, text, initial_meta, headings, packed_runs, prepared)) => {
                    win.install_loaded_tab(
                        tab_id,
                        vault_open_gen,
                        &rel,
                        session,
                        text,
                        initial_meta,
                        headings,
                        &packed_runs,
                        prepared,
                        content_width,
                    );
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
                    let localized_err = crate::i18n::localize_core_error(&err);
                    if let Some((edit_view, edit_buffer, reading_slot)) = widgets {
                        edit_view.set_editable(false);
                        let msg =
                            crate::i18n::fmt1(crate::i18n::Key::ReadNoteFailed, &localized_err);
                        edit_buffer.set_text(&msg);
                        clear_box(&reading_slot);
                        let err_lbl = gtk4::Label::new(Some(&msg));
                        err_lbl.set_margin_top(24);
                        reading_slot.append(&err_lbl);
                    }
                    win.show_toast(&crate::i18n::fmt1(
                        crate::i18n::Key::OpenNoteFailed,
                        &localized_err,
                    ));
                    let finished_restore = {
                        let mut st = win.state.borrow_mut();
                        st.restoring_expected_tabs.remove(&rel);
                        if st.suppressing_session_save && st.restoring_expected_tabs.is_empty() {
                            st.suppressing_session_save = false;
                            true
                        } else {
                            false
                        }
                    };
                    if finished_restore {
                        win.persist_window_session();
                    }
                    #[cfg(feature = "automation")]
                    crate::automation::maybe_schedule_automation(&win);
                }
            }
        });
    }

    pub(super) fn navigate_note(self: &Rc<Self>, path: &str, target: NoteNavTarget) {
        match target {
            NoteNavTarget::Heading(heading) => self.scroll_to_heading_title(path, &heading),
            NoteNavTarget::Utf16(offset) => self.scroll_to_utf16_offset(path, offset),
            NoteNavTarget::SourceLine {
                start_line,
                end_line,
                column,
                enter_edit,
            } => {
                self.navigate_source_line(path, start_line, end_line, column, enter_edit);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_note_tab_shell(
        self: &Rc<Self>,
        relpath: &str,
        vault_root: &str,
        file_kind: FileKind,
        syntax_language: Option<&'static str>,
        vault_handle: Option<&Arc<hortus_ffi::VaultHandle>>,
        nav_target: Option<NoteNavTarget>,
        services: &Arc<crate::services::AppServices>,
    ) -> (u64, u64, f64) {
        let is_standalone = self.is_standalone();
        let is_mmd = file_kind == FileKind::Mermaid;
        let tab_id = allocate_tab_id();
        let content_stack = gtk4::Stack::new();
        content_stack.set_hhomogeneous(false);
        content_stack.set_vhomogeneous(false);
        content_stack.set_vexpand(true);
        content_stack.set_hexpand(true);

        let reading_slot = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        reading_slot.set_vexpand(true);
        reading_slot.set_hexpand(true);
        let loading_lbl =
            gtk4::Label::new(Some(crate::i18n::tr(crate::i18n::Key::RenderingReading)));
        loading_lbl.add_css_class("dim-label");
        loading_lbl.set_margin_top(36);
        reading_slot.append(&loading_lbl);

        let shared_path = Rc::new(RefCell::new(relpath.to_string()));
        let reading_viewport = HortusReadingViewport::new();
        reading_viewport.set_max_content_width((!is_mmd).then_some(READING_COLUMN_MAX_WIDTH));
        reading_viewport.set_child(Some(&reading_slot));
        {
            let weak = Rc::downgrade(self);
            reading_viewport.connect_relayout_width(move |avail_w| {
                if let Some(win) = weak.upgrade() {
                    win.send_command(WindowCommand::RelayoutTab { tab_id, avail_w });
                }
            });
        }
        let reading_scrolled = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .child(&reading_viewport)
            .build();
        if let Some(vp) = reading_scrolled
            .child()
            .and_then(|c| c.downcast::<gtk4::Viewport>().ok())
        {
            vp.set_vscroll_policy(gtk4::ScrollablePolicy::Natural);
        }
        {
            let weak = Rc::downgrade(self);
            let shared_scroll = Rc::clone(&shared_path);
            let last_upper = Rc::new(std::cell::Cell::new(0.0_f64));
            let last_upper_chg = Rc::clone(&last_upper);
            reading_scrolled
                .vadjustment()
                .connect_value_changed(move |adj| {
                    let cur_upper = adj.upper();
                    let prev_upper = last_upper_chg.get();
                    last_upper_chg.set(cur_upper);
                    let upper_shrank = prev_upper > 0.0 && cur_upper + 0.5 < prev_upper;
                    let Some(win) = weak.upgrade() else { return };
                    let Ok(st) = win.state.try_borrow() else {
                        return;
                    };
                    if st.disposing {
                        return;
                    }
                    let rel = shared_scroll.borrow().clone();
                    if !upper_shrank
                        && let Some(reading) = st.tabs.get(&rel).and_then(|t| t.reading.as_ref())
                    {
                        reading.notify_user_scroll();
                    }
                    drop(st);
                    if win.active_tab_path().as_deref() == Some(rel.as_str()) {
                        win.schedule_outline_highlight_sync();
                    }
                });
            let scroll_ctrl =
                gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
            scroll_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak_s = Rc::downgrade(self);
            let shared_s = Rc::clone(&shared_path);
            scroll_ctrl.connect_scroll(move |_, _, _| {
                if let Some(win) = weak_s.upgrade()
                    && let Ok(st) = win.state.try_borrow()
                    && !st.disposing
                    && let Some(reading) = st
                        .tabs
                        .get(shared_s.borrow().as_str())
                        .and_then(|t| t.reading.as_ref())
                {
                    reading.notify_user_scroll();
                }
                glib::Propagation::Proceed
            });
            reading_scrolled.add_controller(scroll_ctrl);
        }
        content_stack.add_named(&reading_scrolled, Some("reading"));

        let initial_font_size = services.config.snapshot().font_size;
        let tag_table = create_edit_tag_table_for_font(initial_font_size);
        let edit_buffer = gtk4::TextBuffer::new(Some(&tag_table));
        edit_buffer.set_enable_undo(true);
        edit_buffer.set_text(crate::i18n::tr(crate::i18n::Key::RenderingReading));
        let initial_vp_w = self.reading_viewport_width_hint(None);
        let (_, initial_side_offset) =
            effective_reading_column_width(initial_vp_w, Some(READING_COLUMN_MAX_WIDTH));
        let edit_view = gtk4::TextView::builder()
            .buffer(&edit_buffer)
            .editable(false)
            .cursor_visible(true)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .left_margin(initial_side_offset)
            .right_margin(initial_side_offset)
            .top_margin(crate::platform::typography::PAGE_TOP_MARGIN_PX)
            .bottom_margin(crate::platform::typography::PAGE_BOTTOM_MARGIN_PX)
            // 与阅读态共用统一 pixels_above_lines + pixels_below_lines(0)（首行由 first_line_no_top_pad 归零），
            // 双态行距段距像素级一致，同时规避 GTK4 4.22 在 bottom_margin 命中含 invisible 字符行触发 GNOME/gtk#8346 闪退。
            .pixels_above_lines(crate::platform::typography::unified_prose_above_px(
                initial_font_size,
                false,
            ))
            .pixels_below_lines(0)
            .pixels_inside_wrap(2)
            .vexpand(true)
            .hexpand(true)
            .build();
        edit_view.add_css_class("hortus-note-view");
        sync_edit_view_for_kind(file_kind, &edit_view, initial_font_size);
        self.bind_note_source_links(&edit_view, &shared_path);
        let edit_scrolled = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::External)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .child(&edit_view)
            .build();
        {
            let weak = Rc::downgrade(self);
            let shared_scroll = Rc::clone(&shared_path);
            edit_scrolled.vadjustment().connect_value_changed(move |_| {
                if let Some(win) = weak.upgrade()
                    && win.state.try_borrow().is_ok_and(|st| !st.disposing)
                    && win.active_tab_path().as_deref() == Some(shared_scroll.borrow().as_str())
                {
                    win.schedule_outline_highlight_sync();
                }
            });
        }
        let edit_host = HortusEditHost::new();
        edit_host.set_child(Some(&edit_scrolled));
        edit_host.set_edit_view(Some(&edit_view));
        let edit_overlay = gtk4::Overlay::new();
        edit_overlay.set_vexpand(true);
        edit_overlay.set_hexpand(true);
        edit_overlay.set_child(Some(&edit_host));
        let decoration_area = gtk4::DrawingArea::new();
        decoration_area.set_can_target(false);
        decoration_area.set_focusable(false);
        decoration_area.set_hexpand(true);
        decoration_area.set_vexpand(true);
        edit_overlay.add_overlay(&decoration_area);
        let live_preview = LivePreviewController::new();
        live_preview.bind(&edit_view, &edit_buffer, &decoration_area, &edit_scrolled);
        live_preview.refresh_typography(initial_font_size);
        let live_preview_blocks = LivePreviewBlocksController::new();
        let weak = Rc::downgrade(self);
        let diagram_path = Rc::clone(&shared_path);
        live_preview_blocks.set_on_diagram_source(Rc::new(move |first, last| {
            let Some(win) = weak.upgrade() else { return };
            let path = diagram_path.borrow().clone();
            if win.focus_visible_note(&path) {
                win.navigate_note(
                    &path,
                    NoteNavTarget::SourceLine {
                        start_line: first,
                        end_line: Some(last),
                        column: None,
                        enter_edit: false,
                    },
                );
            }
        }));
        live_preview_blocks.bind(&edit_view, &edit_buffer, &edit_scrolled, &live_preview);
        live_preview_blocks.bind_host(&edit_host);
        live_preview_blocks.bind_overlay(&edit_overlay);
        let format_toolbar = FormatToolbar::new();
        format_toolbar.set_visible_policy(false);
        format_toolbar.sync_for_width(initial_vp_w);
        let edit_pane = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        edit_pane.set_vexpand(true);
        edit_pane.set_hexpand(true);
        edit_pane.append(&edit_overlay);
        edit_pane.append(format_toolbar.root());
        let mode_anchor = crate::window::mode_anchor::EditAnchorGuard::new();
        mode_anchor.bind_user_detectors(&edit_view, &edit_scrolled, &live_preview_blocks);
        {
            let guard = Rc::downgrade(&mode_anchor);
            live_preview
                .viewport_anchor()
                .set_mode_switch_check(move || {
                    guard.upgrade().is_some_and(|guard| guard.is_active())
                });
        }
        content_stack.add_named(&edit_pane, Some("edit"));
        content_stack.set_visible_child_name("reading");

        let notice_label = gtk4::Label::new(None);
        notice_label.set_wrap(true);
        notice_label.set_xalign(0.0);
        notice_label.set_hexpand(true);
        let notice_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        notice_actions.set_halign(gtk4::Align::Start);
        let notice_row = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        notice_row.add_css_class("hortus-notice");
        notice_row.append(&notice_label);
        notice_row.append(&notice_actions);
        let notice = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .reveal_child(false)
            .visible(false)
            .child(&notice_row)
            .build();

        let find = FindBar::new();
        find.set_on_reveal_match(live_preview.reveal_match_callback());
        find.set_on_before_mutate(Some(live_preview_blocks.before_find_mutate_callback()));
        {
            use crate::window::mode_anchor::{
                EditAnchorMeasure, ModeSwitchAnchor, capture_source_mode_anchor,
            };
            let weak_view = edit_view.downgrade();
            let weak_scrolled = edit_scrolled.downgrade();
            let weak_host = edit_host.downgrade();
            let weak_blocks = live_preview_blocks.downgrade();
            let weak_guard = Rc::downgrade(&mode_anchor);
            let current = move || {
                Some((
                    weak_view.upgrade()?,
                    weak_scrolled.upgrade()?,
                    weak_host.upgrade()?,
                    weak_blocks.upgrade()?,
                    weak_guard.upgrade()?,
                ))
            };
            let navigate = current.clone();
            find.set_edit_navigation(
                move |offset| {
                    if let Some((view, scrolled, host, blocks, guard)) = navigate() {
                        guard.follow(
                            &view,
                            &scrolled,
                            &host,
                            &blocks,
                            offset,
                            ModeSwitchAnchor::TOP,
                            EditAnchorMeasure::FindMatch,
                        );
                    }
                },
                move || {
                    if let Some((view, scrolled, host, blocks, guard)) = current() {
                        let (offset, anchor) =
                            capture_source_mode_anchor(&view, &view.buffer(), &scrolled, "");
                        view.grab_focus();
                        guard.follow(
                            &view,
                            &scrolled,
                            &host,
                            &blocks,
                            offset,
                            anchor,
                            EditAnchorMeasure::CursorTop,
                        );
                    }
                },
            );
        }
        let page_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        page_wrap.append(&notice);
        let find_viewport = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .child(find.root())
            .build();
        find.root()
            .bind_property("search-mode-enabled", &find_viewport, "visible")
            .sync_create()
            .build();
        page_wrap.append(&find_viewport);
        page_wrap.append(&content_stack);

        let tab_overlay = gtk4::Overlay::new();
        tab_overlay.set_child(Some(&page_wrap));
        let completion = LinkCompletion::new();
        completion.set_enabled(file_kind == FileKind::Markdown && !is_standalone);
        completion.bind(&edit_view, &edit_buffer, &tab_overlay);
        {
            let comp_check = completion.clone();
            live_preview_blocks
                .set_completion_popup_check(Some(Rc::new(move || comp_check.is_popup_visible())));
        }
        if !is_standalone && let Some(handle) = vault_handle {
            completion.set_handle(Arc::clone(handle));
        }

        let pane = self.center_splits.focused();
        let page = pane.view.append(&tab_overlay);
        let file_title = Path::new(relpath)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(relpath);
        page.set_title(file_title);
        page.set_tooltip(relpath);

        let mut init_edit = EditState::new(relpath);
        init_edit.file_kind = file_kind;
        init_edit.syntax_language = syntax_language;
        let edit_state = Rc::new(RefCell::new(init_edit));
        let vault_open_gen = {
            let mut st = self.state.borrow_mut();
            st.tabs.insert(
                relpath.to_string(),
                OpenNoteTab {
                    tab_id,
                    pane_id: pane.id,
                    path: relpath.to_string(),
                    shared_path,
                    vault_root: vault_root.to_string(),
                    file_kind,
                    syntax_language,
                    page: page.clone(),
                    content_stack,
                    reading_scrolled,
                    reading_viewport,
                    reading_slot,
                    reading: None,
                    prepared_diagrams: Vec::new(),
                    layout_width: 0.0,
                    reading_generation: 0,
                    reading_revision: 0,
                    last_styled_revision: None,
                    plain_text_tags_applied: file_kind == FileKind::PlainText,
                    surface_rebuilds: 0,
                    in_place_relayouts: 0,
                    edit_scroll_gen: 0,
                    edit_host,
                    edit_scrolled,
                    edit_view,
                    edit_buffer,
                    text: String::new(),
                    headings: Vec::new(),
                    session: None,
                    editing: false,
                    source_mode: false,
                    source_loaded: false,
                    reading_loaded: false,
                    pending_nav: nav_target,
                    source_highlight: Default::default(),
                    notice,
                    notice_label,
                    notice_actions,
                    find,
                    completion,
                    live_preview,
                    live_preview_blocks,
                    format_toolbar,
                    format_toolbar_sync: Rc::new(RefCell::new(
                        crate::window::format_toolbar::FormatToolbarSync::default(),
                    )),
                    mode_anchor,
                    edit_state,
                },
            );
            st.vault_open_gen
        };
        self.bind_format_toolbar_for_tab(relpath);
        self.select_note_page(&page);
        self.center_stack.set_visible_child_name("tabs");
        self.sync_chrome_slots();
        self.sync_active_tab_ui();
        let content_width = self.reading_content_width_for(relpath, is_mmd);
        (tab_id, vault_open_gen, content_width)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn install_loaded_tab(
        self: &Rc<Self>,
        tab_id: u64,
        vault_open_gen: u64,
        rel: &str,
        session: Arc<DocumentSession>,
        text: String,
        initial_meta: (DocumentIssue, String, Option<String>, bool),
        headings: Vec<HeadingItem>,
        packed_runs: &[u8],
        prepared: crate::reading::PreparedReadingNote,
        content_width: f64,
    ) {
        let (initial_issue, initial_message, initial_read_only, initial_dirty) = initial_meta;
        let is_standalone = self.is_standalone();
        let (
            services,
            vault_root,
            vault_handle,
            file_kind,
            syntax_language,
            current_path,
            inherit_close_lock,
        ) = {
            let st = self.state.borrow();
            let tab = st.tab_by_identity(tab_id, vault_open_gen, None);
            let root = tab
                .map(|t| t.vault_root.clone())
                .filter(|r| !r.is_empty())
                .or_else(|| st.vault_root());
            let kind = tab
                .map(|t| t.file_kind)
                .unwrap_or_else(|| crate::core::session_file_kind(&session));
            let lang = tab.and_then(|t| t.syntax_language);
            let cur_path = tab
                .map(|t| t.path.clone())
                .unwrap_or_else(|| rel.to_string());
            (
                st.services.clone(),
                root,
                st.vault_handle(),
                kind,
                lang,
                cur_path,
                st.close_gate_blocks_new_tabs,
            )
        };
        if current_path != rel {
            let _ = session.relocate(current_path.clone());
        }
        let rel = current_path.as_str();
        let (Some(services), Some(vault_root)) = (services, vault_root) else {
            return;
        };
        if !is_standalone && vault_handle.is_none() {
            return;
        }

        let mut env = self.make_reading_env(
            rel,
            vault_root.clone(),
            Arc::clone(&services.core),
            vault_handle,
            Arc::clone(&services.diagram_engine),
            Arc::clone(&services.math_service),
        );
        env.content_width = content_width;
        let shared_path = Rc::clone(&env.shared_note_path);
        let (on_collapse, on_scene_updated) =
            self.make_diagram_state_callbacks(&shared_path, vault_root, Arc::clone(&services.core));
        let surface = build_reading_surface(&prepared, &env, on_collapse, on_scene_updated);

        let revision = prepared.revision;
        let (
            edit_view,
            edit_buffer,
            edit_state,
            reading_slot,
            live_preview,
            live_preview_blocks,
            source_mode,
        ) = {
            let st = self.state.borrow();
            let Some(tab) = st.tab_by_identity(tab_id, vault_open_gen, None) else {
                return;
            };
            (
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.edit_state.clone(),
                tab.reading_slot.clone(),
                tab.live_preview.clone(),
                tab.live_preview_blocks.clone(),
                tab.source_mode,
            )
        };
        let mut host_cbs =
            make_live_block_host_callbacks(self, &shared_path, &env.vault_root, &services.core);
        host_cbs.on_open_uri = Some(Rc::clone(&env.callbacks.on_open_external));
        live_preview_blocks.set_host_callbacks(host_cbs);
        let mut edit_blocks_payload =
            extract_edit_preview_from_reading(&prepared, &env, content_width);
        let edit_inline_math = std::mem::take(&mut edit_blocks_payload.inline_math);
        {
            let mut edit = edit_state.borrow_mut();
            edit.suppress = true;
            edit.session_bound = true;
            if inherit_close_lock {
                edit.close_inflight = true;
            }
            edit.file_kind = file_kind;
            edit.syntax_language = syntax_language;
            edit.set_text(text.clone());
            edit.revision = revision;
            edit.dirty = initial_dirty;
            edit.read_only_reason = initial_read_only.clone();
            if initial_issue == DocumentIssue::Recovery {
                edit.issue = Some(DocumentIssue::Recovery);
                edit.message = initial_message;
            } else if let Some(reason) = initial_read_only {
                edit.issue = Some(DocumentIssue::SaveFailed);
                edit.message = reason;
            } else if initial_issue == DocumentIssue::None {
                edit.issue = None;
                edit.message.clear();
            } else {
                edit.issue = Some(initial_issue);
                edit.message = initial_message;
            }
        }
        let detach_for_load = text.chars().count() > 262_144;
        if detach_for_load {
            edit_view.set_buffer(None::<&gtk4::TextBuffer>);
        }
        edit_buffer.set_text(&text);
        let mut applied_runs = Vec::new();
        let load_style_micros = apply_edit_buffer_styles_for_kind(
            file_kind,
            syntax_language,
            &edit_buffer,
            &text,
            packed_runs,
            &mut applied_runs,
        );
        if detach_for_load {
            edit_view.set_buffer(Some(&edit_buffer));
        }
        let enable_live = file_kind == FileKind::Markdown && !source_mode;
        if enable_live {
            live_preview.set_inline_math(edit_inline_math);
            live_preview.set_runs(&applied_runs);
        } else {
            live_preview.clear_inline_math();
            live_preview.set_runs(&[]);
        }
        live_preview.set_enabled(enable_live);
        if enable_live {
            live_preview_blocks.apply_prepared_blocks(edit_blocks_payload);
        }
        {
            let mut edit = edit_state.borrow_mut();
            edit.suppress = false;
            edit.last_applied_runs = applied_runs;
            edit.load_style_micros = load_style_micros;
            edit.last_style_micros = load_style_micros;
        }
        clear_box(&reading_slot);
        reading_slot.append(&surface.root);
        let default_edit = services.config.snapshot().default_view == "editing";
        let (has_pending_nav, viewport, old, edit_launch) = {
            let mut st = self.state.borrow_mut();
            let view_override = if st.initial_tab_views_open_gen == vault_open_gen {
                st.initial_tab_views.remove(rel)
            } else {
                None
            };
            st.restoring_expected_tabs.remove(rel);
            if st.suppressing_session_save && st.restoring_expected_tabs.is_empty() {
                st.suppressing_session_save = false;
            }
            let want_edit = if is_standalone {
                true
            } else {
                match view_override.as_deref() {
                    Some("editing") => true,
                    Some("reading") => false,
                    _ => default_edit,
                }
            };
            let Some(tab) = st.tab_by_identity_mut(tab_id, vault_open_gen, None) else {
                surface.teardown();
                return;
            };
            let old_reading = tab.reading.replace(surface);
            let old_diagrams = std::mem::replace(&mut tab.prepared_diagrams, prepared.diagrams);
            tab.layout_width = content_width;
            tab.reading_generation = tab.reading_generation.wrapping_add(1);
            tab.reading_revision = revision;
            tab.last_styled_revision = Some(revision);
            tab.plain_text_tags_applied = file_kind == FileKind::PlainText;
            tab.text = text;
            tab.headings = headings;
            tab.session = Some(session);
            tab.source_loaded = true;
            tab.reading_loaded = true;
            if want_edit {
                tab.editing = true;
                tab.edit_scroll_gen = tab.edit_scroll_gen.wrapping_add(1);
            } else if tab.source_mode {
                tab.content_stack.set_visible_child_name("edit");
                tab.edit_view.set_cursor_visible(false);
            }
            (
                tab.pending_nav.is_some(),
                tab.reading_viewport.clone(),
                (old_reading, old_diagrams),
                if want_edit {
                    Some((
                        tab.content_stack.clone(),
                        tab.edit_host.clone(),
                        tab.edit_scrolled.clone(),
                        tab.edit_buffer.clone(),
                        tab.live_preview_blocks.clone(),
                        tab.edit_scroll_gen,
                    ))
                } else {
                    None
                },
            )
        };
        if let Some((stack, host, edit_scrolled, edit_buffer, blocks, scroll_gen)) = edit_launch {
            let sync_w = if host.width() > 0 {
                host.width()
            } else if viewport.width() > 0 {
                viewport.width()
            } else {
                self.reading_viewport_width_hint(Some(rel))
            };
            host.sync_margins_for_width(sync_w);
            stack.set_visible_child_name("edit");
            blocks.schedule_reposition();
            self.sync_active_tab_ui();
            if !has_pending_nav {
                let _ = (&edit_buffer, &edit_scrolled);
                crate::window::mode_anchor::launch_edit_anchor_sync(
                    self,
                    rel,
                    crate::window::mode_anchor::ModeSwitchAnchor::TOP,
                    scroll_gen,
                    false,
                    8,
                );
            }
        }
        if let Some(old_reading) = old.0 {
            old_reading.teardown();
        }
        drop(old.1);

        let alloc_w = viewport.last_allocated_width();
        if alloc_w > 0 {
            let clamped = f64::from(alloc_w);
            let needs_relayout = clamped < content_width || (clamped - content_width).abs() >= 16.0;
            viewport.set_settled_width(alloc_w);
            if needs_relayout {
                self.relayout_reading_width(rel, clamped);
            }
        }

        self.bind_edit_sync(rel);
        self.start_checkpoint_timer(rel);
        self.update_disk_stamp(rel);
        self.update_tab_notice(rel);
        self.update_tab_title(rel);
        self.sync_format_toolbar_for_tab(rel, true);
        self.persist_window_session();

        if has_pending_nav {
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                let Some(win) = weak.upgrade() else { return };
                let target = win
                    .state
                    .borrow_mut()
                    .tab_by_identity_mut(tab_id, vault_open_gen, None)
                    .and_then(|tab| {
                        tab.pending_nav
                            .take()
                            .map(|target| (tab.path.clone(), target))
                    });
                if let Some((path, target)) = target {
                    win.navigate_note(&path, target);
                }
            });
        }
    }
}
