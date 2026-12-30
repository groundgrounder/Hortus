//! Local private `0600` API key storage shared across Hortus frontends.
//!
//! Stores a flat JSON object (`BTreeMap<String, String>`: `profile_id -> secret_key`)
//! at `<data_dir>/api-keys.json`. On Unix, the parent directory is enforced to `0700`,
//! the file to `0600`, symlinks and special files are rejected via `O_NOFOLLOW | O_CLOEXEC`,
//! updates are serialized with `.api-keys.lock` (`flock(LOCK_EX)`), and writes are
//! fsynced and atomically renamed from a sibling temp file.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
#[cfg(unix)]
use std::os::unix::io::AsRawFd;

pub const API_KEYS_FILE_NAME: &str = "api-keys.json";
const API_KEYS_LOCK_FILE_NAME: &str = ".api-keys.lock";
const MAX_KEYS_BYTES: u64 = 1024 * 1024;
const MAX_SECRET_KEY_BYTES: usize = 16 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Redacted error type that never contains secret material or absolute local paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiSecretStoreError {
    InvalidInput,
    Unavailable,
}

impl fmt::Display for ApiSecretStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput => f.write_str("api_secret.invalid_input"),
            Self::Unavailable => f.write_str("api_secret.unavailable"),
        }
    }
}

impl std::error::Error for ApiSecretStoreError {}

pub trait ApiSecretStore: Send + Sync {
    fn read_key(&self, profile_id: &str) -> Result<Option<String>, ApiSecretStoreError>;
    fn save_key(&self, profile_id: &str, key: &str) -> Result<(), ApiSecretStoreError>;
    fn delete_key(&self, profile_id: &str) -> Result<(), ApiSecretStoreError>;
    fn has_key(&self, profile_id: &str) -> bool {
        self.read_key(profile_id).ok().flatten().is_some()
    }
}

fn validate_profile_id(profile_id: &str) -> Result<&str, ApiSecretStoreError> {
    let trimmed = profile_id.trim();
    if trimmed.is_empty() || trimmed.contains(['\0', '\r', '\n']) {
        return Err(ApiSecretStoreError::InvalidInput);
    }
    Ok(trimmed)
}

fn validate_secret_key(key: &str) -> Result<&str, ApiSecretStoreError> {
    if key.contains(['\0', '\r', '\n']) {
        return Err(ApiSecretStoreError::InvalidInput);
    }
    let trimmed = key.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_SECRET_KEY_BYTES {
        return Err(ApiSecretStoreError::InvalidInput);
    }
    Ok(trimmed)
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    dev: u64,
    ino: u64,
    size: u64,
    mtime_sec: i64,
    mtime_nsec: i64,
}

#[cfg(unix)]
impl FileStamp {
    fn from_metadata(meta: &fs::Metadata) -> Self {
        Self {
            dev: meta.dev(),
            ino: meta.ino(),
            size: meta.len(),
            mtime_sec: meta.mtime(),
            mtime_nsec: meta.mtime_nsec(),
        }
    }
}

#[cfg(unix)]
struct CachedSecrets {
    stamp: FileStamp,
    entries: BTreeMap<String, String>,
}

#[cfg(unix)]
struct PrivateFileLock {
    file: File,
}

#[cfg(unix)]
impl PrivateFileLock {
    fn acquire(parent: &Path, lock_file_name: &str) -> Result<Self, ApiSecretStoreError> {
        let lock_path = parent.join(lock_file_name);
        if let Ok(meta) = fs::symlink_metadata(&lock_path)
            && !meta.file_type().is_file()
        {
            return Err(ApiSecretStoreError::Unavailable);
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&lock_path)
            .map_err(|_| ApiSecretStoreError::Unavailable)?;
        let meta = file
            .metadata()
            .map_err(|_| ApiSecretStoreError::Unavailable)?;
        if !meta.file_type().is_file() {
            return Err(ApiSecretStoreError::Unavailable);
        }
        if (meta.mode() & 0o077) != 0 {
            let _ = fchmod_file(&file, 0o600);
        }
        let fd = file.as_raw_fd();
        loop {
            // SAFETY: `fd` is a valid open descriptor owned by `file`.
            let rc = unsafe { libc::flock(fd, libc::LOCK_EX) };
            if rc == 0 {
                break;
            }
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(ApiSecretStoreError::Unavailable);
        }
        Ok(Self { file })
    }
}

