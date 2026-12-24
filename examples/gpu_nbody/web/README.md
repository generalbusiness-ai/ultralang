# WebGPU Runner for `examples/gpu_nbody`

Runs `../nbody.wgsl` (compiled from `../main.ultra` via `--target wgsl`) on WebGPU.

## Headless (Deno 2.x)

```sh
deno run --unstable-webgpu --allow-read examples/gpu_nbody/web/run.js
```

## Browser

Serve the repository root over HTTP (e.g. `python3 -m http.server 8000`) and open:

```
http://localhost:8000/examples/gpu_nbody/web/index.html
```
