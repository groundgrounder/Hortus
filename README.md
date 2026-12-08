<h1>Hortus</h1>
<p><strong><a href="https://groundgrounder.github.io/Hortus/">Website</a></strong> · <strong><a href="README.zh-CN.md">简体中文</a></strong></p>

Hortus is a Markdown app for reading, editing, Mermaid diagrams, and working with AI agents on **macOS 26.0+**, **Linux (GTK4)**, **Android**, and **iOS**. All four clients share one Rust core without a WebView.

![The same 81-node Mermaid tree at 700 px: Mermaid default layout beside Hortus readable columns](docs/images/mermaid-comparison.png)

[![Download from GitHub Releases](docs/images/download-macos.svg)](https://github.com/groundgrounder/Hortus/releases)

## Why Hortus

Many Markdown apps bundle a browser engine, shrink large Mermaid diagrams until the text is hard to read, and leave AI agent workflows to external terminals and manual Git commits. Hortus puts reading, editing, 22 Mermaid diagram types, a built-in terminal, and full-vault snapshots in one app backed by a single Rust core.

| | Typical web-based note app | Hortus |
|---|---|---|
| Reading & editing | Editor-only or browser-rendered preview | Opens in a centered reading view; double-click or press `⌘E` / `Ctrl+E` for Live Preview, code and table editing, or `⌘/` / `Ctrl+/` for Source Mode |
| Large Mermaid diagrams | Shrunk down or scrolled sideways | 22 Mermaid diagram types laid out in Rust; large trees wrap into columns at body text size |
| Running an agent | External window or plugin | Built-in terminal tabs at the vault root, multi-profile launch, bundled `hortus` CLI, and read-only MCP |
| Safety net | Manual Git commits | Full-vault snapshot before launch; review diffs and roll back by hunk, file, or session |
| Runtime footprint | Bundled browser engine | Platform UI toolkits over one Rust core, with no WebView |
| Notes folder | Mixed with app state | Holds only your files; settings live in `~/.config/hortus` |

## Reading and editing

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-reading-dark.png">
  <img alt="Hortus workspace showing callouts, an aligned table, a code block, and LaTeX math" src="docs/images/workspace-reading-light.png" width="800">
</picture>

- Notes open in a centered column on wide screens, hiding Markdown syntax and comments (`<!-- … -->`, `%% … %%`). Headings, lists, checkboxes, quotes, callouts, footnotes, code blocks, aligned tables, local images, and YAML frontmatter render directly; inline (`$…$`) and display (`$$…$$`) LaTeX formulas typeset via RaTeX with bundled KaTeX fonts and copy back original `$` / `$$` source.
- On macOS and Linux, double-click anywhere in reading view or press `⌘E` / `Ctrl+E` to edit without shifting the page. Reading and editing share the same typography: Markdown syntax expands on the active line while formulas, images, Mermaid cards, and embeds stay rendered in place, and YAML frontmatter fits on one line.
- Click or double-click code blocks and table cells to edit them in place with syntax highlighting and table controls. Press `⌘/` on macOS or `Ctrl+/` on Linux to switch between Live Preview and Source Mode.
- On macOS and Linux, open and edit companion plain-text and config files (`.txt`, `.yaml`, `.yml`, `.toml`, `.json`, `.csv`, `.tsv`) in monospace with syntax highlighting for YAML, TOML, and JSON. Quick Open and full-text search include them while keeping the knowledge graph for notes and diagrams.
- Editing includes `[[` wikilink completion, list continuation, vault-wide link updates when renaming notes or folders, atomic saving that preserves file metadata, and two-way sync with `~/.config/hortus/config.toml` without stripping comments.

## Embeds

- `![[Note]]`, `![[Note#Heading]]`, `![[Note|Alias]]`, standalone `![[diagram.mmd]]` render inline as native embedded cards.
- Embedded cards preserve Markdown formatting, LaTeX math, images, Mermaid interactions, nested links.
- Cycle detection enforces a 3-level nesting guard automatically.

## Knowledge graph

- Click `[[wikilinks]]` (including heading anchors) or `#tags` directly in reading view.
- **Backlinks** lists incoming note links, embeds, Mermaid node links; **Tags** filters hierarchical `#tags`.
- **Outline** highlights active headings while scrolling; Quick Open (`⌘P` / `Ctrl+P`) jumps by title or path; **Search** (`⇧⌘F` / `Ctrl+Shift+F`) runs live full-text lookup.

## Mermaid diagrams

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/flowchart-dark.png">
  <img alt="Hortus native Mermaid flowchart rendering with orthogonal edge routing, diamond decisions, edge labels" src="docs/images/flowchart-light.png" width="800">
</picture>

Hortus lays out 22 native Mermaid diagram types in Rust, with the same layout across all four apps and the CLI.

- **Core diagrams** include `mindmap`, `flowchart`, `sequenceDiagram`, `stateDiagram`, `classDiagram`, and `erDiagram`.
- **Data diagrams** include `pie`, `quadrantChart`, `xychart-beta`, `radar-beta`, `sankey-beta`, `treemap-beta`, and `packet-beta`.
- **Planning diagrams** include `timeline`, `gantt`, `gitGraph`, `journey`, and `kanban`.
- **System diagrams** include `block-beta`, `requirementDiagram`, `architecture-beta`, and the C4 family (`C4Context`, `C4Container`, `C4Component`, `C4Dynamic`, `C4Deployment`).

Mindmaps and tree-shaped flowcharts wrap into columns at body text size and remember folded branches. Flowcharts support up to eight levels of nested `subgraph` blocks, links across their boundaries, and Mermaid v11 node shapes via `@{ shape, label }`. All 22 types accept YAML frontmatter (`title` and `config`). Unsupported types such as `zenuml` remain visible as source.

- Click `[[wikilinks]]` in diagram nodes to follow them or `⌘-click` to locate the source. Focus Mode (`⇧⌘D` on macOS) offers 25%–400% vector zoom, pan, a minimap, and node search. Its floating toolbar auto-hides on macOS and Linux.
- Export any laid-out diagram directly to **SVG**, **2× PNG**, or **vector PDF**.

## Built-in terminal

- Press `⌃\`` (`Ctrl+\`` on Linux) to open a terminal at the vault root with `HORTUS_VAULT` set; bundled `hortus` joins `PATH` automatically.
- **Settings → Agent** detects installed CLIs (`omp`, `codex`, `claude`, `gemini`, `opencode`, `aider`, `goose`) without executing binaries, managing named `[[agent.profiles]]` alongside a one-off **Custom Command** dialog.
- Send the active note's quoted relative path (`⌃⌘L`) or selection (`⇧⌃⌘L`) via sanitized bracketed paste without auto-executing Enter.

## Snapshot rollback

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/changes-review-dark.png">
  <img alt="Hortus Changes panel showing inline hunk diff alongside revert controls" src="docs/images/changes-review-light.png" width="800">
</picture>

- Before an agent tab starts, Hortus captures a full-vault snapshot (using APFS / reflink copy-on-write where available, keeping attachments or permissions, skipping `.git`, never following symlinks).
- If snapshotting fails, the agent does not launch.
- External edits refresh open notes in place; **Changes** inspects line-level hunks, renames, metadata, rolling back a single hunk, file, or full session with digest checks.

## CLI

- macOS bundles `Contents/Helpers/hortus` inside `Hortus.app`, offering one-click `~/.local/bin/hortus` symlink setup in **Settings → Agent**; standalone archives ship in Releases.
- Query any vault offline as structured JSON: `hortus search`, `backlinks`, `links`, `tags`, `outline`, `orphans`, `broken-links`, `mermaid check`, `mermaid render`, `guide`.

## MCP server

Connect any MCP-compatible agent over stdio:

```json
{
  "mcpServers": {
    "hortus": {
      "command": "hortus",
      "args": ["mcp", "--vault", "/path/to/your/vault"]
    }
  }
}
```

`hortus mcp` exposes 9 read-only tools (`hortus_search`, `hortus_backlinks`, `hortus_links`, `hortus_tags`, `hortus_outline`, `hortus_orphans`, `hortus_broken_links`, `hortus_mermaid_check`, `hortus_guide`) plus the `hortus://guide` resource, with zero disk writes or network calls.

## Platforms

All four native apps support the same 22 Mermaid diagram types. On macOS and Linux, double-click to edit in place from reading view, edit code blocks with live syntax highlighting, and switch between Live Preview and Source Mode with `⌘/` or `Ctrl+/`, respectively. Both desktop apps also open and edit companion plain-text and configuration files.

- **macOS** uses AppKit and SwiftUI for a multi-window workspace with dockable tool tabs. It follows system appearance and supports English and Simplified Chinese.
- **Linux** uses GTK4, libadwaita, and VTE4 with dockable tabs, portal file dialogs, and `fcitx5` input.
- **Android** uses Jetpack Compose to open local synced folders for reading, editing, embeds, and knowledge navigation. It requests no `INTERNET` permission.
- **iOS / iPadOS** uses SwiftUI with Core Text and Core Graphics for local reading, editing, embeds, LaTeX math, and direct SVG export.

## Performance

Measured on the original [CC0 demo vault](fixtures/demo-vault/README.md); each number is the median of five runs.

**macOS 1.0.0** — Apple M3 MacBook Air (macOS 27.2.1), measured via `tools/compare-obsidian.py`:

| Metric | Hortus 1.0.0 (macOS) |
|---|---|
| Installed size (`du`, including bundled `hortus` CLI) | 22.1 MiB |
| Warm launch to note title | ~0.9 s (888 ms) |
| Memory with 81-node demo diagram open | ~137 MiB |
| Processes | 1 native process |

**Linux 1.0.0** — `x86_64` Linux (NixOS) production binaries, measured via `tools/check-linux-release.py`:

| Metric | Hortus 1.0.0 (Linux `x86_64`) |
|---|---|
| Binary footprint (ELF) | 20.0 MiB (`hortus-gtk` 15.4 MiB + `hortus` CLI 4.5 MiB) |
| Cold launch (5-run median) | 223.7 ms |
| Memory RSS with demo vault open | 278.5 MiB |
| 15 s idle CPU delta | 0.0% |
| Processes / network sockets | 1 native process / 0 sockets |

## Install

### macOS

Requires **macOS 26.0 or later on Apple Silicon**. The DMG is signed ad hoc.

1. Download `Hortus-1.2.0-arm64.dmg` from [Releases](https://github.com/groundgrounder/Hortus/releases), then drag Hortus into Applications.
2. Approve the first launch using either method:

**System Settings:** After the blocked attempt, click **Done**, open **System Settings → Privacy & Security**, click **Open Anyway**.

**Terminal:**

```sh
xattr -dr com.apple.quarantine /Applications/Hortus.app
open /Applications/Hortus.app
```

When a terminal session opens protected folders such as Documents, macOS prompts once for folder permission; after an update, re-approve in **Privacy & Security → Files & Folders** if needed. Standalone CLI downloads as `hortus-cli-1.2.0-arm64.tar.gz`.

### Linux

Requires **GTK4 ≥ 4.16**, **libadwaita ≥ 1.6**, **VTE4 ≥ 0.76** on `x86_64` (Debian 13+, Ubuntu 25.04+, Fedora 42+, or NixOS).

- **Nix flake:** `nix profile add github:groundgrounder/Hortus`
- **Packages from [Releases](https://github.com/groundgrounder/Hortus/releases):**
  - Debian / Ubuntu — `hortus-linux_1.2.0_amd64.deb`
  - Fedora / RHEL — `hortus-linux-1.2.0-1.x86_64.rpm`
  - Portable desktop tarball — `hortus-linux-1.2.0-x86_64-linux.tar.gz`
  - Standalone CLI tarball — `hortus-cli-1.2.0-x86_64-linux.tar.gz`

### Android

Download `Hortus-1.2.0-android-arm64.apk` from [Releases](https://github.com/groundgrounder/Hortus/releases) on Android 10+ (`arm64-v8a`, API 29+). Grant folder access to open a local vault synced via your external sync tool; the APK requests zero `INTERNET` permission.

### iOS

Download `Hortus-1.2.0-ios-arm64-unsigned.ipa` from [Releases](https://github.com/groundgrounder/Hortus/releases) (iOS / iPadOS 18.0+, `arm64`). Sign with your own Apple ID via AltStore, SideStore, or Sideloadly.

## Architecture

One Rust workspace (`crates/`) handles vault watching, file operations, Markdown, embeds, link and tag indexing, layout for 22 Mermaid diagram types, RaTeX math, full-text search, snapshots, configuration, and offline CLI and MCP queries. Four native apps (`apps/macos/`, `apps/linux/`, `apps/android/`, `apps/ios/`) draw directly with system toolkits and use no WebView. Hortus rendered the diagram below with `hortus mermaid render`.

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
  vault[Vault: scan, watch, file ops, atomic save]
  doc[Documents: Markdown semantics, embeds]
  links[Links: wikilinks, backlinks, tags, rename]
  diagram[Diagrams: 22 Mermaid types, links, SVG/PNG/PDF]
  math[Math: native LaTeX via RaTeX]
  search[Search, Quick Open]
  history[History: snapshots, diff, rollback]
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

## Roadmap

- Classic radial or horizontal mindmap view mode with semantic zoom for extra-large diagrams.
- Narrow-width Mermaid port spacing polish.
- Vault-level graph exploration with broader offline CLI / MCP workflows.

<details>
<summary>Continuous integration</summary>

CI runs on pull requests, pushes to `main`, manual dispatches. Ubuntu checks Rust formatting, Clippy, workspace tests, math-check tests. macOS CI builds with warnings treated as errors, runs Swift tests, checks the public tree or app bundle.

`.github/workflows/linux-packages.yml` builds `.deb`, `.rpm`, `.tar.gz` packages inside `debian:trixie` (Debian 13) or `fedora:43` containers, running real package installation smoke checks before uploading Artifacts.

</details>

## License

- The repository (`crates/`, `apps/`, `tools/`) is licensed under GNU AGPL-3.0-only ([LICENSE](LICENSE)).
- Sample notes in `fixtures/vault-sample/` keep their CC0 notices; the original [demo vault](fixtures/demo-vault/LICENSE.txt) is CC0.
- Third-party open-source licenses plus KaTeX fonts (SIL OFL 1.1) are listed in each app's `ThirdPartyNotices.txt`.

Contributions are accepted under AGPL-3.0-only; no CLA is required.
