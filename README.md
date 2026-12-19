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
  <img alt="The same 81-node Mermaid tree at 700 px: Mermaid default layout beside Hortus readable columns" src="docs/images/mermaid-comparison.png" width="860">
  <br>
  <sub>The same 81-node Mermaid tree at 700 px: Mermaid default layout (left) beside Hortus native Rust columns (right)</sub>
</p>

Hortus is an offline Markdown app for **macOS 26.0+**, **Linux (GTK4)**, and **Android**. The three apps share one Rust core for reading, editing, and 22 Mermaid diagram types without a WebView. On macOS and Linux, open Markdown or Obsidian folders (ignoring `.obsidian`) or edit single files. Desktop workspaces include a native Agent panel for ACP and Codex, a built-in terminal, and a folder snapshot before the first Agent message.

## Comparison

Typical web or Electron note apps bundle a browser engine, shrink large Mermaid diagrams, and leave Agent workflows to external terminals and manual Git commits. Hortus combines folder workspaces, single-file editing, diagram layout, and native Agent conversations in one app.

| Dimension | Typical web or Electron note app | Hortus |
| --- | --- | --- |
| Opening model | Usually requires opening a full folder workspace first | Folder Mode and single-file editing coexist: open a folder for the full workspace, or open individual files directly from the system |
| Editing model | Plain editor or browser preview | Folder Mode opens in reading view with read-only Source Mode (`⌘/` / `Ctrl+/`) and in-place Live Preview editing. Single files open directly in editing view |
| Large Mermaid diagrams | Shrunk down or scrolled sideways | 22 native Mermaid diagram types laid out in Rust; large trees wrap into columns at body text size |
| Agent workflows | External terminal or plugin | Native Agent panel for ACP and Codex, built-in terminal, bundled `hortus` CLI, and read-only MCP |
| Change recovery | Manual Git commits | Folder snapshot before the first Agent message. Restore by block, file, or session after digest verification |
| Runtime model | Bundled browser engine | Platform UI frameworks over one Rust core, without a WebView |
| Folder boundary | Mixed with app state | Opens existing Obsidian folders directly (ignoring `.obsidian`); settings live in `~/.config/hortus` |

## Workspace

Hortus combines reading, Live Preview editing, and local knowledge graph navigation inside a single tab while keeping your scroll position steady across mode switches.

### Reading

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-reading-dark.png">
    <img alt="Hortus macOS reading view showing semantic callouts, an aligned table, a syntax-highlighted code block, LaTeX math, and companion plain-text files" src="docs/images/workspace-reading-light.png" width="820">
  </picture>
  <br>
  <sub>Native macOS reading view (AppKit + SwiftUI)</sub>
</p>

When you open a note, Hortus displays it in a centered column by default, hiding Markdown syntax and comments (`<!-- … -->`, `%% … %%`).

- Headings, lists, task checkboxes, blockquotes, callouts, footnotes, code blocks, aligned tables, local images, and compact YAML frontmatter strips render directly.
- Inline (`$…$`) and display (`$$…$$`) LaTeX formulas typeset through RaTeX with bundled KaTeX fonts; copying restores the original `$` or `$$` source, and syntax errors show their cause in place.
- When an external program updates an open note on disk, reading view refreshes automatically and preserves the current scroll position.

- On macOS and Linux, click `</>` or press `⌘/` / `Ctrl+/` to view syntax-highlighted source in read-only mode. Double-click the source to edit at that position without shifting the page.

### Editing

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-editing-linux-dark.png">
    <img alt="Hortus Linux GTK4 Live Preview editing view expanding Markdown syntax at the active line while keeping block elements rendered in place" src="docs/images/workspace-editing-linux-light.png" width="820">
  </picture>
  <br>
  <sub>Native Linux Live Preview editing (GTK4 + libadwaita)</sub>
</p>

On macOS and Linux, double-click anywhere in reading view or press `⌘E` (`Ctrl+E` on Linux) to switch into Live Preview editing without shifting the scroll position.

