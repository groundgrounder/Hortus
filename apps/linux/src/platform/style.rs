// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::config_service::{FONT_SIZE_MAX, FONT_SIZE_MIN};
use gtk4::gdk;
use gtk4::pango;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::sync::Once;

pub use crate::platform::source_styles::{
    MaskTagSet, apply_mask_tags_cached, apply_source_styles_diff_timed,
    shift_applied_runs_for_delete, shift_applied_runs_for_insert,
};
#[cfg(feature = "automation")]
pub use crate::platform::source_styles::{apply_source_styles_timed, apply_source_styles_with};

pub(crate) const BASE_CSS: &str = r#"
.hortus-col-topbar {
    padding: 0 3px;
    box-shadow: inset 0 -1px alpha(currentColor, 0.12);
}

.hortus-col-topbar > button.image-button,
.hortus-col-topbar > box > button.image-button,
.hortus-col-topbar menubutton > button {
    min-width: 28px;
    min-height: 30px;
    padding: 0;
    margin: 5px 0;
    border-radius: 8px;
    background-color: transparent;
}

.hortus-col-topbar button.image-button:hover,
.hortus-col-topbar menubutton > button:hover {
    background-color: alpha(currentColor, 0.08);
}

.hortus-col-topbar button.image-button:checked {
    background-color: alpha(@accent_bg_color, 0.15);
    color: @accent_color;
}

.hortus-col-topbar windowcontrols {
    margin: 0;
    padding: 0;
    border-spacing: 1px;
}

.hortus-col-topbar windowcontrols button {
    margin: 0;
    padding: 0;
    min-width: 24px;
}

.hortus-col-topbar button.toggle.hortus-source-mode-toggle {
    color: inherit;
    background-color: transparent;
    background-image: none;
}

.hortus-col-topbar button.toggle.hortus-source-mode-toggle > image {
    color: inherit;
}

.hortus-col-topbar button.toggle.hortus-source-mode-toggle:hover {
    background-color: alpha(currentColor, 0.08);
    color: inherit;
}

.hortus-col-topbar button.toggle.hortus-source-mode-toggle:active {
    background-color: alpha(currentColor, 0.14);
    color: inherit;
}

.hortus-col-topbar button.toggle.hortus-source-mode-toggle:checked {
    background-color: alpha(@accent_bg_color, 0.15);
    color: @accent_color;
}

.hortus-col-topbar button.toggle.hortus-source-mode-toggle:checked:hover {
    background-color: alpha(@accent_bg_color, 0.22);
    color: @accent_color;
}

.hortus-sidebar-region separator.hortus-header-sep,
.hortus-header-sep {
    min-width: 1px;
    min-height: 16px;
    margin: 0px 2px;
    background-color: alpha(currentColor, 0.16);
}

.hortus-tab-bar {
    background-color: transparent;
}

.hortus-tab-bar .box {
    background-color: transparent;
    color: inherit;
    box-shadow: none;
    padding: 0px;
}

.hortus-tab-bar tabbox {
    min-height: 27px;
    padding-top: 0px;
    padding-bottom: 0px;
}

.hortus-tab-bar tab {
    min-height: 24px;
    padding: 2px 6px;
    border-radius: 8px;
}

.hortus-note-pane.multi-pane.focused .hortus-col-topbar {
    background-color: alpha(@accent_bg_color, 0.06);
}

.hortus-note-pane.multi-pane:not(.focused) .hortus-tab-bar tab {
    color: alpha(currentColor, 0.72);
}

.hortus-edge-split-drop {
    padding: 0 8px;
    border-left: 2px solid @accent_color;
    background-color: alpha(@accent_bg_color, 0.22);
}

.hortus-tab-overview {
    background-color: @view_bg_color;
    color: @view_fg_color;
}

.hortus-overview-header {
    padding: 5px 10px;
    box-shadow: inset 0 -1px alpha(currentColor, 0.12);
}

.hortus-overview-card {
    border-radius: 9px;
    background-color: alpha(currentColor, 0.045);
}

.hortus-overview-card.selected {
    background-color: alpha(@accent_bg_color, 0.10);
}

.hortus-content-surface {
    background-color: @view_bg_color;
    color: @view_fg_color;
}

.hortus-sidebar-region {
    background-color: @sidebar_bg_color;
}

.hortus-sidebar-region separator {
    background-color: alpha(currentColor, 0.08);
}

.hortus-tree-list {
    background: transparent;
}

.hortus-tree-list row {
    border-radius: 7px;
    margin: 1px 6px;
    padding: 3px 6px;
    transition: background-color 120ms ease;
}

.hortus-tree-list row:hover {
    background-color: alpha(currentColor, 0.05);
}

.hortus-tree-list row:selected {
    background-color: alpha(@accent_bg_color, 0.15);
    color: @accent_color;
}

.hortus-tree-icon {
    opacity: 0.78;
}

.hortus-note-view {
    line-height: 1.58;
    background-color: @view_bg_color;
    color: @view_fg_color;
}

.hortus-outline-h1,
.hortus-outline-h2 {
    font-weight: 600;
}

.hortus-outline-sub {
    opacity: 0.80;
}

.hortus-outline-btn {
    border-radius: 7px;
    padding: 4px 10px;
    min-height: 26px;
    transition: background-color 120ms ease, color 120ms ease;
}

.hortus-outline-btn:hover {
    background-color: alpha(currentColor, 0.055);
}

.hortus-outline-btn.hortus-outline-active {
    background-color: alpha(@accent_bg_color, 0.15);
    color: @accent_color;
    font-weight: 600;
}

.hortus-panel-header {
    padding: 8px 10px 6px 10px;
}

.hortus-files-actions {
    padding: 4px 8px 2px 8px;
}

.hortus-files-actions button {
    min-width: 26px;
    min-height: 26px;
    padding: 2px 4px;
    border-radius: 6px;
    opacity: 0.72;
    transition: opacity 120ms ease, background-color 120ms ease;
}

.hortus-files-actions button:hover {
    opacity: 1.0;
}

.hortus-sidebar-resize-handle {
    background-color: transparent;
}

.hortus-sidebar-resize-line {
    min-width: 2px;
    background-color: transparent;
    transition: background-color 120ms ease;
}

.hortus-sidebar-resize-handle:hover .hortus-sidebar-resize-line,
.hortus-sidebar-resize-handle.dragging .hortus-sidebar-resize-line {
    background-color: alpha(@accent_bg_color, 0.55);
}

.hortus-mode-badge {
    font-size: 0.80em;
    font-weight: 600;
    padding: 3px 9px;
    border-radius: 999px;
    background-color: alpha(@accent_bg_color, 0.13);
    color: @accent_color;
    border: none;
}

.hortus-source-line-highlight {
    box-shadow: inset 0 0 0 2px alpha(@accent_color, 0.55);
}

.hortus-reading-view,
.hortus-embedded-reading-view {
    line-height: 1.58;
    background-color: transparent;
    color: @view_fg_color;
}

.hortus-plain-text-view {
    font-family: monospace;
    line-height: 1.50;
    background-color: @view_bg_color;
    color: @view_fg_color;
}

.hortus-reading-view.hortus-plain-text-view {
    background-color: transparent;
}

.hortus-reading-box {
    padding: 0px;
}

.hortus-diagram-card {
    border-radius: 0px;
    border: none;
    background-color: transparent;
    padding: 0px;
}

.hortus-diagram-tools {
    background-color: alpha(@popover_bg_color, 0.92);
    border: 1px solid alpha(currentColor, 0.11);
    border-radius: 999px;
    padding: 2px 3px;
    box-shadow: 0 2px 8px alpha(black, 0.12);
}

.hortus-live-block-frame {
    border-radius: 10px;
}

.hortus-live-block-math-card {
    border-radius: 0px;
    border: none;
    background-color: transparent;
    padding: 0px;
}

.hortus-live-block-image-card {
    border-radius: 10px;
    padding: 0px;
}

.hortus-frontmatter-bar {
    background-color: transparent;
    border: none;
    padding: 0px;
    margin: 0px;
    min-height: 0px;
    line-height: 1.52;
}

.hortus-diagram-fallback,
.hortus-math-fallback,
.hortus-media-placeholder {
    border-radius: 10px;
    border: 1px solid alpha(currentColor, 0.11);
    background-color: alpha(currentColor, 0.035);
    padding: 10px 14px;
}

.hortus-fallback-code {
    background-color: transparent;
    font-size: 0.90em;
}

.hortus-embed-card,
.hortus-note-view .hortus-embed-card {
    border-radius: 12px;
    border: 1px solid alpha(currentColor, 0.09);
    border-left: 3px solid alpha(@accent_bg_color, 0.65);
    background-color: alpha(currentColor, 0.025);
    padding: 10px 12px;
    line-height: 1.25;
}

.hortus-embed-header {
    padding: 2px 4px;
    font-weight: 600;
    font-size: 0.92em;
    border-radius: 6px;
}

.hortus-table-wrap {
    border-radius: 10px;
    border: 1px solid alpha(currentColor, 0.09);
    background-color: alpha(currentColor, 0.015);
    line-height: 1.28;
}

.hortus-table-header-cell {
    border-bottom: 1px solid alpha(currentColor, 0.16);
    background-color: alpha(currentColor, 0.055);
}

.hortus-table-body-cell {
    border-bottom: 1px solid alpha(currentColor, 0.065);
}

.hortus-table-row-even {
    background-color: alpha(currentColor, 0.024);
}

.hortus-table-last-row {
    border-bottom: none;
}

.hortus-table-cell-text {
    background-color: transparent;
}

.hortus-table-header {
    font-weight: 700;
}

.hortus-table-cell-editing {
    box-shadow: inset 0 0 0 1.5px alpha(@accent_color, 0.88);
    background-color: alpha(@accent_bg_color, 0.06);
}

.hortus-table-cell-editor,
.hortus-table-cell-editor text,
.hortus-note-view .hortus-table-cell-editor,
.hortus-note-view .hortus-table-cell-editor text {
    background-color: transparent;
    color: @view_fg_color;
    border: none;
    outline: none;
    box-shadow: none;
    padding: 0px;
    margin: 0px;
    line-height: 1.28;
}

.hortus-table-action-bar {
    background-color: alpha(@popover_bg_color, 0.96);
    border: 1px solid alpha(currentColor, 0.14);
    border-radius: 10px;
    padding: 3px 5px;
    box-shadow: 0 4px 14px alpha(black, 0.16), 0 1px 3px alpha(black, 0.08);
}

.hortus-table-action-bar button,
.hortus-table-action-bar togglebutton {
    min-width: 26px;
    min-height: 26px;
    padding: 2px 5px;
    border-radius: 6px;
}

.hortus-table-action-bar togglebutton:checked {
    background-color: alpha(@accent_bg_color, 0.18);
    color: @accent_color;
}

.hortus-table-action-bar separator {
    margin: 4px 2px;
    background-color: alpha(currentColor, 0.12);
}

.hortus-table-context-menu {
    padding: 4px;
}

.hortus-table-context-menu button {
    padding: 5px 10px;
    border-radius: 6px;
}

.hortus-code-card,
.hortus-note-view .hortus-code-card {
    border-radius: 10px;
    border: 1px solid alpha(currentColor, 0.10);
    background-color: alpha(currentColor, 0.052);
    line-height: 1.25;
}

.hortus-code-card-editing,
.hortus-note-view .hortus-code-card-editing {
    border-color: alpha(@accent_color, 0.42);
    box-shadow: inset 0 0 0 1px alpha(@accent_color, 0.22);
}

.hortus-code-header {
    padding: 4px 8px 4px 14px;
    border-bottom: 1px solid alpha(currentColor, 0.06);
    background-color: alpha(currentColor, 0.018);
}

.hortus-code-lang {
    font-family: monospace;
    font-size: 0.80em;
    font-weight: 600;
    opacity: 0.72;
}

.hortus-code-copy-btn {
    min-width: 24px;
    min-height: 24px;
    padding: 2px 4px;
    border-radius: 6px;
    opacity: 0.72;
    transition: opacity 120ms ease, background-color 120ms ease;
}

.hortus-code-copy-btn:hover {
    opacity: 1.0;
}

.hortus-code-copy-floating {
    margin: 6px 8px 0px 0px;
    background-color: alpha(@view_bg_color, 0.82);
    border: 1px solid alpha(currentColor, 0.11);
}

.hortus-code-scroll {
    background-color: transparent;
}

.hortus-code-view,
.hortus-code-view text,
.hortus-note-view .hortus-code-view,
.hortus-note-view .hortus-code-view text {
    font-family: monospace;
    font-size: 0.94em;
    line-height: 1.45;
    background-color: transparent;
    color: @view_fg_color;
}

.hortus-focus-overlay {
    background-color: @window_bg_color;
}

.hortus-focus-bar {
    padding: 3px 6px;
    border-radius: 999px;
    background-color: alpha(@popover_bg_color, 0.88);
    border: 1px solid alpha(currentColor, 0.10);
    box-shadow: 0 2px 10px alpha(black, 0.12), 0 1px 2px alpha(black, 0.06);
}

.hortus-focus-bar button,
.hortus-focus-bar togglebutton,
.hortus-focus-bar menubutton > button {
    min-width: 28px;
    min-height: 28px;
    padding: 2px 5px;
    border-radius: 999px;
}

.hortus-focus-bar .hortus-focus-zoom-btn {
    padding: 2px 6px;
    font-size: 0.88em;
    font-weight: 600;
    color: alpha(@popover_fg_color, 0.86);
}

.hortus-focus-bar .hortus-focus-text-btn {
    padding: 2px 8px;
    font-size: 0.88em;
}

.hortus-focus-sep {
    min-width: 1px;
    min-height: 16px;
    margin: 0px 3px;
    background-color: alpha(currentColor, 0.12);
}

.hortus-focus-bar togglebutton:checked {
    background-color: alpha(@accent_bg_color, 0.16);
    color: @accent_color;
}

.hortus-reading-hr {
    min-height: 1px;
    margin: 10px 0px;
    background-color: alpha(currentColor, 0.20);
    opacity: 1.0;
}

.hortus-reading-hr.hortus-reading-hr-hc {
    background-color: alpha(currentColor, 0.42);
}

