use hortus_ffi::{MarkdownFormatAction::*, apply_markdown_format, markdown_format_context};

#[test]
fn all_actions_cross_the_native_boundary() {
    let actions = [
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
    ];
    for action in actions {
        let text = if action == Paragraph {
            "# 😀"
        } else {
            "😀"
        };
        let e = apply_markdown_format(text.into(), u64::MAX, 0, action);
        assert!(e.changed, "{action:?}");
        let mut doc = hortus_document::Document::new(text);
        doc.replace(
            e.replace_start as usize,
            e.replace_length as usize,
            &e.replacement,
        )
        .unwrap();
        let out = doc.text().unwrap();
        let c = markdown_format_context(out.clone(), e.selection_start, e.selection_end);
        assert!(
            match action {
                Paragraph => out == "😀",
                Heading1 => c.heading_level == 1,
                Heading2 => c.heading_level == 2,
                Heading3 => c.heading_level == 3,
                Heading4 => c.heading_level == 4,
                Heading5 => c.heading_level == 5,
                Heading6 => c.heading_level == 6,
                Bold => c.bold,
                Italic => c.italic,
                Strikethrough => c.strikethrough,
                Highlight => c.highlight,
                InlineCode => c.inline_code,
                InlineMath => c.inline_math,
                Link => c.link,
                Wikilink => c.wikilink,
                UnorderedList => c.unordered_list,
                OrderedList => c.ordered_list,
                TaskList => c.task_list,
                Blockquote => c.blockquote,
                Callout => c.callout,
                CodeBlock => c.code_block && !c.diagram,
                BlockMath => c.math_block,
                Table => c.table && c.block_formatting_disabled && !c.formatting_disabled,
                Diagram => c.diagram && c.code_block && c.formatting_disabled,
                HorizontalRule => out == "---\n",
            },
            "{action:?} {out:?} {c:?}"
        );
    }
    let c = markdown_format_context("---\nx: y\n---\n".into(), 0, 0);
    assert!(c.frontmatter && c.formatting_disabled && c.block_formatting_disabled);
}
