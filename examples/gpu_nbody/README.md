# Flagship 2D GPU N-Body Simulation (`examples/gpu_nbody`)

Single-source 2D tiled gravitational N-body simulation demonstrating **RFD0031 Slice 3a**:
2D GPU grids (`gpu_global_id_x`, `gpu_global_id_y`) and GPU math intrinsics (`rsqrt`, `sqrt`, `fma`, `clamp`) compiling from **one `.ultra` file** to **Metal**, **WebGPU WGSL**, and **CUDA PTX**.

## Architecture

- **`nbody_tile_force`** (`2D` grid: `x = body i`, `y = tile t`, `256 x 16 = 4,096` threads):
  computes partial gravitational acceleration on body `i` from tile `t` using `rsqrt` and `fma`.
- **`nbody_integrate`** (`1D` grid: `x = body i`, `256` threads):
  reduces tile accelerations and steps velocities & positions with `fma`, `clamp`, and `sqrt`.

## Run Live on Apple Metal (Single-Source Native Binary)

```sh
ultrac build --native --target macos-arm64 --lib-dir lib -o /tmp/gpu_nbody examples/gpu_nbody/main.ultra
/tmp/gpu_nbody
```

This embeds both Metal kernels inside the binary, launches `nbody_tile_force` on a 2D `256x16` Metal grid (`metal_launch_2d`), runs 4 simulation steps on GPU, and verifies all 256 bodies against the CPU reference.

## Emit and Run on WebGPU (WGSL)

```sh
ultrac build --target wgsl --lib-dir lib examples/gpu_nbody/main.ultra -o examples/gpu_nbody/nbody.wgsl
deno run --unstable-webgpu --allow-read examples/gpu_nbody/web/run.js
```

Or open `examples/gpu_nbody/web/index.html` over a local HTTP server in a WebGPU-enabled browser.

## Emit Verified CUDA PTX & Standalone Metal MSL

```sh
ultrac build --target ptx   --lib-dir lib examples/gpu_nbody/main.ultra -o /tmp/nbody.ptx
ultrac build --target metal --lib-dir lib examples/gpu_nbody/main.ultra -o /tmp/nbody.metal
```

## Benchmarks (Apple M4 Pro, macOS 27.3, Deno 2.9.7)

5-trial median warm dispatch time (buffers resident on GPU) vs compiled `--native` single-threaded UltraLang CPU:

| Problem (`N` × steps) | Apple Metal (native) | WebGPU (Deno WGSL) | CPU (`--native` `f32`) | Metal vs CPU | Max Err vs `f64` CPU |
|---|---:|---:|---:|---:|---:|
| **256 × 10** | **3.39 ms** | 14.96 ms | 8.19 ms | **2.4×** | `3.58e-7` |
| **1024 × 10** | **4.87 ms** | 16.27 ms | 128.22 ms | **26.3×** | `2.38e-6` |
| **4096 × 5** | **6.14 ms** | 20.80 ms | 1,011.67 ms | **164.8×** | `5.72e-6` |

See [`docs/rfds/RFD0031-gpu-backends.md`](../../docs/rfds/RFD0031-gpu-backends.md) and [`tests/compiler/gpu_nbody_accuracy_test.ultra`](../../tests/compiler/gpu_nbody_accuracy_test.ultra) for the GPU backend design and 17-op accuracy / PTX interpreter audit suite.
