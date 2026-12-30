//! Cross-platform configuration, cache, and persistent data directory resolution.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Directories {
    pub config: PathBuf,
    pub cache: PathBuf,
    /// 不可删除的持久数据（Agent 会话与快照），不是缓存。
    pub data: PathBuf,
}

impl Directories {
    pub fn from_env() -> io::Result<Self> {
        Self::from_lookup(environment_lookup)
    }

    /// 只解析路径，不创建目录、不迁移旧版本目录。
    pub fn resolve_from_env() -> io::Result<Self> {
        Self::resolve_from_lookup(environment_lookup)
    }

    /// 注入环境查询，测试无需修改进程级环境变量。
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<PathBuf>) -> io::Result<Self> {
        let directories = Self::resolve_from_lookup(&lookup)?;
        // 空值视同未设置：launchctl setenv 留下的空字符串不能变成相对路径而阻止启动。
        let get = |key: &str| lookup(key).filter(|path| !path.as_os_str().is_empty());
        let home = get("HOME").ok_or_else(|| io::Error::other("config.home_missing"))?;
        let old_config = get(crate::LEGACY_CONFIG_ENV).or_else(|| {
            get("HORTUS_CONFIG_DIR")
                .is_none()
                .then(|| home.join(crate::LEGACY_CONFIG_REL))
        });
        let old_cache = get(crate::LEGACY_CACHE_ENV).or_else(|| {
            get("HORTUS_CACHE_DIR").is_none().then(|| {
                if cfg!(target_os = "macos") {
                    home.join(crate::LEGACY_MACOS_CACHE_REL)
                } else {
                    get("XDG_CACHE_HOME")
                        .unwrap_or_else(|| home.join(".cache"))
                        .join(crate::LEGACY_XDG_CACHE_NAME)
                }
            })
        });
        // 新覆盖目录隔离测试与个人状态；只有显式提供旧覆盖目录时才迁移它。
        if let Some(old) = old_config {
            migrate_directory(&old, &directories.config)?;
        }
        if let Some(old) = old_cache {
            migrate_directory(&old, &directories.cache)?;
        }
        Ok(directories)
    }

    pub fn resolve_from_lookup(lookup: impl Fn(&str) -> Option<PathBuf>) -> io::Result<Self> {
        let get = |key: &str| lookup(key).filter(|path| !path.as_os_str().is_empty());
        let home = get("HOME").ok_or_else(|| io::Error::other("config.home_missing"))?;
        let config = get("HORTUS_CONFIG_DIR").unwrap_or_else(|| {
            let legacy = home.join(".config/hortus");
            if cfg!(target_os = "macos") {
                legacy
            } else if let Some(xdg) = get("XDG_CONFIG_HOME") {
                let preferred = xdg.join("hortus");
                // Preserve existing configs stored in the legacy directory until migrated.
                if !preferred.join("config.toml").exists() && legacy.join("config.toml").exists() {
                    legacy
                } else {
                    preferred
                }
            } else {
                legacy
            }
        });
        let cache = get("HORTUS_CACHE_DIR").unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                home.join("Library/Caches/Hortus")
            } else {
                get("XDG_CACHE_HOME")
                    .unwrap_or_else(|| home.join(".cache"))
                    .join("hortus")
            }
        });
        // 快照与保留会话不属于可删除缓存，单独放在持久数据根。
        let data = get("HORTUS_DATA_DIR").unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                home.join("Library/Application Support/Hortus")
            } else {
                get("XDG_DATA_HOME")
                    .unwrap_or_else(|| home.join(".local/share"))
                    .join("hortus")
            }
        });
        if [&config, &cache, &data]
            .into_iter()
            .any(|path| !path.is_absolute())
        {
            return Err(io::Error::other("config.path_not_absolute"));
        }
        Ok(Self {
            config,
            cache,
            data,
        })
    }
}

fn environment_lookup(key: &str) -> Option<PathBuf> {
    if key == "HOME" {
        // 图形界面启动可能没有 HOME；由标准库回退到系统账户的主目录。
        std::env::home_dir()
    } else {
        std::env::var_os(key).map(PathBuf::from)
    }
}

