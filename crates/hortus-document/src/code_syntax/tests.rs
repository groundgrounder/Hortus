// Hortus - Core document model
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn slice_span(src: &str, span: SyntaxSpan) -> String {
    src.chars()
        .skip(span.char_start)
        .take(span.char_end - span.char_start)
        .collect()
}

fn has_token(src: &str, lang: &str, text: &str, kind: SyntaxTokenKind) -> bool {
    let spans = scan_code_tokens(src, Some(lang));
    spans
        .iter()
        .any(|s| s.kind == kind && slice_span(src, *s) == text)
}

#[test]
fn scans_all_sixteen_languages_accurately() {
    let cases: &[(&str, &str, &str, SyntaxTokenKind)] = &[
        (
            "rust",
            "#[derive(Debug)]\npub fn run(x: usize) -> String { let s = \"中文\"; println!(\"{}\", x); /* 注 */ s } // 42\n",
            "fn",
            SyntaxTokenKind::Keyword,
        ),
        (
            "python",
            "@cache\ndef greet(n: int) -> str:\n    # 注释\n    return f\"hi {n}\"\n",
            "def",
            SyntaxTokenKind::Keyword,
        ),
        (
            "ts",
            "export function render(v: number): string { return `ok ${v}`; }\n",
            "export",
            SyntaxTokenKind::Keyword,
        ),
        (
            "c",
            "#include <stdio.h>\nint main() { return 0; }\n",
            "#include",
            SyntaxTokenKind::Attribute,
        ),
        (
            "cpp",
            "constexpr int add(int a, int b) { return a + b; }\n",
            "constexpr",
            SyntaxTokenKind::Keyword,
        ),
        (
            "go",
            "func main() { msg := `hello`; _ = msg }\n",
            "func",
            SyntaxTokenKind::Keyword,
        ),
        (
            "java",
            "public class App { String name = \"a\"; }\n",
            "class",
            SyntaxTokenKind::Keyword,
        ),
        (
            "swift",
            "struct View { let count: Int = 3 }\n",
            "struct",
            SyntaxTokenKind::Keyword,
        ),
        (
            "sh",
            "export PATH=\"$HOME/bin\"\necho --flag\n",
            "export",
            SyntaxTokenKind::Keyword,
        ),
        (
            "json",
            "{ \"theme\": \"mocha\", \"count\": 42, \"ok\": true }\n",
            "\"theme\"",
            SyntaxTokenKind::Attribute,
        ),
        (
            "toml",
            "inherits = \"kanagawa_wave\"\n\"ui.background\" = { bg = \"bg\" }\n[palette]\nbg = \"#1F1F28\"\n",
            "\"ui.background\"",
            SyntaxTokenKind::Attribute,
        ),
        (
            "yaml",
            "title: \"demo\"\nenabled: true\ncount: 7\n",
            "title",
            SyntaxTokenKind::Attribute,
        ),
        (
            "sql",
            "-- query\nSELECT id FROM notes WHERE active = TRUE;\n",
            "SELECT",
            SyntaxTokenKind::Keyword,
        ),
        (
            "html",
            "<!-- c -->\n<div class=\"card\">hi</div>\n",
            "div",
            SyntaxTokenKind::Keyword,
        ),
        (
            "css",
            ".panel { color: #1e1e2e; padding: 12px; }\n",
            "padding",
            SyntaxTokenKind::Attribute,
        ),
        (
            "unknown",
            "# note\nfn demo() { return 1; }\n",
            "return",
            SyntaxTokenKind::Keyword,
        ),
    ];
    assert_eq!(cases.len(), 16);
    for &(lang, src, expected, kind) in cases {
        assert!(
            has_token(src, lang, expected, kind),
            "lang={lang} missing {expected:?} ({kind:?}) in {:?}",
            scan_code_tokens(src, Some(lang))
                .into_iter()
                .map(|s| (slice_span(src, s), s.kind))
                .collect::<Vec<_>>()
        );
    }

    // Verify extra detail tokens on Rust, TOML, CSS, JSON.
    let rust_src = "pub fn f() { /* 中文😀 */ let v = 42u32; println!(\"hi\"); }";
    assert!(has_token(
        rust_src,
        "rust",
        "/* 中文😀 */",
        SyntaxTokenKind::Comment
    ));
    assert!(has_token(
        rust_src,
        "rust",
        "42u32",
        SyntaxTokenKind::Number
    ));
    assert!(has_token(
        rust_src,
        "rust",
        "println!",
        SyntaxTokenKind::Attribute
    ));

    let toml_src = "[[agent.profiles]]\nname = \"a\"\n";
    assert!(has_token(
        toml_src,
        "toml",
        "[[agent.profiles]]",
        SyntaxTokenKind::Type
    ));
    assert!(has_token(
        toml_src,
        "toml",
        "name",
        SyntaxTokenKind::Attribute
    ));
    assert!(has_token(
        toml_src,
        "toml",
        "\"a\"",
        SyntaxTokenKind::String
    ));
}

#[test]
fn oversize_code_block_falls_back_to_plain_text() {
    let ok = "a".repeat(16) + " fn ok() {}\n";
    assert!(!scan_code_tokens(&ok, Some("rust")).is_empty());

    let mut big = "fn main() { let x = 1; }\n".repeat(6000);
    assert!(big.len() > MAX_HIGHLIGHT_BYTES);
    assert!(scan_code_tokens(&big, Some("rust")).is_empty());

    big.truncate(MAX_HIGHLIGHT_BYTES + 1);
    assert!(scan_code_tokens(&big, Some("rust")).is_empty());
}

