// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 嵌入笔记、标题切片与 `.mmd` 图表解析（通过 `EmbedBodyBuilder` 回调解耦，彻底消除 `reading ↔ embed` 循环依赖）。

use crate::platform::style::ThemeContext;
use crate::render::code_block::CodeBlockCard;
use crate::render::diagram::{
    DiagramExportKind, DiagramExportMeta, RenderedDiagram, format_diagram_failure,
    render_block_with_engine,
};
use crate::render::diagram_card::{
    DiagramCallbacks, DiagramCard, build_diagram_card, diagram_render_width,
};
use crate::render::math::{MathRenderService, PreparedMathBlock};
use crate::render::media::{PreparedMedia, prepare_media_blocks_bg};
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use hortus_ffi::{DiagramEngine, DiagramIdentity, EmbedContentInfo, VaultHandle, WorkspaceCore};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone)]
pub struct EmbedRequest {
    pub source_path: String,
    pub target: String,
    pub heading: Option<String>,
    pub alias: Option<String>,
    pub ancestors: Vec<String>,
    pub width: f64,
    pub font_size: f64,
    pub dark: bool,
    pub vault_root: String,
    pub handle: Arc<VaultHandle>,
    pub core: Arc<WorkspaceCore>,
    pub diagram_engine: Arc<DiagramEngine>,
    pub math_service: Arc<MathRenderService>,
}

#[derive(Clone)]
pub struct PreparedEmbed {
    pub info: EmbedContentInfo,
    pub media: Vec<PreparedMedia>,
    pub math: Vec<PreparedMathBlock>,
    pub diagrams: Vec<RenderedDiagram>,
}

impl EmbedRequest {
    pub fn content_width(card_width: f64) -> f64 {
        (card_width - 36.0).max(140.0)
    }
}

/// 嵌入卡片内部可交互链接命中检测回调（仅持弱引用，输入为卡片根控件坐标 `(root, x, y)`）。
pub type EmbedInteractiveCheck = Rc<dyn Fn(&gtk4::Widget, f64, f64) -> bool>;

/// 嵌入正文回调返回值：控件及嵌套的可重排/可刷新主题子组件列表。
pub struct EmbedBodyResult {
    pub widget: gtk4::Widget,
    pub diagrams: Vec<DiagramCard>,
    pub code_cards: Vec<CodeBlockCard>,
    pub text_views: Vec<(gtk4::TextView, gtk4::TextBuffer)>,
    pub list_relayouts: Vec<Rc<dyn Fn(f64)>>,
    pub hr_separators: Vec<gtk4::Separator>,
    pub nested_embeds: Vec<EmbedCard>,
    pub link_hit_checks: Vec<EmbedInteractiveCheck>,
    pub text_resize: Rc<dyn Fn()>,
}

#[derive(Default)]
struct EmbedInnerRefs {
    diagrams: Vec<DiagramCard>,
    code_cards: Vec<CodeBlockCard>,
    text_views: Vec<(gtk4::TextView, gtk4::TextBuffer)>,
    list_relayouts: Vec<Rc<dyn Fn(f64)>>,
    hr_separators: Vec<gtk4::Separator>,
    nested_embeds: Vec<EmbedCard>,
    link_hit_checks: Vec<EmbedInteractiveCheck>,
    text_resizes: Vec<Rc<dyn Fn()>>,
}

/// 由 `reading` 层注入的子正文构建回调，避免 `render` 反向依赖 `reading`。
pub type EmbedBodyBuilder = Rc<
    dyn Fn(
        &EmbedRequest,
        &EmbedContentInfo,
        &[PreparedMedia],
        &[PreparedMathBlock],
        &[RenderedDiagram],
        &EmbedCallbacks,
    ) -> EmbedBodyResult,
>;

/// 原生块级嵌入卡片句柄：支持原地向内传播宽度重排与主题刷新。
#[derive(Clone)]
pub struct EmbedCard {
    root: gtk4::Widget,
    refs: Rc<RefCell<EmbedInnerRefs>>,
}

