# UltraLang Studio (`examples/ui_studio`)

The flagship multi-pane showcase application for UltraLang's pure-UltraLang GUI toolkit (`lib/ui/`, RFD0033). Zero C, Objective-C, Rust, or external toolchain dependencies.

## Screenshots (2× Retina Apple Metal GPU, `1920×1240`)

| Dark Mode (Overview) | Light Mode (Overview) |
|---|---|
| ![UltraLang Studio Dark](screenshots/studio_dark.png) | ![UltraLang Studio Light](screenshots/studio_light.png) |

| 2-Pass Metal Frost & Liquid Glass (`--section 4`) | Modal Sheet + Stacked Toasts (`--modal`) |
|---|---|
| ![UltraLang Studio Motion & Liquid Glass](screenshots/studio_motion_glass.png) | ![UltraLang Studio Modal & Toasts](screenshots/studio_modal_toast.png) |

Full 2×2 contact sheet: [`docs/screenshots/ui_studio_contact_sheet.png`](../../docs/screenshots/ui_studio_contact_sheet.png).

## Features Demonstrated

- **Multi-Pane Desktop Workspace (`960×620` logical / `1920×1240` Retina 2×):**
  - Top toolbar with app badge, Sheet/Toast/Theme controls, Search `UiTextField`, avatar, and tooltips
  - Left navigation sidebar across **7 sections** with keyboard shortcut badges
  - Center content pane + context-aware right Inspector/Detail pane + bottom Status Bar
  - Modal Sheet (`ui_kit_dialog`) + Toast Stack (`ui_kit_toast_stack`)
- **7 Interactive Sections:**
  0. **Overview:** KPI cards (`UiOdometer` rolling numbers, progress bar, meter), live `ui_kit_spinner` (drives `CVDisplayLink`), status callout, quick actions
  1. **Widgets:** Buttons (`Primary`/`Secondary`/`Ghost`/`Danger`/`Icon`), switches, compact switch, checkbox, slider, segmented control, tabs, radio group, skeleton lines, accordion
  2. **Forms:** Name & Email `UiTextField`s, YYYY-MM-DD date stepper picker, role radio group, notifications checkbox, submit confirmation toast
  3. **Data:** 24-row virtualized scrollable subsystem table with selection syncing live to the Inspector pane
  4. **Motion & Glass:** Closed-form spring transition + 8-band gradient backdrop with live 2-pass **Metal Gaussian Frost** (`UI_QUAD_FROST`) & **Liquid Glass** (`UI_QUAD_GLASS`) Fresnel rim overlays
  5. **Settings:** Dark / Light / System (`NSApp effectiveAppearance`) theme switcher, 5 WCAG 2.1 AA accent swatches (Blue, Violet, Emerald, Amber, Rose), Reduce Motion toggle
  6. **About:** Pure-UltraLang stack summary & modal sheet trigger
- **Keyboard Shortcuts:** `⌘1`–`⌘7` switch sections, `⌘F` focus search, `⌘,` open Settings, `Esc` dismiss modal sheet.
- **Full Accessibility & Quality Gates:** Every control labeled (`33` semantic nodes on Overview), **`0` `ui_lint_a11y` violations**, **`0` WCAG 2.1 AA contrast violations**, **`0` layout/audit issues** across **all 14 `(7 sections × Dark/Light)` combinations**.

## Build & Run

```sh
# Build natively (macOS ARM64 or Linux x86-64)
ultrac build --native --verify-opt --lib-dir lib examples/ui_studio/main.ultra -o /tmp/ui_studio

# Headless deterministic verification (t=0 & t=500ms BLAKE3 + audit/lint/contrast/a11y)
/tmp/ui_studio --headless-render --theme dark --section 0
/tmp/ui_studio --headless-render --theme light --section 0

# Dump the full semantic accessibility tree
/tmp/ui_studio --dump-a11y --section 0

# Capture 2x Retina Metal screenshot (falls back to SW on headless/non-macOS)
/tmp/ui_studio --screenshot /tmp/studio.png --theme dark --section 4

# Live macOS event-driven Metal runner check + telemetry
/tmp/ui_studio --stats --section 0

# Launch live interactive macOS Metal 2x desktop window (⌘1..⌘7, ⌘F, ⌘,, Esc, CVDisplayLink, 0.068% idle CPU)
/tmp/ui_studio --live

# Package & ad-hoc codesign a standalone macOS UltraLangStudio.app bundle
/tmp/ui_studio --bundle /tmp/UltraLangStudio.app /tmp/ui_studio

# Built-in M4 Pro / Linux steady-state frame-time & zero-alloc benchmark
/tmp/ui_studio --bench --section 0
```

## Measured Numbers (Apple M4 Pro, `960×620` logical / `1920×1240` Retina 2×)

| Metric | Measured Value |
|---|---|
| **Apple Metal 1× (`960×620`)** | **148 µs/frame** (6,756 FPS, **4.2× faster than SW**) |
| **Apple Metal 2× Retina (`1920×1240`)** | **192 µs/frame** (5,208 FPS, **~13× faster than SW 2×**) |
| **CPU Software 1× (`960×620`)** | **618 µs/frame** (1,618 FPS) |
| **Warm-frame heap allocations** | **0 B/frame** (SW, Metal 1×, Metal 2×) |
| **Event-driven idle CPU (5 s static window)** | **0.068% CPU**, **0 frames presented** (`UiMacRunner`) |
| **Audit / Layout Lint / WCAG AA Contrast / A11y** | **0 / 0 / 0 / 0** across all 7 sections × Dark & Light |
| **Golden CI test** | `tests/compiler/ui_studio_golden_test.ultra` (8 cross-arch BLAKE3 goldens + 0-alloc guard) |
