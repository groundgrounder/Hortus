// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 本机私有 `0600` API Key 存储与非敏感共享模型目录缓存。

use hortus_ffi::WorkspaceCore;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
#[cfg(test)]
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::UNIX_EPOCH;

const API_KEYS_FILE_NAME: &str = "api-keys.json";
const API_KEYS_LOCK_FILE_NAME: &str = ".api-keys.lock";
const API_MODELS_FILE_NAME: &str = "api-models.json";
const API_MODELS_LOCK_FILE_NAME: &str = ".api-models.lock";
const MAX_KEYS_BYTES: u64 = 1024 * 1024;
const MAX_SECRET_KEY_BYTES: usize = 16 * 1024;
const MAX_MODELS_BYTES: u64 = 2 * 1024 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static PENDING_MODELS_WRITES: AtomicUsize = AtomicUsize::new(0);

pub fn api_models_write_pending() -> bool {
    PENDING_MODELS_WRITES.load(Ordering::Acquire) > 0
}

/// 脱敏错误类型：不含任何明文密钥或本机绝对路径。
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
    #[cfg_attr(not(test), allow(dead_code))]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    dev: u64,
    ino: u64,
    size: u64,
    mtime_sec: i64,
    mtime_nsec: i64,
}

impl FileStamp {
    fn from_stat(st: &libc::stat) -> Self {
        Self {
            dev: st.st_dev,
            ino: st.st_ino,
            size: st.st_size.max(0) as u64,
            mtime_sec: st.st_mtime,
            mtime_nsec: st.st_mtime_nsec,
        }
    }

    fn from_metadata(meta: &fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            dev: meta.dev(),
            ino: meta.ino(),
            size: meta.len(),
            mtime_sec: meta.mtime(),
            mtime_nsec: meta.mtime_nsec(),
        }
    }
}

struct CachedSecrets {
    stamp: FileStamp,
    entries: BTreeMap<String, String>,
}

struct PrivateFileLock {
    file: File,
}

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
        let st = fstat_file(&file)?;
        if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
            return Err(ApiSecretStoreError::Unavailable);
        }
        if (st.st_mode & 0o077) != 0 {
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

impl Drop for PrivateFileLock {
    fn drop(&mut self) {
        // SAFETY: `self.file` is open and holds an exclusive flock.
        unsafe {
            let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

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

    let st = fstat_file(&dir_file)?;
    if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(ApiSecretStoreError::Unavailable);
    }
    if (st.st_mode & 0o777) != 0o700 {
        fchmod_file(&dir_file, 0o700)?;
    }
    Ok(dir_file)
}

/// 生产实现：`<data_dir>/api-keys.json`，目录 `0700`、文件 `0600`、拒绝对符号链接和特殊文件的读写删。
/// 写删通过进程内 `io_lock` 与跨进程 `.api-keys.lock` (`flock`) 串行化，读取与 `cache` 与 `fsync` 写路径解耦。
pub struct FileApiSecretStore {
    path: PathBuf,
    io_lock: Mutex<()>,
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
            cache: Mutex::new(None),
        }
    }

    pub fn default_for_core(core: &WorkspaceCore) -> Self {
        Self::new(PathBuf::from(core.data_directory()).join(API_KEYS_FILE_NAME))
    }

    fn parent_dir(&self) -> Result<&Path, ApiSecretStoreError> {
        self.path.parent().ok_or(ApiSecretStoreError::Unavailable)
    }

    fn ensure_private_parent(&self) -> Result<File, ApiSecretStoreError> {
        ensure_private_dir(self.parent_dir()?)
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

    /// 无锁阻塞读取最新磁盘快照（借助原子 rename 保证一致性，且绝不等待慢 `fsync`）。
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

        let st = fstat_file(&file)?;
        if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
            return Err(ApiSecretStoreError::Unavailable);
        }
        if (st.st_mode & 0o077) != 0 {
            let _ = fchmod_file(&file, 0o600);
        }
        let stamp = FileStamp::from_stat(&st);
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
        let dir_file = self.ensure_private_parent()?;
        let _flock = PrivateFileLock::acquire(self.parent_dir()?, API_KEYS_LOCK_FILE_NAME)?;
        let mut entries = self.load_entries_snapshot(true)?;
        entries.insert(id.to_string(), secret.to_string());
        self.write_entries_locked(&dir_file, entries)
    }

    fn delete_key(&self, profile_id: &str) -> Result<(), ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let _io = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !self.verify_existing_parent_for_read()? {
            *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return Ok(());
        }
        if !self.verify_target_if_exists()? {
            *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return Ok(());
        }
        let dir_file = self.ensure_private_parent()?;
        let _flock = PrivateFileLock::acquire(self.parent_dir()?, API_KEYS_LOCK_FILE_NAME)?;
        let mut entries = self.load_entries_snapshot(true)?;
        if entries.remove(id).is_none() {
            return Ok(());
        }
        self.write_entries_locked(&dir_file, entries)
    }
}

