# Mermaid Diagrams

[简体中文](mermaid.zh-CN.md)

[Back to README](../README.md)

Hortus renders Mermaid diagrams with a shared Rust engine (`crates/hortus-diagram`). All three native clients and the `hortus` CLI produce identical geometry without a WebView.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="images/flowchart-dark.png">
    <img alt="Hortus 1.5.2 native Mermaid flowchart showing the Native Agent Workflow with nested subgraphs, smooth spline edges, and borderless halo labels" src="images/flowchart-light.png" width="760">
  </picture>
  <br>
  <sub>Hortus 1.5.2 native Rust layout: nested subgraphs, smooth splines, and borderless halo labels</sub>
</p>

## Diagram types

All 22 supported diagram types are organized into four groups:

| Category | Types |
| --- | --- |
| **Core** | `mindmap`, `flowchart`, `sequenceDiagram`, `stateDiagram`, `classDiagram`, `erDiagram` |
| **Data** | `pie`, `quadrantChart`, `xychart-beta`, `radar-beta`, `sankey-beta`, `treemap-beta`, `packet-beta` |
| **Planning** | `timeline`, `gantt`, `gitGraph`, `journey`, `kanban` |
| **System** | `block-beta`, `requirementDiagram`, `architecture-beta`, C4 family (`C4Context`, `C4Container`, `C4Component`, `C4Dynamic`, `C4Deployment`) |

Unsupported diagram headers such as `zenuml` stay visible as source code instead of hiding content.

## Layout rules

- **Column wrapping**: Mindmaps and tree-shaped flowcharts wrap wide branches into readable columns at body text size and remember folded branches.
- **Smooth splines**: Starting in 1.5.1, flowcharts and state diagrams use layered placement with smooth spline edges, sweeping back-edges, teardrop self-loops, and borderless halo edge labels.
- **Nested subgraphs**: Flowcharts support up to 8 levels of nested `subgraph` blocks, cross-boundary edges, and Mermaid v11 `@{ shape, label }` node shapes.
- **YAML frontmatter**: All 22 diagram types parse leading `---` frontmatter blocks (`title`, `config`, `displayMode`, `theme`) while preserving exact source byte offsets for diagnostics and error ranges.

## Interactive controls

- **Node links**: Click `[[wikilinks]]` inside diagram nodes to open the linked note.
- **Source jump**: `⌘-click` on macOS or `Ctrl-click` on Linux jumps to the corresponding source line inside the note or diagram file.
- **Focus Mode**: Press `⇧⌘D` on macOS or `Ctrl+Shift+D` on Linux to inspect any diagram with 25%–400% vector zoom, panning, a minimap, and node search. The floating top bar hides automatically after inactivity.

## Export

Every laid-out diagram exports directly from the app to **SVG**, **2× PNG**, or **vector PDF**. From the terminal, `hortus mermaid render` outputs SVG alongside optional layout metrics JSON and semantic scene JSON:

```sh
hortus mermaid render notes/architecture.md --block 1 --width 700 --theme light --out diagram.svg
hortus mermaid check notes/architecture.md
```
