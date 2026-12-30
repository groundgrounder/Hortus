use hortus_tui::i18n::Lang;
use hortus_tui::layout::{LayoutParams, RowKind, build_visual_layout};
use hortus_tui::protocol::Proto;
use hortus_tui::raster::Rasterizer;
use hortus_tui::session::{DocSession, Mode, SourcePos, source_pos_to_utf16, utf16_to_source_pos};
use hortus_tui::theme::CATPPUCCIN_MOCHA;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use unicode_segmentation::UnicodeSegmentation;

fn directory_entries(dir: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        out.insert(entry.file_name().to_string_lossy().into_owned());
    }
    out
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

    // 1. Folder mode
    let vault_dir = tempfile::tempdir().unwrap();
    let note_a = vault_dir.path().join("alpha.md");
    let note_b = vault_dir.path().join("beta.md");
    fs::write(&note_a, doc_text).unwrap();
    fs::write(&note_b, "# Beta\n\nSecond note.\n").unwrap();
    let before_entries = directory_entries(vault_dir.path());
    assert_eq!(before_entries.len(), 2);

    let mut folder = DocSession::open(vault_dir.path(), None).unwrap();
    assert!(folder.is_folder());
    assert_eq!(folder.mode, Mode::Read);
    assert_eq!(folder.display_name, "alpha.md");

    // Edit ordinary paragraph + Emoji surrogate pair + backspace + newline
    folder.mode = Mode::Edit;
    folder.set_cursor_1based(7, 1);
    folder.insert_text("前导 😀");
    folder.backspace(); // removes whole Emoji surrogate pair, never splits UTF-16
    folder.insert_text("🚀 ");
    folder.insert_newline();
    folder.insert_text("新行内容");

    // Edit Mermaid diagram source inside drawer
    let lines: Vec<String> = folder.text().split('\n').map(str::to_owned).collect();
    let b_line_1 = lines.iter().position(|l| l.contains("B[终点]")).unwrap() + 1;
    folder.set_cursor_1based(b_line_1, 1);
    folder.move_end();
    folder.insert_newline();
    folder.insert_text("  B --> C[内联]");

    // Confirm Mermaid drawer is active and re-renders updated source
    let mut raster = Rasterizer::new();
    let lyt = build_visual_layout(LayoutParams {
        text: &folder.text(),
        mode: Mode::Edit,
        proto: Proto::Kitty,
        lang: Lang::Zh,
        cursor: folder.cursor,
        is_mmd: false,
        syntax_lang: None,
        pending_table_space: None,
        content_width: 80,
        diagram_drawer_collapsed: None,
        osc66_heading_scale: true,
        palette: &CATPPUCCIN_MOCHA,
        rasterizer: &mut raster,
    });
    assert!(lyt.active_diagram_drawer.is_some());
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
    assert_eq!(fs::read_to_string(&note_a).unwrap(), expected_folder);
    assert!(expected_folder.contains("前导 🚀 "));
    assert!(expected_folder.contains("新行内容"));
    assert!(expected_folder.contains("B --> C[内联]"));
    assert_eq!(
        directory_entries(vault_dir.path()),
        before_entries,
        "vault must contain zero leftover hidden or temporary files"
    );

    // Folder switcher switches cleanly to beta.md
    assert!(folder.switch_file(1).unwrap());
    assert_eq!(folder.display_name, "beta.md");
    assert!(folder.text().contains("Second note."));

    // 2. Standalone mode (defaults to Edit, does not scan parent)
    let standalone_dir = tempfile::tempdir().unwrap();
    let solo_path = standalone_dir.path().join("solo.md");
    let sibling_path = standalone_dir.path().join("sibling.md");
    fs::write(&solo_path, "# Solo\n\n原始正文\n").unwrap();
    fs::write(&sibling_path, "# Sibling\n").unwrap();
    let before_solo = directory_entries(standalone_dir.path());

    let mut solo = DocSession::open(&solo_path, None).unwrap();
    assert!(!solo.is_folder());
    assert_eq!(solo.mode, Mode::Edit);
    assert!(solo.folder_files().is_empty());
    solo.set_cursor_1based(3, 1);
    solo.move_end();
    solo.insert_text(" + 追加");
    let expected_solo = solo.text();
    solo.save().expect("standalone atomic save");
    assert_eq!(fs::read_to_string(&solo_path).unwrap(), expected_solo);
    assert_eq!(
        directory_entries(standalone_dir.path()),
        before_solo,
        "standalone dir must contain zero leftover hidden or temporary files"
    );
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
            let back = utf16_to_source_pos(text, u16_off);
            assert_eq!(back, pos, "utf16 round-trip failed for {pos:?}");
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
