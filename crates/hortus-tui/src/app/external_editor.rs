// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Shell-free `$VISUAL` / `$EDITOR` resolution, TTY suspend/resume, and post-exit reload.

use crate::i18n::{Key, tr};
use crate::tty::{FrameWriter, TerminalGuard};
use crate::workspace::{TabKind, Workspace};
use ratatui_core::layout::Rect;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const FALLBACK_EDITORS: [&str; 5] = ["nvim", "hx", "helix", "vim", "vi"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalEditorCommand {
    pub program: String,
    pub args: Vec<String>,
    pub target_path: PathBuf,
}

/// Resolves an external editor command without invoking any shell (`sh -c`).
///
/// Order: `$VISUAL` -> `$EDITOR` -> `PATH` lookup for `nvim`, `hx`, `helix`, `vim`, `vi`.
/// Line arguments match editor conventions: `+{line}` for vim-family, `{file}:{line}:{col}`
/// for helix-family, and absolute file path alone for all others.
pub fn resolve_external_editor(
    visual: Option<&str>,
    editor: Option<&str>,
    path_env: Option<&OsStr>,
    file_path: &Path,
    line_1: usize,
    col_1: usize,
) -> Option<ExternalEditorCommand> {
    let abs = std::path::absolute(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    let chosen = visual
        .and_then(parse_editor_spec)
        .or_else(|| editor.and_then(parse_editor_spec))
        .or_else(|| find_fallback_editor(path_env).map(|p| (p, Vec::new())))?;

    let (program, mut args) = chosen;
    let exe_name = Path::new(&program)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&program)
        .to_ascii_lowercase();
    let abs_str = abs.to_string_lossy().into_owned();
    let line = line_1.max(1);
    let col = col_1.max(1);

    match exe_name.as_str() {
        "nvim" | "vim" | "vi" => {
            args.push(format!("+{line}"));
            args.push(abs_str);
        }
        "hx" | "helix" => {
            args.push(format!("{abs_str}:{line}:{col}"));
        }
        _ => {
            args.push(abs_str);
        }
    }

    Some(ExternalEditorCommand {
        program,
        args,
        target_path: abs,
    })
}

fn parse_editor_spec(raw: &str) -> Option<(String, Vec<String>)> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut token_started = false;
    for ch in raw.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            token_started = true;
            continue;
        }
        match ch {
            '\\' if !in_single => {
                escaped = true;
                token_started = true;
            }
            '\'' if !in_double => {
                in_single = !in_single;
                token_started = true;
            }
            '"' if !in_single => {
                in_double = !in_double;
                token_started = true;
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if token_started {
                    parts.push(std::mem::take(&mut cur));
                    token_started = false;
                }
            }
            c => {
                cur.push(c);
                token_started = true;
            }
        }
    }
    if escaped || in_single || in_double {
        return None;
    }
    if token_started {
        parts.push(cur);
    }
    let mut iter = parts.into_iter();
    let program = iter.next().filter(|s| !s.is_empty())?;
    Some((program, iter.collect()))
}

fn editor_executable_exists(program: &str, path_env: Option<&OsStr>) -> bool {
    if program.contains('/') {
        return is_executable_file(Path::new(program));
    }
    let Some(path_val) = path_env else {
        return false;
    };
    std::env::split_paths(path_val).any(|dir| is_executable_file(&dir.join(program)))
}

