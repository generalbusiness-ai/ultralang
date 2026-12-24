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
