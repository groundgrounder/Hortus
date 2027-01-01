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
        solo_out.contains("单文件模式 · Agent 仅文件夹可用"),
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

#[test]
fn tui_non_tty_exits_nonzero_with_zero_stdout_bytes() {
    use std::process::Stdio;
    let bin = env!("CARGO_BIN_EXE_hortus");
    let tmp = tempfile::tempdir().unwrap();
    let note = tmp.path().join("demo.md");
    fs::write(&note, "# Hello\n").unwrap();

    let out = Command::new(bin)
        .args(["tui", note.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(!out.status.success(), "non-TTY tui must exit non-zero");
    assert!(
        out.stdout.is_empty(),
        "non-TTY tui wrote {} bytes to stdout: {:?}",
        out.stdout.len(),
        String::from_utf8_lossy(&out.stdout)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("interactive terminal"),
        "unexpected stderr: {err}"
    );
}

#[cfg(unix)]
fn run_pty_script(script: &str, envs: &[(&str, &str)], cwd: &std::path::Path) -> (i32, Vec<u8>) {
    let out = Command::new("python3")
        .args(["-B", "-c", script])
        .current_dir(cwd)
        .envs(envs.iter().copied())
        .output()
        .expect("python3 pty harness");
    let stdout = out.stdout;
    assert!(
        out.status.success(),
        "python pty harness failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    // First line is exit code integer, remaining bytes are raw PTY stream.
    let nl = stdout.iter().position(|&b| b == b'\n').unwrap();
    let code: i32 = std::str::from_utf8(&stdout[..nl]).unwrap().parse().unwrap();
    (code, stdout[nl + 1..].to_vec())
}

#[cfg(unix)]
#[test]
fn tui_pty_home_guard_fallback_new_file_and_paste_sanitization() {
    let bin = env!("CARGO_BIN_EXE_hortus");
    let tmp = tempfile::tempdir().unwrap();
    let fake_home = tmp.path().join("home");
    let cfg_dir = tmp.path().join("cfg");
    let data_dir = tmp.path().join("data");
    let cache_dir = tmp.path().join("cache");
    let notes_dir = tmp.path().join("notes");
    fs::create_dir_all(&fake_home).unwrap();
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&cache_dir).unwrap();
    fs::create_dir_all(&notes_dir).unwrap();
    fs::write(notes_dir.join("fallback_marker.md"), "# Fallback Ready\n").unwrap();

    let base_envs = [
        ("HOME", fake_home.to_str().unwrap()),
        ("HORTUS_CONFIG_DIR", cfg_dir.to_str().unwrap()),
        ("HORTUS_DATA_DIR", data_dir.to_str().unwrap()),
        ("HORTUS_CACHE_DIR", cache_dir.to_str().unwrap()),
        ("TERM", "xterm-256color"),
    ];

    // 1. Simulated HOME with no session.toml rejects immediately (no alt-screen, < 50 ms over --help baseline) inside a real PTY.
    let pty_reject_script = format!(
        r#"
import fcntl, os, pty, select, struct, subprocess, sys, termios, time
t_help = time.monotonic()
subprocess.run([{bin:?}, "--help"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
help_ms = (time.monotonic() - t_help) * 1000.0
master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 36, 120, 0, 0))
t0 = time.monotonic()
pid = os.fork()
if pid == 0:
    os.setsid()
    fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
    os.dup2(slave, 0); os.dup2(slave, 1); os.dup2(slave, 2)
    os.close(master); os.close(slave)
    os.execv({bin:?}, [{bin:?}, "tui", "--proto", "ascii"])
os.close(slave)
chunks = []
rc = None
deadline = t0 + 3.0
while time.monotonic() < deadline:
    r, _, _ = select.select([master], [], [], 0.05)
    if r:
        try:
            data = os.read(master, 65536)
        except OSError:
            break
        if not data:
            break
        chunks.append(data)
    done, st = os.waitpid(pid, os.WNOHANG)
    if done:
        rc = os.waitstatus_to_exitcode(st)
        break
else:
    os.kill(pid, 9); os.waitpid(pid, 0); rc = -9
if rc is None:
    _, st = os.waitpid(pid, 0)
    rc = os.waitstatus_to_exitcode(st)
os.close(master)
elapsed_ms = (time.monotonic() - t0) * 1000.0
sys.stdout.buffer.write(f"{{rc}}\n".encode())
sys.stdout.buffer.write(f"MS={{elapsed_ms:.2f}} HELP={{help_ms:.2f}}\n".encode())
sys.stdout.buffer.write(b"".join(chunks))
"#
    );
    let (rc, raw) = run_pty_script(&pty_reject_script, &base_envs, &fake_home);
    assert_ne!(rc, 0, "HOME without session.toml must refuse to open");
    let raw_str = String::from_utf8_lossy(&raw);
    let header = raw_str.lines().next().unwrap();
    let mut parts = header.split_whitespace();
    let ms: f64 = parts
        .next()
        .unwrap()
        .strip_prefix("MS=")
        .unwrap()
        .parse()
        .unwrap();
    let help_ms: f64 = parts
        .next()
        .unwrap()
        .strip_prefix("HELP=")
        .unwrap()
        .parse()
        .unwrap();
    eprintln!("PTY HOME rejection elapsed: {ms:.2} ms (help baseline: {help_ms:.2} ms)");
    assert!(
        ms < help_ms + 50.0,
        "PTY HOME rejection took {ms:.2} ms (help={help_ms:.2} ms): {raw_str}"
    );
    assert!(
        !raw_str.contains("\x1b[?1049h"),
        "HOME rejection must not enter alt screen: {raw_str}"
    );
    assert!(
        raw_str.contains("refusing to open"),
        "expected refusal guidance: {raw_str}"
    );

    // 2. With session.toml last_vault, launching from HOME opens that folder cleanly.
    let session_toml = format!(
        "last_vault = {:?}\nrecent = []\n",
        notes_dir.to_string_lossy()
    );
    fs::write(cache_dir.join("session.toml"), session_toml).unwrap();
    let pty_fallback_script = format!(
        r#"
import fcntl, os, pty, select, struct, sys, termios, time
master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 36, 120, 0, 0))
pid = os.fork()
if pid == 0:
    os.setsid()
    fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
    os.dup2(slave, 0); os.dup2(slave, 1); os.dup2(slave, 2)
    os.close(master); os.close(slave)
    os.execv({bin:?}, [{bin:?}, "tui", "--proto", "ascii", "--lang", "en"])
os.close(slave)
chunks = []
sent_quit = False
deadline = time.monotonic() + 5.0
rc = None
while time.monotonic() < deadline:
    r, _, _ = select.select([master], [], [], 0.05)
    if r:
        try:
            data = os.read(master, 65536)
        except OSError:
            break
        if not data:
            break
        chunks.append(data)
        buf = b"".join(chunks)
        if not sent_quit and b"Fallback Ready" in buf:
            os.write(master, b"\x11")
            sent_quit = True
    done, st = os.waitpid(pid, os.WNOHANG)
    if done:
        rc = os.waitstatus_to_exitcode(st)
        break
else:
    os.kill(pid, 9); os.waitpid(pid, 0); rc = -9
if rc is None:
    _, st = os.waitpid(pid, 0)
    rc = os.waitstatus_to_exitcode(st)
os.close(master)
sys.stdout.buffer.write(f"{{rc}}\n".encode())
sys.stdout.buffer.write(b"".join(chunks))
"#
    );
    let (rc2, raw2) = run_pty_script(&pty_fallback_script, &base_envs, &fake_home);
    assert_eq!(rc2, 0, "fallback launch must exit 0");
    let text2 = String::from_utf8_lossy(&raw2);
    assert!(
        text2.contains("Fallback Ready"),
        "fallback note not rendered"
    );
    assert!(
        text2.contains("Opened last note folder"),
        "missing fallback toast"
    );

    // 3. New non-existent file opens, accepts sanitized bracketed paste, saves, and leaks zero raw controls/PUA.
    let new_note = tmp.path().join("new_note.md");
    assert!(!new_note.exists());
    let pty_new_paste_script = format!(
        r#"
import fcntl, os, pty, select, struct, sys, termios, time
master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 36, 120, 0, 0))
pid = os.fork()
if pid == 0:
    os.setsid()
    fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
    os.dup2(slave, 0); os.dup2(slave, 1); os.dup2(slave, 2)
    os.close(master); os.close(slave)
    os.execv({bin:?}, [{bin:?}, "tui", {note:?}, "--proto", "ascii", "--lang", "en"])
