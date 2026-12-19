// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 历史可恢复会话弹层：按需异步加载完整历史（按协议、配置档及外部 ID 去重、附带 `profile_id` /
//! `title` / `updated_at_ms` / `has_transcript`），展示人类可读标题、配置档或协议标签及本地时间，
//! 点击任意条目回调主面板走原位复用快照 + 双层历史回放。

use crate::agent::protocol_bridge::parse_profile_adapter;
use crate::i18n::{Key, tr};
use crate::knowledge::widgets::{clear_box, dim_label};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::Adapter;
use hortus_ffi::{AgentSessionDetailInfo, WorkspaceCore};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
struct HistoryPopoverState {
    core: Option<Arc<WorkspaceCore>>,
    vault_root: Option<String>,
    profile_names: HashMap<String, String>,
    on_resume: Option<Rc<dyn Fn(AgentSessionDetailInfo)>>,
    load_gen: u64,
    records: Vec<AgentSessionDetailInfo>,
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
        popover.add_css_class("hortus-agent-composer-popover");
        popover.set_has_arrow(true);

        let container = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        container.set_margin_top(6);
        container.set_margin_bottom(6);
        container.set_margin_start(6);
        container.set_margin_end(6);
        container.set_width_request(280);

        let title = gtk4::Label::new(Some(tr(Key::AgentHistoryTitle)));
        title.add_css_class("hortus-agent-popover-section");
        title.set_xalign(0.0);
        container.append(&title);

        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .max_content_height(300)
            .propagate_natural_height(true)
            .build();
        let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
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

    pub fn set_on_resume(&self, cb: Rc<dyn Fn(AgentSessionDetailInfo)>) {
        self.inner.state.borrow_mut().on_resume = Some(cb);
    }

