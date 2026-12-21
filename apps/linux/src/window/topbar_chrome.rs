// SPDX-License-Identifier: AGPL-3.0-only

use crate::core::PanelRegion;
use crate::dock::ToolDock;
use crate::window::shell::WindowInner;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::Cell;

pub struct ColumnBar {
    pub row: gtk4::Box,
    pub revealer: gtk4::Revealer,
}

impl ColumnBar {
    fn new() -> Self {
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
                    if w.has_css_class("hortus-tool-tab") {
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
            manual_topbars_revealed: Cell::new(true),
        }
    }

    pub fn build_folder(
        &self,
        dock: &ToolDock,
        source: &gtk4::ToggleButton,
        tabs: &adw::TabBar,
        mode: &gtk4::Button,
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
        self.center.row.append(source);
        self.center.row.append(tabs);
        self.center.row.append(mode);
        crate::window::menu::build_folder_slots(
            &self.left_chrome_slot,
            &self.right_chrome_slot,
            menu,
        )
    }

    // Only the slots move. The split views, document and terminal trees stay rooted.
    pub fn place_slots(&self, first: &gtk4::Box, last: &gtk4::Box) {
        for (slot, host, start) in [
            (&self.left_chrome_slot, first, true),
            (&self.right_chrome_slot, last, false),
        ] {
            if let Some(old) = slot.parent().and_downcast::<gtk4::Box>() {
                if old == *host {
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

impl WindowInner {
    pub fn sync_chrome_slots(&self) {
        let chrome = &self.chrome;
        let Some([left, right]) = &chrome.sides else {
            return;
        };
        let docked = |split: &adw::OverlaySplitView| split.shows_sidebar() && !split.is_collapsed();
        chrome.place_slots(
            if docked(&self.left_split) {
                &left.row
            } else {
                &chrome.center.row
            },
            if docked(&self.right_split) {
                &right.row
            } else {
                &chrome.center.row
            },
        );
    }

    pub fn topbars_revealed(&self) -> bool {
        self.chrome.manual_topbars_revealed.get() && !self.window.is_fullscreen()
    }

    pub fn sync_topbars_revealed(&self) {
        let show = self.topbars_revealed();
        for bar in std::iter::once(&self.chrome.center).chain(self.chrome.sides.iter().flatten()) {
            bar.revealer.set_reveal_child(show);
        }
    }

    pub fn set_topbars_revealed(&self, show: bool) {
        self.chrome.manual_topbars_revealed.set(show);
        self.sync_topbars_revealed();
    }
}
