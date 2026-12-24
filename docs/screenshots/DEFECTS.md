# UltraLang UI Toolkit — Visual QA Defect Report

Every PNG in `docs/screenshots/` was rendered live and visually inspected at full resolution.
Defects in example files were fixed and re-captured; defects inside `lib/ui/**` were **not** edited here and are documented below with exact `file:line`, root cause, and visual evidence for follow-up.

---

## Part 1 — Example Defects Fixed & Re-Captured

### EX-1 (High): `ui_todo` toast overlapped title header at `(0, 0)`
- **File**: `examples/ui_todo/main.ultra`
- **Before**: `ui_kit_toast_stack` was placed directly as a child of `ui_stack_begin` without alignment, causing the `"Task saved  x"` toast to render at `(0, 0)` directly on top of `"UltraLang Todo"` and `"ACTIVE"`.
- **Fix**: Wrapped `ui_kit_toast_stack` inside a full-size bottom-right aligned overlay `ui_col` (`UI_ALIGN_END` / `UI_JUSTIFY_END`, 12px padding).
- **After (`ui_todo-dark-sw-1x.png`)**: Title header is 100% unobstructed and `"Task saved  x"` floats cleanly in the bottom-right corner.

### EX-2 (High): `ui_checklist` toast overlapped title header and progress bar at `(0, 0)`
- **File**: `examples/ui_checklist/main.ultra`
- **Before**: Same `ui_stack_begin` placement bug as `ui_todo` — `"Item added  x"` occluded `"UltraLang Release"` and the left end of the progress bar.
- **Fix**: Wrapped `ui_kit_toast_stack` inside a bottom-right aligned overlay `ui_col` (12px padding).
- **After (`ui_checklist-dark-sw-1x.png`)**: Title, `"WIP"` badge, and progress bar are completely unobstructed; toast sits cleanly bottom-right.

### EX-3 (Medium): `ui_motion_lab` lacked title, axis labels, and curve legend
- **File**: `examples/ui_motion_lab/main.ultra`
- **Before**: Rendered 4 unlabeled colored curves on a bare 320×200 dark canvas with no title, axis ticks, or token names.
- **Fix**: Expanded canvas to 380×240, added `"Motion Lab - Spring Tokens"` header, framed plot surface, `1.0` / `0.0` axis tick labels, and a 4-color legend (`Bouncy`, `Snappy`, `Default`, `Gentle`).
- **After (`ui_motion_lab-dark-sw-1x.png`)**: Self-explanatory plot with crisp legibility.

### EX-4 (Low): `ui_counter` card pinned top-left with asymmetric dark gutter
- **File**: `examples/ui_counter/main.ultra`
- **Before**: Card sat top-left inside the 380×180 viewport, leaving ~100px of empty dark space on the right.
- **Fix**: Centered root column (`UI_ALIGN_CENTER` + `UI_JUSTIFY_CENTER`).
- **After (`ui_counter-dark-sw-1x.png`)**: Balanced card with symmetric margins on all four sides.

### EX-5 (Low): `ui_gallery` excessive empty right margin & `ui_metal_hello` badge text left-offset
- **Files**: `examples/ui_gallery/main.ultra`, `examples/ui_metal_hello/main.ultra`
- **Before**:
  - `ui_gallery` reserved a 300px right column in a 640×460 viewport while the right `HUG` surface only measured ~195px wide, leaving ~115px of blank right margin.
  - `ui_metal_hello` drew `"METAL M4 LIVE"` at `x = 84.0f32`, visibly left-biased inside its green capsule (`x = 64..216`).
- **Fix**: Tightened `ui_gallery` to `540×450` (left col 300px, right col 204px); shifted `"METAL M4 LIVE"` to `x = 92.0f32`.
- **After (`ui_gallery-dark-metal-2x.png`, `ui_metal_hello-dark-metal-1x.png`)**: Balanced margins and centered pill caption.

---

## Part 2 — Library-Level Defects (`lib/ui/**`)

