//! Helpers for `[tui]` configuration, theme selection, and Helix-compatible `themes/*.toml` parsing.

use crate::set_value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use toml_edit::{DocumentMut, Item, Table, Value};

/// Structured `[tui]` configuration read from `config.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TuiConfig {
    pub theme: Option<String>,
    pub default_mode: Option<String>,
    pub graphics_protocol: Option<String>,
    pub osc66_heading_scale: Option<bool>,
    pub language: Option<String>,
    pub keymap: Option<String>,
    pub mouse: Option<bool>,
    pub editor: Option<String>,
}

/// Partial update applied in place to `[tui]` without erasing unspecified keys or comments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TuiConfigPatch {
    pub theme: Option<String>,
    pub default_mode: Option<String>,
    pub graphics_protocol: Option<String>,
    pub osc66_heading_scale: Option<bool>,
    pub language: Option<String>,
    pub keymap: Option<String>,
    pub mouse: Option<bool>,
    pub editor: Option<String>,
}

fn normalize_tui_theme(raw: &str) -> io::Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(['\0', '\r', '\n']) {
        return Err(io::Error::other("config.tui_theme_invalid"));
    }
    Ok(trimmed.to_owned())
}

fn normalize_tui_default_mode(raw: &str) -> io::Result<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "read" | "reading" => Ok("read"),
        "edit" | "live" => Ok("edit"),
        "source" | "src" => Ok("source"),
        _ => Err(io::Error::other("config.tui_default_mode_invalid")),
    }
}

fn normalize_tui_graphics_protocol(raw: &str) -> io::Result<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok("auto"),
        "kitty_unicode" | "kitty" => Ok("kitty_unicode"),
        "ascii" => Ok("ascii"),
        _ => Err(io::Error::other("config.tui_graphics_protocol_invalid")),
    }
}

fn normalize_tui_language(raw: &str) -> io::Result<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "en" | "en-us" | "en_us" => Ok("en"),
        "zh" | "zh-cn" | "zh_cn" | "zh-hans" => Ok("zh"),
        _ => Err(io::Error::other("config.tui_language_invalid")),
    }
}

fn normalize_tui_keymap(raw: &str) -> io::Result<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "default" | "standard" => Ok("default"),
        "vim" => Ok("vim"),
        _ => Err(io::Error::other("config.tui_keymap_invalid")),
    }
}

fn normalize_tui_editor(raw: &str) -> io::Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(['\0', '\r', '\n']) {
        return Err(io::Error::other("config.tui_editor_invalid"));
    }
    Ok(trimmed.to_owned())
}

/// Reads structured `[tui]` settings from an already-parsed TOML document.
pub(crate) fn read_tui_config_from_document(doc: &DocumentMut) -> io::Result<TuiConfig> {
    let Some(tui_item) = doc.get("tui") else {
        return Ok(TuiConfig::default());
    };
    let Some(table) = tui_item.as_table_like() else {
        return Err(io::Error::other("config.tui_invalid"));
    };
    let theme = match table.get("theme") {
        None => None,
        Some(item) => {
            let raw = item
                .as_str()
                .ok_or_else(|| io::Error::other("config.tui_theme_invalid"))?;
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(normalize_tui_theme(trimmed)?)
            }
        }
    };
    let default_mode = match table.get("default_mode") {
        None => None,
        Some(item) => {
            let raw = item
                .as_str()
                .ok_or_else(|| io::Error::other("config.tui_default_mode_invalid"))?;
            if raw.trim().is_empty() {
                None
            } else {
                Some(normalize_tui_default_mode(raw)?.to_owned())
            }
        }
    };
    let graphics_protocol = match table.get("graphics_protocol") {
        None => None,
        Some(item) => {
            let raw = item
                .as_str()
                .ok_or_else(|| io::Error::other("config.tui_graphics_protocol_invalid"))?;
            if raw.trim().is_empty() {
                None
            } else {
                Some(normalize_tui_graphics_protocol(raw)?.to_owned())
            }
        }
    };
    let osc66_heading_scale = match table.get("osc66_heading_scale") {
        None => None,
        Some(item) => Some(
            item.as_bool()
                .ok_or_else(|| io::Error::other("config.tui_osc66_invalid"))?,
        ),
    };
    let language = match table.get("language") {
        None => None,
        Some(item) => {
            let raw = item
                .as_str()
                .ok_or_else(|| io::Error::other("config.tui_language_invalid"))?;
            if raw.trim().is_empty() {
                None
            } else {
                Some(normalize_tui_language(raw)?.to_owned())
            }
        }
    };
    let keymap = match table.get("keymap") {
        None => None,
        Some(item) => {
            let raw = item
                .as_str()
                .ok_or_else(|| io::Error::other("config.tui_keymap_invalid"))?;
            if raw.trim().is_empty() {
                None
            } else {
                Some(normalize_tui_keymap(raw)?.to_owned())
            }
        }
    };
    let mouse = match table.get("mouse") {
        None => None,
        Some(item) => Some(
            item.as_bool()
                .ok_or_else(|| io::Error::other("config.tui_mouse_invalid"))?,
        ),
    };
    let editor = match table.get("editor") {
        None => None,
        Some(item) => {
            let raw = item
                .as_str()
                .ok_or_else(|| io::Error::other("config.tui_editor_invalid"))?;
            if raw.trim().is_empty() {
                None
            } else {
                Some(normalize_tui_editor(raw)?)
            }
        }
    };
    Ok(TuiConfig {
        theme,
        default_mode,
        graphics_protocol,
        osc66_heading_scale,
        language,
        keymap,
        mouse,
        editor,
    })
}

