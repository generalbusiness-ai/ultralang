// WebGPU / Deno runner for UltraLang's 2D GPU N-Body simulation (`../nbody.wgsl`).
//
// Run headless with Deno:
//   deno run --unstable-webgpu --allow-read examples/gpu_nbody/web/run.js
//
// Or import `{ runNBodyWebGPU, initBodies }` from `index.html` in any WebGPU browser.

const N = 256;
const TILE = 16;
const TILES = 16;
const STEPS = 4;
const EPS2 = 0.05;
const DT = 0.01;
const VMAX = 25.0;

export function initBodies(n = N) {
  const pos = new Float32Array(n * 4);
  const vel = new Float32Array(n * 4);
  for (let i = 0; i < n; i++) {
    const angle = i * 2.399963229728653;
    const radius = 0.5 + 3.5 * (i / n);
    const z = 0.25 * Math.sin(i * 0.37);
    const x = radius * Math.cos(angle);
    const y = radius * Math.sin(angle);
    const mass = 0.5 + 0.01 * (i % 17);
    const vOrb = 0.65 / Math.sqrt(radius + 0.25);
    const vx = -vOrb * Math.sin(angle);
    const vy = vOrb * Math.cos(angle);
    const vz = 0.02 * Math.cos(i * 0.19);
    const bi = i * 4;
    pos[bi] = x;
    pos[bi + 1] = y;
    pos[bi + 2] = z;
    pos[bi + 3] = mass;
    vel[bi] = vx;
    vel[bi + 1] = vy;
    vel[bi + 2] = vz;
    vel[bi + 3] = Math.sqrt(vx * vx + vy * vy + vz * vz);
  }
  return { pos, vel };
}

export function cpuStep(pos, vel, n = N, tile = TILE, tiles = TILES, eps2 = EPS2, dt = DT, vmax = VMAX) {
  const accPart = new Float32Array(n * tiles * 4);
  for (let i = 0; i < n; i++) {
    const bi = i * 4;
    const xi = pos[bi], yi = pos[bi + 1], zi = pos[bi + 2];
    for (let t = 0; t < tiles; t++) {
      const jStart = t * tile;
      const jEnd = Math.min(jStart + tile, n);
      let ax = 0, ay = 0, az = 0;
      for (let j = jStart; j < jEnd; j++) {
        const bj = j * 4;
        const dx = pos[bj] - xi;
        const dy = pos[bj + 1] - yi;
        const dz = pos[bj + 2] - zi;
        const r2 = dx * dx + dy * dy + dz * dz + eps2;
        const invR = 1.0 / Math.sqrt(r2);
        const s = pos[bj + 3] * invR * invR * invR;
        ax += dx * s;
        ay += dy * s;
        az += dz * s;
      }
      const oi = (i * tiles + t) * 4;
      accPart[oi] = ax;
      accPart[oi + 1] = ay;
      accPart[oi + 2] = az;
    }
  }
  for (let i = 0; i < n; i++) {
    let ax = 0, ay = 0, az = 0;
    for (let t = 0; t < tiles; t++) {
      const oi = (i * tiles + t) * 4;
      ax += accPart[oi];
      ay += accPart[oi + 1];
      az += accPart[oi + 2];
    }
    const bi = i * 4;
    const nvx = Math.min(vmax, Math.max(-vmax, vel[bi] + ax * dt));
    const nvy = Math.min(vmax, Math.max(-vmax, vel[bi + 1] + ay * dt));
    const nvz = Math.min(vmax, Math.max(-vmax, vel[bi + 2] + az * dt));
    vel[bi] = nvx;
    vel[bi + 1] = nvy;
    vel[bi + 2] = nvz;
    vel[bi + 3] = Math.sqrt(nvx * nvx + nvy * nvy + nvz * nvz);
    pos[bi] += nvx * dt;
    pos[bi + 1] += nvy * dt;
    pos[bi + 2] += nvz * dt;
  }
}