### LIB-1 (High) — FIXED: `ui_begin_memo` replayed stale `style_id`s from a previous frame's cleared style arena
- **Location**: `lib/ui/core.ultra` (`UiMemoCache`, `ui_style_read_into`, `ui_core_style_hash`, `ui_begin_memo`, `ui_end_memo`), `lib/ui/slab/memo.ultra` (`ui_col_rev_begin`, `ui_row_rev_begin`)
- **Before (`ui_todo-dark-sw-1x.png`, BLAKE3 `e7d17f43d852...`)**: On frame 2+ (`memo_hits >= 1`), `ui_core_begin_frame` reset `u.styles`, causing replayed numeric `style_id`s to resolve to wrong styles: `"UltraLang Todo"` turned muted grey, `"ACTIVE"` lost its blue accent pill fill, and `"ON"` rendered as a misaligned dark rectangle.
- **Fix**: Added a persistent content-deduplicated `styles: UiStyleTable` + pre-allocated scratch `tmp_style: UiStyle` to `UiMemoCache` (0 warm-frame heap allocations). On memo miss (`ui_end_memo`), each node's resolved `UiStyle` value is copied into `m.styles` by value. On memo hit (`ui_begin_memo`), each replayed node's `UiStyle` value is re-interned into the current frame's `u.styles` in O(1) with 0 heap allocs. Updated `ui_col_rev_begin` / `ui_row_rev_begin` to hash the container style's content (`ui_core_style_hash u style_id`) rather than raw arena index so style mutations invalidate cleanly and shifted frame indices never cause spurious misses.
- **After (`ui_todo-dark-sw-1x.png`, BLAKE3 `011f6ba5a108...`)**: `"UltraLang Todo"` is crisp white `th.fg`, `"ACTIVE"` is a blue accent rounded pill, and `"ON"` is a green rounded switch with centered text; `ui_bench` `todo/sw/1x` holds **0 Alloc B/f | 0 FrameAllocs**; `tests/compiler/ui_visual_gallery_test.ultra` verifies bit-identical BLAKE3 between memoized and non-memoized renders across 4 frames with shifting style IDs plus style & prop invalidation.

### LIB-2 (High) — **FIXED**: CoreText `13pt` Helvetica overflows compact 8px-per-char layout boxes in `UiSceneMetalBridge`
- **Location**: `lib/ui/render/scene_metal.ultra` (`__smb_ensure_ct_font`, `__smb_push_fitted_ct_glyph`, `__smb_emit_coretext_line`, `__smb_emit_coretext`)
- **Visible in**: `docs/screenshots/ui_gallery-dark-metal-2x.png`, `docs/screenshots/ui_gallery-light-metal-2x.png`, `docs/screenshots/ui_gallery-dark-metal-1x.png`
- **Fix Applied**: Sized CoreText Helvetica to `12.5pt * scale`, cached exact CoreText typographic advance `adv_pt = m.width / scale` alongside tight `bw = ceil(m.width) + 2` in the O(1) atlas cache (0 warm allocs), fit-scaled glyphs uniformly (`clamp(box_w / adv_pt, 0.72, 1.0)`) + clipped when exceeding the layout box `[x, y, max_w, max_h]`, centered short single-word pills/avatars (`max_w <= 48`) horizontally & vertically, and added multi-line `\n` splitting.
- **Verification**: `tests/compiler/ui_metal_text_fit_test.ultra` (`lib2_and_lib3_metal_coretext_ink_bbox_and_modal_glass_isolation`) measures actual GPU-rendered ink bboxes at 1× and 2× for `"DARK"`, `"Cmd+G"`, `"UL"`, and `"Row1\nRow2"` and asserts zero overflow; visually confirmed clean margins in re-captured `ui_gallery-*-metal-{1x,2x}.png` and `ui_studio_*.png`.

