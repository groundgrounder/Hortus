//! In-memory secret and model catalog stores for isolated tests and fault injection.

use super::*;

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
        st.entries.insert(id.to_owned(), secret.to_owned());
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

#[derive(Default)]
struct InMemoryModelsState {
    entries: BTreeMap<String, Vec<String>>,
    fail_reads: bool,
    fail_writes: bool,
}

/// In-memory model catalog store for isolated tests and fault injection.
pub struct InMemoryApiModelsStore {
    state: Mutex<InMemoryModelsState>,
}

impl fmt::Debug for InMemoryApiModelsStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemoryApiModelsStore")
            .finish_non_exhaustive()
    }
}

impl Default for InMemoryApiModelsStore {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryApiModelsStore {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(InMemoryModelsState::default()),
        }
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
}

impl ApiModelsStore for InMemoryApiModelsStore {
    fn read_models(&self, profile_id: &str) -> Result<Option<Vec<String>>, ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.fail_reads {
            return Err(ApiSecretStoreError::Unavailable);
        }
        Ok(st.entries.get(id).cloned())
    }

    fn read_all(&self) -> Result<BTreeMap<String, Vec<String>>, ApiSecretStoreError> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.fail_reads {
            return Err(ApiSecretStoreError::Unavailable);
        }
        Ok(st.entries.clone())
    }

    fn save_models(
        &self,
        profile_id: &str,
        models: Vec<String>,
    ) -> Result<(), ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let cleaned = normalize_models(models);
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.fail_writes {
            return Err(ApiSecretStoreError::Unavailable);
        }
        if cleaned.is_empty() {
            st.entries.remove(id);
        } else {
            st.entries.insert(id.to_owned(), cleaned);
        }
        Ok(())
    }

    fn remove_profile(&self, profile_id: &str) -> Result<(), ApiSecretStoreError> {
        let id = validate_profile_id(profile_id)?;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.fail_writes {
            return Err(ApiSecretStoreError::Unavailable);
        }
        st.entries.remove(id);
        Ok(())
    }

    fn retain_profiles(&self, keep_ids: &BTreeSet<String>) -> Result<(), ApiSecretStoreError> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.fail_writes {
            return Err(ApiSecretStoreError::Unavailable);
        }
        st.entries.retain(|id, _| keep_ids.contains(id));
        Ok(())
    }
}