#[test]
fn extract_fence_language_handles_prefixes_and_fences() {
    assert_eq!(extract_fence_language("```rust"), Some("rust".into()));
    assert_eq!(
        extract_fence_language("  ~~~python title=demo"),
        Some("python".into())
    );
    assert_eq!(
        extract_fence_language("> - ```toml,copy"),
        Some("toml".into())
    );
    assert_eq!(extract_fence_language("1. ```js"), Some("js".into()));
    assert_eq!(extract_fence_language("```"), None);
    assert_eq!(extract_fence_language("    indented"), None);
}

#[test]
fn fenced_code_model_expands_on_collision_and_maps_offsets() {
    let raw = "  ```rust title=x\r\n  fn main() {}\r\n  ```\r\n";
    let mut model = FencedCodeModel::parse(raw).expect("valid fence");
    assert_eq!(model.fence_char(), '`');
    assert_eq!(model.opening_fence_len(), 3);
    assert_eq!(model.language().as_deref(), Some("rust"));
    assert_eq!(model.body(), "fn main() {}");
    assert_eq!(model.serialize(), raw);

    // Collision with triple backticks expands both fences to 4.
    assert!(model.set_body("let s = \"\";\n```\nnested\n```"));
    assert_eq!(model.effective_fence_len(), 4);
    let expanded = model.serialize();
    assert!(expanded.starts_with("  ````rust title=x\r\n"));
    assert!(expanded.ends_with("\r\n  ````\r\n"));

    let body_off = model.body().find("nested").unwrap();
    let src_off = model.body_char_offset_to_source_offset(body_off);
    let extracted: String = expanded.chars().skip(src_off).take(6).collect();
    assert_eq!(extracted, "nested");

    // Tilde collision expands to 4 tildes.
    let mut tilde = FencedCodeModel::parse("~~~sh\necho hi\n~~~").unwrap();
    tilde.set_body("~~~\necho");
    assert_eq!(tilde.effective_fence_len(), 4);
    assert!(tilde.serialize().starts_with("~~~~sh\n"));
    assert!(tilde.serialize().ends_with("\n~~~~"));

    // Empty block round-trips without adding phantom blank line.
    let empty = FencedCodeModel::parse("```toml\n```\n").unwrap();
    assert_eq!(empty.body(), "");
    assert_eq!(empty.serialize(), "```toml\n```\n");
}

#[test]
fn extension_mapping_covers_companion_plain_text_files() {
    assert_eq!(label_for_extension("toml"), Some("toml"));
    assert_eq!(label_for_extension(".JSON"), Some("json"));
    assert_eq!(label_for_extension("yaml"), Some("yaml"));
    assert_eq!(label_for_extension("yml"), Some("yaml"));
    assert_eq!(label_for_extension("sh"), Some("sh"));
    assert_eq!(
        CodeLanguage::from_extension("toml"),
        Some(CodeLanguage::Toml)
    );
    assert_eq!(label_for_extension("txt"), None);
}

#[test]
fn empty_indented_fenced_code_preserves_opening_indent_on_first_line() {
    let raw = "  ```rust\n  ```";
    let mut model = FencedCodeModel::parse(raw).expect("valid empty indented fence");
    assert_eq!(model.body_indent(), "  ");
    assert_eq!(model.serialize(), raw);
    assert!(model.set_body("let x = 1;"));
    assert_eq!(model.serialize(), "  ```rust\n  let x = 1;\n  ```");
}

#[test]
fn quoted_fence_rejects_trailing_prose_double_fence_and_preserves_per_line_offsets() {
    let trailing = "> ~~~\n> a\n> ~~~\n> tail";
    assert!(FencedCodeModel::parse(trailing).is_none());
    let first_len = single_fenced_block_byte_len(trailing).expect("first block bounded");
    assert_eq!(&trailing[..first_len], "> ~~~\n> a\n> ~~~");

    let double = "> ~~~\n> a\n> ~~~\n> ~~~\n> b\n> ~~~";
    assert!(FencedCodeModel::parse(double).is_none());
    let double_first_len = single_fenced_block_byte_len(double).expect("double first bounded");
    assert_eq!(&double[..double_first_len], "> ~~~\n> a\n> ~~~");

    let dropped_depth = "> ```rust\n> let x = 1;\n```\n";
    assert!(FencedCodeModel::parse(dropped_depth).is_none());
    assert!(single_fenced_block_byte_len(dropped_depth).is_none());

    let uneven = "> ~~~rs\n>abc\n> ~~~";
    let u_model = FencedCodeModel::parse(uneven).expect("uneven quote fence");
    assert_eq!(u_model.body(), "abc");
    assert_eq!(u_model.body_char_offset_to_source_offset(0), 9);
    assert_eq!(u_model.serialize(), uneven);

    let leading_space = ">~~~\n>  x\n>~~~";
    let ls_model = FencedCodeModel::parse(leading_space).expect("leading space quote fence");
    assert_eq!(ls_model.body(), " x");
    assert_eq!(ls_model.serialize(), leading_space);
    let ls_reparsed = FencedCodeModel::parse(&ls_model.serialize()).unwrap();
    assert_eq!(ls_reparsed.body(), " x");

    let mut tight = FencedCodeModel::parse(">~~~\n>abc\n>~~~").expect("tight quote fence");
    assert!(tight.set_body(" x"));
    assert_eq!(tight.serialize(), ">~~~\n>  x\n>~~~");
    assert_eq!(tight.body_char_offset_to_source_offset(0), 7);
    assert_eq!(
        FencedCodeModel::parse(&tight.serialize()).unwrap().body(),
        " x"
    );
}
