#!/usr/bin/env bun
/**
 * Isolated WASM verifier child process (invoked with a strict timeout so
 * infinite loops in LLM-generated WASM can never hang the eval harness).
 *
 * Usage: bun wasm-worker.ts <compute|state> <wasmPath> <srcFile> <payloadJson>
 */
import { readFileSync } from "node:fs";

const [mode, wasmPath, srcFile, payloadJson] = process.argv.slice(2);
const src = readFileSync(srcFile, "utf8");
const payload = JSON.parse(payloadJson || "{}");

function writeStr(ex: any, str: string) {
  const b = new TextEncoder().encode(str);
  const h = ex.bytes_new(BigInt(b.length + 1));
  for (let i = 0; i < b.length; i++) ex.bytes_push_u8(h, BigInt(b[i]));
  return { h, ptr: ex.bytes_ptr(h), len: ex.bytes_len(h) };
}

function readBytes(ex: any, h: bigint): Uint8Array {
  return new Uint8Array(ex.memory.buffer, Number(ex.bytes_ptr(h)), Number(ex.bytes_len(h))).slice();
}

function readStr(ex: any, h: bigint): string {
  return new TextDecoder().decode(readBytes(ex, h));
}

if (mode === "compute") {
  const ucWasm = readFileSync(wasmPath);
  const t0 = performance.now();
  const ux: any = (await WebAssembly.instantiate(ucWasm)).instance.exports;
  const env = ux.ultra_new();
  const ss = writeStr(ux, src);
  const compiled = ux.ultra_compile(env, ss.ptr, ss.len);
  if (compiled !== 1n) {
    console.log(JSON.stringify({
      ok: false,
      stage: "wasm_compile",
      error: "ultrac_compiler.wasm ultra_compile returned 0",
      wasmMs: +(performance.now() - t0).toFixed(2),
    }));
    process.exit(0);
  }
  const synth = readBytes(ux, ux.ultra_emit_native_wasm(env));
  const compileMs = +(performance.now() - t0).toFixed(2);
  if (!WebAssembly.validate(synth)) {
    console.log(JSON.stringify({
      ok: false,
      stage: "wasm_validate",
      error: "WebAssembly.validate failed on emitted module",
      wasmBytes: synth.length,
      wasmMs: compileMs,
    }));
    process.exit(0);
  }
  const sx: any = (await WebAssembly.instantiate(synth)).instance.exports;
  const fnName: string = payload.fnName;
  if (typeof sx[fnName] !== "function") {
    const exportsList = Object.keys(sx)
      .filter((k) => !k.startsWith("bytes_") && !k.startsWith("vec_") && !k.startsWith("map_") && k !== "memory")
      .slice(0, 10)
      .join(", ");
    console.log(JSON.stringify({
      ok: false,
      stage: "missing_export",
      error: `Missing exported io function '${fnName}'. Exports: ${exportsList}`,
      wasmBytes: synth.length,
      wasmMs: compileMs,
    }));
    process.exit(0);
  }
  const pubResults = (payload.publicCases as Array<[string[], string]>).map(([args, exp]) => {
    const got = sx[fnName](...args.map((a) => BigInt(a)));
    return { args, expected: exp, got: got.toString(), pass: got === BigInt(exp) };
  });
  const hidResults = (payload.hiddenCases as Array<[string[], string]>).map(([args, exp]) => {
    const got = sx[fnName](...args.map((a) => BigInt(a)));
    return { args, expected: exp, got: got.toString(), pass: got === BigInt(exp) };
  });
  const totalMs = +(performance.now() - t0).toFixed(2);
  console.log(JSON.stringify({
    ok: pubResults.every((r) => r.pass) && hidResults.every((r) => r.pass),
    stage: "executed",
    publicPassed: pubResults.every((r) => r.pass),
    hiddenPassed: hidResults.every((r) => r.pass),
    pubResults,
    hidResults,
    wasmBytes: synth.length,
    compileMs,
    wasmMs: totalMs,
  }));
} else if (mode === "state") {
  const chkWasm = readFileSync(wasmPath);
  const t0 = performance.now();
  const cx: any = (await WebAssembly.instantiate(chkWasm)).instance.exports;
  const s = writeStr(cx, src);
  const ch = cx.checker_parse(s.ptr, s.len);
  const ok = cx.checker_run(ch, 10000n);
  const states = Number(cx.checker_states(ch));
  const exhaustive = cx.checker_exhaustive(ch) === 1n;
  const tr = cx.bytes_new(256n);
  cx.checker_trace(ch, tr);
  const trace = readStr(cx, tr);
  const wasmMs = +(performance.now() - t0).toFixed(2);
  console.log(JSON.stringify({
    ok: ok === 1n,
    states,
    exhaustive,
    trace,
    wasmMs,
  }));
}
