// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Pane focus traversal, rail visibility toggles, and narrow/double-hidden cycling.

use crate::workspace::{FocusPane, LeftTab, NARROW_WIDTH_BREAKPOINT, RightTab, Workspace};

impl Workspace {
    pub fn clamp_focus_for_width(&mut self, term_width: u16) {
        if term_width < NARROW_WIDTH_BREAKPOINT {
            self.wide_overlay_cycle = false;
            if self.narrow_overlay_pane.is_none()
                && matches!(self.focus, FocusPane::Left | FocusPane::Right)
            {
                self.focus = FocusPane::Center;
                self.pending_ctrl_w = false;
                self.pending_rail_g = false;
            }
        } else {
            self.narrow_overlay_pane = None;
            if (self.focus == FocusPane::Left && !self.left_rail_visible(term_width))
                || (self.focus == FocusPane::Right && !self.right_rail_visible(term_width))
            {
                self.focus = FocusPane::Center;
                self.pending_ctrl_w = false;
                self.pending_rail_g = false;
            }
        }
    }

    pub fn left_rail_visible(&self, term_width: u16) -> bool {
        self.is_folder()
            && if term_width < NARROW_WIDTH_BREAKPOINT {
                self.narrow_overlay_pane == Some(FocusPane::Left)
            } else {
                self.left_rail_manual.unwrap_or(true)
            }
    }

    pub fn right_rail_visible(&self, term_width: u16) -> bool {
        self.is_folder()
            && if term_width < NARROW_WIDTH_BREAKPOINT {
                self.narrow_overlay_pane == Some(FocusPane::Right)
            } else {
                self.right_rail_manual.unwrap_or(true)
            }
    }

    pub fn toggle_left_rail(&mut self, term_width: u16) {
        if !self.is_folder() {
            return;
        }
        self.pending_ctrl_w = false;
        self.pending_rail_g = false;
        self.wide_overlay_cycle = false;
        if term_width < NARROW_WIDTH_BREAKPOINT {
            self.narrow_overlay_pane = if self.narrow_overlay_pane == Some(FocusPane::Left) {
                self.focus = FocusPane::Center;
                None
            } else {
                self.leave_vim_insert_and_seal_undo();
                self.focus = FocusPane::Left;
                Some(FocusPane::Left)
            };
        } else {
            let cur = self.left_rail_manual.unwrap_or(true);
            self.left_rail_manual = Some(!cur);
            if cur && self.focus == FocusPane::Left {
                self.focus = FocusPane::Center;
            }
        }
    }

    pub fn toggle_right_rail(&mut self, term_width: u16) {
        if !self.is_folder() {
            return;
        }
        self.pending_ctrl_w = false;
        self.pending_rail_g = false;
        self.wide_overlay_cycle = false;
        if term_width < NARROW_WIDTH_BREAKPOINT {
            self.narrow_overlay_pane = if self.narrow_overlay_pane == Some(FocusPane::Right) {
                self.focus = FocusPane::Center;
                None
            } else {
                self.leave_vim_insert_and_seal_undo();
                self.focus = FocusPane::Right;
                Some(FocusPane::Right)
            };
        } else {
            let cur = self.right_rail_manual.unwrap_or(true);
            self.right_rail_manual = Some(!cur);
            if cur && self.focus == FocusPane::Right {
                self.focus = FocusPane::Center;
            }
        }
        if self.right_rail_visible(term_width) && self.right_tab == RightTab::Agent {
            self.maybe_preconnect_agent_for_width(term_width);
        }
    }

    pub fn step_focus_pane(&mut self, right: bool, term_width: u16) {
        if !self.is_folder() {
            return;
        }
        let target = match (self.focus, right) {
            (FocusPane::Left, true) | (FocusPane::Right, false) => FocusPane::Center,
            (FocusPane::Center, false) | (FocusPane::Right, true) => FocusPane::Left,
            (FocusPane::Center, true) | (FocusPane::Left, false) => FocusPane::Right,
        };
        self.focus_direction_pane(target, term_width);
    }