- Editing shares the same typography as reading: the active line expands its Markdown source while formulas, images, Mermaid cards, and embeds remain rendered in place, and YAML frontmatter collapses to a single line.
- Click or double-click code blocks and table cells to edit them in place; code blocks provide live syntax highlighting and tables offer in-cell editing. While editing, press `⌘/` on macOS or `Ctrl+/` on Linux to toggle between Live Preview and Source Mode.
- In Live Preview and Source Mode, press `⌥⌘B` on macOS or `Ctrl+Alt+B` on Linux to show or hide the bottom format toolbar in folder and single-file windows. Its 25 actions in 5 groups support single-step undo and inline formatting in table cells. Narrow windows use an overflow menu. Actions disable in protected regions and during input method composition. Use `⌘B` / `⌘I` on macOS or `Ctrl+B` / `Ctrl+I` on Linux for bold and italic.
- In **Settings**, choose **Body Font**, **Code Font**, and **Terminal Font** independently. The searchable pickers provide live previews and verify that Code Font and Terminal Font selections are monospace. Changes apply immediately across all open windows. Switching between reading and editing keeps the scroll position steady, and font settings leave Mermaid and KaTeX unchanged.
- macOS and Linux open and edit 7 companion plain-text formats inside the folder (`.txt`, `.yaml`, `.yml`, `.toml`, `.json`, `.csv`, `.tsv`) in monospace, with syntax highlighting for YAML, TOML, and JSON. Quick Open and full-text search index these files, while the knowledge graph excludes them.
- Editing supports `[[` wikilink completion and list continuation; renaming a note or folder automatically updates links across the folder.
- Saving uses atomic file replacement while preserving permissions; the Settings window syncs two-way with `~/.config/hortus/config.toml` without stripping manual comments.

### Single file

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-standalone-dark.png">
    <img alt="Hortus macOS standalone single-file editing window without sidebars or tab bar, rendering Live Preview and a native Mermaid flowchart" src="docs/images/workspace-standalone-light.png" width="820">
  </picture>
  <br>
  <sub>macOS standalone single-file window (no sidebar or tab bar, opening directly in editing view)</sub>
</p>

On macOS and Linux, Hortus opens and edits individual files outside Folder Mode without interfering with folder workspaces.

- **Entry points**: both desktops register system file associations for Markdown (`.md`, `.markdown`, `.mkd`, `.mdown`, `.mkdn`), Mermaid (`.mmd`), and 7 plain-text formats (`.txt`, `.yaml`, `.yml`, `.toml`, `.json`, `.csv`, `.tsv`, up to 4 MB). Open files from Finder, Linux file managers, `hortus-gtk <path>`, or **Open File…** (`⇧⌘O` on macOS), including hidden directories (such as `~/.config/`) and symbolic links.
- **Standalone window**: each file opens in its own window without a sidebar, tab bar, or terminal, starting directly in editing view (Live Preview for Markdown, direct monospace editing for plain text) while keeping `⌘E` / `Ctrl+E` for reading view and `⌘/` / `Ctrl+/` for Source Mode. In-place code block and table editing, Find and Replace, Mermaid Focus Mode, and an optional single-document Outline panel (collapsed by default for Markdown and hidden for other formats) all remain available.
- **Folder routing**: when an opened file belongs to an already open folder window's visible tree, Hortus activates that folder window and opens the file in a tab instead. Clicking **Open Containing Folder** saves changes and opens the directory in Folder Mode.
- **File saving**: external watching tracks only the active file without scanning the parent directory, and relative local images resolve directly. Saving uses isolated drafts and same-volume or cross-volume atomic replacement (preserving BOM, CRLF, permissions, and symlink targets) without altering saved Folder Mode sessions or layouts.

### Knowledge graph

Click `[[wikilinks]]` (including heading anchors) in reading view to jump to the target, or click `#tags` to filter notes.

- **Embeds**: writing `![[Note]]`, `![[Note#Heading]]`, `![[Note|Alias]]`, or standalone `![[diagram.mmd]]` renders an inline native embedded card preserving Markdown formatting, LaTeX math, local images, Mermaid interaction, and nested links, with automatic cycle detection capped at 3 levels.
- **Backlinks**: lists every incoming reference to the current note, including body links, embeds, and Mermaid node links.
- **Tags**: filters hierarchical `#tags` across the folder.
- **Outline**: highlights the active heading while scrolling.
- **Quick Open**: press `⌘P` (`Ctrl+P` on Linux) to locate and open files by title or path.
- **Search**: press `⇧⌘F` (`Ctrl+Shift+F` on Linux) for live full-text lookup across the folder.

