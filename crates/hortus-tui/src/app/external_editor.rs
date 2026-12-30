// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Shell-free `$VISUAL` / `$EDITOR` resolution, TTY suspend/resume, and post-exit reload.

use crate::i18n::{Key, tr};
use crate::tty::{FrameWriter, TerminalGuard};
use crate::workspace::index::scan_folder_and_index;
use crate::workspace::{TabKind, Workspace, WorkspaceScope};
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
    let mut parts = raw.split_whitespace();
    let program = parts.next()?.to_owned();
    let args = parts.map(str::to_owned).collect();
    Some((program, args))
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
        let (line_1, col_1) = self.active_session().cursor_1based_display();
        let Some(cmd) =
            resolve_external_editor(visual, editor, path_env, &open_path, line_1, col_1)
        else {
            self.toast = Some(tr(self.lang, Key::StatusExternalEditorMissing).to_owned());
            return false;
        };
        self.pending_external_editor = Some(cmd);
        true
    }

    /// Reloads the active tab from disk and refreshes folder indexes, outline, and `Changes`.
    pub fn reload_after_external_editor(&mut self, child_succeeded: bool) {
        let kind = self.active_tab_ref().kind.clone();
        let reload_res = self.active_session_mut().reload_from_disk();
        self.pending_close_tab = None;
        self.pending_quit_confirm = None;

        if self.is_folder() {
            if let Some(root) = self.folder_root().map(Path::to_path_buf)
                && let Ok((scanned_root, files, search_index, knowledge_index)) =
                    scan_folder_and_index(&root)
                && let WorkspaceScope::Folder {
                    root: scope_root,
                    files: scope_files,
                } = &mut self.scope
            {
                *scope_root = scanned_root;
                *scope_files = files;
                self.search_index = search_index;
                self.knowledge_index = knowledge_index;
            }
            self.update_search_hits();
            self.refresh_changes();
            self.rebuild_quick_open_entries();
        }

        if reload_res.is_ok() {
            match kind {
                TabKind::ConfigToml { .. } => {
                    self.reload_config_and_theme(true);
                }
                TabKind::CustomThemeToml { .. } => {
                    self.reload_config_and_theme(false);
                }
                _ => {}
            }
        }

        self.toast = Some(match (child_succeeded, reload_res) {
            (_, Err(_)) => tr(self.lang, Key::StatusReloadFailed).to_owned(),
            (false, Ok(())) => tr(self.lang, Key::StatusExternalEditorFailed).to_owned(),
            (true, Ok(())) => tr(self.lang, Key::StatusExternalReloaded).to_owned(),
        });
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
