//! 设置界面 FFI 边界：保注释保存、冲突保护、Agent 探测与指南管理。
use hortus_ffi::{EditableConfigInfo, EditableConfigInputInfo, WorkspaceCore};
use std::fs;

fn input(font_size: f64, default_view: &str) -> EditableConfigInputInfo {
    EditableConfigInputInfo {
        font_size,
        default_view: default_view.into(),
        body_font: None,
        code_font: None,
        terminal_font: None,
        agent_command: None,
        agent_args: vec![],
    }
}

fn error_kind<T>(result: Result<T, hortus_ffi::CoreError>) -> String {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(error) => format!("{error}"),
    }
}

#[test]
fn editable_config_round_trip_and_guide_management() {
    let root = tempfile::TempDir::new().unwrap();
    let config = root.path().join("config");
    let cache = root.path().join("cache");
    let data = root.path().join("data");
    fs::create_dir_all(&config).unwrap();
    unsafe {
        std::env::set_var("HORTUS_DATA_DIR", &data);
    }
    let core = WorkspaceCore::in_directories(
        config.to_string_lossy().into_owned(),
        cache.to_string_lossy().into_owned(),
    )
    .unwrap();
    let path = config.join("config.toml");
    fs::write(
        &path,
        "# 顶部注释 top\nfont_size = 15.0 # inline 字号\ndefault_view = \"reading\"\nunknown = 1\n\n[[vault]]\npath = \"/vault/a\"\n\n[agent]\ncommand = \"/bin/sh\"\nargs = [\"-c\", \"printf '%s' {guide}\"]\n",
    )
    .unwrap();
    let before: EditableConfigInfo = core.editable_config().unwrap();
    assert_eq!(before.config_path, path.to_string_lossy());
    assert_eq!(before.digest.len(), 64);
    assert_eq!(before.font_size, 15.0);
    assert_eq!(before.default_view, "reading");
    assert_eq!(before.terminal_font, None);
    assert!(before.agent_configured);
    assert_eq!(before.agent_command.as_deref(), Some("/bin/sh"));
    assert_eq!(
        before.agent_args,
        vec!["-c".to_string(), "printf '%s' {guide}".to_string()]
    );
    assert!(before.diagnostics.is_empty(), "{:?}", before.diagnostics);

    let saved = core
        .save_editable_config(
            EditableConfigInputInfo {
                font_size: 19.0,
                default_view: "editing".into(),
                body_font: Some(" Serif ".into()),
                code_font: Some(" Mono ".into()),
                terminal_font: Some("Menlo".into()),
                agent_command: Some("/bin/sh".into()),
                agent_args: vec!["{guide}".into()],
            },
            Some(before.digest.clone()),
        )
        .unwrap();
    assert_eq!(saved.font_size, 19.0);
    assert_eq!(saved.default_view, "editing");
    assert_eq!(before.body_font, None);
    assert_eq!(before.code_font, None);
    assert_eq!(saved.body_font.as_deref(), Some("Serif"));
    assert_eq!(saved.code_font.as_deref(), Some("Mono"));
    assert_eq!(core.body_font().unwrap(), saved.body_font);
    assert_eq!(core.code_font().unwrap(), saved.code_font);
    assert_eq!(saved.terminal_font.as_deref(), Some("Menlo"));
    assert_eq!(core.terminal_font().unwrap().as_deref(), Some("Menlo"));
    let text = fs::read_to_string(&path).unwrap();
    for kept in [
        "# 顶部注释 top",
        "# inline 字号",
        "unknown = 1",
        "[[vault]]",
        "path = \"/vault/a\"",
    ] {
        assert!(text.contains(kept), "missing {kept:?} in:\n{text}");
    }
    assert!(text.contains("font_size = 19.0"), "{text}");

    // 打开后磁盘又被手改：旧指纹拒绝覆盖，原手改保留。
    fs::write(&path, format!("# external\n{text}")).unwrap();
    assert_eq!(
        error_kind(core.save_editable_config(input(20.0, "reading"), Some(saved.digest))),
        "config.externally_modified"
    );
    assert!(fs::read_to_string(&path).unwrap().starts_with("# external"));
    let reloaded = core.editable_config().unwrap();
    let cleared = core
        .save_editable_config(input(20.0, "reading"), Some(reloaded.digest))
        .unwrap();
    assert_eq!(cleared.terminal_font, None);
    assert!(!cleared.agent_configured);
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("terminal_font"), "{text}");
    assert!(!text.contains("[agent]"), "{text}");

    for (font_size, view, expected) in [
        (8.9, "reading", "config.font_size_invalid"),
        (40.1, "reading", "config.font_size_invalid"),
        (15.0, "sideways", "config.default_view_invalid"),
    ] {
        let current = core.editable_config().unwrap();
        assert_eq!(
            error_kind(core.save_editable_config(input(font_size, view), Some(current.digest))),
            expected
        );
    }

    let probe = core.probe_agent_launch("/bin/sh".into(), vec!["{guide}".into()]);
    assert!(probe.available);
    assert_eq!(
        probe.executable.unwrap(),
        fs::canonicalize("/bin/sh")
            .unwrap()
            .to_string_lossy()
            .into_owned()
    );
    assert_eq!(probe.error, None);
    let missing = core.probe_agent_launch("/definitely/missing".into(), vec!["{guide}".into()]);
    assert!(!missing.available);
    assert_eq!(missing.error.as_deref(), Some("agent.not_found"));
    let relative = core.probe_agent_launch("relative/tool".into(), vec!["{guide}".into()]);
    assert_eq!(
        relative.error.as_deref(),
        Some("agent.command_not_absolute")
    );

    let guide = core.agent_guide_state().unwrap();
    assert!(!guide.overridden);
    assert_eq!(guide.text, guide.default_text);
    let custom = "custom guide\nsecond\n";
    let saved_guide = core.save_agent_guide(custom.into()).unwrap();
    assert!(saved_guide.overridden);
    assert_eq!(saved_guide.text, custom);
    assert_eq!(
        core.save_agent_guide(" \n".into()).unwrap_err().to_string(),
        "guide.empty"
    );
    let reset = core.reset_agent_guide().unwrap();
    assert!(!reset.overridden);
    assert_eq!(reset.text, reset.default_text);
    assert!(!config.join("agent-guide.md").exists());
    assert!(!core.reset_agent_guide().unwrap().overridden);

    assert_eq!(core.color_scheme().unwrap(), "system");
    assert_eq!(core.explicit_color_scheme().unwrap(), None);
    fs::write(&path, "\"color_scheme\" = \"system\"\n").unwrap();
    assert_eq!(
        core.explicit_color_scheme().unwrap().as_deref(),
        Some("system")
    );
    fs::write(&path, "color_scheme = 1\n").unwrap();
    assert_eq!(
        error_kind(core.explicit_color_scheme()),
        "config.color_scheme_invalid"
    );
    core.save_color_scheme("dark".into()).unwrap();
    assert_eq!(core.color_scheme().unwrap(), "dark");
    core.save_color_scheme("light".into()).unwrap();
    assert_eq!(core.color_scheme().unwrap(), "light");
    assert_eq!(
        error_kind(core.save_color_scheme("invalid".into())),
        "config.color_scheme_invalid"
    );
}

