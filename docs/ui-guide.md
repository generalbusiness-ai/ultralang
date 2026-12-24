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

You can import `use ui` for the full root facade, or import only the headless modules you need (which emits static `extern=0` ELF/Wasm binaries with zero OS FFI):

| Layer | Modules | Purpose |
|---|---|---|
| **Core & Layout** | `ui/core`, `ui/layout`, `ui/ui`, `ui/slab/memo` | Retained 4-phase SoA slab (`Decl`→`Laid`→`Shown`), 64-bit hierarchical `Id`, frame-scoped `StyleId` interner, flex/row/col/stack/scroll/grid solver (`1/64 pt`), Fenwick `UiVList`, `UiRev` / `UiRegionMemo` zero-alloc subtree memoization |
| **Tokens & Text** | `ui/tokens/theme`, `ui/tokens/text_wrap`, `ui/tokens/bidi`, `ui/tokens/rich_text`, `ui/text/bitmap`, `ui/text/metrics`, `ui/text/field`, `ui/text/document` | Dark/Light `UiThemeSpec`, WCAG 2.1 contrast (`ui_contrast_ratio`, `ui_wcag_aa`/`aaa`), DTCG JSON export, UTF-8 grapheme segmentation + word wrap + ellipsis, UAX #9 Bidi, `UiRichDoc`, measurement cache + `SoftBreaks`, single-line `UiTextField` (1 MiB undo/redo, IME), multi-line `UiDocument` (multi-pane selection remapping) |
| **Motion** | `ui/motion/spring`, `ui/motion/morph` | Exact closed-form damped harmonic springs (`UiSpring`/`UiSpringSegment`), 12 motion tokens (`UI_MOTION_INSTANT..CAMERA`), virtual `UiClock`, `UiMotionBook` FLIP tracks, cross-window `UiMorphSnapshot` (`"UMRP"` binary handoff) |
| **Routing & App** | `ui/routing`, `ui/sem`, `ui/app/scene`, `ui/app/runner`, `ui/app/tape`, `ui/app/fuzz`, `ui/app/driver_macos`, `ui/app/driver_linux`, `ui/app/bundle`, `ui/app/a11y_bridge`, `ui/a11y`, `ui/menu` | ABA-safe generational `UiControlRegistry`, `UiEphemera`, 7-tier `UiLayerPlan`, auto-emitted `UiSemLog` + `ui_lint_a11y` + `UiSemTree` / macOS `NSAccessibility` sync, 4-phase `UiScene`, multi-window `UiRunner` + AppKit/X11/Fake drivers, `"UTAP"` v1 binary `UiEventTape`, deterministic `UiFuzzRng` fuzzer, `.app`/`.icns`/`.desktop` packager, `UiNativeMenu` |
| **Widget Kit (25)** | `ui/kit/kit`, `ui/kit/controls`, `ui/kit/display`, `ui/kit/overlays` | Complete 25-widget library (auto Dark/Light theme-aware via `Ui.theme_mode`, WCAG 2.1 AA verified; see §3 below) |
| **2D & Renderers** | `ui/gpu_abi`, `ui/framebuffer`, `ui/canvas`, `ui/render/sw`, `ui/render/metal`, `ui/render/shaders_msl` | Shared `@repr(C, nopad)` GPU ABI structs, 2D vector canvas (`UiCanvasCtx` lines/Béziers/arcs/paths/drift/icons), pure-Ultra RGBA8 SW rasterizer (`ui_sw_render_backend`), Apple Metal 2D instanced GPU backend (incl. 2-pass `QUAD_FROST` / `QUAD_GLASS` Liquid Glass + `IconRun` atlas) |
| **Testing & Lint** | `ui/inspect/fake_shell`, `ui/inspect/png`, `ui/inspect/audit`, `ui/inspect/lint`, `ui/inspect/metrics`, `ui/app/tape`, `ui/app/fuzz` | `UiFakeShell`, `"UTAP"` v1 binary `UiEventTape` + `ui_tape_diff`, `UiFuzzRng` adversarial event generator, pure-Ultra PNG encoder/decoder, post-encode `ui_audit_frame_panes`, `ui_lint_layout`, `ui_lint_contrast_pixels`, `ui_lint_a11y`, `ui_lint_layout_invariance`, `UiHisto`/`UiFrameMetrics` |
| **Platform Hosts** | `ui/platform/host`, `ui/platform/macos`, `ui/platform/macos_ext`, `ui/platform/linux`, `ui/platform/desktop`, `ui/caps`, `ui/text/coretext`, `ui/text/linux` | Native AppKit (Retina/HiDPI 2×, per-window `ui_macos_poll_events_window`, system theme, live-resize, clipboard, `SurfaceMode`, notifications, Keychain), Linux X11 + Wayland (`xdg-shell`/`wl_shm`) + Fontconfig/FreeType/HarfBuzz + X11 clipboard/MIT-SHM + desktop services, `UiCaps.scale`/`dpi` |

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