#[cfg(unix)]
impl Drop for PrivateFileLock {
    fn drop(&mut self) {
        // SAFETY: `self.file` is open and holds an exclusive flock.
        unsafe {
            let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

#[cfg(unix)]
fn ensure_private_dir(parent: &Path) -> Result<File, ApiSecretStoreError> {
    match fs::symlink_metadata(parent) {
        Ok(meta) => {
            if !meta.file_type().is_dir() {
                return Err(ApiSecretStoreError::Unavailable);
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)
                .map_err(|_| ApiSecretStoreError::Unavailable)?;
        }
        Err(_) => return Err(ApiSecretStoreError::Unavailable),
    }

    let meta = fs::symlink_metadata(parent).map_err(|_| ApiSecretStoreError::Unavailable)?;
    if !meta.file_type().is_dir() {
        return Err(ApiSecretStoreError::Unavailable);
    }

    let dir_file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(parent)
        .map_err(|_| ApiSecretStoreError::Unavailable)?;

    let opened_meta = dir_file
        .metadata()
        .map_err(|_| ApiSecretStoreError::Unavailable)?;
    if !opened_meta.file_type().is_dir() {
        return Err(ApiSecretStoreError::Unavailable);
    }
    if (opened_meta.mode() & 0o777) != 0o700 {
        fchmod_file(&dir_file, 0o700)?;
    }
    Ok(dir_file)
}

#[cfg(unix)]
fn fchmod_file(file: &File, mode: libc::mode_t) -> Result<(), ApiSecretStoreError> {
    // SAFETY: `file.as_raw_fd()` is a valid open descriptor.
    let rc = unsafe { libc::fchmod(file.as_raw_fd(), mode) };
    if rc != 0 {
        return Err(ApiSecretStoreError::Unavailable);
    }
    Ok(())
}

#[cfg(unix)]
fn fsync_file(file: &File) -> Result<(), ApiSecretStoreError> {
    // SAFETY: `file.as_raw_fd()` is a valid open descriptor.
    let rc = unsafe { libc::fsync(file.as_raw_fd()) };
    if rc != 0 {
        return Err(ApiSecretStoreError::Unavailable);
    }
    Ok(())
}

/// File-backed credential store for `<data_dir>/api-keys.json`.
pub struct FileApiSecretStore {
    path: PathBuf,
    io_lock: Mutex<()>,
    #[cfg(unix)]
    cache: Mutex<Option<CachedSecrets>>,
}

impl fmt::Debug for FileApiSecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileApiSecretStore").finish_non_exhaustive()
    }
}

impl FileApiSecretStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            io_lock: Mutex::new(()),
            #[cfg(unix)]
            cache: Mutex::new(None),
        }
    }

    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self::new(data_dir.join(API_KEYS_FILE_NAME))
    }

    fn parent_dir(&self) -> Result<&Path, ApiSecretStoreError> {
        self.path.parent().ok_or(ApiSecretStoreError::Unavailable)
    }

    fn verify_existing_parent_for_read(&self) -> Result<bool, ApiSecretStoreError> {
        let parent = self.parent_dir()?;
        match fs::symlink_metadata(parent) {
            Ok(meta) => {
                if !meta.file_type().is_dir() {
                    return Err(ApiSecretStoreError::Unavailable);
                }
                Ok(true)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(_) => Err(ApiSecretStoreError::Unavailable),
        }
    }

    fn verify_target_if_exists(&self) -> Result<bool, ApiSecretStoreError> {
        match fs::symlink_metadata(&self.path) {
            Ok(meta) => {
                if !meta.file_type().is_file() {
                    return Err(ApiSecretStoreError::Unavailable);
                }
                Ok(true)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(_) => Err(ApiSecretStoreError::Unavailable),
        }
    }

    #[cfg(unix)]
    fn load_entries_snapshot(
        &self,
        parent_already_verified: bool,
    ) -> Result<BTreeMap<String, String>, ApiSecretStoreError> {
        if !parent_already_verified && !self.verify_existing_parent_for_read()? {
            *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return Ok(BTreeMap::new());
        }

        if !self.verify_target_if_exists()? {
            *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return Ok(BTreeMap::new());
        }

        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(&self.path)
            .map_err(|_| ApiSecretStoreError::Unavailable)?;

        let meta = file
            .metadata()
            .map_err(|_| ApiSecretStoreError::Unavailable)?;
        if !meta.file_type().is_file() {
            return Err(ApiSecretStoreError::Unavailable);
        }
        if (meta.mode() & 0o077) != 0 {
            let _ = fchmod_file(&file, 0o600);
        }
        let stamp = FileStamp::from_metadata(&meta);
        {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = cache.as_ref()
                && cached.stamp == stamp
            {
                return Ok(cached.entries.clone());
            }
        }

        let mut raw = Vec::new();
        file.take(MAX_KEYS_BYTES.saturating_add(1))
            .read_to_end(&mut raw)
            .map_err(|_| ApiSecretStoreError::Unavailable)?;
        if raw.len() as u64 > MAX_KEYS_BYTES {
            return Err(ApiSecretStoreError::Unavailable);
        }

        let entries: BTreeMap<String, String> =
            serde_json::from_slice(&raw).map_err(|_| ApiSecretStoreError::Unavailable)?;
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(CachedSecrets {
            stamp,
            entries: entries.clone(),
        });
        Ok(entries)
    }

    #[cfg(unix)]
    fn write_entries_locked(
        &self,
        dir_file: &File,
        entries: BTreeMap<String, String>,
    ) -> Result<(), ApiSecretStoreError> {
        let _ = self.verify_target_if_exists()?;
        let parent = self.parent_dir()?;

        let payload = serde_json::to_vec(&entries).map_err(|_| ApiSecretStoreError::Unavailable)?;
        if payload.len() as u64 > MAX_KEYS_BYTES {
            return Err(ApiSecretStoreError::InvalidInput);
        }

        let tmp_name = format!(
            ".api-keys.tmp.{}.{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let tmp_path = parent.join(tmp_name);

        let mut tmp_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&tmp_path)
            .map_err(|_| ApiSecretStoreError::Unavailable)?;

        let write_res = (|| -> Result<(), ApiSecretStoreError> {
            fchmod_file(&tmp_file, 0o600)?;
            tmp_file
                .write_all(&payload)
                .map_err(|_| ApiSecretStoreError::Unavailable)?;
            tmp_file
                .sync_all()
                .map_err(|_| ApiSecretStoreError::Unavailable)?;
            Ok(())
        })();
        drop(tmp_file);

        if let Err(err) = write_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }

        if let Err(err) = self.verify_target_if_exists() {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }

        if fs::rename(&tmp_path, &self.path).is_err() {
            let _ = fs::remove_file(&tmp_path);
            return Err(ApiSecretStoreError::Unavailable);
        }

        let _ = fsync_file(dir_file);

        let updated_cache = fs::symlink_metadata(&self.path)
            .ok()
            .map(|meta| CachedSecrets {
                stamp: FileStamp::from_metadata(&meta),
                entries,
            });
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = updated_cache;
        Ok(())
    }

    #[cfg(not(unix))]
    fn load_entries_snapshot(
        &self,
        parent_already_verified: bool,
    ) -> Result<BTreeMap<String, String>, ApiSecretStoreError> {
        if !parent_already_verified && !self.verify_existing_parent_for_read()? {
            return Ok(BTreeMap::new());
        }
        if !self.verify_target_if_exists()? {
            return Ok(BTreeMap::new());
        }
        let file = File::open(&self.path).map_err(|_| ApiSecretStoreError::Unavailable)?;
        let mut raw = Vec::new();
        file.take(MAX_KEYS_BYTES.saturating_add(1))
            .read_to_end(&mut raw)
            .map_err(|_| ApiSecretStoreError::Unavailable)?;
        if raw.len() as u64 > MAX_KEYS_BYTES {
            return Err(ApiSecretStoreError::Unavailable);
        }
        serde_json::from_slice(&raw).map_err(|_| ApiSecretStoreError::Unavailable)
    }

    #[cfg(not(unix))]
    fn write_entries_locked(
        &self,
        entries: BTreeMap<String, String>,
    ) -> Result<(), ApiSecretStoreError> {
        let _ = self.verify_target_if_exists()?;
        let parent = self.parent_dir()?;
        fs::create_dir_all(parent).map_err(|_| ApiSecretStoreError::Unavailable)?;
        let payload = serde_json::to_vec(&entries).map_err(|_| ApiSecretStoreError::Unavailable)?;
        if payload.len() as u64 > MAX_KEYS_BYTES {
            return Err(ApiSecretStoreError::InvalidInput);
        }
        let tmp_name = format!(
            ".api-keys.tmp.{}.{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let tmp_path = parent.join(tmp_name);
        let mut tmp_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|_| ApiSecretStoreError::Unavailable)?;
        let write_res = tmp_file
            .write_all(&payload)
            .and_then(|()| tmp_file.sync_all())
            .map_err(|_| ApiSecretStoreError::Unavailable);
        drop(tmp_file);
        if let Err(err) = write_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        if fs::rename(&tmp_path, &self.path).is_err() {
            let _ = fs::remove_file(&tmp_path);
            return Err(ApiSecretStoreError::Unavailable);
        }
        Ok(())
    }
}

