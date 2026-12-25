// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use hortus_ffi::AgentSessionInfo;

fn sample_detail(
    id: &str,
    adapter: Option<&str>,
    external: Option<&str>,
    profile_id: Option<&str>,
    title: Option<&str>,
) -> AgentSessionDetailInfo {
    AgentSessionDetailInfo {
        base: AgentSessionInfo {
            id: id.into(),
            vault: "/tmp/vault".into(),
            state: "exited".into(),
            snapshot_path: "/tmp/snap".into(),
            created_at_ms: 1_700_000_000_000,
            started_at_ms: None,
            ended_at_ms: None,
            entries: 1,
            bytes: 64,
            method: "copy".into(),
            error: None,
            usable: true,
            snapshot_at_ms: 1_700_000_000_000,
            exit_code: Some(0),
        },
        adapter: adapter.map(str::to_string),
        external_session_id: external.map(str::to_string),
        profile_id: profile_id.map(str::to_string),
        title: title.map(str::to_string),
        updated_at_ms: Some(1_700_000_120_000),
        has_transcript: true,
    }
}

fn sample_item(
    id: &str,
    state: &str,
    has_usable_snapshot: bool,
    snapshot_bytes: u64,
    disk_bytes: u64,
) -> AgentHistoryItemInfo {
    let mut detail = sample_detail(
        id,
        Some("acp"),
        Some("acp-ext-123456789"),
        Some("agy-1"),
        Some("Demo Session"),
    );
    detail.base.state = state.into();
    detail.base.usable = has_usable_snapshot;
    AgentHistoryItemInfo {
        detail,
        has_usable_snapshot,
        snapshot_bytes,
        disk_bytes,
        matched_in_title: false,
        matched_snippet: None,
    }
}

#[test]
fn api_adapters_display_names_badges_and_recoverable_filtering() {
    assert_eq!(adapter_display_name("openai"), "OpenAI");
    assert_eq!(adapter_display_name("anthropic"), "Anthropic");
    assert_eq!(adapter_display_name("Anthropic"), "Anthropic");

    let mk = |id: &str, adapter: &str, ext: Option<&str>, usable_snap: bool| AgentHistoryItemInfo {
        detail: sample_detail(id, Some(adapter), ext, Some("p-api"), Some("API chat")),
        has_usable_snapshot: usable_snap,
        snapshot_bytes: 128,
        disk_bytes: 256,
        matched_in_title: false,
        matched_snippet: None,
    };
    let oa = mk("s1", "openai", Some("s1"), true);
    let ant = mk("s2", "anthropic", Some("s2"), true);
    let ant_broken = mk("s3", "anthropic", Some("s3"), false);
    assert!(is_history_item_recoverable(&oa));
    assert!(is_history_item_recoverable(&ant));
    assert!(!is_history_item_recoverable(&ant_broken));
    assert_eq!(history_badge_label(&oa.detail, &HashMap::new()), "OpenAI");
    assert_eq!(
        history_badge_label(&ant.detail, &HashMap::new()),
        "Anthropic"
    );
    let filtered = filter_recoverable_detail_sessions(vec![oa.detail, ant.detail]);
    assert_eq!(filtered.len(), 2);
}

#[test]
fn filter_recoverable_detail_sessions_and_labels_prefer_title_and_profile_name() {
    let records = vec![
        sample_detail(
            "1",
            Some("acp"),
            Some("acp-ext-123456789"),
            Some("agy-1"),
            Some("Summarize architecture"),
        ),
        sample_detail("2", Some("codex"), Some("codex-thread-99"), None, None),
        sample_detail("3", None, Some("orphan-id"), None, None),
        sample_detail("4", Some("acp"), None, None, None),
        sample_detail("5", Some("acp"), Some("   "), None, None),
        sample_detail("6", Some("terminal"), Some("term-1"), None, None),
    ];
    let filtered = filter_recoverable_detail_sessions(records);
    assert_eq!(filtered.len(), 2);
    assert_eq!(filtered[0].base.id, "1");
    assert_eq!(filtered[1].base.id, "2");
    assert_eq!(
        history_display_title(&filtered[0]),
        "Summarize architecture"
    );
    assert_eq!(history_display_title(&filtered[1]), "codex-th…");

    let names = HashMap::from([("agy-1".to_string(), "Antigravity CLI".to_string())]);
    assert_eq!(history_badge_label(&filtered[0], &names), "Antigravity CLI");
    assert_eq!(history_badge_label(&filtered[1], &names), "Codex");
    assert_eq!(short_session_id("acp-ext-123456789"), "acp-ext-…");
}

