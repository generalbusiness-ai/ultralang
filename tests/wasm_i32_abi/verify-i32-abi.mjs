// Host-driven Wasm i32 ABI conformance test: runs all 435 benchmark cases
// directly against raw `ultrac build --target wasm --strip` output (no abi32).
// Usage: node tests/wasm_i32_abi/verify-i32-abi.mjs <path-to-raw-todo.wasm>
import { readFileSync } from "node:fs";

const wasmPath = process.argv[2];
if (!wasmPath) {
  console.error("usage: node verify-i32-abi.mjs <raw-todo.wasm>");
  process.exit(2);
}

const enc = new TextEncoder();
const ws = (b) => b === 32 || b === 9 || b === 10 || b === 13;

function refClean(input) {
  const out = [];
  let gap = false;
  for (const b of input) {
    if (ws(b)) { gap = out.length > 0; continue; }
    if (gap) { out.push(32); gap = false; }
    out.push(b);
  }
  if (out.length <= 120) return Uint8Array.from(out);
  let cut = 120;
  while (cut > 0 && (out[cut] & 0xc0) === 0x80) cut--;
  if (cut > 0 && out[cut - 1] === 32) cut--;
  return Uint8Array.from(out.slice(0, cut));
}

function refView(flags, filter) {
  const out = [];
  if (filter !== 2) for (let i = 0; i < flags.length; i++) if (flags[i] === 48) out.push(i);
  if (filter !== 1) for (let i = 0; i < flags.length; i++) if (flags[i] === 49) out.push(i);
  return Uint32Array.from(out);
}

function refLeft(flags) {
  let n = 0;
  for (const f of flags) if (f === 48) n++;
  return n;
}

function rng(seed) {
  return () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 2 ** 32);
}

function makeFlags(n, seed) {
  const r = rng(seed);
  return Uint8Array.from({ length: n }, () => (r() < 0.4 ? 49 : 48));
}

const hand = [
  ["", ""], ["   ", ""], ["\t\r\n ", ""], ["milk", "milk"], ["  milk  ", "milk"],
  ["buy \t\n  milk", "buy milk"], ["a b", "a b"], ["\nship  it\r\n", "ship it"],
  ["café  ☕ time", "café ☕ time"], ["\u00a0x", "\u00a0x"], ["<b>x</b>  &", "<b>x</b> &"],
  ["a".repeat(120), "a".repeat(120)], ["a".repeat(121), "a".repeat(120)],
  ["a".repeat(119) + "é", "a".repeat(119)], ["a".repeat(118) + "é", "a".repeat(118) + "é"],
  ["a".repeat(118) + "🚀", "a".repeat(118)], ["a".repeat(117) + "🚀z", "a".repeat(117)],
  ["a".repeat(116) + "🚀z", "a".repeat(116) + "🚀"],
  ["a".repeat(119) + " b", "a".repeat(119)], ["a".repeat(119) + "   ", "a".repeat(119)],
  ["é".repeat(100), "é".repeat(60)], ["🚀".repeat(1000), "🚀".repeat(30)],
  [" ".repeat(4000) + "x", "x"], ["x" + " ".repeat(4000) + "y", "x y"],
].map(([i, o]) => ({ fn: "clean", input: enc.encode(i), want: enc.encode(o) }));

const handView = [
  ["", 0, []], ["0", 0, [0]], ["1", 0, [0]], ["10", 0, [1, 0]], ["0110", 0, [0, 3, 1, 2]],
  ["0110", 1, [0, 3]], ["0110", 2, [1, 2]], ["111", 1, []], ["000", 2, []],
].map(([f, filter, w]) => ({ fn: "view", input: enc.encode(f), filter, want: Uint32Array.from(w) }));

function generated() {
  const r = rng(42), out = [], bits = ["a", "Z", " ", "  ", "\t", "\n", "é", "☕", "🚀", "-", "\r\n", "todo"];
  for (let i = 0; i < 200; i++) {
    let s = "";
    const n = Math.floor(r() * 120);
    for (let j = 0; j < n; j++) s += bits[Math.floor(r() * bits.length)];
    const input = enc.encode(s);
    out.push({ fn: "clean", input, want: refClean(input) });
  }
  for (let i = 0; i < 100; i++) {
    const input = makeFlags(Math.floor(r() * 300), i + 7);
    out.push({ fn: "view", input, filter: i % 3, want: refView(input, i % 3) });
    out.push({ fn: "left", input, want: refLeft(input) });
  }
  const big = makeFlags(10000, 1);
  out.push({ fn: "view", input: big, filter: 0, want: refView(big, 0) });
  out.push({ fn: "left", input: big, want: refLeft(big) });
  return out;
}

const bytes = readFileSync(wasmPath);
const mod = await WebAssembly.compile(bytes);
const inst = await WebAssembly.instantiate(mod, {});
const e = inst.exports;

const inPtr = 131072;
const outPtr = 262144;
const need = Math.max(inPtr + 100000, outPtr + 400000);
const mem = () => new Uint8Array(e.memory.buffer);
if (mem().length < need) e.memory.grow(Math.ceil((need - mem().length) / 65536));

const put = (b) => mem().set(b, inPtr);
const api = {
  clean: (b) => { put(b); const n = e.clean(inPtr, b.length, outPtr); return mem().slice(outPtr, outPtr + n); },
  view: (b, f) => { put(b); const n = e.view(inPtr, b.length, f, outPtr); return new Uint32Array(mem().slice(outPtr, outPtr + n * 4).buffer); },
  left: (b) => { put(b); return e.left(inPtr, b.length) >>> 0; },
};

const same = (a, b) => (typeof a === "number" ? a === b : a.length === b.length && a.every((x, i) => x === b[i]));
const cases = [...hand, ...handView, ...generated()];
let pass = 0;
const fails = [];
for (const c of cases) {
  let got;
  try {
    got = c.fn === "view" ? api.view(c.input, c.filter) : api[c.fn](c.input);
  } catch (err) {
    fails.push([c.fn, err.message]);
    continue;
  }
  if (same(got, c.want)) pass++;
  else fails.push([c.fn, String(got).slice(0, 80), String(c.want).slice(0, 80)]);
}

// Verify signed i32 and unsigned u32 semantics + null-pointer safety
if (e.neg_check(-42) !== 42 || e.neg_check(7) !== 7) {
  fails.push(["neg_check", e.neg_check(-42), e.neg_check(7)]);
}
if (e.u32_high(0x80000000) !== 1 || e.u32_high(100) !== 0) {
  fails.push(["u32_high", e.u32_high(0x80000000), e.u32_high(100)]);
}
if (e.left(0, 10) !== 0 || e.view(0, 5, 0, outPtr) !== 0 || e.clean(0, 5, outPtr) !== 5) {
  fails.push(["null_ptr_guard", e.left(0, 10), e.view(0, 5, 0, outPtr), e.clean(0, 5, outPtr)]);
}
put(enc.encode("1010"));
if (e.view(inPtr, 4, 0, 0) !== 4) {
  fails.push(["null_out_guard", e.view(inPtr, 4, 0, 0), 4]);
}

console.log(`wasm_i32_abi: ${pass}/${cases.length} benchmark cases (${bytes.length} bytes), ${fails.length} failures`);
if (fails.length) {
  for (const f of fails.slice(0, 5)) console.error("  FAIL", ...f);
  process.exit(1);
}
