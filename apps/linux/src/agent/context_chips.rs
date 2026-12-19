// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Agent 输入区笔记与选区上下文芯片模型、去重规则、紧凑徽标格式与结构化提示词拼装。

use crate::i18n::{Key, fmt1};
use std::path::Path;

const TOOLTIP_PREVIEW_MAX_CHARS: usize = 160;

pub struct NoteSelection {
    pub source_path: Option<String>,
    pub text: String,
    pub lines: Option<(i32, i32)>,
}

/// 输入区附加到下一次发送的一次性上下文芯片。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextChip {
    ActiveNote {
        relpath: String,
    },
    Selection {
        source_path: Option<String>,
        lines: Option<(i32, i32)>,
        text: String,
    },
}

/// 添加当前笔记路径芯片；同路径已存在时去重返回 `false`，不重复追加。
pub fn add_active_note_chip(chips: &mut Vec<ContextChip>, relpath: String) -> bool {
    let trimmed = relpath.trim();
    if trimmed.is_empty() {
        return false;
    }
    let normalized = trimmed.to_string();
    let exists = chips.iter().any(
        |c| matches!(c, ContextChip::ActiveNote { relpath: existing } if existing == &normalized),
    );
    if exists {
        return false;
    }
    chips.push(ContextChip::ActiveNote {
        relpath: normalized,
    });
    true
}

/// 添加或替换选区芯片；已有选区芯片时替换为最新选区（内容与来源完全一致时返回 `false`）。
pub fn add_selection_chip(
    chips: &mut Vec<ContextChip>,
    source_path: Option<String>,
    lines: Option<(i32, i32)>,
    text: String,
) -> bool {
    if text.trim().is_empty() {
        return false;
    }
    let clean_source = source_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let next = ContextChip::Selection {
        source_path: clean_source,
        lines,
        text,
    };
    if let Some(existing) = chips
        .iter_mut()
        .find(|c| matches!(c, ContextChip::Selection { .. }))
    {
        if *existing == next {
            return false;
        }
        *existing = next;
        return true;
    }
    chips.push(next);
    true
}

/// 生成芯片与用户消息顶部展示的紧凑简短标签。
pub fn chip_compact_label(chip: &ContextChip) -> String {
    match chip {
        ContextChip::ActiveNote { relpath } => Path::new(relpath)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(relpath)
            .to_string(),
        ContextChip::Selection {
            source_path: Some(path),
            lines: Some((first, last)),
            ..
        } => {
            let name = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(path);
            if first == last {
                format!("{name} (L{first})")
            } else {
                format!("{name} (L{first}-L{last})")
            }
        }
        ContextChip::Selection { text, .. } => {
            let count = text.chars().filter(|c| !c.is_control()).count().max(1);
            fmt1(Key::AgentContextChipSelectionLabel, count)
        }
    }
}

/// 生成芯片完整悬停提示文本（完整相对路径或选区来源与节选预览）。
pub fn chip_tooltip(chip: &ContextChip) -> String {
    match chip {
        ContextChip::ActiveNote { relpath } => relpath.clone(),
        ContextChip::Selection {
            source_path, text, ..
        } => {
            let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut preview: String = collapsed.chars().take(TOOLTIP_PREVIEW_MAX_CHARS).collect();
            if collapsed.chars().count() > TOOLTIP_PREVIEW_MAX_CHARS {
                preview.push('…');
            }
            match source_path {
                Some(path) if !path.is_empty() => format!("{path}\n{preview}"),
                _ => preview,
            }
        }
    }
}

pub fn chip_icon_name(chip: &ContextChip) -> &'static str {
    match chip {
        ContextChip::ActiveNote { .. } => "text-x-generic-symbolic",
        ContextChip::Selection { .. } => "edit-select-all-symbolic",
    }
}

/// 将已附加的上下文芯片以清晰结构化 Markdown 前导语拼入提交给引擎的 `TurnInput.text`。
/// 无芯片时原样返回 `user_text`，不做任何多余包装。
pub fn compose_prompt_with_context(chips: &[ContextChip], user_text: &str) -> String {
    if chips.is_empty() {
        return user_text.to_string();
    }
    let mut out = String::new();
    out.push_str("[Context]\n");
    for chip in chips {
        match chip {
            ContextChip::ActiveNote { relpath } => {
                out.push_str("- Note: `");
                out.push_str(relpath);
                out.push_str("`\n");
            }
            ContextChip::Selection {
                source_path, text, ..
            } => {
                match source_path.as_deref().filter(|s| !s.is_empty()) {
                    Some(path) => {
                        out.push_str("- Selection (`");
                        out.push_str(path);
                        out.push_str("`):\n");
                    }
                    None => {
                        out.push_str("- Selection:\n");
                    }
                }
                for line in text.replace("\r\n", "\n").replace('\r', "\n").lines() {
                    if line.is_empty() {
                        out.push_str(">\n");
                    } else {
                        out.push_str("> ");
                        out.push_str(line);
                        out.push('\n');
                    }
                }
            }
        }
    }
    out.push_str("\n---\n\n");
    out.push_str(user_text);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_chips_dedup_notes_and_replace_latest_selection() {
        let mut chips = Vec::new();
        assert!(add_active_note_chip(&mut chips, "notes/Alpha.md".into()));
        assert!(!add_active_note_chip(&mut chips, "notes/Alpha.md".into()));
        assert!(add_active_note_chip(&mut chips, "notes/Beta.md".into()));
        assert_eq!(chips.len(), 2);

        assert!(add_selection_chip(
            &mut chips,
            Some("notes/Alpha.md".into()),
            None,
            "first excerpt".into()
        ));
        assert_eq!(chips.len(), 3);
        assert!(!add_selection_chip(
            &mut chips,
            Some("notes/Alpha.md".into()),
            None,
            "first excerpt".into()
        ));
        assert!(add_selection_chip(
            &mut chips,
            Some("notes/Beta.md".into()),
            None,
            "updated excerpt".into()
        ));
        assert_eq!(chips.len(), 3);
        assert_eq!(
            chips[2],
            ContextChip::Selection {
                source_path: Some("notes/Beta.md".into()),
                lines: None,
                text: "updated excerpt".into(),
            }
        );
        assert_eq!(chip_compact_label(&chips[0]), "Alpha.md");
        assert!(chip_tooltip(&chips[2]).contains("notes/Beta.md"));
        assert!(chip_tooltip(&chips[2]).contains("updated excerpt"));
    }

    #[test]
    fn compose_prompt_with_context_passthrough_and_structured_preamble() {
        assert_eq!(
            compose_prompt_with_context(&[], "Explain this note"),
            "Explain this note"
        );

        let chips = vec![
            ContextChip::ActiveNote {
                relpath: "guide/Architecture.md".into(),
            },
            ContextChip::Selection {
                source_path: Some("guide/Architecture.md".into()),
                lines: None,
                text: "Line one\n\nLine two".into(),
            },
        ];
        let prompt = compose_prompt_with_context(&chips, "Please summarize.");
        assert!(prompt.starts_with("[Context]\n"));
        assert!(prompt.contains("- Note: `guide/Architecture.md`\n"));
        assert!(prompt.contains("- Selection (`guide/Architecture.md`):\n"));
        assert!(prompt.contains("> Line one\n>\n> Line two\n"));
        assert!(prompt.ends_with("\n---\n\nPlease summarize."));
    }
}
