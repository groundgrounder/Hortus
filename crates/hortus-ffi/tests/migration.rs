use hortus_ffi::{DocumentIssue, WorkspaceCore};
use std::fs;
use std::process::Command;

const LEGACY_CONFIG_ENV: &str = "MARKNOTE_CONFIG_DIR";
const LEGACY_CACHE_ENV: &str = "MARKNOTE_CACHE_DIR";

#[test]
fn directory_migration_preserves_sessions_folds_and_restart_recovery_prompt() {
    let temporary = tempfile::tempdir().unwrap();
    let base = temporary.path();
    let vault = base.join("vault");
    fs::create_dir(&vault).unwrap();
    fs::write(vault.join("note.md"), "Original\n").unwrap();
    let root = vault.to_string_lossy().into_owned();
    let old_config = base.join("old-config");
    let old_cache = base.join("old-cache");
    let core = WorkspaceCore::in_directories(
        old_config.to_string_lossy().into(),
        old_cache.to_string_lossy().into(),
    )
    .unwrap();
    core.remember(root.clone(), vec!["note.md".into()], Some("note.md".into()))
        .unwrap();
    core.remember_diagram(root.clone(), "note.md".into(), 1, vec!["A".into()])
        .unwrap();
    let document = core.open_document(root, "note.md".into()).unwrap();
    document.replace(0, 0, "Draft ".into()).unwrap();
    document.checkpoint().unwrap();
    fs::write(old_config.join("config.toml"), "font_size = 18.0\n").unwrap();
    // 整体移动应连同未知配置、嵌套目录一起保留。
    fs::create_dir(old_config.join("themes")).unwrap();
    fs::write(old_config.join("themes/custom.toml"), "custom = true\n").unwrap();
    drop(document);
    drop(core);
    for restart in [false, true] {
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "migration_child"])
            .env("HORTUS_TEST_MIGRATION", &vault)
            .env("HORTUS_TEST_RESTART", if restart { "1" } else { "0" })
            .env("HORTUS_CONFIG_DIR", base.join("config"))
            .env("HORTUS_CACHE_DIR", base.join("cache"))
            .env(LEGACY_CONFIG_ENV, &old_config)
            .env(LEGACY_CACHE_ENV, &old_cache)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!old_config.exists() && !old_cache.exists());
        assert_eq!(
            fs::read_to_string(base.join("config/themes/custom.toml")).unwrap(),
            "custom = true\n"
        );
        assert_eq!(
            fs::read_dir(base.join("cache/recovery")).unwrap().count(),
            1
        );
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).unwrap(),
            "Original\n"
        );
    }
}

#[test]
fn migration_child() {
    let Some(vault) = std::env::var_os("HORTUS_TEST_MIGRATION") else {
        return;
    };
    let root = vault.to_string_lossy().into_owned();
    let core = WorkspaceCore::new().unwrap();
    assert_eq!(core.font_size().unwrap(), 18.0);
    let session: serde_json::Value = serde_json::from_str(&core.session_json().unwrap()).unwrap();
    assert_eq!(session["last_vault"], root);
    assert_eq!(session["recent"][0]["tabs"], serde_json::json!(["note.md"]));
    assert_eq!(session["recent"][0]["selected"], "note.md");
    assert_eq!(
        core.collapsed_nodes(root.clone(), "note.md".into(), 1)
            .unwrap(),
        ["A"]
    );
    let document = core.open_document(root, "note.md".into()).unwrap();
    assert_eq!(document.initial().unwrap().issue, DocumentIssue::Recovery);
    if std::env::var("HORTUS_TEST_RESTART").unwrap() == "1" {
        document.recover(true).unwrap();
        assert_eq!(document.snapshot().unwrap().text, "Draft Original\n");
    }
}

#[test]
fn complete_session_snapshot_keeps_views_across_exit_and_restart() {
    let temporary = tempfile::tempdir().unwrap();
    let vault = temporary.path().join("vault");
    fs::create_dir(&vault).unwrap();
    let root = vault.to_string_lossy().into_owned();
    let core = WorkspaceCore::in_directories(
        temporary.path().join("config").to_string_lossy().into(),
        temporary.path().join("cache").to_string_lossy().into(),
    )
    .unwrap();
    let snapshot = serde_json::json!({
        "last_vault": root,
        "recent": [{
            "path": root,
            "tabs": ["a.md", "b.md"],
            "selected": "b.md",
            "views": {
                "a.md": "editing",
                "b.md": "reading"
            }
        }],
        "windows": [],
        "diagrams": []
    });
    core.save_window_session(snapshot.to_string()).unwrap();

    // 退出时使用同一入口，重启读取到的视图模式保持不变。
    let session: serde_json::Value = serde_json::from_str(&core.session_json().unwrap()).unwrap();
    assert_eq!(session["recent"][0]["views"]["a.md"], "editing");
    assert_eq!(session["recent"][0]["views"]["b.md"], "reading");
    assert_eq!(session["last_vault"], root);

    // 只更新标签与选择的旧入口也不再清空已存视图模式。
    core.remember(root.clone(), vec!["b.md".into()], Some("b.md".into()))
        .unwrap();
    let session: serde_json::Value = serde_json::from_str(&core.session_json().unwrap()).unwrap();
    assert_eq!(session["recent"][0]["views"]["a.md"], "editing");
    assert_eq!(session["recent"][0]["tabs"], serde_json::json!(["b.md"]));
}

#[test]
fn clear_recent_persists_across_core_instances() {
    let temp = tempfile::tempdir().unwrap();
    let path = |name| temp.path().join(name).to_string_lossy().into_owned();
    let open = || {
        WorkspaceCore::in_directories_with_data(path("config"), path("cache"), path("data"))
            .unwrap()
    };
    let core = open();
    let root = path("notes");
    fs::create_dir(&root).unwrap();
    core.remember(root.clone(), vec!["note.md".into()], Some("note.md".into()))
        .unwrap();
    core.remember_diagram(root.clone(), "note.md".into(), 1, vec!["A".into()])
        .unwrap();

    let read = |core: &WorkspaceCore| -> serde_json::Value {
        serde_json::from_str(&core.session_json().unwrap()).unwrap()
    };
    let mut expected = read(&core);
    expected["default_visible"] = serde_json::json!({ "left": false });
    core.save_window_session(expected.to_string()).unwrap();
    expected["recent"] = serde_json::json!([]);
    core.clear_recent().unwrap();
    drop(core);

    let core = open();
    assert_eq!(read(&core), expected);
    core.remember(root.clone(), vec![], None).unwrap();
    assert_eq!(read(&core)["recent"][0]["path"], root);
}
