/* ==========================================================================
   UltraLang Browser WebAssembly Runtime & Offline Browser-AI Self-Repair
   Loads real zero-cc compiled checker.wasm, site_engine.wasm, and lazy-loaded
   ultrac_compiler.wasm directly inside the browser (100% offline).
   ========================================================================== */

(function (global) {
  "use strict";

  const WASM_URLS = {
    checker: "wasm/checker.wasm",
    siteEngine: "wasm/site_engine.wasm",
    compiler: "wasm/ultrac_compiler.wasm",
  };

  // Verified <= 500-token micro-spec (identical to evals/suites/browser-llm.ts MICRO_SPEC_V2)
  const MICRO_SPEC = `UltraLang spec (NO \`{}\`; NO \`f(x)\` call parens; NO \`fn\`/\`def\`/\`let\`/\`var\`/\`true\`/\`false\`; NO \`end\` after \`io\`/\`tx\`).
Reply ONLY with code inside \`\`\`ultra ... \`\`\`.

# 1. \`io\` functions
Header: \`io name (a:i64, b:i64)\` (64-bit ints, bools are \`1\`/\`0\`, no \`->\`).
Vars/ops: \`x = 0\`, \`x += 1\`, \`+ - * / % == != < <= > >= && ||\`.
Blocks end with \`end\`: \`if c\`..\`elif c\`..\`else\`..\`end\`, \`while c\`..\`end\`, \`for i s e\`..\`end\` (\`s <= i < e\`, exclusive \`e\`), \`break\`, \`continue\`, \`return e\`.
Space calls (parens only to group): \`b = bytes_new 32\`, \`bytes_push_i64 b n\` (ASCII \`'0'\`=48), \`bytes_len b\`, \`bytes_get b i\`.
\`\`\`ultra
io fib_len (n:i64)
  a = 0
  b = 1
  i = 0
  while i < n
    t = a + b
    a = b
    b = t
    i += 1
  end
  buf = bytes_new 32
  bytes_push_i64 buf a
  return (bytes_len buf)
\`\`\`

# 2. \`state\` machines
\`state Name\`, \`reg r lo..hi init\`, \`inv name expr <cond>\`, \`tx NAME ()\` (\`guard <cond>\` BEFORE writes).
\`\`\`ultra
state Heater
reg power 0..1 0
reg temp 0..3 0
inv safe expr temp <= 2 || power == 0
tx ON ()
  guard power == 0 && temp <= 2
  power = 1
tx HEAT ()
  guard power == 1 && temp < 2
  temp += 1
tx OFF ()
  guard power == 1
  power = 0
tx COOL ()
  guard temp > 0
  temp -= 1
\`\`\``;

  // Real UltraLang protocols verified live by checker.wasm in Stage 1 (Spock Mode)
  const PROTOCOLS = {
    safeLedger: `state Ledger
reg bal 0..2 1
reg auth 0..1 0
reg escrow 0..2 0
inv solvent expr bal >= 0 && escrow >= 0 && bal + escrow <= 4
tx AUTH ()
  guard auth == 0
  auth = 1
tx LOGOUT ()
  guard auth == 1
  auth = 0
tx CREDIT ()
  guard bal < 2
  bal += 1
tx DEBIT ()
  guard auth == 1 && bal > 0
  bal -= 1
tx HOLD ()
  guard auth == 1 && bal > 0 && escrow < 2
  bal -= 1
  escrow += 1
tx RELEASE ()
  guard escrow > 0 && bal < 2
  escrow -= 1
  bal += 1`,

    buggyLedger: `state Ledger
reg bal 0..2 1
reg auth 0..1 0
reg overdrawn 0..1 0
inv no_underflow expr overdrawn == 0
tx AUTH ()
  guard auth == 0
  auth = 1
tx DEBIT ()
  guard bal > 0
  bal -= 1
tx FORCE_DEBIT ()
  guard bal == 0 && overdrawn == 0
  overdrawn = 1`,
  };

  // Playground presets (Collatz Steps, Spock Door Lock, Fix Auth Bug)
  const PRESETS = {
    collatz: {
      id: "collatz",
      label: "Collatz Steps",
      kind: "compute",
      args: "27",
      prompt:
        "Write an UltraLang io collatz_steps (n:i64) function returning the number of Collatz steps to reach 1 (collatz_steps(27) == 111).",
      code: `io collatz_steps (n:i64)
  if n <= 1
    return 0
  end
  steps = 0
  while n > 1
    if n % 2 == 0
      n = n / 2
    else
      n = n * 3 + 1
    end
    steps += 1
  end
  return steps`,
    },
    door_lock: {
      id: "door_lock",
      label: "Spock Door Lock",
      kind: "state",
      args: "",
      prompt:
        "Write a verified state DoorLock with reg locked 0..1 1, reg open 0..1 0, inv safe expr locked == 0 || open == 0, and transitions UNLOCK, LOCK, OPEN, CLOSE.",
      code: `state DoorLock
reg locked 0..1 1
reg open 0..1 0
inv safe expr locked == 0 || open == 0
tx UNLOCK ()
  guard locked == 1
  locked = 0
tx LOCK ()
  guard locked == 0 && open == 0
  locked = 1
tx OPEN ()
  guard locked == 0 && open == 0
  open = 1
tx CLOSE ()
  guard open == 1
  open = 0`,
    },
    auth_bug: {
      id: "auth_bug",
      label: "Fix Auth Bug",
      kind: "state",
      args: "",
      prompt:
        "Fix the missing guard in state AuthProto so inv only_authed (secret == 0 || authed == 1) holds exhaustively while still allowing LOGIN -> ACCESS_SECRET.",
      code: `state AuthProto
reg authed 0..1 0
reg token 0..1 0
reg secret 0..1 0
inv only_authed expr secret == 0 || authed == 1
tx LOGIN ()
  guard authed == 0
  authed = 1
  token = 1
tx SKIP_AUTH ()
  guard token == 0
  token = 1
tx ACCESS_SECRET ()
  guard token == 1 && secret == 0
  secret = 1`,
    },
  };

  /* ------------------------------------------------------------------------
     Module Loader & Memory Helpers
     ------------------------------------------------------------------------ */
  const cache = {
    checkerMod: null,
    checkerBytes: 0,
    siteEngineMod: null,
    siteEngineBytes: 0,
    siteEngineWarm: null,
    compilerMod: null,
    compilerBytes: 0,
    corePromise: null,
    compilerPromise: null,
    lastWasmMs: null,
    ready: false,
  };

  const listeners = new Set();
  function emitTelemetry(event) {
    if (typeof event.wasmMs === "number") cache.lastWasmMs = event.wasmMs;
    listeners.forEach((fn) => {
      try {
        fn(event);
      } catch (_) {}
    });
  }

  async function fetchAndCompile(url) {
    const t0 = performance.now();
    const res = await fetch(url);
    if (!res.ok) {
      throw new Error(`Failed to fetch ${url} (HTTP ${res.status})`);
    }
    const buf = await res.arrayBuffer();
    const mod = await WebAssembly.compile(buf);
    return { mod, bytes: buf.byteLength, loadMs: +(performance.now() - t0).toFixed(2) };
  }

  function writeStr(ex, str) {
    const b = new TextEncoder().encode(str);
    const h = ex.bytes_new(BigInt(b.length + 1));
    for (let i = 0; i < b.length; i++) ex.bytes_push_u8(h, BigInt(b[i]));
    return { h, ptr: ex.bytes_ptr(h), len: ex.bytes_len(h) };
  }

  function readBytes(ex, h) {
    return new Uint8Array(
      ex.memory.buffer,
      Number(ex.bytes_ptr(h)),
      Number(ex.bytes_len(h))
    ).slice();
  }

  function readStr(ex, h) {
    return new TextDecoder().decode(readBytes(ex, h));
  }

  async function initCore() {
    if (cache.corePromise) return cache.corePromise;
    cache.corePromise = (async () => {
      const t0 = performance.now();
      const [ck, se] = await Promise.all([
        fetchAndCompile(WASM_URLS.checker),
        fetchAndCompile(WASM_URLS.siteEngine),
      ]);
      cache.checkerMod = ck.mod;
      cache.checkerBytes = ck.bytes;
      cache.siteEngineMod = se.mod;
      cache.siteEngineBytes = se.bytes;
      cache.siteEngineWarm = (await WebAssembly.instantiate(se.mod)).exports;
      cache.ready = true;
      const initMs = +(performance.now() - t0).toFixed(1);
      emitTelemetry({
        kind: "core_ready",
        checkerBytes: ck.bytes,
        siteEngineBytes: se.bytes,
        initMs,
      });
      return {
        checkerBytes: ck.bytes,
        siteEngineBytes: se.bytes,
        initMs,
      };
    })();
    return cache.corePromise;
  }

  async function ensureCompiler(onProgress) {
    if (cache.compilerMod) {
      return { mod: cache.compilerMod, bytes: cache.compilerBytes, cached: true };
    }
    if (!cache.compilerPromise) {
      if (onProgress) onProgress("Loading ultrac_compiler.wasm (1.5 MB)...");
      cache.compilerPromise = fetchAndCompile(WASM_URLS.compiler).then((res) => {
        cache.compilerMod = res.mod;
        cache.compilerBytes = res.bytes;
        emitTelemetry({
          kind: "compiler_ready",
          compilerBytes: res.bytes,
          loadMs: res.loadMs,
        });
        return { mod: res.mod, bytes: res.bytes, loadMs: res.loadMs, cached: false };
      });
    }
    return cache.compilerPromise;
  }

  /* ------------------------------------------------------------------------
     1. Real Live Spock Model Checker (`wasm/checker.wasm`)
     ------------------------------------------------------------------------ */
  async function checkStateMachine(src, maxStates) {
    await initCore();
    const t0 = performance.now();
    const inst = await WebAssembly.instantiate(cache.checkerMod);
    const cx = inst.exports;
    const s = writeStr(cx, src);
    const ch = cx.checker_parse(s.ptr, s.len);
    if (!ch || ch === 0n) {
      const wasmMs = +(performance.now() - t0).toFixed(2);
      emitTelemetry({ kind: "checker", ok: false, wasmMs });
      return {
        ok: false,
        kind: "state",
        stage: "parse",
        states: 0,
        exhaustive: false,
        trace: "",
        error: "checker.wasm could not parse state machine (check state/reg/inv/tx syntax).",
        wasmMs,
      };
    }
    const ok = cx.checker_run(ch, BigInt(maxStates || 10000)) === 1n;
    const states = Number(cx.checker_states(ch));
    const exhaustive = cx.checker_exhaustive(ch) === 1n;
    const tr = cx.bytes_new(512n);
    cx.checker_trace(ch, tr);
    const trace = readStr(cx, tr).trim();
    const wasmMs = +(performance.now() - t0).toFixed(2);
    emitTelemetry({ kind: "checker", ok, states, exhaustive, trace, wasmMs });
    return {
      ok,
      kind: "state",
      stage: "checked",
      states,
      exhaustive,
      trace,
      error: ok ? null : trace || "Invariant violated",
      wasmMs,
    };
  }

  /* ------------------------------------------------------------------------
     2. Real Live DST Simulation Engine (`wasm/site_engine.wasm`, `use std/dst`)
     ------------------------------------------------------------------------ */
  async function runDstCrashShrink(seed) {
    await initCore();
    const t0 = performance.now();
    const inst = await WebAssembly.instantiate(cache.siteEngineMod);
    const se = inst.exports;
    const out = se.bytes_new(512n);
    se.site_dst_crash_shrink(BigInt(seed), out);
    const raw = readStr(se, out);
    const wasmMs = +(performance.now() - t0).toFixed(2);
    const data = JSON.parse(raw);
    data.wasmMs = wasmMs;
    emitTelemetry({ kind: "dst_shrink", seed: data.seed, wasmMs });
    return data;
  }

  async function runDstVerifyWorlds(baseSeed, count) {
    await initCore();
    const t0 = performance.now();
    const inst = await WebAssembly.instantiate(cache.siteEngineMod);
    const se = inst.exports;
    const out = se.bytes_new(512n);
    se.site_dst_verify_worlds(BigInt(baseSeed), BigInt(count || 1000), out);
    const raw = readStr(se, out);
    const wasmMs = +(performance.now() - t0).toFixed(2);
    const data = JSON.parse(raw);
    data.wasmMs = wasmMs;
    emitTelemetry({ kind: "dst_worlds", worlds: data.worlds, wasmMs });
    return data;
  }

  function sampleOrbitSeal(seed, tick) {
    if (!cache.siteEngineWarm || typeof cache.siteEngineWarm.site_orbit_step !== "function") {
      return 0;
    }
    return Number(cache.siteEngineWarm.site_orbit_step(BigInt(seed), BigInt(tick)));
  }

  /* ------------------------------------------------------------------------
     3. Real Live Self-Hosted Compiler (`wasm/ultrac_compiler.wasm`) + Exec
     ------------------------------------------------------------------------ */
  function parseArgsList(argsStr) {
    if (!argsStr || !String(argsStr).trim()) return [];
    return String(argsStr)
      .split(/[\s,]+/)
      .map((s) => s.trim())
      .filter(Boolean)
      .map((tok) => {
        if (!/^-?\d+$/.test(tok)) {
          throw new Error(`Argument "${tok}" must be a 64-bit integer.`);
        }
        return BigInt(tok);
      });
  }

  function detectEntryFn(src, exportsObj) {
    const m = src.match(/^\s*io\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(([^)]*)\)/m);
    if (m && typeof exportsObj[m[1]] === "function") {
      const paramList = m[2]
        .split(",")
        .map((p) => p.trim())
        .filter(Boolean);
      return { name: m[1], arity: paramList.length };
    }
    const skip = (k) =>
      k === "memory" ||
      k.startsWith("bytes_") ||
      k.startsWith("vec_") ||
      k.startsWith("map_") ||
      k.startsWith("__");
    const cands = Object.keys(exportsObj).filter(
      (k) => typeof exportsObj[k] === "function" && !skip(k)
    );
    if (cands.length > 0) {
      return { name: cands[0], arity: exportsObj[cands[0]].length };
    }
    return null;
  }

  async function compileAndRun(src, argsStr, onProgress) {
    const compInfo = await ensureCompiler(onProgress);
    const t0 = performance.now();
    const inst = await WebAssembly.instantiate(compInfo.mod);
    const ux = inst.exports;
    const env = ux.ultra_new();
    const ss = writeStr(ux, src);
    const compiled = ux.ultra_compile(env, ss.ptr, ss.len);
    if (compiled !== 1n) {
      const compileMs = +(performance.now() - t0).toFixed(2);
      emitTelemetry({ kind: "compiler", ok: false, wasmMs: compileMs });
      return {
        ok: false,
        kind: "compute",
        stage: "compile",
        error: "ultrac_compiler.wasm rejected source (check UltraLang syntax: no {}, no f(x) call parens, end blocks).",
        compileMs,
        wasmMs: compileMs,
      };
    }
    const synth = readBytes(ux, ux.ultra_emit_native_wasm(env));
    const compileMs = +(performance.now() - t0).toFixed(2);

    if (!WebAssembly.validate(synth)) {
      emitTelemetry({ kind: "compiler", ok: false, wasmMs: compileMs });
      return {
        ok: false,
        kind: "compute",
        stage: "validate",
        error: "WebAssembly.validate() rejected emitted binary.",
        wasmBytes: synth.length,
        compileMs,
        wasmMs: compileMs,
      };
    }

    const tRun = performance.now();
    const userInst = await WebAssembly.instantiate(synth);
    const sx = userInst.instance.exports;
    const entry = detectEntryFn(src, sx);
    if (!entry) {
      const totalMs = +(performance.now() - t0).toFixed(2);
      emitTelemetry({ kind: "compiler", ok: false, wasmMs: totalMs });
      return {
        ok: false,
        kind: "compute",
        stage: "export",
        error: "Compiled .wasm is valid, but no exported `io` function was found.",
        wasmBytes: synth.length,
        compileMs,
        wasmMs: totalMs,
      };
    }

    let args;
    try {
      args = parseArgsList(argsStr);
    } catch (err) {
      const totalMs = +(performance.now() - t0).toFixed(2);
      return {
        ok: false,
        kind: "compute",
        stage: "args",
        error: err.message,
        fnName: entry.name,
        wasmBytes: synth.length,
        compileMs,
        wasmMs: totalMs,
      };
    }

    while (args.length < entry.arity) args.push(0n);
    const callArgs = args.slice(0, entry.arity);
    let retVal;
    try {
      retVal = sx[entry.name](...callArgs);
    } catch (err) {
      const totalMs = +(performance.now() - t0).toFixed(2);
      return {
        ok: false,
        kind: "compute",
        stage: "runtime",
        error: `WASM trap while executing ${entry.name}: ${err.message}`,
        fnName: entry.name,
        wasmBytes: synth.length,
        compileMs,
        wasmMs: totalMs,
      };
    }

    const runMs = +(performance.now() - tRun).toFixed(2);
    const totalMs = +(performance.now() - t0).toFixed(2);
    emitTelemetry({ kind: "compiler", ok: true, wasmMs: totalMs, wasmBytes: synth.length });
    return {
      ok: true,
      kind: "compute",
      stage: "executed",
      fnName: entry.name,
      args: callArgs.map((a) => a.toString()),
      result: retVal !== undefined ? retVal.toString() : "0",
      wasmBytes: synth.length,
      compileMs,
      runMs,
      wasmMs: totalMs,
      valid: true,
    };
  }

  async function verifyAny(src, argsStr, onProgress) {
    const trimmed = (src || "").trim();
    if (!trimmed) {
      return { ok: false, kind: "unknown", error: "Editor is empty." };
    }
    const hasState = /^\s*state\s+\w+/m.test(trimmed);
    const hasIo = /^\s*io\s+\w+/m.test(trimmed);
    if (hasState && !hasIo) {
      return checkStateMachine(trimmed);
    }
    if (hasIo && !hasState) {
      return compileAndRun(trimmed, argsStr, onProgress);
    }
    if (hasState && hasIo) {
      const st = await checkStateMachine(trimmed);
      if (!st.ok) return st;
      const io = await compileAndRun(trimmed, argsStr, onProgress);
      return Object.assign({}, io, {
        states: st.states,
        exhaustive: st.exhaustive,
        checkerMs: st.wasmMs,
      });
    }
    return checkStateMachine(trimmed);
  }

  /* ------------------------------------------------------------------------
     4. Chrome Built-in AI (`LanguageModel` / `window.ai.languageModel`)
        with 3 Automatic < 15 ms WASM Self-Repair Turns
     ------------------------------------------------------------------------ */
  function extractUltraCode(raw) {
    if (!raw) return "";
    const mUltra = raw.match(/```(?:ultra|ultralang)\s*\n([\s\S]*?)```/i);
    if (mUltra) return mUltra[1].trim();
    const mAny = raw.match(/```[a-zA-Z0-9_-]*\s*\n([\s\S]*?)```/);
    if (mAny) return mAny[1].trim();
    return raw.trim();
  }

  function withTimeout(promise, ms, fallback) {
    let timer;
    return Promise.race([
      promise,
      new Promise((resolve) => {
        timer = setTimeout(() => resolve(fallback), ms);
      }),
    ]).finally(() => clearTimeout(timer));
  }

  async function detectBrowserAI() {
    try {
      if (typeof global.LanguageModel !== "undefined" && global.LanguageModel) {
        let status = "unavailable";
        if (typeof global.LanguageModel.availability === "function") {
          status = await withTimeout(
            global.LanguageModel.availability(),
            800,
            "unavailable"
          );
        } else {
          status = "available";
        }
        if (
          status === "available" ||
          status === "readily" ||
          status === "downloadable" ||
          status === "after-download"
        ) {
          return { available: true, api: "LanguageModel", status };
        }
        return { available: false, api: "LanguageModel", status };
      }
      if (global.ai && global.ai.languageModel) {
        let status = "no";
        if (typeof global.ai.languageModel.capabilities === "function") {
          const cap = await withTimeout(
            global.ai.languageModel.capabilities(),
            800,
            null
          );
          status = cap && cap.available ? cap.available : "no";
        } else {
          status = "readily";
        }
        if (
          status === "readily" ||
          status === "available" ||
          status === "after-download"
        ) {
          return { available: true, api: "window.ai.languageModel", status };
        }
        return { available: false, api: "window.ai.languageModel", status };
      }
    } catch (_) {}
    return { available: false, api: null, status: "unavailable" };
  }

  async function createBrowserAISession(aiInfo) {
    if (aiInfo.api === "LanguageModel") {
      return global.LanguageModel.create({
        initialPrompts: [{ role: "system", content: MICRO_SPEC }],
      });
    }
    return global.ai.languageModel.create({
      systemPrompt: MICRO_SPEC,
    });
  }

  async function generateWithBrowserAI(promptText, opts) {
    const o = opts || {};
    const ai = await detectBrowserAI();
    if (!ai.available) {
      return {
        ok: false,
        unavailable: true,
        error: "Chrome Built-in AI is not enabled in this browser.",
      };
    }

    let session = null;
    const turns = [];
    let lastCode = "";
    let lastVerify = null;

    try {
      session = await createBrowserAISession(ai);
      const maxTurns = 3;
      let userMsg = `${promptText}\nReply ONLY with valid UltraLang inside \`\`\`ultra ... \`\`\`.`;

      for (let turn = 1; turn <= maxTurns; turn++) {
        const tGen0 = performance.now();
        const raw = await session.prompt(userMsg);
        const genMs = +(performance.now() - tGen0).toFixed(1);
        const code = extractUltraCode(raw);
        lastCode = code;

        const verify = await verifyAny(code, o.args || "", o.onProgress);
        lastVerify = verify;

        const turnLog = {
          turn,
          genMs,
          wasmMs: verify.wasmMs || 0,
          ok: !!verify.ok,
          code,
          verify,
        };
        turns.push(turnLog);
        if (o.onTurn) o.onTurn(turnLog);

        if (verify.ok) {
          return { ok: true, code, verify, turns, api: ai.api };
        }

        // Feed exact WASM checker / compiler diagnostic back for sub-15ms self-repair!
        const diag =
          verify.kind === "state" && verify.trace
            ? `checker.wasm counterexample: ${verify.trace}. Fix the guard(s) so all invariants hold with exhaustive:true.`
            : verify.error || "Verification failed.";
        userMsg = `WASM verification failed (${verify.wasmMs} ms): ${diag}\nFix the UltraLang code and reply ONLY inside \`\`\`ultra ... \`\`\`.`;
      }

      return { ok: false, code: lastCode, verify: lastVerify, turns, api: ai.api };
    } finally {
      if (session && typeof session.destroy === "function") {
        try {
          session.destroy();
        } catch (_) {}
      }
    }
  }

  global.UltraWasm = {
    WASM_URLS,
    MICRO_SPEC,
    PROTOCOLS,
    PRESETS,
    initCore,
    ensureCompiler,
    checkStateMachine,
    runDstCrashShrink,
    runDstVerifyWorlds,
    sampleOrbitSeal,
    compileAndRun,
    verifyAny,
    detectBrowserAI,
    generateWithBrowserAI,
    extractUltraCode,
    onTelemetry(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    getStats() {
      return {
        ready: cache.ready,
        checkerBytes: cache.checkerBytes,
        siteEngineBytes: cache.siteEngineBytes,
        compilerBytes: cache.compilerBytes,
        lastWasmMs: cache.lastWasmMs,
      };
    },
  };
})(window);
