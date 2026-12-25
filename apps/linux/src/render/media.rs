// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 表格排版、本地图片解码及远程图片零联网占位组件。

use crate::core::Utf16Mapper;
use crate::render::math::{MathRenderService, PreparedMathBlock, build_inline_math_widget};
use crate::render::svg::{checked_within_vault, sanitize_svg_bytes};
use gtk4::gdk;
use gtk4::gdk_pixbuf;
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use hortus_ffi::MathBlock;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};

const IMAGE_CACHE_MAX_ENTRIES: usize = 64;
const IMAGE_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
struct ImageCacheKey {
    path: PathBuf,
    modified_nanos: u128,
    len: u64,
}

#[derive(Clone)]
struct CachedItem<V> {
    key: ImageCacheKey,
    value: V,
    estimated_bytes: usize,
}

struct ImageLruCache<V> {
    entries: VecDeque<CachedItem<V>>,
    total_bytes: usize,
    max_entries: usize,
    max_bytes: usize,
}

impl<V: Clone> ImageLruCache<V> {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            total_bytes: 0,
            max_entries,
            max_bytes,
        }
    }

    fn get(&mut self, key: &ImageCacheKey) -> Option<V> {
        let pos = self.entries.iter().position(|e| &e.key == key)?;
        let item = self.entries.remove(pos)?;
        let val = item.value.clone();
        self.entries.push_back(item);
        Some(val)
    }

    fn insert(&mut self, key: ImageCacheKey, value: V, estimated_bytes: usize) {
        if let Some(pos) = self.entries.iter().position(|e| e.key == key)
            && let Some(old) = self.entries.remove(pos)
        {
            self.total_bytes = self.total_bytes.saturating_sub(old.estimated_bytes);
        }
        self.total_bytes = self.total_bytes.saturating_add(estimated_bytes);
        self.entries.push_back(CachedItem {
            key,
            value,
            estimated_bytes,
        });
        while self.entries.len() > self.max_entries
            || (self.total_bytes > self.max_bytes && self.entries.len() > 1)
        {
            if let Some(evicted) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.estimated_bytes);
            }
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }
}

type DecodedTextureCache = ImageLruCache<(gdk::Texture, usize, usize)>;
static LOCAL_IMAGE_CACHE: OnceLock<Mutex<DecodedTextureCache>> = OnceLock::new();

fn local_image_cache() -> &'static Mutex<DecodedTextureCache> {
    LOCAL_IMAGE_CACHE.get_or_init(|| {
        Mutex::new(ImageLruCache::new(
            IMAGE_CACHE_MAX_ENTRIES,
            IMAGE_CACHE_MAX_BYTES,
        ))
    })
}

