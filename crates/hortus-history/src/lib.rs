//! Agent 会话历史：启动前全库快照与持久会话元数据。
//!
//! 会话目录在 `<data>/agent-sessions/<UUID>/`，不是可删除缓存。元数据每次
//! 原子替换；只有快照完整结束后才标记为 `ready`。
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

mod casefold;
mod digest;
pub mod manage;
pub mod review;
pub mod rollback;
pub mod snapshot;
mod transcript;

pub use manage::{
    CleanupFailure, CleanupPreview, CleanupReport, SessionSearchHit, SessionSearchQuery,
};
pub use transcript::trim_transcript_json;

pub const FORMAT_VERSION: u32 = 1;
pub const SESSIONS_DIRECTORY: &str = "agent-sessions";
pub(crate) const METADATA_FILE: &str = "session.json";
pub(crate) const MANIFEST_FILE: &str = "manifest.json";
pub(crate) const SNAPSHOT_DIRECTORY: &str = "snapshot";
pub(crate) const TRANSCRIPT_FILE: &str = "transcript.json";
pub(crate) const MAX_TRANSCRIPT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TITLE_CHARS: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// 快照仍在建立；不可审阅、不可启动。
    Preparing,
    /// 快照完整；等待 exec。
    Ready,
    /// Agent 进程已启动。
    Running,
    /// Agent 已退出，`exit_code` 记录结果。
    Exited,
    /// 应用重启后发现记录仍是运行中。
    Interrupted,
    /// 启动在 exec 前被标签、库或退出取消。
    Cancelled,
    /// 配置、快照或 exec 失败。
    Failed,
}

