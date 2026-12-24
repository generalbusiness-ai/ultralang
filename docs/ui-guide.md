# Building GUI Apps in UltraLang (`lib/ui/`)

UltraLang's GUI toolkit (`lib/ui/`, specified in [`docs/rfds/RFD0033-ui-toolkit.md`](rfds/RFD0033-ui-toolkit.md)) is written **100% in pure UltraLang** with zero C/Rust/Objective-C glue, zero external `libm` dependency, and zero overhead for non-UI programs (strictly opt-in: importing nothing from `lib/ui/` keeps binaries at `extern=0`).

The pure headless core compiles identically across **macOS ARM64**, **Linux x86-64 static ELF**, and **WebAssembly (`wasm32-wasi` / `wasm32`)**, while native platform backends — **Apple Metal 2D GPU (macOS default)** and **Vulkan 1.1 SPIR-V GPU (Linux default)** alongside the **NEON/SSE2 software rasterizer** — share the exact same GPU ABI (`lib/ui/gpu_abi.ultra`), `UiScene`, and `UiRunner` architecture.

---

## 1. Quick Start: A 4-Phase `UiScene` App

Every frame follows a deterministic 4-phase loop (`lib/ui/app/scene.ultra`):
1. **Ingest**: feed `UiEvent`s into `ui_scene_ingest_event` (routing through `UiKeyRouter`, `UiEphemera`, and modal `UiLayerPlan`).
2. **Build & Layout**: call `ui_scene_begin_frame`, declare your widget tree, and call `ui_scene_end_frame` (`1/64 pt` fixed-point layout + `UiControlRegistry` reconciliation + `UiSemLog` accessibility capture).
3. **Render**: present via `ui_scene_present_gpu` (Apple Metal default on macOS, automatic CG/SW fallback), `UiSceneVulkanBridge` (Vulkan 1.1 on Linux, automatic SW fallback), or `ui_scene_render_sw` (headless deterministic RGBA8 software rasterizer).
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

Import `use ui/lib` for the complete facade, or import only the headless modules you need (emitting static `extern=0` ELF/Wasm binaries with zero OS FFI):

