// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use crate::platform::fonts::ensure_katex_fonts_registered_sync;
use crate::render::math::MathRenderService;
#[cfg(test)]
use crate::services::api_secret_store::InMemoryApiSecretStore;
use crate::services::api_secret_store::{ApiModelsCache, ApiSecretStore, FileApiSecretStore};
use crate::services::config_service::ConfigService;
use crate::services::vault_registry::VaultRegistry;
use crate::services::window_registry::WindowRegistry;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DiagramEngine, WorkspaceCore};
use libadwaita as adw;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Once};

/// 进程唯一应用级共享服务：全部 `Send + Sync`，跨多窗口共享，不持有窗口强引用。
pub struct AppServices {
    pub core: Arc<WorkspaceCore>,
    pub diagram_engine: Arc<DiagramEngine>,
    pub math_service: Arc<MathRenderService>,
    pub vaults: Arc<VaultRegistry>,
    pub windows: Arc<WindowRegistry>,
    pub config: Arc<ConfigService>,
    pub api_secrets: Arc<dyn ApiSecretStore>,
    pub api_models_cache: Arc<ApiModelsCache>,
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
        let data_dir_str = core.data_directory();
        let data_dir = std::path::Path::new(&data_dir_str);
        let api_secrets: Arc<dyn ApiSecretStore> =
            Arc::new(FileApiSecretStore::in_data_dir(data_dir));
        let api_models_cache = ApiModelsCache::file(
            data_dir.join(crate::services::api_secret_store::API_MODELS_FILE_NAME),
        );
        let services = Arc::new(Self {
            core,
            diagram_engine,
            math_service: Arc::new(MathRenderService::new()),
            vaults: Arc::new(VaultRegistry::new()),
            windows,
            config,
            api_secrets,
            api_models_cache,
        });
        Ok((services, font_warning))
    }

    #[cfg(test)]
    pub fn init_for_test(core: Arc<WorkspaceCore>) -> Arc<Self> {
        Self::init_for_test_with_secrets(
            core,
            Arc::new(InMemoryApiSecretStore::new()),
            ApiModelsCache::in_memory(),
        )
    }

    #[cfg(test)]
    pub fn init_for_test_with_secrets(
        core: Arc<WorkspaceCore>,
        api_secrets: Arc<dyn ApiSecretStore>,
        api_models_cache: Arc<ApiModelsCache>,
    ) -> Arc<Self> {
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
            api_secrets,
            api_models_cache,
        })
    }

    /// 全局单点注册暗色、强调色、高对比度与 GTK 主题变更监听，通过弱注册表广播给存活窗口。
    pub fn ensure_dark_listener(&self) {
        DARK_NOTIFY_ONCE.call_once(move || {
            let style_mgr = adw::StyleManager::default();
            style_mgr.connect_dark_notify(move |_| {
                WindowRegistry::broadcast_dark_changed_all();
            });
            style_mgr.connect_accent_color_rgba_notify(move |_| {
                WindowRegistry::broadcast_dark_changed_all();
            });
            style_mgr.connect_high_contrast_notify(move |_| {
                WindowRegistry::broadcast_dark_changed_all();
            });
            if let Some(settings) = gtk4::Settings::default() {
                settings.connect_gtk_theme_name_notify(move |_| {
                    WindowRegistry::broadcast_dark_changed_all();
                });
            }
        });
    }
}

type ServicesWaiter = Box<dyn FnOnce(Result<(Arc<AppServices>, Option<String>), String>)>;

enum AppServicesSlot {
    Loading {
        waiters: Vec<ServicesWaiter>,
        _hold: gio::ApplicationHoldGuard,
    },
    Ready {
        services: Arc<AppServices>,
        pending_warning: Option<String>,
    },
}

thread_local! {
    static APP_SERVICES_SLOTS: RefCell<HashMap<usize, AppServicesSlot>> =
        RefCell::new(HashMap::new());
}

fn app_key(app: &adw::Application) -> usize {
    app.as_ptr() as usize
}

/// 在应用实例关闭时清理对应的共享服务槽，避免测试进程复用地址时串台。
fn bind_slot_cleanup(app: &adw::Application, key: usize) {
    app.connect_shutdown(move |_| {
        let _ = APP_SERVICES_SLOTS.try_with(|map| {
            map.borrow_mut().remove(&key);
        });
    });
}

/// 将已初始化好的共享服务登记到当前 `adw::Application` 实例（如已有预加载服务）。
pub fn register_shared_app_services(app: &adw::Application, services: Arc<AppServices>) {
    let key = app_key(app);
    let inserted = APP_SERVICES_SLOTS.with(|map| {
        let mut guard = map.borrow_mut();
        if guard.contains_key(&key) {
            return false;
        }
        guard.insert(
            key,
            AppServicesSlot::Ready {
                services,
                pending_warning: None,
            },
        );
        true
    });
    if inserted {
        bind_slot_cleanup(app, key);
    }
}

