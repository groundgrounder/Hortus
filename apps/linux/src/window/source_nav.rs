// Copyright (C) 2026 groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::commands::WindowCommand;
use super::shell::WindowInner;
use super::state::NoteNavTarget;
use crate::i18n::{Key, fmt1, fmt2, tr};
use gtk4::{gdk, gio, glib, prelude::*};
use hortus_ffi::{
    SourceLinkResolutionInfo, extract_markdown_link_at_utf16, extract_wiki_link_at_utf16,
};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone)]
pub(crate) enum SourceLink {
    Markdown(String),
    Wiki {
        target: String,
        heading: Option<String>,
    },
}

impl SourceLink {
    pub(crate) fn at(text: &str, offset: u64) -> Option<Self> {
        if let Some(wiki) = extract_wiki_link_at_utf16(text.to_owned(), offset) {
            return Some(Self::Wiki {
                target: wiki.target,
                heading: wiki.heading,
            });
        }
        extract_markdown_link_at_utf16(text.to_owned(), offset)
            .map(|link| Self::Markdown(link.destination))
    }
}

fn resolve(
    link: &SourceLink,
    source_note: &str,
    root: Option<String>,
    handle: Option<&hortus_ffi::VaultHandle>,
    configured: bool,
) -> SourceLinkResolutionInfo {
    let source = match root.as_deref() {
        Some(root) => Path::new(root)
            .join(source_note)
            .to_string_lossy()
            .into_owned(),
        None => source_note.to_owned(),
    };
    match link {
        SourceLink::Wiki { target, heading } => {
            if let Some(handle) = handle {
                return handle.resolve_wiki_source_link(
                    source_note.into(),
                    target.clone(),
                    heading.clone(),
                    configured,
                );
            }
            let raw = heading
                .as_ref()
                .map_or_else(|| target.clone(), |heading| format!("{target}#{heading}"));
            let result = hortus_ffi::resolve_source_link(raw, source.clone(), None, configured);
            let (path, _) = hortus_links::parse_wiki_target_and_anchor(target, heading.as_deref());
            if result.kind == "not_found"
                && !path.is_empty()
                && Path::new(&path).extension().is_none()
            {
                let mut fallback =
                    hortus_ffi::resolve_source_link(format!("{path}.md"), source, None, configured);
                fallback.start_line = result.start_line;
                fallback.end_line = result.end_line;
                fallback.column = result.column;
                fallback.heading = result.heading;
                fallback
            } else {
                result
            }
        }
        SourceLink::Markdown(destination) => {
            hortus_ffi::resolve_source_link(destination.clone(), source, root, configured)
        }
    }
}

fn navigation_target(resolution: &SourceLinkResolutionInfo) -> Option<NoteNavTarget> {
    resolution
        .start_line
        .map(|start_line| NoteNavTarget::SourceLine {
            start_line,
            end_line: resolution.end_line,
            column: resolution.column,
            enter_edit: false,
        })
        .or_else(|| resolution.heading.clone().map(NoteNavTarget::Heading))
}

pub(crate) enum SourceLaunch {
    Uri(String),
    File(String),
    Editor(hortus_ffi::ExternalEditorLaunchInfo),
}

pub(super) fn spawn_editor_process(
    editor: hortus_ffi::ExternalEditorLaunchInfo,
) -> std::io::Result<()> {
    let mut child = std::process::Command::new(editor.executable)
        .args(editor.args)
        .spawn()?;
    std::thread::Builder::new()
        .name("hortus-editor-reap".into())
        .spawn(move || {
            let _ = child.wait();
        })
        .map(|_| ())
}

pub(super) fn launch_editor_async(
    win: &Rc<WindowInner>,
    editor: hortus_ffi::ExternalEditorLaunchInfo,
) {
    let weak = Rc::downgrade(win);
    glib::MainContext::default().spawn_local(async move {
        let result = gio::spawn_blocking(move || spawn_editor_process(editor)).await;
        if !matches!(result, Ok(Ok(())))
            && let Some(win) = weak.upgrade()
        {
            win.show_toast(tr(Key::SourceLinkOpenFailed));
        }
    });
}

