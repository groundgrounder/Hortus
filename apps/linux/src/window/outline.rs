// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 大纲渲染、正文双向锚点滚动，以及图表专注覆盖层与矢量导出入口。

use crate::core::model::HeadingItem;
use crate::core::utf16_offset_to_char_offset;
use crate::files::operations::short_error;
use crate::knowledge::clear_box;
use crate::reading::{FocusCallbacks, FocusRequest};
use crate::render::diagram::{
    DiagramExportKind, DiagramExportMeta, default_export_filename, export_diagram_to_file,
};
use crate::window::reading_layout::ReadingScrollTarget;
use crate::window::shell::WindowInner;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// 计算当前视口 UTF-16 偏移对应的大纲高亮索引：取最后一个 `start <= current_utf16` 的标题；
/// 若位于首个标题之前（如 frontmatter 顶部）则默认高亮第 `0` 项。
pub fn active_heading_index(headings: &[HeadingItem], current_utf16: u64) -> Option<usize> {
    if headings.is_empty() {
        return None;
    }
    headings
        .iter()
        .rposition(|h| h.start <= current_utf16)
        .or(Some(0))
}

fn tab_current_utf16(tab: &crate::window::state::OpenNoteTab) -> u64 {
    if !tab.editing && !tab.source_mode {
        tab.reading
            .as_ref()
            .map(crate::reading::ReadingSurfaceHandle::current_source_utf16)
            .unwrap_or(0)
    } else {
        let scroll_val = tab.edit_scrolled.vadjustment().value();
        if scroll_val <= 1.0 {
            return 0;
        }
        let Ok(edit) = tab.edit_state.try_borrow() else {
            return 0;
        };
        let by = if tab.edit_view.height() > 0 {
            tab.edit_view
                .window_to_buffer_coords(gtk4::TextWindowType::Widget, 0, 4)
                .1
        } else {
            (scroll_val - f64::from(tab.edit_view.top_margin())).max(0.0) as i32
        };
        let (iter, _) = tab.edit_view.line_at_y(by.max(0));
        let char_off = iter.offset().max(0) as usize;
        edit.text
            .chars()
            .take(char_off)
            .map(|c| c.len_utf16() as u64)
            .sum()
    }
}

impl WindowInner {
    pub fn render_outline_empty(&self, message: &str) {
        {
            let mut st = self.state.borrow_mut();
            st.outline_items.clear();
            st.active_outline_index = None;
        }
        clear_box(&self.outline_box);
        let lbl = gtk4::Label::new(Some(message));
        lbl.add_css_class("dim-label");
        lbl.add_css_class("caption");
        lbl.set_margin_top(16);
        self.outline_box.append(&lbl);
    }

    pub fn render_outline(self: &Rc<Self>, note_path: &str, headings: &[HeadingItem]) {
        {
            let mut st = self.state.borrow_mut();
            st.outline_items.clear();
            st.active_outline_index = None;
        }
        clear_box(&self.outline_box);
        if headings.is_empty() {
            self.render_outline_empty(crate::i18n::tr(crate::i18n::Key::OutlineEmpty));
            return;
        }
        let mut items = Vec::with_capacity(headings.len());
        for heading in headings {
            let indent = (heading.level.saturating_sub(1) as i32) * 12;
            let lbl = gtk4::Label::new(Some(&heading.title));
            lbl.set_xalign(0.0);
            lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            lbl.set_margin_start(indent);
            lbl.add_css_class("caption");
            match heading.level {
                1 => lbl.add_css_class("hortus-outline-h1"),
                2 => lbl.add_css_class("hortus-outline-h2"),
                _ => lbl.add_css_class("hortus-outline-sub"),
            }

            let btn = gtk4::Button::builder().child(&lbl).build();
            btn.add_css_class("flat");
            btn.add_css_class("hortus-outline-btn");

            let weak = Rc::downgrade(self);
            let path = note_path.to_string();
            let start = heading.start;
            btn.connect_clicked(move |_| {
                if let Some(win) = weak.upgrade() {
                    win.scroll_to_utf16_offset(&path, start);
                    win.sync_outline_highlight_for_offset(&path, start);
                }
            });
            self.outline_box.append(&btn);
            items.push((heading.start, btn));
        }
        self.state.borrow_mut().outline_items = items;
        self.sync_active_outline_highlight();
    }

