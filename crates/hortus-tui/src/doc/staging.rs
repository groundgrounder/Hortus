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
const UNIX_OPEN_FLAGS: i32 = 0x0100 | 0x0004; // O_NOFOLLOW | O_NONBLOCK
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
const UNIX_OPEN_FLAGS: i32 = 0x8000 | 0x0800; // O_NOFOLLOW | O_NONBLOCK
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(target_arch = "aarch64")
))]
const UNIX_OPEN_FLAGS: i32 = 0x20000 | 0x0800; // O_NOFOLLOW | O_NONBLOCK
#[cfg(any(target_os = "linux", target_os = "android"))]
const UNIX_ELOOP: i32 = 40;

pub(crate) struct StagingGuard {
    pub(crate) dir: PathBuf,
    tempdir: tempfile::TempDir,
}

impl StagingGuard {
    pub(crate) fn into_tempdir(self) -> tempfile::TempDir {
        self.tempdir
    }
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
    let sub = if prefix.contains("-rb-") {
        "rollback-tmp"
    } else {
        "staging"
    };
    let mut candidates = vec![std::env::temp_dir()];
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
    if let Some(parent) = vault_root.and_then(Path::parent) {
        candidates.push(parent.to_path_buf());
    }
    choose_same_volume_temp_in(volume_anchor, vault_root, &candidates, prefix)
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
                return Some(StagingGuard { dir, tempdir });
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
    let pre_meta = fs::symlink_metadata(path)?;
    if pre_meta.file_type().is_symlink() {
        return Err(io::Error::other("note.symlink"));
    }
    if !pre_meta.file_type().is_file() {
        return Err(io::Error::other("note.not_file"));
    }
    if pre_meta.len() > PLAIN_TEXT_MAX_BYTES {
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
    if meta.len() > PLAIN_TEXT_MAX_BYTES {
        return Err(io::Error::other("vault.file_too_large"));
    }
    let mut bytes = Vec::new();
    file.take(PLAIN_TEXT_MAX_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > PLAIN_TEXT_MAX_BYTES {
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
