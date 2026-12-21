use hortus_history::{HistoryStore, SessionRecord, SessionSearchQuery, SessionState};
use serde_json::json;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

fn fixture() -> (tempfile::TempDir, HistoryStore, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let vault = root.path().join("vault");
    fs::create_dir(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Baseline\n\nVault content.\n").unwrap();
    let store = HistoryStore::new(root.path().join("data"));
    (root, store, vault)
}

fn set_updated_at(store: &HistoryStore, id: &str, ms: i64) {
    let path = store.session_directory(id).unwrap().join("session.json");
    let mut record: SessionRecord =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    record.updated_at_ms = Some(ms);
    fs::write(&path, serde_json::to_vec_pretty(&record).unwrap()).unwrap();
}

#[test]
fn search_matches_cjk_and_english_case_insensitively_across_both_transcript_formats() {
    let (_root, store, vault) = fixture();

    // 1. Title hit (older updated_at, should STILL rank above newer body-only hit)
    let title_hit = store.begin(&vault, None).unwrap();
    store
        .bind_external_session_meta(
            &title_hit.id,
            "ACP",
            "ext-title",
            Some("prof-acp"),
            Some("迁移 Rust 架构笔记"),
        )
        .unwrap();
    set_updated_at(&store, &title_hit.id, 1_000);

    // 2. macOS Swift Codable transcript body hit (newer updated_at, multi-term AND + CJK/Unicode)
    let swift_hit = store.begin(&vault, None).unwrap();
    store
        .bind_external_session_meta(
            &swift_hit.id,
            "codex",
            "ext-swift",
            Some("prof-codex"),
            Some("日常整理"),
        )
        .unwrap();
    let swift_transcript = json!({
        "version": 1,
        "items": [
            {
                "user": {
                    "_0": {
                        "text": "请帮我检查 RUST 数据库迁移步骤，注意保护 Türkçe İstanbul 与多字节汉字🪴边界",
                        "badges": []
                    }
                }
            },
            {
                "traceGroup": {
                    "_0": {
                        "steps": [
                            {"tool": {"_0": {"title": "read", "status": "completed", "output": "secret_trace_only_token"}}}
                        ]
                    }
                }
            },
            {
                "assistant": {
                    "_0": {
                        "text": "好的，先核对架构图再执行迁移。",
                        "meta": "gpt"
                    }
                }
            }
        ]
    })
    .to_string();
    store
        .save_transcript(&swift_hit.id, &swift_transcript)
        .unwrap();
    set_updated_at(&store, &swift_hit.id, 5_000);

    // 3. Linux serde_json transcript body hit
    let linux_hit = store.begin(&vault, None).unwrap();
    store
        .bind_external_session_meta(
            &linux_hit.id,
            "acp",
            "ext-linux",
            Some("prof-acp"),
            Some("Linux 笔记"),
        )
        .unwrap();
    let linux_transcript = json!({
        "version": 1,
        "truncated": false,
        "items": [
            {"kind": "user", "text": "汇总 rust 架构与迁移清单"},
            {"kind": "assistant", "text": "已整理完成。"}
        ]
    })
    .to_string();
    store
        .save_transcript(&linux_hit.id, &linux_transcript)
        .unwrap();
    set_updated_at(&store, &linux_hit.id, 3_000);

    // Multi-term AND query: "rust 迁移" matches all three; title hit ranks first, then newest body hit.
    let hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault.to_string_lossy().into_owned()),
                query: "  rUsT   迁移  ".into(),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(
        hits.iter()
            .map(|h| h.record.id.as_str())
            .collect::<Vec<_>>(),
        vec![
            title_hit.id.as_str(),
            swift_hit.id.as_str(),
            linux_hit.id.as_str()
        ]
    );
    assert!(hits[0].matched_in_title);
    assert_eq!(hits[0].matched_snippet, None);
    assert!(!hits[1].matched_in_title);
    assert!(hits[1].matched_snippet.as_deref().unwrap().contains("RUST"));
    assert!(!hits[2].matched_in_title);
    assert!(hits[2].matched_snippet.as_deref().unwrap().contains("rust"));
    assert!(hits[1].has_transcript);
    assert!(hits[1].has_usable_snapshot);
    assert!(hits[1].disk_bytes > 0);

    // Unicode case-folding with length-changing characters (İ -> i\u{307}) & emoji must not panic.
    let unicode_hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault.to_string_lossy().into_owned()),
                query: "türkçe 🪴".into(),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(unicode_hits.len(), 1);
    assert_eq!(unicode_hits[0].record.id, swift_hit.id);
    assert!(
        unicode_hits[0]
            .matched_snippet
            .as_deref()
            .unwrap()
            .contains("Türkçe")
    );

    // Must NOT match JSON field names or internal trace outputs.
    for forbidden in [
        "traceGroup",
        "assistant",
        "version",
        "badges",
        "truncated",
        "secret_trace_only_token",
    ] {
        let false_hits = store
            .search_sessions(
                &SessionSearchQuery {
                    vault: Some(vault.to_string_lossy().into_owned()),
                    query: forbidden.into(),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        assert!(
            false_hits.is_empty(),
            "query '{forbidden}' unexpectedly matched JSON metadata"
        );
    }

    // Cancellation stops search immediately.
    let cancel = AtomicBool::new(true);
    let err = store
        .search_sessions(&SessionSearchQuery::default(), Some(&cancel))
        .unwrap_err();
    assert_eq!(err.to_string(), "history.cancelled");
}

#[test]
fn search_safely_skips_corrupt_symlink_and_oversized_transcripts() {
    let (root, store, vault) = fixture();

    let corrupt = store.begin(&vault, None).unwrap();
    fs::write(
        store
            .session_directory(&corrupt.id)
            .unwrap()
            .join("transcript.json"),
        "{not valid json",
    )
    .unwrap();

    let linked = store.begin(&vault, None).unwrap();
    let outside = root.path().join("outside-secret.json");
    fs::write(
        &outside,
        r#"{"version":1,"items":[{"kind":"user","text":"outside_symlink_needle"}]}"#,
    )
    .unwrap();
    symlink(
        &outside,
        store
            .session_directory(&linked.id)
            .unwrap()
            .join("transcript.json"),
    )
    .unwrap();

    let oversized = store.begin(&vault, None).unwrap();
    let big_path = store
        .session_directory(&oversized.id)
        .unwrap()
        .join("transcript.json");
    let mut big = String::from(r#"{"version":1,"items":[{"kind":"user","text":"needle "#);
    big.push_str(&"a".repeat(8 * 1024 * 1024 + 64));
    big.push_str(r#""}]}"#);
    fs::write(&big_path, big).unwrap();

    let valid = store.begin(&vault, None).unwrap();
    store
        .save_transcript(
            &valid.id,
            r#"{"version":1,"items":[{"kind":"user","text":"needle valid session"}]}"#,
        )
        .unwrap();

    // Search completes cleanly without error, ignores symlink & oversized & corrupt transcripts.
    let hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault.to_string_lossy().into_owned()),
                query: "needle".into(),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].record.id, valid.id);

    let outside_hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault.to_string_lossy().into_owned()),
                query: "outside_symlink_needle".into(),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert!(outside_hits.is_empty());
}

