<h1>Hortus</h1>
<p><strong><a href="README.zh-CN.md">简体中文</a></strong></p>

Hortus is a native Markdown knowledge viewer built for reading alongside AI agents on **macOS 26.0+**, **Linux (GTK4)**, **Android**, **iOS**. Every client shares one Rust core with zero WebView.

![The same 81-node Mermaid tree at 700 px: Mermaid default layout beside Hortus readable columns](docs/images/mermaid-comparison.png)

[![Download from GitHub Releases](docs/images/download-macos.svg)](https://github.com/groundgrounder/Hortus/releases)

## Why Hortus

Most note apps focus on typing. When AI agents draft or reorganize your notes, most of your time goes into reading, verifying diffs, keeping large diagrams legible. Hortus opens notes in a reading view first, snapshots your vault before an agent starts, keeps native editing one keystroke away.

| | Typical write-first note app | Hortus |
|---|---|---|
| Opening a note | Opens in an editor | Opens in a centered reading view; `⌘E` / `Ctrl+E` enters editing |
| Running an agent | External window or plugin | Built-in terminal tabs at the vault root, multi-profile launch, bundled `hortus` CLI |
| Safety net | Manual Git commits | Automatic full-vault snapshot before launch; review diffs, roll back by hunk, file, or session |
| Large Mermaid diagrams | Shrunk down or scrolled sideways | Six native diagram types laid out in Rust, drawn natively at readable body size |
| Runtime footprint | Bundled browser engine | Native UIs on one Rust core; 22.1 MiB installed on macOS, 1 native process |
| Notes folder | Mixed with app state | Holds only your files; settings live in `~/.config/hortus` |

## Reading view

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/workspace-reading-dark.png">
  <img alt="Hortus reading view showing callouts, an aligned table, a code block, native LaTeX math" src="docs/images/workspace-reading-light.png" width="800">
</picture>

- Notes open inside a centered column on wide screens, hiding raw Markdown syntax or comments (`<!-- … -->`, `%% … %%`).
- Headings, lists, interactive checkboxes, quotes, callouts, footnotes, code blocks, aligned tables, local images render natively; YAML frontmatter shows as compact properties.
- Inline (`$…$`) or display (`$$…$$`) LaTeX formulas typeset natively via RaTeX with bundled KaTeX fonts, copying back original `$` / `$$` source.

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

- Six diagram types parse in Rust, lay out identically across all platforms, draw natively with zero WebView:
  - **Mindmap / tree flowchart:** responsive balanced columns at body text size with persisted branch folding.
  - **General flowchart:** orthogonal routing for branches, merges, loops, long chains, multi-root graphs, node shapes, edge labels, `classDef` styles, top-level subgraphs, `~~~` ordering links.
  - **Sequence (`sequenceDiagram`):** participants, control blocks, notes, activations, mirrored bottom headers on tall diagrams.
  - **State (`stateDiagram-v2` / `stateDiagram`):** start/end states, composite states, concurrent regions, fork/join, choice, notes, bidirectional or self-loop transitions.
  - **Class (`classDiagram`):** three-section UML cards, generics, stereotypes, visibility markers, `namespace` containers, all 8 relation types with cardinalities.
  - **Entity-relationship (`erDiagram`):** typed three-column attributes with `PK`/`FK`/`UK` badges, full Crow's Foot cardinalities, self-relations.
- Unsupported diagram types (such as `gantt` or `pie`) remain visible as source.
- Click `[[wikilinks]]` inside diagram nodes to jump directly; `⌘-click` locates source without relayout; Focus Mode (`⇧⌘D`) gives 25%–400% vector zoom, pan, minimap, node search.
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

## Native editing

- Switch to styled source editing with `⌘E` / `Ctrl+E`, including inline block previews, `[[` wikilink completion, list continuation.
- Rename single notes or folders with vault-wide link updates; atomic saving preserves file metadata.
- Settings sync two-way with `~/.config/hortus/config.toml` while keeping your comments intact.

## Platforms

- **macOS:** AppKit / SwiftUI multi-window workspace with dockable tool tabs, following system appearance in English or Simplified Chinese.
- **Linux:** Native GTK4 / libadwaita / VTE4 workspace with dockable tabs, portal file dialogs, `fcitx5` input support.
- **Android:** Native Jetpack Compose app opening local synced folders for reading, editing, embeds, knowledge navigation, all six Mermaid types, zero `INTERNET` permission.
- **iOS / iPadOS:** Native SwiftUI app sharing the Apple Core Text / Core Graphics layer for local reading, editing, embeds, LaTeX math, all six Mermaid types, direct SVG export.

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

Requires **macOS 26.0 or later on Apple Silicon**. Release 1.0.0 uses ad-hoc signing.

1. Download `Hortus-1.0.0-arm64.dmg` from [Releases](https://github.com/groundgrounder/Hortus/releases), then drag Hortus into Applications.
2. Approve the first launch using either method:

**System Settings:** After the blocked attempt, click **Done**, open **System Settings → Privacy & Security**, click **Open Anyway**.

**Terminal:**

```sh
xattr -dr com.apple.quarantine /Applications/Hortus.app
open /Applications/Hortus.app
```

When a terminal session opens protected folders such as Documents, macOS prompts once for folder permission; after an update, re-approve in **Privacy & Security → Files & Folders** if needed. Standalone CLI downloads as `hortus-cli-1.0.0-arm64.tar.gz`.

### Linux

Requires **GTK4 ≥ 4.16**, **libadwaita ≥ 1.6**, **VTE4 ≥ 0.76** on `x86_64` (Debian 13+, Ubuntu 25.04+, Fedora 42+, or NixOS).

- **Nix flake:** `nix profile add github:groundgrounder/Hortus`
- **Packages from [Releases](https://github.com/groundgrounder/Hortus/releases):**
  - Debian / Ubuntu: `hortus-linux_1.0.0_amd64.deb`
  - Fedora / RHEL: `hortus-linux-1.0.0-1.x86_64.rpm`
  - Portable desktop tarball: `hortus-linux-1.0.0-x86_64-linux.tar.gz`
  - Standalone CLI tarball: `hortus-cli-1.0.0-x86_64-linux.tar.gz`

### Android

Download `Hortus-1.0.0-android-arm64.apk` from [Releases](https://github.com/groundgrounder/Hortus/releases) on Android 10+ (`arm64-v8a`, API 29+). Grant folder access to open a local vault synced via your external sync tool; the APK requests zero `INTERNET` permission.

### iOS

Download `Hortus-1.0.0-ios-unsigned.ipa` from [Releases](https://github.com/groundgrounder/Hortus/releases) (iOS / iPadOS 18.0+, `arm64`). Sign with your own Apple ID via AltStore, SideStore, or Sideloadly.

## Architecture

One Rust workspace (`crates/`) owns vault watching, file operations, Markdown semantics, embeds, link/tag indexing, native Mermaid layout, RaTeX math, full-text search, snapshots, configuration, offline CLI / MCP queries. Four native apps (`apps/macos/`, `apps/linux/`, `apps/android/`, `apps/ios/`) draw directly on system toolkits with zero WebView. The diagram below was laid out by Hortus 1.0.0 itself via `hortus mermaid render`.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/architecture-dark.png">
  <img alt="Hortus 1.0.0 architecture: one shared Rust core feeding four native apps" src="docs/images/architecture-light.png" width="700">
</picture>

<details>
<summary>Mermaid source</summary>

```mermaid
flowchart TD
  app[Hortus 1.0.0]
  core[Rust core]
  clients[Native apps]
  app --> core
  app --> clients
  vault[Vault: scan, watch, file ops, atomic save]
  doc[Documents: Markdown semantics, embeds]
  links[Links: wikilinks, backlinks, tags, rename]
  diagram[Diagrams: 6 Mermaid types, links, SVG/PNG/PDF]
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
