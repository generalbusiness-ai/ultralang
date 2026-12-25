# RFD0036: First-Class Typed Pointers (`ptr T` / `ptr? T`) — Staged Adoption

- **Status:** Accepted — **Yes, Staged Adoption (Phase 1: Coexisting Safety-Carrying `ptr T` / `ptr? T`, Phase 2: Targeted Migrations & Perf Verification, Phase 3: Default-for-New-Code Decision)**
- **Author:** UltraLang Compiler Team
- **Date:** 2026-12-25 (updated from initial Option (c)-only record after user direction)
- **Prior Spike Branch (Preserved, Unmerged):** `origin/spike/typed-pointers` (`05778e666ac3bd5ab55bd72b102b9da987c38b0d`)
- **Landed Option (c) Foundation:** `47ec9bf` (per-handle frozen hoist), `412ba09` (`TP_IDIOM_SUM_I64` SIMD + whole-program TBAA-lite LICM), `6060917` (Wasm `nonnull_arr` elision), `2192065` + `f39beb3` (interprocedural heap reclamation + custom-allocator guard)

## 1. Decision

Adopt **`ptr T` (non-null) and `ptr? T` (nullable)** as **first-class, safety-carrying pointer types** in UltraLang, delivered in three measured stages while **coexisting indefinitely** with existing untyped `ptr_read_*` / `ptr_write_*`, `bytes_ptr` / `vec_ptr` / `str_ptr`, `T[]`, and all 1,790 existing FFI sites:

