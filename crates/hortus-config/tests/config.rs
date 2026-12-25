use hortus_config::*;
use std::collections::BTreeMap;
use std::fs;
use std::process::Command;
use tempfile::TempDir;

const LEGACY_CONFIG_ENV: &str = "MARKNOTE_CONFIG_DIR";
const LEGACY_CACHE_ENV: &str = "MARKNOTE_CACHE_DIR";

#[test]
fn ordered_windows_survive_session_round_trip() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let text = r#"last_vault = '/vault/b'
[[recent]]
path = '/vault/a'
tabs = ['same.md']
selected = 'same.md'
[recent.visible]
left = false
right = true
bottom = true
[[windows]]
id = 'first'
path = '/vault/a'
tabs = ['same.md']
selected = 'same.md'
[windows.views]
'same.md' = 'editing'
[[windows]]
id = 'second'
path = '/vault/b'
tabs = ['same.md', 'other.md']
selected = 'other.md'
"#;
    fs::write(store.directories.cache.join("session.toml"), text).unwrap();
    let session = store.session().unwrap();
    let encoded = toml_edit::ser::to_string_pretty(&session).unwrap();
    assert!(
        encoded.contains("[[windows]]"),
        "ordered windows were discarded: {encoded}"
    );
    assert!(
        encoded.contains("[recent.visible]"),
        "vault visibility was discarded"
    );
    let decoded: SessionState = toml_edit::de::from_str(&encoded).unwrap();
    assert_eq!(decoded, session);
}

fn store(root: &TempDir) -> Store {
    Store::open(Directories {
        config: root.path().join("config"),
        cache: root.path().join("cache"),
        data: root.path().join("data"),
    })
    .unwrap()
}

fn layout() -> LayoutState {
    LayoutState {
        regions: BTreeMap::from([
            (
                "left".into(),
                RegionLayout {
                    groups: vec![PanelGroup {
                        id: "1".into(),
                        tabs: vec!["files".into(), "search".into(), "tags".into()],
                        selected: "files".into(),
                    }],
                    visible: None,
                    size: 260.0,
                },
            ),
            (
                "right".into(),
                RegionLayout {
                    groups: vec![PanelGroup {
                        id: "2".into(),
                        tabs: vec!["outline".into(), "backlinks".into()],
                        selected: "outline".into(),
                    }],
                    visible: None,
                    size: 250.0,
                },
            ),
            (
                "bottom".into(),
                RegionLayout {
                    groups: vec![PanelGroup {
                        id: "3".into(),
                        tabs: vec!["terminal".into(), "changes".into()],
                        selected: "terminal".into(),
                    }],
                    visible: None,
                    size: 230.0,
                },
            ),
        ]),
    }
}

#[test]
fn settings_layout_and_session_round_trip_and_preserve_comments() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    assert_eq!(store.settings().unwrap().font_size, 15.0);
    assert!(
        fs::read_to_string(store.directories.config.join("config.toml"))
            .unwrap()
            .starts_with('#')
    );
    fs::write(
        store.directories.config.join("config.toml"),
        "# custom\nfont_size = 16.0 # inline\ncustom = true\n",
    )
    .unwrap();
    store
        .save_config(
            &EditableConfigInput {
                settings: Settings {
                    font_size: 18.0,
                    default_view: ViewMode::Reading,
                    body_font: None,
                    code_font: None,
                    terminal_font: None,
                },
                agent_command: None,
                agent_args: vec![],
            },
            None,
        )
        .unwrap();
    assert_eq!(store.settings().unwrap().font_size, 18.0);
    let text = fs::read_to_string(store.directories.config.join("config.toml")).unwrap();
    assert!(
        text.contains("# custom") && text.contains("# inline") && text.contains("custom = true")
    );
    assert!(store.layout().unwrap().is_none());
    let layout = layout();
    store.save_layout(&layout).unwrap();
    assert_eq!(store.layout().unwrap(), Some(layout));
    let vault = VaultState {
        path: "/tmp/sample".into(),
        tabs: vec!["2.md".into(), "10.md".into()],
        selected: Some("10.md".into()),
        views: BTreeMap::new(),
        visible: None,
    };
    let expected = store.remember(vault.clone()).unwrap();
    store.remember(vault).unwrap();
    assert_eq!(store.session().unwrap(), expected);
    assert_eq!(
        fs::read_dir(&store.directories.config)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name() != ".config.lock")
            .count(),
        2
    );
    assert_eq!(
        fs::read_dir(&store.directories.cache)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name() != ".session.lock")
            .count(),
        1
    );
}

#[test]
fn directory_overrides_and_defaults_do_not_require_process_environment_mutation() {
    let root = TempDir::new().unwrap();
    let map = BTreeMap::from([
        ("HOME", root.path().join("home")),
        ("HORTUS_CONFIG_DIR", root.path().join("settings")),
        ("HORTUS_CACHE_DIR", root.path().join("sessions")),
    ]);
    let dirs = Directories::from_lookup(|key| map.get(key).cloned()).unwrap();
    assert_eq!(dirs.config, root.path().join("settings"));
    assert_eq!(dirs.cache, root.path().join("sessions"));
    let defaults =
        Directories::from_lookup(|key| (key == "HOME").then(|| root.path().to_owned())).unwrap();
    assert_eq!(defaults.config, root.path().join(".config/hortus"));
    if cfg!(target_os = "macos") {
        assert_eq!(defaults.cache, root.path().join("Library/Caches/Hortus"));
    }
    assert!(Directories::from_lookup(|_| None).is_err());
    assert!(Directories::from_lookup(|_| Some("relative".into())).is_err());
    // launchctl setenv 留下的空覆盖值视同未设置，回退到默认目录。
    let empty = Directories::from_lookup(|key| match key {
        "HOME" => Some(root.path().to_owned()),
        _ => Some(std::path::PathBuf::new()),
    })
    .unwrap();
    assert_eq!(empty.config, defaults.config);
    assert_eq!(empty.cache, defaults.cache);
}

