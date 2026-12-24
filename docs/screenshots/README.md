# UltraLang v0.88.0 UI Toolkit — Cross-Backend Visual Gallery & Reference Index

Real rendered frames captured across all 4 UltraLang UI backends:
- **Apple Metal (macOS arm64, M4 Pro)**: 1× & 2× Retina CoreText + Bitmap parity, instanced SDF, 2-pass scale-aware Gaussian Frosted Blur & Liquid Glass (`docs/screenshots/capture_metal.ultra`).
- **Linux Vulkan 1.0/1.1 SPIR-V (`debian:bookworm-slim` + Mesa Lavapipe)**: 1× & 2× FreeType/HarfBuzz proportional glyph atlas, 2-pass blur & Liquid Glass (`25fe0e9`).
- **Browser WebGPU + Wasm Canvas 2D (`wasm32`, 0 imports)**: Live headless Chrome WebGPU DPR=2 dark/light/modal-glass (`1d49c69`, `d09fb5a`) + Canvas 2D pixel buffer proven **100% bit-identical** to native SW (`exact=100.00%`, `max_delta=0`).
- **Pure-UltraLang Software Rasterizer (macOS arm64 + Linux x86-64)**: **16/16** deterministic SW reference goldens verified **byte-for-byte identical** across macOS arm64 and Linux x86-64 (`docs/screenshots/reference/`).

![UltraLang v0.88.0 Cross-Backend Visual Gallery Contact Sheet](contact-sheet.png)

## What's Covered Where

| Layer | Scope | Verification Mechanism | Tolerance / Determinism |
| --- | --- | --- | --- |
| **CI Reference Goldens** | 16 SW scenes across 10 examples (25-widget gallery Dark+Light, Kit 2.0 DataTable/Tree/Combobox/CommandPalette, `ui_studio` v0.88 Dark+Light, `ui_web/gallery` 640×460, `ui_todo`, `ui_checklist`, `ui_counter`, `ui_motion_lab`, `ui_smoke`, `ui_runner_demo` 2-window, `ui_metal_hello` SW fallback) | `tests/compiler/ui_visual_reference_test.ultra` (auto-discovered in CI, zero Node dep, Seatbelt + Landlock safe) + `tools/visual-diff/render-all.sh` | **0-tolerance exact** RGBA BLAKE3 + PNG BLAKE3 + byte-for-byte PNG match across macOS arm64, Linux x86-64, and Wasm `ui_web_frame(0)` |
| **Apple Metal 1×/2×** | `ui_gallery` Dark/Light/Modal-Glass, `ui_metal_hello`, `ui_studio`, Kit 2.0 | `ui_golden_metal_test.ultra`, `ui_metal_text_fit_test.ultra`, `ui_scene_metal_bridge_test.ultra`, `tools/visual-diff/diff.mjs` | `±3/255` AA tolerance (`99.56%` SW↔Metal Bitmap parity; 1×↔2× blur `12.0` vs `11.5` logical pt) |
| **Linux Vulkan 1×/2×** | `linux_gallery_vulkan_{dark,light,modal-glass}_{1x,2x}.png`, `ui_linux_hello` | `ui_scene_vulkan_bridge_test.ultra`, `ui_linux_vulkan_test.ultra`, `VK_LAYER_KHRONOS_validation` (0 errors) | `±3/255` AA tolerance + 0 validation errors |
| **Browser WebGPU & Wasm** | `ui_web_gallery_webgpu_*_dpr2.png`, `ui_web_gallery-dark-sw-1x.png` | `tests/compiler/ui_web_e2e_test.ultra`, `tools/web-e2e/run-chrome.mjs` (Chrome WebGPU DPR=2), Wasm `ui_web_frame(0)` check in `ui_visual_reference_test.ultra` | **Exact** for Wasm SW Canvas 2D; live Chrome WebGPU e2e + modal glass assertions |

See [`docs/visual-testing.md`](../visual-testing.md) for the full visual-testing strategy and [`DEFECTS.md`](DEFECTS.md) for the complete defect ledger (EX-1..5, LIB-1..5, and STUDIO-1 all **FIXED**).

## Deterministic SW Reference Set (`docs/screenshots/reference/reference.json`)

All **16** reference PNGs below are verified **100% byte-for-byte identical** across macOS arm64 and Linux x86-64 Docker (`0/16` cross-host diffs):

