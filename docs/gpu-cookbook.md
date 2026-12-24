# UltraLang GPU Compute Cookbook (v0.88.0)

Write a compute kernel once in pure UltraLang (`kernel fn`), and compile it with **zero external GPU SDKs** to:

- **Apple Metal (`.metal`)** — single-source native execution on macOS via `std/gpu/metal` (`Metal.framework` FFI), or standalone MSL via `--target metal`
- **WebGPU WGSL (`.wgsl`)** — browser and Deno WebGPU compute shaders via `--target wgsl`
- **NVIDIA CUDA PTX (`.ptx`)** — verified PTX 7.5 (`sm_75`, plus `--target-profile ptx-sm80|ptx-sm90`) via `--target ptx` (or `std/gpu/cuda` on CUDA hosts)

Every recipe below lives in `examples/gpu_kernels/` (plus `examples/gpu_nbody/`), compiles cleanly to **all three GPU backends and all 10 CPU/Wasm targets (`--target all --verify-opt`)**, and includes real numbers measured on an **Apple M4 Pro** (macOS 27.3, Deno 2.9.7 WebGPU, and the UltraLang PTX CPU interpreter).

---

## Getting Started

### 1. Declaring a Kernel

GPU kernels are declared with `kernel fn` and an explicit `effects(read, write)` clause (no `alloc`, `io`, or `state`):

```ultra
kernel fn saxpy (y: f32[], x: f32[], a: f32, n: i32) effects(read, write)
  i = gpu_global_id_x
  if i < n
    y[i] = fma(a, x[i], y[i])
  end
end
```

- **Buffer parameters** use slice syntax (`f32[]`, `i32[]`, `u32[]`; `i64[]`/`f64[]` are also accepted on Metal/PTX, but **use 32-bit types for 3-backend portability** because WGSL 1.0 has no 64-bit numeric types).
- **Scalar parameters** (`i32`, `u32`, `f32`) are passed after buffers in host launch calls.
- **Float literals inside kernels** must carry the `f32` suffix (`0.0f32`, `2.5f32`). Unsuffixed floats like `1.0` are `f64`, which Metal and WGSL reject fail-closed.
- **Pure helpers**: `kernel fn` may call non-recursive `fn ... effects(pure)` helpers defined in the same file (see `examples/gpu_kernels/vec_fma.ultra`), and a single file may define multiple `kernel fn`s.

### 2. Grid & Math Intrinsics Available Inside `kernel fn`

| Category | Intrinsics |
|---|---|
| **1D / 2D / 3D grid** | `gpu_global_id_{x,y,z}`, `gpu_tid_{x,y,z}`, `gpu_gid_{x,y,z}`, `gpu_gsize_{x,y,z}`, `gpu_grid_{x,y,z}` |
| **Algebraic `f32` math** | `sqrt`, `rsqrt`, `floor`, `ceil`, `abs`, `min`, `max`, `fma` (or `mad`), `clamp` |
| **Transcendental `f32` math** | `sin`, `cos`, `tan`, `exp`, `log`, `pow`, `tanh`, `atan2` |

All 17 math intrinsics work bare (`sin(x)`) or `gpu_*`-prefixed (`gpu_sin(x)`) inside `kernel fn`.

### 3. Compiling & Running Across Backends

```sh
# 1. Single-source native Apple Metal (auto-embeds MSL into the binary):
ultra run examples/gpu_kernels/saxpy.ultra
# or build a standalone binary:
ultrac build --native examples/gpu_kernels/saxpy.ultra -o /tmp/saxpy && /tmp/saxpy

# 2. Emit verified standalone shaders for any GPU backend:
ultrac build --target metal examples/gpu_kernels/saxpy.ultra -o /tmp/saxpy.metal
ultrac build --target wgsl  examples/gpu_kernels/saxpy.ultra -o /tmp/saxpy.wgsl
ultrac build --target ptx   examples/gpu_kernels/saxpy.ultra -o /tmp/saxpy.ptx
# (PTX SM profiles: --target-profile ptx-sm75 | ptx-sm80 | ptx-sm90)
```

### 4. Host Dispatch Cheatsheet (`std/gpu/metal` & WGSL)

