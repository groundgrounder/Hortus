// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 底部格式工具栏纯函数真源：显隐策略、状态与权限判定、窄宽响应式分区布局。

use crate::i18n::Key;
use hortus_ffi::{MarkdownFormatAction, MarkdownFormatContext};

pub const FORMAT_TOOLBAR_HEIGHT_PX: i32 = 36;
pub const FORMAT_TOOLBAR_BUTTON_SIZE_PX: i32 = 26;
pub const FORMAT_TOOLBAR_HEADING_WIDTH_PX: i32 = 52;
pub const FORMAT_TOOLBAR_MORE_WIDTH_PX: i32 = 26;
pub const FORMAT_TOOLBAR_ITEM_GAP_PX: i32 = 2;
pub const FORMAT_TOOLBAR_GROUP_SEP_WIDTH_PX: i32 = 11;
pub const FORMAT_TOOLBAR_HORIZONTAL_PADDING_PX: i32 = 16;

/// 全部 25 项共享 Markdown 格式动作（按工具栏 5 组顺序排列）。
#[cfg(test)]
pub const ALL_FORMAT_ACTIONS: [MarkdownFormatAction; 25] = [
    MarkdownFormatAction::Paragraph,
    MarkdownFormatAction::Heading1,
    MarkdownFormatAction::Heading2,
    MarkdownFormatAction::Heading3,
    MarkdownFormatAction::Heading4,
    MarkdownFormatAction::Heading5,
    MarkdownFormatAction::Heading6,
    MarkdownFormatAction::Bold,
    MarkdownFormatAction::Italic,
    MarkdownFormatAction::Strikethrough,
    MarkdownFormatAction::Highlight,
    MarkdownFormatAction::InlineCode,
    MarkdownFormatAction::InlineMath,
    MarkdownFormatAction::Link,
    MarkdownFormatAction::Wikilink,
    MarkdownFormatAction::UnorderedList,
    MarkdownFormatAction::OrderedList,
    MarkdownFormatAction::TaskList,
    MarkdownFormatAction::Blockquote,
    MarkdownFormatAction::Callout,
    MarkdownFormatAction::CodeBlock,
    MarkdownFormatAction::BlockMath,
    MarkdownFormatAction::Table,
    MarkdownFormatAction::Diagram,
    MarkdownFormatAction::HorizontalRule,
];

/// 标题下拉菜单内的 7 项动作。
pub const HEADING_MENU_ACTIONS: [MarkdownFormatAction; 7] = [
    MarkdownFormatAction::Paragraph,
    MarkdownFormatAction::Heading1,
    MarkdownFormatAction::Heading2,
    MarkdownFormatAction::Heading3,
    MarkdownFormatAction::Heading4,
    MarkdownFormatAction::Heading5,
    MarkdownFormatAction::Heading6,
];

/// 8 项行内格式动作（表格格内编辑与 GFM 表格源码光标下保持启用）。
#[cfg(test)]
pub const INLINE_FORMAT_ACTIONS: [MarkdownFormatAction; 8] = [
    MarkdownFormatAction::Bold,
    MarkdownFormatAction::Italic,
    MarkdownFormatAction::Strikethrough,
    MarkdownFormatAction::Highlight,
    MarkdownFormatAction::InlineCode,
    MarkdownFormatAction::InlineMath,
    MarkdownFormatAction::Link,
    MarkdownFormatAction::Wikilink,
];

/// 工具栏 5 组功能分区。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FormatToolbarGroup {
    Heading,
    Inline,
    Links,
    ListsAndQuote,
    Blocks,
}

/// 顶层 19 个控件槽位（1 标题下拉 + 18 独立动作按钮，合计完整覆盖 25 项动作）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatToolbarControl {
    HeadingMenu,
    Action(MarkdownFormatAction),
}

