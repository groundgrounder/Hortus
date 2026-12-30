use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use hortus_document::code_syntax::SyntaxTokenKind;
use hortus_document::table_model::source_width;
use hortus_tui::app::{build_frame_layout, handle_key};
use hortus_tui::i18n::Lang;
use hortus_tui::layout::{RowKind, VisualLayout};
use hortus_tui::protocol::Proto;
use hortus_tui::raster::Rasterizer;
use hortus_tui::render::{FileSwitcherState, content_geometry, render_frame};
use hortus_tui::session::{DocSession, Mode};
use hortus_tui::theme::{CATPPUCCIN_MOCHA, Palette, resolve_theme};
use ratatui_core::backend::TestBackend;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::Color;
use ratatui_core::terminal::Terminal;
use std::collections::BTreeSet;
use std::fs;

struct Harness {
    session: DocSession,
    rasterizer: Rasterizer,
    switcher: FileSwitcherState,
    toast: Option<String>,
    palette: Palette,
    proto: Proto,
    lang: Lang,
    cols: u16,
    rows: u16,
    terminal: Terminal<TestBackend>,
    last_layout: Option<VisualLayout>,
}

impl Harness {
    fn new(session: DocSession, palette: Palette, cols: u16, rows: u16) -> Self {
        Self {
            session,
            rasterizer: Rasterizer::new(),
            switcher: FileSwitcherState::default(),
            toast: None,
            palette,
            proto: Proto::Ascii,
            lang: Lang::Zh,
            cols,
            rows,
            terminal: Terminal::new(TestBackend::new(cols, rows)).unwrap(),
            last_layout: None,
        }
    }

    fn frame(&mut self) {
        let area = Rect::new(0, 0, self.cols, self.rows);
        let (_, content_w, viewport_rows) = content_geometry(area);
        let layout = build_frame_layout(
            &mut self.session,
            self.proto,
            self.lang,
            &self.palette,
            &mut self.rasterizer,
            content_w as usize,
            viewport_rows as usize,
        );
        let session = &self.session;
        let palette = &self.palette;
        let switcher = &self.switcher;
        let toast = self.toast.as_deref();
        let lang = self.lang;
        let proto = self.proto;
        self.terminal
            .draw(|frame| {
                render_frame(
                    frame, session, &layout, palette, lang, proto, toast, switcher,
                );
            })
            .unwrap();
        self.last_layout = Some(layout);
    }

    fn press(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        let area = Rect::new(0, 0, self.cols, self.rows);
        let (_, content_w, viewport_rows) = content_geometry(area);
        let layout = self.last_layout.take().expect("frame before key");
        handle_key(
            KeyEvent::new(code, modifiers),
            &mut self.session,
            &layout,
            &mut self.rasterizer,
            self.proto,
            self.lang,
            &self.palette,
            content_w as usize,
            viewport_rows as usize,
            &mut self.switcher,
            &mut self.toast,
        );
        self.last_layout = Some(layout);
    }

    fn buffer(&self) -> &Buffer {
        self.terminal.backend().buffer()
    }

    fn buffer_text(&self) -> String {
        let buf = self.buffer();
        let area = buf.area();
        let mut out = String::new();
        for y in area.y..area.bottom() {
            let mut x = area.x;
            while x < area.right() {
                let sym = buf.cell((x, y)).map_or(" ", |c| c.symbol());
                out.push_str(sym);
                x += hortus_tui::layout::grapheme_width(sym).max(1) as u16;
            }
            out.push('\n');
        }
        out
    }

    fn type_str(&mut self, s: &str) {
        for ch in s.chars() {
            self.press(KeyCode::Char(ch), KeyModifiers::empty());
        }
    }
}

#[test]
fn booktabs_table_in_cell_edit_tab_append_pipe_escape_and_save() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("table.md");
    let md = "\
前言行

| 项目 | 对齐 | 说明 |
| :--- | :---: | ---: |
| 渲染 | 中 | 旧值 |