| Layer | Modules | Purpose |
|---|---|---|
| **Core & Layout** | `ui/core`, `ui/layout`, `ui/ui`, `ui/slab/memo` | Retained 4-phase SoA slab (`Decl`→`Laid`→`Shown`), 64-bit hierarchical `Id`, frame-scoped `StyleId` interner, flex/row/col/stack/scroll/grid solver (`1/64 pt`), Fenwick `UiVList`, `UiRev` / `UiRegionMemo` O(R) zero-alloc subtree memoization |
| **Tokens & Text** | `ui/tokens/theme`, `ui/tokens/text_wrap`, `ui/tokens/bidi`, `ui/tokens/rich_text`, `ui/text/bitmap`, `ui/text/metrics`, `ui/text/field`, `ui/text/document` | Dark/Light `UiThemeSpec`, WCAG 2.1 contrast (`ui_contrast_ratio`, `ui_wcag_aa`/`aaa`), DTCG JSON export, UTF-8 grapheme segmentation + word wrap + ellipsis, UAX #9 Bidi, `UiRichDoc`, measurement cache + `SoftBreaks`, single-line `UiTextField` (1 MiB undo/redo, IME), multi-line `UiDocument` |
| **Motion** | `ui/motion/spring`, `ui/motion/morph` | Closed-form damped harmonic springs (`UiSpring`/`UiSpringSegment`), 12 motion tokens (`UI_MOTION_INSTANT..CAMERA`), virtual `UiClock`, `UiMotionBook` FLIP tracks, cross-window `UiMorphSnapshot` (`"UMRP"` binary handoff) |
| **Routing & App** | `ui/routing`, `ui/sem`, `ui/app/scene`, `ui/app/runner`, `ui/app/tape`, `ui/app/fuzz`, `ui/app/driver_macos`, `ui/app/driver_linux`, `ui/app/bundle`, `ui/app/a11y_bridge`, `ui/a11y`, `ui/menu` | ABA-safe generational `UiControlRegistry`, `UiEphemera`, 7-tier `UiLayerPlan`, auto-emitted `UiSemLog` + `ui_lint_a11y` + `UiSemTree` / macOS `NSAccessibility` sync, 4-phase `UiScene`, multi-window `UiRunner` + event-driven AppKit/Linux/Fake drivers, `"UTAP"` v1 binary `UiEventTape`, `UiFuzzRng` fuzzer, `.app`/`.icns`/`.desktop` packager, `UiNativeMenu` |
| **Widget Kit (25)** | `ui/kit/kit`, `ui/kit/controls`, `ui/kit/display`, `ui/kit/overlays` | Complete 25-widget library (auto Dark/Light theme-aware via `Ui.theme_mode`, WCAG 2.1 AA verified; see §3) |
| **Renderers** | `ui/gpu_abi`, `ui/framebuffer`, `ui/canvas`, `ui/render/sw`, `ui/render/metal`, `ui/render/shaders_msl`, `ui/render/scene_metal`, `ui/render/vulkan`, `ui/render/shaders_spirv`, `ui/render/scene_vulkan` | Shared `@repr(C, nopad)` GPU ABI structs, 2D vector canvas (`UiCanvasCtx`), SIMD-accelerated SW RGBA8 rasterizer, **Apple Metal 2D GPU** (6-deep triple-buffered ring, 4-slot multi-window texture cache, `UiSceneMetalBridge` w/ 1024×1024 CoreText atlas + O(1) hash + 2-pass `QUAD_FROST`/`QUAD_GLASS`), and **Linux Vulkan 1.1 SPIR-V GPU** (`UiSceneVulkanBridge`) |
| **Testing & Lint** | `ui/inspect/fake_shell`, `ui/inspect/png`, `ui/inspect/audit`, `ui/inspect/lint`, `ui/inspect/metrics`, `ui/app/tape`, `ui/app/fuzz` | `UiFakeShell`, `"UTAP"` v1 binary `UiEventTape` + `ui_tape_diff`, `UiFuzzRng` adversarial event generator, pure-Ultra PNG encoder/decoder, `ui_audit_frame_panes`, `ui_lint_layout`, `ui_lint_contrast_pixels`, `ui_lint_a11y`, `ui_lint_layout_invariance`, `UiHisto`/`UiFrameMetrics` |
| **Platform Hosts** | `ui/platform/host`, `ui/platform/macos`, `ui/platform/macos_ext`, `ui/platform/macos_interact`, `ui/platform/linux`, `ui/platform/linux_wayland`, `ui/platform/desktop`, `ui/caps`, `ui/text/coretext`, `ui/text/linux` | Native AppKit (Retina 2×, distant-future idle blocking, CoreVideo `CVDisplayLink`, occlusion pause/resume, `reduceMotion`, live resize, `NSTrackingArea` cursors, trackpad momentum, IME, menus, notifications, Keychain), Linux X11 + Wayland (`xdg-shell`/`wl_shm`) + Fontconfig/FreeType/HarfBuzz + MIT-SHM + `libnotify`/`libsecret`/`xdg-open` |

---

## 3. Widget Library (`lib/ui/kit/`)

All 25 widgets accept `Ui`, `UiThemeSpec`, and MVU `UiCmds` (emitting structured `UI_EFF_SEND` tags without mutable closures):

- **Buttons & Toggles (`kit/kit.ultra`, `kit/controls.ultra`)**: `ui_kit_button`, `ui_kit_icon_button` (`Primary`/`Secondary`/`Ghost`/`Danger` × `Sm`/`Md`/`Lg`), `ui_kit_switch`, `ui_kit_switch_compact`, `ui_kit_checkbox` (`Unchecked`/`Checked`/`Indeterminate`), `ui_kit_radio_row`, `ui_kit_radio_group`, `ui_kit_slider` (`UiSliderSpec`), `ui_kit_segments`, `ui_kit_field` (themed `UiTextField`).
- **Surfaces & Display (`kit/display.ultra`)**: `ui_kit_card`, `ui_kit_card_toned`, `ui_kit_card_titled`, `ui_kit_surface`, `ui_kit_panel`, `ui_kit_divider_h`/`v`, `ui_kit_section_heading`, `ui_kit_badge`, `ui_kit_kbd`, `ui_kit_avatar_initials`, `ui_kit_avatar_image`, `ui_kit_progress_bar`, `ui_kit_meter`, `ui_kit_spinner`, `ui_kit_skeleton`, `ui_kit_skeleton_lines`, `ui_kit_rolling_number` (`UiOdometer`).
- **Navigation, Overlays & Feedback (`kit/kit.ultra`, `kit/overlays.ultra`)**: `ui_kit_tabs`, `ui_kit_accordion_section`, `ui_kit_dialog`, `ui_kit_drawer` (`UI_EDGE_{LEFT,RIGHT,TOP,BOTTOM}`), `ui_kit_popover`, `ui_kit_select`, `ui_kit_menu` (keyboard navigation + typeahead), `ui_kit_tooltip` (delay + cooldown), `ui_kit_callout`, `ui_kit_empty_state`, `ui_kit_toast_stack` (`UiToastQueue`: TTL, sticky, pause/resume).