fn launch(win: &Rc<WindowInner>, action: SourceLaunch) {
    #[cfg(test)]
    if let Some(stub) = win.source_launch_stub.borrow().as_ref() {
        stub(action);
        return;
    }
    #[cfg(test)]
    return;
    #[cfg(not(test))]
    {
        let weak = Rc::downgrade(win);
        match action {
            SourceLaunch::Uri(uri) => {
                gtk4::UriLauncher::new(&uri).launch(
                    Some(&win.window),
                    gio::Cancellable::NONE,
                    move |result| {
                        if let (Err(_), Some(win)) = (result, weak.upgrade()) {
                            win.show_toast(tr(Key::SourceLinkOpenFailed));
                        }
                    },
                );
            }
            SourceLaunch::File(path) => {
                gtk4::FileLauncher::new(Some(&gio::File::for_path(path))).launch(
                    Some(&win.window),
                    gio::Cancellable::NONE,
                    move |result| {
                        if let (Err(_), Some(win)) = (result, weak.upgrade()) {
                            win.show_toast(tr(Key::SourceLinkOpenFailed));
                        }
                    },
                );
            }
            SourceLaunch::Editor(editor) => launch_editor_async(win, editor),
        }
    }
}

impl WindowInner {
    pub(crate) fn follow_source_link(self: &Rc<Self>, source_note: &str, link: SourceLink) {
        let (services, root, handle, login_path) = {
            let state = self.state.borrow();
            (
                state.services.clone(),
                state.vault_root(),
                state.vault_handle(),
                state.login_path.clone(),
            )
        };
        let Some(services) = services else { return };
        let configured = services.config.snapshot().external_editor.is_configured();
        let resolution = resolve(&link, source_note, root, handle.as_deref(), configured);
        let target = navigation_target(&resolution);
        let path = resolution.resolved_path;
        match resolution.kind.as_str() {
            "same_document" => {
                if self.is_standalone() {
                    self.set_standalone_navigation(target);
                } else {
                    self.open_note_target(source_note, target);
                }
            }
            "vault_note" => {
                if let Some(relpath) = resolution.vault_relative_path {
                    self.open_note_target(&relpath, target);
                }
            }
            "standalone_file" => {
                if let Some(path) = path {
                    self.open_linked_standalone(Path::new(&path), target, services);
                }
            }
            "external_url" => {
                if let Some(uri) = path {
                    launch(self, SourceLaunch::Uri(uri));
                }
            }
            "external_file" => {
                let Some(path) = path else { return };
                if !configured {
                    launch(self, SourceLaunch::File(path));
                    return;
                }
                let weak = Rc::downgrade(self);
                glib::MainContext::default().spawn_local(async move {
                    let result = gio::spawn_blocking(move || {
                        services.core.prepare_external_editor_launch(
                            path,
                            resolution.start_line,
                            resolution.end_line,
                            resolution.column,
                            login_path,
                        )
                    })
                    .await;
                    let Some(win) = weak.upgrade() else { return };
                    match result {
                        Ok(Ok(editor)) => launch(&win, SourceLaunch::Editor(editor)),
                        Ok(Err(err)) => win.show_toast(tr(
                            crate::settings::dialog::external_editor_error_key(&err.to_string()),
                        )),
                        Err(_) => win.show_toast(tr(Key::SourceLinkOpenFailed)),
                    }
                });
            }
            "blocked_executable" => {
                let key = if resolution.reason.as_deref() == Some("binary_or_bundle") {
                    Key::SourceLinkBlockedBinary
                } else {
                    Key::SourceLinkBlockedExecutable
                };
                self.show_toast(tr(key));
            }
            "unsafe_scheme" => self.show_toast(tr(Key::SourceLinkUnsafe)),
            "ambiguous" => {
                let label = match &link {
                    SourceLink::Markdown(label) | SourceLink::Wiki { target: label, .. } => label,
                };
                self.show_toast(&fmt2(
                    Key::ToastAmbiguousLink,
                    label,
                    resolution.candidates.len(),
                ));
            }
            "not_found" | "not_a_file" => {
                let label = match &link {
                    SourceLink::Markdown(label) | SourceLink::Wiki { target: label, .. } => label,
                };
                let key = if resolution.kind == "not_a_file" {
                    Key::ErrNotFile
                } else {
                    Key::ToastMissingLink
                };
                self.show_toast(&fmt1(key, label));
            }
            _ => self.show_toast(tr(Key::SourceLinkOpenFailed)),
        }
    }

