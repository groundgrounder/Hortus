// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 窗口层与 `LivePreviewBlocksController` 的异步刷新与弱引用回调桥接。
//! 拆出独立模块以保持 `window/*.rs` 简洁可读且均 <= 800 行。

use crate::editor::live_preview_blocks::{
    LiveBlockHostCallbacks, PrepareEditBlocksRequest, PreparedEditBlocksPayload, accent_rgba_bits,
    extract_edit_blocks_from_reading, prepare_edit_blocks_bg,
};
use crate::platform::style::ThemeContext;
use crate::reading::{PreparedReadingNote, ReadingEnv};
use crate::window::commands::WindowCommand;
use crate::window::reading_layout::is_mmd_path;
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::WorkspaceCore;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// 构造编辑态块级预览所需的宿主弱引用回调（折叠持久化、双链/外链跳转、专注查看、导出与列宽重算）。
pub fn make_live_block_host_callbacks(
    win: &Rc<WindowInner>,
    shared_path: &Rc<RefCell<String>>,
    vault_root: &str,
    core: &Arc<WorkspaceCore>,
) -> LiveBlockHostCallbacks {
    let weak_collapse = Rc::downgrade(win);
    let path_collapse = Rc::clone(shared_path);
    let vault_collapse = vault_root.to_string();
    let core_collapse = Arc::clone(core);

    let weak_scene = Rc::downgrade(win);
    let path_scene = Rc::clone(shared_path);

    let weak_link = Rc::downgrade(win);
    let path_link = Rc::clone(shared_path);

    let weak_uri = Rc::downgrade(win);
    let weak_tag = Rc::downgrade(win);

    let weak_focus = Rc::downgrade(win);
    let path_focus = Rc::clone(shared_path);
    let weak_focus_note = Rc::downgrade(win);

    let weak_export = Rc::downgrade(win);

    let weak_width = Rc::downgrade(win);
    let path_width = Rc::clone(shared_path);

    let parent_win: gtk4::Window = win.window.clone().upcast();

    LiveBlockHostCallbacks {
        parent_window: Some(parent_win.downgrade()),
        on_diagram_collapse: Some(Rc::new(move |ordinal, collapsed, new_scene| {
            let rel_now = path_collapse.borrow().clone();
            let _ = core_collapse.remember_diagram(
                vault_collapse.clone(),
                rel_now.clone(),
                ordinal,
                collapsed.clone(),
            );
            if let Some(w) = weak_collapse.upgrade()
                && let Some(tab) = w.state.borrow_mut().tabs.get_mut(&rel_now)
                && let Some(item) = tab
                    .prepared_diagrams
                    .iter_mut()
                    .find(|d| d.ordinal == ordinal)
            {
                item.collapsed = collapsed;
                item.previous = new_scene.previous.clone();
                item.scene = Some(new_scene);
            }
        })),
        on_diagram_scene_updated: Some(Rc::new(move |ordinal, new_scene| {
            let rel_now = path_scene.borrow().clone();
            if let Some(w) = weak_scene.upgrade()
                && let Some(tab) = w.state.borrow_mut().tabs.get_mut(&rel_now)
                && let Some(item) = tab
                    .prepared_diagrams
                    .iter_mut()
                    .find(|d| d.ordinal == ordinal)
            {
                item.previous = new_scene.previous.clone();
                item.scene = Some(new_scene);
            }
        })),
        on_open_link: Some(Rc::new(move |target, heading| {
            if let Some(w) = weak_link.upgrade() {
                let src = path_link.borrow().clone();
                w.send_command(WindowCommand::ResolveWikilink {
                    source_note: src,
                    raw_target: target,
                    heading,
                });
            }
        })),
        on_open_uri: Some(Rc::new(move |url| {
            if let Some(w) = weak_uri.upgrade()
                && (url.starts_with("http://") || url.starts_with("https://"))
            {
                let launcher = gtk4::UriLauncher::new(&url);
                launcher.launch(Some(&w.window), gio::Cancellable::NONE, |_| {});
            }
        })),
        on_open_tag: Some(Rc::new(move |tag| {
            if let Some(w) = weak_tag.upgrade() {
                w.send_command(WindowCommand::OpenTagFromReading(tag));
            }
        })),
        on_focus_diagram: Some(Rc::new(move |ordinal| {
            if let Some(w) = weak_focus.upgrade() {
                let p = path_focus.borrow().clone();
                w.send_command(WindowCommand::OpenFocus {
                    note_path: p,
                    ordinal,
                });
            }
        })),
        on_open_focus_note: Some(Rc::new(move |target_note, ordinal| {
            if let Some(w) = weak_focus_note.upgrade() {
                w.send_command(WindowCommand::OpenFocus {
                    note_path: target_note,
                    ordinal,
                });
            }
        })),
        on_export_diagram: Some(Rc::new(move |kind, meta| {
            if let Some(w) = weak_export.upgrade() {
                w.prompt_and_export_diagram(kind, meta);
            }
        })),
        on_request_width_refresh: Some(Rc::new(move |_new_w| {
            if let Some(w) = weak_width.upgrade() {
                let p = path_width.borrow().clone();
                refresh_edit_blocks_now(&w, &p);
            }
        })),
    }
}

