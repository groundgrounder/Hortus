//! Built-in API profiles store endpoint settings only. Credentials are supplied at runtime.

use crate::{
    AgentProfile, AgentProxyConfig, EditableConfig, EditableConfigInput, ExternalEditorConfig,
    Store, set_profile_position, set_value,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, TableLike, Value};
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApiProviderPreset {
    pub id: &'static str,
    pub display_name: &'static str,
    pub format: &'static str,
    pub base_url: &'static str,
    pub models: &'static [&'static str],
    pub is_local: bool,
}

pub const API_PROVIDER_PRESETS: [ApiProviderPreset; 7] = [
    ApiProviderPreset {
        id: "deepseek",
        display_name: "DeepSeek",
        format: "openai",
        base_url: "https://api.deepseek.com/v1",
        models: &["deepseek-flash", "deepseek-v4-pro"],
        is_local: false,
    },
    ApiProviderPreset {
        id: "openai",
        display_name: "OpenAI",
        format: "openai",
        base_url: "https://api.openai.com/v1",
        models: &["gpt-5.2", "gpt-5-mini", "o4-mini"],
        is_local: false,
    },
    ApiProviderPreset {
        id: "anthropic",
        display_name: "Anthropic",
        format: "anthropic",
        base_url: "https://api.anthropic.com/v1",
        models: &["claude-sonnet-4-6", "claude-opus-4-6", "claude-haiku-4-5"],
        is_local: false,
    },
    ApiProviderPreset {
        id: "google",
        display_name: "Google AI Studio",
        format: "openai",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        models: &["gemini-2.5-pro", "gemini-2.5-flash"],
        is_local: false,
    },
    ApiProviderPreset {
        id: "openrouter",
        display_name: "OpenRouter",
        format: "openai",
        base_url: "https://openrouter.ai/api/v1",
        models: &[
            "anthropic/claude-sonnet-4.6",
            "openai/gpt-5.2",
            "deepseek/deepseek-r1",
        ],
        is_local: false,
    },
    ApiProviderPreset {
        id: "siliconflow",
        display_name: "SiliconFlow",
        format: "openai",
        base_url: "https://api.siliconflow.cn/v1",
        models: &["deepseek-ai/DeepSeek-V3", "Qwen/Qwen3-235B"],
        is_local: false,
    },
    ApiProviderPreset {
        id: "ollama",
        display_name: "Ollama",
        format: "openai",
        base_url: "http://127.0.0.1:11434/v1",
        models: &["qwen3:32b", "llama3.3:70b"],
        is_local: true,
    },
];

pub fn api_provider_presets() -> &'static [ApiProviderPreset] {
    &API_PROVIDER_PRESETS
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApiAgentProfile {
    pub id: String,
    pub name: String,
    pub format: String,
    pub base_url: String,
    pub model: String,
    pub proxy: Option<AgentProxyConfig>,
    pub reasoning_effort: Option<String>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub max_steps: Option<u32>,
}

fn invalid() -> io::Error {
    io::Error::other("agent.invalid_config")
}

impl ApiAgentProfile {
    pub(crate) fn normalized(&self) -> io::Result<Self> {
        let mut profile = self.clone();
        for field in [
            &mut profile.id,
            &mut profile.name,
            &mut profile.model,
            &mut profile.base_url,
        ] {
            *field = field.trim().into();
            if field.is_empty() || field.contains(['\0', '\r', '\n']) {
                return Err(invalid());
            }
        }
        let url = Url::parse(&profile.base_url).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !matches!(profile.format.as_str(), "openai" | "anthropic")
            || profile
                .reasoning_effort
                .as_deref()
                .is_some_and(|value| !matches!(value, "low" | "medium" | "high"))
            || profile
                .temperature
                .is_some_and(|value| !(0.0..=2.0).contains(&value))
            || profile.max_tokens == Some(0)
            || profile
                .max_steps
                .is_some_and(|value| !(1..=32).contains(&value))
        {
            return Err(invalid());
        }
        if let Some(proxy) = &mut profile.proxy {
            validate_proxy(proxy)?;
        }
        Ok(profile)
    }
}

pub(crate) fn validate_proxy(proxy: &mut AgentProxyConfig) -> io::Result<()> {
    for text in [&mut proxy.url, &mut proxy.profile].into_iter().flatten() {
        *text = text.trim().into();
        if text.is_empty() || text.contains(['\0', '\r', '\n']) {
            return Err(invalid());
        }
    }
    match proxy.mode.as_str() {
        "follow" | "force_direct" if proxy.url.is_none() => Ok(()),
        "force_proxy" if proxy.url.is_some() || proxy.profile.is_some() => {
            if let Some(url) = &proxy.url {
                let proxy_url = Url::parse(url).map_err(|_| invalid())?;
                if !matches!(
                    proxy_url.scheme(),
                    "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h"
                ) || proxy_url.host().is_none()
                    || !proxy_url.username().is_empty()
                    || proxy_url.password().is_some()
                    || !matches!(proxy_url.path(), "" | "/")
                    || proxy_url.query().is_some()
                    || proxy_url.fragment().is_some()
                {
                    return Err(invalid());
                }
            }
            Ok(())
        }
        _ => Err(invalid()),
    }
}

