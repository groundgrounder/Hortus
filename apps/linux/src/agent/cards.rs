// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 原生 Agent 对话消息与过程组件：无外框助手富正文、柔和用户气泡、极简细线小字思考与工具披露行、
//! 多步骤过程折叠组（`TraceGroup`），以及决断后即时收起按钮行的权限审批组件。

use crate::i18n::{Key, fmt1, fmt2, tr};
use crate::knowledge::widgets::clear_box;
use crate::platform::style::ThemeContext;
use crate::reading::InlineMarkdownSurface;
use gtk4::prelude::*;
use hortus_agent::{
    ApprovalDecision, ApprovalDisposition, ApprovalId, ApprovalOptionKind, ApprovalRequest,
    ModelId, ToolUpdate, TurnStatus, TurnUsage,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type CopiedCallbackSlot = Rc<RefCell<Option<Rc<dyn Fn()>>>>;
type InsertCallbackSlot = Rc<RefCell<Option<Rc<dyn Fn(String)>>>>;
type DecideCallbackSlot = Rc<RefCell<Option<Rc<dyn Fn(ApprovalId, ApprovalDecision)>>>>;

/// 用户消息卡片（顶部可选展示紧凑上下文徽标，正文本体仅呈现用户输入而不倾倒提示词模板）。
#[derive(Clone)]
pub struct UserMessageCard {
    root: gtk4::Box,
    body_label: gtk4::Label,
    context_badges: Vec<String>,
}

impl UserMessageCard {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(text: &str) -> Self {
        Self::new_with_context(text, &[])
    }

    pub fn new_with_context(text: &str, context_badges: &[String]) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        root.add_css_class("hortus-agent-user-card");
        root.set_hexpand(true);

        if !context_badges.is_empty() {
            let badges_flow = gtk4::FlowBox::new();
            badges_flow.add_css_class("hortus-agent-user-context-row");
            badges_flow.set_selection_mode(gtk4::SelectionMode::None);
            badges_flow.set_activate_on_single_click(false);
            badges_flow.set_homogeneous(false);
            badges_flow.set_min_children_per_line(1);
            badges_flow.set_max_children_per_line(6);
            badges_flow.set_column_spacing(4);
            badges_flow.set_row_spacing(4);
            badges_flow.set_hexpand(true);
            for (idx, badge) in context_badges.iter().enumerate() {
                let lbl = gtk4::Label::new(Some(badge));
                lbl.add_css_class("hortus-agent-user-context-badge");
                lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                lbl.set_max_width_chars(20);
                lbl.set_tooltip_text(Some(badge));
                badges_flow.append(&lbl);
                if let Some(child) = badges_flow.child_at_index(idx as i32) {
                    child.set_focusable(false);
                }
            }
            root.append(&badges_flow);
        }

        let body_label = gtk4::Label::new(Some(text));
        body_label.set_xalign(0.0);
        body_label.set_wrap(true);
        body_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        body_label.set_selectable(true);
        body_label.set_hexpand(true);
        root.append(&body_label);

        Self {
            root,
            body_label,
            context_badges: context_badges.to_vec(),
        }
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn text(&self) -> String {
        self.body_label.text().to_string()
    }

    pub fn context_badges(&self) -> &[String] {
        &self.context_badges
    }
}

/// 助手回复卡片。
///
/// 流式输出阶段使用轻量只读 `TextView` 增量追加；轮次收敛后后台纯内存准备
/// `InlineMarkdownSurface` 并原位原子替换 `body_container` 子节点，同时保留完整 `raw_text`
/// 供复制与插入光标处使用。
#[derive(Clone)]
pub struct AssistantMessageCard {
    root: gtk4::Box,
    body_container: gtk4::Box,
    buffer: gtk4::TextBuffer,
    raw_text: Rc<RefCell<String>>,
    meta_label: gtk4::Label,
    #[cfg_attr(not(test), allow(dead_code))]
    insert_btn: gtk4::Button,
    on_copied: CopiedCallbackSlot,
    on_insert: InsertCallbackSlot,
    rendered_surface: Rc<RefCell<Option<InlineMarkdownSurface>>>,
    render_gen: Rc<Cell<u64>>,
    mounted_gen: Rc<Cell<u64>>,
    rendered_dark: Rc<Cell<Option<bool>>>,
    rendered_font_size: Rc<Cell<Option<f64>>>,
}

impl AssistantMessageCard {
    pub fn new(on_copied: Rc<dyn Fn()>, on_insert: Rc<dyn Fn(String)>) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        root.add_css_class("hortus-agent-assistant-card");
        root.set_hexpand(true);

        let body_container = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        body_container.set_hexpand(true);

        let text_view = gtk4::TextView::new();
        text_view.set_editable(false);
        text_view.set_cursor_visible(false);
        text_view.set_wrap_mode(gtk4::WrapMode::WordChar);
        text_view.set_hexpand(true);
        text_view.add_css_class("hortus-agent-assistant-text");
        // 用户级 `.view` 底色优先级高于应用 CSS，统一退掉 `.view` 并改用 `.inline` 透明文本类。
        text_view.remove_css_class("view");
        text_view.add_css_class("inline");
        let buffer = text_view.buffer();
        body_container.append(&text_view);

        let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        footer.add_css_class("hortus-agent-card-footer");
        footer.set_hexpand(true);

        let meta_label = gtk4::Label::new(None);
        meta_label.add_css_class("caption");
        meta_label.add_css_class("dim-label");
        meta_label.set_xalign(0.0);
        meta_label.set_valign(gtk4::Align::Center);
        meta_label.set_hexpand(true);
        meta_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let insert_btn = gtk4::Button::builder()
            .icon_name("insert-text-symbolic")
            .tooltip_text(tr(Key::AgentCardInsertAtCursorTooltip))
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::Center)
            .build();
        insert_btn.add_css_class("flat");
        insert_btn.add_css_class("hortus-agent-card-action-btn");

        let copy_btn = gtk4::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text(tr(Key::AgentCardCopyReplyTooltip))
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::Center)
            .build();
        copy_btn.add_css_class("flat");
        copy_btn.add_css_class("hortus-agent-card-action-btn");

        let raw_text = Rc::new(RefCell::new(String::new()));
        let on_copied_slot: CopiedCallbackSlot = Rc::new(RefCell::new(Some(on_copied)));
        let on_insert_slot: InsertCallbackSlot = Rc::new(RefCell::new(Some(on_insert)));
        {
            let raw_copy = Rc::clone(&raw_text);
            let cb_copy = Rc::clone(&on_copied_slot);
            copy_btn.connect_clicked(move |btn| {
                let text = raw_copy.borrow().clone();
                btn.display().clipboard().set_text(&text);
                let cb = cb_copy.borrow().clone();
                if let Some(cb) = cb {
                    cb();
                }
            });
        }
        {
            let raw_ins = Rc::clone(&raw_text);
            let cb_ins = Rc::clone(&on_insert_slot);
            insert_btn.connect_clicked(move |_| {
                let text = raw_ins.borrow().clone();
                let cb = cb_ins.borrow().clone();
                if let Some(cb) = cb {
                    cb(text);
                }
            });
        }

        footer.append(&meta_label);
        footer.append(&insert_btn);
        footer.append(&copy_btn);

        root.append(&body_container);
        root.append(&footer);

        Self {
            root,
            body_container,
            buffer,
            raw_text,
            meta_label,
            insert_btn,
            on_copied: on_copied_slot,
            on_insert: on_insert_slot,
            rendered_surface: Rc::new(RefCell::new(None)),
            render_gen: Rc::new(Cell::new(0)),
            mounted_gen: Rc::default(),
            rendered_dark: Rc::new(Cell::new(None)),
            rendered_font_size: Rc::new(Cell::new(None)),
        }
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.root
    }

    #[cfg(test)]
    pub fn body_container(&self) -> &gtk4::Box {
        &self.body_container
    }

    pub fn raw_text(&self) -> String {
        self.raw_text.borrow().clone()
    }

    pub fn next_render_generation(&self) -> u64 {
        let next = self.render_gen.get().wrapping_add(1);
        self.render_gen.set(next);
        next
    }

    pub fn render_pending(&self) -> bool {
        self.render_gen.get() != self.mounted_gen.get()
    }

    pub fn current_render_generation(&self) -> u64 {
        self.render_gen.get()
    }

    pub fn is_rich_rendered(&self) -> bool {
        self.rendered_surface.borrow().is_some()
    }

    pub fn mount_rendered_surface(
        &self,
        surface: InlineMarkdownSurface,
        dark: bool,
        font_size: f64,
    ) {
        if let Some(old) = self.rendered_surface.borrow_mut().take() {
            old.teardown();
        }
        clear_box(&self.body_container);
        self.body_container.append(surface.root());
        self.body_container.queue_resize();
        self.root.queue_resize();
        *self.rendered_surface.borrow_mut() = Some(surface);
        self.mounted_gen.set(self.render_gen.get());
        self.rendered_dark.set(Some(dark));
        self.rendered_font_size.set(Some(font_size));
    }

    /// 原位热同步富渲染内容配色；若包含 Mermaid 图表且浅/深外观发生变化，返回 `true` 提示后台重绘图表。
    pub fn apply_theme(&self, ctx: ThemeContext) -> bool {
        let surface = self.rendered_surface.borrow().clone();
        let Some(surface) = surface else {
            return false;
        };
        surface.apply_theme(ctx);
        let dark_changed = self.rendered_dark.get() != Some(ctx.is_dark);
        if surface.has_diagrams() && dark_changed {
            true
        } else {
            self.rendered_dark.set(Some(ctx.is_dark));
            false
        }
    }

    pub fn apply_code_font(&self, family: &str) {
        if let Some(surface) = self.rendered_surface.borrow().clone() {
            surface.apply_code_font(family);
        }
    }

    pub fn relayout_to_width(&self, avail_w: f64) {
        if let Some(surface) = self.rendered_surface.borrow().clone() {
            surface.relayout_to_width(avail_w);
        }
    }

    pub fn append_delta(&self, delta: &str) {
        if delta.is_empty() {
            return;
        }
        self.raw_text.borrow_mut().push_str(delta);
        let mut end = self.buffer.end_iter();
        self.buffer.insert(&mut end, delta);
    }

    pub fn set_turn_meta(&self, meta: &str) {
        let trimmed = meta.trim();
        self.meta_label.set_text(trimmed);
    }

    pub fn clear_callbacks(&self) {
        self.render_gen.set(self.render_gen.get().wrapping_add(1));
        self.on_copied.borrow_mut().take();
        self.on_insert.borrow_mut().take();
        if let Some(surface) = self.rendered_surface.borrow_mut().take() {
            surface.teardown();
        }
        clear_box(&self.body_container);
    }

    #[cfg(test)]
    pub fn trigger_insert(&self) {
        self.insert_btn.emit_clicked();
    }

    #[cfg(test)]
    pub fn insert_button(&self) -> &gtk4::Button {
        &self.insert_btn
    }

    #[cfg(test)]
    pub fn rendered_surface(&self) -> Option<InlineMarkdownSurface> {
        self.rendered_surface.borrow().clone()
    }

    pub fn meta_text(&self) -> String {
        self.meta_label.text().to_string()
    }
}

