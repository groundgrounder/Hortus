<p align="center">
  <a href="https://groundgrounder.github.io/Hortus/"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.svg"><img src="docs/images/hero-light.svg" alt="Hortus · Native Markdown workspace for macOS, Linux, Android, and Terminal · Visit Website" width="100%"></picture></a>
</p>
<p align="right"><sub><a href="README.zh-CN.md">简体中文</a></sub></p>

Hortus is an offline native Markdown app with four native frontends for **macOS 26.0+** (AppKit + SwiftUI), **Linux** (GTK4 + libadwaita), **Android** (Jetpack Compose), and **Terminal** (`hortus tui` via `ratatui` on macOS and Linux), reading and writing local Markdown folders directly with standalone single-file windows on desktop and terminal. One Rust core drives all four clients without a WebView, laying out 22 Mermaid diagram types in readable columns at body text size and running native Agent sessions backed by full-folder snapshots.

## Install

Download `v1.7.1` packages and native SHA-256 digests from [GitHub Releases](https://github.com/groundgrounder/Hortus/releases/latest):

| Platform | Requirements | Packages (`v1.7.1`) |
| --- | --- | --- |
| **[macOS](#macos)** | macOS 26.0+, Apple Silicon | [`Hortus-1.7.1-arm64.dmg`][dl-mac-dmg] · [`hortus-cli-1.7.1-arm64.tar.gz`][dl-mac-cli] |
| **[Linux](#linux)** | `x86_64`, GTK4 ≥ 4.16, libadwaita ≥ 1.6, VTE4 ≥ 0.76 | [`hortus-linux_1.7.1_amd64.deb`][dl-linux-deb] · [`hortus-linux-1.7.1-1.x86_64.rpm`][dl-linux-rpm] · [`hortus-linux-1.7.1-x86_64-linux.tar.gz`][dl-linux-tar] · [`hortus-cli-1.7.1-x86_64-linux.tar.gz`][dl-linux-cli] |
| **[Android](#android)** | Android 10+ (API 29+), `arm64-v8a` | [`Hortus-1.7.1-android-arm64.apk`][dl-android] |

[dl-mac-dmg]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.1/Hortus-1.7.1-arm64.dmg
[dl-mac-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.1/hortus-cli-1.7.1-arm64.tar.gz
[dl-linux-deb]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.1/hortus-linux_1.7.1_amd64.deb
[dl-linux-rpm]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.1/hortus-linux-1.7.1-1.x86_64.rpm
[dl-linux-tar]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.1/hortus-linux-1.7.1-x86_64-linux.tar.gz
[dl-linux-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.1/hortus-cli-1.7.1-x86_64-linux.tar.gz
[dl-android]: https://github.com/groundgrounder/Hortus/releases/download/v1.7.1/Hortus-1.7.1-android-arm64.apk

### macOS

The DMG is signed ad hoc. Move `Hortus.app` into Applications, then approve the first launch:

- **System Settings**: after the blocked attempt, click **Done**, open **System Settings → Privacy & Security**, and click **Open Anyway**.
- **Terminal**:

```sh
xattr -dr com.apple.quarantine /Applications/Hortus.app
open /Applications/Hortus.app
```

### Linux

Supports Debian 13+, Ubuntu 25.04+, Fedora 42+, and NixOS. Nix users can run or install directly:

```sh
nix run github:groundgrounder/Hortus
nix profile add github:groundgrounder/Hortus
```

### Android

Install the signed APK and grant folder access to open a local synced folder. Notes work fully offline; the `INTERNET` permission is used only for user-configured API Agent endpoints, with no telemetry or background networking.

## Workspace

<table>
  <tr>
    <td align="center" width="50%">
      <picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-reading-dark.png"><img alt="Hortus macOS native workspace showing file tree, rich Markdown reading view with callouts, tables, code, and LaTeX math, and document outline" src="docs/images/workspace-reading-light.png" width="100%"></picture>
      <br><sub>macOS workspace (AppKit + SwiftUI)</sub>
    </td>
    <td align="center" width="50%">
      <picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-linux-dark.png"><img alt="Hortus Linux GTK4 workspace with Live Preview editing, side-by-side split panes, a native Mermaid mindmap, and vertically split Outline and Backlinks panels" src="docs/images/workspace-linux-light.png" width="100%"></picture>
      <br><sub>Linux workspace (GTK4 + libadwaita)</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-android-dark.png"><img alt="Hortus Android native workspace showing a tablet three-column layout with Live Preview editing, Outline, and Backlinks beside a phone reading view with a native Mermaid mindmap and callout" src="docs/images/workspace-android-light.png" width="100%"></picture>
      <br><sub>Android tablet three-column split beside a phone (Jetpack Compose)</sub>
    </td>
    <td align="center" width="50%">
      <picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-standalone-dark.png"><img alt="Hortus macOS standalone single-file editing window showing Live Preview, a table, and a smooth-spline Mermaid flowchart" src="docs/images/workspace-standalone-light.png" width="100%"></picture>
      <br><sub>macOS standalone single-file window</sub>
    </td>
  </tr>
</table>

- **Reading view**: Notes open in a centered column with callouts, aligned tables, highlighted code, local images, and RaTeX math. Double-click or press `⌘E` / `Ctrl+E` for in-place Live Preview, and external edits refresh without losing scroll position.
- **Dynamic splits**: On macOS, Linux, and Android tablets, sidebars split vertically into tool groups, while the note area splits into panes with independent tab strips and drag-and-drop tab transfer.
- **Standalone windows**: On desktop, Markdown, Mermaid (`.mmd`), and 7 companion plain-text formats open directly in editing view without a sidebar, and **Open Containing Folder** enters the full workspace.
- **Link navigation**: `[[wikilinks]]`, `![[embeds]]`, backlinks, `#tags`, outline, Quick Open (`⌘P` / `Ctrl+P`), and full-text search connect notes, while source anchors such as `#L42` jump straight to the target line.

## Terminal workspace

Shipped inside the bundled `hortus` CLI on macOS and Linux, `hortus tui` brings the shared Rust core into a frameless three-column terminal workspace (`Files` / `Search` / `Tags`, note stream, and `Outline` / `Backlinks` / `Changes` / `Agent`):

```sh
hortus tui /path/to/notes
hortus tui path/to/note.md
hortus tui /path/to/notes --keymap vim --theme tokyonight_night
```

- **In-place editing**: Switch between `Read`, `Edit`, and `Source` modes (`Ctrl+E` / `Ctrl+/`) with interactive tables, highlighted code blocks, `[[wikilink]]` navigation, and single-file editing.
- **Inline visuals**: Renders 22 Mermaid diagram types and RaTeX math inline via Kitty Unicode placeholders (`U+10EEEE`) with full-screen zoom/pan, OSC 66 scaled headings where supported, and plain-text fallback over SSH or legacy terminals.
- **Optional Vim mode**: Enable `[tui].keymap = "vim"` (or `--keymap vim`) to unify reading and editing into `Normal`, `Insert`, and `Visual` states with on-demand source drawers, transaction-level undo/redo, and `Ctrl+G` external editor handoff.
- **Terminal themes**: Choose from 5 dark and light theme families (`Catppuccin`, `Tokyo Night`, `Gruvbox`, `Kanagawa`, `Rosé Pine`), terminal 16-color inheritance (`ansi`), or `~/.config/hortus/themes/custom.toml`; open **Settings** (`Ctrl+,` or `F2`) for English/Chinese switching and graphics protocol toggles.
- **Agent panel**: Run the shared direct API Agent (OpenAI-compatible and Anthropic, 7 provider presets, 13 folder-scoped tools) or 13 local ACP / Codex CLI presets with approval prompts and full-folder snapshot restore in **Changes**.

## Mermaid diagrams

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/mermaid-comparison-dark.png">
    <img alt="The same 81-node Mermaid tree at 700 px: Mermaid default layout beside Hortus readable columns" src="docs/images/mermaid-comparison-light.png" width="860">
  </picture>
  <br>
  <sub>The same 81-node Mermaid tree at 700 px: Mermaid default layout (left) beside Hortus native Rust columns (right)</sub>
</p>

Hortus lays out 22 Mermaid diagram types in Rust so every client and the CLI produce identical geometry. Large mindmaps and tree-shaped flowcharts wrap into columns at body text size instead of shrinking down, while flowcharts and state diagrams use smooth splines and borderless halo edge labels.

- Click `[[wikilinks]]` inside diagram nodes to follow notes, or `⌘-click` (`Ctrl-click` on Linux) to jump to the source line.
- Focus Mode (`⇧⌘D` / `Ctrl+Shift+D`) adds 25%–400% vector zoom, panning, a minimap, and node search. Any laid-out diagram exports to **SVG**, **2× PNG**, or **vector PDF**.

See [Mermaid diagrams](docs/mermaid.md) for the full 22-type list, layout rules, and native flowchart preview.

## Agent workflows

- **Agent panel**: macOS, Linux, and Android include a built-in direct API Agent with OpenAI-compatible and Anthropic protocols and 13 folder-scoped tools, and macOS and Linux also run locally installed CLIs from 13 built-in presets over ACP or Codex. Replies stream as native Markdown, highlighted code, LaTeX math, and Mermaid diagrams with approval prompts.
- **Snapshot restore**: Before the first Agent message, Hortus creates a full-folder snapshot in app data. The **Changes** panel shows line-level changes and restores them by block, file, or session.
- **Local tooling**: On macOS and Linux, the built-in terminal opens at the folder root with the bundled `hortus` CLI on `PATH`. Query subcommands and stdio `hortus mcp` stay offline and read-only, while `hortus tui` launches the interactive terminal workspace.

See [Agent workflows](docs/agent.md) for the native panel, CLI subcommands, MCP configuration, and all 9 read-only tools.

## Documentation

- [Mermaid diagrams](docs/mermaid.md) — 22 diagram types, spline routing, Focus Mode, and export formats.
- [Agent workflows](docs/agent.md) — Native Agent panel, snapshot restore, `hortus` CLI, and MCP tools.
- [Architecture](docs/architecture.md) — Shared Rust core, native clients, and CI overview.

## License

Hortus (`crates/`, `apps/`, `tools/`) is licensed under GNU AGPL-3.0-only ([LICENSE](LICENSE)); contributions follow AGPL-3.0-only without a CLA. Sample notes in `fixtures/vault-sample/` and the [demo folder](fixtures/demo-vault/LICENSE.txt) use CC0. Third-party notices and KaTeX font licenses (SIL OFL 1.1) ship inside each app's `ThirdPartyNotices.txt`.
