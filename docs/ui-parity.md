# UltraLang GUI Toolkit Parity Tracker (`lib/ui/` vs. Blood Lang `pkg/ui/`)

- **Design Spec:** [`docs/rfds/RFD0033-ui-toolkit.md`](rfds/RFD0033-ui-toolkit.md)
- **Reference Baseline:** Blood Lang `pkg/ui/` (`https://github.com/anomalyco/blood`, commit `5f7f56eba52d`, 2026-12-24)
- **Status Legend:**
  - `Not Started` — not yet implemented
  - `In Progress` — active worktree / partial landing
  - `Partial` — core subset working, remaining edge cases noted
  - `Done` — feature parity reached and covered by headless + live tests
  - `Deferred` — explicitly scoped outside current milestones (e.g. mobile/web/terminal)

> **Maintenance Rule:** Whenever a commit lands work under `lib/ui/`, update the matching rows and summary counts below in the same commit.

---

## Summary Progress

| Milestone | Scope | Total Items | Done | In Progress | Not Started |
|---|---|---:|---:|---:|---:|
| **M1** | Window, Events, Framebuffer, Headless Core, PNG | 12 | 12 | 0 | 0 |
| **M2** | 2D Drawing, GPU ABI, Dual Renderers (SW + Metal), Text/Fonts, Theming | 12 | 12 | 0 | 0 |
| **M3** | Retained Slab, Layout, Springs, Routing, Single-Line Field, Core Kit (29 rows) | 29 | 29 | 0 | 0 |
| **M4** | Full Parity (VList, Memo, Bidi/Rich/Editor, Morph, Multi-Win, Kit M4 + Kit 2.0, Lint/Audit/Metrics, Platform/Linux + Vulkan Glass/FreeType, Packaging) | 28 | 28 | 0 | 0 |
| **Deferred / Post-M4** | Web (Done!), Windows Tier 3, iOS, Android, Embeddable Terminal | 5 | 1 | 0 | 4 |

---

## 1. Core Geometry, Identity & Color

| Feature | Blood Reference (`pkg/ui/...`) | UltraLang Target (`lib/ui/...`) | Milestone | Status |
|---|---|---|---|---|
| `Rect`, `nonneg_f32`, `contains`, `inset`, `split_left`/`top`, `intersect`, `snapped_edge` | `ui.blood` | `core.ultra` (`UiRect`, `ui_rect_*`, `ui_snapped_edge`) | M1 | Done |
| 64-bit order-sensitive hierarchical `Id` (`ROOT_KEY`, `child`, `child_bytes`, `index`) | `ui.blood` | `core.ultra` (`ui_id_root`, `ui_id_child`, `ui_id_index`, `ui_id_push`/`pop`) | M1 | Done |
| `Color` (sRGB ↔ linear, `from_rgb`, `over_srgb`, `mix_srgb`, premultiplied packing) | `gpu/abi.blood` | `core.ultra`, `framebuffer.ultra` (`ui_rgba`, `ui_rgb`, `ui_blend_over`, `ui_color_mix_srgb`, binary16) | M1 | Done |
| `Axis`, `Size`, `Insets` (`unset`/`zero`/`all`/`xy`), `OpacityWindow` | `ui.blood`, `slab/slab.blood` | `core.ultra` (`UI_AXIS_*`, `UI_SIZE_*`, `UiInsets`, `ui_insets_*`) | M1 | Done |
| `UiFramebuffer` (RGBA8/BGRA8 buffer, pixel probes, BLAKE3 checksum) | `window/shell.blood` (`read_pixels`) | `framebuffer.ultra` (`UiFramebuffer`, `ui_fb_*`) | M1 | Done |

## 2. Events, Window Lifecycle & Platform Hosts