结尾行
";
    fs::write(&file, md).unwrap();

    let mut session = DocSession::open(&file, Some(Mode::Edit)).unwrap();
    session.set_cursor_1based(5, 3); // row 1 ("渲染"), col 0
    let mut h = Harness::new(session, CATPPUCCIN_MOCHA.clone(), 100, 24);
    h.frame();

    let rendered = h.buffer_text();
    assert!(
        rendered.contains('─'),
        "missing booktabs horizontal rule:\n{rendered}"
    );
    assert!(
        !rendered.contains("| --- |"),
        "raw GFM delimiter leaked:\n{rendered}"
    );
    assert!(
        !rendered.contains(":---"),
        "raw alignment marker leaked:\n{rendered}"
    );
    for box_ch in ['┌', '┬', '┐', '│', '└', '┴', '┘', '├', '┼', '┤'] {
        assert!(
            !rendered.contains(box_ch),
            "forbidden box-drawing char {box_ch:?} in:\n{rendered}"
        );
    }

    // Active cell carries focus_bg while table keeps doc_bg outside it.
    let has_focus_bg = (0..h.rows)
        .flat_map(|y| (0..h.cols).map(move |x| (x, y)))
        .any(|(x, y)| {
            h.buffer()
                .cell((x, y))
                .is_some_and(|c| c.bg == CATPPUCCIN_MOCHA.focus_bg_color())
        });
    assert!(has_focus_bg, "focused table cell must use focus_bg");

    // Tab across cells: (1,0) -> (1,1) -> (1,2) -> Tab at last cell appends new row (2,0).
    h.press(KeyCode::Tab, KeyModifiers::empty());
    h.frame();
    h.press(KeyCode::Tab, KeyModifiers::empty());
    h.frame();
    // Edit cell (1,2) with Chinese, spaces, Emoji, and unescaped '|'.
    h.press(KeyCode::End, KeyModifiers::empty());
    h.type_str(" 中文 | 🚀");
    h.frame();
    let mid_rendered = h.buffer_text();
    assert!(
        mid_rendered.contains("旧值 中文 | 🚀"),
        "display cell should show unescaped '|':\n{mid_rendered}"
    );
    assert!(
        !mid_rendered.contains(r"\|"),
        "display must not expose raw escape"
    );

    // Shift+Tab moves back to (1,1), then Tab twice returns to (1,2), then Tab appends row 2.
    h.press(KeyCode::BackTab, KeyModifiers::SHIFT);
    h.frame();
    h.press(KeyCode::Tab, KeyModifiers::empty());
    h.frame();
    h.press(KeyCode::Tab, KeyModifiers::empty());
    h.frame();
    h.type_str("新项");
    h.frame();

    // Test char-by-char trailing space merging: "新项" + " " + "A" -> "新项 A".
    h.type_str(" A");
    h.frame();

    // Up arrow moves back to (1,0), Up to header (0,0), Up exits table to line above.
    h.press(KeyCode::Up, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.session.cursor.line, 4);
    h.press(KeyCode::Up, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.session.cursor.line, 2);
    h.press(KeyCode::Up, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.session.cursor.line, 1);

    // Jump into last row and press Down twice -> exits table to "结尾行".
    h.session.set_cursor_1based(6, 3);
    h.frame();
    h.press(KeyCode::Down, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.session.cursor.line, 6);

    // Switch to Source mode and verify aligned GFM pipes and escaped '\|'.
    h.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.session.mode, Mode::Source);
    let src = h.session.text();
    let table_lines: Vec<&str> = src
        .lines()
        .filter(|l| l.trim_start().starts_with('|'))
        .collect();
    assert_eq!(
        table_lines.len(),
        4,
        "expected header + delim + 2 rows:\n{src}"
    );
    let w = source_width(table_lines[0]);
    for line in &table_lines {
        assert_eq!(
            source_width(line),
            w,
            "table not double-width aligned:\n{src}"
        );
    }
    assert!(
        src.contains(r"旧值 中文 \| 🚀"),
        "pipe must escape to \\|:\n{src}"
    );
    assert!(
        src.contains("新项 A"),
        "space typing must not vanish:\n{src}"
    );

    // Atomic save leaves zero hidden files in directory.
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(!h.session.dirty);
    assert_eq!(fs::read_to_string(&file).unwrap(), src);
    let entries: BTreeSet<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, BTreeSet::from(["table.md".to_owned()]));
}

#[test]
fn fenced_code_block_hides_fences_highlights_syntax_auto_indents_and_expands_collision() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("code.md");
    let md = "\
上方段落

```rust
fn main() {
    let msg = \"你好\";
}
```

