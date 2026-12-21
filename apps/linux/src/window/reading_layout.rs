// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 阅读表面重排、真宽度校正、双链解析及阅读/编辑模式切换。

use crate::knowledge::clear_box;
use crate::platform::{READING_COLUMN_MAX_WIDTH, effective_reading_column_width};
use crate::reading::{
    PrepareReadingRequest, ReadingEnv, build_reading_surface, prepare_reading_note_bg,
};
use crate::render::embed::EmbedCallbacks;
use crate::render::math::MathRenderService;
use crate::window::commands::WindowCommand;
use crate::window::mode_anchor::{
    ModeSwitchAnchor, capture_edit_anchor, capture_reading_anchor, launch_edit_anchor_sync,
    restore_reading_anchor_now_or_settle,
};
use crate::window::outline::schedule_reading_scroll_restore;
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DiagramEngine, VaultHandle, WorkspaceCore};
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub type DiagramCollapseHandler = Rc<dyn Fn(u32, Vec<String>, hortus_ffi::SceneData)>;
pub type DiagramSceneHandler = Rc<dyn Fn(u32, hortus_ffi::SceneData)>;

#[derive(Clone, Copy, Debug)]
pub enum ReadingScrollTarget {
    Fraction(f64),
    Anchor(ModeSwitchAnchor),
}

impl WindowInner {
    /// 统一构造阅读态与编辑态块级图表共享的状态回写回调，
    /// 并将 `WorkspaceCore::remember_diagram` 异步下沉至 `gio::spawn_blocking`，消除主线程同步写库。
    pub fn make_diagram_state_callbacks(
        self: &Rc<Self>,
        shared_path: &Rc<RefCell<String>>,
        vault_root: String,
        core: Arc<WorkspaceCore>,
    ) -> (DiagramCollapseHandler, DiagramSceneHandler) {
        let weak_collapse = Rc::downgrade(self);
        let path_collapse = Rc::clone(shared_path);
        let is_standalone = self.is_standalone();
        let on_collapse: DiagramCollapseHandler = Rc::new(move |ordinal, collapsed, new_scene| {
            let rel_now = path_collapse.borrow().clone();
            if !is_standalone {
                let core_bg = Arc::clone(&core);
                let vault_bg = vault_root.clone();
                let rel_bg = rel_now.clone();
                let collapsed_bg = collapsed.clone();
                gio::spawn_blocking(move || {
                    let _ = core_bg.remember_diagram(vault_bg, rel_bg, ordinal, collapsed_bg);
                });
            }
            if let Some(win) = weak_collapse.upgrade()
                && let Some(tab) = win.state.borrow_mut().tabs.get_mut(&rel_now)
                && let Some(item) = tab
                    .prepared_diagrams
                    .iter_mut()
                    .find(|d| d.ordinal == ordinal)
            {
                item.collapsed = collapsed;
                item.previous = new_scene.previous.clone();
                item.scene = Some(new_scene);
            }
        });
        let weak_scene = Rc::downgrade(self);
        let path_scene = Rc::clone(shared_path);
        let on_scene_updated: DiagramSceneHandler = Rc::new(move |ordinal, new_scene| {
            let rel_now = path_scene.borrow().clone();
            if let Some(win) = weak_scene.upgrade()
                && let Some(tab) = win.state.borrow_mut().tabs.get_mut(&rel_now)
                && let Some(item) = tab
                    .prepared_diagrams
                    .iter_mut()
                    .find(|d| d.ordinal == ordinal)
            {
                item.previous = new_scene.previous.clone();
                item.scene = Some(new_scene);
            }
        });
        (on_collapse, on_scene_updated)
    }

