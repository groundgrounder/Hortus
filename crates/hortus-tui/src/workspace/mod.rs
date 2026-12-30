// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Multi-tab workspace state coordinating navigation, history snapshots, settings, and Agent pools.

pub mod agent;
mod history;
pub(crate) mod index;
pub mod quick_open;
pub mod settings;
mod tabs;

pub use history::{ChangeItem, DiffPreviewKind, DiffPreviewLine, make_rollback_temp};
pub use index::{BacklinkItem, OutlineItem, SearchHitItem, TagItem};
pub use quick_open::{DiagramViewerState, QuickOpenCmd, QuickOpenEntry, QuickOpenState};
pub use settings::{
    AgentField, ApiConnectionTester, LiveApiConnectionTester, SettingsAgentProfile,
    SettingsProfileKind, SettingsState, SettingsTab, current_family_variant,
};

use crate::app::external_editor::ExternalEditorCommand;
use crate::app::vim::VimState;
use crate::doc::Mode;
use crate::doc::session::DocSession;
use crate::i18n::{Key, Lang, tr};
use crate::theme::{Palette, resolve_theme_from_config};
use crate::tty::{Proto, ProtoArg};
use crate::ui::SingleLineInput;
use agent::{
    AgentPanelState, ApiModelsFetcher, LiveApiModelsFetcher, default_api_runtime,
    default_cli_runtime,
};
use history::init_history_session;
use hortus_agent::AgentRuntime;
use hortus_agent::api::ApiAgentRuntime;
use hortus_config::{
    API_KEYS_FILE_NAME, API_MODELS_FILE_NAME, ApiModelsStore, ApiSecretStore, Directories,
    FileApiModelsStore, FileApiSecretStore, InMemoryApiModelsStore, InMemoryApiSecretStore, Store,
    TuiConfig, resolve_data_dir_from_env,
};
use hortus_history::HistoryStore;
use hortus_links::KnowledgeIndex;
use hortus_search::SearchIndex;
use index::scan_folder_and_index;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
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
    CustomThemeToml { path: PathBuf },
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

struct ResolvedOpenOptions {
    mode: Option<Mode>,
    proto_arg: Option<ProtoArg>,
    theme: Option<String>,
    cli_lang_override: Option<Lang>,
    cli_keymap_override: Option<Keymap>,
}

pub struct Workspace {
    pub scope: WorkspaceScope,
    pub tabs: Vec<BufferTab>,
    pub active_tab: usize,
    pub(crate) next_tab_id: u64,
    pub left_tab: LeftTab,
    pub right_tab: RightTab,
    pub focus: FocusPane,
    pub left_rail_manual: Option<bool>,
    pub right_rail_manual: Option<bool>,
    pub narrow_overlay_pane: Option<FocusPane>,
    pub left_selected: usize,
    pub right_selected: usize,
    pub active_tag_filter: Option<String>,
    pub search_query: SingleLineInput,
    pub search_hits: Vec<SearchHitItem>,
    pub search_index: SearchIndex,
    pub knowledge_index: KnowledgeIndex,
    pub history_store: Option<HistoryStore>,
    pub history_session_id: Option<String>,
    pub history_note: Option<Key>,
    pub changes: Vec<ChangeItem>,
    pub quick_open: QuickOpenState,
    pub diagram_viewer: DiagramViewerState,
    pub settings: SettingsState,
    pub agent: AgentPanelState,
    pub pending_close_tab: Option<(u64, u64)>,
    pub pending_quit_confirm: Option<Vec<(u64, u64)>>,
    pub pending_restore_confirm: Option<(usize, Vec<(u64, u64)>)>,
    pub pending_force_save: Option<(u64, u64)>,
    pub config_vault_isolated: bool,
    pub config_store: Option<Store>,
    pub config_dir: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub secret_store: Arc<dyn ApiSecretStore>,
    pub models_store: Arc<dyn ApiModelsStore>,
    pub api_tester: Arc<dyn ApiConnectionTester>,
    pub models_fetcher: Arc<dyn ApiModelsFetcher>,
    pub api_runtime: ApiAgentRuntime,
    pub cli_runtime_factory: Arc<dyn Fn() -> AgentRuntime + Send + Sync>,
    pub tui_config: TuiConfig,
    pub cli_mode_override: Option<Mode>,
    pub cli_proto_override: Option<ProtoArg>,
    pub cli_theme_override: Option<String>,
    pub cli_lang_override: Option<Lang>,
    pub cli_keymap_override: Option<Keymap>,
    pub keymap: Keymap,
    pub vim: VimState,
    pub pending_external_editor: Option<ExternalEditorCommand>,
    pub proto: Proto,
    pub lang: Lang,
    pub palette: Palette,
    pub osc66_enabled: bool,
    pub toast: Option<String>,
    pub last_frame_width: u16,
    pub pending_raster_clear: bool,
    pub pending_clipboard_osc52: Option<String>,
}

