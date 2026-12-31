use std::fs;
use std::process::Command;

#[test]
fn tui_help_and_default_build_isolate_internal_dump_flags() {
    let bin = env!("CARGO_BIN_EXE_hortus");
    let top_help = Command::new(bin).arg("--help").output().unwrap();
    assert!(top_help.status.success());
    let top_out = String::from_utf8_lossy(&top_help.stdout);
    assert!(
        top_out.contains("[--keymap default|vim]"),
        "top-level USAGE missing --keymap:\n{top_out}"
    );

    let help = Command::new(bin).args(["tui", "--help"]).output().unwrap();
    assert!(
        help.status.success(),
        "{}",
        String::from_utf8_lossy(&help.stderr)
    );
    let help_out = String::from_utf8_lossy(&help.stdout);
    assert!(help_out.contains("hortus tui"), "{help_out}");
    for flag in ["--mode", "--proto", "--lang", "--theme", "--keymap"] {
        assert!(help_out.contains(flag), "missing {flag} in:\n{help_out}");
    }
    for hint in [
        "F6 / Shift+F6",
        "Ctrl+PageUp / Ctrl+PageDown",
        "gt / gT",
        "Tab / Shift+Tab",
        "Ctrl+W h/l/w step/cycle panes, c close tab",
        "Ctrl+C",
        "Ctrl+Q",
        "vim omits Read",
        "vim merges Read/Edit",
        "keeps turn",
    ] {
        assert!(help_out.contains(hint), "missing {hint:?} in:\n{help_out}");
    }
    for internal in [
        "--dump-frame",
        "--cursor",
        "--out-svg-or-txt",
        "--left-tab",
        "--right-tab",
        "--open-settings",
        "--open-quick-open",
        "--agent-picker",
    ] {
        assert!(
            !help_out.contains(internal),
            "internal flag {internal} leaked into --help:\n{help_out}"
        );
    }

    #[cfg(not(feature = "automation"))]
    {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("demo.md");
        fs::write(&note, "# Hi\n").unwrap();
        let rejected = Command::new(bin)
            .args(["tui", note.to_str().unwrap(), "--dump-frame", "80x24"])
            .output()
            .unwrap();
        assert!(
            !rejected.status.success(),
            "default build must reject --dump-frame"
        );
        let stderr = String::from_utf8_lossy(&rejected.stderr);
        assert!(stderr.contains("unknown option --dump-frame"), "{stderr}");
    }
}

