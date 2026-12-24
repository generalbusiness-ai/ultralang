# RFD 0031: Dependency-Free Metal and CUDA GPU Backends

- **Status:** Draft
- **Authors:** UltraLang Team
- **Date:** 2026-12-24
- **Extends / Updates:** RFD0001 (supersedes deferred Vertical Slice 4 GPU sketch), RFD0008 (cross-compilation), RFD0026 (`TargetDesc` & per-target pipelines), RFD0028 (`struct C` layout control)
- **Baseline Commit:** `2779060` (`origin/main`)

---

## 1. Motivation & Honest Baseline

UltraLang compiles one shared flat 4-word IR (`u:UltraEnv`) to 10 zero-`cc` CPU/Wasm targets (`macos-arm64`, `macos-x86_64`, `macos-universal`, `linux-arm64`, `linux-x86_64`, `linux-riscv64`, `windows-x86_64`, `windows-arm64`, `wasm`, `wasi`) plus a library-only POSIX host C99 emitter (`lib/compiler/c99.ultra`).

An audit of the repository and git history at `2e7b9aa` confirmed:
- **UltraLang has never had a GPU backend.** Every SIMD path in the tree (`NEON`, `SSE2`, `Wasm v128`) is CPU SIMD, and all browser demos (`sites/ultra.leostera.dev/`) run CPU Wasm and blit to Canvas 2D.
- **Existing `c99.ultra` output is not GPU-runnable:**
  1. `lib/compiler/c99.ultra:8-10` unconditionally prepends ~46.8 KiB of POSIX host runtime (`<stdio.h>`, `<stdlib.h>`, `<unistd.h>`, `<signal.h>`, `<setjmp.h>`, `calloc`/`malloc`, function pointers), which fails GPU compilers immediately (`error: pointers to functions are not allowed` in OpenCL C).
  2. `c99.ultra` lowers flat IR bytecode using `L_<pc>:` labels and `goto L_<target>;`. Compiling an extracted pure `i64` kernel function via macOS `Metal.framework` fails immediately with `error: labeled statements are not supported in Metal` — both Metal Shading Language (MSL) and WebGPU WGSL forbid `goto` and labels, requiring structured control flow.
  3. UltraLang currently has `f64` (`double`) only; Apple Metal GPUs forbid `double` (`f32` is required).

At the same time, UltraLang's pure-source, zero-toolchain architecture makes **first-class, zero-build-dependency GPU backends** unusually clean: both Apple Metal and NVIDIA CUDA ship runtime compilers directly inside the OS framework / GPU driver (`Metal.framework`'s `newLibraryWithSource:` for MSL text; `libcuda`'s `cuModuleLoadData` for PTX text). UltraLang can emit MSL and PTX text directly from `u:UltraEnv` with **zero external build tools**.

---

## 2. Goals & Constraints

### Hard Constraints
1. **Zero external build-time toolchain dependencies:**
   - No `xcrun metal` / `metallib` / Xcode `MetalToolchain` component.
   - No `nvcc`, no `ptxas` required at build time, no CUDA toolkit or C/C++ headers.
   - No `clang`, `gcc`, `swiftc`, Objective-C compiler, or LLVM build step.
   - Preserves `tools/ultraboot/ci/check-source.sh` (zero `.c`/`.h`/`.rs`/`.py` tracked files) and bit-exact `S2 == S3` self-hosting determinism.
2. **Runtime dependency is strictly the OS framework or GPU driver:**
   - **Metal (macOS):** Emit MSL text at compile time; at runtime, dynamically resolve `Metal.framework` and `libobjc.A.dylib` via `dlopen`/`dlsym` and compile MSL in-process via `-[MTLDevice newLibraryWithSource:options:error:]`.
   - **CUDA (Linux / Windows):** Emit PTX text at compile time; at runtime, dynamically load `libcuda.so.1` (Linux) or `nvcuda.dll` (Windows) via `dlopen`/`dlsym` (`LoadLibraryA`/`GetProcAddress`) and load PTX via the CUDA Driver API (`cuModuleLoadDataEx` + `cuLaunchKernel`).
3. **Zero cost for non-GPU programs:**
   - Programs that do not declare GPU kernels or import `std/gpu` pay **0 bytes** of binary size, **0 KiB** of RSS, **0 tokens**, and keep `extern=0` (keeping `bench/index/empty.ultra` at `776 B` static ELF and `bench/index/suite.ultra` untouched).

---

## 3. Language Surface

### 3.1 Kernel & Device Function Declarations (Slice 1)

GPU entry points reuse UltraLang's existing `fn` + `effects(...)` grammar with a single leading `kernel` modifier:

```ultra
// GPU compute kernel: executes once per thread in the launch grid.
kernel fn saxpy (a: f32, x: f32[], y: f32[], out: f32[], n: i64) effects(read, write)
  i = gpu_global_id_x
  if i < n
    out[i] = a * x[i] + y[i]
  end
end

// Device-callable pure helper (also callable on CPU when effects(pure)).
fn clamp_f32 (v: f32, lo: f32, hi: f32) -> f32 effects(pure)
  if v < lo; return lo; end
  if v > hi; return hi; end
  return v
end
```

