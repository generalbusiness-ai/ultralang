# UltraLang Browser WebGPU / Canvas 2D E2E Harness (`tools/web-e2e`)

Zero-dependency Node + headless Chrome CDP test runner for `examples/ui_web` (`gallery.ultra`
with all 25 widgets + Kit 2.0 Workspace: `DataTable`, `Tree`, `Combobox`, `CommandPalette`
with LIB-3/LIB-4 frosted glass, plus `main.ultra`).

## Quick Start

```sh
# Compile gallery.wasm & ui_web.wasm automatically with your built ultrac and run all 15 scenarios
node tools/web-e2e/run-chrome.mjs \
  --ultrac /path/to/ultrac \
  --out /tmp/web-e2e-shots \
  --json

# Or reuse already-built .wasm binaries
node tools/web-e2e/run-chrome.mjs \
  --wasm-dir /tmp/wasm-dir \
  --scenario gallery-dark-webgpu,kit2-dark-webgpu,kit2-palette-glass-dark-webgpu \
  --frames 40 \
  --out /tmp/web-e2e-shots
```

Options:
- `--chrome <path>` (or `CHROME_BIN`): override auto-detected Chrome/Chromium binary
- `--wasm-dir <dir>`: directory containing `gallery.wasm` and `ui_web.wasm`
- `--ultrac <path>`: build fresh `.wasm` binaries into a temp dir automatically
- `--scenario <name|csv|all>`: run specific scenarios or all 15 (`--list` shows all names)
- `--frames <N>`: steady-state frame count for `window.__ultraUiMeasure` (default `30`)
- `--idle-ms <ms>`: idle window asserting `idlePresentsDelta == 0` (default `1200`)
- `--out <dir>`: write DPR=1 and DPR=2 canvas PNG screenshots
- `--json`: emit structured JSON summary

## Verified Headless Chrome WebGPU Flag Matrix (macOS Apple Silicon & Linux)

Finding a working headless Chrome WebGPU flag set on no-display macOS sessions is non-trivial.
Tested directly on macOS Apple M4 Pro with Google Chrome (`--headless=new`):

| Platform | Flag Combination | `requestAdapter()` | `requestDevice()` | Canvas Pixels | Notes |
|---|---|---|---|---|---|
| **macOS (recommended)** | `--headless=new --enable-unsafe-webgpu --use-angle=metal --disable-gpu-sandbox` | **OK (`bgra8unorm`)** | **OK (Metal HW)** | **Live hardware WebGPU** | **0 console errors, ~0.30 ms Wasm / ~0.40 ms submit at DPR=2** |
| macOS (SwiftShader+Vulkan) | `--headless=new --enable-unsafe-webgpu --enable-features=Vulkan --use-angle=swiftshader --enable-unsafe-swiftshader --disable-gpu-sandbox` | OK (`bgra8unorm`) | OK (SW) | Software WebGPU | Viable fallback if Metal sandbox fails |
| macOS (SwiftShader ANGLE) | `--headless=new --enable-unsafe-webgpu --use-gl=angle --use-angle=swiftshader --enable-unsafe-swiftshader` | OK | Unreliable / falls back | Canvas 2D via `?renderer=auto` | `requestDevice()` can stall under macOS GPU sandbox |
| macOS (FAIL — hangs) | `--headless=new --enable-unsafe-webgpu --use-gl=angle --use-angle=metal` (without `--disable-gpu-sandbox`) | **HANGS** | — | — | Waiting on WindowServer/GPU sandbox; **do not use** |
| macOS (FAIL — no device) | `--headless=new --enable-unsafe-webgpu --enable-features=Vulkan --use-angle=metal` | OK | `dev=false` | — | Metal + Vulkan feature conflict |
| macOS (CPU fallback test) | `--headless=new --disable-gpu` | `null` | — | **Canvas 2D** | Used for `gallery-auto-fallback` (`~159 ms` instant fallback) |
| **Linux CI (no GPU)** | `--headless=new --enable-unsafe-webgpu --enable-features=Vulkan --use-angle=swiftshader --enable-unsafe-swiftshader --disable-gpu-sandbox` | Expected OK (Lavapipe/SwiftShader) | Expected OK | Software WebGPU | Untested on Linux runner without Chrome; fallback `--disable-gpu` always tests Canvas 2D |

## What Each Run Asserts

1. **Zero console errors/warnings** and zero uncaught exceptions or WebGPU validation errors.
2. **Exact renderer selection** (`WebGPU` vs `Canvas 2D`), including `?renderer=auto` choosing WebGPU when available and falling back to Canvas 2D under `--disable-gpu`.
3. **Non-blank canvas screenshots** at DPR=1 and DPR=2 (`--out <dir>`).
4. **Performance & idle invariants**: `gpuProbeMs`, `wasmMedianMs`, `totalMedianMs`, `idleStartDamage == 0`, `idlePresentsDelta == 0`, `idleRafCpuUs`, and WebGPU dirty-tile `skippedUploads > 0`.
5. **ARIA Semantic DOM parity**: minimum node count plus required roles (`table`, `columnheader`, `row`, `tree`, `treeitem`, `combobox`, `listbox`, `option`, `dialog`, `button`, `switch`, `checkbox`, `slider`, `tab`, `textbox`) and key labels across Kit 1.0 and Kit 2.0.
