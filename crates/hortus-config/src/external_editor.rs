//! Shared external editor presets, configuration validation, zero-shell argv
//! template expansion, and read-only executable probing.

use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

/// External editor configuration persisted in `config.toml` under `[external_editor]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalEditorConfig {
    /// `"vscode"` | `"cursor"` | `"zed"` | `"subl"` | `"xcode"` | `"custom"` | `None` (system default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Executable name in `PATH` or absolute path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Zero-shell argv template supporting `{file}`, `{line}`, `{end_line}`, `{col}`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
}

impl ExternalEditorConfig {
    /// True when an explicit external editor (preset or custom) is configured.
    pub fn is_configured(&self) -> bool {
        let preset = self
            .preset
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("system"));
        let command = self
            .command
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let has_args = self.args.iter().any(|arg| !arg.trim().is_empty());
        preset.is_some() || command.is_some() || has_args
    }

    /// Returns the built-in preset matching `self.preset`, if any.
    pub fn built_in_preset(&self) -> Option<&'static ExternalEditorPreset> {
        let id = self.preset.as_deref()?.trim();
        external_editor_preset(id)
    }

    /// Effective command string (explicit command overrides built-in preset default).
    pub fn effective_command(&self) -> Option<String> {
        if let Some(cmd) = self
            .command
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return Some(cmd.to_owned());
        }
        self.built_in_preset()
            .map(|preset| preset.command.to_owned())
    }

    /// Effective args template (explicit non-empty args override built-in preset default).
    pub fn effective_args(&self) -> Vec<String> {
        if !self.args.is_empty() {
            return self.args.clone();
        }
        self.built_in_preset()
            .map(|preset| {
                preset
                    .args
                    .iter()
                    .map(|value| (*value).to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Built-in external editor preset definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalEditorPreset {
    pub id: &'static str,
    pub display_name: &'static str,
    pub command: &'static str,
    /// Default argv template with line/column placeholders.
    pub args: &'static [&'static str],
    /// Default argv template when opening a file without a line number.
    pub args_without_line: &'static [&'static str],
    /// Fallback macOS `.app` bundle CLI binary locations (never executed during probe).
    pub macos_app_paths: &'static [&'static str],
}

pub const EXTERNAL_EDITOR_PRESETS: &[ExternalEditorPreset] = &[
    ExternalEditorPreset {
        id: "vscode",
        display_name: "VS Code",
        command: "code",
        args: &["--goto", "{file}:{line}:{col}"],
        args_without_line: &["{file}"],
        macos_app_paths: &[
            "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code",
            "~/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code",
        ],
    },
    ExternalEditorPreset {
        id: "cursor",
        display_name: "Cursor",
        command: "cursor",
        args: &["--goto", "{file}:{line}:{col}"],
        args_without_line: &["{file}"],
        macos_app_paths: &[
            "/Applications/Cursor.app/Contents/Resources/app/bin/cursor",
            "~/Applications/Cursor.app/Contents/Resources/app/bin/cursor",
        ],
    },
    ExternalEditorPreset {
        id: "zed",
        display_name: "Zed",
        command: "zed",
        args: &["{file}:{line}:{col}"],
        args_without_line: &["{file}"],
        macos_app_paths: &[
            "/Applications/Zed.app/Contents/MacOS/cli",
            "~/Applications/Zed.app/Contents/MacOS/cli",
        ],
    },
    ExternalEditorPreset {
        id: "subl",
        display_name: "Sublime Text",
        command: "subl",
        args: &["{file}:{line}:{col}"],
        args_without_line: &["{file}"],
        macos_app_paths: &[
            "/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl",
            "~/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl",
        ],
    },
    ExternalEditorPreset {
        id: "xcode",
        display_name: "Xcode",
        command: "xed",
        args: &["--line", "{line}", "{file}"],
        args_without_line: &["{file}"],
        macos_app_paths: &[
            "/usr/bin/xed",
            "/Applications/Xcode.app/Contents/Developer/usr/bin/xed",
        ],
    },
];

pub fn external_editor_preset(id: &str) -> Option<&'static ExternalEditorPreset> {
    let trimmed = id.trim();
    EXTERNAL_EDITOR_PRESETS
        .iter()
        .find(|preset| preset.id.eq_ignore_ascii_case(trimmed))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalEditorStatus {
    pub configured: bool,
    pub available: bool,
    pub executable: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalEditorLaunch {
    pub executable: String,
    pub args: Vec<String>,
}

/// Normalizes and validates an `ExternalEditorConfig` prior to persistence or launch.
pub fn validate_external_editor_config(
    config: &ExternalEditorConfig,
) -> Result<ExternalEditorConfig, &'static str> {
    if !config.is_configured() {
        return Ok(ExternalEditorConfig::default());
    }

    let raw_preset = config
        .preset
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let preset_id = match raw_preset {
        None => Some("custom".to_owned()),
        Some(value) if value.eq_ignore_ascii_case("system") => None,
        Some(value) if value.eq_ignore_ascii_case("custom") => Some("custom".to_owned()),
        Some(value) => {
            if let Some(found) = external_editor_preset(value) {
                Some(found.id.to_owned())
            } else {
                return Err("external_editor.preset_invalid");
            }
        }
    };

    let built_in = preset_id.as_deref().and_then(external_editor_preset);
    let command = config
        .command
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| built_in.map(|preset| preset.command.to_owned()))
        .unwrap_or_default();

    if command.is_empty() {
        return Err("external_editor.command_missing");
    }
    if command.contains('\0') {
        return Err("external_editor.invalid_argument");
    }
    if command.contains('/') && !Path::new(&command).is_absolute() {
        return Err("external_editor.command_not_absolute");
    }

    let args = if !config.args.is_empty() {
        config.args.clone()
    } else if let Some(preset) = built_in {
        preset
            .args
            .iter()
            .map(|value| (*value).to_owned())
            .collect()
    } else {
        Vec::new()
    };

    if args.iter().any(|arg| arg.contains('\0')) {
        return Err("external_editor.invalid_argument");
    }
    if !args.iter().any(|arg| arg.contains("{file}")) {
        return Err("external_editor.file_placeholder_missing");
    }

    Ok(ExternalEditorConfig {
        preset: preset_id,
        command: Some(command),
        args,
    })
}

