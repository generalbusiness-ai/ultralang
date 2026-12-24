# UltraLang UI — WebAssembly Browser Host (`examples/ui_web`)

![UltraLang UI running in Chrome via WebAssembly Canvas 2D](screenshot.png)

A zero-import WebAssembly browser host for `lib/ui` (`lib/ui/platform/web.ultra`).
The entire UI toolkit — declarative `ui.kit` widgets, layout, theming, spring odometer,
text field editing, scrolling checklist, and the software RGBA8888 rasterizer
(`lib/ui/render/sw.ultra`) — compiles directly to a standalone `.wasm` binary with
**0 imports**, blitted to `<canvas>` via Canvas 2D `ImageData` (default) or optional
WebGL2 (`?renderer=webgl2`).

## Quick Start

```sh
# Build examples/ui_web/ui_web.wasm and start a local HTTP server on :8080
./examples/ui_web/serve.sh
```

Or run the two commands manually:

```sh
ultrac build --target wasm examples/ui_web/main.ultra --lib-dir lib -o examples/ui_web/ui_web.wasm
python3 -m http.server 8080 --directory examples/ui_web
```

Open:
- `http://127.0.0.1:8080/` — Canvas 2D `ImageData` blit (default)
- `http://127.0.0.1:8080/?renderer=webgl2` — WebGL2 `texImage2D`/`texSubImage2D` fullscreen triangle blit
- `http://127.0.0.1:8080/?script=click:142,98;type:Ship%20Wasm%20UI;key:Enter;settle;move:142,98` — optional synthetic input script (`move`, `down`, `up`, `click`, `type`, `key`, `wheel`, `settle`) for deterministic visual testing

Visual captures (DPR=2 Canvas 2D dark, post-interaction dark, WebGL2 light, and native `--headless-render` parity) live under `docs/screenshots/ui_web_*.png`.

## Native Headless Parity

The same `main.ultra` builds natively and prints the frame-0 BLAKE3 checksum (and
optionally saves a PNG), matching the Wasm module's frame-0 RGBA8888 pixels bit-for-bit:

```sh
ultrac build --native examples/ui_web/main.ultra --lib-dir lib -o /tmp/ui_web_native
/tmp/ui_web_native --headless-render /tmp/ui_web_frame0.png
```

## Exported Wasm Surface (`0` imports)

| Export | Signature | Role |
|---|---|---|
| `memory` | `WebAssembly.Memory` | Shared linear memory holding the RGBA8888 `UiFramebuffer` |
| `ui_web_init(w, h)` | `(i64, i64) -> i64` | Initialize `UiWebHost` + app state, render frame 0, return RGBA pixel ptr |
| `ui_web_frame(now_ms)` | `(i64) -> i64` | Advance clock, apply queued input/messages, render, return RGBA pixel ptr |
| `ui_web_width()` / `ui_web_height()` | `() -> i64` | Current framebuffer dimensions in pixels |
| `ui_web_pointer(down, x, y, buttons, mods)` | `(i64×5) -> i64` | Pointer move (`0`), down (`1`), up (`2`) |
| `ui_web_key(code, down, mods)` | `(i64×3) -> i64` | Key down (`1`) / up (`0`) with ASCII / DOM control codes |
| `ui_web_wheel(dx, dy)` | `(i64, i64) -> i64` | Scroll wheel / trackpad deltas |
| `ui_web_resize(w, h)` | `(i64, i64) -> i64` | Resize framebuffer & layout viewport |
| `ui_web_damage()` | `() -> i64` | Returns `1` when redraw/present is needed, `0` when idle (skips rAF blit) |
| `ui_web_checksum_ptr()` | `() -> i64` | NUL-terminated 64-char BLAKE3 hex checksum of current framebuffer |
