// SPDX-License-Identifier: AGPL-3.0-only

use super::shell::WindowInner;
use super::topbar_chrome::ColumnBar;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub(crate) const MIN_NOTE_PANE_WIDTH: f64 = 260.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PaneId(u64);

pub(crate) struct CenterPane {
    pub id: PaneId,
    pub root: gtk4::Overlay,
    pub bar: ColumnBar,
    pub tabs: adw::TabBar,
    pub view: adw::TabView,
    edge: gtk4::Label,
    edge_target: gtk4::Box,
    pub weight: Cell<f64>,
}

impl CenterPane {
    fn new(id: PaneId, standalone: bool, weight: f64) -> Self {
        let view = adw::TabView::new();
        view.set_vexpand(true);
        view.set_hexpand(true);
        let tabs = adw::TabBar::new();
        tabs.add_css_class("inline");
        tabs.add_css_class("hortus-tab-bar");
        tabs.set_view(Some(&view));
        tabs.set_autohide(false);
        tabs.set_expand_tabs(true);
        tabs.set_hexpand(true);
        let bar = ColumnBar::new();
        bar.row.append(&tabs);
        let body = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        body.add_css_class("hortus-content-surface");
        body.set_size_request(MIN_NOTE_PANE_WIDTH as i32, -1);
        if !standalone {
            body.append(&bar.revealer);
        }
        body.append(&view);
        let root = gtk4::Overlay::new();
        root.add_css_class("hortus-note-pane");
        root.set_child(Some(&body));
        let edge = gtk4::Label::new(Some(crate::i18n::tr(crate::i18n::Key::DropToSplit)));
        edge.add_css_class("hortus-edge-split-drop");
        edge.set_halign(gtk4::Align::End);
        edge.set_valign(gtk4::Align::Fill);
        edge.set_can_target(false);
        edge.set_visible(false);
        root.add_overlay(&edge);
        let edge_target = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        edge_target.set_halign(gtk4::Align::End);
        edge_target.set_valign(gtk4::Align::Fill);
        edge_target.set_width_request(28);
        edge_target.set_visible(false);
        root.add_overlay(&edge_target);
        Self {
            id,
            root,
            bar,
            tabs,
            view,
            edge,
            edge_target,
            weight: Cell::new(weight),
        }
    }
}

#[derive(Clone, Copy)]
enum TabDrop {
    Move(PaneId),
    SplitAfter(PaneId),
}

pub(crate) struct CenterSplitHost {
    pub root: gtk4::Box,
    pub panes: RefCell<Vec<Rc<CenterPane>>>,
    pub focused_pane: Cell<PaneId>,
    pub transferring_pages: RefCell<HashMap<adw::TabPage, i32>>,
    pub last_visible_ids: RefCell<HashSet<u64>>,
    next_id: Cell<u64>,
    splitters: RefCell<Vec<gtk4::Paned>>,
    probe: gtk4::Paned,
    pending_drop: RefCell<Option<(adw::TabPage, TabDrop)>>,
    last_page_drag: RefCell<Option<adw::TabPage>>,
    last_drag_source: gtk4::DragSource,
}

impl CenterSplitHost {
    pub fn new(standalone: bool) -> Self {
        let first = Rc::new(CenterPane::new(PaneId(1), standalone, 1.0));
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.append(&first.root);
        let probe = gtk4::Paned::new(gtk4::Orientation::Horizontal);
        probe.set_start_child(Some(&gtk4::Box::new(gtk4::Orientation::Horizontal, 0)));
        probe.set_end_child(Some(&gtk4::Box::new(gtk4::Orientation::Horizontal, 0)));
        Self {
            root,
            panes: RefCell::new(vec![first]),
            focused_pane: Cell::new(PaneId(1)),
            transferring_pages: RefCell::default(),
            last_visible_ids: RefCell::default(),
            next_id: Cell::new(2),
            splitters: RefCell::default(),
            probe,
            pending_drop: RefCell::default(),
            last_page_drag: RefCell::default(),
            last_drag_source: gtk4::DragSource::new(),
        }
    }

    pub fn focused(&self) -> Rc<CenterPane> {
        self.pane(self.focused_pane.get())
            .expect("focused note pane")
    }

