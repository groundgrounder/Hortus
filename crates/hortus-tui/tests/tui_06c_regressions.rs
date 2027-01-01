// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Targeted regression tests for cross-platform quoted fences, backslash upgrade and
//! state-tab safety, root identity snapshots, leftmost-longest CLI redaction, key-rotated
//! model refresh invalidation, non-blocking CLI handshake cancel, Ctrl+W/narrow focus
//! isolation, collapsed drawer delete guards, expanded single-line math, and table nav.

mod common;

use common::{WorkspaceHarness, open_ws_options, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_agent::api::{ApiCancellation, ApiConnectionConfig, ApiError};
use hortus_agent::{
    AgentEvent, AgentRuntime, ExitOutcome, ItemId, RuntimeResult, SessionConfig, Timeouts,
    Transport, TransportEvent, TurnId, TurnStatus,
};
use hortus_config::{ApiSecretStore, InMemoryApiSecretStore, Store};
use hortus_tui::app::vim::VimMode;
use hortus_tui::doc::layout::RowKind;
use hortus_tui::doc::{DrawerId, LineRole, Mode, SourcePos};
use hortus_tui::i18n::Lang;
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::agent::{AgentPanelState, ApiModelsFetcher, apply_cli_event};
use hortus_tui::workspace::{
    CliOpenOptions, FocusPane, Keymap, LeftTab, LiveApiConnectionTester, RightTab, Workspace,
    WorkspaceEnv,
};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

fn open_ws(
    target: &Path,
    tmp: &tempfile::TempDir,
    mode: Option<Mode>,
    keymap: Option<Keymap>,
    lang: Option<Lang>,
) -> Workspace {
    let env = WorkspaceEnv::for_dirs(
        test_dirs(tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    Workspace::open_with_cli_options(
        target,
        CliOpenOptions {
            mode,
            proto_arg: Some(ProtoArg::Ascii),
            theme: Some("catppuccin_mocha".into()),
            lang,
            keymap,
        },
        env,
    )
    .unwrap()
}

fn type_str(h: &mut WorkspaceHarness, s: &str) {
    for ch in s.chars() {
        h.press(KeyCode::Char(ch), KeyModifiers::NONE);
    }
}

#[cfg(unix)]
#[test]
fn upgrade_rejects_lossy_backslash_filename_and_revalidates_state_tabs_and_root_identity() {
    // 1. Unix literal backslash filename `sub\a.md` must never rewrite `sub/a.md`.
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("vault");
    fs::create_dir_all(dir.join("sub")).unwrap();
    let bs_file = dir.join(r"sub\a.md");
    let nested_file = dir.join("sub").join("a.md");
    fs::write(&bs_file, "first").unwrap();
    fs::write(&nested_file, "second").unwrap();

    let mut h = WorkspaceHarness::new(
        open_ws(
            &bs_file,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Default),
            Some(Lang::En),
        ),
        100,
        30,
    );
    h.frame();
    type_str(&mut h, "X");
    let upgraded = h.ws.upgrade_standalone_to_folder();
    assert!(upgraded.is_ok(), "upgrade should not error: {upgraded:?}");
    if upgraded.unwrap() {
        h.ws.save_active_tab().unwrap();
        assert_eq!(fs::read_to_string(&bs_file).unwrap(), "Xfirst");
    } else {
        assert_eq!(fs::read_to_string(&bs_file).unwrap(), "first");
    }
    assert_eq!(fs::read_to_string(&nested_file).unwrap(), "second");

    // 2. Pre-upgrade custom.toml tab symlinked into vault parent must refuse save & external editor.
    let tmp2 = tempfile::tempdir().unwrap();
    let dirs2 = test_dirs(&tmp2);
    let vault2 = tmp2.path().join("notes");
    fs::create_dir_all(&vault2).unwrap();
    let note2 = vault2.join("note.md");
    fs::write(&note2, "# Note\n").unwrap();
    let theme_in_vault = vault2.join("custom.toml");
    fs::write(&theme_in_vault, "# original theme\n").unwrap();
    fs::create_dir_all(&dirs2.config).unwrap();
    std::os::unix::fs::symlink(&vault2, dirs2.config.join("themes")).unwrap();

    let env2 = WorkspaceEnv::for_dirs(
        dirs2,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let mut ws2 = Workspace::open(
        &note2,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env2,
    )
    .unwrap();
    ws2.open_custom_theme_tab().unwrap();
    assert!(ws2.upgrade_standalone_to_folder().unwrap());
    ws2.active_session_mut().replace_doc_byte_range_atomic(
        0,
        0,
        "# edited\n",
        SourcePos {
            line: 0,
            byte_col: 0,
        },
    );
    assert!(ws2.save_active_tab().is_err());
    assert!(ws2.active_session().dirty, "modified draft must be kept");
    assert_eq!(
        fs::read_to_string(&theme_in_vault).unwrap(),
        "# original theme\n"
    );
    assert!(!ws2.queue_external_editor());

    // 3. Swapping vault directory at same path invalidates `ensure_usable_history_snapshot`.
    let tmp3 = tempfile::tempdir().unwrap();
    let dirs3 = test_dirs(&tmp3);
    let vault3 = tmp3.path().join("v");
    let moved3 = tmp3.path().join("v_moved");
    fs::create_dir_all(&vault3).unwrap();
    fs::write(vault3.join("a.md"), "# Orig\n").unwrap();
    let env3 = WorkspaceEnv::for_dirs(
        dirs3,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws3 = Workspace::open(
        &vault3,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env3,
    )
    .unwrap();
    ws3.history_session_id = None;
    fs::rename(&vault3, &moved3).unwrap();
    fs::create_dir_all(&vault3).unwrap();
    fs::write(vault3.join("a.md"), "# Impostor\n").unwrap();
    assert!(ws3.ensure_usable_history_snapshot().is_none());
}

#[test]
fn cli_stream_redacts_leftmost_longest_overlapping_prefixes_and_utf8_boundaries() {
    let short_key = "SHORT1";
    let long_key = "LONGER_KEY_1234";
    let mut agent = AgentPanelState::default();
    agent.record_secret(short_key);
    agent.record_secret(long_key);
    let turn = TurnId(1);
    apply_cli_event(
        &mut agent,
        AgentEvent::TextDelta {
            turn,
            item: ItemId(1),
            text: format!("pre {short_key} mid {long_key} post"),
        },
        Lang::En,
    );
    let live_text = &agent.messages.last().unwrap().text;
    assert!(!live_text.contains(short_key), "live leak: {live_text}");
    assert!(!live_text.contains(long_key), "live leak: {live_text}");
    apply_cli_event(
        &mut agent,
        AgentEvent::TurnFinished {
            turn,
            status: TurnStatus::Completed,
            usage: None,
            resolved_model: None,
        },
        Lang::En,
    );
    let tr = agent.transcript_json("");
    assert!(!tr.contains(short_key), "transcript leak: {tr}");
    assert!(!tr.contains(long_key), "transcript leak: {tr}");

    // Overlapping prefix ending: `aa-short` + `aa-short-abcdefghij`, stream ends at `aa-short-abcdef`.
    let mut ov = AgentPanelState::default();
    ov.record_secret("aa-short");
    ov.record_secret("aa-short-abcdefghij");
    let t2 = TurnId(2);
    apply_cli_event(
        &mut ov,
        AgentEvent::TextDelta {
            turn: t2,
            item: ItemId(1),
            text: "hi aa-short-abcdef".into(),
        },
        Lang::En,
    );
    assert!(!ov.messages.last().unwrap().text.contains("-abcdef"));
    assert!(!ov.messages.last().unwrap().text.contains("aa-short"));
    apply_cli_event(
        &mut ov,
        AgentEvent::TurnFinished {
            turn: t2,
            status: TurnStatus::Completed,
            usage: None,
            resolved_model: None,
        },
        Lang::En,
    );
    let ov_final = &ov.messages.last().unwrap().text;
    assert!(!ov_final.contains("-abcdef"), "suffix leaked: {ov_final}");
    assert!(ov_final.contains("[REDACTED]"), "{ov_final}");
    let ov_tr = ov.transcript_json("");
    assert!(
        !ov_tr.contains("-abcdef"),
        "transcript suffix leaked: {ov_tr}"
    );

    // Conservative 6-byte prefix masking on ASCII and UTF-8 without slicing panic.
    let mut u = AgentPanelState::default();
    u.record_secret("answerXYZ");
    u.record_secret("中文密钥ABC");
    let t3 = TurnId(3);
    apply_cli_event(
        &mut u,
        AgentEvent::TextDelta {
            turn: t3,
            item: ItemId(1),
            text: "answer".into(),
        },
        Lang::En,
    );
    apply_cli_event(
        &mut u,
        AgentEvent::TurnFinished {
            turn: t3,
            status: TurnStatus::Completed,
            usage: None,
            resolved_model: None,
        },
        Lang::En,
    );
    assert_eq!(u.messages.last().unwrap().text, "[REDACTED]");

    let mut zh = AgentPanelState::default();
    zh.record_secret("中文密钥ABC");
    let t4 = TurnId(4);
    apply_cli_event(
        &mut zh,
        AgentEvent::TextDelta {
            turn: t4,
            item: ItemId(1),
            text: "中文".into(),
        },
        Lang::En,
    );
    apply_cli_event(
        &mut zh,
        AgentEvent::TurnFinished {
            turn: t4,
            status: TurnStatus::Completed,
            usage: None,
            resolved_model: None,
        },
        Lang::En,
    );
    assert_eq!(zh.messages.last().unwrap().text, "[REDACTED]");
}

struct GatedModelsFetcher {
    started: mpsc::Sender<()>,
    release: Arc<Mutex<mpsc::Receiver<()>>>,
}

impl ApiModelsFetcher for GatedModelsFetcher {
    fn fetch_models(
        &self,
        _connection: ApiConnectionConfig,
        _cancel: ApiCancellation,
    ) -> Result<Vec<String>, ApiError> {
        let _ = self.started.send(());
        let _ = self
            .release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(3));
        Ok(vec!["stale-model".into()])
    }
}

#[test]
fn rotating_only_api_key_invalidates_inflight_models_refresh() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();
    let _store = Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        "[agent]\ndefault_profile = \"p1\"\n\n\
         [[agent.api_profiles]]\nid = \"p1\"\nname = \"API\"\nformat = \"openai\"\nbase_url = \"https://example.invalid/v1\"\nmodel = \"m1\"\n",
    )
    .unwrap();

    let secrets = Arc::new(InMemoryApiSecretStore::new());
    secrets.save_key("p1", "old-key-12345").unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let fetcher = Arc::new(GatedModelsFetcher {
        started: started_tx,
        release: Arc::new(Mutex::new(release_rx)),
    });
    let env = WorkspaceEnv::for_dirs(
        dirs,
        secrets.clone(),
        Arc::new(LiveApiConnectionTester),
        false,
    )
    .with_models_fetcher(fetcher);
    let mut ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    assert!(!ws.agent.has_active_backend());
    assert!(ws.refresh_agent_models());
    started_rx.recv_timeout(Duration::from_secs(3)).unwrap();

    // Rotate ONLY the API key and reload profiles.
    secrets.save_key("p1", "new-key-98765").unwrap();
    ws.reload_settings_profiles();
    let _ = release_tx.send(());
    for _ in 0..20 {
        ws.poll_agent_events();
        thread::sleep(Duration::from_millis(10));
    }
    let cached = ws.models_store.read_all().unwrap_or_default();
    assert!(
        cached
            .get("p1")
            .is_none_or(|list| !list.contains(&"stale-model".to_string())),
        "stale model leaked after key rotation: {cached:?}"
    );
}

struct DummyTransport;
impl Transport for DummyTransport {
    fn send(&mut self, _: Vec<u8>) -> RuntimeResult<()> {
        Ok(())
    }
    fn receive(&mut self, timeout: Duration) -> RuntimeResult<Option<TransportEvent>> {
        thread::sleep(timeout.min(Duration::from_millis(10)));
        Ok(None)
    }
    fn shutdown(&mut self, _: &Timeouts) -> RuntimeResult<ExitOutcome> {
        Ok(ExitOutcome::default())
    }
}

#[test]
fn cancelling_slow_cli_handshake_returns_non_blocking() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();
    let _store = Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        "[agent]\ndefault_profile = \"cli\"\n\n\
         [[agent.profiles]]\nid = \"cli\"\nname = \"CLI\"\ncommand = \"mock-codex\"\nadapter = \"codex\"\n",
    )
    .unwrap();

    let entered = Arc::new(AtomicBool::new(false));
    let entered_ref = Arc::clone(&entered);
    let factory: Arc<dyn Fn() -> AgentRuntime + Send + Sync> = Arc::new(move || {
        let e = Arc::clone(&entered_ref);
        AgentRuntime::with_transport_factory(move |_cfg: &SessionConfig| {
            e.store(true, Ordering::Release);
            thread::sleep(Duration::from_millis(500));
            Ok(Box::new(DummyTransport) as Box<dyn Transport>)
        })
    });
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    )
    .with_cli_runtime_factory(factory);
    let mut ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    common::wait_for_snapshot_ready(&mut ws);
    assert!(ws.send_agent_message("hello".into()));
    let wait_start = Instant::now();
    while !entered.load(Ordering::Acquire) && wait_start.elapsed() < Duration::from_secs(2) {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(entered.load(Ordering::Acquire));
    let t0 = Instant::now();
    assert!(ws.cancel_agent_turn());
    let elapsed = t0.elapsed();
    // Allow durable atomic transcript/session fsyncs (~100 ms on journaled ext4) while still
    // proving cancel does not wait on the 500 ms handshake.
    assert!(
        elapsed < Duration::from_millis(250),
        "cancel blocked UI loop for {elapsed:?}"
    );
    ws.agent.join_cli_reapers();
}

