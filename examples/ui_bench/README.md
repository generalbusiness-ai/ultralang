# UltraLang UI Benchmark Harness & Regression Guard (`examples/ui_bench`)

100% pure-UltraLang frame-time, zero-allocation, and BLAKE3 checksum benchmark suite for `lib/ui/`, tracking UI renderer performance alongside the compiler's `bench/index`.

## Scenes & Backends

| Scene | Canvas | Description |
|---|---|---|
| `kit8` | `440×340` | 8-widget `ui.kit` showcase (matching `tests/compiler/ui_scene_metal_bridge_test.ultra`) |
| `gallery_dark` | `640×460` | Full 25-widget `ui.kit` Dark Mode showcase |
| `gallery_light` | `640×460` | Full 25-widget `ui.kit` Light Mode showcase |
| `todo` | `460×380` | Stateful `ui_todo` app (memoized header, odometer, progress bar, tabs, 5-row checklist, toast) |
| `runner_2win` | `360×260` + `320×240` | Dual-window `UiRunner` pair (list + inspector) |

**Backends:**
- `sw` — CPU software rasterizer (all platforms, 1×)
- `metal` — Apple Metal 2D GPU renderer via `UiSceneMetalBridge` (macOS Apple Silicon, 1× and 2× Retina CoreText)
- `vulkan` — CLI hook reserved (`--backend vulkan` exits cleanly until the Vulkan backend lands)

## Usage

```sh
ultrac build --native --verify-opt --lib-dir lib examples/ui_bench/main.ultra -o /tmp/ui_bench

# Run all scenes & available backends (best-of-5 runs, 80 measured frames after warm-up)
/tmp/ui_bench --runs 5 --frames 80

# Gate against checked-in baseline (fails on warm allocs > 0, BLAKE3 drift, median > +10%, p95 > +25%)
/tmp/ui_bench --runs 5 --frames 80 --check bench/ui-perf-baseline.json

# Filter backend / scale or emit JSON
/tmp/ui_bench --backend sw --scale 1 --json /tmp/ui_bench.json

# Refresh checked-in baseline (run on quiet M4 Pro)
/tmp/ui_bench --runs 5 --frames 80 --update bench/ui-perf-baseline.json
```

## Baseline (`bench/ui-perf-baseline.json`)

Recorded on Apple M4 Pro (`macos-arm64`, 80 measured frames, best-of-5 runs, **0 B/frame warm heap allocations** across all 15 rows):

| Scene | Backend | Scale | Median (µs) | p95 (µs) | FPS | Alloc B/f | Linux x86-64 SW (µs) |
|---|---|---:|---:|---:|---:|---:|---:|
| `kit8` | `sw` | 1× | 118 | 140 | 8,474 | 0 | 169 |
| `kit8` | `metal` | 1× | 162 | 191 | 6,172 | 0 | — |
| `kit8` | `metal` | 2× | 187 | 221 | 5,347 | 0 | — |
| `gallery_dark` | `sw` | 1× | 400 | 404 | 2,500 | 0 | 584 |
| `gallery_dark` | `metal` | 1× | 328 | 359 | 3,048 | 0 | — |
| `gallery_dark` | `metal` | 2× | 535 | 562 | 1,869 | 0 | — |
| `gallery_light` | `sw` | 1× | 411 | 424 | 2,433 | 0 | 556 |
| `gallery_light` | `metal` | 1× | 324 | 367 | 3,086 | 0 | — |
| `gallery_light` | `metal` | 2× | 536 | 560 | 1,865 | 0 | — |
| `todo` | `sw` | 1× | 202 | 215 | 4,950 | 0 | 280 |
| `todo` | `metal` | 1× | 258 | 323 | 3,875 | 0 | — |
| `todo` | `metal` | 2× | 316 | 348 | 3,164 | 0 | — |
| `runner_2win` | `sw` | 1× | 79 | 81 | 12,658 | 0 | 113 |
| `runner_2win` | `metal` | 1× | 313 | 402 | 3,194 | 0 | — |
| `runner_2win` | `metal` | 2× | 390 | 430 | 2,564 | 0 | — |

**Regression policy:**
- **Always hard-enforced (all architectures):** `alloc_bytes == 0`, `frame_allocs == 0`, exact `BLAKE3` match (all 5 SW rows are bit-identical across `macos-arm64` and `linux-x86_64`).
- **Same-host timing tolerances:** `median_us <= +10%`, `p95_us <= +25%` (skipped on cross-arch hosts such as Linux Docker checking the macOS baseline).
- **CI zero-flakiness guard:** `tests/compiler/ui_perf_guard_test.ultra` runs `kit8` across `sw` + `metal` (1× & 2×) inside `ultrac test tests/compiler`, strictly asserting `alloc_bytes == 0`, `frame_allocs == 0`, and exact `BLAKE3` without timing flakiness.
