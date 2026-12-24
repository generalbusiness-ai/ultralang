# UltraLang UI Visual Testing Strategy

UltraLang catches UI visual regressions automatically in CI using **exact deterministic software-rasterizer goldens** paired with **tolerant pixel-diff tools** for GPU backends (Apple Metal, Vulkan SPIR-V, WebGPU).

## 1. Two-Tier Visual Verification Model

| Tier | Backend(s) | Check | Where It Runs |
| --- | --- | --- | --- |
| **Tier 1 — Exact SW Reference Goldens** | Pure-UltraLang SW (`UiSwDrawList` + Canvas 2D Wasm `ui_web_frame`) | **0-tolerance exact** RGBA BLAKE3 + PNG BLAKE3 + byte-for-byte PNG match against `docs/screenshots/reference/` | Every CI run (`tests/compiler/ui_visual_reference_test.ultra`), macOS arm64 + Linux x86-64 + Seatbelt/Landlock |
| **Tier 2 — Tolerant GPU Diffs & Gallery QA** | Apple Metal (1×/2× Retina), Linux Vulkan 1.0/1.1 (Lavapipe / GPU), WebGPU | `±3/255` channel tolerance (`diff.mjs --tol 3`) for sub-pixel SDF AA & font hinting, plus pixel-stats & visual contact-sheet inspection | Local/hardware QA (`docs/screenshots/capture_metal.ultra`, `tools/visual-diff/diff.mjs`, `ui_golden_metal_test.ultra`, `ui_scene_vulkan_bridge_test.ultra`) |

### Why Exact SW Goldens Work Cross-Host
The pure-UltraLang SW rasterizer uses integer fixed-point layout (`1/64 pt`) and integer alpha blending with zero OS font/GPU dependencies. Every one of the **16 reference PNGs** under `docs/screenshots/reference/` is verified **100% byte-for-byte identical** across:
- **macOS arm64** (Apple Silicon)
- **Linux x86-64** (`debian:bookworm-slim` Docker)
- **Browser Wasm (`wasm32`, 0 imports)**: `examples/ui_web/gallery.ultra` rendered through `ui_web_init(640, 460)` + `ui_web_frame(0)` matches native SW `ui_web_gallery-dark-sw-1x.png` bit-for-bit (`exact=100.00%`, `max_delta=0`).

## 2. Running the Checks Locally

### Pure-UltraLang CI Gate (Zero Node Dependency)
```sh
ultrac test --native --lib-dir lib tests/compiler/ui_visual_reference_test.ultra
```
- Compiles all 10 UI examples in-process (`uc_loader_new` + `ultra_compile` + `native_target_emit`) into Seatbelt-safe `/tmp/ultra_vr_*.bin` executables.
- Runs each example's `--headless-render` SW path and asserts exact RGBA BLAKE3, PNG file BLAKE3, byte-for-byte identity with `docs/screenshots/reference/<name>.png`, dimensions, and luminance/histogram bounds.
- Also compiles `examples/ui_web/gallery.ultra` to zero-import `wasm32` and verifies Wasm `ui_web_frame(0)` RGBA BLAKE3 == native SW when `node` is available.

### Visual Diff CLI & HTML Triage Report (Zero External Node Deps)
```sh
# Compare any two PNGs (exits non-zero if any pixel exceeds --tol):
node tools/visual-diff/diff.mjs reference.png actual.png --tol 3 --out /tmp/diff.png

# Re-render all 16 SW references + Wasm parity check and diff against reference/:
sh tools/visual-diff/render-all.sh --ultrac /path/to/ultrac --tol 0

# Generate a self-contained HTML + JSON visual triage report (Reference | Actual | Heat-Map):
sh tools/visual-diff/render-all.sh --ultrac /path/to/ultrac --tol 0 --report /tmp/visual-report
open /tmp/visual-report/report.html

# Or generate report directly from an existing directory of rendered PNGs:
node tools/visual-diff/report.mjs \
  --ref-dir docs/screenshots/reference \
  --actual-dir /tmp/actual-pngs \
  --out-dir /tmp/visual-report --tol 0
```

## 3. Deliberately Updating Reference Goldens

**Never** set `UI_VISUAL_UPDATE=1` or `--update` in CI. Only refresh references after an intentional UI change and visual inspection of the new renders:

1. Regenerate the 16 PNGs and `docs/screenshots/reference/reference.json`:
   ```sh
   # Option A — Node harness (also runs Wasm parity check):
   sh tools/visual-diff/render-all.sh --ultrac /path/to/ultrac --update

   # Option B — pure UltraLang (zero Node dependency):
   UI_VISUAL_UPDATE=1 ultrac test --native --lib-dir lib tests/compiler/ui_visual_reference_test.ultra
   ```
2. Visually inspect the diff report (`--report /tmp/visual-report`) or changed PNGs before committing so unintended regressions are never blessed into `reference/`.
3. Re-run `tests/compiler/ui_visual_reference_test.ultra` on both macOS arm64 and Linux x86-64 to confirm 0 cross-host diffs.
