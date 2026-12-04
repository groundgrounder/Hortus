# hortus-diagram

## 引擎定位

`hortus-diagram` 是 Hortus 的纯 Rust 原生 Mermaid 排版引擎，负责解析、文字测量、自适应布局、正交路由，输出平台无关 `Scene`。不依赖 UI 框架，不联网，不写笔记目录。

## 支持图型

支持 22 大主流 Mermaid 图型：

- **mindmap / 树形 flowchart**：单根单上级树按正文宽度自动排为经典布局或响应式多栏，支持分支折叠记忆。
- **一般 flowchart / graph**：支持 `TB`/`TD`/`BT`/`LR`/`RL`、传统与 Mermaid v11 `@{ shape, label }` 扩展节点形状（含梯形 `[/...\]`/`[\.../]`、`doc`/`cloud`/`delay`/`notch-rect`/`sl-rect`/`brace`/`text` 等 21 类纯矢量节点）、多种连线（`-->`、`---`、`-.->`、`==>`、`~~~` 隐形排序边）、边标签、最多 8 层嵌套 `subgraph`（支持容器独立 `direction`、无 ID 引号/空格标题与跨容器边界正交连线）、`classDef` / `style` 样式。
- **sequenceDiagram**：支持角色对象、控制块、便签、激活条、长图底部镜像表头。
- **stateDiagram / stateDiagram-v2**：支持起止伪状态、复合状态、并发区域、fork/join、choice、便签、双向或自环转换。
- **classDiagram / classDiagram-v2**：支持三段式 UML 卡片、泛型、构造型、可见性标记、`namespace`、8 类关系及端点基数、便签。
- **erDiagram**：支持实体别名、三列属性、`PK`/`FK`/`UK` 徽标、全部 Crow's Foot 基数、实虚线关系、自关联。
- **pie**：支持 `showData`、标题、中英文引号标签与整数/小数数值，渲染现代环形图与自适应右/底图例。
- **timeline**：支持标题、多 `section`、单行与缩进续写多事件、`<br>` 换行，按可用宽度自适应多列折行或清爽纵向时间轴。
- **quadrantChart**：支持标题、双端/单端坐标轴标签、1–4 象限名、数据点与尾部修饰符，内置密集点标签防重叠避让。
- **gantt**：纯标准库日历与时间计算，支持多 `section`、`dateFormat`/`axisFormat`/`tickInterval`/`excludes`/`todayMarker`、`done`/`active`/`crit`/`milestone` 状态、时长与 `after` 依赖推算及循环依赖检测。
- **gitGraph**：支持 `LR`/`TB`/`BT` 方向与可选标题、默认 `main` 分支、`commit`（`id`/`tag`/`type`）、`branch`（`order`）、`checkout`/`switch`、`merge`、`cherry-pick`，按可用宽度自动在水平泳道与纵向泳道间切换。
- **xychart-beta / xychart**：支持分类轴与数值范围轴、自动刻度推算、单/多系列 `bar` 与 `line` 组合叠加、负值基线与图例，高密度类目自动双行错落防叠字。
- **journey**：支持标题、多 `section`、任务评分（`0..=5`）与参与者列表，宽屏提供分阶段卡片与柔和情绪曲线，窄宽自动切换纵向卡片列表配迷你分值条。
- **kanban**：支持标题、按缩进解析列与列内任务卡及 `assigned`/`ticket`/`priority` 元数据微徽章，宽屏均衡多列横排，窄宽自动折行与纵向堆叠。
- **radar-beta / radar**：支持标题、单/多行 `axis`、位置与键值映射 `curve`、`min`/`max`/`ticks`/`showLegend`/`graticule`（多边形或圆形网格），多系列半透明叠加并防维度标签重叠。
- **sankey-beta / sankey**：支持标题与 RFC-4180 CSV 流向边（含双引号与转义双引号）、迭代拓扑分层与环检测，绘制按总流量比例定高的节点竖条与三次贝塞尔顺滑流带。
- **treemap-beta / treemap**：支持标题与缩进嵌套分组/叶子树，采用 Squarified Treemap 近正方形切分与同色系低饱和叶子块，按块面积自适应展示名称与数值占比。
- **packet-beta / packet**：支持标题、显式位段、单比特与 `+bits` 增量位宽，以经典 32-bit/行位段网格配合自适应刻度标尺呈现，窄宽自动收缩至 16-bit/8-bit/行。
- **block-beta / block**：支持 `columns` 网格列数、多种语义形状、跨列 `:span`、`space` 占位、嵌套 `block ... end` 分组与块间带标签连线，窄宽自动折列。
- **requirementDiagram**：支持 6 类需求块与 `element` 块、语义风险徽章及 7 类需求追踪关系，采用分层卡片与正交圆角胶囊连线。
- **architecture-beta / architecture**：支持嵌套 `group`、`service`、`junction`、纯矢量几何图标与 `L`/`R`/`T`/`B` 四向端口连线，窄宽自动纵向堆叠分组。
- **C4Context 族**：统一支持 `C4Context`、`C4Container`、`C4Component`、`C4Dynamic`、`C4Deployment`，覆盖人物/系统/容器/组件与外部灰色区分、边界虚线容器、`[tech]` 胶囊与关系连线。

