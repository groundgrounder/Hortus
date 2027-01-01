// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Integration and PTY tests for signal cleanup, symlink entry rules, `Ctrl+O` guards,
//! cross-volume/read-only parent save & rollback, `[RO]` badge, live file watching, `:e!`,
//! and surfaced open errors.

mod common;

use common::{WorkspaceHarness, open_ws_options, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::{InMemoryApiSecretStore, Store};
use hortus_tui::doc::Mode;
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::startup::resolve_startup_target;
use hortus_tui::workspace::{
    CliOpenOptions, LeftTab, LiveApiConnectionTester, RightTab, Workspace, WorkspaceEnv,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

fn wait_for(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(15));
    }
    pred()
}

#[test]
fn symlink_root_fallback_and_symlink_parent_new_file_work_while_inner_symlink_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let real_vault = tmp.path().join("real_vault");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&real_vault).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(real_vault.join("a.md"), "# Real\n").unwrap();
    fs::write(outside.join("secret.md"), "SECRET\n").unwrap();
    let link_vault = tmp.path().join("link_vault");
    symlink(&real_vault, &link_vault).unwrap();
    symlink(outside.join("secret.md"), real_vault.join("escape.md")).unwrap();

    // 1. Symlink vault root opens and canonicalizes cleanly.
    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws = Workspace::open(
        &link_vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    assert_eq!(
        ws.folder_root(),
        Some(fs::canonicalize(&real_vault).unwrap().as_path())
    );
    assert!(!ws.folder_files().contains(&"escape.md".to_string()));
    assert!(ws.open_note_tab("escape.md", None).is_err());

    // 2. session.toml fallback pointing to symlink vault canonicalizes cleanly.
    fs::create_dir_all(&dirs.cache).unwrap();
    let store = Store {
        directories: dirs.clone(),
    };
    store
        .remember(hortus_config::VaultState {
            path: link_vault.to_string_lossy().into_owned(),
            ..Default::default()
        })
        .unwrap();
    let (resolved, _) = resolve_startup_target(Path::new("/tmp"), false, Some(&dirs)).unwrap();
    assert_eq!(resolved, fs::canonicalize(&real_vault).unwrap());

    // 3. New standalone file under symlink parent opens and saves to target directory.
    let link_dir = tmp.path().join("link_dir");
    symlink(&outside, &link_dir).unwrap();
    let env_solo = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws_solo = Workspace::open_with_cli_options(
        &link_dir.join("brand_new.md"),
        CliOpenOptions {
            mode: Some(Mode::Edit),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Some(Lang::En),
            keymap: None,
        },
        env_solo,
    )
    .unwrap();
    ws_solo
        .active_session_mut()
        .insert_text("# Saved through symlink parent\n");
    ws_solo.save_active_tab().unwrap();
    assert_eq!(
        fs::read_to_string(outside.join("brand_new.md")).unwrap(),
        "# Saved through symlink parent\n"
    );
}

