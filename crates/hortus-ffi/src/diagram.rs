//! 长期存活的字体与单篇笔记解析缓存；调用方须在后台初始化及排版。
use hortus_diagram::{
    Diagram, DiagramError, FontMetrics, LayoutOptions, Scene, SystemFonts, layout,
    layout_architecture, layout_block, layout_c4, layout_class, layout_er, layout_gantt,
    layout_git_graph, layout_graph, layout_journey, layout_kanban, layout_packet, layout_pie,
    layout_quadrant, layout_radar, layout_requirement, layout_sankey, layout_sequence,
    layout_state, layout_timeline, layout_treemap, layout_xy_chart, mermaid_blocks,
    parse_diagram_at,
};
use std::fmt;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, uniffi::Record)]
pub struct DiagramBlock {
    pub ordinal: u32,
    pub fence_start: u64,
    pub fence_end: u64,
    pub source_start: u64,
    pub source_end: u64,
    pub diagram_type: String,
}

#[derive(Debug, uniffi::Error)]
pub enum DiagramFailure {
    NotATree {
        multi_parent: Vec<String>,
    },
    Unsupported {
        diagram_type: String,
    },
    UnsupportedConstruct {
        line: u32,
        start: u64,
        end: u64,
        kind: String,
    },
    Syntax {
        line: u32,
        kind: String,
    },
    Engine {
        kind: String,
    },
}

impl fmt::Display for DiagramFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotATree { .. } => f.write_str("diagram.not_a_tree"),
            Self::Unsupported { .. } | Self::UnsupportedConstruct { .. } => {
                f.write_str("diagram.unsupported")
            }
            Self::Syntax { .. } => f.write_str("diagram.syntax"),
            Self::Engine { .. } => f.write_str("diagram.engine"),
        }
    }
}
impl std::error::Error for DiagramFailure {}

#[uniffi::export]
pub fn diagram_blocks(note: String) -> Vec<DiagramBlock> {
    mermaid_blocks(&note)
        .iter()
        .enumerate()
        .map(|(i, b)| DiagramBlock {
            ordinal: i as u32 + 1,
            fence_start: b.fence_range.start as u64,
            fence_end: b.fence_range.end as u64,
            source_start: b.source_range.start as u64,
            source_end: b.source_range.end as u64,
            diagram_type: hortus_diagram::infer_diagram_header(&b.source)
                .unwrap_or("")
                .into(),
        })
        .collect()
}

struct EngineState {
    fonts: SystemFonts,
    source: String,
    mmd: bool,
    diagrams: Vec<Result<Diagram, DiagramError>>,
    document: String,
    revision: u64,
}

#[derive(uniffi::Object)]
pub struct DiagramEngine {
    state: Mutex<EngineState>,
}

#[uniffi::export]
impl DiagramEngine {
    #[uniffi::constructor]
    pub fn new() -> Result<Arc<Self>, DiagramFailure> {
        let fonts = SystemFonts::new().map_err(|_| DiagramFailure::Engine {
            kind: "font".into(),
        })?;
        Ok(Self::from_fonts(fonts))
    }

    #[uniffi::constructor]
    pub fn with_font_paths(paths: Vec<String>) -> Result<Arc<Self>, DiagramFailure> {
        let paths: Vec<std::path::PathBuf> = paths.into_iter().map(Into::into).collect();
        let fonts = SystemFonts::from_paths(&paths).map_err(|_| DiagramFailure::Engine {
            kind: "font".into(),
        })?;
        Ok(Self::from_fonts(fonts))
    }

