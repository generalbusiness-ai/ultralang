# Workspace packages

Use `pkg/X/` for the source of a first-party package named X. Keep reusable modules, tests, a README and an `ultra.json` manifest together. A library exposes `lib.ultra` and can offer smaller imports. A native app starts at `main.ultra`.

| Source | Manifest name | Purpose |
| --- | --- | --- |
| [UltraEngine](UltraEngine/) | `ultralang/UltraEngine` | Portable game, animation, audio and editing libraries |
| [UltraStudio](UltraStudio/) | `ultralang/UltraStudio` | Native macOS app that uses UltraEngine |
| [mcp](mcp/) | `ultralang/mcp` | Servers for the Model Context Protocol |
| [bench](bench/) | `ultralang/bench` | Checked operation samples and latency distributions |

From this checkout, `use UltraEngine/animation/edit` resolves against the workspace. The compiler checks `lib/` before its sibling `pkg/`. Keep platform calls and app-specific UI in the app. A library must never import the app.

The manifest gives the package its identity, version, dependencies and included files. Creating a directory does not publish a package. The standard release archive still carries UltraEngine under its original import path for offline consumers. Studio is built separately. An independent tagged release needs its own archive and publication step. See [RFD 0039](../docs/rfds/RFD0039-remote-packages.md) and [RFD 0044](../docs/rfds/RFD0044-studio-film.md).
