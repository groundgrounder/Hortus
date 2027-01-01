// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Startup path guards, `session.toml` fallback lookup, and non-destructive `last_vault` updates.

use crate::i18n::Key;
use hortus_config::{Directories, SessionState, Store, VaultState};
use std::fs;
use std::path::{Component, Path, PathBuf};

const FORBIDDEN_ROOTS: &[&str] = &[
    "/",
    "/Users",
    "/home",
    "/var",
    "/private",
    "/private/var",
    "/tmp",
    "/private/tmp",
];

fn normalize_lexical(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from("/")
    } else {
        out
    }
}

fn matches_forbidden_exact(path: &Path, home: Option<&Path>, home_canon: Option<&Path>) -> bool {
    if FORBIDDEN_ROOTS.iter().any(|root| path == Path::new(root)) {
        return true;
    }
    if let Some(h) = home
        && path == h
    {
        return true;
    }
    if let Some(hc) = home_canon
        && path == hc
    {
        return true;
    }
    false
}

/// Returns `true` when `path` refers directly to `$HOME` or a broad system root directory
/// (subdirectories such as `~/Notes` or `/tmp/demo` are allowed).
pub fn is_forbidden_folder_root(path: &Path) -> bool {
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|v| normalize_lexical(Path::new(&v)));
    let home_canon = home.as_deref().and_then(|h| fs::canonicalize(h).ok());
    let lexical = normalize_lexical(path);
    if matches_forbidden_exact(&lexical, home.as_deref(), home_canon.as_deref()) {
        return true;
    }
    if let Ok(canon) = fs::canonicalize(&lexical)
        && matches_forbidden_exact(&canon, home.as_deref(), home_canon.as_deref())
    {
        return true;
    }
    false
}

fn is_valid_fallback_folder(candidate: &str) -> Option<PathBuf> {
    if candidate.trim().is_empty() {
        return None;
    }
    let canon = fs::canonicalize(candidate).ok()?;
    let meta = fs::symlink_metadata(&canon).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    if is_forbidden_folder_root(&canon) {
        return None;
    }
    Some(canon)
}

fn fallback_folder_from_session(dirs: &Directories) -> Option<PathBuf> {
    let session_path = dirs.cache.join("session.toml");
    if !session_path.is_file() {
        return None;
    }
    let store = Store {
        directories: dirs.clone(),
    };
    let state = store.session().ok()?;
    if let Some(last) = state.last_vault.as_deref()
        && let Some(dir) = is_valid_fallback_folder(last)
    {
        return Some(dir);
    }
    if let Some(windows) = state.windows.as_deref() {
        for win in windows {
            if let Some(dir) = is_valid_fallback_folder(&win.path) {
                return Some(dir);
            }
        }
    }
    for recent in &state.recent {
        if let Some(dir) = is_valid_fallback_folder(&recent.path) {
            return Some(dir);
        }
    }
    None
}

/// Expands a leading `~` or `~/...` against `$HOME`.
pub fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| (trimmed == "~").then_some(""))
        && let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty())
    {
        return if rest.is_empty() {
            PathBuf::from(home)
        } else {
            PathBuf::from(home).join(rest)
        };
    }
    PathBuf::from(trimmed)
}

/// Lists valid, deduplicated recent folder paths from `cache_dir/session.toml`
/// (`last_vault` first, followed by `windows` and `recent`), excluding forbidden roots.
pub fn list_recent_folders(cache_dir: Option<&Path>) -> Vec<PathBuf> {
    let Some(cache_dir) = cache_dir else {
        return Vec::new();
    };
    let session_path = cache_dir.join("session.toml");
    if !session_path.is_file() {
        return Vec::new();
    }
    let store = Store {
        directories: Directories {
            config: cache_dir.to_path_buf(),
            cache: cache_dir.to_path_buf(),
            data: cache_dir.to_path_buf(),
        },
    };
    let Ok(state) = store.session() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut push = |raw: &str| {
        if let Some(dir) = is_valid_fallback_folder(raw)
            && !out.iter().any(|existing| existing == &dir)
        {
            out.push(dir);
        }
    };
    if let Some(last) = state.last_vault.as_deref() {
        push(last);
    }
    if let Some(windows) = state.windows.as_deref() {
        for win in windows {
            push(&win.path);
        }
    }
    for recent in &state.recent {
        push(&recent.path);
    }
    out
}

/// Validates the CLI startup path against broad system roots and `$HOME`.
///
/// When no explicit path was supplied and the working directory hits a forbidden root,
/// attempts a read-only fallback to the first valid folder recorded in `session.toml`.
pub fn resolve_startup_target(
    path: &Path,
    explicit_path: bool,
    dirs: Option<&Directories>,
) -> Result<(PathBuf, Option<Key>), String> {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let is_existing_file = fs::metadata(&abs).is_ok_and(|meta| meta.is_file());
    if is_existing_file || !is_forbidden_folder_root(&abs) {
        return Ok((path.to_path_buf(), None));
    }
    if !explicit_path
        && let Some(d) = dirs
        && let Some(fallback) = fallback_folder_from_session(d)
    {
        return Ok((fallback, Some(Key::StatusOpenedLastFolder)));
    }
    let display = normalize_lexical(&abs);
    Err(format!(
        "refusing to open {} as a note folder; pass a specific folder or file path (for example: hortus tui ~/Notes or hortus tui note.md)",
        display.display()
    ))
}

/// Non-destructively updates `last_vault` in `cache_dir/session.toml`, preserving existing
/// `windows`, `diagrams`, and `recent` metadata.
pub fn record_last_opened_folder(cache_dir: Option<&Path>, root: &Path) {
    let Some(cache_dir) = cache_dir else {
        return;
    };
    if is_forbidden_folder_root(root) {
        return;
    }
    let Ok(canonical) = fs::canonicalize(root) else {
        return;
    };
    let path_str = canonical.to_string_lossy().into_owned();
    let store = Store {
        directories: Directories {
            config: cache_dir.to_path_buf(),
            cache: cache_dir.to_path_buf(),
            data: cache_dir.to_path_buf(),
        },
    };
    let session_path = cache_dir.join("session.toml");
    if !session_path.exists() {
        let _ = store.remember(VaultState {
            path: path_str,
            ..VaultState::default()
        });
        return;
    }
    let Ok(existing) = store.session() else {
        return;
    };
    if existing.last_vault.as_deref() == Some(path_str.as_str()) {
        return;
    }
    let has_explicit_windows = fs::read_to_string(&session_path)
        .ok()
        .is_some_and(|raw| raw.contains("[[windows]]") || raw.contains("windows ="));
    if has_explicit_windows {
        let _ = store.save_windows(SessionState {
            diagrams: Vec::new(),
            last_vault: Some(path_str),
            recent: Vec::new(),
            windows: existing.windows,
            default_visible: existing.default_visible,
        });
    } else {
        let entry = existing
            .recent
            .iter()
            .find(|v| v.path == path_str)
            .cloned()
            .unwrap_or_else(|| VaultState {
                path: path_str,
                ..VaultState::default()
            });
        let _ = store.remember(entry);
    }
}
