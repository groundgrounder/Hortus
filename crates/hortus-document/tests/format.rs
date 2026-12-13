use hortus_document::{
    Document,
    format::{
        FormatAction::{self, *},
        apply, context,
    },
    markdown, media,
};
const ALL: [FormatAction; 25] = [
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

fn edit(text: &str, a: u64, b: u64, action: FormatAction) -> (String, u64, u64) {
    let e = apply(text, a, b, action);
    let mut doc = Document::new(text);
    if e.changed {
        doc.replace(
            e.replace_start as usize,
            e.replace_length as usize,
            &e.replacement,
        )
        .unwrap();
    } else {
        assert_eq!(e.replace_length, 0);
        assert!(e.replacement.is_empty())
    }
    let out = doc.text().unwrap();
    assert_eq!(out != text, e.changed);
    assert!(e.selection_start <= e.selection_end);
    for pos in [e.selection_start, e.selection_end] {
        let mut offset = 0;
        for c in out.chars() {
            if offset >= pos {
                break;
            }
            offset += c.len_utf16() as u64
        }
        assert_eq!(offset, pos, "{text:?} {action:?} {e:?}");
    }
    (out, e.selection_start, e.selection_end)
}
fn all(s: &str, action: FormatAction) -> String {
    edit(s, 0, u64::MAX, action).0
}

#[test]
fn inline_toggles() {
    for (action, empty, full) in [
        (Bold, "****", "**abc**"),
        (Italic, "**", "*abc*"),
        (Strikethrough, "~~~~", "~~abc~~"),
        (Highlight, "====", "==abc=="),
        (InlineCode, "``", "`abc`"),
        (InlineMath, "$$", "$abc$"),
        (Link, "[]()", "[abc]()"),
        (Wikilink, "[[]]", "[[abc]]"),
    ] {
        let (text, a, b) = edit("", 0, 0, action);
        assert_eq!(text, empty);
        let c = context(&text, a, b);
        assert!(
            match action {
                Bold => c.bold,
                Italic => c.italic,
                Strikethrough => c.strikethrough,
                Highlight => c.highlight,
                InlineCode => c.inline_code,
                InlineMath => c.inline_math,
                Link => c.link,
                Wikilink => c.wikilink,
                _ => false,
            },
            "{text} {c:?}"
        );
        assert_eq!(edit(&text, a, b, action), ("".to_string(), 0, 0));
        assert_eq!(all("abc", action), full);
        assert_eq!(all(full, action), "abc");
        let mid = full.find('b').unwrap() as u64;
        assert_eq!(edit(full, mid, mid, action), ("abc".into(), 1, 1));
    }
    let c = context("***text***", 5, 5);
    assert!(c.bold && c.italic);
    for pos in [1, 4, 7] {
        assert!(!context("**text**", pos, pos).italic);
    }
    for (a, b) in [(0, 10), (3, 7), (4, 4)] {
        assert_eq!(edit("***text***", a, b, Bold).0, "*text*");
        assert_eq!(edit("***text***", a, b, Italic).0, "**text**");
    }
    assert_eq!(edit("**text**", 2, 6, Italic).0, "***text***");
    assert_eq!(all("one\n\n**two**", Bold), "**one**\n\ntwo");
    assert_eq!(all("`a`b", InlineCode), "`` `a`b ``");
    assert_eq!(all("`` `a`b ``", InlineCode), "`a`b");
}

#[test]
fn links() {
    for url in ["http://a", "https://a", "mailto:x"] {
        assert_eq!(edit(url, 0, 99, Link), (format!("[]({url})"), 1, 1));
    }
    assert_eq!(edit("abc", 0, 3, Link), ("[abc]()".into(), 6, 6));
    assert_eq!(edit("[abc](u)", 2, 3, Link), ("abc".into(), 1, 2));
    assert_eq!(edit("[[target|alias]]", 3, 3, Wikilink).0, "target|alias");
    assert!(!context("![abc](u)", 3, 3).link);
    assert!(!context("![[abc]]", 3, 3).wikilink);
}

#[test]
fn prefixes() {
    for (i, a) in ALL[1..7].iter().enumerate() {
        let s = all("- item", *a);
        assert_eq!(context(&s, 0, 99).heading_level, i as u8 + 1);
        assert_eq!(all(&s, *a), "item");
        assert_eq!(all(&s, TaskList), "- [ ] item");
    }
    assert_eq!(context("## x\n\n## y", 0, 99).heading_level, 2);
    assert_eq!(context("## x\n# y", 0, 99).heading_level, 0);
    assert_eq!(edit("a\nb", 0, 2, Heading1).0, "# a\nb");
    assert_eq!(
        all("\t- a\r\n\r\n  * [X] b", OrderedList),
        "\t1. a\r\n\r\n  2. b"
    );
    assert_eq!(edit("abc", 1, 1, UnorderedList), ("- abc".into(), 3, 3));
    assert_eq!(edit("- abc", 3, 3, UnorderedList), ("abc".into(), 1, 1));
    assert_eq!(edit("", 0, 0, TaskList), ("- [ ] ".into(), 6, 6));
    assert_eq!(all("> # a\n2) b", Paragraph), "a\nb");
    assert!(!apply("a", 0, 1, Paragraph).changed);
    assert_eq!(all("> a\n>b", Blockquote), "a\nb");
    let c = context("+ [x] a", 2, 2);
    assert!(c.task_list && !c.unordered_list);
    let c = context("* a", 2, 2);
    assert!(c.unordered_list && !c.task_list);
    assert!(context("12) x", 0, 0).ordered_list);
}

#[test]
fn callouts() {
    for s in ["", "abc", "a\nb"] {
        let (out, a, b) = edit(s, 0, 99, Callout);
        assert!(out.starts_with("> [!note]\n> "));
        let c = context(&out, a, b);
        assert!(c.callout && !c.blockquote);
        assert_eq!(edit(&out, a, b, Callout).0, s);
    }
    assert_eq!(
        edit("> [!tip] Title\n> abc\n> def", 19, 19, Callout).0,
        "Title\nabc\ndef"
    );
    let c = context("> hello\n> world", 9, 9);
    assert!(!c.callout && c.blockquote);
}

#[test]
fn structures() {
    assert_eq!(
        edit("a```bc", 1, 5, CodeBlock),
        ("a\n````\n```b\n````\nc".into(), 6, 6)
    );
    assert_eq!(edit("", 0, 0, CodeBlock), ("```\n\n```".into(), 4, 4));
    assert_eq!(edit("x", 0, 1, BlockMath), ("$$\nx\n$$".into(), 3, 4));
    assert_eq!(edit("", 0, 0, BlockMath), ("$$\n\n$$".into(), 3, 3));
    let (table, a, b) = edit("", 0, 0, Table);
    assert_eq!((a, b), (2, 2));
    let t = media::Table::parse(&table).unwrap().1;
    assert_eq!(t.rows.len(), 2);
    assert!(t.rows.iter().all(|row| row.len() == 2));
    let (diagram, a, b) = edit("ab", 1, 1, Diagram);
    assert_eq!(&diagram[a as usize..b as usize], "A --> B");
    assert!(diagram.starts_with("a\n\n"));
    assert!(diagram.ends_with("\n\nb"));
    use hortus_diagram::*;
    let Diagram::Tree(tree) = mermaid_blocks(&diagram)[0].parse_diagram().unwrap() else {
        panic!()
    };
    let rendered = layout(&tree, &LayoutOptions::default(), &mut DeterministicMetrics).unwrap();
    assert!(!rendered.primitives.is_empty());
    let rule = edit("abc", 3, 3, HorizontalRule).0;
    assert_eq!(rule, "abc\n\n---\n");
    assert!(
        markdown::analyze(&rule)
            .iter()
            .any(|s| s.kind == markdown::Kind::Rule)
    );
}

#[test]
fn guards() {
    for (s, pos) in [
        ("---\nx: y\n---\nabc", 4),
        ("   ~~~MeRmAiD more\nx\n~~~\ny", 19),
        ("```\n$$\n```", 5),
        ("```\nx\n", 6),
        ("$$\nx\n$$\ny", 4),
        ("$$x$$\ny", 2),
        ("$$\n\n$$", 3),
    ] {
        let c = context(s, pos, pos);
        assert!(
            c.formatting_disabled && c.block_formatting_disabled,
            "{s:?} {c:?}"
        );
        assert_eq!(c.math_block, s.starts_with('$'));
        assert_eq!(c.frontmatter, s.starts_with("---"));
        assert_eq!(c.diagram, s.contains("MeRmAiD"));
        assert_eq!(c.code_block, s.contains("```") || c.diagram);
        for action in ALL {
            assert!(!apply(s, pos, pos, action).changed)
        }
    }
    for prefix in [
        "---\nx: y\n---\n",
        "```\nx\n```\n",
        "$$\nx\n$$\n",
        "$$x$$\n",
    ] {
        let pos = prefix.len() as u64;
        assert!(!context(&format!("{prefix}abc"), pos, pos).formatting_disabled);
    }
    let s = "| x | y |\n|---|---|\n| a | b |";
    let c = context(s, 2, 3);
    assert!(c.table && !c.formatting_disabled && c.block_formatting_disabled);
    for (i, action) in ALL.iter().enumerate() {
        assert_eq!(apply(s, 2, 3, *action).changed, (7..15).contains(&i))
    }
}

#[test]
fn utf16_and_local_replacements() {
    assert_eq!(edit("中😀𠀀z", 2, 2, Bold), ("中****😀𠀀z".into(), 3, 3));
    assert_eq!(edit("中😀𠀀z", 4, 2, Bold), ("中**😀𠀀**z".into(), 3, 7));
    let e = apply("before\ntext\nafter", 7, 11, Bold);
    assert_eq!(
        (e.replace_start, e.replace_length, e.replacement),
        (7, 4, "**text**".into())
    );
    for text in [
        "",
        "A😀𠀀中",
        "👨‍👩‍👧‍👦\r\n🧑",
        "a\r\nb\n",
        "**中**\n\n> 😀",
        "- [x] 𠀀",
        "[中](😀)",
        "> [!a]\n> 😀",
    ] {
        let n = text.encode_utf16().count() as u64;
        for i in 0..=n + 1 {
            for j in [0, i, i + 1, u64::MAX] {
                context(text, i, j);
                for action in ALL {
                    let (out, _, _) = edit(text, i, j, action);
                    assert!(
                        !out.replace("\r\n", "").contains('\r'),
                        "{text:?} {i} {j} {action:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn large_document() {
    use std::time::Instant;
    let sample = "## 标题 😀\n\n- 文字 **bold** and `code` $x$ [[ref]]\n\n";
    for size in [51200, 102400, 204800] {
        let text = sample.repeat(size / sample.len() + 1);
        let p = text.encode_utf16().count() as u64 - 3;
        let mut times = Vec::new();
        for _ in 0..3 {
            let start = Instant::now();
            std::hint::black_box(context(&text, p, p));
            let c = start.elapsed();
            assert!(apply(&text, p, p, Bold).changed);
            let b = start.elapsed() - c;
            assert!(apply(&text, 0, p, OrderedList).changed);
            times.push((c, b, start.elapsed() - c - b));
        }
        eprintln!(
            "bytes={} (context, bold, ordered list) {:?}",
            text.len(),
            times
        );
    }
}
