// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Compact active-field layout for the Settings modal on very short viewports (`height <= 6`).

use crate::i18n::{Key, tr};
use crate::render::{RenderOverlay, SettingsClick};
use crate::ui::{SingleLineInputView, fill_rect, put_str, render_single_line_input};
use crate::workspace::{AgentField, Workspace};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};

pub(super) fn render_settings_compact_edit(
    buf: &mut Buffer,
    area: Rect,
    ws: &Workspace,
    field: AgentField,
    overlay: &mut RenderOverlay,
) {
    let palette = &ws.palette;
    let lang = ws.lang;
    let w = area.width.saturating_sub(2).clamp(16, 82).min(area.width);
    let h = area.height.saturating_sub(1).max(1);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y;
    let rect = Rect::new(x, y, w, h);
    overlay.modal_rect = Some(rect);
    let bg = palette.mantle_bg_color();
    fill_rect(buf, rect, bg);

    let pad_x = if rect.width >= 24 { 2 } else { 1 };
    let inner_x = rect
        .x
        .saturating_add(pad_x)
        .min(rect.right().saturating_sub(1));
    let right_lim = rect
        .right()
        .saturating_sub(pad_x)
        .max(inner_x.saturating_add(1));
    let primary = Style::default().fg(palette.ink_primary_color()).bg(bg);
    let muted = Style::default().fg(palette.ink_muted_color()).bg(bg);
    let accent = Style::default().fg(palette.accent_color()).bg(bg);
    let (label_key, input, placeholder, masked) = match field {
        AgentField::BaseUrl => (
            Key::SettingsLabelBaseUrl,
            &ws.settings.base_url_draft,
            tr(lang, Key::SettingsUrlPlaceholder),
            false,
        ),
        AgentField::ApiKey => (
            Key::SettingsLabelApiKey,
            &ws.settings.api_key_draft,
            tr(lang, Key::SettingsKeyPlaceholder),
            !ws.settings.show_api_key,
        ),
    };
    let input_y = if rect.height >= 2 {
        put_str(
            buf,
            inner_x,
            y,
            right_lim,
            tr(lang, label_key),
            accent.add_modifier(Modifier::BOLD),
        );
        y + 1
    } else {
        y
    };
    let input_w = right_lim.saturating_sub(inner_x).max(1);
    let rule_color = (input_y + 1 < rect.bottom()).then(|| palette.accent_color());
    overlay.cursor_screen = render_single_line_input(
        buf,
        SingleLineInputView {
            x: inner_x,
            y: input_y,
            width: input_w,
            input,
            placeholder,
            masked,
            show_cursor: true,
            text_style: primary,
            placeholder_style: muted,
            rule_color,
            bg,
        },
    );
    overlay.settings_controls.push((
        Rect::new(inner_x, input_y, input_w, 1),
        SettingsClick::EditField(field),
    ));
    if input_y + 2 < rect.bottom() {
        put_str(
            buf,
            inner_x,
            input_y + 2,
            right_lim,
            tr(lang, Key::DoneEscAction),
            muted,
        );
    }
}
