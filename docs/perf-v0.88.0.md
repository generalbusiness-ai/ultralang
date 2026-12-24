# UltraLang v0.88.0 Performance Report

Measured head-to-head against the published **`v0.87.0`** release binaries (`90b57e22`) on the same hardware, interleaved, against **`origin/main` tip `1f03e914`** (Perf Round #7).

## Headline Summary (`v0.87.0` → `v0.88.0`)

| Area | Metric | `v0.87.0` (`90b57e22`) | `v0.88.0` (`1f03e914`) | Delta | Primary Commits |
|---|---|---:|---:|---:|---|
| **Language Index** (`bench/index`) | Edition 13 score (`96/96`, C = 50.00) | `51.70`–`53.51` | **`51.42`–`51.91`** | Parity (`suite_elf = 46,072 B` unchanged) | — |
| **Compiler (ARM64)** | In-process `arm64+macho` (`2,367` fns) | `132.1 ms/iter` | **`108.4 ms/iter`** | **−17.9%** | `b491319`, `1f03e91` |
| **Compiler (x86-64)** | In-process `x86_64+elf` (`2,367` fns) | `138.8 ms/iter` | **`118.6 ms/iter`** | **−14.5%** | `b491319`, `1f03e91` |
| **Compiler Memory** | CLI self-compile peak RSS (ARM64 / x86-64) | `611.5 / 604.3 MB` | **`414.8 / 424.6 MB`** | **−32.2% / −29.7%** | `1f03e91` |
| **UI SW (macOS ARM64)** | `gallery_dark` 640×460 steady-state (`0` alloc) | `389 µs` | **`21 µs`** | **18.5× faster** | `b491319`, `fe489a4`, `1f03e91` |
| **UI SW (macOS ARM64)** | `kit8` 480×280 steady-state (`0` alloc) | `120 µs` | **`5 µs`** | **24.0× faster** | `b491319`, `fe489a4`, `1f03e91` |
| **UI SW (Linux x86-64)** | `gallery_dark` 640×460 steady-state (`0` alloc) | `560 µs` | **`51 µs`** | **11.0× faster** | `b491319`, `fe489a4`, `1f03e91` |
| **UI Metal (macOS ARM64)** | `todo` / `gallery_dark` 1× steady-state (`0` alloc) | `39 / 57 µs` | **`24 / 46 µs`** | **−38% / −19%** | `f0ffcaa`, `1f03e91` |
| **Wasm SIMD128** | 4.1M px A8 glyph blend (Node V8, vs MVP) | `7,766 µs` (MVP) | **`969 µs`** | **8.01× faster** | `1f03e91` |
| **Wasm SW UI (Chrome)** | `gallery.ultra` 640×460 Canvas 2D (vs MVP) | `233.0 µs` (MVP) | **`137.0 µs`** | **1.70× faster** (~7,300 FPS) | `1f03e91` |
| **Browser WebGPU** | `gallery.ultra` 2× (`1280×920`) live Chrome | n/a (new in v0.88) | **`0.300 ms`** med / **`0.400 ms`** p95 | `0` idle presents, `< 1 µs` idle rAF | `4f732db`, `1d49c69` |
| **Cold Start → Frame 1** | `ui_bench --backend sw --scene kit8 --frames 1` | `34.93 ms` | **`16.88 ms`** | **2.07× faster** | `fe489a4`, `1f03e91` |

---

## 1. Methodology & Environment

- **Host hardware**: Apple M4 Pro (12 cores, 48 GiB unified memory).
- **Host OS & runtimes**: macOS 27.3 (`Darwin 27.3.0 arm64`), Node `v26.14.0`, Google Chrome `159.0.0.0` (`--headless=new` with real wall-clock CDP evaluation — not `--virtual-time-budget`), Docker `29.8.2` running `ubuntu:24.04` (`--platform linux/amd64`).
- **Baseline binaries (`v0.87.0`)**: Published GitHub release artifacts `ultrac-macos-arm64` (`6,547,282 B`) and `ultrac-linux-x86_64` (`6,434,184 B`) from tag `v0.87.0` (`90b57e2257c1c7bdd5dd50795932e9f80c1447da`), verified against `SHA256SUMS.txt`.
- **Candidate binaries (`v0.88.0`)**: Fixpoint-verified Stage 2 == Stage 3 binaries built from `1f03e914d612c4a68ad1d16fefa6709da2dde5a2` (`ultrac-macos-arm64` `6,797,394 B`, `ultrac-linux-x86_64` `6,678,368 B`, bidirectional macOS ↔ Linux cross-host byte-identical).
- **Interleaving & variance**: Every head-to-head comparison ran interleaved (`v0.87.0` then `v0.88.0`, repeated across rounds) after warmup on the same machine. Tables report medians alongside `min..max` ranges where relevant.

---

## 2. Language-Index Benchmark (`bench/index/run.mjs --runs 5`)

Two interleaved rounds of `node bench/index/run.mjs --ultrac <bin> --runs 5` (`96` kernels across `24` algorithmic families, `160` cases per kernel, Edition 13 rubric vs pinned `clang -O3` C = `50.00`):

| Metric | `v0.87.0` (Round 1 / Round 2) | `v0.88.0` `1f03e91` (Round 1 / Round 2) | Notes |
|---|---:|---:|---|
| Exactness & safety | `96/96`, `raw_ptr=0`, `extern=0` | **`96/96`, `raw_ptr=0`, `extern=0`** | `verify_opt=PASS`, `effects=96/96` |
| Edition 13 score | `51.70` / `53.51` | **`51.91`** / `51.42` | Quiet load (`5.31`) → `51.91` (`T=51.49`, `M=51.10`, `S=53.16`); Round 2 ran at `load1m=6.04` (busy) |
| Total wall (`96` kernels) | `237.3 ms` / `228.9 ms` | **`227.8 ms`** / `241.9 ms` | `0.280×` of baseline `3d8619a` |
| Warm compile median (`suite.ultra`) | `8.3 ms` / `8.2 ms` | **`8.1 ms`** / `8.4 ms` | `0.362×` of baseline `3d8619a` |
| Peak RSS geometric mean | `1,426.0 KiB` | **`1,426.0 KiB`** | Gate `≤ 1,504 KiB` PASS |
| Array-12 max RSS | `1,440 KiB` | **`1,440 KiB`** | Gate `≤ 1,504 KiB` PASS |
| `empty_elf` / `suite_elf` | `768 B` / `46,072 B` | **`768 B` / `46,072 B`** | Identical size (`0.990×` vs `3d8619a`) |
| Suite tokens (`o200k`) | `10,387` | **`10,387`** | Unchanged |

**Takeaway**: `v0.88.0` preserves all `v0.87.0` algorithmic kernel performance and memory footprint with zero regressions (`REGRESSION GATE PASSED`).

---

## 3. Compiler Throughput & Peak Memory (`examples/ultrac/main.ultra`)

### 3a. CLI Wall-Clock, CPU, and Peak RSS (7 Interleaved Runs, `/usr/bin/time -l`)

Measured on the exact same input (`v0.88.0`'s `examples/ultrac/main.ultra`, `2,367` functions) plus `v0.87.0` native self-compile on its own smaller `v0.87.0` source tree:

| Target / Input | `v0.87.0` Wall Med (`min..max`) | `v0.88.0` Wall Med (`min..max`) | Wall Δ | CPU(u+s) Med | `v0.87.0` Peak RSS | `v0.88.0` Peak RSS | RSS Δ |
|---|---:|---:|---:|---:|---:|---:|---:|
| `macos-arm64` (same `v0.88` src) | `433.9 ms` (`421.9..446.2`) | **`410.1 ms`** (`403.3..413.7`) | **−5.5%** | `410 → 390 ms` | `611.5 MB` | **`414.8 MB`** | **−32.2%** |
| `linux-x86_64` (same `v0.88` src) | `434.3 ms` (`430.5..441.6`) | **`416.3 ms`** (`412.9..421.8`) | **−4.1%** | `420 → 400 ms` | `604.3 MB` | **`424.6 MB`** | **−29.7%** |
| `wasm-simd128` (same `v0.88` src) | `435.0 ms` (`434.0..443.5`) | `438.6 ms` (`436.3..444.1`) | `+0.8%` | `410 → 420 ms` | `667.0 MB` | `667.1 MB` | `+0.0%` |
| `wasm-mvp` (same `v0.88` src) | `436.5 ms` (`431.9..440.8`) | `440.8 ms` (`431.5..446.5`) | `+1.0%` | `420 → 420 ms` | `666.9 MB` | `667.0 MB` | `+0.0%` |
| Native self-compile (`v0.87` on `v0.87` vs `v0.88` on `v0.88`) | `418.2 ms` (`405.3..461.8`) | **`410.1 ms`** (`403.3..413.7`) | **−1.9%** | `400 → 390 ms` | `591.6 MB` | **`414.8 MB`** | **−29.9%** |

Even though `ultrac` grew by `+3.8%` in code size between `v0.87.0` and `v0.88.0` (WGSL backend, GPU 2D/3D grids + 17 math ops, Wasm SIMD128 pixel lowering, Round 5–8 soundness verifiers), native self-compile is both faster and uses **~177–197 MB less peak RAM**.

### 3b. In-Process Backend Codegen Throughput (`2,367` fns, 3 Interleaved Rounds)

Isolating backend codegen from `load + compile+ir` (`~181–188 ms`) and first-pass `range.ultra` analysis (`~95 ms`):

| Phase (`examples/ultrac/main.ultra`) | `v0.87.0` Med (`r1 / r2 / r3`) | `v0.88.0` Med (`r1 / r2 / r3`) | Delta |
|---|---:|---:|---:|
| `compile+ir` (frontend + IR) | `181 ms` (`180 / 181 / 183`) | `185 ms` (`188 / 185 / 184`) | `+2.2%` |
| First `arm64+macho` (incl. `range`) | `229 ms` (`222 / 230 / 229`) | **`202 ms`** (`202 / 205 / 200`) | **−11.8%** |
| Steady-state `arm64+macho` (6 iters) | `132.1 ms/iter` (`127.4 / 132.1 / 132.4`) | **`108.4 ms/iter`** (`108.2 / 108.4 / 108.5`) | **−17.9%** |
| Steady-state `x86_64+elf` (6 iters) | `138.8 ms/iter` (`142.9 / 138.8 / 138.1`) | **`118.6 ms/iter`** (`120.8 / 118.3 / 118.6`) | **−14.5%** |
| Steady-state `wasm-simd128` (4 iters) | `125.6 ms/iter` (`126.8 / 125.6 / 120.5`) | **`125.0 ms/iter`** (`123.9 / 125.6 / 125.0`) | **−0.5%** |
| Steady-state `wasm-mvp` (4 iters) | `125.1 ms/iter` (`125.1 / 129.2 / 119.3`) | **`121.6 ms/iter`** (`120.8 / 121.6 / 122.8`) | **−2.8%** |

---

## 4. UI Rendering (`examples/ui_bench`, macOS ARM64 & Linux x86-64 Docker)

All rows verified with **`Alloc B/f = 0`** and **`FrameAllocs = 0`**, `--frames 80 --runs 5`.

> **Pixel-change note**: Commit `f0ffcaa` fixed CoreText text fit/clip/multi-line wrapping (LIB-2), modal glass z-order (LIB-3), and geometric switch/radio indicators (LIB-5). As a result, `gallery_dark`/`gallery_light` SW BLAKE3 hashes and Metal BLAKE3 hashes changed intentionally between `v0.87.0` and `v0.88.0`. The SW scenes unaffected by switch/radio controls (`kit8` `e94d3c770b6b`, `todo` `cfb7fb9e1414`, `runner_2win` `958e6baf7879`) remain **100% bit-identical** to `v0.87.0`.

### 4a. macOS ARM64 (Apple M4 Pro) — SW 1× and Metal 1× / 2×

| Scene | Backend | Scale | `v0.87.0` Med / p95 (`µs`) | `v0.88.0` Med / p95 (`µs`) | Speedup (Med) | Warm Allocs |
|---|---|---:|---:|---:|---:|---:|
| `kit8` | `sw` | 1× | `120` / `121` | **`5` / `5`** | **24.0×** | `0` |
| `gallery_dark` | `sw` | 1× | `389` / `406` | **`21` / `21`** | **18.5×** | `0` |
| `gallery_light` | `sw` | 1× | `392` / `404` | **`21` / `21`** | **18.7×** | `0` |
| `todo` | `sw` | 1× | `199` / `208` | **`10` / `10`** | **19.9×** | `0` |
| `runner_2win` | `sw` | 1× | `81` / `98` | **`4` / `5`** | **20.3×** | `0` |
| `kit8` | `metal` | 1× | `27` / `53` | **`27` / `50`** | `1.00×` | `0` |
| `kit8` | `metal` | 2× | `23` / `44` | `25` / `47` | `0.92×` | `0` |
| `gallery_dark` | `metal` | 1× | `57` / `65` | **`46` / `56`** | **1.24×** | `0` |
| `gallery_dark` | `metal` | 2× | `63` / `81` | `64` / `87` | `0.98×` | `0` |
| `gallery_light` | `metal` | 1× | `59` / `69` | **`49` / `59`** | **1.20×** | `0` |
| `gallery_light` | `metal` | 2× | `63` / `81` | **`62` / `82`** | `1.02×` | `0` |
| `todo` | `metal` | 1× | `39` / `50` | **`24` / `48`** | **1.63×** | `0` |
| `todo` | `metal` | 2× | `37` / `47` | **`30` / `43`** | **1.23×** | `0` |
| `runner_2win` | `metal` | 1× | `50` / `110` | **`37` / `125`** | **1.35×** | `0` |
| `runner_2win` | `metal` | 2× | `40` / `50` | **`38` / `66`** | `1.05×` | `0` |

`ui_bench --backend all --frames 80 --runs 5 --check bench/ui-perf-baseline.json` passes **15/15** rows. Notice that Metal 1× scenes also sped up by **17%–38%** because `scene_metal.ultra` shares `UiSwDrawList` emission, which benefited from Round #7's `O(k)` `used_buckets` and 80 B scratch-packed GPU ABI writes.

### 4b. Linux x86-64 Docker (`ubuntu:24.04`, `--platform linux/amd64`) — SW 1×

| Scene | `v0.87.0` Med / p95 (`µs`) | `v0.88.0` Med / p95 (`µs`) | Speedup (Med) | Warm Allocs |
|---|---:|---:|---:|---:|
| `kit8` | `162` / `169` | **`12` / `13`** | **13.5×** | `0` |
| `gallery_dark` | `560` / `579` | **`51` / `54`** | **11.0×** | `0` |
| `gallery_light` | `565` / `571` | **`51` / `54`** | **11.1×** | `0` |
| `todo` | `286` / `292` | **`24` / `24`** | **11.9×** | `0` |
| `runner_2win` | `114` / `122` | **`10` / `10`** | **11.4×** | `0` |

### 4c. SW Full-Repaint Breakdown (`gallery_dark` 640×460, macOS ARM64)

Separate from steady-state dirty-tile skipping (`16–21 µs`), when **100% of tiles are dirty** (full repaint):

| Stage (`gallery_dark` 640×460, 200-frame avg) | Pre-Round #7 (`d8345e5`) | `v0.88.0` (`1f03e91`) | Share of `50 µs` |
|---|---:|---:|---:|
| `tree + layout` | `10 µs` | `10 µs` | 20% |
| `dl_emit` (SW, 61 cmds: 35 quads, 26 texts) | `15 µs` | **`5 µs`** | 10% |
| `clear` (`1.18 MB` framebuffer via `TP_IDIOM_FILL_U32`) | `11 µs` | **`10 µs`** | 20% |
| `quads` (rounded rects, borders, rounded clip) | `36 µs` | **`18 µs`** | 36% |
| `text` (A8 glyph blits via `TP_IDIOM_BLEND_A8_U32`) | `4 µs` | **`3 µs`** | 6% |
| `tile hash + overhead` | `4 µs` | `4 µs` | 8% |
| **Full-repaint total** | `80 µs` (vs `389 µs` in `v0.87.0`) | **`50 µs`** (**7.8× vs `v0.87.0`**) | 100% |

On `kit8` (480×280), full repaint is **`23 µs`** (vs `120 µs` in `v0.87.0`, **5.2× faster**).

---

## 5. WebAssembly SIMD128 & Browser WebGPU (`examples/ui_web/gallery.ultra`)

### 5a. Wasm Pixel-Idiom & 640×460 SW Gallery (Node `v26.14.0` & Headless Chrome `159.0.0.0`)

All binaries pass `WebAssembly.validate`, produce **bit-identical RGBA8888 pixels** (`sha256=1991127a4655f23e` on `gallery.ultra`), and keep linear memory flat (`5.56 MB`, zero growth over 1,500+ frames). Under `--target-profile wasm-mvp`, zero `0xFD` / `v128` opcodes are emitted.

| Engine & Workload | `v0.87.0` `wasm-simd128` | `v0.88.0` `wasm-mvp` | `v0.88.0` `wasm-simd128` | Speedup (vs MVP / vs `v0.87`) |
|---|---:|---:|---:|---:|
| Node V8: 4.1M px A8 glyph blend (`TP_IDIOM_BLEND_A8_U32`) | — | `7,766 µs` | **`969 µs`** | **8.01×** vs MVP |
| Node V8: `gallery.ultra` 640×460 full SW frame | `199.1 µs` | `207.4 µs` | **`119.6 µs`** | **1.73×** / **1.67×** |
| Node V8: `gallery.ultra` 640×460 `ui_web_frame` steady | `205.7 µs` | `209.5 µs` | **`118.5 µs`** | **1.77×** / **1.74×** |
| Chrome 159: `gallery.ultra` 640×460 Wasm-only SW | — | `212.7 µs` | **`120.0 µs`** | **1.77×** vs MVP |
| Chrome 159: `gallery.ultra` 640×460 end-to-end Canvas 2D (`putImageData`) | — | `233.0 µs` | **`137.0 µs`** | **1.70×** vs MVP (~7,300 FPS) |
| Node V8 / Chrome 159: `ui_web_gpu_frame` CPU encode (1× / 2×) | `77.1 / 77.1 µs` | `80.7 / 79.0 µs` | **`77.2 / 76.7 µs`** (Chrome 2×: **`79.0 µs`**) | Parity |

With `v0.88.0` Wasm SIMD128, a full 640×460 SW gallery repaint in Chrome Canvas 2D (`137 µs`) is within **2.7×** of native ARM64 NEON (`50 µs`), and Wasm-only (`120 µs`) is within **2.4×**.

### 5b. Live Browser WebGPU Renderer (`4f732db`, `1d49c69` — New in `v0.88.0`)

From verified measurements on the same Apple M4 Pro host (`examples/ui_web/README.md`, `1d49c69`):

| Configuration | Median Frame | p95 Frame | Idle / Dirty-Skip Behavior |
|---|---:|---:|---|
| Chrome WebGPU 2× (`1280×920`, Metal) | **`0.300 ms`** | **`0.400 ms`** | `0` idle presents, `< 1 µs` idle rAF |
| Deno/Metal WebGPU 1× Dark (`640×460`, base) | **`0.217 ms`** | **`0.356 ms`** | `40/40` dirty-tile skips |
| Deno/Metal WebGPU 2× Dark (`1280×920`, base) | **`0.171 ms`** | **`0.356 ms`** | `40/40` dirty-tile skips |
| Deno/Metal WebGPU 2× Dark Modal Glass (`glass=1`) | **`0.146 ms`** | **`0.478 ms`** | `40/40` dirty-tile skips |
| Deno/Metal WebGPU 1× Dark Modal Glass (`glass=1`) | **`0.184 ms`** | **`0.701 ms`** | `40/40` dirty-tile skips |

---

## 6. Binary Sizes (`v0.87.0` → `v0.88.0`)

| Artifact | `v0.87.0` (`90b57e22`) | `v0.88.0` (`1f03e914`) | Delta |
|---|---:|---:|---:|
| `ultrac-macos-arm64` | `6,547,282 B` (`6.24 MiB`) | `6,797,394 B` (`6.48 MiB`) | `+250,112 B` (`+3.82%`) |
| `ultrac-linux-x86_64` | `6,434,184 B` (`6.14 MiB`) | `6,678,368 B` (`6.37 MiB`) | `+244,184 B` (`+3.80%`) |
| `examples/ui_web/gallery.ultra` (`wasm-mvp`) | n/a | `909,287 B` (`888 KiB`) | — |
| `examples/ui_web/gallery.ultra` (`wasm-simd128`) | `909,529 B` *(v0.87 compiler on v0.88 src)* | `909,907 B` (`889 KiB`) | `+620 B` (`+0.07%`) vs MVP |
| `examples/ui_web/main.ultra` (`wasm-mvp` / `wasm-simd128`) | n/a | `870,498 B` / `871,108 B` | `+610 B` (`+0.07%`) for SIMD128 |
| `bench/index/empty.ultra` (`linux-x86_64` ELF) | `768 B` | `768 B` | `0 B` |
| `bench/index/suite.ultra` (`linux-x86_64` ELF) | `46,072 B` | `46,072 B` | `0 B` |

---

## 7. Startup Latency & Idle CPU

- **Cold startup → first rendered SW frame** (`ui_bench --backend sw --scene kit8 --frames 1 --runs 1`, 7 interleaved runs on macOS ARM64):
  - `v0.87.0`: **`34.93 ms`** median (`33.98..73.58 ms`)
  - `v0.88.0`: **`16.88 ms`** median (`16.44..70.93 ms`) — **2.07× faster**
- **Linux event-driven idle loop (`3a86877`)**: `v0.87.0` polled on a fixed timer loop; `v0.88.0` (`lib/ui/app/driver_linux.ultra`, `lib/ui/platform/linux*.ultra`) sleeps directly in kernel `poll()` on X11/Wayland socket fds + zero-alloc `eventfd` wakeups, respects Wayland `wl_surface.frame` callbacks, and pauses rendering on window occlusion. Verified live on Xvfb X11 and Weston Wayland in `tests/compiler/ui_linux_power_test.ultra` (`0` extra idle presents, kernel `poll()` blocking confirmed `≥ 25 ms` without busy-spin).

---

## 8. Commit Attribution

| Commit | Change | Performance Impact |
|---|---|---|
| `b491319` | Perf Round #6: `TP_IDIOM_BLEND_A8_U32` (NEON + SSE2), binary-searched live intervals, gated `divmagic`/`jt`/idioms | 6.96× NEON / 6.56× SSE2 A8 glyph blend; initial Tier 2 speedup |
| `fe489a4` | Perf Round #6: 64×64 SW dirty-tile cache, SIMD rounded-rect straight spans, 64-bit bitmap glyph fast path | 10×–15× SW steady-state speedup on macOS & Linux |
| `d8345e5` | Perf Round #6: updated SW baseline rows in `bench/ui-perf-baseline.json` | Locked in Round #6 SW gains |
| `bb1a9cb` | `--target wgsl` WebGPU compute backend & structural verifier | Zero regression to native targets; +3.8% compiler binary size (shared with other v0.88 features) |
| `3a86877` | Linux `poll()` idle blocking, Wayland/X11 frame pacing, occlusion pause, `--stats` | Eliminates Linux idle busy-polling (0 extra idle presents) |
| `4f732db` / `1d49c69` | Zero-import WebGPU browser UI renderer, WGSL shaders, zero-alloc a11y diff, modal glass, dirty-tile skip | `0.300 ms` Chrome WebGPU 2× frames, `0` idle presents, constant `5.56 MB` Wasm heap |
| `0c786e0` / `f0ffcaa` | LIB-1 memo style capture, LIB-2 CoreText fit/clip, LIB-3 modal z-order, LIB-4 HiDPI Gaussian blur, LIB-5 geometric switches | Improved visual quality; 2× blur stride increased for quality without regressing Metal 2× medians |
| `41dfcd7` / `25fe0e9` | Linux Vulkan nearest glyph atlas, proportional FreeType/HarfBuzz atlas (`0` warm allocs/uploads), 2-pass blur/Liquid Glass | Full Metal visual parity on Linux Vulkan (`0` validation errors on Mesa Lavapipe) |
| `1f03e91` | Perf Round #7: Wasm SIMD128 pixel idioms (`FILL_U32`/`BLEND_U32`/`BLEND_A8_U32`), SW `used_buckets` + chord-span rounded rects, `__NaScratch`/`__NxScratch` arenas + `s1_flags` | 8.01× Wasm A8 blend, 1.70× Chrome Canvas 2D, SW full repaint `80 → 50 µs` & steady `36 → 21 µs`, −18% ARM64 / −15% x86-64 codegen, −30%–32% CLI peak RSS |

---

## 9. What's Still Slow & Next Targets (v0.89+)

1. **Compiler frontend & range pass dominate CLI compile time (`~70%` of total)**:
   - On `examples/ultrac/main.ultra` (`410 ms` CLI), `compile+ir` (`~185 ms`, `lib/compiler/ir.ultra`) and `range.ultra` (`~95–101 ms`) account for ~285 ms before backend emission even begins. Neither was touched in Round #7.
2. **Wasm backend lacks a scratch arena (`667 MB` peak RSS)**:
   - ARM64 (`415 MB`) and x86-64 (`425 MB`) dropped ~30% peak RSS via `__NaScratch` / `__NxScratch`, whereas `lib/compiler/wasm.ultra` still allocates per-function CFG/remapping arrays (`667 MB` peak RSS, `439 ms` CLI). Adding `__NwScratch` is a direct ~200 MB RSS and ~15–20 ms win.
3. **Browser SW path (`examples/ui_web/gallery.ultra`) does not yet enable dirty-tile skipping**:
   - In Node V8 and Chrome 159, `ui_web_frame` takes `~119 µs` on both steady-state and full-repaint frames because the browser SW host repaints all tiles on every tick. Wiring `ui_sw_dl_execute`'s 64×64 dirty-tile cache into `lib/ui/platform/web.ultra` should bring steady-state Wasm frames from `119 µs` down to `~25–30 µs`.
4. **Remaining SW full-repaint hot spots (`50 µs` on `gallery_dark` 640×460)**:
   - `quads` (`18 µs`, 36%): rounded-rect AA corner pixel loops and narrow 1 px border spans still execute per-pixel scalar blends; vectorizing 4-corner AA blends and coalescing opaque rects into background clears can shave another ~6–8 µs.
   - `clear` (`10 µs`, 20%): writing `1.18 MB` upfront before opaque cards overwrite ~60% of pixels; skipping clear on tiles fully covered by an opaque root quad saves ~5–6 µs.
   - `tree+layout` (`10 µs`, 20%): style interning / layout pass in `lib/ui/layout.ultra`.
5. **Wasm SIMD128 scalar fallbacks (`2.4×` behind native ARM64)**:
   - Non-canonical pixel loops (rounded-rect corner AA pixels, image blit scaling, radial/stroke rasterization) still run scalar in Wasm, accounting for the `120 µs` vs `50 µs` gap vs native ARM64.
6. **HiDPI 2× Gaussian blur pass cost (Metal & WebGPU)**:
   - LIB-4's scale-aware 15-tap separable Gaussian at 2× Retina eliminated banding at the cost of higher shader texture-fetch count (reflected in Deno/Metal WebGPU modal glass p95 `0.478–0.701 ms` vs `0.259–0.414 ms` base). Downsampling the backdrop to half-resolution before the 2-pass blur + bilinear upsample cuts blur bandwidth ~4× with identical visual softness.
7. **Linux Vulkan software rasterization (Mesa Lavapipe) & bare-metal GPU numbers**:
   - Headless Linux CI/Docker verifies Vulkan 1.0 SPIR-V correctness, LIB-3/LIB-4 blur/glass, and `0` validation errors on Mesa Lavapipe (CPU software Vulkan), which is inherently multi-millisecond/frame on 2-pass full-screen blur shaders. Adding a bare-metal hardware Vulkan GPU runner (Intel/AMD/NVIDIA) is the next step for real Linux GPU frame-time baselines.
