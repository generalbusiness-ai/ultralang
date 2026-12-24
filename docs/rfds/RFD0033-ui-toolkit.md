# RFD 0033: Pure-UltraLang Native GUI Toolkit (`lib/ui/`)

- **Status:** Draft (Design & Parity Specification; M1 macOS foundation starting in parallel)
- **Authors:** UltraLang Team
- **Date:** 2026-12-24
- **Related:** RFD 0025 (Scalar Call Effects), RFD 0028 (Struct Layout Control), RFD 0029 (`Result`/`Option`), RFD 0030 (Payload Enums), RFD 0031 (Metal/PTX GPU Backends), RFD 0032 (Dynamic FFI)
- **Reference Implementation:** Blood Lang `pkg/ui/` (`https://github.com/anomalyco/blood`, audited at `5f7f56eba52d`, 2026-12-24)

---

## 1. Motivation & Design Goals

UltraLang already ships a self-hosted native compiler targeting macOS ARM64, Linux x86-64/ARM64/RISC-V, Windows, and Wasm/WASI, first-class `f32`/`f64`, C-ABI struct layout control (`RFD0028`), payload enums (`RFD0030`), O(1) jump-table `match`, dynamic FFI (`RFD0032`), opt-in dynamic Linux ELF64 (`bd04f3d`), and live Apple Metal / CUDA GPU execution (`RFD0031`). What is missing is a first-class, idiomatic, native GUI toolkit under `lib/ui/`.

This RFD specifies a feature-complete, idiomatic UltraLang port of **Blood Lang's `pkg/ui/`** architecture, adapted to UltraLang's strict engineering invariants:

1. **100% Pure UltraLang (`check-source.sh` compliant):** Zero tracked `.c`, `.m`, `.rs`, or `.py` files, and zero external C/Xcode/Clang toolchain required to build or run GUI apps. Platform frameworks (`AppKit`, `Metal`, `QuartzCore`, `CoreText`, `CoreGraphics` on macOS; `X11`/`Wayland`, `FreeType`/`HarfBuzz`/`Vulkan` on Linux) are loaded dynamically at runtime via `dl_open`/`dl_sym`/`ffi_call`.
2. **Zero-Overhead Isolation:** Non-UI programs and compiler benchmarks (`bench/index/`) MUST incur **0 bytes** of binary size, **0 KiB** of RSS, and **0** `extern` overhead when `lib/ui` is not imported.
3. **Headless-First & Effect-Checked Purity:** Core layout, retained slab diffing, spring motion, hit-testing/routing, text editing, accessibility diffing, and software rasterization compile without `io` (`effects(pure)` or `effects(read,write,alloc)`), enabling deterministic offscreen tests in `ultra test --aot --verify-opt` with no display server.
4. **Software Fallback + GPU Acceleration:** A pure-UltraLang RGBA8 software rasterizer guarantees immediate bringup, deterministic pixel-checksum CI, and headless rendering everywhere; an Apple Metal backend (`std/gpu/metal` + runtime-compiled MSL) delivers 120 Hz hardware acceleration on macOS with the exact same instanced draw-list ABI.
5. **Zero-Allocation Warm Frames:** Pre-sized SoA slabs and frame-scoped style interning mirror Blood's `@budget(max_heap_allocs: 0)` warm-frame discipline.

---

## 2. Reference Study: Blood Lang `pkg/ui/`

Blood Lang's official GUI toolkit lives in **`https://github.com/anomalyco/blood`** under **`pkg/ui/`** (audited at commit `5f7f56eba52d`, 2026-12-24). *(Note: Anomaly also maintains a separate Rust UI framework, `anomalyco/rune`, with similar principles; this RFD targets Blood's `pkg/ui/` specifically.)*

### 2.1 Scale & Subsystem Inventory

`pkg/ui/` totals **289,819 LOC across 417 files** (**152,943 production LOC** across 267 files + **136,876 test/smoke LOC** across 150 files):