/// Expands external editor argv template with zero shell interpolation.
///
/// Supports `{file}`, `{line}`, `{end_line}`, and `{col}`.
/// When `line` is `None`, strips line-specific arguments and any dangling flag
/// prefix (such as `--goto` or `--line`) so no literal `{line}` or orphan flag
/// is ever emitted.
pub fn expand_external_editor_args(
    config: &ExternalEditorConfig,
    file: &str,
    line: Option<u32>,
    end_line: Option<u32>,
    col: Option<u32>,
) -> io::Result<Vec<String>> {
    if file.is_empty() || file.contains('\0') || !std::path::Path::new(file).is_absolute() {
        return Err(io::Error::other("external_editor.invalid_argument"));
    }
    let normalized = validate_external_editor_config(config).map_err(io::Error::other)?;
    if !normalized.is_configured() {
        return Err(io::Error::other("external_editor.not_configured"));
    }

    let valid_line = line.filter(|value| *value >= 1);
    let valid_end_line = end_line
        .filter(|value| *value >= 1)
        .map(|end| valid_line.map_or(end, |start| end.max(start)));
    let valid_col = col.filter(|value| *value >= 1);

    // Built-in preset with its default args uses its dedicated line-less template.
    if valid_line.is_none()
        && let Some(preset) = normalized.built_in_preset()
    {
        let uses_default_args = normalized.args.len() == preset.args.len()
            && normalized
                .args
                .iter()
                .zip(preset.args.iter())
                .all(|(a, b)| a == b);
        if uses_default_args {
            return Ok(preset
                .args_without_line
                .iter()
                .map(|arg| arg.replace("{file}", file))
                .collect());
        }
    }

    if let Some(start_line) = valid_line {
        let line_str = start_line.to_string();
        let end_str = valid_end_line.unwrap_or(start_line).to_string();
        let col_str = valid_col.unwrap_or(1).to_string();
        let replacements = [
            ("{file}", file),
            ("{line}", line_str.as_str()),
            ("{end_line}", end_str.as_str()),
            ("{col}", col_str.as_str()),
        ];
        return Ok(normalized
            .args
            .iter()
            .map(|template| {
                let mut expanded = String::with_capacity(template.len());
                let mut rest = template.as_str();
                while let Some(start) = rest.find('{') {
                    let (prefix, placeholder) = rest.split_at(start);
                    if valid_col.is_none()
                        && placeholder.starts_with("{col}")
                        && let Some(prefix) = prefix.strip_suffix(':')
                    {
                        // Omit the optional column suffix and its separator.
                        expanded.push_str(prefix);
                        rest = &placeholder["{col}".len()..];
                    } else {
                        expanded.push_str(prefix);
                        if let Some((value, tail)) = replacements.iter().find_map(|(key, value)| {
                            placeholder.strip_prefix(key).map(|tail| (*value, tail))
                        }) {
                            expanded.push_str(value);
                            rest = tail;
                        } else {
                            expanded.push('{');
                            rest = &placeholder[1..];
                        }
                    }
                }
                expanded.push_str(rest);
                expanded
            })
            .collect());
    }

    // No line number: strip line-only args, dangling flags, and line suffixes attached to `{file}`.
    let mut expanded: Vec<String> = Vec::with_capacity(normalized.args.len());
    for template in &normalized.args {
        let has_file = template.contains("{file}");
        let has_pos = contains_position_placeholder(template);
        if !has_file && has_pos {
            // Drop any immediately preceding standalone line flag (e.g. `--line`, `--goto`, `-l`, `-g`).
            if expanded
                .last()
                .is_some_and(|prev| is_line_flag_prefix(prev))
            {
                expanded.pop();
            }
            continue;
        }
        if has_file && has_pos {
            let cleaned = strip_position_suffixes_around_file(template);
            if expanded
                .last()
                .is_some_and(|prev| is_goto_flag_prefix(prev))
            {
                expanded.pop();
            }
            expanded.push(cleaned.replace("{file}", file));
            continue;
        }
        expanded.push(template.replace("{file}", file));
    }

    Ok(expanded)
}

