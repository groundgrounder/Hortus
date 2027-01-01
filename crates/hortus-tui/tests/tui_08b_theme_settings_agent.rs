// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Integration tests for custom theme discovery/editing/tokens/ANSI/hot-reload,
//! Settings five-size layout and shortcut guards, and dual-pool Agent activation/persistence/CLI.

mod common;

use common::{WorkspaceHarness, open_ws_options, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_agent::{
    AgentRuntime, ApprovalId, ExitOutcome, RuntimeResult, SessionConfig, Timeouts, Transport,
    TransportEvent,
};
use hortus_config::{InMemoryApiSecretStore, Store, list_tui_theme_stems};
use hortus_tui::doc::Mode;
use hortus_tui::graphics::Rasterizer;
use hortus_tui::i18n::{Key, Lang, format_cli_effort_unsupported, tr};
use hortus_tui::render::SettingsClick;
use hortus_tui::theme::{ANSI_THEME, Palette, Rgb, resolve_theme};
use hortus_tui::tty::{CellMetrics, ProtoArg};
use hortus_tui::workspace::agent::{AgentApprovalState, AgentPicker, EffortLevel};
use hortus_tui::workspace::{
    LiveApiConnectionTester, RightTab, SettingsTab, Workspace, WorkspaceEnv,
};
use ratatui_core::style::Color;
use serde_json::{Value, json};
use std::fs;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

fn open_ws(
    target: &std::path::Path,
    dirs: hortus_config::Directories,
    lang: Lang,
    proto: ProtoArg,
    theme: Option<&str>,
) -> Workspace {
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    Workspace::open(
        target,
        hortus_tui::workspace::OpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(proto),
            theme: theme.map(str::to_owned),
            lang,
        },
        env,
    )
    .unwrap()
}

#[test]
fn a1_custom_themes_discovery_edit_color_mode_tokens_warnings_and_hot_reload() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    let themes = dirs.config.join("themes");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&themes).unwrap();
    fs::write(vault.join("a.md"), "# Note\n\nBody text.\n").unwrap();
    let _store = Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        "font_size = 15.0\n[tui]\ntheme = \"catppuccin_mocha\"\n",
    )
    .unwrap();
    let noctalia_toml = r##"
