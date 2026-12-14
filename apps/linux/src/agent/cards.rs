// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 原生 Agent 对话消息卡片组件：用户消息、助手回复（预留 `L27b` `ReadingSurface` 替换容器）、
//! 默认折叠的思考过程、就地更新的工具调用卡片，以及按钮驱动的权限审批卡片。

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
    #[cfg_attr(not(test), allow(dead_code))]
    body_label: gtk4::Label,
    #[cfg_attr(not(test), allow(dead_code))]
    context_badges: Vec<String>,
}

impl UserMessageCard {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(text: &str) -> Self {
        Self::new_with_context(text, &[])
    }

    pub fn new_with_context(text: &str, context_badges: &[String]) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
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

    #[cfg(test)]
    pub fn text(&self) -> String {
        self.body_label.text().to_string()
    }

    #[cfg(test)]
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
        let buffer = text_view.buffer();
        body_container.append(&text_view);

        let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        footer.add_css_class("hortus-agent-card-footer");
        footer.set_hexpand(true);

        let meta_label = gtk4::Label::new(None);
        meta_label.add_css_class("caption");
        meta_label.add_css_class("dim-label");
        meta_label.set_xalign(0.0);
        meta_label.set_hexpand(true);
        meta_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        meta_label.set_visible(false);

        let insert_btn = gtk4::Button::builder()
            .icon_name("insert-text-symbolic")
            .tooltip_text(tr(Key::AgentCardInsertAtCursorTooltip))
            .halign(gtk4::Align::End)
            .build();
        insert_btn.add_css_class("flat");
        insert_btn.add_css_class("hortus-agent-card-action-btn");

        let copy_btn = gtk4::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text(tr(Key::AgentCardCopyReplyTooltip))
            .halign(gtk4::Align::End)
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
            rendered_dark: Rc::new(Cell::new(None)),
            rendered_font_size: Rc::new(Cell::new(None)),
        }
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.root
    }

    #[allow(dead_code)]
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
        *self.rendered_surface.borrow_mut() = Some(surface);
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
        self.meta_label.set_visible(!trimmed.is_empty());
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

    #[cfg(test)]
    pub fn meta_text(&self) -> String {
        self.meta_label.text().to_string()
    }
}

/// 思考过程折叠卡片：默认折叠，流式追加思考增量，展开后可查看与复制。
#[derive(Clone)]
pub struct ThoughtCard {
    root: gtk4::Box,
    buffer: gtk4::TextBuffer,
}

impl ThoughtCard {
    pub fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("hortus-agent-thought-card");
        root.set_hexpand(true);

        let expander = gtk4::Expander::builder()
            .label(tr(Key::AgentCardThinkingTitle))
            .expanded(false)
            .hexpand(true)
            .build();

        let text_view = gtk4::TextView::new();
        text_view.set_editable(false);
        text_view.set_cursor_visible(false);
        text_view.set_wrap_mode(gtk4::WrapMode::WordChar);
        text_view.set_hexpand(true);
        text_view.add_css_class("hortus-agent-thought-text");
        let buffer = text_view.buffer();
        expander.set_child(Some(&text_view));
        root.append(&expander);

        Self { root, buffer }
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
        self.root
            .first_child()
            .and_downcast::<gtk4::Expander>()
            .is_some_and(|e| e.is_expanded())
    }

    #[cfg(test)]
    pub fn set_expanded(&self, expanded: bool) {
        if let Some(expander) = self.root.first_child().and_downcast::<gtk4::Expander>() {
            expander.set_expanded(expanded);
        }
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        let (start, end) = self.buffer.bounds();
        self.buffer.text(&start, &end, true).to_string()
    }
}

/// 工具调用卡片：按 `(TurnId, ItemId)` 就地更新标题、类别、状态徽章与结构化结果。
#[derive(Clone)]
pub struct ToolCard {
    root: gtk4::Box,
    title_label: gtk4::Label,
    kind_label: gtk4::Label,
    status_badge: gtk4::Label,
    buffer: gtk4::TextBuffer,
    last_output: Rc<RefCell<String>>,
}

impl ToolCard {
    pub fn new(initial: &ToolUpdate) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("hortus-agent-tool-card");
        root.set_hexpand(true);

        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        header.set_hexpand(true);

        let title_label = gtk4::Label::new(Some(tr(Key::AgentCardToolFallbackTitle)));
        title_label.set_xalign(0.0);
        title_label.set_hexpand(true);
        title_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let kind_label = gtk4::Label::new(None);
        kind_label.add_css_class("caption");
        kind_label.add_css_class("dim-label");
        kind_label.set_visible(false);