export async function runNBodyWebGPU(wgslSource, steps = STEPS) {
  if (!navigator.gpu) {
    throw new Error("WebGPU is unavailable (in Deno pass --unstable-webgpu)");
  }
  const adapter = await navigator.gpu.requestAdapter();
  if (!adapter) throw new Error("No WebGPU adapter found");
  const device = await adapter.requestDevice();

  const shaderModule = device.createShaderModule({ code: wgslSource });
  const info = await shaderModule.getCompilationInfo();
  const errors = info.messages.filter((m) => m.type === "error");
  if (errors.length > 0) {
    device.destroy();
    throw new Error(`WGSL compilation error: ${errors.map((e) => e.message).join("; ")}`);
  }

  const pipeForce = device.createComputePipeline({
    layout: "auto",
    compute: { module: shaderModule, entryPoint: "nbody_tile_force" },
  });
  const pipeIntegrate = device.createComputePipeline({
    layout: "auto",
    compute: { module: shaderModule, entryPoint: "nbody_integrate" },
  });

  const { pos: initPos, vel: initVel } = initBodies(N);
  const posBytes = N * 4 * 4;
  const accBytes = N * TILES * 4 * 4;

  const bufPos = device.createBuffer({
    size: posBytes,
    usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC,
  });
  const bufVel = device.createBuffer({
    size: posBytes,
    usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC,
  });
  const bufAcc = device.createBuffer({
    size: accBytes,
    usage: GPUBufferUsage.STORAGE,
  });

  const forceArgs = new ArrayBuffer(16);
  const fdv = new DataView(forceArgs);
  fdv.setInt32(0, N, true);
  fdv.setInt32(4, TILE, true);
  fdv.setInt32(8, TILES, true);
  fdv.setFloat32(12, EPS2, true);
  const bufForceArgs = device.createBuffer({
    size: 16,
    usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
  });

  const intArgs = new ArrayBuffer(16);
  const idv = new DataView(intArgs);
  idv.setInt32(0, N, true);
  idv.setInt32(4, TILES, true);
  idv.setFloat32(8, DT, true);
  idv.setFloat32(12, VMAX, true);
  const bufIntArgs = device.createBuffer({
    size: 16,
    usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
  });

  device.queue.writeBuffer(bufPos, 0, initPos);
  device.queue.writeBuffer(bufVel, 0, initVel);
  device.queue.writeBuffer(bufForceArgs, 0, forceArgs);
  device.queue.writeBuffer(bufIntArgs, 0, intArgs);

  const bgForce = device.createBindGroup({
    layout: pipeForce.getBindGroupLayout(0),
    entries: [
      { binding: 0, resource: { buffer: bufAcc } },
      { binding: 1, resource: { buffer: bufPos } },
      { binding: 2, resource: { buffer: bufForceArgs } },
    ],
  });
  const bgIntegrate = device.createBindGroup({
    layout: pipeIntegrate.getBindGroupLayout(0),
    entries: [
      { binding: 3, resource: { buffer: bufPos } },
      { binding: 4, resource: { buffer: bufVel } },
      { binding: 5, resource: { buffer: bufAcc } },
      { binding: 6, resource: { buffer: bufIntArgs } },
    ],
  });

  const rbPos = device.createBuffer({ size: posBytes, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });
  const rbVel = device.createBuffer({ size: posBytes, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });

  const t0 = performance.now();
  const enc = device.createCommandEncoder();
  for (let s = 0; s < steps; s++) {
    // 2D dispatch: (N/8, TILES/8, 1) workgroups of @workgroup_size(8, 8, 1) = 256 x 16 threads.
    const passF = enc.beginComputePass();
    passF.setPipeline(pipeForce);
    passF.setBindGroup(0, bgForce);
    passF.dispatchWorkgroups(N / 8, TILES / 8, 1);
    passF.end();

    // 1D dispatch: (N/64, 1, 1) workgroups of @workgroup_size(64) = 256 threads.
    const passI = enc.beginComputePass();
    passI.setPipeline(pipeIntegrate);
    passI.setBindGroup(0, bgIntegrate);
    passI.dispatchWorkgroups(N / 64, 1, 1);
    passI.end();
  }
  enc.copyBufferToBuffer(bufPos, 0, rbPos, 0, posBytes);
  enc.copyBufferToBuffer(bufVel, 0, rbVel, 0, posBytes);
  device.queue.submit([enc.finish()]);

  await rbPos.mapAsync(GPUMapMode.READ);
  await rbVel.mapAsync(GPUMapMode.READ);
  const gpuPos = new Float32Array(rbPos.getMappedRange().slice(0));
  const gpuVel = new Float32Array(rbVel.getMappedRange().slice(0));
  rbPos.unmap();
  rbVel.unmap();
  const gpuMs = performance.now() - t0;

  // CPU reference
  const { pos: cpuPos, vel: cpuVel } = initBodies(N);
  for (let s = 0; s < steps; s++) {
    cpuStep(cpuPos, cpuVel, N, TILE, TILES, EPS2, DT, VMAX);
  }

  let maxErr = 0;
  let mismatches = 0;
  for (let k = 0; k < N * 4; k++) {
    const dp = Math.abs(gpuPos[k] - cpuPos[k]);
    const dv = Math.abs(gpuVel[k] - cpuVel[k]);
    maxErr = Math.max(maxErr, dp, dv);
    if (dp > 1e-3 || dv > 1e-3) mismatches++;
  }

  device.destroy();
  return { n: N, tiles: TILES, steps, maxErr, mismatches, gpuMs, gpuPos, gpuVel };
}

if (typeof Deno !== "undefined" && import.meta.main) {
  const wgslUrl = new URL("../nbody.wgsl", import.meta.url);
  const wgslSource = await Deno.readTextFile(wgslUrl);
  const res = await runNBodyWebGPU(wgslSource, STEPS);
  console.log(
    `gpu_nbody (WebGPU): ${res.mismatches === 0 ? "PASS" : "FAIL"} — ${res.n} bodies x ${res.steps} steps ` +
      `(2D ${res.n}x${res.tiles} WGSL grid, max_err=${res.maxErr.toExponential(3)}, ${res.gpuMs.toFixed(2)} ms)`
  );
  if (res.mismatches !== 0) Deno.exit(1);
}