#[test]
fn real_environment_overrides_are_tested_in_an_isolated_subprocess() {
    let root = TempDir::new().unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "environment_child", "--nocapture"])
        .env("HORTUS_TEST_CHILD", "1")
        .env_remove(LEGACY_CONFIG_ENV)
        .env_remove(LEGACY_CACHE_ENV)
        .env("HOME", root.path().join("home"))
        .env("HORTUS_CONFIG_DIR", root.path().join("settings"))
        .env("HORTUS_CACHE_DIR", root.path().join("sessions"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(root.path().join("settings/config.toml").exists());
    assert!(!root.path().join("home").exists());
}

#[test]
fn environment_child() {
    if std::env::var_os("HORTUS_TEST_CHILD").is_none() {
        return;
    }
    let dirs = Directories::from_env().unwrap();
    if std::env::var_os("HORTUS_TEST_EXPECT_DEFAULTS").is_some() {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(dirs.config, home.join(".config/hortus"));
        Store::open(dirs).unwrap();
        return;
    }
    assert_eq!(
        dirs.config,
        std::path::PathBuf::from(std::env::var_os("HORTUS_CONFIG_DIR").unwrap())
    );
    assert_eq!(
        dirs.cache,
        std::path::PathBuf::from(std::env::var_os("HORTUS_CACHE_DIR").unwrap())
    );
    Store::open(dirs).unwrap();
}

fn isolated_environment(root: &TempDir) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "environment_child", "--nocapture"])
        .env("HORTUS_TEST_CHILD", "1")
        .env("HOME", root.path().join("home"))
        .env("HORTUS_CONFIG_DIR", root.path().join("config"))
        .env("HORTUS_CACHE_DIR", root.path().join("cache"))
        .env_remove(LEGACY_CONFIG_ENV)
        .env_remove(LEGACY_CACHE_ENV);
    command
}

#[cfg(unix)]
#[test]
fn missing_or_empty_home_environment_does_not_prevent_startup() {
    for home in [None, Some("")] {
        let root = TempDir::new().unwrap();
        let mut command = isolated_environment(&root);
        command.env_remove("HOME");
        if let Some(home) = home {
            command.env("HOME", home);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(root.path().join("config/config.toml").exists());
        assert!(root.path().join("cache").is_dir());
        assert!(!root.path().join("home").exists());
    }
}

#[test]
fn empty_override_environment_falls_back_to_default_directories() {
    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    let output = isolated_environment(&root)
        .env("HOME", &home)
        .env("HORTUS_CONFIG_DIR", "")
        .env("HORTUS_CACHE_DIR", "")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_CACHE_HOME")
        .env("HORTUS_TEST_EXPECT_DEFAULTS", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(home.join(".config/hortus/config.toml").exists());
    assert!(!root.path().join("config").exists());
}

#[test]
fn simultaneous_directories_use_new_state_and_leave_old_bytes_unchanged() {
    let root = TempDir::new().unwrap();
    let current = store(&root);
    current
        .save_config(
            &EditableConfigInput {
                settings: Settings {
                    font_size: 20.0,
                    default_view: ViewMode::Reading,
                    body_font: None,
                    code_font: None,
                    terminal_font: None,
                },
                agent_command: None,
                agent_args: vec![],
            },
            None,
        )
        .unwrap();
    for name in ["old-config", "old-cache"] {
        fs::create_dir(root.path().join(name)).unwrap();
        fs::write(root.path().join(name).join("sentinel"), b"keep old bytes").unwrap();
    }
    let output = isolated_environment(&root)
        .env(LEGACY_CONFIG_ENV, root.path().join("old-config"))
        .env(LEGACY_CACHE_ENV, root.path().join("old-cache"))
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(current.settings().unwrap().font_size, 20.0);
    assert_eq!(
        String::from_utf8_lossy(&output.stderr)
            .matches("不合并")
            .count(),
        2
    );
    for name in ["old-config", "old-cache"] {
        assert_eq!(
            fs::read(root.path().join(name).join("sentinel")).unwrap(),
            b"keep old bytes"
        );
    }
    assert!(!root.path().join("config/sentinel").exists());
    assert!(!root.path().join("cache/sentinel").exists());
}

#[test]
fn failed_directory_rename_preserves_recovery_and_can_retry() {
    let root = TempDir::new().unwrap();
    let old = root.path().join("old-cache");
    fs::create_dir_all(old.join("recovery")).unwrap();
    fs::write(old.join("recovery/draft.json"), b"unsaved draft").unwrap();
    // 目标父路径是文件，确定性模拟无法改名，避免依赖测试进程的权限。
    fs::write(root.path().join("blocked"), b"keep parent").unwrap();
    let output = isolated_environment(&root)
        .env(LEGACY_CACHE_ENV, &old)
        .env("HORTUS_CACHE_DIR", root.path().join("blocked/cache"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(
        fs::read(old.join("recovery/draft.json")).unwrap(),
        b"unsaved draft"
    );
    assert_eq!(
        fs::read(root.path().join("blocked")).unwrap(),
        b"keep parent"
    );
    let retry = isolated_environment(&root)
        .env(LEGACY_CACHE_ENV, &old)
        .output()
        .unwrap();
    assert!(
        retry.status.success(),
        "{}",
        String::from_utf8_lossy(&retry.stderr)
    );
    assert!(!old.exists());
    assert_eq!(
        fs::read(root.path().join("cache/recovery/draft.json")).unwrap(),
        b"unsaved draft"
    );
}

#[test]
fn new_overrides_never_migrate_personal_defaults() {
    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    let legacy_config = home.join(".config/marknote");
    let legacy_cache = if cfg!(target_os = "macos") {
        home.join("Library/Caches/MarkNote")
    } else {
        home.join(".cache/marknote")
    };
    for old in [&legacy_config, &legacy_cache] {
        fs::create_dir_all(old).unwrap();
        fs::write(old.join("sentinel"), b"personal state").unwrap();
    }
    let output = isolated_environment(&root).output().unwrap();
    assert!(output.status.success());
    assert!(legacy_config.join("sentinel").exists());
    assert!(legacy_cache.join("sentinel").exists());
    assert!(!root.path().join("config/sentinel").exists());
    assert!(!root.path().join("cache/sentinel").exists());

    // 没有新覆盖目录时，默认路径也必须完成两套目录的整体迁移。
    let dirs = Directories::from_lookup(|key| (key == "HOME").then(|| home.clone())).unwrap();
    assert!(dirs.config.join("sentinel").exists());
    assert!(dirs.cache.join("sentinel").exists());
    assert!(!legacy_config.exists());
    assert!(!legacy_cache.exists());
}

#[test]
fn invalid_layout_or_settings_never_overwrite_good_state() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let good = layout();
    store.save_layout(&good).unwrap();
    let mut bad = good.clone();
    bad.regions.get_mut("left").unwrap().groups[0]
        .tabs
        .push("terminal".into());
    assert!(store.save_layout(&bad).is_err());
    assert_eq!(store.layout().unwrap(), Some(good));
    assert!(
        store
            .save_config(
                &EditableConfigInput {
                    settings: Settings {
                        default_view: ViewMode::Reading,
                        font_size: f64::NAN,
                        body_font: None,
                        code_font: None,
                        terminal_font: None,
                    },
                    agent_command: None,
                    agent_args: vec![],
                },
                None,
            )
            .is_err()
    );
    assert_eq!(store.settings().unwrap().font_size, 15.0);
    assert!(store.validate_vault(root.path()).is_err());
    let notes = root.path().join("notes");
    fs::create_dir(&notes).unwrap();
    assert!(store.validate_vault(&notes).is_ok());
}

#[test]
fn readers_only_observe_complete_atomic_replacements() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let path = store.directories.config.join("config.toml");
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            for i in 0..40 {
                store
                    .save_config(
                        &EditableConfigInput {
                            settings: Settings {
                                default_view: ViewMode::Reading,
                                font_size: 15.0 + f64::from(i % 10),
                                body_font: None,
                                code_font: None,
                                terminal_font: None,
                            },
                            agent_command: None,
                            agent_args: vec![],
                        },
                        None,
                    )
                    .unwrap();
            }
        });
        while !writer.is_finished() {
            let text = fs::read_to_string(&path).unwrap();
            let parsed: Settings = toml_edit::de::from_str(&text).unwrap();
            assert!((15.0..=24.0).contains(&parsed.font_size));
        }
        writer.join().unwrap();
    });
    assert_eq!(
        fs::read_dir(store.directories.config)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name() != ".config.lock")
            .count(),
        1
    );
}

