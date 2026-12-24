# UltraLang UI — WebAssembly Browser Host (`examples/ui_web`)

![UltraLang UI 25-Widget Gallery running in Chrome via WebAssembly Canvas 2D](../../docs/screenshots/ui_web_gallery_dark_dpr2.png)

A zero-import WebAssembly browser host for `lib/ui` (`lib/ui/platform/web.ultra`).
The entire UI toolkit — declarative `ui.kit` widgets, layout, theming, spring odometer,
text field editing, scrolling lists, overlays, semantic accessibility log (`UiSemLog`),
and the software RGBA8888 rasterizer (`lib/ui/render/sw.ultra`) — compiles directly to a
standalone `.wasm` binary with **0 imports**, blitted to `<canvas>` via Canvas 2D
`ImageData` (default) or optional WebGL2 (`?renderer=webgl2`), with a visually-hidden
ARIA DOM overlay synced incrementally on `UiSemUpdate` diffs.

## Included Browser Apps

1. **`main.ultra` (`?app=todo`, default, `640×440`)**: Counter + odometer, Dark/Light switch,
   progress bar, filter tabs, `UiTextField`, and scrollable checklist.
2. **`gallery.ultra` (`?app=gallery`, `640×460`)**: Full 25-widget `ui.kit` showcase —
   buttons, icon button, cards, panels, tabs, segmented control, slider, checkbox, radio group,
   switch + compact switch, text field, modal dialog toggle, popover, menu, select, accordion,
   scrolled list, progress bar, meter, spinner, skeleton, rolling odometer, callout, toast stack,
   badges, kbd, avatars, tooltip, Dark/Light toggle, and Tab focus traversal with focus ring.

## Quick Start

```sh
# Build ui_web.wasm + gallery.wasm and start a local HTTP server on :8080
./examples/ui_web/serve.sh
```

Open:
- `http://127.0.0.1:8080/?app=gallery&renderer=webgpu` — 25-Widget Gallery (**WebGPU** instanced SDF/glyph renderer; `?renderer=auto` selects WebGPU with automatic Canvas 2D fallback)
- `http://127.0.0.1:8080/?app=gallery&renderer=2d` — 25-Widget Gallery (Canvas 2D `ImageData`)
- `http://127.0.0.1:8080/?app=gallery&renderer=webgl2` — 25-Widget Gallery (WebGL2)
- `http://127.0.0.1:8080/?app=todo` — Interactive Todo demo
- `http://127.0.0.1:8080/?app=gallery&script=click:58,92;tab;tab` — deterministic synthetic input runner (`move`, `down`, `up`, `click`, `type`, `key`, `tab`, `shifttab`, `wheel`, `a11y_activate`, `a11y_set`, `settle`)

## ARIA Accessibility Bridge

`lib/ui/platform/web.ultra` exposes the live `UiSemLog` / `UiSemUpdate` semantic tree
(`ui_web_a11y_gen`, `ui_web_a11y_changed`, `ui_web_a11y_count`, `ui_web_a11y_role`,
`ui_web_a11y_flags`, `ui_web_a11y_label_ptr/len`, `ui_web_a11y_value_ptr/len`,
`ui_web_a11y_rect`, `ui_web_a11y_focus`, `ui_web_a11y_focus_node`, `ui_web_a11y_activate`,
`ui_web_a11y_scratch_ptr`, `ui_web_a11y_set_value`). `ui_web.js` mirrors all 33 semantic
widgets of the gallery into `#ultra-a11y` with exact ARIA roles (`button`, `checkbox`,
`radio`, `switch`, `slider`, `textbox`, `tab`, `tablist`, `menu`, `menuitem`, `progressbar`,
`heading`, `status`, `dialog`), updates DOM only when `ui_web_a11y_gen()` increments, and
syncs focus/activation/value edits bidirectionally.

## Measured Frame Cost, Frosted Glass & Live Chrome WebGPU Verification (25-Widget Gallery)