/// 思考过程极简细线披露行：无卡片外框、默认折叠，点开后在极细左引导线内展开限高小字正文。
#[derive(Clone)]
pub struct ThoughtCard {
    root: gtk4::Box,
    #[cfg_attr(not(test), allow(dead_code))]
    expander: gtk4::Expander,
    buffer: gtk4::TextBuffer,
}

impl ThoughtCard {
    pub fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("hortus-agent-trace-row");
        root.add_css_class("hortus-agent-thought-row");
        root.set_hexpand(true);

        let title_label = gtk4::Label::new(Some(tr(Key::AgentCardThinkingTitle)));
        title_label.add_css_class("hortus-agent-trace-title");
        title_label.set_xalign(0.0);
        title_label.set_hexpand(true);
        title_label.set_single_line_mode(true);
        title_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let expander = gtk4::Expander::builder()
            .expanded(false)
            .hexpand(true)
            .build();
        expander.add_css_class("hortus-agent-trace-expander");
        expander.set_label_widget(Some(&title_label));

        let text_view = gtk4::TextView::new();
        text_view.set_editable(false);
        text_view.set_cursor_visible(false);
        text_view.set_wrap_mode(gtk4::WrapMode::WordChar);
        text_view.set_hexpand(true);
        text_view.add_css_class("hortus-agent-thought-text");
        text_view.remove_css_class("view");
        text_view.add_css_class("inline");
        let buffer = text_view.buffer();

