// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Multi-tab workspace state coordinating navigation, history snapshots, settings, and Agent pools.

pub mod agent;
mod config_reload;
pub mod file_tree;
mod focus;
mod folder_ops;
mod history;
mod history_async;
pub(crate) mod index;
pub mod quick_open;
pub mod settings;
mod settings_profiles;
pub mod startup;
mod tabs;
mod types;
mod watcher;

pub use file_tree::{FileTreeRow, build_file_tree_rows};
pub use folder_ops::{FolderDialogKind, FolderDialogState};
pub use history::{ChangeItem, DiffPreviewKind, DiffPreviewLine, make_rollback_temp};
pub(crate) use history_async::{HistoryCoordinator, PendingAgentTurn, SnapshotState};
pub use index::{BacklinkItem, OutlineItem, SearchHitItem, TagItem};
pub use quick_open::{DiagramViewerState, QuickOpenCmd, QuickOpenEntry, QuickOpenState};
pub use settings::{
    AgentField, ApiConnectionTester, LiveApiConnectionTester, SettingsAgentProfile,
    SettingsProfileKind, SettingsState, SettingsTab, current_family_variant,
};
pub use types::{
    BufferTab, CliOpenOptions, FocusPane, Keymap, LeftTab, NARROW_WIDTH_BREAKPOINT, OpenOptions,
    RightTab, TabKind, WorkspaceEnv, WorkspaceScope,
};
pub(crate) use types::{
    normalize_mode_for_keymap, resolve_effective_osc66, resolve_effective_proto, resolve_keymap,
    resolve_language,
};

