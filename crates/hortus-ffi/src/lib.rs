//! Swift 只通过这层调用 Rust；目录 I/O 和扫描在 Swift 后台任务及 Rust 工作线程执行。
use hortus_config::{Directories, LayoutState, Store, VaultState};
use hortus_history as history;
use hortus_links::KnowledgeIndex;
use hortus_search::SearchIndex;
use hortus_vault::Vault;
use std::fmt;
use std::sync::{Arc, Mutex, RwLock};

mod diagram;
mod document;
mod format;
mod links;
mod math;
mod media;
mod scene;
pub use diagram::*;
pub use document::*;
pub use format::*;
pub use links::*;
pub use math::*;
pub use scene::*;

uniffi::setup_scaffolding!();

#[derive(Debug, uniffi::Error)]
pub enum CoreError {
    Failure { kind: String },
}
impl CoreError {
    fn failure(kind: impl Into<String>) -> Self {
        Self::Failure { kind: kind.into() }
    }
}
impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Failure { kind } => write!(f, "{kind}"),
        }
    }
}
impl std::error::Error for CoreError {}
impl From<std::io::Error> for CoreError {
    fn from(error: std::io::Error) -> Self {
        let message = error.to_string();
        if message.contains('.')
            && message
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            return Self::failure(message);
        }
        Self::failure(match error.kind() {
            std::io::ErrorKind::NotFound => "io.not_found",
            std::io::ErrorKind::PermissionDenied => "io.permission_denied",
            std::io::ErrorKind::InvalidInput | std::io::ErrorKind::InvalidData => {
                "io.invalid_input"
            }
            std::io::ErrorKind::AlreadyExists => "io.already_exists",
            _ => "io.failure",
        })
    }
}
impl From<serde_json::Error> for CoreError {
    fn from(_: serde_json::Error) -> Self {
        Self::failure("data.invalid")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum FileKind {
    Markdown,
    Mermaid,
    PlainText,
}

impl From<hortus_vault::FileKind> for FileKind {
    fn from(value: hortus_vault::FileKind) -> Self {
        match value {
            hortus_vault::FileKind::Markdown => Self::Markdown,
            hortus_vault::FileKind::Mermaid => Self::Mermaid,
            hortus_vault::FileKind::PlainText => Self::PlainText,
        }
    }
}

#[uniffi::export]
pub fn file_kind_for_path(path: String) -> Option<FileKind> {
    hortus_vault::file_kind(&path).map(Into::into)
}

#[uniffi::export]
pub fn syntax_language_for_path(path: String) -> Option<String> {
    hortus_vault::syntax_language(&path).map(str::to_owned)
}

#[uniffi::export]
pub fn standalone_file_kind_for_path(path: String) -> Option<FileKind> {
    hortus_vault::standalone_file_kind(path).map(Into::into)
}

#[uniffi::export]
pub fn standalone_syntax_language_for_path(path: String) -> Option<String> {
    hortus_vault::standalone_syntax_language(path).map(str::to_owned)
}

#[uniffi::export]
pub fn resolve_vault_relative_path(vault: String, file_path: String) -> Option<String> {
    hortus_vault::resolve_vault_relative_path(vault, file_path)
}

#[derive(uniffi::Object)]
pub struct StandaloneFileWatchHandle {
    watcher: hortus_vault::StandaloneFileWatcher,
}

#[uniffi::export]
impl StandaloneFileWatchHandle {
    pub fn canonical_path(&self) -> String {
        self.watcher.canonical_path().to_string_lossy().into_owned()
    }

    pub fn wait_for_change(&self) -> bool {
        self.watcher.wait_for_change()
    }

    pub fn close(&self) {
        self.watcher.close();
    }
}

#[uniffi::export]
impl WorkspaceCore {
    pub fn watch_standalone_file(
        &self,
        path: String,
    ) -> Result<Arc<StandaloneFileWatchHandle>, CoreError> {
        let watcher = hortus_vault::StandaloneFileWatcher::open(path.as_ref())?;
        Ok(Arc::new(StandaloneFileWatchHandle { watcher }))
    }
}

#[derive(uniffi::Record)]
pub struct TreeEntry {
    pub path: String,
    pub parent: String,
    pub name: String,
    pub directory: bool,
}
#[derive(uniffi::Record)]
pub struct TreeBatch {
    pub upserted: Vec<TreeEntry>,
    pub removed: Vec<String>,
    pub scan_complete: bool,
    pub scan_micros: u64,
    pub errors: Vec<String>,
}

#[derive(uniffi::Record)]
pub struct DiagramFocus {
    pub scale: f64,
    pub offset_x: f64,
    pub offset_y: f64,
}

#[derive(uniffi::Record)]
pub struct SearchMatchRange {
    pub start: u32,
    pub length: u32,
}

#[derive(uniffi::Record)]
pub struct QuickOpenHit {
    pub path: String,
    pub title: String,
    pub title_matches: Vec<SearchMatchRange>,
    pub path_matches: Vec<SearchMatchRange>,
}

#[derive(uniffi::Record)]
pub struct SearchTextMatch {
    pub start: u32,
    pub length: u32,
    pub snippet: String,
    pub snippet_start: u32,
}

#[derive(uniffi::Record)]
pub struct SearchResult {
    pub path: String,
    pub title: String,
    pub count: u32,
    pub matches: Vec<SearchTextMatch>,
}

#[derive(uniffi::Object)]
pub struct SearchCancellation {
    cancelled: std::sync::atomic::AtomicBool,
}

#[uniffi::export]
impl SearchCancellation {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            cancelled: std::sync::atomic::AtomicBool::new(false),
        })
    }

    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Release);
    }
}