pub fn clear_local_image_cache() {
    if let Some(cache) = LOCAL_IMAGE_CACHE.get() {
        cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn image_cache_key(path: &Path) -> Option<ImageCacheKey> {
    let meta = std::fs::metadata(path).ok()?;
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    Some(ImageCacheKey {
        path: canonical,
        modified_nanos,
        len: meta.len(),
    })
}

#[derive(Clone, Debug)]
pub struct LocalMediaRun {
    pub start: u64,
    pub length: u64,
    pub mask: u32,
}

#[derive(Clone, Debug)]
pub struct LocalTableCell {
    pub source: String,
    pub text: String,
    pub runs: Vec<LocalMediaRun>,
    pub math: Vec<MathBlock>,
}

#[derive(Clone, Debug)]
pub struct LocalMediaBlock {
    pub block_id: u64,
    pub source_start: u64,
    pub source_length: u64,
    pub display_start: u64,
    pub display_length: u64,
    pub columns: Vec<f64>,
    pub alignments: Vec<u8>,
    pub cells: Vec<LocalTableCell>,
    pub rows: u64,
    pub image_target: String,
    pub image_alt: String,
    pub image_path: String,
    pub image_reason: String,
    pub image_wiki: bool,
    pub image_width: Option<u32>,
}

/// 将 `hortus_ffi` 返回的未公开导出类型 `MediaBlock` 集合适配为本 crate 的 owned 结构体。
#[macro_export]
macro_rules! adapt_media_blocks {
    ($blocks:expr) => {
        $blocks
            .iter()
            .map(|b| $crate::render::media::LocalMediaBlock {
                block_id: b.block_id,
                source_start: b.source_start,
                source_length: b.source_length,
                display_start: b.display_start,
                display_length: b.display_length,
                columns: b.columns.clone(),
                alignments: b.alignments.clone(),
                cells: b
                    .cells
                    .iter()
                    .map(|c| $crate::render::media::LocalTableCell {
                        source: c.source.clone(),
                        text: c.text.clone(),
                        runs: c
                            .runs
                            .iter()
                            .map(|r| $crate::render::media::LocalMediaRun {
                                start: r.start,
                                length: r.length,
                                mask: r.mask,
                            })
                            .collect(),
                        math: c.math.clone(),
                    })
                    .collect(),
                rows: b.rows,
                image_target: b.image_target.clone(),
                image_alt: b.image_alt.clone(),
                image_path: b.image_path.clone(),
                image_reason: b.image_reason.clone(),
                image_wiki: b.image_wiki,
                image_width: b.image_width,
            })
            .collect::<Vec<$crate::render::media::LocalMediaBlock>>()
    };
}

#[derive(Clone)]
pub struct PreparedMedia {
    pub block: LocalMediaBlock,
    pub texture: Option<gdk::Texture>,
    pub image_width: f64,
    pub reason: String,
    pub cell_math: Vec<Vec<PreparedMathBlock>>,
    #[cfg_attr(not(feature = "automation"), allow(dead_code))]
    pub sanitized_svg_external_refs: usize,
    #[cfg_attr(not(feature = "automation"), allow(dead_code))]
    pub sanitized_svg_scripts: usize,
}

/// 在后台线程解码本地图片字节（带容量与像素预算 LRU 缓存；SVG 先经安全清洗再用 librsvg 解码）。
fn decode_local_image(path: &Path) -> Result<(gdk::Texture, usize, usize), String> {
    let key = image_cache_key(path);
    if let Some(ref k) = key
        && let Some(hit) = local_image_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(k)
    {
        return Ok(hit);
    }

    let decoded = decode_local_image_uncached(path)?;
    if let Some(k) = key {
        let est_bytes = (decoded.0.width().max(1) as usize)
            .saturating_mul(decoded.0.height().max(1) as usize)
            .saturating_mul(4);
        local_image_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(k, decoded.clone(), est_bytes);
    }
    Ok(decoded)
}

fn looks_like_svg_bytes(raw: &[u8]) -> bool {
    let mut slice = raw;
    if let Some(rest) = slice.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        slice = rest;
    }
    loop {
        while let Some((&b, rest)) = slice.split_first() {
            if b.is_ascii_whitespace() {
                slice = rest;
            } else {
                break;
            }
        }
        if slice.starts_with(b"<!--") {
            if let Some(end) = slice.windows(3).position(|w| w == b"-->") {
                slice = &slice[end + 3..];
                continue;
            }
            return false;
        }
        break;
    }
    let head = &slice[..slice.len().min(64)];
    let lower = head.to_ascii_lowercase();
    lower.starts_with(b"<svg") || lower.starts_with(b"<?xml") || lower.starts_with(b"<!doctype svg")
}

fn decode_local_image_uncached(path: &Path) -> Result<(gdk::Texture, usize, usize), String> {
    let raw = std::fs::read(path).map_err(|_| "image.missing".to_string())?;
    let is_svg_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    let is_svg = is_svg_ext || looks_like_svg_bytes(&raw);

    if is_svg {
        let sanitized =
            sanitize_svg_bytes(&raw).map_err(|_| "image.svg_unsupported".to_string())?;
        let loader = gdk_pixbuf::PixbufLoader::with_mime_type("image/svg+xml")
            .unwrap_or_else(|_| gdk_pixbuf::PixbufLoader::new());
        loader
            .write(&sanitized.bytes)
            .map_err(|_| "image.svg_unsupported".to_string())?;
        loader
            .close()
            .map_err(|_| "image.svg_unsupported".to_string())?;
        let pixbuf = loader
            .pixbuf()
            .ok_or_else(|| "image.svg_unsupported".to_string())?;
        #[allow(deprecated)]
        let texture = gdk::Texture::for_pixbuf(&pixbuf);
        return Ok((
            texture,
            sanitized.stripped_external_refs,
            sanitized.stripped_scripts,
        ));
    }

    // 禁止 gzip 压缩载荷（如 .svgz 伪装其他后缀）落入 PixbufLoader 触发未清洗 librsvg 解析。
    if raw.starts_with(&[0x1f, 0x8b]) {
        return Err("image.svg_unsupported".to_string());
    }

    let bytes = glib::Bytes::from_owned(raw);
    if let Ok(tex) = gdk::Texture::from_bytes(&bytes) {
        return Ok((tex, 0, 0));
    }

    let loader = gdk_pixbuf::PixbufLoader::new();
    loader
        .write(bytes.as_ref())
        .map_err(|_| "image.decode_failed".to_string())?;
    if loader.format().is_some_and(|fmt| {
        fmt.name().is_some_and(|n| n.eq_ignore_ascii_case("svg"))
            || fmt.mime_types().iter().any(|m| {
                m.eq_ignore_ascii_case("image/svg+xml") || m.eq_ignore_ascii_case("image/svg")
            })
    }) {
        let _ = loader.close();
        return Err("image.svg_unsupported".to_string());
    }
    loader
        .close()
        .map_err(|_| "image.decode_failed".to_string())?;
    let pixbuf = loader
        .pixbuf()
        .ok_or_else(|| "image.decode_failed".to_string())?;
    #[allow(deprecated)]
    let texture = gdk::Texture::for_pixbuf(&pixbuf);
    Ok((texture, 0, 0))
}

/// 必须在后台工作线程执行：准备表格单元格内公式、安全校验并解码本地图片。
pub fn prepare_media_blocks_bg(
    blocks: &[LocalMediaBlock],
    vault_root: &str,
    body_size: f64,
    math_service: &MathRenderService,
) -> Vec<PreparedMedia> {
    blocks
        .iter()
        .map(|block| {
            if !block.columns.is_empty() {
                let cell_math = block
                    .cells
                    .iter()
                    .map(|cell| math_service.prepare_blocks(&cell.math, body_size, true))
                    .collect();
                return PreparedMedia {
                    block: block.clone(),
                    texture: None,
                    image_width: 0.0,
                    reason: String::new(),
                    cell_math,
                    sanitized_svg_external_refs: 0,
                    sanitized_svg_scripts: 0,
                };
            }

            if !block.image_reason.is_empty() {
                return PreparedMedia {
                    block: block.clone(),
                    texture: None,
                    image_width: 0.0,
                    reason: block.image_reason.clone(),
                    cell_math: Vec::new(),
                    sanitized_svg_external_refs: 0,
                    sanitized_svg_scripts: 0,
                };
            }

            let Some(safe_path) = checked_within_vault(&block.image_path, vault_root) else {
                let reason = if block.image_path.is_empty() {
                    "image.missing".to_string()
                } else {
                    "image.outside".to_string()
                };
                return PreparedMedia {
                    block: block.clone(),
                    texture: None,
                    image_width: 0.0,
                    reason,
                    cell_math: Vec::new(),
                    sanitized_svg_external_refs: 0,
                    sanitized_svg_scripts: 0,
                };
            };

            match decode_local_image(&safe_path) {
                Ok((texture, ext_refs, scripts)) => {
                    let w = f64::from(texture.width()).max(1.0);
                    PreparedMedia {
                        block: block.clone(),
                        texture: Some(texture),
                        image_width: w,
                        reason: String::new(),
                        cell_math: Vec::new(),
                        sanitized_svg_external_refs: ext_refs,
                        sanitized_svg_scripts: scripts,
                    }
                }
                Err(reason) => PreparedMedia {
                    block: block.clone(),
                    texture: None,
                    image_width: 0.0,
                    reason,
                    cell_math: Vec::new(),
                    sanitized_svg_external_refs: 0,
                    sanitized_svg_scripts: 0,
                },
            }
        })
        .collect()
}

/// 原生块级图片控件句柄：外层容器与实际等比图片控件分离，支持零锁自适应与精确测宽。
#[derive(Clone)]
pub struct ImageBlock {
    root: gtk4::Widget,
    #[cfg_attr(not(feature = "automation"), allow(dead_code))]
    measured: gtk4::Widget,
}

impl ImageBlock {
    pub fn widget(&self) -> &gtk4::Widget {
        &self.root
    }

    #[cfg(feature = "automation")]
    pub fn measured_widget(&self) -> &gtk4::Widget {
        &self.measured
    }
}

#[cfg(test)]
thread_local! {
    static TEST_IMAGE_EXTERNAL_LAUNCH_SPY: std::cell::RefCell<Option<Vec<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub struct ExternalImageLaunchSpyGuard;

#[cfg(test)]
impl ExternalImageLaunchSpyGuard {
    pub fn install() -> Self {
        TEST_IMAGE_EXTERNAL_LAUNCH_SPY.with(|slot| {
            *slot.borrow_mut() = Some(Vec::new());
        });
        Self
    }

    pub fn take_paths(&self) -> Vec<PathBuf> {
        TEST_IMAGE_EXTERNAL_LAUNCH_SPY.with(|slot| {
            slot.borrow_mut()
                .as_mut()
                .map(std::mem::take)
                .unwrap_or_default()
        })
    }
}

#[cfg(test)]
impl Drop for ExternalImageLaunchSpyGuard {
    fn drop(&mut self) {
        TEST_IMAGE_EXTERNAL_LAUNCH_SPY.with(|slot| {
            *slot.borrow_mut() = None;
        });
    }
}

fn launch_image_externally(path: &Path, win_weak: Option<&glib::WeakRef<gtk4::Window>>) {
    #[cfg(test)]
    {
        let intercepted = TEST_IMAGE_EXTERNAL_LAUNCH_SPY.with(|slot| {
            if let Some(ref mut log) = *slot.borrow_mut() {
                log.push(path.to_path_buf());
                true
            } else {
                false
            }
        });
        if intercepted {
            return;
        }
    }
    let file = gio::File::for_path(path);
    let launcher = gtk4::FileLauncher::new(Some(&file));
    let win = win_weak.and_then(glib::WeakRef::upgrade);
    launcher.launch(win.as_ref(), gio::Cancellable::NONE, |_| {});
}

fn show_image_context_menu(
    anchor: &gtk4::Widget,
    x: f64,
    y: f64,
    path: PathBuf,
    win_weak: Option<glib::WeakRef<gtk4::Window>>,
) -> gtk4::Popover {
    let popover = gtk4::Popover::new();
    popover.set_autohide(true);
    popover.set_has_arrow(true);
    popover.set_parent(anchor);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(
        x.round() as i32,
        y.round() as i32,
        1,
        1,
    )));

    let list = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    list.add_css_class("hortus-image-context-menu");

    let row_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let lbl = gtk4::Label::new(Some(crate::i18n::tr(crate::i18n::Key::ImageOpenExternally)));
    lbl.set_xalign(0.0);
    lbl.set_hexpand(true);
    row_box.append(&lbl);

    let btn = gtk4::Button::builder().child(&row_box).build();
    btn.add_css_class("flat");
    let weak_pop = popover.downgrade();
    btn.connect_clicked(move |_| {
        if let Some(p) = weak_pop.upgrade() {
            p.popdown();
        }
        launch_image_externally(&path, win_weak.as_ref());
    });
    list.append(&btn);
    popover.set_child(Some(&list));

    let weak_closed = popover.downgrade();
    popover.connect_closed(move |_| {
        let weak_unparent = weak_closed.clone();
        glib::idle_add_local_once(move || {
            if let Some(p) = weak_unparent.upgrade()
                && p.parent().is_some()
            {
                p.unparent();
            }
        });
    });
    popover.popup();
    popover
}

