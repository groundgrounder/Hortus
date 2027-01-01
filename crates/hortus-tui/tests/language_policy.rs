mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::{Directories, InMemoryApiSecretStore};
use hortus_tui::doc::Mode;
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::render::SettingsClick;
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::{CliOpenOptions, LiveApiConnectionTester, Workspace, WorkspaceEnv};
use std::fs;
use std::sync::Arc;

fn env_for(dirs: Directories) -> WorkspaceEnv {
    WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    )
}

fn populate_vault(vault: &std::path::Path) {
    fs::create_dir_all(vault).unwrap();
    fs::write(vault.join("note.md"), "# Title\n\nBody text.\n").unwrap();
}

fn open_workspace(vault: &std::path::Path, dirs: Directories, cli_lang: Option<Lang>) -> Workspace {
    Workspace::open_with_cli_options(
        vault,
        CliOpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: cli_lang,
            keymap: None,
        },
        env_for(dirs),
    )
    .unwrap()
}

#[test]
fn config_language_is_used_only_without_cli_override_and_defaults_to_english() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    let cfg_path = dirs.config.join("config.toml");

    // Unset language -> English even under a Chinese locale environment.
    let ws = open_workspace(&vault, dirs.clone(), None);
    assert_eq!(ws.lang, Lang::En);

    fs::write(&cfg_path, "[tui]\nlanguage = \"zh\"\n").unwrap();
    let ws = open_workspace(&vault, dirs.clone(), None);
    assert_eq!(ws.lang, Lang::Zh);

    // Explicit CLI language wins over config.toml.
    let ws = open_workspace(&vault, dirs.clone(), Some(Lang::En));
    assert_eq!(ws.lang, Lang::En);

    // English config also clears any previous Chinese selection.
    fs::write(&cfg_path, "[tui]\nlanguage = \"en\"\n").unwrap();
    let ws = open_workspace(&vault, dirs.clone(), None);
    assert_eq!(ws.lang, Lang::En);
}

#[test]
fn settings_appearance_switches_language_live_and_persists_commented_config() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    let cfg_path = dirs.config.join("config.toml");
    fs::write(
        &cfg_path,
        "# Keep comment\nfont_size = 15.0\n\n[tui]\n# Keep tui comment\ntheme = \"catppuccin_mocha\"\n",
    )
    .unwrap();

    let ws = open_workspace(&vault, dirs.clone(), None);
    assert_eq!(ws.lang, Lang::En);
    let mut h = WorkspaceHarness::new(ws, 140, 40);
    h.frame();
    h.press(KeyCode::Char(','), KeyModifiers::CONTROL);
    h.frame();
    let initial = h.buffer_text();
    assert!(initial.contains("Language"), "{initial}");
    assert!(initial.contains("English"), "{initial}");
    assert!(initial.contains("简体中文"), "{initial}");

    // Keyboard: move to the Language row and toggle with Right.
    for _ in 0..3 {
        h.press(KeyCode::Down, KeyModifiers::empty());
    }
    h.press(KeyCode::Right, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.lang, Lang::Zh);
    let chinese = h.buffer_text();
    assert!(chinese.contains("语言"), "{chinese}");
    assert!(chinese.contains("简体中文"), "{chinese}");
    assert!(chinese.contains("设置"), "{chinese}");
    let config = fs::read_to_string(&cfg_path).unwrap();
    assert!(config.contains("# Keep comment"), "{config}");
    assert!(config.contains("# Keep tui comment"), "{config}");
    assert!(config.contains("language = \"zh\""), "{config}");
    assert!(config.contains("theme = \"catppuccin_mocha\""), "{config}");
    assert!(
        h.ws.settings
            .profiles
            .iter()
            .any(|p| p.id == "openai" && p.name == "OpenAI"),
        "OpenAI preset name must be canonical: {:?}",
        h.ws.settings
            .profiles
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
    );

    // Keyboard: Left toggles back to English and persists "en".
    h.press(KeyCode::Left, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.lang, Lang::En);
    let config = fs::read_to_string(&cfg_path).unwrap();
    assert!(config.contains("# Keep comment"), "{config}");
    assert!(config.contains("# Keep tui comment"), "{config}");
    assert!(config.contains("language = \"en\""), "{config}");

    // Enter on the selected Language row toggles to Chinese.
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.lang, Lang::Zh);
    assert!(
        fs::read_to_string(&cfg_path)
            .unwrap()
            .contains("language = \"zh\"")
    );

    // Mouse click on the English option switches immediately and persists "en".
    let rect = h
        .last_overlay
        .settings_controls
        .iter()
        .find(|(_, action)| *action == SettingsClick::SetLanguage(Lang::En))
        .map(|(rect, _)| *rect)
        .expect("English language option");
    h.click(rect.x, rect.y);
    h.frame();
    assert_eq!(h.ws.lang, Lang::En);
    let config = fs::read_to_string(&cfg_path).unwrap();
    assert!(config.contains("# Keep comment"), "{config}");
    assert!(config.contains("language = \"en\""), "{config}");
}

