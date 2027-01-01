// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless Agent timeline, inline approval block, pickers, and composer renderer.

use crate::i18n::{
    Key, Lang, format_agent_role, format_effort_indicator, format_thought_header, tr,
};
use crate::render::RenderOverlay;
use crate::theme::Palette;
use crate::ui::{
    SelectableList, SingleLineInputView, display_width, fill_band, put_str,
    render_single_line_input, truncate_with_ellipsis, wrap_text,
};
use crate::workspace::agent::{
    AgentPanelState, AgentPicker, AgentRole, EffortLevel, permission_label_key,
};
use hortus_agent::ApprovalDecision;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};

enum TimelineLine {
    Role { text: String, is_user: bool },
    ThoughtHeader { msg_idx: usize, text: String },
    ThoughtBody { text: String },
    Body { text: String },
    Trace { text: String },
    Notice { text: String },
    OpenSettingsAction { text: String },
    Blank,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_agent_rail(
    buf: &mut Buffer,
    rect: Rect,
    body_y: u16,
    agent: &AgentPanelState,
    focused: bool,
    modal_open: bool,
    lang: Lang,
    palette: &Palette,
    overlay: &mut RenderOverlay,
) {
    let bg = palette.mantle_bg_color();
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let secondary = Style::default().fg(palette.ink_secondary_color()).bg(bg);
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);
    let link = Style::default().fg(palette.link_fg_color()).bg(bg);
    let rule_st = Style::default().fg(palette.rule_strong_color()).bg(bg);

    let pad_x = rect.x.saturating_add(1);
    let right_lim = rect.right().saturating_sub(1);
    let inner_w = right_lim.saturating_sub(pad_x) as usize;
    if inner_w < 4 || body_y >= rect.bottom() {
        return;
    }

    let avail_h = rect.bottom().saturating_sub(body_y);
    if avail_h <= 3 {
        let prompt_y = if avail_h >= 2 {
            rect.bottom().saturating_sub(2)
        } else {
            body_y
        };
        if avail_h >= 3 {
            if let Some(picker) = agent.picker {
                render_inline_picker(
                    buf, pad_x, body_y, right_lim, 1, picker, agent, lang, palette, overlay,
                );
            } else if let Some(approval) = agent.pending_approval.as_ref() {
                let title = truncate_with_ellipsis(&approval.title, inner_w);
                put_str(
                    buf,
                    pad_x,
                    body_y,
                    right_lim,
                    &title,
                    primary.add_modifier(Modifier::BOLD),
                );
            } else {
                let lines = build_timeline_lines(agent, inner_w, lang);
                if let Some(last) = lines.last() {
                    let text = match last {
                        TimelineLine::Role { text, .. }
                        | TimelineLine::ThoughtHeader { text, .. }
                        | TimelineLine::ThoughtBody { text }
                        | TimelineLine::Body { text }
                        | TimelineLine::Trace { text }
                        | TimelineLine::Notice { text }
                        | TimelineLine::OpenSettingsAction { text } => text.as_str(),
                        TimelineLine::Blank => "",
                    };
                    if !text.is_empty() {
                        put_str(buf, pad_x, body_y, right_lim, text, secondary);
                    }
                }
            }
        }
        let prompt_st = if focused && !modal_open {
            accent.add_modifier(Modifier::BOLD)
        } else {
            muted
        };
        let gx = put_str(buf, pad_x, prompt_y, right_lim, "❯ ", prompt_st)
            .min(right_lim.saturating_sub(1));
        let avail_cols = right_lim.saturating_sub(gx).max(1);
        if let Some(cursor) = render_single_line_input(
            buf,
            SingleLineInputView {
                x: gx,
                y: prompt_y,
                width: avail_cols,
                input: &agent.draft,
                placeholder: tr(lang, Key::AgentPromptPlaceholder),
                masked: false,
                show_cursor: focused && !modal_open,
                text_style: primary,
                placeholder_style: muted,
                rule_color: None,
                bg,
            },
        ) {
            overlay.cursor_screen = Some(cursor);
        }
        overlay.agent_input_rect = Some(Rect::new(
            pad_x,
            prompt_y,
            right_lim.saturating_sub(pad_x),
            1,
        ));
        if avail_h >= 2 {
            let meta_y = rect.bottom().saturating_sub(1);
            let perm_lbl = tr(lang, permission_label_key(agent.permission_mode));
            let perm_w = display_width(perm_lbl) as u16;
            let perm_x = right_lim.saturating_sub(perm_w);
            put_str(buf, perm_x, meta_y, right_lim, perm_lbl, secondary);
            overlay.agent_perm_trigger = Some(Rect::new(perm_x, meta_y, perm_w, 1));
            let left_lim = perm_x.saturating_sub(1);
            let model_budget = left_lim.saturating_sub(pad_x + 2) as usize;
            let model_short =
                truncate_with_ellipsis(&agent.current_model_short(), model_budget.max(4));
            let model_lbl = format!("{model_short} ▾");
            let mx_end = put_str(buf, pad_x, meta_y, left_lim, &model_lbl, secondary);
            overlay.agent_model_trigger =
                Some(Rect::new(pad_x, meta_y, mx_end.saturating_sub(pad_x), 1));
        }
        return;
    }