fn find_fallback_editor(path_env: Option<&OsStr>) -> Option<String> {
    let path_val = path_env?;
    for name in FALLBACK_EDITORS {
        for dir in std::env::split_paths(path_val) {
            let cand = dir.join(name);
            if is_executable_file(&cand) {
                return Some(cand.to_string_lossy().into_owned());
            }
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

impl Workspace {
    /// Validates unsaved state and queues an external editor command for the active tab.
    pub fn queue_external_editor(&mut self) -> bool {
        let visual = std::env::var("VISUAL").ok();
        let editor = std::env::var("EDITOR").ok();
        let path_env = std::env::var_os("PATH");
        self.queue_external_editor_with_env(
            visual.as_deref(),
            editor.as_deref(),
            path_env.as_deref(),
        )
    }

    pub fn queue_external_editor_with_env(
        &mut self,
        visual: Option<&str>,
        editor: Option<&str>,
        path_env: Option<&OsStr>,
    ) -> bool {
        let Some(open_path) = self.active_session().open_path.clone() else {
            self.toast = Some(tr(self.lang, Key::StatusExternalNoFile).to_owned());
            return false;
        };
        if self.active_session().dirty {
            self.toast = Some(tr(self.lang, Key::StatusExternalDirtyPrompt).to_owned());
            return false;
        }
        let target_valid = match (&self.active_tab_ref().kind, &self.active_session().scope) {
            (
                TabKind::VaultNote { rel_path },
                crate::doc::SessionScope::Folder { root, root_id },
            ) if !rel_path.is_empty() => {
                let expected_root_id = self.folder_root_id().or(*root_id);
                crate::doc::staging::verify_folder_note_path(root, expected_root_id, rel_path)
                    .is_ok_and(|checked| {
                        checked == open_path
                            && crate::doc::staging::verify_regular_nofollow(&checked).is_ok()
                    })
            }
            (
                TabKind::StandaloneFile { .. }
                | TabKind::ConfigToml { .. }
                | TabKind::CustomThemeToml { .. },
                crate::doc::SessionScope::Standalone { canonical_path, .. },
            ) => {
                canonical_path == &open_path
                    && crate::doc::staging::verify_regular_nofollow(&open_path).is_ok()
            }
            _ => false,
        };
        if !target_valid {
            self.toast = Some(tr(self.lang, Key::StatusExternalNoFile).to_owned());
            return false;
        }
        if self.state_tab_blocked_by_vault(&self.active_tab_ref().kind, &open_path) {
            self.toast = Some(tr(self.lang, Key::StatusHistorySkippedVault).to_owned());
            return false;
        }
        let (line_1, col_1) = self.active_session().cursor_1based_display();
        if let Some(cfg) = self
            .config_store
            .as_ref()
            .and_then(|s| s.external_editor().ok())
            .filter(hortus_config::ExternalEditorConfig::is_configured)
        {
            let abs = std::path::absolute(&open_path).unwrap_or_else(|_| open_path.clone());
            let abs_str = abs.to_string_lossy();
            let home = std::env::home_dir();
            match hortus_config::prepare_external_editor_launch_in(
                &cfg,
                &abs_str,
                Some(line_1.max(1) as u32),
                None,
                Some(col_1.max(1) as u32),
                path_env,
                home.as_deref(),
            ) {
                Ok(launch) => {
                    self.pending_external_editor = Some(ExternalEditorCommand {
                        program: launch.executable,
                        args: launch.args,
                        target_path: abs,
                    });
                    return true;
                }
                Err(_) => {
                    self.toast = Some(tr(self.lang, Key::StatusExternalEditorMissing).to_owned());
                    return false;
                }
            }
        }
        let Some(cmd) =
            resolve_external_editor(visual, editor, path_env, &open_path, line_1, col_1)
                .filter(|cmd| editor_executable_exists(&cmd.program, path_env))
        else {
            self.toast = Some(tr(self.lang, Key::StatusExternalEditorMissing).to_owned());
            return false;
        };
        self.pending_external_editor = Some(cmd);
        true
    }

    /// Reloads the active tab (and other unmodified changed open tabs) from disk only when bytes changed.
    pub fn reload_after_external_editor(&mut self, child_succeeded: bool) {
        let active_idx = self.active_tab;
        let kind = self.active_tab_ref().kind.clone();
        let active_is_folder_note =
            matches!(&kind, TabKind::VaultNote { rel_path } if !rel_path.is_empty());
        let active_was_clean = !self.active_session().dirty;
        let active_changed_on_disk = {
            let session = self.active_session();
            match &session.scope {
                crate::doc::SessionScope::Folder { root, root_id }
                    if !session.display_name.is_empty() =>
                {
                    match crate::doc::staging::verify_vault_root(root, *root_id).and_then(|id| {
                        crate::doc::staging::verify_folder_note_path(
                            root,
                            Some(id),
                            &session.display_name,
                        )
                    }) {
                        Ok(checked) => {
                            match crate::doc::staging::read_file_nofollow_bounded(&checked) {
                                Ok(bytes) => {
                                    let disk = hortus_vault::note::DiskVersion::new(bytes);
                                    session.baseline.as_ref().is_none_or(|b| !b.matches(&disk))
                                }
                                Err(_) => true,
                            }
                        }
                        Err(_) => true,
                    }
                }
                _ => match session.open_path.as_deref() {
                    Some(path) => match crate::doc::staging::read_file_nofollow_bounded(path) {
                        Ok(bytes) => {
                            let disk = hortus_vault::note::DiskVersion::new(bytes);
                            session.baseline.as_ref().is_none_or(|b| !b.matches(&disk))
                        }
                        Err(_) => true,
                    },
                    None => false,
                },
            }
        };
        let reload_res = if active_changed_on_disk {
            let res = self.active_session_mut().reload_from_disk();
            if res.is_ok() {
                let s = self.active_session_mut();
                let parsed = s.parsed();
                if let Some(target) = parsed.hidden_fence_skip_target(s.cursor.line, -1) {
                    s.cursor = target;
                } else if parsed.line_role(s.cursor.line).is_hidden_code_fence()
                    && let Some(target) = parsed.hidden_fence_skip_target(s.cursor.line, 1)
                {
                    s.cursor = target;
                }
            }
            res
        } else {
            Ok(())
        };
        if let Some(root) = self.folder_root().map(Path::to_path_buf) {
            let skip = if reload_res.is_ok() || !active_is_folder_note || !active_was_clean {
                Some(active_idx)
            } else {
                None
            };
            let _ = self.sync_or_close_folder_tabs(&root, skip);
        } else {
            for (idx, tab) in self.tabs.iter_mut().enumerate() {
                if idx == active_idx || tab.session.dirty {
                    continue;
                }
                let Some(path) = tab.session.open_path.clone() else {
                    continue;
                };
                let Ok(bytes) = crate::doc::staging::read_file_nofollow_bounded(&path) else {
                    continue;
                };
                let disk = hortus_vault::note::DiskVersion::new(bytes);
                if tab
                    .session
                    .baseline
                    .as_ref()
                    .is_none_or(|b| !b.matches(&disk))
                {
                    let _ = tab.session.reload_from_disk();
                }
            }
        }
        self.pending_close_tab = None;
        self.pending_quit_confirm = None;
        self.pending_restore_confirm = None;
        self.pending_force_save = None;
        self.leave_vim_insert_and_seal_undo();

        if self.is_folder() {
            let _ = self.rescan_folder_after_disk_change();
            if self.history_session_id.is_some() {
                self.history_coord.changes_dirty = true;
                if self.right_tab == crate::workspace::RightTab::Changes {
                    self.refresh_changes_async();
                }
            }
            self.rebuild_quick_open_entries();
        }

        let mut config_invalid = false;
        let mut theme_warning: Option<String> = None;
        if reload_res.is_ok() {
            match kind {
                TabKind::ConfigToml { .. } => match self.reload_config_and_theme(true) {
                    Ok(warn) => theme_warning = warn,
                    Err(_) => config_invalid = true,
                },
                TabKind::CustomThemeToml { stem, .. } => {
                    self.cli_theme_override = None;
                    if child_succeeded
                        && active_changed_on_disk
                        && !self.config_vault_isolated
                        && let Some(store) = self.config_store.as_ref()
                        && let Ok(saved) = store.save_tui_config(&hortus_config::TuiConfigPatch {
                            theme: Some(stem.clone()),
                            ..Default::default()
                        })
                    {
                        self.tui_config = saved;
                    }
                    match self.reload_config_and_theme(false) {
                        Ok(warn) => theme_warning = warn,
                        Err(_) => config_invalid = true,
                    }
                }
                _ => {}
            }
        }

        self.toast = Some(
            match (child_succeeded, reload_res, config_invalid, theme_warning) {
                (_, Err(_), _, _) => tr(self.lang, Key::StatusExternalReloadFailed).to_owned(),
                (false, Ok(()), _, _) => tr(self.lang, Key::StatusExternalEditorFailed).to_owned(),
                (true, Ok(()), true, _) => tr(self.lang, Key::StatusConfigInvalid).to_owned(),
                (true, Ok(()), false, Some(warn)) => warn,
                (true, Ok(()), false, None) => {
                    tr(self.lang, Key::StatusExternalReloaded).to_owned()
                }
            },
        );
    }
}

/// Suspends terminal modes, runs `runner`, unconditionally restores modes, resets frame caches,
/// and reloads the active file and workspace indexes.
pub fn suspend_run_and_resume<W: Write, F>(
    guard: &mut TerminalGuard,
    writer: &mut FrameWriter,
    out: &mut W,
    ws: &mut Workspace,
    area: Rect,
    runner: F,
) -> Result<bool, String>
where
    F: FnOnce() -> bool,
{
    guard.suspend_for_child(out)?;
    let child_ok = runner();
    let resume_res = guard.resume_after_child(out);
    let reset_res = writer.reset_after_resume(area);
    ws.pending_raster_clear = true;
    ws.reload_after_external_editor(child_ok);
    resume_res?;
    reset_res?;
    Ok(child_ok)
}

/// Executes an external editor inheriting the live TTY `stdin`/`stdout`/`stderr`.
pub fn launch_external_editor_on_tty(
    guard: &mut TerminalGuard,
    writer: &mut FrameWriter,
    ws: &mut Workspace,
    req: &ExternalEditorCommand,
    area: Rect,
) -> Result<bool, String> {
    let mut out = std::io::stdout();
    suspend_run_and_resume(guard, writer, &mut out, ws, area, || {
        Command::new(&req.program)
            .args(&req.args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .is_ok_and(|s| s.success())
    })
}