/// 构造图片（或远程禁止联网占位 / 错误降级卡片）GTK4 控件。
pub fn build_image_widget(
    media: &PreparedMedia,
    _max_width: f64,
    parent_window: Option<&gtk4::Window>,
) -> ImageBlock {
    let block = &media.block;
    if let Some(ref texture) = media.texture {
        let target_nat_w = block
            .image_width
            .map(f64::from)
            .unwrap_or(media.image_width)
            .round()
            .max(16.0) as i32;

        let container = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        container.add_css_class("hortus-image-box");
        container.set_hexpand(true);
        container.set_halign(gtk4::Align::Fill);

        let picture = gtk4::Picture::for_paintable(texture);
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk4::ContentFit::Contain);
        picture.set_hexpand(true);
        picture.set_halign(gtk4::Align::Fill);

        if !block.image_path.is_empty() {
            let path = PathBuf::from(&block.image_path);
            let win_weak = parent_window.map(glib::object::ObjectExt::downgrade);

            // Decision 1A：Ctrl+单击调用系统外部看图，释放普通双击给阅读态切编辑
            let ctrl_click = gtk4::GestureClick::new();
            ctrl_click.set_button(1);
            ctrl_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
            {
                let path_cb = path.clone();
                let win_cb = win_weak.clone();
                ctrl_click.connect_pressed(move |gesture, n_press, _, _| {
                    let mods = gesture.current_event_state();
                    if n_press == 1
                        && mods.contains(gdk::ModifierType::CONTROL_MASK)
                        && !mods.intersects(
                            gdk::ModifierType::ALT_MASK
                                | gdk::ModifierType::SUPER_MASK
                                | gdk::ModifierType::META_MASK,
                        )
                    {
                        gesture.set_state(gtk4::EventSequenceState::Claimed);
                        launch_image_externally(&path_cb, win_cb.as_ref());
                    }
                });
            }
            picture.add_controller(ctrl_click);

            // Decision 1A：右键上下文菜单提供“用外部应用打开 / Open Externally”（零循环引用/安全 unparent）
            let active_menu: Rc<std::cell::RefCell<Option<glib::WeakRef<gtk4::Popover>>>> =
                Rc::new(std::cell::RefCell::new(None));
            let right_click = gtk4::GestureClick::new();
            right_click.set_button(3);
            right_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
            {
                let pic_weak = picture.downgrade();
                let menu_slot = Rc::clone(&active_menu);
                right_click.connect_pressed(move |gesture, n_press, x, y| {
                    if n_press != 1 {
                        return;
                    }
                    let Some(pic) = pic_weak.upgrade() else {
                        return;
                    };
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                    let prev = menu_slot.borrow_mut().take().and_then(|w| w.upgrade());
                    if let Some(old_pop) = prev {
                        old_pop.popdown();
                        if old_pop.parent().is_some() {
                            old_pop.unparent();
                        }
                    }
                    let pop = show_image_context_menu(
                        pic.upcast_ref(),
                        x,
                        y,
                        path.clone(),
                        win_weak.clone(),
                    );
                    *menu_slot.borrow_mut() = Some(pop.downgrade());
                });
            }
            picture.add_controller(right_click);

            let menu_unmap = Rc::clone(&active_menu);
            picture.connect_unmap(move |_| {
                let prev = menu_unmap.borrow_mut().take().and_then(|w| w.upgrade());
                if let Some(old_pop) = prev {
                    old_pop.popdown();
                    if old_pop.parent().is_some() {
                        old_pop.unparent();
                    }
                }
            });
            let menu_destroy = Rc::clone(&active_menu);
            picture.connect_destroy(move |_| {
                let prev = menu_destroy.borrow_mut().take().and_then(|w| w.upgrade());
                if let Some(old_pop) = prev {
                    old_pop.popdown();
                    if old_pop.parent().is_some() {
                        old_pop.unparent();
                    }
                }
            });
        }

        if !block.image_alt.is_empty() {
            picture.set_tooltip_text(Some(&block.image_alt));
        }

        let clamp = adw::Clamp::builder()
            .maximum_size(target_nat_w)
            .tightening_threshold(target_nat_w)
            .hexpand(true)
            .halign(gtk4::Align::Fill)
            .child(&picture)
            .build();
        container.append(&clamp);
        return ImageBlock {
            root: container.upcast(),
            measured: picture.upcast(),
        };
    }

    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    card.add_css_class("hortus-media-placeholder");
    card.set_halign(gtk4::Align::Fill);
    card.set_hexpand(true);
    card.set_size_request(120, -1);

    let title_text = if block.image_alt.is_empty() {
        block.image_target.clone()
    } else {
        block.image_alt.clone()
    };
    let title = gtk4::Label::new(Some(&title_text));
    title.set_halign(gtk4::Align::Start);
    title.set_ellipsize(pango::EllipsizeMode::End);
    card.append(&title);

    if media.reason == "image.remote" {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let hint = gtk4::Label::new(Some(crate::i18n::tr(
            crate::i18n::Key::MediaRemoteNotLoaded,
        )));
        hint.add_css_class("dim-label");
        hint.add_css_class("caption");
        hint.set_wrap(true);
        hint.set_wrap_mode(pango::WrapMode::WordChar);
        let open_btn = gtk4::Button::with_label(&block.image_target);
        open_btn.add_css_class("link");
        open_btn.add_css_class("flat");
        if let Some(label) = open_btn.child().and_downcast::<gtk4::Label>() {
            label.set_ellipsize(pango::EllipsizeMode::Middle);
            label.set_max_width_chars(1);
        }
        let uri = block.image_target.clone();
        let win_weak = parent_window.map(glib::object::ObjectExt::downgrade);
        open_btn.connect_clicked(move |_| {
            if uri.starts_with("http://") || uri.starts_with("https://") {
                let launcher = gtk4::UriLauncher::new(&uri);
                let win = win_weak.as_ref().and_then(glib::WeakRef::upgrade);
                launcher.launch(win.as_ref(), gio::Cancellable::NONE, |_| {});
            }
        });
        row.append(&hint);
        card.append(&row);
        card.append(&open_btn);
    } else {
        let reason_text = match media.reason.as_str() {
            "image.missing" => crate::i18n::tr(crate::i18n::Key::MediaMissing),
            "image.outside" => crate::i18n::tr(crate::i18n::Key::MediaOutside),
            "image.svg_unsupported" => crate::i18n::tr(crate::i18n::Key::MediaSvgUnsupported),
            "image.decode_failed" => crate::i18n::tr(crate::i18n::Key::MediaDecodeFailed),
            other => other,
        };
        let label = gtk4::Label::new(Some(reason_text));
        label.add_css_class("dim-label");
        label.add_css_class("caption");
        label.set_halign(gtk4::Align::Start);
        card.append(&label);
    }

    let root: gtk4::Widget = card.upcast();
    ImageBlock {
        measured: root.clone(),
        root,
    }
}

pub type LinkOpenCallback = Rc<dyn Fn(String, Option<String>)>;
pub type LinkOpenUriCallback = Rc<dyn Fn(String)>;
pub type CellLinkRanges = Rc<Vec<(i32, i32)>>;

/// 阅读态表格单元格元数据，用于按 `(row, col)` 挂载精确双击路由与链接冲突排除。
#[derive(Clone)]
pub struct ReadingTableCell {
    pub row: usize,
    pub col: usize,
    pub frame: gtk4::Box,
    pub content: gtk4::Widget,
    pub link_ranges: Option<CellLinkRanges>,
}

impl ReadingTableCell {
    /// 判断 `frame` 局部坐标 `(x, y)` 是否命中单元格内的链接区间（不强持 `ReadingTableCell` 句柄）。
    pub fn is_point_over_link_in(
        frame: &gtk4::Box,
        content: &gtk4::Widget,
        ranges: Option<&CellLinkRanges>,
        x: f64,
        y: f64,
    ) -> bool {
        let Some(ranges) = ranges else {
            return false;
        };
        let Ok(tv) = content.clone().downcast::<gtk4::TextView>() else {
            return false;
        };
        let Some(pt) = frame.compute_point(&tv, &gtk4::graphene::Point::new(x as f32, y as f32))
        else {
            return false;
        };
        let (bx, by) = tv.window_to_buffer_coords(
            gtk4::TextWindowType::Widget,
            pt.x().round() as i32,
            pt.y().round() as i32,
        );
        tv.iter_at_location(bx, by).is_some_and(|it| {
            let off = it.offset();
            ranges.iter().any(|(s, e)| off >= *s && off < *e)
        })
    }

    /// 判断 `frame` 局部坐标 `(x, y)` 是否命中该单元格内的链接区间。
    #[allow(dead_code)]
    pub fn is_point_over_link(&self, x: f64, y: f64) -> bool {
        Self::is_point_over_link_in(&self.frame, &self.content, self.link_ranges.as_ref(), x, y)
    }
}

/// 数据行数超过此阈值（40 行数据，不含表头）时启用行窗口视口虚拟化。
pub const TABLE_VIRTUAL_ROW_THRESHOLD: usize = 40;
pub(crate) const TABLE_VIRTUAL_INITIAL_DATA_ROWS: usize = 36;
const TABLE_VIRTUAL_OVERSCAN_ROWS: usize = 10;
pub(crate) const TABLE_VIRTUAL_MAX_MOUNTED_DATA_ROWS: usize = 60;
pub(crate) const TABLE_VIRTUAL_EST_ROW_HEIGHT: f64 = 40.0;
pub(crate) const TABLE_VIRTUAL_BOTTOM_SPACER_ROW: i32 =
    2 + TABLE_VIRTUAL_MAX_MOUNTED_DATA_ROWS as i32 + 1;