#[test]
fn diagram_state_survives_session_saves_and_is_scoped_to_vault_note_and_block() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    for (vault, note, block) in [
        ("v1", "n1", 1),
        ("v1", "n1", 2),
        ("v1", "n2", 1),
        ("v2", "n1", 1),
    ] {
        store
            .remember_diagram(DiagramState {
                vault: vault.into(),
                note: note.into(),
                block,
                collapsed: vec!["A".into()],
                ..Default::default()
            })
            .unwrap();
    }
    store
        .remember(VaultState {
            path: "v1".into(),
            ..VaultState::default()
        })
        .unwrap();
    assert_eq!(store.session().unwrap().diagrams.len(), 4);
    store
        .remember_diagram(DiagramState {
            vault: "v1".into(),
            note: "n1".into(),
            block: 1,
            collapsed: vec![],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(store.session().unwrap().diagrams.len(), 3);
    assert_eq!(
        fs::read_dir(&store.directories.cache)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name() != ".session.lock")
            .count(),
        1
    );
}

#[test]
fn legacy_session_migrates_once_and_full_snapshot_preserves_diagrams() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let path = store.directories.cache.join("session.toml");
    fs::write(&path, "last_vault = '/a'\n[[recent]]\npath = '/a'\ntabs = ['same.md']\nselected = 'same.md'\n[recent.views]\n'same.md' = 'editing'\n[[diagrams]]\nvault = '/a'\nnote = 'same.md'\nblock = 0\ncollapsed = ['root']\n").unwrap();
    let mut session = store.session().unwrap();
    let windows = session.windows.as_ref().unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].views["same.md"], ViewMode::Editing);
    session.windows.as_mut().unwrap().push(WindowState {
        id: "second".into(),
        visible: Some(BTreeMap::from([("left".into(), true)])),
        path: "/b".into(),
        tabs: vec!["same.md".into()],
        selected: Some("same.md".into()),
        views: BTreeMap::new(),
        frame: Some(WindowFrame {
            x: -10000.0,
            y: 10.0,
            width: 1320.0,
            height: 840.0,
            screen: Some("2".into()),
        }),
        layout: None,
    });
    session.default_visible = BTreeMap::from([("left".into(), false)]);
    session.recent[0].visible = Some(session.default_visible.clone());
    store.save_windows(session.clone()).unwrap();
    let restored = store.session().unwrap();
    assert_eq!(restored, session);
    store
        .remember_diagram(DiagramState {
            vault: "/b".into(),
            note: "same.md".into(),
            block: 1,
            collapsed: vec!["node".into()],
            ..Default::default()
        })
        .unwrap();
    session.windows = Some(vec![]);
    session.diagrams.clear();
    store.save_windows(session).unwrap();
    let empty = store.session().unwrap();
    assert!(empty.windows.unwrap().is_empty());
    assert_eq!(empty.diagrams.len(), 2);
    assert!(!empty.recent[0].visible.as_ref().unwrap()["left"]);
}

#[test]
fn legacy_layout_visible_is_accepted_but_new_snapshot_omits_it() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let mut state = layout();
    state.regions.get_mut("left").unwrap().visible = Some(false);
    store.save_layout(&state).unwrap();
    assert_eq!(
        store.layout().unwrap().unwrap().regions["left"].visible,
        Some(false)
    );
    for region in state.regions.values_mut() {
        region.visible = None;
    }
    store.save_layout(&state).unwrap();
    assert!(
        !fs::read_to_string(store.directories.config.join("layout.toml"))
            .unwrap()
            .contains("visible")
    );
}

#[test]
fn data_root_is_persistent_and_independent_of_cache() {
    let home = TempDir::new().unwrap();
    let lookup = |key: &str| match key {
        "HOME" => Some(home.path().to_path_buf()),
        _ => None,
    };
    let directories = Directories::resolve_from_lookup(lookup).unwrap();
    if cfg!(target_os = "macos") {
        assert_eq!(
            directories.data,
            home.path().join("Library/Application Support/Hortus")
        );
    } else {
        assert_eq!(directories.data, home.path().join(".local/share/hortus"));
    }
    assert_ne!(directories.data, directories.cache);

    let custom = home.path().join("custom-data");
    let overridden = Directories::resolve_from_lookup(|key| match key {
        "HOME" => Some(home.path().to_path_buf()),
        "HORTUS_DATA_DIR" => Some(custom.clone()),
        _ => None,
    })
    .unwrap();
    assert_eq!(overridden.data, custom);

    let relative = Directories::resolve_from_lookup(|key| match key {
        "HOME" => Some(home.path().to_path_buf()),
        "HORTUS_DATA_DIR" => Some("relative/data".into()),
        _ => None,
    });
    assert_eq!(
        relative.unwrap_err().to_string(),
        "config.path_not_absolute"
    );
}

#[test]
fn data_root_inside_vault_is_rejected() {
    let root = TempDir::new().unwrap();
    let vault = root.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    let store = Store::open(Directories {
        config: root.path().join("config"),
        cache: root.path().join("cache"),
        data: vault.join("app-data"),
    })
    .unwrap();
    fs::create_dir_all(store.directories.data.clone()).unwrap();
    assert_eq!(
        store.validate_vault(&vault).unwrap_err().to_string(),
        "config.vault_contains_state"
    );
}