impl Store {
    pub fn api_agent_profiles(&self) -> io::Result<Vec<ApiAgentProfile>> {
        let text = fs::read_to_string(self.config_path())?;
        let document = text.parse::<DocumentMut>().map_err(|_| invalid())?;
        let Some(item) = document
            .get("agent")
            .and_then(|agent| agent.get("api_profiles"))
        else {
            return Ok(Vec::new());
        };
        if item.as_array().is_some_and(toml_edit::Array::is_empty) {
            return Ok(Vec::new());
        }
        item.as_array_of_tables()
            .ok_or_else(invalid)?
            .iter()
            .map(|table| {
                // Deserialize only the declared fields and never surface TOML error text.
                let mut table = table.clone();
                if table
                    .get("proxy")
                    .and_then(Item::as_table_like)
                    .is_some_and(|proxy| {
                        ["mode", "url", "profile"]
                            .iter()
                            .all(|key| !proxy.contains_key(key))
                    })
                {
                    // Preserve undocumented proxy settings on disk when clearing the known mode.
                    table.remove("proxy");
                }
                let profile: ApiAgentProfile =
                    toml_edit::de::from_document(DocumentMut::from(table))
                        .map_err(|_| invalid())?;
                profile.normalized()
            })
            .collect()
    }

    pub fn save_config_with_all_profiles(
        &self,
        input: &EditableConfigInput,
        profiles: &[AgentProfile],
        api_profiles: &[ApiAgentProfile],
        default_profile: Option<&str>,
        external_editor: Option<&ExternalEditorConfig>,
        expected_digest: Option<&str>,
    ) -> io::Result<EditableConfig> {
        self.save_config_inner(
            input,
            profiles,
            Some(api_profiles),
            default_profile,
            external_editor,
            expected_digest,
        )
    }
}

fn profile_id(table: &Table) -> Option<&str> {
    table.get("id")?.as_str().map(str::trim)
}

pub(crate) fn has_api_profile(document: &DocumentMut, id: &str) -> bool {
    document
        .get("agent")
        .and_then(|agent| agent.get("api_profiles"))
        .and_then(Item::as_array_of_tables)
        .is_some_and(|profiles| profiles.iter().any(|table| profile_id(table) == Some(id)))
}

pub(crate) fn api_default(document: &DocumentMut) -> Option<String> {
    let id = document
        .get("agent")?
        .get("default_profile")?
        .as_str()?
        .trim();
    has_api_profile(document, id).then(|| id.to_owned())
}

/// Updates only `base_url` for an existing profile id in place, preserving every other
/// key, comment, and unknown field. Creates a new entry from `profile` when absent.
pub(crate) fn set_api_profile_base_url_in_place(
    document: &mut DocumentMut,
    profile: &ApiAgentProfile,
) -> io::Result<()> {
    if document.get("agent").is_none() {
        document["agent"] = Item::Table(Table::new());
    }
    let agent = document["agent"].as_table_mut().ok_or_else(invalid)?;
    let mut empty_array = false;
    if let Some(item) = agent.get_mut("api_profiles") {
        if let Some(profiles) = item.as_array_of_tables_mut() {
            if let Some(table) = profiles
                .iter_mut()
                .find(|table| profile_id(table) == Some(profile.id.as_str()))
            {
                set_value(table, "base_url", Value::from(profile.base_url.as_str()));
                return Ok(());
            }
        } else if item.as_array().is_some_and(toml_edit::Array::is_empty) {
            empty_array = true;
        } else {
            return Err(invalid());
        }
    }
    if agent
        .get("profiles")
        .and_then(Item::as_array_of_tables)
        .is_some_and(|cli_profiles| {
            cli_profiles.iter().any(|table| {
                table.get("id").and_then(Item::as_str).map(str::trim) == Some(profile.id.as_str())
            })
        })
    {
        return Err(io::Error::other("agent.profile_invalid"));
    }
    if empty_array {
        agent.remove("api_profiles");
    }
    if agent.get("api_profiles").is_none() {
        agent.insert("api_profiles", Item::ArrayOfTables(ArrayOfTables::new()));
    }
    let profiles = agent
        .get_mut("api_profiles")
        .and_then(Item::as_array_of_tables_mut)
        .ok_or_else(invalid)?;
    let mut entry = Table::new();
    for (key, value) in [
        ("id", profile.id.as_str()),
        ("name", profile.name.as_str()),
        ("format", profile.format.as_str()),
        ("base_url", profile.base_url.as_str()),
        ("model", profile.model.as_str()),
    ] {
        entry.insert(key, Item::Value(Value::from(value)));
    }
    profiles.push(entry);
    Ok(())
}