    pub fn render(
        &self,
        source: String,
        mmd: bool,
        block: u32,
        width: f64,
        dark: bool,
        collapsed: Vec<String>,
    ) -> Result<crate::SceneData, DiagramFailure> {
        self.render_request(
            source,
            mmd,
            width,
            collapsed,
            crate::DiagramIdentity {
                block,
                dark,
                ..crate::DiagramIdentity::default()
            },
            None,
            Vec::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_request(
        &self,
        source: String,
        mmd: bool,
        width: f64,
        collapsed: Vec<String>,
        identity: crate::DiagramIdentity,
        previous: Option<crate::DiagramPrevious>,
        viewport: Vec<crate::DiagramViewportAnchor>,
    ) -> Result<crate::SceneData, DiagramFailure> {
        self.render_request_impl(
            source, mmd, width, collapsed, identity, previous, viewport, false,
        )
    }

    /// 直接导出与 `Scene::to_svg()` 相同的自包含矢量图；只做一次布局。
    #[allow(clippy::too_many_arguments)]
    pub fn render_svg(
        &self,
        source: String,
        mmd: bool,
        block: u32,
        width: f64,
        dark: bool,
        collapsed: Vec<String>,
    ) -> Result<String, DiagramFailure> {
        let identity = crate::DiagramIdentity {
            block,
            dark,
            ..crate::DiagramIdentity::default()
        };
        let (scene, _, _) =
            self.render_scene(source, mmd, width, collapsed, &identity, None, Vec::new())?;
        Ok(scene.to_svg())
    }
}

#[cfg(feature = "test-mocks")]
#[uniffi::export]
impl DiagramEngine {
    /// 仅验收使用：与 render_request 同一布局路径，额外返回完整 Scene JSON。
    #[allow(clippy::too_many_arguments)]
    pub fn render_request_inspection(
        &self,
        source: String,
        mmd: bool,
        width: f64,
        collapsed: Vec<String>,
        identity: crate::DiagramIdentity,
        previous: Option<crate::DiagramPrevious>,
        viewport: Vec<crate::DiagramViewportAnchor>,
    ) -> Result<crate::SceneData, DiagramFailure> {
        self.render_request_impl(
            source, mmd, width, collapsed, identity, previous, viewport, true,
        )
    }
}

impl DiagramEngine {
    #[cfg(all(test, not(feature = "test-mocks")))]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_request_inspection(
        &self,
        source: String,
        mmd: bool,
        width: f64,
        collapsed: Vec<String>,
        identity: crate::DiagramIdentity,
        previous: Option<crate::DiagramPrevious>,
        viewport: Vec<crate::DiagramViewportAnchor>,
    ) -> Result<crate::SceneData, DiagramFailure> {
        self.render_request_impl(
            source, mmd, width, collapsed, identity, previous, viewport, true,
        )
    }

    fn from_fonts(mut fonts: SystemFonts) -> Arc<Self> {
        // 覆盖首张图要用的字体和字重，文件读取与整形均在后台预热。
        for weight in [400, 500, 600, 650] {
            fonts.measure("Hortus 笔记阅读 +0123456789", 15.0, weight);
        }
        Arc::new(Self {
            state: Mutex::new(EngineState {
                fonts,
                source: String::new(),
                mmd: false,
                diagrams: Vec::new(),
                document: String::new(),
                revision: 0,
            }),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_request_impl(
        &self,
        source: String,
        mmd: bool,
        width: f64,
        collapsed: Vec<String>,
        identity: crate::DiagramIdentity,
        previous: Option<crate::DiagramPrevious>,
        viewport: Vec<crate::DiagramViewportAnchor>,
        include_semantic_json: bool,
    ) -> Result<crate::SceneData, DiagramFailure> {
        let (scene, previous, metrics) =
            self.render_scene(source, mmd, width, collapsed, &identity, previous, viewport)?;
        let semantic_json = if include_semantic_json {
            Some(
                serde_json::to_string(&scene.semantic_scene()).map_err(|error| {
                    DiagramFailure::Engine {
                        kind: format!("semantic_json:{error}"),
                    }
                })?,
            )
        } else {
            None
        };
        Ok(crate::SceneData::from(scene)
            .with_request(identity, previous, metrics)
            .with_semantic_json(semantic_json))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_scene(
        &self,
        source: String,
        mmd: bool,
        width: f64,
        collapsed: Vec<String>,
        identity: &crate::DiagramIdentity,
        previous: Option<crate::DiagramPrevious>,
        viewport: Vec<crate::DiagramViewportAnchor>,
    ) -> Result<
        (
            Scene,
            Option<crate::DiagramPrevious>,
            Option<crate::DiagramGraphMetrics>,
        ),
        DiagramFailure,
    > {
        let mut state = self.state.lock().map_err(|_| DiagramFailure::Engine {
            kind: "poisoned".into(),
        })?;
        if state.source != source
            || state.mmd != mmd
            || state.document != identity.document
            || state.revision != identity.revision
            || state.diagrams.is_empty()
        {
            state.diagrams = if mmd {
                vec![parse_diagram_at(&source, 0)]
            } else {
                mermaid_blocks(&source)
                    .into_iter()
                    .map(|b| b.parse_diagram())
                    .collect()
            };
            state.source = source;
            state.mmd = mmd;
            state.document = identity.document.clone();
            state.revision = identity.revision;
        }
        let diagram = state
            .diagrams
            .get(identity.block.wrapping_sub(1) as usize)
            .ok_or_else(|| DiagramFailure::Engine {
                kind: "missing_block".into(),
            })?
            .as_ref()
            .map_err(|error| match error {
                DiagramError::NotATree { multi_parent } => DiagramFailure::NotATree {
                    multi_parent: multi_parent.clone(),
                },
                DiagramError::Unsupported { diagram_type } => DiagramFailure::Unsupported {
                    diagram_type: diagram_type.clone(),
                },
                DiagramError::UnsupportedConstruct { range, kind } => {
                    DiagramFailure::UnsupportedConstruct {
                        line: source_line(&state.source, range.start),
                        start: range.start as u64,
                        end: range.end as u64,
                        kind: kind.clone(),
                    }
                }
                DiagramError::Syntax { range, kind } => DiagramFailure::Syntax {
                    line: source_line(&state.source, range.start),
                    kind: kind.clone(),
                },
                DiagramError::MissingBlock { .. } => DiagramFailure::Engine {
                    kind: "missing_block".into(),
                },
            })?
            .clone();
        let options = LayoutOptions {
            width,
            theme: if identity.dark {
                hortus_diagram::Theme::Dark
            } else {
                hortus_diagram::Theme::Light
            },
            collapsed: collapsed.into_iter().collect(),
            previous: previous.map(Into::into),
            viewport: Some(hortus_diagram::GraphViewport {
                visible: viewport
                    .into_iter()
                    .map(|anchor| hortus_diagram::ViewportAnchor {
                        node_id: anchor.node_id,
                        screen_center: hortus_diagram::Point {
                            x: anchor.screen_center.x,
                            y: anchor.screen_center.y,
                        },
                    })
                    .collect(),
            }),
        };
        let (scene, previous, metrics) =
            match &diagram {
                Diagram::Tree(tree) => {
                    layout(tree, &options, &mut state.fonts).map(|scene| (scene, None, None))
                }
                Diagram::Graph(graph) => {
                    layout_graph(graph, &options, &mut state.fonts).map(|result| {
                        (
                            result.scene,
                            Some(result.previous.into()),
                            Some(result.metrics.into()),
                        )
                    })
                }
                Diagram::Sequence(sequence) => {
                    layout_sequence(sequence, &options, &mut state.fonts)
                        .map(|scene| (scene, None, None))
                }
                Diagram::State(diagram) => layout_state(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Class(diagram) => layout_class(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Er(diagram) => {
                    layout_er(diagram, &options, &mut state.fonts).map(|scene| (scene, None, None))
                }
                Diagram::Pie(diagram) => {
                    layout_pie(diagram, &options, &mut state.fonts).map(|scene| (scene, None, None))
                }
                Diagram::Timeline(diagram) => layout_timeline(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Quadrant(diagram) => layout_quadrant(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Gantt(diagram) => layout_gantt(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::GitGraph(diagram) => layout_git_graph(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::XyChart(diagram) => layout_xy_chart(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Journey(diagram) => layout_journey(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Kanban(diagram) => layout_kanban(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Radar(diagram) => layout_radar(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Sankey(diagram) => layout_sankey(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Treemap(diagram) => layout_treemap(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Packet(diagram) => layout_packet(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Block(diagram) => layout_block(diagram, &options, &mut state.fonts)
                    .map(|scene| (scene, None, None)),
                Diagram::Requirement(diagram) => {
                    layout_requirement(diagram, &options, &mut state.fonts)
                        .map(|scene| (scene, None, None))
                }
                Diagram::Architecture(diagram) => {
                    layout_architecture(diagram, &options, &mut state.fonts)
                        .map(|scene| (scene, None, None))
                }
                Diagram::C4(diagram) => {
                    layout_c4(diagram, &options, &mut state.fonts).map(|scene| (scene, None, None))
                }
            }
            .map_err(|error| DiagramFailure::Engine { kind: error.0 })?;
        Ok((scene, previous, metrics))
    }
}

fn source_line(source: &str, start: usize) -> u32 {
    source.as_bytes()[..start.min(source.len())]
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count() as u32
        + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagram_error_line_uses_clamped_byte_offsets() {
        let source = "前言\n任务\n";
        assert_eq!(source_line(source, 1), 1);
        assert_eq!(source_line(source, 8), 2);
        assert_eq!(source_line(source, usize::MAX), 3);
    }

    #[test]
    fn block_ranges_cover_fences_and_exclude_other_languages() {
        let source = "中文😀\r\n```rust\n```mermaid\n```\n~~~mermaid\r\nmindmap\n  Root\n~~~\n```mermaid\nflowchart TB\nA --> B";
        let blocks = diagram_blocks(source.into());
        assert_eq!(blocks.len(), 2);
        for (i, block) in blocks.iter().enumerate() {
            assert_eq!(block.ordinal as usize, i + 1);
            assert!(source.is_char_boundary(block.fence_start as usize));
            assert!(source.is_char_boundary(block.fence_end as usize));
            assert!(block.fence_start < block.source_start);
            assert!(block.source_end <= block.fence_end);
        }
        assert_eq!(blocks[1].fence_end as usize, source.len());
    }

    #[test]
    fn block_types_skip_comments_and_directives() {
        let source = concat!(
            "```mermaid\n%% comment\nflowchart TB\nA --> B\n```\n\n",
            "```mermaid\n%%{init:\n  'theme': 'dark'\n}%%\nsequenceDiagram\nA->>B: x\n```\n\n",
            "```mermaid\n%%{init: {'theme': 'dark'}}%%\nmindmap\n  Root\n```\n\n",
            "```mermaid\n%% comment\n%%{init: {'theme': 'base'}}%%\nstateDiagram-v2\n[*] --> A\n```\n\n",
            "```mermaid\n%% comment\nflowchart TB\nA[unclosed\n```\n",
        );
        let types = diagram_blocks(source.into())
            .iter()
            .map(|block| block.diagram_type.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            types,
            [
                "flowchart",
                "sequenceDiagram",
                "mindmap",
                "stateDiagram-v2",
                "flowchart"
            ]
        );
    }

    #[test]
    fn container_fences_are_exposed_and_rendered_by_ordinal() {
        let source = "> ```mermaid\n> flowchart TB\n> A --> B\n> ```\n\n```mermaid\nflowchart TB\nC --> D\n```\n";
        let blocks = diagram_blocks(source.into());
        assert_eq!(blocks.len(), 2);
        assert!(blocks[0].fence_start < blocks[0].source_start);
        assert!(blocks[0].source_end < blocks[0].fence_end);
        assert_eq!(blocks[0].diagram_type, "flowchart");
        let engine = DiagramEngine::new().unwrap();
        let first = engine
            .render(source.into(), false, 1, 700.0, false, vec![])
            .unwrap();
        let second = engine
            .render(source.into(), false, 2, 700.0, false, vec![])
            .unwrap();
        assert_eq!(first.hit_regions.len(), 2);
        assert_eq!(second.hit_regions.len(), 2);
    }

    #[test]
    fn engine_reuses_fonts_and_distinguishes_failures_and_stale_ids() {
        let engine = DiagramEngine::new().unwrap();
        let render = |source: &str, collapsed| {
            engine.render(source.into(), true, 1, 700.0, false, collapsed)
        };
        assert!(matches!(
            render("zenuml\n  A->B: hi", vec![]),
            Err(DiagramFailure::Unsupported { .. })
        ));
        let graph = render("flowchart TB\nB & C --> D", vec![]).unwrap();
        assert_eq!(graph.hit_regions.len(), 3);
        assert_eq!(graph.schema_version, 2);
        assert!(matches!(
            render("flowchart TB\nA --> B\nB ??? C", vec![]),
            Err(DiagramFailure::Syntax { line: 3, .. })
        ));
        let scene = render("flowchart TB\nA --> B", vec!["missing".into()]).unwrap();
        assert_eq!(scene.hit_regions.len(), 2);
        let mut wire = Vec::new();
        <crate::SceneData as uniffi::Lower<crate::UniFfiTag>>::write(scene.clone(), &mut wire);
        assert_eq!(scene.wire_bytes as usize, wire.len());
        let scene = render("flowchart TB\nA --> B", vec!["A".into()]).unwrap();
        assert_eq!(scene.hit_regions.len(), 1);
    }

    #[test]
    fn top_level_containers_and_invisible_links_survive_the_ffi_scene() {
        let source = include_str!("../../../fixtures/mermaid/flowchart/subgraphs-top-level.mmd");
        let engine = DiagramEngine::new().unwrap();
        let scene = engine
            .render(source.into(), true, 1, 700.0, false, vec![])
            .unwrap();
        assert_eq!(scene.hit_regions.len(), 8);
        let metrics = scene.graph_metrics.as_ref().unwrap();
        assert_eq!(metrics.edges, 3);
        assert_eq!(metrics.invisible_edges, 4);
        assert_eq!(metrics.containers, 2);
        assert_eq!(
            scene
                .primitives
                .iter()
                .filter(|primitive| matches!(primitive, crate::ScenePrimitive::GraphPath { .. }))
                .count(),
            3
        );
        assert_eq!(
            scene
                .primitives
                .iter()
                .filter(|primitive| matches!(
                    primitive,
                    crate::ScenePrimitive::GraphShape { shape, .. } if shape == "Container"
                ))
                .count(),
            2
        );
    }
    #[test]
    fn state_diagrams_render_schema_two_scenes_with_source_ranges() {
        let source = "序😀\r\n\r\n> ~~~mermaid\r\n> stateDiagram-v2\r\n> state \"TCP 租借\" as Lease\r\n> [*] --> Lease\r\n> Lease --> [*] : FIN\r\n> ~~~\r\n";
        let engine = DiagramEngine::new().unwrap();
        let scene = engine
            .render(source.into(), false, 1, 700.0, true, vec![])
            .unwrap();
        assert_eq!(scene.schema_version, 2);
        assert_eq!(scene.hit_regions.len(), 5);
        assert!(scene.hit_regions.iter().all(|hit| !hit.can_collapse));
        let lease = scene
            .hit_regions
            .iter()
            .find(|hit| hit.node_id == "state-Lease")
            .unwrap();
        let range = lease.source_start as usize..lease.source_end as usize;
        assert_eq!(&source[range], "state \"TCP 租借\" as Lease");
        assert!(matches!(
            engine.render(
                "stateDiagram-v2\n状态 --> --> B".into(),
                true,
                1,
                700.0,
                false,
                vec![]
            ),
            Err(DiagramFailure::Syntax { line: 2, .. })
        ));
    }

    #[test]
    fn class_and_er_diagrams_render_schema_two_scenes_with_source_ranges() {
        let source = "序😀\r\n\r\n```mermaid\r\nclassDiagram\r\nclass Order {\r\n  +id: UUID\r\n}\r\nOrder \"1\" *-- \"1..*\" LineItem : contains\r\n```\r\n\r\n```mermaid\r\nerDiagram\r\nUSER ||--o{ ORDER : places\r\n```\r\n";
        let engine = DiagramEngine::new().unwrap();
        let class = engine
            .render(source.into(), false, 1, 700.0, true, vec![])
            .unwrap();
        assert_eq!(class.schema_version, 2);
        assert_eq!(class.hit_regions.len(), 3);
        let ids = class
            .hit_regions
            .iter()
            .map(|hit| hit.node_id.clone())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), class.hit_regions.len());
        let order = class
            .hit_regions
            .iter()
            .find(|hit| hit.node_id == "class-Order")
            .unwrap();
        let range = order.source_start as usize..order.source_end as usize;
        assert_eq!(&source[range], "class Order {");
        let relation = class
            .hit_regions
            .iter()
            .find(|hit| hit.node_id == "relation-0")
            .unwrap();
        let range = relation.source_start as usize..relation.source_end as usize;
        assert!(source[range].contains("contains"));

        let er = engine
            .render(source.into(), false, 2, 1100.0, false, vec![])
            .unwrap();
        assert_eq!(er.schema_version, 2);
        assert_eq!(er.hit_regions.len(), 3);
        let ids = er
            .hit_regions
            .iter()
            .map(|hit| hit.node_id.clone())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), er.hit_regions.len());
        assert!(
            er.hit_regions
                .iter()
                .any(|hit| hit.node_id == "entity-ORDER")
        );
        assert!(matches!(
            engine.render(
                "erDiagram\nUSER {\nbigint\n}".into(),
                true,
                1,
                700.0,
                false,
                vec![]
            ),
            Err(DiagramFailure::Syntax { line: 3, .. })
        ));
    }

    #[test]
    fn sequence_diagrams_render_schema_two_scenes_with_semantic_json() {
        let source = include_str!("../../../fixtures/mermaid/sequence/agent-workflow.mmd");
        let engine = DiagramEngine::new().unwrap();
        let identity = crate::DiagramIdentity {
            document: "sequence-regression".into(),
            block: 1,
            revision: 4,
            dark: true,
            ..Default::default()
        };
        let scene = engine
            .render_request(
                source.into(),
                true,
                700.0,
                vec![],
                identity.clone(),
                None,
                vec![],
            )
            .unwrap();
        assert_eq!(scene.schema_version, 2);
        assert_eq!(scene.width, 700.0);
        assert!(scene.graph_metrics.is_none());
        // 4 顶部胶囊 + 11 条消息 + 底部镜像 4 胶囊。
        assert_eq!(scene.hit_regions.len(), 19);
        assert_eq!(scene.hit_regions[0].node_id, "U");
        assert_eq!(scene.hit_regions[0].label, "你");
        assert!(!scene.hit_regions[0].can_collapse);
        let mut wire = Vec::new();
        <crate::SceneData as uniffi::Lower<crate::UniFfiTag>>::write(scene.clone(), &mut wire);
        assert_eq!(scene.wire_bytes as usize, wire.len());
        assert_eq!(scene.identity, identity);
        // 检查通道返回的语义 JSON 与渲染通道同源同形。
        let inspected = engine
            .render_request_inspection(
                source.into(),
                true,
                700.0,
                vec![],
                identity.clone(),
                None,
                vec![],
            )
            .unwrap();
        let semantic: serde_json::Value =
            serde_json::from_str(inspected.semantic_json.as_deref().unwrap()).unwrap();
        assert_eq!(semantic["metrics"]["diagram_kind"], "sequence");
        assert_eq!(semantic["hit_regions"].as_array().unwrap().len(), 19);
        assert!(semantic["primitives"]
            .as_array()
            .unwrap()
            .iter()
            .any(|primitive| primitive["kind"] == "graph_path"
                && primitive["line"] == "dotted"));
    }

    #[test]
    fn with_font_paths_handles_invalid_and_valid_font_files() {
        assert!(matches!(
            DiagramEngine::with_font_paths(vec![]),
            Err(DiagramFailure::Engine { ref kind }) if kind == "font"
        ));
        assert!(matches!(
            DiagramEngine::with_font_paths(vec!["/nonexistent/hortus-missing-font.ttf".into()]),
            Err(DiagramFailure::Engine { ref kind }) if kind == "font"
        ));

        let katex_font = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/macos/Resources/Fonts/KaTeX/KaTeX_Main-Regular.ttf");
        let engine = DiagramEngine::with_font_paths(vec![
            "/nonexistent/hortus-ignored-font.ttf".into(),
            katex_font.to_string_lossy().into_owned(),
        ])
        .unwrap();
        let scene = engine
            .render(
                "flowchart TB\nA[Start] --> B[End]".into(),
                true,
                1,
                700.0,
                false,
                vec![],
            )
            .unwrap();
        assert!(scene.width > 0.0);
        assert!(scene.height > 0.0);
        assert!(!scene.primitives.is_empty());
        assert_eq!(scene.hit_regions.len(), 2);
    }
}

#[cfg(test)]
mod graph_wire_tests {
    use super::*;

    #[test]
    fn graph_width_changes_keep_a_renderable_previous_scene() {
        let source = include_str!("../../../fixtures/mermaid/flowchart/graph-syntax.mmd");
        let engine = DiagramEngine::new().unwrap();
        let mut previous = None;
        for width in [1100.0, 700.0, 900.0, 1100.0] {
            let scene = engine
                .render_request(
                    source.into(),
                    true,
                    width,
                    vec![],
                    crate::DiagramIdentity {
                        document: "width-regression".into(),
                        block: 1,
                        ..Default::default()
                    },
                    previous,
                    vec![],
                )
                .unwrap();
            assert_eq!(scene.width, width);
            assert_eq!(scene.hit_regions.len(), 8);
            assert!(!scene.graph_metrics.as_ref().unwrap().horizontal_overflow);
            previous = scene.previous;
        }
    }

    #[test]
    fn diagram_links_and_svg_export_match_the_engine_scene() {
        let engine = DiagramEngine::new().unwrap();
        let source = "flowchart TB\nA[\"[[design#Section Two|Design Spec]]\"] --> B[\"[[architecture]]\"]\nC[\"![[architecture]]\"]\n";
        let scene = engine
            .render(source.into(), true, 1, 700.0, false, vec![])
            .unwrap();
        let linked = scene
            .hit_regions
            .iter()
            .find(|hit| hit.link_target.as_deref() == Some("design"))
            .unwrap();
        assert_eq!(linked.label, "Design Spec");
        assert_eq!(linked.link_heading.as_deref(), Some("Section Two"));
        assert!(
            source[linked.source_start as usize..linked.source_end as usize]
                .contains("[[design#Section Two|Design Spec]]")
        );
        let plain = scene
            .hit_regions
            .iter()
            .find(|hit| hit.label.contains("![[architecture]]"))
            .unwrap();
        assert_eq!(plain.link_target, None);

        let svg = engine
            .render_svg(source.into(), true, 1, 700.0, false, vec![])
            .unwrap();
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg.contains("viewBox=\"0 0 700.000"));
        assert!(svg.contains("aria-label=\"Mermaid flowchart\""));
        assert!(svg.contains("Design Spec"));
        assert!(svg.contains("architecture"));
        assert!(!svg.contains("<script"));

        // 同一份源码和选项必须产出与 Scene::to_svg() 完全一致的字节。
        let diagram = hortus_diagram::parse_diagram(source).unwrap();
        let options = LayoutOptions {
            width: 700.0,
            viewport: Some(hortus_diagram::GraphViewport {
                visible: Vec::new(),
            }),
            ..LayoutOptions::default()
        };
        let mut fonts = SystemFonts::new().unwrap();
        let expected = match diagram {
            Diagram::Graph(graph) => layout_graph(&graph, &options, &mut fonts).unwrap().scene,
            _ => unreachable!(),
        };
        assert_eq!(svg, expected.to_svg());
    }

    #[test]
    fn every_graph_primitive_and_request_matches_actual_uniffi_bytes() {
        let engine = DiagramEngine::new().unwrap();
        for source in [
            "flowchart TB\nA[甲😀] -->|是| B{乙}\nC[(库)] --> B\nB --o A\nB --x C",
            "flowchart RL\nA((甲)) <--> B[[乙]]\nA --> B\nB ==> C[/丙/]",
        ] {
            let identity = crate::DiagramIdentity {
                document: "session-甲😀".into(),
                block: 1,
                revision: 12,
                dark: true,
                font_generation: 3,
                request_generation: 7,
            };
            let first = engine
                .render_request(
                    source.into(),
                    true,
                    700.0,
                    vec![],
                    identity.clone(),
                    None,
                    vec![],
                )
                .unwrap();
            for scene in [
                first.clone(),
                engine
                    .render_request(
                        source.into(),
                        true,
                        900.0,
                        vec![],
                        identity.clone(),
                        first.previous,
                        vec![],
                    )
                    .unwrap(),
            ] {
                let mut wire = Vec::new();
                <crate::SceneData as uniffi::Lower<crate::UniFfiTag>>::write(
                    scene.clone(),
                    &mut wire,
                );
                assert_eq!(scene.wire_bytes as usize, wire.len());
                assert_eq!(scene.identity, identity);
                assert_eq!(scene.schema_version, 2);
                assert!(scene.graph_metrics.is_some());
            }
        }
    }

    #[test]
    fn scene_svg_matches_scene_to_svg_byte_for_byte_across_all_six_diagram_types() {
        let engine = DiagramEngine::new().unwrap();
        let cases: &[(&str, &str, bool, Vec<String>)] = &[
            (
                "mindmap",
                "mindmap\n  Root\n    Branch A\n      Leaf 1\n    Branch B\n      Leaf 2\n",
                false,
                vec!["Branch A".into()],
            ),
            (
                "flowchart",
                "flowchart TB\nsubgraph Group\nA[Start] --> B{Check}\nB -->|yes| C([Done])\nend\n",
                true,
                vec![],
            ),
            (
                "sequence",
                "sequenceDiagram\nAlice->>Bob: Hello\nBob-->>Alice: Hi\n",
                false,
                vec![],
            ),
            (
                "state",
                "stateDiagram-v2\n[*] --> Idle\nIdle --> Active : start\nActive --> [*]\n",
                true,
                vec![],
            ),
            (
                "class",
                "classDiagram\nclass Order {\n  +id: UUID\n}\nOrder \"1\" *-- \"1..*\" LineItem : contains\n",
                false,
                vec![],
            ),
            (
                "er",
                "erDiagram\nUSER ||--o{ ORDER : places\n",
                true,
                vec![],
            ),
            (
                "pie",
                "pie showData\n  title Share\n  \"Alpha\" : 60\n  \"Beta\" : 40\n",
                false,
                vec![],
            ),
            (
                "timeline",
                "timeline\n  title Roadmap\n  section P1\n    2025 : Spec : Build\n    2026 : Launch\n",
                true,
                vec![],
            ),
            (
                "quadrant",
                "quadrantChart\n  title Matrix\n  x-axis Low --> High\n  y-axis Slow --> Fast\n  quadrant-1 Go\n  A: [0.7, 0.8]\n  B: [0.2, 0.3]\n",
                false,
                vec![],
            ),
            (
                "gantt",
                "gantt\n  title Plan\n  dateFormat YYYY-MM-DD\n  section Core\n  Design : done, d1, 2026-03-01, 3d\n  Ship : crit, milestone, after d1, 0d\n",
                true,
                vec![],
            ),
            (
                "gitgraph",
                "gitGraph\n  commit id: \"init\"\n  branch dev\n  commit id: \"feat\"\n  checkout main\n  merge dev tag: \"v1.0\"\n",
                false,
                vec![],
            ),
            (
                "xychart",
                "xychart-beta\n  title \"Monthly\"\n  x-axis [Jan, Feb, Mar]\n  y-axis \"Count\" 0 --> 100\n  bar [30, 60, 85]\n  line [25, 55, 90]\n",
                true,
                vec![],
            ),
            (
                "journey",
                "journey\n  title Day\n  section Morning\n    Coffee: 5: Me\n    Commute: 2: Me\n",
                false,
                vec![],
            ),
        ];
        for (name, source, dark, collapsed) in cases {
            let identity = crate::DiagramIdentity {
                document: format!("svg-parity-{name}"),
                block: 1,
                revision: 1,
                dark: *dark,
                ..Default::default()
            };
            let data = engine
                .render_request(
                    (*source).into(),
                    true,
                    700.0,
                    collapsed.clone(),
                    identity,
                    None,
                    vec![],
                )
                .unwrap();
            let mut wire = Vec::new();
            <crate::SceneData as uniffi::Lower<crate::UniFfiTag>>::write(data.clone(), &mut wire);
            assert_eq!(data.wire_bytes as usize, wire.len(), "{name}: wire_bytes");
            let from_scene = crate::scene_svg(data).unwrap();
            let direct = engine
                .render_svg((*source).into(), true, 1, 700.0, *dark, collapsed.clone())
                .unwrap();
            assert!(
                from_scene.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""),
                "{name}: invalid svg header"
            );
            assert_eq!(
                from_scene, direct,
                "{name}: scene_svg must match Scene::to_svg() byte-for-byte"
            );
        }
    }

    #[test]
    fn tier1_diagrams_render_svg_matches_scene_to_svg_byte_for_byte() {
        let engine = DiagramEngine::new().unwrap();
        let cases = [
            (
                "pie",
                "pie showData\n  title 分布\n  \"研发\" : 55\n  \"设计\" : 45\n",
            ),
            (
                "timeline",
                "timeline\n  title 演进\n  section 一期\n    2025 : 启动 : 验证\n",
            ),
            (
                "quadrant",
                "quadrantChart\n  title 矩阵\n  x-axis 低 --> 高\n  y-axis 慢 --> 快\n  甲: [0.3, 0.7]\n  乙: [0.8, 0.4]\n",
            ),
            (
                "gantt",
                "gantt\n  title 排期\n  dateFormat YYYY-MM-DD\n  任务A : done, a1, 2026-03-01, 4d\n  任务B : active, after a1, 5d\n",
            ),
        ];
        for (kind, source) in cases {
            for dark in [false, true] {
                let ffi_svg = engine
                    .render_svg(source.into(), true, 1, 760.0, dark, vec![])
                    .unwrap();
                let options = LayoutOptions {
                    width: 760.0,
                    theme: if dark {
                        hortus_diagram::Theme::Dark
                    } else {
                        hortus_diagram::Theme::Light
                    },
                    ..LayoutOptions::default()
                };
                let mut fonts = SystemFonts::new().unwrap();
                let scene = match hortus_diagram::parse_diagram(source).unwrap() {
                    Diagram::Pie(d) => layout_pie(&d, &options, &mut fonts).unwrap(),
                    Diagram::Timeline(d) => layout_timeline(&d, &options, &mut fonts).unwrap(),
                    Diagram::Quadrant(d) => layout_quadrant(&d, &options, &mut fonts).unwrap(),
                    Diagram::Gantt(d) => layout_gantt(&d, &options, &mut fonts).unwrap(),
                    _ => unreachable!(),
                };
                assert_eq!(scene.metrics.diagram_kind, kind);
                assert_eq!(
                    ffi_svg,
                    scene.to_svg(),
                    "{kind} (dark={dark}) render_svg must match Scene::to_svg() byte-for-byte"
                );
            }
        }
    }

    #[test]
    fn tier2_diagrams_render_svg_matches_scene_to_svg_byte_for_byte() {
        let engine = DiagramEngine::new().unwrap();
        let cases = [
            (
                "gitgraph",
                "gitGraph\n  title 分支演进\n  commit id: \"初始化\"\n  branch develop\n  commit id: \"功能开发\" type: HIGHLIGHT\n  checkout main\n  merge develop tag: \"v1.0\"\n",
            ),
            (
                "xychart",
                "xychart-beta\n  title \"季度趋势\"\n  x-axis [一月, 二月, 三月, 四月]\n  y-axis \"指标\" 0 --> 100\n  bar \"销量\" [32, 58, 74, 91]\n  line \"目标\" [30, 50, 70, 88]\n",
            ),
            (
                "journey",
                "journey\n  title 新用户上手旅程\n  section 发现\n    浏览主页: 5: 访客\n    创建账户: 3: 访客, 系统\n  section 体验\n    完成首篇笔记: 4: 用户\n",
            ),
        ];
        for (kind, source) in cases {
            for dark in [false, true] {
                let ffi_svg = engine
                    .render_svg(source.into(), true, 1, 760.0, dark, vec![])
                    .unwrap();
                let options = LayoutOptions {
                    width: 760.0,
                    theme: if dark {
                        hortus_diagram::Theme::Dark
                    } else {
                        hortus_diagram::Theme::Light
                    },
                    ..LayoutOptions::default()
                };
                let mut fonts = SystemFonts::new().unwrap();
                let scene = match hortus_diagram::parse_diagram(source).unwrap() {
                    Diagram::GitGraph(d) => layout_git_graph(&d, &options, &mut fonts).unwrap(),
                    Diagram::XyChart(d) => layout_xy_chart(&d, &options, &mut fonts).unwrap(),
                    Diagram::Journey(d) => layout_journey(&d, &options, &mut fonts).unwrap(),
                    _ => unreachable!(),
                };
                assert_eq!(scene.metrics.diagram_kind, kind);
                assert_eq!(
                    ffi_svg,
                    scene.to_svg(),
                    "{kind} (dark={dark}) render_svg must match Scene::to_svg() byte-for-byte"
                );
            }
        }
    }

    #[test]
    fn tier3_diagrams_render_svg_matches_scene_to_svg_byte_for_byte() {
        let engine = DiagramEngine::new().unwrap();
        let cases = [
            (
                "kanban",
                concat!(
                    "kanban\n",
                    "  title 迭代看板\n",
                    "  todo[待办]\n",
                    "    t1[解析器设计]@{ assigned: '林然', ticket: 'H-301', priority: 'High' }\n",
                    "  doing[进行中]\n",
                    "    t2[布局调优]@{ assigned: '陈序', ticket: 'H-302', priority: 'Normal' }\n",
                    "  done[已完成]\n",
                    "    t3[视觉基准]@{ priority: 'Low' }\n",
                ),
            ),
            (
                "radar",
                concat!(
                    "radar-beta\n",
                    "  title 引擎能力对比\n",
                    "  axis p[\"性能\"], a[\"美观\"], r[\"稳定性\"], s[\"启动速度\"], m[\"内存占用\"]\n",
                    "  curve c1[\"当前版本\"]{92, 88, 95, 90, 86}\n",
                    "  curve c2[\"上一版本\"]{78, 72, 84, 80, 74}\n",
                    "  min 0\n",
                    "  max 100\n",
                    "  ticks 5\n",
                ),
            ),
            (
                "sankey",
                concat!(
                    "sankey-beta\n",
                    "  title 能源流向分配\n",
                    "  \"风电,光伏\",区域电网,45\n",
                    "  水电,区域电网,35\n",
                    "  区域电网,工业用电,50\n",
                    "  区域电网,居民用电,30\n",
                ),
            ),
            (
                "treemap",
                concat!(
                    "treemap-beta\n",
                    "  title 研发预算结构\n",
                    "  \"核心引擎\"\n",
                    "    \"解析层\": 30\n",
                    "    \"布局层\": 45\n",
                    "  \"跨端呈现\"\n",
                    "    \"桌面端\": 35\n",
                    "    \"移动端\": 20\n",
                ),
            ),
        ];
        for (kind, source) in cases {
            for dark in [false, true] {
                let ffi_svg = engine
                    .render_svg(source.into(), true, 1, 760.0, dark, vec![])
                    .unwrap();
                let options = LayoutOptions {
                    width: 760.0,
                    theme: if dark {
                        hortus_diagram::Theme::Dark
                    } else {
                        hortus_diagram::Theme::Light
                    },
                    ..LayoutOptions::default()
                };
                let mut fonts = SystemFonts::new().unwrap();
                let scene = match hortus_diagram::parse_diagram(source).unwrap() {
                    Diagram::Kanban(d) => layout_kanban(&d, &options, &mut fonts).unwrap(),
                    Diagram::Radar(d) => layout_radar(&d, &options, &mut fonts).unwrap(),
                    Diagram::Sankey(d) => layout_sankey(&d, &options, &mut fonts).unwrap(),
                    Diagram::Treemap(d) => layout_treemap(&d, &options, &mut fonts).unwrap(),
                    _ => unreachable!(),
                };
                assert_eq!(scene.metrics.diagram_kind, kind);
                assert_eq!(
                    ffi_svg,
                    scene.to_svg(),
                    "{kind} (dark={dark}) render_svg must match Scene::to_svg() byte-for-byte"
                );
            }
        }
    }

    #[test]
    fn tier4_diagrams_render_svg_matches_scene_to_svg_byte_for_byte() {
        let engine = DiagramEngine::new().unwrap();
        let cases = [
            (
                "packet",
                concat!(
                    "packet-beta\n",
                    "  title TCP 报文头\n",
                    "  0-15: \"源端口\"\n",
                    "  16-31: \"目标端口\"\n",
                    "  +32: \"序列号\"\n",
                ),
            ),
            (
                "block",
                concat!(
                    "block-beta\n",
                    "  columns 3\n",
                    "  a[\"客户端\"] b[\"网关\"] c[(\"主库\")]\n",
                    "  a --> b\n",
                    "  b -- \"读写\" --> c\n",
                ),
            ),
            (
                "requirement",
                concat!(
                    "requirementDiagram\n",
                    "  requirement r1 {\n",
                    "    id: REQ-1\n",
                    "    text: \"低延迟渲染\"\n",
                    "    risk: High\n",
                    "    verifymethod: Test\n",
                    "  }\n",
                    "  element e1 {\n",
                    "    type: \"Engine\"\n",
                    "    docref: \"docs/arch.md\"\n",
                    "  }\n",
                    "  e1 - satisfies -> r1\n",
                ),
            ),
            (
                "architecture",
                concat!(
                    "architecture-beta\n",
                    "  group cloud_g(cloud)[云端服务]\n",
                    "  service api(server)[网关] in cloud_g\n",
                    "  service db(database)[存储] in cloud_g\n",
                    "  api:R --> L:db\n",
                ),
            ),
            (
                "c4",
                concat!(
                    "C4Container\n",
                    "  title 系统容器图\n",
                    "  Person(user, \"用户\", \"阅读与编辑笔记\")\n",
                    "  System_Boundary(b1, \"Hortus\") {\n",
                    "    Container(app, \"桌面端\", \"Swift / GTK\", \"原生渲染\")\n",
                    "    ContainerDb(fs, \"笔记目录\", \"Markdown\", \"本地纯文本\")\n",
                    "  }\n",
                    "  Rel(user, app, \"使用\")\n",
                    "  Rel(app, fs, \"读写\", \"FS\")\n",
                ),
            ),
        ];
        for (kind, source) in cases {
            for dark in [false, true] {
                let ffi_svg = engine
                    .render_svg(source.into(), true, 1, 760.0, dark, vec![])
                    .unwrap();
                let options = LayoutOptions {
                    width: 760.0,
                    theme: if dark {
                        hortus_diagram::Theme::Dark
                    } else {
                        hortus_diagram::Theme::Light
                    },
                    ..LayoutOptions::default()
                };
                let mut fonts = SystemFonts::new().unwrap();
                let scene = match hortus_diagram::parse_diagram(source).unwrap() {
                    Diagram::Packet(d) => layout_packet(&d, &options, &mut fonts).unwrap(),
                    Diagram::Block(d) => layout_block(&d, &options, &mut fonts).unwrap(),
                    Diagram::Requirement(d) => {
                        layout_requirement(&d, &options, &mut fonts).unwrap()
                    }
                    Diagram::Architecture(d) => {
                        layout_architecture(&d, &options, &mut fonts).unwrap()
                    }
                    Diagram::C4(d) => layout_c4(&d, &options, &mut fonts).unwrap(),
                    _ => unreachable!(),
                };
                assert_eq!(scene.metrics.diagram_kind, kind);
                assert_eq!(
                    ffi_svg,
                    scene.to_svg(),
                    "{kind} (dark={dark}) render_svg must match Scene::to_svg() byte-for-byte"
                );
            }
        }
    }

    #[test]
    fn nested_subgraphs_v11_shapes_and_frontmatter_roundtrip_scene_svg() {
        let engine = DiagramEngine::new().unwrap();
        let source = concat!(
            "---\n",
            "title: 综合能力校验\n",
            "config:\n",
            "  theme: neutral\n",
            "---\n",
            "flowchart LR\n",
            "  subgraph outer[外层]\n",
            "    direction TB\n",
            "    A@{ shape: doc, label: \"文档\" } --> B@{ shape: cloud, label: \"云端\" }\n",
            "    subgraph inner[内层]\n",
            "      C@{ shape: delay, label: \"等待\" } --> D@{ shape: notch-rect, label: \"卡片\" }\n",
            "    end\n",
            "    B --> C\n",
            "  end\n",
            "  E@{ shape: brace, label: \"批注\" }\n",
            "  F@{ shape: text, label: \"纯文本\" }\n",
            "  B -.-> E\n",
            "  D --> F\n",
        );
        for dark in [false, true] {
            let data = engine
                .render(source.into(), true, 1, 760.0, dark, vec![])
                .unwrap();
            assert_eq!(data.schema_version, 2);
            let from_scene = crate::scene_svg(data).unwrap();
            let direct_svg = engine
                .render_svg(source.into(), true, 1, 760.0, dark, vec![])
                .unwrap();
            assert_eq!(
                from_scene, direct_svg,
                "dark={dark}: scene_svg must match render_svg byte-for-byte"
            );
            assert!(direct_svg.contains("综合能力校验"));
        }
    }
}
