//! Local private `0600` JSON storage shared across Hortus frontends.
//!
//! Stores `<data_dir>/api-keys.json` (credentials) and `<data_dir>/api-models.json`
//! (non-sensitive model catalog) using one shared `PrivateJsonFile` primitive:
//! on Unix, parent dirs are enforced to `0700`, files to `0600`, symlinks and special
//! files are rejected via `O_NOFOLLOW | O_CLOEXEC`, updates are serialized with `flock(LOCK_EX)`,
//! and writes are fsynced and atomically renamed from a sibling temp file.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::{BTreeMap, BTreeSet};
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
pub(super) const API_KEYS_LOCK_FILE_NAME: &str = ".api-keys.lock";
pub const API_MODELS_FILE_NAME: &str = "api-models.json";
pub(super) const API_MODELS_LOCK_FILE_NAME: &str = ".api-models.lock";
pub(super) const MAX_KEYS_BYTES: u64 = 1024 * 1024;
const MAX_SECRET_KEY_BYTES: usize = 16 * 1024;
pub(super) const MAX_MODELS_BYTES: u64 = 2 * 1024 * 1024;

pub(super) static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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

/// Non-sensitive API model catalog store (`<data_dir>/api-models.json`).
pub trait ApiModelsStore: Send + Sync {
    fn read_models(&self, profile_id: &str) -> Result<Option<Vec<String>>, ApiSecretStoreError>;
    fn read_all(&self) -> Result<BTreeMap<String, Vec<String>>, ApiSecretStoreError>;
    fn save_models(&self, profile_id: &str, models: Vec<String>)
    -> Result<(), ApiSecretStoreError>;
    fn remove_profile(&self, profile_id: &str) -> Result<(), ApiSecretStoreError>;
    fn retain_profiles(&self, keep_ids: &BTreeSet<String>) -> Result<(), ApiSecretStoreError>;
}

pub(super) fn validate_profile_id(profile_id: &str) -> Result<&str, ApiSecretStoreError> {
    let trimmed = profile_id.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || trimmed.contains(['\0', '\r', '\n']) {
        return Err(ApiSecretStoreError::InvalidInput);
    }
    Ok(trimmed)
}

pub(super) fn validate_secret_key(key: &str) -> Result<&str, ApiSecretStoreError> {
    if key.contains(['\0', '\r', '\n']) {
        return Err(ApiSecretStoreError::InvalidInput);
    }
    let trimmed = key.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_SECRET_KEY_BYTES {
        return Err(ApiSecretStoreError::InvalidInput);
    }
    Ok(trimmed)
}

pub(super) fn normalize_models(models: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for model in models {
        let trimmed = model.trim();
        if !trimmed.is_empty()
            && !trimmed.contains(['\0', '\r', '\n'])
            && seen.insert(trimmed.to_owned())
        {
            out.push(trimmed.to_owned());
        }
    }
    out
}

mod in_memory;
mod private_file;

pub use in_memory::{InMemoryApiModelsStore, InMemoryApiSecretStore};
pub use private_file::{FileApiModelsStore, FileApiSecretStore};

#[cfg(all(test, unix))]
mod tests;
