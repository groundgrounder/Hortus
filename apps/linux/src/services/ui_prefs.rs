// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 外观配色与 Linux 壳层本地偏好持久化：
//! - `color_scheme` 统一读写 `config.toml`，并保留一次性从旧 `linux-ui.toml` 迁移的能力；
//! - 底部格式工具栏显隐偏好（`show_format_toolbar`）读写同配置目录下的 `linux-prefs.toml`，
//!   缺省 `true`，损坏时安全回退 `true` 且不静默覆写原盘，写盘采用同目录临时文件原子替换。

use crate::core::ColorSchemeChoice;
use hortus_ffi::WorkspaceCore;
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(any(test, feature = "automation"))]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, Ordering};
use toml_edit::{Array, DocumentMut, Item, Value};

const LEGACY_UI_PREFS_FILE: &str = "linux-ui.toml";
const LINUX_PREFS_FILE: &str = "linux-prefs.toml";
const SHOW_FORMAT_TOOLBAR_KEY: &str = "show_format_toolbar";
static TEMP_WRITE_SEQ: AtomicU64 = AtomicU64::new(1);
#[cfg(any(test, feature = "automation"))]
static PROCESS_AUTOMATION_MODE: AtomicBool = AtomicBool::new(false);

#[cfg(any(test, feature = "automation"))]
pub fn mark_process_automation_mode() {
    PROCESS_AUTOMATION_MODE.store(true, Ordering::Release);
}

#[cfg(any(test, feature = "automation"))]
pub fn is_process_automation_mode() -> bool {
    PROCESS_AUTOMATION_MODE.load(Ordering::Acquire)
}

/// 自动化运行态配置写盘守卫（F-19）：
/// 在自动化模式下，若未显式隔离配置目录（如未通过独立临时 `HORTUS_CONFIG_DIR` 或独立 `WorkspaceCore` 指向非默认配置目录），
/// 禁止覆盖用户真实 `~/.config/hortus/` 与 `$XDG_CONFIG_HOME/hortus/` 下的 `layout.toml`、`config.toml`、`linux-prefs.toml`。
#[cfg(any(test, feature = "automation"))]
pub fn should_block_automation_config_write(
    automation_mode: bool,
    core: Option<&WorkspaceCore>,
) -> bool {
    should_block_automation_config_write_with(automation_mode, core, env_path)
}

#[cfg(any(test, feature = "automation"))]
pub fn should_block_automation_config_write_with(
    automation_mode: bool,
    core: Option<&WorkspaceCore>,
    lookup: impl Fn(&str) -> Option<PathBuf>,
) -> bool {
    if !automation_mode {
        return false;
    }
    let target_dir = core
        .and_then(|c| c.editable_config().ok())
        .and_then(|info| {
            PathBuf::from(info.config_path)
                .parent()
                .map(Path::to_path_buf)
        })
        .or_else(|| config_dir_with(&lookup));
    let Some(target_dir) = target_dir else {
        return true;
    };
    let canon_target = std::fs::canonicalize(&target_dir).unwrap_or_else(|_| target_dir.clone());
    let real_legacy = lookup("HOME")
        .filter(|p| !p.as_os_str().is_empty())
        .map(|h| h.join(".config").join("hortus"));
    let real_xdg = lookup("XDG_CONFIG_HOME")
        .filter(|p| !p.as_os_str().is_empty())
        .map(|x| x.join("hortus"));
    for real_cfg in [real_legacy, real_xdg].into_iter().flatten() {
        let canon_real = std::fs::canonicalize(&real_cfg).unwrap_or(real_cfg);
        if canon_target == canon_real {
            return true;
        }
    }
    if lookup("HORTUS_CONFIG_DIR").is_some_and(|v| !v.as_os_str().is_empty()) {
        return false;
    }
    match config_dir_with(&lookup) {
        Some(default_cfg) => {
            let canon_default = std::fs::canonicalize(&default_cfg).unwrap_or(default_cfg);
            canon_target == canon_default
        }
        None => true,
    }
}

fn env_path(key: &str) -> Option<PathBuf> {
    if key == "HOME" {
        return std::env::home_dir().filter(|p| !p.as_os_str().is_empty());
    }
    std::env::var_os(key)
        .filter(|val| !val.is_empty())
        .map(PathBuf::from)
}

fn config_dir_with(lookup: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    hortus_config::Directories::resolve_from_lookup(lookup)
        .ok()
        .map(|dirs| dirs.config)
}