use crate::app::external_editor::ExternalEditorCommand;
use crate::app::vim::VimState;
use crate::doc::Mode;
use crate::doc::session::DocSession;
use crate::i18n::{Key, Lang, format_theme_warning, tr};
use crate::theme::{Palette, resolve_theme_from_config};
use crate::tty::{Proto, ProtoArg};
use crate::ui::SingleLineInput;
use agent::{AgentPanelState, ApiModelsFetcher};
use history::{init_history_session, init_history_store_lazy};
use hortus_agent::AgentRuntime;
use hortus_agent::api::ApiAgentRuntime;
use hortus_config::{
    ApiModelsStore, ApiSecretStore, InMemoryApiModelsStore, InMemoryApiSecretStore, Store,
    TuiConfig,
};
use hortus_history::HistoryStore;
use hortus_links::KnowledgeIndex;
use hortus_search::SearchIndex;
use index::scan_folder_and_index_with_watcher;
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use types::{ResolvedOpenOptions, effective_mode};
use watcher::{FolderWatcher, StandaloneWatcher};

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
    pub active_tag_raw: Option<String>,
    pub folder_dirs: Vec<String>,
    pub collapsed_dirs: std::collections::BTreeSet<String>,
    pub search_query: SingleLineInput,
    pub search_hits: Vec<SearchHitItem>,
    pub search_index: SearchIndex,
    pub knowledge_index: KnowledgeIndex,
    pub pending_index_files: VecDeque<String>,
    pub history_store: Option<HistoryStore>,
    pub history_session_id: Option<String>,
    pub history_note: Option<Key>,
    pub(crate) history_session_created_by_self: bool,
    pub(crate) history_turn_started: bool,
    pub(crate) create_history_snapshot: bool,
    pub(crate) history_coord: HistoryCoordinator,
    pub(crate) folder_watcher: Option<FolderWatcher>,
    pub(crate) standalone_watcher: Option<StandaloneWatcher>,
    pub changes: Vec<ChangeItem>,
    pub quick_open: QuickOpenState,
    pub folder_dialog: FolderDialogState,
    pub diagram_viewer: DiagramViewerState,
    pub settings: SettingsState,
    pub agent: AgentPanelState,
    pub pending_close_tab: Option<(u64, u64)>,
    pub pending_quit_confirm: Option<Vec<(u64, u64)>>,
    pub pending_restore_confirm: Option<(usize, Vec<(u64, u64)>)>,
    pub pending_force_save: Option<(u64, u64)>,
    pub pending_switch_folder_confirm: Option<(PathBuf, Vec<(u64, u64)>)>,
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
    pub custom_theme_stems: Vec<String>,
    pub(crate) config_watch_fingerprint: Option<config_reload::ConfigWatchFingerprint>,
    pub(crate) last_config_poll: Option<std::time::Instant>,
    pub osc66_enabled: bool,
    pub mouse_enabled: bool,
    pub pending_mouse_toggle: Option<bool>,
    pub toast: Option<String>,
    pub pending_ctrl_w: bool,
    pub pending_rail_g: bool,
    pub last_frame_width: u16,
    pub last_frame_height: u16,
    pub(crate) wide_overlay_cycle: bool,
    pub pending_raster_clear: bool,
    pub pending_clipboard_osc52: Option<String>,
    pub layout_build_count: u64,
    pub layout_cache_hits: u64,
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
        let is_dir = match fs::symlink_metadata(&abs) {
            Ok(_) => {
                let meta = fs::metadata(&abs)?;
                let dir = meta.is_dir();
                if !dir && !meta.is_file() {
                    return Err(io::Error::other(
                        "target path is neither a file nor a directory",
                    ));
                }
                dir
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => false,
            Err(err) => return Err(err),
        };
        let folder_entry = if is_dir {
            let canon = fs::canonicalize(&abs)?;
            let meta = fs::symlink_metadata(&canon)?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(io::Error::other("vault.not_dir"));
            }
            canon
        } else {
            abs.clone()
        };

        let config_dir = env.dirs.as_ref().map(|d| d.config.clone());
        let mut data_dir = env
            .data_dir_override
            .clone()
            .or_else(|| env.dirs.as_ref().map(|d| d.data.clone()));
        let mut cache_dir = env.dirs.as_ref().map(|d| d.cache.clone());
        let (config_inside_vault, data_inside_vault, cache_inside_vault) = if is_dir {
            crate::doc::staging::check_state_dirs_against_vault(
                config_dir.as_deref(),
                data_dir.as_deref(),
                cache_dir.as_deref(),
                &folder_entry,
            )
        } else {
            (false, false, false)
        };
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
        if startup_warning.is_none()
            && let Some(detail) = resolved_theme.warning.as_deref()
        {
            startup_warning = Some(format_theme_warning(lang, detail));
        }
        let palette = resolved_theme.palette;
        let proto = resolve_effective_proto(opts.proto_arg, &tui_config);
        let osc66_enabled = resolve_effective_osc66(opts.proto_arg, &tui_config);
        let default_mode = effective_mode(opts.mode, &tui_config, is_dir, keymap);

        let (
            scope,
            folder_dirs,
            tabs,
            search_index,
            knowledge_index,
            pending_index_files,
            history_store,
            history_session_id,
            history_note,
            history_session_created_by_self,
            folder_watcher,
            standalone_watcher,
        ) = if is_dir {
            let (scan, watcher) = scan_folder_and_index_with_watcher(&folder_entry, None)?;
            let (root, root_id, files, dirs, search_index, knowledge_index, pending_index_files) = (
                scan.root,
                scan.root_id,
                scan.files,
                scan.dirs,
                scan.search_index,
                scan.knowledge_index,
                scan.pending_index_files,
            );
            let mut opened = None;
            let mut open_warning: Option<String> = None;
            for candidate in &files {
                match DocSession::open_folder_file_with_identity(
                    &root,
                    Some(root_id),
                    candidate,
                    default_mode,
                ) {
                    Ok(session) => {
                        opened = Some((candidate.clone(), session));
                        break;
                    }
                    Err(err) => {
                        open_warning.get_or_insert_with(|| {
                            tr(lang, index::open_error_key(&err)).to_owned()
                        });
                    }
                }
            }
            if startup_warning.is_none() {
                startup_warning = open_warning;
            }
            let tab = if let Some((rel, session)) = opened {
                BufferTab {
                    id: 1,
                    kind: TabKind::VaultNote {
                        rel_path: rel.clone(),
                    },
                    display_name: rel,
                    session,
                }
            } else {
                BufferTab {
                    id: 1,
                    kind: TabKind::VaultNote {
                        rel_path: String::new(),
                    },
                    display_name: String::new(),
                    session: DocSession::empty_folder_with_identity(
                        root.clone(),
                        Some(root_id),
                        default_mode,
                    ),
                }
            };
            let (hs, sid, note, created_by_self) = if data_inside_vault {
                (None, None, Some(Key::StatusHistorySkippedVault), false)
            } else if env.create_history_snapshot {
                // Interactive opens stay Idle and never eagerly snapshot the vault.
                let (hs, note) =
                    init_history_store_lazy(&root, data_dir.as_deref(), config_store.as_ref());
                (hs, None, note, false)
            } else {
                init_history_session(&root, data_dir.as_deref(), config_store.as_ref(), false)
            };
            (
                WorkspaceScope::Folder {
                    root,
                    root_id,
                    files,
                },
                dirs,
                vec![tab],
                search_index,
                knowledge_index,
                pending_index_files,
                hs,
                sid,
                note,
                created_by_self,
                watcher,
                None,
            )
        } else {
            let session = DocSession::open_standalone_or_new(target, Some(default_mode))?;
            let canonical_path = session
                .standalone_path()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| abs.clone());
            let display_path = match &session.scope {
                crate::doc::SessionScope::Standalone { display_path, .. } => display_path.clone(),
                _ => canonical_path.clone(),
            };
            let display_name = session.display_name.clone();
            let solo_watcher = canonical_path
                .exists()
                .then(|| StandaloneWatcher::open(&canonical_path).ok())
                .flatten();
            (
                WorkspaceScope::Standalone {
                    canonical_path: canonical_path.clone(),
                    display_path,
                },
                Vec::new(),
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
                VecDeque::new(),
                None,
                None,
                None,
                false,
                None,
                solo_watcher,
            )
        };

        let mouse_enabled = tui_config.mouse.unwrap_or(true);
        let mut ws = Self {
            scope,
            tabs,
            active_tab: 0,
            next_tab_id: 2,
            left_tab: LeftTab::Files,
            right_tab: RightTab::Outline,
            focus: FocusPane::Center,
            left_rail_manual: None,
            right_rail_manual: None,
            narrow_overlay_pane: None,
            left_selected: 0,
            right_selected: 0,
            active_tag_filter: None,
            active_tag_raw: None,
            folder_dirs,
            collapsed_dirs: std::collections::BTreeSet::new(),
            search_query: SingleLineInput::default(),
            search_hits: Vec::new(),
            search_index,
            knowledge_index,
            pending_index_files,
            history_store,
            history_session_id,
            history_note,
            history_session_created_by_self,
            history_turn_started: false,
            create_history_snapshot: env.create_history_snapshot,
            history_coord: HistoryCoordinator::default(),
            folder_watcher,
            standalone_watcher,
            changes: Vec::new(),
            quick_open: QuickOpenState::default(),
            folder_dialog: FolderDialogState::default(),
            diagram_viewer: DiagramViewerState::default(),
            settings: SettingsState::default(),
            agent: AgentPanelState::default(),
            pending_close_tab: None,
            pending_quit_confirm: None,
            pending_restore_confirm: None,
            pending_force_save: None,
            pending_switch_folder_confirm: None,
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
            custom_theme_stems: Vec::new(),
            config_watch_fingerprint: None,
            last_config_poll: None,
            osc66_enabled,
            mouse_enabled,
            pending_mouse_toggle: None,
            toast: startup_warning,
            pending_ctrl_w: false,
            pending_rail_g: false,
            last_frame_width: 140,
            last_frame_height: 42,
            wide_overlay_cycle: false,
            pending_raster_clear: false,
            pending_clipboard_osc52: None,
            layout_build_count: 0,
            layout_cache_hits: 0,
        };
        ws.refresh_custom_theme_stems();
        ws.config_watch_fingerprint = ws.capture_config_watch_fingerprint();
        ws.reload_settings_profiles();
        if ws.is_folder() {
            if ws.create_history_snapshot {
                ws.spawn_history_recover_once();
            } else if ws.history_session_id.is_some() {
                ws.history_coord.changes_dirty = true;
            }
            ws.maybe_preconnect_agent();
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

    pub(crate) fn folder_root_id(&self) -> Option<crate::doc::staging::DirIdentity> {
        match &self.scope {
            WorkspaceScope::Folder { root_id, .. } => Some(*root_id),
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

    pub(crate) fn leave_vim_insert_and_seal_undo(&mut self) {
        if self.vim.mode == crate::app::vim::VimMode::Insert {
            let s = self.active_session_mut();
            crate::app::vim::step_back_on_insert_exit(s);
            s.break_undo_group();
        } else {
            self.active_session_mut().break_undo_group();
        }
        self.vim.reset_to_normal();
        self.pending_ctrl_w = false;
        self.pending_rail_g = false;
    }

    pub fn default_note_mode(&self) -> Mode {
        effective_mode(
            self.cli_mode_override,
            &self.tui_config,
            self.is_folder(),
            self.keymap,
        )
    }

    pub fn configured_default_mode(&self) -> Mode {
        effective_mode(None, &self.tui_config, self.is_folder(), self.keymap)
    }

    pub fn clear_pending_confirms(&mut self) {
        self.pending_quit_confirm = None;
        self.pending_close_tab = None;
        self.pending_restore_confirm = None;
        self.pending_force_save = None;
        self.pending_switch_folder_confirm = None;
    }

    pub(crate) fn cleanup_empty_ready_history_session(&mut self) {
        if !self.history_session_created_by_self
            || self.history_turn_started
            || !self.changes.is_empty()
            || self.history_coord.snapshot_dirty_by_save
        {
            return;
        }
        let (Some(store), Some(sid)) = (
            self.history_store.as_ref(),
            self.history_session_id.as_deref(),
        ) else {
            return;
        };
        if let Ok(rec) = store.record(sid)
            && rec.state == hortus_history::SessionState::Ready
            && !store.has_transcript(sid)
            && store
                .review(sid, None)
                .is_ok_and(|summary| summary.entries.is_empty())
        {
            let _ = store.delete_session(sid);
            self.history_session_created_by_self = false;
            self.history_session_id = None;
            self.history_coord.snapshot = SnapshotState::Idle;
            self.history_coord.changes_dirty = false;
            self.history_coord.snapshot_dirty_by_save = false;
            self.history_coord.cli_attached = false;
        }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.cancel_pending_review(true);
        self.cancel_pending_snapshot(false, true);
        self.close_backend_and_finish_history();
        self.agent.join_cli_reapers();
        self.cleanup_empty_ready_history_session();
        self.join_history_reapers();
        self.folder_watcher = None;
        self.standalone_watcher = None;
    }
}