#[derive(Debug, uniffi::Record)]
pub struct AgentSpec {
    pub executable: String,
    pub args: Vec<String>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct AgentProfileInfo {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
}

#[derive(Debug, uniffi::Record)]
pub struct CustomAgentLaunchInfo {
    pub executable: String,
    pub args: Vec<String>,
    pub guide_file: String,
    pub path: String,
}

#[derive(Debug, uniffi::Record)]
pub struct EditableConfigInfo {
    pub config_path: String,
    pub digest: String,
    pub font_size: f64,
    pub default_view: String,
    pub body_font: Option<String>,
    pub code_font: Option<String>,
    pub terminal_font: Option<String>,
    pub agent_configured: bool,
    pub agent_command: Option<String>,
    pub agent_args: Vec<String>,
    pub agent_profiles: Vec<AgentProfileInfo>,
    pub agent_default_profile: Option<String>,
    pub diagnostics: Vec<String>,
}

#[derive(Debug, uniffi::Record)]
pub struct EditableConfigInputInfo {
    pub font_size: f64,
    pub default_view: String,
    pub body_font: Option<String>,
    pub code_font: Option<String>,
    pub terminal_font: Option<String>,
    pub agent_command: Option<String>,
    pub agent_args: Vec<String>,
}

#[derive(Debug, uniffi::Record)]
pub struct AgentProbeInfo {
    pub available: bool,
    pub executable: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, uniffi::Record)]
pub struct DiscoveredAgentInfo {
    pub id: String,
    pub display_name: String,
    pub binary_name: String,
    pub executable: String,
    pub suggested_args: Vec<String>,
}

#[derive(Debug, uniffi::Record)]
pub struct AgentGuideInfo {
    pub text: String,
    pub overridden: bool,
    pub path: String,
    pub default_text: String,
}

