// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Bundled KaTeX TTF font loading and system CJK/UI outline extraction.

use fontdb::{Database, Family, ID, Query, Source, Weight};
use hortus_math::GlyphMetrics;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

const MAX_CACHED_FONT_FILES: usize = 32;
const MAX_FALLBACK_CANDIDATES: usize = 12;
const FALLBACK_FAMILIES: &[&str] = &[
    "STIX Two Math",
    "Apple Symbols",
    "Symbol",
    "DejaVu Sans",
    "Noto Sans Symbols",
    "Noto Sans Symbols 2",
    "Noto Sans Math",
    "Cambria Math",
    "Segoe UI Symbol",
    "Arial Unicode MS",
    "Hiragino Sans",
];
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use tiny_skia::{Path, PathBuilder};
use ttf_parser::{Face, GlyphId, OutlineBuilder};
use unicode_segmentation::UnicodeSegmentation;

type FontBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

struct EmbeddedKatex {
    key: &'static str,
    bytes: &'static [u8],
}

const KATEX_FONTS: [EmbeddedKatex; 20] = [
    EmbeddedKatex {
        key: "AMS-Regular",
        bytes: include_bytes!("../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_AMS-Regular.ttf"),
    },
    EmbeddedKatex {
        key: "Caligraphic-Bold",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Caligraphic-Bold.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Caligraphic-Regular",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Caligraphic-Regular.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Fraktur-Bold",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Fraktur-Bold.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Fraktur-Regular",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Fraktur-Regular.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Main-Bold",
        bytes: include_bytes!("../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Main-Bold.ttf"),
    },
    EmbeddedKatex {
        key: "Main-BoldItalic",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Main-BoldItalic.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Main-Italic",
        bytes: include_bytes!("../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Main-Italic.ttf"),
    },
    EmbeddedKatex {
        key: "Main-Regular",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Main-Regular.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Math-BoldItalic",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Math-BoldItalic.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Math-Italic",
        bytes: include_bytes!("../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Math-Italic.ttf"),
    },
    EmbeddedKatex {
        key: "SansSerif-Bold",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_SansSerif-Bold.ttf"
        ),
    },
    EmbeddedKatex {
        key: "SansSerif-Italic",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_SansSerif-Italic.ttf"
        ),
    },
    EmbeddedKatex {
        key: "SansSerif-Regular",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_SansSerif-Regular.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Script-Regular",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Script-Regular.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Size1-Regular",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Size1-Regular.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Size2-Regular",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Size2-Regular.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Size3-Regular",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Size3-Regular.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Size4-Regular",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Size4-Regular.ttf"
        ),
    },
    EmbeddedKatex {
        key: "Typewriter-Regular",
        bytes: include_bytes!(
            "../../../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Typewriter-Regular.ttf"
        ),
    },
];

/// Embedded SIL Open Font License 1.1 notice for the bundled KaTeX TTF fonts.
pub const KATEX_OFL_NOTICE: &str =
    include_str!("../../../../apps/macos/Resources/Fonts/KaTeX/OFL.txt");

pub fn katex_font_bytes(key: &str) -> Option<&'static [u8]> {
    KATEX_FONTS
        .iter()
        .find(|entry| entry.key == key)
        .map(|entry| entry.bytes)
}

struct LoadedFace {
    data: FontBytes,
    index: u32,
}

/// Shared font loader for shaping and pure-Rust outline rasterization.
pub struct FontAtlas {
    db: Arc<Database>,
    faces: HashMap<ID, LoadedFace>,
    katex_faces: HashMap<&'static str, Face<'static>>,
    files: HashMap<PathBuf, FontBytes>,
    file_order: VecDeque<PathBuf>,
    selections: HashMap<(char, u16, bool), ID>,
    missing_codepoints: HashSet<char>,
    ui: String,
    cjk: String,
    mono: String,
}

static SHARED_FONT_DB: OnceLock<Arc<Database>> = OnceLock::new();
static FONT_WARM_STARTED: AtomicBool = AtomicBool::new(false);