    pub fn pane(&self, id: PaneId) -> Option<Rc<CenterPane>> {
        self.panes
            .borrow()
            .iter()
            .find(|pane| pane.id == id)
            .cloned()
    }

    pub fn handle_width(&self) -> f64 {
        let splitters = self.splitters.borrow();
        let paned = splitters.first().unwrap_or(&self.probe);
        let measure = |widget: &gtk4::Widget| widget.measure(gtk4::Orientation::Horizontal, -1).0;
        f64::from(
            (measure(paned.upcast_ref())
                - paned.start_child().as_ref().map_or(0, measure)
                - paned.end_child().as_ref().map_or(0, measure))
            .max(0),
        )
    }

    pub fn min_width(&self) -> f64 {
        let count = self.panes.borrow().len() as f64;
        MIN_NOTE_PANE_WIDTH * count + (count - 1.0) * self.handle_width()
    }

    pub fn capacity(&self, width: f64) -> usize {
        let handle = self.handle_width();
        ((width + handle) / (MIN_NOTE_PANE_WIDTH + handle)).floor() as usize
    }

    pub fn show_drop_zones(&self, visible: bool) {
        for pane in self.panes.borrow().iter() {
            pane.edge_target.set_visible(visible);
            if !visible {
                pane.edge.set_visible(false);
            }
        }
    }

    fn allocate_pane(&self, weight: f64) -> Rc<CenterPane> {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        Rc::new(CenterPane::new(PaneId(id), false, weight))
    }

    fn mount(&self, window: &Rc<WindowInner>) {
        if let Some(child) = self.root.first_child() {
            self.root.remove(&child);
        }
        for splitter in self.splitters.take() {
            splitter.set_start_child(gtk4::Widget::NONE);
            splitter.set_end_child(gtk4::Widget::NONE);
        }
        let panes = self.panes.borrow().clone();
        let mut tail: gtk4::Widget = panes.last().unwrap().root.clone().upcast();
        let mut splitters = Vec::new();
        for index in (0..panes.len() - 1).rev() {
            let splitter = gtk4::Paned::new(gtk4::Orientation::Horizontal);
            splitter.set_shrink_start_child(false);
            splitter.set_shrink_end_child(false);
            splitter.set_start_child(Some(&panes[index].root));
            splitter.set_end_child(Some(&tail));
            Self::bind_position(&splitter, panes[index..].to_vec(), window);
            tail = splitter.clone().upcast();
            splitters.push(splitter);
        }
        self.root.append(&tail);
        *self.splitters.borrow_mut() = splitters;
    }

    fn bind_position(splitter: &gtk4::Paned, panes: Vec<Rc<CenterPane>>, window: &Rc<WindowInner>) {
        let last_limits = Cell::new((-1, -1));
        let weak = Rc::downgrade(window);
        let sync = Rc::new(move |splitter: &gtk4::Paned| {
            let (min, max) = (splitter.min_position(), splitter.max_position());
            if max < min || min <= 0 {
                return;
            }
            let trailing_minimum = splitter.end_child().map_or(0, |child| {
                child.measure(gtk4::Orientation::Horizontal, -1).0
            });
            let handle = splitter.width() - max - trailing_minimum;
            let usable =
                f64::from((splitter.width() - handle.max(0) * (panes.len() as i32 - 1)).max(1));
            let sum: f64 = panes.iter().map(|pane| pane.weight.get()).sum();
            let first = panes[0].weight.get();
            let expected = ((usable * first / sum).round() as i32).clamp(min, max);
            if last_limits.replace((min, max)) != (min, max) {
                splitter.set_position(expected);
            } else if max > min && splitter.position() != expected {
                let ratio = (f64::from(splitter.position()) / usable).clamp(0.01, 0.99);
                let remaining_scale = (sum - sum * ratio) / (sum - first);
                panes[0].weight.set(sum * ratio);
                for pane in &panes[1..] {
                    pane.weight.set(pane.weight.get() * remaining_scale);
                }
                if let Some(window) = weak.upgrade() {
                    window.schedule_split_session_persist();
                }
            }
        });
        let resize = sync.clone();
        splitter.connect_max_position_notify(move |splitter| resize(splitter));
        splitter.connect_position_notify(move |splitter| sync(splitter));
    }
}

