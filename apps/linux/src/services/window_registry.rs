// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::config_service::ConfigSnapshot;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultRenameEvent {
    pub old_path: String,
    pub new_path: String,
    pub is_dir: bool,
}

#[derive(Clone, Debug)]
pub struct WindowSessionEntry {
    pub id: String,
    pub path: String,
    pub tabs: Vec<String>,
    pub selected: Option<String>,
    pub views: HashMap<String, String>,
    pub is_automation: bool,
}

pub trait WindowBridge {
    fn on_dark_changed(&self);
    fn on_config_changed(&self, config: &ConfigSnapshot);
    fn on_vault_written(&self, vault_root: &str, changed_paths: &[String]);
    fn on_vault_renamed(&self, vault_root: &str, renames: &[VaultRenameEvent]);
    fn session_entry(&self) -> Option<WindowSessionEntry>;
    fn is_alive(&self) -> bool;

    fn has_rename_target_conflict(
        &self,
        _vault_root: &str,
        _old_path: &str,
        _new_path: &str,
        _is_dir: bool,
    ) -> bool {
        false
    }

    fn folder_vault_root(&self) -> Option<String> {
        None
    }

    fn standalone_paths(&self) -> Option<(String, String)> {
        None
    }

    fn present_window(&self) {}

    fn open_vault_relative_note(&self, _relpath: &str) -> bool {
        false
    }

    fn show_toast_message(&self, _message: &str) {}

    fn is_suppressing_session_save(&self) -> bool {
        false
    }

    fn live_agent_session_ids(&self) -> Vec<String> {
        Vec::new()
    }
}

struct WindowEntry {
    id: u64,
    token: u64,
    bridge: Rc<dyn WindowBridge>,
}

static NEXT_REGISTRY_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_WINDOW_ENTRY_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_WINDOW_TOKEN: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static WINDOW_REGISTRIES: RefCell<HashMap<u64, Vec<WindowEntry>>> =
        RefCell::new(HashMap::new());
}

/// 存活窗口弱注册表：每个实例拥有独立存储槽与单调令牌，避免多注册表 ID 碰撞；
/// 仅保存弱桥接，窗口关闭/析构时自动注销并回收。
pub struct WindowRegistry {
    registry_id: u64,
}

impl Default for WindowRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WindowRegistry {
    fn drop(&mut self) {
        let reg_id = self.registry_id;
        let _ = WINDOW_REGISTRIES.try_with(|map| {
            map.borrow_mut().remove(&reg_id);
        });
    }
}

