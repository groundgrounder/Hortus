//! Read-only helpers for `[tui]` theme selection and Helix-compatible `themes/*.toml` parsing.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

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

/// Reads optional `[tui].theme` from `<config_dir>/config.toml` without creating or mutating files.
pub fn read_tui_theme_from_config(config_dir: &Path) -> io::Result<Option<String>> {
    let path = config_dir.join("config.toml");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let text = String::from_utf8(bytes).map_err(|_| io::Error::other("config.invalid_utf8"))?;
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| io::Error::other("config.invalid_toml"))?;
    let Some(tui_item) = doc.get("tui") else {
        return Ok(None);
    };
    let Some(tui_table) = tui_item.as_table_like() else {
        return Err(io::Error::other("config.tui_theme_invalid"));
    };
    let Some(theme_item) = tui_table.get("theme") else {
        return Ok(None);
    };
    let Some(raw) = theme_item.as_str() else {
        return Err(io::Error::other("config.tui_theme_invalid"));
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_owned()))
    }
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

/// Reads and parses a Helix-compatible theme TOML file from disk.
pub fn read_tui_theme_file(path: &Path) -> Result<TuiThemeFile, String> {
    let bytes = fs::read(path).map_err(|err| format!("failed to read theme file: {err}"))?;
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
        assert_eq!(read_tui_theme_from_config(dir.path()).unwrap(), None);
        assert!(!dir.path().join("config.toml").exists());

        let config_path = dir.path().join("config.toml");
        fs::write(
            &config_path,
            "# keep comment\nfont_size = 15.0\ndefault_view = \"reading\"\n\n[tui]\ntheme = \"custom\"\n",
        )
        .unwrap();
        assert_eq!(
            read_tui_theme_from_config(dir.path()).unwrap().as_deref(),
            Some("custom")
        );

        let store = Store::open(Directories {
            config: dir.path().to_path_buf(),
            cache: dir.path().join("cache"),
            data: dir.path().join("data"),
        })
        .unwrap();
        assert_eq!(store.tui_theme().unwrap().as_deref(), Some("custom"));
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
}