pub(crate) fn update_api_profiles(
    document: &mut DocumentMut,
    profiles: &[ApiAgentProfile],
) -> io::Result<()> {
    if document.get("agent").is_none() {
        if profiles.is_empty() {
            return Ok(());
        }
        document["agent"] = Item::Table(Table::new());
    }
    let agent = document["agent"].as_table_mut().ok_or_else(invalid)?;
    if profiles.is_empty() {
        agent.remove("api_profiles");
        return Ok(());
    }
    let original = agent
        .get_mut("api_profiles")
        .and_then(Item::as_array_of_tables_mut)
        .map(std::mem::take)
        .unwrap_or_default();
    let reordered = original
        .iter()
        .map(profile_id)
        .ne(profiles.iter().map(|profile| Some(profile.id.as_str())));
    let positions: Vec<_> = original.iter().filter_map(Table::position).collect();
    let mut by_id: BTreeMap<_, _> = original
        .into_iter()
        .filter_map(|table| Some((profile_id(&table)?.to_owned(), table)))
        .collect();
    let mut entries = ArrayOfTables::new();
    for (index, profile) in profiles.iter().enumerate() {
        let mut entry = by_id.remove(&profile.id).unwrap_or_default();
        for (key, value) in [
            ("id", profile.id.as_str()),
            ("name", profile.name.as_str()),
            ("format", profile.format.as_str()),
            ("base_url", profile.base_url.as_str()),
            ("model", profile.model.as_str()),
        ] {
            set_value(&mut entry, key, Value::from(value));
        }
        optional(
            &mut entry,
            "reasoning_effort",
            profile.reasoning_effort.as_deref().map(Value::from),
        );
        optional(
            &mut entry,
            "temperature",
            profile.temperature.map(Value::from),
        );
        optional(
            &mut entry,
            "max_tokens",
            profile
                .max_tokens
                .map(|value| Value::from(i64::from(value))),
        );
        optional(
            &mut entry,
            "max_steps",
            profile.max_steps.map(|value| Value::from(i64::from(value))),
        );
        if let Some(proxy) = &profile.proxy {
            if !entry.get("proxy").is_some_and(Item::is_table_like) {
                entry["proxy"] = Item::Table(Table::new());
            }
            let table = entry["proxy"].as_table_like_mut().unwrap();
            set_value(table, "mode", Value::from(proxy.mode.as_str()));
            optional(table, "url", proxy.url.as_deref().map(Value::from));
            optional(table, "profile", proxy.profile.as_deref().map(Value::from));
        } else if let Some(table) = entry.get_mut("proxy").and_then(Item::as_table_like_mut) {
            for key in ["mode", "url", "profile"] {
                table.remove(key);
            }
            if table.is_empty() {
                entry.remove("proxy");
            }
        }
        if reordered && let Some(&position) = positions.get(index).or_else(|| positions.last()) {
            set_profile_position(&mut entry, position);
        }
        entries.push(entry);
    }
    agent["api_profiles"] = Item::ArrayOfTables(entries);
    Ok(())
}

