# Mermaid 图表

[English](mermaid.md)

[返回首页](../README.zh-CN.md)

Hortus 通过共享 Rust 引擎（`crates/hortus-diagram`）排版 Mermaid 图表。三端原生应用和 `hortus` CLI 无需 WebView 即可输出完全一致的几何布局。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="images/flowchart-dark.png">
    <img alt="Hortus 1.5.2 原生渲染的 Mermaid 流程图，展示嵌套子图、平滑样条曲线和无边框光晕标签" src="images/flowchart-light.png" width="760">
  </picture>
  <br>
  <sub>Hortus 1.5.2 原生 Rust 布局：嵌套子图、平滑样条和无边框光晕标签</sub>
</p>

## 图型清单

引擎原生支持 22 类图型，按用途分为 4 组：

| 类别 | 图型 |
| --- | --- |
| **基础** | `mindmap`, `flowchart`, `sequenceDiagram`, `stateDiagram`, `classDiagram`, `erDiagram` |
| **数据** | `pie`, `quadrantChart`, `xychart-beta`, `radar-beta`, `sankey-beta`, `treemap-beta`, `packet-beta` |
| **计划** | `timeline`, `gantt`, `gitGraph`, `journey`, `kanban` |
| **系统** | `block-beta`, `requirementDiagram`, `architecture-beta`, C4 系列（`C4Context`, `C4Container`, `C4Component`, `C4Dynamic`, `C4Deployment`） |

遇到 `zenuml` 等暂未支持的图型时，界面直接保留源码显示。

## 排版规则

- **树形分栏**：思维导图和树形流程图会按正文字号自动分栏，避免宽图缩小成无法辨认的小字，并记住已折叠分支。
- **平滑样条**：自 1.5.1 起，流程图和状态图升级为分层管线，采用平滑样条曲线、连续大弧回边、泪滴自环和无边框光晕边标签。
- **嵌套子图**：流程图支持最多 8 层嵌套 `subgraph`、跨子图边界连线和 Mermaid v11 `@{ shape, label }` 节点形状。
- **Frontmatter 解析**：全部 22 类图型均识别开头的 `---` YAML Frontmatter（`title`, `config`, `displayMode`, `theme`），并保持精确的 UTF-8 源码偏移以准确定位错误范围。

## 交互能力

- **节点双链**：点击图表节点内的 `[[双链]]` 可直接打开目标笔记。
- **源码定位**：在 macOS 按住 `⌘` 单击、在 Linux 按住 `Ctrl` 单击带链接节点，可回跳到对应的源码行。
- **专注模式**：按 `⇧⌘D`（Linux 为 `Ctrl+Shift+D`）进入专注模式，提供 25%–400% 矢量缩放、平移、小地图和节点搜索；顶部悬浮栏在静止后自动隐藏。

## 导出格式

任意已排版图表均可在应用内直接导出为 **SVG**、**2× PNG** 或 **矢量 PDF**。通过命令行也可离线导出 SVG、布局指标 JSON 和语义场景 JSON：

```sh
hortus mermaid render notes/architecture.md --block 1 --width 700 --theme light --out diagram.svg
hortus mermaid check notes/architecture.md
```