    pub(crate) fn bind_note_source_links(
        self: &Rc<Self>,
        view: &gtk4::TextView,
        path: &Rc<RefCell<String>>,
    ) {
        let weak = Rc::downgrade(self);
        let shared = Rc::clone(path);
        bind_text_source_links(
            view,
            true,
            Rc::new(move |link| {
                if let Some(win) = weak.upgrade() {
                    let source_note = shared.borrow().clone();
                    win.send_command(WindowCommand::FollowSourceLink { source_note, link });
                }
            }),
        );
    }
}

const MAX_SOURCE_LINK_LINE_BYTES: usize = 16 * 1024;
const MAX_REFERENCE_LINK_FALLBACK_CHARS: i32 = 256 * 1024;

fn link_at_iter(buffer: &gtk4::TextBuffer, iter: &gtk4::TextIter) -> Option<SourceLink> {
    let mut line_start = *iter;
    line_start.set_line_offset(0);
    let mut line_end = *iter;
    if !line_end.ends_line() {
        line_end.forward_to_line_end();
    }
    if line_end.offset().saturating_sub(line_start.offset()) > MAX_SOURCE_LINK_LINE_BYTES as i32 {
        return None;
    }
    let line_text = buffer.text(&line_start, &line_end, true);
    if line_text.len() > MAX_SOURCE_LINK_LINE_BYTES || !line_text.contains(['[', '<']) {
        return None;
    }
    let char_in_line = iter.line_offset().max(0) as usize;
    let line_u16_offset = line_text
        .chars()
        .take(char_in_line)
        .map(char::len_utf16)
        .sum::<usize>() as u64;
    if let Some(link) = SourceLink::at(&line_text, line_u16_offset) {
        return Some(link);
    }
    // 仅在普通尺寸文档且当前行疑似引用式链接 `[label][ref]` 时回退全文解析定义；重型文档严禁整文克隆。
    if line_text.contains(']') && buffer.char_count() <= MAX_REFERENCE_LINK_FALLBACK_CHARS {
        let start = buffer.start_iter();
        let offset = buffer.text(&start, iter, true).encode_utf16().count() as u64;
        let text = buffer.text(&start, &buffer.end_iter(), true);
        return SourceLink::at(&text, offset);
    }
    None
}

fn link_at_point(view: &gtk4::TextView, x: f64, y: f64) -> Option<SourceLink> {
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
    let iter = view.iter_at_location(bx, by)?;
    link_at_iter(&view.buffer(), &iter)
}

#[cfg(test)]
pub(crate) fn link_at_point_for_test(view: &gtk4::TextView, x: f64, y: f64) -> Option<SourceLink> {
    link_at_point(view, x, y)
}

