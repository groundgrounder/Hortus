//! Unix `0700`/`0600` flock-serialized JSON file backing for secret and model stores.

use super::*;

#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    dev: u64,
    ino: u64,
    size: u64,
    mtime_sec: i64,
    mtime_nsec: i64,
    ctime_sec: i64,
    ctime_nsec: i64,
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
            ctime_sec: meta.ctime(),
            ctime_nsec: meta.ctime_nsec(),
        }
    }
}

#[cfg(unix)]
struct CachedMap<T> {
    stamp: FileStamp,
    entries: T,
}

#[cfg(unix)]
struct PrivateFileLock {
    file: File,
}

#[cfg(unix)]
impl PrivateFileLock {
    fn acquire(parent: &Path, name: &str) -> Result<Self, ApiSecretStoreError> {
        let lock_path = parent.join(name);
        match fs::symlink_metadata(&lock_path) {
            Ok(meta) if !meta.file_type().is_file() => {
                return Err(ApiSecretStoreError::Unavailable);
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(ApiSecretStoreError::Unavailable),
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
        loop {
            // SAFETY: `file.as_raw_fd()` stays open for the duration of `flock`.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Ok(Self { file });
            }
            if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return Err(ApiSecretStoreError::Unavailable);
            }
        }
    }
}

#[cfg(unix)]
impl Drop for PrivateFileLock {
    fn drop(&mut self) {
        // SAFETY: `self.file.as_raw_fd()` is valid until `self.file` drops.
        unsafe {
            let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

#[cfg(unix)]
fn ensure_private_dir(parent: &Path) -> Result<File, ApiSecretStoreError> {
    match fs::symlink_metadata(parent) {
        Ok(meta) if !meta.file_type().is_dir() => return Err(ApiSecretStoreError::Unavailable),
        Ok(_) => {}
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
    let opened = dir_file
        .metadata()
        .map_err(|_| ApiSecretStoreError::Unavailable)?;
    if !opened.file_type().is_dir() {
        return Err(ApiSecretStoreError::Unavailable);
    }
    if (opened.mode() & 0o777) != 0o700 {
        fchmod_file(&dir_file, 0o700)?;
    }
    Ok(dir_file)
}

#[cfg(unix)]
fn fchmod_file(file: &File, mode: libc::mode_t) -> Result<(), ApiSecretStoreError> {
    // SAFETY: `file.as_raw_fd()` is a valid open descriptor.
    if unsafe { libc::fchmod(file.as_raw_fd(), mode) } != 0 {
        return Err(ApiSecretStoreError::Unavailable);
    }
    Ok(())
}

#[cfg(unix)]
fn fsync_file(file: &File) -> Result<(), ApiSecretStoreError> {
    // SAFETY: `file.as_raw_fd()` is a valid open descriptor.
    if unsafe { libc::fsync(file.as_raw_fd()) } != 0 {
        return Err(ApiSecretStoreError::Unavailable);
    }
    Ok(())
}

fn verify_parent_for_read(path: &Path) -> Result<bool, ApiSecretStoreError> {
    let parent = path.parent().ok_or(ApiSecretStoreError::Unavailable)?;
    match fs::symlink_metadata(parent) {
        Ok(meta) if meta.file_type().is_dir() => Ok(true),
        Ok(_) => Err(ApiSecretStoreError::Unavailable),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(ApiSecretStoreError::Unavailable),
    }
}

fn verify_file_if_exists(path: &Path) -> Result<bool, ApiSecretStoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => Ok(true),
        Ok(_) => Err(ApiSecretStoreError::Unavailable),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(ApiSecretStoreError::Unavailable),
    }
}

fn write_private_bytes_atomic(
    path: &Path,
    tmp_prefix: &str,
    payload: &[u8],
    max_bytes: u64,
    #[cfg(unix)] dir_file: &File,
) -> Result<(), ApiSecretStoreError> {
    if payload.len() as u64 > max_bytes {
        return Err(ApiSecretStoreError::InvalidInput);
    }
    let _ = verify_file_if_exists(path)?;
    let parent = path.parent().ok_or(ApiSecretStoreError::Unavailable)?;
    #[cfg(not(unix))]
    fs::create_dir_all(parent).map_err(|_| ApiSecretStoreError::Unavailable)?;

    let tmp_path = parent.join(format!(
        "{tmp_prefix}.{}.{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    opts.mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    let mut tmp_file = opts
        .open(&tmp_path)
        .map_err(|_| ApiSecretStoreError::Unavailable)?;

    let write_res = (|| -> Result<(), ApiSecretStoreError> {
        #[cfg(unix)]
        fchmod_file(&tmp_file, 0o600)?;
        tmp_file
            .write_all(payload)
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
    if let Err(err) = verify_file_if_exists(path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return Err(ApiSecretStoreError::Unavailable);
    }
    #[cfg(unix)]
    let _ = fsync_file(dir_file);
    Ok(())
}

/// Shared private JSON map file backing both `FileApiSecretStore` and `FileApiModelsStore`.
struct PrivateJsonFile<T> {
    path: PathBuf,
    lock_name: &'static str,
    tmp_prefix: &'static str,
    max_bytes: u64,
    io_lock: Mutex<()>,
    #[cfg(unix)]
    cache: Mutex<Option<CachedMap<T>>>,
    _marker: std::marker::PhantomData<fn() -> T>,
}

impl<T: Clone + Default + Serialize + DeserializeOwned> PrivateJsonFile<T> {
    fn new(
        path: PathBuf,
        lock_name: &'static str,
        tmp_prefix: &'static str,
        max_bytes: u64,
    ) -> Self {
        Self {
            path,
            lock_name,
            tmp_prefix,
            max_bytes,
            io_lock: Mutex::new(()),
            #[cfg(unix)]
            cache: Mutex::new(None),
            _marker: std::marker::PhantomData,
        }
    }

    fn parent_dir(&self) -> Result<&Path, ApiSecretStoreError> {
        self.path.parent().ok_or(ApiSecretStoreError::Unavailable)
    }

    fn clear_cache(&self) {
        #[cfg(unix)]
        {
            *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    fn load(&self, parent_verified: bool, use_cache: bool) -> Result<T, ApiSecretStoreError> {
        if !parent_verified && !verify_parent_for_read(&self.path)? {
            self.clear_cache();
            return Ok(T::default());
        }
        if !verify_file_if_exists(&self.path)? {
            self.clear_cache();
            return Ok(T::default());
        }
        let mut opts = OpenOptions::new();
        opts.read(true);
        #[cfg(unix)]
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
        let file = opts
            .open(&self.path)
            .map_err(|_| ApiSecretStoreError::Unavailable)?;
        let meta = file
            .metadata()
            .map_err(|_| ApiSecretStoreError::Unavailable)?;
        if !meta.file_type().is_file() {
            return Err(ApiSecretStoreError::Unavailable);
        }
        #[cfg(unix)]
        if (meta.mode() & 0o077) != 0 {
            let _ = fchmod_file(&file, 0o600);
        }
        #[cfg(unix)]
        let stamp = FileStamp::from_metadata(&meta);
        #[cfg(unix)]
        if use_cache {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = cache.as_ref()
                && cached.stamp == stamp
            {
                return Ok(cached.entries.clone());
            }
        }
        let _ = use_cache;
        let mut raw = Vec::new();
        file.take(self.max_bytes.saturating_add(1))
            .read_to_end(&mut raw)
            .map_err(|_| ApiSecretStoreError::Unavailable)?;
        if raw.len() as u64 > self.max_bytes {
            return Err(ApiSecretStoreError::Unavailable);
        }
        let entries: T =
            serde_json::from_slice(&raw).map_err(|_| ApiSecretStoreError::Unavailable)?;
        #[cfg(unix)]
        if use_cache {
            *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(CachedMap {
                stamp,
                entries: entries.clone(),
            });
        }
        Ok(entries)
    }

    fn mutate_locked(
        &self,
        require_existing: bool,
        use_cache: bool,
        f: impl FnOnce(&mut T) -> bool,
    ) -> Result<(), ApiSecretStoreError> {
        let _io = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        if require_existing
            && (!verify_parent_for_read(&self.path)? || !verify_file_if_exists(&self.path)?)
        {
            self.clear_cache();
            return Ok(());
        }
        #[cfg(unix)]
        let dir_file = ensure_private_dir(self.parent_dir()?)?;
        #[cfg(unix)]
        let _flock = PrivateFileLock::acquire(self.parent_dir()?, self.lock_name)?;
        let mut entries = self.load(cfg!(unix) || require_existing, use_cache)?;
        if !f(&mut entries) {
            return Ok(());
        }
        let payload = serde_json::to_vec(&entries).map_err(|_| ApiSecretStoreError::Unavailable)?;
        write_private_bytes_atomic(
            &self.path,
            self.tmp_prefix,
            &payload,
            self.max_bytes,
            #[cfg(unix)]
            &dir_file,
        )?;
        #[cfg(unix)]
        if use_cache {
            let updated = fs::symlink_metadata(&self.path).ok().map(|meta| CachedMap {
                stamp: FileStamp::from_metadata(&meta),
                entries,
            });
            *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = updated;
        }
        Ok(())
    }
}

/// File-backed credential store for `<data_dir>/api-keys.json`.
pub struct FileApiSecretStore {
    inner: PrivateJsonFile<BTreeMap<String, String>>,
}

impl fmt::Debug for FileApiSecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileApiSecretStore").finish_non_exhaustive()
    }
}

impl FileApiSecretStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            inner: PrivateJsonFile::new(
                path,
                API_KEYS_LOCK_FILE_NAME,
                ".api-keys.tmp",
                MAX_KEYS_BYTES,
            ),
        }
    }

    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self::new(data_dir.join(API_KEYS_FILE_NAME))
    }
}

impl ApiSecretStore for FileApiSecretStore {
    fn read_key(&self, profile_id: &str) -> Result<Option<String>, ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let entries = self.inner.load(false, true)?;
        Ok(entries.get(id).cloned())
    }

    fn save_key(&self, profile_id: &str, key: &str) -> Result<(), ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let secret = validate_secret_key(key)?;
        self.inner.mutate_locked(false, true, |entries| {
            entries.insert(id.to_owned(), secret.to_owned());
            true
        })
    }