impl WindowRegistry {
    pub fn new() -> Self {
        Self {
            registry_id: NEXT_REGISTRY_ID.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub fn allocate_id(&self) -> u64 {
        NEXT_WINDOW_ENTRY_ID.fetch_add(1, Ordering::Relaxed)
    }

    pub fn register(&self, id: u64, bridge: impl WindowBridge + 'static) {
        let _ = self.register_with_token(id, bridge);
    }

    pub fn register_with_token(&self, id: u64, bridge: impl WindowBridge + 'static) -> u64 {
        let token = NEXT_WINDOW_TOKEN.fetch_add(1, Ordering::Relaxed);
        let bridge: Rc<dyn WindowBridge> = Rc::new(bridge);
        let reg_id = self.registry_id;
        WINDOW_REGISTRIES.with(|map| {
            let mut guard = map.borrow_mut();
            let entries = guard.entry(reg_id).or_default();
            entries.retain(|e| e.bridge.is_alive() && e.id != id);
            entries.push(WindowEntry { id, token, bridge });
        });
        token
    }

    pub fn unregister(&self, id: u64) {
        let reg_id = self.registry_id;
        WINDOW_REGISTRIES.with(|map| {
            if let Some(entries) = map.borrow_mut().get_mut(&reg_id) {
                entries.retain(|e| e.id != id);
            }
        });
    }

    pub fn unregister_checked(&self, id: u64, token: u64) {
        let reg_id = self.registry_id;
        WINDOW_REGISTRIES.with(|map| {
            if let Some(entries) = map.borrow_mut().get_mut(&reg_id) {
                entries.retain(|e| !(e.id == id && e.token == token));
            }
        });
    }

    fn live_bridges(&self) -> Vec<Rc<dyn WindowBridge>> {
        let reg_id = self.registry_id;
        WINDOW_REGISTRIES.with(|map| {
            let mut guard = map.borrow_mut();
            let Some(entries) = guard.get_mut(&reg_id) else {
                return Vec::new();
            };
            entries.retain(|e| e.bridge.is_alive());
            entries.iter().map(|e| Rc::clone(&e.bridge)).collect()
        })
    }

    fn live_bridges_except(&self, exclude_id: Option<u64>) -> Vec<Rc<dyn WindowBridge>> {
        let reg_id = self.registry_id;
        WINDOW_REGISTRIES.with(|map| {
            let mut guard = map.borrow_mut();
            let Some(entries) = guard.get_mut(&reg_id) else {
                return Vec::new();
            };
            entries.retain(|e| e.bridge.is_alive());
            entries
                .iter()
                .filter(|e| Some(e.id) != exclude_id)
                .map(|e| Rc::clone(&e.bridge))
                .collect()
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn broadcast_dark_changed(&self) {
        for bridge in self.live_bridges() {
            if bridge.is_alive() {
                bridge.on_dark_changed();
            }
        }
    }

    /// 进程级全局主题/暗色变更广播：覆盖同一 GTK 线程上所有活跃 `WindowRegistry` 实例。
    pub fn broadcast_dark_changed_all() {
        let bridges: Vec<Rc<dyn WindowBridge>> = WINDOW_REGISTRIES.with(|map| {
            let mut guard = map.borrow_mut();
            let mut out = Vec::new();
            for entries in guard.values_mut() {
                entries.retain(|e| e.bridge.is_alive());
                out.extend(entries.iter().map(|e| Rc::clone(&e.bridge)));
            }
            out
        });
        for bridge in bridges {
            if bridge.is_alive() {
                bridge.on_dark_changed();
            }
        }
    }

    pub fn broadcast_config_changed(&self, config: &ConfigSnapshot) {
        for bridge in self.live_bridges() {
            if bridge.is_alive() {
                bridge.on_config_changed(config);
            }
        }
    }

    pub fn notify_vault_written(
        &self,
        source_window_id: Option<u64>,
        vault_root: &str,
        paths: &[String],
    ) {
        for bridge in self.live_bridges_except(source_window_id) {
            if bridge.is_alive() {
                bridge.on_vault_written(vault_root, paths);
            }
        }
    }

    pub fn notify_vault_renamed(
        &self,
        source_window_id: Option<u64>,
        vault_root: &str,
        renames: &[VaultRenameEvent],
    ) {
        if renames.is_empty() {
            return;
        }
        for bridge in self.live_bridges_except(source_window_id) {
            if bridge.is_alive() {
                bridge.on_vault_renamed(vault_root, renames);
            }
        }
    }

    pub fn has_rename_target_conflict(
        &self,
        vault_root: &str,
        old_path: &str,
        new_path: &str,
        is_dir: bool,
    ) -> bool {
        for bridge in self.live_bridges() {
            if bridge.has_rename_target_conflict(vault_root, old_path, new_path, is_dir) {
                return true;
            }
        }
        false
    }

    pub fn any_window_suppressing_session_save(&self) -> bool {
        self.live_bridges()
            .into_iter()
            .any(|bridge| bridge.is_suppressing_session_save())
    }

    /// 汇总同进程所有存活窗口当前绑定的活跃本地 Agent 会话 ID（含 `Ready` 存活会话）。
    pub fn live_agent_session_ids(&self) -> BTreeSet<String> {
        let mut ids = BTreeSet::new();
        for bridge in self.live_bridges() {
            if bridge.is_alive() {
                ids.extend(bridge.live_agent_session_ids());
            }
        }
        ids
    }

    pub fn collect_session_entries(&self) -> Vec<WindowSessionEntry> {
        self.live_bridges()
            .into_iter()
            .filter_map(|bridge| bridge.session_entry())
            .filter(|entry| !entry.is_automation)
            .collect()
    }

    /// 激活已打开指定规范目录的文件夹窗口（可选打开库内相对路径笔记）。
    pub fn activate_folder_window(&self, canonical_dir: &Path, relpath: Option<&str>) -> bool {
        for bridge in self.live_bridges() {
            if let Some(root) = bridge.folder_vault_root() {
                let root_canon =
                    std::fs::canonicalize(&root).unwrap_or_else(|_| PathBuf::from(&root));
                if root_canon == canonical_dir {
                    if let Some(rel) = relpath {
                        let _ = bridge.open_vault_relative_note(rel);
                    }
                    bridge.present_window();
                    return true;
                }
            }
        }
        false
    }

    /// 若目标文件落在某个已打开文件夹窗口的可见树内，激活该文件夹窗口并打开对应标签页。
    pub fn try_route_file_to_open_folder(&self, file_path: &Path) -> bool {
        for bridge in self.live_bridges() {
            let Some(root) = bridge.folder_vault_root() else {
                continue;
            };
            if let Some(rel) =
                hortus_vault::resolve_vault_relative_path(Path::new(&root), file_path)
            {
                let _ = bridge.open_vault_relative_note(&rel);
                bridge.present_window();
                return true;
            }
        }
        false
    }

    /// 若目标规范文件或显示路径已由某个轻量窗口打开，直接激活该窗口去重。
    pub fn activate_standalone_window(&self, canonical_path: &Path, display_path: &Path) -> bool {
        for bridge in self.live_bridges() {
            if let Some((canon, disp)) = bridge.standalone_paths()
                && (Path::new(&canon) == canonical_path || Path::new(&disp) == display_path)
            {
                bridge.present_window();
                return true;
            }
        }
        false
    }

    /// 若存在存活窗口，将提示横幅投递到最新存活窗口。
    pub fn show_toast_on_any_window(&self, message: &str) -> bool {
        if let Some(bridge) = self.live_bridges().into_iter().last() {
            bridge.show_toast_message(message);
            true
        } else {
            false
        }
    }

    #[cfg(any(test, feature = "automation"))]
    #[cfg_attr(not(feature = "automation"), allow(dead_code))]
    pub fn live_count(&self) -> usize {
        self.live_bridges().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct ReentrantBridge {
        id: u64,
        registry: Arc<WindowRegistry>,
    }

    impl WindowBridge for ReentrantBridge {
        fn on_dark_changed(&self) {
            let _ = self.registry.collect_session_entries();
            self.registry.unregister(self.id);
        }

        fn on_config_changed(&self, _config: &ConfigSnapshot) {}

        fn on_vault_written(&self, _vault_root: &str, _changed_paths: &[String]) {
            let _ = self.registry.collect_session_entries();
            self.registry.unregister(self.id);
        }

        fn on_vault_renamed(&self, _vault_root: &str, _renames: &[VaultRenameEvent]) {}

        fn session_entry(&self) -> Option<WindowSessionEntry> {
            Some(WindowSessionEntry {
                id: format!("w-{}", self.id),
                path: "/tmp/vault".into(),
                tabs: vec!["A.md".into()],
                selected: Some("A.md".into()),
                views: HashMap::new(),
                is_automation: false,
            })
        }

        fn is_alive(&self) -> bool {
            true
        }
    }

    #[test]
    fn window_registry_allows_reentrant_reads_and_unregister_during_broadcast() {
        let registry = Arc::new(WindowRegistry::new());
        let id1 = registry.allocate_id();
        let id2 = registry.allocate_id();
        registry.register(
            id1,
            ReentrantBridge {
                id: id1,
                registry: Arc::clone(&registry),
            },
        );
        registry.register(
            id2,
            ReentrantBridge {
                id: id2,
                registry: Arc::clone(&registry),
            },
        );

        registry.notify_vault_written(None, "/tmp/vault", &["A.md".to_string()]);
        assert!(registry.collect_session_entries().is_empty());

        let id3 = registry.allocate_id();
        registry.register(
            id3,
            ReentrantBridge {
                id: id3,
                registry: Arc::clone(&registry),
            },
        );
        registry.broadcast_dark_changed();
        assert!(registry.collect_session_entries().is_empty());
    }
}