| Feature | Blood Reference (`pkg/ui/...`) | UltraLang Target (`lib/ui/...`) | Milestone | Status |
|---|---|---|---|---|
| Wire event types (`EV_TICK`..`EV_REOPEN`, key codes `0xF700..`, mods, wheel phases) | `window/core.blood`, `ui_host_abi.h` | `event.ultra` (`UiEvent`, `UiEventQueue`, `UI_EVT_*`, `UI_MOD_*`, `UI_KEY_*`) | M1 | Done |
| Capability bitmask (15 active + 3 reserved `CAP_*`) & `DisplayMetrics` | `window/caps.blood`, `window/display.blood` | `caps.ultra` (`UiCaps`, `UiDisplayMetrics`, `ui_caps_detect_macos`, `ui_caps_headless`) | M1 | Done |
| Unified `WindowHost` vtable (open/close/visible/title/theme/cursor/poll/present/readback) | `host/abi.blood`, `window/shell.blood` | `platform/host.ultra` (`UiHostEvent` 24B C-ABI, `UiHost` polling driver) | M1 | Done |
| macOS AppKit window, event loop, Retina scale & framebuffer present (pure FFI) | `mac/shell_mac.m` | `platform/macos.ultra` (`ui_macos_*`: AppKit window, event loop, timer, CALayer present, offscreen CG) | M1 | Done |
| Compiler FP/HFA FFI (`ffi_call_fp`) for `NSRect`/`CGFloat`/CoreText calls | *(native `.m` in Blood)* | `lib/compiler/{ir,arm64,x86_64,c99}.ultra` (`ffi_call_fp`, RFD0032 Slice 2) | M1 | Done |
| macOS live-resize modal relayout callback & `NSWindowDelegate` trampoline | `window/shell.blood`, `mac/shell_mac.m` | `platform/macos_ext.ultra` (`UltraUiWindowDelegate` via W^X `ffi_callback_ref`) | M3 | Done |
| macOS clipboard (text), cursor shapes, fullscreen toggle, global hotkeys, haptics | `mac/shell_mac.m`, `slab/field.blood` | `platform/macos_ext.ultra` (`NSPasteboard`, `NSCursor`, `toggleFullScreen:`, Carbon `RegisterEventHotKey`, `NSHapticFeedbackManager`) | M3 | Done |
| macOS `SurfaceMode` (`FloatingPanel`, `OverlayHud`, `WindowLevel`, `set_overlay_hits`) | `host/abi.blood`, `mac/shell_mac.m` | `platform/macos_ext.ultra` (`ui_macos_window_set_surface_mode`, `set_overlay_hits`) | M4 | Done |
| Linux X11/XCB window + event loop + software framebuffer (`XPutImage`/SHM) | `linux/x11_linux.c`, `linux/shell_linux.c` | `platform/linux.ultra` + `platform/host.ultra` (`ui_host_open_linux`, `libX11.so.6` polling + MIT-SHM `XShmPutImage`/`XPutImage` fallback + `CLIPBOARD`/`UTF8_STRING`/`TARGETS` copy/paste, live Xvfb + mock vtable verified, `examples/ui_linux_hello`) | M4 | Done |
| Linux Wayland (`xdg-shell`, `wlr-layer-shell`, `xkbcommon`) + Vulkan/wgpu | `linux/wayland_linux.c`, `linux/wgpu_linux.c` | `platform/linux_wayland.ultra` + `platform/host.ultra` (`ui_host_open_wayland`, `libwayland-client.so.0` + W^X `ffi_callback_ref` listeners + `xdg-shell` + `memfd_create`/`wl_shm` + `libxkbcommon.so.0`, live `weston --backend=headless-backend.so` + mock vtable verified; `examples/ui_linux_hello --wayland`) | M4 | Done |

## 3. GPU Draw-List ABI, 2D Canvas & Renderers

| Feature | Blood Reference (`pkg/ui/...`) | UltraLang Target (`lib/ui/...`) | Milestone | Status |
|---|---|---|---|---|
| C-ABI GPU structs (`QuadInst`, `GlyphInst`, `StrokeInst`, `TriInst`, `ImageInst`, `TextRun`, `IconRun`, `ClipRect`) | `gpu/abi.blood`, `mac/ui_types.h` | `gpu_abi.ultra` (`struct C` + `comptime assert`, `UiFrameBuffers`, `UiRenderBackend`, shared by SW & Metal) | M2 | Done |
| 2-layer + ascending 8-bit DrawBand encoder (`encode_gpu`) & `ClipIndex` dedup | `gpu/encode.blood`, `gpu/clip_index.blood` | `render/sw.ultra` (`UiSwDrawList`, `ui_build_draw_list`, `ui_sw_dl_intern_clip`) | M2 | Done |
| Local paint marks (`paint_rect`, `paint_text`) & `live_box` fast updates | `gpu/paint_rect.blood`, `gpu/paint_text.blood`, `window/live_box.blood` | `app/scene.ultra` (`UiPaintMarks`, `ui_paint_rect`, `ui_paint_text`) | M2 | Done |
| 2D vector canvas (`Ctx`: lines, arcs, rings, quad Béziers, tris, caps, feathering, `Drift`) | `canvas.blood` | `canvas.ultra` (`UiCanvasCtx`, `ui_canvas_*`, `UI_DRIFT_{SLIDE,FILL,SPIN}`, paths, icons) | M2 | Done |
| Pure-UltraLang RGBA8 software rasterizer (SDF rounded rects, borders, shadows, gradients, tris, strokes, images, glyphs, 2-pass Gaussian blur & Liquid Glass) | *(not in Blood — UltraLang advantage)* | `render/sw.ultra`, `render/sw_glass.ultra` (`ui_sw_rasterize`, `ui_sw_render_frame_buffers`, `ui_sw_render_backend`, `ui_sw_draw_glass_rect`, zero-alloc row-rolling 2-pass blur + LIB-3 modal glass parity across native SW & Wasm Canvas 2D; `tests/compiler/ui_sw_glass_test.ultra`) | M2 | Done |
| Apple Metal render-pass backend (`CAMetalLayer`, instanced quad/tri/glyph/stroke/image pipelines, offscreen readback) | `mac/metal_mac.m`, `mac/shaders.metal.inc` | `render/metal.ultra`, `render/shaders_msl.ultra`, `render/scene_metal.ultra` (`UiScene` → Metal GPU default via `ui_scene_present_gpu` & `UiMacRunner`; 100.00% glyph/interior/straight-edge parity & 99.78% ±3 / 99.84% ±6 overall; zero-alloc warm frames tracked via `examples/ui_bench` + `bench/ui-perf-baseline.json` + CI `tests/compiler/ui_perf_guard_test.ultra`; 2-pass backdrop frost & Liquid Glass post-effects) | M2 | Done |
| Linux Vulkan 1.0/1.1 hardware GPU rasterizer (`libvulkan.so.1`, embedded SPIR-V, 5 instanced pipelines, 2-pass blur/Liquid Glass, proportional FreeType/HarfBuzz atlas, WSI swapchain, staging readback) | `linux/wgpu_linux.c` | `render/vulkan.ultra`, `render/shaders_spirv.ultra`, `render/scene_vulkan.ultra`, `app/driver_linux.ultra` (`UiScene` → Vulkan GPU default via `ui_scene_present_vk` & `UiLinuxRunner` with `--renderer sw|vulkan`, SW fallback, 2-pass blur/Liquid Glass + proportional FreeType/HarfBuzz atlas, zero-alloc steady state, verified Linux screenshots) | M4 | Done |
| Image upload/release & external texture slots (`UI_IMAGE_EXTERNAL`, 1..64) + `RenderQueue` fences | `gpu/render_queue.blood`, `render_plan/plan.blood` | `render/metal.ultra` (`ui_metal_image_upload`), `render/vulkan.ultra` (`ui_vk_texture_upload`), `render/sw.ultra` (`UiSwTextureStore` 1..64, bilinear `ui_sw_draw_image`) | M2 | Done |
| 2-pass frosted overlay blur (`QUAD_FROST`) & Liquid Glass rim (`QUAD_GLASS`) across all 4 backends | `mac/metal_mac.m`, `mac/shaders.metal.inc` | `render/metal.ultra` + `shaders_msl.ultra` (Metal), `render/vulkan.ultra` + `shaders_spirv.ultra` (Vulkan), `render/webgpu.ultra` (WebGPU), `render/sw.ultra` + `render/sw_glass.ultra` (SW / Canvas 2D) | M4 | Done |
| Declarative icons (`IconRun`: SF Symbols, file icons, emoji) & icon atlas cache | `slab/slab.blood`, `mac/metal_mac.m` | `render/metal.ultra` (`ui_icon_raster_{macos,sw}`, `ui_metal_atlas_push_icon`, `ui_sw_blit_icon`, 100% SW↔Metal parity) | M4 | Done |

