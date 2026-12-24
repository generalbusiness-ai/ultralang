# RFD0026 - Per-Target Optimization Pipelines and `TargetDesc`

- Feature Name: `per-target-pipelines`
- Status: Draft (design + inventory)
- Start Date: `2026-12-24`
- Extends: `RFD0004`, `RFD0008`, `RFD0021`
- Baseline Commit: `504294f` (`origin/main`)

## Summary

UltraLang compiles one shared flat 4-word IR (`u:UltraEnv`) to 10 shipping targets across 4 ISAs (`arm64`, `x86_64`, `riscv64`, `wasm32`) plus a `c99` backend. Today, target knowledge is scattered across ad-hoc struct booleans (`target_os`, `is_windows`, `is_wasi`, `image_target`), duplicated backend-local analyses (non-null propagation, `has_mod_or_buf` pre-scans, constant-division strength reduction), and implicit ABI/ISA assumptions baked directly into emitters. Some backends even flip flags belonging to another OS to steer lowering (e.g. `macos_x86_64.ultra:1338` sets `nx.is_windows = 1` during function emission, and `win_arm64.ultra:1139` sets `na.target_os = 1`).

This RFD inventories every target-specific decision in the compiler today, proposes a read-only `TargetDesc` descriptor covering all 10 targets in `lib/compiler/targets.ultra`, defines a **two-tier pipeline** (portable proven IR passes vs. a declared, ordered per-target pass list gated on `TargetDesc` with `--print-pipeline` introspection), calls out soundness, golden-test, `--target all`, and `S2 == S3` bootstrap risks, and specifies a minimal first implementation slice.

---

## 1. Inventory of Target-Specific Decisions Today

Every entry below cites the exact `file:line` on `504294f`, states what it decides, and classifies it as either a **Pass** (reusable analysis or IR/CFG transform that belongs in a named pipeline stage) or **ISel** (instruction selection, register encoding, or object/ABI lowering that should stay in the backend emitter).

### 1.1 Hardcoded Target / OS / Arch Conditionals

| Location | What it decides | Kind |
|---|---|---|
| `lib/compiler/targets.ultra:11-64` | Maps target IDs `0..9` (`macos-arm64`, `macos-x86_64`, `macos-universal`, `linux-arm64`, `linux-x86_64`, `linux-riscv64`, `windows-x86_64`, `windows-arm64`, `wasm`, `wasi`) and CLI-only `10` (`all`) to backend entrypoints; `id == 2` emits both `0` and `1` onto the same `u:UltraEnv` and calls `fat_macho_build`. | Dispatch |
| `lib/cli/host.ultra:6-28` | Execution host detection from embedded `native_image_target` (`op 61`); restricts self-hosting host execution to `{0, 3, 4}`. | Dispatch |
| `lib/cli/native.ultra:648` | Hardcodes `s_arch = if cmd.target == 1 \|\| cmd.target == 4 \|\| cmd.target == 6 then 1 else 0 end` for `--stack-report` / `--max-stack-bytes` (silently misclassifies `riscv64`/`wasm`/`wasi` as ARM64 `0`). | Pass-gate |
| `lib/compiler/verify.ultra:194-227` | Switches on `arch == 0` (ARM64) vs `arch == 1` (x86-64) for exact frame size computation (`ultra_compute_frame_bytes_arm64` vs `ultra_compute_frame_bytes_x64`) and inline-builtin classification (`__uv_is_inline_builtin`). | Pass |
| `lib/compiler/arm64.ultra:27-28,271-344,671-7713,14241,14527-14912` | `na.target_os` (`0`=macOS Mach-O `svc #0x80` in `x16`, `1`=Linux ELF64 `svc #0` in `x8`), `na.image_target` (`0` or `3`), `na.heap_unmap_nr` (`73` vs `215`), Mach-O ad-hoc codesig + `pthread` vs Linux `clone`/futex. | ISel / ABI |
| `lib/compiler/win_arm64.ultra:5,124-137,1139-1140,1432` | Sets `na.target_os = 1` (reusing Linux paths) and `na.image_target = -1` (instead of `7`), relies on `arm64.ultra` never allocating `x18`, emits PE32+ `.idata` IAT calls via `adrp x16; ldr x16; blr x16`, and rewrites `exit()` calls. | ISel / ABI |
| `lib/compiler/x86_64.ultra:26-27,214-5589,7959-8076,13447,13595-13911` | `nx.is_windows` switches PE32+/Win64 IAT/VirtualAlloc/`rto[75]` exit vs Linux SysV ELF64 `syscall`; `nx.image_target` (`4` vs `-1`); `nx.heap_unmap_nr` (`11` vs `0`). | ISel / ABI |
| `lib/compiler/macos_x86_64.ultra:65-107,1338-1340,1529-1543,1624` | Sets `nx.is_windows = 1` during user-fn emission so `exit()` calls `rto[75]` instead of Linux `SYS_exit (60)`, then flips `nx.is_windows = 0` for SysV runtime emission before overriding every syscall rid with macOS XNU `0x2000000 + nr` (`CF=1` errno) + `LC_MAIN` Mach-O + ad-hoc codesig; sets `nx.image_target = -1`, `nx.heap_unmap_nr = 0x2000049`. | ISel / ABI |
| `lib/compiler/wasm.ultra:22,42,4043,5781-5847,6743-6758,7173,7373-7394,8120,8378,10980-10981` | `nw.is_wasi` gates WASI imports, `_start` wrapper, runtime builtin routing (`__nw_builtin_rt`), `OP_EXIT` trapping, and whole-program DCE (`ultra_opt_dce` runs ONLY when `is_wasi != 0`; bare `wasm` exports all functions). | Pass-gate + ABI |
| `lib/compiler/c99.ultra:11,271-275,394,848` | Emits `#ifdef __aarch64__` `<arm_neon.h>` 64B NEON `mem_count_u8` loop inside C runtime; invokes `cc -O2`. | ISel / Runtime |

### 1.2 ISA Feature Assumptions

