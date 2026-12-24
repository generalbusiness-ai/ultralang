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
- `http://127.0.0.1:8080/?app=gallery` — 25-Widget Gallery (Canvas 2D)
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

## Measured Headless Chrome Frame Cost (25-Widget Gallery)

Measured via Chrome CDP (`--headless=new --disable-gpu`, 30 rAF frames + 2,000 ms idle):

| Configuration | `ui_web_frame` (Wasm median / mean) | Total rAF (Wasm + blit median / mean) | Idle presents over 2,000 ms |
|---|---:|---:|---:|
| `640×460` Canvas 2D (DPR 2 CSS) | `1.70 ms` / `2.29 ms` | `1.80 ms` / `2.34 ms` | **`0`** (`damage == 0`) |
| `1280×920` Canvas 2D (2× backing) | `2.30 ms` / `2.70 ms` | `2.40 ms` / `2.80 ms` | **`0`** (`damage == 0`) |

## Native Headless Parity & Screenshots

Both apps build natively and print exact frame-0 BLAKE3 checksums matching Wasm bit-for-bit:

```sh
ultrac build --native examples/ui_web/gallery.ultra --lib-dir lib -o /tmp/ui_web_gallery
/tmp/ui_web_gallery --headless-render /tmp/gallery_frame0.png
```

Committed visual captures live under `docs/screenshots/ui_web_*.png` (Todo dark/interactive/light/native and 25-Widget Gallery dark/light/interactive/native). Note that the browser host renders via the pure-UltraLang SW rasterizer (`8×16` bitmap font scaled 2× nearest-neighbor on Retina displays) rather than native macOS CoreText vector typography.
