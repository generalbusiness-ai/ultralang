# Building GUI Apps in UltraLang (`lib/ui/`)

UltraLang's GUI toolkit (`lib/ui/`, specified in [`docs/rfds/RFD0033-ui-toolkit.md`](rfds/RFD0033-ui-toolkit.md)) is written **100% in pure UltraLang** with zero C/Rust/Objective-C glue, zero external `libm` dependency, and zero overhead for non-UI programs (strictly opt-in: importing nothing from `lib/ui/` keeps binaries at `extern=0`).

The pure headless core compiles identically to **macOS ARM64**, **Linux x86-64 static ELF**, and **WebAssembly (`wasm32-wasi` / `wasm32`)**, while macOS native AppKit + Apple Metal 2D GPU rendering (`lib/ui/render/metal.ultra`, `lib/ui/platform/macos.ultra`) plug into the exact same GPU ABI (`lib/ui/gpu_abi.ultra`) and `UiPlatformDriver` vtable.

---

## 1. Quick Start: A 4-Phase `UiScene` App

Every frame follows a deterministic 4-phase loop (`lib/ui/app/scene.ultra`):
1. **Ingest**: feed `UiEvent`s into `ui_scene_ingest_event` (routing through `UiKeyRouter`, `UiEphemera`, and modal `UiLayerPlan`).
2. **Build & Layout**: call `ui_scene_begin_frame`, declare your widget tree, and call `ui_scene_end_frame` (`1/64 pt` fixed-point layout + `UiControlRegistry` reconciliation).
3. **Render**: call `ui_scene_render_sw` (pure-Ultra RGBA8 software rasterizer) or dispatch `UiFrameBuffers` to `ui_metal_render_backend` (Apple Metal GPU).
4. **Drain Commands**: call `ui_scene_drain_cmds` to process MVU `UiCmds` (`UI_EFF_SEND`, `UI_EFF_FOCUS`, `UI_EFF_AFTER`, `UI_EFF_QUIT`).

```ultra
use ui/core
use ui/ui
use ui/tokens/theme
use ui/kit/kit
use ui/kit/display
use ui/app/scene
use ui/inspect/png

fn main () -> i64 effects(read,write,alloc,io,trap)
  sc = ui_scene_new 320 160
  th = ui_scene_theme sc
  u = ui_scene_begin_frame sc

  s = ui_style_tmp u
  ui_style_set_pad s 16
  s.gap = ui_pt 10
  sid = ui_style u s

  ui_col_begin u "root" 4 sid UI_SIZE_FILL 0 UI_SIZE_FILL 0
    ui_kit_text u "title" 5 "Hello, UltraLang UI!" 20 th.fg
    ui_kit_button u sc.cmds "ok" 2 "Click Me" 8 UI_BTN_PRIMARY UI_KIT_MD 1 0
  ui_col_end u

  ui_scene_end_frame sc
  ui_scene_render_sw sc
  ui_png_save_fb sc.fb "out.png" 7
  return 0
end
```

Build and run with zero external toolchain:
```sh
ultrac build --native --lib-dir lib -o app main.ultra && ./app
```

---

## 2. Module Map (`lib/ui/`)

You can import `use ui` for the full 50-module facade, or import only the headless modules you need (which emits static `extern=0` ELF/Wasm binaries with zero OS FFI):