#[test]
fn font_fields_survive_profile_edits() {
    let root = tempfile::TempDir::new().unwrap();
    let core = WorkspaceCore::in_directories(
        root.path().join("config").to_string_lossy().into_owned(),
        root.path().join("cache").to_string_lossy().into_owned(),
    )
    .unwrap();
    let mut data = input(16.0, "reading");
    data.body_font = Some(" Serif ".into());
    data.code_font = Some(" Mono ".into());
    data.terminal_font = Some(" Term ".into());
    let profile = hortus_ffi::AgentProfileInfo {
        id: "local".into(),
        name: "local".into(),
        command: "sh".into(),
        args: vec!["{guide}".into()],
    };
    let saved = core
        .save_editable_config_with_profiles(data, vec![profile], Some("local".into()), None)
        .unwrap();
    assert_eq!(saved.body_font, core.body_font().unwrap());
    assert_eq!(saved.code_font, core.code_font().unwrap());
    assert_eq!(saved.terminal_font, core.terminal_font().unwrap());
    assert_eq!(saved.agent_profiles.len(), 1);
    let mut data = input(17.0, "editing");
    data.code_font = saved.code_font;
    data.body_font = Some("  ".into());
    data.terminal_font = saved.terminal_font;
    let edited = core
        .save_editable_config_with_profiles(
            data,
            saved.agent_profiles,
            saved.agent_default_profile,
            Some(saved.digest),
        )
        .unwrap();
    assert_eq!(edited.body_font, None);
    assert_eq!(edited.code_font.as_deref(), Some("Mono"));
    assert_eq!(edited.terminal_font.as_deref(), Some("Term"));
    assert_eq!(edited.agent_profiles[0].id, "local");
}

#[test]
fn saving_terminal_profiles_preserves_structured_fields_by_id() {
    let root = tempfile::TempDir::new().unwrap();
    let config = root.path().join("config");
    let core = WorkspaceCore::in_directories(
        config.to_string_lossy().into_owned(),
        root.path().join("cache").to_string_lossy().into_owned(),
    )
    .unwrap();
    let path = config.join("config.toml");
    fs::write(
        &path,
        r#"
font_size = 15.0
[[agent.profiles]]
id = 'legacy'
name = 'Legacy'
command = 'sh'
args = ['{guide}']

[[agent.profiles]]
id = 'structured'
name = 'Old name'
command = 'generic-cli'
args = ['app-server']
adapter = 'codex' # keep adapter comment
home_mode = 'native'
env_unset = ['REMOVE']
[agent.profiles.env]
NO_COLOR = '1'
[agent.profiles.proxy]
mode = 'force_direct'
profile = 'example'
"#,
    )
    .unwrap();
    let before = core.editable_config().unwrap();
    let original = fs::read(&path).unwrap();
    fs::write(&path, "[invalid TOML").unwrap();
    assert!(
        error_kind(core.save_editable_config_with_profiles(
            input(16.0, "reading"),
            before.agent_profiles.clone(),
            Some("structured".into()),
            Some(before.digest.clone()),
        ))
        .contains("config.externally_modified")
    );
    fs::write(&path, original).unwrap();
    let mut profiles = before.agent_profiles;
    profiles[1].name = "New name".into();
    profiles.swap(0, 1);
    let saved = core
        .save_editable_config_with_profiles(
            input(16.0, "reading"),
            profiles,
            Some("structured".into()),
            Some(before.digest),
        )
        .unwrap();
    assert_eq!(saved.agent_profiles[0].name, "New name");
    let text = fs::read_to_string(path).unwrap();
    let profiles = text.split("[[agent.profiles]]").skip(1).collect::<Vec<_>>();
    assert_eq!(profiles.len(), 2);
    let structured = profiles[0];
    assert!(structured.contains("id = 'structured'"));
    for field in [
        "adapter = 'codex' # keep adapter comment",
        "home_mode = 'native'",
        "env_unset = ['REMOVE']",
        "NO_COLOR = '1'",
        "mode = 'force_direct'",
        "profile = 'example'",
    ] {
        assert!(structured.contains(field), "{field}");
    }
    assert!(profiles[1].contains("id = 'legacy'"));
    assert!(!profiles[1].contains("adapter"));
}