- **Apple Metal (`use std/gpu/metal`)**:
  - Guard with `if (metal_available) == 0` so the same program compiles and falls back cleanly on Linux/Windows/Wasm.
  - Load embedded kernels with `pso = metal_pipeline_embedded ctx "kernel_name"`.
  - Pass buffers in `bufs: vec` (in parameter order) and scalars in `scal: vec` (in parameter order). **Pack `f32` scalars with `f32_bits val`** (e.g. `vec_push scal (f32_bits a)`).
  - Dispatch with `metal_launch` (1D: `grid_x, block_x`), `metal_launch_2d` (`gx, gy, bx, by`), or `metal_launch_3d` (`gx, gy, gz, bx, by, bz`).
- **WebGPU WGSL (`--target wgsl`)**:
  - Workgroup sizes are fixed by dimensionality: `@workgroup_size(64)` (1D), `@workgroup_size(8, 8, 1)` (2D), `@workgroup_size(4, 4, 4)` (3D).
  - Buffers bind sequentially at `@group(0) @binding(0..k-1)` followed by a 16-byte-aligned `@binding(k) var<uniform>` struct holding the kernel's scalar arguments.
  - **Multi-kernel files**: every kernel in the `.wgsl` module shares `@group(0)` with sequential `@binding(N)` indices (for example in `sum_reduce.wgsl`, `reduce_blocks` uses bindings `0..2` and `reduce_final` uses bindings `3..5`).
- **CUDA PTX (`--target ptx`)**:
  - Parameters are 64-bit device pointers / zero-extended scalars loaded via `ld.param.u64` (`p0`, `p1`, …).
  - Verified automatically at emission time by `lib/compiler/ptx_verify.ultra`; can be launched on NVIDIA GPUs via `std/gpu/cuda` or simulated off-GPU with the PTX CPU interpreter in `tests/compiler/ptx_test.ultra`.

---

## Recipes

### Recipe 1: SAXPY — 1D Grid & Hardware FMA

**File:** `examples/gpu_kernels/saxpy.ultra`  
**What it computes:** `y[i] = fma(a, x[i], y[i])` over `1,048,576` floats (12 MiB memory traffic: read `x`, read `y`, write `y`).

```ultra
kernel fn saxpy (y: f32[], x: f32[], a: f32, n: i32) effects(read, write)
  i = gpu_global_id_x
  if i < n
    y[i] = fma(a, x[i], y[i])
  end
end
```

**Run:**
```sh
ultra run examples/gpu_kernels/saxpy.ultra
ultrac build --target wgsl examples/gpu_kernels/saxpy.ultra -o /tmp/saxpy.wgsl
ultrac build --target ptx  examples/gpu_kernels/saxpy.ultra -o /tmp/saxpy.ptx
```

**Observed output (Apple M4 Pro):**
| Backend | Grid | Result | Max error vs CPU | Timing |
|---|---|---|---|---|
| **Metal** | `16384 × 64` (`n = 1,048,576`) | `y[1]=0.165000`, `y[1048575]=35.67500` | **`0`** | **`0.283 ms`** (`44.44 GB/s`, vs `0.755 ms` CPU) |
| **WGSL (Deno)** | `16384` workgroups of `64` (`n = 1,048,576`) | `y[1]=0.165000`, `y[1048575]=35.67500` | **`0`** | `16.41 ms` (includes ~14 ms Deno sync floor) |
| **PTX (interp)** | `16 × 64` (`n = 1,024`) | `y[1]=0.165000` | `3.81e-6` | verified + 1,024 threads simulated |

---

### Recipe 2: Two-Pass Parallel Sum Reduction

**File:** `examples/gpu_kernels/sum_reduce.ultra`  
**What it computes:** Parallel sum of `65,536` floats (`256` chunks of `256` elements). Because threadgroup/shared memory is not yet exposed in `kernel fn`, this demonstrates composing **two `kernel fn`s in one file** with a small global `partials` buffer.

```ultra
kernel fn reduce_blocks (partials: f32[], inp: f32[], n: i32, chunk: i32) effects(read, write)
  b = gpu_global_id_x
  start = b * chunk
  if start < n
    stop = start + chunk
    if stop > n; stop = n; end
    acc = 0.0f32
    i = start
    while i < stop
      acc = acc + inp[i]
      i += 1
    end
    partials[b] = acc
  end
end

kernel fn reduce_final (out: f32[], partials: f32[], blocks: i32) effects(read, write)
  if gpu_global_id_x == 0
    acc = 0.0f32
    i = 0
    while i < blocks
      acc = acc + partials[i]
      i += 1
    end
    out[0] = acc
  end
end
```