#[derive(Debug, uniffi::Record)]
pub struct AgentSessionInfo {
    pub id: String,
    pub vault: String,
    pub state: String,
    pub snapshot_path: String,
    pub created_at_ms: i64,
    pub started_at_ms: Option<i64>,
    pub ended_at_ms: Option<i64>,
    pub entries: u64,
    pub bytes: u64,
    pub method: String,
    pub error: Option<String>,
    pub usable: bool,
    pub snapshot_at_ms: i64,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ReviewMetadata {
    pub kind: String,
    pub size: u64,
    pub mode: u32,
    pub modified_ms: Option<i64>,
    pub link: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ReviewEntryInfo {
    pub id: String,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub change: String,
    pub before: Option<ReviewMetadata>,
    pub after: Option<ReviewMetadata>,
    pub text: bool,
    pub content_identical: bool,
    pub before_digest: Option<String>,
    pub after_digest: Option<String>,
}

#[derive(Debug, uniffi::Record)]
pub struct ReviewCounts {
    pub added: u64,
    pub modified: u64,
    pub deleted: u64,
    pub renamed: u64,
    pub type_changed: u64,
}

#[derive(Debug, uniffi::Record)]
pub struct SessionReviewSummary {
    pub session_id: String,
    pub vault: String,
    pub state: String,
    pub snapshot_at_ms: i64,
    pub counts: ReviewCounts,
    pub elapsed_ms: u64,
    pub entries: Vec<ReviewEntryInfo>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ReviewDiffLine {
    pub kind: String,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ReviewDiffHunk {
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub lines: Vec<ReviewDiffLine>,
}

#[derive(Debug, uniffi::Record)]
pub struct ReviewEntryDetail {
    pub entry: ReviewEntryInfo,
    pub text: bool,
    pub binary: bool,
    pub large: bool,
    pub content_identical: bool,
    pub old_no_final_newline: bool,
    pub new_no_final_newline: bool,
    pub line_endings_changed: bool,
    pub hunks: Vec<ReviewDiffHunk>,
}

/// UI 提交的审阅记录；回滚只按这份指纹复核，不信任之后重新扫描的结果。
#[derive(Debug, Clone, uniffi::Record)]
pub struct RollbackExpectationInfo {
    pub path: String,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub change: String,
    pub expected_before: Option<String>,
    pub expected_after: Option<String>,
}

#[derive(Debug, uniffi::Record)]
pub struct RollbackFailureInfo {
    pub path: String,
    pub change: String,
    pub reason: String,
}

#[derive(Debug, uniffi::Record)]
pub struct SessionRollbackReportInfo {
    pub reverted_paths: Vec<String>,
    pub skipped_stale: Vec<RollbackFailureInfo>,
    pub failed: Vec<RollbackFailureInfo>,
}

fn rollback_expectation(
    info: &RollbackExpectationInfo,
) -> Result<history::rollback::RollbackExpectation, CoreError> {
    let change = history::review::ChangeKind::parse(&info.change)
        .ok_or_else(|| CoreError::failure("history.invalid_entry"))?;
    Ok(history::rollback::RollbackExpectation {
        path: info.path.clone(),
        old_path: info.old_path.clone(),
        new_path: info.new_path.clone(),
        change,
        expected_before: info.expected_before.clone(),
        expected_after: info.expected_after.clone(),
    })
}

fn rollback_report(report: history::rollback::SessionRollbackReport) -> SessionRollbackReportInfo {
    SessionRollbackReportInfo {
        reverted_paths: report.reverted_paths,
        skipped_stale: report
            .skipped_stale
            .into_iter()
            .map(|failure| RollbackFailureInfo {
                path: failure.path,
                change: failure.change,
                reason: failure.reason,
            })
            .collect(),
        failed: report
            .failed
            .into_iter()
            .map(|failure| RollbackFailureInfo {
                path: failure.path,
                change: failure.change,
                reason: failure.reason,
            })
            .collect(),
    }
}

fn rollback_hunk(hunk: &ReviewDiffHunk) -> history::review::DiffHunk {
    history::review::DiffHunk {
        old_start: hunk.old_start,
        old_count: hunk.old_count,
        new_start: hunk.new_start,
        new_count: hunk.new_count,
        lines: hunk
            .lines
            .iter()
            .map(|line| history::review::DiffLine {
                kind: line.kind.clone(),
                old_line: line.old_line,
                new_line: line.new_line,
                text: line.text.clone(),
            })
            .collect(),
    }
}

/// 与保存路径共用同卷临时目录规则：调用方传入 `itemReplacementDirectory`，
/// 未传入时退回系统临时目录并在同卷校验失败时拒绝回滚。
struct RollbackTemporary {
    path: std::path::PathBuf,
}

impl Drop for RollbackTemporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn rollback_temporary(
    vault: &std::path::Path,
    provided: Option<String>,
) -> Result<RollbackTemporary, CoreError> {
    let base = provided
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let unique = format!(
        "hortus-rollback-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    );
    let path = base.join(unique);
    std::fs::create_dir(&path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let permissions = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(&path, permissions)?;
        let parent = std::fs::metadata(&path)?;
        let root = std::fs::metadata(vault)?;
        if parent.dev() != root.dev() {
            return Err(CoreError::failure("history.temporary_unavailable"));
        }
    }
    Ok(RollbackTemporary { path })
}

#[derive(uniffi::Object)]
pub struct ReviewCancellation {
    cancelled: std::sync::atomic::AtomicBool,
}

#[uniffi::export]
impl ReviewCancellation {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            cancelled: std::sync::atomic::AtomicBool::new(false),
        })
    }

    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Release);
    }
}

