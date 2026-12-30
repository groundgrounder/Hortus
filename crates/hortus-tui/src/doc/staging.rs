// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Same-volume out-of-vault staging directory selection and document reading helpers.

use hortus_document::Document;
use hortus_vault::note::{DiskVersion, Format};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(super) struct StagingGuard {
    pub(super) dir: PathBuf,
    _tempdir: Option<tempfile::TempDir>,
}

pub(super) fn choose_same_volume_staging(
    target: &Path,
    vault_root: Option<&Path>,
) -> Option<StagingGuard> {
    let parent = target.parent()?;
    let vault_canon = vault_root.and_then(|r| fs::canonicalize(r).ok());
    let mut candidates = vec![std::env::temp_dir()];
    if let Some(dir) = std::env::var_os("HORTUS_CACHE_DIR").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(dir).join("staging"));
    }
    if let Some(home) = std::env::home_dir() {
        if cfg!(target_os = "macos") {
            candidates.push(home.join("Library/Caches/Hortus/staging"));
        } else {
            let xdg = std::env::var_os("XDG_CACHE_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".cache"));
            candidates.push(xdg.join("hortus/staging"));
        }
    }

    for candidate in candidates {
        let existed = candidate.exists();
        if !existed && fs::create_dir_all(&candidate).is_err() {
            continue;
        }
        let Ok(canon) = fs::canonicalize(&candidate) else {
            if !existed {
                let _ = fs::remove_dir_all(&candidate);
            }
            continue;
        };
        let inside_vault = vault_canon
            .as_ref()
            .is_some_and(|root| canon.starts_with(root));
        if inside_vault || !same_filesystem(parent, &canon) {
            if !existed {
                let _ = fs::remove_dir_all(&candidate);
            }
            continue;
        }
        if let Ok(td) = tempfile::Builder::new()
            .prefix("hortus-tui-stage-")
            .tempdir_in(&canon)
        {
            return Some(StagingGuard {
                dir: td.path().to_path_buf(),
                _tempdir: Some(td),
            });
        }
    }
    None
}

fn same_filesystem(a: &Path, b: &Path) -> bool {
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

pub(super) fn read_document(path: &Path) -> io::Result<(Document, Format, Option<DiskVersion>)> {
    let bytes = fs::read(path)?;
    let baseline = Some(DiskVersion::new(bytes.clone()));
    let (format, text, _) = Format::decode(&bytes);
    Ok((Document::new(&text), format, baseline))
}
