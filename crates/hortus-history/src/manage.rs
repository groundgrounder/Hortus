//! 会话历史搜索、筛选、空间统计与批量清理。
//!
//! 检索完全在纯 Rust 中执行，兼容 macOS Swift `Codable` 与 Linux `serde_json`
//! 两种 `transcript.json` 格式，仅提取用户与助手对话正文，不误匹配 JSON 键名；
//! 遇到损坏、符号链接或超过 8 MiB 的转录文件安全跳过，绝不中断检索。
use crate::review::check_cancel;
use crate::transcript::extract_conversation_texts;
use crate::{
    HistoryStore, MANIFEST_FILE, MAX_TRANSCRIPT_BYTES, METADATA_FILE, SNAPSHOT_DIRECTORY,
    SessionRecord, SessionState, TRANSCRIPT_FILE, activity_order,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;

const SNIPPET_BEFORE_CHARS: usize = 24;
const SNIPPET_MAX_CHARS: usize = 96;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSearchQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<String>,
    #[serde(default)]
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<String>,
    #[serde(default)]
    pub states: Vec<SessionState>,
    #[serde(default)]
    pub only_recoverable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionSearchHit {
    pub record: SessionRecord,
    pub has_transcript: bool,
    pub has_usable_snapshot: bool,
    pub disk_bytes: u64,
    pub matched_in_title: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_snippet: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupPreview {
    pub session_ids: Vec<String>,
    pub session_count: u64,
    pub snapshot_session_count: u64,
    pub estimated_reclaim_bytes: u64,
    pub skipped_active_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupFailure {
    pub id: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupReport {
    pub deleted_ids: Vec<String>,
    pub skipped_active_ids: Vec<String>,
    pub failed: Vec<CleanupFailure>,
    pub reclaimed_bytes: u64,
}

impl HistoryStore {
    /// 纯 Rust 检索与筛选历史会话。
    ///
    /// - 支持按 `vault`、`query`（空白分词全匹配、Unicode 大小写不敏感）、`adapter`、
    ///   `states`、`only_recoverable` 与 `limit` 组合检索；
    /// - 标题命中排序优先于对话正文命中，同级按最近活跃时间倒序。
    pub fn search_sessions(
        &self,
        query: &SessionSearchQuery,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<Vec<SessionSearchHit>> {
        check_cancel(cancel)?;
        let normalized_vault = query.vault.as_deref().map(normalize_vault_filter);
        let records = self.list(normalized_vault.as_deref())?;
        let adapter_filter = query
            .adapter
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_lowercase);
        let terms: Vec<String> = query
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();

        let mut hits = Vec::new();
        for record in records {
            check_cancel(cancel)?;
            if query.only_recoverable && !is_recoverable_record(&record) {
                continue;
            }
            if let Some(ref wanted_adapter) = adapter_filter {
                let Some(record_adapter) = record.adapter.as_deref() else {
                    continue;
                };
                if record_adapter.trim().to_lowercase() != *wanted_adapter {
                    continue;
                }
            }
            if !query.states.is_empty() && !query.states.contains(&record.state) {
                continue;
            }

            let has_transcript = self.has_transcript(&record.id);
            let (matched_in_title, matched_snippet) = if terms.is_empty() {
                (false, None)
            } else {
                let title = record.title.as_deref().unwrap_or("");
                let title_lower = title.to_lowercase();
                if terms.iter().all(|term| title_lower.contains(term)) {
                    (true, None)
                } else {
                    let Some(messages) = self.read_transcript_texts_safe(&record.id) else {
                        continue;
                    };
                    let Some(snippet) = match_and_extract_snippet(&title_lower, &messages, &terms)
                    else {
                        continue;
                    };
                    (false, snippet)
                }
            };

            let has_usable_snapshot = self.has_usable_snapshot(&record);
            let disk_bytes = self.session_disk_bytes(&record, cancel)?;
            hits.push(SessionSearchHit {
                record,
                has_transcript,
                has_usable_snapshot,
                disk_bytes,
                matched_in_title,
                matched_snippet,
            });
        }

        hits.sort_by(|a, b| {
            if !terms.is_empty() {
                b.matched_in_title
                    .cmp(&a.matched_in_title)
                    .then_with(|| activity_order(&a.record, &b.record))
            } else {
                activity_order(&a.record, &b.record)
            }
        });
        if let Some(limit) = query.limit {
            hits.truncate(limit);
        }
        Ok(hits)
    }

    /// 只读统计符合条件的已结束终态会话（`Exited` / `Interrupted` / `Cancelled` / `Failed`），
    /// 排除 `exclude_ids`，同时汇报含可用快照会话数、预计回收字节数与活动会话数。
    pub fn preview_cleanup_ended(
        &self,
        vault: Option<&str>,
        exclude_ids: &[String],
    ) -> io::Result<CleanupPreview> {
        let normalized_vault = vault.map(normalize_vault_filter);
        let excluded: BTreeSet<&str> = exclude_ids.iter().map(String::as_str).collect();
        let records = self.list(normalized_vault.as_deref())?;
        let mut preview = CleanupPreview::default();

        for record in records {
            if matches!(
                record.state,
                SessionState::Preparing | SessionState::Running
            ) {
                preview.skipped_active_count += 1;
                continue;
            }
            if !record.state.is_terminal() || excluded.contains(record.id.as_str()) {
                continue;
            }
            preview.session_count += 1;
            if self.has_usable_snapshot(&record) {
                preview.snapshot_session_count += 1;
            }
            preview.estimated_reclaim_bytes = preview
                .estimated_reclaim_bytes
                .saturating_add(self.session_disk_bytes(&record, None)?);
            preview.session_ids.push(record.id);
        }

        Ok(preview)
    }

    /// 批量清理已结束会话；运行中或准备中的会话强制跳过并记入 `skipped_active_ids`。
    ///
    /// 当 `session_ids` 为 `None` 时清理指定 `vault` 下全部非排除终态会话；
    /// 当 `session_ids` 为 `Some(ids)` 时仅针对指定集合逐项复核并清理。
    pub fn cleanup_ended_sessions(
        &self,
        vault: Option<&str>,
        session_ids: Option<&[String]>,
        exclude_ids: &[String],
    ) -> io::Result<CleanupReport> {
        let normalized_vault = vault.map(normalize_vault_filter);
        let excluded: BTreeSet<&str> = exclude_ids.iter().map(String::as_str).collect();
        let mut report = CleanupReport::default();

        let candidates: Vec<String> = match session_ids {
            Some(ids) => {
                let mut seen = BTreeSet::new();
                ids.iter()
                    .filter(|id| seen.insert(id.as_str()))
                    .cloned()
                    .collect()
            }
            None => self
                .list(normalized_vault.as_deref())?
                .into_iter()
                .map(|record| record.id)
                .collect(),
        };

        for id in candidates {
            if excluded.contains(id.as_str()) {
                continue;
            }
            let record = match self.record(&id) {
                Ok(record) => record,
                Err(error) => {
                    if session_ids.is_some() {
                        report.failed.push(CleanupFailure {
                            id,
                            reason: error_reason(&error),
                        });
                    }
                    continue;
                }
            };
            if let Some(ref wanted_vault) = normalized_vault
                && record.vault != *wanted_vault
            {
                if session_ids.is_some() {
                    report.failed.push(CleanupFailure {
                        id,
                        reason: "history.invalid_session".into(),
                    });
                }
                continue;
            }
            if matches!(
                record.state,
                SessionState::Preparing | SessionState::Running
            ) {
                report.skipped_active_ids.push(id);
                continue;
            }
            if !record.state.is_terminal() {
                continue;
            }
            match self.delete_session_with_stats(&id) {
                Ok(reclaimed) => {
                    report.deleted_ids.push(id);
                    report.reclaimed_bytes = report.reclaimed_bytes.saturating_add(reclaimed);
                }
                Err(error) if error.to_string() == "history.session_active" => {
                    report.skipped_active_ids.push(id);
                }
                Err(error) => {
                    report.failed.push(CleanupFailure {
                        id,
                        reason: error_reason(&error),
                    });
                }
            }
        }

        Ok(report)
    }

    pub(crate) fn has_usable_snapshot(&self, record: &SessionRecord) -> bool {
        if !record.state.usable() || record.stats.is_none() {
            return false;
        }
        let Ok(directory) = self.session_directory(&record.id) else {
            return false;
        };
        let snapshot = directory.join(SNAPSHOT_DIRECTORY);
        let manifest = directory.join(MANIFEST_FILE);
        let snapshot_ok = fs::symlink_metadata(&snapshot)
            .is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink());
        let manifest_ok = fs::symlink_metadata(&manifest)
            .is_ok_and(|meta| meta.is_file() && !meta.file_type().is_symlink());
        snapshot_ok && manifest_ok
    }

    fn session_disk_bytes(
        &self,
        record: &SessionRecord,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<u64> {
        let Ok(directory) = self.session_directory(&record.id) else {
            return Ok(0);
        };
        let mut total = 0u64;
        for name in [METADATA_FILE, MANIFEST_FILE, TRANSCRIPT_FILE] {
            if let Ok(meta) = fs::symlink_metadata(directory.join(name))
                && meta.is_file()
                && !meta.file_type().is_symlink()
            {
                total = total.saturating_add(meta.len());
            }
        }
        let snapshot = directory.join(SNAPSHOT_DIRECTORY);
        if let Ok(meta) = fs::symlink_metadata(&snapshot)
            && meta.is_dir()
            && !meta.file_type().is_symlink()
        {
            if let Some(stats) = record.stats.as_ref().filter(|_| record.state.usable()) {
                total = total.saturating_add(stats.bytes);
            } else {
                total = total.saturating_add(directory_disk_bytes_cancellable(&snapshot, cancel)?);
            }
        }
        Ok(total)
    }

    /// 安全读取 `transcript.json` 并提取对话正文；任何符号链接、超 8 MiB 或损坏 JSON
    /// 都静默返回 `None`，不中断其它会话检索。
    fn read_transcript_texts_safe(&self, id: &str) -> Option<Vec<String>> {
        let directory = self.session_directory(id).ok()?;
        let dir_meta = fs::symlink_metadata(&directory).ok()?;
        if !dir_meta.is_dir() || dir_meta.file_type().is_symlink() {
            return None;
        }
        let path = directory.join(TRANSCRIPT_FILE);
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_TRANSCRIPT_BYTES {
            return None;
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
            .ok()?;
        let opened_meta = file.metadata().ok()?;
        if !opened_meta.is_file() || opened_meta.len() > MAX_TRANSCRIPT_BYTES {
            return None;
        }
        let mut raw = Vec::new();
        file.take(MAX_TRANSCRIPT_BYTES + 1)
            .read_to_end(&mut raw)
            .ok()?;
        if raw.len() as u64 > MAX_TRANSCRIPT_BYTES {
            return None;
        }
        let json = String::from_utf8(raw).ok()?;
        extract_conversation_texts(&json)
    }
}

pub(crate) fn directory_disk_bytes(path: &Path) -> u64 {
    directory_disk_bytes_cancellable(path, None).unwrap_or(0)
}

fn directory_disk_bytes_cancellable(path: &Path, cancel: Option<&AtomicBool>) -> io::Result<u64> {
    check_cancel(cancel)?;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(0);
    };
    if meta.file_type().is_symlink() {
        return Ok(0);
    }
    if meta.is_file() {
        return Ok(meta.len());
    }
    if !meta.is_dir() {
        return Ok(0);
    }
    let mut total = 0u64;
    let Ok(entries) = fs::read_dir(path) else {
        return Ok(0);
    };
    for entry in entries.flatten() {
        check_cancel(cancel)?;
        total = total.saturating_add(directory_disk_bytes_cancellable(&entry.path(), cancel)?);
    }
    Ok(total)
}

fn normalize_vault_filter(vault: &str) -> String {
    fs::canonicalize(vault)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| vault.to_owned())
}

fn is_recoverable_record(record: &SessionRecord) -> bool {
    record.state.usable()
        && record
            .external_session_id
            .as_deref()
            .is_some_and(|id| !id.trim().is_empty())
}

fn error_reason(error: &io::Error) -> String {
    let text = error.to_string();
    if text.contains('.')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        text
    } else {
        match error.kind() {
            io::ErrorKind::NotFound => "history.session_missing".into(),
            io::ErrorKind::PermissionDenied => "io.permission_denied".into(),
            _ => "io.failure".into(),
        }
    }
}

/// 当标题与对话正文合起来命中全部查询词时，返回正文中最贴切的紧凑摘要。
fn match_and_extract_snippet(
    title_lower: &str,
    messages: &[String],
    terms: &[String],
) -> Option<Option<String>> {
    let mut remaining_for_body: Vec<&str> = terms
        .iter()
        .map(String::as_str)
        .filter(|term| !title_lower.contains(*term))
        .collect();
    if remaining_for_body.is_empty() {
        return Some(None);
    }

    let mut matched_terms = vec![false; terms.len()];
    for (idx, term) in terms.iter().enumerate() {
        if title_lower.contains(term) {
            matched_terms[idx] = true;
        }
    }

    let mut best_message: Option<(usize, usize, &str)> = None;
    for message in messages {
        let lower = message.to_lowercase();
        let mut hit_count = 0usize;
        let mut body_hit_count = 0usize;
        for (idx, term) in terms.iter().enumerate() {
            if lower.contains(term) {
                matched_terms[idx] = true;
                hit_count += 1;
                if remaining_for_body.contains(&term.as_str()) {
                    body_hit_count += 1;
                }
            }
        }
        if body_hit_count > 0 {
            let replace = match best_message {
                None => true,
                Some((best_body, best_total, _)) => {
                    body_hit_count > best_body
                        || (body_hit_count == best_body && hit_count > best_total)
                }
            };
            if replace {
                best_message = Some((body_hit_count, hit_count, message.as_str()));
            }
        }
    }

    if !matched_terms.iter().all(|hit| *hit) {
        return None;
    }

    // Prefer focusing the snippet around a term matched in the body.
    remaining_for_body.sort_unstable();
    remaining_for_body.dedup();
    let snippet = best_message
        .map(|(_, _, message)| build_utf8_safe_snippet(message, &remaining_for_body, terms));
    Some(snippet)
}

/// 严格按字符索引截取紧凑摘要，彻底规避 Unicode 大小写映射变长与 UTF-8 字节边界 panic。
fn build_utf8_safe_snippet(
    raw: &str,
    preferred_terms: &[&str],
    fallback_terms: &[String],
) -> String {
    let normalized = collapse_whitespace(raw);
    let orig_chars: Vec<char> = normalized.chars().collect();
    if orig_chars.is_empty() {
        return String::new();
    }

    let mut lower = String::with_capacity(normalized.len());
    let mut lower_byte_to_orig_char: Vec<usize> = Vec::with_capacity(normalized.len());
    for (orig_idx, &ch) in orig_chars.iter().enumerate() {
        for lc in ch.to_lowercase() {
            let start = lower.len();
            lower.push(lc);
            for _ in start..lower.len() {
                lower_byte_to_orig_char.push(orig_idx);
            }
        }
    }

    let anchor_byte = preferred_terms
        .iter()
        .filter_map(|term| lower.find(*term))
        .min()
        .or_else(|| {
            fallback_terms
                .iter()
                .filter_map(|term| lower.find(term.as_str()))
                .min()
        })
        .unwrap_or(0);
    let anchor_char = lower_byte_to_orig_char
        .get(anchor_byte)
        .copied()
        .unwrap_or(0);

    let start = anchor_char.saturating_sub(SNIPPET_BEFORE_CHARS);
    let end = (start + SNIPPET_MAX_CHARS).min(orig_chars.len());
    let adjusted_start = if end == orig_chars.len() {
        end.saturating_sub(SNIPPET_MAX_CHARS)
    } else {
        start
    };

    let mut out = String::new();
    if adjusted_start > 0 {
        out.push('…');
    }
    for &ch in &orig_chars[adjusted_start..end] {
        out.push(ch);
    }
    if end < orig_chars.len() {
        out.push('…');
    }
    out
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(512));
    let mut prev_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() && !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}
