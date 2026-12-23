<div align="center">

<img src="docs/images/hortus-icon.svg" alt="Hortus" width="76" height="76">

<h1>Hortus</h1>

<p>Offline cross-platform native Markdown app · One Rust core · No WebView</p>

<p>
  <strong><a href="https://groundgrounder.github.io/Hortus/">Website</a></strong>
  &nbsp;·&nbsp;
  <strong><a href="README.zh-CN.md">简体中文</a></strong>
  &nbsp;·&nbsp;
  <a href="https://github.com/groundgrounder/Hortus/releases">GitHub Releases</a>
  &nbsp;·&nbsp;
  <a href="#performance">Performance</a>
  &nbsp;·&nbsp;
  AGPL-3.0-only
</p>

<p>
  <a href="#macos"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/btn-macos-dark.svg"><img alt="Download for macOS (Apple Silicon · DMG)" src="docs/images/btn-macos-light.svg" width="176" height="54"></picture></a>
  &nbsp;
  <a href="#linux"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/btn-linux-dark.svg"><img alt="Download for Linux (DEB · RPM · Nix)" src="docs/images/btn-linux-light.svg" width="176" height="54"></picture></a>
  &nbsp;
  <a href="#android"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/btn-android-dark.svg"><img alt="Download for Android (ARM64 · APK)" src="docs/images/btn-android-light.svg" width="176" height="54"></picture></a>
</p>

</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-reading-dark.png">
    <img alt="Hortus 1.5.2 macOS native workspace showing file tree, rich Markdown reading view with callouts, tables, code, and LaTeX math, and document outline" src="docs/images/workspace-reading-light.png" width="860">
  </picture>
  <br>
  <sub>Hortus 1.5.2 macOS workspace (AppKit + SwiftUI Liquid Glass)</sub>
</p>

Hortus is an offline Markdown app for **macOS 26.0+**, **Linux (GTK4)**, and **Android**. All three clients share one Rust core for reading, editing, and 22 native Mermaid diagram types without a WebView. Desktop workspaces combine folder editing, single-file windows, readable large diagrams, and a native Agent panel backed by full-folder snapshots.

## Workspace

- **Reading view**: Opens notes in a centered column with headings, callouts, aligned tables, highlighted code blocks, local images, YAML frontmatter strips, and RaTeX math (`$…$`, `$$…$$`). Double-click or press `⌘E` / `Ctrl+E` for in-place Live Preview, press `⌘/` / `Ctrl+/` for read-only Source Mode, and external edits refresh automatically without losing scroll position.
- **Dynamic splits**: On macOS and Linux, both sidebars split vertically into tool groups that preserve running terminal sessions across moves. The note area splits horizontally into multiple panes with independent tab strips, drag-and-drop tab transfer, and a single window-level Source Mode and Reading/Editing toggle that follows focus.
- **Standalone windows**: Opens individual Markdown (`.md`, `.markdown`, `.mkd`, `.mdown`, `.mkdn`), Mermaid (`.mmd`), and 7 companion plain-text formats (`.txt`, `.yaml`, `.yml`, `.toml`, `.json`, `.csv`, `.tsv`) directly in editing view without a sidebar or tab bar. Files belonging to an open folder route straight to a tab there, and **Open Containing Folder** enters the full workspace.
- **Link navigation**: Supports `[[wikilinks]]`, `![[embeds]]`, backlinks, `#tags`, outline, Quick Open (`⌘P` / `Ctrl+P`), and full-text search (`⇧⌘F` / `Ctrl+Shift+F`). Source anchors such as `#L42` and `:42:10` jump straight to the target line inside Hortus, or open non-note source files in a configured external editor (VS Code, Cursor, Zed, Sublime Text, Xcode, or custom command).

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-standalone-dark.png">
    <img alt="Hortus 1.5.2 macOS standalone single-file editing window showing Live Preview, a table, and a smooth-spline Mermaid flowchart" src="docs/images/workspace-standalone-light.png" width="820">
  </picture>
  <br>
  <sub>macOS standalone single-file window with Live Preview and a native Mermaid flowchart</sub>
</p>

## Mermaid diagrams

<p align="center">
  <img alt="The same 81-node Mermaid tree at 700 px: Mermaid default layout beside Hortus readable columns" src="docs/images/mermaid-comparison.png" width="860">
  <br>
  <sub>The same 81-node Mermaid tree at 700 px: Mermaid default layout (left) beside Hortus native Rust columns (right)</sub>
</p>

Hortus lays out 22 Mermaid diagram types in Rust so every client and the CLI produce identical geometry. Large mindmaps and tree-shaped flowcharts wrap into columns at body text size instead of shrinking down, while flowcharts and state diagrams use smooth splines and borderless halo edge labels.

- Click `[[wikilinks]]` inside diagram nodes to follow notes, or `⌘-click` (`Ctrl-click` on Linux) to jump to the source line.
- Focus Mode (`⇧⌘D` / `Ctrl+Shift+D`) adds 25%–400% vector zoom, panning, a minimap, and node search. Any laid-out diagram exports to **SVG**, **2× PNG**, or **vector PDF**.

