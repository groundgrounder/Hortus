// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use crate::core::model::ColorSchemeChoice;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// L2 截图场景：由 `--edit-knowledge-scene` 在截图前装配真实界面状态。
#[cfg(feature = "automation")]
pub const L2_SCENES: [&str; 34] = [
    "search-backlinks",
    "tags",
    "quick-open",
    "edit-find-completion",
    "rename-links",
    "terminal-theme",
    "codeblock-theme",
    "live-preview",
    "live-preview-blocks",
    "live-preview-blocks-expanded",
    "typography-reading",
    "typography-edit",
    "typography-edit-active-list",
    "l12-edit",
    "l12-edit-expanded",
    "l15-table-editing",
    "l15-table-updated",
    "l16-code-editing",
    "l16-code-updated",
    "l23-terminal-dark",
    "l23-terminal-code-light",
    "l23-settings-terminal-font",
    "l24-standalone-outline",
    "l25-settings-appearance-fonts",
    "l26-folder-live-preview-light",
    "l26-folder-source-mode-dark",
    "l26-standalone-narrow-overflow-light",
    "l26-table-cell-inline-editing",
    "l26-disabled-guard-in-code-block",
    "readme-workspace",
    "site-linux-standard",
    "site-linux-split",
    "site-linux-sidebar",
    "site-linux-standalone",
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CliOptions {
    pub vault: Option<PathBuf>,
    pub open_notes: Vec<String>,
    pub open_targets: Vec<PathBuf>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub color_scheme: Option<ColorSchemeChoice>,
    pub new_instance: bool,
    pub show_help: bool,
    #[cfg(feature = "automation")]
    pub overview: bool,
    #[cfg(feature = "automation")]
    pub hide_top_bar: bool,
    #[cfg(feature = "automation")]
    pub edit_mode: bool,
    #[cfg(feature = "automation")]
    pub focus_diagram: Option<u32>,
    #[cfg(feature = "automation")]
    pub scroll_fraction: Option<f64>,
    #[cfg(feature = "automation")]
    pub smoke_json: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub reading_json: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub screenshot: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub quit_after_ms: Option<u64>,
    #[cfg(feature = "automation")]
    pub edit_knowledge_json: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub edit_knowledge_scene: Option<String>,
    #[cfg(feature = "automation")]
    pub wikilink_json: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub layout_width_json: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub layout_hide_sidebars: bool,
    #[cfg(feature = "automation")]
    pub live_resize_json: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub terminal_agent_json: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub terminal_agent_media: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub terminal_agent_vault2: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub restore_session_json: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub matrix_audit_json: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub fuzz_json: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub fuzz_seed: Option<u64>,
    #[cfg(feature = "automation")]
    pub fuzz_steps: Option<usize>,
    #[cfg(feature = "automation")]
    pub fuzz_media: Option<PathBuf>,
}

impl CliOptions {
    /// 是否需要隔离的单次测试/自动化进程（`NON_UNIQUE`）。
    pub fn wants_non_unique(&self) -> bool {
        if self.new_instance
            || self.vault.is_some()
            || !self.open_notes.is_empty()
            || self.width.is_some()
            || self.height.is_some()
            || self.color_scheme.is_some()
        {
            return true;
        }
        #[cfg(feature = "automation")]
        if self.has_automation_mode() {
            return true;
        }
        false
    }

    #[cfg(feature = "automation")]
    pub fn has_automation_mode(&self) -> bool {
        self.smoke_json.is_some()
            || self.reading_json.is_some()
            || self.edit_knowledge_json.is_some()
            || self.edit_knowledge_scene.is_some()
            || self.wikilink_json.is_some()
            || self.layout_width_json.is_some()
            || self.live_resize_json.is_some()
            || self.terminal_agent_json.is_some()
            || self.restore_session_json.is_some()
            || self.matrix_audit_json.is_some()
            || self.fuzz_json.is_some()
            || self.fuzz_seed.is_some()
            || self.fuzz_steps.is_some()
            || self.fuzz_media.is_some()
            || self.screenshot.is_some()
            || self.focus_diagram.is_some()
            || self.edit_mode
            || self.scroll_fraction.is_some()
            || self.overview
            || self.hide_top_bar
            || self.quit_after_ms.is_some()
    }

    #[cfg(not(feature = "automation"))]
    pub fn has_automation_mode(&self) -> bool {
        false
    }

    #[cfg(feature = "automation")]
    pub fn locks_window_size(&self) -> bool {
        self.width.is_some()
            && self.height.is_some()
            && self.live_resize_json.is_none()
            && self.matrix_audit_json.is_none()
            && self.fuzz_json.is_none()
            && (self.screenshot.is_some()
                || self.smoke_json.is_some()
                || self.reading_json.is_some())
    }

    #[cfg(not(feature = "automation"))]
    pub fn locks_window_size(&self) -> bool {
        false
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn parse<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::parse_os(args.into_iter().map(|s| OsString::from(s.into())))
    }

    pub fn parse_os<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        enum OpenArgument {
            Target(PathBuf),
            Note(OsString),
        }

        let mut options = Self::default();
        let mut open_arguments = Vec::new();
        let mut iter = args.into_iter().map(Into::into).skip(1);
        let mut positional_only = false;
        let require_utf8_value = |val: OsString, flag: &str| -> Result<String, String> {
            val.into_string().map_err(|raw| {
                format!(
                    "{flag}: {}",
                    crate::i18n::fmt1(
                        crate::i18n::Key::ErrInvalidUtf8Path,
                        Path::new(&raw).display()
                    )
                )
            })
        };
        while let Some(arg_os) = iter.next() {
            if positional_only {
                open_arguments.push(OpenArgument::Target(parse_open_target_os(&arg_os)?));
                continue;
            }
            let Some(arg) = arg_os.to_str() else {
                open_arguments.push(OpenArgument::Target(parse_open_target_os(&arg_os)?));
                continue;
            };
            match arg {
                "--" => {
                    positional_only = true;
                }
                "--help" | "-h" => {
                    options.show_help = true;
                    return Ok(options);
                }
                "--vault" => {
                    let value = iter.next().ok_or_else(|| {
                        crate::i18n::tr(crate::i18n::Key::CliMissingVaultArg).to_string()
                    })?;
                    options.vault = Some(PathBuf::from(value));
                }
                "--open" => {
                    let value = iter.next().ok_or_else(|| {
                        crate::i18n::tr(crate::i18n::Key::CliMissingOpenArg).to_string()
                    })?;
                    open_arguments.push(OpenArgument::Note(value));
                }
                "--width" => {
                    let value = iter.next().ok_or_else(|| {
                        crate::i18n::tr(crate::i18n::Key::CliMissingWidthArg).to_string()
                    })?;
                    let value = require_utf8_value(value, "--width")?;
                    let parsed = value.parse::<i32>().map_err(|_| {
                        crate::i18n::fmt1(crate::i18n::Key::CliInvalidWidthArg, &value)
                    })?;
                    if parsed < 320 {
                        return Err(crate::i18n::fmt1(
                            crate::i18n::Key::CliSmallWidthArg,
                            parsed,
                        ));
                    }
                    options.width = Some(parsed);
                }
                "--height" => {
                    let value = iter.next().ok_or_else(|| {
                        crate::i18n::tr(crate::i18n::Key::CliMissingHeightArg).to_string()
                    })?;
                    let value = require_utf8_value(value, "--height")?;
                    let parsed = value.parse::<i32>().map_err(|_| {
                        crate::i18n::fmt1(crate::i18n::Key::CliInvalidHeightArg, &value)
                    })?;
                    if parsed < 240 {
                        return Err(crate::i18n::fmt1(
                            crate::i18n::Key::CliSmallHeightArg,
                            parsed,
                        ));
                    }
                    options.height = Some(parsed);
                }
                "--color-scheme" => {
                    let value = iter.next().ok_or_else(|| {
                        crate::i18n::tr(crate::i18n::Key::CliMissingColorSchemeArg).to_string()
                    })?;
                    let value = require_utf8_value(value, "--color-scheme")?;
                    options.color_scheme = Some(ColorSchemeChoice::parse(&value)?);
                }
                "--new-instance" => {
                    options.new_instance = true;
                }
                #[cfg(feature = "automation")]
                "--overview" => options.overview = true,
                #[cfg(feature = "automation")]
                "--hide-top-bar" => options.hide_top_bar = true,
                #[cfg(feature = "automation")]
                "--edit" => options.edit_mode = true,
                #[cfg(feature = "automation")]
                "--focus-diagram" => {
                    let value = iter
                        .next()
                        .ok_or("--focus-diagram requires a 1-based integer")?;
                    let value = require_utf8_value(value, "--focus-diagram")?;
                    let parsed = value
                        .parse::<u32>()
                        .map_err(|_| format!("invalid --focus-diagram value: {value}"))?;
                    if parsed == 0 {
                        return Err("--focus-diagram must be >= 1".into());
                    }
                    options.focus_diagram = Some(parsed);
                }
                #[cfg(feature = "automation")]
                "--scroll-fraction" => {
                    let value = iter
                        .next()
                        .ok_or("--scroll-fraction requires a float in 0..1")?;
                    let value = require_utf8_value(value, "--scroll-fraction")?;
                    let parsed = value
                        .parse::<f64>()
                        .map_err(|_| format!("invalid --scroll-fraction value: {value}"))?;
                    options.scroll_fraction = Some(parsed.clamp(0.0, 1.0));
                }
                #[cfg(feature = "automation")]
                "--smoke-json" => {
                    let value = iter.next().ok_or("--smoke-json requires a path")?;
                    options.smoke_json = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--reading-json" => {
                    let value = iter.next().ok_or("--reading-json requires a path")?;
                    options.reading_json = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--screenshot" => {
                    let value = iter.next().ok_or("--screenshot requires a PNG path")?;
                    options.screenshot = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--quit-after-ms" => {
                    let value = iter.next().ok_or("--quit-after-ms requires milliseconds")?;
                    let value = require_utf8_value(value, "--quit-after-ms")?;
                    let parsed = value
                        .parse::<u64>()
                        .map_err(|_| format!("invalid --quit-after-ms value: {value}"))?;
                    options.quit_after_ms = Some(parsed);
                }
                #[cfg(feature = "automation")]
                "--edit-knowledge-json" => {
                    let value = iter.next().ok_or("--edit-knowledge-json requires a path")?;
                    options.edit_knowledge_json = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--edit-knowledge-scene" => {
                    let value = iter
                        .next()
                        .ok_or("--edit-knowledge-scene requires a scene name")?;
                    let value = require_utf8_value(value, "--edit-knowledge-scene")?;
                    if !L2_SCENES.contains(&value.as_str()) {
                        return Err(format!("unknown L2 scene: {value}"));
                    }
                    options.edit_knowledge_scene = Some(value);
                }
                #[cfg(feature = "automation")]
                "--wikilink-json" => {
                    let value = iter.next().ok_or("--wikilink-json requires a path")?;
                    options.wikilink_json = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--layout-width-json" => {
                    let value = iter.next().ok_or("--layout-width-json requires a path")?;
                    options.layout_width_json = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--layout-hide-sidebars" => {
                    options.layout_hide_sidebars = true;
                }
                #[cfg(feature = "automation")]
                "--live-resize-json" => {
                    let value = iter.next().ok_or("--live-resize-json requires a path")?;
                    options.live_resize_json = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--terminal-agent-json" => {
                    let value = iter.next().ok_or("--terminal-agent-json requires a path")?;
                    options.terminal_agent_json = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--terminal-agent-media" => {
                    let value = iter
                        .next()
                        .ok_or("--terminal-agent-media requires a directory path")?;
                    options.terminal_agent_media = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--terminal-agent-vault2" => {
                    let value = iter
                        .next()
                        .ok_or("--terminal-agent-vault2 requires a directory path")?;
                    options.terminal_agent_vault2 = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--restore-session-json" => {
                    let value = iter
                        .next()
                        .ok_or("--restore-session-json requires a path")?;
                    options.restore_session_json = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--matrix-audit-json" => {
                    let value = iter.next().ok_or("--matrix-audit-json requires a path")?;
                    options.matrix_audit_json = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--fuzz-json" => {
                    let value = iter.next().ok_or("--fuzz-json requires a path")?;
                    options.fuzz_json = Some(PathBuf::from(value));
                }
                #[cfg(feature = "automation")]
                "--fuzz-seed" => {
                    let value = iter.next().ok_or("--fuzz-seed requires a u64")?;
                    let value = require_utf8_value(value, "--fuzz-seed")?;
                    let parsed = value
                        .parse::<u64>()
                        .map_err(|_| format!("invalid --fuzz-seed value: {value}"))?;
                    options.fuzz_seed = Some(parsed);
                }
                #[cfg(feature = "automation")]
                "--fuzz-steps" => {
                    let value = iter.next().ok_or("--fuzz-steps requires an integer")?;
                    let value = require_utf8_value(value, "--fuzz-steps")?;
                    let parsed = value
                        .parse::<usize>()
                        .map_err(|_| format!("invalid --fuzz-steps value: {value}"))?;
                    if parsed == 0 {
                        return Err("--fuzz-steps must be >= 1".into());
                    }
                    options.fuzz_steps = Some(parsed);
                }
                #[cfg(feature = "automation")]
                "--fuzz-media" => {
                    let value = iter.next().ok_or("--fuzz-media requires a directory")?;
                    options.fuzz_media = Some(PathBuf::from(value));
                }
                other if other.starts_with('-') => {
                    return Err(crate::i18n::fmt1(crate::i18n::Key::CliUnknownArg, other));
                }
                positional => {
                    open_arguments.push(OpenArgument::Target(parse_open_target(positional)?));
                }
            }
        }
        for argument in open_arguments {
            match argument {
                OpenArgument::Target(path) => options.open_targets.push(path),
                OpenArgument::Note(note) if options.vault.is_some() => {
                    let note_str = note.into_string().map_err(|raw| {
                        crate::i18n::fmt1(
                            crate::i18n::Key::ErrInvalidUtf8Path,
                            Path::new(&raw).display(),
                        )
                    })?;
                    options.open_notes.push(note_str);
                }
                OpenArgument::Note(path) => {
                    options.open_targets.push(parse_open_target_os(&path)?);
                }
            }
        }
        Ok(options)
    }

    pub fn usage() -> String {
        #[cfg(feature = "automation")]
        {
            format!(
                "{}{}",
                crate::i18n::tr(crate::i18n::Key::CliUsageProd),
                crate::i18n::tr(crate::i18n::Key::CliUsageAutoSuffix)
            )
        }
        #[cfg(not(feature = "automation"))]
        {
            crate::i18n::tr(crate::i18n::Key::CliUsageProd).to_string()
        }
    }
}