fn fstat_file(file: &File) -> Result<libc::stat, ApiSecretStoreError> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `file.as_raw_fd()` is a valid open descriptor and `st` is writable.
    let rc = unsafe { libc::fstat(file.as_raw_fd(), st.as_mut_ptr()) };
    if rc != 0 {
        return Err(ApiSecretStoreError::Unavailable);
    }
    // SAFETY: `fstat` succeeded and initialized `st`.
    Ok(unsafe { st.assume_init() })
}

fn fchmod_file(file: &File, mode: libc::mode_t) -> Result<(), ApiSecretStoreError> {
    // SAFETY: `file.as_raw_fd()` is a valid open descriptor.
    let rc = unsafe { libc::fchmod(file.as_raw_fd(), mode) };
    if rc != 0 {
        return Err(ApiSecretStoreError::Unavailable);
    }
    Ok(())
}

fn fsync_file(file: &File) -> Result<(), ApiSecretStoreError> {
    // SAFETY: `file.as_raw_fd()` is a valid open descriptor.
    let rc = unsafe { libc::fsync(file.as_raw_fd()) };
    if rc != 0 {
        return Err(ApiSecretStoreError::Unavailable);
    }
    Ok(())
}

#[cfg(test)]
#[derive(Default)]
struct InMemoryState {
    entries: BTreeMap<String, String>,
    read_count: usize,
    fail_reads: bool,
    fail_writes: bool,
    fail_deletes: bool,
}

/// 内存测试实现：支持读取计数与故障注入，确保单测绝不触碰真实凭证文件。
#[cfg(test)]
pub struct InMemoryApiSecretStore {
    state: Mutex<InMemoryState>,
}

#[cfg(test)]
impl fmt::Debug for InMemoryApiSecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemoryApiSecretStore")
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
impl Default for InMemoryApiSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl InMemoryApiSecretStore {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(InMemoryState::default()),
        }
    }

    #[allow(dead_code)]
    pub fn with_entries(entries: BTreeMap<String, String>) -> Self {
        Self {
            state: Mutex::new(InMemoryState {
                entries,
                ..InMemoryState::default()
            }),
        }
    }

    #[allow(dead_code)]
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

    #[allow(dead_code)]
    pub fn set_fail_deletes(&self, fail: bool) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .fail_deletes = fail;
    }
}

#[cfg(test)]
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

struct ModelsQueueState {
    pending: Option<(u64, BTreeMap<String, Vec<String>>)>,
    latest_seq: u64,
    flushed_seq: u64,
    closed: bool,
}

