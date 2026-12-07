use hortus_document::Document;
use hortus_document::reading::Cache;
use std::sync::Arc;

#[test]
fn indented_list_markers_preserve_display_and_source_ranges() {
    let mut cases = Vec::new();
    for marker in ['-', '+', '*'] {
        for indent in 0..=3 {
            let prefix = " ".repeat(indent);
            cases.push((format!("{prefix}{marker} a😀\n"), "• a😀\n".to_owned()));
            for (task, expected) in [("[ ]", "☐"), ("[x]", "☑"), ("[X]", "☑")] {
                cases.push((
                    format!("{prefix}{marker} {task} a😀\n"),
                    format!("{expected}  a😀\n"),
                ));
            }
        }
        cases.push((format!("{marker}\ta😀\n"), "• a😀\n".to_owned()));
    }
    cases.extend([
        (
            "- parent\n  - child\n    continuation\n- next\n".into(),
            "• parent\n  • child\n    continuation\n• next\n".into(),
        ),
        ("    - code\n".into(), "    - code\n".into()),
        ("1. one\n2. two\n".into(), "1. one\n2. two\n".into()),
        ("1) one\n2) two\n".into(), "1) one\n2) two\n".into()),
    ]);
    for indent in 1..=3 {
        for delimiter in ['.', ')'] {
            cases.push((
                format!("{}1{delimiter} one\n", " ".repeat(indent)),
                format!("1{delimiter} one\n"),
            ));
        }
    }
    for (source, expected) in cases {
        let mut cache = Cache::default();
        cache.model("before\n", false);
        let actual = cache.model(&source, false);
        assert_eq!(
            actual
                .blocks
                .iter()
                .map(|b| b.content.text.as_str())
                .collect::<String>(),
            expected,
            "{source:?}"
        );
        assert_same_rendering(&actual, &Cache::default().model(&source, false));
        for block in &actual.blocks {
            let source_len = block.source.len();
            let mut end = 0;
            for run in &block.content.runs {
                assert_eq!(run.display.start, end);
                assert!(run.source.start <= run.source.end && run.source.end <= source_len);
                end = run.display.end;
            }
            assert_eq!(end, block.content.text.encode_utf16().count());
        }
        let edited = source.replace("a😀", "b😀");
        assert_same_rendering(
            &cache.model(&edited, false),
            &Cache::default().model(&edited, false),
        );
        let mut document = Document::new(&source);
        document.reading(false).unwrap();
        assert_eq!(document.text().unwrap(), source);
    }
}

fn assert_same_rendering(
    actual: &hortus_document::reading::Model,
    expected: &hortus_document::reading::Model,
) {
    assert_eq!(actual.blocks.len(), expected.blocks.len());
    for (actual, expected) in actual.blocks.iter().zip(&expected.blocks) {
        assert_eq!(actual.source, expected.source);
        assert_eq!(actual.content.text, expected.content.text);
        assert_eq!(
            actual.content.display_len(),
            actual.content.text.encode_utf16().count()
        );
        assert_eq!(actual.content.diagram, expected.content.diagram);
        assert_eq!(actual.content.math.len(), expected.content.math.len());
        for (actual, expected) in actual.content.math.iter().zip(&expected.content.math) {
            assert_eq!(actual.source, expected.source);
            assert_eq!(actual.display, expected.display);
            assert_eq!(actual.display_source, expected.display_source);
            assert_eq!(actual.latex, expected.latex);
            assert_eq!(actual.style, expected.style);
            assert_eq!(actual.block, expected.block);
        }
        assert_eq!(actual.content.runs.len(), expected.content.runs.len());
        for (actual, expected) in actual.content.runs.iter().zip(&expected.content.runs) {
            assert_eq!(actual.display, expected.display);
            assert_eq!(actual.source, expected.source);
            assert_eq!(actual.mask, expected.mask);
        }
    }
}