## 5. Multi-Window Drivers, Retina/Theme & Native Packaging

- **Multi-window `UiRunner` (`lib/ui/app/runner.ultra`)**: each open window owns an independent `UiScene` and `UiLayerPlan` (a modal dialog in Window 2 never occludes Window 1), repeating/one-shot timers (`ui_runner_every`, `ui_runner_at`), fd readiness watchers (`ui_runner_watch_fd`), and cross-window `MorphSnapshot` binary handoff (`"UMRP"` v1 + spring FLIP via `ui_morph_step`).
- **Platform Driver Adapters**:
  - `lib/ui/app/driver_macos.ultra` (`UiMacRunner`): drives live multi-window macOS `NSWindow`s on a shared `UiMacPlatform`, pairing with `platform/macos.ultra`'s per-window Cocoa event filter (`ui_macos_poll_events_window`) and live `setTitle:`.
  - `lib/ui/app/driver_linux.ultra` (`UiLinuxRunner`): drives live Linux X11 multi-window apps (`ui_linux_runner_new`) or deterministic headless mock tests via `ui_linux_runner_new_with_ops` (`UiX11MockOps`).
  - `ui_fake_runner_new`: headless multi-window runner producing bit-identical PNGs to live macOS windows (`examples/ui_runner_demo/main.ultra`).
- **Retina / HiDPI & System Theme**: query `ui_caps_detect` (`UiCaps.scale`, `UiCaps.dpi`, `UiCaps.dark_mode`) and call `ui_scene_set_theme_mode sc (if caps.dark_mode != 0 then UI_THEME_DARK else UI_THEME_LIGHT end)`. `UiScene` syncs `Ui.theme_mode` automatically so all 25 `ui.kit` widgets adapt with 0 WCAG 2.1 AA contrast violations in both Dark and Light modes.
- **One-Command Native Packaging (`lib/ui/app/bundle.ultra`, `examples/ui_bundle/`)**: packages compiled UltraLang GUI binaries into signed macOS `.app` bundles (with pure-Ultra `.icns` icon encoder + `Info.plist`) and Linux XDG `.desktop` entries with zero external build tools.

---

## 6. Accessibility (`sem.ultra`, `a11y_bridge.ultra`, `ui_lint_a11y`)

Every widget in `lib/ui/kit/*` automatically emits semantic metadata (role, label, value, checked/selected/expanded/modal/focusable flags, sequential focus order) into the strictly-headless `UiSemLog` attached to `Ui.sem` (reused per frame with 0 warm-frame heap allocs):

- **Bounds & incremental diff**: `ui_scene_end_frame` resolves post-layout `UiShown` rects onto every semantic node; `ui_scene_sem sc` reads the log and `ui_scene_sem_diff sc` computes `added`/`changed`/`removed` node IDs.
- **Native macOS sync (`lib/ui/app/a11y_bridge.ultra`)**: `ui_scene_sem_tree sc` converts `UiSemLog` into `lib/ui/a11y.ultra`'s `UiSemTree` (48 B packed `UiA11yNode` + `ui_sem_tree_diff`), and `ui_macos_sync_scene_a11y win sc` pushes live widget descriptions to `NSWindow` via `setAccessibilityLabel:`.
- **Accessibility linting**: `ui_lint_a11y sem u fb bg_rgba` checks missing labels on interactive roles, duplicate IDs, unreachable/zero-size/offscreen focus targets, and WCAG 2.1 AA contrast.

---

## 7. Testing & Hardening Your UI (Goldens, Event Tapes & Fuzzing)

Every UI app can be tested deterministically with **zero OS window** and **zero allocations on warm frames**:

- **Region memoization**: wrap expensive subtrees in `ui_col_rev_begin` / `ui_row_rev_begin` keyed on `UiRev` cells and assert `u.frame_allocs == 0` and `rm.stats.hits > 0`.
- **Auditing & linting**:
  - `ui_audit_frame_panes u dl` — text overflow, out-of-bounds panes, invalid clip indices.
  - `ui_lint_layout u` — sibling overlap, unclipped child overflow, non-concentric radii.
  - `ui_lint_contrast_pixels u fb bg 4.5 lr` — WCAG 2.1 AA contrast across rendered pixels (assert `0` violations in both Dark and Light themes, as in `examples/ui_gallery/main.ultra`).
  - `ui_lint_a11y sem u fb bg` — semantic accessibility audit.
- **Binary Event Tape Record/Replay (`lib/ui/app/tape.ultra`)**: record timestamped multi-window `UiEvent` flows into `"UTAP"` v1 binary blobs (`ui_event_tape_encode`/`ui_event_tape_decode`), diff tapes with `ui_tape_diff`, and replay deterministically into `UiScene` or `UiRunner` (`tests/compiler/ui_tape_test.ultra`).
- **Golden-Image Regression Tests**:
  - `tests/compiler/ui_golden_test.ultra`: 8 strictly headless cross-arch BLAKE3 goldens (Counter, Canvas, RichText, Multi-Window W1/W2, 25-Widget Gallery Dark & Light with 0-contrast assertion, and Event-Tape Flow). Refresh after intentional visual changes by building and running with `--update`.
  - `tests/compiler/ui_golden_metal_test.ultra`: SW golden + live Metal GPU determinism (`frame1 == frame2`) + >=98% SW↔Metal pixel parity.
- **Deterministic Fuzz & 2,000-Frame Leak Soak (`lib/ui/app/fuzz.ultra`, `tests/compiler/ui_fuzz_test.ultra`)**:
  - Drives 21,000+ seeded adversarial events (out-of-bounds/negative/huge coords, valid + invalid UTF-8 bytes, all modifier combos, nonexistent window IDs, extreme viewports `0x0..16384x16384`, 10k-deep nesting, and full `"UTAP"` prefix/header fuzzing) asserting zero traps, layout/semantic invariants, bounded queues, and cross-arch BLAKE3 determinism. Run custom seed counts with `--fuzz-seeds N` or the 2,000-frame zero-warm-alloc RSS soak with `--soak`.

---

## 8. Showcase Examples

Run any showcase headless with `--headless-render`:

| Example | What It Demonstrates |
|---|---|
| `examples/ui_gallery/main.ultra` | Complete **25-widget** `ui.kit` showcase in Dark & Light themes with `audit` + `contrast` (0 violations) + `a11y` self-lint and `--headless-render` |
| `examples/ui_todo/main.ultra` | Full Todo app: `UiTextField`, checkboxes, scrolling list, `UiRegionMemo`, `UiOdometer`, filter tabs, toast stack, and disk persistence with `ResultI64`/`StdErr` |
| `examples/ui_runner_demo/main.ultra` | Multi-window app (Main List + Inspector): live macOS `UiMacRunner` / Linux `UiLinuxRunner` / headless `UiFakeRunner`, `MorphSnapshot` handoff, repeating timer, Window-2 modal, `--screenshot <prefix>` |
| `examples/ui_bundle/main.ultra` | One-command native macOS `.app` bundle (`.icns` + `Info.plist` + ad-hoc codesign) & Linux `.desktop` packager |
| `examples/ui_counter/main.ultra` | Counter app with Dark/Light theme switch, spring `UiOdometer`, and zero-issue self-lint |
| `examples/ui_checklist/main.ultra` | Release checklist app exercising tabs, progress bar, badges, and toasts |
| `examples/ui_motion_lab/main.ultra` | Closed-form spring trajectories plotted on `UiCanvasCtx` across all 12 motion tokens |
| `examples/ui_smoke/main.ultra` | Live SW ↔ Apple Metal dual-renderer parity showcase (`--headless-render`) |
| `examples/ui_metal_hello/main.ultra` | Native macOS `CAMetalLayer` GPU window |
| `examples/ui_hello/main.ultra` | Native macOS AppKit software-framebuffer window |
| `examples/ui_linux_hello/main.ultra` | Native Linux X11 (`libX11.so.6`) software-framebuffer window |