#[test]
fn ctrl_o_blocks_forbidden_roots_and_dotfiles_and_upgrades_unsaved_note_with_session_toml() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.cache).unwrap();

    // 1. Forbidden root (/tmp) blocked via Ctrl+O.
    let tmp_note = Path::new("/tmp").join(format!("hortus-08a-{}.md", std::process::id()));
    fs::write(&tmp_note, "tmp draft\n").unwrap();
    let env_tmp = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws_tmp = Workspace::open(
        &tmp_note,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env_tmp,
    )
    .unwrap();
    let _ = fs::remove_file(&tmp_note);
    assert!(ws_tmp.upgrade_standalone_to_folder().is_err());
    assert!(!ws_tmp.is_folder());
    assert_eq!(
        ws_tmp.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusUpgradeForbiddenRoot))
    );

    // 2. Hidden dotfile rejected via Ctrl+O.
    let notes = tmp.path().join("notes");
    fs::create_dir_all(&notes).unwrap();
    let dot = notes.join(".secret.md");
    fs::write(&dot, "hidden\n").unwrap();
    let env_dot = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws_dot = Workspace::open(
        &dot,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env_dot,
    )
    .unwrap();
    assert!(ws_dot.upgrade_standalone_to_folder().is_err());
    assert!(!ws_dot.is_folder());
    assert_eq!(
        ws_dot.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusUpgradeHiddenFile))
    );

    // 3. Unsaved new note in valid folder upgrades cleanly, records session.toml, and saves.
    let unsaved = notes.join("brand_new.md");
    assert!(!unsaved.exists());
    let env_new = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws_new = Workspace::open(
        &unsaved,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env_new,
    )
    .unwrap();
    ws_new.active_session_mut().insert_text("# Brand new\n");
    assert!(ws_new.upgrade_standalone_to_folder().unwrap());
    assert!(ws_new.is_folder());
    assert_eq!(ws_new.right_tab, RightTab::Outline);
    assert!(dirs.cache.join("session.toml").is_file());
    let session = Store { directories: dirs }.session().unwrap();
    assert_eq!(
        session.last_vault.as_deref(),
        Some(fs::canonicalize(&notes).unwrap().to_string_lossy().as_ref())
    );
    ws_new.save_active_tab().unwrap();
    assert_eq!(fs::read_to_string(&unsaved).unwrap(), "# Brand new\n");
    assert!(ws_new.folder_files().contains(&"brand_new.md".to_string()));
}

#[test]
fn unwritable_parent_uses_and_cleans_hortus_tmp_save_for_save_and_rollback() {
    const ROOT_ENV: &str = "HORTUS_08A_STAGE_ROOT";
    if let Some(root_str) = std::env::var_os(ROOT_ENV) {
        let root = std::path::PathBuf::from(root_str);
        let parent = root.join("ro_parent");
        let vault = parent.join("vault");
        let data = root.join("data");
        fs::create_dir_all(&vault).unwrap();
        let note = vault.join("a.md");
        fs::write(&note, "v1\n").unwrap();
        // Make parent read-only so only controlled vault-root `.hortus-tmp-save` is usable.
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o555)).unwrap();

        let store = hortus_history::HistoryStore::new(data.clone());
        let rec = store
            .begin(&fs::canonicalize(&vault).unwrap(), None)
            .unwrap();
        let dirs = hortus_config::Directories {
            config: root.join("cfg"),
            cache: std::path::PathBuf::from(std::env::var_os("HORTUS_CACHE_DIR").unwrap()),
            data,
        };
        let env = WorkspaceEnv::for_dirs(
            dirs,
            Arc::new(InMemoryApiSecretStore::new()),
            Arc::new(LiveApiConnectionTester),
            false,
        );
        let mut ws = Workspace::open(
            &vault,
            open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
            env,
        )
        .unwrap();
        ws.active_session_mut().insert_text("edited ");
        ws.save_active_tab().expect("save via .hortus-tmp-save");
        assert!(!vault.join(".hortus-tmp-save").exists());

        ws.history_session_id = Some(rec.id);
        ws.refresh_changes();
        assert_eq!(ws.changes.len(), 1);
        assert!(ws.restore_change(0), "restore failed: {:?}", ws.toast);
        assert_eq!(fs::read_to_string(&note).unwrap(), "v1\n");
        assert!(!vault.join(".hortus-tmp-save").exists());

        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let blocker = tmp.path().join("not-a-dir");
    fs::write(&blocker, "blocker").unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("unwritable_parent_uses_and_cleans_hortus_tmp_save_for_save_and_rollback")
        .env(ROOT_ENV, tmp.path())
        .env("TMPDIR", &blocker)
        .env("HORTUS_CACHE_DIR", &blocker)
        .env("HORTUS_STAGING_DIR", &blocker)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn readonly_file_shows_ro_badge_and_precise_permission_toast() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let note = tmp.path().join("readonly.md");
    fs::write(&note, "# Locked\n").unwrap();
    fs::set_permissions(&note, fs::Permissions::from_mode(0o444)).unwrap();

    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open(
        &note,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    assert!(ws.active_session().read_only);
    let mut h = WorkspaceHarness::new(ws, 100, 24);
    let screen = h.frame_text();
    assert!(screen.contains("[RO]"), "expected [RO] badge:\n{screen}");

    h.ws.active_session_mut().insert_text("x");
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusFileReadOnly))
    );
    fs::set_permissions(&note, fs::Permissions::from_mode(0o644)).unwrap();
}

