# RFD0036: Typed Pointers (`ptr T`) & Provenance Classes — Decision Record

- **Status:** Decided — **Option (c): Targeted Compiler Micro-Optimizations (Do Not Adopt Full `ptr T` by Default)**
- **Author:** UltraLang Compiler Team
- **Date:** 2026-12-25
- **Spike Branch (Preserved, Unmerged):** `origin/spike/typed-pointers` (`05778e666ac3bd5ab55bd72b102b9da987c38b0d`)
- **Measurement Baseline:** `3ec48bd` (includes Perf Round 8 `c46d186`)

## 1. Decision

**Do not make full typed pointers (`ptr T` / `ptr? T`) the default in UltraLang.** Instead, adopt **Option (c)**: land four targeted, zero-breakage compiler optimizations directly on existing `bytes`, `vec`, and `T[]` IR:

1. **Per-handle non-resizing frozen `(ptr, len)` hoisting** in `lib/compiler/range.ultra` (captures the H1c `2.59×` x86-64 / `1.81×` Wasm speedup automatically when a companion container resizes).
2. **`TP_IDIOM_SUM_I64` SIMD reduction + TBAA-lite LICM on existing `T[]`** (`target_passes.ultra`, `range.ultra`, `arm64.ultra`, `x86_64.ultra`, `wasm.ultra` — captures H5 `2.0×–2.2×` native / `1.32×` Wasm SIMD128 and H3 `2.3×–2.8×` on existing `u8[]`/`i64[]` params).
3. **`nonnull_arr` elision on Wasm `op 37/39/41`** (`lib/compiler/wasm.ultra` — captures H2 `−29%` loop instructions and removes redundant `i64.eqz; if` wrappers).
4. **Bottom-up interprocedural escape summaries** in `lib/compiler/lifetime.ultra` (attacks the `80.7%` of non-reclaiming allocating functions in `ultrac` and `61.6%` in `ui_bench` currently blocked by leaf-only `ultra_fn_reclaims_heap`).

## 2. Prototype Design Evaluated (`spike/typed-pointers` @ `05778e6`)

The opt-in spike implemented:
- `ptr T` (non-null, aligned to `alignof(T)`, element-scaled `p[i]` / `ptr_add p i`) and `ptr? T` (nullable); no `const ptr T` (function-level `effects(read)` already tracks mutability without viral signature duplication).
- Explicit greppable escapes only: `ptr_to_i64`, `i64_to_ptr(T, x)`, `ptr_cast(U, p)` (failing TBAA closed when present).
- Provenance taxonomy (`stack`, `heap`, `foreign`, `opaque`) without Rust-style lifetimes, borrow checking, or GC.
- End-to-end backend lowering: TBAA-lite LICM (`range.ultra`), non-null seeding (`arm64`/`x86_64`/`wasm`), and SIMD `sum(ptr i64, n)` (`NEON add.2d`, `SSE2 paddq`, `Wasm SIMD128 i64x2.add` with `0` `v128` in `wasm-mvp`).

## 3. Measured Evidence

### 3.1 Optimization Hypotheses (Before vs After, Verified `--verify-opt` + `WebAssembly.validate`)

| # | Hypothesis | macOS ARM64 | Linux x86-64 Docker | Node Wasm (`simd128` / `mvp`) | Verdict |
|---|---|---:|---:|---:|---|
| **H1a** | Indirection removal (`bytes_get`+`bytes_set`, non-resizing) | 35.1 → 35.8 ms (~0%) | 38.1 → 36.1 ms (−5%) | **98.8 → 44.7 ms (2.21×)** | Wasm win; native already hoisted |
| **H1b** | Indirection removal (read-only `bytes` scan) | 94.8 → 93.1 ms (−1.8%) | 125.2 → 126.5 ms (~0%) | 96.4 → 95.1 ms (−1.3%) | No win (`__ur_hoist_frozen_fn` already matches) |
| **H1c** | Indirection removal (companion `out` resizes via `bytes_push_u8`) | 77.5 → 75.5 ms (−2.6%) | **213.0 → 82.3 ms (2.59×)** | **82.2 → 45.5 ms (1.81×)** | **Big win** — captured by per-handle frozen hoist without `ptr T` |
| **H2** | Non-null guard elision (`i64[]`/`u8[]` vs `ptr T`, scalar) | ~0% wall (**−28.6% insns**: 7→5) | ~0–1% wall | **−3.0%** wall | Code-size win; OoO hides predicted `cbz` |
| **H3** | TBAA-lite LICM (write `ptr u8`, read loop-inv `ptr i64`) | **82.5 → 36.0 ms (2.29×)** | **97.2 → 41.3 ms (2.35×)** | **131.5 → 46.9 ms (2.80×)** | **Big win** — applies directly to existing `T[]` |
| **H4** | Bounds checks (`param_n` / `own_len` / `ptr u8`) | 31.9 / 33.0 / 32.6 ms | 32.2 / 32.2 / 32.0 ms | **74.8 → 45.2 → 37.1 ms** | Bare `ptr T` drops safety; `own_len` already elides checks |
| **H5** | Auto-vectorization `sum(ptr i64, n)` | **32.6 → 16.5 ms (1.98×)** | **33.6 → 15.6 ms (2.15×)** | **39.9 → 30.3 ms (1.32×)** (MVP: 39.6→39.1) | **Big win** — works on `i64[]` with 1 pre-loop null guard |
| **H6** | Alignment (byte-wise LE u64 vs aligned `ptr i64`) | **81.3 → 16.4 ms (4.96×)** | **128.5 → 16.2 ms (7.93×)** | **99.0 → 19.8 ms (5.00×)** | Already expressible via `ptr_read_i64` |
| **H7** | Provenance → `ultra_fn_reclaims_heap` corpus census | `ultrac`: **1/265** reclaim (**213** fail on `has_call`) | `ui_bench`: **0/112** reclaim (**69** fail on `has_call`) | `stack_arr`: 61/119 (`ultrac`), 5/30 (`ui_bench`) | Blocked by non-leaf calls (80%), not pointer types |