/// 库树内容与哈希；用于证明拒绝发生在任何写入之前。
fn tree_state(root: &std::path::Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(
        root: &std::path::Path,
        directory: &std::path::Path,
        found: &mut BTreeMap<String, Vec<u8>>,
    ) {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if entry.file_type().unwrap().is_dir() {
                found.insert(relative, Vec::new());
                walk(root, &path, found);
            } else {
                found.insert(relative, fs::read(&path).unwrap());
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found);
    found
}

#[test]
fn nonexistent_data_roots_inside_vault_are_rejected_before_creation() {
    let root = TempDir::new().unwrap();
    let vault = root.path().join("vault");
    fs::create_dir_all(vault.join("notes")).unwrap();
    fs::write(vault.join("notes/note.md"), b"# note\n").unwrap();
    fs::write(vault.join("root.md"), b"root\n").unwrap();
    let alias = root.path().join("alias");
    std::os::unix::fs::symlink(&vault, &alias).unwrap();
    let linked_ancestor = root.path().join("linked-ancestor");
    std::os::unix::fs::symlink(&vault, &linked_ancestor).unwrap();
    let before = tree_state(&vault);

    let inside = [
        ("direct", vault.clone()),
        ("one-level", vault.join("state")),
        ("multi-level", vault.join("state/agent/data")),
        ("through-alias", alias.join("state/data")),
        ("linked-ancestor", linked_ancestor.join("state/data")),
    ];
    for (name, data) in inside {
        let store = Store::open(Directories {
            config: root.path().join(format!("config-{name}")),
            cache: root.path().join(format!("cache-{name}")),
            data,
        })
        .unwrap();
        assert_eq!(
            store.validate_vault(&vault).unwrap_err().to_string(),
            "config.vault_contains_state",
            "{name}"
        );
        assert_eq!(
            store.validate_vault(&alias).unwrap_err().to_string(),
            "config.vault_contains_state",
            "{name} via vault alias"
        );
        assert_eq!(tree_state(&vault), before, "{name} wrote into the vault");
        assert!(!vault.join("state").exists(), "{name}");
        assert!(!alias.join("state").exists(), "{name}");
    }

    // 库外不存在的持久数据根仍可用，且不会在校验时提前创建。
    let outside = root.path().join("persistent/data");
    let store = Store::open(Directories {
        config: root.path().join("config-outside"),
        cache: root.path().join("cache-outside"),
        data: outside.clone(),
    })
    .unwrap();
    store.validate_vault(&vault).unwrap();
    assert!(!outside.exists());
    assert_eq!(tree_state(&vault), before);
}

fn write_config(store: &Store, text: &str) {
    fs::write(store.directories.config.join("config.toml"), text).unwrap();
}

#[test]
fn agent_template_validates_structure_and_preserves_each_argument() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    write_config(
        &store,
        "font_size = 15.0\ndefault_view = \"reading\"\n\n# keep this comment\nunknown_key = 7\n\n[agent]\ncommand = \"/bin/sh\"\nargs = [\"-c\", \"printf '%s' {guide}\"]\n",
    );
    let launch = store.agent_launch().unwrap();
    assert_eq!(
        launch.executable,
        fs::canonicalize("/bin/sh")
            .unwrap()
            .to_string_lossy()
            .into_owned()
    );
    assert_eq!(launch.args.len(), 2);
    assert!(launch.args[1].starts_with("printf '%s' # Working in a Hortus knowledge base\n"));
    assert!(launch.args[1].contains("[[Note name]]"));
    assert!(launch.args[1].contains(AGENT_GUIDE));
    // 保存设置仍保留注释、未知键与 [agent]。
    let existing = store.editable_config().unwrap();
    store
        .save_config(
            &EditableConfigInput {
                settings: Settings {
                    font_size: 16.0,
                    default_view: ViewMode::Editing,
                    body_font: existing.settings.body_font,
                    code_font: existing.settings.code_font,
                    terminal_font: existing.settings.terminal_font,
                },
                agent_command: existing.agent_command,
                agent_args: existing.agent_args,
            },
            None,
        )
        .unwrap();
    let saved = fs::read_to_string(store.directories.config.join("config.toml")).unwrap();
    assert!(saved.contains("# keep this comment"), "{saved}");
    assert!(saved.contains("unknown_key = 7"), "{saved}");
    assert!(saved.contains("[agent]"), "{saved}");
    assert!(saved.contains("printf '%s' {guide}"), "{saved}");
    assert!(saved.contains("font_size = 16.0"), "{saved}");
}

#[test]
fn agent_command_must_be_a_regular_executable_file() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let directory = root.path().join("agent-directory");
    fs::create_dir(&directory).unwrap();
    let text = format!(
        "font_size = 15.0\ndefault_view = \"reading\"\n[agent]\ncommand = {:?}\nargs = [\"{{guide}}\"]\n",
        directory.to_string_lossy()
    );
    write_config(&store, &text);
    assert_eq!(
        store.agent_launch().unwrap_err().to_string(),
        "agent.not_executable"
    );
}

#[test]
fn agent_template_errors_are_stable_keys() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let cases = [
        (
            "font_size = 15.0\ndefault_view = \"reading\"\n",
            "agent.not_configured",
        ),
        (
            "font_size = 15.0\ndefault_view = \"reading\"\n[agent]\nargs = [\"{guide}\"]\n",
            "agent.command_missing",
        ),
        (
            "font_size = 15.0\ndefault_view = \"reading\"\n[agent]\ncommand = \"/bin/sh\"\nargs = [\"-l\"]\n",
            "agent.guide_missing",
        ),
        (
            "font_size = 15.0\ndefault_view = \"reading\"\n[agent]\ncommand = \"relative/tool\"\nargs = [\"{guide}\"]\n",
            "agent.command_not_absolute",
        ),
        (
            "font_size = 15.0\ndefault_view = \"reading\"\n[agent]\ncommand = \"/definitely/missing\"\nargs = [\"{guide}\"]\n",
            "agent.not_found",
        ),
        (
            "font_size = 15.0\ndefault_view = \"reading\"\n[agent]\ncommand = \"/bin/sh\"\nargs = [3]\n",
            "agent.config_invalid",
        ),
        (
            "font_size = 15.0\ndefault_view = \"reading\"\n[agent]\ncommand = \"/bin/sh\"\nargs = [\"{guide}\", \"a\\u0000b\"]\n",
            "agent.invalid_argument",
        ),
    ];
    for (text, expected) in cases {
        write_config(&store, text);
        assert_eq!(store.agent_launch().unwrap_err().to_string(), expected);
    }
}