---

## 4. Renderers & Performance (`examples/ui_bench`, `bench/ui-perf-baseline.json`)

All three renderers consume the exact same `UiFrameBuffers` GPU ABI (`UiQuadInst`, `UiTriInst`, `UiStrokeInst`, `UiGlyphInst`, `UiImageInst`, `UiClipRect`):

- **Apple Metal 2D GPU (macOS default via `ui_scene_present_gpu` / `UiMacRunner`):**
  - 6-deep triple-buffered command-buffer + `MTLBuffer` ring (zero CPU↔GPU sync stalls), 4-slot multi-window offscreen `MTLTexture` cache, spatial-overlap band collapsing, 1024×1024 CoreText glyph atlas with O(1) FNV-1a lookup, and 2-pass Gaussian backdrop frost (`UI_QUAD_FROST`) + Liquid Glass (`UI_QUAD_GLASS`).
  - **SW ↔ Metal 1× parity:** `100.00%` exact on all glyphs, straight edges, solid interiors & overlays (`non_corner_diff == 0`; `99.78%` within `±3/255`, `99.84%` within `±6/255`, with the remaining `0.16%` being higher-accuracy analytic SDF AA on rounded corners).
- **Linux Vulkan 1.1 SPIR-V GPU (Linux default via `UiLinuxRunner` / `UiSceneVulkanBridge`):**
  - Pure dynamic ELF64 `libvulkan.so.1` backend with embedded SPIR-V shaders (`shaders_spirv.ultra`), zero-alloc offscreen + swapchain presentation, and automatic SW fallback on headless hosts without a Vulkan ICD.
- **CPU Software Rasterizer (`lib/ui/render/sw.ultra`):**
  - NEON/SSE2 span-fill & alpha-blend fast paths; bit-identical cross-arch BLAKE3 checksums (`macos-arm64 == linux-x86_64`) for headless golden testing.

Measured steady-state medians on Apple M4 Pro (`bench/ui-perf-baseline.json`, **0 B/frame warm heap allocations** across all 15 rows; checked in CI via `tests/compiler/ui_perf_guard_test.ultra` and `examples/ui_bench --check bench/ui-perf-baseline.json`):

| Scene | SW 1× (µs) | Metal 1× (µs) | Metal 2× Retina (µs) | Warm Alloc B/f |
|---|---:|---:|---:|---:|
| `kit8` (8 widgets, `440×340`) | 120 | **24** | **27** | **0** |
| `gallery_dark` (25 widgets, `640×460`) | 398 | **59** | **64** | **0** |
| `gallery_light` (25 widgets, `640×460`) | 397 | **56** | **64** | **0** |
| `todo` (`460×380`) | 198 | **40** | **39** | **0** |
| `runner_2win` (2 windows) | 79 | **54** | **42** | **0** |
| `ui_studio` flagship (`960×620` / `1920×1240`) | 618 | **148** | **192** | **0** |

---

## 5. Event-Driven macOS Runner, Multi-Window Drivers & Native Packaging

- **Event-Driven, Power-Friendly `UiMacRunner` (`lib/ui/app/driver_macos.ultra`):**
  - **Distant-future idle blocking:** `ui_mac_runner_step_event_driven` sleeps in `[NSApp nextEventMatchingMask:untilDate:distantFuture]` (Mach kernel sleep) when static/clean — measured **0.068% CPU and 0 frames presented over 5.0 s** on Apple M4 Pro.
  - **CoreVideo `CVDisplayLink` pacing:** automatically starts `CVDisplayLink` only while animations/springs are active and windows are visible (`119.8 FPS` on 120 Hz ProMotion at **3.84% CPU**), and stops immediately on settle (`dl_running=0`). Respects macOS `accessibilityDisplayShouldReduceMotion`.
  - **Occlusion pause & resume:** tracks `NSWindowOcclusionStateVisible` (`1 << 13`) and `isMiniaturized`; pauses rendering and stops `CVDisplayLink` while occluded, then re-syncs Retina backing scale and renders a fresh frame on un-occlusion.
  - Pass `--stats` to `examples/ui_studio`, `examples/ui_runner_demo`, or `examples/ui_todo --macos-check` for live telemetry (`presented`, `gpu`, `sw`, `idle_blocks`, `dl_frames`, `occluded_skips`, `resumes`).
