mod common;

use common::{FORBIDDEN_BOX_CHARS, WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::InMemoryApiSecretStore;
use hortus_document::code_syntax::SyntaxTokenKind;
use hortus_document::table_model::source_width;
use hortus_tui::doc::Mode;
use hortus_tui::doc::layout::RowKind;
use hortus_tui::graphics::{RasterImage, Rasterizer};
use hortus_tui::i18n::Lang;
use hortus_tui::theme::{CATPPUCCIN_MOCHA, Rgb, resolve_theme};
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::{LiveApiConnectionTester, OpenOptions, Workspace, WorkspaceEnv};
use ratatui_core::style::Color;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

fn decode_png_rgba(png_bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    let mut reader = decoder.read_info().expect("valid PNG header");
    let mut buf = vec![0; reader.output_buffer_size().expect("PNG buffer size")];
    let info = reader.next_frame(&mut buf).expect("decoded PNG frame");
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

fn open_harness(
    path: &Path,
    mode: Mode,
    theme: Option<&str>,
    cols: u16,
    rows: u16,
) -> WorkspaceHarness {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open(
        path,
        OpenOptions {
            mode: Some(mode),
            proto_arg: Some(ProtoArg::Ascii),
            theme: theme.map(str::to_owned),
            lang: Lang::Zh,
        },
        env,
    )
    .unwrap();
    WorkspaceHarness::new(ws, cols, rows)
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

    let mut h = open_harness(&file, Mode::Edit, None, 100, 24);
    h.ws.active_session_mut().set_cursor_1based(5, 3);
    h.frame();

    let rendered = h.buffer_text();
    assert!(rendered.contains('─'), "missing booktabs horizontal rule");
    assert!(!rendered.contains("| --- |"));
    assert!(!rendered.contains(":---"));
    for box_ch in FORBIDDEN_BOX_CHARS {
        assert!(!rendered.contains(box_ch), "forbidden box char {box_ch:?}");
    }

    let has_focus_bg = (0..h.rows)
        .flat_map(|y| (0..h.cols).map(move |x| (x, y)))
        .any(|(x, y)| {
            h.buffer()
                .cell((x, y))
                .is_some_and(|c| c.bg == CATPPUCCIN_MOCHA.focus_bg_color())
        });
    assert!(has_focus_bg, "focused table cell must use focus_bg");

    h.press(KeyCode::Tab, KeyModifiers::empty());
    h.frame();
    h.press(KeyCode::Tab, KeyModifiers::empty());
    h.frame();
    h.press(KeyCode::End, KeyModifiers::empty());
    h.type_str(" 中文 | 🚀");
    h.frame();
    let mid_rendered = h.buffer_text();
    assert!(mid_rendered.contains("旧值 中文 | 🚀"));
    assert!(!mid_rendered.contains(r"\|"));

    h.press(KeyCode::BackTab, KeyModifiers::SHIFT);
    h.frame();
    h.press(KeyCode::Tab, KeyModifiers::empty());
    h.frame();
    h.press(KeyCode::Tab, KeyModifiers::empty());
    h.frame();
    h.type_str("新项 A");
    h.frame();

    h.press(KeyCode::Up, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_session().cursor.line, 4);
    h.press(KeyCode::Up, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_session().cursor.line, 2);
    h.press(KeyCode::Up, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_session().cursor.line, 1);

    h.ws.active_session_mut().set_cursor_1based(6, 3);
    h.frame();
    h.press(KeyCode::Down, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_session().cursor.line, 6);

    h.press(KeyCode::Char('/'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.active_session().mode, Mode::Source);
    let src = h.ws.active_session().text();
    let table_lines: Vec<&str> = src
        .lines()
        .filter(|l| l.trim_start().starts_with('|'))
        .collect();
    assert_eq!(table_lines.len(), 4);
    let w = source_width(table_lines[0]);
    for line in &table_lines {
        assert_eq!(source_width(line), w);
    }
    assert!(src.contains(r"旧值 中文 \| 🚀"));
    assert!(src.contains("新项 A"));

    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(!h.ws.active_session().dirty);
    assert_eq!(fs::read_to_string(&file).unwrap(), src.as_ref());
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

    let mut h = open_harness(&file, Mode::Edit, None, 100, 24);
    h.ws.active_session_mut().set_cursor_1based(5, 5);
    h.frame();

    let text = h.buffer_text();
    assert!(!text.contains("```"));
    assert!(text.contains("rust"));

    let mut seen_fg = HashSet::new();
    for y in 0..h.rows.saturating_sub(1) {
        for x in 0..h.cols {
            let cell = h.buffer().cell((x, y)).unwrap();
            if cell.bg == CATPPUCCIN_MOCHA.mantle_bg_color() {
                seen_fg.insert(cell.fg);
            }
        }
    }
    assert!(seen_fg.contains(&CATPPUCCIN_MOCHA.syntax_color(SyntaxTokenKind::Keyword)));
    assert!(seen_fg.contains(&CATPPUCCIN_MOCHA.syntax_color(SyntaxTokenKind::String)));

    h.press(KeyCode::End, KeyModifiers::empty());
    h.frame();
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    h.type_str("let nested = 1;");
    h.frame();
    assert!(h.ws.active_session().text().contains("    let nested = 1;"));
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    h.type_str("```");
    h.frame();
    assert!(h.ws.active_session().text().contains("````rust"));
    assert!(h.ws.active_session().text().contains("\n````\n"));
    assert!(
        h.layout()
            .rows
            .iter()
            .any(|r| matches!(r.kind, RowKind::CodeSurface { .. }))
    );

    h.ws.active_session_mut().set_cursor_1based(4, 1);
    h.frame();
    h.press(KeyCode::Up, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_session().cursor.line, 1);

    let last_body_1 =
        h.ws.active_session()
            .text()
            .lines()
            .position(|l| l.trim() == "}")
            .unwrap()
            + 1;
    h.ws.active_session_mut().set_cursor_1based(last_body_1, 1);
    h.frame();
    h.press(KeyCode::Down, KeyModifiers::empty());
    h.frame();
    let after_fence_text = h.ws.active_session().text();
    assert_eq!(
        after_fence_text
            .lines()
            .nth(h.ws.active_session().cursor.line)
            .unwrap(),
        ""
    );
    h.press(KeyCode::Down, KeyModifiers::empty());
    h.frame();
    let after_text = h.ws.active_session().text();
    assert_eq!(
        after_text
            .lines()
            .nth(h.ws.active_session().cursor.line)
            .unwrap(),
        "下方段落"
    );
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

    let mut h = open_harness(&toml_file, Mode::Read, None, 100, 16);
    assert_eq!(h.ws.active_session().syntax_lang.as_deref(), Some("toml"));
    h.frame();
    let mut fg_set = HashSet::new();
    for y in 0..5u16 {
        for x in 0..h.cols {
            fg_set.insert(h.buffer().cell((x, y)).unwrap().fg);
        }
    }
    assert!(fg_set.contains(&CATPPUCCIN_MOCHA.syntax_color(SyntaxTokenKind::Attribute)));
    assert!(fg_set.contains(&CATPPUCCIN_MOCHA.syntax_color(SyntaxTokenKind::String)));
    assert!(fg_set.contains(&CATPPUCCIN_MOCHA.syntax_color(SyntaxTokenKind::Type)));

    let mut h_ansi = open_harness(&toml_file, Mode::Edit, Some("ansi"), 100, 16);
    h_ansi.frame();
    for y in 0..h_ansi.rows {
        for x in 0..h_ansi.cols {
            let cell = h_ansi.buffer().cell((x, y)).unwrap();
            assert!(!matches!(cell.fg, Color::Rgb(_, _, _)));
            assert!(!matches!(cell.bg, Color::Rgb(_, _, _)));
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

    let mut raster = Rasterizer::new();
    for (label, palette) in &cases {
        let (diag, _, _) = raster
            .rasterize_mermaid_fitted(
                mermaid_src,
                640.0,
                80,
                24,
                hortus_tui::tty::CellMetrics::DEFAULT,
                palette,
            )
            .unwrap();
        let (math, _, _) = raster
            .rasterize_math_fitted(
                math_src,
                true,
                80,
                8,
                hortus_tui::tty::CellMetrics::DEFAULT,
                palette,
            )
            .unwrap();

        let assert_bg_and_no_border = |img: &RasterImage, bg: Rgb| {
            let (w, h, rgba) = decode_png_rgba(&img.png);
            let w = w as usize;
            let h = h as usize;
            let is_bg = |x: usize, y: usize| {
                let idx = (y * w + x) * 4;
                rgba[idx].abs_diff(bg.r) <= 3
                    && rgba[idx + 1].abs_diff(bg.g) <= 3
                    && rgba[idx + 2].abs_diff(bg.b) <= 3
            };
            assert!((0..w).filter(|&x| is_bg(x, 0)).count() * 100 / w >= 90);
            assert!((0..w).filter(|&x| is_bg(x, h - 1)).count() * 100 / w >= 90);
            assert!((0..h).filter(|&y| is_bg(0, y)).count() * 100 / h >= 90);
            assert!((0..h).filter(|&y| is_bg(w - 1, y)).count() * 100 / h >= 90);
        };
        let has_color = |img: &RasterImage, c: Rgb, tol: u8| {
            let (_, _, rgba) = decode_png_rgba(&img.png);
            rgba.as_chunks::<4>().0.iter().any(|px| {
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
    }
}