    pub fn make_reading_env(
        self: &Rc<Self>,
        note_path: &str,
        vault_root: String,
        core: Arc<WorkspaceCore>,
        handle: Option<Arc<VaultHandle>>,
        diagram_engine: Arc<DiagramEngine>,
        math_service: Arc<MathRenderService>,
    ) -> ReadingEnv {
        let shared_path = self
            .state
            .borrow()
            .tabs
            .get(note_path)
            .map(|tab| Rc::clone(&tab.shared_path))
            .unwrap_or_else(|| Rc::new(RefCell::new(note_path.to_string())));
        let shared_open = Rc::clone(&shared_path);
        let weak_open = Rc::downgrade(self);
        let weak_ext = Rc::downgrade(self);
        let weak_tag = Rc::downgrade(self);
        let weak_exp = Rc::downgrade(self);
        let weak_focus = Rc::downgrade(self);
        let weak_dbl = Rc::downgrade(self);
        let weak_tag2 = Rc::downgrade(self);

        let callbacks = EmbedCallbacks {
            on_open_note: Rc::new(move |target, heading| {
                if let Some(win) = weak_open.upgrade() {
                    let src = shared_open.borrow().clone();
                    win.send_command(WindowCommand::ResolveWikilink {
                        source_note: src,
                        raw_target: target,
                        heading,
                    });
                }
            }),
            on_open_external: Rc::new(move |url| {
                if let Some(win) = weak_ext.upgrade()
                    && (url.starts_with("http://") || url.starts_with("https://"))
                {
                    let launcher = gtk4::UriLauncher::new(&url);
                    launcher.launch(Some(&win.window), gio::Cancellable::NONE, |_| {});
                }
            }),
            on_open_tag: Rc::new(move |tag| {
                if let Some(win) = weak_tag.upgrade() {
                    win.send_command(WindowCommand::OpenTagFromReading(tag));
                }
            }),
            on_export_diagram: Rc::new(move |kind, meta| {
                if let Some(win) = weak_exp.upgrade() {
                    win.prompt_and_export_diagram(kind, meta);
                }
            }),
            on_open_focus: Rc::new(move |target_note, ordinal| {
                if let Some(win) = weak_focus.upgrade() {
                    win.send_command(WindowCommand::OpenFocus {
                        note_path: target_note,
                        ordinal,
                    });
                }
            }),
        };

        let scrolled = self
            .state
            .borrow()
            .tabs
            .get(note_path)
            .map(|tab| tab.reading_scrolled.clone());
        let font_size = self
            .state
            .borrow()
            .services
            .as_ref()
            .map(|s| s.config.snapshot().font_size)
            .unwrap_or(15.0);
        let is_mmd = self
            .state
            .borrow()
            .tabs
            .get(note_path)
            .map(|t| t.is_mmd())
            .unwrap_or_else(|| crate::core::is_mmd_path(note_path));
        ReadingEnv {
            note_path: note_path.to_string(),
            shared_note_path: shared_path,
            vault_root,
            core,
            handle,
            diagram_engine,
            math_service,
            font_size,
            content_width: self.reading_content_width_for(is_mmd),
            ancestors: vec![note_path.to_string()],
            parent_window: Some(self.window.clone().upcast()),
            scrolled,
            callbacks,
            on_double_click: Some(Rc::new(move |req| {
                let weak = weak_dbl.clone();
                glib::idle_add_local_once(move || {
                    if let Some(win) = weak.upgrade() {
                        win.send_command(WindowCommand::ReadingDoubleClick(req));
                    }
                });
            })),
            on_open_tag: Rc::new(move |tag| {
                if let Some(win) = weak_tag2.upgrade() {
                    win.send_command(WindowCommand::OpenTagFromReading(tag));
                }
            }),
        }
    }

    pub fn open_note_or_resolve(
        self: &Rc<Self>,
        source_note: &str,
        raw_target: &str,
        heading: Option<String>,
    ) {
        if self.is_standalone() {
            return;
        }
        let trimmed_target = raw_target.trim();
        let has_path_hint =
            raw_target.contains('/') || crate::core::is_supported_file_name(trimmed_target);
        if has_path_hint {
            let known = self
                .state
                .borrow()
                .vault_handle()
                .and_then(|handle| handle.read_note(raw_target.to_string()).ok())
                .is_some();
            if known {
                self.open_note_at(raw_target, heading);
                return;
            }
        }
        let resolved = self
            .state
            .borrow()
            .vault_handle()
            .map(|handle| handle.resolve_link(source_note.to_string(), raw_target.to_string()));
        if let Some(resolved) = resolved {
            if let Some(path) = resolved.resolved_path {
                self.open_note_at(&path, heading);
            } else if resolved.candidates.len() > 1 {
                self.show_toast(&crate::i18n::fmt2(
                    crate::i18n::Key::ToastAmbiguousLink,
                    raw_target,
                    resolved.candidates.len(),
                ));
            } else {
                self.show_toast(&crate::i18n::fmt1(
                    crate::i18n::Key::ToastMissingLink,
                    raw_target,
                ));
            }
        } else {
            self.open_note_at(raw_target, heading);
        }
    }