/// Updates only `model` and `reasoning_effort` for an existing profile id in place, preserving
/// every other key, comment, and unknown field. Removes `reasoning_effort` when `None` (keeping
/// any attached comments). Creates a new entry from `profile` when absent.
pub(crate) fn set_api_profile_model_and_effort_in_place(
    document: &mut DocumentMut,
    profile: &ApiAgentProfile,
) -> io::Result<()> {
    if document.get("agent").is_none() {
        document["agent"] = Item::Table(Table::new());
    }
    let agent = document["agent"].as_table_mut().ok_or_else(invalid)?;
    let mut empty_array = false;
    if let Some(item) = agent.get_mut("api_profiles") {
        if let Some(profiles) = item.as_array_of_tables_mut() {
            if let Some(table) = profiles
                .iter_mut()
                .find(|table| profile_id(table) == Some(profile.id.as_str()))
            {
                set_value(table, "model", Value::from(profile.model.as_str()));
                if let Some(effort) = profile.reasoning_effort.as_deref() {
                    set_value(table, "reasoning_effort", Value::from(effort));
                } else {
                    remove_table_key_preserving_comments(table, "reasoning_effort");
                }
                return Ok(());
            }
        } else if item.as_array().is_some_and(toml_edit::Array::is_empty) {
            empty_array = true;
        } else {
            return Err(invalid());
        }
    }
    if agent
        .get("profiles")
        .and_then(Item::as_array_of_tables)
        .is_some_and(|cli_profiles| {
            cli_profiles.iter().any(|table| {
                table.get("id").and_then(Item::as_str).map(str::trim) == Some(profile.id.as_str())
            })
        })
    {
        return Err(io::Error::other("agent.profile_invalid"));
    }
    if empty_array {
        agent.remove("api_profiles");
    }
    if agent.get("api_profiles").is_none() {
        agent.insert("api_profiles", Item::ArrayOfTables(ArrayOfTables::new()));
    }
    let profiles = agent
        .get_mut("api_profiles")
        .and_then(Item::as_array_of_tables_mut)
        .ok_or_else(invalid)?;
    let mut entry = Table::new();
    for (key, value) in [
        ("id", profile.id.as_str()),
        ("name", profile.name.as_str()),
        ("format", profile.format.as_str()),
        ("base_url", profile.base_url.as_str()),
        ("model", profile.model.as_str()),
    ] {
        entry.insert(key, Item::Value(Value::from(value)));
    }
    if let Some(effort) = profile.reasoning_effort.as_deref() {
        entry.insert("reasoning_effort", Item::Value(Value::from(effort)));
    }
    profiles.push(entry);
    Ok(())
}

fn remove_table_key_preserving_comments(table: &mut Table, key: &str) {
    let Some((name, item)) = table.get_key_value(key) else {
        return;
    };
    let prefix = name
        .leaf_decor()
        .prefix()
        .and_then(|s| s.as_str())
        .unwrap_or_default();
    let suffix = item
        .as_value()
        .and_then(|v| v.decor().suffix())
        .and_then(|s| s.as_str())
        .unwrap_or_default();
    let mut comments = prefix.trim_end_matches([' ', '\t']).to_owned();
    if suffix.contains('#') {
        comments.push_str(suffix.trim_start());
        comments.push('\n');
    }
    let next = table
        .iter()
        .skip_while(|(k, _)| *k != key)
        .skip(1)
        .find(|(_, v)| v.is_value())
        .map(|(k, _)| k.to_owned());
    table.remove(key);
    if !comments.contains('#') {
        return;
    }
    if let Some(mut next_key) = next.as_deref().and_then(|k| table.key_mut(k)) {
        let decor = next_key.leaf_decor_mut();
        comments.push_str(decor.prefix().and_then(|s| s.as_str()).unwrap_or_default());
        decor.set_prefix(comments);
    } else if let Some(prev_key_name) = table
        .iter()
        .filter(|(_, v)| v.is_value())
        .last()
        .map(|(k, _)| k.to_owned())
        && let Some(val) = table.get_mut(&prev_key_name).and_then(Item::as_value_mut)
    {
        let existing = val
            .decor()
            .suffix()
            .and_then(|s| s.as_str())
            .unwrap_or_default()
            .to_owned();
        let trailing = if existing.is_empty() || existing.ends_with('\n') {
            format!("{existing}{comments}")
        } else {
            format!("{existing}\n{comments}")
        };
        val.decor_mut().set_suffix(trailing);
    }
}

fn optional(table: &mut dyn TableLike, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        set_value(table, key, value);
    } else {
        table.remove(key);
    }
}

pub(crate) fn strip_api_keys(document: &mut DocumentMut) {
    document.remove("api_key");
    if let Some(agent) = document.get_mut("agent").and_then(Item::as_table_like_mut) {
        agent.remove("api_key");
        if let Some(profiles) = agent.get_mut("api_profiles") {
            strip_keys(profiles);
        }
        if let Some(profiles) = agent.get_mut("profiles") {
            strip_keys(profiles);
        }
    }
}

fn strip_keys(item: &mut Item) {
    if let Some(tables) = item.as_array_of_tables_mut() {
        for table in tables.iter_mut() {
            strip_keys_in_table(table);
        }
    } else if let Some(table) = item.as_table_like_mut() {
        strip_keys_in_table(table);
    } else if let Some(array) = item.as_array_mut() {
        for value in array.iter_mut() {
            let mut child = Item::Value(value.clone());
            strip_keys(&mut child);
            *value = child.into_value().unwrap();
        }
    }
}

fn strip_keys_in_table(table: &mut dyn TableLike) {
    table.remove("api_key");
    for (_, child) in table.iter_mut() {
        strip_keys(child);
    }
}

#[cfg(test)]
mod tests {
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
}