全部 22 类图型统一支持文件开头的 YAML Frontmatter（`---\ntitle: ...\nconfig: ...\n---`），自动剥离配置头、保持精确 UTF-8 源码偏移并在正文未指定标题时于画布顶部渲染居中标题。

暂不支持的图型（如 `zenuml`）返回 `Unsupported`；语法错误返回带 UTF-8 字节范围的 `Syntax`。

## Rust API

```rust,no_run
use hortus_diagram::{LayoutOptions, SystemFonts, layout, mermaid_block, parse_at};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let markdown = "```mermaid\nflowchart TB\nR[Root] --> A[First branch]\n```\n";
    let block = mermaid_block(markdown, 1)?;
    let tree = parse_at(block.source, block.source_range.start)?;
    let mut fonts = SystemFonts::new()?;
    let scene = layout(&tree, &LayoutOptions::default(), &mut fonts)?;
    let svg = scene.to_svg();
    Ok(())
}
```

- 通用多图型入口为 `parse_diagram` / `parse_diagram_at`、`MermaidBlock::parse_diagram`，返回 `Diagram::Tree`、`Graph`、`Sequence`、`State`、`Class`、`Er`、`Pie`、`Timeline`、`Quadrant`、`Gantt`、`GitGraph`、`XyChart`、`Journey`、`Kanban`、`Radar`、`Sankey`、`Treemap`、`Packet`、`Block`、`Requirement`、`Architecture`、`C4`，分别交给 `layout()`、`layout_graph()`、`layout_sequence()`、`layout_state()`、`layout_class()`、`layout_er()`、`layout_pie()`、`layout_timeline()`、`layout_quadrant()`、`layout_gantt()`、`layout_git_graph()`、`layout_xy_chart()`、`layout_journey()`、`layout_kanban()`、`layout_radar()`、`layout_sankey()`、`layout_treemap()`、`layout_packet()`、`layout_block()`、`layout_requirement()`、`layout_architecture()`、`layout_c4()`。
- `LayoutOptions.width` 默认 700 px（含左右各 24 px 内边距），拒绝非有限数值或小于 120 px 的宽度；`previous`、`viewport` 用于编辑时局部保位，不进入解析缓存。
- `Scene` 包含尺寸、sRGB 图元、文字基线度量、节点命中区域、结构指标；`hit_test` 返回节点 ID、源码字节范围。

## 字体度量

- `FontMetrics` 可替换：运行时用 `SystemFonts`（fontdb + rustybuzz），测试用 `DeterministicMetrics`。
- 西文优先系统 UI 字体，中文优先 PingFang SC，缺失时自动回退并把实际字体记入 metrics。
- 同一个 `SystemFonts` 可跨次排版复用，字体文件及整形结果仅缓存在内存中。

## CLI 渲染

在仓库根目录构建并渲染：

```sh
cargo build --release -p hortus-cli
target/release/hortus mermaid render note.md --out diagram.svg --metrics metrics.json
target/release/hortus mermaid render note.md --block 2 --width 1100 --theme dark --collapse A,B --out folded.svg
```

默认渲染第 1 个 Mermaid 块、700 px、浅色、不折叠；输入笔记只读，SVG 不得覆盖输入文件。

## 验证基准

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --release -p hortus-diagram --example benchmark -- note.md 700 30
```

基准测试只解析一次，复用字体度量对象，统计 30 次排版的中位数、首轮、最小、最大耗时；私人样本缺失时对应测试打印原因后跳过。