        let thought_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .max_content_height(200)
            .propagate_natural_height(true)
            .child(&text_view)
            .build();
        thought_scroll.add_css_class("hortus-agent-trace-body");

        expander.set_child(Some(&thought_scroll));
        root.append(&expander);

        Self {
            root,
            expander,
            buffer,
        }
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn append_delta(&self, delta: &str) {
        if delta.is_empty() {
            return;
        }
        let mut end = self.buffer.end_iter();
        self.buffer.insert(&mut end, delta);
    }

    #[cfg(test)]
    pub fn is_expanded(&self) -> bool {
        self.expander.is_expanded()
    }

    #[cfg(test)]
    pub fn set_expanded(&self, expanded: bool) {
        self.expander.set_expanded(expanded);
    }

    pub fn text(&self) -> String {
        let (start, end) = self.buffer.bounds();
        self.buffer.text(&start, &end, true).to_string()
    }
}

/// 工具调用极简细线披露行：无卡片外框、按 `(TurnId, ItemId)` 就地更新标题、克制单色状态与等宽输出。
#[derive(Clone)]
pub struct ToolCard {
    root: gtk4::Box,
    #[cfg_attr(not(test), allow(dead_code))]
    expander: gtk4::Expander,
    title_label: gtk4::Label,
    status_icon: gtk4::Image,
    status_label: gtk4::Label,
    raw_kind: Rc<RefCell<Option<String>>>,
    raw_status: Rc<RefCell<String>>,
    buffer: gtk4::TextBuffer,
    last_output: Rc<RefCell<String>>,
}

impl ToolCard {
    pub fn new(initial: &ToolUpdate) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("hortus-agent-trace-row");
        root.add_css_class("hortus-agent-tool-row");
        root.set_hexpand(true);

        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        header.set_hexpand(true);

        let title_label = gtk4::Label::new(Some(tr(Key::AgentCardToolFallbackTitle)));
        title_label.add_css_class("hortus-agent-trace-title");
        title_label.set_xalign(0.0);
        title_label.set_hexpand(true);
        title_label.set_single_line_mode(true);
        title_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let status_icon = gtk4::Image::new();
        status_icon.set_pixel_size(13);
        status_icon.set_valign(gtk4::Align::Center);
        status_icon.add_css_class("hortus-agent-trace-status");
        status_icon.set_visible(false);

        let status_label = gtk4::Label::new(None);
        status_label.add_css_class("hortus-agent-trace-status");
        status_label.set_single_line_mode(true);
        status_label.set_visible(false);

        header.append(&title_label);
        header.append(&status_icon);
        header.append(&status_label);

        let expander = gtk4::Expander::builder()
            .expanded(false)
            .hexpand(true)
            .build();
        expander.add_css_class("hortus-agent-trace-expander");
        expander.set_label_widget(Some(&header));

        let text_view = gtk4::TextView::new();
        text_view.set_editable(false);
        text_view.set_cursor_visible(false);
        text_view.set_wrap_mode(gtk4::WrapMode::WordChar);
        text_view.set_hexpand(true);
        text_view.add_css_class("hortus-agent-tool-output");
        text_view.remove_css_class("view");
        text_view.add_css_class("inline");
        let buffer = text_view.buffer();
        // 大体积工具返回限高滚动，保持在细左引导线内不撑爆对话流高度。
        let output_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .max_content_height(200)
            .propagate_natural_height(true)
            .child(&text_view)
            .build();
        output_scroll.add_css_class("hortus-agent-trace-body");
        expander.set_child(Some(&output_scroll));
        root.append(&expander);