fn reset_tab_drag_gestures(widget: &gtk4::Widget) {
    if widget.css_name() == "tabbox" {
        let controllers = widget.observe_controllers();
        for index in 0..controllers.n_items() {
            if let Some(gesture) = controllers.item(index).and_downcast::<gtk4::GestureDrag>() {
                gesture.reset();
            }
        }
        return;
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        reset_tab_drag_gestures(&widget);
    }
}

impl WindowInner {
    pub(crate) fn focused_view(&self) -> adw::TabView {
        self.center_splits.focused().view.clone()
    }

    pub(crate) fn note_pages(&self) -> Vec<adw::TabPage> {
        self.center_splits
            .panes
            .borrow()
            .iter()
            .flat_map(|pane| (0..pane.view.n_pages()).map(|index| pane.view.nth_page(index)))
            .collect()
    }

    pub(crate) fn note_page_count(&self) -> i32 {
        self.center_splits
            .panes
            .borrow()
            .iter()
            .map(|pane| pane.view.n_pages())
            .sum()
    }

    pub(super) fn pane_of_page(&self, page: &adw::TabPage) -> Option<Rc<CenterPane>> {
        self.center_splits
            .panes
            .borrow()
            .iter()
            .find(|pane| (0..pane.view.n_pages()).any(|index| pane.view.nth_page(index) == *page))
            .cloned()
    }

    pub(crate) fn select_note_page(self: &Rc<Self>, page: &adw::TabPage) {
        if let Some(pane) = self.pane_of_page(page) {
            self.center_splits.focused_pane.set(pane.id);
            pane.view.set_selected_page(page);
            self.sync_split_focus();
        }
    }

    pub(crate) fn close_note_page(&self, page: &adw::TabPage) {
        if let Some(pane) = self.pane_of_page(page) {
            pane.view.close_page(page);
        }
    }

    pub(super) fn sync_split_focus(self: &Rc<Self>) {
        let host = &self.center_splits;
        let panes = host.panes.borrow();
        for pane in panes.iter() {
            let multi = panes.len() > 1;
            let focused = pane.id == host.focused_pane.get();
            for (class, enabled) in [("multi-pane", multi), ("focused", focused && multi)] {
                if enabled {
                    pane.root.add_css_class(class);
                } else {
                    pane.root.remove_css_class(class);
                }
            }
        }
        drop(panes);
        self.sync_active_tab_ui();
        self.check_active_tab_width_alignment();
        self.sync_tab_actions_enabled();
        self.refresh_tab_overview();
        self.persist_window_session();
    }

    pub(crate) fn focus_note_pane(self: &Rc<Self>, id: PaneId) {
        if self.state.borrow().disposing || self.center_splits.pane(id).is_none() {
            return;
        }
        if self.center_splits.focused_pane.replace(id) != id {
            self.sync_split_focus();
        }
    }

    pub(super) fn focus_visible_note(self: &Rc<Self>, path: &str) -> bool {
        let details = self
            .state
            .borrow()
            .tabs
            .get(path)
            .map(|tab| (tab.pane_id, tab.page.clone()));
        let Some((id, page)) = details else {
            return false;
        };
        if self
            .center_splits
            .pane(id)
            .and_then(|pane| pane.view.selected_page())
            .as_ref()
            != Some(&page)
        {
            return false;
        }
        self.focus_note_pane(id);
        true
    }

    pub(super) fn focus_entered_other_pane(&self, path: &str, focus: &gtk4::Widget) -> bool {
        let Some(id) = self.state.borrow().tabs.get(path).map(|tab| tab.tab_id) else {
            return false;
        };
        let Some(owner) = self.state.borrow().tabs.get(path).map(|tab| tab.pane_id) else {
            return false;
        };
        self.visible_tab_ids().contains(&id)
            && self.center_splits.panes.borrow().iter().any(|pane| {
                pane.id != owner
                    && focus.is_ancestor(&pane.root)
                    && !self.is_window_chrome_control(focus)
            })
    }

    pub(super) fn restore_note_pane_focus(&self, id: PaneId) {
        let Some(pane) = self.center_splits.pane(id) else {
            return;
        };
        let Some(page) = pane.view.selected_page() else {
            return;
        };
        page.child().child_focus(gtk4::DirectionType::TabForward);
    }

