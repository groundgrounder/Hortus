// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::widgets::{
    build_checkable_popover_item, build_checkable_popover_item_with_meta, build_popover_empty_label,
};
use super::{
    AgentPanel, COMPACT_PERMISSION_WIDTH, MODEL_SEARCH_THRESHOLD, ModelMenuEntry,
    NARROW_MERGE_CONTROLS_WIDTH, model_option_label, model_provider_prefix,
    raw_thought_level_label,
};
use crate::agent::context_chips::{
    add_active_note_chip, add_selection_chip, chip_compact_label, chip_icon_name, chip_tooltip,
};
use crate::agent::protocol_bridge::parse_profile_adapter;
use crate::agent::session_controller::{PanelSessionPhase, SessionStartMode};
use crate::i18n::{Key, tr};
use crate::knowledge::widgets::clear_box;
use crate::services::ui_prefs::AgentChoices;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_agent::{PermissionMode, SessionControls};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

impl AgentPanel {
    pub fn set_permission_mode(&self, mode: PermissionMode) {
        let Some(profile) = self.selected_profile() else {
            self.inner.state.borrow_mut().selected_permission_mode = mode;
            self.sync_permission_ui();
            return;
        };
        let can_resume = self.can_resume();
        let mut st = self.inner.state.borrow_mut();
        if mode == st.selected_permission_mode || st.pending_permission {
            return;
        }
        let rebuild = mode == PermissionMode::ReadOnly
            || st.selected_permission_mode == PermissionMode::ReadOnly;
        if rebuild
            && matches!(
                st.phase,
                PanelSessionPhase::Running
                    | PanelSessionPhase::AwaitingApproval
                    | PanelSessionPhase::Cancelling
            )
        {
            drop(st);
            self.show_error_banner(tr(Key::AgentStopBeforePermission));
            return;
        }
        if mode == PermissionMode::ReadOnly
            && parse_profile_adapter(profile.adapter.as_deref()) == Some(hortus_agent::Adapter::Acp)
        {
            drop(st);
            self.show_error_banner(tr(Key::AgentErrUnsupportedReadOnly));
            return;
        }
        if rebuild && st.active_local_session_id.is_some() && !can_resume {
            drop(st);
            self.show_resume_block(tr(Key::AgentErrResumeUnavailable));
            return;
        }
        if !rebuild && let Some(client) = st.active_client.as_ref() {
            if !client.set_permission_mode(mode) {
                drop(st);
                self.show_error_banner(tr(Key::AgentErrTransportClosed));
                return;
            }
            st.pending_permission = true;
            drop(st);
            self.sync_phase_ui();
            return;
        }
        st.selected_permission_mode = mode;
        let has_client = st.active_client.is_some();
        let snapshotting = st.snapshot_cancel_flag.is_some();
        let prepared = st.prepared_local_id.clone();
        let title = st.active_session_title.clone();
        let bound = st.active_local_session_id.is_some();
        drop(st);
        self.sync_permission_ui();
        if !has_client {
            return;
        }
        if snapshotting {
            self.detach_client();
        } else if bound {
            self.resume_bound(profile, false);
        } else if let Some(local_id) = prepared {
            self.start_session_actor(profile, SessionStartMode::Start { local_id, title });
        } else {
            self.start_session_actor(profile, SessionStartMode::Preconnect);
        }
    }

    pub(super) fn apply_composer_breakpoints(&self, width: i32) {
        let narrow_merge = width > 0 && width <= NARROW_MERGE_CONTROLS_WIDTH;
        let compact_perm = width > 0 && width <= COMPACT_PERMISSION_WIDTH;
        let (controls_changed, perm_changed) = {
            let mut st = self.inner.state.borrow_mut();
            let c_changed = st.narrow_merge_controls != narrow_merge;
            let p_changed = st.compact_perm_button != compact_perm;
            st.narrow_merge_controls = narrow_merge;
            st.compact_perm_button = compact_perm;
            (c_changed, p_changed)
        };
        if controls_changed {
            self.sync_controls_ui();
        }
        if perm_changed {
            self.sync_permission_ui();
        }
    }