#[test]
fn agent_guide_override_replaces_the_whole_guide() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    write_config(
        &store,
        "font_size = 15.0\ndefault_view = \"reading\"\n[agent]\ncommand = \"/bin/sh\"\nargs = [\"{guide}\"]\n",
    );
    let guide = "  Spaces \"quotes\" $(echo nope); 中文\nline two\n";
    fs::write(store.directories.config.join("agent-guide.md"), guide).unwrap();
    let launch = store.agent_launch().unwrap();
    assert_eq!(launch.args, vec![guide.to_string()]);
    assert!(!launch.args[0].contains("Working in a Hortus"));

    fs::write(store.directories.config.join("agent-guide.md"), b"  \n\t\n").unwrap();
    assert_eq!(store.agent_launch().unwrap_err().to_string(), "guide.empty");
    fs::write(
        store.directories.config.join("agent-guide.md"),
        b"\xff\xfeinvalid",
    )
    .unwrap();
    assert_eq!(
        store.agent_launch().unwrap_err().to_string(),
        "guide.invalid_utf8"
    );
    fs::remove_file(store.directories.config.join("agent-guide.md")).unwrap();
    fs::create_dir(store.directories.config.join("agent-guide.md")).unwrap();
    assert_eq!(
        store.agent_launch().unwrap_err().to_string(),
        "guide.read_failed"
    );
}

#[test]
fn resolving_the_guide_does_not_create_the_config_directory() {
    let root = TempDir::new().unwrap();
    let config = root.path().join("missing-config");
    let text = effective_guide(&config).unwrap();
    assert_eq!(text, AGENT_GUIDE);
    assert!(!config.exists());
}

#[test]
fn editable_config_round_trips_and_preserves_comments_unknown_keys_and_vaults() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    write_config(
        &store,
        "# 顶部说明 top comment\nfont_size = 14.0 # 字号 inline\ndefault_view = \"reading\"\nterminal_font = \"  \"\nunknown = { keep = [1, 2] }\n\n[[vault]]\npath = \"/vault/a\"\nfont_size = 18.0 # vault 覆盖行尾注释 keep\n\n[[vault]]\npath = \"/vault/b\"\n\n[agent]\ncommand = \"sh\"\nargs = [\"--guide\", \"{guide}\"] # argv inline\nnote = \"keep\"\n",
    );
    let before = store.editable_config().unwrap();
    assert_eq!(before.settings.font_size, 14.0);
    assert_eq!(before.settings.terminal_font, None);
    assert_eq!(before.agent_command.as_deref(), Some("sh"));
    assert_eq!(
        before.agent_args,
        vec!["--guide".to_string(), "{guide}".to_string()]
    );
    assert!(before.agent_configured);
    assert!(before.diagnostics.is_empty(), "{:?}", before.diagnostics);
    assert_eq!(before.digest.len(), 64);

    let after = store
        .save_config(
            &EditableConfigInput {
                settings: Settings {
                    font_size: 22.0,
                    default_view: ViewMode::Editing,
                    body_font: Some("JetBrainsMono Nerd Font Mono".into()),
                    code_font: Some("JetBrainsMono Nerd Font Mono".into()),
                    terminal_font: Some("JetBrainsMono Nerd Font Mono".into()),
                },
                agent_command: Some("/bin/sh".into()),
                agent_args: vec!["-c".into(), "printf %s {guide}".into()],
            },
            Some(&before.digest),
        )
        .unwrap();
    assert_ne!(after.digest, before.digest);
    assert_eq!(after.settings.font_size, 22.0);
    assert_eq!(after.settings.default_view, ViewMode::Editing);
    assert_eq!(
        after.settings.terminal_font.as_deref(),
        Some("JetBrainsMono Nerd Font Mono")
    );
    assert_eq!(after.agent_command.as_deref(), Some("/bin/sh"));
    assert_eq!(
        after.agent_args,
        vec!["-c".to_string(), "printf %s {guide}".to_string()]
    );
    let text = fs::read_to_string(store.directories.config.join("config.toml")).unwrap();
    for kept in [
        "# 顶部说明 top comment",
        "# 字号 inline",
        "# vault 覆盖行尾注释 keep",
        "unknown = { keep = [1, 2] }",
        "note = \"keep\"",
        "terminal_font = \"JetBrainsMono Nerd Font Mono\"",
    ] {
        assert!(text.contains(kept), "missing {kept:?} in:\n{text}");
    }
    assert_eq!(text.matches("[[vault]]").count(), 2, "{text}");
    assert!(text.contains("font_size = 22.0"), "{text}");
    assert!(text.contains("default_view = \"editing\""), "{text}");
    let settings = store.settings().unwrap();
    assert_eq!(settings.font_size, 22.0);
    assert_eq!(
        settings.terminal_font.as_deref(),
        Some("JetBrainsMono Nerd Font Mono")
    );
}

#[test]
fn editable_config_clearing_keeps_other_agent_keys_and_rejects_invalid_values() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    write_config(
        &store,
        "font_size = 15.0\ndefault_view = \"reading\"\nterminal_font = \"Menlo\"\n[agent]\ncommand = \"/bin/sh\"\nargs = [\"{guide}\"]\n",
    );
    let before = store.editable_config().unwrap();
    let cleared = store
        .save_config(
            &EditableConfigInput {
                settings: Settings {
                    font_size: 15.0,
                    default_view: ViewMode::Reading,
                    body_font: None,
                    code_font: None,
                    terminal_font: None,
                },
                agent_command: None,
                agent_args: vec![],
            },
            Some(&before.digest),
        )
        .unwrap();
    assert!(!cleared.agent_configured);
    let text = fs::read_to_string(store.directories.config.join("config.toml")).unwrap();
    assert!(!text.contains("terminal_font"), "{text}");
    assert!(!text.contains("[agent]"), "{text}");

    write_config(
        &store,
        "font_size = 15.0\ndefault_view = \"reading\"\n[agent]\ncommand = \"/bin/sh\"\nargs = [\"{guide}\"]\nnote = \"keep\"\n",
    );
    let before = store.editable_config().unwrap();
    let saved = store
        .save_config(
            &EditableConfigInput {
                settings: before.settings.clone(),
                agent_command: None,
                agent_args: vec![],
            },
            Some(&before.digest),
        )
        .unwrap();
    assert!(!saved.agent_configured);
    let text = fs::read_to_string(store.directories.config.join("config.toml")).unwrap();
    assert!(text.contains("[agent]"), "{text}");
    assert!(text.contains("note = \"keep\""), "{text}");
    assert!(!text.contains("command ="), "{text}");

    for (font_size, agent_command, agent_args, expected) in [
        (
            8.9,
            Some("/bin/sh".to_string()),
            vec!["{guide}".to_string()],
            "config.font_size_invalid",
        ),
        (
            40.1,
            Some("/bin/sh".to_string()),
            vec!["{guide}".to_string()],
            "config.font_size_invalid",
        ),
        (
            15.0,
            Some("relative/tool".to_string()),
            vec!["{guide}".to_string()],
            "agent.command_not_absolute",
        ),
        (
            15.0,
            Some("/bin/sh".to_string()),
            vec!["-l".to_string()],
            "agent.guide_missing",
        ),
        (
            15.0,
            None,
            vec!["{guide}".to_string()],
            "agent.command_missing",
        ),
    ] {
        let current = store.editable_config().unwrap();
        let error = store
            .save_config(
                &EditableConfigInput {
                    settings: Settings {
                        font_size,
                        default_view: ViewMode::Reading,
                        body_font: None,
                        code_font: None,
                        terminal_font: None,
                    },
                    agent_command,
                    agent_args,
                },
                Some(&current.digest),
            )
            .unwrap_err();
        assert_eq!(error.to_string(), expected);
        assert_eq!(store.editable_config().unwrap().digest, current.digest);
    }
}

