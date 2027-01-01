// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Dual-pool Agent value types, slash command table, message timeline items, and profile union.

use crate::i18n::Key;
use hortus_agent::ApprovalId;
use hortus_config::{AgentProfile, ApiAgentProfile};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EffortLevel {
    Default,
    Low,
    Medium,
    #[default]
    High,
}

impl EffortLevel {
    pub const ALL: [Self; 4] = [Self::Default, Self::Low, Self::Medium, Self::High];

    pub fn from_option(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("low") => Self::Low,
            Some("medium") => Self::Medium,
            Some("high") => Self::High,
            _ => Self::Default,
        }
    }

    pub fn as_api_str(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
        }
    }

    pub fn label_key(self) -> Key {
        match self {
            Self::Default => Key::AgentEffortDefault,
            Self::Low => Key::AgentEffortLow,
            Self::Medium => Key::AgentEffortMedium,
            Self::High => Key::AgentEffortHigh,
        }
    }

    pub fn cycle_next(self) -> Self {
        match self {
            Self::Default => Self::Low,
            Self::Low => Self::Medium,
            Self::Medium => Self::High,
            Self::High => Self::Default,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentPicker {
    Model,
    Effort,
    Slash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlashCmd {
    Model,
    Think,
    Mode,
    Stop,
    Clear,
    Settings,
}

#[derive(Clone, Copy, Debug)]
pub struct SlashCmdSpec {
    pub cmd: SlashCmd,
    pub name: &'static str,
    pub desc_key: Key,
}

pub const SLASH_COMMANDS: [SlashCmdSpec; 6] = [
    SlashCmdSpec {
        cmd: SlashCmd::Model,
        name: "/model",
        desc_key: Key::AgentSlashModelDesc,
    },
    SlashCmdSpec {
        cmd: SlashCmd::Think,
        name: "/think",
        desc_key: Key::AgentSlashThinkDesc,
    },
    SlashCmdSpec {
        cmd: SlashCmd::Mode,
        name: "/mode",
        desc_key: Key::AgentSlashModeDesc,
    },
    SlashCmdSpec {
        cmd: SlashCmd::Stop,
        name: "/stop",
        desc_key: Key::AgentSlashStopDesc,
    },
    SlashCmdSpec {
        cmd: SlashCmd::Clear,
        name: "/clear",
        desc_key: Key::AgentSlashClearDesc,
    },
    SlashCmdSpec {
        cmd: SlashCmd::Settings,
        name: "/settings",
        desc_key: Key::AgentSlashSettingsDesc,
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentModelKind {
    Local,
    Anthropic,
    OpenAi,
    Acp,
    Codex,
    Cli,
}

impl AgentModelKind {
    pub fn label_key(&self) -> Key {
        match self {
            Self::Local => Key::AgentModelKindLocal,
            Self::Anthropic => Key::AgentModelKindAnthropic,
            Self::OpenAi => Key::AgentModelKindOpenAi,
            Self::Acp => Key::AgentModelKindAcp,
            Self::Codex => Key::AgentModelKindCodex,
            Self::Cli => Key::AgentModelKindCli,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AgentModelOption {
    pub profile_id: String,
    pub profile_name: String,
    pub model_id: String,
    pub display_short: String,
    pub display_full: String,
    pub kind: AgentModelKind,
    pub is_cli: bool,
    pub supports_effort: bool,
    pub thought_levels: Vec<(String, String)>,
    pub default_thought_level_id: Option<String>,
}

#[derive(Clone, Debug)]
pub enum AgentRole {
    User,
    Assistant { model_short: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolRunStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

impl ToolRunStatus {
    pub fn from_wire(status: Option<&str>) -> Self {
        match status.unwrap_or("") {
            "completed" | "done" | "ok" => Self::Completed,
            "failed" | "error" | "denied" => Self::Failed,
            "in_progress" | "running" => Self::InProgress,
            _ => Self::Pending,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Pending => "○",
            Self::InProgress => "◐",
            Self::Completed => "✓",
            Self::Failed => "×",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug)]
pub struct AgentToolTrace {
    pub item_id: u64,
    pub title: String,
    pub status: ToolRunStatus,
    pub output: String,
}

#[derive(Clone, Debug)]
pub struct AgentMessage {
    pub role: AgentRole,
    pub thought: String,
    pub thought_tail: String,
    pub thought_open: bool,
    pub thought_effort: EffortLevel,
    pub thought_started: Option<Instant>,
    pub thought_elapsed_fixed: Option<f32>,
    pub text: String,
    pub text_tail: String,
    pub traces: Vec<AgentToolTrace>,
    pub turn_id: Option<u64>,
    pub error_note: Option<String>,
    pub show_open_settings: bool,
}

impl AgentMessage {
    pub fn user(text: String) -> Self {
        Self {
            role: AgentRole::User,
            thought: String::new(),
            thought_tail: String::new(),
            thought_open: false,
            thought_effort: EffortLevel::Default,
            thought_started: None,
            thought_elapsed_fixed: None,
            text,
            text_tail: String::new(),
            traces: Vec::new(),
            turn_id: None,
            error_note: None,
            show_open_settings: false,
        }
    }

    pub fn assistant(model_short: String, effort: EffortLevel, turn_id: Option<u64>) -> Self {
        Self {
            role: AgentRole::Assistant { model_short },
            thought: String::new(),
            thought_tail: String::new(),
            thought_open: true,
            thought_effort: effort,
            thought_started: None,
            thought_elapsed_fixed: None,
            text: String::new(),
            text_tail: String::new(),
            traces: Vec::new(),
            turn_id,
            error_note: None,
            show_open_settings: false,
        }
    }

    pub fn notice(text: String, show_open_settings: bool) -> Self {
        Self {
            role: AgentRole::Assistant {
                model_short: String::new(),
            },
            thought: String::new(),
            thought_tail: String::new(),
            thought_open: false,
            thought_effort: EffortLevel::Default,
            thought_started: None,
            thought_elapsed_fixed: None,
            text: String::new(),
            text_tail: String::new(),
            traces: Vec::new(),
            turn_id: None,
            error_note: Some(text),
            show_open_settings,
        }
    }

    pub fn thought_seconds(&self) -> f32 {
        if let Some(fixed) = self.thought_elapsed_fixed {
            fixed
        } else if let Some(started) = self.thought_started {
            started.elapsed().as_secs_f32()
        } else {
            0.0
        }
    }

    pub fn finalize_thought_timer(&mut self) {
        if self.thought_elapsed_fixed.is_none()
            && let Some(started) = self.thought_started.take()
        {
            self.thought_elapsed_fixed = Some(started.elapsed().as_secs_f32().max(0.1));
        }
    }
}

#[derive(Clone, Debug)]
pub struct AgentApprovalState {
    pub id: ApprovalId,
    pub title: String,
    pub selected: usize,
}

#[derive(Clone, Debug)]
pub enum ConfiguredProfile {
    Api(ApiAgentProfile),
    Cli(AgentProfile),
}

impl ConfiguredProfile {
    pub fn id(&self) -> &str {
        match self {
            Self::Api(p) => &p.id,
            Self::Cli(p) => &p.id,
        }
    }

    pub fn is_cli(&self) -> bool {
        matches!(self, Self::Cli(_))
    }
}
