// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Centralized bilingual copy for the terminal frontend.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Zh,
}

impl Lang {
    pub fn from_env() -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(var) {
                let lower = val.trim().to_ascii_lowercase();
                if lower.starts_with("zh") {
                    return Self::Zh;
                }
                if !lower.is_empty() && lower != "c" && lower != "posix" {
                    return Self::En;
                }
            }
        }
        Self::En
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "en" | "en-us" | "en_us" => Ok(Self::En),
            "zh" | "zh-cn" | "zh_cn" | "zh-hans" => Ok(Self::Zh),
            other => Err(format!("invalid --lang value {other}; expected en or zh")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    ModeRead,
    ModeEdit,
    ModeSource,
    EncodingUtf8,
    EncodingAscii,
    DrawerCloseHint,
    DrawerHeaderDiagram,
    DrawerHeaderMath,
    DrawerHeaderFrontmatter,
    DiagramErrorPrefix,
    MathErrorPrefix,
    StatusSaved,
    StatusSaveFailed,
    StatusConflict,
    StatusMissing,
    StatusModified,
    StatusSwitchedFile,
    EmptyFolder,
    FileSwitcherTitle,
    FileSwitcherEmpty,
    FileSwitcherHint,
    UnsupportedDiagram,
}

pub fn tr(lang: Lang, key: Key) -> &'static str {
    match (lang, key) {
        (Lang::En, Key::ModeRead) => "Read",
        (Lang::Zh, Key::ModeRead) => "阅读",

        (Lang::En, Key::ModeEdit) => "Edit",
        (Lang::Zh, Key::ModeEdit) => "编辑",

        (Lang::En, Key::ModeSource) => "Source",
        (Lang::Zh, Key::ModeSource) => "源码",

        (Lang::En, Key::EncodingUtf8) => "UTF-8",
        (Lang::Zh, Key::EncodingUtf8) => "UTF-8",

        (Lang::En, Key::EncodingAscii) => "Text",
        (Lang::Zh, Key::EncodingAscii) => "纯字符",

        (Lang::En, Key::DrawerCloseHint) => "Esc to collapse",
        (Lang::Zh, Key::DrawerCloseHint) => "按 Esc 收起",

        (Lang::En, Key::DrawerHeaderDiagram) => "Diagram source",
        (Lang::Zh, Key::DrawerHeaderDiagram) => "图表源码",

        (Lang::En, Key::DrawerHeaderMath) => "Formula source",
        (Lang::Zh, Key::DrawerHeaderMath) => "公式源码",

        (Lang::En, Key::DrawerHeaderFrontmatter) => "Properties",
        (Lang::Zh, Key::DrawerHeaderFrontmatter) => "属性",

        (Lang::En, Key::DiagramErrorPrefix) => "Diagram syntax issue",
        (Lang::Zh, Key::DiagramErrorPrefix) => "图表语法问题",

        (Lang::En, Key::MathErrorPrefix) => "Formula syntax issue",
        (Lang::Zh, Key::MathErrorPrefix) => "公式语法问题",

        (Lang::En, Key::StatusSaved) => "Saved",
        (Lang::Zh, Key::StatusSaved) => "已保存",

        (Lang::En, Key::StatusSaveFailed) => "Save failed",
        (Lang::Zh, Key::StatusSaveFailed) => "保存失败",

        (Lang::En, Key::StatusConflict) => "File changed on disk",
        (Lang::Zh, Key::StatusConflict) => "文件已在磁盘改动",

        (Lang::En, Key::StatusMissing) => "File missing on disk",
        (Lang::Zh, Key::StatusMissing) => "磁盘上找不到文件",

        (Lang::En, Key::StatusModified) => "[+]",
        (Lang::Zh, Key::StatusModified) => "[+]",

        (Lang::En, Key::StatusSwitchedFile) => "Opened",
        (Lang::Zh, Key::StatusSwitchedFile) => "已打开",

        (Lang::En, Key::EmptyFolder) => "No supported notes in this folder",
        (Lang::Zh, Key::EmptyFolder) => "当前文件夹没有受支持的笔记",

        (Lang::En, Key::FileSwitcherTitle) => "Open file",
        (Lang::Zh, Key::FileSwitcherTitle) => "切换文件",

        (Lang::En, Key::FileSwitcherEmpty) => "No matching files",
        (Lang::Zh, Key::FileSwitcherEmpty) => "暂无匹配文件",

        (Lang::En, Key::FileSwitcherHint) => "Enter open · Esc cancel",
        (Lang::Zh, Key::FileSwitcherHint) => "Enter 打开 · Esc 取消",

        (Lang::En, Key::UnsupportedDiagram) => "Diagram preview unavailable",
        (Lang::Zh, Key::UnsupportedDiagram) => "当前图表暂不支持预览",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_KEYS: &[Key] = &[
        Key::ModeRead,
        Key::ModeEdit,
        Key::ModeSource,
        Key::EncodingUtf8,
        Key::EncodingAscii,
        Key::DrawerCloseHint,
        Key::DrawerHeaderDiagram,
        Key::DrawerHeaderMath,
        Key::DrawerHeaderFrontmatter,
        Key::DiagramErrorPrefix,
        Key::MathErrorPrefix,
        Key::StatusSaved,
        Key::StatusSaveFailed,
        Key::StatusConflict,
        Key::StatusMissing,
        Key::StatusModified,
        Key::StatusSwitchedFile,
        Key::EmptyFolder,
        Key::FileSwitcherTitle,
        Key::FileSwitcherEmpty,
        Key::FileSwitcherHint,
        Key::UnsupportedDiagram,
    ];

    #[test]
    fn copy_avoids_forbidden_and_internal_terms() {
        let forbidden = [
            "实时预览",
            "U+10EEEE",
            "OSC 66",
            "Vault",
            "vault",
            "知识库",
            "笔记库",
            "智能体",
            "Preferences",
            "IDE",
            "KiB",
            "MiB",
            "Mermaid",
            "RaTeX",
            "KaTeX",
            "Rust",
            "原子保存",
            "……",
            "...",
            "“",
            "”",
        ];
        for &key in ALL_KEYS {
            for lang in [Lang::En, Lang::Zh] {
                let text = tr(lang, key);
                assert!(!text.trim().is_empty(), "{lang:?} {key:?} empty");
                for word in forbidden {
                    assert!(
                        !text.contains(word),
                        "{lang:?} {key:?} leaked forbidden word {word:?}: {text:?}"
                    );
                }
            }
        }
        assert_eq!(tr(Lang::Zh, Key::ModeRead), "阅读");
        assert_eq!(tr(Lang::Zh, Key::ModeEdit), "编辑");
        assert_eq!(tr(Lang::Zh, Key::ModeSource), "源码");
    }
}
