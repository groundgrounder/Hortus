// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Public entry point for the `hortus tui` terminal frontend.

#![forbid(unsafe_code)]

pub mod app;
pub mod doc;
#[cfg(feature = "automation")]
pub mod dump;
pub mod graphics;
pub mod i18n;
mod i18n_format;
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
  --mode <read|edit|source>              Initial view mode (default: read for folder, edit for file; vim omits Read)
  --proto <auto|kitty|ascii>             Graphics protocol override (default: config or auto)
  --lang <en|zh>                         Interface language (default: config or en)
  --keymap <default|vim>                 Keyboard editing mode (default: config or default; vim merges Read/Edit)
  --theme <NAME>                         Theme preset, ansi, or custom theme name
  -h, --help                             Show this help message

Keys:
  Ctrl+E                                 Toggle Read and Edit (vim: collapse drawer or leave Source)
  Ctrl+/                                 Toggle Edit and Source
  Ctrl+P                                 Open quick open
  F2 / Ctrl+,                            Open settings (vim: :set / :settings)
  Ctrl+S                                 Save current buffer
  Ctrl+Z / Ctrl+Y                        Undo or redo edits (Ctrl+Shift+Z also redoes)
  Ctrl+Shift+C                           Copy current line to clipboard (vim: y/Y yank)
  Ctrl+G                                 Open current file in external editor
  F6 / Shift+F6                          Cycle focus across visible panes
  Ctrl+W                                 Close active tab (vim: Ctrl+W h/l/w step/cycle panes, c close tab, 1..7 jump rail tab)
  Ctrl+PageUp / Ctrl+PageDown            Switch buffer tab (vim: gt / gT)
  Alt+[ / Alt+] / F7 / F8                Switch previous or next buffer tab
  Tab / Shift+Tab                        Cycle focused rail tabs
  Ctrl+B / Alt+B / F3                    Toggle left rail
  Alt+R / F4                             Toggle right rail
  Ctrl+M / Alt+M                         Toggle Agent model picker
  Alt+E                                  Cycle Agent thinking effort
  Ctrl+T                                 Focus Agent and toggle latest thought
  Alt+1..9                               Switch buffer tab
  1..3 / 4..7                            Switch left or right rail tabs
  Ctrl+O                                 Open containing folder or switch folder (vim: :open / :cd)
  j / k / Space / g / G                  Scroll document in Read mode (Enter opens link or diagram)
  a / A / r / x                          Files rail: new note, new folder, rename, clear tag filter
  Esc                                    Close overlay, clear Search, collapse drawer, or return to center (keeps turn)
  Ctrl+C                                 Cancel active prompt/draft/turn (does not quit)
  Ctrl+Q                                 Quit";

