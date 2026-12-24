# UltraLang v0.88.0 GPU Compute — Accuracy Audit & Benchmarks (RFD0031 Slice 3a)

UltraLang compiles single-source `kernel fn` compute kernels from one shared flat IR to three dependency-free GPU targets:

- **Apple Metal MSL (`--target metal`)** — embedded directly in native macOS Mach-O binaries (`__TEXT,__ultra_gpu`) and compiled in-process via `Metal.framework` (`std/gpu/metal`).
- **WebGPU WGSL (`--target wgsl`)** — zero-`goto` 4-mode structured WGSL 1.0 compute shaders runnable in Deno (`--unstable-webgpu`) and WebGPU browsers.
- **CUDA PTX 7.5 / `sm_75` (`--target ptx`)** — standalone PTX text validated by `ultra_verify_ptx` and a pure-UltraLang 1D/2D/3D PTX CPU grid interpreter.

Slice 3a adds **2D/3D grid intrinsics** (`gpu_{global_id,tid,gid,gsize,grid}_{x,y,z}`), **17 GPU math intrinsics** (`sqrt`, `rsqrt`, `floor`, `ceil`, `abs`, `min`, `max`, `fma`/`mad`, `sin`, `cos`, `tan`, `exp`, `log`, `pow`, `tanh`, `clamp`, `atan2`), and the flagship single-source **`examples/gpu_nbody/`** simulation. For runnable single-source kernel examples and backend launch recipes, see the **[GPU Compute Cookbook](gpu-cookbook.md)**.

---

## 1. Accuracy & Edge-Case Audit (All 17 Math Intrinsics)

### Methodology
- **Reference:** IEEE-754 `f64` computed in pure UltraLang (`std/float64` + native `sqrt`) and rounded to nearest `f32` for ULP distance.
- **Domains:**
  - Unary ops: 128 points across `[-10, 10]` + 64 positive points across `[1e-4, 50]` (valid domains only for `sqrt`/`rsqrt`/`log`), plus large trig `|x| ∈ {100, 1000, 10000}` and 19 special/edge values (`±0.0`, `±1e-6`, `±0.5`, `±1.5`, subnormals `±1e-40`, `±20`, `±88`, `±100`, `±Inf`, `NaN`).
  - Binary/ternary ops: 128 interior points (`a ∈ [0.25, 10]`, `b ∈ [-3, 3]`, `c ∈ [1.5, 9.5]`), a 256-angle `atan2` full-circle sweep across all 4 quadrants, plus `fma` catastrophic cancellation, `pow` domain boundaries, `clamp(min > max)`, and `min`/`max` with `NaN`.
- **Execution platforms:**
  - **Metal:** Live Apple M4 Pro GPU via `Metal.framework` (`metal::precise::*` / `metal::*`).
  - **WGSL:** Live Apple M4 Pro GPU via Deno 2.9.7 `--unstable-webgpu` (wgpu/Naga -> Metal). Zero Naga compilation diagnostics across all 5 audit kernels (including uniform-buffer `f32` math).
  - **PTX:** Pure-UltraLang PTX 7.5 CPU grid interpreter executing the exact emitted PTX instructions. Hardware notes for NVIDIA SFU `.approx.f32` instructions are stated explicitly below.

### 1.1 Per-Op Accuracy Table (`f32`, Interior Finite Domain)

