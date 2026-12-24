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

### LIB-2 (High) — Open (owned by `lib/ui/render/scene_metal.ultra`): CoreText `13pt` Helvetica overflows compact 8px-per-char layout boxes in `UiSceneMetalBridge`
- **Location**: `lib/ui/render/scene_metal.ultra:59` (`__smb_ensure_coretext`, `13.0f32 * br.scale`), `lib/ui/render/scene_metal.ultra:136–185` (`__smb_emit_coretext`)
- **Visible in**: `docs/screenshots/ui_gallery-dark-metal-2x.png`, `docs/screenshots/ui_gallery-light-metal-2x.png`, `docs/screenshots/ui_gallery-dark-metal-1x.png`
- **Symptom**: Layout (`ui_measure_text`) sizes boxes for the 8×16 monospace bitmap font, while `UiSceneMetalBridge` renders CoreText Helvetica at `13pt` without scaling/fitting to the layout width or clipping to the widget box:
  - Header `"DARK"` pill: the `'K'` touches/clips the right edge of the blue capsule.
  - Header `"Cmd+G"` kbd badge: the `'G'` clips right across the right border.
  - Header `"UL"` avatar: `'U'`/`'L'` sits slightly right of center.
  - `"Primary"` button: left-aligned with extra trailing space compared to `"Second"`/`"Danger"`.
- **Suggested Fix**: Either measure CoreText advances in layout when CoreText is active, or pick a matching font size (~`11.5pt * scale`) and center/clip glyph quads within `[qx, qx + qw]` in `__smb_emit_coretext`.

### LIB-3 (High): `ui_scene_metal_set_frost_overlays(_, 2)` blurs the modal backdrop and exposes lower-band overlays above the scrim
- **Location**: `lib/ui/render/scene_metal.ultra:294–318` (`ui_scene_metal_encode`), `lib/ui/kit/overlays.ultra:137` (popover `band=180`), `:177` (menu `band=190`), `:253` (tooltip `band=230`), `:284` (toast `band=240`) vs `:68` (dialog backdrop `band=200`, card `band=210`)
- **Visible in**: `docs/screenshots/ui_gallery-modal-glass-metal-2x.png`
- **Symptom**: Two compounding issues appear when a modal dialog opens with `frost_overlays = 2`:
  1. The fullscreen dialog scrim quad (`band = 200`, `layer = 1`) is itself translated into a full-viewport `ui_frame_push_glass` pass, causing the entire viewport edge to display a rectangular glass refraction border instead of just frosting the dialog card.
  2. Non-modal overlays (`Popover` at `band=180`, `Menu` at `band=190`, `Tooltip` at `band=230`) sit in the same `UI_LAYER_OVERLAY` layer: `Tooltip` (`230`) and `Toast` (`240`) sit *above* the dialog (`210`), while `Popover` (`180`) and `Menu` (`190`) bleed sharply on top of the blurred backdrop because `ui_frame_push_glass` only captures/blurs `UI_LAYER_BASE` content (leaving overlay quads unblurred).
- **Suggested Fix**:
  1. Skip frost/glass promotion for fullscreen dim scrims (e.g. when `qw >= vp_w && qh >= vp_h`, or add a dedicated `UI_STYLE_GLASS` flag instead of promoting all `layer > 0` quads).
  2. Reserve `UI_LAYER_MODAL` (above `UI_LAYER_OVERLAY`) for modal dialogs/scrims so popovers/menus/tooltips never render above or punch through an active modal scrim.

### LIB-4 (Medium) — FIXED: HiDPI blur undersampling & scale handling in Metal separable Gaussian
- **Location**: `lib/ui/render/shaders_msl.ultra` (`gauss_sep`, `blur_h_fs`, `blur_v_fs`)
- **Before (`ui_metal_hello-dark-metal-1x.png` BLAKE3 `72fa0830ab61...`, `ui_gallery-modal-glass-metal-2x.png`)**: `gauss9` used a fixed 9-tap stride of `2.25f / u.viewport` (logical viewport), which stepped by **4.5 physical texels per tap at 2× Retina**, skipping 3.5 texels between every tap and producing quantized staircase bands (`18/28` flat `d==0` steps, `max_step = 57/255`) and double-image ghosting on 2× frosted overlays.
- **Fix**: Replaced `gauss9` with scale-aware hardware-bilinear-paired `gauss_sep(src, uv, axis, u.scale)` using actual physical texel size `1 / src.get_{width,height}()` and physical `sigma = 4.5f * max(u.scale, 1.0f)` (`rad = min(ceil(2.5 * sigma), 28)`), covering every physical texel continuously at any HiDPI scale (`1×`, `2×`, `3×`).
- **After (`ui_metal_hello-dark-metal-1x.png` BLAKE3 `82f858addb77...`, `ui_metal_hello-dark-metal-2x.png`, `ui_gallery-modal-glass-metal-2x.png`)**:
  - Synthetic sharp-edge blur gradient (10–90% / 2–98%): **12 phys px (12.00 logical pt) / 18.00 pt** at 1× (`flat_steps = 0`, `max_step = 23`) vs **23 phys px (11.50 logical pt) / 17.50 pt** at 2× (`flat_steps = 0`, `max_step = 12`).
  - Live `ui_metal_hello` frosted green right-edge 90→10% width: **12 phys px (12.00 logical pt)** at 1× vs **22 phys px (11.00 logical pt)** at 2×.
  - Cross-backend comparison: neither `lib/ui/render/sw.ultra` nor `lib/ui/render/vulkan.ultra` / `shaders_spirv.ultra` implements a backdrop Gaussian blur shader (`UI_QUAD_FROST` / `UI_QUAD_GLASS` are Metal-only today), so there is no SW/Vulkan radius discrepancy.

### LIB-5 (Medium) — Open (owned by `lib/ui/kit/controls.ultra`): `ui_kit_switch_compact` renders `"O"` instead of a circular thumb indicator, and `ui_kit_radio_group` renders `"*"`
- **Location**: `lib/ui/kit/controls.ultra` (`ui_kit_switch_compact`, `ui_kit_radio_group`)
- **Visible in**: `docs/screenshots/ui_gallery-dark-metal-2x.png`, `docs/screenshots/ui_gallery-light-metal-2x.png`
- **Symptom**: Using ASCII `"O"` and `"*"` as glyphs inside rounded shapes looks noticeably off-center under proportional CoreText (`"*"` sits near the top of the radio circle, `"O"` is off-center in the compact switch).
- **Suggested Fix**: Render inner rounded quad dots (`radius = h/2`) for the compact switch thumb and selected radio dot so they stay geometrically centered across SW, Metal CoreText, and Vulkan.
