// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 右侧栏「改动（Changes）」面板：文案严格称「本次会话改动」，支持会话选择、后台审阅摘要、
//! 按需逐行 diff、三级安全回滚（单 hunk / 单文件 / 整会话）、`review_stale` 保护与删除会话快照。

use crate::agent::diff_view::render_entry_detail;
use crate::core::is_note_file_name;
use crate::files::operations::save_temp_for;
use crate::i18n::{Key, fmt1, fmt2, fmt3, fmt5, localize_core_error, tr};
use crate::knowledge::widgets::{clear_box, dim_label, panel_scroll};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{
    AgentSessionInfo, ReviewCancellation, ReviewDiffHunk, ReviewEntryDetail, ReviewEntryInfo,
    RollbackExpectationInfo, SessionReviewSummary, SessionRollbackReportInfo, WorkspaceCore,
};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone)]
pub struct ChangesCallbacks {
    pub is_dirty: Rc<dyn Fn(&str) -> bool>,
    pub on_open_note: Rc<dyn Fn(String)>,
    pub on_rolled_back: Rc<dyn Fn(Vec<String>)>,
    pub on_toast: Rc<dyn Fn(String)>,
    pub parent_window: Rc<dyn Fn() -> Option<adw::ApplicationWindow>>,
    pub active_live_session_ids: Rc<dyn Fn() -> BTreeSet<String>>,
}

#[derive(Clone)]
struct PendingRollback {
    vault: String,
    session_id: String,
    expectations: Vec<RollbackExpectationInfo>,
    paths: Vec<String>,
}

fn affected_paths(entry: &ReviewEntryInfo) -> Vec<String> {
    std::iter::once(&entry.id)
        .chain(entry.old_path.iter())
        .chain(entry.new_path.iter())
        .cloned()
        .collect()
}

#[derive(Default)]
struct ChangesState {
    core: Option<Arc<WorkspaceCore>>,
    vault_root: Option<String>,
    temp_dir: PathBuf,
    sessions: Vec<Arc<AgentSessionInfo>>,
    selected_session_id: Option<String>,
    reviewed_session_id: Option<String>,
    selected_entry_id: Option<String>,
    summary: Option<Arc<SessionReviewSummary>>,
    restore_buttons: std::collections::HashMap<String, glib::WeakRef<gtk4::Button>>,
    watched_edits: std::collections::HashSet<String>,
    needs_refresh_on_map: bool,
    detail: Option<Arc<ReviewEntryDetail>>,
    context_gen: u64,
    refresh_gen: u64,
    review_gen: u64,
    detail_gen: u64,
    rollback_gen: u64,
    active_cancel: Option<Arc<ReviewCancellation>>,
    active_dialog: Option<glib::WeakRef<adw::AlertDialog>>,
    callbacks: Option<ChangesCallbacks>,
    suppress_combo: bool,
    last_error: Option<String>,
    last_rollback_report: Option<String>,
}

struct ChangesPanelInner {
    root: gtk4::Box,
    title_lbl: gtk4::Label,
    session_combo: gtk4::DropDown,
    session_meta: gtk4::Label,
    delete_btn: gtk4::Button,
    rollback_all_btn: gtk4::Button,
    entries_box: gtk4::Box,
    detail_title: gtk4::Label,
    detail_box: gtk4::Box,
    state: RefCell<ChangesState>,
}

#[derive(Clone)]
pub struct ChangesPanel {
    inner: Rc<ChangesPanelInner>,
}

impl Default for ChangesPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl ChangesPanel {
    pub fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        root.set_vexpand(true);

        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        header.add_css_class("hortus-panel-header");
        let title_lbl = gtk4::Label::new(Some(tr(Key::ChangesTitle)));
        title_lbl.add_css_class("caption");
        title_lbl.add_css_class("dim-label");
        title_lbl.set_xalign(0.0);
        title_lbl.set_hexpand(true);
        title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let refresh_btn = gtk4::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text(tr(Key::ChangesRefreshTooltip))
            .build();
        refresh_btn.add_css_class("flat");
        let delete_btn = gtk4::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text(tr(Key::ChangesDeleteSnapshotTooltip))
            .build();
        delete_btn.add_css_class("flat");

        header.append(&title_lbl);
        header.append(&refresh_btn);
        header.append(&delete_btn);
        root.append(&header);

        let session_row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        session_row.set_margin_start(8);
        session_row.set_margin_end(8);
        let session_combo = gtk4::DropDown::from_strings(&[tr(Key::ChangesNoSessions)]);
        session_combo.set_hexpand(true);
        let session_meta = gtk4::Label::new(Some(tr(Key::ChangesEmptyHint)));
        session_meta.add_css_class("caption");
        session_meta.add_css_class("dim-label");
        session_meta.set_xalign(0.0);
        session_meta.set_wrap(true);

        let rollback_all_btn = gtk4::Button::with_label(tr(Key::ChangesRestoreAllBtn));
        rollback_all_btn.add_css_class("destructive-action");
        rollback_all_btn.add_css_class("caption");
        rollback_all_btn.set_sensitive(false);
        if let Some(lbl) = rollback_all_btn.child().and_downcast::<gtk4::Label>() {
            lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        }

        session_row.append(&session_combo);
        session_row.append(&session_meta);
        session_row.append(&rollback_all_btn);
        root.append(&session_row);
        root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let entries_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        entries_box.set_margin_start(6);
        entries_box.set_margin_end(6);
        entries_box.set_margin_top(4);
        entries_box.set_margin_bottom(4);
        let entries_scroll = panel_scroll(&entries_box);
        entries_scroll.set_min_content_height(64);