#[test]
fn container_fences_keep_diagram_ordinals_aligned_with_mermaid_blocks() {
    let source = concat!(
        "> intro\n",
        "> ```mermaid\n",
        "> flowchart TB\n",
        "> A --> B\n",
        "> ```\n",
        "\n",
        "```mermaid\n",
        "mindmap\n  Root\n    Child\n```\n",
        "\n",
        "- item\n\n",
        "    ```mermaid\n",
        "    flowchart TB\n",
        "    C --> D\n",
        "    ```\n",
    );
    let fences = hortus_diagram::mermaid_blocks(source);
    assert_eq!(fences.len(), 3);
    let mut document = Document::new(source);
    let model = document.reading(false).unwrap();
    let diagrams = model
        .blocks
        .iter()
        .filter(|block| block.content.diagram)
        .collect::<Vec<_>>();
    assert_eq!(diagrams.len(), fences.len());
    for (block, fence) in diagrams.iter().zip(&fences) {
        let start = source[..fence.fence_range.start].encode_utf16().count();
        let end = source[..fence.fence_range.end].encode_utf16().count();
        assert_eq!(block.source.start, start);
        // 围栏后的空白可并入图块，避免多出空白阅读块。
        assert!(block.source.end >= end);
        assert!(block.source.end <= source.encode_utf16().count());
    }
    let text: String = model
        .blocks
        .iter()
        .map(|block| block.content.text.as_str())
        .collect();
    assert!(text.contains("intro"));
    assert!(text.contains("item"));
}

#[test]
fn rendered_text_and_source_mapping_cover_unicode_and_syntax() {
    let mut cache = Cache::default();
    let source = "# 标题😀\n\n正文 **加粗** *斜体* ~~删除~~ ==高亮== `代码` [[目标|别名]] #标签 %%隐藏%%。\n\n- [ ] 任务\n- 普通\n\n> [!note] 标题\n> 连续内容\n";
    let model = cache.model(source, false);
    let text: String = model
        .blocks
        .iter()
        .map(|b| b.content.text.as_str())
        .collect();
    println!("{text}");
    for marker in ["#", "**", "`", "[[", "%%", ">", "- [ ]", "目标|"] {
        assert!(!text.contains(marker), "{marker}: {text}");
    }
    for expected in ["标题😀", "加粗", "别名", "☐", "•", "note"] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert_eq!(
        model.blocks.last().unwrap().source.end,
        source.encode_utf16().count()
    );
    for b in &model.blocks {
        assert_eq!(
            b.content.display_len(),
            b.content.text.encode_utf16().count()
        );
        for r in &b.content.runs {
            assert!(r.source.end <= b.source.len());
            assert!(r.display.end <= b.content.text.encode_utf16().count());
        }
    }
}

#[test]
fn middle_edit_reuses_every_unchanged_block_and_second_open_hits_cache() {
    let mut cache = Cache::default();
    let source = (0..22000)
        .map(|i| format!("Paragraph {i}: text **bold** and Unicode 中文😀.\n\n"))
        .collect::<String>();
    assert!(source.len() > 1024 * 1024);
    let first = cache.model(&source, false);
    assert_eq!(cache.model(&source, false).rebuilt, 0);
    let changed = source.replacen("Paragraph 8000:", "Modified paragraph 8000:", 1);
    let next = cache.model(&changed, false);
    assert_eq!(next.rebuilt, 1);
    let expected = Cache::default().model(&changed, false);
    assert_same_rendering(&next, &expected);
    for (i, (a, b)) in first.blocks.iter().zip(&next.blocks).enumerate() {
        if i != 8000 {
            assert!(Arc::ptr_eq(&a.content, &b.content));
        }
    }
}

#[test]
fn document_reload_keeps_reading_cache_for_middle_edit() {
    let source = (0..22000)
        .map(|i| format!("Paragraph {i}: text **bold** and Unicode 中文😀.\n\n"))
        .collect::<String>();
    let changed = source.replacen("Paragraph 8000:", "Modified paragraph 8000:", 1);
    let mut document = Document::new(&source);
    assert_eq!(document.reading(false).unwrap().rebuilt, 22000);
    document.reset(&changed);
    assert_eq!(document.reading(false).unwrap().rebuilt, 1);
}

#[test]
fn cross_block_comments_fall_back_to_full_semantic_analysis() {
    let before = "Visible %%hidden\n\ncontinued hidden%% visible\n\nStable **text**.\n";
    let after = "Visible %%hidden\n\ncontinued hidden\n\nStable **text**.\n";
    let mut cache = Cache::default();
    cache.model(before, false);
    let actual = cache.model(after, false);
    let expected = Cache::default().model(after, false);
    assert_same_rendering(&actual, &expected);
    let text: String = actual
        .blocks
        .iter()
        .map(|block| block.content.text.as_str())
        .collect();
    assert!(text.contains("continued hidden"));
}