- A `kernel fn` always returns `void` (no `-> ret` clause; any `return` is bare `return`).
- A `kernel fn` may call `effects(pure)` helper functions defined in the same compilation unit (lowered as device helper functions in MSL/PTX, or inlined by Tier 1 IR inlining).
- Effect contract: `kernel fn` permits only `pure`, `read`, and `write` (and `trap` for checked integer div/mod); `alloc`, `io`, `state`, and custom host effects are rejected fail-closed at compile time.

### 3.2 Grid & Thread Intrinsics (Slices 1 & 3a)

Pure `i64`-returning built-ins valid only inside `kernel fn` (rejected on CPU targets fail-closed). All five axes are supported in 1D (`_x`), 2D (`_y`), and 3D (`_z`):

| Intrinsic (`a` ∈ `{x, y, z}`) | Meaning | Metal MSL | CUDA PTX | WebGPU WGSL |
|---|---|---|---|---|
| `gpu_global_id_a` | Global thread index | `_gid.a` (`[[thread_position_in_grid]]`, `uint` for 1D, `uint3` for 2D/3D) | `mad.lo.u32` (`%ctaid.a * %ntid.a + %tid.a`) | `_gid.a` (`@builtin(global_invocation_id)`) |
| `gpu_tid_a` | Thread index within block/workgroup | `_tid.a` (`[[thread_position_in_threadgroup]]`) | `%tid.a` | `_lid.a` (`@builtin(local_invocation_id)`) |
| `gpu_gid_a` | Block / workgroup index in grid | `_bid.a` (`[[threadgroup_position_in_grid]]`) | `%ctaid.a` | `_wid.a` (`@builtin(workgroup_id)`) |
| `gpu_gsize_a` | Threads per block / workgroup | `_bsz.a` (`[[threads_per_threadgroup]]`) | `%ntid.a` | `_uk_wg_size_x` (`64i`) for 1D; `8i`/`8i`/`1i` for 2D; `4i` for 3D |
| `gpu_grid_a` | Number of blocks / workgroups in grid | `_grd.a` (`[[threadgroups_per_grid]]`) | `%nctaid.a` | `_nwg.a` (`@builtin(num_workgroups)`) |

### 3.2.1 GPU Math Intrinsics (Slice 3a)

Inside `kernel fn`, standard math intrinsics (bare names or `gpu_*`-prefixed aliases, e.g., `rsqrt(x)` / `gpu_rsqrt(x)`) lower directly to native GPU instructions on `f32` (and native `f64` subset on PTX):

| Intrinsic | Arity | Metal MSL (`f32`) | WebGPU WGSL (`f32`) | CUDA PTX (`f32` / `f64`) |
|---|---|---|---|---|
| `sqrt` | 1 | `metal::precise::sqrt` | `sqrt` | `sqrt.rn.f32` / `sqrt.rn.f64` |
| `rsqrt` | 1 | `metal::precise::rsqrt` | `inverseSqrt` | `rsqrt.approx.f32` / `1.0 / sqrt.rn.f64` |
| `floor`, `ceil` | 1 | `metal::floor`, `metal::ceil` | `floor`, `ceil` | `cvt.rmi.*`, `cvt.rpi.*` (`f32` & `f64`) |
| `abs`, `min`, `max` | 1 / 2 | `metal::abs`, `metal::min`, `metal::max` | `abs`, `min`, `max` | `abs.*`, `min.*`, `max.*` (`f32` & `f64`) |
| `fma` / `mad`, `clamp` | 3 | `metal::fma`, `metal::clamp` | `fma`, `clamp` | `fma.rn.*`, `max+min` (`f32` & `f64`) |
| `sin`, `cos`, `tan`, `exp`, `log`, `pow`, `tanh`, `atan2` | 1 / 2 | `metal::precise::*` | WGSL built-in `*` | `f32` SFU `.approx` / branchless minimax `atan2`; `f64` rejected fail-closed |

- Non-float arguments, mixed `f32`/`f64` arguments, wrong arity, or `gpu_*` calls outside `kernel fn` fail closed at compile time.
- `f64` math is rejected fail-closed on Metal and WGSL (no hardware `double`), and `f64` transcendentals are rejected fail-closed on PTX (no native PTX ISA instruction).
- **Accuracy & edge-case contract (audited in `docs/gpu-v0.88.0.md`):**
  - `floor`, `ceil`, `abs`, `min`, `max`, `fma`, `clamp`, and `sqrt` are 0–1 ULP across all backends (`fma` is true hardware single-rounded fused multiply-add, verified via catastrophic cancellation).
  - Metal (`metal::precise::*`) achieves ≤ 2 ULP on all trig/log/tanh/atan2 ops (0–1 ULP for large trig up to `|x| = 10,000`).
  - WGSL clamps `tanh` input to `[-20, 20]` with an integer-bit `NaN` guard so `tanh(x)` never overflows to `NaN` on Apple Metal/Naga fast-math for `x > 44.36` while preserving `tanh(NaN) == NaN`.
  - PTX uses 3-part `π/2` Cody-Waite FMA range reduction for `sin`/`cos`/`tan` (`≤ 1–2 ULP` out to `|x| ≤ 10^6`, degrading past `|x| > 1.32 × 10^7` where `f32` integer `k` loses exactness), a small-`|x|` Taylor + clamped `ex2` + `setp.neu` `NaN` guard for `tanh` (`≤ 3–4 ULP`, `NaN → NaN`, `±Inf → ±1`), a branchless degree-17 Remez minimax `atan2` with bit-level IEEE-754 `±0`/`±Inf`/`NaN` handling (`≤ 1–2 ULP` across all 4 quadrants), and `ex2(lg2(x)·y)` for `pow` (`x > 0` domain).