    pub fn refresh_all_reading_tabs(self: &Rc<Self>) {
        if let Some(folder) = &self.folder {
            folder.terminal_host.apply_theme();
        }
        let theme_ctx = crate::platform::style::ThemeContext::current();
        let dark = theme_ctx.is_dark;
        let targets: Vec<(String, Option<ReadingScrollTarget>)> = {
            #[cfg(feature = "automation")]
            let st = self.state.borrow_mut();
            #[cfg(not(feature = "automation"))]
            let st = self.state.borrow();
            #[cfg(feature = "automation")]
            let mut st = st;
            #[cfg(feature = "automation")]
            {
                st.theme_refreshes = st.theme_refreshes.saturating_add(1);
            }
            for tab in st.tabs.values() {
                crate::platform::style::apply_tag_table_theme(&tab.edit_buffer.tag_table(), dark);
                tab.live_preview.queue_draw();
                tab.live_preview_blocks.apply_theme(theme_ctx);
                if let Some(ref reading) = tab.reading {
                    reading.apply_code_theme(theme_ctx);
                    for (_, buf) in reading.text_views() {
                        crate::platform::style::apply_tag_table_theme(&buf.tag_table(), dark);
                    }
                }
            }
            st.tabs
                .iter()
                .map(|(p, tab)| {
                    let restore = if !tab.editing && !tab.source_mode {
                        tab.reading
                            .as_ref()
                            .map(|r| ReadingScrollTarget::Anchor(r.capture_anchor()))
                    } else {
                        None
                    };
                    (p.clone(), restore)
                })
                .collect()
        };
        for (p, target) in targets {
            self.refresh_reading_tab(&p, target);
        }
        self.focus.refresh_theme();
        if let Some(folder) = &self.folder {
            folder.search_panel.refresh_theme();
        }
        if let Some(folder) = &self.folder {
            folder.tags_panel.refresh_theme();
        }
    }