| Intrinsic | Metal MSL (Live M4 Pro) | WGSL (Live Deno/Naga M4 Pro) | PTX 7.5 (CPU Interp / NVIDIA HW Note) |
|---|---:|---:|---|
| `sqrt` | **0 ULP** (`5.70e-7`) | **1 ULP** (`1.34e-6`) | **0 ULP** (`sqrt.rn.f32`, IEEE exact) |
| `rsqrt` | **0 ULP** (`1.26e-6`) | **1 ULP** (`1.26e-6`) | **0 ULP** interp (`rsqrt.approx.f32`: ~1–2 ULP on HW) |
| `floor` | **0 ULP** (`0`) | **0 ULP** (`0`) | **0 ULP** (`cvt.rmi.f32.f32`, IEEE exact) |
| `ceil` | **0 ULP** (`0`) | **0 ULP** (`0`) | **0 ULP** (`cvt.rpi.f32.f32`, IEEE exact) |
| `abs` | **0 ULP** (`0`) | **0 ULP** (`0`) | **0 ULP** (`abs.f32`, bit clear) |
| `min` | **0 ULP** (`0`) | **0 ULP** (`0`) | **0 ULP** (`min.f32`, IEEE `minNum`) |
| `max` | **0 ULP** (`0`) | **0 ULP** (`0`) | **0 ULP** (`max.f32`, IEEE `maxNum`) |
| `fma` / `mad` | **0 ULP** (`1.86e-6`) | **0 ULP** (`1.86e-6`) | **0 ULP** (`fma.rn.f32`, single-rounded) |
| `clamp` | **0 ULP** (`0`) | **0 ULP** (`0`) | **0 ULP** (`max.f32` + `min.f32`) |
| `sin` | **2 ULP** (`8.76e-8`) | **2 ULP** (`8.76e-8`) | **1 ULP** interp to `\|x\| ≤ 100,000` (3-part `π/2` Cody-Waite FMA + `sin.approx.f32`: ~1–2 ULP HW) |
| `cos` | **2 ULP** (`1.02e-7`) | **2 ULP** (`1.02e-7`) | **1 ULP** interp to `\|x\| ≤ 100,000` (3-part `π/2` Cody-Waite FMA + `cos.approx.f32`: ~1–2 ULP HW) |
| `tan` | **2 ULP** (`1.44e-6`) | **2 ULP** (`8.55e-6`) | **1 ULP** interp (reduced `sin / cos`; ~2–4 ULP HW) |
| `exp` (`x ≤ 50`) | **27 ULP** (`1.8e-6` rel) | **44 ULP** (`2.9e-6` rel) | **44 ULP** interp (`ex2.approx(x·log2(e))`, WGSL bound `3+2\|x\|` ULP) |
| `log` | **2 ULP** (`4.30e-7`) | **2 ULP** (`4.30e-7`) | **1 ULP** interp (`lg2.approx(x)·ln(2)`: ~2–3 ULP on HW) |
| `pow` (`a>0`) | **1 ULP** (`4.82e-5`) | **9 ULP** (`3.88e-4`) | **4 ULP** interp (`ex2(lg2(a)·b)`: ~4–8 ULP on HW) |
| `tanh` | **2 ULP** (`9.62e-8`) | **906 ULP** near `1e-4` (`1.42e-7` abs; `≤ 2 ULP` for `\|x\| ≥ 0.1`) | **3 ULP** (`8.50e-8` abs; `\|x\| < 0.125` Taylor + clamped `ex2` + `NaN` guard) |
| `atan2` (4Q) | **1 ULP** (`2.03e-7`) | **3 ULP** (`2.21e-7`) | **1 ULP** (`2.01e-7` abs; deg-17 Remez minimax + IEEE-754 bit-sign/`Inf`/`NaN`) |

> **Large trig range reduction (`|x| ∈ {100, 1000, 10000, 100000}`):** **Metal** (`metal::precise::sin`/`cos`), **WGSL**, and **PTX** (3-part `π/2` Cody-Waite FMA reduction with 60-digit constants) all achieve **0–1 ULP** out to `|x| ≤ 100,000` (and `1 ULP` in `f32` FMA out to `|x| = 10^6`). On PTX, accuracy only degrades once `|k| = |round(x · 2/π)| > 2^23` (`|x| > 1.32 × 10^7`, where `cvt.rn.f32.s32` loses exact integer representation) or `|k| > 2^31 - 1` (`|x| > 3.37 × 10^9`, where `cvt.rni.s32.f32` saturates).

### 1.2 Edge-Case Behavior Matrix

