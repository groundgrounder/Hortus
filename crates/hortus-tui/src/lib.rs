// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Public entry point for the `hortus tui` terminal frontend.

pub mod app;
pub mod doc;
pub mod dump;
pub mod graphics;
pub mod i18n;
pub mod render;
pub mod theme;
pub mod tty;
pub mod ui;
pub mod workspace;

pub use doc::{DocSession, Mode};
pub use i18n::Lang;
pub use tty::{Proto, ProtoArg};
pub use workspace::agent::AgentPicker;
pub use workspace::{Keymap, LeftTab, RightTab, SettingsTab, Workspace};

use std::path::PathBuf;

pub const TUI_USAGE: &str = "\
Usage: hortus tui [FILE_OR_DIR] [OPTIONS]

Options:
  --mode <read|edit|source>              Initial view mode (default: read for folder, edit for file)
  --proto <auto|kitty|ascii>             Graphics protocol override (default: config or auto)
  --lang <en|zh>                         Interface language (default: config or en)
  --keymap <default|vim>                 Keyboard editing mode (default: config or default)
  --theme <NAME>                         Theme preset, ansi, or custom theme name
  --dump-frame <COLS>x<ROWS>             Render one headless frame without a TTY
  --cursor <LINE>:<COL>                  1-based cursor position for --dump-frame
  --out-svg-or-txt <PATH>                Output path for --dump-frame (.svg embeds 2x PNG bitmaps)
  --left-tab <files|search|tags>         Initial left rail tab for --dump-frame
  --right-tab <outline|backlinks|changes|agent>
                                         Initial right rail tab for --dump-frame
  --open-settings <appearance|editor|agent>
                                         Open settings panel tab for --dump-frame
  --open-quick-open <QUERY>              Open quick-open prompt for --dump-frame
  --agent-picker <model|think|slash>     Open inline Agent picker for --dump-frame
  -h, --help                             Show this help message

Keys:
  Ctrl+E                                 Toggle Read and Edit
  Ctrl+/                                 Toggle Edit and Source
  Ctrl+P                                 Open quick open
  Ctrl+, / F2                            Open settings
  Ctrl+S                                 Save current buffer
  Ctrl+Z / Ctrl+Y                        Undo or redo edits (Ctrl+Shift+Z also redoes)
  Ctrl+G                                 Open current file in external editor
  Ctrl+W                                 Close active tab
  Ctrl+B / Alt+R                         Toggle left or right rail
  Ctrl+M / Ctrl+T                        Toggle Agent model picker or latest thought
  Alt+1..9                               Switch buffer tab
  1..3 / 4..7                            Switch left or right rail tabs
  Ctrl+O                                 Open containing folder (standalone mode)
  Esc                                    Close overlay or collapse drawer
  Ctrl+Q                                 Quit";

#[derive(Clone, Debug)]
pub struct TuiArgs {
    pub path: PathBuf,
    pub mode: Option<Mode>,
    pub proto: Option<ProtoArg>,
    pub lang: Option<Lang>,
    pub keymap: Option<Keymap>,
    pub theme: Option<String>,
    pub dump_frame: Option<(u16, u16)>,
    pub cursor: Option<(usize, usize)>,
    pub out_path: Option<PathBuf>,
    pub left_tab: Option<LeftTab>,
    pub right_tab: Option<RightTab>,
    pub open_settings: Option<SettingsTab>,
    pub open_quick_open: Option<String>,
    pub agent_picker: Option<AgentPicker>,
    pub help: bool,
}

pub fn parse_args(args: Vec<String>) -> Result<TuiArgs, String> {
    let mut path: Option<PathBuf> = None;
    let mut mode: Option<Mode> = None;
    let mut proto: Option<ProtoArg> = None;
    let mut lang: Option<Lang> = None;
    let mut keymap: Option<Keymap> = None;
    let mut theme: Option<String> = None;
    let mut dump_frame: Option<(u16, u16)> = None;
    let mut cursor: Option<(usize, usize)> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut left_tab: Option<LeftTab> = None;
    let mut right_tab: Option<RightTab> = None;
    let mut open_settings: Option<SettingsTab> = None;
    let mut open_quick_open: Option<String> = None;
    let mut agent_picker: Option<AgentPicker> = None;

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                return Ok(TuiArgs {
                    path: PathBuf::from("."),
                    mode: None,
                    proto: None,
                    lang: None,
                    keymap: None,
                    theme: None,
                    dump_frame: None,
                    cursor: None,
                    out_path: None,
                    left_tab: None,
                    right_tab: None,
                    open_settings: None,
                    open_quick_open: None,
                    agent_picker: None,
                    help: true,
                });
            }
            "--mode" => {
                let v = iter.next().ok_or("--mode requires a value")?;
                mode = Some(Mode::parse(&v)?);
            }
            "--proto" => {
                let v = iter.next().ok_or("--proto requires a value")?;
                proto = Some(ProtoArg::parse(&v)?);
            }
            "--lang" => {
                let v = iter.next().ok_or("--lang requires a value")?;
                lang = Some(Lang::parse(&v)?);
            }
            "--keymap" => {
                let v = iter.next().ok_or("--keymap requires a value")?;
                keymap = Some(Keymap::parse(&v)?);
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
            "--left-tab" => {
                let v = iter.next().ok_or("--left-tab requires a value")?;
                left_tab = Some(LeftTab::parse(&v)?);
            }
            "--right-tab" => {
                let v = iter.next().ok_or("--right-tab requires a value")?;
                right_tab = Some(RightTab::parse(&v)?);
            }
            "--open-settings" => {
                let v = iter.next().ok_or("--open-settings requires a value")?;
                open_settings = Some(SettingsTab::parse(&v)?);
            }
            "--open-quick-open" => {
                let v = iter.next().ok_or("--open-quick-open requires a query")?;
                open_quick_open = Some(v);
            }
            "--agent-picker" => {
                let v = iter.next().ok_or("--agent-picker requires a value")?;
                agent_picker = Some(parse_agent_picker(&v)?);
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
        keymap,
        theme,
        dump_frame,
        cursor,
        out_path,
        left_tab,
        right_tab,
        open_settings,
        open_quick_open,
        agent_picker,
        help: false,
    })
}

pub fn run(args: TuiArgs) -> Result<(), String> {
    if args.help {
        println!("{TUI_USAGE}");
        return Ok(());
    }
    if let Some((cols, rows)) = args.dump_frame {
        return dump::run_dump(dump::DumpOptions {
            path: &args.path,
            mode: args.mode,
            proto_arg: args.proto,
            lang: args.lang,
            theme: args.theme.as_deref(),
            keymap: args.keymap,
            cols,
            rows,
            cursor: args.cursor,
            out_path: args.out_path.as_deref(),
            left_tab: args.left_tab,
            right_tab: args.right_tab,
            open_settings: args.open_settings,
            open_quick_open: args.open_quick_open.as_deref(),
            agent_picker: args.agent_picker,
        });
    }

    app::run_interactive(app::RunOptions {
        path: &args.path,
        mode: args.mode,
        proto_arg: args.proto,
        lang: args.lang,
        theme: args.theme.as_deref(),
        keymap: args.keymap,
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

fn parse_agent_picker(value: &str) -> Result<AgentPicker, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "model" => Ok(AgentPicker::Model),
        "think" | "effort" => Ok(AgentPicker::Effort),
        "slash" => Ok(AgentPicker::Slash),
        other => Err(format!(
            "invalid --agent-picker value {other}; expected model, think, or slash"
        )),
    }
}