#[test]
fn format_history_bytes_uses_strict_decimal_units() {
    assert_eq!(format_history_bytes(0), "0 KB");
    assert_eq!(format_history_bytes(42), "42 B");
    assert_eq!(format_history_bytes(999), "999 B");
    assert_eq!(format_history_bytes(1_000), "1.0 KB");
    assert_eq!(format_history_bytes(9_460), "9.5 KB");
    assert_eq!(format_history_bytes(12_400), "12 KB");
    assert_eq!(format_history_bytes(1_250_000), "1.2 MB");
    assert_eq!(format_history_bytes(25_600_000), "26 MB");
    assert_eq!(format_history_bytes(1_500_000_000), "1.50 GB");
    for sample in [0, 500, 1_500, 50_000, 2_000_000, 3_000_000_000] {
        let formatted = format_history_bytes(sample);
        assert!(!formatted.contains("KiB") && !formatted.contains("MiB"));
    }
}

#[test]
fn state_filter_mappings_and_friendly_time_match_spec() {
    assert!(HistoryStateFilter::All.states().is_empty());
    assert!(!HistoryStateFilter::All.only_recoverable());
    assert!(HistoryStateFilter::Recoverable.states().is_empty());
    assert!(HistoryStateFilter::Recoverable.only_recoverable());
    assert_eq!(
        HistoryStateFilter::Running.states(),
        vec!["running", "preparing", "ready"]
    );
    assert_eq!(
        HistoryStateFilter::Ended.states(),
        vec!["exited", "interrupted"]
    );
    assert_eq!(
        HistoryStateFilter::Failed.states(),
        vec!["failed", "cancelled"]
    );

    let now = 1_700_000_000_000i64;
    assert_eq!(
        format_friendly_session_time_at(now - 30_000, now, Lang::En),
        "Just now"
    );
    assert_eq!(
        format_friendly_session_time_at(now - 30_000, now, Lang::ZhHans),
        "刚刚"
    );
    assert_ne!(
        format_friendly_session_time_at(now - 120_000, now, Lang::En),
        "Just now"
    );
}

#[test]
fn recoverability_delete_guards_and_confirmation_copy() {
    let exited_snap = sample_item("s1", "exited", true, 4_200, 5_600);
    assert!(is_history_item_recoverable(&exited_snap));
    assert!(can_delete_history_item(&exited_snap, None));
    assert!(!can_delete_history_item(&exited_snap, Some("s1")));

    let broken_snap = sample_item("s2", "exited", false, 0, 1_200);
    assert!(!is_history_item_recoverable(&broken_snap));
    assert!(can_delete_history_item(&broken_snap, None));

    let running = sample_item("s3", "running", true, 1_000, 2_000);
    let preparing = sample_item("s4", "preparing", false, 0, 100);
    assert!(!can_delete_history_item(&running, None));
    assert!(!can_delete_history_item(&preparing, None));
    assert!(build_delete_confirmation(&running, None, Lang::ZhHans).is_none());

    let del_snap_zh = build_delete_confirmation(&exited_snap, None, Lang::ZhHans).unwrap();
    assert!(del_snap_zh.has_usable_snapshot);
    assert!(del_snap_zh.message.contains("4.2 KB"));
    assert!(del_snap_zh.message.contains("5.6 KB"));
    assert!(del_snap_zh.message.contains("无法再恢复"));

    let del_plain_zh = build_delete_confirmation(&broken_snap, None, Lang::ZhHans).unwrap();
    assert!(!del_plain_zh.has_usable_snapshot);
    assert!(del_plain_zh.message.contains("不会修改你的文件夹内容"));

    assert!(
        build_cleanup_confirmation(
            AgentHistoryCleanupPreviewInfo {
                session_ids: vec![],
                session_count: 0,
                snapshot_session_count: 0,
                estimated_reclaim_bytes: 0,
                skipped_active_count: 0,
            },
            Lang::ZhHans,
        )
        .is_none()
    );
    let cleanup_zh = build_cleanup_confirmation(
        AgentHistoryCleanupPreviewInfo {
            session_ids: vec!["a".into(), "b".into()],
            session_count: 2,
            snapshot_session_count: 1,
            estimated_reclaim_bytes: 12_300,
            skipped_active_count: 1,
        },
        Lang::ZhHans,
    )
    .unwrap();
    assert!(cleanup_zh.message.contains("2 个已结束会话"));
    assert!(cleanup_zh.message.contains("12 KB"));
    assert!(cleanup_zh.message.contains("1 个包含快照"));
    assert!(cleanup_zh.message.contains("无法再恢复改动"));
    assert!(cleanup_zh.message.contains("运行中的会话将保留"));
}
