// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 反向链接面板：`handle.backlinks()` 移至 `gio::spawn_blocking` 异步执行，弱引用解环（C-06）。

use crate::i18n::{Key, fmt1, fmt2, tr};
use crate::knowledge::widgets::{OpenNoteCallback, clear_box, panel_scroll};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{BacklinkInfo, VaultHandle};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
struct BacklinksState {
    handle: Option<Arc<VaultHandle>>,
    path: Option<String>,
    rows: usize,
    updates: u32,
    generation: u64,
    loading: bool,
    dirty: bool,
    on_open: Option<OpenNoteCallback>,
    #[cfg(feature = "automation")]
    row_buttons: Vec<(String, u64, gtk4::Button)>,
}

#[cfg(feature = "automation")]
#[derive(Clone, Debug, Default)]
pub struct BacklinksPanelStats {
    pub path: Option<String>,
    pub rows: usize,
    pub updates: u32,
}

struct BacklinksPanelInner {
    root: gtk4::Box,
    title: gtk4::Label,
    list: gtk4::Box,
    state: RefCell<BacklinksState>,
}

#[derive(Clone)]
pub struct BacklinksPanel {
    inner: Rc<BacklinksPanelInner>,
}

impl Default for BacklinksPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl BacklinksPanel {
    pub fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let title = gtk4::Label::new(Some(tr(Key::NoNoteOpen)));
        title.add_css_class("dim-label");
        title.add_css_class("caption");
        title.set_xalign(0.0);
        title.set_margin_start(12);
        title.set_margin_end(12);
        title.set_margin_top(8);
        title.set_margin_bottom(6);
        title.set_wrap(true);

        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        list.set_margin_start(6);
        list.set_margin_end(6);
        list.set_margin_bottom(12);
        let scroll = panel_scroll(&list);

        root.append(&title);
        root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        root.append(&scroll);