inherits = "tokyonight_night"
"ui.background" = { bg = "#10141E" }
"ui.text" = "#F0F4FF"
"ui.panel" = { bg = "#202230" }
"ui.statusline" = { bg = "#FF00AA" }
"ui.selection" = { fg = "#00FF88" }
"##;
    fs::write(themes.join("noctalia.toml"), noctalia_toml).unwrap();
    fs::write(
        themes.join("custom.toml"),
        "inherits = \"gruvbox_dark_medium\"\n",
    )
    .unwrap();
    fs::write(themes.join("huge.toml"), vec![b' '; 1024 * 1024 + 1]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(themes.join("noctalia.toml"), themes.join("sym.toml")).unwrap();

    assert_eq!(
        list_tui_theme_stems(&dirs.config),
        vec!["custom", "noctalia"]
    );

    let ws = open_ws(&vault, dirs.clone(), Lang::En, ProtoArg::Ascii, None);
    let mut h = WorkspaceHarness::new(ws, 144, 42);
    h.frame();
    h.ws.open_settings(SettingsTab::Appearance);
    let frame = h.frame_text();
    assert!(
        frame.contains("noctalia") && frame.contains("custom"),
        "{frame}"
    );
    assert!(!frame.contains("sym") && !frame.contains("huge"), "{frame}");

    // Click `noctalia` in Settings -> Appearance and verify palette + config persistence.
    let noctalia_idx =
        h.ws.custom_theme_stems
            .iter()
            .position(|s| s == "noctalia")
            .unwrap();
    let noctalia_rect = h
        .last_overlay
        .settings_controls
        .iter()
        .find(|(_, a)| *a == SettingsClick::SelectCustomTheme(noctalia_idx))
        .map(|(r, _)| *r)
        .expect("noctalia click rect");
    h.click_rect(noctalia_rect);
    assert_eq!(h.ws.palette.slug, "noctalia.toml");
    assert_eq!(
        hortus_config::read_tui_config_from_config(&dirs.config)
            .unwrap()
            .theme
            .as_deref(),
        Some("noctalia")
    );

    // Statusline renders `ui.statusline` (`bar_bg`), panel derives `container_bg`,
    // and `ui.selection` derives high-contrast `accent_fill` / `accent_on_fill`.
    assert_eq!(h.ws.palette.bar_bg, Rgb::hex(0xFF00AA));
    assert_eq!(
        h.ws.palette.container_bg,
        Rgb::hex(0x10141E).mix(Rgb::hex(0x202230), 0.5)
    );
    assert_eq!(h.ws.palette.accent, Rgb::hex(0x00FF88));
    assert!(
        h.ws.palette
            .accent_fill
            .contrast_ratio(h.ws.palette.accent_on_fill)
            >= 4.5
    );
    h.frame();
    let status_bg = h.buffer().cell((40, 41)).unwrap().bg;
    assert_eq!(status_bg, Color::Rgb(0xFF, 0x00, 0xAA));

    // Only `ui.panel` changed still updates `container_bg`.
    fs::write(
        themes.join("panel_only.toml"),
        "inherits = \"catppuccin_mocha\"\n\"ui.panel\" = { bg = \"#303040\" }\n",
    )
    .unwrap();
    let panel_res = resolve_theme(Some("panel_only"), Some(&dirs.config));
    assert_eq!(
        panel_res.palette.container_bg,
        panel_res.palette.doc_bg.mix(Rgb::hex(0x303040), 0.5)
    );

    // Toggling Light on unpaired custom theme keeps `noctalia.toml` intact.
    h.ws.toggle_theme_dark_light(false);
    assert_eq!(h.ws.palette.slug, "noctalia.toml");
    assert_eq!(
        hortus_config::read_tui_config_from_config(&dirs.config)
            .unwrap()
            .theme
            .as_deref(),
        Some("noctalia")
    );
    assert_eq!(
        h.ws.settings.feedback.as_deref(),
        Some(tr(Lang::En, Key::SettingsCustomThemeNoVariants))
    );

    // Edit theme file opens `themes/noctalia.toml` and saving writes back `theme = "noctalia"`.
    h.ws.open_custom_theme_tab().unwrap();
    assert_eq!(h.ws.active_tab_ref().display_name, "themes/noctalia.toml");
    let updated_noctalia = noctalia_toml.replace("#FF00AA", "#1188CC");
    let len_u16 = h.ws.active_session().text().encode_utf16().count();
    h.ws.active_session_mut()
        .doc
        .replace(0, len_u16, &updated_noctalia)
        .unwrap();
    h.ws.active_session_mut().dirty = true;
    h.ws.save_active_tab().unwrap();
    assert_eq!(h.ws.palette.bar_bg, Rgb::hex(0x1188CC));
    assert_eq!(
        hortus_config::read_tui_config_from_config(&dirs.config)
            .unwrap()
            .theme
            .as_deref(),
        Some("noctalia")
    );

    // External modification triggers hot reload on idle poll.
    fs::write(
        themes.join("noctalia.toml"),
        updated_noctalia.replace("#1188CC", "#22AA66"),
    )
    .unwrap();
    assert!(h.ws.poll_config_and_theme_changes());
    assert_eq!(h.ws.palette.bar_bg, Rgb::hex(0x22AA66));

    // Detailed warnings for broken TOML, unknown key, transparent color, and low contrast.
    fs::write(themes.join("broken_one.toml"), "inherits = [invalid").unwrap();
    let broken_warn = resolve_theme(Some("broken_one"), Some(&dirs.config))
        .warning
        .unwrap();
    assert!(
        broken_warn.contains("broken_one.toml") && !broken_warn.contains("custom.toml"),
        "{broken_warn}"
    );
    fs::write(
        themes.join("quirks.toml"),
        r##"
inherits = "ansi"
"ui.background" = { bg = "#FFFFFF" }
"ui.text" = "#EEEEEE"
"ui.statusline" = { bg = "rgba(0, 0, 0, 0)" }
"made.up.key" = "#123456"
"##,
    )
    .unwrap();
    let quirk = resolve_theme(Some("quirks"), Some(&dirs.config));
    assert!(!quirk.palette.ansi);
    let qw = quirk.warning.unwrap();
    assert!(qw.contains("quirks.toml"), "{qw}");
    assert!(qw.contains("ansi"), "{qw}");
    assert!(qw.contains("transparent"), "{qw}");
    assert!(qw.contains("made.up.key"), "{qw}");
    assert!(qw.contains("low contrast"), "{qw}");

    // Paired custom themes (`pair_dark.toml` / `pair_light.toml`) switch cleanly via Dark/Light.
    fs::write(
        themes.join("pair_dark.toml"),
        "inherits = \"catppuccin_mocha\"\n",
    )
    .unwrap();
    fs::write(
        themes.join("pair_light.toml"),
        "inherits = \"catppuccin_latte\"\n",
    )
    .unwrap();
    h.ws.refresh_custom_theme_stems();
    h.ws.apply_theme_slug("pair_dark");
    h.ws.toggle_theme_dark_light(false);
    assert_eq!(h.ws.palette.slug, "pair_light.toml");
    assert!(!h.ws.palette.dark);

    // Legal dot names and custom theme priority over built-in preset name.
    fs::write(themes.join("v1..2.toml"), "inherits = \"kanagawa_wave\"\n").unwrap();
    assert_eq!(
        resolve_theme(Some("v1..2"), Some(&dirs.config))
            .palette
            .slug,
        "v1..2.toml"
    );
    fs::write(
        themes.join("catppuccin-mocha.toml"),
        "inherits = \"gruvbox_light_medium\"\n",
    )
    .unwrap();
    assert_eq!(
        resolve_theme(Some("catppuccin-mocha"), Some(&dirs.config))
            .palette
            .slug,
        "catppuccin-mocha.toml"
    );

    // External editor return clears cli_theme_override and keeps warning detail.
    h.ws.cli_theme_override = Some("catppuccin_mocha".into());
    h.ws.open_custom_theme_tab().unwrap();
    let active_theme_path = match &h.ws.active_tab_ref().kind {
        hortus_tui::workspace::TabKind::CustomThemeToml { path, .. } => path.clone(),
        _ => panic!("expected CustomThemeToml tab"),
    };
    fs::write(&active_theme_path, "inherits = \"missing_base\"\n").unwrap();
    h.ws.reload_after_external_editor(true);
    assert_eq!(h.ws.cli_theme_override, None);
    let toast = h.ws.toast.as_deref().unwrap_or("");
    assert!(toast.contains("missing_base"), "{toast}");

    // Cache fingerprint changes across all color fields.
    let p0 = Palette::default();
    let mut p1 = p0.clone();
    p1.bar_bg = Rgb::hex(0x010203);
    assert_ne!(p0.cache_fingerprint(), p1.cache_fingerprint());
    let mut p2 = p0.clone();
    p2.syn_kw = Rgb::hex(0x040506);
    assert_ne!(p0.cache_fingerprint(), p2.cache_fingerprint());
    let mut p3 = p0.clone();
    p3.add_fg = Rgb::hex(0x070809);
    assert_ne!(p0.cache_fingerprint(), p3.cache_fingerprint());
}

