/* Pure-UltraLang Generic WASM Host Trampoline — bridges DOM, WASM, & Chrome AI */
(async () => {
  "use strict";
  const $ = (id) => document.getElementById(id), on = (el, ev, fn, o) => el && el.addEventListener(ev, fn, o);
  const enc = new TextEncoder(), dec = new TextDecoder();
  const wStr = (ex, s) => { const b = enc.encode(s), h = ex.bytes_new(BigInt(b.length + 1)); for (let i = 0; i < b.length; i++) ex.bytes_push_u8(h, BigInt(b[i])); return h; };
  const rBytes = (ex, h) => new Uint8Array(ex.memory.buffer, Number(ex.bytes_ptr(h)), Number(ex.bytes_len(h))).slice();
  const rStr = (ex, h) => dec.decode(rBytes(ex, h)), compileWasm = async (u) => WebAssembly.compile(await (await fetch(u)).arrayBuffer());
  const patch = (o, p = "textContent") => Object.entries(o).forEach(([k, v]) => { if ($(k)) $(k)[p] = v; });
  const setTone = (el, t) => el && (el.classList.remove("is-safe", "is-alert", "is-sapphire"), t && el.classList.add(t));
  const setHeader = (t) => { if (t && $("wasm-live-timing")) $("wasm-live-timing").textContent = t; };
  const setTabs = (els, fn) => els.forEach((b) => { const a = fn(b); b.classList.toggle("is-active", a); b.setAttribute("aria-selected", String(a)); });

  const [appMod, ckMod] = await Promise.all([compileWasm("wasm/app.wasm"), compileWasm("wasm/checker.wasm")]);
  const app = (await WebAssembly.instantiate(appMod)).exports, appOut = app.bytes_new(16384n);
  let compMod = null, spockSeq = 0, dstSeed = 4091, activePreset = 0, copyTimer = 0;
  const appCall = (fn, ...a) => (fn(...a, appOut), rStr(app, appOut)), appJson = (fn, ...a) => JSON.parse(appCall(fn, ...a));

  // 1. WASM Verifier (`checker.wasm`) & Lazy Self-Hosted Compiler (`ultrac_compiler.wasm`)
  const runChecker = async (src) => {
    const t0 = performance.now(), cx = (await WebAssembly.instantiate(ckMod)).exports, sh = wStr(cx, src), chH = cx.checker_parse(cx.bytes_ptr(sh), cx.bytes_len(sh));
    if (!chH) return { ok: 0, states: 0, ex: 0, trace: "", err: "checker.wasm could not parse state machine.", ms: performance.now() - t0 };
    const ok = cx.checker_run(chH, 10000n) === 1n ? 1 : 0, tr = cx.bytes_new(512n); cx.checker_trace(chH, tr);
    return { ok, states: Number(cx.checker_states(chH)), ex: cx.checker_exhaustive(chH) === 1n ? 1 : 0, trace: rStr(cx, tr).trim(), err: "", ms: performance.now() - t0 };
  };
  const runCompiler = async (src, argsStr, onProg) => {
    if (!compMod) { if (onProg) onProg("Loading ultrac_compiler.wasm (2.3 MB)..."); compMod = await compileWasm("wasm/ultrac_compiler.wasm"); }
    const t0 = performance.now(), ux = (await WebAssembly.instantiate(compMod)).exports, env = ux.ultra_new(), sh = wStr(ux, src);
    const fail = (err, bytes = 0, cMs = performance.now() - t0) => ({ ok: 0, bytes, cMs, rMs: 0, ms: performance.now() - t0, fn: "", args: "", res: "", err });
    if (ux.ultra_compile(env, ux.bytes_ptr(sh), ux.bytes_len(sh)) !== 1n) return fail("ultrac_compiler.wasm rejected source (check UltraLang syntax).");
    const wasm = rBytes(ux, ux.ultra_emit_native_wasm(env)), cMs = performance.now() - t0;
    if (!WebAssembly.validate(wasm)) return fail("WebAssembly.validate() rejected emitted binary.", wasm.length, cMs);
    const tR = performance.now(), sx = (await WebAssembly.instantiate(wasm)).instance.exports, m = src.match(/^\s*io\s+([A-Za-z_]\w*)\s*\(([^)]*)\)/m);
    const fn = m && typeof sx[m[1]] === "function" ? m[1] : Object.keys(sx).find((k) => typeof sx[k] === "function" && !/^(bytes_|vec_|map_|__)/.test(k));
    if (!fn) return fail("No exported io function found.", wasm.length, cMs);
    const toks = (argsStr || "").trim() ? argsStr.trim().split(/[\s,]+/) : [], arity = m ? m[2].split(",").filter((s) => s.trim()).length : sx[fn].length;
    const args = toks.map((t) => { if (!/^-?\d+$/.test(t)) throw new Error(`Argument "${t}" must be an integer.`); return BigInt(t); });
    while (args.length < arity) args.push(0n);
    const callA = args.slice(0, arity), ret = sx[fn](...callA);
    return { ok: 1, bytes: wasm.length, cMs, rMs: performance.now() - tR, ms: performance.now() - t0, fn, args: callA.map(String).join(", "), res: String(ret ?? 0), err: "" };
  };

  // 2. Verified SiteUI Event Bridges (ALL state transitions & HTML owned by app.wasm)
  const osBtns = document.querySelectorAll(".os-btn"), tTabs = document.querySelectorAll(".target-tab");
  osBtns.forEach((b) => on(b, "click", () => { app.SET_OS(BigInt(b.dataset.osIdx || 0)); const c = app.GET_OS(); setTabs(osBtns, (x) => BigInt(x.dataset.osIdx || 0) === c); $("install-command").textContent = appCall(app.app_install_cmd, c); }));
  on($("copy-install"), "click", () => { const lbl = $("copy-install").querySelector(".copy-label"), done = () => { $("copy-install").classList.add("is-copied"); lbl.textContent = "Copied"; clearTimeout(copyTimer); copyTimer = setTimeout(() => { $("copy-install").classList.remove("is-copied"); lbl.textContent = "Copy"; }, 1800); }; (navigator.clipboard ? navigator.clipboard.writeText($("install-command").textContent) : Promise.resolve()).then(done, done); });
  const selectTarget = (idx) => {
    const safeIdx = ((idx % 10) + 10) % 10;
    app.SET_TARGET(BigInt(Math.floor(safeIdx / 5)), BigInt(safeIdx % 5)); const t = appJson(app.app_target_json, app.GET_TARGET());
    setTabs(tTabs, (b) => Number(b.dataset.targetIdx) === t.idx);
    patch({ "target-arch": t.arch, "target-title": t.title, "target-cmd": t.cmd, "fact-format": t.format, "fact-backend": t.backend, "fact-deps": t.deps, "fact-pull": t.pull });
    if ($("target-desc")) $("target-desc").innerHTML = t.descHtml;
  };
  tTabs.forEach((el) => on(el, "click", () => selectTarget(Number(el.dataset.targetIdx || 0))));

  const runSpock = async (mode) => {
    const seq = ++spockSeq; app.SET_SPOCK(BigInt(mode)); const cur = app.GET_SPOCK();
    setTabs([$("btn-spock-safe"), $("btn-spock-bug")], (b) => (b.id === "btn-spock-bug") === (cur === 1n));
    const ck = await runChecker(appCall(app.app_spock_source, cur)); if (seq !== spockSeq) return;
    const p = appJson(app.app_spock_result_json, cur, BigInt(ck.ok), BigInt(ck.states), BigInt(ck.ex), BigInt(Math.round(ck.ms * 100)), wStr(app, ck.trace));
    $("spock-verdict-card").className = `verdict-card ${p.isSafe ? "is-safe" : "is-alert"}`;
    patch({ "spock-filename": p.filename, "spock-verdict": p.verdict, "spock-ms": p.ms, "spock-summary": p.summary, "spock-trace-label": p.traceLabel, "spock-raw": p.raw });
    patch({ "spock-code": p.codeHtml, "spock-pills": p.pillsHtml, "spock-inv-list": p.invHtml }, "innerHTML");
    setHeader(p.headerTiming);
  };
  on($("btn-spock-safe"), "click", () => runSpock(0)); on($("btn-spock-bug"), "click", () => runSpock(1));

  const runDst = async (worldsMode, silent) => {
    app.SET_DST_MODE(BigInt(worldsMode ? 1 : 0)); const seed = dstSeed; if (!worldsMode) dstSeed = seed >= 4120 ? 4091 : seed + 1;
    const t0 = performance.now(), inst = (await WebAssembly.instantiate(appMod)).exports, out = inst.bytes_new(16384n);
    if (worldsMode) inst.app_dst_worlds_json(BigInt(seed), 1000n, out); else inst.app_dst_crash_json(BigInt(seed), out);
    const ms = +(performance.now() - t0).toFixed(2), d = JSON.parse(rStr(inst, out)); setTone($("dst-status"), d.statusTone);
    patch({ "dst-status": d.status, "dst-strip-label": d.stripLabel, "dst-m-seed": d.seedStr, "dst-m-shrink": d.shrinkStr, "dst-m-digest": d.digestStr, "dst-m-ms": `${ms} ms` });
    patch({ "dst-legend": d.legendHtml, "dst-strip": d.stripHtml, "dst-callout": d.calloutHtml.replace("__MS__", String(ms)) }, "innerHTML");
    if (!silent) setHeader(`${ms} MS ${worldsMode ? "SWEEP" : "DST"}`);
  };
  on($("btn-dst-crash"), "click", () => runDst(false, false)); on($("btn-dst-verify"), "click", () => runDst(true, false));

  const pBtns = document.querySelectorAll("[data-preset]"), ed = $("pg-editor"), gut = $("pg-gutter");
  const syncGut = () => { gut.textContent = Array.from({ length: Math.max(ed.value.split("\n").length, 14) }, (_, i) => i + 1).join("\n"); };
  on(ed, "input", syncGut); on(ed, "scroll", () => { gut.scrollTop = ed.scrollTop; });
  on(ed, "keydown", (e) => { if (e.key === "Tab") { e.preventDefault(); const s = ed.selectionStart; ed.value = ed.value.slice(0, s) + "  " + ed.value.slice(ed.selectionEnd); ed.selectionStart = ed.selectionEnd = s + 2; syncGut(); } });
  const loadPreset = (idx) => {
    app.SET_PRESET(BigInt(idx)); const p = appJson(app.app_preset_json, app.GET_PRESET()); activePreset = p.idx;
    setTabs(pBtns, (b) => Number(b.dataset.presetIdx) === p.idx); ed.value = p.code; syncGut(); if ($("pg-prompt")) $("pg-prompt").value = p.prompt; $("pg-args").value = p.args;
    $("pg-args-wrap").classList.toggle("is-hidden", p.kind !== "compute"); setTone($("pg-m-verdict"), "is-sapphire"); setTone($("pg-ms"), "is-sapphire"); $("pg-log").classList.remove("is-safe", "is-alert");
    patch({ "pg-file-label": p.filename, "btn-pg-run": p.btnText, "pg-m-engine": p.engine, "pg-m-verdict": "READY", "pg-m-size-k": p.sizeK, "pg-m-size": "—", "pg-m-res-k": p.resK, "pg-m-res": "—", "pg-ms": "READY", "pg-log": p.hint });
  };
  const applyPg = (r, pre) => {
    setTone($("pg-m-verdict"), r.tone); setTone($("pg-ms"), r.tone); $("pg-log").className = `pg-console ${r.tone === "is-safe" || r.tone === "is-alert" ? r.tone : ""}`;
    patch({ "pg-m-engine": r.engine, "pg-m-verdict": r.verdict, "pg-m-size-k": r.sizeK, "pg-m-size": r.size, "pg-m-res-k": r.resK, "pg-m-res": r.res, "pg-ms": r.ms, "pg-log": pre ? `${pre}\n${r.log}` : r.log });
    setHeader(r.headerTiming);
  };
  const verifySrc = async (src, args) => {
    if (/^\s*io\s+\w+/m.test(src) && !/^\s*state\s+\w+/m.test(src)) {
      const c = await runCompiler(src, args, (m) => { $("pg-log").textContent = m; });
      return { ok: !!c.ok, ms: c.ms, diag: c.err, fmt: appJson(app.app_format_pg_compute, BigInt(c.ok), BigInt(c.bytes), BigInt(Math.round(c.cMs * 100)), BigInt(Math.round(c.rMs * 100)), BigInt(Math.round(c.ms * 100)), wStr(app, c.fn), wStr(app, c.args), wStr(app, c.res), wStr(app, c.err)) };
    }
    const s = await runChecker(src);
    return { ok: !!s.ok, ms: s.ms, diag: s.trace || s.err, fmt: appJson(app.app_format_pg_state, BigInt(s.ok), BigInt(s.states), BigInt(s.ex), BigInt(Math.round(s.ms * 100)), wStr(app, s.trace), wStr(app, s.err)) };
  };
  pBtns.forEach((b) => on(b, "click", () => loadPreset(Number(b.dataset.presetIdx || 0)))); on($("btn-pg-reset"), "click", () => loadPreset(activePreset));
  on($("btn-pg-run"), "click", async () => { $("btn-pg-run").disabled = true; $("pg-ms").textContent = "RUNNING…"; try { applyPg((await verifySrc(ed.value, $("pg-args").value)).fmt); } catch (e) { setTone($("pg-m-verdict"), "is-alert"); $("pg-log").textContent = `✕ ${e.message}`; } finally { $("btn-pg-run").disabled = false; } });

  // 3. Chrome Built-in AI (`LanguageModel`) — shown only when available
  const lm = typeof LanguageModel !== "undefined" ? LanguageModel : window.ai && window.ai.languageModel;
  const aiReady = /^(available|readily|downloadable|after-download)$/.test(String(lm ? await Promise.race([(lm.availability ? lm.availability() : lm.capabilities ? lm.capabilities().then((c) => c && c.available) : Promise.resolve("available")).catch(() => "no"), new Promise((r) => setTimeout(() => r("no"), 800))]) : "no"));
  if ($("pg-ai-bar")) $("pg-ai-bar").classList.toggle("is-hidden", !aiReady);
  if ($("pg-ai-tip") && aiReady) {
    $("pg-ai-tip").classList.add("is-ai-ready");
    $("pg-ai-tip").innerHTML = "Chrome Built-in AI ready — on-device generation with 3 automatic WASM repair turns.";
  }
  on($("btn-pg-ai"), "click", async () => {
    if (!aiReady) return;
    $("btn-pg-ai").disabled = true; $("pg-ms").textContent = "AI THINKING…";
    const spec = appCall(app.app_micro_spec), ses = await lm.create(typeof LanguageModel !== "undefined" ? { initialPrompts: [{ role: "system", content: spec }] } : { systemPrompt: spec });
    try {
      let msg = `${$("pg-prompt").value.trim()}\nReply ONLY with valid UltraLang inside \`\`\`ultra ... \`\`\`.`, log = [];
      for (let t = 1; t <= 3; t++) {
        const t0 = performance.now(), raw = await ses.prompt(msg), m = raw.match(/```(?:ultra|ultralang|[a-z0-9_-]*)\s*\n([\s\S]*?)```/i);
        ed.value = (m ? m[1] : raw).trim(); syncGut();
        const v = await verifySrc(ed.value, $("pg-args").value); log.push(`Turn ${t}: AI ${(performance.now() - t0).toFixed(1)} ms → WASM ${v.ms.toFixed(1)} ms (${v.ok ? "PASS" : "REPAIR"})`);
        if (v.ok || t === 3) { applyPg(v.fmt, log.join("\n")); break; }
        msg = `WASM verification failed: ${v.diag}\nFix and reply ONLY inside \`\`\`ultra ... \`\`\`.`;
      }
    } finally { if (ses.destroy) ses.destroy(); $("btn-pg-ai").disabled = false; }
  });
  loadPreset(0); runSpock(0); runDst(false, true);
})();
