// SPDX-License-Identifier: AGPL-3.0-only

use crate::core::PanelRegion;
use crate::dock::ToolDock;
use crate::window::menu::FolderSlotControls;
use crate::window::shell::WindowInner;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, OnceCell};

pub struct ColumnBar {
    pub row: gtk4::Box,
    pub revealer: gtk4::Revealer,
}

impl ColumnBar {
    pub(super) fn new() -> Self {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        row.add_css_class("hortus-col-topbar");
        row.set_height_request(44);
        let handle = gtk4::WindowHandle::new();
        handle.set_child(Some(&row));
        // The tool buttons own their pointer gestures. Leave the handle active
        // over the rest of the bar for native move and maximize. The internal
        // drag controller must yield sequences that begin on a tool chip.
        let controllers = handle.observe_controllers();
        for i in 0..controllers.n_items() {
            let Some(drag) = controllers.item(i).and_downcast::<gtk4::GestureDrag>() else {
                continue;
            };
            drag.connect_begin(|gesture, sequence| {
                let Some((x, y)) = gesture.point(sequence) else {
                    return;
                };
                let mut widget = gesture
                    .widget()
                    .and_then(|w| w.pick(x, y, gtk4::PickFlags::DEFAULT));
                while let Some(w) = widget {
                    if w.has_css_class("hortus-tool-tab") || w.has_css_class("hortus-tab-bar") {
                        gesture.set_state(gtk4::EventSequenceState::Denied);
                        break;
                    }
                    widget = w.parent();
                }
            });
        }
        let revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .reveal_child(true)
            .child(&handle)
            .build();
        Self { row, revealer }
    }
}

pub struct TopbarChrome {
    pub center: ColumnBar,
    pub sides: Option<[ColumnBar; 2]>,
    pub left_chrome_slot: gtk4::Box,
    pub right_chrome_slot: gtk4::Box,
    folder_controls: OnceCell<FolderSlotControls>,
    pub manual_topbars_revealed: Cell<bool>,
}

impl TopbarChrome {
    pub fn new(standalone: bool) -> Self {
        let slot = || gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        let left_chrome_slot = slot();
        left_chrome_slot.append(&gtk4::WindowControls::new(gtk4::PackType::Start));
        let right_chrome_slot = slot();
        right_chrome_slot.append(&gtk4::WindowControls::new(gtk4::PackType::End));
        Self {
            center: ColumnBar::new(),
            sides: (!standalone).then(|| [ColumnBar::new(), ColumnBar::new()]),
            left_chrome_slot,
            right_chrome_slot,
            folder_controls: OnceCell::new(),
            manual_topbars_revealed: Cell::new(true),
        }
    }

    pub fn build_folder(
        &self,
        dock: &ToolDock,
        menu: &gtk4::MenuButton,
    ) -> (gtk4::ToggleButton, gtk4::ToggleButton) {
        let sides = self.sides.as_ref().unwrap();
        for (bar, region) in sides.iter().zip([PanelRegion::Left, PanelRegion::Right]) {
            let root = dock.region_widget(region);
            let strip = dock.strip_bar_widget(region).unwrap();
            root.remove(&strip);
            bar.row.append(&strip);
            root.prepend(&bar.revealer);
        }
        let controls = crate::window::menu::build_folder_slots(
            &self.left_chrome_slot,
            &self.right_chrome_slot,
            menu,
        );
        controls.left_toggle.set_margin_start(3);
        controls.right_toggle.set_margin_end(3);
        sides[0].row.append(&controls.left_toggle);
        sides[1].row.prepend(&controls.right_toggle);
        let toggles = (controls.left_toggle.clone(), controls.right_toggle.clone());
        let _ = self.folder_controls.set(controls);
        toggles
    }

    // Only the slots move. The split views, document and terminal trees stay rooted.
    pub fn place_slots(&self, first: &gtk4::Box, last: &gtk4::Box) {
        for (slot, host, start) in [
            (&self.left_chrome_slot, first, true),
            (&self.right_chrome_slot, last, false),
        ] {
            if let Some(old) = slot.parent().and_downcast::<gtk4::Box>() {
                if old == *host {
                    let sibling = if start {
                        None
                    } else {
                        host.last_child().filter(|last| last != slot)
                    };
                    if start || sibling.is_some() {
                        host.reorder_child_after(slot, sibling.as_ref());
                    }
                    continue;
                }
                old.remove(slot);
            }
            if start {
                host.prepend(slot);
            } else {
                host.append(slot);
            }
        }
    }
}

