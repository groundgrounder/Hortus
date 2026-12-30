// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Multi-tab workspace state coordinating knowledge navigation, session snapshots,
//! standalone-to-folder upgrade, quick open, diagram viewer, and live settings.

use crate::agent_panel::{
    ActiveBackend, AgentMessage, AgentPanelState, AgentPicker, ApiModelsFetcher, ConfiguredProfile,
    EffortLevel, LiveApiModelsFetcher, ModelsRefreshOutcome, SlashCmd, apply_api_event,
    apply_cli_event, build_api_connection, build_cli_session_config, build_model_options,
    canonical_api_profile_name, cycle_permission_mode, default_api_runtime, default_cli_runtime,
    is_local_http_endpoint, localized_api_error, localized_runtime_error,
    merge_configured_profiles, permission_label_key,
};
use crate::i18n::{
    Key, Lang, format_effort_switched, format_model_switched, format_models_ok,
    format_perm_switched, format_test_error, tr,
};
use crate::protocol::{Proto, ProtoArg};
use crate::session::{DocSession, Mode, SaveError, SourcePos, utf16_to_source_pos};
use crate::theme::{Palette, THEME_FAMILIES, custom_theme_toml_for_palette, resolve_theme};
use hortus_agent::api::{
    ApiAgentRuntime, ApiCancellation, ApiConnectionConfig, ApiError, ApiFormat, ApiSessionConfig,
    ApiTimeouts, list_api_models,
};
use hortus_agent::{AgentRuntime, ApprovalDecision, PermissionMode, ProxyPolicy, TurnInput};
use hortus_config::{
    API_KEYS_FILE_NAME, API_MODELS_FILE_NAME, ApiAgentProfile, ApiModelsStore, ApiSecretStore,
    Directories, FileApiModelsStore, FileApiSecretStore, InMemoryApiModelsStore,
    InMemoryApiSecretStore, Store, TuiConfig, TuiConfigPatch,
};
use hortus_history::review::{ChangeKind, ReviewEntry};
use hortus_history::rollback::RollbackExpectation;
use hortus_history::{HistoryStore, SessionState};
use hortus_links::{KnowledgeIndex, LinkResolution};
use hortus_search::SearchIndex;
use hortus_vault::{
    FileKind, PLAIN_TEXT_SEARCH_MAX_BYTES, Vault, compare_names, file_kind, is_knowledge_note,
    note::{DiskVersion, Format},
};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

pub const NARROW_WIDTH_BREAKPOINT: u16 = 100;
const MAX_DIFF_PREVIEW_LINES: usize = 6;
const MCP_SNIPPET: &str = r#"{"mcpServers":{"hortus":{"command":"hortus","args":["mcp"]}}}"#;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    Editor,
    Agent,
}