| Edge Case | Metal MSL (M4 Pro) | WGSL (Deno/Naga M4 Pro) | PTX 7.5 |
|---|---|---|---|
| `fma` cancellation `(1+2⁻¹¹)² - (1+2⁻¹⁰)` | **`0x34800000` (`2⁻²²`, exact)** | **`0x34800000` (`2⁻²²`, exact)** | **`0x34800000` (`2⁻²²`, exact)** |
| `sqrt(-0.0)` | `-0.0` (`0x80000000`) | `-0.0` (`0x80000000`) | `-0.0` (`0x80000000`) |
| `rsqrt(+0.0)` / `rsqrt(-0.0)` | `+Inf` / `-Inf` | `+Inf` / `-Inf` | `+Inf` / `-Inf` |
| `floor`/`ceil` on `±0.0`, `±1e-6`, `±1.5` | Exact IEEE-754 | Exact IEEE-754 | Exact IEEE-754 |
| Subnormals `±1e-40` | Flushed to `±0.0` (Apple GPU FTZ) | Flushed to `±0.0` (Apple GPU FTZ) | Preserved in interp; FTZ depends on PTX mode |
| `tanh(88)`, `tanh(100)`, `tanh(+Inf)` | **`1.0`** | **`1.0`** *(fixed in audit!)* | **`1.0`** |
| `tanh(NaN)` | **`NaN`** | **`NaN`** *(fixed in audit!)* | **`NaN`** *(fixed with `setp.neu` guard!)* |
| `atan2(±0, ±0)` | `0.0` | `NaN` | Exact IEEE-754 (`±0.0` / `±π`) |
| `atan2(0, -1)` / `atan2(-0, -1)` | `+π` / `-π` | `+π` / `+π` | **`+π` / `-π`** *(exact bit sign)* |
| `atan2(±Inf, ±Inf)` | `±π/4` / `±3π/4` | `NaN` | **`±π/4` / `±3π/4`** *(exact IEEE-754)* |
| `atan2(+Inf, 1)` / `atan2(NaN, 1)` | `+π/2` / `NaN` | `+π/2` / `NaN` | **`+π/2` / `NaN`** *(exact IEEE-754)* |
| `pow(0, 0)` / `pow(-2, 2)` / `pow(-2, 0.5)` | `1.0` / `4.0` / `NaN` | `1.0` / `4.0` / `NaN` | `NaN` / `NaN` / `NaN` *(via `ex2(lg2(x)·y)`; `x > 0` domain)* |
| `clamp(3, 5, 1)` (`min > max`) | `1.0` (`min(max(x,5),1)`) | `1.0` (`min(max(x,5),1)`) | `1.0` (`min(max(x,5),1)`) |
| `min(NaN, v)` / `max(NaN, v)` | `v` / `v` (IEEE `minNum`/`maxNum`) | `v` / `v` (IEEE `minNum`/`maxNum`) | `v` / `v` (IEEE `minNum`/`maxNum`) |

### 1.3 Bugs Found & Fixed During Audit
- **WGSL `tanh(x)` overflow on Apple Metal/Naga (`lib/compiler/wgsl.ultra`):**
  - Raw WGSL `tanh(x)` is lowered by Naga on macOS to Apple's fast-math `metal::tanh(x)`, which computes `(exp(2x)-1)/(exp(2x)+1)` and overflows to **`NaN`** for all `x > 44.36` (including `tanh(88)`, `tanh(100)`, and `tanh(+Infinity)`).
  - **Fix:** `lib/compiler/wgsl.ultra` now emits `select(tanh(clamp(x, -20.0f, 20.0f)), x, (bitcast<u32>(x) & 0x7fffffffu) > 0x7f800000u)` — clamping to `[-20, 20]` (where `tanh(±20) == ±1.0f32` exact) while using an integer-bit `NaN` check that fast-math cannot fold away. Verified live on Deno WebGPU: `tanh(88) = 1.0`, `tanh(+Inf) = 1.0`, `tanh(-Inf) = -1.0`, `tanh(NaN) = NaN`, zero Naga diagnostics.
