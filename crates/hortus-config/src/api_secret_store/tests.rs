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

#[test]
fn file_models_store_enforces_modes_dedups_retains_and_rejects_symlinks() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("private");
    let path = data_dir.join(API_MODELS_FILE_NAME);
    let store = FileApiModelsStore::in_data_dir(&data_dir);

    assert_eq!(store.read_models("openai").unwrap(), None);
    assert!(store.read_all().unwrap().is_empty());
    assert!(!data_dir.exists());

    store
        .save_models(
            "openai",
            vec![
                "gpt-5.2".into(),
                " ".into(),
                "gpt-5-mini".into(),
                "gpt-5.2".into(),
                "bad\nmodel".into(),
            ],
        )
        .unwrap();
    store
        .save_models("anthropic", vec!["claude-sonnet-4-6".into()])
        .unwrap();
    store
        .save_models("stale", vec!["old-model".into()])
        .unwrap();
    assert_eq!(
        fs::symlink_metadata(&data_dir)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        fs::symlink_metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let keep: BTreeSet<String> = ["openai".to_owned(), "anthropic".to_owned()].into();
    store.retain_profiles(&keep).unwrap();
    assert_eq!(store.read_models("stale").unwrap(), None);
    assert_eq!(
        store.read_models("openai").unwrap(),
        Some(vec!["gpt-5.2".into(), "gpt-5-mini".into()])
    );

    store.remove_profile("anthropic").unwrap();
    assert_eq!(store.read_models("anthropic").unwrap(), None);

    let real_target = tmp.path().join("target-models.json");
    fs::write(&real_target, "{\"kept\":[\"m1\"]}").unwrap();
    let sym_path = data_dir.join("sym-models.json");
    symlink(&real_target, &sym_path).unwrap();
    let sym_store = FileApiModelsStore::new(sym_path);
    assert_eq!(
        sym_store.read_models("kept"),
        Err(ApiSecretStoreError::Unavailable)
    );
    assert_eq!(
        sym_store.save_models("kept", vec!["m2".into()]),
        Err(ApiSecretStoreError::Unavailable)
    );
    assert_eq!(
        sym_store.remove_profile("kept"),
        Err(ApiSecretStoreError::Unavailable)
    );
    assert_eq!(
        fs::read_to_string(&real_target).unwrap(),
        "{\"kept\":[\"m1\"]}"
    );
}

#[test]
fn in_memory_models_store_supports_dedup_retain_and_fault_injection() {
    let mem = InMemoryApiModelsStore::new();
    mem.save_models("p1", vec!["m1".into(), "m1".into(), "m2".into()])
        .unwrap();
    mem.save_models("p2", vec!["m9".into()]).unwrap();
    let keep: BTreeSet<String> = ["p1".to_owned()].into();
    mem.retain_profiles(&keep).unwrap();
    assert_eq!(mem.read_models("p2").unwrap(), None);
    assert_eq!(
        mem.read_models("p1").unwrap(),
        Some(vec!["m1".into(), "m2".into()])
    );
    mem.set_fail_reads(true);
    assert_eq!(mem.read_models("p1"), Err(ApiSecretStoreError::Unavailable));
    mem.set_fail_reads(false);
    mem.set_fail_writes(true);
    assert_eq!(
        mem.save_models("p1", vec!["m3".into()]),
        Err(ApiSecretStoreError::Unavailable)
    );
    mem.set_fail_writes(false);
    mem.remove_profile("p1").unwrap();
    assert_eq!(mem.read_models("p1").unwrap(), None);
}

#[test]
fn validate_secret_key_rejects_leading_and_trailing_newlines_before_trim() {
    let store = InMemoryApiSecretStore::new();
    for bad in ["sk-ok\n", "\nsk-ok", "sk-ok\r\n", "sk-ok\0"] {
        assert_eq!(
            store.save_key("p1", bad),
            Err(ApiSecretStoreError::InvalidInput)
        );
    }
    store.save_key("p1", "  sk-ok  ").unwrap();
    assert_eq!(store.read_key("p1").unwrap().as_deref(), Some("sk-ok"));
}