    pub(super) fn insert_note_pane(self: &Rc<Self>, index: usize, weight: f64) -> Rc<CenterPane> {
        let pane = self.center_splits.allocate_pane(weight);
        self.center_splits
            .panes
            .borrow_mut()
            .insert(index, pane.clone());
        self.bind_note_pane(&pane);
        self.center_splits.mount(self);
        self.sync_note_sidebar_budget();
        self.sync_chrome_slots();
        self.sync_topbars_revealed();
        pane
    }

    pub(super) fn remove_empty_note_pane(self: &Rc<Self>, id: PaneId) {
        let mut panes = self.center_splits.panes.borrow_mut();
        if panes.len() <= 1 {
            return;
        }
        let Some(index) = panes
            .iter()
            .position(|pane| pane.id == id && pane.view.n_pages() == 0)
        else {
            return;
        };
        panes.remove(index);
        if self.center_splits.focused_pane.get() == id {
            self.center_splits
                .focused_pane
                .set(panes[index.min(panes.len() - 1)].id);
        }
        drop(panes);
        self.center_splits.mount(self);
        self.sync_note_sidebar_budget();
        self.sync_chrome_slots();
    }

    pub(super) fn capture_note_splits(&self) -> Option<crate::services::ui_prefs::SavedNoteSplits> {
        use crate::services::ui_prefs::{SavedNotePane, SavedNoteSplits};
        let host = &self.center_splits;
        let panes = host.panes.borrow();
        if panes.len() <= 1 || !host.transferring_pages.borrow().is_empty() {
            return None;
        }
        let st = self.state.borrow();
        let by_page: std::collections::HashMap<_, _> =
            st.tabs.values().map(|tab| (&tab.page, &tab.path)).collect();
        let sum: f64 = panes.iter().map(|pane| pane.weight.get()).sum();
        Some(SavedNoteSplits {
            focused: panes
                .iter()
                .position(|pane| pane.id == host.focused_pane.get())?,
            panes: panes
                .iter()
                .map(|pane| {
                    let paths = (0..pane.view.n_pages())
                        .filter_map(|index| {
                            by_page
                                .get(&pane.view.nth_page(index))
                                .map(|path| (*path).clone())
                        })
                        .collect();
                    let selected = pane
                        .view
                        .selected_page()
                        .and_then(|page| by_page.get(&page).map(|path| (*path).clone()));
                    SavedNotePane {
                        tabs: paths,
                        selected,
                        weight: pane.weight.get() / sum,
                    }
                })
                .collect(),
        })
    }

    pub(super) fn restore_note_splits(
        self: &Rc<Self>,
        restored: &super::state::RestoredTabsOverride,
    ) -> bool {
        let settings = {
            let st = self.state.borrow();
            st.services.clone().zip(st.vault_root())
        };
        let Some((services, vault)) = settings else {
            return false;
        };
        let Some(layout) = crate::services::ui_prefs::load_note_splits(
            &services.core,
            std::path::Path::new(&vault),
        ) else {
            return false;
        };
        if self.note_page_count() != 0
            || !layout.matches_session(&restored.tabs)
            || layout.panes[layout.focused].selected != restored.selected
        {
            return false;
        }
        let mut focus = self.center_splits.focused_pane.get();
        for (index, saved) in layout.panes.into_iter().enumerate() {
            let pane = if index == 0 {
                let pane = self.center_splits.focused();
                pane.weight.set(saved.weight);
                pane
            } else {
                self.insert_note_pane(index, saved.weight)
            };
            self.center_splits.focused_pane.set(pane.id);
            for path in saved.tabs {
                self.open_note_at(&path, None);
            }
            if let Some(path) = saved.selected {
                self.open_note_at(&path, None);
            }
            if index == layout.focused {
                focus = pane.id;
            }
        }
        self.center_splits.focused_pane.set(focus);
        self.sync_split_focus();
        true
    }

    pub(super) fn split_limit_reached(&self) -> bool {
        let width = self.center_splits.root.width();
        self.center_splits.capacity(f64::from(width)) <= self.center_splits.panes.borrow().len()
    }