impl ApiSecretStore for FileApiSecretStore {
    fn read_key(&self, profile_id: &str) -> Result<Option<String>, ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let entries = self.load_entries_snapshot(false)?;
        Ok(entries.get(id).cloned())
    }

    fn save_key(&self, profile_id: &str, key: &str) -> Result<(), ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let secret = validate_secret_key(key)?;
        let _io = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(unix)]
        {
            let dir_file = ensure_private_dir(self.parent_dir()?)?;
            let _flock = PrivateFileLock::acquire(self.parent_dir()?, API_KEYS_LOCK_FILE_NAME)?;
            let mut entries = self.load_entries_snapshot(true)?;
            entries.insert(id.to_string(), secret.to_string());
            self.write_entries_locked(&dir_file, entries)
        }
        #[cfg(not(unix))]
        {
            let mut entries = self.load_entries_snapshot(false)?;
            entries.insert(id.to_string(), secret.to_string());
            self.write_entries_locked(entries)
        }
    }

    fn delete_key(&self, profile_id: &str) -> Result<(), ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let _io = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !self.verify_existing_parent_for_read()? {
            #[cfg(unix)]
            {
                *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            return Ok(());
        }
        if !self.verify_target_if_exists()? {
            #[cfg(unix)]
            {
                *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            return Ok(());
        }
        #[cfg(unix)]
        {
            let dir_file = ensure_private_dir(self.parent_dir()?)?;
            let _flock = PrivateFileLock::acquire(self.parent_dir()?, API_KEYS_LOCK_FILE_NAME)?;
            let mut entries = self.load_entries_snapshot(true)?;
            if entries.remove(id).is_none() {
                return Ok(());
            }
            self.write_entries_locked(&dir_file, entries)
        }
        #[cfg(not(unix))]
        {
            let mut entries = self.load_entries_snapshot(true)?;
            if entries.remove(id).is_none() {
                return Ok(());
            }
            self.write_entries_locked(entries)
        }
    }
}

