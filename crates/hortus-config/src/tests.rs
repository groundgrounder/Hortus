use super::*;
use crate::agent_discovery::{
    build_search_paths, resolve_custom_agent_shell, resolve_executable_in,
    resolve_executable_with_paths,
};
use crate::atomic_io::{RETAINED_LAUNCH_GUIDES, write_launch_guide};
use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, UNIX_EPOCH};

fn make_executable(path: &Path) {
    fs::write(path, b"#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn resolved(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

#[test]
fn bare_commands_resolve_to_the_verified_absolute_file() {
    let root = tempfile::TempDir::new().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let tool = bin.join("hortus-test-agent");
    make_executable(&tool);
    // 空项与相对 PATH 项按进程 cwd 解析，和实际 exec 对象可能不同，必须跳过。
    let search =
        std::ffi::OsString::from(format!(":relative-dir:.:{}:also-relative", bin.display()));
    assert_eq!(
        resolve_executable_in("hortus-test-agent", Some(&search)).unwrap(),
        resolved(&tool)
    );

    // 唯一命中在相对项里时不返回相对 executable。
    let relative_only = std::ffi::OsString::from(format!("relative-dir:{}", bin.display()));
    fs::remove_file(&tool).unwrap();
    assert_eq!(
        resolve_executable_in("hortus-test-agent", Some(&relative_only))
            .unwrap_err()
            .to_string(),
        "agent.not_found"
    );

    // 绝对路径命中同样返回规范化后的同一文件。
    make_executable(&tool);
    let link = root.path().join("link-agent");
    std::os::unix::fs::symlink(&tool, &link).unwrap();
    assert_eq!(
        resolve_executable_in(link.to_str().unwrap(), None).unwrap(),
        resolved(&tool)
    );
}

#[test]
fn directories_and_unverifiable_targets_are_rejected() {
    let root = tempfile::TempDir::new().unwrap();
    let directory = root.path().join("directory");
    fs::create_dir(&directory).unwrap();
    assert_eq!(
        resolve_executable_in(directory.to_str().unwrap(), None)
            .unwrap_err()
            .to_string(),
        "agent.not_executable"
    );

    let plain = root.path().join("plain");
    fs::write(&plain, b"text\n").unwrap();
    assert_eq!(
        resolve_executable_in(plain.to_str().unwrap(), None)
            .unwrap_err()
            .to_string(),
        "agent.not_executable"
    );

    let dangling = root.path().join("dangling");
    std::os::unix::fs::symlink(root.path().join("missing"), &dangling).unwrap();
    assert_eq!(
        resolve_executable_in(dangling.to_str().unwrap(), None)
            .unwrap_err()
            .to_string(),
        "agent.not_found"
    );
}

fn entries(paths: &std::ffi::OsStr) -> Vec<PathBuf> {
    std::env::split_paths(paths).collect()
}

#[test]
fn search_paths_merge_process_login_and_common_directories_in_order() {
    let process = std::ffi::OsString::from("/process/bin:/shared/bin:relative:.:");
    let login = std::ffi::OsString::from("/login/bin:/shared/bin:/opt/homebrew/bin");
    let merged = build_search_paths(
        Some(&process),
        Some(&login),
        Some(Path::new("/Users/tester")),
        true,
    );
    assert_eq!(
        entries(&merged),
        vec![
            PathBuf::from("/process/bin"),
            PathBuf::from("/shared/bin"),
            PathBuf::from("/login/bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/opt/homebrew/sbin"),
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/Users/tester/.local/bin"),
            PathBuf::from("/Users/tester/.cargo/bin"),
            PathBuf::from("/Users/tester/.npm-global/bin"),
            PathBuf::from("/Users/tester/.bun/bin"),
            PathBuf::from("/Users/tester/.opencode/bin"),
            PathBuf::from("/Users/tester/.volta/bin"),
            PathBuf::from("/Users/tester/.claude/local"),
            PathBuf::from("/Users/tester/.hermes/bin"),
            PathBuf::from("/Users/tester/.mise/shims"),
            PathBuf::from("/Users/tester/.asdf/shims"),
            PathBuf::from("/Users/tester/.fnm/aliases/default/bin"),
            PathBuf::from("/Users/tester/.pnpm"),
            #[cfg(target_os = "macos")]
            PathBuf::from("/Users/tester/Library/pnpm"),
        ]
    );

    // 关闭常见目录后只保留显式来源；相对项始终跳过。
    let merged = build_search_paths(Some(&process), None, None, false);
    assert_eq!(
        entries(&merged),
        vec![PathBuf::from("/process/bin"), PathBuf::from("/shared/bin")]
    );
    assert!(build_search_paths(None, None, None, false).is_empty());
}

#[test]
fn combined_paths_resolve_only_inside_the_injected_search() {
    let root = tempfile::TempDir::new().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let tool = bin.join("hortus-test-agent");
    make_executable(&tool);
    let search = build_search_paths(None, Some(bin.as_os_str()), None, false);
    assert_eq!(
        resolve_executable_with_paths("hortus-test-agent", Some(&search)).unwrap(),
        resolved(&tool)
    );
    fs::remove_file(&tool).unwrap();
    assert_eq!(
        resolve_executable_with_paths("hortus-test-agent", Some(&search))
            .unwrap_err()
            .to_string(),
        "agent.not_found"
    );
}

#[test]
fn discovery_lists_only_executable_presets_without_running_them() {
    let root = tempfile::TempDir::new().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let marker = root.path().join("trap-marker");
    for preset in AGENT_PRESETS {
        let path = bin.join(preset.binary_name);
        fs::write(
            &path,
            format!("#!/bin/sh\nprintf '%s' ran > '{}'\n", marker.display()),
        )
        .unwrap();
        #[cfg(unix)]
        fs::set_permissions(
            &path,
            fs::Permissions::from_mode(if preset.id == "aider" { 0o644 } else { 0o755 }),
        )
        .unwrap();
    }
    // `codex` 指向同一真实文件时只保留先出现的预设。
    fs::remove_file(bin.join("codex")).unwrap();
    std::os::unix::fs::symlink(bin.join("omp"), bin.join("codex")).unwrap();
    // 无效的相对目录不参与解析。
    let search = std::ffi::OsString::from(format!("relative-dir:{}", bin.display()));
    let store = Store::open(Directories {
        config: root.path().join("config"),
        cache: root.path().join("cache"),
        data: root.path().join("data"),
    })
    .unwrap();
    let agents = store.discover_agents_in(Some(&search));
    assert_eq!(
        agents
            .iter()
            .map(|agent| agent.id.as_str())
            .collect::<Vec<_>>(),
        vec!["omp", "claude", "gemini", "opencode", "goose"]
    );
    assert!(agents.iter().all(|agent| {
        agent
            .suggested_args
            .iter()
            .any(|arg| arg.contains("{guide}"))
    }));
    assert_eq!(
        agents[0].executable,
        resolved(&bin.join("omp")),
        "executable must be the canonical target"
    );
    assert!(!marker.exists(), "discovery must never execute a preset");
}

#[test]
fn protocol_discovery_is_canonical_read_only_and_keeps_legacy_config() {
    let root = tempfile::tempdir().unwrap();
    let store = diagram_store(&root);
    let bin = root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let marker = root.path().join("ran");
    for binary in [
        "agy",
        "omp",
        "codex",
        "claude-agent-acp",
        "opencode",
        "hermes",
        "pi-acp",
        "gemini",
        "copilot",
        "kimi",
        "qwen",
        "goose",
        "kiro-cli",
    ] {
        let path = bin.join(binary);
        fs::write(&path, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(bin.join("claude"), "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(bin.join("claude"), fs::Permissions::from_mode(0o755)).unwrap();

    fs::write(
        store.config_path(),
        format!(
            "[agent]\ncommand = \"{}\"\nargs = [\"{{guide}}\"]\n",
            bin.join("claude").display()
        ),
    )
    .unwrap();
    let legacy = store.agent_launch().unwrap();
    assert_eq!(legacy.executable, resolved(&bin.join("claude")));
    assert!(legacy.args[0].contains("Hortus"));

    let discover = || store.discover_protocol_agents_in(Some(bin.as_os_str()));
    let agents = discover();
    assert_eq!(agents.len(), 13);
    for (agent, (id, name, adapter, args)) in agents.iter().zip([
        ("agy", "Antigravity CLI", "acp", &["acp", "--stdio"][..]),
        ("omp", "OMP", "acp", &["--mode=acp"][..]),
        ("codex", "Codex", "codex", &["app-server", "--stdio"][..]),
        ("claude-code", "Claude Code", "acp", &[][..]),
        ("opencode", "OpenCode", "acp", &["acp"][..]),
        ("hermes", "Hermes", "acp", &["acp"][..]),
        ("pi", "Pi", "acp", &[][..]),
        ("gemini", "Gemini CLI", "acp", &["--acp"][..]),
        ("copilot", "GitHub Copilot", "acp", &["--acp"][..]),
        ("kimi", "Kimi CLI", "acp", &["acp"][..]),
        ("qwen", "Qwen Code", "acp", &["--acp"][..]),
        ("goose", "Goose", "acp", &["acp"][..]),
        ("kiro", "Kiro CLI", "acp", &["acp"][..]),
    ]) {
        assert_eq!(agent.id, id);
        assert_eq!(agent.display_name, name);
        assert_eq!(
            agent.binary_name,
            match id {
                "claude-code" => "claude-agent-acp",
                "kiro" => "kiro-cli",
                "pi" => "pi-acp",
                other => other,
            }
        );
        assert_eq!(agent.adapter, adapter);
        assert_eq!(agent.suggested_args, args);
        let executable_name = match id {
            "claude-code" => "claude-agent-acp",
            "kiro" => "kiro-cli",
            "pi" => "pi-acp",
            other => other,
        };
        assert_eq!(agent.executable, resolved(&bin.join(executable_name)));
    }
    fs::remove_file(bin.join("omp")).unwrap();
    std::os::unix::fs::symlink("agy", bin.join("omp")).unwrap();
    let agents = discover();
    assert_eq!(
        agents
            .iter()
            .map(|agent| agent.id.as_str())
            .collect::<Vec<_>>(),
        [
            "agy",
            "codex",
            "claude-code",
            "opencode",
            "hermes",
            "pi",
            "gemini",
            "copilot",
            "kimi",
            "qwen",
            "goose",
            "kiro"
        ]
    );
    assert!(!marker.exists());
}

#[test]
fn protocol_presets_are_thirteen_unique_entries_in_stable_order() {
    let ids: Vec<_> = protocol_agent_presets()
        .iter()
        .map(|preset| preset.id)
        .collect();
    assert_eq!(
        ids,
        [
            "agy",
            "omp",
            "codex",
            "claude-code",
            "opencode",
            "hermes",
            "pi",
            "gemini",
            "copilot",
            "kimi",
            "qwen",
            "goose",
            "kiro"
        ]
    );
    assert_eq!(
        ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
        13
    );
}

fn diagram_store(root: &tempfile::TempDir) -> Store {
    Store::open(Directories {
        config: root.path().join("config"),
        cache: root.path().join("cache"),
        data: root.path().join("data"),
    })
    .unwrap()
}

fn diagram_entry(store: &Store, vault: &str, note: &str, block: u32) -> Option<DiagramState> {
    store
        .session()
        .unwrap()
        .diagrams
        .into_iter()
        .find(|s| s.vault == vault && s.note == note && s.block == block)
}

#[test]
fn legacy_session_without_focus_fields_still_loads() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);
    fs::write(
        store.directories.cache.join("session.toml"),
        "[[diagrams]]\nvault = \"/v\"\nnote = \"n.md\"\nblock = 1\ncollapsed = [\"a\"]\n",
    )
    .unwrap();
    let entry = diagram_entry(&store, "/v", "n.md", 1).unwrap();
    assert_eq!(entry.collapsed, vec!["a"]);
    assert_eq!(entry.focus_scale, None);
    assert_eq!(entry.focus_offset_x, None);
    assert_eq!(entry.focus_offset_y, None);
}

#[test]
fn collapsed_and_focus_fields_do_not_erase_each_other() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);
    store
        .remember_diagram(DiagramState {
            vault: "/v".into(),
            note: "n.md".into(),
            block: 1,
            collapsed: vec!["root".into()],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        diagram_entry(&store, "/v", "n.md", 1).unwrap().collapsed,
        vec!["root"]
    );

    store
        .remember_diagram_focus(
            "/v".into(),
            "n.md".into(),
            1,
            Some(2.5),
            Some(-40.0),
            Some(12.0),
        )
        .unwrap();
    let entry = diagram_entry(&store, "/v", "n.md", 1).unwrap();
    assert_eq!(entry.collapsed, vec!["root"], "focus write keeps collapse");
    assert_eq!(entry.focus_scale, Some(2.5));
    assert_eq!(entry.focus_offset_x, Some(-40.0));
    assert_eq!(entry.focus_offset_y, Some(12.0));

    // 展开全部节点后只更新折叠字段，专注视图位置仍然保留。
    store
        .remember_diagram(DiagramState {
            vault: "/v".into(),
            note: "n.md".into(),
            block: 1,
            collapsed: vec![],
            ..Default::default()
        })
        .unwrap();
    let entry = diagram_entry(&store, "/v", "n.md", 1).expect("focus keeps the entry");
    assert!(entry.collapsed.is_empty());
    assert_eq!(entry.focus_scale, Some(2.5));
}

#[test]
fn diagram_state_migrates_with_note_and_folder_renames() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);
    for (note, block, collapsed) in [
        ("note.md", 1, vec!["a".to_owned()]),
        ("docs/inside.md", 2, vec!["b".to_owned()]),
        ("docs/deep/leaf.md", 3, vec!["c".to_owned()]),
        ("other.md", 1, vec!["d".to_owned()]),
    ] {
        store
            .remember_diagram(DiagramState {
                vault: "/v".into(),
                note: note.into(),
                block,
                collapsed,
                ..Default::default()
            })
            .unwrap();
    }
    store
        .remember_diagram_focus(
            "/v".into(),
            "docs/inside.md".into(),
            2,
            Some(2.0),
            Some(10.0),
            Some(-4.0),
        )
        .unwrap();

    store
        .rename_diagram_state("/v", "note.md", "renamed.md", false)
        .unwrap();
    assert!(diagram_entry(&store, "/v", "note.md", 1).is_none());
    assert_eq!(
        diagram_entry(&store, "/v", "renamed.md", 1)
            .unwrap()
            .collapsed,
        vec!["a"]
    );

    store
        .rename_diagram_state("/v", "docs", "papers", true)
        .unwrap();
    let inside = diagram_entry(&store, "/v", "papers/inside.md", 2).unwrap();
    assert_eq!(inside.collapsed, vec!["b"]);
    assert_eq!(inside.focus_scale, Some(2.0));
    assert_eq!(
        diagram_entry(&store, "/v", "papers/deep/leaf.md", 3)
            .unwrap()
            .collapsed,
        vec!["c"]
    );
    assert!(diagram_entry(&store, "/v", "docs/inside.md", 2).is_none());
    // 其他笔记不被文件夹迁移影响。
    assert!(diagram_entry(&store, "/v", "other.md", 1).is_some());

    store.remove_diagram_state("/v", "papers", true).unwrap();
    assert!(diagram_entry(&store, "/v", "papers/inside.md", 2).is_none());
    assert!(diagram_entry(&store, "/v", "papers/deep/leaf.md", 3).is_none());
    assert!(diagram_entry(&store, "/v", "renamed.md", 1).is_some());
    assert!(diagram_entry(&store, "/v", "other.md", 1).is_some());
}