pub(crate) fn compute_table_row_window(
    row_heights: &[f64],
    viewport_top: f64,
    viewport_height: f64,
) -> (usize, usize) {
    let total_rows = row_heights.len();
    if total_rows <= 1 {
        return (1, total_rows);
    }
    let data_rows = total_rows - 1;
    if data_rows <= TABLE_VIRTUAL_ROW_THRESHOLD {
        return (1, total_rows);
    }
    let header_h = row_heights[0].max(1.0);
    let vis_top = (viewport_top - header_h).max(0.0);
    let vis_bot = (viewport_top + viewport_height.max(240.0) - header_h).max(vis_top + 1.0);
    let mut y = 0.0;
    let mut first_vis = 1usize;
    let mut last_vis = 1usize;
    let mut found_first = false;
    for (r, &row_h) in row_heights.iter().enumerate().take(total_rows).skip(1) {
        let rh = row_h.max(1.0);
        if !found_first && y + rh >= vis_top {
            first_vis = r;
            found_first = true;
        }
        if y <= vis_bot {
            last_vis = r + 1;
        } else if found_first {
            break;
        }
        y += rh;
    }
    if !found_first {
        first_vis = total_rows
            .saturating_sub(TABLE_VIRTUAL_OVERSCAN_ROWS)
            .max(1);
        last_vis = total_rows;
    }
    let mut start = first_vis.saturating_sub(TABLE_VIRTUAL_OVERSCAN_ROWS).max(1);
    let mut end = (last_vis + TABLE_VIRTUAL_OVERSCAN_ROWS).min(total_rows);
    if end.saturating_sub(start) > TABLE_VIRTUAL_MAX_MOUNTED_DATA_ROWS {
        end = (start + TABLE_VIRTUAL_MAX_MOUNTED_DATA_ROWS).min(total_rows);
    }
    if end <= start {
        start = 1;
        end = (1 + TABLE_VIRTUAL_INITIAL_DATA_ROWS).min(total_rows);
    }
    (start, end)
}

type RowMountedCallback = Rc<dyn Fn(&ReadingTableCell)>;

struct VirtualTableState {
    media: PreparedMedia,
    cols: usize,
    total_rows: usize,
    virtualized: bool,
    column_widths: Vec<f64>,
    current_width: Cell<i32>,
    code_font_family: RefCell<Option<String>>,
    on_open_link: Option<LinkOpenCallback>,
    on_open_uri: Option<LinkOpenUriCallback>,
    cell_doc_links: Vec<Option<Vec<(String, String)>>>,
    grid: gtk4::Grid,
    top_spacer: Option<gtk4::Box>,
    bottom_spacer: Option<gtk4::Box>,
    row_heights: RefCell<Vec<f64>>,
    window_range: Cell<(usize, usize)>,
    mounted_cells: RefCell<Vec<ReadingTableCell>>,
    on_row_mounted: RefCell<Option<RowMountedCallback>>,
}

impl VirtualTableState {
    fn mount_window(&self, start: usize, end: usize) {
        let mut mounted = self.mounted_cells.borrow_mut();
        // 保留常驻表头（row == 0），卸载旧的数据行控件
        let mut retained_header = Vec::with_capacity(self.cols);
        for cell in mounted.drain(..) {
            if cell.row == 0 {
                retained_header.push(cell);
            } else {
                self.grid.remove(&cell.frame);
            }
        }
        *mounted = retained_header;

        let frame_widths = effective_frame_widths(&self.column_widths, self.current_width.get());
        let mut shared_table_cache: Option<(
            gtk4::TextTagTable,
            crate::platform::style::MaskTagSet,
        )> = None;
        let code_family = self.code_font_family.borrow().clone();
        let on_mount = self.on_row_mounted.borrow().clone();
        let block = &self.media.block;

        for r in start..end {
            let grid_row = if self.virtualized {
                (2 + (r - start)) as i32
            } else {
                r as i32
            };
            for (c, &frame_w) in frame_widths.iter().enumerate().take(self.cols) {
                let cell_idx = r * self.cols + c;
                let Some(cell) = block.cells.get(cell_idx) else {
                    continue;
                };
                let col_w = self.column_widths.get(c).copied().unwrap_or(100.0);
                let align = block.alignments.get(c).copied().unwrap_or(0);
                let cell_math_list = self
                    .media
                    .cell_math
                    .get(cell_idx)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                frame.add_css_class("hortus-table-body-cell");
                if r > 0 && r % 2 == 0 {
                    frame.add_css_class("hortus-table-row-even");
                }
                if self.total_rows > 0 && r == self.total_rows - 1 {
                    frame.add_css_class("hortus-table-last-row");
                }
                frame.set_hexpand(true);
                frame.set_width_request(frame_w);

                let links = self.cell_doc_links.get(cell_idx).and_then(Clone::clone);
                let (content, link_ranges) = build_table_cell_content_widget_with_links(
                    cell,
                    cell_math_list,
                    col_w,
                    align,
                    false,
                    true,
                    false,
                    self.on_open_link.clone(),
                    self.on_open_uri.clone(),
                    links,
                    &mut shared_table_cache,
                );
                if let Some(ref fam) = code_family
                    && let Some(tv) = content.downcast_ref::<gtk4::TextView>()
                {
                    crate::platform::style::apply_tag_table_monospace_family(
                        &tv.buffer().tag_table(),
                        fam,
                    );
                }
                frame.append(&content);
                self.grid.attach(&frame, c as i32, grid_row, 1, 1);
                let rtc = ReadingTableCell {
                    row: r,
                    col: c,
                    frame,
                    content,
                    link_ranges,
                };
                if let Some(ref cb) = on_mount {
                    cb(&rtc);
                }
                mounted.push(rtc);
            }
        }
        self.window_range.set((start, end));
        drop(mounted);
        self.sync_spacers(start, end);
    }

    fn sync_spacers(&self, start: usize, end: usize) {
        if !self.virtualized {
            return;
        }
        let heights = self.row_heights.borrow();
        let top_h: f64 = heights[1..start.min(heights.len())].iter().sum();
        let bot_h: f64 = heights[end.min(heights.len())..].iter().sum();
        if let Some(ref top) = self.top_spacer {
            top.set_height_request(top_h.round().max(0.0) as i32);
            top.set_visible(top_h >= 0.5);
        }
        if let Some(ref bot) = self.bottom_spacer {
            bot.set_height_request(bot_h.round().max(0.0) as i32);
            bot.set_visible(bot_h >= 0.5);
        }
    }

    fn record_allocated_row_heights(&self) {
        if !self.virtualized {
            return;
        }
        let mounted = self.mounted_cells.borrow();
        let mut heights = self.row_heights.borrow_mut();
        for cell in mounted.iter() {
            if cell.col == 0 && cell.row < heights.len() {
                let h = cell.frame.height();
                if h >= 16 {
                    heights[cell.row] = f64::from(h);
                }
            }
        }
    }
}

/// 原生块级表格控件句柄：外层非传播自然宽的横向滚动容器包装 `GtkGrid`。
/// 超过 40 行数据的大表自动启用行窗口视口虚拟化（常驻表头 + 最多 60 行可见缓冲窗口）。
#[derive(Clone)]
pub struct TableBlock {
    root: gtk4::Widget,
    grid: gtk4::Grid,
    state: Rc<VirtualTableState>,
}

pub(crate) fn effective_frame_widths(raw_widths: &[f64], target_width: i32) -> Vec<i32> {
    let cols = raw_widths.len().max(1);
    let target = (target_width.max(160) - 2).max(cols as i32 * 40);
    let base: Vec<f64> = raw_widths
        .iter()
        .map(|&width| width.max(40.0) + 20.0)
        .collect();
    let sum: f64 = base.iter().sum();
    if sum >= f64::from(target) || sum <= 0.0 {
        return base.into_iter().map(|width| width.round() as i32).collect();
    }
    let scale = f64::from(target) / sum;
    let mut widths: Vec<i32> = base
        .iter()
        .map(|&width| (width * scale).floor() as i32)
        .collect();
    let used: i32 = widths.iter().sum();
    if let Some(last) = widths.last_mut() {
        *last += target - used;
    }
    widths
}

impl TableBlock {
    pub fn widget(&self) -> &gtk4::Widget {
        &self.root
    }

    pub fn cells(&self) -> Vec<ReadingTableCell> {
        self.state.mounted_cells.borrow().clone()
    }

    pub(crate) fn set_on_row_mounted(&self, cb: Rc<dyn Fn(&ReadingTableCell)>) {
        *self.state.on_row_mounted.borrow_mut() = Some(cb);
    }

    pub fn is_virtualized(&self) -> bool {
        self.state.virtualized
    }

    #[cfg(test)]
    pub fn total_row_count(&self) -> usize {
        self.state.total_rows
    }

    #[cfg(test)]
    pub fn mounted_data_row_count(&self) -> usize {
        self.state
            .mounted_cells
            .borrow()
            .iter()
            .filter(|c| c.row > 0 && c.col == 0)
            .count()
    }