| Reference PNG | Example | Theme | Dims | Mean Lum | RGBA BLAKE3 (16) |
| --- | --- | --- | --- | ---: | --- |
| `reference/ui_gallery-dark-sw-1x.png` | `examples/ui_gallery/main.ultra` | Dark | 540×450 | 37.82 | `fec8a4ca02d6de03` |
| `reference/ui_gallery-light-sw-1x.png` | `examples/ui_gallery/main.ultra` | Light | 540×450 | 232.97 | `6397300ba0c43722` |
| `reference/ui_gallery_kit2-dark-sw-1x.png` | `examples/ui_gallery/main.ultra` (`--kit2`) | Dark | 640×480 | 41.72 | `5cd0bb1a8a26511c` |
| `reference/ui_gallery_kit2-light-sw-1x.png` | `examples/ui_gallery/main.ultra` (`--kit2`) | Light | 640×480 | 226.21 | `63e85a8f54e3240e` |
| `reference/ui_gallery_kit2_palette-dark-sw-1x.png` | `examples/ui_gallery/main.ultra` (`--kit2 --palette`) | Dark | 640×480 | 24.65 | `90507c00a675bb88` |
| `reference/ui_studio-dark-sw-1x.png` | `examples/ui_studio/main.ultra` (v0.88) | Dark | 960×620 | 39.64 | `1f72d06356b86338` |
| `reference/ui_studio-light-sw-1x.png` | `examples/ui_studio/main.ultra` (v0.88) | Light | 960×620 | 237.03 | `3e8968681dadf48c` |
| `reference/ui_web_gallery-dark-sw-1x.png` | `examples/ui_web/gallery.ultra` (SW == Wasm) | Dark | 640×460 | 37.13 | `82e38c37dea9d94c` |
| `reference/ui_todo-dark-sw-1x.png` | `examples/ui_todo/main.ultra` | Dark | 460×380 | 32.60 | `011f6ba5a108c51d` |
| `reference/ui_checklist-dark-sw-1x.png` | `examples/ui_checklist/main.ultra` | Dark | 440×340 | 29.35 | `51a59d1c10007517` |
| `reference/ui_counter-dark-sw-1x.png` | `examples/ui_counter/main.ultra` | Dark | 380×180 | 33.84 | `ffe20330c7d530fa` |
| `reference/ui_motion_lab-dark-sw-1x.png` | `examples/ui_motion_lab/main.ultra` | Dark | 380×240 | 32.19 | `559fe68ae1d8887c` |
| `reference/ui_smoke-dark-sw-1x.png` | `examples/ui_smoke/main.ultra` | Dark | 160×120 | 75.94 | `0367ccae2de5d9ce` |
| `reference/ui_runner_demo_win1-dark-sw-1x.png` | `examples/ui_runner_demo/main.ultra` (win1) | Dark | 360×240 | 41.61 | `ca3aaa0a80705987` |
| `reference/ui_runner_demo_win2-dark-sw-1x.png` | `examples/ui_runner_demo/main.ultra` (win2) | Dark | 320×240 | 22.53 | `9d10996ce3d5262c` |
| `reference/ui_metal_hello-dark-sw-1x.png` | `examples/ui_metal_hello/main.ultra` (SW fallback) | Dark | 640×420 | 28.80 | `7ffaf2af1c740bd3` |

## GPU & Platform Gallery Captures (`docs/screenshots/`)

- **Apple Metal (1× & 2× Retina)**: `ui_gallery-{dark,light}-metal-{1x,2x}.png`, `ui_gallery-dark-metalbmp-1x.png`, `ui_gallery-modal-glass-metal-2x.png`, `ui_metal_hello-dark-metal-{1x,2x}.png`, `ui_smoke-dark-metal-1x.png`, `ui_gallery_metal_contact_sheet.png`, `ui_kit2_contact_sheet.png`, `ui_studio_contact_sheet.png`, `ui_studio_{dark,light,data,modal_toast,motion_glass}.png`, `ui_studio_palette_{dark,light}_2x.png`.
- **Linux Vulkan 1.0/1.1 & X11 (Xvfb + Mesa Lavapipe)**: `linux_gallery_vulkan_{dark,light,modal-glass}_{1x,2x}.png`, `ui_linux_hello-dark-{sw,x11sw,vulkan}-1x.png`.
- **Chrome WebGPU & Wasm DPR=2**: `ui_web_gallery_webgpu_chrome_dark_dpr2.png`, `ui_web_gallery_webgpu_modal_glass_{dark,light}_dpr2.png`, `ui_web_gallery_webgpu_{dark,light,interactive}_dpr2.png`, `ui_web_gallery_{dark,light,interactive}_dpr2.png`.

## Running & Updating Visual Checks

```sh
# 1. Pure-UltraLang CI golden test (zero Node dependency, Seatbelt/Landlock safe):
ultrac test --native --lib-dir lib tests/compiler/ui_visual_reference_test.ultra

# 2. Re-render all 16 SW references + Wasm parity check and diff (exit non-zero on regression):
sh tools/visual-diff/render-all.sh --ultrac /path/to/ultrac --tol 0

# 3. Generate a self-contained HTML + JSON triage report (Reference | Actual | Heat-Map):
sh tools/visual-diff/render-all.sh --ultrac /path/to/ultrac --tol 0 --report /tmp/visual-report

# 4. Compare any two PNGs with optional heat-map output:
node tools/visual-diff/diff.mjs a.png b.png --tol 3 --out /tmp/diff.png

# 5. Intentionally refresh reference goldens (local dev only — never in CI):
sh tools/visual-diff/render-all.sh --ultrac /path/to/ultrac --update
# or without Node:
UI_VISUAL_UPDATE=1 ultrac test --native --lib-dir lib tests/compiler/ui_visual_reference_test.ultra
```