struct ModelsPersistQueue {
    shared: Arc<(Mutex<ModelsQueueState>, Condvar)>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl ModelsPersistQueue {
    fn new(path: PathBuf) -> Self {
        let shared = Arc::new((
            Mutex::new(ModelsQueueState {
                pending: None,
                latest_seq: 0,
                flushed_seq: 0,
                closed: false,
            }),
            Condvar::new(),
        ));
        let worker_shared = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("hortus-api-models-persist".into())
            .spawn(move || {
                let (lock, cvar) = &*worker_shared;
                loop {
                    let job = {
                        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while st.pending.is_none() && !st.closed {
                            st = cvar.wait(st).unwrap_or_else(|e| e.into_inner());
                        }
                        match st.pending.take() {
                            Some(job) => job,
                            None => break,
                        }
                    };
                    let (seq, snapshot) = job;
                    let _ = save_models_file(&path, &snapshot);
                    {
                        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                        if seq > st.flushed_seq {
                            st.flushed_seq = seq;
                        }
                        if st.pending.is_none() && st.flushed_seq >= st.latest_seq {
                            PENDING_MODELS_WRITES.fetch_sub(1, Ordering::AcqRel);
                        }
                        cvar.notify_all();
                    }
                }
            })
            .ok();
        Self {
            shared,
            worker: Mutex::new(handle),
        }
    }

    fn enqueue(&self, snapshot: BTreeMap<String, Vec<String>>) {
        let (lock, cvar) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if st.closed {
            return;
        }
        let was_idle = st.pending.is_none() && st.flushed_seq >= st.latest_seq;
        st.latest_seq = st.latest_seq.wrapping_add(1);
        let seq = st.latest_seq;
        st.pending = Some((seq, snapshot));
        if was_idle {
            PENDING_MODELS_WRITES.fetch_add(1, Ordering::AcqRel);
        }
        cvar.notify_all();
    }

    #[cfg(test)]
    fn flush(&self) {
        let (lock, cvar) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        let target = st.latest_seq;
        while st.flushed_seq < target && !st.closed {
            st = cvar.wait(st).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for ModelsPersistQueue {
    fn drop(&mut self) {
        {
            let (lock, cvar) = &*self.shared;
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            st.closed = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }
}

/// 线程安全的非敏感 API 模型目录缓存，按 `profile_id` 存储最近显式拉取到的模型列表。
/// 所有写盘经由单一串行后台队列异步原子落盘，绝不阻塞 GTK 主线程。
pub struct ApiModelsCache {
    entries: Mutex<BTreeMap<String, Vec<String>>>,
    persist: Option<ModelsPersistQueue>,
}

impl fmt::Debug for ApiModelsCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiModelsCache").finish_non_exhaustive()
    }
}

impl ApiModelsCache {
    #[cfg(test)]
    pub fn in_memory() -> Arc<Self> {
        Arc::new(Self {
            entries: Mutex::new(BTreeMap::new()),
            persist: None,
        })
    }

    pub fn file(path: PathBuf) -> Arc<Self> {
        let loaded = load_models_file(&path);
        Arc::new(Self {
            entries: Mutex::new(loaded),
            persist: Some(ModelsPersistQueue::new(path)),
        })
    }

    pub fn default_for_core(core: &WorkspaceCore) -> Arc<Self> {
        Self::file(PathBuf::from(core.data_directory()).join(API_MODELS_FILE_NAME))
    }

    #[cfg(test)]
    pub fn flush(&self) {
        if let Some(persist) = &self.persist {
            persist.flush();
        }
    }

    pub fn models(&self, profile_id: &str) -> Option<Vec<String>> {
        let id = profile_id.trim();
        if id.is_empty() {
            return None;
        }
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    /// 尝试更新模型目录缓存；若序列化总长超过 `2 MiB` 上限则拒绝写入并返回 `false`，不破坏既有缓存或磁盘文件。
    pub fn try_set_models(&self, profile_id: &str, models: Vec<String>) -> bool {
        let id = profile_id.trim();
        if id.is_empty() {
            return false;
        }
        let cleaned = normalize_models(models);
        let snapshot = {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if cleaned.is_empty() {
                if guard.remove(id).is_none() {
                    return true;
                }
                guard.clone()
            } else {
                let mut candidate = guard.clone();
                candidate.insert(id.to_string(), cleaned);
                let Ok(encoded) = serde_json::to_vec(&candidate) else {
                    return false;
                };
                if encoded.len() as u64 > MAX_MODELS_BYTES {
                    return false;
                }
                *guard = candidate.clone();
                candidate
            }
        };
        if let Some(persist) = &self.persist {
            persist.enqueue(snapshot);
        }
        true
    }

    pub fn set_models(&self, profile_id: &str, models: Vec<String>) {
        let _ = self.try_set_models(profile_id, models);
    }

    pub fn remove_profile(&self, profile_id: &str) {
        let id = profile_id.trim();
        if id.is_empty() {
            return;
        }
        let snapshot = {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if guard.remove(id).is_none() {
                return;
            }
            guard.clone()
        };
        if let Some(persist) = &self.persist {
            persist.enqueue(snapshot);
        }
    }

    pub fn retain_profiles(&self, keep_ids: &BTreeSet<String>) {
        let snapshot = {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            let before = guard.len();
            guard.retain(|id, _| keep_ids.contains(id));
            if guard.len() == before {
                return;
            }
            guard.clone()
        };
        if let Some(persist) = &self.persist {
            persist.enqueue(snapshot);
        }
    }
}

fn normalize_models(models: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for model in models {
        let trimmed = model.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn load_models_file(path: &Path) -> BTreeMap<String, Vec<String>> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return BTreeMap::new();
    };
    if !meta.file_type().is_file() {
        return BTreeMap::new();
    }
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
    else {
        return BTreeMap::new();
    };
    let mut raw = Vec::new();
    if file
        .take(MAX_MODELS_BYTES.saturating_add(1))
        .read_to_end(&mut raw)
        .is_err()
        || raw.len() as u64 > MAX_MODELS_BYTES
    {
        return BTreeMap::new();
    }
    serde_json::from_slice::<BTreeMap<String, Vec<String>>>(&raw)
        .map(|map| {
            map.into_iter()
                .filter_map(|(k, v)| {
                    let id = k.trim();
                    let models = normalize_models(v);
                    (!id.is_empty() && !models.is_empty()).then(|| (id.to_string(), models))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn save_models_file(path: &Path, entries: &BTreeMap<String, Vec<String>>) -> io::Result<()> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    let dir_file =
        ensure_private_dir(parent).map_err(|_| io::Error::other("api_models.dir_unavailable"))?;
    let _flock = PrivateFileLock::acquire(parent, API_MODELS_LOCK_FILE_NAME)
        .map_err(|_| io::Error::other("api_models.lock_unavailable"))?;
    if let Ok(meta) = fs::symlink_metadata(path)
        && !meta.file_type().is_file()
    {
        return Ok(());
    }
    let payload = serde_json::to_vec(entries).map_err(io::Error::other)?;
    if payload.len() as u64 > MAX_MODELS_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "api_models.payload_too_large",
        ));
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(
        ".api-models.tmp.{}.{}.{}",
        std::process::id(),
        nanos,
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&tmp_path)?;
    let write_res = (|| -> io::Result<()> {
        fchmod_file(&file, 0o600).map_err(|_| io::Error::other("api_models.chmod_failed"))?;
        file.write_all(&payload)?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Ok(meta) = fs::symlink_metadata(path)
        && !meta.file_type().is_file()
    {
        let _ = fs::remove_file(&tmp_path);
        return Ok(());
    }
    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return Err(io::Error::other("api_models.rename_failed"));
    }
    let _ = fsync_file(&dir_file);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn file_store_enforces_modes_round_trips_and_rejects_unsafe_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("private");
        let path = data_dir.join("api-keys.json");
        let store = FileApiSecretStore::new(path.clone());

        // Missing file reads as None without creating directory.
        assert_eq!(store.read_key("deepseek").unwrap(), None);
        assert!(!store.has_key("deepseek"));
        assert!(!data_dir.exists());

        // Save creates 0700 dir and 0600 file.
        store.save_key("deepseek", "sk-secret-alpha").unwrap();
        store.save_key("anthropic", "sk-ant-beta").unwrap();
        let dir_mode = fs::symlink_metadata(&data_dir)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let file_mode = fs::symlink_metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);

        // Reload via fresh instance.
        let reloaded = FileApiSecretStore::new(path.clone());
        assert_eq!(
            reloaded.read_key("deepseek").unwrap().as_deref(),
            Some("sk-secret-alpha")
        );
        assert!(reloaded.has_key("anthropic"));

        // Overly broad permissions are tightened on read.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            reloaded.read_key("deepseek").unwrap().as_deref(),
            Some("sk-secret-alpha")
        );
        assert_eq!(
            fs::symlink_metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        // Delete removes only the specified profile.
        reloaded.delete_key("deepseek").unwrap();
        assert_eq!(reloaded.read_key("deepseek").unwrap(), None);
        assert_eq!(
            reloaded.read_key("anthropic").unwrap().as_deref(),
            Some("sk-ant-beta")
        );
        // Deleting missing key is idempotent.
        reloaded.delete_key("missing").unwrap();

        // Corrupt JSON fails without leaking paths or secrets.
        fs::write(&path, "{not-valid-json").unwrap();
        let err = FileApiSecretStore::new(path.clone())
            .read_key("anthropic")
            .unwrap_err();
        let dbg = format!("{err:?} {err}");
        assert!(!dbg.contains(&path.to_string_lossy().to_string()));
        assert!(!dbg.contains("sk-ant-beta"));

        // Symlink target rejected.
        let real_target = tmp.path().join("other.json");
        fs::write(&real_target, "{}").unwrap();
        let sym_path = data_dir.join("sym-keys.json");
        symlink(&real_target, &sym_path).unwrap();
        let sym_store = FileApiSecretStore::new(sym_path);
        assert_eq!(
            sym_store.read_key("a"),
            Err(ApiSecretStoreError::Unavailable)
        );
        assert_eq!(
            sym_store.save_key("a", "secret"),
            Err(ApiSecretStoreError::Unavailable)
        );
        assert_eq!(
            sym_store.delete_key("a"),
            Err(ApiSecretStoreError::Unavailable)
        );

        // Directory target rejected.
        let dir_target = data_dir.join("dir-target.json");
        fs::create_dir(&dir_target).unwrap();
        let dir_store = FileApiSecretStore::new(dir_target);
        assert_eq!(
            dir_store.save_key("a", "secret"),
            Err(ApiSecretStoreError::Unavailable)
        );

        // Symlink parent rejected.
        let sym_parent = tmp.path().join("sym-parent");
        symlink(&data_dir, &sym_parent).unwrap();
        let sym_parent_store = FileApiSecretStore::new(sym_parent.join("api-keys.json"));
        assert_eq!(
            sym_parent_store.read_key("a"),
            Err(ApiSecretStoreError::Unavailable)
        );
        assert_eq!(
            sym_parent_store.save_key("a", "secret"),
            Err(ApiSecretStoreError::Unavailable)
        );

        // Invalid input rejected.
        assert_eq!(
            store.save_key(" ", "secret"),
            Err(ApiSecretStoreError::InvalidInput)
        );
        assert_eq!(
            store.save_key("id", "bad\nkey"),
            Err(ApiSecretStoreError::InvalidInput)
        );
    }

    #[test]
    fn api_models_cache_persists_and_prunes_profiles() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("data").join("api-models.json");
        let cache = ApiModelsCache::file(path.clone());
        cache.set_models(
            "p1",
            vec!["m2".into(), "m1".into(), "m2".into(), " ".into()],
        );
        cache.set_models("p2", vec!["m3".into()]);
        assert_eq!(cache.models("p1"), Some(vec!["m2".into(), "m1".into()]));
        cache.flush();

        let reloaded = ApiModelsCache::file(path.clone());
        assert_eq!(reloaded.models("p1"), Some(vec!["m2".into(), "m1".into()]));
        assert_eq!(reloaded.models("p2"), Some(vec!["m3".into()]));

        let keep = BTreeSet::from(["p1".to_string()]);
        reloaded.retain_profiles(&keep);
        assert_eq!(reloaded.models("p2"), None);
        reloaded.flush();
        let reloaded2 = ApiModelsCache::file(path);
        assert_eq!(reloaded2.models("p2"), None);
        assert_eq!(reloaded2.models("p1"), Some(vec!["m2".into(), "m1".into()]));
    }

    #[test]
    fn symmetric_size_limits_prevent_self_lockout_and_serialize_updates() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("private");
        let keys_path = data_dir.join("api-keys.json");
        let store = FileApiSecretStore::new(keys_path.clone());

        // Single key > 16 KiB rejected cleanly.
        assert_eq!(
            store.save_key("oversize", &"k".repeat(MAX_SECRET_KEY_BYTES + 1)),
            Err(ApiSecretStoreError::InvalidInput)
        );
        store.save_key("base", "sk-valid-base").unwrap();

        // Fill up to near 1 MiB with valid 15 KiB keys; the write pushing serialized JSON > 1 MiB is rejected.
        let chunk = "a".repeat(15 * 1024);
        let mut rejected = false;
        for i in 0..80 {
            match store.save_key(&format!("prof-{i:03}"), &chunk) {
                Ok(()) => {}
                Err(ApiSecretStoreError::InvalidInput) => {
                    rejected = true;
                    break;
                }
                Err(other) => panic!("unexpected error on oversize payload: {other:?}"),
            }
        }
        assert!(rejected, "writing > 1 MiB serialized keys must be rejected");
        // Existing valid key remains readable both in-process and on fresh reload (no self-lockout).
        assert_eq!(
            store.read_key("base").unwrap().as_deref(),
            Some("sk-valid-base")
        );
        let fresh_store = FileApiSecretStore::new(keys_path);
        assert_eq!(
            fresh_store.read_key("base").unwrap().as_deref(),
            Some("sk-valid-base")
        );

        // ApiModelsCache rejects > 2 MiB payloads and serializes rapid bursts cleanly.
        let models_path = data_dir.join("api-models.json");
        let cache = ApiModelsCache::file(models_path.clone());
        assert!(cache.try_set_models("p1", vec!["seed-model".into()]));
        let huge_models: Vec<String> = (0..2200)
            .map(|i| format!("model-{i:04}-{}", "x".repeat(1024)))
            .collect();
        assert!(!cache.try_set_models("huge", huge_models));
        assert_eq!(cache.models("huge"), None);
        assert_eq!(cache.models("p1"), Some(vec!["seed-model".into()]));

        for seq in 0..80 {
            assert!(cache.try_set_models("burst", vec![format!("m-{seq}")]));
        }
        cache.flush();
        let reloaded = ApiModelsCache::file(models_path.clone());
        assert_eq!(reloaded.models("burst"), Some(vec!["m-79".into()]));
        assert_eq!(reloaded.models("p1"), Some(vec!["seed-model".into()]));
        assert_eq!(
            fs::symlink_metadata(&models_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}