        let card = Self {
            root,
            expander,
            title_label,
            status_icon,
            status_label,
            raw_kind: Rc::new(RefCell::new(None)),
            raw_status: Rc::new(RefCell::new(String::new())),
            buffer,
            last_output: Rc::new(RefCell::new(String::new())),
        };
        card.apply_update(initial);
        card
    }

    /// 从本地持久化或历史回放恢复工具步骤行（含标题、状态与限高输出正文）。
    pub fn new_from_transcript(
        title: &str,
        tool_kind: Option<String>,
        status: Option<String>,
        output: &str,
    ) -> Self {
        let update = ToolUpdate {
            turn: hortus_agent::TurnId(0),
            item: hortus_agent::ItemId(0),
            kind: tool_kind,
            title: Some(title.to_string()),
            status,
            content: Vec::new(),
            structured_content: Vec::new(),
        };
        let card = Self::new(&update);
        if !output.trim().is_empty() {
            *card.last_output.borrow_mut() = output.to_string();
            card.buffer.set_text(output);
        }
        card
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn current_title(&self) -> String {
        self.title_label.text().to_string()
    }

    #[cfg(test)]
    pub(crate) fn status_label_text(&self) -> String {
        self.status_label.text().to_string()
    }

    #[cfg(test)]
    pub(crate) fn has_visible_status_icon(&self) -> bool {
        self.status_icon.is_visible() && self.status_icon.icon_name().is_some()
    }

    pub fn apply_update(&self, update: &ToolUpdate) {
        if let Some(kind) = update
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            *self.raw_kind.borrow_mut() = Some(kind.to_string());
        }
        if let Some(title) = update
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.title_label.set_text(title);
            self.title_label.set_tooltip_text(Some(title));
        }
        if let Some(status) = update
            .status
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            *self.raw_status.borrow_mut() = status.to_string();
            let tone = classify_tool_status_tone(status);
            for cls in [
                "hortus-agent-trace-status-running",
                "hortus-agent-trace-status-done",
                "hortus-agent-trace-status-err",
            ] {
                self.status_icon.remove_css_class(cls);
                self.status_label.remove_css_class(cls);
            }
            match tone {
                TraceStatusTone::Running => {
                    self.status_label.set_visible(false);
                    self.status_icon
                        .set_icon_name(Some("content-loading-symbolic"));
                    self.status_icon
                        .add_css_class("hortus-agent-trace-status-running");
                    self.status_icon.set_tooltip_text(Some(status));
                    self.status_icon
                        .update_property(&[gtk4::accessible::Property::Label(status)]);
                    self.status_icon.set_visible(true);
                }
                TraceStatusTone::Done => {
                    let done = matches!(
                        status.to_ascii_lowercase().as_str(),
                        "done" | "completed" | "complete" | "success" | "succeeded" | "ok"
                    );
                    if done {
                        self.status_label.set_visible(false);
                        self.status_icon.set_icon_name(Some("emblem-ok-symbolic"));
                        self.status_icon
                            .add_css_class("hortus-agent-trace-status-done");
                        self.status_icon.set_tooltip_text(Some(status));
                        self.status_icon
                            .update_property(&[gtk4::accessible::Property::Label(status)]);
                        self.status_icon.set_visible(true);
                    } else {
                        self.status_icon.set_visible(false);
                        self.status_label.set_text(status);
                        self.status_label
                            .add_css_class("hortus-agent-trace-status-done");
                        self.status_label.set_tooltip_text(Some(status));
                        self.status_label.set_visible(true);
                    }
                }
                TraceStatusTone::Error => {
                    self.status_icon.set_visible(false);
                    self.status_label
                        .set_text(tool_error_key(status).map(tr).unwrap_or(status));
                    self.status_label
                        .add_css_class("hortus-agent-trace-status-err");
                    self.status_label.set_tooltip_text(Some(status));
                    self.status_label.set_visible(true);
                }
            }
        }
        if !update.content.is_empty() || !update.structured_content.is_empty() {
            let mut seen = std::collections::HashSet::new();
            let mut chunks = Vec::new();
            for text in update
                .content
                .iter()
                .cloned()
                .chain(format_structured_content(&update.structured_content))
            {
                if !text.trim().is_empty() && seen.insert(text.clone()) {
                    chunks.push(text);
                }
            }
            let formatted = chunks.join("\n");
            let mut current = self.last_output.borrow_mut();
            if !formatted.is_empty() && *current != formatted {
                if let Some(suffix) = formatted.strip_prefix(current.as_str())
                    && !current.is_empty()
                {
                    let mut end = self.buffer.end_iter();
                    self.buffer.insert(&mut end, suffix);
                } else {
                    self.buffer.set_text(&formatted);
                }
                *current = formatted;
            }
        }
    }

    #[cfg(test)]
    pub fn is_expanded(&self) -> bool {
        self.expander.is_expanded()
    }

    #[cfg(test)]
    pub fn set_expanded(&self, expanded: bool) {
        self.expander.set_expanded(expanded);
    }

    pub fn title(&self) -> String {
        self.title_label.text().to_string()
    }

    pub fn tool_kind(&self) -> Option<String> {
        self.raw_kind.borrow().clone()
    }

    pub fn status(&self) -> String {
        self.raw_status.borrow().clone()
    }

    pub fn output_text(&self) -> String {
        let (start, end) = self.buffer.bounds();
        self.buffer.text(&start, &end, true).to_string()
    }
}

/// 连续过程步骤的轻量折叠组（无卡片外框）：
/// - 单条过程直接裸露单行披露项；
/// - 连续 >= 2 条过程自动归组并展示实时进度摘要，待后续正文输出或轮次结束时默认收拢为单行小字摘要。
#[derive(Clone)]
pub struct TraceGroup {
    root: gtk4::Box,
    header_btn: gtk4::Button,
    chevron: gtk4::Image,
    summary_label: gtk4::Label,
    revealer: gtk4::Revealer,
    items_box: gtk4::Box,
    item_count: Rc<Cell<usize>>,
    latest_title: Rc<RefCell<Option<String>>>,
    finalized: Rc<Cell<bool>>,
    user_toggled: Rc<Cell<bool>>,
}