    pub fn refresh_reading_tab(
        self: &Rc<Self>,
        note_path: &str,
        restore_scroll: Option<ReadingScrollTarget>,
    ) {
        let is_standalone = self.is_standalone();
        let (tab_id, vault_open_gen, session, generation, reading_viewport, is_mmd, tab_root) = {
            let mut st = self.state.borrow_mut();
            let open_gen = st.vault_open_gen;
            let Some(tab) = st.tabs.get_mut(note_path) else {
                return;
            };
            tab.reading_generation = tab.reading_generation.wrapping_add(1);
            (
                tab.tab_id,
                open_gen,
                tab.session.clone(),
                tab.reading_generation,
                tab.reading_viewport.clone(),
                tab.is_mmd(),
                tab.vault_root.clone(),
            )
        };
        reading_viewport.set_max_content_width((!is_mmd).then_some(READING_COLUMN_MAX_WIDTH));
        let (services, vault_root, vault_handle) = {
            let st = self.state.borrow();
            let root = if !tab_root.is_empty() {
                Some(tab_root)
            } else {
                st.vault_root()
            };
            (st.services.clone(), root, st.vault_handle())
        };
        let (Some(services), Some(vault_root), Some(session)) = (services, vault_root, session)
        else {
            return;
        };

        let content_width = self.reading_content_width_for(is_mmd);
        let font_size = services.config.snapshot().font_size;
        let dark = adw::StyleManager::default().is_dark();
        let main_thread = std::thread::current().id();
        let weak = Rc::downgrade(self);
        let rel = note_path.to_string();
        let session_id = Arc::clone(&session);
        let core_bg = Arc::clone(&services.core);
        let diag_bg = Arc::clone(&services.diagram_engine);
        let math_bg = Arc::clone(&services.math_service);

        glib::MainContext::default().spawn_local(async move {
            let rel_bg = rel.clone();
            let vault_bg = vault_root.clone();
            let res = gio::spawn_blocking(move || {
                prepare_reading_note_bg(&PrepareReadingRequest {
                    note_path: rel_bg,
                    vault_root: vault_bg,
                    session,
                    core: core_bg,
                    handle: vault_handle,
                    diagram_engine: diag_bg,
                    math_service: math_bg,
                    content_width,
                    font_size,
                    dark,
                    main_thread,
                })
            })
            .await;

            let Some(win) = weak.upgrade() else { return };
            if let Ok(Ok(prepared)) = res {
                let Some((rel_now, shared_path)) = win
                    .state
                    .borrow()
                    .tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                    .filter(|tab| tab.reading_generation == generation)
                    .map(|tab| (tab.path.clone(), Rc::clone(&tab.shared_path)))
                else {
                    return;
                };
                let handle = win.state.borrow().vault_handle();
                if !is_standalone && handle.is_none() {
                    return;
                }
                let env = win.make_reading_env(
                    &rel_now,
                    vault_root.clone(),
                    Arc::clone(&services.core),
                    handle,
                    Arc::clone(&services.diagram_engine),
                    Arc::clone(&services.math_service),
                );
                let (on_collapse, on_scene_updated) = win.make_diagram_state_callbacks(
                    &shared_path,
                    vault_root,
                    Arc::clone(&services.core),
                );
                let surface = build_reading_surface(&prepared, &env, on_collapse, on_scene_updated);
                let Some((rel_latest, reading_slot)) = win
                    .state
                    .borrow()
                    .tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                    .filter(|tab| tab.reading_generation == generation)
                    .map(|tab| (tab.path.clone(), tab.reading_slot.clone()))
                else {
                    return;
                };
                clear_box(&reading_slot);
                reading_slot.append(&surface.root);
                let updated_headings = prepared.headings.clone();
                let mut edit_blocks_payload =
                    crate::editor::live_preview_blocks_sync::extract_edit_preview_from_reading(
                        &prepared,
                        &env,
                        content_width,
                    );
                let (
                    find_bar,
                    editing_now,
                    source_mode_now,
                    live_preview,
                    live_blocks,
                    edit_rev_matches,
                    old,
                ) = {
                    let mut st = win.state.borrow_mut();
                    let Some(tab) =
                        st.tab_by_identity_mut(tab_id, vault_open_gen, Some(&session_id))
                    else {
                        return;
                    };
                    let old_reading = tab.reading.replace(surface.clone());
                    let old_diagrams =
                        std::mem::replace(&mut tab.prepared_diagrams, prepared.diagrams);
                    tab.reading_loaded = true;
                    tab.reading_revision = prepared.revision;
                    if !tab.editing {
                        tab.text = prepared.source_text;
                        tab.headings = updated_headings.clone();
                    }
                    tab.layout_width = content_width;
                    tab.surface_rebuilds = tab.surface_rebuilds.saturating_add(1);
                    let alloc_w = tab.reading_viewport.last_allocated_width();
                    if alloc_w > 240 {
                        tab.reading_viewport.set_settled_width(alloc_w);
                    }
                    let rev_ok = tab.edit_state.borrow().revision == prepared.revision;
                    (
                        tab.find.clone(),
                        tab.editing,
                        tab.source_mode,
                        tab.live_preview.clone(),
                        tab.live_preview_blocks.clone(),
                        rev_ok,
                        (old_reading, old_diagrams),
                    )
                };
                if edit_rev_matches && live_preview.is_enabled() {
                    live_preview
                        .set_inline_math(std::mem::take(&mut edit_blocks_payload.inline_math));
                    live_blocks.apply_prepared_blocks(edit_blocks_payload);
                }
                drop(old);
                if !editing_now
                    && !source_mode_now
                    && (find_bar.is_open() || find_bar.has_targets())
                {
                    find_bar.bind_reading(&surface);
                    find_bar.recompute_if_open();
                }
                if !editing_now && win.active_tab_path().as_deref() == Some(rel_latest.as_str()) {
                    win.render_outline(&rel_latest, &updated_headings);
                }
                if !editing_now
                    && !source_mode_now
                    && let Some(target) = restore_scroll
                {
                    let expected_token = surface.scroll_token();
                    schedule_reading_scroll_restore(
                        Rc::downgrade(&win),
                        tab_id,
                        vault_open_gen,
                        surface.surface_id(),
                        target,
                        expected_token,
                        0.0,
                        0,
                        12,
                    );
                }
            }
        });
    }