impl EmbedCard {
    pub fn widget(&self) -> &gtk4::Widget {
        &self.root
    }

    /// 判断嵌入卡片根控件坐标 `(x, y)` 是否落在顶栏打开按钮、内部按钮、内嵌双链或内嵌图表可折叠/链接节点上。
    pub fn should_exclude_double_click_at(&self, x: f64, y: f64) -> bool {
        if let Some(picked) = self.root.pick(x, y, gtk4::PickFlags::DEFAULT)
            && (picked.ancestor(gtk4::Button::static_type()).is_some()
                || picked.ancestor(gtk4::MenuButton::static_type()).is_some()
                || picked.ancestor(gtk4::Popover::static_type()).is_some()
                || picked.ancestor(gtk4::Scrollbar::static_type()).is_some())
        {
            return true;
        }
        let refs = self.refs.borrow();
        for check in &refs.link_hit_checks {
            if check(&self.root, x, y) {
                return true;
            }
        }
        for diag in &refs.diagrams {
            if let Some(pt) = self.root.compute_point(
                diag.widget(),
                &gtk4::graphene::Point::new(x as f32, y as f32),
            ) {
                let dx = f64::from(pt.x());
                let dy = f64::from(pt.y());
                if dx >= 0.0
                    && dy >= 0.0
                    && dx <= f64::from(diag.widget().width())
                    && dy <= f64::from(diag.widget().height())
                    && diag.should_exclude_double_click_at(dx, dy)
                {
                    return true;
                }
            }
        }
        for nested in &refs.nested_embeds {
            if let Some(pt) = self.root.compute_point(
                nested.widget(),
                &gtk4::graphene::Point::new(x as f32, y as f32),
            ) {
                let nx = f64::from(pt.x());
                let ny = f64::from(pt.y());
                if nx >= 0.0
                    && ny >= 0.0
                    && nx <= f64::from(nested.widget().width())
                    && ny <= f64::from(nested.widget().height())
                    && nested.should_exclude_double_click_at(nx, ny)
                {
                    return true;
                }
            }
        }
        false
    }

    pub fn relayout_to_width(&self, avail_w: f64) {
        let body_w = EmbedRequest::content_width(avail_w);
        let (list_relayouts, diagrams, nested_embeds, text_resizes) = {
            let refs = self.refs.borrow();
            (
                refs.list_relayouts.clone(),
                refs.diagrams.clone(),
                refs.nested_embeds.clone(),
                refs.text_resizes.clone(),
            )
        };
        for relayout_list in &list_relayouts {
            relayout_list(body_w);
        }
        for card in &diagrams {
            card.relayout_to_width(body_w);
        }
        for nested in &nested_embeds {
            nested.relayout_to_width(body_w);
        }
        for text_resize in &text_resizes {
            text_resize();
        }
    }

    /// 亮/暗/高对比度/强调色变化时原地同步刷新嵌入卡片内部文本标签表、代码块、分隔线与嵌套嵌入。
    pub fn apply_theme(&self, ctx: ThemeContext) {
        let refs = self.refs.borrow();
        for (view, buf) in &refs.text_views {
            crate::platform::style::apply_tag_table_theme_with(
                &buf.tag_table(),
                ctx.is_dark,
                ctx.accent,
                ctx.high_contrast,
            );
            view.queue_draw();
            if let Some(parent) = view.parent() {
                parent.queue_draw();
            }
        }
        for card in &refs.code_cards {
            card.apply_theme(ctx);
        }
        for sep in &refs.hr_separators {
            if ctx.high_contrast {
                sep.add_css_class("hortus-reading-hr-hc");
            } else {
                sep.remove_css_class("hortus-reading-hr-hc");
            }
        }
        for nested in &refs.nested_embeds {
            nested.apply_theme(ctx);
        }
        self.root.queue_draw();
    }