        let detail_title = gtk4::Label::new(Some(tr(Key::ChangesDetailPrompt)));
        detail_title.add_css_class("caption");
        detail_title.add_css_class("dim-label");
        detail_title.set_xalign(0.0);
        detail_title.set_margin_start(8);
        detail_title.set_margin_end(8);
        detail_title.set_margin_top(4);
        detail_title.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);

        let detail_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        detail_box.set_margin_start(6);
        detail_box.set_margin_end(6);
        detail_box.set_margin_bottom(8);
        let detail_scroll = panel_scroll(&detail_box);
        detail_scroll.set_min_content_height(64);

        let paned = gtk4::Paned::builder()
            .orientation(gtk4::Orientation::Vertical)
            .vexpand(true)
            .start_child(&entries_scroll)
            .end_child(&{
                let box_d = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                box_d.append(&detail_title);
                box_d.append(&detail_scroll);
                box_d
            })
            .build();
        root.append(&paned);

        let inner = Rc::new(ChangesPanelInner {
            root,
            title_lbl,
            session_combo,
            session_meta,
            delete_btn,
            rollback_all_btn,
            entries_box,
            detail_title,
            detail_box,
            state: RefCell::new(ChangesState::default()),
        });

        Self::bind_signals(&inner, &refresh_btn);
        Self { inner }
    }

    fn bind_signals(inner: &Rc<ChangesPanelInner>, refresh_btn: &gtk4::Button) {
        {
            let weak = Rc::downgrade(inner);
            refresh_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::refresh_impl(&this);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.delete_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::prompt_delete_session(&this);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.rollback_all_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::prompt_rollback_session(&this);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.root.connect_map(move |_| {
                if let Some(this) = weak.upgrade()
                    && std::mem::take(&mut this.state.borrow_mut().needs_refresh_on_map)
                {
                    Self::refresh_impl(&this);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.session_combo.connect_selected_notify(move |combo| {
                let Some(this) = weak.upgrade() else { return };
                let idx = combo.selected() as usize;
                let selected_id = {
                    let st = this.state.borrow();
                    if st.suppress_combo {
                        return;
                    }
                    st.sessions.get(idx).map(|s| s.id.clone())
                };
                if let Some(id) = selected_id {
                    {
                        let mut st = this.state.borrow_mut();
                        st.selected_session_id = Some(id.clone());
                        st.selected_entry_id = None;
                        st.detail_gen = st.detail_gen.wrapping_add(1);
                        st.detail = None;
                    }
                    Self::review_selected_session(&this, &id);
                }
            });
        }
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.inner.root
    }

    pub fn set_callbacks(&self, callbacks: ChangesCallbacks) {
        self.inner.state.borrow_mut().callbacks = Some(callbacks);
    }

    pub fn set_context(
        &self,
        core: Arc<WorkspaceCore>,
        vault_root: Option<String>,
        temp_dir: PathBuf,
    ) {
        Self::force_close_active_dialog(&self.inner);
        {
            let mut st = self.inner.state.borrow_mut();
            if let Some(old) = st.active_cancel.take() {
                old.cancel();
            }
            st.sessions.clear();
            st.core = Some(core);
            st.vault_root = vault_root;
            st.temp_dir = temp_dir;
            st.context_gen = st.context_gen.wrapping_add(1);
            st.refresh_gen = st.refresh_gen.wrapping_add(1);
            st.review_gen = st.review_gen.wrapping_add(1);
            st.detail_gen = st.detail_gen.wrapping_add(1);
            st.rollback_gen = st.rollback_gen.wrapping_add(1);
            st.restore_buttons.clear();
            st.watched_edits.clear();
            st.needs_refresh_on_map = false;
            st.selected_session_id = None;
            st.reviewed_session_id = None;
            st.selected_entry_id = None;
            st.summary = None;
            st.detail = None;
        }
        // F-25：切换文件夹时立即清空旧列表行并禁用恢复入口，避免新列表就绪前误点旧库回滚。
        clear_box(&self.inner.entries_box);
        clear_box(&self.inner.detail_box);
        self.inner.rollback_all_btn.set_sensitive(false);
        self.inner.delete_btn.set_sensitive(false);
        self.inner.title_lbl.set_text(tr(Key::ChangesTitle));
        self.inner
            .detail_title
            .set_text(tr(Key::ChangesDetailTitle));
        Self::refresh_impl(&self.inner);
    }

    pub fn teardown(&self) {
        Self::force_close_active_dialog(&self.inner);
        let mut st = self.inner.state.borrow_mut();
        if let Some(cancel) = st.active_cancel.take() {
            cancel.cancel();
        }
        *st = ChangesState {
            context_gen: st.context_gen.wrapping_add(1),
            refresh_gen: st.refresh_gen.wrapping_add(1),
            review_gen: st.review_gen.wrapping_add(1),
            detail_gen: st.detail_gen.wrapping_add(1),
            rollback_gen: st.rollback_gen.wrapping_add(1),
            ..Default::default()
        };
        drop(st);
        Self::render_no_sessions(&self.inner, tr(Key::ChangesNoFolder));
    }

    fn force_close_active_dialog(inner: &Rc<ChangesPanelInner>) {
        let dialog = inner
            .state
            .borrow_mut()
            .active_dialog
            .take()
            .and_then(|w| w.upgrade());
        if let Some(dialog) = dialog {
            dialog.force_close();
        }
    }

    fn present_dialog(
        inner: &Rc<ChangesPanelInner>,
        dialog: &adw::AlertDialog,
        parent: &adw::ApplicationWindow,
    ) {
        Self::force_close_active_dialog(inner);
        let weak = glib::WeakRef::new();
        weak.set(Some(dialog));
        inner.state.borrow_mut().active_dialog = Some(weak);
        dialog.present(Some(parent));
    }

    fn live_session_ids(inner: &Rc<ChangesPanelInner>) -> BTreeSet<String> {
        let cb = inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.active_live_session_ids));
        cb.map(|f| f()).unwrap_or_default()
    }

    fn is_session_active(inner: &Rc<ChangesPanelInner>, session_id: &str) -> bool {
        let state_active = inner
            .state
            .borrow()
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .is_some_and(|s| matches!(s.state.as_str(), "preparing" | "running"));
        if state_active {
            return true;
        }
        Self::live_session_ids(inner).contains(session_id)
    }

    // F-41：事件驱动脏态联动，移除 500 ms 轮询定时器；保存或放弃编辑后由窗口主动通知。
    pub fn note_edited(&self, path: &str) {
        let mut st = self.inner.state.borrow_mut();
        if st.summary.is_none() || st.watched_edits.contains(path) {
            return;
        }
        let Some(button) = st
            .restore_buttons
            .get(path)
            .and_then(glib::WeakRef::upgrade)
        else {
            return;
        };
        let Some(cb) = &st.callbacks else { return };
        if !(cb.is_dirty)(path) {
            return;
        }
        let selected = st
            .detail
            .as_ref()
            .is_some_and(|d| affected_paths(&d.entry).iter().any(|p| p == path));
        st.watched_edits.insert(path.to_string());
        drop(st);
        for target in [&button, &self.inner.rollback_all_btn] {
            target.set_sensitive(false);
            target.set_tooltip_text(Some(tr(Key::ChangesDirtyEditor)));
        }
        if selected {
            Self::set_detail_buttons(
                self.inner.detail_box.upcast_ref(),
                Some(Key::ChangesDirtyEditor),
            );
        }
    }

    /// 笔记保存落盘或放弃改动后由窗口主动推送；面板可见时立刻刷新，隐藏时记脏待重新映射补刷（F-41）。
    pub fn note_saved_or_reverted(&self, path: &str) {
        let relevant = {
            let mut st = self.inner.state.borrow_mut();
            let was_watched = st.watched_edits.remove(path);
            let in_summary = st.summary.as_ref().is_some_and(|s| {
                s.entries
                    .iter()
                    .any(|e| affected_paths(e).iter().any(|p| p == path))
            });
            if !(was_watched || in_summary) {
                return;
            }
            if !self.inner.root.is_mapped() {
                st.needs_refresh_on_map = true;
                false
            } else {
                st.needs_refresh_on_map = false;
                true
            }
        };
        if relevant {
            Self::refresh_impl(&self.inner);
        }
    }

    #[cfg(test)]
    pub fn test_state_snapshot(&self) -> (Option<String>, u64, bool, bool) {
        let st = self.inner.state.borrow();
        (
            st.vault_root.clone(),
            st.rollback_gen,
            st.needs_refresh_on_map,
            self.inner.rollback_all_btn.is_sensitive(),
        )
    }

    #[cfg(test)]
    pub fn test_simulate_rollback_result(
        &self,
        expected_vault: &str,
        expected_gen: u64,
        affected: Vec<String>,
    ) {
        Self::handle_single_rollback_result(
            &self.inner,
            expected_vault,
            expected_gen,
            Ok(()),
            affected,
        );
    }

    pub fn refresh(&self) {
        Self::refresh_impl(&self.inner);
    }

    fn refresh_impl(inner: &Rc<ChangesPanelInner>) {
        let (core, vault_root, expected_refresh_gen, expected_context_gen) = {
            let mut st = inner.state.borrow_mut();
            st.needs_refresh_on_map = false;
            st.refresh_gen = st.refresh_gen.wrapping_add(1);
            (
                st.core.clone(),
                st.vault_root.clone(),
                st.refresh_gen,
                st.context_gen,
            )
        };
        let Some(core) = core else { return };
        let Some(vault) = vault_root.filter(|v| !v.is_empty()) else {
            inner.state.borrow_mut().sessions.clear();
            Self::render_no_sessions(inner, tr(Key::ChangesNoFolder));
            return;
        };

        let weak = Rc::downgrade(inner);
        glib::MainContext::default().spawn_local(async move {
            let v_bg = vault.clone();
            let list = gio::spawn_blocking(move || core.list_agent_sessions(Some(v_bg)))
                .await
                .unwrap_or_else(|_| Ok(Vec::new()))
                .unwrap_or_default();
            let Some(this) = weak.upgrade() else { return };
            {
                let st = this.state.borrow();
                if st.refresh_gen != expected_refresh_gen
                    || st.context_gen != expected_context_gen
                    || st.vault_root.as_deref() != Some(vault.as_str())
                {
                    return;
                }
            }
            Self::apply_session_list(&this, list);
        });
    }

    fn apply_session_list(inner: &Rc<ChangesPanelInner>, sessions: Vec<AgentSessionInfo>) {
        let usable_or_all: Vec<AgentSessionInfo> = sessions;
        if usable_or_all.is_empty() {
            inner.state.borrow_mut().sessions.clear();
            inner.state.borrow_mut().selected_session_id = None;
            inner.state.borrow_mut().summary = None;
            inner.state.borrow_mut().detail = None;
            Self::render_no_sessions(inner, tr(Key::ChangesNoSnapshots));
            return;
        }

        let prev_sel = inner.state.borrow().selected_session_id.clone();
        let chosen_idx = prev_sel
            .as_deref()
            .and_then(|id| usable_or_all.iter().position(|s| s.id == id))
            .unwrap_or(0);
        let chosen_id = usable_or_all[chosen_idx].id.clone();

        let labels: Vec<String> = usable_or_all
            .iter()
            .map(|s| {
                fmt3(
                    Key::ChangesSessionOption,
                    short_id(&s.id),
                    state_label(&s.state),
                    s.entries,
                )
            })
            .collect();
        let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        {
            let mut st = inner.state.borrow_mut();
            st.suppress_combo = true;
            st.sessions = usable_or_all.into_iter().map(Arc::new).collect();
            st.selected_session_id = Some(chosen_id.clone());
        }
        inner
            .session_combo
            .set_model(Some(&gtk4::StringList::new(&label_refs)));
        inner.session_combo.set_selected(chosen_idx as u32);
        inner.state.borrow_mut().suppress_combo = false;

        Self::review_selected_session(inner, &chosen_id);
    }

    fn render_no_sessions(inner: &Rc<ChangesPanelInner>, msg: &str) {
        inner.title_lbl.set_text(tr(Key::ChangesTitle));
        inner.state.borrow_mut().suppress_combo = true;
        inner
            .session_combo
            .set_model(Some(&gtk4::StringList::new(&[tr(Key::ChangesNoSessions)])));
        inner.session_combo.set_selected(0);
        inner.state.borrow_mut().suppress_combo = false;
        inner.session_meta.set_text("");
        inner.session_meta.set_visible(false);
        inner.delete_btn.set_sensitive(false);
        inner.rollback_all_btn.set_sensitive(false);
        clear_box(&inner.entries_box);
        clear_box(&inner.detail_box);
        inner.entries_box.append(&dim_label(msg));
        inner.detail_title.set_text(tr(Key::ChangesDetailTitle));
    }

    fn review_selected_session(inner: &Rc<ChangesPanelInner>, session_id: &str) {
        let (core, cancel, rev_gen, session_info, session_changed) = {
            let mut st = inner.state.borrow_mut();
            if let Some(old) = st.active_cancel.take() {
                old.cancel();
            }
            let cancel = ReviewCancellation::new();
            st.active_cancel = Some(Arc::clone(&cancel));
            st.review_gen = st.review_gen.wrapping_add(1);
            st.restore_buttons.clear();
            st.watched_edits.clear();
            let session_changed = st.reviewed_session_id.as_deref() != Some(session_id);
            st.reviewed_session_id = Some(session_id.to_string());
            if session_changed {
                st.detail_gen = st.detail_gen.wrapping_add(1);
                st.selected_entry_id = None;
                st.detail = None;
            }
            st.summary = None;
            let info = st.sessions.iter().find(|s| s.id == session_id).cloned();
            (
                st.core.clone(),
                cancel,
                st.review_gen,
                info,
                session_changed,
            )
        };
        let Some(core) = core else { return };
        if let Some(ref info) = session_info {
            let active = Self::is_session_active(inner, &info.id);
            inner.delete_btn.set_sensitive(!active);
            inner.session_meta.set_text(&fmt2(
                Key::ChangesSessionMeta,
                state_label(&info.state),
                info.entries,
            ));
            inner.session_meta.set_visible(true);
            if !info.usable {
                inner.rollback_all_btn.set_sensitive(false);
                clear_box(&inner.entries_box);
                clear_box(&inner.detail_box);
                inner.entries_box.append(&dim_label(&fmt1(
                    Key::ChangesSessionUnusable,
                    state_label(&info.state),
                )));
                return;
            }
        }

        clear_box(&inner.entries_box);
        if session_changed {
            clear_box(&inner.detail_box);
            inner.detail_title.set_text(tr(Key::ChangesDetailTitle));
        }
        inner
            .entries_box
            .append(&dim_label(tr(Key::ChangesLoadingSummary)));
        inner.rollback_all_btn.set_sensitive(false);

        let weak = Rc::downgrade(inner);
        let sid = session_id.to_string();
        glib::MainContext::default().spawn_local(async move {
            let sid_bg = sid.clone();
            let res = gio::spawn_blocking(move || core.review_agent_session(sid_bg, cancel))
                .await
                .unwrap_or_else(|_| {
                    Err(hortus_ffi::CoreError::Failure {
                        kind: "history.review_thread_error".into(),
                    })
                });
            let Some(this) = weak.upgrade() else { return };
            if this.state.borrow().review_gen != rev_gen {
                return;
            }
            match res {
                Ok(summary) => Self::render_summary(&this, summary),
                Err(err) => {
                    this.state.borrow_mut().last_error = Some(err.to_string());
                    clear_box(&this.entries_box);
                    this.entries_box.append(&dim_label(&fmt1(
                        Key::ChangesReviewFailed,
                        localize_core_error(&err.to_string()),
                    )));
                }
            }
        });
    }

    #[cfg(all(test, feature = "automation"))]
    pub fn test_rollback_all(&self) -> &gtk4::Button {
        &self.inner.rollback_all_btn
    }

    #[cfg(all(test, feature = "automation"))]
    pub fn test_scan_state(&self) -> (Option<Arc<ReviewCancellation>>, bool) {
        let st = self.inner.state.borrow();
        (st.active_cancel.clone(), st.callbacks.is_some())
    }

    #[cfg(test)]
    pub fn test_render_summary(&self, summary: SessionReviewSummary) {
        Self::render_summary(&self.inner, summary);
    }

    #[cfg(test)]
    pub fn test_entries_box(&self) -> gtk4::Box {
        self.inner.entries_box.clone()
    }

    fn render_summary(inner: &Rc<ChangesPanelInner>, summary: SessionReviewSummary) {
        clear_box(&inner.entries_box);
        let c = &summary.counts;
        inner
            .title_lbl
            .set_text(&fmt1(Key::ChangesTitleWithCount, summary.entries.len()));
        inner.session_meta.set_text(&fmt5(
            Key::ChangesSummaryStats,
            state_label(&summary.state),
            c.added,
            c.modified,
            c.deleted,
            c.renamed,
        ));
        inner.session_meta.set_visible(true);
        let paths = summary
            .entries
            .iter()
            .flat_map(affected_paths)
            .collect::<Vec<_>>();
        let reason = Self::block_reason(inner, &summary.session_id, &paths);
        let active = matches!(summary.state.as_str(), "preparing" | "running");
        inner
            .rollback_all_btn
            .set_sensitive(!paths.is_empty() && !active && reason.is_none());
        inner.rollback_all_btn.set_tooltip_text(reason.map(tr));

        let prev_entry = inner.state.borrow().selected_entry_id.clone();
        if summary.entries.is_empty() {
            inner.state.borrow_mut().summary = Some(Arc::new(summary));
            inner
                .entries_box
                .append(&dim_label(tr(Key::ChangesNoneInSession)));
            clear_box(&inner.detail_box);
            inner.detail_title.set_text(tr(Key::ChangesNoDetails));
            return;
        }

        let sid = summary.session_id.clone();
        let entries = summary.entries.clone();
        inner.state.borrow_mut().summary = Some(Arc::new(summary));

        for entry in &entries {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
            let badge = gtk4::Label::new(Some(change_badge(&entry.change)));
            badge.add_css_class("caption");
            badge.add_css_class("hortus-mode-badge");

            let open_btn = gtk4::Button::builder()
                .label(&entry.id)
                .hexpand(true)
                .build();
            open_btn.add_css_class("flat");
            open_btn.add_css_class("caption");
            if let Some(lbl) = open_btn.child().and_downcast::<gtk4::Label>() {
                lbl.set_xalign(0.0);
                lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
            }

            let weak = Rc::downgrade(inner);
            let sid_c = sid.clone();
            let entry_c = entry.clone();
            open_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::load_entry_detail(&this, &sid_c, &entry_c);
                }
            });

            row.append(&badge);
            row.append(&open_btn);

            if entry.change != "deleted" && is_note_file_name(&entry.id) {
                let view_btn = gtk4::Button::builder()
                    .icon_name("document-open-symbolic")
                    .tooltip_text(tr(Key::ChangesOpenNoteTooltip))
                    .build();
                view_btn.add_css_class("flat");
                let weak = Rc::downgrade(inner);
                let path = entry.id.clone();
                view_btn.connect_clicked(move |_| {
                    let cbs = weak
                        .upgrade()
                        .and_then(|this| this.state.borrow().callbacks.clone());
                    if let Some(ref cbs) = cbs {
                        (cbs.on_open_note)(path.clone());
                    }
                });
                row.append(&view_btn);
            }

            let rb_btn = gtk4::Button::builder()
                .icon_name("edit-undo-symbolic")
                .tooltip_text(tr(Key::ChangesRestoreFileTooltip))
                .build();
            rb_btn.add_css_class("flat");
            let paths = affected_paths(entry);
            let reason = Self::block_reason(inner, &sid, &paths);
            for path in paths {
                inner
                    .state
                    .borrow_mut()
                    .restore_buttons
                    .insert(path, rb_btn.downgrade());
            }
            rb_btn.set_sensitive(reason.is_none());
            if let Some(key) = reason {
                rb_btn.set_tooltip_text(Some(tr(key)));
            }
            let weak = Rc::downgrade(inner);
            let sid_r = sid.clone();
            let entry_r = entry.clone();
            rb_btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    Self::rollback_entry_impl(&this, sid_r.clone(), entry_r.clone());
                }
            });
            row.append(&rb_btn);

            inner.entries_box.append(&row);
        }

        if reason == Some(Key::ChangesDirtyEditor) && inner.root.is_mapped() {
            let panel = Self {
                inner: Rc::clone(inner),
            };
            for path in paths {
                panel.note_edited(&path);
            }
        }

        let target_entry = prev_entry
            .as_deref()
            .and_then(|id| entries.iter().find(|e| e.id == id))
            .or_else(|| entries.first())
            .cloned();
        if let Some(entry) = target_entry {
            Self::load_entry_detail(inner, &sid, &entry);
        }
    }

    fn load_entry_detail(inner: &Rc<ChangesPanelInner>, session_id: &str, entry: &ReviewEntryInfo) {
        let (core, cancel, det_gen) = {
            let mut st = inner.state.borrow_mut();
            st.selected_entry_id = Some(entry.id.clone());
            st.detail_gen = st.detail_gen.wrapping_add(1);
            let cancel = st
                .active_cancel
                .clone()
                .unwrap_or_else(ReviewCancellation::new);
            (st.core.clone(), cancel, st.detail_gen)
        };
        let Some(core) = core else { return };
        inner
            .detail_title
            .set_text(&format!("{} · {}", change_badge(&entry.change), entry.id));
        clear_box(&inner.detail_box);
        inner
            .detail_box
            .append(&dim_label(tr(Key::ChangesLoadingDetail)));

        let weak = Rc::downgrade(inner);
        let sid = session_id.to_string();
        let sid_for_render = sid.clone();
        let path = entry.id.clone();
        let old_path = entry.old_path.clone();
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || {
                core.review_agent_session_entry(sid, path, old_path, cancel)
            })
            .await
            .unwrap_or_else(|_| {
                Err(hortus_ffi::CoreError::Failure {
                    kind: "history.detail_thread_error".into(),
                })
            });
            let Some(this) = weak.upgrade() else { return };
            if this.state.borrow().detail_gen != det_gen {
                return;
            }
            match res {
                Ok(detail) => Self::render_detail(&this, &sid_for_render, detail),
                Err(err) => {
                    clear_box(&this.detail_box);
                    this.detail_box.append(&dim_label(&fmt1(
                        Key::ChangesDetailFailed,
                        localize_core_error(&err.to_string()),
                    )));
                }
            }
        });
    }

    fn render_detail(inner: &Rc<ChangesPanelInner>, session_id: &str, detail: ReviewEntryDetail) {
        let entry = detail.entry.clone();
        let reason = Self::block_reason(inner, session_id, &affected_paths(&entry));
        let session_id = session_id.to_string();
        let detail_arc = Arc::new(detail);
        inner.state.borrow_mut().detail = Some(Arc::clone(&detail_arc));
        let weak = Rc::downgrade(inner);
        render_entry_detail(
            &inner.detail_box,
            &detail_arc,
            Rc::new(move |hunk_idx, hunk| {
                if let Some(this) = weak.upgrade() {
                    Self::rollback_hunk_impl(
                        &this,
                        session_id.clone(),
                        entry.clone(),
                        hunk_idx,
                        hunk,
                    );
                }
            }),
        );
        Self::set_detail_buttons(inner.detail_box.upcast_ref(), reason);
    }

    fn set_detail_buttons(widget: &gtk4::Widget, reason: Option<Key>) {
        if let Some(button) = widget.downcast_ref::<gtk4::Button>() {
            button.set_sensitive(reason.is_none());
            button.set_tooltip_text(reason.map(tr));
            return;
        }
        let mut child = widget.first_child();
        while let Some(w) = child {
            child = w.next_sibling();
            Self::set_detail_buttons(&w, reason);
        }
    }

    fn block_reason(inner: &Rc<ChangesPanelInner>, sid: &str, paths: &[String]) -> Option<Key> {
        let st = inner.state.borrow();
        let active = |s: &str| matches!(s, "preparing" | "running");
        if st.sessions.iter().any(|s| s.id == sid && active(&s.state))
            || st
                .summary
                .as_ref()
                .is_some_and(|s| s.session_id == sid && active(&s.state))
        {
            return Some(Key::AgentHistoryActive);
        }
        let callbacks = st.callbacks.clone();
        drop(st);
        callbacks
            .filter(|cb| paths.iter().any(|path| (cb.is_dirty)(path)))
            .map(|_| Key::ChangesDirtyEditor)
    }

    fn allow_rollback(inner: &Rc<ChangesPanelInner>, sid: &str, paths: &[String]) -> bool {
        if let Some(reason) = Self::block_reason(inner, sid, paths) {
            let message = tr(reason).to_string();
            let callbacks = {
                let mut st = inner.state.borrow_mut();
                st.last_error = Some(message.clone());
                st.callbacks.clone()
            };
            if let Some(cb) = callbacks {
                (cb.on_toast)(message);
            }
            return false;
        }
        true
    }

    fn rollback_temp_dir(inner: &Rc<ChangesPanelInner>) -> Option<String> {
        let st = inner.state.borrow();
        let vault_root = st.vault_root.as_deref()?;
        let dir = save_temp_for(&st.temp_dir, vault_root, "").ok()?;
        Some(dir.to_string_lossy().into_owned())
    }

    fn expectation_for(entry: &ReviewEntryInfo) -> RollbackExpectationInfo {
        RollbackExpectationInfo {
            path: entry.id.clone(),
            old_path: entry.old_path.clone(),
            new_path: entry.new_path.clone(),
            change: entry.change.clone(),
            expected_before: entry.before_digest.clone(),
            expected_after: entry.after_digest.clone(),
        }
    }

    fn rollback_hunk_impl(
        inner: &Rc<ChangesPanelInner>,
        session_id: String,
        entry: ReviewEntryInfo,
        hunk_index: u32,
        hunk: ReviewDiffHunk,
    ) {
        let (core, expected_vault, expected_gen) = {
            let st = inner.state.borrow();
            let belongs = st.sessions.iter().any(|s| s.id == session_id)
                || st
                    .summary
                    .as_ref()
                    .is_some_and(|s| s.session_id == session_id);
            if !belongs {
                return;
            }
            let (Some(core), Some(vault)) = (st.core.clone(), st.vault_root.clone()) else {
                return;
            };
            (core, vault, st.rollback_gen)
        };
        let affected = affected_paths(&entry);
        if !Self::allow_rollback(inner, &session_id, &affected) {
            return;
        }
        let temp = Self::rollback_temp_dir(inner);
        let expectation = Self::expectation_for(&entry);
        let cancel = ReviewCancellation::new();
        let weak = Rc::downgrade(inner);

        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || {
                core.rollback_agent_session_hunk(
                    session_id,
                    entry.id,
                    entry.old_path,
                    expectation,
                    hunk_index,
                    hunk,
                    temp,
                    cancel,
                )
            })
            .await
            .unwrap_or_else(|_| {
                Err(hortus_ffi::CoreError::Failure {
                    kind: "history.rollback_thread_error".into(),
                })
            });
            let Some(this) = weak.upgrade() else { return };
            Self::handle_single_rollback_result(
                &this,
                &expected_vault,
                expected_gen,
                res,
                affected,
            );
        });
    }

    fn rollback_entry_impl(
        inner: &Rc<ChangesPanelInner>,
        session_id: String,
        entry: ReviewEntryInfo,
    ) {
        let (core, expected_vault, expected_gen) = {
            let st = inner.state.borrow();
            let belongs = st.sessions.iter().any(|s| s.id == session_id)
                || st
                    .summary
                    .as_ref()
                    .is_some_and(|s| s.session_id == session_id);
            if !belongs {
                return;
            }
            let (Some(core), Some(vault)) = (st.core.clone(), st.vault_root.clone()) else {
                return;
            };
            (core, vault, st.rollback_gen)
        };
        let affected = affected_paths(&entry);
        if !Self::allow_rollback(inner, &session_id, &affected) {
            return;
        }
        let temp = Self::rollback_temp_dir(inner);
        let expectation = Self::expectation_for(&entry);
        let cancel = ReviewCancellation::new();

        let weak = Rc::downgrade(inner);
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || {
                core.rollback_agent_session_entry(session_id, expectation, temp, cancel)
            })
            .await
            .unwrap_or_else(|_| {
                Err(hortus_ffi::CoreError::Failure {
                    kind: "history.rollback_thread_error".into(),
                })
            });
            let Some(this) = weak.upgrade() else { return };
            Self::handle_single_rollback_result(
                &this,
                &expected_vault,
                expected_gen,
                res,
                affected,
            );
        });
    }

    fn handle_single_rollback_result(
        inner: &Rc<ChangesPanelInner>,
        expected_vault: &str,
        expected_gen: u64,
        res: Result<(), hortus_ffi::CoreError>,
        affected: Vec<String>,
    ) {
        {
            let st = inner.state.borrow();
            if st.vault_root.as_deref() != Some(expected_vault) || st.rollback_gen != expected_gen {
                return;
            }
        }
        match res {
            Ok(()) => {
                let cbs = {
                    let mut st = inner.state.borrow_mut();
                    st.last_error = None;
                    st.last_rollback_report = Some("reverted".into());
                    st.callbacks.clone()
                };
                if let Some(ref cbs) = cbs {
                    (cbs.on_toast)(tr(Key::ChangesRestoredToast).into());
                    (cbs.on_rolled_back)(affected);
                }
                Self::refresh_impl(inner);
            }
            Err(err) => {
                let code = err.to_string();
                let cbs = {
                    let mut st = inner.state.borrow_mut();
                    st.last_error = Some(code.clone());
                    st.callbacks.clone()
                };
                let msg = if code == "history.review_stale" {
                    tr(Key::ChangesStaleToast).into()
                } else {
                    fmt1(Key::ChangesRestoreFailed, localize_core_error(&code))
                };
                if let Some(ref cbs) = cbs {
                    (cbs.on_toast)(msg);
                }
            }
        }
    }

    fn freeze(inner: &Rc<ChangesPanelInner>) -> Option<PendingRollback> {
        let st = inner.state.borrow();
        let summary = st.summary.as_ref()?;
        if summary.entries.is_empty()
            || st.selected_session_id.as_ref() != Some(&summary.session_id)
        {
            return None;
        }
        Some(PendingRollback {
            vault: st.vault_root.clone()?,
            session_id: summary.session_id.clone(),
            paths: summary.entries.iter().flat_map(affected_paths).collect(),
            expectations: summary.entries.iter().map(Self::expectation_for).collect(),
        })
    }

    fn prompt_rollback_session(inner: &Rc<ChangesPanelInner>) {
        let Some(pending) = Self::freeze(inner) else {
            return;
        };
        if !Self::allow_rollback(inner, &pending.session_id, &pending.paths) {
            return;
        }
        let count = pending.expectations.len();
        let cbs = inner.state.borrow().callbacks.clone();
        let Some(win) = cbs.and_then(|cb| (cb.parent_window)()) else {
            return;
        };
        let dialog = adw::AlertDialog::builder()
            .heading(tr(Key::ChangesRestoreAllHeading))
            .body(fmt1(Key::ChangesRestoreAllBody, count))
            .build();
        dialog.add_response("cancel", tr(Key::Cancel));
        dialog.add_response("rollback", tr(Key::ChangesRestoreAllConfirm));
        dialog.set_response_appearance("rollback", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let expected_context_gen = inner.state.borrow().context_gen;
        let weak = Rc::downgrade(inner);
        dialog.connect_response(None, move |_, resp| {
            let Some(this) = weak.upgrade() else { return };
            this.state.borrow_mut().active_dialog = None;
            if this.state.borrow().context_gen != expected_context_gen {
                return;
            }
            if resp == "rollback" {
                Self::rollback_session_impl(&this, pending.clone());
            }
        });
        Self::present_dialog(inner, &dialog, &win);
    }

    fn rollback_session_impl(inner: &Rc<ChangesPanelInner>, pending: PendingRollback) {
        let PendingRollback {
            vault,
            session_id,
            expectations,
            paths,
        } = pending;
        let (core, expected_gen) = {
            let st = inner.state.borrow();
            if st.vault_root.as_ref() != Some(&vault) {
                return;
            }
            let Some(core) = st.core.clone() else {
                return;
            };
            (core, st.rollback_gen)
        };
        if !Self::allow_rollback(inner, &session_id, &paths) {
            return;
        }
        let temp = Self::rollback_temp_dir(inner);
        let cancel = ReviewCancellation::new();
        let weak = Rc::downgrade(inner);
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || {
                core.rollback_agent_session(session_id, expectations, temp, cancel)
            })
            .await
            .unwrap_or_else(|_| {
                Err(hortus_ffi::CoreError::Failure {
                    kind: "history.rollback_thread_error".into(),
                })
            });
            let Some(this) = weak.upgrade() else { return };
            {
                let st = this.state.borrow();
                if st.vault_root.as_deref() != Some(vault.as_str())
                    || st.rollback_gen != expected_gen
                {
                    return;
                }
            }
            match res {
                Ok(report) => Self::handle_session_rollback_report(&this, report),
                Err(err) => {
                    let cbs = {
                        let mut st = this.state.borrow_mut();
                        st.last_error = Some(err.to_string());
                        st.callbacks.clone()
                    };
                    if let Some(ref cbs) = cbs {
                        (cbs.on_toast)(fmt1(
                            Key::ChangesSessionRestoreFailed,
                            localize_core_error(&err.to_string()),
                        ));
                    }
                }
            }
        });
    }

    fn handle_session_rollback_report(
        inner: &Rc<ChangesPanelInner>,
        report: SessionRollbackReportInfo,
    ) {
        let msg = fmt3(
            Key::ChangesRestoreReportSummary,
            report.reverted_paths.len(),
            report.skipped_stale.len(),
            report.failed.len(),
        );
        let cbs = {
            let mut st = inner.state.borrow_mut();
            st.last_rollback_report = Some(msg.clone());
            st.callbacks.clone()
        };
        let parent = cbs.as_ref().and_then(|c| (c.parent_window)());
        if (!report.skipped_stale.is_empty() || !report.failed.is_empty())
            && let Some(win) = parent
        {
            let mut detail = String::from(&msg);
            if !report.skipped_stale.is_empty() {
                detail.push_str(tr(Key::ChangesReportStaleHeader));
                for item in &report.skipped_stale {
                    detail.push_str(&format!(
                        "· {} ({})\n",
                        item.path,
                        localize_core_error(&item.reason)
                    ));
                }
            }
            if !report.failed.is_empty() {
                detail.push_str(tr(Key::ChangesReportFailedHeader));
                for item in &report.failed {
                    detail.push_str(&format!(
                        "· {} ({})\n",
                        item.path,
                        localize_core_error(&item.reason)
                    ));
                }
            }
            let alert = adw::AlertDialog::builder()
                .heading(tr(Key::ChangesReportHeading))
                .body(detail)
                .build();
            alert.add_response("ok", tr(Key::BtnOk));
            alert.set_default_response(Some("ok"));
            let weak_alert = Rc::downgrade(inner);
            alert.connect_response(None, move |_, _| {
                if let Some(this) = weak_alert.upgrade() {
                    this.state.borrow_mut().active_dialog = None;
                }
            });
            Self::present_dialog(inner, &alert, &win);
        }
        if let Some(ref cbs) = cbs {
            (cbs.on_toast)(msg);
            if !report.reverted_paths.is_empty() {
                (cbs.on_rolled_back)(report.reverted_paths);
            }
        }
        Self::refresh_impl(inner);
    }

    fn prompt_delete_session(inner: &Rc<ChangesPanelInner>) {
        let (sid, cbs, expected_context_gen) = {
            let st = inner.state.borrow();
            (
                st.selected_session_id.clone(),
                st.callbacks.clone(),
                st.context_gen,
            )
        };
        let active = sid
            .as_deref()
            .is_some_and(|id| Self::is_session_active(inner, id));
        if active {
            if let Some(ref cbs) = cbs {
                (cbs.on_toast)(tr(Key::ChangesDeleteRunningBlocked).into());
            }
            return;
        }
        let parent = cbs.as_ref().and_then(|c| (c.parent_window)());
        let (Some(sid), Some(win)) = (sid, parent) else {
            return;
        };
        let dialog = adw::AlertDialog::builder()
            .heading(tr(Key::ChangesDeleteHeading))
            .body(tr(Key::ChangesDeleteBody))
            .build();
        dialog.add_response("cancel", tr(Key::Cancel));
        dialog.add_response("delete", tr(Key::ChangesDeleteConfirm));
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(inner);
        dialog.connect_response(None, move |_, resp| {
            let Some(this) = weak.upgrade() else { return };
            this.state.borrow_mut().active_dialog = None;
            if this.state.borrow().context_gen != expected_context_gen {
                return;
            }
            if resp == "delete" {
                Self::delete_session_impl(&this, sid.clone());
            }
        });
        Self::present_dialog(inner, &dialog, &win);
    }

    fn delete_session_impl(inner: &Rc<ChangesPanelInner>, session_id: String) {
        if Self::is_session_active(inner, &session_id) {
            let cbs = {
                let mut st = inner.state.borrow_mut();
                st.last_error = Some("history.session_active".into());
                st.callbacks.clone()
            };
            if let Some(ref cbs) = cbs {
                (cbs.on_toast)(tr(Key::ChangesDeleteRunningBlocked).into());
            }
            return;
        }
        let (core, expected_context_gen, expected_vault) = {
            let st = inner.state.borrow();
            (st.core.clone(), st.context_gen, st.vault_root.clone())
        };
        let Some(core) = core else {
            return;
        };
        let weak = Rc::downgrade(inner);
        let target_sid = session_id.clone();
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || core.delete_agent_session_checked(session_id))
                .await
                .unwrap_or_else(|_| {
                    Err(hortus_ffi::CoreError::Failure {
                        kind: "history.delete_thread_error".into(),
                    })
                });
            let Some(this) = weak.upgrade() else { return };
            {
                let st = this.state.borrow();
                if st.context_gen != expected_context_gen || st.vault_root != expected_vault {
                    return;
                }
            }
            match res {
                Ok(_) => {
                    let cbs = {
                        let mut st = this.state.borrow_mut();
                        if st.selected_session_id.as_deref() == Some(target_sid.as_str()) {
                            st.selected_session_id = None;
                        }
                        st.callbacks.clone()
                    };
                    if let Some(ref cbs) = cbs {
                        (cbs.on_toast)(tr(Key::ChangesDeletedToast).into());
                    }
                    Self::refresh_impl(&this);
                }
                Err(err) => {
                    let cbs = {
                        let mut st = this.state.borrow_mut();
                        st.last_error = Some(err.to_string());
                        st.callbacks.clone()
                    };
                    if let Some(ref cbs) = cbs {
                        (cbs.on_toast)(fmt1(
                            Key::ChangesDeleteFailed,
                            localize_core_error(&err.to_string()),
                        ));
                    }
                }
            }
        });
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn test_delete_btn_sensitive(&self) -> bool {
        self.inner.delete_btn.is_sensitive()
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn test_selected_session_id(&self) -> Option<String> {
        self.inner.state.borrow().selected_session_id.clone()
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn test_has_active_dialog(&self) -> bool {
        self.inner
            .state
            .borrow()
            .active_dialog
            .as_ref()
            .and_then(|w| w.upgrade())
            .is_some()
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn test_apply_session_list(&self, sessions: Vec<AgentSessionInfo>) {
        Self::apply_session_list(&self.inner, sessions);
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn test_try_delete_selected(&self) {
        Self::prompt_delete_session(&self.inner);
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn test_delete_session_direct(&self, id: &str) {
        Self::delete_session_impl(&self.inner, id.to_string());
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn select_session(&self, id: &str) {
        self.inner.state.borrow_mut().selected_session_id = Some(id.to_string());
        ChangesPanel::review_selected_session(&self.inner, id);
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn test_last_error(&self) -> Option<String> {
        self.inner.state.borrow().last_error.clone()
    }
}

#[cfg(feature = "automation")]
impl ChangesPanel {
    pub fn sessions(&self) -> Vec<Arc<AgentSessionInfo>> {
        self.inner.state.borrow().sessions.clone()
    }

    pub fn summary_snapshot(&self) -> Option<Arc<SessionReviewSummary>> {
        self.inner.state.borrow().summary.clone()
    }

    pub fn select_entry(&self, entry_id: &str) -> bool {
        let Some(summary) = self.inner.state.borrow().summary.clone() else {
            return false;
        };
        let Some(entry) = summary.entries.iter().find(|e| e.id == entry_id).cloned() else {
            return false;
        };
        ChangesPanel::load_entry_detail(&self.inner, &summary.session_id, &entry);
        true
    }

    pub fn detail_snapshot(&self) -> Option<Arc<ReviewEntryDetail>> {
        self.inner.state.borrow().detail.clone()
    }

    pub fn rollback_hunk_now(&self, hunk_index: u32) -> bool {
        let (sid, detail) = {
            let st = self.inner.state.borrow();
            (st.selected_session_id.clone(), st.detail.clone())
        };
        let (Some(sid), Some(detail)) = (sid, detail) else {
            return false;
        };
        let Some(hunk) = detail.hunks.get(hunk_index as usize).cloned() else {
            return false;
        };
        ChangesPanel::rollback_hunk_impl(&self.inner, sid, detail.entry.clone(), hunk_index, hunk);
        true
    }

    pub fn rollback_entry_now(&self, entry_id: &str) -> bool {
        let (sid, summary) = {
            let st = self.inner.state.borrow();
            (st.selected_session_id.clone(), st.summary.clone())
        };
        let (Some(sid), Some(summary)) = (sid, summary) else {
            return false;
        };
        let Some(entry) = summary.entries.iter().find(|e| e.id == entry_id).cloned() else {
            return false;
        };
        ChangesPanel::rollback_entry_impl(&self.inner, sid, entry);
        true
    }

    pub fn rollback_session_now(&self) -> bool {
        let Some(pending) = Self::freeze(&self.inner) else {
            return false;
        };
        ChangesPanel::rollback_session_impl(&self.inner, pending);
        true
    }

    pub fn delete_session_now(&self, id: &str) {
        ChangesPanel::delete_session_impl(&self.inner, id.to_string());
    }

    pub fn last_error(&self) -> Option<String> {
        self.inner.state.borrow().last_error.clone()
    }

    pub fn last_rollback_report(&self) -> Option<String> {
        self.inner.state.borrow().last_rollback_report.clone()
    }

    pub fn title_text(&self) -> String {
        self.inner.title_lbl.text().to_string()
    }
}

fn short_id(id: &str) -> &str {
    if id.len() > 8 { &id[..8] } else { id }
}

fn state_label(state: &str) -> &'static str {
    match state {
        "preparing" => tr(Key::StatePreparing),
        "ready" => tr(Key::StateReady),
        "running" => tr(Key::StateRunning),
        "exited" => tr(Key::StateExited),
        "interrupted" => tr(Key::StateInterrupted),
        "cancelled" => tr(Key::StateCancelled),
        "failed" => tr(Key::StateFailed),
        _ => tr(Key::StateUnknown),
    }
}

fn change_badge(change: &str) -> &'static str {
    match change {
        "added" => tr(Key::ChangeAdded),
        "modified" => tr(Key::ChangeModified),
        "deleted" => tr(Key::ChangeDeleted),
        "renamed" => tr(Key::ChangeRenamed),
        "type_changed" => tr(Key::ChangeTypeChanged),
        _ => tr(Key::ChangeOther),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_panel_drops_without_reference_cycle() {
        crate::platform::style::run_on_gtk_test_thread(
            "changes_panel_drops_without_reference_cycle",
            || {
                let panel = ChangesPanel::new();
                let weak = Rc::downgrade(&panel.inner);
                assert_eq!(weak.strong_count(), 1);
                drop(panel);
                assert_eq!(weak.strong_count(), 0);
            },
        );
    }

    #[test]
    fn l17b_f31_changes_panel_callbacks_release_state_borrow_before_invoke() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l17b_f31_changes_panel_callbacks_release_state_borrow_before_invoke",
            || {
                let panel = ChangesPanel::new();
                let hits = Rc::new(std::cell::Cell::new(0usize));
                let panel_re1 = panel.clone();
                let panel_re2 = panel.clone();
                let hits1 = Rc::clone(&hits);
                let hits2 = Rc::clone(&hits);
                panel.set_callbacks(ChangesCallbacks {
                    is_dirty: Rc::new(|_| false),
                    on_open_note: Rc::new(|_| {}),
                    on_rolled_back: Rc::new(move |_| {
                        hits1.set(hits1.get() + 1);
                        let _ = panel_re1.inner.state.borrow_mut();
                    }),
                    on_toast: Rc::new(move |_| {
                        hits2.set(hits2.get() + 1);
                        let _ = panel_re2.inner.state.borrow_mut();
                    }),
                    parent_window: Rc::new(|| None),
                    active_live_session_ids: Rc::new(BTreeSet::new),
                });

                {
                    let mut st = panel.inner.state.borrow_mut();
                    st.vault_root = Some("/tmp/test-vault".into());
                }
                let expected_gen = panel.inner.state.borrow().rollback_gen;
                ChangesPanel::handle_single_rollback_result(
                    &panel.inner,
                    "/tmp/test-vault",
                    expected_gen,
                    Ok(()),
                    vec!["note.md".into()],
                );
                ChangesPanel::handle_single_rollback_result(
                    &panel.inner,
                    "/tmp/test-vault",
                    expected_gen,
                    Err(hortus_ffi::CoreError::Failure {
                        kind: "history.review_stale".into(),
                    }),
                    Vec::new(),
                );
                assert_eq!(hits.get(), 3);
            },
        );
    }
}
