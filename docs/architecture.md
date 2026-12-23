# Architecture

[简体中文](architecture.zh-CN.md)

[Back to README](../README.md)

Hortus uses a single Rust workspace (`crates/`) shared by three native clients (`apps/macos/`, `apps/linux/`, `apps/android/`) and the offline `hortus` CLI. No client embeds a WebView, JavaScript runtime, or runtime telemetry.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="images/architecture-dark.png">
    <img alt="One shared Rust core feeds three native Hortus apps" src="images/architecture-light.png" width="700">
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

## Core modules

- **`hortus-vault`**: Directory scanning, watching, file operations, and atomic saving with permission preservation.
- **`hortus-document`**: Markdown semantics, editing transactions, frontmatter, and cycle-checked embeds.
- **`hortus-links`**: Wikilinks, backlinks, hierarchical tags, and folder-wide rename link updates.
- **`hortus-diagram`**: Parser, layout engine, theme palette, and SVG/semantic scene output for 22 Mermaid diagram types.
- **`hortus-math`**: Encapsulated RaTeX layout with bundled KaTeX fonts (SIL OFL 1.1).
- **`hortus-search`**: Incremental full-text search and Quick Open indexing.
- **`hortus-history`**: Full-folder copy-on-write snapshots, line-level comparisons, and digest-verified restores.
- **`hortus-agent`**: Shared desktop ACP and Codex runtime, turn state, approvals, and transcript storage.
- **`hortus-config`**: XDG configuration, per-folder layout persistence, Agent profiles, and effective guide loading.
- **`hortus-cli`**: Offline JSON query CLI and stdio `hortus mcp` server.
- **`hortus-ffi`**: UniFFI bindings exposing the Rust core to Swift, Kotlin, and desktop integrations.

## Native clients

- **macOS** (`apps/macos/`): AppKit, SwiftUI, TextKit 2, and SwiftTerm with native Liquid Glass split-view sidebars and toolbar separators.
- **Linux** (`apps/linux/`): GTK4, libadwaita, VTE4, and Cairo/Pango with a single-row three-column title bar, Portal dialogs, and `fcitx5` support.
- **Android** (`apps/android/`): Jetpack Compose, Canvas, and UniFFI bindings with no `INTERNET` permission.

## Benchmark methodology

Figures in the README use the original [CC0 demo folder](../fixtures/demo-vault/README.md), reporting 5-run medians in decimal `MB` (`1 MB = 1,000,000 bytes`):

- **macOS `1.0.0` baseline** (Apple M3 MacBook Air, macOS 27.2.1): Measured externally by `tools/compare-obsidian.py`, isolating temporary config/cache directories and recording `du` installed size (including bundled `hortus` CLI), warm launch to note title (888 ms), memory with the 81-node demo diagram open (~144 MB), and process count (1).
- **Linux `1.2.0` baseline** (`x86_64` NixOS production binaries): Measured by `tools/check-linux-release.py` inside a private `Xvfb` + `dbus-daemon` session, recording ELF binary footprint (`hortus-gtk` 19.1 MB + `hortus` CLI 6.1 MB), 5-run cold launch median (204.6 ms), RSS (300.6 MB), 15 s idle CPU delta (0.0%), process count (1), and open network sockets (0).

## CI checks

`.github/workflows/ci.yml` runs four jobs on pull requests, pushes to `main`, and manual dispatches:

- **Rust checks** (`ubuntu-24.04`): `cargo fmt`, Clippy (`-D warnings`), workspace tests, math checker tests, and cross-platform UI copy checks.
- **Linux checks** (`debian:trixie`): Formatting, dual-feature Clippy, static release gates (`tools/check-linux-release.py --static-only`), and the isolated GTK4 test suite (`./tools/test-linux.sh`).
- **macOS build** (`xcode-27`): Builds with warnings as errors, runs Swift tests (`./tools/test-macos.sh`), runs the system-font diagram test, and validates the public tree (`tools/check-public-tree.py`).
- **macOS 26 compatibility** (`macos-26`): Verifies signing, `minos 26.0`, bundled CLI rendering, and smoke-launches the app against `fixtures/demo-vault/`.

`.github/workflows/linux-packages.yml` builds `.deb`, `.rpm`, and `.tar.gz` packages in `debian:trixie` and `fedora:43` containers with installation smoke checks.
