// WebGPU compute runner for UltraLang's `--target wgsl` output (`../vec_fma.wgsl`).
// Runs in both browsers (via `index.html`) and Deno CLI (`deno run --unstable-webgpu --allow-read web/run.js`).

const N = 4096;
const WORKGROUP_SIZE = 64;

async function loadWgslSource() {
  const url = new URL("../vec_fma.wgsl", import.meta.url);
  if (typeof Deno !== "undefined" && url.protocol === "file:") {
    return await Deno.readTextFile(url);
  }
  const resp = await fetch(url);
  if (!resp.ok) {
    throw new Error(`Failed to fetch ${url}: HTTP ${resp.status}`);
  }
  return await resp.text();
}

export async function runVecFma() {
  if (!globalThis.navigator?.gpu) {
    throw new Error("WebGPU (navigator.gpu) is not available in this environment.");
  }

  const adapter = await navigator.gpu.requestAdapter();
  if (!adapter) {
    throw new Error("navigator.gpu.requestAdapter() returned null (no WebGPU adapter).");
  }
  const device = await adapter.requestDevice();

  try {
    const wgslCode = await loadWgslSource();
    const shaderModule = device.createShaderModule({ label: "vec_fma_f32", code: wgslCode });
    const info = await shaderModule.getCompilationInfo();
    const errors = info.messages.filter((m) => m.type === "error");
    if (errors.length > 0) {
      throw new Error("WGSL compilation errors:\n" + errors.map((e) => `L${e.lineNum}:${e.linePos} ${e.message}`).join("\n"));
    }

    // Prepare 4,096 deterministic f32 inputs + CPU reference
    const a = new Float32Array(N);
    const b = new Float32Array(N);
    const expected = new Float32Array(N);
    for (let i = 0; i < N; i++) {
      a[i] = Math.fround((i - 2048) * 0.25);
      b[i] = Math.fround(((i % 97) - 48) * 0.125);
      expected[i] = Math.fround(Math.fround(a[i] * 2.0) + b[i]);
    }
    // 16-byte aligned uniform struct `_uk_args_vec_fma_f32 { s0: i32, _pad1..3: u32 }`
    const args = new Int32Array([N, 0, 0, 0]);

    const byteLength = N * 4;
    const bufOut = device.createBuffer({
      size: byteLength,
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC,
    });
    const bufA = device.createBuffer({
      size: byteLength,
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST,
    });
    const bufB = device.createBuffer({
      size: byteLength,
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST,
    });
    const bufArgs = device.createBuffer({
      size: 16,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    });
    const readback = device.createBuffer({
      size: byteLength,
      usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST,
    });

    device.queue.writeBuffer(bufA, 0, a);
    device.queue.writeBuffer(bufB, 0, b);
    device.queue.writeBuffer(bufArgs, 0, args);

    const pipeline = device.createComputePipeline({
      layout: "auto",
      compute: { module: shaderModule, entryPoint: "vec_fma_f32" },
    });

    const bindGroup = device.createBindGroup({
      layout: pipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: bufOut } },
        { binding: 1, resource: { buffer: bufA } },
        { binding: 2, resource: { buffer: bufB } },
        { binding: 3, resource: { buffer: bufArgs } },
      ],
    });

    const t0 = performance.now();
    const encoder = device.createCommandEncoder();
    const pass = encoder.beginComputePass();
    pass.setPipeline(pipeline);
    pass.setBindGroup(0, bindGroup);
    pass.dispatchWorkgroups(Math.ceil(N / WORKGROUP_SIZE));
    pass.end();
    encoder.copyBufferToBuffer(bufOut, 0, readback, 0, byteLength);
    device.queue.submit([encoder.finish()]);

    await readback.mapAsync(GPUMapMode.READ);
    const gpuBytes = readback.getMappedRange().slice(0);
    readback.unmap();
    const elapsedMs = performance.now() - t0;

    const got = new Float32Array(gpuBytes);
    const gotBits = new Uint32Array(gpuBytes);
    const expBits = new Uint32Array(expected.buffer);

    let exact = 0;
    let firstMismatch = null;
    for (let i = 0; i < N; i++) {
      if (gotBits[i] === expBits[i]) {
        exact++;
      } else if (!firstMismatch) {
        firstMismatch = { i, got: got[i], expected: expected[i] };
      }
    }

    const adapterDesc = adapter.info?.description || adapter.info?.device || "WebGPU Adapter";
    return {
      ok: exact === N,
      adapterDesc,
      n: N,
      exact,
      elapsedMs,
      firstMismatch,
      samples: [0, 1, 2048, N - 1].map((idx) => ({
        idx,
        a: a[idx],
        b: b[idx],
        gpu: got[idx],
        cpu: expected[idx],
      })),
    };
  } finally {
    device.destroy();
  }
}

// Browser DOM wiring
if (typeof document !== "undefined") {
  const statusEl = document.getElementById("status");
  const logEl = document.getElementById("log");
  const btn = document.getElementById("run-btn");

  const exec = async () => {
    statusEl.className = "";
    statusEl.textContent = "Running vec_fma_f32 on WebGPU...";
    try {
      const res = await runVecFma();
      statusEl.className = res.ok ? "pass" : "fail";
      statusEl.textContent = res.ok
        ? `PASS: ${res.exact}/${res.n} bit-exact on ${res.adapterDesc} (${res.elapsedMs.toFixed(2)} ms)`
        : `FAIL: ${res.exact}/${res.n} matched (first mismatch at [${res.firstMismatch.i}])`;
      logEl.textContent = JSON.stringify(res, null, 2);
    } catch (err) {
      statusEl.className = "fail";
      statusEl.textContent = `ERROR: ${err.message}`;
      logEl.textContent = String(err.stack || err);
    }
  };

  btn?.addEventListener("click", exec);
  exec();
} else if (typeof Deno !== "undefined") {
  // Headless CLI execution via `deno run --unstable-webgpu --allow-read web/run.js`
  const res = await runVecFma();
  console.log(
    `wgsl_compute: vec_fma_f32 ${res.exact}/${res.n} bit-exact on ${res.adapterDesc} (${res.elapsedMs.toFixed(2)} ms)`
  );
  if (!res.ok) {
    console.error("First mismatch:", res.firstMismatch);
    Deno.exit(1);
  }
}