pub fn shared_database_initialized() -> bool {
    SHARED_FONT_DB.get().is_some()
}

pub(crate) fn warm_database_in_background() {
    if SHARED_FONT_DB.get().is_some() || FONT_WARM_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("hortus-tui-fonts".into())
        .spawn(|| {
            let _ = shared_database();
        });
}

pub(crate) fn shared_database() -> Arc<Database> {
    Arc::clone(SHARED_FONT_DB.get_or_init(|| {
        let mut db = Database::new();
        db.load_system_fonts();
        #[cfg(target_os = "android")]
        if db.faces().next().is_none() {
            db.load_fonts_dir("/system/fonts");
        }
        if db.faces().next().is_none() {
            for entry in &KATEX_FONTS {
                db.load_font_data(entry.bytes.to_vec());
            }
        }
        Arc::new(db)
    }))
}

impl FontAtlas {
    pub fn new() -> Self {
        Self::from_database(shared_database())
    }

    pub(crate) fn from_database(db: Arc<Database>) -> Self {
        let find = |names: &[&str]| {
            names
                .iter()
                .find(|name| {
                    db.faces()
                        .any(|f| f.families.iter().any(|(n, _)| n == **name))
                })
                .map(|s| (*s).to_string())
        };
        let ui = find(&[
            ".AppleSystemUIFont",
            "System Font",
            "SF Pro",
            "SF Pro Text",
            "Segoe UI",
            "Cantarell",
            #[cfg(target_os = "android")]
            "Roboto",
            "Noto Sans",
            "DejaVu Sans",
            "Arial",
            "Helvetica Neue",
            "Helvetica",
            "Liberation Sans",
            "PingFang SC",
            "KaTeX_Main",
        ])
        .or_else(|| {
            db.faces()
                .find_map(|f| f.families.first().map(|(n, _)| n.clone()))
        })
        .unwrap_or_default();
        let cjk = find(&[
            "PingFang SC",
            "Noto Sans CJK SC",
            "Noto Sans SC",
            "Hiragino Sans GB",
            "Microsoft YaHei",
        ])
        .unwrap_or_else(|| ui.clone());
        let mono = find(&[
            "Menlo",
            ".AppleSystemUIFontMonospaced",
            "SF Mono",
            "Cascadia Mono",
            "DejaVu Sans Mono",
            "Liberation Mono",
            "KaTeX_Typewriter",
        ])
        .unwrap_or_else(|| ui.clone());
        let katex_faces = KATEX_FONTS
            .iter()
            .filter_map(|entry| Face::parse(entry.bytes, 0).ok().map(|f| (entry.key, f)))
            .collect();
        Self {
            db,
            faces: HashMap::new(),
            katex_faces,
            files: HashMap::new(),
            file_order: VecDeque::new(),
            selections: HashMap::new(),
            missing_codepoints: HashSet::new(),
            ui,
            cjk,
            mono,
        }
    }

    pub fn cached_file_count(&self) -> usize {
        self.files.len()
    }

    fn cache_font_file(&mut self, path: &std::path::Path, data: FontBytes) {
        if self.files.contains_key(path) {
            self.file_order.retain(|p| p != path);
            self.file_order.push_back(path.to_path_buf());
            return;
        }
        while self.files.len() >= MAX_CACHED_FONT_FILES {
            let Some(oldest) = self.file_order.pop_front() else {
                break;
            };
            self.files.remove(&oldest);
        }
        let owned = path.to_path_buf();
        self.files.insert(owned.clone(), data);
        self.file_order.push_back(owned);
    }

    fn load_face_data(&self, id: ID) -> Option<(FontBytes, u32, Option<PathBuf>)> {
        let info = self.db.face(id)?;
        let index = info.index;
        match &info.source {
            Source::Binary(bytes) | Source::SharedFile(_, bytes) => {
                Some((bytes.clone(), index, None))
            }
            Source::File(path) => {
                if let Some(cached) = self.files.get(path) {
                    Some((cached.clone(), index, Some(path.clone())))
                } else {
                    let raw = std::fs::read(path).ok()?;
                    Some((Arc::new(raw), index, Some(path.clone())))
                }
            }
        }
    }