**Run:**
```sh
ultra run examples/gpu_kernels/sum_reduce.ultra
ultrac build --target wgsl examples/gpu_kernels/sum_reduce.ultra -o /tmp/sum_reduce.wgsl
ultrac build --target ptx  examples/gpu_kernels/sum_reduce.ultra -o /tmp/sum_reduce.ptx
```

**Observed output (Apple M4 Pro):**
| Backend | Problem size | CPU sum | GPU / PTX sum | Relative error |
|---|---|---|---|---|
| **Metal** | `65,536` (`256 × 256`) | `802541.5` | `802541.5` | **`0`** |
| **WGSL (Deno)** | `65,536` (`@binding(0..2)` + `@binding(3..5)`) | `802541.5` | `802541.5` | **`0`** |
| **PTX (interp)** | `4,096` (`64 × 64`) | `49969.75` | `49969.75` | **`0`** |

---

### Recipe 3: 2D Mandelbrot Set + Pure-UltraLang PNG Export

**File:** `examples/gpu_kernels/mandelbrot.ultra`  
**What it computes:** Renders a `512 × 512` Mandelbrot fractal (`max_iter = 128`) on a 2D grid (`gpu_global_id_x`, `gpu_global_id_y`) into a packed RGBA8888 `u32[]` buffer (avoiding `u8[]` so the shader is portable to WGSL), reads back the GPU framebuffer, and writes `/tmp/mandelbrot.png` via `ui/inspect/png` (`ui_png_encode_rgba`).

```ultra
kernel fn mandelbrot_rgba (pixels: u32[], w: i32, h: i32, max_iter: i32) effects(read, write)
  px = gpu_global_id_x
  py = gpu_global_id_y
  if px < w && py < h
    cr = ((f32_from_i64 px) / (f32_from_i64 w)) * 3.0f32 - 2.2f32
    ci = ((f32_from_i64 py) / (f32_from_i64 h)) * 2.4f32 - 1.2f32
    zr = 0.0f32; zi = 0.0f32; it = 0
    while it < max_iter
      zr2 = zr * zr; zi2 = zi * zi
      if (zr2 + zi2) > 4.0f32; break; end
      zi = fma(2.0f32 * zr, zi, ci)
      zr = (zr2 - zi2) + cr
      it += 1
    end
    rgba = 0xFF000000
    if it < max_iter
      r = (it * 9) & 255; g = (it * 5) & 255; b = (128 + (it * 3)) & 255
      rgba = r | (g << 8) | (b << 16) | 0xFF000000
    end
    pixels[(py * w) + px] = rgba
  end
end
```

**Run:**
```sh
ultra run examples/gpu_kernels/mandelbrot.ultra
# Inspect the generated PNG:
file /tmp/mandelbrot.png
```

**Observed output (Apple M4 Pro):**
- **Metal (`512 × 512`, `64×64` groups of `8×8`):** `inside_px = 56,023`, `escaped_px = 206,121`, `gpu_ms = 5.56 ms`, wrote `/tmp/mandelbrot.png` (**45,853 bytes**, `PNG image data, 512 x 512, 8-bit/color RGBA, non-interlaced`).
- **WGSL (`512 × 512`, `@workgroup_size(8, 8, 1)`):** `inside_px = 56,026`, `escaped_px = 206,118` (3 chaotic boundary pixels differ by 1 iteration under Naga/Metal fast-math), `16.18 ms`.
- **PTX (interp, `64 × 64`, `8×8` grid of `8×8`):** `inside_px = 889`, `escaped_px = 3,207` (4,096 threads verified & simulated).

---

### Recipe 4: 2D Tiled N-Body Gravitational Simulation

**File:** `examples/gpu_nbody/main.ultra` (see also `examples/gpu_nbody/README.md` and the interactive browser demo `examples/gpu_nbody/web/index.html`)  
**What it computes:** Two-pass gravitational simulation: Pass 1 (`nbody_tile_force`, 2D grid of `bodies × tiles`) accumulates partial accelerations using `fma` + `rsqrt`; Pass 2 (`nbody_integrate`, 1D grid) reduces tiles and updates velocities/positions with `clamp` + `sqrt`.