#[test]
fn renamed_diagram_state_merges_an_existing_target_entry() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);
    store
        .remember_diagram(DiagramState {
            vault: "/v".into(),
            note: "old.md".into(),
            block: 1,
            collapsed: vec!["a".into(), "b".into()],
            ..Default::default()
        })
        .unwrap();
    store
        .remember_diagram(DiagramState {
            vault: "/v".into(),
            note: "new.md".into(),
            block: 1,
            collapsed: vec!["b".into(), "c".into()],
            ..Default::default()
        })
        .unwrap();
    store
        .remember_diagram_focus(
            "/v".into(),
            "new.md".into(),
            1,
            Some(1.5),
            Some(4.0),
            Some(8.0),
        )
        .unwrap();
    store
        .rename_diagram_state("/v", "old.md", "new.md", false)
        .unwrap();
    let merged = diagram_entry(&store, "/v", "new.md", 1).unwrap();
    assert_eq!(merged.collapsed, vec!["a", "b", "c"]);
    assert_eq!(merged.focus_scale, Some(1.5));
    assert!(diagram_entry(&store, "/v", "old.md", 1).is_none());
}

#[test]
fn entry_is_removed_only_when_no_state_remains() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);
    store
        .remember_diagram(DiagramState {
            vault: "/v".into(),
            note: "n.md".into(),
            block: 1,
            collapsed: vec!["a".into()],
            ..Default::default()
        })
        .unwrap();
    store
        .remember_diagram(DiagramState {
            vault: "/v".into(),
            note: "n.md".into(),
            block: 1,
            collapsed: vec![],
            ..Default::default()
        })
        .unwrap();
    assert!(diagram_entry(&store, "/v", "n.md", 1).is_none());
}