pub(crate) fn bind_text_source_links(
    view: &gtk4::TextView,
    ctrl: bool,
    follow: Rc<dyn Fn(SourceLink)>,
) {
    let motion = gtk4::EventControllerMotion::new();
    let pointer = Rc::new(Cell::new(None));
    let last_hover: Rc<Cell<Option<(i32, i32, bool)>>> = Rc::new(Cell::new(None));
    let cursor_pointer = Rc::new(Cell::new(false));
    let weak = view.downgrade();
    let location = Rc::clone(&pointer);
    let hover_m = Rc::clone(&last_hover);
    let cur_m = Rc::clone(&cursor_pointer);
    motion.connect_motion(move |controller, x, y| {
        location.set(Some((x, y)));
        let Some(view) = weak.upgrade() else {
            return;
        };
        let active = !ctrl
            || controller
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK);
        if !active {
            hover_m.set(None);
            if cur_m.replace(false) {
                view.set_cursor_from_name(None);
            }
            return;
        }
        let (bx, by) =
            view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
        let Some(iter) = view.iter_at_location(bx, by) else {
            hover_m.set(None);
            if cur_m.replace(false) {
                view.set_cursor_from_name(None);
            }
            return;
        };
        let key = (iter.line(), iter.offset(), true);
        if hover_m.get() == Some(key) {
            return;
        }
        hover_m.set(Some(key));
        let is_link = link_at_iter(&view.buffer(), &iter).is_some();
        if cur_m.replace(is_link) != is_link {
            view.set_cursor_from_name(is_link.then_some("pointer"));
        }
    });
    let weak = view.downgrade();
    let location = Rc::clone(&pointer);
    let hover_l = Rc::clone(&last_hover);
    let cur_l = Rc::clone(&cursor_pointer);
    motion.connect_leave(move |_| {
        location.set(None);
        hover_l.set(None);
        if cur_l.replace(false)
            && let Some(view) = weak.upgrade()
        {
            view.set_cursor_from_name(None);
        }
    });
    view.add_controller(motion);

    if ctrl {
        let keys = gtk4::EventControllerKey::new();
        let weak = view.downgrade();
        let hover_kp = Rc::clone(&last_hover);
        let cur_kp = Rc::clone(&cursor_pointer);
        keys.connect_key_pressed(move |_, key, _, _| {
            if matches!(key, gdk::Key::Control_L | gdk::Key::Control_R)
                && let (Some(view), Some((x, y))) = (weak.upgrade(), pointer.get())
            {
                hover_kp.set(None);
                let is_link = link_at_point(&view, x, y).is_some();
                if cur_kp.replace(is_link) != is_link {
                    view.set_cursor_from_name(is_link.then_some("pointer"));
                }
            }
            glib::Propagation::Proceed
        });
        let weak = view.downgrade();
        let hover_kr = Rc::clone(&last_hover);
        let cur_kr = Rc::clone(&cursor_pointer);
        keys.connect_key_released(move |_, key, _, _| {
            if matches!(key, gdk::Key::Control_L | gdk::Key::Control_R) {
                hover_kr.set(None);
                if cur_kr.replace(false)
                    && let Some(view) = weak.upgrade()
                {
                    view.set_cursor_from_name(None);
                }
            }
        });
        view.add_controller(keys);
    }

    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = view.downgrade();
    click.connect_pressed(move |gesture, presses, x, y| {
        if presses == 1
            && (!ctrl
                || gesture
                    .current_event_state()
                    .contains(gdk::ModifierType::CONTROL_MASK))
            && let Some(link) = weak.upgrade().and_then(|view| link_at_point(&view, x, y))
        {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            follow(link);
        }
    });
    view.add_controller(click);
}

#[cfg(test)]
pub(super) type SourceLaunchStub = RefCell<Option<Rc<dyn Fn(SourceLaunch)>>>;

#[derive(Default)]
pub(super) struct LineHighlight {
    current: RefCell<Option<(glib::SourceId, Marks)>>,
}

#[derive(Default)]
struct Marks {
    tags: Vec<(glib::WeakRef<gtk4::TextBuffer>, gtk4::TextTag)>,
    cards: Vec<glib::WeakRef<gtk4::Widget>>,
}

