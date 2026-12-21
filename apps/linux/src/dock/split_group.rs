// SPDX-License-Identifier: AGPL-3.0-only

use crate::core::PanelRegion;
use crate::i18n::{Key, tr};
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub(crate) const MIN_DOCK_GROUP_HEIGHT: f64 = 96.0;

pub(crate) fn max_groups(height: f64, handle: f64) -> usize {
    ((height + handle) / (MIN_DOCK_GROUP_HEIGHT + handle)).floor() as usize
}

pub(super) struct Group {
    pub id: String,
    pub view: adw::TabView,
    pub weight: Cell<f64>,
    placeholder: gtk4::Button,
    // The shared layout represents all live shells by one optional launcher.
    pub launcher: Cell<Option<(usize, bool)>>,
}

impl Group {
    pub fn new(id: String, region: PanelRegion) -> Rc<Self> {
        let view = adw::TabView::new();
        let placeholder = gtk4::Button::builder()
            .label(tr(Key::DockNewTerminal))
            .action_name("win.dock-new-shell")
            .action_target(&region.id().to_variant())
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .build();
        placeholder.add_css_class("flat");
        placeholder.set_visible(false);
        view.set_vexpand(true);
        view.set_hexpand(true);
        view.remove_shortcuts(adw::TabViewShortcuts::ALL_SHORTCUTS);
        Rc::new(Self {
            id,
            view,
            weight: Cell::new(1.0),
            placeholder,
            launcher: Cell::new(None),
        })
    }

    pub fn pages(&self) -> impl Iterator<Item = adw::TabPage> + '_ {
        (0..self.view.n_pages()).map(|i| self.view.nth_page(i))
    }

    pub fn sync_placeholder(&self) {
        self.placeholder
            .set_visible(self.view.n_pages() == 0 && self.launcher.get().is_some());
    }

    fn frame(&self) -> gtk4::ScrolledWindow {
        // A large panel's natural size must not raise the split threshold.
        self.sync_placeholder();
        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&self.view));
        overlay.add_overlay(&self.placeholder);
        gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::External)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .height_request(MIN_DOCK_GROUP_HEIGHT as i32)
            .vexpand(true)
            .hexpand(true)
            .child(&overlay)
            .build()
    }
}

pub(super) struct SplitStack {
    pub groups: RefCell<Vec<Rc<Group>>>,
    pub root: gtk4::ScrolledWindow,
    chain: gtk4::Box,
    probe: gtk4::Paned,
    mounted: RefCell<Vec<String>>,
}

impl SplitStack {
    pub fn new() -> Self {
        let chain = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        // Keep the minimum even on a much shorter display. The overflow
        // scrolls, without modifying the persisted weights or dropping groups.
        let root = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::External)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .child(&chain)
            .vexpand(true)
            .hexpand(true)
            .build();
        let probe = gtk4::Paned::new(gtk4::Orientation::Vertical);
        probe.set_start_child(Some(&gtk4::Box::new(gtk4::Orientation::Vertical, 0)));
        probe.set_end_child(Some(&gtk4::Box::new(gtk4::Orientation::Vertical, 0)));
        Self {
            groups: RefCell::default(),
            root,
            chain,
            probe,
            mounted: RefCell::default(),
        }
    }

    pub fn handle_height(&self) -> f64 {
        let pane = self.chain.first_child().and_downcast::<gtk4::Paned>();
        let pane = pane.as_ref().unwrap_or(&self.probe);
        let m = |w: &gtk4::Widget| w.measure(gtk4::Orientation::Vertical, -1).0;
        f64::from(
            (m(pane.upcast_ref())
                - m(&pane.start_child().unwrap())
                - m(&pane.end_child().unwrap()))
            .max(0),
        )
    }

    pub fn capacity(&self) -> usize {
        max_groups(f64::from(self.root.height()), self.handle_height())
    }

    pub fn clear(&self) {
        if let Some(old) = self.chain.first_child() {
            self.chain.remove(&old);
            let mut node = old;
            while let Some(pane) = node.downcast_ref::<gtk4::Paned>() {
                Self::detach_frame(pane.start_child().unwrap());
                node = pane.end_child().unwrap();
            }
            Self::detach_frame(node);
        }
        self.mounted.borrow_mut().clear();
    }

    fn detach_frame(node: gtk4::Widget) {
        if let Ok(frame) = node.downcast::<gtk4::ScrolledWindow>() {
            if let Some(overlay) = frame
                .child()
                .and_downcast::<gtk4::Viewport>()
                .and_then(|viewport| viewport.child())
                .and_downcast::<gtk4::Overlay>()
            {
                overlay.set_child(gtk4::Widget::NONE);
                if let Some(placeholder) = overlay.first_child() {
                    overlay.remove_overlay(&placeholder);
                }
            }
            frame.set_child(gtk4::Widget::NONE);
        }
    }

    pub fn mount(&self, changed: Rc<dyn Fn()>) {
        let groups = self.groups.borrow();
        if self
            .mounted
            .borrow()
            .iter()
            .eq(groups.iter().map(|g| &g.id))
        {
            return;
        }
        self.clear();
        let Some(last) = groups.last() else { return };
        let mut tail: gtk4::Widget = last.frame().upcast();
        for i in (0..groups.len() - 1).rev() {
            let pane = gtk4::Paned::new(gtk4::Orientation::Vertical);
            pane.set_shrink_start_child(false);
            pane.set_shrink_end_child(false);
            pane.set_start_child(Some(&groups[i].frame()));
            pane.set_end_child(Some(&tail));
            bind_position(&pane, groups[i..].to_vec(), changed.clone());
            tail = pane.upcast();
        }
        self.chain.append(&tail);
        *self.mounted.borrow_mut() = groups.iter().map(|g| g.id.clone()).collect();
    }
}

fn bind_position(pane: &gtk4::Paned, groups: Vec<Rc<Group>>, changed: Rc<dyn Fn()>) {
    // max-position already excludes the separator and the remaining
    // children's minima, including every nested separator.
    let previous_max = Cell::new(-1);
    let sync = Rc::new(move |pane: &gtk4::Paned| {
        let max = pane.max_position();
        let min = pane.min_position();
        if max < min || min == 0 {
            return;
        }
        let usable = f64::from(max) + MIN_DOCK_GROUP_HEIGHT * (groups.len() - 1) as f64;
        let sum: f64 = groups.iter().map(|g| g.weight.get()).sum();
        let first = groups[0].weight.get();
        let expected = ((usable * first / sum).round() as i32).clamp(min, max);
        let pos = pane.position().clamp(min, max);
        if previous_max.replace(max) != max {
            if pane.position() != expected {
                pane.set_position(expected);
            }
        } else if pos != expected && max > min {
            let new_weight = sum * f64::from(pos) / usable;
            let scale = (sum - new_weight) / (sum - first);
            groups[0].weight.set(new_weight);
            for g in &groups[1..] {
                g.weight.set(g.weight.get() * scale);
            }
            changed();
        }
    });
    let on_resize = sync.clone();
    pane.connect_max_position_notify(move |p| on_resize(p));
    pane.connect_position_notify(move |p| sync(p));
}