## 4. Text, Fonts, IME & Editing

| Feature | Blood Reference (`pkg/ui/...`) | UltraLang Target (`lib/ui/...`) | Milestone | Status |
|---|---|---|---|---|
| `Font` spec (`size`, `face`, `weight`, `line_height`, `trim_line_height`, `letter_spacing`, `tabular_digits`) & `FontMetrics` | `text/metrics.blood`, `slab/slab.blood` | `tokens/text_wrap.ultra` (`UiFontSpec`, `UiFontMetrics`, `ui_font_metrics`) | M2 | Done |
| Built-in deterministic bitmap/SDF fallback font (headless & zero-FFI) | `inspect/tape.blood` (`OutlineText`) | `text/bitmap.ultra` (8×16 ASCII 32..126 + icons, `UiBitmapTextVtable`, `ui_text_measure`) | M2 | Done |
| Native macOS CoreText measurement, glyph atlas rasterization, & OpenType font features | `host/text.blood`, `mac/metal_mac.m` | `text/coretext.ultra` (`UI_OT_*` OpenType features, `CTFontCreateForString` fallback, caret hit-testing) + `render/metal.ultra` (`512x512` glyph atlas) | M2 | Done |
| UTF-8 grapheme cluster stepping (`next`/`prev`/`snap_utf8_cluster`), width calc, line wrap, ellipsis fit | `tokens/text.blood`, `tokens/measure.blood`, `host/text.blood` | `tokens/text_wrap.ultra` (`ui_utf8_*_cluster`, `UiTextLayout`, `ui_text_layout_wrap`, `ui_text_fit_ellipsis`) | M2 | Done |
| Width measurement cache (≤ 4096 B keys, up to 3 resolve retries) & `SoftBreaks` | `text/measure_cache.blood`, `text/soft_breaks.blood` | `text/metrics.ultra` (`UiMeasureCache`, `ui_measure_cached`, `UiSoftBreaks`, `ui_soft_breaks_scan`) | M3 | Done |
| Shared editing core (`CaretUnit.{Grapheme,Word,Line}`, `edit_key`, `edit_step`, UTF-16 mapping) | `text/edit_core.blood` | `text/field.ultra` (`UI_CARET_*`, `ui_edit_move_*`, `ui_utf8_to_utf16_off`/`ui_utf16_to_utf8_off`) | M3 | Done |
| Single-line `TextField` (1 MiB undo/redo, selection, clipboard, `field_single_line` normalization, hit-test, blink) | `field/{field,host,input,layout}.blood`, `slab/field.blood` | `text/field.ultra` (`UiTextField`, 1 MiB bounded undo/redo, selection, copy/cut/paste, hit-test, blink) | M3 | Done |
| UAX #9 Bidi classes, implicit level resolution, visual run reordering, bidi caret offsets | `tokens/bidi.blood`, `field/offsets.blood` | `tokens/bidi.ultra` (`ui_bidi_class`, `ui_bidi_resolve`, `UiBidiLayout`, `ui_bidi_{logical_to_visual,visual_to_logical}`) | M4 | Done |
| Rich text (`RichDoc`, `TextSpan`, `InlineAtom`, `Pt64` layout) | `tokens/rich_text.blood` | `tokens/rich_text.ultra` (`UiRichDoc`, `ui_rich_push_{span,atom}`, `ui_rich_layout`, `ui_rich_hit_test`, `ui_rich_emit_sw`) | M4 | Done |
| Multi-line `SharedDocument` / `editor` (versioned edits, multi-pane selection remapping) | `doc/{contract,doc}.blood`, `editor.blood` | `text/document.ultra` (`UiDocument`, `UiDocSelection`, `ui_doc_remap_selection`, 1 MiB undo/redo, `ui_view_editor`) | M4 | Done |
| OS IME preedit/commit staging (`EV_PREEDIT`, `EV_COMMIT`, `set_ime_cursor`) | `ui_ime.h`, `routing/ephemera.blood`, `mac/shell_mac.m` | `text/field.ultra` + `platform/macos_ext.ultra` (`UltraUiImeClient` `NSTextInputClient` W^X `ffi_callback_ref` bridge) | M4 | Done |
| Linux FreeType + HarfBuzz + Fontconfig text shaping & glyph atlas | `linux/text_linux.c` | `text/linux.ultra` (`UI_TEXT_BACKEND_HARFBUZZ`, dynamic `libfontconfig.so.1` + `libfreetype.so.6` + `libharfbuzz.so.0`, 1/64-pt linear advances, RGBA8 `UiLinuxGlyphAtlas` -> `UiGlyphInst`, bitmap fallback + mock vtable + live Debian DejaVu Sans verified) | M4 | Done |

