// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Same-volume out-of-vault staging/rollback temp selection and `O_NOFOLLOW` document reading.

use hortus_config::canonicalize_allow_missing;
use hortus_document::Document;
use hortus_vault::PLAIN_TEXT_MAX_BYTES;
use hortus_vault::note::{DiskVersion, Format};
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "openbsd",
    target_os = "netbsd",
))]
pub(crate) const UNIX_OPEN_FLAGS: i32 = 0x0100 | 0x0004; // O_NOFOLLOW | O_NONBLOCK
#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "openbsd",
    target_os = "netbsd",
))]
const UNIX_ELOOP: i32 = 62;

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    target_arch = "aarch64"
))]
pub(crate) const UNIX_OPEN_FLAGS: i32 = 0x8000 | 0x0800; // O_NOFOLLOW | O_NONBLOCK
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(target_arch = "aarch64")
))]
pub(crate) const UNIX_OPEN_FLAGS: i32 = 0x20000 | 0x0800; // O_NOFOLLOW | O_NONBLOCK
#[cfg(any(target_os = "linux", target_os = "android"))]
const UNIX_ELOOP: i32 = 40;

pub(crate) struct StagingGuard {
    pub(crate) dir: PathBuf,
    tempdir: Option<tempfile::TempDir>,
    cleanup_parent: Option<PathBuf>,
}

impl StagingGuard {
    pub(crate) fn into_tempdir(mut self) -> tempfile::TempDir {
        self.tempdir.take().expect("staging tempdir present")
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        drop(self.tempdir.take());
        if let Some(parent) = self.cleanup_parent.take() {
            let _ = fs::remove_dir(parent);
        }
    }
}

/// Device and inode identity used to detect vault root replacement or symlink swaps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirIdentity {
    #[cfg(unix)]
    pub dev: u64,
    #[cfg(unix)]
    pub ino: u64,
}

