mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::InMemoryApiSecretStore;
use hortus_tui::app::external_editor::{resolve_external_editor, suspend_run_and_resume};
use hortus_tui::doc::Mode;
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::tty::{
    ALT_SCREEN_ENTER, ALT_SCREEN_LEAVE, BRACKETED_PASTE_DISABLE, BRACKETED_PASTE_ENABLE,
    CLEAR_SCREEN_HOME, CURSOR_HIDE, CURSOR_RESET_SHAPE, CURSOR_SHOW, CellMetrics, CursorShape,
    FrameCommit, FrameWriter, KEYBOARD_ENHANCE_DISABLE, KEYBOARD_ENHANCE_ENABLE, MOUSE_DISABLE,
    MOUSE_ENABLE, Proto, ProtoArg, SGR_RESET, SYNC_END, TerminalGuard,
};
use hortus_tui::workspace::{
    CliOpenOptions, Keymap, LiveApiConnectionTester, Workspace, WorkspaceEnv,
};
use ratatui_core::layout::Rect;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

/// Serializes tests that spawn child processes so a concurrent spawn cannot race PTY startup.
static SPAWN_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(unix)]
fn write_exec_script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, body).unwrap();
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

#[test]
fn resolves_visual_editor_fallback_and_passes_line_args_without_shell() {
    let tmp = tempfile::tempdir().unwrap();
    let note = tmp.path().join("my note $(touch should_not_exist).md");
    fs::write(&note, "line1\nline2\n").unwrap();

    #[cfg(unix)]
    {
        let bin_dir = tmp.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let fake_nvim = bin_dir.join("nvim");
        let fake_hx = bin_dir.join("hx");
        let fake_custom = bin_dir.join("custom-ed");
        write_exec_script(&fake_nvim, "#!/bin/sh\nexit 0\n");
        write_exec_script(&fake_hx, "#!/bin/sh\nexit 0\n");
        write_exec_script(&fake_custom, "#!/bin/sh\nexit 0\n");

        // $VISUAL wins over $EDITOR and passes +{line} for nvim.
        let visual_spec = format!("{} -u NONE", fake_nvim.display());
        let cmd = resolve_external_editor(
            Some(&visual_spec),
            Some(fake_custom.to_str().unwrap()),
            None,
            &note,
            7,
            3,
        )
        .unwrap();
        assert_eq!(cmd.program, fake_nvim.to_str().unwrap());
        assert_eq!(cmd.args, vec!["-u", "NONE", "+7", note.to_str().unwrap()]);

        // Nonexistent $VISUAL falls back to executable $EDITOR.
        let fallback_ed = resolve_external_editor(
            Some("/nonexistent_xyz_editor"),
            Some(fake_hx.to_str().unwrap()),
            None,
            &note,
            12,
            4,
        )
        .unwrap();
        assert_eq!(fallback_ed.program, fake_hx.to_str().unwrap());
        assert_eq!(fallback_ed.args, vec![format!("{}:12:4", note.display())]);

        // Blank $VISUAL falls back to $EDITOR; other editors receive absolute path alone.
        let other = resolve_external_editor(
            Some("   "),
            Some(fake_custom.to_str().unwrap()),
            None,
            &note,
            5,
            2,
        )
        .unwrap();
        assert_eq!(other.program, fake_custom.to_str().unwrap());
        assert_eq!(other.args, vec![note.to_str().unwrap()]);

        // PATH fallback finds first executable in nvim/hx/helix/vim/vi/nano order.
        let hx_only_dir = tmp.path().join("hx-bin");
        fs::create_dir_all(&hx_only_dir).unwrap();
        let path_hx = hx_only_dir.join("hx");
        write_exec_script(&path_hx, "#!/bin/sh\nexit 0\n");
        let fallback =
            resolve_external_editor(None, None, Some(hx_only_dir.as_os_str()), &note, 3, 2)
                .unwrap();
        assert_eq!(fallback.program, path_hx.to_str().unwrap());
        assert_eq!(fallback.args, vec![format!("{}:3:2", note.display())]);
    }
}