    #[cfg(test)]
    pub fn mounted_range(&self) -> (usize, usize) {
        self.state.window_range.get()
    }

    #[cfg(test)]
    pub fn update_viewport_window(&self, viewport_top: f64, viewport_height: f64) {
        if !self.state.virtualized {
            return;
        }
        self.state.record_allocated_row_heights();
        let (next_start, next_end) = {
            let heights = self.state.row_heights.borrow();
            compute_table_row_window(&heights, viewport_top, viewport_height)
        };
        if (next_start, next_end) != self.state.window_range.get() {
            self.state.mount_window(next_start, next_end);
        }
    }

    pub fn relayout_to_width(&self, width: f64) {
        let width = width.round().max(160.0) as i32;
        if self.grid.width_request() == width {
            return;
        }
        self.grid.set_width_request(width);
        self.state.current_width.set(width);
        let widths = effective_frame_widths(&self.state.column_widths, width);
        for cell in self.state.mounted_cells.borrow().iter() {
            cell.frame.set_width_request(widths[cell.col]);
        }
    }

    /// 同步更新阅读态富文本表格单元格内行内代码标签的代码等宽字体家族。
    pub fn apply_code_font(&self, family: &str) {
        *self.state.code_font_family.borrow_mut() = Some(family.to_string());
        for cell in self.state.mounted_cells.borrow().iter() {
            if let Some(tv) = cell.content.downcast_ref::<gtk4::TextView>() {
                crate::platform::style::apply_tag_table_monospace_family(
                    &tv.buffer().tag_table(),
                    family,
                );
                tv.queue_draw();
            }
        }
    }

    /// 同步更新当前已挂载表格单元格主题标签表（后续滑窗挂载的新行会自动读取最新主题）。
    pub fn apply_theme(&self, ctx: crate::platform::style::ThemeContext) {
        for cell in self.state.mounted_cells.borrow().iter() {
            if let Some(tv) = cell.content.downcast_ref::<gtk4::TextView>() {
                crate::platform::style::apply_tag_table_theme_with(
                    &tv.buffer().tag_table(),
                    ctx.is_dark,
                    ctx.accent,
                    ctx.high_contrast,
                );
                tv.queue_draw();
            }
        }
    }
}

/// 判断表格单元格是否包含双链或 Markdown 链接。
pub(crate) fn cell_has_links(cell: &LocalTableCell) -> bool {
    cell.source.contains(['[', '<'])
}

/// 纯文本单元格判断：无行内样式、无行内公式、无双链/Markdown 链接时可直接走轻量 `gtk4::Label`。
pub(crate) fn is_plain_table_cell(cell: &LocalTableCell, cell_math: &[PreparedMathBlock]) -> bool {
    cell.runs.iter().all(|r| r.length == 0 || r.mask == 0)
        && cell_math.is_empty()
        && !cell_has_links(cell)
}

/// 构造单个表格单元格的内容控件（供阅读态 `build_table_widget` 与编辑态可视化表格共用，确保双态排版 1:1 一致）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_table_cell_content_widget(
    cell: &LocalTableCell,
    cell_math_list: &[PreparedMathBlock],
    col_w: f64,
    align: u8,
    is_header: bool,
    selectable_plain: bool,
    require_ctrl_for_links: bool,
    on_open_link: Option<LinkOpenCallback>,
    on_open_uri: Option<LinkOpenUriCallback>,
    shared_table_cache: &mut Option<(gtk4::TextTagTable, crate::platform::style::MaskTagSet)>,
) -> gtk4::Widget {
    build_table_cell_content_widget_with_links(
        cell,
        cell_math_list,
        col_w,
        align,
        is_header,
        selectable_plain,
        require_ctrl_for_links,
        on_open_link,
        on_open_uri,
        None,
        shared_table_cache,
    )
    .0
}

#[allow(clippy::too_many_arguments)]
fn build_table_cell_content_widget_with_links(
    cell: &LocalTableCell,
    cell_math_list: &[PreparedMathBlock],
    col_w: f64,
    align: u8,
    is_header: bool,
    selectable_plain: bool,
    require_ctrl_for_links: bool,
    on_open_link: Option<LinkOpenCallback>,
    on_open_uri: Option<LinkOpenUriCallback>,
    markdown_links: Option<Vec<(String, String)>>,
    shared_table_cache: &mut Option<(gtk4::TextTagTable, crate::platform::style::MaskTagSet)>,
) -> (gtk4::Widget, Option<CellLinkRanges>) {
    let is_plain = is_plain_table_cell(cell, cell_math_list);
    if is_plain {
        let lbl = gtk4::Label::new(Some(&cell.text));
        lbl.set_wrap(true);
        lbl.set_wrap_mode(pango::WrapMode::WordChar);
        lbl.set_selectable(selectable_plain);
        lbl.set_hexpand(true);
        lbl.set_xalign(match align {
            1 => 0.5,
            2 => 1.0,
            _ => 0.0,
        });
        lbl.set_justify(match align {
            1 => gtk4::Justification::Center,
            2 => gtk4::Justification::Right,
            _ => gtk4::Justification::Left,
        });
        lbl.set_margin_start(10);
        lbl.set_margin_end(10);
        lbl.set_margin_top(8);
        lbl.set_margin_bottom(8);
        lbl.add_css_class("hortus-table-cell-text");
        if is_header {
            lbl.add_css_class("hortus-table-header");
        }
        return (lbl.upcast(), None);
    }

    let (table, tag_set) = shared_table_cache.get_or_insert_with(|| {
        let tbl = crate::platform::style::create_reading_tag_table();
        let set = crate::platform::style::MaskTagSet::new(&tbl);
        (tbl, set)
    });
    let buf = gtk4::TextBuffer::new(Some(table));
    buf.set_text(&cell.text);
    let cell_mapper = Utf16Mapper::new(&cell.text);

    if is_header {
        let s = buf.start_iter();
        let e = buf.end_iter();
        buf.apply_tag_by_name("strong", &s, &e);
    }
    for run in &cell.runs {
        if run.length == 0 || run.mask == 0 {
            continue;
        }
        let cs = cell_mapper.utf16_to_char(run.start as usize);
        let ce = cell_mapper.utf16_to_char((run.start + run.length) as usize);
        if cs < ce {
            crate::platform::style::apply_mask_tags_cached(
                &buf,
                tag_set,
                &buf.iter_at_offset(cs as i32),
                &buf.iter_at_offset(ce as i32),
                run.mask,
            );
        }
    }

    let tv = gtk4::TextView::builder()
        .buffer(&buf)
        .editable(false)
        .cursor_visible(false)
        .can_focus(selectable_plain)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .justification(match align {
            1 => gtk4::Justification::Center,
            2 => gtk4::Justification::Right,
            _ => gtk4::Justification::Left,
        })
        .left_margin(10)
        .right_margin(10)
        .top_margin(8)
        .bottom_margin(8)
        .build();
    tv.add_css_class("hortus-table-cell-text");
    if is_header {
        tv.add_css_class("hortus-table-header");
    }
    // 不在富文本 TextView 上硬编码 width_request，列宽下限统一由外层 cell frame 承担以杜绝 GTK4 height-for-width 反转告警；仅保留最小行高下限 30px。
    let _ = col_w;
    tv.set_size_request(-1, 30);

    for math_item in cell_math_list {
        let cs = cell_mapper.utf16_to_char(math_item.block.display_start as usize);
        let ce = cell_mapper.utf16_to_char(
            (math_item.block.display_start + math_item.block.display_length) as usize,
        );
        let b0 = cell_mapper.char_to_byte(cs);
        if cell
            .text
            .get(b0..)
            .is_some_and(|s| s.starts_with('\u{fffc}'))
            && ce > cs
        {
            let mut s_it = buf.iter_at_offset(cs as i32);
            let mut e_it = buf.iter_at_offset(ce as i32);
            buf.delete(&mut s_it, &mut e_it);
            let anchor = buf.create_child_anchor(&mut s_it);
            let w: gtk4::Widget = if math_item.math.is_some() {
                build_inline_math_widget(math_item)
            } else {
                let badge = gtk4::Label::new(Some(math_item.block.display_source.trim()));
                badge.add_css_class("hortus-math-inline-fallback");
                badge.add_css_class("monospace");
                badge.set_valign(gtk4::Align::Baseline);
                badge.set_ellipsize(pango::EllipsizeMode::End);
                badge.set_max_width_chars(14);
                badge.set_tooltip_text(Some(
                    math_item
                        .failure
                        .as_deref()
                        .unwrap_or(crate::i18n::tr(crate::i18n::Key::MathSyntaxInvalid)),
                ));
                badge.upcast()
            };
            tv.add_child_at_anchor(&w, &anchor);
        }
    }

    let link_ranges = if cell_has_links(cell) {
        attach_simple_cell_links(
            &tv,
            &cell.text,
            &cell_mapper,
            &cell.runs,
            &cell.source,
            markdown_links.unwrap_or_else(|| markdown_cell_links(&cell.source)),
            require_ctrl_for_links,
            on_open_link,
            on_open_uri,
        )
    } else {
        None
    };

    tv.set_hexpand(true);
    (tv.upcast(), link_ranges)
}

