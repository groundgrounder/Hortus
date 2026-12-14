// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

pub mod cards;
pub mod changes_panel;
pub mod context_chips;
pub mod custom_dialog;
pub mod diff_view;
pub mod history_popover;
pub mod launcher;
pub mod message_renderer;
pub mod panel;
pub mod protocol_bridge;
pub mod session_controller;

pub use changes_panel::{ChangesCallbacks, ChangesPanel};
pub use custom_dialog::CustomAgentDialog;
pub use launcher::{AgentLaunchCallbacks, AgentLaunchTarget, launch_agent_with_snapshot_gate};
pub use panel::{AgentPanel, AgentPanelCallbacks};
