// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

pub mod api_secret_store;
pub mod app_services;
pub mod config_service;
pub mod mcp_helper;
pub mod ui_prefs;
pub mod vault_registry;
pub mod window_registry;

#[cfg(test)]
pub use api_secret_store::{ApiModelsCache, ApiSecretStore, InMemoryApiSecretStore};
pub use app_services::AppServices;
pub use config_service::ConfigSnapshot;
pub use vault_registry::VaultContext;
pub use window_registry::{VaultRenameEvent, WindowBridge, WindowSessionEntry};