```ultra
kernel fn nbody_tile_force (acc_part: f32[], pos: f32[], n: i32, tile: i32, tiles: i32, eps2: f32) effects(read, write)
  i = gpu_global_id_x; t = gpu_global_id_y
  if i < n && t < tiles
    bi = i * 4; xi = pos[bi]; yi = pos[bi + 1]; zi = pos[bi + 2]
    j = t * tile; j_end = j + tile
    if j_end > n; j_end = n; end
    ax = 0.0f32; ay = 0.0f32; az = 0.0f32
    while j < j_end
      bj = j * 4
      dx = pos[bj] - xi; dy = pos[bj + 1] - yi; dz = pos[bj + 2] - zi
      r2 = fma(dx, dx, fma(dy, dy, fma(dz, dz, eps2)))
      inv_r = rsqrt(r2)
      s = pos[bj + 3] * (inv_r * inv_r * inv_r)
      ax = fma(dx, s, ax); ay = fma(dy, s, ay); az = fma(dz, s, az)
      j += 1
    end
    oi = ((i * tiles) + t) * 4
    acc_part[oi] = ax; acc_part[oi + 1] = ay; acc_part[oi + 2] = az; acc_part[oi + 3] = 0.0f32
  end
end
```

**Run:**
```sh
# Metal (native single-source):
ultra run examples/gpu_nbody/main.ultra
# WebGPU WGSL (Deno):
ultrac build --target wgsl examples/gpu_nbody/main.ultra -o examples/gpu_nbody/nbody.wgsl
deno run --unstable-webgpu --allow-read examples/gpu_nbody/web/run.js
# CUDA PTX:
ultrac build --target ptx examples/gpu_nbody/main.ultra -o /tmp/nbody.ptx
```

**Observed output (Apple M4 Pro, see `docs/gpu-v0.88.0.md` §2):**
- **256 bodies × 4 steps (default demo):** Metal `max_err = 1.79e-7` vs CPU; Deno WebGPU `max_err = 2.38e-7`; PTX 2D CPU interpreter PASS (`tests/compiler/ptx_test.ultra`).
- **4,096 bodies × 5 steps (benchmark):** Metal **`6.14 ms`** vs CPU `1,011.67 ms` (**164.8× speedup**, `13.66 Gpairs/s`, `max_err = 5.72e-6`); Deno WebGPU `20.80 ms` (marginal compute ~`5.84 ms`, `max_err = 5.72e-6`).

---

### Recipe 5: 2D Matrix Multiply (`C = A × B`, FMA)

**File:** `examples/gpu_kernels/matmul.ultra`  
**What it computes:** Naive 2D `N × N` `f32` matrix multiply where thread `(col, row)` computes the inner dot product via hardware `fma`. (Without shared-memory tiling, this is memory-bound and demonstrates baseline 2D compute throughput.)

```ultra
kernel fn matmul_f32 (c: f32[], a: f32[], b: f32[], n: i32) effects(read, write)
  col = gpu_global_id_x
  row = gpu_global_id_y
  if row < n && col < n
    acc = 0.0f32
    k = 0
    while k < n
      acc = fma(a[(row * n) + k], b[(k * n) + col], acc)
      k += 1
    end
    c[(row * n) + col] = acc
  end
end
```

**Run:**
```sh
ultra run examples/gpu_kernels/matmul.ultra
ultrac build --target wgsl examples/gpu_kernels/matmul.ultra -o /tmp/matmul.wgsl
ultrac build --target ptx  examples/gpu_kernels/matmul.ultra -o /tmp/matmul.ptx
```

**Observed output (Apple M4 Pro):**
| Backend | Matrix size | `c[0]` | Max error vs CPU `f64` | Timing / Throughput |
|---|---|---|---|---|
| **Metal** | `256 × 256` (`33.55 MFLOPs`, 10-run avg) | `-0.862500` | `1.19e-6` | **`2.16 ms`** (**`15.54 GFLOP/s`**, **22.2×** vs `48.00 ms` CPU) |
| **WGSL (Deno)** | `256 × 256` (`@workgroup_size(8, 8, 1)`) | `-0.862500` | `1.19e-6` | `16.04 ms` (includes Deno sync floor) |
| **PTX (interp)** | `32 × 32` (`4×4` grid of `8×8`) | `-0.352500` | `3.58e-7` | verified + 1,024 threads simulated |

