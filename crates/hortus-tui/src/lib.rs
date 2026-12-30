// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Public entry point for the `hortus tui` terminal frontend.

pub mod app;
pub mod diagram_ascii;
pub mod dump;
pub mod fonts;
pub mod i18n;
pub mod layout;
pub mod math_ascii;
pub mod protocol;
pub mod raster;
pub mod render;
pub mod session;
pub mod theme;

pub use i18n::Lang;
pub use protocol::{Proto, ProtoArg};
pub use session::{DocSession, Mode};

use std::path::PathBuf;

pub const TUI_USAGE: &str = "\
Usage: hortus tui [FILE_OR_DIR] [OPTIONS]

Options:
  --mode <read|edit|source>        Initial view mode (default: read for folder, edit for file)
  --proto <auto|kitty|ascii>       Graphics protocol override (default: auto)
  --lang <en|zh>                   Interface language (default: follow system locale)
  --theme <NAME>                   Theme preset, ansi, or custom theme name
  --dump-frame <COLS>x<ROWS>       Render one headless frame without a TTY
  --cursor <LINE>:<COL>            1-based cursor position for --dump-frame
  --out-svg-or-txt <PATH>          Output path for --dump-frame (.svg embeds 2x PNG bitmaps)
  -h, --help                       Show this help message

Keys:
  Ctrl+E                           Toggle Read and Edit
  Ctrl+/                           Toggle Edit and Source
  Ctrl+P                           Open file switcher (folder mode)
  Ctrl+S                           Save current note atomically
  Esc                              Collapse expanded diagram drawer
  Ctrl+Q                           Quit";

#[derive(Clone, Debug)]
pub struct TuiArgs {
    pub path: PathBuf,
    pub mode: Option<Mode>,
    pub proto: ProtoArg,
    pub lang: Option<Lang>,
    pub theme: Option<String>,
    pub dump_frame: Option<(u16, u16)>,
    pub cursor: Option<(usize, usize)>,
    pub out_path: Option<PathBuf>,
    pub help: bool,
}

pub fn parse_args(args: Vec<String>) -> Result<TuiArgs, String> {
    let mut path: Option<PathBuf> = None;
    let mut mode: Option<Mode> = None;
    let mut proto = ProtoArg::Auto;
    let mut lang: Option<Lang> = None;
    let mut theme: Option<String> = None;
    let mut dump_frame: Option<(u16, u16)> = None;
    let mut cursor: Option<(usize, usize)> = None;
    let mut out_path: Option<PathBuf> = None;

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                return Ok(TuiArgs {
                    path: PathBuf::from("."),
                    mode: None,
                    proto: ProtoArg::Auto,
                    lang: None,
                    theme: None,
                    dump_frame: None,
                    cursor: None,
                    out_path: None,
                    help: true,
                });
            }
            "--mode" => {
                let v = iter.next().ok_or("--mode requires a value")?;
                mode = Some(Mode::parse(&v)?);
            }
            "--proto" => {
                let v = iter.next().ok_or("--proto requires a value")?;
                proto = ProtoArg::parse(&v)?;
            }
            "--lang" => {
                let v = iter.next().ok_or("--lang requires a value")?;
                lang = Some(Lang::parse(&v)?);
            }
            "--theme" => {
                let v = iter.next().ok_or("--theme requires a value")?;
                theme = Some(v);
            }
            "--dump-frame" => {
                let v = iter.next().ok_or("--dump-frame requires COLSxROWS")?;
                dump_frame = Some(parse_dims(&v)?);
            }
            "--cursor" => {
                let v = iter.next().ok_or("--cursor requires LINE:COL")?;
                cursor = Some(parse_cursor(&v)?);
            }
            "--out-svg-or-txt" => {
                let v = iter.next().ok_or("--out-svg-or-txt requires a path")?;
                out_path = Some(PathBuf::from(v));
            }
            other if other.starts_with('-') && other != "-" => {
                return Err(format!("unknown option {other}"));
            }
            other => {
                if path.is_some() {
                    return Err(format!("unexpected extra argument {other}"));
                }
                path = Some(PathBuf::from(other));
            }
        }
    }

    Ok(TuiArgs {
        path: path.unwrap_or_else(|| PathBuf::from(".")),
        mode,
        proto,
        lang,
        theme,
        dump_frame,
        cursor,
        out_path,
        help: false,
    })
}

pub fn run(args: TuiArgs) -> Result<(), String> {
    if args.help {
        println!("{TUI_USAGE}");
        return Ok(());
    }
    let proto = Proto::resolve(args.proto);
    let lang = args.lang.unwrap_or_else(Lang::from_env);
    let resolved = theme::resolve_theme_from_env(args.theme.as_deref());
    if let Some(warning) = &resolved.warning {
        eprintln!("hortus tui: {warning}");
    }
    let palette = &resolved.palette;

    if let Some((cols, rows)) = args.dump_frame {
        return dump::run_dump(dump::DumpOptions {
            path: &args.path,
            mode: args.mode,
            proto,
            lang,
            cols,
            rows,
            cursor: args.cursor,
            out_path: args.out_path.as_deref(),
            palette,
        });
    }

    app::run_interactive(app::RunOptions {
        path: &args.path,
        mode: args.mode,
        proto,
        lang,
        palette,
        initial_toast: resolved.warning,
    })
}

fn parse_dims(value: &str) -> Result<(u16, u16), String> {
    let (w, h) = value
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("invalid --dump-frame dimensions {value}; expected COLSxROWS"))?;
    let cols: u16 = w
        .parse()
        .map_err(|_| format!("invalid column count in {value}"))?;
    let rows: u16 = h
        .parse()
        .map_err(|_| format!("invalid row count in {value}"))?;
    if cols < 20 || rows < 6 {
        return Err("--dump-frame requires at least 20x6".into());
    }
    Ok((cols, rows))
}

fn parse_cursor(value: &str) -> Result<(usize, usize), String> {
    let (l, c) = value
        .split_once(':')
        .ok_or_else(|| format!("invalid --cursor value {value}; expected LINE:COL"))?;
    let line: usize = l
        .parse()
        .map_err(|_| format!("invalid line number in {value}"))?;
    let col: usize = c
        .parse()
        .map_err(|_| format!("invalid column number in {value}"))?;
    if line == 0 || col == 0 {
        return Err("--cursor uses 1-based LINE:COL".into());
    }
    Ok((line, col))
}