| Location | Assumption / Decision | Kind |
|---|---|---|
| `lib/compiler/arm64.ultra:357-380,543,1332,1403,4701,5956,6224,11764` | Unconditionally assumes **ARMv8-A NEON** (`ldp q`/`stp q`/`str q`/`dup.16b`/`cmeq.16b`/`umax.16b`/`umaxv.16b`/`uaddlv`) in runtime kernels (`mem_set`, `mem_find_u8`, `mem_count_u8`, `mem_eq`, `mem_cmp`, SHA/crypto) and inline loop idioms; assumes hardware `sdiv` (`13198`) and `smulh`/`umulh` (`13182-13186`). | Pass-gate + ISel |
| `lib/compiler/x86_64.ultra:1494,2628,3356,10890` | Unconditionally assumes **x86-64 SSE2** (`movdqu`, `pcmpeqb`, `pmaxub`, `psubusb`, `pmovmskb`, `pshufd`) in runtime kernels (`mem_set`, `mem_find_u8`, `mem_count_u8`) and inline loop idioms; assumes 64x64->128 `mul`/`imul` (`12111,12121`) and `idiv` (`12139`). No AVX2/BMI2/POPCNT used. | Pass-gate + ISel |
| `lib/compiler/wasm.ultra:867-1058,3901-4016` | Unconditionally emits **Wasm SIMD128 (`0xFD`)** (`v128.load`, `i8x16.eq`, `v128.any_true`, `i8x16.add`) for runtime `mem_find_u8` and `mem_count_u8` (64B 4x-unrolled + 16B tail), whereas `mem_set` (`wasm.ultra:662-700`) is still a scalar byte loop. | ISel / Runtime |
| `lib/compiler/riscv64.ultra:435-440,874-895,2649-2747,4555-4565` | Assumes **RV64IM** (`div`/`divu`/`rem`/`remu`); emits scalar-only loops for `mem_set`, `mem_find_u8`, `mem_count_u8`, LUT kernels (no RVV vector extension). | ISel / Runtime |
| All backends (`ir.ultra`, `arm64`, `x86_64`, `riscv64`, `wasm`, `c99`) | **No hardware FP IR opcodes** today (floating-point is software IEEE-754 bit manipulation in `i64`; RV64D encoders exist in `lib/binfmt/riscv64.ultra` but are unused by `riscv64.ultra`). | ISA capability |

### 1.3 Register Files, Reserved Registers, Pointer Width & ABI Quirks

| Location | What it decides | Kind |
|---|---|---|
| `lib/compiler/arm64.ultra:9649,9938-9943,10083-10084,10737-10738,10837-11100` | 64-bit pointers. Fixed reserved: `x0` (ret/cache), `x9..x12` (scratch), `x18` (platform-reserved, critical for macOS & Windows ARM64), `x28` (bump-slab base), `x29..x31` (FP/LR/SP). Callee-saved pool: `x19..x27` (9 regs). Caller-saved pool: `x13..x15, x8` + `x16..x17` when `allow_ip = (nl + max_out) < 4000` (4 or 6 regs), plus `x1..x7` in leaf fns (up to 22 regs). Validated fail-closed by `ultra_arm64_verify_regalloc` (`9652`). | Pass (RegAlloc) |
| `lib/compiler/x86_64.ultra:9007-9023,9845-10084,10530-10722` | 64-bit pointers. Fixed reserved: `rax/rcx/rdx` (scratch/mul/div), `rsp/rbp` (stack/frame), `r15` (bump-slab base). Callee-saved pool: `rbx, r12, r13, r14` (4 regs). Caller-saved pool: `r10, r11, r8, r9, rsi, rdi` (6 regs; leaf fns up to 10 regs). Because x86-64 has only 4 callee-saved regs (vs 9 on ARM64, 11 on RV64), implements **loop-scoped register promotion** (`n_lp_promo`, `10530-10722`) to hoist spilled pointers/IVs in natural loops. Validated by `ultra_x64_verify_regalloc` (`9007`). | Pass (RegAlloc + LoopPromo) |
| `lib/compiler/riscv64.ultra:5,160,3927-3932,4445-4467` | 64-bit pointers. `s11` (`x27`) = bump-slab base. Simple weight-sorted callee-saved allocation over `s0..s10` (11 regs); no caller-saved temp pool, no disjoint-loop interval reuse, no regalloc verifier yet. | Pass (RegAlloc) |
| `lib/compiler/wasm.ultra:91-109,135-380,402-460,8008,8273,8583-8595` | **32-bit linear-memory pointers** (`i32.wrap_i64` on every memory op, `0x3FFFFFFF` range checks in fast loops); infinite typed virtual locals (`i64`, `i32`, `v128`); Wasm-specific stackification (`__nw_pass_stackify`, `8008`) and local slot compaction (`__nw_pass_reuse_locals`, `8273`); source-level `:i32`/`:u32` ABI parsing (`__nw_parse_abi_sigs`, `170`) so exported Wasm functions use native `i32` signatures. | Pass (Wasm-specific) + ISel |

### 1.4 Optimization Passes, Divmagic, Null Guards, Idioms, Inlining & Peepholes