### 3.3 Allowed vs. Forbidden Inside GPU Kernels (Fail-Closed)

| Category | Allowed (Slice 1) | Forbidden (Compile-Time Error) |
|---|---|---|
| **Scalar types** | `i32`, `u32`, `i64`, `u64`, `f32`, `u8`, `i8`, `u16`, `i16`; `f64` on **PTX only** | `f64` on **Metal** (Apple GPUs have no hardware `double`); `bytes`, `vec`, `map`, `str` handles |
| **Buffer parameters** | Flat typed slices/arrays `T[]` (`f32[]`, `i32[]`, `i64[]`, `u8[]`, etc.) and `struct C` buffers (Slice 3) | Nested pointers, heap handles, payload `enum`s, dynamic resizing |
| **Control flow** | `if`/`elif`/`else`, `while`, `for`, `match` (scalar), `break`, `continue`, bare `return`, direct calls to `effects(pure)` helpers | Recursion, indirect calls / function pointers, `fiber`/`yield`, `defer` with host calls |
| **Memory & Effects** | Indexed reads/writes on buffer params (`out[i] = ...`), local scalar registers | `alloc` (`bytes_new`, `vec_new`, `map_new`, `array` heap fallback), `io`, `state`, syscalls, `extern` |
| **Sync / Shared mem** | *(Slice 3)* | Slice 1 rejects shared memory, barriers, device atomics, textures, and warp/simdgroup ops |

### 3.4 Host Buffer & Launch API (`std/gpu`)

Buffers cross the host/device boundary explicitly so semantics are identical across Apple Silicon unified memory and discrete NVIDIA GPUs:

```ultra
use std/gpu

fn main () -> i64 effects(read, write, alloc, io)
  dev = gpu_default_device                  // Metal on macOS, CUDA on Linux/Windows; 0 if unavailable
  if dev == 0; io_write 2 "no GPU\n"; return 1; end

  n = 1024
  hx = array f32 n; hy = array f32 n; hout = array f32 n
  // ... initialize hx, hy ...

  bx = gpu_buf_new dev (n * 4)              // linear handle (must be freed via gpu_buf_free)
  by = gpu_buf_new dev (n * 4)
  bo = gpu_buf_new dev (n * 4)
  gpu_copy_h2d bx hx (n * 4)
  gpu_copy_h2d by hy (n * 4)

  // Launch 1D grid: 4 blocks x 256 threads
  rc = gpu_launch_1d dev (gpu_kernel saxpy) 4 256 2.5 bx by bo n
  gpu_sync dev
  gpu_copy_d2h hout bo (n * 4)

  gpu_buf_free bo; gpu_buf_free by; gpu_buf_free bx
  gpu_device_free dev
  return rc
end
```

- **Linearity:** `GpuBuf` and `GpuDevice` are `struct(linear)` handles (RFD0028/RFD0020) so forgotten device allocations fail at compile time.
- **Unified-memory fast path:** On Apple Silicon (`MTLResourceStorageModeShared`), `gpu_copy_h2d`/`gpu_copy_d2h` are plain `memcpy` into shared `MTLBuffer.contents` (zero PCIe DMA); on CUDA, they invoke `cuMemcpyHtoD`/`cuMemcpyDtoH`. Slice 4 may add an opt-in zero-copy mapped-buffer API where both host and device support it.
- **Kernel compilation caching:** `gpu_kernel <name>` embeds the compiler-emitted MSL or PTX text as a read-only static byte blob in the host binary; the first launch compiles & caches the `MTLComputePipelineState` / `CUfunction` per device, surfacing any runtime driver/MSL compile diagnostic cleanly to `gpu_last_error`.

---

## 4. Prerequisites

### 4.1 `f32` Scalar & Buffer Type (Landing in Parallel)
- **Why mandatory:** Metal Shading Language rejects `double` (`f64`) outright, and FP32 is the primary throughput type on both Apple Silicon and NVIDIA GPUs.
- **Required surface:** `f32` scalar type (IEEE-754 binary32), `array f32 n`, `f32[]` params, arithmetic (`+`, `-`, `*`, `/`, unary `-`), comparisons, `f32_from_i64` / `i64_from_f32` / `f32_from_f64` / `f64_from_f32` / `f32_bits` / `f32_from_bits`, and `sqrt`.
- **Slice 1 fallback:** Pure `i32`/`i64` kernels can be exercised immediately while `f32` lands; Slice 1 completion requires `f32` `saxpy` end-to-end.

