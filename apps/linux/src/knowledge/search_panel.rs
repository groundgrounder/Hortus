// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 全文搜索面板：后台异步查询、输入防抖、并发取消与弱引用解环（G-07 / C-06 修复）。

use crate::i18n::{Key, fmt2, fmt4, tr};
use crate::knowledge::widgets::{
    OpenNoteCallback, clear_box, entry_row, panel_scroll, snippet_markup, snippet_row,
};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{SearchCancellation, SearchResult, VaultHandle};
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
struct SearchState {
    handle: Option<Arc<VaultHandle>>,
    generation: u64,
    cancellation: Option<Arc<SearchCancellation>>,
    debounce_source: Option<glib::SourceId>,
    queries: u32,
    cancellations: u32,
    stale_dropped: u32,
    last_query: String,
    last_results: Rc<Vec<SearchResult>>,
    groups: usize,
    matches: usize,
    pending: bool,
    dirty: bool,
    on_open: Option<OpenNoteCallback>,
    #[cfg(feature = "automation")]
    group_buttons: Vec<gtk4::Button>,
}

#[cfg(feature = "automation")]
#[derive(Clone, Debug, Default)]
pub struct SearchPanelStats {
    pub queries: u32,
    pub cancellations: u32,
    pub stale_dropped: u32,
    pub last_query: String,
    pub groups: usize,
    pub matches: usize,
    pub pending: bool,
}

struct SearchPanelInner {
    root: gtk4::Box,
    entry: gtk4::SearchEntry,
    list: gtk4::Box,
    status: gtk4::Label,
    state: RefCell<SearchState>,
}

#[derive(Clone)]
pub struct SearchPanel {
    inner: Rc<SearchPanelInner>,
}

impl Default for SearchPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchPanel {
    pub fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        header.add_css_class("hortus-panel-header");
        let entry = crate::ui::build_filter_entry(
            tr(Key::SearchPlaceholder),
            tr(Key::SearchPlaceholder),
            None,
        );
        entry.set_hexpand(true);
        header.append(&entry);

        let status = gtk4::Label::new(Some(tr(Key::SearchPrompt)));
        status.add_css_class("dim-label");
        status.add_css_class("caption");
        status.set_xalign(0.0);
        status.set_margin_start(10);
        status.set_margin_end(10);
        status.set_margin_top(4);
        status.set_margin_bottom(6);

        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        list.set_margin_start(6);
        list.set_margin_end(6);
        list.set_margin_bottom(12);
        let scroll = panel_scroll(&list);
        scroll.set_margin_top(4);

        root.append(&header);
        root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        root.append(&status);
        root.append(&scroll);