impl TraceGroup {
    pub fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("hortus-agent-trace-group");
        root.set_hexpand(true);

        let header_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        header_row.set_hexpand(true);
        let chevron = gtk4::Image::from_icon_name("pan-down-symbolic");
        chevron.set_pixel_size(12);
        chevron.add_css_class("hortus-agent-trace-chevron");

        let summary_label = gtk4::Label::new(None);
        summary_label.set_xalign(0.0);
        summary_label.set_hexpand(true);
        summary_label.set_single_line_mode(true);
        summary_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        header_row.append(&chevron);
        header_row.append(&summary_label);

        let header_btn = gtk4::Button::new();
        header_btn.add_css_class("flat");
        header_btn.add_css_class("hortus-agent-trace-group-toggle");
        header_btn.set_hexpand(true);
        header_btn.set_child(Some(&header_row));
        header_btn.set_visible(false);

        let items_box = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
        items_box.set_hexpand(true);

        let revealer = gtk4::Revealer::new();
        revealer.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
        revealer.set_transition_duration(140);
        revealer.set_reveal_child(true);
        revealer.set_child(Some(&items_box));

        root.append(&header_btn);
        root.append(&revealer);

        let item_count = Rc::new(Cell::new(0));
        let latest_title = Rc::new(RefCell::new(None));
        let finalized = Rc::new(Cell::new(false));
        let user_toggled = Rc::new(Cell::new(false));

        {
            let weak_rev = revealer.downgrade();
            let weak_chev = chevron.downgrade();
            let toggled = Rc::clone(&user_toggled);
            header_btn.connect_clicked(move |_| {
                toggled.set(true);
                if let Some(rev) = weak_rev.upgrade() {
                    let next = !rev.reveals_child();
                    rev.set_reveal_child(next);
                    if let Some(chev) = weak_chev.upgrade() {
                        chev.set_icon_name(Some(if next {
                            "pan-down-symbolic"
                        } else {
                            "pan-end-symbolic"
                        }));
                    }
                }
            });
        }

        Self {
            root,
            header_btn,
            chevron,
            summary_label,
            revealer,
            items_box,
            item_count,
            latest_title,
            finalized,
            user_toggled,
        }
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn append_item(&self, widget: &gtk4::Widget, live_title: Option<&str>) {
        self.items_box.append(widget);
        let count = self.item_count.get() + 1;
        self.item_count.set(count);
        if let Some(t) = live_title.map(str::trim).filter(|s| !s.is_empty()) {
            *self.latest_title.borrow_mut() = Some(t.to_string());
        }
        if count >= 2 {
            self.header_btn.set_visible(true);
            self.items_box.add_css_class("hortus-agent-trace-body");
            self.sync_summary();
            self.sync_chevron();
        }
    }

    pub fn update_live_title(&self, title: &str) {
        let trimmed = title.trim();
        if !trimmed.is_empty() {
            *self.latest_title.borrow_mut() = Some(trimmed.to_string());
        }
        if !self.finalized.get() && self.item_count.get() >= 2 {
            self.sync_summary();
        }
    }

    pub fn finalize(&self) {
        self.finalized.set(true);
        if self.item_count.get() >= 2 {
            self.sync_summary();
            if !self.user_toggled.get() {
                self.revealer.set_reveal_child(false);
                self.sync_chevron();
            }
        }
    }

    fn sync_summary(&self) {
        let count = self.item_count.get();
        if self.finalized.get() {
            self.summary_label
                .set_text(&fmt1(Key::AgentTraceCompletedSteps, count));
        } else if let Some(ref title) = *self.latest_title.borrow() {
            self.summary_label
                .set_text(&fmt1(Key::AgentTraceRunningStep, title));
        } else {
            self.summary_label
                .set_text(&fmt1(Key::AgentTraceWorkingSteps, count));
        }
    }

    fn sync_chevron(&self) {
        self.chevron
            .set_icon_name(Some(if self.revealer.reveals_child() {
                "pan-down-symbolic"
            } else {
                "pan-end-symbolic"
            }));
    }

    #[cfg(test)]
    pub fn item_count(&self) -> usize {
        self.item_count.get()
    }

    #[cfg(test)]
    pub fn is_grouped(&self) -> bool {
        self.header_btn.is_visible()
    }

    #[cfg(test)]
    pub fn is_expanded(&self) -> bool {
        self.revealer.reveals_child()
    }

    #[cfg(all(test, feature = "automation"))]
    pub fn set_expanded(&self, expanded: bool) {
        self.user_toggled.set(true);
        self.revealer.set_reveal_child(expanded);
        self.sync_chevron();
    }

    #[cfg(test)]
    pub fn trigger_toggle(&self) {
        self.header_btn.emit_clicked();
    }

    #[cfg(test)]
    pub fn summary_text(&self) -> String {
        self.summary_label.text().to_string()
    }
}