## 5. Retained Slab Engine, Layout, Styling & Motion

| Feature | Blood Reference (`pkg/ui/...`) | UltraLang Target (`lib/ui/...`) | Milestone | Status |
|---|---|---|---|---|
| Flat SoA node slab (`Decl`, `Laid`, `Shown`), pre-allocation & 0-alloc warm reset | `slab/slab.blood`, `window/reserve.blood` | `core.ultra` (`UiDecl`, `UiLaid`, `UiShown`, `Ui`, 0-alloc warm frames) | M3 | Done |
| Frame-scoped `Style` & open-addressed `StyleId` interner (hover/pressed/focus states, `inherit_hover`, `clip_children`, `overlay`) | `slab/slab.blood`, `view.blood` | `core.ultra` (`UiStyle`, `UiStyleTable`, `ui_style_intern`) | M3 | Done |
| Flex/Box/Stack/Scroll/Grid layout solver (`Fill`/`Hug`/`Fixed`, `min`/`max`, `Align`, `Justify`, `GridTrack.{Fixed,Fr,Auto}`) | `slab/layout.blood` | `layout.ultra` (`ui_layout_run`, 1/64 pt fixed-point) | M3 | Done |
| `UiView` builder (`col`/`row`/`stack`/`scroll`/`grid`/`text`/`button`/`toggle`/`field`/`image`/`canvas`/`rect`/`spacer`) | `view.blood` | `ui.ultra`, `canvas.ultra`, `kit/controls.ultra` (all container + leaf + interactive + canvas + image builders) | M3 | Done |
| Closed-form damped harmonic spring (`Spring`, `Segment`, `Pose`, mid-flight retarget, settle time) | `motion/motion.blood`, `motion/spring.blood` | `motion/spring.ultra` (`UiSpring`, `UiSpringSegment`, `UiPose`, `ui_spring_*`) | M3 | Done |
| 12 motion tokens (`INSTANT`..`CAMERA`), virtual `Clock` (pause/scale/step), `MotionPref` (`Full`/`Reduced`/`Instant`), rubber-banding | `motion/{tokens,track,style}.blood` | `motion/spring.ultra` (`UI_MOTION_*`, `UiClock`, `ui_rubber_band`) | M3 | Done |
| Slab FLIP/style/size spring tracks (`animate`, `spring_size`, `v.spring`, `fade_enter`, `fade_exit`, `scale`/`anchor`) | `slab/motion.blood`, `motion/{size,book}.blood` | `motion/spring.ultra` (`UiMotionBook`, `ui_motion_track_step`) | M3 | Done |
| Fenwick-tree virtualized list (`VList`, `1/64 pt` units, O(log N) seek/push/prepend/resize, sticky headers) | `slab/fenwick.blood` | `layout.ultra` (`UiVList`, `ui_vlist_*` O(log N) seek/prefix/resize/push + prepend) | M4 | Done |
| Subtree memoization (`begin_memo`/`end_memo`, `col_rev`/`row_rev`, `Rev<T>`, region-level relayout) | `slab/{memo,memo_layout,rev}.blood` | `core.ultra` + `slab/memo.ultra` (`UiRev`, `UiRegionMemo`, `UiMemoStats`, `ui_{col,row}_rev_*`, 0-alloc warm replay) | M4 | Done |
| Cross-frame / cross-window morph handoff (`MorphSnapshot`, binary writer/reader) | `motion/morph.blood`, `handoff/handoff.blood` | `motion/morph.ultra` (`UiMorphSnapshot`, `"UMRP"` v1 binary encode/decode, `ui_morph_step` spring FLIP) | M4 | Done |
| Theming (`Theme.{Dark,Light}`, `ThemeSpec`, WCAG AA/AAA helpers, `ThemeTable`, DTCG JSON tokens, `theme_scope`) | `tokens/{theme,spec,theme_table,dtcg}.blood`, `theme_scope.blood` | `tokens/theme.ultra` (`UiThemeSpec`, `ui_theme_{dark,light}`, WCAG 2.1 `ui_contrast_ratio`/`aa`/`aaa`, `UiThemeTable`, `ui_theme_to_dtcg_json`) | M2 | Done |