#[test]
fn agent_profiles_round_trip_preserves_comments_and_legacy_fallback() {
    let root = tempfile::TempDir::new().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let codex = bin.join("codex");
    let claude = bin.join("claude");
    make_executable(&codex);
    make_executable(&claude);

    let store = diagram_store(&root);
    let initial = format!(
        "# 顶部自定义注释\nfont_size = 16.0\ndefault_view = \"reading\"\nunknown_flag = true\n\n[agent]\ncommand = \"{}\"\nargs = [\"{{guide}}\"]\n\n[[vault]]\npath = \"/tmp/example\"\nfont_size = 18.0\n",
        codex.display()
    );
    fs::write(store.config_path(), &initial).unwrap();

    // 1. Legacy [agent] without [[agent.profiles]] works seamlessly.
    let cfg = store.editable_config().unwrap();
    assert!(cfg.agent_configured);
    assert!(cfg.agent_profiles.is_empty());
    let launch = store.agent_launch().unwrap();
    assert_eq!(launch.executable, resolved(&codex));
    assert!(launch.args[0].contains("Hortus"));
    assert_eq!(
        store
            .agent_launch_for_profile_with_paths(Some("missing"), None)
            .unwrap_err()
            .to_string(),
        "agent.profile_not_found"
    );

    // 2. Save multiple [[agent.profiles]] and switch default_profile.
    let profiles = vec![
        AgentProfile {
            id: "codex".into(),
            name: "Codex".into(),
            command: codex.to_string_lossy().into_owned(),
            args: vec!["{guide}".into()],
            ..AgentProfile::default()
        },
        AgentProfile {
            id: "claude".into(),
            name: "Claude Code".into(),
            command: claude.to_string_lossy().into_owned(),
            args: vec!["--append-system-prompt".into(), "{guide}".into()],
            ..AgentProfile::default()
        },
    ];
    let saved = store
        .save_config_with_profiles(
            &EditableConfigInput {
                settings: cfg.settings.clone(),
                agent_command: None,
                agent_args: vec![],
            },
            &profiles,
            Some("claude"),
            Some(&cfg.digest),
        )
        .unwrap();
    assert_eq!(saved.agent_profiles.len(), 2);
    assert_eq!(saved.agent_default_profile.as_deref(), Some("claude"));
    assert_eq!(
        saved.agent_command.as_deref(),
        Some(claude.to_string_lossy().as_ref())
    );

    // Comments, unknown keys, and [[vault]] must remain intact.
    let raw = fs::read_to_string(store.config_path()).unwrap();
    assert!(raw.contains("# 顶部自定义注释"));
    assert!(raw.contains("unknown_flag = true"));
    assert!(raw.contains("[[vault]]"));
    assert!(raw.contains("path = \"/tmp/example\""));

    // Default launch resolves "claude"; explicit profile_id resolves "codex".
    let default_launch = store.agent_launch().unwrap();
    assert_eq!(default_launch.executable, resolved(&claude));
    let codex_launch = store
        .agent_launch_for_profile_with_paths(Some("codex"), None)
        .unwrap();
    assert_eq!(codex_launch.executable, resolved(&codex));
}