        Self {
            inner: Rc::new(BacklinksPanelInner {
                root,
                title,
                list,
                state: RefCell::new(BacklinksState::default()),
            }),
        }
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.inner.root
    }

    /// 触发第 `index` 行反链的真实点击回调；返回打开的源笔记与偏移。
    #[cfg(feature = "automation")]
    pub fn click_row(&self, index: usize) -> Option<(String, u64)> {
        let (source, start, button) = self.inner.state.borrow().row_buttons.get(index).cloned()?;
        button.emit_clicked();
        Some((source, start))
    }

    pub fn set_handle(&self, handle: Arc<VaultHandle>) {
        {
            let mut st = self.inner.state.borrow_mut();
            st.handle = Some(handle);
            st.generation = st.generation.wrapping_add(1);
            st.path = None;
            st.dirty = true;
            st.loading = false;
            st.rows = 0;
            #[cfg(feature = "automation")]
            st.row_buttons.clear();
        }
        clear_box(&self.inner.list);
        self.inner.title.set_label(tr(Key::NoNoteOpen));
    }

    pub fn set_on_open(&self, callback: OpenNoteCallback) {
        self.inner.state.borrow_mut().on_open = Some(callback);
    }

    #[cfg(feature = "automation")]
    pub fn is_loading(&self) -> bool {
        self.inner.state.borrow().loading
    }

    #[cfg(feature = "automation")]
    pub fn stats(&self) -> BacklinksPanelStats {
        let st = self.inner.state.borrow();
        BacklinksPanelStats {
            path: st.path.clone(),
            rows: st.rows,
            updates: st.updates,
        }
    }

    #[cfg(feature = "automation")]
    pub fn current_path(&self) -> Option<String> {
        self.inner.state.borrow().path.clone()
    }

    #[cfg(test)]
    pub fn test_snapshot(&self) -> (Option<String>, usize, u64) {
        let st = self.inner.state.borrow();
        (st.path.clone(), st.rows, st.generation)
    }

    pub fn mark_dirty(&self) {
        self.inner.state.borrow_mut().dirty = true;
    }

    pub fn is_dirty(&self) -> bool {
        self.inner.state.borrow().dirty
    }

    /// 切换激活笔记或磁盘变化后异步刷新；相同路径且 `force` 为假时跳过重复查询。
    /// 同一路径后台刷新期间保留现有列表，待结果返回后再原子替换，避免闪烁。
    pub fn update(&self, path: Option<String>, force: bool) {
        let (handle, generation, same_path) = {
            let mut st = self.inner.state.borrow_mut();
            if !force && !st.dirty && st.path == path {
                return;
            }
            let same_path = path.is_some() && st.path == path;
            st.dirty = false;
            st.path = path.clone();
            st.updates += 1;
            st.generation = st.generation.wrapping_add(1);
            if !same_path {
                #[cfg(feature = "automation")]
                st.row_buttons.clear();
                st.rows = 0;
            }
            (st.handle.clone(), st.generation, same_path)
        };
        if !same_path {
            clear_box(&self.inner.list);
        }
        let Some(path) = path else {
            self.inner.state.borrow_mut().loading = false;
            self.inner.title.set_label(tr(Key::NoNoteOpen));
            return;
        };
        let Some(handle) = handle else {
            self.inner.state.borrow_mut().loading = false;
            return;
        };
        self.inner.state.borrow_mut().loading = true;
        if !same_path {
            self.inner
                .title
                .set_label(&fmt1(Key::BacklinksQuerying, &path));
        }

        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            let path_bg = path.clone();
            let links = gio::spawn_blocking(move || handle.backlinks(path_bg))
                .await
                .unwrap_or_default();
            let Some(inner) = weak.upgrade() else { return };
            {
                let mut st = inner.state.borrow_mut();
                if st.generation != generation {
                    return;
                }
                st.loading = false;
                st.rows = links.len();
                #[cfg(feature = "automation")]
                st.row_buttons.clear();
            }
            clear_box(&inner.list);
            inner
                .title
                .set_label(&fmt2(Key::BacklinksCount, &path, links.len()));
            if links.is_empty() {
                inner.list.append(&crate::ui::build_compact_empty_hint(tr(
                    Key::BacklinksEmpty,
                )));
                return;
            }
            for link in &links {
                let button = Self::render_row(&inner, link);
                #[cfg(feature = "automation")]
                inner.state.borrow_mut().row_buttons.push((
                    link.source.clone(),
                    link.start_utf16,
                    button.clone(),
                ));
                inner.list.append(&button);
            }
        });
    }

    fn render_row(inner: &Rc<BacklinksPanelInner>, link: &BacklinkInfo) -> gtk4::Button {
        let count_hint = if link.embed {
            tr(Key::BacklinkKindEmbed)
        } else {
            tr(Key::BacklinkKindLink)
        };
        let row = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let title = gtk4::Label::new(Some(&link.source));
        title.add_css_class("hortus-result-title");
        title.set_xalign(0.0);
        title.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        row.append(&title);
        if !link.context.trim().is_empty() {
            let snippet = gtk4::Label::new(Some(&link.context));
            snippet.add_css_class("hortus-result-snippet");
            snippet.set_xalign(0.0);
            snippet.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            row.append(&snippet);
        }
        let meta = gtk4::Label::new(Some(&format!("L{} · {count_hint}", link.line + 1)));
        meta.add_css_class("hortus-result-meta");
        meta.set_xalign(0.0);
        row.append(&meta);

        let btn = gtk4::Button::builder()
            .child(&row)
            .halign(gtk4::Align::Fill)
            .build();
        btn.add_css_class("flat");
        btn.add_css_class("hortus-backlink-row");
        let path = link.source.clone();
        let start = link.start_utf16;
        let weak = Rc::downgrade(inner);
        btn.connect_clicked(move |_| {
            let cb = weak
                .upgrade()
                .and_then(|inner| inner.state.borrow().on_open.clone());
            if let Some(cb) = cb {
                cb(path.clone(), Some(start));
            }
        });
        btn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backlinks_panel_drops_without_reference_cycle() {
        crate::platform::style::run_on_gtk_test_thread(
            "backlinks_panel_drops_without_reference_cycle",
            || {
                let panel = BacklinksPanel::new();
                let weak = Rc::downgrade(&panel.inner);
                assert_eq!(weak.strong_count(), 1);
                drop(panel);
                assert_eq!(weak.strong_count(), 0);
            },
        );
    }

    #[test]
    fn same_path_refresh_keeps_existing_rows_until_async_result_arrives() {
        crate::platform::style::run_on_gtk_test_thread(
            "same_path_refresh_keeps_existing_rows_until_async_result_arrives",
            || {
                let panel = BacklinksPanel::new();
                panel.inner.state.borrow_mut().path = Some("a.md".into());
                panel.inner.list.append(&gtk4::Label::new(Some("existing")));
                assert!(panel.inner.list.first_child().is_some());

                // 同一路径触发刷新时（无 handle 提前返回前）不应预先清空列表
                panel.update(Some("a.md".into()), true);
                assert!(
                    panel.inner.list.first_child().is_some(),
                    "same-path refresh must not clear list synchronously"
                );

                // 切换到其他路径时才立即清空旧列表
                panel.update(Some("b.md".into()), true);
                assert!(
                    panel.inner.list.first_child().is_none(),
                    "path switch should clear stale rows"
                );
            },
        );
    }
}
