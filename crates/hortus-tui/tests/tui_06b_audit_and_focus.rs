mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_agent::{ApprovalId, TurnId};
use hortus_config::InMemoryApiSecretStore;
use hortus_document::code_syntax::FencedCodeModel;
use hortus_document::table_model::{
    TableEditorModel, display_byte_to_source_byte, escape_display_cell_for_gfm,
    source_byte_to_display_byte, unescape_cell_for_display,
};
use hortus_tui::app::vim::VimMode;
use hortus_tui::doc::{DrawerId, LineRole, Mode, SourcePos};
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::theme::CATPPUCCIN_MOCHA;
use hortus_tui::tty::ProtoArg;
use hortus_tui::tty::kitty::encode_osc66_heading;
use hortus_tui::ui::grapheme_width;
use hortus_tui::workspace::agent::AgentApprovalState;
use hortus_tui::workspace::{
    CliOpenOptions, FocusPane, Keymap, LeftTab, LiveApiConnectionTester, RightTab, SettingsTab,
    Workspace, WorkspaceEnv,
};
use ratatui_core::layout::Rect;
use std::fs;
use std::path::Path;
use std::sync::Arc;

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

#[test]
fn english_right_tabs_fit_without_clipping_and_focus_indicators_are_symmetric() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Alpha\n\nBody text.\n").unwrap();
    fs::write(vault.join("b.md"), "# Beta\n\nSecond note.\n").unwrap();

    for (cols, rows) in [(140u16, 40u16), (120, 36), (110, 30)] {
        let ws = open_ws(
            &vault,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        );
        let mut h = WorkspaceHarness::new(ws, cols, rows);
        h.frame();
        assert_eq!(
            h.last_overlay.right_tabs.len(),
            4,
            "expected 4 right tabs at {cols}x{rows}"
        );
        let expected_widths = [
            (RightTab::Outline, 7u16),
            (RightTab::Backlinks, 9),
            (RightTab::Changes, 7),
            (RightTab::Agent, 5),
        ];
        for (idx, (tab, exp_w)) in expected_widths.into_iter().enumerate() {
            let (rect, got_tab) = h.last_overlay.right_tabs[idx];
            assert_eq!(got_tab, tab);
            assert!(rect.width > 0, "{tab:?} clipped to 0 at {cols}x{rows}");
            assert_eq!(
                rect.width, exp_w,
                "{tab:?} truncated at {cols}x{rows}: got {rect:?}"
            );
        }

        // Check focus bar `▍` strictly on the active pane header.
        let left_r = h.last_overlay.left_rail_rect.unwrap();
        let center_r = h.last_overlay.center_rect;
        let right_r = h.last_overlay.right_rail_rect.unwrap();
        let bar_at =
            |h: &WorkspaceHarness, x: u16, y: u16| h.buffer().cell((x, y)).unwrap().symbol() == "▍";

        assert!(bar_at(&h, center_r.x, center_r.y));
        assert!(!bar_at(&h, left_r.x, left_r.y));
        assert!(!bar_at(&h, right_r.x, right_r.y));

        // Open Agent tab while unfocused? First switch to Agent, check `❯ ` accent, then blur.
        h.ws.select_right_tab(RightTab::Agent, cols);
        h.frame();
        assert!(bar_at(&h, right_r.x, right_r.y));
        assert!(!bar_at(&h, center_r.x, center_r.y));
        let find_prompt_fg = |h: &WorkspaceHarness| {
            let r = h.last_overlay.agent_input_rect.unwrap();
            h.buffer().cell((r.x, r.y)).unwrap().fg
        };
        assert_eq!(find_prompt_fg(&h), h.ws.palette.accent_color());

        // Click left rail blank area below lists -> focuses left rail and dims Agent `❯ `.
        h.click(left_r.x + 1, left_r.bottom() - 2);
        h.frame();
        assert_eq!(h.ws.focus, FocusPane::Left);
        assert!(bar_at(&h, left_r.x, left_r.y));
        assert!(!bar_at(&h, right_r.x, right_r.y));
        assert_eq!(find_prompt_fg(&h), h.ws.palette.ink_muted_color());
    }
}