#[test]
fn saving_profiles_preserves_comments_and_unknown_keys_by_id() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);
    fs::write(
        store.config_path(),
        r#"font_size = 15.0

[agent]
default_profile = "alpha"

# Alpha header
[[agent.profiles]] # Alpha inline
id = "alpha"
name = "Alpha"
command = "codex" # Alpha command
args = [
    "--alpha", # Keep argument note
    "{guide}",
] # Alpha arguments
extra = "keep-alpha"

[agent.profiles.extra_table] # Alpha custom section
value = "belongs-to-alpha"

# Beta header
[[agent.profiles]]
id = "beta"
name = "Beta"
command = "claude" # Beta command
args = ["{guide}"]
extra = "keep-beta"

# Obsolete header
[[agent.profiles]]
id = "old"
name = "Old"
command = "old"
args = ["{guide}"]

[[vault]]
path = "/tmp/example"
"#,
    )
    .unwrap();
    let save = |mut config: EditableConfig, profiles: &[AgentProfile]| {
        config.settings.font_size += 1.0;
        store
            .save_config_with_profiles(
                &EditableConfigInput {
                    settings: config.settings,
                    agent_command: config.agent_command,
                    agent_args: config.agent_args,
                },
                profiles,
                Some("alpha"),
                Some(&config.digest),
            )
            .unwrap()
    };
    let check_retained = |command: &str| {
        let text = fs::read_to_string(store.config_path()).unwrap();
        for expected in [
            "# Alpha header\n[[agent.profiles]] # Alpha inline\nid = \"alpha\"",
            "# Beta header\n[[agent.profiles]]\nid = \"beta\"",
            "\"--alpha\", # Keep argument note",
            "] # Alpha arguments",
            "extra = \"keep-alpha\"",
            "extra = \"keep-beta\"",
            "command = \"claude\" # Beta command",
            "[[vault]]\npath = \"/tmp/example\"",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in {text}");
        }
        assert!(text.contains(&format!("command = \"{command}\" # Alpha command")));
        let parsed = text.parse::<toml_edit::DocumentMut>().unwrap();
        let entries = parsed["agent"]["profiles"].as_array_of_tables().unwrap();
        for entry in entries {
            if entry["id"].as_str() == Some("alpha") {
                assert_eq!(
                    entry["extra_table"]["value"].as_str(),
                    Some("belongs-to-alpha")
                );
            } else {
                assert!(entry.get("extra_table").is_none());
            }
        }
        assert!(text.contains("[agent.profiles.extra_table] # Alpha custom section"));
        text
    };
    let initial = store.editable_config().unwrap();
    let mut profiles = initial.agent_profiles.clone();
    let saved = save(initial, &profiles);
    check_retained("codex");

    profiles[0].command = "codex-next".into();
    let saved = save(saved, &profiles);
    check_retained("codex-next");

    profiles.pop();
    profiles.swap(0, 1);
    profiles.push(AgentProfile {
        id: "new".into(),
        name: "New".into(),
        command: "new-agent".into(),
        args: vec!["{guide}".into()],
        ..AgentProfile::default()
    });
    let saved = save(saved, &profiles);
    assert_eq!(
        saved
            .agent_profiles
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["beta", "alpha", "new"]
    );
    assert!(!check_retained("codex-next").contains("# Obsolete header"));
}