pub fn ui_prefs_path_with(lookup: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    config_dir_with(lookup).map(|dir| dir.join(LEGACY_UI_PREFS_FILE))
}

pub fn ui_prefs_path() -> Option<PathBuf> {
    ui_prefs_path_with(env_path)
}

pub fn linux_prefs_path_with(lookup: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    config_dir_with(lookup).map(|dir| dir.join(LINUX_PREFS_FILE))
}

pub fn linux_prefs_path() -> Option<PathBuf> {
    linux_prefs_path_with(env_path)
}

pub fn linux_prefs_path_with_core(core: &WorkspaceCore) -> Option<PathBuf> {
    let cfg_path = core
        .editable_config()
        .ok()
        .map(|info| PathBuf::from(info.config_path))?;
    cfg_path.parent().map(|dir| dir.join(LINUX_PREFS_FILE))
}

/// 严格解析 `linux-prefs.toml` 中的 `show_format_toolbar`（缺省为 `true`）。
/// 使用 `toml_edit::DocumentMut` 支持多行数组/表头/注释；若文件语法损坏或值非法则返回 `Err`，
/// 调用方回退 `true` 且绝不覆写损坏原件。
pub fn parse_show_format_toolbar_toml(raw: &str) -> Result<bool, String> {
    let doc = parse_prefs_doc(raw)?;
    match doc.get(SHOW_FORMAT_TOOLBAR_KEY) {
        None => Ok(true),
        Some(item) => item
            .as_bool()
            .ok_or_else(|| format!("invalid boolean value for {SHOW_FORMAT_TOOLBAR_KEY}")),
    }
}

fn parse_prefs_doc(raw: &str) -> Result<DocumentMut, String> {
    let doc: DocumentMut = raw
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    for (key, item) in doc.iter() {
        if key.starts_with(AGENT_PREFIX) {
            let _ = parse_agent_controls_item(item)?;
        }
    }
    if let Some(item) = doc.get(SHOW_FORMAT_TOOLBAR_KEY)
        && item.as_bool().is_none()
    {
        return Err(format!(
            "invalid boolean value for {SHOW_FORMAT_TOOLBAR_KEY}"
        ));
    }
    Ok(doc)
}

fn parse_agent_controls_item(item: &Item) -> Result<AgentChoices, String> {
    if let Some(arr) = item.as_array() {
        if arr.len() != 2 {
            return Err("agent controls array must have 2 elements".into());
        }
        let model = arr
            .get(0)
            .and_then(Value::as_str)
            .ok_or_else(|| "agent model must be a string".to_string())?;
        let thought = arr
            .get(1)
            .and_then(Value::as_str)
            .ok_or_else(|| "agent thought must be a string".to_string())?;
        return Ok(AgentChoices {
            model: (!model.is_empty()).then(|| model.to_owned()),
            thought: (!thought.is_empty()).then(|| thought.to_owned()),
        });
    }
    Err("agent controls value must be a 2-element string array".into())
}

pub fn load_show_format_toolbar_from(path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return true;
    };
    match parse_show_format_toolbar_toml(&raw) {
        Ok(show) => show,
        Err(err) => {
            eprintln!(
                "hortus: malformed {}: {err}; defaulting show_format_toolbar=true",
                path.display()
            );
            true
        }
    }
}

pub fn load_show_format_toolbar_with_core(core: &WorkspaceCore) -> bool {
    linux_prefs_path_with_core(core)
        .or_else(linux_prefs_path)
        .map(|p| load_show_format_toolbar_from(&p))
        .unwrap_or(true)
}

pub fn load_saved_show_format_toolbar() -> bool {
    linux_prefs_path()
        .map(|p| load_show_format_toolbar_from(&p))
        .unwrap_or(true)
}

const AGENT_PREFIX: &str = "agent_controls_";
static PREFS_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct PrefsFileLock<'a> {
    _in_process: std::sync::MutexGuard<'a, ()>,
    #[cfg(unix)]
    lock_file: std::fs::File,
}

impl<'a> PrefsFileLock<'a> {
    fn acquire(path: &Path) -> Result<Self, String> {
        let in_process = PREFS_WRITE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let parent = path
                .parent()
                .ok_or_else(|| format!("invalid prefs path: {}", path.display()))?;
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            let lock_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| format!(".{n}.lock"))
                .unwrap_or_else(|| format!(".{LINUX_PREFS_FILE}.lock"));
            let lock_path = parent.join(lock_name);
            let lock_file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&lock_path)
                .map_err(|e| e.to_string())?;
            let fd = lock_file.as_raw_fd();
            loop {
                // SAFETY: `fd` is an open file descriptor owned by `lock_file`.
                let rc = unsafe { libc::flock(fd, libc::LOCK_EX) };
                if rc == 0 {
                    break;
                }
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err.to_string());
            }
            Ok(Self {
                _in_process: in_process,
                lock_file,
            })
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            Ok(Self {
                _in_process: in_process,
            })
        }
    }
}

