use hortus_history::{HistoryStore, SessionRecord, SessionState};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

fn fixture() -> (tempfile::TempDir, HistoryStore, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let vault = root.path().join("vault");
    fs::create_dir(&vault).unwrap();
    fs::write(vault.join("note.md"), "baseline").unwrap();
    let store = HistoryStore::new(root.path().join("data"));
    (root, store, vault)
}

fn session_file(store: &HistoryStore, id: &str, name: &str) -> PathBuf {
    store.session_directory(id).unwrap().join(name)
}

#[test]
fn resumes_an_existing_snapshot_and_preserves_metadata() {
    let (_root, store, vault) = fixture();
    let original = store.begin(&vault, None).unwrap();
    let metadata = session_file(&store, &original.id, "session.json");
    let legacy = fs::read_to_string(metadata).unwrap();
    let record: SessionRecord = serde_json::from_str(&legacy).unwrap();
    for field in ["profile_id", "title", "updated_at_ms"] {
        assert!(
            serde_json::from_str::<serde_json::Value>(&legacy)
                .unwrap()
                .get(field)
                .is_none()
        );
    }
    assert_eq!(
        (record.profile_id, record.title, record.updated_at_ms),
        (None, None, None)
    );

    let id = &original.id;
    let bound = store
        .bind_external_session_meta(id, "acp", "external", Some("profile"), Some("Conversation"))
        .unwrap();
    assert_eq!(bound.profile_id.as_deref(), Some("profile"));
    assert_eq!(bound.title.as_deref(), Some("Conversation"));
    assert_eq!(bound.external_session_id.as_deref(), Some("external"));
    assert!(bound.updated_at_ms.is_some());
    let rebound = store.bind_external_session(id, "acp", "external").unwrap();
    assert_eq!(rebound.profile_id, bound.profile_id);
    assert_eq!(rebound.title, bound.title);

    let snapshot = store.snapshot_directory(id).unwrap();
    let manifest = fs::read(store.manifest_path(id).unwrap()).unwrap();
    fs::write(vault.join("note.md"), "changed after snapshot").unwrap();
    store.mark_running(id).unwrap();
    for state in [
        SessionState::Exited,
        SessionState::Interrupted,
        SessionState::Exited,
    ] {
        let ended = store.finish(id, state, Some(0)).unwrap();
        assert!(ended.ended_at_ms.is_some());
        let resumed = store.resume_session(id).unwrap();
        assert_eq!(resumed.id, *id);
        assert_eq!(resumed.state, SessionState::Running);
        assert_eq!(resumed.ended_at_ms, None);
        assert_eq!(resumed.exit_code, None);
        assert!(resumed.updated_at_ms >= ended.updated_at_ms);
        assert_eq!(resumed.profile_id.as_deref(), Some("profile"));
        assert_eq!(store.list(None).unwrap().len(), 1);
        assert_eq!(fs::read_dir(store.sessions_directory()).unwrap().count(), 1);
        assert_eq!(
            fs::read_dir(store.session_directory(id).unwrap())
                .unwrap()
                .filter(|entry| entry.as_ref().unwrap().file_type().unwrap().is_dir())
                .count(),
            1
        );
        assert_eq!(
            fs::read(store.manifest_path(id).unwrap()).unwrap(),
            manifest
        );
        assert_eq!(
            fs::read_to_string(snapshot.join("note.md")).unwrap(),
            "baseline"
        );
    }

    let titled = store.update_session_title(id, &"界🪴".repeat(80)).unwrap();
    assert_eq!(titled.title.as_deref(), Some("界🪴".repeat(60).as_str()));
    assert!(titled.updated_at_ms >= rebound.updated_at_ms);
    assert_eq!(store.record(id).unwrap(), titled);
    let manifest_path = store.manifest_path(id).unwrap();
    fs::write(&manifest_path, "{corrupt").unwrap();
    assert_eq!(
        store.resume_session(id).unwrap_err().to_string(),
        "history.incomplete_session"
    );
    fs::write(manifest_path, &manifest).unwrap();
    fs::remove_dir_all(snapshot).unwrap();
    assert_eq!(
        store.resume_session(id).unwrap_err().to_string(),
        "history.incomplete_session"
    );
    assert_eq!(store.record(id).unwrap(), titled);
}