/// 权限审批行：待确认态采用与思考/工具过程一致的无卡片左侧细引导线、等宽命令小字
/// 与单行极简动作条（左 `✓`/`×` 图标按钮 + 右按需 `Always allow` 扁平小字）；
/// 点击后立即禁用，并在收到终态事件后立刻隐藏动作条、移除左细线并坍缩为单行状态记录。
#[derive(Clone)]
pub struct ApprovalCard {
    root: gtk4::Box,
    title_label: gtk4::Label,
    status_icon: gtk4::Image,
    status_label: gtk4::Label,
    actions_row: gtk4::Box,
    buttons: Rc<Vec<gtk4::Button>>,
    submitted_or_resolved: Rc<Cell<bool>>,
    disposition: Rc<Cell<Option<ApprovalDisposition>>>,
    on_decide: DecideCallbackSlot,
}

impl ApprovalCard {
    pub fn new(
        request: &ApprovalRequest,
        on_decide: Rc<dyn Fn(ApprovalId, ApprovalDecision)>,
    ) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        root.add_css_class("hortus-agent-approval-card");
        root.set_hexpand(true);

        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        header.set_hexpand(true);
        let title_text = request
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tr(Key::AgentCardApprovalTitle));
        let title_label = gtk4::Label::new(Some(title_text));
        title_label.add_css_class("hortus-agent-approval-command");
        title_label.set_xalign(0.0);
        title_label.set_hexpand(true);
        title_label.set_wrap(true);
        title_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        title_label.set_tooltip_text(Some(title_text));

        // 待确认态隐藏 Pending 标签，仅在决断收口后展现终态图标与小字。
        let status_icon = gtk4::Image::new();
        status_icon.set_pixel_size(13);
        status_icon.set_valign(gtk4::Align::Center);
        status_icon.set_visible(false);

        let status_label = gtk4::Label::new(Some(tr(Key::AgentCardApprovalPending)));
        status_label.set_single_line_mode(true);
        status_label.set_valign(gtk4::Align::Center);
        status_label.set_visible(false);

        header.append(&title_label);
        header.append(&status_icon);
        header.append(&status_label);
        root.append(&header);

        let actions_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        actions_row.add_css_class("hortus-agent-approval-actions");
        actions_row.set_margin_top(2);
        actions_row.set_hexpand(true);

        let submitted_or_resolved = Rc::new(Cell::new(false));
        let disposition = Rc::new(Cell::new(None));
        let on_decide_slot: DecideCallbackSlot = Rc::new(RefCell::new(Some(on_decide)));

        struct OptionSpec {
            kind: ApprovalOptionKind,
            label: String,
            decision: ApprovalDecision,
        }

        // 空选项请求回退到三枚本地化标准语义选项（左 ✓/× + 右 Always Allow）。
        let mut specs: Vec<OptionSpec> = if request.options.is_empty() {
            vec![
                OptionSpec {
                    kind: ApprovalOptionKind::AllowOnce,
                    label: tr(Key::AgentCardApprovalAllowOnce).to_string(),
                    decision: ApprovalDecision::AllowOnce,
                },
                OptionSpec {
                    kind: ApprovalOptionKind::AllowAlways,
                    label: tr(Key::AgentCardApprovalAllowAlways).to_string(),
                    decision: ApprovalDecision::AllowAlways,
                },
                OptionSpec {
                    kind: ApprovalOptionKind::RejectOnce,
                    label: tr(Key::AgentCardApprovalDeny).to_string(),
                    decision: ApprovalDecision::Deny,
                },
            ]
        } else {
            request
                .options
                .iter()
                .enumerate()
                .map(|(idx, opt)| OptionSpec {
                    kind: opt.kind,
                    label: opt.label.clone(),
                    decision: ApprovalDecision::Select(idx),
                })
                .collect()
        };

        if !specs.iter().any(|s| {
            matches!(
                s.kind,
                ApprovalOptionKind::RejectOnce | ApprovalOptionKind::RejectAlways
            )
        }) {
            specs.push(OptionSpec {
                kind: ApprovalOptionKind::RejectOnce,
                label: tr(Key::AgentCardApprovalDeny).into(),
                decision: ApprovalDecision::Deny,
            });
        }
        let allow_idx = specs
            .iter()
            .position(|s| s.kind == ApprovalOptionKind::AllowOnce);
        let deny_idx = specs
            .iter()
            .position(|spec| spec.kind == ApprovalOptionKind::RejectOnce)
            .or_else(|| {
                specs
                    .iter()
                    .position(|spec| spec.kind == ApprovalOptionKind::RejectAlways)
            });
        let always_idx = specs
            .iter()
            .enumerate()
            .find(|(idx, spec)| {
                spec.kind == ApprovalOptionKind::AllowAlways && Some(*idx) != allow_idx
            })
            .map(|(idx, _)| idx);

        let mut built_buttons = Vec::with_capacity(specs.len());
        for (idx, spec) in specs.iter().enumerate() {
            let btn = if Some(idx) == allow_idx {
                let tooltip = if spec.label.trim().is_empty() {
                    tr(Key::AgentCardApprovalAllowOnce)
                } else {
                    spec.label.as_str()
                };
                let b = gtk4::Button::builder()
                    .icon_name("object-select-symbolic")
                    .tooltip_text(tooltip)
                    .valign(gtk4::Align::Center)
                    .build();
                b.add_css_class("flat");
                b.add_css_class("hortus-agent-approval-icon-btn");
                b.add_css_class("hortus-agent-approval-allow-btn");
                b
            } else if Some(idx) == deny_idx {
                let tooltip = if spec.label.trim().is_empty() {
                    tr(Key::AgentCardApprovalDeny)
                } else {
                    spec.label.as_str()
                };
                let b = gtk4::Button::builder()
                    .icon_name("window-close-symbolic")
                    .tooltip_text(tooltip)
                    .valign(gtk4::Align::Center)
                    .build();
                b.add_css_class("flat");
                b.add_css_class("hortus-agent-approval-icon-btn");
                b.add_css_class("hortus-agent-approval-deny-btn");
                b
            } else if Some(idx) == always_idx {
                let text = if allow_idx.is_none() || spec.label.trim().is_empty() {
                    tr(Key::AgentCardApprovalAllowAlways)
                } else {
                    spec.label.as_str()
                };
                let lbl = gtk4::Label::new(Some(text));
                lbl.set_single_line_mode(true);
                lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                let b = gtk4::Button::builder()
                    .tooltip_text(text)
                    .valign(gtk4::Align::Center)
                    .build();
                b.set_child(Some(&lbl));
                b.add_css_class("flat");
                b.add_css_class("hortus-agent-approval-always-btn");
                b
            } else {
                // 低频选项（如 RejectAlways）仅在内部索引向量留槽兼容契约，不挂载到可见动作条。
                gtk4::Button::with_label(&spec.label)
            };
            built_buttons.push(btn);
        }

        if let Some(idx) = allow_idx {
            actions_row.append(&built_buttons[idx]);
        }
        if let Some(idx) = deny_idx {
            actions_row.append(&built_buttons[idx]);
        }
        if let Some(idx) = always_idx {
            let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            spacer.set_hexpand(true);
            actions_row.append(&spacer);
            actions_row.append(&built_buttons[idx]);
        }

        let weak_buttons: Rc<Vec<gtk4::glib::WeakRef<gtk4::Button>>> = Rc::new(
            built_buttons
                .iter()
                .map(|b| {
                    let w = gtk4::glib::WeakRef::new();
                    w.set(Some(b));
                    w
                })
                .collect(),
        );

        let approval_id = request.id;
        for (idx, btn) in built_buttons.iter().enumerate() {
            let flag = Rc::clone(&submitted_or_resolved);
            let all_btns = Rc::clone(&weak_buttons);
            let cb_slot = Rc::clone(&on_decide_slot);
            let decision = specs[idx].decision;
            btn.connect_clicked(move |_| {
                if flag.replace(true) {
                    return;
                }
                for weak_btn in all_btns.iter() {
                    if let Some(b) = weak_btn.upgrade() {
                        b.set_sensitive(false);
                    }
                }
                let cb = cb_slot.borrow().clone();
                if let Some(cb) = cb {
                    cb(approval_id, decision);
                }
            });
        }

        if allow_idx.is_some() || deny_idx.is_some() || always_idx.is_some() {
            root.append(&actions_row);
        }

        Self {
            root,
            title_label,
            status_icon,
            status_label,
            actions_row,
            buttons: Rc::new(built_buttons),
            submitted_or_resolved,
            disposition,
            on_decide: on_decide_slot,
        }
    }

    pub fn new_resolved_from_transcript(title: &str, disp: ApprovalDisposition) -> Self {
        let req = ApprovalRequest {
            id: ApprovalId(0),
            turn: hortus_agent::TurnId(0),
            item: Some(hortus_agent::ItemId(0)),
            title: Some(title.to_string()),
            options: Vec::new(),
        };
        let card = Self::new(&req, Rc::new(|_, _| {}));
        card.mark_resolved(disp);
        card
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn title_text(&self) -> String {
        self.title_label.text().to_string()
    }

    pub fn disposition_value(&self) -> Option<ApprovalDisposition> {
        self.disposition.get()
    }

    pub fn unlock_decision(&self) {
        if self.is_resolved() {
            return;
        }
        self.submitted_or_resolved.set(false);
        for btn in self.buttons.iter() {
            btn.set_sensitive(true);
        }
    }

    pub fn mark_resolved(&self, disp: ApprovalDisposition) {
        self.submitted_or_resolved.set(true);
        self.disposition.set(Some(disp));
        for btn in self.buttons.iter() {
            btn.set_sensitive(false);
        }
        // 决断后立即隐藏动作条、移除待确认左细线，恢复终态小字并坍缩为单行状态记录。
        self.actions_row.set_visible(false);
        self.root.remove_css_class("hortus-agent-approval-card");
        self.root.add_css_class("hortus-agent-approval-resolved");
        self.title_label
            .remove_css_class("hortus-agent-approval-command");
        self.title_label
            .add_css_class("hortus-agent-approval-resolved-title");
        self.title_label.set_wrap(false);
        self.title_label.set_single_line_mode(true);
        self.title_label
            .set_ellipsize(gtk4::pango::EllipsizeMode::End);

        for cls in [
            "hortus-agent-approval-status-done",
            "hortus-agent-approval-status-err",
            "hortus-agent-approval-status-muted",
        ] {
            self.status_icon.remove_css_class(cls);
            self.status_label.remove_css_class(cls);
        }
        let (icon_name, text, cls) = match disp {
            ApprovalDisposition::Allowed => (
                Some("emblem-ok-symbolic"),
                tr(Key::AgentCardApprovalAllowed),
                "hortus-agent-approval-status-done",
            ),
            ApprovalDisposition::Denied => (
                Some("process-stop-symbolic"),
                tr(Key::AgentCardApprovalDenied),
                "hortus-agent-approval-status-err",
            ),
            ApprovalDisposition::Cancelled => (
                None,
                tr(Key::AgentCardApprovalCancelled),
                "hortus-agent-approval-status-muted",
            ),
            ApprovalDisposition::Expired => (
                None,
                tr(Key::AgentCardApprovalExpired),
                "hortus-agent-approval-status-muted",
            ),
        };
        if let Some(name) = icon_name {
            self.status_icon.set_icon_name(Some(name));
            self.status_icon.add_css_class(cls);
            self.status_icon
                .update_property(&[gtk4::accessible::Property::Label(text)]);
            self.status_icon.set_visible(true);
        } else {
            self.status_icon.set_visible(false);
        }
        self.status_label.set_text(text);
        self.status_label.add_css_class(cls);
        self.status_label.set_valign(gtk4::Align::Center);
        self.status_label.set_visible(true);
        self.on_decide.borrow_mut().take();
    }

    pub fn is_resolved(&self) -> bool {
        self.disposition.get().is_some()
    }

    pub fn clear_callbacks(&self) {
        self.on_decide.borrow_mut().take();
    }

    #[cfg(test)]
    pub fn actions_visible(&self) -> bool {
        self.actions_row.is_visible()
    }

    #[cfg(test)]
    pub fn status_visible(&self) -> bool {
        self.status_label.is_visible()
    }

    #[cfg(test)]
    pub fn title_label(&self) -> &gtk4::Label {
        &self.title_label
    }

    #[cfg(test)]
    pub fn actions_row(&self) -> &gtk4::Box {
        &self.actions_row
    }

    #[cfg(test)]
    pub fn visible_action_buttons(&self) -> Vec<gtk4::Button> {
        let mut out = Vec::new();
        let mut child = self.actions_row.first_child();
        while let Some(c) = child {
            if c.is_visible()
                && let Ok(btn) = c.clone().downcast::<gtk4::Button>()
            {
                out.push(btn);
            }
            child = c.next_sibling();
        }
        out
    }

    #[cfg(test)]
    pub fn is_resolved_compact(&self) -> bool {
        !self.actions_row.is_visible()
            && !self.root.has_css_class("hortus-agent-approval-card")
            && self.root.has_css_class("hortus-agent-approval-resolved")
            && self.status_label.is_visible()
    }

    #[cfg(test)]
    pub fn button_labels(&self) -> Vec<String> {
        self.buttons
            .iter()
            .map(|b| {
                b.tooltip_text()
                    .or_else(|| b.label())
                    .map(|s| s.to_string())
                    .unwrap_or_default()
            })
            .collect()
    }

    #[cfg(test)]
    pub fn any_button_sensitive(&self) -> bool {
        self.buttons.iter().any(|b| b.is_sensitive())
    }

    #[cfg(test)]
    pub fn trigger_option(&self, index: usize) {
        if let Some(btn) = self.buttons.get(index) {
            btn.emit_clicked();
        }
    }

    #[cfg(test)]
    pub fn disposition(&self) -> Option<ApprovalDisposition> {
        self.disposition.get()
    }
}