/// Applies a `[tui]` patch in place with pure-English comments when creating `[tui]`.
pub(crate) fn apply_tui_config_patch(
    doc: &mut DocumentMut,
    patch: &TuiConfigPatch,
) -> io::Result<()> {
    let theme = patch
        .theme
        .as_deref()
        .map(normalize_tui_theme)
        .transpose()?;
    let default_mode = patch
        .default_mode
        .as_deref()
        .map(normalize_tui_default_mode)
        .transpose()?;
    let graphics_protocol = patch
        .graphics_protocol
        .as_deref()
        .map(normalize_tui_graphics_protocol)
        .transpose()?;
    let language = patch
        .language
        .as_deref()
        .map(normalize_tui_language)
        .transpose()?;
    let keymap = patch
        .keymap
        .as_deref()
        .map(normalize_tui_keymap)
        .transpose()?;
    let editor = patch
        .editor
        .as_deref()
        .map(normalize_tui_editor)
        .transpose()?;

    if theme.is_none()
        && default_mode.is_none()
        && graphics_protocol.is_none()
        && patch.osc66_heading_scale.is_none()
        && language.is_none()
        && keymap.is_none()
        && patch.mouse.is_none()
        && editor.is_none()
    {
        return Ok(());
    }

    if doc.get("tui").is_none() {
        let mut table = Table::new();
        table.set_implicit(false);
        let prefix = if doc.is_empty() {
            "# Terminal workspace settings.\n"
        } else {
            "\n# Terminal workspace settings.\n"
        };
        table.decor_mut().set_prefix(prefix);
        doc.insert("tui", Item::Table(table));
    }

    let table = doc
        .get_mut("tui")
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| io::Error::other("config.tui_invalid"))?;

    if let Some(theme) = theme {
        set_value(table, "theme", Value::from(theme));
    }
    if let Some(mode) = default_mode {
        set_value(table, "default_mode", Value::from(mode));
    }
    if let Some(proto) = graphics_protocol {
        set_value(table, "graphics_protocol", Value::from(proto));
    }
    if let Some(osc66) = patch.osc66_heading_scale {
        set_value(table, "osc66_heading_scale", Value::from(osc66));
    }
    if let Some(language) = language {
        set_value(table, "language", Value::from(language));
    }
    if let Some(keymap) = keymap {
        set_value(table, "keymap", Value::from(keymap));
    }
    if let Some(mouse) = patch.mouse {
        set_value(table, "mouse", Value::from(mouse));
    }
    if let Some(editor) = editor {
        set_value(table, "editor", Value::from(editor));
    }
    Ok(())
}

