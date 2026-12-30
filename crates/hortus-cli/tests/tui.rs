use std::fs;
use std::process::Command;

#[test]
fn tui_help_and_headless_dump_frames_cover_all_modes_and_protocols() {
    let bin = env!("CARGO_BIN_EXE_hortus");
    let help = Command::new(bin).args(["tui", "--help"]).output().unwrap();
    assert!(
        help.status.success(),
        "{}",
        String::from_utf8_lossy(&help.stderr)
    );
    let help_out = String::from_utf8_lossy(&help.stdout);
    assert!(help_out.contains("hortus tui"), "{help_out}");
    assert!(help_out.contains("--dump-frame"), "{help_out}");

    let dir = tempfile::tempdir().unwrap();
    let note = dir.path().join("demo.md");
    let content = "\
---
title: Architecture
tags: [arch, tui]
date: 2026-12-30
---
# 标题一级

中英文混排 **加粗重点** 与 `inline_code` 以及 [[目标文档]] 和 $\\Delta t \\le 16\\text{ ms}$。

```mermaid
flowchart LR
  A[本地文件夹] --> B[文档会话]
  B --> C[终端内联]
```

$$
L(\\theta) = \\sum_{i=1}^{n} w_i \\cdot \\nabla f_i(\\theta) + \\lambda \\|\\theta\\|_2^2
$$
";
    fs::write(&note, content).unwrap();

    // Read mode (folder) - txt & svg
    let read_txt = dir.path().join("read.txt");
    let read_res = Command::new(bin)
        .args([
            "tui",
            dir.path().to_str().unwrap(),
            "--mode",
            "read",
            "--proto",
            "kitty",
            "--lang",
            "zh",
            "--dump-frame",
            "120x36",
            "--out-svg-or-txt",
            read_txt.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        read_res.status.success(),
        "{}",
        String::from_utf8_lossy(&read_res.stderr)
    );
    let txt = fs::read_to_string(&read_txt).unwrap();
    assert!(txt.contains("阅读"), "{txt}");
    assert!(txt.contains("catppuccin_mocha  UTF-8  "), "{txt}");
    assert!(!txt.contains("纯字符"), "{txt}");
    assert!(!txt.contains("  Text  "), "{txt}");
    for forbidden in ["实时预览", "U+10EEEE", "OSC 66", "Vault"] {
        assert!(!txt.contains(forbidden), "leaked {forbidden} in {txt}");
    }

    // Edit mode (cursor inside Mermaid block) - svg with inline PNGs
    let edit_svg = dir.path().join("edit.svg");
    let edit_res = Command::new(bin)
        .args([
            "tui",
            note.to_str().unwrap(),
            "--mode",
            "edit",
            "--proto",
            "kitty",
            "--lang",
            "zh",
            "--dump-frame",
            "120x36",
            "--cursor",
            "12:3",
            "--out-svg-or-txt",
            edit_svg.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        edit_res.status.success(),
        "{}",
        String::from_utf8_lossy(&edit_res.stderr)
    );
    let svg = fs::read_to_string(&edit_svg).unwrap();
    assert!(svg.contains("<svg"), "{svg}");
    assert!(svg.contains("data:image/png;base64,"));
    assert!(svg.contains("图表源码"));
    assert!(svg.contains("编辑"));
    assert!(svg.contains("UTF-8"));
    assert!(!svg.contains("纯字符"));

    // Source mode (ascii fallback) - zero graphics escapes
    let src_txt = dir.path().join("source.txt");
    let src_res = Command::new(bin)
        .args([
            "tui",
            note.to_str().unwrap(),
            "--mode",
            "source",
            "--proto",
            "ascii",
            "--lang",
            "zh",
            "--dump-frame",
            "120x36",
            "--cursor",
            "8:1",
            "--out-svg-or-txt",
            src_txt.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        src_res.status.success(),
        "{}",
        String::from_utf8_lossy(&src_res.stderr)
    );
    let stxt = fs::read_to_string(&src_txt).unwrap();
    assert!(stxt.contains("源码"), "{stxt}");
    assert!(stxt.contains("proto_bytes=0"), "{stxt}");
    assert!(stxt.contains("catppuccin_mocha  UTF-8  "), "{stxt}");
    assert!(!stxt.contains("纯字符"), "{stxt}");
    assert!(!stxt.contains("  Text  "), "{stxt}");
    assert!(!stxt.contains('\x1b'));
}