#[cfg(feature = "automation")]
#[test]
fn tui_dump_frame_refuses_to_overwrite_input_file() {
    let bin = env!("CARGO_BIN_EXE_hortus");
    let dir = tempfile::tempdir().unwrap();
    let note = dir.path().join("demo.md");
    fs::write(&note, "# Keep me\n").unwrap();

    let res = Command::new(bin)
        .args([
            "tui",
            note.to_str().unwrap(),
            "--dump-frame",
            "80x24",
            "--out-svg-or-txt",
            note.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!res.status.success(), "dump must refuse overwriting input");
    assert_eq!(fs::read_to_string(&note).unwrap(), "# Keep me\n");

    #[cfg(unix)]
    {
        let link = dir.path().join("alias.md");
        std::os::unix::fs::symlink(&note, &link).unwrap();
        let res_link = Command::new(bin)
            .args([
                "tui",
                note.to_str().unwrap(),
                "--dump-frame",
                "80x24",
                "--out-svg-or-txt",
                link.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            !res_link.status.success(),
            "dump must refuse overwriting via symlink"
        );
        assert_eq!(fs::read_to_string(&note).unwrap(), "# Keep me\n");

        let hardlink = dir.path().join("hardlink.md");
        fs::hard_link(&note, &hardlink).unwrap();
        let res_hl = Command::new(bin)
            .args([
                "tui",
                note.to_str().unwrap(),
                "--dump-frame",
                "80x24",
                "--out-svg-or-txt",
                hardlink.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            !res_hl.status.success(),
            "dump must refuse overwriting input hardlink"
        );
        assert_eq!(fs::read_to_string(&note).unwrap(), "# Keep me\n");

        let res_dir_note = Command::new(bin)
            .args([
                "tui",
                dir.path().to_str().unwrap(),
                "--dump-frame",
                "80x24",
                "--out-svg-or-txt",
                note.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            !res_dir_note.status.success(),
            "dump must refuse writing over a note inside input folder"
        );
        assert_eq!(fs::read_to_string(&note).unwrap(), "# Keep me\n");

        let new_inside = dir.path().join("frame.txt");
        let res_dir_new = Command::new(bin)
            .args([
                "tui",
                dir.path().to_str().unwrap(),
                "--dump-frame",
                "80x24",
                "--out-svg-or-txt",
                new_inside.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            !res_dir_new.status.success(),
            "dump must refuse creating a file inside input folder"
        );
        assert!(!new_inside.exists());
    }
}

#[cfg(feature = "automation")]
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
    for flag in ["--mode", "--proto", "--lang", "--theme", "--keymap"] {
        assert!(help_out.contains(flag), "missing {flag} in:\n{help_out}");
    }
    for hint in [
        "F6 / Shift+F6",
        "Ctrl+PageUp / Ctrl+PageDown",
        "gt / gT",
        "Tab / Shift+Tab",
        "Ctrl+W h/l/w step/cycle panes, c close tab",
        "Ctrl+C",
        "Ctrl+Q",
        "vim omits Read",
        "vim merges Read/Edit",
        "keeps turn",
    ] {
        assert!(help_out.contains(hint), "missing {hint:?} in:\n{help_out}");
    }
    for internal in [
        "--dump-frame",
        "--cursor",
        "--out-svg-or-txt",
        "--left-tab",
        "--right-tab",
        "--open-settings",
        "--open-quick-open",
        "--agent-picker",
    ] {
        assert!(
            !help_out.contains(internal),
            "internal flag {internal} leaked into --help:\n{help_out}"
        );
    }

    let dir = tempfile::tempdir().unwrap();
    let state_dir = tempfile::tempdir().unwrap();
    let cfg_dir = state_dir.path().join("cfg");
    let data_dir = state_dir.path().join("data");
    let cache_dir = state_dir.path().join("cache");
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

    // Read mode (folder) - txt & svg (output kept outside input folder)
    let read_txt = state_dir.path().join("read.txt");
    let read_res = Command::new(bin)
        .env("HORTUS_CONFIG_DIR", &cfg_dir)
        .env("HORTUS_DATA_DIR", &data_dir)
        .env("HORTUS_CACHE_DIR", &cache_dir)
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
        .env("HORTUS_CONFIG_DIR", &cfg_dir)
        .env("HORTUS_DATA_DIR", &data_dir)
        .env("HORTUS_CACHE_DIR", &cache_dir)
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
        .env("HORTUS_CONFIG_DIR", &cfg_dir)
        .env("HORTUS_DATA_DIR", &data_dir)
        .env("HORTUS_CACHE_DIR", &cache_dir)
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

#[cfg(feature = "automation")]
#[test]
fn tui_cli_supports_presets_ansi_custom_theme_config_and_booktabs_output() {
    let bin = env!("CARGO_BIN_EXE_hortus");
    let tmp = tempfile::tempdir().unwrap();
    let cfg_dir = tmp.path().join("cfg");
    let themes_dir = cfg_dir.join("themes");
    fs::create_dir_all(&themes_dir).unwrap();
    fs::write(
        cfg_dir.join("config.toml"),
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
"constant.numeric" = "constant"

[palette]
bg = "#142028"
mantle = "#101820"
fg = "#E6EDF3"
accent = "#58A6FF"
heading = "#D2A8FF"
link = "#79C0FF"
keyword = "#FF7B72"
constant = "#FFA657"
"##,
    )
    .unwrap();

    let note = tmp.path().join("sample.md");
    fs::write(
        &note,
        "\
# Theme Check

| 项目 | 数值 | 说明 |
| :--- | :---: | ---: |
| 延迟 | 16ms | 无竖线 |

```rust
pub fn render() -> bool {
    let ok = true;
    ok
}
```
",
    )
    .unwrap();

    // Reads [tui] theme = "custom" from isolated HORTUS_CONFIG_DIR.
    let custom_out = tmp.path().join("custom.txt");
    let res = Command::new(bin)
        .env("HORTUS_CONFIG_DIR", &cfg_dir)
        .args([
            "tui",
            note.to_str().unwrap(),
            "--mode",
            "edit",
            "--proto",
            "ascii",
            "--lang",
            "zh",
            "--cursor",
            "9:5",
            "--dump-frame",
            "120x36",
            "--out-svg-or-txt",
            custom_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
    let out = fs::read_to_string(&custom_out).unwrap();
    assert!(out.contains("custom.toml  UTF-8  "), "{out}");
    assert!(out.contains('─'), "{out}");
    assert!(!out.contains('│'), "{out}");
    assert!(!out.contains("| --- |"), "{out}");
    assert!(!out.contains("```"), "{out}");
    assert!(out.contains("rust"), "{out}");

    // CLI --theme overrides config.toml.
    for slug in ["catppuccin_latte", "gruvbox_dark_medium", "ansi"] {
        let p = tmp.path().join(format!("{slug}.txt"));
        let r = Command::new(bin)
            .env("HORTUS_CONFIG_DIR", &cfg_dir)
            .args([
                "tui",
                note.to_str().unwrap(),
                "--mode",
                "read",
                "--proto",
                "ascii",
                "--lang",
                "zh",
                "--theme",
                slug,
                "--dump-frame",
                "120x36",
                "--out-svg-or-txt",
                p.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        let txt = fs::read_to_string(&p).unwrap();
        assert!(
            txt.contains(&format!("{slug}  UTF-8  ")),
            "missing {slug} in:\n{txt}"
        );
    }
}

#[cfg(feature = "automation")]
#[test]
fn tui_cli_dump_frame_supports_workspace_flags_and_masks_api_key() {
    let bin = env!("CARGO_BIN_EXE_hortus");
    let tmp = tempfile::tempdir().unwrap();
    let cfg_dir = tmp.path().join("cfg");
    let data_dir = tmp.path().join("data");
    let cache_dir = tmp.path().join("cache");
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&cache_dir).unwrap();
    fs::create_dir_all(&vault).unwrap();

    let secret = "sk-cli-secret-mask-test-777888";
    let key_store = hortus_config::FileApiSecretStore::in_data_dir(&data_dir);
    hortus_config::ApiSecretStore::save_key(&key_store, "anthropic", secret).unwrap();

    fs::write(
        vault.join("arch.md"),
        "---\ntags: [arch]\n---\n# 架构说明\n\n参见 [[guide]]。\n",
    )
    .unwrap();
    fs::write(
        vault.join("guide.md"),
        "---\ntags: [guide]\n---\n# 使用说明\n\n正文关键词 search_probe。\n",
    )
    .unwrap();

    // Standalone 100x32 banner.
    let solo_txt = tmp.path().join("solo.txt");
    let solo_res = Command::new(bin)
        .env("HORTUS_CONFIG_DIR", &cfg_dir)
        .env("HORTUS_DATA_DIR", &data_dir)
        .env("HORTUS_CACHE_DIR", &cache_dir)
        .args([
            "tui",
            vault.join("arch.md").to_str().unwrap(),
            "--lang",
            "zh",
            "--proto",
            "ascii",
            "--dump-frame",
            "100x32",
            "--out-svg-or-txt",
            solo_txt.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        solo_res.status.success(),
        "{}",
        String::from_utf8_lossy(&solo_res.stderr)
    );
    let solo_out = fs::read_to_string(&solo_txt).unwrap();
    assert!(
        solo_out.contains("单文件模式 · 不记录文件夹会话"),
        "{solo_out}"
    );
    assert!(solo_out.contains("打开所在文件夹"), "{solo_out}");

    // Folder with --left-tab, --right-tab, --open-quick-open.
    let qo_txt = tmp.path().join("qo.txt");
    let qo_res = Command::new(bin)
        .env("HORTUS_CONFIG_DIR", &cfg_dir)
        .env("HORTUS_DATA_DIR", &data_dir)
        .env("HORTUS_CACHE_DIR", &cache_dir)
        .args([
            "tui",
            vault.to_str().unwrap(),
            "--lang",
            "zh",
            "--proto",
            "ascii",
            "--left-tab",
            "tags",
            "--right-tab",
            "outline",
            "--open-quick-open",
            ">settings",
            "--dump-frame",
            "140x40",
            "--out-svg-or-txt",
            qo_txt.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        qo_res.status.success(),
        "{}",
        String::from_utf8_lossy(&qo_res.stderr)
    );
    let qo_out = fs::read_to_string(&qo_txt).unwrap();
    assert!(qo_out.contains("快速打开"), "{qo_out}");
    assert!(qo_out.contains("打开设置"), "{qo_out}");

    // Folder with --open-settings agent masks saved API key in both txt and svg.
    for ext in ["txt", "svg"] {
        let out_file = tmp.path().join(format!("agent.{ext}"));
        let res = Command::new(bin)
            .env("HORTUS_CONFIG_DIR", &cfg_dir)
            .env("HORTUS_DATA_DIR", &data_dir)
            .env("HORTUS_CACHE_DIR", &cache_dir)
            .args([
                "tui",
                vault.to_str().unwrap(),
                "--lang",
                "zh",
                "--proto",
                "ascii",
                "--open-settings",
                "agent",
                "--dump-frame",
                "140x40",
                "--out-svg-or-txt",
                out_file.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            res.status.success(),
            "{}",
            String::from_utf8_lossy(&res.stderr)
        );
        let content = fs::read_to_string(&out_file).unwrap();
        assert!(!content.contains(secret), "secret leaked into {ext}!");
        assert!(
            content.contains('•'),
            "expected masked key bullets in {ext}"
        );
        for box_ch in ['│', '┌', '┐', '└', '┘', '├', '┤', '┬', '┴', '┼'] {
            assert!(
                !content.contains(box_ch),
                "unexpected box char {box_ch:?} in {ext}"
            );
        }
    }

    // Help mentions user flags and excludes internal snapshot flags.
    let help = Command::new(bin).args(["tui", "--help"]).output().unwrap();
    let help_out = String::from_utf8_lossy(&help.stdout);
    for flag in [
        "--mode", "--proto", "--lang", "--theme", "--keymap", "Ctrl+Z", "Ctrl+G",
    ] {
        assert!(help_out.contains(flag), "missing {flag} in:\n{help_out}");
    }
    for internal in [
        "--dump-frame",
        "--agent-picker",
        "--open-settings",
        "--open-quick-open",
    ] {
        assert!(
            !help_out.contains(internal),
            "internal flag {internal} leaked into --help:\n{help_out}"
        );
    }
}

#[cfg(feature = "automation")]
#[test]
fn tui_language_defaults_to_english_ignoring_locale_and_honors_config_and_cli() {
    let bin = env!("CARGO_BIN_EXE_hortus");
    let tmp = tempfile::tempdir().unwrap();
    let cfg_dir = tmp.path().join("cfg");
    let data_dir = tmp.path().join("data");
    let cache_dir = tmp.path().join("cache");
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Title\n\nBody text.\n").unwrap();

    let run = |extra_args: &[&str]| -> String {
        let out = Command::new(bin)
            .env("HORTUS_CONFIG_DIR", &cfg_dir)
            .env("HORTUS_DATA_DIR", &data_dir)
            .env("HORTUS_CACHE_DIR", &cache_dir)
            .env("LC_ALL", "zh_CN.UTF-8")
            .env("LC_MESSAGES", "zh_CN.UTF-8")
            .env("LANG", "zh_CN.UTF-8")
            .args([
                "tui",
                vault.to_str().unwrap(),
                "--proto",
                "ascii",
                "--dump-frame",
                "120x36",
            ])
            .args(extra_args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };

    // Chinese system locale is ignored: default UI is English.
    let english = run(&[]);
    assert!(english.contains(" Read "), "{english}");
    assert!(english.contains("Settings"), "{english}");
    assert!(english.contains("Files"), "{english}");
    for zh in ["阅读", "编辑", "设置", "文件"] {
        assert!(
            !english.contains(zh),
            "unexpected Chinese {zh} in:\n{english}"
        );
    }

    // Explicit [tui].language = "zh" selects Chinese when --lang is absent.
    fs::write(cfg_dir.join("config.toml"), "[tui]\nlanguage = \"zh\"\n").unwrap();
    let chinese = run(&[]);
    assert!(chinese.contains(" 阅读 "), "{chinese}");
    assert!(chinese.contains("设置"), "{chinese}");
    assert!(chinese.contains("文件"), "{chinese}");

    // Command-line --lang en overrides config.toml.
    let cli_english = run(&["--lang", "en"]);
    assert!(cli_english.contains(" Read "), "{cli_english}");
    assert!(cli_english.contains("Settings"), "{cli_english}");
    for zh in ["阅读", "编辑", "设置"] {
        assert!(
            !cli_english.contains(zh),
            "unexpected Chinese {zh} in:\n{cli_english}"
        );
    }

    // Vim keymap honors config.toml and CLI override.
    let default_en = run(&["--lang", "en", "--mode", "edit"]);
    assert!(!default_en.contains("Normal"), "{default_en}");
    let cli_vim = run(&["--lang", "en", "--mode", "edit", "--keymap", "vim"]);
    assert!(cli_vim.contains("Normal"), "{cli_vim}");

    fs::write(
        cfg_dir.join("config.toml"),
        "[tui]\nlanguage = \"en\"\nkeymap = \"vim\"\n",
    )
    .unwrap();
    let cfg_vim = run(&["--mode", "edit"]);
    assert!(cfg_vim.contains("Normal"), "{cfg_vim}");
    let cli_default = run(&["--mode", "edit", "--keymap", "default"]);
    assert!(!cli_default.contains("Normal"), "{cli_default}");
}

#[cfg(all(feature = "automation", unix))]
#[test]
fn tui_dump_frame_blocks_hardlink_overwrite_and_multihop_dangling_symlinks() {
    let bin = env!("CARGO_BIN_EXE_hortus");
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let note_a = vault.join("a.md");
    fs::write(&note_a, "ORIGINAL_VAULT_CONTENT\n").unwrap();

    // 1. External hardlink pointing to `<vault>/a.md`: atomic rename replaces dir entry,
    // leaving `<vault>/a.md` completely untouched.
    let ext_hl = outside.join("hl.txt");
    fs::hard_link(&note_a, &ext_hl).unwrap();
    let res_hl = Command::new(bin)
        .args([
            "tui",
            vault.to_str().unwrap(),
            "--proto",
            "ascii",
            "--dump-frame",
            "50x12",
            "--out-svg-or-txt",
            ext_hl.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        fs::read_to_string(&note_a).unwrap() == "ORIGINAL_VAULT_CONTENT\n",
        "dump overwrote vault file through external hardlink (status={:?})",
        res_hl.status
    );

    // 2. Multi-hop dangling symlink `b -> a -> <vault>/new.md`: refused, zero file created in vault.
    let vault_new = vault.join("new.md");
    let hop_a = outside.join("hop_a");
    let hop_b = outside.join("hop_b");
    std::os::unix::fs::symlink(&vault_new, &hop_a).unwrap();
    std::os::unix::fs::symlink(&hop_a, &hop_b).unwrap();
    let res_hop = Command::new(bin)
        .args([
            "tui",
            vault.to_str().unwrap(),
            "--proto",
            "ascii",
            "--dump-frame",
            "50x12",
            "--out-svg-or-txt",
            hop_b.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        !res_hop.status.success(),
        "multi-hop symlink into vault must fail"
    );
    assert!(
        !vault_new.exists(),
        "multi-hop symlink must not create file in vault"
    );

    // 3. Symlink loop `loop_x -> loop_y -> loop_x`: refused.
    let loop_x = outside.join("loop_x");
    let loop_y = outside.join("loop_y");
    std::os::unix::fs::symlink(&loop_y, &loop_x).unwrap();
    std::os::unix::fs::symlink(&loop_x, &loop_y).unwrap();
    let res_loop = Command::new(bin)
        .args([
            "tui",
            vault.to_str().unwrap(),
            "--proto",
            "ascii",
            "--dump-frame",
            "50x12",
            "--out-svg-or-txt",
            loop_x.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!res_loop.status.success(), "symlink loop must fail");

    // 4. Dangling directory symlink ancestor `dir_link -> <vault>/missing_sub`: refused.
    let dir_link = outside.join("dir_link");
    std::os::unix::fs::symlink(vault.join("missing_sub"), &dir_link).unwrap();
    let res_dir = Command::new(bin)
        .args([
            "tui",
            vault.to_str().unwrap(),
            "--proto",
            "ascii",
            "--dump-frame",
            "50x12",
            "--out-svg-or-txt",
            dir_link.join("frame.txt").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!res_dir.status.success(), "dangling dir symlink must fail");
    assert!(!vault.join("missing_sub").exists());
}