    pub(crate) fn split_note_page(self: &Rc<Self>, page: &adw::TabPage, after: PaneId) {
        let Some(source) = self.pane_of_page(page) else {
            return;
        };
        if self.is_standalone()
            || self.split_limit_reached()
            || source.view.n_pages() <= 1
            || !self.can_transfer_note_page(page)
        {
            return;
        }
        let (index, weight) = {
            let panes = self.center_splits.panes.borrow();
            let Some(index) = panes.iter().position(|pane| pane.id == after) else {
                return;
            };
            let weight =
                panes.iter().map(|pane| pane.weight.get()).sum::<f64>() / panes.len() as f64;
            (index + 1, weight)
        };
        let target = self.insert_note_pane(index, weight);
        self.move_note_page(page, target.id);
    }

    pub(super) fn can_open_note_in_new_split(&self, path: &str) -> bool {
        let pane = self
            .state
            .borrow()
            .tabs
            .get(path)
            .and_then(|tab| self.center_splits.pane(tab.pane_id));
        pane.is_some_and(|pane| pane.view.n_pages() == 1) || !self.split_limit_reached()
    }

    pub(super) fn open_note_in_new_split(self: &Rc<Self>, path: &str) {
        if self.is_standalone()
            || self.state.borrow().close_gate_blocks_new_tabs
            || self.state.borrow().is_path_frozen_for_file_op(path)
            || !self.can_open_note_in_new_split(path)
        {
            return;
        }
        let page = self
            .state
            .borrow()
            .tabs
            .get(path)
            .map(|tab| tab.page.clone());
        let last = self.center_splits.panes.borrow().last().unwrap().clone();
        if let Some(page) = page {
            if self
                .pane_of_page(&page)
                .is_some_and(|pane| pane.view.n_pages() == 1)
            {
                self.select_note_page(&page);
            } else {
                self.split_note_page(&page, last.id);
            }
        } else if self.note_page_count() == 0 {
            self.open_note_at(path, None);
        } else {
            let count = self.center_splits.panes.borrow().len();
            let pane = self.insert_note_pane(count, last.weight.get());
            let previous = self.center_splits.focused_pane.replace(pane.id);
            self.open_note_at(path, None);
            if pane.view.n_pages() == 0 {
                self.center_splits.focused_pane.set(previous);
                self.remove_empty_note_pane(pane.id);
            }
            self.sync_split_focus();
        }
    }

    fn can_transfer_note_page(&self, page: &adw::TabPage) -> bool {
        let st = self.state.borrow();
        !st.disposing
            && !st.close_gate_blocks_new_tabs
            && st
                .tabs
                .values()
                .find(|tab| tab.page == *page)
                .is_some_and(|tab| {
                    let edit = tab.edit_state.borrow();
                    !edit.close_inflight && !edit.file_op_locked
                })
    }

    pub(super) fn move_note_page(self: &Rc<Self>, page: &adw::TabPage, target: PaneId) {
        let Some(source) = self.pane_of_page(page) else {
            return;
        };
        let Some(target) = self.center_splits.pane(target) else {
            return;
        };
        if source.id == target.id || !self.can_transfer_note_page(page) {
            return;
        }
        self.center_splits
            .transferring_pages
            .borrow_mut()
            .insert(page.clone(), source.view.page_position(page));
        source
            .view
            .transfer_page(page, &target.view, target.view.n_pages());
        self.center_splits
            .transferring_pages
            .borrow_mut()
            .remove(page);
        self.center_splits.show_drop_zones(false);
        self.complete_note_transfer(page, source.id, target.id);
    }

    fn complete_note_transfer(
        self: &Rc<Self>,
        page: &adw::TabPage,
        source: PaneId,
        target: PaneId,
    ) {
        if let Some(tab) = self
            .state
            .borrow_mut()
            .tabs
            .values_mut()
            .find(|tab| tab.page == *page)
        {
            tab.pane_id = target;
        }
        self.center_splits.focused_pane.set(target);
        self.remove_empty_note_pane(source);
        self.sync_split_focus();
    }