fn contains_position_placeholder(arg: &str) -> bool {
    arg.contains("{line}") || arg.contains("{end_line}") || arg.contains("{col}")
}

fn is_goto_flag_prefix(arg: &str) -> bool {
    matches!(arg, "--goto" | "-g")
}

fn is_line_flag_prefix(arg: &str) -> bool {
    matches!(
        arg,
        "--line" | "-l" | "--goto" | "-g" | "--column" | "--col" | "-c" | "-n"
    )
}

fn strip_position_suffixes_around_file(template: &str) -> String {
    let mut cleaned = template.to_owned();
    for pattern in [
        ":{line}-{end_line}",
        ":{line}:{col}",
        ":{line}",
        ":{end_line}",
        ":{col}",
        "#L{line}-L{end_line}",
        "#L{line}-{end_line}",
        "#L{line}",
        "+{line}:{col}",
        "+{line}",
        ",{line}",
        "{line}",
        "{end_line}",
        "{col}",
    ] {
        cleaned = cleaned.replace(pattern, "");
    }
    cleaned
}

/// Read-only probe of the external editor executable (never spawns any process).
pub fn probe_external_editor(
    config: &ExternalEditorConfig,
    login_path: Option<&OsStr>,
) -> ExternalEditorStatus {
    let search = crate::default_search_paths(login_path);
    let home = std::env::home_dir();
    probe_external_editor_in(config, Some(&search), home.as_deref())
}