/// Reads structured `[tui]` settings from `<config_dir>/config.toml` without creating files.
pub fn read_tui_config_from_config(config_dir: &Path) -> io::Result<TuiConfig> {
    let path = config_dir.join("config.toml");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(TuiConfig::default()),
        Err(err) => return Err(err),
    };
    let text = String::from_utf8(bytes).map_err(|_| io::Error::other("config.invalid_utf8"))?;
    let doc = text
        .parse::<DocumentMut>()
        .map_err(|_| io::Error::other("config.invalid_toml"))?;
    read_tui_config_from_document(&doc)
}

/// Builds a pure-English Helix-compatible custom theme TOML template.
/// Inherited preset colors stay in effect until optional overrides are uncommented.
pub fn custom_theme_template(inherits: &str, palette_entries: &[(&str, &str)]) -> String {
    let inherits_literal = Value::from(inherits).to_string();
    let mut out = String::new();
    out.push_str("# Custom theme for hortus tui (Helix-compatible format).\n");
    out.push_str(
        "# Place under <config_dir>/themes/custom.toml and set theme = \"custom\" in [tui].\n",
    );
    out.push_str(&format!("inherits = {inherits_literal}\n\n"));
    out.push_str("# Uncomment any entries below to override colors from the inherited preset.\n");
    out.push_str("# \"ui.background\" = { bg = \"bg\" }\n");
    out.push_str("# \"ui.panel\" = { bg = \"mantle\" }\n");
    out.push_str("# \"ui.text\" = \"fg\"\n");
    out.push_str("# \"ui.selection\" = { fg = \"accent\" }\n");
    out.push_str("# \"markup.heading\" = { fg = \"heading\", modifiers = [\"bold\"] }\n");
    out.push_str("# \"markup.link.url\" = { fg = \"link\" }\n");
    out.push_str("# \"keyword\" = \"keyword\"\n");
    out.push_str("# \"constant.numeric\" = \"constant\"\n");
    out.push_str("#\n# [palette]\n");
    for (key, hex) in palette_entries {
        let hex_literal = Value::from(*hex).to_string();
        out.push_str(&format!("# {key} = {hex_literal}\n"));
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TuiThemeValue {
    Color(String),
    Style {
        fg: Option<String>,
        bg: Option<String>,
        modifiers: Vec<String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TuiThemeFile {
    pub inherits: Option<String>,
    pub palette: BTreeMap<String, String>,
    pub styles: BTreeMap<String, TuiThemeValue>,
    pub warnings: Vec<String>,
}

/// Maximum custom theme TOML file size accepted from disk (1 MiB).
const MAX_THEME_FILE_BYTES: u64 = 1024 * 1024;

/// Returns `true` when `stem` is a safe single-component custom theme name.
pub fn is_valid_tui_theme_stem(stem: &str) -> bool {
    !stem.is_empty()
        && stem != "."
        && stem != ".."
        && stem.trim() == stem
        && !stem.contains(['/', '\\', '\0'])
        && !stem.chars().any(char::is_control)
}

/// Strips an optional leading `themes/` or `themes\` prefix and case-insensitive `.toml` suffix,
/// rejecting path separators, control characters, empty names, and `.` / `..` components.
pub fn normalize_tui_theme_stem(name: &str) -> Option<String> {
    let trimmed = name.trim();
    let stripped = if trimmed.len() >= 7
        && (trimmed[..7].eq_ignore_ascii_case("themes/")
            || trimmed[..7].eq_ignore_ascii_case("themes\\"))
    {
        &trimmed[7..]
    } else {
        trimmed
    };
    let stem = if stripped.len() > 5 && stripped[stripped.len() - 5..].eq_ignore_ascii_case(".toml")
    {
        &stripped[..stripped.len() - 5]
    } else {
        stripped
    };
    is_valid_tui_theme_stem(stem).then(|| stem.to_owned())
}

/// Scans `<config_dir>/themes/` for regular non-symlink `.toml` files (case-insensitive extension)
/// up to 1 MiB and returns stably sorted, deduplicated valid stems.
pub fn list_tui_theme_stems(config_dir: &Path) -> Vec<String> {
    let themes_dir = config_dir.join("themes");
    let Ok(dir_meta) = fs::symlink_metadata(&themes_dir) else {
        return Vec::new();
    };
    if !dir_meta.file_type().is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&themes_dir) else {
        return Vec::new();
    };
    let mut stems = std::collections::BTreeSet::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() || meta.len() > MAX_THEME_FILE_BYTES {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.len() <= 5 || !name_str[name_str.len() - 5..].eq_ignore_ascii_case(".toml") {
            continue;
        }
        let stem = &name_str[..name_str.len() - 5];
        if is_valid_tui_theme_stem(stem) {
            stems.insert(stem.to_owned());
        }
    }
    stems.into_iter().collect()
}

/// Parses a Helix-compatible theme TOML file, collecting non-fatal warnings for invalid entries.
pub fn parse_tui_theme_toml(text: &str) -> Result<TuiThemeFile, String> {
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|err| format!("invalid theme TOML: {err}"))?;
    let mut out = TuiThemeFile::default();

    for (key, item) in doc.iter() {
        if key == "inherits" {
            match item.as_str() {
                Some(v) if !v.trim().is_empty() => out.inherits = Some(v.trim().to_owned()),
                _ => out
                    .warnings
                    .push("theme inherits must be a non-empty string".into()),
            }
            continue;
        }
        if key == "palette" {
            let Some(table) = item.as_table_like() else {
                out.warnings.push("theme [palette] must be a table".into());
                continue;
            };
            for (name, val) in table.iter() {
                match val.as_str() {
                    Some(color) if !color.trim().is_empty() => {
                        out.palette.insert(name.to_owned(), color.trim().to_owned());
                    }
                    _ => out
                        .warnings
                        .push(format!("palette.{name} must be a non-empty string")),
                }
            }
            continue;
        }
        if let Some(color) = item.as_str() {
            if !color.trim().is_empty() {
                out.styles.insert(
                    key.to_owned(),
                    TuiThemeValue::Color(color.trim().to_owned()),
                );
            } else {
                out.warnings
                    .push(format!("theme key {key} must not be empty"));
            }
        } else if let Some(table) = item.as_table_like() {
            let fg = table.get("fg").and_then(|v| {
                v.as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            });
            let bg = table.get("bg").and_then(|v| {
                v.as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            });
            let modifiers = table
                .get("modifiers")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|elem| elem.as_str().map(|s| s.trim().to_ascii_lowercase()))
                        .collect()
                })
                .unwrap_or_default();
            if table.get("fg").is_some() && fg.is_none() {
                out.warnings
                    .push(format!("theme key {key}.fg must be a non-empty string"));
            }
            if table.get("bg").is_some() && bg.is_none() {
                out.warnings
                    .push(format!("theme key {key}.bg must be a non-empty string"));
            }
            out.styles
                .insert(key.to_owned(), TuiThemeValue::Style { fg, bg, modifiers });
        } else {
            out.warnings
                .push(format!("theme key {key} has unsupported value type"));
        }
    }

    Ok(out)
}

