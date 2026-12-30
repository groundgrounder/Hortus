use super::*;
use crate::{Directories, EditableConfigInput, Settings, Store, ViewMode};
use std::fs;
use tempfile::tempdir;

fn make_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn preset_and_custom_templates_expand_cleanly_with_and_without_lines() {
    // VS Code preset
    let vscode = ExternalEditorConfig {
        preset: Some("vscode".into()),
        command: None,
        args: vec![],
    };
    assert_eq!(
        expand_external_editor_args(&vscode, "/repo/src/main.rs", Some(42), None, None).unwrap(),
        vec!["--goto", "/repo/src/main.rs:42"]
    );
    assert_eq!(
        expand_external_editor_args(&vscode, "/repo/src/main.rs", Some(42), None, Some(10))
            .unwrap(),
        vec!["--goto", "/repo/src/main.rs:42:10"]
    );
    assert_eq!(
        expand_external_editor_args(&vscode, "/repo/src/main.rs", None, None, None).unwrap(),
        vec!["/repo/src/main.rs"]
    );

    // Xcode preset
    let xcode = ExternalEditorConfig {
        preset: Some("xcode".into()),
        command: None,
        args: vec![],
    };
    assert_eq!(
        expand_external_editor_args(&xcode, "/repo/App.swift", Some(18), None, None).unwrap(),
        vec!["--line", "18", "/repo/App.swift"]
    );
    assert_eq!(
        expand_external_editor_args(&xcode, "/repo/App.swift", None, None, None).unwrap(),
        vec!["/repo/App.swift"]
    );

    // Zed preset
    let zed = ExternalEditorConfig {
        preset: Some("zed".into()),
        command: None,
        args: vec![],
    };
    assert_eq!(
        expand_external_editor_args(&zed, "/repo/lib.rs", Some(5), None, Some(2)).unwrap(),
        vec!["/repo/lib.rs:5:2"]
    );
    assert_eq!(
        expand_external_editor_args(&zed, "/repo/lib.rs", None, None, None).unwrap(),
        vec!["/repo/lib.rs"]
    );

    // Custom template with --goto, --line, and {end_line}
    let custom_goto = ExternalEditorConfig {
        preset: Some("custom".into()),
        command: Some("/usr/local/bin/my-ed".into()),
        args: vec!["--goto".into(), "{file}:{line}-{end_line}".into()],
    };
    assert_eq!(
        expand_external_editor_args(&custom_goto, "/tmp/a b.rs", Some(10), Some(20), None).unwrap(),
        vec!["--goto", "/tmp/a b.rs:10-20"]
    );
    // No line -> no dangling --goto and no literal {line}/{end_line}!
    let no_line =
        expand_external_editor_args(&custom_goto, "/tmp/a b.rs", None, None, None).unwrap();
    assert_eq!(no_line, vec!["/tmp/a b.rs"]);
    assert!(
        !no_line
            .iter()
            .any(|arg| arg.contains("{line}") || arg == "--goto")
    );

    let custom_flag = ExternalEditorConfig {
        preset: Some("custom".into()),
        command: Some("nvim".into()),
        args: vec!["--line".into(), "{line}".into(), "{file}".into()],
    };
    assert_eq!(
        expand_external_editor_args(&custom_flag, "/tmp/f.rs", None, None, None).unwrap(),
        vec!["/tmp/f.rs"]
    );

    // Zero shell injection: metacharacters stay inside a single argv element.
    let evil_path = "/tmp/foo; rm -rf / $(touch /tmp/pwn) 'a' \"b\".rs";
    let args = expand_external_editor_args(&vscode, evil_path, Some(7), None, None).unwrap();
    assert_eq!(args.len(), 2);
    assert_eq!(args[0], "--goto");
    assert_eq!(args[1], format!("{evil_path}:7"));
}