    pub(super) fn install_pane_interactions(self: &Rc<Self>, pane: &Rc<CenterPane>) {
        let id = pane.id;
        let click = gtk4::GestureClick::new();
        click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |gesture, _, x, y| {
            if let Some(win) = weak.upgrade() {
                let target = gesture
                    .widget()
                    .and_then(|widget| widget.pick(x, y, gtk4::PickFlags::DEFAULT));
                if !target
                    .as_ref()
                    .is_some_and(|widget| win.is_window_chrome_control(widget))
                {
                    win.focus_note_pane(id);
                }
            }
        });
        pane.root.add_controller(click);
        let focus = gtk4::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        focus.connect_enter(move |_| {
            if let Some(win) = weak.upgrade() {
                win.focus_note_pane(id);
            }
        });
        pane.view.add_controller(focus);

        let weak = Rc::downgrade(self);
        pane.view.connect_create_window(|view| Some(view.clone()));
        pane.view.connect_page_attached(move |_, page, _| {
            let Some(win) = weak.upgrade() else { return };
            if !win
                .center_splits
                .transferring_pages
                .borrow()
                .contains_key(page)
            {
                return;
            }
            let page = page.clone();
            let weak = Rc::downgrade(&win);
            glib::idle_add_local_once(move || {
                let Some(win) = weak.upgrade() else { return };
                let original = win
                    .center_splits
                    .transferring_pages
                    .borrow_mut()
                    .remove(&page);
                let Some(original) = original else { return };
                win.center_splits.show_drop_zones(false);
                win.center_splits.last_drag_source.reset();
                let source = win
                    .state
                    .borrow()
                    .tabs
                    .values()
                    .find(|tab| tab.page == page)
                    .map(|tab| tab.pane_id);
                let Some(source) = source else { return };
                let drop = win
                    .center_splits
                    .pending_drop
                    .take()
                    .filter(|(item, _)| *item == page);
                match drop.map(|(_, destination)| destination) {
                    Some(TabDrop::SplitAfter(after)) => win.split_note_page(&page, after),
                    Some(TabDrop::Move(destination)) => win.move_note_page(&page, destination),
                    None => {
                        if source == id
                            && let Some(pane) = win.center_splits.pane(id)
                            && original < pane.view.n_pages()
                            && pane.view.page_position(&page) != original
                        {
                            pane.view.reorder_page(&page, original);
                        }
                        win.complete_note_transfer(&page, source, id);
                    }
                }
            });
        });
        if !self.is_standalone() {
            self.install_split_drop(pane);
            self.install_pane_drop(&pane.tabs, pane.id);
            self.install_pane_drop(&pane.view, pane.id);
        }
    }

    fn is_window_chrome_control(&self, widget: &gtk4::Widget) -> bool {
        [
            self.chrome.left_chrome_slot.upcast_ref::<gtk4::Widget>(),
            self.chrome.right_chrome_slot.upcast_ref(),
            self.source_mode_toggle.upcast_ref(),
            self.mode_toggle_btn.upcast_ref(),
        ]
        .into_iter()
        .any(|control| widget == control || widget.is_ancestor(control))
    }

    fn can_drop_to_split(&self, page: &adw::TabPage) -> bool {
        if !self
            .center_splits
            .transferring_pages
            .borrow()
            .contains_key(page)
            || self.split_limit_reached()
            || !self.can_transfer_note_page(page)
        {
            return false;
        }
        self.state
            .borrow()
            .tabs
            .values()
            .find(|tab| tab.page == *page)
            .and_then(|tab| self.center_splits.pane(tab.pane_id))
            .is_some_and(|pane| pane.view.n_pages() >= 1)
    }

    pub(super) fn install_last_page_drag(self: &Rc<Self>) {
        // Adwaita starts its own drag only when the source has multiple tabs.
        let weak = Rc::downgrade(self);
        let drag = &self.center_splits.last_drag_source;
        drag.set_actions(gdk::DragAction::MOVE);
        drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
        drag.connect_prepare(move |source, x, y| {
            let win = weak.upgrade()?;
            let widget = source.widget()?.pick(x, y, gtk4::PickFlags::DEFAULT)?;
            let mut ancestor = Some(widget);
            let mut has_tab = false;
            while let Some(widget) = ancestor {
                if widget.is::<gtk4::Button>() {
                    return None;
                }
                has_tab |= widget.css_name() == "tab";
                if has_tab && let Some(bar) = widget.downcast_ref::<adw::TabBar>() {
                    let pane = win
                        .center_splits
                        .panes
                        .borrow()
                        .iter()
                        .find(|pane| pane.tabs == *bar)
                        .cloned()?;
                    if pane.view.n_pages() != 1 || win.center_splits.panes.borrow().len() <= 1 {
                        return None;
                    }
                    let page = pane
                        .view
                        .selected_page()
                        .filter(|page| win.can_transfer_note_page(page))?;
                    win.center_splits.last_page_drag.replace(Some(page.clone()));
                    return Some(gdk::ContentProvider::for_value(&page.to_value()));
                }
                ancestor = widget.parent();
            }
            None
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_begin(move |_, _| {
            if let Some(win) = weak.upgrade() {
                let page = win.center_splits.last_page_drag.borrow().clone();
                if let Some(pane) = page.and_then(|page| win.pane_of_page(&page)) {
                    reset_tab_drag_gestures(pane.tabs.upcast_ref());
                }
            }
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_end(move |_, _, _| {
            if let Some(win) = weak.upgrade() {
                let page = win.center_splits.last_page_drag.take();
                let drop = win
                    .center_splits
                    .pending_drop
                    .take()
                    .filter(|(dropped, _)| Some(dropped) == page.as_ref());
                if let Some((page, TabDrop::Move(id))) = drop {
                    let weak = Rc::downgrade(&win);
                    glib::idle_add_local_once(move || {
                        if let Some(win) = weak.upgrade() {
                            win.move_note_page(&page, id);
                        }
                    });
                }
            }
        });
        self.window.add_controller(drag.clone());
    }

    fn install_pane_drop(self: &Rc<Self>, widget: &impl IsA<gtk4::Widget>, id: PaneId) {
        let target = gtk4::DropTarget::new(adw::TabPage::static_type(), gdk::DragAction::MOVE);
        target.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        target.connect_drop(move |_, value, _, _| {
            let (Some(win), Ok(page)) = (weak.upgrade(), value.get::<adw::TabPage>()) else {
                return false;
            };
            let host = &win.center_splits;
            let local_drag = host.last_page_drag.borrow().as_ref() == Some(&page)
                || host.transferring_pages.borrow().contains_key(&page);
            if local_drag && win.can_transfer_note_page(&page) {
                host.pending_drop.replace(Some((page, TabDrop::Move(id))));
            }
            // Complete the move after Adwaita reattaches its detached page. A tab
            // from another window has no local move pending and stays at its source.
            true
        });
        widget.add_controller(target);
    }

    fn install_split_drop(self: &Rc<Self>, pane: &Rc<CenterPane>) {
        let target = gtk4::DropTarget::new(adw::TabPage::static_type(), gdk::DragAction::MOVE);
        target.set_preload(true);
        let weak = Rc::downgrade(self);
        let weak_pane = Rc::downgrade(pane);
        let motion = Rc::new(move |target: &gtk4::DropTarget, _, _| {
            let (Some(win), Some(pane)) = (weak.upgrade(), weak_pane.upgrade()) else {
                return gdk::DragAction::empty();
            };
            let ready = target
                .value()
                .and_then(|value| value.get::<adw::TabPage>().ok())
                .is_some_and(|page| win.can_drop_to_split(&page));
            pane.edge.set_visible(ready);
            if ready {
                gdk::DragAction::MOVE
            } else {
                gdk::DragAction::empty()
            }
        });
        let enter = motion.clone();
        target.connect_enter(move |target, x, y| enter(target, x, y));
        target.connect_motion(move |target, x, y| motion(target, x, y));
        let edge = pane.edge.clone();
        target.connect_leave(move |_| edge.set_visible(false));
        let weak = Rc::downgrade(self);
        let weak_pane = Rc::downgrade(pane);
        target.connect_drop(move |_, value, _, _| {
            let (Some(win), Some(pane), Ok(page)) = (
                weak.upgrade(),
                weak_pane.upgrade(),
                value.get::<adw::TabPage>(),
            ) else {
                return false;
            };
            pane.edge.set_visible(false);
            if !win.can_drop_to_split(&page) {
                return false;
            }
            // Split only after Adwaita reattaches the page to the source view.
            win.center_splits
                .pending_drop
                .replace(Some((page, TabDrop::SplitAfter(pane.id))));
            true
        });
        pane.edge_target.add_controller(target);
    }
}
