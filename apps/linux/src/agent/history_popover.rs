// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 历史可恢复会话弹层：按需异步读取当前知识库含 `external_session_id` 的结构化会话列表，
//! 点击任意条目回调主面板走快照硬闸门 + `AgentRuntime::resume`。

use crate::agent::protocol_bridge::parse_profile_adapter;
use crate::i18n::{Key, tr};
use crate::knowledge::widgets::{clear_box, dim_label};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::Adapter;
use hortus_ffi::WorkspaceCore;
use hortus_history::{SessionRecord, SessionState};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
struct HistoryPopoverState {
    core: Option<Arc<WorkspaceCore>>,
    vault_root: Option<String>,
    on_resume: Option<Rc<dyn Fn(SessionRecord)>>,
    load_gen: u64,
    records: Vec<SessionRecord>,
}

struct HistoryPopoverInner {
    popover: gtk4::Popover,
    list_box: gtk4::Box,
    state: RefCell<HistoryPopoverState>,
}

#[derive(Clone)]
pub struct HistoryPopover {
    inner: Rc<HistoryPopoverInner>,
}

impl Default for HistoryPopover {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryPopover {
    pub fn new() -> Self {
        let popover = gtk4::Popover::new();
        popover.set_has_arrow(true);

        let container = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        container.set_margin_top(8);
        container.set_margin_bottom(8);
        container.set_margin_start(8);
        container.set_margin_end(8);
        container.set_width_request(280);

        let title = gtk4::Label::new(Some(tr(Key::AgentHistoryTitle)));
        title.add_css_class("caption");
        title.add_css_class("dim-label");
        title.set_xalign(0.0);
        container.append(&title);

        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .max_content_height(300)
            .propagate_natural_height(true)
            .build();
        let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        scroll.set_child(Some(&list_box));
        container.append(&scroll);
        popover.set_child(Some(&container));

        let inner = Rc::new(HistoryPopoverInner {
            popover,
            list_box,
            state: RefCell::new(HistoryPopoverState::default()),
        });
        let panel = Self { inner };

        let weak = Rc::downgrade(&panel.inner);
        panel.inner.popover.connect_show(move |_| {
            if let Some(inner) = weak.upgrade() {
                (HistoryPopover { inner }).reload();
            }
        });

        panel
    }

    pub fn popover(&self) -> &gtk4::Popover {
        &self.inner.popover
    }

    pub fn set_on_resume(&self, cb: Rc<dyn Fn(SessionRecord)>) {
        self.inner.state.borrow_mut().on_resume = Some(cb);
    }

    pub fn set_context(&self, core: Arc<WorkspaceCore>, vault_root: Option<String>) {
        let mut st = self.inner.state.borrow_mut();
        st.core = Some(core);
        st.vault_root = vault_root;
        st.load_gen = st.load_gen.wrapping_add(1);
        st.records.clear();
        drop(st);
        clear_box(&self.inner.list_box);
    }

    pub fn clear_for_vault_switch(&self) {
        let mut st = self.inner.state.borrow_mut();
        st.vault_root = None;
        st.load_gen = st.load_gen.wrapping_add(1);
        st.records.clear();
        drop(st);
        self.inner.popover.popdown();
        clear_box(&self.inner.list_box);
    }

    pub fn teardown(&self) {
        self.inner.popover.popdown();
        {
            let mut st = self.inner.state.borrow_mut();
            st.load_gen = st.load_gen.wrapping_add(1);
            st.core = None;
            st.vault_root = None;
            st.on_resume = None;
            st.records.clear();
        }
        clear_box(&self.inner.list_box);
    }

    pub fn reload(&self) {
        let (core, vault_root, gen_id) = {
            let mut st = self.inner.state.borrow_mut();
            st.load_gen = st.load_gen.wrapping_add(1);
            st.records.clear();
            (st.core.clone(), st.vault_root.clone(), st.load_gen)
        };
        clear_box(&self.inner.list_box);

        let (Some(core), Some(vault_root)) = (core, vault_root) else {
            self.inner
                .list_box
                .append(&dim_label(tr(Key::AgentHistoryEmpty)));
            return;
        };

        self.inner
            .list_box
            .append(&dim_label(tr(Key::AgentHistoryLoading)));

        let weak = Rc::downgrade(&self.inner);
        glib::MainContext::default().spawn_local(async move {
            let loaded = gio::spawn_blocking(move || {
                core.list_agent_sessions_full(Some(vault_root))
                    .map(filter_recoverable_sessions)
            })
            .await
            .unwrap_or_else(|_| Ok(Vec::new()));

            let Some(inner) = weak.upgrade() else { return };
            if inner.state.borrow().load_gen != gen_id {
                return;
            }
            let this = HistoryPopover { inner };
            match loaded {
                Ok(records) => this.render_records(records),
                Err(_) => this.render_records(Vec::new()),
            }
        });
    }