#[test]
fn empty_agent_table_has_no_command_diagnostic() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);
    for text in [
        "[agent]\n# No command\n",
        "[agent]\nextra = true\nprofiles = []\n",
    ] {
        fs::write(store.config_path(), format!("font_size = 15.0\n{text}")).unwrap();
        let config = store.editable_config().unwrap();
        assert!(!config.agent_configured);
        assert!(config.diagnostics.is_empty(), "{:?}", config.diagnostics);
    }
}

#[test]
fn custom_agent_launch_writes_readonly_guide_in_cache_and_tracks_history() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);

    // Rejects empty and NUL commands.
    assert_eq!(
        store
            .prepare_custom_agent_launch("   ", None)
            .unwrap_err()
            .to_string(),
        "agent.command_missing"
    );
    assert_eq!(
        store
            .prepare_custom_agent_launch("echo \0 bad", None)
            .unwrap_err()
            .to_string(),
        "agent.invalid_argument"
    );

    let launch = store
        .prepare_custom_agent_launch("codex --model o3", None)
        .unwrap();
    assert!(!launch.executable.is_empty());
    assert_eq!(launch.args, vec!["-lc", "codex --model o3"]);
    // Guide text is NEVER concatenated into the shell command line.
    assert!(!launch.args[1].contains('\n'));
    let guide_path = PathBuf::from(&launch.guide_file);
    assert!(guide_path.starts_with(&store.directories.cache));
    assert!(guide_path.exists());
    let guide_content = fs::read_to_string(&guide_path).unwrap();
    assert_eq!(guide_content, AGENT_GUIDE);
    #[cfg(unix)]
    {
        let mode = fs::metadata(&guide_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o444, "guide file must be read-only");
    }
    let override_guide = "# Alternate guide\n";
    store.save_agent_guide(override_guide).unwrap();
    let second = store
        .prepare_custom_agent_launch("claude --print", None)
        .unwrap();
    assert_ne!(second.guide_file, launch.guide_file);
    assert_eq!(fs::read_to_string(&guide_path).unwrap(), AGENT_GUIDE);
    assert_eq!(
        fs::read_to_string(&second.guide_file).unwrap(),
        override_guide
    );
    assert_eq!(
        fs::metadata(&second.guide_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o444
    );

    // History deduplicates and caps at 12 entries (most recent first).
    for i in 1..=15 {
        store
            .record_custom_agent_command(&format!("cmd-{i}"))
            .unwrap();
    }
    let history = store.record_custom_agent_command("cmd-10").unwrap();
    assert_eq!(history.len(), 12);
    assert_eq!(history[0], "cmd-10");
    assert_eq!(history[1], "cmd-15");
    assert_eq!(
        history
            .iter()
            .filter(|item| item.as_str() == "cmd-10")
            .count(),
        1
    );
    assert!(
        store
            .directories
            .cache
            .join("agent-custom-history.json")
            .exists()
    );
}