/// Testable read-only probe with explicit search `PATH` and optional home directory.
pub fn probe_external_editor_in(
    config: &ExternalEditorConfig,
    search: Option<&OsStr>,
    home: Option<&Path>,
) -> ExternalEditorStatus {
    if !config.is_configured() {
        return ExternalEditorStatus {
            configured: false,
            available: true,
            executable: None,
            error: None,
        };
    }
    let normalized = match validate_external_editor_config(config) {
        Ok(value) => value,
        Err(key) => {
            return ExternalEditorStatus {
                configured: true,
                available: false,
                executable: None,
                error: Some(key.to_owned()),
            };
        }
    };
    let command = normalized.command.as_deref().unwrap_or_default();
    match resolve_editor_executable(command, normalized.built_in_preset(), search, home) {
        Ok(executable) => ExternalEditorStatus {
            configured: true,
            available: true,
            executable: Some(executable),
            error: None,
        },
        Err(error) => ExternalEditorStatus {
            configured: true,
            available: false,
            executable: None,
            error: Some(error),
        },
    }
}

/// Resolves the external editor executable and expands argv for a target file/location.
pub fn prepare_external_editor_launch(
    config: &ExternalEditorConfig,
    file: &str,
    line: Option<u32>,
    end_line: Option<u32>,
    col: Option<u32>,
    login_path: Option<&OsStr>,
) -> io::Result<ExternalEditorLaunch> {
    let search = crate::default_search_paths(login_path);
    let home = std::env::home_dir();
    prepare_external_editor_launch_in(
        config,
        file,
        line,
        end_line,
        col,
        Some(&search),
        home.as_deref(),
    )
}

pub fn prepare_external_editor_launch_in(
    config: &ExternalEditorConfig,
    file: &str,
    line: Option<u32>,
    end_line: Option<u32>,
    col: Option<u32>,
    search: Option<&OsStr>,
    home: Option<&Path>,
) -> io::Result<ExternalEditorLaunch> {
    let status = probe_external_editor_in(config, search, home);
    if !status.configured {
        return Err(io::Error::other("external_editor.not_configured"));
    }
    let executable = status.executable.ok_or_else(|| {
        io::Error::other(
            status
                .error
                .unwrap_or_else(|| "external_editor.not_found".into()),
        )
    })?;
    let args = expand_external_editor_args(config, file, line, end_line, col)?;
    Ok(ExternalEditorLaunch { executable, args })
}

fn resolve_editor_executable(
    command: &str,
    preset: Option<&ExternalEditorPreset>,
    search: Option<&OsStr>,
    home: Option<&Path>,
) -> Result<String, String> {
    match crate::resolve_executable_in(command, search) {
        Ok(executable) => Ok(executable),
        Err(error) => {
            // If user explicitly provided an absolute path, do not fall back to preset app bundles.
            if command.contains('/') {
                return Err(map_exec_error(&error));
            }
            if let Some(preset) = preset
                && command == preset.command
            {
                for candidate in preset.macos_app_paths {
                    let expanded = expand_tilde(candidate, home);
                    if let Ok(executable) = crate::verified_executable(&expanded) {
                        return Ok(executable);
                    }
                }
            }
            Err(map_exec_error(&error))
        }
    }
}

fn map_exec_error(error: &io::Error) -> String {
    match error.to_string().as_str() {
        "agent.not_found" => "external_editor.not_found".to_owned(),
        "agent.not_executable" => "external_editor.not_executable".to_owned(),
        "agent.command_not_absolute" => "external_editor.command_not_absolute".to_owned(),
        _ => "external_editor.not_found".to_owned(),
    }
}

fn expand_tilde(raw: &str, home: Option<&Path>) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

pub(crate) fn read_external_editor_from_doc(
    document: &toml_edit::DocumentMut,
) -> io::Result<ExternalEditorConfig> {
    let Some(item) = document.get("external_editor") else {
        return Ok(ExternalEditorConfig::default());
    };
    let table = item
        .as_table_like()
        .ok_or_else(|| io::Error::other("external_editor.config_invalid"))?;
    let preset = match table.get("preset") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .ok_or_else(|| io::Error::other("external_editor.config_invalid"))?
                .trim()
                .to_owned(),
        ),
    }
    .filter(|value| !value.is_empty());
    let command = match table.get("command") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .ok_or_else(|| io::Error::other("external_editor.config_invalid"))?
                .trim()
                .to_owned(),
        ),
    }
    .filter(|value| !value.is_empty());
    let mut args = Vec::new();
    if let Some(args_item) = table.get("args") {
        let array = args_item
            .as_array()
            .ok_or_else(|| io::Error::other("external_editor.config_invalid"))?;
        for elem in array.iter() {
            let value = elem
                .as_str()
                .ok_or_else(|| io::Error::other("external_editor.config_invalid"))?;
            args.push(value.to_owned());
        }
    }
    Ok(ExternalEditorConfig {
        preset,
        command,
        args,
    })
}