impl Drop for Marks {
    fn drop(&mut self) {
        for (buffer, tag) in self.tags.drain(..) {
            if let Some(buffer) = buffer.upgrade() {
                buffer.tag_table().remove(&tag);
            }
        }
        for card in self.cards.drain(..) {
            if let Some(card) = card.upgrade() {
                card.remove_css_class("hortus-source-line-highlight");
            }
        }
    }
}

impl LineHighlight {
    #[cfg(test)]
    pub(super) fn is_active(&self) -> bool {
        self.current.borrow().is_some()
    }

    pub(super) fn clear(&self) {
        if let Some((timer, marks)) = self.current.borrow_mut().take() {
            timer.remove();
            drop(marks);
        }
    }

    fn show(self: &Rc<Self>, tags: Vec<(gtk4::TextBuffer, i32, i32)>, cards: Vec<gtk4::Widget>) {
        self.clear();
        let theme = crate::platform::style::ThemeContext::current();
        let color = move |opacity| {
            gdk::RGBA::new(
                theme.accent.red(),
                theme.accent.green(),
                theme.accent.blue(),
                opacity,
            )
        };
        let initial_alpha = if theme.high_contrast { 0.42 } else { 0.25 };
        let mut marks = Marks::default();
        for (buffer, start, end) in tags {
            let tag = gtk4::TextTag::builder()
                .paragraph_background_rgba(&color(initial_alpha))
                .build();
            buffer.tag_table().add(&tag);
            buffer.apply_tag(
                &tag,
                &buffer.iter_at_offset(start),
                &buffer.iter_at_offset(end),
            );
            marks.tags.push((buffer.downgrade(), tag));
        }
        for card in cards {
            card.add_css_class("hortus-source-line-highlight");
            marks.cards.push(card.downgrade());
        }
        let weak = Rc::downgrade(self);
        let started = std::time::Instant::now();
        let timer = glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(state) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let seconds = started.elapsed().as_secs_f32();
            if seconds >= 1.8 {
                state.current.borrow_mut().take();
                return glib::ControlFlow::Break;
            }
            if seconds >= 1.2
                && let Some((_, marks)) = &*state.current.borrow()
            {
                let alpha = initial_alpha * (1.8 - seconds) / 0.6;
                for (_, tag) in &marks.tags {
                    tag.set_paragraph_background_rgba(Some(&color(alpha)));
                }
            }
            glib::ControlFlow::Continue
        });
        *self.current.borrow_mut() = Some((timer, marks));
    }
}

impl Drop for LineHighlight {
    fn drop(&mut self) {
        self.clear();
    }
}

pub(super) fn line_offsets(
    text: &str,
    start: u32,
    end: Option<u32>,
    column: Option<u32>,
) -> (u64, u64, u64) {
    let mut lines = vec![0];
    lines.extend(text.match_indices('\n').map(|(byte, _)| byte + 1));
    let line_index = |line: u32| (line.saturating_sub(1) as usize).min(lines.len() - 1);
    let first = line_index(start);
    let last = line_index(end.unwrap_or(start)).max(first);
    let begin = lines[first];
    let after = lines.get(last + 1).copied().unwrap_or(text.len());
    let line = &text[begin..lines.get(first + 1).copied().unwrap_or(text.len())];
    let column_offset = line
        .trim_end_matches(['\r', '\n'])
        .chars()
        .take(column.unwrap_or(1).saturating_sub(1) as usize)
        .map(char::len_utf16)
        .sum::<usize>();
    let start = text[..begin].encode_utf16().count() as u64;
    (
        start,
        start + text[begin..after].encode_utf16().count() as u64,
        start + column_offset as u64,
    )
}