impl SettingsTab {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "appearance" => Ok(Self::Appearance),
            "editor" => Ok(Self::Editor),
            "agent" => Ok(Self::Agent),
            other => Err(format!(
                "invalid --open-settings value {other}; expected appearance, editor, or agent"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentField {
    BaseUrl,
    ApiKey,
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

#[derive(Clone, Debug)]
pub struct SearchHitItem {
    pub path: String,
    pub count: u32,
    pub line: usize,
    pub snippet: String,
}

#[derive(Clone, Debug)]
pub struct TagItem {
    pub tag: String,
    pub raw: String,
    pub count: usize,
}

#[derive(Clone, Debug)]
pub struct OutlineItem {
    pub level: u8,
    pub title: String,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct BacklinkItem {
    pub source: String,
    pub line: usize,
    pub snippet: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffPreviewKind {
    Added,
    Removed,
}

#[derive(Clone, Debug)]
pub struct DiffPreviewLine {
    pub kind: DiffPreviewKind,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct ChangeItem {
    pub entry: ReviewEntry,
    pub add_count: usize,
    pub del_count: usize,
    pub preview_lines: Vec<DiffPreviewLine>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickOpenCmd {
    OpenSettings,
    EditConfigToml,
}

#[derive(Clone, Debug)]
pub enum QuickOpenEntry {
    Command {
        cmd: QuickOpenCmd,
        label: Key,
        hint: Key,
    },
    Note {
        path: String,
        title: String,
    },
}

#[derive(Clone, Debug, Default)]
pub struct QuickOpenState {
    pub open: bool,
    pub query: String,
    pub selected: usize,
    pub entries: Vec<QuickOpenEntry>,
}

#[derive(Clone, Debug)]
pub struct DiagramViewerState {
    pub open: bool,
    pub diagram_idx: usize,
    pub source: String,
    pub zoom: f64,
    pub pan_x: isize,
    pub pan_y: isize,
}

impl Default for DiagramViewerState {
    fn default() -> Self {
        Self {
            open: false,
            diagram_idx: 0,
            source: String::new(),
            zoom: 1.0,
            pan_x: 0,
            pan_y: 0,
        }
    }
}

#[derive(Clone, Debug)]
pub enum SettingsProfileKind {
    Api {
        format: ApiFormat,
        base_url: String,
        model: String,
    },
    Cli {
        command: String,
    },
}

#[derive(Clone, Debug)]
pub struct SettingsAgentProfile {
    pub id: String,
    pub name: String,
    pub kind: SettingsProfileKind,
}

#[derive(Clone, Debug)]
pub struct SettingsState {
    pub open: bool,
    pub tab: SettingsTab,
    pub selected_row: usize,
    pub editing_field: Option<AgentField>,
    pub show_api_key: bool,
    pub active_profile_idx: usize,
    pub profiles: Vec<SettingsAgentProfile>,
    pub base_url_draft: String,
    pub api_key_draft: String,
    pub feedback: Option<String>,
    pub last_copied_mcp: Option<String>,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            open: false,
            tab: SettingsTab::Appearance,
            selected_row: 0,
            editing_field: None,
            show_api_key: false,
            active_profile_idx: 0,
            profiles: Vec::new(),
            base_url_draft: String::new(),
            api_key_draft: String::new(),
            feedback: None,
            last_copied_mcp: None,
        }
    }
}

pub trait ApiConnectionTester: Send + Sync {
    fn test_connection(
        &self,
        connection: ApiConnectionConfig,
        model: String,
        cancel: ApiCancellation,
    ) -> Result<usize, ApiError>;
}

pub struct LiveApiConnectionTester;

impl ApiConnectionTester for LiveApiConnectionTester {
    fn test_connection(
        &self,
        mut connection: ApiConnectionConfig,
        _model: String,
        cancel: ApiCancellation,
    ) -> Result<usize, ApiError> {
        let lower = connection.base_url.to_ascii_lowercase();
        if lower.starts_with("http://127.0.0.1")
            || lower.starts_with("http://localhost")
            || lower.starts_with("http://[::1]")
        {
            connection.proxy = ProxyPolicy::ForceDirect;
        }
        list_api_models(connection, cancel).map(|res| res.models.len())
    }
}

#[derive(Clone)]
pub struct WorkspaceEnv {
    pub dirs: Option<Directories>,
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
        let (secret_store, models_store): (Arc<dyn ApiSecretStore>, Arc<dyn ApiModelsStore>) =
            if let Some(d) = &dirs {
                (
                    Arc::new(FileApiSecretStore::new(d.data.join(API_KEYS_FILE_NAME))),
                    Arc::new(FileApiModelsStore::new(d.data.join(API_MODELS_FILE_NAME))),
                )
            } else {
                (
                    Arc::new(InMemoryApiSecretStore::new()),
                    Arc::new(InMemoryApiModelsStore::new()),
                )
            };
        Self {
            dirs,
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
        Self {
            dirs: Some(dirs),
            secret_store,
            models_store,
            api_tester,
            models_fetcher: Arc::new(LiveApiModelsFetcher),
            api_runtime: default_api_runtime(),
            cli_runtime_factory: Arc::new(default_cli_runtime),
            create_history_snapshot,
        }
    }

    pub fn with_models_store(mut self, models_store: Arc<dyn ApiModelsStore>) -> Self {
        self.models_store = models_store;
        self
    }

    pub fn with_models_fetcher(mut self, models_fetcher: Arc<dyn ApiModelsFetcher>) -> Self {
        self.models_fetcher = models_fetcher;
        self
    }

    pub fn with_api_runtime(mut self, api_runtime: ApiAgentRuntime) -> Self {
        self.api_runtime = api_runtime;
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

pub struct OpenOptions {
    pub mode: Option<Mode>,
    pub proto_arg: Option<ProtoArg>,
    pub theme: Option<String>,
    pub lang: Lang,
}

pub struct Workspace {
    pub scope: WorkspaceScope,
    pub tabs: Vec<BufferTab>,
    pub active_tab: usize,
    next_tab_id: u64,
    pub left_tab: LeftTab,
    pub right_tab: RightTab,
    pub focus: FocusPane,
    pub left_rail_manual: Option<bool>,
    pub right_rail_manual: Option<bool>,
    pub narrow_overlay_pane: Option<FocusPane>,
    pub left_selected: usize,
    pub right_selected: usize,
    pub active_tag_filter: Option<String>,
    pub search_query: String,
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
    pub pending_close_tab: Option<usize>,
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
        let abs = std::path::absolute(target)?;
        let meta = fs::metadata(&abs)?;
        let is_dir = meta.is_dir();
        if !is_dir && !meta.is_file() {
            return Err(io::Error::other(
                "target path is neither a file nor a directory",
            ));
        }

        let config_dir = env.dirs.as_ref().map(|d| d.config.clone());
        let data_dir = env.dirs.as_ref().map(|d| d.data.clone());
        let cache_dir = env.dirs.as_ref().map(|d| d.cache.clone());
        let config_store = env.dirs.as_ref().map(|d| Store {
            directories: d.clone(),
        });

        let mut startup_warning: Option<String> = None;
        let tui_config = if let Some(dir) = config_dir.as_deref() {
            match hortus_config::read_tui_config_from_config(dir) {
                Ok(cfg) => cfg,
                Err(_) => {
                    startup_warning = Some(tr(opts.lang, Key::StatusConfigIgnored).to_owned());
                    TuiConfig::default()
                }
            }
        } else {
            TuiConfig::default()
        };

        let resolved_theme = resolve_theme(opts.theme.as_deref(), config_dir.as_deref());
        if startup_warning.is_none() && resolved_theme.warning.is_some() {
            startup_warning = Some(tr(opts.lang, Key::StatusThemeWarning).to_owned());
        }
        let palette = resolved_theme.palette;

        let proto = resolve_effective_proto(opts.proto_arg, &tui_config);
        let osc66_enabled = tui_config.effective_osc66();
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
            let mut tabs = Vec::new();
            if let Some(first) = files.first() {
                let session =
                    DocSession::open_folder_file(&root, files.clone(), first, default_mode)?;
                tabs.push(BufferTab {
                    id: 1,
                    kind: TabKind::VaultNote {
                        rel_path: first.clone(),
                    },
                    display_name: first.clone(),
                    session,
                });
            } else {
                let empty = DocSession::open_folder(&root, Some(default_mode))?;
                tabs.push(BufferTab {
                    id: 1,
                    kind: TabKind::VaultNote {
                        rel_path: String::new(),
                    },
                    display_name: String::new(),
                    session: empty,
                });
            }
            let (hs, sid, note) = init_history_session(
                &root,
                data_dir.as_deref(),
                config_store.as_ref(),
                env.create_history_snapshot,
            );
            (
                WorkspaceScope::Folder { root, files },
                tabs,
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
                crate::session::SessionScope::Standalone { display_path, .. } => {
                    display_path.clone()
                }
                _ => canonical_path.clone(),
            };
            let display_name = session.display_name.clone();
            let tab = BufferTab {
                id: 1,
                kind: TabKind::StandaloneFile {
                    path: canonical_path.clone(),
                },
                display_name,
                session,
            };
            (
                WorkspaceScope::Standalone {
                    canonical_path,
                    display_path,
                },
                vec![tab],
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
            search_query: String::new(),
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
            config_store,
            config_dir,
            data_dir,
            cache_dir,
            secret_store: env.secret_store,
            models_store: env.models_store,
            api_tester: env.api_tester,
            models_fetcher: env.models_fetcher,
            api_runtime: env.api_runtime,
            cli_runtime_factory: env.cli_runtime_factory,
            tui_config,
            cli_mode_override: opts.mode,
            cli_proto_override: opts.proto_arg,
            cli_theme_override: opts.theme,
            proto,
            lang: opts.lang,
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

    pub fn left_rail_visible(&self, term_width: u16) -> bool {
        if !self.is_folder() {
            return false;
        }
        if term_width < NARROW_WIDTH_BREAKPOINT {
            return self.narrow_overlay_pane == Some(FocusPane::Left);
        }
        self.left_rail_manual.unwrap_or(true)
    }

    pub fn right_rail_visible(&self, term_width: u16) -> bool {
        if !self.is_folder() {
            return false;
        }
        if term_width < NARROW_WIDTH_BREAKPOINT {
            return self.narrow_overlay_pane == Some(FocusPane::Right);
        }
        self.right_rail_manual.unwrap_or(true)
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

    pub fn open_note_tab(&mut self, rel_path: &str, target_line: Option<usize>) -> io::Result<()> {
        let Some(root) = self.folder_root().map(Path::to_path_buf) else {
            return Ok(());
        };
        let files = self.folder_files().to_vec();
        if let Some(pos) = self.tabs.iter().position(|t| {
            matches!(&t.kind, TabKind::VaultNote { rel_path: existing } if existing == rel_path)
        }) {
            self.active_tab = pos;
        } else {
            let mode = self.default_note_mode();
            let session = DocSession::open_folder_file(&root, files, rel_path, mode)?;
            let id = self.next_tab_id;
            self.next_tab_id += 1;
            self.tabs.push(BufferTab {
                id,
                kind: TabKind::VaultNote {
                    rel_path: rel_path.to_owned(),
                },
                display_name: rel_path.to_owned(),
                session,
            });
            self.active_tab = self.tabs.len() - 1;
        }
        if let Some(line) = target_line {
            let session = self.active_session_mut();
            let count = session.line_count();
            session.cursor = SourcePos {
                line: line.min(count.saturating_sub(1)),
                byte_col: 0,
            };
            session.preferred_col = None;
            session.pending_scroll_to_cursor = true;
        }
        self.pending_close_tab = None;
        self.focus = FocusPane::Center;
        if self.narrow_overlay_pane.is_some() {
            self.narrow_overlay_pane = None;
        }
        Ok(())
    }

    pub fn switch_tab(&mut self, idx: usize) {
        if idx < self.tabs.len() {
            self.active_tab = idx;
            self.pending_close_tab = None;
            self.focus = FocusPane::Center;
        }
    }

    /// Closes the active tab. Dirty tabs require a second press of `Ctrl+W` to confirm.
    pub fn close_active_tab(&mut self) -> bool {
        if self.tabs.len() <= 1 {
            return false;
        }
        let idx = self.active_tab;
        if self.tabs[idx].session.dirty && self.pending_close_tab != Some(idx) {
            self.pending_close_tab = Some(idx);
            self.toast = Some(tr(self.lang, Key::StatusCloseDirtyPrompt).to_owned());
            return false;
        }
        self.tabs.remove(idx);
        self.pending_close_tab = None;
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        self.toast = None;
        true
    }

    /// Upgrades standalone mode to a folder workspace rooted at the file's parent directory,
    /// preserving the active document's buffer, edits, mode, cursor, and scroll position.
    pub fn upgrade_standalone_to_folder(&mut self) -> io::Result<bool> {
        let canonical = match &self.scope {
            WorkspaceScope::Standalone { canonical_path, .. } => canonical_path.clone(),
            WorkspaceScope::Folder { .. } => return Ok(false),
        };
        let Some(parent) = canonical.parent() else {
            return Ok(false);
        };
        let (root, files, search_index, knowledge_index) = scan_folder_and_index(parent)?;
        let rel = canonical
            .strip_prefix(&root)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .or_else(|| {
                canonical
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_default();

        // Keep existing edits in sync in search/knowledge indexes while preserving dirty buffer.
        let current_text = self.active_session().text();
        let tab = self.active_tab_mut();
        tab.session
            .upgrade_to_folder(root.clone(), files.clone(), rel.clone());
        tab.kind = TabKind::VaultNote {
            rel_path: rel.clone(),
        };
        tab.display_name = rel.clone();

        let (hs, sid, note) = init_history_session(
            &root,
            self.data_dir.as_deref(),
            self.config_store.as_ref(),
            true,
        );
        self.scope = WorkspaceScope::Folder { root, files };
        self.search_index = search_index;
        self.knowledge_index = knowledge_index;
        upsert_indexes(
            &mut self.search_index,
            &mut self.knowledge_index,
            &rel,
            &current_text,
        );
        self.history_store = hs;
        self.history_session_id = sid;
        self.history_note = note;
        self.left_tab = LeftTab::Files;
        self.right_tab = RightTab::Changes;
        self.focus = FocusPane::Center;
        self.refresh_changes();
        self.rebuild_quick_open_entries();
        self.toast = Some(tr(self.lang, Key::StatusUpgradedFolder).to_owned());
        Ok(true)
    }

    pub fn save_active_tab(&mut self) -> Result<(), SaveError> {
        let kind = self.active_tab_ref().kind.clone();
        self.active_session_mut().save()?;
        let updated_text = self.active_session().text();
        match kind {
            TabKind::VaultNote { rel_path } if !rel_path.is_empty() => {
                upsert_indexes(
                    &mut self.search_index,
                    &mut self.knowledge_index,
                    &rel_path,
                    &updated_text,
                );
                if self.is_folder() {
                    self.refresh_changes();
                }
                self.rebuild_quick_open_entries();
                self.toast = Some(tr(self.lang, Key::StatusSaved).to_owned());
            }
            TabKind::ConfigToml { .. } => {
                self.reload_config_and_theme(true);
                self.toast = Some(tr(self.lang, Key::StatusReloadedConfig).to_owned());
            }
            TabKind::CustomThemeToml { .. } => {
                let patch = TuiConfigPatch {
                    theme: Some("custom".into()),
                    ..Default::default()
                };
                if let Some(store) = self.config_store.as_ref() {
                    match store.save_tui_config(&patch) {
                        Ok(saved) => {
                            self.tui_config = saved;
                            let warning = self.reload_config_and_theme(true);
                            self.toast = Some(warning.unwrap_or_else(|| {
                                tr(self.lang, Key::StatusReloadedTheme).to_owned()
                            }));
                        }
                        Err(_) => {
                            self.toast =
                                Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned());
                        }
                    }
                } else {
                    self.tui_config.theme = Some("custom".into());
                    let resolved = resolve_theme(Some("custom"), self.config_dir.as_deref());
                    if resolved.palette != self.palette {
                        self.palette = resolved.palette;
                        self.pending_raster_clear = true;
                    }
                    self.toast = Some(
                        if resolved.warning.is_some() {
                            tr(self.lang, Key::StatusThemeWarning)
                        } else {
                            tr(self.lang, Key::StatusReloadedTheme)
                        }
                        .to_owned(),
                    );
                }
            }
            _ => {
                self.toast = Some(tr(self.lang, Key::StatusSaved).to_owned());
            }
        }
        Ok(())
    }

    pub fn open_config_toml_tab(&mut self) -> io::Result<()> {
        let Some(store) = self.config_store.as_ref() else {
            return Err(io::Error::other("config directory unavailable"));
        };
        let path = store.ensure_config_file()?;
        self.open_external_tab(
            TabKind::ConfigToml { path: path.clone() },
            "config.toml",
            &path,
        )
    }

    pub fn open_custom_theme_tab(&mut self) -> io::Result<()> {
        let Some(dir) = self.config_dir.as_deref() else {
            return Err(io::Error::other("config directory unavailable"));
        };
        let themes_dir = dir.join("themes");
        fs::create_dir_all(&themes_dir)?;
        let path = themes_dir.join("custom.toml");
        if !path.exists() {
            let content = custom_theme_toml_for_palette(&self.palette);
            hortus_config::atomic_write(&path, content.as_bytes())?;
        }
        self.open_external_tab(
            TabKind::CustomThemeToml { path: path.clone() },
            "themes/custom.toml",
            &path,
        )
    }

    fn open_external_tab(
        &mut self,
        kind: TabKind,
        display_name: &str,
        path: &Path,
    ) -> io::Result<()> {
        if let Some(pos) = self.tabs.iter().position(|t| t.kind == kind) {
            self.active_tab = pos;
            self.focus = FocusPane::Center;
            return Ok(());
        }
        let session = DocSession::open_external_file(path, display_name, Mode::Source)?;
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(BufferTab {
            id,
            kind,
            display_name: display_name.to_owned(),
            session,
        });
        self.active_tab = self.tabs.len() - 1;
        self.focus = FocusPane::Center;
        if self.narrow_overlay_pane.is_some() {
            self.narrow_overlay_pane = None;
        }
        Ok(())
    }

    pub fn reload_config_and_theme(&mut self, prefer_config_over_cli: bool) -> Option<String> {
        let dir = self.config_dir.as_deref()?;
        if let Ok(cfg) = hortus_config::read_tui_config_from_config(dir) {
            self.tui_config = cfg;
        }
        let explicit_theme = if prefer_config_over_cli {
            None
        } else {
            self.cli_theme_override.as_deref()
        };
        let resolved = resolve_theme(explicit_theme, Some(dir));
        let warning = resolved
            .warning
            .map(|_| tr(self.lang, Key::StatusThemeWarning).to_owned());
        if resolved.palette != self.palette {
            self.palette = resolved.palette;
            self.pending_raster_clear = true;
        }
        let next_osc = self.tui_config.effective_osc66();
        if next_osc != self.osc66_enabled {
            self.osc66_enabled = next_osc;
            self.pending_raster_clear = true;
        }
        let proto_override = if prefer_config_over_cli {
            None
        } else {
            self.cli_proto_override
        };
        let next_proto = resolve_effective_proto(proto_override, &self.tui_config);
        if next_proto != self.proto {
            self.proto = next_proto;
            self.pending_raster_clear = true;
        }
        self.reload_settings_profiles();
        warning
    }

    pub fn update_search_hits(&mut self) {
        let q = self.search_query.trim();
        if q.is_empty() {
            self.search_hits.clear();
            self.left_selected = 0;
            return;
        }
        let results = self.search_index.search(q, 2);
        let mut hits = Vec::new();
        for res in results {
            let full_text = self.search_index.text(&res.path).unwrap_or("");
            let (line, snippet) = if let Some(first) = res.matches.first() {
                let pos = utf16_to_source_pos(full_text, first.start as usize);
                (pos.line, first.snippet.replace('\n', " "))
            } else {
                (0, res.title)
            };
            hits.push(SearchHitItem {
                path: res.path,
                count: res.count,
                line,
                snippet,
            });
        }
        self.search_hits = hits;
        if self.left_selected >= self.search_hits.len() {
            self.left_selected = 0;
        }
    }

    pub fn tags(&self) -> Vec<TagItem> {
        self.knowledge_index
            .tags()
            .into_iter()
            .map(|t| TagItem {
                tag: t.tag,
                raw: t.raw,
                count: t.count,
            })
            .collect()
    }

    pub fn toggle_tag_filter(&mut self, tag: &str) {
        if self.active_tag_filter.as_deref() == Some(tag) {
            self.active_tag_filter = None;
        } else {
            self.active_tag_filter = Some(tag.to_owned());
        }
        self.left_tab = LeftTab::Files;
        self.left_selected = 0;
    }

    pub fn outline_items(&self) -> Vec<OutlineItem> {
        let tab = self.active_tab_ref();
        let text = tab.session.text();
        let is_toml = matches!(
            tab.kind,
            TabKind::ConfigToml { .. } | TabKind::CustomThemeToml { .. }
        ) || tab.display_name.to_ascii_lowercase().ends_with(".toml");
        if is_toml {
            extract_toml_outline(&text)
        } else {
            extract_markdown_outline(&text)
        }
    }

    pub fn backlinks(&self) -> Vec<BacklinkItem> {
        let TabKind::VaultNote { rel_path } = &self.active_tab_ref().kind else {
            return Vec::new();
        };
        if rel_path.is_empty() {
            return Vec::new();
        }
        self.knowledge_index
            .backlinks(rel_path)
            .unwrap_or_default()
            .into_iter()
            .map(|b| BacklinkItem {
                source: b.source,
                line: b.line.saturating_sub(1),
                snippet: b.context.replace('\n', " "),
            })
            .collect()
    }

    /// Follows a `[[wikilink]]` covering the active cursor position (or an explicit click byte offset).
    pub fn follow_wikilink_at(&mut self, byte_offset: usize) -> bool {
        if !self.is_folder() {
            return false;
        }
        let TabKind::VaultNote { rel_path } = &self.active_tab_ref().kind else {
            return false;
        };
        let source_rel = rel_path.clone();
        let text = self.active_session().text();
        let parsed = hortus_links::parse_note_kind(&text, self.active_session().is_mmd);
        let Some(link) = parsed
            .links
            .iter()
            .find(|l| byte_offset >= l.start && byte_offset < l.end)
        else {
            return false;
        };
        match self.knowledge_index.resolve(&source_rel, &link.raw_target) {
            LinkResolution::Note(target_rel) => {
                let target_line = link.heading.as_deref().and_then(|heading| {
                    let target_text = self.knowledge_index.text(&target_rel)?;
                    find_heading_line(target_text, heading)
                });
                if self.open_note_tab(&target_rel, target_line).is_ok() {
                    return true;
                }
                false
            }
            LinkResolution::Ambiguous(_) => {
                self.toast = Some(tr(self.lang, Key::StatusLinkAmbiguous).to_owned());
                true
            }
            LinkResolution::Broken => {
                self.toast = Some(tr(self.lang, Key::StatusLinkBroken).to_owned());
                true
            }
            LinkResolution::Attachment => false,
        }
    }

    pub fn refresh_changes(&mut self) {
        self.changes.clear();
        let (Some(store), Some(session_id)) = (
            self.history_store.as_ref(),
            self.history_session_id.as_deref(),
        ) else {
            return;
        };
        let Ok(summary) = store.review(session_id, None) else {
            return;
        };
        let mut items = Vec::with_capacity(summary.entries.len());
        for entry in summary.entries {
            let mut add_count = 0usize;
            let mut del_count = 0usize;
            let mut preview_lines = Vec::new();
            let path = entry.new_path.as_deref().unwrap_or(&entry.id);
            let old_path = match entry.change {
                ChangeKind::Renamed => entry.old_path.as_deref(),
                _ => None,
            };
            if let Ok(detail) = store.review_entry(session_id, path, old_path, None) {
                for hunk in &detail.hunks {
                    for line in &hunk.lines {
                        match line.kind.as_str() {
                            "added" => {
                                add_count += 1;
                                if preview_lines.len() < MAX_DIFF_PREVIEW_LINES {
                                    preview_lines.push(DiffPreviewLine {
                                        kind: DiffPreviewKind::Added,
                                        text: format!("+ {}", line.text),
                                    });
                                }
                            }
                            "removed" => {
                                del_count += 1;
                                if preview_lines.len() < MAX_DIFF_PREVIEW_LINES {
                                    preview_lines.push(DiffPreviewLine {
                                        kind: DiffPreviewKind::Removed,
                                        text: format!("- {}", line.text),
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            items.push(ChangeItem {
                entry,
                add_count,
                del_count,
                preview_lines,
            });
        }
        self.changes = items;
        if self.right_selected >= self.changes.len() {
            self.right_selected = 0;
        }
    }

    pub fn restore_change(&mut self, index: usize) -> bool {
        let Some(item) = self.changes.get(index).cloned() else {
            return false;
        };
        let (Some(store), Some(session_id), Some(root)) = (
            self.history_store.as_ref(),
            self.history_session_id.as_deref(),
            self.folder_root().map(Path::to_path_buf),
        ) else {
            self.toast = Some(tr(self.lang, Key::StatusSnapshotUnavailable).to_owned());
            return false;
        };
        let expectation = RollbackExpectation {
            path: item.entry.id.clone(),
            old_path: item.entry.old_path.clone(),
            new_path: item.entry.new_path.clone(),
            change: item.entry.change,
            expected_before: item.entry.before_digest.clone(),
            expected_after: item.entry.after_digest.clone(),
        };
        let temp_holder = make_rollback_temp(&root, self.cache_dir.as_deref());
        let temp_path = temp_holder
            .as_ref()
            .map(|t| t.path().to_path_buf())
            .unwrap_or_else(std::env::temp_dir);
        match store.rollback_entry(session_id, &expectation, &temp_path, None) {
            Ok(()) => {
                let rel_after = item.entry.new_path.as_deref().unwrap_or(&item.entry.id);
                let rel_before = item.entry.old_path.as_deref();
                let reloaded =
                    self.sync_after_restore(&root, rel_after, rel_before, item.entry.change);
                self.refresh_changes();
                self.rebuild_quick_open_entries();
                self.toast = Some(if reloaded {
                    format!(
                        "{} {}",
                        tr(self.lang, Key::StatusRestoredFile),
                        item.entry.id
                    )
                } else {
                    tr(self.lang, Key::StatusReloadFailed).to_owned()
                });
                true
            }
            Err(_) => {
                self.toast = Some(tr(self.lang, Key::StatusRestoreFailed).to_owned());
                false
            }
        }
    }

    /// Reconciles folder listings, indexes, and open tabs after a disk rollback.
    /// Returns `false` when restored content could not be reloaded into an open tab.
    fn sync_after_restore(
        &mut self,
        root: &Path,
        rel_after: &str,
        rel_before: Option<&str>,
        change: ChangeKind,
    ) -> bool {
        let Ok((scanned_root, files, search_index, knowledge_index)) = scan_folder_and_index(root)
        else {
            return false;
        };
        if let WorkspaceScope::Folder {
            root: scope_root,
            files: scope_files,
        } = &mut self.scope
        {
            *scope_root = scanned_root.clone();
            *scope_files = files.clone();
        }
        self.search_index = search_index;
        self.knowledge_index = knowledge_index;

        if change == ChangeKind::Added {
            let mut removed = false;
            for idx in (0..self.tabs.len()).rev() {
                let matches = matches!(
                    &self.tabs[idx].kind,
                    TabKind::VaultNote { rel_path } if rel_path == rel_after
                );
                if matches {
                    self.tabs.remove(idx);
                    if idx < self.active_tab {
                        self.active_tab -= 1;
                    }
                    removed = true;
                }
            }
            if removed && self.tabs.is_empty() {
                let mode = self.default_note_mode();
                let tab = if let Some(first) = files.first().cloned() {
                    match DocSession::open_folder_file(&scanned_root, files.clone(), &first, mode) {
                        Ok(session) => BufferTab {
                            id: self.next_tab_id,
                            kind: TabKind::VaultNote {
                                rel_path: first.clone(),
                            },
                            display_name: first,
                            session,
                        },
                        Err(_) => return false,
                    }
                } else {
                    match DocSession::open_folder(&scanned_root, Some(mode)) {
                        Ok(session) => BufferTab {
                            id: self.next_tab_id,
                            kind: TabKind::VaultNote {
                                rel_path: String::new(),
                            },
                            display_name: String::new(),
                            session,
                        },
                        Err(_) => return false,
                    }
                };
                self.next_tab_id += 1;
                self.tabs.push(tab);
                self.active_tab = 0;
                self.pending_close_tab = None;
            } else if self.active_tab >= self.tabs.len() && !self.tabs.is_empty() {
                self.active_tab = self.tabs.len() - 1;
            }
        }

        if change == ChangeKind::Renamed
            && let Some(old_path) = rel_before
            && old_path != rel_after
        {
            if let Some(old_idx) = self.tabs.iter().position(
                |tab| matches!(&tab.kind, TabKind::VaultNote { rel_path } if rel_path == old_path),
            ) {
                let active_was_after = self.tabs.get(self.active_tab).is_some_and(|tab| {
                    matches!(&tab.kind, TabKind::VaultNote { rel_path } if rel_path == rel_after)
                });
                let mut surviving_old_idx = old_idx;
                for idx in (0..self.tabs.len()).rev() {
                    let is_after = matches!(
                        &self.tabs[idx].kind,
                        TabKind::VaultNote { rel_path } if rel_path == rel_after
                    );
                    if is_after {
                        self.tabs.remove(idx);
                        if idx < surviving_old_idx {
                            surviving_old_idx -= 1;
                        }
                        if idx < self.active_tab {
                            self.active_tab -= 1;
                        }
                    }
                }
                if active_was_after {
                    self.active_tab = surviving_old_idx;
                } else if self.active_tab >= self.tabs.len() && !self.tabs.is_empty() {
                    self.active_tab = self.tabs.len() - 1;
                }
                self.pending_close_tab = None;
            } else {
                for tab in self.tabs.iter_mut() {
                    let matches = matches!(
                        &tab.kind,
                        TabKind::VaultNote { rel_path } if rel_path == rel_after
                    );
                    if matches {
                        tab.kind = TabKind::VaultNote {
                            rel_path: old_path.to_owned(),
                        };
                        tab.display_name = old_path.to_owned();
                        tab.session.retarget_folder_file(
                            scanned_root.clone(),
                            files.clone(),
                            old_path,
                        );
                    }
                }
            }
        }

        let mut reload_failed = false;
        for tab in self.tabs.iter_mut() {
            let TabKind::VaultNote { rel_path } = &tab.kind else {
                continue;
            };
            let rel_path = rel_path.clone();
            let should_reload = match change {
                ChangeKind::Added => false,
                ChangeKind::Renamed => rel_path == rel_before.unwrap_or(rel_after),
                _ => rel_path == rel_after || rel_before == Some(rel_path.as_str()),
            };
            if rel_path.is_empty() {
                continue;
            }
            tab.session
                .retarget_folder_file(scanned_root.clone(), files.clone(), &rel_path);
            if should_reload && tab.session.reload_from_disk().is_err() {
                reload_failed = true;
            }
        }
        !reload_failed
    }

    pub fn open_quick_open(&mut self, initial_query: &str) {
        self.quick_open.open = true;
        self.quick_open.query = initial_query.to_owned();
        self.quick_open.selected = 0;
        self.rebuild_quick_open_entries();
    }

    pub fn rebuild_quick_open_entries(&mut self) {
        let q = self.quick_open.query.trim();
        let lower = q.to_ascii_lowercase();
        let cmd_prefix = q.starts_with('>') || q.starts_with(':');
        let clean_cmd = q.trim_start_matches(['>', ':']).trim().to_ascii_lowercase();
        let mut entries = Vec::new();

        let cmds = [
            (
                QuickOpenCmd::OpenSettings,
                Key::QuickOpenCmdSettings,
                Key::QuickOpenCmdSettingsHint,
                "settings config",
            ),
            (
                QuickOpenCmd::EditConfigToml,
                Key::QuickOpenCmdConfig,
                Key::QuickOpenCmdConfigHint,
                "config.toml edit config",
            ),
        ];
        for (cmd, label, hint, aliases) in cmds {
            let label_en = tr(Lang::En, label).to_ascii_lowercase();
            let label_zh = tr(Lang::Zh, label);
            let show = q.is_empty()
                || (cmd_prefix && clean_cmd.is_empty())
                || label_en.contains(&clean_cmd)
                || label_zh.contains(clean_cmd.as_str())
                || aliases.contains(&clean_cmd)
                || label_en.contains(&lower)
                || label_zh.contains(q);
            if show {
                entries.push(QuickOpenEntry::Command { cmd, label, hint });
            }
        }

        if self.is_folder() && !cmd_prefix {
            let hits = self.search_index.quick_open(q, 24);
            if !hits.is_empty() {
                for hit in hits {
                    entries.push(QuickOpenEntry::Note {
                        path: hit.path,
                        title: hit.title,
                    });
                }
            } else if q.is_empty() {
                for file in self.folder_files().iter().take(24) {
                    entries.push(QuickOpenEntry::Note {
                        path: file.clone(),
                        title: file.clone(),
                    });
                }
            }
        }
        self.quick_open.entries = entries;
        if self.quick_open.selected >= self.quick_open.entries.len() {
            self.quick_open.selected = 0;
        }
    }

    pub fn execute_quick_open_selected(&mut self) -> bool {
        let Some(entry) = self
            .quick_open
            .entries
            .get(self.quick_open.selected)
            .cloned()
        else {
            self.quick_open.open = false;
            return false;
        };
        self.quick_open.open = false;
        self.quick_open.query.clear();
        match entry {
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::OpenSettings,
                ..
            } => {
                self.open_settings(SettingsTab::Appearance);
                true
            }
            QuickOpenEntry::Command {
                cmd: QuickOpenCmd::EditConfigToml,
                ..
            } => {
                if self.open_config_toml_tab().is_err() {
                    self.toast = Some(tr(self.lang, Key::StatusOpenConfigFailed).to_owned());
                }
                true
            }
            QuickOpenEntry::Note { path, .. } => self.open_note_tab(&path, None).is_ok(),
        }
    }

    pub fn open_diagram_viewer(&mut self, diagram_idx: usize, source: String) {
        self.diagram_viewer = DiagramViewerState {
            open: true,
            diagram_idx,
            source,
            zoom: 1.0,
            pan_x: 0,
            pan_y: 0,
        };
    }

    pub fn open_settings(&mut self, tab: SettingsTab) {
        self.settings.open = true;
        self.settings.tab = tab;
        self.settings.selected_row = 0;
        self.settings.editing_field = None;
        self.settings.feedback = None;
        self.reload_settings_profiles();
    }

    pub fn switch_settings_tab(&mut self, tab: SettingsTab) {
        self.settings.tab = tab;
        self.settings.selected_row = 0;
        self.settings.editing_field = None;
        self.settings.feedback = None;
        if self.settings.open && tab == SettingsTab::Agent {
            self.load_active_profile_drafts();
        }
    }

    pub fn reload_settings_profiles(&mut self) {
        let saved_api = self
            .config_store
            .as_ref()
            .and_then(|s| s.api_agent_profiles().ok())
            .unwrap_or_default();
        let editable = self
            .config_store
            .as_ref()
            .and_then(|s| s.editable_config().ok());
        let saved_default = editable
            .as_ref()
            .and_then(|c| c.agent_default_profile.clone());
        let saved_cli = editable.map(|c| c.agent_profiles).unwrap_or_default();

        let mut profiles = Vec::new();
        let anthropic_saved = saved_api.iter().find(|p| p.id == "anthropic");
        profiles.push(SettingsAgentProfile {
            id: "anthropic".into(),
            name: tr(self.lang, Key::SettingsProfileAnthropic).into(),
            kind: SettingsProfileKind::Api {
                format: ApiFormat::Anthropic,
                base_url: anthropic_saved
                    .map(|p| p.base_url.clone())
                    .unwrap_or_else(|| "https://api.anthropic.com/v1".into()),
                model: anthropic_saved
                    .map(|p| p.model.clone())
                    .unwrap_or_else(|| "claude-sonnet-4-6".into()),
            },
        });
        let openai_saved = saved_api.iter().find(|p| p.id == "openai");
        profiles.push(SettingsAgentProfile {
            id: "openai".into(),
            name: tr(self.lang, Key::SettingsProfileOpenAi).into(),
            kind: SettingsProfileKind::Api {
                format: ApiFormat::OpenAi,
                base_url: openai_saved
                    .map(|p| p.base_url.clone())
                    .unwrap_or_else(|| "https://api.openai.com/v1".into()),
                model: openai_saved
                    .map(|p| p.model.clone())
                    .unwrap_or_else(|| "gpt-5.2".into()),
            },
        });
        for extra in &saved_api {
            if extra.id == "anthropic" || extra.id == "openai" {
                continue;
            }
            let fmt = if extra.format == "anthropic" {
                ApiFormat::Anthropic
            } else {
                ApiFormat::OpenAi
            };
            profiles.push(SettingsAgentProfile {
                id: extra.id.clone(),
                name: extra.name.clone(),
                kind: SettingsProfileKind::Api {
                    format: fmt,
                    base_url: extra.base_url.clone(),
                    model: extra.model.clone(),
                },
            });
        }
        for cli in &saved_cli {
            profiles.push(SettingsAgentProfile {
                id: cli.id.clone(),
                name: cli.name.clone(),
                kind: SettingsProfileKind::Cli {
                    command: cli.command.clone(),
                },
            });
        }
        self.settings.profiles = profiles;
        if self.settings.active_profile_idx >= self.settings.profiles.len() {
            self.settings.active_profile_idx = 0;
        }
        // Only read secrets lazily when the Settings -> Agent tab is actively open.
        if self.settings.open && self.settings.tab == SettingsTab::Agent {
            self.load_active_profile_drafts();
        }
        self.refresh_agent_catalog_from(saved_api, saved_cli, saved_default);
    }

    pub fn load_active_profile_drafts(&mut self) {
        let Some(profile) = self.settings.profiles.get(self.settings.active_profile_idx) else {
            self.settings.base_url_draft.clear();
            self.settings.api_key_draft.clear();
            return;
        };
        match &profile.kind {
            SettingsProfileKind::Api { base_url, .. } => {
                self.settings.base_url_draft = base_url.clone();
                self.settings.api_key_draft = self
                    .secret_store
                    .read_key(&profile.id)
                    .ok()
                    .flatten()
                    .unwrap_or_default();
            }
            SettingsProfileKind::Cli { .. } => {
                self.settings.base_url_draft.clear();
                self.settings.api_key_draft.clear();
            }
        }
    }

    pub fn select_settings_profile(&mut self, idx: usize) {
        if idx < self.settings.profiles.len() {
            self.settings.active_profile_idx = idx;
            self.settings.editing_field = None;
            self.settings.feedback = None;
            self.load_active_profile_drafts();
        }
    }

    pub fn apply_theme_slug(&mut self, slug: &str) {
        let resolved = resolve_theme(Some(slug), self.config_dir.as_deref());
        self.palette = resolved.palette;
        self.pending_raster_clear = true;
        self.tui_config.theme = Some(slug.to_owned());
        if let Some(store) = self.config_store.as_ref() {
            let patch = TuiConfigPatch {
                theme: Some(slug.to_owned()),
                ..Default::default()
            };
            self.settings.feedback = match store.save_tui_config(&patch) {
                Ok(saved) => {
                    self.tui_config = saved;
                    Some(tr(self.lang, Key::SettingsSavedConfig).to_owned())
                }
                Err(_) => Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned()),
            };
        }
    }

    pub fn toggle_theme_dark_light(&mut self, dark: bool) {
        let slug = current_family_variant(&self.palette.slug, dark);
        self.apply_theme_slug(slug);
    }

    pub fn apply_default_mode(&mut self, mode: Mode) {
        let key = match mode {
            Mode::Read => "read",
            Mode::Edit => "edit",
            Mode::Source => "source",
        };
        self.active_session_mut().mode = mode;
        self.active_session_mut().diagram_drawer_collapsed = None;
        self.active_session_mut().pending_table_space = None;
        self.tui_config.default_mode = Some(key.to_owned());
        if let Some(store) = self.config_store.as_ref() {
            let patch = TuiConfigPatch {
                default_mode: Some(key.to_owned()),
                ..Default::default()
            };
            self.settings.feedback = match store.save_tui_config(&patch) {
                Ok(saved) => {
                    self.tui_config = saved;
                    Some(tr(self.lang, Key::SettingsSavedConfig).to_owned())
                }
                Err(_) => Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned()),
            };
        }
    }

    pub fn apply_graphics_protocol(&mut self, proto: Proto) {
        let key = match proto {
            Proto::Kitty => "kitty_unicode",
            Proto::Ascii => "ascii",
        };
        self.proto = proto;
        self.pending_raster_clear = true;
        self.tui_config.graphics_protocol = Some(key.to_owned());
        if let Some(store) = self.config_store.as_ref() {
            let patch = TuiConfigPatch {
                graphics_protocol: Some(key.to_owned()),
                ..Default::default()
            };
            self.settings.feedback = match store.save_tui_config(&patch) {
                Ok(saved) => {
                    self.tui_config = saved;
                    Some(tr(self.lang, Key::SettingsSavedConfig).to_owned())
                }
                Err(_) => Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned()),
            };
        }
    }

    pub fn apply_osc66_scale(&mut self, enabled: bool) {
        self.osc66_enabled = enabled;
        self.pending_raster_clear = true;
        self.tui_config.osc66_heading_scale = Some(enabled);
        if let Some(store) = self.config_store.as_ref() {
            let patch = TuiConfigPatch {
                osc66_heading_scale: Some(enabled),
                ..Default::default()
            };
            self.settings.feedback = match store.save_tui_config(&patch) {
                Ok(saved) => {
                    self.tui_config = saved;
                    Some(tr(self.lang, Key::SettingsSavedConfig).to_owned())
                }
                Err(_) => Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned()),
            };
        }
    }

    pub fn save_settings_base_url(&mut self) -> bool {
        let Some(profile) = self
            .settings
            .profiles
            .get(self.settings.active_profile_idx)
            .cloned()
        else {
            return false;
        };
        let SettingsProfileKind::Api { format, model, .. } = profile.kind else {
            return false;
        };
        let url = self.settings.base_url_draft.trim().to_owned();
        let format_str = match format {
            ApiFormat::Anthropic => "anthropic",
            ApiFormat::OpenAi => "openai",
        };
        let canonical_name = canonical_api_profile_name(&profile.id, &profile.name);
        let api_profile = ApiAgentProfile {
            id: profile.id.clone(),
            name: canonical_name,
            format: format_str.into(),
            base_url: url.clone(),
            model: model.clone(),
            proxy: None,
            reasoning_effort: None,
            temperature: None,
            max_tokens: None,
            max_steps: None,
        };
        if let Some(store) = self.config_store.as_ref() {
            match store.update_api_agent_profile_base_url(&api_profile) {
                Ok(()) => {
                    if let Some(slot) = self
                        .settings
                        .profiles
                        .get_mut(self.settings.active_profile_idx)
                    {
                        slot.kind = SettingsProfileKind::Api {
                            format,
                            base_url: url,
                            model,
                        };
                    }
                    self.settings.feedback =
                        Some(tr(self.lang, Key::SettingsSavedConfig).to_owned());
                    true
                }
                Err(err) if err.to_string() == "agent.invalid_config" => {
                    self.settings.feedback =
                        Some(tr(self.lang, Key::SettingsInvalidUrl).to_owned());
                    false
                }
                Err(_) => {
                    self.settings.feedback =
                        Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned());
                    false
                }
            }
        } else {
            self.settings.feedback = Some(tr(self.lang, Key::SettingsConfigSaveFailed).to_owned());
            false
        }
    }

    pub fn save_settings_api_key(&mut self) -> bool {
        let Some(profile) = self.settings.profiles.get(self.settings.active_profile_idx) else {
            return false;
        };
        if !matches!(profile.kind, SettingsProfileKind::Api { .. }) {
            return false;
        }
        let id = profile.id.clone();
        let key = self.settings.api_key_draft.trim().to_owned();
        if key.is_empty() {
            return match self.secret_store.delete_key(&id) {
                Ok(()) => {
                    self.settings.feedback =
                        Some(tr(self.lang, Key::SettingsKeyCleared).to_owned());
                    true
                }
                Err(_) => {
                    self.settings.feedback =
                        Some(tr(self.lang, Key::SettingsKeySaveFailed).to_owned());
                    false
                }
            };
        }
        match self.secret_store.save_key(&id, &key) {
            Ok(()) => {
                self.settings.api_key_draft = key;
                self.settings.feedback = Some(tr(self.lang, Key::SettingsSavedKey).to_owned());
                true
            }
            Err(_) => {
                self.settings.feedback = Some(tr(self.lang, Key::SettingsKeySaveFailed).to_owned());
                false
            }
        }
    }

    pub fn test_settings_connection(&mut self) {
        let Some(profile) = self
            .settings
            .profiles
            .get(self.settings.active_profile_idx)
            .cloned()
        else {
            return;
        };
        let SettingsProfileKind::Api {
            format,
            base_url,
            model,
        } = profile.kind
        else {
            return;
        };
        let effective_url = self.settings.base_url_draft.trim().to_owned();
        let url_to_test = if effective_url.is_empty() {
            base_url
        } else {
            effective_url
        };
        let key = self.settings.api_key_draft.trim().to_owned();
        if !key.is_empty() {
            let _ = self.secret_store.save_key(&profile.id, &key);
        }
        let conn = ApiConnectionConfig {
            format,
            base_url: url_to_test,
            api_key: key,
            proxy: ProxyPolicy::Follow,
            timeouts: ApiTimeouts::default(),
        };
        let cancel = ApiCancellation::new();
        self.settings.feedback = match self.api_tester.test_connection(conn, model, cancel) {
            Ok(count) => Some(format_models_ok(self.lang, count)),
            Err(err) => Some(format_test_error(self.lang, err).to_owned()),
        };
    }

    pub fn copy_mcp_config(&mut self) {
        self.settings.last_copied_mcp = Some(MCP_SNIPPET.to_owned());
        self.pending_clipboard_osc52 = Some(MCP_SNIPPET.to_owned());
        self.settings.feedback = Some(tr(self.lang, Key::SettingsMcpCopied).to_owned());
    }

    pub fn active_profile_summary(&self) -> Option<String> {
        let p = self
            .settings
            .profiles
            .get(self.settings.active_profile_idx)?;
        match &p.kind {
            SettingsProfileKind::Api { model, .. } => Some(format!("{} · {model}", p.name)),
            SettingsProfileKind::Cli { command } => Some(format!("{} · {command}", p.name)),
        }
    }

    pub fn default_note_mode(&self) -> Mode {
        effective_mode(self.cli_mode_override, &self.tui_config, self.is_folder())
    }

    // ========================================================================
    // Dual-pool Agent Panel Controller
    // ========================================================================

    fn refresh_agent_catalog_from(
        &mut self,
        saved_api: Vec<ApiAgentProfile>,
        saved_cli: Vec<hortus_config::AgentProfile>,
        saved_default: Option<String>,
    ) {
        let had_selection = self
            .agent
            .profiles
            .iter()
            .any(|p| p.id() == self.agent.selected_profile_id);
        let profiles = merge_configured_profiles(saved_api, saved_cli);
        let cached = self
            .models_store
            .read_all()
            .unwrap_or_else(|_| BTreeMap::new());
        let options = build_model_options(&profiles, &cached, &self.agent.cli_controls);

        let keep_existing = had_selection
            && profiles
                .iter()
                .any(|p| p.id() == self.agent.selected_profile_id);
        if !keep_existing {
            let chosen = saved_default
                .as_deref()
                .and_then(|id| profiles.iter().find(|p| p.id() == id))
                .or_else(|| profiles.first());
            if let Some(profile) = chosen {
                self.agent.selected_profile_id = profile.id().to_owned();
                match profile {
                    ConfiguredProfile::Api(api) => {
                        self.agent.selected_model_id = api.model.clone();
                        self.agent.effort =
                            EffortLevel::from_option(api.reasoning_effort.as_deref());
                    }
                    ConfiguredProfile::Cli(_) => {
                        self.agent.selected_model_id.clear();
                    }
                }
            }
        } else if let Some(ConfiguredProfile::Api(api)) = profiles
            .iter()
            .find(|p| p.id() == self.agent.selected_profile_id)
        {
            let valid_model = options
                .iter()
                .any(|o| o.profile_id == api.id && o.model_id == self.agent.selected_model_id);
            if !valid_model {
                self.agent.selected_model_id = api.model.clone();
            }
        }
        self.agent.profiles = profiles;
        self.agent.model_options = options;
    }

    pub fn reload_agent_catalog(&mut self) {
        let saved_api = self
            .config_store
            .as_ref()
            .and_then(|s| s.api_agent_profiles().ok())
            .unwrap_or_default();
        let editable = self
            .config_store
            .as_ref()
            .and_then(|s| s.editable_config().ok());
        let saved_default = editable
            .as_ref()
            .and_then(|c| c.agent_default_profile.clone());
        let saved_cli = editable.map(|c| c.agent_profiles).unwrap_or_default();
        self.refresh_agent_catalog_from(saved_api, saved_cli, saved_default);
    }

    fn rebuild_agent_model_options(&mut self) {
        let cached = self
            .models_store
            .read_all()
            .unwrap_or_else(|_| BTreeMap::new());
        self.agent.model_options =
            build_model_options(&self.agent.profiles, &cached, &self.agent.cli_controls);
    }

    pub fn ensure_usable_history_snapshot(&mut self) -> Option<String> {
        let root = self.folder_root().map(Path::to_path_buf)?;
        let store = self.history_store.as_ref()?;
        if let Some(sid) = self.history_session_id.clone()
            && let Ok(rec) = store.record(&sid)
            && rec.state.usable()
        {
            return Some(sid);
        }
        if let Some(cfg) = self.config_store.as_ref()
            && cfg.validate_vault(&root).is_err()
        {
            self.history_note = Some(Key::StatusHistorySkippedVault);
            return None;
        }
        let canonical = fs::canonicalize(&root).ok()?;
        match store.begin(&canonical, None) {
            Ok(rec) => {
                self.history_session_id = Some(rec.id.clone());
                self.history_note = None;
                Some(rec.id)
            }
            Err(_) => {
                self.history_note = Some(Key::StatusSnapshotUnavailable);
                None
            }
        }
    }

    fn finish_history_turn_if_running(&mut self) {
        if !self.agent.history_turn_running {
            return;
        }
        self.agent.history_turn_running = false;
        if let (Some(store), Some(sid)) = (
            self.history_store.as_ref(),
            self.history_session_id.as_deref(),
        ) {
            let secret = match &self.agent.backend {
                Some(ActiveBackend::Api { secret_key, .. }) => secret_key.as_str(),
                _ => "",
            };
            let json = self.agent.transcript_json(secret);
            let _ = store.save_transcript_bounded(sid, &json);
            let _ = store.finish(sid, SessionState::Exited, Some(0));
        }
    }

    pub fn send_agent_message(&mut self, raw_text: String) -> bool {
        let text = raw_text.trim().to_owned();
        if text.is_empty() {
            return false;
        }
        if self.agent.active_turn.is_some() {
            self.toast = Some(tr(self.lang, Key::AgentErrTurnBusy).to_owned());
            return false;
        }
        let Some(root) = self.folder_root().map(Path::to_path_buf) else {
            return false;
        };

        // Snapshot gate BEFORE reading secrets or launching any session/request.
        let Some(session_id) = self.ensure_usable_history_snapshot() else {
            let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
            self.agent
                .messages
                .push(AgentMessage::notice(msg.clone(), false));
            self.toast = Some(msg);
            self.agent.scroll_from_bottom = 0;
            return false;
        };

        let Some(profile) = self.agent.active_profile().cloned() else {
            let msg = tr(self.lang, Key::AgentNoProfile).to_owned();
            self.agent
                .messages
                .push(AgentMessage::notice(msg.clone(), true));
            self.toast = Some(msg);
            return false;
        };

        // Close existing backend if switching profiles.
        if self
            .agent
            .backend
            .as_ref()
            .is_some_and(|b| b.profile_id() != profile.id())
            && let Some(old) = self.agent.backend.take()
        {
            old.close();
            self.finish_history_turn_if_running();
        }

        match profile {
            ConfiguredProfile::Api(api) => {
                let model = if !self.agent.selected_model_id.trim().is_empty() {
                    self.agent.selected_model_id.trim().to_owned()
                } else {
                    api.model.clone()
                };
                if self.agent.backend.is_none() {
                    // Lazy secret read only when starting an actual API conversation.
                    let key_opt = self.secret_store.read_key(&api.id).ok().flatten();
                    let is_local = is_local_http_endpoint(&api.base_url);
                    let api_key = match key_opt.filter(|k| !k.trim().is_empty()) {
                        Some(k) => k,
                        None if is_local => String::new(),
                        None => {
                            let notice = tr(self.lang, Key::AgentMissingApiKey).to_owned();
                            self.agent
                                .messages
                                .push(AgentMessage::notice(notice.clone(), true));
                            self.toast = Some(notice);
                            self.agent.scroll_from_bottom = 0;
                            return false;
                        }
                    };
                    let conn = build_api_connection(&api, api_key.clone());
                    let initial_messages = self.agent.build_api_history();
                    let cfg = ApiSessionConfig {
                        connection: conn,
                        vault_root: root,
                        model: model.clone(),
                        reasoning_effort: self.agent.effort.as_api_str().map(str::to_owned),
                        temperature: api.temperature,
                        max_tokens: api.max_tokens,
                        max_steps: api.max_steps,
                        permission_mode: self.agent.permission_mode,
                        initial_messages,
                    };
                    match self.api_runtime.start(cfg) {
                        Ok(handle) => {
                            self.agent.backend = Some(ActiveBackend::Api {
                                profile_id: api.id.clone(),
                                secret_key: api_key,
                                handle,
                            });
                        }
                        Err(err) => {
                            let msg = localized_api_error(self.lang, err).to_owned();
                            self.agent.messages.push(AgentMessage::notice(
                                msg.clone(),
                                err == ApiError::AuthRequired,
                            ));
                            self.toast = Some(msg);
                            return false;
                        }
                    }
                } else if let Some(ActiveBackend::Api { handle, .. }) = self.agent.backend.as_ref()
                {
                    let _ = handle.set_model(model.clone());
                    let _ = handle
                        .set_reasoning_effort(self.agent.effort.as_api_str().map(str::to_owned));
                    let _ = handle.set_permission_mode(self.agent.permission_mode);
                }

                // Transition snapshot to Running before issuing the turn.
                if let Some(store) = self.history_store.as_ref() {
                    if store.resume_session(&session_id).is_err() {
                        let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
                        self.agent
                            .messages
                            .push(AgentMessage::notice(msg.clone(), false));
                        self.toast = Some(msg);
                        return false;
                    }
                    self.agent.history_turn_running = true;
                }

                let send_res = match self.agent.backend.as_ref() {
                    Some(ActiveBackend::Api { handle, .. }) => {
                        handle.send_turn(TurnInput { text: text.clone() })
                    }
                    _ => return false,
                };
                match send_res {
                    Ok(turn_id) => {
                        self.agent.draft.clear();
                        self.agent.picker = None;
                        self.agent.messages.push(AgentMessage::user(text));
                        let short = self.agent.current_model_short();
                        self.agent.messages.push(AgentMessage::assistant(
                            short,
                            self.agent.effort,
                            Some(turn_id.0),
                        ));
                        self.agent.active_turn = Some(turn_id);
                        self.agent.scroll_from_bottom = 0;
                        true
                    }
                    Err(err) => {
                        self.finish_history_turn_if_running();
                        let msg = localized_api_error(self.lang, err).to_owned();
                        self.agent
                            .messages
                            .push(AgentMessage::notice(msg.clone(), false));
                        self.toast = Some(msg);
                        false
                    }
                }
            }
            ConfiguredProfile::Cli(cli) => {
                if self.agent.backend.is_none() {
                    let runtime = (self.cli_runtime_factory)();
                    let mut cfg = build_cli_session_config(&cli, root);
                    cfg.permission_mode = self.agent.permission_mode;
                    match runtime.start(cfg) {
                        Ok(handle) => {
                            let controls = handle.controls();
                            self.agent
                                .cli_controls
                                .insert(cli.id.clone(), controls.clone());
                            self.agent.backend = Some(ActiveBackend::Cli {
                                profile_id: cli.id.clone(),
                                handle,
                                controls,
                            });
                            self.rebuild_agent_model_options();
                        }
                        Err(err) => {
                            let msg = localized_runtime_error(self.lang, &err).to_owned();
                            self.agent
                                .messages
                                .push(AgentMessage::notice(msg.clone(), false));
                            self.toast = Some(msg);
                            return false;
                        }
                    }
                } else if let Some(ActiveBackend::Cli { handle, .. }) = self.agent.backend.as_ref()
                {
                    let _ = handle.set_permission_mode(self.agent.permission_mode);
                }

                if let Some(store) = self.history_store.as_ref() {
                    if store.resume_session(&session_id).is_err() {
                        let msg = tr(self.lang, Key::AgentSnapshotRequired).to_owned();
                        self.agent
                            .messages
                            .push(AgentMessage::notice(msg.clone(), false));
                        self.toast = Some(msg);
                        return false;
                    }
                    self.agent.history_turn_running = true;
                }

                let send_res = match self.agent.backend.as_ref() {
                    Some(ActiveBackend::Cli { handle, .. }) => {
                        handle.submit(TurnInput { text: text.clone() })
                    }
                    _ => return false,
                };
                match send_res {
                    Ok(turn_id) => {
                        self.agent.draft.clear();
                        self.agent.picker = None;
                        self.agent.messages.push(AgentMessage::user(text));
                        let short = self.agent.current_model_short();
                        self.agent.messages.push(AgentMessage::assistant(
                            short,
                            self.agent.effort,
                            Some(turn_id.0),
                        ));
                        self.agent.active_turn = Some(turn_id);
                        self.agent.scroll_from_bottom = 0;
                        true
                    }
                    Err(err) => {
                        self.finish_history_turn_if_running();
                        let msg = localized_runtime_error(self.lang, &err).to_owned();
                        self.agent
                            .messages
                            .push(AgentMessage::notice(msg.clone(), false));
                        self.toast = Some(msg);
                        false
                    }
                }
            }
        }
    }

    /// Non-blockingly drains streaming events from the active Agent backend and any
    /// in-flight model catalog refresh. Returns `true` when UI state changed.
    pub fn poll_agent_events(&mut self) -> bool {
        let mut changed = false;
        let mut need_fs_sync = false;
        let mut turn_finished = false;
        let mut controls_updated = false;
        let mut backend_exited = false;

        let mut api_events = Vec::new();
        let mut cli_events = Vec::new();
        match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => {
                while let Some(ev) = handle.poll_event(Duration::ZERO) {
                    api_events.push(ev);
                }
            }
            Some(ActiveBackend::Cli { handle, .. }) => {
                while let Ok(ev) = handle.events().try_recv() {
                    cli_events.push(ev);
                }
            }
            None => {}
        }

        for ev in api_events {
            if matches!(ev, hortus_agent::api::ApiAgentEvent::Exited) {
                backend_exited = true;
            }
            let (fs_c, done) = apply_api_event(&mut self.agent, ev, self.lang);
            need_fs_sync |= fs_c;
            turn_finished |= done;
            changed = true;
        }
        for ev in cli_events {
            if matches!(ev, hortus_agent::AgentEvent::Exited(_)) {
                backend_exited = true;
            }
            let (fs_c, done, ctrl_c) = apply_cli_event(&mut self.agent, ev, self.lang);
            need_fs_sync |= fs_c;
            turn_finished |= done;
            controls_updated |= ctrl_c;
            changed = true;
        }

        if controls_updated {
            self.rebuild_agent_model_options();
        }
        if backend_exited && let Some(old) = self.agent.backend.take() {
            old.close();
        }
        if need_fs_sync && self.is_folder() {
            self.sync_after_agent_fs_change();
        }
        if turn_finished {
            self.finish_history_turn_if_running();
        }

        // Poll background model refresh channel.
        let outcome = self
            .agent
            .refresh_rx
            .as_ref()
            .and_then(|rx| rx.try_recv().ok());
        if let Some(outcome) = outcome {
            self.agent.refresh_rx = None;
            self.agent.refreshing_models = false;
            changed = true;
            match outcome.result {
                Ok(models) => {
                    if self
                        .models_store
                        .save_models(&outcome.profile_id, models)
                        .is_err()
                    {
                        self.toast =
                            Some(tr(self.lang, Key::AgentStatusModelsCacheFailed).to_owned());
                    } else {
                        self.agent.models_refreshed = true;
                        self.toast = Some(tr(self.lang, Key::AgentPickerRefreshed).to_owned());
                    }
                    self.rebuild_agent_model_options();
                }
                Err(_) => {
                    self.toast = Some(tr(self.lang, Key::AgentErrRefreshFailed).to_owned());
                }
            }
        }
        changed
    }

    pub fn cancel_agent_turn(&mut self) -> bool {
        let Some(turn) = self.agent.active_turn else {
            return false;
        };
        let res = match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => handle.cancel_turn(turn).is_ok(),
            Some(ActiveBackend::Cli { handle, .. }) => handle.cancel(turn).is_ok(),
            None => false,
        };
        if !res {
            self.agent.active_turn = None;
            self.agent.pending_approval = None;
            self.finish_history_turn_if_running();
        }
        true
    }

    pub fn resolve_agent_approval(&mut self, decision: ApprovalDecision) -> bool {
        let Some(approval) = self.agent.pending_approval.clone() else {
            return false;
        };
        let ok = match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => {
                handle.resolve_approval(approval.id, decision).is_ok()
            }
            Some(ActiveBackend::Cli { handle, .. }) => handle.decide(approval.id, decision).is_ok(),
            None => false,
        };
        self.agent.pending_approval = None;
        ok
    }

    pub fn toggle_agent_picker(&mut self, picker: AgentPicker) {
        if self.agent.picker == Some(picker) {
            self.agent.picker = None;
        } else {
            self.agent.picker = Some(picker);
            self.agent.picker_selected = match picker {
                AgentPicker::Model => self
                    .agent
                    .model_options
                    .iter()
                    .position(|o| {
                        o.profile_id == self.agent.selected_profile_id
                            && o.model_id == self.agent.selected_model_id
                    })
                    .unwrap_or(0),
                AgentPicker::Effort => EffortLevel::ALL
                    .iter()
                    .position(|&l| l == self.agent.effort)
                    .unwrap_or(0),
                AgentPicker::Slash => 0,
            };
        }
    }

    pub fn select_agent_model_option(&mut self, idx: usize) -> bool {
        let Some(opt) = self.agent.model_options.get(idx).cloned() else {
            return false;
        };
        let prev_profile = self.agent.selected_profile_id.clone();
        self.agent.selected_profile_id = opt.profile_id.clone();
        self.agent.selected_model_id = opt.model_id.clone();
        self.agent.picker = None;

        if prev_profile != opt.profile_id {
            if let Some(old) = self.agent.backend.take() {
                old.close();
                self.finish_history_turn_if_running();
            }
        } else if !opt.model_id.is_empty() {
            match self.agent.backend.as_ref() {
                Some(ActiveBackend::Api { handle, .. }) => {
                    let _ = handle.set_model(opt.model_id.clone());
                }
                Some(ActiveBackend::Cli { handle, .. }) => {
                    let _ = handle.set_model(opt.model_id.clone());
                }
                None => {}
            }
        }

        if !opt.is_cli {
            self.persist_active_api_model_and_effort();
        }
        self.toast = Some(format_model_switched(self.lang, &opt.display_full));
        true
    }

    pub fn set_agent_effort(&mut self, effort: EffortLevel) -> bool {
        if !self.agent.supports_effort() {
            return false;
        }
        self.agent.effort = effort;
        self.agent.picker = None;

        match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => {
                let _ = handle.set_reasoning_effort(effort.as_api_str().map(str::to_owned));
            }
            Some(ActiveBackend::Cli {
                handle, controls, ..
            }) => {
                if let Some(level_id) = match_cli_thought_level(controls, effort) {
                    let _ = handle.set_thought_level(level_id);
                }
            }
            None => {}
        }

        if self.agent.active_profile().is_some_and(|p| !p.is_cli()) {
            self.persist_active_api_model_and_effort();
        }
        let lbl = tr(self.lang, effort.label_key());
        self.toast = Some(format_effort_switched(self.lang, lbl));
        true
    }

    pub fn cycle_agent_effort(&mut self) -> bool {
        let next = self.agent.effort.cycle_next();
        self.set_agent_effort(next)
    }

    pub fn set_agent_permission_mode(&mut self, mode: PermissionMode) {
        self.agent.permission_mode = mode;
        if mode == PermissionMode::ReadOnly
            && let Some(approval) = self.agent.pending_approval.take()
            && let Some(ActiveBackend::Cli { handle, .. }) = self.agent.backend.as_ref()
        {
            let _ = handle.decide(approval.id, ApprovalDecision::Deny);
        }
        match self.agent.backend.as_ref() {
            Some(ActiveBackend::Api { handle, .. }) => {
                let _ = handle.set_permission_mode(mode);
            }
            Some(ActiveBackend::Cli { handle, .. }) => {
                let _ = handle.set_permission_mode(mode);
            }
            None => {}
        }
        let lbl = tr(self.lang, permission_label_key(mode));
        self.toast = Some(format_perm_switched(self.lang, lbl));
    }

    pub fn cycle_agent_permission_mode(&mut self) -> PermissionMode {
        let next = cycle_permission_mode(self.agent.permission_mode);
        self.set_agent_permission_mode(next);
        next
    }

    pub fn refresh_agent_models(&mut self) -> bool {
        if self.agent.refreshing_models {
            return false;
        }
        let target_api = match self.agent.active_profile() {
            Some(ConfiguredProfile::Api(api)) => Some(api.clone()),
            _ => self.agent.profiles.iter().find_map(|p| match p {
                ConfiguredProfile::Api(api) => Some(api.clone()),
                ConfiguredProfile::Cli(_) => None,
            }),
        };
        let Some(api) = target_api else {
            return false;
        };
        // Lazy secret read only when explicitly refreshing models.
        let key_opt = self.secret_store.read_key(&api.id).ok().flatten();
        let is_local = is_local_http_endpoint(&api.base_url);
        let api_key = match key_opt.filter(|k| !k.trim().is_empty()) {
            Some(k) => k,
            None if is_local => String::new(),
            None => {
                self.toast = Some(tr(self.lang, Key::AgentMissingApiKey).to_owned());
                return false;
            }
        };
        let conn = build_api_connection(&api, api_key);
        let fetcher = Arc::clone(&self.models_fetcher);
        let profile_id = api.id.clone();
        let (tx, rx) = mpsc::channel();
        self.agent.refreshing_models = true;
        self.agent.refresh_rx = Some(rx);
        std::thread::Builder::new()
            .name("hortus-tui-models".into())
            .spawn(move || {
                let cancel = ApiCancellation::new();
                let result = fetcher.fetch_models(conn, cancel);
                let _ = tx.send(ModelsRefreshOutcome { profile_id, result });
            })
            .ok();
        true
    }

    pub fn execute_agent_slash_command(&mut self, input: &str) -> bool {
        let trimmed = input.trim();
        let mut parts = trimmed.split_whitespace();
        let Some(cmd) = parts.next() else {
            return false;
        };
        let arg = parts.next().map(str::to_ascii_lowercase);
        self.agent.draft.clear();
        self.agent.picker = None;
        match cmd.to_ascii_lowercase().as_str() {
            "/model" => {
                self.toggle_agent_picker(AgentPicker::Model);
                true
            }
            "/think" | "/effort" => {
                match arg.as_deref() {
                    Some(a) if a == "default" || a == tr(Lang::Zh, Key::AgentEffortDefault) => {
                        self.set_agent_effort(EffortLevel::Default);
                    }
                    Some(a) if a == "low" || a == tr(Lang::Zh, Key::AgentEffortLow) => {
                        self.set_agent_effort(EffortLevel::Low);
                    }
                    Some(a) if a == "medium" || a == tr(Lang::Zh, Key::AgentEffortMedium) => {
                        self.set_agent_effort(EffortLevel::Medium);
                    }
                    Some(a) if a == "high" || a == tr(Lang::Zh, Key::AgentEffortHigh) => {
                        self.set_agent_effort(EffortLevel::High);
                    }
                    _ => self.toggle_agent_picker(AgentPicker::Effort),
                }
                true
            }
            "/mode" => {
                match arg.as_deref() {
                    Some(a)
                        if matches!(a, "ask" | "interactive")
                            || a == tr(Lang::Zh, Key::AgentPermAsk) =>
                    {
                        self.set_agent_permission_mode(PermissionMode::Interactive);
                    }
                    Some(a)
                        if matches!(a, "readonly" | "read-only" | "read")
                            || a == tr(Lang::Zh, Key::AgentPermReadOnly) =>
                    {
                        self.set_agent_permission_mode(PermissionMode::ReadOnly);
                    }
                    Some(a) if a == "auto" || a == tr(Lang::Zh, Key::AgentPermAuto) => {
                        self.set_agent_permission_mode(PermissionMode::AutoApprove);
                    }
                    _ => {
                        self.cycle_agent_permission_mode();
                    }
                }
                true
            }
            "/clear" => {
                self.clear_agent_conversation();
                true
            }
            "/settings" => {
                self.open_settings(SettingsTab::Agent);
                true
            }
            _ => false,
        }
    }

    pub fn execute_agent_slash_spec(&mut self, cmd: SlashCmd) {
        self.agent.draft.clear();
        self.agent.picker = None;
        match cmd {
            SlashCmd::Model => self.toggle_agent_picker(AgentPicker::Model),
            SlashCmd::Think => self.toggle_agent_picker(AgentPicker::Effort),
            SlashCmd::Mode => {
                self.cycle_agent_permission_mode();
            }
            SlashCmd::Clear => self.clear_agent_conversation(),
            SlashCmd::Settings => self.open_settings(SettingsTab::Agent),
        }
    }

    pub fn clear_agent_conversation(&mut self) {
        self.finish_history_turn_if_running();
        self.agent.clear_conversation();
        self.toast = Some(tr(self.lang, Key::AgentStatusCleared).to_owned());
    }

    fn persist_active_api_model_and_effort(&mut self) {
        let Some(store) = self.config_store.as_ref() else {
            return;
        };
        let Some(ConfiguredProfile::Api(api)) = self.agent.active_profile().cloned() else {
            return;
        };
        let model = if self.agent.selected_model_id.trim().is_empty() {
            api.model.clone()
        } else {
            self.agent.selected_model_id.trim().to_owned()
        };
        let updated = ApiAgentProfile {
            id: api.id.clone(),
            name: canonical_api_profile_name(&api.id, &api.name),
            format: api.format.clone(),
            base_url: api.base_url.clone(),
            model: model.clone(),
            proxy: api.proxy.clone(),
            reasoning_effort: self.agent.effort.as_api_str().map(str::to_owned),
            temperature: api.temperature,
            max_tokens: api.max_tokens,
            max_steps: api.max_steps,
        };
        if store
            .update_api_agent_profile_model_and_effort(&updated)
            .is_ok()
            && let Some(ConfiguredProfile::Api(slot)) =
                self.agent.profiles.iter_mut().find(|p| p.id() == api.id)
        {
            slot.model = model;
            slot.reasoning_effort = updated.reasoning_effort;
        }
    }

    pub fn sync_after_agent_fs_change(&mut self) {
        let Some(root) = self.folder_root().map(Path::to_path_buf) else {
            return;
        };
        let Ok((scanned_root, files, search_index, knowledge_index)) = scan_folder_and_index(&root)
        else {
            return;
        };
        if let WorkspaceScope::Folder {
            root: scope_root,
            files: scope_files,
        } = &mut self.scope
        {
            *scope_root = scanned_root.clone();
            *scope_files = files.clone();
        }
        self.search_index = search_index;
        self.knowledge_index = knowledge_index;

        let mut dirty_disk_updated = false;
        for tab in self.tabs.iter_mut() {
            let TabKind::VaultNote { rel_path } = &tab.kind else {
                continue;
            };
            let rel_path = rel_path.clone();
            if rel_path.is_empty() {
                continue;
            }
            tab.session
                .retarget_folder_file(scanned_root.clone(), files.clone(), &rel_path);
            let full = scanned_root.join(&rel_path);
            let Ok(bytes) = fs::read(&full) else {
                continue;
            };
            let disk = DiskVersion::new(bytes);
            let disk_changed = tab
                .session
                .baseline
                .as_ref()
                .is_none_or(|b| !b.matches(&disk));
            if disk_changed {
                if tab.session.dirty {
                    dirty_disk_updated = true;
                } else {
                    let _ = tab.session.reload_from_disk();
                }
            }
        }
        self.refresh_changes();
        self.rebuild_quick_open_entries();
        if dirty_disk_updated {
            self.toast = Some(tr(self.lang, Key::AgentStatusDiskUpdatedDirty).to_owned());
        }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if let Some(backend) = self.agent.backend.take() {
            backend.close();
        }
        self.finish_history_turn_if_running();
    }
}

fn match_cli_thought_level(
    controls: &hortus_agent::SessionControls,
    effort: EffortLevel,
) -> Option<String> {
    let target = effort.as_api_str()?;
    controls
        .thought_levels
        .iter()
        .find(|lvl| lvl.id.eq_ignore_ascii_case(target) || lvl.name.eq_ignore_ascii_case(target))
        .map(|lvl| lvl.id.clone())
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

fn resolve_effective_proto(cli: Option<ProtoArg>, tui_cfg: &TuiConfig) -> Proto {
    if let Some(arg) = cli {
        return Proto::resolve(arg);
    }
    match tui_cfg.graphics_protocol.as_deref() {
        Some("kitty_unicode" | "kitty") => Proto::Kitty,
        Some("ascii") => Proto::Ascii,
        Some("auto") | None => Proto::resolve(ProtoArg::Auto),
        Some(_) => Proto::resolve(ProtoArg::Auto),
    }
}

pub fn current_family_variant(slug: &str, dark: bool) -> &'static str {
    for (_, _, d, l) in THEME_FAMILIES {
        if slug == d || slug == l {
            return if dark { d } else { l };
        }
    }
    if dark {
        THEME_FAMILIES[0].2
    } else {
        THEME_FAMILIES[0].3
    }
}

fn scan_folder_and_index(
    dir: &Path,
) -> io::Result<(PathBuf, Vec<String>, SearchIndex, KnowledgeIndex)> {
    let vault = Vault::open(dir)?;
    let root = vault.root().to_path_buf();
    let mut files = Vec::new();
    loop {
        let batches = vault.wait_for_batches();
        if batches.is_empty() {
            break;
        }
        let mut done = false;
        for batch in batches {
            for entry in batch.upserted {
                if !entry.directory && file_kind(&entry.path).is_some() {
                    files.push(entry.path);
                }
            }
            if batch.scan_complete {
                done = true;
            }
        }
        if done {
            break;
        }
    }
    vault.close();
    drop(vault);

    files.sort_by(|a, b| {
        let rank = |p: &str| match file_kind(p) {
            Some(FileKind::Markdown) => 0u8,
            Some(FileKind::Mermaid) => 1u8,
            _ => 2u8,
        };
        rank(a).cmp(&rank(b)).then_with(|| compare_names(a, b))
    });
    files.dedup();

    let mut search_index = SearchIndex::new();
    let mut knowledge_index = KnowledgeIndex::new();
    for rel in &files {
        let full = root.join(rel);
        let Ok(meta) = fs::metadata(&full) else {
            continue;
        };
        if !meta.is_file() || meta.len() > PLAIN_TEXT_SEARCH_MAX_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(&full) else {
            continue;
        };
        let (_, text, _) = Format::decode(&bytes);
        upsert_indexes(&mut search_index, &mut knowledge_index, rel, &text);
    }
    Ok((root, files, search_index, knowledge_index))
}

fn upsert_indexes(
    search_index: &mut SearchIndex,
    knowledge_index: &mut KnowledgeIndex,
    rel_path: &str,
    text: &str,
) {
    if is_knowledge_note(rel_path) {
        search_index.upsert(rel_path, text);
        knowledge_index.upsert(rel_path, text);
    } else {
        search_index.upsert_plain_text(rel_path, text);
        knowledge_index.remove(rel_path);
    }
}

fn init_history_session(
    vault_root: &Path,
    data_dir: Option<&Path>,
    config_store: Option<&Store>,
    create_new: bool,
) -> (Option<HistoryStore>, Option<String>, Option<Key>) {
    let Some(data_dir) = data_dir else {
        return (None, None, Some(Key::StatusSnapshotUnavailable));
    };
    if let Some(store) = config_store
        && store.validate_vault(vault_root).is_err()
    {
        return (None, None, Some(Key::StatusHistorySkippedVault));
    }
    let hs = HistoryStore::new(data_dir.to_path_buf());
    let Ok(canonical_vault) = fs::canonicalize(vault_root) else {
        return (Some(hs), None, Some(Key::StatusSnapshotUnavailable));
    };
    if create_new {
        match hs.begin(&canonical_vault, None) {
            Ok(rec) => (Some(hs), Some(rec.id), None),
            Err(_) => (Some(hs), None, Some(Key::StatusSnapshotUnavailable)),
        }
    } else {
        // Read-only mode (e.g. --dump-frame): reuse latest usable session for this vault if present.
        let vault_str = canonical_vault.to_string_lossy().into_owned();
        let existing = hs
            .list(Some(&vault_str))
            .ok()
            .and_then(|records| {
                records
                    .into_iter()
                    .filter(|r| r.state.usable())
                    .max_by_key(|r| r.created_at_ms)
            })
            .map(|r| r.id);
        (Some(hs), existing, None)
    }
}

fn make_rollback_temp(vault_root: &Path, cache_dir: Option<&Path>) -> Option<tempfile::TempDir> {
    let vault_canon = fs::canonicalize(vault_root).ok();
    let mut candidates = vec![std::env::temp_dir()];
    if let Some(cache) = cache_dir {
        candidates.push(cache.join("rollback-tmp"));
    }
    for cand in candidates {
        if fs::create_dir_all(&cand).is_err() {
            continue;
        }
        let Ok(canon) = fs::canonicalize(&cand) else {
            continue;
        };
        if vault_canon.as_ref().is_some_and(|r| canon.starts_with(r)) {
            continue;
        }
        if let Ok(td) = tempfile::Builder::new()
            .prefix("hortus-tui-rb-")
            .tempdir_in(&canon)
        {
            return Some(td);
        }
    }
    None
}

fn extract_markdown_outline(text: &str) -> Vec<OutlineItem> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut i = if lines.first().map(|l| l.trim_end_matches('\r')) == Some("---") {
        lines
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, l)| matches!(l.trim_end_matches('\r'), "---" | "..."))
            .map_or(0, |(idx, _)| idx + 1)
    } else {
        0
    };
    let mut items = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    while i < lines.len() {
        let raw = lines[i].trim_end_matches('\r');
        let trimmed = raw.trim_start();
        if let Some((sym, len)) = fence {
            let count = trimmed.bytes().take_while(|&b| b == sym as u8).count();
            if count >= len && trimmed[count..].trim().is_empty() {
                fence = None;
            }
            i += 1;
            continue;
        }
        let first = trimmed.chars().next();
        if matches!(first, Some('`' | '~')) {
            let sym = first.unwrap();
            let count = trimmed.bytes().take_while(|&b| b == sym as u8).count();
            if count >= 3 {
                fence = Some((sym, count));
                i += 1;
                continue;
            }
        }
        let hashes = raw.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && raw[hashes..].starts_with([' ', '\t']) {
            let title = raw[hashes..].trim().trim_end_matches('#').trim();
            if !title.is_empty() {
                items.push(OutlineItem {
                    level: hashes as u8,
                    title: title.to_owned(),
                    line: i,
                });
            }
        }
        i += 1;
    }
    items
}

fn extract_toml_outline(text: &str) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    for (line_idx, raw) in text.split('\n').enumerate() {
        let trimmed = raw.trim();
        if trimmed.starts_with("[[")
            && let Some(end) = trimmed.find("]]")
            && end > 2
        {
            items.push(OutlineItem {
                level: 2,
                title: trimmed[..end + 2].to_owned(),
                line: line_idx,
            });
        } else if trimmed.starts_with('[')
            && let Some(end) = trimmed.find(']')
            && end > 1
        {
            items.push(OutlineItem {
                level: 1,
                title: trimmed[..end + 1].to_owned(),
                line: line_idx,
            });
        }
    }
    items
}

fn find_heading_line(text: &str, wanted: &str) -> Option<usize> {
    let needle = wanted.trim().to_lowercase();
    extract_markdown_outline(text)
        .into_iter()
        .find(|item| item.title.to_lowercase() == needle)
        .map(|item| item.line)
}