| Subsystem (`pkg/ui/...`) | Prod Files | Prod LOC | Test Files | Test LOC | Role |
|---|---:|---:|---:|---:|---|
| `(root)` (`ui.blood`, `view.blood`, `step.blood`, `app.blood`, `canvas.blood`, `a11y.blood`, `interaction.blood`, `layers.blood`, `menu.blood`, `editor.blood`, `choice.blood`, `theme_scope.blood`) | 24 | 17,330 | 85 | 81,076 | Core types, MVU `Scene`/`View`, 4-phase step loop, vector canvas, a11y, key routing, overlay layers, native menus, shared editor, themed scopes, C ABI headers |
| `slab/` (`slab`, `layout`, `motion`, `memo`, `memo_layout`, `fenwick`, `field`, `rev`) | 8 | 7,130 | — | — | Flat SoA retained node slab (`Decl`/`Laid`/`Shown`), flex/grid/scroll layout kernel, FLIP/style spring tracks, subtree memoization, Fenwick virtual list (`VList`), revision stamps |
| `gpu/` (`abi`, `encode`, `clip_index`, `paint_rect`, `paint_text`, `render_queue`) | 6 | 3,426 | — | — | `@repr(C, nopad)` GPU instance structs, 2-layer + 8-bit DrawBand encoder (`encode_gpu`), SIMD clip interning, local paint marks, fence/lease render queue |
| `window/` (`core`, `shell`, `run`, `caps`, `display`, `live_box`, `reserve`, `surface`, `wayland`) | 9 | 4,973 | 1 | 57 | Event wire codes, in-process `Window` handle, `ui.run` event loop, 18 capability bits, display metrics, live-resize relayout pool, slab capacity reservation |
| `host/` (`abi`, `layout`, `text`) | 3 | 2,109 | — | — | 59-function unified `WindowHost` ABI, host-backed layout & UTF-8 grapheme/line-wrapping text shaping |
| `routing/` (`authority`, `ephemera`, `overscroll`, `projection`, `routes`) | 5 | 3,666 | — | — | Generational hit-target authority, hover/focus/press/caret/preedit/scroll ephemera, edge-stretch overscroll physics, frame commit & projection, displayed-frame pick latch |
| `motion/` (`motion`, `spring`, `tokens`, `track`, `style`, `size`, `book`, `morph`) | 8 | 1,852 | — | — | Closed-form damped harmonic spring (`Segment`/`Pose`), 12 canonical motion tokens, virtual `Clock` (pause/scale/step), rubber-banding, cross-frame morph handoff |
| `kit/` (25 widgets) | 25 | 3,459 | 10 | 4,041 | Reusable themed controls: accordion, avatar, badge/kbd, button/icon_button, card, checkbox, dialog, divider, drawer, feedback (callout/toast/empty_state/tooltip), menu, popover, progress/meter/spinner, radio, rolling_number, segments, select, skeleton, slider, surface/panel, switch, tabs, toast queue, tooltip state |
| `tokens/` (`theme`, `spec`, `theme_table`, `dtcg`, `bidi`, `text`, `measure`, `rich_text`, `keys`, `area`, `cell_bits`) | 13 | 6,420 | 7 | 4,193 | OKLCH/sRGB Dark & Light themes, WCAG 2.1 contrast helpers, DTCG JSON token compiler, UAX #9 bidi, grapheme-width wrapping/truncation, `Pt64` rich-text layout |
| `field/` & `text/` | 10 | 1,812 | — | — | Single-line `TextField` (undo/redo up to 1 MiB, selection, IME preedit, clipboard, bidi caret hit-testing), shared `edit_core`, text width measurement cache, soft breaks |
| `inspect/` (`tape`, `test`, `audit`, `layout_lint`, `metrics`) | 5 | 3,062 | — | — | Headless `FakeShell` + `OutlineText` + `Tape` deterministic replay, post-encode pane/text-overflow auditor, `LayoutLintConfig` structural/contrast linter, frame latency histograms |
| `app/` (`runner`, `sinks`, `spec`) | 4 | 3,458 | 3 | 3,248 | Multi-window declarative `Runner` + `Shell` (`window`, `on_close`, `on_change`, `on_quit`, `every`, `at`, `fd`, `frame`) |
| Pure kernels (`authority/`, `doc/`, `handoff/`, `render_plan/`, `session/`, `inbox/`) | 25 | 3,135 | 6 | 3,570 | Generational `ControlRegistry` & `DisplayedLatch`, versioned multi-pane `Document` + selection remapping, binary state handoff, texture/fence `LeaseTracker`, wakeups, async ticket inbox |
| `desktop/` (`desktop`, `cred`, `memory`, `system`, `mac/`, `win/`, `darwin/`) | 13 | 5,177 | 5 | 3,230 | Optional desktop services: open/save file dialogs, dock badge, URL launch, reveal-in-finder, notifications, clipboard file-URLs/PNG, macOS Keychain credentials |
| `examples/` (`checklist`, `smoke`, `settings_profile`, `motion_lab`) | 5 | 1,835 | 3 | 1,257 | Runnable showcase apps including `--headless-render out.png` pixel verification |
| `mac/` (`shell_mac.m`, `metal_mac.m`, `a11y_mac.m`, `shaders.metal.inc`, `ui_types.h`) | 11 | 16,747 | 1 | 4,577 | Native macOS host (ObjC-ARC + Metal + AppKit + CoreText + NSAccessibility) |
| `linux/` (`shell_linux.c`, `wgpu_linux.c`, `wayland_linux.c`, `x11_linux.c`, `text_linux.c`, `a11y_linux.c`, `shaders.wgsl.inc`) | 21 | 15,638 | 2 | 658 | Native Linux host (C23 + Wayland xdg/layer-shell + X11/XCB fallback + wgpu-native v29 Vulkan + HarfBuzz/FreeType/Fontconfig) |
| `win/` (`shell_win.c`, `d3d12_win.c`, `text_win.c`, `uia_win.c`, `shaders.hlsl`) | 9 | 14,797 | 3 | 3,163 | Experimental Windows host (C23 + Win32/DirectComposition + D3D12 + DirectWrite + IMM32 + UIA) |
| Non-desktop targets (`android/`, `ios/`, `web/`, `terminal/`) | 63 | 36,952 | 23 | 27,806 | Android NDK/Vulkan/JNI, iOS UIKit, Web Canvas/WebGL JS host, embeddable Kitty-protocol terminal widget |
| **TOTAL** | **267** | **152,943** | **150** | **136,876** | **289,819 total LOC** |

> **Key Insight:** Strip away the 58k LOC of C/ObjC/Java/JS platform glue (`mac/`, `linux/`, `win/`, `android/`, `ios/`, `web/`) and the 16.7k LOC embeddable terminal emulator (`terminal/`), and Blood's **entire cross-platform retained UI engine, layout solver, GPU encoder, motion system, text/field engine, 25 widgets, theming, a11y, multi-window runner, and headless test harness is ~58k production LOC of pure language code.**

### 2.2 Blood Architecture Deep-Dive

1. **App Authoring Style (Elm-style MVU — `pkg/ui/README.md`, `pkg/ui/examples/checklist.blood`):**
   - Pure-ish `draw(state, mut view)` builds the frame's node tree; `on(mut state, msg, cmds) -> cmds` handles typed `Msg` values and emits asynchronous `Effect` commands (`send`, `after`, `focus`, `animate`, `quit`, `fullscreen`, `set_enabled`, `revoke`, `retire`).
   - Single-window apps call `ui.run(title, w, h, init_state, draw, on)` (`pkg/ui/window/run.blood`); multi-window apps use `ui.app.Runner` + `ui.app.Shell` (`pkg/ui/app/runner.blood`, `pkg/ui/app/sinks.blood`).
   - Every node carries an **order-sensitive 64-bit hierarchical `Id`** (`pkg/ui/ui.blood`: `rotl64(parent, 13) ^ avalanche(tag, wyhash(name))`, distinct domain tag for indexed children `Id.index`). Stable IDs preserve focus, hover, scroll offsets, and mid-flight FLIP/style springs across frames.