    pub fn reading_viewport_width_hint(&self) -> i32 {
        let tab_view_width = self.tab_view.width();
        if tab_view_width > 160 {
            return tab_view_width;
        }
        let window_w = f64::from(
            self.window
                .width()
                .max(self.window.default_width())
                .max(720),
        );
        let mut content = window_w;
        if self.left_split.shows_sidebar() && !self.left_split.is_collapsed() {
            content -= self.current_sidebar_width(crate::core::PanelRegion::Left);
        }
        if self.right_split.shows_sidebar() && !self.right_split.is_collapsed() {
            content -= self.current_sidebar_width(crate::core::PanelRegion::Right);
        }
        content.round().max(260.0) as i32
    }

    pub fn reading_content_width_for(&self, is_mmd: bool) -> f64 {
        let max_w = (!is_mmd).then_some(READING_COLUMN_MAX_WIDTH);
        let viewport_alloc = self
            .active_tab_path()
            .and_then(|path| {
                let st = self.state.borrow();
                st.tabs
                    .get(&path)
                    .filter(|tab| tab.is_mmd() == is_mmd)
                    .map(|tab| tab.reading_viewport.last_allocated_width())
            })
            .unwrap_or(0);
        if viewport_alloc > 240 {
            return f64::from(viewport_alloc).max(260.0);
        }
        let vp_w = self.reading_viewport_width_hint();
        let (col_w, _) = effective_reading_column_width(vp_w, max_w);
        f64::from(col_w).max(260.0)
    }

    pub fn relayout_reading_width(&self, note_path: &str, target_width: f64) {
        let reading = {
            let mut st = self.state.borrow_mut();
            let Some(tab) = st.tabs.get_mut(note_path) else {
                return;
            };
            if !tab.reading_loaded {
                return;
            }
            tab.layout_width = target_width;
            tab.in_place_relayouts = tab.in_place_relayouts.saturating_add(1);
            tab.reading.clone()
        };
        if let Some(surface) = reading {
            surface.relayout_to_width(target_width);
        }
    }