#[test]
fn ctrl_w_isolation_single_step_navigation_narrow_focus_and_pending_prefix_clears() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "alpha\nbeta\n").unwrap();
    fs::write(vault.join("b.md"), "gamma\n").unwrap();

    // 1. Keymap::Default closes active tab with Ctrl+W even from left rail.
    let mut hd = WorkspaceHarness::new(
        open_ws(
            &vault,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Default),
            Some(Lang::En),
        ),
        120,
        36,
    );
    hd.ws.open_note_tab("b.md", None).unwrap();
    assert_eq!(hd.ws.tabs.len(), 2);
    hd.ws.select_left_tab(LeftTab::Files, 120);
    hd.frame();
    hd.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert_eq!(hd.ws.tabs.len(), 1);

    // 2. Keymap::Vim: Insert Ctrl+W does not close tab; Normal Ctrl+W h/l step through Center;
    // Ctrl+W c closes tab; Ctrl+W then Ctrl+C cancels prefix without killing active Agent turn.
    let mut hv = WorkspaceHarness::new(
        open_ws(
            &vault,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        120,
        36,
    );
    hv.ws.open_note_tab("b.md", None).unwrap();
    hv.frame();
    type_str(&mut hv, "i");
    assert_eq!(hv.ws.vim.mode, VimMode::Insert);
    hv.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert_eq!(hv.ws.tabs.len(), 2);
    hv.press(KeyCode::Esc, KeyModifiers::NONE);

    hv.ws.select_right_tab(RightTab::Outline, 120);
    hv.frame();
    hv.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(hv.ws.pending_ctrl_w);
    hv.press(KeyCode::Char('h'), KeyModifiers::NONE);
    assert_eq!(hv.ws.focus, FocusPane::Center);
    hv.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    hv.press(KeyCode::Char('h'), KeyModifiers::NONE);
    assert_eq!(hv.ws.focus, FocusPane::Left);
    hv.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    hv.press(KeyCode::Char('l'), KeyModifiers::NONE);
    assert_eq!(hv.ws.focus, FocusPane::Center);
    hv.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    hv.press(KeyCode::Char('l'), KeyModifiers::NONE);
    assert_eq!(hv.ws.focus, FocusPane::Right);

    hv.ws.agent.active_turn = Some(TurnId(42));
    hv.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(hv.ws.pending_ctrl_w);
    hv.press(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(!hv.ws.pending_ctrl_w);
    assert_eq!(hv.ws.agent.active_turn, Some(TurnId(42)));

    hv.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    hv.press(KeyCode::Char('c'), KeyModifiers::NONE);
    assert_eq!(hv.ws.tabs.len(), 1);

    // 3. Standalone Vim Normal does not enter Ctrl+W prefix.
    let single = tmp.path().join("single.md");
    fs::write(&single, "hi\n").unwrap();
    let mut hs = WorkspaceHarness::new(
        open_ws(
            &single,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hs.frame();
    hs.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(!hs.ws.pending_ctrl_w);
    type_str(&mut hs, "i");
    assert_eq!(hs.ws.vim.mode, VimMode::Insert);
    // Upgrading standalone while in Vim Insert seals undo and leaves Insert.
    assert!(hs.ws.upgrade_standalone_to_folder().unwrap());
    assert_eq!(hs.ws.vim.mode, VimMode::Normal);

    // 4. Resize wide -> narrow -> wide clears narrow_overlay_pane and hidden rail focus.
    let mut hr = WorkspaceHarness::new(
        open_ws(
            &vault,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Default),
            Some(Lang::En),
        ),
        120,
        36,
    );
    hr.ws.toggle_left_rail(120); // hide left rail in wide mode
    hr.resize(80, 24);
    hr.ws.toggle_left_rail(80); // open narrow left overlay
    assert_eq!(hr.ws.focus, FocusPane::Left);
    assert_eq!(hr.ws.narrow_overlay_pane, Some(FocusPane::Left));
    hr.resize(120, 36);
    assert_eq!(hr.ws.narrow_overlay_pane, None);
    assert_eq!(hr.ws.focus, FocusPane::Center);

    // 5. Ultra-narrow < 34 cols F6 and switch_tab clear narrow_overlay_pane.
    hr.resize(30, 24);
    hr.ws.select_right_tab(RightTab::Outline, 30);
    assert_eq!(hr.ws.narrow_overlay_pane, Some(FocusPane::Right));
    hr.frame();
    hr.press(KeyCode::F(6), KeyModifiers::NONE);
    assert_eq!(hr.ws.focus, FocusPane::Center);
    assert_eq!(hr.ws.narrow_overlay_pane, None);
    hr.ws.open_note_tab("b.md", None).unwrap();
    hr.ws.select_right_tab(RightTab::Outline, 30);
    hr.ws.switch_tab(0);
    assert_eq!(hr.ws.focus, FocusPane::Center);
    assert_eq!(hr.ws.narrow_overlay_pane, None);

    // 6. Pending `g` cleared by Ctrl+S and pending `Ctrl+W` cleared by shrink.
    let mut hg = WorkspaceHarness::new(
        open_ws(
            &vault,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        120,
        36,
    );
    hg.ws.select_left_tab(LeftTab::Files, 120);
    hg.ws.left_selected = 1;
    hg.frame();
    type_str(&mut hg, "g");
    assert!(hg.ws.pending_rail_g);
    hg.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(!hg.ws.pending_rail_g);
    type_str(&mut hg, "g");
    assert_eq!(hg.ws.left_selected, 1);

    hg.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(hg.ws.pending_ctrl_w);
    hg.resize(80, 24);
    assert!(!hg.ws.pending_ctrl_w);
}

#[test]
fn vim_drawer_delete_guards_single_line_math_landing_fence_change_and_eol_clamp() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. Collapsed frontmatter ignores diw/daw/df:/dt:/dF:/dT:/dG/dgg.
    let fm = tmp.path().join("fm.md");
    let orig_fm = "---\ntitle: hello\nauthor: world\n---\n\nbody\n";
    fs::write(&fm, orig_fm).unwrap();
    let mut hfm = WorkspaceHarness::new(
        open_ws(
            &fm,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hfm.frame();
    for seq in ["diw", "daw", "df:", "dt:", "dF:", "dT:", "dG", "dgg"] {
        type_str(&mut hfm, seq);
        assert_eq!(
            hfm.ws.active_session().text().as_ref(),
            orig_fm,
            "collapsed delete {seq} mutated frontmatter"
        );
    }

    // 2. SingleLineMath collapsed yy/o/O and expanded full editing.
    let math_p = tmp.path().join("math.md");
    fs::write(&math_p, "$$x^2$$\n\npara\n").unwrap();
    let mut hm = WorkspaceHarness::new(
        open_ws(
            &math_p,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hm.frame();
    type_str(&mut hm, "yy");
    assert_eq!(
        hm.ws.vim.register.as_ref().map(|r| r.text.as_str()),
        Some("$$x^2$$\n")
    );
    type_str(&mut hm, "o");
    assert_eq!(hm.ws.vim.mode, VimMode::Insert);
    hm.press(KeyCode::Esc, KeyModifiers::NONE);
    type_str(&mut hm, "u");
    hm.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 0,
    };
    type_str(&mut hm, "O");
    assert_eq!(hm.ws.vim.mode, VimMode::Insert);
    hm.press(KeyCode::Esc, KeyModifiers::NONE);
    type_str(&mut hm, "u");
    hm.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 0,
    };
    hm.frame();
    hm.press(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(
        hm.ws.active_session().expanded_drawer,
        Some(DrawerId::Math(0))
    );
    type_str(&mut hm, "l");
    assert!(hm.ws.active_session().cursor.byte_col > 2);
    type_str(&mut hm, "$");
    assert_eq!(hm.ws.active_session().cursor.byte_col, 6);
    type_str(&mut hm, "x");
    assert_eq!(
        hm.ws.active_session().text().lines().next().unwrap(),
        "$$x^2$"
    );
    type_str(&mut hm, "u");
    hm.frame();
    hm.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 0,
    };
    hm.press(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(
        hm.ws.active_session().expanded_drawer,
        Some(DrawerId::Math(0))
    );
    type_str(&mut hm, "dd");
    assert!(!hm.ws.active_session().text().contains("$$x^2$$"));

    // 3. Adjacent code fences and apply_default_mode sanitize cursor off hidden fences.
    let adj = tmp.path().join("adj.md");
    fs::write(&adj, "```rust\na\n```\n```rust\nb\n```\n").unwrap();
    let mut ha = WorkspaceHarness::new(
        open_ws(
            &adj,
            &tmp,
            Some(Mode::Source),
            Some(Keymap::Default),
            Some(Lang::En),
        ),
        100,
        30,
    );
    ha.ws.active_session_mut().cursor = SourcePos {
        line: 2,
        byte_col: 0,
    };
    ha.frame();
    ha.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    let cur_l = ha.ws.active_session().cursor.line;
    assert!(
        !matches!(
            ha.ws.active_session().parsed().line_role(cur_l),
            LineRole::HiddenCodeFence { .. }
        ),
        "cursor landed on hidden fence line {cur_l}"
    );
    ha.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    ha.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 0,
    };
    ha.ws.apply_default_mode(Mode::Edit);
    let cur_l2 = ha.ws.active_session().cursor.line;
    assert!(
        !matches!(
            ha.ws.active_session().parsed().line_role(cur_l2),
            LineRole::HiddenCodeFence { .. }
        ),
        "apply_default_mode left cursor on hidden fence line {cur_l2}"
    );

    // 4. Expanded empty frontmatter `cc` inserts body line and enters Insert.
    let efm = tmp.path().join("efm.md");
    fs::write(&efm, "---\n---\n\nbody\n").unwrap();
    let mut he = WorkspaceHarness::new(
        open_ws(
            &efm,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    he.frame();
    he.press(KeyCode::Enter, KeyModifiers::NONE);
    type_str(&mut he, "cc");
    assert_eq!(he.ws.vim.mode, VimMode::Insert);
    assert_eq!(
        he.ws.active_session().text().as_ref(),
        "---\n\n---\n\nbody\n"
    );

    // 5. Vim Normal `$x` clamps EOL so repeated `x` deletes previous char.
    let abc = tmp.path().join("abc.md");
    fs::write(&abc, "abc\n").unwrap();
    let mut hx = WorkspaceHarness::new(
        open_ws(
            &abc,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hx.frame();
    type_str(&mut hx, "$xx");
    assert_eq!(hx.ws.active_session().text().as_ref(), "a\n");
}

#[test]
fn quoted_fence_depth_nested_list_table_soft_wrap_br_nav_and_inline_edges() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. Mismatched closing fence depth does not merge unquoted fence into quoted code block.
    let qf = tmp.path().join("qf.md");
    fs::write(&qf, "> ```rust\n> let x = 1;\n```\n\nAfter\n").unwrap();
    let mut hq = WorkspaceHarness::new(
        open_ws(
            &qf,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Default),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hq.frame();
    hq.ws.active_session_mut().cursor = SourcePos {
        line: 1,
        byte_col: 2,
    };
    type_str(&mut hq, "Z");
    assert_eq!(
        hq.ws.active_session().text().as_ref(),
        "> ```rust\n> Zlet x = 1;\n```\n\nAfter\n"
    );

    // 2. Quoted indented/tab list, links with brackets in code/math, combining mark after marker.
    let ql = tmp.path().join("ql.md");
    fs::write(
        &ql,
        concat!(
            ">     - **bold**\n",
            ">\t- **tabbold**\n",
            "[`a]`](https://example.com) [$[0,1)$](https://example.com)\n",
            "**a**\u{0301}Z `a`\u{0301}Z\n",
        ),
    )
    .unwrap();
    let mut hl = WorkspaceHarness::new(
        open_ws(
            &ql,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Default),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hl.ws.active_session_mut().cursor = SourcePos {
        line: 3,
        byte_col: 0,
    };
    hl.frame();
    let r0_text: String = hl.layout().rows[0]
        .spans
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert!(
        r0_text.contains("bold") && !r0_text.contains("**"),
        "{r0_text}"
    );
    let r1_text: String = hl.layout().rows[1]
        .spans
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert!(
        r1_text.contains("tabbold") && !r1_text.contains("**"),
        "{r1_text}"
    );
    let r2_text: String = hl.layout().rows[2]
        .spans
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert!(!r2_text.contains("https://example.com"), "{r2_text}");
    hl.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 0,
    };
    hl.frame();
    let r3_text: String = hl.layout().rows[3]
        .spans
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert!(
        r3_text.contains("a\u{0301}Z"),
        "combining mark dropped: {r3_text:?}"
    );

    // 3. CJK soft-wrapped table cell `Up` never loops.
    let cjk_t = tmp.path().join("cjk_t.md");
    fs::write(
        &cjk_t,
        "| abcdefghijklmn界xy | x |\n| --- | --- |\n| 1 | 2 |\n",
    )
    .unwrap();
    let mut ht = WorkspaceHarness::new(
        open_ws(
            &cjk_t,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Default),
            Some(Lang::En),
        ),
        20,
        24,
    );
    ht.ws.active_session_mut().active_table_cell = Some((0, 0, 0));
    ht.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 19,
    };
    ht.frame();
    let v_before = ht.layout().cursor_visual_pos(
        ht.ws.active_session().cursor,
        ht.ws.active_session().cursor_affinity,
        ht.ws.active_session().active_table_cell,
        ht.ws.active_session().pending_table_space,
    );
    assert_eq!(v_before.vrow, 1, "expected wrapped second sub-row");
    ht.press(KeyCode::Up, KeyModifiers::NONE);
    let v_after = ht.layout().cursor_visual_pos(
        ht.ws.active_session().cursor,
        ht.ws.active_session().cursor_affinity,
        ht.ws.active_session().active_table_cell,
        ht.ws.active_session().pending_table_space,
    );
    assert!(
        v_after.vrow < v_before.vrow
            || !matches!(
                ht.layout().rows[v_after.vrow].kind,
                RowKind::TableRow { .. }
            ),
        "Up stuck on CJK soft-wrap row: before={v_before:?} after={v_after:?}"
    );

    // 4. `<br>` long->short in Vim Normal clamps off `<br>`, `2j` advances past shorter col,
    // and `Up` from row below enters bottom sub-line.
    let br_t = tmp.path().join("br_t.md");
    fs::write(
        &br_t,
        "| abcdef<br>xy<br>123456 | z |\n| --- | --- |\n| r1 | r2 |\n",
    )
    .unwrap();
    let mut hb = WorkspaceHarness::new(
        open_ws(
            &br_t,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hb.ws.active_session_mut().active_table_cell = Some((0, 0, 0));
    hb.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 7,
    };
    hb.frame();
    type_str(&mut hb, "jx");
    let after_jx = hb.ws.active_session().text();
    assert!(
        after_jx.contains("abcdef<br>x<br>123456"),
        "expected 'y' deleted without eating <br>: {after_jx}"
    );

    hb.ws.active_session_mut().active_table_cell = Some((0, 1, 0));
    hb.ws.active_session_mut().cursor = SourcePos {
        line: 2,
        byte_col: 2,
    };
    hb.frame();
    type_str(&mut hb, "k");
    assert_eq!(hb.ws.active_session().active_table_cell, Some((0, 0, 0)));
    let line0 = hb
        .ws
        .active_session()
        .text()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    let cur_b = hb.ws.active_session().cursor.byte_col;
    assert!(
        line0[cur_b..].starts_with("123456"),
        "Up from below should land on bottom sub-line, got line0={line0:?} cur_b={cur_b}"
    );

    let short_t = tmp.path().join("short_t.md");
    fs::write(
        &short_t,
        "| a<br>b<br>c | hello |\n| --- | --- |\n| d | world |\n",
    )
    .unwrap();
    let mut hs = WorkspaceHarness::new(
        open_ws(
            &short_t,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hs.ws.active_session_mut().active_table_cell = Some((0, 0, 1));
    hs.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 16,
    };
    hs.frame();
    type_str(&mut hs, "2j");
    assert_ne!(
        hs.ws.active_session().active_table_cell,
        Some((0, 0, 1)),
        "2j remained stuck on shorter cell"
    );
}