#[test]
fn search_filters_by_adapter_states_recoverable_and_limit() {
    let (_root, store, vault) = fixture();
    let vault_str = vault.to_string_lossy().into_owned();

    let running_acp = store.begin(&vault, None).unwrap();
    store
        .bind_external_session_meta(&running_acp.id, "acp", "ext-1", None, Some("Active ACP"))
        .unwrap();
    store.mark_running(&running_acp.id).unwrap();

    let exited_codex = store.begin(&vault, None).unwrap();
    store
        .bind_external_session_meta(&exited_codex.id, "codex", "ext-2", None, Some("Done Codex"))
        .unwrap();
    store.mark_running(&exited_codex.id).unwrap();
    store
        .finish(&exited_codex.id, SessionState::Exited, Some(0))
        .unwrap();

    let failed_acp = store.begin(&vault, None).unwrap();
    store
        .bind_external_session_meta(&failed_acp.id, "acp", "ext-3", None, Some("Broken ACP"))
        .unwrap();
    store
        .finish(&failed_acp.id, SessionState::Failed, Some(1))
        .unwrap();

    // Filter by adapter (case-insensitive) + states
    let hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault_str.clone()),
                adapter: Some("ACP".into()),
                states: vec![SessionState::Running, SessionState::Failed],
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(hits.len(), 2);

    // Filter only_recoverable excludes Failed
    let recoverable = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault_str.clone()),
                adapter: Some("acp".into()),
                only_recoverable: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(recoverable.len(), 1);
    assert_eq!(recoverable[0].record.id, running_acp.id);

    // Limit works after sorting
    let limited = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault_str),
                limit: Some(1),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(limited.len(), 1);
}