/// 按引擎真实上报的模型与用量生成回复页脚元信息；未上报的字段绝不杜撰。
pub fn format_turn_meta(
    model: Option<&ModelId>,
    usage: Option<&TurnUsage>,
    status: TurnStatus,
    terminal_only: bool,
) -> String {
    let mut parts = Vec::new();
    match status {
        TurnStatus::Completed => {}
        TurnStatus::Cancelled => parts.push(tr(Key::AgentCardTurnCancelled).to_string()),
        TurnStatus::Failed if terminal_only => parts.push(tr(Key::AgentTerminalFailed).to_string()),
        TurnStatus::Failed => parts.push(tr(Key::AgentCardTurnFailed).to_string()),
    }
    if let Some(model) = model
        && !model.0.trim().is_empty()
    {
        parts.push(model.0.trim().to_string());
    }
    if let Some(usage) = usage {
        match (usage.input, usage.output) {
            (Some(inp), Some(out)) => {
                parts.push(fmt2(Key::AgentUsageInOut, inp, out));
            }
            _ => {
                if let Some(total) = usage.total {
                    parts.push(fmt1(Key::AgentUsageTotal, total));
                }
            }
        }
    }
    parts.join(" · ")
}

#[derive(Clone, Copy)]
enum TraceStatusTone {
    Running,
    Done,
    Error,
}