## 6. Interaction, Routing, App Lifecycle, A11y, Menus & Desktop

| Feature | Blood Reference (`pkg/ui/...`) | UltraLang Target (`lib/ui/...`) | Milestone | Status |
|---|---|---|---|---|
| Generational `ControlRegistry`, `DisplayedLatch`, hit picking (`Lane.{Control,Scroll}`) | `authority/{authority,contract,picking}.blood`, `routing/{authority,routes}.blood` | `routing.ultra` (`UiControlRegistry`, `ui_ctrl_*`, `UI_LANE_*`) | M3 | Done |
| Ephemera (hover, press, focus, focus-visible suppression, drag grip, click count, scroll/overscroll stretch) | `routing/{ephemera,overscroll}.blood` | `routing.ultra` (`UiEphemera`, `ui_ephemera_*`) | M3 | Done |
| 7-tier `LayerPlan`, modal `HitFloor` occlusion, focus scope trapping | `layers.blood` | `routing.ultra` (`UiLayerPlan`, `UI_TIER_*`, `ui_layer_*`) | M3 | Done |
| `on_click`, `on_input` (capture/pass/take), `on_drag`, `on_key`, `key` shortcut precedence (`KeyRouter`) | `interaction.blood`, `view.blood`, `step.blood` | `routing.ultra` (`UiKeyRouter`, `UI_INPUT_{PASS,TAKE,CAPTURE}`) | M3 | Done |
| `UiCmds` / `UiEffect` (`send`, `after`, `focus`, `animate`, `quit`, `fullscreen`, `set_enabled`/`revoke`/`retire`) | `app.blood` | `kit/kit.ultra` (`UiCmds`, `UI_EFF_*`), `routing.ultra` | M3 | Done |
| 4-phase `UiScene` step loop & single-window `ui_run` | `step.blood`, `window/run.blood` | `app/scene.ultra` (`UiScene`, 4-phase ingest/build/render/drain loop) | M3 | Done |
| Multi-window declarative `UiRunner` + `UiShell` (`window`, `on_close`, `on_change`, `on_quit`, `every`, `at`, `fd`, `frame`) | `app/{runner,sinks,spec}.blood`, `session/{session,wakeup}.blood` | `app/runner.ultra` (`UiRunner`, `UiPlatformDriver`, `UiFakeRunner`), `app/driver_macos.ultra` (`UiMacRunner`), `app/driver_linux.ultra` (`UiLinuxRunner` + `UiX11MockOps`) | M4 | Done |
| Accessibility tree (`Role`, `SemTree`, incremental `TreeUpdate`, `A11yNode` packing, macOS `NSAccessibility`) | `a11y.blood`, `mac/a11y_mac.m` | `sem.ultra` (auto-emitted by all 25 `ui.kit` widgets into `UiScene` + `ui_lint_a11y`), `a11y.ultra` (`UiSemTree`, 48B `UiA11yNode`, `ui_sem_tree_diff`), `app/a11y_bridge.ultra` (`ui_scene_sem_tree`, live macOS `ui_macos_sync_scene_a11y`) | M4 | Done |
| Declarative native menu bar & context menus (`Menu`, wire encoder, macOS `NSMenu`) | `menu.blood`, `mac/shell_mac.m` | `menu.ultra` (`UiNativeMenu`, wire encode/decode, live `NSMenu` + `ffi_callback_ref` action dispatch) | M4 | Done |
| Optional desktop services (open/save file dialogs, dock badge, `open_url`, `reveal_file`, notifications, clipboard files/PNG, Keychain) | `desktop/{desktop,cred,system,memory}.blood`, `desktop/mac/` | `platform/desktop.ultra` (macOS: `NSOpenPanel`/`NSSavePanel`, dock badge, `open_url`, `reveal_file`, clipboard PNG, `UNUserNotificationCenter`/`NSUserNotificationCenter`, live Keychain `SecItem*` CRUD) + `platform/linux_desktop.ultra` (Linux: `libnotify.so.4`, `libsecret-1.so.0` + `UiCredStore`, shell-safe `xdg-open`/`gio open`) | M4 | Done |
| Native app packaging (macOS `.app` bundle, `Info.plist`/`PkgInfo`, pure `.icns` encoder, ad-hoc `codesign`, Linux `.desktop` + `hicolor` PNG) | _(UltraLang extension)_ | `app/bundle.ultra` (`UiAppBundleSpec`, `ui_icns_encode_*`, `ui_app_bundle_write`, `ui_app_bundle_verify_codesign`, `ui_app_bundle_write_linux`), `examples/ui_bundle/main.ultra` (`ui_metal_hello` & `ui_todo` `.app` bundles; Retina/HiDPI 2× Metal & CG/SW scaling, standard App/Window menu, `NSApplicationDelegate`, system Dark/Light `ui_macos_system_theme`, `platform/macos_interact.ultra` live resize/cursors/keyboard/trackpad scroll) | M4 | Done |