pub(crate) fn dir_identity(path: &Path) -> io::Result<DirIdentity> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::other("vault.symlink_unsupported"));
    }
    if !meta.is_dir() {
        return Err(io::Error::other("vault.not_dir"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(DirIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
    #[cfg(not(unix))]
    {
        Ok(DirIdentity {})
    }
}

pub(crate) fn verify_vault_root(
    root: &Path,
    expected: Option<DirIdentity>,
) -> io::Result<DirIdentity> {
    let current = dir_identity(root)?;
    if let Some(exp) = expected
        && current != exp
    {
        return Err(io::Error::other("vault.root_changed"));
    }
    let canon = fs::canonicalize(root)?;
    let canon_id = dir_identity(&canon)?;
    if canon_id != current {
        return Err(io::Error::other("vault.root_changed"));
    }
    Ok(current)
}

pub(crate) fn verify_folder_note_path(
    root: &Path,
    root_id: Option<DirIdentity>,
    rel_path: &str,
) -> io::Result<PathBuf> {
    let _ = verify_vault_root(root, root_id)?;
    hortus_vault::note::note_path(root, rel_path)
}

pub(crate) fn verify_regular_nofollow(path: &Path) -> io::Result<()> {
    let pre_meta = fs::symlink_metadata(path)?;
    if pre_meta.file_type().is_symlink() {
        return Err(io::Error::other("note.symlink"));
    }
    if !pre_meta.file_type().is_file() {
        return Err(io::Error::other("note.not_file"));
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(UNIX_OPEN_FLAGS);
    }
    let file = opts.open(path).map_err(|err| {
        #[cfg(unix)]
        if err.raw_os_error() == Some(UNIX_ELOOP) {
            return io::Error::other("note.symlink");
        }
        err
    })?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(io::Error::other("note.not_file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.dev() != pre_meta.dev() || meta.ino() != pre_meta.ino() {
            return Err(io::Error::other("note.symlink"));
        }
    }
    Ok(())
}

/// Fail-closed check: returns `true` when `candidate` resolves inside `vault_root`
/// or when either path cannot be canonicalized.
pub(crate) fn path_inside_vault(candidate: &Path, vault_root: &Path) -> bool {
    let Ok(vault_canon) = fs::canonicalize(vault_root) else {
        return true;
    };
    let abs = std::path::absolute(candidate).unwrap_or_else(|_| candidate.to_path_buf());
    let Ok(cand_canon) = canonicalize_allow_missing(&abs) else {
        return true;
    };
    cand_canon.starts_with(&vault_canon)
}

/// Fail-closed bidirectional overlap check: returns `true` when `candidate` is inside
/// `vault_root`, `vault_root` is inside `candidate`, or either cannot be canonicalized.
pub(crate) fn state_subpath_overlaps_vault(candidate: &Path, vault_root: &Path) -> bool {
    let Ok(vault_canon) = fs::canonicalize(vault_root) else {
        return true;
    };
    let abs = std::path::absolute(candidate).unwrap_or_else(|_| candidate.to_path_buf());
    let Ok(cand_canon) = canonicalize_allow_missing(&abs) else {
        return true;
    };
    cand_canon.starts_with(&vault_canon) || vault_canon.starts_with(&cand_canon)
}

/// Checks config, data, and cache roots plus concrete final subpaths against `vault_root`.
pub(crate) fn check_state_dirs_against_vault(
    config_dir: Option<&Path>,
    data_dir: Option<&Path>,
    cache_dir: Option<&Path>,
    vault_root: &Path,
) -> (bool, bool, bool) {
    let config_inside = config_dir.is_some_and(|d| {
        path_inside_vault(d, vault_root)
            || path_inside_vault(&d.join("config.toml"), vault_root)
            || path_inside_vault(&d.join("themes"), vault_root)
            || path_inside_vault(&d.join("themes").join("custom.toml"), vault_root)
    });
    let data_inside = data_dir.is_some_and(|d| {
        path_inside_vault(d, vault_root)
            || path_inside_vault(&d.join(hortus_config::API_KEYS_FILE_NAME), vault_root)
            || path_inside_vault(&d.join(hortus_config::API_MODELS_FILE_NAME), vault_root)
            || state_subpath_overlaps_vault(&d.join("agent-sessions"), vault_root)
    });
    let cache_inside = cache_dir.is_some_and(|d| {
        path_inside_vault(d, vault_root)
            || path_inside_vault(&d.join("staging"), vault_root)
            || path_inside_vault(&d.join("rollback-tmp"), vault_root)
    });
    (config_inside, data_inside, cache_inside)
}

pub(crate) fn choose_same_volume_staging(
    target: &Path,
    vault_root: Option<&Path>,
    cache_dir: Option<&Path>,
) -> Option<StagingGuard> {
    let anchor = if target.is_dir() {
        target
    } else {
        target.parent()?
    };
    choose_same_volume_temp(anchor, vault_root, cache_dir, "hortus-tui-stage-")
}

pub(crate) fn choose_same_volume_temp(
    volume_anchor: &Path,
    vault_root: Option<&Path>,
    cache_dir: Option<&Path>,
    prefix: &str,
) -> Option<StagingGuard> {
    choose_same_volume_temp_inner(volume_anchor, vault_root, cache_dir, prefix, true)
}

pub(crate) fn choose_same_volume_temp_outside_only(
    volume_anchor: &Path,
    vault_root: Option<&Path>,
    cache_dir: Option<&Path>,
    prefix: &str,
) -> Option<StagingGuard> {
    choose_same_volume_temp_inner(volume_anchor, vault_root, cache_dir, prefix, false)
}

fn choose_same_volume_temp_inner(
    volume_anchor: &Path,
    vault_root: Option<&Path>,
    cache_dir: Option<&Path>,
    prefix: &str,
    allow_volume_root_fallback: bool,
) -> Option<StagingGuard> {
    let sub = if prefix.contains("-rb-") {
        "rollback-tmp"
    } else {
        "staging"
    };
    let mut candidates = Vec::new();
    if let Some(custom) = std::env::var_os("HORTUS_STAGING_DIR").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(custom));
    }
    candidates.push(std::env::temp_dir());
    if let Some(cache) = cache_dir {
        candidates.push(cache.join(sub));
    } else if let Some(dir) = std::env::var_os("HORTUS_CACHE_DIR").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(dir).join(sub));
    } else if let Some(home) = std::env::home_dir() {
        if cfg!(target_os = "macos") {
            candidates.push(home.join("Library/Caches/Hortus").join(sub));
        } else {
            let xdg = std::env::var_os("XDG_CACHE_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".cache"));
            candidates.push(xdg.join("hortus").join(sub));
        }
    }
    if let Some(guard) = choose_same_volume_temp_in(volume_anchor, vault_root, &candidates, prefix)
    {
        return Some(guard);
    }
    // Reuse a hidden 0700 directory in the writable same-volume vault parent instead of
    // creating visible temp folders that wake file syncers.
    if let Some(parent) = vault_root.and_then(Path::parent)
        && let Some(guard) = try_parent_hidden_staging(volume_anchor, vault_root, parent, prefix)
    {
        return Some(guard);
    }
    if allow_volume_root_fallback && let Some(vault) = vault_root {
        return try_volume_root_hidden_staging(vault, prefix);
    }
    None
}