/// 将 CLI 位置参数（普通相对/绝对路径或 `file://` URI）转为保留符号链接名的绝对路径。
pub fn parse_open_target(raw: &str) -> Result<PathBuf, String> {
    let path = if raw.starts_with("file://") {
        decode_file_uri(raw)?
    } else {
        PathBuf::from(raw)
    };
    std::path::absolute(&path).map_err(|err| err.to_string())
}

/// 将任意 `OsStr` 参数（含非 UTF-8 原始字节路径）无损转为绝对路径。
pub fn parse_open_target_os(raw: &OsStr) -> Result<PathBuf, String> {
    if let Some(text) = raw.to_str() {
        return parse_open_target(text);
    }
    let path = PathBuf::from(raw);
    std::path::absolute(&path).map_err(|err| err.to_string())
}

/// 将本地绝对路径无损编码为纯 ASCII `file://` URI，用于单实例经 `GApplication` 传递任意 Unix 字节路径。
pub fn encode_local_file_uri(path: &Path) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(unix)]
    let raw_bytes: &[u8] = {
        use std::os::unix::ffi::OsStrExt;
        abs.as_os_str().as_bytes()
    };
    #[cfg(not(unix))]
    let owned = abs.to_string_lossy().into_owned();
    #[cfg(not(unix))]
    let raw_bytes: &[u8] = owned.as_bytes();

    let mut out = String::with_capacity(raw_bytes.len() + 16);
    out.push_str("file://");
    for &b in raw_bytes {
        let safe = b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

/// 解码本地 `file://` URI（兼容 `file:///path`、`file://localhost/path` 与百分号编码 UTF-8）。
pub fn decode_file_uri(uri: &str) -> Result<PathBuf, String> {
    let rest = uri
        .strip_prefix("file://")
        .ok_or_else(|| crate::i18n::fmt1(crate::i18n::Key::CliUnknownArg, uri))?;
    let encoded = if let Some(after_local) = rest.strip_prefix("localhost/") {
        format!("/{after_local}")
    } else if rest.starts_with('/') {
        rest.to_string()
    } else {
        return Err(crate::i18n::fmt1(crate::i18n::Key::CliUnknownArg, uri));
    };
    let bytes = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            decoded.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Ok(PathBuf::from(std::ffi::OsString::from_vec(decoded)))
    }
    #[cfg(not(unix))]
    {
        let text = String::from_utf8(decoded)
            .map_err(|_| crate::i18n::fmt1(crate::i18n::Key::CliUnknownArg, uri))?;
        Ok(PathBuf::from(text))
    }
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_options_parse_and_reject_invalid_values() {
        let parsed = CliOptions::parse([
            "hortus-gtk",
            "--vault",
            "/tmp/vault",
            "--open",
            "Start here.md",
            "--open",
            "Learning/Study loop.md",
            "--width",
            "1280",
            "--height",
            "820",
            "--color-scheme",
            "dark",
        ])
        .unwrap();
        assert_eq!(parsed.vault, Some(PathBuf::from("/tmp/vault")));
        assert_eq!(
            parsed.open_notes,
            vec!["Start here.md", "Learning/Study loop.md"]
        );
        assert!(parsed.open_targets.is_empty());
        assert_eq!(parsed.width, Some(1280));
        assert_eq!(parsed.height, Some(820));
        assert_eq!(parsed.color_scheme, Some(ColorSchemeChoice::Dark));

        assert!(CliOptions::parse(["hortus-gtk", "--unknown"]).is_err());
        assert!(CliOptions::parse(["hortus-gtk", "-x"]).is_err());
        assert!(CliOptions::parse(["hortus-gtk", "--width", "100"]).is_err());
        assert!(CliOptions::parse(["hortus-gtk", "--color-scheme", "sepia"]).is_err());
    }

    #[test]
    fn cli_positional_targets_support_files_dirs_relative_uris_and_unique_instance() {
        let cwd = std::env::current_dir().unwrap();
        let parsed = CliOptions::parse([
            "hortus-gtk",
            "relative/note.md",
            "file:///tmp/my%20notes/%E7%AC%94%E8%AE%B0.md",
            "file://localhost/tmp/config.toml",
            "/tmp/some-folder",
            "--",
            "-leading-dash.md",
        ])
        .unwrap();
        assert_eq!(parsed.open_targets.len(), 5);
        assert_eq!(parsed.open_targets[0], cwd.join("relative/note.md"));
        assert_eq!(
            parsed.open_targets[1],
            PathBuf::from("/tmp/my notes/笔记.md")
        );
        assert_eq!(parsed.open_targets[2], PathBuf::from("/tmp/config.toml"));
        assert_eq!(parsed.open_targets[3], PathBuf::from("/tmp/some-folder"));
        assert_eq!(parsed.open_targets[4], cwd.join("-leading-dash.md"));
        assert!(
            !parsed.wants_non_unique(),
            "positional targets alone must stay unique (HANDLES_OPEN) for single-instance routing"
        );

        let with_new_inst =
            CliOptions::parse(["hortus-gtk", "--new-instance", "/tmp/a.md"]).unwrap();
        assert!(with_new_inst.wants_non_unique());
        assert_eq!(with_new_inst.open_targets, vec![PathBuf::from("/tmp/a.md")]);

        assert!(CliOptions::parse(["hortus-gtk", "file://remote-host/share/a.md"]).is_err());
    }

    #[test]
    fn fix_f45_open_without_vault_uses_ordered_single_instance_targets() {
        let cwd = std::env::current_dir().unwrap();
        let parsed = CliOptions::parse([
            "hortus-gtk",
            "--open",
            "first.md",
            "./second.md",
            "--open",
            "file:///tmp/%E7%AC%94%E8%AE%B0%20third.md",
            "--",
            "-dash.md",
        ])
        .unwrap();
        assert_eq!(
            parsed.open_targets,
            [
                cwd.join("first.md"),
                cwd.join("second.md"),
                PathBuf::from("/tmp/笔记 third.md"),
                cwd.join("-dash.md"),
            ]
        );
        assert!(parsed.open_notes.is_empty());
        assert!(!parsed.wants_non_unique());
        assert!(CliOptions::parse(["hortus-gtk", "--open", "file://remote/share/a.md"]).is_err());
    }

    #[test]
    fn fix_f45_open_keeps_vault_relative_notes_when_vault_follows() {
        let parsed = CliOptions::parse([
            "hortus-gtk",
            "--open",
            "relative/note.md",
            "--vault",
            "/tmp/example",
            "--open",
            "second.md",
        ])
        .unwrap();
        assert_eq!(parsed.open_notes, ["relative/note.md", "second.md"]);
        assert!(parsed.open_targets.is_empty());
        assert!(parsed.wants_non_unique());
    }

    #[cfg(feature = "automation")]
    #[test]
    fn automation_cli_options_parse() {
        let parsed = CliOptions::parse([
            "hortus-gtk",
            "--overview",
            "--smoke-json",
            "/tmp/smoke.json",
            "--screenshot",
            "/tmp/out.png",
            "--live-resize-json",
            "/tmp/resize.json",
        ])
        .unwrap();
        assert!(parsed.overview);
        assert_eq!(parsed.smoke_json, Some(PathBuf::from("/tmp/smoke.json")));
        assert_eq!(parsed.screenshot, Some(PathBuf::from("/tmp/out.png")));
        assert_eq!(
            parsed.live_resize_json,
            Some(PathBuf::from("/tmp/resize.json"))
        );
    }
}