    /// 代码字体变更时原地同步嵌入卡片内部文本标签表与嵌套嵌入卡片的行内代码字体。
    pub fn apply_code_font(&self, family: &str) {
        let refs = self.refs.borrow();
        for (view, buf) in &refs.text_views {
            crate::platform::style::apply_tag_table_monospace_family(&buf.tag_table(), family);
            view.queue_draw();
            if let Some(parent) = view.parent() {
                parent.queue_draw();
            }
        }
        for nested in &refs.nested_embeds {
            nested.apply_code_font(family);
        }
        self.root.queue_draw();
    }

    #[cfg(test)]
    pub fn embedded_text_buffers(&self) -> Vec<gtk4::TextBuffer> {
        self.refs
            .borrow()
            .text_views
            .iter()
            .map(|(_, buf)| buf.clone())
            .collect()
    }

    #[cfg(test)]
    pub fn embedded_text_views(&self) -> Vec<(gtk4::TextView, gtk4::TextBuffer)> {
        let refs = self.refs.borrow();
        let mut out = refs.text_views.clone();
        for card in &refs.code_cards {
            out.push((card.text_view().clone(), card.buffer().clone()));
        }
        for nested in &refs.nested_embeds {
            out.extend(nested.embedded_text_views());
        }
        out
    }

    #[cfg(feature = "automation")]
    pub fn is_relayout_pending(&self) -> bool {
        let refs = self.refs.borrow();
        refs.diagrams.iter().any(DiagramCard::is_relayout_pending)
            || refs
                .nested_embeds
                .iter()
                .any(EmbedCard::is_relayout_pending)
    }
}

