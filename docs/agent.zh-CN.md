# Agent 协作

[English](agent.md)

[返回首页](../README.zh-CN.md)

Hortus 将 Agent 工作流放入桌面和 Android 工作区，同时保留只读查询边界和可恢复的文件夹快照。

## 对话面板

macOS, Linux 和 Android 三端均内置基于共享 Rust 内核的直连 API Agent。在 macOS（`⌘⇧A`）和 Linux（`Ctrl+Shift+A`）桌面端，Hortus 另在共享配置层统一维护 13 项内置 CLI 预设，覆盖 Codex（`codex app-server`）以及 Antigravity CLI, OMP, Claude Code, OpenCode, Hermes, Pi, Gemini CLI, GitHub Copilot, Kimi CLI, Qwen Code, Goose 和 Kiro CLI 等标准 ACP 客户端；独立 `hortus` CLI 仍保持离线只读。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="images/agent-panel-dark.png">
    <img alt="Hortus macOS 原生 Agent 对话面板，展示流式 Markdown 回复、工具调用轨迹和模型控制" src="images/agent-panel-light.png" width="820">
  </picture>
  <br>
  <sub>macOS 原生 Agent 对话面板（演示会话）</sub>
</p>

- **内置 API**：支持 **OpenAI 兼容**（`/v1/chat/completions`, `/v1/models`）和 **Anthropic**（`/v1/messages`, `/v1/models`）双协议流式对话。提供 7 家单源服务商预设（DeepSeek, OpenAI, Anthropic, Google AI Studio, OpenRouter, SiliconFlow 和本地 Ollama），同时支持自定义端点以及跟随系统、直连、自定义代理三态设置。
- **连接测试**：在「设置 → Agent」按需点击**测试连接**，探测 CLI 客户端的 `initialize` 握手（展示服务端名称、版本以及恢复、MCP、审批、只读等能力标签），或检测 API 端点耗时与实际能力。API 配置还提供按需**拉取列表**以获取可用模型。
- **限库工具**：内置 13 项限库工具，含 8 项只读工具（`list_files`, `read_note`, `search_notes`, `backlinks`, `outline`, `tags`, `broken_links`, `mermaid_check`）和 5 项写入工具（`create_note`, `edit_note`, `write_note`, `move_note`, `delete_note`）。全程校验目录边界，支持只读、审批和自动批准三档权限会话内实时切换；移动笔记会同步改写双链和 Markdown 链接，失败时自动恢复原状。
- **目录规则**：若当前文件夹根目录存在 `AGENTS.md`，发送 API 消息时自动以只读方式附带（上限 32 KB，按 UTF-8 边界截断）。不扫描子目录，不跟随符号链接，也不会创建或修改该文件。
- **凭证存储**：API Key 绝不写入 `config.toml` 或笔记文件夹。macOS 和 Linux 将其保存在应用数据目录的本机 `0600` 私有文件 `api-keys.json` 中（`0700` 父目录、`O_NOFOLLOW`、原子替换）；Android 端经 `AndroidKeyStore` AES-256-GCM 加密保存在应用私有目录。日志和错误信息均做脱敏处理。
- **会话历史**：支持跨会话标题和本地对话正文搜索并展示命中摘要，按适配器和状态筛选，行内重命名、单条删除以及已结束会话批量清理。运行中的会话受保护不可删除；删除带可用快照的会话前会显示快照体积并确认改动无法再恢复，不会修改用户文件夹内容。
- **流式排版**：回复直接以原生 Markdown、高亮代码、LaTeX 公式和 Mermaid 图表呈现，工具调用和思考轨迹可原地展开。
- **会话控制**：支持将当前笔记或选区附为上下文片段、响应权限审批、在空闲态或会话中实时切换模型和思考强度、在模型菜单原地刷新 API 模型列表、复制或单步撤销插入回复；按 `Esc` 可中止当前回合。
- **本地存储**：会话记录（`transcript.json`）以 `0600` 权限保存在平台应用数据目录中（滚动上限 8 MB）。重新打开可恢复的会话即可基于本地记录沿用原有快照继续多轮对话。

## 文件夹快照

在 macOS, Linux 或 Android 上发送首条 Agent 消息前，Hortus 会在应用数据目录创建整个文件夹的快照：

- **写时复制**：macOS 优先使用 APFS `clonefile`，Linux 支持时使用 reflink，Android 和其他文件系统退回完整复制。
- **快照边界**：保留附件权限、跳过 `.git`、不跟随符号链接；快照创建失败时会阻止发送首条消息。
- **改动审阅**：外部修改会原地刷新打开中的笔记。在**改动**面板可查看行级增删和重命名记录；当无运行中回合且无未保存编辑冲突时，可在校验摘要后按块、单文件或整场会话恢复。

## 内置终端

适用于 macOS 和 Linux 桌面端。在 macOS 按 `` ⌃` ``、在 Linux 按 `Ctrl+J` 可在右侧栏打开工作目录为文件夹根目录的内置终端。Hortus 会设置 `HORTUS_VAULT` 并将内置 `hortus` 加入 `PATH`。

- **发送路径**：按 `⌃⌘L`（Linux 为 `Ctrl+Shift+L`）发送当前笔记相对路径，不自动回车。
- **发送选区**：按 `⇧⌃⌘L`（Linux 为 `Ctrl+Shift+K`）通过 bracketed paste 发送选中文本，不自动回车。

## 命令行

`hortus` CLI 随 macOS 和 Linux 桌面端提供。macOS 版在 `Hortus.app` 中内置 `Contents/Helpers/hortus`（可在「设置 → Agent」软链至 `~/.local/bin/hortus`），Linux 安装包内置同级 `hortus` 命令。除 `guide` 和 `--version` 外，所有查询子命令和 `hortus mcp` 均保持离线只读并输出结构化 JSON；`hortus tui` 则启动可编辑的交互式终端工作区：

| 命令 | 用途 |
| --- | --- |
| `hortus --version`（`-V`） | 输出 CLI 版本号 |
| `hortus tui [FILE_OR_DIR] [--mode read\|edit\|source] [--proto auto\|kitty\|ascii] [--lang en\|zh] [--keymap default\|vim] [--theme NAME]` | 启动交互式终端工作区，打开文件夹或单个文件（支持原位编辑、内联图表公式、Vim 模式、配色和 Agent 面板） |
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