#[test]
fn a1_ansi_theme_has_no_mocha_raster_leak_or_dark_gray_on_dark_gray() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(
        vault.join("a.md"),
        "---\ntitle: Test\n---\n\n# Heading\n\nInline $a+b$ and block:\n\n$$\nL = x^2\n$$\n\n```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n",
    )
    .unwrap();
    fs::write(vault.join("b.md"), "Link to [[a]].\n").unwrap();

    // Direct rasterizer calls under ANSI theme must never emit Mocha RGB pixels.
    let mut r = Rasterizer::new();
    assert!(
        r.rasterize_math_fitted("x^2", true, 40, 6, CellMetrics::DEFAULT, &ANSI_THEME)
            .is_err()
    );
    assert!(
        r.rasterize_mermaid_fitted(
            "flowchart LR\n A-->B",
            400.0,
            40,
            10,
            CellMetrics::DEFAULT,
            &ANSI_THEME
        )
        .is_err()
    );

    let ws = open_ws(&vault, dirs, Lang::En, ProtoArg::Kitty, Some("ansi"));
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    let frame = h.frame_text();
    assert!(h.layout().placements.is_empty(), "ANSI leaked Kitty images");
    assert!(
        !frame.contains('\u{10eeee}'),
        "ANSI leaked placeholder char"
    );

    // Check Search / Tags / Backlinks / Quick Open selected rows have zero DarkGray-on-DarkGray.
    let assert_no_invisible_darkgray = |buf: &ratatui_core::buffer::Buffer, label: &str| {
        let area = buf.area();
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let c = buf.cell((x, y)).unwrap();
                if !c.symbol().trim().is_empty() {
                    assert!(
                        !(c.fg == Color::DarkGray && c.bg == Color::DarkGray),
                        "{label}: DarkGray on DarkGray at ({x},{y}) sym={:?}",
                        c.symbol()
                    );
                }
            }
        }
    };

    h.ws.select_left_tab(hortus_tui::workspace::LeftTab::Search, 120);
    h.ws.search_query.set("Heading");
    h.ws.update_search_hits();
    h.frame();
    assert_no_invisible_darkgray(h.buffer(), "search");

    h.ws.open_quick_open("");
    h.frame();
    assert_no_invisible_darkgray(h.buffer(), "quick_open");
    h.press(KeyCode::Esc, KeyModifiers::NONE);

    h.ws.select_right_tab(RightTab::Backlinks, 120);
    h.frame();
    assert_no_invisible_darkgray(h.buffer(), "backlinks");

    // Visual selection over heading marker / frontmatter must also remain readable.
    h.ws.keymap = hortus_tui::workspace::Keymap::Vim;
    h.ws.active_session_mut().mode = Mode::Edit;
    h.ws.focus = hortus_tui::workspace::FocusPane::Center;
    h.ws.active_session_mut().cursor.line = 0;
    h.press(KeyCode::Char('V'), KeyModifiers::SHIFT);
    h.frame();
    assert_no_invisible_darkgray(h.buffer(), "visual_line");
}