/// 必须在后台工作线程调用：解析嵌入内容、递归准备嵌套媒体/公式/Mermaid 图表。
pub fn prepare_embed_bg(req: &EmbedRequest) -> Result<PreparedEmbed, String> {
    let body_width = EmbedRequest::content_width(req.width);
    let info = req
        .handle
        .resolve_embed(
            req.source_path.clone(),
            req.target.clone(),
            req.heading.clone(),
            req.alias.clone(),
            req.ancestors.clone(),
            3,
            body_width,
            req.font_size,
        )
        .map_err(|e| crate::i18n::fmt1(crate::i18n::Key::EmbedResolveFailed, e))?;

    let mut media = Vec::new();
    let mut math = Vec::new();
    let mut diagrams = Vec::new();

    if info.kind == "note" {
        let local_media = crate::adapt_media_blocks!(&info.media);
        media = prepare_media_blocks_bg(
            &local_media,
            &req.vault_root,
            req.font_size,
            &req.math_service,
        );
        if !info.math.is_empty() {
            math = req
                .math_service
                .prepare_blocks(&info.math, req.font_size, false);
        }
        let doc_id = format!("embed:{}", info.resolved_path.as_deref().unwrap_or(""));
        let note_rel = info.resolved_path.as_deref().unwrap_or("");
        let mut ordinal = 0u32;
        for blk in &info.blocks {
            if blk.diagram {
                ordinal += 1;
                let collapsed = if !note_rel.is_empty() {
                    req.core
                        .collapsed_nodes(req.vault_root.clone(), note_rel.to_string(), ordinal)
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                match render_block_with_engine(
                    &req.diagram_engine,
                    &info.content,
                    info.is_mmd,
                    diagram_render_width(body_width),
                    &collapsed,
                    DiagramIdentity {
                        document: doc_id.clone(),
                        block: ordinal,
                        revision: 1,
                        dark: req.dark,
                        font_generation: req.font_size.to_bits(),
                        request_generation: 1,
                    },
                    None,
                ) {
                    Ok(scene) => diagrams.push(RenderedDiagram {
                        ordinal,
                        source_start: blk.source_start_byte,
                        source_end: blk.source_start_byte + blk.source_length_byte,
                        previous: scene.previous.clone(),
                        scene: Some(scene),
                        failure: None,
                        collapsed,
                    }),
                    Err(err) => diagrams.push(RenderedDiagram {
                        ordinal,
                        source_start: blk.source_start_byte,
                        source_end: blk.source_start_byte + blk.source_length_byte,
                        previous: None,
                        scene: None,
                        failure: Some(format_diagram_failure(&err)),
                        collapsed,
                    }),
                }
            }
        }
    } else if info.kind == "diagram" {
        let collapsed = info
            .resolved_path
            .as_deref()
            .and_then(|p| {
                req.core
                    .collapsed_nodes(req.vault_root.clone(), p.to_string(), 1)
                    .ok()
            })
            .unwrap_or_default();
        let doc_id = format!("embed:{}", info.resolved_path.as_deref().unwrap_or(""));
        match render_block_with_engine(
            &req.diagram_engine,
            &info.content,
            true,
            diagram_render_width(body_width),
            &collapsed,
            DiagramIdentity {
                document: doc_id,
                block: 1,
                revision: 1,
                dark: req.dark,
                font_generation: req.font_size.to_bits(),
                request_generation: 1,
            },
            None,
        ) {
            Ok(scene) => diagrams.push(RenderedDiagram {
                ordinal: 1,
                source_start: 0,
                source_end: info.content.len() as u64,
                previous: scene.previous.clone(),
                scene: Some(scene),
                failure: None,
                collapsed,
            }),
            Err(err) => diagrams.push(RenderedDiagram {
                ordinal: 1,
                source_start: 0,
                source_end: info.content.len() as u64,
                previous: None,
                scene: None,
                failure: Some(format_diagram_failure(&err)),
                collapsed,
            }),
        }
    }

    Ok(PreparedEmbed {
        info,
        media,
        math,
        diagrams,
    })
}

#[derive(Clone)]
pub struct EmbedCallbacks {
    pub on_open_note: Rc<dyn Fn(String, Option<String>)>,
    pub on_open_external: Rc<dyn Fn(String)>,
    pub on_open_tag: Rc<dyn Fn(String)>,
    pub on_export_diagram: Rc<dyn Fn(DiagramExportKind, DiagramExportMeta)>,
    pub on_open_focus: Rc<dyn Fn(String, u32)>,
}

/// 构造嵌入卡片 GTK4 控件，支持同步安装已预准备的结果或异步后台加载。
pub fn build_embed_card(
    req: EmbedRequest,
    precomputed: Option<PreparedEmbed>,
    callbacks: EmbedCallbacks,
    body_builder: EmbedBodyBuilder,
) -> EmbedCard {
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    card.add_css_class("hortus-embed-card");
    card.set_halign(gtk4::Align::Fill);
    card.set_hexpand(true);
    card.set_size_request(120, -1);

    let refs: Rc<RefCell<EmbedInnerRefs>> = Rc::new(RefCell::new(EmbedInnerRefs::default()));

    let header_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    header_row.set_hexpand(true);
    header_row.set_halign(gtk4::Align::Fill);

    let header_btn = gtk4::Button::new();
    header_btn.add_css_class("flat");
    header_btn.add_css_class("hortus-embed-header");
    header_btn.set_hexpand(true);
    header_btn.set_halign(gtk4::Align::Fill);

    let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let icon = gtk4::Image::from_icon_name(if req.target.ends_with(".mmd") {
        "network-workgroup-symbolic"
    } else {
        "text-x-generic-symbolic"
    });
    let initial_title = match (&req.alias, &req.heading) {
        (Some(a), Some(h)) => format!("{a} › {h}"),
        (Some(a), None) => a.clone(),
        (None, Some(h)) => format!("{} › {h}", req.target),
        (None, None) => req.target.clone(),
    };
    let title_label = gtk4::Label::new(Some(&initial_title));
    title_label.set_ellipsize(pango::EllipsizeMode::End);
    title_label.set_halign(gtk4::Align::Start);
    title_label.set_hexpand(true);
    hbox.append(&icon);
    hbox.append(&title_label);
    header_btn.set_child(Some(&hbox));
    header_row.append(&header_btn);
    card.append(&header_row);

    let body_slot = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    card.append(&body_slot);

    if let Some(prepared) = precomputed {
        populate_embed_card(
            &body_slot,
            &header_btn,
            &title_label,
            &icon,
            &req,
            prepared,
            &callbacks,
            &body_builder,
            &refs,
        );
    } else {
        let loading = gtk4::Label::new(Some(crate::i18n::tr(crate::i18n::Key::EmbedLoading)));
        loading.add_css_class("dim-label");
        loading.add_css_class("caption");
        loading.set_halign(gtk4::Align::Start);
        body_slot.append(&loading);

        let req_bg = req.clone();
        let body_weak = body_slot.downgrade();
        let header_weak = header_btn.downgrade();
        let title_weak = title_label.downgrade();
        let icon_weak = icon.downgrade();
        let refs_weak = Rc::downgrade(&refs);
        glib::MainContext::default().spawn_local(async move {
            let req_job = req_bg.clone();
            let res = gio::spawn_blocking(move || prepare_embed_bg(&req_job))
                .await
                .unwrap_or_else(|_| Err(crate::i18n::tr(crate::i18n::Key::ErrThread).into()));
            let (Some(body_slot), Some(header_btn), Some(title_label), Some(icon)) = (
                body_weak.upgrade(),
                header_weak.upgrade(),
                title_weak.upgrade(),
                icon_weak.upgrade(),
            ) else {
                return;
            };
            while let Some(child) = body_slot.first_child() {
                body_slot.remove(&child);
            }
            match res {
                Ok(prepared) => {
                    if let Some(refs_rc) = refs_weak.upgrade() {
                        populate_embed_card(
                            &body_slot,
                            &header_btn,
                            &title_label,
                            &icon,
                            &req_bg,
                            prepared,
                            &callbacks,
                            &body_builder,
                            &refs_rc,
                        );
                    }
                }
                Err(msg) => {
                    show_embed_message(&body_slot, &msg);
                }
            }
        });
    }

    EmbedCard {
        root: card.upcast(),
        refs,
    }
}

#[allow(clippy::too_many_arguments)]
fn populate_embed_card(
    body_slot: &gtk4::Box,
    header_btn: &gtk4::Button,
    title_label: &gtk4::Label,
    icon: &gtk4::Image,
    req: &EmbedRequest,
    prepared: PreparedEmbed,
    callbacks: &EmbedCallbacks,
    body_builder: &EmbedBodyBuilder,
    refs_out: &Rc<RefCell<EmbedInnerRefs>>,
) {
    let info = &prepared.info;
    let mut title = if info.display_title.is_empty() {
        req.target.clone()
    } else {
        info.display_title.clone()
    };
    if let Some(ref h) = info.heading
        && !h.is_empty()
    {
        title.push_str(" › ");
        title.push_str(h);
    }
    title_label.set_text(&title);
    if let Some(ref resolved) = info.resolved_path {
        header_btn.set_tooltip_text(Some(resolved));
        header_btn.set_sensitive(true);
        let open_cb = callbacks.on_open_note.clone();
        let target_path = resolved.clone();
        let target_heading = info.heading.clone().or_else(|| req.heading.clone());
        header_btn.connect_clicked(move |_| {
            (open_cb)(target_path.clone(), target_heading.clone());
        });
    } else {
        header_btn.set_sensitive(false);
    }
    if info.is_mmd {
        icon.set_icon_name(Some("network-workgroup-symbolic"));
    }

    match info.kind.as_str() {
        "note" => {
            let body = body_builder(
                req,
                info,
                &prepared.media,
                &prepared.math,
                &prepared.diagrams,
                callbacks,
            );
            let text_resize = body.text_resize.clone();
            body_slot.append(&body.widget);
            {
                let mut refs = refs_out.borrow_mut();
                refs.diagrams.extend(body.diagrams);
                refs.code_cards.extend(body.code_cards);
                refs.text_views.extend(body.text_views);
                refs.list_relayouts.extend(body.list_relayouts);
                refs.hr_separators.extend(body.hr_separators);
                refs.nested_embeds.extend(body.nested_embeds);
                refs.link_hit_checks.extend(body.link_hit_checks);
                refs.text_resizes.push(body.text_resize);
            }
            text_resize();
        }
        "diagram" => {
            if let Some(diagram) = prepared.diagrams.into_iter().next() {
                let target_note = info
                    .resolved_path
                    .clone()
                    .unwrap_or_else(|| req.target.clone());
                let open_note = callbacks.on_open_note.clone();
                let handle = Arc::clone(&req.handle);
                let src_for_links = target_note.clone();
                let core = Arc::clone(&req.core);
                let vault = req.vault_root.clone();
                let note_for_collapse = target_note.clone();
                let export_cb = callbacks.on_export_diagram.clone();
                let focus_cb = callbacks.on_open_focus.clone();
                let note_for_focus = target_note.clone();

                let diag_callbacks = DiagramCallbacks {
                    on_collapse_changed: Rc::new(move |ordinal, collapsed, _| {
                        let core_bg = Arc::clone(&core);
                        let vault_bg = vault.clone();
                        let note_bg = note_for_collapse.clone();
                        gio::spawn_blocking(move || {
                            let _ = core_bg.remember_diagram(vault_bg, note_bg, ordinal, collapsed);
                        });
                    }),
                    on_scene_updated: Rc::new(|_, _| {}),
                    on_open_link: Rc::new(move |target, heading| {
                        let res = handle.resolve_link(src_for_links.clone(), target);
                        if let Some(path) = res.resolved_path {
                            (open_note)(path, heading);
                        }
                    }),
                    on_focus: Rc::new(move |ordinal| (focus_cb)(note_for_focus.clone(), ordinal)),
                    on_export: export_cb,
                };
                let diag_card = build_diagram_card(
                    target_note,
                    Arc::from(info.content.as_str()),
                    true,
                    diagram,
                    Arc::clone(&req.diagram_engine),
                    diag_callbacks,
                    EmbedRequest::content_width(req.width),
                );
                body_slot.append(diag_card.widget());
                refs_out.borrow_mut().diagrams.push(diag_card);
            } else {
                show_embed_message(
                    body_slot,
                    crate::i18n::tr(crate::i18n::Key::EmbedDiagramFailed),
                );
            }
        }
        "cycle" => show_embed_message(
            body_slot,
            &crate::i18n::fmt1(crate::i18n::Key::EmbedCycle, &info.display_title),
        ),
        "depth_exceeded" => show_embed_message(
            body_slot,
            &crate::i18n::fmt1(crate::i18n::Key::EmbedDepthExceeded, &info.display_title),
        ),
        "heading_missing" => {
            let h = info
                .heading
                .as_deref()
                .or(req.heading.as_deref())
                .unwrap_or("");
            show_embed_message(
                body_slot,
                &crate::i18n::fmt1(crate::i18n::Key::EmbedHeadingMissing, h),
            );
        }
        "ambiguous" => {
            let list: String = info
                .candidates
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            show_embed_message(
                body_slot,
                &crate::i18n::fmt2(crate::i18n::Key::EmbedAmbiguous, &req.target, list),
            );
        }
        "broken" => show_embed_message(
            body_slot,
            &crate::i18n::fmt1(crate::i18n::Key::EmbedBroken, &req.target),
        ),
        other => show_embed_message(
            body_slot,
            &crate::i18n::fmt1(crate::i18n::Key::EmbedUnavailable, other),
        ),
    }
}

fn show_embed_message(slot: &gtk4::Box, text: &str) {
    let label = gtk4::Label::new(Some(text));
    label.add_css_class("dim-label");
    label.set_halign(gtk4::Align::Start);
    label.set_wrap(true);
    slot.append(&label);
}
