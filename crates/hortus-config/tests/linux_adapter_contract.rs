// Hortus - Configuration crate
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Compile-and-behavior contract tests verifying `apps/linux/src/services/api_secret_store.rs`.

#[path = "../../../apps/linux/src/services/api_secret_store.rs"]
mod linux_api_secret_store;

use hortus_config::API_KEYS_FILE_NAME;
use linux_api_secret_store::{
    API_MODELS_FILE_NAME, ApiModelsCache, ApiSecretStore, ApiSecretStoreError, FileApiSecretStore,
    InMemoryApiSecretStore, api_models_write_pending,
};
use std::collections::BTreeSet;

#[test]
fn linux_api_secret_store_adapter_exports_and_persists_models_async() {
    assert_eq!(API_KEYS_FILE_NAME, "api-keys.json");
    assert_eq!(API_MODELS_FILE_NAME, "api-models.json");

    let mem = InMemoryApiSecretStore::new();
    assert_eq!(
        mem.save_key("p1", "sk-bad\n"),
        Err(ApiSecretStoreError::InvalidInput)
    );
    mem.save_key("p1", "sk-ok").unwrap();
    assert_eq!(mem.read_key("p1").unwrap().as_deref(), Some("sk-ok"));

    let tmp = tempfile::tempdir().unwrap();
    let keys = FileApiSecretStore::in_data_dir(tmp.path());
    keys.save_key("p1", "sk-disk").unwrap();
    assert_eq!(keys.read_key("p1").unwrap().as_deref(), Some("sk-disk"));

    let models_path = tmp.path().join(API_MODELS_FILE_NAME);
    let cache = ApiModelsCache::file(models_path.clone());
    assert!(cache.try_set_models("p1", vec!["m1".into(), "m1".into()]));
    let huge = (0..50_000)
        .map(|i| format!("model-name-{i:06}-padding-xxxxxxxxxxxxxxxx"))
        .collect();
    assert!(!cache.try_set_models("huge", huge));
    for seq in 0..16 {
        assert!(cache.try_set_models("burst", vec![format!("m-{seq}")]));
    }
    cache.flush();
    assert!(!api_models_write_pending());

    let reloaded = ApiModelsCache::file(models_path.clone());
    assert_eq!(reloaded.models("p1").unwrap(), vec!["m1"]);
    assert_eq!(reloaded.models("burst").unwrap(), vec!["m-15"]);
    assert!(reloaded.models("huge").is_none());

    let keep = BTreeSet::from(["p1".to_owned()]);
    reloaded.retain_profiles(&keep);
    reloaded.flush();

    let reloaded2 = ApiModelsCache::file(models_path);
    assert_eq!(reloaded2.models("p1").unwrap(), vec!["m1"]);
    assert!(reloaded2.models("burst").is_none());

    let mem_cache = ApiModelsCache::in_memory();
    mem_cache.set_models("x", vec!["m-x".into()]);
    mem_cache.remove_profile("x");
    assert!(mem_cache.models("x").is_none());
}