- **Phase 1 (Type System + Codegen + Coexistence):**
  - First-class `ptr T`, `ptr? T`, `ptr void`, `ptr? void`, and `ptr Struct` / `ptr? Struct` across parameters, locals, return types, `struct` / `struct C` fields, and `ffi_call`.
  - Element-typed `p[i]` / `p[i] = v` (scaled by `sizeof(T)`, checked against `T`) and `p.field` / `p.field = v` (plus `p[i].field`) on `ptr Struct`.
  - Compile-time null safety with flow-sensitive narrowing (`if p != 0`, `if p == 0; return ...; end`, `while p != 0`, `assert (p != 0)`).
  - Native zero-escape interop: `mem_*`, `io_write`, `io_read` accept `ptr u8` / `ptr T` directly (rejecting un-narrowed `ptr? T`); `ffi_call` and `struct C` fields accept `ptr T`, `ptr? T`, `ptr void`, `ptr? void`, and `ptr Struct` with zero casts (eliminating the spike's `windows_ext.ultra` `+2.79%` / 20-escape FFI regression).
  - Explicit `ptr_cast(T, expr)` / `ptr_cast(ptr T, expr)` / `ptr_cast(ptr? T, expr)` as the **sole** type/provenance escape hatch (automatically taints `fn_tbaa_unsafe` fail-closed).
  - Backend integration: non-null `ptr T` seeds `is_nonnull` (ARM64/x86-64) and `nonnull_arr` (Wasm), feeds directly into TBAA-lite LICM (`range.ultra`) and `TP_IDIOM_SUM_I64` SIMD (`arm64`/`x86_64`/`wasm-simd128`).
- **Phase 2 (High-Win Migrations & Measurements):**
  - Migrate user programs with clear token/ergonomic wins (`examples/life_studio/sim.ultra`, `examples/ultrafind/glob.ultra`, `examples/ultragzip/rfc1952.ultra`), preserving bit-exact outputs/framebuffers, and verify H1c/H2/H5/H6 runtime gains unlocked by `ptr T`.
- **Phase 3 (Default-for-New-Code Decision):**
  - Re-evaluate after Phase 1+2 measurements and record whether `ptr T` becomes the recommended default for new low-level/FFI code while retaining coexistence for existing code.

## 2. Safety Case (Why First-Class `ptr T` Beyond Micro-Opts)

Option (c) captured several raw throughput wins on `bytes`/`vec`/`T[]`, but raw `i64` pointers (`ptr_read_u8`, `ptr_write_u32`, `bytes_ptr`) still erase **six critical invariants** that `ptr T` / `ptr? T` enforces statically without GC or borrow checking:

1. **Typed dereference & assignment checking:** `ptr u8`, `ptr u32`, `ptr i64`, `ptr f64`, and `ptr MyStruct` are distinct, incompatible types. Writing a `u32` through a `ptr u8` or passing a `ptr Foo` to a `ptr Bar` is a compile-time error — preventing silent width truncation, stride bugs, and type confusion. `ptr void` / `ptr? void` represents opaque handles (`HWND`, `HDC`, `void*`) and cannot be dereferenced or indexed.
2. **Pointee alignment invariants:** Every `ptr T` carries natural alignment `alignof(T)` (`1` for `u8`/`i8`, `2` for `u16`/`i16`, `4` for `u32`/`i32`/`f32`, `8` for `i64`/`u64`/`f64`/`Struct`). `p[i]` and `ptr_add p i` scale by `sizeof(T)`, preserving alignment by construction instead of relying on manual `i << 2` / `i << 3` byte offsets.
3. **Non-null by default (`ptr T`) with explicit nullable form (`ptr? T`):** Passing `0` or an un-narrowed `ptr? T` to a `ptr T` parameter, dereferencing `ptr? T` (`p[i]`, `p.field`), or passing `ptr? u8` to `mem_*`/`io_write` is rejected at compile time. Flow-sensitive narrowing (`if p != 0`, `if p == 0; return ...; end`, `while p != 0`, `assert (p != 0)`) promotes `ptr? T` to `ptr T` safely inside the guarded scope and revokes narrowing upon reassignment.
4. **Bounds where a length is in scope:** `p[i]` lowers directly to typed array IR ops (`op 37..42`) and integrates with `lib/compiler/range.ultra` interval analysis when paired with a length/slice bound in scope.
5. **TBAA / aliasing knowledge for optimizations:** Distinct `ptr T` / `ptr U` element widths feed directly into whole-program TBAA-lite LICM (`fn_tbaa_unsafe`, `range.ultra`), enabling loop-invariant load hoisting across disjoint-width writes while failing closed whenever `ptr_cast` appears.
6. **Single explicit escape (`ptr_cast`) + zero-escape typed FFI:** `ptr_cast(T, expr)` is the one greppable escape hatch for SWAR / type punning / raw address reinterpretation (and automatically taints TBAA). Meanwhile, `ffi_call` and `struct C` pointer fields (`hwnd: ptr? void`, `buf: ptr u16`, `form: ptr WinCompositionForm`) accept typed pointers natively, so Win32/POSIX/Metal FFI code gets type safety **without** the `+2.79%` token tax or 20 cast escapes observed in the untyped-FFI spike.

## 3. Measured Baseline Evidence (Spike `05778e6` & Option (c) Landed)

### 3.1 Optimization Hypotheses (Before vs After, Verified `--verify-opt` + `WebAssembly.validate`)

| # | Hypothesis | macOS ARM64 | Linux x86-64 Docker | Node Wasm (`simd128` / `mvp`) | Status |
|---|---|---:|---:|---:|---|
| **H1a** | Indirection removal (`bytes_get`+`bytes_set`, non-resizing) | 35.1 → 35.8 ms (~0%) | 38.1 → 36.1 ms (−5%) | **98.8 → 44.7 ms (2.21×)** | Captured by `ptr T` & range hoist |
| **H1b** | Indirection removal (read-only `bytes` scan) | 94.8 → 93.1 ms (−1.8%) | 125.2 → 126.5 ms (~0%) | 96.4 → 95.1 ms (−1.3%) | Already hoisted |
| **H1c** | Indirection removal (companion `out` resizes via `bytes_push_u8`) | 77.5 → 75.5 ms (−2.6%) | **213.0 → 82.3 ms (2.59×)** | **82.2 → 45.5 ms (1.81×)** | Landed (`47ec9bf`) + `ptr T` |
| **H2** | Non-null guard elision (`i64[]`/`u8[]` vs `ptr T`, scalar) | ~0% wall (**−28.6% insns**: 7→5) | ~0–1% wall | **−14% to −16%** (`6060917`) | Landed Wasm (`6060917`) + Phase 1 `ptr T` |
| **H3** | TBAA-lite LICM (write `ptr u8`, read loop-inv `ptr i64`) | **82.5 → 36.0 ms (2.29×)** | **97.2 → 41.3 ms (2.35×)** | **131.5 → 46.9 ms (2.80×)** | Landed (`412ba09`) + Phase 1 `ptr T` |
| **H4** | Bounds checks (`param_n` / `own_len` / `ptr u8`) | 31.9 / 33.0 / 32.6 ms | 32.2 / 32.2 / 32.0 ms | **74.8 → 45.2 → 37.1 ms** | `ptr T` + `range.ultra` |
| **H5** | Auto-vectorization `sum(ptr i64, n)` | **32.6 → 16.5 ms (1.98×)** | **33.6 → 15.6 ms (2.15×)** | **39.9 → 30.3 ms (1.32×)** (MVP: 39.6→39.1) | Landed (`412ba09`) + Phase 1 `ptr T` |
| **H6** | Alignment (byte-wise LE u64 vs aligned `ptr i64`) | **81.3 → 16.4 ms (4.96×)** | **128.5 → 16.2 ms (7.93×)** | **99.0 → 19.8 ms (5.00×)** | Natural alignment via `ptr T` |
| **H7** | Interprocedural heap reclamation (`lifetime.ultra`) | `bench_item4`: **177.8 → 1.39 MB** (`128×`) | **177.2 → 11.6 MB**, −11% wall | **176.44 → 1.00 MB** (`176×`), **2.13×** wall | Landed (`2192065` + `f39beb3`) |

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

*(Note: the spike's `windows_ext.ultra` `+2.79%` / 20-escape regression was caused by untyped `ffi_call`/`struct C` in the spike prototype; Phase 1's typed `ffi_call` + `ptr void` / `ptr? void` + `ptr Struct` eliminates those escapes.)*

### 3.3 Compiler Speed, Peak RSS & Coexistence Scope

- **Spike compile speed & peak RSS (`examples/ultrac/main.ultra`, `3ec48bd` vs `05778e6`)**:
  - macOS ARM64 (5-run median): `macos-arm64` `364.6 → 366.7 ms` (+0.6%, RSS `303.8 → 303.8 MB`); `linux-x86_64` `386.1 → 383.6 ms` (−0.6%, RSS `312.7 → 312.7 MB`); `wasm-simd128` `406.5 → 407.3 ms` (+0.2%, RSS `463.8 → 464.0 MB`); `wasm-mvp` `404.1 → 403.1 ms` (−0.3%, RSS `463.6 → 463.7 MB`).
  - Linux x86-64 Docker (3-run median): `linux-x86_64` `620.2 → 632.0 ms` (+1.9%, RSS `373.4 → 373.4 MB`); `wasm-simd128` `634.5 → 638.5 ms` (+0.6%, RSS `505.1 → 505.1 MB`).
- **Coexistence surface (742 `.ultra` files — zero forced migration):** `6,156` `ptr_read_*` (336 files), `2,680` `ptr_write_*` (147 files), `5,510` `bytes_ptr`/`vec_ptr`/`str_ptr` (439 files), `2,145` `mem_*` (267 files), `1,790` FFI sites (39 files), `1,526` `T[]` params (118 files). All continue compiling and running unchanged alongside `ptr T` / `ptr? T`.

## 4. Phased Implementation & Verification Log

- **Phase 1:** First-class `ptr T` / `ptr? T` / `ptr void` / `ptr? void` / `ptr Struct` type system, flow-sensitive null narrowing, typed `p[i]` & `p.field`, native `mem_*`/`io_write`/`ffi_call`/`struct C` interop, explicit `ptr_cast`, and backend non-null/TBAA/SIMD integration *(in progress)*.
- **Phase 2:** Migrate `examples/life_studio/sim.ultra`, `examples/ultrafind/glob.ultra`, `examples/ultragzip/rfc1952.ultra`, verify bit-exact outputs and measure token/perf deltas *(next)*.
- **Phase 3:** Default-for-new-code decision with measured Phase 1+2 data *(pending Phase 2)*.