| Area | Locations | What is decided today | Kind |
|---|---|---|---|
| **Portable IR pipeline** | `lib/compiler/ir.ultra:15449-15454` | Fixed unconditional sequence inside `__u_activate`: `__u_opt_inline` → `__u_opt_simplify` → `__u_opt_loop_idiom` (if rewrites > 0, re-run `__u_opt_simplify`) → `__u_opt_tce`. Runs once before target selection. | **Tier 1 Pass** |
| **Inlining heuristics** | `lib/compiler/ir.ultra:12977-13395` (`steps <= 24`, 1-BB leaf `<= 14`/`<= 12` insns, caller `<= 300`/`<= 1500` insns, `<= 1000` locals) **and** `lib/compiler/wasm.ultra:7066-7131,10096-10100` (`inl_budget = 8` const-arg leaf-loop inlining) | Portable IR inliner uses one fixed size cap for all targets. Wasm additionally runs a backend-local call-site inliner for constant-arg leaf loops (`inl_budget = 8`) to unlock `i32` fast byte loops and guard hoisting. | **Pass** (Tier 1 + Tier 2) |
| **Canonical loop-idiom lowering** | `lib/compiler/ir.ultra:14746-15210` | Unconditionally rewrites canonical byte-count and byte-find loops to `mem_count_u8` (`bid 57`) and `mem_find_u8` (`bid 23` via `op 45`), assuming backends have fast runtime kernels (true on ARM64 NEON, x86-64 SSE2, Wasm `v128`, C99 AArch64; neutral/slight call overhead on RV64 scalar). | **Tier 1/2 Pass** |
| **Backend loop-idiom vectorization** | `lib/compiler/arm64.ultra:11764-12125` (NEON 64B/16B fill & threshold scan), `lib/compiler/x86_64.ultra:10890-11250` (SSE2 64B/16B fill & threshold scan), `lib/compiler/wasm.ultra:8600-9175` (4x-unrolled pure-`i32` byte-count & filter-index loops) | Three completely separate, unshared loop-idiom matchers embedded inside instruction emission! ARM64 and x86-64 match the exact same IR shapes (Idiom 3A fill, Idiom 3B `>`/`>=` threshold scan) with duplicated ~350-line matchers. | **Matcher = Pass; emission = ISel** |
| **Range analysis, BCE & loop versioning** | `lib/compiler/range.ultra:780,1256-1994,2059-2276`; called from `arm64.ultra:14779`, `x86_64.ultra:13851`, `macos_x86_64.ultra:1531`, `win_arm64.ultra:1332`, `riscv64.ultra:5199`, `wasm.ultra:10981` | Mutates `u.code` in place once per live function (`u.range_done_fns`), rewriting bounds-checked builtins to unchecked forms, power-of-2 div/mod, mod-identity, and innermost loop versioning (up to 16 loops, 4 handles/loop). Not run for `c99`. Because `u.range_done_fns` marks functions done globally on `u`, all targets in `--target all` share the exact same mutated IR. | **Pass** (currently Tier 1-shaped, invoked lazily in Tier 2!) |
| **Divmagic / constant division** | `lib/compiler/divmagic.ultra:36,105,162`; `arm64.ultra:11259,13125-13205`; `x86_64.ultra:10269,12061-12150`; `wasm.ultra:5951-6041,10077`; `riscv64.ultra:4548-4568` | **Critical divergence**: ARM64 and x86-64 have 64x64->128 hardware `mulhi` (`smulh`/`umulh`, `imul`/`mul r64`), so they always lower `1 <= d <= 2^31-1` to full `divmagic_plan` (and `k <= 4` bounded modulo to `csel`/`cmov`). **Wasm lacks 64-bit `mulhi`**: `wasm.ultra:6011-6036` uses `divmagic_plan32` when `0 <= a <= 2^30-1` (single `i64.mul + i64.shr_u`), bounded-mod `select` when `a_ub < 4*d`, and **deliberately emits literal `i64.div_s`/`i64.rem_s` for unbounded 64-bit constants** so V8 TurboFan / Wasmtime lower to native `smulh`/`imul` instead of 4-mul software widening. **RV64** currently emits raw `rv64_div`/`rv64_rem` and never calls `divmagic_plan` at all. | **Policy = Pass; codegen = ISel** |
| **Null-guard elision & hoisting** | `arm64.ultra:9084,11148` (`__na_analyze_nonnull_ext`); `x86_64.ultra:8158,10158` (`__nx_analyze_nonnull_ext`); `wasm.ultra:10380-10520` (loop-invariant ptr-guard hoisting up to 4 ptrs); `riscv64.ultra:4766-4810` (always guards) | `__na_analyze_nonnull_ext` and `__nx_analyze_nonnull_ext` are **byte-for-byte identical IR analyses** duplicated in two files! Wasm adds loop-invariant null/neg guard hoisting (`__ptr_read_u8_nn`, `7312-7330`). | **Analysis = Pass; guard skip = ISel** |
| **`has_mod_or_buf` fast-path gates** | `arm64.ultra:10131-10161,11162-11259`; `x86_64.ultra:9188-9213,10172-10269` | Pre-scans each function for `op 6/7` or buffer builtins so `is_nonneg`, `is_nonzero`, and `divmagic_compute_ub` are skipped on functions without div/mod/buffer ops (compile-time optimization). | **Pass-gate** (shared analysis) |
| **If-conversion & cold-block outlining** | `arm64.ultra:12343-12725,14439-14467`; `x86_64.ultra:11378-11715,13505-13532`; `wasm.ultra:7659-7815` (`__nw_pass_ifconv`) | ARM64 (`csel`) & x86-64 (`cmovcc`) do inline diamond if-conversion + cold-block outlining (`cold_lo`, up to 32 cold regions, `rg_arms >= 3` or rare `x == C` inside loops) with nearly identical CFG checks. Wasm has a dedicated branchless `select`/`i64.extend_i32_u` if-conversion pass (`__nw_pass_ifconv`). | **Pass** (planning) + **ISel** (emission) |
| **Address reuse / RMW & peepholes** | `arm64.ultra:13743-13883,14028-14117`; `x86_64.ultra:12808-13060,13240-13359`; `x86_64.ultra:12990` (scaled SIB `[base + idx*scale]`) | Paired `c = arr[j]; arr[j] = val`, array RMW `arr[j] += k`, byte-ptr RMW, constant-index displacement folding, `wzr`/`xzr` zero-stores, `addb`/`subb`/`movb $imm8` memory-operand RMW, shift-register fusion, immediate-fold `OP+MOV`/`OP+RET` fusion. | **ISel** |

---

## 2. Proposed `TargetDesc`

Introduce `lib/compiler/target_desc.ultra` defining an immutable, pure-value `TargetDesc` struct constructed strictly from `(target_id, profile_id)` — **never** from host CPU probing, environment variables, or filesystem inspection.