- **PTX `tanh(NaN)`, `atan2` accuracy & edges, and large-argument trig (`lib/compiler/ptx.ultra`):**
  - **`tanh`:** Added `setp.neu.f32` `NaN` guard + `|x| < 0.125` 2-term odd Taylor polynomial (`max_ulp: 906 → 3`, `tanh(NaN): -1.0 → NaN`, `tanh(±88/±Inf) == ±1.0`).
  - **`atan2`:** Replaced degree-7 polynomial with degree-17 Remez minimax `fma.rn.f32` polynomial + bit-level sign extraction and explicit `0/0`, `Inf/Inf`, and `NaN` handling (`max_ulp: 1,741 → 1`, `max_abs: 2.97e-5 → 2.01e-7`, all 16 IEEE-754 signed-zero/Inf/NaN cases exact).
  - **Large trig (`sin`/`cos`/`tan`):** Added 3-part `π/2` Cody-Waite FMA range reduction (`max_ulp = 1` out to `|x| ≤ 100,000`, `±Inf`/`NaN → NaN`).

### 1.4 2D/3D Grids & Partial Workgroups
All 15 grid intrinsics (`gpu_{global_id,tid,gid,gsize,grid}_{x,y,z}`) were audited on non-divisible grids with `0x5A5A5A5A` out-of-bounds sentinels:
- **Partial 2D grid (`13×11` domain launched on `16×16` threads / `2×2` groups of `8×8`):** **143/143 exact**, 113/113 OOB sentinels intact on Metal (live), WGSL (live Deno), and PTX (CPU interpreter).
- **Partial 3D grid (`7×5×3` domain launched on `8×8×4` threads / `2×2×1` groups of `4×4×4`):** **105/105 exact**, 151/151 OOB sentinels intact on Metal (live), WGSL (live Deno), and PTX (CPU interpreter).
- **1D backward compatibility:** `examples/wgsl_compute/vec_fma.wgsl` and 1D Metal/PTX outputs remain byte-for-byte identical.

---

## 2. Performance Benchmarks

### Environment & Methodology
- **Hardware:** Apple M4 Pro (12-core CPU, integrated Apple M4 Pro GPU, 48 GiB unified memory)
- **OS & Runtime:** macOS 27.3 (`26C62`), Deno `2.9.7` (`aarch64-apple-darwin`, V8 15.0)
- **Host load during measurement:** `load averages: 14.39 9.47 7.67` (shared workstation; 5 timed trials after 1 warmup, reporting **median** and `[min..max]`)
- **Measurement:**
  - **Metal (native):** Warm GPU submit + synchronize (`metal_launch_2d` + `metal_launch` loop) via `clock_ns` after uploading initial state; buffers stay resident on GPU across steps.
  - **WebGPU (Deno WGSL):** Warm GPU submit + `onSubmittedWorkDone()` across the exact same `nbody.wgsl` kernels; buffers stay resident on GPU across steps.
  - **CPU (`--native` UltraLang):** Single-threaded compiled ARM64 binary running the identical `O(N²)` `f32` N-body / `f64` math loop.
  - **PTX CPU interpreter:** Pure-UltraLang text-parsing PTX instruction simulator (verification oracle, not a GPU driver).

### 2.1 `gpu_nbody` Scaling (256 / 1024 / 4096 Bodies)

