// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Core workspace types, environment configuration, and startup option resolution.

use crate::doc::Mode;
use crate::doc::session::DocSession;
use crate::i18n::Lang;
use crate::tty::{Proto, ProtoArg};
use crate::workspace::agent::{
    ApiModelsFetcher, LiveApiModelsFetcher, default_api_runtime, default_cli_runtime,
};
use crate::workspace::settings::{ApiConnectionTester, LiveApiConnectionTester};
use hortus_agent::AgentRuntime;
use hortus_agent::api::ApiAgentRuntime;
use hortus_config::{
    API_KEYS_FILE_NAME, API_MODELS_FILE_NAME, ApiModelsStore, ApiSecretStore, Directories,
    FileApiModelsStore, FileApiSecretStore, InMemoryApiModelsStore, InMemoryApiSecretStore,
    TuiConfig, resolve_data_dir_from_env,
};
use std::path::PathBuf;
use std::sync::Arc;

pub const NARROW_WIDTH_BREAKPOINT: u16 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftTab {
    Files,
    Search,
    Tags,
}

impl LeftTab {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "files" => Ok(Self::Files),
            "search" => Ok(Self::Search),
            "tags" => Ok(Self::Tags),
            other => Err(format!(
                "invalid --left-tab value {other}; expected files, search, or tags"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightTab {
    Outline,
    Backlinks,
    Changes,
    Agent,
}

impl RightTab {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "outline" => Ok(Self::Outline),
            "backlinks" => Ok(Self::Backlinks),
            "changes" => Ok(Self::Changes),
            "agent" => Ok(Self::Agent),
            other => Err(format!(
                "invalid --right-tab value {other}; expected outline, backlinks, changes, or agent"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusPane {
    Center,
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabKind {
    VaultNote { rel_path: String },
    ConfigToml { path: PathBuf },
    CustomThemeToml { path: PathBuf, stem: String },
    StandaloneFile { path: PathBuf },
}

pub struct BufferTab {
    pub id: u64,
    pub kind: TabKind,
    pub display_name: String,
    pub session: DocSession,
}

#[derive(Clone, Debug)]
pub enum WorkspaceScope {
    Folder {
        root: PathBuf,
        root_id: crate::doc::staging::DirIdentity,
        files: Vec<String>,
    },
    Standalone {
        canonical_path: PathBuf,
        display_path: PathBuf,
    },
}

#[derive(Clone)]
pub struct WorkspaceEnv {
    pub dirs: Option<Directories>,
    pub data_dir_override: Option<PathBuf>,
    pub secret_store: Arc<dyn ApiSecretStore>,
    pub models_store: Arc<dyn ApiModelsStore>,
    pub api_tester: Arc<dyn ApiConnectionTester>,
    pub models_fetcher: Arc<dyn ApiModelsFetcher>,
    pub api_runtime: ApiAgentRuntime,
    pub cli_runtime_factory: Arc<dyn Fn() -> AgentRuntime + Send + Sync>,
    pub create_history_snapshot: bool,
}

impl WorkspaceEnv {
    pub fn from_env(create_history_snapshot: bool) -> Self {
        let dirs = Directories::resolve_from_env().ok();
        let data_dir = dirs
            .as_ref()
            .map(|d| d.data.clone())
            .or_else(|| resolve_data_dir_from_env().ok());
        let (secret_store, models_store): (Arc<dyn ApiSecretStore>, Arc<dyn ApiModelsStore>) =
            if let Some(d) = data_dir.as_deref() {
                (
                    Arc::new(FileApiSecretStore::new(d.join(API_KEYS_FILE_NAME))),
                    Arc::new(FileApiModelsStore::new(d.join(API_MODELS_FILE_NAME))),
                )
            } else {
                (
                    Arc::new(InMemoryApiSecretStore::new()),
                    Arc::new(InMemoryApiModelsStore::new()),
                )
            };
        Self {
            dirs,
            data_dir_override: data_dir,
            secret_store,
            models_store,
            api_tester: Arc::new(LiveApiConnectionTester),
            models_fetcher: Arc::new(LiveApiModelsFetcher),
            api_runtime: default_api_runtime(),
            cli_runtime_factory: Arc::new(default_cli_runtime),
            create_history_snapshot,
        }
    }

    pub fn for_dirs(
        dirs: Directories,
        secret_store: Arc<dyn ApiSecretStore>,
        api_tester: Arc<dyn ApiConnectionTester>,
        create_history_snapshot: bool,
    ) -> Self {
        let models_store: Arc<dyn ApiModelsStore> = Arc::new(FileApiModelsStore::new(
            dirs.data.join(API_MODELS_FILE_NAME),
        ));
        let data_dir = dirs.data.clone();
        Self {
            dirs: Some(dirs),
            data_dir_override: Some(data_dir),
            secret_store,
            models_store,
            api_tester,
            models_fetcher: Arc::new(LiveApiModelsFetcher),
            api_runtime: default_api_runtime(),
            cli_runtime_factory: Arc::new(default_cli_runtime),
            create_history_snapshot,
        }
    }

    pub fn with_models_fetcher(mut self, models_fetcher: Arc<dyn ApiModelsFetcher>) -> Self {
        self.models_fetcher = models_fetcher;
        self
    }

    pub fn with_cli_runtime_factory(
        mut self,
        factory: Arc<dyn Fn() -> AgentRuntime + Send + Sync>,
    ) -> Self {
        self.cli_runtime_factory = factory;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Keymap {
    #[default]
    Default,
    Vim,
}

impl Keymap {
    pub fn from_config(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("vim") => Self::Vim,
            _ => Self::Default,
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "default" | "standard" => Ok(Self::Default),
            "vim" => Ok(Self::Vim),
            other => Err(format!(
                "invalid --keymap value {other}; expected default or vim"
            )),
        }
    }

    pub fn as_config_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Vim => "vim",
        }
    }
}

pub struct OpenOptions {
    pub mode: Option<Mode>,
    pub proto_arg: Option<ProtoArg>,
    pub theme: Option<String>,
    pub lang: Lang,
}

pub struct CliOpenOptions {
    pub mode: Option<Mode>,
    pub proto_arg: Option<ProtoArg>,
    pub theme: Option<String>,
    pub lang: Option<Lang>,
    pub keymap: Option<Keymap>,
}

pub(super) struct ResolvedOpenOptions {
    pub mode: Option<Mode>,
    pub proto_arg: Option<ProtoArg>,
    pub theme: Option<String>,
    pub cli_lang_override: Option<Lang>,
    pub cli_keymap_override: Option<Keymap>,
}

pub(crate) fn resolve_language(cli: Option<Lang>, tui_cfg: &TuiConfig) -> Lang {
    cli.unwrap_or_else(|| Lang::from_config(tui_cfg.language.as_deref()))
}

pub(crate) fn resolve_keymap(cli: Option<Keymap>, tui_cfg: &TuiConfig) -> Keymap {
    cli.unwrap_or_else(|| Keymap::from_config(tui_cfg.keymap.as_deref()))
}

pub(crate) fn normalize_mode_for_keymap(mode: Mode, keymap: Keymap) -> Mode {
    if keymap == Keymap::Vim && mode == Mode::Read {
        Mode::Edit
    } else {
        mode
    }
}

pub(super) fn effective_mode(
    cli: Option<Mode>,
    tui_cfg: &TuiConfig,
    is_folder: bool,
    keymap: Keymap,
) -> Mode {
    let raw = if let Some(m) = cli {
        m
    } else if let Some(cfg_mode) = tui_cfg.default_mode.as_deref()
        && let Ok(parsed) = Mode::parse(cfg_mode)
    {
        parsed
    } else if is_folder {
        Mode::Read
    } else {
        Mode::Edit
    };
    normalize_mode_for_keymap(raw, keymap)
}

pub(crate) fn resolve_effective_proto(cli: Option<ProtoArg>, tui_cfg: &TuiConfig) -> Proto {
    if let Some(arg) = cli {
        return Proto::resolve(arg);
    }
    match tui_cfg.graphics_protocol.as_deref() {
        Some("kitty_unicode" | "kitty") => Proto::Kitty,
        Some("ascii") => Proto::Ascii,
        _ => Proto::resolve(ProtoArg::Auto),
    }
}

pub(crate) fn resolve_effective_osc66(cli: Option<ProtoArg>, tui_cfg: &TuiConfig) -> bool {
    if let Some(explicit) = tui_cfg.osc66_heading_scale {
        return explicit;
    }
    match cli {
        Some(ProtoArg::Kitty) => true,
        Some(ProtoArg::Ascii) => false,
        Some(ProtoArg::Auto) | None => match tui_cfg.graphics_protocol.as_deref() {
            Some("ascii") => false,
            Some("kitty_unicode" | "kitty") => true,
            _ => crate::tty::detect_terminal_caps_from_env().default_osc66,
        },
    }
}