.hortus-notice {
    padding: 6px 12px;
    background-color: alpha(@accent_bg_color, 0.12);
    border-bottom: 1px solid alpha(currentColor, 0.08);
}

.hortus-notice-error {
    background-color: alpha(@error_bg_color, 0.18);
}

.hortus-notice-warning {
    background-color: alpha(@warning_bg_color, 0.18);
}

.hortus-notice label {
    font-size: 0.94em;
}

.hortus-find-bar {
    background-color: @window_bg_color;
    border-bottom: 1px solid alpha(currentColor, 0.08);
    padding: 4px 10px;
}

.hortus-search-group {
    background-color: alpha(currentColor, 0.026);
    border: 1px solid alpha(currentColor, 0.075);
    border-radius: 10px;
    padding: 4px;
    margin-bottom: 6px;
}

.hortus-result-row {
    padding: 6px 9px;
    border-radius: 7px;
    transition: background-color 120ms ease;
}

.hortus-result-row:hover {
    background-color: alpha(currentColor, 0.055);
}

.hortus-result-title {
    font-weight: 600;
    font-size: 0.96em;
}

.hortus-result-meta {
    font-size: 0.84em;
    opacity: 0.66;
}

.hortus-result-snippet {
    font-size: 0.88em;
    opacity: 0.88;
}

.hortus-quick-open {
    min-width: 520px;
}

.hortus-quick-open-list {
    background: transparent;
    padding: 6px;
}

.hortus-quick-open-list row {
    padding: 6px 10px;
    border-radius: 7px;
    margin: 1px 0px;
    transition: background-color 120ms ease;
}

.hortus-quick-open-list row:hover {
    background-color: alpha(currentColor, 0.055);
}

.hortus-quick-open-list row:selected,
.hortus-quick-open-list row:selected:hover {
    background-color: alpha(@accent_bg_color, 0.16);
    color: @accent_color;
}

.hortus-completion-panel {
    background-color: @popover_bg_color;
    border: 1px solid alpha(currentColor, 0.12);
    border-radius: 12px;
    box-shadow: 0 6px 20px alpha(black, 0.18), 0 1px 4px alpha(black, 0.08);
    padding: 5px;
}

.hortus-completion-popover list {
    background: transparent;
}

.hortus-completion-popover row {
    padding: 5px 10px;
    border-radius: 7px;
    margin: 1px 0px;
    transition: background-color 120ms ease;
}

.hortus-completion-popover row:hover {
    background-color: alpha(currentColor, 0.055);
}

.hortus-completion-popover row:selected,
.hortus-completion-popover row:selected:hover {
    background-color: alpha(@accent_bg_color, 0.16);
    color: @accent_color;
}

.hortus-math-inline-fallback {
    border-radius: 4px;
    background-color: alpha(currentColor, 0.07);
    padding: 0px 3px;
}

.hortus-tag-chip {
    padding: 4px 11px;
    border-radius: 999px;
    font-size: 0.90em;
    background-color: alpha(currentColor, 0.055);
    border: 1px solid transparent;
    transition: background-color 120ms ease, border-color 120ms ease;
}

.hortus-tag-chip:hover {
    background-color: alpha(currentColor, 0.10);
}

.hortus-tag-chip.hortus-tag-chip-selected {
    background-color: alpha(@accent_bg_color, 0.16);
    color: @accent_color;
    border: 1px solid alpha(@accent_bg_color, 0.30);
    font-weight: 600;
}

.hortus-tag-chip.hortus-tag-chip-selected:hover,
.hortus-tag-chip.hortus-tag-chip-selected:active {
    background-color: alpha(@accent_bg_color, 0.22);
    color: @accent_color;
}

.hortus-tag-chip.hortus-tag-chip-selected.hortus-tag-chip-selected-hc {
    background-color: alpha(@accent_bg_color, 0.28);
    color: @accent_color;
    border: 1.5px solid @accent_color;
}

.hortus-backlink-row {
    padding: 6px 10px;
    border-radius: 8px;
    transition: background-color 120ms ease;
}

.hortus-backlink-row:hover {
    background-color: alpha(currentColor, 0.055);
}

.hortus-tool-strip {
    padding: 0;
    background-color: transparent;
}

.hortus-sidebar-region separator.hortus-dock-group-sep,
.hortus-dock-group-sep {
    min-width: 1px;
    min-height: 16px;
    margin: 0 7px;
    background-color: alpha(currentColor, 0.36);
}

.hortus-tool-tab:focus-visible {
    outline: 2px solid @accent_color;
    outline-offset: -2px;
}

.hortus-tool-tab {
    min-width: 25px;
    min-height: 26px;
    padding: 0px;
    border-radius: 7px;
    color: alpha(@window_fg_color, 0.72);
    transition: background-color 140ms ease, color 140ms ease;
}

.hortus-tool-tab:hover {
    background-color: alpha(currentColor, 0.055);
    color: @window_fg_color;
}

.hortus-tool-tab.selected {
    background-color: alpha(@accent_bg_color, 0.15);
    color: @accent_color;
    font-weight: 600;
}

.hortus-tool-tab.selected:hover {
    background-color: alpha(@accent_bg_color, 0.22);
    color: @accent_color;
}

.hortus-term-idx-badge {
    min-width: 11px;
    min-height: 11px;
    padding: 0px 2px;
    margin: 0px 1px 0px 0px;
    border-radius: 999px;
    background-color: @sidebar_bg_color;
    color: alpha(@window_fg_color, 0.74);
    font-size: 9px;
    font-weight: 700;
    font-feature-settings: "tnum" 1;
    box-shadow: 0 0 0 1px alpha(currentColor, 0.22);
}

.hortus-tool-tab.selected .hortus-term-idx-badge {
    background-color: @accent_bg_color;
    color: @accent_fg_color;
    box-shadow: none;
}

menubutton.hortus-tool-action-btn {
    min-width: 0;
    min-height: 0;
    padding: 0;
    margin: 0;
}

button.hortus-tool-action-btn,
.hortus-tool-action-btn > button,
.hortus-tool-action-btn button {
    min-width: 26px;
    min-height: 26px;
    padding: 0px;
    margin: 0;
    border-radius: 6px;
}

.hortus-tool-empty {
    padding: 18px;
}

.hortus-terminal-surface {
    background-color: @view_bg_color;
    color: @view_fg_color;
}

.hortus-terminal-viewport {
    padding: 8px 4px 8px 12px;
}

.hortus-terminal-bg-probe {
    color: @view_bg_color;
    min-width: 0;
    min-height: 0;
    padding: 0;
    margin: 0;
}

.hortus-terminal-scrollbar {
    background-color: transparent;
    border: none;
    padding: 2px 2px;
}

.hortus-terminal-scrollbar trough {
    background-color: transparent;
    border: none;
    min-width: 6px;
}

.hortus-terminal-scrollbar slider {
    min-width: 5px;
    min-height: 28px;
    border-radius: 999px;
    background-color: alpha(currentColor, 0.22);
    transition: background-color 140ms ease;
}

.hortus-terminal-scrollbar slider:hover {
    background-color: alpha(currentColor, 0.42);
}

.hortus-terminal-scrollbar slider:active {
    background-color: alpha(@accent_bg_color, 0.72);
}

.hortus-terminal-status {
    padding: 6px 12px;
    background-color: alpha(@warning_bg_color, 0.13);
    border-bottom: 1px solid alpha(currentColor, 0.08);
}

.hortus-terminal-status button {
    border-radius: 6px;
    padding: 2px 8px;
    min-height: 24px;
}

.hortus-diff-hunk-header {
    padding: 4px 8px;
    border-radius: 6px;
    background-color: alpha(@accent_bg_color, 0.10);
    font-family: monospace;
    font-size: 0.88em;
}

.hortus-diff-add {
    background-color: alpha(@success_color, 0.16);
    color: @view_fg_color;
    font-family: monospace;
    font-size: 0.88em;
}

.hortus-diff-del {
    background-color: alpha(@error_color, 0.16);
    color: @view_fg_color;
    font-family: monospace;
    font-size: 0.88em;
}

.hortus-diff-ctx {
    font-family: monospace;
    font-size: 0.88em;
    opacity: 0.85;
}

.hortus-settings-default-pill {
    padding: 2px 8px;
    border-radius: 999px;
    background-color: alpha(@accent_color, 0.14);
    color: @accent_color;
    font-size: 0.80em;
    font-weight: 600;
}

.hortus-settings-radio-dot {
    min-width: 14px;
    min-height: 14px;
    border-radius: 999px;
    border: 1.5px solid alpha(@window_fg_color, 0.30);
    background-color: transparent;
}

.hortus-settings-radio-dot.selected {
    border-color: @accent_color;
    background-color: @accent_color;
    box-shadow: inset 0 0 0 3px @window_bg_color;
}

row.hortus-settings-selected-row {
    background-color: alpha(@accent_color, 0.08);
}

.hortus-settings-probe-row {
    min-height: 0px;
}

.hortus-settings-probe-box {
    padding: 6px 12px 8px 12px;
}

.hortus-settings-probe-ok {
    color: @success_color;
}

.hortus-settings-probe-err {
    color: @error_color;
}

.hortus-settings-proto-toggle {
    min-height: 28px;
}

.hortus-settings-proto-toggle button {
    min-height: 26px;
    padding: 2px 12px;
    font-size: 0.88em;
}

.hortus-settings-add-popover {
    padding: 4px;
}

.hortus-settings-add-popover button {
    padding: 6px 10px;
    border-radius: 6px;
}

.hortus-settings-conn-box {
    padding: 10px 12px 12px 12px;
}

.hortus-settings-conn-warn {
    color: @warning_color;
}

.hortus-settings-cap-chip {
    padding: 2px 8px;
    border-radius: 999px;
    background-color: alpha(currentColor, 0.08);
    font-size: 0.78em;
}

.hortus-settings-error-label {
    color: @error_color;
}

.hortus-agent-topbar {
    min-height: 40px;
    padding: 6px 12px;
    border-bottom: 1px solid alpha(currentColor, 0.06);
}

dropdown.hortus-agent-profile-combo {
    min-height: 28px;
    min-width: 0px;
}

dropdown.hortus-agent-profile-combo > button {
    min-height: 28px;
    min-width: 0px;
    padding: 3px 6px;
    border-radius: 7px;
    border: none;
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    font-size: 0.88em;
    font-weight: 600;
    transition: background-color 120ms ease;
}

dropdown.hortus-agent-profile-combo > button:hover,
dropdown.flat.hortus-agent-profile-combo > button:hover {
    background-color: alpha(currentColor, 0.065);
}

.hortus-agent-status-dot {
    min-width: 7px;
    min-height: 7px;
    border-radius: 999px;
    transition: background-color 140ms ease;
}

.hortus-agent-dot-idle {
    background-color: alpha(currentColor, 0.22);
}

.hortus-agent-dot-ready {
    background-color: alpha(currentColor, 0.40);
}

.hortus-agent-dot-running {
    background-color: @accent_color;
}

.hortus-agent-dot-warn {
    background-color: @warning_color;
}

.hortus-agent-dot-err {
    background-color: @error_color;
}

.hortus-agent-phase-hint {
    font-size: 0.78em;
    color: alpha(@window_fg_color, 0.58);
}

menubutton.hortus-agent-topbar-btn {
    min-width: 0px;
    min-height: 0px;
    padding: 0px;
    margin: 0px;
}

button.hortus-agent-topbar-btn,
button.flat.hortus-agent-topbar-btn,
menubutton.hortus-agent-topbar-btn > button,
menubutton.flat.hortus-agent-topbar-btn > button {
    min-width: 28px;
    min-height: 28px;
    padding: 0px;
    margin: 0px;
    border-radius: 7px;
    opacity: 0.72;
    transition: opacity 120ms ease, background-color 120ms ease;
}

button.hortus-agent-topbar-btn:hover,
button.flat.hortus-agent-topbar-btn:hover,
menubutton.hortus-agent-topbar-btn > button:hover,
menubutton.flat.hortus-agent-topbar-btn > button:hover {
    opacity: 1.0;
    background-color: alpha(currentColor, 0.07);
}

.hortus-agent-more-popover contents {
    padding: 4px;
}

.hortus-agent-more-menu-item {
    min-height: 30px;
    padding: 4px 10px;
    border-radius: 6px;
    font-weight: 400;
}

.hortus-agent-more-menu-item:hover {
    background-color: alpha(currentColor, 0.065);
}

.hortus-agent-error-banner {
    padding: 7px 10px;
    background-color: alpha(@error_color, 0.10);
    border-bottom: 1px solid alpha(currentColor, 0.07);
    color: @window_fg_color;
    font-size: 0.86em;
}

button.hortus-agent-retry-btn {
    min-height: 24px;
    min-width: 0px;
    padding: 1px 9px;
    border-radius: 6px;
    border: 1px solid alpha(currentColor, 0.16);
    background-color: @card_bg_color;
    background-image: none;
    box-shadow: none;
    color: @window_fg_color;
    font-size: 0.88em;
    font-weight: 600;
    transition: background-color 120ms ease;
}

button.hortus-agent-retry-btn:hover {
    background-color: alpha(currentColor, 0.07);
}

.hortus-agent-user-card {
    background-color: alpha(currentColor, 0.055);
    border: none;
    border-radius: 12px;
    padding: 10px 13px;
}

.hortus-agent-user-context-row {
    margin-bottom: 2px;
}

.hortus-agent-user-context-badge {
    padding: 1px 7px;
    border-radius: 999px;
    background-color: alpha(currentColor, 0.08);
    color: alpha(@window_fg_color, 0.78);
    font-size: 0.78em;
    font-weight: 500;
}

.hortus-agent-assistant-card {
    background-color: transparent;
    border: none;
    border-radius: 0px;
    padding: 2px 0px 6px 0px;
}

.hortus-agent-assistant-text,
.hortus-agent-assistant-text text {
    background-color: transparent;
    color: @window_fg_color;
    line-height: 1.54;
}

.hortus-agent-rich-body {
    padding: 0px;
}

