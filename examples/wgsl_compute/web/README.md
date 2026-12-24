# WebGPU Browser & Deno Runner

Runs the UltraLang-compiled `../vec_fma.wgsl` compute shader (`vec_fma_f32`, 4,096 `f32` elements, 64 workgroups × 64 threads) using the standard WebGPU API (`navigator.gpu`) and verifies bit-exact equality against a JavaScript `Float32Array` CPU reference.

## Option 1: Browser (Chrome, Edge, Safari 26+, Firefox Nightly)

Serve the `examples/wgsl_compute/` directory over HTTP (required for ES module `fetch`):

```sh
python3 -m http.server 8080 --directory examples/wgsl_compute
```

Then open <http://localhost:8080/web/> in a WebGPU-enabled browser.

## Option 2: Headless CLI via Deno WebGPU

```sh
deno run --unstable-webgpu --allow-read examples/wgsl_compute/web/run.js
```