```ultra
# ISA family IDs
#   0 = ARM64, 1 = X86_64, 2 = RISCV64, 3 = WASM32, 4 = C99
# OS / Runtime ABI IDs
#   0 = MACOS_XNU, 1 = LINUX_SYSV, 2 = WINDOWS_PE, 3 = WASM_BARE, 4 = WASM_WASI, 5 = HOST_C99
# Object format IDs
#   0 = MACHO, 1 = ELF64, 2 = PE32PLUS, 3 = WASM_MOD, 4 = FAT_MACHO, 5 = C99_SRC
# DivMagic strategy IDs
#   0 = NONE (raw hw div/rem or host C compiler)
#   1 = FULL_MULHI64 (pow2 + bounded-mod csel/cmov + full 64-bit mulhi reciprocal)
#   2 = NARROW_32_AND_JIT_DIV (pow2 + bounded-mod select + 32-bit narrow mul; literal i64.div_s for unbounded)
# Shipping profile IDs
#   0 = DEFAULT (per-target deterministic default)
#   1 = APPLE_ARM64 (Apple Silicon: 128B cache line, fast unaligned NEON ldp/stp, low branch mispredict)
#   2 = GENERIC_ARM64 (ARMv8.0-A baseline: 64B cache line, conservative alignment/unroll)
#   3 = GENERIC_X86_64 (x86-64-v1 SSE2 baseline: 64B cache line)
#   4 = WASM_SIMD128 (Wasm + SIMD128 v128)
#   5 = WASM_MVP (Wasm MVP without 0xFD v128)

struct TargetDesc
  target_id: i64          # 0..9 (matching native_target_name; -1 for C99)
  profile_id: i64         # Shipping profile (0..5)
  arch: i64               # 0=ARM64, 1=X86_64, 2=RISCV64, 3=WASM32, 4=C99
  os_abi: i64             # 0=MACOS, 1=LINUX, 2=WINDOWS, 3=WASM_BARE, 4=WASM_WASI, 5=C99
  obj_fmt: i64            # 0=MACHO, 1=ELF64, 2=PE32PLUS, 3=WASM, 4=FAT_MACHO, 5=C99
  image_target_id: i64    # Constant folded into OP_IMAGE_TARGET (op 61), -1 if unsupported host

  # Pointer & scalar geometry
  ptr_bits: i64           # 64 (native) or 32 (wasm32)
  cache_line_bytes: i64   # 128 (apple-arm64), 64 (linux/win arm64, x86-64, rv64), 0 (wasm/c99)

  # Register file & ABI quirks
  num_callee_regs: i64    # 9 (arm64), 4 (x86_64), 11 (rv64), 0 (wasm/c99)
  num_caller_regs: i64    # 6 (arm64 w/ ip), 6 (x86_64), 0 (rv64 today), 0 (wasm/c99)
  num_arg_regs: i64       # 8 (arm64/rv64), 6 (sysv x64), 4 (win x64), 0 (wasm)
  reserved_reg_mask: i64  # Bitmask of ABI-reserved regs (e.g. bit 18 = x18 on ARM64, bit 28 = slab, bit 15 = r15)
  allow_ip_scratch: i64   # 1 when x16..x17 usable for non-call-crossing temps (nl+max_out < 4000)
  exit_via_rt_call: i64   # 1 for macos-x86_64, windows-x86_64, windows-arm64 (replaces nx.is_windows hack!)
  heap_unmap_nr: i64      # OS munmap syscall nr (73 macos-arm64, 215 linux-arm64, 11 linux-x64, 0x2000049 macos-x64, 0 win/rv/wasm)
  honor_i32_abi: i64      # 1 for wasm/wasi (parse :i32/:u32 export signatures)

  # ISA feature flags & cost model
  has_simd: i64           # 1 if SIMD available (NEON / SSE2 / Wasm v128)
  vec_bytes: i64          # 16 (NEON, SSE2, v128) or 0 (RV64IM, wasm-mvp)
  has_mulhi64: i64        # 1 (ARM64 smulh/umulh, x86-64 imul/mul, RV64M mulh), 0 (Wasm32)
  has_hw_div64: i64       # 1 (ARM64 sdiv, x86-64 idiv, RV64M div, Wasm i64.div_s)
  has_cmov: i64           # 1 (ARM64 csel, x86-64 cmovcc, Wasm select), 0 (RV64IM)
  has_scaled_sib: i64     # 1 (ARM64 lsl #2/#3 reg, x86-64 SIB), 0 (RV64, Wasm)
  has_hw_f64: i64         # 0 today across all backends (reserved for future FP IR)
  div_cost_cycles: i64    # Relative cost (10 ARM64, 25 x86-64, 30 RV64, 12 Wasm JIT)
  div_strategy: i64       # 0=NONE, 1=FULL_MULHI64, 2=NARROW_32_AND_JIT_DIV
  bounded_mod_max_k: i64  # 4 (ARM64/x86-64/Wasm), 0 (RV64/C99 until enabled)

  # Target-tier pass enablement & tuning knobs
  enable_dce: i64               # 1 for all executables & WASI, 0 for bare wasm library exports
  enable_range_opt: i64         # 1 for all native/wasm targets, 0 for C99
  enable_loop_versioning: i64   # 1 for native/wasm targets, 0 for C99
  enable_nonnull_ext: i64       # 1 for ARM64 & x86-64 (extensible to RV64)
  enable_loop_reg_promo: i64    # 1 for x86-64 (4 callee-saved regs), 0 for ARM64/RV64/Wasm
  enable_ifconv: i64            # 1 for ARM64, x86-64, Wasm; 0 for RV64
  enable_cold_outline: i64      # 1 for ARM64 & x86-64; 0 for RV64 & Wasm
  enable_loop_idiom_vec: i64    # 1 for ARM64 (NEON) & x86-64 (SSE2); 0 for RV64
  enable_wasm_fast_byte: i64    # 1 for Wasm/WASI (4x-unrolled pure-i32 byte/filter loops)
  enable_wasm_guard_hoist: i64  # 1 for Wasm/WASI
  wasm_const_inl_budget: i64    # 8 for Wasm/WASI, 0 for native
  enable_regalloc_verify: i64   # 1 for ARM64 & x86-64 (when verify_opt enabled); 0 for RV64 until added
end
```

### Construction Table for All 10 Targets (`lib/compiler/targets.ultra`)

| ID | Target Name | Default Profile | Arch / OS / Fmt | `ptr_bits` | `cache_line` | `callee`/`caller` | `vec_bytes` / SIMD | `div_strategy` (`has_mulhi64`) | `image_target_id` | Key ABI / Pass Flags |
|---:|---|---|---|---:|---:|---:|---:|---|---:|---|
| **0** | `macos-arm64` | `APPLE_ARM64` | ARM64 / MACOS / MACHO | 64 | 128 | 9 / 6 | 16 (NEON) | `FULL_MULHI64` (1) | `0` | `x18` reserved, `heap_unmap_nr=73`, `exit_via_rt_call=0` |
| **1** | `macos-x86_64` | `GENERIC_X86_64` | X86_64 / MACOS / MACHO | 64 | 64 | 4 / 6 | 16 (SSE2) | `FULL_MULHI64` (1) | `-1` | `exit_via_rt_call=1`, `heap_unmap_nr=0x2000049`, `loop_reg_promo=1` |
| **2** | `macos-universal` | *composite* | FAT_MACHO (`0` + `1`) | — | — | — | — | — | — | Decomposes cleanly into `TargetDesc(0)` then `TargetDesc(1)` + `fat_macho_build` |
| **3** | `linux-arm64` | `GENERIC_ARM64` | ARM64 / LINUX / ELF64 | 64 | 64 | 9 / 6 | 16 (NEON) | `FULL_MULHI64` (1) | `3` | `x18` reserved, `heap_unmap_nr=215`, `exit_via_rt_call=0` |
| **4** | `linux-x86_64` | `GENERIC_X86_64` | X86_64 / LINUX / ELF64 | 64 | 64 | 4 / 6 | 16 (SSE2) | `FULL_MULHI64` (1) | `4` | `exit_via_rt_call=0`, `heap_unmap_nr=11`, `loop_reg_promo=1` |
| **5** | `linux-riscv64` | `DEFAULT` | RISCV64 / LINUX / ELF64 | 64 | 64 | 11 / 0 | 0 (none) | `NONE` (1 — opt-in later) | `-1` | `s11` slab, `ifconv=0`, `outline=0`, `loop_idiom_vec=0` |
| **6** | `windows-x86_64` | `GENERIC_X86_64` | X86_64 / WIN / PE32+ | 64 | 64 | 4 / 6 | 16 (SSE2) | `FULL_MULHI64` (1) | `-1` | `exit_via_rt_call=1`, `heap_unmap_nr=0`, `loop_reg_promo=1` |
| **7** | `windows-arm64` | `GENERIC_ARM64` | ARM64 / WIN / PE32+ | 64 | 64 | 9 / 6 | 16 (NEON) | `FULL_MULHI64` (1) | `-1` | `x18` strictly untouched, `exit_via_rt_call=1`, `x16` IAT clobber |
| **8** | `wasm` | `WASM_SIMD128` | WASM32 / BARE / WASM | 32 | 0 | 0 / 0 | 16 (`v128`) | `NARROW_32_AND_JIT_DIV` (0) | `-1` | `enable_dce=0`, `honor_i32_abi=1`, `wasm_fast_byte=1`, `guard_hoist=1`, `const_inl=8` |
| **9** | `wasi` | `WASM_SIMD128` | WASM32 / WASI / WASM | 32 | 0 | 0 / 0 | 16 (`v128`) | `NARROW_32_AND_JIT_DIV` (0) | `-1` | `enable_dce=1`, `honor_i32_abi=1`, `wasm_fast_byte=1`, `guard_hoist=1`, `const_inl=8` |

