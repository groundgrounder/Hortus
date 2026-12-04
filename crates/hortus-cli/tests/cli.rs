use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

fn contains_han(value: &str) -> bool {
    value.chars().any(
        |character| matches!(character as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff),
    )
}

struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "hortus-cli-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn invoke(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_hortus"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn render_selects_block_theme_width_and_collapsed_nodes() {
    let sandbox = Sandbox::new();
    let markdown = "# Integration fixture\n```mermaid\nsequenceDiagram\nA->>B: first block\n```\n~~~mermaid\nflowchart TB\nR[Root] --> A[Branch]\nA --> B[Hidden one]\nA --> C[Hidden two]\nR --> D[Other section]\n~~~\n";
    std::fs::create_dir(sandbox.0.join("notes")).unwrap();
    std::fs::write(sandbox.0.join("notes/note.md"), markdown).unwrap();
    let result = sandbox.invoke(&[
        "mermaid",
        "render",
        "notes/note.md",
        "--block",
        "2",
        "--width",
        "1100",
        "--theme",
        "dark",
        "--collapse",
        "A",
        "--out",
        "diagram.svg",
        "--metrics",
        "metrics.json",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let svg = std::fs::read_to_string(sandbox.0.join("diagram.svg")).unwrap();
    assert!(svg.contains("<svg") && svg.contains("+2") && svg.contains("textLength="));
    assert!(!svg.contains("Hidden"));
    let metrics: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(sandbox.0.join("metrics.json")).unwrap())
            .unwrap();
    assert_eq!(metrics["columns"], 2);
    assert_eq!(metrics["horizontal_overflow"], false);
    assert_eq!(metrics["node_overlaps"], 0);
    assert!(metrics["min_font_px"].as_f64().unwrap() >= 13.6);
    assert!(!metrics["fonts"].as_array().unwrap().is_empty());
    assert_eq!(
        std::fs::read_to_string(sandbox.0.join("notes/note.md")).unwrap(),
        markdown
    );
    assert_eq!(
        std::fs::read_dir(sandbox.0.join("notes")).unwrap().count(),
        1
    );
}

#[test]
fn errors_have_nonzero_exit_codes_and_do_not_write_output() {
    let sandbox = Sandbox::new();
    for (source, diagnostic) in [
        ("zenuml\n  A->B: hi", "Unsupported"),
        (
            "flowchart LR\nA --> B\nlinkStyle 0 stroke:#f00",
            "Unsupported",
        ),
        ("flowchart TB\nA[unclosed", "Syntax"),
    ] {
        std::fs::write(
            sandbox.0.join("note.md"),
            format!("```mermaid\n{source}\n```\n"),
        )
        .unwrap();
        let result = sandbox.invoke(&["mermaid", "render", "note.md", "--out", "diagram.svg"]);
        assert!(!result.status.success());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(diagnostic));
        assert!(
            !contains_han(&stderr),
            "CLI error output must be English: {stderr}"
        );
        assert!(!sandbox.0.join("diagram.svg").exists());
    }
    std::fs::write(
        sandbox.0.join("note.md"),
        "```mermaid\nflowchart TB\nA --> B\n```\n",
    )
    .unwrap();
    for options in [
        vec!["--block", "0"],
        vec!["--block", "2"],
        vec!["--width", "NaN"],
        vec!["--width", "100"],
        vec!["--theme", "invalid"],
        vec!["--unknown", "value"],
    ] {
        let mut args = vec!["mermaid", "render", "note.md", "--out", "diagram.svg"];
        args.extend(options);
        assert!(!sandbox.invoke(&args).status.success());
    }
    let help = sandbox.invoke(&["--help"]);
    assert!(help.status.success());
    let stdout = String::from_utf8_lossy(&help.stdout);
    assert!(stdout.starts_with("Usage: hortus"), "{stdout}");
    assert!(stdout.contains("hortus guide") && stdout.contains("hortus mcp [--vault DIR]"));
    assert!(stdout.contains("hortus mermaid render"));
    assert!(
        !contains_han(&stdout),
        "CLI help output must be English: {stdout}"
    );
    assert!(
        !sandbox
            .invoke(&["mermaid", "render", "note.md"])
            .status
            .success()
    );
    for arguments in [vec!["mcp", "--bogus"], vec!["mcp", "--vault"]] {
        let error = sandbox.invoke(&arguments);
        assert!(!error.status.success(), "{arguments:?}");
        assert!(String::from_utf8_lossy(&error.stderr).is_ascii());
    }
}