    pub fn apply_relayout_width(self: &Rc<Self>, avail_w: i32) {
        let Some(path) = self.active_tab_path() else {
            return;
        };
        let target = f64::from(avail_w).max(260.0);
        let (loaded, using_edit_surface, current, viewport) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(&path) else {
                return;
            };
            (
                tab.reading_loaded,
                tab.editing || tab.source_mode,
                tab.layout_width,
                tab.reading_viewport.clone(),
            )
        };
        if !loaded || using_edit_surface {
            return;
        }
        let first_settle = viewport.settled_width() == 0;
        if first_settle {
            viewport.set_settled_width(avail_w);
        }
        if current > 0.0 && (target - current).abs() < 16.0 && !(first_settle && target < current) {
            return;
        }
        self.relayout_reading_width(&path, target);
    }

    pub fn check_active_tab_width_alignment(self: &Rc<Self>) {
        let Some(path) = self.active_tab_path() else {
            return;
        };
        let (loaded, using_edit_surface, current, alloc_w, viewport) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(&path) else {
                return;
            };
            (
                tab.reading_loaded,
                tab.editing || tab.source_mode,
                tab.layout_width,
                tab.reading_viewport.last_allocated_width(),
                tab.reading_viewport.clone(),
            )
        };
        if !loaded || using_edit_surface || alloc_w <= 240 {
            return;
        }
        let target = f64::from(alloc_w).max(260.0);
        if current > 0.0 && (target - current).abs() >= 16.0 {
            viewport.mark_reflowed_width(alloc_w);
            self.relayout_reading_width(&path, target);
        }
    }

    pub fn copy_active_note_plain_text(&self) {
        let Some(path) = self.active_tab_path() else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastNoNoteOpen));
            return;
        };
        let text = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(&path) else {
                return;
            };
            if !tab.editing
                && !tab.source_mode
                && let Some(ref surface) = tab.reading
            {
                let plain = surface.plain_text();
                if !plain.is_empty() {
                    plain
                } else {
                    tab.edit_state.borrow().text.clone()
                }
            } else {
                tab.edit_state.borrow().text.clone()
            }
        };
        if let Some(display) = gtk4::gdk::Display::default() {
            display.clipboard().set_text(&text);
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastCopiedPlainText));
        }
    }

    #[cfg(feature = "automation")]
    pub fn toggle_active_tab_edit_mode(self: &Rc<Self>) {
        self.switch_edit_mode();
    }

    pub fn switch_edit_mode(self: &Rc<Self>) {
        let Some(path) = self.active_tab_path() else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastNoNoteOpen));
            return;
        };
        let (active_inline_blocks, active_lp, is_source_mode) = {
            let st = self.state.borrow();
            st.tabs
                .get(&path)
                .map(|t| {
                    let blk = (t.editing && t.live_preview_blocks.is_inline_editing())
                        .then(|| t.live_preview_blocks.clone());
                    (blk, Some(t.live_preview.clone()), t.source_mode)
                })
                .unwrap_or((None, None, false))
        };
        if let Some(lp) = active_lp {
            lp.reset_preedit();
        }
        if let Some(blk) = active_inline_blocks {
            blk.commit_and_close_inline_editors(false);
        }

        // 源码模式下 `editing` 与 `source_mode` 正交：在原 `edit_view` 上原位解锁/锁定编辑，保持滚动位置不变。
        if is_source_mode {
            let (
                tab_id,
                vault_open_gen,
                new_editing,
                locked,
                should_save_dirty,
                scroll_gen,
                saved_vadj,
                edit_view,
                edit_buffer,
                edit_scrolled,
                content_stack,
                find,
            ) = {
                let mut st = self.state.borrow_mut();
                let open_gen = st.vault_open_gen;
                let Some(tab) = st.tabs.get_mut(&path) else {
                    return;
                };
                tab.mode_anchor.cancel();
                let vadj_val = tab.edit_scrolled.vadjustment().value();
                let (locked, should_save_dirty) = if tab.editing {
                    let mut edit = tab.edit_state.borrow_mut();
                    if let Some(src) = edit.autosave_source.take() {
                        src.remove();
                    }
                    edit.autosave_gen = edit.autosave_gen.wrapping_add(1);
                    let text_now = edit.text.clone();
                    let is_locked = edit.is_edit_locked();
                    let dirty_now = edit.dirty && !is_locked && edit.read_only_reason.is_none();
                    drop(edit);
                    tab.text = text_now;
                    (is_locked, dirty_now)
                } else {
                    (tab.edit_state.borrow().is_edit_locked(), false)
                };
                tab.editing = !tab.editing;
                tab.edit_scroll_gen = tab.edit_scroll_gen.wrapping_add(1);
                (
                    tab.tab_id,
                    open_gen,
                    tab.editing,
                    locked,
                    should_save_dirty,
                    tab.edit_scroll_gen,
                    vadj_val,
                    tab.edit_view.clone(),
                    tab.edit_buffer.clone(),
                    tab.edit_scrolled.clone(),
                    tab.content_stack.clone(),
                    tab.find.clone(),
                )
            };
            content_stack.set_visible_child_name("edit");
            if new_editing {
                edit_view.set_editable(!locked);
                edit_view.set_cursor_visible(true);
                if !edit_buffer.has_selection() {
                    let vis = edit_view.visible_rect();
                    let cur_it = edit_buffer.iter_at_mark(&edit_buffer.get_insert());
                    let cur_loc = edit_view.iter_location(&cur_it);
                    if cur_loc.y() < vis.y() || cur_loc.y() >= vis.y() + vis.height().max(1) {
                        let top_by =
                            (saved_vadj - f64::from(edit_view.top_margin())).max(0.0) as i32;
                        let (top_it, _) = edit_view.line_at_y(top_by);
                        edit_buffer.place_cursor(&top_it);
                    }
                }
                if find.is_open() || find.has_targets() {
                    find.bind(&edit_view, &edit_buffer, edit_view.is_editable());
                    find.recompute_if_open();
                }
                self.sync_active_tab_ui();
                edit_view.grab_focus();
            } else {
                edit_view.set_editable(false);
                edit_view.set_cursor_visible(false);
                if find.is_open() || find.has_targets() {
                    find.bind(&edit_view, &edit_buffer, false);
                    find.recompute_if_open();
                }
                self.sync_active_tab_ui();
                if should_save_dirty {
                    self.request_save(&path, hortus_ffi::SaveChoice::Normal, false);
                }
            }
            let restore_scroll = |scrolled: &gtk4::ScrolledWindow, target: f64| {
                let adj = scrolled.vadjustment();
                let max_y = (adj.upper() - adj.page_size()).max(0.0);
                adj.set_value(target.clamp(0.0, max_y));
            };
            restore_scroll(&edit_scrolled, saved_vadj);
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                let Some(win) = weak.upgrade() else { return };
                let scrolled = {
                    let st = win.state.borrow();
                    st.tab_by_identity(tab_id, vault_open_gen, None)
                        .filter(|t| t.edit_scroll_gen == scroll_gen)
                        .map(|t| t.edit_scrolled.clone())
                };
                if let Some(sc) = scrolled {
                    let adj = sc.vadjustment();
                    let max_y = (adj.upper() - adj.page_size()).max(0.0);
                    adj.set_value(saved_vadj.clamp(0.0, max_y));
                }
            });
            self.sync_active_outline_highlight();
            self.persist_window_session();
            return;
        }
        let (
            new_editing,
            needs_reading_refresh,
            anchor,
            scroll_gen,
            edit_view,
            edit_buffer,
            content_stack,
            edit_host,
            vp_w,
            find,
            reading,
        ) = {
            let mut st = self.state.borrow_mut();
            let Some(tab) = st.tabs.get_mut(&path) else {
                return;
            };
            let (target_anchor, needs_refresh) = if !tab.editing {
                let anchor = tab
                    .reading
                    .as_ref()
                    .map(capture_reading_anchor)
                    .unwrap_or(ModeSwitchAnchor::TOP);
                (anchor, false)
            } else {
                tab.mode_anchor.cancel();
                let edit = tab.edit_state.borrow();
                let anchor = capture_edit_anchor(
                    &tab.edit_view,
                    &tab.edit_buffer,
                    &tab.edit_scrolled,
                    &tab.live_preview_blocks,
                    &edit.text,
                );
                let edit_text = edit.text.clone();
                let edit_rev = edit.revision;
                drop(edit);
                tab.text = edit_text;
                let dirty_rev = edit_rev != tab.reading_revision || !tab.reading_loaded;
                (anchor, dirty_rev)
            };
            tab.editing = !tab.editing;
            tab.edit_scroll_gen = tab.edit_scroll_gen.wrapping_add(1);
            (
                tab.editing,
                needs_refresh,
                target_anchor,
                tab.edit_scroll_gen,
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.content_stack.clone(),
                tab.edit_host.clone(),
                tab.reading_viewport.width(),
                tab.find.clone(),
                tab.reading.clone(),
            )
        };
        if new_editing {
            let sync_w = if edit_host.width() > 0 {
                edit_host.width()
            } else if vp_w > 0 {
                vp_w
            } else {
                self.reading_viewport_width_hint()
            };
            edit_host.sync_margins_for_width(sync_w);
        }
        content_stack.set_visible_child_name(if new_editing { "edit" } else { "reading" });
        if new_editing && let Some(tab) = self.state.borrow().tabs.get(&path) {
            tab.live_preview_blocks.schedule_reposition();
        }
        if find.is_open() || find.has_targets() {
            if new_editing {
                find.bind(&edit_view, &edit_buffer, edit_view.is_editable());
                find.recompute_if_open();
            } else if !needs_reading_refresh && let Some(ref surface) = reading {
                find.bind_reading(surface);
                find.recompute_if_open();
            } else {
                find.unbind_and_clear();
            }
        }
        self.sync_active_tab_ui();
        if !new_editing {
            if needs_reading_refresh {
                self.refresh_reading_tab(&path, Some(ReadingScrollTarget::Anchor(anchor)));
            } else {
                self.check_active_tab_width_alignment();
                if let Some(surface) = reading {
                    surface.content_box.queue_resize();
                    restore_reading_anchor_now_or_settle(self, &path, &surface, anchor);
                }
            }
        } else {
            launch_edit_anchor_sync(self, &path, anchor, scroll_gen, false, 14);
            edit_view.grab_focus();
        }
        self.sync_active_outline_highlight();
        self.persist_window_session();
    }
}
