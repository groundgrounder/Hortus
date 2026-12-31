// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Thin adapter re-exporting `hortus_config` secret/model stores with an async write queue.

pub use hortus_config::{
    API_MODELS_FILE_NAME, ApiModelsStore, ApiSecretStore, FileApiModelsStore, FileApiSecretStore,
};
#[cfg(test)]
pub use hortus_config::{ApiSecretStoreError, InMemoryApiSecretStore};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::{fmt, thread};

const MAX_MODELS_BYTES: u64 = 2 * 1024 * 1024;
static PENDING_MODELS_WRITES: AtomicUsize = AtomicUsize::new(0);

pub fn api_models_write_pending() -> bool {
    PENDING_MODELS_WRITES.load(Ordering::Acquire) > 0
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

enum ModelsOp {
    Save(String, Vec<String>),
    Remove(String),
    Retain(BTreeSet<String>),
}

#[derive(Default)]
struct QueueState {
    pending: VecDeque<(u64, ModelsOp)>,
    latest_seq: u64,
    flushed_seq: u64,
    closed: bool,
    in_flight: bool,
}

struct ModelsPersistQueue {
    shared: Arc<(Mutex<QueueState>, Condvar)>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
}

impl ModelsPersistQueue {
    fn new(store: Arc<FileApiModelsStore>) -> Self {
        let shared = Arc::new((Mutex::new(QueueState::default()), Condvar::new()));
        let w = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("hortus-api-models-persist".into())
            .spawn(move || {
                loop {
                    let (seq, op) = {
                        let mut st = lock(&w.0);
                        while st.pending.is_empty() && !st.closed {
                            st = w.1.wait(st).unwrap_or_else(|e| e.into_inner());
                        }
                        let Some(job) = st.pending.pop_front() else {
                            break;
                        };
                        st.in_flight = true;
                        job
                    };
                    match op {
                        ModelsOp::Save(id, m) => drop(store.save_models(&id, m)),
                        ModelsOp::Remove(id) => drop(store.remove_profile(&id)),
                        ModelsOp::Retain(keep) => drop(store.retain_profiles(&keep)),
                    }
                    let mut st = lock(&w.0);
                    st.in_flight = false;
                    st.flushed_seq = st.flushed_seq.max(seq);
                    if st.pending.is_empty() && st.flushed_seq >= st.latest_seq {
                        PENDING_MODELS_WRITES.fetch_sub(1, Ordering::AcqRel);
                    }
                    w.1.notify_all();
                }
            })
            .ok();
        Self {
            shared,
            worker: Mutex::new(handle),
        }
    }

    fn enqueue(&self, op: ModelsOp) {
        let mut st = lock(&self.shared.0);
        if st.closed {
            return;
        }
        let idle = !st.in_flight && st.pending.is_empty() && st.flushed_seq >= st.latest_seq;
        st.latest_seq = st.latest_seq.wrapping_add(1);
        let seq = st.latest_seq;
        if let ModelsOp::Save(ref id, ref models) = op
            && let Some((ls, ModelsOp::Save(lid, lm))) = st.pending.back_mut()
            && lid == id
        {
            *ls = seq;
            *lm = models.clone();
        } else {
            st.pending.push_back((seq, op));
        }
        if idle {
            PENDING_MODELS_WRITES.fetch_add(1, Ordering::AcqRel);
        }
        self.shared.1.notify_all();
    }

    #[cfg(test)]
    fn flush(&self) {
        let mut st = lock(&self.shared.0);
        let target = st.latest_seq;
        while st.flushed_seq < target && !st.closed {
            st = self.shared.1.wait(st).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for ModelsPersistQueue {
    fn drop(&mut self) {
        lock(&self.shared.0).closed = true;
        self.shared.1.notify_all();
        if let Some(h) = lock(&self.worker).take() {
            let _ = h.join();
        }
    }
}

/// Thread-safe cache for non-sensitive API model catalogs backed by `FileApiModelsStore`.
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
        let store = Arc::new(FileApiModelsStore::new(path));
        let loaded = store.read_all().unwrap_or_default();
        Arc::new(Self {
            entries: Mutex::new(loaded),
            persist: Some(ModelsPersistQueue::new(store)),
        })
    }

    #[cfg(test)]
    pub fn flush(&self) {
        if let Some(p) = &self.persist {
            p.flush();
        }
    }

    pub fn models(&self, profile_id: &str) -> Option<Vec<String>> {
        let id = profile_id.trim();
        (!id.is_empty()).then_some(())?;
        lock(&self.entries).get(id).cloned()
    }

    pub fn try_set_models(&self, profile_id: &str, models: Vec<String>) -> bool {
        let id = profile_id.trim();
        if id.is_empty() || id.len() > 128 || id.contains(['\0', '\r', '\n']) {
            return false;
        }
        let cleaned = normalize_models(models);
        let op = {
            let mut guard = lock(&self.entries);
            if cleaned.is_empty() {
                if guard.remove(id).is_none() {
                    return true;
                }
                ModelsOp::Remove(id.to_owned())
            } else {
                let mut cand = guard.clone();
                cand.insert(id.to_owned(), cleaned.clone());
                if !serde_json::to_vec(&cand).is_ok_and(|v| v.len() as u64 <= MAX_MODELS_BYTES) {
                    return false;
                }
                *guard = cand;
                ModelsOp::Save(id.to_owned(), cleaned)
            }
        };
        if let Some(p) = &self.persist {
            p.enqueue(op);
        }
        true
    }

    pub fn set_models(&self, profile_id: &str, models: Vec<String>) {
        let _ = self.try_set_models(profile_id, models);
    }

    pub fn remove_profile(&self, profile_id: &str) {
        let id = profile_id.trim();
        if !id.is_empty()
            && lock(&self.entries).remove(id).is_some()
            && let Some(p) = &self.persist
        {
            p.enqueue(ModelsOp::Remove(id.to_owned()));
        }
    }

    pub fn retain_profiles(&self, keep_ids: &BTreeSet<String>) {
        let mut guard = lock(&self.entries);
        let before = guard.len();
        guard.retain(|id, _| keep_ids.contains(id));
        if guard.len() != before
            && let Some(p) = &self.persist
        {
            p.enqueue(ModelsOp::Retain(keep_ids.clone()));
        }
    }
}

fn normalize_models(models: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    models
        .into_iter()
        .filter_map(|m| {
            let t = m.trim();
            (!t.is_empty() && !t.contains(['\0', '\r', '\n']) && seen.insert(t.to_owned()))
                .then(|| t.to_owned())
        })
        .collect()
}