#[cfg(unix)]
impl Drop for PrefsFileLock<'_> {
    fn drop(&mut self) {
        use std::os::unix::io::AsRawFd;
        // SAFETY: `self.lock_file` is open and locked with `LOCK_EX`.
        unsafe {
            let _ = libc::flock(self.lock_file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct AgentChoices {
    pub model: Option<String>,
    pub thought: Option<String>,
}

fn controls_key(id: &str) -> String {
    // 配置档 ID 可含点、空格或引号，编码为单个 TOML 裸键。
    let mut key = AGENT_PREFIX.to_owned();
    for byte in id.bytes() {
        use std::fmt::Write;
        write!(&mut key, "{byte:02x}").unwrap();
    }
    key
}

fn read_valid_prefs_doc(path: &Path) -> Result<DocumentMut, String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err.to_string()),
    };
    parse_prefs_doc(&raw)
}

fn ensure_trailing_newline(mut content: String) -> String {
    if !content.ends_with('\n') {
        content.push('\n');
    }
    content
}

pub fn load_agent_choices(path: &Path, id: &str) -> AgentChoices {
    let Ok(doc) = read_valid_prefs_doc(path) else {
        return AgentChoices::default();
    };
    let key = controls_key(id);
    doc.get(&key)
        .and_then(|item| parse_agent_controls_item(item).ok())
        .unwrap_or_default()
}

pub fn save_agent_choices(path: &Path, id: &str, choices: &AgentChoices) -> Result<(), String> {
    let _guard = PrefsFileLock::acquire(path)?;
    let mut doc = read_valid_prefs_doc(path)?;
    let mut arr = Array::new();
    arr.push(choices.model.as_deref().unwrap_or_default());
    arr.push(choices.thought.as_deref().unwrap_or_default());
    doc[&controls_key(id)] = toml_edit::value(arr);
    atomic_write_prefs(path, &ensure_trailing_newline(doc.to_string()))
}

const DOCK_WEIGHTS: &str = "dock_group_weights";
type GroupWeights = std::collections::BTreeMap<String, f64>;

fn decode_group_weights(item: &Item) -> Result<Vec<(String, f64)>, String> {
    let arr = item
        .as_array()
        .ok_or_else(|| format!("{DOCK_WEIGHTS} must be an array"))?;
    let mut out = Vec::with_capacity(arr.len());
    for entry in arr.iter() {
        let pair = entry
            .as_array()
            .ok_or_else(|| format!("{DOCK_WEIGHTS} entry must be a [id, ratio] array"))?;
        if pair.len() != 2 {
            return Err(format!("{DOCK_WEIGHTS} entry must have 2 elements"));
        }
        let id = pair
            .get(0)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{DOCK_WEIGHTS} id must be a string"))?;
        let val = pair
            .get(1)
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
            .ok_or_else(|| format!("{DOCK_WEIGHTS} ratio must be a number"))?;
        out.push((id.to_owned(), val));
    }
    Ok(out)
}

pub fn load_group_weights(path: &Path) -> GroupWeights {
    let Ok(doc) = read_valid_prefs_doc(path) else {
        return GroupWeights::default();
    };
    doc.get(DOCK_WEIGHTS)
        .and_then(|item| decode_group_weights(item).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, v)| v.is_finite() && *v > 0.0 && *v <= 1.0)
        .collect()
}