pub(crate) fn write_external_editor_to_doc(
    document: &mut toml_edit::DocumentMut,
    config: &ExternalEditorConfig,
) -> io::Result<()> {
    let normalized = validate_external_editor_config(config).map_err(io::Error::other)?;
    if !normalized.is_configured() {
        return clear_external_editor_table(document);
    }

    if document.get("external_editor").is_none() {
        document.insert(
            "external_editor",
            toml_edit::Item::Table(toml_edit::Table::new()),
        );
    }
    let table = document
        .get_mut("external_editor")
        .and_then(toml_edit::Item::as_table_mut)
        .ok_or_else(|| io::Error::other("external_editor.config_invalid"))?;
    if let Some(preset) = &normalized.preset {
        crate::set_value(table, "preset", toml_edit::Value::from(preset.as_str()));
    } else {
        table.remove("preset");
    }
    if let Some(command) = &normalized.command {
        crate::set_value(table, "command", toml_edit::Value::from(command.as_str()));
    } else {
        table.remove("command");
    }
    crate::atomic_io::set_array(table, "args", &normalized.args);
    Ok(())
}

fn clear_external_editor_table(document: &mut toml_edit::DocumentMut) -> io::Result<()> {
    fn append_comments(comments: &mut String, raw: Option<&toml_edit::RawString>) {
        for line in raw
            .and_then(toml_edit::RawString::as_str)
            .unwrap_or_default()
            .lines()
        {
            if line.trim_start().starts_with('#') {
                comments.push_str(line);
                comments.push('\n');
            }
        }
    }

    fn append_value_comments(comments: &mut String, value: &toml_edit::Value) {
        append_comments(comments, value.decor().prefix());
        if let Some(array) = value.as_array() {
            for value in array.iter() {
                append_value_comments(comments, value);
            }
            append_comments(comments, Some(array.trailing()));
        }
        append_comments(comments, value.decor().suffix());
    }

    let Some(item) = document.get_mut("external_editor") else {
        return Ok(());
    };
    let table = item
        .as_table_mut()
        .ok_or_else(|| io::Error::other("external_editor.config_invalid"))?;
    let keys: Vec<_> = table
        .iter()
        .filter(|(key, _)| matches!(*key, "preset" | "command" | "args"))
        .map(|(key, _)| key.to_owned())
        .collect();
    let mut comments = String::new();
    let remove_table = table.len() == keys.len();
    if remove_table {
        append_comments(&mut comments, table.decor().prefix());
        append_comments(&mut comments, table.decor().suffix());
    }
    for key in keys {
        if let Some((key, item)) = table.remove_entry(&key) {
            append_comments(&mut comments, key.leaf_decor().prefix());
            if let Some(value) = item.as_value() {
                append_value_comments(&mut comments, value);
            }
        }
    }
    if remove_table {
        document.remove("external_editor");
    } else if !comments.is_empty() {
        let next_key = table
            .iter()
            .find(|(_, item)| item.is_value())
            .map(|(key, _)| key.to_owned());
        if let Some(mut key) = next_key.as_deref().and_then(|key| table.key_mut(key)) {
            let decor = key.leaf_decor_mut();
            comments.push_str(
                decor
                    .prefix()
                    .and_then(|raw| raw.as_str())
                    .unwrap_or_default(),
            );
            decor.set_prefix(comments);
            return Ok(());
        }
    }
    if !comments.is_empty() {
        comments.push_str(document.trailing().as_str().unwrap_or_default());
        document.set_trailing(comments);
    }
    Ok(())
}

#[cfg(test)]
#[path = "external_editor/tests.rs"]
mod tests;
