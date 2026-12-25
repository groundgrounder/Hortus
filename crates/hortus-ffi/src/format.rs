use hortus_document::format;

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MarkdownFormatAction {
    Paragraph,
    Heading1,
    Heading2,
    Heading3,
    Heading4,
    Heading5,
    Heading6,
    Bold,
    Italic,
    Strikethrough,
    Highlight,
    InlineCode,
    InlineMath,
    Link,
    Wikilink,
    UnorderedList,
    OrderedList,
    TaskList,
    Blockquote,
    Callout,
    CodeBlock,
    BlockMath,
    Table,
    Diagram,
    HorizontalRule,
}
impl From<MarkdownFormatAction> for format::FormatAction {
    fn from(value: MarkdownFormatAction) -> Self {
        match value {
            MarkdownFormatAction::Paragraph => Self::Paragraph,
            MarkdownFormatAction::Heading1 => Self::Heading1,
            MarkdownFormatAction::Heading2 => Self::Heading2,
            MarkdownFormatAction::Heading3 => Self::Heading3,
            MarkdownFormatAction::Heading4 => Self::Heading4,
            MarkdownFormatAction::Heading5 => Self::Heading5,
            MarkdownFormatAction::Heading6 => Self::Heading6,
            MarkdownFormatAction::Bold => Self::Bold,
            MarkdownFormatAction::Italic => Self::Italic,
            MarkdownFormatAction::Strikethrough => Self::Strikethrough,
            MarkdownFormatAction::Highlight => Self::Highlight,
            MarkdownFormatAction::InlineCode => Self::InlineCode,
            MarkdownFormatAction::InlineMath => Self::InlineMath,
            MarkdownFormatAction::Link => Self::Link,
            MarkdownFormatAction::Wikilink => Self::Wikilink,
            MarkdownFormatAction::UnorderedList => Self::UnorderedList,
            MarkdownFormatAction::OrderedList => Self::OrderedList,
            MarkdownFormatAction::TaskList => Self::TaskList,
            MarkdownFormatAction::Blockquote => Self::Blockquote,
            MarkdownFormatAction::Callout => Self::Callout,
            MarkdownFormatAction::CodeBlock => Self::CodeBlock,
            MarkdownFormatAction::BlockMath => Self::BlockMath,
            MarkdownFormatAction::Table => Self::Table,
            MarkdownFormatAction::Diagram => Self::Diagram,
            MarkdownFormatAction::HorizontalRule => Self::HorizontalRule,
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MarkdownFormatContext {
    pub heading_level: u8,
    pub bold: bool,
    pub italic: bool,
    pub strikethrough: bool,
    pub highlight: bool,
    pub inline_code: bool,
    pub inline_math: bool,
    pub link: bool,
    pub wikilink: bool,
    pub unordered_list: bool,
    pub ordered_list: bool,
    pub task_list: bool,
    pub blockquote: bool,
    pub callout: bool,
    pub code_block: bool,
    pub math_block: bool,
    pub table: bool,
    pub diagram: bool,
    pub frontmatter: bool,
    pub formatting_disabled: bool,
    pub block_formatting_disabled: bool,
}
impl From<format::FormatContext> for MarkdownFormatContext {
    fn from(value: format::FormatContext) -> Self {
        Self {
            heading_level: value.heading_level,
            bold: value.bold,
            italic: value.italic,
            strikethrough: value.strikethrough,
            highlight: value.highlight,
            inline_code: value.inline_code,
            inline_math: value.inline_math,
            link: value.link,
            wikilink: value.wikilink,
            unordered_list: value.unordered_list,
            ordered_list: value.ordered_list,
            task_list: value.task_list,
            blockquote: value.blockquote,
            callout: value.callout,
            code_block: value.code_block,
            math_block: value.math_block,
            table: value.table,
            diagram: value.diagram,
            frontmatter: value.frontmatter,
            formatting_disabled: value.formatting_disabled,
            block_formatting_disabled: value.block_formatting_disabled,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MarkdownFormatEdit {
    pub replace_start: u64,
    pub replace_length: u64,
    pub replacement: String,
    pub selection_start: u64,
    pub selection_end: u64,
    pub changed: bool,
}
impl From<format::FormatEdit> for MarkdownFormatEdit {
    fn from(value: format::FormatEdit) -> Self {
        Self {
            replace_start: value.replace_start,
            replace_length: value.replace_length,
            replacement: value.replacement,
            selection_start: value.selection_start,
            selection_end: value.selection_end,
            changed: value.changed,
        }
    }
}

#[uniffi::export]
pub fn markdown_format_context(
    text: String,
    selection_start: u64,
    selection_end: u64,
) -> MarkdownFormatContext {
    format::context(&text, selection_start, selection_end).into()
}

#[uniffi::export]
pub fn apply_markdown_format(
    text: String,
    selection_start: u64,
    selection_end: u64,
    action: MarkdownFormatAction,
) -> MarkdownFormatEdit {
    format::apply(&text, selection_start, selection_end, action.into()).into()
}

use crate::document::DocumentSession;

#[uniffi::export]
impl DocumentSession {
    pub fn format_context(
        &self,
        start_utf16: u64,
        end_utf16: u64,
    ) -> Result<MarkdownFormatContext, crate::CoreError> {
        self.with_core(|state| {
            Ok(state
                .document
                .format_context(start_utf16, end_utf16)?
                .into())
        })
    }

    pub fn apply_format(
        &self,
        start_utf16: u64,
        end_utf16: u64,
        action: MarkdownFormatAction,
    ) -> Result<MarkdownFormatEdit, crate::CoreError> {
        self.with_core(|state| {
            Ok(state
                .document
                .apply_format(start_utf16, end_utf16, action.into())?
                .into())
        })
    }
}