impl ReviewCancellation {
    fn flag(&self) -> &std::sync::atomic::AtomicBool {
        &self.cancelled
    }
}

fn review_metadata(metadata: &history::review::EntryMetadata) -> ReviewMetadata {
    ReviewMetadata {
        kind: metadata.kind.clone(),
        size: metadata.size,
        mode: metadata.mode,
        modified_ms: metadata.modified_ms,
        link: metadata.link.clone(),
    }
}

fn review_entry(entry: &history::review::ReviewEntry) -> ReviewEntryInfo {
    ReviewEntryInfo {
        id: entry.id.clone(),
        old_path: entry.old_path.clone(),
        new_path: entry.new_path.clone(),
        change: entry.change.as_str().into(),
        before: entry.before.as_ref().map(review_metadata),
        after: entry.after.as_ref().map(review_metadata),
        text: entry.text,
        content_identical: entry.content_identical,
        before_digest: entry.before_digest.clone(),
        after_digest: entry.after_digest.clone(),
    }
}

fn review_summary(summary: history::review::ReviewSummary) -> SessionReviewSummary {
    SessionReviewSummary {
        session_id: summary.session_id,
        vault: summary.vault,
        state: summary.state,
        snapshot_at_ms: summary.snapshot_at_ms,
        counts: ReviewCounts {
            added: summary.counts.added,
            modified: summary.counts.modified,
            deleted: summary.counts.deleted,
            renamed: summary.counts.renamed,
            type_changed: summary.counts.type_changed,
        },
        elapsed_ms: summary.elapsed_ms,
        entries: summary.entries.iter().map(review_entry).collect(),
    }
}

fn review_detail(detail: history::review::ReviewDetail) -> ReviewEntryDetail {
    ReviewEntryDetail {
        entry: review_entry(&detail.entry),
        text: detail.text,
        binary: detail.binary,
        large: detail.large,
        content_identical: detail.content_identical,
        old_no_final_newline: detail.old_no_final_newline,
        new_no_final_newline: detail.new_no_final_newline,
        line_endings_changed: detail.line_endings_changed,
        hunks: detail
            .hunks
            .into_iter()
            .map(|hunk| ReviewDiffHunk {
                old_start: hunk.old_start,
                old_count: hunk.old_count,
                new_start: hunk.new_start,
                new_count: hunk.new_count,
                lines: hunk
                    .lines
                    .into_iter()
                    .map(|line| ReviewDiffLine {
                        kind: line.kind,
                        old_line: line.old_line,
                        new_line: line.new_line,
                        text: line.text,
                    })
                    .collect(),
            })
            .collect(),
    }
}

#[derive(uniffi::Object)]
pub struct WorkspaceCore {
    store: Mutex<Store>,
}

