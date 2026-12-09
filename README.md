<h1>Hortus</h1>
<p><strong><a href="https://groundgrounder.github.io/Hortus/">Website</a></strong> · <strong><a href="README.zh-CN.md">简体中文</a></strong></p>

Hortus 1.2.1 is an offline, cross-platform Markdown app for **macOS 26.0+**, **Linux (GTK4)**, **Android**, and **iOS**, licensed under AGPL-3.0-only. All four apps share one Rust core without a WebView, combining reading, editing, 22 Mermaid diagram types, and built-in AI Agent terminal workflows.

![The same 81-node Mermaid tree at 700 px: Mermaid default layout beside Hortus readable columns](docs/images/mermaid-comparison.png)

[![Download from GitHub Releases](docs/images/download-macos.svg)](https://github.com/groundgrounder/Hortus/releases)

## Comparison

Typical web or Electron note apps bundle a browser engine, shrink large Mermaid diagrams until labels become hard to read, and leave AI Agent workflows to external terminals and manual Git commits. Hortus puts reading, editing, diagram layout, a built-in terminal, and session snapshots in one app backed by a single Rust core.

| Dimension | Typical web or Electron note app | Hortus |
| --- | --- | --- |
| Editing model | Plain editor or browser preview | Opens in a centered reading view; double-click or press `⌘E` / `Ctrl+E` for Live Preview, code block, and table editing, or `⌘/` / `Ctrl+/` for Source Mode |
| Large Mermaid diagrams | Shrunk down or scrolled sideways | 22 native Mermaid diagram types laid out in Rust; large trees wrap into columns at body text size |
| Agent workflows | External terminal or plugin | Built-in terminal at the folder root, multi-profile launch, bundled `hortus` CLI, and read-only MCP |
| Change recovery | Manual Git commits | Folder snapshot taken before launch; restore by block, file, or session after digest verification |
| Runtime model | Bundled browser engine | Platform UI frameworks over one Rust core, without a WebView |
| Folder boundary | Mixed with app state | Holds only user files; settings live in `~/.config/hortus` |

## Reading

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-reading-dark.png">
  <img alt="Hortus workspace showing callouts, an aligned table, a code block, and LaTeX math" src="docs/images/workspace-reading-light.png" width="800">
</picture>

When you open a note, Hortus displays it in a centered column by default, hiding Markdown syntax and comments (`<!-- … -->`, `%% … %%`).

- Headings, lists, task checkboxes, blockquotes, callouts, footnotes, code blocks, aligned tables, local images, and YAML frontmatter render directly.
- Inline (`$…$`) and display (`$$…$$`) LaTeX formulas typeset through RaTeX with bundled KaTeX fonts; copying restores the original `$` or `$$` source, and syntax errors show their cause in place.
- When an external program updates an open note on disk, reading view refreshes automatically and preserves the current scroll position.

## Editing

On macOS and Linux, double-click anywhere in reading view or press `⌘E` (`Ctrl+E` on Linux) to switch into Live Preview editing without shifting the scroll position.

- Editing shares the same typography as reading: the active line expands its Markdown source while formulas, images, Mermaid cards, and embeds remain rendered in place, and YAML frontmatter collapses to a single line.
- Click or double-click code blocks and table cells to edit them in place; code blocks provide live syntax highlighting and tables offer in-cell editing. While editing, press `⌘/` on macOS or `Ctrl+/` on Linux to toggle between Live Preview and Source Mode.
- macOS and Linux open and edit companion plain-text files inside the folder (`.txt`, `.yaml`, `.yml`, `.toml`, `.json`, `.csv`, `.tsv`) in monospace, with syntax highlighting for YAML, TOML, and JSON. Quick Open and full-text search index these files, while the knowledge graph excludes them.
- Editing supports `[[` wikilink completion and list continuation; renaming a note or folder automatically updates links across the folder.
- Saving uses atomic file replacement while preserving creation time and permissions; the Settings window syncs with `~/.config/hortus/config.toml` without stripping manual comments.

## Embeds

Writing `![[Note]]`, `![[Note#Heading]]`, `![[Note|Alias]]`, or standalone `![[diagram.mmd]]` renders an inline native embedded card in reading view.

- Embedded cards preserve Markdown formatting, LaTeX math, local images, Mermaid interaction, and nested links.
- Cycle detection runs automatically during expansion and caps nesting at 3 levels.

## Knowledge graph

Click `[[wikilinks]]` (including heading anchors) in reading view to jump to the target, or click `#tags` to filter notes.

- **Backlinks**: lists every incoming reference to the current note, including body links, embeds, and Mermaid node links.
- **Tags**: filters hierarchical `#tags` across the folder.
- **Outline**: highlights the active heading while scrolling.
- **Quick Open**: press `⌘P` (`Ctrl+P` on Linux) to locate and open files by title or path.
- **Search**: press `⇧⌘F` (`Ctrl+Shift+F` on Linux) for live full-text lookup across the folder.

## Mermaid diagrams

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/flowchart-dark.png">
  <img alt="Hortus native Mermaid flowchart rendering with orthogonal routing, diamond decisions, and edge labels" src="docs/images/flowchart-light.png" width="800">
</picture>

Hortus includes a Rust Mermaid layout engine supporting 22 native diagram types with identical layouts across all four apps and the CLI:

- **Core**: `mindmap`, `flowchart`, `sequenceDiagram`, `stateDiagram`, `classDiagram`, `erDiagram`.
- **Data**: `pie`, `quadrantChart`, `xychart-beta`, `radar-beta`, `sankey-beta`, `treemap-beta`, `packet-beta`.
- **Planning**: `timeline`, `gantt`, `gitGraph`, `journey`, `kanban`.
- **System**: `block-beta`, `requirementDiagram`, `architecture-beta`, and the C4 family (`C4Context`, `C4Container`, `C4Component`, `C4Dynamic`, `C4Deployment`).

For mindmaps and tree-shaped flowcharts, the engine wraps branches into columns at body text size and remembers folded branches. Flowcharts support up to 8 levels of nested `subgraph` blocks, links across container boundaries, and Mermaid v11 `@{ shape, label }` node shapes. All 22 types accept YAML frontmatter (`title` and `config`). Unsupported types such as `zenuml` remain visible as source.

- Click `[[wikilinks]]` in diagram nodes to follow them, or `⌘-click` to locate the source.
- Focus Mode (`⇧⌘D` on macOS) provides 25%–400% vector zoom, panning, a minimap, and node search; its floating top bar hides automatically after inactivity on macOS and Linux.
- Any laid-out diagram exports directly to **SVG**, **2× PNG**, or **vector PDF**.

## Terminal

Press `⌃\`` (`Ctrl+\`` on Linux) to open the built-in terminal at the folder root; Hortus sets `HORTUS_VAULT` automatically and adds the bundled `hortus` binary to `PATH`.

- **Settings → Agent** detects installed CLIs (`omp`, `codex`, `claude`, `gemini`, `opencode`, `aider`, `goose`) without executing them, manages named `[[agent.profiles]]`, and provides a **Custom Command** dialog for one-off launches.
- Press `⌃⌘L` to send the active note's relative path to the terminal, or `⇧⌃⌘L` to send the selection via bracketed paste without pressing Enter automatically.

## Snapshot restore

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/changes-review-dark.png">
  <img alt="Hortus Changes panel showing line-level diff alongside restore controls" src="docs/images/changes-review-light.png" width="800">
</picture>

Before starting an Agent tab, Hortus captures a snapshot of the entire folder inside the app data directory, using APFS or reflink copy-on-write when supported, preserving attachment permissions, skipping `.git`, and never following symlinks.

- If snapshotting does not complete cleanly, Hortus refuses to start the Agent session.
- External edits refresh open notes in place; the **Changes** panel displays line-level additions, removals, and renames, allowing you to restore by block, single file, or full session after digest verification.

## CLI

The macOS app bundles `Contents/Helpers/hortus` inside `Hortus.app` and lets you symlink it to `~/.local/bin/hortus` from **Settings → Agent**; standalone archives are also published in GitHub Releases.

The `hortus` CLI outputs structured JSON offline via `search`, `backlinks`, `links`, `tags`, `outline`, `orphans`, `broken-links`, `mermaid check`, `mermaid render`, and `guide`.

## MCP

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

All four native apps support the same 22 Mermaid diagram types. Both macOS and Linux support double-click in-place editing from reading view, live code block syntax highlighting, Source Mode (`⌘/` or `Ctrl+/`), and companion plain-text files.

- **macOS**: uses AppKit and SwiftUI for a multi-window workspace with dockable tool tabs, system appearance support, and English and Simplified Chinese interfaces.
- **Linux**: uses GTK4, libadwaita, and VTE4 for a desktop workspace with dockable tabs, Portal file dialogs, and `fcitx5` input.
- **Android**: uses Jetpack Compose to open local synced folders for reading, editing, embeds, and knowledge graph browsing, requesting no `INTERNET` permission.
- **iOS**: uses SwiftUI, Core Text, and Core Graphics on iPhone and iPad for local reading, editing, embeds, LaTeX math, and SVG export.

## Performance

Measured on the original [CC0 demo folder](fixtures/demo-vault/README.md); each value is the median of 5 runs, with sizes and memory reported in decimal `MB` (`1 MB = 1,000,000 bytes`).

**macOS 1.0.0** (Apple M3 MacBook Air, macOS 27.2.1, measured via `tools/compare-obsidian.py`):

| Metric | Hortus 1.0.0 (macOS) |
| --- | --- |
| Installed size (`du`, including bundled `hortus` CLI) | 23.2 MB |
| Warm launch to note title | ~0.9 s (888 ms) |
| Memory with 81-node demo diagram open | ~144 MB |
| Processes | 1 native process |

**Linux 1.0.0** (`x86_64` NixOS production binaries, measured via `tools/check-linux-release.py`):

| Metric | Hortus 1.0.0 (Linux `x86_64`) |
| --- | --- |
| Binary footprint (ELF) | 20.9 MB (`hortus-gtk` 16.2 MB + `hortus` CLI 4.7 MB) |
| Cold launch median | 223.7 ms |
| Memory RSS with demo folder open | 292.1 MB |
| 15 s idle CPU delta | 0.0% |
| Processes | 1 native process |
| Network sockets | 0 |

## Install

### macOS

Requires **macOS 26.0 or later on Apple Silicon**. The DMG is signed ad hoc.

1. Download `Hortus-1.2.1-arm64.dmg` from [Releases](https://github.com/groundgrounder/Hortus/releases) and place Hortus in Applications.
2. Approve the first launch using either option:

- **System Settings**: after the blocked attempt, click **Done**, open **System Settings → Privacy & Security**, and click **Open Anyway**.
- **Terminal**:

```sh
xattr -dr com.apple.quarantine /Applications/Hortus.app
open /Applications/Hortus.app
```

When a terminal session opens protected folders such as Documents, macOS prompts for folder access; after an update, re-approve in **Privacy & Security → Files & Folders** if needed. The standalone CLI archive is `hortus-cli-1.2.1-arm64.tar.gz`.

### Linux

Requires **GTK4 ≥ 4.16**, **libadwaita ≥ 1.6**, and **VTE4 ≥ 0.76** on `x86_64` (Debian 13+, Ubuntu 25.04+, Fedora 42+, or NixOS).

- **Nix flake**: run `nix profile add github:groundgrounder/Hortus`.
- **Debian family**: download `hortus-linux_1.2.1_amd64.deb` for Debian and Ubuntu from [Releases](https://github.com/groundgrounder/Hortus/releases).
- **Fedora family**: download `hortus-linux-1.2.1-1.x86_64.rpm` for Fedora and RHEL from [Releases](https://github.com/groundgrounder/Hortus/releases).
- **Portable archive**: download `hortus-linux-1.2.1-x86_64-linux.tar.gz` from [Releases](https://github.com/groundgrounder/Hortus/releases).
- **Standalone CLI**: download `hortus-cli-1.2.1-x86_64-linux.tar.gz` from [Releases](https://github.com/groundgrounder/Hortus/releases).

### Android

Download `Hortus-1.2.1-android-arm64.apk` for Android 10+ / API 29+ (`arm64-v8a`) from [Releases](https://github.com/groundgrounder/Hortus/releases). Grant folder access to open a local synced folder; the APK requests no `INTERNET` permission.

### iOS

Download `Hortus-1.2.1-ios-arm64-unsigned.ipa` for iOS or iPadOS 18.0+ (`arm64`) from [Releases](https://github.com/groundgrounder/Hortus/releases), and sign it with your personal Apple ID via AltStore, SideStore, or Sideloadly.

## Architecture

One Rust workspace (`crates/`) handles directory watching, file management, Markdown parsing, embeds, link and tag indexing, layout for 22 Mermaid diagram types, RaTeX math, full-text search, session snapshots, configuration, and offline CLI and MCP queries. Four native apps (`apps/macos/`, `apps/linux/`, `apps/android/`, `apps/ios/`) draw directly with platform frameworks without a WebView. Hortus generated the diagram below with `hortus mermaid render`.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/architecture-dark.png">
  <img alt="One shared Rust core feeds four native Hortus apps" src="docs/images/architecture-light.png" width="700">
</picture>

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
  ios[iOS: SwiftUI, Core Text, Core Graphics]
  clients --> mac
  clients --> linux
  clients --> android
  clients --> ios
```

</details>

<details>
<summary>Continuous integration</summary>

CI runs on pull requests, pushes to `main`, and manual dispatches. Ubuntu runs Rust formatting, Clippy, workspace tests, and math-check tests; macOS builds with warnings treated as errors, runs Swift tests, and checks the public tree.

`.github/workflows/linux-packages.yml` builds `.deb`, `.rpm`, and `.tar.gz` packages inside `debian:trixie` (Debian 13) and `fedora:43` containers, running package installation smoke checks before uploading Artifacts.

</details>

## License

- The repository (`crates/`, `apps/`, `tools/`) is licensed under GNU AGPL-3.0-only; see [LICENSE](LICENSE).
- Sample notes in `fixtures/vault-sample/` keep their CC0 notices; the original [demo folder](fixtures/demo-vault/LICENSE.txt) is CC0.
- Third-party open-source licenses and KaTeX fonts (SIL OFL 1.1) are listed in each app's `ThirdPartyNotices.txt`.

Contributions are accepted under AGPL-3.0-only; no CLA is required.