impl Workspace {
    pub fn open(target: &Path, opts: OpenOptions, env: WorkspaceEnv) -> io::Result<Self> {
        Self::open_with_params(
            target,
            ResolvedOpenOptions {
                mode: opts.mode,
                proto_arg: opts.proto_arg,
                theme: opts.theme,
                cli_lang_override: Some(opts.lang),
                cli_keymap_override: None,
            },
            env,
        )
    }

    pub fn open_with_cli_options(
        target: &Path,
        opts: CliOpenOptions,
        env: WorkspaceEnv,
    ) -> io::Result<Self> {
        Self::open_with_params(
            target,
            ResolvedOpenOptions {
                mode: opts.mode,
                proto_arg: opts.proto_arg,
                theme: opts.theme,
                cli_lang_override: opts.lang,
                cli_keymap_override: opts.keymap,
            },
            env,
        )
    }

    fn open_with_params(
        target: &Path,
        opts: ResolvedOpenOptions,
        env: WorkspaceEnv,
    ) -> io::Result<Self> {
        let abs = std::path::absolute(target)?;
        let meta = fs::metadata(&abs)?;
        let is_dir = meta.is_dir();
        if !is_dir && !meta.is_file() {
            return Err(io::Error::other(
                "target path is neither a file nor a directory",
            ));
        }

        let config_dir = env.dirs.as_ref().map(|d| d.config.clone());
        let mut data_dir = env
            .data_dir_override
            .clone()
            .or_else(|| env.dirs.as_ref().map(|d| d.data.clone()));
        let mut cache_dir = env.dirs.as_ref().map(|d| d.cache.clone());
        let config_inside_vault = is_dir
            && config_dir
                .as_deref()
                .is_some_and(|d| crate::doc::staging::path_inside_vault(d, &abs));
        let data_inside_vault = is_dir
            && data_dir
                .as_deref()
                .is_some_and(|d| crate::doc::staging::path_inside_vault(d, &abs));
        let cache_inside_vault = is_dir
            && cache_dir
                .as_deref()
                .is_some_and(|d| crate::doc::staging::path_inside_vault(d, &abs));
        let config_store = if config_inside_vault {
            None
        } else {
            env.dirs.as_ref().map(|d| Store {
                directories: d.clone(),
            })
        };
        let (secret_store, models_store): (Arc<dyn ApiSecretStore>, Arc<dyn ApiModelsStore>) =
            if data_inside_vault {
                data_dir = None;
                (
                    Arc::new(InMemoryApiSecretStore::new()),
                    Arc::new(InMemoryApiModelsStore::new()),
                )
            } else {
                (env.secret_store, env.models_store)
            };
        if cache_inside_vault {
            cache_dir = None;
        }

        let mut startup_warning = None;
        let warning_lang = opts.cli_lang_override.unwrap_or(Lang::En);
        let tui_config = if let Some(dir) = config_dir.as_deref() {
            match hortus_config::read_tui_config_from_config(dir) {
                Ok(cfg) => cfg,
                Err(_) => {
                    startup_warning = Some(tr(warning_lang, Key::StatusConfigIgnored).to_owned());
                    TuiConfig::default()
                }
            }
        } else {
            TuiConfig::default()
        };
        let lang = resolve_language(opts.cli_lang_override, &tui_config);
        let keymap = resolve_keymap(opts.cli_keymap_override, &tui_config);
        if startup_warning.is_none()
            && (config_inside_vault || data_inside_vault || cache_inside_vault)
        {
            startup_warning = Some(tr(lang, Key::StatusHistorySkippedVault).to_owned());
        }

        let resolved_theme = resolve_theme_from_config(
            opts.theme.as_deref(),
            tui_config.theme.as_deref(),
            config_dir.as_deref(),
        );
        if startup_warning.is_none() && resolved_theme.warning.is_some() {
            startup_warning = Some(tr(lang, Key::StatusThemeWarning).to_owned());
        }
        let palette = resolved_theme.palette;
        let proto = resolve_effective_proto(opts.proto_arg, &tui_config);
        let osc66_enabled = resolve_effective_osc66(opts.proto_arg, &tui_config);
        let default_mode = effective_mode(opts.mode, &tui_config, is_dir);

        let (
            scope,
            tabs,
            search_index,
            knowledge_index,
            history_store,
            history_session_id,
            history_note,
        ) = if is_dir {
            let (root, files, search_index, knowledge_index) = scan_folder_and_index(&abs)?;
            let tab = if let Some(first) = files.first() {
                let session = DocSession::open_folder_file(&root, first, default_mode)?;
                BufferTab {
                    id: 1,
                    kind: TabKind::VaultNote {
                        rel_path: first.clone(),
                    },
                    display_name: first.clone(),
                    session,
                }
            } else {
                BufferTab {
                    id: 1,
                    kind: TabKind::VaultNote {
                        rel_path: String::new(),
                    },
                    display_name: String::new(),
                    session: DocSession::empty_folder(root.clone(), default_mode),
                }
            };
            let (hs, sid, note) = if data_inside_vault {
                (None, None, Some(Key::StatusHistorySkippedVault))
            } else {
                init_history_session(
                    &root,
                    data_dir.as_deref(),
                    config_store.as_ref(),
                    env.create_history_snapshot,
                )
            };
            (
                WorkspaceScope::Folder { root, files },
                vec![tab],
                search_index,
                knowledge_index,
                hs,
                sid,
                note,
            )
        } else {
            let session = DocSession::open_standalone(&abs, Some(default_mode))?;
            let canonical_path = session
                .standalone_path()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| abs.clone());
            let display_path = match &session.scope {
                crate::doc::SessionScope::Standalone { display_path, .. } => display_path.clone(),
                _ => canonical_path.clone(),
            };
            let display_name = session.display_name.clone();
            (
                WorkspaceScope::Standalone {
                    canonical_path: canonical_path.clone(),
                    display_path,
                },
                vec![BufferTab {
                    id: 1,
                    kind: TabKind::StandaloneFile {
                        path: canonical_path,
                    },
                    display_name,
                    session,
                }],
                SearchIndex::new(),
                KnowledgeIndex::new(),
                None,
                None,
                None,
            )
        };