下方段落
";
    fs::write(&file, md).unwrap();

    let mut session = DocSession::open(&file, Some(Mode::Edit)).unwrap();
    session.set_cursor_1based(5, 5); // inside `    let msg = "你好";`
    let mut h = Harness::new(session, CATPPUCCIN_MOCHA.clone(), 100, 24);
    h.frame();

    let text = h.buffer_text();
    assert!(
        !text.contains("```"),
        "fences must remain hidden in Edit mode:\n{text}"
    );
    assert!(
        text.contains("rust"),
        "language label must be shown:\n{text}"
    );

    // Verify syntax colors are actually painted on the code surface.
    let mut seen_fg = std::collections::HashSet::new();
    for y in 0..h.rows.saturating_sub(1) {
        for x in 0..h.cols {
            let cell = h.buffer().cell((x, y)).unwrap();
            if cell.bg == CATPPUCCIN_MOCHA.mantle_bg_color() {
                seen_fg.insert(cell.fg);
            }
        }
    }
    assert!(
        seen_fg.contains(&CATPPUCCIN_MOCHA.syntax_color(SyntaxTokenKind::Keyword)),
        "expected keyword color inside rust block"
    );
    assert!(
        seen_fg.contains(&CATPPUCCIN_MOCHA.syntax_color(SyntaxTokenKind::String)),
        "expected string color inside rust block"
    );

    // Enter inherits 4-space leading indent, then a fence-like line triggers collision expansion.
    h.press(KeyCode::End, KeyModifiers::empty());
    h.frame();
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    h.type_str("let nested = 1;");
    h.frame();
    assert!(
        h.session.text().contains("    let nested = 1;"),
        "expected 4-space auto indent:\n{}",
        h.session.text()
    );
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    h.type_str("```");
    h.frame();
    assert!(
        h.session.text().contains("````rust"),
        "fence collision must auto-expand opening fence:\n{}",
        h.session.text()
    );
    assert!(
        h.session.text().contains("\n````\n"),
        "fence collision must auto-expand closing fence:\n{}",
        h.session.text()
    );
    assert!(
        h.last_layout
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .any(|r| matches!(r.kind, RowKind::CodeSurface { .. }))
    );

    // Up from first body line exits above hidden opening fence.
    h.session.set_cursor_1based(4, 1);
    h.frame();
    h.press(KeyCode::Up, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.session.cursor.line, 1);

    // Down from last body line skips the hidden closing fence to the blank line, then "下方段落".
    let last_body_1 = h
        .session
        .text()
        .lines()
        .position(|l| l.trim() == "}")
        .unwrap()
        + 1;
    h.session.set_cursor_1based(last_body_1, 1);
    h.frame();
    h.press(KeyCode::Down, KeyModifiers::empty());
    h.frame();
    let after_fence_text = h.session.text();
    let after_fence_line = after_fence_text.lines().nth(h.session.cursor.line).unwrap();
    assert_eq!(after_fence_line, "");
    h.press(KeyCode::Down, KeyModifiers::empty());
    h.frame();
    let after_text = h.session.text();
    let after_line = after_text.lines().nth(h.session.cursor.line).unwrap();
    assert_eq!(after_line, "下方段落");
}

#[test]
fn standalone_toml_gets_syntax_highlighting_and_ansi_theme_avoids_rgb() {
    let dir = tempfile::tempdir().unwrap();
    let toml_file = dir.path().join("custom.toml");
    fs::write(
        &toml_file,
        "inherits = \"kanagawa_wave\"\n\"ui.background\" = { bg = \"bg\" }\n[palette]\nbg = \"#1F1F28\"\n",
    )
    .unwrap();

    // Truecolor preset highlights TOML tokens.
    let session = DocSession::open(&toml_file, Some(Mode::Read)).unwrap();
    assert_eq!(session.syntax_lang.as_deref(), Some("toml"));
    let mut h = Harness::new(session, CATPPUCCIN_MOCHA.clone(), 100, 16);
    h.frame();
    let mut fg_set = std::collections::HashSet::new();
    for y in 0..4u16 {
        for x in 0..h.cols {
            fg_set.insert(h.buffer().cell((x, y)).unwrap().fg);
        }
    }
    assert!(fg_set.contains(&CATPPUCCIN_MOCHA.syntax_color(SyntaxTokenKind::Attribute)));
    assert!(fg_set.contains(&CATPPUCCIN_MOCHA.syntax_color(SyntaxTokenKind::String)));
    assert!(fg_set.contains(&CATPPUCCIN_MOCHA.syntax_color(SyntaxTokenKind::Type)));

    // ANSI theme emits zero Color::Rgb cells anywhere in the frame.
    let ansi = resolve_theme(Some("ansi"), None).palette;
    let session_ansi = DocSession::open(&toml_file, Some(Mode::Edit)).unwrap();
    let mut h_ansi = Harness::new(session_ansi, ansi, 100, 16);
    h_ansi.frame();
    for y in 0..h_ansi.rows {
        for x in 0..h_ansi.cols {
            let cell = h_ansi.buffer().cell((x, y)).unwrap();
            assert!(
                !matches!(cell.fg, Color::Rgb(_, _, _)),
                "ansi fg leaked RGB at ({x},{y}): {:?}",
                cell.fg
            );
            assert!(
                !matches!(cell.bg, Color::Rgb(_, _, _)),
                "ansi bg leaked RGB at ({x},{y}): {:?}",
                cell.bg
            );
        }
    }
    assert!(h_ansi.buffer_text().contains("ansi  UTF-8  "));
}