fn place_after(widget: &impl IsA<gtk4::Widget>, host: &gtk4::Box, after: Option<&gtk4::Widget>) {
    let widget_ref: &gtk4::Widget = widget.upcast_ref();
    if let Some(old) = widget.parent().and_downcast::<gtk4::Box>() {
        if old == *host {
            let already_in_place = match after {
                Some(prev) => prev.next_sibling().as_ref() == Some(widget_ref),
                None => host.first_child().as_ref() == Some(widget_ref),
            };
            if !already_in_place {
                host.reorder_child_after(widget, after);
            }
            return;
        }
        old.remove(widget);
    }
    match after {
        Some(prev) => host.insert_child_after(widget, Some(prev)),
        None => host.prepend(widget),
    }
}

fn place_end(widget: &impl IsA<gtk4::Widget>, host: &gtk4::Box) {
    let widget_ref: &gtk4::Widget = widget.upcast_ref();
    if let Some(old) = widget.parent().and_downcast::<gtk4::Box>() {
        if old == *host {
            if host.last_child().as_ref() != Some(widget_ref) {
                let last = host.last_child();
                host.reorder_child_after(widget, last.as_ref());
            }
            return;
        }
        old.remove(widget);
    }
    host.append(widget);
}

fn place_button(button: &impl IsA<gtk4::Widget>, row: &gtk4::Box, start: bool) {
    if let Some(old) = button.parent().and_downcast::<gtk4::Box>() {
        if old == *row {
            return;
        }
        old.remove(button);
    }
    if start {
        row.prepend(button);
    } else {
        row.append(button);
    }
}

impl WindowInner {
    pub fn sync_chrome_slots(&self) {
        let chrome = &self.chrome;
        let Some([left, right]) = &chrome.sides else {
            return;
        };
        let docked = |split: &adw::OverlaySplitView| split.shows_sidebar() && !split.is_collapsed();
        let left_docked = docked(&self.left_split);
        let right_docked = docked(&self.right_split);
        let panes = self.center_splits.panes.borrow();
        let empty = self.center_stack.visible_child_name().as_deref() != Some("tabs");
        let first = if empty {
            &chrome.center.row
        } else {
            &panes.first().unwrap().bar.row
        };
        let last = if empty {
            &chrome.center.row
        } else {
            &panes.last().unwrap().bar.row
        };
        if panes.len() == 1 {
            place_button(&panes[0].tabs, first, false);
        }
        place_button(&self.source_mode_toggle, first, true);
        place_button(&self.mode_toggle_btn, last, false);
        last.reorder_child_after(&self.mode_toggle_btn, Some(&panes.last().unwrap().tabs));
        chrome.place_slots(
            if left_docked { &left.row } else { first },
            if right_docked { &right.row } else { last },
        );
        if let Some(controls) = chrome.folder_controls.get() {
            if left_docked {
                controls.left_toggle.set_margin_start(3);
                place_end(&controls.left_toggle, &left.row);
            } else {
                controls.left_toggle.set_margin_start(0);
                let left_toggle_w: &gtk4::Widget = controls.left_toggle.upcast_ref();
                let before_sep = controls.left_sep.prev_sibling().and_then(|w| {
                    if &w == left_toggle_w {
                        w.prev_sibling()
                    } else {
                        Some(w)
                    }
                });
                place_after(
                    &controls.left_toggle,
                    &chrome.left_chrome_slot,
                    before_sep.as_ref(),
                );
            }
            if right_docked {
                controls.right_toggle.set_margin_end(3);
                place_after(&controls.right_toggle, &right.row, None);
            } else {
                controls.right_toggle.set_margin_end(0);
                place_after(
                    &controls.right_toggle,
                    &chrome.right_chrome_slot,
                    Some(controls.header_sep.upcast_ref()),
                );
            }
        }
    }

    pub fn topbars_revealed(&self) -> bool {
        self.chrome.manual_topbars_revealed.get() && !self.window.is_fullscreen()
    }

    pub fn sync_topbars_revealed(&self) {
        let show = self.topbars_revealed();
        let panes = self.center_splits.panes.borrow();
        for bar in std::iter::once(&self.chrome.center)
            .chain(self.chrome.sides.iter().flatten())
            .chain(panes.iter().map(|pane| &pane.bar))
        {
            bar.revealer.set_reveal_child(show);
        }
    }

    pub fn set_topbars_revealed(&self, show: bool) {
        self.chrome.manual_topbars_revealed.set(show);
        self.sync_topbars_revealed();
    }
}