/// 编辑期间按指定防抖时长（推荐 380ms）调度后台块级实时预览增量刷新。
pub fn schedule_edit_blocks_refresh(win: &Rc<WindowInner>, path: &str, delay_ms: u64) {
    if is_mmd_path(path) {
        return;
    }
    let Some((tab_id, vault_open_gen, session, edit_state, generation)) = ({
        let st = win.state.borrow();
        st.tabs.get(path).and_then(|tab| {
            let session = tab.session.clone()?;
            let edit_state = tab.edit_state.clone();
            let generation = {
                let mut edit = edit_state.borrow_mut();
                if let Some(id) = edit.blocks_refresh_source.take() {
                    id.remove();
                }
                edit.blocks_refresh_gen = edit.blocks_refresh_gen.wrapping_add(1);
                edit.blocks_refresh_gen
            };
            Some((
                tab.tab_id,
                st.vault_open_gen,
                session,
                edit_state,
                generation,
            ))
        })
    }) else {
        return;
    };

    let weak = Rc::downgrade(win);
    let edit_timer = edit_state.clone();
    let session_id = Arc::clone(&session);
    let src = glib::timeout_add_local_once(Duration::from_millis(delay_ms), move || {
        edit_timer.borrow_mut().blocks_refresh_source = None;
        let Some(w) = weak.upgrade() else { return };
        let path_now = {
            let st = w.state.borrow();
            st.tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                .filter(|tab| tab.edit_state.borrow().blocks_refresh_gen == generation)
                .map(|tab| tab.path.clone())
        };
        if let Some(path_now) = path_now {
            refresh_edit_blocks_now(&w, &path_now);
        }
    });
    edit_state.borrow_mut().blocks_refresh_source = Some(src);
}

/// 从已准备好的阅读态笔记直接复用块级预览与行内公式载荷（零重复解析与排版）。
pub fn extract_edit_preview_from_reading(
    prepared: &PreparedReadingNote,
    env: &ReadingEnv,
    content_width: f64,
) -> PreparedEditBlocksPayload {
    extract_edit_blocks_from_reading(
        prepared,
        &env.vault_root,
        &env.core,
        Some(&env.handle),
        &env.diagram_engine,
        &env.math_service,
        content_width,
        env.font_size,
        ThemeContext::current(),
    )
}

/// 立即在后台线程准备当前编辑态块级数据与行内公式，并受 `(tab_id, vault_open_gen, revision, dark, width_bucket)` 世代校验保护。
pub fn refresh_edit_blocks_now(win: &Rc<WindowInner>, path: &str) {
    if is_mmd_path(path) {
        return;
    }
    let Some((
        tab_id,
        vault_open_gen,
        session,
        edit_state,
        live_preview,
        blocks_ctrl,
        vault_root,
        vault_handle,
        services,
        fallback_w,
        generation,
    )) = ({
        let st = win.state.borrow();
        let services = st.services.clone();
        let vault_handle = st.vault_handle();
        let tab_info = st.tabs.get(path).and_then(|tab| {
            let session = tab.session.clone()?;
            let root = if !tab.vault_root.is_empty() {
                tab.vault_root.clone()
            } else {
                st.vault_root()?
            };
            let generation = {
                let mut edit = tab.edit_state.borrow_mut();
                if let Some(id) = edit.blocks_refresh_source.take() {
                    id.remove();
                }
                edit.blocks_refresh_gen = edit.blocks_refresh_gen.wrapping_add(1);
                edit.blocks_refresh_gen
            };
            Some((
                tab.tab_id,
                st.vault_open_gen,
                session,
                tab.edit_state.clone(),
                tab.live_preview.clone(),
                tab.live_preview_blocks.clone(),
                root,
                tab.layout_width.max(640.0),
                generation,
            ))
        });
        services
            .zip(tab_info)
            .map(|(svcs, (tid, vgen, sess, es, lp, bc, root, fw, req_gen))| {
                (tid, vgen, sess, es, lp, bc, root, vault_handle, svcs, fw, req_gen)
            })
    })
    else {
        return;
    };

    let content_width = blocks_ctrl.effective_column_width(fallback_w);
    let font_size = services.config.snapshot().font_size;
    let theme = ThemeContext::current();
    let expected_revision = edit_state.borrow().revision;
    let rel_bg = path.to_string();
    let core_bg = Arc::clone(&services.core);
    let diag_bg = Arc::clone(&services.diagram_engine);
    let math_bg = Arc::clone(&services.math_service);
    let session_id = Arc::clone(&session);
    let weak = Rc::downgrade(win);

    glib::MainContext::default().spawn_local(async move {
        let res = gio::spawn_blocking(move || {
            prepare_edit_blocks_bg(&PrepareEditBlocksRequest {
                note_path: rel_bg,
                vault_root,
                session,
                core: core_bg,
                handle: vault_handle,
                diagram_engine: diag_bg,
                math_service: math_bg,
                content_width,
                font_size,
                dark: theme.is_dark,
                high_contrast: theme.high_contrast,
                accent_rgba_bits: accent_rgba_bits(theme.accent),
            })
        })
        .await;

        let (Some(w), Ok(Ok(mut payload))) = (weak.upgrade(), res) else {
            return;
        };
        let still_valid = {
            let st = w.state.borrow();
            st.tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                .is_some_and(|tab| {
                    let edit = tab.edit_state.borrow();
                    let cur_theme = ThemeContext::current();
                    edit.session_bound
                        && edit.blocks_refresh_gen == generation
                        && edit.revision == payload.revision
                        && payload.revision >= expected_revision
                        && cur_theme.is_dark == payload.dark
                        && cur_theme.high_contrast == payload.high_contrast
                })
        };
        if !still_valid {
            return;
        }
        let inline_math = std::mem::take(&mut payload.inline_math);
        live_preview.set_inline_math(inline_math);
        blocks_ctrl.apply_prepared_blocks(payload);
    });
}