fn session_info(
    data: &std::path::Path,
    record: &history::SessionRecord,
) -> Result<AgentSessionInfo, CoreError> {
    let snapshot = history::HistoryStore::new(data)
        .snapshot_directory(&record.id)?
        .to_string_lossy()
        .into_owned();
    let stats = record.stats.clone().unwrap_or_default();
    Ok(AgentSessionInfo {
        id: record.id.clone(),
        vault: record.vault.clone(),
        state: record.state.as_str().into(),
        snapshot_path: snapshot,
        created_at_ms: record.created_at_ms,
        started_at_ms: record.started_at_ms,
        ended_at_ms: record.ended_at_ms,
        entries: stats.entries,
        bytes: stats.bytes,
        method: stats.method,
        error: record.error.clone(),
        usable: record.state.usable(),
        snapshot_at_ms: record.created_at_ms.saturating_add(stats.elapsed_ms as i64),
        exit_code: record.exit_code,
    })
}

fn editable_config_info(config: hortus_config::EditableConfig) -> EditableConfigInfo {
    EditableConfigInfo {
        config_path: config.config_path,
        digest: config.digest,
        font_size: config.settings.font_size,
        default_view: match config.settings.default_view {
            hortus_config::ViewMode::Reading => "reading",
            hortus_config::ViewMode::Editing => "editing",
        }
        .into(),
        body_font: config.settings.body_font,
        code_font: config.settings.code_font,
        terminal_font: config.settings.terminal_font,
        agent_configured: config.agent_configured,
        agent_command: config.agent_command,
        agent_args: config.agent_args,
        agent_profiles: config
            .agent_profiles
            .into_iter()
            .map(|profile| AgentProfileInfo {
                id: profile.id,
                name: profile.name,
                command: profile.command,
                args: profile.args,
            })
            .collect(),
        agent_default_profile: config.agent_default_profile,
        diagnostics: config.diagnostics,
    }
}

fn agent_guide_info(state: hortus_config::GuideState) -> AgentGuideInfo {
    AgentGuideInfo {
        text: state.text,
        overridden: state.overridden,
        path: state.path,
        default_text: state.default_text,
    }
}

#[uniffi::export]
impl WorkspaceCore {
    #[uniffi::constructor]
    pub fn in_directories(config: String, cache: String) -> Result<Arc<Self>, CoreError> {
        // 测试与检查用显式 config/cache；持久数据根仍按 HORTUS_DATA_DIR 或系统规则解析。
        let directories = Directories::resolve_from_env()?;
        Ok(Arc::new(Self {
            store: Mutex::new(Store::open(Directories {
                config: config.into(),
                cache: cache.into(),
                data: directories.data,
            })?),
        }))
    }
    #[uniffi::constructor]
    pub fn new() -> Result<Arc<Self>, CoreError> {
        Ok(Arc::new(Self {
            store: Mutex::new(Store::open(Directories::from_env()?)?),
        }))
    }

    pub fn layout_json(&self) -> Result<Option<String>, CoreError> {
        self.store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .layout()?
            .map(|value| serde_json::to_string(&value).map_err(Into::into))
            .transpose()
    }

    pub fn save_layout(&self, json: String) -> Result<(), CoreError> {
        let state: LayoutState = serde_json::from_str(&json)?;
        Ok(self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .save_layout(&state)?)
    }

    pub fn session_json(&self) -> Result<String, CoreError> {
        Ok(serde_json::to_string(
            &self
                .store
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .session()?,
        )?)
    }

    /// 完整窗口列表只由应用协调器写入，不能由单个窗口覆盖。
    pub fn save_window_session(&self, json: String) -> Result<(), CoreError> {
        let snapshot: hortus_config::SessionState = serde_json::from_str(&json)?;
        Ok(self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .save_windows(snapshot)?)
    }