#[test]
fn launch_guide_cleanup_retains_newest_and_protects_recent_files() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);
    let directory = store.directories.cache.join("agent-guides");
    fs::create_dir_all(&directory).unwrap();
    for i in 0..40 {
        let path = directory.join(format!("guide-old-{i}.md"));
        let mut file = fs::File::create(path).unwrap();
        file.write_all(b"# Old guide\n").unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(i + 10))
            .unwrap();
        file.set_permissions(fs::Permissions::from_mode(0o444))
            .unwrap();
    }
    let extra = directory.join("unrelated.md");
    fs::write(&extra, "Keep").unwrap();
    fs::set_permissions(&extra, fs::Permissions::from_mode(0o444)).unwrap();

    let launch = store.prepare_custom_agent_launch("first", None).unwrap();
    assert_eq!(
        fs::read_dir(&directory).unwrap().count(),
        RETAINED_LAUNCH_GUIDES + 1
    );
    assert!(!directory.join("guide-old-0.md").exists());
    assert!(directory.join("guide-old-39.md").exists());
    assert_eq!(fs::read_to_string(&extra).unwrap(), "Keep");

    let recent: Vec<_> = (0..RETAINED_LAUNCH_GUIDES)
        .map(|_| write_launch_guide(&directory, b"# Recent guide\n").unwrap())
        .collect();
    store.prepare_custom_agent_launch("next", None).unwrap();
    assert!(Path::new(&launch.guide_file).exists());
    assert!(recent.iter().all(|path| path.exists()));
    assert!(!directory.join("guide-old-39.md").exists());
}

#[test]
fn explicit_color_scheme_distinguishes_absent_valid_and_invalid() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);
    let path = store.config_path();
    fs::remove_file(&path).unwrap();
    assert_eq!(store.explicit_color_scheme().unwrap(), None);
    for text in [
        "font_size = 15.0",
        "# color_scheme = \"dark\"",
        "[extra]\ncolor_scheme = \"dark\"",
    ] {
        fs::write(&path, text).unwrap();
        assert_eq!(store.explicit_color_scheme().unwrap(), None, "{text}");
    }
    for (text, value) in [
        ("color_scheme = \"system\"", "system"),
        ("\"color_scheme\" = \"system\"", "system"),
        ("color_scheme = \" dark \"", "dark"),
        ("color_scheme = \"light\"", "light"),
    ] {
        fs::write(&path, text).unwrap();
        assert_eq!(
            store.explicit_color_scheme().unwrap().as_deref(),
            Some(value)
        );
    }
    for text in [
        "color_scheme = \"neon\"",
        "color_scheme = \" \"",
        "color_scheme = false",
    ] {
        fs::write(&path, text).unwrap();
        assert_eq!(
            store.explicit_color_scheme().unwrap_err().to_string(),
            "config.color_scheme_invalid"
        );
    }
    assert!(store.color_scheme().is_err());
}