#[test]
fn rename_rejects_blank_trims_bounds_to_120_chars_and_updates_timestamp() {
    let (_root, store, vault) = fixture();
    let session = store.begin(&vault, None).unwrap();

    for blank in ["", "   ", "\t\n  "] {
        let err = store.update_session_title(&session.id, blank).unwrap_err();
        assert_eq!(err.to_string(), "history.invalid_title");
    }

    let renamed = store
        .update_session_title(&session.id, &format!("  {}  ", "中".repeat(140)))
        .unwrap();
    assert_eq!(renamed.title.as_deref(), Some("中".repeat(120).as_str()));
    assert!(renamed.updated_at_ms.is_some());
    assert_eq!(store.record(&session.id).unwrap(), renamed);
}

#[test]
fn delete_with_stats_and_batch_cleanup_protect_active_sessions_and_never_touch_vault() {
    let (_root, store, vault) = fixture();
    let vault_str = vault.to_string_lossy().into_owned();
    let note_before = fs::read(vault.join("note.md")).unwrap();

    // Active running session
    let running = store.begin(&vault, None).unwrap();
    store.mark_running(&running.id).unwrap();

    // Active preparing session (written manually)
    let preparing_id = "22222222-2222-4222-8222-222222222222";
    let prep_dir = store.session_directory(preparing_id).unwrap();
    fs::create_dir_all(prep_dir.join("snapshot")).unwrap();
    let canonical_vault = fs::canonicalize(&vault).unwrap();
    fs::write(
        prep_dir.join("session.json"),
        format!(
            r#"{{"format":1,"id":"{preparing_id}","vault":"{}","created_at_ms":1,"state":"preparing","snapshot":"snapshot"}}"#,
            canonical_vault.to_string_lossy()
        ),
    )
    .unwrap();

    // Ended session with usable snapshot (Exited)
    let exited = store.begin(&vault, None).unwrap();
    store.mark_running(&exited.id).unwrap();
    store
        .finish(&exited.id, SessionState::Exited, Some(0))
        .unwrap();

    // Ended session with usable snapshot (Interrupted) — excluded in preview
    let interrupted = store.begin(&vault, None).unwrap();
    store.mark_running(&interrupted.id).unwrap();
    store
        .finish(&interrupted.id, SessionState::Interrupted, None)
        .unwrap();

    // Ended session WITHOUT usable snapshot (Failed)
    let failed = store.begin(&vault, None).unwrap();
    store
        .finish(&failed.id, SessionState::Failed, Some(1))
        .unwrap();

    // Preview excluding interrupted
    let preview = store
        .preview_cleanup_ended(Some(&vault_str), std::slice::from_ref(&interrupted.id))
        .unwrap();
    assert_eq!(preview.session_count, 2); // exited + failed
    assert_eq!(preview.snapshot_session_count, 1); // only exited has usable snapshot
    assert_eq!(preview.skipped_active_count, 2); // running + preparing
    assert!(preview.estimated_reclaim_bytes > 0);
    assert!(preview.session_ids.contains(&exited.id));
    assert!(preview.session_ids.contains(&failed.id));
    assert!(!preview.session_ids.contains(&interrupted.id));

    // Single delete refuses active sessions
    assert_eq!(
        store
            .delete_session_with_stats(&running.id)
            .unwrap_err()
            .to_string(),
        "history.session_active"
    );
    assert_eq!(
        store
            .delete_session_with_stats(preparing_id)
            .unwrap_err()
            .to_string(),
        "history.session_active"
    );

    // Batch cleanup explicitly passed active + ended IDs skips active and deletes ended
    let report = store
        .cleanup_ended_sessions(
            Some(&vault_str),
            Some(&[
                running.id.clone(),
                preparing_id.to_owned(),
                exited.id.clone(),
                failed.id.clone(),
            ]),
            std::slice::from_ref(&interrupted.id),
        )
        .unwrap();
    assert_eq!(report.deleted_ids.len(), 2);
    assert!(report.deleted_ids.contains(&exited.id));
    assert!(report.deleted_ids.contains(&failed.id));
    assert_eq!(report.skipped_active_ids.len(), 2);
    assert!(report.skipped_active_ids.contains(&running.id));
    assert!(report.skipped_active_ids.contains(&preparing_id.to_owned()));
    assert!(report.failed.is_empty());
    assert_eq!(report.reclaimed_bytes, preview.estimated_reclaim_bytes);

    // Active sessions & excluded interrupted session still exist on disk
    assert!(store.session_directory(&running.id).unwrap().is_dir());
    assert!(store.session_directory(preparing_id).unwrap().is_dir());
    assert!(store.session_directory(&interrupted.id).unwrap().is_dir());
    assert!(!store.session_directory(&exited.id).unwrap().exists());
    assert!(!store.session_directory(&failed.id).unwrap().exists());

    // Single delete_session_with_stats deletes interrupted and returns freed bytes
    let single_reclaimed = store.delete_session_with_stats(&interrupted.id).unwrap();
    assert!(single_reclaimed > 0);
    assert!(!store.session_directory(&interrupted.id).unwrap().exists());

    // User vault is completely untouched
    assert_eq!(fs::read(vault.join("note.md")).unwrap(), note_before);
}