#[test]
fn runtime_file_watcher_reloads_clean_warns_dirty_supports_e_bang_and_surfaces_oversize_error() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let note_a = vault.join("a.md");
    let note_b = vault.join("b.md");
    let huge = vault.join("z_huge.md");
    fs::write(&note_a, "# A\n\ninitial\n").unwrap();
    fs::write(&note_b, "# B\n\nkeep\n").unwrap();
    fs::write(&huge, "x".repeat(4 * 1024 * 1024 + 128)).unwrap();

    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();

    // 1. External create appears in left rail.
    fs::write(vault.join("c_added.md"), "# C\n").unwrap();
    assert!(
        wait_for(Duration::from_secs(3), || {
            h.ws.poll_fs_events();
            h.ws.folder_files().contains(&"c_added.md".to_string())
        }),
        "external create not picked up: {:?}",
        h.ws.folder_files()
    );

    // 2. External edit on clean open tab auto-reloads.
    fs::write(&note_a, "# A\n\nexternal_v2\n").unwrap();
    assert!(
        wait_for(Duration::from_secs(3), || {
            h.ws.poll_fs_events();
            h.ws.active_session().text().contains("external_v2")
        }),
        "clean tab did not auto-reload: {:?}",
        h.ws.active_session().text()
    );

    // 3. External edit on dirty tab warns and keeps edits; Quick Open Reload + :e! reload disk.
    h.ws.active_session_mut().insert_text("DIRTY ");
    fs::write(&note_a, "# A\n\nexternal_v3\n").unwrap();
    assert!(wait_for(Duration::from_secs(3), || {
        h.ws.poll_fs_events();
        h.ws.toast.as_deref() == Some(tr(Lang::En, Key::AgentStatusDiskUpdatedDirty))
    }));
    assert!(h.ws.active_session().text().contains("DIRTY "));
    h.ws.open_quick_open(">reload");
    assert!(h.ws.execute_quick_open_selected());
    assert!(h.ws.active_session().text().contains("external_v3"));
    assert!(!h.ws.active_session().dirty);

    // Vim :e! also reloads from disk.
    h.ws.keymap = hortus_tui::workspace::Keymap::Vim;
    h.ws.active_session_mut().insert_text("VIMDIRTY ");
    fs::write(&note_a, "# A\n\nexternal_v4\n").unwrap();
    h.frame();
    h.type_str(":e!");
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert!(h.ws.active_session().text().contains("external_v4"));
    assert!(!h.ws.active_session().dirty);

    // 4. External delete removes entry from folder_files and shows toast.
    fs::remove_file(&note_b).unwrap();
    assert!(wait_for(Duration::from_secs(3), || {
        h.ws.poll_fs_events();
        !h.ws.folder_files().contains(&"b.md".to_string())
    }));

    // 5. Clicking/activating >4 MiB Markdown file surfaces StatusFileTooLarge instead of silence.
    h.ws.keymap = hortus_tui::workspace::Keymap::Default;
    h.ws.select_left_tab(LeftTab::Files, 120);
    let huge_idx =
        h.ws.filtered_files()
            .iter()
            .position(|p| p == "z_huge.md")
            .expect("huge md listed");
    h.ws.left_selected = huge_idx;
    h.ws.toast = None;
    h.frame();
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusFileTooLarge))
    );
}