/// 使用内核计算列宽、对齐方式、行内样式及单元格内公式构造原生 `GtkGrid` 表格。
/// 纯文本单元格使用轻量 `gtk4::Label`，富文本/含链接/公式单元格共享一张表级 `TextTagTable`。
pub fn build_table_widget(
    media: &PreparedMedia,
    max_width: f64,
    on_open_link: Option<LinkOpenCallback>,
    on_open_uri: Option<LinkOpenUriCallback>,
    document: Option<&str>,
) -> TableBlock {
    let block = &media.block;
    let cols = block.columns.len().max(1);
    let rows = usize::try_from(block.rows).unwrap_or(0);
    let virtualized = rows > TABLE_VIRTUAL_ROW_THRESHOLD + 1;
    let column_widths: Vec<f64> = (0..cols)
        .map(|col| block.columns.get(col).copied().unwrap_or(100.0).max(40.0))
        .collect();
    let initial_width = max_width.round().max(160.0) as i32;

    let grid = gtk4::Grid::new();
    grid.add_css_class("hortus-table-grid");
    grid.set_column_spacing(0);
    grid.set_row_spacing(0);
    grid.set_hexpand(true);
    grid.set_halign(gtk4::Align::Fill);
    grid.set_width_request(initial_width);

    let mut cell_doc_links: Vec<Option<Vec<(String, String)>>> = vec![None; rows * cols];
    if let Some(document) = document {
        let mapper = Utf16Mapper::new(document);
        let mut source_cursor = mapper.utf16_to_byte(block.source_start as usize);
        let source_limit =
            mapper.utf16_to_byte((block.source_start + block.source_length) as usize);
        for r in 0..rows {
            for c in 0..cols {
                let cell_idx = r * cols + c;
                let Some(cell) = block.cells.get(cell_idx) else {
                    continue;
                };
                if let Some(relative) = document
                    .get(source_cursor..source_limit)
                    .and_then(|s| s.find(&cell.source))
                {
                    let start = source_cursor + relative;
                    source_cursor = start + cell.source.len();
                    if cell_has_links(cell) {
                        cell_doc_links[cell_idx] =
                            Some(markdown_links_in(document, &mapper, start..source_cursor));
                    }
                }
            }
        }
    }

    let frame_widths = effective_frame_widths(&column_widths, initial_width);
    let mut shared_table_cache: Option<(gtk4::TextTagTable, crate::platform::style::MaskTagSet)> =
        None;
    let mut header_cells: Vec<ReadingTableCell> = Vec::with_capacity(cols);
    if rows > 0 {
        for c in 0..cols {
            let Some(cell) = block.cells.get(c) else {
                continue;
            };
            let col_w = column_widths[c];
            let align = block.alignments.get(c).copied().unwrap_or(0);
            let cell_math_list = media.cell_math.get(c).map(Vec::as_slice).unwrap_or(&[]);
            let frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            frame.add_css_class("hortus-table-header-cell");
            if rows == 1 {
                frame.add_css_class("hortus-table-last-row");
            }
            frame.set_hexpand(true);
            frame.set_width_request(frame_widths[c]);
            let links = cell_doc_links.get(c).and_then(Clone::clone);
            let (content, link_ranges) = build_table_cell_content_widget_with_links(
                cell,
                cell_math_list,
                col_w,
                align,
                true,
                true,
                false,
                on_open_link.clone(),
                on_open_uri.clone(),
                links,
                &mut shared_table_cache,
            );
            frame.append(&content);
            grid.attach(&frame, c as i32, 0, 1, 1);
            header_cells.push(ReadingTableCell {
                row: 0,
                col: c,
                frame,
                content,
                link_ranges,
            });
        }
    }

    let (top_spacer, bottom_spacer) = if virtualized {
        let top = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        top.set_visible(false);
        grid.attach(&top, 0, 1, cols as i32, 1);
        let bot = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        bot.set_visible(false);
        grid.attach(&bot, 0, TABLE_VIRTUAL_BOTTOM_SPACER_ROW, cols as i32, 1);
        (Some(top), Some(bot))
    } else {
        (None, None)
    };

    let init_end = if virtualized {
        (1 + TABLE_VIRTUAL_INITIAL_DATA_ROWS).min(rows)
    } else {
        rows
    };
    let state = Rc::new(VirtualTableState {
        media: media.clone(),
        cols,
        total_rows: rows,
        virtualized,
        column_widths,
        current_width: Cell::new(initial_width),
        code_font_family: RefCell::new(None),
        on_open_link,
        on_open_uri,
        cell_doc_links,
        grid: grid.clone(),
        top_spacer,
        bottom_spacer,
        row_heights: RefCell::new(vec![TABLE_VIRTUAL_EST_ROW_HEIGHT; rows]),
        window_range: Cell::new((1.min(rows), 1.min(rows))),
        mounted_cells: RefCell::new(header_cells),
        on_row_mounted: RefCell::new(None),
    });
    if rows > 1 {
        state.mount_window(1, init_end);
    }

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Automatic)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_width(false)
        .propagate_natural_height(true)
        .min_content_width(160)
        .hexpand(true)
        .halign(gtk4::Align::Fill)
        .child(&grid)
        .build();
    scroll.add_css_class("hortus-table-wrap");
    crate::platform::viewport::install_vertical_scroll_passthrough(&scroll);

    if virtualized {
        let bound_adj: Rc<RefCell<Option<(gtk4::Adjustment, glib::SignalHandlerId)>>> =
            Rc::new(RefCell::new(None));
        let bound_map = Rc::clone(&bound_adj);
        let weak_st = Rc::downgrade(&state);
        scroll.connect_map(move |sc| {
            let mut ancestor = sc.parent();
            let mut outer_scroll = None;
            while let Some(w) = ancestor {
                if let Ok(sw) = w.clone().downcast::<gtk4::ScrolledWindow>() {
                    outer_scroll = Some(sw);
                    break;
                }
                ancestor = w.parent();
            }
            let Some(outer) = outer_scroll else { return };
            let adj = outer.vadjustment();
            let sc_weak = sc.downgrade();
            let outer_weak = outer.downgrade();
            let st_weak = weak_st.clone();
            let hid = adj.connect_value_changed(move |a| {
                let (Some(sc), Some(outer), Some(st)) =
                    (sc_weak.upgrade(), outer_weak.upgrade(), st_weak.upgrade())
                else {
                    return;
                };
                if let Some(child) = outer.child()
                    && let Some(pt) =
                        sc.compute_point(&child, &gtk4::graphene::Point::new(0.0, 0.0))
                {
                    let local_top = (a.value() - f64::from(pt.y())).max(0.0);
                    st.record_allocated_row_heights();
                    let (ns, ne) = {
                        let heights = st.row_heights.borrow();
                        compute_table_row_window(&heights, local_top, a.page_size().max(240.0))
                    };
                    if (ns, ne) != st.window_range.get() {
                        st.mount_window(ns, ne);
                    }
                }
            });
            *bound_map.borrow_mut() = Some((adj, hid));
        });
        scroll.connect_unmap(move |_| {
            if let Some((adj, hid)) = bound_adj.borrow_mut().take() {
                adj.disconnect(hid);
            }
        });
    }

    TableBlock {
        root: scroll.upcast(),
        grid,
        state,
    }
}

#[derive(Clone)]
enum CellLinkAction {
    Note(String, Option<String>),
    Uri(String),
}