fn dir_regular_bytes(path: &std::path::Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    fs::read_dir(path)
        .unwrap()
        .flatten()
        .map(|entry| dir_regular_bytes(&entry.path()))
        .sum()
}

#[test]
fn damaged_snapshot_is_excluded_from_recoverable_and_preview_matches_actual_disk_bytes() {
    let (_root, store, vault) = fixture();
    // Create a second file of exact 7 bytes to delete from snapshot later.
    fs::write(vault.join("tiny.md"), "1234567").unwrap();
    let vault_str = vault.to_string_lossy().into_owned();

    let session = store.begin(&vault, None).unwrap();
    store
        .bind_external_session_meta(
            &session.id,
            "codex",
            "ext-damaged",
            Some("prof-codex"),
            Some("缺损快照验证"),
        )
        .unwrap();
    store.mark_running(&session.id).unwrap();
    store
        .finish(&session.id, SessionState::Exited, Some(0))
        .unwrap();

    let session_dir = store.session_directory(&session.id).unwrap();
    let snapshot_dir = session_dir.join("snapshot");
    let before_total = dir_regular_bytes(&session_dir);
    let before_snap = dir_regular_bytes(&snapshot_dir);

    // Intact snapshot reports exact disk & snapshot bytes and is recoverable.
    let intact_hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault_str.clone()),
                only_recoverable: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(intact_hits.len(), 1);
    assert!(intact_hits[0].has_usable_snapshot);
    assert_eq!(intact_hits[0].snapshot_bytes, before_snap);
    assert_eq!(intact_hits[0].disk_bytes, before_total);

    // Remove the 7-byte file inside snapshot/, keeping snapshot/ dir and manifest.json intact.
    fs::remove_file(snapshot_dir.join("tiny.md")).unwrap();
    let after_total = dir_regular_bytes(&session_dir);
    let after_snap = dir_regular_bytes(&snapshot_dir);
    assert_eq!(before_total - after_total, 7);
    assert_eq!(before_snap - after_snap, 7);

    // resume_session rejects the damaged snapshot.
    let resume_err = store.resume_session(&session.id).unwrap_err();
    assert_eq!(resume_err.to_string(), "history.incomplete_session");

    // only_recoverable search excludes the damaged snapshot.
    let recoverable_hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault_str.clone()),
                only_recoverable: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert!(recoverable_hits.is_empty());

    // Unfiltered search exposes has_usable_snapshot == false and exact current byte counts.
    let all_hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault_str.clone()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(all_hits.len(), 1);
    assert!(!all_hits[0].has_usable_snapshot);
    assert_eq!(all_hits[0].snapshot_bytes, after_snap);
    assert_eq!(all_hits[0].disk_bytes, after_total);

    // Cleanup preview reports 0 usable snapshot sessions and exact current bytes matching delete.
    let preview = store.preview_cleanup_ended(Some(&vault_str), &[]).unwrap();
    assert_eq!(preview.session_count, 1);
    assert_eq!(preview.snapshot_session_count, 0);
    assert_eq!(preview.estimated_reclaim_bytes, after_total);

    let reclaimed = store.delete_session_with_stats(&session.id).unwrap();
    assert_eq!(reclaimed, preview.estimated_reclaim_bytes);
    assert_eq!(reclaimed, after_total);
}