*(For `c99`: `target_id = -1`, `arch = 4`, `enable_range_opt = 0`, `div_strategy = 0`, deferring backend optimization to the external C compiler.)*

---

## 3. Proposed Two-Tier Pipeline

### Tier 1 — Portable, Semantics-Preserving IR Passes (Proven Once)

Runs once in `ultra_compile` (`lib/compiler/ir.ultra:15449-15454`) on `u:UltraEnv`, **completely target-agnostic** and shared across all 10 native/Wasm targets, C99, and the in-process VM:

1. `effect_check` (`ir.ultra:11358`) — mandatory before any transform (RFD0025).
2. `opt_inline` (`ir.ultra:12977`) — 0-arg constant evaluation + tiny 1-BB pure-leaf inlining.
3. `opt_simplify` (`ir.ultra:13515`) — O(N) intra-BB constant folding, copy prop, algebraic identities, pure-call reuse, redundant branch cleanup.
4. `opt_loop_idiom_canon` (`ir.ultra:14746`) — canonical `byte-count` / `byte-find` loops → `mem_count_u8` / `mem_find_u8` (with follow-up `opt_simplify` if rewritten).
5. `opt_tce` (`ir.ultra:14158`) — direct tail-call elimination and associative-commutative accumulator TRE.

**Key invariant**: Tier 1 NEVER consults `TargetDesc`. Its output IR (`u.code`, `u.canon_src`, `u.hash_hex`) is bit-identical regardless of which `--target` is requested.

### Tier 2 — Declared, Ordered Per-Target Pass List (Gated on `TargetDesc`)

Runs inside `native_target_emit` (`lib/compiler/targets.ultra:47`) given `td:TargetDesc`, producing read-only per-function plans or operating on an isolated per-target view (never clobbering `u.code` in a target-dependent way — see Section 4.3).

| Order | Pass Name | Gated By (`TargetDesc`) | Moves From | Output / Effect |
|---:|---|---|---|---|
| 1 | `dce_reachability` | `td.enable_dce` | `arm64:14778`, `x86_64:13850`, `riscv64:5198`, `wasm:10980`, `c99:589` | `live_fn: vec` (skipped on bare `wasm` exports) |
| 2 | `range_opt_and_version` | `td.enable_range_opt`, `td.enable_loop_versioning` | `range.ultra:2255` (called in 6 backends) | Range facts + BCE / pow2 / mod-id / loop versioning (isolated when target-varying) |
| 3 | `nonnull_ext_analyze` | `td.enable_nonnull_ext` | Deduplicated from `arm64:9084` + `x86_64:8158` into a shared IR pass | Read-only `(is_nonnull, insn_nonnull, bb_guard_nn)` |
| 4 | `divmagic_ub_analyze` | `td.div_strategy != 0 \|\| td.bounded_mod_max_k > 0` | Deduplicated `has_mod_or_buf` + `divmagic_compute_ub` (`arm64:11162-11259`, `x86_64:10172-10269`, `wasm:10077`) | Read-only `(slot_ub, is_nonneg, is_nonzero)` + per-op `DivPlan` (`POW2`, `BOUNDED_MOD`, `MULHI64`, `NARROW32`, `RAW_DIV`) |
| 5 | `loop_idiom_plan` | `td.enable_loop_idiom_vec \|\| td.enable_wasm_fast_byte` | Deduplicated matchers from `arm64:11764`, `x86_64:10890`, `wasm:8600` | Read-only per-header idiom tag (`FILL_U8`, `ZERO_I32/I64`, `SCAN_GT/GE`, `WASM_COUNT4X`, `WASM_FILTER_I32`) |
| 6 | `wasm_abi_and_const_inline` | `td.arch == WASM32` (`honor_i32_abi`, `wasm_const_inl_budget`) | `wasm.ultra:170,7066,10096` | Wasm `:i32`/`:u32` export signatures & const-arg leaf-loop inlining |
| 7 | `wasm_stackify_ifconv_hoist` | `td.arch == WASM32` (`enable_ifconv`, `enable_wasm_guard_hoist`) | `wasm.ultra:7659,8008,8273,10380` | Stackification, branchless `select` if-conv, local reuse, loop-invariant ptr guard hoisting |
| 8 | `native_ifconv_outline_plan` | `td.enable_ifconv`, `td.enable_cold_outline` | `arm64:12343-12725`, `x86_64:11378-11715` | Diamond `csel`/`cmov` candidates + `cold_lo..cold_hi` outline plan |
| 9 | `regalloc` + `loop_reg_promo` | `td.num_callee_regs`, `td.num_caller_regs`, `td.reserved_reg_mask`, `td.enable_loop_reg_promo` | `arm64:10837`, `x86_64:9845,10530`, `riscv64:4445` | `reg_of_slot`, `slot_off`, `lp_p_*` promotion plan |
| 10 | `regalloc_verify` | `td.enable_regalloc_verify && u.verify_opt != 0` | `arm64:9652`, `x86_64:9007` | Fail-closed verification against `td.reserved_reg_mask` & liveness |
| 11 | `isel_and_emit` | Backend emitter for `td.arch` + `td.obj_fmt` + `td.os_abi` | `arm64`, `x86_64`, `macos_x86_64`, `win_arm64`, `riscv64`, `wasm` | Machine code / Wasm bytes + container (`Mach-O`, `ELF64`, `PE32+`, `Wasm`) |

