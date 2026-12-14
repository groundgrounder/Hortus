// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Agent 助手回复内存级原生富文本渲染协调器：
//! 在后台工作线程通过 `hortus-document` / `hortus-math` / `hortus-diagram` 纯内存准备分段模型
//! （零临时文件、零 WebView），回到 GTK 主线程组装 `InlineMarkdownSurface` 并防过期覆盖。

use crate::reading::{
    InlineMarkdownSurface, PrepareInlineMarkdownRequest, PreparedInlineMarkdown, ReadingEnv,
    build_inline_markdown_body, prepare_inline_markdown_bg,
};
use crate::render::diagram::{DiagramExportKind, DiagramExportMeta};
use crate::render::embed::EmbedCallbacks;
use crate::render::math::MathRenderService;
use gtk4::gio;
use gtk4::glib;
use hortus_ffi::{DiagramEngine, VaultHandle, WorkspaceCore};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Agent 富文本渲染使用的纯内存虚拟文档标识（不落盘、不写入折叠状态缓存）。
pub const VIRTUAL_AGENT_DOC_ID: &str = "__agent_msg__";

#[derive(Clone)]
pub struct AgentRenderContext {
    pub core: Arc<WorkspaceCore>,
    pub vault_root: Option<String>,
    pub handle: Option<Arc<VaultHandle>>,
    pub diagram_engine: Arc<DiagramEngine>,
    pub math_service: Arc<MathRenderService>,
    pub font_size: f64,
    pub code_font_family: String,
    pub content_width: f64,
    pub dark: bool,
    pub parent_window: Option<gtk4::Window>,
}

#[derive(Clone)]
pub struct AgentLinkCallbacks {
    pub on_open_note: Rc<dyn Fn(String, Option<String>)>,
    pub on_open_tag: Rc<dyn Fn(String)>,
    pub on_open_external: Rc<dyn Fn(String)>,
    pub on_export_diagram: Rc<dyn Fn(DiagramExportKind, DiagramExportMeta)>,
}

/// 按右侧栏当前分配宽度折算助手消息正文可用排版宽度（扣除消息流边距与卡片内边距）。
pub fn effective_agent_render_width(panel_width: i32) -> f64 {
    if panel_width <= 0 {
        return 260.0;
    }
    (f64::from(panel_width) - 40.0).clamp(150.0, 680.0)
}

pub fn build_agent_reading_env(ctx: &AgentRenderContext, links: AgentLinkCallbacks) -> ReadingEnv {
    let callbacks = EmbedCallbacks {
        on_open_note: Rc::clone(&links.on_open_note),
        on_open_external: Rc::clone(&links.on_open_external),
        on_open_tag: Rc::clone(&links.on_open_tag),
        on_export_diagram: Rc::clone(&links.on_export_diagram),
        on_open_focus: Rc::new(|_, _| {}),
    };
    ReadingEnv {
        note_path: VIRTUAL_AGENT_DOC_ID.to_string(),
        shared_note_path: Rc::new(RefCell::new(VIRTUAL_AGENT_DOC_ID.to_string())),
        vault_root: ctx.vault_root.clone().unwrap_or_default(),
        core: Arc::clone(&ctx.core),
        handle: ctx.handle.clone(),
        diagram_engine: Arc::clone(&ctx.diagram_engine),
        math_service: Arc::clone(&ctx.math_service),
        font_size: ctx.font_size,
        content_width: ctx.content_width,
        ancestors: vec![VIRTUAL_AGENT_DOC_ID.to_string()],
        parent_window: ctx.parent_window.clone(),
        scrolled: None,
        callbacks,
        on_double_click: None,
        on_open_tag: links.on_open_tag,
    }
}