#[test]
fn a1_settings_five_viewports_tail_paths_visible_rows_and_ctrl_s_guard() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    let themes = dirs.config.join("themes");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&themes).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();
    let _store = Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        "font_size = 15.0\n[tui]\ntheme = \"noctalia\"\n\n[agent]\ndefault_profile = \"myapi\"\n\n[[agent.api_profiles]]\nid = \"myapi\"\nname = \"My API\"\nformat = \"openai\"\nbase_url = \"http://127.0.0.1:8080/v1\"\nmodel = \"m1\"\n",
    )
    .unwrap();
    fs::write(
        themes.join("noctalia.toml"),
        "inherits = \"catppuccin_mocha\"\n",
    )
    .unwrap();

    let ws = open_ws(&vault, dirs.clone(), Lang::En, ProtoArg::Ascii, None);
    let mut h = WorkspaceHarness::new(ws, 144, 42);
    h.ws.open_settings(SettingsTab::Appearance);
    for (w, ht) in [(144, 42), (100, 30), (80, 24), (60, 18), (30, 12)] {
        h.resize(w, ht);
        let text = h.frame_text();
        let modal = h.last_overlay.modal_rect.expect("modal_rect");
        assert_eq!(
            h.last_overlay.settings_tabs.len(),
            3,
            "missing tabs at {w}x{ht}:\n{text}"
        );
        for &(rect, _) in &h.last_overlay.settings_controls {
            assert!(
                rect.x >= modal.x
                    && rect.right() <= modal.right()
                    && rect.y >= modal.y
                    && rect.bottom() <= modal.bottom(),
                "control out of bounds at {w}x{ht}: {rect:?} vs {modal:?}"
            );
        }
        assert!(
            text.contains("noctalia.toml"),
            "path tail lost at {w}x{ht}:\n{text}"
        );
    }

    // At 30x12, if row 3 (Language) is not rendered, keyboard cannot activate it directly.
    h.ws.settings.scroll_offset = 0;
    h.frame();
    if !h.last_overlay.settings_visible_rows.contains(&3) {
        let before_lang = h.ws.lang;
        h.ws.settings.selected_row = 3;
        h.press(KeyCode::Enter, KeyModifiers::NONE);
        h.press(KeyCode::Right, KeyModifiers::NONE);
        assert_eq!(h.ws.lang, before_lang);
    }

    // Down scrolls hidden rows into view cleanly on 30x12.
    h.ws.settings.selected_row = 0;
    h.ws.settings.scroll_offset = 0;
    h.frame();
    for _ in 0..3 {
        h.press(KeyCode::Down, KeyModifiers::NONE);
    }
    h.frame();
    assert!(
        h.last_overlay.settings_visible_rows.contains(&3),
        "expected row 3 to scroll into view at 30x12"
    );

    // Ctrl+S on Settings Agent tab must never toggle show_api_key; other Ctrl chords ignored.
    h.resize(100, 30);
    h.ws.switch_settings_tab(SettingsTab::Agent);
    h.ws.settings.api_key_draft.set("sk-secret-value");
    h.ws.settings.show_api_key = false;
    h.frame();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(!h.ws.settings.show_api_key, "Ctrl+S exposed API key");
    h.press(KeyCode::Char('t'), KeyModifiers::CONTROL);
    assert!(!h.ws.settings.is_testing_connection(), "Ctrl+T ran test");
    h.press(KeyCode::Char('1'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.settings.tab, SettingsTab::Agent, "Ctrl+1 switched tab");
    h.press(KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert!(h.ws.settings.open, "Ctrl+O closed Settings");

    // In editing mode, Ctrl+S commits and saves BaseUrl.
    h.ws.settings.selected_row = 1;
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    h.ws.settings.base_url_draft.set("http://127.0.0.1:9099/v1");
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(h.ws.settings.editing_field.is_none());
    let saved = Store::open(dirs).unwrap().api_agent_profiles().unwrap();
    assert_eq!(saved[0].base_url, "http://127.0.0.1:9099/v1");
}

#[test]
fn a2_three_cli_profiles_ordering_arrows_activation_and_restart_persistence() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();
    let _store = Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        r#"font_size = 15.0
default_view = "reading"

[agent]
default_profile = "omp"

[[agent.profiles]]
id = "omp"
name = "OMP"
command = "omp"
adapter = "acp"

[[agent.profiles]]
id = "agy"
name = "Antigravity CLI"
command = "agy"
adapter = "acp"

[[agent.profiles]]
id = "codex"
name = "Codex"
command = "codex"
adapter = "codex"
"#,
    )
    .unwrap();

    let ws = open_ws(&vault, dirs.clone(), Lang::En, ProtoArg::Ascii, None);
    let mut h = WorkspaceHarness::new(ws, 60, 18);
    let ids: Vec<&str> = h.ws.agent.profiles.iter().map(|p| p.id()).collect();
    assert_eq!(ids, vec!["omp", "agy", "codex"]);
    let opt_ids: Vec<&str> =
        h.ws.agent
            .model_options
            .iter()
            .map(|o| o.profile_id.as_str())
            .collect();
    assert_eq!(opt_ids, vec!["omp", "agy", "codex"]);

    // Settings Agent lists configured CLI profiles first and selects active `omp` (idx 0).
    h.ws.open_settings(SettingsTab::Agent);
    assert_eq!(h.ws.settings.active_profile_idx, 0);
    let cfg_ids: Vec<&str> =
        h.ws.settings
            .profiles
            .iter()
            .take(3)
            .map(|p| p.id.as_str())
            .collect();
    assert_eq!(cfg_ids, vec!["omp", "agy", "codex"]);
    assert!(h.ws.settings.profiles.iter().take(3).all(|p| p.configured));
    assert!(h.ws.settings.profiles.iter().skip(3).all(|p| !p.configured));

    // At 60x18, `›` arrow has a clickable NextProfile hit rect and steps forward;
    // once scrolled past the first item, `‹` renders with a clickable PrevProfile hit rect.
    h.frame();
    let next_rect = h
        .last_overlay
        .settings_controls
        .iter()
        .find(|(_, a)| *a == SettingsClick::NextProfile)
        .map(|(r, _)| *r)
        .expect("NextProfile arrow hit rect");
    h.click_rect(next_rect);
    assert_eq!(h.ws.agent.selected_profile_id, "agy");
    h.frame();
    let prev_rect = (0..6)
        .find_map(|_| {
            if let Some((r, _)) = h
                .last_overlay
                .settings_controls
                .iter()
                .find(|(_, a)| *a == SettingsClick::PrevProfile)
            {
                return Some(*r);
            }
            let nr = h
                .last_overlay
                .settings_controls
                .iter()
                .find(|(_, a)| *a == SettingsClick::NextProfile)
                .map(|(r, _)| *r)?;
            h.click_rect(nr);
            h.frame();
            None
        })
        .expect("PrevProfile arrow hit rect");
    let before_prev = h.ws.settings.active_profile_idx;
    h.click_rect(prev_rect);
    assert_eq!(h.ws.settings.active_profile_idx, before_prev - 1);

    // Switching to `codex` in Settings updates active id and persists `default_profile`.
    h.ws.select_settings_profile(2);
    assert_eq!(h.ws.agent.selected_profile_id, "codex");
    assert_eq!(
        Store::open(dirs.clone())
            .unwrap()
            .editable_config()
            .unwrap()
            .agent_default_profile
            .as_deref(),
        Some("codex")
    );

    // Switching to `agy` via right-rail model picker persists `default_profile` across reopen.
    let agy_opt =
        h.ws.agent
            .model_options
            .iter()
            .position(|o| o.profile_id == "agy")
            .unwrap();
    assert!(h.ws.select_agent_model_option(agy_opt));
    assert_eq!(h.ws.agent.selected_profile_id, "agy");
    assert_eq!(
        Store::open(dirs.clone())
            .unwrap()
            .editable_config()
            .unwrap()
            .agent_default_profile
            .as_deref(),
        Some("agy")
    );

    drop(h);
    let mut reopened = open_ws(&vault, dirs, Lang::En, ProtoArg::Ascii, None);
    assert_eq!(reopened.agent.selected_profile_id, "agy");
    reopened.open_settings(SettingsTab::Agent);
    assert_eq!(reopened.settings.active_profile_idx, 1);
}