#[test]
fn external_edits_are_not_overwritten_until_reloaded() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    write_config(
        &store,
        "# manual\nfont_size = 15.0\ndefault_view = \"reading\"\n",
    );
    let before = store.editable_config().unwrap();
    fs::write(
        store.directories.config.join("config.toml"),
        "# manual edit stays\nfont_size = 17.0\ndefault_view = \"reading\"\n",
    )
    .unwrap();
    let input = EditableConfigInput {
        settings: Settings {
            font_size: 20.0,
            default_view: ViewMode::Editing,
            body_font: Some("Menlo".into()),
            code_font: Some("Menlo".into()),
            terminal_font: Some("Menlo".into()),
        },
        agent_command: None,
        agent_args: vec![],
    };
    let error = store.save_config(&input, Some(&before.digest)).unwrap_err();
    assert_eq!(error.to_string(), "config.externally_modified");
    let text = fs::read_to_string(store.directories.config.join("config.toml")).unwrap();
    assert!(text.contains("# manual edit stays"), "{text}");
    assert!(text.contains("font_size = 17.0"), "{text}");
    assert!(!text.contains("terminal_font"), "{text}");

    let reloaded = store.editable_config().unwrap();
    assert_eq!(reloaded.settings.font_size, 17.0);
    let saved = store.save_config(&input, Some(&reloaded.digest)).unwrap();
    assert_eq!(saved.settings.font_size, 20.0);
    let text = fs::read_to_string(store.directories.config.join("config.toml")).unwrap();
    assert!(text.contains("# manual edit stays"), "{text}");
    assert!(text.contains("font_size = 20.0"), "{text}");
}

#[test]
fn agent_probe_reports_keys_without_starting_a_process() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let status = store.probe_agent_command("/bin/sh", &["{guide}".to_string()]);
    assert!(status.available);
    let expected = fs::canonicalize("/bin/sh")
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(status.executable.as_deref(), Some(expected.as_str()));
    assert_eq!(status.error, None);

    for (command, args, expected) in [
        ("", vec!["{guide}".to_string()], "agent.command_missing"),
        (
            "relative/tool",
            vec!["{guide}".to_string()],
            "agent.command_not_absolute",
        ),
        (
            "/definitely/missing-agent",
            vec!["{guide}".to_string()],
            "agent.not_found",
        ),
        ("/bin/sh", vec!["-l".to_string()], "agent.guide_missing"),
        ("/bin/sh", vec![], "agent.guide_missing"),
    ] {
        let status = store.probe_agent_command(command, &args);
        assert!(!status.available, "{command}");
        assert_eq!(status.executable, None, "{command}");
        assert_eq!(status.error.as_deref(), Some(expected), "{command}");
    }
}

#[test]
fn guide_state_supports_override_save_and_reset() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let state = store.guide_state().unwrap();
    assert!(!state.overridden);
    assert_eq!(state.text, AGENT_GUIDE);
    assert_eq!(state.default_text, AGENT_GUIDE);
    assert!(state.path.ends_with("agent-guide.md"));

    let custom = "Custom guide\nsecond line\n";
    let saved = store.save_agent_guide(custom).unwrap();
    assert!(saved.overridden);
    assert_eq!(saved.text, custom);
    assert_eq!(store.guide_state().unwrap().text, custom);
    assert!(store.save_agent_guide(" \n\t ").is_err());
    assert_eq!(store.guide_state().unwrap().text, custom);

    let reset = store.reset_agent_guide().unwrap();
    assert!(!reset.overridden);
    assert_eq!(reset.text, AGENT_GUIDE);
    assert!(!store.directories.config.join("agent-guide.md").exists());
    assert!(!store.reset_agent_guide().unwrap().overridden);
}

#[test]
fn diagram_state_migrates_and_is_removed_with_the_note_tree() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    for (note, block, collapsed) in [
        ("note.md", 1, vec!["a".to_owned()]),
        ("docs/inside.md", 1, vec!["b".to_owned()]),
        ("docs/deep/leaf.md", 2, vec!["c".to_owned()]),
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
        .rename_diagram_state("/v", "note.md", "renamed.md", false)
        .unwrap();
    store
        .rename_diagram_state("/v", "docs", "papers", true)
        .unwrap();
    let session = store.session().unwrap();
    assert!(
        session
            .diagrams
            .iter()
            .any(|state| state.note == "renamed.md" && state.collapsed == ["a"])
    );
    assert!(
        session
            .diagrams
            .iter()
            .any(|state| state.note == "papers/inside.md" && state.collapsed == ["b"])
    );
    assert!(
        session
            .diagrams
            .iter()
            .any(|state| state.note == "papers/deep/leaf.md" && state.collapsed == ["c"])
    );
    assert!(
        !session
            .diagrams
            .iter()
            .any(|state| state.note.starts_with("docs/"))
    );

    store.remove_diagram_state("/v", "papers", true).unwrap();
    let session = store.session().unwrap();
    assert!(
        !session
            .diagrams
            .iter()
            .any(|state| state.note.starts_with("papers/"))
    );
    assert!(
        session
            .diagrams
            .iter()
            .any(|state| state.note == "renamed.md")
    );
    assert!(
        session
            .diagrams
            .iter()
            .any(|state| state.note == "other.md")
    );
}