.hortus-agent-rich-body .hortus-embedded-reading-view,
.hortus-agent-rich-body .hortus-embedded-reading-view text {
    background-color: transparent;
    color: @window_fg_color;
    line-height: 1.54;
}

.hortus-agent-rich-body .hortus-code-card {
    border-radius: 8px;
}

.hortus-agent-rich-body .hortus-code-header {
    padding: 3px 6px 3px 10px;
}

.hortus-agent-rich-body .hortus-table-wrap {
    border-radius: 8px;
}

.hortus-agent-rich-body .hortus-diagram-card {
    border-radius: 8px;
}

.hortus-agent-rich-body .hortus-diagram-tools {
    padding: 1px 2px;
}

.hortus-agent-rich-body .hortus-diagram-tools button,
.hortus-agent-rich-body .hortus-diagram-tools menubutton > button {
    min-width: 24px;
    min-height: 24px;
    padding: 2px;
}

.hortus-agent-card-footer {
    margin-top: 8px;
    padding-top: 0px;
    border-top: none;
}

.hortus-agent-card-action-btn {
    min-width: 28px;
    min-height: 28px;
    padding: 0px;
    border-radius: 6px;
    opacity: 0.56;
    transition: opacity 120ms ease, background-color 120ms ease;
}

.hortus-agent-card-action-btn:hover {
    opacity: 1.0;
}

.hortus-agent-trace-group,
.hortus-agent-trace-row {
    background-color: transparent;
    border: none;
    border-radius: 0px;
    padding: 0px;
    margin: 0px;
}

button.hortus-agent-trace-group-toggle {
    min-height: 22px;
    padding: 1px 4px 1px 2px;
    border-radius: 5px;
    border: none;
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    color: alpha(@window_fg_color, 0.66);
    font-size: 0.84em;
    font-weight: 400;
    transition: color 120ms ease, background-color 120ms ease;
}

button.hortus-agent-trace-group-toggle:hover {
    color: alpha(@window_fg_color, 0.90);
    background-color: alpha(currentColor, 0.045);
}

.hortus-agent-trace-chevron {
    opacity: 0.68;
}

.hortus-agent-trace-expander title {
    min-height: 22px;
    padding: 1px 4px 1px 2px;
    border-radius: 5px;
    color: alpha(@window_fg_color, 0.68);
    background-color: transparent;
    transition: color 120ms ease, background-color 120ms ease;
}

.hortus-agent-trace-expander title:hover {
    color: alpha(@window_fg_color, 0.92);
    background-color: alpha(currentColor, 0.045);
}

.hortus-agent-trace-expander title > expander {
    min-width: 12px;
    min-height: 12px;
    -gtk-icon-size: 12px;
    opacity: 0.60;
}

.hortus-agent-trace-title {
    color: alpha(@window_fg_color, 0.70);
    font-size: 0.84em;
    font-weight: 400;
}

.hortus-agent-trace-expander title:hover .hortus-agent-trace-title {
    color: alpha(@window_fg_color, 0.94);
}

.hortus-agent-trace-body {
    border-left: 1.5px solid alpha(currentColor, 0.14);
    margin-left: 5px;
    margin-top: 2px;
    margin-bottom: 4px;
    padding-left: 9px;
}

.hortus-agent-trace-status {
    font-size: 0.90em;
    padding: 0px 2px;
}

.hortus-agent-trace-status-running {
    color: alpha(@window_fg_color, 0.54);
}

.hortus-agent-trace-status-done {
    color: alpha(@window_fg_color, 0.42);
}

.hortus-agent-trace-status-err {
    color: alpha(@error_color, 0.88);
}

.hortus-agent-thought-text,
.hortus-agent-thought-text text {
    background-color: transparent;
    color: alpha(@window_fg_color, 0.68);
    font-size: 0.84em;
    line-height: 1.46;
}

.hortus-agent-tool-output,
.hortus-agent-tool-output text {
    background-color: transparent;
    color: alpha(@window_fg_color, 0.74);
    font-family: monospace;
    font-size: 0.82em;
    line-height: 1.42;
}

.hortus-agent-approval-card {
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: none;
    border-left: 1.5px solid alpha(@accent_color, 0.55);
    border-radius: 0px;
    margin-left: 5px;
    padding: 2px 0px 2px 9px;
}

.hortus-agent-approval-command {
    font-family: monospace;
    font-size: 0.84em;
    line-height: 1.42;
    color: alpha(@window_fg_color, 0.88);
}

button.hortus-agent-approval-icon-btn,
button.flat.hortus-agent-approval-icon-btn {
    min-width: 26px;
    min-height: 26px;
    padding: 0px;
    margin: 0px;
    border-radius: 6px;
    border: none;
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    -gtk-icon-size: 14px;
    transition: background-color 120ms ease, color 120ms ease, opacity 120ms ease;
}

button.hortus-agent-approval-allow-btn,
button.flat.hortus-agent-approval-allow-btn {
    color: alpha(@accent_color, 0.88);
}

button.hortus-agent-approval-allow-btn:hover,
button.flat.hortus-agent-approval-allow-btn:hover {
    color: @accent_color;
    background-color: alpha(@accent_bg_color, 0.14);
}

button.hortus-agent-approval-allow-btn:active,
button.flat.hortus-agent-approval-allow-btn:active {
    background-color: alpha(@accent_bg_color, 0.22);
}

button.hortus-agent-approval-deny-btn,
button.flat.hortus-agent-approval-deny-btn {
    color: alpha(@window_fg_color, 0.60);
}

button.hortus-agent-approval-deny-btn:hover,
button.flat.hortus-agent-approval-deny-btn:hover {
    color: alpha(@error_color, 0.92);
    background-color: alpha(@error_color, 0.12);
}

button.hortus-agent-approval-deny-btn:active,
button.flat.hortus-agent-approval-deny-btn:active {
    background-color: alpha(@error_color, 0.18);
}

button.hortus-agent-approval-always-btn,
button.flat.hortus-agent-approval-always-btn {
    min-width: 0px;
    min-height: 24px;
    padding: 1px 6px;
    margin: 0px;
    border-radius: 6px;
    border: none;
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    color: alpha(@window_fg_color, 0.56);
    font-size: 0.80em;
    font-weight: 400;
    transition: background-color 120ms ease, color 120ms ease, opacity 120ms ease;
}

button.hortus-agent-approval-always-btn:hover,
button.flat.hortus-agent-approval-always-btn:hover {
    background-color: alpha(currentColor, 0.065);
    color: alpha(@window_fg_color, 0.90);
}

button.hortus-agent-approval-always-btn:active,
button.flat.hortus-agent-approval-always-btn:active {
    background-color: alpha(currentColor, 0.11);
}

button.hortus-agent-approval-icon-btn:disabled,
button.flat.hortus-agent-approval-icon-btn:disabled,
button.hortus-agent-approval-always-btn:disabled,
button.flat.hortus-agent-approval-always-btn:disabled {
    opacity: 0.40;
}

.hortus-agent-approval-resolved {
    background-color: transparent;
    border: none;
    border-radius: 0px;
    margin-left: 0px;
    padding: 1px 4px 1px 2px;
    min-height: 22px;
}

.hortus-agent-approval-resolved-title {
    font-size: 0.84em;
    color: alpha(@window_fg_color, 0.62);
}

.hortus-agent-approval-status-done {
    font-size: 0.80em;
    color: alpha(@window_fg_color, 0.52);
}

.hortus-agent-approval-status-err {
    font-size: 0.80em;
    color: alpha(@error_color, 0.86);
}

.hortus-agent-approval-status-muted {
    font-size: 0.80em;
    color: alpha(@window_fg_color, 0.48);
}

.hortus-agent-composer {
    padding: 6px 10px 10px 10px;
}

.hortus-agent-composer-card {
    border-radius: 14px;
    border: 1px solid alpha(currentColor, 0.09);
    background-color: alpha(currentColor, 0.045);
    padding: 8px 8px 7px 8px;
    transition: border-color 140ms ease, background-color 140ms ease;
}

.hortus-agent-composer-card:focus-within {
    border-color: alpha(@accent_color, 0.50);
    box-shadow: none;
    background-color: alpha(currentColor, 0.045);
}

.hortus-agent-context-chips-flow {
    margin-bottom: 4px;
}

.hortus-agent-context-chip {
    background-color: alpha(currentColor, 0.075);
    color: @window_fg_color;
    border: 1px solid alpha(currentColor, 0.10);
    border-radius: 999px;
    padding: 1px 4px 1px 7px;
    font-size: 0.80em;
}

.hortus-agent-chip-remove-btn {
    min-width: 16px;
    min-height: 16px;
    padding: 0px;
    border-radius: 999px;
    opacity: 0.66;
    transition: opacity 120ms ease, background-color 120ms ease;
}

.hortus-agent-chip-remove-btn:hover {
    opacity: 1.0;
}

.hortus-agent-input-view {
    background-color: transparent;
    color: @window_fg_color;
    padding: 4px 2px 2px 2px;
}

.hortus-agent-input-view text {
    background-color: transparent;
    color: @window_fg_color;
    padding: 0px;
}

/* 跨主题兜底：用户级样式表可能把 textview.inline 之外的视图重新涂底，
   这里以高特指声明保持透明（选中高亮由 textview > text:selected 独立负责）。 */
textview.inline,
textview.inline:disabled,
textview.inline:backdrop,
textview.inline > text,
textview.inline > text:disabled,
textview.inline > text:backdrop {
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: none;
}

.hortus-agent-input-scroll,
.hortus-agent-input-scroll > viewport {
    background-color: transparent;
    border: none;
    box-shadow: none;
}

/* 避免 libadwaita 默认纵向滚动条 slider（min-height: 40px）把单行输入区硬撑高至 ~58px */
.hortus-agent-input-scroll scrollbar.vertical,
.hortus-agent-input-scroll scrollbar.vertical trough {
    min-height: 0px;
    margin: 0px;
    padding: 0px;
}

.hortus-agent-input-scroll scrollbar.vertical slider {
    min-height: 14px;
    border-width: 2px;
    margin: 0px;
}

.hortus-agent-input-placeholder {
    color: alpha(@window_fg_color, 0.44);
    padding: 4px 2px 2px 3px;
}

.hortus-agent-composer-controls {
    margin-top: 4px;
}

menubutton.hortus-agent-mt-btn,
menubutton.flat.hortus-agent-mt-btn,
menubutton.hortus-agent-ctrl-flat-btn,
menubutton.flat.hortus-agent-ctrl-flat-btn {
    min-width: 0px;
    min-height: 0px;
    padding: 0px;
    margin: 0px;
}

menubutton.hortus-agent-mt-btn > button,
menubutton.flat.hortus-agent-mt-btn > button,
menubutton.hortus-agent-mt-btn > button.toggle,
menubutton.hortus-agent-ctrl-flat-btn > button,
menubutton.flat.hortus-agent-ctrl-flat-btn > button,
menubutton.hortus-agent-ctrl-flat-btn > button.toggle,
menubutton.hortus-agent-ctrl-flat-btn > button.image-button {
    min-height: 24px;
    min-width: 0px;
    padding: 1px 4px;
    margin: 0px;
    border-radius: 6px;
    border: none;
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    color: alpha(@window_fg_color, 0.68);
    font-size: 0.80em;
    font-weight: 500;
    transition: background-color 120ms ease, color 120ms ease, opacity 120ms ease;
}

menubutton.hortus-agent-mt-btn > button:hover,
menubutton.flat.hortus-agent-mt-btn > button:hover,
menubutton.hortus-agent-ctrl-flat-btn > button:hover,
menubutton.flat.hortus-agent-ctrl-flat-btn > button:hover {
    background-color: alpha(currentColor, 0.07);
    color: @window_fg_color;
}

menubutton.hortus-agent-mt-btn > button:active,
menubutton.flat.hortus-agent-mt-btn > button:active,
menubutton.hortus-agent-ctrl-flat-btn > button:active,
menubutton.flat.hortus-agent-ctrl-flat-btn > button:active {
    background-color: alpha(currentColor, 0.11);
}

menubutton.hortus-agent-mt-btn.hortus-agent-mt-muted > button,
menubutton.flat.hortus-agent-mt-btn.hortus-agent-mt-muted > button,
menubutton.hortus-agent-mt-btn > button:disabled,
menubutton.flat.hortus-agent-mt-btn > button:disabled {
    opacity: 0.48;
}

menubutton.hortus-agent-attach-btn > button,
menubutton.flat.hortus-agent-attach-btn > button,
menubutton.flat.hortus-agent-ctrl-flat-btn.hortus-agent-attach-btn > button,
menubutton.flat.hortus-agent-ctrl-flat-btn.hortus-agent-attach-btn > button.toggle,
menubutton.flat.hortus-agent-attach-btn > button.image-button,
menubutton.hortus-agent-perm-compact > button,
menubutton.flat.hortus-agent-perm-compact > button,
menubutton.flat.hortus-agent-ctrl-flat-btn.hortus-agent-perm-compact > button,
menubutton.flat.hortus-agent-ctrl-flat-btn.hortus-agent-perm-compact > button.toggle {
    min-width: 24px;
    min-height: 24px;
    padding: 0px;
}

menubutton.hortus-agent-attach-btn > button image {
    -gtk-icon-size: 12px;
}

menubutton.hortus-agent-perm-auto > button,
menubutton.flat.hortus-agent-ctrl-flat-btn.hortus-agent-perm-auto > button,
menubutton.flat.hortus-agent-ctrl-flat-btn.hortus-agent-perm-auto > button.toggle,
menubutton.flat.hortus-agent-ctrl-flat-btn.hortus-agent-perm-auto > button:hover {
    color: @accent_color;
}

menubutton.hortus-agent-perm-readonly > button,
menubutton.flat.hortus-agent-ctrl-flat-btn.hortus-agent-perm-readonly > button,
menubutton.flat.hortus-agent-ctrl-flat-btn.hortus-agent-perm-readonly > button.toggle,
menubutton.flat.hortus-agent-ctrl-flat-btn.hortus-agent-perm-readonly > button:hover {
    color: @warning_color;
}

.hortus-agent-mt-chevron {
    opacity: 0.64;
}

popover.hortus-agent-composer-popover > contents {
    padding: 5px;
}