See [Mermaid diagrams](docs/mermaid.md) for the full 22-type list, layout rules, and native flowchart preview.

## Agent workflows

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/agent-panel-dark.png">
    <img alt="Hortus 1.5.2 macOS native Agent panel displaying streamed Markdown replies, tool trace, and model controls beside a note" src="docs/images/agent-panel-light.png" width="860">
  </picture>
  <br>
  <sub>Hortus 1.5.2 native Agent panel (synthetic demo session)</sub>
</p>

- **Agent panel**: Press `⌘⇧A` / `Ctrl+Shift+A` to run a locally installed CLI over ACP or Codex inside the right sidebar. Replies stream as native Markdown, highlighted code, LaTeX math, and Mermaid diagrams with approval prompts, model controls, context chips, and `0600` local transcripts.
- **Snapshot restore**: Before sending the first Agent message, Hortus creates a full-folder copy-on-write snapshot in app data (APFS or reflink where supported, skipping `.git` and symlinks). Review line-level changes in the **Changes** panel and restore by block, file, or session after digest verification.
- **Local tooling**: The built-in terminal (`` ⌃` `` / `Ctrl+J`) starts at the folder root with `HORTUS_VAULT` and the bundled `hortus` CLI on `PATH`. Both `hortus` CLI and stdio `hortus mcp` stay strictly offline and read-only.

See [Agent workflows](docs/agent.md) for CLI subcommands, MCP configuration, and all 9 read-only tools.

## Performance

Measured on the [CC0 demo folder](fixtures/demo-vault/README.md) (5-run medians, decimal `MB`). Method details live in [Architecture](docs/architecture.md).

| Metric | macOS (`1.0.0` baseline) | Linux `x86_64` (`1.2.0` baseline) |
| --- | --- | --- |
| Footprint | 23.2 MB (`du`, with CLI) | 25.2 MB (ELF, with CLI) |
| Launch time | ~0.9 s warm (888 ms) | 204.6 ms cold |
| Memory (demo open) | ~144 MB | 300.6 MB RSS |
| Processes | 1 native | 1 native |
| Network sockets | — | 0 |

## Install

Download `v1.5.2` packages and native SHA-256 digests from [GitHub Releases](https://github.com/groundgrounder/Hortus/releases/latest):

| Platform | Stack | Requirements | Packages (`v1.5.2`) |
| --- | --- | --- | --- |
| **macOS** | AppKit, SwiftUI, TextKit 2, SwiftTerm | macOS 26.0+, Apple Silicon | [`Hortus-1.5.2-arm64.dmg`][dl-mac-dmg] · [`hortus-cli-1.5.2-arm64.tar.gz`][dl-mac-cli] |
| **Linux** | GTK4, libadwaita, VTE4, Cairo/Pango | `x86_64`, GTK4 ≥ 4.16, libadwaita ≥ 1.6, VTE4 ≥ 0.76 | [`hortus-linux_1.5.2_amd64.deb`][dl-linux-deb] · [`hortus-linux-1.5.2-1.x86_64.rpm`][dl-linux-rpm] · [`hortus-linux-1.5.2-x86_64-linux.tar.gz`][dl-linux-tar] · [`hortus-cli-1.5.2-x86_64-linux.tar.gz`][dl-linux-cli] |
| **Android** | Jetpack Compose, Canvas, UniFFI | Android 10+ (API 29+), `arm64-v8a`, no `INTERNET` permission | [`Hortus-1.5.2-android-arm64.apk`][dl-android] |

[dl-mac-dmg]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.2/Hortus-1.5.2-arm64.dmg
[dl-mac-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.2/hortus-cli-1.5.2-arm64.tar.gz
[dl-linux-deb]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.2/hortus-linux_1.5.2_amd64.deb
[dl-linux-rpm]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.2/hortus-linux-1.5.2-1.x86_64.rpm
[dl-linux-tar]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.2/hortus-linux-1.5.2-x86_64-linux.tar.gz
[dl-linux-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.2/hortus-cli-1.5.2-x86_64-linux.tar.gz
[dl-android]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.2/Hortus-1.5.2-android-arm64.apk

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

Install the signed APK and grant folder access to open a local synced folder.

## Documentation

- [Mermaid diagrams](docs/mermaid.md) — 22 diagram types, spline routing, Focus Mode, and export formats.
- [Agent workflows](docs/agent.md) — Native Agent panel, snapshot restore, `hortus` CLI, and MCP tools.
- [Architecture](docs/architecture.md) — Shared Rust core, native clients, benchmark methodology, and CI overview.

## License

Hortus (`crates/`, `apps/`, `tools/`) is licensed under GNU AGPL-3.0-only ([LICENSE](LICENSE)); contributions follow AGPL-3.0-only without a CLA. Sample notes in `fixtures/vault-sample/` and the [demo folder](fixtures/demo-vault/LICENSE.txt) use CC0. Third-party notices and KaTeX font licenses (SIL OFL 1.1) ship inside each app's `ThirdPartyNotices.txt`.
