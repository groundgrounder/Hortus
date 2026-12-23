# Agent 协作

[English](agent.md)

[返回首页](../README.zh-CN.md)

Hortus 将本机 Agent 工作流直接放入桌面工作区，同时保留只读查询边界和可恢复的文件夹快照。

## 对话面板

在 macOS 按 `⌘⇧A`、在 Linux 按 `Ctrl+Shift+A` 打开右侧栏的原生 Agent 对话面板。Hortus 在共享配置层统一维护 13 项内置 CLI 预设，覆盖 Codex（`codex app-server`）以及 Antigravity CLI, OMP, Claude Code, OpenCode, Hermes, Pi, Gemini CLI, GitHub Copilot, Kimi CLI, Qwen Code, Goose 和 Kiro CLI 等标准 ACP 客户端。

- **连接测试**：在「设置 → Agent」按需点击**测试连接**发起 `initialize` 握手探测，展示服务端名称、版本以及声明的能力标签（恢复、MCP、审批、只读），支持取消、超时和进程清理。
- **会话历史**：支持跨会话标题和本地对话正文搜索并展示命中摘要，按适配器和状态筛选，行内重命名、单条删除以及已结束会话批量清理。运行中的会话受保护不可删除；删除带可用快照的会话前会显示快照体积并确认改动无法再恢复，不会修改用户文件夹内容。
- **流式排版**：回复直接以原生 Markdown、高亮代码、LaTeX 公式和 Mermaid 图表呈现，工具调用和思考轨迹可原地展开。
- **会话控制**：支持将当前笔记或选区附为上下文片段、响应权限审批、切换模型和思考强度（取决于客户端支持）、复制或单步撤销插入回复；按 `Esc` 可中止当前回合。
- **本地存储**：会话记录以 `0600` 权限保存在平台应用数据目录中（滚动上限 8 MB）。重新打开可恢复的会话即可沿用原有快照继续对话。

## 文件夹快照

发送首条 Agent 消息前，Hortus 会在应用数据目录创建整个文件夹的快照：

- **写时复制**：macOS 优先使用 APFS `clonefile`，Linux 支持时使用 reflink，其他文件系统退回完整复制。
- **快照边界**：保留附件权限、跳过 `.git`、不跟随符号链接；快照创建失败时会阻止发送首条消息。
- **改动审阅**：外部修改会原地刷新打开中的笔记。在**改动**面板可查看行级增删和重命名记录；当无运行中回合且无未保存编辑冲突时，可在校验摘要后按块、单文件或整场会话恢复。

## 内置终端

在 macOS 按 `` ⌃` ``、在 Linux 按 `Ctrl+J` 可在右侧栏打开工作目录为文件夹根目录的内置终端。Hortus 会设置 `HORTUS_VAULT` 并将内置 `hortus` 加入 `PATH`。

- **发送路径**：按 `⌃⌘L`（Linux 为 `Ctrl+Shift+L`）发送当前笔记相对路径，不自动回车。
- **发送选区**：按 `⇧⌃⌘L`（Linux 为 `Ctrl+Shift+K`）通过 bracketed paste 发送选中文本，不自动回车。

## 命令行

macOS 版在 `Hortus.app` 中内置 `Contents/Helpers/hortus`（可在「设置 → Agent」软链至 `~/.local/bin/hortus`），Linux 安装包内置同级 `hortus` 命令。除 `guide` 和 `--version` 外，所有子命令均离线输出结构化 JSON：

| 命令 | 用途 |
| --- | --- |
| `hortus --version`（`-V`） | 输出 CLI 版本号 |
| `hortus guide` | 输出内置或用户覆写的 `agent-guide.md` |
| `hortus mcp [--vault DIR]` | 启动只读 stdio MCP 服务 |
| `hortus mermaid render <note.md\|diagram.mmd> [参数] --out diagram.svg` | 渲染图表（支持 `--block N`, `--width 700`, `--theme light\|dark`, `--collapse id,id`, `--metrics metrics.json`, `--scene scene.json`） |
| `hortus mermaid check <note.md\|diagram.mmd> [--block N]` | 校验笔记或图表文件中的 Mermaid 语法 |
| `hortus search <query> [--vault DIR] [--limit N]` | 全文检索文件夹（默认上限 `50`） |
| `hortus backlinks <note> [--vault DIR]` | 列出指向 `<note>` 的反向链接 |
| `hortus links <note> [--vault DIR]` | 列出 `<note>` 的外链及解析结果 |
| `hortus tags [tag] [--vault DIR]` | 列出全部标签，或包含指定标签的笔记 |
| `hortus outline <note> [--vault DIR]` | 返回 `<note>` 的标题大纲 |
| `hortus orphans [--vault DIR]` | 列出没有入链的孤立笔记 |
| `hortus broken-links [--vault DIR]` | 列出目标缺失或存在多义匹配的断链 |

## MCP 服务

支持 MCP 的客户端可通过 stdio 连接 `hortus`：

```json
{
  "mcpServers": {
    "hortus": {
      "command": "hortus",
      "args": ["mcp", "--vault", "/path/to/your/folder"]
    }
  }
}
```

`hortus mcp` 运行期间不写盘、不联网，支持 `2024-11-05`, `2025-03-26` 和 `2025-06-18` 三版协议。

| 名称 | 类型 | 说明 |
| --- | --- | --- |
| `hortus_search` | 工具 | 检索短语并返回匹配摘要（参数 `query`, 可选 `limit`） |
| `hortus_backlinks` | 工具 | 列出指向 `note` 的全部笔记 |
| `hortus_links` | 工具 | 列出 `note` 中的外链及其解析状态 |
| `hortus_tags` | 工具 | 列出全部标签，或筛选包含 `tag` 的笔记 |
| `hortus_outline` | 工具 | 返回 `note` 的标题大纲 |
| `hortus_orphans` | 工具 | 列出无入链笔记 |
| `hortus_broken_links` | 工具 | 列出目标缺失或多义匹配的链接 |
| `hortus_mermaid_check` | 工具 | 校验 `note` 中的 Mermaid 图块（可选从 1 开始的 `block`） |
| `hortus_guide` | 工具 | 返回当前生效的 Agent 指南 |
| `hortus://guide` | 资源 | 以 Markdown 提供当前生效的 Agent 指南 |