/// Reads and parses a Helix-compatible theme TOML file from disk, rejecting symlinks and files over 1 MiB.
pub fn read_tui_theme_file(path: &Path) -> Result<TuiThemeFile, String> {
    let meta =
        fs::symlink_metadata(path).map_err(|err| format!("failed to inspect theme file: {err}"))?;
    if !meta.file_type().is_file() {
        return Err("theme file must be a regular file".to_owned());
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }
    let file = opts
        .open(path)
        .map_err(|err| format!("failed to read theme file: {err}"))?;
    let opened_meta = file
        .metadata()
        .map_err(|err| format!("failed to inspect theme file: {err}"))?;
    if !opened_meta.file_type().is_file() {
        return Err("theme file must be a regular file".to_owned());
    }
    let mut bytes = Vec::new();
    file.take(MAX_THEME_FILE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| format!("failed to read theme file: {err}"))?;
    if bytes.len() as u64 > MAX_THEME_FILE_BYTES {
        return Err("theme file exceeds 1 MiB limit".to_owned());
    }
    let text = String::from_utf8(bytes).map_err(|_| "theme file is not valid UTF-8".to_owned())?;
    parse_tui_theme_toml(&text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Directories, Store};

    #[test]
    fn reads_tui_theme_without_touching_missing_config_and_preserves_unknown_table() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_tui_config_from_config(dir.path()).unwrap().theme, None);
        assert!(!dir.path().join("config.toml").exists());

        let config_path = dir.path().join("config.toml");
        fs::write(
            &config_path,
            "# keep comment\nfont_size = 15.0\ndefault_view = \"reading\"\n\n[tui]\ntheme = \"custom\"\n",
        )
        .unwrap();
        assert_eq!(
            read_tui_config_from_config(dir.path())
                .unwrap()
                .theme
                .as_deref(),
            Some("custom")
        );

        let store = Store::open(Directories {
            config: dir.path().to_path_buf(),
            cache: dir.path().join("cache"),
            data: dir.path().join("data"),
        })
        .unwrap();
        assert_eq!(store.tui_config().unwrap().theme.as_deref(), Some("custom"));
        store.save_color_scheme("dark").unwrap();
        let updated = fs::read_to_string(&config_path).unwrap();
        assert!(updated.contains("# keep comment"));
        assert!(updated.contains("[tui]"));
        assert!(updated.contains("theme = \"custom\""));
    }

    #[test]
    fn parses_helix_theme_toml_with_warnings_for_bad_entries() {
        let toml = r##"
inherits = "kanagawa_wave"
"ui.background" = { bg = "bg" }
"ui.text" = "fg"
"markup.heading" = { fg = "heading", modifiers = ["bold"] }
"broken" = 42

[palette]
bg = "#1F1F28"
fg = "#DCD7BA"
heading = "#7FB4CA"
bad = 123
"##;
        let parsed = parse_tui_theme_toml(toml).unwrap();
        assert_eq!(parsed.inherits.as_deref(), Some("kanagawa_wave"));
        assert_eq!(
            parsed.palette.get("bg").map(String::as_str),
            Some("#1F1F28")
        );
        assert!(!parsed.palette.contains_key("bad"));
        assert_eq!(
            parsed.styles.get("ui.background"),
            Some(&TuiThemeValue::Style {
                fg: None,
                bg: Some("bg".into()),
                modifiers: Vec::new(),
            })
        );
        assert_eq!(parsed.warnings.len(), 2);

        assert!(parse_tui_theme_toml("inherits = [unclosed").is_err());
    }

    #[test]
    fn default_config_and_custom_theme_template_use_english_comments_only() {
        let has_cjk = |text: &str| text.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
        assert!(!has_cjk(crate::DEFAULT_CONFIG), "DEFAULT_CONFIG has CJK");

        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(Directories {
            config: tmp.path().join("config"),
            cache: tmp.path().join("cache"),
            data: tmp.path().join("data"),
        })
        .unwrap();
        let initial = fs::read_to_string(store.directories.config.join("config.toml")).unwrap();
        assert!(!has_cjk(&initial), "initial config.toml has CJK");
        assert!(initial.contains("font_size = 15.0"));
        assert!(initial.contains("default_view = \"reading\""));

        let saved = store
            .save_tui_config(&TuiConfigPatch {
                theme: Some("gruvbox_dark_medium".into()),
                default_mode: Some("edit".into()),
                graphics_protocol: Some("kitty".into()),
                osc66_heading_scale: Some(false),
                language: Some("zh-CN".into()),
                keymap: Some("vim".into()),
                mouse: Some(false),
                editor: Some("nvim -u NONE".into()),
            })
            .unwrap();
        assert_eq!(saved.theme.as_deref(), Some("gruvbox_dark_medium"));
        assert_eq!(saved.default_mode.as_deref(), Some("edit"));
        assert_eq!(saved.graphics_protocol.as_deref(), Some("kitty_unicode"));
        assert_eq!(saved.osc66_heading_scale, Some(false));
        assert_eq!(saved.language.as_deref(), Some("zh"));
        assert_eq!(saved.keymap.as_deref(), Some("vim"));
        assert_eq!(saved.mouse, Some(false));
        assert_eq!(saved.editor.as_deref(), Some("nvim -u NONE"));
        assert_eq!(saved.osc66_heading_scale, Some(false));

        let updated = fs::read_to_string(store.directories.config.join("config.toml")).unwrap();
        assert!(
            !has_cjk(&updated),
            "updated config.toml has CJK:\n{updated}"
        );

        let tpl = custom_theme_template("catppuccin_mocha", &[("bg", "#1E1E2E")]);
        assert!(!has_cjk(&tpl), "custom theme template has CJK:\n{tpl}");
        assert!(tpl.contains("inherits = \"catppuccin_mocha\""));
        assert!(tpl.contains("[palette]"));
    }

    #[test]
    fn save_tui_config_and_api_profiles_preserve_comments_unknown_keys_and_strip_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_dir = tmp.path().join("config");
        fs::create_dir_all(&cfg_dir).unwrap();
        let cfg_path = cfg_dir.join("config.toml");
        fs::write(
            &cfg_path,
            r#"# Top header comment
font_size = 15.0 # keep inline
default_view = "reading"
custom_top_key = "preserve-me"
api_key = "sk-top-leak"

[[vault]]
path = "/notes/alpha" # keep vault comment

[tui]
# Keep tui comment
theme = "catppuccin_mocha" # keep theme inline
graphics_protocol = "kitty"
unknown_tui_flag = true

[agent]
default_profile = "cli-1"

[[agent.profiles]]
id = "cli-1"
name = "CLI One"
command = "codex"
args = ["{guide}"]
api_key = "sk-cli-leak"

[[agent.api_profiles]]
id = "anthropic"
name = "Anthropic"
format = "anthropic"
base_url = "https://api.anthropic.com/v1"
model = "claude-sonnet-4-6"
api_key = "sk-api-leak"
"#,
        )
        .unwrap();

        let store = Store::open(Directories {
            config: cfg_dir,
            cache: tmp.path().join("cache"),
            data: tmp.path().join("data"),
        })
        .unwrap();

        // Reading normalizes legacy "kitty" to "kitty_unicode" and defaults osc66 to true.
        let loaded = store.tui_config().unwrap();
        assert_eq!(loaded.graphics_protocol.as_deref(), Some("kitty_unicode"));
        assert_eq!(loaded.osc66_heading_scale, None);

        // Consecutive updates preserve all comments, unknown keys, vaults, and CLI profiles.
        store
            .save_tui_config(&TuiConfigPatch {
                theme: Some("tokyonight_night".into()),
                ..Default::default()
            })
            .unwrap();
        store
            .save_tui_config(&TuiConfigPatch {
                default_mode: Some("source".into()),
                graphics_protocol: Some("ascii".into()),
                osc66_heading_scale: Some(false),
                ..Default::default()
            })
            .unwrap();
        store
            .update_api_agent_profile_base_url(&crate::ApiAgentProfile {
                id: "anthropic".into(),
                name: "Anthropic".into(),
                format: "anthropic".into(),
                base_url: "https://proxy.example.com/v1".into(),
                model: "claude-sonnet-4-6".into(),
                proxy: None,
                reasoning_effort: None,
                temperature: None,
                max_tokens: None,
                max_steps: None,
            })
            .unwrap();

        let final_text = fs::read_to_string(&cfg_path).unwrap();
        for expected in [
            "# Top header comment",
            "# keep inline",
            "custom_top_key = \"preserve-me\"",
            "[[vault]]",
            "# keep vault comment",
            "# Keep tui comment",
            "# keep theme inline",
            "unknown_tui_flag = true",
            "theme = \"tokyonight_night\"",
            "default_mode = \"source\"",
            "graphics_protocol = \"ascii\"",
            "osc66_heading_scale = false",
            "[[agent.profiles]]",
            "id = \"cli-1\"",
            "base_url = \"https://proxy.example.com/v1\"",
        ] {
            assert!(
                final_text.contains(expected),
                "missing {expected:?} in:\n{final_text}"
            );
        }
        assert!(!final_text.contains("api_key"));
        assert!(!final_text.contains("sk-top-leak"));
        assert!(!final_text.contains("sk-cli-leak"));
        assert!(!final_text.contains("sk-api-leak"));
    }

    #[test]
    fn tui_language_normalizes_aliases_and_rejects_invalid_values() {
        for (raw, expected) in [
            ("en", "en"),
            ("en-US", "en"),
            ("en_us", "en"),
            ("zh", "zh"),
            ("zh-CN", "zh"),
            ("zh_cn", "zh"),
            ("zh-hans", "zh"),
        ] {
            assert_eq!(normalize_tui_language(raw).unwrap(), expected);
        }
        for raw in ["", "fr", "zh-tw", "english"] {
            let err = normalize_tui_language(raw).unwrap_err();
            assert_eq!(err.to_string(), "config.tui_language_invalid");
        }

        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");
        fs::write(&cfg_path, "# keep comment\n[tui]\nlanguage = \"\"\n").unwrap();
        assert_eq!(
            read_tui_config_from_config(tmp.path()).unwrap().language,
            None
        );
        fs::write(
            &cfg_path,
            "# keep comment\n[tui]\n# keep tui comment\nlanguage = \"zh-cn\" # keep inline\n",
        )
        .unwrap();
        assert_eq!(
            read_tui_config_from_config(tmp.path())
                .unwrap()
                .language
                .as_deref(),
            Some("zh")
        );
        fs::write(&cfg_path, "[tui]\nlanguage = \"fr\"\n").unwrap();
        let err = read_tui_config_from_config(tmp.path()).unwrap_err();
        assert_eq!(err.to_string(), "config.tui_language_invalid");

        fs::write(
            &cfg_path,
            "font_size = 15.0\ndefault_view = \"reading\"\n# keep comment\n[tui]\n# keep tui comment\nlanguage = \"zh\"\n",
        )
        .unwrap();
        let store = Store::open(Directories {
            config: tmp.path().to_path_buf(),
            cache: tmp.path().join("cache"),
            data: tmp.path().join("data"),
        })
        .unwrap();
        let saved = store
            .save_tui_config(&TuiConfigPatch {
                language: Some("en-US".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(saved.language.as_deref(), Some("en"));
        let updated = fs::read_to_string(&cfg_path).unwrap();
        for expected in ["# keep comment", "# keep tui comment", "language = \"en\""] {
            assert!(
                updated.contains(expected),
                "missing {expected:?} in:\n{updated}"
            );
        }
        assert!(!updated.contains("zh"));
    }

    #[test]
    fn tui_keymap_normalizes_aliases_rejects_invalid_and_preserves_comments() {
        for (raw, expected) in [
            ("default", "default"),
            ("standard", "default"),
            ("DEFAULT", "default"),
            ("vim", "vim"),
            ("VIM", "vim"),
        ] {
            assert_eq!(normalize_tui_keymap(raw).unwrap(), expected);
        }
        for raw in ["", "emacs", "helix", "nvim"] {
            let err = normalize_tui_keymap(raw).unwrap_err();
            assert_eq!(err.to_string(), "config.tui_keymap_invalid");
        }

        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");
        fs::write(&cfg_path, "# keep comment\n[tui]\nkeymap = \"\"\n").unwrap();
        assert_eq!(
            read_tui_config_from_config(tmp.path()).unwrap().keymap,
            None
        );
        fs::write(&cfg_path, "[tui]\nkeymap = \"emacs\"\n").unwrap();
        assert_eq!(
            read_tui_config_from_config(tmp.path())
                .unwrap_err()
                .to_string(),
            "config.tui_keymap_invalid"
        );
        fs::write(
            &cfg_path,
            "font_size = 15.0\ndefault_view = \"reading\"\n# top comment\n[tui]\n# keymap comment\nkeymap = \"standard\" # inline\n",
        )
        .unwrap();
        assert_eq!(
            read_tui_config_from_config(tmp.path())
                .unwrap()
                .keymap
                .as_deref(),
            Some("default")
        );

        let store = Store::open(Directories {
            config: tmp.path().to_path_buf(),
            cache: tmp.path().join("cache"),
            data: tmp.path().join("data"),
        })
        .unwrap();
        let saved = store
            .save_tui_config(&TuiConfigPatch {
                keymap: Some("vim".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(saved.keymap.as_deref(), Some("vim"));
        let updated = fs::read_to_string(&cfg_path).unwrap();
        for expected in ["# top comment", "# keymap comment", "keymap = \"vim\""] {
            assert!(
                updated.contains(expected),
                "missing {expected:?} in:\n{updated}"
            );
        }
    }

    #[test]
    fn read_tui_theme_file_rejects_symlinks_and_oversized_files() {
        let tmp = tempfile::tempdir().unwrap();
        let big = tmp.path().join("big.toml");
        fs::write(&big, vec![b' '; (MAX_THEME_FILE_BYTES as usize) + 1]).unwrap();
        let err = read_tui_theme_file(&big).unwrap_err();
        assert!(err.contains("1 MiB"), "{err}");

        #[cfg(unix)]
        {
            let real = tmp.path().join("real.toml");
            fs::write(&real, "inherits = \"catppuccin_mocha\"\n").unwrap();
            let link = tmp.path().join("link.toml");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            let err = read_tui_theme_file(&link).unwrap_err();
            assert!(err.contains("regular file"), "{err}");
        }
    }

    #[test]
    fn list_tui_theme_stems_sorts_dedups_and_skips_invalid_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let themes = tmp.path().join("themes");
        fs::create_dir_all(&themes).unwrap();
        fs::write(themes.join("noctalia.toml"), "").unwrap();
        fs::write(themes.join("custom.TOML"), "").unwrap();
        fs::write(themes.join("v1..2.toml"), "").unwrap();
        fs::write(themes.join("custom.toml"), "").unwrap();
        fs::write(themes.join("notes.txt"), "").unwrap();
        fs::write(themes.join(".toml"), "").unwrap();
        fs::write(
            themes.join("huge.toml"),
            vec![b' '; (MAX_THEME_FILE_BYTES as usize) + 1],
        )
        .unwrap();
        fs::create_dir_all(themes.join("dir.toml")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(themes.join("noctalia.toml"), themes.join("sym.toml")).unwrap();

        assert_eq!(
            list_tui_theme_stems(tmp.path()),
            vec!["custom", "noctalia", "v1..2"]
        );
        assert_eq!(
            normalize_tui_theme_stem("themes/v1..2.TOML").as_deref(),
            Some("v1..2")
        );
        assert_eq!(normalize_tui_theme_stem("../escape"), None);
        assert_eq!(normalize_tui_theme_stem("a/b"), None);
        assert_eq!(normalize_tui_theme_stem(".."), None);
        assert_eq!(normalize_tui_theme_stem("."), None);
    }

    #[test]
    fn tui_mouse_and_editor_validate_and_preserve_comments() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");
        fs::write(
            &cfg_path,
            "# keep top\n[tui]\n# keep inner\nunknown_flag = 1\nmouse = false\neditor = \"  hx  \"\n",
        )
        .unwrap();
        let cfg = read_tui_config_from_config(tmp.path()).unwrap();
        assert_eq!(cfg.mouse, Some(false));
        assert_eq!(cfg.editor.as_deref(), Some("hx"));

        fs::write(&cfg_path, "[tui]\nmouse = \"nope\"\n").unwrap();
        assert_eq!(
            read_tui_config_from_config(tmp.path())
                .unwrap_err()
                .to_string(),
            "config.tui_mouse_invalid"
        );
        fs::write(&cfg_path, "[tui]\neditor = \"vim\\nevil\"\n").unwrap();
        assert_eq!(
            read_tui_config_from_config(tmp.path())
                .unwrap_err()
                .to_string(),
            "config.tui_editor_invalid"
        );

        fs::write(
            &cfg_path,
            "font_size = 15.0\ndefault_view = \"reading\"\n# keep top\n[tui]\n# keep inner\nunknown_flag = 1\nmouse = true\n",
        )
        .unwrap();
        let store = Store::open(Directories {
            config: tmp.path().to_path_buf(),
            cache: tmp.path().join("cache"),
            data: tmp.path().join("data"),
        })
        .unwrap();
        let saved = store
            .save_tui_config(&TuiConfigPatch {
                mouse: Some(false),
                editor: Some("nvim".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(saved.mouse, Some(false));
        assert_eq!(saved.editor.as_deref(), Some("nvim"));
        let text = fs::read_to_string(&cfg_path).unwrap();
        for needle in [
            "# keep top",
            "# keep inner",
            "unknown_flag = 1",
            "mouse = false",
            "editor = \"nvim\"",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
        }
    }
}