#[test]
fn transcript_is_atomic_private_bounded_and_stays_out_of_the_vault() {
    let (_root, store, vault) = fixture();
    let session = store.begin(&vault, None).unwrap();
    let id = &session.id;
    assert_eq!(store.load_transcript(id).unwrap(), None);
    assert!(!store.has_transcript(id));
    let path = session_file(&store, id, "transcript.json");
    let transcript = r#"[{"kind":"user","text":"你好"}]"#;
    store.save_transcript(id, transcript).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        store.load_transcript(id).unwrap().as_deref(),
        Some(transcript)
    );
    assert!(store.has_transcript(id));
    assert_eq!(
        store
            .save_transcript(id, "[broken")
            .unwrap_err()
            .to_string(),
        "history.invalid_transcript"
    );
    let too_large = format!("\"{}\"", "x".repeat(8 * 1024 * 1024 - 1));
    assert_eq!(
        store
            .save_transcript(id, &too_large)
            .unwrap_err()
            .to_string(),
        "history.transcript_too_large"
    );
    assert_eq!(
        store.save_transcript("../", "[]").unwrap_err().to_string(),
        "history.invalid_session"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), transcript);

    // The byte ceiling is inclusive and replacement keeps the file private.
    let maximum = format!("\"{}\"", "x".repeat(8 * 1024 * 1024 - 2));
    store.save_transcript(id, &maximum).unwrap();
    assert_eq!(store.load_transcript(id).unwrap().unwrap(), maximum);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::read_dir(&vault)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>(),
        ["note.md"]
    );

    // Simulate a legacy record whose vault encompasses the app data directory.
    let mut misplaced = store.begin(&vault, None).unwrap();
    misplaced.vault = fs::canonicalize(store.data_root().parent().unwrap())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    fs::write(
        session_file(&store, &misplaced.id, "session.json"),
        serde_json::to_vec(&misplaced).unwrap(),
    )
    .unwrap();
    assert_eq!(
        store
            .save_transcript(&misplaced.id, "[]")
            .unwrap_err()
            .to_string(),
        "history.transcript_in_vault"
    );
    assert!(!store.has_transcript(&misplaced.id));
}