#[test]
fn color_scheme_roundtrip_preserves_comments_and_rejects_invalid() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);
    let original = "\
# 顶部外观注释
font_size = 15.0
default_view = \"reading\"
unknown_flag = \"keep\"

[agent]
default_profile = \"codex\"
command = \"codex\"
args = [\"{guide}\"]

[[agent.profiles]]
id = \"codex\"
name = \"Codex\"
command = \"codex\"
args = [\"{guide}\"]

[[vault]]
path = \"/tmp/example\"
font_size = 17.0
";
    fs::write(store.config_path(), original).unwrap();
    assert_eq!(store.color_scheme().unwrap(), "system");

    store.save_color_scheme("dark").unwrap();
    assert_eq!(store.color_scheme().unwrap(), "dark");

    store.save_color_scheme("light").unwrap();
    assert_eq!(store.color_scheme().unwrap(), "light");

    store.save_color_scheme("   ").unwrap();
    assert_eq!(store.color_scheme().unwrap(), "system");

    let err = store.save_color_scheme("neon").unwrap_err();
    assert_eq!(err.to_string(), "config.color_scheme_invalid");

    let raw = fs::read_to_string(store.config_path()).unwrap();
    assert!(raw.contains("# 顶部外观注释"));
    assert!(raw.contains("unknown_flag = \"keep\""));
    assert!(raw.contains("[[agent.profiles]]"));
    assert!(raw.contains("[[vault]]"));
    assert!(raw.contains("color_scheme = \"system\""));
}

#[test]
fn save_color_scheme_with_digests_matches_before_and_after_editable_config() {
    let root = tempfile::TempDir::new().unwrap();
    let store = diagram_store(&root);
    let initial = store.editable_config().unwrap();

    let (before_dark, after_dark) = store.save_color_scheme_with_digests("dark").unwrap();
    assert_eq!(before_dark, initial.digest);
    let after_dark_cfg = store.editable_config().unwrap();
    assert_eq!(after_dark, after_dark_cfg.digest);
    assert_ne!(before_dark, after_dark);

    let (before_same, after_same) = store.save_color_scheme_with_digests("dark").unwrap();
    assert_eq!(before_same, after_dark);
    assert_eq!(after_same, after_dark);

    let (before_light, after_light) = store.save_color_scheme_with_digests("light").unwrap();
    assert_eq!(before_light, after_dark);
    let after_light_cfg = store.editable_config().unwrap();
    assert_eq!(after_light, after_light_cfg.digest);
    assert_ne!(before_light, after_light);

    let err = store.save_color_scheme_with_digests("neon").unwrap_err();
    assert_eq!(err.to_string(), "config.color_scheme_invalid");
    assert_eq!(store.editable_config().unwrap().digest, after_light);
}

#[test]
fn custom_agent_shell_fallback_handles_missing_and_nonexistent() {
    #[cfg(target_os = "macos")]
    let expected = "/bin/zsh";
    #[cfg(not(target_os = "macos"))]
    let expected = "/bin/sh";

    assert_eq!(resolve_custom_agent_shell(None), expected);
    assert_eq!(resolve_custom_agent_shell(Some("")), expected);
    assert_eq!(resolve_custom_agent_shell(Some("   ")), expected);
    assert_eq!(
        resolve_custom_agent_shell(Some("/nonexistent/hortus-missing-shell")),
        expected
    );
    let root = tempfile::TempDir::new().unwrap();
    let nonexecutable = root.path().join("not-executable");
    fs::write(&nonexecutable, b"data").unwrap();
    for value in [
        ".",
        root.path().to_str().unwrap(),
        nonexecutable.to_str().unwrap(),
    ] {
        assert_eq!(resolve_custom_agent_shell(Some(value)), expected);
    }
    if Path::new("/bin/sh").exists() {
        assert_eq!(resolve_custom_agent_shell(Some("/bin/sh")), "/bin/sh");
    }
}

#[test]
fn layout_validate_accepts_agent_and_rejects_duplicate_agent() {
    let mut regions = BTreeMap::new();
    regions.insert(
        "left".into(),
        RegionLayout {
            groups: vec![PanelGroup {
                id: "left-main".into(),
                tabs: vec!["files".into(), "search".into(), "tags".into()],
                selected: "files".into(),
            }],
            visible: None,
            size: 260.0,
        },
    );
    regions.insert(
        "right".into(),
        RegionLayout {
            groups: vec![PanelGroup {
                id: "right-main".into(),
                tabs: vec![
                    "outline".into(),
                    "backlinks".into(),
                    "changes".into(),
                    "agent".into(),
                ],
                selected: "outline".into(),
            }],
            visible: None,
            size: 280.0,
        },
    );
    regions.insert(
        "bottom".into(),
        RegionLayout {
            groups: vec![PanelGroup {
                id: "bottom-main".into(),
                tabs: vec!["terminal".into()],
                selected: "terminal".into(),
            }],
            visible: None,
            size: 240.0,
        },
    );
    let state = LayoutState { regions };
    assert!(state.validate().is_ok());

    let mut dup = state.clone();
    dup.regions.get_mut("bottom").unwrap().groups[0]
        .tabs
        .push("agent".into());
    assert_eq!(
        dup.validate().unwrap_err().to_string(),
        "config.layout_invalid_view"
    );
}

#[test]
fn probe_agent_profile_handles_structured_and_terminal_modes() {
    let root = tempfile::TempDir::new().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let tool = bin.join("structured-cli");
    make_executable(&tool);
    let store = diagram_store(&root);

    // Structured ACP / Codex profiles do not require `{guide}`.
    for adapter in ["acp", "ACP", " codex "] {
        let status = store.probe_agent_profile_with_paths(
            "structured-cli",
            &["acp".into(), "--stdio".into()],
            Some(adapter),
            Some(bin.as_os_str()),
        );
        assert!(
            status.available,
            "adapter={adapter:?} err={:?}",
            status.error
        );
        assert_eq!(status.executable.as_deref(), Some(resolved(&tool).as_str()));
        assert_eq!(status.error, None);
    }

    // Structured profiles still validate command emptiness, NUL, and relative slash paths.
    let rel = store.probe_agent_profile_with_paths(
        "relative/structured-cli",
        &["--stdio".into()],
        Some("acp"),
        Some(bin.as_os_str()),
    );
    assert!(!rel.available);
    assert_eq!(rel.error.as_deref(), Some("agent.command_not_absolute"));

    // Invalid adapter values are rejected.
    for bad in ["", "   ", "unknown"] {
        let status = store.probe_agent_profile_with_paths(
            "structured-cli",
            &["--stdio".into()],
            Some(bad),
            Some(bin.as_os_str()),
        );
        assert!(!status.available);
        assert_eq!(status.error.as_deref(), Some("agent.adapter_invalid"));
    }

    // Terminal profiles (adapter = None) still require `{guide}`.
    let terminal_missing = store.probe_agent_profile_with_paths(
        "structured-cli",
        &["--stdio".into()],
        None,
        Some(bin.as_os_str()),
    );
    assert!(!terminal_missing.available);
    assert_eq!(
        terminal_missing.error.as_deref(),
        Some("agent.guide_missing")
    );

    let terminal_ok = store.probe_agent_profile_with_paths(
        "structured-cli",
        &["{guide}".into()],
        None,
        Some(bin.as_os_str()),
    );
    assert!(terminal_ok.available);
    assert_eq!(
        terminal_ok.executable.as_deref(),
        Some(resolved(&tool).as_str())
    );
}

#[cfg(not(target_os = "macos"))]
#[test]
fn xdg_config_home_prefers_xdg_and_falls_back_to_existing_legacy_config() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let xdg = root.path().join("xdg");
    let legacy_dir = home.join(".config/hortus");
    let xdg_dir = xdg.join("hortus");
    fs::create_dir_all(&legacy_dir).unwrap();
    fs::create_dir_all(&xdg_dir).unwrap();
    let lookup = |key: &str| match key {
        "HOME" => Some(home.clone()),
        "XDG_CONFIG_HOME" => Some(xdg.clone()),
        _ => None,
    };
    // Neither has config.toml: prefer XDG_CONFIG_HOME/hortus.
    assert_eq!(
        Directories::resolve_from_lookup(lookup).unwrap().config,
        xdg_dir
    );
    // Legacy has config.toml and XDG does not: fall back to legacy.
    fs::write(legacy_dir.join("config.toml"), DEFAULT_CONFIG).unwrap();
    assert_eq!(
        Directories::resolve_from_lookup(lookup).unwrap().config,
        legacy_dir
    );
    // Both have config.toml: prefer XDG_CONFIG_HOME/hortus.
    fs::write(xdg_dir.join("config.toml"), DEFAULT_CONFIG).unwrap();
    assert_eq!(
        Directories::resolve_from_lookup(lookup).unwrap().config,
        xdg_dir
    );
}

#[cfg(unix)]
#[test]
fn atomic_write_preserves_writable_symlink_and_rejects_readonly_target() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("real.toml");
    let link = root.path().join("config.toml");
    fs::write(&real, b"old").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    atomic_write(&link, b"new").unwrap();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&real).unwrap(), b"new");

    fs::set_permissions(&real, fs::Permissions::from_mode(0o444)).unwrap();
    let err = atomic_write(&link, b"blocked").unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&real).unwrap(), b"new");
    fs::set_permissions(&real, fs::Permissions::from_mode(0o644)).unwrap();
}

#[test]
fn external_editor_rejects_relative_or_flag_like_paths() {
    let cfg = ExternalEditorConfig {
        preset: None,
        command: Some("/usr/bin/true".into()),
        args: vec!["{file}".into()],
    };
    assert!(expand_external_editor_args(&cfg, "-flag.md", None, None, None).is_err());
    assert!(expand_external_editor_args(&cfg, "relative.md", None, None, None).is_err());
    assert!(expand_external_editor_args(&cfg, "/abs/note.md", None, None, None).is_ok());
}
