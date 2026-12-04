// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 文件树操作辅助：设备检测、跨库安全目录选取、路径归属判定与错误信息摘要。

use std::path::{Path, PathBuf};

/// 仅计算编辑临时目录的默认候选路径（不创建目录，避免在知识库根路径已知前误向库内建目录）。
pub fn default_edit_temp_candidate() -> PathBuf {
    std::env::var_os("HORTUS_CACHE_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("edit-tmp")
}

/// 将路径解析到真实规范祖先，并拼接尚未创建的规范化尾段（展开符号链接，防指入笔记库）。
fn resolve_real_path_inner(path: &Path, depth: u8) -> Option<PathBuf> {
    if depth > 16 || path.as_os_str().is_empty() {
        return None;
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    if let Ok(canon) = std::fs::canonicalize(&abs) {
        return Some(canon);
    }
    let mut cur = abs.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(meta) = std::fs::symlink_metadata(cur) {
            if meta.file_type().is_symlink() {
                let target = std::fs::read_link(cur).ok()?;
                let next_base = if target.is_absolute() {
                    target
                } else {
                    cur.parent()?.join(target)
                };
                let mut rebuilt = resolve_real_path_inner(&next_base, depth + 1)?;
                for comp in tail.into_iter().rev() {
                    rebuilt = append_lexical_component(rebuilt, &comp)?;
                }
                return Some(rebuilt);
            }
            let mut base = std::fs::canonicalize(cur).ok()?;
            for comp in tail.into_iter().rev() {
                base = append_lexical_component(base, &comp)?;
            }
            return Some(base);
        }
        let name = cur.file_name()?;
        tail.push(name.to_os_string());
        cur = cur.parent()?;
    }
}

fn append_lexical_component(mut base: PathBuf, comp: &std::ffi::OsStr) -> Option<PathBuf> {
    if comp == "." {
        return Some(base);
    }
    if comp == ".." {
        if !base.pop() {
            return None;
        }
        return Some(base);
    }
    base.push(comp);
    Some(base)
}

/// 判断候选路径（含尚未创建的子路径与符号链接）是否落入或指向知识库根目录内部。
pub fn path_is_within_vault(candidate: &Path, vault_root: &Path) -> bool {
    if candidate.as_os_str().is_empty() {
        return true;
    }
    if candidate.starts_with(vault_root) {
        return true;
    }
    let Some(real_root) = resolve_real_path_inner(vault_root, 0) else {
        return true;
    };
    let Some(real_cand) = resolve_real_path_inner(candidate, 0) else {
        return true;
    };
    real_cand.starts_with(&real_root)
}

/// 知识库根目录已知后，解析并创建严格位于笔记库之外的编辑临时目录。
pub fn prepare_edit_temp_dir_for_vault(vault_root: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(env_cache) = std::env::var_os("HORTUS_CACHE_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        candidates.push(env_cache.join("edit-tmp"));
    }
    candidates.push(std::env::temp_dir().join("edit-tmp"));
    candidates.push(std::env::temp_dir());
    if let Some(grand) = vault_root.parent() {
        candidates.push(grand.join(".hortus-save"));
    }
    for candidate in candidates {
        if path_is_within_vault(&candidate, vault_root) {
            continue;
        }
        if !candidate.is_dir() && std::fs::create_dir_all(&candidate).is_err() {
            continue;
        }
        if !path_is_within_vault(&candidate, vault_root) && candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

pub fn device_of(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok().map(|meta| meta.dev())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

pub fn resolve_save_temp(
    temp_dir: &Path,
    vault_root: &str,
    rel: &str,
) -> Result<(PathBuf, bool), String> {
    let root = Path::new(vault_root);
    let note_abs = root.join(rel);
    let parent = note_abs.parent().unwrap_or(root);
    let parent_device = device_of(parent);
    let mut candidates = Vec::new();
    if !temp_dir.as_os_str().is_empty() {
        candidates.push(temp_dir.to_path_buf());
    }
    candidates.push(std::env::temp_dir());
    if let Some(grand) = root.parent() {
        candidates.push(grand.join(".hortus-save"));
    }
    let mut first_safe_cross_vol: Option<PathBuf> = None;
    for candidate in candidates {
        if path_is_within_vault(&candidate, root) {
            continue;
        }
        if !candidate.is_dir() && std::fs::create_dir_all(&candidate).is_err() {
            continue;
        }
        if path_is_within_vault(&candidate, root) || !candidate.is_dir() {
            continue;
        }
        if parent_device.is_none() || device_of(&candidate) == parent_device {
            return Ok((candidate, true));
        }
        if first_safe_cross_vol.is_none() {
            first_safe_cross_vol = Some(candidate);
        }
    }
    if let Some(safe) = first_safe_cross_vol {
        return Ok((safe, false));
    }
    Err("save.no_safe_temp_dir".to_string())
}

pub fn save_temp_for(temp_dir: &Path, vault_root: &str, rel: &str) -> Result<PathBuf, String> {
    resolve_save_temp(temp_dir, vault_root, rel).map(|(p, _)| p)
}

/// 错误提示只保留简短原因，避免长路径/英文 io 错误把通知条撑宽。
pub fn short_error(prefix: &str, error: &str) -> String {
    let sep = if crate::i18n::current_lang() == crate::i18n::Lang::ZhHans {
        "："
    } else {
        ": "
    };
    let reason: String = error.chars().take(32).collect();
    if error.chars().count() > 32 {
        format!("{prefix}{sep}{reason}…")
    } else {
        format!("{prefix}{sep}{reason}")
    }
}

#[cfg(feature = "automation")]
pub fn count_dir_files(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    names
}

pub fn remap_renamed_prefix(path: &str, old_prefix: &str, new_prefix: &str) -> String {
    if path == old_prefix {
        new_prefix.to_string()
    } else if let Some(suffix) = path.strip_prefix(&format!("{old_prefix}/")) {
        format!("{new_prefix}/{suffix}")
    } else {
        path.to_string()
    }
}

pub fn collect_note_relpaths(vault_root: &Path, rel_dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    let start_abs = vault_root.join(rel_dir);
    let mut stack = vec![(start_abs, rel_dir.to_string())];
    while let Some((abs, rel)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&abs) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let child_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if ft.is_dir() {
                stack.push((entry.path(), child_rel));
            } else if ft.is_file() && crate::core::model::is_note_file_name(&name) {
                out.push(child_rel);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn l17b_f11_edit_temp_dir_deferred_and_rejects_vault_paths_symlinks_and_tmpdir() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let old_cache = std::env::var_os("HORTUS_CACHE_DIR");
        let old_tmp = std::env::var_os("TMPDIR");

        let outer = tempfile::tempdir().unwrap();
        let vault_root = outer.path().join("vault");
        std::fs::create_dir_all(&vault_root).unwrap();

        // 1. HORTUS_CACHE_DIR 指向笔记库内时，default_edit_temp_candidate 不创建目录
        unsafe {
            std::env::set_var("HORTUS_CACHE_DIR", &vault_root);
        }
        let cand = default_edit_temp_candidate();
        assert_eq!(cand, vault_root.join("edit-tmp"));
        assert!(
            !vault_root.join("edit-tmp").exists(),
            "WindowState 构造期不得在笔记库内提前创建 edit-tmp"
        );
        assert!(path_is_within_vault(&cand, &vault_root));

        // 2. 符号链接指入笔记库（包括尚未创建的 edit-tmp 子路径）必须被识别并拒绝
        #[cfg(unix)]
        {
            let link_to_vault = outer.path().join("cache-link");
            std::os::unix::fs::symlink(&vault_root, &link_to_vault).unwrap();
            let symlinked_cand = link_to_vault.join("edit-tmp");
            assert!(
                path_is_within_vault(&symlinked_cand, &vault_root),
                "指入笔记库的符号链接必须被拦截"
            );
            unsafe {
                std::env::set_var("HORTUS_CACHE_DIR", &link_to_vault);
            }
            let safe = prepare_edit_temp_dir_for_vault(&vault_root)
                .expect("存在库外系统临时目录时应回退到库外安全目录");
            assert!(!path_is_within_vault(&safe, &vault_root));
            assert!(
                !vault_root.join("edit-tmp").exists(),
                "symlink 指向笔记库时绝不得在库内建 edit-tmp"
            );
        }

        // 3. TMPDIR、HORTUS_CACHE_DIR 全部指入笔记库，且父目录只读无法建 .hortus-save 时，必须返回 Err
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro_parent = outer.path().join("ro-parent");
            let ro_vault = ro_parent.join("vault");
            let in_vault_tmp = ro_vault.join("tmp-inside");
            std::fs::create_dir_all(&in_vault_tmp).unwrap();
            let orig_mode = std::fs::metadata(&ro_parent).unwrap().permissions();
            std::fs::set_permissions(&ro_parent, std::fs::Permissions::from_mode(0o555)).unwrap();

            unsafe {
                std::env::set_var("HORTUS_CACHE_DIR", &in_vault_tmp);
                std::env::set_var("TMPDIR", &in_vault_tmp);
            }
            let res = resolve_save_temp(
                &in_vault_tmp.join("edit-tmp"),
                ro_vault.to_str().unwrap(),
                "note.md",
            );
            // 先恢复权限以便 tempdir 清理
            std::fs::set_permissions(&ro_parent, orig_mode).unwrap();
            if unsafe { libc::geteuid() } != 0 {
                assert!(
                    res.is_err(),
                    "全部候选路径均落入库内时必须拒绝写入并返回错误: got {res:?}"
                );
            }
            assert!(
                !in_vault_tmp.join("edit-tmp").exists(),
                "不得在库内 TMPDIR/HORTUS_CACHE_DIR 创建 edit-tmp"
            );
        }

        // 恢复环境变量
        unsafe {
            match old_cache {
                Some(v) => std::env::set_var("HORTUS_CACHE_DIR", v),
                None => std::env::remove_var("HORTUS_CACHE_DIR"),
            }
            match old_tmp {
                Some(v) => std::env::set_var("TMPDIR", v),
                None => std::env::remove_var("TMPDIR"),
            }
        }
        eprintln!(
            "PASS [non-skipped]: l17b_f11_edit_temp_dir_deferred_and_rejects_vault_paths_symlinks_and_tmpdir"
        );
    }
}