    pub(super) fn sync_permission_ui(&self) {
        let (mode, compact) = {
            let st = self.inner.state.borrow();
            (st.selected_permission_mode, st.compact_perm_button)
        };
        let (short_label, menu_label) = match mode {
            PermissionMode::Interactive => {
                (tr(Key::AgentPanelPermAsk), tr(Key::AgentPanelPermMenuAsk))
            }
            PermissionMode::AutoApprove => {
                (tr(Key::AgentPanelPermAuto), tr(Key::AgentPanelPermMenuAuto))
            }
            PermissionMode::ReadOnly => (
                tr(Key::AgentPanelPermReadOnly),
                tr(Key::AgentPanelPermMenuReadOnly),
            ),
        };
        self.inner.perm_icon.set_visible(compact);
        self.inner.perm_label.set_text(short_label);
        self.inner.perm_label.set_visible(!compact);
        self.inner.perm_chevron.set_visible(!compact);
        if compact {
            self.inner
                .perm_btn
                .add_css_class("hortus-agent-perm-compact");
        } else {
            self.inner
                .perm_btn
                .remove_css_class("hortus-agent-perm-compact");
        }
        self.inner
            .perm_btn
            .remove_css_class("hortus-agent-perm-auto");
        self.inner
            .perm_btn
            .remove_css_class("hortus-agent-perm-readonly");
        match mode {
            PermissionMode::Interactive => {}
            PermissionMode::AutoApprove => {
                self.inner.perm_btn.add_css_class("hortus-agent-perm-auto");
            }
            PermissionMode::ReadOnly => {
                self.inner
                    .perm_btn
                    .add_css_class("hortus-agent-perm-readonly");
            }
        }
        self.inner.perm_btn.set_tooltip_text(Some(&format!(
            "{} · {menu_label}",
            tr(Key::AgentPanelPermTooltip)
        )));
        self.inner
            .perm_ask_check
            .set_opacity(if mode == PermissionMode::Interactive {
                1.0
            } else {
                0.0
            });
        self.inner
            .perm_auto_check
            .set_opacity(if mode == PermissionMode::AutoApprove {
                1.0
            } else {
                0.0
            });
        self.inner
            .perm_readonly_check
            .set_opacity(if mode == PermissionMode::ReadOnly {
                1.0
            } else {
                0.0
            });
    }