/// 在后台线程纯内存准备富 Markdown 数据，回到主线程校对世代令牌后组装并回调挂载。
pub fn spawn_render_assistant_markdown(
    markdown: String,
    ctx: AgentRenderContext,
    links: AgentLinkCallbacks,
    gen_token: u64,
    is_current: impl Fn(u64) -> bool + 'static,
    on_ready: impl FnOnce(InlineMarkdownSurface, bool, f64) + 'static,
) {
    if markdown.trim().is_empty() {
        return;
    }
    let main_thread = std::thread::current().id();
    let req = PrepareInlineMarkdownRequest {
        markdown,
        virtual_doc_id: VIRTUAL_AGENT_DOC_ID.to_string(),
        vault_root: ctx.vault_root.clone(),
        handle: ctx.handle.clone(),
        diagram_engine: Arc::clone(&ctx.diagram_engine),
        math_service: Arc::clone(&ctx.math_service),
        content_width: ctx.content_width,
        font_size: ctx.font_size,
        dark: ctx.dark,
        request_generation: gen_token,
        main_thread,
    };

    glib::MainContext::default().spawn_local(async move {
        let prepared_res: Result<Result<PreparedInlineMarkdown, String>, _> =
            gio::spawn_blocking(move || prepare_inline_markdown_bg(&req)).await;
        if !is_current(gen_token) {
            return;
        }
        let Ok(Ok(prepared)) = prepared_res else {
            return;
        };
        let env = build_agent_reading_env(&ctx, links);
        let code_font = (!ctx.code_font_family.trim().is_empty())
            .then_some(ctx.code_font_family.as_str());
        let surface = build_inline_markdown_body(&prepared, &env, code_font);
        on_ready(surface, ctx.dark, ctx.font_size);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk4::prelude::*;
    use std::path::Path;

    fn snapshot_tree_files(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(cur) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&cur) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    stack.push(path.clone());
                }
                out.push(path.to_string_lossy().into_owned());
            }
        }
        out.sort();
        out
    }

    #[test]
    fn in_memory_prepare_handles_all_markdown_blocks_without_writing_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(vault.join("Target.md"), "# Target\n\nLinked note.\n").unwrap();

        let core = WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let handle = core
            .open_vault(vault.to_string_lossy().into_owned())
            .unwrap();
        handle.update_search_index(vec!["Target.md".into()], vec![]);

        let before_vault = snapshot_tree_files(&vault);
        let md = concat!(
            "## Summary\n\n",
            "- Inspect [[Target]] with #architecture\n",
            "- Inline formula $E = mc^2$\n\n",
            "```rust\nfn answer() -> u32 { 42 }\n```\n\n",
            "$$\n\\int_0^1 x^2 \\, dx = \\frac{1}{3}\n$$\n\n",
            "```mermaid\nflowchart LR\n  A[Start] --> B[Finish]\n```\n\n",
            "| Item | Value |\n| --- | ---: |\n| Latency | 12 |\n"
        );

        let diagram_engine = DiagramEngine::new().unwrap();
        let math_service = Arc::new(MathRenderService::new());
        let main_id = std::thread::current().id();
        let req = PrepareInlineMarkdownRequest {
            markdown: md.to_string(),
            virtual_doc_id: VIRTUAL_AGENT_DOC_ID.to_string(),
            vault_root: Some(vault.to_string_lossy().into_owned()),
            handle: Some(handle),
            diagram_engine: Arc::clone(&diagram_engine),
            math_service: Arc::clone(&math_service),
            content_width: 280.0,
            font_size: 15.0,
            dark: false,
            request_generation: 1,
            main_thread: main_id,
        };
        let prepared = std::thread::spawn(move || prepare_inline_markdown_bg(&req))
            .join()
            .unwrap()
            .unwrap();

        assert!(prepared.prepared_off_main_thread);
        assert_eq!(prepared.diagrams.len(), 1);
        assert!(prepared.diagrams[0].scene.is_some());
        assert_eq!(prepared.math.len(), 2);
        assert!(prepared.math.iter().all(|m| m.math.is_some()));
        assert_eq!(prepared.media.len(), 1);
        assert_eq!(prepared.media[0].block.columns.len(), 2);
        let know = prepared.knowledge.as_ref().expect("knowledge markup");
        assert!(
            know.links
                .iter()
                .any(|l| l.target == "Target" && l.resolved_path.as_deref() == Some("Target.md")),
            "expected resolved wikilink to Target.md, got {:?}",
            know.links
        );
        assert_eq!(
            snapshot_tree_files(&vault),
            before_vault,
            "in-memory rendering must never write temporary files into vault"
        );

        // vault_root 为空时不加载外部图片，仅渲染 GFM 表格。
        let no_vault_md = "![alt](missing.png)\n\n| ColA | ColB |\n|---|---|\n| 1 | 2 |\n";
        let prepared_no_vault = prepare_inline_markdown_bg(&PrepareInlineMarkdownRequest {
            markdown: no_vault_md.to_string(),
            virtual_doc_id: VIRTUAL_AGENT_DOC_ID.to_string(),
            vault_root: None,
            handle: None,
            diagram_engine,
            math_service,
            content_width: 260.0,
            font_size: 15.0,
            dark: true,
            request_generation: 2,
            main_thread: main_id,
        })
        .unwrap();
        assert_eq!(prepared_no_vault.media.len(), 2);
        assert!(prepared_no_vault.media[0].texture.is_none());
        assert_eq!(prepared_no_vault.media[0].reason, "image.missing");
        assert_eq!(prepared_no_vault.media[1].block.columns.len(), 2);
    }

    #[test]
    fn inline_markdown_surface_mounts_into_card_and_dispatches_links_and_tags() {
        crate::platform::style::run_on_gtk_test_thread(
            "inline_markdown_surface_mounts_into_card_and_dispatches_links_and_tags",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Target.md"), "# Target\n").unwrap();

                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let handle = core
                    .open_vault(vault.to_string_lossy().into_owned())
                    .unwrap();
                handle.update_search_index(vec!["Target.md".into()], vec![]);

                let md = concat!(
                    "# Heading\n\n",
                    "See [[Target]] and #design with $a^2 + b^2 = c^2$.\n\n",
                    "```rust\nlet x = 1;\n```\n\n",
                    "$$\n\\sum_{i=1}^n i\n$$\n\n",
                    "```mermaid\nflowchart LR\n  A --> B\n```\n\n",
                    "| K | V |\n|---|---|\n| a | b |\n"
                );
                let diagram_engine = DiagramEngine::new().unwrap();
                let math_service = Arc::new(MathRenderService::new());
                let prepared = prepare_inline_markdown_bg(&PrepareInlineMarkdownRequest {
                    markdown: md.to_string(),
                    virtual_doc_id: VIRTUAL_AGENT_DOC_ID.to_string(),
                    vault_root: Some(vault.to_string_lossy().into_owned()),
                    handle: Some(Arc::clone(&handle)),
                    diagram_engine: Arc::clone(&diagram_engine),
                    math_service: Arc::clone(&math_service),
                    content_width: 280.0,
                    font_size: 15.0,
                    dark: false,
                    request_generation: 1,
                    main_thread: std::thread::current().id(),
                })
                .unwrap();

                let opened_notes: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
                let opened_tags: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
                let notes_cb = Rc::clone(&opened_notes);
                let tags_cb = Rc::clone(&opened_tags);
                let ctx = AgentRenderContext {
                    core,
                    vault_root: Some(vault.to_string_lossy().into_owned()),
                    handle: Some(handle),
                    diagram_engine,
                    math_service,
                    font_size: 15.0,
                    code_font_family: "Monospace".into(),
                    content_width: 280.0,
                    dark: false,
                    parent_window: None,
                };
                let env = build_agent_reading_env(
                    &ctx,
                    AgentLinkCallbacks {
                        on_open_note: Rc::new(move |p, _| notes_cb.borrow_mut().push(p)),
                        on_open_tag: Rc::new(move |t| tags_cb.borrow_mut().push(t)),
                        on_open_external: Rc::new(|_| {}),
                        on_export_diagram: Rc::new(|_, _| {}),
                    },
                );
                let surface = build_inline_markdown_body(&prepared, &env, Some("Monospace"));
                assert_eq!(surface.code_block_cards().len(), 1);
                assert_eq!(surface.diagram_count(), 1);
                assert_eq!(surface.display_math_count(), 1);
                assert_eq!(surface.table_count(), 1);
                assert!(surface.text_segment_count() >= 1);
                assert!(!surface.text_views().is_empty());

                let inserted: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
                let ins_cb = Rc::clone(&inserted);
                let card = crate::agent::cards::AssistantMessageCard::new(
                    Rc::new(|| {}),
                    Rc::new(move |raw| ins_cb.borrow_mut().push(raw)),
                );
                card.append_delta(md);
                card.mount_rendered_surface(surface, false, 15.0);
                assert!(card.is_rich_rendered());
                assert!(card.body_container().first_child().is_some());
                assert_eq!(
                    card.insert_button().icon_name().as_deref(),
                    Some("insert-text-symbolic")
                );
                card.trigger_insert();
                assert_eq!(inserted.borrow().as_slice(), &[md.to_string()]);

                let mounted = card.rendered_surface().expect("mounted surface");
                assert!(mounted.click_wikilink("Target").is_some());
                assert_eq!(opened_notes.borrow().as_slice(), &["Target.md"]);
                assert!(mounted.click_tag("design"));
                assert_eq!(opened_tags.borrow().as_slice(), &["design"]);

                card.apply_code_font("monospace");
                card.relayout_to_width(220.0);
                let mut dark_ctx = crate::platform::style::ThemeContext::current();
                dark_ctx.is_dark = true;
                let needs_rerender = card.apply_theme(dark_ctx);
                assert!(needs_rerender);
                card.clear_callbacks();
                assert!(!card.is_rich_rendered());
            },
        );
    }
}
