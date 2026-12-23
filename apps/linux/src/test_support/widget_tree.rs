// Hortus - Linux GTK4 + libadwaita
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use gtk4::prelude::*;

pub fn walk_widgets(root: &gtk4::Widget, visitor: &mut impl FnMut(&gtk4::Widget)) {
    visitor(root);
    let mut child = root.first_child();
    while let Some(c) = child {
        child = c.next_sibling();
        walk_widgets(&c, visitor);
    }
}

pub fn find_descendants_matching(
    root: &gtk4::Widget,
    pred: &impl Fn(&gtk4::Widget) -> bool,
    out: &mut Vec<gtk4::Widget>,
) {
    walk_widgets(root, &mut |widget| {
        if pred(widget) {
            out.push(widget.clone());
        }
    });
}

pub fn collect_label_texts(root: &gtk4::Widget, out: &mut Vec<String>) {
    walk_widgets(root, &mut |widget| {
        if let Some(lbl) = widget.downcast_ref::<gtk4::Label>() {
            let text = lbl.text().to_string();
            if !text.trim().is_empty() {
                out.push(text);
            }
        }
    });
}