#[test]
fn independent_font_validation_and_recovery() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let original = store.editable_config().unwrap();
    assert_eq!(original.settings.body_font, None);
    assert_eq!(original.settings.code_font, None);
    let mut input = EditableConfigInput {
        settings: original.settings,
        agent_command: None,
        agent_args: vec![],
    };
    for key in ["body_font", "code_font", "terminal_font"] {
        let error = format!("config.{key}_invalid");
        for bad in ["\0", "A\r", "\nB"] {
            let mut settings = input.settings.clone();
            let slot = match key {
                "body_font" => &mut settings.body_font,
                "code_font" => &mut settings.code_font,
                _ => &mut settings.terminal_font,
            };
            *slot = Some(bad.into());
            let bad_input = EditableConfigInput {
                settings,
                agent_command: None,
                agent_args: vec![],
            };
            assert_eq!(
                store.save_config(&bad_input, None).unwrap_err().to_string(),
                error
            );
            assert_eq!(store.editable_config().unwrap().digest, original.digest);
        }
    }
    for value in ["42", r#""bad\n""#, r#""\r""#, r#""\u0000""#] {
        write_config(
            &store,
            &format!(
                "font_size = 15.0\nbody_font = {value}\ncode_font = {value}\nterminal_font = {value}\n"
            ),
        );
        let snapshot = store.editable_config().unwrap();
        assert_eq!(snapshot.settings, input.settings);
        assert_eq!(
            snapshot.diagnostics,
            [
                "config.body_font_invalid",
                "config.code_font_invalid",
                "config.terminal_font_invalid"
            ]
        );
    }
    write_config(
        &store,
        "# top\ncode_font = 'Mono' # code\nfont_size = 15.0\nbody_font = 'Old' # body\nterminal_font = 'Term'\n",
    );
    let existing = store.editable_config().unwrap();
    store
        .save_config(
            &EditableConfigInput {
                settings: existing.settings,
                agent_command: existing.agent_command,
                agent_args: existing.agent_args,
            },
            None,
        )
        .unwrap();
    let loaded = store.settings().unwrap();
    assert_eq!(loaded.body_font.as_deref(), Some("Old"));
    assert_eq!(loaded.code_font.as_deref(), Some("Mono"));
    input.settings.body_font = Some(" New ".into());
    input.settings.code_font = Some(" \t".into());
    input.settings.terminal_font = loaded.terminal_font;
    let saved = store.save_config(&input, None).unwrap();
    assert_eq!(saved.settings.code_font, None);
    assert_eq!(saved.settings.terminal_font.as_deref(), Some("Term"));
    let text = std::fs::read_to_string(saved.config_path).unwrap();
    assert!(text.contains("body_font = \"New\" # body"));
    assert!(!text.contains("code_font"));
    assert!(text.starts_with("# top\n# code\nfont_size"), "{text}");
}

#[test]
fn structured_agent_profiles_round_trip_with_legacy_profiles_and_comments() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    write_config(
        &store,
        r#"# Agent settings
font_size = 15.0
[[agent.profiles]]
id = 'legacy'
name = 'Terminal'
command = '/bin/sh'
args = ['{guide}']

[[agent.profiles]]
id = 'protocol'
name = 'Structured'
command = 'generic-cli'
args = ['app-server', '--stdio']
adapter = 'codex' # adapter comment
home_mode = 'native'
env_unset = ['DROP', 'BOTH']
[agent.profiles.env] # environment comment
KEEP = 'old' # value comment
BOTH = 'shadowed'
[agent.profiles.proxy] # proxy comment
mode = 'follow'
"#,
    );
    let config = store.editable_config().unwrap();
    assert!(config.diagnostics.is_empty(), "{:?}", config.diagnostics);
    let mut profiles = config.agent_profiles;
    assert_eq!(profiles[0].adapter, None);
    assert_eq!(profiles[0].home_mode, None);
    assert!(profiles[0].env.is_empty());
    assert!(profiles[0].env_unset.is_empty());
    assert_eq!(profiles[0].proxy, None);
    let structured = &mut profiles[1];
    assert_eq!(structured.adapter.as_deref(), Some("codex"));
    assert_eq!(structured.home_mode.as_deref(), Some("native"));
    let environment = structured.environment_overrides();
    assert_eq!(
        environment[&std::ffi::OsString::from("KEEP")],
        Some("old".into())
    );
    assert_eq!(environment[&std::ffi::OsString::from("DROP")], None);
    assert_eq!(environment[&std::ffi::OsString::from("BOTH")], None);
    structured.env.insert("KEEP".into(), "new".into());
    structured.proxy = Some(AgentProxyConfig {
        mode: "force_proxy".into(),
        url: Some("http://localhost:8080".into()),
        profile: Some("example".into()),
    });
    profiles.swap(0, 1);
    let saved = store
        .save_config_with_profiles(
            &EditableConfigInput {
                settings: config.settings,
                agent_command: None,
                agent_args: vec![],
            },
            &profiles,
            Some("protocol"),
            Some(&config.digest),
        )
        .unwrap();
    assert!(saved.diagnostics.is_empty(), "{:?}", saved.diagnostics);
    assert_eq!(saved.agent_profiles, profiles);
    let text = fs::read_to_string(&saved.config_path).unwrap();
    for comment in [
        "# adapter comment",
        "# environment comment",
        "# value comment",
        "# proxy comment",
    ] {
        assert!(text.contains(comment), "{text}");
    }
    assert_eq!(text.matches("adapter =").count(), 1);
}

#[test]
fn invalid_protocol_fields_leave_other_profiles_and_settings_available() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    write_config(
        &store,
        r#"font_size = 19.0
[[agent.profiles]]
id = 'bad'
name = 'Bad'
command = 'generic-cli'
args = []
adapter = 'unknown'
proxy = { mode = 'unknown' }

[[agent.profiles]]
id = 'good'
name = 'Good'
command = '/bin/sh'
args = ['{guide}']
"#,
    );
    let config = store.editable_config().unwrap();
    assert_eq!(config.settings.font_size, 19.0);
    assert_eq!(config.agent_profiles.len(), 2);
    assert_eq!(
        config.diagnostics,
        ["agent.adapter_invalid", "agent.proxy_mode_invalid"]
    );
    assert!(
        store
            .agent_launch_for_profile_with_paths(Some("good"), None)
            .is_ok()
    );
}

#[test]
fn layout_load_sanitizes_future_views_duplicates_bounds_regions_and_never_overwrites_disk() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let path = store.directories.config.join("layout.toml");
    let raw = r#"[regions.left]
size = 900.0
[[regions.left.groups]]
id = ""
tabs = ["future_tool", "files", "search", "files"]
selected = "future_tool"
[[regions.left.groups]]
id = "dup"
tabs = ["future_only_a", "future_only_b"]
selected = "future_only_a"
[[regions.left.groups]]
id = "group-1"
tabs = ["tags"]
selected = "missing_tab"

[regions.right]
size = 40.0
[[regions.right.groups]]
id = "dup"
tabs = ["files", "outline", "agent", "future_ai"]
selected = "future_ai"
[[regions.right.groups]]
id = "dup"
tabs = ["backlinks", "changes"]
selected = "changes"