#[test]
fn incremental_edit_keeps_utf8_character_boundaries_and_cached_neighbors() {
    let before = (0..40)
        .map(|index| format!("Paragraph {index}: 😀token😀 and **text**.\n\n"))
        .collect::<String>();
    let mut cache = Cache::default();
    let first = cache.model(&before, false);
    let after = before.replacen("😀token😀", "😃token😄", 1);
    let actual = cache.model(&after, false);
    let expected = Cache::default().model(&after, false);
    assert_same_rendering(&actual, &expected);
    assert_eq!(actual.rebuilt, 1);
    assert!(Arc::ptr_eq(
        &first.blocks[1].content,
        &actual.blocks[1].content
    ));
}

#[test]
fn adding_a_block_boundary_falls_back_to_full_analysis() {
    let before = "First paragraph.\n\nSecond paragraph.\n";
    let after = "First paragraph.\n\nSecond paragraph.\n\nThird paragraph.\n";
    let mut cache = Cache::default();
    cache.model(before, false);
    let actual = cache.model(after, false);
    let expected = Cache::default().model(after, false);
    assert_same_rendering(&actual, &expected);
    assert_eq!(actual.blocks.len(), 3);
}

#[test]
fn replacing_table_image_separator_matches_full_analysis() {
    let before = "前文😀\n\n| 中文 | Description              |\n| ---- | -----------------------: |\n| 短   | **Long text** and `code` |\n\n![说明](a.png)\n\n结尾\n";
    let after = before.replace("\n\n![", "\n中\n![");
    let mut cache = Cache::default();
    assert_eq!(
        cache
            .model(before, false)
            .blocks
            .iter()
            .map(|b| b.content.media.len())
            .sum::<usize>(),
        2
    );
    let actual = cache.model(&after, false);
    let expected = Cache::default().model(&after, false);
    assert_same_rendering(&actual, &expected);
    assert_eq!(
        expected
            .blocks
            .iter()
            .map(|b| b.content.media.len())
            .sum::<usize>(),
        1
    );
}

