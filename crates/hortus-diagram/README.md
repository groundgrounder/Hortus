# hortus-diagram

## 引擎定位

`hortus-diagram` 是 Hortus 的纯 Rust 原生 Mermaid 排版引擎，负责解析、文字测量、自适应布局和正交路由，输出平台无关的 `Scene`。引擎不依赖 UI 框架，不联网，不写入用户文件夹。

## 支持图型

引擎原生支持 22 类 Mermaid 图型：

- **mindmap**：覆盖思维导图以及单根单上级的树形 `flowchart`，按正文宽度自动排为经典布局或响应式多栏，支持分支折叠记忆。
- **flowchart**：兼容 `graph` 关键字，支持 `TB`、`TD`、`BT`、`LR`、`RL` 方向，支持传统与 Mermaid v11 `@{ shape, label }` 扩展节点形状（含梯形 `[/...\]`/`[\.../]`、`doc`、`cloud`、`delay`、`notch-rect`、`sl-rect`、`brace`、`text` 等 21 类纯矢量节点）、多种连线（`-->`、`---`、`-.->`、`==>`、`~~~` 隐形排序边）、边标签、最多 8 层嵌套 `subgraph`（支持容器独立 `direction`、无 ID 引号或空格标题以及跨容器边界正交连线）和 `classDef` / `style` 样式。
- **sequenceDiagram**：支持角色对象、控制块、便签、激活条和长图底部镜像表头。
- **stateDiagram**：兼容 `stateDiagram-v2`，支持起止伪状态、复合状态、并发区域、fork/join, choice、便签以及双向或自环转换。
- **classDiagram**：兼容 `classDiagram-v2`，支持三段式 UML 卡片、泛型、构造型、可见性标记、`namespace`、8 类关系及端点基数和便签。
- **erDiagram**：支持实体别名、三列属性、`PK`/`FK`/`UK` 徽章、全部 Crow's Foot 基数、实虚线关系和自关联。
- **pie**：支持 `showData`、标题、中英文引号标签与整数或小数数值，渲染环形图与自适应右置或底置图例。
- **timeline**：支持标题、多 `section`、单行与缩进续写多事件、`<br>` 换行，按可用宽度自适应多列折行或纵向时间轴。
- **quadrantChart**：支持标题、双端或单端坐标轴标签、1–4 象限名、数据点与尾部修饰符，内置密集点标签防重叠避让。
- **gantt**：采用纯标准库日历与时间计算，支持多 `section`、`dateFormat`/`axisFormat`/`tickInterval`/`excludes`/`todayMarker`、`done`/`active`/`crit`/`milestone` 状态、时长与 `after` 依赖推算及循环依赖检测。
- **gitGraph**：支持 `LR`/`TB`/`BT` 方向与可选标题、默认 `main` 分支、`commit`（`id`/`tag`/`type`）、`branch`（`order`）、`checkout`/`switch`、`merge`、`cherry-pick`，按可用宽度自动在水平泳道与纵向泳道间切换。
- **xychart-beta**：兼容 `xychart`，支持分类轴与数值范围轴、自动刻度推算、单或多系列 `bar` 与 `line` 组合叠加、负值基线与图例，高密度类目自动双行错落防叠字。
- **journey**：支持标题、多 `section`、任务评分（`0..=5`）与参与者列表，宽屏显示分阶段卡片与情绪曲线，窄宽自动切换纵向卡片列表配分值条。
- **kanban**：支持标题、按缩进解析列与列内任务卡及 `assigned`/`ticket`/`priority` 字段徽章，宽屏均衡多列横排，窄宽自动折行与纵向堆叠。
- **radar-beta**：兼容 `radar`，支持标题、单或多行 `axis`、位置与键值映射 `curve`、`min`/`max`/`ticks`/`showLegend`/`graticule`（多边形或圆形网格），多系列半透明叠加并防维度标签重叠。
- **sankey-beta**：兼容 `sankey`，支持标题与 RFC-4180 CSV 流向边（含双引号与转义双引号）、迭代拓扑分层与环检测，绘制按总流量比例定高的节点竖条与三次贝塞尔流带。
- **treemap-beta**：兼容 `treemap`，支持标题与缩进嵌套分组和叶子树，采用 Squarified Treemap 近正方形切分与同色系低饱和叶子块，按块面积自适应展示名称与数值占比。
- **packet-beta**：兼容 `packet`，支持标题、显式位段、单比特与 `+bits` 增量位宽，以 32-bit/行位段网格配合自适应刻度标尺呈现，窄宽自动收缩至 16-bit 或 8-bit/行。
- **block-beta**：兼容 `block`，支持 `columns` 网格列数、多种语义形状、跨列 `:span`、`space` 占位、嵌套 `block ... end` 分组与块间带标签连线，窄宽自动折列。
- **requirementDiagram**：支持 6 类需求块与 `element` 块、语义风险徽章及 7 类需求追踪关系，采用分层卡片与正交圆角连线。
- **architecture-beta**：兼容 `architecture`，支持嵌套 `group`、`service`、`junction`、纯矢量几何图标与 `L`/`R`/`T`/`B` 四向端口连线，窄宽自动纵向堆叠分组。
- **C4Context 族**：统一支持 `C4Context`、`C4Container`、`C4Component`、`C4Dynamic`、`C4Deployment`，覆盖人物、系统、容器、组件与外部灰色区分、边界虚线容器、`[tech]` 标记与关系连线。

