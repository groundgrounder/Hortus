// Hortus - Configuration persistence integration tests
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use hortus_config::{Directories, Store};
use std::fs;

#[test]
fn save_agent_default_profile_updates_both_pools_and_preserves_comments() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg_dir = tmp.path().join("config");
    fs::create_dir_all(&cfg_dir).unwrap();
    let path = cfg_dir.join("config.toml");
    fs::write(
        &path,
        r#"# Top comment
font_size = 15.0
default_view = "reading"
extra_top = "kept"

[agent]
# Keep agent comment
default_profile = "omp"
unknown_agent_key = true
api_key = "sk-leak-agent"

[[agent.profiles]]
id = "omp"
name = "OMP"
command = "omp"
args = ["--acp"]
env = { FOO = "bar" }
api_key = "sk-leak-cli"

[[agent.profiles]]
id = "codex"
name = "Codex"
command = "codex"
adapter = "codex"

[[agent.api_profiles]]
id = "myapi"
name = "My API"
format = "openai"
base_url = "https://api.example.com/v1"
model = "m1"
api_key = "sk-leak-api"
"#,
    )
    .unwrap();
    let store = Store::open(Directories {
        config: cfg_dir,
        cache: tmp.path().join("cache"),
        data: tmp.path().join("data"),
    })
    .unwrap();

    // Switching to CLI profile succeeds and preserves every field, comment, and unknown key.
    store.save_agent_default_profile("codex").unwrap();
    let after_cli = fs::read_to_string(&path).unwrap();
    for expected in [
        "# Top comment",
        "extra_top = \"kept\"",
        "# Keep agent comment",
        "default_profile = \"codex\"",
        "unknown_agent_key = true",
        "command = \"omp\"",
        "args = [\"--acp\"]",
        "FOO = \"bar\"",
        "[[agent.api_profiles]]",
        "id = \"myapi\"",
    ] {
        assert!(
            after_cli.contains(expected),
            "missing {expected:?} in:\n{after_cli}"
        );
    }
    assert!(!after_cli.contains("api_key"));
    assert!(!after_cli.contains("sk-leak"));

    // Switching to API profile works too.
    store.save_agent_default_profile("myapi").unwrap();
    assert_eq!(
        store
            .editable_config()
            .unwrap()
            .agent_default_profile
            .as_deref(),
        Some("myapi")
    );

    // Unknown or empty ids are rejected atomically.
    assert_eq!(
        store
            .save_agent_default_profile("missing")
            .unwrap_err()
            .to_string(),
        "agent.profile_invalid"
    );
    assert_eq!(
        store
            .save_agent_default_profile("")
            .unwrap_err()
            .to_string(),
        "agent.profile_invalid"
    );
    assert_eq!(
        store
            .editable_config()
            .unwrap()
            .agent_default_profile
            .as_deref(),
        Some("myapi")
    );
}