pub fn save_group_weights(path: &Path, weights: &GroupWeights) -> Result<(), String> {
    let _guard = PrefsFileLock::acquire(path)?;
    let mut doc = read_valid_prefs_doc(path)?;
    if let Some(existing) = doc.get(DOCK_WEIGHTS) {
        let _ = decode_group_weights(existing)?;
    }
    let mut arr = Array::new();
    for (id, ratio) in weights {
        let mut pair = Array::new();
        pair.push(id.as_str());
        pair.push(*ratio);
        arr.push(Value::Array(pair));
    }
    doc[DOCK_WEIGHTS] = toml_edit::value(arr);
    atomic_write_prefs(path, &ensure_trailing_newline(doc.to_string()))
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SavedNotePane {
    pub tabs: Vec<String>,
    pub selected: Option<String>,
    pub weight: f64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SavedNoteSplits {
    pub panes: Vec<SavedNotePane>,
    pub focused: usize,
}

impl SavedNoteSplits {
    pub fn matches_session(&self, tabs: &[String]) -> bool {
        let flattened: Vec<_> = self
            .panes
            .iter()
            .flat_map(|pane| pane.tabs.iter())
            .collect();
        self.panes.len() > 1
            && self.focused < self.panes.len()
            && flattened.iter().copied().eq(tabs.iter())
            && flattened
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
                .len()
                == tabs.len()
            && self.panes.iter().all(|pane| {
                !pane.tabs.is_empty()
                    && pane.weight.is_finite()
                    && pane.weight > 0.0
                    && pane.weight <= 1.0
                    && pane
                        .selected
                        .as_ref()
                        .is_some_and(|selected| pane.tabs.contains(selected))
            })
    }
}

const NOTE_SPLITS: &str = "note_split_layouts";
type NoteSplitLayouts = std::collections::BTreeMap<String, SavedNoteSplits>;

fn decode_note_splits_item(item: &Item) -> Result<NoteSplitLayouts, String> {
    let data = item
        .as_str()
        .ok_or_else(|| format!("{NOTE_SPLITS} must be a TOML string"))?;
    serde_json::from_str(data).map_err(|err| err.to_string())
}

pub(crate) fn load_note_splits(core: &WorkspaceCore, vault_root: &Path) -> Option<SavedNoteSplits> {
    let path = linux_prefs_path_with_core(core)?;
    let doc = read_valid_prefs_doc(&path).ok()?;
    let item = doc.get(NOTE_SPLITS)?;
    let key = std::fs::canonicalize(vault_root).ok()?;
    decode_note_splits_item(item).ok()?.remove(key.to_str()?)
}

pub(crate) fn save_note_splits(
    core: &WorkspaceCore,
    vault_root: &Path,
    splits: Option<SavedNoteSplits>,
    #[cfg_attr(not(any(test, feature = "automation")), allow(unused_variables))] automation: bool,
) -> Result<(), String> {
    #[cfg(any(test, feature = "automation"))]
    if should_block_automation_config_write(automation, Some(core)) {
        return Ok(());
    }
    let Some(path) = linux_prefs_path_with_core(core) else {
        return Ok(());
    };
    let canonical = std::fs::canonicalize(vault_root).map_err(|err| err.to_string())?;
    let Some(key) = canonical.to_str() else {
        return Ok(());
    };
    let _guard = PrefsFileLock::acquire(&path)?;
    let mut doc = read_valid_prefs_doc(&path)?;
    let mut layouts = doc
        .get(NOTE_SPLITS)
        .map(decode_note_splits_item)
        .transpose()?
        .unwrap_or_default();
    if layouts.get(key) == splits.as_ref() {
        return Ok(());
    }
    if let Some(splits) = splits {
        layouts.insert(key.to_owned(), splits);
    } else {
        layouts.remove(key);
    }
    let data = serde_json::to_string(&layouts).map_err(|err| err.to_string())?;
    doc[NOTE_SPLITS] = toml_edit::value(data);
    atomic_write_prefs(&path, &ensure_trailing_newline(doc.to_string()))
}

pub fn save_show_format_toolbar_to(path: &Path, show: bool) -> Result<(), String> {
    let _guard = PrefsFileLock::acquire(path)?;
    let mut doc = read_valid_prefs_doc(path)?;
    doc[SHOW_FORMAT_TOOLBAR_KEY] = toml_edit::value(show);
    atomic_write_prefs(path, &ensure_trailing_newline(doc.to_string()))
}

fn atomic_write_prefs(path: &Path, content: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("invalid prefs path: {}", path.display()))?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let seq = TEMP_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(
        ".{LINUX_PREFS_FILE}.tmp.{}.{}",
        std::process::id(),
        seq
    ));
    let write_res = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp_path)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.to_string());
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.to_string());
    }
    Ok(())
}

pub fn save_show_format_toolbar_with_core(core: &WorkspaceCore, show: bool) -> Result<(), String> {
    let path = linux_prefs_path_with_core(core)
        .or_else(linux_prefs_path)
        .ok_or_else(|| "cannot resolve linux-prefs.toml path".to_string())?;
    save_show_format_toolbar_to(&path, show)
}

pub fn save_show_format_toolbar(show: bool) -> Result<(), String> {
    let path =
        linux_prefs_path().ok_or_else(|| "cannot resolve linux-prefs.toml path".to_string())?;
    save_show_format_toolbar_to(&path, show)
}