## Mermaid diagrams

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/flowchart-dark.png">
    <img alt="Hortus native Mermaid flowchart rendering with nested subgraphs, orthogonal routing, and Mermaid v11 node shapes" src="docs/images/flowchart-light.png" width="760">
  </picture>
  <br>
  <sub>Native Rust layout: nested subgraphs, orthogonal routing, and Mermaid v11 node shapes</sub>
</p>

Hortus includes a Rust Mermaid layout engine supporting 22 native diagram types with identical layouts across all three apps and the CLI:

- **Core**: `mindmap`, `flowchart`, `sequenceDiagram`, `stateDiagram`, `classDiagram`, `erDiagram`.
- **Data**: `pie`, `quadrantChart`, `xychart-beta`, `radar-beta`, `sankey-beta`, `treemap-beta`, `packet-beta`.
- **Planning**: `timeline`, `gantt`, `gitGraph`, `journey`, `kanban`.
- **System**: `block-beta`, `requirementDiagram`, `architecture-beta`, and the C4 family (`C4Context`, `C4Container`, `C4Component`, `C4Dynamic`, `C4Deployment`).

All 8 edge-based diagram types share one orthogonal routing and edge label placement engine. For mindmaps and tree-shaped flowcharts, the engine wraps branches into columns at body text size and remembers folded branches. Flowcharts support up to 8 levels of nested `subgraph` blocks, links across container boundaries, and Mermaid v11 `@{ shape, label }` node shapes. All 22 types accept YAML frontmatter (`title` and `config`). Unsupported types such as `zenuml` remain visible as source.

- Click `[[wikilinks]]` in diagram nodes to follow them, or `⌘-click` to locate the source.
- Focus Mode (`⇧⌘D` on macOS, `Ctrl+Shift+D` on Linux) provides 25%–400% vector zoom, panning, a minimap, and node search; its floating top bar hides automatically after inactivity on macOS and Linux.
- Any laid-out diagram exports directly to **SVG**, **2× PNG**, or **vector PDF**.

## AI Agent workflows

### Native Agent panel

Press `⌘⇧A` on macOS or `Ctrl+Shift+A` on Linux to open the panel in the right sidebar. Hortus launches a locally installed CLI over standard ACP (`agy`, `omp`, or another compatible CLI) or Codex (`codex app-server`).

- Replies stream as native Markdown, highlighted code, LaTeX math, and Mermaid diagrams. Expand thinking and tool traces as needed, respond to permission requests, and switch models or reasoning effort when the CLI supports it.
- Attach the active note or selection as context. Copy a reply or insert it at the cursor with single-step undo. Press `Esc` to stop the current turn. Hortus asks for confirmation before closing a window or quitting while a turn or terminal command is running.
- Before sending the first message, Hortus snapshots the folder and automatically connects the read-only `hortus` MCP server. Session transcripts are stored in the local app data directory with `0600` permissions. Reopen a session to continue it with its existing snapshot.

### Terminal

Press `` ⌃` `` on macOS or `Ctrl+J` on Linux to open the built-in terminal in the right sidebar at the folder root. Hortus sets `HORTUS_VAULT` and adds the bundled `hortus` binary to `PATH`.

- Send the active note's relative path to the terminal (`⌃⌘L` on macOS, `Ctrl+Shift+L` on Linux) or send the selection via bracketed paste (`⇧⌃⌘L` on macOS, `Ctrl+Shift+K` on Linux) without pressing Enter automatically.

### Snapshot restore

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/changes-review-dark.png">
    <img alt="Hortus Linux GTK4 Changes panel showing line-level diff alongside restore controls" src="docs/images/changes-review-light.png" width="820">
  </picture>
  <br>
  <sub>Linux GTK4 Changes panel: inspect line-level diffs beside the note and restore individually</sub>
</p>

Before the first Agent message, Hortus snapshots the entire folder in the app data directory. It uses APFS or reflink copy-on-write where supported, preserves attachment permissions, skips `.git`, and never follows symlinks.

- If the snapshot fails, Hortus blocks the first message.
- External edits refresh open notes in place; the **Changes** panel displays line-level additions, removals, and renames, allowing you to restore by block, single file, or full session after digest verification.

### CLI

The macOS app bundles `Contents/Helpers/hortus` inside `Hortus.app` (symlinkable to `~/.local/bin/hortus` from **Settings → Agent**), and Linux desktop packages bundle the companion `hortus` CLI alongside the app; standalone archives are also published in GitHub Releases.

The `hortus` CLI outputs structured JSON offline via `search`, `backlinks`, `links`, `tags`, `outline`, `orphans`, `broken-links`, `mermaid check`, `mermaid render`, and `guide`.

### MCP

Connect any MCP-compatible Agent over stdio:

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

`hortus mcp` exposes 9 read-only tools (`hortus_search`, `hortus_backlinks`, `hortus_links`, `hortus_tags`, `hortus_outline`, `hortus_orphans`, `hortus_broken_links`, `hortus_mermaid_check`, `hortus_guide`) plus the `hortus://guide` resource, with zero disk writes and zero network calls.