#[test]
fn recoverable_sessions_prefer_transcripts_then_activity_and_keep_adapters_distinct() {
    let (_root, store, vault) = fixture();
    let create = |adapter: &str, external: &str, time: i64| {
        let record = store.begin(&vault, None).unwrap();
        let mut record = store
            .bind_external_session(&record.id, adapter, external)
            .unwrap();
        record.updated_at_ms = Some(time);
        fs::write(
            session_file(&store, &record.id, "session.json"),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        record
    };
    let with_transcript = create("acp", "shared", 10);
    let older = create("acp", "duplicate", 20);
    let latest = create("acp", "duplicate", 30);
    let codex = create("codex", "shared", 40);
    create("acp", "shared", 50);
    let failed = create("acp", "failed", 60);
    store
        .finish(&failed.id, SessionState::Failed, Some(1))
        .unwrap();
    store.begin(&vault, None).unwrap();
    store.save_transcript(&with_transcript.id, "[]").unwrap();
    let vault = fs::canonicalize(&vault).unwrap();
    let listed = store.list_recoverable(vault.to_str()).unwrap();
    assert_eq!(
        listed.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        [
            codex.id.as_str(),
            latest.id.as_str(),
            with_transcript.id.as_str(),
        ]
    );
    assert_ne!(older.id, latest.id);
    assert!(
        store
            .list_recoverable(Some("/different-vault"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn bounded_transcript_compacts_both_desktop_formats_and_keeps_the_newest_items() {
    use hortus_history::trim_transcript_json;
    use serde_json::{Value, json};
    const BUDGET: usize = 8 * 1024 * 1024;
    let (_root, store, vault) = fixture();
    let record = store.begin(&vault, None).unwrap();
    let original = " { \"items\" : [] } ";
    assert_eq!(
        trim_transcript_json(original, BUDGET).unwrap(),
        (original.into(), false)
    );
    assert!(!store.save_transcript_bounded(&record.id, original).unwrap());

    let tool = "汉".repeat(1800);
    let thought = "日".repeat(1900);
    let timeline = json!({"version":1,"items":[
        {"kind":"trace_group","steps":[{"step_kind":"thought","text":thought},{"step_kind":"tool","output":tool}]},
        {"traceGroup":{"_0":{"steps":[{"tool":{"_0":{"output":tool}}},{"thought":{"_0":{"text":thought}}}]}}},
        {"kind":"assistant","text":"recent"}
    ]});
    let timeline = timeline.to_string();
    let (tools_only, _) = trim_transcript_json(&timeline, timeline.len() - 2000).unwrap();
    let tools_only: Value = serde_json::from_str(&tools_only).unwrap();
    assert!(
        tools_only["items"][0]["steps"][1]["output"]
            .as_str()
            .unwrap()
            .ends_with('…')
    );
    assert!(
        tools_only["items"][1]["traceGroup"]["_0"]["steps"][0]["tool"]["_0"]["output"]
            .as_str()
            .unwrap()
            .ends_with('…')
    );
    assert_eq!(tools_only["items"][0]["steps"][0]["text"], thought);
    let (thoughts_too, _) = trim_transcript_json(&timeline, timeline.len() - 4500).unwrap();
    let thoughts_too: Value = serde_json::from_str(&thoughts_too).unwrap();
    assert!(
        thoughts_too["items"][0]["steps"][0]["text"]
            .as_str()
            .unwrap()
            .ends_with('…')
    );
    assert!(
        thoughts_too["items"][1]["traceGroup"]["_0"]["steps"][1]["thought"]["_0"]["text"]
            .as_str()
            .unwrap()
            .ends_with('…')
    );

    let oversized = json!({"version":1,"items":[
        {"kind":"user","text":"x".repeat(BUDGET)},
        {"kind":"user","text":"recent user"},
        {"kind":"assistant","text":"recent assistant"}
    ]})
    .to_string();
    let (trimmed, true) = trim_transcript_json(&oversized, BUDGET).unwrap() else {
        panic!("expected truncation");
    };
    assert_eq!(
        trim_transcript_json(&oversized, BUDGET).unwrap(),
        (trimmed.clone(), true)
    );
    assert!(
        store
            .save_transcript_bounded(&record.id, &oversized)
            .unwrap()
    );
    let path = session_file(&store, &record.id, "transcript.json");
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(store.has_transcript(&record.id));
    let saved = store.load_transcript(&record.id).unwrap().unwrap();
    assert_eq!(saved, trimmed);
    assert!(saved.len() <= BUDGET);
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["truncated"], true);
    assert_eq!(saved["items"].as_array().unwrap().len(), 2);
    assert_eq!(saved["items"][1]["text"], "recent assistant");
    assert!(trim_transcript_json(&oversized, 2).is_err());
    assert!(trim_transcript_json("not JSON", 100).is_err());
}

#[test]
fn recovery_rejects_a_missing_snapshot_entry_and_a_replaced_type() {
    let (_root, store, vault) = fixture();
    let first = store.begin(&vault, None).unwrap();
    let second = store.begin(&vault, None).unwrap();
    store.mark_running(&first.id).unwrap();
    fs::remove_file(store.snapshot_directory(&first.id).unwrap().join("note.md")).unwrap();
    let replaced = store
        .snapshot_directory(&second.id)
        .unwrap()
        .join("note.md");
    fs::remove_file(&replaced).unwrap();
    fs::create_dir(&replaced).unwrap();
    assert_eq!(
        store.resume_session(&second.id).unwrap_err().to_string(),
        "history.incomplete_session"
    );
    assert_eq!(store.recover().unwrap(), 0);
    for record in [first, second] {
        let record = store.record(&record.id).unwrap();
        assert_eq!(record.state, SessionState::Failed);
        assert_eq!(record.error.as_deref(), Some("history.incomplete_session"));
    }
}