/// 经 `WorkspaceCore` 读取外观配色；若 `config.toml` 尚未显式设置 `color_scheme` 且旧 `linux-ui.toml`
/// 存在有效非 `system` 值，则一次性迁移写回 `config.toml`。写入失败时返回错误供调用方处理。
pub fn load_color_scheme_with_core_result(
    core: &WorkspaceCore,
) -> Result<ColorSchemeChoice, String> {
    match core.explicit_color_scheme() {
        Ok(Some(scheme)) => {
            Ok(ColorSchemeChoice::parse(scheme.trim()).unwrap_or(ColorSchemeChoice::System))
        }
        Ok(None) => {
            let Some(config_path) = core
                .editable_config()
                .ok()
                .map(|info| PathBuf::from(info.config_path))
            else {
                return Ok(ColorSchemeChoice::System);
            };
            let Some(legacy_path) = config_path
                .parent()
                .map(|dir| dir.join(LEGACY_UI_PREFS_FILE))
            else {
                return Ok(ColorSchemeChoice::System);
            };
            let legacy = load_color_scheme_from(&legacy_path);
            if legacy != ColorSchemeChoice::System {
                core.save_color_scheme(legacy.as_str().to_string())
                    .map_err(|e| e.to_string())?;
                return Ok(legacy);
            }
            Ok(ColorSchemeChoice::System)
        }
        Err(_) => Ok(ColorSchemeChoice::System),
    }
}

/// 经 `WorkspaceCore` 读取外观配色；迁移写回失败时记录日志并安全回退 `System`，不静默伪装已迁移。
pub fn load_color_scheme_with_core(core: &WorkspaceCore) -> ColorSchemeChoice {
    match load_color_scheme_with_core_result(core) {
        Ok(choice) => choice,
        Err(err) => {
            eprintln!("hortus: failed to migrate legacy color_scheme: {err}");
            ColorSchemeChoice::System
        }
    }
}

/// 在尚无共享 `WorkspaceCore` 实例时读取（并按需迁移）外观配色。
pub fn load_saved_color_scheme() -> ColorSchemeChoice {
    if let Ok(core) = WorkspaceCore::new() {
        return load_color_scheme_with_core(&core);
    }
    ui_prefs_path()
        .map(|path| load_color_scheme_from(&path))
        .unwrap_or(ColorSchemeChoice::System)
}

/// 经 `WorkspaceCore` 持久化外观配色至 `config.toml`，不再写 `linux-ui.toml`。
pub fn save_color_scheme_with_core(
    core: &WorkspaceCore,
    choice: ColorSchemeChoice,
) -> Result<(), String> {
    core.save_color_scheme(choice.as_str().to_string())
        .map_err(|e| e.to_string())
}

/// 经 `WorkspaceCore` 原子持久化外观配色并返回写前/写后摘要 `(before_digest, after_digest)`。
pub fn save_color_scheme_with_digests(
    core: &WorkspaceCore,
    choice: ColorSchemeChoice,
) -> Result<(String, String), String> {
    core.save_color_scheme_with_digests(choice.as_str().to_string())
        .map_err(|e| e.to_string())
}

/// 在无现成 `WorkspaceCore` 时打开默认配置并保存外观配色至 `config.toml`。
pub fn save_color_scheme(choice: ColorSchemeChoice) -> Result<(), String> {
    let core = WorkspaceCore::new().map_err(|e| e.to_string())?;
    save_color_scheme_with_core(&core, choice)
}

pub fn load_color_scheme_from(path: &Path) -> ColorSchemeChoice {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return ColorSchemeChoice::System;
    };
    parse_color_scheme_toml(&raw)
}