### 3.2 Program-Facing Token Cost (`o200k_base`, Final User Programs)

| Program-Facing File | Orig Tok | `ptr T` Conv Tok | dTok | d% | Cast Escapes |
|---|---:|---:|---:|---:|---:|
| `examples/life_studio/sim.ultra` (412L) | 3,471 | 3,307 | −164 | −4.72% | 0 |
| `examples/ultrafind/glob.ultra` (111L) | 1,062 | 1,036 | −26 | −2.45% | 0 |
| `examples/gpu_nbody/main.ultra` (304L) | 3,949 | 3,962 | +13 | +0.33% | 0 |
| `examples/ultrasort/core.ultra` (943L) | 10,844 | 10,818 | −26 | −0.24% | 2 (SWAR) |
| `examples/ultragzip/rfc1952.ultra` (1,245L) | 13,710 | 13,612 | −98 | −0.71% | 0 |
| `bench/index/suite.ultra` (1,734L) | 11,901 | 11,901 | 0 | 0.00% | 0 |
| **TOTAL (6 user programs)** | **44,937** | **44,636** | **−301** | **−0.67%** | **2** (`≈ −0.57%` w/ param annotations) |

*(Heterogeneous FFI bindings like `lib/ui/platform/windows_ext.ultra` regressed `+2.79%` tokens with `20` escapes in 354L.)*

### 3.3 Compiler Speed, Peak RSS & Corpus Breakage

- **Compile speed & peak RSS (`examples/ultrac/main.ultra`, `3ec48bd` vs `05778e6`)**:
  - macOS ARM64 (5-run median): `macos-arm64` `364.6 → 366.7 ms` (+0.6%, RSS `303.8 → 303.8 MB`); `linux-x86_64` `386.1 → 383.6 ms` (−0.6%, RSS `312.7 → 312.7 MB`); `wasm-simd128` `406.5 → 407.3 ms` (+0.2%, RSS `463.8 → 464.0 MB`); `wasm-mvp` `404.1 → 403.1 ms` (−0.3%, RSS `463.6 → 463.7 MB`).
  - Linux x86-64 Docker (3-run median): `linux-x86_64` `620.2 → 632.0 ms` (+1.9%, RSS `373.4 → 373.4 MB`); `wasm-simd128` `634.5 → 638.5 ms` (+0.6%, RSS `505.1 → 505.1 MB`).
- **Breakage if default (742 `.ultra` files)**: `6,156` `ptr_read_*` (336 files), `2,680` `ptr_write_*` (147 files), `5,510` `bytes_ptr`/`vec_ptr`/`str_ptr` (439 files), `2,145` `mem_*` (267 files), `1,790` `extern`/`ffi_call`/`dlopen`/`dlsym`/`cb_create` (39 files), `1,526` `T[]` params (118 files).

## 4. Rationale

While program-facing tokens are slightly favorable (`−0.57%`) and compile speed/RSS overhead is negligible (`+0.0 MB`), every major measured speedup can be captured directly on existing `bytes`, `vec`, and `T[]` without breaking 439 files or forcing hundreds of `ptr_cast` / `ptr_to_i64` escapes at FFI and SWAR boundaries. Scoped `ptr Struct` at `extern fn` boundaries remains an optional future RFD if FFI ergonomics ever warrant it.