#[test]
fn dirty_buffer_blocks_external_editor_and_preserves_unsaved_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let note = tmp.path().join("dirty.md");
    fs::write(&note, "initial").unwrap();
    let env = WorkspaceEnv::for_dirs(
        test_dirs(&tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open_with_cli_options(
        &note,
        CliOpenOptions {
            mode: Some(Mode::Edit),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Some(Lang::En),
            keymap: Some(Keymap::Vim),
        },
        env,
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(ws, 100, 24);
    h.frame();
    h.ws.active_session_mut().insert_text("unsaved");
    assert!(h.ws.active_session().dirty);

    // Ctrl+G blocks and keeps edits.
    h.press(KeyCode::Char('g'), KeyModifiers::CONTROL);
    assert!(h.ws.pending_external_editor.is_none());
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusExternalDirtyPrompt))
    );
    assert!(h.ws.active_session().text().contains("unsaved"));

    // Vim :edit also blocks cleanly.
    h.press(KeyCode::Char(':'), KeyModifiers::empty());
    h.type_str("edit");
    h.press(KeyCode::Enter, KeyModifiers::empty());
    assert!(h.ws.pending_external_editor.is_none());
    assert!(h.ws.active_session().text().contains("unsaved"));
}

#[cfg(unix)]
#[test]
fn suspend_run_and_resume_emits_sequences_reloads_indexes_and_handles_nonzero_exit() {
    let _serial = SPAWN_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let note = vault.join("my note $(touch evil).md");
    fs::write(&note, "# Old Title\n\nold_keyword\n").unwrap();
    let marker = tmp.path().join("evil");
    let args_log = tmp.path().join("args.log");
    let bin_dir = tmp.path().join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fake_nvim = bin_dir.join("nvim");
    write_exec_script(
        &fake_nvim,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$1\" \"$2\" > \"{}\"\nprintf '# New Title\\n\\nnew_search_token\\n' > \"$2\"\n",
            args_log.display()
        ),
    );

    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.data).unwrap();
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws = Workspace::open_with_cli_options(
        &vault,
        CliOpenOptions {
            mode: Some(Mode::Edit),
            proto_arg: Some(ProtoArg::Kitty),
            theme: Some("catppuccin_mocha".into()),
            lang: Some(Lang::En),
            keymap: Some(Keymap::Default),
        },
        env,
    )
    .unwrap();
    common::wait_for_snapshot_ready(&mut ws);
    ws.active_session_mut().set_cursor_1based(3, 2);
    ws.active_session_mut().insert_text("!");
    ws.save_active_tab().unwrap();
    assert!(ws.active_session().undo.undo_len() > 0);
    assert!(ws.queue_external_editor_with_env(Some(fake_nvim.to_str().unwrap()), None, None));
    let req = ws.pending_external_editor.take().unwrap();

    let area = Rect::new(0, 0, 100, 24);
    let mut writer = FrameWriter::new(area).unwrap();
    let mut guard =
        TerminalGuard::detached_with_options(Proto::Kitty, CellMetrics::DEFAULT, true, true);
    // Simulate an active interactive session before suspending for the child editor.
    guard.write_resume_into(&mut Vec::new()).unwrap();
    let img_id = guard.registry.id_for(hortus_tui::tty::ImageAssetKey::new(
        hortus_tui::tty::AssetKind::Diagram,
        "x",
        16,
        32,
        560,
        1,
    ));
    let mut dummy_out = Vec::new();
    guard.registry.sync_frame_resources(
        &[hortus_tui::tty::FrameImageRef {
            image_id: img_id,
            placement_id: 1,
            cols: 1,
            rows: 1,
            png: b"PNG",
        }],
        Proto::Kitty,
        &mut dummy_out,
    );

    let mut tty_buf = Vec::new();
    let ok = suspend_run_and_resume(&mut guard, &mut writer, &mut tty_buf, &mut ws, area, || {
        Command::new(&req.program)
            .args(&req.args)
            .status()
            .is_ok_and(|s| s.success())
    })
    .unwrap();
    assert!(ok);
    assert!(!marker.exists(), "shell metacharacters must never execute");

    let logged = fs::read_to_string(&args_log).unwrap();
    let logged_lines: Vec<&str> = logged.lines().collect();
    assert_eq!(logged_lines.len(), 2);
    assert_eq!(logged_lines[0], "+3");
    assert_eq!(
        fs::canonicalize(logged_lines[1]).unwrap(),
        fs::canonicalize(&note).unwrap()
    );

    // Verify full suspend + resume escape sequences.
    let stream = String::from_utf8(tty_buf).unwrap();
    for seq in [
        SYNC_END,
        KEYBOARD_ENHANCE_DISABLE,
        CURSOR_RESET_SHAPE,
        SGR_RESET,
        BRACKETED_PASTE_DISABLE,
        MOUSE_DISABLE,
        CURSOR_SHOW,
        ALT_SCREEN_LEAVE,
        ALT_SCREEN_ENTER,
        MOUSE_ENABLE,
        BRACKETED_PASTE_ENABLE,
        CURSOR_HIDE,
        KEYBOARD_ENHANCE_ENABLE,
    ] {
        assert!(stream.contains(seq), "missing {seq:?} in {stream:?}");
    }
    assert!(stream.contains(&format!("a=d,d=I,i={img_id}")));
    assert_eq!(guard.registry.uploaded_count(), 0);

    // Next FrameWriter flush starts with CLEAR_SCREEN_HOME and DECSCUSR.
    let mut redraw = Vec::new();
    writer
        .flush_frame(
            &mut guard,
            &mut redraw,
            FrameCommit {
                proto: Proto::Kitty,
                images: Vec::new(),
                osc66: Vec::new(),
                clipboard_osc52: None,
                in_tmux: false,
                cursor: Some((0, 0)),
                cursor_shape: CursorShape::Bar,
            },
        )
        .unwrap();
    let rs = String::from_utf8(redraw).unwrap();
    assert!(rs.contains(CLEAR_SCREEN_HOME));
    assert!(rs.contains(hortus_tui::tty::CURSOR_STEADY_BAR));

    // Disk content reloaded, undo stack reset, search index + outline + Changes refreshed.
    assert!(ws.active_session().text().contains("new_search_token"));
    assert_eq!(ws.active_session().undo.undo_len(), 0);
    assert!(!ws.active_session().dirty);
    ws.search_query.set("new_search_token");
    ws.update_search_hits();
    assert_eq!(ws.search_hits.len(), 1);
    assert_eq!(ws.outline_items()[0].title, "New Title");
    common::wait_for_changes_ready(&mut ws);
    ws.refresh_changes();
    assert!(!ws.changes.is_empty());

    // Non-zero child exit still resumes cleanly and surfaces error toast.
    let mut tty_err = Vec::new();
    let ok2 = suspend_run_and_resume(&mut guard, &mut writer, &mut tty_err, &mut ws, area, || {
        false
    })
    .unwrap();
    assert!(!ok2);
    assert!(
        String::from_utf8(tty_err)
            .unwrap()
            .contains(ALT_SCREEN_ENTER)
    );
    assert_eq!(
        ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusExternalEditorFailed))
    );
}

