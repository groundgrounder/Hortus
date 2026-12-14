// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use crate::i18n::{Key, fmt1, tr};
use serde::{Deserialize, Serialize};

pub const APP_ID: &str = "io.github.groundgrounder.Hortus";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSchemeChoice {
    System,
    Light,
    Dark,
}

impl ColorSchemeChoice {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "system" => Ok(Self::System),
            "light" => Ok(Self::Light),
            "dark" => Ok(Self::Dark),
            other => Err(fmt1(Key::CliUnsupportedColorScheme, other)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelRegion {
    Left,
    Right,
    Bottom,
}

impl PanelRegion {
    pub const ALL: [Self; 3] = [Self::Left, Self::Right, Self::Bottom];

    pub fn id(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Bottom => "bottom",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Left => tr(Key::RegionLeft),
            Self::Right => tr(Key::RegionRight),
            Self::Bottom => tr(Key::RegionBottom),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StaticToolKind {
    Files,
    Search,
    Tags,
    Outline,
    Backlinks,
    Changes,
    Agent,
}

impl StaticToolKind {
    pub const ALL: [Self; 7] = [
        Self::Files,
        Self::Search,
        Self::Tags,
        Self::Outline,
        Self::Backlinks,
        Self::Changes,
        Self::Agent,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Search => "search",
            Self::Tags => "tags",
            Self::Outline => "outline",
            Self::Backlinks => "backlinks",
            Self::Changes => "changes",
            Self::Agent => "agent",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "files" => Some(Self::Files),
            "search" => Some(Self::Search),
            "tags" => Some(Self::Tags),
            "outline" => Some(Self::Outline),
            "backlinks" => Some(Self::Backlinks),
            "changes" => Some(Self::Changes),
            "agent" => Some(Self::Agent),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Files => tr(Key::ToolFiles),
            Self::Search => tr(Key::ToolSearch),
            Self::Tags => tr(Key::ToolTags),
            Self::Outline => tr(Key::ToolOutline),
            Self::Backlinks => tr(Key::ToolBacklinks),
            Self::Changes => tr(Key::ToolChanges),
            Self::Agent => tr(Key::ToolAgent),
        }
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            Self::Files => "folder-symbolic",
            Self::Search => "system-search-symbolic",
            Self::Tags => "starred-symbolic",
            Self::Outline => "view-list-symbolic",
            Self::Backlinks => "insert-link-symbolic",
            Self::Changes => "document-edit-symbolic",
            Self::Agent => "system-run-symbolic",
        }
    }

    pub fn default_region(self) -> PanelRegion {
        match self {
            Self::Files | Self::Search | Self::Tags => PanelRegion::Left,
            Self::Outline | Self::Backlinks | Self::Changes | Self::Agent => PanelRegion::Right,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntryItem {
    pub path: String,
    pub parent: String,
    pub name: String,
    pub directory: bool,
}

impl From<&hortus_ffi::TreeEntry> for TreeEntryItem {
    fn from(entry: &hortus_ffi::TreeEntry) -> Self {
        Self {
            path: entry.path.clone(),
            parent: entry.parent.clone(),
            name: entry.name.clone(),
            directory: entry.directory,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadingItem {
    pub level: u8,
    pub title: String,
    pub start: u64,
}

impl From<hortus_ffi::DocumentHeading> for HeadingItem {
    fn from(heading: hortus_ffi::DocumentHeading) -> Self {
        Self {
            level: heading.level,
            title: heading.title,
            start: heading.start,
        }
    }
}

/// 按内核规则排序目录树节点：目录优先，其次使用 `hortus_vault::compare_names`。
pub fn sort_tree_entries(entries: &mut [TreeEntryItem]) {
    entries.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| hortus_vault::compare_names(&a.name, &b.name))
    });
}

pub use hortus_vault::FileKind;

pub fn file_kind_for_path(path: &str) -> Option<FileKind> {
    hortus_vault::file_kind(path)
}

pub fn is_supported_file_name(name: &str) -> bool {
    hortus_vault::is_supported_file(name)
}

#[cfg(test)]
pub fn is_markdown_path(path: &str) -> bool {
    hortus_vault::file_kind(path) == Some(FileKind::Markdown)
}

pub fn is_mmd_path(path: &str) -> bool {
    hortus_vault::file_kind(path) == Some(FileKind::Mermaid)
}

pub fn is_plain_text_path(path: &str) -> bool {
    hortus_vault::is_plain_text(path)
}

pub fn syntax_language_for_path(path: &str) -> Option<&'static str> {
    hortus_vault::syntax_language(path)
}

pub fn standalone_syntax_language_for_path(
    path: impl AsRef<std::path::Path>,
) -> Option<&'static str> {
    hortus_vault::standalone_syntax_language(path)
}

/// 轻量编辑模式下优先按显示路径后缀、再按规范路径后缀解析纯文本词法高亮语言，
/// 确保 `.prettierrc.json`、`~/.config/hortus/config.toml` 与指向无后缀目标的符号链接均正确着色。
pub fn resolve_standalone_syntax_language(
    display_path: &str,
    canonical_path: Option<&str>,
) -> Option<&'static str> {
    standalone_syntax_language_for_path(display_path)
        .or_else(|| canonical_path.and_then(standalone_syntax_language_for_path))
}

pub fn file_kind_from_ffi(kind: hortus_ffi::FileKind) -> FileKind {
    match kind {
        hortus_ffi::FileKind::Markdown => FileKind::Markdown,
        hortus_ffi::FileKind::Mermaid => FileKind::Mermaid,
        hortus_ffi::FileKind::PlainText => FileKind::PlainText,
    }
}

pub fn session_file_kind(session: &hortus_ffi::DocumentSession) -> FileKind {
    file_kind_from_ffi(session.file_kind())
}

pub fn effective_syntax_language(
    path: &str,
    standalone: bool,
    canonical_path: Option<&str>,
    kind: FileKind,
) -> Option<&'static str> {
    if kind != FileKind::PlainText {
        return None;
    }
    if standalone {
        resolve_standalone_syntax_language(path, canonical_path)
    } else {
        syntax_language_for_path(path)
    }
}

pub fn is_note_file_name(name: &str) -> bool {
    is_supported_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_tree_entries_puts_directories_first_naturally() {
        let mut entries = vec![
            TreeEntryItem {
                path: "note10.md".into(),
                parent: String::new(),
                name: "note10.md".into(),
                directory: false,
            },
            TreeEntryItem {
                path: "note2.md".into(),
                parent: String::new(),
                name: "note2.md".into(),
                directory: false,
            },
            TreeEntryItem {
                path: "Assets".into(),
                parent: String::new(),
                name: "Assets".into(),
                directory: true,
            },
        ];
        sort_tree_entries(&mut entries);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["Assets", "note2.md", "note10.md"]
        );
    }

    #[test]
    fn static_tool_and_region_roundtrip() {
        for region in PanelRegion::ALL {
            assert_eq!(PanelRegion::parse(region.id()), Some(region));
        }
        for tool in StaticToolKind::ALL {
            assert_eq!(StaticToolKind::parse(tool.id()), Some(tool));
        }
        assert_eq!(StaticToolKind::Files.default_region(), PanelRegion::Left);
        assert_eq!(StaticToolKind::Outline.default_region(), PanelRegion::Right);
        assert_eq!(StaticToolKind::Agent.default_region(), PanelRegion::Right);
    }
}