- **Multi-Window `UiRunner` (`lib/ui/app/runner.ultra`):** independent per-window `UiScene` and `UiLayerPlan`, timers (`every`/`at`), fd watchers, and `"UMRP"` v1 cross-window `MorphSnapshot` spring handoff — backed by `UiMacRunner` (Metal default), `UiLinuxRunner` (Vulkan default + X11/Wayland/mock), or headless `UiFakeRunner`.
- **Native Packaging (`lib/ui/app/bundle.ultra`, `examples/ui_bundle/`):** packages compiled UltraLang GUI binaries into signed macOS `.app` bundles (pure-Ultra `.icns` encoder + `Info.plist` + ad-hoc `codesign`) and Linux XDG `.desktop` + `hicolor` icons with zero external build tools.

---

## 6. Accessibility (`sem.ultra`, `a11y_bridge.ultra`, `ui_lint_a11y`)

Every widget in `lib/ui/kit/*` automatically emits semantic metadata (role, label, value, checked/selected/expanded/modal/focusable flags, focus order) into the headless `UiSemLog` attached to `Ui.sem` (0 warm-frame allocs):
- `ui_scene_end_frame` resolves post-layout `UiShown` bounds onto every semantic node; `ui_scene_sem_diff` computes incremental `added`/`changed`/`removed` IDs.
- `ui_scene_sem_tree` + `ui_macos_sync_scene_a11y` sync live widget descriptions to macOS `NSAccessibility`.
- `ui_lint_a11y sem u fb bg_rgba` checks missing labels on interactive roles, duplicate IDs, offscreen/zero-size focus targets, and WCAG 2.1 AA contrast (`4.5:1`).

---

## 7. Testing & Hardening (Goldens, Event Tapes, Fuzzing & Perf Guards)

- **Audits & Lints:** `ui_audit_frame_panes`, `ui_lint_layout`, `ui_lint_contrast_pixels`, `ui_lint_a11y`, `ui_lint_layout_invariance`.
- **Binary Event Tape (`lib/ui/app/tape.ultra`):** record/replay/diff multi-window `UiEvent` streams in `"UTAP"` v1 binary format (`tests/compiler/ui_tape_test.ultra`).
- **Golden & Perf CI Tests:**
  - `tests/compiler/ui_studio_golden_test.ultra`: all 7 sections of `ui_studio` + Light mode (8 pinned cross-arch BLAKE3 goldens, 0 audit/layout/contrast/a11y issues, 0 B/f warm allocs).
  - `tests/compiler/ui_golden_test.ultra` & `tests/compiler/ui_golden_metal_test.ultra`: 8 cross-arch SW goldens + live Metal determinism.
  - `tests/compiler/ui_perf_guard_test.ultra`: zero-flakiness CI guard asserting `0 B/frame` warm allocs and exact BLAKE3 across SW + Metal (1×/2×).
  - `tests/compiler/ui_macos_power_test.ultra`: idle blocking, `CVDisplayLink` start/stop, and occlusion pause/resume verification.
  - `tests/compiler/ui_fuzz_test.ultra`: 21,000+ seeded adversarial events + 2,000-frame zero-alloc RSS soak (`--soak`, `--fuzz-seeds N`).

---

## 8. Showcase Examples