    let picker_rows = compute_picker_height(agent);
    let composer_h = (3 + picker_rows).min(rect.bottom().saturating_sub(body_y) as usize) as u16;
    let composer_top = rect.bottom().saturating_sub(composer_h);

    let approval_h: u16 = if let Some(approval) = agent.pending_approval.as_ref() {
        let title_lines = wrap_text(&approval.title, inner_w).len().min(2);
        (title_lines + 2) as u16
    } else {
        0
    };
    let timeline_bottom = composer_top.saturating_sub(approval_h);

    // 1. Scrollable frameless timeline.
    if timeline_bottom > body_y {
        let lines = build_timeline_lines(agent, inner_w, lang);
        let avail = (timeline_bottom - body_y) as usize;
        let max_scroll = lines.len().saturating_sub(avail);
        let from_bottom = agent.scroll_from_bottom.min(max_scroll);
        let end = lines.len().saturating_sub(from_bottom);
        let start = end.saturating_sub(avail);
        for (dy, line) in lines[start..end].iter().enumerate() {
            let y = body_y + dy as u16;
            match line {
                TimelineLine::Blank => {}
                TimelineLine::Role { text, is_user } => {
                    let st = if *is_user {
                        muted.add_modifier(Modifier::BOLD)
                    } else {
                        accent.add_modifier(Modifier::BOLD)
                    };
                    put_str(buf, pad_x, y, right_lim, text, st);
                }
                TimelineLine::ThoughtHeader { msg_idx, text } => {
                    let ex = put_str(buf, pad_x, y, right_lim, text, muted);
                    overlay
                        .agent_thought_toggles
                        .push((Rect::new(pad_x, y, ex.saturating_sub(pad_x), 1), *msg_idx));
                }
                TimelineLine::ThoughtBody { text } => {
                    let gx = put_str(buf, pad_x, y, right_lim, "▏ ", rule_st);
                    put_str(buf, gx, y, right_lim, text, muted);
                }
                TimelineLine::Body { text } => {
                    put_str(buf, pad_x, y, right_lim, text, primary);
                }
                TimelineLine::Trace { text } => {
                    put_str(buf, pad_x, y, right_lim, text, muted);
                }
                TimelineLine::Notice { text } => {
                    put_str(buf, pad_x, y, right_lim, text, secondary);
                }
                TimelineLine::OpenSettingsAction { text } => {
                    let ex = put_str(buf, pad_x, y, right_lim, text, link);
                    overlay.agent_open_settings_trigger.push(Rect::new(
                        pad_x,
                        y,
                        ex.saturating_sub(pad_x),
                        1,
                    ));
                }
            }
        }
    }

    // 2. Inline approval actions above composer divider.
    if let Some(approval) = agent.pending_approval.as_ref()
        && approval_h > 0
        && timeline_bottom < composer_top
    {
        let mut ay = timeline_bottom;
        let wrapped = wrap_text(&approval.title, inner_w);
        for title_line in wrapped.iter().take(2) {
            if ay >= composer_top {
                break;
            }
            put_str(
                buf,
                pad_x,
                ay,
                right_lim,
                title_line,
                primary.add_modifier(Modifier::BOLD),
            );
            ay += 1;
        }
        if ay < composer_top {
            let mut ax = pad_x;
            for (idx, (label_key, decision)) in [
                (Key::AgentApprovalAllowOnce, ApprovalDecision::AllowOnce),
                (Key::AgentApprovalAllowAlways, ApprovalDecision::AllowAlways),
                (Key::AgentApprovalDeny, ApprovalDecision::Deny),
            ]
            .into_iter()
            .enumerate()
            {
                let lbl = tr(lang, label_key);
                let sel = approval.selected == idx;
                let st = if sel {
                    accent.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                } else {
                    secondary
                };
                let ex = put_str(buf, ax, ay, right_lim, lbl, st);
                overlay
                    .agent_approval_buttons
                    .push((Rect::new(ax, ay, ex.saturating_sub(ax), 1), decision));
                ax = ex + 2;
                if ax >= right_lim {
                    break;
                }
            }
        }
    }