pub const ALL_TOP_LEVEL_CONTROLS: [FormatToolbarControl; 19] = [
    FormatToolbarControl::HeadingMenu,
    FormatToolbarControl::Action(MarkdownFormatAction::Bold),
    FormatToolbarControl::Action(MarkdownFormatAction::Italic),
    FormatToolbarControl::Action(MarkdownFormatAction::Strikethrough),
    FormatToolbarControl::Action(MarkdownFormatAction::Highlight),
    FormatToolbarControl::Action(MarkdownFormatAction::InlineCode),
    FormatToolbarControl::Action(MarkdownFormatAction::InlineMath),
    FormatToolbarControl::Action(MarkdownFormatAction::Link),
    FormatToolbarControl::Action(MarkdownFormatAction::Wikilink),
    FormatToolbarControl::Action(MarkdownFormatAction::UnorderedList),
    FormatToolbarControl::Action(MarkdownFormatAction::OrderedList),
    FormatToolbarControl::Action(MarkdownFormatAction::TaskList),
    FormatToolbarControl::Action(MarkdownFormatAction::Blockquote),
    FormatToolbarControl::Action(MarkdownFormatAction::Callout),
    FormatToolbarControl::Action(MarkdownFormatAction::CodeBlock),
    FormatToolbarControl::Action(MarkdownFormatAction::BlockMath),
    FormatToolbarControl::Action(MarkdownFormatAction::Table),
    FormatToolbarControl::Action(MarkdownFormatAction::Diagram),
    FormatToolbarControl::Action(MarkdownFormatAction::HorizontalRule),
];

impl FormatToolbarControl {
    pub const fn group(self) -> FormatToolbarGroup {
        match self {
            Self::HeadingMenu => FormatToolbarGroup::Heading,
            Self::Action(
                MarkdownFormatAction::Bold
                | MarkdownFormatAction::Italic
                | MarkdownFormatAction::Strikethrough
                | MarkdownFormatAction::Highlight
                | MarkdownFormatAction::InlineCode
                | MarkdownFormatAction::InlineMath,
            ) => FormatToolbarGroup::Inline,
            Self::Action(MarkdownFormatAction::Link | MarkdownFormatAction::Wikilink) => {
                FormatToolbarGroup::Links
            }
            Self::Action(
                MarkdownFormatAction::UnorderedList
                | MarkdownFormatAction::OrderedList
                | MarkdownFormatAction::TaskList
                | MarkdownFormatAction::Blockquote,
            ) => FormatToolbarGroup::ListsAndQuote,
            Self::Action(
                MarkdownFormatAction::Callout
                | MarkdownFormatAction::CodeBlock
                | MarkdownFormatAction::BlockMath
                | MarkdownFormatAction::Table
                | MarkdownFormatAction::Diagram
                | MarkdownFormatAction::HorizontalRule,
            ) => FormatToolbarGroup::Blocks,
            Self::Action(_) => FormatToolbarGroup::Heading,
        }
    }

    pub const fn width_px(self) -> i32 {
        match self {
            Self::HeadingMenu => FORMAT_TOOLBAR_HEADING_WIDTH_PX,
            Self::Action(_) => FORMAT_TOOLBAR_BUTTON_SIZE_PX,
        }
    }