#[derive(Clone, Debug)]
pub struct TuiArgs {
    pub path: PathBuf,
    pub explicit_path: bool,
    pub mode: Option<Mode>,
    pub proto: Option<ProtoArg>,
    pub lang: Option<Lang>,
    pub keymap: Option<Keymap>,
    pub theme: Option<String>,
    #[cfg(feature = "automation")]
    pub dump_frame: Option<(u16, u16)>,
    #[cfg(feature = "automation")]
    pub cursor: Option<(usize, usize)>,
    #[cfg(feature = "automation")]
    pub out_path: Option<PathBuf>,
    #[cfg(feature = "automation")]
    pub left_tab: Option<LeftTab>,
    #[cfg(feature = "automation")]
    pub right_tab: Option<RightTab>,
    #[cfg(feature = "automation")]
    pub open_settings: Option<SettingsTab>,
    #[cfg(feature = "automation")]
    pub open_quick_open: Option<String>,
    #[cfg(feature = "automation")]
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
    #[cfg(feature = "automation")]
    let mut dump_frame: Option<(u16, u16)> = None;
    #[cfg(feature = "automation")]
    let mut cursor: Option<(usize, usize)> = None;
    #[cfg(feature = "automation")]
    let mut out_path: Option<PathBuf> = None;
    #[cfg(feature = "automation")]
    let mut left_tab: Option<LeftTab> = None;
    #[cfg(feature = "automation")]
    let mut right_tab: Option<RightTab> = None;
    #[cfg(feature = "automation")]
    let mut open_settings: Option<SettingsTab> = None;
    #[cfg(feature = "automation")]
    let mut open_quick_open: Option<String> = None;
    #[cfg(feature = "automation")]
    let mut agent_picker: Option<AgentPicker> = None;

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                return Ok(TuiArgs {
                    path: PathBuf::from("."),
                    explicit_path: false,
                    mode: None,
                    proto: None,
                    lang: None,
                    keymap: None,
                    theme: None,
                    #[cfg(feature = "automation")]
                    dump_frame: None,
                    #[cfg(feature = "automation")]
                    cursor: None,
                    #[cfg(feature = "automation")]
                    out_path: None,
                    #[cfg(feature = "automation")]
                    left_tab: None,
                    #[cfg(feature = "automation")]
                    right_tab: None,
                    #[cfg(feature = "automation")]
                    open_settings: None,
                    #[cfg(feature = "automation")]
                    open_quick_open: None,
                    #[cfg(feature = "automation")]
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
            #[cfg(feature = "automation")]
            "--dump-frame" => {
                let v = iter.next().ok_or("--dump-frame requires COLSxROWS")?;
                dump_frame = Some(parse_dims(&v)?);
            }
            #[cfg(feature = "automation")]
            "--cursor" => {
                let v = iter.next().ok_or("--cursor requires LINE:COL")?;
                cursor = Some(parse_cursor(&v)?);
            }
            #[cfg(feature = "automation")]
            "--out-svg-or-txt" => {
                let v = iter.next().ok_or("--out-svg-or-txt requires a path")?;
                out_path = Some(PathBuf::from(v));
            }
            #[cfg(feature = "automation")]
            "--left-tab" => {
                let v = iter.next().ok_or("--left-tab requires a value")?;
                left_tab = Some(LeftTab::parse(&v)?);
            }
            #[cfg(feature = "automation")]
            "--right-tab" => {
                let v = iter.next().ok_or("--right-tab requires a value")?;
                right_tab = Some(RightTab::parse(&v)?);
            }
            #[cfg(feature = "automation")]
            "--open-settings" => {
                let v = iter.next().ok_or("--open-settings requires a value")?;
                open_settings = Some(SettingsTab::parse(&v)?);
            }
            #[cfg(feature = "automation")]
            "--open-quick-open" => {
                let v = iter.next().ok_or("--open-quick-open requires a query")?;
                open_quick_open = Some(v);
            }
            #[cfg(feature = "automation")]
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

    let explicit_path = path.is_some();
    Ok(TuiArgs {
        path: path.unwrap_or_else(|| PathBuf::from(".")),
        explicit_path,
        mode,
        proto,
        lang,
        keymap,
        theme,
        #[cfg(feature = "automation")]
        dump_frame,
        #[cfg(feature = "automation")]
        cursor,
        #[cfg(feature = "automation")]
        out_path,
        #[cfg(feature = "automation")]
        left_tab,
        #[cfg(feature = "automation")]
        right_tab,
        #[cfg(feature = "automation")]
        open_settings,
        #[cfg(feature = "automation")]
        open_quick_open,
        #[cfg(feature = "automation")]
        agent_picker,
        help: false,
    })
}

pub fn run(args: TuiArgs) -> Result<(), String> {
    if args.help {
        println!("{TUI_USAGE}");
        return Ok(());
    }
    #[cfg(feature = "automation")]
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
        explicit_path: args.explicit_path,
        mode: args.mode,
        proto_arg: args.proto,
        lang: args.lang,
        theme: args.theme.as_deref(),
        keymap: args.keymap,
    })
}

#[cfg(feature = "automation")]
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

#[cfg(feature = "automation")]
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

#[cfg(feature = "automation")]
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
