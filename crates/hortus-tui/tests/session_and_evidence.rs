mod common;

use common::{open_ws_options, test_dirs};
use hortus_config::InMemoryApiSecretStore;
use hortus_tui::doc::layout::{LayoutParams, RowKind, build_visual_layout};
use hortus_tui::doc::{Mode, SourcePos, source_pos_to_utf16, utf16_to_source_pos};
use hortus_tui::graphics::Rasterizer;
use hortus_tui::i18n::Lang;
use hortus_tui::theme::CATPPUCCIN_MOCHA;
use hortus_tui::tty::{CellMetrics, ImageRegistry, Proto, ProtoArg};
use hortus_tui::workspace::{LiveApiConnectionTester, Workspace, WorkspaceEnv};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

fn directory_entries(dir: &Path) -> BTreeSet<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

fn open_ws(target: &Path) -> Workspace {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    Workspace::open(
        target,
        open_ws_options(None, ProtoArg::Ascii, Lang::Zh),
        env,
    )
    .unwrap()
}

#[test]
fn folder_and_standalone_edit_mermaid_drawer_and_save_without_hidden_files() {
    let doc_text = "\
---
tags: [arch, tui]
date: 2026-12-30
---
# 标题一

混排 **加粗** 与 `code` 与 [[链接]] 与 $x^2 + 1$。

```mermaid
flowchart LR
  A[起点] --> B[终点]
```
";

    let vault_dir = tempfile::tempdir().unwrap();
    let note_a = vault_dir.path().join("alpha.md");
    let note_b = vault_dir.path().join("beta.md");
    fs::write(&note_a, doc_text).unwrap();
    fs::write(&note_b, "# Beta\n\nSecond note.\n").unwrap();
    let before_entries = directory_entries(vault_dir.path());
    assert_eq!(before_entries.len(), 2);

    let mut ws = open_ws(vault_dir.path());
    assert!(ws.is_folder());
    assert_eq!(ws.active_session().mode, Mode::Read);
    assert_eq!(ws.active_tab_ref().display_name, "alpha.md");

    let folder = ws.active_session_mut();
    folder.mode = Mode::Edit;
    folder.set_cursor_1based(7, 1);
    folder.insert_text("前导 😀");
    folder.backspace();
    folder.insert_text("🚀 ");
    folder.insert_newline();
    folder.insert_text("新行内容");

    let lines: Vec<String> = folder.text().split('\n').map(str::to_owned).collect();
    let b_line_1 = lines.iter().position(|l| l.contains("B[终点]")).unwrap() + 1;
    folder.set_cursor_1based(b_line_1, 1);
    folder.move_end();
    folder.insert_newline();
    folder.insert_text("  B --> C[内联]");

    let mut raster = Rasterizer::new();
    let mut registry = ImageRegistry::default();
    let lyt = build_visual_layout(LayoutParams {
        text: &folder.text(),
        mode: Mode::Edit,
        proto: Proto::Kitty,
        lang: Lang::Zh,
        cursor: folder.cursor,
        kind: hortus_document::DocumentKind::Markdown,
        syntax_lang: None,
        active_table_cell: None,
        pending_table_space: None,
        content_width: 80,
        collapsed_drawer: None,
        vim_drawer_opt_in: false,
        expanded_drawer: None,
        osc66_heading_scale: true,
        cell_metrics: CellMetrics::DEFAULT,
        image_registry: &mut registry,
        palette: &CATPPUCCIN_MOCHA,
        rasterizer: &mut raster,
        parsed: None,
    });
    assert!(lyt.active_drawer.is_some());
    assert!(
        lyt.rows
            .iter()
            .any(|r| matches!(r.kind, RowKind::DrawerCaption { .. }))
    );
    assert!(
        lyt.rows
            .iter()
            .any(|r| matches!(r.kind, RowKind::ImageSlice { .. }))
    );

    let expected_folder = folder.text();
    folder.save().expect("folder atomic save");
    assert!(!folder.dirty);
    assert_eq!(
        fs::read_to_string(&note_a).unwrap(),
        expected_folder.as_ref()
    );
    assert!(expected_folder.contains("前导 🚀 "));
    assert!(expected_folder.contains("新行内容"));
    assert!(expected_folder.contains("B --> C[内联]"));
    assert_eq!(directory_entries(vault_dir.path()), before_entries);

    // Multi-tab Workspace navigation switches to beta.md cleanly.
    ws.open_note_tab("beta.md", None).unwrap();
    assert_eq!(ws.active_tab_ref().display_name, "beta.md");
    assert!(ws.active_session().text().contains("Second note."));

    // Standalone mode defaults to Edit and does not scan parent.
    let standalone_dir = tempfile::tempdir().unwrap();
    let solo_path = standalone_dir.path().join("solo.md");
    fs::write(&solo_path, "# Solo\n\n原始正文\n").unwrap();
    fs::write(standalone_dir.path().join("sibling.md"), "# Sibling\n").unwrap();
    let before_solo = directory_entries(standalone_dir.path());

    let mut solo_ws = open_ws(&solo_path);
    assert!(!solo_ws.is_folder());
    assert_eq!(solo_ws.active_session().mode, Mode::Edit);
    assert!(solo_ws.folder_files().is_empty());
    let solo = solo_ws.active_session_mut();
    solo.set_cursor_1based(3, 1);
    solo.move_end();
    solo.insert_text(" + 追加");
    let expected_solo = solo.text();
    solo.save().expect("standalone atomic save");
    assert_eq!(
        fs::read_to_string(&solo_path).unwrap(),
        expected_solo.as_ref()
    );
    assert_eq!(directory_entries(standalone_dir.path()), before_solo);
}

#[test]
fn utf16_round_trip_handles_cjk_and_emoji_surrogate_pairs() {
    let text = "中文 Emoji 😀👩‍💻🚀 结束\n第二行 **加粗**";
    for (line_idx, line) in text.split('\n').enumerate() {
        for (byte_col, _) in line.grapheme_indices(true) {
            let pos = SourcePos {
                line: line_idx,
                byte_col,
            };
            let u16_off = source_pos_to_utf16(text, pos);
            assert_eq!(utf16_to_source_pos(text, u16_off), pos);
        }
        let eol = SourcePos {
            line: line_idx,
            byte_col: line.len(),
        };
        assert_eq!(
            utf16_to_source_pos(text, source_pos_to_utf16(text, eol)),
            eol
        );
    }
}