    fn load_face(&mut self, id: ID) -> bool {
        if self.faces.contains_key(&id) {
            return true;
        }
        let Some((data, index, path)) = self.load_face_data(id) else {
            return false;
        };
        if Face::parse(data.as_ref().as_ref(), index).is_err() {
            return false;
        }
        if let Some(path) = path {
            self.cache_font_file(&path, data.clone());
        }
        self.faces.insert(id, LoadedFace { data, index });
        true
    }

    fn face_supports(&mut self, id: ID, ch: char) -> bool {
        if let Some(loaded) = self.faces.get(&id) {
            return face_has_outline(loaded.data.as_ref().as_ref(), loaded.index, ch);
        }
        let Some(info) = self.db.face(id) else {
            return false;
        };
        if is_skipped_fallback_face(&info.post_script_name) {
            return false;
        }
        let Some((data, index, path)) = self.load_face_data(id) else {
            return false;
        };
        if !face_has_outline(data.as_ref().as_ref(), index, ch) {
            return false;
        }
        if let Some(path) = path {
            self.cache_font_file(&path, data.clone());
        }
        self.faces.insert(id, LoadedFace { data, index });
        true
    }

    fn select(&mut self, ch: char, weight: u16, mono: bool) -> Option<ID> {
        if let Some(id) = self.selections.get(&(ch, weight, mono)) {
            return Some(*id);
        }
        if is_non_outline_symbol(ch) || self.missing_codepoints.contains(&ch) {
            return None;
        }
        let primary = if ch.is_ascii() {
            if mono { &self.mono } else { &self.ui }
        } else {
            &self.cjk
        };
        let mut seen = HashSet::new();
        let mut candidates: Vec<ID> = Vec::new();
        let mut push_unique = |id: ID| {
            if seen.insert(id) {
                candidates.push(id);
            }
        };
        for fam in [primary.as_str(), self.ui.as_str(), self.cjk.as_str()] {
            if let Some(id) = self.db.query(&Query {
                families: &[Family::Name(fam)],
                weight: Weight(weight),
                ..Query::default()
            }) {
                push_unique(id);
            }
        }
        let fallback_id = candidates.first().copied();
        let mut selected = candidates
            .into_iter()
            .find(|id| self.face_supports(*id, ch));
        if selected.is_none() {
            let mut others: Vec<ID> = Vec::new();
            for fam in FALLBACK_FAMILIES {
                if others.len() >= MAX_FALLBACK_CANDIDATES {
                    break;
                }
                if let Some(id) = self.db.query(&Query {
                    families: &[Family::Name(fam)],
                    weight: Weight(400),
                    ..Query::default()
                }) && seen.insert(id)
                {
                    let skip = self
                        .db
                        .face(id)
                        .is_some_and(|f| is_skipped_fallback_face(&f.post_script_name));
                    if !skip {
                        others.push(id);
                    }
                }
            }
            selected = others.into_iter().find(|id| self.face_supports(*id, ch));
            if selected.is_none() {
                self.missing_codepoints.insert(ch);
            }
        }
        let id = selected.or(fallback_id)?;
        if !self.load_face(id) {
            return None;
        }
        self.selections.insert((ch, weight, mono), id);
        Some(id)
    }