| Layer | Modules | Purpose |
|---|---|---|
| **Core & Layout** | `ui/core`, `ui/layout`, `ui/ui`, `ui/slab/memo` | Retained 4-phase SoA slab (`Decl`→`Laid`→`Shown`), 64-bit hierarchical `Id`, frame-scoped `StyleId` interner, flex/row/col/stack/scroll/grid solver (`1/64 pt`), Fenwick `UiVList`, `UiRev` / `UiRegionMemo` zero-alloc subtree memoization |
| **Tokens & Text** | `ui/tokens/theme`, `ui/tokens/text_wrap`, `ui/tokens/bidi`, `ui/tokens/rich_text`, `ui/text/bitmap`, `ui/text/metrics`, `ui/text/field`, `ui/text/document` | Dark/Light `UiThemeSpec`, WCAG 2.1 contrast (`ui_contrast_ratio`, `ui_wcag_aa`/`aaa`), DTCG JSON export, UTF-8 grapheme segmentation + word wrap + ellipsis, UAX #9 Bidi, `UiRichDoc`, measurement cache + `SoftBreaks`, single-line `UiTextField` (1 MiB undo/redo, IME), multi-line `UiDocument` (multi-pane selection remapping) |
| **Motion** | `ui/motion/spring`, `ui/motion/morph` | Exact closed-form damped harmonic springs (`UiSpring`/`UiSpringSegment`), 12 motion tokens (`UI_MOTION_INSTANT..CAMERA`), virtual `UiClock`, `UiMotionBook` FLIP tracks, cross-window `UiMorphSnapshot` (`"UMRP"` binary handoff) |
| **Routing & App** | `ui/routing`, `ui/sem`, `ui/app/scene`, `ui/app/runner`, `ui/app/tape`, `ui/app/driver_macos`, `ui/app/driver_linux`, `ui/app/a11y_bridge`, `ui/a11y`, `ui/menu` | ABA-safe generational `UiControlRegistry`, `UiEphemera`, 7-tier `UiLayerPlan`, auto-emitted `UiSemLog` + `ui_lint_a11y` + `UiSemTree` / macOS `NSAccessibility` sync, 4-phase `UiScene`, multi-window `UiRunner` + AppKit/X11/Fake drivers, `"UTAP"` v1 binary `UiEventTape` record/replay/diff, `UiNativeMenu` |
| **Widget Kit (25)** | `ui/kit/kit`, `ui/kit/controls`, `ui/kit/display`, `ui/kit/overlays` | Complete 25-widget library (see §3 below) |
| **2D & Renderers** | `ui/gpu_abi`, `ui/framebuffer`, `ui/canvas`, `ui/render/sw`, `ui/render/metal`, `ui/render/shaders_msl` | Shared `@repr(C, nopad)` GPU ABI structs, 2D vector canvas (`UiCanvasCtx` lines/Béziers/arcs/paths/drift/icons), pure-Ultra RGBA8 SW rasterizer (`ui_sw_render_backend`), Apple Metal 2D instanced GPU backend (`ui_metal_render_backend`) |
| **Testing & Lint** | `ui/inspect/fake_shell`, `ui/inspect/png`, `ui/inspect/audit`, `ui/inspect/lint`, `ui/inspect/metrics` | `UiFakeShell`/`UiTape`, pure-Ultra PNG encoder/decoder, post-encode `ui_audit_frame_panes`, `ui_lint_layout` (overlap/overflow/concentric radii), `ui_lint_contrast_pixels` (WCAG AA/AAA), `ui_lint_layout_invariance`, `UiHisto`/`UiFrameMetrics` |
| **Platform Hosts** | `ui/platform/host`, `ui/platform/macos`, `ui/platform/macos_ext`, `ui/platform/linux`, `ui/platform/desktop`, `ui/caps`, `ui/text/coretext` | Native AppKit window/event loop/live-resize/clipboard/SurfaceMode/desktop services, Linux X11 `libX11.so.6` host, `UiHostEvent` 24 B C-ABI, capability detection, CoreText shaping & Metal glyph atlas |

---

## 3. Widget Library (`lib/ui/kit/`)

All 25 widgets accept `Ui`, `UiThemeSpec`, and MVU `UiCmds` (emitting structured `UI_EFF_SEND` tags without hidden mutable closures):

- **Buttons & Toggles (`kit/kit.ultra`, `kit/controls.ultra`)**: `ui_kit_button`, `ui_kit_icon_button` (`Primary`/`Secondary`/`Ghost`/`Danger` × `Sm`/`Md`/`Lg`), `ui_kit_switch`, `ui_kit_switch_compact`, `ui_kit_checkbox` (`Unchecked`/`Checked`/`Indeterminate`), `ui_kit_radio_row`, `ui_kit_radio_group`, `ui_kit_slider` (`UiSliderSpec`), `ui_kit_segments`, `ui_kit_field` (themed `UiTextField`).
- **Surfaces & Display (`kit/display.ultra`)**: `ui_kit_card`, `ui_kit_card_toned`, `ui_kit_card_titled`, `ui_kit_surface`, `ui_kit_panel`, `ui_kit_divider_h`/`v`, `ui_kit_section_heading`, `ui_kit_badge`, `ui_kit_kbd`, `ui_kit_avatar_initials`, `ui_kit_avatar_image`, `ui_kit_progress_bar`, `ui_kit_meter`, `ui_kit_spinner`, `ui_kit_skeleton`, `ui_kit_skeleton_lines`, `ui_kit_rolling_number` (`UiOdometer`).
- **Navigation, Overlays & Feedback (`kit/kit.ultra`, `kit/overlays.ultra`)**: `ui_kit_tabs`, `ui_kit_accordion_section`, `ui_kit_dialog`, `ui_kit_drawer` (`UI_EDGE_{LEFT,RIGHT,TOP,BOTTOM}`), `ui_kit_popover`, `ui_kit_select`, `ui_kit_menu` (keyboard Up/Down/Enter/Esc + typeahead), `ui_kit_tooltip` (delay + cooldown), `ui_kit_callout`, `ui_kit_empty_state`, `ui_kit_toast_stack` (`UiToastQueue`: TTL, sticky, pause/resume).

---

## 4. Dual Renderers (Software ↔ Apple Metal Parity)