## Platforms

All three native apps share one Rust core and the same 22 Mermaid diagram types without a WebView.

- **macOS**: AppKit and SwiftUI provide a symmetric 36 pt Liquid Glass top bar, a glass tab strip that narrows as tabs open, and sidebars that collapse when dragged inward past their minimum width. Folder windows have no bottom panel. Hortus supports multiple folder windows, single-file editing, Finder file associations, and English and Simplified Chinese interfaces.
- **Linux**: GTK4, libadwaita, and VTE4 provide the native Agent panel, single-icon sidebar controls, folder workspaces, single-file editing, desktop file associations, single-instance routing, independent Body, Code, and Terminal font pickers, Portal file dialogs, and `fcitx5` input.
- **Android**: uses Jetpack Compose to open local synced folders for reading, editing, embeds, and knowledge graph browsing, requesting no `INTERNET` permission.

## Performance

Measured on the original [CC0 demo folder](fixtures/demo-vault/README.md); each value is the median of 5 runs, with sizes and memory reported in decimal `MB` (`1 MB = 1,000,000 bytes`).

**macOS 1.0.0** (Apple M3 MacBook Air, macOS 27.2.1, measured via `tools/compare-obsidian.py`):

| Metric | Hortus 1.0.0 (macOS) |
| --- | --- |
| Installed size (`du`, including bundled `hortus` CLI) | 23.2 MB |
| Warm launch to note title | ~0.9 s (888 ms) |
| Memory with 81-node demo diagram open | ~144 MB |
| Processes | 1 native process |

**Linux 1.2.0** (`x86_64` NixOS production binaries, measured via `tools/check-linux-release.py`):

| Metric | Hortus 1.2.0 (Linux `x86_64`) |
| --- | --- |
| Binary footprint (ELF) | 25.2 MB (`hortus-gtk` 19.1 MB + `hortus` CLI 6.1 MB) |
| Cold launch median | 204.6 ms |
| Memory RSS with demo folder open | 300.6 MB |
| 15 s idle CPU delta | 0.0% |
| Processes | 1 native process |
| Network sockets | 0 |

## Install