#[test]
fn saving_config_toml_language_hot_reloads_workspace_language() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    let cfg_path = dirs.config.join("config.toml");
    fs::write(&cfg_path, "# Keep comment\nfont_size = 15.0\n").unwrap();

    let ws = open_workspace(&vault, dirs.clone(), None);
    assert_eq!(ws.lang, Lang::En);
    let mut h = WorkspaceHarness::new(ws, 140, 40);
    h.frame();
    h.ws.open_config_toml_tab().unwrap();

    let updated =
        "# Keep comment\nfont_size = 15.0\n\n[tui]\n# Keep language comment\nlanguage = \"zh\"\n";
    let session = h.ws.active_session_mut();
    let len_u16 = session.text().encode_utf16().count();
    session.doc.replace(0, len_u16, updated).unwrap();
    session.dirty = true;
    h.frame();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.lang, Lang::Zh);
    let text = h.buffer_text();
    assert!(text.contains("设置"), "{text}");
    let saved = fs::read_to_string(&cfg_path).unwrap();
    assert!(saved.contains("# Keep language comment"), "{saved}");
    assert!(saved.contains("language = \"zh\""), "{saved}");

    let updated =
        "# Keep comment\nfont_size = 15.0\n\n[tui]\n# Keep language comment\nlanguage = \"en\"\n";
    let session = h.ws.active_session_mut();
    let len_u16 = session.text().encode_utf16().count();
    session.doc.replace(0, len_u16, updated).unwrap();
    session.dirty = true;
    h.frame();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.lang, Lang::En);
    let text = h.buffer_text();
    assert!(text.contains("Settings"), "{text}");
    assert!(!text.contains("设置"), "{text}");
}

#[test]
fn settings_appearance_language_row_clears_footer_at_regular_and_compact_sizes() {
    let footer_text = "Changes apply right away and save to config.toml.";
    for (cols, rows, min_blank_rows) in [(120u16, 36u16, 2u16), (100, 18, 1)] {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("notes");
        populate_vault(&vault);
        let dirs = test_dirs(&tmp);
        let ws = open_workspace(&vault, dirs, None);
        let mut h = WorkspaceHarness::new(ws, cols, rows);
        h.frame();
        h.press(KeyCode::Char(','), KeyModifiers::CONTROL);
        h.frame();

        let text = h.buffer_text();
        let language_rect = h
            .last_overlay
            .settings_controls
            .iter()
            .find(|(_, action)| *action == SettingsClick::SetLanguage(Lang::En))
            .map(|(rect, _)| *rect)
            .expect("English language option");
        let footer_rect = h
            .last_overlay
            .settings_controls
            .iter()
            .find(|(_, action)| *action == SettingsClick::OpenConfigToml)
            .map(|(rect, _)| *rect)
            .expect("config.toml footer action");
        let language_line = text
            .lines()
            .nth(language_rect.y as usize)
            .expect("language row in buffer");
        let footer_line = text
            .lines()
            .nth(footer_rect.y as usize)
            .expect("footer row in buffer");
        assert!(
            language_line.contains("Language"),
            "{cols}x{rows}: {language_line}"
        );
        assert!(
            language_line.contains("English"),
            "{cols}x{rows}: {language_line}"
        );
        assert!(
            language_line.contains("简体中文"),
            "{cols}x{rows}: {language_line}"
        );
        assert!(
            footer_line.contains(footer_text),
            "{cols}x{rows}: {footer_line}"
        );

        let footer_y = footer_rect.y;
        assert!(
            language_rect.y + min_blank_rows <= footer_y,
            "{cols}x{rows}: language y={}, footer y={footer_y}",
            language_rect.y
        );
        for (rect, action) in &h.last_overlay.settings_controls {
            if matches!(action, SettingsClick::SetLanguage(_)) {
                assert!(
                    rect.y < footer_y && rect.bottom() <= footer_y,
                    "{cols}x{rows}: {action:?} rect {rect:?} overlaps footer y={footer_y}"
                );
            }
        }
    }
}