#[test]
fn removing_a_block_boundary_falls_back_to_full_analysis() {
    for (before, after) in [("A\n\nB\n", "A\nB\n"), ("A\n\n$$x$$\n", "A\n$$x$$\n")] {
        let mut cache = Cache::default();
        cache.model(before, false);
        let actual = cache.model(after, false);
        let expected = Cache::default().model(after, false);
        assert_same_rendering(&actual, &expected);
        assert_eq!(actual.blocks.len(), expected.blocks.len());
        assert_eq!(
            actual
                .blocks
                .iter()
                .flat_map(|block| &block.content.math)
                .map(|math| math.block)
                .collect::<Vec<_>>(),
            expected
                .blocks
                .iter()
                .flat_map(|block| &block.content.math)
                .map(|math| math.block)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn inserting_a_block_boundary_falls_back_to_full_analysis() {
    for (before, after) in [("A\nB\n", "A\n\nB\n"), ("A\n$$x$$\n", "A\n\n$$x$$\n")] {
        let mut cache = Cache::default();
        cache.model(before, false);
        let actual = cache.model(after, false);
        let expected = Cache::default().model(after, false);
        assert_same_rendering(&actual, &expected);
        assert_eq!(actual.blocks.len(), expected.blocks.len());
        assert_eq!(
            actual
                .blocks
                .iter()
                .flat_map(|block| &block.content.math)
                .map(|math| math.block)
                .collect::<Vec<_>>(),
            expected
                .blocks
                .iter()
                .flat_map(|block| &block.content.math)
                .map(|math| math.block)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn removing_block_markers_rechecks_neighbor_boundaries() {
    for (before, after) in [
        ("A\n> $$x$$\n", "A\n$$x$$\n"),
        ("A\n- B\n", "A\nB\n"),
        ("# A\nB\n", "A\nB\n"),
        ("A\n---\nB\n", "A\n...\nB\n"),
    ] {
        let mut cache = Cache::default();
        cache.model(before, false);
        assert_same_rendering(
            &cache.model(after, false),
            &Cache::default().model(after, false),
        );
    }
}

#[test]
fn randomized_container_edits_match_full_reading_models() {
    let mut seed = 0x21c_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    let tokens = ["\n", "> ", "- ", "# ", "---", "$$"];
    for initial in [
        "A\n> $$x$$\n",
        "A\n- B\n",
        "# A\nB\n",
        "A\n---\nB\n",
        "- 解方程\n  $$x$$\n",
        "> [!note] Title\n> $$x$$\n",
    ] {
        let mut text = initial.to_owned();
        let mut cache = Cache::default();
        cache.model(&text, false);
        for step in 0..300 {
            let boundaries: Vec<_> = text
                .char_indices()
                .map(|(index, _)| index)
                .chain([text.len()])
                .collect();
            let start_index = next() % boundaries.len();
            let start = boundaries[start_index];
            if next() % 2 == 0 || text.is_empty() {
                text.insert_str(start, tokens[next() % tokens.len()]);
            } else {
                let end_index = (start_index + 1 + next() % 5).min(boundaries.len() - 1);
                text.replace_range(start..boundaries[end_index], "");
            }
            let actual = cache.model(&text, false);
            let expected = Cache::default().model(&text, false);
            println!("step {step}: {text:?}");
            assert_same_rendering(&actual, &expected);
        }
    }
}

#[test]
fn mixed_math_source_hides_quote_continuation_prefixes() {
    let source = "> 解方程\n> $$\n> x^2=1\n> $$\n";
    let model = Document::new(source).reading(false).unwrap();
    let text: String = model
        .blocks
        .iter()
        .map(|block| block.content.text.as_str())
        .collect();
    assert!(text.contains("解方程\n\u{fffc}"), "{text:?}");
    assert_eq!(
        model
            .blocks
            .iter()
            .flat_map(|b| &b.content.math)
            .next()
            .unwrap()
            .display_source,
        "$$\nx^2=1\n$$"
    );
    assert!(!text.contains("> x^2"), "{text:?}");
}

#[test]
fn table_cell_math_and_callout_title_math_render_with_source_metadata() {
    let model = Document::new("| $$x^2$$ | $y$ |\n|---|---|\n\n> [!note] $$E=mc^2$$\n")
        .reading(false)
        .unwrap();
    let tables = model
        .blocks
        .iter()
        .flat_map(|block| &block.content.media)
        .filter_map(|media| match &media.kind {
            hortus_document::media::Kind::Table(table) => Some(table),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].rows[0][0].text, "\u{fffc}");
    assert_eq!(tables[0].rows[0][1].text, "\u{fffc}");
    assert_eq!(tables[0].rows[0][0].math[0].display_source, "$$x^2$$");
    assert_eq!(tables[0].rows[0][1].math[0].display_source, "$y$");
    let formulas: Vec<_> = model
        .blocks
        .iter()
        .flat_map(|block| &block.content.math)
        .collect();
    assert_eq!(formulas.len(), 1);
    assert_eq!(formulas[0].display_source, "$$E=mc^2$$");
    let displayed: String = model
        .blocks
        .iter()
        .map(|block| block.content.text.as_str())
        .collect();
    assert!(displayed.contains('\u{fffc}'), "{displayed:?}");
}

#[test]
fn list_callout_math_matches_top_level_callout_math() {
    let top_level = hortus_document::math::scan("> [!note]\n> $$x^2$$\n");
    let in_list = hortus_document::math::scan("- > [!note]\n  > $$x^2$$\n");
    assert_eq!(
        top_level
            .iter()
            .map(|formula| (&formula.latex, formula.block))
            .collect::<Vec<_>>(),
        in_list
            .iter()
            .map(|formula| (&formula.latex, formula.block))
            .collect::<Vec<_>>()
    );
}

#[test]
fn opaque_code_images_tables_and_comments() {
    let mut cache = Cache::default();
    let model = cache.model("```text\n**literal** [[literal]] #literal\n```\n\n![alt](image.png)\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n%%hidden\nline%%\n", false);
    let text: String = model
        .blocks
        .iter()
        .map(|b| b.content.text.as_str())
        .collect();
    assert!(text.contains("**literal** [[literal]] #literal"), "{text}");
    assert_eq!(
        model
            .blocks
            .iter()
            .map(|b| b.content.media.len())
            .sum::<usize>(),
        2
    );
    assert_eq!(text.matches('\u{fffc}').count(), 2);
    for block in &model.blocks {
        assert_eq!(
            block.content.display_len(),
            block.content.text.encode_utf16().count()
        );
    }
    assert!(!text.contains("hidden"));
    assert!(!text.contains("```"));
}

#[test]
fn footnote_references_and_definitions_share_first_use_numbering() {
    let mut cache = Cache::default();
    let model = cache.model(
        "First[^alpha], second[^beta], repeat[^alpha].\n\n[^beta]: beta note\n\n[^alpha]: alpha note\n",
        false,
    );
    let text: String = model
        .blocks
        .iter()
        .map(|block| block.content.text.as_str())
        .collect();
    assert!(text.contains("First[1], second[2], repeat[1]."), "{text}");
    assert!(text.contains("[2] beta note"), "{text}");
    assert!(text.contains("[1] alpha note"), "{text}");
}

#[test]
fn blocks_keep_original_utf16_ranges_across_blank_lines_and_unicode() {
    let mut cache = Cache::default();
    let source = "前置😀\n\n# 标题\n\n正文";
    let model = cache.model(source, false);
    assert!(model.blocks.len() >= 3);
    let title = source.find("# 标题").unwrap();
    let title_start16 = source[..title].encode_utf16().count();
    let title_block = model
        .blocks
        .iter()
        .find(|b| b.source.start == title_start16)
        .unwrap();
    assert_eq!(title_block.source.start, title_start16);
    assert!(title_block.source.end <= source.encode_utf16().count());
    let body = source.find("正文").unwrap();
    let body_start16 = source[..body].encode_utf16().count();
    let body_block = model
        .blocks
        .iter()
        .find(|b| b.source.start <= body_start16 && b.source.end > body_start16)
        .unwrap();
    assert!(body_block.source.start <= body_start16);
    assert!(body_block.source.end >= source.encode_utf16().count());
    assert!(title_block.source.start == model.blocks[0].source.end);
    assert_eq!(title_block.content.text.trim(), "标题");
}

#[test]
fn tab_nested_unordered_ordered_and_task_lists_preserve_tabs_newlines_and_utf16_mapping() {
    let mut cases: Vec<(String, String, Vec<&str>)> = Vec::new();
    for bullet in ['-', '*', '+'] {
        cases.push((
            format!(
                "{bullet} 制表一级😀\n\t{bullet} 制表二级\n\t\t{bullet} 制表三级\n\t\t\t{bullet} 制表四级\n"
            ),
            "• 制表一级😀\n\t• 制表二级\n\t\t• 制表三级\n\t\t\t• 制表四级\n".into(),
            vec!["制表一级😀", "制表二级", "制表三级", "制表四级"],
        ));
    }
    cases.push((
        "1. 有序一级😀\n\t1. 有序二级\n\t2. 有序二之二\n\t\t1) 有序三级\n\t\t\t1. 有序四级\n"
            .into(),
        "1. 有序一级😀\n\t1. 有序二级\n\t2. 有序二之二\n\t\t1) 有序三级\n\t\t\t1. 有序四级\n"
            .into(),
        vec![
            "有序一级😀",
            "有序二级",
            "有序二之二",
            "有序三级",
            "有序四级",
        ],
    ));
    cases.push((
        "- [ ] 任务一级😀\n\t- [x] 任务二级\n\t\t- [X] 任务三级\n".into(),
        "☐  任务一级😀\n\t☑  任务二级\n\t\t☑  任务三级\n".into(),
        vec!["任务一级😀", "任务二级", "任务三级"],
    ));
    cases.push((
        "- 混合一级\r\n  \t- 混合二级\r\n\t\t- 混合三级\r\n".into(),
        "• 混合一级\r\n  \t• 混合二级\r\n\t\t• 混合三级\r\n".into(),
        vec!["混合一级", "混合二级", "混合三级"],
    ));

    for (source, expected, tokens) in cases {
        let mut cache = Cache::default();
        let model = cache.model(&source, false);
        let rendered: String = model
            .blocks
            .iter()
            .map(|b| b.content.text.as_str())
            .collect();
        assert_eq!(rendered, expected, "{source:?}");
        assert_same_rendering(&model, &Cache::default().model(&source, false));

        let source_utf16: Vec<u16> = source.encode_utf16().collect();
        for block in &model.blocks {
            let source_len = block.source.len();
            let mut display_end = 0;
            for run in &block.content.runs {
                assert_eq!(run.display.start, display_end);
                assert!(run.source.start <= run.source.end && run.source.end <= source_len);
                display_end = run.display.end;
            }
            assert_eq!(display_end, block.content.text.encode_utf16().count());
        }

        for token in tokens {
            let mut matched = false;
            for block in &model.blocks {
                if let Some(byte_pos) = block.content.text.find(token) {
                    let disp_start = block.content.text[..byte_pos].encode_utf16().count();
                    let token_len16 = token.encode_utf16().count();
                    let run = block
                        .content
                        .runs
                        .iter()
                        .find(|r| r.display.start <= disp_start && disp_start < r.display.end)
                        .expect("应找到覆盖正文的 display run");
                    assert_eq!(run.display.len(), run.source.len());
                    let offset_in_run = disp_start - run.display.start;
                    let src_start = block.source.start + run.source.start + offset_in_run;
                    let mapped =
                        String::from_utf16(&source_utf16[src_start..src_start + token_len16])
                            .unwrap();
                    assert_eq!(mapped, token, "UTF-16 映射错位: {source:?}");
                    matched = true;
                }
            }
            assert!(matched, "阅读输出缺少正文 {token:?}: {rendered:?}");
        }
    }

    // Tab 嵌套列表项内含多行块级数学公式时，续行缩进应被正确识别与剥离。
    let math_source = "- 外层\n\t- $$\n\t  x^2=1\n\t  $$\n";
    let model = Document::new(math_source).reading(false).unwrap();
    let formulas: Vec<_> = model.blocks.iter().flat_map(|b| &b.content.math).collect();
    assert_eq!(formulas.len(), 1);
    assert_eq!(formulas[0].display_source, "$$\nx^2=1\n$$");
    let rendered: String = model
        .blocks
        .iter()
        .map(|b| b.content.text.as_str())
        .collect();
    assert_eq!(rendered, "• 外层\n\t• \u{fffc}\n");
}

#[test]
fn reading_projection_cleanly_handles_container_and_indented_code_blocks() {
    let code_mask = hortus_document::markdown::Kind::CodeBlock.mask();

    // 1. 松散、紧贴、嵌套与 Tab 列表内围栏代码块：首行不残留开围栏前导空格，且从行首即带 CodeBlock 掩码。
    for (source, expected_first_code_line) in [
        (
            "- item\n\n  ```python\n  def foo():\n      return 1\n  ```\n",
            "  def foo():",
        ),
        (
            "- item\n  ```rust\n  let a = 1;\n  let b = 2;\n  ```\n",
            "  let a = 1;",
        ),
        (
            "- outer\n  - inner\n    ```js\n    const x = 1;\n    ```\n",
            "    const x = 1;",
        ),
        ("- item\n\t```sh\n\techo hi\n\t```\n", "\techo hi"),
    ] {
        let model = Cache::default().model(source, false);
        let rendered: String = model
            .blocks
            .iter()
            .map(|b| b.content.text.as_str())
            .collect();
        assert!(!rendered.contains("```"), "不应残留围栏: {rendered:?}");
        let lines: Vec<&str> = rendered.lines().collect();
        let code_line = lines
            .iter()
            .copied()
            .find(|l| l.contains(expected_first_code_line.trim()))
            .expect("缺少代码首行");
        assert_eq!(
            code_line, expected_first_code_line,
            "代码首行残留开围栏缩进: {rendered:?}"
        );
        let block = &model.blocks[0];
        let byte_pos = block.content.text.find(expected_first_code_line).unwrap();
        let disp_pos = block.content.text[..byte_pos].encode_utf16().count();
        let run = block
            .content
            .runs
            .iter()
            .find(|r| r.display.start <= disp_pos && disp_pos < r.display.end)
            .expect("应找到代码首行 run");
        assert_ne!(
            run.mask & code_mask,
            0,
            "代码首行起始偏移 {disp_pos} 必须带 CodeBlock 掩码"
        );
    }

    // 2. 单层/多层引用与 Callout 内围栏代码块（反引号与波浪线）：阅读投影绝对不含闭围栏。
    for source in [
        "> Quote\n>\n> ```json\n> {\"a\": 1}\n> ```\n",
        "> > ```rust\n> > let x = 1;\n> > ```\n",
        "> > ~~~sh\n> > echo hi\n> > ~~~\n",
        "> [!note] Title\n> ```sh\n> echo \"hello\"\n> ```\n",
        "> [!tip] Empty\n> ```rust\n> ```\n",
    ] {
        let model = Cache::default().model(source, false);
        let rendered: String = model
            .blocks
            .iter()
            .map(|b| b.content.text.as_str())
            .collect();
        assert!(
            !rendered.contains("```") && !rendered.contains("~~~"),
            "引用/Callout 阅读投影泄露闭围栏: {rendered:?}"
        );
    }

    // 3. 4 空格缩进代码块首行前导空白携带 CodeBlock 掩码，与后续行一致。
    let indented = "Para\n\n    line 1\n    line 2\n";
    let model = Cache::default().model(indented, false);
    let mut full_text = String::new();
    let mut full_masks: Vec<u32> = Vec::new();
    for block in &model.blocks {
        let base = full_masks.len();
        let len16 = block.content.text.encode_utf16().count();
        full_masks.resize(base + len16, 0);
        for run in &block.content.runs {
            for mask in &mut full_masks[base + run.display.start..base + run.display.end] {
                *mask |= run.mask;
            }
        }
        full_text.push_str(&block.content.text);
    }
    let first_pos = full_text.find("    line 1").expect("应找到缩进代码块首行");
    let second_pos = full_text.find("    line 2").expect("应找到缩进代码块次行");
    for pos in [first_pos, second_pos] {
        let disp = full_text[..pos].encode_utf16().count();
        for (offset, mask) in full_masks.iter().enumerate().skip(disp).take(4) {
            assert_ne!(
                mask & code_mask,
                0,
                "缩进代码块前导空白偏移 {offset} 缺少 CodeBlock 掩码"
            );
        }
    }
}

#[test]
fn plain_text_document_kind_is_pure_one_to_one_with_empty_outline_and_styles() {
    use hortus_document::{Document, DocumentKind};

    let raw = "---\n# YAML comment\nkey: \"**bold** $x^2$ [[link]] %%comment%%\"\n\nitems:\n  - a\n  - b 😀\n";
    let mut doc = Document::new(raw);

    assert!(
        doc.outline_kind(DocumentKind::PlainText)
            .unwrap()
            .is_empty()
    );
    assert!(
        doc.style_changes_for_kind(DocumentKind::PlainText, u64::MAX, true)
            .unwrap()
            .is_empty()
    );

    let model = doc.reading_kind(DocumentKind::PlainText).unwrap();
    assert!(model.blocks.len() >= 2);
    let mut joined = String::new();
    let mut expected_source = 0usize;
    for block in &model.blocks {
        let len16 = block.content.text.encode_utf16().count();
        assert_eq!(block.source, expected_source..expected_source + len16);
        assert!(!block.content.diagram);
        assert!(block.content.media.is_empty());
        assert!(block.content.math.is_empty());
        assert_eq!(block.content.runs.len(), 1);
        let run = &block.content.runs[0];
        assert_eq!(run.mask, 0);
        assert_eq!(run.display, 0..len16);
        assert_eq!(run.source, 0..len16);
        joined.push_str(&block.content.text);
        expected_source += len16;
    }
    assert_eq!(joined, raw);

    // 修改第二段后，仅重建受影响块，第一块完整复用。
    let pos = raw.find("items:").unwrap();
    let pos16 = raw[..pos].encode_utf16().count();
    doc.replace(pos16, 5, "entries").unwrap();
    let updated = doc.reading_kind(DocumentKind::PlainText).unwrap();
    assert_eq!(updated.rebuilt, 1);
    assert_eq!(updated.blocks[0].id, model.blocks[0].id);
    assert!(
        doc.style_changes_for_kind(DocumentKind::PlainText, doc.revision(), false)
            .unwrap()
            .is_empty()
    );
}
