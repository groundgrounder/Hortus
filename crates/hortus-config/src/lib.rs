//! 配置、布局和可删除的会话缓存；所有写入都在目标目录原子替换。
mod agent_discovery;
mod api_agent;
mod api_secret_store;
mod atomic_io;
mod directories;
mod external_editor;
mod settings;
mod sha256;
pub mod tui_theme;

pub use agent_discovery::*;
pub use api_agent::*;
pub use api_secret_store::*;
pub use atomic_io::atomic_write;
pub use directories::*;
pub use external_editor::*;
pub use settings::*;
pub use tui_theme::*;

use crate::atomic_io::{acquire_file_lock, config_write_guard, set_value};
use crate::settings::{invalid_font_size, normalize_color_scheme, normalized_font};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) const LEGACY_CONFIG_ENV: &str = "MARKNOTE_CONFIG_DIR";
pub(crate) const LEGACY_CACHE_ENV: &str = "MARKNOTE_CACHE_DIR";
pub(crate) const LEGACY_CONFIG_REL: &str = ".config/marknote";
pub(crate) const LEGACY_MACOS_CACHE_REL: &str = "Library/Caches/MarkNote";
pub(crate) const LEGACY_XDG_CACHE_NAME: &str = "marknote";

pub const DEFAULT_CONFIG: &str = "\
# Hortus general settings. Layout and session state live in layout.toml and the system cache directory.
# Body font size in points.
font_size = 15.0
default_view = \"reading\"

# body_font = \"Serif\"
# code_font = \"Monospace\"
# Terminal monospace font family. Leave unset or remove to follow the system SF Mono font.
# terminal_font = \"Menlo\"

# Optional Agent launch template (disabled by default). `command` is the executable;
# bare command names are resolved via PATH at app launch. Each entry in `args` is passed
# as a single argv element without shell splitting; \"{guide}\" expands to the built-in guide.
# Any `command` containing a path separator must be an absolute path.
# [agent]
# command = \"codex\"
# args = [\"{guide}\"]
";

/// 内置 Agent 指南；CLI 与 FFI 共用同一份文本。
pub const AGENT_GUIDE: &str = include_str!("../agent-guide.md");

pub struct Store {
    pub directories: Directories,
}

impl Store {
    pub fn open(directories: Directories) -> io::Result<Self> {
        fs::create_dir_all(&directories.config)?;
        fs::create_dir_all(&directories.cache)?;
        let store = Self { directories };
        if !store.config_path().exists() {
            atomic_write(&store.config_path(), DEFAULT_CONFIG.as_bytes())?;
        }
        store.settings()?;
        Ok(store)
    }

    pub(crate) fn config_path(&self) -> PathBuf {
        self.directories.config.join("config.toml")
    }

    pub fn settings(&self) -> io::Result<Settings> {
        let mut settings: Settings = atomic_io::read_toml(&self.config_path())?;
        settings.body_font = normalized_font("body_font", settings.body_font.as_deref())?;
        settings.code_font = normalized_font("code_font", settings.code_font.as_deref())?;
        settings.terminal_font =
            normalized_font("terminal_font", settings.terminal_font.as_deref())?;
        if invalid_font_size(settings.font_size) {
            return Err(io::Error::other("config.font_size_invalid"));
        }
        Ok(settings)
    }

    /// 读取顶层可选 `color_scheme`（`"system"` / `"light"` / `"dark"`，缺省或空白视为 `"system"`）。
    pub fn color_scheme(&self) -> io::Result<String> {
        let raw = self.read_color_scheme()?.unwrap_or_default();
        normalize_color_scheme(&raw).map(str::to_owned)
    }

    /// 缺少文件或顶层键时返回 `None`，显式有效时返回规范值。
    /// 显式空白、非字符串和未知值返回 `config.color_scheme_invalid`，迁移时只应对 `None` 写入旧值。
    pub fn explicit_color_scheme(&self) -> io::Result<Option<String>> {
        match self.read_color_scheme() {
            Ok(None) => Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Ok(Some(raw)) if !raw.trim().is_empty() => {
                normalize_color_scheme(&raw).map(|value| Some(value.to_owned()))
            }
            Ok(Some(_)) => Err(io::Error::other("config.color_scheme_invalid")),
            Err(error) => Err(error),
        }
    }