    pub fn default_view(&self) -> Result<String, CoreError> {
        Ok(match self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .settings()?
            .default_view
        {
            hortus_config::ViewMode::Reading => "reading",
            hortus_config::ViewMode::Editing => "editing",
        }
        .into())
    }
    pub fn remember_views(
        &self,
        vault: String,
        views: std::collections::HashMap<String, String>,
    ) -> Result<(), CoreError> {
        let store = self.store.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(mut state) = store
            .session()?
            .recent
            .into_iter()
            .find(|s| s.path == vault)
        {
            state.views = views
                .into_iter()
                .map(|(k, v)| {
                    (
                        k,
                        if v == "editing" {
                            hortus_config::ViewMode::Editing
                        } else {
                            hortus_config::ViewMode::Reading
                        },
                    )
                })
                .collect();
            store.remember(state)?;
        }
        Ok(())
    }

    pub fn font_size(&self) -> Result<f64, CoreError> {
        Ok(self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .settings()?
            .font_size)
    }

    pub fn body_font(&self) -> Result<Option<String>, CoreError> {
        Ok(self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .settings()?
            .body_font)
    }

    pub fn code_font(&self) -> Result<Option<String>, CoreError> {
        Ok(self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .settings()?
            .code_font)
    }

    pub fn terminal_font(&self) -> Result<Option<String>, CoreError> {
        Ok(self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .settings()?
            .terminal_font)
    }

    /// 完整设置快照：配置路径、原始字节指纹、已知字段与稳定诊断键。
    pub fn editable_config(&self) -> Result<EditableConfigInfo, CoreError> {
        let config = self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .editable_config()?;
        Ok(editable_config_info(config))
    }

    /// 原地保存已知键；指纹不一致时返回 `config.externally_modified`。
    pub fn save_editable_config(
        &self,
        input: EditableConfigInputInfo,
        expected_digest: Option<String>,
    ) -> Result<EditableConfigInfo, CoreError> {
        let default_view = match input.default_view.as_str() {
            "reading" => hortus_config::ViewMode::Reading,
            "editing" => hortus_config::ViewMode::Editing,
            _ => return Err(CoreError::failure("config.default_view_invalid")),
        };
        let saved = self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .save_config(
                &hortus_config::EditableConfigInput {
                    settings: hortus_config::Settings {
                        font_size: input.font_size,
                        default_view,
                        body_font: input.body_font,
                        code_font: input.code_font,
                        terminal_font: input.terminal_font,
                    },
                    agent_command: input.agent_command,
                    agent_args: input.agent_args,
                },
                expected_digest.as_deref(),
            )?;
        Ok(editable_config_info(saved))
    }

    /// 原地保存已知键与多配置档；指纹不一致时返回 `config.externally_modified`。
    pub fn save_editable_config_with_profiles(
        &self,
        input: EditableConfigInputInfo,
        agent_profiles: Vec<AgentProfileInfo>,
        agent_default_profile: Option<String>,
        expected_digest: Option<String>,
    ) -> Result<EditableConfigInfo, CoreError> {
        let default_view = match input.default_view.as_str() {
            "reading" => hortus_config::ViewMode::Reading,
            "editing" => hortus_config::ViewMode::Editing,
            _ => return Err(CoreError::failure("config.default_view_invalid")),
        };
        let store = self.store.lock().unwrap_or_else(|error| error.into_inner());
        let current = store.editable_config_with_digest(expected_digest.as_deref())?;
        let profiles: Vec<hortus_config::AgentProfile> = agent_profiles
            .into_iter()
            .map(|profile| {
                let existing = current
                    .agent_profiles
                    .iter()
                    .find(|entry| entry.id == profile.id.trim())
                    .cloned()
                    .unwrap_or_default();
                hortus_config::AgentProfile {
                    id: profile.id,
                    name: profile.name,
                    command: profile.command,
                    args: profile.args,
                    ..existing
                }
            })
            .collect();
        let saved = store.save_config_with_profiles(
            &hortus_config::EditableConfigInput {
                settings: hortus_config::Settings {
                    font_size: input.font_size,
                    default_view,
                    body_font: input.body_font,
                    code_font: input.code_font,
                    terminal_font: input.terminal_font,
                },
                agent_command: input.agent_command,
                agent_args: input.agent_args,
            },
            &profiles,
            agent_default_profile.as_deref(),
            Some(current.digest.as_str()),
        )?;
        Ok(editable_config_info(saved))
    }
}