All `v1.5.1` packages and native SHA-256 digests are published on [GitHub Releases](https://github.com/groundgrounder/Hortus/releases/latest):

| Platform | Requirements | Packages (`v1.5.1`) |
| --- | --- | --- |
| **macOS** | macOS 26.0+, Apple Silicon | [`Hortus-1.5.1-arm64.dmg`][dl-mac-dmg] · [`hortus-cli-1.5.1-arm64.tar.gz`][dl-mac-cli] |
| **Linux** | `x86_64`, GTK4 ≥ 4.16, libadwaita ≥ 1.6, VTE4 ≥ 0.76 | [`hortus-linux_1.5.1_amd64.deb`][dl-linux-deb] · [`hortus-linux-1.5.1-1.x86_64.rpm`][dl-linux-rpm] · [`hortus-linux-1.5.1-x86_64-linux.tar.gz`][dl-linux-tar] · [`hortus-cli-1.5.1-x86_64-linux.tar.gz`][dl-linux-cli] |
| **Android** | Android 10+ (API 29+), `arm64-v8a` | [`Hortus-1.5.1-android-arm64.apk`][dl-android] |

[dl-mac-dmg]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.1/Hortus-1.5.1-arm64.dmg
[dl-mac-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.1/hortus-cli-1.5.1-arm64.tar.gz
[dl-linux-deb]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.1/hortus-linux_1.5.1_amd64.deb
[dl-linux-rpm]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.1/hortus-linux-1.5.1-1.x86_64.rpm
[dl-linux-tar]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.1/hortus-linux-1.5.1-x86_64-linux.tar.gz
[dl-linux-cli]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.1/hortus-cli-1.5.1-x86_64-linux.tar.gz
[dl-android]: https://github.com/groundgrounder/Hortus/releases/download/v1.5.1/Hortus-1.5.1-android-arm64.apk

### macOS

The DMG is signed ad hoc. Place Hortus in Applications, then approve the first launch using either option:

- **System Settings**: after the blocked attempt, click **Done**, open **System Settings → Privacy & Security**, and click **Open Anyway**.
- **Terminal**:

```sh
xattr -dr com.apple.quarantine /Applications/Hortus.app
open /Applications/Hortus.app
```

When a terminal session opens protected folders such as Documents, macOS prompts for folder access; after an update, re-approve in **Privacy & Security → Files & Folders** if needed.

### Linux

Supports Debian 13+, Ubuntu 25.04+, Fedora 42+, and NixOS. Nix users can run or install directly:

```sh
# Try without installing
nix run github:groundgrounder/Hortus

# Install into user profile
nix profile add github:groundgrounder/Hortus
```

### Android

Install the signed APK and grant folder access to open a local synced folder. The APK requests no `INTERNET` permission.

## Architecture

One Rust workspace (`crates/`) handles directory watching, file management, Markdown parsing, embeds, link and tag indexing, layout for 22 Mermaid diagram types, RaTeX math, full-text search, session snapshots, configuration, and offline CLI and MCP queries. The desktop Agent panel uses the shared Rust runtime for ACP and Codex. Three native apps (`apps/macos/`, `apps/linux/`, `apps/android/`) draw directly with platform frameworks without a WebView. Hortus generated the diagram below with `hortus mermaid render`.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/architecture-dark.png">
    <img alt="One shared Rust core feeds three native Hortus apps" src="docs/images/architecture-light.png" width="700">
  </picture>
</p>

<details>
<summary>Mermaid source</summary>

```mermaid
flowchart TD
  app[Hortus]
  core[Rust core]
  clients[Native apps]
  app --> core
  app --> clients
  vault[Folder: scan, watch, file ops, atomic save]
  doc[Documents: Markdown semantics, embeds]
  links[Links: wikilinks, backlinks, tags, rename]
  diagram[Diagrams: 22 Mermaid types, links, SVG/PNG/PDF]
  math[Math: native LaTeX via RaTeX]
  search[Search, Quick Open]
  history[History: snapshots, diff, restore]
  cli[CLI / MCP: offline read-only JSON]
  config[Settings, agent profiles, guide]
  core --> vault
  core --> doc
  core --> links
  core --> diagram
  core --> math
  core --> search
  core --> history
  core --> cli
  core --> config
  mac[macOS: AppKit, SwiftUI, TextKit 2, SwiftTerm]
  linux[Linux: GTK4, libadwaita, VTE4, Cairo/Pango]
  android[Android: Jetpack Compose, Canvas, UniFFI]
  clients --> mac
  clients --> linux
  clients --> android
```

</details>

<details>
<summary>CI checks</summary>

CI runs on pull requests, pushes to `main`, and manual dispatches. Ubuntu runs Rust formatting, Clippy, workspace tests, math-check tests, and cross-platform copy checks; macOS builds with warnings treated as errors, runs Swift tests, and checks the public tree.

`.github/workflows/linux-packages.yml` builds `.deb`, `.rpm`, and `.tar.gz` packages inside `debian:trixie` (Debian 13) and `fedora:43` containers, running package installation smoke checks before uploading Artifacts.

</details>

## License

- The repository (`crates/`, `apps/`, `tools/`) is licensed under GNU AGPL-3.0-only; see [LICENSE](LICENSE).
- Sample notes in `fixtures/vault-sample/` keep their CC0 notices; the original [demo folder](fixtures/demo-vault/LICENSE.txt) is CC0.
- Third-party open-source licenses and KaTeX fonts (SIL OFL 1.1) are listed in each app's `ThirdPartyNotices.txt`.

Contributions are accepted under AGPL-3.0-only; no CLA is required.
