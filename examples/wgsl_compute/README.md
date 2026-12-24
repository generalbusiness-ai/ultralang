# WebGPU WGSL Compute Example (`--target wgsl`)

Single-source UltraLang GPU compute kernel (`vec_fma_f32`) compiled directly to verified WebGPU Shading Language (`.wgsl`) with zero external shader compiler (`naga`/`tint` not required at build time).

## Files

- `main.ultra` — declares `kernel fn vec_fma_f32 (out: f32[], a: f32[], b: f32[], n: i32)` and a native host `fn main()` that compiles, verifies, and prints the WGSL shader.
- `vec_fma.wgsl` — checked-in golden `.wgsl` output (verified byte-for-byte in `tests/compiler/wgsl_test.ultra`).
- `web/` — zero-dependency WebGPU harness (`index.html`, `run.js`, `README.md`) that runs `vec_fma.wgsl` over 4,096 `f32` elements via `navigator.gpu` and compares bit-for-bit against a JavaScript `Float32Array` CPU reference.

## Quickstart

### 1. Emit WGSL via `ultrac` or `ultra`

```sh
ultrac build --target wgsl --lib-dir lib examples/wgsl_compute/main.ultra \
  -o examples/wgsl_compute/vec_fma.wgsl
```

(You can also run `ultra build --target wgsl --lib-dir lib examples/wgsl_compute/main.ultra -o examples/wgsl_compute/vec_fma.wgsl`.)

### 2. Run the native host binary

```sh
ultrac build --native --lib-dir lib examples/wgsl_compute/main.ultra -o /tmp/wgsl_compute
/tmp/wgsl_compute
```

### 3. Execute on a real GPU (Browser or Deno WebGPU)

See [`web/README.md`](web/README.md) for serving `web/index.html` in Chrome/Edge/Safari, or run headlessly with Deno:

```sh
deno run --unstable-webgpu --allow-read examples/wgsl_compute/web/run.js
```

## ABI & Workgroup Semantics

- Workgroup size: `@compute @workgroup_size(64)` (`_uk_wg_size_x = 64i`; `gpu_gsize_x` lowers to `_uk_wg_size_x`).
- Storage buffers: `@group(0) @binding(0)` = `out: array<f32>`, `@binding(1)` = `a: array<f32>`, `@binding(2)` = `b: array<f32>`.
- Uniform args: `@group(0) @binding(3)` = `_a: _uk_args_vec_fma_f32` (16-byte aligned: `{ s0: i32, _pad1: u32, _pad2: u32, _pad3: u32 }`).
- Types: WebGPU WGSL core supports 32-bit `i32`, `u32`, and `f32` only (`i64` and `f64` are rejected fail-closed at compile time).