os.close(slave)
chunks = []
stage = 0
stage_at = 0.0
deadline = time.monotonic() + 6.0
rc = None
paste_start = 0
while time.monotonic() < deadline:
    r, _, _ = select.select([master], [], [], 0.05)
    if r:
        try:
            data = os.read(master, 65536)
        except OSError:
            break
        if not data:
            break
        chunks.append(data)
    joined = b"".join(chunks)
    if stage == 0 and b"new_note.md" in joined:
        paste_start = len(joined)
        payload = b"\x1b[200~PASTE_A\x01\x03\x17\x1b[31m\xf4\x8e\xbb\xae\xee\x80\x80PASTE_B\x1b[201~"
        os.write(master, payload)
        stage = 1
        stage_at = time.monotonic()
    elif stage == 1 and (b"PASTE_B" in joined[paste_start:] or time.monotonic() - stage_at > 1.0):
        os.write(master, b"\x13")  # Ctrl+S
        stage = 2
        stage_at = time.monotonic()
    elif stage == 2 and (b"Saved" in joined[paste_start:] or time.monotonic() - stage_at > 1.0):
        os.write(master, b"\x11")  # Ctrl+Q
        stage = 3
    done, st = os.waitpid(pid, os.WNOHANG)
    if done:
        rc = os.waitstatus_to_exitcode(st)
        break