fn ensure_private_hidden_dir(dir: &Path) -> Option<(PathBuf, bool)> {
    let mut created = false;
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return None;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o077 != 0 {
                    return None;
                }
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new().mode(0o700).create(dir).ok()?;
            }
            #[cfg(not(unix))]
            {
                fs::create_dir(dir).ok()?;
            }
            created = true;
        }
        Err(_) => return None,
    }
    let canon = fs::canonicalize(dir).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::symlink_metadata(&canon).ok()?;
        if meta.file_type().is_symlink() || !meta.is_dir() || meta.permissions().mode() & 0o077 != 0
        {
            if created {
                let _ = fs::remove_dir(&canon);
            }
            return None;
        }
    }
    Some((canon, created))
}

fn try_parent_hidden_staging(
    volume_anchor: &Path,
    vault_root: Option<&Path>,
    parent: &Path,
    prefix: &str,
) -> Option<StagingGuard> {
    let candidate = parent.join(".hortus-tmp");
    if let Some(vault) = vault_root
        && path_inside_vault(&candidate, vault)
    {
        return None;
    }
    if !same_filesystem(volume_anchor, parent) {
        return None;
    }
    let (canon, created) = ensure_private_hidden_dir(&candidate)?;
    if vault_root.is_some_and(|vault| path_inside_vault(&canon, vault))
        || !same_filesystem(volume_anchor, &canon)
    {
        if created {
            let _ = fs::remove_dir(&canon);
        }
        return None;
    }
    match tempfile::Builder::new().prefix(prefix).tempdir_in(&canon) {
        Ok(tempdir) => {
            let dir = tempdir.path().to_path_buf();
            Some(StagingGuard {
                dir,
                tempdir: Some(tempdir),
                cleanup_parent: created.then_some(canon),
            })
        }
        Err(_) => {
            if created {
                let _ = fs::remove_dir(&canon);
            }
            None
        }
    }
}

