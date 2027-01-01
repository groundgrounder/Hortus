// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Agent composer slash command dispatch (`/model`, `/think`, `/mode`, `/stop`, `/clear`, `/settings`).

use crate::i18n::{Key, Lang, format_unknown_model, tr};
use crate::workspace::agent::{AgentPicker, EffortLevel, SlashCmd};
use crate::workspace::{SettingsTab, Workspace};
use hortus_agent::PermissionMode;

impl Workspace {
    pub fn execute_agent_slash_command(&mut self, input: &str) -> bool {
        let trimmed = input.trim();
        let mut parts = trimmed.split_whitespace();
        let Some(cmd) = parts.next() else {
            return false;
        };
        let rest = trimmed[cmd.len()..].trim();
        let arg = parts.next().map(str::to_ascii_lowercase);
        match cmd.to_ascii_lowercase().as_str() {
            "/model" => {
                self.agent.draft.clear();
                self.agent.picker = None;
                if rest.is_empty() {
                    self.toggle_agent_picker(AgentPicker::Model);
                } else if let Some(idx) = self.find_agent_model_match(rest) {
                    self.select_agent_model_option(idx);
                } else {
                    self.toast = Some(format_unknown_model(self.lang, rest));
                }
                true
            }
            "/think" | "/effort" => {
                self.agent.draft.clear();
                self.agent.picker = None;
                match arg.as_deref() {
                    Some(a) if a == "default" || a == tr(Lang::Zh, Key::AgentEffortDefault) => {
                        self.set_agent_effort(EffortLevel::Default);
                    }
                    Some(a) if a == "low" || a == tr(Lang::Zh, Key::AgentEffortLow) => {
                        self.set_agent_effort(EffortLevel::Low);
                    }
                    Some(a) if a == "medium" || a == tr(Lang::Zh, Key::AgentEffortMedium) => {
                        self.set_agent_effort(EffortLevel::Medium);
                    }
                    Some(a) if a == "high" || a == tr(Lang::Zh, Key::AgentEffortHigh) => {
                        self.set_agent_effort(EffortLevel::High);
                    }
                    _ => self.toggle_agent_picker(AgentPicker::Effort),
                }
                true
            }
            "/mode" => {
                self.agent.draft.clear();
                self.agent.picker = None;
                match arg.as_deref() {
                    Some(a)
                        if matches!(a, "ask" | "interactive")
                            || a == tr(Lang::Zh, Key::AgentPermAsk) =>
                    {
                        self.set_agent_permission_mode(PermissionMode::Interactive);
                    }
                    Some(a)
                        if matches!(a, "readonly" | "read-only" | "read")
                            || a == tr(Lang::Zh, Key::AgentPermReadOnly) =>
                    {
                        self.set_agent_permission_mode(PermissionMode::ReadOnly);
                    }
                    Some(a) if a == "auto" || a == tr(Lang::Zh, Key::AgentPermAuto) => {
                        self.set_agent_permission_mode(PermissionMode::AutoApprove);
                    }
                    _ => {
                        self.cycle_agent_permission_mode();
                    }
                }
                true
            }
            "/stop" | "/cancel" => {
                self.agent.draft.clear();
                self.agent.picker = None;
                if self.agent.active_turn.is_some() || self.agent.starting_cli() {
                    self.cancel_agent_turn();
                } else {
                    self.toast = Some(tr(self.lang, Key::AgentSlashStopIdle).to_owned());
                }
                true
            }
            "/clear" => {
                self.agent.draft.clear();
                self.agent.picker = None;
                self.clear_agent_conversation();
                true
            }
            "/settings" => {
                self.agent.draft.clear();
                self.agent.picker = None;
                self.open_settings(SettingsTab::Agent);
                true
            }
            _ => false,
        }
    }

    fn find_agent_model_match(&self, query: &str) -> Option<usize> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return None;
        }
        let opts = &self.agent.model_options;
        opts.iter()
            .position(|o| o.model_id.eq_ignore_ascii_case(&q))
            .or_else(|| {
                opts.iter().position(|o| {
                    o.display_short.eq_ignore_ascii_case(&q)
                        || o.display_full.eq_ignore_ascii_case(&q)
                        || o.profile_name.eq_ignore_ascii_case(&q)
                        || o.profile_id.eq_ignore_ascii_case(&q)
                })
            })
            .or_else(|| {
                opts.iter().position(|o| {
                    o.model_id.to_ascii_lowercase().contains(&q)
                        || o.display_full.to_ascii_lowercase().contains(&q)
                        || o.profile_name.to_ascii_lowercase().contains(&q)
                })
            })
    }

    pub fn execute_agent_slash_spec(&mut self, cmd: SlashCmd) {
        self.agent.draft.clear();
        self.agent.picker = None;
        match cmd {
            SlashCmd::Model => self.toggle_agent_picker(AgentPicker::Model),
            SlashCmd::Think => self.toggle_agent_picker(AgentPicker::Effort),
            SlashCmd::Mode => {
                self.cycle_agent_permission_mode();
            }
            SlashCmd::Stop => {
                if self.agent.active_turn.is_some() || self.agent.starting_cli() {
                    self.cancel_agent_turn();
                } else {
                    self.toast = Some(tr(self.lang, Key::AgentSlashStopIdle).to_owned());
                }
            }
            SlashCmd::Clear => self.clear_agent_conversation(),
            SlashCmd::Settings => self.open_settings(SettingsTab::Agent),
        }
    }
}