    pub fn focus_direction_pane(&mut self, target: FocusPane, term_width: u16) {
        self.wide_overlay_cycle = false;
        if !self.is_folder() || target == FocusPane::Center {
            if self.focus != FocusPane::Center {
                self.leave_vim_insert_and_seal_undo();
            } else {
                self.pending_ctrl_w = false;
                self.pending_rail_g = false;
            }
            self.focus = FocusPane::Center;
            self.narrow_overlay_pane = None;
            return;
        }
        self.leave_vim_insert_and_seal_undo();
        match target {
            FocusPane::Left => {
                if term_width < NARROW_WIDTH_BREAKPOINT {
                    self.narrow_overlay_pane = Some(FocusPane::Left);
                } else if self.left_rail_manual == Some(false) {
                    self.left_rail_manual = Some(true);
                }
                self.focus = FocusPane::Left;
            }
            FocusPane::Right => {
                if term_width < NARROW_WIDTH_BREAKPOINT {
                    self.narrow_overlay_pane = Some(FocusPane::Right);
                } else if self.right_rail_manual == Some(false) {
                    self.right_rail_manual = Some(true);
                }
                self.focus = FocusPane::Right;
                if self.right_tab == RightTab::Changes
                    && self.history_session_id.is_some()
                    && self.history_coord.changes_dirty
                {
                    self.refresh_changes_async();
                } else if self.right_tab == RightTab::Agent {
                    self.maybe_preconnect_agent_for_width(term_width);
                }
            }
            FocusPane::Center => {}
        }
    }

    pub fn cycle_next_pane_expanding(&mut self, term_width: u16) {
        if !self.is_folder() {
            return;
        }
        let next = match self.focus {
            FocusPane::Left => FocusPane::Center,
            FocusPane::Center => FocusPane::Right,
            FocusPane::Right => FocusPane::Left,
        };
        self.focus_direction_pane(next, term_width);
    }