fn try_volume_root_hidden_staging(vault_root: &Path, prefix: &str) -> Option<StagingGuard> {
    #[cfg(unix)]
    {
        let vault_canon = fs::canonicalize(vault_root).ok()?;
        let staging_root = vault_canon.join(hortus_vault::note::VOLUME_ROOT_STAGING_DIR);
        let (canon, created) = ensure_private_hidden_dir(&staging_root)?;
        match tempfile::Builder::new().prefix(prefix).tempdir_in(&canon) {
            Ok(tempdir) => {
                let dir = tempdir.path().to_path_buf();
                use std::os::unix::fs::PermissionsExt;
                if fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).is_err() {
                    drop(tempdir);
                    if created {
                        let _ = fs::remove_dir(&canon);
                    }
                    return None;
                }
                Some(StagingGuard {
                    dir,
                    tempdir: Some(tempdir),
                    cleanup_parent: Some(canon),
                })
            }
            Err(_) => {
                if created {
                    let _ = fs::remove_dir(&canon);
                }
                None
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (vault_root, prefix);
        None
    }
}

pub(crate) fn choose_same_volume_temp_in(
    volume_anchor: &Path,
    vault_root: Option<&Path>,
    candidates: &[PathBuf],
    prefix: &str,
) -> Option<StagingGuard> {
    for candidate in candidates {
        // Pre-check strictly BEFORE creating any directory so vaults are never touched.
        if let Some(vault) = vault_root
            && path_inside_vault(candidate, vault)
        {
            continue;
        }
        let Ok(created_dirs) = create_missing_dirs_tracked(candidate) else {
            continue;
        };
        let Ok(canon) = fs::canonicalize(candidate) else {
            cleanup_empty_dirs(&created_dirs);
            continue;
        };
        let inside_vault = vault_root.is_some_and(|vault| path_inside_vault(&canon, vault));
        if inside_vault || !same_filesystem(volume_anchor, &canon) {
            cleanup_empty_dirs(&created_dirs);
            continue;
        }
        match tempfile::Builder::new().prefix(prefix).tempdir_in(&canon) {
            Ok(tempdir) => {
                let dir = tempdir.path().to_path_buf();
                return Some(StagingGuard {
                    dir,
                    tempdir: Some(tempdir),
                    cleanup_parent: None,
                });
            }
            Err(_) => {
                cleanup_empty_dirs(&created_dirs);
            }
        }
    }
    None
}

fn create_missing_dirs_tracked(path: &Path) -> io::Result<Vec<PathBuf>> {
    let mut missing = Vec::new();
    let mut cur = path.to_path_buf();
    while !cur.exists() {
        missing.push(cur.clone());
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent == cur {
            break;
        }
        cur = parent.to_path_buf();
    }
    let mut created = Vec::new();
    for dir in missing.into_iter().rev() {
        match fs::create_dir(&dir) {
            Ok(()) => created.push(dir),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => {
                cleanup_empty_dirs(&created);
                return Err(err);
            }
        }
    }
    Ok(created)
}

fn cleanup_empty_dirs(created: &[PathBuf]) {
    for dir in created.iter().rev() {
        let _ = fs::remove_dir(dir);
    }
}

pub(crate) fn same_filesystem(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((fs::metadata(a), fs::metadata(b)), (Ok(ma), Ok(mb)) if ma.dev() == mb.dev())
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        true
    }
}

/// Reads a regular non-symlink file bounded to `PLAIN_TEXT_MAX_BYTES` (4 MiB).
pub(crate) fn read_file_nofollow_bounded(path: &Path) -> io::Result<Vec<u8>> {
    read_file_nofollow_bounded_limit(path, PLAIN_TEXT_MAX_BYTES)
}

/// Reads a regular non-symlink file via a single `O_NOFOLLOW` descriptor bounded to `max_bytes`.
pub(crate) fn read_file_nofollow_bounded_limit(path: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
    let pre_meta = fs::symlink_metadata(path)?;
    if pre_meta.file_type().is_symlink() {
        return Err(io::Error::other("note.symlink"));
    }
    if !pre_meta.file_type().is_file() {
        return Err(io::Error::other("note.not_file"));
    }
    if pre_meta.len() > max_bytes {
        return Err(io::Error::other("vault.file_too_large"));
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(UNIX_OPEN_FLAGS);
    }
    let file = opts.open(path).map_err(|err| {
        #[cfg(unix)]
        if err.raw_os_error() == Some(UNIX_ELOOP) {
            return io::Error::other("note.symlink");
        }
        err
    })?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(io::Error::other("note.not_file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.dev() != pre_meta.dev() || meta.ino() != pre_meta.ino() {
            return Err(io::Error::other("note.symlink"));
        }
    }
    if meta.len() > max_bytes {
        return Err(io::Error::other("vault.file_too_large"));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(io::Error::other("vault.file_too_large"));
    }
    Ok(bytes)
}

pub(super) fn read_document(path: &Path) -> io::Result<(Document, Format, Option<DiskVersion>)> {
    let bytes = read_file_nofollow_bounded(path)?;
    let baseline = Some(DiskVersion::new(bytes.clone()));
    let (format, text, _) = Format::decode(&bytes);
    Ok((Document::new(&text), format, baseline))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choose_same_volume_temp_in_rejects_vault_and_cleans_up() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        let fallback = tmp.path().join("fallback");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&fallback).unwrap();
        let inside = vault.join("never-create/sub");
        let guard = choose_same_volume_temp_in(
            &vault,
            Some(&vault),
            &[inside.clone(), fallback.clone()],
            "hortus-tui-rb-",
        )
        .unwrap();
        assert!(!inside.exists() && !vault.join("never-create").exists());
        assert!(guard.dir.starts_with(fs::canonicalize(&fallback).unwrap()));
        let created = guard.dir.clone();
        drop(guard);
        assert!(!created.exists());
    }
}