---

### Recipe 6: GPU Math Showcase (All 17 Intrinsics + Max ULP)

**File:** `examples/gpu_kernels/math_showcase.ultra`  
**What it computes:** Evaluates all 17 GPU `f32` math intrinsics across 256 inputs (`x ∈ [-3.0, 3.0]`, `y ∈ [0.5, 4.5]`) and reports measured max ULP against `f64` reference values.

```ultra
kernel fn math_showcase (out: f32[], x: f32[], y: f32[], n: i32) effects(read, write)
  i = gpu_global_id_x
  if i < n
    vx = x[i]; vy = y[i]; o = i * 10
    out[o + 0] = sin(vx);   out[o + 1] = cos(vx);  out[o + 2] = tan(vx)
    out[o + 3] = exp(vx);   out[o + 4] = log(vy);  out[o + 5] = pow(vy, vx)
    out[o + 6] = tanh(vx);  out[o + 7] = atan2(vx, vy); out[o + 8] = rsqrt(vy)
    out[o + 9] = clamp(fma(sqrt(vy), abs(vx), floor(vx) - ceil(vx)), min(vx, vy), max(vx, vy))
  end
end
```

**Observed max ULP across all 3 backends (`256` points, Apple M4 Pro):**

| Backend | `sin` | `cos` | `tan` | `exp` | `log` | `pow` | `tanh` | `atan2` | `rsqrt` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **Metal** | **2** | **2** | **2** | **1** | **2** | **1** | **1** | **2** | **0** |
| **WGSL (Deno)** | **2** | **2** | **3** | **3** | **2** | **7** | **28** | **3** | **1** |
| **PTX (interp)** | **1** | **1** | **2** | **3** | **1** | **4** | **2** | **2** | **0** |

---

### Recipe 7: 3D 7-Point Heat Diffusion Stencil (`gpu_global_id_{x,y,z}`)

**File:** `examples/gpu_kernels/stencil_3d.ultra`  
**What it computes:** Runs one step of a 3D 7-point Laplacian stencil over a `32 × 32 × 32` (`32,768` voxel) volume with a hot `8 × 8 × 8` center cube (`100.0f32`), keeping outer boundary faces fixed and updating each interior voxel to `0.5 * center + (1/12) * sum(6 face neighbors)`.

```ultra
kernel fn heat_stencil_3d (dst: f32[], src: f32[], nx: i32, ny: i32, nz: i32) effects(read, write)
  x = gpu_global_id_x; y = gpu_global_id_y; z = gpu_global_id_z
  if x < nx && y < ny && z < nz
    idx = ((z * ny) + y) * nx + x
    if x == 0 || y == 0 || z == 0 || x == (nx - 1) || y == (ny - 1) || z == (nz - 1)
      dst[idx] = src[idx]
    else
      nb = src[idx - 1] + src[idx + 1] + src[idx - nx] + src[idx + nx] + src[idx - (nx * ny)] + src[idx + (nx * ny)]
      dst[idx] = fma(0.5f32, src[idx], nb * 0.083333336f32)
    end
  end
end
```

**Run:**
```sh
ultra run examples/gpu_kernels/stencil_3d.ultra
ultrac build --target wgsl examples/gpu_kernels/stencil_3d.ultra -o /tmp/stencil_3d.wgsl
ultrac build --target ptx  examples/gpu_kernels/stencil_3d.ultra -o /tmp/stencil_3d.ptx
```

**Observed output (Apple M4 Pro):**
| Backend | Volume & grid | Center voxel | Hot corner voxel | Max error vs CPU |
|---|---|---|---|---|
| **Metal** | `32×32×32` (`8×8×8` groups of `4×4×4` via `metal_launch_3d`) | `100` | `75` | **`0`** (`2.78 ms`) |
| **WGSL (Deno)** | `32×32×32` (`8×8×8` workgroups of `@workgroup_size(4, 4, 4)`) | `100` | `75` | **`0`** (`14.64 ms`) |
| **PTX (interp)** | `8×8×8` (`2×2×2` grid of `4×4×4`) | `75` (2×2×2 core corner) | halo `8.333334` | exact (512 threads simulated) |

---

## Syntax & Portability Gotchas