    pub fn cycle_focus_visible(&mut self, term_width: u16, forward: bool) {
        if !self.is_folder() {
            self.pending_ctrl_w = false;
            self.pending_rail_g = false;
            self.narrow_overlay_pane = None;
            self.focus = FocusPane::Center;
            return;
        }
        if term_width < NARROW_WIDTH_BREAKPOINT {
            let next = match (self.focus, forward) {
                (FocusPane::Center, true) | (FocusPane::Right, false) => FocusPane::Left,
                (FocusPane::Left, true) | (FocusPane::Center, false) => FocusPane::Right,
                (FocusPane::Right, true) | (FocusPane::Left, false) => FocusPane::Center,
            };
            self.pending_ctrl_w = false;
            self.pending_rail_g = false;
            self.wide_overlay_cycle = false;
            self.leave_vim_insert_and_seal_undo();
            self.focus = next;
            self.narrow_overlay_pane = (next != FocusPane::Center).then_some(next);
            if next == FocusPane::Right
                && self.right_tab == RightTab::Changes
                && self.history_session_id.is_some()
                && self.history_coord.changes_dirty
            {
                self.refresh_changes_async();
            } else if next == FocusPane::Right && self.right_tab == RightTab::Agent {
                self.maybe_preconnect_agent_for_width(term_width);
            }
            return;
        }
        let left_vis = self.left_rail_visible(term_width);
        let right_vis = self.right_rail_visible(term_width);
        if (!left_vis && !right_vis) || self.wide_overlay_cycle {
            let next = match (self.focus, forward) {
                (FocusPane::Center, true) | (FocusPane::Right, false) => FocusPane::Left,
                (FocusPane::Left, true) | (FocusPane::Center, false) => FocusPane::Right,
                (FocusPane::Right, true) | (FocusPane::Left, false) => FocusPane::Center,
            };
            self.pending_ctrl_w = false;
            self.pending_rail_g = false;
            self.leave_vim_insert_and_seal_undo();
            match next {
                FocusPane::Left => {
                    self.wide_overlay_cycle = true;
                    self.left_rail_manual = Some(true);
                    self.right_rail_manual = Some(false);
                }
                FocusPane::Right => {
                    self.wide_overlay_cycle = true;
                    self.left_rail_manual = Some(false);
                    self.right_rail_manual = Some(true);
                    if self.right_tab == RightTab::Changes
                        && self.history_session_id.is_some()
                        && self.history_coord.changes_dirty
                    {
                        self.refresh_changes_async();
                    } else if self.right_tab == RightTab::Agent {
                        self.maybe_preconnect_agent_for_width(term_width);
                    }
                }
                FocusPane::Center => {
                    self.wide_overlay_cycle = false;
                    self.left_rail_manual = Some(false);
                    self.right_rail_manual = Some(false);
                }
            }
            self.focus = next;
            return;
        }
        let mut panes = Vec::with_capacity(3);
        if left_vis {
            panes.push(FocusPane::Left);
        }
        panes.push(FocusPane::Center);
        if right_vis {
            panes.push(FocusPane::Right);
        }
        let cur_idx = panes.iter().position(|&p| p == self.focus).unwrap_or(0);
        let next_idx = if forward {
            (cur_idx + 1) % panes.len()
        } else {
            (cur_idx + panes.len() - 1) % panes.len()
        };
        let next = panes[next_idx];
        self.pending_ctrl_w = false;
        self.pending_rail_g = false;
        if next != self.focus {
            self.leave_vim_insert_and_seal_undo();
            self.focus = next;
            if next == FocusPane::Center {
                self.narrow_overlay_pane = None;
            }
            if next == FocusPane::Right
                && self.right_tab == RightTab::Changes
                && self.history_session_id.is_some()
                && self.history_coord.changes_dirty
            {
                self.refresh_changes_async();
            } else if next == FocusPane::Right && self.right_tab == RightTab::Agent {
                self.maybe_preconnect_agent_for_width(term_width);
            }
        } else if next == FocusPane::Center {
            self.narrow_overlay_pane = None;
        }
    }

    pub fn select_left_tab(&mut self, tab: LeftTab, term_width: u16) {
        if !self.is_folder() {
            return;
        }
        self.leave_vim_insert_and_seal_undo();
        self.wide_overlay_cycle = false;
        self.left_tab = tab;
        self.left_selected = 0;
        self.focus = FocusPane::Left;
        if term_width < NARROW_WIDTH_BREAKPOINT {
            self.narrow_overlay_pane = Some(FocusPane::Left);
        } else if self.left_rail_manual == Some(false) {
            self.left_rail_manual = Some(true);
        }
        if tab == LeftTab::Search {
            self.update_search_hits();
        } else if tab == LeftTab::Tags {
            self.flush_pending_index();
        }
    }

    pub fn select_right_tab(&mut self, tab: RightTab, term_width: u16) {
        if !self.is_folder() {
            if tab == RightTab::Agent {
                self.toast = Some(
                    crate::i18n::tr(self.lang, crate::i18n::Key::AgentStandaloneOnlyHint)
                        .to_owned(),
                );
            }
            return;
        }
        self.leave_vim_insert_and_seal_undo();
        self.wide_overlay_cycle = false;
        self.right_tab = tab;
        self.right_selected = 0;
        self.focus = FocusPane::Right;
        if term_width < NARROW_WIDTH_BREAKPOINT {
            self.narrow_overlay_pane = Some(FocusPane::Right);
        } else if self.right_rail_manual == Some(false) {
            self.right_rail_manual = Some(true);
        }
        if tab == RightTab::Changes {
            if self.history_session_id.is_some() && self.history_coord.changes_dirty {
                self.refresh_changes_async();
            }
        } else if tab == RightTab::Backlinks {
            self.flush_pending_index();
        } else if tab == RightTab::Agent {
            self.maybe_preconnect_agent_for_width(term_width);
        }
    }
}