struct MockControlsAcpTransport {
    inbound: mpsc::Receiver<TransportEvent>,
    inject: mpsc::Sender<TransportEvent>,
    sent_levels: Arc<Mutex<Vec<String>>>,
}

fn line_bytes(v: Value) -> Vec<u8> {
    let mut b = serde_json::to_vec(&v).unwrap();
    b.push(b'\n');
    b
}

impl Transport for MockControlsAcpTransport {
    fn send(&mut self, frame: Vec<u8>) -> RuntimeResult<()> {
        let msg: Value = serde_json::from_slice(&frame).unwrap();
        let method = msg["method"].as_str().unwrap_or_default();
        let id = msg["id"].clone();
        match method {
            "initialize" => {
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": 1,
                        "agentCapabilities": {}
                    }
                }))));
            }
            "session/new" => {
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "sessionId": "s1",
                        "configOptions": [
                            {
                                "id": "model",
                                "category": "model",
                                "currentValue": "alpha-1",
                                "options": [
                                    {"value": "alpha-1", "name": "Alpha One"},
                                    {"value": "beta-2", "name": "Beta Two"}
                                ]
                            },
                            {
                                "id": "thought_level",
                                "category": "thought_level",
                                "currentValue": "low",
                                "options": [
                                    {"value": "default", "name": "Default"},
                                    {"value": "low", "name": "Low"},
                                    {"value": "high", "name": "High"}
                                ]
                            }
                        ]
                    }
                }))));
            }
            "session/set_config_option" => {
                let val = msg["params"]["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let cfg_id = msg["params"]["configId"].as_str().unwrap_or_default();
                if cfg_id == "thought_level" {
                    self.sent_levels.lock().unwrap().push(val.clone());
                }
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "configOptions": [
                            {
                                "id": "model",
                                "category": "model",
                                "currentValue": if cfg_id == "model" { val.as_str() } else { "alpha-1" },
                                "options": [
                                    {"value": "alpha-1", "name": "Alpha One"},
                                    {"value": "beta-2", "name": "Beta Two"}
                                ]
                            },
                            {
                                "id": "thought_level",
                                "category": "thought_level",
                                "currentValue": if cfg_id == "thought_level" { val.as_str() } else { "low" },
                                "options": [
                                    {"value": "default", "name": "Default"},
                                    {"value": "low", "name": "Low"},
                                    {"value": "high", "name": "High"}
                                ]
                            }
                        ]
                    }
                }))));
            }
            "session/prompt" => {
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"stopReason": "end_turn"}
                }))));
            }
            _ => {}
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> RuntimeResult<Option<TransportEvent>> {
        match self.inbound.recv_timeout(timeout) {
            Ok(ev) => Ok(Some(ev)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Ok(Some(TransportEvent::Eof)),
        }
    }

    fn shutdown(&mut self, _: &Timeouts) -> RuntimeResult<ExitOutcome> {
        Ok(ExitOutcome {
            code: Some(0),
            group_reaped: true,
            ..ExitOutcome::default()
        })
    }
}