.hortus-agent-popover-section {
    font-size: 0.78em;
    font-weight: 600;
    color: alpha(@window_fg_color, 0.50);
    padding: 3px 8px 2px 8px;
}

button.hortus-agent-popover-item {
    min-height: 28px;
    padding: 4px 8px;
    border-radius: 6px;
    font-weight: 400;
}

button.hortus-agent-popover-item:hover {
    background-color: alpha(currentColor, 0.065);
}

.hortus-agent-popover-tag {
    font-size: 0.78em;
    padding: 1px 6px;
    border-radius: 999px;
    background-color: alpha(currentColor, 0.075);
    color: alpha(@window_fg_color, 0.66);
}

.hortus-agent-popover-sep {
    margin: 3px 4px;
}

.hortus-agent-popover-search {
    min-height: 28px;
    margin: 1px 2px 3px 2px;
    font-size: 0.88em;
}

.hortus-agent-popover-scroll,
.hortus-agent-popover-scroll > viewport {
    background-color: transparent;
    border: none;
    box-shadow: none;
}

.hortus-agent-popover-empty {
    font-size: 0.84em;
    color: alpha(@window_fg_color, 0.52);
    padding: 8px 8px;
}

button.hortus-agent-send-btn {
    min-width: 28px;
    min-height: 28px;
    padding: 0px;
    border-radius: 999px;
    transition: background-color 120ms ease, color 120ms ease, opacity 120ms ease;
}

button.hortus-agent-send-idle {
    background-color: alpha(currentColor, 0.08);
    background-image: none;
    box-shadow: none;
    color: alpha(@window_fg_color, 0.54);
}

button.hortus-agent-send-idle:hover {
    background-color: alpha(currentColor, 0.13);
    color: alpha(@window_fg_color, 0.82);
}

.hortus-agent-history-row {
    padding: 6px 8px;
    border-radius: 7px;
}

.hortus-agent-history-row:hover {
    background-color: alpha(currentColor, 0.06);
}

.hortus-agent-history-title {
    font-size: 0.90em;
    font-weight: 500;
}

popover.hortus-agent-history-popover > contents {
    padding: 0px;
}

.hortus-agent-history-header {
    padding: 10px 12px 6px 12px;
}

.hortus-agent-history-heading {
    font-size: 0.94em;
    font-weight: 600;
    color: @window_fg_color;
}

button.hortus-agent-history-cleanup-btn {
    min-height: 24px;
    padding: 2px 8px;
    border-radius: 6px;
    font-size: 0.80em;
    font-weight: 500;
    color: alpha(@window_fg_color, 0.72);
    background-color: alpha(currentColor, 0.06);
}

button.hortus-agent-history-cleanup-btn:hover {
    background-color: alpha(currentColor, 0.11);
    color: @window_fg_color;
}

.hortus-agent-history-search {
    min-height: 30px;
    margin: 0px 12px 6px 12px;
    font-size: 0.88em;
}

.hortus-agent-history-filter-row {
    padding: 0px 12px 8px 12px;
}

dropdown.hortus-agent-history-filter-dropdown > button {
    min-height: 24px;
    padding: 2px 7px;
    border-radius: 6px;
    font-size: 0.78em;
    font-weight: 500;
    background-color: alpha(currentColor, 0.06);
    background-image: none;
    box-shadow: none;
    border: none;
    color: alpha(@window_fg_color, 0.78);
}

dropdown.hortus-agent-history-filter-dropdown > button:hover {
    background-color: alpha(currentColor, 0.10);
}

dropdown.hortus-agent-history-filter-dropdown.active > button {
    background-color: alpha(@accent_bg_color, 0.16);
    color: @accent_color;
    font-weight: 600;
}

.hortus-agent-history-count {
    font-size: 0.76em;
    color: alpha(@window_fg_color, 0.48);
    font-variant-numeric: tabular-nums;
}

.hortus-agent-history-banner {
    margin: 0px 12px 7px 12px;
    padding: 5px 9px;
    border-radius: 6px;
    font-size: 0.78em;
}

.hortus-agent-history-banner-error {
    background-color: alpha(@error_color, 0.11);
    color: @error_color;
}

.hortus-agent-history-banner-notice {
    background-color: alpha(currentColor, 0.065);
    color: alpha(@window_fg_color, 0.76);
}

button.hortus-agent-history-banner-close {
    min-width: 18px;
    min-height: 18px;
    padding: 0px;
    border-radius: 4px;
}

.hortus-agent-history-list {
    padding: 6px;
}

.hortus-agent-history-row-card {
    border-radius: 7px;
    padding: 2px 4px;
    transition: background-color 120ms ease;
}

.hortus-agent-history-row-card:hover {
    background-color: alpha(currentColor, 0.045);
}

.hortus-agent-history-row-current {
    background-color: alpha(@accent_bg_color, 0.10);
    border: 1px solid alpha(@accent_color, 0.28);
}

.hortus-agent-history-row-current:hover {
    background-color: alpha(@accent_bg_color, 0.14);
}

button.hortus-agent-history-row-btn {
    padding: 4px 6px;
    border-radius: 6px;
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    font-weight: 400;
}

button.hortus-agent-history-row-btn:hover {
    background-color: transparent;
}

.hortus-agent-history-dot {
    min-width: 6px;
    min-height: 6px;
    border-radius: 999px;
}

.hortus-agent-history-dot-running {
    background-color: @success_color;
}

.hortus-agent-history-dot-warn {
    background-color: @warning_color;
}

.hortus-agent-history-dot-err {
    background-color: @error_color;
}

.hortus-agent-history-dot-idle {
    background-color: alpha(currentColor, 0.34);
}

.hortus-agent-history-size-badge {
    font-size: 0.74em;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    color: alpha(@window_fg_color, 0.62);
    background-color: alpha(currentColor, 0.07);
    border-radius: 4px;
    padding: 1px 5px;
}

.hortus-agent-history-meta {
    font-size: 0.76em;
    color: alpha(@window_fg_color, 0.54);
    margin-left: 12px;
}

.hortus-agent-history-meta-err {
    color: @error_color;
}

.hortus-agent-history-snap-icon {
    color: alpha(@window_fg_color, 0.44);
}

.hortus-agent-history-snippet-wrap {
    margin-left: 12px;
    margin-top: 2px;
}

.hortus-agent-history-snippet-bar {
    min-width: 2px;
    border-radius: 1px;
    background-color: alpha(@accent_color, 0.48);
}

.hortus-agent-history-snippet {
    font-size: 0.76em;
    color: alpha(@window_fg_color, 0.66);
}

.hortus-agent-history-row-actions {
    margin-left: 2px;
}

button.hortus-agent-history-row-action {
    min-width: 24px;
    min-height: 24px;
    padding: 0px;
    border-radius: 5px;
    color: alpha(@window_fg_color, 0.58);
}

button.hortus-agent-history-row-action:hover {
    background-color: alpha(currentColor, 0.08);
    color: @window_fg_color;
}

button.hortus-agent-history-row-action-danger:hover {
    background-color: alpha(@error_color, 0.12);
    color: @error_color;
}

button.hortus-agent-history-row-action:disabled {
    color: alpha(@window_fg_color, 0.24);
}

.hortus-agent-history-details {
    margin: 2px 6px 5px 18px;
    padding-top: 4px;
    border-top: 1px solid alpha(currentColor, 0.07);
    font-size: 0.76em;
    color: alpha(@window_fg_color, 0.60);
}

.hortus-agent-history-details-err {
    color: @error_color;
}

.hortus-agent-history-rename-box {
    padding: 4px 6px;
}

.hortus-agent-history-rename-err {
    font-size: 0.76em;
    color: @error_color;
}

.hortus-agent-history-empty {
    padding: 26px 16px;
    font-size: 0.88em;
    color: alpha(@window_fg_color, 0.54);
}

.hortus-format-toolbar {
    min-height: 36px;
    background-color: @view_bg_color;
    color: @view_fg_color;
    border-top: 1px solid alpha(currentColor, 0.08);
    padding: 4px 8px;
}

.hortus-format-toolbar-strip {
    background-color: transparent;
}

menubutton.hortus-format-heading-btn,
menubutton.hortus-format-more-btn {
    min-width: 0;
    min-height: 0;
    padding: 0;
    margin: 0;
}

.hortus-format-btn,
.hortus-format-heading-btn > button,
.hortus-format-more-btn > button {
    min-width: 26px;
    min-height: 26px;
    padding: 0px;
    margin: 0px;
    border-radius: 6px;
    border: 0px;
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    outline: none;
    color: alpha(@view_fg_color, 0.80);
    transition: background-color 120ms ease, color 120ms ease, opacity 120ms ease;
}

.hortus-format-heading-btn > button {
    min-width: 44px;
    padding: 0px 4px;
}

.hortus-format-heading-label {
    font-size: 0.86em;
    font-weight: 600;
}

.hortus-format-btn:hover,
.hortus-format-heading-btn > button:hover,
.hortus-format-more-btn > button:hover {
    background-color: alpha(currentColor, 0.07);
    color: @view_fg_color;
}

.hortus-format-btn:active,
.hortus-format-heading-btn > button:active,
.hortus-format-more-btn > button:active {
    background-color: alpha(currentColor, 0.12);
}

.hortus-format-btn.hortus-format-active,
.hortus-format-btn:checked,
.hortus-format-heading-btn.hortus-format-active > button {
    background-color: alpha(@accent_bg_color, 0.16);
    color: @accent_color;
}

.hortus-format-btn.hortus-format-active:hover,
.hortus-format-btn:checked:hover,
.hortus-format-heading-btn.hortus-format-active > button:hover {
    background-color: alpha(@accent_bg_color, 0.22);
    color: @accent_color;
}

.hortus-format-btn:disabled,
.hortus-format-heading-btn:disabled > button,
.hortus-format-heading-btn > button:disabled,
.hortus-format-more-btn:disabled > button,
.hortus-format-more-btn > button:disabled {
    background-color: transparent;
    color: @view_fg_color;
    opacity: 0.34;
}

.hortus-format-sep {
    min-width: 1px;
    min-height: 16px;
    margin: 5px 3px;
    background-color: alpha(currentColor, 0.12);
}

.hortus-format-popover contents {
    padding: 4px;
}

.hortus-format-menu-item {
    min-height: 28px;
    padding: 4px 10px;
    border-radius: 6px;
    font-weight: 400;
}

.hortus-format-menu-item:hover {
    background-color: alpha(currentColor, 0.06);
}

.hortus-format-menu-item.hortus-format-active {
    color: @accent_color;
    font-weight: 600;
}

.hortus-format-menu-item:disabled {
    opacity: 0.45;
}

.hortus-format-menu-sep {
    min-height: 1px;
    margin: 4px 6px;
    background-color: alpha(currentColor, 0.10);
}
"#;

/// 高对比度增量样式表。
///
/// 不使用 GTK 4.20 新增的 `@media (prefers-contrast: more)` 语法，以便兼容 Debian 13 等 GTK 4.18 运行时，
/// 由 `install_css()` 通过 `adw::StyleManager::is_high_contrast()` 与 `connect_high_contrast_notify` 动态加载。
pub(crate) const HIGH_CONTRAST_CSS: &str = r#"
.hortus-col-topbar button.toggle.hortus-source-mode-toggle:checked {
    background-color: alpha(@accent_bg_color, 0.24);
    color: @accent_color;
    box-shadow: inset 0 0 0 1px alpha(@accent_color, 0.65);
}

.hortus-header-sep {
    background-color: alpha(currentColor, 0.35);
}

.hortus-col-topbar {
    box-shadow: inset 0 -1px alpha(currentColor, 0.72);
}

.hortus-sidebar-region separator.hortus-dock-group-sep,
.hortus-sidebar-region paned > separator {
    background-color: alpha(currentColor, 0.72);
}

.hortus-tool-tab.selected,
.hortus-tree-list row:selected,
.hortus-outline-btn.hortus-outline-active {
    background-color: @accent_bg_color;
    color: @accent_fg_color;
    box-shadow: inset 0 0 0 1px currentColor;
}

.hortus-format-toolbar {
    border-top: 1px solid alpha(currentColor, 0.28);
}

.hortus-format-btn.hortus-format-active,
.hortus-format-btn:checked,
.hortus-format-heading-btn.hortus-format-active > button {
    box-shadow: inset 0 0 0 1px alpha(@accent_color, 0.55);
}

.hortus-format-sep {
    background-color: alpha(currentColor, 0.32);
}

.hortus-mode-badge {
    border: 1px solid alpha(@accent_color, 0.55);
}

.hortus-focus-bar {
    border: 1px solid alpha(currentColor, 0.36);
}

.hortus-focus-sep {
    background-color: alpha(currentColor, 0.32);
}

.hortus-agent-composer-card {
    border: 1px solid alpha(currentColor, 0.16);
}

.hortus-agent-trace-body {
    border-left: 1.5px solid alpha(currentColor, 0.34);
}

.hortus-agent-approval-card {
    border-left: 1.5px solid alpha(@accent_color, 0.85);
}
"#;

static CSS_INSTALL_ONCE: Once = Once::new();