        let mut ws = Self {
            scope,
            tabs,
            active_tab: 0,
            next_tab_id: 2,
            left_tab: LeftTab::Files,
            right_tab: RightTab::Changes,
            focus: FocusPane::Center,
            left_rail_manual: None,
            right_rail_manual: None,
            narrow_overlay_pane: None,
            left_selected: 0,
            right_selected: 0,
            active_tag_filter: None,
            search_query: SingleLineInput::default(),
            search_hits: Vec::new(),
            search_index,
            knowledge_index,
            history_store,
            history_session_id,
            history_note,
            changes: Vec::new(),
            quick_open: QuickOpenState::default(),
            diagram_viewer: DiagramViewerState::default(),
            settings: SettingsState::default(),
            agent: AgentPanelState::default(),
            pending_close_tab: None,
            pending_quit_confirm: None,
            pending_restore_confirm: None,
            pending_force_save: None,
            config_vault_isolated: config_inside_vault,
            config_store,
            config_dir,
            data_dir,
            cache_dir,
            secret_store,
            models_store,
            api_tester: env.api_tester,
            models_fetcher: env.models_fetcher,
            api_runtime: env.api_runtime,
            cli_runtime_factory: env.cli_runtime_factory,
            tui_config,
            cli_mode_override: opts.mode,
            cli_proto_override: opts.proto_arg,
            cli_theme_override: opts.theme,
            cli_lang_override: opts.cli_lang_override,
            cli_keymap_override: opts.cli_keymap_override,
            keymap,
            vim: VimState::default(),
            pending_external_editor: None,
            proto,
            lang,
            palette,
            osc66_enabled,
            toast: startup_warning,
            last_frame_width: 140,
            pending_raster_clear: false,
            pending_clipboard_osc52: None,
        };
        ws.reload_settings_profiles();
        if ws.is_folder() {
            ws.refresh_changes();
        }
        ws.rebuild_quick_open_entries();
        Ok(ws)
    }

    pub fn is_folder(&self) -> bool {
        matches!(self.scope, WorkspaceScope::Folder { .. })
    }

    pub fn folder_root(&self) -> Option<&Path> {
        match &self.scope {
            WorkspaceScope::Folder { root, .. } => Some(root.as_path()),
            WorkspaceScope::Standalone { .. } => None,
        }
    }

    pub fn folder_name(&self) -> String {
        match &self.scope {
            WorkspaceScope::Folder { root, .. } => root
                .file_name()
                .map(|n| format!("{}/", n.to_string_lossy()))
                .unwrap_or_else(|| "/".into()),
            WorkspaceScope::Standalone { .. } => String::new(),
        }
    }

    pub fn folder_files(&self) -> &[String] {
        match &self.scope {
            WorkspaceScope::Folder { files, .. } => files,
            WorkspaceScope::Standalone { .. } => &[],
        }
    }

    pub fn filtered_files(&self) -> Vec<String> {
        let files = self.folder_files();
        if let Some(tag) = &self.active_tag_filter {
            let matching = self.knowledge_index.notes_with_tag(tag);
            files
                .iter()
                .filter(|f| matching.iter().any(|m| m == *f))
                .cloned()
                .collect()
        } else {
            files.to_vec()
        }
    }

    pub fn active_tab_ref(&self) -> &BufferTab {
        &self.tabs[self.active_tab.min(self.tabs.len().saturating_sub(1))]
    }

    pub fn active_tab_mut(&mut self) -> &mut BufferTab {
        let idx = self.active_tab.min(self.tabs.len().saturating_sub(1));
        &mut self.tabs[idx]
    }

    pub fn active_session(&self) -> &DocSession {
        &self.active_tab_ref().session
    }

    pub fn active_session_mut(&mut self) -> &mut DocSession {
        &mut self.active_tab_mut().session
    }

    pub fn dirty_tabs_snapshot(&self) -> Vec<(u64, u64)> {
        self.tabs
            .iter()
            .filter(|t| t.session.dirty)
            .map(|t| (t.id, t.session.doc.revision()))
            .collect()
    }

    pub fn clamp_focus_for_width(&mut self, term_width: u16) {
        if term_width < NARROW_WIDTH_BREAKPOINT
            && self.narrow_overlay_pane.is_none()
            && matches!(self.focus, FocusPane::Left | FocusPane::Right)
        {
            self.focus = FocusPane::Center;
        }
    }

    pub fn left_rail_visible(&self, term_width: u16) -> bool {
        self.is_folder()
            && if term_width < NARROW_WIDTH_BREAKPOINT {
                self.narrow_overlay_pane == Some(FocusPane::Left)
            } else {
                self.left_rail_manual.unwrap_or(true)
            }
    }

    pub fn right_rail_visible(&self, term_width: u16) -> bool {
        self.is_folder()
            && if term_width < NARROW_WIDTH_BREAKPOINT {
                self.narrow_overlay_pane == Some(FocusPane::Right)
            } else {
                self.right_rail_manual.unwrap_or(true)
            }
    }

    pub fn toggle_left_rail(&mut self, term_width: u16) {
        if !self.is_folder() {
            return;
        }
        if term_width < NARROW_WIDTH_BREAKPOINT {
            self.narrow_overlay_pane = if self.narrow_overlay_pane == Some(FocusPane::Left) {
                self.focus = FocusPane::Center;
                None
            } else {
                self.focus = FocusPane::Left;
                Some(FocusPane::Left)
            };
        } else {
            let cur = self.left_rail_manual.unwrap_or(true);
            self.left_rail_manual = Some(!cur);
            if cur && self.focus == FocusPane::Left {
                self.focus = FocusPane::Center;
            }
        }
    }

    pub fn toggle_right_rail(&mut self, term_width: u16) {
        if !self.is_folder() {
            return;
        }
        if term_width < NARROW_WIDTH_BREAKPOINT {
            self.narrow_overlay_pane = if self.narrow_overlay_pane == Some(FocusPane::Right) {
                self.focus = FocusPane::Center;
                None
            } else {
                self.focus = FocusPane::Right;
                Some(FocusPane::Right)
            };
        } else {
            let cur = self.right_rail_manual.unwrap_or(true);
            self.right_rail_manual = Some(!cur);
            if cur && self.focus == FocusPane::Right {
                self.focus = FocusPane::Center;
            }
        }
    }

    pub fn select_left_tab(&mut self, tab: LeftTab, term_width: u16) {
        if !self.is_folder() {
            return;
        }
        self.left_tab = tab;
        self.left_selected = 0;
        self.focus = FocusPane::Left;
        if term_width < NARROW_WIDTH_BREAKPOINT {
            self.narrow_overlay_pane = Some(FocusPane::Left);
        } else if self.left_rail_manual == Some(false) {
            self.left_rail_manual = Some(true);
        }
        if tab == LeftTab::Search {
            self.update_search_hits();
        }
    }

    pub fn select_right_tab(&mut self, tab: RightTab, term_width: u16) {
        if !self.is_folder() {
            return;
        }
        self.right_tab = tab;
        self.right_selected = 0;
        self.focus = FocusPane::Right;
        if term_width < NARROW_WIDTH_BREAKPOINT {
            self.narrow_overlay_pane = Some(FocusPane::Right);
        } else if self.right_rail_manual == Some(false) {
            self.right_rail_manual = Some(true);
        }
        if tab == RightTab::Changes {
            self.refresh_changes();
        }
    }

    pub fn default_note_mode(&self) -> Mode {
        effective_mode(self.cli_mode_override, &self.tui_config, self.is_folder())
    }

    pub fn configured_default_mode(&self) -> Mode {
        effective_mode(None, &self.tui_config, self.is_folder())
    }

    pub fn clear_pending_confirms(&mut self) {
        self.pending_quit_confirm = None;
        self.pending_close_tab = None;
        self.pending_restore_confirm = None;
        self.pending_force_save = None;
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.close_backend_and_finish_history();
    }
}

pub(crate) fn resolve_language(cli: Option<Lang>, tui_cfg: &TuiConfig) -> Lang {
    cli.unwrap_or_else(|| Lang::from_config(tui_cfg.language.as_deref()))
}

pub(crate) fn resolve_keymap(cli: Option<Keymap>, tui_cfg: &TuiConfig) -> Keymap {
    cli.unwrap_or_else(|| Keymap::from_config(tui_cfg.keymap.as_deref()))
}

fn effective_mode(cli: Option<Mode>, tui_cfg: &TuiConfig, is_folder: bool) -> Mode {
    if let Some(m) = cli {
        return m;
    }
    if let Some(cfg_mode) = tui_cfg.default_mode.as_deref()
        && let Ok(parsed) = Mode::parse(cfg_mode)
    {
        return parsed;
    }
    if is_folder { Mode::Read } else { Mode::Edit }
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
