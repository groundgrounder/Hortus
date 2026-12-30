use super::*;
use crate::Directories;

fn store() -> (tempfile::TempDir, Store, EditableConfigInput) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(Directories {
        config: root.path().join("config"),
        cache: root.path().join("cache"),
        data: root.path().join("data"),
    })
    .unwrap();
    let settings = store.settings().unwrap();
    (
        root,
        store,
        EditableConfigInput {
            settings,
            agent_command: None,
            agent_args: Vec::new(),
        },
    )
}

fn profile() -> ApiAgentProfile {
    ApiAgentProfile {
        id: "api".into(),
        name: "Test API".into(),
        format: "openai".into(),
        base_url: "http://127.0.0.1:8080/v1".into(),
        model: "test-model".into(),
        proxy: None,
        reasoning_effort: Some("low".into()),
        temperature: Some(0.8),
        max_tokens: Some(256),
        max_steps: Some(12),
    }
}

fn cli() -> AgentProfile {
    AgentProfile {
        id: "cli".into(),
        name: "Test CLI".into(),
        command: "codex".into(),
        adapter: Some("codex".into()),
        ..Default::default()
    }
}

#[test]
fn provider_presets_match_the_settings_contract() {
    let presets = api_provider_presets();
    let expected = [
        (
            "deepseek",
            "DeepSeek",
            "openai",
            "https://api.deepseek.com/v1",
            &["deepseek-flash", "deepseek-v4-pro"][..],
            false,
        ),
        (
            "openai",
            "OpenAI",
            "openai",
            "https://api.openai.com/v1",
            &["gpt-5.2", "gpt-5-mini", "o4-mini"],
            false,
        ),
        (
            "anthropic",
            "Anthropic",
            "anthropic",
            "https://api.anthropic.com/v1",
            &["claude-sonnet-4-6", "claude-opus-4-6", "claude-haiku-4-5"],
            false,
        ),
        (
            "google",
            "Google AI Studio",
            "openai",
            "https://generativelanguage.googleapis.com/v1beta/openai",
            &["gemini-2.5-pro", "gemini-2.5-flash"],
            false,
        ),
        (
            "openrouter",
            "OpenRouter",
            "openai",
            "https://openrouter.ai/api/v1",
            &[
                "anthropic/claude-sonnet-4.6",
                "openai/gpt-5.2",
                "deepseek/deepseek-r1",
            ],
            false,
        ),
        (
            "siliconflow",
            "SiliconFlow",
            "openai",
            "https://api.siliconflow.cn/v1",
            &["deepseek-ai/DeepSeek-V3", "Qwen/Qwen3-235B"],
            false,
        ),
        (
            "ollama",
            "Ollama",
            "openai",
            "http://127.0.0.1:11434/v1",
            &["qwen3:32b", "llama3.3:70b"],
            true,
        ),
    ];
    assert_eq!(
        presets
            .iter()
            .map(|p| (
                p.id,
                p.display_name,
                p.format,
                p.base_url,
                p.models,
                p.is_local
            ))
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn combined_save_round_trips_and_scrubs_plaintext() {
    let (_root, store, input) = store();
    let path = store.config_path();
    fs::write(
        &path,
        r#"# Settings
font_size = 15.0

[agent]
default_profile = "api"

# Provider settings
[[agent.api_profiles]]
id = "api"
name = 'Old name' # Keep this
format = "openai"
base_url = "http://127.0.0.1:8080/v1"
model = "test-model"
api_key = "synthetic-secret"
custom = { kept = "yes", api_key = "nested-synthetic-secret" }

[agent.api_profiles.proxy]
mode = "force_proxy"
url = "socks5h://127.0.0.1:1080"
extension = "keep this too"
"#,
    )
    .unwrap();
    let current = store.editable_config().unwrap();
    let mut profile = store.api_agent_profiles().unwrap().remove(0);
    assert!(!format!("{profile:?}").contains("synthetic-secret"));
    profile.name = "New name".into();
    let saved = store
        .save_config_with_all_profiles(
            &input,
            &[cli()],
            std::slice::from_ref(&profile),
            Some("api"),
            None,
            Some(&current.digest),
        )
        .unwrap();
    assert_eq!(saved.agent_default_profile.as_deref(), Some("api"));
    assert_eq!(
        store.api_agent_profiles().unwrap(),
        std::slice::from_ref(&profile)
    );
    let contents = fs::read_to_string(&path).unwrap();
    for preserved in [
        "# Settings",
        "# Provider settings",
        "# Keep this",
        "kept = \"yes\"",
        "extension = \"keep this too\"",
    ] {
        assert!(
            contents.contains(preserved),
            "Missing {preserved}: {contents}"
        );
    }
    assert!(!contents.contains("api_key"));
    assert!(!contents.contains("synthetic-secret"));
    assert_eq!(
        store
            .save_config_with_all_profiles(
                &input,
                &[cli()],
                std::slice::from_ref(&profile),
                Some("cli"),
                None,
                Some(&current.digest)
            )
            .unwrap_err()
            .to_string(),
        "config.externally_modified"
    );
    profile.proxy = None;
    let saved = store
        .save_config_with_all_profiles(
            &input,
            &[cli()],
            std::slice::from_ref(&profile),
            Some("cli"),
            None,
            Some(&saved.digest),
        )
        .unwrap();
    assert_eq!(saved.agent_default_profile.as_deref(), Some("cli"));
    assert_eq!(store.api_agent_profiles().unwrap(), [profile]);
    assert!(
        fs::read_to_string(path)
            .unwrap()
            .contains("extension = \"keep this too\"")
    );
}

#[test]
fn legacy_saves_preserve_api_profiles_and_bad_inputs_are_atomic() {
    let (_root, store, input) = store();
    let profile = profile();
    let saved = store
        .save_config_with_all_profiles(
            &input,
            &[],
            std::slice::from_ref(&profile),
            Some("api"),
            None,
            None,
        )
        .unwrap();
    assert_eq!(saved.agent_default_profile.as_deref(), Some("api"));
    let saved = store
        .save_config_with_profiles(&input, &[cli()], None, Some(&saved.digest))
        .unwrap();
    assert_eq!(saved.agent_default_profile.as_deref(), Some("api"));
    let saved = store
        .save_config_with_profiles_and_editor(
            &input,
            &[cli()],
            Some("api"),
            &ExternalEditorConfig::default(),
            Some(&saved.digest),
        )
        .unwrap();
    let saved = store.save_config(&input, Some(&saved.digest)).unwrap();
    assert_eq!(saved.agent_default_profile.as_deref(), Some("api"));
    assert_eq!(
        store.api_agent_profiles().unwrap(),
        std::slice::from_ref(&profile)
    );

    let before = fs::read(store.config_path()).unwrap();
    let bad = [
        ApiAgentProfile {
            id: " cli ".into(),
            ..profile.clone()
        },
        ApiAgentProfile {
            base_url: "https://".into(),
            ..profile.clone()
        },
        ApiAgentProfile {
            base_url: "file:///tmp/test".into(),
            ..profile.clone()
        },
        ApiAgentProfile {
            format: "other".into(),
            ..profile.clone()
        },
        ApiAgentProfile {
            temperature: Some(f64::NAN),
            ..profile.clone()
        },
        ApiAgentProfile {
            max_tokens: Some(0),
            ..profile.clone()
        },
        ApiAgentProfile {
            max_steps: Some(33),
            ..profile.clone()
        },
        ApiAgentProfile {
            reasoning_effort: Some("unknown".into()),
            ..profile.clone()
        },
        ApiAgentProfile {
            proxy: Some(AgentProxyConfig {
                mode: "force_proxy".into(),
                url: Some("file:///tmp/proxy".into()),
                profile: None,
            }),
            ..profile.clone()
        },
        ApiAgentProfile {
            proxy: Some(AgentProxyConfig {
                mode: "force_proxy".into(),
                url: Some("http://user:pass@127.0.0.1:8080".into()),
                profile: None,
            }),
            ..profile.clone()
        },
    ];
    for invalid in bad {
        assert!(
            store
                .save_config_with_all_profiles(&input, &[cli()], &[invalid], None, None, None)
                .is_err()
        );
        assert_eq!(fs::read(store.config_path()).unwrap(), before);
    }
    assert!(
        store
            .save_config_with_all_profiles(
                &input,
                &[cli()],
                &[profile],
                Some("missing"),
                None,
                None
            )
            .is_err()
    );
    assert_eq!(fs::read(store.config_path()).unwrap(), before);
}

#[test]
fn base_url_update_preserves_existing_fields_and_creates_new_entries() {
    let (_root, store, _input) = store();
    let path = store.config_path();
    fs::write(
        &path,
        r#"# Top comment
[agent]
# Profile comment
[[agent.api_profiles]]
id = "api"
name = "Custom name"
format = "openai"
base_url = "http://127.0.0.1:8080/v1" # Keep endpoint comment
model = "test-model"
proxy = { mode = "force_proxy", url = "socks5h://127.0.0.1:1080", extension = "keep-proxy" }
reasoning_effort = "low"
temperature = 0.2
max_tokens = 4096
max_steps = 8
unknown_flag = "stay"
"#,
    )
    .unwrap();
    let seed = ApiAgentProfile {
        id: "api".into(),
        name: "New name".into(),
        format: "openai".into(),
        base_url: "http://127.0.0.1:9090/v1".into(),
        model: "other-model".into(),
        proxy: None,
        reasoning_effort: None,
        temperature: None,
        max_tokens: None,
        max_steps: None,
    };
    store.update_api_agent_profile_base_url(&seed).unwrap();
    let contents = fs::read_to_string(&path).unwrap();
    for preserved in [
        "# Top comment",
        "# Profile comment",
        "name = \"Custom name\"",
        "# Keep endpoint comment",
        "model = \"test-model\"",
        "extension = \"keep-proxy\"",
        "reasoning_effort = \"low\"",
        "temperature = 0.2",
        "max_tokens = 4096",
        "max_steps = 8",
        "unknown_flag = \"stay\"",
    ] {
        assert!(
            contents.contains(preserved),
            "missing {preserved}: {contents}"
        );
    }
    assert!(contents.contains("base_url = \"http://127.0.0.1:9090/v1\""));

    let new_seed = ApiAgentProfile {
        id: "openai".into(),
        name: "OpenAI".into(),
        format: "openai".into(),
        base_url: "https://openai.example/v1".into(),
        model: "gpt-5.2".into(),
        ..seed.clone()
    };
    store.update_api_agent_profile_base_url(&new_seed).unwrap();
    let profiles = store.api_agent_profiles().unwrap();
    assert_eq!(profiles.len(), 2);
    let existing = profiles.iter().find(|p| p.id == "api").unwrap();
    assert_eq!(existing.name, "Custom name");
    assert_eq!(existing.base_url, "http://127.0.0.1:9090/v1");
    assert_eq!(existing.model, "test-model");
    assert_eq!(existing.reasoning_effort.as_deref(), Some("low"));
    assert_eq!(existing.temperature, Some(0.2));
    assert_eq!(existing.max_tokens, Some(4096));
    assert_eq!(existing.max_steps, Some(8));
    let proxy = existing.proxy.as_ref().unwrap();
    assert_eq!(proxy.mode, "force_proxy");
    assert_eq!(proxy.url.as_deref(), Some("socks5h://127.0.0.1:1080"));
    let created = profiles.iter().find(|p| p.id == "openai").unwrap();
    assert_eq!(created.name, "OpenAI");
    assert_eq!(created.base_url, "https://openai.example/v1");
    assert_eq!(created.model, "gpt-5.2");

    let before = fs::read(&path).unwrap();
    let bad = ApiAgentProfile {
        base_url: "https://".into(),
        ..new_seed
    };
    assert_eq!(
        store
            .update_api_agent_profile_base_url(&bad)
            .unwrap_err()
            .to_string(),
        "agent.invalid_config"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn model_and_effort_update_preserves_fields_comments_and_handles_removal() {
    let (_root, store, _input) = store();
    let path = store.config_path();
    fs::write(
        &path,
        r#"# Top comment
[agent]
# Profile comment
[[agent.api_profiles]]
id = "api"
name = "Custom name"
format = "openai"
base_url = "http://127.0.0.1:8080/v1" # Keep endpoint comment
model = "old-model" # Keep model comment
proxy = { mode = "force_proxy", url = "socks5h://127.0.0.1:1080", extension = "keep-proxy" }
# Effort note
reasoning_effort = "low" # Keep effort comment
temperature = 0.2
max_tokens = 4096
max_steps = 8
unknown_flag = "stay"
"#,
    )
    .unwrap();
    let seed = ApiAgentProfile {
        id: "api".into(),
        name: "Ignored name".into(),
        format: "openai".into(),
        base_url: "http://127.0.0.1:9999/v1".into(),
        model: "new-model".into(),
        proxy: None,
        reasoning_effort: Some("high".into()),
        temperature: None,
        max_tokens: None,
        max_steps: None,
    };
    store
        .update_api_agent_profile_model_and_effort(&seed)
        .unwrap();
    let contents = fs::read_to_string(&path).unwrap();
    for preserved in [
        "# Top comment",
        "# Profile comment",
        "name = \"Custom name\"",
        "base_url = \"http://127.0.0.1:8080/v1\" # Keep endpoint comment",
        "model = \"new-model\" # Keep model comment",
        "extension = \"keep-proxy\"",
        "# Effort note",
        "reasoning_effort = \"high\" # Keep effort comment",
        "temperature = 0.2",
        "max_tokens = 4096",
        "max_steps = 8",
        "unknown_flag = \"stay\"",
    ] {
        assert!(
            contents.contains(preserved),
            "missing {preserved}: {contents}"
        );
    }

    // Setting reasoning_effort to None removes the key while preserving comments.
    let cleared = ApiAgentProfile {
        reasoning_effort: None,
        ..seed.clone()
    };
    store
        .update_api_agent_profile_model_and_effort(&cleared)
        .unwrap();
    let contents_after = fs::read_to_string(&path).unwrap();
    assert!(
        !contents_after.contains("reasoning_effort"),
        "reasoning_effort key should be removed: {contents_after}"
    );
    for preserved in [
        "# Top comment",
        "# Effort note",
        "# Keep effort comment",
        "base_url = \"http://127.0.0.1:8080/v1\"",
        "temperature = 0.2",
        "max_tokens = 4096",
        "max_steps = 8",
        "unknown_flag = \"stay\"",
    ] {
        assert!(
            contents_after.contains(preserved),
            "missing after removal {preserved}: {contents_after}"
        );
    }

    // Creates a canonical entry when builtin profile is absent.
    let builtin = ApiAgentProfile {
        id: "anthropic".into(),
        name: "Anthropic".into(),
        format: "anthropic".into(),
        base_url: "https://api.anthropic.com/v1".into(),
        model: "claude-opus-4-6".into(),
        reasoning_effort: Some("medium".into()),
        ..seed.clone()
    };
    store
        .update_api_agent_profile_model_and_effort(&builtin)
        .unwrap();
    let profiles = store.api_agent_profiles().unwrap();
    let created = profiles.iter().find(|p| p.id == "anthropic").unwrap();
    assert_eq!(created.name, "Anthropic");
    assert_eq!(created.model, "claude-opus-4-6");
    assert_eq!(created.reasoning_effort.as_deref(), Some("medium"));

    // Invalid effort leaves disk untouched.
    let before = fs::read(&path).unwrap();
    let bad = ApiAgentProfile {
        reasoning_effort: Some("turbo".into()),
        ..builtin
    };
    assert_eq!(
        store
            .update_api_agent_profile_model_and_effort(&bad)
            .unwrap_err()
            .to_string(),
        "agent.invalid_config"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn is_local_http_endpoint_matches_http_and_https_loopback_only() {
    for ok in [
        "http://127.0.0.1:11434/v1",
        "https://127.0.0.2/v1",
        "http://127.255.255.254:8080",
        "http://localhost:11434/v1",
        "https://LOCALHOST/v1",
        "http://[::1]:11434/v1",
        "https://[::1]/v1",
    ] {
        assert!(is_local_http_endpoint(ok), "expected local: {ok}");
    }
    for bad in [
        "https://api.openai.com/v1",
        "http://localhost.evil.com/v1",
        "http://localhost@evil.com/v1",
        "http://127.0.0.1.nip.io/v1",
        "ftp://localhost/v1",
        "http://[::2]:8080/v1",
    ] {
        assert!(!is_local_http_endpoint(bad), "expected remote: {bad}");
    }
}

#[test]
fn remove_table_key_preserving_comments_handles_last_key_and_crlf() {
    let raw_lf = "[t]\na = 1\n# leading comment\nlast = 2 # inline note\n";
    let mut doc: DocumentMut = raw_lf.parse().unwrap();
    remove_table_key_preserving_comments(doc["t"].as_table_mut().unwrap(), "last");
    let out_lf = doc.to_string();
    assert!(out_lf.contains("a = 1\n"), "{out_lf:?}");
    assert!(!out_lf.contains("a = 1#"), "{out_lf:?}");
    assert!(out_lf.contains("# leading comment"), "{out_lf:?}");
    assert!(out_lf.contains("# inline note"), "{out_lf:?}");
    assert!(out_lf.parse::<DocumentMut>().is_ok(), "{out_lf:?}");

    let raw_crlf = "[t]\r\na = 1\r\n# above\r\nlast = 2 # trail\r\n";
    let mut doc_crlf: DocumentMut = raw_crlf.parse().unwrap();
    let orig_a_eol = if doc_crlf.to_string().contains("a = 1\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    remove_table_key_preserving_comments(doc_crlf["t"].as_table_mut().unwrap(), "last");
    let out_crlf = doc_crlf.to_string();
    assert!(
        out_crlf.contains(&format!("a = 1{orig_a_eol}")),
        "{out_crlf:?}"
    );
    assert!(!out_crlf.contains("a = 1#"), "{out_crlf:?}");
    assert!(out_crlf.contains("# above"), "{out_crlf:?}");
    assert!(out_crlf.contains("# trail"), "{out_crlf:?}");
    assert!(out_crlf.parse::<DocumentMut>().is_ok(), "{out_crlf:?}");

    // Direct CRLF decor preservation on key prefix/suffix.
    let mut doc_decor: DocumentMut = "[t]\na = 1\nlast = 2\n".parse().unwrap();
    doc_decor["t"]
        .as_table_mut()
        .unwrap()
        .key_mut("last")
        .unwrap()
        .leaf_decor_mut()
        .set_prefix("# crlf-above\r\n");
    doc_decor["t"]["last"]
        .as_value_mut()
        .unwrap()
        .decor_mut()
        .set_suffix(" # crlf-trail\r\n");
    remove_table_key_preserving_comments(doc_decor["t"].as_table_mut().unwrap(), "last");
    let preserved_suffix = doc_decor["t"]["a"]
        .as_value()
        .unwrap()
        .decor()
        .suffix()
        .and_then(|s| s.as_str())
        .unwrap();
    assert_eq!(preserved_suffix, "\r\n# crlf-above\r\n# crlf-trail");
    let out_decor = doc_decor.to_string();
    assert!(!out_decor.contains("a = 1#"), "{out_decor:?}");
    assert!(out_decor.contains("# crlf-above"), "{out_decor:?}");
    assert!(out_decor.contains("# crlf-trail"), "{out_decor:?}");
    assert!(out_decor.parse::<DocumentMut>().is_ok(), "{out_decor:?}");
}