    pub(super) fn refresh_attach_popover_tags(&self) {
        let active_note = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_query_active_note))
            .and_then(|cb| cb());
        if let Some(relpath) = active_note {
            let short = std::path::Path::new(&relpath)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&relpath);
            self.inner.add_note_tag.set_text(short);
            self.inner.add_note_tag.set_visible(true);
        } else {
            self.inner.add_note_tag.set_text("");
            self.inner.add_note_tag.set_visible(false);
        }
    }

    pub fn request_set_model(&self, model_id: String) {
        self.change_control(model_id, true, true);
    }

    pub fn request_set_thought_level(&self, level_id: String) {
        self.change_control(level_id, false, true);
    }

    fn change_control(&self, id: String, model: bool, user: bool) {
        let mut st = self.inner.state.borrow_mut();
        if st.controls_busy || (user && st.phase != PanelSessionPhase::Ready) {
            drop(st);
            self.show_error_banner(tr(Key::AgentErrTurnBusy));
            return;
        }
        if user {
            st.restore = AgentChoices::default();
        }
        let sent = st.active_client.as_ref().is_some_and(|c| {
            if model {
                c.set_model(id)
            } else {
                c.set_thought_level(id)
            }
        });
        if !sent {
            drop(st);
            self.show_error_banner(tr(Key::AgentErrTransportClosed));
            return;
        }
        st.controls_busy = true;
        st.remember_control = user;
        drop(st);
        self.sync_controls_ui();
    }

    pub(super) fn restore_controls(&self) {
        let mut st = self.inner.state.borrow_mut();
        if !st.protocol_ready
            || st.controls_busy
            || !matches!(
                st.phase,
                PanelSessionPhase::Ready | PanelSessionPhase::Connecting
            )
        {
            return;
        }
        if let Some(id) = st.restore.model.clone() {
            if st.session_controls.models.is_empty() {
                return;
            }
            st.restore.model = None;
            if !st.session_controls.models.iter().any(|m| m.id == id) {
                st.restore.thought = None;
                return;
            }
            if st.session_controls.current_model_id.as_ref() != Some(&id) {
                drop(st);
                self.change_control(id, true, false);
                return;
            }
        }
        // 模型列表和思考档可能分帧到达。未收到档位时保留待恢复值。
        if !st.session_controls.thought_levels.is_empty()
            && let Some(id) = st.restore.thought.take()
            && st.session_controls.current_thought_level_id.as_ref() != Some(&id)
            && st
                .session_controls
                .thought_levels
                .iter()
                .any(|t| t.id == id)
        {
            drop(st);
            self.change_control(id, false, false);
        }
    }

    pub(super) fn sync_controls_ui(&self) {
        let (phase, controls, session_model, narrow_merge) = {
            let st = self.inner.state.borrow();
            (
                st.phase,
                st.session_controls.clone(),
                st.session_model
                    .as_ref()
                    .map(|m| m.0.trim().to_string())
                    .filter(|s| !s.is_empty()),
                st.narrow_merge_controls,
            )
        };
        let model_display = resolve_current_model_display(&controls, session_model.as_deref());
        let enabled = phase == PanelSessionPhase::Ready && !self.inner.state.borrow().controls_busy;
        let has_thoughts = !controls.thought_levels.is_empty();
        self.inner.profile_combo.set_sensitive(
            !self.inner.state.borrow().structured_profiles.is_empty()
                && !phase.is_busy()
                && !matches!(phase, PanelSessionPhase::Failed | PanelSessionPhase::Exited)
                && !self.inner.state.borrow().controls_busy,
        );
        let thought_display = if has_thoughts {
            resolve_current_thought_display(&controls)
        } else {
            None
        };
        let is_connecting = matches!(
            phase,
            PanelSessionPhase::Preconnecting
                | PanelSessionPhase::Connecting
                | PanelSessionPhase::Snapshotting
        );

        let (model_text, model_muted, model_tip) = if let Some(ref name) = model_display {
            (
                name.clone(),
                false,
                format!("{} · {name}", tr(Key::AgentControlSwitchModelTooltip)),
            )
        } else if is_connecting {
            (
                tr(Key::AgentPanelStatusConnecting).to_string(),
                true,
                tr(Key::AgentPanelStatusConnecting).to_string(),
            )
        } else {
            (
                tr(Key::AgentControlModelLabel).to_string(),
                true,
                tr(Key::AgentControlSwitchModelTooltip).to_string(),
            )
        };

        self.inner.model_label.set_text(&model_text);
        self.inner.model_btn.set_tooltip_text(Some(&model_tip));
        if model_muted {
            self.inner.model_btn.add_css_class("hortus-agent-mt-muted");
        } else {
            self.inner
                .model_btn
                .remove_css_class("hortus-agent-mt-muted");
        }
        self.inner
            .model_btn
            .set_sensitive(enabled && !controls.models.is_empty());

        if let Some(ref thought) = thought_display {
            self.inner.thought_label.set_text(thought);
            self.inner.thought_btn.set_tooltip_text(Some(&format!(
                "{} · {thought}",
                tr(Key::AgentControlSwitchThoughtTooltip)
            )));
            self.inner.thought_btn.set_sensitive(enabled);
        } else {
            self.inner.thought_label.set_text(if has_thoughts {
                tr(Key::AgentControlThoughtLabel)
            } else {
                ""
            });
            self.inner
                .thought_btn
                .set_tooltip_text(Some(tr(Key::AgentControlSwitchThoughtTooltip)));
            self.inner
                .thought_btn
                .set_sensitive(enabled && has_thoughts);
        }

        let combined_text = match (&model_display, &thought_display) {
            (Some(m), Some(t)) if !t.is_empty() => format!("{m} · {t}"),
            _ => model_text.clone(),
        };
        self.inner.combined_mt_label.set_text(&combined_text);
        if model_muted && !has_thoughts {
            self.inner
                .combined_mt_btn
                .add_css_class("hortus-agent-mt-muted");
        } else {
            self.inner
                .combined_mt_btn
                .remove_css_class("hortus-agent-mt-muted");
        }
        self.inner
            .combined_mt_btn
            .set_sensitive(enabled && (!controls.models.is_empty() || has_thoughts));
        let combined_tip = if let Some(ref m) = model_display {
            if let Some(ref t) = thought_display {
                format!("{} · {m} · {t}", tr(Key::AgentControlCombinedTooltip))
            } else {
                format!("{} · {m}", tr(Key::AgentControlCombinedTooltip))
            }
        } else {
            tr(Key::AgentControlCombinedTooltip).to_string()
        };
        self.inner
            .combined_mt_btn
            .set_tooltip_text(Some(&combined_tip));

        if narrow_merge {
            self.inner.model_btn.set_visible(false);
            self.inner.thought_btn.set_visible(false);
            self.inner.combined_mt_btn.set_visible(true);
        } else {
            self.inner.model_btn.set_visible(true);
            self.inner.thought_btn.set_visible(has_thoughts);
            self.inner.combined_mt_btn.set_visible(false);
        }

        let should_rebuild = {
            let st = self.inner.state.borrow();
            st.last_rendered_controls.as_ref() != Some(&controls)
        };
        if should_rebuild {
            self.rebuild_control_popovers(&controls);
            self.inner.state.borrow_mut().last_rendered_controls = Some(controls);
        }
    }

    pub(super) fn rebuild_control_popovers(&self, controls: &SessionControls) {
        let label_counts = count_duplicate_model_labels(&controls.models);
        let mut model_entries = Vec::with_capacity(controls.models.len());

        clear_box(&self.inner.model_menu_box);
        let model_hdr = gtk4::Label::new(Some(tr(Key::AgentControlModelLabel)));
        model_hdr.add_css_class("hortus-agent-popover-section");
        model_hdr.set_xalign(0.0);
        self.inner.model_menu_box.append(&model_hdr);
        for opt in &controls.models {
            let label = model_option_label(opt);
            let selected = controls.current_model_id.as_deref() == Some(opt.id.as_str());
            let provider_tag = if label_counts.get(label).copied().unwrap_or(0) > 1 {
                model_provider_prefix(&opt.id)
            } else {
                None
            };
            let tooltip = {
                let id_trimmed = opt.id.trim();
                if id_trimmed.is_empty() {
                    label
                } else {
                    id_trimmed
                }
            };
            let (btn, _) = build_checkable_popover_item_with_meta(
                label,
                provider_tag,
                Some(tooltip),
                selected,
            );
            let weak = Rc::downgrade(&self.inner);
            let pop_weak = self.inner.model_popover.downgrade();
            let target_id = opt.id.clone();
            btn.connect_clicked(move |_| {
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                if let Some(inner) = weak.upgrade() {
                    (AgentPanel { inner }).request_set_model(target_id.clone());
                }
            });
            self.inner.model_menu_box.append(&btn);
            model_entries.push(ModelMenuEntry {
                button: btn,
                name_lower: label.to_lowercase(),
                id_lower: opt.id.trim().to_lowercase(),
                selected,
            });
        }
        let model_empty_label = if !controls.models.is_empty() {
            let empty = build_popover_empty_label(tr(Key::AgentControlNoMatchingModels));
            self.inner.model_menu_box.append(&empty);
            Some(empty)
        } else {
            None
        };

        clear_box(&self.inner.thought_menu_box);
        let thought_hdr = gtk4::Label::new(Some(tr(Key::AgentControlThoughtLabel)));
        thought_hdr.add_css_class("hortus-agent-popover-section");
        thought_hdr.set_xalign(0.0);
        self.inner.thought_menu_box.append(&thought_hdr);
        for opt in &controls.thought_levels {
            // 100% 透传引擎原始思考档位名，绝不私自翻译或硬编码映射。
            let label = raw_thought_level_label(opt);
            let selected = controls.current_thought_level_id.as_deref() == Some(opt.id.as_str());
            let (btn, _) = build_checkable_popover_item(label, selected);
            let weak = Rc::downgrade(&self.inner);
            let pop_weak = self.inner.thought_popover.downgrade();
            let target_id = opt.id.clone();
            btn.connect_clicked(move |_| {
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                if let Some(inner) = weak.upgrade() {
                    (AgentPanel { inner }).request_set_thought_level(target_id.clone());
                }
            });
            self.inner.thought_menu_box.append(&btn);
        }

        let mut combined_model_entries = Vec::with_capacity(controls.models.len());
        let mut combined_model_empty_label = None;
        clear_box(&self.inner.combined_mt_menu_box);
        if !controls.models.is_empty() {
            let hdr = gtk4::Label::new(Some(tr(Key::AgentControlModelLabel)));
            hdr.add_css_class("hortus-agent-popover-section");
            hdr.set_xalign(0.0);
            self.inner.combined_mt_menu_box.append(&hdr);
            for opt in &controls.models {
                let label = model_option_label(opt);
                let selected = controls.current_model_id.as_deref() == Some(opt.id.as_str());
                let provider_tag = if label_counts.get(label).copied().unwrap_or(0) > 1 {
                    model_provider_prefix(&opt.id)
                } else {
                    None
                };
                let tooltip = {
                    let id_trimmed = opt.id.trim();
                    if id_trimmed.is_empty() {
                        label
                    } else {
                        id_trimmed
                    }
                };
                let (btn, _) = build_checkable_popover_item_with_meta(
                    label,
                    provider_tag,
                    Some(tooltip),
                    selected,
                );
                let weak = Rc::downgrade(&self.inner);
                let pop_weak = self.inner.combined_mt_popover.downgrade();
                let target_id = opt.id.clone();
                btn.connect_clicked(move |_| {
                    if let Some(pop) = pop_weak.upgrade() {
                        pop.popdown();
                    }
                    if let Some(inner) = weak.upgrade() {
                        (AgentPanel { inner }).request_set_model(target_id.clone());
                    }
                });
                self.inner.combined_mt_menu_box.append(&btn);
                combined_model_entries.push(ModelMenuEntry {
                    button: btn,
                    name_lower: label.to_lowercase(),
                    id_lower: opt.id.trim().to_lowercase(),
                    selected,
                });
            }
            let empty = build_popover_empty_label(tr(Key::AgentControlNoMatchingModels));
            self.inner.combined_mt_menu_box.append(&empty);
            combined_model_empty_label = Some(empty);
        }
        if !controls.thought_levels.is_empty() {
            if !controls.models.is_empty() {
                let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
                sep.add_css_class("hortus-agent-popover-sep");
                self.inner.combined_mt_menu_box.append(&sep);
            }
            let hdr = gtk4::Label::new(Some(tr(Key::AgentControlThoughtLabel)));
            hdr.add_css_class("hortus-agent-popover-section");
            hdr.set_xalign(0.0);
            self.inner.combined_mt_menu_box.append(&hdr);
            for opt in &controls.thought_levels {
                let label = raw_thought_level_label(opt);
                let selected =
                    controls.current_thought_level_id.as_deref() == Some(opt.id.as_str());
                let (btn, _) = build_checkable_popover_item(label, selected);
                let weak = Rc::downgrade(&self.inner);
                let pop_weak = self.inner.combined_mt_popover.downgrade();
                let target_id = opt.id.clone();
                btn.connect_clicked(move |_| {
                    if let Some(pop) = pop_weak.upgrade() {
                        pop.popdown();
                    }
                    if let Some(inner) = weak.upgrade() {
                        (AgentPanel { inner }).request_set_thought_level(target_id.clone());
                    }
                });
                self.inner.combined_mt_menu_box.append(&btn);
            }
        }

        {
            let mut st = self.inner.state.borrow_mut();
            st.model_menu_entries = model_entries;
            st.model_empty_label = model_empty_label;
            st.combined_model_menu_entries = combined_model_entries;
            st.combined_model_empty_label = combined_model_empty_label;
        }

        let show_search = controls.models.len() >= MODEL_SEARCH_THRESHOLD;
        for (combined, entry) in [
            (false, &self.inner.model_search_entry),
            (true, &self.inner.combined_mt_search_entry),
        ] {
            entry.set_visible(show_search);
            if !show_search {
                if !entry.text().is_empty() {
                    entry.set_text("");
                }
            } else {
                let current_query = entry.text().to_string();
                if !current_query.trim().is_empty() {
                    self.apply_model_popover_filter(combined, &current_query);
                }
            }
        }
    }

    pub(super) fn apply_model_popover_filter(&self, combined: bool, query: &str) {
        let q = query.trim().to_lowercase();
        let (entries, empty_label) = {
            let st = self.inner.state.borrow();
            if combined {
                (
                    st.combined_model_menu_entries.clone(),
                    st.combined_model_empty_label.clone(),
                )
            } else {
                (st.model_menu_entries.clone(), st.model_empty_label.clone())
            }
        };
        let mut visible_count = 0usize;
        for entry in &entries {
            let matched =
                q.is_empty() || entry.name_lower.contains(&q) || entry.id_lower.contains(&q);
            entry.button.set_visible(matched);
            if matched {
                visible_count += 1;
            }
        }
        if let Some(empty_lbl) = empty_label {
            empty_lbl.set_visible(!entries.is_empty() && visible_count == 0);
        }
        let scroll = if combined {
            &self.inner.combined_mt_scroll
        } else {
            &self.inner.model_scroll
        };
        let adj = scroll.vadjustment();
        adj.set_value(adj.lower());
    }

    pub(super) fn on_model_popover_show(&self, combined: bool) {
        let (search_entry, scroll) = if combined {
            (
                &self.inner.combined_mt_search_entry,
                &self.inner.combined_mt_scroll,
            )
        } else {
            (&self.inner.model_search_entry, &self.inner.model_scroll)
        };
        if !search_entry.text().is_empty() {
            search_entry.set_text("");
        } else {
            self.apply_model_popover_filter(combined, "");
        }
        let adj = scroll.vadjustment();
        adj.set_value(adj.lower());

        let weak = Rc::downgrade(&self.inner);
        glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let this = AgentPanel { inner };
            let entry = if combined {
                &this.inner.combined_mt_search_entry
            } else {
                &this.inner.model_search_entry
            };
            let popover = if combined {
                &this.inner.combined_mt_popover
            } else {
                &this.inner.model_popover
            };
            if popover.is_visible() && entry.is_visible() {
                entry.grab_focus();
            }
            if !this.scroll_selected_model_into_view(combined) {
                let target_scroll = if combined {
                    &this.inner.combined_mt_scroll
                } else {
                    &this.inner.model_scroll
                };
                let weak_tick = Rc::downgrade(&this.inner);
                let remaining = Cell::new(8u8);
                target_scroll.add_tick_callback(move |_, _| {
                    let left = remaining.get();
                    if left == 0 {
                        return glib::ControlFlow::Break;
                    }
                    remaining.set(left - 1);
                    let Some(inner) = weak_tick.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    if (AgentPanel { inner }).scroll_selected_model_into_view(combined) {
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
            }
        });
    }

    fn scroll_selected_model_into_view(&self, combined: bool) -> bool {
        let (popover, search_entry, scroll, menu_box) = if combined {
            (
                &self.inner.combined_mt_popover,
                &self.inner.combined_mt_search_entry,
                &self.inner.combined_mt_scroll,
                &self.inner.combined_mt_menu_box,
            )
        } else {
            (
                &self.inner.model_popover,
                &self.inner.model_search_entry,
                &self.inner.model_scroll,
                &self.inner.model_menu_box,
            )
        };
        if !popover.is_visible() || !search_entry.text().trim().is_empty() {
            return true;
        }
        let selected_btn = {
            let st = self.inner.state.borrow();
            let entries = if combined {
                &st.combined_model_menu_entries
            } else {
                &st.model_menu_entries
            };
            entries
                .iter()
                .find(|e| e.selected && e.button.is_visible())
                .map(|e| e.button.clone())
        };
        let Some(btn) = selected_btn else {
            return true;
        };
        let adj = scroll.vadjustment();
        let page = adj.page_size();
        let upper = adj.upper();
        if page <= 0.0 || upper <= 0.0 {
            return false;
        }
        if upper <= page {
            return true;
        }
        let Some(bounds) = btn.compute_bounds(menu_box) else {
            return false;
        };
        let item_h = f64::from(bounds.height());
        if item_h <= 0.0 {
            return false;
        }
        let item_top = f64::from(bounds.y());
        let item_bottom = item_top + item_h;
        let max_val = (upper - page).max(adj.lower());
        if item_top < adj.value() || item_bottom > adj.value() + page {
            let target = (item_top - (page - item_h) * 0.5).clamp(adj.lower(), max_val);
            adj.set_value(target);
        }
        true
    }

    pub fn attach_active_note_from_window(&self) -> bool {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_query_active_note));
        let Some(relpath) = cb.and_then(|f| f()) else {
            self.emit_toast(tr(Key::ToastNoNoteOpen));
            return false;
        };
        let added = add_active_note_chip(&mut self.inner.state.borrow_mut().context_chips, relpath);
        if added {
            self.rebuild_context_chips_ui();
        }
        added
    }

    pub fn attach_active_selection_from_window(&self) -> bool {
        let cb = self
            .inner
            .state
            .borrow()
            .callbacks
            .as_ref()
            .map(|c| Rc::clone(&c.on_query_active_selection));
        let Some(crate::agent::context_chips::NoteSelection {
            source_path,
            lines,
            text,
        }) = cb.and_then(|f| f())
        else {
            self.emit_toast(tr(Key::AgentContextNoSelectionToast));
            return false;
        };
        if text.trim().is_empty() {
            self.emit_toast(tr(Key::AgentContextNoSelectionToast));
            return false;
        }
        let changed = add_selection_chip(
            &mut self.inner.state.borrow_mut().context_chips,
            source_path,
            lines,
            text,
        );
        if changed {
            self.rebuild_context_chips_ui();
        }
        changed
    }

    pub fn remove_context_chip(&self, index: usize) {
        let removed = {
            let mut st = self.inner.state.borrow_mut();
            if index < st.context_chips.len() {
                st.context_chips.remove(index);
                true
            } else {
                false
            }
        };
        if removed {
            self.rebuild_context_chips_ui();
        }
    }

    pub fn clear_context_chips(&self) {
        self.inner.state.borrow_mut().context_chips.clear();
        self.rebuild_context_chips_ui();
    }

    pub(super) fn rebuild_context_chips_ui(&self) {
        let flow = &self.inner.context_chips_flow;
        while let Some(child) = flow.first_child() {
            flow.remove(&child);
        }
        let chips = self.inner.state.borrow().context_chips.clone();
        if chips.is_empty() {
            flow.set_visible(false);
            return;
        }
        for (idx, chip) in chips.iter().enumerate() {
            let pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
            pill.add_css_class("hortus-agent-context-chip");
            pill.set_tooltip_text(Some(&chip_tooltip(chip)));

            let icon = gtk4::Image::from_icon_name(chip_icon_name(chip));
            icon.set_pixel_size(12);

            let label = gtk4::Label::new(Some(&chip_compact_label(chip)));
            label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            label.set_max_width_chars(18);

            let remove_btn = gtk4::Button::builder()
                .icon_name("window-close-symbolic")
                .tooltip_text(tr(Key::AgentContextRemoveChipTooltip))
                .build();
            remove_btn.add_css_class("flat");
            remove_btn.add_css_class("hortus-agent-chip-remove-btn");
            let weak_rem = Rc::downgrade(&self.inner);
            remove_btn.connect_clicked(move |_| {
                if let Some(inner) = weak_rem.upgrade() {
                    (AgentPanel { inner }).remove_context_chip(idx);
                }
            });

            pill.append(&icon);
            pill.append(&label);
            pill.append(&remove_btn);
            flow.append(&pill);
            if let Some(child) = flow.child_at_index(idx as i32) {
                child.set_focusable(false);
            }
        }
        flow.set_visible(true);
    }
}

fn resolve_current_model_display(
    controls: &SessionControls,
    fallback_model: Option<&str>,
) -> Option<String> {
    if let Some(cur_id) = controls
        .current_model_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(opt) = controls.models.iter().find(|m| m.id == cur_id) {
            let label = model_option_label(opt);
            if !label.is_empty() {
                return Some(label.to_string());
            }
        }
        return Some(cur_id.to_string());
    }
    fallback_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn resolve_current_thought_display(controls: &SessionControls) -> Option<String> {
    if let Some(cur_id) = controls
        .current_thought_level_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(opt) = controls.thought_levels.iter().find(|t| t.id == cur_id) {
            let label = raw_thought_level_label(opt);
            if !label.is_empty() {
                return Some(label.to_string());
            }
        }
        return Some(cur_id.to_string());
    }
    None
}

fn count_duplicate_model_labels(models: &[hortus_agent::ModelOption]) -> HashMap<String, usize> {
    let mut counts = HashMap::with_capacity(models.len());
    for opt in models {
        let label = model_option_label(opt);
        if !label.is_empty() {
            *counts.entry(label.to_string()).or_insert(0) += 1;
        }
    }
    counts
}