        let inner = Rc::new(SearchPanelInner {
            root,
            entry,
            list,
            status,
            state: RefCell::new(SearchState::default()),
        });
        Self::bind_entry(&inner);
        Self { inner }
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.inner.root
    }

    pub fn set_handle(&self, handle: Arc<VaultHandle>) {
        let has_query = {
            let mut st = self.inner.state.borrow_mut();
            if let Some(src) = st.debounce_source.take() {
                src.remove();
            }
            if let Some(old) = st.cancellation.take() {
                old.cancel();
                st.cancellations += 1;
            }
            st.generation = st.generation.wrapping_add(1);
            st.handle = Some(handle);
            st.pending = false;
            st.dirty = false;
            #[cfg(feature = "automation")]
            st.group_buttons.clear();
            st.last_results = Rc::new(Vec::new());
            st.groups = 0;
            st.matches = 0;
            st.last_query.clear();
            !self.inner.entry.text().trim().is_empty()
        };
        clear_box(&self.inner.list);
        self.inner.status.set_label(tr(Key::SearchPrompt));
        if has_query {
            self.rerun_now();
        }
    }

    pub fn set_on_open(&self, callback: OpenNoteCallback) {
        self.inner.state.borrow_mut().on_open = Some(callback);
    }

    pub fn focus_entry(&self) {
        self.inner.entry.grab_focus();
        self.inner.entry.select_region(0, -1);
    }

    #[cfg(feature = "automation")]
    pub fn set_query(&self, query: &str) {
        self.inner.entry.set_text(query);
    }

    /// 索引随磁盘变化后显式重跑当前查询（G-07 修复：不再发射伪 `search-changed` 信号）。
    pub fn rerun_now(&self) {
        self.inner.state.borrow_mut().dirty = false;
        let query = self.inner.entry.text().to_string();
        if query.trim().is_empty() {
            return;
        }
        Self::schedule_query(&self.inner, query, false);
    }

    pub fn mark_dirty(&self) {
        self.inner.state.borrow_mut().dirty = true;
    }

    pub fn refresh_if_dirty(&self) {
        let dirty = {
            let mut st = self.inner.state.borrow_mut();
            let was = st.dirty;
            st.dirty = false;
            was
        };
        if dirty {
            self.rerun_now();
        }
    }

    /// 主题（浅/深/高对比度）切换时原位刷新已展示搜索结果的命中高亮色。
    pub fn refresh_theme(&self) {
        let (query, results) = {
            let st = self.inner.state.borrow();
            if st.last_results.is_empty() || st.last_query.trim().is_empty() {
                return;
            }
            (st.last_query.clone(), Rc::clone(&st.last_results))
        };
        Self::render_search_results(&self.inner, &query, &results);
    }

    /// 立即执行一次查询（跳过输入防抖），用于并发取消验证。
    #[cfg(feature = "automation")]
    pub fn run_query_now(&self, query: &str) {
        Self::schedule_query(&self.inner, query.to_string(), true);
    }

    #[cfg(feature = "automation")]
    pub fn stats(&self) -> SearchPanelStats {
        let st = self.inner.state.borrow();
        SearchPanelStats {
            queries: st.queries,
            cancellations: st.cancellations,
            stale_dropped: st.stale_dropped,
            last_query: st.last_query.clone(),
            groups: st.groups,
            matches: st.matches,
            pending: st.pending,
        }
    }

    #[cfg(feature = "automation")]
    pub fn click_group(&self, index: usize) -> bool {
        let button = self.inner.state.borrow().group_buttons.get(index).cloned();
        let Some(button) = button else {
            return false;
        };
        button.emit_clicked();
        true
    }

    fn bind_entry(inner: &Rc<SearchPanelInner>) {
        let weak = Rc::downgrade(inner);
        inner.entry.connect_search_changed(move |entry| {
            let Some(inner) = weak.upgrade() else { return };
            let query = entry.text().to_string();
            Self::schedule_query(&inner, query, false);
        });
    }

    fn schedule_query(inner: &Rc<SearchPanelInner>, query: String, immediate: bool) {
        let generation = {
            let mut st = inner.state.borrow_mut();
            if st.handle.is_none() {
                return;
            }
            if let Some(src) = st.debounce_source.take() {
                src.remove();
            }
            if let Some(old) = st.cancellation.take() {
                old.cancel();
                st.cancellations += 1;
            }
            if st.pending {
                st.cancellations += 1;
            }
            st.generation += 1;
            st.queries += 1;
            st.pending = true;
            st.dirty = false;
            st.last_query = query.clone();
            st.generation
        };

        if query.trim().is_empty() {
            clear_box(&inner.list);
            inner.status.set_label(tr(Key::SearchPrompt));
            let mut st = inner.state.borrow_mut();
            #[cfg(feature = "automation")]
            st.group_buttons.clear();
            st.last_results = Rc::new(Vec::new());
            st.groups = 0;
            st.matches = 0;
            st.pending = false;
            return;
        }

        if !immediate {
            inner.status.set_label(tr(Key::SearchInProgress));
        }

        let weak = Rc::downgrade(inner);
        if immediate {
            Self::run_backend_search(weak, generation, query);
        } else {
            let weak_src = weak.clone();
            let src = glib::timeout_add_local_once(Duration::from_millis(180), move || {
                if let Some(this) = weak_src.upgrade() {
                    this.state.borrow_mut().debounce_source = None;
                }
                Self::run_backend_search(weak, generation, query);
            });
            inner.state.borrow_mut().debounce_source = Some(src);
        }
    }

    fn run_backend_search(weak: Weak<SearchPanelInner>, generation: u64, query: String) {
        let Some(inner) = weak.upgrade() else { return };
        let (handle, cancellation) = {
            let mut st = inner.state.borrow_mut();
            if st.generation != generation {
                return;
            }
            let Some(handle) = st.handle.clone() else {
                st.pending = false;
                return;
            };
            let cancellation = SearchCancellation::new();
            st.cancellation = Some(cancellation.clone());
            (handle, cancellation)
        };

        let weak_done = Rc::downgrade(&inner);
        glib::MainContext::default().spawn_local(async move {
            let query_bg = query.clone();
            let result = gio::spawn_blocking(move || handle.search(query_bg, 6, cancellation))
                .await
                .unwrap_or_default();
            let Some(inner) = weak_done.upgrade() else {
                return;
            };
            {
                let mut st = inner.state.borrow_mut();
                if st.generation != generation {
                    st.stale_dropped += 1;
                    return;
                }
                st.pending = false;
                st.cancellation = None;
                st.last_query = query.clone();
            }
            Self::render_search_results(&inner, &query, &result);
            let mut st = inner.state.borrow_mut();
            st.groups = result.len();
            st.matches = result.iter().map(|r| r.matches.len()).sum();
            st.last_results = Rc::new(result);
        });
    }

    fn render_search_results(inner: &Rc<SearchPanelInner>, query: &str, results: &[SearchResult]) {
        clear_box(&inner.list);
        #[cfg(feature = "automation")]
        inner.state.borrow_mut().group_buttons.clear();
        let total: usize = results.iter().map(|r| r.matches.len()).sum();
        let total_count: u64 = results.iter().map(|r| u64::from(r.count)).sum();
        inner.status.set_label(&fmt4(
            Key::SearchResultsSummary,
            query,
            results.len(),
            total,
            total_count,
        ));

        for result in results {
            let group = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            group.add_css_class("hortus-search-group");
            let header = entry_row(
                &result.title,
                None,
                Some(&fmt2(Key::SearchResultMeta, &result.path, result.count)),
            );
            let header_btn = gtk4::Button::builder()
                .child(&header)
                .halign(gtk4::Align::Fill)
                .build();
            header_btn.add_css_class("flat");
            header_btn.add_css_class("hortus-result-row");
            let path = result.path.clone();
            let start = result
                .matches
                .first()
                .map(|m| u64::from(m.start))
                .unwrap_or(0);
            let weak = Rc::downgrade(inner);
            header_btn.connect_clicked(move |_| {
                let cb = weak
                    .upgrade()
                    .and_then(|inner| inner.state.borrow().on_open.clone());
                if let Some(cb) = cb {
                    cb(path.clone(), Some(start));
                }
            });
            #[cfg(feature = "automation")]
            inner
                .state
                .borrow_mut()
                .group_buttons
                .push(header_btn.clone());
            group.append(&header_btn);

            for m in result.matches.iter().take(3) {
                let markup = snippet_markup(&m.snippet, m.snippet_start, m.start, m.length);
                let row = snippet_row(&markup);
                let btn = gtk4::Button::builder()
                    .child(&row)
                    .halign(gtk4::Align::Fill)
                    .build();
                btn.add_css_class("flat");
                btn.add_css_class("hortus-result-row");
                let path = result.path.clone();
                let start = u64::from(m.start);
                let weak = Rc::downgrade(inner);
                btn.connect_clicked(move |_| {
                    let cb = weak
                        .upgrade()
                        .and_then(|inner| inner.state.borrow().on_open.clone());
                    if let Some(cb) = cb {
                        cb(path.clone(), Some(start));
                    }
                });
                group.append(&btn);
            }
            inner.list.append(&group);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_panel_drops_without_reference_cycle() {
        crate::platform::style::run_on_gtk_test_thread(
            "search_panel_drops_without_reference_cycle",
            || {
                let panel = SearchPanel::new();
                let weak = Rc::downgrade(&panel.inner);
                assert_eq!(weak.strong_count(), 1);
                drop(panel);
                assert_eq!(weak.strong_count(), 0);
            },
        );
    }

    #[test]
    fn l17b_f25_search_panel_set_handle_invalidates_stale_vault_queries() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l17b_f25_search_panel_set_handle_invalidates_stale_vault_queries",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let vault_a = tmp.path().join("vault-a");
                let vault_b = tmp.path().join("vault-b");
                std::fs::create_dir_all(&vault_a).unwrap();
                std::fs::create_dir_all(&vault_b).unwrap();
                std::fs::write(vault_a.join("shared.md"), "# A\n\nalpha_only_needle\n").unwrap();
                std::fs::write(vault_b.join("shared.md"), "# B\n\nbeta_only_needle\n").unwrap();

                let core = hortus_ffi::WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let handle_a = core
                    .open_vault(vault_a.to_string_lossy().into_owned())
                    .unwrap();
                let handle_b = core
                    .open_vault(vault_b.to_string_lossy().into_owned())
                    .unwrap();
                handle_a.update_search_index(vec!["shared.md".into()], vec![]);
                handle_b.update_search_index(vec!["shared.md".into()], vec![]);

                let panel = SearchPanel::new();
                panel.set_handle(handle_a);
                let gen_before = panel.inner.state.borrow().generation;
                SearchPanel::schedule_query(&panel.inner, "alpha_only_needle".into(), true);
                assert!(panel.inner.state.borrow().generation > gen_before);

                // 在 A 库后台搜索回包前立刻切换到 B 库，旧代次必须失效并被丢弃
                panel.set_handle(handle_b);
                let ctx = glib::MainContext::default();
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
                while std::time::Instant::now() < deadline {
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }

                let st = panel.inner.state.borrow();
                assert_eq!(st.groups, 0, "A 库延迟搜索结果不得回填到 B 库面板");
                assert_eq!(st.matches, 0);
                assert!(
                    st.stale_dropped >= 1 || st.cancellations >= 1,
                    "应记录过期丢弃或取消"
                );
            },
        );
    }

    #[test]
    fn l20a_search_panel_theme_highlight_and_group_cards() {
        use crate::knowledge::widgets::snippet_markup_for_theme;
        use crate::platform::style::{DEFAULT_ACCENT_RGBA, ThemeContext};

        // 1. 浅/深/高对比度均输出主题自适应 <span background=... foreground=... weight="bold"> 高亮
        for is_dark in [false, true] {
            for high_contrast in [false, true] {
                let ctx = ThemeContext {
                    is_dark,
                    high_contrast,
                    accent: DEFAULT_ACCENT_RGBA,
                };
                let markup =
                    snippet_markup_for_theme("Build a <hortus> parser in Rust", 0, 8, 8, ctx);
                assert!(
                    markup.contains("<span background=\"#")
                        && markup.contains("foreground=\"#")
                        && markup.contains("weight=\"bold\">&lt;hortus&gt;</span>"),
                    "unexpected search hit highlight markup (dark={is_dark}, hc={high_contrast}): {markup}"
                );
            }
        }

        // 2. 搜索结果按文档分组容器带有 .hortus-search-group
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l20a_search_panel_theme_highlight_and_group_cards",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(
                    vault.join("guide.md"),
                    "# Guide\n\nSearchable oklch highlight token here.\n",
                )
                .unwrap();
                let core = hortus_ffi::WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let handle = core
                    .open_vault(vault.to_string_lossy().into_owned())
                    .unwrap();
                handle.update_search_index(vec!["guide.md".into()], vec![]);

                let panel = SearchPanel::new();
                panel.set_handle(handle);
                SearchPanel::schedule_query(&panel.inner, "oklch".into(), true);
                let ctx = glib::MainContext::default();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
                while std::time::Instant::now() < deadline {
                    if panel.inner.state.borrow().groups >= 1 {
                        break;
                    }
                    ctx.iteration(false);
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                assert!(panel.inner.state.borrow().groups >= 1);
                let first_group = panel
                    .inner
                    .list
                    .first_child()
                    .expect("expected search result group widget");
                assert!(
                    first_group.has_css_class("hortus-search-group"),
                    "search document group must carry .hortus-search-group"
                );
                eprintln!("PASS [non-skipped]: l20a_search_panel_theme_highlight_and_group_cards");
            },
        );
    }
}