impl WindowInner {
    pub(super) fn clear_inactive_source_highlights(&self, active: Option<&str>) {
        let highlights: Vec<_> = self
            .state
            .borrow()
            .tabs
            .values()
            .filter(|tab| Some(tab.path.as_str()) != active)
            .map(|tab| Rc::clone(&tab.source_highlight))
            .collect();
        for highlight in highlights {
            highlight.clear();
        }
    }

    pub(super) fn navigate_source_line(
        self: &Rc<Self>,
        path: &str,
        start_line: u32,
        end_line: Option<u32>,
        column: Option<u32>,
        enter_edit: bool,
    ) {
        if self.active_tab_path().as_deref() != Some(path) {
            return;
        }
        let enter = {
            let state = self.state.borrow();
            state
                .tabs
                .get(path)
                .is_some_and(|tab| enter_edit && !tab.editing)
        };
        if enter {
            self.switch_edit_mode();
            if let Some(tab) = self.state.borrow_mut().tabs.get_mut(path) {
                tab.edit_scroll_gen = tab.edit_scroll_gen.wrapping_add(1);
            }
        }
        let (highlight, reading, view, buffer, offsets, tab_id, open_generation) = {
            let state = self.state.borrow();
            let Some(tab) = state.tabs.get(path) else {
                return;
            };
            if !tab.source_loaded {
                return;
            }
            let reading = if tab.editing || tab.source_mode {
                None
            } else {
                tab.reading.clone()
            };
            let offsets = line_offsets(&tab.edit_state.borrow().text, start_line, end_line, column);
            (
                Rc::clone(&tab.source_highlight),
                reading,
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                offsets,
                tab.tab_id,
                state.vault_open_gen,
            )
        };
        let (start, end, cursor) = offsets;
        if let Some(reading) = reading {
            self.restore_note_pane_focus(self.center_splits.focused_pane.get());
            reading.scroll_to_source_utf16(start);
            super::outline::schedule_reading_scroll_restore(
                Rc::downgrade(self),
                tab_id,
                open_generation,
                reading.surface_id(),
                super::reading_layout::ReadingScrollTarget::Anchor(
                    super::mode_anchor::ModeSwitchAnchor {
                        source_utf16: start,
                        viewport_offset_y: if start == 0 { 0.0 } else { 12.0 },
                    },
                ),
                reading.scroll_token(),
                0.0,
                0,
                12,
            );
            let (tags, cards) = reading.source_highlight_targets(start, end);
            highlight.show(tags, cards);
        } else {
            view.grab_focus();
            self.scroll_to_utf16_offset(path, cursor);
            let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
            let mapper = crate::core::Utf16Mapper::new(&text);
            let first = mapper.utf16_to_char(start as usize) as i32;
            let last = mapper.utf16_to_char(end as usize) as i32;
            highlight.show(vec![(buffer, first, last)], Vec::new());
        }
    }
}

/// The diagram engine projects node ranges into absolute document UTF-8 offsets,
/// including the original container prefixes in fenced diagrams.
pub(crate) fn diagram_source_lines(
    source: &str,
    mmd: bool,
    ordinal: u32,
    hit: &hortus_ffi::SceneHit,
) -> Option<(u32, u32)> {
    if hit.source_end <= hit.source_start {
        return None;
    }
    let (fence_start, body_start, body_end) = if mmd {
        (0, 0, source.len())
    } else {
        let blocks = hortus_diagram::mermaid_blocks(source);
        let block = blocks.get(ordinal.checked_sub(1)? as usize)?;
        (
            block.fence_range.start,
            block.source_range.start,
            block.source_range.end,
        )
    };
    let line = |offset| {
        source[..offset]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count() as u32
            + 1
    };
    let (start, end) = (hit.source_start as usize, hit.source_end as usize);
    if start < body_start || end > body_end || source.get(start..end).is_none() {
        let first = line(fence_start);
        return Some((first, first));
    }
    let range = source[start..end].trim_end_matches(['\r', '\n']);
    Some((line(start), line(start + range.len())))
}
