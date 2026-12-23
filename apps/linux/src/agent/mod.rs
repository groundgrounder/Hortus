// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

pub mod api_session_bridge;
pub mod cards;
pub mod changes_panel;
pub mod context_chips;
pub mod diff_view;
pub mod history_popover;
pub mod message_renderer;
pub mod panel;
pub mod protocol_bridge;
pub mod session_controller;
pub mod transcript;

pub use changes_panel::{ChangesCallbacks, ChangesPanel};
pub use panel::{AgentPanel, AgentPanelCallbacks};