else:
    os.kill(pid, 9); os.waitpid(pid, 0); rc = -9
if rc is None:
    _, st = os.waitpid(pid, 0)
    rc = os.waitstatus_to_exitcode(st)
os.close(master)
after_paste = b"".join(chunks)[paste_start:]
sys.stdout.buffer.write(f"{{rc}}\n".encode())
sys.stdout.buffer.write(after_paste)
"#,
        note = new_note.to_str().unwrap()
    );
    let (rc3, after_paste) = run_pty_script(&pty_new_paste_script, &base_envs, tmp.path());
    assert_eq!(rc3, 0, "new file PTY session must exit 0");
    assert!(new_note.exists(), "new_note.md must be created on Ctrl+S");
    assert_eq!(fs::read_to_string(&new_note).unwrap(), "PASTE_A[31mPASTE_B");
    for forbidden_bytes in [
        &b"\x01"[..],
        &b"\x03"[..],
        &b"\x17"[..],
        &b"\x1b[31m"[..],
        "\u{10EEEE}".as_bytes(),
        "\u{E000}".as_bytes(),
    ] {
        assert!(
            !after_paste
                .windows(forbidden_bytes.len())
                .any(|w| w == forbidden_bytes),
            "PTY output leaked {forbidden_bytes:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn tui_pty_sigterm_and_sighup_restore_terminal_and_leak_zero_sessions() {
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
    fs::write(vault.join("note.md"), "# Signal Test\n\nbody\n").unwrap();

    for (sig_name, sig_num) in [("SIGTERM", 15), ("SIGHUP", 1)] {
        let script = format!(
            r#"
import os, pty, select, signal, struct, sys, termios, time, fcntl
master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
pid = os.fork()
if pid == 0:
    os.setsid()
    fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
    os.dup2(slave, 0); os.dup2(slave, 1); os.dup2(slave, 2)
    os.close(master); os.close(slave)
    os.execv({bin:?}, [{bin:?}, "tui", {vault:?}, "--proto", "ascii", "--lang", "en"])
chunks = []
deadline = time.monotonic() + 6.0
sent = False
raw_seen = False
rc = None
while time.monotonic() < deadline:
    r, _, _ = select.select([master], [], [], 0.05)
    if r:
        try:
            data = os.read(master, 65536)
        except OSError:
            break
        if not data:
            break
        chunks.append(data)
    joined = b"".join(chunks)
    if not sent and b"note.md" in joined:
        attrs = termios.tcgetattr(slave)
        raw_seen = not (attrs[3] & termios.ICANON) and not (attrs[3] & termios.ECHO)
        os.kill(pid, {sig_num})
        sent = True
    done, st = os.waitpid(pid, os.WNOHANG)
    if done:
        rc = os.waitstatus_to_exitcode(st)
        break
else:
    os.kill(pid, signal.SIGKILL); os.waitpid(pid, 0); rc = -9
if rc is None:
    _, st = os.waitpid(pid, 0)
    rc = os.waitstatus_to_exitcode(st)
# Drain any trailing teardown bytes written before exit.
while True:
    r, _, _ = select.select([master], [], [], 0.05)
    if not r:
        break
    try:
        data = os.read(master, 65536)
    except OSError:
        break
    if not data:
        break
    chunks.append(data)
after = termios.tcgetattr(slave)
icanon_restored = bool(after[3] & termios.ICANON)
echo_restored = bool(after[3] & termios.ECHO)
os.close(master); os.close(slave)
sys.stdout.buffer.write(f"{{rc}}|{{int(raw_seen)}}|{{int(icanon_restored)}}|{{int(echo_restored)}}\n".encode())
sys.stdout.buffer.write(b"".join(chunks))
"#,
            vault = vault.to_str().unwrap(),
        );
        let out = Command::new("python3")
            .args(["-c", &script])
            .env("HORTUS_CONFIG_DIR", &cfg_dir)
            .env("HORTUS_DATA_DIR", &data_dir)
            .env("HORTUS_CACHE_DIR", &cache_dir)
            .env_remove("TMUX")
            .env_remove("STY")
            .env_remove("ZELLIJ")
            .env("TERM", "xterm-kitty")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{sig_name} helper failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let nl = out.stdout.iter().position(|&b| b == b'\n').unwrap();
        let header = String::from_utf8_lossy(&out.stdout[..nl]);
        let parts: Vec<&str> = header.split('|').collect();
        assert_eq!(parts[0], "0", "{sig_name} exit header={header}");
        assert_eq!(parts[1], "1", "{sig_name} never entered raw mode");
        assert_eq!(parts[2], "1", "{sig_name} failed to restore ICANON");
        assert_eq!(parts[3], "1", "{sig_name} failed to restore ECHO");
        let stream = &out.stdout[nl + 1..];
        for seq in [
            b"\x1b[?1049l".as_slice(),
            b"\x1b[?1006l\x1b[?1000l".as_slice(),
            b"\x1b[<1u".as_slice(),
            b"\x1b[?25h".as_slice(),
        ] {
            assert!(
                stream.windows(seq.len()).any(|w| w == seq),
                "{sig_name} output missing restore sequence {seq:?}"
            );
        }
        let sessions_dir = data_dir.join("agent-sessions");
        let count = if sessions_dir.is_dir() {
            fs::read_dir(&sessions_dir).unwrap().count()
        } else {
            0
        };
        assert_eq!(count, 0, "{sig_name} leaked {count} snapshot session(s)");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn tui_pty_mountpoint_root_cross_volume_save_cleans_up_temp_dir() {
    let bin = env!("CARGO_BIN_EXE_hortus");
    let probe = Command::new("unshare").args(["-r", "-m", "true"]).status();
    if !matches!(probe, Ok(st) if st.success()) {
        eprintln!("skipping mountpoint-root cross-volume test: unshare -r -m unavailable");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let cfg_dir = tmp.path().join("cfg");
    let data_dir = tmp.path().join("data");
    let cache_dir = tmp.path().join("cache");
    let mount_root = tmp.path().join("mnt_vault");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&cache_dir).unwrap();
    fs::create_dir_all(&mount_root).unwrap();

    let inner_py = format!(
        r#"
import os, pty, select, struct, sys, termios, time, fcntl
note = os.path.join({mnt:?}, "note.md")
with open(note, "w") as f:
    f.write("base\n")
assert os.stat({mnt:?}).st_dev != os.stat({cache:?}).st_dev
master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
pid = os.fork()
if pid == 0:
    os.setsid()
    fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
    os.dup2(slave, 0); os.dup2(slave, 1); os.dup2(slave, 2)
    os.close(master); os.close(slave)
    os.execv({bin:?}, [{bin:?}, "tui", {mnt:?}, "--mode", "edit", "--proto", "ascii", "--lang", "en"])
os.close(slave)
chunks = []
stage = 0
stage_at = 0.0
deadline = time.monotonic() + 8.0
rc = None
while time.monotonic() < deadline:
    r, _, _ = select.select([master], [], [], 0.05)
    if r:
        try:
            data = os.read(master, 65536)
        except OSError:
            break
        if not data:
            break
        chunks.append(data)
    joined = b"".join(chunks)
    if stage == 0 and b"note.md" in joined:
        os.write(master, b"X")
        stage = 1
        stage_at = time.monotonic()
    elif stage == 1 and time.monotonic() - stage_at > 0.2:
        os.write(master, b"\x13")
        stage = 2
        stage_at = time.monotonic()
    elif stage == 2 and (b"Saved" in joined or time.monotonic() - stage_at > 1.0):
        os.write(master, b"\x11")
        stage = 3
    done, st = os.waitpid(pid, os.WNOHANG)
    if done:
        rc = os.waitstatus_to_exitcode(st)
        break
else:
    os.kill(pid, 9); os.waitpid(pid, 0); rc = -9
if rc is None:
    _, st = os.waitpid(pid, 0)
    rc = os.waitstatus_to_exitcode(st)
os.close(master)
content = open(note).read()
leftover = os.path.exists(os.path.join({mnt:?}, ".hortus-tmp-save"))
print(f"{{rc}}|{{int(leftover)}}|{{content!r}}")
"#,
        mnt = mount_root.to_str().unwrap(),
        cache = cache_dir.to_str().unwrap(),
    );
    let out = Command::new("unshare")
        .args([
            "-r",
            "-m",
            "sh",
            "-c",
            &format!(
                "mount -t tmpfs tmpfs '{}' && exec python3 -c {}",
                mount_root.display(),
                shell_quote(&inner_py)
            ),
        ])
        .env("HORTUS_CONFIG_DIR", &cfg_dir)
        .env("HORTUS_DATA_DIR", &data_dir)
        .env("HORTUS_CACHE_DIR", &cache_dir)
        .env("TMPDIR", &cache_dir)
        .env("TERM", "xterm-256color")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "unshare test failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let line = String::from_utf8_lossy(&out.stdout);
    let line = line.trim();
    assert!(
        line.starts_with("0|0|") && line.contains("X"),
        "unexpected mountpoint save result: {line}"
    );
}

#[cfg(target_os = "linux")]
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

#[cfg(unix)]
#[test]
fn tui_tmux_pty_omits_kitty_keyboard_enable_and_honors_mouse_false() {
    let bin = env!("CARGO_BIN_EXE_hortus");
    let tmp = tempfile::tempdir().unwrap();
    let cfg_dir = tmp.path().join("cfg");
    let data_dir = tmp.path().join("data");
    let cache_dir = tmp.path().join("cache");
    let note = tmp.path().join("note.md");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::write(cfg_dir.join("config.toml"), "[tui]\nmouse = false\n").unwrap();
    fs::write(&note, "# Tmux Check\n").unwrap();

    let py = format!(
        r#"
import fcntl, os, pty, select, struct, termios, time
master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
pid = os.fork()
if pid == 0:
    os.setsid()
    fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
    os.dup2(slave, 0); os.dup2(slave, 1); os.dup2(slave, 2)
    os.close(master); os.close(slave)
    os.execv({bin:?}, [{bin:?}, "tui", {note:?}, "--lang", "en"])
os.close(slave)
chunks = []
sent_quit = False
deadline = time.monotonic() + 8.0
rc = None
while time.monotonic() < deadline:
    r, _, _ = select.select([master], [], [], 0.05)
    if r:
        try:
            data = os.read(master, 65536)
        except OSError:
            break
        if not data:
            break
        chunks.append(data)
    joined = b"".join(chunks)
    if not sent_quit and b"note.md" in joined:
        os.write(master, b"\x11")
        sent_quit = True
    done, st = os.waitpid(pid, os.WNOHANG)
    if done:
        rc = os.waitstatus_to_exitcode(st)
        break
else:
    os.kill(pid, 9); os.waitpid(pid, 0); rc = -9
if rc is None:
    _, st = os.waitpid(pid, 0)
    rc = os.waitstatus_to_exitcode(st)
os.close(master)
joined = b"".join(chunks)
has_kbd_on = b"\x1b[>1u" in joined
has_mouse_on = b"\x1b[?1000h" in joined
print(f"{{rc}}|{{int(has_kbd_on)}}|{{int(has_mouse_on)}}")
"#,
        bin = bin,
        note = note.to_str().unwrap(),
    );
    let out = Command::new("python3")
        .args(["-c", &py])
        .env("HORTUS_CONFIG_DIR", &cfg_dir)
        .env("HORTUS_DATA_DIR", &data_dir)
        .env("HORTUS_CACHE_DIR", &cache_dir)
        .env("TMPDIR", tmp.path())
        .env("TERM", "xterm-256color")
        .env("TMUX", "/tmp/tmux-test/default,1,0")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "python3 pty failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let line = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        line.trim(),
        "0|0|0",
        "expected clean exit with no kitty kbd enable and no mouse enable in TMUX + mouse=false: {line}"
    );
}