/// 从单元格 Markdown 源按序提取 `[[target(#heading)?(|alias)?]]` 的真实 `(target, heading)`。
pub fn wikilink_cell_targets(source: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let bytes = source.as_bytes();
    let mut i = 0usize;
    let mut in_code_ticks = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut ticks = 0usize;
            while i + ticks < bytes.len() && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            if in_code_ticks == 0 {
                in_code_ticks = ticks;
            } else if in_code_ticks == ticks {
                in_code_ticks = 0;
            }
            i += ticks;
            continue;
        }
        if in_code_ticks > 0 {
            i += 1;
            continue;
        }
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'!'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'['
            && bytes[i + 2] == b'['
            && let Some(close) = source[i + 3..].find("]]")
        {
            i = i + 3 + close + 2;
            continue;
        }
        if i + 1 < bytes.len()
            && bytes[i] == b'['
            && bytes[i + 1] == b'['
            && let Some(close) = source[i + 2..].find("]]")
        {
            let inner = &source[i + 2..i + 2 + close];
            if !inner.contains('\n') && !inner.trim().is_empty() {
                let target_part = if let Some(pipe) = inner.find('|') {
                    inner[..pipe].strip_suffix('\\').unwrap_or(&inner[..pipe])
                } else {
                    inner
                };
                let (raw_target, raw_heading) = match target_part.split_once('#') {
                    Some((t, h)) => (t.trim(), Some(h.trim())),
                    None => (target_part.trim(), None),
                };
                let heading = raw_heading.filter(|h| !h.is_empty()).map(str::to_string);
                if !raw_target.is_empty() || heading.is_some() {
                    out.push((raw_target.to_string(), heading));
                }
            }
            i = i + 2 + close + 2;
            continue;
        }
        i += 1;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn attach_simple_cell_links(
    tv: &gtk4::TextView,
    text: &str,
    mapper: &Utf16Mapper,
    runs: &[LocalMediaRun],
    source: &str,
    markdown_links: Vec<(String, String)>,
    require_ctrl: bool,
    on_open_link: Option<LinkOpenCallback>,
    on_open_uri: Option<LinkOpenUriCallback>,
) -> Option<CellLinkRanges> {
    let mut link_ranges: Vec<(i32, i32, CellLinkAction)> = Vec::new();
    let mut wiki_targets = wikilink_cell_targets(source).into_iter();
    for run in runs {
        if run.mask & (1 << 18) == 0 {
            continue;
        }
        let cs = mapper.utf16_to_char(run.start as usize);
        let ce = mapper.utf16_to_char((run.start + run.length) as usize);
        let b0 = mapper.char_to_byte(cs);
        let b1 = mapper.char_to_byte(ce);
        if let Some((target, heading)) = wiki_targets.next() {
            link_ranges.push((cs as i32, ce as i32, CellLinkAction::Note(target, heading)));
        } else if let Some(target) = text.get(b0..b1) {
            link_ranges.push((
                cs as i32,
                ce as i32,
                CellLinkAction::Note(target.to_string(), None),
            ));
        }
    }
    let mut search_from = 0usize;
    for (label, destination) in markdown_links {
        let found = text
            .get(search_from..)
            .and_then(|tail| tail.find(&label))
            .map(|pos| (search_from + pos, label.chars().count() as i32))
            .or_else(|| {
                runs.iter()
                    .filter(|run| run.mask & 128 != 0)
                    .find_map(|run| {
                        let first = mapper.utf16_to_char(run.start as usize);
                        let byte = mapper.char_to_byte(first);
                        (byte >= search_from).then(|| {
                            (
                                byte,
                                mapper.utf16_to_char((run.start + run.length) as usize) as i32
                                    - first as i32,
                            )
                        })
                    })
            });
        if let Some((byte_start, length)) = found {
            let char_start = mapper.byte_to_char(byte_start) as i32;
            let char_end = char_start + length;
            search_from = mapper.char_to_byte(char_end as usize);
            if char_end > char_start
                && !link_ranges
                    .iter()
                    .any(|(s, e, _)| char_start >= *s && char_start < *e)
            {
                link_ranges.push((char_start, char_end, CellLinkAction::Uri(destination)));
            }
        }
    }
    if link_ranges.is_empty() {
        return None;
    }
    let plain_ranges: Rc<Vec<(i32, i32)>> =
        Rc::new(link_ranges.iter().map(|(s, e, _)| (*s, *e)).collect());
    let map = Rc::new(link_ranges);
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let tv_weak = tv.downgrade();
    click.connect_pressed(move |gesture, n_press, x, y| {
        if n_press != 1 {
            return;
        }
        if require_ctrl
            && !gesture
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK)
        {
            return;
        }
        let Some(tv) = tv_weak.upgrade() else { return };
        let (bx, by) = tv.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
        let Some(iter) = tv.iter_at_location(bx, by) else {
            return;
        };
        let off = iter.offset();
        let Some((_, _, action)) = map.iter().find(|(s, e, _)| off >= *s && off < *e) else {
            return;
        };
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        match action {
            CellLinkAction::Note(target, heading) => {
                if let Some(ref cb) = on_open_link {
                    cb(target.clone(), heading.clone());
                }
            }
            CellLinkAction::Uri(url) => {
                if let Some(ref cb) = on_open_uri {
                    cb(url.clone());
                }
            }
        }
    });
    tv.add_controller(click);
    Some(plain_ranges)
}

/// Returns the visible label and destination for each Markdown link in a cell.
pub fn markdown_cell_links(source: &str) -> Vec<(String, String)> {
    markdown_links_in(source, &Utf16Mapper::new(source), 0..source.len())
}

const MAX_TABLE_REF_LINK_FALLBACK_BYTES: usize = 512 * 1024;

fn markdown_links_in(
    source: &str,
    mapper: &Utf16Mapper,
    range: std::ops::Range<usize>,
) -> Vec<(String, String)> {
    let mut links = Vec::new();
    let mut after = 0u64;
    let cell_slice = &source[range.clone()];
    let range_start_u16 = mapper.byte_to_utf16(range.start) as u64;
    for (relative, _) in cell_slice
        .char_indices()
        .filter(|(_, ch)| matches!(ch, '[' | '<'))
    {
        let offset = mapper.byte_to_utf16(range.start + relative) as u64;
        if offset < after {
            continue;
        }
        let local_offset = offset.saturating_sub(range_start_u16);
        let hit = hortus_ffi::extract_markdown_link_at_utf16(cell_slice.to_owned(), local_offset)
            .map(|mut h| {
                h.start_utf16 = h.start_utf16.saturating_add(range_start_u16);
                h.end_utf16 = h.end_utf16.saturating_add(range_start_u16);
                h
            })
            .or_else(|| {
                (cell_slice.contains(']') && source.len() <= MAX_TABLE_REF_LINK_FALLBACK_BYTES)
                    .then(|| hortus_ffi::extract_markdown_link_at_utf16(source.to_owned(), offset))
                    .flatten()
            });
        let Some(hit) = hit else {
            continue;
        };
        after = hit.end_utf16;
        let raw = &source
            [mapper.utf16_to_byte(hit.start_utf16 as usize)..mapper.utf16_to_byte(after as usize)];
        let label = if let Some(label) = raw
            .strip_prefix('<')
            .and_then(|text| text.strip_suffix('>'))
        {
            label
        } else if let Some(label) = raw
            .strip_prefix('[')
            .and_then(|text| text.split(']').next())
        {
            label
        } else {
            continue;
        };
        links.push((label.to_owned(), hit.destination));
    }
    links
}