#[test]
fn expands_only_placeholders_in_the_template() {
    let config = ExternalEditorConfig {
        preset: Some("vscode".into()),
        ..Default::default()
    };
    let file = "/sample/{file}/{col}/{end_line}/target{line}.rs";
    assert_eq!(
        expand_external_editor_args(&config, file, Some(42), Some(60), Some(7)).unwrap(),
        ["--goto".to_owned(), format!("{file}:42:7")]
    );
    assert_eq!(
        expand_external_editor_args(&config, file, Some(42), None, None).unwrap(),
        ["--goto".to_owned(), format!("{file}:42")]
    );
}

#[test]
fn clears_external_editor_comments_through_both_save_entry_points() {
    let dir = tempdir().unwrap();
    let store = Store::open(Directories {
        config: dir.path().join("config"),
        cache: dir.path().join("cache"),
        data: dir.path().join("data"),
    })
    .unwrap();
    let config_path = dir.path().join("config/config.toml");
    let fixture = r#"
# editor section comment
[external_editor] # editor section inline comment
# preset comment
preset = "vscode" # preset inline comment
command = "code" # command inline comment
args = [
# file argument
"{file}",
] # args inline comment

[other]
untouched = true
"#;
    for atomic_save in [false, true] {
        for unknown_key in ["", "keep = true # unknown inline comment\n"] {
            let raw = fixture.replace("\n[other]", &format!("\n{unknown_key}\n[other]"));
            fs::write(&config_path, raw).unwrap();
            let initial = store.editable_config().unwrap();
            let editor = ExternalEditorConfig::default();
            if atomic_save {
                store
                    .save_config_with_profiles_and_editor(
                        &EditableConfigInput {
                            settings: initial.settings,
                            agent_command: None,
                            agent_args: vec![],
                        },
                        &[],
                        None,
                        &editor,
                        Some(&initial.digest),
                    )
                    .unwrap();
            } else {
                store
                    .save_external_editor(&editor, Some(&initial.digest))
                    .unwrap();
            }
            assert_eq!(store.external_editor().unwrap(), editor);
            let raw = fs::read_to_string(&config_path).unwrap();
            let parsed = raw.parse::<toml_edit::DocumentMut>().unwrap();
            assert_eq!(parsed["other"]["untouched"].as_bool(), Some(true));
            assert_eq!(
                parsed.get("external_editor").is_some(),
                !unknown_key.is_empty()
            );
            assert!(raw.contains(unknown_key));
            for comment in [
                "# editor section comment",
                "# editor section inline comment",
                "# preset comment",
                "# preset inline comment",
                "# command inline comment",
                "# file argument",
                "# args inline comment",
            ] {
                assert_eq!(
                    raw.matches(comment).count(),
                    1,
                    "{comment} missing or duplicated in {raw}"
                );
            }
        }
    }
}

#[test]
fn validates_custom_templates_and_rejects_missing_file_or_nul() {
    let missing_file = ExternalEditorConfig {
        preset: Some("custom".into()),
        command: Some("code".into()),
        args: vec!["--line".into(), "{line}".into()],
    };
    assert_eq!(
        validate_external_editor_config(&missing_file),
        Err("external_editor.file_placeholder_missing")
    );

    let nul_arg = ExternalEditorConfig {
        preset: Some("custom".into()),
        command: Some("code".into()),
        args: vec!["{file}\0bad".into()],
    };
    assert_eq!(
        validate_external_editor_config(&nul_arg),
        Err("external_editor.invalid_argument")
    );

    let relative_cmd = ExternalEditorConfig {
        preset: Some("custom".into()),
        command: Some("./bin/ed".into()),
        args: vec!["{file}".into()],
    };
    assert_eq!(
        validate_external_editor_config(&relative_cmd),
        Err("external_editor.command_not_absolute")
    );
}