### What Stays in Instruction Selection (Not a Pipeline Pass)

The following are genuine ISA/encoding/ABI details and must **stay inside each backend's instruction selector and container builder**:
- Scaled SIB / shifted-register addressing (`x64_load_i64_sib`, `arm64_ldr_reg_lsl3`), constant-displacement folding, `wzr`/`xzr` zero-stores.
- Single-instruction memory-operand RMW (`addb`/`subb`/`movb $imm8` on x86-64) and local paired read+write address reuse (`did_pair`, `did_prmw`).
- Immediate-value fusion (`OP+MOV`, `OP+RET`, `add`/`sub` 12-bit imm vs 32-bit imm, `movz`/`movk` materialization).
- OS syscall numbers, error conventions (`CF=1` vs `-errno`), IAT calls (`x16`/`rip`), Mach-O ad-hoc SHA-256 codesig, ELF64/PE32+ headers, and `UPUL` source capsule embedding.
- Vector instruction encoding (`_na_stp_q`/`_na_umaxv_16b`, `__nx_movdqu_store`/`__nx_pmaxub`, `wasm_v128_load`).

### Debuggability: `--print-pipeline`

Add a read-only CLI flag `--print-pipeline` (for `ultrac build --print-pipeline [--target <t>] [--profile <p>]`) that prints the resolved `TargetDesc` and exact ordered Tier 1 + Tier 2 pass list (with `[on]` / `[off: reason]`) to stdout and exits 0 without emitting a binary. Example output for `--target wasm`:

```text
target=wasm (id=8) profile=wasm-simd128 arch=wasm32 os_abi=wasm-bare fmt=wasm ptr=32b vec=16B mulhi64=no div=narrow32+jit
tier1 (portable):
  [on ] effect_check
  [on ] opt_inline
  [on ] opt_simplify
  [on ] opt_loop_idiom_canon
  [on ] opt_tce
tier2 (wasm):
  [off] dce_reachability (bare wasm exports all functions)
  [on ] range_opt_and_version
  [off] nonnull_ext_analyze (handled by wasm_guard_hoist)
  [on ] divmagic_ub_analyze (strategy=narrow32+jit, bounded_mod_k=4)
  [on ] loop_idiom_plan (wasm_fast_byte=on, loop_idiom_vec=off)
  [on ] wasm_abi_and_const_inline (i32_abi=on, const_inl_budget=8)
  [on ] wasm_stackify_ifconv_hoist (ifconv=on, guard_hoist=on)
  [off] native_ifconv_outline_plan (arch=wasm32)
  [off] regalloc (arch=wasm32)
  [on ] isel_and_emit (wasm32/wasm)
```

For `--target macos-universal` or `--target all`, `--print-pipeline` prints Tier 1 once followed by each constituent target's Tier 2 block.

---

## 4. Risks & Mitigations

### 4.1 Soundness & Silent Semantic Drift Across Targets

1. **Divmagic narrow-width assumptions (`divmagic.ultra:105`, `wasm.ultra:6011`)**: `divmagic_plan32` is ONLY valid when `0 <= a <= 2^30 - 1` (`slot_ub[a] >= 0`). If a target pass generalizes `div_strategy` without checking the exact `a_ub` upper-bound proof, negative dividends or values `>= 2^31` silently produce wrong quotients. **Mitigation**: keep `DivPlan` construction inside `divmagic.ultra` keyed on `(td.div_strategy, a_ub, is_nonneg, d)` with fail-closed fallback to `RAW_DIV`.
2. **Loop-idiom edge semantics (`arm64:11764`, `x86_64:10890`, `wasm:8600`)**: A byte fill/scan loop must preserve (a) unchanged `j` when `j >= e`, (b) final `j == e` when `j < e` even if `arr == 0`, (c) unsigned `0..255` comparison semantics vs negative/`>= 255` thresholds, and (d) on Wasm32, non-wrapping 32-bit address arithmetic (`p + len <= 2^32`, guarded at `wasm:9068-9098`). Extracting the matcher into a shared pass MUST validate all of these preconditions once and reject non-canonical shapes fail-closed.
3. **ABI register clobbers (`win_arm64:5`, `arm64:9938-9943,10737`)**: On Windows ARM64, `x18` is the TEB pointer and `x16` is clobbered by IAT stubs. Moving register pools to `TargetDesc.reserved_reg_mask` must enforce `bit 18` unconditionally on all ARM64 targets and keep `ultra_arm64_verify_regalloc` checking `td.reserved_reg_mask` so no profile can accidentally allocate `x18` or a live `x16` across an IAT call.
4. **Constant-time (`--ct-audit`) interaction (`lib/compiler/verify.ultra:724`)**: A target-specific pass that inserts a value-dependent branch (e.g., loop versioning fast/slow guard, Wasm fast-byte guard, or early-exit threshold scan) on a secret-tainted input could violate constant-time guarantees if run on CT functions. **Mitigation**: `ultra_ct_audit` runs on IR, AND Tier 2 branching transforms (`loop_versioning`, `loop_idiom_vec`, `cold_outline`) must check a function's `ct_sensitive` / secret-input marker (or never insert secret-dependent branches).
5. **Stack-budget verifier arch mismatch (`lib/cli/native.ultra:648`, `verify.ultra:209`)**: Today `s_arch` is an ad-hoc `if` that treats RV64/Wasm as ARM64. Driving `ultra_stack_verify` from `TargetDesc.arch` eliminates silent wrong-architecture frame budgets.

### 4.2 Per-Target Golden Tests Requiring a Target/Profile Dimension

The following existing tests assert emitted instruction bytes, opcode counts, or IR rewrite counts and will require a `TargetDesc` / profile parameter (or explicit target-matrix assertions) as passes move behind `TargetDesc`:

| Test File | Lines | What it asserts today | Target dimension needed |
|---|---|---|---|
| `tests/compiler/divmagic_test.ultra` | `344-380` | Zero `sdiv`/`idiv` and `>= 8` `mulh`/`mulhi` on ARM64 & x86-64; dynamic divisor still emits `sdiv`/`idiv`. | Add Wasm (`NARROW_32_AND_JIT_DIV`: `i64.mul` for bounded, `i64.div_s` for unbounded) & RV64 (`NONE` vs `FULL_MULHI64`). |
| `tests/compiler/x64_loop_spill_test.ultra` | `84-110,247-350` | Zero `[rbp - disp8]` spills and zero `shl r, 3` inside hot loops on `linux-x86_64`. | Gate on `td.enable_loop_reg_promo` & `td.has_scaled_sib`; extend to `macos-x86_64` / `windows-x86_64`. |
| `tests/compiler/short_circuit_cond_test.ultra` | `191-235` | IR opcode counts (`OP_JZ=8, OP_JMP=0, OP_NOT=0`) + x86-64 ELF emission. | Tier 1 IR check stays target-independent; native check can cover ARM64 + x86-64. |
| `tests/compiler/wasm_fast_byte_loop_test.ultra` | `66-103` | Exact Wasm `i32.load8_u` offsets `0..3` (`0x2D 0x00 0x00..03`) and `i32.store` (`0x36`). | Gate on `td.enable_wasm_fast_byte` (`wasm` + `wasi`). |
| `tests/compiler/wasm_ifconv_test.ultra` | `66-117` | Wasm `select` (`0x1B`), `i64.extend_i32_u` (`0xAD`), zero `br_if` (`0x0D`). | Gate on `td.arch == WASM32 && td.enable_ifconv`. |
| `tests/compiler/wasm_loop_hoist_test.ultra` | `66-116` | Exact Wasm `loop` (`0x03 0x40`) & `call` (`0x10 0x00`) counts. | Gate on `td.enable_wasm_guard_hoist` & `td.wasm_const_inl_budget`. |
| `tests/compiler/wasm_simd_loop_idiom_test.ultra` | `95-165` | Presence of `0xFD` Wasm SIMD prefix in emitted `.wasm`. | Parameterize by profile: `WASM_SIMD128` asserts `0xFD` present; `WASM_MVP` asserts `0xFD` absent! |
| `tests/compiler/wasm_i32_abi_test.ultra` | `88-155` | Exported Wasm func signature bytes `0x7F` (`i32`). | Gate on `td.honor_i32_abi`. |
| `tests/compiler/range_analysis_test.ultra` | `349-500` | Exact `stats[0..3]` (BCE, pow2, mod-id, versioning counts). | Parameterize by `td.enable_range_opt` / `td.enable_loop_versioning`. |
| `tests/compiler/verify_passes_test.ultra` | `25-184` | `ultra_x64_verify_regalloc` & `ultra_arm64_verify_regalloc` reject broken plans. | Parameterize reserved-register checks by `td.reserved_reg_mask`. |
| `tests/compiler/null_guard_and_loop_opt_test.ultra` | `153-365` | Semantic correctness of null guards, RMW, `mem_set`, fill/scan idioms (currently runtime-only). | Add emitted-shape checks for NEON (`stp q`/`umaxv`) & SSE2 (`movdqu`/`pmaxub`) gated on `td.enable_loop_idiom_vec`. |
| `lib/compiler/win_arm64.ultra` (`1481-1603`) & `macos_x86_64.ultra` (`1663-1769`) | Inline tests | Zero Unix `svc` + `>= 15` `blr x16` IAT calls on Win ARM64; Mach-O headers + Rosetta + `codesign -v` on macOS x86-64. | Keep as target-ABI golden tests driven by `TargetDesc(7)` and `TargetDesc(1)`. |

### 4.3 Interaction with `--target all` and `--target macos-universal`

Look closely at `lib/cli/native.ultra:378,462-480` and `lib/compiler/targets.ultra:50-55`:
- `ultra_compile u merged` runs **once** to populate `u:UltraEnv`.
- `native_cli_build` then loops `for id in 0..10` calling `native_target_emit u id` on the **same `u`**, and `id == 2` (`macos-universal`) emits both `macos-arm64` (`0`) and `macos-x86_64` (`1`) from the **same `u`**.
- Today, `ultra_opt_range_env_live` (`lib/compiler/range.ultra:2255-2273`) **mutates `u.code` in place** and records `u.range_done_fns[f] = 1` so subsequent targets skip re-running it.

**The hazard**: This only works today because `ultra_opt_range_env_live` performs the exact same IR mutation for every target! The moment any Tier 2 pass mutates `u.code` conditionally on `TargetDesc` (for example, turning off loop versioning on `wasm` to save code size, or lowering a target-specific idiom into `u.code`), target `id = 0` would mutate `u.code` and silently alter (or poison) targets `id = 1..9` during `--target all` and `macos-universal`!

**Required architectural rule**:
- Every Tier 2 pass MUST either:
  1. Be **read-only on `u.code`**, producing side-table plans (`NonNullPlan`, `DivPlan`, `LoopIdiomPlan`, `RegAllocPlan`) discarded after emission (preferred for all analyses and idiom matchers — zero copy cost!), OR
  2. If it rewrites IR differently per target, operate on a **per-target cloned `code`/`fn_pc`/`fn_end_pc`/`fn_locals` view** (only cloned when `td` requests a target-divergent IR rewrite; `ultra_opt_range_env_live` remains shared when `enable_range_opt && enable_loop_versioning` match).
- Add a regression test in `tests/compiler/` asserting that `native_target_emit u id` produces **bit-identical output** whether run standalone on a fresh `u` or as part of `--target all` / `macos-universal`.

### 4.4 Interaction with the `S2 == S3` Bootstrap Fixpoint

Under `RFD0021` (`tools/ultraboot/`), `S1` (built by `S0`) builds `S2`, and `S2` builds `S3`, asserting `cmp S2 S3` byte-equality.
- Today, `ultrac` selects its default target strictly via `native_image_target` (`lib/cli/host.ultra:11`, embedded as a constant integer `0`, `3`, or `4` at compile time — zero `uname`/`sysctl`/`cpuid`).
- **Bootstrap determinism rule**: `target_desc_default(target_id)` MUST be a **pure function of `target_id`** (returning a fixed shipping profile: `0 -> APPLE_ARM64`, `3 -> GENERIC_ARM64`, `4 -> GENERIC_X86_64`, etc.). No pass, cost model, or profile selection may ever read host CPU features, wall clock, thread count, or environment variables (except explicit diagnostic flags like `ULTRA_VERIFY_OPT` that must not alter emitted bytes).
- Note one subtle fixpoint property: when `S0` (the pinned historical seed) builds `S1`, `S1` contains the new `TargetDesc` code. `S1` then uses `TargetDesc(host_id)` to build `S2`, and `S2` uses the exact same `TargetDesc(host_id)` to build `S3`. As long as `target_desc_default(host_id)` is pure and deterministic, `S2 == S3` holds regardless of which passes are enabled in `TargetDesc`.
- **Optional `--profile` flag** (e.g. `--profile apple-arm64` vs `--profile generic-arm64` vs `--profile wasm-mvp`): only ever overrides the default when explicitly passed on the CLI; `ultraboot` invokes `ultrac build --native` with no `--profile` override, keeping the canonical release artifact reproducible on any machine of that host target.