#[cfg(unix)]
mod unix_pty_external {
    use super::*;
    use hortus_tui::app::{RunOptions, run_interactive};
    use std::os::raw::{c_char, c_int, c_ulong, c_ushort};
    use std::os::unix::io::{FromRawFd, RawFd};
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    #[repr(C)]
    struct Winsize {
        ws_row: c_ushort,
        ws_col: c_ushort,
        ws_xpixel: c_ushort,
        ws_ypixel: c_ushort,
    }

    #[cfg(target_os = "macos")]
    const TIOCSCTTY: c_ulong = 0x2000_7461;
    #[cfg(target_os = "linux")]
    const TIOCSCTTY: c_ulong = 0x540E;

    unsafe extern "C" {
        fn openpty(
            amaster: *mut c_int,
            aslave: *mut c_int,
            name: *mut c_char,
            termp: *const std::ffi::c_void,
            winp: *const Winsize,
        ) -> c_int;
        fn read(fd: c_int, buf: *mut std::ffi::c_void, count: usize) -> isize;
        fn write(fd: c_int, buf: *const std::ffi::c_void, count: usize) -> isize;
        fn close(fd: c_int) -> c_int;
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        fn setsid() -> c_int;
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    }

    fn open_pty() -> (RawFd, RawFd) {
        let mut master: c_int = -1;
        let mut slave: c_int = -1;
        let ws = Winsize {
            ws_row: 24,
            ws_col: 100,
            ws_xpixel: 1600,
            ws_ypixel: 768,
        };
        let rc = unsafe {
            openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                &ws,
            )
        };
        assert_eq!(rc, 0);
        unsafe {
            #[cfg(target_os = "linux")]
            const O_NONBLOCK: c_int = 0o4000;
            #[cfg(not(target_os = "linux"))]
            const O_NONBLOCK: c_int = 0x4;
            let flags = fcntl(master, 3);
            assert!(fcntl(master, 4, flags | O_NONBLOCK) == 0);
        }
        (master, slave)
    }

    fn read_until(fd: RawFd, needle: &str, timeout: Duration) -> Vec<u8> {
        let start = Instant::now();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        while start.elapsed() < timeout {
            let n = unsafe { read(fd, chunk.as_mut_ptr().cast(), chunk.len()) };
            if n > 0 {
                buf.extend_from_slice(&chunk[..n as usize]);
                if String::from_utf8_lossy(&buf).contains(needle) {
                    break;
                }
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        buf
    }

    #[test]
    #[ignore = "internal child entrypoint for real PTY external editor test"]
    fn pty_external_editor_child() {
        let doc = std::env::var("HORTUS_EXT_TEST_DOC").unwrap();
        run_interactive(RunOptions {
            path: Path::new(&doc),
            explicit_path: true,
            mode: Some(Mode::Edit),
            proto_arg: Some(ProtoArg::Ascii),
            lang: Some(Lang::En),
            theme: Some("catppuccin_mocha"),
            keymap: Some(Keymap::Default),
        })
        .unwrap();
    }

    #[test]
    fn real_pty_ctrl_g_suspends_runs_external_editor_and_reloads() {
        let _serial = SPAWN_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("cfg");
        let data = tmp.path().join("data");
        let cache = tmp.path().join("cache");
        fs::create_dir_all(&cfg).unwrap();
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&cache).unwrap();
        let doc = tmp.path().join("space note.md");
        fs::write(&doc, "# Before\n").unwrap();
        let editor = tmp.path().join("nvim");
        write_exec_script(
            &editor,
            "#!/bin/sh\nprintf '# EditedExternally\\n' > \"$2\"\n",
        );

        let (master, slave) = open_pty();
        let (stdin_fd, stdout_fd, stderr_fd) = unsafe {
            let dup = |fd: RawFd| fcntl(fd, 0, 0);
            (
                Stdio::from_raw_fd(dup(slave)),
                Stdio::from_raw_fd(dup(slave)),
                Stdio::from_raw_fd(slave),
            )
        };
        let exe = std::env::current_exe().unwrap();
        let mut cmd = Command::new(exe);
        cmd.args([
            "--exact",
            "unix_pty_external::pty_external_editor_child",
            "--ignored",
            "--nocapture",
        ])
        .env("HORTUS_EXT_TEST_DOC", &doc)
        .env("VISUAL", &editor)
        .env("HORTUS_CONFIG_DIR", &cfg)
        .env("HORTUS_DATA_DIR", &data)
        .env("HORTUS_CACHE_DIR", &cache)
        .env("TERM", "xterm-256color")
        .stdin(stdin_fd)
        .stdout(stdout_fd)
        .stderr(stderr_fd);
        unsafe {
            cmd.pre_exec(|| {
                if setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let _ = ioctl(0, TIOCSCTTY, 0 as c_int);
                Ok(())
            });
        }
        let mut child = cmd.spawn().unwrap();
        // Close parent copies of the PTY slave fds so child exit cannot stall on tty teardown.
        drop(cmd);
        let _init = read_until(master, "\x1b[?2026l", Duration::from_secs(10));
        // Trigger Ctrl+G (`0x07`).
        let g = [0x07u8];
        assert_eq!(unsafe { write(master, g.as_ptr().cast(), 1) }, 1);
        let resumed = read_until(master, "EditedExternally", Duration::from_secs(10));
        let s = String::from_utf8_lossy(&resumed);
        assert!(
            s.contains(ALT_SCREEN_LEAVE),
            "missing alt screen leave in {s:?}"
        );
        assert!(s.contains(CURSOR_RESET_SHAPE), "missing DECSCUSR reset");
        assert!(s.contains(ALT_SCREEN_ENTER), "missing alt screen enter");
        assert!(s.contains(CLEAR_SCREEN_HOME), "missing full redraw clear");
        assert!(s.contains("EditedExternally"), "missing reloaded text");

        // Quit cleanly via Ctrl+Q (`0x11`), draining master while polling child exit.
        let q = [0x11u8];
        assert_eq!(unsafe { write(master, q.as_ptr().cast(), 1) }, 1);
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut teardown = Vec::new();
        let mut chunk = [0u8; 4096];
        let status = loop {
            for _ in 0..16 {
                let n = unsafe { read(master, chunk.as_mut_ptr().cast(), chunk.len()) };
                if n > 0 {
                    teardown.extend_from_slice(&chunk[..n as usize]);
                } else {
                    break;
                }
            }
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                unsafe { close(master) };
                panic!(
                    "child did not exit within 10s after Ctrl+Q; teardown={:?}",
                    String::from_utf8_lossy(&teardown)
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        unsafe { close(master) };
        assert!(status.success(), "child exited with {status}");
    }
}