fn tool_error_key(status: &str) -> Option<Key> {
    let lower = status.to_ascii_lowercase();
    [
        (
            Key::AgentCardApprovalDenied,
            &["deny", "denied", "declined", "rejected"][..],
        ),
        (Key::AgentCardApprovalCancelled, &["cancel", "aborted"]),
        (
            Key::AgentToolTimedOut,
            &["timeout", "timed_out", "timed out"],
        ),
        (Key::AgentCardApprovalExpired, &["expired"]),
        (Key::AgentPanelStatusFailed, &["fail", "error"]),
    ]
    .into_iter()
    .find_map(|(key, terms)| terms.iter().any(|t| lower.contains(t)).then_some(key))
}

fn classify_tool_status_tone(status: &str) -> TraceStatusTone {
    let lower = status.to_ascii_lowercase();
    if tool_error_key(status).is_some() {
        TraceStatusTone::Error
    } else if lower.contains("run") || lower.contains("progress") || lower.contains("pend") {
        TraceStatusTone::Running
    } else {
        TraceStatusTone::Done
    }
}

fn format_structured_content(items: &[hortus_agent::StructuredContent]) -> Vec<String> {
    let mut parts = Vec::with_capacity(items.len());
    for item in items {
        let raw = item.0.trim();
        if raw.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
            if let Some(s) = val.as_str() {
                parts.push(s.to_string());
            } else if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                parts.push(pretty);
            } else {
                parts.push(raw.to_string());
            }
        } else {
            parts.push(raw.to_string());
        }
    }
    parts
}

#[cfg(test)]
#[path = "cards_tests.rs"]
mod tests;