thread_local! {
    static HIGH_CONTRAST_PROVIDER: RefCell<Option<gtk4::CssProvider>> = const { RefCell::new(None) };
    static HIGH_CONTRAST_WATCH_ATTACHED: Cell<bool> = const { Cell::new(false) };
    static DYNAMIC_FONT_PROVIDER: RefCell<Option<gtk4::CssProvider>> = const { RefCell::new(None) };
    static CURRENT_BODY_FONT: RefCell<Option<String>> = const { RefCell::new(None) };
    static CURRENT_CODE_MONOSPACE: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn escape_css_font_family(family: &str) -> String {
    let mut out = String::with_capacity(family.len());
    for ch in family.trim().chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out
}

fn format_body_font_stack(family: &str) -> Option<String> {
    let escaped = escape_css_font_family(family);
    if escaped.is_empty() {
        return None;
    }
    let lower = escaped.to_ascii_lowercase();
    match lower.as_str() {
        "sans" | "sans-serif" => Some("sans-serif".to_string()),
        "serif" | "monospace" | "cursive" | "fantasy" | "emoji" | "math" | "fangsong" => {
            Some(lower)
        }
        "system-ui" | "ui-sans-serif" | "ui-serif" | "ui-monospace" => {
            Some(format!("{lower}, sans-serif"))
        }
        _ => Some(format!("\"{escaped}\", sans-serif")),
    }
}

/// 返回当前生效的正文字体家族名（`None` 表示跟随系统默认）。
pub fn current_body_font_family() -> Option<String> {
    CURRENT_BODY_FONT.with(|slot| slot.borrow().clone())
}

/// 返回当前生效的已校验真等宽代码字体家族名（供代码块 / 行内代码 / 伴随纯文本 / 改动对比共享）。
pub fn current_code_monospace_family() -> String {
    CURRENT_CODE_MONOSPACE.with(|slot| {
        if let Some(existing) = slot.borrow().as_ref() {
            return existing.clone();
        }
        let resolved = crate::platform::monospace::resolve_code_font(None).code_family;
        *slot.borrow_mut() = Some(resolved.clone());
        resolved
    })
}

pub fn format_typography_css(
    font_size_px: f64,
    body_family: Option<&str>,
    code_family: &str,
) -> String {
    let px = font_size_px.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
    let code_px = (px * 0.94).max(11.0);
    let table_px = (px * 0.93).max(11.0);
    let escaped_code = escape_css_font_family(code_family);
    let mono_stack = if escaped_code.is_empty() || escaped_code.eq_ignore_ascii_case("monospace") {
        "monospace".to_string()
    } else {
        format!("\"{escaped_code}\", monospace")
    };
    let mut css = format!(
        ".hortus-note-view, .hortus-reading-view, .hortus-embedded-reading-view {{ font-size: {px:.1}px; }}\n\
         .hortus-plain-text-view, .hortus-code-view, .hortus-note-view .hortus-code-view {{ font-size: {code_px:.1}px; }}\n\
         .hortus-table-wrap, .hortus-note-view .hortus-table-wrap {{ font-size: {table_px:.1}px; }}\n"
    );
    // 仅在显式配置有效正文字体时输出正文 font-family；系统默认时保持零规则，视觉与 1.3.0 逐像素一致。
    if let Some(body_stack) = body_family.and_then(format_body_font_stack) {
        css.push_str(&format!(
            ".hortus-note-view, .hortus-note-view text, .hortus-reading-view, .hortus-reading-view text, .hortus-embedded-reading-view, .hortus-embedded-reading-view text, .hortus-table-wrap, .hortus-table-cell-text, .hortus-table-cell-text text, .hortus-table-cell-editor, .hortus-table-cell-editor text {{ font-family: {body_stack}; }}\n"
        ));
    }
    // 代码字体规则必须位于正文字体规则之后，且复合选择器优先压过 .hortus-note-view / .hortus-reading-view。
    css.push_str(&format!(
        ".hortus-note-view.hortus-plain-text-view, .hortus-note-view.hortus-plain-text-view text, .hortus-reading-view.hortus-plain-text-view, .hortus-reading-view.hortus-plain-text-view text, .hortus-plain-text-view, .hortus-plain-text-view text, .hortus-code-view, .hortus-code-view text, .hortus-note-view .hortus-code-view, .hortus-note-view .hortus-code-view text, .hortus-code-lang, .hortus-diff-hunk-header, .hortus-diff-add, .hortus-diff-del, .hortus-diff-ctx, .hortus-fallback-code, .hortus-fallback-code text, .hortus-math-inline-fallback, .monospace {{ font-family: {mono_stack}; }}\n"
    ));
    css
}

fn apply_high_contrast_css(high_contrast: bool) {
    HIGH_CONTRAST_PROVIDER.with(|slot| {
        if let Some(provider) = slot.borrow().as_ref() {
            provider.load_from_string(if high_contrast { HIGH_CONTRAST_CSS } else { "" });
        }
    });
}

fn sync_high_contrast_css() {
    if !adw::is_initialized() {
        return;
    }
    let mgr = adw::StyleManager::default();
    apply_high_contrast_css(mgr.is_high_contrast());
    HIGH_CONTRAST_WATCH_ATTACHED.with(|attached| {
        if !attached.replace(true) {
            mgr.connect_high_contrast_notify(|mgr| {
                apply_high_contrast_css(mgr.is_high_contrast());
            });
        }
    });
}

/// 全局幂等安装基础 CSS、高对比度增量 CSS 与可动态更新字号/正文/代码字体栈的 CSS Provider（G-08 修复）。
pub fn install_css() {
    CSS_INSTALL_ONCE.call_once(|| {
        let base_provider = gtk4::CssProvider::new();
        base_provider.load_from_string(BASE_CSS);
        let high_contrast_provider = gtk4::CssProvider::new();
        let font_provider = gtk4::CssProvider::new();
        let initial_body = current_body_font_family();
        let initial_code = current_code_monospace_family();
        font_provider.load_from_string(&format_typography_css(
            15.0,
            initial_body.as_deref(),
            &initial_code,
        ));

        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &base_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            gtk4::style_context_add_provider_for_display(
                &display,
                &high_contrast_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
            gtk4::style_context_add_provider_for_display(
                &display,
                &font_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
            );
        }
        HIGH_CONTRAST_PROVIDER.with(|slot| {
            *slot.borrow_mut() = Some(high_contrast_provider);
        });
        DYNAMIC_FONT_PROVIDER.with(|slot| {
            *slot.borrow_mut() = Some(font_provider);
        });
    });
    sync_high_contrast_css();
}

/// 实时刷新动态字号、正文字体栈与代码真等宽字体栈 `CssProvider`，不重复挂载全局样式表。
pub fn update_editor_typography_css(
    font_size_px: f64,
    body_family: Option<&str>,
    code_family: &str,
) {
    let normalized_body = body_family
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let trimmed_code = code_family.trim();
    let effective_code = if trimmed_code.is_empty() {
        crate::platform::monospace::resolve_code_font(None).code_family
    } else {
        trimmed_code.to_string()
    };
    CURRENT_BODY_FONT.with(|slot| {
        *slot.borrow_mut() = normalized_body.clone();
    });
    CURRENT_CODE_MONOSPACE.with(|slot| {
        *slot.borrow_mut() = Some(effective_code.clone());
    });
    install_css();
    DYNAMIC_FONT_PROVIDER.with(|slot| {
        if let Some(provider) = slot.borrow().as_ref() {
            provider.load_from_string(&format_typography_css(
                font_size_px,
                normalized_body.as_deref(),
                &effective_code,
            ));
        }
    });
}

/// 实时刷新动态字号 `CssProvider`（保持当前正文与代码字体家族不变）。
#[cfg_attr(not(test), allow(dead_code))]
pub fn update_editor_font_size_css(font_size_px: f64) {
    let body = current_body_font_family();
    let code = current_code_monospace_family();
    update_editor_typography_css(font_size_px, body.as_deref(), &code);
}

/// 同步更新 `TextTagTable` 中行内代码、代码块与公式回退标签的真等宽字体家族。
pub fn apply_tag_table_monospace_family(table: &gtk4::TextTagTable, family: &str) {
    let trimmed = family.trim();
    let effective = if trimmed.is_empty() {
        "monospace"
    } else {
        trimmed
    };
    for name in ["code", "codeblock", "live_math_fallback"] {
        if let Some(tag) = table.lookup(name) {
            tag.set_family(Some(effective));
        }
    }
}

/// Adwaita 默认蓝色强调色回退（`#3584E4`），用于无显示上下文或未初始化状态。
pub const DEFAULT_ACCENT_RGBA: gdk::RGBA = gdk::RGBA::new(0.208, 0.518, 0.894, 1.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeContext {
    pub is_dark: bool,
    pub high_contrast: bool,
    pub accent: gdk::RGBA,
}

impl ThemeContext {
    pub fn current() -> Self {
        if adw::is_initialized() {
            let mgr = adw::StyleManager::default();
            let raw_accent = mgr.accent_color_rgba();
            let accent = if raw_accent.alpha() > 0.05 {
                gdk::RGBA::new(raw_accent.red(), raw_accent.green(), raw_accent.blue(), 1.0)
            } else {
                DEFAULT_ACCENT_RGBA
            };
            Self {
                is_dark: mgr.is_dark(),
                high_contrast: mgr.is_high_contrast(),
                accent,
            }
        } else {
            Self {
                is_dark: false,
                high_contrast: false,
                accent: DEFAULT_ACCENT_RGBA,
            }
        }
    }
}

pub fn current_accent_rgba() -> gdk::RGBA {
    ThemeContext::current().accent
}

fn srgb_to_linear(channel: f32) -> f64 {
    let c = f64::from(channel.clamp(0.0, 1.0));
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// 按 WCAG 2.1 标准计算 sRGB 颜色的相对亮度（`0.0..=1.0`）。
pub fn relative_luminance(c: &gdk::RGBA) -> f64 {
    0.2126 * srgb_to_linear(c.red())
        + 0.7152 * srgb_to_linear(c.green())
        + 0.0722 * srgb_to_linear(c.blue())
}

/// 按 WCAG 2.1 标准计算两色对比度（`1.0..=21.0`）。
pub fn contrast_ratio(a: &gdk::RGBA, b: &gdk::RGBA) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// 基于真实表面背景亮度自动判别深底/浅底，不盲信单一布尔标志。
pub fn is_dark_color(bg: &gdk::RGBA) -> bool {
    relative_luminance(bg) < 0.179
}

/// 将前景色按 Porter-Duff `source-over` 合成到不透明底色上。
pub fn composite_over(fg: &gdk::RGBA, bg: &gdk::RGBA) -> gdk::RGBA {
    let a = fg.alpha().clamp(0.0, 1.0);
    let inv = 1.0 - a;
    gdk::RGBA::new(
        (fg.red() * a + bg.red() * inv).clamp(0.0, 1.0),
        (fg.green() * a + bg.green() * inv).clamp(0.0, 1.0),
        (fg.blue() * a + bg.blue() * inv).clamp(0.0, 1.0),
        1.0,
    )
}

/// 在不透明 RGB 空间对两色做线性混合（`t = 0.0` 返回 `base`，`t = 1.0` 返回 `target`）。
pub fn blend_rgba(base: &gdk::RGBA, target: &gdk::RGBA, t: f32) -> gdk::RGBA {
    let k = t.clamp(0.0, 1.0);
    let inv = 1.0 - k;
    gdk::RGBA::new(
        (base.red() * inv + target.red() * k).clamp(0.0, 1.0),
        (base.green() * inv + target.green() * k).clamp(0.0, 1.0),
        (base.blue() * inv + target.blue() * k).clamp(0.0, 1.0),
        1.0,
    )
}

/// 在保持色相的前提下，将 `color` 朝高对比极点微调直至满足 `min_contrast`。
pub fn adjust_for_contrast(color: gdk::RGBA, bg: &gdk::RGBA, min_contrast: f64) -> gdk::RGBA {
    let opaque = composite_over(&color, bg);
    if contrast_ratio(&opaque, bg) >= min_contrast {
        return opaque;
    }
    let pole = if is_dark_color(bg) {
        gdk::RGBA::new(0.98, 0.99, 1.0, 1.0)
    } else {
        gdk::RGBA::new(0.05, 0.06, 0.08, 1.0)
    };
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..16 {
        let mid = (lo + hi) * 0.5;
        let candidate = blend_rgba(&opaque, &pole, mid);
        if contrast_ratio(&candidate, bg) >= min_contrast {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    blend_rgba(&opaque, &pole, hi)
}

/// 基于强调色生成同色系微偏移邻色（用于区分 `#标签` 与 `[[双链]]`）。
fn accent_tag_neighbor(accent: &gdk::RGBA, is_dark: bool) -> gdk::RGBA {
    let tint = if is_dark {
        gdk::RGBA::new(0.24, 0.78, 0.82, 1.0)
    } else {
        gdk::RGBA::new(0.06, 0.48, 0.56, 1.0)
    };
    blend_rgba(accent, &tint, 0.28)
}

pub struct TagThemePalette {
    pub marker: gdk::RGBA,
    pub codeblock_bg: gdk::RGBA,
    pub quote: gdk::RGBA,
    pub link: gdk::RGBA,
    pub tag: gdk::RGBA,
    pub highlight_bg: gdk::RGBA,
    pub comment: gdk::RGBA,
    pub frontmatter: gdk::RGBA,
    pub fm_badge: gdk::RGBA,
    pub fm_key: gdk::RGBA,
    pub fm_value: gdk::RGBA,
    pub fm_tag: gdk::RGBA,
    pub fm_sep: gdk::RGBA,
    pub unresolved_link: gdk::RGBA,
    pub task: gdk::RGBA,
    pub task_done_text: gdk::RGBA,
    pub find_match_bg: gdk::RGBA,
    pub find_current_bg: gdk::RGBA,
}

pub fn palette_for_theme_with(
    is_dark: bool,
    accent: gdk::RGBA,
    high_contrast: bool,
) -> TagThemePalette {
    let surface_bg = if is_dark {
        gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0)
    } else {
        gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)
    };
    let min_accent_contrast = if high_contrast { 6.5 } else { 4.5 };
    let accent_opaque = gdk::RGBA::new(accent.red(), accent.green(), accent.blue(), 1.0);
    // 标准模式轻微柔化高饱和强调色（高对比保持纯强调色），同时严格通过 WCAG 对比度校验。
    let link_seed = if high_contrast {
        accent_opaque
    } else {
        let soften_target = if is_dark {
            gdk::RGBA::new(0.76, 0.80, 0.86, 1.0)
        } else {
            gdk::RGBA::new(0.24, 0.28, 0.36, 1.0)
        };
        blend_rgba(&accent_opaque, &soften_target, 0.14)
    };
    let link = adjust_for_contrast(link_seed, &surface_bg, min_accent_contrast);
    let tag = adjust_for_contrast(
        accent_tag_neighbor(&accent_opaque, is_dark),
        &surface_bg,
        min_accent_contrast,
    );
    let fm_tag_seed = if high_contrast {
        tag
    } else {
        let mute_target = if is_dark {
            gdk::RGBA::new(0.68, 0.72, 0.78, 1.0)
        } else {
            gdk::RGBA::new(0.34, 0.38, 0.45, 1.0)
        };
        blend_rgba(&tag, &mute_target, 0.24)
    };
    let fm_tag = adjust_for_contrast(fm_tag_seed, &surface_bg, min_accent_contrast);
    let min_done_contrast = if high_contrast { 7.0 } else { 4.8 };
    let task_done_seed = if is_dark {
        gdk::RGBA::new(0.58, 0.61, 0.66, 1.0)
    } else {
        gdk::RGBA::new(0.41, 0.44, 0.49, 1.0)
    };
    let task_done_text = adjust_for_contrast(task_done_seed, &surface_bg, min_done_contrast);

    if is_dark {
        TagThemePalette {
            marker: gdk::RGBA::new(0.64, 0.68, 0.74, if high_contrast { 0.88 } else { 0.66 }),
            codeblock_bg: gdk::RGBA::new(1.0, 1.0, 1.0, if high_contrast { 0.135 } else { 0.092 }),
            quote: gdk::RGBA::new(0.73, 0.77, 0.83, if high_contrast { 0.98 } else { 0.90 }),
            link,
            tag,
            highlight_bg: gdk::RGBA::new(0.92, 0.72, 0.16, if high_contrast { 0.42 } else { 0.30 }),
            comment: gdk::RGBA::new(0.62, 0.66, 0.73, if high_contrast { 0.86 } else { 0.72 }),
            frontmatter: gdk::RGBA::new(0.66, 0.70, 0.77, if high_contrast { 0.92 } else { 0.82 }),
            fm_badge: gdk::RGBA::new(0.64, 0.68, 0.75, if high_contrast { 0.92 } else { 0.64 }),
            fm_key: gdk::RGBA::new(0.62, 0.66, 0.73, if high_contrast { 0.88 } else { 0.62 }),
            fm_value: gdk::RGBA::new(0.86, 0.89, 0.94, if high_contrast { 0.98 } else { 0.90 }),
            fm_tag,
            fm_sep: gdk::RGBA::new(0.62, 0.66, 0.73, if high_contrast { 0.65 } else { 0.38 }),
            unresolved_link: gdk::RGBA::new(
                0.66,
                0.70,
                0.76,
                if high_contrast { 0.96 } else { 0.88 },
            ),
            task: link,
            task_done_text,
            find_match_bg: gdk::RGBA::new(0.82, 0.64, 0.10, 0.44),
            find_current_bg: gdk::RGBA::new(0.92, 0.50, 0.12, 0.66),
        }
    } else {
        TagThemePalette {
            marker: gdk::RGBA::new(0.42, 0.45, 0.50, if high_contrast { 0.85 } else { 0.62 }),
            codeblock_bg: gdk::RGBA::new(0.0, 0.0, 0.0, if high_contrast { 0.095 } else { 0.060 }),
            quote: gdk::RGBA::new(0.35, 0.39, 0.44, if high_contrast { 0.98 } else { 0.92 }),
            link,
            tag,
            highlight_bg: gdk::RGBA::new(0.97, 0.84, 0.20, if high_contrast { 0.45 } else { 0.34 }),
            comment: gdk::RGBA::new(0.42, 0.46, 0.51, if high_contrast { 0.86 } else { 0.72 }),
            frontmatter: gdk::RGBA::new(0.40, 0.44, 0.50, if high_contrast { 0.90 } else { 0.80 }),
            fm_badge: gdk::RGBA::new(0.38, 0.42, 0.48, if high_contrast { 0.90 } else { 0.62 }),
            fm_key: gdk::RGBA::new(0.40, 0.44, 0.50, if high_contrast { 0.86 } else { 0.60 }),
            fm_value: gdk::RGBA::new(0.18, 0.21, 0.26, if high_contrast { 0.98 } else { 0.90 }),
            fm_tag,
            fm_sep: gdk::RGBA::new(0.40, 0.44, 0.50, if high_contrast { 0.65 } else { 0.36 }),
            unresolved_link: gdk::RGBA::new(
                0.46,
                0.50,
                0.56,
                if high_contrast { 0.96 } else { 0.88 },
            ),
            task: link,
            task_done_text,
            find_match_bg: gdk::RGBA::new(0.98, 0.86, 0.30, 0.44),
            find_current_bg: gdk::RGBA::new(0.98, 0.60, 0.14, 0.66),
        }
    }
}

#[cfg(test)]
pub fn palette_for_theme(is_dark: bool) -> TagThemePalette {
    let ctx = ThemeContext::current();
    palette_for_theme_with(is_dark, ctx.accent, ctx.high_contrast)
}

pub fn apply_tag_table_theme_with(
    table: &gtk4::TextTagTable,
    is_dark: bool,
    accent: gdk::RGBA,
    high_contrast: bool,
) {
    let p = palette_for_theme_with(is_dark, accent, high_contrast);
    let theme_ctx = ThemeContext {
        is_dark,
        high_contrast,
        accent,
    };
    let set_fg = |name: &str, rgba: &gdk::RGBA| {
        if let Some(tag) = table.lookup(name) {
            tag.set_foreground_rgba(Some(rgba));
        }
    };
    let set_bg = |name: &str, rgba: &gdk::RGBA| {
        if let Some(tag) = table.lookup(name) {
            tag.set_background_rgba(Some(rgba));
        }
    };
    set_fg("marker", &p.marker);
    // 行内代码不再使用铺满 1.58 行高的直角 background_rgba，改为覆盖层紧凑圆角微胶囊绘制。
    if let Some(tag) = table.lookup("code") {
        tag.set_background_rgba(None);
    }
    if let Some(tag) = table.lookup("codeblock") {
        tag.set_paragraph_background_rgba(Some(&p.codeblock_bg));
    }
    set_fg("quote", &p.quote);
    set_fg("quote_block", &p.quote);
    let link_underline = if high_contrast {
        pango::Underline::Single
    } else {
        pango::Underline::None
    };
    if let Some(tag) = table.lookup("link") {
        tag.set_foreground_rgba(Some(&p.link));
        tag.set_underline(link_underline);
    }
    if let Some(tag) = table.lookup("unresolved_link") {
        tag.set_foreground_rgba(Some(&p.unresolved_link));
        tag.set_underline(link_underline);
    }
    set_fg("tag", &p.tag);
    set_bg("highlight", &p.highlight_bg);
    set_fg("comment", &p.comment);
    set_fg("frontmatter", &p.frontmatter);
    set_fg("fm_badge", &p.fm_badge);
    set_fg("fm_key", &p.fm_key);
    set_fg("fm_value", &p.fm_value);
    set_fg("fm_tag", &p.fm_tag);
    set_fg("fm_sep", &p.fm_sep);
    // 移除直角 callout_block 矩形底色，由双态覆盖层绘制 10px 圆角语义卡片。
    if let Some(tag) = table.lookup("callout_block") {
        tag.set_paragraph_background_rgba(None);
    }
    let default_callout = crate::platform::callout::callout_palette(
        crate::platform::callout::CalloutKind::Note,
        theme_ctx,
    );
    set_fg("callout", &default_callout.title);
    for kind in crate::platform::callout::CalloutKind::ALL {
        let cp = crate::platform::callout::callout_palette(kind, theme_ctx);
        set_fg(kind.title_tag_name(), &cp.title);
    }
    set_fg("task", &p.task);
    set_fg("task_done_text", &p.task_done_text);
    // Pango 将 alpha == 0 视为未设置（回退为 100% 不透明），必须给非零极小 alpha 且对齐底色 RGB 才能真正隐形占位。
    let masked_fg = if is_dark {
        gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 0.002)
    } else {
        gdk::RGBA::new(1.0, 1.0, 1.0, 0.002)
    };
    for masked_name in [
        "live_masked",
        "reading_bullet_masked",
        "reading_task_masked",
    ] {
        if let Some(tag) = table.lookup(masked_name) {
            tag.set_foreground_rgba(Some(&masked_fg));
        }
    }
    let math_fallback_bg = if is_dark {
        gdk::RGBA::new(0.95, 0.48, 0.45, if high_contrast { 0.24 } else { 0.14 })
    } else {
        gdk::RGBA::new(0.76, 0.18, 0.18, if high_contrast { 0.18 } else { 0.10 })
    };
    let math_fallback_fg = if is_dark {
        gdk::RGBA::new(0.99, 0.72, 0.69, 1.0)
    } else {
        gdk::RGBA::new(0.62, 0.14, 0.14, 1.0)
    };
    set_bg("live_math_fallback", &math_fallback_bg);
    set_fg("live_math_fallback", &math_fallback_fg);
    crate::platform::plain_text::apply_plain_text_tag_theme(table, theme_ctx);
    set_bg("find_match", &p.find_match_bg);
    set_bg("find_current", &p.find_current_bg);
}

pub fn apply_tag_table_theme(table: &gtk4::TextTagTable, is_dark: bool) {
    let ctx = ThemeContext::current();
    apply_tag_table_theme_with(table, is_dark, ctx.accent, ctx.high_contrast);
}

pub fn create_tag_table_for_mode_with_font(
    is_dark: bool,
    is_reading: bool,
    font_size: f64,
    embedded: bool,
) -> gtk4::TextTagTable {
    use crate::platform::typography::{
        BLANK_LINE_SCALE, edit_bullet_letter_spacing_pango, edit_task_checked_letter_spacing_pango,
        edit_task_unchecked_letter_spacing_pango, frontmatter_below_px, heading_metrics,
        reading_callout_margins, reading_quote_margins,
    };

    let table = gtk4::TextTagTable::new();
    let mono_family = current_code_monospace_family();

    // 块级/引用容器标签必须先于行内高亮与链接标签加入，确保链接蓝、查找高亮等覆盖引用灰。
    table.add(
        &gtk4::TextTag::builder()
            .name("frontmatter")
            .scale(0.88)
            .pixels_above_lines(0)
            .pixels_below_lines(if is_reading {
                frontmatter_below_px(font_size, embedded)
            } else {
                0
            })
            .build(),
    );
    // `frontmatter` 已统一施加 `scale(0.88)`；子语义标签不再重复设 `scale`，
    // 避免 Pango TextTag 缩放连乘（0.88 × 0.88）导致阅读态与编辑态 Frontmatter 字号及横向宽度不一致。
    table.add(
        &gtk4::TextTag::builder()
            .name("fm_badge")
            .weight(600)
            .build(),
    );
    table.add(&gtk4::TextTag::builder().name("fm_key").build());
    table.add(&gtk4::TextTag::builder().name("fm_value").build());
    table.add(&gtk4::TextTag::builder().name("fm_tag").build());
    table.add(&gtk4::TextTag::builder().name("fm_sep").build());
    table.add(
        &gtk4::TextTag::builder()
            .name("codeblock")
            .family(&mono_family)
            .scale(0.95)
            .build(),
    );
    let (c_left, c_right, c_above, c_below) = reading_callout_margins(font_size, embedded);
    let (q_left, q_above, q_below) = reading_quote_margins(font_size, embedded);
    if is_reading {
        table.add(
            &gtk4::TextTag::builder()
                .name("callout_block")
                .left_margin(c_left)
                .right_margin(c_right)
                .pixels_above_lines(c_above)
                .pixels_below_lines(c_below)
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("quote_block")
                .left_margin(q_left)
                .pixels_above_lines(q_above)
                .pixels_below_lines(q_below)
                .build(),
        );
    } else {
        // 编辑态使用 GTK4 原生 accumulative_margin(true) 在 TextView 居中 side_offset 上累加内缩，绝不覆盖居中列宽（F03）；
        // 同时保持 pixels_below_lines(0) 以规避 GTK4 4.22 GNOME/gtk#8346 在含 live_hidden 引用/Callout 行底距命中崩溃。
        table.add(
            &gtk4::TextTag::builder()
                .name("callout_block")
                .accumulative_margin(true)
                .left_margin(c_left)
                .right_margin(c_right)
                .pixels_above_lines(c_above)
                .pixels_below_lines(c_below)
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("quote_block")
                .accumulative_margin(true)
                .left_margin(q_left)
                .pixels_above_lines(q_above)
                .pixels_below_lines(q_below)
                .build(),
        );
    }
    table.add(&gtk4::TextTag::builder().name("quote").build());
    table.add(&gtk4::TextTag::builder().name("callout").weight(600).build());
    for kind in crate::platform::callout::CalloutKind::ALL {
        table.add(
            &gtk4::TextTag::builder()
                .name(kind.title_tag_name())
                .weight(600)
                .build(),
        );
    }
    // Callout 标题行首行正向缩进，为 14.5px 矢量图标 + 6.5px 间距留槽，严禁设左右边距（F03）。
    table.add(
        &gtk4::TextTag::builder()
            .name("callout_icon_indent")
            .indent(crate::platform::callout::CALLOUT_TITLE_ICON_INDENT_PX)
            .build(),
    );
    // 已完成任务行正文轻度视觉退后（优先级低于链接/代码/高亮/查找，不遮盖语义强调）。
    table.add(&gtk4::TextTag::builder().name("task_done_text").build());

    for level in 1u8..=6 {
        let m = heading_metrics(level, font_size, embedded);
        let tag = gtk4::TextTag::builder()
            .name(format!("h{level}"))
            .scale(m.scale)
            .weight(m.weight)
            .line_height(m.line_height)
            .pixels_above_lines(m.above_px)
            .pixels_below_lines(m.below_px)
            .build();
        table.add(&tag);
    }

    // 高于 h1–h6 的文档首段段前距归零标签：仅设 pixels_above_lines(0)，严禁设任何左右边距（F03）。
    table.add(
        &gtk4::TextTag::builder()
            .name("first_line_no_top_pad")
            .pixels_above_lines(0)
            .build(),
    );

    table.add(&gtk4::TextTag::builder().name("marker").build());
    table.add(&gtk4::TextTag::builder().name("strong").weight(700).build());
    table.add(
        &gtk4::TextTag::builder()
            .name("emphasis")
            .style(pango::Style::Italic)
            .build(),
    );
    table.add(
        &gtk4::TextTag::builder()
            .name("strike")
            .strikethrough(true)
            .build(),
    );
    table.add(
        &gtk4::TextTag::builder()
            .name("comment")
            .style(pango::Style::Italic)
            .build(),
    );
    table.add(
        &gtk4::TextTag::builder()
            .name("blank_line")
            .scale(BLANK_LINE_SCALE)
            .pixels_above_lines(0)
            .pixels_below_lines(0)
            .build(),
    );
    table.add(
        &gtk4::TextTag::builder()
            .name("code")
            .family(&mono_family)
            .scale(0.94)
            .build(),
    );
    table.add(&gtk4::TextTag::builder().name("highlight").build());
    table.add(&gtk4::TextTag::builder().name("task").weight(600).build());
    table.add(&gtk4::TextTag::builder().name("tag").weight(500).build());
    table.add(&gtk4::TextTag::builder().name("unresolved_link").build());
    table.add(&gtk4::TextTag::builder().name("link").build());
    table.add(
        &gtk4::TextTag::builder()
            .name("link_hover")
            .underline(pango::Underline::Single)
            .build(),
    );
    if is_reading {
        table.add(
            &gtk4::TextTag::builder()
                .name("reading_bullet_masked")
                .strikethrough(false)
                .underline(pango::Underline::None)
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("reading_bullet_spacing")
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("reading_task_masked")
                .strikethrough(false)
                .underline(pango::Underline::None)
                .build(),
        );
    } else {
        // 实时预览专用标签：优先级低于 find_match / find_current，严禁设置非累加 left/right_margin（F03）。
        table.add(
            &gtk4::TextTag::builder()
                .name("live_hidden")
                .invisible(true)
                .build(),
        );
        // 严禁设置 background_rgba(0,0,0,0)（Pango 会把 alpha=0 渲染为纯黑块）；foreground_rgba 由 apply_tag_table_theme_with 设为极低非零 alpha。
        table.add(
            &gtk4::TextTag::builder()
                .name("live_masked")
                .strikethrough(false)
                .underline(pango::Underline::None)
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("live_bullet_spacing")
                .letter_spacing(edit_bullet_letter_spacing_pango(font_size))
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("live_task_unchecked_spacing")
                .letter_spacing(edit_task_unchecked_letter_spacing_pango(font_size))
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("live_task_checked_spacing")
                .letter_spacing(edit_task_checked_letter_spacing_pango(font_size))
                .build(),
        );
        table.add(
            &gtk4::TextTag::builder()
                .name("live_math_fallback")
                .family(&mono_family)
                .scale(0.94)
                .build(),
        );
    }
    crate::platform::plain_text::register_plain_text_tags(&table);
    table.add(&gtk4::TextTag::builder().name("find_match").build());
    table.add(&gtk4::TextTag::builder().name("find_current").build());

    apply_tag_table_theme(&table, is_dark);
    table
}

#[cfg(test)]
pub fn create_tag_table_for_mode(is_dark: bool, is_reading: bool) -> gtk4::TextTagTable {
    create_tag_table_for_mode_with_font(
        is_dark,
        is_reading,
        crate::platform::typography::BASE_FONT_SIZE,
        false,
    )
}

#[cfg(test)]
pub fn create_tag_table_for_theme(is_dark: bool) -> gtk4::TextTagTable {
    create_tag_table_for_mode(is_dark, true)
}

pub fn create_reading_tag_table_for_font(font_size: f64, embedded: bool) -> gtk4::TextTagTable {
    let is_dark = adw::is_initialized() && adw::StyleManager::default().is_dark();
    create_tag_table_for_mode_with_font(is_dark, true, font_size, embedded)
}

pub fn create_reading_tag_table() -> gtk4::TextTagTable {
    create_reading_tag_table_for_font(crate::platform::typography::BASE_FONT_SIZE, false)
}

pub fn create_edit_tag_table_for_font(font_size: f64) -> gtk4::TextTagTable {
    let is_dark = adw::is_initialized() && adw::StyleManager::default().is_dark();
    create_tag_table_for_mode_with_font(is_dark, false, font_size, false)
}

#[cfg(test)]
pub fn create_edit_tag_table() -> gtk4::TextTagTable {
    create_edit_tag_table_for_font(crate::platform::typography::BASE_FONT_SIZE)
}

#[cfg(test)]
pub fn create_tag_table() -> gtk4::TextTagTable {
    create_reading_tag_table()
}

#[cfg(test)]
static GTK_INIT_RESULT: std::sync::OnceLock<(bool, std::thread::ThreadId)> =
    std::sync::OnceLock::new();

#[cfg(test)]
fn check_virtual_screen_env(
    display: Option<&str>,
    wayland_display: Option<&str>,
    gdk_backend: Option<&str>,
    virtual_screen: Option<&str>,
    allow_real_display: Option<&str>,
    require_gtk_tests: Option<&str>,
) -> Result<bool, String> {
    let has_display = display.is_some_and(|v| !v.is_empty());
    let has_wayland = wayland_display.is_some_and(|v| !v.is_empty());
    if !has_display && !has_wayland {
        if require_gtk_tests == Some("1") {
            return Err(
                "HORTUS_REQUIRE_GTK_TESTS=1 forbids skipping GTK4 tests in a headless environment without DISPLAY/WAYLAND_DISPLAY. Run inside isolated Xvfb via `./tools/test-linux.sh`."
                    .to_string(),
            );
        }
        // 纯无头构建环境（如未要求强制执行 GTK 测试的沙箱）：保持静默跳过，不报错。
        return Ok(false);
    }
    if allow_real_display == Some("1") {
        return Ok(true);
    }
    let backend = gdk_backend.unwrap_or("");
    let vscreen = virtual_screen.unwrap_or("");
    if has_wayland || backend != "x11" || vscreen != "1" {
        return Err(format!(
            "Refusing to initialize GTK4 / XTest on a real desktop session (DISPLAY={display:?}, WAYLAND_DISPLAY={wayland_display:?}, GDK_BACKEND={gdk_backend:?}, HORTUS_VIRTUAL_SCREEN={virtual_screen:?}). Run Linux tests inside the isolated Xvfb virtual screen via `./tools/test-linux.sh` (set HORTUS_ALLOW_REAL_DISPLAY=1 only for explicit manual debugging)."
        ));
    }
    Ok(true)
}

/// 统一虚拟屏防呆护栏：仅允许纯无头跳过或经 `./tools/test-linux.sh` 隔离后的 Xvfb 虚拟屏初始化 GTK4 / XTest；
/// 设置 `HORTUS_REQUIRE_GTK_TESTS=1` 时禁止无头静默跳过。
#[cfg(test)]
pub fn ensure_virtual_screen_for_gtk_tests() -> bool {
    let display = std::env::var("DISPLAY").ok();
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    let backend = std::env::var("GDK_BACKEND").ok();
    let vscreen = std::env::var("HORTUS_VIRTUAL_SCREEN").ok();
    let allow_real = std::env::var("HORTUS_ALLOW_REAL_DISPLAY").ok();
    let require_gtk = std::env::var("HORTUS_REQUIRE_GTK_TESTS").ok();
    match check_virtual_screen_env(
        display.as_deref(),
        wayland.as_deref(),
        backend.as_deref(),
        vscreen.as_deref(),
        allow_real.as_deref(),
        require_gtk.as_deref(),
    ) {
        Ok(ready) => ready,
        Err(msg) => panic!("{msg}"),
    }
}

/// 确保常驻 GTK 测试工作线程上 GTK/libadwaita 仅初始化一次。
#[cfg(test)]
fn ensure_gtk_test_thread() -> bool {
    if !ensure_virtual_screen_for_gtk_tests() {
        return false;
    }
    let (ok, tid) = *GTK_INIT_RESULT.get_or_init(|| {
        let gtk_ok = gtk4::is_initialized() || gtk4::init().is_ok();
        let adw_ok = gtk_ok && (adw::is_initialized() || adw::init().is_ok());
        (adw_ok, std::thread::current().id())
    });
    ok && (gtk4::is_initialized_main_thread() || tid == std::thread::current().id())
}

#[cfg(test)]
type GtkTestJob = (
    Box<dyn FnOnce() + Send + 'static>,
    std::sync::mpsc::SyncSender<std::thread::Result<()>>,
);

#[cfg(test)]
fn format_panic_payload(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(msg) = payload.downcast_ref::<&str>() {
        (*msg).to_string()
    } else if let Some(msg) = payload.downcast_ref::<String>() {
        msg.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

/// 将同一测试进程内全部 GTK 单测串行派发至同一个常驻 GTK 主线程，
/// 避免 `libtest` 为每个 `#[test]` 新建工作线程导致后续用例被跳过。
#[cfg(test)]
pub(crate) fn run_on_gtk_test_thread(name: &'static str, f: impl FnOnce() + Send + 'static) {
    if !ensure_virtual_screen_for_gtk_tests() {
        eprintln!("skipping {name}: headless environment without DISPLAY/WAYLAND_DISPLAY");
        return;
    }
    static WORKER: std::sync::OnceLock<Option<std::sync::mpsc::Sender<GtkTestJob>>> =
        std::sync::OnceLock::new();
    if WORKER.get().is_none() && gtk4::is_initialized_main_thread() {
        f();
        eprintln!("PASS [non-skipped]: {name}");
        return;
    }
    let tx_opt = WORKER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<GtkTestJob>();
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<bool>(1);
        std::thread::Builder::new()
            .name("hortus-live-preview-gtk-test".into())
            .spawn(move || {
                let ok = ensure_gtk_test_thread();
                let _ = ready_tx.send(ok);
                if !ok {
                    return;
                }
                while let Ok((job, done_tx)) = rx.recv() {
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    let _ = done_tx.send(res);
                }
            })
            .ok()?;
        if ready_rx.recv().ok() == Some(true) {
            Some(tx)
        } else {
            None
        }
    });
    let tx = tx_opt
        .as_ref()
        .unwrap_or_else(|| panic!("GTK test worker failed to initialize for {name}"));
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
    tx.send((Box::new(f), done_tx))
        .expect("GTK test worker channel closed");
    match done_rx.recv().expect("GTK test worker dropped") {
        Ok(()) => eprintln!("PASS [non-skipped]: {name}"),
        Err(payload) => panic!(
            "{name} panicked on GTK test thread: {}",
            format_panic_payload(payload.as_ref())
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_on_gtk_test_thread_surfaces_panic_message() {
        assert_eq!(format_panic_payload(&"static msg"), "static msg");
        assert_eq!(
            format_panic_payload(&String::from("owned msg")),
            "owned msg"
        );
        assert_eq!(format_panic_payload(&42i32), "non-string panic payload");

        if !ensure_virtual_screen_for_gtk_tests() {
            eprintln!(
                "skipping run_on_gtk_test_thread_surfaces_panic_message: headless environment"
            );
            return;
        }
        let res = std::panic::catch_unwind(|| {
            run_on_gtk_test_thread("synthetic_gtk_panic_probe", || {
                panic!("gtk_worker_assertion_detail_{}", 42);
            });
        });
        let payload = res.expect_err("expected panic to propagate from GTK test thread");
        let msg = format_panic_payload(payload.as_ref());
        assert!(
            msg.contains("synthetic_gtk_panic_probe")
                && msg.contains("gtk_worker_assertion_detail_42"),
            "unexpected propagated panic message: {msg:?}"
        );
    }

    #[test]
    fn virtual_screen_guard_rules_reject_real_desktop_and_allow_headless_or_xvfb() {
        assert_eq!(
            check_virtual_screen_env(None, None, None, None, None, None),
            Ok(false)
        );
        assert_eq!(
            check_virtual_screen_env(Some(""), Some(""), None, None, None, None),
            Ok(false)
        );
        let err_required_headless =
            check_virtual_screen_env(None, None, None, None, None, Some("1")).unwrap_err();
        assert!(err_required_headless.contains("HORTUS_REQUIRE_GTK_TESTS=1"));
        assert_eq!(
            check_virtual_screen_env(Some(":99"), None, Some("x11"), Some("1"), None, Some("1")),
            Ok(true)
        );
        assert_eq!(
            check_virtual_screen_env(Some(":99"), None, Some("x11"), Some("1"), None, None),
            Ok(true)
        );
        assert_eq!(
            check_virtual_screen_env(Some(":0"), Some("wayland-1"), None, None, Some("1"), None),
            Ok(true)
        );

        let err_wayland = check_virtual_screen_env(
            Some(":99"),
            Some("wayland-fake"),
            Some("x11"),
            Some("1"),
            None,
            None,
        )
        .unwrap_err();
        assert!(err_wayland.contains("./tools/test-linux.sh"));

        let err_real_x11 =
            check_virtual_screen_env(Some(":0"), None, Some("x11"), None, None, None).unwrap_err();
        assert!(err_real_x11.contains("./tools/test-linux.sh"));

        let err_wrong_backend =
            check_virtual_screen_env(Some(":99"), None, Some("wayland"), Some("1"), None, None)
                .unwrap_err();
        assert!(err_wrong_backend.contains("./tools/test-linux.sh"));
    }

    #[test]
    fn base_css_has_zero_parse_errors() {
        run_on_gtk_test_thread("base_css_has_zero_parse_errors", || {
            let provider = gtk4::CssProvider::new();
            let errors = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
            let errors_cb = std::rc::Rc::clone(&errors);
            provider.connect_parsing_error(move |_, section, err| {
                errors_cb.borrow_mut().push(format!(
                    "{}:{} - {}",
                    section.start_location().lines() + 1,
                    section.start_location().line_chars() + 1,
                    err
                ));
            });
            assert!(
                !BASE_CSS.contains("@media") && !HIGH_CONTRAST_CSS.contains("@media"),
                "GTK 4.18 (Debian 13) does not support CSS @media rules; toggle HIGH_CONTRAST_CSS via StyleManager instead"
            );
            provider.load_from_string(BASE_CSS);
            assert!(
                errors.borrow().is_empty(),
                "BASE_CSS parse errors: {:?}",
                errors.borrow()
            );
            provider.load_from_string(HIGH_CONTRAST_CSS);
            assert!(
                errors.borrow().is_empty(),
                "HIGH_CONTRAST_CSS parse errors: {:?}",
                errors.borrow()
            );
            let approval_start = BASE_CSS
                .find(".hortus-agent-approval-card {")
                .expect("approval pending rule must exist");
            let approval_end = approval_start
                + BASE_CSS[approval_start..]
                    .find('}')
                    .expect("approval pending rule closing brace");
            let approval_rule = &BASE_CSS[approval_start..approval_end];
            assert!(approval_rule.contains("background-color: transparent;"));
            assert!(approval_rule.contains("border: none;"));
            assert!(approval_rule.contains("border-left: 1.5px solid alpha(@accent_color, 0.55);"));
            assert!(approval_rule.contains("border-radius: 0px;"));
            assert!(
                !approval_rule.contains("@warning_bg_color")
                    && !approval_rule.contains("@warning_color"),
                "pending approval rule must not carry orange/yellow card fill or border"
            );
        });
    }

    #[test]
    fn l25_format_typography_css_body_optional_priority_and_zero_parse_errors() {
        // 1. body_family == None 时不输出正文 font-family，与 1.3.0 逐像素一致
        let css_default = format_typography_css(15.0, None, "DejaVu Sans Mono");
        assert!(
            !css_default.contains(".hortus-table-cell-editor text { font-family:"),
            "None body_family must not emit body font-family rule"
        );
        assert!(css_default.contains("\"DejaVu Sans Mono\", monospace"));

        // 2. 指定正文字体与代码字体时：正文选择器完整、代码规则排在正文规则之后、且包含高优先级复合纯文本选择器
        let css_custom = format_typography_css(16.0, Some("Noto Serif CJK SC"), "JetBrains Mono");
        for body_sel in [
            ".hortus-note-view",
            ".hortus-note-view text",
            ".hortus-reading-view",
            ".hortus-reading-view text",
            ".hortus-embedded-reading-view",
            ".hortus-embedded-reading-view text",
            ".hortus-table-wrap",
            ".hortus-table-cell-text",
            ".hortus-table-cell-editor",
            ".hortus-table-cell-editor text",
        ] {
            assert!(
                css_custom.contains(body_sel),
                "missing body selector {body_sel} in CSS"
            );
        }
        for code_sel in [
            ".hortus-note-view.hortus-plain-text-view",
            ".hortus-note-view.hortus-plain-text-view text",
            ".hortus-reading-view.hortus-plain-text-view",
            ".hortus-reading-view.hortus-plain-text-view text",
            ".hortus-plain-text-view",
            ".hortus-plain-text-view text",
            ".hortus-code-view",
            ".hortus-code-view text",
            ".hortus-note-view .hortus-code-view",
            ".hortus-note-view .hortus-code-view text",
            ".hortus-code-lang",
            ".hortus-diff-hunk-header",
            ".hortus-diff-add",
            ".hortus-diff-del",
            ".hortus-diff-ctx",
            ".hortus-fallback-code",
            ".hortus-fallback-code text",
            ".hortus-math-inline-fallback",
            ".monospace",
        ] {
            assert!(
                css_custom.contains(code_sel),
                "missing code selector {code_sel} in CSS"
            );
        }
        let body_pos = css_custom
            .find("\"Noto Serif CJK SC\", sans-serif")
            .expect("body font rule");
        let code_pos = css_custom
            .find("\"JetBrains Mono\", monospace")
            .expect("code font rule");
        assert!(
            body_pos < code_pos,
            "code font rule must appear after body font rule"
        );
        // 严禁覆盖应用壳层 UI 选择器
        for chrome_sel in [
            ".hortus-col-topbar",
            ".hortus-tab-bar",
            ".hortus-sidebar-region",
            ".hortus-bottom-panel",
            ".hortus-terminal-surface",
        ] {
            assert!(
                !css_custom.contains(chrome_sel),
                "typography CSS must never touch app chrome selector {chrome_sel}"
            );
        }

        // 3. 通用别名与含引号/反斜杠/控制字符的特殊字体名均由 CssProvider 零报错解析
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l25_format_typography_css_body_optional_priority_and_zero_parse_errors",
            || {
                for (body_opt, code_fam) in [
                    (None, "DejaVu Sans Mono"),
                    (Some("Noto Serif CJK SC"), "DejaVu Sans Mono"),
                    (Some("serif"), "monospace"),
                    (Some("sans-serif"), "Quote \"Mono\" \\ Font"),
                    (Some("system-ui"), "DejaVu Sans Mono"),
                    (
                        Some("Body \"Quote\" \\ \n\tName"),
                        "Code \"Quote\" \\ \rName",
                    ),
                ] {
                    let css = format_typography_css(15.0, body_opt, code_fam);
                    let provider = gtk4::CssProvider::new();
                    let errs = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
                    let errs_cb = std::rc::Rc::clone(&errs);
                    provider.connect_parsing_error(move |_, sec, err| {
                        errs_cb.borrow_mut().push(format!(
                            "{}:{} - {}",
                            sec.start_location().lines() + 1,
                            sec.start_location().line_chars() + 1,
                            err
                        ));
                    });
                    provider.load_from_string(&css);
                    assert!(
                        errs.borrow().is_empty(),
                        "typography CSS parse errors for body={body_opt:?}, code={code_fam:?}: {:?}",
                        errs.borrow()
                    );
                }
            },
        );
    }

    #[test]
    fn tag_table_switches_between_light_and_dark_themes() {
        run_on_gtk_test_thread("tag_table_switches_between_light_and_dark_themes", || {
            let table = create_tag_table_for_theme(false);
            let light_link = table.lookup("link").unwrap().foreground_rgba().unwrap();
            let light_callout_title = table
                .lookup("callout_title_note")
                .unwrap()
                .foreground_rgba()
                .unwrap();
            assert!(
                table
                    .lookup("callout_block")
                    .unwrap()
                    .paragraph_background_rgba()
                    .is_none(),
                "callout_block must not carry rectangular paragraph_background_rgba"
            );
            apply_tag_table_theme(&table, true);
            let dark_link = table.lookup("link").unwrap().foreground_rgba().unwrap();
            let dark_callout_title = table
                .lookup("callout_title_note")
                .unwrap()
                .foreground_rgba()
                .unwrap();
            assert_ne!(light_link, dark_link);
            assert_ne!(light_callout_title, dark_callout_title);
            assert_eq!(dark_link, palette_for_theme(true).link);
        });
    }

    #[test]
    fn link_priority_beats_quote_and_callout_and_edit_clears_margins() {
        run_on_gtk_test_thread(
            "link_priority_beats_quote_and_callout_and_edit_clears_margins",
            || {
                for is_dark in [false, true] {
                    let read_tbl = create_tag_table_for_mode(is_dark, true);
                    let edit_tbl = create_tag_table_for_mode(is_dark, false);

                    for tbl in [&read_tbl, &edit_tbl] {
                        let link = tbl.lookup("link").unwrap();
                        let unresolved = tbl.lookup("unresolved_link").unwrap();
                        let quote = tbl.lookup("quote").unwrap();
                        let quote_block = tbl.lookup("quote_block").unwrap();
                        let callout_block = tbl.lookup("callout_block").unwrap();
                        assert!(link.priority() > quote.priority());
                        assert!(link.priority() > quote_block.priority());
                        assert!(link.priority() > callout_block.priority());
                        assert!(unresolved.priority() > quote_block.priority());
                        assert!(unresolved.priority() > callout_block.priority());
                    }

                    let read_callout = read_tbl.lookup("callout_block").unwrap();
                    let read_quote = read_tbl.lookup("quote_block").unwrap();
                    assert!(read_callout.property::<bool>("left-margin-set"));
                    assert_eq!(read_callout.left_margin(), 16);
                    assert_eq!(read_callout.right_margin(), 12);
                    assert_eq!(read_callout.pixels_above_lines(), 8);
                    assert_eq!(read_callout.pixels_below_lines(), 0);
                    assert!(read_quote.property::<bool>("left-margin-set"));
                    assert_eq!(read_quote.left_margin(), 18);
                    assert_eq!(read_quote.pixels_above_lines(), 8);
                    assert_eq!(read_quote.pixels_below_lines(), 0);

                    let edit_callout = edit_tbl.lookup("callout_block").unwrap();
                    let edit_quote = edit_tbl.lookup("quote_block").unwrap();
                    assert!(edit_callout.property::<bool>("left-margin-set"));
                    assert!(edit_callout.property::<bool>("right-margin-set"));
                    assert!(edit_callout.is_accumulative_margin());
                    assert_eq!(edit_callout.left_margin(), 16);
                    assert_eq!(edit_callout.right_margin(), 12);
                    assert_eq!(edit_callout.pixels_above_lines(), 8);
                    assert_eq!(edit_callout.pixels_below_lines(), 0);
                    assert!(edit_quote.property::<bool>("left-margin-set"));
                    assert!(edit_quote.is_accumulative_margin());
                    assert_eq!(edit_quote.left_margin(), 18);
                    assert_eq!(edit_quote.pixels_above_lines(), 8);
                    assert_eq!(edit_quote.pixels_below_lines(), 0);
                    let edit_first = edit_tbl.lookup("first_line_no_top_pad").unwrap();
                    assert!(!edit_first.property::<bool>("left-margin-set"));
                    assert!(!edit_first.property::<bool>("right-margin-set"));
                    assert!(edit_first.priority() > edit_tbl.lookup("h1").unwrap().priority());
                    // 升级 F03 护栏：编辑态全表凡启用 left/right_margin 的标签必须同时 accumulative_margin == true
                    edit_tbl.foreach(|tag| {
                        let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                        if tag.property::<bool>("left-margin-set")
                            || tag.property::<bool>("right-margin-set")
                        {
                            assert!(
                                tag.is_accumulative_margin(),
                                "F03 violation: edit tag '{name}' set non-accumulative margin"
                            );
                        }
                    });
                }
            },
        );
    }

    #[test]
    fn accent_and_high_contrast_drive_tag_table_sync_and_keep_find_distinct() {
        run_on_gtk_test_thread(
            "accent_and_high_contrast_drive_tag_table_sync_and_keep_find_distinct",
            || {
                let blue = gdk::RGBA::new(0.208, 0.518, 0.894, 1.0);
                let orange = gdk::RGBA::new(0.902, 0.380, 0.0, 1.0);
                let table = create_tag_table_for_mode(true, false);

                apply_tag_table_theme_with(&table, true, blue, false);
                let link_blue = table.lookup("link").unwrap().foreground_rgba().unwrap();
                assert_eq!(
                    table.lookup("link").unwrap().underline(),
                    pango::Underline::None,
                    "standard mode links should omit heavy default underline"
                );
                assert!(
                    table
                        .lookup("callout_block")
                        .unwrap()
                        .paragraph_background_rgba()
                        .is_none(),
                    "callout_block uses rounded Cairo card instead of rectangular paragraph background"
                );
                let task_blue = table.lookup("task").unwrap().foreground_rgba().unwrap();
                let codeblock_bg = table
                    .lookup("codeblock")
                    .unwrap()
                    .paragraph_background_rgba()
                    .unwrap();
                assert!(codeblock_bg.alpha() > 0.0);

                apply_tag_table_theme_with(&table, true, orange, false);
                let link_orange = table.lookup("link").unwrap().foreground_rgba().unwrap();
                let task_orange = table.lookup("task").unwrap().foreground_rgba().unwrap();
                let unresolved = table
                    .lookup("unresolved_link")
                    .unwrap()
                    .foreground_rgba()
                    .unwrap();
                let find_match = table
                    .lookup("find_match")
                    .unwrap()
                    .background_rgba()
                    .unwrap();
                let find_current = table
                    .lookup("find_current")
                    .unwrap()
                    .background_rgba()
                    .unwrap();

                assert_ne!(link_blue, link_orange);
                assert_ne!(task_blue, task_orange);
                assert_ne!(link_orange, unresolved);
                assert_ne!(find_match, find_current);

                let dark_bg = gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0);
                assert!(contrast_ratio(&link_orange, &dark_bg) >= 4.5);

                apply_tag_table_theme_with(&table, true, blue, true);
                let link_hc = table.lookup("link").unwrap().foreground_rgba().unwrap();
                assert!(contrast_ratio(&link_hc, &dark_bg) >= 6.5);
                assert_eq!(
                    table.lookup("link").unwrap().underline(),
                    pango::Underline::Single,
                    "high contrast mode must restore crisp link underline"
                );
                assert_eq!(
                    table.lookup("unresolved_link").unwrap().underline(),
                    pango::Underline::Single
                );
            },
        );
    }

    #[test]
    fn edit_codeblock_contrast_and_zero_margins_hold() {
        run_on_gtk_test_thread("edit_codeblock_contrast_and_zero_margins_hold", || {
            let dark = palette_for_theme_with(true, DEFAULT_ACCENT_RGBA, false);
            let dark_hc = palette_for_theme_with(true, DEFAULT_ACCENT_RGBA, true);
            let light = palette_for_theme_with(false, DEFAULT_ACCENT_RGBA, false);
            let light_hc = palette_for_theme_with(false, DEFAULT_ACCENT_RGBA, true);

            assert!((0.085..=0.10).contains(&dark.codeblock_bg.alpha()));
            assert!(dark_hc.codeblock_bg.alpha() > dark.codeblock_bg.alpha());
            assert!((0.055..=0.068).contains(&light.codeblock_bg.alpha()));
            assert!(light_hc.codeblock_bg.alpha() > light.codeblock_bg.alpha());

            for is_dark in [false, true] {
                let edit_tbl = create_tag_table_for_mode(is_dark, false);
                let cb = edit_tbl.lookup("codeblock").unwrap();
                let inline = edit_tbl.lookup("code").unwrap();
                assert!((cb.scale() - 0.95).abs() < 1e-6);
                assert!((inline.scale() - 0.94).abs() < 1e-6);
                assert!(
                    inline.background_rgba().is_none(),
                    "inline code uses compact Cairo pill instead of full line-height background_rgba"
                );
                assert!(!cb.property::<bool>("left-margin-set"));
                assert!(!cb.property::<bool>("right-margin-set"));
                assert!(!inline.property::<bool>("left-margin-set"));
                assert!(!inline.property::<bool>("right-margin-set"));
            }
        });
    }
}
