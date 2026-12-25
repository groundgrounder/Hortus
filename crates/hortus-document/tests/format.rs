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

fn utf16_offset(text: &str, byte: usize) -> u64 {
    text[..byte].encode_utf16().count() as u64
}

fn needle_selections(text: &str, needle: &str) -> Vec<(u64, u64)> {
    let byte = text
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle:?} in {text:?}"));
    let start = utf16_offset(text, byte);
    let end = start + needle.encode_utf16().count() as u64;
    vec![(start, end), (start, start), (end, end)]
}

fn selections_for(text: &str, needles: &[&str]) -> Vec<(u64, u64)> {
    let total = text.encode_utf16().count() as u64;
    let mut result = vec![(0, 0), (total, total)];
    let mut byte = 0;
    for line in text.split_inclusive('\n') {
        let start = utf16_offset(text, byte);
        byte += line.len();
        let end = utf16_offset(text, byte);
        result.push((start, end));
        result.push((start, start));
        result.push((end, end));
        let mut content_end = if line.ends_with('\n') {
            end.saturating_sub(1)
        } else {
            end
        };
        if line.ends_with("\r\n") {
            content_end = content_end.saturating_sub(1);
        }
        result.push((start, content_end));
        result.push((content_end, content_end));
    }
    for needle in needles {
        result.extend(needle_selections(text, needle));
    }
    result.sort_unstable();
    result.dedup();
    result
}

