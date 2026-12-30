//! Atomic file replacement, advisory locking, and TOML document editing helpers.

use crate::api_agent;
use crate::sha256;
use crate::{DEFAULT_CONFIG, Store};
use serde::Serialize;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) fn set_value(table: &mut dyn toml_edit::TableLike, key: &str, value: toml_edit::Value) {
    let mut value = value;
    // 沿用旧值的空白与行尾注释；只替换值本身。原位替换保留键前缀里的独立注释。
    if let Some(item) = table.get_mut(key) {
        if let Some(old) = item.as_value() {
            *value.decor_mut() = old.decor().clone();
        }
        *item = toml_edit::Item::Value(value);
    } else {
        table.insert(key, toml_edit::Item::Value(value));
    }
}

// toml_edit 把文件头和独立注释附在后一个键上。删除字体时把注释移交给相邻键。
pub(crate) fn remove_font(document: &mut toml_edit::DocumentMut, key: &str) {
    let Some((name, item)) = document.get_key_value(key) else {
        return;
    };
    let prefix = name
        .leaf_decor()
        .prefix()
        .and_then(|s| s.as_str())
        .unwrap_or_default();
    let suffix = item
        .as_value()
        .and_then(|v| v.decor().suffix())
        .and_then(|s| s.as_str())
        .unwrap_or_default();
    let mut comments = prefix.trim_end_matches([' ', '\t']).to_owned();
    if suffix.contains('#') {
        comments.push_str(suffix.trim_start());
        comments.push('\n');
    }
    let next = document
        .iter()
        .skip_while(|(k, _)| *k != key)
        .skip(1)
        .find(|(_, v)| v.is_value())
        .map(|(k, _)| k.to_owned());
    document.remove(key);
    if !comments.contains('#') {
        return;
    }
    if let Some(mut name) = next.as_deref().and_then(|k| document.key_mut(k)) {
        let decor = name.leaf_decor_mut();
        comments.push_str(decor.prefix().and_then(|s| s.as_str()).unwrap_or_default());
        decor.set_prefix(comments);
    } else {
        comments.push_str(document.trailing().as_str().unwrap_or_default());
        document.set_trailing(comments);
    }
}

pub(crate) fn set_array(table: &mut toml_edit::Table, key: &str, values: &[String]) {
    if table
        .get(key)
        .and_then(toml_edit::Item::as_array)
        .is_some_and(|array| {
            array
                .iter()
                .map(toml_edit::Value::as_str)
                .eq(values.iter().map(|value| Some(value.as_str())))
        })
    {
        return;
    }
    let mut array = toml_edit::Array::new();
    for value in values {
        array.push(value.as_str());
    }
    set_value(table, key, toml_edit::Value::Array(array));
}

pub(crate) fn read_toml<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    toml_edit::de::from_str(&fs::read_to_string(path)?).map_err(io::Error::other)
}

pub(crate) fn config_write_guard() -> std::sync::MutexGuard<'static, ()> {
    static WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WRITES.lock().unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn session_write_guard() -> std::sync::MutexGuard<'static, ()> {
    static WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WRITES.lock().unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn acquire_file_lock(directory: &Path, name: &str) -> io::Result<fs::File> {
    fs::create_dir_all(directory)?;
    let path = directory.join(name);
    let mut options = fs::OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    #[cfg(target_os = "android")]
    {
        use std::os::fd::AsRawFd;
        loop {
            // The borrowed File keeps the descriptor open for the call.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Ok(file);
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        file.lock()?;
        Ok(file)
    }
}

pub(crate) fn write_toml(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let text = toml_edit::ser::to_string_pretty(value).map_err(io::Error::other)?;
    atomic_write(path, text.as_bytes())
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            let resolved = fs::canonicalize(path)?;
            if fs::metadata(&resolved)?.permissions().readonly() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "config.symlink_target_readonly",
                ));
            }
            // Write atomically in the symlink target's directory so NixOS/Home Manager links survive.
            resolved
        }
        Ok(_) | Err(_) => path.to_path_buf(),
    };
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("config.path_invalid"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist(&target).map_err(io::Error::other)?;
    let _ = fs::File::open(parent).and_then(|file| file.sync_all());
    Ok(())
}