    // 3. Composer area spacer (no decorative full-width horizontal rule).
    let mut cy = composer_top;
    if cy < rect.bottom() {
        cy += 1;
    }

    // 4. Optional inline picker above `❯` prompt row.
    if let Some(picker) = agent.picker
        && picker_rows > 0
    {
        let picker_h = (picker_rows as u16).min(rect.bottom().saturating_sub(cy + 2));
        render_inline_picker(
            buf, pad_x, cy, right_lim, picker_h, picker, agent, lang, palette, overlay,
        );
        cy += picker_h;
    }

    // 5. Frameless `❯` prompt row backed by `SingleLineInput`.
    let meta_y = rect.bottom().saturating_sub(1);
    if cy < meta_y {
        let prompt_st = if focused && !modal_open {
            accent.add_modifier(Modifier::BOLD)
        } else {
            muted
        };
        let gx = put_str(buf, pad_x, cy, right_lim, "❯ ", prompt_st);
        let avail_cols = right_lim.saturating_sub(gx);
        if let Some(cursor) = render_single_line_input(
            buf,
            SingleLineInputView {
                x: gx,
                y: cy,
                width: avail_cols,
                input: &agent.draft,
                placeholder: tr(lang, Key::AgentPromptPlaceholder),
                masked: false,
                show_cursor: focused && !modal_open,
                text_style: primary,
                placeholder_style: muted,
                rule_color: None,
                bg,
            },
        ) {
            overlay.cursor_screen = Some(cursor);
        }
        overlay.agent_input_rect = Some(Rect::new(pad_x, cy, right_lim.saturating_sub(pad_x), 1));
    }

    // 6. Meta bar with localized separator (`Effort: High` / `思考：高`).
    if meta_y < rect.bottom() && meta_y >= composer_top {
        let perm_lbl = tr(lang, permission_label_key(agent.permission_mode));
        let perm_w = display_width(perm_lbl) as u16;
        let perm_x = right_lim.saturating_sub(perm_w);
        put_str(buf, perm_x, meta_y, right_lim, perm_lbl, secondary);
        overlay.agent_perm_trigger = Some(Rect::new(perm_x, meta_y, perm_w, 1));

        let left_lim = perm_x.saturating_sub(1);
        let effort_text = if agent.supports_effort() {
            format_effort_indicator(lang, tr(lang, agent.effort.label_key()))
        } else {
            tr(lang, Key::AgentEffortBuiltIn).to_owned()
        };
        let sep_and_effort = format!(" · {effort_text}");
        let eff_w = display_width(&sep_and_effort) as u16;
        let model_budget = left_lim.saturating_sub(pad_x + eff_w + 2) as usize;
        let model_short = truncate_with_ellipsis(&agent.current_model_short(), model_budget.max(4));
        let model_lbl = format!("{model_short} ▾");
        let model_st = if agent.picker == Some(AgentPicker::Model) {
            accent.add_modifier(Modifier::BOLD)
        } else {
            secondary
        };
        let mx_end = put_str(buf, pad_x, meta_y, left_lim, &model_lbl, model_st);
        overlay.agent_model_trigger =
            Some(Rect::new(pad_x, meta_y, mx_end.saturating_sub(pad_x), 1));
        if mx_end + 3 < left_lim {
            let sx = put_str(buf, mx_end, meta_y, left_lim, " · ", rule_st);
            let eff_st = if agent.supports_effort() {
                if agent.picker == Some(AgentPicker::Effort) {
                    accent.add_modifier(Modifier::BOLD)
                } else {
                    secondary
                }
            } else {
                muted
            };
            let ex = put_str(buf, sx, meta_y, left_lim, &effort_text, eff_st);
            if agent.supports_effort() {
                overlay.agent_effort_trigger =
                    Some(Rect::new(sx, meta_y, ex.saturating_sub(sx), 1));
            }
        }
    }
}