#[test]
fn document_format_window_matches_full_text_oracle() {
    let quote_large = format!(
        "> ```rust\n{}> ```\n> hello\n",
        "> 0123456789\n".repeat(7000)
    );
    let list_large = format!(
        "- ```rust\n{}  ```\n  hello\n",
        "  0123456789\n".repeat(7000)
    );
    let cases: [(&str, &[&str]); 46] = [
        (
            "---\nx: y\n---\n\nbody **bold** 😀\n",
            &["x: y", "body **bold** 😀"],
        ),
        ("---\n---\n\nbody\n", &["body"]),
        ("---\nx: y\n...\nhello\n", &["hello"]),
        ("---\r\nx: y\r\n---\r\nhello\r\n", &["hello"]),
        ("---\nx: y\n---   \nhello\n", &["hello"]),
        (
            "    ```rust\n    let x = 1;\n\nhello world\n",
            &["let x = 1;", "hello world"],
        ),
        (
            "\t```rust\n\tlet x = 1;\n\nhello world\n",
            &["let x = 1;", "hello world"],
        ),
        (
            "```inline code``` text\n\nhello world\n",
            &["inline", "hello world"],
        ),
        (
            "> ```mermaid\n> flowchart TD\n> ```\n\nhello\n",
            &["flowchart TD", "hello"],
        ),
        (
            ">    ```mermaid\n>    flowchart TD\n>    ```\n\nhello\n",
            &["flowchart TD", "hello"],
        ),
        (
            "> > ```rust\n> > let x = 1;\n> > ```\n\nhello\n",
            &["let x = 1;", "hello"],
        ),
        (
            "```rust\nlet x = 1;\n```\n```mermaid\n\nflowchart TD\n```\n",
            &["let x = 1;", "flowchart TD"],
        ),
        (
            "paragraph 1\n\nparagraph 2\n",
            &["paragraph 1", "paragraph 2"],
        ),
        ("$$\n\nhello\n", &["hello"]),
        ("$$\n\n```\n$$\n```\n\nhello\n", &["hello"]),
        ("$$\nhello\n\n```\n$$\n```\n", &["hello"]),
        ("$$\nx = y\n$$\n\nhello\n", &["x = y", "hello"]),
        (
            "> [!note] Title\n> body line\n\n| a | b |\n| --- | --- |\n| c | d |\n\ntail\n",
            &["body line", "| a | b |", "tail"],
        ),
        (
            "---\r\n标题: 😀\r\n---\r\n\r\n中文 **粗体** 😀\r\n\r\n$$\r\n😀 + 中\r\n$$\r\n\r\n```mermaid\r\nflowchart TD\r\n    A --> B\r\n```\r\n\r\n尾段 😀\r\n",
            &["中文 **粗体** 😀", "😀 + 中", "flowchart TD", "尾段 😀"],
        ),
        (
            "```rust\nlet x = 1;\n\nhello world\n",
            &["let x = 1;", "hello world"],
        ),
        ("$$\n\nhello\n```\n$$\n```\n", &["hello"]),
        ("~~~\ncode\n\nhello\n", &["code", "hello"]),
        (
            "~~~rust `ok`\nlet x = 1;\n~~~\n\nhello\n",
            &["let x = 1;", "hello"],
        ),
        (
            ">     ```mermaid\n>     flowchart TD\n>     ```\n\nhello\n",
            &["flowchart TD", "hello"],
        ),
        ("paragraph\n   \nsecond\n", &["paragraph", "second"]),
        ("paragraph\n\n", &["paragraph"]),
        ("---\n---\n---\n", &["---"]),
        // P1a / P1b: 窗口内开启且跨空行闭合的 $$ 数学块与空模板
        ("$$\nhello\n\nworld\n$$\n", &["hello", "world"]),
        ("$$\n\n$$\n", &["$$"]),
        // P2a / P2b: 前置 $$ 在窗口内闭合后接空行/新开跨空行 $$
        ("$$\nx\n\ny\n$$\nhello\n\nworld\n", &["hello\n", "hello"]),
        (
            "$$\nx\n\ny\n$$\n$$\nhello\n\nworld\n$$\n",
            &["hello", "world"],
        ),
        // P3a / P3b: 前置围栏在窗口内闭合后接空行/新开跨空行 $$
        (
            "```rust\nx\n\ny\n```\nhello\n\nworld\n",
            &["hello\n", "hello"],
        ),
        (
            "```rust\nx\n\ny\n```\n$$\nhello\n\nworld\n$$\n",
            &["hello", "world"],
        ),
        // P5a / P5c: 引用容器内未闭合围栏遇空行退出及顶层围栏重启
        (
            "> ```rust\n> let x = 1;\n\nhello world\n",
            &["let x = 1;", "hello"],
        ),
        (
            "> ```rust\n> let x = 1;\n```\n\nhello world\n",
            &["let x = 1;", "hello"],
        ),
        // P6a / P6b: 列表项内跨空行围栏及无序/有序列表围栏内 $$ 屏蔽
        (
            "- ```rust\n  let x = 1;\n\n  let y = 2;\n  ```\n",
            &["let x = 1;", "let y = 2;"],
        ),
        ("$$\nhello\n\n- ```rust\n  $$\n  ```\n", &["hello"]),
        ("$$\nhello\n\n1. ```rust\n   $$\n   ```\n", &["hello"]),
        // P7a / P7b: 跨 frontmatter 全选保留正文语义标记
        (
            "---\nx: y\n---\n\n```mermaid\nflowchart TD\n```\n",
            &["x: y", "flowchart TD"],
        ),
        (
            "---\nx: y\n---\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n",
            &["x: y", "| a | b |"],
        ),
        // 嵌套引用/列表容器与有序兄弟项围栏
        (
            "> > ```rust\n> > let x = 1;\n> \n> hello\n",
            &["let x = 1;", "hello"],
        ),
        ("- > ```rust\n  > let x = 1;\n\n  hello\n", &["hello"]),
        (
            "- a\n  - b\n\n    ```rust\n    let x = 1;\n\n    let y = 2;\n    ```\n",
            &["let y = 2;"],
        ),
        (
            "1. foo\n2. ```rust\n   let x = 1;\n\n   let y = 2;\n   ```\n",
            &["let y = 2;"],
        ),
        // P8a: 超 64 KiB 引用内与列表内围栏
        (quote_large.as_str(), &["hello"]),
        (list_large.as_str(), &["hello"]),
    ];
    assert!(!context("$$\nhello\n\n- ```rust\n  $$\n  ```\n", 3, 8).math_block);
    assert!(!context("$$\nhello\n\n1. ```rust\n   $$\n   ```\n", 3, 8).math_block);
    for (case_index, &(text, needles)) in cases.iter().enumerate() {
        let selections = if text.len() > 65_536 {
            let mut result = Vec::new();
            for needle in needles {
                result.extend(needle_selections(text, needle));
            }
            result
        } else {
            selections_for(text, needles)
        };
        for styled in [false, true] {
            let mut document = Document::new(text);
            if styled {
                document.style_changes(u64::MAX, true).unwrap();
            }
            for &(start, end) in &selections {
                assert_eq!(
                    document.format_context(start, end).unwrap(),
                    context(text, start, end),
                    "context case={case_index} styled={styled} range={start}..{end} text={text:?}"
                );
                for action in ALL {
                    assert_eq!(
                        document.apply_format(start, end, action).unwrap(),
                        apply(text, start, end, action),
                        "apply case={case_index} styled={styled} range={start}..{end} action={action:?} text={text:?}"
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