#[derive(Default)]
struct InMemoryState {
    entries: BTreeMap<String, String>,
    read_count: usize,
    fail_reads: bool,
    fail_writes: bool,
    fail_deletes: bool,
}

/// In-memory credential store for isolated tests and fault injection.
pub struct InMemoryApiSecretStore {
    state: Mutex<InMemoryState>,
}

impl fmt::Debug for InMemoryApiSecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemoryApiSecretStore")
            .finish_non_exhaustive()
    }
}

impl Default for InMemoryApiSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryApiSecretStore {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(InMemoryState::default()),
        }
    }

    pub fn with_entries(entries: BTreeMap<String, String>) -> Self {
        Self {
            state: Mutex::new(InMemoryState {
                entries,
                ..InMemoryState::default()
            }),
        }
    }

    pub fn read_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .read_count
    }

    pub fn set_fail_reads(&self, fail: bool) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .fail_reads = fail;
    }

    pub fn set_fail_writes(&self, fail: bool) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .fail_writes = fail;
    }

    pub fn set_fail_deletes(&self, fail: bool) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .fail_deletes = fail;
    }
}

impl ApiSecretStore for InMemoryApiSecretStore {
    fn read_key(&self, profile_id: &str) -> Result<Option<String>, ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.read_count += 1;
        if st.fail_reads {
            return Err(ApiSecretStoreError::Unavailable);
        }
        Ok(st.entries.get(id).cloned())
    }

    fn save_key(&self, profile_id: &str, key: &str) -> Result<(), ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let secret = validate_secret_key(key)?;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.fail_writes {
            return Err(ApiSecretStoreError::Unavailable);
        }
        st.entries.insert(id.to_string(), secret.to_string());
        Ok(())
    }

    fn delete_key(&self, profile_id: &str) -> Result<(), ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.fail_deletes {
            return Err(ApiSecretStoreError::Unavailable);
        }
        st.entries.remove(id);
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn file_store_enforces_modes_round_trips_and_rejects_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("private");
        let path = data_dir.join(API_KEYS_FILE_NAME);
        let store = FileApiSecretStore::new(path.clone());

        assert_eq!(store.read_key("anthropic").unwrap(), None);
        assert!(!store.has_key("anthropic"));
        assert!(!data_dir.exists());

        store.save_key("anthropic", "sk-test-alpha-1234").unwrap();
        store.save_key("openai", "sk-test-beta-5678").unwrap();
        let dir_mode = fs::symlink_metadata(&data_dir)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let file_mode = fs::symlink_metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);

        let reloaded = FileApiSecretStore::new(path.clone());
        assert_eq!(
            reloaded.read_key("anthropic").unwrap().as_deref(),
            Some("sk-test-alpha-1234")
        );
        assert_eq!(
            reloaded.read_key("openai").unwrap().as_deref(),
            Some("sk-test-beta-5678")
        );

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            reloaded.read_key("openai").unwrap().as_deref(),
            Some("sk-test-beta-5678")
        );
        assert_eq!(
            fs::symlink_metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        reloaded.delete_key("anthropic").unwrap();
        assert_eq!(reloaded.read_key("anthropic").unwrap(), None);
        assert_eq!(
            reloaded.read_key("openai").unwrap().as_deref(),
            Some("sk-test-beta-5678")
        );
        reloaded.delete_key("missing").unwrap();

        fs::write(&path, "{broken").unwrap();
        let err = FileApiSecretStore::new(path.clone())
            .read_key("openai")
            .unwrap_err();
        let rendered = format!("{err:?} {err}");
        assert!(!rendered.contains("sk-test-beta-5678"));
        assert!(!rendered.contains(&path.to_string_lossy().to_string()));

        // Reject symlink file target on read, save, and delete without modifying target.
        let real_target = tmp.path().join("target.json");
        fs::write(&real_target, "{\"kept\":\"yes\"}").unwrap();
        let sym_path = data_dir.join("sym-keys.json");
        symlink(&real_target, &sym_path).unwrap();
        let sym_store = FileApiSecretStore::new(sym_path);
        assert_eq!(
            sym_store.read_key("kept"),
            Err(ApiSecretStoreError::Unavailable)
        );
        assert_eq!(
            sym_store.save_key("kept", "sk-override"),
            Err(ApiSecretStoreError::Unavailable)
        );
        assert_eq!(
            sym_store.delete_key("kept"),
            Err(ApiSecretStoreError::Unavailable)
        );
        assert_eq!(
            fs::read_to_string(&real_target).unwrap(),
            "{\"kept\":\"yes\"}"
        );

        // Reject symlink parent directory on read, save, and delete.
        let sym_parent = tmp.path().join("sym-parent");
        symlink(&data_dir, &sym_parent).unwrap();
        let sym_parent_store = FileApiSecretStore::new(sym_parent.join(API_KEYS_FILE_NAME));
        assert_eq!(
            sym_parent_store.read_key("openai"),
            Err(ApiSecretStoreError::Unavailable)
        );
        assert_eq!(
            sym_parent_store.save_key("openai", "sk-bad"),
            Err(ApiSecretStoreError::Unavailable)
        );
        assert_eq!(
            sym_parent_store.delete_key("openai"),
            Err(ApiSecretStoreError::Unavailable)
        );
    }

    #[test]
    fn in_memory_store_supports_fault_injection() {
        let mem = InMemoryApiSecretStore::new();
        mem.save_key("p1", "sk-mem-1").unwrap();
        assert_eq!(mem.read_key("p1").unwrap().as_deref(), Some("sk-mem-1"));
        assert_eq!(mem.read_count(), 1);
        mem.set_fail_reads(true);
        assert_eq!(mem.read_key("p1"), Err(ApiSecretStoreError::Unavailable));
        mem.set_fail_reads(false);
        mem.set_fail_writes(true);
        assert_eq!(
            mem.save_key("p1", "sk-mem-2"),
            Err(ApiSecretStoreError::Unavailable)
        );
        mem.set_fail_writes(false);
        mem.set_fail_deletes(true);
        assert_eq!(mem.delete_key("p1"), Err(ApiSecretStoreError::Unavailable));
        mem.set_fail_deletes(false);
        mem.delete_key("p1").unwrap();
        assert_eq!(mem.read_key("p1").unwrap(), None);
    }
}