        let status_badge = gtk4::Label::new(None);
        status_badge.add_css_class("hortus-agent-badge-muted");
        status_badge.set_visible(false);

        header.append(&title_label);
        header.append(&kind_label);
        header.append(&status_badge);

        let expander = gtk4::Expander::builder()
            .expanded(false)
            .hexpand(true)
            .build();
        expander.set_label_widget(Some(&header));

        let text_view = gtk4::TextView::new();
        text_view.set_editable(false);
        text_view.set_cursor_visible(false);
        text_view.set_wrap_mode(gtk4::WrapMode::WordChar);
        text_view.set_hexpand(true);
        text_view.add_css_class("hortus-agent-tool-output");
        let buffer = text_view.buffer();
        // 大体积工具返回（数百行 JSON）限高滚动，避免撑爆对话流高度。
        let output_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .max_content_height(220)
            .propagate_natural_height(true)
            .child(&text_view)
            .build();
        expander.set_child(Some(&output_scroll));
        root.append(&expander);

        let card = Self {
            root,
            title_label,
            kind_label,
            status_badge,
            buffer,
            last_output: Rc::new(RefCell::new(String::new())),
        };
        card.apply_update(initial);
        card
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn apply_update(&self, update: &ToolUpdate) {
        if let Some(title) = update.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            self.title_label.set_text(title);
        }
        if let Some(kind) = update.kind.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            self.kind_label.set_text(kind);
            self.kind_label.set_visible(true);
        }
        if let Some(status) = update
            .status
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.status_badge.set_text(status);
            self.status_badge.set_visible(true);
            set_badge_style(&self.status_badge, classify_tool_status_badge(status));
        }
        if !update.structured_content.is_empty() {
            let formatted = format_structured_content(&update.structured_content);
            if !formatted.is_empty() {
                let mut current = self.last_output.borrow_mut();
                if *current != formatted {
                    *current = formatted.clone();
                    self.buffer.set_text(&formatted);
                }
            }
        }
    }

    #[cfg(test)]
    pub fn title(&self) -> String {
        self.title_label.text().to_string()
    }

    #[cfg(test)]
    pub fn status(&self) -> String {
        self.status_badge.text().to_string()
    }

    #[cfg(test)]
    pub fn output_text(&self) -> String {
        let (start, end) = self.buffer.bounds();
        self.buffer.text(&start, &end, true).to_string()
    }
}

/// 将审批按钮包入 `FlowBoxChild` 并关闭子项焦点，避免窄侧栏下抢占键盘焦点。
fn append_approval_flow_button(flow: &gtk4::FlowBox, btn: &gtk4::Button, index: i32) {
    flow.append(btn);
    if let Some(child) = flow.child_at_index(index) {
        child.set_focusable(false);
    }
}