[regions.future_drawer]
size = 300.0
[[regions.future_drawer.groups]]
id = "x"
tabs = ["terminal"]
selected = "terminal"
"#;
    fs::write(&path, raw).unwrap();

    let loaded = store.layout().unwrap().unwrap();
    // 净化结果自身必须严格满足 validate()，但绝不覆写磁盘原文件。
    assert!(loaded.validate().is_ok());
    assert_eq!(fs::read_to_string(&path).unwrap(), raw);

    // 仅保留 left/right/bottom；缺失的 bottom 自动补齐默认空组与默认尺寸。
    assert_eq!(loaded.regions.len(), 3);
    assert!(!loaded.regions.contains_key("future_drawer"));
    let left = &loaded.regions["left"];
    let right = &loaded.regions["right"];
    let bottom = &loaded.regions["bottom"];

    assert_eq!(left.size, 480.0);
    assert_eq!(right.size, 180.0);
    assert_eq!(bottom.size, 230.0);
    assert!(bottom.groups.is_empty());

    // 过滤未来面板、重复面板与过滤后变空的组；空/重复组 ID 自动修复且不撞已有 "group-1"。
    assert_eq!(left.groups.len(), 2);
    assert_eq!(left.groups[0].tabs, vec!["files", "search"]);
    assert_eq!(left.groups[0].selected, "files");
    assert!(!left.groups[0].id.is_empty());
    assert_ne!(left.groups[0].id, "group-1");
    assert_eq!(left.groups[1].id, "group-1");
    assert_eq!(left.groups[1].tabs, vec!["tags"]);
    assert_eq!(left.groups[1].selected, "tags");

    // 跨组重复的 "files" 已在 left 中出现，因此从 right 移除；"future_ai" 过滤并回退 selected。
    assert_eq!(right.groups.len(), 2);
    assert_eq!(right.groups[0].id, "dup");
    assert_eq!(right.groups[0].tabs, vec!["outline", "agent"]);
    assert_eq!(right.groups[0].selected, "outline");
    assert_ne!(right.groups[1].id, "dup");
    assert!(!right.groups[1].id.is_empty());
    assert_eq!(right.groups[1].tabs, vec!["backlinks", "changes"]);
    assert_eq!(right.groups[1].selected, "changes");

    // 非有限数值（NaN / inf）回退各自区域默认尺寸，越界 bottom 夹紧至 120..=520。
    let non_finite = LayoutState {
        regions: BTreeMap::from([
            (
                "left".into(),
                RegionLayout {
                    groups: vec![],
                    visible: None,
                    size: f64::NAN,
                },
            ),
            (
                "right".into(),
                RegionLayout {
                    groups: vec![],
                    visible: None,
                    size: f64::INFINITY,
                },
            ),
            (
                "bottom".into(),
                RegionLayout {
                    groups: vec![],
                    visible: None,
                    size: 999.0,
                },
            ),
        ]),
    };
    let clamped = non_finite.clone().sanitize_for_load();
    assert!(clamped.validate().is_ok());
    assert_eq!(clamped.regions["left"].size, 260.0);
    assert_eq!(clamped.regions["right"].size, 250.0);
    assert_eq!(clamped.regions["bottom"].size, 520.0);
    // save_layout 仍保持严格校验，拒绝非法尺寸与未来面板名。
    assert!(store.save_layout(&non_finite).is_err());
    let mut bad_future = layout();
    bad_future.regions.get_mut("left").unwrap().groups[0]
        .tabs
        .push("future_tool".into());
    assert!(store.save_layout(&bad_future).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), raw);
}

#[test]
fn session_load_sanitizes_embedded_window_layouts_without_touching_disk() {
    let root = TempDir::new().unwrap();
    let store = store(&root);
    let session_path = store.directories.cache.join("session.toml");
    let raw = r#"last_vault = '/vault/demo'

[[windows]]
id = 'win-1'
path = '/vault/demo'
tabs = ['README.md']
selected = 'README.md'

[windows.layout.regions.left]
size = 999.0
[[windows.layout.regions.left.groups]]
id = 'g1'
tabs = ['files', 'future_view']
selected = 'future_view'

[windows.layout.regions.bottom]
size = 40.0
[[windows.layout.regions.bottom.groups]]
id = 'g1'
tabs = ['files', 'terminal']
selected = 'files'

[windows.layout.regions.unknown_future]
size = 200.0
[[windows.layout.regions.unknown_future.groups]]
id = 'u1'
tabs = ['agent']
selected = 'agent'
"#;
    fs::write(&session_path, raw).unwrap();

    let session = store.session().unwrap();
    assert_eq!(fs::read_to_string(&session_path).unwrap(), raw);
    let windows = session.windows.as_ref().unwrap();
    assert_eq!(windows.len(), 1);
    let layout = windows[0].layout.as_ref().unwrap();
    assert!(layout.validate().is_ok());
    assert_eq!(layout.regions.len(), 3);
    assert_eq!(layout.regions["left"].size, 480.0);
    assert_eq!(layout.regions["left"].groups[0].tabs, vec!["files"]);
    assert_eq!(layout.regions["left"].groups[0].selected, "files");
    assert_eq!(layout.regions["right"].size, 250.0);
    assert!(layout.regions["right"].groups.is_empty());
    assert_eq!(layout.regions["bottom"].size, 120.0);
    assert_eq!(layout.regions["bottom"].groups[0].tabs, vec!["terminal"]);
    assert_eq!(layout.regions["bottom"].groups[0].selected, "terminal");
    assert_ne!(layout.regions["bottom"].groups[0].id, "g1");
}

#[test]
fn clearing_recent_preserves_open_windows_and_allows_new_history() {
    let temp = TempDir::new().unwrap();
    let store = store(&temp);
    let vault = VaultState {
        path: "/notes".into(),
        ..Default::default()
    };
    let mut snapshot = store.remember(vault.clone()).unwrap();
    snapshot.default_visible.insert("left".into(), false);
    store.save_windows(snapshot).unwrap();
    store
        .remember_diagram(DiagramState {
            vault: vault.path.clone(),
            note: "diagram.md".into(),
            collapsed: vec!["A".into()],
            ..Default::default()
        })
        .unwrap();

    let mut expected = store.session().unwrap();
    store.clear_recent().unwrap();
    expected.recent.clear();
    assert_eq!(store.session().unwrap(), expected);
    assert_eq!(
        store.remember(vault.clone()).unwrap().recent,
        vec![vault.clone()]
    );

    expected.windows = Some(vec![]);
    store.save_windows(expected).unwrap();
    store.clear_recent().unwrap();
    let mut cleared = store.session().unwrap();
    assert!(cleared.recent.is_empty());
    assert_eq!(cleared.last_vault, None);
    cleared.last_vault = Some(vault.path.clone());
    cleared.recent.push(vault.clone());
    store.save_windows(cleared.clone()).unwrap();
    assert_eq!(store.session().unwrap(), cleared);
}

#[test]
fn clearing_recent_recovers_a_corrupt_session() {
    let temp = TempDir::new().unwrap();
    let store = store(&temp);
    fs::write(store.directories.cache.join("session.toml"), "[").unwrap();
    store.clear_recent().unwrap();
    let state = store.session().unwrap();
    assert!(state.recent.is_empty());
    assert_eq!(state.last_vault, None);
}