2. **Retained 4-Phase Frame Engine (`pkg/ui/slab/slab.blood`, `layout.blood`, `motion.blood`, `step.blood`, `routing/projection.blood`):**
   - **Phase 1 — Declare (`Decl`):** `View` writes flat parallel SoA arrays (node kind, parent/sibling/child links, `Id`, `Box`, frame-scoped 4-byte `StyleId` via open-addressed interning, text byte buffer, click/key/input bindings). Unchanged subtrees can replay cached slabs via `begin_memo`/`end_memo` or `col_rev`/`row_rev` (`pkg/ui/slab/memo.blood`).
   - **Phase 2 — Layout (`Laid`):** Bottom-up intrinsic measurement + top-down constraint placement (`place` / `place_frame` in `pkg/ui/slab/layout.blood`) supporting `Sizing.{Fill, Hug, Fixed(pt)}`, `Row`, `Col`, `Stack`, `Scroll`, `Grid` (`Fixed`/`Fr`/`Auto` tracks), and Fenwick-tree virtualized `VList` (`1/64 pt` fixed-point `i64` units, O(log N) seek/update in `pkg/ui/slab/fenwick.blood`).
   - **Phase 3 — Commit / Motion (`Shown`):** Retargets closed-form damped harmonic spring tracks (`Tracks` in `pkg/ui/slab/motion.blood`) for FLIP `X`/`Y`, `W`/`H`, `Alpha`, `Scale`, `Rotation`, colors, and exit ghosts (`fade_enter`/`fade_exit`), plus `paint_live` for time-drifting canvas strokes (`Drift.{Slide, Fill, Spin}`) without re-running `draw` (`FrameKind.Paint` fast path!).
   - **Phase 4 — Encode & Present (`FrameBuffers` → `WindowHost`):** `encode_gpu` (`pkg/ui/gpu/encode.blood`) emits flat GPU instance arrays split into **2 layers** (base + `Style.overlay: true`) and **ascending 8-bit DrawBands (`0..255`)** preserving `quad -> tri -> image -> stroke -> icon -> glyph` painter order per overlapping AABB, with rounded-rect clip deduplication (`ClipIndex`).

3. **Unified GPU ABI & Shaders (`pkg/ui/gpu/abi.blood`, `pkg/ui/mac/ui_types.h`, `pkg/ui/mac/shaders.metal.inc`):**
   - **7 fixed C-ABI structs:** `QuadInst` (80 B: rect, clip, kind, flags, f16x4 radii/border/fill/second_ink/shadow), `GlyphInst` (32 B), `StrokeInst` (64 B: quadratic Bézier/arc SDF strokes with caps & feathering), `TriInst` (64 B: vertex-colored triangles with optional sharp shared-edge flags), `ImageInst` (64 B: textured quads + external texture slots), `TextRun` (64 B: host-shaped text runs with fractional `shift` for smooth spring motion), `IconRun` (48 B: SF Symbols / file icons / emoji).
   - **5 ancillary ABI structs:** `ClipRect` (32 B: rect + per-corner radii), `HostEvent` (24 B: kind, mods, a, b, t_ns), `DisplayMetrics` (64 B), `A11yNode` (64 B), `ImeCursor` (32 B).
   - **11 Metal shader entry points (`shaders.metal.inc`):** `quad_vs`/`quad_fs` (rounded rect, squircle, capsule, border, drop shadow, 2-stop gradient, Liquid Glass rim), `tri_vs`/`tri_fs`, `glyph_vs`/`glyph_fs`/`color_glyph_fs`/`icon_fs`, `stroke_vs`/`stroke_fs`, `image_vs`/`image_fs`, `vs_fullscreen`/`fs_blur` + `vs_frosted`/`fs_frosted` (2-pass frosted overlay blur, max 8 per frame).

4. **Unified 59-Function `WindowHost` ABI (`pkg/ui/ui_host_abi.h`, `pkg/ui/ui_host_abi_gen.h`, `pkg/ui/host/abi.blood`):**
   - Lifecycle (`open`, `close`, `adopt`, `set_visible`, `set_title`, `set_theme`, `set_window_level`, `set_logical_size`, `set_min_size`, `toggle_fullscreen`), input (`poll`, `poll_live`, `wait`, `post_event`, `set_cursor`, `set_overlay_hits`, `register_hotkey`, `watch_fd`), presentation (`present_frame`, `gpu_fence`, `screenshot`, `read_pixels`, `reload_shaders`), resources (`font`, `font_metrics`, `font_features`, `measure_text`, `field_offsets`, `image`, `image_release`, `upload_external_pixels`, `clear_external_texture`, `evict_icon`), platform integration (`clipboard_read`/`write`, `display_at_pointer`/`window_display`, `ui_scale`, `haptic`, `set_glass`, `a11y_update`/`announce`, `set_ime_cursor`/`ime_preedit`/`ime_commit`), and capability discovery (`capabilities` bitmask with 15 active + 3 reserved `UI_CAP_*` flags).

5. **Documented Blood Dependencies & Platform Gaps (`pkg/ui/README.md`, `pkg/ui/AGENTS.md`, `pkg/ui/linux/AGENTS.md`):**
   - **External toolchains required by Blood:** Xcode CLT 16.3+ (macOS), Clang 19+ & `wgpu-native` v29 & Wayland/XCB/xkbcommon/FreeType/HarfBuzz/Fontconfig dev packages (Linux; `wgpu-native` defaults to 128 MiB + 64 MiB GPU pools unless patched from source), Win32/D3D12/DirectWrite SDK (Windows).
   - **Known Blood limits:** Left mouse button only on desktop; `frost`/`glass` macOS-only (≤ 8 frosted nodes/frame); `v.canvas` capped at 256 strokes & 128 tris; Linux lacks AT-SPI a11y, Wayland IME (`text-input-v3`), horizontal scroll, and antialiased triangle edges; `ui.desktop` returns `Unsupported` on Linux.

---

## 3. Idiomatic UltraLang Design (`lib/ui/`)

### 3.1 Mapping Blood Concepts to UltraLang Language Features

UltraLang intentionally omits closures, user-defined generics, and trait objects in favor of simple, fast, statically checked primitives. Every Blood `pkg/ui` idiom maps cleanly onto UltraLang features already live on `origin/main`:

| Blood Feature | UltraLang Idiom (`origin/main`) | Rationale & Benefits |
|---|---|---|
| Closure container blocks `v.col("k", box) { mut v => ... }` | Explicit balanced `ui_col_begin(v, "k", box)` / `ui_col_end(v)` (mirrors Blood's own `open_col`/`end`) | Zero closure capture overhead, zero heap allocs, deterministic scope stack; debug/strict checks catch unbalanced `begin`/`end`. |
| Generic `View<Msg>` / `Scene<Msg>` / `Cmds<Msg>` | Concrete `UiView` / `UiScene` / `UiCmds` carrying `i64` action tags + optional `i64` payload word (`UiMsg { tag: i64, arg0: i64, arg1: i64 }`), OR user payload `enum` (`RFD0030`) mapped via helper | Zero monomorphization bloat; `match msg.tag` lowers directly to **O(1) PC-relative jump tables (`584e075`)**; zero heap alloc per event! |
| Trait `App<Msg>` / `Backend` / `TextSystem` | Function-pointer vtable struct (`fn_ref` + `call_ind`, `0..4` args) for `UiBackendVtable` and `UiTextVtable` | Supports swapping `UiFakeShell`, `UiSwBackend`, `UiMetalBackend`, `UiLinuxBackend` with zero conditional compilation and clean separation of `effects(...)`. |
| Algebraic `needs { ui.WindowHost }` | Explicit `effects(...)` contracts (`RFD0025`): core modules require `effects(pure)` or `effects(read,write,alloc)`; ONLY `platform/*` and `render/metal.ultra` take `effects(read,write,alloc,io)` | Compiler statically rejects any accidental `io` or FFI call inside layout, motion, hit-testing, or widget builders. |
| `@repr(C, nopad)` + `simd<f32, 4>` GPU structs | `struct(align(16), size(80)) C UiQuadInst` + `f32` fields (`b3d9d35`) + `comptime assert size_of(...) == ... && offset_of(...) == ...` (`RFD0028`) | Compile-time verified C/Metal ABI layout with zero hand-maintained C headers; `f16` colors packed via pure `f32_to_f16` helpers into `u16` pairs (or `u32` packed half2). |
| `Option<T>` / `fails { Error }` | Built-in `Option<T>` / `Result<T, UiError>` (`RFD0029`) + payload `enum UiError` (`RFD0030`) + postfix `?` | Type-safe error propagation; sentinel `UI_NO_NODE = -1` / `UI_NO_KEY = 0` inside hot SoA arrays for zero-boxing speed. |
| `@budget(max_heap_allocs: 0)` | Pre-allocated SoA arrays (`array`/`bytes`/`Vec` reserved via `ui_scene_reserve`) + arena bump-reset per frame (`ui_decl_reset`) + test-mode allocation counter assertion | Warm frames perform zero slab allocations; verified directly in `tests/ui/*_test.ultra`. |

### 3.2 Idiomatic UltraLang App Authoring Example

Compare directly with Blood's Counter app (`pkg/ui/README.md`):

```ultra
use ui

enum CounterMsg { Add = 1, Reset = 2 }

struct CounterState
  count: i64
end

fn counter_draw (st: CounterState, v: ui.UiView) -> i64 effects(read,write,alloc)
  t = ui.theme_dark()
  root_st = ui.style_new()
  ui.style_set_bg(root_st, t.bg)
  ui.style_set_pad_all(root_st, 24.0f32)
  root_id = ui.view_style(v, root_st)

  root_box = ui.box_col(12.0f32)
  root_box.h_kind = ui.SIZE_FILL
  root_box.style = root_id

  ui.col_begin(v, "root", root_box)
    lbl = fmt_i64_prefix("Clicked ", st.count, " times")
    ui.text(v, "count", lbl, ui.STYLE_NONE)

    row_box = ui.box_row(8.0f32)
    ui.row_begin(v, "buttons", row_box)
      ui.button(v, "add", "Add one", CounterMsg.Add, 0)
      ui.button(v, "reset", "Reset", CounterMsg.Reset, 0)
    ui.row_end(v)
  ui.col_end(v)
  return 0
end

fn counter_on (st: CounterState, msg: ui.UiMsg, cmds: ui.UiCmds) -> i64 effects(read,write,alloc)
  match msg.tag
    CounterMsg.Add   => st.count += 1
    CounterMsg.Reset => st.count = 0
    _ => 0
  end
  return 0
end

fn main () -> i64 effects(read,write,alloc,io)
  st = alloc CounterState
  st.count = 0
  cfg = ui.window_cfg("Counter", 320, 160)
  return ui.run(cfg, st, fn_ref(counter_draw), fn_ref(counter_on))
end
```

### 3.3 Core Data Types & Memory Layout

1. **Geometry & Identity (`lib/ui/core.ultra`):**
   - `UiRect { x: f32, y: f32, w: f32, h: f32 }` with `nonneg_f32` (`<= 1.0e30f32`), `contains`, `inset`, `intersect`, `split_left`, `split_top`, `snapped_edge` (rounded in `f64` to match Blood's `0.49999997` fix).
   - `UiId` (`u64`): 64-bit order-sensitive hierarchical hash (`UI_ROOT_KEY = 14695981039346656037`, `UI_NO_KEY = 0`), `ui_id_child(parent, name)`, `ui_id_index(parent, ix)`, zero-alloc wyhash over byte slices.
   - `UiColor`: linear-premultiplied or sRGB RGBA (`r, g, b, a: f32` + `u32` packed `0xRRGGBBAA` helper + `srgb_u8_to_linear` / `linear_to_srgb_u8` / `over_srgb` / `mix_srgb`).

2. **GPU Draw-List ABI (`lib/ui/gpu_abi.ultra`):**
   - Exact RFD0028 `struct(align(16), size(N)) C` definitions matching Blood's `mac/ui_types.h` byte-for-byte (with `comptime assert` guards on every `size_of`, `align_of`, and `offset_of`):
     - `UiQuadInst` (`80 B`, align 16): `rect[4]: f32`, `clip[4]: f32`, `kind: u32`, `flags: u32`, `radii_f16[4]: u16`, `border_f16[4]: u16`, `fill_f16[4]: u16`, `second_ink_f16[4]: u16`, `shadow_f16[4]: u16`.
     - `UiGlyphInst` (`32 B`, align 8): `pos[2]: f32`, `color_f16[4]: u16`, `size_f16[2]: u16`, `uv_pos_f16[2]: u16`, `uv_size_f16[2]: u16`, `clip_ix: u32`.
     - `UiStrokeInst` (`64 B`, align 16), `UiTriInst` (`64 B`, align 16), `UiImageInst` (`64 B`, align 16), `UiTextRun` (`64 B`, align 16), `UiIconRun` (`48 B`, align 16), `UiClipRect` (`32 B`, align 16).
   - `UiFrameBuffers`: flat growable `bytes`-backed typed buffers for quads, tris, icons, text runs, text UTF-8 pool, strokes, images, and clips — shared directly by **both** the software rasterizer and the Metal GPU renderer (zero format conversion!).

3. **Dual Rendering Pipeline (Software Rasterizer + Metal GPU):**
   - **Software Rasterizer (`lib/ui/render/sw.ultra`, `effects(read,write,alloc)`):**
     - Renders `UiFrameBuffers` directly into a `UiFramebuffer` (`width`, `height`, `stride`, `scale`, RGBA8/BGRA8 `bytes` pixel buffer).
     - Supports solid & rounded-rect SDF quads (analytic AA coverage), borders, drop shadows (fast separable box/Gaussian approximation), 2-stop gradients, clip rects + rounded clip masks, vertex-colored triangles (half-space rasterizer), quadratic Bézier/arc strokes, nearest/bilinear image blits, and bitmap/atlas glyph blits with sRGB-correct Porter-Duff `source-over` alpha blending.
     - Used in M1–M2 for immediate cross-platform bringup, headless PNG golden tests, and fallback when GPU initialization fails.
   - **Apple Metal Renderer (`lib/ui/render/metal.ultra`, `effects(read,write,alloc,io)`):**
     - Builds on `lib/std/gpu/metal.ultra` (`5245608`) and `dl_open`/`ffi_call` (`1f8c0e7`).
     - Extends `std/gpu/metal` with **render-pipeline primitives** (`MTLRenderPipelineDescriptor`, `newRenderPipelineStateWithDescriptor:error:`, `CAMetalLayer`, `nextDrawable`, `MTLRenderPassDescriptor`, `renderCommandEncoderWithDescriptor:`, `drawPrimitives:vertexStart:vertexCount:instanceCount:`, `presentDrawable:`, plus offscreen `MTLTexture` + `getBytes:bytesPerRow:fromRegion:mipmapLevel:` readback).
     - Compiles embedded MSL shader source at runtime via `newLibraryWithSource:options:error:` (mirroring Blood's `shaders.metal.inc`: `quad`, `tri`, `glyph`, `color_glyph`, `stroke`, `image`, `blur`/`frosted`), with zero Xcode CLI dependency and macOS kernel shader-cache warmup (~1.2 ms warm).
     - Optional compute-accelerated paths can also emit kernels directly via UltraLang's `--target metal` (`lib/compiler/metal.ultra`).

---

## 4. Multi-Platform Strategy & FFI ABI Prerequisites

### 4.1 Platform Tiering

| Tier | Target | Window & Event Host | Text & Fonts | Renderer | Dynamic Loading |
|---|---|---|---|---|---|
| **Tier 1 (M1–M4)** | **`macos-arm64`** | AppKit (`NSApplication`, `NSWindow`, `NSView`, `NSEvent`, `NSCursor`, `NSPasteboard`, `NSMenu`) via `libobjc.A.dylib` + `AppKit.framework` | CoreText (`CTFont`, `CTLine`, `CTRun`) + CoreGraphics glyph atlas (+ built-in 8×16/SDF fallback font for headless) | M1: `UiFramebuffer` → `CGBitmapContext`/`CALayer.contents` (software rasterizer); M2+: `CAMetalLayer` + runtime MSL Metal pipelines | Mach-O `LC_DYLD_CHAINED_FIXUPS` (`1f8c0e7`, already live) |
| **Tier 2 (M1–M4)** | **`linux-x86_64`** | M1–M2: X11 (`libX11.so.6` / `libxcb.so.1`) + `XPutImage`/MIT-SHM; M4: Wayland (`libwayland-client.so.0` + `libxkbcommon.so.0`, xdg-shell + layer-shell) | M1–M2: Built-in bitmap/TrueType or `libfreetype.so.6` + `libfontconfig.so.1`; M3+: `libharfbuzz.so.0` shaping | M1–M3: Pure-Ultra software rasterizer (`render/sw.ultra`); M4: `libvulkan.so.1` (or optional `libwgpu_native.so`) | Opt-in dynamic ELF64 (`bd04f3d`, already live) |
| **Tier 3 (M4+)** | **`windows-x86_64` / `arm64`** | Win32 (`user32.dll`, `gdi32.dll`, `imm32.dll`) | DirectWrite (`dwrite.dll`) | Software DIB (`StretchDIBits`) → D3D12/DXGI (`d3d12.dll`, `dxgi.dll`) | Future PE dynamic FFI (`LoadLibraryA`/`GetProcAddress`) |
| **Headless (All)** | **All 10 targets incl. `wasm`** | `UiFakeShell` (in-memory event queue + frame capture) | `UiOutlineText` (deterministic fixed/fractional metrics) + embedded bitmap font | `render/sw.ultra` (pure RGBA8 buffer) | Zero FFI (`effects(read,write,alloc)`) |

### 4.2 Critical Compiler / FFI Prerequisite: Floating-Point HFA & ObjC Callbacks

> **CRITICAL ENGINEERING FINDING:** Auditing `lib/compiler/arm64.ultra` and `lib/compiler/x86_64.ultra` on `origin/main` (`a263899`) shows that `ffi_call` (`bid = 253`) currently passes **only integer/pointer registers** (`x0..x7` on ARM64; `rdi..r9` + stack on x86-64) and returns `x0`/`rax`.

Driving macOS AppKit / CoreGraphics / CoreText directly from pure UltraLang without `.m` shims hits **two ABI boundaries**:

1. **FP / HFA Arguments & Returns (AAPCS64 `d0..d7` / SysV `xmm0..xmm7`):**
   - `-[NSWindow initWithContentRect:styleMask:backing:defer:]` takes `NSRect` (`struct { f64 x, y, w, h; }`) — an ARM64 Homogeneous Floating-Point Aggregate (HFA) passed in **`d0..d3`**, NOT `x2`!
   - `-[NSWindow frame]`, `-[NSEvent locationInWindow]`, `-[NSScreen backingScaleFactor]`, `CTFontCreateWithName`, `CTLineGetTypographicBounds`, and `CGRect`/`CGPoint`/`CGSize` all pass/return `f64` in `d0..d3`.
   - **Solution (RFD0032 Slice 2 — ~80 LOC in `ir.ultra` + `arm64.ultra` + `x86_64.ultra`):** Add `ffi_call_fp(fn_ptr, int_args_ptr, n_int, fp_args_ptr, n_fp, out_fp_ptr) -> i64` (loads up to 8 GPRs + up to 8 `f64` FPRs `d0..d7`/`xmm0..xmm7`, invokes `fn_ptr`, stores `d0..d3` return values into `out_fp_ptr` and returns `x0`/`rax`). Single uniform primitive covers **100% of AppKit, CoreGraphics, CoreText, QuartzCore, and Metal `objc_msgSend` signatures** (including `NSRect` HFA returns and `MTLClearColor`!).
2. **Foreign-to-UltraLang Callbacks (ObjC `IMP` / X11 / Wayland listeners):**
   - Registering an `NSWindowDelegate` or `NSView` subclass via `objc_allocateClassPair` + `class_addMethod` requires a C-ABI function pointer. When AppKit invokes that `IMP`, callee-saved register **`x28`** (UltraLang's slab/arena base register) holds an arbitrary AppKit value, NOT UltraLang's slab base!
   - **Mitigation for M1 (zero callbacks needed!):** Poll `-[NSApplication nextEventMatchingMask:untilDate:inMode:dequeue:]` directly from UltraLang's own event loop (`-[NSApp sendEvent:]` + inspect `NSEvent` before dispatch), check `-[NSWindow isVisible]` / `window.contentView.bounds` for close/resize, and set `layer.contents` via `CGImageRef` / `IOSurface` — **zero custom ObjC subclass IMPs required for M1!**
   - **Full Solution (M3 live-resize & a11y delegates):** Add a tiny compiler-emitted C-ABI callback trampoline (`ffi_callback_ref(fn)`) that loads UltraLang's global slab base into `x28` (saving/restoring the caller's `x28`) before calling an UltraLang `fn`.

---

## 5. Testing & Verification Strategy

Following Blood's headless-first discipline (`pkg/ui/inspect/`), `lib/ui/` establishes a **4-tier test pyramid**:

1. **Tier 1 — Pure Headless Engine & Widget Tests (`ultra test --aot --verify-opt`, zero OS window):**
   - `UiFakeShell` implements `UiBackendVtable` in memory (records presented `UiFrameBuffers`, cursor changes, a11y updates, clipboard, and timer deadlines).
   - `UiOutlineText` implements `UiTextVtable` with deterministic ASCII/UTF-8 advances (`7.0 pt` or fractional `7.375 pt`, matching Blood's `inspect/tape.blood` + `inspect/test.blood`).
   - `UiTape` replays scripted `UiInput` sequences (`Move`, `Down`, `Up`, `Key`, `Text`, `Wheel`, `Resize`, `Tick`, `Activate`) and asserts `FrameKind` (`None`/`Paint`/`Layout`/`Build`), warm-frame heap allocations (`== 0` from frame 3 onward), focus/hover state, message traces, and a11y tree diffs.
2. **Tier 2 — Deterministic Software-Rasterizer Pixel Checksums:**
   - Render reference scenes (`rect`, `rounded_card`, `gradient`, `clip_children`, `canvas_strokes`, `kit_widgets`) through `render/sw.ultra` into an RGBA8 `UiFramebuffer` and assert exact `BLAKE3` (`lib/crypto/blake3.ultra`) digests plus targeted pixel probes (inset corners, border anti-aliasing, clip containment, text contrast).
   - Optional PNG export (`lib/ui/inspect/png.ultra` built on `lib/encoding/zlib.ultra` — zero external libs!) enables visual inspection (`--headless-render out.png`).
3. **Tier 3 — Post-Encode Layout Auditor & Structural Linter (`lib/ui/inspect/lint.ultra`, `audit.ultra`):**
   - Port Blood's `audit_frame_panes` (text overflow, clipped controls) and `lint_layout` (canvas overflow, sub-6pt text, concentric corner radius tolerance `1.0 pt`, redundant fullscreen fills, focus-in-hidden-fade, WCAG AA/AAA contrast verification against rendered pixel grid).
4. **Tier 4 — Live Native Window & Metal Smoke Tests (`tests/ui/macos_smoke_test.ultra`, `metal_render_test.ultra`):**
   - Mirrors `tests/compiler/gpu_metal_test.ultra`: renders offscreen through live `Metal.framework` on Apple Silicon, reads back RGBA8 pixels, verifies non-black/exact color regions and shader compilation, and skips cleanly on headless Linux/CI environments without a display or Metal device.

---

## 6. Module Layout (`lib/ui/`) & Phased Milestones

The file tree is intentionally factored so **worker `5c0d411c`'s M1 macOS window/event/framebuffer work integrates cleanly without churn**, while higher layers build upward without modifying lower layers:

```text
lib/ui/
  lib.ultra                 // Public facade (`use ui`) re-exporting core API, run loop, themes, kit
  core.ultra                // UiRect, UiSize, UiInsets, UiAxis, UiId (wyhash hierarchical keys), UiColor (sRGB/linear)
  event.ultra               // UiHostEvent (24B ABI), UiKeyIn, UiMods, UiButton, UiInput, UiScrollPhase, key code tables
  framebuffer.ultra         // UiFramebuffer (RGBA8/BGRA8 pixel buffer, stride, scale, blit, pixel probes, BLAKE3 checksum)
  gpu_abi.ultra             // RFD0028 C-ABI structs: UiQuadInst, UiGlyphInst, UiStrokeInst, UiTriInst, UiImageInst, UiTextRun, UiIconRun, UiClipRect
  caps.ultra                // UiCaps bitmask (18 platform capability flags) & UiDisplayMetrics
  style.ultra               // UiStyle, UiBox, UiSizing, UiAlign, UiJustify, UiGridTrack, UiFont, UiCornerShape, UiGlass, StyleInterner
  tokens/
    theme.ultra             // Dark/Light OKLCH-derived palettes, ThemeSpec, WCAG 2.1 contrast helpers, spacing/radius tokens
    bidi.ultra              // UAX #9 bidi classes & run reordering
    text_wrap.ultra         // UTF-8 grapheme clusters, width calculation, line wrapping & ellipsis truncation
    rich_text.ultra         // RichDoc, TextSpan, InlineAtom, Pt64 rich-text layout
  slab/
    slab.ultra              // Flat SoA Decl / Laid / Shown buffers, pre-allocation & arena reset
    layout.ultra            // Bottom-up measure + top-down place (Row, Col, Stack, Scroll, Grid, VList)
    fenwick.ultra           // 1/64-pt Fenwick tree & virtualized UiVList (O(log N) seek/resize/prepend)
    memo.ultra              // Subtree memoization (`begin_memo`/`end_memo`, `col_rev`/`row_rev`)
    motion.ultra            // Track book, FLIP X/Y/W/H & style transitions, exit ghosts
  motion/
    spring.ultra            // Closed-form damped harmonic spring (`Spring`, `Segment`, `Pose`, retarget, settle time)
    tokens.ultra            // 12 canonical tokens (`INSTANT`..`CAMERA`), virtual `Clock`, rubber-band overscroll
  view.ultra                // UiView builder (`col_begin`/`col_end`, `row`, `stack`, `scroll`, `grid`, `list`, `text`, `button`, `field`, `canvas`, `on_click`, `on_input`, `key`)
  canvas.ultra              // 2D vector canvas (`UiCanvasCtx`: lines, rects, circles, arcs, rings, quad Béziers, triangles, `Drift`)
  encode.ultra              // 2-layer + 8-bit DrawBand GPU encoder (`ui_encode_frame`) & clip-rect deduplication
  routing/
    authority.ultra         // Generational ControlRegistry, DisplayedLatch, hit picking (`Lane.{Control,Scroll}`)
    ephemera.ultra          // Hover, press, focus, caret, selection, IME preedit, scroll/overscroll state
    layers.ultra            // 7-tier LayerPlan, modal HitFloor blocking, focus scope trapping
    keys.ultra              // KeyContextStack & KeyRouter precedence (`on_key > on_input > key > built-in`)
  text/
    metrics.ultra           // UiFontMetrics, UiTextVtable, width measurement cache, soft breaks
    edit_core.ultra         // Shared grapheme/word/line caret stepping, UTF-16 offset mapping, edit keymap
    field.ultra             // Single-line UiTextField (1 MiB undo/redo, selection, clipboard, IME preedit, bidi caret)
    document.ultra          // Versioned multi-line UiDocument + multi-pane selection remapping (`editor`)
  a11y.ultra                // Semantic Role/SemTree, incremental TreeUpdate diffing, UiA11yNode ABI packing
  menu.ultra                // Declarative native menu tree + versioned wire encoder
  app/
    cmds.ultra              // UiMsg, UiEffect, UiCmds (`send`, `after`, `focus`, `animate`, `quit`, `fullscreen`)
    scene.ultra             // UiScene 4-phase step loop (`step`, `input`, `wants_frame`, `next_deadline_ns`)
    runner.ultra            // Single-window `ui_run` + multi-window `UiRunner` / `UiShell` (`every`, `at`, `fd`, `frame`)
  render/
    sw.ultra                // Pure-UltraLang RGBA8 software rasterizer (quads, SDF rounded rects, borders, tris, strokes, images, bitmap glyphs)
    metal.ultra             // Apple Metal GPU renderer (`CAMetalLayer`, runtime MSL shaders, glyph atlas, 2-pass frosted blur, offscreen readback)
    shaders_msl.ultra       // Embedded MSL shader sources (quad, tri, glyph, color_glyph, stroke, image, blur, frosted)
  platform/
    host.ultra              // UiBackendVtable & 59-op host interface + capability gating
    macos.ultra             // macOS AppKit + CoreGraphics + CoreText + NSPasteboard + NSMenu + NSAccessibility via dynamic FFI
    linux.ultra             // Linux X11/XCB (M1–M2) + Wayland xdg/layer-shell + xkbcommon + FreeType/HarfBuzz (M4)
    desktop.ultra           // Optional desktop services (file dialogs, open_url, notifications, clipboard files/PNG, keychain)
  kit/
    button.ultra            // button, icon_button
    controls.ultra          // switch, checkbox, radio_row/group, slider, segments, field
    display.ultra           // badge, kbd, avatar, card, panel, divider, section_heading, progress_bar, meter, spinner, skeleton, rolling_number
    navigation.ultra        // tabs, accordion
    overlays.ultra          // dialog, drawer, popover, menu_with, select, tooltip, callout, toast/ToastQueue, empty_state
  inspect/
    fake_shell.ultra        // UiFakeShell, UiOutlineText, UiTape deterministic headless harness
    png.ultra               // Pure-UltraLang PNG encoder (over `lib/encoding/zlib.ultra`) for `--headless-render`
    audit.ultra             // `ui_audit_frame_panes` (text/control overflow detection)
    lint.ultra              // `ui_lint_layout` (canvas overflow, concentric radius, contrast, viewport-read lint)
    metrics.ultra           // Frame phase latency histograms & warm-frame alloc tracker
```

### Milestone Roadmap

| Milestone | Scope & Deliverables | Exit Gate |
|---|---|---|
| **M1: Window, Events & Framebuffer Present** *(in progress in parallel by `5c0d411c`)* | `core.ultra`, `event.ultra`, `framebuffer.ultra`, `caps.ultra`, `platform/host.ultra`, `platform/macos.ultra` (AppKit window open/close/resize/title/cursor, event polling, RGBA8/BGRA8 framebuffer present), `inspect/fake_shell.ultra`, `inspect/png.ultra`, plus RFD0032 Slice 2 `ffi_call_fp` if needed for `NSRect`/`CGFloat`. | Native macOS window opens, paints solid/gradient/checker framebuffer, handles mouse/keyboard/resize/close cleanly; headless `--headless-render` outputs verified PNG; zero non-UI bloat. |
| **M2: 2D Drawing, Text & Dual Renderers** | `gpu_abi.ultra` (with `comptime assert` layouts), `style.ultra`, `canvas.ultra`, `encode.ultra`, `tokens/theme.ultra` + `text_wrap.ultra`, `text/metrics.ultra`, `render/sw.ultra` (full SDF rounded-rect/border/shadow/tri/stroke/image/glyph software rasterizer), `render/metal.ultra` + `shaders_msl.ultra` (live Metal render pass + glyph atlas + offscreen readback), CoreText shaping on macOS. | Same `UiFrameBuffers` renders identically (within AA tolerance) on software rasterizer and Apple Metal; golden BLAKE3 pixel tests pass in `ultra test --aot --verify-opt`; live Metal smoke app runs at 60/120 Hz. |
| **M3: Retained Slab Engine, Layout, Motion & Core Kit** | `slab/{slab,layout,motion}.ultra`, `motion/{spring,tokens}.ultra`, `view.ultra`, `routing/{authority,ephemera,layers,keys}.ultra`, `text/{edit_core,field}.ultra`, `app/{cmds,scene,runner}.ultra` (single-window `ui_run`), `kit/{button,controls,display,navigation,overlays}.ultra` (core subset), `examples/ui_counter/` & `examples/ui_checklist/`. | Counter & Release Checklist apps run live on macOS and headless via `UiTape`; warm frames hit 0 heap allocations; interactive buttons, switches, sliders, tabs, dialogs, and single-line text fields pass scripted event tests. |
| **M4: Full Blood Parity & Multi-Platform** | `slab/{fenwick,memo}.ultra` (`VList` + subtree memoization), `tokens/{bidi,rich_text}.ultra`, `text/document.ultra` (multi-line shared editor + IME preedit/commit), `a11y.ultra` (+ macOS NSAccessibility bridge), `menu.ultra` (native `NSMenu`), multi-window `UiRunner`/`UiShell`, `platform/desktop.ultra` (file dialogs, clipboard PNG/files, notifications, URL launch), `inspect/{audit,lint,metrics}.ultra`, frosted/Liquid Glass Metal pass, `platform/linux.ultra` (X11/Wayland + FreeType/HarfBuzz + Vulkan/SW), Windows Tier 3 plan. | 100% of tracked Core/Desktop features in `docs/ui-parity.md` implemented and verified; `ui_smoke` showcase runs on macOS and Linux (live + headless PNG); full `S2 == S3` + `bench/index --check` green. |

---

## 7. Top 5 Architectural Risks & Key Decisions

1. **Risk #1 — FFI Floating-Point HFA & ObjC Callback ABI (`ffi_call` limitation):**
   - *Risk:* Current `ffi_call` (`RFD0032` Slice 1) only passes GPRs (`x0..x7` / `rdi..r9`). AppKit (`NSRect` in `d0..d3`), CoreText (`CGFloat` in `d0`), and `NSWindowDelegate` ObjC `IMP` callbacks (which clobber UltraLang's `x28` slab-base register) cannot be called safely without FP-arg/HFA FFI and a callback trampoline.
   - *Decision:* Keep M1 callback-free (explicit `nextEventMatchingMask:` polling + `CALayer.contents`/Metal presentation) and land a small, surgical `ffi_call_fp` builtin (~80 LOC in `ir.ultra`/`arm64.ultra`/`x86_64.ultra`) as the first compiler enabler for M1/M2, followed by `ffi_callback_ref` in M3 for live-resize and NSAccessibility delegates.
2. **Risk #2 — Text Shaping, CJK/Emoji, and IME Without Embedded C Glue:**
   - *Risk:* Blood relies on `CoreText` (`mac/metal_mac.m`), `HarfBuzz + FreeType + Fontconfig` (`linux/text_linux.c`), and `DirectWrite` (`win/text_win.c`) via C headers. Re-implementing full OpenType shaping + glyph rasterization in pure UltraLang would take tens of thousands of LOC.
   - *Decision:* Ship a tiny built-in ASCII/Latin bitmap/SDF fallback font for zero-dependency headless/early-M1 rendering, and drive native `CoreText` (macOS) and `libfreetype`/`libharfbuzz`/`libfontconfig` (Linux) directly via `dl_open`/`ffi_call_fp` for M2–M4 production quality.
3. **Risk #3 — Ergonomics Without Closures or User Generics:**
   - *Risk:* Blood's `v.col("k", box) { mut v => ... }` and typed `View<Msg>` feel concise; naive ports without closures/generics can become verbose or error-prone (unmatched `begin`/`end`, untyped integer message bugs).
   - *Decision:* Use symmetric `col_begin`/`col_end` with debug scope-depth assertions (mirroring Blood's `open_col`/`end`), `enum`-backed `UiMsg` tags dispatched through UltraLang's O(1) jump-table `match`, and concise `kit` helper functions (`ui_btn`, `ui_switch`, `ui_card_begin`/`end`).
4. **Risk #4 — Extending `std/gpu/metal` From Compute-Only to Graphics Render Passes:**
   - *Risk:* Existing `lib/std/gpu/metal.ultra` (`5245608`) only wraps `MTLComputePipelineState` and `MTLComputeCommandEncoder`. GUI rendering requires `CAMetalLayer`, `MTLRenderPipelineState`, `MTLRenderPassDescriptor`, blending state, `MTLTexture` glyph/image atlases, `MTLSamplerState`, and 2-pass blur render targets.
   - *Decision:* Keep `lib/std/gpu/metal.ultra` lean and compute-focused; put graphics/drawable/atlas/render-pass bindings in `lib/ui/render/metal.ultra` sharing `MetalCtx` (`dev`, `queue`, `fn_msg_send`, `sel` helpers) so non-UI Metal compute users pay zero extra code size.
5. **Risk #5 — Binary Size, Compile Time, and Benchmark Regression Discipline:**
   - *Risk:* `lib/ui/` will eventually span ~25–40k LOC. Importing UI transitively into `lib/std` or `lib/cli` would bloat `empty` (776 B) and `suite` (46 KB) binaries and regress Edition 13 benchmark scores.
   - *Decision:* `lib/ui/` is strictly opt-in (`use ui` or granular `use ui/core`, `use ui/render/sw`), never imported by `lib/std`, `lib/compiler`, or `lib/cli`. Every milestone landing MUST pass `node bench/index/run.mjs --check` with `extern=0` and zero non-UI size/RSS delta.

---

## 8. Parity Tracking

Full feature-by-feature parity mapping from Blood Lang `pkg/ui/` (`5f7f56eba52d`) to UltraLang `lib/ui/` is maintained in **`docs/ui-parity.md`**. Every PR/commit landing a `lib/ui/` slice must update the corresponding rows in `docs/ui-parity.md`.