| Example | What It Demonstrates |
|---|---|
| **`examples/ui_studio/`** *(flagship)* | Full multi-pane desktop app (7 sections, 24-row virtualized table, Forms + date picker, 2-pass Metal Frost & Liquid Glass, Dark/Light/System + 5 WCAG AA accent swatches, `⌘1..⌘7`/`⌘F`/`⌘,`/`Esc`, `--headless-render`, `--dump-a11y`, `--screenshot`, `--stats`, `--bench`) |
| `examples/ui_bench/` | Pure-UltraLang UI benchmark & regression gate (`5 scenes × sw/metal/vulkan × 1x/2x`, `--check bench/ui-perf-baseline.json`) |
| `examples/ui_gallery/` | Complete 25-widget `ui.kit` showcase in Dark & Light themes with 0-violation audit/contrast/a11y self-lint |
| `examples/ui_todo/` | Stateful Todo app (`UiTextField`, `UiRegionMemo`, `UiOdometer`, tabs, toasts, disk persistence, `--macos-check --stats`) |
| `examples/ui_runner_demo/` | Multi-window app (List + Inspector): live macOS/Linux/Fake drivers, `MorphSnapshot` handoff, Window-2 modal, `--stats` |
| `examples/ui_bundle/` | Native macOS `.app` (`.icns` + `Info.plist` + codesign) & Linux `.desktop` packager |
| `examples/ui_counter/`, `examples/ui_checklist/`, `examples/ui_motion_lab/` | Focused single-purpose demos (state/theme, tabs/progress, 12-token spring plots) |
| `examples/ui_smoke/`, `examples/ui_metal_hello/`, `examples/ui_hello/`, `examples/ui_linux_hello/` | Minimal platform & dual-renderer parity hosts |
| `examples/ui_web/` | WebAssembly browser host (Canvas 2D + WebGL2 + WebGPU) |

---

## 9. UI Kit 2.0 (`table`, `tree`, `combobox`, `command`)

Four zero-alloc (`0 B/frame` steady-state), pure-UltraLang complex widgets extend `lib/ui/kit/` with full keyboard navigation, `UiSemLog` ARIA metadata, and LIB-3 overlay isolation (`tests/compiler/ui_kit2_test.ultra`):

| Widget & Module | Key Capabilities | Keyboard Map | A11y (`UiSemLog`) |
|---|---|---|---|
| **`ui_kit_data_table`** (`lib/ui/kit/table.ultra`) | Sticky sortable headers (`NONE→ASC→DESC→NONE`), single/multi checkbox selection, zebra/hover/selected rows, virtualized wheel scroll + thumb, ellipsis truncation, empty/loading skeletons, callback or matrix `UiTableModel` | `↑`/`↓` focus, `Space` toggle select, `Home`/`End` jump | `role=table`, `columnheader;sort=*`, `row`, `checkbox`, `cell` |
| **`ui_kit_tree`** (`lib/ui/kit/tree.ultra`) | Hierarchical nodes, per-depth vertical guide lines, spring-driven chevron, lazy child hook (`pending_load_idx` + `msg_load`), prefix typeahead | `↑`/`↓` row, `→` expand/child, `←` collapse/parent, letters typeahead | `role=tree`, `treeitem;level=N;expanded=0\|1`, `SELECTED`/`EXPANDED` |
| **`ui_kit_combobox`** (`lib/ui/kit/combobox.ultra`) | Live `UiTextField` filter, highlighted option, clear button, `"No results"` state, viewport-bottom flip-above, LIB-3 transient overlay band `186..190` | Typing/Backspace filter, `↑`/`↓` active, `Enter` pick, `Esc` close | `combobox;controls=dd;activedescendant=*`, `listbox`, `option` |
| **`ui_kit_command_palette`** (`lib/ui/kit/command.ultra`) | Modal overlay (band `200` dim scrim + band `205` Liquid Glass card), fuzzy-scored search, Recent commands boost, right-aligned `ui_kit_kbd` hints, focus trap | `⌘K`/`Ctrl+K` (`ui_command_palette_is_trigger`), `↑`/`↓`/`Tab`, `Enter`, `Esc` | `dialog;modal=true;focus_trap=true`, `listbox`, `option` |

```ultra
// Kit 2.0 minimal usage (0 B/frame steady-state):
ui_kit_data_table u th sc.clock sc.cmds tbl mdl "dt" 2 576 MSG_SEL MSG_SORT
ui_kit_tree       u th sc.motion sc.clock sc.cmds tr "tr" 2 280 MSG_NODE MSG_LAZY
ui_kit_combobox   u th sc.layers sc.cmds cb "cb" 2 "Filter..." 9 260 280 480 MSG_PICK
ui_kit_command_palette u th sc.layers sc.cmds pal "cp" 2 MSG_EXEC
```

Try live in `examples/ui_gallery --kit2 [--palette]` and `examples/ui_studio --section 3 [--palette]`.
