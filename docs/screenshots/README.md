# UltraLang UI Toolkit — Visual QA Screenshot Gallery

Real rendered frames captured across all UltraLang UI examples on:
- **macOS arm64 (Apple M4 Pro)**: Software rasterizer (`UiSwDrawList` 1×) and live **Apple Metal** (`UiSceneMetalBridge` CoreText 1×/2× Retina, Bitmap 1× parity mode, and `UiMetalRender` SDF + Frosted Blur + Liquid Glass).
- **Linux x86-64 (`debian:bookworm-slim` under Xvfb + Mesa Lavapipe)**: Headless SW, live X11 MIT-SHM, and live **Vulkan 1.0 SPIR-V**.

![UltraLang UI Toolkit Visual QA Contact Sheet](contact-sheet.png)

## Screenshot Index & Pixel Statistics

| File | Example | Theme | Backend | Scale | Dimensions | Mean Lum | Non-BG % | High-Contrast % | Color Bins |
| --- | --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: |
| `ui_gallery-dark-metal-2x.png` | `ui_gallery` | Dark | Metal (CoreText) | 2× | 1080×900 | 37.8 | 76.4% | 3.5% | 223 |
| `ui_gallery-light-metal-2x.png` | `ui_gallery` | Light | Metal (CoreText) | 2× | 1080×900 | 233.0 | 39.3% | 7.1% | 182 |
| `ui_gallery-dark-metal-1x.png` | `ui_gallery` | Dark | Metal (CoreText) | 1× | 540×450 | 38.1 | 76.5% | 3.8% | 198 |
| `ui_gallery-light-metal-1x.png` | `ui_gallery` | Light | Metal (CoreText) | 1× | 540×450 | 232.8 | 39.8% | 7.3% | 166 |
| `ui_gallery-dark-metalbmp-1x.png` | `ui_gallery` | Dark | Metal (Bitmap) | 1× | 540×450 | 37.9 | 76.3% | 3.3% | 82 |
| `ui_gallery-dark-sw-1x.png` | `ui_gallery` | Dark | SW | 1× | 540×450 | 37.9 | 76.3% | 3.3% | 69 |
| `ui_gallery-light-sw-1x.png` | `ui_gallery` | Light | SW | 1× | 540×450 | 232.9 | 38.9% | 7.1% | 71 |
| `ui_gallery-modal-glass-metal-2x.png` | `ui_gallery` (modal + glass) | Dark | Metal (CoreText) | 2× | 1080×900 | 30.4 | 96.4% | 1.5% | 222 |
| `ui_metal_hello-dark-metal-1x.png` | `ui_metal_hello` | Dark | Metal (SDF/Glass) | 1× | 640×420 | 49.0 | 66.0% | 5.3% | 492 |
| `ui_metal_hello-dark-metal-2x.png` | `ui_metal_hello` | Dark | Metal (SDF/Glass) | 2× | 1280×840 | 48.2 | 60.6% | 9.5% | 491 |
| `ui_todo-dark-sw-1x.png` | `ui_todo` | Dark | SW | 1× | 460×380 | 32.6 | 49.1% | 3.9% | 37 |
| `ui_checklist-dark-sw-1x.png` | `ui_checklist` | Dark | SW | 1× | 440×340 | 29.3 | 31.1% | 3.2% | 34 |
| `ui_counter-dark-sw-1x.png` | `ui_counter` | Dark | SW | 1× | 380×180 | 33.8 | 48.6% | 3.2% | 30 |
| `ui_motion_lab-dark-sw-1x.png` | `ui_motion_lab` | Dark | SW | 1× | 380×240 | 32.2 | 64.3% | 4.0% | 192 |
| `ui_runner_demo-win1-dark-sw-1x.png` | `ui_runner_demo` (win1) | Dark | SW | 1× | 360×240 | 41.6 | 26.9% | 2.5% | 19 |
| `ui_runner_demo-win2-dark-sw-1x.png` | `ui_runner_demo` (win2) | Dark | SW | 1× | 320×240 | 22.5 | 35.3% | 2.9% | 26 |
| `ui_smoke-dark-sw-1x.png` | `ui_smoke` | Dark | SW | 1× | 160×120 | 75.9 | 39.3% | 29.3% | 11 |
| `ui_smoke-dark-metal-1x.png` | `ui_smoke` | Dark | Metal | 1× | 160×120 | 75.5 | 38.9% | 29.1% | 16 |
| `ui_linux_hello-dark-sw-1x.png` | `ui_linux_hello` | Dark | Linux Headless SW | 1× | 640×400 | 38.9 | 36.5% | 6.2% | 11 |
| `ui_linux_hello-dark-x11sw-1x.png` | `ui_linux_hello` | Dark | Linux Xvfb X11 SHM | 1× | 640×400 | 38.4 | 36.5% | 6.2% | 11 |
| `ui_linux_hello-dark-vulkan-1x.png` | `ui_linux_hello` | Dark | Linux Xvfb Vulkan 1.0 | 1× | 640×400 | 39.8 | 39.4% | 7.0% | 42 |
| `linux_gallery_vulkan_dark_2x.png` | `ui_gallery` | Dark | Linux Vulkan (HarfBuzz) | 2× | 1080×900 | 36.7 | 76.3% | 1.7% | 222 |
| `linux_gallery_vulkan_light_2x.png` | `ui_gallery` | Light | Linux Vulkan (HarfBuzz) | 2× | 1080×900 | 233.7 | 76.4% | 6.4% | 181 |
| `linux_gallery_vulkan_dark_1x.png` | `ui_gallery` | Dark | Linux Vulkan (HarfBuzz) | 1× | 540×450 | 36.7 | 76.4% | 1.7% | 194 |
| `linux_gallery_vulkan_light_1x.png` | `ui_gallery` | Light | Linux Vulkan (HarfBuzz) | 1× | 540×450 | 233.7 | 76.4% | 6.3% | 163 |
| `linux_gallery_vulkan_modal-glass_2x.png` | `ui_gallery` (modal + glass) | Dark | Linux Vulkan (HarfBuzz + Blur/Glass) | 2× | 1080×900 | 17.2 | 77.6% | 0.4% | 164 |
| `linux_gallery_vulkan_modal-glass_1x.png` | `ui_gallery` (modal + glass) | Dark | Linux Vulkan (HarfBuzz + Blur/Glass) | 1× | 540×450 | 17.2 | 77.7% | 0.4% | 150 |