#[test]
fn saving_custom_theme_toml_clears_cli_theme_override_and_keeps_language() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    let ws = Workspace::open_with_cli_options(
        &vault,
        CliOpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Ascii),
            theme: Some("tokyonight_night".into()),
            lang: Some(Lang::Zh),
            keymap: None,
        },
        env_for(dirs.clone()),
    )
    .unwrap();
    assert_eq!(ws.palette.slug, "tokyonight_night");
    assert_eq!(ws.lang, Lang::Zh);
    let mut h = WorkspaceHarness::new(ws, 140, 40);
    h.frame();
    h.ws.open_custom_theme_tab().unwrap();
    h.frame();
    let theme_path = dirs.config.join("themes/custom.toml");
    let original = fs::read_to_string(&theme_path).unwrap();
    let updated = original.replace(
        "inherits = \"tokyonight_night\"",
        "inherits = \"gruvbox_light_medium\"",
    );
    assert_ne!(original, updated);
    let session = h.ws.active_session_mut();
    let len_u16 = session.text().encode_utf16().count();
    session.doc.replace(0, len_u16, &updated).unwrap();
    session.dirty = true;
    h.frame();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.palette.slug, "custom.toml");
    assert_eq!(h.ws.lang, Lang::Zh);
    assert_eq!(h.ws.cli_theme_override, None);

    let session = h.ws.active_session_mut();
    let len_u16 = session.text().encode_utf16().count();
    session
        .doc
        .replace(0, len_u16, "inherits = \"nonexistent_preset\"\n")
        .unwrap();
    session.dirty = true;
    h.frame();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    h.frame();
    let toast = h.ws.toast.as_deref().unwrap_or("");
    assert!(
        toast.starts_with(tr(Lang::Zh, Key::StatusThemeWarning))
            && toast.contains("nonexistent_preset"),
        "{toast}"
    );
}

#[test]
fn saving_config_toml_language_clears_cli_override_for_later_custom_theme_save() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    let cfg_path = dirs.config.join("config.toml");
    fs::write(&cfg_path, "# Keep comment\nfont_size = 15.0\n").unwrap();

    let ws = open_workspace(&vault, dirs.clone(), Some(Lang::En));
    assert_eq!(ws.lang, Lang::En);
    let mut h = WorkspaceHarness::new(ws, 140, 40);
    h.frame();
    h.ws.open_config_toml_tab().unwrap();

    let updated = "# Keep comment\nfont_size = 15.0\n\n[tui]\nlanguage = \"zh\"\n";
    let session = h.ws.active_session_mut();
    let len_u16 = session.text().encode_utf16().count();
    session.doc.replace(0, len_u16, updated).unwrap();
    session.dirty = true;
    h.frame();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.lang, Lang::Zh);
    assert_eq!(h.ws.cli_lang_override, None);

    h.ws.open_custom_theme_tab().unwrap();
    h.frame();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.lang, Lang::Zh);
    assert_eq!(h.ws.palette.slug, "custom.toml");
}

#[test]
fn saving_config_toml_language_hot_reloads_after_cli_language_override() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    let cfg_path = dirs.config.join("config.toml");
    fs::write(&cfg_path, "# Keep comment\nfont_size = 15.0\n").unwrap();

    let ws = open_workspace(&vault, dirs.clone(), Some(Lang::En));
    assert_eq!(ws.lang, Lang::En);
    assert_eq!(ws.cli_lang_override, Some(Lang::En));
    let mut h = WorkspaceHarness::new(ws, 140, 40);
    h.frame();
    h.ws.open_config_toml_tab().unwrap();

    let updated =
        "# Keep comment\nfont_size = 15.0\n\n[tui]\n# Keep language comment\nlanguage = \"zh\"\n";
    let session = h.ws.active_session_mut();
    let len_u16 = session.text().encode_utf16().count();
    session.doc.replace(0, len_u16, updated).unwrap();
    session.dirty = true;
    h.frame();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.lang, Lang::Zh);
    let text = h.buffer_text();
    assert!(text.contains("设置"), "{text}");
    let saved = fs::read_to_string(&cfg_path).unwrap();
    assert!(saved.contains("# Keep language comment"), "{saved}");
    assert!(saved.contains("language = \"zh\""), "{saved}");
}