### 4.2 Minimal Host FFI / Dynamic Symbol Loading (`dlopen` / `dlsym`)
- **Ground truth on `origin/main` (`2779060`):** `lib/compiler/ir.ultra:16429-16433` currently rejects `extern` declarations fail-closed (`"legacy extern or table declarations cannot be compiled"`). No `dlopen`/`dlsym` intrinsic or `extern fn` lowering exists yet in the self-hosted backends.
- **Minimal mechanism this RFD assumes:**
  - Either a small, quarantined **`extern fn` / dynamic library loader** (`dl_open(path) -> handle`, `dl_sym(handle, name) -> fn_ptr`, `dl_callN(fn_ptr, ...)` or typed `extern "lib" fn sym(...) -> ret effects(io)`), implemented strictly for **opt-in** callers.
  - **macOS Mach-O (`lib/binfmt/macho.ultra:791-967`):** Already emits `LC_LOAD_DYLIB /usr/lib/libSystem.B.dylib` and chained-fixup GOT entries (currently `_pthread_create` + `_pthread_join`). Adding opt-in GOT entries for `_dlopen` and `_dlsym` requires **zero new `LC_LOAD_DYLIB` entries** — at runtime, `std/gpu/metal` calls `dlopen("/System/Library/Frameworks/Metal.framework/Metal", RTLD_LAZY)` and `dlopen("/usr/lib/libobjc.A.dylib", RTLD_LAZY)` to bind `MTLCreateSystemDefaultDevice`, `objc_getClass`, `sel_registerName`, and `objc_msgSend`.
    - *ABI detail:* `dispatchThreads:threadsPerThreadgroup:` passes two `MTLSize` structs (`{NSUInteger w, h, d}` = 24 bytes each). On `macos-arm64` (AAPCS64), structs `> 16 B` are passed by hidden pointer (indirect reference in registers `x2`/`x3`); on `macos-x86_64` (SysV AMD64), structs `> 16 B` are passed on the stack. The minimal FFI / Metal thunk must handle this explicitly rather than assuming scalar-only registers.
  - **Linux ELF64 (`lib/binfmt/elf.ultra`):** Ordinary UltraLang Linux binaries are **100% static, zero-libc, zero-`PT_INTERP` ELFs** (`bench/index/empty.ultra = 776 B`). Calling `dlopen("libcuda.so.1")` requires glibc's dynamic linker, so `elf.ultra` gains an **opt-in dynamic ELF emission path** (`PT_INTERP /lib64/ld-linux-x86-64.so.2`, `.dynamic`, `.dynsym`, `.dynstr`, `DT_NEEDED libc.so.6`, `.got.plt` entries for `dlopen`/`dlsym`/`dlerror`), activated **only** when the compiled program uses `extern` / `dl_*` / `std/gpu`.
  - **Bench & safety gate invariant:** `bench/index/score.mjs` enforces `extern_decls == 0` on `bench/index/suite.ultra`, and `bench/index/empty.ultra` stays gated at `<= 2,048 B` static ELF. Because dynamic-ELF and `dlopen` GOT emission are strictly opt-in, existing programs and benchmarks pay zero overhead.

---

## 5. Backend Design

### 5.1 Metal Shading Language Backend (`lib/compiler/metal.ultra`)

#### 5.1.1 Structured-CFG Requirement
MSL is a C++14-derived shader language that **forbids `goto` and labeled statements**. UltraLang's IR is a flat 4-word bytecode with arbitrary branch targets (`OP_JMP`, `OP_JZ`, `OP_JNZ`).

Rather than inventing a brand-new decompiler, `metal.ultra` reuses the **4-mode structured CFG strategy already proven in `lib/compiler/wasm.ultra:11331-11990`** (extracted into a shared `lib/compiler/structured_cfg.ultra` helper in Slice 1/2):

| CFG Mode | Condition | Emitted MSL |
|---|---|---|
| **Mode 0 (Linear)** | 1 basic block, 0 branches | Plain sequential statements |
| **Mode 1 (Forward DAG)** | Acyclic forward branches only | Nested `if (cond) { ... } else { ... }` |
| **Mode 1.5 (Single Loop)** | Single natural loop header | Native `while (true) { ... if (!cond) break; ... }` (zero dispatch state — covers most compute kernels) |
| **Mode 2 (General CFG)** | Multiple / nested / irreducible loops | Compact state machine `int __pc = 0; while (true) { switch (__pc) { case 0: ... __pc = k; break; } }` (only `{0} ∪ {backedge targets}` in the `switch`) |

This guarantees **100% valid structured MSL for every legal UltraLang kernel** with zero `goto`s and zero arbitrary CFG failures.

#### 5.1.2 Types, Address Spaces & Entry Signature
- **Type mapping:**
  - `f32` → `float`, `i32` → `int`, `u32` → `uint`, `i64` → `long`, `u64` → `ulong`, `i16` → `short`, `u16` → `ushort`, `i8` → `char`, `u8` → `uchar`, `b1` → `bool`.
  - `f64` → **fail-closed compile error** (`metal target does not support f64; use f32`).