    fn apply_active_outline_index(&self, target: Option<usize>) {
        let (prev_btn, next_btn) = {
            let Ok(mut st) = self.state.try_borrow_mut() else {
                return;
            };
            let clamped = target.filter(|&i| i < st.outline_items.len());
            if st.active_outline_index == clamped {
                return;
            }
            let prev = st
                .active_outline_index
                .and_then(|i| st.outline_items.get(i).map(|(_, b)| b.clone()));
            let next = clamped.and_then(|i| st.outline_items.get(i).map(|(_, b)| b.clone()));
            st.active_outline_index = clamped;
            (prev, next)
        };
        if let Some(btn) = prev_btn {
            btn.remove_css_class("hortus-outline-active");
        }
        if let Some(btn) = next_btn {
            btn.add_css_class("hortus-outline-active");
        }
    }

    pub fn schedule_outline_highlight_sync(self: &Rc<Self>) {
        if self.outline_sync_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(win) = weak.upgrade() else {
                return;
            };
            win.outline_sync_pending.set(false);
            win.sync_active_outline_highlight();
        });
    }

    pub fn sync_active_outline_highlight(&self) {
        let Some(path) = self.active_tab_path() else {
            return;
        };
        let target = {
            let Ok(st) = self.state.try_borrow() else {
                return;
            };
            if st.disposing || st.outline_items.is_empty() {
                return;
            }
            let Some(tab) = st.tabs.get(&path) else {
                return;
            };
            let current_utf16 = tab_current_utf16(tab);
            active_heading_index(&tab.headings, current_utf16)
        };
        self.apply_active_outline_index(target);
    }

    pub fn sync_outline_highlight_for_offset(&self, note_path: &str, current_utf16: u64) {
        if self.active_tab_path().as_deref() != Some(note_path) {
            return;
        }
        let target = {
            let Ok(st) = self.state.try_borrow() else {
                return;
            };
            if st.disposing || st.outline_items.is_empty() {
                return;
            }
            let Some(tab) = st.tabs.get(note_path) else {
                return;
            };
            active_heading_index(&tab.headings, current_utf16)
        };
        self.apply_active_outline_index(target);
    }

    pub fn scroll_to_heading_title(&self, note_path: &str, heading_title: &str) {
        let target = {
            let st = self.state.borrow();
            st.tabs.get(note_path).and_then(|t| {
                t.headings
                    .iter()
                    .find(|h| h.title.eq_ignore_ascii_case(heading_title))
                    .map(|h| h.start)
            })
        };
        if let Some(start) = target {
            self.scroll_to_utf16_offset(note_path, start);
        }
    }

    pub fn scroll_to_utf16_offset(&self, note_path: &str, start_utf16: u64) {
        use crate::window::mode_anchor::{EditAnchorMeasure, ModeSwitchAnchor};

        let (editing, reading, view, buffer, scrolled, host, blocks, guard, char_off) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(note_path) else {
                return;
            };
            (
                tab.editing || tab.source_mode,
                tab.reading.clone(),
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.edit_scrolled.clone(),
                tab.edit_host.clone(),
                tab.live_preview_blocks.clone(),
                Rc::clone(&tab.mode_anchor),
                utf16_offset_to_char_offset(&tab.edit_state.borrow().text, start_utf16 as usize),
            )
        };
        if !editing && let Some(reading) = reading {
            reading.scroll_to_source_utf16(start_utf16);
            return;
        }
        guard.cancel();
        let mark = buffer.create_mark(None, &buffer.iter_at_offset(char_off as i32), false);
        blocks.commit_and_close_inline_editors(false);
        let iter = buffer.iter_at_mark(&mark);
        buffer.delete_mark(&mark);
        buffer.place_cursor(&iter);
        guard.follow(
            &view,
            &scrolled,
            &host,
            &blocks,
            iter.offset() as usize,
            ModeSwitchAnchor {
                source_utf16: start_utf16,
                viewport_offset_y: 12.0,
            },
            EditAnchorMeasure::LineTop,
        );
    }

    pub fn open_focus_mode(self: &Rc<Self>, note_path: &str, ordinal: u32) {
        let fields = {
            let st = self.state.borrow();
            st.tabs.get(note_path).map(|tab| {
                let diag = tab
                    .prepared_diagrams
                    .iter()
                    .find(|d| d.ordinal == ordinal && d.scene.is_some())
                    .cloned()
                    .or_else(|| {
                        tab.prepared_diagrams
                            .iter()
                            .find(|d| d.scene.is_some())
                            .cloned()
                    });
                let root = if !tab.vault_root.is_empty() {
                    Some(tab.vault_root.clone())
                } else {
                    st.vault_root()
                };
                let src = if tab.editing {
                    tab.edit_state.borrow().text.clone()
                } else {
                    tab.text.clone()
                };
                (st.services.clone(), root, src, tab.is_mmd(), diag)
            })
        };
        let Some((services_slot, vault_slot, source, mmd, diagram)) = fields else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastOpenDiagramNoteFirst));
            return;
        };
        let (Some(services), Some(vault_root), Some(diagram)) =
            (services_slot, vault_slot, diagram)
        else {
            self.show_toast(crate::i18n::tr(crate::i18n::Key::ToastNoMermaidDiagram));
            return;
        };
        let Some(scene) = diagram.scene else { return };
        let req = FocusRequest {
            vault_root,
            note_path: note_path.to_string(),
            ordinal: diagram.ordinal,
            source,
            mmd,
            collapsed: diagram.collapsed,
            scene,
            core: Arc::clone(&services.core),
            engine: Arc::clone(&services.diagram_engine),
            persist_state: !self.is_standalone(),
        };
        let weak_collapse = Rc::downgrade(self);
        let weak_link = Rc::downgrade(self);
        let weak_source = Rc::downgrade(self);
        let weak_export = Rc::downgrade(self);
        let weak_exit = Rc::downgrade(self);
        let return_pane = self.center_splits.focused_pane.get();
        let rel_collapse = note_path.to_string();
        let rel_link = note_path.to_string();
        let rel_source = note_path.to_string();
        self.focus.open(
            req,
            FocusCallbacks {
                on_collapse_changed: Rc::new(move |ordinal, collapsed, new_scene| {
                    if let Some(win) = weak_collapse.upgrade()
                        && let Some(tab) = win.state.borrow_mut().tabs.get_mut(&rel_collapse)
                        && let Some(item) = tab
                            .prepared_diagrams
                            .iter_mut()
                            .find(|d| d.ordinal == ordinal)
                    {
                        item.collapsed = collapsed;
                        item.previous = new_scene.previous.clone();
                        item.scene = Some(new_scene);
                    }
                }),
                on_open_link: Rc::new(move |target, heading| {
                    if let Some(win) = weak_link.upgrade() {
                        win.send_command(crate::window::commands::WindowCommand::ResolveWikilink {
                            source_note: rel_link.clone(),
                            raw_target: target,
                            heading,
                        });
                    }
                }),
                on_source: Some(Rc::new(move |first, last| {
                    if let Some(win) = weak_source.upgrade()
                        && win.focus_visible_note(&rel_source)
                    {
                        win.navigate_note(
                            &rel_source,
                            super::state::NoteNavTarget::SourceLine {
                                start_line: first,
                                end_line: Some(last),
                                column: None,
                                enter_edit: true,
                            },
                        );
                    }
                })),
                on_export: Rc::new(move |kind, meta| {
                    if let Some(win) = weak_export.upgrade() {
                        win.prompt_and_export_diagram(kind, meta);
                    }
                }),
                on_exit: Rc::new(move || {
                    if let Some(win) = weak_exit.upgrade() {
                        win.restore_note_pane_focus(return_pane);
                    }
                }),
            },
        );
    }

    pub fn prompt_and_export_diagram(
        self: &Rc<Self>,
        kind: DiagramExportKind,
        meta: DiagramExportMeta,
    ) {
        let dialog = gtk4::FileDialog::builder()
            .title(match kind {
                DiagramExportKind::Svg => crate::i18n::tr(crate::i18n::Key::ExportTitleSvg),
                DiagramExportKind::Png => crate::i18n::tr(crate::i18n::Key::ExportTitlePng),
                DiagramExportKind::Pdf => crate::i18n::tr(crate::i18n::Key::ExportTitlePdf),
            })
            .initial_name(default_export_filename(&meta.note_path, meta.ordinal, kind))
            .modal(true)
            .build();
        let weak = Rc::downgrade(self);
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |res| {
            let Ok(file) = res else { return };
            let Some(out_path) = file.path() else { return };
            let weak_done = weak.clone();
            export_diagram_to_file(meta, kind, out_path, move |res| match res {
                Ok(saved_path) => {
                    let name = saved_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("diagram");
                    if let Some(win) = weak_done.upgrade() {
                        win.show_toast(&crate::i18n::fmt1(crate::i18n::Key::ToastExported, name));
                    }
                }
                Err(err) => {
                    if let Some(win) = weak_done.upgrade() {
                        win.show_toast(&short_error(
                            crate::i18n::tr(crate::i18n::Key::ErrExportFailed),
                            &err,
                        ));
                    }
                }
            });
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn schedule_reading_scroll_restore(
    weak_win: std::rc::Weak<WindowInner>,
    tab_id: u64,
    vault_open_gen: u64,
    surface_id: u64,
    target: ReadingScrollTarget,
    expected_token: u64,
    last_upper: f64,
    stable_ticks: u8,
    attempts_left: u8,
) {
    glib::idle_add_local_once(move || {
        let Some(win) = weak_win.upgrade() else {
            return;
        };
        let reading = {
            let st = win.state.borrow();
            st.tab_by_identity(tab_id, vault_open_gen, None)
                .filter(|tab| !tab.editing && !tab.source_mode)
                .and_then(|tab| tab.reading.clone())
        };
        let Some(reading) = reading else {
            return;
        };
        if reading.surface_id() != surface_id || reading.scroll_token() != expected_token {
            return;
        }
        let adj = reading.scrolled.vadjustment();
        let cur_upper = adj.upper();
        let unsettled_height = reading.content_box.height() <= 0 || cur_upper <= 0.0;
        let next_stable = if !unsettled_height && (cur_upper - last_upper).abs() <= 1.0 {
            stable_ticks.saturating_add(1)
        } else {
            0
        };
        if (unsettled_height || next_stable < 2) && attempts_left > 0 {
            glib::timeout_add_local_once(Duration::from_millis(24), move || {
                schedule_reading_scroll_restore(
                    weak_win,
                    tab_id,
                    vault_open_gen,
                    surface_id,
                    target,
                    expected_token,
                    cur_upper,
                    next_stable,
                    attempts_left - 1,
                );
            });
            return;
        }
        match target {
            ReadingScrollTarget::Fraction(fraction) => reading.scroll_fraction(fraction),
            ReadingScrollTarget::Anchor(anchor) => reading.scroll_to_anchor(anchor),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heading(level: u8, title: &str, start: u64) -> HeadingItem {
        HeadingItem {
            level,
            title: title.to_string(),
            start,
        }
    }

    #[test]
    fn active_heading_index_handles_empty_frontmatter_middle_and_end() {
        assert_eq!(active_heading_index(&[], 0), None);
        assert_eq!(active_heading_index(&[], 500), None);

        let headings = vec![
            heading(1, "Title", 42),
            heading(2, "Overview", 120),
            heading(2, "Details", 360),
            heading(3, "Notes", 600),
        ];

        // 位于 frontmatter 顶部（首个标题之前）时默认高亮第 0 项。
        assert_eq!(active_heading_index(&headings, 0), Some(0));
        assert_eq!(active_heading_index(&headings, 41), Some(0));

        // 恰好落在标题起点及跨多标题区间。
        assert_eq!(active_heading_index(&headings, 42), Some(0));
        assert_eq!(active_heading_index(&headings, 119), Some(0));
        assert_eq!(active_heading_index(&headings, 120), Some(1));
        assert_eq!(active_heading_index(&headings, 359), Some(1));
        assert_eq!(active_heading_index(&headings, 360), Some(2));
        assert_eq!(active_heading_index(&headings, 599), Some(2));
        assert_eq!(active_heading_index(&headings, 600), Some(3));

        // 滚至文末时高亮最后一项。
        assert_eq!(active_heading_index(&headings, 9999), Some(3));
    }
}