/// 查询当前 `adw::Application` 实例是否已有就绪的共享服务。
pub fn peek_shared_app_services(app: &adw::Application) -> Option<Arc<AppServices>> {
    let key = app_key(app);
    APP_SERVICES_SLOTS.with(|map| match map.borrow().get(&key) {
        Some(AppServicesSlot::Ready { services, .. }) => Some(Arc::clone(services)),
        _ => None,
    })
}

#[cfg(test)]
static LAST_ASYNC_INIT_THREAD: std::sync::Mutex<Option<std::thread::ThreadId>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
pub fn last_async_init_thread_id() -> Option<std::thread::ThreadId> {
    *LAST_ASYNC_INIT_THREAD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// 应用级单飞异步服务初始化：
/// - 始终在后台线程池执行 `AppServices::init_blocking()`（含 KaTeX 字体后台注册），绝不阻塞 GTK 主线程；
/// - 并发请求（冷启动恢复、`connect_open`、初始化期间 `Ctrl+Shift+N` 新建窗口）全部汇聚到同一份 `Arc<AppServices>` 与唯一 `WindowRegistry`；
/// - 初始化期间通过 `app.hold()` 保活并在主线程就绪后仅展示一次字体警告。
pub fn request_shared_app_services(
    app: &adw::Application,
    on_ready: impl FnOnce(Result<(Arc<AppServices>, Option<String>), String>) + 'static,
) {
    let key = app_key(app);
    enum Action {
        Immediate(Arc<AppServices>, Option<String>),
        Enqueued,
        StartSpawn,
    }
    let mut cb_opt: Option<ServicesWaiter> = Some(Box::new(on_ready));
    let action = APP_SERVICES_SLOTS.with(|map| {
        let mut guard = map.borrow_mut();
        match guard.get_mut(&key) {
            Some(AppServicesSlot::Ready {
                services,
                pending_warning,
            }) => Action::Immediate(Arc::clone(services), pending_warning.take()),
            Some(AppServicesSlot::Loading { waiters, .. }) => {
                if let Some(cb) = cb_opt.take() {
                    waiters.push(cb);
                }
                Action::Enqueued
            }
            None => {
                let hold = app.hold();
                let mut waiters = Vec::new();
                if let Some(cb) = cb_opt.take() {
                    waiters.push(cb);
                }
                guard.insert(
                    key,
                    AppServicesSlot::Loading {
                        waiters,
                        _hold: hold,
                    },
                );
                Action::StartSpawn
            }
        }
    });

    match action {
        Action::Immediate(svcs, warn) => {
            svcs.ensure_dark_listener();
            svcs.config.ensure_monitor_and_css();
            if let Some(cb) = cb_opt.take() {
                cb(Ok((svcs, warn)));
            }
        }
        Action::Enqueued => {}
        Action::StartSpawn => {
            bind_slot_cleanup(app, key);
            glib::MainContext::default().spawn_local(async move {
                let res = gio::spawn_blocking(|| {
                    #[cfg(test)]
                    {
                        *LAST_ASYNC_INIT_THREAD
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = Some(std::thread::current().id());
                    }
                    AppServices::init_blocking()
                })
                .await
                .unwrap_or_else(|_| Err(crate::i18n::tr(crate::i18n::Key::ErrThread).to_string()));
                match res {
                    Ok((svcs, warn)) => {
                        svcs.ensure_dark_listener();
                        svcs.config.ensure_monitor_and_css();
                        let (waiters, hold_guard) = APP_SERVICES_SLOTS.with(|map| {
                            let mut guard = map.borrow_mut();
                            let prev = guard.insert(
                                key,
                                AppServicesSlot::Ready {
                                    services: Arc::clone(&svcs),
                                    pending_warning: None,
                                },
                            );
                            match prev {
                                Some(AppServicesSlot::Loading { waiters, _hold }) => {
                                    (waiters, Some(_hold))
                                }
                                _ => (Vec::new(), None),
                            }
                        });
                        let mut warn_once = warn;
                        for waiter in waiters {
                            waiter(Ok((Arc::clone(&svcs), warn_once.take())));
                        }
                        if warn_once.is_some() {
                            APP_SERVICES_SLOTS.with(|map| {
                                if let Some(AppServicesSlot::Ready {
                                    pending_warning, ..
                                }) = map.borrow_mut().get_mut(&key)
                                {
                                    *pending_warning = warn_once;
                                }
                            });
                        }
                        drop(hold_guard);
                    }
                    Err(err) => {
                        let (waiters, hold_guard) =
                            APP_SERVICES_SLOTS.with(|map| match map.borrow_mut().remove(&key) {
                                Some(AppServicesSlot::Loading { waiters, _hold }) => {
                                    (waiters, Some(_hold))
                                }
                                _ => (Vec::new(), None),
                            });
                        for waiter in waiters {
                            waiter(Err(err.clone()));
                        }
                        drop(hold_guard);
                    }
                }
            });
        }
    }
}