## Cross-Backend & Theme Parity Summary

| Comparison | Exact Match | Within ±3/255 | Diff > 3/255 | Notes |
| --- | ---: | ---: | ---: | --- |
| `ui_gallery` Dark SW 1× vs Metal Bitmap 1× | 99.09% | 99.56% | 0.44% | Sub-pixel AA rounding on rounded-rect SDF corners |
| `ui_gallery` Dark SW 1× vs Metal CoreText 1× | 94.47% | 95.07% | 4.93% | Expected difference from proportional CoreText Helvetica vs 8×16 bitmap font |
| `ui_gallery` Dark SW 1× vs Light SW 1× | 5.10% | 5.10% | 94.90% | Clear dark/light separation (`mean_lum` 37.9 vs 232.9; WCAG AA `contrast=0`) |
| `ui_smoke` Dark SW 1× vs Metal 1× | 98.85% | 98.93% | 1.07% | Triangle & rounded-clip edge AA only |
| `ui_linux_hello` Headless SW vs Xvfb Vulkan 1.0 | 45.15% | 61.60% | 38.40% | Expected: Vulkan renders live cyan triangle + purple `"EMBEDDED SPIR-V"` pill + green `"LIVE VULKAN GPU"` pill vs SW yellow `"HEADLESS MODE"` pill |
| `ui_metal_hello` Frosted Blur 1× vs 2× Retina | — | — | — | Right-edge 90→10% green transition width: **12 phys px (12.00 logical pt)** at 1× vs **22 phys px (11.00 logical pt)** at 2×; synthetic sharp-edge test: `12.00` vs `11.50` logical pt with **0** staircase flat steps (down from 18/28 before LIB-4 fix) |

> Note: `examples/ui_bench` is a throughput benchmark without a screenshot output path and was intentionally not modified.

See [`DEFECTS.md`](DEFECTS.md) for the complete visual QA defect log (all 5 example defects EX-1..5 and all 5 library defects LIB-1..5 are now **FIXED** and visually verified).

## Automated Visual Regression Gate (`docs/screenshots/reference/` + `tools/visual-diff/`)

See [`docs/visual-testing.md`](../visual-testing.md) for the full visual-testing strategy (exact SW goldens in CI vs tolerant GPU diffs).

Every SW headless reference example is byte-for-byte identical across **macOS arm64** and **Linux x86-64** (0/16 cross-host diffs), and `ui_web_gallery` rendered via zero-import browser Wasm (`ui_web_init`/`ui_web_frame(0)`) matches native SW bit-for-bit (`exact=100.00%`, `max_delta=0`). The 16 checked-in reference PNGs and their BLAKE3 manifest live under `docs/screenshots/reference/`:

- **Manifest**: `docs/screenshots/reference/reference.json` (16 entries: `ui_gallery` Dark+Light, `ui_gallery --kit2` Dark+Light+CommandPalette, `ui_studio` Dark+Light, `ui_web/gallery` 640×460, `ui_todo`, `ui_checklist`, `ui_counter`, `ui_motion_lab`, `ui_smoke`, `ui_runner_demo` win1+win2, `ui_metal_hello` SW fallback).
- **CI Test (auto-discovered, zero Node dependency required)**:
  ```sh
  ultrac test --native --lib-dir lib tests/compiler/ui_visual_reference_test.ultra
  ```
  Compiles and runs all 10 examples' `--headless-render` SW paths in-process (macOS Seatbelt + Linux Landlock safe) and asserts exact RGBA BLAKE3, PNG file BLAKE3, byte-for-byte disk match, dimensions, and luminance/histogram sanity, plus zero-import Wasm `ui_web_frame(0)` parity when `node` is present.
- **Updating reference goldens intentionally** (local dev only, never in CI):
  ```sh
  # Option A (pure UltraLang, zero Node):
  UI_VISUAL_UPDATE=1 ultrac test --native --lib-dir lib tests/compiler/ui_visual_reference_test.ultra

  # Option B (Node visual-diff harness — regenerates all 16 PNGs + reference.json + Wasm check):
  sh tools/visual-diff/render-all.sh --ultrac /path/to/ultrac --update
  ```
- **Visual Diff CLI & Self-Contained HTML Report** (`tools/visual-diff/{diff,report}.mjs`, zero external Node deps):
  ```sh
  # Compare any two PNGs with optional heat-map image (exits non-zero if any pixel > --tol):
  node tools/visual-diff/diff.mjs a.png b.png --tol 3 --out /tmp/diff.png

  # Re-render all 16 SW references + Wasm parity and diff against docs/screenshots/reference/:
  sh tools/visual-diff/render-all.sh --ultrac /path/to/ultrac --tol 0 --diff-dir /tmp/vdiff

  # Generate a self-contained side-by-side HTML + JSON triage report (Reference | Actual | Heat-Map):
  sh tools/visual-diff/render-all.sh --ultrac /path/to/ultrac --tol 0 --report /tmp/visual-report
  ```

## Reproduction Commands

### macOS arm64 (SW + Live Apple Metal 1× & 2×)

```sh
# Software & native Metal examples
ultrac build --lib-dir lib -o /tmp/ui_gallery      examples/ui_gallery/main.ultra
ultrac build --lib-dir lib -o /tmp/ui_todo         examples/ui_todo/main.ultra
ultrac build --lib-dir lib -o /tmp/ui_counter      examples/ui_counter/main.ultra
ultrac build --lib-dir lib -o /tmp/ui_checklist    examples/ui_checklist/main.ultra
ultrac build --lib-dir lib -o /tmp/ui_motion_lab   examples/ui_motion_lab/main.ultra
ultrac build --lib-dir lib -o /tmp/ui_runner_demo  examples/ui_runner_demo/main.ultra
ultrac build --lib-dir lib -o /tmp/ui_metal_hello  examples/ui_metal_hello/main.ultra
ultrac build --lib-dir lib -o /tmp/ui_smoke        examples/ui_smoke/main.ultra
ultrac build --lib-dir lib -o /tmp/capture_metal   docs/screenshots/capture_metal.ultra

/tmp/ui_gallery     --headless-render docs/screenshots/ui_gallery
/tmp/capture_metal  docs/screenshots
/tmp/ui_todo        --headless-render docs/screenshots/ui_todo-dark-sw-1x.png
/tmp/ui_counter     --headless-render docs/screenshots/ui_counter-dark-sw-1x.png
/tmp/ui_checklist   --headless-render docs/screenshots/ui_checklist-dark-sw-1x.png
/tmp/ui_motion_lab  --headless-render docs/screenshots/ui_motion_lab-dark-sw-1x.png
/tmp/ui_runner_demo --headless-render docs/screenshots/ui_runner_demo
/tmp/ui_metal_hello --screenshot      docs/screenshots/ui_metal_hello-dark-metal-1x.png
/tmp/ui_smoke       --headless-render docs/screenshots/ui_smoke-dark-sw-1x.png
```

### Linux x86-64 (Docker `debian:bookworm-slim` + Xvfb + Mesa Lavapipe)

```sh
ultrac build --target linux-x86_64 --lib-dir lib -o /tmp/ui_linux_hello examples/ui_linux_hello/main.ultra

docker run --rm --platform linux/amd64 -v /tmp:/work debian:bookworm-slim bash -lc '
  apt-get update -qq && apt-get install -y -qq xvfb libx11-6 libxext6 libvulkan1 mesa-vulkan-drivers >/dev/null
  /work/ui_linux_hello --headless-render /work/ui_linux_hello-dark-sw-1x.png
  xvfb-run -a -s "-screen 0 800x600x24" /work/ui_linux_hello --screenshot /work/ui_linux_hello-dark-x11sw-1x.png
  xvfb-run -a -s "-screen 0 800x600x24" /work/ui_linux_hello --vulkan --screenshot /work/ui_linux_hello-dark-vulkan-1x.png
'
```