#[cfg(feature = "automation")]
pub fn summarize_media_stats(items: &[PreparedMedia]) -> (usize, usize, usize, usize, usize) {
    let mut tables = 0;
    let mut local_images = 0;
    let mut remote_images = 0;
    let mut sanitized_ext_refs = 0;
    let mut sanitized_scripts = 0;
    for item in items {
        sanitized_ext_refs += item.sanitized_svg_external_refs;
        sanitized_scripts += item.sanitized_svg_scripts;
        if !item.block.columns.is_empty() {
            tables += 1;
        } else if item.reason == "image.remote" {
            remote_images += 1;
        } else if item.texture.is_some() {
            local_images += 1;
        }
    }
    (
        tables,
        local_images,
        remote_images,
        sanitized_ext_refs,
        sanitized_scripts,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_cell_links_extracts_external_targets() {
        let links =
            markdown_cell_links("见 [规范指南](https://example.org) 与 [文档](http://a.example/x)");
        assert_eq!(
            links,
            vec![
                ("规范指南".to_string(), "https://example.org".to_string()),
                ("文档".to_string(), "http://a.example/x".to_string()),
            ]
        );
        assert!(markdown_cell_links("[[内部双链]] 不是外链").is_empty());
        assert_eq!(
            markdown_cell_links("[相对](Assets/a.png)")[0].1,
            "Assets/a.png"
        );
    }

    #[test]
    fn table_cell_classification_routes_100_cells_correctly() {
        let mut plain_count = 0usize;
        let mut rich_count = 0usize;
        for idx in 0..100 {
            let cell = if idx % 10 == 0 {
                LocalTableCell {
                    source: "**粗体** [[页面]]".into(),
                    text: "粗体 页面".into(),
                    runs: vec![LocalMediaRun {
                        start: 0,
                        length: 2,
                        mask: 1,
                    }],
                    math: Vec::new(),
                }
            } else {
                LocalTableCell {
                    source: format!("cell-{idx}"),
                    text: format!("cell-{idx}"),
                    runs: Vec::new(),
                    math: Vec::new(),
                }
            };
            if is_plain_table_cell(&cell, &[]) {
                plain_count += 1;
            } else {
                rich_count += 1;
            }
        }
        assert_eq!(plain_count, 90);
        assert_eq!(rich_count, 10);
    }

    #[test]
    fn image_lru_cache_enforces_capacity_budget_and_clear() {
        let mut cache: ImageLruCache<String> = ImageLruCache::new(64, 64 * 1024 * 1024);
        let mk_key = |i: u64, mtime: u128| ImageCacheKey {
            path: PathBuf::from(format!("/vault/img-{i}.png")),
            modified_nanos: mtime,
            len: 1024,
        };
        for i in 0..70u64 {
            cache.insert(mk_key(i, 1), format!("tex-{i}"), 1024);
        }
        assert_eq!(cache.entries.len(), 64);
        assert!(cache.get(&mk_key(0, 1)).is_none());
        assert_eq!(cache.get(&mk_key(69, 1)).as_deref(), Some("tex-69"));
        // 相同路径 mtime 变化应视为缓存未命中。
        assert!(cache.get(&mk_key(69, 2)).is_none());

        cache.clear();
        assert!(cache.entries.is_empty());
        assert_eq!(cache.total_bytes, 0);

        // 像素总字节预算（64 MiB）驱逐验证。
        let big = 20 * 1024 * 1024;
        for i in 0..5u64 {
            cache.insert(mk_key(i, 10), format!("big-{i}"), big);
        }
        assert!(cache.total_bytes <= 64 * 1024 * 1024);
        assert!(cache.get(&mk_key(0, 10)).is_none());
        assert_eq!(cache.get(&mk_key(4, 10)).as_deref(), Some("big-4"));
    }

    #[test]
    fn table_widget_applies_zebra_last_row_classes_and_rich_min_height() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "table_widget_applies_zebra_last_row_classes_and_rich_min_height",
            || {
                let make_plain = |t: &str| LocalTableCell {
                    source: t.into(),
                    text: t.into(),
                    runs: Vec::new(),
                    math: Vec::new(),
                };
                let rich_cell = LocalTableCell {
                    source: "**加粗** 单元格".into(),
                    text: "加粗 单元格".into(),
                    runs: vec![LocalMediaRun {
                        start: 0,
                        length: 2,
                        mask: 2,
                    }],
                    math: Vec::new(),
                };
                let block = LocalMediaBlock {
                    block_id: 1,
                    source_start: 0,
                    source_length: 100,
                    display_start: 0,
                    display_length: 1,
                    columns: vec![120.0, 140.0],
                    alignments: vec![0, 0],
                    cells: vec![
                        make_plain("列 A"),
                        make_plain("列 B"),
                        make_plain("行 1"),
                        rich_cell,
                        make_plain("行 2"),
                        make_plain("斑马纹"),
                        make_plain("行 3"),
                        make_plain("末行"),
                    ],
                    rows: 4,
                    image_target: String::new(),
                    image_alt: String::new(),
                    image_path: String::new(),
                    image_reason: String::new(),
                    image_wiki: false,
                    image_width: None,
                };
                let media = PreparedMedia {
                    block,
                    texture: None,
                    image_width: 0.0,
                    reason: String::new(),
                    cell_math: vec![Vec::new(); 8],
                    sanitized_svg_external_refs: 0,
                    sanitized_svg_scripts: 0,
                };
                let tbl = build_table_widget(&media, 600.0, None, None, None);
                let scroll = tbl.widget().downcast_ref::<gtk4::ScrolledWindow>().unwrap();
                let viewport = scroll.child().unwrap();
                let grid = viewport
                    .downcast_ref::<gtk4::Grid>()
                    .cloned()
                    .or_else(|| {
                        viewport
                            .downcast_ref::<gtk4::Viewport>()
                            .and_then(|vp| vp.child())
                            .and_then(|c| c.downcast::<gtk4::Grid>().ok())
                    })
                    .expect("expected GtkGrid inside table ScrolledWindow");

                for r in 0..4i32 {
                    for c in 0..2i32 {
                        let frame = grid.child_at(c, r).expect("missing cell frame");
                        assert_eq!(frame.has_css_class("hortus-table-header-cell"), r == 0);
                        assert_eq!(frame.has_css_class("hortus-table-body-cell"), r > 0);
                        assert_eq!(
                            frame.has_css_class("hortus-table-row-even"),
                            r > 0 && r % 2 == 0
                        );
                        assert_eq!(frame.has_css_class("hortus-table-last-row"), r == 3);
                        let inner = frame.first_child().unwrap();
                        if let Some(lbl) = inner.downcast_ref::<gtk4::Label>() {
                            assert_eq!(lbl.margin_start(), 10);
                            assert_eq!(lbl.margin_end(), 10);
                            assert_eq!(lbl.margin_top(), 8);
                            assert_eq!(lbl.margin_bottom(), 8);
                        } else if let Some(tv) = inner.downcast_ref::<gtk4::TextView>() {
                            assert_eq!(tv.left_margin(), 10);
                            assert_eq!(tv.right_margin(), 10);
                            assert_eq!(tv.top_margin(), 8);
                            assert_eq!(tv.bottom_margin(), 8);
                            assert!(
                                tv.size_request().1 >= 30,
                                "rich table cell min_height must be >= 30, got {}",
                                tv.size_request().1
                            );
                        } else {
                            panic!("unexpected table cell child widget");
                        }
                    }
                }
            },
        );
    }

    #[test]
    fn l17b_f21_disguised_png_svg_is_sniffed_and_sanitized() {
        let dir = tempfile::tempdir().unwrap();
        let malicious_svg =
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" onload="alert(1)">
  <script>fetch("https://evil.example/")</script>
  <image href="https://evil.example/track.png" width="10" height="10"/>
  <rect width="32" height="32" fill="#22c55e"/>
</svg>"##;
        let disguised_png = dir.path().join("disguised.png");
        std::fs::write(&disguised_png, malicious_svg).unwrap();
        let (tex, ext_refs, scripts) = decode_local_image_uncached(&disguised_png)
            .expect("sniffed SVG should sanitize and decode");
        assert!(tex.width() > 0 && tex.height() > 0);
        assert!(ext_refs >= 1, "伪装 .png 的 SVG 外部引用必须被清洗");
        assert!(scripts >= 2, "伪装 .png 的 SVG 脚本与事件必须被清洗");

        // 带 UTF-8 BOM + <?xml ...?> + 注释前缀的伪装 .jpg 同样必须嗅探清洗
        let mut bom_svg = vec![0xEF, 0xBB, 0xBF];
        bom_svg.extend_from_slice(b"<?xml version=\"1.0\"?>\n<!-- disguise -->\n");
        bom_svg.extend_from_slice(malicious_svg);
        let disguised_jpg = dir.path().join("bom.jpg");
        std::fs::write(&disguised_jpg, &bom_svg).unwrap();
        let (_, ext2, scr2) = decode_local_image_uncached(&disguised_jpg)
            .expect("BOM SVG should sanitize and decode");
        assert!(ext2 >= 1 && scr2 >= 2);

        // 带前导空白与 XML 注释的伪装 .webp 同样必须嗅探清洗
        let mut comment_svg = b"  \n<!-- disguise -->\n".to_vec();
        comment_svg.extend_from_slice(malicious_svg);
        let disguised_webp = dir.path().join("comment.webp");
        std::fs::write(&disguised_webp, &comment_svg).unwrap();
        let (_, ext3, scr3) = decode_local_image_uncached(&disguised_webp)
            .expect("comment-prefixed SVG should sanitize and decode");
        assert!(ext3 >= 1 && scr3 >= 2);

        // gzip 压缩头伪装图片必须拒绝
        let fake_gz = dir.path().join("packed.png");
        std::fs::write(&fake_gz, [0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00]).unwrap();
        assert!(decode_local_image_uncached(&fake_gz).is_err());
        eprintln!("PASS [non-skipped]: l17b_f21_disguised_png_svg_is_sniffed_and_sanitized");
    }

    #[test]
    fn l17b_f22_table_cell_wikilinks_extract_real_target_and_heading() {
        let targets = wikilink_cell_targets(
            "见 [[RealNote|显示别名]]、`[[CodeIgnore]]`、![[EmbedIgnore]]、[[Guide#安装步骤|点我]] 与 [[EscNote\\|表格管道别名]]",
        );
        assert_eq!(
            targets,
            vec![
                ("RealNote".to_string(), None),
                ("Guide".to_string(), Some("安装步骤".to_string())),
                ("EscNote".to_string(), None),
            ]
        );
        eprintln!(
            "PASS [non-skipped]: l17b_f22_table_cell_wikilinks_extract_real_target_and_heading"
        );
    }
}
