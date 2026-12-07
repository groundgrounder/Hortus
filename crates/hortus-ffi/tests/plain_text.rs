use hortus_ffi::{
    FileKind, SearchCancellation, WorkspaceCore, file_kind_for_path, syntax_language_for_path,
};
use hortus_vault::{PLAIN_TEXT_MAX_BYTES, PLAIN_TEXT_SEARCH_MAX_BYTES};
use std::fs;
use tempfile::TempDir;

#[test]
fn plain_text_ffi_lifecycle_size_guardrails_and_zero_knowledge_pollution() {
    assert_eq!(
        file_kind_for_path("dir/roadmap.YAML".into()),
        Some(FileKind::PlainText)
    );
    assert_eq!(
        syntax_language_for_path("dir/roadmap.YAML".into()).as_deref(),
        Some("yaml")
    );
    assert_eq!(
        syntax_language_for_path("settings.toml".into()).as_deref(),
        Some("toml")
    );
    assert_eq!(
        syntax_language_for_path("data.json".into()).as_deref(),
        Some("json")
    );
    assert_eq!(syntax_language_for_path("notes.txt".into()), None);
    assert_eq!(file_kind_for_path("script.py".into()), None);

    let dir = TempDir::new().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("alpha.md"), "# Alpha\n\nSee [[beta]] #real-tag\n").unwrap();
    fs::write(root.join("beta.md"), "# Beta\n").unwrap();
    fs::write(
        root.join("roadmap.yaml"),
        "# Fake YAML Heading\n#yaml-comment-tag\nlinks: \"[[alpha]] [[missing]]\"\nkeyword: companion_token\n",
    )
    .unwrap();
    fs::write(
        root.join("data.json"),
        "{\"matrix\": [[1, 2]], \"tag\": \"#json-tag\", \"note\": \"[[alpha]]\"}\n",
    )
    .unwrap();
    // 2 MiB < size <= 4 MiB：允许打开阅读/编辑，但跳过全文搜索索引。
    let medium_text = format!(
        "medium_unique_token\n{}",
        "x".repeat(PLAIN_TEXT_SEARCH_MAX_BYTES as usize + 1024)
    );
    fs::write(root.join("medium.txt"), &medium_text).unwrap();
    // > 4 MiB：扫描跳过，直接打开也以 vault.file_too_large 安全拦截，不破坏磁盘原文件。
    let huge_bytes = vec![b'z'; PLAIN_TEXT_MAX_BYTES as usize + 1];
    fs::write(root.join("huge.json"), &huge_bytes).unwrap();

    let core = WorkspaceCore::in_directories(
        dir.path().join("config").to_string_lossy().into(),
        dir.path().join("cache").to_string_lossy().into(),
    )
    .unwrap();
    let handle = core
        .open_vault(root.to_string_lossy().into_owned())
        .unwrap();

    handle.update_search_index(
        vec![
            "alpha.md".into(),
            "beta.md".into(),
            "roadmap.yaml".into(),
            "data.json".into(),
            "medium.txt".into(),
        ],
        vec![],
    );

    // Quick Open 与全文搜索命中 roadmap.yaml，标题固定为文件名而非 # Fake YAML Heading。
    let quick = handle.quick_open("roadmap".into(), 10);
    assert_eq!(quick.len(), 1);
    assert_eq!(quick[0].path, "roadmap.yaml");
    assert_eq!(quick[0].title, "roadmap.yaml");

    let cancel = SearchCancellation::new();
    let search_hits = handle.search("companion_token".into(), 5, cancel.clone());
    assert_eq!(search_hits.len(), 1);
    assert_eq!(search_hits[0].path, "roadmap.yaml");
    assert_eq!(search_hits[0].title, "roadmap.yaml");

    // 超过 2 MiB 的 medium.txt 跳过搜索索引，但仍可正常打开会话。
    assert!(
        handle
            .search("medium_unique_token".into(), 5, cancel.clone())
            .is_empty()
    );
    let medium_session = core
        .open_document(root.to_string_lossy().into(), "medium.txt".into())
        .unwrap();
    assert_eq!(medium_session.file_kind(), FileKind::PlainText);
    assert!(medium_session.outline().unwrap().headings.is_empty());

    // 超过 4 MiB 的 huge.json 直开报错 vault.file_too_large 且磁盘文件完好无损。
    let huge_err = core
        .open_document(root.to_string_lossy().into(), "huge.json".into())
        .err()
        .unwrap();
    assert_eq!(huge_err.to_string(), "vault.file_too_large");
    assert_eq!(
        fs::read(root.join("huge.json")).unwrap().len(),
        huge_bytes.len()
    );

    // 知识图谱零污染：标签、反链、正链、[[ 补全、改链计划、knowledge_markup 全部排除 PlainText。
    let tags = handle.tags();
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].tag, "real-tag");
    assert!(handle.backlinks("alpha.md".into()).is_empty());
    assert!(handle.links("roadmap.yaml".into()).is_empty());
    let markup = handle.knowledge_markup("roadmap.yaml".into(), "#tag [[alpha]]".into());
    assert!(markup.links.is_empty());
    assert!(markup.tags.is_empty());
    let completions = handle.link_completions("roadmap".into(), 10);
    assert!(completions.is_empty());
    let rename_plan = handle.plan_rename_links("roadmap.yaml".into(), "roadmap2.yaml".into());
    assert_eq!(rename_plan.affected_notes, 0);
    assert_eq!(rename_plan.total_rewrites, 0);

    // DocumentSession 针对 PlainText 返回空大纲、纯 1:1 阅读模型、空样式、空公式/媒体/图块、空表格对齐。
    let yaml_session = core
        .open_document(root.to_string_lossy().into(), "roadmap.yaml".into())
        .unwrap();
    assert_eq!(yaml_session.file_kind(), FileKind::PlainText);
    assert!(yaml_session.outline().unwrap().headings.is_empty());
    assert!(
        yaml_session
            .source_styles(u64::MAX, true)
            .unwrap()
            .packed_runs
            .is_empty()
    );
    assert!(yaml_session.snapshot().unwrap().blocks.is_empty());
    assert!(yaml_session.math_blocks().unwrap().is_empty());
    assert!(yaml_session.media_blocks(700.0, 15.0).unwrap().is_empty());
    assert!(yaml_session.align_table(0).unwrap().is_none());
    let reading = yaml_session.reading_model().unwrap();
    assert!(reading.text.contains("# Fake YAML Heading"));
    assert!(reading.text.contains("[[alpha]]"));

    // .md -> .txt 重命名后，KnowledgeIndex 立即清理旧标签与反链，打开的会话 relocate 同步切换 FileKind。
    let alpha_session = core
        .open_document(root.to_string_lossy().into(), "alpha.md".into())
        .unwrap();
    assert_eq!(alpha_session.file_kind(), FileKind::Markdown);
    assert_eq!(alpha_session.outline().unwrap().headings.len(), 1);
    handle
        .rename_entry("alpha.md".into(), "alpha.txt".into())
        .unwrap();
    alpha_session.relocate("alpha.txt".into()).unwrap();
    assert_eq!(alpha_session.file_kind(), FileKind::PlainText);
    assert!(alpha_session.outline().unwrap().headings.is_empty());
    assert!(
        alpha_session
            .source_styles(u64::MAX, true)
            .unwrap()
            .packed_runs
            .is_empty()
    );
    handle.update_search_index(vec!["alpha.txt".into()], vec!["alpha.md".into()]);
    assert!(handle.tags().is_empty());
    assert!(handle.backlinks("beta.md".into()).is_empty());
    let txt_quick = handle.quick_open("alpha".into(), 10);
    assert_eq!(txt_quick.len(), 1);
    assert_eq!(txt_quick[0].path, "alpha.txt");
    assert_eq!(txt_quick[0].title, "alpha.txt");

    handle.close();
}