Both `ui_sw_render_backend` (`lib/ui/render/sw.ultra`) and `ui_metal_render_backend` (`lib/ui/render/metal.ultra`) consume the exact same `UiFrameBuffers` packed GPU instance buffers (`UiQuadInst`, `UiTriInst`, `UiStrokeInst`, `UiGlyphInst`, `UiImageInst`, `UiClipRect`) through the `UiRenderBackend` vtable:

```ultra
// Build shared GPU frame buffers once
bufs = ui_frame_buffers_new 160 120
ui_frame_push_quad bufs 12.0 12.0 56.0 40.0 8.0 0.86 0.27 0.31 1.0 0 0 -1

// Render identically on pure CPU software backend OR Apple Metal GPU
ui_backend_render sw_backend bufs
ui_backend_render metal_backend bufs
```

See `examples/ui_smoke/main.ultra` for a live dual-renderer parity showcase (~98.9% pixel agreement within ±3/255 on Apple M4 Pro).

---

## 5. Multi-Window Apps, `UiPlatformDriver` & `MorphSnapshot`

`lib/ui/app/runner.ultra` provides a multi-window event loop (`UiRunner`) decoupled from OS backends via `UiPlatformDriver`:
- Each open window owns an independent `UiScene` and `UiLayerPlan` (a modal dialog in Window 1 never occludes Window 2).
- Timers (`ui_runner_every`, `ui_runner_at`) and file-descriptor watchers (`ui_runner_watch_fd`) run on the runner's monotonic clock.
- Cross-window shared-element transitions serialize captured geometry + quads via `ui_runner_begin_handoff` / `ui_runner_complete_handoff` (`UiMorphSnapshot`, `"UMRP"` binary wire format) and smoothly spring-interpolate into the destination window (`ui_morph_step`).
- For tests, `ui_fake_runner_new` drives multiple headless `UiFakeShell` windows with deterministic BLAKE3 frame capture.

---

## 6. Headless Testing, Auditing & Layout Linting

Every UI app can be tested deterministically with **zero OS window** and **zero allocations on warm frames**:

- **Region memoization**: wrap expensive subtrees in `ui_col_rev_begin` / `ui_row_rev_begin` keyed on `UiRev` cells and assert `u.frame_allocs == 0` and `rm.stats.hits > 0`.
- **Post-encode audit**: `ui_audit_frame_panes u dl` flags text overflow, out-of-bounds panes, and invalid clip indices.
- **Structural & WCAG contrast lint**: `ui_lint_layout u` flags sibling overlap, unclipped child overflow, and non-concentric corner radii; `ui_lint_contrast_pixels u fb bg 4.5 lr` verifies WCAG 2.1 AA contrast directly against rendered pixels.
- **Golden PNG & checksums**: `ui_scene_checksum_hex sc` produces a cross-architecture bit-identical BLAKE3 hex digest (verified identical across macOS ARM64 and Linux x86-64); `ui_png_save_fb` writes a standard 8-bit RGBA PNG (`--headless-render out.png`). Run `tests/compiler/ui_golden_test.ultra` (or build & run with `--update` to print refreshed golden hashes) and `tests/compiler/ui_golden_metal_test.ultra` for live Metal determinism & parity.

---

## 7. Showcase Examples

Run any showcase headless with `--headless-render`:

| Example | What It Demonstrates |
|---|---|
| `examples/ui_gallery/main.ultra` | Complete **25-widget** `ui.kit` showcase in Dark & Light themes with `audit` + `layout` + `a11y` self-lint and `--headless-render` |
| `examples/ui_todo/main.ultra` | Full Todo app: `UiTextField`, checkboxes, scrolling list, `UiRegionMemo`, `UiOdometer`, filter tabs, toast stack, and disk persistence with `ResultI64`/`StdErr` |
| `examples/ui_runner_demo/main.ultra` | Multi-window app (Main List + Inspector): live macOS `UiMacRunner` / Linux `UiLinuxRunner` / headless `UiFakeRunner`, `MorphSnapshot` handoff, repeating timer, Window-2 modal, `--screenshot <prefix>` |
| `examples/ui_counter/main.ultra` | Counter app with Dark/Light theme switch, spring `UiOdometer`, and zero-issue self-lint |
| `examples/ui_checklist/main.ultra` | Release checklist app exercising tabs, progress bar, badges, and toasts |
| `examples/ui_motion_lab/main.ultra` | Closed-form spring trajectories plotted on `UiCanvasCtx` across all 12 motion tokens |
| `examples/ui_smoke/main.ultra` | Live SW ↔ Apple Metal dual-renderer parity showcase (`--headless-render`) |
| `examples/ui_metal_hello/main.ultra` | Native macOS `CAMetalLayer` GPU window |
| `examples/ui_hello/main.ultra` | Native macOS AppKit software-framebuffer window |
| `examples/ui_linux_hello/main.ultra` | Native Linux X11 (`libX11.so.6`) software-framebuffer window |