    pub fn expand_actions(self) -> &'static [MarkdownFormatAction] {
        match self {
            Self::HeadingMenu => &HEADING_MENU_ACTIONS,
            Self::Action(MarkdownFormatAction::Bold) => &[MarkdownFormatAction::Bold],
            Self::Action(MarkdownFormatAction::Italic) => &[MarkdownFormatAction::Italic],
            Self::Action(MarkdownFormatAction::Strikethrough) => {
                &[MarkdownFormatAction::Strikethrough]
            }
            Self::Action(MarkdownFormatAction::Highlight) => &[MarkdownFormatAction::Highlight],
            Self::Action(MarkdownFormatAction::InlineCode) => &[MarkdownFormatAction::InlineCode],
            Self::Action(MarkdownFormatAction::InlineMath) => &[MarkdownFormatAction::InlineMath],
            Self::Action(MarkdownFormatAction::Link) => &[MarkdownFormatAction::Link],
            Self::Action(MarkdownFormatAction::Wikilink) => &[MarkdownFormatAction::Wikilink],
            Self::Action(MarkdownFormatAction::UnorderedList) => {
                &[MarkdownFormatAction::UnorderedList]
            }
            Self::Action(MarkdownFormatAction::OrderedList) => &[MarkdownFormatAction::OrderedList],
            Self::Action(MarkdownFormatAction::TaskList) => &[MarkdownFormatAction::TaskList],
            Self::Action(MarkdownFormatAction::Blockquote) => &[MarkdownFormatAction::Blockquote],
            Self::Action(MarkdownFormatAction::Callout) => &[MarkdownFormatAction::Callout],
            Self::Action(MarkdownFormatAction::CodeBlock) => &[MarkdownFormatAction::CodeBlock],
            Self::Action(MarkdownFormatAction::BlockMath) => &[MarkdownFormatAction::BlockMath],
            Self::Action(MarkdownFormatAction::Table) => &[MarkdownFormatAction::Table],
            Self::Action(MarkdownFormatAction::Diagram) => &[MarkdownFormatAction::Diagram],
            Self::Action(MarkdownFormatAction::HorizontalRule) => {
                &[MarkdownFormatAction::HorizontalRule]
            }
            Self::Action(_) => &HEADING_MENU_ACTIONS,
        }
    }
}

/// 唯一显隐策略纯函数真源（文件夹窗与单文件轻量窗共用）。
pub struct FormatToolbarPolicy;

impl FormatToolbarPolicy {
    pub const fn is_visible(
        loaded_valid: bool,
        editing: bool,
        is_markdown: bool,
        focus_open: bool,
        user_enabled: bool,
    ) -> bool {
        loaded_valid && editing && is_markdown && !focus_open && user_enabled
    }
}

/// 工具栏只读/保护/组合态与光标上下文统一状态快照。
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct FormatToolbarState {
    pub context: MarkdownFormatContext,
    pub is_composing: bool,
    pub is_editing_table_cell: bool,
    pub is_editing_code_block: bool,
    pub is_read_only_or_locked: bool,
}

impl FormatToolbarState {
    pub const fn is_inline_action(action: MarkdownFormatAction) -> bool {
        matches!(
            action,
            MarkdownFormatAction::Bold
                | MarkdownFormatAction::Italic
                | MarkdownFormatAction::Strikethrough
                | MarkdownFormatAction::Highlight
                | MarkdownFormatAction::InlineCode
                | MarkdownFormatAction::InlineMath
                | MarkdownFormatAction::Link
                | MarkdownFormatAction::Wikilink
        )
    }

    pub const fn is_fully_disabled(&self) -> bool {
        self.is_read_only_or_locked
            || self.is_composing
            || self.is_editing_code_block
            || self.context.formatting_disabled
            || self.context.frontmatter
            || self.context.code_block
            || self.context.math_block
    }

    pub const fn is_block_disabled(&self) -> bool {
        self.is_fully_disabled()
            || self.is_editing_table_cell
            || self.context.block_formatting_disabled
            || self.context.table
    }

    pub const fn is_enabled(&self, action: MarkdownFormatAction) -> bool {
        if self.is_fully_disabled() {
            return false;
        }
        if Self::is_inline_action(action) {
            true
        } else {
            !self.is_block_disabled()
        }
    }