### LIB-3 (High) — **FIXED**: `ui_scene_metal_set_frost_overlays(_, 2)` blurs the modal backdrop and exposes lower-band overlays above the scrim
- **Location**: `lib/ui/render/scene_metal.ultra` (`ui_scene_metal_encode`), `lib/ui/kit/overlays.ultra` (band hierarchy + `ui_kit_tooltip` moved `230/235 → 196/197`), `lib/ui/kit/kit.ultra` (`ui_kit_dialog` scrim moved `180 → 200`, card `200 → 205`)
- **Visible in**: `docs/screenshots/ui_gallery-modal-glass-metal-2x.png`
- **Fix Applied**:
  1. Codified strict overlay z-order (`180..199` non-modal transient overlays including Popover/Select/Menu/Tooltip; `200..219` Modal tier: band `200` scrim, band `205` card, band `208..210` text/buttons; `240..249` system toasts).
  2. Never promote fullscreen dim scrims (`draw_band == 200` or viewport-sized) or small buttons (`< 96×44`) to `UI_QUAD_FROST` / `UI_QUAD_GLASS` — only sheet/dialog panels get the glass pass while the scrim stays a clean dark translucent dim.
  3. When a modal is active (`band 200` present), hide non-modal overlays below modal z (`band < 200`) in `ui_scene_metal_encode` so Popover/Select/Menu/Tooltip never cut through the scrim.
- **Verification**: `tests/compiler/ui_metal_text_fit_test.ultra` asserts `glass_cnt == 1` (card only), dark viewport edge pixel (`luma < 40`), and `0` un-dimmed bright Popover/Tooltip pixels above the scrim; visually confirmed in re-captured `ui_gallery-modal-glass-metal-2x.png`. (SW also now dims Tooltip behind the band-200 scrim automatically.)

### LIB-4 (Medium) — FIXED: HiDPI blur undersampling & scale handling in Metal separable Gaussian
- **Location**: `lib/ui/render/shaders_msl.ultra` (`gauss_sep`, `blur_h_fs`, `blur_v_fs`)
- **Before (`ui_metal_hello-dark-metal-1x.png` BLAKE3 `72fa0830ab61...`, `ui_gallery-modal-glass-metal-2x.png`)**: `gauss9` used a fixed 9-tap stride of `2.25f / u.viewport` (logical viewport), which stepped by **4.5 physical texels per tap at 2× Retina**, skipping 3.5 texels between every tap and producing quantized staircase bands (`18/28` flat `d==0` steps, `max_step = 57/255`) and double-image ghosting on 2× frosted overlays.
- **Fix**: Replaced `gauss9` with scale-aware hardware-bilinear-paired `gauss_sep(src, uv, axis, u.scale)` using actual physical texel size `1 / src.get_{width,height}()` and physical `sigma = 4.5f * max(u.scale, 1.0f)` (`rad = min(ceil(2.5 * sigma), 28)`), covering every physical texel continuously at any HiDPI scale (`1×`, `2×`, `3×`).
- **After (`ui_metal_hello-dark-metal-1x.png` BLAKE3 `82f858addb77...`, `ui_metal_hello-dark-metal-2x.png`, `ui_gallery-modal-glass-metal-2x.png`)**:
  - Synthetic sharp-edge blur gradient (10–90% / 2–98%): **12 phys px (12.00 logical pt) / 18.00 pt** at 1× (`flat_steps = 0`, `max_step = 23`) vs **23 phys px (11.50 logical pt) / 17.50 pt** at 2× (`flat_steps = 0`, `max_step = 12`).
  - Live `ui_metal_hello` frosted green right-edge 90→10% width: **12 phys px (12.00 logical pt)** at 1× vs **22 phys px (11.00 logical pt)** at 2×.
  - Cross-backend comparison: Metal (`shaders_msl.ultra`), Linux Vulkan (`shaders_spirv.ultra`), WebGPU (`webgpu.ultra`), and Software/Canvas 2D (`render/sw_glass.ultra`) all implement scale-aware 2-pass separable Gaussian blur (`sigma = 4.5 * max(scale, 1)`).

### LIB-5 (Medium) — **FIXED**: `ui_kit_switch_compact` renders `"O"` instead of a circular thumb indicator, and `ui_kit_radio_group` renders `"*"`
- **Location**: `lib/ui/kit/controls.ultra` (`ui_kit_switch_compact`, `ui_kit_radio_row`)
- **Visible in**: `docs/screenshots/ui_gallery-dark-metal-2x.png`, `docs/screenshots/ui_gallery-light-metal-2x.png`, `examples/ui_studio/screenshots/studio_dark.png`
- **Fix Applied**: Replaced `"O"`/`"."` in `ui_kit_switch_compact` with a `28×16` capsule pill + spring-animated `10×10` circular white thumb (`radius = 5`), and replaced `"*"` in `ui_kit_radio_row` with a `16×16` circular ring (`radius = 8`) + pixel-centered `6×6` circular white inner dot (`radius = 3`, offset `5,5`).
- **Verification**: `tests/compiler/ui_metal_text_fit_test.ultra` (`lib5_geometric_compact_switch_and_radio_dot_centered`) verifies zero `"O"`/`"*"` text commands and centered white dot geometry across SW and Metal 1×/2×; visually confirmed in re-captured `ui_gallery` and `ui_studio` screenshots.