#[test]
fn keyboard_pane_cycling_tab_switching_rail_nav_approvals_clicks_and_ctrl_c_esc_safety() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# A1\n\n## A2\n\nbody\n").unwrap();
    fs::write(vault.join("b.md"), "# B1\n\nbody\n").unwrap();
    fs::write(vault.join("c.md"), "# C1\n\nbody\n").unwrap();

    let mut ws = open_ws(
        &vault,
        &tmp,
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    ws.open_note_tab("b.md", None).unwrap();
    ws.open_note_tab("c.md", None).unwrap();
    ws.switch_tab(0);
    let mut h = WorkspaceHarness::new(ws, 140, 40);
    h.frame();

    // Multi-tab navigation: `gt`, `gT`, `[N]gt`, `Ctrl+PageDown`, `Ctrl+PageUp`.
    assert_eq!(h.ws.active_tab, 0);
    type_str(&mut h, "gt");
    assert_eq!(h.ws.active_tab, 1);
    type_str(&mut h, "gT");
    assert_eq!(h.ws.active_tab, 0);
    type_str(&mut h, "3gt");
    assert_eq!(h.ws.active_tab, 2);
    h.press(KeyCode::PageDown, KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_tab, 0);
    h.press(KeyCode::PageUp, KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_tab, 2);
    h.ws.switch_tab(0);
    h.frame();

    // F6 / Shift+F6 cycle visible panes keeping drafts.
    h.ws.search_query.set("draft_s");
    h.ws.agent.draft.set("draft_a");
    h.press(KeyCode::F(6), KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Right);
    h.press(KeyCode::F(6), KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Left);
    h.press(KeyCode::F(6), KeyModifiers::SHIFT);
    assert_eq!(h.ws.focus, FocusPane::Right);
    h.press(KeyCode::F(6), KeyModifiers::SHIFT);
    assert_eq!(h.ws.focus, FocusPane::Center);
    assert_eq!(h.ws.search_query.as_str(), "draft_s");
    assert_eq!(h.ws.agent.draft.as_str(), "draft_a");

    // Ctrl+W h / l / w auto-expand hidden rails.
    h.ws.left_rail_manual = Some(false);
    h.ws.right_rail_manual = Some(false);
    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(KeyCode::Char('h'), KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Left);
    assert_eq!(h.ws.left_rail_manual, Some(true));
    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(KeyCode::Char('w'), KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Center);
    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    h.press(KeyCode::Char('l'), KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Right);
    assert_eq!(h.ws.right_rail_manual, Some(true));

    // Right rail non-input navigation: `[` / `]` / `Tab` / `j` / `k` / `G` / `gg` / `i`.
    h.ws.select_right_tab(RightTab::Outline, 140);
    h.press(KeyCode::Char('j'), KeyModifiers::NONE);
    assert_eq!(h.ws.right_selected, 1);
    h.press(KeyCode::Char('k'), KeyModifiers::NONE);
    assert_eq!(h.ws.right_selected, 0);
    h.press(KeyCode::Char('G'), KeyModifiers::SHIFT);
    assert_eq!(h.ws.right_selected, 1);
    type_str(&mut h, "gg");
    assert_eq!(h.ws.right_selected, 0);
    h.press(KeyCode::Char(']'), KeyModifiers::NONE);
    assert_eq!(h.ws.right_tab, RightTab::Backlinks);
    h.press(KeyCode::Char('['), KeyModifiers::NONE);
    assert_eq!(h.ws.right_tab, RightTab::Outline);
    h.press(KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(h.ws.right_tab, RightTab::Backlinks);
    h.press(KeyCode::Char('i'), KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Center);

    // Left rail Tab / Shift+Tab / `j` / `k` / `G` / `gg` / `i`.
    h.ws.select_left_tab(LeftTab::Files, 140);
    h.press(KeyCode::Char('G'), KeyModifiers::SHIFT);
    assert_eq!(h.ws.left_selected, 2);
    type_str(&mut h, "gg");
    assert_eq!(h.ws.left_selected, 0);
    h.press(KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(h.ws.left_tab, LeftTab::Search);
    h.press(KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(h.ws.left_tab, LeftTab::Tags);
    h.press(KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(h.ws.left_tab, LeftTab::Search);

    // Agent rail: Tab -> Outline, Shift+Tab -> Changes (no trap), Alt+E cycles effort,
    // approval `←`/`→` even with non-empty draft, empty draft `y`/`a`/`n`,
    // Esc never cancels turn, Ctrl+C clears draft then cancels then never quits.
    h.ws.select_right_tab(RightTab::Agent, 140);
    h.frame();
    let effort_before = h.ws.agent.effort;
    h.press(KeyCode::Char('e'), KeyModifiers::ALT);
    assert_ne!(h.ws.agent.effort, effort_before);
    h.press(KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(h.ws.right_tab, RightTab::Changes);
    h.ws.select_right_tab(RightTab::Agent, 140);
    h.press(KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(h.ws.right_tab, RightTab::Outline);

    h.ws.select_right_tab(RightTab::Agent, 140);
    h.ws.agent.pending_approval = Some(AgentApprovalState {
        id: ApprovalId(1),
        title: "Write file".into(),
        selected: 0,
    });
    h.ws.agent.draft.set("keep");
    h.press(KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(h.ws.agent.pending_approval.as_ref().unwrap().selected, 1);
    h.press(KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(h.ws.agent.pending_approval.as_ref().unwrap().selected, 0);
    // Clear draft via Ctrl+C first.
    assert!(!h.press_quit(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(h.ws.agent.draft.is_empty());
    // Without a live backend, empty-draft `a`, `y`, `n`, and `Enter` must keep the card and toast.
    for key in [
        KeyCode::Char('a'),
        KeyCode::Char('y'),
        KeyCode::Char('n'),
        KeyCode::Enter,
    ] {
        h.ws.toast = None;
        h.ws.agent.pending_approval = Some(AgentApprovalState {
            id: ApprovalId(2),
            title: "Write file".into(),
            selected: 2,
        });
        h.press(key, KeyModifiers::NONE);
        assert!(
            h.ws.agent.pending_approval.is_some(),
            "key {key:?} must not silently clear approval when backend is missing"
        );
        assert!(
            h.ws.toast.is_some(),
            "key {key:?} must toast when approval backend fails"
        );
    }
    h.ws.agent.pending_approval = None;
    h.ws.toast = None;

    // Esc returns focus to Center without killing active turn.
    h.ws.agent.active_turn = Some(TurnId(7));
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h.ws.focus, FocusPane::Center);
    assert_eq!(h.ws.agent.active_turn, Some(TurnId(7)));

    // Click right rail blank Agent message stream -> focuses Right; click center margin -> focuses Center.
    h.frame();
    let right_r = h.last_overlay.right_rail_rect.unwrap();
    h.click(right_r.x + 2, right_r.y + 8);
    assert_eq!(h.ws.focus, FocusPane::Right);
    let center_r = h.last_overlay.center_rect;
    h.click(center_r.x + 1, center_r.y);
    assert_eq!(h.ws.focus, FocusPane::Center);

    // Ctrl+C cancels active turn, and when idle never exits and shows StatusPressCtrlQToQuit.
    assert!(!h.press_quit(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(h.ws.agent.active_turn.is_none());
    assert!(!h.press_quit(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusPressCtrlQToQuit))
    );
}

#[test]
fn undo_sealing_on_all_exits_and_empty_change_never_merges_prior_undo() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    let note = vault.join("a.md");
    fs::write(&note, "alpha beta\nsecond line\n").unwrap();
    fs::write(vault.join("b.md"), "other\n").unwrap();

    // 1. cwFOO -> Ctrl+P -> Esc -> x -> u must only undo `x`.
    let ws = open_ws(
        &vault,
        &tmp,
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();
    type_str(&mut h, "cwFOO");
    h.press(KeyCode::Char('p'), KeyModifiers::CONTROL);
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    let after_cw = h.ws.active_session().text().to_string();
    h.press(KeyCode::Char('x'), KeyModifiers::NONE);
    h.press(KeyCode::Char('u'), KeyModifiers::NONE);
    assert_eq!(h.ws.active_session().text().as_ref(), after_cw);

    // 2. cwBAR -> Ctrl+/ -> Ctrl+/ -> dd -> u must only undo `dd`.
    type_str(&mut h, "cwBAR");
    h.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    h.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    let after_bar = h.ws.active_session().text().to_string();
    type_str(&mut h, "dd");
    h.press(KeyCode::Char('u'), KeyModifiers::NONE);
    assert_eq!(h.ws.active_session().text().as_ref(), after_bar);

    // 3. cwZAP -> switch tab -> back -> dd -> u must only undo `dd`.
    h.ws.open_note_tab("b.md", None).unwrap();
    h.ws.switch_tab(0);
    h.frame();
    type_str(&mut h, "cwZAP");
    h.press(KeyCode::Char('2'), KeyModifiers::ALT);
    h.press(KeyCode::Char('1'), KeyModifiers::ALT);
    let after_zap = h.ws.active_session().text().to_string();
    type_str(&mut h, "dd");
    h.press(KeyCode::Char('u'), KeyModifiers::NONE);
    assert_eq!(h.ws.active_session().text().as_ref(), after_zap);

    // 4. cwDEF -> switch to Keymap::Default -> Enter + "new" -> Ctrl+Z must keep cwDEF.
    type_str(&mut h, "cwDEF");
    let after_def = h.ws.active_session().text().to_string();
    h.ws.apply_keymap(Keymap::Default);
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    type_str(&mut h, "new");
    h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert!(
        h.ws.active_session()
            .text()
            .as_ref()
            .starts_with(&after_def[..5])
    );

    // 5. Empty line CNEW<Esc> / ccNEW<Esc> must not glue onto prior unrelated `x`.
    let blank_note = vault.join("blank.md");
    fs::write(&blank_note, "first\n\nthird\n").unwrap();
    let ws2 = open_ws(
        &blank_note,
        &tmp,
        Some(Mode::Edit),
        Some(Keymap::Vim),
        Some(Lang::En),
    );
    let mut h2 = WorkspaceHarness::new(ws2, 100, 30);
    h2.frame();
    type_str(&mut h2, "xjCNEW");
    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    type_str(&mut h2, "u");
    assert_eq!(h2.ws.active_session().text().as_ref(), "irst\n\nthird\n");
}

#[test]
fn vim_drawers_single_line_math_2cc_outside_paste_eol_landing_and_reverse_find() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. Empty frontmatter `---\n---`: c<Esc> keeps clean, cc/cw/ciw don't write dirty letters, Enter->i works.
    let fm = tmp.path().join("fm.md");
    fs::write(&fm, "---\n---\n\nbody\n").unwrap();
    let mut h = WorkspaceHarness::new(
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
    h.frame();
    h.press(KeyCode::Char('c'), KeyModifiers::NONE);
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert!(!h.ws.active_session().dirty);
    assert_eq!(h.ws.active_session().text().as_ref(), "---\n---\n\nbody\n");

    type_str(&mut h, "ci\"");
    assert!(!h.ws.active_session().dirty);
    assert_eq!(h.ws.active_session().text().as_ref(), "---\n---\n\nbody\n");

    h.press(KeyCode::Enter, KeyModifiers::NONE);
    h.frame();
    type_str(&mut h, "ititle: hi");
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(
        h.ws.active_session().text().as_ref(),
        "---\ntitle: hi\n---\n\nbody\n"
    );

    // 2. Non-empty collapsed frontmatter `2ccX<Esc>` preserves count 2, and `p`/`P` paste outside.
    let fm2 = tmp.path().join("fm2.md");
    fs::write(&fm2, "---\na: 1\nb: 2\n---\n\nbody\n").unwrap();
    let mut h2 = WorkspaceHarness::new(
        open_ws(
            &fm2,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    h2.frame();
    type_str(&mut h2, "2ccX");
    h2.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(
        h2.ws.active_session().text().as_ref(),
        "---\nX\n---\n\nbody\n"
    );

    let mer = tmp.path().join("mer.md");
    fs::write(&mer, "hello\n\n```mermaid\nflowchart LR\n  A --> B\n```\n").unwrap();
    let mut hm = WorkspaceHarness::new(
        open_ws(
            &mer,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hm.frame();
    type_str(&mut hm, "yyjjp");
    assert_eq!(
        hm.ws.active_session().text().as_ref(),
        "hello\n\n```mermaid\nflowchart LR\n  A --> B\n```\nhello\n"
    );

    // 3. Single-line display math `$$x^2$$`: collapsed resists `x`, Enter/i edit in place without external `\n`.
    let sm = tmp.path().join("sm.md");
    fs::write(&sm, "$$x^2$$\n\npara\n").unwrap();
    let mut hs = WorkspaceHarness::new(
        open_ws(
            &sm,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hs.frame();
    assert!(matches!(
        hs.ws.active_session().parsed().line_role(0),
        LineRole::SingleLineMath { math_idx: 0 }
    ));
    type_str(&mut hs, "x");
    assert_eq!(hs.ws.active_session().text().as_ref(), "$$x^2$$\n\npara\n");
    type_str(&mut hs, "iZ");
    hs.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(hs.ws.active_session().text().as_ref(), "$$Zx^2$$\n\npara\n");
    assert_eq!(
        hs.ws.active_session().expanded_drawer,
        Some(DrawerId::Math(0))
    );

    // 4. Expanded drawer fence `i` escapes to body line; `vc` on collapsed drawer stays Normal.
    let ex = tmp.path().join("ex.md");
    fs::write(&ex, "---\nk: v\n---\n\nbody\n").unwrap();
    let mut he = WorkspaceHarness::new(
        open_ws(
            &ex,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    he.frame();
    type_str(&mut he, "vc");
    assert_eq!(he.ws.vim.mode, VimMode::Normal);
    he.press(KeyCode::Enter, KeyModifiers::NONE);
    he.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 0,
    };
    he.frame();
    type_str(&mut he, "iQ");
    he.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(
        he.ws.active_session().text().as_ref(),
        "---\nQk: v\n---\n\nbody\n"
    );

    // 5. Normal `$j x` and `jh x` delete last char; `h` stops at col 0.
    let eol = tmp.path().join("eol.md");
    fs::write(&eol, "abcdef\nab\n").unwrap();
    let mut hl = WorkspaceHarness::new(
        open_ws(
            &eol,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hl.frame();
    type_str(&mut hl, "$jx");
    assert_eq!(hl.ws.active_session().text().as_ref(), "abcdef\na\n");
    hl.ws.active_session_mut().cursor = SourcePos {
        line: 1,
        byte_col: 0,
    };
    type_str(&mut hl, "hx");
    assert_eq!(hl.ws.active_session().text().as_ref(), "abcdef\n\n");

    // 6. Reverse `dTa` / `dFa` are exclusive of cursor char.
    let ft = tmp.path().join("ft.md");
    fs::write(&ft, "a123b\n").unwrap();
    let mut hf = WorkspaceHarness::new(
        open_ws(
            &ft,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hf.frame();
    type_str(&mut hf, "$dTa");
    assert_eq!(hf.ws.active_session().text().as_ref(), "ab\n");
    type_str(&mut hf, "u$dFa");
    assert_eq!(hf.ws.active_session().text().as_ref(), "b\n");

    // 7. Landing sanitizer avoids HiddenCodeFence & TableRule across open, Source->Edit, jump_to_pos, `/`.
    let land = tmp.path().join("land.md");
    fs::write(
        &land,
        "```rust\nlet x = 1;\n```\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n",
    )
    .unwrap();
    let mut hld = WorkspaceHarness::new(
        open_ws(
            &land,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hld.frame();
    assert!(
        !hld.ws
            .active_session()
            .parsed()
            .line_role(hld.ws.active_session().cursor.line)
            .is_hidden_code_fence()
    );
    hld.ws.active_session_mut().jump_to_pos(
        SourcePos {
            line: 5,
            byte_col: 3,
        },
        false,
    );
    assert_eq!(hld.ws.active_session().cursor.line, 4);
    assert_eq!(hld.ws.active_session().active_table_cell, Some((4, 0, 0)));

    // Source -> Edit from rule row (5) lands on header row (4).
    hld.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    hld.ws.active_session_mut().cursor = SourcePos {
        line: 5,
        byte_col: 3,
    };
    hld.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    assert_eq!(hld.ws.active_session().cursor.line, 4);

    // 8. Indented code block linewise `p` inherits `body_indent` and expands conflicting fence.
    let ic = tmp.path().join("ic.md");
    fs::write(&ic, "  ```md\n  x\n  ```\n").unwrap();
    let mut hi = WorkspaceHarness::new(
        open_ws(
            &ic,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Vim),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hi.frame();
    hi.ws.vim.register = Some(hortus_tui::app::vim::VimRegister {
        text: "```\n".into(),
        linewise: true,
    });
    type_str(&mut hi, "p");
    let ic_text = hi.ws.active_session().text();
    assert!(
        ic_text.contains("  ````md"),
        "fence should expand: {ic_text}"
    );
    assert!(
        ic_text.contains("\n  ```\n"),
        "pasted line should inherit indent: {ic_text}"
    );
}

#[test]
fn quoted_fences_nested_commonmark_combining_math_tables_br_nav_osc66_tiny_settings_and_zwj() {
    // 1. Quoted fenced code block (`> ```rust`) keeps quote prefix and closing fence intact.
    let quoted = "> ```rust\n> let x = 1;\n> ```\n";
    let mut model = FencedCodeModel::parse(quoted).expect("quoted fence must parse");
    assert_eq!(model.quote_prefix(), "> ");
    assert_eq!(model.body(), "let x = 1;");
    model.set_body("let x = 2;\nlet y = 3;");
    assert_eq!(
        model.serialize(),
        "> ```rust\n> let x = 2;\n> let y = 3;\n> ```\n"
    );

    let tmp = tempfile::tempdir().unwrap();
    let qf = tmp.path().join("q.md");
    fs::write(&qf, "> ```rust\n> ```\n\nAfter paragraph\n").unwrap();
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
        byte_col: 0,
    };
    type_str(&mut hq, "a");
    assert_eq!(
        hq.ws.active_session().text().as_ref(),
        "> ```rust\n> a\n> ```\n\nAfter paragraph\n"
    );

    // 2. Indented lists, multi-space ATX heading, links wrapping code/math, bold wikilink/code, combining mark after `$`.
    let cm = tmp.path().join("cm.md");
    fs::write(
        &cm,
        concat!(
            "    - **bold** *italic* `code` [link](https://example.com)\n",
            "\t- **tabbold**\n",
            "#     **HeadingBold**\n",
            "[`code`](https://example.com) and [$x$](https://example.com)\n",
            "**[[Note]]** and **`bcode`**\n",
            "$x$\u{0301}Z\n",
            "\n",
        ),
    )
    .unwrap();
    let mut hc = WorkspaceHarness::new(
        open_ws(
            &cm,
            &tmp,
            Some(Mode::Read),
            Some(Keymap::Default),
            Some(Lang::En),
        ),
        120,
        30,
    );
    hc.frame();
    let layout = hc.layout();
    let row_text = |line: usize| {
        layout
            .rows
            .iter()
            .filter(|r| r.source_line == Some(line))
            .flat_map(|r| r.spans.iter().map(|s| s.text.as_str()))
            .collect::<String>()
    };
    assert!(!row_text(0).contains("**bold**"), "row0={}", row_text(0));
    assert!(!row_text(0).contains("https://"), "row0={}", row_text(0));
    assert!(!row_text(1).contains("**tabbold**"), "row1={}", row_text(1));
    assert!(!row_text(2).contains("**"), "row2={}", row_text(2));
    assert!(!row_text(3).contains("https://"), "row3={}", row_text(3));
    assert!(
        layout
            .rows
            .iter()
            .filter(|r| r.source_line == Some(4))
            .flat_map(|r| r.spans.iter())
            .any(|s| s.text.contains("Note") && s.style.bold && s.style.wiki_link),
        "**[[Note]]** should be bold wikilink"
    );
    assert!(
        layout
            .rows
            .iter()
            .filter(|r| r.source_line == Some(4))
            .flat_map(|r| r.spans.iter())
            .any(|s| s.text.contains("bcode") && s.style.bold && s.style.inline_code),
        "**`bcode`** should be bold inline code"
    );
    let math_comb = row_text(5);
    assert!(
        math_comb.contains('\u{0301}'),
        "lost combining mark: {math_comb:?}"
    );
    let mut prev_end = 0usize;
    for slot in layout
        .rows
        .iter()
        .filter(|r| r.source_line == Some(5))
        .flat_map(|r| r.slots.iter())
    {
        assert_eq!(slot.byte_start, prev_end, "slot hole on combining math row");
        prev_end = slot.byte_end;
    }

    // 3. Bijective display table escaping & `<br>` cell vertical navigation.
    for sample in [r"$\|x\|$", r"a | b", r"a \| b", r"a \\", r"path\"] {
        let enc = escape_display_cell_for_gfm(sample);
        assert_eq!(unescape_cell_for_display(&enc), sample);
    }
    let mut tbl = TableEditorModel::parse("| H |\n| --- |\n| v |\n").unwrap();
    assert!(tbl.set_display_cell(1, 0, r"$\|x\|$"));
    assert!(tbl.serialize().contains(r"$\\\|x\\\|$"));
    assert_eq!(tbl.display_cell(1, 0), r"$\|x\|$");
    let raw_norm = r"$\\\|x\\\|$";
    assert_eq!(
        source_byte_to_display_byte(raw_norm, display_byte_to_source_byte(raw_norm, 3)),
        3
    );

    let br_note = tmp.path().join("br.md");
    fs::write(
        &br_note,
        "| col1 | col2 |\n| --- | --- |\n| line1<br>line2<br>line3 | x |\n| next | y |\n",
    )
    .unwrap();
    let mut hb = WorkspaceHarness::new(
        open_ws(
            &br_note,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Default),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hb.frame();
    hb.ws.active_session_mut().jump_to_pos(
        SourcePos {
            line: 2,
            byte_col: 2,
        },
        false,
    );
    hb.frame();
    let vr0 = hb
        .layout()
        .cursor_visual_pos(
            hb.ws.active_session().cursor,
            hb.ws.active_session().cursor_affinity,
            hb.ws.active_session().active_table_cell,
            None,
        )
        .vrow;
    hb.press(KeyCode::Down, KeyModifiers::NONE);
    let vr1 = hb
        .layout()
        .cursor_visual_pos(
            hb.ws.active_session().cursor,
            hb.ws.active_session().cursor_affinity,
            hb.ws.active_session().active_table_cell,
            None,
        )
        .vrow;
    assert_eq!(vr1, vr0 + 1, "Down should step to line2 inside <br> cell");
    assert_eq!(hb.ws.active_session().active_table_cell, Some((0, 1, 0)));
    hb.press(KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(hb.ws.active_session().active_table_cell, Some((0, 1, 0)));
    hb.press(KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(hb.ws.active_session().active_table_cell, Some((0, 2, 0)));
    hb.press(KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(hb.ws.active_session().active_table_cell, Some((0, 1, 0)));

    // 4. OSC 66 preserves `;`.
    let seq = encode_osc66_heading(
        2,
        "C++; Rust",
        0,
        0,
        CATPPUCCIN_MOCHA.heading_fg,
        CATPPUCCIN_MOCHA.doc_bg,
        false,
    );
    assert!(seq.contains("s=2;C++; Rust\x1b\\"), "{seq:?}");

    // 5. Tiny Settings modal (20x4, 20x5) never inverts footer or bleeds into statusline.
    for (cols, rows) in [(20u16, 4u16), (20, 5)] {
        let mut htiny = WorkspaceHarness::new(
            open_ws(
                &br_note,
                &tmp,
                Some(Mode::Read),
                Some(Keymap::Default),
                Some(Lang::En),
            ),
            cols,
            rows,
        );
        htiny.ws.open_settings(SettingsTab::Appearance);
        htiny.frame();
        assert!(htiny.ws.settings.open);
        let status_y = rows - 1;
        let status_line: String = (0..cols)
            .map(|x| htiny.buffer().cell((x, status_y)).unwrap().symbol())
            .collect();
        assert!(
            !status_line.contains('─'),
            "settings rule bled into statusline at {cols}x{rows}: {status_line:?}"
        );
        let _ = Rect::default();
    }

    // 6. ZWJ grapheme width.
    assert_eq!(grapheme_width("\u{200d}"), 0);
    assert_eq!(grapheme_width("👨\u{200d}💻"), 2);

    // 7. delete_forward merges across line into editable unclosed opener (P3-2).
    let unclosed = tmp.path().join("unclosed.md");
    fs::write(&unclosed, "intro\n```rust\n").unwrap();
    let mut hu = WorkspaceHarness::new(
        open_ws(
            &unclosed,
            &tmp,
            Some(Mode::Edit),
            Some(Keymap::Default),
            Some(Lang::En),
        ),
        100,
        30,
    );
    hu.frame();
    hu.ws.active_session_mut().cursor = SourcePos {
        line: 0,
        byte_col: 5,
    };
    hu.press(KeyCode::Delete, KeyModifiers::NONE);
    assert_eq!(hu.ws.active_session().text().as_ref(), "intro```rust\n");
}

#[cfg(unix)]
#[test]
fn reload_after_external_editor_rejects_swapped_vault_root_before_reading() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let moved = tmp.path().join("vault_moved");
    let evil = tmp.path().join("evil");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&evil).unwrap();
    fs::write(vault.join("a.md"), "original\n").unwrap();
    fs::write(evil.join("a.md"), "EXTERNAL_SECRET\n").unwrap();

    let mut ws = open_ws(
        &vault,
        &tmp,
        Some(Mode::Edit),
        Some(Keymap::Default),
        Some(Lang::En),
    );
    fs::rename(&vault, &moved).unwrap();
    std::os::unix::fs::symlink(&evil, &vault).unwrap();

    ws.reload_after_external_editor(true);
    assert_eq!(ws.active_session().text().as_ref(), "original\n");
    assert_eq!(
        ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusExternalReloadFailed))
    );
}