    fn read_color_scheme(&self) -> io::Result<Option<String>> {
        let bytes = fs::read(self.config_path())?;
        let text = String::from_utf8(bytes).map_err(|_| io::Error::other("config.invalid_utf8"))?;
        let document = text
            .parse::<toml_edit::DocumentMut>()
            .map_err(|_| io::Error::other("config.invalid_toml"))?;
        document
            .get("color_scheme")
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| io::Error::other("config.color_scheme_invalid"))
            })
            .transpose()
    }

    /// 原地更新顶层 `color_scheme` 并返回写前/写后摘要 `(before_digest, after_digest)`，
    /// 完整保留用户注释、未知键与既有配置段。
    pub fn save_color_scheme_with_digests(&self, scheme: &str) -> io::Result<(String, String)> {
        let normalized = normalize_color_scheme(scheme)?;
        let (_, before_digest, after_digest) =
            self.mutate_config_document(false, None, |document, _| {
                set_value(
                    document.as_table_mut(),
                    "color_scheme",
                    toml_edit::Value::from(normalized),
                );
                Ok(())
            })?;
        Ok((before_digest, after_digest))
    }

    /// 原地更新顶层 `color_scheme`，完整保留用户注释、未知键与既有配置段。
    pub fn save_color_scheme(&self, scheme: &str) -> io::Result<()> {
        self.save_color_scheme_with_digests(scheme).map(|_| ())
    }

    /// Reads structured `[tui]` settings without creating or rewriting `config.toml`.
    pub fn tui_config(&self) -> io::Result<TuiConfig> {
        tui_theme::read_tui_config_from_config(&self.directories.config)
    }

    /// Ensures `config.toml` exists with pure-English default comments and returns its path.
    pub fn ensure_config_file(&self) -> io::Result<PathBuf> {
        let _guard = config_write_guard();
        let _flock = acquire_file_lock(&self.directories.config, ".config.lock")?;
        let path = self.config_path();
        if !path.exists() {
            atomic_write(&path, DEFAULT_CONFIG.as_bytes())?;
        }
        Ok(path)
    }

    /// Updates `[tui]` keys in place while preserving existing comments, unknown keys,
    /// `[[vault]]`, `[agent]`, `[[agent.profiles]]`, and `[[agent.api_profiles]]`.
    pub fn save_tui_config(&self, patch: &TuiConfigPatch) -> io::Result<TuiConfig> {
        let (cfg, _, _) = self.mutate_config_document(true, None, |document, _| {
            tui_theme::apply_tui_config_patch(document, patch)?;
            tui_theme::read_tui_config_from_document(document)
        })?;
        Ok(cfg)
    }

    /// Updates only `base_url` of one `[[agent.api_profiles]]` entry in place,
    /// preserving optional fields, comments, and unknown keys; inserts a new entry if absent.
    pub fn update_api_agent_profile_base_url(&self, profile: &ApiAgentProfile) -> io::Result<()> {
        let normalized = profile.normalized()?;
        self.mutate_config_document(true, None, |document, _| {
            api_agent::set_api_profile_base_url_in_place(document, &normalized)
        })
        .map(|_| ())
    }

    /// Updates `[agent].default_profile` in place after verifying `profile_id` exists in
    /// `[[agent.profiles]]` or `[[agent.api_profiles]]`, preserving comments, unknown keys,
    /// and both profile tables while stripping any stray `api_key`.
    pub fn save_agent_default_profile(&self, profile_id: &str) -> io::Result<()> {
        self.mutate_config_document(false, None, |document, _| {
            api_agent::set_agent_default_profile_in_place(document, profile_id)
        })
        .map(|_| ())
    }

    /// Updates only `model` and `reasoning_effort` of one `[[agent.api_profiles]]` entry
    /// in place, removing `reasoning_effort` when `None` and preserving existing fields,
    /// comments, and unknown keys; inserts a new entry if absent.
    pub fn update_api_agent_profile_model_and_effort(
        &self,
        profile: &ApiAgentProfile,
    ) -> io::Result<()> {
        let normalized = profile.normalized()?;
        self.mutate_config_document(true, None, |document, _| {
            api_agent::set_api_profile_model_and_effort_in_place(document, &normalized)
        })
        .map(|_| ())
    }

    pub fn data_root(&self) -> &Path {
        &self.directories.data
    }

    /// 即使用户把覆盖目录或其祖先当成库打开，也不能让配置写进笔记库。
    pub fn validate_vault(&self, root: &Path) -> io::Result<()> {
        let root = fs::canonicalize(root)?;
        for directory in [
            &self.directories.config,
            &self.directories.cache,
            &self.directories.data,
        ] {
            let path = canonicalize_allow_missing(directory)?;
            if path.starts_with(&root) {
                return Err(io::Error::other("config.vault_contains_state"));
            }
        }
        Ok(())
    }
}

/// Returns `true` when `path` is a regular file (or symlink to one) executable by this process.
/// Uses `access(X_OK)` on Unix so ACLs, ownership, and `noexec` mounts are honored.
pub fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        unsafe { libc::access(c_path.as_ptr(), libc::X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests;