## 7. `ui.kit` Widget Library (25 Widgets)

| Widget(s) | Blood Reference (`pkg/ui/kit/...`) | UltraLang Target (`lib/ui/kit/...`) | Milestone | Status |
|---|---|---|---|---|
| `button`, `icon_button` (`Primary`/`Secondary`/`Ghost`/`Danger`, `Sm`/`Md`/`Lg`) | `kit/button.blood` | `kit/kit.ultra` (`ui_kit_button`), `kit/controls.ultra` (`ui_kit_icon_button`) | M3 | Done |
| `switch`, `switch_compact` (spring-driven thumb track & stretch) | `kit/switch.blood` | `kit/kit.ultra` (`ui_kit_switch`), `kit/controls.ultra` (`ui_kit_switch_compact`) | M3 | Done |
| `checkbox` (`Unchecked`/`Checked`/`Indeterminate`) | `kit/checkbox.blood` | `kit/kit.ultra` (`ui_kit_checkbox`) | M3 | Done |
| `radio_row`, `radio_group` | `kit/radio.blood` | `kit/controls.ultra` (`ui_kit_radio_row`, `ui_kit_radio_group`) | M3 | Done |
| `slider` (`SliderSpec`, clamp/snap/step/drag) | `kit/slider.blood` | `kit/kit.ultra` (`UiSliderSpec`, `ui_slider_snap`, `ui_kit_slider`) | M3 | Done |
| `segments`, `segments_of`, `field` (themed text field wrapper) | `kit/controls.blood`, `kit/segments_choice.blood` | `kit/controls.ultra` (`ui_kit_segments`, `ui_kit_field`) | M3 | Done |
| `card`, `card_toned`, `card_titled`, `panel`, `divider_h`/`v`, `section_heading` | `kit/card.blood`, `kit/surface.blood`, `kit/divider.blood` | `kit/kit.ultra`, `kit/display.ultra` (`surface`, `panel`, `card_toned/titled`, `divider_h/v`, `section_heading`) | M3 | Done |
| `badge`, `kbd`, `avatar_initials`, `avatar_image` | `kit/badge.blood`, `kit/avatar.blood` | `kit/display.ultra` (`ui_kit_badge`, `ui_kit_kbd`, `ui_kit_avatar_{initials,image}`) | M3 | Done |
| `progress_bar`, `meter`, `spinner`, `skeleton`, `skeleton_lines` | `kit/progress.blood`, `kit/skeleton.blood` | `kit/display.ultra` (`ui_kit_progress_bar`, `ui_kit_meter`, `ui_kit_spinner`, `ui_kit_skeleton*`) | M3 | Done |
| `tabs` (`TabVariant`), `accordion` / `accordion_section` (`AccordionState`) | `kit/tabs.blood`, `kit/accordion.blood` | `kit/kit.ultra` (`ui_kit_tabs`), `kit/overlays.ultra` (`UiAccordionState`, `ui_kit_accordion_section_*`) | M3 | Done |
| `dialog`, `drawer` (`DrawerEdge`), `popover` (`PopoverState`, side/align) | `kit/dialog.blood`, `kit/drawer.blood`, `kit/popover.blood` | `kit/kit.ultra` (`ui_kit_dialog`), `kit/overlays.ultra` (`ui_kit_drawer_*`, `ui_kit_popover_*`) | M3 | Done |
| `select`, `menu` / `menu_with` (`MenuState`, keyboard nav + typeahead) | `kit/select.blood`, `kit/menu.blood` | `kit/overlays.ultra` (`UiSelectState`, `ui_kit_select`, `UiMenuState`, `ui_menu_handle_key`, `ui_kit_menu`) | M4 | Done |
| `tooltip` / `tooltip_with` (open delay + cooldown), `callout`, `empty_state` | `kit/tooltip.blood`, `kit/feedback.blood` | `kit/overlays.ultra` (`UiTooltipState`, `ui_tooltip_update`, `ui_kit_tooltip`, `ui_kit_callout`, `ui_kit_empty_state`) | M4 | Done |
| `toast`, `toast_stack` (`ToastQueue`, TTL, sticky, pause/resume) | `kit/toast.blood`, `kit/feedback.blood` | `kit/overlays.ultra` (`UiToastQueue`, `ui_toast_{push,tick,set_paused,dismiss}`, `ui_kit_toast_stack`) | M4 | Done |
| `rolling_number` (`Odometer`, spring-driven digit wheels) | `kit/rolling_number.blood` | `kit/display.ultra` (`UiOdometer`, `ui_odometer_{new,set}`, `ui_kit_rolling_number`) | M4 | Done |
| UI Kit 2.0: `data_table` (sortable, multi-select, scroll, ellipsis, skeletons), `tree` (guides, lazy load, typeahead), `combobox` (live filter, flip-above, LIB-3 band), `command_palette` (fuzzy, recent, Liquid Glass, focus trap) | _(UltraLang extension)_ | `kit/{table,tree,combobox,command}.ultra`, `examples/ui_gallery --kit2`, `examples/ui_studio --section 3 [--palette]`, `tests/compiler/ui_kit2_test.ultra` (0 B/f warm allocs, 0 a11y/contrast issues, SW↔Metal parity) | M4 | Done |