    pub const fn is_active(&self, action: MarkdownFormatAction) -> bool {
        if self.is_fully_disabled() {
            return false;
        }
        match action {
            MarkdownFormatAction::Paragraph => {
                !self.is_block_disabled() && self.context.heading_level == 0
            }
            MarkdownFormatAction::Heading1 => self.context.heading_level == 1,
            MarkdownFormatAction::Heading2 => self.context.heading_level == 2,
            MarkdownFormatAction::Heading3 => self.context.heading_level == 3,
            MarkdownFormatAction::Heading4 => self.context.heading_level == 4,
            MarkdownFormatAction::Heading5 => self.context.heading_level == 5,
            MarkdownFormatAction::Heading6 => self.context.heading_level == 6,
            MarkdownFormatAction::Bold => self.context.bold,
            MarkdownFormatAction::Italic => self.context.italic,
            MarkdownFormatAction::Strikethrough => self.context.strikethrough,
            MarkdownFormatAction::Highlight => self.context.highlight,
            MarkdownFormatAction::InlineCode => self.context.inline_code,
            MarkdownFormatAction::InlineMath => self.context.inline_math,
            MarkdownFormatAction::Link => self.context.link,
            MarkdownFormatAction::Wikilink => self.context.wikilink,
            MarkdownFormatAction::UnorderedList => self.context.unordered_list,
            MarkdownFormatAction::OrderedList => self.context.ordered_list,
            MarkdownFormatAction::TaskList => self.context.task_list,
            MarkdownFormatAction::Blockquote => self.context.blockquote,
            MarkdownFormatAction::Callout => self.context.callout,
            MarkdownFormatAction::CodeBlock => {
                self.context.code_block || self.is_editing_code_block
            }
            MarkdownFormatAction::BlockMath => self.context.math_block,
            MarkdownFormatAction::Table => self.context.table || self.is_editing_table_cell,
            MarkdownFormatAction::Diagram => self.context.diagram,
            MarkdownFormatAction::HorizontalRule => false,
        }
    }

    pub const fn heading_badge(&self) -> &'static str {
        if self.is_fully_disabled() || self.is_block_disabled() {
            return "T";
        }
        match self.context.heading_level {
            1 => "H1",
            2 => "H2",
            3 => "H3",
            4 => "H4",
            5 => "H5",
            6 => "H6",
            _ => "T",
        }
    }

    pub const fn is_heading_active(&self) -> bool {
        !self.is_block_disabled()
            && self.context.heading_level >= 1
            && self.context.heading_level <= 6
    }
}

/// 窄宽响应式分区结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatToolbarPartition {
    pub visible: Vec<FormatToolbarControl>,
    pub overflow: Vec<FormatToolbarControl>,
    pub estimated_width: i32,
}

impl FormatToolbarPartition {
    pub fn has_overflow(&self) -> bool {
        !self.overflow.is_empty()
    }

    #[cfg(test)]
    pub fn visible_actions(&self) -> Vec<MarkdownFormatAction> {
        self.visible
            .iter()
            .flat_map(|c| c.expand_actions().iter().copied())
            .collect()
    }

    #[cfg(test)]
    pub fn overflow_actions(&self) -> Vec<MarkdownFormatAction> {
        self.overflow
            .iter()
            .flat_map(|c| c.expand_actions().iter().copied())
            .collect()
    }
}

/// 响应式分区纯函数：宽屏 5 组全显，窄宽先整组从尾部收折，极窄时逐项降级。
pub struct FormatToolbarLayout;

impl FormatToolbarLayout {
    pub fn estimate_width(visible: &[FormatToolbarControl], has_overflow: bool) -> i32 {
        let mut width = FORMAT_TOOLBAR_HORIZONTAL_PADDING_PX;
        let mut prev_group: Option<FormatToolbarGroup> = None;
        for &ctrl in visible {
            let group = ctrl.group();
            if let Some(prev) = prev_group {
                width += if prev == group {
                    FORMAT_TOOLBAR_ITEM_GAP_PX
                } else {
                    FORMAT_TOOLBAR_GROUP_SEP_WIDTH_PX
                };
            }
            width += ctrl.width_px();
            prev_group = Some(group);
        }
        if has_overflow {
            if prev_group.is_some() {
                width += FORMAT_TOOLBAR_GROUP_SEP_WIDTH_PX;
            }
            width += FORMAT_TOOLBAR_MORE_WIDTH_PX;
        }
        width
    }