- **Address spaces:**
  - Buffer parameters `T[]` → `device T* pK [[buffer(K)]]` (or `device const T*` when kernel effects omit `write` for that buffer).
  - Scalar parameters are packed into a generated `struct __uk_args_<name>` passed as `constant __uk_args_<name>& _a [[buffer(N_BUFS)]]` (cleanly handles arbitrary scalar counts within Metal's 31-buffer binding limit).
  - Locals → `thread` address space (default).
- **Emitted kernel signature example (`saxpy`):**
  ```metal
  #include <metal_stdlib>
  using namespace metal;

  struct __uk_args_saxpy {
    float a;
    long n;
  };

  kernel void uk_saxpy(
      device float* x [[buffer(0)]],
      device float* y [[buffer(1)]],
      device float* out [[buffer(2)]],
      constant __uk_args_saxpy& _a [[buffer(3)]],
      uint _global_x [[thread_position_in_grid]]) {
    long i = (long)_global_x;
    if (i < _a.n) {
      out[i] = (_a.a * x[i]) + y[i];
    }
  }
  ```
- **Bounds discipline:** Slice 1 kernels lower buffer indexing directly (`out[i]`, matching Metal/CUDA performance expectations); optional checked bounds (`--verify-gpu-bounds`) can be added in Slice 3 via passed buffer lengths.
- **Runtime error surfacing:** `newLibraryWithSource:options:error:` returns a non-nil `NSError*` on any MSL compile failure; the runtime reads `[[err localizedDescription] UTF8String]` into `gpu_last_error` and returns a non-zero error code cleanly (never traps silently).
- **Apple Silicon + Intel Mac support:** Works on both `macos-arm64` (Metal 3/4, Apple M1–M4) and `macos-x86_64` (Intel Macs with Metal 2+). Notice Apple Silicon supports `int64_t`/`long` natively in MSL 2.3+.

---

### 5.2 CUDA PTX Backend (`lib/compiler/ptx.ultra`)

#### 5.2.1 PTX ISA Version & Target Policy
PTX is NVIDIA's forward-compatible virtual ISA JIT-compiled by the NVIDIA driver (`libcuda`). Choosing too high a minimum `.target` needlessly locks out Turing/Ampere GPUs; choosing too old a `.version` drops clean `f32`/`i64` ops.

- **Default (`TD_PROF_DEFAULT`):** **`.version 7.5` / `.target sm_75`** (Turing+ — runs on RTX 20/30/40/50, T4, A10, A100, L4, H100, B200; requires only CUDA driver R495 / 11.5+).
- **Shipping profiles via `TargetDesc` (`--target-profile`):**
  - `ptx-sm75` (default): `.version 7.5`, `.target sm_75`
  - `ptx-sm80`: `.version 8.0`, `.target sm_80` (Ampere+)
  - `ptx-sm90`: `.version 8.4`, `.target sm_90` (Hopper+)
- `.address_size 64` always.

#### 5.2.2 Flat CFG, Virtual Registers, Entry Layout & Memory
Unlike MSL, **PTX natively supports flat labels (`L_<pc>:`) and conditional branches (`@%p bra L_<target>;`)**, so UltraLang's flat 4-word IR lowers directly to PTX with zero CFG structuring overhead!

- **Virtual registers:** PTX provides an unlimited typed SSA-like virtual register file; the NVIDIA driver's `ptxas` JIT performs final hardware register allocation:
  - `.reg .pred %p<N>;` (booleans/conditions)
  - `.reg .b32 %r<N>;` (`i32`/`u32`/`u8`/`u16` & thread IDs)
  - `.reg .b64 %rd<N>;` (`i64`/`u64` & 64-bit global addresses)
  - `.reg .f32 %f<N>;` (`f32`)
  - `.reg .f64 %fd<N>;` (`f64` — **fully supported on PTX**, unlike Metal!)
- **Kernel entry & parameters:**
  ```ptx
  .version 7.5
  .target sm_75
  .address_size 64

  .visible .entry uk_saxpy(
      .param .f32 p_a,
      .param .u64 p_x,
      .param .u64 p_y,
      .param .u64 p_out,
      .param .u64 p_n
  ) {
      .reg .pred %p<4>;
      .reg .b32  %r<6>;
      .reg .b64  %rd<12>;
      .reg .f32  %f<6>;

      mov.u32 %r0, %ctaid.x;
      mov.u32 %r1, %ntid.x;
      mov.u32 %r2, %tid.x;
      mad.lo.u32 %r3, %r0, %r1, %r2;
      cvt.u64.u32 %rd0, %r3;
      ld.param.u64 %rd1, [p_n];
      setp.ge.s64 %p0, %rd0, %rd1;
      @%p0 bra L_exit;

      ld.param.f32 %f0, [p_a];
      ld.param.u64 %rd2, [p_x];
      ld.param.u64 %rd3, [p_y];
      ld.param.u64 %rd4, [p_out];
      shl.b64 %rd5, %rd0, 2;
      add.u64 %rd6, %rd2, %rd5;
      add.u64 %rd7, %rd3, %rd5;
      add.u64 %rd8, %rd4, %rd5;
      ld.global.f32 %f1, [%rd6];
      ld.global.f32 %f2, [%rd7];
      fma.rn.f32 %f3, %f0, %f1, %f2;
      st.global.f32 [%rd8], %f3;
  L_exit:
      ret;
  }
  ```
- **Driver loading (`std/gpu/cuda`):** Loads `libcuda.so.1` via `dlopen`, resolves `cuInit`, `cuDeviceGet`, `cuCtxCreate_v2`, `cuModuleLoadDataEx` (capturing `CU_JIT_ERROR_LOG_BUFFER` on failure), `cuModuleGetFunction`, `cuMemAlloc_v2`, `cuMemcpyHtoD_v2`, `cuMemcpyDtoH_v2`, `cuMemFree_v2`, `cuLaunchKernel`, and `cuCtxSynchronize`.

#### 5.2.3 Validating PTX Without NVIDIA Hardware
Because standard developer Macs and GitHub Actions Linux runners have no NVIDIA GPUs, PTX correctness uses a **three-layer validation story**:
1. **In-compiler deterministic PTX verifier (`lib/compiler/ptx_verify.ultra`, always runs in CI):** Parses the emitted PTX text and verifies `.version`/`.target`/`.address_size`, balanced `.entry` blocks, every referenced `%reg` is within declared `.reg` bounds and matches the instruction's operand type/width, every `bra L_k` target label exists, `.param` references match declared parameters, and only pinned-subset opcodes are emitted.
2. **Pinned-subset PTX CPU reference interpreter (`tests/compiler/ptx_test.ultra`, always runs in CI):** Executes the pinned PTX instruction subset (`mov`, `ld.param`, `ld.global`, `st.global`, `add`/`sub`/`mul`/`mad`/`div`/`rem`/`shl`/`shr`/`and`/`or`/`xor`, `fma.rn.f32`, `setp`, `@%p bra`, `cvt`, `ret`) across a simulated 1D grid (`grid_x × block_x` threads) in pure UltraLang and asserts bit-exact outputs against CPU execution!
3. **Optional `ptxas` hardware oracle (developer/GPU machines):** When `ptxas` is present in `PATH`, an opt-in test script compiles emitted `.ptx` with `ptxas --gpu-name sm_75` to verify NVIDIA's official assembler accepts the exact output.

---

## 6. Compiler Pipeline, CLI, Bootstrap & CI Integration

### 6.1 `TargetDesc` & `--print-pipeline` (RFD0026)
Extend `lib/compiler/target_desc.ultra` cleanly without disturbing existing target IDs `0..9` or `-1` (`c99`):
- New architecture IDs: `TD_ARCH_METAL_MSL = 6`, `TD_ARCH_CUDA_PTX = 7`, `TD_ARCH_WEBGPU_WGSL = 8`.
- New OS/ABI IDs: `TD_OS_METAL = 6`, `TD_OS_CUDA = 7`, `TD_OS_WEBGPU = 8`.
- New format IDs: `TD_FMT_MSL = 6`, `TD_FMT_PTX = 7`, `TD_FMT_WGSL = 8`.
- New target IDs in `lib/compiler/targets.ultra`: `11 = metal` (`.metal`), `12 = ptx` (`.ptx`), `13 = wgsl` (`.wgsl`).
- New `TargetDesc` capability fields: `is_gpu` (`0`/`1`), `has_f64` (`0` for Metal & WGSL, `1` for PTX & CPUs), `requires_structured_cfg` (`1` for Wasm, Metal & WGSL, `0` for PTX/CPUs), `ptx_ver` (`75`/`80`/`84`), `sm_arch` (`75`/`80`/`90`).
- `--print-pipeline --target metal`, `--print-pipeline --target ptx`, and `--print-pipeline --target wgsl` print the exact ordered Tier 1 + GPU Tier 2 passes (kernel legality check → structured CFG [Metal/WGSL] → MSL/PTX/WGSL emit → MSL/PTX/WGSL verifier), covered by `tests/compiler/target_pipeline_test.ultra`.

### 6.1.1 WebGPU WGSL Compute Backend (`--target wgsl`, ID `13`)
`lib/compiler/wgsl.ultra` + `lib/compiler/wgsl_verify.ultra` mirror `metal.ultra` using the same 4-mode zero-goto structured CFG (Mode 0 linear, Mode 1 DAG `if`/`else`, Mode 1.5 single natural loop `loop { ... }`, Mode 2 `switch (_pc)` inside `loop`) and emit deterministic WGSL 1.0 compute shaders:
- **Entry point & workgroup size:** `@compute @workgroup_size(64) fn <name>(...)` for 1D kernels (`const _uk_wg_size_x: i32 = 64i;`), `@workgroup_size(8, 8, 1)` when any `_y` grid intrinsic is used, and `@workgroup_size(4, 4, 4)` when any `_z` grid intrinsic is used (all 64 invocations/workgroup). Grid intrinsics map to `_gid.{x,y,z}` (`@builtin(global_invocation_id)`), `_lid.{x,y,z}` (`@builtin(local_invocation_id)`), `_wid.{x,y,z}` (`@builtin(workgroup_id)`), `_nwg.{x,y,z}` (`@builtin(num_workgroups)`), and constant workgroup extents (`gpu_gsize_*`).
- **Bindings & alignment:** Storage buffers as `@group(0) @binding(k) var<storage, read_write> p<k>: array<T>` (`T` ∈ `i32`, `u32`, `f32`); scalar parameters packed into a 16-byte-aligned `@group(0) @binding(N) var<uniform> _a: _uk_args_<name>` struct (explicit `_pad*: u32` words pad to multiples of 16 bytes; identifiers use single leading `_` per WGSL 1.0 §3.3).
- **Strict 32-bit fail-closed types:** Core WebGPU WGSL has no 64-bit `i64`/`f64`; `wgsl.ultra` rejects `f64`, `i64[]`, `i64` scalar parameters, out-of-range 64-bit integer constants, and sub-32-bit storage buffers (`u8[]`/`u16[]`) fail-closed with clear diagnostics.
- **Verification & example:** `ultra_verify_wgsl` checks `@compute`/`@workgroup_size`, balanced delimiters, zero `goto`/`i64`/`u64`/`f64`/`double`/`__*`, unique `@group`/`@binding`, and declared-before-use `var<storage`/`var<uniform`. `examples/wgsl_compute/` provides a single-source `vec_fma_f32` kernel, checked-in golden `vec_fma.wgsl`, and zero-dependency browser/Deno WebGPU runner (`web/index.html`, `web/run.js`).

### 6.2 CLI Targets vs. Library Emitters vs. `--target all`
- **Both CLI and library surfaces:**
  - CLI: `ultrac build --target metal kernel.ultra -o kernel.metal` and `ultrac build --target ptx kernel.ultra -o kernel.ptx` emit standalone human-inspectable MSL/PTX text (useful for inspection, debugging, and offline verification).
  - Library: `use compiler/metal` (`ultra_emit_metal`) and `use compiler/ptx` (`ultra_emit_ptx`), matching `compiler/c99` (`ultra_emit_c`).
  - Host integration: When compiling a host CPU binary (`macos-arm64`, `linux-x86_64`, etc.) that references `gpu_kernel <name>`, the compiler automatically runs the matching GPU emitter (`metal` on macOS, `ptx` on Linux/Windows) and embeds the emitted text as a static read-only byte slice in the host binary!
- **`--target all` contract unchanged:** `--target all` (ID `10`) continues to emit the **10 CPU/Wasm targets (`0..9`)** only, preserving backwards compatibility with all existing tests, scripts, and release artifacts.

### 6.3 `S2 == S3` Determinism & Regression Gates
- **Deterministic output (`S2 == S3`):** `metal.ultra` and `ptx.ultra` depend solely on `u:UltraEnv` and `TargetDesc` — zero timestamps, zero host GPU probing, deterministic register/label numbering — so `S2` and `S3` emit byte-identical `.metal` and `.ptx` outputs.
- **Bench & token gates:**
  - `bench/index/suite.ultra` (`extern=0`, `96/96` kernels, `empty_elf <= 2,048 B`, `suite_elf <= 48,128 B`, `array_max_rss <= 1,504 KiB`) is completely unaffected because GPU emitters, `dlopen` GOT slots, and dynamic Linux ELF headers are emitted strictly on demand.
  - `evals/token-eval.ts` (`--fail-on-regression 2`) requires updating `evals/token-baseline-*.json` with each landed slice's justified compiler/test additions while keeping `canonical_tasks` at `0.00%`.

### 6.4 CI Testing Strategy (Without Dedicated GPU Runners)
- **Every push on `ubuntu-latest` (Linux x86-64):**
  - Golden MSL emission tests + structured-CFG verifier tests (`tests/compiler/metal_test.ultra`).
  - Golden PTX emission tests + `ultra_verify_ptx` + simulated-grid PTX CPU interpreter tests (`tests/compiler/ptx_test.ultra`).
  - `target_pipeline_test.ultra` coverage for `--target metal` / `--target ptx` / `--target-profile ptx-sm80`.
  - Fail-closed negative tests (`f64` rejected on Metal, `alloc`/`io`/recursion rejected in `kernel fn`).
- **Every push on `macos-latest` (Apple Silicon):**
  - All of the above, **plus** a runtime Metal smoke test: if `MTLCreateSystemDefaultDevice()` returns non-null (as on Apple Silicon dev machines and Metal-enabled macOS runners), compiles and executes `saxpy` on the real GPU and verifies exact output; if headless CI returns `nil` (no paravirtualized GPU), skips execution explicitly with a logged note while still passing emitter/verifier tests.
- **NVIDIA hardware testing:** Opt-in local/self-hosted CUDA smoke test (`tests/gpu/cuda_smoke_test.ultra`) executing `saxpy` via `libcuda.so.1` when a CUDA device is present.

---

## 7. Phased Implementation Plan

### Slice 1 — `f32` + Metal MSL Backend + Live macOS Compute Kernel
- **Prereqs:** `f32` scalar & `array f32` (landing in parallel); minimal macOS `_dlopen`/`_dlsym` GOT support in `lib/binfmt/macho.ultra` + `lib/compiler/arm64.ultra` (plus `MTLSize` struct-arg FFI support for `objc_msgSend`).
- **Compiler:** Parse `kernel fn` + `gpu_*_x` intrinsics + fail-closed kernel legality check in `lib/compiler/ir.ultra`; extract `lib/compiler/structured_cfg.ultra` (shared with `wasm.ultra`); implement `lib/compiler/metal.ultra` (`TD_ARCH_METAL_MSL`, `--target metal`).
- **Runtime & Proof:** Minimal `lib/std/gpu/metal.ultra` loading `Metal.framework` + `libobjc.A.dylib`, compiling emitted MSL via `newLibraryWithSource:`, and executing `saxpy` (`f32`) + integer vector-add live on Apple Silicon macOS with exact numeric verification.

### Slice 2 — CUDA PTX Backend + Verifier + Dynamic-ELF Driver Loader
- **Compiler:** Implement `lib/compiler/ptx.ultra` (`TD_ARCH_CUDA_PTX`, `--target ptx`, `ptx-sm75`/`sm80`/`sm90` profiles) + `lib/compiler/ptx_verify.ultra`.
- **Validation:** Pinned-subset PTX CPU grid interpreter in `tests/compiler/ptx_test.ultra` (runs on every CI host) + optional `ptxas` oracle check.
- **Linux Runtime:** Opt-in dynamic ELF64 emission (`PT_INTERP` + `DT_NEEDED libc.so.6` + `dlopen`/`dlsym` GOT) in `lib/binfmt/elf.ultra` + `lib/compiler/x86_64.ultra`; `lib/std/gpu/cuda.ultra` loading `libcuda.so.1` (`cuModuleLoadDataEx`, `cuLaunchKernel`); live `saxpy` + `daxpy` (`f64`) verification on NVIDIA Linux.

### Slice 3a — 2D/3D Grids + GPU Math Intrinsics + Flagship N-Body Example *(Landed)*
- **2D/3D grid intrinsics** (`gpu_{global_id,tid,gid,gsize,grid}_{y,z}`) across IR, Metal (`uint3` attributes + `metal_launch_2d`/`metal_launch_3d` in `lib/std/gpu/metal.ultra`), CUDA PTX (`%tid`/`%ctaid`/`%ntid`/`%nctaid` `.y/.z` + 2D/3D PTX CPU grid interpreter in `tests/compiler/ptx_test.ultra`), and WebGPU WGSL (`@workgroup_size(8, 8, 1)` / `(4, 4, 4)`).
- **17 GPU math intrinsics** (`sqrt`, `rsqrt`, `floor`, `ceil`, `abs`, `min`, `max`, `fma`/`mad`, `sin`, `cos`, `tan`, `exp`, `log`, `pow`, `tanh`, `clamp`, `atan2`, bare or `gpu_*`-prefixed) across Metal, PTX, and WGSL with fail-closed arity/type/`f64` diagnostics.
- **Flagship example `examples/gpu_nbody/`:** Single-source 2D tiled gravitational N-body simulation (`nbody_tile_force` on a `256x16` 2D grid + `nbody_integrate`), verified live on Apple Metal, Deno WebGPU (`examples/gpu_nbody/nbody.wgsl` + `web/run.js` / `web/index.html`), and the PTX 2D CPU interpreter, alongside cross-backend `tests/compiler/gpu_grid_math_test.ultra`.

### Slice 3b — Shared Memory, Barriers, Atomics & `struct C` Uniforms *(Planned)*
- `struct C` (RFD0028) uniform/storage buffer parameters, workgroup/block shared memory (`shared array f32 N` → MSL `threadgroup`, PTX `.shared`, WGSL `var<workgroup>`), workgroup barrier (`gpu_barrier` → `threadgroup_barrier` / `bar.sync 0` / `workgroupBarrier()`), and device atomics (`atomic_add`/`atomic_cas`).

### Slice 4 — Unified `std/gpu` Ergonomics & Embedded Multi-Target Kernels
- Unified cross-platform `std/gpu` linear `GpuBuf<T>` / `GpuStream` API dispatching transparently to Metal on macOS and CUDA on Linux/Windows.
- Automatic compile-time embedding of MSL/PTX kernel blobs into host binaries (`gpu_kernel <name>`), pipeline caching, async command queues/streams, and optional WebGPU WGSL backend reusing `structured_cfg.ultra`.

---

## 8. Out of Scope / Non-Goals

- **Graphics / rendering pipelines:** Vertex/fragment shaders, rasterization, swapchains, textures/samplers, and raytracing pipelines (compute kernels only).
- **Vendor-specific matrix/warp hardware in Slices 1–2:** CUDA Tensor Cores (`wmma`/`mma`), Apple `simdgroup_matrix`, warp shuffle/ballot intrinsics (deferred past Slice 3).
- **Auto-parallelizing arbitrary CPU loops:** GPU execution is explicit via `kernel fn` and `gpu_launch`, not implicit compiler offloading.
- **Non-Metal/CUDA backends in Slices 1–2:** SPIR-V/Vulkan, ROCm/HIP, OpenCL, and WebGPU WGSL are out of scope for Slices 1–2 (though `structured_cfg.ultra` keeps a future WGSL backend straightforward).
- **Bundling external GPU compilers:** Never shell out to `xcrun metal`, `nvcc`, or `clang` during `ultrac build`.

---

## 9. Open Questions (Owner Sign-Off)

1. **Kernel declaration syntax:** Use `kernel fn name (...) effects(read, write)` (recommended — matches `fn`/`tx`/`fiber` keyword style, zero attribute syntax needed) vs. `@gpu fn name (...)`?
2. **Thread/grid intrinsic naming:** `gpu_global_id_x` / `gpu_tid_x` / `gpu_gid_x` / `gpu_gsize_x` / `gpu_grid_x` (explicit, zero collision with user variables) vs. shorter `thread_id()` / `group_id()` / `group_size()`?
3. **Default PTX target floor:** `.version 7.5` / `.target sm_75` (Turing+, broad hardware support) with `ptx-sm80`/`ptx-sm90` profiles vs. defaulting directly to `.version 8.0` / `.target sm_80` (Ampere+)?
4. **Host FFI boundary for GPU launch:** General `extern "lib" fn ...` language feature (shared with future FFI use cases) vs. compiler-internal runtime builtins (`__dl_open`/`__dl_sym` used only by `std/gpu`) to keep the user-facing language surface `extern`-free?
5. **macOS `MTLSize` struct-by-value call convention:** Support general `struct C` value passing in `extern`/FFI calls, or provide a tiny dedicated Metal dispatch intrinsic in `arm64.ultra` / `macos_x86_64.ultra` for Slice 1?
6. **Kernel buffer bounds checking:** Default to unchecked indexed access inside `kernel fn` (matching MSL/PTX native speed) with opt-in `--verify-gpu-bounds`, or pass buffer lengths implicitly and emit clamped/guarded loads by default?