    /// Computes normalized (em-unit) fallback glyph metrics for `hortus-math`.
    pub fn measure_math_fallback(&mut self, ch: char) -> GlyphMetrics {
        let Some(id) = self.select(ch, 400, false) else {
            return GlyphMetrics {
                width: if ch.is_ascii() { 0.6 } else { 1.0 },
                height: 0.8,
                depth: 0.2,
            };
        };
        let loaded = &self.faces[&id];
        let Ok(face) = Face::parse(loaded.data.as_ref().as_ref(), loaded.index) else {
            return GlyphMetrics {
                width: 1.0,
                height: 0.8,
                depth: 0.2,
            };
        };
        let upem = f64::from(face.units_per_em()).max(1.0);
        let glyph = face.glyph_index(ch).unwrap_or(GlyphId(0));
        let advance = f64::from(face.glyph_hor_advance(glyph).unwrap_or(face.units_per_em()));
        if let Some(bbox) = face.glyph_bounding_box(glyph) {
            let height = (f64::from(bbox.y_max) / upem).max(0.0);
            let depth = (-f64::from(bbox.y_min) / upem).max(0.0);
            GlyphMetrics {
                width: (advance / upem).max(0.0),
                height,
                depth,
            }
        } else {
            GlyphMetrics {
                width: (advance / upem).max(0.0),
                height: (f64::from(face.ascender()) / upem).max(0.0),
                depth: (-f64::from(face.descender()) / upem).max(0.0),
            }
        }
    }

    /// Builds a filled outline path for a single math glyph (either KaTeX or system fallback).
    pub fn math_glyph_path(
        &mut self,
        font_key: &str,
        codepoint: u32,
        fallback: bool,
        origin_x: f32,
        baseline_y: f32,
        size_px: f32,
    ) -> Option<Path> {
        let ch = char::from_u32(codepoint)?;
        if !fallback && let Some(face) = self.katex_faces.get(font_key) {
            let glyph = face.glyph_index(ch)?;
            if glyph.0 != 0 {
                return build_glyph_path(face, glyph, origin_x, baseline_y, size_px);
            }
        }
        let id = self.select(ch, 400, false)?;
        let loaded = &self.faces[&id];
        let face = Face::parse(loaded.data.as_ref().as_ref(), loaded.index).ok()?;
        let glyph = face.glyph_index(ch)?;
        build_glyph_path(&face, glyph, origin_x, baseline_y, size_px)
    }

    /// Shapes a diagram text span and returns glyph outline paths scaled to `font_size_px`.
    pub fn shape_text_paths(
        &mut self,
        text: &str,
        baseline_x: f32,
        baseline_y: f32,
        font_size_px: f32,
        weight: u16,
        mono: bool,
    ) -> Vec<Path> {
        let mut groups: Vec<(ID, String)> = Vec::new();
        for grapheme in text.graphemes(true) {
            let Some(ch) = grapheme.chars().next() else {
                continue;
            };
            let Some(id) = self.select(ch, weight, mono) else {
                continue;
            };
            if let Some((_, buf)) = groups.last_mut().filter(|(last_id, _)| *last_id == id) {
                buf.push_str(grapheme);
            } else {
                groups.push((id, grapheme.to_owned()));
            }
        }
        let mut paths = Vec::new();
        let mut pen_x = baseline_x;
        for (id, run_text) in groups {
            let loaded = &self.faces[&id];
            let Some(mut hb_face) =
                rustybuzz::Face::from_slice(loaded.data.as_ref().as_ref(), loaded.index)
            else {
                continue;
            };
            hb_face.set_variations(&[
                rustybuzz::Variation {
                    tag: rustybuzz::ttf_parser::Tag::from_bytes(b"wght"),
                    value: f32::from(weight),
                },
                rustybuzz::Variation {
                    tag: rustybuzz::ttf_parser::Tag::from_bytes(b"opsz"),
                    value: font_size_px,
                },
            ]);
            let upem = (hb_face.units_per_em() as f32).max(1.0);
            let scale = font_size_px / upem;
            let mut buffer = rustybuzz::UnicodeBuffer::new();
            buffer.push_str(&run_text);
            buffer.guess_segment_properties();
            let output = rustybuzz::shape(&hb_face, &[], buffer);
            let infos = output.glyph_infos();
            let positions = output.glyph_positions();
            for (info, pos) in infos.iter().zip(positions.iter()) {
                let gx = pen_x + pos.x_offset as f32 * scale;
                let gy = baseline_y - pos.y_offset as f32 * scale;
                let mut builder = PathSink {
                    pb: PathBuilder::new(),
                    ox: gx,
                    oy: gy,
                    scale,
                };
                if hb_face
                    .outline_glyph(GlyphId(info.glyph_id as u16), &mut builder)
                    .is_some()
                    && let Some(path) = builder.pb.finish()
                {
                    paths.push(path);
                }
                pen_x += pos.x_advance as f32 * scale;
            }
        }
        paths
    }
}