1. **Always write `f32` literal suffixes** (`0.0f32`, `1.0f32`, `0.5f32`) inside `kernel fn`. Unsuffixed floats are `f64` and fail closed on Metal and WGSL.
2. **Use `f32[]` / `u32[]` / `i32[]` buffers and `i32` / `u32` / `f32` scalars** for kernels that target all three backends. Metal and PTX also accept `i64[]` / `i64` (see `examples/gpu_kernels/vec_fma.ultra`), while WGSL fails closed on `i64`, `u8[]`, and `u16[]`.
3. **Pack `f32` scalars with `f32_bits`** when building the `scalars: vec` argument to `metal_launch*` (`vec_push scal (f32_bits a)`).
4. **Always guard OOB threads** (`if x < nx && y < ny && z < nz`) — dispatch grids round up to workgroup multiples (`64`, `8×8`, `4×4×4`).
5. **Alias `std/float64` in host code** (`use std/float64 as sf`) so host helpers do not shadow builtin `f64_from_i64` in combined test runs.
6. **Multi-kernel WGSL bind groups**: all kernels in one `.wgsl` file live in `@group(0)` with sequential `@binding(k)` numbers rather than separate bind groups.

---

## Portability & Accuracy

Full 17-op ULP tables, IEEE-754 edge-case matrices (`fma` cancellation, `sqrt(-0.0)`, `rsqrt(±0.0)`, `tanh(±88/±Inf/NaN)`, `atan2` 4-quadrant & signed-zero/Inf/NaN edges, large-argument trig `|x| ≤ 100,000`), partial non-divisible 2D/3D workgroup OOB audits, and Apple M4 Pro benchmarks live in:

- **[`docs/gpu-v0.88.0.md`](gpu-v0.88.0.md)** — v0.88.0 GPU accuracy audit & benchmark report
- **[`docs/rfds/RFD0031-gpu-backends.md`](rfds/RFD0031-gpu-backends.md)** (§3.2.1) — GPU backend architecture & math precision contract

---

## What's Not Supported Yet

Verified directly against `lib/compiler/{ir,metal,wgsl,ptx}.ultra` and `lib/std/gpu/{metal,cuda}.ultra` in v0.88.0:

- **Shared / threadgroup / workgroup memory & barriers** (`threadgroup`, `var<workgroup>`, `.shared`, `workgroupBarrier` / `bar.sync`): not yet exposed in `kernel fn`. Use two-pass kernels with a global scratch buffer (as in Recipe 2 and Recipe 4).
- **GPU atomics** (`atomic_*`): host atomic IR opcodes are rejected fail-closed inside `kernel fn` on all three GPU backends, so single-pass atomic histograms and parallel prefix sums are not yet supported on GPU.
- **Configurable `@workgroup_size` in WGSL**: WGSL emits fixed workgroup sizes by dimensionality (`64` for 1D, `8×8×1` for 2D, `4×4×4` for 3D). Metal and PTX accept dynamic block dimensions at launch time.
- **`f64` on Metal & WGSL (and `f64` transcendentals on PTX)**: Metal and WGSL fail closed on `f64`; PTX supports `f64` arithmetic plus `sqrt`/`rsqrt`/`floor`/`ceil`/`abs`/`min`/`max`/`fma`/`clamp`, and fails closed on `f64` transcendentals.
- **`i64` & sub-32-bit (`u8[]`/`u16[]`) storage buffers in WGSL**: rejected fail-closed (WGSL 1.0 limitation); pack bytes/pixels into `u32[]` (Recipe 3).
- **Dynamic storage-buffer aliasing in WGSL**: a single slot cannot dynamically select between two distinct storage buffer parameters (`wgsl: dynamic aliasing of distinct storage buffers is not supported in WGSL`).
- **2D/3D CUDA host launch wrapper**: `lib/std/gpu/cuda.ultra` currently exposes 1D `cuda_launch_1d` / `cuda_launch`; PTX codegen itself emits full 1D/2D/3D grids (`%tid.{x,y,z}`, `%ctaid.{x,y,z}`, `%ntid.{x,y,z}`, `%nctaid.{x,y,z}`).
- **Recursion, indirect calls, heap allocation (`alloc`), IO (`io`), state registers (`state`), textures/samplers, subgroup/warp intrinsics, and indirect dispatch**: rejected fail-closed inside `kernel fn`.