#[test]
fn read_only_probe_never_executes_binary_and_supports_app_bundle_fallback() {
    let dir = tempdir().unwrap();
    let marker = dir.path().join("executed.marker");
    let trap_bin = dir.path().join("bin/code");
    make_executable(
        &trap_bin,
        &format!("#!/bin/sh\ntouch \"{}\"\n", marker.display()),
    );

    let config = ExternalEditorConfig {
        preset: Some("vscode".into()),
        command: None,
        args: vec![],
    };
    let search = std::env::join_paths([dir.path().join("bin")]).unwrap();
    let status = probe_external_editor_in(&config, Some(&search), Some(dir.path()));
    assert!(status.configured);
    assert!(status.available);
    assert_eq!(
        status.executable.as_deref(),
        Some(fs::canonicalize(&trap_bin).unwrap().to_str().unwrap())
    );
    assert!(
        !marker.exists(),
        "probe must never execute the target binary"
    );

    // Fallback to ~/Applications/<App>.app/... when not on PATH.
    let home_dir = tempdir().unwrap();
    let app_cli = home_dir
        .path()
        .join("Applications/Zed.app/Contents/MacOS/cli");
    make_executable(&app_cli, "#!/bin/sh\nexit 0\n");
    let empty_bin = home_dir.path().join("empty-bin");
    fs::create_dir_all(&empty_bin).unwrap();
    let empty_search = std::env::join_paths([&empty_bin]).unwrap();
    let zed = ExternalEditorConfig {
        preset: Some("zed".into()),
        command: None,
        args: vec![],
    };
    let fallback = probe_external_editor_in(&zed, Some(&empty_search), Some(home_dir.path()));
    assert!(fallback.configured);
    assert!(fallback.available);
    assert_eq!(
        fallback.executable.as_deref(),
        Some(fs::canonicalize(&app_cli).unwrap().to_str().unwrap())
    );
}

#[test]
fn store_persists_external_editor_preserving_comments_and_digest_lock() {
    let dir = tempdir().unwrap();
    let store = Store::open(Directories {
        config: dir.path().join("config"),
        cache: dir.path().join("cache"),
        data: dir.path().join("data"),
    })
    .unwrap();
    let config_path = dir.path().join("config/config.toml");
    fs::write(
        &config_path,
        "# top comment keep\nfont_size = 15.0 # inline keep\ndefault_view = \"reading\"\nunknown_keep = 42\n",
    )
    .unwrap();

    assert!(!store.external_editor().unwrap().is_configured());
    let initial = store.editable_config().unwrap();

    let editor = ExternalEditorConfig {
        preset: Some("cursor".into()),
        command: Some("cursor".into()),
        args: vec!["--goto".into(), "{file}:{line}:{col}".into()],
    };
    let saved = store
        .save_config_with_profiles_and_editor(
            &EditableConfigInput {
                settings: Settings {
                    font_size: 16.0,
                    default_view: ViewMode::Editing,
                    body_font: None,
                    code_font: None,
                    terminal_font: None,
                },
                agent_command: None,
                agent_args: vec![],
            },
            &[],
            None,
            &editor,
            Some(&initial.digest),
        )
        .unwrap();

    // Stale digest must be rejected.
    let conflict = store.save_external_editor(&editor, Some(&initial.digest));
    assert_eq!(
        conflict.unwrap_err().to_string(),
        "config.externally_modified"
    );

    let loaded = store.external_editor().unwrap();
    assert_eq!(loaded, editor);
    let raw = fs::read_to_string(&config_path).unwrap();
    assert!(raw.contains("# top comment keep"));
    assert!(raw.contains("# inline keep"));
    assert!(raw.contains("unknown_keep = 42"));
    assert!(raw.contains("[external_editor]"));

    // Clearing back to System Default removes the table cleanly while keeping comments.
    let _ = store
        .save_external_editor(&ExternalEditorConfig::default(), Some(&saved.digest))
        .unwrap();
    assert!(!store.external_editor().unwrap().is_configured());
    let cleared_raw = fs::read_to_string(&config_path).unwrap();
    assert!(cleared_raw.contains("# top comment keep"));
    assert!(cleared_raw.contains("unknown_keep = 42"));
    assert!(!cleared_raw.contains("[external_editor]"));
}