#[test]
fn rasterized_theme_pngs_match_palette_pixels_without_outer_borders() {
    let cfg_dir = tempfile::tempdir().unwrap();
    let themes_dir = cfg_dir.path().join("themes");
    fs::create_dir_all(&themes_dir).unwrap();
    fs::write(
        cfg_dir.path().join("config.toml"),
        "font_size = 15.0\n[tui]\ntheme = \"custom\"\n",
    )
    .unwrap();
    fs::write(
        themes_dir.join("custom.toml"),
        r##"
inherits = "kanagawa_wave"
"ui.background" = { bg = "bg" }
"ui.panel" = { bg = "mantle" }
"ui.text" = "fg"
"ui.selection" = { fg = "accent" }
"markup.heading" = { fg = "heading", modifiers = ["bold"] }
"markup.link.url" = { fg = "link" }
"keyword" = "keyword"
"function" = "func"
"string" = "str_col"
"constant.numeric" = "num"

[palette]
bg = "#142028"
mantle = "#101820"
fg = "#E6EDF3"
accent = "#58A6FF"
heading = "#D2A8FF"
link = "#79C0FF"
keyword = "#FF7B72"
func = "#79C0FF"
str_col = "#A5D6FF"
num = "#FFA657"
"##,
    )
    .unwrap();

    let cases = [
        (
            "catppuccin_latte",
            resolve_theme(Some("catppuccin_latte"), Some(cfg_dir.path())).palette,
        ),
        (
            "gruvbox_dark_medium",
            resolve_theme(Some("gruvbox_dark_medium"), Some(cfg_dir.path())).palette,
        ),
        ("custom", resolve_theme(None, Some(cfg_dir.path())).palette),
    ];

    let mermaid_src = "flowchart LR\n  A[本地文件夹] --> B[文档会话]\n  B --> C[终端内联]";
    let math_src =
        r"L(\theta) = \sum_{i=1}^{n} w_i \cdot \nabla f_i(\theta) + \lambda \|\theta\|_2^2";
    let export_dir = std::env::var_os("HORTUS_TUI_EVIDENCE_DIR").map(std::path::PathBuf::from);
    if let Some(dir) = &export_dir {
        fs::create_dir_all(dir).unwrap();
    }

    let mut raster = Rasterizer::new();
    for (label, palette) in &cases {
        let diag = raster
            .rasterize_mermaid(mermaid_src, 640.0, palette)
            .unwrap();
        let math = raster.rasterize_math(math_src, true, palette).unwrap();

        let assert_bg_and_no_border =
            |img: &hortus_tui::raster::RasterImage, bg: hortus_tui::theme::Rgb| {
                let w = img.width_px as usize;
                let h = img.height_px as usize;
                let is_bg = |x: usize, y: usize| {
                    let idx = (y * w + x) * 4;
                    img.rgba[idx].abs_diff(bg.r) <= 3
                        && img.rgba[idx + 1].abs_diff(bg.g) <= 3
                        && img.rgba[idx + 2].abs_diff(bg.b) <= 3
                };
                assert!((0..w).filter(|&x| is_bg(x, 0)).count() * 100 / w >= 90);
                assert!((0..w).filter(|&x| is_bg(x, h - 1)).count() * 100 / w >= 90);
                assert!((0..h).filter(|&y| is_bg(0, y)).count() * 100 / h >= 90);
                assert!((0..h).filter(|&y| is_bg(w - 1, y)).count() * 100 / h >= 90);
            };
        let has_color =
            |img: &hortus_tui::raster::RasterImage, c: hortus_tui::theme::Rgb, tol: u8| {
                img.rgba.chunks_exact(4).any(|px| {
                    px[0].abs_diff(c.r) <= tol
                        && px[1].abs_diff(c.g) <= tol
                        && px[2].abs_diff(c.b) <= tol
                })
            };

        assert_bg_and_no_border(&diag, palette.doc_bg);
        assert!(
            has_color(&diag, palette.node_bg, 3),
            "{label} diagram missing node_bg"
        );
        assert_bg_and_no_border(&math, palette.doc_bg);
        assert!(
            has_color(&math, palette.math_fg, 4),
            "{label} math missing math_fg"
        );

        if let Some(dir) = &export_dir {
            fs::write(dir.join(format!("mermaid-{label}-2x.png")), &diag.png).unwrap();
            fs::write(dir.join(format!("math-{label}-2x.png")), &math.png).unwrap();
        }
    }
}