    fn render_records(&self, records: Vec<SessionRecord>) {
        clear_box(&self.inner.list_box);
        self.inner.state.borrow_mut().records = records.clone();

        if records.is_empty() {
            self.inner
                .list_box
                .append(&dim_label(tr(Key::AgentHistoryEmpty)));
            return;
        }

        for rec in records {
            let row = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            row.set_hexpand(true);

            let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let ts = gtk4::Label::new(Some(&format_session_time(rec.created_at_ms)));
            ts.set_xalign(0.0);
            ts.set_hexpand(true);

            let proto_text = match parse_profile_adapter(rec.adapter.as_deref()) {
                Some(Adapter::Acp) => "ACP",
                Some(Adapter::Codex) => "Codex",
                None => "",
            };
            let proto = gtk4::Label::new(Some(proto_text));
            proto.add_css_class("hortus-agent-badge-muted");

            let state_lbl = gtk4::Label::new(Some(localize_history_state(rec.state)));
            state_lbl.add_css_class("caption");
            state_lbl.add_css_class("dim-label");

            top.append(&ts);
            if !proto_text.is_empty() {
                top.append(&proto);
            }
            top.append(&state_lbl);

            let short_ext = short_session_id(rec.external_session_id.as_deref().unwrap_or(""));
            let sub = gtk4::Label::new(Some(&short_ext));
            sub.add_css_class("caption");
            sub.add_css_class("dim-label");
            sub.set_xalign(0.0);

            row.append(&top);
            row.append(&sub);

            let btn = gtk4::Button::new();
            btn.add_css_class("flat");
            btn.add_css_class("hortus-agent-history-row");
            btn.set_child(Some(&row));

            let weak = Rc::downgrade(&self.inner);
            let record_for_click = rec.clone();
            btn.connect_clicked(move |_| {
                let Some(inner) = weak.upgrade() else { return };
                inner.popover.popdown();
                let cb = inner.state.borrow().on_resume.clone();
                if let Some(cb) = cb {
                    cb(record_for_click.clone());
                }
            });

            self.inner.list_box.append(&btn);
        }
    }

    #[cfg(test)]
    pub fn records(&self) -> Vec<SessionRecord> {
        self.inner.state.borrow().records.clone()
    }
}

/// 仅保留具备有效协议适配器（`acp` / `codex`）与非空 `external_session_id` 的历史会话。
pub fn filter_recoverable_sessions(records: Vec<SessionRecord>) -> Vec<SessionRecord> {
    records
        .into_iter()
        .filter(|rec| {
            parse_profile_adapter(rec.adapter.as_deref()).is_some()
                && rec
                    .external_session_id
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|id| !id.is_empty())
        })
        .collect()
}

pub fn short_session_id(raw: &str) -> String {
    let trimmed = raw.trim();
    let prefix: String = trimmed.chars().take(8).collect();
    if trimmed.chars().count() > 8 {
        format!("{prefix}…")
    } else {
        prefix
    }
}

fn format_session_time(created_at_ms: i64) -> String {
    glib::DateTime::from_unix_utc(created_at_ms / 1000)
        .and_then(|dt| dt.to_local())
        .and_then(|dt| dt.format("%m-%d %H:%M"))
        .map(|s| s.to_string())
        .unwrap_or_else(|_| created_at_ms.to_string())
}

fn localize_history_state(state: SessionState) -> &'static str {
    match state {
        SessionState::Preparing => tr(Key::StatePreparing),
        SessionState::Ready => tr(Key::StateReady),
        SessionState::Running => tr(Key::StateRunning),
        SessionState::Exited => tr(Key::StateExited),
        SessionState::Interrupted => tr(Key::StateInterrupted),
        SessionState::Cancelled => tr(Key::StateCancelled),
        SessionState::Failed => tr(Key::StateFailed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record(id: &str, adapter: Option<&str>, external: Option<&str>) -> SessionRecord {
        SessionRecord {
            format: 1,
            id: id.into(),
            vault: "/tmp/vault".into(),
            created_at_ms: 1_700_000_000_000,
            started_at_ms: None,
            ended_at_ms: None,
            state: SessionState::Exited,
            snapshot: "snapshot".into(),
            stats: None,
            exit_code: Some(0),
            error: None,
            adapter: adapter.map(str::to_string),
            external_session_id: external.map(str::to_string),
            profile_id: None,
            title: None,
            updated_at_ms: None,
        }
    }

    #[test]
    fn filter_recoverable_sessions_keeps_only_structured_with_external_id() {
        let records = vec![
            sample_record("1", Some("acp"), Some("acp-ext-123456789")),
            sample_record("2", Some("codex"), Some("codex-thread-99")),
            sample_record("3", None, Some("orphan-id")),
            sample_record("4", Some("acp"), None),
            sample_record("5", Some("acp"), Some("   ")),
            sample_record("6", Some("terminal"), Some("term-1")),
        ];
        let filtered = filter_recoverable_sessions(records);
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].id, "1");
        assert_eq!(filtered[1].id, "2");
        assert_eq!(short_session_id("acp-ext-123456789"), "acp-ext-…");
    }
}
