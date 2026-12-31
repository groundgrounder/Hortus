# Agent Workflows

[简体中文](agent.zh-CN.md)

[Back to README](../README.md)

Hortus integrates Agent workflows across desktop and Android workspaces while keeping folder changes reviewable and offline-safe by default.

## Native panel

Hortus provides a built-in direct API Agent backed by the shared Rust core across macOS, Linux, and Android. On macOS (`⌘⇧A`) and Linux (`Ctrl+Shift+A`), Hortus also manages 13 built-in CLI presets from a single shared registry in the right sidebar, covering Codex (`codex app-server`) and standard ACP clients (Antigravity CLI, OMP, Claude Code, OpenCode, Hermes, Pi, Gemini CLI, GitHub Copilot, Kimi CLI, Qwen Code, Goose, and Kiro CLI), while keeping the standalone `hortus` CLI strictly offline.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="images/agent-panel-dark.png">
    <img alt="Hortus macOS native Agent panel displaying streamed Markdown replies, tool trace, and model controls beside a note" src="images/agent-panel-light.png" width="820">
  </picture>
  <br>
  <sub>macOS native Agent panel (demo session)</sub>
</p>

- **Built-in API**: Supports **OpenAI-compatible** (`/v1/chat/completions`, `/v1/models`) and **Anthropic** (`/v1/messages`, `/v1/models`) streaming protocols. Seven single-source provider presets (**DeepSeek**, **OpenAI**, **Anthropic**, **Google AI Studio**, **OpenRouter**, **SiliconFlow**, and local **Ollama**) sit alongside custom endpoints and three-state proxy settings (`Follow System`, `Direct`, `Custom Proxy`).
- **Connection test**: Run **Test Connection** on demand in **Settings → Agent** to probe CLI `initialize` handshakes (server name, version, and advertised capabilities `Resume`, `MCP`, `Approval`, `Read-Only`) or verify API endpoints with elapsed time and capability checks. API profiles also provide an explicit **Fetch** action to load available models.
- **Folder tools**: Direct API sessions expose 13 folder-scoped tools: 8 read-only (`list_files`, `read_note`, `search_notes`, `backlinks`, `outline`, `tags`, `broken_links`, `mermaid_check`) and 5 write tools (`create_note`, `edit_note`, `write_note`, `move_note` with automatic link updates and restore on failure, and `delete_note`), enforcing path boundary checks and three live permission modes (`Read-Only`, `Interactive` approval, `Auto-Approve`).
- **Root context**: If a root-level `AGENTS.md` exists in the active folder, API turns attach it read-only (capped at 32 KB on a UTF-8 boundary). Subdirectories and symbolic links are ignored, and Hortus never creates or modifies the file.
- **Credential storage**: API keys are never written to `config.toml` or note folders. On macOS and Linux, keys are stored in a private per-device `0600` file (`api-keys.json`) inside the platform app data directory (`0700` parent, `O_NOFOLLOW`, atomic replace). On Android, keys are encrypted with `AndroidKeyStore` AES-256-GCM inside app-private storage. Secrets are redacted across logs and errors.
- **Session history**: Search across session titles and local transcripts with matched snippet previews, filter by adapter or state, rename sessions inline, delete individual ended sessions, or batch-clean ended sessions. Active sessions remain protected from deletion; deleting a session with a usable snapshot shows its size and confirms that changes can no longer be restored without modifying user folders.
- **Streaming output**: Replies render natively as Markdown, highlighted code, LaTeX math, and Mermaid diagrams. Tool traces and thinking steps expand inline.
- **Turn controls**: Attach the active note or selection as context, approve or deny permission requests, switch models or reasoning effort when idle or mid-session, refresh the API model list in place from the model menu, copy or insert replies with single-step undo, and press `Esc` to stop the current turn.
- **Local storage**: Session transcripts (`transcript.json`) are stored in the platform app data directory with `0600` permissions (rolling cap of 8 MB). Reopen a resumable session to continue multi-turn conversations from the local transcript alongside its existing snapshot.

## Folder snapshots

Before sending the first Agent message on macOS, Linux, or Android, Hortus captures a full-folder snapshot in the app data directory:

- **Copy-on-write**: Uses APFS `clonefile` on macOS and reflink on Linux where supported, falling back to full copy on Android and other filesystems.
- **Boundaries**: Preserves attachment permissions, skips `.git`, and never follows symbolic links. If snapshot creation fails, the first message is blocked.
- **Changes review**: External edits refresh open notes in place. The **Changes** panel displays line-level additions, removals, and renames, allowing digest-verified restore by block, single file, or full session when no Agent turn is active and no unsaved edits conflict.

## Built-in terminal

Available on macOS and Linux desktop workspaces. Press `` ⌃` `` on macOS or `Ctrl+J` on Linux to open the terminal at the folder root. Hortus sets `HORTUS_VAULT` and adds the bundled `hortus` binary to `PATH`.

- **Send path**: Press `⌃⌘L` on macOS or `Ctrl+Shift+L` on Linux to send the active note's relative path without pressing Enter.
- **Send selection**: Press `⇧⌃⌘L` on macOS or `Ctrl+Shift+K` on Linux to paste the selected text using bracketed paste without pressing Enter.

## CLI reference

The `hortus` CLI ships on macOS and Linux desktop builds. On macOS, `Hortus.app` bundles `Contents/Helpers/hortus` (symlinkable to `~/.local/bin/hortus` from **Settings → Agent**). Linux packages ship the companion `hortus` command. Query subcommands and `hortus mcp` stay offline, read-only, and print structured JSON (except `guide` and `--version`), while `hortus tui` launches the interactive terminal workspace:

| Command | Purpose |
| --- | --- |
| `hortus --version` (`-V`) | Print the CLI version string |
| `hortus tui [FILE_OR_DIR] [--mode read\|edit\|source] [--proto auto\|kitty\|ascii] [--lang en\|zh] [--keymap default\|vim] [--theme NAME]` | Launch the interactive terminal workspace for a folder or single file (in-place editing, inline diagrams and math, optional Vim mode, themes, and Agent panel) |
| `hortus guide` | Output the built-in or user-overridden `agent-guide.md` |
| `hortus mcp [--vault DIR]` | Start the read-only stdio MCP server |
| `hortus mermaid render <note.md\|diagram.mmd> [options] --out diagram.svg` | Render a diagram (`--block N`, `--width 700`, `--theme light\|dark`, `--collapse id,id`, `--metrics metrics.json`, `--scene scene.json`) |
| `hortus mermaid check <note.md\|diagram.mmd> [--block N]` | Validate Mermaid syntax in a note or diagram file |
| `hortus search <query> [--vault DIR] [--limit N]` | Search folder text (default limit `50`) |
| `hortus backlinks <note> [--vault DIR]` | List notes linking to `<note>` |
| `hortus links <note> [--vault DIR]` | List outgoing links from `<note>` with resolution |
| `hortus tags [tag] [--vault DIR]` | List all tags, or notes carrying a given tag |
| `hortus outline <note> [--vault DIR]` | Return the heading outline of `<note>` |
| `hortus orphans [--vault DIR]` | List notes with no incoming links |
| `hortus broken-links [--vault DIR]` | List links targeting missing or ambiguous notes |

## MCP server

Connect any MCP-compatible client over stdio:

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

`hortus mcp` performs zero disk writes and zero network requests, and supports protocol versions `2024-11-05`, `2025-03-26`, and `2025-06-18`.

| Name | Kind | Description |
| --- | --- | --- |
| `hortus_search` | Tool | Search the folder for a phrase (`query`, optional `limit`) |
| `hortus_backlinks` | Tool | List every note linking to `note` |
| `hortus_links` | Tool | List outgoing links in `note` with resolution status |
| `hortus_tags` | Tool | List folder tags, or notes carrying optional `tag` |
| `hortus_outline` | Tool | Return the heading outline for `note` |
| `hortus_orphans` | Tool | List notes with no incoming links |
| `hortus_broken_links` | Tool | List links whose target is missing or ambiguous |
| `hortus_mermaid_check` | Tool | Validate Mermaid blocks in `note` (optional 1-based `block`) |
| `hortus_guide` | Tool | Return the built-in or user-overridden Agent guide |
| `hortus://guide` | Resource | Markdown resource exposing the effective Agent guide |