#[test]
fn never_overwrites_source_or_conflicting_outputs() {
    let sandbox = Sandbox::new();
    let source = "```mermaid\nflowchart TB\nA --> B\n```\n";
    std::fs::write(sandbox.0.join("note.md"), source).unwrap();
    assert!(
        !sandbox
            .invoke(&["mermaid", "render", "note.md", "--out", "note.md"])
            .status
            .success()
    );
    assert!(
        !sandbox
            .invoke(&[
                "mermaid",
                "render",
                "note.md",
                "--out",
                "diagram.svg",
                "--metrics",
                "diagram.svg"
            ])
            .status
            .success()
    );
    assert!(
        !sandbox
            .invoke(&[
                "mermaid",
                "render",
                "note.md",
                "--out",
                "diagram.svg",
                "--metrics",
                "note.md"
            ])
            .status
            .success()
    );
    #[cfg(unix)]
    {
        std::fs::hard_link(sandbox.0.join("note.md"), sandbox.0.join("hard.md")).unwrap();
        assert!(
            !sandbox
                .invoke(&["mermaid", "render", "note.md", "--out", "hard.md"])
                .status
                .success()
        );
        std::os::unix::fs::symlink(sandbox.0.join("note.md"), sandbox.0.join("alias.md")).unwrap();
        assert!(
            !sandbox
                .invoke(&["mermaid", "render", "note.md", "--out", "alias.md"])
                .status
                .success()
        );
    }
    assert_eq!(
        std::fs::read_to_string(sandbox.0.join("note.md")).unwrap(),
        source
    );
}