impl SessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Ready => "ready",
            Self::Running => "running",
            Self::Exited => "exited",
            Self::Interrupted => "interrupted",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "preparing" => Self::Preparing,
            "ready" => Self::Ready,
            "running" => Self::Running,
            "exited" => Self::Exited,
            "interrupted" => Self::Interrupted,
            "cancelled" => Self::Cancelled,
            "failed" => Self::Failed,
            _ => return None,
        })
    }

    /// 只有 `ready`、`running`、`interrupted`、`exited` 代表快照完整可用。
    pub fn usable(self) -> bool {
        matches!(
            self,
            Self::Ready | Self::Running | Self::Interrupted | Self::Exited
        )
    }

    /// 终态不再接受 running 或其它终态写入。
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Exited | Self::Interrupted | Self::Cancelled | Self::Failed
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SnapshotStats {
    pub entries: u64,
    pub files: u64,
    pub directories: u64,
    pub symlinks: u64,
    pub bytes: u64,
    pub cloned: u64,
    pub copied: u64,
    pub elapsed_ms: u64,
    pub method: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionRecord {
    pub format: u32,
    pub id: String,
    pub vault: String,
    pub created_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<i64>,
    pub state: SessionState,
    pub snapshot: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<SnapshotStats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at_ms: Option<i64>,
}

fn canonicalize_allow_missing(path: &Path) -> io::Result<PathBuf> {
    use std::ffi::OsString;
    use std::path::Component;
    enum OwnedComponent {
        Normal(OsString),
        CurDir,
        ParentDir,
    }
    if let Ok(resolved) = fs::canonicalize(path) {
        return Ok(resolved);
    }
    let abs = std::path::absolute(path)?;
    let mut missing = Vec::new();
    let mut current = abs;
    loop {
        match fs::canonicalize(&current) {
            Ok(mut resolved) => {
                for comp in missing.into_iter().rev() {
                    match comp {
                        OwnedComponent::Normal(name) => resolved.push(name),
                        OwnedComponent::CurDir => {}
                        OwnedComponent::ParentDir => {
                            resolved.pop();
                        }
                    }
                }
                return Ok(resolved);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let comp = current.components().next_back().ok_or(err)?;
                match comp {
                    Component::Normal(name) => {
                        missing.push(OwnedComponent::Normal(name.to_os_string()));
                    }
                    Component::CurDir => missing.push(OwnedComponent::CurDir),
                    Component::ParentDir => missing.push(OwnedComponent::ParentDir),
                    _ => return Err(io::Error::new(io::ErrorKind::NotFound, "not found")),
                }
                current = current
                    .parent()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not found"))?
                    .to_path_buf();
            }
            Err(err) => return Err(err),
        }
    }
}

pub struct HistoryStore {
    data: PathBuf,
}

impl HistoryStore {
    pub fn new(data: impl Into<PathBuf>) -> Self {
        Self { data: data.into() }
    }

    pub fn data_root(&self) -> &Path {
        &self.data
    }

    pub fn sessions_directory(&self) -> PathBuf {
        self.data.join(SESSIONS_DIRECTORY)
    }

    pub fn session_directory(&self, id: &str) -> io::Result<PathBuf> {
        if !valid_id(id) {
            return Err(io::Error::other("history.invalid_session"));
        }
        Ok(self.sessions_directory().join(id))
    }

    pub fn snapshot_directory(&self, id: &str) -> io::Result<PathBuf> {
        Ok(self.session_directory(id)?.join(SNAPSHOT_DIRECTORY))
    }

    pub fn manifest_path(&self, id: &str) -> io::Result<PathBuf> {
        Ok(self.session_directory(id)?.join(MANIFEST_FILE))
    }

    /// 建立独立会话目录，完成完整快照后才发布 `ready`。
    ///
    /// `cancel` 在每个条目处理前检查；取消时快照作废并标记 `cancelled`，
    /// 迟到的完成结果不会变成可启动会话。
    pub fn begin(&self, vault: &Path, cancel: Option<&AtomicBool>) -> io::Result<SessionRecord> {
        let vault = fs::canonicalize(vault)?;
        let sessions = self.sessions_directory();
        let sessions_canon = canonicalize_allow_missing(&sessions)?;
        if sessions_canon.starts_with(&vault) || vault.starts_with(&sessions_canon) {
            return Err(io::Error::other("history.invalid_session"));
        }
        fs::create_dir_all(&sessions)?;
        let sessions_real = fs::canonicalize(&sessions)?;
        if sessions_real.starts_with(&vault) || vault.starts_with(&sessions_real) {
            return Err(io::Error::other("history.invalid_session"));
        }
        let sessions_dir = open_session_root(&sessions)?;
        sessions_dir.set_permissions(fs::Permissions::from_mode(0o700))?;
        let id = new_session_id()?;
        let directory = self.session_directory(&id)?;
        fs::DirBuilder::new().mode(0o700).create(&directory)?;
        let (_dir_path, lock_fd) = self.open_session_dir(&id, Some(&vault))?;
        lock_exclusive(&lock_fd)?;
        let mut record = SessionRecord {
            format: FORMAT_VERSION,
            id: id.clone(),
            vault: vault.to_string_lossy().into_owned(),
            created_at_ms: now_ms(),
            started_at_ms: None,
            ended_at_ms: None,
            state: SessionState::Preparing,
            snapshot: SNAPSHOT_DIRECTORY.into(),
            stats: None,
            exit_code: None,
            error: None,
            adapter: None,
            external_session_id: None,
            profile_id: None,
            title: None,
            updated_at_ms: None,
        };
        self.write_record(&record)?;
        let started = Instant::now();
        let result = snapshot::create(
            &vault,
            &directory.join(SNAPSHOT_DIRECTORY),
            &directory.join(MANIFEST_FILE),
            cancel,
        );
        match result {
            Ok((stats, _manifest)) => {
                record.state = SessionState::Ready;
                record.stats = Some(SnapshotStats {
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    ..stats
                });
                if let Err(error) = self.write_record(&record) {
                    // ready 发布失败也必须留下不可用的 failed，不能停在 preparing。
                    self.record_failure(&record, &error, started);
                    return Err(error);
                }
                Ok(record)
            }
            Err(error) => {
                self.record_failure(&record, &error, started);
                Err(error)
            }
        }
    }

    /// 尽力把未发布的半成品写成不可用终态；写盘本身失败时保留原始错误。
    fn record_failure(&self, record: &SessionRecord, error: &io::Error, started: Instant) {
        let mut failed = record.clone();
        failed.state = if error.kind() == io::ErrorKind::Interrupted {
            SessionState::Cancelled
        } else {
            SessionState::Failed
        };
        failed.ended_at_ms = Some(now_ms());
        failed.error = Some(error.to_string());
        failed.stats = Some(SnapshotStats {
            elapsed_ms: started.elapsed().as_millis() as u64,
            ..SnapshotStats::default()
        });
        if let Err(write_error) = self.write_record(&failed) {
            eprintln!("Hortus：写入失败会话元数据失败：{write_error}");
        }
    }

    pub fn record(&self, id: &str) -> io::Result<SessionRecord> {
        let (directory, _fd) = self.open_session_dir(id, None)?;
        read_record(&directory.join(METADATA_FILE))
    }

    /// 只有完整快照发布出的 `ready` 才能进入 `running`；迟到的 running 不改终态。
    pub fn mark_running(&self, id: &str) -> io::Result<SessionRecord> {
        self.update(id, |record| match record.state {
            SessionState::Running => Ok(false),
            SessionState::Ready => {
                record.state = SessionState::Running;
                record.started_at_ms = Some(now_ms());
                Ok(true)
            }
            _ => Err(io::Error::other("history.invalid_state_transition")),
        })
    }

    /// Bind a protocol session only after its local snapshot is usable.
    pub fn bind_external_session(
        &self,
        id: &str,
        adapter: &str,
        external_session_id: &str,
    ) -> io::Result<SessionRecord> {
        self.bind_external_session_meta(id, adapter, external_session_id, None, None)
    }

    pub fn bind_external_session_meta(
        &self,
        id: &str,
        adapter: &str,
        external_session_id: &str,
        profile_id: Option<&str>,
        title: Option<&str>,
    ) -> io::Result<SessionRecord> {
        if adapter.trim().is_empty() || external_session_id.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "history.invalid_binding",
            ));
        }
        self.update(id, |record| {
            if !matches!(record.state, SessionState::Ready | SessionState::Running)
                || !self.snapshot_complete(record)
            {
                return Err(io::Error::other("history.session_not_bindable"));
            }
            record.adapter = Some(adapter.to_owned());
            record.external_session_id = Some(external_session_id.to_owned());
            if let Some(profile_id) = profile_id {
                record.profile_id = Some(profile_id.to_owned());
            }
            if let Some(title) = title {
                record.title = Some(bounded_title(title));
            }
            record.updated_at_ms = Some(now_ms());
            Ok(true)
        })
    }

    /// Resume against the original snapshot so review still compares against the same baseline.
    pub fn resume_session(&self, id: &str) -> io::Result<SessionRecord> {
        self.update(id, |record| {
            if !record.state.usable() || !self.snapshot_complete(record) {
                return Err(io::Error::other("history.incomplete_session"));
            }
            record.state = SessionState::Running;
            record.started_at_ms.get_or_insert_with(now_ms);
            record.ended_at_ms = None;
            record.exit_code = None;
            record.updated_at_ms = Some(now_ms());
            Ok(true)
        })
    }

    pub fn update_session_title(&self, id: &str, title: &str) -> io::Result<SessionRecord> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "history.invalid_title",
            ));
        }
        let normalized = bounded_title(trimmed);
        self.update(id, |record| {
            record.title = Some(normalized);
            record.updated_at_ms = Some(now_ms());
            Ok(true)
        })
    }

    /// Save JSON built from the rendered conversation timeline.
    /// Callers supply normalized entries without environment variables or wire frames.
    pub fn save_transcript(&self, id: &str, json: &str) -> io::Result<()> {
        let path = self.transcript_path(id)?;
        validate_transcript(json)?;
        self.write_transcript(id, &path, json)
    }

    /// Save the most recent conversation entries within the shared size limit.
    pub fn save_transcript_bounded(&self, id: &str, json: &str) -> io::Result<bool> {
        let path = self.transcript_path(id)?;
        let (json, truncated) = trim_transcript_json(json, MAX_TRANSCRIPT_BYTES as usize)?;
        self.write_transcript(id, &path, &json)?;
        Ok(truncated)
    }

    fn write_transcript(&self, id: &str, path: &Path, json: &str) -> io::Result<()> {
        let (directory, lock_fd) = self.open_session_dir(id, None)?;
        lock_exclusive(&lock_fd)?;
        let record = read_record(&directory.join(METADATA_FILE))?;
        self.ensure_dir_outside_vault(&directory, Path::new(&record.vault))?;
        atomic_write(path, json.as_bytes())
    }

    pub fn load_transcript(&self, id: &str) -> io::Result<Option<String>> {
        let path = self.transcript_path(id)?;
        let file = match digest::open_read(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
                return Err(io::Error::other("history.invalid_transcript"));
            }
            Err(error) => return Err(error),
        };
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::other("history.invalid_transcript"));
        }
        if metadata.len() > MAX_TRANSCRIPT_BYTES {
            return Err(io::Error::other("history.transcript_too_large"));
        }
        let mut json = String::new();
        file.take(MAX_TRANSCRIPT_BYTES + 1)
            .read_to_string(&mut json)?;
        validate_transcript(&json)?;
        Ok(Some(json))
    }

    pub fn has_transcript(&self, id: &str) -> bool {
        self.transcript_path(id)
            .and_then(fs::symlink_metadata)
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= MAX_TRANSCRIPT_BYTES)
    }

    fn transcript_path(&self, id: &str) -> io::Result<PathBuf> {
        let (directory, _fd) = self.open_session_dir(id, None)?;
        Ok(directory.join(TRANSCRIPT_FILE))
    }

    /// 终态单调：已经退出、中断、取消或失败的会话不再接受新的终态或 running。
    pub fn finish(
        &self,
        id: &str,
        state: SessionState,
        exit_code: Option<i32>,
    ) -> io::Result<SessionRecord> {
        self.update(id, |record| {
            if record.state.is_terminal() {
                return Ok(false);
            }
            record.state = state;
            record.exit_code = exit_code;
            record.ended_at_ms = Some(now_ms());
            if record.updated_at_ms.is_some() {
                record.updated_at_ms = record.ended_at_ms;
            }
            Ok(true)
        })
    }

    /// 应用重启后：只有完整且正在运行的会话转为中断。
    /// 准备中或缺少完整清单/统计的记录转为不可用的 failed。
    pub fn recover(&self) -> io::Result<u64> {
        let mut recovered = 0;
        for record in self.list(None)? {
            if record.state.is_terminal() {
                continue;
            }
            self.update(&record.id, |record| {
                match record.state {
                    SessionState::Running if self.snapshot_complete(record) => {
                        record.state = SessionState::Interrupted;
                        recovered += 1;
                    }
                    SessionState::Ready if self.snapshot_complete(record) => return Ok(false),
                    SessionState::Preparing | SessionState::Running | SessionState::Ready => {
                        record.state = SessionState::Failed;
                        record.error = Some("history.incomplete_session".into());
                    }
                    _ => return Ok(false),
                }
                record.ended_at_ms = Some(now_ms());
                if record.updated_at_ms.is_some() {
                    record.updated_at_ms = record.ended_at_ms;
                }
                Ok(true)
            })?;
        }
        Ok(recovered)
    }

    /// 完整快照必须同时具备统计、快照目录与条目数一致的清单（可响应取消令牌）。
    pub(crate) fn snapshot_complete_cancellable(
        &self,
        record: &SessionRecord,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<bool> {
        review::check_cancel(cancel)?;
        if record.stats.is_none() {
            return Ok(false);
        }
        match self.load_snapshot(record, cancel, true) {
            Ok(_) => Ok(true),
            Err(error) if error.to_string() == "history.cancelled" => Err(error),
            Err(_) => Ok(false),
        }
    }

    /// 完整快照必须同时具备统计、快照目录与条目数一致的清单。
    pub(crate) fn snapshot_complete(&self, record: &SessionRecord) -> bool {
        self.snapshot_complete_cancellable(record, None)
            .unwrap_or(false)
    }

    /// 按创建时间倒序列出会话；可按规范化库根筛选。
    pub fn list(&self, vault: Option<&str>) -> io::Result<Vec<SessionRecord>> {
        let directory = self.sessions_directory();
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut records = Vec::new();
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let record = match read_record(&path.join(METADATA_FILE)) {
                Ok(record) => record,
                // 别的进程可能正在创建或替换元数据；跳过无法解析的目录。
                Err(_) => continue,
            };
            if vault.is_some_and(|vault| record.vault != vault) {
                continue;
            }
            records.push(record);
        }
        records.sort_by(|a, b| {
            b.created_at_ms
                .cmp(&a.created_at_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(records)
    }

    pub fn list_recoverable(&self, vault: Option<&str>) -> io::Result<Vec<SessionRecord>> {
        let mut candidates: Vec<_> = self
            .list(vault)?
            .into_iter()
            .filter(|record| record.state.usable() && record.external_session_id.is_some())
            .map(|record| (self.has_transcript(&record.id), record))
            .collect();
        candidates
            .sort_by(|(has_a, a), (has_b, b)| has_b.cmp(has_a).then_with(|| activity_order(a, b)));
        let mut seen = BTreeSet::new();
        let mut records: Vec<_> = candidates
            .into_iter()
            .map(|(_, record)| record)
            .filter(|record| {
                seen.insert((record.adapter.clone(), record.external_session_id.clone()))
            })
            .collect();
        records.sort_by(activity_order);
        Ok(records)
    }

    fn update(
        &self,
        id: &str,
        change: impl FnOnce(&mut SessionRecord) -> io::Result<bool>,
    ) -> io::Result<SessionRecord> {
        // Lock the real (non-symlink) session directory so independent stores serialize safely.
        let (directory, lock_fd) = self.open_session_dir(id, None)?;
        lock_exclusive(&lock_fd)?;
        let mut record = read_record(&directory.join(METADATA_FILE))?;
        self.ensure_dir_outside_vault(&directory, Path::new(&record.vault))?;
        if change(&mut record)? {
            self.write_record(&record)?;
        }
        Ok(record)
    }

    fn write_record(&self, record: &SessionRecord) -> io::Result<()> {
        let (directory, _fd) = self.open_session_dir(&record.id, Some(Path::new(&record.vault)))?;
        let data = serde_json::to_vec_pretty(record).map_err(io::Error::other)?;
        atomic_write(&directory.join(METADATA_FILE), &data)
    }

    pub(crate) fn open_session_dir(
        &self,
        id: &str,
        vault: Option<&Path>,
    ) -> io::Result<(PathBuf, fs::File)> {
        let sessions = self.sessions_directory();
        let _root_fd = open_session_root(&sessions)?;
        let directory = self.session_directory(id)?;
        if directory.parent() != Some(sessions.as_path()) {
            return Err(io::Error::other("history.invalid_session"));
        }
        let meta = match fs::symlink_metadata(&directory) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(error),
            Err(error) => return Err(error),
        };
        if !meta.file_type().is_dir() || meta.file_type().is_symlink() {
            return Err(io::Error::other("history.invalid_session"));
        }
        let fd = open_session_root(&directory)?;
        if let Some(vault) = vault {
            self.ensure_dir_outside_vault(&directory, vault)?;
        }
        Ok((directory, fd))
    }

    fn ensure_dir_outside_vault(&self, directory: &Path, vault: &Path) -> io::Result<()> {
        let resolved_dir = fs::canonicalize(directory)?;
        let resolved_vault = fs::canonicalize(vault).unwrap_or_else(|_| vault.to_path_buf());
        if resolved_dir.starts_with(&resolved_vault) {
            return Err(io::Error::other("history.transcript_in_vault"));
        }
        Ok(())
    }
}

fn open_session_root(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(file) => Ok(file),
        Err(error) if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) => {
            Err(io::Error::other("history.invalid_session"))
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn lock_exclusive(file: &fs::File) -> io::Result<()> {
    #[cfg(target_os = "android")]
    {
        use std::os::fd::AsRawFd;

        // Android exposes flock even where Rust's File::lock returns Unsupported.
        loop {
            // The borrowed File keeps the descriptor open for the call.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    file.lock()
}

pub(crate) fn activity_order(a: &SessionRecord, b: &SessionRecord) -> std::cmp::Ordering {
    let active_at = |record: &SessionRecord| {
        record
            .updated_at_ms
            .or(record.ended_at_ms)
            .or(record.started_at_ms)
            .unwrap_or(record.created_at_ms)
    };
    active_at(b)
        .cmp(&active_at(a))
        .then_with(|| a.id.cmp(&b.id))
}

fn bounded_title(title: &str) -> String {
    title.chars().take(MAX_TITLE_CHARS).collect()
}

fn validate_transcript(json: &str) -> io::Result<()> {
    if json.len() as u64 > MAX_TRANSCRIPT_BYTES {
        return Err(io::Error::other("history.transcript_too_large"));
    }
    serde_json::from_str::<serde::de::IgnoredAny>(json)
        .map(|_| ())
        .map_err(|_| io::Error::other("history.invalid_transcript"))
}

fn read_record(path: &Path) -> io::Result<SessionRecord> {
    let mut data = String::new();
    match digest::open_read(path) {
        Ok(mut file) => {
            if !file.metadata()?.is_file() {
                return Err(io::Error::other("history.invalid_metadata"));
            }
            file.read_to_string(&mut data)?;
        }
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            return Err(io::Error::other("history.invalid_session"));
        }
        Err(error) => return Err(error),
    }
    serde_json::from_str(&data).map_err(|_| io::Error::other("history.invalid_metadata"))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// 读取系统随机源生成 UUID v4；不引入额外依赖。
fn new_session_id() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    let mut source = fs::File::open("/dev/urandom")?;
    io::Read::read_exact(&mut source, &mut bytes)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

/// 单元测试用故障注入；只在测试构建存在。
#[cfg(test)]
type WritePredicate = fn(&Path) -> bool;
#[cfg(test)]
pub(crate) static TEST_FAIL_WRITE: std::sync::Mutex<Option<WritePredicate>> =
    std::sync::Mutex::new(None);

/// 故障注入钩子与快照钩子都是进程级全局；使用它们的测试必须串行。
#[cfg(test)]
pub(crate) static TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 元数据与清单共用原子写入：同目录临时文件、fsync、替换、目录 fsync。
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(test)]
    if let Some(predicate) = *TEST_FAIL_WRITE.lock().unwrap()
        && predicate(path)
    {
        return Err(io::Error::other("history.test_write_failed"));
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("history.path_invalid"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(io::Error::other)?;
    fs::File::open(parent)?.sync_all()
}

/// 供自检使用的取消标志；不参与生产状态。
pub struct Cancellation(AtomicBool);

impl Cancellation {
    pub fn new() -> Self {
        Self(AtomicBool::new(false))
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn flag(&self) -> &AtomicBool {
        &self.0
    }
}

impl Default for Cancellation {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn exclusive_history_directory_lock_blocks_an_independent_descriptor_until_closed() {
        use std::{fs::File, io, os::fd::AsRawFd};

        let dir = tempfile::tempdir().unwrap();
        let owner = File::open(dir.path()).unwrap();
        let competitor = File::open(dir.path()).unwrap();
        let try_lock = || {
            // Both Files keep their descriptors open for the calls.
            let result =
                unsafe { libc::flock(competitor.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if result == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        };
        super::lock_exclusive(&owner).unwrap();
        assert_eq!(try_lock().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        drop(owner);
        try_lock().unwrap();
    }

    #[test]
    fn external_binding_preserves_legacy_records_and_rejects_terminal_or_unusable_sessions() {
        let _serial = TEST_SERIAL.lock().unwrap();
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("vault")).unwrap();
        let store = HistoryStore::new(root.path().join("data"));
        let session = store.begin(&root.path().join("vault"), None).unwrap();
        let path = store
            .session_directory(&session.id)
            .unwrap()
            .join("session.json");
        let legacy = fs::read_to_string(&path).unwrap();
        assert!(!legacy.contains("external_session_id"));
        assert!(!legacy.contains("adapter"));
        assert_eq!(store.record(&session.id).unwrap().adapter, None);
        assert_eq!(store.record(&session.id).unwrap().external_session_id, None);

        for (adapter, id) in [(" ", "external"), ("acp", "\t")] {
            assert_eq!(
                store
                    .bind_external_session(&session.id, adapter, id)
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::InvalidInput
            );
        }
        let bound = store
            .bind_external_session(&session.id, "acp", "external-1")
            .unwrap();
        assert_eq!(bound.adapter.as_deref(), Some("acp"));
        assert_eq!(bound.external_session_id.as_deref(), Some("external-1"));
        assert_eq!(store.record(&session.id).unwrap(), bound);
        store.mark_running(&session.id).unwrap();
        let running = store
            .bind_external_session(&session.id, "codex", "external-2")
            .unwrap();
        assert_eq!(running.state, SessionState::Running);
        store
            .finish(&session.id, SessionState::Exited, Some(0))
            .unwrap();
        let terminal = fs::read(&path).unwrap();
        assert!(
            store
                .bind_external_session(&session.id, "acp", "external-3")
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), terminal);

        let incomplete = store.begin(&root.path().join("vault"), None).unwrap();
        fs::remove_file(store.manifest_path(&incomplete.id).unwrap()).unwrap();
        assert!(
            store
                .bind_external_session(&incomplete.id, "acp", "external-4")
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_session_directory_pointing_into_vault_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let vault = root.path().join("vault");
        let data = root.path().join("data");
        fs::create_dir(&vault).unwrap();
        let store = HistoryStore::new(&data);
        let session = store.begin(&vault, None).unwrap();
        let dir = store.session_directory(&session.id).unwrap();
        let vault_target = vault.join("hijack");
        fs::create_dir(&vault_target).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink(&vault_target, &dir).unwrap();

        assert!(store.record(&session.id).is_err());
        assert!(
            store
                .save_transcript(&session.id, r#"{"items":[]}"#)
                .is_err()
        );
        assert!(
            store
                .finish(&session.id, SessionState::Exited, Some(0))
                .is_err()
        );
        assert!(store.delete_session(&session.id).is_err());
        assert!(!vault_target.join(METADATA_FILE).exists());
        assert!(!vault_target.join(TRANSCRIPT_FILE).exists());
    }

    use super::*;
    use std::ffi::OsStr;
    use std::sync::atomic::AtomicUsize;

    static METADATA_WRITES: AtomicUsize = AtomicUsize::new(0);

    fn fail_second_metadata(path: &Path) -> bool {
        if path.file_name() == Some(OsStr::new(METADATA_FILE)) {
            METADATA_WRITES.fetch_add(1, Ordering::SeqCst) == 1
        } else {
            false
        }
    }

    fn fixture() -> (tempfile::TempDir, std::path::PathBuf) {
        let root = tempfile::TempDir::new().unwrap();
        let vault = root.path().join("vault");
        fs::create_dir(&vault).unwrap();
        fs::write(vault.join("note.md"), "# Note\n").unwrap();
        (root, vault)
    }

    #[test]
    fn publish_failures_leave_only_unusable_records() {
        let _serial = crate::TEST_SERIAL
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let (root, vault) = fixture();
        let store = HistoryStore::new(root.path().join("data-manifest"));
        *TEST_FAIL_WRITE.lock().unwrap() =
            Some(|path| path.file_name() == Some(OsStr::new(MANIFEST_FILE)));
        let error = store.begin(&vault, None).unwrap_err();
        *TEST_FAIL_WRITE.lock().unwrap() = None;
        assert_eq!(error.to_string(), "history.test_write_failed");
        let sessions = store.list(None).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].state, SessionState::Failed);
        assert!(
            sessions[0]
                .error
                .as_deref()
                .unwrap()
                .contains("test_write_failed")
        );
        assert!(!sessions[0].state.usable());

        // ready 元数据发布失败：第二次 session.json 写入失败，第三次尽力写 failed 成功。
        let (root, vault) = fixture();
        let store = HistoryStore::new(root.path().join("data-ready"));
        METADATA_WRITES.store(0, Ordering::SeqCst);
        *TEST_FAIL_WRITE.lock().unwrap() = Some(fail_second_metadata);
        let error = store.begin(&vault, None).unwrap_err();
        *TEST_FAIL_WRITE.lock().unwrap() = None;
        assert_eq!(error.to_string(), "history.test_write_failed");
        let sessions = store.list(None).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].state, SessionState::Failed);
        assert!(!sessions[0].state.usable());
    }

    #[test]
    fn begin_rejects_overlapping_sessions_and_vault_without_chmod() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let sessions = data.join("agent-sessions");
        let nested = sessions.join("vault");
        fs::create_dir_all(&nested).unwrap();
        fs::set_permissions(&sessions, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&nested, fs::Permissions::from_mode(0o755)).unwrap();

        let store = HistoryStore::new(&data);
        let err_same = store.begin(&sessions, None).unwrap_err();
        assert_eq!(err_same.to_string(), "history.invalid_session");
        let err_nested = store.begin(&nested, None).unwrap_err();
        assert_eq!(err_nested.to_string(), "history.invalid_session");
        let err_parent = store.begin(&data, None).unwrap_err();
        assert_eq!(err_parent.to_string(), "history.invalid_session");

        let sessions_mode = fs::metadata(&sessions).unwrap().permissions().mode() & 0o777;
        let nested_mode = fs::metadata(&nested).unwrap().permissions().mode() & 0o777;
        assert_eq!(sessions_mode, 0o755);
        assert_eq!(nested_mode, 0o755);
        assert_eq!(fs::read_dir(&sessions).unwrap().count(), 1);
    }
}