#[test]
fn a2_cli_refresh_controls_effort_slash_approval_and_standalone_hint() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();
    let _store = Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        "[agent]\ndefault_profile = \"acp\"\n\n[[agent.profiles]]\nid = \"acp\"\nname = \"Mock ACP\"\ncommand = \"mock-acp\"\nadapter = \"acp\"\n",
    )
    .unwrap();

    let sent_levels = Arc::new(Mutex::new(Vec::new()));
    let sent_ref = Arc::clone(&sent_levels);
    let factory: Arc<dyn Fn() -> AgentRuntime + Send + Sync> = Arc::new(move || {
        let levels = Arc::clone(&sent_ref);
        AgentRuntime::with_transport_factory(move |_cfg: &SessionConfig| {
            let (tx, rx) = mpsc::channel();
            Ok(Box::new(MockControlsAcpTransport {
                inbound: rx,
                inject: tx,
                sent_levels: Arc::clone(&levels),
            }) as Box<dyn Transport>)
        })
    });

    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    )
    .with_cli_runtime_factory(factory);
    let ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    common::wait_for_snapshot_ready(&mut h.ws);

    // CLI model picker hides Refresh models button; calling refresh_agent_models gives toast.
    h.ws.select_right_tab(RightTab::Agent, 120);
    h.ws.toggle_agent_picker(AgentPicker::Model);
    h.frame();
    assert!(h.last_overlay.agent_refresh_models_trigger.is_none());
    assert!(!h.ws.refresh_agent_models());
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::AgentRefreshModelsCliHint))
    );
    h.ws.agent.picker = None;

    // Unknown single-token slash command does not trigger /model picker.
    h.type_str("/xyz");
    assert!(h.ws.agent.filtered_slash_commands().is_empty());
    assert_eq!(h.ws.agent.picker, None);
    h.ws.agent.draft.clear();

    // /stop while idle reports toast.
    assert!(h.ws.execute_agent_slash_command("/stop"));
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::AgentSlashStopIdle))
    );

    // Start CLI session so handshake controls populate models + thought levels.
    assert!(h.ws.send_agent_message("hello".into()));
    let deadline = Instant::now() + Duration::from_secs(3);
    while !h.ws.agent.has_active_backend() && Instant::now() < deadline {
        h.ws.poll_agent_events();
        thread::sleep(Duration::from_millis(5));
    }
    assert!(h.ws.agent.has_active_backend());
    assert_eq!(h.ws.agent.selected_model_id, "alpha-1");

    // Unsupported effort level (`medium`) fails with toast without mutating `effort`.
    assert!(h.ws.set_agent_effort(EffortLevel::Low));
    assert!(!h.ws.set_agent_effort(EffortLevel::Medium));
    assert_eq!(h.ws.agent.effort, EffortLevel::Low);
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(format_cli_effort_unsupported(
            Lang::En,
            tr(Lang::En, Key::AgentEffortMedium)
        ))
        .as_deref()
    );
    // Default resets cleanly via CLI `default` choice.
    assert!(h.ws.set_agent_effort(EffortLevel::Default));
    assert_eq!(h.ws.agent.effort, EffortLevel::Default);
    assert!(sent_levels.lock().unwrap().iter().any(|l| l == "default"));

    // `/model beta-2` switches model directly.
    assert!(h.ws.execute_agent_slash_command("/model beta-2"));
    assert_eq!(h.ws.agent.selected_model_id, "beta-2");

    // Failed approval decision keeps pending approval card and shows toast.
    h.ws.agent.pending_approval = Some(AgentApprovalState {
        id: ApprovalId(999),
        title: "Write file".into(),
        selected: 0,
    });
    h.ws.toast = None;
    assert!(
        !h.ws
            .resolve_agent_approval(hortus_agent::ApprovalDecision::AllowOnce)
    );
    assert!(h.ws.agent.pending_approval.is_some());
    assert!(h.ws.toast.is_some());

    // Standalone mode banner and Ctrl+M hint that Agent requires a folder.
    let single = tmp.path().join("solo.md");
    fs::write(&single, "# Solo\n").unwrap();
    let solo_ws = open_ws(&single, dirs, Lang::En, ProtoArg::Ascii, None);
    let mut sh = WorkspaceHarness::new(solo_ws, 100, 30);
    let solo_frame = sh.frame_text();
    assert!(solo_frame.contains("Agent"), "{solo_frame}");
    sh.press(KeyCode::Char('m'), KeyModifiers::CONTROL);
    assert_eq!(
        sh.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::AgentStandaloneOnlyHint))
    );
}
