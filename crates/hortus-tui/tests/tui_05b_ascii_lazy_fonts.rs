// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Isolated process test verifying `Proto::Ascii` startup performs zero system font scan
//! and embeds the SIL OFL 1.1 KaTeX license notice.

mod common;

use common::{WorkspaceHarness, open_ws_options, test_dirs};
use hortus_config::InMemoryApiSecretStore;
use hortus_tui::doc::Mode;
use hortus_tui::graphics::fonts::{KATEX_OFL_NOTICE, shared_database_initialized};
use hortus_tui::i18n::Lang;
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::{LiveApiConnectionTester, Workspace, WorkspaceEnv};
use std::fs;
use std::sync::Arc;

#[test]
fn ascii_startup_skips_system_font_scan_and_embeds_katex_ofl_notice() {
    assert!(!KATEX_OFL_NOTICE.is_empty());
    assert!(KATEX_OFL_NOTICE.contains("SIL OPEN FONT LICENSE"));
    assert!(
        !shared_database_initialized(),
        "font database must be lazy before any graphic rasterization"
    );

    let vault = tempfile::tempdir().unwrap();
    let note = vault.path().join("note.md");
    fs::write(
        &note,
        "# Title\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n$$\nx^2 + 1\n$$\n",
    )
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let env = WorkspaceEnv::for_dirs(
        test_dirs(&tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open(
        &note,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(ws, 100, 30);
    h.frame();

    assert!(
        !shared_database_initialized(),
        "Proto::Ascii rendering must never initialize the system font database"
    );
}