---

## Part 3 — Cross-Backend Feature Gaps & Visual Parity (v0.88.0)

### AUDIT-1 (**FIXED across ALL 4 backends: Metal, Vulkan, WebGPU, Software/Canvas 2D**): Backdrop Gaussian blur (`UI_QUAD_FROST` / `UI_QUAD_GLASS`)
- **Linux Vulkan (`shaders_spirv.ultra`, `vulkan.ultra`, `scene_vulkan.ultra`)**: Implemented 2-pass separable Gaussian blur (`step_uv = 2.25f * scale / viewport`, matching Metal's HiDPI LIB-4 radius at 1× and 2×) + Liquid Glass (`QUAD_FROST`/`QUAD_GLASS`) + proportional FreeType/HarfBuzz dynamic glyph atlas (`12.5pt * fscale * scale`, open-addressed cache + eviction, automatic bitmap fallback, `Alloc B/f = 0`, `warm_uploads = 0`).
- **LIB-3 & LIB-4 verified live on Vulkan** on Linux x86-64 (`debian:bookworm-slim` + Mesa Lavapipe + `VK_LAYER_KHRONOS_validation`, 0 validation errors) in `docs/screenshots/linux_gallery_vulkan_{dark,light,modal-glass}_{1x,2x}.png`: pre-modal overlays stay dimmed behind the fullscreen scrim; glass applies only to dialog/sheet panels.
- **Software Rasterizer & Browser Canvas 2D Fallback (`render/sw_glass.ultra`, `render/sw.ultra`)**: Implemented zero-allocation row-rolling 2-pass separable fixed-point Gaussian blur (`sigma = 4.5 * clamp(scale, 1, 2)`, max radius 18 px, power-of-2 integer weights summing to 1024/2048 for bit-exact cross-host determinism) + rounded SDF clip, translucent tint, crisp Frost border, subtle top sheen, and seamless Liquid Glass Fresnel specular rim for both `UiSwDrawList` (`ui_sw_dl_emit_glass` + LIB-3 modal panel promotion) and `UiFrameBuffers` (`ui_sw_render_frame_buffers`).
- **LIB-3 & Perf #7 verified for SW & Canvas 2D**: Fullscreen modal scrims are never blurred, pre-modal overlays remain dimmed behind the scrim, non-glass scenes keep 0 bytes allocated & identical BLAKE3, and warm modal-glass frames allocate `0 B/f` (`tests/compiler/ui_sw_glass_test.ultra`, `ui_bench --backend sw --check`, live native SW 1×/2× captures, and live headless Chrome `--disable-gpu` Wasm32 `?app=gallery&renderer=2d` modal capture).

### STUDIO-1 (Low) — **FIXED (`f901eb7`)**: Minor layout & version-label polish in `ui_studio` SW renders
- **Location**: `examples/ui_studio/main.ultra`
- **Before**: Top-left badge read `"v0.87"`, `"Pure UltraLang GUI"` callout stopped ~80px short of right edge (`HUG`), and SW mode still showed `"METAL 2X"` / `"Studio ready (Metal 2x)"`.
- **After (`docs/screenshots/reference/ui_studio-{dark,light}-sw-1x.png`, BLAKE3 `1f72d06356b8...` / `3e8968681dad...`)**: Visually verified — top-left badge reads `"v0.88"`, callout fills width cleanly flush with `Quick Actions` & `M4 Pro Renderer Latency`, header badge reads `"SW 1X"`, and toast reads `"Studio ready (SW 1x)  x"`. 100% byte-identical across macOS arm64 and Linux x86-64.