#[test]
fn sequence_diagrams_render_with_svg_metrics_and_scene() {
    let sandbox = Sandbox::new();
    let source = concat!(
        "# 时序图\n\n```mermaid\n",
        "sequenceDiagram\n",
        "  participant U as 你\n",
        "  participant M as Hortus\n",
        "  U->>M: 发送当前笔记\n",
        "  M-->>U: 刷新阅读视图，列出本次改动\n",
        "  Note over U,M: 本地渲染\n",
        "```\n",
    );
    std::fs::write(sandbox.0.join("note.md"), source).unwrap();
    let result = sandbox.invoke(&[
        "mermaid",
        "render",
        "note.md",
        "--width",
        "700",
        "--theme",
        "dark",
        "--out",
        "diagram.svg",
        "--metrics",
        "metrics.json",
        "--scene",
        "scene.json",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let svg = std::fs::read_to_string(sandbox.0.join("diagram.svg")).unwrap();
    assert!(svg.contains("aria-label=\"Mermaid sequence diagram\""));
    assert!(svg.contains("stroke-dasharray") && svg.contains("你"));
    let metrics: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(sandbox.0.join("metrics.json")).unwrap())
            .unwrap();
    assert_eq!(metrics["columns"], 1);
    assert_eq!(metrics["horizontal_overflow"], false);
    assert_eq!(metrics["node_overlaps"], 0);
    assert!(metrics["min_font_px"].as_f64().unwrap() >= 13.6);
    assert_eq!(metrics["diagram_kind"], "sequence");
    // 两次渲染的语义场景一致；hit 覆盖参与者、消息与便签。
    let scene: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(sandbox.0.join("scene.json")).unwrap())
            .unwrap();
    let hits = scene["hit_regions"].as_array().unwrap();
    let ids: Vec<&str> = hits
        .iter()
        .map(|hit| hit["node_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["U", "M", "msg-1", "msg-2", "note-1"]);
    assert_eq!(scene["metrics"]["diagram_kind"], "sequence");
    let second = sandbox.invoke(&[
        "mermaid",
        "render",
        "note.md",
        "--width",
        "700",
        "--theme",
        "dark",
        "--out",
        "second.svg",
        "--scene",
        "second-scene.json",
    ]);
    assert!(second.status.success());
    assert_eq!(
        std::fs::read_to_string(sandbox.0.join("scene.json")).unwrap(),
        std::fs::read_to_string(sandbox.0.join("second-scene.json")).unwrap()
    );
}

#[test]
fn state_diagrams_render_with_svg_metrics_and_scene() {
    let sandbox = Sandbox::new();
    let fixture = include_str!("../../../fixtures/mermaid/state/lifecycle.mmd");
    std::fs::write(
        sandbox.0.join("note.md"),
        format!("\x60\x60\x60mermaid\n{fixture}\x60\x60\x60\n"),
    )
    .unwrap();
    let result = sandbox.invoke(&[
        "mermaid",
        "render",
        "note.md",
        "--width",
        "700",
        "--theme",
        "dark",
        "--out",
        "diagram.svg",
        "--metrics",
        "metrics.json",
        "--scene",
        "scene.json",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let svg = std::fs::read_to_string(sandbox.0.join("diagram.svg")).unwrap();
    assert!(svg.contains("aria-label=\"Mermaid state diagram\"") && svg.contains("套接字"));
    let json_file = |name| {
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(sandbox.0.join(name)).unwrap())
            .unwrap()
    };
    let metrics = json_file("metrics.json");
    assert_eq!(metrics["diagram_kind"], "state");
    assert_eq!(metrics["horizontal_overflow"], false);
    assert_eq!(metrics["node_overlaps"], 0);
    let scene = json_file("scene.json");
    assert_eq!(scene["metrics"]["layout_ms"], 0.0);
    assert_eq!(scene["hit_regions"].as_array().unwrap().len(), 11);
}

#[test]
fn class_diagrams_render_with_svg_metrics_and_scene() {
    let sandbox = Sandbox::new();
    let fixture = include_str!("../../../fixtures/mermaid/class/domain-model.mmd");
    std::fs::write(
        sandbox.0.join("note.md"),
        format!("\x60\x60\x60mermaid\n{fixture}\x60\x60\x60\n"),
    )
    .unwrap();
    let result = sandbox.invoke(&[
        "mermaid",
        "render",
        "note.md",
        "--width",
        "700",
        "--theme",
        "light",
        "--out",
        "diagram.svg",
        "--metrics",
        "metrics.json",
        "--scene",
        "scene.json",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let svg = std::fs::read_to_string(sandbox.0.join("diagram.svg")).unwrap();
    assert!(
        svg.contains("aria-label=\"Mermaid class diagram\"") && svg.contains("OrderRepository")
    );
    let json_file = |name| {
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(sandbox.0.join(name)).unwrap())
            .unwrap()
    };
    let metrics = json_file("metrics.json");
    assert_eq!(metrics["diagram_kind"], "class");
    assert_eq!(metrics["horizontal_overflow"], false);
    assert_eq!(metrics["node_overlaps"], 0);
    assert!(metrics["min_font_px"].as_f64().unwrap() >= 12.5);
    let scene = json_file("scene.json");
    assert_eq!(scene["metrics"]["layout_ms"], 0.0);
    let hits = scene["hit_regions"].as_array().unwrap();
    let ids = hits
        .iter()
        .map(|hit| hit["node_id"].as_str().unwrap())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), hits.len());
    assert!(hits.iter().any(|hit| hit["node_id"] == "class-Order"));
    assert!(hits.iter().any(|hit| hit["node_id"] == "relation-0"));
}

#[test]
fn er_diagrams_render_with_svg_metrics_and_scene() {
    let sandbox = Sandbox::new();
    let fixture = include_str!("../../../fixtures/mermaid/er/order-schema.mmd");
    std::fs::write(
        sandbox.0.join("note.md"),
        format!("\x60\x60\x60mermaid\n{fixture}\x60\x60\x60\n"),
    )
    .unwrap();
    let result = sandbox.invoke(&[
        "mermaid",
        "render",
        "note.md",
        "--width",
        "1100",
        "--theme",
        "dark",
        "--out",
        "diagram.svg",
        "--metrics",
        "metrics.json",
        "--scene",
        "scene.json",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let svg = std::fs::read_to_string(sandbox.0.join("diagram.svg")).unwrap();
    assert!(svg.contains("aria-label=\"Mermaid entity-relationship diagram\""));
    let json_file = |name| {
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(sandbox.0.join(name)).unwrap())
            .unwrap()
    };
    let metrics = json_file("metrics.json");
    assert_eq!(metrics["diagram_kind"], "er");
    assert_eq!(metrics["horizontal_overflow"], false);
    assert_eq!(metrics["node_overlaps"], 0);
    assert!(metrics["min_font_px"].as_f64().unwrap() >= 12.5);
    let scene = json_file("scene.json");
    assert_eq!(scene["metrics"]["layout_ms"], 0.0);
    let hits = scene["hit_regions"].as_array().unwrap();
    let ids = hits
        .iter()
        .map(|hit| hit["node_id"].as_str().unwrap())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), hits.len());
    assert!(hits.iter().any(|hit| hit["node_id"] == "entity-ORDER-ITEM"));
}

#[test]
fn tier2_diagrams_render_with_svg_metrics_and_scene() {
    let sandbox = Sandbox::new();
    let cases = [
        (
            "gitgraph",
            "Mermaid git graph",
            "gitGraph\n  commit id: \"init\"\n  branch dev\n  commit id: \"feat\"\n  checkout main\n  merge dev tag: \"v1.0\"\n",
            5usize,
        ),
        (
            "xychart",
            "Mermaid XY chart",
            "xychart-beta\n  title \"Trend\"\n  x-axis [Q1, Q2, Q3]\n  bar [20, 50, 80]\n  line [25, 45, 75]\n",
            6usize,
        ),
        (
            "journey",
            "Mermaid user journey",
            "journey\n  title Flow\n  section Step\n    Open: 5: User\n    Edit: 3: User\n",
            2usize,
        ),
    ];
    for (kind, aria, source, expected_hits) in cases {
        let note = format!("{kind}.mmd");
        let svg_name = format!("{kind}.svg");
        let metrics_name = format!("{kind}-metrics.json");
        let scene_name = format!("{kind}-scene.json");
        std::fs::write(sandbox.0.join(&note), source).unwrap();
        let result = sandbox.invoke(&[
            "mermaid",
            "render",
            &note,
            "--width",
            "760",
            "--theme",
            "light",
            "--out",
            &svg_name,
            "--metrics",
            &metrics_name,
            "--scene",
            &scene_name,
        ]);
        assert!(
            result.status.success(),
            "{kind}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let svg = std::fs::read_to_string(sandbox.0.join(&svg_name)).unwrap();
        assert!(svg.contains(&format!("aria-label=\"{aria}\"")), "{kind}");
        let metrics: serde_json::Value =
            serde_json::from_slice(&std::fs::read(sandbox.0.join(&metrics_name)).unwrap()).unwrap();
        assert_eq!(metrics["diagram_kind"], kind);
        assert_eq!(metrics["horizontal_overflow"], false);
        assert_eq!(metrics["node_overlaps"], 0);
        let scene: serde_json::Value =
            serde_json::from_slice(&std::fs::read(sandbox.0.join(&scene_name)).unwrap()).unwrap();
        assert_eq!(
            scene["hit_regions"].as_array().unwrap().len(),
            expected_hits
        );
    }
}

#[test]
fn tier3_diagrams_render_with_svg_metrics_and_scene() {
    let sandbox = Sandbox::new();
    let cases = [
        (
            "kanban",
            "Mermaid kanban board",
            concat!(
                "kanban\n",
                "  title 迭代看板\n",
                "  todo[待办]\n",
                "    t1[需求梳理]@{ assigned: '林然', ticket: 'H-401', priority: 'High' }\n",
                "  doing[进行中]\n",
                "    t2[引擎实现]@{ assigned: '陈序', ticket: 'H-402', priority: 'Normal' }\n",
                "  done[已完成]\n",
                "    t3[基准核验]@{ priority: 'Low' }\n",
            ),
            6usize,
        ),
        (
            "radar",
            "Mermaid radar chart",
            concat!(
                "radar-beta\n",
                "  title 能力评估\n",
                "  axis p[\"性能\"], a[\"美观\"], r[\"稳定\"], s[\"启动\"], m[\"内存\"]\n",
                "  curve c1[\"当前\"]{92, 88, 95, 90, 85}\n",
                "  curve c2[\"基线\"]{76, 70, 82, 78, 72}\n",
                "  min 0\n",
                "  max 100\n",
            ),
            7usize,
        ),
        (
            "sankey",
            "Mermaid sankey diagram",
            concat!(
                "sankey-beta\n",
                "  title 流量分配\n",
                "  \"搜索,直达\",落地页,60\n",
                "  推荐,落地页,40\n",
                "  落地页,转化,55\n",
                "  落地页,留存,45\n",
            ),
            5usize,
        ),
        (
            "treemap",
            "Mermaid treemap",
            concat!(
                "treemap-beta\n",
                "  title 资源占比\n",
                "  \"内核\"\n",
                "    \"解析\": 25\n",
                "    \"布局\": 35\n",
                "  \"客户端\"\n",
                "    \"桌面\": 25\n",
                "    \"移动\": 15\n",
            ),
            6usize,
        ),
    ];
    for (kind, aria, source, expected_hits) in cases {
        let note_name = format!("{kind}.md");
        let svg_name = format!("{kind}.svg");
        let metrics_name = format!("{kind}-metrics.json");
        let scene_name = format!("{kind}-scene.json");
        std::fs::write(
            sandbox.0.join(&note_name),
            format!("```mermaid\n{source}```\n"),
        )
        .unwrap();
        let result = sandbox.invoke(&[
            "mermaid",
            "render",
            &note_name,
            "--width",
            "760",
            "--out",
            &svg_name,
            "--metrics",
            &metrics_name,
            "--scene",
            &scene_name,
        ]);
        assert!(
            result.status.success(),
            "{kind}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let svg = std::fs::read_to_string(sandbox.0.join(&svg_name)).unwrap();
        assert!(svg.contains(&format!("aria-label=\"{aria}\"")), "{kind}");
        let metrics: serde_json::Value =
            serde_json::from_slice(&std::fs::read(sandbox.0.join(&metrics_name)).unwrap()).unwrap();
        assert_eq!(metrics["diagram_kind"], kind);
        assert_eq!(metrics["horizontal_overflow"], false);
        assert_eq!(metrics["node_overlaps"], 0);
        let scene: serde_json::Value =
            serde_json::from_slice(&std::fs::read(sandbox.0.join(&scene_name)).unwrap()).unwrap();
        assert_eq!(
            scene["hit_regions"].as_array().unwrap().len(),
            expected_hits
        );
    }
}

#[test]
fn tier4_diagrams_render_with_svg_metrics_and_scene() {
    let sandbox = Sandbox::new();
    let cases = [
        (
            "packet",
            "Mermaid packet diagram",
            "packet-beta\n  title TCP 头\n  0-15: \"源端口\"\n  16-31: \"目标端口\"\n  +32: \"序列号\"\n",
            3usize,
        ),
        (
            "block",
            "Mermaid block diagram",
            "block-beta\n  columns 3\n  a[\"客户端\"] b[\"网关\"] c[(\"主库\")]\n  a --> b\n  b -- \"读写\" --> c\n",
            3usize,
        ),
        (
            "requirement",
            "Mermaid requirement diagram",
            "requirementDiagram\n  requirement r1 {\n    id: R-1\n    text: \"低延迟\"\n    risk: High\n    verifymethod: Test\n  }\n  element e1 {\n    type: \"引擎\"\n    docref: \"spec.md\"\n  }\n  e1 - satisfies -> r1\n",
            2usize,
        ),
        (
            "architecture",
            "Mermaid architecture diagram",
            "architecture-beta\n  group vpc(cloud)[云端]\n  service api(server)[网关] in vpc\n  service db(database)[数据库] in vpc\n  api:R --> L:db\n",
            3usize,
        ),
        (
            "c4",
            "Mermaid C4 diagram",
            "C4Container\n  title 系统容器图\n  Person(u, \"用户\", \"阅读笔记\")\n  System_Boundary(sb, \"Hortus\") {\n    Container(app, \"桌面端\", \"Native\", \"本地渲染\")\n    ContainerDb(store, \"库目录\", \"Markdown\", \"纯文本\")\n  }\n  Rel(u, app, \"使用\")\n  Rel(app, store, \"读写\", \"FS\")\n",
            4usize,
        ),
    ];

    for (kind, aria, source, expected_hits) in cases {
        let md = format!("{kind}.md");
        let svg_name = format!("{kind}.svg");
        let metrics_name = format!("{kind}.metrics.json");
        let scene_name = format!("{kind}.scene.json");
        std::fs::write(sandbox.0.join(&md), format!("```mermaid\n{source}```\n")).unwrap();
        let result = sandbox.invoke(&[
            "mermaid",
            "render",
            &md,
            "--width",
            "760",
            "--theme",
            "light",
            "--out",
            &svg_name,
            "--metrics",
            &metrics_name,
            "--scene",
            &scene_name,
        ]);
        assert!(
            result.status.success(),
            "{kind}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let svg = std::fs::read_to_string(sandbox.0.join(&svg_name)).unwrap();
        assert!(
            svg.contains(&format!("aria-label=\"{aria}\"")),
            "{kind}: {svg}"
        );
        let metrics: serde_json::Value =
            serde_json::from_slice(&std::fs::read(sandbox.0.join(&metrics_name)).unwrap()).unwrap();
        assert_eq!(metrics["diagram_kind"], kind);
        assert_eq!(metrics["horizontal_overflow"], false);
        assert_eq!(metrics["node_overlaps"], 0);
        let scene: serde_json::Value =
            serde_json::from_slice(&std::fs::read(sandbox.0.join(&scene_name)).unwrap()).unwrap();
        assert_eq!(
            scene["hit_regions"].as_array().unwrap().len(),
            expected_hits
        );
    }
}

#[test]
fn standalone_mermaid_check_and_render_share_block_selection_and_errors() {
    let sandbox = Sandbox::new();
    for (file, text, valid) in [
        (
            "valid.MMD",
            "\u{feff}flowchart TB\r\nsubgraph G\r\nA --> B\r\nend\r\n",
            true,
        ),
        ("invalid.mmd", "flowchart TB\nA[unclosed\n", false),
    ] {
        std::fs::write(sandbox.0.join(file), text).unwrap();
        for selection in [vec![], vec!["--block", "1"]] {
            let mut args = vec!["mermaid", "check", file];
            args.extend(selection);
            let checked = sandbox.invoke(&args);
            assert_eq!(checked.status.success(), valid);
            let report: serde_json::Value = serde_json::from_slice(&checked.stdout).unwrap();
            assert_eq!(report["valid"], valid);
            let blocks = report["blocks"].as_array().unwrap();
            assert_eq!(blocks.len(), 1);
            assert_eq!(blocks[0]["block"], 1);
            assert_eq!(blocks[0]["diagram_type"], "flowchart");
            assert_eq!(blocks[0]["valid"], valid);
            if !valid {
                assert_eq!(blocks[0]["error_kind"], "syntax");
                assert_eq!(blocks[0]["line"], 2);
                assert!(!blocks[0]["message"].as_str().unwrap().is_empty());
            }
        }
        let svg = format!("{file}.svg");
        let rendered = sandbox.invoke(&["mermaid", "render", file, "--out", &svg]);
        assert_eq!(rendered.status.success(), valid);
        if valid {
            assert!(
                std::fs::read_to_string(sandbox.0.join(&svg))
                    .unwrap()
                    .contains("<svg")
            );
        } else {
            assert!(String::from_utf8_lossy(&rendered.stderr).contains("Syntax"));
            assert!(!sandbox.0.join(&svg).exists());
        }
    }
    for action in ["check", "render"] {
        let mut args = vec!["mermaid", action, "valid.MMD", "--block", "2"];
        if action == "render" {
            args.extend(["--out", "missing.svg"]);
        }
        let result = sandbox.invoke(&args);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("MissingBlock: requested=2"));
    }
}

#[test]
fn nested_subgraphs_v11_shapes_and_frontmatter_pass_check_and_render() {
    let sandbox = Sandbox::new();
    let source = concat!(
        "---\n",
        "title: 数据处理管线\n",
        "config:\n",
        "  theme: neutral\n",
        "---\n",
        "flowchart LR\n",
        "  subgraph input[输入阶段]\n",
        "    direction TB\n",
        "    A@{ shape: doc, label: \"规范文档\" } --> B@{ shape: cloud, label: \"云端清洗\" }\n",
        "    subgraph validation[校验]\n",
        "      V[/类型检查\\] --> W[\\数值检查/]\n",
        "    end\n",
        "    B --> V\n",
        "  end\n",
        "  subgraph output[输出阶段]\n",
        "    C@{ shape: delay, label: \"缓冲\" } --> D@{ shape: notch-rect, label: \"归档\" }\n",
        "  end\n",
        "  input --> output\n",
        "  B -.-> D\n",
    );
    std::fs::write(sandbox.0.join("pipeline.mmd"), source).unwrap();

    let checked = sandbox.invoke(&["mermaid", "check", "pipeline.mmd"]);
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["valid"], true);
    assert_eq!(report["blocks"][0]["diagram_type"], "flowchart");

    let rendered = sandbox.invoke(&[
        "mermaid",
        "render",
        "pipeline.mmd",
        "--width",
        "760",
        "--out",
        "pipeline.svg",
        "--metrics",
        "pipeline.json",
    ]);
    assert!(
        rendered.status.success(),
        "{}",
        String::from_utf8_lossy(&rendered.stderr)
    );
    let svg = std::fs::read_to_string(sandbox.0.join("pipeline.svg")).unwrap();
    assert!(svg.contains("<svg"));
    assert!(svg.contains("数据处理管线"));
    assert!(svg.contains("规范文档"));
    assert!(svg.contains("归档"));
    let metrics: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(sandbox.0.join("pipeline.json")).unwrap())
            .unwrap();
    assert_eq!(metrics["horizontal_overflow"], false);
    assert_eq!(metrics["node_overlaps"], 0);
}