## 8. Headless Testing, Inspection & Examples

| Feature | Blood Reference (`pkg/ui/...`) | UltraLang Target (`lib/ui/...`) | Milestone | Status |
|---|---|---|---|---|
| `UiFakeShell`, `UiOutlineText` / `UiTestText`, `UiTape` deterministic input replay | `inspect/tape.blood`, `inspect/test.blood` | `inspect/fake_shell.ultra` (`UiFakeShell`, `UiTape`, virtual clock, BLAKE3 capture), `app/tape.ultra` (`UiEventTape` `"UTAP"` v1 binary record/replay + `ui_tape_diff`) | M1 | Done |
| Pure-UltraLang PNG encoder (`--headless-render out.png`) & pixel checksum assertions | `examples/smoke.blood` | `inspect/png.ultra` (`ui_png_encode_*`, `ui_png_decode_rgba`, `ui_png_save_fb`) | M1 | Done |
| Post-encode pane & text-overflow auditor (`audit_frame_panes`) | `inspect/audit.blood` | `inspect/audit.ultra` (`UiAuditReport`, `ui_audit_frame_panes`) | M4 | Done |
| Structural & contrast layout linter (`lint_layout`, `lint_contrast_pixels`, `lint_layout_invariance`) | `inspect/layout_lint.blood` | `inspect/lint.ultra` (`UiLintReport`, `ui_lint_layout`, `ui_lint_contrast_pixels`, `ui_lint_layout_invariance`) | M4 | Done |
| Frame latency histograms & warm-frame alloc metrics (`Histo`, `Metrics`) | `inspect/metrics.blood` | `inspect/metrics.ultra` (`UiHisto`, `ui_histo_*`, `UiFrameMetrics`, `ui_metrics_record_frame`) | M4 | Done |
| Showcase apps: Studio (flagship multi-pane + Kit 2.0 + `--live` + `--bundle` `.app`), UI Bench, Gallery (`--kit2`), Todo, Multi-Window Runner, Counter, Checklist, Smoke, Motion Lab, Web + Golden/Visual-Diff CI + Guide | `examples/{checklist,settings_profile,smoke,motion_lab}.blood` | `examples/ui_{studio,bench,gallery,todo,runner_demo,bundle,counter,checklist,motion_lab,smoke,hello,metal_hello,linux_hello,web}/`, `tests/compiler/ui_{studio_golden,studio_live,kit2,visual_gallery,perf_guard,macos_power,golden,golden_metal,tape,a11y_wiring}_test.ultra`, `docs/ui-guide.md` | M4 | Done |

## 9. Explicitly Deferred Targets (Post-M4)

| Feature | Blood Reference (`pkg/ui/...`) | Deferral Rationale | Status |
|---|---|---|---|
| Windows native desktop host (Win32 + GDI DIB + Vulkan `VK_KHR_win32_surface` + DirectWrite + IMM32 + UIA + Win32 Menus/Tray) | `win/*.c`, `win/shaders.hlsl` | [RFD0035](rfds/RFD0035-windows-tier3-pe-dynamic-ffi.md) Slices 1–2 (PE32+ FFI) + Slice 3a (`lib/ui/platform/windows.ultra`, `driver_windows.ultra`, `host.ultra` Win32/DIB/WNDPROC/DPI/DWM/clipboard/dialogs) + **Slice 3b** (`VK_KHR_win32_surface` GPU default + `lib/ui/text/dwrite.ultra` COM DirectWrite + `lib/ui/platform/windows_ext.ultra` Win32 menus/IMM32/UIA SemTree/Shell_NotifyIconW) landed & verified live under Wine64 + Xvfb | Done |
| Browser / WebAssembly Canvas + WebGL + WebGPU JS bridge | `web/surface.blood`, `web/js/*.js` | Pure-UltraLang `lib/ui/render/shaders_wgsl.ultra` (5 WGSL modules: SDF quad, R8Unorm glyph, RGBA8 image, 2-pass separable Gaussian blur `copy_fs`/`blur_h_fs`/`blur_v_fs` with LIB-4 `max(scale, 1.0)` radius, and frosted glass composite `glass_vs`/`glass_fs`) + `lib/ui/render/webgpu.ultra` (LIB-3 modal dialog & Kit 2.0 Command Palette glass z-order classification, dirty-tile mask skipping redundant uploads) + `lib/ui/sem.ultra` (0-alloc `ui_sem_diff_into`) + `lib/ui/platform/web.ultra` (`UiWebHost`, persistent `a11y_diff`, Tab focus traversal/ring) + `examples/ui_web/` (Todo `main.ultra` + 25-widget + Kit 2.0 `gallery.ultra`, `index.html`, `ui_web.js`, `serve.sh`) + `tests/compiler/ui_web_{host,gpu,e2e}_test.ultra` + `tools/web-e2e/run-chrome.mjs`: zero-import `.wasm` verified **live in Google Chrome WebGPU** (`16/16` automated E2E scenarios passing: **`0.20 ms`** Wasm / **`0.30 ms`** submit at DPR=2 across 25-widget gallery, Kit 2.0 `DataTable`/`Tree`/`Combobox`, and Command Palette frosted glass; `0 µs` idle rAF CPU; `0` idle presents; `12–32` dirty-tile skips; live ARIA roles `table`/`tree`/`combobox`/`listbox`/`option`/`dialog`) AND **Deno 2.9.7 Apple M4 Pro Metal** (`0` WGSL diagnostics, Dark/Light 1×/2× **`0.14–0.22 ms`** Wasm / **`0.26–0.55 ms`** submit incl. 2-pass glass blur), `?renderer=auto` fallback to Canvas 2D (`0.5 ms` probe under `--disable-gpu`), 0-byte Wasm memory growth over 500 frames (`ui_webgpu_zero_alloc_500_frame_wasm_memory_stability`), and bit-exact native↔Wasm SW BLAKE3 parity. Known difference vs live macOS Cocoa: `8×16` bitmap font vs CoreText vector typography; standalone `--target wgsl` compute kernels ship separately in `examples/wgsl_compute/` | Done |
| iOS UIKit surface host | `ios/surface.blood`, `ios/BloodViewController.m` | Mobile target outside desktop M1–M4 scope | Deferred |
| Android NDK + Vulkan + JNI host | `android/**` | Mobile target outside desktop M1–M4 scope | Deferred |
| Embeddable Kitty-protocol terminal pane widget | `terminal/**` | Distinct 16.7k-LOC terminal emulator subsystem; candidate for `lib/terminal/` | Deferred |