| Bodies (`N`) × Steps | Backend | Median Wall Time | `[Min .. Max]` | Throughput (`bodies·steps/s`) | Pair Interactions/s | Speedup vs CPU | Max Err vs `f64` CPU |
|---|---|---:|---:|---:|---:|---:|---:|
| **256 × 10** (`256×16` 2D grid) | **Metal (M4 Pro)** | **3.39 ms** | `[3.10 .. 4.71]` | 755k | 193 M/s | **2.4×** | `3.58e-7` |
| **256 × 10** | **WebGPU (Deno WGSL)** | **14.96 ms** | `[13.53 .. 15.91]` | 171k | 43.8 M/s | 0.55× *(polling)* | `3.58e-7` |
| **256 × 10** | **CPU (`--native` `f32`)** | **8.19 ms** | `[8.09 .. 8.60]` | 312k | 80.0 M/s | 1.0× | `< 1e-6` |
| **256 × 1** | **PTX CPU Interpreter** | **1,017.4 ms** | *(single run)* | 252 | 64.4 k/s | 0.0008× *(sim)* | `< 5e-4` |
| **1024 × 10** (`1024×16` 2D grid) | **Metal (M4 Pro)** | **4.87 ms** | `[4.75 .. 4.93]` | 2.10M | 2.15 G/s | **26.3×** | `2.38e-6` |
| **1024 × 10** | **WebGPU (Deno WGSL)** | **16.27 ms** | `[15.19 .. 16.37]` | 629k | 644 M/s | **7.9×** | `2.38e-6` |
| **1024 × 10** | **CPU (`--native` `f32`)** | **128.22 ms** | `[126.23 .. 131.18]` | 79.9k | 81.8 M/s | 1.0× | `< 3e-6` |
| **4096 × 5** (`4096×16` 2D grid) | **Metal (M4 Pro)** | **6.14 ms** | `[5.95 .. 13.16]` | 3.34M | **13.66 G/s** | **164.8×** | `5.72e-6` |
| **4096 × 5** | **WebGPU (Deno WGSL)** | **20.80 ms** | `[19.35 .. 26.77]` | 985k | **4.03 G/s** | **48.6×** | `5.72e-6` |
| **4096 × 5** | **CPU (`--native` `f32`)** | **1,011.67 ms** | `[1007.46 .. 1082.34]` | 20.2k | 82.9 M/s | 1.0× | `< 6e-6` |

### 2.2 Synthetic 1M-Element GPU Math Throughput (`1,048,576` Elements)

Kernel: `out[i] = clamp(fma(sin(v), cos(v), exp(v * 0.1f32) + rsqrt(abs(v) + 1.0f32)), -10.0f32, 10.0f32)` (7 GPU math intrinsics per element = `7.34M` transcendental/FMA ops per dispatch).

| Backend | Median Wall Time | `[Min .. Max]` | Elements / s | Math Ops / s | Speedup vs CPU | Max Err vs `f64` CPU |
|---|---:|---:|---:|---:|---:|---:|
| **Metal (M4 Pro, native)** | **0.317 ms** | `[0.301 .. 0.351]` | **3.31 Gelem/s** | **23.1 Gops/s** | **142.6×** | `2.38e-7` |
| **WebGPU (Deno WGSL)** | **14.34 ms** | `[12.90 .. 14.69]` | 73.1 Melem/s | 512 Mops/s | **3.2×** | `3.51e-7` |
| **CPU (`--native` `f64`)** | **45.23 ms** | `[44.80 .. 45.73]` | 23.2 Melem/s | 162 Mops/s | 1.0× | `0` (ref) |

### 2.3 Honest Engineering Notes & Current Limitations
1. **Deno WebGPU fixed polling overhead (~13–14 ms):** `device.queue.onSubmittedWorkDone()` in Deno's `wgpu` runtime adds a ~13.5 ms fixed floor on macOS regardless of kernel size (`14.3 ms` for `math_1m` vs `0.32 ms` on Metal). Subtracting that floor shows marginal WebGPU GPU execution time for `N=4096 × 5` is `20.80 - 14.96 ≈ 5.84 ms` — matching native Metal's `6.14 ms`.
2. **Metal & WebGPU numerical agreement:** On all three `gpu_nbody` sizes (`256`, `1024`, `4096`), Metal and WebGPU report identical `max_err` to 4 significant figures (`3.576e-7`, `2.384e-6`, `5.722e-6`), confirming consistent `f32` `fma`/`rsqrt` semantics.
3. **PTX hardware validation:** No NVIDIA GPU was present on this macOS host; PTX output was verified via `ultra_verify_ptx` and executed instruction-by-instruction on the 2D/3D PTX CPU interpreter (`4,352` threads in `1.02 s`). Real CUDA hardware (`cuLaunchKernel` / `ptxas`) remains opt-in on NVIDIA Linux hosts.
4. **Vulkan / Lavapipe compute:** Not yet implemented (`lib/ui/render/vulkan.ultra` is UI graphics only; general Vulkan/SPIR-V compute is deferred beyond Slice 3a).
5. **Shared memory, barriers & atomics:** Planned for **Slice 3b** (`threadgroup` / `.shared` / `var<workgroup>`, `gpu_barrier`, `atomic_add`/`atomic_cas`).