fn compute_picker_height(agent: &AgentPanelState) -> usize {
    match agent.picker {
        None => 0,
        Some(AgentPicker::Model) => 1 + agent.model_options.len().min(7) + 1,
        Some(AgentPicker::Effort) => 1 + EffortLevel::ALL.len() + 1,
        Some(AgentPicker::Slash) => agent.filtered_slash_commands().len().min(6) + 1,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_inline_picker(
    buf: &mut Buffer,
    pad_x: u16,
    start_y: u16,
    right_lim: u16,
    height: u16,
    picker: AgentPicker,
    agent: &AgentPanelState,
    lang: Lang,
    palette: &Palette,
    overlay: &mut RenderOverlay,
) {
    let bg = palette.mantle_bg_color();
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let secondary = Style::default().fg(palette.ink_secondary_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);
    let link = Style::default().fg(palette.link_fg_color()).bg(bg);
    let inner_w = right_lim.saturating_sub(pad_x) as usize;
    let bottom = start_y.saturating_add(height);
    let mut y = start_y;
    if height == 0 {
        return;
    }

    match picker {
        AgentPicker::Model => {
            put_str(
                buf,
                pad_x,
                y,
                right_lim,
                tr(lang, Key::AgentPickerModelTitle),
                muted,
            );
            if !agent
                .active_profile()
                .is_some_and(crate::workspace::agent::ConfiguredProfile::is_cli)
            {
                let refresh_key = if agent.refreshing_models {
                    Key::AgentPickerRefreshing
                } else if agent.models_refreshed {
                    Key::AgentPickerRefreshed
                } else {
                    Key::AgentPickerRefreshModels
                };
                let ref_lbl = tr(lang, refresh_key);
                let rw = display_width(ref_lbl) as u16;
                if right_lim > pad_x + rw + 6 {
                    let rx = right_lim.saturating_sub(rw);
                    put_str(buf, rx, y, right_lim, ref_lbl, link);
                    overlay.agent_refresh_models_trigger = Some(Rect::new(rx, y, rw, 1));
                }
            }
            y += 1;

            let max_items = bottom.saturating_sub(y + 1) as usize;
            let window =
                SelectableList::window(agent.picker_selected, agent.model_options.len(), max_items);
            for idx in window {
                let opt = &agent.model_options[idx];
                let selected = idx == agent.picker_selected;
                let row_bg = if selected {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if selected {
                    fill_band(buf, pad_x, y, inner_w as u16, row_bg);
                }
                let kind_lbl = tr(lang, opt.kind.label_key());
                let kw = display_width(kind_lbl) as u16;
                let prefix = if selected { "▸ " } else { "  " };
                let label_lim = right_lim.saturating_sub(kw + 1);
                let text_st = if selected {
                    accent.bg(row_bg).add_modifier(Modifier::BOLD)
                } else {
                    secondary.bg(row_bg)
                };
                put_str(
                    buf,
                    pad_x,
                    y,
                    label_lim,
                    &format!("{prefix}{}", opt.display_full),
                    text_st,
                );
                if right_lim > pad_x + kw + 6 {
                    put_str(
                        buf,
                        right_lim.saturating_sub(kw),
                        y,
                        right_lim,
                        kind_lbl,
                        if selected {
                            Style::default()
                                .fg(palette.muted_on_active_bg_color())
                                .bg(row_bg)
                        } else {
                            muted.bg(row_bg)
                        },
                    );
                }
                overlay
                    .agent_picker_rows
                    .push((Rect::new(pad_x, y, inner_w as u16, 1), idx));
                y += 1;
            }
        }
        AgentPicker::Effort => {
            put_str(
                buf,
                pad_x,
                y,
                right_lim,
                tr(lang, Key::AgentPickerEffortTitle),
                muted,
            );
            let close_lbl = tr(lang, Key::AgentPickerCollapse);
            let cw = display_width(close_lbl) as u16;
            if right_lim > pad_x + cw + 6 {
                let cx = right_lim.saturating_sub(cw);
                put_str(buf, cx, y, right_lim, close_lbl, muted);
                overlay.agent_effort_collapse_trigger = Some(Rect::new(cx, y, cw, 1));
            }
            y += 1;

            for (idx, level) in EffortLevel::ALL.into_iter().enumerate() {
                if y + 1 >= bottom {
                    break;
                }
                let selected = idx == agent.picker_selected;
                let row_bg = if selected {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if selected {
                    fill_band(buf, pad_x, y, inner_w as u16, row_bg);
                }
                let prefix = if selected { "▸ " } else { "  " };
                let label = format!("{prefix}{}", tr(lang, level.label_key()));
                let st = if selected {
                    accent.bg(row_bg).add_modifier(Modifier::BOLD)
                } else {
                    secondary.bg(row_bg)
                };
                put_str(buf, pad_x, y, right_lim, &label, st);
                overlay
                    .agent_picker_rows
                    .push((Rect::new(pad_x, y, inner_w as u16, 1), idx));
                y += 1;
            }
        }
        AgentPicker::Slash => {
            let cmds = agent.filtered_slash_commands();
            let max_items = bottom.saturating_sub(y + 1) as usize;
            let window = SelectableList::window(agent.picker_selected, cmds.len(), max_items);
            for idx in window {
                let spec = &cmds[idx];
                let selected = idx == agent.picker_selected;
                let row_bg = if selected {
                    palette.active_row_bg_color()
                } else {
                    bg
                };
                if selected {
                    fill_band(buf, pad_x, y, inner_w as u16, row_bg);
                }
                let st = if selected {
                    accent.bg(row_bg).add_modifier(Modifier::BOLD)
                } else {
                    secondary.bg(row_bg)
                };
                let ex = put_str(buf, pad_x, y, right_lim, spec.name, st);
                if ex + 2 < right_lim {
                    put_str(
                        buf,
                        ex + 2,
                        y,
                        right_lim,
                        tr(lang, spec.desc_key),
                        if selected {
                            Style::default()
                                .fg(palette.muted_on_active_bg_color())
                                .bg(row_bg)
                        } else {
                            muted.bg(row_bg)
                        },
                    );
                }
                overlay
                    .agent_picker_rows
                    .push((Rect::new(pad_x, y, inner_w as u16, 1), idx));
                y += 1;
            }
        }
    }

    // Keep subtle blank row separation below inline picker.
}

fn build_timeline_lines(agent: &AgentPanelState, width: usize, lang: Lang) -> Vec<TimelineLine> {
    if agent.messages.is_empty() {
        let mut lines = vec![
            TimelineLine::Role {
                text: tr(lang, Key::AgentReadyTitle).to_owned(),
                is_user: false,
            },
            TimelineLine::Blank,
        ];
        if let Some(opt) = agent.current_option() {
            lines.push(TimelineLine::Notice {
                text: format!("{} · {}", opt.profile_name, opt.display_full),
            });
        } else {
            lines.push(TimelineLine::Notice {
                text: tr(lang, Key::AgentNoProfile).to_owned(),
            });
        }
        lines.push(TimelineLine::Blank);
        for w in wrap_text(tr(lang, Key::AgentReadyNote), width) {
            lines.push(TimelineLine::Notice { text: w });
        }
        lines.push(TimelineLine::OpenSettingsAction {
            text: tr(lang, Key::AgentOpenSettingsAction).to_owned(),
        });
        return lines;
    }

    let mut lines = Vec::new();
    for (idx, msg) in agent.messages.iter().enumerate() {
        if idx > 0 {
            lines.push(TimelineLine::Blank);
        }
        match &msg.role {
            AgentRole::User => {
                lines.push(TimelineLine::Role {
                    text: tr(lang, Key::AgentRoleUser).to_owned(),
                    is_user: true,
                });
            }
            AgentRole::Assistant { model_short } => {
                let role_text = if model_short.is_empty() {
                    tr(lang, Key::AgentRoleAssistant).to_owned()
                } else {
                    format_agent_role(lang, model_short)
                };
                lines.push(TimelineLine::Role {
                    text: role_text,
                    is_user: false,
                });
            }
        }
        if !msg.thought.is_empty() {
            let eff = tr(lang, msg.thought_effort.label_key());
            let header = format_thought_header(lang, msg.thought_open, eff, msg.thought_seconds());
            lines.push(TimelineLine::ThoughtHeader {
                msg_idx: idx,
                text: header,
            });
            if msg.thought_open {
                let thought_w = width.saturating_sub(2).max(4);
                for w in wrap_text(&msg.thought, thought_w) {
                    lines.push(TimelineLine::ThoughtBody { text: w });
                }
            }
        }
        if !msg.text.is_empty() {
            for w in wrap_text(&msg.text, width) {
                lines.push(TimelineLine::Body { text: w });
            }
        }
        for trace in &msg.traces {
            let line = format!("· {} {}", trace.status.symbol(), trace.title);
            for w in wrap_text(&line, width) {
                lines.push(TimelineLine::Trace { text: w });
            }
        }
        if let Some(note) = &msg.error_note {
            for w in wrap_text(note, width) {
                lines.push(TimelineLine::Notice { text: w });
            }
        }
        if msg.show_open_settings {
            lines.push(TimelineLine::OpenSettingsAction {
                text: tr(lang, Key::AgentOpenSettingsAction).to_owned(),
            });
        }
    }
    lines
}
