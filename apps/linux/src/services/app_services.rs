// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use crate::platform::fonts::ensure_katex_fonts_registered_sync;
use crate::render::math::MathRenderService;
use crate::services::config_service::ConfigService;
use crate::services::vault_registry::VaultRegistry;
use crate::services::window_registry::WindowRegistry;
use hortus_ffi::{DiagramEngine, WorkspaceCore};
use libadwaita as adw;
use std::sync::{Arc, Once};

/// 进程唯一应用级共享服务：全部 `Send + Sync`，跨多窗口共享，不持有窗口强引用。
pub struct AppServices {
    pub core: Arc<WorkspaceCore>,
    pub diagram_engine: Arc<DiagramEngine>,
    pub math_service: Arc<MathRenderService>,
    pub vaults: Arc<VaultRegistry>,
    pub windows: Arc<WindowRegistry>,
    pub config: Arc<ConfigService>,
}

static DARK_NOTIFY_ONCE: Once = Once::new();

impl AppServices {
    pub fn init_blocking() -> Result<(Arc<Self>, Option<String>), String> {
        let core = WorkspaceCore::new().map_err(|e| e.to_string())?;
        // 启动时收敛上次异常退出遗留的 preparing/running 会话为 failed/interrupted。
        let _ = core.recover_agent_sessions();
        let diagram_engine = DiagramEngine::new().map_err(|e| format!("{e}"))?;
        let font_warning = ensure_katex_fonts_registered_sync().err();
        let windows = Arc::new(WindowRegistry::new());
        let config = ConfigService::new(Arc::clone(&core), Arc::clone(&windows));
        let services = Arc::new(Self {
            core,
            diagram_engine,
            math_service: Arc::new(MathRenderService::new()),
            vaults: Arc::new(VaultRegistry::new()),
            windows,
            config,
        });
        Ok((services, font_warning))
    }

    #[cfg(test)]
    pub fn init_for_test(core: Arc<WorkspaceCore>) -> Arc<Self> {
        let diagram_engine = DiagramEngine::new().expect("DiagramEngine::new");
        let windows = Arc::new(WindowRegistry::new());
        let config = ConfigService::new(Arc::clone(&core), Arc::clone(&windows));
        Arc::new(Self {
            core,
            diagram_engine,
            math_service: Arc::new(MathRenderService::new()),
            vaults: Arc::new(VaultRegistry::new()),
            windows,
            config,
        })
    }

    /// 全局单点注册暗色、强调色、高对比度与 GTK 主题变更监听，通过弱注册表广播给存活窗口。
    pub fn ensure_dark_listener(&self) {
        let windows = Arc::clone(&self.windows);
        DARK_NOTIFY_ONCE.call_once(move || {
            let style_mgr = adw::StyleManager::default();
            let w_dark = Arc::clone(&windows);
            style_mgr.connect_dark_notify(move |_| {
                w_dark.broadcast_dark_changed();
            });
            let w_accent = Arc::clone(&windows);
            style_mgr.connect_accent_color_rgba_notify(move |_| {
                w_accent.broadcast_dark_changed();
            });
            let w_hc = Arc::clone(&windows);
            style_mgr.connect_high_contrast_notify(move |_| {
                w_hc.broadcast_dark_changed();
            });
            if let Some(settings) = gtk4::Settings::default() {
                let w_theme = Arc::clone(&windows);
                settings.connect_gtk_theme_name_notify(move |_| {
                    w_theme.broadcast_dark_changed();
                });
            }
        });
    }
}