/// 权限审批卡片：根据引擎上报的 `ApprovalOption` 动态渲染原生按钮，
/// 点击后立即禁用防止重复提交，并在收到终态事件后锁定状态徽章。
#[derive(Clone)]
pub struct ApprovalCard {
    root: gtk4::Box,
    status_badge: gtk4::Label,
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
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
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
        title_label.set_xalign(0.0);
        title_label.set_hexpand(true);
        title_label.set_wrap(true);
        title_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);

        let status_badge = gtk4::Label::new(Some(tr(Key::AgentCardApprovalPending)));
        status_badge.add_css_class("hortus-agent-badge-warn");
        status_badge.set_valign(gtk4::Align::Start);

        header.append(&title_label);
        header.append(&status_badge);
        root.append(&header);

        let actions_row = gtk4::FlowBox::new();
        actions_row.set_selection_mode(gtk4::SelectionMode::None);
        // GTK4 的 FlowBoxChild 已无 activatable 属性，改在容器上关闭单击激活。
        actions_row.set_activate_on_single_click(false);
        actions_row.set_homogeneous(false);
        actions_row.set_min_children_per_line(1);
        actions_row.set_max_children_per_line(4);
        actions_row.set_column_spacing(6);
        actions_row.set_row_spacing(6);
        actions_row.set_hexpand(true);

        let submitted_or_resolved = Rc::new(Cell::new(false));
        let disposition = Rc::new(Cell::new(None));
        let on_decide_slot: DecideCallbackSlot = Rc::new(RefCell::new(Some(on_decide)));

        // 空选项请求回退到三枚本地化标准按钮，避免审批卡片无法继续。
        let fallback = [
            (Key::AgentCardApprovalAllowOnce, ApprovalDecision::AllowOnce),
            (
                Key::AgentCardApprovalAllowAlways,
                ApprovalDecision::AllowAlways,
            ),
            (Key::AgentCardApprovalDeny, ApprovalDecision::Deny),
        ];
        let decisions: Vec<ApprovalDecision> = if request.options.is_empty() {
            fallback.iter().map(|(_, decision)| *decision).collect()
        } else {
            (0..request.options.len())
                .map(ApprovalDecision::Select)
                .collect()
        };
        let mut built_buttons = Vec::with_capacity(decisions.len());
        if request.options.is_empty() {
            for (idx, (key, _)) in fallback.iter().enumerate() {
                let btn = gtk4::Button::with_label(tr(*key));
                match idx {
                    0 => btn.add_css_class("suggested-action"),
                    2 => btn.add_css_class("destructive-action"),
                    _ => {}
                }
                append_approval_flow_button(&actions_row, &btn, built_buttons.len() as i32);
                built_buttons.push(btn);
            }
        } else {
            let mut highlighted_allow = false;
            for opt in &request.options {
                let btn = gtk4::Button::with_label(&opt.label);
                match opt.kind {
                    ApprovalOptionKind::AllowOnce | ApprovalOptionKind::AllowAlways
                        if !highlighted_allow =>
                    {
                        btn.add_css_class("suggested-action");
                        highlighted_allow = true;
                    }
                    ApprovalOptionKind::RejectOnce | ApprovalOptionKind::RejectAlways => {
                        btn.add_css_class("destructive-action");
                    }
                    _ => {}
                }
                append_approval_flow_button(&actions_row, &btn, built_buttons.len() as i32);
                built_buttons.push(btn);
            }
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
        let decisions = Rc::new(decisions);
        for (idx, btn) in built_buttons.iter().enumerate() {
            let flag = Rc::clone(&submitted_or_resolved);
            let all_btns = Rc::clone(&weak_buttons);
            let cb_slot = Rc::clone(&on_decide_slot);
            let decision = decisions[idx];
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

        if !built_buttons.is_empty() {
            root.append(&actions_row);
        }

        Self {
            root,
            status_badge,
            buttons: Rc::new(built_buttons),
            submitted_or_resolved,
            disposition,
            on_decide: on_decide_slot,
        }
    }

    pub fn root(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn mark_resolved(&self, disp: ApprovalDisposition) {
        self.submitted_or_resolved.set(true);
        self.disposition.set(Some(disp));
        for btn in self.buttons.iter() {
            btn.set_sensitive(false);
        }
        let (key, style) = match disp {
            ApprovalDisposition::Allowed => (Key::AgentCardApprovalAllowed, BadgeTone::Ok),
            ApprovalDisposition::Denied => (Key::AgentCardApprovalDenied, BadgeTone::Err),
            ApprovalDisposition::Cancelled => (Key::AgentCardApprovalCancelled, BadgeTone::Muted),
            ApprovalDisposition::Expired => (Key::AgentCardApprovalExpired, BadgeTone::Muted),
        };
        self.status_badge.set_text(tr(key));
        set_badge_style(&self.status_badge, style);
        self.on_decide.borrow_mut().take();
    }

    pub fn is_resolved(&self) -> bool {
        self.disposition.get().is_some()
    }

    pub fn clear_callbacks(&self) {
        self.on_decide.borrow_mut().take();
    }

    #[cfg(test)]
    pub fn button_labels(&self) -> Vec<String> {
        self.buttons
            .iter()
            .map(|b| b.label().map(|s| s.to_string()).unwrap_or_default())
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
) -> String {
    let mut parts = Vec::new();
    match status {
        TurnStatus::Completed => {}
        TurnStatus::Cancelled => parts.push(tr(Key::AgentCardTurnCancelled).to_string()),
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
enum BadgeTone {
    Muted,
    Ok,
    Warn,
    Err,
}

fn set_badge_style(label: &gtk4::Label, tone: BadgeTone) {
    for cls in [
        "hortus-agent-badge-muted",
        "hortus-agent-badge-ok",
        "hortus-agent-badge-warn",
        "hortus-agent-badge-err",
    ] {
        label.remove_css_class(cls);
    }
    let next = match tone {
        BadgeTone::Muted => "hortus-agent-badge-muted",
        BadgeTone::Ok => "hortus-agent-badge-ok",
        BadgeTone::Warn => "hortus-agent-badge-warn",
        BadgeTone::Err => "hortus-agent-badge-err",
    };
    label.add_css_class(next);
}

fn classify_tool_status_badge(status: &str) -> BadgeTone {
    let lower = status.to_ascii_lowercase();
    if lower.contains("complete") || lower.contains("done") || lower.contains("ok") {
        BadgeTone::Ok
    } else if lower.contains("fail") || lower.contains("error") || lower.contains("deny") {
        BadgeTone::Err
    } else if lower.contains("run") || lower.contains("progress") || lower.contains("pend") {
        BadgeTone::Warn
    } else {
        BadgeTone::Muted
    }
}

fn format_structured_content(items: &[hortus_agent::StructuredContent]) -> String {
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
    parts.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use hortus_agent::{TurnUsage, UsageScope};

    #[test]
    fn format_turn_meta_only_includes_reported_fields() {
        assert_eq!(format_turn_meta(None, None, TurnStatus::Completed), "");
        let usage = TurnUsage {
            input: Some(120),
            output: Some(45),
            cache_read: None,
            cache_write: None,
            reasoning: None,
            total: Some(165),
            cost: None,
            scope: UsageScope::Turn,
        };
        let meta = format_turn_meta(
            Some(&ModelId("confirmed-model".into())),
            Some(&usage),
            TurnStatus::Completed,
        );
        assert!(meta.contains("confirmed-model"), "{meta}");
        assert!(meta.contains("120") && meta.contains("45"), "{meta}");

        let cancelled = format_turn_meta(None, None, TurnStatus::Cancelled);
        assert!(!cancelled.is_empty());
    }

    #[test]
    fn cards_cap_tool_output_and_fallback_approval_options() {
        crate::platform::style::run_on_gtk_test_thread(
            "cards_cap_tool_output_and_fallback_approval_options",
            || {
                let tool = ToolCard::new(&ToolUpdate {
                    turn: hortus_agent::TurnId(2),
                    item: hortus_agent::ItemId(3),
                    kind: Some("read".into()),
                    title: Some("Read note".into()),
                    status: Some("completed".into()),
                    structured_content: vec![hortus_agent::StructuredContent(
                        (0..400)
                            .map(|i| format!("\"line-{i}\""))
                            .collect::<Vec<_>>()
                            .join("\n"),
                    )],
                });
                let expander = tool
                    .root()
                    .first_child()
                    .and_downcast::<gtk4::Expander>()
                    .expect("tool card should start with an expander");
                let scrolled = expander
                    .child()
                    .and_downcast::<gtk4::ScrolledWindow>()
                    .expect("tool output should live in a scrolled window");
                assert_eq!(scrolled.hscrollbar_policy(), gtk4::PolicyType::Never);
                assert_eq!(scrolled.vscrollbar_policy(), gtk4::PolicyType::Automatic);
                assert_eq!(scrolled.max_content_height(), 220);
                assert!(scrolled.propagates_natural_height());
                assert!(
                    scrolled
                        .child()
                        .is_some_and(|child| child.is::<gtk4::TextView>()),
                    "scrolled window should wrap the read-only output view"
                );
                assert!(tool.output_text().contains("line-399"));

                let expected = [
                    (
                        tr(Key::AgentCardApprovalAllowOnce),
                        ApprovalDecision::AllowOnce,
                    ),
                    (
                        tr(Key::AgentCardApprovalAllowAlways),
                        ApprovalDecision::AllowAlways,
                    ),
                    (tr(Key::AgentCardApprovalDeny), ApprovalDecision::Deny),
                ];
                for (index, (label, decision)) in expected.iter().enumerate() {
                    let decisions = Rc::new(RefCell::new(Vec::new()));
                    let dec_clone = Rc::clone(&decisions);
                    let approval = ApprovalCard::new(
                        &ApprovalRequest {
                            id: ApprovalId(11),
                            turn: hortus_agent::TurnId(1),
                            item: None,
                            title: None,
                            options: vec![],
                        },
                        Rc::new(move |id, d| dec_clone.borrow_mut().push((id, d))),
                    );
                    let flow = approval
                        .root()
                        .last_child()
                        .and_downcast::<gtk4::FlowBox>()
                        .expect("approval card should use a FlowBox for its buttons");
                    assert_eq!(flow.selection_mode(), gtk4::SelectionMode::None);
                    assert!(!flow.is_homogeneous());
                    assert_eq!(flow.min_children_per_line(), 1);
                    assert_eq!(flow.max_children_per_line(), 4);
                    assert_eq!(flow.column_spacing(), 6);
                    assert_eq!(flow.row_spacing(), 6);
                    assert_eq!(
                        approval.button_labels(),
                        expected
                            .iter()
                            .map(|(label, _)| label.to_string())
                            .collect::<Vec<_>>(),
                        "empty options should fall back to localized standard buttons"
                    );
                    assert_eq!(approval.button_labels()[index], *label);
                    for child_idx in 0..3 {
                        let child = flow.child_at_index(child_idx).expect("flow child");
                        assert!(!child.is_focusable(), "flow child should not steal focus");
                    }

                    approval.trigger_option(index);
                    assert_eq!(
                        decisions.borrow().as_slice(),
                        &[(ApprovalId(11), *decision)]
                    );
                    assert!(!approval.any_button_sensitive());
                }
            },
        );
    }

    #[test]
    fn cards_render_thought_collapsed_tool_inplace_and_approval_once() {
        crate::platform::style::run_on_gtk_test_thread(
            "cards_render_thought_collapsed_tool_inplace_and_approval_once",
            || {
                let user = UserMessageCard::new_with_context("hello", &["Alpha.md".into()]);
                assert_eq!(user.text(), "hello");
                assert_eq!(user.context_badges(), &["Alpha.md"]);
                assert_eq!(UserMessageCard::new("plain").text(), "plain");

                let assistant = AssistantMessageCard::new(Rc::new(|| {}), Rc::new(|_| {}));
                assistant.append_delta("part 1 ");
                assistant.append_delta("part 2");
                assistant.set_turn_meta("model-x");
                assert_eq!(assistant.raw_text(), "part 1 part 2");
                assert_eq!(assistant.meta_text(), "model-x");
                assistant.clear_callbacks();

                let thought = ThoughtCard::new();
                assert!(!thought.is_expanded());
                thought.append_delta("step A");
                thought.set_expanded(true);
                assert!(thought.is_expanded());
                assert_eq!(thought.text(), "step A");

                let tool = ToolCard::new(&ToolUpdate {
                    turn: hortus_agent::TurnId(1),
                    item: hortus_agent::ItemId(1),
                    kind: Some("edit".into()),
                    title: Some("Update note".into()),
                    status: Some("in_progress".into()),
                    structured_content: vec![],
                });
                assert_eq!(tool.title(), "Update note");
                assert_eq!(tool.status(), "in_progress");
                tool.apply_update(&ToolUpdate {
                    turn: hortus_agent::TurnId(1),
                    item: hortus_agent::ItemId(1),
                    kind: None,
                    title: None,
                    status: Some("completed".into()),
                    structured_content: vec![hortus_agent::StructuredContent("{\"ok\":true}".into())],
                });
                assert_eq!(tool.title(), "Update note");
                assert_eq!(tool.status(), "completed");
                assert!(tool.output_text().contains("\"ok\": true"));

                let decisions = Rc::new(RefCell::new(Vec::new()));
                let dec_clone = Rc::clone(&decisions);
                let approval = ApprovalCard::new(
                    &ApprovalRequest {
                        id: ApprovalId(7),
                        turn: hortus_agent::TurnId(1),
                        item: None,
                        title: Some("Allow edit".into()),
                        options: vec![
                            hortus_agent::ApprovalOption {
                                kind: ApprovalOptionKind::AllowOnce,
                                label: "Allow".into(),
                            },
                            hortus_agent::ApprovalOption {
                                kind: ApprovalOptionKind::RejectOnce,
                                label: "Deny".into(),
                            },
                        ],
                    },
                    Rc::new(move |id, d| dec_clone.borrow_mut().push((id, d))),
                );
                assert_eq!(approval.button_labels(), vec!["Allow", "Deny"]);
                assert!(approval.any_button_sensitive());
                approval.trigger_option(0);
                approval.trigger_option(1);
                assert!(!approval.any_button_sensitive());
                assert_eq!(
                    decisions.borrow().as_slice(),
                    &[(ApprovalId(7), ApprovalDecision::Select(0))]
                );
                approval.mark_resolved(ApprovalDisposition::Allowed);
                assert_eq!(approval.disposition(), Some(ApprovalDisposition::Allowed));
            },
        );
    }
}
