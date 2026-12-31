# Architecture

[简体中文](architecture.zh-CN.md)

[Back to README](../README.md)

Hortus uses a single Rust workspace (`crates/`) shared by four native frontends (`apps/macos/`, `apps/linux/`, `apps/android/`, and `crates/hortus-tui/` via `hortus tui`) and the `hortus` CLI. No client embeds a WebView, JavaScript runtime, or runtime telemetry.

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
  cli[CLI / MCP: read-only JSON, hortus tui]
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
  android[Android: Jetpack Compose, Material 3, Canvas, UniFFI]
  tui[Terminal: hortus tui, ratatui, Kitty graphics]
  clients --> mac
  clients --> linux
  clients --> android
  clients --> tui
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
- **`hortus-agent`**: Cross-platform direct API Agent runtime (plus desktop ACP and Codex runtimes), turn state, approvals, and transcript storage.
- **`hortus-config`**: XDG configuration, per-folder layout persistence, Agent profiles, and effective guide loading.
- **`hortus-tui`**: Pure-Rust `ratatui` terminal workspace frontend with in-place editing, Kitty graphics inline diagrams and math, optional Vim mode, 5 theme families, and Agent panel.
- **`hortus-cli`**: Offline JSON query CLI, stdio `hortus mcp` server, and entry point for `hortus tui`.
- **`hortus-ffi`**: UniFFI bindings exposing the Rust core to Swift, Kotlin, and desktop integrations.

## Native clients

- **macOS** (`apps/macos/`): AppKit, SwiftUI, TextKit 2, and SwiftTerm with native Liquid Glass split-view sidebars and toolbar separators.
- **Linux** (`apps/linux/`): GTK4, libadwaita, VTE4, and Cairo/Pango with a single-row three-column title bar, Portal dialogs, and `fcitx5` support.
- **Android** (`apps/android/`): Jetpack Compose, Material 3, Canvas, and UniFFI bindings; declares `INTERNET` permission only for user-configured API Agent endpoints.
- **Terminal** (`crates/hortus-tui/`): Launched via `hortus tui` on macOS and Linux using pure-Rust `ratatui-core` and `crossterm`, rendering inline Mermaid diagrams and RaTeX math via `tiny-skia` and Kitty Unicode placeholders with optional Vim mode and 5 built-in theme families.

## CI checks

`.github/workflows/ci.yml` runs four jobs on pull requests, pushes to `main`, and manual dispatches:

- **Rust checks** (`ubuntu-24.04`): `cargo fmt`, Clippy (`-D warnings`), workspace tests, math checker tests, and cross-platform UI copy checks.
- **Linux checks** (`debian:trixie`): Formatting, dual-feature Clippy, static release gates (`tools/check-linux-release.py --static-only`), and the isolated GTK4 test suite (`./tools/test-linux.sh`).
- **macOS build** (`xcode-27`): Builds with warnings as errors, runs Swift tests (`./tools/test-macos.sh`), runs the system-font diagram test, and validates the public tree (`tools/check-public-tree.py`).
- **macOS 26 compatibility** (`macos-26`): Verifies signing, `minos 26.0`, bundled CLI rendering, and smoke-launches the app against `fixtures/demo-vault/`.

`.github/workflows/linux-packages.yml` builds `.deb`, `.rpm`, and `.tar.gz` packages in `debian:trixie` and `fedora:43` containers with installation smoke checks.
