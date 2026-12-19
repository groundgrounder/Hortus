# Hortus macOS

## 构建环境

运行目标为 Apple Silicon Mac，要求 macOS 26.0+；构建环境使用 Xcode 27.1（Swift 6.4）, rustup stable 和 Python 3.11+。在仓库根目录运行：

```sh
./tools/build-macos.sh
open build/Hortus.app
```

脚本依次编译 Rust 静态库、生成 UniFFI Swift 绑定、构建 SwiftPM 应用并做 ad-hoc 签名。绑定和 `.app` 均为可重建产物，不提交进仓库。

## 窗口交互

- 界面采用贴边贯通半透明侧栏与单层液态玻璃顶栏，兼顾 macOS 26 与 macOS 27。
- 通过 **文件 → 打开文件夹…**（`⌘O`）进入文件夹模式，通过 **文件 → 打开文件…**（`⇧⌘O`）或访达双击、右键「打开方式」、拖入程序坞图标打开单个文件或文件夹。
- 文件夹模式默认进入阅读视图，双击任意位置或按 `⌘E` 在阅读和编辑视图间切换，`⌘/` 在实时预览与源码模式间切换，`⌃\`` 开关终端。
- 单文件模式覆盖 13 种格式（`.md`, `.markdown`, `.mkd`, `.mdown`, `.mkdn`, `.mmd`, `.txt`, `.yaml`, `.yml`, `.toml`, `.json`, `.csv`, `.tsv`，纯文本上限 4 MB），支持隐藏目录与符号链接：每个文件在无侧栏、无标签栏的独立窗口中默认直接进入编辑视图，保留可选单文大纲、Mermaid 专注模式与「打开所在文件夹」入口；若文件落在已打开文件夹窗口的可见文件树内，则自动激活该文件夹窗口并切到对应标签页；单文件窗口不改写文件夹模式的 `session.toml` 与 `layout.toml`。
- `⌘W` 在有标签时关闭当前标签，在无标签、辅助窗口或单文件窗口中直接关闭窗口；`⇧⌘W` 关闭当前窗口；顶部标签右键菜单与「文件」菜单支持批量关闭其他或全部标签。
- 面板切换快捷键为 `⌃⌘S`, `⌥⌘I`, `⌘J`。
- 停止输入 1 秒后自动保存，`⌘S` 立即保存；切换标签、切换文件夹、窗口失焦和退出时均会保存。
- 外部修改在无本地改动时自动载入，有本地改动时提示使用磁盘版本、保留本地内容或另存冲突副本；单文件监听仅监测当前文件，不递归扫描父目录。

## 编辑细节

- 编辑视图采用按光标行展开的实时预览：代码块支持原位多语言词法高亮编辑，GFM 表格支持原位格内编辑，非源码模式下不退回原始围栏源码。
- 支持打开并编辑文件夹中的伴随纯文本文件（`.txt`, `.yaml`, `.yml`, `.toml`, `.json`, `.csv`, `.tsv`），采用等宽双态排版并为 YAML, TOML 和 JSON 提供词法高亮。
- 列表末尾回车续写前缀，空列表项回车结束列表；`Tab` / `Shift-Tab` 调整缩进；点击任务方括号或按 `⌘⏎` 切换勾选，每次操作记为一步撤销。
- `⌘F` 打开查找栏，`⌘G` / `⇧⌘G` 跳到下一处或上一处，`⇧⌘H` 打开查找并替换；图块内匹配会先展开源码。
- 粘贴默认按纯文本处理；无障碍标题转子提供标题级别与源码字节范围。

## 渲染管线

- `SceneRenderer` 提供纯 Core Graphics / Core Text 绘制；`DiagramView` 负责命中测试、指针样式和逐节点无障碍。
- `DiagramService` 在后台持有 Rust 图引擎，缓存当前文档不可变 Core Text 行；字宽显式对齐 Rust `wght` / `opsz` 轴。
- 正文连接 `DiagramContentStorage → NSTextLayoutManager → NSTextContainer → DiagramTextView`，始终使用 TextKit 2；底层 `NSTextStorage` 保存完整源码，只排版可见视口区域。
- 输入法组合期间冻结图投影、语义样式和自动保存，组合结束后统一刷新。

## 原子保存

- 使用系统 `itemReplacementDirectory` 在同卷暂存写入，复制原文件创建时间、扩展属性、权限、所有者和 ACL，替换前再次核对内容基线。
- 已有文件走原子 rename，新文件走不覆盖同名文件的硬链接发布；整卷根目录作为文件夹打开时，仅允许短暂系统 `.TemporaryItems/…/NSIRD_*` 暂存并事后清理。
- 保留原始 LF / CRLF, UTF-8 BOM 和结尾换行；非 UTF-8 或只读文件以只读打开。
- 未保存草稿按文件夹路径和笔记路径的 FNV-1a 64 位哈希存入缓存 `recovery/`，重启后可选择恢复或丢弃。

## 目录隔离

- 配置默认存于 `~/.config/hortus/`，可重建缓存存于 `~/Library/Caches/Hortus/`，Agent 快照存于 `~/Library/Application Support/Hortus/agent-sessions/`。
- 自动化检查通过 `HORTUS_CONFIG_DIR` 和 `HORTUS_CACHE_DIR` 传入隔离目录，避免触碰个人状态。
- 应用不向用户文件夹写入任何配置、缓存或状态文件。

## 滚动稳定

阅读和编辑视图共用 `DiagramScrollView`：经典滚动条模式下固定预留系统滚动条宽度，覆盖模式下不预留，两者从同一稳定内容宽度计算正文、图表、表格、公式和图片；文档宽度通知忽略滚动条显隐引起的瞬时 frame 波动。

## 自动化检查

常用单元测试和专项检查脚本：

```sh
./tools/test-macos.sh
python3 -B tools/check-macos-workspace.py
python3 -B tools/check-idle-and-tabs.py --output target/reports/idle-and-tabs
python3 -B tools/check-diagram-view.py
python3 -B tools/check-edit-and-save.py
python3 -B tools/check-save-metadata.py
python3 -B tools/check-styled-source.py
```

滚动稳定性四组合检查：

```sh
python3 -B tools/check-diagram-scroll-stability.py --scrollbars=always --mode=reading --output target/reports/scroll-stability/always-reading
python3 -B tools/check-diagram-scroll-stability.py --scrollbars=always --mode=editing --output target/reports/scroll-stability/always-editing
python3 -B tools/check-diagram-scroll-stability.py --scrollbars=when-scrolling --mode=reading --output target/reports/scroll-stability/overlay-reading
python3 -B tools/check-diagram-scroll-stability.py --scrollbars=when-scrolling --mode=editing --output target/reports/scroll-stability/overlay-editing
```

真实 HID 输入回归（需简体拼音输入法 `com.apple.inputmethod.SCIM.ITABC` 与终端辅助功能授权）：

```sh
python3 -B tools/check-real-edit.py --output target/reports/real-edit
python3 -B tools/check-editor-commands.py --output target/reports/editor-commands
```

自检常用应用参数：`--empty`、`--vault=<绝对路径>`、`--note=<相对路径>`、`--light` / `--dark`、`--snapshot=<绝对路径>`、`--metrics=<绝对路径>`。截图基于本进程 ScreenCaptureKit 接口，无需系统录屏授权。