    pub fn compute(available_width: i32) -> FormatToolbarPartition {
        let all: Vec<FormatToolbarControl> = ALL_TOP_LEVEL_CONTROLS.to_vec();
        let full_w = Self::estimate_width(&all, false);
        if full_w <= available_width {
            return FormatToolbarPartition {
                visible: all,
                overflow: Vec::new(),
                estimated_width: full_w,
            };
        }

        // 优先从尾部按整组收折（5 组 -> 4 组 -> 3 组 -> 2 组）
        const GROUP_PREFIX_COUNTS: [usize; 3] = [13, 9, 7];
        for prefix_len in GROUP_PREFIX_COUNTS {
            let visible = all[..prefix_len].to_vec();
            let est = Self::estimate_width(&visible, true);
            if est <= available_width {
                return FormatToolbarPartition {
                    visible,
                    overflow: all[prefix_len..].to_vec(),
                    estimated_width: est,
                };
            }
        }

        // 极窄宽度下从第 2 组末尾逐项降级，保证总宽不超过可用宽度且所有动作仍经溢出菜单可达
        for prefix_len in (0..7).rev() {
            let visible = all[..prefix_len].to_vec();
            let est = Self::estimate_width(&visible, true);
            if est <= available_width || prefix_len == 0 {
                return FormatToolbarPartition {
                    visible,
                    overflow: all[prefix_len..].to_vec(),
                    estimated_width: est,
                };
            }
        }

        FormatToolbarPartition {
            visible: Vec::new(),
            overflow: all,
            estimated_width: Self::estimate_width(&[], true),
        }
    }
}

pub const fn action_label_key(action: MarkdownFormatAction) -> Key {
    match action {
        MarkdownFormatAction::Paragraph => Key::FormatParagraph,
        MarkdownFormatAction::Heading1 => Key::FormatHeading1,
        MarkdownFormatAction::Heading2 => Key::FormatHeading2,
        MarkdownFormatAction::Heading3 => Key::FormatHeading3,
        MarkdownFormatAction::Heading4 => Key::FormatHeading4,
        MarkdownFormatAction::Heading5 => Key::FormatHeading5,
        MarkdownFormatAction::Heading6 => Key::FormatHeading6,
        MarkdownFormatAction::Bold => Key::FormatBold,
        MarkdownFormatAction::Italic => Key::FormatItalic,
        MarkdownFormatAction::Strikethrough => Key::FormatStrikethrough,
        MarkdownFormatAction::Highlight => Key::FormatHighlight,
        MarkdownFormatAction::InlineCode => Key::FormatInlineCode,
        MarkdownFormatAction::InlineMath => Key::FormatInlineMath,
        MarkdownFormatAction::Link => Key::FormatLink,
        MarkdownFormatAction::Wikilink => Key::FormatWikilink,
        MarkdownFormatAction::UnorderedList => Key::FormatUnorderedList,
        MarkdownFormatAction::OrderedList => Key::FormatOrderedList,
        MarkdownFormatAction::TaskList => Key::FormatTaskList,
        MarkdownFormatAction::Blockquote => Key::FormatBlockquote,
        MarkdownFormatAction::Callout => Key::FormatCallout,
        MarkdownFormatAction::CodeBlock => Key::FormatCodeBlock,
        MarkdownFormatAction::BlockMath => Key::FormatBlockMath,
        MarkdownFormatAction::Table => Key::FormatTable,
        MarkdownFormatAction::Diagram => Key::FormatDiagram,
        MarkdownFormatAction::HorizontalRule => Key::FormatHorizontalRule,
    }
}

pub const fn action_tooltip_key(action: MarkdownFormatAction) -> Key {
    match action {
        MarkdownFormatAction::Bold => Key::FormatBoldTooltip,
        MarkdownFormatAction::Italic => Key::FormatItalicTooltip,
        other => action_label_key(other),
    }
}

pub const fn heading_action_badge(action: MarkdownFormatAction) -> &'static str {
    match action {
        MarkdownFormatAction::Heading1 => "H1",
        MarkdownFormatAction::Heading2 => "H2",
        MarkdownFormatAction::Heading3 => "H3",
        MarkdownFormatAction::Heading4 => "H4",
        MarkdownFormatAction::Heading5 => "H5",
        MarkdownFormatAction::Heading6 => "H6",
        _ => "T",
    }
}