### 9.1 Browser Support Matrix, E2E Harness & Optional CI Job

| Browser | WebGPU (`?renderer=webgpu` / `auto`) | Fallback (`?renderer=canvas2d` / `webgl2`) | ARIA DOM Bridge (`#ultra-a11y`) |
|---|---|---|---|
| **Chrome / Chromium** (macOS Apple Silicon, Windows, Linux) | **Verified live** (Metal HW on macOS, SwiftShader/Vulkan on headless Linux); 0 WGSL diagnostics; 2-pass modal & palette frosted glass | **Verified live** (`Canvas 2D` & `WebGL2`); `?renderer=auto` falls back in `<160 ms` when GPU unavailable | **Verified live** via CDP `Accessibility.getFullAXTree` + E2E assertions (`33–45` nodes across Kit 1.0 & Kit 2.0) |
| **Safari** (macOS 15+ / Safari 26+ WebGPU) | Expected compatible (standard WGSL 1.0 `f32`/`u32`/`i32`, no `f16`, `bgra8unorm` via `getPreferredCanvasFormat()`, straight-alpha blending); **untested live** | Automatic `Canvas 2D` `ImageData` fallback via `?renderer=auto` (zero imports, standard Canvas 2D) | Standard ARIA roles/attributes (`role`, `aria-label`, `aria-selected`, `aria-expanded`, `aria-modal`) |
| **Firefox** (WebGPU enabled on Nightly / Release rollout) | Expected compatible (strict WGSL 1.0, `16`-byte-aligned storage buffers, `1.5 s` adapter/device timeout guard); **untested live** | Automatic `Canvas 2D` `ImageData` fallback via `?renderer=auto` when `navigator.gpu` is disabled/absent | Standard ARIA DOM overlay |

**Running the automated Chrome E2E suite locally (`tools/web-e2e/run-chrome.mjs`, zero external deps):**
```sh
node tools/web-e2e/run-chrome.mjs --ultrac /path/to/ultrac --out /tmp/web-e2e-shots --json
```
Verified headless Chrome flags (full matrix including hanging combos documented in `tools/web-e2e/README.md`):
- **macOS Metal HW WebGPU**: `--headless=new --enable-unsafe-webgpu --use-angle=metal --disable-gpu-sandbox` (omitting `--disable-gpu-sandbox` hangs `requestAdapter()` on headless macOS).
- **Linux software WebGPU**: `--headless=new --enable-unsafe-webgpu --enable-features=Vulkan --use-angle=swiftshader --enable-unsafe-swiftshader --disable-gpu-sandbox`.
- **Fallback verification**: `--headless=new --disable-gpu` with `?renderer=auto` asserts clean Canvas 2D selection.

**Note for CI (`3360706a`):** An optional `web-e2e` job can invoke `node tools/web-e2e/run-chrome.mjs --ultrac <S2> --json` on a `macos-15` runner (Chrome + Apple Silicon Metal WebGPU works out of the box with the Metal flag set above); on `ubuntu-latest`, pass `--scenario gallery-dark-canvas2d,gallery-auto-fallback,kit2-dark-canvas2d,kit2-palette-dark-canvas2d` for deterministic CPU coverage or install Chromium + SwiftShader for software WebGPU. Meanwhile, `tests/compiler/ui_web_e2e_test.ultra` runs headless in-process on both macOS and Linux with zero Node/Chrome dependency.