pub(crate) const RETAINED_LAUNCH_GUIDES: usize = 32;
const RECENT_LAUNCH_GUIDE_AGE: Duration = Duration::from_secs(5 * 60);

pub(crate) fn write_launch_guide(directory: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    static NEXT_GUIDE: AtomicU64 = AtomicU64::new(0);
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temporary
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o444))?;
    }
    #[cfg(not(unix))]
    {
        let mut perms = temporary.as_file().metadata()?.permissions();
        perms.set_readonly(true);
        temporary.as_file().set_permissions(perms)?;
    }
    temporary.as_file().sync_all()?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id();
    let sequence = NEXT_GUIDE.fetch_add(1, Ordering::Relaxed);
    let path = directory.join(format!("guide-{nanos}-{pid}-{sequence}.md"));
    temporary
        .persist_noclobber(&path)
        .map_err(io::Error::other)?;
    #[cfg(unix)]
    fs::File::open(directory)?.sync_all()?;
    Ok(path)
}

pub(crate) fn prune_launch_guides(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut guides: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            if !name.starts_with("guide-") || !name.ends_with(".md") {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            if !metadata.is_file() || !metadata.permissions().readonly() {
                return None;
            }
            Some((metadata.modified().ok()?, entry.path()))
        })
        .collect();
    guides.sort_unstable_by(|a, b| b.cmp(a));
    let now = SystemTime::now();
    for (modified, path) in guides.into_iter().skip(RETAINED_LAUNCH_GUIDES) {
        // 并发准备或稍后才启动的进程仍可能需要最近发布的指南。
        if now
            .duration_since(modified)
            .is_ok_and(|age| age >= RECENT_LAUNCH_GUIDE_AGE)
        {
            #[cfg(not(unix))]
            if let Ok(metadata) = fs::symlink_metadata(&path)
                && metadata.is_file()
            {
                let mut permissions = metadata.permissions();
                permissions.set_readonly(false);
                let _ = fs::set_permissions(&path, permissions);
            }
            let _ = fs::remove_file(path);
        }
    }
}

impl Store {
    /// Holds the process + advisory file lock, loads `config.toml`, optionally checks an
    /// optimistic digest, runs `mutate`, strips any stray `api_key`, and atomically writes.
    pub(crate) fn mutate_config_document<T>(
        &self,
        create_if_missing: bool,
        expected_digest: Option<&str>,
        mutate: impl FnOnce(&mut toml_edit::DocumentMut, &str) -> io::Result<T>,
    ) -> io::Result<(T, String, String)> {
        let _guard = config_write_guard();
        let _flock = acquire_file_lock(&self.directories.config, ".config.lock")?;
        let path = self.config_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if create_if_missing && err.kind() == io::ErrorKind::NotFound => {
                DEFAULT_CONFIG.as_bytes().to_vec()
            }
            Err(err) => return Err(err),
        };
        let before_digest = sha256::digest(&bytes);
        if let Some(expected) = expected_digest
            && expected != before_digest
        {
            return Err(io::Error::other("config.externally_modified"));
        }
        let text = String::from_utf8(bytes).map_err(|_| io::Error::other("config.invalid_utf8"))?;
        let mut document = text
            .parse::<toml_edit::DocumentMut>()
            .map_err(|_| io::Error::other("config.invalid_toml"))?;
        let result = mutate(&mut document, &before_digest)?;
        api_agent::strip_api_keys(&mut document);
        let updated = document.to_string();
        let after_digest = sha256::digest(updated.as_bytes());
        atomic_write(&path, updated.as_bytes())?;
        Ok((result, before_digest, after_digest))
    }
}