fn migrate_directory(old: &Path, new: &Path) -> io::Result<()> {
    if old == new || !old.try_exists()? {
        return Ok(());
    }
    // 包括悬空符号链接在内，任何已有目标都保留，绝不合并或删除旧目录。
    match fs::symlink_metadata(new) {
        Ok(_) => {
            eprintln!(
                "Hortus：新旧目录同时存在，使用 {}，保留旧目录 {}，不合并",
                new.display(),
                old.display()
            );
            return Ok(());
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let result = (|| {
        fs::create_dir_all(
            new.parent()
                .ok_or_else(|| io::Error::other("config.path_invalid"))?,
        )?;
        fs::rename(old, new)
    })();
    match result {
        Ok(()) => {
            eprintln!("Hortus：已迁移 {} → {}", old.display(), new.display());
            Ok(())
        }
        Err(error) => {
            let message = format!(
                "Hortus：迁移 {} → {} 失败，旧目录保留：{error}",
                old.display(),
                new.display()
            );
            eprintln!("{message}");
            // 不创建空的新缓存继续启动，以免恢复稿被悄悄忽略。
            Err(io::Error::new(error.kind(), "config.migration_failed"))
        }
    }
}

/// Resolves only the persistent data root without failing on unrelated config/cache vars.
pub fn resolve_data_dir_from_env() -> io::Result<PathBuf> {
    resolve_data_dir_from_lookup(environment_lookup)
}

/// Resolves only the persistent data root using an injected env lookup.
pub fn resolve_data_dir_from_lookup(
    lookup: impl Fn(&str) -> Option<PathBuf>,
) -> io::Result<PathBuf> {
    let get = |key: &str| lookup(key).filter(|path| !path.as_os_str().is_empty());
    let data = if let Some(explicit) = get("HORTUS_DATA_DIR") {
        explicit
    } else {
        let home = get("HOME").ok_or_else(|| io::Error::other("config.home_missing"))?;
        if cfg!(target_os = "macos") {
            home.join("Library/Application Support/Hortus")
        } else {
            get("XDG_DATA_HOME")
                .unwrap_or_else(|| home.join(".local/share"))
                .join("hortus")
        }
    };
    if !data.is_absolute() {
        return Err(io::Error::other("config.path_not_absolute"));
    }
    Ok(data)
}

enum MissingComponent {
    Name(std::ffi::OsString),
    Current,
    Parent,
}

/// 规范化可能尚不存在的路径：canonicalize 最近已存在的祖先，再拼接剩余部分。
/// 符号链接祖先按真实目标判断，库内不存在的持久数据根不能借“不存在”绕过。
pub(crate) fn canonicalize_allow_missing(path: &Path) -> io::Result<PathBuf> {
    if let Ok(resolved) = fs::canonicalize(path) {
        return Ok(resolved);
    }
    let mut missing = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        match fs::canonicalize(&current) {
            Ok(mut resolved) => {
                for component in missing.iter().rev() {
                    match component {
                        MissingComponent::Name(name) => resolved.push(name),
                        MissingComponent::Current => {}
                        MissingComponent::Parent => {
                            resolved.pop();
                        }
                    }
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match current.components().next_back() {
                    Some(std::path::Component::Normal(name)) => {
                        missing.push(MissingComponent::Name(name.to_os_string()));
                    }
                    Some(std::path::Component::CurDir) => {
                        missing.push(MissingComponent::Current);
                    }
                    Some(std::path::Component::ParentDir) => {
                        missing.push(MissingComponent::Parent);
                    }
                    _ => return Err(error),
                }
                current = current.parent().ok_or(error)?.to_path_buf();
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_data_dir_ignores_invalid_unrelated_overrides() {
        let resolved = resolve_data_dir_from_lookup(|key| match key {
            "HOME" => Some(PathBuf::from("/example/home")),
            "HORTUS_CONFIG_DIR" => Some(PathBuf::from("relative/bad")),
            "HORTUS_DATA_DIR" => Some(PathBuf::from("/example/data")),
            _ => None,
        })
        .unwrap();
        assert_eq!(resolved, PathBuf::from("/example/data"));
        assert!(
            Directories::resolve_from_lookup(|key| match key {
                "HOME" => Some(PathBuf::from("/example/home")),
                "HORTUS_CONFIG_DIR" => Some(PathBuf::from("relative/bad")),
                "HORTUS_DATA_DIR" => Some(PathBuf::from("/example/data")),
                _ => None,
            })
            .is_err()
        );
    }
}
