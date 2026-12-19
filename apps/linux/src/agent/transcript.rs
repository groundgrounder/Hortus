// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 版本化本地对话记录（`version: 1`）、ACP 历史回放转换与单线程 FIFO 串行持久化队列：
//! 按 `local_session_id` 维护单调递增写版本号，统一串行化全部 `bind_agent_session_meta`、
//! `update_agent_session_title`、`mark_agent_session` 与 `save_agent_transcript` 落盘，
//! 彻底杜绝乱序覆写与后台线程泄漏。

use crate::core::NotifyQueue;
use crate::services::ui_prefs::{self, AgentChoices};
use hortus_agent::{ApprovalDisposition, ReplayedEntry, ReplayedEntryKind};
use hortus_ffi::WorkspaceCore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

pub const TRANSCRIPT_VERSION: u32 = 1;
const MAX_STEP_TEXT_CHARS: usize = 32_768;

static LIVE_AGENT_PERSISTENCE_THREADS: AtomicUsize = AtomicUsize::new(0);

struct PersistenceThreadGuard;

impl Drop for PersistenceThreadGuard {
    fn drop(&mut self) {
        LIVE_AGENT_PERSISTENCE_THREADS.fetch_sub(1, Ordering::Release);
    }
}

pub fn live_agent_persistence_threads() -> usize {
    LIVE_AGENT_PERSISTENCE_THREADS.load(Ordering::Acquire)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedTranscript {
    pub version: u32,
    #[serde(default)]
    pub truncated: bool,
    pub items: Vec<TranscriptEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TranscriptEntry {
    User {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        context_badges: Vec<String>,
    },
    TraceGroup {
        steps: Vec<TranscriptTraceStep>,
    },
    Approval {
        title: String,
        disposition: String,
    },
    Assistant {
        text: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        meta: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step_kind", rename_all = "snake_case")]
pub enum TranscriptTraceStep {
    Thought {
        text: String,
    },
    Tool {
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        output: String,
    },
}

pub fn sanitize_step_text(raw: &str) -> String {
    let mut out = String::new();
    for (count, ch) in raw.chars().enumerate() {
        if count >= MAX_STEP_TEXT_CHARS {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

pub fn disposition_to_str(disp: ApprovalDisposition) -> &'static str {
    match disp {
        ApprovalDisposition::Allowed => "allowed",
        ApprovalDisposition::Denied => "denied",
        ApprovalDisposition::Cancelled => "cancelled",
        ApprovalDisposition::Expired => "expired",
    }
}

pub fn disposition_from_str(raw: &str) -> ApprovalDisposition {
    match raw.trim().to_ascii_lowercase().as_str() {
        "allowed" => ApprovalDisposition::Allowed,
        "denied" => ApprovalDisposition::Denied,
        "expired" => ApprovalDisposition::Expired,
        _ => ApprovalDisposition::Cancelled,
    }
}

pub fn serialize_transcript(transcript: &PersistedTranscript) -> Option<String> {
    if transcript.version != TRANSCRIPT_VERSION || transcript.items.is_empty() {
        return None;
    }
    serde_json::to_string(transcript).ok()
}

pub fn parse_transcript(raw: &str) -> Option<PersistedTranscript> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: PersistedTranscript = serde_json::from_str(trimmed).ok()?;
    if parsed.version != TRANSCRIPT_VERSION || (parsed.items.is_empty() && !parsed.truncated) {
        return None;
    }
    Some(parsed)
}

/// 将 ACP `session/load` 回放条目转换为本地版本化对话记录结构。
pub fn transcript_from_replayed_entries(entries: &[ReplayedEntry]) -> PersistedTranscript {
    let mut items = Vec::new();
    let mut pending_steps: Vec<TranscriptTraceStep> = Vec::new();

    let flush_trace = |items: &mut Vec<TranscriptEntry>, steps: &mut Vec<TranscriptTraceStep>| {
        if !steps.is_empty() {
            items.push(TranscriptEntry::TraceGroup {
                steps: std::mem::take(steps),
            });
        }
    };

    for entry in entries {
        match entry.kind {
            ReplayedEntryKind::UserMessage => {
                let text = entry.text.as_deref().unwrap_or_default().trim();
                if text.is_empty() {
                    continue;
                }
                flush_trace(&mut items, &mut pending_steps);
                items.push(TranscriptEntry::User {
                    text: text.to_string(),
                    context_badges: Vec::new(),
                });
            }
            ReplayedEntryKind::AgentThought => {
                let text = entry.text.as_deref().unwrap_or_default();
                if text.trim().is_empty() {
                    continue;
                }
                pending_steps.push(TranscriptTraceStep::Thought {
                    text: sanitize_step_text(text),
                });
            }
            ReplayedEntryKind::Tool => {
                let title = entry
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        entry
                            .tool_kind
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    })
                    .unwrap_or("Tool")
                    .to_string();
                let output = if entry.content.is_empty() {
                    String::new()
                } else {
                    sanitize_step_text(&entry.content.join("\n"))
                };
                pending_steps.push(TranscriptTraceStep::Tool {
                    title,
                    tool_kind: entry.tool_kind.clone(),
                    status: entry.status.clone(),
                    output,
                });
            }
            ReplayedEntryKind::AgentMessage => {
                let text = entry.text.as_deref().unwrap_or_default();
                if text.trim().is_empty() {
                    continue;
                }
                flush_trace(&mut items, &mut pending_steps);
                items.push(TranscriptEntry::Assistant {
                    text: text.to_string(),
                    meta: String::new(),
                });
            }
        }
    }
    flush_trace(&mut items, &mut pending_steps);

    PersistedTranscript {
        version: TRANSCRIPT_VERSION,
        truncated: false,
        items,
    }
}

pub fn first_user_title_from_transcript(transcript: &PersistedTranscript) -> Option<String> {
    transcript.items.iter().find_map(|item| match item {
        TranscriptEntry::User { text, .. } => {
            let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let bounded: String = collapsed.chars().take(120).collect();
            (!bounded.is_empty()).then_some(bounded)
        }
        _ => None,
    })
}

pub enum TranscriptWrite {
    #[cfg(test)]
    Json(String),
    Timeline(PersistedTranscript),
}

#[cfg(test)]
impl From<String> for TranscriptWrite {
    fn from(json: String) -> Self {
        Self::Json(json)
    }
}

pub enum SaveNotice {
    Transcript {
        id: String,
        result: Result<bool, ()>,
    },
    PreferencesFailed,
}

enum PersistOp {
    SavePreferences {
        core: Arc<WorkspaceCore>,
        profile_id: String,
        choices: AgentChoices,
    },
    ClaimSession {
        local_session_id: String,
        gen_id: u64,
    },
    BindMeta {
        done: mpsc::SyncSender<Result<(), String>>,
        core: Arc<WorkspaceCore>,
        local_session_id: String,
        gen_id: u64,
        adapter: String,
        external_session_id: String,
        profile_id: Option<String>,
        title: Option<String>,
    },
    UpdateTitle {
        core: Arc<WorkspaceCore>,
        local_session_id: String,
        gen_id: u64,
        title: String,
    },
    SaveTranscript {
        core: Arc<WorkspaceCore>,
        local_session_id: String,
        gen_id: u64,
        version: u64,
        json: TranscriptWrite,
    },
    MarkState {
        core: Arc<WorkspaceCore>,
        local_session_id: String,
        gen_id: u64,
        state: String,
        exit_code: Option<i32>,
    },
    Flush {
        done: mpsc::SyncSender<()>,
    },
}

struct WorkerSlot {
    tx: Option<mpsc::Sender<PersistOp>>,
    join: Option<JoinHandle<()>>,
}

struct PersistenceShared {
    notices: Arc<NotifyQueue<SaveNotice>>,
    claimed: Mutex<HashMap<String, u64>>,
    worker: Mutex<WorkerSlot>,
    versions: Arc<Mutex<HashMap<String, u64>>>,
    session_gens: Arc<Mutex<HashMap<String, u64>>>,
}

impl Drop for PersistenceShared {
    fn drop(&mut self) {
        let join = {
            let mut slot = self.worker.lock().unwrap();
            // 关闭发送端后工作线程会顺序处理完所有已入队操作并退出。
            slot.tx.take();
            slot.join.take()
        };
        self.notices.close();
        if let Some(handle) = join {
            let _ = handle.join();
        }
    }
}

/// 单线程 FIFO 串行持久化队列句柄（可安全跨主线程与后台会话线程共享克隆）。
/// 最后一个克隆体释放时自动冲刷队列并 100% 回收后台持久化线程。
#[derive(Clone)]
pub struct AgentPersistenceHandle {
    shared: Arc<PersistenceShared>,
}

impl Default for AgentPersistenceHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentPersistenceHandle {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(PersistenceShared {
                notices: NotifyQueue::new(),
                claimed: Mutex::default(),
                worker: Mutex::new(WorkerSlot {
                    tx: None,
                    join: None,
                }),
                versions: Arc::new(Mutex::new(HashMap::new())),
                session_gens: Arc::new(Mutex::new(HashMap::new())),
            }),
        }
    }

    /// 按 FIFO 顺序声明 `local_session_id` 的最新会话代次：
    /// 先于本次声明入队的旧代次写操作正常落盘，后于本次声明入队的旧代次延迟写入自动忽略。
    pub fn claim_session(&self, local_session_id: &str, gen_id: u64) {
        let mut claims = self.shared.claimed.lock().unwrap();
        let latest = claims.entry(local_session_id.to_owned()).or_default();
        *latest = (*latest).max(gen_id);
        if let Some(tx) = self.ensure_sender() {
            let _ = tx.send(PersistOp::ClaimSession {
                local_session_id: local_session_id.to_string(),
                gen_id,
            });
        }
    }

    pub fn notices(&self) -> Arc<NotifyQueue<SaveNotice>> {
        self.shared.notices.clone()
    }

    fn ensure_sender(&self) -> Option<mpsc::Sender<PersistOp>> {
        let mut slot = self.shared.worker.lock().unwrap();
        if let Some(ref tx) = slot.tx {
            return Some(tx.clone());
        }
        let (tx, rx) = mpsc::channel();
        let notices = self.notices();
        let versions = Arc::clone(&self.shared.versions);
        let session_gens = Arc::clone(&self.shared.session_gens);
        LIVE_AGENT_PERSISTENCE_THREADS.fetch_add(1, Ordering::Release);
        match thread::Builder::new()
            .name("hortus-agent-persist".to_string())
            .spawn(move || {
                let _guard = PersistenceThreadGuard;
                run_persistence_worker(rx, versions, session_gens, notices);
            }) {
            Ok(handle) => {
                slot.tx = Some(tx.clone());
                slot.join = Some(handle);
                Some(tx)
            }
            Err(_) => {
                LIVE_AGENT_PERSISTENCE_THREADS.fetch_sub(1, Ordering::Release);
                None
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn bind_meta(
        &self,
        core: Arc<WorkspaceCore>,
        local_session_id: String,
        gen_id: u64,
        adapter: String,
        external_session_id: String,
        profile_id: Option<String>,
        title: Option<String>,
    ) -> Result<(), String> {
        self.claim_session(&local_session_id, gen_id);
        let (done, reply) = mpsc::sync_channel(1);
        if let Some(tx) = self.ensure_sender() {
            let _ = tx.send(PersistOp::BindMeta {
                done,
                core,
                local_session_id,
                gen_id,
                adapter,
                external_session_id,
                profile_id,
                title,
            });
            return reply
                .recv()
                .unwrap_or_else(|_| Err("history.session_not_bindable".into()));
        }
        Err("history.session_not_bindable".into())
    }

    pub fn update_title(
        &self,
        core: Arc<WorkspaceCore>,
        local_session_id: String,
        gen_id: u64,
        title: String,
    ) {
        if title.trim().is_empty() {
            return;
        }
        if let Some(tx) = self.ensure_sender() {
            let _ = tx.send(PersistOp::UpdateTitle {
                core,
                local_session_id,
                gen_id,
                title,
            });
        }
    }

    /// 按 `local_session_id` 分配单调递增写版本号并入队串行落盘；陈旧版本自动跳过。
    pub fn save_transcript(
        &self,
        core: Arc<WorkspaceCore>,
        local_session_id: String,
        gen_id: u64,
        json: impl Into<TranscriptWrite>,
    ) -> u64 {
        // 和 claim_session 共用临界区，避免新代次声明插入校验和版本分配之间。
        let claims = self.shared.claimed.lock().unwrap();
        if claims
            .get(&local_session_id)
            .is_some_and(|&latest| gen_id < latest)
        {
            return 0;
        }
        let json = json.into();
        let version = {
            let mut map = self.shared.versions.lock().unwrap();
            let entry = map.entry(local_session_id.clone()).or_insert(0);
            *entry = entry.wrapping_add(1).max(1);
            *entry
        };
        let sent = self.ensure_sender().is_some_and(|tx| {
            tx.send(PersistOp::SaveTranscript {
                core,
                local_session_id: local_session_id.clone(),
                gen_id,
                version,
                json,
            })
            .is_ok()
        });
        if !sent {
            self.shared.notices.push(SaveNotice::Transcript {
                id: local_session_id,
                result: Err(()),
            });
        }
        version
    }

    pub fn save_preferences(
        &self,
        core: Arc<WorkspaceCore>,
        profile_id: String,
        choices: AgentChoices,
    ) {
        if !self.ensure_sender().is_some_and(|tx| {
            tx.send(PersistOp::SavePreferences {
                core,
                profile_id,
                choices,
            })
            .is_ok()
        }) {
            self.shared.notices.push(SaveNotice::PreferencesFailed);
        }
    }

    pub fn mark_state(
        &self,
        core: Arc<WorkspaceCore>,
        local_session_id: String,
        gen_id: u64,
        state: String,
        exit_code: Option<i32>,
    ) {
        if let Some(tx) = self.ensure_sender() {
            let _ = tx.send(PersistOp::MarkState {
                core,
                local_session_id,
                gen_id,
                state,
                exit_code,
            });
        }
    }

    /// 阻塞等待队列中所有先于本次调用入队的落盘操作严格按 FIFO 顺序完成。
    pub fn flush_sync(&self) {
        let tx = {
            let slot = self.shared.worker.lock().unwrap();
            slot.tx.clone()
        };
        let Some(tx) = tx else {
            return;
        };
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        if tx.send(PersistOp::Flush { done: done_tx }).is_ok() {
            let _ = done_rx.recv();
        }
    }
}

fn is_stale_gen(
    session_gens: &Mutex<HashMap<String, u64>>,
    local_session_id: &str,
    gen_id: u64,
) -> bool {
    session_gens
        .lock()
        .unwrap()
        .get(local_session_id)
        .is_some_and(|&latest| gen_id < latest)
}

fn run_persistence_worker(
    rx: mpsc::Receiver<PersistOp>,
    versions: Arc<Mutex<HashMap<String, u64>>>,
    session_gens: Arc<Mutex<HashMap<String, u64>>>,
    notices: Arc<NotifyQueue<SaveNotice>>,
) {
    while let Ok(op) = rx.recv() {
        match op {
            PersistOp::SavePreferences {
                core,
                profile_id,
                choices,
            } => {
                let saved = ui_prefs::linux_prefs_path_with_core(&core).is_some_and(|path| {
                    ui_prefs::save_agent_choices(&path, &profile_id, &choices).is_ok()
                });
                if !saved {
                    notices.push(SaveNotice::PreferencesFailed);
                }
            }
            PersistOp::ClaimSession {
                local_session_id,
                gen_id,
            } => {
                let mut gens = session_gens.lock().unwrap();
                let entry = gens.entry(local_session_id).or_insert(0);
                if gen_id > *entry {
                    *entry = gen_id;
                }
            }
            PersistOp::BindMeta {
                done,
                core,
                local_session_id,
                gen_id,
                adapter,
                external_session_id,
                profile_id,
                title,
            } => {
                let result = if is_stale_gen(&session_gens, &local_session_id, gen_id) {
                    Err("history.invalid_state_transition".into())
                } else {
                    core.bind_agent_session_meta(
                        local_session_id.clone(),
                        adapter,
                        external_session_id,
                        profile_id,
                        title,
                    )
                    .and_then(|_| core.mark_agent_session(local_session_id, "running".into(), None))
                    .map_err(|err| err.to_string())
                };
                let _ = done.send(result);
            }
            PersistOp::UpdateTitle {
                core,
                local_session_id,
                gen_id,
                title,
            } => {
                if is_stale_gen(&session_gens, &local_session_id, gen_id) {
                    continue;
                }
                let _ = core.update_agent_session_title(local_session_id, title);
            }
            PersistOp::SaveTranscript {
                core,
                local_session_id,
                gen_id,
                version,
                json,
            } => {
                if is_stale_gen(&session_gens, &local_session_id, gen_id) {
                    continue;
                }
                let latest = versions
                    .lock()
                    .unwrap()
                    .get(&local_session_id)
                    .copied()
                    .unwrap_or(version);
                if version < latest {
                    continue;
                }
                let json = match json {
                    #[cfg(test)]
                    TranscriptWrite::Json(raw) => Some(raw),
                    TranscriptWrite::Timeline(transcript) => serialize_transcript(&transcript),
                };
                let result = json.ok_or(()).and_then(|raw| {
                    core.save_agent_transcript_bounded(local_session_id.clone(), raw)
                        .map_err(|_| ())
                });
                if result != Ok(false) {
                    notices.push(SaveNotice::Transcript {
                        id: local_session_id,
                        result,
                    });
                }
            }
            PersistOp::MarkState {
                core,
                local_session_id,
                gen_id,
                state,
                exit_code,
            } => {
                if is_stale_gen(&session_gens, &local_session_id, gen_id) {
                    continue;
                }
                let _ = core.mark_agent_session(local_session_id, state, exit_code);
            }
            PersistOp::Flush { done } => {
                let _ = done.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_roundtrip_sanitization_and_replayed_entries_conversion() {
        let long_output = "x".repeat(MAX_STEP_TEXT_CHARS + 500);
        let entries = vec![
            ReplayedEntry {
                kind: ReplayedEntryKind::UserMessage,
                id: "u-1".into(),
                text: Some("  Summarize\n  Architecture.md  ".into()),
                tool_kind: None,
                title: None,
                status: None,
                content: Vec::new(),
            },
            ReplayedEntry {
                kind: ReplayedEntryKind::AgentThought,
                id: "th-1".into(),
                text: Some("Inspecting headings first.".into()),
                tool_kind: None,
                title: None,
                status: None,
                content: Vec::new(),
            },
            ReplayedEntry {
                kind: ReplayedEntryKind::Tool,
                id: "t-1".into(),
                text: None,
                tool_kind: Some("read".into()),
                title: Some("Read Architecture.md".into()),
                status: Some("completed".into()),
                content: vec![long_output],
            },
            ReplayedEntry {
                kind: ReplayedEntryKind::AgentMessage,
                id: "a-1".into(),
                text: Some("## Summary\n\nAll checks passed.".into()),
                tool_kind: None,
                title: None,
                status: None,
                content: Vec::new(),
            },
        ];

        let transcript = transcript_from_replayed_entries(&entries);
        assert_eq!(transcript.version, TRANSCRIPT_VERSION);
        assert_eq!(transcript.items.len(), 3);
        assert_eq!(
            first_user_title_from_transcript(&transcript).as_deref(),
            Some("Summarize Architecture.md")
        );
        match &transcript.items[1] {
            TranscriptEntry::TraceGroup { steps } => {
                assert_eq!(steps.len(), 2);
                if let TranscriptTraceStep::Tool { output, .. } = &steps[1] {
                    assert_eq!(output.chars().count(), MAX_STEP_TEXT_CHARS + 1);
                    assert!(output.ends_with('…'));
                } else {
                    panic!("expected tool step");
                }
            }
            other => panic!("expected trace group, got {other:?}"),
        }

        let json = serialize_transcript(&transcript).expect("serialize");
        let parsed = parse_transcript(&json).expect("parse");
        assert_eq!(parsed, transcript);

        assert!(parse_transcript("").is_none());
        assert!(parse_transcript("{not json").is_none());
        assert!(parse_transcript("{\"version\":99,\"items\":[]}").is_none());
        assert!(parse_transcript("{\"version\":1,\"items\":[]}").is_none());
    }

    #[test]
    fn serial_persistence_queue_preserves_latest_transcript_exited_state_and_reaps_thread() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = tmp.path().join("cfg");
        let data = tmp.path().join("data");
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).expect("vault");
        std::fs::write(vault.join("Doc.md"), "# Doc\n").expect("write");

        let core = Arc::new(
            WorkspaceCore::in_directories_with_data(
                cfg.to_string_lossy().into_owned(),
                data.join("cache").to_string_lossy().into_owned(),
                data.to_string_lossy().into_owned(),
            )
            .expect("core"),
        );
        let session = core
            .begin_agent_session(vault.to_string_lossy().into_owned())
            .expect("begin session");

        let handle = AgentPersistenceHandle::new();
        handle
            .bind_meta(
                Arc::clone(&core),
                session.id.clone(),
                1,
                "acp".into(),
                "ext-serial-1".into(),
                Some("profile-a".into()),
                Some("Initial title".into()),
            )
            .unwrap();
        handle.mark_state(
            Arc::clone(&core),
            session.id.clone(),
            1,
            "running".into(),
            None,
        );

        for turn in 1..=25u32 {
            let t = PersistedTranscript {
                version: TRANSCRIPT_VERSION,
                truncated: false,
                items: vec![
                    TranscriptEntry::User {
                        text: format!("Prompt {turn}"),
                        context_badges: Vec::new(),
                    },
                    TranscriptEntry::Assistant {
                        text: format!("Final reply #{turn}"),
                        meta: "m-1".into(),
                    },
                ],
            };
            let json = serialize_transcript(&t).expect("json");
            handle.save_transcript(Arc::clone(&core), session.id.clone(), 1, json);
        }
        handle.mark_state(
            Arc::clone(&core),
            session.id.clone(),
            1,
            "exited".into(),
            Some(0),
        );
        // 模拟新代次（gen=2）接管后，旧代次（gen=1）陈旧状态写入不得覆写。
        handle.claim_session(&session.id, 2);
        handle.mark_state(
            Arc::clone(&core),
            session.id.clone(),
            1,
            "failed".into(),
            Some(9),
        );
        handle.flush_sync();

        let loaded = core
            .load_agent_transcript(session.id.clone())
            .expect("load transcript")
            .expect("transcript exists");
        let parsed = parse_transcript(&loaded).expect("parse transcript");
        assert!(matches!(
            parsed.items.last(),
            Some(TranscriptEntry::Assistant { text, .. }) if text == "Final reply #25"
        ));

        let details = core
            .list_agent_sessions_detail(Some(vault.to_string_lossy().into_owned()))
            .expect("list detail");
        assert_eq!(details.len(), 1);
        assert_eq!(details[0].base.state, "exited");
        assert_eq!(details[0].profile_id.as_deref(), Some("profile-a"));
        assert_eq!(details[0].title.as_deref(), Some("Initial title"));
        assert!(details[0].has_transcript);

        drop(handle);
        assert_eq!(
            live_agent_persistence_threads(),
            0,
            "persistence worker thread must exit cleanly after last handle drop"
        );
    }
}