全部 22 类图型统一支持文件开头的 YAML Frontmatter（`---\ntitle: ...\nconfig: ...\n---`），自动剥离配置头、保持精确 UTF-8 源码偏移，并在正文未指定标题时于画布顶部渲染居中标题。

暂不支持的图型（如 `zenuml`）返回 `Unsupported`；语法错误返回带 UTF-8 字节范围的 `Syntax`。

## 共享正交布线与标签归属

带节点连线的 8 类图型（`flowchart`、`state`、`class`、`er`、`C4`、`architecture`、`block`、`requirement`）统一走 `graph_router` 共享正交网格引擎与全局标签放置：

- **障碍分层与动态层距**：容器全宽标题栏仅作为边标签禁区，连线只避让实际标题文字框与卡片本体，避免跨容器顶边因标头带被迫外绕；前向边与非硬锁定带标签边施加节点外包络越界惩罚，按换侧幅度分层计价，路由期标签区作为温和走廊引导而非硬墙；TB/BT 流程图按相邻层间实际跨越的带标签边密度动态放宽密集层距，稀疏单标签层距保持紧凑。
- **标签归属、全图避箭与净空**：`label` 与 `packing` 共同校验“胶囊边缘到所属边最近点的最短连线不得穿越任何其它边或非容器卡片”，常规宽度（≥ 240 px）下强制标签外框间距 ≥ 6 px、全面避让全图箭头区域与非所属边，并在必要时触发全局 `Corridor` 回溯排布与有界阻挡边退让；`flowchart` 维持既有竖段侧置契约，卡片/UML/状态图竖直无冲突段优先居中在线上或局部微移避让并行线，并保留 `class`/`er` 20 px、`state` 12 px 端点符号净空。
- **长标识符排版与窄宽端口适配**：常规宽度下允许长英文与代码标识符在形状安全上限内适度展宽减少非必要折行，折行按“空格 → `/` `.` `_` `-` `:` 分隔符 → 驼峰边界 → 紧急字符切分”分级处理并做反孤儿尾字平衡（保留中文标点避头尾）；多出入度节点在各形状安全边界内按对端次序均匀分布端口，避免窄宽下交叉打结或越出圆角/斜边；`architecture` 按显式 `L`/`R`/`T`/`B` 端口做轻量二维相对坐标排布，`requirement` 按上下层连接做居中重心排序与有界交叉最小化，极窄宽（120–160 px）保持局部行距紧凑且不撕碎短词。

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

- 通用多图型入口为 `parse_diagram` / `parse_diagram_at` 和 `MermaidBlock::parse_diagram`，返回 `Diagram::Tree`、`Graph`、`Sequence`、`State`、`Class`、`Er`、`Pie`、`Timeline`、`Quadrant`、`Gantt`、`GitGraph`、`XyChart`、`Journey`、`Kanban`、`Radar`、`Sankey`、`Treemap`、`Packet`、`Block`、`Requirement`、`Architecture`、`C4`，分别交给对应 `layout_*` 函数排版。
- `LayoutOptions.width` 默认 700 px（含左右各 24 px 内边距），拒绝非有限数值或小于 120 px 的宽度；`previous` 和 `viewport` 用于编辑时局部保位，不进入解析缓存。
- `Scene` 包含尺寸、sRGB 图元、文字基线度量、节点命中区域和结构指标；`hit_test` 返回节点 ID 与源码字节范围。

## 字体度量

- `FontMetrics` 可替换：运行时使用 `SystemFonts`（fontdb + rustybuzz），测试使用 `DeterministicMetrics`。
- 西文优先系统 UI 字体，中文优先 PingFang SC，缺失时自动回退并把实际字体记入 metrics。
- 同一个 `SystemFonts` 可跨次排版复用，字体文件与整形结果仅缓存在内存中。

## CLI 渲染

在仓库根目录构建并渲染：

```sh
cargo build --release -p hortus-cli
target/release/hortus mermaid render note.md --out diagram.svg --metrics metrics.json
target/release/hortus mermaid render note.md --block 2 --width 1100 --theme dark --collapse A,B --out folded.svg
```

默认渲染第 1 个 Mermaid 块、700 px、浅色、不折叠；输入笔记只读，SVG 不会覆盖输入文件。

## 验证基准

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --release -p hortus-diagram --example benchmark -- note.md 700 30
```

基准测试只解析一次并复用字体度量对象，统计 30 次排版的中位数、首轮、最小和最大耗时；私人样本缺失时，对应测试打印原因后跳过。