---

## 5. Sequencing

### Slice 1 (Smallest Proof-of-Concept — Zero Behavioral Change on Existing Targets)

1. **Add `lib/compiler/target_desc.ultra`** with `struct TargetDesc`, `target_desc_for(target_id, profile_id)`, and `target_desc_format_pipeline(td: TargetDesc, out: bytes)`.
2. **Wire `--print-pipeline`** in `lib/cli/native.ultra` (and replace `s_arch` at `lib/cli/native.ultra:648` with `td.arch`).
3. **Replace the OS-flag hacks** (`nx.is_windows = 1` in `macos_x86_64.ultra:1338,1543` and `na.target_os = 1` / `image_target = -1` in `win_arm64.ultra:1139-1140`) with `td.os_abi`, `td.exit_via_rt_call`, `td.heap_unmap_nr`, and `td.image_target_id`.
4. **Move DivMagic policy + Loop-Idiom vectorization policy behind `TargetDesc`**:
   - Gate `arm64.ultra:13125`, `x86_64.ultra:12061`, `wasm.ultra:5951` on `td.div_strategy` and `td.bounded_mod_max_k` (sharing a single `divmagic_select_plan(td, op, d, a_ub, a_nn)` helper in `lib/compiler/divmagic.ultra`).
   - Gate `arm64.ultra:11764`, `x86_64.ultra:10890`, and `wasm.ultra:8600` on `td.enable_loop_idiom_vec` / `td.enable_wasm_fast_byte`.
5. **Prove invariants**: S2 == S3 byte-identical, all existing tests green, plus a new `tests/compiler/target_pipeline_test.ultra` verifying:
   - `TargetDesc` field invariants for all 10 targets,
   - `--print-pipeline` determinism,
   - Standalone vs `--target all` / `macos-universal` byte-identity for every target `0..9`.

### Slice 2 (Deduplication & Real Cross-Target Leverage)

1. **Extract shared Tier 2 read-only analyses** out of `arm64.ultra` and `x86_64.ultra` into `lib/compiler/`:
   - Deduplicate `__na_analyze_nonnull_ext` (`arm64:9084`) and `__nx_analyze_nonnull_ext` (`x86_64:8158`) into one shared `ultra_analyze_nonnull_ext` pass (and turn it on for `riscv64`!).
   - Deduplicate the Idiom 3A/3B loop matcher (`arm64:11764` + `x86_64:10890`) into a shared `ultra_plan_loop_idioms` pass producing read-only header tags.
   - Deduplicate `has_mod_or_buf` + `is_nonneg` + `is_nonzero` (`arm64:11162` + `x86_64:10172`).
2. **Unlock target-specific profiles that matter immediately**:
   - `wasm-mvp` profile (`has_simd = 0`, `vec_bytes = 0`) emitting scalar `mem_find_u8`/`mem_count_u8` with zero `0xFD` bytes for strict MVP runtimes.
   - Enable `div_strategy = FULL_MULHI64` on `linux-riscv64` (`rv64_mulh`/`rv64_mulhu`) using the exact same `divmagic_select_plan` helper.

### Slice 3 (Completed: Deduplication Complete & RISC-V `nonnull_ext`)

1. **Remaining Tier 2 analysis deduplication (`lib/compiler/target_passes.ultra`)**:
   - Extracted `target_pass_resolve_jmp`, `target_pass_analyze_short_circuit`, `target_pass_compute_live_intervals` (`[iv_lo, iv_hi]`, `slot_dom`, `crosses_call`), `target_pass_analyze_nonneg_nonzero`, and `is_nonnull` seeding into `target_passes.ultra` / `TargetPlan`, removing ~600 duplicated lines across `arm64.ultra` and `x86_64.ultra` with zero codegen delta across all 10 targets.
2. **RISC-V `nonnull_ext` null-guard elision (`lib/compiler/riscv64.ultra`, `lib/compiler/target_desc.ultra`)**:
   - Enabled `td.enable_nonnull_ext = 1` on `linux-riscv64` (`id=5`) while keeping `enable_loop_idiom_vec = 0` (no RVV).
   - Wired shared `target_pass_compute_live_intervals` (`slot_dom`), `target_plan_build` (`is_nonnull`, `insn_nonnull`, `bb_guard_nn`, `slot_ub`), and `nn_gen` tracking into `_rv_emit_fn` and `_rv_emit_builtin`, eliding redundant `beq r, x0` null checks across `ARR_GET`/`ARR_SET`/`FIELD_GET`/`FIELD_SET` and inline pointer/handle builtins while preserving null guards for nullable parameters and partially-initialized/escaping pointer arrays.
3. **`range.ultra` side-table evaluation**:
   - Audited all 4,288 lines and all 7 callers of `lib/compiler/range.ultra`. Every range rewrite (constant folding, BCE `204..207`, loop versioning `208..211`, frozen-load hoisting, LICM, CSE, worker split) is 100% target-agnostic and guarded by `u.range_done_fns`, preserving standalone == `--target all` byte-identity across all 10 targets. Because zero target-divergent range rewrites exist today, `range.ultra` remains a single-run Tier 1.5 IR pass rather than adding side-table indirection with no concrete need.

### Defer (Explicitly Out of Scope for Now)

- **A new unified MIR / LIR**: Ultra's flat 4-word IR + read-only side-table plans (`UltraRangeResult`, `NonNullPlan`, `DivPlan`) already achieves C `-O3` parity on ARM64 and x86-64 with ~1-second self-hosted builds. Introducing a second IR would double maintenance cost without clear payoff.
- **Host CPU auto-detection (`-mcpu=native` / AVX2 / SVE / RVV)**: Breaks reproducible builds and risks `S2 != S3` across heterogeneous builders; only ever add explicit opt-in named profiles (`x86-64-v3`, `apple-arm64`, etc.) when benchmarks justify the encoder footprint.
- **Target-specific IR mutation in Tier 2** (e.g., per-target inlining budgets or target-conditional loop versioning): Defer until a concrete benchmark demonstrates a size/speed tradeoff that cannot be solved via read-only plans or backend emission knobs, and only introduce it alongside an isolated per-target IR snapshot helper so `--target all` stays airtight.