The WebGPU path (`lib/ui/render/webgpu.ultra` + `lib/ui/render/shaders_wgsl.ultra`) emits flat
16-byte-aligned GPU instance buffers (43 quads, 259 glyphs, 4 clips, 128×128 R8Unorm atlas)
without running CPU software pixel rasterization. When a modal dialog is open (`layer=1, band=200`),
it applies Metal's LIB-3 z-order rule (all non-modal overlays below the modal scrim, glass ONLY on
the modal panel, modal children & focus ring crisp above) and LIB-4 logical blur radius
(`sigma = 4.5 * max(scale, 1.0)` across 2-pass separable H+V Gaussian blur + frosted tint/rim
composite). Persistent `UiSemUpdate` diff scratch (`ui_sem_diff_into`) eliminates per-frame a11y
allocations, and `ui_web_gpu_dirty_mask` skips redundant GPU instance buffer uploads when unchanged.

| Scenario / Renderer | `ui_web_gpu_frame` (Wasm med) | Wasm + Submit (med) | Dirty-tile skips / Idle |
|---|---:|---:|---:|
| **Chrome WebGPU 2× `1280×920`** (Metal + `--disable-gpu-sandbox`) | **`0.300 ms`** | **`0.400 ms`** | **`0` idle presents / `< 1 µs` idle rAF** |
| **Deno/Metal 1× Dark (`640×460`, base)** | **`0.217 ms`** | **`0.356 ms`** | `40/40` skips |
| **Deno/Metal 2× Dark (`1280×920`, base)** | **`0.171 ms`** | **`0.356 ms`** | `40/40` skips |
| **Deno/Metal 1× Light (`640×460`, base)** | **`0.143 ms`** | **`0.259 ms`** | `40/40` skips |
| **Deno/Metal 2× Light (`1280×920`, base)** | **`0.162 ms`** | **`0.414 ms`** | `40/40` skips |
| **Deno/Metal 1× Dark Modal Glass** (`glass=1`) | **`0.184 ms`** | **`0.701 ms`** | `40/40` skips |
| **Deno/Metal 2× Dark Modal Glass** (`glass=1`) | **`0.146 ms`** | **`0.478 ms`** | `40/40` skips |
| **Deno/Metal 1× Light Modal Glass** (`glass=1`) | **`0.175 ms`** | **`0.442 ms`** | `40/40` skips |
| **Deno/Metal 2× Light Modal Glass** (`glass=1`) | **`0.194 ms`** | **`0.553 ms`** | `40/40` skips |
| Canvas 2D `640×460` (Chrome headless `--disable-gpu`) | `1.700 ms` | `1.800 ms` | `0` idle presents |
| Canvas 2D `1280×920` (Chrome headless `--disable-gpu`, 2×) | `2.300 ms` | `2.400 ms` | `0` idle presents |

Headless Chrome WebGPU launch flags on macOS Apple Silicon:
```sh
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
  --headless=new --enable-unsafe-webgpu --use-angle=metal --disable-gpu-sandbox \
  "http://127.0.0.1:8080/?app=gallery&renderer=webgpu&script=click:128,92"
```
With `--disable-gpu`, `?renderer=auto` falls back cleanly to Canvas 2D in ~`159 ms` (0 console errors).
Pixel parity: Deno/Metal vs CPU SW is **99.28% exact / 99.66% within ±3/255** (Dark) and **98.02% / 99.63%** (Light);
Chrome WebGPU vs Deno/Metal is **93.86% exact / 95.31% within ±3/255** (remaining difference from 1 px CSS canvas border scaling & live spinner phase).
Committed DPR=2 captures include `docs/screenshots/ui_web_gallery_webgpu_{chrome_dark,modal_glass_dark,modal_glass_light,dark,light,interactive}_dpr2.png`.

## Native Headless Parity & Screenshots

Both apps build natively and print exact frame-0 BLAKE3 checksums matching Wasm bit-for-bit:

```sh
ultrac build --native examples/ui_web/gallery.ultra --lib-dir lib -o /tmp/ui_web_gallery
/tmp/ui_web_gallery --headless-render /tmp/gallery_frame0.png
```

Committed visual captures live under `docs/screenshots/ui_web_*.png` (Todo dark/interactive/light/native and 25-Widget Gallery dark/light/interactive/native). Note that the browser host renders via the pure-UltraLang SW rasterizer (`8×16` bitmap font scaled 2× nearest-neighbor on Retina displays) rather than native macOS CoreText vector typography.
