use hortus_config::{Directories, InMemoryApiSecretStore};
use hortus_tui::dump::dump_workspace_frame;
use hortus_tui::i18n::Lang;
use hortus_tui::protocol::ProtoArg;
use hortus_tui::session::Mode;
use hortus_tui::workspace::{
    LiveApiConnectionTester, OpenOptions, RightTab, SettingsTab, Workspace, WorkspaceEnv,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FORBIDDEN_BOX_CHARS: [char; 10] = ['│', '┌', '┐', '└', '┘', '├', '┤', '┬', '┴', '┼'];
const SNAPSHOT_CONFIG_DIR: &str = "/example/hortus-config";

fn populate_vault(root: &Path) {
    fs::create_dir_all(root).unwrap();
    fs::write(
        root.join("alpha.md"),
        "\
---
tags: [arch, tui]
---
# 终端架构总览

本文记录工作区结构，详见 [[beta#核心接口]] 与 #arch。

```mermaid
flowchart LR
  A[本地文件] --> B[文档会话]
  B --> C[终端内联]
```

| 项目 | 行为 |
| :--- | :--- |
| 搜索 | 实时命中正文 |
| 渲染 | 图表与表格 |
",
    )
    .unwrap();
    fs::write(
        root.join("beta.md"),
        "\
---
tags: [notes]
---
# 设计说明

第一段普通文字。

## 核心接口

这里是 evidence_token 检索关键词，反向引用 [[alpha]]。
",
    )
    .unwrap();
}

fn snapshot_dirs(tmp: &tempfile::TempDir) -> Directories {
    Directories {
        config: PathBuf::from(SNAPSHOT_CONFIG_DIR),
        cache: tmp.path().join("cache"),
        data: tmp.path().join("data"),
    }
}

fn snapshot_env(dirs: Directories, create_history_snapshot: bool) -> WorkspaceEnv {
    WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        create_history_snapshot,
    )
}

fn open_options(mode: Option<Mode>, proto_arg: ProtoArg) -> OpenOptions {
    OpenOptions {
        mode,
        proto_arg: Some(proto_arg),
        theme: None,
        lang: Lang::Zh,
    }
}

fn write_snapshot(
    evidence_dir: &Path,
    name: &str,
    extension: &str,
    ws: &mut Workspace,
    cols: u16,
    rows: u16,
) -> String {
    let dummy = if extension == "svg" {
        Path::new("frame.svg")
    } else {
        Path::new("frame.txt")
    };
    let first = dump_workspace_frame(ws, cols, rows, false, Some(dummy)).unwrap();
    let second = dump_workspace_frame(ws, cols, rows, false, Some(dummy)).unwrap();
    assert_eq!(
        first, second,
        "snapshot {name}.{extension} must be deterministic across consecutive renders"
    );
    fs::write(evidence_dir.join(format!("{name}.{extension}")), &first).unwrap();
    first
}

fn assert_clean_snapshot(content: &str, label: &str, secret: &str) {
    for ch in FORBIDDEN_BOX_CHARS {
        assert!(
            !content.contains(ch),
            "{label} contains forbidden box-drawing char {ch:?}"
        );
    }
    assert!(
        !content.contains(secret),
        "{label} leaked a plaintext secret"
    );
    assert!(
        !content.contains("sk-"),
        "{label} contains a key-like plaintext token"
    );
}

#[test]
fn exports_and_validates_workspace_snapshots_when_evidence_dir_is_set() {
    let Ok(evidence) = std::env::var("ANULUS_EVIDENCE_DIR") else {
        println!("ANULUS_EVIDENCE_DIR is not set; skipping evidence snapshot export");
        return;
    };
    let evidence_dir = PathBuf::from(evidence);
    fs::create_dir_all(&evidence_dir).unwrap();
    let secret = "sk-evidence-secret-token-98765";

    // 1. Folder workspace: three panes, modified beta.md listed in Changes with diff preview + restore.
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let dirs = snapshot_dirs(&tmp);
    let env = snapshot_env(dirs, true);
    let mut ws =
        Workspace::open(&vault, open_options(Some(Mode::Read), ProtoArg::Kitty), env).unwrap();
    let beta = vault.join("beta.md");
    let mut beta_text = fs::read_to_string(&beta).unwrap();
    beta_text.push_str("\n新增审阅行 evidence_change\n");
    fs::write(&beta, beta_text).unwrap();
    ws.refresh_changes();
    assert!(
        !ws.changes.is_empty(),
        "folder snapshot needs a change entry"
    );
    ws.right_tab = RightTab::Changes;
    ws.right_selected = 0;
    let folder_txt = write_snapshot(
        &evidence_dir,
        "workspace-folder-140x40",
        "txt",
        &mut ws,
        140,
        40,
    );
    let folder_svg = write_snapshot(
        &evidence_dir,
        "workspace-folder-140x40",
        "svg",
        &mut ws,
        140,
        40,
    );
    assert_clean_snapshot(&folder_txt, "workspace-folder-140x40.txt", secret);
    assert_clean_snapshot(&folder_svg, "workspace-folder-140x40.svg", secret);
    for expected in ["文件", "大纲", "反链", "改动", "Agent", "beta.md", "恢复"] {
        assert!(
            folder_txt.contains(expected),
            "folder snapshot missing {expected:?}:\n{folder_txt}"
        );
    }
    assert!(
        folder_txt.contains('█'),
        "folder snapshot should exercise image placeholder cells before validation"
    );

    // 2. Standalone 100x32: banner + open-containing-folder action.
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let dirs = snapshot_dirs(&tmp);
    let env = snapshot_env(dirs, false);
    let mut ws = Workspace::open(
        &vault.join("alpha.md"),
        open_options(None, ProtoArg::Kitty),
        env,
    )
    .unwrap();
    let standalone_txt = write_snapshot(
        &evidence_dir,
        "workspace-standalone-100x32",
        "txt",
        &mut ws,
        100,
        32,
    );
    let standalone_svg = write_snapshot(
        &evidence_dir,
        "workspace-standalone-100x32",
        "svg",
        &mut ws,
        100,
        32,
    );
    assert_clean_snapshot(&standalone_txt, "workspace-standalone-100x32.txt", secret);
    assert_clean_snapshot(&standalone_svg, "workspace-standalone-100x32.svg", secret);
    assert!(
        standalone_txt.contains("单文件模式 · 不记录文件夹会话"),
        "{standalone_txt}"
    );
    assert!(
        standalone_txt.contains("打开所在文件夹"),
        "{standalone_txt}"
    );

    // 3. Settings Appearance overlay: real config path, five theme families + ANSI, zero placeholder residue.
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let dirs = snapshot_dirs(&tmp);
    let env = snapshot_env(dirs, true);
    let mut ws =
        Workspace::open(&vault, open_options(Some(Mode::Read), ProtoArg::Kitty), env).unwrap();
    ws.open_settings(SettingsTab::Appearance);
    let appearance_txt = write_snapshot(
        &evidence_dir,
        "workspace-settings-appearance-140x40",
        "txt",
        &mut ws,
        140,
        40,
    );
    let appearance_svg = write_snapshot(
        &evidence_dir,
        "workspace-settings-appearance-140x40",
        "svg",
        &mut ws,
        140,
        40,
    );
    assert_clean_snapshot(
        &appearance_txt,
        "workspace-settings-appearance-140x40.txt",
        secret,
    );
    assert_clean_snapshot(
        &appearance_svg,
        "workspace-settings-appearance-140x40.svg",
        secret,
    );
    assert!(
        !appearance_txt.contains('█') && !appearance_svg.contains('█'),
        "settings overlay left placeholder cells behind"
    );
    for expected in [
        "色彩主题",
        "Catppuccin",
        "Tokyo Night",
        "Gruvbox",
        "Kanagawa",
        "Rosé Pine",
        "终端 16 色 · ansi",
        "/example/hortus-config/themes/custom.toml",
    ] {
        assert!(
            appearance_txt.contains(expected),
            "appearance snapshot missing {expected:?}:\n{appearance_txt}"
        );
    }

    // 4. Settings Agent overlay: masked secret, show/test actions, MCP snippet, zero residue.
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let dirs = snapshot_dirs(&tmp);
    let env = snapshot_env(dirs, true);
    let mut ws =
        Workspace::open(&vault, open_options(Some(Mode::Read), ProtoArg::Kitty), env).unwrap();
    ws.open_settings(SettingsTab::Agent);
    ws.settings.api_key_draft = secret.to_owned();
    ws.settings.show_api_key = false;
    let agent_txt = write_snapshot(
        &evidence_dir,
        "workspace-settings-agent-140x40",
        "txt",
        &mut ws,
        140,
        40,
    );
    let agent_svg = write_snapshot(
        &evidence_dir,
        "workspace-settings-agent-140x40",
        "svg",
        &mut ws,
        140,
        40,
    );
    assert_clean_snapshot(&agent_txt, "workspace-settings-agent-140x40.txt", secret);
    assert_clean_snapshot(&agent_svg, "workspace-settings-agent-140x40.svg", secret);
    assert!(
        !agent_txt.contains('█') && !agent_svg.contains('█'),
        "agent settings overlay left placeholder cells behind"
    );
    for expected in [
        "Anthropic API",
        "OpenAI 兼容",
        "•",
        "显示",
        "测试连接",
        "MCP 服务",
    ] {
        assert!(
            agent_txt.contains(expected),
            "agent snapshot missing {expected:?}:\n{agent_txt}"
        );
    }
}