impl Default for FontAtlas {
    fn default() -> Self {
        Self::new()
    }
}

struct NullOutline;

fn is_non_outline_symbol(ch: char) -> bool {
    matches!(
        ch as u32,
        0x200D | 0xFE0E..=0xFE0F | 0x1F000..=0x1FAFF | 0x1FC00..=0x1FFFD | 0xE0020..=0xE007F
    )
}

fn is_skipped_fallback_face(post_script_name: &str) -> bool {
    post_script_name.contains("LastResort") || post_script_name.contains("Emoji")
}

fn face_has_outline(data: &[u8], index: u32, ch: char) -> bool {
    let Ok(face) = Face::parse(data, index) else {
        return false;
    };
    let Some(glyph) = face.glyph_index(ch) else {
        return false;
    };
    if glyph.0 == 0 {
        return false;
    }
    if ch.is_whitespace() {
        return true;
    }
    let mut probe = NullOutline;
    face.outline_glyph(glyph, &mut probe).is_some()
}

impl OutlineBuilder for NullOutline {
    fn move_to(&mut self, _x: f32, _y: f32) {}
    fn line_to(&mut self, _x: f32, _y: f32) {}
    fn quad_to(&mut self, _x1: f32, _y1: f32, _x: f32, _y: f32) {}
    fn curve_to(&mut self, _x1: f32, _y1: f32, _x2: f32, _y2: f32, _x: f32, _y: f32) {}
    fn close(&mut self) {}
}

struct PathSink {
    pb: PathBuilder,
    ox: f32,
    oy: f32,
    scale: f32,
}

impl OutlineBuilder for PathSink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb
            .move_to(self.ox + x * self.scale, self.oy - y * self.scale);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.pb
            .line_to(self.ox + x * self.scale, self.oy - y * self.scale);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.pb.quad_to(
            self.ox + x1 * self.scale,
            self.oy - y1 * self.scale,
            self.ox + x * self.scale,
            self.oy - y * self.scale,
        );
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.pb.cubic_to(
            self.ox + x1 * self.scale,
            self.oy - y1 * self.scale,
            self.ox + x2 * self.scale,
            self.oy - y2 * self.scale,
            self.ox + x * self.scale,
            self.oy - y * self.scale,
        );
    }

    fn close(&mut self) {
        self.pb.close();
    }
}

fn build_glyph_path(
    face: &Face<'_>,
    glyph: GlyphId,
    origin_x: f32,
    baseline_y: f32,
    size_px: f32,
) -> Option<Path> {
    let upem = f32::from(face.units_per_em()).max(1.0);
    let mut sink = PathSink {
        pb: PathBuilder::new(),
        ox: origin_x,
        oy: baseline_y,
        scale: size_px / upem,
    };
    face.outline_glyph(glyph, &mut sink)?;
    sink.pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_and_cjk_headings_produce_glyph_outlines() {
        let mut atlas = FontAtlas::new();
        let latin = atlas.shape_text_paths("Hortus", 0.0, 20.0, 21.0, 650, false);
        assert!(
            latin.len() >= 6,
            "expected outline paths for Hortus heading, got {}",
            latin.len()
        );
        let cjk = atlas.shape_text_paths("本地文件夹", 0.0, 20.0, 15.0, 400, false);
        assert!(
            cjk.len() >= 5,
            "expected outline paths for CJK label, got {}",
            cjk.len()
        );
    }
}