#[test]
fn search_supports_full_unicode_case_folding_in_titles_and_transcript_snippets() {
    let (_root, store, vault) = fixture();
    let vault_str = vault.to_string_lossy().into_owned();

    let title_session = store.begin(&vault, None).unwrap();
    store
        .bind_external_session_meta(
            &title_session.id,
            "acp",
            "ext-unicode-title",
            None,
            Some("Straße ΟΣ"),
        )
        .unwrap();
    set_updated_at(&store, &title_session.id, 1_000);

    let body_session = store.begin(&vault, None).unwrap();
    store
        .bind_external_session_meta(
            &body_session.id,
            "codex",
            "ext-unicode-body",
            None,
            Some("多语言对话"),
        )
        .unwrap();
    let body_transcript = json!({
        "version": 1,
        "items": [
            {
                "kind": "user",
                "text": "中文前缀说明：请核对 Straße 与希腊字母 ΟΣ 以及连字 ﬁle 的检索边界🪴。"
            }
        ]
    })
    .to_string();
    store
        .save_transcript(&body_session.id, &body_transcript)
        .unwrap();
    set_updated_at(&store, &body_session.id, 5_000);

    for query in ["Straße", "STRASSE", "STRAẞE", "ος", "οσ", "ΟΣ"] {
        let hits = store
            .search_sessions(
                &SessionSearchQuery {
                    vault: Some(vault_str.clone()),
                    query: query.into(),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        assert_eq!(
            hits.len(),
            2,
            "query '{query}' should hit both title and body sessions"
        );
        assert_eq!(hits[0].record.id, title_session.id);
        assert!(hits[0].matched_in_title);
        assert_eq!(hits[0].matched_snippet, None);

        assert_eq!(hits[1].record.id, body_session.id);
        assert!(!hits[1].matched_in_title);
        let snippet = hits[1].matched_snippet.as_deref().unwrap();
        assert!(!snippet.is_empty());
        assert!(
            snippet.contains("Straße") || snippet.contains("ΟΣ"),
            "snippet '{snippet}' for query '{query}' should preserve original text around match"
        );
    }

    // Combined multi-term CJK + folded German/Greek/ligature query matches body session cleanly.
    let mixed_hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault_str),
                query: "中文 strasse οσ FILE".into(),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(mixed_hits.len(), 1);
    assert_eq!(mixed_hits[0].record.id, body_session.id);
    assert!(
        mixed_hits[0]
            .matched_snippet
            .as_deref()
            .unwrap()
            .contains("Straße")
    );
}

#[test]
fn symlinked_manifest_is_rejected_across_search_preview_and_resume() {
    let (_root, store, vault) = fixture();
    let vault_str = vault.to_string_lossy().into_owned();

    let session = store.begin(&vault, None).unwrap();
    store
        .bind_external_session_meta(
            &session.id,
            "codex",
            "ext-symlink-manifest",
            Some("prof-codex"),
            Some("符号链接清单验证"),
        )
        .unwrap();
    store.mark_running(&session.id).unwrap();
    store
        .finish(&session.id, SessionState::Exited, Some(0))
        .unwrap();

    // Baseline: regular manifest.json is usable and counted in recoverable search & cleanup preview.
    let intact_recoverable = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault_str.clone()),
                only_recoverable: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(intact_recoverable.len(), 1);
    assert!(intact_recoverable[0].has_usable_snapshot);
    let intact_preview = store.preview_cleanup_ended(Some(&vault_str), &[]).unwrap();
    assert_eq!(intact_preview.snapshot_session_count, 1);

    // Move manifest.json aside in the same session directory and replace it with a symlink.
    let session_dir = store.session_directory(&session.id).unwrap();
    let manifest_path = store.manifest_path(&session.id).unwrap();
    let moved_manifest = session_dir.join("manifest-moved.json");
    fs::rename(&manifest_path, &moved_manifest).unwrap();
    symlink(&moved_manifest, &manifest_path).unwrap();

    // Unfiltered search marks snapshot unusable.
    let all_hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault_str.clone()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(all_hits.len(), 1);
    assert!(!all_hits[0].has_usable_snapshot);

    // Recoverable search excludes symlinked manifest.
    let recoverable_hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault_str.clone()),
                only_recoverable: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert!(recoverable_hits.is_empty());

    // Cleanup preview counts 0 usable snapshots.
    let preview = store.preview_cleanup_ended(Some(&vault_str), &[]).unwrap();
    assert_eq!(preview.session_count, 1);
    assert_eq!(preview.snapshot_session_count, 0);

    // resume_session and review both reject the symlinked manifest through shared load_snapshot.
    assert_eq!(
        store.resume_session(&session.id).unwrap_err().to_string(),
        "history.incomplete_session"
    );
    assert_eq!(
        store.review(&session.id, None).unwrap_err().to_string(),
        "history.invalid_manifest"
    );

    // Non-file manifest (e.g., directory) is also rejected.
    fs::remove_file(&manifest_path).unwrap();
    fs::create_dir(&manifest_path).unwrap();
    let dir_hits = store
        .search_sessions(
            &SessionSearchQuery {
                vault: Some(vault_str.clone()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(dir_hits.len(), 1);
    assert!(!dir_hits[0].has_usable_snapshot);
    assert!(
        store
            .search_sessions(
                &SessionSearchQuery {
                    vault: Some(vault_str.clone()),
                    only_recoverable: true,
                    ..Default::default()
                },
                None,
            )
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .preview_cleanup_ended(Some(&vault_str), &[])
            .unwrap()
            .snapshot_session_count,
        0
    );
    assert_eq!(
        store.resume_session(&session.id).unwrap_err().to_string(),
        "history.incomplete_session"
    );
}