    pub fn set_profile_names(&self, names: HashMap<String, String>) {
        self.inner.state.borrow_mut().profile_names = names;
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
            st.profile_names.clear();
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
            let loaded = gio::spawn_blocking(move || load_profile_history(&core, vault_root))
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

    fn render_records(&self, records: Vec<AgentSessionDetailInfo>) {
        clear_box(&self.inner.list_box);
        let profile_names = {
            let mut st = self.inner.state.borrow_mut();
            st.records = records.clone();
            st.profile_names.clone()
        };

        if records.is_empty() {
            self.inner
                .list_box
                .append(&dim_label(tr(Key::AgentHistoryEmpty)));
            return;
        }

        for rec in records {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            row.set_hexpand(true);
            row.set_valign(gtk4::Align::Center);

            let col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            col.set_hexpand(true);

            let display_title = history_display_title(&rec);
            let title_lbl = gtk4::Label::new(Some(&display_title));
            title_lbl.add_css_class("hortus-agent-history-title");
            title_lbl.set_xalign(0.0);
            title_lbl.set_hexpand(true);
            title_lbl.set_single_line_mode(true);
            title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            title_lbl.set_tooltip_text(Some(&display_title));

            let ts_ms = rec.updated_at_ms.unwrap_or(rec.base.created_at_ms);
            let sub_text = format!(
                "{} · {}",
                format_session_time(ts_ms),
                localize_history_state(&rec.base.state)
            );
            let sub_lbl = gtk4::Label::new(Some(&sub_text));
            sub_lbl.add_css_class("caption");
            sub_lbl.add_css_class("dim-label");
            sub_lbl.set_xalign(0.0);
            sub_lbl.set_single_line_mode(true);
            sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

            col.append(&title_lbl);
            col.append(&sub_lbl);
            row.append(&col);

            let badge_text = history_badge_label(&rec, &profile_names);
            if !badge_text.is_empty() {
                let badge = gtk4::Label::new(Some(&badge_text));
                badge.add_css_class("hortus-agent-popover-tag");
                badge.set_valign(gtk4::Align::Center);
                badge.set_single_line_mode(true);
                badge.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                badge.set_max_width_chars(14);
                row.append(&badge);
            }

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
    pub fn records(&self) -> Vec<AgentSessionDetailInfo> {
        self.inner.state.borrow().records.clone()
    }

    #[cfg(test)]
    pub fn list_box(&self) -> &gtk4::Box {
        &self.inner.list_box
    }
}

// list_agent_sessions_detail 在返回前已按协议和外部 ID 合并了记录。
// 从完整列表取回快照路径和状态，再附上同一本地 ID 的配置档及标题。
pub(crate) fn load_profile_history(
    core: &WorkspaceCore,
    vault: String,
) -> Result<Vec<AgentSessionDetailInfo>, hortus_ffi::CoreError> {
    let history = hortus_history::HistoryStore::new(core.data_directory());
    let mut records = Vec::new();
    for base in core.list_agent_sessions(Some(vault))? {
        if !base.usable {
            continue;
        }
        let Ok(record) = history.record(&base.id) else {
            continue;
        };
        if record.external_session_id.is_none() {
            continue;
        }
        records.push(AgentSessionDetailInfo {
            has_transcript: history.has_transcript(&base.id),
            base,
            adapter: record.adapter,
            external_session_id: record.external_session_id,
            profile_id: record.profile_id,
            updated_at_ms: record.updated_at_ms,
            title: record.title,
        });
    }
    let activity = |r: &AgentSessionDetailInfo| {
        std::cmp::Reverse(
            r.updated_at_ms
                .or(r.base.ended_at_ms)
                .or(r.base.started_at_ms)
                .unwrap_or(r.base.created_at_ms),
        )
    };
    records.sort_by_key(|r| (!r.has_transcript, activity(r)));
    let mut filtered = filter_recoverable_detail_sessions(records);
    filtered.sort_by_key(activity);
    Ok(filtered)
}

/// 仅保留具备有效协议适配器（`acp` / `codex`）与非空 `external_session_id` 的历史会话详情。
pub fn filter_recoverable_detail_sessions(
    records: Vec<AgentSessionDetailInfo>,
) -> Vec<AgentSessionDetailInfo> {
    let mut seen = std::collections::HashSet::new();
    records
        .into_iter()
        .filter(|rec| {
            parse_profile_adapter(rec.adapter.as_deref()).is_some()
                && rec
                    .external_session_id
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|id| {
                        !id.is_empty()
                            && seen.insert((
                                rec.profile_id.clone(),
                                rec.adapter.clone(),
                                id.to_owned(),
                            ))
                    })
        })
        .collect()
}

pub fn history_display_title(rec: &AgentSessionDetailInfo) -> String {
    if let Some(title) = rec
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return title.to_string();
    }
    short_session_id(rec.external_session_id.as_deref().unwrap_or(""))
}

pub fn history_badge_label(
    rec: &AgentSessionDetailInfo,
    profile_names: &HashMap<String, String>,
) -> String {
    if let Some(pid) = rec
        .profile_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Some(name) = profile_names.get(pid)
        && !name.trim().is_empty()
    {
        return name.trim().to_string();
    }
    match parse_profile_adapter(rec.adapter.as_deref()) {
        Some(Adapter::Acp) => "ACP".to_string(),
        Some(Adapter::Codex) => "Codex".to_string(),
        None => String::new(),
    }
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

pub fn format_session_time(timestamp_ms: i64) -> String {
    glib::DateTime::from_unix_utc(timestamp_ms / 1000)
        .and_then(|dt| dt.to_local())
        .and_then(|dt| dt.format("%m-%d %H:%M"))
        .map(|s| s.to_string())
        .unwrap_or_else(|_| timestamp_ms.to_string())
}

fn localize_history_state(state: &str) -> &'static str {
    match state.trim().to_ascii_lowercase().as_str() {
        "preparing" => tr(Key::StatePreparing),
        "ready" => tr(Key::StateReady),
        "running" => tr(Key::StateRunning),
        "exited" => tr(Key::StateExited),
        "interrupted" => tr(Key::StateInterrupted),
        "cancelled" => tr(Key::StateCancelled),
        _ => tr(Key::StateFailed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hortus_ffi::AgentSessionInfo;

    fn sample_detail(
        id: &str,
        adapter: Option<&str>,
        external: Option<&str>,
        profile_id: Option<&str>,
        title: Option<&str>,
    ) -> AgentSessionDetailInfo {
        AgentSessionDetailInfo {
            base: AgentSessionInfo {
                id: id.into(),
                vault: "/tmp/vault".into(),
                state: "exited".into(),
                snapshot_path: "/tmp/snap".into(),
                created_at_ms: 1_700_000_000_000,
                started_at_ms: None,
                ended_at_ms: None,
                entries: 1,
                bytes: 64,
                method: "copy".into(),
                error: None,
                usable: true,
                snapshot_at_ms: 1_700_000_000_000,
                exit_code: Some(0),
            },
            adapter: adapter.map(str::to_string),
            external_session_id: external.map(str::to_string),
            profile_id: profile_id.map(str::to_string),
            title: title.map(str::to_string),
            updated_at_ms: Some(1_700_000_120_000),
            has_transcript: true,
        }
    }

    #[test]
    fn filter_recoverable_detail_sessions_and_labels_prefer_title_and_profile_name() {
        let records = vec![
            sample_detail(
                "1",
                Some("acp"),
                Some("acp-ext-123456789"),
                Some("agy-1"),
                Some("Summarize architecture"),
            ),
            sample_detail("2", Some("codex"), Some("codex-thread-99"), None, None),
            sample_detail("3", None, Some("orphan-id"), None, None),
            sample_detail("4", Some("acp"), None, None, None),
            sample_detail("5", Some("acp"), Some("   "), None, None),
            sample_detail("6", Some("terminal"), Some("term-1"), None, None),
        ];
        let filtered = filter_recoverable_detail_sessions(records);
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].base.id, "1");
        assert_eq!(filtered[1].base.id, "2");
        assert_eq!(
            history_display_title(&filtered[0]),
            "Summarize architecture"
        );
        assert_eq!(history_display_title(&filtered[1]), "codex-th…");

        let names = HashMap::from([("agy-1".to_string(), "Antigravity CLI".to_string())]);
        assert_eq!(history_badge_label(&filtered[0], &names), "Antigravity CLI");
        assert_eq!(history_badge_label(&filtered[1], &names), "Codex");
        assert_eq!(short_session_id("acp-ext-123456789"), "acp-ext-…");
    }
}