    fn delete_key(&self, profile_id: &str) -> Result<(), ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        self.inner
            .mutate_locked(true, true, |entries| entries.remove(id).is_some())
    }
}

/// File-backed non-sensitive model catalog store for `<data_dir>/api-models.json`.
pub struct FileApiModelsStore {
    inner: PrivateJsonFile<BTreeMap<String, Vec<String>>>,
}

impl fmt::Debug for FileApiModelsStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileApiModelsStore").finish_non_exhaustive()
    }
}

impl FileApiModelsStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            inner: PrivateJsonFile::new(
                path,
                API_MODELS_LOCK_FILE_NAME,
                ".api-models.tmp",
                MAX_MODELS_BYTES,
            ),
        }
    }

    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self::new(data_dir.join(API_MODELS_FILE_NAME))
    }

    fn load_cleaned(&self) -> Result<BTreeMap<String, Vec<String>>, ApiSecretStoreError> {
        Ok(self
            .inner
            .load(false, false)?
            .into_iter()
            .filter_map(|(k, v)| {
                let id = k.trim();
                let models = normalize_models(v);
                (!id.is_empty() && !id.contains(['\0', '\r', '\n']) && !models.is_empty())
                    .then(|| (id.to_owned(), models))
            })
            .collect())
    }
}

impl ApiModelsStore for FileApiModelsStore {
    fn read_models(&self, profile_id: &str) -> Result<Option<Vec<String>>, ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        Ok(self.load_cleaned()?.get(id).cloned())
    }

    fn read_all(&self) -> Result<BTreeMap<String, Vec<String>>, ApiSecretStoreError> {
        self.load_cleaned()
    }

    fn save_models(
        &self,
        profile_id: &str,
        models: Vec<String>,
    ) -> Result<(), ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let cleaned = normalize_models(models);
        self.inner.mutate_locked(false, false, |entries| {
            if cleaned.is_empty() {
                entries.remove(id).is_some()
            } else {
                entries.insert(id.to_owned(), cleaned);
                true
            }
        })
    }

    fn remove_profile(&self, profile_id: &str) -> Result<(), ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        self.inner
            .mutate_locked(true, false, |entries| entries.remove(id).is_some())
    }

    fn retain_profiles(&self, keep_ids: &BTreeSet<String>) -> Result<(), ApiSecretStoreError> {
        self.inner.mutate_locked(true, false, |entries| {
            let before = entries.len();
            entries.retain(|id, _| keep_ids.contains(id));
            entries.len() != before
        })
    }
}