pub fn parse_color_scheme_toml(raw: &str) -> ColorSchemeChoice {
    let Ok(doc) = raw.parse::<DocumentMut>() else {
        return ColorSchemeChoice::System;
    };
    doc.get("color_scheme")
        .and_then(Item::as_str)
        .and_then(|s| ColorSchemeChoice::parse(s.trim()).ok())
        .unwrap_or(ColorSchemeChoice::System)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_config_dir_priority() {
        let dir = tempfile::tempdir().expect("tempdir");
        let h_dir = dir.path().join("custom-hortus");
        let xdg_dir = dir.path().join("xdg");
        let home_dir = dir.path().join("home");

        let from_hortus = ui_prefs_path_with(|k| match k {
            "HORTUS_CONFIG_DIR" => Some(h_dir.clone()),
            "XDG_CONFIG_HOME" => Some(xdg_dir.clone()),
            "HOME" => Some(home_dir.clone()),
            _ => None,
        });
        assert_eq!(from_hortus, Some(h_dir.join("linux-ui.toml")));

        let from_xdg = ui_prefs_path_with(|k| match k {
            "XDG_CONFIG_HOME" => Some(xdg_dir.clone()),
            "HOME" => Some(home_dir.clone()),
            _ => None,
        });
        assert_eq!(from_xdg, Some(xdg_dir.join("hortus/linux-ui.toml")));
    }

    #[test]
    fn migrates_legacy_linux_ui_toml_once_and_persists_to_config_toml() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = tmp.path().join("cfg");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&cfg).expect("mkdir cfg");
        let legacy_path = cfg.join("linux-ui.toml");
        std::fs::write(&legacy_path, "color_scheme = \"dark\"\n").expect("write legacy");

        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .expect("core");

        // 首次加载触发一次性迁移并写回 config.toml
        assert_eq!(load_color_scheme_with_core(&core), ColorSchemeChoice::Dark);
        assert_eq!(core.color_scheme().expect("color_scheme"), "dark");

        // 显式切回 system 后，即使旧 linux-ui.toml 仍是 dark 也不再重复覆盖
        save_color_scheme_with_core(&core, ColorSchemeChoice::System).expect("save system");
        assert_eq!(
            load_color_scheme_with_core(&core),
            ColorSchemeChoice::System
        );
        // 后续保存不改写 linux-ui.toml
        save_color_scheme_with_core(&core, ColorSchemeChoice::Light).expect("save light");
        assert_eq!(core.color_scheme().expect("color_scheme"), "light");
        assert_eq!(
            std::fs::read_to_string(&legacy_path).expect("read legacy"),
            "color_scheme = \"dark\"\n"
        );
    }

    #[test]
    fn malformed_toml_falls_back_to_system_safely() {
        assert_eq!(
            parse_color_scheme_toml("color_scheme = \"neon\"\n"),
            ColorSchemeChoice::System
        );
        assert_eq!(
            parse_color_scheme_toml("[[[ broken toml ==="),
            ColorSchemeChoice::System
        );
        assert_eq!(
            parse_color_scheme_toml("other_key = 42\ncolor_scheme = dark # unquoted"),
            ColorSchemeChoice::System
        );
        assert_eq!(
            parse_color_scheme_toml("other_key = 'keep'\ncolor_scheme = 'dark' # valid"),
            ColorSchemeChoice::Dark
        );
    }

    #[test]
    fn explicit_quoted_key_blocks_legacy_migration() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = tmp.path().join("cfg");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&cfg).expect("mkdir cfg");
        let initial_toml = "\"color_scheme\" = \"system\"\nfont_size = 15.0\n";
        std::fs::write(cfg.join("config.toml"), initial_toml).expect("write config");
        std::fs::write(cfg.join("linux-ui.toml"), "color_scheme = \"dark\"\n")
            .expect("write legacy");

        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .expect("core");

        assert_eq!(
            load_color_scheme_with_core(&core),
            ColorSchemeChoice::System
        );
        assert_eq!(
            std::fs::read_to_string(cfg.join("config.toml")).expect("read config"),
            initial_toml
        );
    }

    #[test]
    fn commented_color_scheme_migrates_once_and_is_idempotent() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = tmp.path().join("cfg");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&cfg).expect("mkdir cfg");
        std::fs::write(
            cfg.join("config.toml"),
            "# color_scheme = \"dark\"\nfont_size = 15.0\n",
        )
        .expect("write config");
        std::fs::write(cfg.join("linux-ui.toml"), "color_scheme = \"dark\"\n")
            .expect("write legacy");

        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .expect("core");

        assert_eq!(load_color_scheme_with_core(&core), ColorSchemeChoice::Dark);
        let after_first = std::fs::read_to_string(cfg.join("config.toml")).expect("read config");
        assert!(after_first.contains("color_scheme = \"dark\""));

        // 连续两次加载幂等
        assert_eq!(load_color_scheme_with_core(&core), ColorSchemeChoice::Dark);
        let after_second = std::fs::read_to_string(cfg.join("config.toml")).expect("read config");
        assert_eq!(after_first, after_second);
    }

    #[test]
    fn explicit_invalid_color_scheme_falls_back_without_legacy_overwrite() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = tmp.path().join("cfg");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&cfg).expect("mkdir cfg");
        let initial_toml = "color_scheme = \"neon\"\nfont_size = 15.0\n";
        std::fs::write(cfg.join("config.toml"), initial_toml).expect("write config");
        std::fs::write(cfg.join("linux-ui.toml"), "color_scheme = \"dark\"\n")
            .expect("write legacy");

        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .expect("core");

        assert_eq!(
            load_color_scheme_with_core(&core),
            ColorSchemeChoice::System
        );
        assert_eq!(
            std::fs::read_to_string(cfg.join("config.toml")).expect("read config"),
            initial_toml
        );
    }

    #[cfg(unix)]
    #[test]
    fn migration_write_failure_surfaces_error_and_falls_back_to_system() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = tmp.path().join("cfg");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&cfg).expect("mkdir cfg");
        std::fs::write(cfg.join("config.toml"), "font_size = 15.0\n").expect("write config");
        std::fs::write(cfg.join("linux-ui.toml"), "color_scheme = \"dark\"\n")
            .expect("write legacy");

        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .expect("core");

        // 设为只读目录以触发原子写回失败（root 用户不受 chmod 限制时跳过断言）
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o555))
            .expect("chmod readonly");
        let probe_writable = std::fs::write(cfg.join(".probe"), b"x").is_ok();
        if probe_writable {
            let _ = std::fs::remove_file(cfg.join(".probe"));
        } else {
            assert!(load_color_scheme_with_core_result(&core).is_err());
            assert_eq!(
                load_color_scheme_with_core(&core),
                ColorSchemeChoice::System
            );
        }
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o755))
            .expect("restore perms");
    }

    #[test]
    fn linux_prefs_path_priority_and_roundtrip_atomic_write() {
        let dir = tempfile::tempdir().expect("tempdir");
        let h_dir = dir.path().join("custom-hortus");
        let xdg_dir = dir.path().join("xdg");
        let home_dir = dir.path().join("home");

        assert_eq!(
            linux_prefs_path_with(|k| match k {
                "HORTUS_CONFIG_DIR" => Some(h_dir.clone()),
                "XDG_CONFIG_HOME" => Some(xdg_dir.clone()),
                "HOME" => Some(home_dir.clone()),
                _ => None,
            }),
            Some(h_dir.join("linux-prefs.toml"))
        );
        assert_eq!(
            linux_prefs_path_with(|k| match k {
                "XDG_CONFIG_HOME" => Some(xdg_dir.clone()),
                "HOME" => Some(home_dir.clone()),
                _ => None,
            }),
            Some(xdg_dir.join("hortus/linux-prefs.toml"))
        );

        let cfg = dir.path().join("cfg");
        let cache = dir.path().join("cache");
        std::fs::create_dir_all(&cfg).expect("mkdir cfg");
        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .expect("core");
        let prefs_path = linux_prefs_path_with_core(&core).expect("prefs path");
        assert_eq!(prefs_path, cfg.join("linux-prefs.toml"));

        // 缺省为 true 且不创建空文件
        assert!(load_show_format_toolbar_with_core(&core));
        assert!(!prefs_path.exists());

        // 原子写入 false -> 读回 false -> 写回 true -> 读回 true，且目录无残留 .tmp 文件
        save_show_format_toolbar_with_core(&core, false).expect("save false");
        assert!(!load_show_format_toolbar_with_core(&core));
        assert_eq!(
            std::fs::read_to_string(&prefs_path).expect("read"),
            "show_format_toolbar = false\n"
        );
        save_show_format_toolbar_with_core(&core, true).expect("save true");
        assert!(load_show_format_toolbar_with_core(&core));
        let leftover_tmp = std::fs::read_dir(&cfg)
            .expect("readdir")
            .flatten()
            .any(|e| e.file_name().to_string_lossy().contains(".tmp."));
        assert!(!leftover_tmp, "atomic save must not leave .tmp files");
    }

    #[test]
    fn malformed_linux_prefs_falls_back_to_true_without_overwriting() {
        let dir = tempfile::tempdir().expect("tempdir");
        let prefs_path = dir.path().join("linux-prefs.toml");
        for bad in [
            "[[[ broken toml ===",
            "show_format_toolbar = \"false\"\n",
            "show_format_toolbar = 0\n",
            "not_an_assignment\nshow_format_toolbar = false\n",
        ] {
            std::fs::write(&prefs_path, bad).expect("write bad");
            assert!(
                parse_show_format_toolbar_toml(bad).is_err(),
                "must reject malformed: {bad:?}"
            );
            assert!(load_show_format_toolbar_from(&prefs_path));
            assert_eq!(
                std::fs::read_to_string(&prefs_path).expect("read bad"),
                bad,
                "malformed linux-prefs.toml must not be overwritten on load"
            );
        }

        // 合法注释与未来其他键共存时正确读写并保留其他键
        let valid = "# user comment\nother_opt = 1\nshow_format_toolbar = false # hide\n";
        std::fs::write(&prefs_path, valid).expect("write valid");
        assert!(!load_show_format_toolbar_from(&prefs_path));
        save_show_format_toolbar_to(&prefs_path, true).expect("update true");
        let updated = std::fs::read_to_string(&prefs_path).expect("read updated");
        assert!(updated.contains("# user comment"));
        assert!(updated.contains("other_opt = 1"));
        assert!(load_show_format_toolbar_from(&prefs_path));
    }

    #[test]
    fn f30_cross_process_flock_preserves_all_fields_and_comments() {
        if let Ok(child_prefs) = std::env::var("HORTUS_TEST_F30_CHILD_PREFS") {
            let prefs_path = PathBuf::from(child_prefs);
            if let Ok(ready) = std::env::var("HORTUS_TEST_F30_READY_FILE") {
                std::fs::write(&ready, b"ready").expect("write child ready marker");
            }
            if let Ok(go) = std::env::var("HORTUS_TEST_F30_GO_FILE") {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while !Path::new(&go).exists() && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            for i in 0..40 {
                save_agent_choices(
                    &prefs_path,
                    "child-agent",
                    &AgentChoices {
                        model: Some(format!("child-m-{i}")),
                        thought: Some("high".into()),
                    },
                )
                .expect("child save_agent_choices");
            }
            return;
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let prefs_path = dir.path().join("linux-prefs.toml");
        let ready_file = dir.path().join("child.ready");
        let go_file = dir.path().join("start.go");
        std::fs::write(
            &prefs_path,
            "# cross-process user comment preserved\nother_custom_key = 42\nshow_format_toolbar = true\n",
        )
        .expect("seed prefs");

        let exe = std::env::current_exe().expect("current_exe");
        let mut child = std::process::Command::new(exe)
            .arg("--exact")
            .arg("services::ui_prefs::tests::f30_cross_process_flock_preserves_all_fields_and_comments")
            .arg("--nocapture")
            .arg("--test-threads=1")
            .env("HORTUS_TEST_F30_CHILD_PREFS", &prefs_path)
            .env("HORTUS_TEST_F30_READY_FILE", &ready_file)
            .env("HORTUS_TEST_F30_GO_FILE", &go_file)
            .spawn()
            .expect("spawn child process");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !ready_file.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            ready_file.exists(),
            "child test subprocess did not signal readiness"
        );
        std::fs::write(&go_file, b"go").expect("write go marker");

        for i in 0..40 {
            save_show_format_toolbar_to(&prefs_path, i % 2 == 0)
                .expect("parent save_show_format_toolbar_to");
            save_agent_choices(
                &prefs_path,
                "parent-agent",
                &AgentChoices {
                    model: Some(format!("parent-m-{i}")),
                    thought: Some("medium".into()),
                },
            )
            .expect("parent save_agent_choices");
        }
        save_show_format_toolbar_to(&prefs_path, false).expect("parent final toolbar false");

        let status = child.wait().expect("wait child process");
        assert!(status.success(), "child process exited with {status}");

        let final_raw = std::fs::read_to_string(&prefs_path).expect("read final prefs");
        assert!(
            final_raw.contains("# cross-process user comment preserved"),
            "user comment lost:\n{final_raw}"
        );
        assert!(
            final_raw.contains("other_custom_key = 42"),
            "custom key lost:\n{final_raw}"
        );
        assert_eq!(parse_show_format_toolbar_toml(&final_raw), Ok(false));
        assert!(!load_show_format_toolbar_from(&prefs_path));
        assert_eq!(
            load_agent_choices(&prefs_path, "parent-agent"),
            AgentChoices {
                model: Some("parent-m-39".into()),
                thought: Some("medium".into()),
            }
        );
        assert_eq!(
            load_agent_choices(&prefs_path, "child-agent"),
            AgentChoices {
                model: Some("child-m-39".into()),
                thought: Some("high".into()),
            }
        );
        let leftover_tmp = std::fs::read_dir(dir.path())
            .expect("readdir")
            .flatten()
            .any(|e| e.file_name().to_string_lossy().contains(".tmp."));
        assert!(!leftover_tmp, "atomic writes must not leave .tmp files");
    }
}
