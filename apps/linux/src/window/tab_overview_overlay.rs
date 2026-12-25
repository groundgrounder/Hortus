// SPDX-License-Identifier: AGPL-3.0-only

use super::shell::WindowInner;
use crate::i18n::{Key, fmt1, tr};
use gtk4::prelude::*;
use std::rc::Rc;

pub(crate) struct TabOverviewOverlay {
    pub root: gtk4::Box,
    groups: gtk4::Box,
    close: gtk4::Button,
}

impl TabOverviewOverlay {
    pub fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("hortus-tab-overview");
        root.set_visible(false);
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        header.add_css_class("hortus-overview-header");
        let close_all = gtk4::Button::with_label(tr(Key::MenuCloseAllTabs));
        close_all.set_action_name(Some("win.close-all-tabs"));
        close_all.add_css_class("flat");
        header.append(&close_all);
        let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.append(&spacer);
        let close = gtk4::Button::from_icon_name("window-close-symbolic");
        close.set_action_name(Some("win.close-tab-overview"));
        close.set_tooltip_text(Some(tr(Key::MenuCloseTabOverview)));
        close.add_css_class("flat");
        header.append(&close);
        root.append(&header);

        let groups = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
        groups.set_margin_top(12);
        groups.set_margin_bottom(16);
        groups.set_margin_start(16);
        groups.set_margin_end(16);
        let scrolled = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&groups)
            .build();
        root.append(&scrolled);
        Self {
            root,
            groups,
            close,
        }
    }

    pub fn is_open(&self) -> bool {
        self.root.is_visible()
    }

    pub fn clear(&self) {
        crate::knowledge::clear_box(&self.groups);
    }

    #[cfg(any(feature = "automation", test))]
    pub fn card_count(&self) -> usize {
        let mut count = 0;
        let mut child = self.groups.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if let Ok(flow) = widget.downcast::<gtk4::FlowBox>() {
                count += flow.observe_children().n_items() as usize;
            }
        }
        count
    }
}

impl WindowInner {
    pub(crate) fn set_tab_overview_open(self: &Rc<Self>, open: bool) {
        if open && (self.is_standalone() || self.focus.is_open() || self.note_page_count() == 0) {
            return;
        }
        self.tab_overview.root.set_visible(open);
        self.sync_tab_actions_enabled();
        if open {
            self.refresh_tab_overview();
            self.tab_overview.close.grab_focus();
        } else {
            self.tab_overview.clear();
            self.restore_note_pane_focus(self.center_splits.focused_pane.get());
        }
    }

    pub(super) fn refresh_tab_overview(self: &Rc<Self>) {
        if !self.tab_overview.is_open() {
            return;
        }
        if self.note_page_count() == 0 {
            self.set_tab_overview_open(false);
            return;
        }
        let groups = &self.tab_overview.groups;
        crate::knowledge::clear_box(groups);
        let panes = self.center_splits.panes.borrow().clone();
        let active = self.focused_view().selected_page();
        for (index, pane) in panes.iter().enumerate() {
            if panes.len() > 1 {
                let label = gtk4::Label::new(Some(&fmt1(Key::SplitNumber, index + 1)));
                label.set_xalign(0.0);
                label.add_css_class("heading");
                groups.append(&label);
            }
            let flow = gtk4::FlowBox::builder()
                .selection_mode(gtk4::SelectionMode::None)
                .min_children_per_line(1)
                .max_children_per_line(5)
                .column_spacing(10)
                .row_spacing(10)
                .homogeneous(true)
                .build();
            for index in 0..pane.view.n_pages() {
                let page = pane.view.nth_page(index);
                let Some((path, mode, dirty)) = self
                    .state
                    .borrow()
                    .tabs
                    .values()
                    .find(|tab| tab.page == page)
                    .map(|tab| {
                        let mode = if tab.source_mode {
                            Key::OverviewSource
                        } else if tab.editing {
                            Key::OverviewEditing
                        } else {
                            Key::OverviewReading
                        };
                        (tab.path.clone(), mode, tab.edit_state.borrow().dirty)
                    })
                else {
                    continue;
                };
                let card = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
                card.add_css_class("hortus-overview-card");
                if active.as_ref() == Some(&page) {
                    card.add_css_class("selected");
                }
                let open = gtk4::Button::new();
                open.add_css_class("flat");
                open.set_hexpand(true);
                open.set_tooltip_text(Some(&path));
                let content = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                let name = std::path::Path::new(&path)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or(&path);
                let title = gtk4::Label::new(Some(name));
                title.set_xalign(0.0);
                title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                title.add_css_class("heading");
                content.append(&title);
                let hint = gtk4::Label::new(Some(&path));
                hint.set_xalign(0.0);
                hint.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
                hint.add_css_class("dim-label");
                content.append(&hint);
                let status = if dirty {
                    format!("{} · {}", tr(mode), tr(Key::UnsavedHeading))
                } else {
                    tr(mode).into()
                };
                let status = gtk4::Label::new(Some(&status));
                status.set_xalign(0.0);
                status.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                status.add_css_class("caption");
                content.append(&status);
                open.set_child(Some(&content));
                let weak = Rc::downgrade(self);
                let open_page = page.downgrade();
                open.connect_clicked(move |_| {
                    if let (Some(win), Some(page)) = (weak.upgrade(), open_page.upgrade()) {
                        win.set_tab_overview_open(false);
                        win.select_note_page(&page);
                        win.restore_note_pane_focus(win.center_splits.focused_pane.get());
                    }
                });
                card.append(&open);
                let close = gtk4::Button::from_icon_name("window-close-symbolic");
                close.add_css_class("flat");
                close.set_valign(gtk4::Align::Start);
                close.set_tooltip_text(Some(tr(Key::MenuCloseTab)));
                let weak = Rc::downgrade(self);
                let close_page = page.downgrade();
                close.connect_clicked(move |_| {
                    if let (Some(win), Some(page)) = (weak.upgrade(), close_page.upgrade()) {
                        win.close_note_page(&page);
                    }
                });
                card.append(&close);
                flow.append(&card);
            }
            groups.append(&flow);
        }
    }
}
